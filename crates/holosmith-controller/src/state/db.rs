//! The database the binary opens at startup, and the schema it creates (ADR-0202).
//!
//! `open` is the whole contract: the four pragmas the spec names are set in a fixed order and
//! read back, and a missing or empty database gets the one embedded schema in one transaction.
//! A database recording another schema version is refused before any write, with the sentence
//! [`crate::state::schema::mismatch_sentence`] spells; the file is never deleted. A start on a
//! current database takes no write lock at all, and the schema transaction is SQLite's own write
//! lock, so a second process waits for the first instead of creating the schema twice.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};

use crate::state::events::repository::EventRepository;
use crate::state::recording::ChunkRepository;
use crate::state::schema;
use crate::state::sessions::repository::SessionRepository;

/// The file under `data_root` that holds the schema (item 5).
pub const DATABASE_FILE: &str = "app.db";

/// How long a start waits for another process's schema transaction before it gives up.
pub const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const TABLE_COUNT: &str =
    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'";
const SCHEMA_VERSION_EXISTS: &str =
    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_version'";
const RECORDED_VERSION: &str = "SELECT coalesce(max(version), 0) FROM schema_version";
const RECORD_SCHEMA: &str = "INSERT INTO schema_version (version, applied_at) VALUES (?1, ?2)";

/// What `open` may vary: only the busy timeout, so a test can use 100 ms instead of 5 s.
#[derive(Debug, Clone, Copy)]
pub struct OpenOptions {
    pub busy_timeout: Duration,
}

impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            busy_timeout: DEFAULT_BUSY_TIMEOUT,
        }
    }
}

/// What the database file at a path currently is, read without writing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaState {
    /// There is no file at the path yet.
    Absent,
    /// The file is empty, or has no non-SQLite tables.
    Empty,
    /// The database records this build's schema version.
    Current,
    /// The database records another schema version, or holds tables without a version record.
    Mismatch(u32),
}

/// An open, current database. Held for the process lifetime; the connection stays private, and a
/// handler reaches it only through the `Arc<Mutex<Database>>` ADR-0012 introduced and ADR-0013
/// keeps.
pub struct Database {
    /// The one connection this process has. `sessions` and `events` lend it to their repositories
    /// and nothing else reaches it; a handler gets to it only through the `Arc<Mutex<Database>>`
    /// that ADR-0012 introduced and ADR-0013 keeps.
    connection: Connection,
    path: PathBuf,
}

impl Database {
    /// Open (creating the schema if the database is missing or empty) the database at `path`.
    ///
    /// `now` is the `applied_at` written with the schema version, in unix seconds, passed in so a
    /// test can assert the value rather than race the clock.
    pub fn open(path: &Path, options: OpenOptions, now: i64) -> Result<Self, DbError> {
        let mut connection = Connection::open(path).map_err(sqlite_error_about(path))?;
        connection
            .busy_timeout(options.busy_timeout)
            .map_err(|error| busy_or(path, options.busy_timeout, error))?;
        match inspect(&connection).map_err(|error| busy_or(path, options.busy_timeout, error))? {
            SchemaState::Mismatch(recorded) => Err(DbError::SchemaMismatch {
                path: path.to_path_buf(),
                recorded,
            }),
            SchemaState::Current => {
                configured(&connection, path, options)?;
                Ok(Self {
                    connection,
                    path: path.to_path_buf(),
                })
            }
            SchemaState::Empty | SchemaState::Absent => {
                configured(&connection, path, options)?;
                create_schema(&mut connection, path, options, now)?;
                Ok(Self {
                    connection,
                    path: path.to_path_buf(),
                })
            }
        }
    }

    /// The file this database is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The schema version this binary creates and reports.
    pub fn schema_version(&self) -> u32 {
        schema::SCHEMA_VERSION
    }

    /// Every read and write of a `sessions` row.
    ///
    /// The repository borrows this database's connection, so the connection itself stays private.
    /// A handler reaches it only through the `Arc<Mutex<Database>>` that ADR-0012 introduced and
    /// ADR-0013 keeps.
    pub fn sessions(&self) -> SessionRepository<'_> {
        SessionRepository::new(&self.connection)
    }

    /// Every read and write of an `events` row.
    ///
    /// Like [`Self::sessions`], the repository borrows this database's connection rather than
    /// owning one. The writer thread is the only caller in production: it takes the lock, runs
    /// one `insert_batch`, and releases it before broadcasting (ADR-0013).
    pub fn events(&self) -> EventRepository<'_> {
        EventRepository::new(&self.connection)
    }

    /// Every read and write of a `terminal_chunks` row: one chunk of a session's recorded output (ADR-0140).
    ///
    /// The same borrow as the four above. The recording's writer thread takes it for one insert batch, and a pane's
    /// replay takes it once per page — never across a whole replay.
    pub fn chunks(&self) -> ChunkRepository<'_> {
        ChunkRepository::new(&self.connection)
    }
}

