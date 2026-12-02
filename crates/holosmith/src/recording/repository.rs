//! Every statement that reads or writes a `terminal_chunks` row.
//!
//! The repository borrows the open `Database`'s connection, exactly as `events` and `sessions` do, and this file is
//! the only one with a `terminal_chunks` statement. A test below walks `src/**` and fails if one appears anywhere
//! else — and, because the chunk counter lives on `sessions`, that guard also proves the bump is not written here: it
//! is `SessionRepository::bump_last_chunk_seq`, run inside this file's transaction, so each repository still owns its
//! own table (ADR-0013's rule, applied to the second stream ADR-0140 adds).

use rusqlite::{Connection, Row, params};

use super::RecordError;
use crate::sessions::repository::SessionRepository;

/// One recorded chunk: a row of `terminal_chunks`, with the seq the writer gave it.
///
/// `bytes` is the terminal's output as the reader saw it, escape sequences and all: it is not text, and nothing in
/// this crate interprets it (ADR-0140).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub session_id: String,
    /// Strictly increasing per session, and contiguous today: the counter never rewinds, and a chunk whose session
    /// went before its commit is dropped without bumping it, so it consumes no seq. A gap would cost nothing — a
    /// replay is a keyset scan, not a walk by one — but nothing here produces one.
    pub seq: i64,
    pub bytes: Vec<u8>,
    /// Unix seconds, supplied by the producer rather than read by the writer, so a test asserts the value it wrote.
    pub created_at: i64,
}

/// What a producer appends: one chunk without its seq, which only the writer can assign.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewChunk {
    pub session_id: String,
    pub bytes: Vec<u8>,
    pub created_at: i64,
}

/// One row. `seq` was assigned by `bump_last_chunk_seq` inside this same transaction, so the row and the counter
/// commit together.
const INSERT: &str =
    "INSERT INTO terminal_chunks (session_id, seq, bytes, created_at) VALUES (?1, ?2, ?3, ?4)";

/// One page of a replay: the rows after `?2`, in seq order, keyset-style.
///
/// `seq > ?2` rather than an offset, because a replay is read while the writer is still appending: a page must be
/// "the next rows" and not "rows 40 to 79", and a seq is strictly increasing by construction. The composite primary
/// key is the index this reads.
const SELECT_AFTER: &str = "SELECT session_id, seq, bytes, created_at FROM terminal_chunks \
     WHERE session_id = ?1 AND seq > ?2 ORDER BY seq ASC LIMIT ?3";

/// When one session's terminal last recorded a chunk, or no row at all.
///
/// **The highest seq, not `MAX(created_at)`**, because the two answers are the same value and only one of them is
/// cheap: a seq is assigned inside the writer's transaction in the order the producer queued the chunks, so the row
/// with the highest seq is the one recorded last, and it is a seek down the composite primary key. `MAX(created_at)`
/// would read every row the session ever recorded on a question the idle stop asks once per tick per candidate.
const SELECT_LAST: &str =
    "SELECT created_at FROM terminal_chunks WHERE session_id = ?1 ORDER BY seq DESC LIMIT 1";

/// Every chunk of one session: the delete flow's half of removing it.
const DELETE_SESSION: &str = "DELETE FROM terminal_chunks WHERE session_id = ?1";

/// The only way to read or write a `terminal_chunks` row. Obtained from `Database::chunks`.
pub struct ChunkRepository<'a> {
    connection: &'a Connection,
}

