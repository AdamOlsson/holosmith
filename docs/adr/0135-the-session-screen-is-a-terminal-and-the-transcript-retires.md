# The session screen is a terminal, and the transcript retires

**Its remaining premise is spent (ADR-0147):** "the tree this file is committed to is still the transcript's" is no
longer true — the transcript is retired, and its screens are the pane.

The session screen is a transcript today: the agent's output arrives as records, becomes frames, becomes rows,
and the page folds those rows into one block per message. This ADR replaces that chain with a **pty in the
session's container**, a **stream of bytes** to the browser, and an emulator on the other end. It is the
milestone's decision record rather than the milestone's code, so it is written before the work and is amended
by each implementation with what it measured; the tree this file is committed to is still the transcript's.

## What the tree does today, precisely

- **The agent is a JSONL peer on pipes.** `agent::COMMAND` is `pi --mode rpc --no-session --approve`, and the
  container's lifecycle is `SessionShape::lifecycle()`'s `["-i", "--rm", "--init"]` — attached, reaped, and
  removed when it exits. `-i` is passed and `-t` deliberately is not, and the doc comment says why: a terminal
  would wrap pi's JSONL in escape sequences and redraw it. Nothing in the launch allocates a pty.
- **One record becomes at most one frame.** `rpc.rs`'s `Mapping::map` is one record in and at most one frame
  out — no clock, no database, no I/O — which is what lets a committed fixture replay through the code a
  container drives (ADR-0040). `rpc::pump` is the loop around it: it writes the prompt, appends each frame
  through the event writer, writes the `turn.start`/`turn.end` pair itself, and ends the turn on
  `agent_settled`.
- **The writer commits a batch and assigns the seq.** One `std::thread` collects a batch, commits it in one
  transaction, bumps `sessions.last_seq`, and only then broadcasts (ADR-0013). Coalescing merges consecutive
  same-message deltas inside a batch (ADR-0031).
- **The page folds frames into blocks without a DOM.** `web/src/transcript.ts` turns one SSE frame into the list
  of changes the page applies, and `web/test/transcript.test.ts` proves the fold with node's own runner
  (ADR-0018). One message id is one block, a delta is an append, and a snapshot is a replacement.
- **`running` is the agent's own word.** `sessions/state.rs`'s table moves a row `running → idle` on
  `agent_settled` and nowhere else on the ordinary path (ADR-0019). The idle-stop sweeper is the one policy
  that reads that state (ADR-0025): the turn timeout (ADR-0026) is the runner's own deadline and the token budget
  (ADR-0027) polls the row's spend columns, so both go with the runner that carries them.
- **The log is bounded by folding, paging and a spend line.** Compaction rewrites a 24-hour-old message's
  deltas into one `message.snapshot` (ADR-0032); `history?before=&limit=` pages an older turn in (ADR-0033);
  `message.end`'s `usage` is what the row's two spend columns are added from (ADR-0027, ADR-0042); and a tool
  result's pictures are files beside the tool's text, named by `tool.end` (ADR-0041, ADR-0043).

**This document is the milestone's inventory and its decision list.** Each of the eight questions below is
answered with the constraint that decides it, and the answer is a sentence the other issues in the milestone
can build on. Where an answer is a measurement, the measurement is named; where it is a decision with no
measurement yet, that is said in "what this does not measure". Nothing here is built.

## The eight answers

| # | question | answer | the constraint that decides it |
| --- | --- | --- | --- |
| D1 | Does the agent still speak records? | No: `--mode rpc` goes, `--no-session` goes, and pi runs interactively on a pty. | A VT emulator renders bytes, so there is no record to map and the mapping layer's whole reason is gone. |
| D2 | Is the terminal recorded? | Yes, kept until the session is deleted, with no time bound and no per-session size bound of its own. | The data root's disk budget is the only ceiling there is, and it cannot be a per-session one. |
| D3 | Whose grid wins? | The smallest attached client's. | A phone and a laptop watching one session is the normal case, not the exception. |
| D4 | How does resize reach the pty? | A helper inside the container owns the master, and a resize is `TIOCSWINSZ` on a descriptor it already holds. | The daemon's own resize routes need an HTTP client this build does not have, and nothing outside a container can write a container tty's input. |
| D5 | What does `running` mean? | The question was wrong: nothing asks whether the agent is busy, and what is asked is whether the terminal has been quiet. | The sweeper is the one policy that reads the row's state, the transition table is still the only thing that moves one, and the turn timeout and the token budget go with the runner that carries them. **Measured by ADR-0141:** the sweep asks the recording for the newest chunk and the pane registry for an attached reader, and the turn timeout went with its subject. |
| D6 | Do the prompt box, steer and abort stay? | No: typing happens in the terminal and abort is Ctrl-C. | Two ways to type into one process is two states to keep in agreement, and the keyboard is the one that is always there. |
| D7 | Does the spend line survive? | No: Holosmith stops printing a number it does not compute. | A number nobody can verify is worse than no number. |
| D8 | Does the terminal also give a shell? | No: the pty's child is `pi`, launched by Holosmith with the row's model and thinking, so the picker keeps its meaning. | A shell does not launch pi, so the picker's two flags would have nowhere to come from. |

