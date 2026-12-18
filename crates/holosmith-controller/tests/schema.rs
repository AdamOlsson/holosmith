//! The database's one embedded schema and its refusal on a recorded version mismatch (ADR-0202).
//!
//! Every test drives the public path — `Database::open` and `schema_state` — against a temporary
//! file, because WAL cannot be proved on `:memory:`.

use std::path::Path;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use rusqlite::{Connection, params};

use holosmith_controller::state::db::{
    self, DATABASE_FILE, Database, DbError, OpenOptions, SchemaState,
};
use holosmith_controller::state::schema::{self, SCHEMA_SQL, SCHEMA_VERSION};

mod support;
use support::TempDir;

/// The `applied_at` these tests write, so the value can be asserted rather than raced.
const NOW: i64 = 1_760_000_000;

fn table_names(path: &Path) -> Vec<String> {
    let connection = Connection::open(path).expect("the database is readable");
    let mut statement = connection
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
             ORDER BY name",
        )
        .expect("sqlite_master is readable");
    statement
        .query_map([], |row| row.get(0))
        .expect("the table query runs")
        .collect::<Result<Vec<String>, _>>()
        .expect("every table name reads")
}

fn named_index_names(path: &Path) -> Vec<String> {
    let connection = Connection::open(path).expect("the database is readable");
    let mut statement = connection
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND name NOT LIKE 'sqlite_%' \
             ORDER BY name",
        )
        .expect("sqlite_master is readable");
    statement
        .query_map([], |row| row.get(0))
        .expect("the index query runs")
        .collect::<Result<Vec<String>, _>>()
        .expect("every index name reads")
}

fn recorded(path: &Path) -> Vec<(u32, i64)> {
    let connection = Connection::open(path).expect("the database is readable");
    let mut statement = connection
        .prepare("SELECT version, applied_at FROM schema_version ORDER BY version")
        .expect("schema_version is readable");
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("the version query runs")
        .collect::<Result<Vec<(u32, i64)>, _>>()
        .expect("every version row reads")
}

fn marker_rows(path: &Path) -> Vec<String> {
    let connection = Connection::open(path).expect("the database is readable");
    let mut statement = connection
        .prepare("SELECT body FROM marker ORDER BY id")
        .expect("marker is readable");
    statement
        .query_map([], |row| row.get(0))
        .expect("the marker query runs")
        .collect::<Result<Vec<String>, _>>()
        .expect("every marker row reads")
}

fn pragma_string(path: &Path, name: &str) -> String {
    Connection::open(path)
        .expect("the database is readable")
        .pragma_query_value(None, name, |row| row.get(0))
        .expect("the pragma answers")
}

/// A foreign-looking database that records `version` and holds one marker row.
fn seed_with_schema_version(path: &Path, version: u32) {
    let connection = Connection::open(path).expect("the seeded database opens");
    connection
        .execute_batch(
            "PRAGMA journal_mode = WAL;\n\
             CREATE TABLE schema_version (\n\
                 version    INTEGER PRIMARY KEY,\n\
                 applied_at INTEGER NOT NULL\n\
             );\n\
             CREATE TABLE marker (id INTEGER PRIMARY KEY, body TEXT NOT NULL);",
        )
        .expect("the seeded tables are creatable");
    connection
        .execute(
            "INSERT INTO schema_version (version, applied_at) VALUES (?1, ?2)",
            params![version, 1_i64],
        )
        .expect("the seeded version row is written");
    connection
        .execute("INSERT INTO marker (id, body) VALUES (1, 'untouched')", [])
        .expect("the marker row is written");
}

#[test]
fn missing_database_creates_schema_and_records_version_in_one_transaction() {
    let dir = TempDir::new("schema-missing");
    let path = dir.database();
    assert!(!path.exists(), "the scratch database already exists");

    let database =
        Database::open(&path, OpenOptions::default(), NOW).expect("a fresh database opens");
    assert_eq!(database.path(), path);
    assert_eq!(database.schema_version(), 11);
    assert_eq!(database.schema_version(), SCHEMA_VERSION);
    assert!(path.is_file(), "app.db was not created");
    drop(database);

    assert_eq!(
        table_names(&path),
        ["events", "schema_version", "sessions", "terminal_chunks"],
        "the fresh database is not the current table set"
    );
    let indexes = named_index_names(&path);
    for index in ["sessions_status", "sessions_last_active"] {
        assert!(indexes.contains(&index.to_string()), "missing {index}");
    }
    assert_eq!(
        recorded(&path),
        vec![(SCHEMA_VERSION, NOW)],
        "the schema version was not recorded with its creation time"
    );
    assert_eq!(pragma_string(&path, "journal_mode"), "wal");
}

