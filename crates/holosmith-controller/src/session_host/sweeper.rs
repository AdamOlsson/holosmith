//! The idle stop's background half: a session nobody is using stops costing money (ADR-0025).
//!
//! Spec item 13's second row is a policy, not an endpoint — `idle_stop_min` (default 30) — so
//! nothing a client does makes it happen. This module is the thing that happens: on a fixed tick it
//! reads every session that has been `idle` for longer than the key allows, asks whether its terminal has
//! been quiet for as long, and for each one that has applies the table's `idle + idle_stop -> stopped` row
//! and hands the backend's `stop` to a task of its own.
//!
//! Five rules it keeps:
//!
//! - **Only `idle` is a candidate, and that is the query.** `starting` and `running` are live and
//!   working; `error` and `deleting` are somebody else's to end (the delete flow's). The repository's
//!   `idle_before` carries the predicate, so there is no second place for the rule to be forgotten.
//! - **Quiet is the terminal's, not the agent's.** Nothing in this build can ask whether the agent is busy
//!   (ADR-0135 D5), and the recorded output answers the question that is left: the session's terminal has
//!   produced no chunk since the bound ([`quiet`], ADR-0141). `last_active_at` alone is not enough — a
//!   session whose row was touched an hour ago can be printing right now — and the recording is where the
//!   terminal's bytes are kept, so it is where the newest one is read from. `last_active_at` is deliberately
//!   *not* moved on every chunk: that would put a `sessions` write in the recording writer's hot path and
//!   change what the column means to the list's order and the cap's eviction.
//! - **A session with an attached terminal pane is never swept.** The cheapest way to be wrong about quiet
//!   is to end a session somebody is reading, and an operator watching is the only fact that distinguishes a
//!   thinking agent's silence from an abandoned one. It is [`StreamRegistry`]'s **pane** count and not the
//!   event-stream count: a client following a session's frames is not somebody reading its terminal, and
//!   exempting that would quietly disable the policy. An empty terminal with a pane attached is quiet by
//!   this rule and safe by the other one.
//! - **The row moves first, the container second, and the container's stop is best effort.** ADR-0020's
//!   order and ADR-0024's shape: the row is what frees the cap slot (item 13's own words), so the sweep
//!   does not wait for container work, and a stop that fails is a log line rather than a retry — the
//!   operator can delete a session whose container outlived it.
//! - **It is not a state machine.** Every state change goes through
//!   [`Transitioner::apply`](crate::state::sessions::state::Transitioner::apply). A refused application means
//!   the session left `idle` between the read and the move — an ordinary race with a delete, or, on the stub
//!   backend, with a prompt — which is an `info` line and not a bug.
//!
//! It is one policy among siblings, not the only stop: the cap evicts, the drain stops the idle sessions an
//! operator asked it to, the expiry deletes, the disk cap stops a session that outgrew it and the abort
//! ladder ends a turn that will not end itself; all of them use the table, and only the reason word differs
//! ([`IDLE_STOP`] here, [`crate::drain::SERVER_RESTART`] there).
//!
//! The tick is a constant rather than a config key, for the reason the stub's pacing is a constructor
//! argument (ADR-0015): the spec's config list is exhaustive, and how often a running process looks at a
//! column is not a machine setting. It bounds how late a stop can be, not when one happens.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::task::JoinHandle;

use crate::clock;
use crate::session_host::stop::Stopper;
use crate::state::db::Database;
use crate::state::events::{EventWriter, StreamRegistry};
use crate::state::recording::Recording;
use crate::state::sessions::Session;
use crate::state::sessions::state::{StateError, Transitioner, Trigger};

/// The reason an idle session's stop records (spec item 13).
///
/// The fourth reason word — `forced_abort`, `deleted` and `evicted` are the others — and the one a
/// client reads to tell "it stopped because I left it" from "it stopped to make room" and "I stopped it".
pub const IDLE_STOP: &str = "idle_stop";

/// Whether a session whose newest chunk is `last_recorded_at` is quiet as of `cutoff`.
///
/// **The rule is the whole decision, so it is a function.** A session with nothing recorded is quiet — a
/// terminal that has produced no output has nothing to say about a program working in it — and a chunk at or
/// after the cutoff is not: it is output, and output is the only evidence of work this build can read
/// (ADR-0141). A chunk *before* the cutoff saves nothing, which is the half a test can only pin here: the
/// producer stamps a chunk's instant when it records it, so a test has no way to write an old one.
fn quiet(last_recorded_at: Option<i64>, cutoff: i64) -> bool {
    match last_recorded_at {
        Some(recorded) => recorded < cutoff,
        None => true,
    }
}

