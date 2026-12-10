# The transcript retires, and a session's record is its terminal's bytes

ADR-0135 decided the destination: the session screen is a VT emulator, a pane's bytes are the agent's output, and
the transcript that used to be the screen's subject would retire when the terminal worked. ADR-0137 put pi on the
terminal the helper owns, ADR-0138 gave typing a channel, ADR-0140 recorded the bytes, and ADR-0144 measured the
result. The replacement has been measured, so this is the deletion: the record mapping, its five recorded turns, the
compaction pass, the turn runner, the abort ladder, the tool-output store and the whole notification channel.

It is one decision because it is one subject — **what is a session's transcript** — and because every piece above is a
producer or a reader of the answer this ADR gives. Two ADRs are superseded outright: ADR-0018 (the transcript's event
contract, one block per message id) and ADR-0019 (the turn runner and the backend's events). Everything else here is a
line in an ADR that touched them.

## D1 — A session's transcript is its terminal's byte stream, and the screen is a VT emulator

The terminal's recorded output is `terminal_chunks` (ADR-0140): the pty's bytes, per session, replayed into a pane.
That is the transcript now. There is no second rendering of the agent's work, no folded message with a text and a
thinking node, no tool block, and no turn boundary — because none of those is a thing the terminal knows.

What follows from that, said plainly, is that **Holosmith no longer parses what the agent prints**. It does not know a
message began, what a tool call was asked for, or how long it took. Everything an operator reads about the agent's work
is the agent's own rendering on a screen built to show it, which is also what makes a new agent's output arrive without
a release: nothing here has a record to learn.

## D2 — The seven kinds a session's log could carry retire; `session.status` and `error` stay

Deleted with their producers: `message.delta`, `message.snapshot`, `tool.start`, `tool.end`, `message.end`,
`turn.start`, `turn.end`, `turn.steer`, `turn.error`.

Two kinds have a producer that is not the agent: `session.status`, which the transitioner emits for every state change
and every provisioning step (ADR-0016), and `error`, the machine's own frame. `error` has exactly **one** producer, the
per-session disk cap (`disk_quota`, ADR-0069); the drain is not one — its `server_restart` reason rides on the
`session.status` transition the table writes (ADR-0060). Both kinds stay, so the event log, its one writer, its seq rule
(ADR-0013) and its SSE stream (ADR-0014) all stay.

**A session's log is now tens of rows.** It holds the transitions of its life, not a turn's text, so a replay carries
the whole log and there is no window to compute. ADR-0033's truncation and pagination go with the message kinds they
counted: `history_window`, the `history.truncated` frame, `GET /api/sessions/{id}/events/history`, the "Load earlier"
button and the turn numbering a windowed replay had to be told about. A rule whose subject is "the 50th most recent
message" has no message to count.

## D3 — Coalescing has nothing to coalesce

ADR-0031's rule — consecutive `message.delta` rows of one message and kind become one row inside a commit — was the
writer's only reason to look inside a batch. With no delta there is nothing to merge, so the writer commits the batch it
collected and reads no payload. The 25 ms commit window stays: it is a latency ceiling on a transaction, not a merge
rule. **ADR-0031 keeps its history and loses its subject.**

## D4 — Compaction goes, and the seq rule it needed stays true

ADR-0032's pass folded a message's old deltas into one `message.snapshot`; with no deltas there is nothing to fold, so
`compactor.rs`, `EventRepository::compact`, `Compaction`, `tests/compaction.rs` and the `serve` task that ran it are
deleted.

Two things it taught are kept, because they are facts about the log rather than about compaction: a seq is **strictly
increasing with gaps** and is assigned from `sessions.last_seq + 1`, never from `MAX(seq) + 1` — a delete removes rows
too — and a snapshot row was written at the seq of a row it replaced, which is why no reader may assume a seq is
densely packed. The schema's `usage_in`/`usage_out` and `turn_generation` columns stay: migrations are forward-only
(ADR-0009), the previous release still reads and writes them, and `tests/schema_previous.rs` refuses their removal.
`usage_in` has had no producer since ADR-0146; `turn_generation`'s last one was the turn runner, which D5 deletes. Both
stay dead for one release and go in a contract migration, with `push_subscriptions` (D6), the release after this one.

## D5 — The turn path retires with its kinds: no prompt, no abort, no steer, no runner

The prompt route had no channel at all on a Docker session (ADR-0137 answered `no_prompt_channel`), and its four
readers were the transcript's frames. With the kinds gone, the whole path goes: `POST …/prompt`, `…/abort`, `…/steer`
and their bodies and sentences; `crate::turn`; the abort ladder in `crate::ladder`; `SessionBackend::start_turn`,
`steer`, `clear_queue` and `abort` with their stub and Docker arms; the stub's thirteen-frame turn script; and
`TurnEnd`.

Typing reaches a session through its terminal's one WebSocket (ADR-0138), and what used to be `abort` is the terminal's
own Ctrl-C. The transition table is **not rewritten**: `running`, `prompt`, `agent_settled`, `abort_completed` and
`abort_ladder` keep their rows, and nothing produces them any more. A row a database already holds in `running` — from
a release that ran turns — is still admitted by `unexpected_exit`, `pi_exit`, `crash_recovery` and `delete`, which is
what a forward-only schema and a resumable row require.

The disk cap (ADR-0069) keeps its policy and loses the arm that ended a `running` turn: its candidate set is `idle` rows
with a worktree, stopped through the table's own `disk_quota` row. The delete flow (ADR-0023) keeps its steps and loses
the one that ended a turn before the snapshot.

**The Changes sheet's two prompt buttons go with the route they posted to.** "Ask the agent to commit" (ADR-0065 D3)
and "Resolve with agent" (ADR-0064 D10) were the last clients of `POST …/prompt`, and a button whose press answers
`404 not_found` is worse than no button: both are deleted with `sendPrompt`, their sentences and their tests, and the
`409 dirty_worktree` sentence now names the session's terminal instead of a prompt the page would have sent. The
agent's half of a merge is typed in the pane, which is what the operator does for everything else.

`abort_grace` goes with the ladder, because a key with no reader is a lie about the machine: the ladder was its only
reader, the stopper writes its expected-stop flag before calling `docker stop` and waits for nothing, and a delete no
longer ends a turn before its snapshot. `docs/config.md` carries it as a **Gone** row, the way `max_session_tokens`
went in ADR-0146, and `Kind::Duration` leaves the config schema with it — the `Duration` type itself stays, because
`holosmith drain --wait` parses one.

## D6 — Web Push goes: there is no turn to notify about, and nobody asked for one

Item 11's notification channel fired on a long turn. There is no turn, so `push/` (signing, encryption, delivery,
the subscription repository), `vapid.rs`, `POST`/`DELETE /api/push/subscribe`, `Pusher`, `/api/health`'s
`application_server_key`, `holosmith key vapid`, `web/src/push.ts`, the service worker, the `/settings` screen, the
`vapid.toml` the deploy's tree phase wrote, and `tests/push.rs` are all deleted. ADR-0071 and ADR-0072 lose their
subject; ADR-0079's screen loses it too.