#[test]
fn empty_database_file_is_initialized_like_a_missing_one() {
    let dir = TempDir::new("schema-empty");

    let zero_byte = dir.file("zero-byte.db");
    std::fs::write(&zero_byte, "").expect("the empty file is writable");
    assert_eq!(
        db::schema_state(&zero_byte).expect("an empty file has a state"),
        SchemaState::Empty
    );
    drop(
        Database::open(&zero_byte, OpenOptions::default(), NOW)
            .expect("a zero-byte database is initialized"),
    );
    assert_eq!(
        table_names(&zero_byte),
        ["events", "schema_version", "sessions", "terminal_chunks"]
    );
    assert_eq!(recorded(&zero_byte), vec![(SCHEMA_VERSION, NOW)]);

    let empty_sqlite = dir.file("empty-sqlite.db");
    let connection = Connection::open(&empty_sqlite).expect("an empty SQLite database opens");
    connection
        .pragma_update(None, "user_version", 1)
        .expect("the empty SQLite database takes a header write");
    drop(connection);
    assert!(
        std::fs::metadata(&empty_sqlite)
            .expect("the empty SQLite database has metadata")
            .len()
            > 0,
        "the empty SQLite database has a non-zero length"
    );
    assert_eq!(
        db::schema_state(&empty_sqlite).expect("an empty SQLite database has a state"),
        SchemaState::Empty
    );
    drop(
        Database::open(&empty_sqlite, OpenOptions::default(), NOW)
            .expect("an empty SQLite database is initialized"),
    );
    assert_eq!(
        table_names(&empty_sqlite),
        ["events", "schema_version", "sessions", "terminal_chunks"]
    );
    assert_eq!(recorded(&empty_sqlite), vec![(SCHEMA_VERSION, NOW)]);
}

#[test]
fn matching_version_opens_without_rewriting_the_record() {
    let dir = TempDir::new("schema-current");
    let path = dir.database();
    drop(Database::open(&path, OpenOptions::default(), NOW).expect("the first start opens"));
    let second =
        Database::open(&path, OpenOptions::default(), NOW + 60).expect("a current database opens");
    assert_eq!(second.schema_version(), SCHEMA_VERSION);
    drop(second);
    assert_eq!(
        recorded(&path),
        vec![(SCHEMA_VERSION, NOW)],
        "the second start rewrote the version record"
    );

    // A current database takes no write lock at all: a zero busy timeout is the proof there is
    // no waiting.
    let holder = Connection::open(&path).expect("the holder opens");
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("the holder takes the write lock");
    let database = Database::open(
        &path,
        OpenOptions {
            busy_timeout: Duration::ZERO,
        },
        NOW + 120,
    )
    .expect("a current database opens without the write lock");
    assert_eq!(database.schema_version(), SCHEMA_VERSION);
}

