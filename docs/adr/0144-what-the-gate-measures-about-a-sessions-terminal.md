# The gate boots a session's terminal, and the seven transcript cases go

ADR-0135 made the session's screen a terminal in place of the transcript, ADR-0137 put the pty inside the container
with pi on it, ADR-0138 built the pane's channel, ADR-0139 the grid, ADR-0140 the durable record and the replay, and
ADR-0143 put the chrome around it. The gate followed none of that. Its serve phase still carried seven cases whose
subject was the transcript's frames, written when a prompt was the only way into a session, and no case had ever
opened a pane: what the terminal's route was measured by was `tests/terminal.rs` and `tests/terminal_replay.rs` against
a stub's stand-in terminal, and what a **real** session's pty cost was nobody's measurement — ADR-0138 says so in its
own "what this does not measure" list. This is the case that measures it, and the decision about the seven cases the
terminal replaced.

## The decision, in a line

`scripts/verify.sh` gains `case_terminal_pane`, which drives a real container's pty from the shipped artifact through
the pane's WebSocket and reads every answer back **from the terminal**; the seven serve cases whose whole subject was
the transcript are deleted, and each of their claims is named here with the test that owns it now.

## D1 — the case is the artifact, a real daemon, and five panes spoken by hand

`case_terminal_pane` sits beside `case_terminal_chunks` in `serve_cases`, because the two are the terminal's two
halves: the recording with nobody attached, and the pane an operator has.

**Its image is a stand-in, and the stand-in is a shell.** A session's `pi` is whatever its image supplies, and a real
`pi` needs a provider key and the network, so the case builds a throwaway image from `HOLOSMITH_TEST_IMAGE` with one
layer that puts a script at `/usr/local/bin/pi`. The script answers `--version` with `pins/pi.txt` — the launch
asserts that against the pin, and this file reads the pin rather than repeating it — prints one banner line, and then
**runs every line typed at it** on the pty with `eval`. That is the whole trick: `stty size` typed at the pane is
answered by a shell in the container asking the kernel for its winsize, and no number Holosmith keeps is ever read.

**Its client is python3, written once.** `pane_client` writes `$WORK/pane.py`: the WebSocket framing — masked client
frames, the 7-bit and 16-bit length forms, continuation frames, a close frame read as the pane's end, and a
`settle` that reads a reconnect's record until the stream goes quiet. Each step is a heredoc that imports it and prints
`key value` lines the shell then `check`s, which is `case_preview`'s single round trip grown to several, and
`tests/terminal.rs` carries the same codec test-side for the same reason (ADR-0138). A machine without python3 prints
one `SKIP` naming it.

**Its scratch is a mount source.** The projects root and the data root live under `target/` (`verify-terminal-pane-$$`)
because the daemon resolves bind sources in the host's namespace, and the boot's own socket is `start_serve`'s under
`$WORK`, audited by `unix_socket_fits` — a work dir too deep for `AF_UNIX` is a `SKIP` naming the bytes, and nothing
this case binds is under the checkout.

## D2 — the assertions, and why each one is the terminal's rather than the product's bookkeeping

One create reaches `idle`; five panes are opened over that session's life. Every assertion below is a fact about a
pty, and the sentence says what could not produce it.

- **`handshake`** — `101 Switching Protocols` for a live session. The route, not the terminal.
- **`banner`** — the first bytes a *fresh* pane is handed carry the stand-in's banner. Those bytes are the record the
  launch waited for (ADR-0140), so they are what the pty drew before any pane existed.
- **`echoed`** — the case types `echo HOLO-MARK-$((6*7))` into the pane and finds that string in what comes back. Only
  the pty's line discipline on the far side of the socket can echo what was written into it: no server bookkeeping
  keeps a copy of a keystroke.
- **`computed`** — the same read finds `HOLO-MARK-42`, which is the arithmetic done by the shell the input reached.
  An echo cannot produce it, so the bytes went in **and** a program ran with them.
- **`grid`** — the pane reports `{"cols":100,"rows":30}` as the channel's one control frame (ADR-0139) and then types
  `stty size`; the answer must be `30 100`. This is the resize read from the terminal itself: the server's own grid,
  its registry's published value and the helper's remembered pair are all things a case could assert and none of them
  is what a program on the pty would see.
- **`replayed`** — the first pane closes, a new one connects, and the marker typed before the reconnect is in the
  bytes the new connection is handed *before it says anything*. That is the replay: the record, not a snapshot, and
  the screen it reproduces is the bytes an emulator would fold.
- **`smallest`** — two panes, one at 120×40 and one at 40×12. The pty answers `12 40`: the per-dimension minimum over
  the panes that reported (ADR-0139 D2), read back the same way, and read by the **wider** pane, which is the one that
  has to letterbox. The narrow pane reports first and the wide one reports last, which is what makes this the minimum
  rather than "the newest report wins": a grid taken from the last report would answer `40 120`.
