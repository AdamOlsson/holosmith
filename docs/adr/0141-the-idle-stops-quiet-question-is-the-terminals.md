# The idle stop's quiet question is the terminal's, and an attached pane is never swept

ADR-0135 D5 left one policy without a fact to read. The idle stop asked whether a session had been quiet for
`idle_stop_min`, and it asked `sessions.last_active_at` — a column that moved when a prompt did. There is no prompt
any more, and no `agent_settled` to move a row between `starting`, `running` and `idle`, so the row's age stopped
meaning "nobody is using this": it means "the last thing the server wrote for this session was a while ago", which is
true of a session printing a build right now.

This ADR is D5's answer made executable, and it also removes the bound D5 named as having no trigger left.

## The quiet signal is the recorded terminal output

The recording (ADR-0140) writes one row per chunk of a session's terminal, from the reader that receives them, whether
or not anybody is attached. So "when did this terminal last print anything" is a `terminal_chunks` question with an
exact answer, and the sweep's rule becomes: **a session is quiet when the newest chunk it recorded is older than
`now - idle_stop_min`**, or when it recorded none at all.

The statement is `ChunkRepository::last_recorded_at`, and it is in `recording/repository.rs` because that file owns
every `terminal_chunks` read and write — the source-level guard there fails the build's tests if one appears anywhere
else. It reads `SELECT created_at FROM terminal_chunks WHERE session_id = ?1 ORDER BY seq DESC LIMIT 1`: the highest
seq is the row the writer recorded last (a seq is assigned inside the writer's transaction, so it follows the order the
producer queued the chunks), and that is a seek down the composite primary key where `MAX(created_at)` would read a
session's whole recording once per tick per candidate.

The rule itself is `sweeper::quiet(Option<i64>, i64) -> bool`, a pure function with a unit test, because it is the whole
decision and one half of it cannot be pinned any other way: a chunk *before* the cutoff saves nothing, and the producer
stamps a chunk's instant when it records it, so no integration test can write an old one. A session with no recording
is quiet — a terminal that has never printed has nothing to say about a program working in it.

**`last_active_at` is deliberately not moved on every chunk.** Doing that would put a `sessions` write in the recording
writer's hot path, which runs once per pipe read, and it would change what the column means to the sessions list's
order and to the cap's eviction (ADR-0024). Two facts stay two: the row says when the server last did something for the
session, the recording says when the terminal last said something.

`idle` is still the only state the sweep reads, and the query is still `idle_before(cutoff)` — the terminal's answer is
asked of the candidates that query returned, not instead of it. A `starting` or `running` row is not a candidate, which
keeps the table's refusal as the second guard it has always been (ADR-0025).

## A session with an attached terminal pane is never swept

The other half of the rule, and the reason the change is safe at all: a silent agent that is thinking hard looks exactly
like an idle one, and the only fact that separates them without a protocol is that somebody is watching.

The count is `AppState.panes` — the terminal panes' registration, not the event streams' (ADR-0014, ADR-0138). The
distinction is load-bearing: a client following a session's frames is not a person reading its terminal, and exempting
that would quietly disable the policy, because the gate's own `case_idle_stop` reads a session's stream after its stop.
The guard is what counts and the guard's `Drop` is what releases, so a closed tab, a sleeping phone and a killed
connection are all "nobody is attached" without a liveness protocol.

The exemption is read per pass and not recorded, which is why a sweep after the pane leaves does stop the session: the
rule is "attached", not "watched once".

## The transition table is still the one writer

The sweep gained a question; it gained no write. Every state change is still
`Transitioner::apply(Trigger::IdleStop, Some(IDLE_STOP))` — the row first, the backend's `stop` spawned after it, a
refused application an `info` line. The quiet rule is a filter over candidates, and a filter that is wrong makes a
session survive a tick; it cannot make a row say something the table did not.

## `turn_timeout_min` is gone, and what bounds a session now

`turn_timeout_min` put a deadline on a turn. A session's container runs pi on a pty (ADR-0137), and a pty does not say
when a program finished a piece of work, so a served session has no turn for a deadline to bound:
`DockerBackend::start_turn` answers `no_prompt_channel`. A bound that can never fire is worse than a bound that is gone
— that is D5's own sentence — so the key leaves in one edit: `Config::turn_timeout_min` and its `45`, its `KeySpec` row
and setter, `turn::timeout`, the `Turn` constructor's `Option<Duration>`, the runner's deadline arm, `docs/config.md`'s
row (which moves to "Keys that are gone"), the golden defaults and the deploy's config template, `scripts/verify.sh`'s
`case_turn_timeout` and the three config fixtures that set the key, and `tests/turn_timeout.rs` whole — six of its eight
tests were the deadline's, and the other two are accounted for under Consequences.

