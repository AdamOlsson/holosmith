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
//! [`StubBackend::default`]'s pace so a human can watch the four provisioning steps arrive and then
//! watch a turn's frames arrive one by one, and a test chooses milliseconds. It is a constructor
//! argument and not a config key, because it paces a stub rather than describing the machine
//! (ADR-0006's table is machine settings).
//!
//! A turn is a *script*: the stub emits the frames ADR-0018 and pin — a boundary, thinking and
//! text deltas on one message id, a tool call, usage and the closing boundary — so the API, the
//! stream and every rendering path of the session screen are exercisable with no agent process. The
//! words live in [`StubBackend::script`] and nowhere else.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;

use super::{BackendError, Provisioned, SessionBackend, Step, StepNotes, TurnEnd};
use crate::agent::{StandIn, Terminal};
use crate::clock;
use crate::events::{
    EventWriter, MESSAGE_DELTA, MESSAGE_END, NewEvent, TOOL_END, TOOL_START, TURN_END, TURN_START,
};
use crate::recording::Recording;
use crate::sessions::Session;
use crate::worktree::Retained;

/// The stub's pace: how long one provisioning step, and one frame of a turn, takes under
/// `serve --backend stub`. Long enough that the four provisioning events and a turn's dozen frames
/// are visible moments on a phone, short enough that a session is idle in a couple of seconds.
pub const DEFAULT_STEP_DELAY: Duration = Duration::from_millis(200);

// The kinds a turn's script emits, in the order `StubBackend::script` emits them: three are
// ADR-0018's (`turn.start`, `message.delta`, `turn.end`), and `tool.start`, `tool.end` and
// `message.end` are the payloads for the rendering paths and fill in. The names
// themselves live in `crate::events`, because the writer reads `message.end`'s usage.

/// The stub's turn counter, and the instant it was first asked to mint one.
///
/// A message id and a tool id must be unique **for the life of the session's event log**, which
/// outlives the process: the log is durable (ADR-0013) and a client folds the whole replay into one
/// block per message id, so a restart that started over at `msg-1` would append the next turn's
/// text into the previous turn's block. The counter alone therefore cannot be the id, and the stub
/// has no database handle to read a durable number from (it deliberately has no state). The
/// process's own start instant supplies the missing range: a restarted process mints a disjoint set
/// of ids.
static NEXT_TURN: AtomicU64 = AtomicU64::new(1);

fn minted_instant() -> u128 {
    static INSTANT: OnceLock<u128> = OnceLock::new();
    *INSTANT.get_or_init(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    })
}