- **`shared`** — what the narrow pane types, the wide pane reads. Two panes are two handles on one terminal, so the
  loser of the width argument is not a corrupted screen: it is the same bytes, and it recovers nothing because it
  lost nothing.
- **`restored`** — the narrow pane closes and the pty answers `40 120`: the minimum is recomputed when a
  registration is released, which is the half of the rule that gives a laptop its window back.
- **`evicted/container_gone`** — a second create at the cap of one evicts the session and `docker inspect` stops
  finding its container. That is this gate's ordinary check rather than a terminal fact, and it is asserted first so
  the two below are facts about a terminal that has ended rather than a race with `docker stop`.
- **`stopped/kept`**, **`stopped/close`** — a pane opened on that session is handed the record (the marker from the
  first half is in it) and then closed with code `1000` and the reason `the session's terminal has ended`. **This is deliberately not
  `no_terminal`**: that code is a session whose terminal never launched (ADR-0138), while a terminal that has *ended*
  replays and closes on purpose (ADR-0140) — the "the phone slept for a day" case. The assertion is the pane's own
  last frame, which is what a browser is told too.
- **`resumed`** — `POST /resume` brings the session back with a new container and a new pty, and a pane on it types a
  different marker and reads its computed answer. "The pane is back" is the same two facts as the first half, on a
  terminal that did not exist a moment earlier.

Everything else the case touches — the row's status and reason, the container's absence — is this gate's ordinary
`wait_for_*` and `docker inspect`, and is named as such rather than counted as a terminal fact.

**Amended by ADR-0180:** it is six panes, and three of the assertions are new. D1's heading and D2's first sentence
say five; the panes are `one`, `big`, `small`, `resumed`, `ended` and `again`, and the fourth is the one opened at
`?since=<mark>`, where the mark is the last seq `big`'s frames named. The three the list above does not have, and the
sentence each one says:

- **`resumed_quiet`** — a pane opened at `?since=<mark>` is handed the record's **remainder** and not its beginning:
  the launch's banner and the first pane's marker are absent from what it is sent before it says anything. A replay
  delivers both in its first page, which is what makes this the assertion that tells a resume from a replay.
- **`resumed_next`** — the bytes that pane types come back through the new pty: `RESUMED-7`, computed by the shell the
  input reached. A resume that answered with a stream and left no terminal behind would not produce it.
- **`resumed_mark`** — the frame after those bytes names a seq **above** the one the pane asked from. So the mark
  moves with what is drawn, which is the whole of what a connection may resume from (ADR-0180 D2).

The `resumed` in the list above is the other fact and keeps its name: it is `POST /resume`, not a resume from a mark.

## D3 — what it cannot measure, by name

- **A browser.** No emulator is in this case, so "the screen" is nobody's measurement here: the case proves the bytes
  and the grid, and what an emulator folds them into — colours, the letterbox, a cursor — is `web/`'s, measured by
  `npm test` where a renderer can be asserted (ADR-0142).
- **A real agent's screen.** The stand-in is a shell. What pi draws on a pty is pi's, and the case deliberately does
  not depend on a provider key, a model or the network.
- **The app's half of two widths** — reading the grid from the emulator, coalescing reports to one per animation
  frame, and a phone's keyboard changing rows instead of scrolling (ADR-0139 D4). The server is measured to be
  unharmed by a client; a client is not here.
- **A pane through a hub.** ADR-0138 records that a hub's forwarding route can answer neither `101` nor tunnel bytes,
  so a browser driving a peer's session through a hub gets no pane. Nothing measures it because nothing provides it.
- **What a pane costs in bytes.** The record is streamed, not bounded, and this case's screen is small on purpose: a
  session that printed a gigabyte is ADR-0140's cost and not this case's.

## D4 — the seven deleted cases, and what owns each claim now

Each of these measured the transcript — the frames D1, D6 and D7 of ADR-0135 left with no producer in the product,
because the prompt box is gone and a `POST …/prompt` on a docker session ends that session in `error` (ADR-0137).
What a stub session's turn still produces is the gate's own fixture, so a case over it measured the fixture. They go,
and their claims live where they can fail without a daemon:

