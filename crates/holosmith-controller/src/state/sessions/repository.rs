//! Every statement that reads or writes the `sessions` table.
//!
//! The repository borrows the open `Database`'s connection rather than owning one. The connection
//! reaches a handler behind ADR-0012's `Arc<Mutex<Database>>` stopgap until the single writer
//! owns the write path; either way this file is the only one with a sessions statement. A test
//! below walks `src/**` and fails if a sessions statement appears anywhere else, which is what
//! makes "no SQL outside the repository" checkable rather than a review note.

use std::str::FromStr;

use rusqlite::types::ToSql;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{NewSession, RepoError, Session, SessionTurn, Status, TurnGeneration};
use crate::images::Fetch;

/// Every column, in the order `row_to_session` reads them, with the build's class beside the reason it is a code
/// for: a reader wants the two together even though the table's own order puts `status_fetch` and `device_notice`
/// last (`Session`'s field set is this order, and so is the wire's).
const COLUMNS: &str = "id, project, model, thinking, worktree, base_commit, status, status_reason, status_fetch, \
     device_notice, client_key, network, created_at, last_active_at, stopped_at, usage_in, usage_out";

/// The id: 16 lowercase hex characters from the database that stores them, so no crate is added
/// for a uuid and no PRNG is hand-rolled (ADR-0011).
const NEW_ID: &str = "SELECT lower(hex(randomblob(8)))";

/// A new row: `worktree` is `''` until the provisioner runs, and `?9` is both `created_at` and
/// `last_active_at`. A create's row has no reason and no class: nothing has failed yet.
const INSERT: &str = "INSERT INTO sessions \
     (id, project, model, thinking, worktree, base_commit, status, status_reason, status_fetch, client_key, \
      network, created_at, last_active_at, stopped_at, usage_in, usage_out) \
     VALUES (?1, ?2, ?3, ?4, '', ?5, ?6, NULL, NULL, ?7, ?8, ?9, ?9, NULL, 0, 0)";

/// A status change: `stopped_at` moves with the status, `last_active_at` does not (it is
/// activity, and those stories own when it moves).
///
/// `status_fetch` is written in the same statement as the state and its reason, and never on its own: a class is one
/// failure's, so the write that records the failure is the write that sets it, and the next state change is what
/// takes it away — a row resuming out of `error` must not keep the class of the build that failed an hour ago.
/// A transition to `error` clears an unacknowledged device notice atomically with the status, so a row whose
/// status says why it failed carries no notice from the create it failed to finish.
const UPDATE_STATUS: &str = "UPDATE sessions SET status = ?2, status_reason = ?3, status_fetch = ?4, stopped_at = ?5, \
     device_notice = CASE WHEN ?2 = 'error' THEN NULL ELSE device_notice END WHERE id = ?1";

/// The device notice a container step recorded: a JSON array of logical names in request order. The
/// `status = 'starting'` guard is [`SET_REASON`]'s: a notice belongs to the create that is starting, so
/// a row that left `starting` (a racing error or delete) must not be re-populated with it.
const SET_DEVICE_NOTICE: &str =
    "UPDATE sessions SET device_notice = ?2 WHERE id = ?1 AND status = 'starting'";

/// An acknowledgement clears the notice; `NULL` is no notice.
const CLEAR_DEVICE_NOTICE: &str = "UPDATE sessions SET device_notice = NULL WHERE id = ?1";

/// What a step is doing while it takes minutes: the row's `status_reason` and nothing else. A step that
/// spends ten minutes building an image writes this before each build, so a `starting` row says what it is
/// waiting for rather than nothing (ADR-0124).
///
/// The `status = 'starting'` is the guard, not the write: a step runs only while the row is `starting`, and another
/// writer can move it mid-build — `pi_exit` to `stopped`, a crash to `error`, a delete to `deleting` — so a note and
/// the clear that follows it must not land on a state whose own reason says why it left (`stopped · built
/// hs-foo:…` would be a build's sentence on an exit's row).
const SET_REASON: &str =
    "UPDATE sessions SET status_reason = ?2 WHERE id = ?1 AND status = 'starting'";

/// One bit of activity: `last_active_at` moves and nothing else (the prompt and settle, and
/// the steer).
const TOUCH: &str = "UPDATE sessions SET last_active_at = ?2 WHERE id = ?1";

/// What the worktree step made: where the session's files are, and the commit its branch starts
/// from. Written once per provision, by the provisioner, because a backend cannot write the row
/// (ADR-0019) and because the base commit has to stay the one the branch started at even after the
/// branch has moved — `ahead` is measured from it.
const SET_WORKTREE: &str = "UPDATE sessions SET worktree = ?2, base_commit = ?3 WHERE id = ?1";

/// The expected-stop flag: one bit that says "we asked this session's container to stop".
/// `?2` is `true`/`false` as SQLite's `1`/`0`.
const SET_EXPECTED_STOP: &str = "UPDATE sessions SET expected_stop = ?2 WHERE id = ?1";

/// The flag's read *and* clear in one statement: the classifier consumes it, so two
/// observers cannot both be told that the exit they saw was the stop we asked for.
///
/// A compare-and-swap rather than `… RETURNING expected_stop`, because SQLite's `RETURNING` on an
/// `UPDATE` answers the row's values **after** the write (measured: `SET expected_stop = 0` returned `0`
/// for a flag that was `1`), and PostgreSQL's `OLD` has no SQLite spelling. "Did this statement change
/// anything" is exactly the question, and it is what `execute` answers.
const TAKE_EXPECTED_STOP: &str =
    "UPDATE sessions SET expected_stop = 0 WHERE id = ?1 AND expected_stop = 1";

