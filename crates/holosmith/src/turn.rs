//! The turn runner: the background work one prompt becomes.
//!
//! `POST /api/sessions/{id}/prompt` moves the row to `running` and answers 202; this is what
//! happens next, off the request's task, so the answer never waits for a turn (spec item 8). It
//! touches `last_active_at`, asks the backend to run the turn — the backend emits the turn's frames,
//! the server decides every state (D6) — and then ends the turn: `agent_settled` takes the session
//! back to `idle` on a normal finish, and `unexpected_exit` takes it to `error` with the backend's
//! reason on a failed one (spec item 6: "any other exit means error").
//!
//! Three rules it keeps, the same three the provisioner keeps:
//!
//! - **The prompt's own transition is the handler's**, not this task's: the row has to say `running`
//!   before the 202 is written, so the handler applies `prompt`, refetches the row and answers it, and
//!   only then spawns this. A runner that applied `prompt` itself would either move the row a second
//!   time (impossible: the table has no `running + prompt` row) or race the answer it is behind.
//! - **No lock is held across an `.await`.** A touch and every state change are their own
//!   synchronous statements through `Arc<Mutex<Database>>` (ADR-0012/ADR-0013), so the guard cannot
//!   outlive a statement and the event writer's commit never waits on this task.
//! - **This is not a state machine.** This module owns the table and the one function that writes a
//!   state; the runner asks it for `agent_settled` or `unexpected_exit` and writes nothing itself.
//! - **It ends the turn it was handed, and no other.** The runner is spawned by a prompt and can outlive
//!   the turn that prompt took — a backend's answer to a stop arrives when the container dies, not when
//!   the stop is asked — so all three endings name the generation the prompt gave this task, and a row
//!   another turn holds is refused rather than moved. The WIP snapshot is guarded the same way, because
//!   a snapshot of a worktree another turn is writing is the harm (ADR-0020).
//!
//! Abort and steer belong to a later change: the script is cut short by the backend's own
//! `abort`/`stop`, and the ladder that asks for it is [`crate::ladder`].
//!
//! **The runner carries no policy of its own any more.** It had two, and each lost its trigger: the turn timeout
//! put a deadline on a turn a pty no longer reports, and the token budget polled a tally that every
//! `message.end`'s `usage` added to (ADR-0026, ADR-0027). With no records there is no usage frame to count, so
//! the tally stops moving and a ceiling over it could never fire — and what bounds a session that prints nothing
//! is the idle stop's terminal-quiet rule, which reads the recorded output rather than a clock per turn
//! (ADR-0141, ADR-0146). Each word those two policies recorded — `turn_timeout`, `budget_exceeded` — survives as
//! a free-form `status_reason` a climb may carry, and nothing in this module records one.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::task::JoinHandle;

use crate::backend::{BackendError, Backends, SessionBackend, TurnEnd};
use crate::db::Database;
use crate::events::EventWriter;
use crate::sessions::Session;
use crate::sessions::TurnGeneration;
use crate::sessions::activity;
use crate::sessions::state::{Transitioner, Trigger};

/// The reason a turn that ended because of an abort records on `running -> idle`.
///
/// The event's payload has no trigger field (ADR-0016), so the reason is the only place a client
/// can read *how* a turn ended: `abort_completed` here, [`crate::ladder::FORCED_ABORT`] when the
/// ladder had to kill the container. Spelling the trigger's own word keeps one vocabulary.
pub const ABORT_COMPLETED: &str = "abort_completed";

/// The turn runner's handles: where a turn runs, where the row is, and where its frames go.
///
/// `Clone` for the same reason [`crate::provisioner::Provisioner`] is: the prompt handler builds one
/// per accepted prompt and hands it to a task, and the fields are a backend value, two `Arc`s and a
/// sender, so cloning copies no state.
#[derive(Debug, Clone)]
pub struct Turn {
    backend: Backends,
    database: Arc<Mutex<Database>>,
    events: EventWriter,
}