impl fmt::Debug for Database {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Database")
            .field("path", &self.path)
            .field("schema_version", &schema::SCHEMA_VERSION)
            .finish_non_exhaustive()
    }
}

/// Inspect the database at `path` read-only: `doctor`'s question, and the same state `open` decides on.
///
/// A missing file is [`SchemaState::Absent`], a zero-byte file is [`SchemaState::Empty`], and nothing here writes
/// or creates a file. A read-only open of a WAL database needs to be able to create or map its `-shm` file, which
/// is the data root's own directory: `doctor` runs as the user that owns it, and a file it cannot read is the
/// caller's finding to make, not a silent absence.
pub fn schema_state(path: &Path) -> Result<SchemaState, DbError> {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            if metadata.len() == 0 {
                return Ok(SchemaState::Empty);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SchemaState::Absent);
        }
        Err(error) => {
            return Err(DbError::Sqlite {
                path: path.to_path_buf(),
                source: rusqlite::Error::ToSqlConversionFailure(Box::new(error)),
            });
        }
    }
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_error_about(path))?;
    inspect(&connection).map_err(sqlite_error_about(path))
}

/// What the open connection's tables and version record say about the schema.
fn inspect(connection: &Connection) -> rusqlite::Result<SchemaState> {
    let tables: i64 = connection.query_row(TABLE_COUNT, [], |row| row.get(0))?;
    if tables == 0 {
        return Ok(SchemaState::Empty);
    }
    let has_version: i64 = connection.query_row(SCHEMA_VERSION_EXISTS, [], |row| row.get(0))?;
    if has_version == 0 {
        return Ok(SchemaState::Mismatch(0));
    }
    let recorded: u32 = connection.query_row(RECORDED_VERSION, [], |row| row.get(0))?;
    if recorded == schema::SCHEMA_VERSION {
        Ok(SchemaState::Current)
    } else {
        Ok(SchemaState::Mismatch(recorded))
    }
}

/// Why the database could not be opened, or its schema could not be created.
#[derive(Debug)]
pub enum DbError {
    /// A pragma the spec requires is not in force.
    Pragma {
        path: PathBuf,
        pragma: &'static str,
        want: String,
        got: String,
    },
    /// The database records another schema version; the file is left untouched.
    SchemaMismatch { path: PathBuf, recorded: u32 },
    /// The schema batch or its version record failed.
    Schema {
        path: PathBuf,
        source: rusqlite::Error,
    },
    /// Another process held the write lock longer than the busy timeout.
    Busy { path: PathBuf, timeout: Duration },
    /// SQLite refused a statement of our own.
    Sqlite {
        path: PathBuf,
        source: rusqlite::Error,
    },
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pragma {
                path,
                pragma,
                want,
                got,
            } => write!(
                f,
                "cannot set {pragma}={want} on {}: it reports \"{got}\"",
                path.display()
            ),
            Self::SchemaMismatch { path, recorded } => {
                f.write_str(&schema::mismatch_sentence(path, *recorded))
            }
            Self::Schema { path, source } => {
                write!(
                    f,
                    "cannot create the database schema in {}: {source}",
                    path.display()
                )
            }
            Self::Busy { path, timeout } => write!(
                f,
                "cannot open {}: another process holds the database's write lock (database is \
                 locked; gave up after {timeout:?})",
                path.display()
            ),
            Self::Sqlite { path, source } => write!(f, "cannot use {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Schema { source, .. } | Self::Sqlite { source, .. } => Some(source),
            Self::Pragma { .. } | Self::SchemaMismatch { .. } | Self::Busy { .. } => None,
        }
    }
}

/// The `DbError` for a `rusqlite` failure that is neither a lock nor a schema refusal: it names
/// the file it is about.
fn sqlite_error_about(path: &Path) -> impl Fn(rusqlite::Error) -> DbError + '_ {
    move |error| DbError::Sqlite {
        path: path.to_path_buf(),
        source: error,
    }
}

/// A lock is SQLite's own write lock, and the waiter's timeout is the whole story: both the
/// pragma phase and the schema transaction report it as one error, so a second start says what is
/// happening instead of a bare "database is locked".
fn busy_or(path: &Path, timeout: Duration, error: rusqlite::Error) -> DbError {
    if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) {
        return DbError::Busy {
            path: path.to_path_buf(),
            timeout,
        };
    }
    sqlite_error_about(path)(error)
}

