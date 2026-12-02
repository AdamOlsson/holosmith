//! Which sessions have a connection open, how to end one, and the grid the smallest pane attached wants (ADR-0014,
//! ADR-0138, ADR-0139).
//!
//! Two kinds of connection register here, and the value counts them the same way because it holds no connection:
//! a session's **event stream**, which a delete closes and the push rule asks about, and a session's **terminal
//! panes**, whose count is what the idle stop's quiet rule reads (ADR-0135 D5, ADR-0141) — a session somebody is
//! watching is never swept — and whose grid is ADR-0135 D3's answer. Nothing here needs to know anything about SSE or
//! WebSockets, so the registry holds no stream body and no socket — a count per session, one close signal per open
//! connection, and the grid each pane has reported. [`StreamRegistry::count`], [`StreamGuard::report`] and
//! [`StreamGuard::grids`] are the whole surface.
//!
//! **The grid is the per-dimension minimum over the panes that have reported**, recomputed when a pane reports and
//! again when one leaves (ADR-0139). `None` is "no attached pane has said": nothing is written to the pty then, and it
//! keeps whatever grid it has — the helper's own default when no pane has ever reported — so the next report is what
//! corrects it. That is what a session whose only client has not painted yet has, and what a single pane is *not*
//! held to, because one client is unconstrained. Because a pane leaving changes the answer, the recomputation lives in
//! the same place as the count: the guard's `Drop` is the release, and the release recomputes.
//!
//! **Every recomputation is published on the session's `watch`**, so the pane that is not the one reporting still
//! learns the value: a count read on demand would tell a pane nothing, and a pane that never hears the new grid draws
//! at the old one for the rest of its life. Publishing is unconditional — the panes compare what they see with what
//! they wrote, which is the rule that keeps a window drag from becoming fifty frames.
//!
//! The count is released by [`StreamGuard`]'s `Drop`, never by a line at the end of a handler:
//! the handler's future can be dropped mid-connection when the client disconnects or the shutdown
//! deadline cuts it (ADR-0007), and neither path runs code after the `await`.
//!
//! The name is the SSE stream's, which is where it started: one registry used twice is the same rule one place rather
//! than two implementations that would drift (ADR-0138).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::{oneshot, watch};

use crate::agent::Grid;

/// The registry an `AppState` carries. Cheap to clone — one `Arc` — because the state is cloned
/// per request.
#[derive(Debug, Clone, Default)]
pub struct StreamRegistry {
    inner: Arc<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    sessions: Mutex<HashMap<String, Session>>,
    /// Handed out one per registration, so a guard can find and remove its own closer and the
    /// list cannot grow with streams that already ended.
    next_id: AtomicU64,
}

/// The connections open on one session, and the grid the smallest of them asked for.
#[derive(Debug)]
struct Session {
    open: usize,
    closers: Vec<(u64, oneshot::Sender<()>)>,
    /// What each pane has reported, by registration. A pane that has not reported is absent and a pane that leaves is
    /// removed, so the minimum over these is the rule in both directions.
    grids: BTreeMap<u64, Grid>,
    /// The answer, published: every attached pane selects on it and writes the value it has not written yet.
    effective: watch::Sender<Option<Grid>>,
}

impl Session {
    fn new() -> Self {
        Self {
            open: 0,
            closers: Vec::new(),
            grids: BTreeMap::new(),
            effective: watch::channel(None).0,
        }
    }

    /// Recompute the grid and publish it, whether or not it moved.
    ///
    /// A report that changes nothing is the ordinary case on a window drag, so the sender does not compare: the panes
    /// do, against the grid they last wrote, and a value that is already on the pty costs nothing past that compare.
    fn publish_grid(&mut self) {
        self.effective
            .send_replace(self.grids.values().copied().reduce(Grid::smallest));
    }
}