impl Turn {
    pub fn new(backend: Backends, database: Arc<Mutex<Database>>, events: EventWriter) -> Self {
        Self {
            backend,
            database,
            events,
        }
    }

    /// Hand `session`, `prompt` and the turn the prompt took to a background task and return
    /// immediately.
    ///
    /// The task owns everything it needs, so the caller drops its references the moment the answer
    /// is built: no response ever waits for a turn.
    pub fn spawn(self, session: Session, prompt: String, turn: TurnGeneration) -> JoinHandle<()> {
        tokio::spawn(async move { self.run(session, prompt, turn).await })
    }

    /// Run one turn for `session`, which the caller has already moved to `running`.
    ///
    /// Public so a test can await it instead of racing a spawned task; `spawn` is what production
    /// calls.
    ///
    /// `turn` is the row's generation as the prompt left it — the identity this runner hands the ladder
    /// it spawns, so a climb started for this turn is refused once the row is another turn's (ADR-0020).
    /// Its own ending names it for the same reason: a runner that outlived its turn must not end the one
    /// that holds the row now.
    ///
    /// **There is no clock in here.** The runner's one timer used to poll the row's spend against a ceiling, and
    /// the tally it compared stopped moving with the usage frame that fed it (ADR-0146); the deadline before that
    /// went with the turn (ADR-0141). So the turn is awaited and nothing else is selected with it.
    pub async fn run(self, session: Session, prompt: String, turn: TurnGeneration) {
        self.touch(&session.id);
        let ended = self
            .backend
            .start_turn(&session, &prompt, &self.events)
            .await;
        self.finished(&session, turn, ended).await;
    }

    /// How the turn ended, and what the row and the log record about it.
    ///
    /// `turn` is the row's generation as the prompt left it, and it is what every ending names: the runner
    /// can outlive its turn, so an ending is applied **only while the row is still this turn's** — a row a
    /// later prompt holds is refused rather than moved (ADR-0020).
    ///
    /// Every reason a row records here is the ending's own: an abort's [`ABORT_COMPLETED`], the backend's sentence
    /// on an error, and nothing at all on a settle.
    async fn finished(
        &self,
        session: &Session,
        turn: TurnGeneration,
        ended: Result<TurnEnd, BackendError>,
    ) {
        match ended {
            Ok(TurnEnd::Settled) => {
                // Every `agent_settled` leaves a WIP ref before the row moves (spec item 9), and only while
                // the row is still this turn's: a snapshot of a worktree another turn is writing is the harm
                // the guard exists for. A snapshot failure is logged and does not change the turn's ending:
                // the turn did finish, and making a failed git command turn a completed turn into an `error`
                // row would lose the transcript it just produced. the delete is where a snapshot failure is a
                // refusal.
                if self.mine(&session.id, turn) {
                    self.snapshot(session).await;
                }
                self.transition(session, turn, Trigger::AgentSettled, None)
                    .await;
                self.touch(&session.id);
            }
            Ok(TurnEnd::Aborted) => {
                // The ladder's second rung exists for a turn that would not stop, so the row is often no
                // longer `running` — and no longer this turn's — by the time this answer arrives: the refusal
                // is the ordinary outcome of two owners ending one turn, and `apply_for_turn_logged` logs it
                // at `debug` for that reason (ADR-0020).
                //
                // The reason is the trigger's own word.
                self.transition(
                    session,
                    turn,
                    Trigger::AbortCompleted,
                    Some(ABORT_COMPLETED),
                )
                .await;
                self.touch(&session.id);
            }
            Err(error) => {
                // The error's own text is the reason the row and the event carry: it is written for
                // the operator (a backend's refusal names the operation it could not do).
                let reason = error.to_string();
                tracing::warn!(
                    target: "holosmith::turn",
                    session = %session.id,
                    %error,
                    "a turn ended with an error"
                );
                self.transition(session, turn, Trigger::UnexpectedExit, Some(&reason))
                    .await;
            }
        }
    }

