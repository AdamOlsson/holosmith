# The container's main process is the helper, and pi runs on the terminal it owns

ADR-0135 decided a session's screen is a terminal and D8 decided the pty's child is pi; ADR-0136 built the helper
(`holosmith pty`) and left the launch line to a later change. This is that change. A session's container now runs
**one** process — `holosmith pty --protocol 1 -- pi …` — and pi runs on the terminal that process owns. Everything
below is what follows from the launch line moving one process down, and the four things that were said to hang off it:
readiness, `session.log`, the exit's reason, and the pi-version assertion.

## The launch, exactly

- **The lifecycle does not change.** `SessionShape::lifecycle()` is still `["-i", "--rm", "--init"]`. `-i` because the
  server holds this process's stdio and its exit code, `--rm` because the container's data is in host directories, and
  `--init` for the zombie reaper. **`-t` is still absent on purpose**: Docker refuses to attach a terminal to a caller
  that has none (ADR-0135 D4's measurement), and the terminal is now inside the container, where the CLI cannot reach
  it in either direction.
- **The command is the helper at the path its mount binds**, then `pty --protocol 1 --`, then pi. It is built by one
  function (`agent::command`) from the sixth mount's path, `pty::PROTOCOL` and the row, and the launch line is built
  from that same function: a second spelling of the subcommand, the protocol or the `--` would be a second answer to
  one question.
- **`--approve`, `--model` and `--thinking` stay, and they stay pi's.** They are after the `--`, so the helper's own
  argument parser never sees them. `--approve` because a project's extensions must still load. `--model` and
  `--thinking` because the model picker keeps its meaning: the launch line is still Holosmith's, so the row's two
  values reach the process that reads them.
- **`--mode rpc` and `--no-session` are gone.** `--mode rpc` goes because a terminal renders bytes and there is no
  record to map (ADR-0135 D1). `--no-session` goes with it: interactive pi writes its own session file under the
  seeded pi-home, and that file is what makes pi's own `/resume` work in the terminal. D7's removal of the spend line
  removed the last reason this build would have read the file's contents — but the operator's own `/resume` is a
  terminal feature and it depends on the file being there, and since ADR-0185 every launch carries `--continue`, so
  the same file is what a resumed session continues. It lives in a directory that is already writable and
  already mounted at its own host path (ADR-0039), so keeping it costs nothing.
- **`TERM` is in the launch environment, because it was measured empty.** `docker run` without `-t` gives the
  container no terminal and no `TERM` — `docker run --rm --entrypoint sh pi-agent:local -c 'echo "$TERM"'` answers an
  empty string — and pi draws a full-screen screen, which asks the terminfo database what its terminal can do. The
  value is `xterm-256color`, which the image knows (`infocmp` answers inside it). It is built where
  `PI_CODING_AGENT_DIR` is built, in `SessionContainer::run_args`, and it is **not** in the launch line: the line's job
  is the command, the model and the thinking level, and `TERM` is neither a secret nor the operator's choice.

## What survives, and why

- **The container's lifetime is pi's.** The helper waits for its child, exits with its status, and `--rm` takes the
  container away when the helper ends. A helper that had its stdin closed hangs its child up and escalates on a clock
  it owns, so a stop, a drain and a delete still end a session in bounded time (ADR-0136).
- **The exit classifier's three rows keep their subject** (ADR-0038). The helper exits with pi's code, so exit 0 still
  means the agent finished and `pi_exit` still means that. A signal's `128 + signo` is the shell's convention and the
  one an operator already reads.
- **`reconcile.rs`'s boot sweep is untouched.** A row that was live when the process died is a row whose container is
  gone, whatever the container ran, and the sweep's assumption is about rows and containers rather than about argv.
- **The credential path does not move.** No provider key is in the environment, the dummy is in the seeded
  `models.json`, and the key proxy stays mounted by directory rather than by file. The helper adds one thing to the
  container and takes none away: a read-only bind of this binary, which carries no secret.
- **The pi-version assertion stays where it is.** `agent::image_version` asks the image's `pi --version` in a container
  of its own, once per image per process, *before* the launch, and `agent::version_check` compares the answer with
  `pins/pi.txt`. It is independent of the launch line: it is a question about the image, and a session whose image runs
  another pi than this binary nothing is built for fails at the container step with a sentence. What the old `get_state`
  handshake incidentally proved — that pi is pi — is this check's subject and stays its subject.

## What does not survive: the two facts the pty merges

**stderr stops being a stream of its own, and it is the terminal that merges it — one layer lower than expected.**
Docker allocates no tty, so the container's stderr is still the CLI's pipe on the server's side; what changed is inside:
pi's stdout and pi's stderr both point at the pty's **slave**, so pi's stderr is in the terminal's bytes. Two sentences
were re-derived from that:

- **`session.log` is the launch line and then the terminal's bytes.** Not "the session's stderr and the server's launch
  line": the file holds what the helper's process printed, escape sequences and redraws included, because that is the
  stream. `docker run`'s own stderr — Docker's sentences and the helper's refusals — is appended after it, because a
  launch that never reached the container has nothing on the terminal at all.
- **The `error` row's reason is the exit code and the last thing the terminal drew.** Not "the last stderr lines":
  there is no separate stream to take them from. The code comes first because it is the fact the terminal cannot tell —
  a program a signal killed draws nothing of its own death, and `137` is the operator's whole clue. The lines are
  **what the terminal showed** rather than the raw tail: escape sequences are removed, a carriage return means "overwrite
  this line" so only what followed the last one survives, and blank lines are dropped. A progress renderer's forty
  updates become its last one, which is the readable end of a drawing and the only thing a phone can show.

**Readiness stops being a protocol fact.** There is no `get_state` to send and no `response` to correlate, so "ready" is
**the first bytes off the helper**: a program that has drawn something is a program that started. The bound is the same
thirty seconds, and it is the launch's rather than a sleep's — a process that draws nothing is a failed session with a
sentence. The one state a naive version of this gets wrong is measured and handled: a program that drew and then quit
*before* the provisioner asked was ready, so "drawn" is sticky and "the stream ended" means only "ended without drawing".

## Consequences

**A prompt typed at a docker session ends that session in `error`.** The container's main process has no command
channel, so `POST /api/sessions/<id>/prompt` — and `steer`, `clear_queue` and `abort` with it — answers one sentence,
and the turn runner records it:

> the prompt ended this session: pi runs on the session's terminal, which has no input channel yet — resume the session
> and retry when typing reaches the terminal

It is truthful rather than "unavailable", because the row is what an operator reads on a phone, and the row is still
resumable. This is for one milestone step: the terminal's channel is where typing arrives, and this ADR does not
pretend to be it.

**`rpc::pump` is deleted, and `rpc::Mapping` has no caller.** The mapping's pure half and its five committed fixtures
stay: they are the measured record of what the transcript's frames were, and anything that needs those frames again
should replay them rather than rewrite them. `agent::Agent` lost its JSONL reader and its command writer with the same
stroke, and gained the helper's client: the terminal's bytes out, a bounded frame writer in.

**Smoke's claim is smaller, and it is stated as it is.** A candidate launches the helper, runs pi on the terminal,
records the bytes and classifies the exit. What is given up is *a turn produced the recorded frames*: it is gone with
the records. The fake `pi` keeps its JSONL replay for the tests that still drive it, and its terminal behaviour is an
**explicit flag** the smoke image's wrapper passes — a program that behaved differently because its output was a pipe
would be a session that behaves differently under a promotion than under the tests. **The report changed with it**:
`smoke::Report` was `{frames, deltas, in_tokens, out_tokens}` and is now `{bytes, reason}`, and the run's printed line
went from `smoke: turn: … one tool call, usage …` to `smoke: terminal: … bytes drawn after the launch line, and the row
stopped with pi_exit`. The deploy cases stay green because they read the word (`deploy: smoke: ok`), and `case_smoke`
reads the new line because `scripts/verify.sh` was edited with this change — not because nothing moved.

**The resize frame has a writer and a caller.** `Agent::resize` encodes `TAG_RESIZE`, its bytes are measured, and what
sends one is a pane's loop: the session's effective grid is the smallest attached pane's, so a session with two panes
draws at the one both can show and a session with none draws at the helper's 80×24 default (ADR-0139). That default is
still what a pane that has not painted yet leaves in place, which is a real grid rather than a zero-column one.

**One verb gained a root exemption, and only one.** The helper runs inside a session's container as the data root's
owner, which may legitimately be uid 0, so the root refusal lets the typed command's **first word** `pty` through. It
writes no file of this machine's, and every other verb stays refused (ADR-0090's amendment, `tests/root_refusal.rs`).