#[test]
fn older_recorded_version_refuses_before_writes_with_the_exact_sentence() {
    let dir = TempDir::new("schema-older");
    let path = dir.database();
    let older = SCHEMA_VERSION - 1;
    seed_with_schema_version(&path, older);
    let tables_before = table_names(&path);
    let rows_before = recorded(&path);
    let marker_before = marker_rows(&path);

    let error =
        Database::open(&path, OpenOptions::default(), NOW).expect_err("an older schema is refused");
    match &error {
        DbError::SchemaMismatch {
            path: reported,
            recorded,
        } => {
            assert_eq!(reported, &path);
            assert_eq!(*recorded, older);
        }
        other => panic!("expected a schema mismatch, got {other}"),
    }
    assert_eq!(
        error.to_string(),
        schema::mismatch_sentence(&path, older),
        "the refusal sentence drifted from the one spelling"
    );
    let sentence = error.to_string();
    let data_directory = path.parent().expect("a database path has a parent");
    assert!(
        sentence.contains(&path.display().to_string()),
        "the sentence does not name the database: {sentence}"
    );
    assert!(
        sentence.contains(&data_directory.display().to_string()),
        "the sentence does not name the data directory: {sentence}"
    );
    assert!(
        sentence.contains("does not migrate old databases"),
        "{sentence}"
    );
    assert!(
        sentence.contains("delete and recreate the data directory"),
        "{sentence}"
    );

    assert!(path.exists(), "the mismatched file was deleted");
    assert_eq!(table_names(&path), tables_before, "the file was rewritten");
    assert_eq!(recorded(&path), rows_before, "the version record changed");
    assert_eq!(marker_rows(&path), marker_before, "the marker row changed");
    assert!(
        !table_names(&path).contains(&"sessions".to_string()),
        "the schema was created over the mismatched database"
    );
}

#[test]
fn newer_recorded_version_refuses_before_writes_with_the_exact_sentence() {
    let dir = TempDir::new("schema-newer");
    let path = dir.database();
    let newer = SCHEMA_VERSION + 1;
    seed_with_schema_version(&path, newer);
    let tables_before = table_names(&path);
    let rows_before = recorded(&path);
    let marker_before = marker_rows(&path);

    let error =
        Database::open(&path, OpenOptions::default(), NOW).expect_err("a newer schema is refused");
    match &error {
        DbError::SchemaMismatch {
            path: reported,
            recorded,
        } => {
            assert_eq!(reported, &path);
            assert_eq!(*recorded, newer);
        }
        other => panic!("expected a schema mismatch, got {other}"),
    }
    assert_eq!(error.to_string(), schema::mismatch_sentence(&path, newer));
    assert!(path.exists(), "the mismatched file was deleted");
    assert_eq!(table_names(&path), tables_before, "the file was rewritten");
    assert_eq!(recorded(&path), rows_before, "the version record changed");
    assert_eq!(marker_rows(&path), marker_before, "the marker row changed");
}

#[test]
fn non_empty_database_without_schema_version_is_refused_not_overwritten() {
    let dir = TempDir::new("schema-foreign");
    let path = dir.database();
    {
        let connection = Connection::open(&path).expect("the seeded database opens");
        connection
            .execute_batch(
                "PRAGMA journal_mode = WAL;\n\
                 CREATE TABLE marker (id INTEGER PRIMARY KEY, body TEXT NOT NULL);\n\
                 INSERT INTO marker (id, body) VALUES (1, 'untouched');",
            )
            .expect("the marker table is creatable");
    }
    let tables_before = table_names(&path);
    let marker_before = marker_rows(&path);

    let error = Database::open(&path, OpenOptions::default(), NOW)
        .expect_err("foreign tables without a version record are refused");
    match &error {
        DbError::SchemaMismatch { recorded, .. } => assert_eq!(*recorded, 0),
        other => panic!("expected a schema mismatch, got {other}"),
    }
    assert_eq!(error.to_string(), schema::mismatch_sentence(&path, 0));
    assert_eq!(table_names(&path), tables_before, "the file was rewritten");
    assert_eq!(marker_rows(&path), marker_before, "the marker row changed");
}

#[test]
fn schema_constant_is_eleven_and_agrees_with_schema_sql() {
    assert_eq!(SCHEMA_VERSION, 11);
    let dir = TempDir::new("schema-constant");
    let path = dir.database();
    drop(Database::open(&path, OpenOptions::default(), NOW).expect("a fresh database opens"));
    assert_eq!(recorded(&path), vec![(SCHEMA_VERSION, NOW)]);

    for table in ["schema_version", "sessions", "events", "terminal_chunks"] {
        assert!(
            SCHEMA_SQL.contains(&format!("CREATE TABLE {table}")),
            "schema.sql does not create {table}"
        );
    }
    for removed in ["hosts", "push_subscriptions"] {
        assert!(
            !SCHEMA_SQL.contains(&format!("CREATE TABLE {removed}")),
            "schema.sql still creates {removed}"
        );
    }
}

