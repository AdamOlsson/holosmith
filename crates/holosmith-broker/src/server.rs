//! The broker's semantic request handler and its Unix-socket server.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use holosmith_core::broker_protocol::{
    ExistsSubject, InspectSubject, NetworkKind, Operation, Outcome, ProxyKind, Reply, Request,
    SessionRequest, StreamMessage, UPDATER_CONTAINER_NAME,
};

use holosmith_core::device::DeviceCatalog;
use holosmith_core::retrospect as shared;

use crate::containers::{companion, session};
use crate::docker::{ContainerState, Docker, DockerError};
use crate::images::{self, BuildError};
use crate::policy::{self, Refusal};
use crate::settings::Settings;

const START_TIMEOUT: Duration = Duration::from_secs(90);

/// The broker Docker port's runtime list, adapted to the policy's availability seam.
struct DockerRuntimes<'a>(&'a dyn Docker);

impl policy::runtimes::RuntimeAvailability for DockerRuntimes<'_> {
    fn runtimes(&self) -> Result<Vec<String>, Refusal> {
        self.0.runtimes().map_err(docker_refusal)
    }
}

/// The broker Docker port's device filesystem, adapted to the core catalogue's adapter seam.
struct DockerDevices<'a>(&'a dyn Docker);

impl holosmith_core::device::DeviceFilesystem for DockerDevices<'_> {
    fn present(&self, path: &Path) -> bool {
        self.0.device_present(path)
    }
}

/// The broker: pure policy, container composition and one Docker adapter behind `handle`.
pub struct Broker {
    settings: Settings,
    docker: Arc<dyn Docker>,
    /// What each project's running image build is doing, polled by the controller for the session row.
    progress: Arc<Mutex<HashMap<String, String>>>,
    /// The two launch facts already probed for an image, so a routine start does not run two containers for them.
    image_facts: Mutex<HashMap<String, (String, bool)>>,
    /// Serialises an updater launch: the exists-check and the detached run are one decision across connections.
    update_launch: Mutex<()>,
}

/// The image-build progress sink: one phrase per project, read by `Operation::ImageProgress`.
struct BrokerProgress {
    project: String,
    progress: Arc<Mutex<HashMap<String, String>>>,
}

impl crate::progress::Progress for BrokerProgress {
    fn note(&mut self, _label: &str, phrase: &str) {
        self.progress
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(self.project.clone(), phrase.to_string());
    }
}

impl Broker {
    pub fn new(settings: Settings, docker: Arc<dyn Docker>) -> Self {
        Self {
            settings,
            docker,
            progress: Arc::new(Mutex::new(HashMap::new())),
            image_facts: Mutex::new(HashMap::new()),
            update_launch: Mutex::new(()),
        }
    }

    /// Handle one semantic request and answer one semantic reply. Every refusal is a code and sentence.
    pub fn handle(&self, request: Request) -> Reply {
        match self.dispatch(&request.operation) {
            Ok(outcome) => Reply {
                id: request.id,
                outcome,
            },
            Err(refusal) => {
                Reply::refused_with_fetch(request.id, refusal.code, refusal.sentence, refusal.fetch)
            }
        }
    }

