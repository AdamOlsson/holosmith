//! What provisioning and the session lifecycle actually do, behind one trait.
//!
//! Two backends exist from this story on: the in-process **stub backend** that runs the whole
//! lifecycle with no Docker, git or agent binary (ADR-0001), and the **Docker backend** that
//!  fills in. `runtime::Backend` is which one *this run* uses — a choice — and
//! [`SessionBackend`] is the behaviour both must provide. The two are different things with
//! similar names, so the selector stays in [`crate::runtime`] and the trait lives here.
//!
//! Every step of provisioning is one call, not one loop: the provisioner decides the order and
//! reports progress, and a backend decides what one step *means*. The alternative — a single
//! `provision()` that ran all four — would put the progress reporting inside every backend and
//! give the Docker backend a reason to emit its own events.

mod docker;
mod stub;

use std::borrow::Cow;
use std::fmt;

use serde::Serialize;

pub use docker::DockerBackend;
pub use stub::{Call, Recorded, StubBackend};

use crate::agent::Terminal;
use crate::container::ContainerSettings;
use crate::events::EventWriter;
use crate::recording::Recording;
use crate::runtime::Backend;
use crate::sessions::Session;
use crate::worktree::Retained;

/// One stage of provisioning, in the order the spec names them (item 7).
///
/// The word is the payload's `step` value, and this is the only spelling of it: the enum
/// serialises through [`Self::as_str`] rather than through a derive, so the wire word, the log
/// word and the test's expectation cannot drift (the `Status` precedent, ADR-0011).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Step {
    /// `<projects>/.worktrees/<id>` and the branch `agent/<id>`.
    Worktree,
    /// The session's private network and the proxies joined to it.
    Network,
    /// `docker run … s_<id>`.
    Container,
    /// The agent process inside the container is ready for a turn.
    Pi,
}

impl Step {
    /// Every step, in the order a provisioner runs them.
    pub const ALL: [Step; 4] = [Step::Worktree, Step::Network, Step::Container, Step::Pi];

    /// The text the event payload and the log carry.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Worktree => "worktree",
            Self::Network => "network",
            Self::Container => "container",
            Self::Pi => "pi",
        }
    }

    /// The step a word names, if it names one. Used by the config's failure injection and by
    /// tests; the payload's `step` is written from `as_str`, never parsed back in production.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.as_str() == text)
    }
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The one spelling: a derive with `rename_all` would be a second place the four words live.
impl Serialize for Step {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// What a provisioning step says while it works, when somebody is listening.
///
/// [`crate::progress::Progress`]'s own trait over the session row rather than a terminal: the container step may have
/// to build two images before `docker run`, and `building hs-foo:…` has to reach `GET /api/sessions` — a session that
/// sits `starting` for six minutes with nothing on its row is the thing this exists to prevent
/// ([`crate::imagebuild`]).
///
/// Boxed and owned because the step hands it to the worker that runs the build: a `&mut` borrow cannot outlive the
/// call that made it, and a build is a subprocess that must not run on a `tokio` worker. `None` is "nobody is
/// listening" — a resume, whose ladder has no row of its own to write, and a test that wants the step only.
pub type StepNotes = Box<dyn crate::progress::Progress + Send>;

/// Why a backend could not do something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    /// The backend does not implement this operation in this build: the Docker backend until the
    /// story that fills the operation in, and nothing else. Carrying the step keeps
    /// the reason specific.
    Unsupported {
        step: Option<Step>,
        detail: Cow<'static, str>,
    },
    /// The operation ran and failed, for `reason`. The text reaches the row's `status_reason`
    /// and the `session.status` event, so it is written for the operator.
    Failed { reason: String },
}

impl BackendError {
    /// A step the backend cannot run yet.
    pub fn unsupported_step(step: Step, detail: &'static str) -> Self {
        Self::Unsupported {
            step: Some(step),
            detail: Cow::Borrowed(detail),
        }
    }