impl<'a> ChunkRepository<'a> {
    /// Borrow `connection`. `pub(crate)` rather than `pub`, so `Database::chunks` is the only way a caller gets one.
    pub(crate) fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    /// Insert `chunks` in **one** transaction and answer the seq it assigned each of them, **in the order it was
    /// given them**: `Some(seq)` for a row that committed and `None` for a chunk whose session had gone.
    ///
    /// For each chunk the session's chunk counter is bumped and read back, so the seq is `last_chunk_seq + 1` and
    /// never `MAX(seq) + 1`. **One row per chunk**: the batch shares a transaction and nothing else, because two
    /// chunks of a terminal's bytes are not a value that folds.
    ///
    /// **A chunk whose session has gone is dropped, and the rest of the batch still commits**, for the reason
    /// [`crate::events::EventRepository::insert_batch`] gives: a delete can remove the row between a producer's read
    /// and this commit, and a chunk with no counter to bump is unrepresentable rather than an error — refusing the
    /// batch would also drop every other session's chunk in the same window. The bump is an `UPDATE … RETURNING`
    /// against a row that is gone, so a dropped chunk consumes no seq and the session's stream stays contiguous. The
    /// answer is parallel to the input rather than a shorter list, because the producer waits on its **own** chunk's
    /// seq and a list that skipped a dropped row would pair every later answer with the wrong waiter.
    ///
    /// `pub(crate)` because the recording's writer thread is the only caller: a second caller could assign a seq
    /// outside the one writer, which is what "exactly one writer assigns seq" forbids (ADR-0140, after ADR-0013).
    pub(crate) fn insert_batch(
        &self,
        chunks: &[NewChunk],
    ) -> Result<Vec<Option<i64>>, RecordError> {
        let sqlite = |error| RecordError::new(format!("insert_batch: {error}"));
        // `unchecked_transaction` because the repository borrows the database's one connection and cannot take
        // `&mut` without handing the connection out. The writer holds the database's mutex across this call, so
        // nothing else in the process is writing.
        let transaction = self.connection.unchecked_transaction().map_err(sqlite)?;
        let sessions = SessionRepository::new(&transaction);
        let mut assigned = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            let Some(seq) = sessions
                .bump_last_chunk_seq(&chunk.session_id)
                .map_err(|error| RecordError::new(format!("insert_batch: {error}")))?
            else {
                // The session was removed under this chunk: nothing can carry its seq, so it is dropped.
                // `debug`, not `warn`: this is an ordinary race with a delete, not a producer bug.
                tracing::debug!(
                    target: "holosmith::recording",
                    session = %chunk.session_id,
                    "a chunk was dropped because its session is gone"
                );
                assigned.push(None);
                continue;
            };
            transaction
                .execute(
                    INSERT,
                    params![chunk.session_id, seq, chunk.bytes, chunk.created_at],
                )
                .map_err(sqlite)?;
            assigned.push(Some(seq));
        }
        transaction.commit().map_err(sqlite)?;
        Ok(assigned)
    }

    /// Up to `limit` chunks of one session, after `seq`, in seq order — one page of a replay.
    ///
    /// The cursor is exclusive and the read is a keyset page, so a page stays stable while the writer appends: a
    /// chunk committed after this read has a seq above every row the page could hold.
    pub fn read_after(
        &self,
        session_id: &str,
        seq: i64,
        limit: u32,
    ) -> Result<Vec<Chunk>, super::RepoError> {
        let sqlite = |error| super::RepoError::new("read_after", error);
        let mut statement = self.connection.prepare(SELECT_AFTER).map_err(sqlite)?;
        let rows = statement
            .query_map(params![session_id, seq, limit], row_to_chunk)
            .map_err(sqlite)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sqlite)
    }

    /// When `session_id`'s terminal last recorded a chunk, in unix seconds, or `None` when it has recorded nothing.
    ///
    /// What the idle stop's quiet rule reads (ADR-0141): a session whose terminal is still producing output is a
    /// session somebody's work is happening in, whatever its row says.
    pub fn last_recorded_at(&self, session_id: &str) -> Result<Option<i64>, super::RepoError> {
        let sqlite = |error| super::RepoError::new("last_recorded_at", error);
        let mut statement = self.connection.prepare(SELECT_LAST).map_err(sqlite)?;
        let mut rows = statement
            .query_map([session_id], |row| row.get::<_, i64>("created_at"))
            .map_err(sqlite)?;
        match rows.next() {
            Some(row) => row.map(Some).map_err(sqlite),
            None => Ok(None),
        }
    }

    /// Delete every chunk of one session, inside the caller's transaction.
    ///
    /// One statement and no transaction of its own: the delete flow removes the chunks and the session row together,
    /// so the transaction is [`SessionRepository::remove`]'s. It answers SQLite's own error rather than this
    /// module's for that reason — the operation the caller reports is the removal, and this statement has exactly
    /// one way to fail.
    pub(crate) fn delete_session_chunks(&self, session_id: &str) -> Result<usize, rusqlite::Error> {
        self.connection.execute(DELETE_SESSION, [session_id])
    }
}