**The worker is the one item on that list that came back, and it came back without the push (ADR-0163).** Chrome's
installability check wants a worker with a `fetch` handler, so deleting the file turned a phone's "Add to home
screen" into a bookmark shortcut whose tile the launcher draws itself. What returns is `web/public/sw.js` — three
platform statements, no cache and no `respondWith` — and none of this decision's push is in it. What this D6 deleted
is the worker **as the notification channel's second half**, and that half is gone for good.

**ADR-0071's other half stays**, and it is the sentence `doctor` keeps: `holosmith proxy key` runs `openssl s_client`
because the artifact is static and has no TLS stack, so a machine without `openssl` answers `502` for the one route
that reads a provider's certificate. `Check::Openssl` reads that fact now, and `proxy key` is what a `fail` names.

The `push_subscriptions` **table stays** and is not dropped here. `tests/schema_previous.rs` compares
`docs/schema/previous.sql` as a subset, and the 0.1.2 binary still reads the table — expand/contract (ADR-0009,
ADR-0047) forbids removing what a release in the field reads. It is dead for one release; the contract migration that
drops it, `usage_in`/`usage_out` and `turn_generation`, and the snapshot refresh that records what this release gave up,
are the release-after cleanup. `docs/schema/previous.sql` is therefore unchanged by this ADR.

## D7 — What has no producer and no reader goes with them

- **The record mapping** (`rpc.rs`) and the five replayed turns under `tests/fixtures/`: a mapping from pi's records to
  frames has no frames to make. `tests/rpc.rs`'s drift guard goes with its subject, and so does the reason it existed —
  a recording replayed through the production mapping. What a session's output is now is bytes, and the gate measures
  them as bytes (ADR-0144). `holosmith container fake-pi` keeps `--version` and `--terminal` and loses the RPC replay.
