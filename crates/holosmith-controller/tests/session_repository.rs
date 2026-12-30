//! The `sessions` row as the repository stores and returns it.
//!
//! Every test drives `Database::sessions`, the path the shipped binary uses. Two of them reach
//! the file with `rusqlite` directly, and only for what the repository deliberately cannot do:
//! read the table's own schema, and write a status the `Status` enum refuses. That is why the
//! "no SQL outside the repository" guard walks `src/**` and not `tests/**`.

use std::path::Path;

use rusqlite::Connection;

use holosmith_controller::images::Fetch;
use holosmith_controller::state::sessions::{NewSession, RepoError, Status};

mod support;
use support::{TempDir, open};

/// The timestamps these tests write, so the value can be asserted rather than raced.
const NOW: i64 = 1_760_000_000;

/// The create body these tests share: the four fields will validate, plus the key.
fn new_session(client_key: Option<&str>) -> NewSession {
    NewSession {
        project: "holosmith".to_string(),
        model: "claude".to_string(),
        thinking: "high".to_string(),
        network: false,
        client_key: client_key.map(str::to_string),
        base_commit: None,
    }
}

/// One row of `PRAGMA table_info(sessions)`: name, declared type, NOT NULL, default, primary key.
type Column = (String, String, bool, Option<String>, bool);

// ---- the schema ----------------------------------------------------------------------

/// `PRAGMA table_info(sessions)`, read from the file the binary opened.
fn table_info(path: &Path) -> Vec<Column> {
    let conn = Connection::open(path).expect("the database is readable");
    let mut statement = conn
        .prepare("PRAGMA table_info(sessions)")
        .expect("the pragma is preparable");
    statement
        .query_map([], |row| {
            Ok((
                row.get(1)?,
                row.get(2)?,
                row.get::<_, i64>(3)? != 0,
                row.get(4)?,
                row.get::<_, i64>(5)? != 0,
            ))
        })
        .expect("the pragma answers")
        .collect::<Result<Vec<Column>, _>>()
        .expect("every column reads")
}

#[test]
fn the_table_has_every_column_the_spec_names() {
    let dir = TempDir::new("columns");
    let database = open(&dir);
    drop(database);
    let columns = table_info(&dir.database());
    let names: Vec<&str> = columns.iter().map(|column| column.0.as_str()).collect();
    // The spec's fragment plus the columns the lifecycle needs and the spec implies.
    assert_eq!(
        names,
        [
            "id",
            "project",
            "model",
            "thinking",
            "worktree",
            "base_commit",
            "status",
            "status_reason",
            "client_key",
            "network",
            "created_at",
            "last_active_at",
            "stopped_at",
            "usage_in",
            "usage_out",
            "last_seq",
            "expected_stop",
            "turn_generation",
            "last_chunk_seq",
            "status_fetch",
            "device_notice",
        ],
        "the sessions table is not the one the spec names: {columns:?}"
    );

    let column = |name: &str| -> &Column {
        columns
            .iter()
            .find(|column| column.0 == name)
            .unwrap_or_else(|| panic!("sessions has no {name} column"))
    };
    let text = |name: &str| column(name).1.as_str();
    for name in [
        "id",
        "project",
        "model",
        "thinking",
        "worktree",
        "status",
        "client_key",
        "device_notice",
    ] {
        assert_eq!(text(name), "TEXT", "{name} is not TEXT");
    }
    for name in [
        "network",
        "created_at",
        "last_active_at",
        "usage_in",
        "usage_out",
        "last_seq",
        "expected_stop",
        "turn_generation",
    ] {
        assert_eq!(text(name), "INTEGER", "{name} is not INTEGER");
    }
    // `worktree` is NOT NULL and holds '' until the provisioner runs, rather
    // than becoming nullable; every other non-nullable column is here too, so dropping one
    // `NOT NULL` fails a test. `id` is the exception: SQLite cannot express `NOT NULL` on a
    // `TEXT PRIMARY KEY`, and that is recorded in ADR-0011 rather than defended.
    for name in [
        "project",
        "model",
        "thinking",
        "worktree",
        "status",
        "network",
        "created_at",
        "last_active_at",
        "usage_in",
        "usage_out",
        "last_seq",
        "expected_stop",
        "turn_generation",
    ] {
        assert!(column(name).2, "{name} must be NOT NULL");
    }
    assert!(column("id").4, "id must be the primary key");
    // The six nullable columns.
    for name in [
        "base_commit",
        "status_reason",
        "status_fetch",
        "device_notice",
        "client_key",
        "stopped_at",
    ] {
        assert!(!column(name).2, "{name} must be nullable");
    }
    // The spec's three `DEFAULT 0` columns, `network` being the one the acceptance names, plus
    // `last_seq` and `turn_generation`, which make every earlier row correct without a backfill.
    for name in [
        "network",
        "usage_in",
        "usage_out",
        "last_seq",
        "turn_generation",
    ] {
        assert_eq!(
            column(name).3.as_deref(),
            Some("0"),
            "{name} must default to 0"
        );
    }
    // The id is generated by the repository, not by a column default (ADR-0011).
    assert_eq!(column("id").3, None, "id must have no default");
}

