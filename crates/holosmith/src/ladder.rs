//! The abort ladder: the one routine that ends a turn that will not end itself (ADR-0020).
//!
//! `POST /api/sessions/{id}/abort` answers 202 and this is what happens next, off the request's
//! task, so the answer never waits for a grace period (spec item 16). Two rungs, in the spec's
//! order:
//!
//! 1. [`SessionBackend::clear_queue`], then [`SessionBackend::abort`]: the agent is asked to stop,
//!    which is the cheap path and works whenever the agent is still listening.
//! 2. If the row is still `running` when `abort_grace` is spent, the container is killed: the row
//!    becomes `stopped` with the ladder's reason (`forced_abort` here), the backend is stopped, and
//!    the session is resumed at once, because a killed container is not a session the operator asked
//!    to keep stopped.
//!
//! **The grace covers rung 1 as well as the wait.** It runs from the abort, not from whenever the two
//! calls answer: an RPC that never returns is exactly the hang this routine exists for, so each call
//! is bounded by what is left of the grace rather than awaited forever.
//!
//! Four rules it keeps:
//!
//! - **It is shared, and its reason is a parameter.** the token budget, the session disk cap and
//!   the delete climb the same ladder and pass their own reason, so the two-rung shape lives once
//!   ([`Ladder::climb`]'s `reason`). [`Ladder::end_turn`] is that shape without the way back, which is
//!   what a delete needs: it ends the turn and then removes the session, so resuming it would
//!   provision a container only to delete it.
//! - **The row moves before the container does, in that direction only.** Rung 2 applies
//!   `running -> stopped` *first*, then stops the backend: the other order leaves a row that says
//!   `idle` over a dead container, which is the one lie a client cannot detect (ADR-0016).
//! - **Rung 1 succeeding is the turn runner's ending, not this routine's.** A normal abort is the
//!   turn answering [`crate::backend::TurnEnd::Aborted`], which the runner writes as
//!   `running -> idle` with reason `abort_completed`. This routine only *waits* for it, and its
//!   own second rung is what makes the wait finite.
//! - **It is not a state machine.** Every state change goes through
//!   [`Transitioner::apply`](crate::sessions::state::Transitioner::apply); a refused application
//!   means the other owner ended the turn first, which is a race by construction and not a bug.
//! - **It ends the turn it was asked about, and no other.** The row cannot name a turn, so a climb
//!   carries the generation the row held when it was asked ([`Ladder::spawn`]'s `turn`): rung 1's
//!   abort reaches whatever turn the session is running, rung 2's write is that turn's alone, and a
//!   row holding a later generation is another turn's — this climb has nothing left to do and says
//!   so with [`Ending::Superseded`] (ADR-0020).
//!
//! The resume after rung 2 goes through the provisioner — `stopped -> starting` by `resume`, then
//! the four steps back to `idle` — which is the flow the `POST /resume` reuses. It does not
//! call [`SessionBackend::resume`]: whether a resumed session runs every provisioning step or only
//! the container's is a later question, and answering it here would be a guess.

use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::backend::{BackendError, Backends, SessionBackend};
use crate::db::Database;
use crate::events::EventWriter;
use crate::provisioner::Provisioner;
use crate::sessions::RepoError;
use crate::sessions::Session;
use crate::sessions::Status;
use crate::sessions::TurnGeneration;
use crate::sessions::state::{StateError, Transitioner, Trigger};
use crate::stop::Stopper;

/// The reason rung 2 records when an abort had to kill the container (spec item 16).
pub const FORCED_ABORT: &str = "forced_abort";

/// How often the ladder looks at the row while it waits for rung 1.
///
/// A row read is one indexed statement through the mutex ADR-0012 introduced; 25 ms is the writer's
/// own commit tick (ADR-0013), so anything faster would ask for a state the event log cannot have
/// reported yet.
const POLL: Duration = Duration::from_millis(25);

/// One backend call, awaited no later than `deadline`.
///
/// A failure and a spent grace answer the same way — a reason a log line can print — because the
/// ladder treats both as "rung 1 did not work": the difference between an RPC that refused and one
/// that never answered is the agent's, and both are the hung agent rung 2 exists for.
async fn bounded(
    deadline: Instant,
    call: impl Future<Output = Result<(), BackendError>>,
) -> Result<(), String> {
    match tokio::time::timeout_at(deadline, call).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("did not answer before abort_grace".to_string()),
    }
}

