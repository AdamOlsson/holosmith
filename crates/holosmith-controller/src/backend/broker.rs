//! The controller's broker-backed session backend: the semantic lifecycle seam.
//!
//! Every container, network, proxy and attached terminal operation crosses [`BrokerPort`]; the controller keeps
//! host git, the session row's directories and the terminal's recorded bytes, and never executes `docker` or opens
//! the Docker socket itself.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use holosmith_core::broker_protocol::{
    ExistsSubject, NetworkKind, Operation, Outcome, ProxyKind, SessionRequest, StreamMessage,
};
use tokio::sync::oneshot;

use super::{BackendError, ExitWatcher, ProcessEnd, Provisioned, SessionBackend, Step, StepNotes};
use crate::agent::{self, Ended, StreamAgent};
use crate::broker_client::{self, BrokerError, BrokerPort, UnixBroker};
use crate::config::LinearMcp;
use crate::container::{ContainerSettings, GIT_CONFIG_FILE, container_name, network_name};
use crate::exit::SessionLog;
use crate::git::worktree::{Refusal, Worktree, refuse, repository_of};
use crate::key::{self, Store as KeyStore};
use crate::mcpproxy;
use crate::session_host::companions::{BrokerCompanionRunner, Companions};
use crate::state::recording::Recording;
use crate::state::sessions::Session;

/// One launched attached agent: its generation, stream agent and the exit nobody has taken yet.
#[derive(Debug)]
struct Launched {
    generation: u64,
    agent: Arc<StreamAgent>,
    exit: Option<oneshot::Receiver<Ended>>,
}

/// The broker-backed backend for one machine.
#[derive(Debug, Clone)]
pub struct BrokerBackend {
    settings: ContainerSettings,
    client: Arc<dyn BrokerPort>,
    /// One async mutex per session this process has started.
    starts: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    agents: Arc<Mutex<HashMap<String, Launched>>>,
    log: SessionLog,
    recording: Recording,
    /// The project companions every session starts, stops and removes with it.
    companions: Companions,
    /// The helper artifact a session's container mounts; tests override this, production takes the path the broker
    /// stages under the shared data root.
    helper: Option<PathBuf>,
}

impl BrokerBackend {
    pub fn new(
        settings: ContainerSettings,
        recording: Recording,
        client: Arc<dyn BrokerPort>,
    ) -> Self {
        let companions = Companions::new(
            Arc::new(BrokerCompanionRunner::new(Arc::clone(&client))),
            settings.projects_root.clone(),
        );
        Self {
            log: SessionLog::new(settings.data_root.clone()),
            settings,
            client,
            starts: Arc::new(Mutex::new(HashMap::new())),
            agents: Arc::new(Mutex::new(HashMap::new())),
            recording,
            companions,
            helper: None,
        }
    }

    /// A backend on this machine's default broker socket.
    pub fn for_run(settings: ContainerSettings, recording: Recording) -> Self {
        let socket = broker_client::default_socket(&settings.data_root);
        Self::new(settings, recording, Arc::new(UnixBroker::new(socket)))
    }

    /// A backend with an explicit broker adapter (the in-process fake in controller tests).
    pub fn with_client(
        settings: ContainerSettings,
        recording: Recording,
        client: Arc<dyn BrokerPort>,
    ) -> Self {
        Self::new(settings, recording, client)
    }

    pub fn for_test(settings: ContainerSettings, client: Arc<dyn BrokerPort>) -> Self {
        Self::new(settings, Recording::unrecorded(), client)
    }

    /// A test backend on the in-process fake broker adapter.
    pub fn with_fake(settings: ContainerSettings) -> Self {
        Self::for_test(settings, Arc::new(crate::broker_client::FakeBroker::new()))
    }

    pub fn with_helper(mut self, helper: impl Into<PathBuf>) -> Self {
        self.helper = Some(helper.into());
        self
    }

    /// Replace the companion lifecycle port (a controller test that drives lifecycle through the fake adapter).
    pub fn with_companions(mut self, companions: Companions) -> Self {
        self.companions = companions;
        self
    }

    /// The broker adapter this backend holds, shared with the reconciler.
    pub fn client(&self) -> Arc<dyn BrokerPort> {
        Arc::clone(&self.client)
    }

    fn helper(&self) -> PathBuf {
        match &self.helper {
            Some(helper) => helper.clone(),
            None => holosmith_core::container::session_helper_path(&self.settings.data_root),
        }
    }

