//! The Docker backend: the real one,.
//!
//! It exists so the trait has the implementation the product actually ships with, and so `--backend
//! docker` — which is the default (ADR-0001) — answers honestly instead of pretending a session is
//! provisioned. **All four provisioning steps are real:** the worktree, the session's private network, the container
//! and the agent inside it. The WIP snapshot is real (ADR-0049): the delete flow's `SessionBackend::snapshot` call is
//! its `409 unsaved_work` guard, and `Stopper` takes one before the work can be lost.
//!
//! **The backend runs no turn.** pi runs on the session's terminal, which typing reaches through a pane (ADR-0138),
//! and the prompt route that used to ask for one is gone with the transcript (ADR-0147): what a session's container
//! does with its agent is the terminal's business.
//!
//! Whether the machine *can* run Docker sessions at all is not this file's question: [`crate::preflight`]
//! answers it once, at startup, and `serve` refuses to bring up a Docker run that fails it. A
//! backend that reported its own preflight would be a second opinion about the same machine.
//!
//! What is left, and who owns it: the rest of pi's RPC mapping — tool calls and output files, the
//! usage question and images with extension UI requests — the `egress` network and the
//! startup self-test, and the egress and key proxies. creates the minimum a
//! container needs — an **internal** network of its own, which is the isolation — and a later change owns the rest of
//! the network's story.
//!
//! **The container is the agent.** `docker run` is attached (`-i`), its main process is `holosmith pty --protocol 1 --
//! pi …` — the helper, with pi on the terminal it owns — and this module holds the spawned process
//! (`crate::agent::Agent`) in a registry with a per-session **generation**. Two things follow from that and are worth
//! knowing before reading `delete` and `supervise`: a launch replaces the registry entry, so an exit from a container a
//! newer launch replaced is not news; and a delete *forgets* the launch before it removes the container, so the exit its
//! own removal provokes is not recorded against a row that is going away (ADR-0039). The container lives exactly as
//! long as the helper, and the helper exits with pi's status — which is why `--rm` and the exit classifier keep
//! meaning what they meant (ADR-0137).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::{BackendError, ExitWatcher, ProcessEnd, Provisioned, SessionBackend, Step, StepNotes};
use crate::agent::{self, Agent, Ended};
use crate::config::LinearMcp;
use crate::container::{
    ContainerSettings, GIT_CONFIG_FILE, SessionContainer, container_name, network_name,
};
use crate::docker::{Docker, DockerError};
use crate::exit::SessionLog;
use crate::key::{self, Store as KeyStore};
use crate::mcpproxy;
use crate::recording::Recording;
use crate::sessions::Session;
use crate::snapshot;
use crate::worktree::{Refusal, Retained, Worktree, refuse, repository_of};

/// The Docker backend: one machine's container settings.
///
/// The projects root is the one setting every host path hangs off (item 1: `<projects>/.worktrees/<id>`,
/// `<projects>/.git`), and the image, the daemon's address and the limits are what a container needs to
/// exist at all — so they arrive through the constructor rather than being read from the config at each
/// call: a backend built without them would have to guess, and a guess about an image is a container that
/// does not start.
#[derive(Debug, Clone)]
pub struct DockerBackend {
    settings: ContainerSettings,
    /// One `async` mutex per session this process has started, so two starts of one session cannot
    /// interleave.
    ///
    /// Spec item 6: "Two starts for the same session cannot race: a per-session lock serialises them." A
    /// start is `docker rm -f` followed by `docker run`, and two of those interleaved produce a
    /// "name already in use" that neither caller can explain. The lock is `tokio`'s rather than `std`'s
    /// because it is held across an `.await`, and the map behind it is a `std` mutex that is never held
    /// across one — the map is only touched to hand out an `Arc` (the same shape ADR-0012's database mutex
    /// has, and for the same reason).
    ///
    /// **The map keeps one entry per session id this process has started**, and it does not shrink: an
    /// entry cannot be dropped while anyone may still be waiting on it, and a sweep that guesses when that
    /// is lets a third caller mint a fresh mutex and walk into the section the lock exists to protect (the
    /// review found exactly that in the first draft's `strong_count` test). An unlocked
    /// `tokio::sync::Mutex` plus a 16-byte id is not worth a racy registry, and a process is restarted long
    /// before this matters.
    starts: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// The agent process each session's container is running, and which launch of it is current.
    ///
    /// One entry per session id, **replaced** by every launch and never removed: the generation is what
    /// says whether an exit still belongs to the session's container (see [`ProcessEnd`]), and a map that
    /// forgot an entry would let a re-created id restart the count and call an old exit current. The memory
    /// is a handle and an `Arc` per session this process served, which is the trade [`Self::starts`] already
    /// makes for the same reason.
    agents: Arc<Mutex<HashMap<String, Launched>>>,
    /// The pi version each image runs, asked once per image per process (an `Err` value is a remembered failure).
    ///
    /// One question, one answer per image: `docker run --entrypoint pi <image> --version` costs a container start, and
    /// the answer cannot change while this process lives (an image is replaced by an upgrade, which restarts
    /// the server). A map rather than one slot because a session's image is its project's
    /// ([`crate::projectimage::resolve`]): two projects may run two images, and one project's version is no answer
    /// about the other's. A `tokio` mutex because the answer arrives through `spawn_blocking` and the wait is an
    /// `await`.
    version: Arc<tokio::sync::Mutex<HashMap<String, Result<String, String>>>>,
    /// Whether each image carries the delegation extension, asked once per image per process.
    ///
    /// [`Self::version`]'s shape for [`Self::version`]'s reason, and the same map-of-answers granularity: an image is
    /// the question's unit, and a project's image is its project's ([`crate::projectimage::resolve`]), so one answer
    /// cannot be another image's. There is no remembered failure — a probe that cannot run is "absent", which is an
    /// answer rather than a sentence — so the value is the boolean and nothing else.
    subagents: Arc<tokio::sync::Mutex<HashMap<String, bool>>>,
    /// `<data>/sessions/<id>/session.log`: the launch line and the terminal's bytes (spec item 15).
    log: SessionLog,
    /// How many names this process has made unique: a snapshot's index file, which two turns of one session must not
    /// share. A counter rather than a clock, so two snapshots in one millisecond are still two files.
    commands: Arc<AtomicU64>,
    /// The session's recorder: the terminal's reader writes every chunk of the helper's stdout through it, so the
    /// bytes are durable whether or not a pane is attached (ADR-0140).
    ///
    /// It travels with the backend rather than being reached from a route for the reason the bytes are recorded
    /// where they arrive: the reader is the backend's own task, and a route that recorded would record only while
    /// somebody was looking.
    recording: Recording,
    /// The binary a session's container mounts as its helper, when it is not this process's own file.
    ///
    /// `None` in production, and `None` means [`crate::pty::binary_path`] — the release's own file, which is what a
    /// session mounts (ADR-0136). It is `Some` only for a test that launches a real session: a test process's
    /// `current_exe` is the test harness, so the file the container should run has to be named. See
    /// [`Self::with_helper`].
    helper: Option<PathBuf>,
}

/// One launched agent process: the generation that names it, the agent, and the exit nobody has taken yet.
#[derive(Debug)]
struct Launched {
    generation: u64,
    agent: Arc<Agent>,
    exit: Option<tokio::sync::oneshot::Receiver<Ended>>,
}

impl DockerBackend {
    /// The backend for the machine `settings` describe.
    ///
    /// One value rather than seven arguments, and one place ([`ContainerSettings::of`]) that knows where the
    /// projects root, the image, the daemon's address and the limits come from. A backend built without them
    /// would have to guess, and a guess about an image is a container that does not start.
    pub fn new(settings: ContainerSettings, recording: Recording) -> Self {
        Self {
            log: SessionLog::new(settings.data_root.clone()),
            settings,
            starts: Arc::new(Mutex::new(HashMap::new())),
            agents: Arc::new(Mutex::new(HashMap::new())),
            version: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            subagents: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            commands: Arc::new(AtomicU64::new(1)),
            recording,
            helper: None,
        }
    }

    /// A backend that records nothing: **for a test, and only for a test.**
    ///
    /// A test that builds a backend by hand has no database and therefore no recording, and a terminal's reader is a
    /// producer — a launch behind this backend draws a screen nobody can replay, which is what a test that inspects a
    /// container rather than a pane wants. Production builds its backend through
    /// [`Backends::for_run`](crate::backend::Backends::for_run), which always carries the run's recording (ADR-0140).
    pub fn for_test(settings: ContainerSettings) -> Self {
        Self::new(settings, Recording::unrecorded())
    }