/// The row's removal: what `deleting` means once the session owns nothing any more.
const REMOVE: &str = "DELETE FROM sessions WHERE id = ?1";

/// The event counter's bump: one per event, inside the event insert's transaction, returning the
/// value it assigned. A column, not `MAX(seq)`, because a log's rows can go and a
/// derived counter would rewind and reuse a seq (ADR-0013).
const BUMP_LAST_SEQ: &str =
    "UPDATE sessions SET last_seq = last_seq + 1 WHERE id = ?1 RETURNING last_seq";

/// The turn counter's bump, returning the value it assigned: the prompt that takes the row carries
/// the turn it just took, and the abort ladder compares that number with the one the row holds
/// (ADR-0020).
const BUMP_TURN: &str = "UPDATE sessions SET turn_generation = turn_generation + 1 WHERE id = ?1 RETURNING turn_generation";

/// The chunk counter's bump, returning the value it assigned.
///
/// A column of its own rather than `sessions.last_seq`: a terminal's bytes and a session's events are two
/// streams with two readers, and one counter between them would make either one's gap the other's
/// (ADR-0140). A column and not `MAX(seq)`, for [`BUMP_LAST_SEQ`]'s reason: the seq a replay resumes from
/// must never rewind, whatever rows happen to exist.
const BUMP_LAST_CHUNK_SEQ: &str = "UPDATE sessions SET last_chunk_seq = last_chunk_seq + 1 WHERE id = ?1 RETURNING last_chunk_seq";

/// The order `list` answers in: newest activity first, for the Sessions screen, and the
/// id after it so the order is total. The same `sessions_last_active` index also serves
/// eviction's ascending read of the least recently active session.
const ORDER: &str = "ORDER BY last_active_at DESC, id ASC";

/// The cap's count: the three live statuses, supplied from `Status::as_str` so the words stay in
/// the enum, over the `sessions_status` index (ADR-0012).
const LIVE_COUNT: &str = "SELECT count(*) FROM sessions WHERE status IN (?1, ?2, ?3)";

/// Every status the table holds, with how many rows have it.
///
/// `GROUP BY` rather than six counts, and rather than `list(None)`: a status with no rows is absent
/// from the answer, so the caller fills it out from [`Status::ALL`] — the enum is the list of
/// statuses, and a statement that enumerated them would be a second copy of it.
const COUNTS_BY_STATUS: &str = "SELECT status, count(*) FROM sessions GROUP BY status";

/// The order both `idle` readers use: quietest first, and the id after it so two rows touched in the
/// same second still have one answer. One constant, because `oldest_idle`'s doc says its order *is* the
/// sweep's and a re-typed clause would make that claim false the day one of them changed.
const QUIETEST_FIRST: &str = "ORDER BY last_active_at ASC, id ASC";

/// The cap's victim: the one row it may be chosen from. A filter rather than a whole statement, so the
/// reader stays [`select`]'s and a column cannot be missed here while every other
/// read keeps working.
fn oldest_idle_filter() -> String {
    format!("WHERE status = ?1 {QUIETEST_FIRST} LIMIT 1")
}

/// The idle stop's candidates: the only status a sweep may choose from, and the bound that
/// makes "quiet for too long" one comparison rather than a filter in Rust. `last_active_at` is whole
/// seconds, so `<` is "strictly older than the cutoff".
fn idle_before_filter() -> String {
    format!("WHERE status = ?1 AND last_active_at < ?2 {QUIETEST_FIRST}")
}

/// The stopped-session expiry's candidates (spec item 15): rows that have been `stopped` since before
/// the cutoff, oldest first.
///
/// The `status = 'stopped'` predicate is item 15's "sessions in `error` are never auto-deleted", and it keeps a
/// `deleting` row out of a job's hands as well (its removal is the delete flow's own in-flight work). It has a
/// second guarantee behind it — `stopped_at` is `NULL` in every state but `stopped` (ADR-0016's one writer),
/// and `NULL < x` is not true — and the two are independent on purpose: `case_stopped_expiry` writes an `error`
/// row *with* a stale `stopped_at`, a row no writer of this build can produce, and only the predicate keeps it.
/// `stopped_at` is whole seconds, so `<` is "stopped for strictly longer than the window".
///
/// A constant rather than a builder, unlike [`idle_before_filter`]: there is nothing to interpolate, and a
/// function whose body is a `format!` with no arguments is a `String` allocated for nothing.
const EXPIRED_BEFORE_FILTER: &str =
    "WHERE status = ?1 AND stopped_at < ?2 ORDER BY stopped_at ASC, id ASC";

/// The only way to read or write a `sessions` row. Obtained from `Database::sessions`.
pub struct SessionRepository<'a> {
    connection: &'a Connection,
}