#[test]
fn concurrent_open_of_missing_database_creates_one_schema() {
    let dir = TempDir::new("schema-concurrent");
    let path = dir.database();
    let barrier = Arc::new(Barrier::new(2));

    let handles: Vec<_> = (0..2)
        .map(|_| {
            let path = path.clone();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                let database = Database::open(&path, OpenOptions::default(), NOW)?;
                let version = database.schema_version();
                Ok::<u32, DbError>(version)
            })
        })
        .collect();
    for handle in handles {
        let version = handle
            .join()
            .expect("the opening thread finishes")
            .expect("one concurrent opener failed");
        assert_eq!(version, SCHEMA_VERSION);
    }

    assert_eq!(
        table_names(&path),
        ["events", "schema_version", "sessions", "terminal_chunks"]
    );
    assert_eq!(
        recorded(&path),
        vec![(SCHEMA_VERSION, NOW)],
        "two starts recorded the schema twice"
    );
}

#[test]
fn a_write_lock_held_while_pragmas_run_is_busy() {
    let dir = TempDir::new("schema-busy-pragma");
    let path = dir.database();
    let holder = Connection::open(&path).expect("the holder opens");
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("the holder takes the write lock");

    let error = Database::open(
        &path,
        OpenOptions {
            busy_timeout: Duration::ZERO,
        },
        NOW,
    )
    .expect_err("the pragma phase cannot convert a database another connection holds");
    assert!(matches!(error, DbError::Busy { .. }), "got {error}");
    assert!(
        error
            .to_string()
            .contains("another process holds the database's write lock"),
        "{error}"
    );
}

#[test]
fn an_exclusive_lock_at_open_is_busy_not_sqlite() {
    let dir = TempDir::new("schema-open-busy");
    let path = dir.database();
    let holder = Connection::open(&path).expect("the holder opens");
    holder
        .execute_batch("CREATE TABLE marker (id INTEGER PRIMARY KEY); BEGIN EXCLUSIVE;")
        .expect("the holder takes an exclusive lock");

    let error = Database::open(
        &path,
        OpenOptions {
            busy_timeout: Duration::ZERO,
        },
        NOW,
    )
    .expect_err("the initial inspect cannot read past an exclusive lock");
    assert!(matches!(error, DbError::Busy { .. }), "got {error}");
    let message = error.to_string();
    assert!(
        message.starts_with(&format!("cannot open {}: ", path.display())),
        "{message}"
    );
    assert!(
        message.contains("another process holds the database's write lock"),
        "{message}"
    );
}

#[test]
fn a_held_write_lock_times_out_naming_the_path_and_the_timeout() {
    let dir = TempDir::new("schema-busy");
    let path = dir.database();
    let holder = Connection::open(&path).expect("the holder opens");
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("the holder takes the write lock");

    let error = Database::open(
        &path,
        OpenOptions {
            busy_timeout: Duration::ZERO,
        },
        NOW,
    )
    .expect_err("the start cannot create the schema past a held lock");
    assert!(matches!(error, DbError::Busy { .. }), "got {error}");
    let message = error.to_string();
    assert!(
        message.starts_with(&format!("cannot open {}: ", path.display())),
        "{message}"
    );
    assert!(
        message.contains("another process holds the database's write lock"),
        "{message}"
    );
    assert!(message.contains("gave up after"), "{message}");
}

#[test]
fn non_sqlite_file_is_a_sqlite_error_not_a_mismatch() {
    let dir = TempDir::new("schema-not-sqlite");
    let path = dir.file(DATABASE_FILE);
    std::fs::write(&path, "this is not a database").expect("the scratch file is writable");

    let error = Database::open(&path, OpenOptions::default(), NOW)
        .expect_err("a non-SQLite file cannot be opened");
    assert!(
        matches!(&error, DbError::Sqlite { .. }),
        "expected a SQLite error, got {error}"
    );
    assert!(
        !matches!(&error, DbError::SchemaMismatch { .. }),
        "a ruined file was reported as a schema mismatch"
    );
    assert!(matches!(
        db::schema_state(&path),
        Err(DbError::Sqlite { .. })
    ));
}