    /// The backend whose sessions mount `helper` as the terminal's helper instead of this process's own file.
    ///
    /// **For a test, and only for a test.** A session's container runs the release's binary as its main process
    /// (ADR-0136, ADR-0137), and this process names that file with [`crate::pty::binary_path`] — `current_exe`. Inside
    /// `cargo test` that is the *test harness*, which is not this program and cannot be one, so a test that provisions
    /// a real session has to say which binary the container should run: the artifact `scripts/build.sh` writes, or a
    /// stand-in that keeps the container alive for the assertions about its shape. A backend built with [`Self::new`]
    /// never asks, so production has one derivation of the path and no environment variable to disagree with it.
    pub fn with_helper(mut self, helper: impl Into<PathBuf>) -> Self {
        self.helper = Some(helper.into());
        self
    }

    /// This session's current agent, if one is running.
    ///
    /// Two callers: the pi step, whose readiness is [`Agent::first_bytes`], and [`Self::terminal`], which hands a pane
    /// the launch a session's container is running now — the registry entry *is* the current generation, so a pane
    /// attached across a restart is attached to the new container or to nothing (ADR-0138).
    fn agent(&self, session_id: &str) -> Option<Arc<Agent>> {
        let agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
        agents
            .get(session_id)
            .map(|launched| Arc::clone(&launched.agent))
    }

    /// Make this session's launch stale without forgetting it: a newer generation, and no exit left to take.
    ///
    /// [`Self::forget_agent`] cannot be used here, because the generation is derived from the registry entry
    /// (`get().map(generation).unwrap_or(0) + 1`) and a removed entry restarts the count at 1 — a watcher from
    /// the *previous* launch would then compare equal to the new one and record an exit it must not.
    /// Superseding keeps the count monotone. Dropping the receiver is belt and braces: `supervise` takes it in the
    /// same provisioner run, so on every path that matters the field is already empty.
    fn supersede_agent(&self, session_id: &str) {
        let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(launched) = agents.get_mut(session_id) {
            launched.generation += 1;
            launched.exit = None;
        }
    }

    /// Forget this session's launch: the exit of the process that is running is no longer its to report.
    ///
    /// Dropping the registry entry is what a delete does before it removes the container, and it is the
    /// cheapest of the two ways to say "that container is not this session's any more" — the other is
    /// bumping the generation, which would claim a *new* launch exists.
    fn forget_agent(&self, session_id: &str) {
        let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
        agents.remove(session_id);
    }

    /// The pi version one image runs, asserted against `pins/pi.txt` once per image per process.
    ///
    /// The story's fourth acceptance line: "the agent image's pi version equals the binary's pinned pi
    /// version; a mismatch fails the session with a clear error". `image` is the **session's** image and not the
    /// base's: a project with a recipe runs `hs-<project>:<digest>`, whose pi is whatever its recipe left there, so
    /// a check against the base would be a sentence about an image this session does not run. A cached failure is
    /// re-answered rather than re-asked, because an image that is wrong is wrong for every session that runs it
    /// and the operator needs the sentence once per row, not one container start per session.
    async fn image_version(&self, image: &str) -> Result<String, BackendError> {
        let mut cache = self.version.lock().await;
        if let Some(known) = cache.get(image) {
            return known.clone().map_err(BackendError::failed);
        }
        let docker = self.settings.docker();
        let wanted = image.to_string();
        let asked = tokio::task::spawn_blocking(move || agent::version_of(&docker, &wanted)).await;
        let answer = match asked {
            Ok(Ok(version)) => agent::version_check(image, &version),
            Ok(Err(reason)) => Err(format!(
                "the image {image} could not say which pi it runs: {reason}"
            )),
            Err(error) => Err(format!("the image {image} was not asked in time ({error})")),
        };
        cache.insert(image.to_string(), answer.clone());
        answer.map_err(BackendError::failed)
    }

    /// Whether one image carries the delegation extension, asked of the image once per image per process.
    ///
    /// [`Self::image_version`]'s shape beside [`Self::image_version`]'s question, because it is the other fact the
    /// launch needs from an image: the same cache granularity (an image, not a machine), the same cost (one `docker
    /// run`), and the same reason the answer cannot change while this process lives. A `pi-agent:local` that carries
    /// pi and no extension is a project's image that launches without the tool, and every session in it launches the
    /// same way.
    ///
    /// **A probe that cannot run answers "absent" and the launch goes ahead.** The alternative is a launch that
    /// refuses because a `docker run` failed for a reason `image_version` would also have reported, and a session
    /// without the delegation tool is a smaller loss than a session that never starts (ADR-0155).
    async fn image_subagents(&self, image: &str) -> bool {
        let mut cache = self.subagents.lock().await;
        if let Some(known) = cache.get(image) {
            return *known;
        }
        let docker = self.settings.docker();
        let wanted = image.to_string();
        let answer = tokio::task::spawn_blocking(move || agent::subagents_in(&docker, &wanted))
            .await
            .unwrap_or(false);
        cache.insert(image.to_string(), answer);
        answer
    }