impl<'a> SessionRepository<'a> {
    /// Borrow `connection`. `pub(crate)` rather than `pub`, so `Database::sessions` is the only
    /// way a caller gets one and the connection itself never leaves the database.
    pub(crate) fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    /// Generate one session id unused by any row: sixteen lowercase hex characters from the
    /// database that stores them (ADR-0011).
    ///
    /// A caller that must know a session's id before its row exists — the update repair session
    /// writes its evidence under `<data_root>/sessions/<id>` first — reserves one here and inserts
    /// it with [`Self::create_with_id`]. The caller holds the database lock across the read, so
    /// the id stays absent from `sessions` until the prepared files and the insert are done.
    pub fn next_id(&self) -> Result<String, RepoError> {
        loop {
            let id = self.generate_id("next_id")?;
            if self.one("next_id", "WHERE id = ?1", &[&id])?.is_none() {
                return Ok(id);
            }
        }
    }

    /// Insert a session in `starting` under `id` and return the row as stored.
    ///
    /// The id comes from [`Self::next_id`], so the caller can prepare files under the session's
    /// directory before the row exists; `create` is the id-generating shortcut for every caller
    /// that does not need that.
    pub fn create_with_id(
        &self,
        id: &str,
        new: &NewSession,
        now: i64,
    ) -> Result<Session, RepoError> {
        self.insert(id, new, now, "create_with_id")
    }

    /// Insert a session in `starting` and return the row as stored.
    ///
    /// The id is generated before the insert, not by a column default, so the caller can log it
    /// and a test can assert its shape.
    pub fn create(&self, new: &NewSession, now: i64) -> Result<Session, RepoError> {
        let id = self.generate_id("create")?;
        self.insert(&id, new, now, "create")
    }

    /// One generated id, with `operation` naming the public method whose call failed.
    fn generate_id(&self, operation: &'static str) -> Result<String, RepoError> {
        self.connection
            .query_row(NEW_ID, [], |row| row.get(0))
            .map_err(|error| RepoError::sqlite(operation, error))
    }

    /// The one insert statement, shared by [`Self::create`] and [`Self::create_with_id`].
    fn insert(
        &self,
        id: &str,
        new: &NewSession,
        now: i64,
        operation: &'static str,
    ) -> Result<Session, RepoError> {
        let sqlite = |error| RepoError::sqlite(operation, error);
        if let Err(error) = self.connection.execute(
            INSERT,
            params![
                id,
                new.project,
                new.model,
                new.thinking,
                new.base_commit,
                // The table's `none` row, not a second spelling of "a create starts in
                // starting". `initial_status` panics only if the table loses its
                // create row, which its own test refuses.
                super::state::initial_status().as_str(),
                new.client_key,
                new.network,
                now,
            ],
        ) {
            // The table has two UNIQUE constraints — the `id` primary key and `client_key` — and
            // SQLite reports both with SQLITE_CONSTRAINT_UNIQUE. Only a key that a row actually
            // holds is `DuplicateClientKey`; a collision on `id` stays the SQLite error.
            if is_unique_violation(&error)
                && new
                    .client_key
                    .as_deref()
                    .is_some_and(|key| matches!(self.by_client_key(key), Ok(Some(_))))
            {
                return Err(RepoError::DuplicateClientKey);
            }
            return Err(sqlite(error));
        }
        // Read the row back rather than assembling what was written: the returned session is the
        // one a later `get` sees. `query_row` makes "the row vanished" an error, not an `Option`
        // this call would have to unwrap.
        self.connection
            .query_row(&select("WHERE id = ?1"), [id], row_to_session)
            .map_err(sqlite)?
    }

    /// One session by its id.
    pub fn get(&self, id: &str) -> Result<Option<Session>, RepoError> {
        self.one("get", "WHERE id = ?1", &[&id])
    }

    /// One session by the idempotency key its create carried.
    pub fn by_client_key(&self, client_key: &str) -> Result<Option<Session>, RepoError> {
        self.one("by_client_key", "WHERE client_key = ?1", &[&client_key])
    }

    /// Every session, or every session in one status, in `ORDER`.
    pub fn list(&self, status: Option<Status>) -> Result<Vec<Session>, RepoError> {
        match status {
            Some(status) => self.many(
                "list",
                &format!("WHERE status = ?1 {ORDER}"),
                &[&status.as_str() as &dyn ToSql],
            ),
            None => self.many("list", ORDER, &[]),
        }
    }

    /// Every `idle` session whose `last_active_at` is older than `cutoff`: the idle stop's candidates
    /// quietest first.
    ///
    /// **All of them, not one.** `oldest_idle` answers the cap's question — "whose slot can I
    /// have?" — and has no time bound; a sweep is a policy over every session that has been quiet for
    /// too long, so a tick that stopped one and waited for the next would make the stop interval a
    /// function of how many sessions sat idle.
    ///
    /// The `status = 'idle'` predicate is the whole of the story's second bullet: a `starting`,
    /// `running`, `error` or `deleting` row is not a candidate, so no sweep can end a turn nobody asked
    /// to end.
    pub fn idle_before(&self, cutoff: i64) -> Result<Vec<Session>, RepoError> {
        self.many(
            "idle_before",
            &idle_before_filter(),
            &[&Status::Idle.as_str() as &dyn ToSql, &cutoff as &dyn ToSql],
        )
    }