## What this does not measure

- **The durable replay is still nobody's.** This ADR is the launch, the log and the exit, and its container case
  measures those — the launch words, the terminal's bytes and the two exit rows — with a `pi` the test controls,
  because the image's pi is a TUI that would have to be typed at. The channel is ADR-0138's and the grid that reaches
  the pty through it is ADR-0139's.
- **The scrollback and the quiet rule are later changes'.** `session.log` is a tail (64 KiB),
  not the recording ADR-0135 D2 decided: durable output and replay are a later issue's, and this one neither grows the
  schema nor writes a row for a byte.
- **`pi-agent:local`'s real pi drawing is measured by `tests/agent.rs`**, whose launch test provisions a real session
  through the backend with the static artifact and asserts three facts: the **pi step answers `Ok`** (which it does
  only when the terminal drew, so this is readiness), the log's first line is the launch line naming the helper's
  protocol and pi's flags, and the **exit's report carries an escape sequence** — the terminal's tail, which is what
  `Exits::record` appends to that log (`tests/exit.rs` measures the append). Measured on this host: pi's screen is
  about five kilobytes of a full-screen interface, and pi **stays on its terminal** in a session's shape, so the test
  stops the container rather than waiting for the agent to quit. The row reaching `idle` is the *provisioner's*
  transition and is asserted where it is written, not here; whether the screen is *legible* is the operator's eye and
  not a robot's.