    /// The session's start lock, taken for the whole of `start`/`resume`.
    ///
    /// The entry is dropped when it is the last one holding it, so the map is swept rather than grown by
    /// one entry per session this process ever served. `Arc::strong_count` is the refcount of the mutex
    /// plus the map's own, so `<= 2` means "nobody else is waiting" — the pattern a `Weak`-based registry
    /// would need a second map for.
    async fn start_lock(&self, session_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut starts = self.starts.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(
                starts
                    .entry(session_id.to_string())
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        lock.lock_owned().await
    }

    /// The worktree this session is entitled to, from the machine's projects root.
    ///
    /// Derived rather than read back from the row: the naming rule lives in one function
    /// ([`Worktree::of`]), and the row's copy of the path is for readers, not for the code that makes it.
    fn worktree(&self, session: &Session) -> Worktree {
        Worktree::of(&self.settings.projects_root, &session.project, &session.id)
    }

    /// This session's container, from the machine's settings and the row.
    ///
    /// `Err` is a recipe that cannot become the image its sessions run ([`crate::projectimage::Unusable`]): the
    /// create answers the same refusal before the row exists, so a project that changed under a session is
    /// refused here with the sentence that names the path.
    fn container(
        &self,
        session: &Session,
    ) -> Result<SessionContainer, crate::projectimage::Unusable> {
        match &self.helper {
            Some(helper) => SessionContainer::of_named(&self.settings, session, helper),
            None => SessionContainer::of(&self.settings, session),
        }
    }

    /// This session's private network name: `agents_<id>`, with this run's network prefix in front of it.
    fn network(&self, session: &Session) -> String {
        network_name(&self.settings.network_prefix, &session.id)
    }

    /// This run's egress proxy container: `hs_egress`, or `smoke_hs_egress` in a smoke run.
    fn egress_name(&self) -> String {
        crate::container::proxy_name(&self.settings.container_prefix)
    }

    /// This run's key proxy container, composed the same way.
    fn key_name(&self) -> String {
        crate::key::key_proxy_name(&self.settings.container_prefix)
    }

    /// This run's MCP proxy container, composed the same way.
    fn mcp_name(&self) -> String {
        crate::mcpproxy::mcp_proxy_name(&self.settings.container_prefix)
    }

    /// Whether `project`'s repository may be mounted, and the image its sessions run may be resolved, and why not
    /// when they may not.
    ///
    /// The create asks this **before** the session row exists, so it cannot go through [`Self::worktree`]:
    /// the repository is named by the projects root and the project alone. It is a host read like every
    /// other in this backend, and [`crate::worktree::refuse`] is where the mount rules are. The recipe's is the
    /// second half: `<project root>/docker/Dockerfile` decides the image ([`crate::projectimage::resolve`]), and a
    /// create that would fail at the container step is refused here, in one sentence naming the path, rather than
    /// by a `docker run` three steps later.
    pub fn refuse_project(&self, project: &str) -> Result<(), Refusal> {
        let repository = repository_of(&self.settings.projects_root, project);
        refuse(&repository)?;
        crate::projectimage::resolve(&repository, project, &self.settings.image)
            .map(|_| ())
            .map_err(Refusal::UnusableImage)
    }

    /// Run `git` for one step off the runtime's worker, since a subprocess is not a future.
    ///
    /// The provisioner is a `tokio` task and a `git worktree add` on a large repository takes as long as
    /// it takes; blocking a worker for that would stall every other task it carries. A `JoinError` is not
    /// a git failure — the task panicked or was cancelled — so it says so rather than pretending git
    /// refused.
    async fn blocking<T, F>(step: Step, work: F) -> Result<T, BackendError>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, crate::worktree::GitError> + Send + 'static,
    {
        tokio::task::spawn_blocking(work)
            .await
            .map_err(|error| {
                BackendError::failed(format!("the {step} step: git did not finish ({error})"))
            })?
            .map_err(|error| BackendError::failed(format!("the {step} step: {error}")))
    }

    /// Run one `docker` call off the runtime's worker, mapping its sentence onto the step's.
    ///
    /// The same reason as the worktree's [`Self::blocking`]: a subprocess is not a future, and a
    /// `docker run` that has to pull an image takes as long as it takes. A `JoinError` is not a Docker
    /// failure — the task panicked or was cancelled — and says so instead of pretending the daemon refused.
    async fn docker<T, F>(step: Step, docker: Docker, work: F) -> Result<T, BackendError>
    where
        T: Send + 'static,
        F: FnOnce(Docker) -> Result<T, DockerError> + Send + 'static,
    {
        tokio::task::spawn_blocking(move || work(docker))
            .await
            .map_err(|error| {
                BackendError::failed(format!("the {step} step: docker did not finish ({error})"))
            })?
            .map_err(|error| BackendError::failed(format!("the {step} step: {error}")))
    }

    /// The session's private network: `docker network create --internal agents_<id>` (spec item 2).
    ///
    /// `--internal` is the isolation and the reason this step exists at all: the container joins *only*
    /// this network, so it has no route to the host and none to the internet. adds the `egress`
    /// network, the proxies and the startup self-test; what is here is the minimum a container needs
    /// to be started on a network of its own rather than on the default bridge.
    ///
    /// A network of the same name that is already there is reused (the teardown failed, or the process
    /// died, and This is what reconciles that at startup) — creating one twice is not an error worth
    /// failing a session over.
    async fn provision_network(&self, session: &Session) -> Result<Provisioned, BackendError> {
        // Serialised with a start and a delete of the same session, like the container step: this step now
        // *changes an endpoint* on the network (it joins the proxy), and a delete that landed between the join
        // and its own leave-then-`rm` would re-attach the proxy to a network the delete is removing — leaving an
        // endpoint nobody owns and a `warn` instead of a teardown.
        let _start = self.start_lock(&session.id).await;
        let network = self.network(session);
        Self::docker(Step::Network, self.settings.docker(), move |docker| {
            docker.create_internal_network(&network)
        })
        .await?;
        tracing::debug!(
            target: "holosmith::backend",
            session = %session.id,
            network = %self.network(session),
            "the session's network is up"
        );
        self.apply_egress_proxy(session).await;
        // The MCP proxy is joined by **the file**, not the checkbox: a session whose agent is configured with Linear
        // may reach that one proxy whatever its row says about Internet access (ADR-0157).
        self.apply_mcp_proxy(session).await;
        self.apply_key_proxy(session).await;
        Ok(Provisioned::Nothing)
    }

    /// Ask the daemon to join `name` to this session's network under `alias`, or to leave it off.
    ///
    /// The one spelling of the `docker network connect`/`disconnect` pair, and it knows nothing about *why*: the two
    /// callers below pass the row's choice and the file's, and each logs the answer in its own words. A second copy of
    /// the pair would be a second place to forget `--alias`, and the alias is what makes the join findable at all.
    async fn set_join(
        &self,
        session: &Session,
        name: &str,
        alias: &'static str,
        join: bool,
    ) -> Result<(), BackendError> {
        let network = self.network(session);
        let name = name.to_string();
        Self::docker(Step::Network, self.settings.docker(), move |docker| {
            if join {
                docker.join_network(&network, &name, alias)?;
            } else {
                docker.leave_network(&network, &name);
            }
            Ok(())
        })
        .await
    }

    /// Join the machine's egress proxy to this session's network, or leave it off (spec item 2).
    ///
    /// Item 2 makes the checkbox **topology, not configuration**: the same `HTTPS_PROXY` is in a container either
    /// way, and what changes is whether anything answers on that address. So a create whose row says
    /// `network = false` is a network the proxy is *not* joined to, and a resume applies the same rule over a
    /// network that survived its stop — which is why this is one function used by both.
    ///
    /// **The checkbox is this function's alone.** `hs_mcp` is joined by the file rather than the checkbox
    /// ([`Self::apply_mcp_proxy`]), and `hs_key` is joined unconditionally ([`Self::apply_key_proxy`]): a model call
    /// must work either way.
    ///
    /// **A failure is a `warn`, never a refusal.** A proxy that is not there fails a package download or a tool call,
    /// not a session: item 2's off case is a supported case, a machine whose proxy image is not built yet must still
    /// run sessions, and the alternative — failing a create over a machine-wide container — would take the
    /// control UI down with the thing the operator needs it for. The refusal that *is* a refusal is
    /// `--internal`, and measures that with a probe rather than trusting this process.
    async fn apply_egress_proxy(&self, session: &Session) {
        let name = self.egress_name();
        let wanted = session.network;
        let joined = self
            .set_join(session, &name, crate::container::PROXY_ALIAS, wanted)
            .await;
        match (joined, wanted) {
            (Ok(()), true) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %name,
                "the egress proxy is on the session's network"
            ),
            (Ok(()), false) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %name,
                "the session asked for no internet access, so the egress proxy is not on its network"
            ),
            (Err(error), _) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %name,
                %error,
                "the egress proxy could not be joined to (or left off) this session's network: the session will \
                 reach nothing outside its own network, which is what item 2's off case is"
            ),
        }
    }

    /// Join the machine's MCP proxy to this session's network while `[linear] mcp` configures a session with Linear,
    /// and leave it off while it does not.
    ///
    /// **The file, not the checkbox.** A session whose agent is configured with Linear — `[linear] mcp` is
    /// `readonly` or `write`, the word [`crate::mcpproxy::client_config`] writes the session's `mcp.json` from and
    /// [`crate::config::LinearMcp::configures`] is the one predicate for — may reach `hs_mcp`. What it reaches through
    /// it is one host, at the endpoints a constant table names, with the real key spent by the proxy and never in a
    /// mount: strictly narrower than Internet access, and the same class of exception `hs_key` is (ADR-0099 D1,
    /// ADR-0157). The egress proxy's condition is [`Self::apply_egress_proxy`]'s, unchanged.
    ///
    /// **The leave arm is what a resume after `write` → `off` depends on.** A session's network survives its stop, so
    /// a resume has to detach a join the file no longer configures rather than leave it where the previous start put
    /// it.
    ///
    /// A failure is a `warn` for [`Self::apply_egress_proxy`]'s reason: a tool call that cannot reach its proxy is
    /// not a session that cannot start.
    async fn apply_mcp_proxy(&self, session: &Session) {
        let name = self.mcp_name();
        let mode = self.settings.mcp;
        let wanted = mode.configures();
        let joined = self
            .set_join(session, &name, crate::mcpproxy::MCP_PROXY_ALIAS, wanted)
            .await;
        match (joined, wanted) {
            (Ok(()), true) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %name,
                mode = mode.as_str(),
                "[linear] mcp configures this session with Linear, so the MCP proxy is on its network"
            ),
            (Ok(()), false) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %name,
                mode = mode.as_str(),
                "[linear] mcp configures no session with Linear, so the MCP proxy is not on its network"
            ),
            (Err(error), _) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %name,
                mode = mode.as_str(),
                %error,
                "the MCP proxy could not be joined to (or left off) this session's network: a Linear tool call will \
                 fail, and `holosmith doctor --full` names the proxy's state"
            ),
        }
    }

    /// Join the machine's key proxy to this session's network, unconditionally (spec item 2).
    ///
    /// The model provider is reachable with the Internet-access checkbox either way, so this is not the
    /// egress proxy's conditional join: every session network gets `hs_key` under the alias the container's
    /// `models.json` names. A failure is a `warn`, never a refusal: a missing proxy fails a model call, not a
    /// session, and a machine whose proxy image is not built yet must still serve its control UI.
    async fn apply_key_proxy(&self, session: &Session) {
        let network = self.network(session);
        let key = self.key_name();
        let probe = key.clone();
        let joined = Self::docker(Step::Network, self.settings.docker(), move |docker| {
            if !docker.running(&probe) {
                return Ok(false);
            }
            docker.join_network(&network, &probe, crate::key::KEY_PROXY_ALIAS)?;
            Ok(true)
        })
        .await;
        match joined {
            Ok(true) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %key,
                "the key proxy is on the session's network"
            ),
            Ok(false) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                proxy = %key,
                "the key proxy is not running, so this session's model calls will fail at its proxy address"
            ),
            Err(error) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                %error,
                "the key proxy could not be joined to this session's network: its model calls will fail"
            ),
        }
    }

    /// The container itself, running pi (spec item 6).
    ///
    /// Five things happen here, in this order, and each one is a refusal that must come before the next:
    ///
    /// 0. **The images `docker run` needs are built if they are absent** ([`crate::imagebuild`]): the base, and then
    ///    the project's own tag. It is step zero because every clause below is about the image — the agent
    ///    directory, the mounts, the version probe and the launch all belong to it — and a build that fails refuses
    ///    here, before anything is made.
    /// 1. **The agent directory is made and seeded** (spec item 2). It is a mount's source, and
    ///    `docker run -v` creates a missing source as an empty root-owned directory (ADR-0035).
    /// 2. **The mounts are checked** for the same reason, over all five now.
    /// 3. **The image's pi is asserted** against `pins/pi.txt`, once per process — before a process is
    ///    started rather than after, so a mismatch costs no container and the row's reason is the version
    ///    sentence rather than a mysterious readiness timeout — and the same image is asked whether it carries the
    ///    delegation extension ([`Self::image_subagents`]), because that is the one thing the argv varies on.
    /// 4. **Any leftover container is removed and one attached `docker run` is spawned** (spec item 6).
    ///    Attached is what makes the container the agent: its stdin and stdout are pi's RPC channel and its
    ///    exit code is what [`crate::exit`] classifies.
    async fn provision_container(
        &self,
        session: &Session,
        notes: Option<StepNotes>,
    ) -> Result<Provisioned, BackendError> {
        // Serialised with a resume of the same session: both are "remove any leftover container, then start
        // one", and interleaving them is a name conflict neither caller could explain.
        let _start = self.start_lock(&session.id).await;
        self.start_container(session, notes)
            .await
            .map(|_| Provisioned::Nothing)
    }

    /// Remove any container of this name, then start one: the body a create's container step and a resume
    /// share.
    ///
    /// Spec item 6: "Before every start, `docker rm -f s_<id>` runs and not-found is ignored." `--rm` already
    /// means a stopped container leaves no name behind, so the removal is for the case the flag cannot
    /// cover: a container the process lost track of — a crash, a `kill -9`, a session removed from the row
    /// while its container lived.
    async fn start_container(
        &self,
        session: &Session,
        notes: Option<StepNotes>,
    ) -> Result<(), BackendError> {
        // The image is the project's, resolved here: a recipe that cannot become one is the create's
        // refusal, and a project that changed under a running session is refused with the same sentence.
        let container = self.container(session).map_err(|problem| {
            BackendError::failed(format!("the container step: {}", problem.sentence()))
        })?;
        // **The images `docker run` needs, built if they are not there** ([`crate::imagebuild`]): the base first,
        // the project's own tag after. It is before everything else in this step because everything else is about
        // the image — the agent directory, the mounts and the launch all belong to it — and because the pi-version
        // assertion below runs `docker run --entrypoint pi`, which for an absent image is a pull error rather than
        // the build that would have made it. A build that fails leaves no image tagged and no container started.
        let repository = repository_of(&self.settings.projects_root, &session.project);
        let settings = self.settings.clone();
        let project = session.project.clone();
        let mut notes = notes;
        tokio::task::spawn_blocking(move || {
            let docker = settings.docker();
            // The box is unwrapped here, which is what it was boxed for: a `&mut` sink cannot outlive the call that
            // made it, and the build is a subprocess that must not run on a `tokio` worker.
            let mut silent = crate::progress::Silent;
            let sink: &mut dyn crate::progress::Progress = match notes.as_mut() {
                Some(notes) => notes.as_mut(),
                None => &mut silent,
            };
            crate::imagebuild::ensure(
                &docker,
                &settings,
                &project,
                &repository,
                crate::imagebuild::Currency::Missing,
                sink,
            )
        })
        .await
        .map_err(|error| {
            BackendError::failed(format!(
                "the container step: the images did not finish being built ({error})"
            ))
        })?
        .map_err(build_failure)?;
        let home = container.home.clone();
        agent::ensure_home(&home, session).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent directory {} could not be made ({error})",
                home.display()
            ))
        })?;
        // The key proxy's half of the agent directory: a dummy key for this session, and the
        // `models.json` that sends the provider call to the proxy. Both are written **before**
        // `Mounts::check`, because the pi-home is a mount source and Docker would otherwise create a missing
        // file as a directory. The real key is never written here; `Store::dummy_for` is the only value this
        // file is allowed to carry.
        let store = KeyStore::from_data_root(&self.settings.data_root);
        let dummy = store.dummy_for(&session.id).map_err(|error| {
            BackendError::failed(format!(
                "the container step: this session's dummy key could not be stored ({error})"
            ))
        })?;
        let secrets = store.load().map_err(|error| {
            BackendError::failed(format!(
                "the container step: the key store {} could not be read ({error}); repair or remove it, then                  resume this session",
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
        // The session's MCP servers, from the machine's `[linear] mcp` rather than from the row: every start writes
        // this file or takes it away with the same call, so a resume after the key changed is the key's state and not
        // the state of the directory the previous container left. It sits before `Mounts::check` for `models.json`'s
        // reason — this directory is a mount source, so a missing file would be created as a directory. The path is
        // joined once here, because this sentence names the file that failed.
        let mcp = home.join(mcpproxy::CLIENT_FILE);
        write_mcp_config(&mcp, self.settings.mcp, &dummy).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's MCP file {} could not be written or removed ({error})",
                mcp.display()
            ))
        })?;
        // The commit author, written on every start like `mcp.json` and for a sharper reason: it is this build's
        // file rather than pi's, so a resume must carry this build's rendering and not whatever the container
        // before it left in the directory. `agent::ensure_home` seeds only what is not there, which is the rule
        // that would keep a stale one.
        let author = home.join(GIT_CONFIG_FILE);
        write_git_config(&author).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's gitconfig {} could not be written ({error})",
                author.display()
            ))
        })?;
        // The delegation extension's own configuration. Written on every start for the gitconfig's reason, and
        // **unconditionally**: it is this machine's two values and not a statement about the image, so on an image
        // that carries no `pi-subagents` it is inert rather than absent. The one question about the image is asked of
        // the image, once, below — it decides the argv — and not again here. The directory holds this file and
        // nothing else, so pi's own extension discovery matches none of it.
        let subagent_config = home.join(agent::SUBAGENT_CONFIG);
        write_subagent_config(&subagent_config, &self.settings.agent_config).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's subagent config {} could not be written ({error})",
                subagent_config.display()
            ))
        })?;
        // What the agent is told about the container it is in. pi reads `<agent dir>/AGENTS.md` as the user-level
        // instructions it applies in every working directory, so this one file is the environment a session carries
        // rather than a workflow some prompt has to state. This build's text, rewritten on every start so a resume
        // carries this build's rendering and not whatever the container before it left — `agent::ensure_home` seeds
        // only what is not there, which is the rule that would keep a stale one.
        let instructions = home.join(agent::INSTRUCTIONS_FILE);
        write_instructions(&instructions).map_err(|error| {
            BackendError::failed(format!(
                "the container step: the agent's instructions {} could not be written ({error})",
                instructions.display()
            ))
        })?;
        container
            .mounts
            .check()
            .map_err(|missing| BackendError::failed(format!("the container step: {missing}")))?;
        // Asked before the launch, and cached for the process per image: a stale image is a machine problem, not a
        // session's, and the sentence says which image and which two versions.
        let version = self.image_version(&container.image).await?;
        // The other question about the same image, and the one the argv depends on: whether it carries the delegation
        // extension. A refusal here would be a broken image reported as one, but `image_version` is already that
        // refusal, so a probe that cannot run answers "absent" and the session launches without the tool — a session
        // that runs beats one that will not start, and the launch line records which it got.
        let subagents = self.image_subagents(&container.image).await;
        let arguments = container.run_args(subagents);
        let name = container.name.clone();
        // The previous container goes through the backend's own removal rather than through `Docker` directly, so
        // that the one place which supersedes the launch before removing anything (spec item 6's `rm -f`, and see
        // `remove_container`) is the only place it can be forgotten. That is this step's own hazard: `rm -f` ends
        // the attached `docker run` of the session's previous agent, and its exit arrives *before* the new launch
        // registers a generation.
        self.remove_container(session).await;
        // The launch line first, so a launch that never starts has one too, and so the log says which
        // command was attempted before anything else in it.
        self.log.append(
            &session.id,
            &agent::launch_line(
                &container.image,
                &version,
                subagents,
                session,
                &container.home,
                &container.mounts.helper.at,
            ),
        );
        let command = self.settings.docker().command_line(&arguments);
        let (agent, exit) =
            Agent::launch(command, &session.id, self.recording.clone()).map_err(|error| {
                BackendError::failed(format!(
                    "the container step: the agent process could not be started ({error})"
                ))
            })?;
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
                    agent: Arc::new(agent),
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
            "the agent is launched"
        );
        Ok(())
    }

    /// The agent step: the terminal drew its first bytes, so the session is ready for a turn (spec item 7's
    /// `starting → idle` is the provisioner's, after this).
    ///
    /// "Ready" is not a handshake any more: the container's main process is the helper, pi runs on the pty it owns, and
    /// the first byte the terminal draws is the fact that pi started (ADR-0137). A launch that never drew is a failure
    /// rather than a pass, for the reason the handshake's was: a session that is `idle` with no agent would accept a
    /// prompt nobody can answer.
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

    /// `git worktree add` (or the adoption of one that is already there), and the record it makes.
    async fn provision_worktree(&self, session: &Session) -> Result<Provisioned, BackendError> {
        let worktree = self.worktree(session);
        // The row's base commit is the branch's starting point, and it has to win over the branch's
        // current head: a resumed session may have committed since, and `ahead` is measured from where
        // it started.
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

    /// The worktree's teardown: the directory, the branch and the registration.
    ///
    /// Shared by [`SessionBackend::undo`] and [`SessionBackend::delete`], because "this step is being
    /// taken back" and "this session is going away" leave the same thing behind. The container and the
    /// network are removed by their own callers, in that order.
    async fn remove_worktree(
        &self,
        session: &Session,
        retained: &Retained,
    ) -> Result<(), BackendError> {
        let worktree = self.worktree(session);
        let retained = retained.clone();
        Self::blocking(Step::Worktree, move || worktree.remove(&retained)).await
    }

    /// **Remove** the session's container by force, ignoring "no such container" (spec item 6's `--rm` rule,
    /// and
    /// ADR-0023's: a teardown of something that is not there is not a failure).
    ///
    /// Named `remove_container`, not `stop_container`: `Docker::stop_container` is the graceful stop, and a
    /// reader following [`SessionBackend::stop`] into a force-removal would be following a different story.
    ///
    /// `docker rm --force` is what `docker stop` would be plus the removal, in one call — the container's
    /// data lives in host directories, so there is nothing to lose by removing it (spec item 6). A
    /// *failure* to remove is logged and not propagated: the delete flow's job is to remove the row, and a
    /// container the daemon cannot remove is a machine problem the log names.
    async fn remove_container(&self, session: &Session) {
        // The launch is made stale **before** the removal, because the exit `rm -f` provokes is the server's
        // own doing and is never news (ADR-0039's rule, and ADR-0040 explains why it is here for every
        // removal and not only the delete's).
        //
        // This is not a detail: `rm -f` ends the attached `docker run` that is this session's previous
        // sentence, and without this the exit arrives while that process is *still* the current launch — the
        // new one registers a generation a moment later — so it is classified as an unexpected death. A resume
        // then dies with "the container exited 137", and the row stops the provisioner at the next step
        // boundary before the new container is up. Measured on the resume-after-a-refused-prompt, which
        // lost that race about one run in two.
        self.supersede_agent(&session.id);
        // The name is the naming rule's and not the image's, so a recipe that cannot become one does not stop a
        // teardown: a session whose project needs an edit still has a container to remove or stop.
        let name = container_name(&self.settings.container_prefix, &session.id);
        let removed = Self::docker(Step::Container, self.settings.docker(), move |docker| {
            Ok(docker.remove_container(&name))
        })
        .await;
        match removed {
            Ok(true) => {}
            Ok(false) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                "there was no container to remove"
            ),
            // A daemon that is wedged or a CLI that is gone is *not* "not found", and a teardown that
            // cannot say which happened is a teardown nobody can debug (the doc above promises this line).
            Err(error) => tracing::warn!(
                target: "holosmith::backend",
                session = %session.id,
                %error,
                "the session's container could not be removed"
            ),
        }
    }

    /// Remove the session's own directory: `<data>/sessions/<id>`, with the agent's `pi-home` and its log.
    ///
    /// Best effort, like the container and the network: a delete's job is to remove the row, and a
    /// directory that could not be removed is a `warn` rather than a `deleting` row that never ends
    /// (ADR-0023). A directory that is not there is nothing to do.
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

    /// Remove the session's network, ignoring "no such network".
    ///
    /// The same three-way answer as the container's: "removed", "was not there" (a debug line) and "the
    /// daemon could not say" (a `warn`), because a wedged daemon and a clean absence are different facts.
    async fn remove_network(&self, session: &Session) {
        let name = self.network(session);
        // Leave first: `docker network rm` refuses a network that still has an endpoint on it, and **every** proxy
        // the machine runs is one of them — the key proxy always, the egress proxy for as long as the session allowed
        // internet access, and the MCP proxy while `[linear] mcp` configures one. A detach that fails (a proxy that is
        // already gone, a network that never had it) is the ordinary answer rather than a reason to skip the removal,
        // so its result is only logged.
        for proxy in [self.egress_name(), self.key_name(), self.mcp_name()] {
            let leaving = Self::docker(Step::Network, self.settings.docker(), {
                let network = name.clone();
                let proxy = proxy.clone();
                move |docker| Ok(docker.leave_network(&network, &proxy))
            })
            .await;
            match leaving {
                Ok(true) => {}
                Ok(false) => tracing::debug!(
                    target: "holosmith::backend",
                    session = %session.id,
                    proxy = %proxy,
                    "the proxy was not on the session's network, so there was nothing to detach"
                ),
                // Only a task that did not finish reaches here (`docker::succeeds` reads no answer at all), so the
                // sentence says that rather than pretending Docker refused.
                Err(error) => tracing::warn!(
                    target: "holosmith::backend",
                    session = %session.id,
                    proxy = %proxy,
                    %error,
                    "the proxy could not be detached from the session's network: the removal below decides what \
                     happened to the network itself"
                ),
            }
        }
        let removed = Self::docker(Step::Network, self.settings.docker(), move |docker| {
            Ok(docker.remove_network(&name))
        })
        .await;
        match removed {
            Ok(true) => {}
            Ok(false) => tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                "there was no network to remove"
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

impl SessionBackend for DockerBackend {
    /// Run one provisioning step: the worktree, the network, the container and the agent are all real.
    ///
    /// The row's `status_reason` is where an operator reads a failure, so each step's refusal names the
    /// step and what was wrong with it. The four arms are written out rather than routed through a helper:
    /// a helper would need an arm for the steps that cannot fail this way, and those arms could never run.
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
            // The pi step has nothing slow to announce: the container step already built whatever image it runs.
            Step::Pi => self.provision_agent(session).await,
        }
    }

    async fn undo(&self, session: &Session, step: Step) -> Result<(), BackendError> {
        match step {
            // `Retained::nothing()` on purpose: an undo takes back what *this provision* made (ADR-0029),
            // which is a worktree with no commits beyond its base — so the keep-rule would keep nothing
            // either, and the rule's business is the delete's.
            Step::Worktree => self.remove_worktree(session, &Retained::nothing()).await,
            // The container first when it is undone on its own (its network is not a dependency of
            // removing it, but a container holding a network up would make the network's removal fail).
            Step::Container => {
                // The same lock a start takes: a teardown concurrent with a start could otherwise remove the
                // container the start just made, or the network its `docker run` needs.
                let _start = self.start_lock(&session.id).await;
                self.remove_container(session).await;
                Ok(())
            }
            Step::Network => {
                self.remove_network(session).await;
                Ok(())
            }
            // Teardown of the agent step is the container's: there is no separate process to stop, and
            // reporting a failure here would turn one refusal into two events.
            Step::Pi => Ok(()),
        }
    }

    /// Stop the container, keeping the worktree, the history and the events (spec item 6).
    ///
    /// `docker stop --time 10` and not `rm --force`: the ten seconds are what lets pi flush a frame it is
    /// writing, and `--rm` is what removes the container afterwards, so a stop needs no removal of its own.
    /// A container that is not there answers `Ok` — a session that was never started, or stopped twice, is
    /// not a failure (ADR-0023).
    ///
    /// The flag that says this stop was expected is **not** here: it is the server's row write, and
    /// [`crate::stop::Stopper`] records it before calling this (ADR-0038). The classification of how
    /// the container then exited is [`crate::exit`]'s, and its observer is the attached stdio.
    async fn stop(&self, session: &Session) -> Result<(), BackendError> {
        // The name is the naming rule's and not the image's, so a recipe that cannot become one does not stop a
        // teardown: a session whose project needs an edit still has a container to remove or stop.
        let name = container_name(&self.settings.container_prefix, &session.id);
        // `?` on the outer `Result` is deliberate: a daemon that cannot answer is a failed stop, and the
        // ladder's `warn` is where that has to become visible.
        let stopped = Self::docker(Step::Container, self.settings.docker(), move |docker| {
            docker.stop_container(&name)
        })
        .await?;
        if !stopped {
            tracing::debug!(
                target: "holosmith::backend",
                session = %session.id,
                "there was no container to stop"
            );
        }
        Ok(())
    }

    /// Bring a stopped session back with the same id.
    ///
    /// The container and the network, nothing else: the worktree is the provisioner's step, and its `ensure`
    /// is create-or-adopt (ADR-0029), so a resumed session's commits are still on its branch. This is the
    /// story that gives `SessionBackend::resume` a body — it has been uncalled since ADR-0022 — because a
    /// start that cannot cope with a leftover container is not a start.
    async fn resume(&self, session: &Session) -> Result<(), BackendError> {
        let _start = self.start_lock(&session.id).await;
        let network = self.network(session);
        Self::docker(Step::Network, self.settings.docker(), move |docker| {
            docker.create_internal_network(&network)
        })
        .await?;
        // The two conditional proxies join by their own rule: the egress proxy by the row's checkbox and the MCP proxy
        // by the file, so a resume after `write` → `off` must come back without the MCP join and a resume after
        // `off` → `write` must come back with it — which is why both are applied here and not only on a create. The key
        // proxy is not this step's: `provision_network` joins it, and a resume leaves it where it is, which is
        // what `case_internet_toggle`'s off count depends on.
        self.apply_egress_proxy(session).await;
        self.apply_mcp_proxy(session).await;
        // Nobody is listening on a resume: its ladder has no row of its own to write, and the images it needs are the
        // ones the create built. It still ensures them, because a machine whose tags a `docker rmi` removed is
        // exactly the machine this step exists to repair.
        self.start_container(session, None).await
    }

    /// Remove everything the session owns: the container, its network, the worktree and its branch, and the
    /// session's own directory.
    ///
    /// The session directory (`<data>/sessions/<id>`) joined this call, which is what made it a
    /// directory: it holds the agent's `pi-home` and the `session.log`. A delete takes both, because a session
    /// that is gone cannot be resumed and its log is a record of a row that no longer exists.
    ///
    /// Answering `Ok` for a session nothing was provisioned for is deliberate: teardown of a session that never
    /// got that far must not leave a `deleting` row behind (ADR-0023).
    async fn delete(&self, session: &Session, retained: &Retained) -> Result<(), BackendError> {
        // The container, then its network, then the worktree and the branch. Each is best-effort except
        // the worktree: a container or a network the daemon has already forgotten is a fact, and a
        // remaining row is what ADR-0023 refuses. The order matters — a container still attached to the
        // network keeps it busy.
        //
        // Under the start lock, because a delete can arrive while a start is in flight (a create's provisioner
        // and a delete of the same session): without it, the delete removes the network between the start's
        // `network create` and its `docker run`.
        let _start = self.start_lock(&session.id).await;
        // Forgotten **before** the container goes, so the exit this removal provokes answers
        // `ProcessEnd::NotCurrent` and is never recorded: `Exits::record` appends to `session.log` (and makes
        // the directory on the way), which would put back the directory the next line removes. A session
        // being deleted has no exit worth classifying — the row is what is going away (ADR-0039).
        self.forget_agent(&session.id);
        self.remove_container(session).await;
        self.remove_network(session).await;
        self.remove_worktree(session, retained).await?;
        self.remove_session_dir(session);
        Ok(())
    }

    /// What this teardown must leave in the project's repository: the rule is
    /// [`Worktree::retained`]'s, and this is the off-worker call it needs.
    async fn retained(
        &self,
        session: &Session,
        targets: &[String],
        landed: Option<&str>,
    ) -> Result<Retained, BackendError> {
        let worktree = self.worktree(session);
        let base = session.base_commit.clone();
        let targets = targets.to_vec();
        let landed = landed.map(str::to_string);
        Self::blocking(Step::Worktree, move || {
            worktree.retained(base.as_deref(), &targets, landed.as_deref())
        })
        .await
    }

    /// Hand the server the exit of the agent this session's container is running.
    ///
    /// The exit is reported once, by the task [`Agent::launch`] spawned; this takes the receiver and wraps it
    /// with the one question the server cannot answer — **is that exit still about this session's
    /// container?** A forced stop resumes immediately, so the previous container's exit can arrive after a
    /// new one has been launched, and [`ProcessEnd::NotCurrent`] is how that exit says "not news" instead of
    /// turning a stop the server asked for into an `error` row (ADR-0038's inherited ordering constraint).
    ///
    /// The decision is made when the exit arrives, not when it is taken: a generation is compared against
    /// the registry at that moment.
    async fn supervise(&self, session: &Session) -> Option<ExitWatcher> {
        let (receiver, generation) = {
            let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
            let launched = agents.get_mut(&session.id)?;
            (launched.exit.take()?, launched.generation)
        };
        let registry = Arc::clone(&self.agents);
        let session_id = session.id.clone();
        let (sender, watcher) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let end = match receiver.await {
                Ok(exit) => {
                    let current = {
                        let agents = registry.lock().unwrap_or_else(PoisonError::into_inner);
                        agents.get(&session_id).map(|launched| launched.generation)
                    };
                    if current == Some(generation) {
                        ProcessEnd::Exited {
                            code: exit.code,
                            terminal: exit.terminal,
                            errors: exit.errors,
                        }
                    } else {
                        tracing::debug!(
                            target: "holosmith::backend",
                            session = %session_id,
                            generation,
                            current,
                            "an older container's exit is not news"
                        );
                        ProcessEnd::NotCurrent
                    }
                }
                Err(_) => ProcessEnd::NotCurrent,
            };
            let _ = sender.send(end);
        });
        Some(ExitWatcher::new(watcher))
    }

    async fn terminal(&self, session: &Session) -> Option<crate::agent::Terminal> {
        // The registry entry is this session's current launch, and it is answered whether or not the terminal is
        // still drawing: a handle on an ended terminal is what lets a pane read the session's recorded screen and
        // then be closed, which is the operator coming back to a container that exited hours ago (ADR-0140). A
        // session that never launched has no entry here — a create that failed before its container step, a session
        // the delete forgot — and answers `None`, which is the one code the route turns into a sentence (ADR-0138).
        self.agent(&session.id).map(crate::agent::Terminal::of)
    }

    async fn snapshot(&self, session: &Session) -> Result<(), BackendError> {
        let worktree = self.worktree(session).path;
        let index = self
            .settings
            .data_root
            .join("sessions")
            .join(&session.id)
            .join(format!(
                "wip-{}.index",
                self.commands.fetch_add(1, Ordering::Relaxed)
            ));
        let id = session.id.clone();
        let taken = tokio::task::spawn_blocking(move || snapshot::take(&worktree, &index, &id))
            .await
            .map_err(|error| {
                BackendError::failed(format!("the snapshot: git did not finish ({error})"))
            })?
            // The failure is the snapshot's brief, not its whole display: one sentence is what an `info` line and a
            // refusal's envelope can carry, and git's stderr after its first line is advice nobody asked for. A
            // worktree that is not there is not a failure at all — a session with no worktree has nothing a delete
            // could discard — so it answers the delete flow's own variant (ADR-0164).
            .map_err(|error| match error {
                snapshot::SnapshotError::NotAWorktree(_) => {
                    BackendError::nothing_to_snapshot(error.brief())
                }
                error => BackendError::failed(error.brief()),
            })?;
        tracing::debug!(
            target: "holosmith::backend",
            session = %session.id,
            result = taken.as_str(),
            "the WIP snapshot is taken"
        );
        Ok(())
    }
}