    /// Every `stopped` session whose `stopped_at` is older than `cutoff`: the stopped-session expiry's
    /// candidates (spec item 15), oldest first.
    ///
    /// **All of them, not one**, for [`Self::idle_before`]'s reason: the daily pass is a policy over every
    /// session that has been stopped for too long, so a pass that removed one and waited for the next day would
    /// make the window a function of how many sessions were forgotten. The predicate lives in
    /// [`EXPIRED_BEFORE_FILTER`], so "never an `error` row" is one place and not a filter a caller could forget.
    pub fn expired_before(&self, cutoff: i64) -> Result<Vec<Session>, RepoError> {
        self.many(
            "expired_before",
            EXPIRED_BEFORE_FILTER,
            &[
                &Status::Stopped.as_str() as &dyn ToSql,
                &cutoff as &dyn ToSql,
            ],
        )
    }

    /// How many sessions are live — `starting`, `idle` or `running` — the set item 8's cap
    /// counts (ADR-0012). One statement over the `sessions_status` index, not `list` with three
    /// filters: a count is one row of one column, and the three-status set is the to change.
    pub fn live_count(&self) -> Result<u64, RepoError> {
        self.connection
            .query_row(
                LIVE_COUNT,
                params![
                    Status::Starting.as_str(),
                    Status::Idle.as_str(),
                    Status::Running.as_str(),
                ],
                |row| row.get(0),
            )
            .map_err(|error| RepoError::sqlite("live_count", error))
    }

    pub fn counts_by_status(&self) -> Result<Vec<(Status, u64)>, RepoError> {
        let mut statement = self
            .connection
            .prepare(COUNTS_BY_STATUS)
            .map_err(|error| RepoError::sqlite("counts_by_status", error))?;
        let rows = statement
            .query_map([], |row| {
                let status: String = row.get(0)?;
                let count: u64 = row.get(1)?;
                Ok((status, count))
            })
            .map_err(|error| RepoError::sqlite("counts_by_status", error))?;
        let mut counts = Vec::new();
        for row in rows {
            let (status, count) =
                row.map_err(|error| RepoError::sqlite("counts_by_status", error))?;
            // A status this binary does not know is refused rather than passed through: the column is
            // the enum's own text, and `FromStr` is what says so (ADR-0011).
            counts.push((status.parse::<Status>()?, count));
        }
        Ok(counts)
    }

    /// The least recently active `idle` session: the cap's victim, or `None` when nothing is
    /// evictable.
    ///
    /// One statement rather than `list(Some(Status::Idle)).last()`: the answer is one row, and the
    /// ordering is the same `last_active_at` the list uses, so "least recently active" has one
    /// definition. A `starting` or `running` session is live but never a candidate — stopping one
    /// would destroy a turn nobody asked to end (the story's third bullet), and `stopped`, `error` and
    /// `deleting` hold no slot to free.
    pub fn oldest_idle(&self) -> Result<Option<Session>, RepoError> {
        self.one(
            "oldest_idle",
            &oldest_idle_filter(),
            &[&Status::Idle.as_str() as &dyn ToSql],
        )
    }

    /// Set the status, its reason and — when the failure was a pinned download that did not answer — its class, and
    /// move `stopped_at` with it: `now` when the new status is `stopped`, `NULL` otherwise, which is item 15's
    /// "cleared on resume".
    ///
    /// The three are one statement because they are one failure: a row whose reason and class could land apart would
    /// be a row an operator reads as a broken image while the build that failed was a host that was away. `fetch` is
    /// `None` for every failure the classification does not name, and it is `None` on every move that is not a
    /// failure — which is also what clears a class a resume leaves behind.
    ///
    /// **Not the way to change a state.** Since the one production caller is
    /// [`super::state::Transitioner::apply`], which decides whether the move is in the table and
    /// emits the `session.status` event; this method only writes. A source-level guard in
    /// `sessions/state.rs` fails the build's tests if any other file under `src/` names it.
    ///
    /// `None` when there is no such id, so a caller can answer 404 without a second read.
    pub fn set_status(
        &self,
        id: &str,
        status: Status,
        status_reason: Option<&str>,
        status_fetch: Option<Fetch>,
        now: i64,
    ) -> Result<Option<Session>, RepoError> {
        let stopped_at = (status == Status::Stopped).then_some(now);
        let updated = self
            .connection
            .execute(
                UPDATE_STATUS,
                params![
                    id,
                    status.as_str(),
                    status_reason,
                    status_fetch.map(Fetch::as_str),
                    stopped_at
                ],
            )
            .map_err(|error| RepoError::sqlite("set_status", error))?;
        if updated == 0 {
            return Ok(None);
        }
        self.one("set_status", "WHERE id = ?1", &[&id])
    }

    /// Write what a provisioning step is doing: the row's `status_reason`, with the status left where it is.
    ///
    /// **Not a way to change a state**, which is why it is not `set_status`: the status column is not in the
    /// statement, so a caller cannot move a row with it even by accident, and a caller that wants to move one goes
    /// through [`super::state::Transitioner::apply`]. The one production caller is
    /// [`crate::session_host::provisioner::Provisioner`], which passes a step's own [`crate::progress::Progress`] sink in here —
    /// the backend may not write a row (ADR-0019) and the sink is the provisioner's.
    ///
    /// A row that has gone is not an error, for [`Self::touch`]'s reason: a session deleted while it was starting has
    /// nothing left to say anything to. Neither is a row that has **left** `starting` — that is the same race with a
    /// different winner, and the state it moved to owns the reason now ([`SET_REASON`]).
    pub fn set_reason(&self, id: &str, reason: Option<&str>) -> Result<(), RepoError> {
        self.connection
            .execute(SET_REASON, params![id, reason])
            .map_err(|error| RepoError::sqlite("set_reason", error))?;
        Ok(())
    }