    fn lock_starts(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
        self.starts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn start_lock(&self, session_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut starts = self.lock_starts();
            Arc::clone(
                starts
                    .entry(session_id.to_string())
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        lock.lock_owned().await
    }

    fn agent(&self, session_id: &str) -> Option<Arc<StreamAgent>> {
        let agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
        agents
            .get(session_id)
            .map(|launched| Arc::clone(&launched.agent))
    }

    fn supersede_agent(&self, session_id: &str) {
        let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(launched) = agents.get_mut(session_id) {
            launched.generation += 1;
            launched.exit = None;
        }
    }

    fn forget_agent(&self, session_id: &str) {
        let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
        agents.remove(session_id);
    }

    fn worktree(&self, session: &Session) -> Worktree {
        Worktree::of(&self.settings.projects_root, &session.project, &session.id)
    }

    fn network(&self, session: &Session) -> String {
        network_name(&session.id)
    }

    fn egress_name(&self) -> &'static str {
        crate::container::PROXY_NAME
    }

    fn key_name(&self) -> &'static str {
        crate::key::KEY_PROXY_NAME
    }

    fn mcp_name(&self) -> &'static str {
        crate::mcpproxy::MCP_PROXY_NAME
    }

    fn pinned_name(&self) -> &'static str {
        crate::container::PINNED_PROXY_NAME
    }

    pub fn refuse_project(&self, project: &str) -> Result<(), Refusal> {
        let repository = repository_of(&self.settings.projects_root, project);
        refuse(&repository)?;
        crate::projects::projectimage::resolve(&repository, project, &self.settings.image)
            .map(|_| ())
            .map_err(Refusal::UnusableImage)
    }

    async fn blocking<T, F>(step: Step, work: F) -> Result<T, BackendError>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, crate::git::worktree::GitError> + Send + 'static,
    {
        tokio::task::spawn_blocking(work)
            .await
            .map_err(|error| {
                BackendError::failed(format!("the {step} step: git did not finish ({error})"))
            })?
            .map_err(|error| BackendError::failed(format!("the {step} step: {error}")))
    }

    async fn call(&self, step: Step, operation: Operation) -> Result<Outcome, BackendError> {
        self.client
            .request(operation)
            .await
            .map_err(|error| backend_error(step, error))
    }

    /// Ask the broker for the session image while polling its build progress into the row's notes.
    async fn session_image_with_progress(
        client: &Arc<dyn BrokerPort>,
        project: &str,
        notes: &mut Option<StepNotes>,
    ) -> Result<Outcome, BackendError> {
        const POLL: std::time::Duration = std::time::Duration::from_millis(150);
        let mut request = Box::pin(client.request(Operation::SessionImage {
            project: project.to_string(),
        }));
        let mut last: Option<String> = None;
        let mut ticker = tokio::time::interval(POLL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;
        loop {
            tokio::select! {
                answer = &mut request => {
                    return answer.map_err(|error| backend_error(Step::Container, error));
                }
                _ = ticker.tick(), if notes.is_some() => {
                    let progress = tokio::time::timeout(
                        std::time::Duration::from_secs(1),
                        client.request(Operation::ImageProgress {
                            project: project.to_string(),
                        }),
                    )
                    .await;
                    if let Ok(Ok(Outcome::ImageProgress { note: Some(phrase) })) = progress
                        && last.as_deref() != Some(phrase.as_str())
                    {
                        if let Some(sink) = notes.as_mut() {
                            sink.note("image", &phrase);
                        }
                        last = Some(phrase);
                    }
                }
            }
        }
    }

    async fn provision_network(&self, session: &Session) -> Result<Provisioned, BackendError> {
        let _start = self.start_lock(&session.id).await;
        let outcome = self
            .call(
                Step::Network,
                Operation::EnsureNetwork {
                    network: NetworkKind::Session {
                        session_id: session.id.clone(),
                    },
                },
            )
            .await?;
        if !matches!(outcome, Outcome::Ok) {
            return Err(BackendError::failed(format!(
                "the network step: the broker answered {outcome:?} for ensuring the session network"
            )));
        }
        tracing::debug!(
            target: "holosmith::backend",
            session = %session.id,
            network = %self.network(session),
            "the session's network is up"
        );
        self.apply_egress_proxy(session).await;
        self.apply_mcp_proxy(session).await;
        self.apply_key_proxy(session).await;
        self.apply_pinned_proxy(session).await;
        Ok(Provisioned::Nothing)
    }

    async fn apply_proxy(&self, session: &Session, proxy: ProxyKind, join: bool, label: &str) {
        let operation = if join {
            Operation::AttachProxy {
                session_id: session.id.clone(),
                proxy,
            }
        } else {
            Operation::DetachProxy {
                session_id: session.id.clone(),
                proxy,
            }
        };
        match self.call(Step::Network, operation).await {
            Ok(_) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = label,
                join,
                "the session proxy attachment was applied"
            ),
            Err(error) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = label,
                join,
                %error,
                "the proxy could not be attached or detached from this session's network; the session still runs"
            ),
        }
    }

    async fn apply_egress_proxy(&self, session: &Session) {
        let label = self.egress_name();
        let join = session.network;
        self.apply_proxy(session, ProxyKind::Egress, join, label)
            .await;
    }

    async fn apply_mcp_proxy(&self, session: &Session) {
        let label = self.mcp_name();
        let join = self.settings.mcp.configures();
        self.apply_proxy(session, ProxyKind::Mcp, join, label).await;
    }

    async fn apply_pinned_proxy(&self, session: &Session) {
        let label = self.pinned_name();
        self.apply_proxy(session, ProxyKind::Pinned, true, label)
            .await;
    }

    async fn apply_key_proxy(&self, session: &Session) {
        let name = self.key_name();
        let running = match self
            .call(
                Step::Network,
                Operation::Exists {
                    subject: ExistsSubject::ContainerRunning,
                    name: name.to_string(),
                },
            )
            .await
        {
            Ok(Outcome::Exists { exists }) => exists,
            Ok(other) => {
                tracing::warn!(
                    target: "holosmith::backend",
                    session = %session.id,
                    proxy = %name,
                    outcome = ?other,
                    "the key proxy's running state was not answered as an exists reply"
                );
                return;
            }
            Err(error) => {
                tracing::warn!(
                    target: "holosmith::backend",
                    session = %session.id,
                    proxy = %name,
                    %error,
                    "the key proxy's running state could not be asked"
                );
                return;
            }
        };
        if !running {
            tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %name,
                "the key proxy is not running, so this session's model calls will fail at its proxy address"
            );
            return;
        }
        if let Err(error) = self
            .call(
                Step::Network,
                Operation::AttachProxy {
                    session_id: session.id.clone(),
                    proxy: ProxyKind::Key,
                },
            )
            .await
        {
            tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %name,
                %error,
                "the key proxy could not be joined to this session's network: its model calls will fail"
            );
        }
    }

    async fn provision_container(
        &self,
        session: &Session,
        notes: Option<StepNotes>,
    ) -> Result<Provisioned, BackendError> {
        let _start = self.start_lock(&session.id).await;
        let unattached_devices = self.start_container(session, notes).await?;
        if unattached_devices.is_empty() {
            Ok(Provisioned::Nothing)
        } else {
            Ok(Provisioned::DeviceNotice { unattached_devices })
        }
    }

    async fn start_container(
        &self,
        session: &Session,
        mut notes: Option<StepNotes>,
    ) -> Result<Vec<String>, BackendError> {
        let helper = self.helper();
        let home = agent::home(&self.settings.data_root, &session.id);
        // The agent directory is a mount source for the container step and the session directory holds the live
        // log; make it before asking the broker to resolve or probe an image, so a failed probe leaves the session's
        // directory where the launch record and teardown expect it.
        agent::ensure_home(&home, session).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent directory {} could not be made ({error})",
                home.display()
            ))
        })?;
        // Build/probe the project's image and read the two facts the launch needs. While that blocks, poll the
        // broker's current build phrase so the session row says `building hs-foo:…` rather than sitting silent.
        let image_outcome =
            Self::session_image_with_progress(&self.client, &session.project, &mut notes).await?;
        let (image, pi_version, subagents) = match image_outcome {
            Outcome::SessionImage {
                image,
                pi_version,
                subagents,
            } => (image, pi_version, subagents),
            other => {
                return Err(BackendError::failed(format!(
                    "the container step: the broker answered {other:?} for the session image"
                )));
            }
        };
        let version = agent::version_check(&image, &pi_version)
            .map_err(|sentence| BackendError::failed(format!("the container step: {sentence}")))?;
        let store = KeyStore::from_data_root(&self.settings.data_root);
        let dummy = store.dummy_for(&session.id).map_err(|error| {
            BackendError::failed(format!(
                "the container step: this session's dummy key could not be stored ({error})"
            ))
        })?;
        let secrets = store.load().map_err(|error| {
            BackendError::failed(format!(
                "the container step: the key store {} could not be read ({error}); repair or remove it, then resume this session",
                store.path().display()
            ))
        })?;
        let models = home.join("models.json");
        std::fs::write(&models, key::models(&secrets, &dummy)).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's models file {} could not be written ({error})",
                models.display()
            ))
        })?;
        let mcp = home.join(mcpproxy::CLIENT_FILE);
        write_mcp_config(&mcp, self.settings.mcp, &dummy).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's MCP file {} could not be written or removed ({error})",
                mcp.display()
            ))
        })?;
        let author = home.join(GIT_CONFIG_FILE);
        write_git_config(&author).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's gitconfig {} could not be written ({error})",
                author.display()
            ))
        })?;
        let subagent_config = home.join(agent::SUBAGENT_CONFIG);
        write_subagent_config(&subagent_config, &self.settings.agent_config).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's subagent config {} could not be written ({error})",
                subagent_config.display()
            ))
        })?;
        agent::write_environment(&home).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's instructions in {} could not be written ({error})",
                home.display()
            ))
        })?;
        let resources = crate::container::configured_resources(
            &self.settings.agent_config.skill_dirs,
            &self.settings.agent_config.prompt_dirs,
        );
        crate::container::create_resource_dirs(&home, &resources).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's resource mount targets in {} could not be made ({error})",
                home.display()
            ))
        })?;
        crate::container::mounts_for(
            &self.settings,
            &session.project,
            &session.id,
            home.clone(),
            &helper,
        )
        .check()
        .map_err(|missing| BackendError::failed(format!("the container step: {missing}")))?;
        let repository = self.settings.projects_root.join(&session.project);
        let project_file = crate::projectfile::read(&repository).map_err(|problems| {
            BackendError::failed(format!(
                "the container step: {} could not be read: {problems}",
                repository.join(crate::projectfile::FILE).display()
            ))
        })?;
        let request = SessionRequest {
            session_id: session.id.clone(),
            project: session.project.clone(),
            model: session.model.clone(),
            thinking: session.thinking.clone(),
            helper: helper.clone(),
            runtime: project_file
                .session
                .runtime
                .as_ref()
                .map(|runtime| runtime.as_str().to_string()),
            devices: project_file
                .session
                .devices
                .iter()
                .map(|device| device.as_str().to_string())
                .collect(),
            subagents,
            mounts: Vec::new(),
            resources,
        };
        // Remove any leftover session container and companion containers, then create the new one through the
        // broker's policy.
        self.remove_container(session).await;
        let created = self
            .call(
                Step::Container,
                Operation::CreateSession { session: request },
            )
            .await?;
        let (name, unattached_devices) = match created {
            Outcome::Created {
                name,
                unattached_devices,
            } => (name, unattached_devices),
            other => {
                return Err(BackendError::failed(format!(
                    "the container step: the broker answered {other:?} for creating the session"
                )));
            }
        };
        // Every declared companion starts with the session, before the agent is attached. A companion failure
        // refuses this create: the controller's companion lifecycle has already removed any partial companions,
        // and the container created above is removed so no partial session resource survives.
        if let Err(error) = self.companions.start(session).await {
            self.supersede_agent(&session.id);
            let _ = self
                .call(
                    Step::Container,
                    Operation::RemoveSession {
                        session_id: session.id.clone(),
                    },
                )
                .await;
            return Err(BackendError::failed(format!("the container step: {error}")));
        }
        self.supersede_agent(&session.id);
        self.log.append(
            &session.id,
            &agent::launch_line(&image, &version, subagents, session, &home, &helper),
        );
        let connection = self
            .client
            .attach(&session.id)
            .await
            .map_err(|error| backend_error(Step::Container, error))?;
        let (mut reader, mut writer) = connection.into_split();
        let (stream_agent, mut input_rx, mut feed, exit) =
            StreamAgent::channel(&session.id, self.recording.clone());
        let writer_session = session.id.clone();
        let writer_task = tokio::spawn(async move {
            while let Some(bytes) = input_rx.recv().await {
                if let Err(error) = writer.write(&StreamMessage::Input { bytes }).await {
                    tracing::warn!(
                        target: "holosmith::backend",
                        session = %writer_session,
                        %error,
                        "the terminal input stream failed; closing the pane's input path"
                    );
                    break;
                }
            }
        });
        tokio::spawn(async move {
            let mut code = -1;
            loop {
                match reader.read().await {
                    Ok(Some(StreamMessage::Output { bytes })) => feed.output(&bytes).await,
                    Ok(Some(StreamMessage::Error { bytes })) => feed.error(&bytes),
                    Ok(Some(StreamMessage::Exited { code: exited })) => {
                        code = exited;
                        break;
                    }
                    Ok(Some(StreamMessage::Input { .. })) => {}
                    Ok(None) => break,
                    Err(error) => {
                        feed.error(error.sentence().as_bytes());
                        break;
                    }
                }
            }
            writer_task.abort();
            feed.finish(code);
        });
        let generation = {
            let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
            let generation = agents
                .get(&session.id)
                .map(|launched| launched.generation)
                .unwrap_or(0)
                + 1;
            agents.insert(
                session.id.clone(),
                Launched {
                    generation,
                    agent: Arc::new(stream_agent),
                    exit: Some(exit),
                },
            );
            generation
        };
        tracing::debug!(
            target: "holosmith::backend",
            session = %session.id,
            container = %name,
            pi = %version,
            generation,
            "the agent is attached through the broker"
        );
        Ok(unattached_devices)
    }

    async fn provision_agent(&self, session: &Session) -> Result<Provisioned, BackendError> {
        let some = self.agent(&session.id).ok_or_else(|| {
            BackendError::failed("the pi step: this session has no agent process".to_string())
        })?;
        some.first_bytes()
            .await
            .map_err(|error| BackendError::failed(format!("the pi step: {error}")))?;
        tracing::debug!(
            target: "holosmith::backend",
            session = %session.id,
            "the terminal has drawn its first bytes"
        );
        Ok(Provisioned::Nothing)
    }

    async fn provision_worktree(&self, session: &Session) -> Result<Provisioned, BackendError> {
        let worktree = self.worktree(session);
        let base = session.base_commit.clone();
        let (worktree, ensured) = Self::blocking(Step::Worktree, move || {
            let ensured = worktree.ensure(base.as_deref())?;
            Ok((worktree, ensured))
        })
        .await?;
        tracing::debug!(
            target: "holosmith::backend",
            session = %session.id,
            worktree = %worktree.path.display(),
            branch = %worktree.branch,
            base_commit = %ensured.base_commit,
            created = ensured.created,
            "the worktree is ready"
        );
        Ok(Provisioned::Worktree {
            path: worktree.path.to_string_lossy().into_owned(),
            base_commit: ensured.base_commit,
            created: ensured.created,
        })
    }

    async fn remove_worktree(&self, session: &Session) -> Result<(), BackendError> {
        let worktree = self.worktree(session);
        Self::blocking(Step::Worktree, move || worktree.remove()).await
    }

    /// Ask the broker's trusted helper to adopt the worktree's host owner.
    ///
    /// The host owner is the data root's owner — the account this controller runs as and the identity the session
    /// container is given — so a root-in-userns write is returned to the same account that must read and remove the
    /// tree. A missing data root or a broker refusal is an error the hook logs; it never fails a stop, merge or
    /// delete by itself.
    pub async fn adopt_worktree(&self, session: &Session) -> Result<(), BackendError> {
        let (owner_uid, owner_gid) = holosmith_core::container::owner_of(&self.settings.data_root)
            .ok_or_else(|| {
                BackendError::failed(format!(
                    "the worktree step: the owner of the data root {} could not be read",
                    self.settings.data_root.display()
                ))
            })?;
        let outcome = self
            .call(
                Step::Worktree,
                Operation::AdoptWorktree {
                    session_id: session.id.clone(),
                    project: session.project.clone(),
                    owner_uid,
                    owner_gid,
                },
            )
            .await?;
        match outcome {
            Outcome::Ok => Ok(()),
            other => Err(BackendError::failed(format!(
                "the worktree step: the broker answered {other:?} for adopting the worktree's owner"
            ))),
        }
    }

    async fn remove_container(&self, session: &Session) {
        self.supersede_agent(&session.id);
        if let Err(error) = self.companions.remove(session).await {
            tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                %error,
                "the session's companion containers could not be removed"
            );
        }
        let name = container_name(&session.id);
        match self
            .call(
                Step::Container,
                Operation::RemoveSession {
                    session_id: session.id.clone(),
                },
            )
            .await
        {
            Ok(_) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                container = %name,
                "the session container was removed"
            ),
            Err(error) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                %error,
                "the session's container could not be removed"
            ),
        }
    }

    async fn remove_session_storage(&self, session: &Session) {
        match self
            .call(
                Step::Container,
                Operation::RemoveSessionStorage {
                    session_id: session.id.clone(),
                },
            )
            .await
        {
            Ok(Outcome::Ok) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                "the session's Docker storage was cleaned through the broker"
            ),
            Ok(other) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                outcome = ?other,
                "the broker answered an unexpected outcome for cleaning the session's Docker storage"
            ),
            Err(error) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                %error,
                "the session's Docker storage could not be cleaned through the broker; the host removal and the next startup sweep will retry"
            ),
        }
    }

    fn remove_session_dir(&self, session: &Session) {
        let directory = crate::exit::session_dir(&self.settings.data_root, &session.id);
        match std::fs::remove_dir_all(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                path = %directory.display(),
                %error,
                "the session's directory could not be removed"
            ),
        }
    }

    async fn remove_network(&self, session: &Session) {
        let name = self.network(session);
        for proxy in [
            ProxyKind::Egress,
            ProxyKind::Key,
            ProxyKind::Mcp,
            ProxyKind::Pinned,
        ] {
            let _ = self
                .call(
                    Step::Network,
                    Operation::DetachProxy {
                        session_id: session.id.clone(),
                        proxy,
                    },
                )
                .await;
        }
        match self
            .call(
                Step::Network,
                Operation::RemoveNetwork {
                    network: NetworkKind::Session {
                        session_id: session.id.clone(),
                    },
                },
            )
            .await
        {
            Ok(_) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                network = %name,
                "the session network was removed"
            ),
            Err(error) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                %error,
                "the session's network could not be removed"
            ),
        }
    }
}