#[test]
fn the_two_indexes_the_cap_and_eviction_need_are_there() {
    let dir = TempDir::new("indexes");
    drop(open(&dir));
    let conn = Connection::open(dir.database()).expect("the database is readable");
    let mut statement = conn
        .prepare("PRAGMA index_list(sessions)")
        .expect("the pragma is preparable");
    let indexes: Vec<(String, bool)> = statement
        .query_map([], |row| Ok((row.get(1)?, row.get::<_, i64>(2)? != 0)))
        .expect("the pragma answers")
        .collect::<Result<Vec<_>, _>>()
        .expect("every index reads");
    let named: Vec<&str> = indexes
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| !name.starts_with("sqlite_autoindex"))
        .collect();
    assert_eq!(named.len(), 2, "the sessions indexes are {indexes:?}");
    assert!(
        named.contains(&"sessions_status") && named.contains(&"sessions_last_active"),
        "{indexes:?}"
    );
    // Two of SQLite's own indexes are unique: the primary key's, because a `TEXT` key is not the
    // rowid, and `client_key UNIQUE`. Neither is a `CHECK` on `status`, which has none on purpose
    // (ADR-0011).
    let unique: Vec<&str> = indexes
        .iter()
        .filter(|(_, unique)| *unique)
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(unique.len(), 2, "the unique indexes are {indexes:?}");
    assert!(
        unique
            .iter()
            .all(|name| name.starts_with("sqlite_autoindex")),
        "{indexes:?}"
    );
}

// ---- create --------------------------------------------------------------------------

#[test]
fn a_new_session_is_starting_in_an_empty_worktree() {
    let dir = TempDir::new("create");
    let database = open(&dir);
    let created = database
        .sessions()
        .create(&new_session(Some("key-1")), NOW)
        .expect("a session is creatable");
    assert_eq!(created.status, Status::Starting);
    assert_eq!(
        created.worktree, "",
        "worktree is '' until the provisioner runs"
    );
    assert_eq!(created.base_commit, None);
    assert_eq!(created.status_reason, None);
    assert_eq!(created.client_key.as_deref(), Some("key-1"));
    assert!(
        !created.network,
        "network defaults to the checkbox being off"
    );
    assert_eq!(created.created_at, NOW);
    assert_eq!(created.last_active_at, NOW);
    assert_eq!(created.stopped_at, None);
    assert_eq!((created.usage_in, created.usage_out), (0, 0));
}

#[test]
fn base_commit_round_trips_when_the_create_carries_one() {
    // The only value-carrying `Option` the create writes (`?5`): `new_session` leaves it `None`,
    // so without this the binding and the read-back are unproved.
    let dir = TempDir::new("base-commit");
    let database = open(&dir);
    let repository = database.sessions();
    let mut new = new_session(Some("base-commit"));
    new.base_commit = Some("5f2c1d0e9b8a7c6d5e4f3a2b1c0d9e8f7a6b5c4d".to_string());
    let created = repository
        .create(&new, NOW)
        .expect("a session is creatable");
    assert_eq!(
        created.base_commit.as_deref(),
        Some("5f2c1d0e9b8a7c6d5e4f3a2b1c0d9e8f7a6b5c4d")
    );
    assert_eq!(
        repository.get(&created.id).expect("the read succeeds"),
        Some(created),
        "base_commit did not survive the round trip"
    );
}