    fn dispatch(&self, operation: &Operation) -> Result<Outcome, Refusal> {
        match operation {
            Operation::Ping => self.ping(),
            Operation::ImageProgress { project } => self.image_progress(project),
            Operation::List { prefix } => self.list(prefix),
            Operation::Sweep { prefix } => self.sweep(prefix),
            Operation::EnsureNetwork { network } => self.ensure_network(network),
            Operation::RemoveNetwork { network } => self.remove_network(network),
            Operation::CreateSession { session } => self.create_session(session),
            Operation::StartSession { session_id } => {
                let name = policy::networks::session_container_name(session_id)?;
                self.docker.start_container(&name).map_err(docker_refusal)?;
                Ok(Outcome::Started { name })
            }
            Operation::SessionImage { project } => self.session_image(project),
            Operation::AttachSession { session_id } => {
                let name = policy::networks::session_container_name(session_id)?;
                let state = self.docker.container_state(&name).map_err(docker_refusal)?;
                if !state.exists {
                    return Err(Refusal::new(
                        "unknown_session",
                        format!("there is no session container named {name}"),
                    ));
                }
                Ok(Outcome::Attached { name })
            }
            Operation::StopSession { session_id } => {
                let name = policy::networks::session_container_name(session_id)?;
                let companions = self.stop_session_companions(session_id);
                let stopped = self.docker.stop_container(&name).map_err(docker_refusal);
                match (stopped, companions) {
                    (Ok(stopped), Ok(())) => Ok(Outcome::Stopped { stopped }),
                    (Ok(_), Err(error)) => Err(error),
                    (Err(error), Ok(())) => Err(error),
                    (Err(session), Err(companions)) => Err(combine_refusals(session, companions)),
                }
            }
            Operation::RemoveSession { session_id } => {
                let name = policy::networks::session_container_name(session_id)?;
                let companions = self.remove_session_companions(session_id);
                let removed = self.docker.remove_container(&name).map_err(docker_refusal);
                match (removed, companions) {
                    (Ok(_), Ok(())) => Ok(Outcome::Ok),
                    (Ok(_), Err(error)) => Err(error),
                    (Err(error), Ok(())) => Err(error),
                    (Err(session), Err(companions)) => Err(combine_refusals(session, companions)),
                }
            }
            Operation::RemoveSessionStorage { session_id } => {
                self.remove_session_storage(session_id)
            }
            Operation::MeasureSessionStorage { session_id } => {
                self.measure_session_storage(session_id)
            }
            Operation::AdoptWorktree {
                session_id,
                project,
                owner_uid,
                owner_gid,
            } => self.adopt_worktree(session_id, project, *owner_uid, *owner_gid),
            Operation::AttachProxy { session_id, proxy } => self.attach_proxy(session_id, *proxy),
            Operation::DetachProxy { session_id, proxy } => self.detach_proxy(session_id, *proxy),
            Operation::BuildProjectImage { project, force } => {
                let currency = currency(*force);
                let artifact = self.artifact()?;
                let mut silent = crate::progress::Silent;
                let built = images::imagebuild::build_project(
                    self.docker.as_ref(),
                    &self.settings,
                    project,
                    currency,
                    &artifact,
                    &mut silent,
                )
                .map_err(build_refusal)?;
                Ok(Outcome::Built {
                    sentence: built.sentence,
                    images: built.images,
                })
            }
            Operation::BuildCompanionImage {
                project,
                companion,
                force,
            } => {
                let runtimes = DockerRuntimes(self.docker.as_ref());
                let devices = DockerDevices(self.docker.as_ref());
                let catalog = self.project_devices(project)?;
                let validated = policy::companion::validate_with(
                    &self.settings,
                    project,
                    companion,
                    &runtimes,
                    &devices,
                    &catalog,
                )?;
                let artifact = self.artifact()?;
                let built = images::imagebuild::build_companion(
                    self.docker.as_ref(),
                    &self.settings,
                    project,
                    &validated.companion,
                    currency(*force),
                    &artifact,
                )
                .map_err(build_refusal)?;
                Ok(Outcome::Built {
                    sentence: built.sentence,
                    images: built.images,
                })
            }
            Operation::CreateCompanion {
                session_id,
                project,
                companion,
            } => self.create_companion(session_id, project, companion),
            Operation::StopCompanions { session_id } => {
                self.stop_session_companions(session_id)?;
                Ok(Outcome::Ok)
            }
            Operation::RemoveCompanions { session_id } => {
                self.remove_session_companions(session_id)?;
                Ok(Outcome::Ok)
            }
            Operation::Inspect { subject, name } => self.inspect(*subject, name),
            Operation::Exists { subject, name } => self.exists(*subject, name),
            Operation::SelfTest => {
                let run = crate::selftest::run(&self.settings, self.docker.as_ref());
                Ok(Outcome::SelfTest {
                    result: run.outcome.into(),
                    diagnostics: run.diagnostics,
                })
            }
            Operation::RunRetrospect => self.run_retrospect(),
            Operation::CleanupRetrospect => self.cleanup_retrospect(),
            Operation::LaunchUpdater => self.launch_updater(),
        }
    }

    /// Ensure the Retrospective's base image is present, building the embedded base when it is the configured one.
    fn ensure_retrospect_image(&self) -> Result<(), Refusal> {
        let image = &self.settings.config.base_image;
        if self.docker.image_exists(image).map_err(docker_refusal)? {
            return Ok(());
        }
        if *image == images::base_image() {
            let artifact = self.artifact()?;
            let images = images::PortImages(self.docker.as_ref());
            let container_settings =
                crate::containers::ContainerSettings::of(&self.settings.config);
            let mut silent = crate::progress::Silent;
            images::imagebuild::ensure_base(
                &images,
                &container_settings,
                images::imagebuild::Currency::Missing,
                &mut silent,
                &artifact,
            )
            .map_err(build_refusal)?;
        }
        if !self.docker.image_exists(image).map_err(docker_refusal)? {
            return Err(Refusal::new(
                "image_missing",
                format!(
                    "the image {image} is not on this machine and could not be built, so the Retrospective has no base image to run"
                ),
            ));
        }
        Ok(())
    }

    /// Run the Retrospective cleanup on a best-effort path, making a failure visible on the broker's stderr
    /// instead of discarding it.
    fn cleanup_retrospect_best_effort(&self, when: &str) {
        if let Err(error) = self.cleanup_retrospect_resources() {
            eprintln!(
                "holosmith-broker: the Retrospective cleanup {when} failed: {}",
                error.sentence
            );
        }
    }

