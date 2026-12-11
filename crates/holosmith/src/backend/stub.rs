//! The stub backend: the whole lifecycle with no Docker, no git and no agent process
//! (ADR-0001).
//!
//! Its job is to make the API, the event stream and the state machine exercisable before any
//! container exists. So it creates nothing: a provisioning step is a delay and a note, and the
//! lifecycle calls record what they were asked to do and answer `Ok`. That is not a stub of the
//! *contract* — it is the contract, performed by a backend whose resources happen to be empty,
//! which is why the recording is what a test asserts against.
//!
//! The delay is the whole of "a slow start is legible": `serve --backend stub` uses
//! [`StubBackend::default`]'s pace so a human can watch the four provisioning steps arrive, and a test
//! chooses milliseconds. It is a constructor argument and not a config key, because it paces a stub rather
//! than describing the machine (ADR-0006's table is machine settings).
//!
//! **No turn, no frames.** The stub used to script a turn — a boundary, deltas, a tool call — so the stream
//! and the transcript's rendering paths were exercisable with no agent; the transcript is retired and with it
//! the kinds a script would emit (ADR-0147). A demo session's agent is its terminal, which the stub's stand-in
//! draws on ([`StubBackend::with_terminals`]).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::{BackendError, Provisioned, SessionBackend, Step, StepNotes};
use crate::agent::{StandIn, Terminal};
use crate::recording::Recording;
use crate::sessions::Session;
use crate::worktree::Retained;

/// The stub's pace: how long one provisioning step takes under `serve --backend stub`. Long enough that the
/// four provisioning events are visible moments on a phone, short enough that a session is idle in a couple of
/// seconds.
pub const DEFAULT_STEP_DELAY: Duration = Duration::from_millis(200);

/// One thing a caller asked the stub to do, in the order it was asked.
///
/// Denying (`Denied`) fails the call; [`StubBackend::failing_at`] is the provisioning form of it
/// and the one the story asks for. The rest are recorded so a test can prove an operation was
/// reached, which is what a backend with no resources can offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    Provision(Step),
    Undo(Step),
    Stop,
    Resume,
    Delete,
    Snapshot,
}

/// What one call carried, for the calls whose arguments a test cares about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub call: Call,
    /// The session the call named.
    pub session: String,
    /// The call's own words, where it has any: empty for every call that survives.
    pub text: String,
}

/// The in-process backend. `Clone` shares the one recording, so a test keeps a handle after
/// handing a copy to the app.
#[derive(Debug, Clone)]
pub struct StubBackend {
    state: Arc<StubState>,
}

#[derive(Debug)]
struct StubState {
    step_delay: Duration,
    fail_at: Option<Step>,
    /// Whether a `snapshot` fails, which is how a test produces the `409 unsaved_work`.
    fails_snapshot: bool,
    /// Whether a `snapshot` finds no worktree at all, which the delete flow forgives rather than refuses
    /// ([`super::BackendError::NothingToSnapshot`]).
    snapshot_without_worktree: bool,
    /// A scripted process end for [`SessionBackend::supervise`], if a test asked for one.
    exits: Mutex<Option<super::ProcessEnd>>,
    /// Sessions this stub has already handed a watcher for: one process, one exit.
    supervised: Mutex<HashSet<String>>,
    /// The stand-in terminal each session gets when somebody asked for [`StubBackend::with_terminals`], and the ones
    /// handed out so far. `None` is the production stub: a demo session has no terminal, so its pane is refused
    /// (ADR-0138).
    terminals: Mutex<Option<HashMap<String, StandIn>>>,
    /// The session's recorder, set by whoever built this stub — [`crate::backend::Backends::for_run`] in a served
    /// process, the test harness in a test — so a stand-in's drawing is a real recording rather than a screen nobody
    /// can replay (ADR-0140). `None` is a stub built by hand in a unit test, whose stand-ins number their own chunks.
    recording: Mutex<Option<Recording>>,
    recorded: Mutex<Vec<Recorded>>,
}

impl Default for StubBackend {
    fn default() -> Self {
        Self::new(DEFAULT_STEP_DELAY)
    }
}

impl StubBackend {
    /// A stub whose every step takes `step_delay`.
    pub fn new(step_delay: Duration) -> Self {
        Self {
            state: Arc::new(StubState {
                step_delay,
                fail_at: None,
                fails_snapshot: false,
                snapshot_without_worktree: false,
                exits: Mutex::new(None),
                supervised: Mutex::new(HashSet::new()),
                terminals: Mutex::new(None),
                recording: Mutex::new(None),
                recorded: Mutex::new(Vec::new()),
            }),
        }
    }