/// One thing a caller asked the stub to do, in the order it was asked.
///
/// Denying (`Denied`) fails the call; [`StubBackend::failing_at`] is the provisioning form of it
/// and the one the story asks for. The rest are recorded so a test can prove an operation was
/// reached, which is what a backend with no resources can offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    Provision(Step),
    Undo(Step),
    StartTurn,
    Steer,
    ClearQueue,
    Abort,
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
    /// The turn's text: the prompt for [`Call::StartTurn`], the guidance for [`Call::Steer`],
    /// and empty otherwise.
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
    /// Sessions whose running turn has been asked to stop, by `abort` or by `stop`. The turn loop
    /// reads and clears the entry between frames, so the flag lives at most as long as one turn.
    stopping: Mutex<HashSet<String>>,
    /// Whether an `abort` is ignored, which is how a test produces a rung-2 ladder.
    ignores_abort: bool,
    /// Whether a `snapshot` fails, which is how a test produces the `409 unsaved_work`.
    fails_snapshot: bool,
    /// Whether a turn's `message.end` carries no usage, which is how a test produces the backend
    /// spec item 13 says the token budget cannot count.
    omits_usage: bool,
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
                stopping: Mutex::new(HashSet::new()),
                ignores_abort: false,
                fails_snapshot: false,
                omits_usage: false,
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

    /// The same stub, told to ignore `abort` — the hung agent the rung 2 exists for.
    ///
    /// `clear_queue` and `abort` are still recorded and still answer `Ok`; the running turn simply
    /// does not stop, so the ladder's grace expires and the forced rung fires. Like
    /// [`Self::failing_at`] this is a constructor argument and not a config key: nothing an operator
    /// runs should be able to make abort lie, and the ladder's second rung is proved by a test.
    pub fn ignoring_abort(mut self) -> Self {
        Arc::get_mut(&mut self.state)
            .expect("a stub that has not been cloned yet is mutable")
            .ignores_abort = true;
        self
    }

    /// The same stub, told to fail its `snapshot` — the session with uncommitted work the delete flow
    /// refuses to remove (spec item 9).
    ///
    /// `delete` still works, so a test can prove that `?force=true` is what turns the refusal into a
    /// removal. Like [`Self::failing_at`] and [`Self::ignoring_abort`] this is a constructor argument
    /// and not a config key: nothing an operator runs should be able to sabotage a snapshot, and the
    /// refusal's path is proved by a test rather than by a demo.
    pub fn failing_snapshot(mut self) -> Self {
        Arc::get_mut(&mut self.state)
            .expect("a stub that has not been cloned yet is mutable")
            .fails_snapshot = true;
        self
    }

    /// The same stub, with turns that report no usage — the backend spec item 13's contingency is
    /// about, where the agent cannot say what a message cost.
    ///
    /// The frame is still emitted, with its message id and without the `usage` object, which is what a
    /// real backend mapping a protocol that reports nothing would send: the message ended, and its cost
    /// is unknown. The screen then says so rather than showing zeros, and the budget has nothing to
    /// count. Like [`Self::failing_at`], [`Self::ignoring_abort`] and [`Self::failing_snapshot`] this is
    /// a constructor argument and not a config key: nothing an operator runs should be able to blind the
    /// budget.
    pub fn omitting_usage(mut self) -> Self {
        Arc::get_mut(&mut self.state)
            .expect("a stub that has not been cloned yet is mutable")
            .omits_usage = true;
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

    /// Ask this session's running turn to stop: rung 1's `abort`, or rung 2's `stop`.
    fn request_stop(&self, session_id: &str) {
        self.state
            .stopping
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session_id.to_string());
    }

    /// Take the stop request, if there is one.
    ///
    /// `remove`, not `contains`: observing the request is what consumes it, so a request a turn
    /// acted on cannot make the next turn of the same session abort before it starts. A request that
    /// arrives before its turn's loop begins is cleared there for the same reason — see
    /// [`SessionBackend::start_turn`](super::SessionBackend::start_turn).
    fn take_stop_request(&self, session_id: &str) -> bool {
        self.state
            .stopping
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(session_id)
    }

    /// The stub's pace: the delay before each provisioning step and before each frame of a turn.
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
            _ => Ok(()),
        })
    }
}

