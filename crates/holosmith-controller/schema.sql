-- The current database schema, created in one transaction for a new database (ADR-0202).
-- There are no migrations: a schema change edits this file and bumps SCHEMA_VERSION.
-- Tables that belonged to removed hub/multi-machine and push features are deliberately absent.

CREATE TABLE schema_version (
    version    INTEGER PRIMARY KEY,
    applied_at INTEGER NOT NULL
);

CREATE TABLE sessions (
    id              TEXT PRIMARY KEY,
    project         TEXT NOT NULL,
    model           TEXT NOT NULL,
    thinking        TEXT NOT NULL,
    worktree        TEXT NOT NULL,
    base_commit     TEXT,
    status          TEXT NOT NULL,
    status_reason   TEXT,
    client_key      TEXT UNIQUE,
    network         INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    last_active_at  INTEGER NOT NULL,
    stopped_at      INTEGER,
    usage_in        INTEGER NOT NULL DEFAULT 0,
    usage_out       INTEGER NOT NULL DEFAULT 0,
    last_seq        INTEGER NOT NULL DEFAULT 0,
    expected_stop   INTEGER NOT NULL DEFAULT 0,
    turn_generation INTEGER NOT NULL DEFAULT 0,
    last_chunk_seq  INTEGER NOT NULL DEFAULT 0,
    status_fetch    TEXT,
    device_notice   TEXT
);
CREATE INDEX sessions_status ON sessions (status);
CREATE INDEX sessions_last_active ON sessions (last_active_at);

CREATE TABLE events (
    session_id TEXT NOT NULL,
    seq        INTEGER NOT NULL,
    type       TEXT NOT NULL,
    payload    TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (session_id, seq)
);

CREATE TABLE terminal_chunks (
    session_id TEXT NOT NULL,
    seq        INTEGER NOT NULL,
    bytes      BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (session_id, seq)
);