- **A test that launches a session has to name the helper, and that is a seam rather than a fact about production.**
  The container mounts `pty::binary_path()` — the running binary — so inside `cargo test` it would mount the *test
  harness*, which is not this program and cannot be. Two things follow. `SessionContainer::of_named` and
  `DockerBackend::with_helper` take the path a test names, `SessionContainer::of` and `DockerBackend::new` keep
  today's signatures and delegate with `pty::binary_path()`, and production calls only those: one derivation of the
  path, and no environment variable in product code for it. And the artifact a container *can* run is the release's
  own static file, so both container tests look for `HOLOSMITH_TEST_HELPER` or `dist/<triple>/holosmith` and print one
  `SKIP` naming `scripts/build.sh` when neither is there — a debug build is dynamically linked against this host's
  glibc and a Debian-based image answers `weak version 'GLIBC_2.39' not found`. The gate's own measurement of a
  launched session, with the artifact it has just built, is the smoke run.
- **On a cold tree those two cases SKIP inside the gate too.** `scripts/verify.sh` runs its `cargo test` phase
  *before* `scripts/build.sh`, so `dist/<triple>/holosmith` does not exist when they run: `tests/agent.rs`'s launch test
  and `tests/container.rs`'s print their one `SKIP` line, and the gate's coverage of the same facts from the shipped
  artifact is `case_agent_launch` (the launch words, and a killed container's `error` row) and `case_smoke` (`stopped`
  with `pi_exit`). A green cold gate is not those two cases having run.
- **`--approve`'s effect is unmeasured until there is a channel.** The flag is on the launch line and asserted there,
  but what it *does* — pi loading a project's `.pi` resources — was measured by asking pi for `get_commands`, and
  nothing asks pi anything now (ADR-0039's argument is unchanged; its evidence is gone with the RPC channel). It
  returns with typing, the same way V3's end-to-end does.

## Amendments this record makes

- **ADR-0135** — D8's "the launch line is still Holosmith's" is now built, and its "what this does not measure" is
  spent: the old five-word `COMMAND` is gone in favour of `agent::PROGRAM` (the program the terminal runs) and
  `agent::command` (the whole argv, helper first), the helper has a caller, and the readiness, log and reason items it
  listed as open are this file's.
- **ADR-0136** — its "the launch line, and everything that hangs off it" is answered here, and its "the root refusal
  runs before the helper does" is the amendment above.
- **ADR-0038** — its three rows keep their subject and the flag; the reason's *material* is the terminal's drawing.
- **ADR-0039** — the command changed, the fifth mount became the sixth (ADR-0136), and readiness and the version
  assertion are stated above. The allow-list launch line, the attached `-i` and the `--approve` reasoning stand.
- **ADR-0090** — one verb is exempt from the root refusal, read from the typed command's first word.
- **ADR-0081** — the smoke run's subject: it asserted the frames a recorded turn produced through the history page
  (`smoke::assert_frames`), and it now asserts the launch line, the terminal's bytes and the row's clean exit
  (`smoke::assert_terminal`). The command's exit codes, the smoke config, the recipe label and the "no provider call"
  promise are unchanged. **The function is `scripts/smoke.sh`'s `judge` now (ADR-0148)** — same three facts, same three
  sentences — and the codes, the config and the label moved with it.