#[test]
fn the_id_is_sixteen_lowercase_hex_characters() {
    // The shape everything the id is pasted into depends on: `agent/<id>`, `s_<id>`,
    // `.worktrees/<id>` and `<data>/sessions/<id>/` (ADR-0011).
    let dir = TempDir::new("id");
    let database = open(&dir);
    let created = database
        .sessions()
        .create(&new_session(None), NOW)
        .expect("a session is creatable");
    assert_eq!(
        created.id.len(),
        16,
        "id {} is not 16 characters",
        created.id
    );
    assert!(
        created
            .id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "id {} is not lowercase hex",
        created.id
    );
    let second = database
        .sessions()
        .create(&new_session(None), NOW)
        .expect("a second session is creatable");
    assert_ne!(created.id, second.id, "two sessions share an id");
}

#[test]
fn next_id_and_create_with_id_preserve_the_id_shape_and_round_trip() {
    let dir = TempDir::new("next-id");
    let database = open(&dir);
    let repository = database.sessions();
    let id = repository.next_id().expect("an id is generated");
    assert_eq!(id.len(), 16, "id {id} is not 16 characters");
    assert!(
        id.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "id {id} is not lowercase hex"
    );
    assert_ne!(
        id,
        repository.next_id().expect("a second id is generated"),
        "two generated ids collided"
    );

    let created = repository
        .create_with_id(&id, &new_session(Some("prepared")), NOW)
        .expect("a session is creatable with a reserved id");
    assert_eq!(created.id, id);
    assert_eq!(created.client_key.as_deref(), Some("prepared"));
    assert_eq!(
        repository.get(&id).expect("the read succeeds"),
        Some(created),
        "the reserved id did not survive the round trip"
    );

    let other = repository.next_id().expect("another id is generated");
    let error = repository
        .create_with_id(&other, &new_session(Some("prepared")), NOW)
        .expect_err("a duplicate client key is still refused");
    assert!(matches!(error, RepoError::DuplicateClientKey), "{error}");
}

#[test]
fn network_round_trips_as_a_bool() {
    let dir = TempDir::new("network");
    let database = open(&dir);
    let repository = database.sessions();
    let mut online = new_session(Some("online"));
    online.network = true;
    let created = repository
        .create(&online, NOW)
        .expect("a session is creatable");
    let read = repository
        .get(&created.id)
        .expect("the read succeeds")
        .expect("the session exists");
    assert!(
        read.network,
        "network=true did not survive the INTEGER column"
    );
    let offline = repository
        .create(&new_session(Some("offline")), NOW)
        .expect("a session is creatable");
    assert!(!offline.network);
}

// ---- read ----------------------------------------------------------------------------

#[test]
fn a_session_reads_back_by_id() {
    let dir = TempDir::new("by-id");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("by-id")), NOW)
        .expect("a session is creatable");
    assert_eq!(
        repository.get(&created.id).expect("the read succeeds"),
        Some(created.clone())
    );
    assert_eq!(
        repository.get("no-such-id").expect("the read succeeds"),
        None
    );
}

#[test]
fn a_session_reads_back_by_client_key() {
    let dir = TempDir::new("by-key");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("the-key")), NOW)
        .expect("a session is creatable");
    assert_eq!(
        repository
            .by_client_key("the-key")
            .expect("the read succeeds"),
        Some(created.clone())
    );
    assert_eq!(
        repository
            .by_client_key("another-key")
            .expect("the read succeeds"),
        None
    );
}

#[test]
fn many_sessions_without_a_client_key_are_not_duplicates() {
    // A create without an `Idempotency-Key` is not a duplicate, so SQLite's UNIQUE must allow
    // many NULLs.
    let dir = TempDir::new("no-key");
    let database = open(&dir);
    let repository = database.sessions();
    for _ in 0..3 {
        repository
            .create(&new_session(None), NOW)
            .expect("a session without a client key is creatable");
    }
    assert_eq!(repository.list(None).expect("the list reads").len(), 3);
}

#[test]
fn the_same_client_key_twice_is_refused() {
    let dir = TempDir::new("duplicate-key");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("taken")), NOW)
        .expect("a session is creatable");
    let error = repository
        .create(&new_session(Some("taken")), NOW)
        .expect_err("a duplicate client key is refused");
    // The repository maps SQLite's `UNIQUE` violation to this variant by extended code, which is
    // what lets the handler answer the winning row instead of a 500 (ADR-0012).
    assert!(matches!(error, RepoError::DuplicateClientKey), "{error}");
    assert_eq!(
        error.to_string(),
        "create: a session already holds this client key"
    );
    assert_eq!(
        repository
            .by_client_key("taken")
            .expect("the read succeeds"),
        Some(created),
        "the refused insert changed the row it collided with"
    );
}