fn backend_error(step: Step, error: BrokerError) -> BackendError {
    let fetch = error.fetch().and_then(crate::images::Fetch::parse);
    BackendError::failed_by_fetch(format!("the {step} step: {error}"), fetch)
}

impl SessionBackend for BrokerBackend {
    async fn provision(
        &self,
        session: &Session,
        step: Step,
        notes: Option<StepNotes>,
    ) -> Result<Provisioned, BackendError> {
        match step {
            Step::Worktree => self.provision_worktree(session).await,
            Step::Network => self.provision_network(session).await,
            Step::Container => self.provision_container(session, notes).await,
            Step::Pi => self.provision_agent(session).await,
        }
    }

    async fn undo(&self, session: &Session, step: Step) -> Result<(), BackendError> {
        match step {
            Step::Worktree => self.remove_worktree(session).await,
            Step::Container => {
                let _start = self.start_lock(&session.id).await;
                self.remove_container(session).await;
                Ok(())
            }
            Step::Network => {
                self.remove_network(session).await;
                Ok(())
            }
            Step::Pi => Ok(()),
        }
    }

    async fn stop(&self, session: &Session) -> Result<(), BackendError> {
        if let Err(error) = self.companions.stop(session).await {
            tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                %error,
                "the session's companion containers could not be stopped through the companion lifecycle; the session stop still runs"
            );
        }
        let stopped = match self
            .call(
                Step::Container,
                Operation::StopSession {
                    session_id: session.id.clone(),
                },
            )
            .await
        {
            Ok(Outcome::Stopped { stopped }) => {
                if !stopped {
                    tracing::debug!(
                        target: "holosmith::backend",
                        session = %session.id,
                        "there was no container to stop"
                    );
                }
                Ok(())
            }
            Ok(other) => Err(BackendError::failed(format!(
                "the container step: the broker answered {other:?} for stopping the session"
            ))),
            Err(error) => Err(error),
        };
        // Adopt regardless of whether the stop itself succeeded: a container that refused to stop may still have
        // written root-owned entries, and a stop must not fail because the best-effort ownership helper did not run.
        if let Err(error) = BrokerBackend::adopt_worktree(self, session).await {
            tracing::warn!(
                target: "holosmith::stop",
                session = %session.id,
                %error,
                "the session's worktree ownership could not be adopted after the stop"
            );
        }
        stopped
    }

    async fn adopt_worktree(&self, session: &Session) -> Result<(), BackendError> {
        BrokerBackend::adopt_worktree(self, session).await
    }

    async fn resume(&self, session: &Session) -> Result<(), BackendError> {
        let _start = self.start_lock(&session.id).await;
        let outcome = self
            .call(
                Step::Network,
                Operation::EnsureNetwork {
                    network: NetworkKind::Session {
                        session_id: session.id.clone(),
                    },
                },
            )
            .await?;
        if !matches!(outcome, Outcome::Ok) {
            return Err(BackendError::failed(format!(
                "the network step: the broker answered {outcome:?} for ensuring the session network"
            )));
        }
        self.apply_egress_proxy(session).await;
        self.apply_mcp_proxy(session).await;
        self.apply_pinned_proxy(session).await;
        self.start_container(session, None).await.map(|_| ())
    }

    async fn delete(&self, session: &Session) -> Result<(), BackendError> {
        let _start = self.start_lock(&session.id).await;
        self.forget_agent(&session.id);
        self.remove_container(session).await;
        self.remove_network(session).await;
        self.remove_session_storage(session).await;
        crate::session_host::delete::adopt_before_worktree_removal(self, session).await;
        if let Err(error) = self.remove_worktree(session).await {
            tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                %error,
                "the session's worktree and branch could not all be removed; the row goes and the startup sweep takes what is left"
            );
        }
        self.remove_session_dir(session);
        Ok(())
    }

    async fn terminal(&self, session: &Session) -> Option<crate::agent::Terminal> {
        self.agent(&session.id).map(|agent| agent.terminal())
    }

    async fn supervise(&self, session: &Session) -> Option<ExitWatcher> {
        let (receiver, generation) = {
            let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
            let launched = agents.get_mut(&session.id)?;
            (launched.exit.take()?, launched.generation)
        };
        let registry = Arc::clone(&self.agents);
        let session_id = session.id.clone();
        let companions = self.companions.clone();
        let ended_session = session.clone();
        let (sender, watcher) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let end = match receiver.await {
                Ok(exit) => {
                    let current = {
                        let agents = registry.lock().unwrap_or_else(PoisonError::into_inner);
                        agents.get(&session_id).map(|launched| launched.generation)
                    };
                    if current == Some(generation) {
                        // The agent process ended on its own (cleanly or unexpectedly): stop its companions
                        // before recording the exit, so devices and ports are released with the session.
                        if let Err(error) = companions.stop(&ended_session).await {
                            tracing::warn!(
                                target: "holosmith::backend",
                                session = %session_id,
                                %error,
                                "the exited session's companion containers could not be stopped"
                            );
                        }
                        ProcessEnd::Exited {
                            code: exit.code,
                            terminal: exit.terminal,
                            errors: exit.errors,
                        }
                    } else {
                        ProcessEnd::NotCurrent
                    }
                }
                Err(_) => ProcessEnd::NotCurrent,
            };
            let _ = sender.send(end);
        });
        Some(ExitWatcher::new(watcher))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum McpConfig {
    Written(PathBuf),
    Removed(PathBuf),
    Nothing,
}