    /// Record whether the stop of this session's container was expected (spec item 6).
    ///
    /// Not a state change, so this is the repository's and not the transitioner's — the state is where
    /// the session *is*, and this is one bit about the container. The two production callers are the
    /// stop routine that sets it before every `docker stop` ([`crate::session_host::stop::Stopper`]) and the
    /// provisioner's container step, which clears it: a fresh container has not been asked to stop, so
    /// carrying the flag over from the last one would misclassify its exit.
    ///
    /// It is deliberately **not** a field of [`Session`](super::Session): the session object is the API's body,
    /// pinned key by key, and phase 1b may not change the API (ADR-0038).
    ///
    /// A row that has gone is not an error, for [`Self::touch`]'s reason: a stop of a session that was
    /// deleted under it has nothing left to record.
    pub fn set_expected_stop(&self, id: &str, expected: bool) -> Result<(), RepoError> {
        self.connection
            .execute(SET_EXPECTED_STOP, params![id, expected])
            .map_err(|error| RepoError::sqlite("set_expected_stop", error))?;
        Ok(())
    }

    /// Take the expected-stop flag: `true` when it was set, and it is cleared either way.
    ///
    /// One statement rather than a read and a write, because the flag answers a question about *one*
    /// exit: a caller that read `true` and then wrote `false` would leave a window in which a second
    /// observer reads the same `true` and calls a crash a stop the server asked for.
    ///
    /// A session whose row has gone answers `false`, which is the same answer as a flag that was never
    /// set — the caller's next question does not depend on the difference, and a session deleted while its
    /// process was dying has nowhere left to record anything.
    pub fn take_expected_stop(&self, id: &str) -> Result<bool, RepoError> {
        self.connection
            .execute(TAKE_EXPECTED_STOP, [id])
            .map(|changed| changed > 0)
            .map_err(|error| RepoError::sqlite("take_expected_stop", error))
    }

    /// Record that this session was active at `now` (those stories's LRU order).
    ///
    /// Activity is not a state change, so this is the repository's and not the transitioner's: the
    /// status write deliberately leaves `last_active_at` alone, and the callers that mean "something
    /// happened" (`prompt`, `agent_settled`, `steer`) say so here.
    ///
    /// **A missing row is not an error.** The caller is a background task that is touching a session
    /// it just moved, and a session it can no longer touch (one deleted or recovered underneath it)
    /// has nothing to record — an `Err` would turn that ordinary race into a logged failure. Nothing
    /// reads the row back, so there is no `Option<Session>` to answer: `Ok` means the statement ran.
    pub fn touch(&self, id: &str, now: i64) -> Result<(), RepoError> {
        self.connection
            .execute(TOUCH, params![id, now])
            .map_err(|error| RepoError::sqlite("touch", error))?;
        Ok(())
    }

    /// Record the logical devices a container step could not attach, in request order.
    ///
    /// Not a state change, so this is the repository's and not the transitioner's. The one production caller is
    /// [`crate::session_host::provisioner::Provisioner`], which writes it on a new create's container step only.
    /// The `starting` guard means a racing error or delete is never re-populated with a notice after it cleared the
    /// row.
    pub fn set_device_notice(
        &self,
        id: &str,
        unattached_devices: &[String],
    ) -> Result<(), RepoError> {
        let notice = serde_json::to_string(unattached_devices)
            .expect("a device notice is one JSON array of strings");
        self.connection
            .execute(SET_DEVICE_NOTICE, params![id, notice])
            .map_err(|error| RepoError::sqlite("set_device_notice", error))?;
        Ok(())
    }

    /// Clear the device notice. `true` when the row exists, even if its notice was already clear, and `false` only
    /// when there is no such session.
    pub fn clear_device_notice(&self, id: &str) -> Result<bool, RepoError> {
        let updated = self
            .connection
            .execute(CLEAR_DEVICE_NOTICE, [id])
            .map_err(|error| RepoError::sqlite("clear_device_notice", error))?;
        if updated > 0 {
            return Ok(true);
        }
        Ok(self.get(id)?.is_some())
    }

    /// Record what the worktree step made: the session's worktree path and the commit its branch starts
    /// from.
    ///
    /// Not a state change, so this is the repository's and not the transitioner's. The one production
    /// caller is [`crate::session_host::provisioner::Provisioner`], which writes it the moment the backend answers —
    /// the backend never sees a `SessionRepository` (ADR-0019).
    ///
    /// A row that has gone is not an error, for [`Self::touch`]'s reason: a session deleted while it was
    /// starting has nothing to record, and the worktree the step made was removed with it.
    pub fn set_worktree(
        &self,
        id: &str,
        worktree: &str,
        base_commit: &str,
    ) -> Result<(), RepoError> {
        self.connection
            .execute(SET_WORKTREE, params![id, worktree, base_commit])
            .map_err(|error| RepoError::sqlite("set_worktree", error))?;
        Ok(())
    }