#[test]
fn a_duplicate_id_is_not_reported_as_a_duplicate_client_key() {
    let dir = TempDir::new("duplicate-id");
    let database = open(&dir);
    let repository = database.sessions();
    let id = repository.next_id().expect("an id is generated");
    repository
        .create_with_id(&id, &new_session(Some("first")), NOW)
        .expect("a session is creatable under a reserved id");
    let error = repository
        .create_with_id(&id, &new_session(Some("second")), NOW)
        .expect_err("a duplicate id is refused");
    // Both `id` and `client_key` are UNIQUE and share SQLite's extended code; only a key a row
    // actually holds is `DuplicateClientKey`, while an id collision stays a SQLite error.
    assert!(
        matches!(
            error,
            RepoError::Sqlite {
                operation: "create_with_id",
                ..
            }
        ),
        "{error}"
    );
    assert_eq!(
        repository
            .get(&id)
            .expect("the read succeeds")
            .expect("the first row exists")
            .client_key
            .as_deref(),
        Some("first"),
        "the refused insert changed the row it collided with"
    );
}

#[test]
fn a_corrupt_status_is_reported_with_the_text_it_holds() {
    let dir = TempDir::new("corrupt-status");
    let created = open(&dir)
        .sessions()
        .create(&new_session(Some("corrupt")), NOW)
        .expect("a session is creatable");
    // `ended` is the value the spec removed, and the only way a row can hold it is a hand edit or
    // an older release: the repository writes `Status` only, so the corruption has to be raw SQL.
    Connection::open(dir.database())
        .expect("the database is writable")
        .execute(
            "UPDATE sessions SET status = 'ended' WHERE id = ?1",
            [&created.id],
        )
        .expect("the row is corruptible");
    let database = open(&dir);
    let repository = database.sessions();
    let error = repository
        .get(&created.id)
        .expect_err("a corrupt status is a read-time error");
    assert!(
        matches!(error, RepoError::Status(ref text) if text == "ended"),
        "{error}"
    );
    // The unfiltered list parses every row, so the corrupt one is an error there rather than
    // being dropped; a state filter that the row does not match never reads its status at all.
    assert!(matches!(
        repository.list(None),
        Err(RepoError::Status(ref text)) if text == "ended"
    ));
}

// ---- the live count ------------------------------------------------------------------

#[test]
fn live_count_counts_only_the_three_live_statuses() {
    let dir = TempDir::new("live-count");
    let database = open(&dir);
    let repository = database.sessions();
    assert_eq!(
        repository.live_count().expect("the count reads"),
        0,
        "an empty table has no live session"
    );
    for status in Status::ALL {
        let created = repository
            .create(&new_session(Some(status.as_str())), NOW)
            .expect("a session is creatable");
        repository
            .set_status(&created.id, status, None, None, NOW)
            .expect("the update succeeds")
            .expect("the session exists");
    }
    assert_eq!(repository.list(None).expect("the list reads").len(), 6);
    assert_eq!(
        repository.live_count().expect("the count reads"),
        3,
        "starting, idle and running are the live set (spec item 8)"
    );
}

// ---- list ----------------------------------------------------------------------------

#[test]
fn list_returns_every_session_most_recently_active_first() {
    let dir = TempDir::new("list");
    let database = open(&dir);
    let repository = database.sessions();
    let oldest = repository
        .create(&new_session(Some("oldest")), NOW)
        .expect("a session is creatable");
    let newest = repository
        .create(&new_session(Some("newest")), NOW + 20)
        .expect("a session is creatable");
    let middle = repository
        .create(&new_session(Some("middle")), NOW + 10)
        .expect("a session is creatable");
    let ids: Vec<String> = repository
        .list(None)
        .expect("the list reads")
        .into_iter()
        .map(|session| session.id)
        .collect();
    assert_eq!(ids, [newest.id, middle.id, oldest.id]);
}

#[test]
fn two_sessions_of_equal_activity_are_ordered_by_id() {
    // The order has to be total, or eviction has no defined first row.
    let dir = TempDir::new("list-ties");
    let database = open(&dir);
    let repository = database.sessions();
    let first = repository
        .create(&new_session(Some("a")), NOW)
        .expect("a session is creatable");
    let second = repository
        .create(&new_session(Some("b")), NOW)
        .expect("a session is creatable");
    let mut expected = [first.id.clone(), second.id.clone()];
    expected.sort();
    let ids: Vec<String> = repository
        .list(None)
        .expect("the list reads")
        .into_iter()
        .map(|session| session.id)
        .collect();
    assert_eq!(ids, expected);
}

