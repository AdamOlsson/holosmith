-- a session's terminal output, recorded (schema 9). One row per chunk of bytes the terminal drew.
--
-- A pty with no record is a screen that is blank every time the page reloads, the phone sleeps or the
-- operator comes back tomorrow: the bytes exist only while somebody is attached. This table is the
-- durable half of the terminal's one fan-out, written by the reader of the helper's stdout (and by the
-- stub's stand-in) rather than by the pane that happens to be looking, so a session that nobody is
-- watching is still a session whose screen is kept (ADR-0140).
--
-- One row per chunk, and consecutive chunks are deliberately not merged: an event's payload is a value a
-- transcript folds, while a chunk of terminal bytes is already an arbitrary length, so folding two of
-- them buys nothing and would rewrite the one thing replay hands an emulator unchanged.
--
-- The composite primary key is the read order at once — the replay is `seq > last ORDER BY seq LIMIT n`,
-- a keyset page over this session's range — and `sqlite_autoindex_terminal_chunks` is the index that
-- read uses, so no second index over the same columns is needed on the durability path.
CREATE TABLE terminal_chunks (
    session_id TEXT NOT NULL,
    seq        INTEGER NOT NULL,
    bytes      BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (session_id, seq)
);

-- The chunk counter, and the whole reason it is a column of its own rather than `MAX(seq)`: a row is
-- removed when its session is deleted and by nothing else, but the rule the events table already keeps is
-- the one that must survive a row's absence — the next seq is `last_seq + 1`, never the maximum the rows
-- happen to hold (ADR-0013, ADR-0032). It is a second counter and not `sessions.last_seq`: a terminal's
-- bytes and a session's events are two streams with two readers, and one counter between them would make
-- either one's gap the other's.
--
-- `NOT NULL DEFAULT 0` makes every existing row correct without a backfill — `0` is "this session has
-- drawn nothing", which is true of every row the migrations before this one wrote — and the ADD COLUMN is
-- the expand step ADR-0009 asks for. It is the last statement in this file, so nothing after it can be
-- read as depending on the new column.
ALTER TABLE sessions ADD COLUMN last_chunk_seq INTEGER NOT NULL DEFAULT 0;