    /// The same stub, told to fail the named step — and every call to it — with a reason a test
    /// can assert verbatim.
    ///
    /// This is the story's "the stub can be told to fail at a named step". It is a method and
    /// not a config key: nothing an operator runs should be able to sabotage provisioning, and
    /// the failure path is proved by a test rather than by a demo.
    pub fn failing_at(mut self, step: Step) -> Self {
        Arc::get_mut(&mut self.state)
            .expect("a stub that has not been cloned yet is mutable")
            .fail_at = Some(step);
        self
    }

    /// The same stub, told to fail its `snapshot` — the session with uncommitted work the delete flow
    /// refuses to remove (spec item 9).
    ///
    /// `delete` still works, so a test can prove that `?force=true` is what turns the refusal into a
    /// removal. Like [`Self::failing_at`] this is a constructor argument
    /// and not a config key: nothing an operator runs should be able to sabotage a snapshot, and the
    /// refusal's path is proved by a test rather than by a demo. Like [`Self::failing_at`] this is a constructor
    /// argument and not a config key.
    pub fn failing_snapshot(mut self) -> Self {
        Arc::get_mut(&mut self.state)
            .expect("a stub that has not been cloned yet is mutable")
            .fails_snapshot = true;
        self
    }

    /// The same stub, whose `snapshot` answers [`super::BackendError::NothingToSnapshot`] — the session whose
    /// worktree is gone, which a delete carries past instead of refusing (ADR-0164).
    ///
    /// A second knob rather than a mode of [`Self::failing_snapshot`] because the two are the two halves of the
    /// delete's snapshot question: one is work that could not be saved, and the other is no work at all. A stub told
    /// both fails, so a test that sets one is never silently reading the other.
    pub fn snapshot_without_worktree(mut self) -> Self {
        Arc::get_mut(&mut self.state)
            .expect("a stub that has not been cloned yet is mutable")
            .snapshot_without_worktree = true;
        self
    }

    /// The same stub, with a scripted process end: [`super::SessionBackend::supervise`] answers a watcher
    /// that reports this exit, once per session.
    ///
    /// Like [`Self::failing_at`] this is a constructor argument and not a config key: it is how the server's
    /// supervision path is proved without Docker, and nothing an operator runs should be able to make a
    /// session report an exit that never happened.
    pub fn exiting(mut self, code: i32, stderr: &str) -> Self {
        Arc::get_mut(&mut self.state)
            .expect("a stub that has not been cloned yet is mutable")
            .exits = Mutex::new(Some(super::ProcessEnd::Exited {
            code,
            // A stub has no terminal and no CLI: what it is told to print is the *server's* side of an exit, which is
            // where the classifier looks when nothing was drawn (`crate::exit::classify`).
            terminal: String::new(),
            errors: stderr.to_string(),
        }));
        self
    }

    /// The same stub, whose every session has a stand-in terminal: what a pane's two directions need when there is
    /// no container at all (ADR-0138).
    ///
    /// Like [`Self::exiting`] this is a constructor argument and not a config key: it is how the route, the pane's
    /// loop and a reload are proved with no Docker daemon, and nothing an operator runs should be able to make a
    /// session pretend it has a terminal. A session's stand-in is reached with [`Self::stand_in`].
    pub fn with_terminals(mut self) -> Self {
        Arc::get_mut(&mut self.state)
            .expect("a stub that has not been cloned yet is mutable")
            .terminals = Mutex::new(Some(HashMap::new()));
        self
    }

    /// The recording every stand-in of this stub draws through, set by the run that built it (ADR-0140).
    ///
    /// A setter taking `&self` rather than a constructor taking `self`, because a stub's state is shared by every
    /// clone: a test keeps its handle and the app is handed a copy, and the recorder is a fact about the session
    /// both of them mean.
    pub fn recording(&self, recording: Recording) {
        *self
            .state
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(recording);
    }

    /// The stand-in terminal of a session this stub was built with [`Self::with_terminals`] for.
    ///
    /// The test's other end: what the pane wrote is [`StandIn::received`], the grid it set is [`StandIn::resizes`],
    /// and [`StandIn::draw`] is what the terminal "drew". **The first ask makes it**, whether that ask is a pane's or
    /// a test's, because a session's terminal exists before anybody looks at it — that is what "a session that printed
    /// before the page opened is replayed" means (ADR-0140). `None` means this stub has no stand-ins at all.
    pub fn stand_in(&self, session_id: &str) -> Option<StandIn> {
        self.stand_in_with(session_id)
    }