/// One row. Every column is `NOT NULL`, so the mapper cannot fail on a value.
fn row_to_chunk(row: &Row<'_>) -> rusqlite::Result<Chunk> {
    Ok(Chunk {
        session_id: row.get("session_id")?,
        seq: row.get("seq")?,
        bytes: row.get("bytes")?,
        created_at: row.get("created_at")?,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::db::{OpenOptions, apply_pending};
    use crate::schema;
    use crate::sessions::{NewSession, Session};
    use crate::sql::guard::Guard;

    /// The `created_at` these tests write, so a timestamp is asserted rather than raced.
    const NOW: i64 = 1_760_000_000;
    /// The one file allowed to name the table in a statement.
    const REPOSITORY: &str = "recording/repository.rs";

    /// The spellings a chunk statement can take, longest first so `DELETE FROM terminal_chunks` is reported as
    /// itself rather than as `FROM terminal_chunks`.
    const STATEMENTS: [&str; 4] = [
        "delete from terminal_chunks",
        "from terminal_chunks",
        "into terminal_chunks",
        "update terminal_chunks",
    ];

    /// This table's SQL-location guard: the walk and the matcher are shared with every other repository that has
    /// one (`crate::sql::guard`), so the two cannot drift or collide.
    fn guard() -> Guard {
        Guard::new("terminal_chunks", REPOSITORY, &STATEMENTS)
    }

    /// A migrated in-memory database, so a test reaches this repository without a writer.
    fn database() -> Connection {
        let mut connection = Connection::open_in_memory().expect("an in-memory database opens");
        let migrations = schema::embedded().expect("the embedded migrations are usable");
        apply_pending(
            &mut connection,
            Path::new(":memory:"),
            &migrations,
            OpenOptions::default(),
            NOW,
        )
        .expect("a fresh in-memory database migrates");
        connection
    }

    fn create_session(connection: &Connection, client_key: &str) -> Session {
        SessionRepository::new(connection)
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: Some(client_key.to_string()),
                    base_commit: None,
                },
                NOW,
            )
            .expect("a session is created")
    }

    fn chunk(session: &Session, bytes: &[u8]) -> NewChunk {
        NewChunk {
            session_id: session.id.clone(),
            bytes: bytes.to_vec(),
            created_at: NOW,
        }
    }

    #[test]
    fn no_terminal_chunk_sql_outside_the_repository() {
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
            "a terminal_chunks statement lives outside src/{REPOSITORY}, which owns every read and write of the \
             table: {offenders:?}"
        );
    }

    #[test]
    fn the_guard_fires_on_a_planted_statement() {
        // The guard above passes over today's tree, so this one plants a tree where it must fire.
        let planted = guard().temp_dir("planted");
        planted.plant(
            "planted.rs",
            "let sql = \"SELECT bytes FROM terminal_chunks\";\n",
        );
        planted.plant("harmless.rs", "let chunks = 1;\n");
        planted.plant(
            "suffix.rs",
            "let sql = \"SELECT * FROM terminal_chunks_notes\";\n",
        );
        assert_eq!(
            guard().offenders_under(planted.path()),
            ["planted.rs:1: from terminal_chunks"]
        );
    }

    #[test]
    fn a_batch_is_one_row_per_chunk_with_a_strictly_increasing_seq() {
        // The rule the events table keeps and this one inherits: the seq comes from the session's counter, so it is
        // `last + 1` every time, and a batch is many rows with many seqs rather than one merged row.
        let connection = database();
        let session = create_session(&connection, "chunks");
        let repository = ChunkRepository::new(&connection);
        let assigned = repository
            .insert_batch(&[
                chunk(&session, b"one"),
                chunk(&session, b"two"),
                chunk(&session, b""),
            ])
            .expect("the batch is inserted");
        assert_eq!(assigned, [Some(1), Some(2), Some(3)]);
        let page = repository.read_after(&session.id, 0, 10).expect("the page");
        assert_eq!(
            page.iter()
                .map(|chunk| (chunk.seq, chunk.bytes.clone()))
                .collect::<Vec<(i64, Vec<u8>)>>(),
            [(1, b"one".to_vec()), (2, b"two".to_vec()), (3, Vec::new())]
        );
        // The next batch continues the counter rather than restarting it.
        assert_eq!(
            repository
                .insert_batch(&[chunk(&session, b"four")])
                .expect("the second batch is inserted"),
            [Some(4)]
        );
    }

    #[test]
    fn a_page_is_the_rows_after_the_cursor_in_order() {
        let connection = database();
        let session = create_session(&connection, "page");
        let repository = ChunkRepository::new(&connection);
        repository
            .insert_batch(&[
                chunk(&session, b"a"),
                chunk(&session, b"b"),
                chunk(&session, b"c"),
                chunk(&session, b"d"),
            ])
            .expect("the batch is inserted");

        let page = repository.read_after(&session.id, 0, 2).expect("the page");
        assert_eq!(
            page.iter().map(|chunk| chunk.seq).collect::<Vec<i64>>(),
            [1, 2]
        );
        let next = repository
            .read_after(&session.id, 2, 2)
            .expect("the next page");
        assert_eq!(
            next.iter().map(|chunk| chunk.seq).collect::<Vec<i64>>(),
            [3, 4]
        );
        assert!(
            repository
                .read_after(&session.id, 4, 2)
                .expect("the page")
                .is_empty(),
            "a cursor at the newest row answered a page"
        );
    }

    #[test]
    fn the_last_recorded_at_is_the_newest_chunk_and_no_chunk_is_none() {
        // The idle stop's quiet rule reads this one value (ADR-0141), so both of its answers are pinned: a session
        // with a recording answered by the row the writer assigned the highest seq, and a session with none answered
        // by nothing rather than by a made-up instant.
        let connection = database();
        let session = create_session(&connection, "last");
        let silent = create_session(&connection, "silent");
        let repository = ChunkRepository::new(&connection);
        assert_eq!(
            repository
                .last_recorded_at(&silent.id)
                .expect("the read answers"),
            None,
            "a session that recorded nothing answered a timestamp"
        );
        repository
            .insert_batch(&[
                NewChunk {
                    session_id: session.id.clone(),
                    bytes: b"old".to_vec(),
                    created_at: NOW - 600,
                },
                NewChunk {
                    session_id: session.id.clone(),
                    bytes: b"new".to_vec(),
                    created_at: NOW - 5,
                },
            ])
            .expect("the batch is inserted");
        assert_eq!(
            repository
                .last_recorded_at(&session.id)
                .expect("the read answers"),
            Some(NOW - 5),
            "the answer is not the row the writer recorded last"
        );
    }

    #[test]
    fn a_chunk_for_a_gone_session_is_dropped_and_the_rest_of_the_batch_commits() {
        let connection = database();
        let kept = create_session(&connection, "kept");
        let gone = create_session(&connection, "gone");
        let repository = ChunkRepository::new(&connection);
        assert!(
            SessionRepository::new(&connection)
                .remove(&gone.id)
                .expect("the row is removed"),
            "the session was there to remove"
        );

        let assigned = repository
            .insert_batch(&[
                chunk(&gone, b"lost"),
                chunk(&kept, b"kept"),
                chunk(&gone, b"lost"),
            ])
            .expect("the batch commits");
        assert_eq!(
            assigned,
            [None, Some(1), None],
            "only the live session's chunk got a seq, and the answer stayed parallel to the batch"
        );
        assert!(
            repository
                .read_after(&gone.id, 0, 10)
                .expect("the read answers")
                .is_empty(),
            "a removed session has no chunks"
        );
    }

    #[test]
    fn removing_a_session_removes_its_chunks_in_the_same_transaction() {
        // "Kept until the session is deleted" is true by construction: the rows go with the row that names them, in
        // the one transaction `SessionRepository::remove` runs.
        let connection = database();
        let session = create_session(&connection, "delete");
        let repository = ChunkRepository::new(&connection);
        repository
            .insert_batch(&[chunk(&session, b"screen")])
            .expect("the batch is inserted");
        assert!(
            SessionRepository::new(&connection)
                .remove(&session.id)
                .expect("the row is removed")
        );
        assert!(
            repository
                .read_after(&session.id, 0, 10)
                .expect("the read answers")
                .is_empty(),
            "the delete left the session's chunks behind"
        );
    }
}
