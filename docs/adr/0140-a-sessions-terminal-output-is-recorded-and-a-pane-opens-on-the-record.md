# A session's terminal output is recorded, and a pane opens on the record

ADR-0135 made the session's screen a terminal and ADR-0138 gave it a channel, and both left the same hole open by
name: a pty with no record is a screen that is blank every time the page reloads, the phone sleeps, or the operator
comes back tomorrow. The bytes existed for exactly as long as somebody was attached, because the fan-out that carried
them was a `broadcast` with no history and nobody wrote them down. This is the replacement for what the event log gave
the transcript: one durable row per chunk of a terminal's output, one writer, a replay a reconnecting pane reads in
pages, and a life that ends only when the session does.

## D1 — The bytes are recorded where they arrive, one row per chunk

The producer is the reader of the helper's stdout (`agent::read_terminal`) and the stub's stand-in
(`agent::StandIn::draw`) — **never** the pane's route, and never only while a pane is attached. That is the whole
design: a session nobody is looking at is a session whose screen is kept, which is the fact the ticket exists for and
the one a route-level recorder could not provide at all.

So the recorder's handle (`recording::Recording`) travels **with the backend** — `Backends::for_run`, `DockerBackend`,
`StubBackend` — from `AppState` and `serve`, where the database already is. A backend is what owns the producer, and a
value a route holds could not record the bytes that arrive while no route is running.

`terminal_chunks` is `(session_id, seq, bytes, created_at)` with a composite primary key, exactly as `events` is. One
row per chunk, and **consecutive chunks are deliberately not co-merged**: ADR-0018's coalescing is a rule about a
delta, which is a transcript's unit and grows by appending; a chunk of terminal bytes is already an arbitrary length,
so folding two of them buys nothing and rewrites the one thing a replay hands an emulator unchanged. A batch of chunks
still shares one transaction, because a transaction is a durability boundary and not a merge.

The write path is `events::writer`'s, deliberately and almost line for line: a bounded `tokio::sync::mpsc`, one
`std::thread` with `blocking_recv` (rusqlite is blocking, and a synchronous transaction on the async runtime would
stall every handler sharing it), one transaction per batch, the seq assigned **inside** that transaction, and the
fan-out to panes strictly after the commit. What differs is where the last step lives. `recording::Recording::record`
answers only once the row is committed, so the producer's own `Output::Bytes { seq, bytes }` is published after the
commit by construction — and two things follow that a writer-side broadcast would not give:

- **A chunk a pane saw is a chunk a replay will find.** There is no window in which the screen holds bytes the record
  does not, which is exactly the divergence replay exists to prevent.
- **A chunk the recording refused is not drawn either.** The producer logs it and publishes nothing. A screen the
  record does not have is the one thing a replay cannot reproduce, and the failure behind it (the writer thread gone,
  a database that will not take the row) is a process that is going down rather than a terminal that should carry on
  pretending.

**Backpressure lands on the producer**, which is the pipe reader: `record` waits while the queue is full, exactly as
`EventWriter::append` does. The alternative — an unbounded queue — would let a session that prints a gigabyte grow the
process's memory by a gigabyte, and the bounded ring the panes read (`agent::PANE_BUFFER`) stays what it was: a bound
on a slow subscriber, never a place a write waits.

## D2 — The seq is the session's chunk counter, never `MAX(seq)`

`sessions.last_chunk_seq` is the counter, bumped and read back inside the insert's transaction by
`SessionRepository::bump_last_chunk_seq`, so a row's seq and the counter that assigned it commit together. Naming it
"the next seq is `last_seq + 1`, never `MAX(seq) + 1`" is the rule ADR-0013 established for `events` and ADR-0032's
note protected: a counter derived from the rows rewinds the moment a row goes, and a seq a client has already used
would be handed out again.

It is a **second** counter rather than `sessions.last_seq`, and that is the decision the ticket's "do not make the new
rows share `sessions.last_seq`" asks for. A terminal's bytes and a session's events are two streams with two readers;
a seq is only meaningful inside the stream it belongs to, and one counter shared between them would make either one's
gap the other's. `events` is untouched by this change and is still written by the producers it has (status
transitions, quota, errors) — only the RPC transcript retired.

A seq is strictly increasing per session, and **nothing in this table makes it skip today**: a chunk whose session was
removed between the producer's read and the commit is dropped (`insert_batch`'s rule, inherited from the events writer),
and because the bump is an `UPDATE … RETURNING` against a row that is gone it consumes no seq either — so the stream is
contiguous. A gap stays legal all the same and costs this design nothing: the reader is a keyset scan,
`seq > last ORDER BY seq LIMIT n`, so the day something else removes rows — the recording has no compaction, and the
delete takes the whole session — the replay needs no change. What a reader must never do is assume `last + 1` is the
next row's seq. (`events` has gaps because compaction deletes rows, which is exactly why that counter cannot be
`MAX(seq)`; this table has no such pass.)

## D3 — Replay is a replay, not a snapshot, and its cost is the session's whole life