/// How often the sweep looks, which bounds how late a stop can be by this much.
///
/// Five seconds: the policy is measured in minutes, so anything coarser would make `idle_stop_min = 1`
/// mean "somewhere between one and two minutes", and anything finer would be a wakeup the writer task
/// already makes sixty times a tick for no gain.
pub const TICK: Duration = Duration::from_secs(5);

/// The idle stop's handles and its two questions about time.
///
/// `Clone` for the same reason [`crate::session_host::provisioner::Provisioner`] is: `serve` builds one at startup and
/// hands it to a task, and the fields are a [`Stopper`] (itself a backend and an `Arc`), two `Arc`s, a
/// sender, a registry and the recording handle. The stop goes through the stopper rather than straight to
/// the backend because spec item 6 makes "we asked for this stop" a fact the row records before the
/// container is asked; the registry and the recording are the two things quiet is read from.
#[derive(Debug, Clone)]
pub struct Sweeper {
    stopper: Stopper,
    database: Arc<Mutex<Database>>,
    events: EventWriter,
    /// How long a session's terminal may be silent before its `idle` row is a candidate: `idle_stop_min`.
    idle_after: Duration,
    /// Who has a terminal pane attached. A session with one is never swept.
    panes: StreamRegistry,
    /// The recorded terminal output: where the newest chunk's instant is read from.
    recording: Recording,
}

impl Sweeper {
    pub fn new(
        stopper: Stopper,
        database: Arc<Mutex<Database>>,
        events: EventWriter,
        idle_after: Duration,
        panes: StreamRegistry,
        recording: Recording,
    ) -> Self {
        Self {
            stopper,
            database,
            events,
            idle_after,
            panes,
            recording,
        }
    }

    /// Hand the tick loop to a background task and return its handle.
    ///
    /// The handle is what stops it: `serve` aborts it once the listener's drain is over, so the sweeper
    /// never outlives the process's own serving and no shutdown waits for a tick to come round.
    pub fn spawn(self) -> JoinHandle<()> {
        tokio::spawn(async move { self.run().await })
    }

    /// Sweep, then sleep, until the task is aborted.
    ///
    /// The first sweep is immediate: a process that restarted with quiet sessions should apply the
    /// policy now rather than a tick from now, and the tick after it is what paces the rest.
    pub async fn run(&self) {
        loop {
            self.sweep().await;
            tokio::time::sleep(TICK).await;
        }
    }

    /// One pass: stop every `idle` session whose terminal has been quiet for longer than `idle_after`.
    ///
    /// Public so a test can await a sweep instead of racing a spawned task; `spawn` is what production
    /// calls. A repository failure is logged and ends the pass: the next tick is the retry, and a sweep
    /// that retried inside itself would spin on a closed database.
    pub async fn sweep(&self) {
        let cutoff = self.cutoff();
        let candidates = match self.candidates(cutoff) {
            Ok(candidates) => candidates,
            Err(error) => {
                tracing::error!(
                    target: "holosmith::sweeper",
                    %error,
                    "the idle stop's candidates could not be read"
                );
                return;
            }
        };
        tracing::debug!(
            target: "holosmith::sweeper",
            idle_min = self.idle_minutes(),
            "swept for idle sessions"
        );
        for session in candidates {
            if self.panes.count(&session.id) > 0 {
                tracing::debug!(
                    target: "holosmith::sweeper",
                    session = %session.id,
                    "an idle session has a pane attached, so it is not swept"
                );
                continue;
            }
            match self.recording.last_recorded_at(&session.id) {
                Ok(last) if quiet(last, cutoff) => {}
                Ok(last) => {
                    tracing::debug!(
                        target: "holosmith::sweeper",
                        session = %session.id,
                        last_recorded_at = last,
                        "an idle session's terminal is still producing output, so it is not swept"
                    );
                    continue;
                }
                // A read that cannot be answered is not evidence of quiet: the session is left for the next
                // tick, which is the same choice the sweeper makes about a tick it could not read. Ending
                // a session because a *read* failed would be the sweep inventing the fact it exists to read.
                Err(error) => {
                    tracing::warn!(
                        target: "holosmith::sweeper",
                        session = %session.id,
                        %error,
                        "the session's last recorded output could not be read, so it is not swept"
                    );
                    continue;
                }
            }
            self.stop(session).await;
        }
    }