    /// Remove the Retrospective's container, detach `key-proxy` and remove its fixed network.
    ///
    /// Absent resources are ordinary answers (`false`), not failures. A Docker error is aggregated so a failure
    /// to remove one resource does not skip the other two.
    fn cleanup_retrospect_resources(&self) -> Result<(), Refusal> {
        let mut failures = Vec::new();
        if let Err(error) = self.docker.remove_container(shared::CONTAINER_NAME) {
            failures.push(format!("container ({})", error.operation));
        }
        if let Err(error) = self
            .docker
            .leave_network(shared::NETWORK_NAME, crate::proxies::KEY_PROXY_NAME)
        {
            failures.push(format!("key-proxy detach ({})", error.operation));
        }
        if let Err(error) = self.docker.remove_network(shared::NETWORK_NAME) {
            failures.push(format!("network ({})", error.operation));
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Refusal::new(
                "docker_failed",
                format!(
                    "the Docker daemon could not clean up every Retrospective resource: {}",
                    failures.join("; ")
                ),
            ))
        }
    }

    fn run_retrospect(&self) -> Result<Outcome, Refusal> {
        let container = crate::containers::RetrospectContainer::build(&self.settings)?;
        let key_state = self
            .docker
            .container_state(crate::proxies::KEY_PROXY_NAME)
            .map_err(docker_refusal)?;
        policy::retrospect::check_key_proxy(key_state.exists, key_state.running)?;
        self.ensure_retrospect_image()?;
        // A stale container or network from a killed run would hold the fixed names; best effort before launch.
        self.cleanup_retrospect_best_effort("before launch");
        self.docker
            .create_network(shared::NETWORK_NAME, true)
            .map_err(docker_refusal)?;
        if let Err(error) = self.docker.join_network(
            shared::NETWORK_NAME,
            crate::proxies::KEY_PROXY_NAME,
            crate::proxies::KEY_PROXY_ALIAS,
        ) {
            self.cleanup_retrospect_best_effort("after a failed key-proxy attach");
            return Err(docker_refusal(error));
        }
        let run = self.docker.run_oneshot(
            &container.run_args(),
            Duration::from_secs(shared::RUN_TIMEOUT_SECS),
        );
        // Always tear down on every outcome; a cleanup failure must not mask a completed run's result because
        // boot cleanup retries leaked fixed names.
        self.cleanup_retrospect_best_effort("after the run");
        match run {
            Ok(Some(result)) => Ok(Outcome::Retrospect {
                exit_code: result.code,
                diagnostics: result.output,
            }),
            Ok(None) => Err(Refusal::new(
                "retrospect_timeout",
                format!(
                    "the Retrospective container did not finish within {}s and was stopped",
                    shared::RUN_TIMEOUT_SECS
                ),
            )),
            Err(error) => match resource_mount_refusal(&container.resources, &error) {
                Some(refusal) => Err(refusal),
                None => Err(docker_refusal(error)),
            },
        }
    }

    fn cleanup_retrospect(&self) -> Result<Outcome, Refusal> {
        policy::networks::validate_name(shared::CONTAINER_NAME)?;
        policy::networks::validate_name(shared::NETWORK_NAME)?;
        self.cleanup_retrospect_resources()?;
        Ok(Outcome::Ok)
    }

    fn launch_updater(&self) -> Result<Outcome, Refusal> {
        if self.settings.update.is_none() {
            return Err(policy::update::unconfigured_refusal());
        }
        let _launch = self
            .update_launch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = self
            .docker
            .container_state(UPDATER_CONTAINER_NAME)
            .map_err(docker_refusal)?;
        if state.exists {
            return Err(Refusal::new(
                "update_running",
                format!(
                    "the updater container {UPDATER_CONTAINER_NAME} already exists, so an update is already in \
                     progress: wait for it to finish before starting another"
                ),
            ));
        }
        let update_dir = self
            .settings
            .config
            .data_root
            .join(policy::update::UPDATE_DIR);
        std::fs::create_dir_all(&update_dir).map_err(|error| {
            Refusal::new(
                "update_dir_failed",
                format!(
                    "the updater directory {} could not be created ({error}): check the data root and try again",
                    update_dir.display()
                ),
            )
        })?;
        if !self
            .docker
            .image_exists(policy::update::UPDATER_IMAGE)
            .map_err(docker_refusal)?
        {
            return Err(Refusal::new(
                "update_image_missing",
                format!(
                    "the updater image {} is not on this machine, so the update cannot start: build it with \
                     `docker compose --profile updater build updater` and press again",
                    policy::update::UPDATER_IMAGE
                ),
            ));
        }
        let container = crate::containers::UpdaterContainer::build(&self.settings)?;
        if let Err(error) =
            self.docker
                .run_detached(&container.name, &container.run_args(), START_TIMEOUT)
        {
            // Only a stopped container this launch left behind is ours to remove; a running one is a live updater
            // (possibly started just before the CLI answered), which a failed launch must never kill.
            if let Ok(state) = self.docker.container_state(&container.name)
                && state.exists
                && !state.running
            {
                let _ = self.docker.remove_container(&container.name);
            }
            return Err(docker_refusal(error));
        }
        Ok(Outcome::Started {
            name: container.name,
        })
    }

    fn ping(&self) -> Result<Outcome, Refusal> {
        self.docker.ping().map_err(|_| {
            Refusal::new(
                "docker_unavailable",
                "the Docker daemon could not be reached from the broker: start the daemon on this machine, or set \
                 docker_host to a socket it can reach",
            )
        })?;
        Ok(Outcome::Pong)
    }

    fn image_progress(&self, project: &str) -> Result<Outcome, Refusal> {
        if !holosmith_core::project::name_is_valid(project) {
            return Err(Refusal::new(
                "invalid_project",
                format!("`{project}` is not a safe project name"),
            ));
        }
        let note = self
            .progress
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(project)
            .cloned();
        Ok(Outcome::ImageProgress { note })
    }

    fn session_image(&self, project: &str) -> Result<Outcome, Refusal> {
        if !holosmith_core::project::name_is_valid(project) {
            return Err(Refusal::new(
                "invalid_project",
                format!("`{project}` is not a safe project name"),
            ));
        }
        let repository = self.settings.config.projects_root.join(project);
        let resolved =
            images::project_image::resolve(&repository, project, &self.settings.config.base_image)
                .map_err(|problem| Refusal::new("unusable_image", problem.sentence()))?;
        if !self
            .docker
            .image_exists(&resolved.image)
            .map_err(docker_refusal)?
        {
            let artifact = self.artifact()?;
            self.progress
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(project);
            let mut sink = BrokerProgress {
                project: project.to_string(),
                progress: Arc::clone(&self.progress),
            };
            let built = images::imagebuild::ensure_session_image(
                self.docker.as_ref(),
                &self.settings,
                project,
                &artifact,
                &mut sink,
            );
            self.progress
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(project);
            built.map_err(build_refusal)?;
        }
        let cached = self
            .image_facts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&resolved.image)
            .cloned();
        let (pi_version, subagents) = match cached {
            Some(facts) => facts,
            None => {
                let pi_version = self
                    .docker
                    .image_pi_version(&resolved.image)
                    .map_err(docker_refusal)?;
                let subagents = self
                    .docker
                    .image_has_subagents(&resolved.image)
                    .map_err(docker_refusal)?;
                self.image_facts
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(resolved.image.clone(), (pi_version.clone(), subagents));
                (pi_version, subagents)
            }
        };
        Ok(Outcome::SessionImage {
            image: resolved.image,
            pi_version,
            subagents,
        })
    }

    fn attach(
        &self,
        session_id: &str,
    ) -> Result<(String, crate::docker::AttachedProcess), Refusal> {
        let name = policy::networks::session_container_name(session_id)?;
        let state = self.docker.container_state(&name).map_err(docker_refusal)?;
        if !state.exists {
            return Err(Refusal::new(
                "unknown_session",
                format!("there is no session container named {name}"),
            ));
        }
        let attached = self.docker.start_attached(&name).map_err(docker_refusal)?;
        Ok((name, attached))
    }

    fn artifact(&self) -> Result<images::imagebuild::Artifact, Refusal> {
        self.settings
            .product_artifact()
            .map_err(|sentence| Refusal::new("build_failed", sentence))
    }

    fn list(&self, prefix: &str) -> Result<Outcome, Refusal> {
        policy::networks::validate_prefix(prefix)?;
        let containers = self
            .docker
            .list_containers(prefix)
            .map_err(docker_refusal)?;
        let networks = self.docker.list_networks(prefix).map_err(docker_refusal)?;
        let mut names: Vec<String> = containers.into_iter().chain(networks).collect();
        names.sort();
        names.dedup();
        Ok(Outcome::Names { names })
    }

    fn sweep(&self, prefix: &str) -> Result<Outcome, Refusal> {
        policy::networks::validate_prefix(prefix)?;
        let containers = self
            .docker
            .list_containers(prefix)
            .map_err(docker_refusal)?;
        let networks = self.docker.list_networks(prefix).map_err(docker_refusal)?;
        let mut count = 0;
        for name in containers {
            if self
                .docker
                .remove_container(&name)
                .map_err(docker_refusal)?
            {
                count += 1;
            }
        }
        for name in networks {
            if self.docker.remove_network(&name).map_err(docker_refusal)? {
                count += 1;
            }
        }
        Ok(Outcome::Removed { count })
    }

    fn ensure_network(&self, network: &NetworkKind) -> Result<Outcome, Refusal> {
        let (name, internal) = policy::networks::resolve_network(network)?;
        if !self.docker.network_exists(&name).map_err(docker_refusal)? {
            self.docker
                .create_network(&name, internal)
                .map_err(docker_refusal)?;
        }
        Ok(Outcome::Ok)
    }

    fn remove_network(&self, network: &NetworkKind) -> Result<Outcome, Refusal> {
        let (name, _) = policy::networks::resolve_network(network)?;
        let _ = self.docker.remove_network(&name).map_err(docker_refusal)?;
        Ok(Outcome::Ok)
    }

    fn remove_session_storage(&self, session_id: &str) -> Result<Outcome, Refusal> {
        const CLEANUP_TIMEOUT: Duration = Duration::from_secs(30);
        let storage = policy::storage::SessionStorage::of(&self.settings, session_id)?;
        if !storage.docker_dir.exists() {
            return Ok(Outcome::Ok);
        }
        let arguments = crate::containers::storage::cleanup_run_args(
            &self.settings.config.base_image,
            &storage.session_dir,
        );
        let _ = self
            .docker
            .run_ephemeral(&arguments, CLEANUP_TIMEOUT)
            .map_err(docker_refusal)?;
        Ok(Outcome::Ok)
    }

    fn measure_session_storage(&self, session_id: &str) -> Result<Outcome, Refusal> {
        const MEASURE_TIMEOUT: Duration = Duration::from_secs(30);
        let storage = policy::storage::SessionStorage::of(&self.settings, session_id)?;
        if !storage.docker_dir.exists() {
            return Ok(Outcome::StorageSize { kib: 0 });
        }
        let arguments = crate::containers::storage::measure_run_args(
            &self.settings.config.base_image,
            &storage.docker_dir,
        );
        let output = self
            .docker
            .run_ephemeral(&arguments, MEASURE_TIMEOUT)
            .map_err(docker_refusal)?;
        holosmith_core::storage::du_kib(&output)
            .map(|kib| Outcome::StorageSize { kib })
            .ok_or_else(|| {
                Refusal::new(
                    "storage_measure_failed",
                    "the storage measurement helper did not answer a du -sk count".to_string(),
                )
            })
    }

    fn adopt_worktree(
        &self,
        session_id: &str,
        project: &str,
        owner_uid: u32,
        owner_gid: u32,
    ) -> Result<Outcome, Refusal> {
        let storage = policy::worktree::WorktreeStorage::of(&self.settings, project, session_id)?;
        let ownership = crate::worktree_owner::DockerWorktreeOwnership::new(
            self.docker.as_ref(),
            self.settings.config.base_image.clone(),
        );
        let changed = crate::worktree_owner::WorktreeOwnership::adopt(
            &ownership,
            &storage.worktree,
            owner_uid,
            owner_gid,
        )
        .map_err(|error| match error {
            crate::worktree_owner::OwnershipError::Docker(error) => docker_refusal(error),
            other => Refusal::new("worktree_not_allowed", other.to_string()),
        })?;
        let _ = changed;
        Ok(Outcome::Ok)
    }

    fn project_devices(&self, project: &str) -> Result<DeviceCatalog, Refusal> {
        if !holosmith_core::project::name_is_valid(project) {
            return Err(Refusal::new(
                "invalid_project",
                format!("`{project}` is not a safe project name"),
            ));
        }
        let root = self.settings.config.projects_root.join(project);
        let file = holosmith_core::project::read(&root)
            .map_err(|problems| Refusal::new("unusable_image", problems.to_string()))?;
        Ok(DeviceCatalog::from_bindings(&file.devices))
    }

    fn create_session(&self, request: &SessionRequest) -> Result<Outcome, Refusal> {
        let runtimes = DockerRuntimes(self.docker.as_ref());
        let devices = DockerDevices(self.docker.as_ref());
        let catalog = self.project_devices(&request.project)?;
        let (validated, unattached_devices) = match policy::session::validate_with(
            &self.settings,
            request,
            &runtimes,
            &devices,
            &catalog,
        ) {
            Ok(validated) => (validated, Vec::new()),
            Err(refusal) if refusal.code == "device_absent" && !request.devices.is_empty() => {
                // Device config errors and companions stay hard refusals; only an operational absence falls back
                // to creating the container with no requested devices.
                let mut without_devices = request.clone();
                without_devices.devices.clear();
                let validated = policy::session::validate_with(
                    &self.settings,
                    &without_devices,
                    &runtimes,
                    &devices,
                    &catalog,
                )?;
                (validated, request.devices.clone())
            }
            Err(refusal) => return Err(refusal),
        };
        let (_, repository) =
            policy::session::worktree_path(&self.settings, &request.project, &request.session_id);
        let resolved = images::project_image::resolve(
            &repository,
            &request.project,
            &self.settings.config.base_image,
        )
        .map_err(|problem| Refusal::new("unusable_image", problem.sentence()))?;
        if !self
            .docker
            .image_exists(&resolved.image)
            .map_err(docker_refusal)?
        {
            let artifact = self.artifact()?;
            let mut silent = crate::progress::Silent;
            let _ = images::imagebuild::ensure_session_image(
                self.docker.as_ref(),
                &self.settings,
                &request.project,
                &artifact,
                &mut silent,
            )
            .map_err(build_refusal)?;
        }
        if !self
            .docker
            .image_exists(&resolved.image)
            .map_err(docker_refusal)?
        {
            return Err(Refusal::new(
                "image_missing",
                format!(
                    "the image {} is not on this machine and could not be built",
                    resolved.image
                ),
            ));
        }
        let container = session::SessionContainer::from_request(
            &self.settings,
            request,
            &validated,
            resolved.image,
        )?;
        if container.launch() == holosmith_core::container::SessionLaunch::Sysbox {
            policy::storage::SessionStorage::of(&self.settings, &request.session_id)?
                .ensure_docker_dir()?;
        }
        let name = container.name.clone();
        let create = |container: &session::SessionContainer| {
            let arguments = container.run_args(request.subagents);
            self.docker.create_container(&container.name, &arguments)
        };
        let create_refusal =
            |error: DockerError| match resource_mount_refusal(&request.resources, &error) {
                Some(refusal) => refusal,
                None => docker_refusal(error),
            };
        let created = match create(&container) {
            Ok(()) => Ok(unattached_devices),
            Err(error) => {
                // A failed create must not leave a half-created name behind for the retry or a later attempt.
                let _ = self.docker.remove_container(&name);
                let refusal = create_refusal(error);
                if validated.devices.is_empty() {
                    Err(refusal)
                } else {
                    // Docker refused the create while device flags were attached, so retry once with none
                    // and report every requested logical name in request order.
                    let retry = container.without_devices();
                    match create(&retry) {
                        Ok(()) => Ok(request.devices.clone()),
                        Err(error) => {
                            let _ = self.docker.remove_container(&name);
                            Err(create_refusal(error))
                        }
                    }
                }
            }
        };
        Ok(Outcome::Created {
            name,
            unattached_devices: created?,
        })
    }

    fn attach_proxy(&self, session_id: &str, kind: ProxyKind) -> Result<Outcome, Refusal> {
        let network = policy::networks::session_network_name(session_id)?;
        let name = policy::networks::proxy_name(kind);
        let alias = policy::networks::proxy_alias(kind);
        let state = self.docker.container_state(name).map_err(docker_refusal)?;
        if !state.exists || !state.running {
            return Err(Refusal::new(
                "proxy_unavailable",
                format!(
                    "the {} proxy container {name} (service and alias {alias}) must be running before it can be \
                     attached to a session network: start the proxy container and try again",
                    kind.as_str()
                ),
            ));
        }
        self.docker
            .join_network(&network, name, alias)
            .map_err(docker_refusal)?;
        Ok(Outcome::Joined { joined: true })
    }

    fn detach_proxy(&self, session_id: &str, kind: ProxyKind) -> Result<Outcome, Refusal> {
        let network = policy::networks::session_network_name(session_id)?;
        let name = policy::networks::proxy_name(kind);
        let _ = self
            .docker
            .leave_network(&network, name)
            .map_err(docker_refusal)?;
        Ok(Outcome::Joined { joined: false })
    }

    /// Every companion container name belonging to `session_id`, in the broker's deterministic order.
    fn companion_names(&self, session_id: &str) -> Result<Vec<String>, Refusal> {
        policy::networks::validate_session_id(session_id)?;
        let prefix = companion::session_prefix(session_id);
        let mut names = self
            .docker
            .list_containers(&prefix)
            .map_err(docker_refusal)?;
        // Docker's name filter is a substring filter: strip by the composed prefix as well so a name that only
        // contains this session's prefix is never touched.
        names.retain(|name| name.starts_with(&prefix));
        names.sort();
        names.dedup();
        Ok(names)
    }

    /// Stop every companion container belonging to `session_id`, continuing across individual failures.
    /// An absent container is not a failure; every failed stop is named in the aggregate refusal.
    fn stop_session_companions(&self, session_id: &str) -> Result<(), Refusal> {
        let mut failures = Vec::new();
        for name in self.companion_names(session_id)? {
            if let Err(error) = self.docker.stop_container(&name) {
                failures.push(format!("{name} ({})", error.operation));
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Refusal::new(
                "docker_failed",
                format!(
                    "the Docker daemon could not stop every companion container of session {session_id}: {}",
                    failures.join("; ")
                ),
            ))
        }
    }

    /// Force-remove every companion container belonging to `session_id`, continuing across individual failures.
    /// An absent container is not a failure; every failed removal is named in the aggregate refusal.
    fn remove_session_companions(&self, session_id: &str) -> Result<(), Refusal> {
        let mut failures = Vec::new();
        for name in self.companion_names(session_id)? {
            if let Err(error) = self.docker.remove_container(&name) {
                failures.push(format!("{name} ({})", error.operation));
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Refusal::new(
                "docker_failed",
                format!(
                    "the Docker daemon could not remove every companion container of session {session_id}: {}",
                    failures.join("; ")
                ),
            ))
        }
    }

    fn create_companion(
        &self,
        session_id: &str,
        project: &str,
        request: &holosmith_core::broker_protocol::CompanionRequest,
    ) -> Result<Outcome, Refusal> {
        policy::networks::validate_session_id(session_id)?;
        let runtimes = DockerRuntimes(self.docker.as_ref());
        let devices = DockerDevices(self.docker.as_ref());
        let catalog = self.project_devices(project)?;
        let validated = policy::companion::validate_with(
            &self.settings,
            project,
            request,
            &runtimes,
            &devices,
            &catalog,
        )?;
        let root = self.settings.config.projects_root.join(project);
        let tag = images::companion_image::resolve(
            &root,
            project,
            &validated.companion,
            &self.settings.config.base_image,
        )
        .map_err(|problem| Refusal::new("unusable_image", problem.sentence()))?;
        if !self.docker.image_exists(&tag).map_err(docker_refusal)? {
            let artifact = self.artifact()?;
            let _ = images::imagebuild::build_companion(
                self.docker.as_ref(),
                &self.settings,
                project,
                &validated.companion,
                images::imagebuild::Currency::Missing,
                &artifact,
            )
            .map_err(build_refusal)?;
        }
        if !self.docker.image_exists(&tag).map_err(docker_refusal)? {
            return Err(Refusal::new(
                "image_missing",
                format!("the companion image {tag} is not on this machine and could not be built"),
            ));
        }
        let container = companion::CompanionContainer::build(
            &self.settings,
            session_id,
            tag,
            validated,
            request.clone(),
        )?;
        let arguments = container.run_args();
        if let Err(error) = self
            .docker
            .run_detached(&container.name, &arguments, START_TIMEOUT)
        {
            // A failed `docker run` must not leave a half-created name behind for the next attempt to trip on.
            let _ = self.docker.remove_container(&container.name);
            return Err(docker_refusal(error));
        }
        Ok(Outcome::Created {
            name: container.name,
            unattached_devices: Vec::new(),
        })
    }

    fn inspect(&self, subject: InspectSubject, name: &str) -> Result<Outcome, Refusal> {
        match subject {
            InspectSubject::Container => {
                policy::networks::validate_name(name)?;
                let state: ContainerState =
                    self.docker.container_state(name).map_err(docker_refusal)?;
                Ok(Outcome::ContainerState {
                    exists: state.exists,
                    running: state.running,
                })
            }
            InspectSubject::ImageLabels => {
                policy::images::validate_image(&self.settings, name)?;
                let labels = self
                    .docker
                    .image_labels(name)
                    .map_err(docker_refusal)?
                    .unwrap_or_default();
                Ok(Outcome::Labels { labels })
            }
            InspectSubject::NetworkGateway => {
                policy::networks::validate_name(name)?;
                let address = self.docker.network_gateway(name).map_err(docker_refusal)?;
                Ok(Outcome::Gateway { address })
            }
        }
    }

    fn exists(&self, subject: ExistsSubject, name: &str) -> Result<Outcome, Refusal> {
        match subject {
            ExistsSubject::Container => {
                policy::networks::validate_name(name)?;
                let state = self.docker.container_state(name).map_err(docker_refusal)?;
                Ok(Outcome::Exists {
                    exists: state.exists,
                })
            }
            ExistsSubject::Image => {
                policy::images::validate_image(&self.settings, name)?;
                let exists = self.docker.image_exists(name).map_err(docker_refusal)?;
                Ok(Outcome::Exists { exists })
            }
            ExistsSubject::ContainerRunning => {
                policy::networks::validate_name(name)?;
                let state = self.docker.container_state(name).map_err(docker_refusal)?;
                Ok(Outcome::Exists {
                    exists: state.running,
                })
            }
        }
    }
}