A reconnecting pane receives the recorded bytes **in order** and feeds them to an emulator. There is no "current
screen" to send: a terminal's state is not reconstructible from less than its bytes, and the only thing that can say
what a stream means is a VT emulator — the browser's, which is where it already is (ADR-0135). So the server streams
the record and the client draws it, and the cost of opening a session is everything the session ever printed.

**Amended by ADR-0180:** the cost of opening a session is everything the session ever printed **once per page** — a
browser that kept its emulator names the last seq it drew in `?since=`, the page loop starts from it, and the downward
`{"seq": n}` frame is what tells the client which seq it has drawn. Nothing else in this decision moves: there is
still no snapshot, the replay is still the record in order, and this paragraph's own "there is no current screen to
send" is exactly why the client is the thing that remembers.

**That is deliberate**, and it is why the replay has the shape it has:

- **Pages, not one `Vec`.** The rows are read `seq > last ORDER BY seq LIMIT 32`, each page is sent before the next is
  read, and the database's mutex is held for one statement at a time rather than across the replay. A message carries
  at most `REPLAY_BYTES` (half of `http::MAX_MESSAGE`) — one row larger than that is a message of its own, because a
  chunk is never split — so a thousand-page replay costs the server one page.
- **Two streams, one seq, and one dedupe that outlives the handover.** The pane subscribes to the live fan-out
  *before* the upgrade is answered (unchanged from ADR-0138), so a chunk published while the replay runs is buffered
  there as well as committed in the table. The rows are sent first; when a page comes back empty the live buffer is
  drained, and a chunk whose seq is at or below the highest seq the pane has sent is dropped — it has already been
  sent. **The overlap does not end at the handover**, which is the part that is easy to get wrong: `record` answers
  after its row commits and the producer publishes only after that, so a chunk can be in a page this pane has already
  read and still arrive on the ring a moment later. So the replay answers the mark it reached (`Replayed::Caught(last)`)
  and the live loop keeps it, and both callers drop `seq <= last` through `http::terminal::delivered` — one rule, two
  callers, and a unit test over a sequence with a repeat and a backward step
  (`a_chunk_at_or_below_the_mark_is_a_duplicate_and_a_later_one_advances_it`). The live loop reading no seq at all was
  the first version of this, and it could draw a chunk twice.
- **A lag during the replay is not a pane's end.** `RecvError::Lagged` means the bounded ring dropped chunks this pane
  had not read; every one of them is a row, so the answer is to resume the page loop from the last seq sent. The rule
  ADR-0138 D5 wrote — a pane that falls behind is closed, not given a gap — still governs everything **after** the
  record is whole, because there is nothing behind it to re-read from and reconnecting is the recovery.
- **A session whose terminal has ended replays and then closes.** `CLOSE_ENDED` used to be the first thing a late
  pane was told, which is the blank screen this change removes: the record is read in full and the close is the last
  frame. The ordering is safe because the reader records before it signals the end — `read_terminal` awaits every
  `record` and only then sets the end — so "the terminal has ended" is a promise that the record is complete. That is
  also why `DockerBackend::terminal` no longer filters on `Agent::live()`: a session whose container exited hours ago
  still answers a handle, replays, and closes.
  **The handle exists exactly as long as this process holds a launch**, and that is the promise's scope: a session that
  never launched has no handle, and neither does one whose launch a `serve` restart never had — `reconcile` re-provisions
  the live rows, so they get a fresh terminal and the old record replays into it, but an `error` row is left alone. Such
  a session keeps its recording and answers `409 no_terminal` until a resume gives it a terminal again.

**What it costs, said plainly.** A session that printed a gigabyte is a session a phone will not want to open eagerly,
and there is no window, no page size and no snapshot that makes that go away while keeping "the record is the
terminal". The one thing this decides not to do is bound it: see D4.

## D4 — The delete is the only reclamation, and there is no other ceiling

A chunk is kept until its session is deleted. `SessionRepository::remove` — the delete flow's step 3 — removes the
session's event log, its recorded output and the row in **one transaction**, so "kept until the session is deleted" is
true by construction rather than by a second pass somebody has to remember.

There is no time bound and no per-session size bound of its own. **`session_disk_soft_gb` is not a bound on this
table**: that watchdog measures the session's *worktree* with `du`, and `quota.rs` is untouched by this change. The
growth of the recording is visible to the data root's total size and to the machine's free-space floor
(`min_free_gb`) — and to nothing else. An operator who wants the bytes gone has one verb for it, and it is the delete.

## D5 — The headless emulator is node-side

"Replayed into an emulator and the same screen back" is measured in `web/test/terminal-replay.test.ts`, with
`@xterm/headless` as a `web/` dev dependency. There is no VT emulator in Rust, and adding one would be a crate-set
change and a project-image rebuild for a test's benefit; the browser half of the pane already runs xterm.js, so the
node-side headless terminal is the same VT under a different shell.