/// The measured order, before any transaction: `busy_timeout`, `journal_mode=WAL`,
/// `synchronous=FULL`, `foreign_keys=ON`, then all four read back.
///
/// The WAL conversion comes after the busy timeout because it may need a lock, and it comes
/// before every `BEGIN` because SQLite refuses WAL from inside a transaction without an error.
/// The read-backs are the only way to know the spec's durability settings are actually in
/// force: a filesystem that cannot do WAL answers `"delete"` the same way.
///
/// What each read-back proves is not the same, and the difference is worth stating: `journal_mode`
/// is a property of the file, so `"wal"` is proof the database is in WAL. `synchronous` is
/// per-connection and SQLite's default is already `FULL(2)`, so reading `2` proves the statement
/// ran without an error and the value is now what we asked for — not that SQLite would otherwise
/// have answered anything different. `the_four_pragmas_read_back_on_a_real_file` sets it to `OFF`
/// first for exactly that reason, so its assertion reflects the statement rather than a default.
fn configured(conn: &Connection, path: &Path, options: OpenOptions) -> Result<(), DbError> {
    let failed = |error| busy_or(path, options.busy_timeout, error);
    conn.busy_timeout(options.busy_timeout).map_err(failed)?;
    let journal_mode = set_wal(conn, path, options.busy_timeout)?;
    read_back(path, "journal_mode", "WAL", &journal_mode)?;
    conn.pragma_update(None, "synchronous", "FULL")
        .map_err(sqlite_error_about(path))?;
    conn.pragma_update(None, "foreign_keys", "ON")
        .map_err(sqlite_error_about(path))?;
    // Read back · but read this one for what it is: `synchronous` is per-connection and SQLite's
    // default is already FULL(2), so a `2` here proves the statement ran without an error and
    // the value is now what was asked for. Only `journal_mode` above is proof of a property of
    // the file; the test that makes *this* assertion falsifiable sets OFF first (see above).
    let synchronous: i64 = conn
        .pragma_query_value(None, "synchronous", |row| row.get(0))
        .map_err(sqlite_error_about(path))?;
    read_back(path, "synchronous", "2", &synchronous.to_string())?;
    let foreign_keys: i64 = conn
        .pragma_query_value(None, "foreign_keys", |row| row.get(0))
        .map_err(sqlite_error_about(path))?;
    read_back(path, "foreign_keys", "1", &foreign_keys.to_string())?;
    let busy_timeout: i64 = conn
        .pragma_query_value(None, "busy_timeout", |row| row.get(0))
        .map_err(sqlite_error_about(path))?;
    read_back(
        path,
        "busy_timeout",
        &options.busy_timeout.as_millis().to_string(),
        &busy_timeout.to_string(),
    )
}

/// Set `journal_mode=WAL`, retrying while another connection holds the database.
///
/// Changing the journal mode takes an exclusive lock, and SQLite answers `SQLITE_BUSY` immediately
/// when another connection is using the file rather than waiting out `busy_timeout`. Two starts on a
/// fresh database race here, so this waits up to the same timeout before reporting the lock; once the
/// other connection has converted the file, the retry reads `wal` and succeeds.
fn set_wal(conn: &Connection, path: &Path, timeout: Duration) -> Result<String, DbError> {
    let start = Instant::now();
    loop {
        match conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0)) {
            Ok(mode) => return Ok(mode),
            Err(error) if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
                let elapsed = start.elapsed();
                if timeout.is_zero() || elapsed >= timeout {
                    return Err(DbError::Busy {
                        path: path.to_path_buf(),
                        timeout,
                    });
                }
                std::thread::sleep(Duration::from_millis(10).min(timeout - elapsed));
            }
            Err(error) => return Err(busy_or(path, timeout, error)),
        }
    }
}

/// Fail the start, naming the pragma and the value it received.
fn read_back(path: &Path, pragma: &'static str, want: &str, got: &str) -> Result<(), DbError> {
    if got.eq_ignore_ascii_case(want) {
        return Ok(());
    }
    Err(DbError::Pragma {
        path: path.to_path_buf(),
        pragma,
        want: want.to_string(),
        got: got.to_string(),
    })
}