    /// The session's stand-in, made on the first ask from either side.
    fn stand_in_with(&self, session_id: &str) -> Option<StandIn> {
        let recording = self
            .state
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut terminals = self
            .state
            .terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let terminals = terminals.as_mut()?;
        Some(
            terminals
                .entry(session_id.to_string())
                .or_insert_with(|| match recording {
                    Some(recording) => StandIn::recorded(session_id, recording),
                    None => StandIn::new(),
                })
                .clone(),
        )
    }

    /// The stub's pace: the delay before each provisioning step.
    pub fn step_delay(&self) -> Duration {
        self.state.step_delay
    }

    /// Everything asked of this stub so far, in order.
    pub fn recorded(&self) -> Vec<Recorded> {
        self.state
            .recorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The calls alone, in order: the shape most assertions want.
    pub fn calls(&self) -> Vec<Call> {
        self.recorded()
            .into_iter()
            .map(|entry| entry.call)
            .collect()
    }

    /// Note one call and answer the failure if this is the step the stub was told to fail.
    fn note(&self, call: Call, session: &Session, text: &str) -> Result<(), BackendError> {
        self.state
            .recorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Recorded {
                call,
                session: session.id.clone(),
                text: text.to_string(),
            });
        match (call, self.state.fail_at) {
            (Call::Provision(step), Some(fail_at)) if step == fail_at => Err(BackendError::failed(
                format!("the stub backend was told to fail at the {step} step"),
            )),
            _ => Ok(()),
        }
        .and_then(|()| match call {
            Call::Snapshot if self.state.fails_snapshot => Err(BackendError::failed(
                "the stub backend was told to fail its snapshot",
            )),
            Call::Snapshot if self.state.snapshot_without_worktree => {
                Err(BackendError::nothing_to_snapshot(
                    "there is no worktree for this session to snapshot",
                ))
            }
            _ => Ok(()),
        })
    }
}

impl SessionBackend for StubBackend {
    async fn provision(
        &self,
        session: &Session,
        step: Step,
        _notes: Option<StepNotes>,
    ) -> Result<Provisioned, BackendError> {
        // Recorded before the wait, so a test can observe a step in flight — and so the failure
        // is ordered after the delay a real step would have spent: a stub that failed instantly
        // would hide a provisioner that assumed the step had taken time.
        let outcome = self.note(Call::Provision(step), session, "");
        tokio::time::sleep(self.state.step_delay).await;
        // Nothing the row records, not even for the worktree step: the stub's job is the lifecycle, and
        // a worktree under it would make every test that provisions need a git repository (ADR-0015).
        // The Docker backend is where the worktree is real, and `tests/backend_contract.rs` is where the
        // two are asked the same questions.
        outcome.map(|()| Provisioned::Nothing)
    }

    async fn undo(&self, session: &Session, step: Step) -> Result<(), BackendError> {
        // No delay: undoing nothing is nothing to wait for.
        self.note(Call::Undo(step), session, "")
    }

    async fn stop(&self, session: &Session) -> Result<(), BackendError> {
        self.note(Call::Stop, session, "")
    }

    async fn resume(&self, session: &Session) -> Result<(), BackendError> {
        self.note(Call::Resume, session, "")
    }

    async fn delete(&self, session: &Session, _retained: &Retained) -> Result<(), BackendError> {
        // The keep-rule is a repository question and this backend has no repository (ADR-0015), which is
        // also why `retained` answered `nothing` — a promise the ledger of calls does not need to repeat.
        self.note(Call::Delete, session, "")
    }

    async fn retained(
        &self,
        _session: &Session,
        _targets: &[String],
        _landed: Option<&str>,
    ) -> Result<Retained, BackendError> {
        Ok(Retained::nothing())
    }

    async fn snapshot(&self, session: &Session) -> Result<(), BackendError> {
        self.note(Call::Snapshot, session, "")
    }

    /// A stand-in terminal per session, when [`Self::with_terminals`] asked for them.
    ///
    /// One per session and made on the first ask, so two panes of one session share the bytes they type and the grid
    /// they draw for — which is the fact the route's reload and two-pane tests measure, and the same shape a real
    /// session has (one pty, many panes).
    async fn terminal(&self, session: &Session) -> Option<Terminal> {
        self.stand_in_with(&session.id)
            .map(|stand_in| stand_in.terminal())
    }