    /// An operation the backend cannot run yet, on a backend whose word is `backend`.
    ///
    /// The sentence is owned rather than leaked: this path is reached only by a backend that does
    /// not implement an operation, and a leak per call would be a slow, permanent growth the day
    /// an endpoint starts calling the lifecycle methods of such a backend.
    pub fn unsupported(backend: &str, operation: &str) -> Self {
        Self::Unsupported {
            step: None,
            detail: Cow::Owned(format!(
                "the {backend} backend does not implement {operation} yet"
            )),
        }
    }

    /// A failure with an operator-readable reason.
    pub fn failed(reason: impl Into<String>) -> Self {
        Self::Failed {
            reason: reason.into(),
        }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported {
                step: Some(step),
                detail,
            } => write!(f, "the {step} step: {detail}"),
            Self::Unsupported { step: None, detail } => f.write_str(detail.as_ref()),
            Self::Failed { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for BackendError {}

/// How a turn ended, as the backend saw it.
///
/// The backend reports what happened to the turn it was asked to run; the runner still chooses the
/// table row (ADR-0019: the backend emits, the server decides). Two answers are enough for both
/// rows `running` has: [`Self::Settled`] is the agent finishing on its own, [`Self::Aborted`] is a
/// turn that stopped because [`SessionBackend::abort`] or [`SessionBackend::stop`] cut it short — a
/// forced stop lands on the same table row as an abort, because the caller ascends the ladder and
/// the row is already `stopped` by then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    /// The agent finished everything for this turn.
    Settled,
    /// Something stopped the turn before the agent finished.
    Aborted,
}

/// What one provisioning step made that the row records.
///
/// A backend **emits** frames and cannot write the row (ADR-0019), so a step that creates something the
/// row names answers with it and the provisioner writes it. Three of the four steps record nothing, and
/// that is the variant they answer: there is no "no worktree" worth writing, because the row's columns
/// already say what the first provision left there.
///
/// An enum rather than a struct of `Option` fields, so a step that records something *cannot* answer
/// half of it: the worktree's path and its base commit are one fact about one worktree, and `ahead`
///  is measured from the second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provisioned {
    /// The step built nothing the row names.
    Nothing,
    /// The worktree step made this session's worktree: where it is, and the commit its branch starts
    /// from. The row's `worktree` and `base_commit` columns are these two values (spec item 1).
    Worktree {
        /// `<projects>/.worktrees/<id>`, as the row stores it and as mounts it at `/work`.
        path: String,
        /// The commit `agent/<id>` starts from.
        base_commit: String,
        /// `true` when this provision **created** the worktree, `false` when it adopted one that was
        /// already there. It is the difference between work this step owns and work it found, which is
        /// what [`Self::undoable`] answers.
        created: bool,
    },
}

impl Provisioned {
    /// Whether the provisioner has anything to undo for this step.
    ///
    /// A step that completed is undone when a later step fails (ADR-0015: a provision leaves no partial
    /// resource behind), with one exception: **a worktree the step adopted is not its to take back.** The
    /// files and the commits on it were the session's before this provision ran — a resume arrives with
    /// them (ADR-0022), and the step re-attaches rather than recreates — so deleting them because the
    /// *network* step refused would throw away an agent's work to tidy up after a step that never made
    /// anything.
    ///
    /// [`Self::Nothing`] is undoable: a step that built nothing outside the process still ran, and the
    /// stub's teardown is recorded (and asserted) so a backend that does build something has a shape to
    /// fill.
    pub fn undoable(&self) -> bool {
        match self {
            Self::Nothing => true,
            Self::Worktree { created, .. } => *created,
        }
    }
}

/// What the end of a supervised agent process means for its session.
///
/// The server's exit policy ([`crate::exit`]) classifies an exit with three questions — was this stop
/// asked for, did it exit 0, what did it print — and this is the fourth: **is this exit still about the
/// session's container?** A forced stop resumes immediately (the ladder's rung two), so the previous
/// container's exit can arrive after a new one has been launched, and classifying it then would turn a
/// stop the server asked for into an `error` row (ADR-0038's inherited ordering constraint). The backend
/// is the only thing that knows which container is current, so it answers here rather than the server
/// asking later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessEnd {
    /// The process that ended is the session's current container: its exit is news.
    Exited {
        /// The container's exit code, as `docker run -i` reports it.
        code: i32,
        /// The tail of the terminal's bytes: what pi drew, which is also what pi printed on stderr (ADR-0137).
        terminal: String,
        /// The tail of `docker run`'s own stderr: Docker's sentences and the helper's refusals.
        errors: String,
    },
    /// A newer container for this session had already been launched, or the process was never the
    /// session's to report. Nothing to record: the row's own caller already said what happened.
    NotCurrent,
}