fn write_mcp_config(path: &Path, mode: LinearMcp, dummy: &str) -> std::io::Result<McpConfig> {
    let text = match mcpproxy::client_config(mode, dummy) {
        Ok(Some(text)) => text,
        Ok(None) => {
            return match std::fs::remove_file(path) {
                Ok(()) => Ok(McpConfig::Removed(path.to_path_buf())),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    Ok(McpConfig::Nothing)
                }
                Err(error) => Err(error),
            };
        }
        Err(sentence) => return Err(std::io::Error::other(sentence)),
    };
    std::fs::write(path, text)?;
    Ok(McpConfig::Written(path.to_path_buf()))
}

fn write_git_config(path: &Path) -> std::io::Result<()> {
    std::fs::write(path, crate::container::git_config())
}

fn write_subagent_config(path: &Path, agent: &crate::config::Agent) -> std::io::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    std::fs::write(path, crate::agent::subagent_config(agent))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sessions::Status;

    fn scratch(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-broker-backend-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("scratch");
        path
    }

    #[test]
    fn the_default_session_helper_is_the_shared_data_root_path() {
        let dir = scratch("default-helper");
        let data = dir.join("data");
        let backend = BrokerBackend::for_test(
            ContainerSettings::at(dir.join("projects"), &data),
            Arc::new(broker_client::FakeBroker::new()),
        );
        assert_eq!(
            backend.helper(),
            holosmith_core::container::session_helper_path(&data)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_mcp_file_is_written_from_the_key_and_off_removes_it() {
        let dir = scratch("mcp");
        let path = dir.join(mcpproxy::CLIENT_FILE);
        assert_eq!(
            write_mcp_config(&path, LinearMcp::Write, "hs-dummy-test").expect("write"),
            McpConfig::Written(path.clone())
        );
        assert_eq!(
            write_mcp_config(&path, LinearMcp::Off, "hs-dummy-test").expect("remove"),
            McpConfig::Removed(path.clone())
        );
        assert_eq!(
            write_mcp_config(&path, LinearMcp::Off, "hs-dummy-test").expect("nothing"),
            McpConfig::Nothing
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct Notes(Arc<Mutex<Vec<String>>>);

    impl crate::progress::Progress for Notes {
        fn note(&mut self, _label: &str, phrase: &str) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(phrase.to_string());
        }
    }

    #[test]
    fn a_slow_image_build_reports_progress_through_the_step_notes() {
        let dir = scratch("progress");
        let projects = dir.join("projects");
        let data = dir.join("data");
        let helper = dir.join("holosmith");
        let id = "0123456789abcdef";
        std::fs::create_dir_all(projects.join("holosmith/.git/hooks")).expect("repo");
        std::fs::write(projects.join("holosmith/.git/config"), "").expect("config");
        std::fs::create_dir_all(projects.join(".worktrees").join(id)).expect("worktree");
        std::fs::create_dir_all(data.join("sessions").join(id).join("pi-home")).expect("home");
        std::fs::create_dir_all(data.join("secrets")).expect("secrets");
        std::fs::write(data.join("secrets/keys.toml"), "").expect("keys");
        std::fs::write(&helper, "#!/bin/sh\nexit 0\n").expect("helper");
        let fake = broker_client::FakeBroker::new();
        let gate = fake.pause_session_image();
        let backend = BrokerBackend::for_test(
            ContainerSettings::at(&projects, &data),
            Arc::new(fake.clone()),
        )
        .with_helper(&helper);
        let session = Session {
            id: id.to_string(),
            project: "holosmith".to_string(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            worktree: String::new(),
            base_commit: None,
            status: Status::Starting,
            status_reason: None,
            status_fetch: None,
            device_notice: None,
            client_key: None,
            network: false,
            created_at: 1_760_000_000,
            last_active_at: 1_760_000_000,
            stopped_at: None,
            usage_in: 0,
            usage_out: 0,
        };
        let seen = Arc::new(Mutex::new(Vec::new()));
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(async {
            let worker = backend.clone();
            let row = session.clone();
            let observed = Arc::clone(&seen);
            let task = tokio::spawn(async move {
                worker
                    .provision(
                        &row,
                        Step::Container,
                        Some(Box::new(Notes(observed)) as StepNotes),
                    )
                    .await
            });
            fake.set_image_progress(Some("building hs-holosmith:deadbeef"));
            for _ in 0..100 {
                if seen
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .iter()
                    .any(|phrase| phrase == "building hs-holosmith:deadbeef")
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert!(
                seen.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .iter()
                    .any(|phrase| phrase == "building hs-holosmith:deadbeef"),
                "the slow image step reported no progress: {:?}",
                seen.lock().unwrap_or_else(PoisonError::into_inner)
            );
            gate.notify_one();
            tokio::time::timeout(std::time::Duration::from_secs(5), task)
                .await
                .expect("the container step finishes")
                .expect("the task joins")
                .expect("the container step works");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_nothing_launched_has_no_terminal_or_watcher() {
        let dir = scratch("empty");
        let fake: Arc<dyn BrokerPort> = Arc::new(broker_client::FakeBroker::new());
        let backend = BrokerBackend::for_test(
            ContainerSettings::at(dir.join("projects"), dir.join("data")),
            fake,
        );
        let session = Session {
            id: "0123456789abcdef".to_string(),
            project: "holosmith".to_string(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            worktree: String::new(),
            base_commit: None,
            status: Status::Starting,
            status_reason: None,
            status_fetch: None,
            device_notice: None,
            client_key: None,
            network: false,
            created_at: 1_760_000_000,
            last_active_at: 1_760_000_000,
            stopped_at: None,
            usage_in: 0,
            usage_out: 0,
        };
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(async {
            assert!(backend.terminal(&session).await.is_none());
            assert!(backend.supervise(&session).await.is_none());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
