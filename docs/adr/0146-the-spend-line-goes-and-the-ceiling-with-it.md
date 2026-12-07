# The spend line goes, and the ceiling goes with it

ADR-0135's D7 answered the screen's half of this: **Holosmith stops printing a number it does not compute**, because a
spend read out of another program's file on a timer is a number whose freshness, units and arithmetic belong to that
program, and a screen that restates it invites an operator to budget against it. The number was `message.end`'s
`usage`, so it retired with the rest of the transcript's records.

What D7 left open was the second half, in one sentence: with no usage frame there is no tally, and `max_session_tokens`
becomes a bound that can never fire. This ADR is the decision about that bound, and about every machine name the deleted
number was spelled with.

## The ceiling leaves the config, because nothing is left for it to compare against

The tally and the ceiling are one mechanism and they fall or stand together. The writer added each `message.end`'s
`usage` to `sessions.usage_in`/`usage_out` inside the transaction that assigned the event's seq (ADR-0027), the turn
runner polled `spend()` — `usage_in + usage_out` summed in SQL — against `max_session_tokens` every hundred
milliseconds, and climbed the abort ladder with `budget_exceeded` when the sum reached it. Remove the frame and every
one of those comparisons is against a number that stops moving; the only turns that could ever trip a ceiling above zero
would be ones running on a backend that emits the retired frame, and after ADR-0137 a served session has no turn runner
at all — `DockerBackend::start_turn` answers `no_prompt_channel`, so the runner is the stub's path and nothing else.

So `max_session_tokens` is deleted, with the machinery that read it: `Turn`'s `budget` field and constructor argument,
`BUDGET_POLL`, `writer_tick` (whose only reader was the settle's second look), `over_budget`, `settled_over_budget`, the
`select!`'s poll arm and the `fired` guard on it, the config's field, default, validator, schema entry and golden line,
`docs/config.md`'s row (which becomes a **Gone** row, its neighbours' form), and `tests/token_budget.rs`, which is
deleted with its subject rather than emptied.

The other answer — re-point the key at something that still exists — was rejected for the reason D7 gives about the
screen: pi's own session file is the only surviving source, and a number read out of another program's file on a timer
is not a number Holosmith computes. **The operator has lost nothing**: pi counts its tokens and prints them on the
terminal Holosmith handed it, which is where the number was read from in the first place.

Reaching that far has one more consequence, and it is worth stating because it is a deletion nobody asked for: the run's
only climb went with the poll, so `Turn` no longer has a `grace` either. An operator's abort and the disk cap still climb
the ladder — they build their own, from `AppState` — but the runner's copy of `abort_grace` fed one caller that no
longer exists.

What bounds a runaway session is now one thing, and it is the idle stop's terminal-quiet rule (ADR-0141): a session
that prints nothing for `idle_stop_min` with nobody attached is stopped. A session that prints and burns tokens is
bounded by the operator watching it, which is the same answer D5 and D7 gave about the agent's other busy-ness.

## The reason word stays, the way `turn_timeout` stayed

`budget_exceeded` is not a config key and cannot "never fire" the way a ceiling can: it is a free-form `status_reason`
any climb may be asked to record, and the push watcher passes whatever word it is given straight into a notification's
`kind`. That is exactly the argument ADR-0141 used to keep `turn_timeout` after its deadline went, and the two words are
now in the same position, so they are spelled the same way: `push::BUDGET_EXCEEDED` beside `push::TURN_TIMEOUT`, no
longer a re-export of a constant in the module that used to write it. The watcher's trigger table keeps its row, and
`web/src/push.ts` keeps its sentence; a client that knows four words is not harmed by one that nothing writes today.

## The columns stay and the row's two keys stay

The temptation is to finish the job: the columns hold a number nothing computes, so drop them. Three facts say no.

- **The schema is forward-only** (ADR-0009). `DROP COLUMN` is refused outside a contract migration
  (`schema::contract_violations`), and `tests/schema_previous.rs` compares `docs/schema/previous.sql` as a subset, so
  `usage_in` and `usage_out` have to exist for a release that reads a database the release before it wrote. They are
  read, `NOT NULL DEFAULT 0`, and written once at the insert.
- **The row's body is the table's field set.** `Session` is the table's columns in column order, and a struct that
  stopped carrying two of them would be a struct that no longer describes the row it is read from.
- **Its key set is pinned by five records and by the API's clients.** The body is fifteen keys in column order
  (ADR-0017, ADR-0018, ADR-0020, ADR-0038, ADR-0052), asserted as an exact string in `sessions/mod.rs` and as a key
  list in four integration tests. Dropping two keys is a client-visible API change, and this change has no client that
  asked for it.

So both stay, and what changes is what they *mean*: nothing adds to them any more. A session created after this release
reads `0` for ever; a session created before it keeps the number its last `message.end` left, which is a real
measurement of a real past. Both are said in `Session`'s field comment and in the repository's column comment, because a
column that looks like a tally and is not one is the next reader's trap.

## What the operator sees instead

Nothing on the session screen: the meta row loses its span, and a message's block stops drawing `in N · out N` under
its text. **The screen does not restate pi's number in another place to make up for it** — that would be the same claim
in a different font. The terminal is where pi draws what it spent, and it is the same rectangle the agent's output is
in.

`budgetNotice` goes with it. Its sentence — "no usage reported — the token budget has nothing to count" — was the
honest answer to a contingency that no longer exists; there is no budget to have nothing to count.

## Consequences