- **The tool-output store** (`tool.rs`'s `Store`, `Stored`, `StoredImage`, the caps and the image extensions),
  `http/tool_output.rs`, `http/tool_image.rs` and their two routes: no frame names a tool id any more. `valid_id` and
  `decode_base64` stay, because the egress proxy reads a session id through the first and a header through the second.
- **The web fold**: `web/src/transcript.ts`'s model, its frame parser, the truncation cursor and the paging. The app's
  sentences, labels and paths stay, in `web/src/copy.ts` — they were in `transcript.ts` only because the screen that
  printed them was the one the fold fed. `web/src/scroll.ts` goes too: its subject was "the transcript follows its
  newest block", and a terminal scrolls its own scrollback.
- **The settings screen**: its only section was the per-machine notification rows. What it leaves behind is the
  header's two links (`copy.ts` draws neither now; `main.ts` lists the screens it serves).

## What this supersedes, and what it merely touches

- **ADR-0018 — superseded.** The event contract, one block per message id, and a renderer without a browser: there is no
  block, no renderer, and no wire shape for a message.
- **ADR-0019 — superseded.** The turn runner and the backend's events: there is no runner, and a backend emits nothing.
- **ADR-0020 — its subject is gone.** The abort ladder is deleted with the turn it cancelled.
- **ADR-0021 — its subject is gone.** A steer is a keystroke in a terminal.
- **ADR-0026, ADR-0027 — their subjects are gone.** The turn timeout's deadline had no clock left after ADR-0146, and
  the token budget's tally went with the `usage` frame. Both keys' history stays as the record of a rule that retired.
- **ADR-0017 — one claim is now false.** Its replay sentence ("since ADR-0033 the newest `history_window` messages plus
  a `history.truncated` frame") described a window there is no longer a cut for: a replay carries the whole log (D2).
- **ADR-0031 — its subject is gone.** Coalescing had one kind to merge (D3).
- **ADR-0032 — its subject is gone.** Compaction had one message to fold (D4).
- **ADR-0033 — its subject is gone.** Truncation counted messages (D2).
- **ADR-0040, ADR-0041, ADR-0042, ADR-0043 — their subjects are gone.** The mapping amendment, the tool-output files,
  the usage prohibition and the extension-UI frame all described frames nothing produces.
- **ADR-0069 — half of it is gone.** The disk cap's policy stands; the `running` arm, the ladder rung it climbed and
  its `running` candidate are deleted (D5), so its title's "ends a turn with the ladder's second rung" is history.
- **ADR-0067, ADR-0132, ADR-0143 — a part of each is gone.** ADR-0132 is titled "the transcript follows its newest
  block", which is the file (`web/src/scroll.ts`) this ADR deletes; ADR-0067's Changes sheet loses the two buttons D5
  names; ADR-0143's sentences name `transcript.ts`, and `web/src/copy.ts` is its successor with only the copy in it.
- **ADR-0142 D6 — the half it kept is gone.** "The transcript element stays … both retire together, with the
  transcript's own ticket": this is that ticket, and the element, its frames and their block go with it.
- **ADR-0071, ADR-0072 — their subjects are gone**, except ADR-0071's `openssl`/`proxy key` half (D6) and the
  install's worker at `/sw.js` (ADR-0163).
- **ADR-0079 — its subject is gone.** The settings screen was its decision.
- **ADR-0081 — the replay half only.** The smoke run's first arm drove the fake pi's RPC replay through the mapping;
  what stays is the launch, the terminal's bytes and the exit. `case_smoke` measures those.
- **ADR-0135 — its premise is now fully spent.** "The tree this file is committed to is still the transcript's" is
  false: this is the ADR that retires it.
- **ADR-0141 — untouched.** The idle stop's terminal-quiet rule is what the screen rests on, and it names no kind this
  ADR deletes.
- **ADR-0144 — amended, not untouched.** Its terminal cases are what stayed, and its deleted-case table needed a
  paragraph saying which rows retired with the rendering they measured; that paragraph is at the table.

## What the gate loses, and the one number that moves

`scripts/verify.sh` loses the cases whose subject no longer exists: `case_push`, `case_history`, `case_compaction`, the
six prompt/abort/steer cases (`case_prompt_bad_body`, `case_prompt_unknown_session`, `case_abort`,
`case_abort_on_an_idle_session`, `case_steer`, `case_steer_on_an_idle_session`), `case_docker_turn`, `case_smoke`'s
RPC arm, and `case_pwa`'s service-worker and notification assertions. Three cases that keep their subject were
**retargeted** rather than dropped, because a `running` row is now one an upgraded database carries and the drain, the
reconcile and the merge guard still read it: `case_drain`, `case_drain_restart` and `case_reconcile` write that row by
hand. The terminal cases ADR-0144 added stay, and they are the proof that arrived before this deletion. The run's own
assertion count moves down, and that is the honest signal: fewer facts are true.