/// One session's agent process, supervised from the server's side of the pipe.
///
/// A backend hands one of these out once, after a launch it owns; the server awaits it and records the
/// exit ([`crate::exit::Exits::record`]) — because a backend emits frames and never writes a row
/// (ADR-0019). Dropping the watcher is allowed and means "nobody is recording this one": the process is
/// still the backend's to reap and to classify as stale.
pub struct ExitWatcher {
    receiver: tokio::sync::oneshot::Receiver<ProcessEnd>,
}

impl std::fmt::Debug for ExitWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExitWatcher")
    }
}

impl ExitWatcher {
    /// Wrap the receiver a backend's supervisor sends the answer on.
    pub fn new(receiver: tokio::sync::oneshot::Receiver<ProcessEnd>) -> Self {
        Self { receiver }
    }

    /// Wait for the process to end and answer what that means.
    ///
    /// A sender that is gone (the backend dropped the task) answers [`ProcessEnd::NotCurrent`]: there is no
    /// report, and an `error` row invented from a missing report would be worse than the silence.
    pub async fn wait(self) -> ProcessEnd {
        match self.receiver.await {
            Ok(end) => end,
            Err(_) => ProcessEnd::NotCurrent,
        }
    }
}

/// The eight operations the story names, plus the per-step undo a failed provisioning needs.
///
/// `async fn` in a trait, which is not object-safe: the crate never holds a `dyn SessionBackend`
/// (it holds [`Backends`]), and there is no implementation outside this crate, so the
/// alternative — an `async_trait` dependency — would buy a virtual call this code cannot make.
#[allow(async_fn_in_trait)]
pub trait SessionBackend {
    /// Run one provisioning step for `session`, and answer what it made that the row records.
    ///
    /// Most steps record nothing and answer [`Provisioned::Nothing`]. The worktree step answers the path
    /// and the commit its branch starts from, because the provisioner is what writes a row (ADR-0019) —
    /// the backend has no `SessionRepository` and must not grow one.
    ///
    /// `notes` is where a step says what it is doing while it takes minutes ([`StepNotes`]): the container step
    /// builds any image `docker run` needs, and a step that said nothing would leave the row `starting` with no
    /// sentence for as long as a build takes.
    async fn provision(
        &self,
        session: &Session,
        step: Step,
        notes: Option<StepNotes>,
    ) -> Result<Provisioned, BackendError>;

    /// Undo one completed provisioning step, leaving no partial resource behind.
    ///
    /// Called in the reverse of the order the steps ran, and only for the steps that completed.
    async fn undo(&self, session: &Session, step: Step) -> Result<(), BackendError>;

    /// Start a turn: send `prompt` to the agent, and report what the turn produces as events.
    ///
    /// The backend **emits** a turn's frames and never decides a state (D6): it is handed the
    /// writer, because the frames are the backend's own output, and it has no `Transitioner`, so a
    /// state change stays the server's. The stub scripts a turn and pumps pi's RPC into the
    /// same writer.
    ///
    /// The answer says **how** the turn ended, which is the one thing the server cannot
    /// observe: `Settled` is the agent finishing, `Aborted` is an [`Self::abort`] or [`Self::stop`]
    /// cutting the turn short. It is not a state decision — the runner maps it onto the table
    /// (`agent_settled` or `abort_completed`) — but without it the two rows would be
    /// indistinguishable from the outside.
    async fn start_turn(
        &self,
        session: &Session,
        prompt: &str,
        events: &EventWriter,
    ) -> Result<TurnEnd, BackendError>;