/// Create the current schema and record its version, in **one** transaction.
///
/// `BEGIN IMMEDIATE` and the re-read of the state *inside* it mean a process that waited for
/// another process's schema creation finds it already current and writes nothing.
fn create_schema(
    conn: &mut Connection,
    path: &Path,
    options: OpenOptions,
    now: i64,
) -> Result<(), DbError> {
    let transaction = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| busy_or(path, options.busy_timeout, error))?;
    match inspect(&transaction).map_err(|error| busy_or(path, options.busy_timeout, error))? {
        SchemaState::Current => return Ok(()),
        SchemaState::Mismatch(recorded) => {
            return Err(DbError::SchemaMismatch {
                path: path.to_path_buf(),
                recorded,
            });
        }
        SchemaState::Empty | SchemaState::Absent => {}
    }
    let schema_error = |error| DbError::Schema {
        path: path.to_path_buf(),
        source: error,
    };
    transaction
        .execute_batch(schema::SCHEMA_SQL)
        .map_err(schema_error)?;
    transaction
        .execute(RECORD_SCHEMA, params![schema::SCHEMA_VERSION, now])
        .map_err(schema_error)?;
    transaction.commit().map_err(sqlite_error_about(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary database file that removes itself, so the tests leave nothing in `/tmp`.
    struct TempPath(PathBuf);

    impl TempPath {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("holosmith-db-{label}-{}.db", std::process::id()));
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
            }
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempPath {
        fn drop(&mut self) {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
            }
        }
    }

    #[test]
    fn the_four_pragmas_read_back_on_a_real_file() {
        // WAL cannot be proved on `:memory:` (it answers "memory"), so every pragma assertion
        // needs a temporary file.
        let file = TempPath::new("pragmas");
        let conn = Connection::open(file.path()).expect("a temporary database opens");
        // `synchronous` needs a value to move *from* before a read-back of 2 is a proof: it is
        // per-connection and SQLite's default is already FULL(2), so `configured` doing nothing
        // would still leave 2 here. OFF first makes the assertion below falsifiable.
        conn.pragma_update(None, "synchronous", "OFF")
            .expect("synchronous is settable");
        let off: i64 = conn
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .expect("synchronous answers");
        assert_eq!(off, 0, "the scratch connection did not take OFF");
        configured(
            &conn,
            file.path(),
            OpenOptions {
                busy_timeout: Duration::from_millis(250),
            },
        )
        .expect("the pragmas are settable on a temporary file");
        let journal_mode: String = conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .expect("journal_mode answers");
        assert_eq!(journal_mode, "wal");
        let synchronous: i64 = conn
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .expect("synchronous answers");
        assert_eq!(
            synchronous, 2,
            "the read-back answered {synchronous} after it answered 0: the configured \
             synchronous did not take"
        );
        let foreign_keys: i64 = conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .expect("foreign_keys answers");
        assert_eq!(foreign_keys, 1);
        let busy_timeout: i64 = conn
            .pragma_query_value(None, "busy_timeout", |row| row.get(0))
            .expect("busy_timeout answers");
        assert_eq!(busy_timeout, 250);
    }

    #[test]
    fn schema_state_reports_absent_empty_current_and_mismatch_without_writes() {
        let file = TempPath::new("schema-state");
        assert_eq!(
            schema_state(file.path()).expect("a missing file is not an error"),
            SchemaState::Absent,
            "a machine that never served has no database"
        );
        std::fs::write(file.path(), "").expect("an empty file is writable");
        assert_eq!(
            schema_state(file.path()).expect("an empty file is readable"),
            SchemaState::Empty
        );

        let database = Database::open(file.path(), OpenOptions::default(), 1_760_000_000)
            .expect("the scratch database opens");
        assert_eq!(database.schema_version(), schema::SCHEMA_VERSION);
        drop(database);
        assert_eq!(
            schema_state(file.path()).expect("the file is readable"),
            SchemaState::Current
        );

        let conn = Connection::open(file.path()).expect("the scratch database reopens");
        conn.execute("DELETE FROM schema_version", [])
            .expect("the version row is deletable");
        conn.execute(RECORD_SCHEMA, params![99, 0])
            .expect("the future row is writable");
        drop(conn);
        assert_eq!(
            schema_state(file.path()).expect("the file is readable"),
            SchemaState::Mismatch(99)
        );
        let conn = Connection::open(file.path()).expect("the scratch database reopens");
        let recorded: u32 = conn
            .query_row(RECORDED_VERSION, [], |row| row.get(0))
            .expect("the recorded version is readable");
        assert_eq!(recorded, 99, "reading the state changed the file");
    }

    #[test]
    fn a_pragma_that_did_not_take_fails_the_start_naming_it() {
        // An in-memory database answers "memory" to `journal_mode=WAL`: the refusal is the
        // guard that the read-back exists for.
        let conn = Connection::open_in_memory().expect("an in-memory database opens");
        let error = configured(&conn, Path::new(":memory:"), OpenOptions::default())
            .expect_err("an in-memory database cannot be in WAL");
        assert!(
            matches!(
                error,
                DbError::Pragma {
                    pragma: "journal_mode",
                    ..
                }
            ),
            "expected a pragma error, got {error}"
        );
        assert_eq!(
            error.to_string(),
            "cannot set journal_mode=WAL on :memory:: it reports \"memory\""
        );
    }
}