/// What one start did with the session's MCP configuration.
///
/// Data rather than a log line, so a test can ask what a start decided without a daemon: the write and the removal
/// are one function and the caller's sentence is about whichever half failed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum McpConfig {
    /// A client configuration was written here.
    Written(PathBuf),
    /// The key says `off`, and the file an earlier start wrote was removed.
    Removed(PathBuf),
    /// The key says `off` and there was no file to remove.
    Nothing,
}

/// Write the session's MCP configuration at `path`, beside its `models.json`, or take away the one a previous start
/// wrote.
///
/// The file is a client's convenience, never the gate: the network join is what makes `mcp-proxy` resolvable, so a
/// session whose row says no Internet access reaches nothing whatever this file says (ADR-0100). `off` therefore
/// removes rather than writes a disabled entry — a server the system prompt lists and the session cannot call is a
/// cost with no use — and ignoring `NotFound` is what makes the second `off` start uneventful.
///
/// A configured mode the tool row cannot answer is this step's failure rather than a removal: only `off` answers
/// `Ok(None)`, so a `write` that could not be built cannot take the file away and report success.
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

/// Write the session's commit author at `path`: the file `GIT_CONFIG_GLOBAL` names inside the container.
///
/// A session's container has a working repository and no git author — measured in the agent image, `git var
/// GIT_AUTHOR_IDENT` answers `Author identity unknown`, there is no `/etc/gitconfig` and `$HOME` is the image's —
/// so every `git commit` an agent makes fails until it passes `-c user.name=… -c user.email=…` itself. The file is
/// [`crate::container::git_config`] from [`crate::snapshot::IDENTITY`], the pair a WIP snapshot and a merge commit
/// already carry, so one build stamps one author (ADR-0103). It is not a credential: `user.name` and `user.email` are
/// two strings the resulting `git log` shows to everybody, and this file holds nothing else.
fn write_git_config(path: &Path) -> std::io::Result<()> {
    std::fs::write(path, crate::container::git_config())
}