    /// Add guidance to the turn that is running.
    async fn steer(&self, session: &Session, text: &str) -> Result<(), BackendError>;

    /// Drop the prompts the agent has queued but not started.
    ///
    /// The abort ladder's first step, and its own operation rather than part of [`Self::abort`],
    /// because the spec names two RPC calls in order (item 16 §1) and an agent whose queue survives
    /// an abort starts the next prompt the operator no longer wants.
    async fn clear_queue(&self, session: &Session) -> Result<(), BackendError>;

    /// End the running turn early.
    ///
    /// Returns once the agent has been told, not once the turn has stopped: the turn's own
    /// `start_turn` answers [`TurnEnd::Aborted`] when the agent gets there, and the ladder is what
    /// waits for it (ADR-0020).
    async fn abort(&self, session: &Session) -> Result<(), BackendError>;

    /// Stop the container, keeping the worktree, the history and the events.
    async fn stop(&self, session: &Session) -> Result<(), BackendError>;

    /// Bring a stopped session back, with the same id.
    async fn resume(&self, session: &Session) -> Result<(), BackendError>;

    /// Remove everything the session owns, keeping what `retained` names.
    ///
    /// `retained` is [`Self::retained`]'s answer, handed rather than recomputed: the request that answered
    /// 202 is what told the operator what survives, so the teardown must apply *that* decision or the two
    /// can disagree about a commit that landed between them.
    async fn delete(&self, session: &Session, retained: &Retained) -> Result<(), BackendError>;

    /// What a teardown of `session` must leave in its repository (spec item 9).
    ///
    /// `targets` is the config's `[merge] targets` — the branches a merge would land in, and therefore the
    /// branches that answer "is this already merged?". It travels as an argument because the answer is the
    /// repository's (a backend question) and the list is the machine's (a config question).
    ///
    /// `landed` is a request's own knowledge rather than a question for the repository: the commit a **merge**
    /// measured and put in a target, when the request that is deleting is the one that landed it (, spec
    /// item 12's rule 5). [`Worktree::retained`] decides what it is worth — a branch whose tip is that commit is
    /// not kept, and one that has moved since is the ordinary question's (ADR-0065 D6).
    ///
    /// A backend with no repository answers [`Retained::nothing`]: the stub mounts nothing, so it keeps
    /// nothing, and a machine with no project has nothing of this session's to keep either.
    async fn retained(
        &self,
        session: &Session,
        targets: &[String],
        landed: Option<&str>,
    ) -> Result<Retained, BackendError>;

    /// Record uncommitted work without touching the branch or the working tree.
    async fn snapshot(&self, session: &Session) -> Result<(), BackendError>;

    /// The session's terminal, for one pane to attach to (ADR-0138).
    ///
    /// A handle rather than a value, like [`Self::supervise`], because what a pane holds is a connection to a live
    /// process: the output it draws from that moment on and the one serialised way to write into it. `None` is "this
    /// session has no live terminal" — the stub's, unless a test gave it a stand-in, and a Docker session that is
    /// stopped, has exited, or was never launched — and it is the answer ADR-0008's envelope turns into one code and
    /// one sentence.
    ///
    /// **A pane never creates a terminal.** Exactly one pty exists per session and the launch made it, inside the
    /// container, under the per-session start lock ADR-0037 defines (ADR-0135 D4, ADR-0137); so "two panes must not
    /// spawn two ptys" is satisfied structurally rather than by a second lock: there is nothing here that could
    /// spawn one. A session with two panes is two handles on one pty, and two browsers typing into one terminal is
    /// what the terminal is.
    async fn terminal(&self, session: &Session) -> Option<Terminal>;

    /// Hand over the supervision of the agent process a successful pi step left running.
    ///
    /// Called once, after [`Step::Pi`], by the provisioner — the one place that has both the database and
    /// the events an exit's consequences need (ADR-0019). `None` means "this backend has no process to
    /// supervise": the stub never starts one, and a Docker session whose launch never happened has nothing
    /// to report. Answering `None` a second time for the same session is correct rather than a bug — an exit
    /// happens once, and a second watcher would wait for a report that never comes.
    async fn supervise(&self, session: &Session) -> Option<ExitWatcher>;
}