#[test]
fn list_with_a_status_returns_only_that_status() {
    let dir = TempDir::new("list-filter");
    let database = open(&dir);
    let repository = database.sessions();
    let running = repository
        .create(&new_session(Some("running")), NOW)
        .expect("a session is creatable");
    let idle = repository
        .create(&new_session(Some("idle")), NOW + 1)
        .expect("a session is creatable");
    repository
        .set_status(&running.id, Status::Running, None, None, NOW)
        .expect("the update succeeds");
    repository
        .set_status(&idle.id, Status::Idle, None, None, NOW)
        .expect("the update succeeds");
    let ids = |status| -> Vec<String> {
        repository
            .list(Some(status))
            .expect("the filtered list reads")
            .into_iter()
            .map(|session| session.id)
            .collect()
    };
    assert_eq!(ids(Status::Running), std::slice::from_ref(&running.id));
    assert_eq!(ids(Status::Idle), std::slice::from_ref(&idle.id));
    assert_eq!(ids(Status::Stopped), Vec::<String>::new());
    assert_eq!(repository.list(None).expect("the list reads").len(), 2);
}

// ---- update --------------------------------------------------------------------------

#[test]
fn set_status_records_the_status_its_reason_and_the_build_that_did_not_answer() {
    let dir = TempDir::new("set-status");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("status")), NOW)
        .expect("a session is creatable");
    let updated = repository
        .set_status(
            &created.id,
            Status::Error,
            Some("provisioning_failed"),
            Some(Fetch::Pi),
            NOW + 5,
        )
        .expect("the update succeeds")
        .expect("the session exists");
    assert_eq!(updated.status, Status::Error);
    assert_eq!(
        updated.status_reason.as_deref(),
        Some("provisioning_failed")
    );
    // The class a failed build named is the row's, in `Fetch`'s own word: this is the one fact a reader of the row can
    // act on without matching English — a host that was away rather than a recipe that is wrong (ADR-0111).
    assert_eq!(updated.status_fetch, Some(Fetch::Pi));
    assert_eq!(updated.stopped_at, None, "error is not stopped");
    assert_eq!(
        repository.get(&created.id).expect("the read succeeds"),
        Some(updated),
        "the update did not reach the file"
    );

    // And a failure the classification does not name carries none: a recipe that is wrong is the tree's own defect,
    // and a row that said otherwise would excuse it as an outage.
    let unclassified = repository
        .set_status(
            &created.id,
            Status::Error,
            Some("the recipe"),
            None,
            NOW + 6,
        )
        .expect("the update succeeds")
        .expect("the session exists");
    assert_eq!(unclassified.status_fetch, None);

    // The class belongs to one failure: the move out of `error` — a resume — takes it away with the sentence, so a row
    // that fails later for another reason cannot still be describing the build nobody is looking at.
    repository
        .set_status(
            &created.id,
            Status::Error,
            Some("the build"),
            Some(Fetch::Pi),
            NOW + 7,
        )
        .expect("the update succeeds");
    let resumed = repository
        .set_status(&created.id, Status::Starting, None, None, NOW + 8)
        .expect("the update succeeds")
        .expect("the session exists");
    assert_eq!(resumed.status_fetch, None);
    assert_eq!(resumed.status_reason, None);
}

#[test]
fn set_status_sets_stopped_at_only_while_the_session_is_stopped() {
    let dir = TempDir::new("stopped-at");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("stopped-at")), NOW)
        .expect("a session is creatable");
    let stopped = repository
        .set_status(
            &created.id,
            Status::Stopped,
            Some("idle_stop"),
            None,
            NOW + 60,
        )
        .expect("the update succeeds")
        .expect("the session exists");
    assert_eq!(stopped.stopped_at, Some(NOW + 60), "stopped_at was not set");
    assert_eq!(stopped.status_reason.as_deref(), Some("idle_stop"));

    // Resume: `starting` clears it (item 15's "cleared on resume").
    let resumed = repository
        .set_status(&created.id, Status::Starting, None, None, NOW + 120)
        .expect("the update succeeds")
        .expect("the session exists");
    assert_eq!(resumed.stopped_at, None, "stopped_at was not cleared");
    assert_eq!(resumed.status_reason, None);
    assert_eq!(resumed.status, Status::Starting);
}