fn currency(force: bool) -> images::imagebuild::Currency {
    if force {
        images::imagebuild::Currency::Forced
    } else {
        images::imagebuild::Currency::Missing
    }
}

fn docker_refusal(error: DockerError) -> Refusal {
    Refusal::new(
        "docker_failed",
        format!(
            "the Docker daemon could not complete the {} operation",
            error.operation
        ),
    )
}

/// A configured Pi resource mount the host daemon refused, named for the operator instead of the generic Docker
/// failure (ADR-0215). Only Docker's own missing/invalid bind-source wording is classified; any other failure keeps
/// the ordinary refusal.
fn resource_mount_refusal(
    resources: &[holosmith_core::container::ResourceSource],
    error: &DockerError,
) -> Option<Refusal> {
    if resources.is_empty() {
        return None;
    }
    let lower = error.sentence.to_lowercase();
    let missing = lower.contains("bind source path does not exist")
        || lower.contains("invalid mount config")
        || lower.contains("not a directory");
    if !missing {
        return None;
    }
    let named: Vec<&holosmith_core::container::ResourceSource> = resources
        .iter()
        .filter(|source| error.sentence.contains(&source.host.display().to_string()))
        .collect();
    let chosen: Vec<&holosmith_core::container::ResourceSource> = if named.is_empty() {
        resources.iter().collect()
    } else {
        named
    };
    let paths = chosen
        .iter()
        .map(|source| source.host.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Some(Refusal::new(
        "mount_missing",
        format!(
            "the configured Pi resource source {paths} could not be mounted: it is missing or not a directory on the host; create it or remove it from `[agent]` `skill_dirs`/`prompt_dirs` (a missing bind source is not created as an empty directory)"
        ),
    ))
}

/// Preserve both failures when a session operation and its companion cleanup both refused.
fn combine_refusals(first: Refusal, second: Refusal) -> Refusal {
    Refusal::new(
        first.code,
        if first.code == second.code {
            format!("{}; {}", first.sentence, second.sentence)
        } else {
            format!("{}; {}: {}", first.sentence, second.code, second.sentence)
        },
    )
    .with_fetch(first.fetch)
}

fn build_refusal(error: BuildError) -> Refusal {
    Refusal::new(error.code, error.sentence)
        .with_fetch(error.fetch.map(|fetch| fetch.as_str().to_string()))
}

/// Prepare the broker socket path and bind it: the directory is 0700 when created, an existing non-socket or live
/// socket is refused rather than unlinked, and the socket is 0600.
pub fn listen(path: &Path) -> io::Result<UnixListener> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.is_dir()
    {
        std::fs::create_dir_all(parent)?;
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    }
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "{} could not be read ({error}), so this run does not replace whatever is there",
                    path.display()
                ),
            ));
        }
        Ok(metadata) => {
            use std::os::unix::fs::FileTypeExt as _;
            if !metadata.file_type().is_socket() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "{} exists and is not a socket, so this run leaves it alone",
                        path.display()
                    ),
                ));
            }
            match UnixStream::connect(path) {
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!(
                            "{} is already answered by a running broker, which owns this socket",
                            path.display()
                        ),
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(path).map_err(|error| {
                        io::Error::new(
                            error.kind(),
                            format!(
                                "the stale broker socket {} could not be removed ({error})",
                                path.display()
                            ),
                        )
                    })?;
                }
                Err(error) => {
                    return Err(io::Error::new(
                        error.kind(),
                        format!(
                            "{} exists and could not be probed ({error}), so this run does not replace it",
                            path.display()
                        ),
                    ));
                }
            }
        }
    }
    let listener = UnixListener::bind(path)?;
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Bind `path` and serve semantic requests until the listener fails.
pub fn serve(path: &Path, broker: Arc<Broker>) -> io::Result<()> {
    let listener = listen(path)?;
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let broker = Arc::clone(&broker);
                std::thread::spawn(move || {
                    let _ = handle_connection(stream, broker);
                });
            }
            Err(error) => {
                return Err(error);
            }
        }
    }
    Ok(())
}