/// How a running turn ended, as the ladder saw it.
///
/// What the caller does next is the only difference between the first two: [`Self::Asked`] is rung 1
/// working, so the session is whatever the turn runner left it (`idle`); [`Self::Forced`] is rung 2,
/// so the row is `stopped` with the caller's reason and the backend has been told to stop. The third
/// is neither: the climb was for a turn the row had already left, and it did nothing at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// The agent stopped: the turn runner wrote `running -> idle` (or the row had already moved).
    Asked,
    /// The grace was spent: the row was moved to `stopped` and the backend was stopped.
    Forced,
    /// The row is another turn's: the turn this climb was asked about was already over, so nothing was
    /// asked of the agent, nothing was stopped and nothing was resumed.
    Superseded,
}

impl Ending {
    /// The word a log line prints for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asked => "asked",
            Self::Forced => "forced",
            Self::Superseded => "superseded",
        }
    }
}

impl fmt::Display for Ending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whose row the ladder is looking at.
///
/// The ladder's whole question, answered in one read: the row is this turn's or it is not, and if it
/// is, whether the turn is still running. `Mine` is the only answer that lets the climb ask the agent
/// anything at all (ADR-0020).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose {
    /// This turn's, and still `running`.
    Mine,
    /// This turn's, and no longer `running`: the turn ended without the ladder's help.
    Ended,
    /// Another turn's: the turn this climb is for ended and a prompt has taken the row since.
    Another,
    /// No row at all: there is nothing left to ask, stop or bring back.
    Nothing,
}

/// The abort ladder: two rungs, the row's state as its clock, and one reason per caller.
///
/// `Clone` for the same reason [`Provisioner`](crate::provisioner::Provisioner) and
/// [`crate::turn::Turn`] are: the abort handler builds one per accepted request and hands it to a
/// task.
#[derive(Debug, Clone)]
pub struct Ladder {
    backend: Backends,
    database: Arc<Mutex<Database>>,
    events: EventWriter,
    grace: Duration,
}

impl Ladder {
    pub fn new(
        backend: Backends,
        database: Arc<Mutex<Database>>,
        events: EventWriter,
        grace: Duration,
    ) -> Self {
        Self {
            backend,
            database,
            events,
            grace,
        }
    }