    /// Take the session's WIP snapshot, reporting a failure without changing the turn's ending.
    async fn snapshot(&self, session: &Session) {
        if let Err(error) = self.backend.snapshot(session).await {
            tracing::error!(
                target: "holosmith::turn",
                session = %session.id,
                %error,
                "the turn settled but its WIP snapshot failed; the worktree still holds the work"
            );
        }
    }

    /// Whether the row is still this turn's, asked before the WIP snapshot, because a worktree another
    /// turn is writing must not be snapshotted at all.
    ///
    /// **The generation is the whole question, and the state is not part of it.** Only a `prompt` moves the
    /// generation, and the table admits one only from `idle`, so a row still holding `turn` is a row no later
    /// turn has taken — whatever state it is in by the time this asks. The ladder asks a second question
    /// beside it ([`crate::ladder`]'s `Whose::Mine` is "this turn's, **and still `running`**"), but that one
    /// answers "should I keep waiting for this turn to end", which is a climb's question; the harm here is a
    /// worktree another turn is writing, and the generation alone answers it. A row leaves `running` without
    /// the generation moving — [`crate::exit`] writes `pi_exit` and `unexpected_exit` from `running`, between
    /// the agent's last frame and this ending — and that turn's work is exactly what the ref is for: it is
    /// what `Retained.wip` and the recovery command name ([`crate::worktree`]), and `stopped`/`error` is the
    /// state an operator goes looking for it in. Asking the status too would drop the ref for the runner's
    /// own turn.
    ///
    /// **A read narrows that window; the ending closes it.** The snapshot runs before the ending (spec item
    /// 9's order), so the two cannot be one critical section: what keeps the *row* right is
    /// [`Transitioner::apply_for_turn`](crate::sessions::state::Transitioner::apply_for_turn), which reads
    /// the generation, compares it and writes as one compare-and-swap. This is the guard that keeps the git
    /// command off another turn's worktree, and the residue a lost race can leave is a ref of a worktree that
    /// stopped being this turn's in the moment between the two.
    ///
    /// A row that cannot be read is no evidence that it is ours, so the snapshot is skipped: a ref nobody
    /// wrote leaves the work in the worktree, and a ref over another turn's worktree is the harm.
    fn mine(&self, session_id: &str, turn: TurnGeneration) -> bool {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        match database.sessions().turn(session_id) {
            Ok(Some(current)) => current.turn == turn,
            Ok(None) => false,
            Err(error) => {
                tracing::warn!(
                    target: "holosmith::turn",
                    session = %session_id,
                    %error,
                    "the turn's row could not be read, so the WIP snapshot is skipped"
                );
                false
            }
        }
    }

    /// Record that the session was active: `last_active_at` moves at the prompt and at the settle,
    /// which is what the LRU order and the idle stop read.
    ///
    /// The rule that a failed touch is logged rather than fatal lives in
    /// [`crate::sessions::activity`], because the steer handler moves the same column for the same
    /// reason.
    fn touch(&self, session_id: &str) {
        activity::touch(&self.database, session_id);
    }

    /// One state change, applied only while the row is still this turn's: a refused ending is logged
    /// rather than fatal, and a row a later turn holds is refused as `Superseded` and logged at `debug`,
    /// because the row is the turn's outcome and two owners can race for it (ADR-0020).
    async fn transition(
        &self,
        session: &Session,
        turn: TurnGeneration,
        trigger: Trigger,
        reason: Option<&str>,
    ) {
        // The reporting is the state module's, so this runner and the provisioner cannot drift
        // apart in how they log a refusal.
        self.transitioner()
            .apply_for_turn_logged(&session.id, trigger, reason, turn)
            .await;
    }

    /// The one state function, wired to this runner's two handles.
    fn transitioner(&self) -> Transitioner {
        Transitioner::new(Arc::clone(&self.database), self.events.clone())
    }
}