#[test]
fn expired_before_answers_only_stopped_rows_oldest_first() {
    // the one statement: the predicate and the order are the repository's, so a policy cannot forget either.
    // A cutoff far in the future makes the *clock* answer "yes" for every row, so what is left is the status
    // predicate and the ordering — which is what this test is about.
    let dir = TempDir::new("expired-before");
    let database = open(&dir);
    let repository = database.sessions();

    let idle = repository
        .create(&new_session(Some("still-working")), NOW)
        .expect("a session is creatable");
    let error = repository
        .create(&new_session(Some("failed")), NOW)
        .expect("a session is creatable");
    repository
        .set_status(
            &error.id,
            Status::Error,
            Some("provisioning_failed"),
            None,
            NOW,
        )
        .expect("the update succeeds");
    let young = repository
        .create(&new_session(Some("young")), NOW)
        .expect("a session is creatable");
    repository
        .set_status(
            &young.id,
            Status::Stopped,
            Some("idle_stop"),
            None,
            NOW + 50,
        )
        .expect("the update succeeds");
    let old = repository
        .create(&new_session(Some("old")), NOW)
        .expect("a session is creatable");
    repository
        .set_status(&old.id, Status::Stopped, Some("idle_stop"), None, NOW + 10)
        .expect("the update succeeds");

    // A cutoff past every `stopped_at`: only the two stopped rows, and the older stop first, so the queue a pass
    // walks is a queue rather than whatever the table returned.
    let candidates = repository
        .expired_before(NOW + 1_000)
        .expect("the read succeeds");
    let ids: Vec<&str> = candidates.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![old.id.as_str(), young.id.as_str()],
        "the candidates are not the stopped rows in stop order"
    );
    assert!(
        !ids.contains(&idle.id.as_str()),
        "an idle row was a candidate"
    );
    assert!(
        !ids.contains(&error.id.as_str()),
        "an error row was a candidate, and item 15 says it never is"
    );

    // The clock is the other half: a cutoff before both stops answers nobody, and the boundary is strict.
    assert!(
        repository
            .expired_before(NOW + 10)
            .expect("the read succeeds")
            .is_empty(),
        "a row stopped exactly at the cutoff is not past it"
    );
    let one = repository
        .expired_before(NOW + 11)
        .expect("the read succeeds");
    assert_eq!(one.len(), 1, "the strict comparison moved");
    assert_eq!(one[0].id, old.id);
}

#[test]
fn set_status_leaves_last_active_at_alone() {
    // Activity is not status: and own when `last_active_at` moves.
    let dir = TempDir::new("last-active");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("activity")), NOW)
        .expect("a session is creatable");
    let updated = repository
        .set_status(&created.id, Status::Running, None, None, NOW + 600)
        .expect("the update succeeds")
        .expect("the session exists");
    assert_eq!(updated.last_active_at, NOW);
    assert_eq!(updated.created_at, NOW);
}

#[test]
fn set_status_on_an_unknown_id_returns_none() {
    let dir = TempDir::new("unknown-id");
    let database = open(&dir);
    assert_eq!(
        database
            .sessions()
            .set_status("no-such-id", Status::Stopped, None, None, NOW)
            .expect("the update succeeds"),
        None
    );
}

#[test]
fn set_reason_writes_only_while_the_row_is_starting() {
    // A step's progress is the row's reason, and a step takes minutes: another writer can move the row under it —
    // `pi_exit` to `stopped`, a crash to `error`, a delete to `deleting` — and the note that arrives afterwards, or
    // the clear that follows it, must not land on the new state. `stopped · built hs-foo:…` would be a build's
    // sentence where the exit's own reason belongs.
    let dir = TempDir::new("set-reason");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("set-reason")), NOW)
        .expect("a session is creatable");
    // While the row is `starting`, which is every step's state, the note lands.
    repository
        .set_reason(&created.id, Some("building hs-foo:1a2b"))
        .expect("the note is writable");
    let noted = repository
        .get(&created.id)
        .expect("the read succeeds")
        .expect("the session exists");
    assert_eq!(
        noted.status_reason.as_deref(),
        Some("building hs-foo:1a2b"),
        "a step's note is not the row's reason"
    );
    assert_eq!(noted.status, Status::Starting, "a note is not a state");
    // The other writer: the agent exited, so the row is stopped with its own reason.
    repository
        .set_status(
            &created.id,
            Status::Stopped,
            Some("pi_exit"),
            None,
            NOW + 30,
        )
        .expect("the update succeeds")
        .expect("the session exists");
    // The note that was in flight when it moved, and the clear a finished step would follow it with: neither is
    // written, and neither is an error — the row is there, it is just no longer a step's to speak for.
    repository
        .set_reason(&created.id, Some("built hs-foo:1a2b"))
        .expect("a note on a row that moved is not a failure");
    repository
        .set_reason(&created.id, None)
        .expect("a clear on a row that moved is not a failure");
    let stopped = repository
        .get(&created.id)
        .expect("the read succeeds")
        .expect("the session exists");
    assert_eq!(stopped.status, Status::Stopped);
    assert_eq!(
        stopped.status_reason.as_deref(),
        Some("pi_exit"),
        "a step's note or clear landed on a row that had left starting"
    );
}