/// Write the delegation extension's configuration at `path`: [`crate::agent::subagent_config`]'s text.
///
/// The parent directory is made here because it is this build's rather than pi's: nothing else in the agent
/// directory creates `extensions/subagent/`, and a write into a directory that is not there is the one way this file
/// can fail. What it leaves is `config.json` and nothing else.
fn write_subagent_config(path: &Path, agent: &crate::config::Agent) -> std::io::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    std::fs::write(path, crate::agent::subagent_config(agent))
}

/// Write what a session's agent is told about its container, at `path`: [`crate::agent::INSTRUCTIONS`]' text.
///
/// One file and no rendering: the text is the product's, embedded from `prompts/session.md`, and every session in
/// every project is told the same facts about what it is running in.
fn write_instructions(path: &Path) -> std::io::Result<()> {
    std::fs::write(path, crate::agent::INSTRUCTIONS)
}

/// One failed image build as the container step's failure: the sentence the row keeps, and the pinned download the
/// build named when one did not answer.
///
/// **The class survives here or nowhere.** [`crate::imagebuild::ensure`] carries `BuildError::fetch` all the way from
/// the build's log, and `holosmith image build` turns it into exit 4; a create is the same build behind a request that
/// was answered `202` before the build ran, so flattening the error into its sentence on this line is exactly what
/// leaves a session's row unable to say that a host was away rather than a recipe wrong (ADR-0111, ADR-0167). A free
/// function so a test can measure the mapping with no daemon.
fn build_failure(error: crate::images::BuildError) -> BackendError {
    BackendError::failed_by_fetch(
        format!("the container step: {}", error.sentence),
        error.fetch,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::Status;
    use std::path::Path;

    /// The container step's failure keeps **both** halves of a failed build: the sentence the row's reason carries and
    /// the pinned download that did not answer, which is what the row's `status_fetch` records. A create takes the same
    /// build `holosmith image build` does, and its request was answered `202` before the build ran, so this mapping is
    /// the only chance the class has of reaching a reader (ADR-0111, ADR-0167).
    #[test]
    fn a_build_that_named_a_pinned_download_carries_it_beside_the_sentence() {
        let error = build_failure(crate::images::BuildError {
            sentence: "no new image was tagged holosmith-base:1.2.3: the build could not reach a host it pins"
                .to_string(),
            fetch: Some(crate::images::Fetch::Pi),
        });
        assert_eq!(
            error.fetch(),
            Some(crate::images::Fetch::Pi),
            "the class a failed build named did not survive the container step"
        );
        assert_eq!(
            error.to_string(),
            "the container step: no new image was tagged holosmith-base:1.2.3: the build could not reach a host it \
             pins",
            "the sentence the row's reason carries is not the build's, under the step's name"
        );
    }

    /// And a build that is the tree's own failure carries no class: a recipe that will not compile, a file the context
    /// does not carry, a tarball that failed its digest. Reading one of those as a host that was away is the one
    /// outcome worse than the failure itself, which is why the row can tell them apart at all.
    #[test]
    fn a_build_that_is_the_trees_own_failure_carries_no_class() {
        let error = build_failure(crate::images::BuildError {
            sentence: "no new image was tagged holosmith-base:1.2.3: the recipe does not build"
                .to_string(),
            fetch: None,
        });
        assert_eq!(
            error.fetch(),
            None,
            "a failure the classification refuses was recorded as a host that did not answer"
        );
    }

    /// A session with no row behind it, in a projects root that does not exist.
    fn session() -> Session {
        Session {
            id: "0123456789abcdef".to_string(),
            project: "holosmith".to_string(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            worktree: String::new(),
            base_commit: None,
            status: Status::Starting,
            status_reason: None,
            status_fetch: None,
            client_key: None,
            network: false,
            created_at: 1_760_000_000,
            last_active_at: 1_760_000_000,
            stopped_at: None,
            usage_in: 0,
            usage_out: 0,
        }
    }

    fn backend() -> DockerBackend {
        // The recording is the process's scratch one: these tests never launch a container, so nothing is recorded
        // through it, and `Agent::launch` needs a handle because its reader is what records.
        DockerBackend::new(
            ContainerSettings::at("/nonexistent/projects", "/nonexistent/data"),
            crate::recording::scratch().0,
        )
    }

    #[tokio::test]
    async fn a_pi_step_with_no_launch_behind_it_fails_the_session_instead_of_claiming_ready() {
        // the fourth hole to close: the pi step used to refuse for every session. It is now the ready
        // handshake, and a handshake with no process would be the worst answer of all — a session marked
        // `idle` that accepts a prompt nobody can answer. So the step fails, and it says which step.
        let error = backend()
            .provision(&session(), Step::Pi, None)
            .await
            .expect_err("there is no agent process for a session nothing launched");
        let sentence = error.to_string();
        assert_eq!(sentence, "the pi step: this session has no agent process");
    }

    /// A scratch directory, removed by the caller.
    fn scratch(label: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("holosmith-docker-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        path
    }

    /// The session's MCP file is `client_config`'s text, and `off` takes it away: the pair is what makes the key the
    /// single source of truth on a resume, rather than a file some earlier start left behind.
    #[test]
    fn the_mcp_file_is_written_from_the_key_and_off_removes_it() {
        let dir = scratch("mcp-file");
        let path = dir.join(mcpproxy::CLIENT_FILE);
        assert_eq!(
            write_mcp_config(&path, LinearMcp::Write, "hs-dummy-test")
                .expect("the file is writable"),
            McpConfig::Written(path.clone())
        );
        let text = std::fs::read_to_string(&path).expect("the file was written");
        let expected = mcpproxy::client_config(LinearMcp::Write, "hs-dummy-test")
            .expect("the table's row can answer write")
            .expect("write configures a document");
        assert_eq!(
            text, expected,
            "the file a start writes is the client configuration and nothing else"
        );
        assert_eq!(
            write_mcp_config(&path, LinearMcp::Off, "hs-dummy-test").expect("off removes it"),
            McpConfig::Removed(path.clone())
        );
        assert!(!path.exists(), "off left the file a previous start wrote");
        assert_eq!(
            write_mcp_config(&path, LinearMcp::Off, "hs-dummy-test")
                .expect("nothing to remove is fine"),
            McpConfig::Nothing
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A launch's gitconfig is `container::git_config`'s text, and a second start replaces what an earlier one
    /// left: the first half is the text a start writes, the second plants a different file and asserts it was
    /// overwritten, which is the fact that separates this from `agent::ensure_home`'s seed-what-is-not-there rule.
    #[test]
    fn the_gitconfig_is_the_builds_author_and_a_second_start_rewrites_it() {
        let dir = scratch("gitconfig-file");
        let path = dir.join(GIT_CONFIG_FILE);
        write_git_config(&path).expect("the file is writable");
        assert_eq!(
            std::fs::read_to_string(&path).expect("the file was written"),
            crate::container::git_config(),
            "the file a start writes is the commit author and nothing else"
        );
        std::fs::write(&path, "[user]\n\tname = an earlier start\n")
            .expect("the decoy is writable");
        write_git_config(&path).expect("a second start rewrites it");
        assert_eq!(
            std::fs::read_to_string(&path).expect("the file was rewritten"),
            crate::container::git_config(),
            "a start keeps what an earlier one wrote instead of writing this build's author"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A start writes the delegation extension's config under `extensions/subagent/`, which nothing else makes, and a
    /// second start replaces what an earlier one left: the same pair of facts the gitconfig's test asserts, because
    /// this file is the same kind — the build's, not pi's.
    #[test]
    fn the_subagent_config_is_the_machines_two_deadlines_and_a_second_start_rewrites_it() {
        let dir = scratch("subagent-config");
        let path = dir.join(crate::agent::SUBAGENT_CONFIG);
        let agent = crate::config::Agent::default();
        write_subagent_config(&path, &agent).expect("the file is writable, directory and all");
        assert_eq!(
            std::fs::read_to_string(&path).expect("the file was written"),
            crate::agent::subagent_config(&agent),
            "the file a start writes is the two deadlines and nothing else"
        );
        assert_eq!(
            std::fs::read_dir(path.parent().expect("the file has a directory"))
                .expect("the directory is readable")
                .count(),
            1,
            "the directory holds one file, so pi's own extension discovery matches nothing in it"
        );
        std::fs::write(&path, "{\n  \"timeoutMs\": 1\n}\n").expect("the decoy is writable");
        write_subagent_config(&path, &agent).expect("a second start rewrites it");
        assert_eq!(
            std::fs::read_to_string(&path).expect("the file was rewritten"),
            crate::agent::subagent_config(&agent),
            "a start keeps what an earlier one wrote instead of writing this build's deadlines"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A start writes the environment facts into the agent directory's `AGENTS.md` — pi's user-level instructions —
    /// and a second start replaces them, which is what makes a resume carry this build's text.
    #[test]
    fn the_agents_file_is_the_products_instructions_and_a_second_start_rewrites_it() {
        let dir = scratch("agents-md");
        let path = dir.join(crate::agent::INSTRUCTIONS_FILE);
        write_instructions(&path).expect("the file is writable");
        assert_eq!(
            std::fs::read_to_string(&path).expect("the file was written"),
            crate::agent::INSTRUCTIONS,
            "the file a start writes is the product's instructions and nothing else"
        );
        // The four facts the file exists to carry, asserted once where the text is written: the session's name, its
        // worktree, the missing daemon, and the writable paths. A rewrite that dropped one would leave a session
        // guessing about the container it is in.
        let written = std::fs::read_to_string(&path).expect("the file was written");
        for fact in ["HS_SESSION_ID", "/work", "Docker daemon", "/tmp"] {
            assert!(
                written.contains(fact),
                "the instructions do not tell the agent about {fact}: {written}"
            );
        }
        std::fs::write(&path, "an earlier start's notes\n").expect("the decoy is writable");
        write_instructions(&path).expect("a second start rewrites it");
        assert_eq!(
            std::fs::read_to_string(&path).expect("the file was rewritten"),
            crate::agent::INSTRUCTIONS,
            "a start keeps what an earlier one wrote instead of writing this build's instructions"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A launched fake agent: `sh` that waits for `trigger` to appear and then exits 7.
    ///
    /// A file rather than a sleep because the test has to *decide* when the process ends: with a sleep the
    /// generation comparison would race the exit, and a test that races proves nothing about which branch ran.
    fn launched(trigger: &std::path::Path) -> (Arc<Agent>, tokio::sync::oneshot::Receiver<Ended>) {
        let mut command = std::process::Command::new("sh");
        command.arg("-c").arg(format!(
            "while [ ! -f '{}' ]; do sleep 0.01; done; exit 7",
            trigger.display()
        ));
        let (recording, session) = crate::recording::scratch();
        let (agent, exit) = Agent::launch(command, &session, recording).expect("it starts");
        (Arc::new(agent), exit)
    }

    /// Put a launch in the registry, as `start_container` does.
    fn remember(
        backend: &DockerBackend,
        session_id: &str,
        generation: u64,
        agent: Arc<Agent>,
        exit: tokio::sync::oneshot::Receiver<Ended>,
    ) {
        backend
            .agents
            .lock()
            .expect("the registry is not poisoned")
            .insert(
                session_id.to_string(),
                Launched {
                    generation,
                    agent,
                    exit: Some(exit),
                },
            );
    }

    /// An exit belongs to the launch that is current, and to nothing older (ADR-0039).
    ///
    /// Three cases, and the reason the third exists: a forced stop resumes immediately, so the previous
    /// container's exit can arrive after a new one has been launched. Classifying it then would turn a stop
    /// the server asked for into an `error` row (ADR-0038's inherited ordering constraint).
    #[tokio::test]
    async fn an_exit_is_news_only_for_the_launch_that_is_current() {
        let dir = scratch("docker-generation");
        let backend = backend();
        let session = session();

        // The current launch: the registry still says generation 1 when the exit arrives.
        let trigger = dir.join("one");
        let (agent, exit) = launched(&trigger);
        remember(&backend, &session.id, 1, agent, exit);
        let watcher = backend
            .supervise(&session)
            .await
            .expect("a launch to watch");
        std::fs::write(&trigger, "").expect("writable");
        assert_eq!(
            watcher.wait().await,
            ProcessEnd::Exited {
                code: 7,
                terminal: String::new(),
                errors: String::new(),
            },
            "the current launch's exit is news"
        );

        // A replaced launch: generation 2 is current when generation 1's exit arrives.
        let first = dir.join("one-again");
        let (agent, exit) = launched(&first);
        remember(&backend, &session.id, 1, agent, exit);
        let stale = backend
            .supervise(&session)
            .await
            .expect("a launch to watch");
        let second = dir.join("two");
        let (agent, exit) = launched(&second);
        remember(&backend, &session.id, 2, agent, exit);
        std::fs::write(&first, "").expect("writable");
        assert_eq!(
            stale.wait().await,
            ProcessEnd::NotCurrent,
            "an exit from a container a newer launch replaced is not news"
        );

        // A forgotten launch: this is what a delete does, so its own removal is never recorded.
        let third = dir.join("three");
        let (agent, exit) = launched(&third);
        remember(&backend, &session.id, 3, agent, exit);
        let forgotten = backend
            .supervise(&session)
            .await
            .expect("a launch to watch");
        backend.forget_agent(&session.id);
        std::fs::write(&third, "").expect("writable");
        assert_eq!(
            forgotten.wait().await,
            ProcessEnd::NotCurrent,
            "a delete's own removal is not an exit worth classifying"
        );
        assert!(
            backend.agent(&session.id).is_none(),
            "the forgotten launch is not the session's agent any more"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_session_nothing_launched_has_no_process_to_supervise() {
        // The provisioner asks after a successful pi step; a backend that has launched nothing answers
        // `None` rather than a watcher that would wait for a report nobody sends.
        assert!(backend().supervise(&session()).await.is_none());
    }

    #[test]
    fn the_worktree_is_named_from_the_projects_root_and_the_session() {
        let worktree = backend().worktree(&session());
        assert_eq!(
            worktree.repository,
            Path::new("/nonexistent/projects/holosmith")
        );
        assert_eq!(
            worktree.path,
            Path::new("/nonexistent/projects/.worktrees/0123456789abcdef")
        );
        assert_eq!(worktree.branch, "agent/0123456789abcdef");
    }
}