- **Deleted with their subjects**, and named here so a reader of the old tests finds where they went:
  `tests/token_budget.rs` (ten tests: ADR-0027's eight, plus the real turn ADR-0042 added and the counts-survive test
  ADR-0144 moved out of the gate); `tests/rpc.rs`'s `every_usage_the_fixtures_report_adds_up_to_pis_own_total`,
  the arithmetic test ADR-0042 wrote, plus the `usage` assertion in each of its two fixture replays;
  `crates/holosmith/src/rpc.rs`'s `a_usage_of_nothing_is_no_usage_at_all` and
  `a_message_with_no_usage_ends_without_the_key`; `web/test/transcript.test.ts`'s two `budgetNotice` tests, its
  `spend()` test, its parse-and-apply test for a message's end, and its parse test for a zero report;
  `case_token_budget` in `scripts/verify.sh`, which booted a machine of its own because the ceiling could not be in
  the config every other case shares.
- **Changed rather than deleted**: `tests/fake_pi.rs`'s mapping test keeps its delta and its tool pair and asserts the
  `message.end` carries **no** `usage`; `crates/holosmith/src/rpc.rs`'s completed-message test asserts the same thing
  beside the keys that did stay; and `case_smoke`'s `totalTokens` needle over the fake's replay is gone, because the
  acceptance it came from ("including deltas, a tool call and usage") no longer has a usage half to measure — the
  fixture still records pi's own counters, and nothing in this build reads them. `crates/holosmith/src/fake_pi.rs`'s
  replay test loses the same half: its name and its doc name deltas and one tool round trip, and the `totalTokens`
  assertion is gone, so the unit test and its integration sibling state one acceptance.
- **`StubBackend::omitting_usage` is deleted**, with the `omits_usage` field and the `usage` arm of the stub's script:
  its only caller was `tests/token_budget.rs`, and the `message.end` the stub emits now carries a message id and
  nothing else — which is what makes the frame's doc comment's "no producer" true of the shipped stub too.
- **The gate's two push cases lose their delivered-notification half.** `case_push` and `case_cross_machine` reached
  `budget_exceeded` over HTTP by configuring `max_session_tokens = 1`, and their own headers already said why nothing
  else would work in a daemon-free case: the stub's turn is a fixed script with no failure mode reachable over HTTP, so
  `error` needs a container, and `long_turn` is twenty seconds of spec with no pace key to shorten it. With the key
  gone, that arm has no trigger. **The two cases keep everything that is not a delivery** — the store and its
  refusals, the two machines' own pairs and rows, the hop, the create's path, the `502` and both deletes — and lose
  the receiver, the prompt, the payload assertions, the stream-open suppression and the two dispositions, which all
  need a send. Neither case is made daemon-dependent to keep the arm: a whole-case `SKIP` on a host without a daemon
  would cost the store and the hop as well, which is a bigger hole than the one this leaves.
- **`docs/gate.md`'s event-log group** loses a case (four to three) and its share of the phase's time.
- **`GLOSSARY.md`**: **Usage** is redefined around the two frozen columns and pi's own counts, **Token budget** becomes
  a retired row in **Turn timeout**'s form, and **Spend** is deleted — it named a summed total whose two functions
  (`SessionRepository::spend` and `add_usage`) are gone, and a retired row for a word nobody uses again would be one
  more row to read.
- **No migration, no schema change, no new column, no new config key.** The table keeps two columns it no longer
  writes, which `docs/schema/previous.sql` already records and `tests/schema_previous.rs` keeps honest.

## What owns nothing now

**A delivered notification, from the shipped artifact.** The two push cases proved something a unit test cannot: that
a booted server reaches a real TLS receiver with a token signed by its own pair, a body sealed to a subscription it
stored, and a payload whose `host` is the machine the subscription belongs to — and that an open event stream stops it.
Those facts have no owner now, and the honest record is that they are gone rather than moved: every one of them is a
fact about a *trigger*, and the trigger was the tally this change deleted.

What still measures the shapes is `tests/push.rs`, at the layer that can hold them without a trigger at all:
`the_trigger_table_fires_on_four_shapes_and_nothing_else` for the four `session.status` shapes the watcher reads and
every other shape it declines, `three_triggers_and_the_negative_reach_the_recorder` for the request a push service
receives — `TTL`, `Content-Encoding`, the octet-stream type and a `k=` that is this machine's public key — and for the
payload's `{host, session_id, kind}`, `a_pair_a_real_ecparam_child_generated_signs_a_token_a_second_child_verifies` for
a real `openssl` child on both ends of the signature, `an_open_stream_suppresses_the_send_and_a_machine_with_no_pair_
sends_nothing` for the suppression rule, and `a_gone_endpoint_loses_its_row_and_a_key_problem_keeps_it` for the two
dispositions. The route pair itself — two subscribes, the refusals, the delete — is still the artifact's, in
`case_push` and `case_cross_machine`.

**A tally that survives an eviction and a resume, as a measurement.** ADR-0144's D4 table is the gate's own ownership
record, and it handed `case_usage_survives_resume`'s claim to `tests/token_budget.rs`'s
`counts_survive_a_stop_and_a_resume`. Both are gone with the tally: a count that survives a stop was a fact about a
column the writer added to, and nothing adds to it now, so the row points at nothing rather than at a moved test. What
still holds the columns is the schema and the body's pinned key set — `docs/schema/previous.sql`,
`tests/schema_previous.rs`, `tests/sessions_api.rs`, `tests/session_repository.rs` — and those are claims that two keys
are still *there*, not that a count moves. `case_token_budget` went the same way, with the `max_session_tokens` it
configured.

**The arm comes back with whatever sends a notification next.** ADR-0135 says `push/` retires whole, so the likelier
outcome is that it does not come back at all; what this paragraph is for is that nobody reads the two cases' shortening
as an accident.