    /// Remove this session's row and its event log, in **one** transaction.
    ///
    /// The log goes first and through the events repository's own statement, so no `events` SQL
    /// lives here; that statement borrows the transaction this call opened, exactly as
    /// `EventRepository::insert_batch` borrows it for the sessions repository's counter bump. One
    /// transaction, because a session whose log was half-removed is a session whose report
    /// would jump backwards on a reconnect.
    ///
    /// **The last thing a delete does**, and only after the backend has said it owns nothing any
    /// more: the row is what names the resources, so removing it first would hide them.
    ///
    /// `false` when there is no such row — a second delete after the first finished, which the
    /// caller answers as `not_found`.
    pub fn remove(&self, id: &str) -> Result<bool, RepoError> {
        let sqlite = |error| RepoError::sqlite("remove", error);
        let transaction = self.connection.unchecked_transaction().map_err(sqlite)?;
        // The events statement answers SQLite's own error rather than this module's, because it is
        // the other repository's and its one failure is the database's; the operation the caller
        // asked for is this one, so the error names it.
        crate::state::events::repository::EventRepository::new(&transaction)
            .delete_session_log(id)
            .map_err(sqlite)?;
        // The recorded terminal output goes in the same transaction, which is what makes "kept until the session is
        // deleted" true by construction rather than by a second pass somebody has to remember (ADR-0140).
        crate::state::recording::ChunkRepository::new(&transaction)
            .delete_session_chunks(id)
            .map_err(sqlite)?;
        let removed = transaction.execute(REMOVE, [id]).map_err(sqlite)?;
        transaction.commit().map_err(sqlite)?;
        Ok(removed > 0)
    }

    /// Bump and return this session's event counter.
    ///
    /// The caller runs it inside the event insert's transaction, so the seq a row carries and the
    /// counter that assigned it commit together; `None` means there is no such session. It lives
    /// here because every `sessions` statement does, and the events repository calls it through
    /// the transaction rather than writing the table itself (ADR-0013).
    ///
    /// `pub(crate)` because there is exactly one caller and one writer: "exactly one thread
    /// assigns seq" would be convention if anything holding the database's lock could bump the
    /// counter on its own and leave a permanent gap in a session's stream.
    pub(crate) fn bump_last_seq(&self, id: &str) -> Result<Option<i64>, RepoError> {
        self.connection
            .query_row(BUMP_LAST_SEQ, [id], |row| row.get(0))
            .optional()
            .map_err(|error| RepoError::sqlite("bump_last_seq", error))
    }

    /// Bump and return this session's chunk counter.
    ///
    /// The caller runs it inside the chunk insert's transaction, so the seq a row carries and the counter that
    /// assigned it commit together; `None` means there is no such session. It lives here because every `sessions`
    /// statement does, and the recording's repository calls it through the transaction rather than writing the table
    /// itself (ADR-0013's rule, for the second stream ADR-0140 adds).
    ///
    /// `pub(crate)` for [`Self::bump_last_seq`]'s reason: there is exactly one writer of this column, and a second one
    /// would be a second answer to "which seq comes next".
    pub(crate) fn bump_last_chunk_seq(&self, id: &str) -> Result<Option<i64>, RepoError> {
        self.connection
            .query_row(BUMP_LAST_CHUNK_SEQ, [id], |row| row.get(0))
            .optional()
            .map_err(|error| RepoError::sqlite("bump_last_chunk_seq", error))
    }

    /// One session and the turn it is running, or `None` when there is no such row.
    ///
    /// One statement, because "the row is `running`" and "which turn holds it" are one question: two
    /// reads would let a prompt land between them and answer the state of one turn with the identity of
    /// the next, which is the confusion this column exists to end (ADR-0020). It is the abort ladder's
    /// own read, and the abort, delete and quota callers' — every one of them must name the turn it is
    /// about to end.
    pub fn turn(&self, id: &str) -> Result<Option<SessionTurn>, RepoError> {
        self.connection
            .query_row(
                &format!("SELECT {COLUMNS}, turn_generation FROM sessions WHERE id = ?1"),
                [id],
                row_to_session_turn,
            )
            .optional()
            .map_err(|error| RepoError::sqlite("turn", error))?
            .transpose()
    }

    /// Take the next turn of this session: bump the counter and answer the generation the row now
    /// holds, or `None` when there is no such row.
    ///
    /// The one production caller is [`super::state::Transitioner::apply`], which runs it inside the same
    /// critical section as the status write that makes the row `running`, so a turn's identity and its
    /// `running` are atomic to every in-process reader and no ladder can see a `running` row still carrying
    /// the previous turn's generation (ADR-0020). They are two statements and not one transaction, so this
    /// one failing after the status write has committed leaves the row `running` at the previous generation.
    ///
    /// `pub(crate)` for [`Self::bump_last_seq`]'s reason: there is exactly one writer of this column,
    /// and a second one would be a second answer to "which turn is the row running".
    pub(crate) fn bump_turn_generation(
        &self,
        id: &str,
    ) -> Result<Option<TurnGeneration>, RepoError> {
        self.connection
            .query_row(BUMP_TURN, [id], |row| row.get(0))
            .optional()
            .map_err(|error| RepoError::sqlite("bump_turn_generation", error))
    }