#[test]
fn touch_moves_last_active_at_and_nothing_else() {
    // the turn runner touches at the prompt and again at the settle, and neither is a
    // state change, so the status write deliberately leaves the column alone and this is the only
    // statement that moves it.
    let dir = TempDir::new("touch");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("touch")), NOW)
        .expect("a session is creatable");
    repository
        .set_status(&created.id, Status::Running, None, None, NOW + 10)
        .expect("the update succeeds")
        .expect("the session exists");
    repository
        .touch(&created.id, NOW + 20)
        .expect("the touch succeeds");
    let touched = repository
        .get(&created.id)
        .expect("the read succeeds")
        .expect("the session exists");
    assert_eq!(touched.last_active_at, NOW + 20);
    assert_eq!(touched.created_at, NOW, "a touch is not a create");
    assert_eq!(touched.status, Status::Running, "a touch is not a state");
    assert_eq!(touched.status_reason, None);
}

#[test]
fn touch_succeeds_for_an_unknown_id() {
    // A turn's task can lose its session to a delete or a recovery, and there is nothing to record
    // then: an error would turn an ordinary race into a logged failure.
    let dir = TempDir::new("touch-unknown");
    let database = open(&dir);
    database
        .sessions()
        .touch("no-such-id", NOW)
        .expect("touching a row that is gone is not a failure");
}

#[test]
fn set_worktree_records_the_path_and_the_base_and_nothing_else() {
    // the provisioner writes what the worktree step made. It is not a state change — the session
    // stays `starting` while the next step runs — and it must not disturb the two timestamps, because
    // `last_active_at` is activity's and the cap's eviction order reads it.
    let dir = TempDir::new("set-worktree");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("set-worktree")), NOW)
        .expect("a session is creatable");
    let base = "5f2c1d0e9b8a7c6d5e4f3a2b1c0d9e8f7a6b5c4d";
    repository
        .touch(&created.id, NOW + 20)
        .expect("the touch succeeds");
    repository
        .set_worktree(&created.id, "/srv/projects/.worktrees/an-id", base)
        .expect("the record is writable");
    let recorded = repository
        .get(&created.id)
        .expect("the read succeeds")
        .expect("the session exists");
    assert_eq!(recorded.worktree, "/srv/projects/.worktrees/an-id");
    assert_eq!(recorded.base_commit.as_deref(), Some(base));
    assert_eq!(recorded.status, Status::Starting, "a record is not a state");
    assert_eq!(recorded.status_reason, None);
    assert_eq!(
        recorded.last_active_at,
        NOW + 20,
        "a record is not activity"
    );
    assert_eq!(recorded.created_at, NOW);
}

#[test]
fn set_worktree_succeeds_for_an_unknown_id() {
    // The worktree step's record is written by a background task, which can lose its session to a delete
    // while git is running. The worktree went with the row, so there is nothing to record.
    let dir = TempDir::new("set-worktree-unknown");
    let database = open(&dir);
    database
        .sessions()
        .set_worktree("no-such-id", "/srv/projects/.worktrees/an-id", "abc123")
        .expect("recording a row that is gone is not a failure");
}

// ---- device notice -------------------------------------------------------------------

#[test]
fn device_notice_round_trips_in_requested_order() {
    let dir = TempDir::new("device-notice");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("notice")), NOW)
        .expect("a session is creatable");
    assert_eq!(created.device_notice, None);
    repository
        .set_device_notice(&created.id, &["esp32".to_string(), "camera".to_string()])
        .expect("the notice is writable");
    let read = repository
        .get(&created.id)
        .expect("the read succeeds")
        .expect("the session exists");
    assert_eq!(
        read.device_notice,
        Some(vec!["esp32".to_string(), "camera".to_string()])
    );
}