| Deleted case | What it proved | Where that is measured now |
|---|---|---|
| `case_prompt_turn` | a prompt's 202 is a `running` row; the turn's frames arrive in order and the turn settles | `tests/turns.rs` (`a_prompt_answers_the_running_row_and_a_second_prompt_is_refused`, `the_stream_carries_the_scripts_six_kinds_in_order_and_the_turn_settles`, `the_turn_settles_the_session_and_moves_last_active_at`) |
| `case_event_coalescing` | a delta row per committed run of deltas, never more rows than frames, one message id per turn, the text whole and in order | `tests/turns.rs` (seven scripted deltas below the commit window) and `tests/events.rs` (`a_five_thousand_delta_burst_is_a_handful_of_rows_and_the_same_text`, `coalescing_never_crosses_a_message_a_kind_a_session_or_a_frame`) |
| `case_tool_output` | the tool-output route serves a stored file, and a name that cannot be a filename is refused rather than joined to a path | `tests/tool_output.rs` (`the_endpoint_serves_the_file_the_pump_wrote`, `a_capped_file_is_served_with_the_marker_the_reader_needs`, `an_id_that_cannot_be_a_filename_is_not_a_file_to_read`, `a_session_the_table_does_not_hold_and_a_file_that_is_not_there_are_the_same_answer`, `a_deleted_sessions_output_is_not_reachable`) |
| `case_tool_image` | the tool-image route serves a stored image's own bytes with its own type, and refuses a name that is not one | `tests/tool_output.rs` (`the_image_route_serves_the_bytes_the_pump_stored_with_the_type_the_file_has`, `an_image_id_that_cannot_be_a_filename_is_not_a_file_to_read`) |
| `case_compaction` | a message older than 24 hours folds into one `message.snapshot`, and a client that connects afterwards is replayed the snapshot instead of the deltas | `tests/compaction.rs` (`an_old_message_becomes_one_snapshot_holding_the_whole_text`, `a_replay_through_the_compaction_boundary_renders_the_same_transcript`); the artifact half — a restart folding an aged log — owns nothing (below) |
| `case_history` | a replay under `history_window` is cut with a `history.truncated` frame naming the cursor, and `events/history?before=` answers the page below it | `tests/history.rs` (`a_new_client_gets_the_windows_oldest_message_and_a_truncation_frame`, `a_page_returns_the_events_below_the_cursor_in_order`, `a_page_does_not_shift_when_events_arrive_above_it`) |
| `case_usage_survives_resume` | the turn's two token counts are a column that survives an eviction and a resume | `tests/token_budget.rs` (`counts_survive_a_stop_and_a_resume`) |

**Amended by ADR-0147: every row of the table above is retired, and so are eight cases this ADR's gate still ran.**
The rows — `case_prompt_turn`, `case_event_coalescing`, `case_tool_output`, `case_tool_image`, `case_compaction`,
`case_history` and `case_usage_survives_resume` — measured a rendering nothing produces, and the tests they point at
(`tests/turns.rs`, `tests/events.rs`'s coalescing half, `tests/tool_output.rs`, `tests/compaction.rs`, `tests/history.rs`,
`tests/token_budget.rs`) went with it. The live cases that went this release are `case_prompt_bad_body`,
`case_prompt_unknown_session`, `case_abort`, `case_abort_on_an_idle_session`, `case_steer`,
`case_steer_on_an_idle_session`, `case_push` and `case_docker_turn`. What is left of the table is the record of a gate
that measured a rendering nothing produces; the terminal cases below are the screen's own, and they stayed.

**Amended by ADR-0146:** the last row's claim owns nothing now. `tests/token_budget.rs` went with the tally it measured
— the frame that added to it retired with the transcript's other records, so `usage_in`/`usage_out` are read and never
written — and with the columns frozen there is no count left for an eviction and a resume to survive. What is measured
in their place is the row itself: the two keys stay in the body's pinned key set (`tests/sessions_api.rs`,
`tests/session_repository.rs`), which is a claim about a client's API and not about a tally.