The byte script is small and legible — a clear, a line, a cursor-home that overwrites the line's start in green, and a
pen reset — so a failure is about the replay rather than about the emulator's breadth. It is written in the node test
rather than committed as a fixture shared with `crates/holosmith/tests/terminal_replay.rs`: that test's subject is
that the server hands a pane the terminal's bytes unchanged and in order, and this one's is what an emulator makes of
them, so one file would be one file with two subjects. The two are named in each other's header comment.

## Consequences

- **A second writer thread.** `recording::spawn` starts one `std::thread` named `holosmith-recording`, with a
  1024-chunk producer queue and a commit interval of **zero**: a terminal's bytes are shown as they arrive, so there
  is no window to wait out, and the writer still commits one transaction per wake-up — batching a burst, one row per
  chunk always.
- **`agent::Output` carries the seq**: `Output::Bytes { seq, bytes }`. A pane that replays and a pane that never does
  read one stream, and the dedupe is a number comparison rather than a byte comparison.
- **`Agent::launch` takes the session's recorder**, because its reader is a producer. `Backends::for_run` takes it for
  the same reason, and `StubBackend::recording` sets it on a stub's shared state so a test's own handle and the app's
  copy are the same recorder. `StandIn::draw` became `async`: it records before it draws, and recording is a queue
  that can be full.
- **`StubBackend::stand_in` makes the stand-in on the first ask**, whether the ask is a pane's or a test's. That is
  what lets a test draw before anybody attaches, which is the case the whole change is about.
- **`AppState` gains `recording`**, the handle a pane's replay reads pages through — one value, so the seq a pane
  streams and the seq it reads back are the same sequence.
- **Schema 9**: migration `0009_terminal_chunks.sql`, `SCHEMA_VERSION = 9`, and `crates/holosmith/fixtures/smoke-turn.jsonl`'s
  header says 9 because the recording's schema moved and the RPC mapping did not. `docs/schema/previous.sql` is
  **not** refreshed here: that is a release step, and `tests/schema_previous.rs` passes as it stands because this
  release only adds.
- **The gate measures it from the artifact**: `scripts/verify.sh`'s `case_terminal_chunks` boots a machine with an
  image whose `pi` is a script — the pinned version when asked, a known line otherwise — creates a session with no
  WebSocket anywhere, and then reads `app.db` with python3: rows for that session, seqs strictly increasing, the
  counter equal to the newest seq, the concatenation containing the line, and the rows gone after the delete.

## Amendments this record makes

Each is a note in the amended file's own terms, in the shape the neighbours use, so a reader of the earlier decision
meets this change where the question was left open.

- **ADR-0138 D4** said a reloaded pane is blank until the durable recording lands and named that as the honest limit.
  It has landed: a pane opens on the record, and what survives a reload is the session's screen and not only its pty.
  D5's lag rule is unchanged after the record is whole and is now the replay's recovery *during* it.
- **ADR-0135**'s replay promise — the milestone item this file is — is this D3, and the "transcript retires" half is
  untouched.
- **ADR-0032**'s compaction is untouched and still the event log's: a chunk of bytes is already arbitrary length, so
  folding chunks buys nothing and there is nothing here to compact. `compactor.rs` stays.

## Out of scope, by name

`compactor.rs`'s retirement; a snapshot or an "only the last N bytes" bound on the recording; the web app's actual
pane drawing a replay (the browser half is the session screen's own ticket); scrolling a replay back through the
history of a *screen* rather than the bytes; and the hub's forwarding of an upgrade, which ADR-0138 already names as
unowned.

**Amended by ADR-0142:** the browser half has landed — `web/src/terminal.ts` is the emulator behind one interface, the
session screen draws a pane in the transcript's slot, and the first paint is this D3's replay. The hub half stays
unowned, and a session on another machine therefore has no pane: the screen says so in one sentence rather than opening
a socket that would hang.

## What this does not measure

- **No browser has opened a session.** The node test's headless emulator is the measurement of "the screen comes back";
  the app's own pane, its scrollback and its cost on a phone are `web/`'s and nobody's yet. **Amended by ADR-0142:**
  the app's pane exists, with a node test over its interface and the same headless emulator over the bytes — and "no
  browser has opened a session" is still true, so what no test says is that xterm draws a character where the pty put
  it, or that a phone's keyboard shrinks its box.
- **The replay's cost against a real pty** — a gigabyte of `yes` replayed to a phone — is nobody's measurement. What is
  measured is the mechanism, at two layers: the bytes a pane receives end to end through a socket, in
  `tests/terminal_replay.rs`, and the two rules a socket is not needed for, in `http/terminal.rs`'s unit tests — the
  dedupe (`delivered`) and the page split (`page_messages`).
- **The lag-during-replay path through a socket** is not driven end to end: it needs a pane that is reading, a ring of
  64 chunks and a producer faster than the socket, which is a race rather than a fact. What is pinned is that a lag
  arrives as `Lagged` rather than as a gap (`a_lagged_subscription_is_a_close_rather_than_a_gap`) and the per-chunk
  rule the recovery resumes under; the four lines that turn one into the other — `continue 'record` — are unmeasured,
  and the ADR says so rather than claiming a test it does not have.