    /// Stop one candidate that the sweep has already chosen, and log an `info` line — not an error —
    /// when the table refuses.
    async fn stop(&self, session: Session) {
        match self
            .transitioner()
            .apply(&session.id, Trigger::IdleStop, Some(IDLE_STOP))
            .await
        {
            Ok(_) => {}
            // The row is `stopped` and only the report of it was lost: the process is on its way down,
            // and the container must still be stopped.
            Err(StateError::Unreported(_)) => {}
            Err(error) => {
                // `Illegal` is the ordinary race — the session was prompted, or deleted, between the
                // read and the move — and a repository failure is the database's. Neither is a bug, and
                // neither leaves anything behind: the row did not move, so no container is stopped.
                tracing::info!(
                    target: "holosmith::sweeper",
                    session = %session.id,
                    idle_min = self.idle_minutes(),
                    %error,
                    "the idle stop did not happen"
                );
                return;
            }
        }
        // The story's fourth bullet: one log line per stop. It is written here rather than beside the
        // spawn so that a stop the table refused has no line saying it happened.
        tracing::info!(
            target: "holosmith::sweeper",
            session = %session.id,
            idle_min = self.idle_minutes(),
            "the session sat idle for too long and was stopped"
        );
        // The row is `stopped`, which is what frees the slot, so the sweep must not wait for the
        // container: spec item 7's rule, and the eviction's precedent (ADR-0024). One wedged backend
        // then delays nothing but its own stop — not the rest of the sweep, and not the next tick.
        let stopping = self.stopper.clone();
        let victim = session;
        tokio::spawn(async move {
            if let Err(error) = stopping.stop(&victim).await {
                tracing::warn!(
                    target: "holosmith::sweeper",
                    session = %victim.id,
                    %error,
                    "the backend did not stop; the row is still stopped"
                );
            }
        });
    }

    /// The sessions this pass may stop, quietest first.
    ///
    /// The query is the state's and the bound's; whether each one's terminal has actually been quiet is asked
    /// afterwards, one session at a time, in [`Self::sweep`] — the same two halves ADR-0025 recorded, with the
    /// recording's answer added beside the row's.
    fn candidates(&self, cutoff: i64) -> Result<Vec<Session>, crate::state::sessions::RepoError> {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        database.sessions().idle_before(cutoff)
    }

    /// The moment before which a session must have been quiet: `now - idle_stop_min`.
    ///
    /// One spelling of the bound, because `sweep` compares two things against it — `last_active_at` in the query,
    /// and the newest chunk's instant through [`quiet`] — and two subtractions would let one stop be decided by two
    /// different nows.
    fn cutoff(&self) -> i64 {
        clock::unix_now() - self.idle_after.as_secs() as i64
    }

    /// `idle_after` in whole minutes, for a log line: one spelling of the policy's number, so a line
    /// cannot report a duration no config key produced.
    fn idle_minutes(&self) -> u64 {
        self.idle_after.as_secs() / 60
    }

    /// The one state function, wired to this sweeper's two handles.
    fn transitioner(&self) -> Transitioner {
        Transitioner::new(Arc::clone(&self.database), self.events.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::quiet;

    /// A cutoff a test reads as "a minute ago"; the value is arbitrary and only the comparisons matter.
    const CUTOFF: i64 = 1_760_000_000;

    #[test]
    fn a_session_is_quiet_until_a_chunk_arrives_at_or_after_the_cutoff() {
        // The decision the sweep turns on (ADR-0141), pinned where the clock cannot make it flaky. `None` is a
        // terminal that recorded nothing, which says nothing about a program working in it, so it is quiet.
        assert!(quiet(None, CUTOFF), "a session with no recording is quiet");
        assert!(
            quiet(Some(CUTOFF - 1), CUTOFF),
            "a chunk from before the bound saved a session"
        );
        assert!(
            !quiet(Some(CUTOFF), CUTOFF),
            "a chunk at the cutoff is inside the bound"
        );
        assert!(
            !quiet(Some(CUTOFF + 1), CUTOFF),
            "a chunk recorded after the cutoff is not quiet"
        );
    }
}