**Three helpers went with them**, because each had exactly one caller among the seven and none elsewhere:
`usage_of` (the tally reader), `age_session_events` (the one thing the gate could not do through the API — push a log
into the past) and `wait_for_snapshot` (the fold's poll). Their two surviving siblings — `terminal_record_of` and
`expected_stop_of` — keep the stdlib reader, and the comments that named the deleted ones now name a reader that
really does open the database read-only (`terminal_record_of`, `drain_row`), which is the half of that shape a live
`app.db` depends on: `expected_stop_of` itself opens it read-write.

**What owns nothing.** Each of the seven also proved something about the *shipped artifact* rather than about the
rule it measured: that the route is in this binary's table and reachable off this data root, with the guards as they
ship (the tool routes), that a booted server cuts its replay and pages below the cursor (history), that a restart with a
day-old log folds it at once (compaction), and that a stub's turn reaches a booted server's stream in order (the prompt
and the coalescing pair). Those halves have no owner now. They are not restated as a gap to fill here because every one
of them is a fact about a mechanism the product retired: nothing in the app asks for a transcript, the prompt box is
gone, and the tool routes still ship but nothing writes the files they serve. The two terminal cases and the rest of
the serve phase keep measuring the artifact itself; this paragraph is the record of the seven facts that went with the
frames.

**Nothing kept the transcript alive.** `case_prompt_turn` was the session's first turn, and no later case needed it:
`case_abort` and `case_steer` prompt their own turn before acting on one, `case_prompt_bad_body` and
`case_prompt_unknown_session` read the body and the row rather than a turn, and the shared session that later cases
name is only required to be `idle`. `case_event_coalescing` created and deleted its own session before
`case_create_session` for a cap-of-one reason that went with it. What stays and still names the prompt route —
`case_docker_turn` — keeps its subject: the refusal sentence a docker session answers with is still produced.

**The records that still name them are left standing.** ADR-0019, ADR-0031, ADR-0032, ADR-0033 and ADR-0053 each
cite a case this change deletes — a decision's own evidence, which is what an ADR is. Rewriting them would rewrite what
each decided, so this file is where a reader meets the deletion, and the code comments that pointed at
`case_compaction` for the gate's own arm now say what is true instead.

**What did not go.** `case_token_budget` stays, because its subject is a policy about spend and not the transcript: a
ceiling ends the turn that spends it, and the case asserts the reason and the row's counts, not the frames.
**Amended by ADR-0146:** it went too — `max_session_tokens` left the config with the tally it compared against, so the
case and its subject were deleted together rather than emptied.
`case_terminal_chunks` stays untouched: the recording with no pane attached is the other half of the terminal and is
not a transcript claim.

## D5 — the prose that moved with it

`scripts/verify.sh`'s own header enumerates what the serve phase measures, and it gained the terminal's two cases and
lost the sentences about a prompt's turn, a turn's deltas coalesced and a timeout that bound a turn. `AGENTS.md`'s
"Build and gates" paragraph says what the boot of the artifact measures about a session's terminal and what it
deliberately does not.

## D6 — the durable record's schema, guarded in two places rather than one

The schema half of this change is two facts about two different schemas, and neither checks the other:

- **`docs/schema/previous.sql` is the release being left**, and that is 0.1.2 at schema 8. It is refreshed from that
  release's own database on the machine this repository is deployed on (`scripts/schema-snapshot.sh` over its
  `data/app.db`, which that script opens `?mode=ro`), so its provenance line says `0.1.2, schema 8` and its five
  tables are the five that release shipped — **no `terminal_chunks` and no `sessions.last_chunk_seq`**, because the
  recording's migration is this release's and a snapshot is not this build's schema.
- **The named guard is about this build's schema instead**: `tests/schema_previous.rs`'s
  `the_recording_a_sessions_terminal_is_replayed_from_is_in_this_builds_schema` reads `terminal_chunks` and
  `sessions.last_chunk_seq` out of what this binary's migrations apply, so a migration set that loses either — or a
  `SCHEMA_VERSION` that stops agreeing with the files — fails that file.

**An added table cannot be guarded through `previous.sql` at all.** The subset test asks only that every table and
column the snapshot names still exists, so an addition is invisible to it in both directions: a release that added
`terminal_chunks` and one that dropped it again both pass, and a snapshot taken from a database older than the
addition would not name the table either. Pinning it in the snapshot would also make it a table a *later* contract
migration may never drop, on the strength of a release that never shipped it — which is the one thing that file's
header says it must not be.

## What this does not measure

- **What the case costs in the gate's own run.** Measured by hand on this host, warm, it is 19 s — a throwaway
  image build whose layer the cache answered, four container runs (the create, the second create that evicts it, the
  resume, and the launch's `pi --version` probe) and one image removal (`docs/gate.md`). A run of
  `scripts/verify.sh` is where that number becomes the gate's.
- **Whether a real pi's screen survives a resize.** A pty's winsize is the terminal's, and what a full-screen program
  redraws after `SIGWINCH` is that program's — `tests/pty.rs` measures the frame, and the case measures the kernel's
  answer, and neither measures pi's rendering.
- **The record's bound.** Nothing here says what a session that printed a gigabyte costs a phone; ADR-0140 decided it
  streams and this case does not reopen it.

## Consequences

- The serve phase gains one case that needs a daemon, an image and python3, and loses seven that needed a stub and a
  scripted turn. `scripts/verify.sh`'s case count moves and its last line still reads `verify: <n> assertions, ok`.
- A pane's facts about a real pty are now asserted where a change to the helper, the frame protocol or the grid's
  rule can break them: `agent.rs`'s unit tests say what a frame is, `tests/pty.rs` what the kernel does with it, and
  this case that a shipped server, a real container and a browser's own messages agree.
- The `no_terminal` code has a measured distinction now: a terminal that never launched is refused, and a terminal that
  has ended is replayed and closed. The case asserts the second, and its comment says why it is not the first.
- Nothing in the binary, the config or the wire changes: this is one case added, seven deleted, and the places that
  named them.