    /// The counter's current value for this session, or `None` when there is no such row.
    ///
    /// A **reader**, and the only one: the counter is bumped by [`Self::bump_last_seq`] inside the event
    /// insert's transaction, and what a crash must not do is reset it (ADR-0013). So the reconcile's own
    /// claim — "no duplicate or missing seq" — needs to read `last_seq` and compare it with the log, which is
    /// a sessions statement and therefore lives here.
    pub fn last_seq(&self, id: &str) -> Result<Option<i64>, RepoError> {
        self.connection
            .query_row("SELECT last_seq FROM sessions WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|error| RepoError::sqlite("last_seq", error))
    }

    /// The rows a filter matches, in the filter's own order. The collection readers' one statement,
    /// so `list` and `idle_before` differ in their filter and not in how they read a row.
    /// `operation` is the public method the statement belongs to, so the error names it.
    fn many(
        &self,
        operation: &'static str,
        filter: &str,
        parameters: &[&dyn ToSql],
    ) -> Result<Vec<Session>, RepoError> {
        let sqlite = |error| RepoError::sqlite(operation, error);
        let mut statement = self.connection.prepare(&select(filter)).map_err(sqlite)?;
        let rows = statement
            .query_map(parameters, row_to_session)
            .map_err(sqlite)?;
        let mut sessions = Vec::new();
        for row in rows {
            sessions.push(row.map_err(sqlite)??);
        }
        Ok(sessions)
    }

    /// The row a filter matches, or `None`: the reads that must not fail on "no such row".
    /// `operation` is the public method the statement belongs to, so the error names it.
    fn one(
        &self,
        operation: &'static str,
        filter: &str,
        parameters: &[&dyn ToSql],
    ) -> Result<Option<Session>, RepoError> {
        self.connection
            .query_row(&select(filter), parameters, row_to_session)
            .optional()
            .map_err(|error| RepoError::sqlite(operation, error))?
            .transpose()
    }
}

/// `SELECT <every column> FROM sessions <filter>`, so the readers cannot drift from `COLUMNS`.
fn select(filter: &str) -> String {
    format!("SELECT {COLUMNS} FROM sessions {filter}")
}

/// Whether `error` is SQLite's `UNIQUE` constraint violation (not a `NOT NULL` or another
/// constraint, which share the primary code). On this table that extended code covers both the
/// `id` primary key and the unique `client_key`, so [`SessionRepository::insert`] confirms which
/// one by reading the key's row before mapping it to `DuplicateClientKey`. The extended code is
/// what separates it from every other constraint: `ErrorCode` answers only `ConstraintViolation`,
/// which a `NOT NULL` failure produces too. A message match would pass a naive test and break on a
/// SQLite upgrade.
fn is_unique_violation(error: &rusqlite::Error) -> bool {
    error.sqlite_error().map(|error| error.extended_code)
        == Some(rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
}

/// One row, with `status` parsed.
///
/// The parse is fallible and `Row` is not, so the mapper answers `Result<Session, RepoError>`
/// inside the `rusqlite` result and each caller transposes it — which is what keeps a corrupt
/// row's offending text inside `RepoError::Status` instead of being flattened into a SQLite error.
fn row_to_session(row: &Row<'_>) -> rusqlite::Result<Result<Session, RepoError>> {
    let status = match Status::from_str(&row.get::<_, String>("status")?) {
        Ok(status) => status,
        Err(error) => return Ok(Err(error)),
    };
    Ok(Ok(Session {
        id: row.get("id")?,
        project: row.get("project")?,
        model: row.get("model")?,
        thinking: row.get("thinking")?,
        worktree: row.get("worktree")?,
        base_commit: row.get("base_commit")?,
        status,
        status_reason: row.get("status_reason")?,
        // An unknown word is `None`: a row a newer release wrote is still read here, and a class this build cannot
        // name is a sentence it cannot draw rather than a row it may refuse — the failure itself is
        // `status_reason`'s.
        status_fetch: row
            .get::<_, Option<String>>("status_fetch")?
            .as_deref()
            .and_then(Fetch::parse),
        device_notice: match row.get::<_, Option<String>>("device_notice")? {
            None => None,
            Some(text) => match serde_json::from_str::<Vec<String>>(&text) {
                Ok(notice) => Some(notice),
                Err(_) => return Ok(Err(RepoError::DeviceNotice(text))),
            },
        },
        client_key: row.get("client_key")?,
        network: row.get("network")?,
        created_at: row.get("created_at")?,
        last_active_at: row.get("last_active_at")?,
        stopped_at: row.get("stopped_at")?,
        usage_in: row.get("usage_in")?,
        usage_out: row.get("usage_out")?,
    }))
}

/// One row with its turn generation: [`row_to_session`] plus the one column that is deliberately not
/// part of the session object (ADR-0038).
///
/// The parse is fallible and `Row` is not, so the session's mapper answers `Result` inside the
/// `rusqlite` result and this one passes that through rather than flattening a corrupt row's status
/// into a SQLite error.
fn row_to_session_turn(row: &Row<'_>) -> rusqlite::Result<Result<SessionTurn, RepoError>> {
    let session = match row_to_session(row)? {
        Ok(session) => session,
        Err(error) => return Ok(Err(error)),
    };
    Ok(Ok(SessionTurn {
        session,
        turn: row.get("turn_generation")?,
    }))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::sql::guard::Guard;

    /// The one file allowed to name the table in a statement.
    const REPOSITORY: &str = "state/sessions/repository.rs";

    /// The spellings a sessions statement can take, longest first so `DELETE FROM sessions` is
    /// reported as itself rather than as `FROM sessions`.
    const STATEMENTS: [&str; 4] = [
        "delete from sessions",
        "from sessions",
        "into sessions",
        "update sessions",
    ];

    /// This table's SQL-location guard: the walk and the matcher are shared with every other
    /// repository that has one (`crate::sql::guard`), so the two cannot drift or collide.
    fn guard() -> Guard {
        Guard::new("sessions", REPOSITORY, &STATEMENTS)
    }

    #[test]
    fn every_status_round_trips_through_its_text() {
        for status in Status::ALL {
            let parsed: Status = status
                .as_str()
                .parse()
                .expect("a status's own text parses back");
            assert_eq!(parsed, status);
            assert_eq!(status.to_string(), status.as_str());
        }
        let texts: Vec<&str> = Status::ALL.iter().map(|status| status.as_str()).collect();
        assert_eq!(
            texts,
            [
                "starting", "idle", "running", "stopped", "error", "deleting"
            ]
        );
    }

    #[test]
    fn the_unique_violation_predicate_only_fires_on_a_unique_violation() {
        // `ffi::Error` is constructible, so the predicate is proved against the codes rather than
        // against a SQLite version's message text. Both UNIQUE columns share the extended code;
        // the insert distinguishes them by reading the key's row.
        for message in [
            "UNIQUE constraint failed: sessions.client_key",
            "UNIQUE constraint failed: sessions.id",
        ] {
            let unique = rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ffi::ErrorCode::ConstraintViolation,
                    extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
                },
                Some(message.to_string()),
            );
            assert!(is_unique_violation(&unique), "{unique}");
        }

        // 1299 is `SQLITE_CONSTRAINT_NOTNULL`: the same primary code, a different failure.
        let not_null = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ffi::ErrorCode::ConstraintViolation,
                extended_code: 1299,
            },
            Some("NOT NULL constraint failed: sessions.project".to_string()),
        );
        assert!(!is_unique_violation(&not_null), "{not_null}");
        assert!(!is_unique_violation(
            &rusqlite::Error::ExecuteReturnedResults
        ));
    }

    #[test]
    fn a_status_that_is_not_one_of_the_six_is_refused_with_its_text() {
        // `ended` was removed from the spec's set, so it is exactly the kind of value an old row
        // could still hold.
        let error = "ended"
            .parse::<Status>()
            .expect_err("ended is not a status");
        assert!(matches!(error, RepoError::Status(ref text) if text == "ended"));
        assert!(
            error.to_string().contains("holds the status \"ended\""),
            "{error}"
        );
    }

    #[test]
    fn no_sessions_sql_outside_the_repository() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let guard = guard();
        assert!(
            crate::sql::guard::sources_under(&root)
                .iter()
                .any(|(file, _)| file == REPOSITORY),
            "the walk did not find {root:?}/{REPOSITORY}"
        );
        let offenders = guard.offenders_under(&root);
        assert!(
            offenders.is_empty(),
            "a sessions statement lives outside src/{REPOSITORY}, which owns every read and \
             write of the table: {offenders:?}"
        );
    }

    #[test]
    fn the_guard_fires_on_a_planted_statement() {
        // The guard above passes over today's tree, so this one plants a tree where it must
        // fire: empty the walk's collection and this fails instead of the rule quietly
        // stopping. The other files are the shapes the matcher has to leave alone.
        let planted = guard().temp_dir("planted");
        planted.plant("planted.rs", "let sql = \"SELECT id FROM sessions\";\n");
        planted.plant("harmless.rs", "let sessions = 1;\n");
        planted.plant("suffix.rs", "let sql = \"SELECT * FROM sessions_notes\";\n");
        // A `\`-continuation after no space is not a break in Rust either: the two lines are the
        // one token `FROMsessions` at runtime, which is not a statement.
        planted.plant(
            "glued.rs",
            "let sql = \"SELECT id FROM\\\n     sessions\";\n",
        );
        planted.plant(
            "rename.rs",
            "let sql = \"ALTER TABLE old_sessions RENAME TO sessions\";\n",
        );
        planted.plant(
            "index.rs",
            "let sql = \"CREATE INDEX sessions_status ON sessions (status)\";\n",
        );
        assert_eq!(
            guard().offenders_under(planted.path()),
            ["planted.rs:1: from sessions"]
        );
    }

    #[test]
    fn the_guard_sees_through_the_spellings_that_hide_a_statement() {
        // Each spelling is one statement at runtime while the literal phrase in `STATEMENTS`
        // never appears on its line: a schema prefix, identifier quoting, a conflict clause and
        // a Rust `\`-continuation. One planted file each, so the reported line is the one the
        // statement was written on.
        let guard = guard();
        for (file, text, reported) in [
            (
                "prefix.rs",
                "let sql = \"SELECT id FROM main.sessions\";\n",
                "prefix.rs:1: from sessions",
            ),
            (
                "quoted.rs",
                "let sql = \"SELECT id FROM \\\"sessions\\\"\";\n",
                "quoted.rs:1: from sessions",
            ),
            (
                "bracketed.rs",
                "let sql = \"DELETE FROM [sessions]\";\n",
                "bracketed.rs:1: delete from sessions",
            ),
            (
                "conflict.rs",
                "let sql = \"UPDATE OR REPLACE sessions SET status = 'idle'\";\n",
                "conflict.rs:1: update sessions",
            ),
            (
                "continued.rs",
                "let sql = \"SELECT id FROM \\\n     sessions\";\n",
                "continued.rs:1: from sessions",
            ),
        ] {
            let planted = guard.temp_dir("spelling");
            planted.plant(file, text);
            assert_eq!(guard.offenders_under(planted.path()), [reported], "{file}");
        }
    }
}