/// The backend this run uses.
///
/// An enum rather than a `Box<dyn SessionBackend>`, because `async fn` in a trait is not
/// object-safe and every impl is in this crate; the implementation below is one `match` per
/// operation and adds no behaviour of its own.
#[derive(Debug, Clone)]
pub enum Backends {
    Stub(StubBackend),
    /// Boxed: the Docker backend carries the whole [`ContainerSettings`](crate::container::ContainerSettings),
    /// and the two name prefixes grew it past the size where an enum variant is worth inlining. One value lives in
    /// `AppState` for the process's life, so the indirection is free and the alternative — a `Box` in every field that
    /// did not need one — is worse.
    Docker(Box<DockerBackend>),
}

impl Backends {
    /// The backend `runtime::Backend` selects, in the machine `container` describes.
    ///
    /// The container settings are what the Docker backend needs to name anything at all: a session's
    /// worktree and repository hang off the projects root, and a container needs an image, a
    /// daemon's address and its limits. The stub needs none of it and ignores it — it provisions
    /// nothing outside the process (ADR-0015).
    ///
    /// `recording` is the session's recorder, and it travels **with** the backend because the bytes are recorded
    /// where they arrive: the Docker backend's terminal reader and the stub's stand-in are the two producers, and
    /// neither is a route (ADR-0140).
    pub fn for_run(backend: Backend, container: ContainerSettings, recording: Recording) -> Self {
        match backend {
            Backend::Stub => {
                let stub = StubBackend::default();
                stub.recording(recording);
                Self::Stub(stub)
            }
            Backend::Docker => Self::Docker(Box::new(DockerBackend::new(container, recording))),
        }
    }

    /// The backend's own word: what a log line and a reason call it.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stub(_) => "stub",
            Self::Docker(_) => "docker",
        }
    }

    /// Whether the project this create names may be mounted, and why not when it may not.
    ///
    /// The question belongs to the backend that mounts a repository: a stub session has no repository at
    /// all, so it refuses nothing and every stub test and the gate's stub boot need no project on disk
    /// (ADR-0015). It is answered here rather than in the handler for that reason — one place knows which
    /// backend runs, and it is the one that already holds the projects root.
    pub fn refuse_project(&self, project: &str) -> Result<(), crate::worktree::Refusal> {
        match self {
            Self::Stub(_) => Ok(()),
            Self::Docker(backend) => backend.refuse_project(project),
        }
    }
}

impl SessionBackend for Backends {
    async fn provision(
        &self,
        session: &Session,
        step: Step,
        notes: Option<StepNotes>,
    ) -> Result<Provisioned, BackendError> {
        match self {
            Self::Stub(backend) => backend.provision(session, step, notes).await,
            Self::Docker(backend) => backend.provision(session, step, notes).await,
        }
    }

    async fn undo(&self, session: &Session, step: Step) -> Result<(), BackendError> {
        match self {
            Self::Stub(backend) => backend.undo(session, step).await,
            Self::Docker(backend) => backend.undo(session, step).await,
        }
    }

    async fn start_turn(
        &self,
        session: &Session,
        prompt: &str,
        events: &EventWriter,
    ) -> Result<TurnEnd, BackendError> {
        match self {
            Self::Stub(backend) => backend.start_turn(session, prompt, events).await,
            Self::Docker(backend) => backend.start_turn(session, prompt, events).await,
        }
    }

    async fn steer(&self, session: &Session, text: &str) -> Result<(), BackendError> {
        match self {
            Self::Stub(backend) => backend.steer(session, text).await,
            Self::Docker(backend) => backend.steer(session, text).await,
        }
    }

    async fn clear_queue(&self, session: &Session) -> Result<(), BackendError> {
        match self {
            Self::Stub(backend) => backend.clear_queue(session).await,
            Self::Docker(backend) => backend.clear_queue(session).await,
        }
    }