    /// A scripted process end, once per session, or `None` when this stub was not told to script one.
    ///
    /// The stub has no process, so without this the server's half — the provisioner spawning
    /// the task that calls [`crate::exit::Exits::record`] — would only be provable by driving a real
    /// container. The exit is delivered immediately: the row is then moved from whichever state it is in
    /// (`starting` before the settle, `idle` after), which is exactly the table's `unexpected_exit` row and
    /// the same race a real agent that dies a millisecond after its handshake produces.
    async fn supervise(&self, session: &Session) -> Option<super::ExitWatcher> {
        let scripted = {
            let state = self
                .state
                .exits
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.clone()?
        };
        {
            let mut given = self
                .state
                .supervised
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !given.insert(session.id.clone()) {
                // One process, one exit: a second watcher would wait for a report nobody sends.
                return None;
            }
        }
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = sender.send(scripted);
        Some(super::ExitWatcher::new(receiver))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::Status;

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
            client_key: Some("the-key".to_string()),
            network: false,
            created_at: 1_760_000_000,
            last_active_at: 1_760_000_000,
            stopped_at: None,
            usage_in: 0,
            usage_out: 0,
        }
    }

    /// A stub with no delay: these tests are about the recording, not about the clock.
    fn immediate() -> StubBackend {
        StubBackend::new(Duration::from_millis(1))
    }

    #[tokio::test]
    async fn every_operation_is_recorded_with_the_session_it_named() {
        let stub = immediate();
        let session = session();
        for step in Step::ALL {
            stub.provision(&session, step, None)
                .await
                .expect("a step passes");
            stub.undo(&session, step).await.expect("an undo passes");
        }
        stub.stop(&session).await.expect("stop");
        stub.resume(&session).await.expect("resume");
        stub.delete(&session, &Retained::nothing())
            .await
            .expect("delete");
        stub.snapshot(&session).await.expect("snapshot");

        let recorded = stub.recorded();
        assert!(
            recorded.iter().all(|entry| entry.session == session.id),
            "a call lost its session"
        );
        let calls: Vec<Call> = recorded.iter().map(|entry| entry.call).collect();
        assert_eq!(
            calls,
            [
                Call::Provision(Step::Worktree),
                Call::Undo(Step::Worktree),
                Call::Provision(Step::Network),
                Call::Undo(Step::Network),
                Call::Provision(Step::Container),
                Call::Undo(Step::Container),
                Call::Provision(Step::Pi),
                Call::Undo(Step::Pi),
                Call::Stop,
                Call::Resume,
                Call::Delete,
                Call::Snapshot,
            ]
        );
    }

    #[tokio::test]
    async fn the_step_it_was_told_to_fail_fails_and_the_others_do_not() {
        let stub = immediate().failing_at(Step::Container);
        let session = session();
        stub.provision(&session, Step::Worktree, None)
            .await
            .expect("worktree is not the failing step");
        let error = stub
            .provision(&session, Step::Container, None)
            .await
            .expect_err("container is the failing step");
        assert_eq!(
            error.to_string(),
            "the stub backend was told to fail at the container step"
        );
        stub.provision(&session, Step::Pi, None)
            .await
            .expect("pi is not the failing step");
        // The failure is a provisioning failure only: undo must still work, or the provisioner
        // could not clean up the steps that did complete.
        stub.undo(&session, Step::Network)
            .await
            .expect("undo is never the failing step");
    }

    #[tokio::test]
    async fn a_step_takes_the_delay_it_was_built_with() {
        let stub = StubBackend::new(Duration::from_millis(60));
        assert_eq!(stub.step_delay(), Duration::from_millis(60));
        assert_eq!(
            StubBackend::default().step_delay(),
            DEFAULT_STEP_DELAY,
            "serve's stub paces itself with DEFAULT_STEP_DELAY"
        );
        let started = std::time::Instant::now();
        stub.provision(&session(), Step::Worktree, None)
            .await
            .expect("a step passes");
        assert!(
            started.elapsed() >= Duration::from_millis(60),
            "the step returned before its delay: {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn a_clone_shares_the_one_recording() {
        let stub = immediate();
        let handed_over = stub.clone();
        handed_over
            .provision(&session(), Step::Worktree, None)
            .await
            .expect("a step passes");
        assert_eq!(stub.calls(), [Call::Provision(Step::Worktree)]);
    }
}