/// Serve requests on one connected stream until the client closes it.
pub fn handle_connection(mut stream: UnixStream, broker: Arc<Broker>) -> io::Result<()> {
    use holosmith_core::broker_protocol::{read_frame, write_frame};
    loop {
        let request: Request = match read_frame(&mut stream) {
            Ok(Some(request)) => request,
            Ok(None) => return Ok(()),
            Err(error) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    error.to_string(),
                ));
            }
        };
        if let Operation::AttachSession { session_id } = &request.operation {
            let id = request.id;
            match broker.attach(session_id) {
                Ok((name, attached)) => {
                    let reply = Reply {
                        id,
                        outcome: Outcome::Attached { name },
                    };
                    write_frame(&mut stream, &reply)
                        .map_err(|error| io::Error::other(error.to_string()))?;
                    return relay(stream, attached);
                }
                Err(refusal) => {
                    let reply = Reply::refused(id, refusal.code, refusal.sentence);
                    write_frame(&mut stream, &reply)
                        .map_err(|error| io::Error::other(error.to_string()))?;
                    continue;
                }
            }
        }
        let reply = broker.handle(request);
        write_frame(&mut stream, &reply).map_err(|error| io::Error::other(error.to_string()))?;
    }
}

/// Relay one attached container's stdio over `stream` as framed [`StreamMessage`] values.
fn relay(stream: UnixStream, attached: crate::docker::AttachedProcess) -> io::Result<()> {
    use holosmith_core::broker_protocol::{read_frame, write_frame};
    let control = stream.try_clone()?;
    let output_stream = stream.try_clone()?;
    let input_stream = stream;
    let (sender, receiver) = std::sync::mpsc::channel::<StreamMessage>();
    let writer = std::thread::spawn(move || {
        let mut output = output_stream;
        while let Ok(message) = receiver.recv() {
            if write_frame(&mut output, &message).is_err() {
                break;
            }
        }
    });
    let stdin = Arc::new(Mutex::new(attached.stdin));
    let input_stdin = Arc::clone(&stdin);
    let reader = std::thread::spawn(move || {
        let mut input = input_stream;
        while let Ok(Some(message)) = read_frame::<_, StreamMessage>(&mut input) {
            if let StreamMessage::Input { bytes } = message {
                let mut sink = input_stdin
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if sink.write_all(&bytes).is_err() || sink.flush().is_err() {
                    break;
                }
            }
        }
    });
    let stdout_sender = sender.clone();
    let stdout_reader = attached.stdout;
    let stdout = std::thread::spawn(move || {
        let mut reader = stdout_reader;
        let mut buffer = [0_u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    if stdout_sender
                        .send(StreamMessage::Output {
                            bytes: buffer[..read].to_vec(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let stderr_sender = sender.clone();
    let stderr_reader = attached.stderr;
    let stderr = std::thread::spawn(move || {
        let mut reader = stderr_reader;
        let mut buffer = [0_u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    if stderr_sender
                        .send(StreamMessage::Error {
                            bytes: buffer[..read].to_vec(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let code = (attached.wait)().unwrap_or(1);
    let _ = stdout.join();
    let _ = stderr.join();
    let _ = sender.send(StreamMessage::Exited { code });
    drop(sender);
    drop(stdin);
    let _ = writer.join();
    let _ = control.shutdown(Shutdown::Both);
    let _ = reader.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use holosmith_core::container::{ResourceKind, ResourceSource};

    fn source(host: &str) -> ResourceSource {
        ResourceSource {
            kind: ResourceKind::Skill,
            index: 0,
            host: std::path::PathBuf::from(host),
        }
    }

    #[test]
    fn a_refused_resource_mount_names_the_configured_source() {
        let resources = [source("/host/pi-skills")];
        let error = DockerError::new(
            "create container",
            "docker: Error response from daemon: invalid mount config for type \"bind\": bind source path does not exist: /host/pi-skills.",
        );
        let refusal = resource_mount_refusal(&resources, &error).expect("classified");
        assert_eq!(refusal.code, "mount_missing");
        assert!(
            refusal.sentence.contains("/host/pi-skills"),
            "{}",
            refusal.sentence
        );
        assert!(
            !refusal.sentence.contains("docker:"),
            "{}",
            refusal.sentence
        );
    }

    #[test]
    fn an_ordinary_docker_failure_keeps_the_generic_refusal() {
        let resources = [source("/host/pi-skills")];
        let error = DockerError::new("create container", "the daemon closed the connection");
        assert!(resource_mount_refusal(&resources, &error).is_none());
        assert!(resource_mount_refusal(&[], &error).is_none());
    }
}