    /// Hand `session` and the turn it is running to a background task and return immediately.
    ///
    /// `reason` is what a forced stop records; the abort's caller passes [`FORCED_ABORT`]. `turn` is the
    /// row's generation as the caller read it, and it is the whole of "which turn this climb is for".
    ///
    /// **The ending is logged here**, because the caller never sees it: the 202 has already gone out, and
    /// "my abort was superseded" is exactly the line an operator needs when a turn they ended is not the
    /// turn that stopped.
    pub fn spawn(
        self,
        session: Session,
        turn: TurnGeneration,
        reason: &'static str,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let ending = self.climb(&session, turn, reason).await;
            tracing::info!(
                target: "holosmith::ladder",
                session = %session.id,
                turn,
                reason,
                ending = %ending,
                "the abort ladder finished"
            );
        })
    }

    /// Climb the ladder for `session`, which the caller has already checked is `running` **for `turn`**.
    ///
    /// Public so a test can await it instead of racing a spawned task; `spawn` is what production
    /// calls. A forced stop is brought straight back: a killed container is not a session the
    /// operator asked to keep stopped.
    pub async fn climb(
        &self,
        session: &Session,
        turn: TurnGeneration,
        reason: &'static str,
    ) -> Ending {
        let ending = self.end_turn(session, turn, reason).await;
        if ending == Ending::Forced {
            self.resume(session).await;
        }
        ending
    }

    /// End the turn `turn` names and answer how, **without** bringing the session back.
    ///
    /// This is [`Self::climb`] minus the resume, and it exists for the delete flow: a
    /// session about to be removed wants its turn over — the snapshot must not race the agent — and
    /// it emphatically does not want a fresh container provisioned on the way out.
    ///
    /// The caller has already checked that the session is `running` for `turn`. The clock starts here, so
    /// the whole of it is bounded by `abort_grace` however a wedged backend behaves.
    pub async fn end_turn(
        &self,
        session: &Session,
        turn: TurnGeneration,
        reason: &'static str,
    ) -> Ending {
        let deadline = Instant::now() + self.grace;
        // The row first, before a single call to the agent. `clear_queue` and `abort` do not name a turn
        // — they reach whatever the session is running *now* — so a climb that is already for a dead
        // turn must not ask at all. That is the operator's abort pressed for a turn that ended before
        // the ladder started (ADR-0020).
        match self.whose(session, turn) {
            Ok(Whose::Another) => return Ending::Superseded,
            Ok(Whose::Ended | Whose::Nothing) => return Ending::Asked,
            Ok(Whose::Mine) => {}
            // An unreadable row is not a reason to skip rung 1: the ladder cannot learn whose row it is
            // from a failed read, and rung 2 — the write that must not be somebody else's — is guarded
            // whatever this answered.
            Err(error) => tracing::warn!(
                target: "holosmith::ladder",
                session = %session.id,
                %error,
                "the ladder could not read the session before rung 1"
            ),
        }
        if !self.rung_one(session, turn, deadline).await {
            return Ending::Superseded;
        }
        match self.the_turn_ended(session, turn, deadline).await {
            Whose::Another => Ending::Superseded,
            Whose::Ended | Whose::Nothing => Ending::Asked,
            Whose::Mine => self.rung_two(session, turn, reason).await,
        }
    }

    /// Rung 1: drop what the agent has queued, then ask it to stop. `false` when the row turned out to
    /// belong to another turn before the agent was asked.
    ///
    /// Both failures are logged and neither ends the ladder: rung 2 exists precisely because the
    /// agent may not answer. A backend that cannot do either is a backend whose turn cannot stop,
    /// which is what the grace period and the forced rung are for. Each call is bounded by what is
    /// left of the grace, so an RPC that never returns is a spent grace rather than a hung ladder.
    ///
    /// **The row is read again between the two calls**, because `clear_queue` may spend the whole grace
    /// and the turn may end and be replaced while it does: the abort itself carries no turn, so the only
    /// thing that can keep it off the next turn is asking whose row it is first (ADR-0020).
    async fn rung_one(&self, session: &Session, turn: TurnGeneration, deadline: Instant) -> bool {
        if let Err(error) = bounded(deadline, self.backend.clear_queue(session)).await {
            tracing::warn!(
                target: "holosmith::ladder",
                session = %session.id,
                %error,
                "the agent's queue was not cleared"
            );
        }
        match self.whose(session, turn) {
            Ok(Whose::Another) => {
                tracing::info!(
                    target: "holosmith::ladder",
                    session = %session.id,
                    turn,
                    "the row moved to another turn before the agent was asked to abort"
                );
                return false;
            }
            // Its own turn, or a read the ladder cannot answer from: the abort is still the turn's.
            Ok(_) => {}
            Err(error) => tracing::warn!(
                target: "holosmith::ladder",
                session = %session.id,
                %error,
                "the ladder could not read the session between the two calls"
            ),
        }
        if let Err(error) = bounded(deadline, self.backend.abort(session)).await {
            tracing::warn!(
                target: "holosmith::ladder",
                session = %session.id,
                %error,
                "the agent was not asked to abort"
            );
        }
        true
    }

    /// Wait until `deadline` for the turn to end, and say whether it did.
    ///
    /// The row is the question, not a flag: the turn runner writes `running -> idle` when the agent
    /// stops, so "the row is no longer `running`" is exactly "rung 1 worked". A row that is gone is
    /// also an ending — there is nothing left to force.
    ///
    /// **Whose row it is, is the other half of the question.** A row holding a later generation is another
    /// turn's, so the turn this climb was asked about is over by definition and the rest of the grace is
    /// nobody's to spend: the answer is [`Whose::Another`], not "keep waiting" (ADR-0020). `Whose::Mine`
    /// here means the grace was spent and the turn is still running.
    async fn the_turn_ended(
        &self,
        session: &Session,
        turn: TurnGeneration,
        deadline: Instant,
    ) -> Whose {
        loop {
            match self.whose(session, turn) {
                // Still running: keep waiting until the grace is spent.
                Ok(Whose::Mine) => {}
                Ok(answered) => return answered,
                Err(error) => tracing::warn!(
                    target: "holosmith::ladder",
                    session = %session.id,
                    %error,
                    "the ladder could not read the session"
                ),
            }
            if Instant::now() >= deadline {
                return Whose::Mine;
            }
            tokio::time::sleep(POLL).await;
        }
    }

    /// Rung 2: kill the container, record why, and answer how the climb ended.
    ///
    /// The order is the decision (ADR-0020): the row becomes `stopped` before the backend is
    /// stopped, so no client ever sees `idle` over a dead container. The write is **this turn's alone**
    /// ([`Transitioner::apply_for_turn`]): the table says that `running -> stopped` exists, and the
    /// generation says whose `running` it is, so a rung that arrives after another turn has taken the row
    /// is refused rather than stopping a turn nobody aborted. That is [`Ending::Superseded`], and nothing is
    /// killed. Every other refusal means the turn ended between the last poll and here — rung 1 finishing
    /// late — so the session is left exactly as the runner left it and [`Ending::Asked`] says so.
    async fn rung_two(
        &self,
        session: &Session,
        turn: TurnGeneration,
        reason: &'static str,
    ) -> Ending {
        match self
            .transitioner()
            .apply_for_turn(&session.id, Trigger::AbortLadder, Some(reason), turn)
            .await
        {
            Ok(_) => {}
            // The state changed and only the report of it was lost, which means the process is on
            // its way down. The row is already `stopped`, so the container must still be killed.
            Err(StateError::Unreported(_)) => {}
            Err(error @ StateError::Superseded { .. }) => {
                tracing::info!(
                    target: "holosmith::ladder",
                    session = %session.id,
                    turn,
                    %error,
                    "the forced rung found another turn's row and left it alone"
                );
                return Ending::Superseded;
            }
            Err(StateError::Illegal { .. } | StateError::UnknownSession(_)) => {
                tracing::debug!(
                    target: "holosmith::ladder",
                    session = %session.id,
                    "the turn ended before the forced rung was needed"
                );
                return Ending::Asked;
            }
            Err(error) => {
                // The row could not be moved, so nothing may be killed: a container stopped behind
                // a row that still says `running` is the state the ladder exists to prevent.
                tracing::error!(
                    target: "holosmith::ladder",
                    session = %session.id,
                    %error,
                    "the forced rung could not stop the session"
                );
                return Ending::Asked;
            }
        }
        // Through the stopper, not the backend: spec item 6's flag is written before the call, so the
        // exit this stop produces is classified as ours rather than as a crash.
        if let Err(error) = self.stopper().stop(session).await {
            // Best effort, like the provisioner's undo: the row already says `stopped`, and the
            // operator can delete a session whose container outlived it.
            tracing::warn!(
                target: "holosmith::ladder",
                session = %session.id,
                %error,
                "the backend did not stop"
            );
        }
        Ending::Forced
    }

    /// Bring a session the ladder stopped back to `idle`, through the provisioner.
    ///
    /// `stopped -> starting` is the table's `resume` row and the four steps are the provisioner's,
    /// which is the same path the endpoint will take. A failure here leaves the row `stopped`
    /// with its reason, which is a state an operator can see and act on.
    async fn resume(&self, session: &Session) {
        match self
            .transitioner()
            .apply(&session.id, Trigger::Resume, None)
            .await
        {
            Ok(_) => {}
            // As above: the row is `starting` already, so it still needs a provisioner.
            Err(StateError::Unreported(_)) => {}
            Err(error) => {
                tracing::error!(
                    target: "holosmith::ladder",
                    session = %session.id,
                    %error,
                    "the forced rung could not resume the session"
                );
                return;
            }
        }
        match self.row(&session.id) {
            Ok(Some(resumed)) => {
                self.provisioner().spawn(resumed);
            }
            Ok(None) => tracing::warn!(
                target: "holosmith::ladder",
                session = %session.id,
                "the session vanished between the resume and its provisioning"
            ),
            Err(error) => tracing::error!(
                target: "holosmith::ladder",
                session = %session.id,
                %error,
                "the resumed session could not be read back"
            ),
        }
    }

    /// The row's answer about `turn`: whose it is, and whether that turn is still running.
    ///
    /// One read, one critical section: the state and the generation are one question, and two statements
    /// would let a prompt land between them (ADR-0020).
    fn whose(&self, session: &Session, turn: TurnGeneration) -> Result<Whose, RepoError> {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(current) = database.sessions().turn(&session.id)? else {
            return Ok(Whose::Nothing);
        };
        Ok(if current.turn != turn {
            Whose::Another
        } else if current.session.status == Status::Running {
            Whose::Mine
        } else {
            Whose::Ended
        })
    }

    /// The row itself: the provisioner is handed the row as it stands after the resume.
    fn row(&self, session_id: &str) -> Result<Option<Session>, RepoError> {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        database.sessions().get(session_id)
    }

    /// A provisioner wired to this ladder's handles, for the resume step.
    fn provisioner(&self) -> Provisioner {
        Provisioner::new(
            self.backend.clone(),
            Arc::clone(&self.database),
            self.events.clone(),
        )
    }

    /// The one stop routine, wired to this ladder's two handles.
    ///
    /// The forced rung stops the container the same way the sweeper and the eviction do, so the
    /// expected-stop flag is written in one place for all three.
    fn stopper(&self) -> Stopper {
        Stopper::new(self.backend.clone(), Arc::clone(&self.database))
    }

    /// The one state function, wired to this ladder's two handles.
    fn transitioner(&self) -> Transitioner {
        Transitioner::new(Arc::clone(&self.database), self.events.clone())
    }
}