impl StubBackend {
    /// One turn's frames, in the order a browser sees them: the two boundaries, thinking and text on
    /// one message id, one tool call with its output, the message's end with its usage, and the
    /// closing boundary.
    ///
    /// The payloads are `serde_json`'s, so the words an event carries live once. `turn` is the
    /// counter's value: it names the message (`msg-<turn>`) and the tool call (`tool-<turn>`), so a
    /// second turn is a second block in the transcript. `usage` is `false` for
    /// [`StubBackend::omitting_usage`]'s stub, whose `message.end` carries no counts at all.
    fn script(turn: u64, usage: bool) -> Vec<(&'static str, String)> {
        // `<process instant>-<turn>`: unique within the session's log (the counter) and disjoint
        // across restarts (the instant), which is the whole of what ADR-0018 asks of an id.
        let message = format!("msg-{}-{turn}", minted_instant());
        let tool = format!("tool-{}-{turn}", minted_instant());
        let delta = |kind: &str, text: &str| {
            json!({"message_id": message, "kind": kind, "text": text}).to_string()
        };
        vec![
            (TURN_START, json!({}).to_string()),
            (
                MESSAGE_DELTA,
                delta("thinking", "The prompt names the app shell."),
            ),
            (
                MESSAGE_DELTA,
                delta("thinking", "Its rules live in transcript.ts, not in the page."),
            ),
            (
                MESSAGE_DELTA,
                delta("thinking", "So the answer is a reading of the shell."),
            ),
            (
                MESSAGE_DELTA,
                delta("text", "The shell is the session screen and the list."),
            ),
            (MESSAGE_DELTA, delta("text", " Reading it now.")),
            (
                TOOL_START,
                json!({"tool_id": tool, "name": "read_file", "arguments": "src/main.ts"})
                    .to_string(),
            ),
            (
                TOOL_END,
                json!({
                    "tool_id": tool,
                    "name": "read_file",
                    "output": "1  // The app shell: two screens that share one header and one stream.",
                })
                .to_string(),
            ),
            (
                MESSAGE_DELTA,
                delta("text", "The composer posts the prompt for real now."),
            ),
            (MESSAGE_DELTA, delta("text", " Nothing else in it moved.")),
            (
                MESSAGE_END,
                if usage {
                    json!({"message_id": message, "usage": {"in": 1200, "out": 340}}).to_string()
                } else {
                    json!({"message_id": message}).to_string()
                },
            ),
            (TURN_END, json!({}).to_string()),
        ]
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

    async fn start_turn(
        &self,
        session: &Session,
        prompt: &str,
        events: &EventWriter,
    ) -> Result<TurnEnd, BackendError> {
        // Recorded before the first frame, so a test can observe the call in flight as it can a
        // provisioning step.
        let outcome = self.note(Call::StartTurn, session, prompt);
        outcome?;
        // A turn starts unstopped: a request this session left here belongs to a turn that is over.
        // The cost is that a stop arriving between the prompt's 202 and this line is dropped, which
        // the ladder turns into a forced stop after the grace — slower than a clean abort, but never
        // wrong. Keeping it instead would abort the *next* turn of the session instantly, which is
        // wrong and instant.
        self.take_stop_request(&session.id);
        let turn = NEXT_TURN.fetch_add(1, Ordering::Relaxed);
        for (kind, payload) in Self::script(turn, !self.state.omits_usage) {
            tokio::time::sleep(self.state.step_delay).await;
            // The one place a turn can be cut short: between frames, because a frame already
            // emitted is a frame the screen has, and a real agent's abort lands between messages
            // for the same reason.
            if self.take_stop_request(&session.id) {
                return Ok(TurnEnd::Aborted);
            }
            let event = NewEvent {
                session_id: session.id.clone(),
                kind: kind.to_string(),
                payload,
                created_at: clock::unix_now(),
            };
            // A failed append means the writer has stopped, which in a served process means the
            // process is going down. The loss is logged and the turn carries on, exactly as the
            // provisioner's step reports do: the turn *ran*, so failing it here would write a
            // session that finished its work into `error` because the process was leaving.
            if let Err(error) = events.append(event).await {
                tracing::error!(
                    target: "holosmith::backend::stub",
                    session = %session.id,
                    %error,
                    "a turn event was not queued"
                );
            }
        }
        Ok(TurnEnd::Settled)
    }

    async fn steer(&self, session: &Session, text: &str) -> Result<(), BackendError> {
        self.note(Call::Steer, session, text)
    }

    async fn clear_queue(&self, session: &Session) -> Result<(), BackendError> {
        self.note(Call::ClearQueue, session, "")
    }

    async fn abort(&self, session: &Session) -> Result<(), BackendError> {
        self.note(Call::Abort, session, "")?;
        // The hung agent: told to abort, and the turn keeps going anyway.
        if !self.state.ignores_abort {
            self.request_stop(&session.id);
        }
        Ok(())
    }

    async fn stop(&self, session: &Session) -> Result<(), BackendError> {
        self.note(Call::Stop, session, "")?;
        // A forced stop kills the runtime, so the turn stops whether or not it honours an abort.
        self.request_stop(&session.id);
        Ok(())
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

    #[test]
    fn a_turns_ids_are_not_just_the_counter() {
        // Message and tool ids must stay unique for the life of a session's durable log, which
        // outlives this process: a restart that started over at `msg-1` would fold the next turn's
        // text into the previous turn's block. The process's own instant is what makes the two
        // ranges disjoint, so it must be part of each id — this test would fail on the first
        // version of the script, whose ids were `msg-<n>` and `tool-<n>`.
        let first = StubBackend::script(1, true);
        let second = StubBackend::script(2, true);
        let payload = |script: &[(&'static str, String)], kind: &str| {
            script
                .iter()
                .find(|(emitted, _)| *emitted == kind)
                .map(|(_, payload)| payload.clone())
                .expect("the script emits this kind")
        };
        let delta = |script: &[(&'static str, String)]| {
            serde_json::from_str::<serde_json::Value>(&payload(script, MESSAGE_DELTA))
                .expect("a delta payload is JSON")["message_id"]
                .as_str()
                .expect("a delta names a message")
                .to_string()
        };
        let message_one = delta(&first);
        let message_two = delta(&second);
        let prefix = format!("{}", minted_instant());
        assert_ne!(
            message_one, "msg-1",
            "the id is the counter alone, so a restart mints it again"
        );
        assert!(
            message_one.starts_with(&format!("msg-{prefix}-")),
            "the process instant is not part of the id: {message_one}"
        );
        assert_ne!(
            message_one, message_two,
            "two turns of one process share a name"
        );
        assert_ne!(prefix, "0", "the process instant was not read");
        let tool = payload(&first, TOOL_START);
        assert!(
            tool.contains(&format!("tool-{prefix}-1")),
            "the tool id is not minted the same way: {tool}"
        );
    }

    #[tokio::test]
    async fn every_operation_is_recorded_with_the_session_it_named() {
        let stub = immediate();
        let session = session();
        let (_scratch, events) = crate::events::scratch_writer();
        for step in Step::ALL {
            stub.provision(&session, step, None)
                .await
                .expect("a step passes");
            stub.undo(&session, step).await.expect("an undo passes");
        }
        stub.start_turn(&session, "fix the parser", &events)
            .await
            .expect("a prompt passes");
        stub.steer(&session, "and the lexer").await.expect("steer");
        stub.clear_queue(&session).await.expect("clear_queue");
        stub.abort(&session).await.expect("abort");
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
                Call::StartTurn,
                Call::Steer,
                Call::ClearQueue,
                Call::Abort,
                Call::Stop,
                Call::Resume,
                Call::Delete,
                Call::Snapshot,
            ]
        );
    }

    /// Run one turn in the background and answer its handle, so a test can interrupt it.
    fn running_turn(
        stub: StubBackend,
        session: &Session,
        events: &EventWriter,
    ) -> tokio::task::JoinHandle<Result<super::TurnEnd, BackendError>> {
        let stub = stub.clone();
        let session = session.clone();
        let events = events.clone();
        tokio::spawn(async move { stub.start_turn(&session, "a prompt", &events).await })
    }

    #[tokio::test]
    async fn an_abort_cuts_the_turn_short_but_a_stop_cuts_it_even_when_the_abort_is_ignored() {
        let session = session();
        let (_scratch, events) = crate::events::scratch_writer();

        // An abort the agent honours: the turn answers `Aborted` instead of running its script out.
        let stub = StubBackend::new(Duration::from_millis(20));
        let turn = running_turn(stub.clone(), &session, &events);
        tokio::time::sleep(Duration::from_millis(5)).await;
        stub.abort(&session).await.expect("abort");
        assert_eq!(
            turn.await
                .expect("the turn task finished")
                .expect("no failure"),
            super::TurnEnd::Aborted
        );

        // The hung agent: the abort is recorded and answered, and the turn runs to the end anyway,
        // which is the state the second rung exists for.
        let stub = StubBackend::new(Duration::from_millis(1)).ignoring_abort();
        let turn = running_turn(stub.clone(), &session, &events);
        tokio::time::sleep(Duration::from_millis(2)).await;
        stub.abort(&session).await.expect("abort");
        assert_eq!(
            turn.await
                .expect("the turn task finished")
                .expect("no failure"),
            super::TurnEnd::Settled,
            "an ignored abort must not stop the script"
        );

        // A stop kills the runtime, so even the hung agent's turn ends — and its flag does not
        // survive into the next turn of the same session.
        let stub = StubBackend::new(Duration::from_millis(20)).ignoring_abort();
        let turn = running_turn(stub.clone(), &session, &events);
        tokio::time::sleep(Duration::from_millis(5)).await;
        stub.stop(&session).await.expect("stop");
        assert_eq!(
            turn.await
                .expect("the turn task finished")
                .expect("no failure"),
            super::TurnEnd::Aborted
        );
        assert!(
            !stub.take_stop_request(&session.id),
            "the turn consumed the stop flag"
        );
    }

    #[tokio::test]
    async fn the_prompt_and_the_steer_keep_their_text() {
        let stub = immediate();
        let session = session();
        let (_scratch, events) = crate::events::scratch_writer();
        stub.start_turn(&session, "fix the parser", &events)
            .await
            .expect("a prompt");
        stub.steer(&session, "and the lexer")
            .await
            .expect("a steer");
        let recorded = stub.recorded();
        assert_eq!(recorded[0].text, "fix the parser");
        assert_eq!(recorded[1].text, "and the lexer");
        assert_eq!(recorded.len(), 2, "a lifecycle call invented a call");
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