impl StreamRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register one open stream for `session`. The count drops when the returned guard is
    /// dropped, whichever way the stream ends.
    pub fn open(&self, session: &str) -> StreamGuard {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (closed, signal) = oneshot::channel();
        let mut sessions = self.entries();
        let entry = sessions
            .entry(session.to_string())
            .or_insert_with(Session::new);
        entry.open += 1;
        entry.closers.push((id, closed));
        // Subscribed here rather than when a pane first looks, so a pane that attaches and then reports cannot miss
        // the answer its own report produced: a `watch` holds the latest value, and the pane reads it when it wakes.
        let grids = entry.effective.subscribe();
        StreamGuard {
            registry: self.clone(),
            session: session.to_string(),
            id,
            closed: signal,
            grids,
        }
    }

    /// How many streams are open on `session`. What reads.
    pub fn count(&self, session: &str) -> usize {
        self.entries().get(session).map_or(0, |entry| entry.open)
    }

    /// End every stream open on `session` and answer how many were asked to close.
    ///
    /// Called by the delete flow. The count itself is released by each guard on the way
    /// out, so a second call, or a call on a session with nothing open, is a no-op rather than
    /// an error.
    pub fn close(&self, session: &str) -> usize {
        let mut sessions = self.entries();
        let Some(entry) = sessions.get_mut(session) else {
            return 0;
        };
        let closers = std::mem::take(&mut entry.closers);
        let count = closers.len();
        for (_, closer) in closers {
            // `Err` means that stream ended on its own between the take and this send; its guard
            // has already dropped, so there is nothing left to close.
            let _ = closer.send(());
        }
        count
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<String, Session>> {
        self.inner
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// One stream ended: forget its closer and its grid, recompute the session's grid for whoever is left, and, when
    /// it was the last one, forget the session.
    fn release(&self, session: &str, id: u64) {
        let mut sessions = self.entries();
        let Some(entry) = sessions.get_mut(session) else {
            return;
        };
        entry.closers.retain(|(closer, _)| *closer != id);
        entry.open = entry.open.saturating_sub(1);
        if entry.open == 0 {
            sessions.remove(session);
            return;
        }
        // A pane that left takes its report with it, and the pane still attached has to hear about it: this is the
        // half of the rule that gives a laptop its window back when the phone it was sharing with is closed.
        entry.grids.remove(&id);
        entry.publish_grid();
    }
}

/// One open stream's registration. Dropping it is the only way the count goes back down.
#[derive(Debug)]
pub struct StreamGuard {
    registry: StreamRegistry,
    session: String,
    id: u64,
    closed: oneshot::Receiver<()>,
    grids: watch::Receiver<Option<Grid>>,
}

impl StreamGuard {
    /// Resolves when [`StreamRegistry::close`] ended this stream, so the body can end with it.
    ///
    /// Also resolves if the registry drops first, which happens only at process shutdown.
    pub async fn closed(&mut self) {
        let _ = (&mut self.closed).await;
    }

    /// Report the grid this pane is showing the terminal in.
    ///
    /// A pane that has not reported contributes nothing to the answer, and a pane that drops this guard contributes
    /// nothing from then on. A size the terminal cannot be — a zero from a backgrounded browser — never reaches here:
    /// the route refuses it before reporting, because a pty set to `0 0` is a screen drawn into a black hole.
    pub fn report(&self, grid: Grid) {
        let mut sessions = self.registry.entries();
        let Some(entry) = sessions.get_mut(&self.session) else {
            return;
        };
        entry.grids.insert(self.id, grid);
        entry.publish_grid();
    }

    /// The session's effective grid, as a signal: `None` until an attached pane reports, then the smallest of them.
    ///
    /// A receiver rather than a number, because the value is not this pane's to ask for once: it changes when another
    /// pane attaches, reports or leaves, and the pane holding this one writes what it sees. Every change is published,
    /// a report that changes the value included, and it is the holder's job to skip a value it has already written.
    pub fn grids(&self) -> watch::Receiver<Option<Grid>> {
        self.grids.clone()
    }
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        self.registry.release(&self.session, self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guard_counts_until_it_drops() {
        let registry = StreamRegistry::new();
        let first = registry.open("a");
        assert_eq!(registry.count("a"), 1);
        assert_eq!(registry.count("b"), 0);

        let second = registry.open("a");
        assert_eq!(registry.count("a"), 2, "two streams are two subscribers");

        drop(first);
        assert_eq!(registry.count("a"), 1, "one stream ended");
        drop(second);
        assert_eq!(registry.count("a"), 0, "the last stream ended");
    }

    #[tokio::test]
    async fn closing_a_session_signals_every_open_stream_once() {
        let registry = StreamRegistry::new();
        let mut first = registry.open("a");
        let mut second = registry.open("a");
        // Another session must not be closed by it.
        let mut other = registry.open("b");

        assert_eq!(registry.close("a"), 2);
        for (label, guard) in [("first", &mut first), ("second", &mut second)] {
            assert!(
                tokio::time::timeout(std::time::Duration::from_secs(1), guard.closed())
                    .await
                    .is_ok(),
                "the {label} stream was not told to close"
            );
        }
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), other.closed())
                .await
                .is_err(),
            "closing one session closed another's stream"
        );

        // The count is the guards' to release, so a close does not fake it.
        assert_eq!(registry.count("a"), 2);
        assert_eq!(
            registry.close("a"),
            0,
            "a second close has nothing to close"
        );
    }

    #[test]
    fn the_effective_grid_is_the_smallest_report_in_each_dimension() {
        let registry = StreamRegistry::new();
        let wide = registry.open("a");
        assert_eq!(
            *wide.grids().borrow(),
            None,
            "a session whose only pane has not painted has no grid, and the helper's default stands"
        );

        wide.report(Grid {
            cols: 120,
            rows: 50,
        });
        assert_eq!(
            *wide.grids().borrow(),
            Some(Grid {
                cols: 120,
                rows: 50
            }),
            "one client is unconstrained: its own grid is the session's"
        );

        let tall = registry.open("a");
        assert_eq!(
            *tall.grids().borrow(),
            Some(Grid {
                cols: 120,
                rows: 50
            }),
            "a pane that attaches second starts with the grid already agreed"
        );
        tall.report(Grid { cols: 60, rows: 80 });
        // Per dimension and not per pane: neither pane's pair is the answer, and both panes read the same one.
        for guard in [&wide, &tall] {
            assert_eq!(
                *guard.grids().borrow(),
                Some(Grid { cols: 60, rows: 50 }),
                "the smaller columns and the smaller rows win"
            );
        }

        // Another session is not touched by either report.
        let other = registry.open("b");
        assert_eq!(*other.grids().borrow(), None);
    }

    #[test]
    fn a_pane_that_leaves_gives_the_grid_back_to_whoever_is_left() {
        let registry = StreamRegistry::new();
        let phone = registry.open("a");
        phone.report(Grid { cols: 40, rows: 30 });
        let laptop = registry.open("a");
        laptop.report(Grid {
            cols: 200,
            rows: 60,
        });
        assert_eq!(
            *laptop.grids().borrow(),
            Some(Grid { cols: 40, rows: 30 }),
            "the phone's grid is the one both panes draw for"
        );

        // The phone's tab closed. The count is released by the drop and the grid is recomputed by the same release,
        // which is what gives the laptop its window back rather than pinning it to a size nobody is looking at.
        drop(phone);
        assert_eq!(registry.count("a"), 1);
        assert_eq!(
            *laptop.grids().borrow(),
            Some(Grid {
                cols: 200,
                rows: 60
            }),
            "the only pane left is unconstrained again"
        );

        // The last one leaving forgets the session, so the next registration starts with no grid at all.
        drop(laptop);
        assert_eq!(registry.count("a"), 0);
        let fresh = registry.open("a");
        assert_eq!(*fresh.grids().borrow(), None);
    }

    #[tokio::test]
    async fn a_report_wakes_a_pane_that_did_not_send_it() {
        // The grid is published rather than answered on demand: a pane that did not report still has to learn the
        // value. A registration that never reports contributes nothing to the answer, which is structural — the panes
        // hold a registry of their own, the module doc's "one registry used twice" — rather than measured here.
        let registry = StreamRegistry::new();
        let watching = registry.open("a");
        let mut grids = watching.grids();
        let stream = registry.open("a");
        assert_eq!(registry.count("a"), 2);

        watching.report(Grid { cols: 80, rows: 24 });
        tokio::time::timeout(std::time::Duration::from_secs(1), grids.changed())
            .await
            .expect("the report woke the pane that did not send it")
            .expect("the session is still open");
        assert_eq!(
            *grids.borrow_and_update(),
            Some(Grid { cols: 80, rows: 24 })
        );
        assert_eq!(*stream.grids().borrow(), Some(Grid { cols: 80, rows: 24 }));
    }
}