**What bounds a session that prints nothing for half an hour is `idle_stop_min`**, and it now says so honestly: the
terminal was quiet for half an hour, nobody was attached, and the row is `stopped` with reason `idle_stop` — from which
a resume continues. Before this change that same session was stopped by the same key on a worse signal (the row's age),
so nothing became more aggressive; a session that *is* printing stopped being a false positive.

`turn_timeout` survives as a `status_reason` word. The vocabulary of reasons is free-form — `tests/abort.rs` and
`tests/state_machine.rs` pass literal words — and the push watcher still turns that word into its kind, so it stays a
word a climb may carry and `turn::TURN_TIMEOUT` is deleted rather than renamed: nothing in this build produces it. The
token budget stays exactly as it is, with its own ticket, because `usage_in`/`usage_out` are columns the writer still
adds to on a stub turn.

## Which abort rungs remain

The ladder is two rungs (ADR-0020) and this change does not touch its code, so what it means for a pty session is stated
here because it is what an operator has:

- **Ctrl-C is the ordinary case.** The byte reaches the pty, the kernel's line discipline turns it into `SIGINT` for pi,
  and pi ends. That is not a rung: nothing in the server is asked and nothing in the server decides.
- **Rung 2 is what ends a process that ignores it.** The backend's `stop` is `docker stop --time 10`, so the kill
  follows the polite signal by ten seconds — that is the rung the ladder was written around, and it is what the delete
  of a `running` session, the disk cap and the token budget climb. The row moves `running -> stopped` with the caller's
  reason first, and the resume follows where the caller asked for one.
- **Rung 1 has no command channel to ask.** `clear_queue` and `abort` answer `no_prompt_channel` on a docker session
  (ADR-0137), so for those sessions a climb goes straight to the grace and then to rung 2. The stub backend still
  honours rung 1, which is why the rung and its tests exist.

## Consequences

- `crates/holosmith/tests/idle_stop.rs` keeps its eight tests and gains two: a quiet session with a terminal pane
  attached survives a sweep, and the same session is stopped by a sweep after the guard drops — which is what makes the
  exemption "attached" rather than "watched once"; and a session whose recording took a chunk inside the bound survives
  while a silent session beside it in the same pass is stopped. The "a chunk older than the bound does not save a
  session" half is `sweeper.rs`'s unit test, for the reason above.
- `recording/repository.rs` and `recording/mod.rs` gained `last_recorded_at` with a unit test each side: the newest
  chunk's instant, `None` for a session that recorded nothing, and `None` from a counter sink — the honest answer for a
  terminal with no session behind it.
- `crates/holosmith/tests/expiry.rs` and `crates/holosmith/tests/drain.rs` needed no re-pointing, and that is a fact
  about them rather than about this change: neither sets the deleted key or reaches a turn's deadline. `expiry.rs`
  writes its `running` rows with `set_status`, the raw write its own doc comment says an integration test uses because
  it is the only way to backdate the clock; `drain.rs` walks its rows with the transitioner (`PiReady`, then
  `Prompt`, and `AgentSettled` to settle them), which the table still has — what the pty removed is the *route* that
  applies them in production, not the table's rows. Their subjects are the expiry's snapshot-skip-and-retry and the
  drain's wait-then-stop, and neither is a turn's deadline.
- `crates/holosmith/tests/turn_timeout.rs` had eight tests, and six of them were the deadline's: the three that watched
  it fire, arrive early or be counted per turn, the off switch, the `0`-to-`None` conversion, and the rung 2 climb it
  triggered — whose subject is `tests/abort.rs`'s `the_ladder_forces_the_stop_when_the_agent_ignores_the_abort` all
  along. What did not go with them are the two that were never about the deadline: the ladder's superseded climb
  already had a live copy as `tests/abort.rs`'s
  `an_abort_for_a_turn_that_already_ended_does_not_stop_the_one_after_it`, and the runner's moved to `tests/turns.rs`'s
  `a_superseded_runners_ending_does_not_reach_the_turn_that_followed_it`, because a runner that outlived its turn is an
  ending no endpoint can produce and the generation is what refuses it (ADR-0020).
- `crates/holosmith/tests/token_budget.rs`'s "the first policy to fire is the only one that climbs" becomes "the budget
  climbs once for a turn it ends", because there is one policy left to climb. Its frame is unchanged: the turn outlives
  the trip, so a second climb would reach the stub.
- `AppState::sweeper()` passes `self.panes.clone()` and `self.recording.clone()`, so the registry a pane reports
  through and the sweep's are the same value. `AppState.panes`'s doc comment and `events/registry.rs`'s header no longer
  say nothing reads the count.
- The gate's `case_idle_stop` measures what it measured before and still passes: its session has no pane attached and the
  stub records nothing for a session nobody prompts, so the minute it waits out is a quiet terminal bought with a config
  key. Its own comment now states the two exemptions, so the next reader of the case does not have to find this ADR. The
  served case count falls by one with `case_turn_timeout`, and `docs/gate.md` says so.
- **Not measured by this change**: the recording's growth as a cost of the sweep's new question. `ORDER BY seq DESC LIMIT
  1` is a seek, but a session with a very large recording is a table the sweep now reads from, and its cost per tick is
  nobody's measurement yet.