    async fn abort(&self, session: &Session) -> Result<(), BackendError> {
        match self {
            Self::Stub(backend) => backend.abort(session).await,
            Self::Docker(backend) => backend.abort(session).await,
        }
    }

    async fn stop(&self, session: &Session) -> Result<(), BackendError> {
        match self {
            Self::Stub(backend) => backend.stop(session).await,
            Self::Docker(backend) => backend.stop(session).await,
        }
    }

    async fn resume(&self, session: &Session) -> Result<(), BackendError> {
        match self {
            Self::Stub(backend) => backend.resume(session).await,
            Self::Docker(backend) => backend.resume(session).await,
        }
    }

    async fn delete(&self, session: &Session, retained: &Retained) -> Result<(), BackendError> {
        match self {
            Self::Stub(backend) => backend.delete(session, retained).await,
            Self::Docker(backend) => backend.delete(session, retained).await,
        }
    }

    async fn retained(
        &self,
        session: &Session,
        targets: &[String],
        landed: Option<&str>,
    ) -> Result<Retained, BackendError> {
        match self {
            Self::Stub(backend) => backend.retained(session, targets, landed).await,
            Self::Docker(backend) => backend.retained(session, targets, landed).await,
        }
    }

    async fn snapshot(&self, session: &Session) -> Result<(), BackendError> {
        match self {
            Self::Stub(backend) => backend.snapshot(session).await,
            Self::Docker(backend) => backend.snapshot(session).await,
        }
    }

    async fn terminal(&self, session: &Session) -> Option<Terminal> {
        match self {
            Self::Stub(backend) => backend.terminal(session).await,
            Self::Docker(backend) => backend.terminal(session).await,
        }
    }

    async fn supervise(&self, session: &Session) -> Option<ExitWatcher> {
        match self {
            Self::Stub(backend) => backend.supervise(session).await,
            Self::Docker(backend) => backend.supervise(session).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_steps_keep_the_specs_order_and_their_word() {
        let words: Vec<&str> = Step::ALL.iter().map(|step| step.as_str()).collect();
        assert_eq!(words, ["worktree", "network", "container", "pi"]);
    }

    #[test]
    fn every_step_parses_back_from_its_word() {
        for step in Step::ALL {
            assert_eq!(Step::parse(step.as_str()), Some(step));
            assert_eq!(step.to_string(), step.as_str());
            assert_eq!(
                serde_json::to_string(&step).expect("a step is one JSON string"),
                format!("\"{}\"", step.as_str())
            );
        }
        for text in ["", "Worktree", "worktree ", "docker", "pi ready"] {
            assert_eq!(Step::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_for_run_backend_carries_the_word_it_was_chosen_by() {
        for (choice, word) in [(Backend::Stub, "stub"), (Backend::Docker, "docker")] {
            let backend = Backends::for_run(
                choice,
                ContainerSettings::at("/srv/holosmith/projects", "/srv/holosmith/data"),
                crate::recording::scratch().0,
            );
            assert_eq!(backend.as_str(), word);
        }
        assert_eq!(
            Backends::for_run(
                Backend::default(),
                ContainerSettings::at("/srv/holosmith/projects", "/srv/holosmith/data"),
                crate::recording::scratch().0,
            )
            .as_str(),
            "docker",
            "the default run's backend is the Docker one (ADR-0001: the stub is opt-in)"
        );
    }

    #[test]
    fn an_unsupported_step_says_which_step_it_was() {
        let error = BackendError::unsupported_step(Step::Network, "no Docker here");
        assert_eq!(error.to_string(), "the network step: no Docker here");
        let error = BackendError::unsupported("docker", "provision");
        assert_eq!(
            error.to_string(),
            "the docker backend does not implement provision yet"
        );
        assert!(matches!(
            error,
            BackendError::Unsupported { step: None, .. }
        ));
        assert_eq!(
            BackendError::failed("the image is missing").to_string(),
            "the image is missing"
        );
    }
}