#[test]
fn set_device_notice_writes_only_while_starting() {
    let dir = TempDir::new("device-notice-starting");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("notice-race")), NOW)
        .expect("a session is creatable");
    repository
        .set_status(&created.id, Status::Idle, None, None, NOW + 1)
        .expect("the update succeeds");
    repository
        .set_device_notice(&created.id, &["esp32".to_string()])
        .expect("the guarded write is not an error");
    let read = repository
        .get(&created.id)
        .expect("the read succeeds")
        .expect("the session exists");
    assert_eq!(
        read.device_notice, None,
        "a notice landed on a row that had already left starting"
    );
}

#[test]
fn an_error_transition_clears_the_notice_and_other_transitions_keep_it() {
    let dir = TempDir::new("device-notice-error");
    let database = open(&dir);
    let repository = database.sessions();
    let kept = repository
        .create(&new_session(Some("notice-kept")), NOW)
        .expect("a session is creatable");
    repository
        .set_device_notice(&kept.id, &["camera".to_string()])
        .expect("the notice is writable");
    repository
        .set_status(&kept.id, Status::Idle, None, None, NOW + 1)
        .expect("the update succeeds");
    assert_eq!(
        repository
            .get(&kept.id)
            .expect("the read succeeds")
            .expect("the session exists")
            .device_notice,
        Some(vec!["camera".to_string()]),
        "a non-error transition dropped the notice"
    );

    let failed = repository
        .create(&new_session(Some("notice-failed")), NOW)
        .expect("a session is creatable");
    repository
        .set_device_notice(&failed.id, &["esp32".to_string()])
        .expect("the notice is writable");
    let error = repository
        .set_status(
            &failed.id,
            Status::Error,
            Some("provisioning_failed"),
            None,
            NOW + 2,
        )
        .expect("the update succeeds")
        .expect("the session exists");
    assert_eq!(
        error.device_notice, None,
        "the error transition kept the notice"
    );
}

#[test]
fn clear_device_notice_clears_and_reports_whether_the_row_exists() {
    let dir = TempDir::new("device-notice-clear");
    let database = open(&dir);
    let repository = database.sessions();
    let created = repository
        .create(&new_session(Some("notice-clear")), NOW)
        .expect("a session is creatable");
    repository
        .set_device_notice(&created.id, &["esp32".to_string()])
        .expect("the notice is writable");
    assert!(
        repository
            .clear_device_notice(&created.id)
            .expect("the clear succeeds")
    );
    assert_eq!(
        repository
            .get(&created.id)
            .expect("the read succeeds")
            .expect("the session exists")
            .device_notice,
        None
    );
    assert!(
        repository
            .clear_device_notice(&created.id)
            .expect("the second clear succeeds"),
        "an existing row with no notice still answers exist"
    );
    assert!(
        !repository
            .clear_device_notice("0000000000000000")
            .expect("the clear succeeds")
    );
}

#[test]
fn invalid_device_notice_json_is_a_read_error() {
    let dir = TempDir::new("device-notice-corrupt");
    let created = open(&dir)
        .sessions()
        .create(&new_session(Some("notice-corrupt")), NOW)
        .expect("a session is creatable");
    Connection::open(dir.database())
        .expect("the database is writable")
        .execute(
            "UPDATE sessions SET device_notice = 'not json' WHERE id = ?1",
            [&created.id],
        )
        .expect("the row is corruptible");
    let database = open(&dir);
    let error = database
        .sessions()
        .get(&created.id)
        .expect_err("a corrupt notice is a read-time error");
    assert!(matches!(error, RepoError::DeviceNotice(_)), "{error}");
}

// ---- the demo ------------------------------------------------------------------------

#[test]
fn a_session_survives_a_restart_and_reads_back_identically() {
    let dir = TempDir::new("restart");
    let created = {
        let database = open(&dir);
        let created = database
            .sessions()
            .create(&new_session(Some("restart")), NOW)
            .expect("a session is creatable");
        database
            .sessions()
            .set_status(&created.id, Status::Idle, None, None, NOW + 1)
            .expect("the update succeeds");
        created
    };
    // A second `Database` on the same file is the restart: nothing of the first one is in memory.
    let database = open(&dir);
    let read = database
        .sessions()
        .get(&created.id)
        .expect("the read succeeds")
        .expect("the session survived the restart");
    // The whole struct in one assertion: only the status the update set differs from the row the
    // create returned.
    let mut expected = created;
    expected.status = Status::Idle;
    assert_eq!(read, expected);
}