## D1 — the agent does not speak records, because there is nothing left to render one into

**No.** `pi --mode rpc` goes and pi runs interactively with a tty; the mapping layer's whole reason is that one
record becomes at most one frame, and an emulator has no frame to receive. A record is a *statement about text*
and a terminal is *text plus the coordinates it was drawn at*: a progress bar that redraws itself forty times is
a dozen `\r`-terminated lines and one visible bar, a readline prompt is a handshake between the program and a
terminal's modes, and neither survives a translation into `message.delta`. That is the constraint, and it is
not a preference about protocols.

`--no-session` goes with it. It was there because a session's own state is Holosmith's event log and not pi's
JSONL file, and an interactive pi writes its session file because it is interactive — it lives under the seeded
pi-home, which is already writable and already mounted at its own host path (ADR-0039). **Amended by ADR-0185:**
that file is what a resumed session continues, because every launch carries pi's `--continue` — but the build still
names no path into it, since which file that is, is pi's own newest-mtime choice. D7's removal of the spend line
removed the reason this build would have read the file's contents itself; the file's reason now is the conversation
it carries, and the launch hands it to pi rather than reading it.

`--approve` stays, because a project's extensions must still load. Whether they *behave* changes in one way
this ADR records rather than decides elsewhere: an extension's dialog no longer needs cancelling, because a
terminal can answer one (ADR-0043's subject, and the "what is gained" list below).

The milestone took D1 with an asterisk — "pending the shell question" — and D8 is what clears it. The record
below is the answer as it now stands, with D8's section saying plainly that it reverses the shell-only answer
D1 was taken under.

## D2 — the terminal is recorded, and kept until the session is deleted

**The output bytes are stored, bounded by nothing of their own, and replayed through the emulator.** A pty alone
gives a screen that is blank on reconnect: the bytes have already gone past, and nothing but the emulator's own
state can show what they drew — and the emulator this milestone names does not expose that state. So the three
options are: store the bytes and replay them through a fresh emulator, store nothing and hand the operator a
blank screen, or store the emulator's state, which `libghostty-vt` does not expose. The third is not available
and the second is not a screen.

The constraint is the data root's disk budget, and the answer taken there is that a session's own recording has
**no time bound and no size bound**: it lives until the session is deleted, because the delete removes what the
backend owns and the session's own directory is one of those things (ADR-0023). It is worth being precise
about which watchdog that leaves as the only ceiling, because it is a weaker one than it sounds:
`session_disk_soft_gb` measures a session's **worktree** and nothing under `<data>`, so a recording can grow
without ever moving that number, and what actually bounds it is the data root's filesystem with `min_free_gb`
as the machine-wide floor — the check that refuses a create or a resume over it (ADR-0068). That is the
constraint the answer accepted, stated as it is rather than as it sounds.

The cost is two facts about replay. It grows with everything the session ever printed, so **a replay must
stream** — a handler that builds one string per session is a handler that holds a gigabyte twice, once in a
query's rows and once in the string. And a session that printed a gigabyte is one a phone will not want to open
eagerly: the reconnect path has to decide how much history a first paint replays, and if it decides "all of it"
then D2's answer is an answer about storage and not about a screen. The numbers here are the disk's: this ADR
adds no measurement of its own.

## D3 — the smallest attached client wins, and the laptop reflows

**The grid is the smallest attached client's.** The constraint is that a phone and a laptop watching one session
is the normal case and not the exception — a grid that grows to the laptop's width is a phone rendering a
two-hundred-column program, and every line wraps into noise on the screen the operator is actually holding. The
smallest wins because the failure it prevents is unreadable text and the failure it accepts is a laptop showing
a phone's width, which is legible.

The cost is said in the same sentence: a laptop beside a phone sees the phone's width, and its own lines are
narrower than its window. Two things follow. A client that is **alone** is unconstrained, so the grid has to be
recomputed when the set of attached clients changes rather than pinned to the last value it saw — which is a fact the
stream registry already counts (ADR-0014), and the registry is where the count and the grid now live, so the
recomputation is the same release that ends a connection. And a client that disconnects changes the grid for whoever
is left, so a stale count — or a stale entry, the leak ADR-0014's guard exists to prevent — would leave a session at a
width nobody is looking at.

The mechanism is ADR-0139's: the answer is the per-dimension minimum over the panes that have reported, published on
a per-session signal that every attached pane writes.

## D4 — the helper owns the master, and a resize is one syscall on a descriptor it already holds

**The shape is: a helper inside the container allocates the pty, owns the master, and applies a resize itself.**
The server never asks the daemon to resize anything, because the spike measured what asking costs and what it
gets.

The spike's measurements, on this host with Docker 29.9.2:

- `docker run -i -t`, `docker attach`, and `docker exec -i -t`, driven from a pipe rather than a terminal, are
  **all refused** — Docker's own sentence is that it cannot attach stdin to a TTY-enabled container because
  stdin is not a terminal. A server has no terminal, so no shape that asks Docker for a tty is available to it.
- A container given no local terminal gets a **`0 0`** tty rather than 80×24, so "let Docker allocate it and
  leave the size alone" is not a grid at all.
- `stty -F /dev/pts/0` through a `docker exec` **does** resize the container's tty and **does** deliver
  `SIGWINCH` to the program holding it — and what nothing outside the container can do is write that tty's
  *input*. The daemon hands a client the output half and not the input half.
- A `docker exec` costs about **61 ms**, which is the price of reaching into a container to change one number.

So the pty lives inside the container, created by a helper that is a subcommand of this build's own static
binary, and the server's side of it is a pipe of **frames**: a tag byte, a length, and a payload — one tag for
data and one for a resize carrying a row count and a column count as two `u16`. A resize reaches the pty as
`TIOCSWINSZ` on the master descriptor the helper holds: one syscall, no daemon route, no HTTP client, no
re-exec.

The alternatives lose for reasons the measurements give. The daemon's two resize routes,
`POST /containers/{id}/resize` and `POST /exec/{id}/resize`, both need an **HTTP client over the daemon
socket**, which this build does not have and which ADR-0071's rule keeps it from growing for one call site,
having signed web push through `openssl` children and encrypted in-crate rather than take a TLS stack. A **fixed
grid re-exec'd on change** restarts the agent on every resize a keyboard causes, which throws away the program's
state — the editor's buffers, the progress bar, the question it was in the middle of asking — to change a number
the kernel can change in place.

This ADR records the outcome of the spike, not a new choice. The three shapes were written down as the
milestone's open question, a fourth was added, and the measurement is why the fourth is the one.

## D5 — nothing asks whether the agent is busy; the terminal's quiet is what gets asked

**The question was wrong.** `agent_settled` is gone, and the three candidate answers to "what does `running`
mean" — output activity within N seconds, the pty's child being alive, a marker the agent prints — are all
attempts to reconstruct a fact about the *agent*. Nothing needs that fact. What the machine needs to know is
whether the **terminal has been quiet**, and the idle-stop sweeper is what asks it: a session whose terminal has
produced nothing for the bound, with no client attached, is the session the sweep stops.

The constraint is that the sweeper keys off the row's state today and that `sessions/state.rs`'s table stays the
only thing that moves a row — the turn timeout is the runner's own deadline and the token budget polls the spend
columns, so neither reads the state at all. That is why this is not a new trigger and not a new column: the
sweep's candidate question changes from "an `idle` row whose `last_active_at` is older than the bound" to "a
live session whose terminal has been quiet past the bound and that nobody is attached to", and the count that
says "nobody is attached" is the stream registry's (ADR-0014).

The cost is one sentence long and it is the whole difficulty: **a silent agent that is thinking hard looks
exactly like an idle one.** A program that prints nothing for twenty minutes is common — a build, a long tool
call, a model thinking — which is why the answer taken is that a session with an attached client is never swept.
An operator watching is the fact that distinguishes the two, and it is the only one available without a
protocol.

The other two bounds lose their trigger, and their fate is named in "what these answers leave open" instead of
being decided here: the turn timeout (ADR-0026) put a deadline on a turn, and the token budget (ADR-0027)
counted a frame. A configured bound that can never fire is worse than a bound that is gone, so leaving them in
the config while nothing reads them is the failure mode this ADR is warning the next change about.

**Amended by ADR-0141:** the sweeper asks it now. Its candidates come from `idle_before` and are then filtered on two
facts — the newest chunk the session's recording holds is older than the bound, and `AppState.panes` counts no attached
pane — so a terminal still printing, or one somebody is reading, is never swept. The turn timeout went in the same
change, with no trigger left to give it; the token budget was open here and ADR-0146 answered it — it left the
config — and `idle_stop_min` is what bounds a session that prints nothing.

## D6 — there is no prompt box, no steer button and no send

**Typing happens in the terminal.** The composer's four actions go: prompt, steer, abort and send. Abort is
Ctrl-C, which the terminal carries because the kernel's line discipline delivers it to the program it belongs
to; steering is typing, because a terminal has no other kind of input. A prompt box would write text plus a
newline into the pty, and that is the option that lost.

The constraint is that two ways to type into one process is two states to keep in agreement — a box whose
contents and a terminal's pending line are both "what the operator is about to send", and no rule can say which
wins. The second half of the constraint is the one that makes the first half decisive: a 40-column phone
keyboard is the normal input, so the keyboard that is always there is the better of the two, and it is the only
one that reaches a curses prompt at all.

What survives is named rather than assumed. **Resume** stays and is a **row action**, not a terminal one: a
session whose container is gone is resumed from the sessions screen, and nothing about that is typing. (The screen
itself carried one until ADR-0143 retired the composer that held it; the row's is the only one now.) And the chrome
keeps a small set of **terminal keys** — Esc, Tab, Ctrl, and the four arrows — which are keystrokes and not a second
input path: they put the same byte into the same stream.

**Amended by ADR-0145:** Resume is on a session's own screen as well — a second button in the box a session with no
terminal says why in, drawn by the same `resumeOffered` and sent by the same `postResume` the row uses — so it is not
the row's alone.

## D7 — the spend line goes, and Holosmith stops printing a number it does not compute

**The session screen stops showing a cost.** `usage` arrived on `message.end` and the writer added it to the
row's two columns (ADR-0027); with no records there is no frame carrying it, and the choice was between reading
pi's own session file after every turn and not showing the number. The constraint decides it: **a number nobody
can verify is worse than no number.** A spend line that is read out of another program's file on a timer is a
number whose freshness, units and arithmetic belong to that program, and a screen that restates it invites an
operator to budget against it — which makes a wrong number an expensive one.

The operator has not lost the fact, only the restatement. pi counts what it counts inside the terminal and the
records this build was reading were pi's own report of it, so the fact is still on the screen the operator is
looking at rather than in a line Holosmith composed above it.

The token budget (ADR-0027) loses its tally with the same stroke, and that is the second half of the cost: the
column that the ceiling compared against stops being added to, so `max_session_tokens` becomes a bound that can
never fire. What becomes of the key is named in "what these answers leave open", for D5's reason.

**Amended by ADR-0146:** built, and the key left the config. The frame carries no `usage`, the writer adds nothing to
the two columns, `max_session_tokens` and the runner's poll went with the tally, and the two columns and the reason word
`budget_exceeded` stayed for the reasons that ADR gives. The screen's half is what D7 asked for: no spend line, no
`in N · out N` under a message, and no sentence about a report that never came.

## D8 — the pty's child is pi, and the launch line stays Holosmith's

**The terminal is the agent's terminal.** The pty's child is `pi`, launched by Holosmith with the row's `--model`
and `--thinking` in the command line, so the model picker keeps its meaning instead of becoming decorative, and
`--approve` stays where it is. The helper exits with pi's status, so the exit classifier's three rows keep their
subject (ADR-0038): what it classifies is a process's exit and that process is still pi.

The history is worth writing down, because the record is more useful with the reversal visible than with a table
that disagrees with the code that follows it. **The shell-only answer was taken while the launch was open.** A
shell does not launch pi, so the model picker's two flags had nowhere to come from — the row's `model` and
`thinking` would have been seeded into a settings file and read by nobody, and the picker would have gone
decorative — and the question this issue was still waiting on was exactly that. The answer to it is the launch
line staying Holosmith's: **this reverses the "shell only, for now" answer**, and it reverses it because the
cost of the shell turned out to be the picker.

What the reversal costs is said plainly. There is **no shell beside the agent** in this milestone, so `git
status` while the agent works is not available, and that is most of why an operator asks for a terminal — the
gain is deferred, not dropped. And the terminal's lifetime is **pi's**: the process ends when pi does, so a
session whose agent exited is a session with no terminal to type into until it is resumed. A second pty is a
second frame tag and a second mount's worth of questions, and no answer here asks for one.

## What the terminal gives up, said plainly

| Today | After | Which decision it hangs on |
| --- | --- | --- |
| One block per message, with a tool's duration, status and full output behind a link | One scrolling screen; copying a tool's output is a selection | D1 — there is no `tool.end` frame to hang a link on |
| `history?before=&limit=` pages into an old turn | Scrollback, bounded by what was recorded | D2 |
| Tool images served from their own endpoint | Only through the terminal's image protocol, if the TUI emits one | D1 — the image was a file `tool.end` named |
| `turn.steer` drawn as its own block | Steering is typing | D6 |
| Text is real text: find-in-page, long-press copy | Depends on the renderer: a DOM renderer keeps it, a canvas one does not | None of the eight — the renderer's, and the milestone has not chosen one |

Two of the five are worth a sentence more than the table. **A recorded terminal is not a transcript**: D2's
bytes are replayed through an emulator, so "the tool's output" is a region of a screen that scrolled, and a
selection is the only way to take a copy of it. And the last row is the one that decides how much of a phone's
own text handling survives, which is why it is named as open rather than folded into D2.

**Amended by ADR-0142:** the renderer question is settled, and by the library rather than against it. xterm 6 has no
`renderer` option — the DOM renderer is the default and the WebGL addon is the opt-out — so real text (find-in-page,
native selection, a screen reader) is what the session screen has, no canvas addon is loaded, and an addon that traded
those away would have to arrive with that sentence beside it. The rest of this table stands as written.

## What is gained

Programs that insist on a tty work: colours, progress bars, an editor, `npm init`'s questions, a curses prompt.
There is one rendering model for every tool instead of per-tool UI, so a tool nobody wrote a block for renders
itself. And the fidelity is the point: what the operator sees is what a terminal shows, including the things a
mapping layer was declining — `agent_start`, the queue updates, the retry records, and an extension's dialog,
which a terminal can answer and RPC mode could only cancel.

What is **not** gained is that a terminal is one stream. There is no block to fold, so there is no per-message
identity to link to, no tool block to expand, and no message id a URL can name — and a reader who wants "which
message was that" has a scroll position instead of an id.

## The two consequences the answers created

**Push notifications lose their trigger.** `push/mod.rs` says a subscription "earns" a notification when a turn
ends, and what fires it is a `session.status` frame — `error`, a `turn_timeout` or `budget_exceeded` stop, or an
`idle` after the `turn.start` that preceded it — not a `turn.end`, which the module never reads. Bytes have no
turn end: a pty does not say when a program finished a piece of work, and the quiet bound D5 chose is a fact
about a terminal rather than about a turn. So a phone stops being told that the agent finished, which is most of
why the phone app exists; whether a `session.status` frame still arrives is the question below, "which word a
live row carries", and nothing here turns on the answer. The operator does not want the notifications, so the
subsystem **retires** rather than being re-pointed: `push/` and `vapid.rs` go, with them the two subscription
routes, the `push_subscriptions` table's reader, `holosmith key vapid` and the `<data>/secrets/vapid.toml` it
writes, one of the `perms` check's five paths, `/api/health`'s `application_server_key`, the `/settings` screen
with nothing on it but the per-machine subscription rows, the nav link that reaches it and its `case_pwa`
needles, and `web/src/push.ts` with the service worker's notification handling. `machine_name` loses its push
half — the payload's `host` and the tap's path segment — and keeps the key for `/api/health`'s field, which
labels this machine's own row.

**The model picker is answered by D8's launch line.** The row's `model` and `thinking` reach pi because
Holosmith is the one that launches pi, and that is the sentence D8 records. The other arm — the picker's two
values reaching pi through an environment a shell exported — would have had to be true for the shell answer to
stand: the shell would have had to read the row, and the row's choice would have had to survive whatever the
operator typed into that shell before running `pi` themselves. That is a launch line in a shell profile, and it
is not a design.

## What these answers leave open

- **The browser↔server channel.** A terminal needs one lifetime for both directions, which the event stream is
  not: it is one `GET` and one direction (ADR-0014). What the channel is, and what the guard layer still checks
  when every byte goes through it, is a later decision — the upgrade is a `GET` and passes ADR-0010's four
  checks, but a connection that stays open after the upgrade is outside what a per-request layer can see, and
  "no CORS header, ever" was a rule about responses. **Amended by ADR-0138:** the channel is one WebSocket per pane,
  `GET /api/sessions/{id}/terminal`, binary in both directions and one lifetime for the two of them; the guard's answer
  for a connection that outlives its request is **Origin**, asked at the handshake through the one spelling of the
  comparison (`Guards::origin_accepted`), and its bytes are not re-checked after it; and replay is a later change's, so
  a reloaded pane starts at the current end of the stream.
- **The helper's frame protocol and its version.** Tag, length, payload; tag 1 data and tag 2 a resize carrying
  rows and columns as two `u16`; and a version the two ends agree on. The constraint is that both ends ship in
  one binary, so the version is a constant the pair reads rather than a negotiation — and a frame the helper does
  not understand has to be a refusal at its first byte rather than a silently dropped frame, because a dropped
  resize leaves a program drawing at a width nothing else believes in.
- **The durable output row shape.** A forward-only migration (ADR-0009), a seq that is strictly increasing with
  gaps (ADR-0013), and a replay that streams rather than building a string (D2). The constraint on the shape is
  that bytes are not text: a row that stored a string would have to be valid UTF-8, and a terminal's output is
  a byte stream that may be interrupted anywhere.
- **The quiet bound's number, and what becomes of the turn timeout and the token budget.** `idle_stop_min` is
  tonight's number for a different question, and ADR-0026's `turn_timeout_min` and ADR-0027's
  `max_session_tokens` are bounds whose triggers these answers removed. A configured bound that can never fire
  is the failure mode: either each one gets a fact to fire on, or it leaves the config, and leaving a key in
  place because removing it is a doc edit is the worse of the two.
- **Which word a live row carries.** `running` was the prompt's own word — the handler applied it before the
  turn existed (ADR-0019) — and D6 removed the prompt route. So the words a live row carries are the work's to
  settle, and the transition table, the API's six states and every client branch on them are the constraint on
  settling them.
- **The sixth mount.** `container.rs`'s mount list is five today and `AGENTS.md` fixes that number, so the
  helper's read-only bind of the release's own binary is a sixth entry and a change to a measured value. The
  constraint is that the artifact is static, so bytes that run in an image that knows nothing about them will —
  and that the mount is read-only because nothing in a session should be able to write the server's program.
- **Readiness.** There is no `get_state` command and no `response` that repeats its id, so "ready" becomes "the
  first bytes off the helper", and the pi-version assertion against `pins/pi.txt` — today asked once per process
  by running `pi --version` in the image (ADR-0039) — has to move, or be asked another way. The constraint is
  that readiness stays a fact rather than a sleep, and that the version stays asserted once somewhere.
- **stderr.** A pty merges a program's stderr into its bytes, so `session.log`'s definition — the session's
  stderr plus the server's launch line, and nothing else (ADR-0038) — no longer describes a stream, and the exit
  classifier's `error` reason, which is the last five non-empty stderr lines, has no separate stream to take
  them from. The constraint is the row's reason stays one readable line rather than a run of escape sequences
  and redraws, which is the failure mode a naive read of the tail produces.
- **The transcript's own retirement mechanics.** Which event kinds keep a producer, what
  `docs/schema/previous.sql` records, and what a reader does with rows written before the change. The log is
  durable, so a session that predates the terminal holds `message.delta` and `tool.end` rows nothing will ever
  produce again, and a read path that assumes no producer means no reader is a read path that breaks on the
  oldest session on the machine.

## What each of the transcript's ADRs now stands for

**Superseded, whole, by this one:**

- **ADR-0021** — "a steer's frame, and who records that it was delivered". Steering is typing (D6), so there is
  no `turn.steer` frame and no delivered-or-not question: the bytes are in the stream or they are not.
- **ADR-0031** — "coalescing happens in the writer's batch, and the writer parses one more payload". There are
  no deltas to merge, so the merge rule has no subject. The writer's batch, its transaction and its seq survive
  (ADR-0013) — what does not is the one payload it parsed.
- **ADR-0032** — "compaction is a per-session pass inside the database lock". Nothing folds: D2's recording is
  bytes with no message ids to key a snapshot by, and the window it measured has nothing to measure. The
  sweeper-shaped policy, the one-transaction-per-session rule and the database lock stay ADR-0013's and
  ADR-0025's.
- **ADR-0033** — "history truncation and pagination". There is no replay window computed from message ids and no
  `GET …/events/history`, because there is no frame to page. D2's recording is the history, and the option it
  chose is "all of it".
- **ADR-0040** — "the mapping layer: pi's records become the transcript's frames". This is the module the whole
  ADR is about: no records, no frames, no minted message ids, no declined records and no committed fixture. Its
  record of *why* each of those was decided is what this one is measured against, and its one sentence worth
  keeping is that a turn was the operator's prompt rather than pi's assistant response — which is the
  distinction a terminal stops needing.
- **ADR-0041** — "a tool call's output is a file, and its frame says where". No `tool.start`/`tool.end`, so no
  preview, no `output_ref`, no `sessions/<id>/tool/<tool_id>.txt` and no `GET …/tool-output/{tool_id}`. The
  allow-list rule it wrote for a name that came from the agent is worth keeping in mind for whatever the
  recording's own naming needs.
- **ADR-0042** — "what a token count is, and what 'no usage' means". The arithmetic is right and has nothing to
  count: `usage` came on `message.end`. It is superseded rather than amended because D7's answer is that
  Holosmith stops computing a spend at all, which is the opposite of pinning what `in` and `out` mean.
- **ADR-0043** — "an image is a file, and a dialog is cancelled". Both halves go: the image was a `tool.end` key
  and the route the frame named, and the dialog is a terminal's to draw and the operator's to answer, so the
  cancel that existed because nothing could type into a form has no reason left.

**Amended:**

- **ADR-0013** — "the event log: one writer thread, a durable seq counter, and a broadcast after the commit".
  The writer, the transaction, the counter that never rewinds and the SQL-location guards all stand, and they
  are what a `session.status` row and the recording's own rows will still be written through. What is amended
  is the claim that the log is the transcript: it becomes the session's *state* log, and the terminal's bytes
  are not events.
- **ADR-0018** — "the transcript's event contract, one block per message id, and a renderer without a browser".
  The stream, its resume header, its kinds-are-names rule and the drop-an-unknown-kind rule survive. What does
  not is most of the table: `message.delta`, `message.snapshot`, `message.end`, `tool.start`, `tool.end` and
  `turn.steer` have no producer, and the block model the file described retires with them.
- **ADR-0019** — "the turn runner, the backend's events, and one code per state a prompt is refused in". The
  runner goes: no `start_turn`, no `TurnEnd`, no `rpc::pump`, no `agent_settled`, because its three endings were
  the mapping layer's vocabulary. What stands is the row-moves-first rule, which is ADR-0016's, and the `409
  session_<state>` family, which a merge, a resume and a delete still refuse with once a prompt no longer can.
- **ADR-0020** — "the abort ladder, how a turn is cancelled, and the second owner of a running turn". Ctrl-C is
  a byte the line discipline delivers to the program, so rung 1 — `clear_queue` then `abort`, `abort_completed`
  and the runner's uses of the climb — goes with the protocol it asks through. What stands is rung 2 through
  `Ladder::end_turn`: the delete of a `running` session and the disk cap's abort still climb it, and with them
  the row-before-container order and the `turn_generation` CAS that say whose `running` a rung ends.
- **ADR-0022** — "the way back, and why there is no stop endpoint". Resume stands, and D6 makes it explicitly a
  row action — ADR-0145 puts a second button for it on a session's own screen, drawn by the same `resumeOffered` and
  sent by the same `postResume`. What is amended is the page's half: the composer's four actions, the resume-then-retry
  helper and its ten-second poll were affordances for a prompt box that no longer exists. The empty-body resume POST is
  still the way back.
- **ADR-0025** — "the idle stop is a sweeper on a fixed tick". The tick, `0` as the off switch, the
  row-before-container order and the spawned stop all stand. What is amended is what it asks: the candidate is a
  terminal quiet past the bound with no client attached, not an `idle` row older than the bound — and D5 relies
  on exactly this change, so the two are one decision.
- **ADR-0026** — "the turn timeout is the turn's own deadline". The clock's shape — the runner's own, not a
  sweeper's — has no runner to live in, so the deadline has no subject. What survives is the key, its `0` as the
  off switch and the reason word `turn_timeout`; its fate is named in "what these answers leave open" and not
  decided here.
- **ADR-0027** — "the token budget counts a column the writer adds to, and the runner is what trips it".
  `usage_in`/`usage_out` stay as columns, because the schema is forward-only, and stop being added to, so the
  ceiling compares against a number that no longer moves. Amended rather than superseded because the columns,
  the off switch and the reason word `budget_exceeded` are still in the tree and the next decision has to say
  what happens to them.
- **ADR-0038** — "the expected-stop flag is a column, and the classifier is a pure function with no observer
  yet". Its three rows keep their subject, because the helper exits with pi's status, and the flag, the one stop
  site and `pi_exit` are unchanged. What is amended is the reason's *material*: the last five non-empty stderr
  lines came from a separate pipe that a pty does not have.
- **ADR-0039** — "the container is the agent: an attached `docker run`, pi's RPC on its stdio, and a fifth
  mount". The container is still the agent, `-i` is still passed, the mounts are still at their own host paths,
  `--approve`'s reasoning stands and the launch line is still built from an allow-list. What is amended is the
  command, the fifth mount (a sixth arrives, and it is this build's own binary), the readiness handshake and
  where the version assertion lives. Its `--no-session` paragraph is answered by D1.
- **ADR-0010** — "browser-facing guards are one layer, and every refusal is a 403 envelope". The four checks,
  their order, the no-CORS rule and the route manifest all stand, and a channel's upgrade request is a `GET`
  that passes them with nothing added. What is amended is the claim that the layer covers what a request
  *does*: a terminal's channel is a response that outlives its request, and what is still checked once every
  byte goes through it is a later decision.
- **ADR-0014** — "the session event stream: subscribe before replay, drop a lagging subscriber, count what is
  open". The registry's count is *load-bearing now*: D3's grid and D5's sweep both read "who is attached", which
  makes them the second and third readers the count has ever had — the first is the push trigger this ADR
  retires. Subscribe-before-replay, the lag report and the guard's `Drop` are the same rules for a channel of
  bytes. What is amended is the payload — bytes are not events — and the frame, which is no longer a row.
- **ADR-0035** — "the hardened `.git` mounts are one value, and V1 passes as specified". The four git mounts,
  host-path-equals-container-path and the refuse-a-missing-source rule are untouched. What is amended is the
  count: `Mounts` gains a sixth field, a read-only bind of the release's own binary, and V1's measurement is
  about the four that already hold.

**Unchanged:**

- **ADR-0016** — "one transition table and one function that applies it". D5's answer is stated in its terms:
  the table is still the only thing that moves a row, and the answer changes *what question is asked*, not *who
  may move one*. That is why nothing in this ADR is a new trigger.

## What this does not measure

- **Nothing here is built.** The tree this ADR is committed to is the transcript's: `agent::COMMAND` still
  passes `--mode rpc`, `container.rs` still passes `-i` without `-t`, `rpc.rs` still maps records, the page
  still folds frames, and no case anywhere boots a session with a pty.
- **Every number in this ADR is the spike's or nobody's.** The four measurements in D4 are the operator's, taken
  by hand on this host with Docker 29.9.2; every other number — the quiet bound, the replay's size, the grid's
  bounds — is unmeasured, and the ones that are not written here are not written here because nobody has
  measured them.
- **What the implementing work owes the gate:** a container case that boots a session with a pty and asserts
  bytes in both directions; a resize proven by reading the size back **from the terminal itself** — `stty size`
  inside the container, not Holosmith's bookkeeping, because a size the server believes is exactly the thing
  that can be wrong; and a replay after a reconnect, which is D2's only claim that can fail without anybody
  typing. Until those three exist, this ADR is a decision list and not a fact about the product.

## Consequences

Afterwards the tree is a terminal's. `rpc.rs` and the committed fixtures it replays retire; the mapping's
declined and unknown counters, the minted message ids and the turn's own `turn.start`/`turn.end` writing go
with them. `web/src/transcript.ts`'s frame fold becomes whatever the terminal model needs — the stream's
connection, the grid, the scrollback — and the rest of the file is deleted. The event kinds with no producer go,
which is most of the table: `message.delta`, `message.snapshot`, `message.end`, `tool.start`, `tool.end` and
`turn.steer`. `push/` retires, and so does `vapid.rs`, the two subscription routes, the `/settings` screen and
the service worker's notification handling. The spend line and the token budget go with the usage frame that fed
them.
`agent.rs` becomes the helper's client rather than a JSONL reader: the frames out, the frames in, and one exit.
`session.log`'s definition changes because stderr is inside the pty's bytes now. `container.rs` gains a sixth
mount. And `GLOSSARY.md`'s rows follow the code: the words this ADR chooses — **terminal**, **pty**, **grid**,
**replay** — land in the glossary beside the machine names that use them, and the **Transcript** row retires
with the file it names. That last sentence is the reason this change edits no glossary row: a row names a
machine name, and no machine name exists yet.

## Amendment: the launch is built, and the milestone's first two steps are facts

"What this does not measure" said the tree this file is committed to is the transcript's. That stopped being true in
two steps: the screen's decision (this file) and the helper (ADR-0136). With ADR-0137 the launch is built too —
`agent::PROGRAM` is `pi --approve --continue` (the word is ADR-0185's) and `agent::command` builds the whole argv with
the helper first, so the container's main process is the helper with pi on the terminal it owns, readiness is the
first bytes off that helper, `session.log`
is the launch line plus the terminal's bytes, and the `error` row's reason is the exit code plus the last thing the
terminal drew. D1's two sentences are code rather than
decisions: `--mode rpc` and `--no-session` are both gone, and the session file pi writes is what its own `/resume`
works on — and, since ADR-0185, what a resumed session is.

What remains open, unchanged by that: the durable output's row shape and the prompt box's replacement. D5's quiet rule
was open here and is not now — the sweeper asks it (ADR-0141).
The prompt route is not merely open in the meantime — it answers one sentence saying that typing arrives with the
channel, which is a row an operator reads and can resume from (ADR-0137's Consequences).
