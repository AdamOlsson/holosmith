# The terminal's helper is a subcommand, and the frames are tagged

ADR-0135 decided that a session's screen is a terminal, and D4 decided the pty lives **inside** the container: the
daemon cannot attach a client's terminal, and nothing outside a container can write a container tty's input. It left
two of the mechanism's questions open — "the helper's frame protocol and its version" and "the sixth mount" — and
this is their answer, plus the process that owns the pty. Nothing else in the tree changes with it: `agent::COMMAND`
still launches `pi --mode rpc` on the container's attached stdio, `-i` is still passed without `-t`, and a session
behaves exactly as it did. This file records the helper, so that the change which switches the launch to it is a
launch line and not a redesign.

## The helper is a subcommand of this binary, not a second artifact

`holosmith pty` is a verb of the binary a machine already runs, and a session's container gets it as a **read-only
bind mount of the release's own file at its own host path**.

The alternative was a helper baked into `base.Dockerfile`, and it loses on one fact: the helper would be a **second
artifact with its own release**, so a machine could run a server and an image built from different commits, and the
two would then have to agree about a protocol version at runtime. Here the helper *is* the server — one binary, one
commit, one frame protocol — and the check that would catch a skew is a line rather than a mechanism. It also costs
nothing to ship: the artifact is static (ADR-0005's assertion holds for it), so bytes that run in an image that knows
nothing about them will, and a machine's image set does not grow a third product image.

**What a running session sees when the release is replaced underneath it.** A bind resolves to an **inode**, not to a
path: Docker resolves the source when it creates the container, and the container holds that file open for its
lifetime. So an upgrade that writes a new release and re-points `<root>/current` leaves a live session's helper
running the bytes it started with — which is the behaviour the design wants, because the helper and the server that
started that session are one protocol and the replacement has not spoken to it. A pruned release does not break a live
container for the same reason: the inode outlives the directory entry, and the mount is already resolved. What an
upgrade does affect is the **next** session, which mounts the new release's file.

The mount source is the running binary's own path, `std::env::current_exe()` canonicalised. On Linux that reads
`/proc/self/exe`, which the kernel resolves, so a daemon started through `<root>/current/holosmith` already names
`<root>/releases/<tag>/holosmith`; canonicalising makes that explicit for a tree whose release path is itself a link.
There is exactly one derivation of it (`pty::binary_path`), and `Mounts::of` takes it as a parameter rather than
reaching for it: `ContainerSettings` carries no release path, and a second spelling of "where the binary is" is a
second answer to one question.

## The sixth mount

`Mounts` gains `helper`: the binary at its own host path, at the same path in the container, **read-only**. Read-only
because nothing in a session should be able to write the server's program; at its own path because that is ADR-0035's
rule and the reason the agent directory is mounted that way too. It is the sixth entry and last in the order, so the
five that V1 measured keep their positions in the `-v` vector.

This amends ADR-0035's count and ADR-0039's "fifth mount" — the sentence was true when the agent directory was the
fifth — without changing either decision. What ADR-0035 measures is still the four git mounts and the hardening around
them, and `Mounts::check` still refuses a missing source: the helper's file is a `Source::File`, so a binary that is
not there is a sentence at the create rather than a container that mounts a directory where a program belongs.

## The frame protocol

Two streams, and only one of them is framed.

**The helper's stdout carries the terminal's bytes and nothing else** — no header, no length, no tag. That is the
stream the server reads and records (ADR-0135 D2), and a pty's output has no record boundaries to preserve, so a
frame around it would be a header the reader has to strip to get back to what the kernel already delimits.

**The helper's stdin carries frames**, because a resize is not bytes:

```text
tag    1 byte
length 4 bytes, big-endian
body   `length` bytes
```

- **Tag 1 is data**: the body is written to the master, so it reaches the program as input.
- **Tag 2 is a resize**: the body is exactly four bytes, `rows` then `cols`, each a big-endian `u16`, applied with
  `TIOCSWINSZ` on the master descriptor the helper already holds. That is the whole of a resize — no daemon route, no
  HTTP client, no re-exec — and it is what delivers `SIGWINCH` to the program.
- **Anything else is a refusal, not a drop.** An unknown tag is refused at its first byte, before the length is read,
  and a tag-2 frame whose length is not four is refused before its body is. Both print one sentence and exit 1. The
  constraint is ADR-0135's: a dropped resize leaves a program drawing at a width nothing else believes in, and the
  failure would be a screen that is subtly wrong rather than a session that stopped. A dropped data frame is the same
  failure with a keystroke.

**`--protocol 1` is a constant, not a negotiation.** Both ends ship in one binary, so there is no version to agree on
and no capability to discover: the helper checks the number it was given against `pty::PROTOCOL` and refuses anything
else with one sentence. The check costs a line, and it is what makes a launch line that names the wrong version a
failure at the first second rather than a stream that is parsed as the wrong thing. The version is a parameter at all
so that the check exists — a helper that assumed 1 would be the skew this design otherwise does not have.

## The terminal itself

`posix_openpt`, `grantpt`, `unlockpt`, `ptsname_r`, then `fork`. The child does `setsid`, opens the slave, makes it its
controlling terminal with `TIOCSCTTY`, puts the slave on its stdin, stdout and stderr, and `exec`s the program. A
failure before the `exec` prints one sentence **on the terminal** and exits 127, which is the shell's "could not be
executed", so a typo in the launch line is a fact the exit classifier reports rather than a child that looks like a
clean exit. That sentence is a raw `write(2)` of static bytes and the exit is `_exit`, because between the fork and the
`exec` the child may call only what is async-signal-safe: a fork from a process with other threads in it must not take
a lock or reach an allocator before the `exec`, and the OS's own sentence for the failure is left out because
formatting it is not one of those calls.

**The grid starts at 80×24.** A pty the helper allocates starts at whatever the helper sets, and Docker hands a
container with no local terminal a `0 0` tty, so "leave it alone" is not a grid. `TIOCSWINSZ` is applied to the master
before the child starts, and the server's first resize frame corrects it. A program never draws a zero-column screen.

**No inherited disposition may discard the hangup, and the one that matters is the fork's.** The child inherits its
signal dispositions from the fork, so a disposition set only in the child is one a hangup can be lost to: the fork
returns in the helper, and a signal sent in the helper's next instruction arrives before the child has run an
instruction of its own — and an *ignored* signal is discarded when it arrives rather than left pending. So `SIGHUP` is
`SIG_DFL` in the helper for the length of the fork itself and put back immediately after it, on both the fork's paths,
by a guard (`pty::HangupAtDefault`); the fork and its waiter happen before `run` spawns a pump, so no thread ever runs
with a disposition the helper was not started with. That is the mechanism, and it is what makes a session's ending the
same whatever started the helper: without it, a helper started under `nohup` — or by any parent that ignored the hangup
— passes `SIG_IGN` on, the same closed stdin ends the program with the escalation's `SIGTERM` (143) half a second later
instead of the hangup it owes the terminal (129), and a shell whose hangup was ignored when it started cannot even
install a trap for it. A `SIGHUP` that arrives **during** the window ends the helper by its default action, which is
right: it is a hangup of the terminal this helper owns, and a helper whose server is gone has nothing left to serve.
Nothing in this design sends one — the server closes the helper's stdin — so it is a signal from outside the session's
own shape, and the default is the answer an operator's `kill -HUP` should get.

**The child's own resets are the second line, and they are about the program's `exec` rather than the fork.** An
*ignored* signal also stays ignored across `exec`, so the child restores `SIG_DFL` for `SIGHUP` beside `SIGPIPE` before
it becomes the program (`pty::reset_program_dispositions`): the program starts with a terminal's dispositions and not
its starter's, whatever happened on the parent's side of the fork, and the one statement that says a program's signals
are the program's lives where the program is made. The signal **mask** is reset beside them: an inherited *blocked*
`SIGHUP` survives `exec` as faithfully as an inherited ignored one, and a blocked signal stays pending rather than being
discarded — so the hangup would not be delivered at all, `SIGTERM` would end the program `HANGUP_GRACE` later at 143
instead of 129, and the ending would be the starter's again. `SIGPIPE` is reset **there and only there**, because the
Rust runtime ignores it in the helper and the helper's own write to a closed stdout must stay an error it reports rather
than a death. Nothing else is touched: `SIGINT`, `SIGQUIT` and `SIGTERM` are the program's own business, and the
escalation already bounds a program that refuses every signal it can refuse.

**Raw mode is the program's, not the helper's.** The helper never touches the slave's termios: a full-screen program
sets its own mode when it starts, and a helper that set one first would be fighting the program for a state the
program owns.

**The exit status is the program's.** The helper `waitpid`s the child and exits with its code, so exit 0 still means
the agent finished and `crate::exit`'s three rows keep their subject (ADR-0038). A child killed by a signal answers
`128 + signo`, which is the shell's convention.

**EOF on the helper's stdin ends the session.** The server closing the pipe is what a drain, a restart or a delete
looks like from inside the container, and it is what ends an attached `docker run` today. The helper hangs the
terminal up — `SIGHUP`, which is what closing a master does — and exits with what the child answered. What a hangup
has to be for that exit to be a bound rather than a hope is the next paragraph's.

**The hangup is not the whole of it: the helper signals the program *and* its group, and then escalates on a clock it
owns.** Two things make one signal to one address not an ending. The first is that `-pid` names a process group only
once the child has returned from `setsid`, so a session's EOF that arrives in the window between `fork` and that call
finds no group at all: `kill(-pid, SIGHUP)` answers `ESRCH`, nothing is signalled, and a helper that then sat in
`waitpid` would wait out the program's whole life. The second is the kernel's own rule, that a program which ignores
`SIGHUP` outlives its terminal — and a program may trap it and take its time. Nor is that only the program's choice: an
ignored disposition the helper itself inherited would be passed on, so a helper started under `nohup` would give the
program `SIG_IGN` for the hangup and find its first stage discarded — which is why the fork itself happens with the
helper's own hangup at its default (the mechanism, and the window a child-side reset cannot close) and why the child
resets `SIGHUP` beside `SIGPIPE` before it execs (the second line, at the program's `exec`). So the helper also signals the process
itself, and `SIGHUP` is the first of **three stages**: `SIGTERM` after a short grace (half a second — `SIGHUP` is the
signal a program honours, and the grace only has to cover one that traps it and has work left), and `SIGKILL` after a
long one (five seconds — `SIGTERM` is the signal a program is expected to clean up on, and a session's program may be
flushing a transcript). Nothing can refuse `SIGKILL`, so that is the last stage and the ending is bounded by the two
graces together. The stages are a deadline in the helper's own loop, not a wait behind a signal: each is one `kill`,
and the loop keeps answering both pumps between them.

**The status stays the program's, and the last bytes stay the server's.** Whatever stage ended the program, the answer
is the program's own — `128 + signo` for a program a signal killed, so a hung-up program is 129 and a killed one 137,
never an invented 0. And the terminal's **slave** is held open by the helper for the program's whole life: a master
whose slave was never opened has no end of file at all, so a program that died before opening its own would otherwise
leave the output pump blocked on an answer that never comes. Closing that slave once the program is reaped is what
lets the pump reach its end, and the pump is waited for before the helper exits, so the terminal's last bytes reach the
server rather than a closed pipe.

**That wait is bounded, because the end of file is not the helper's alone to give.** It needs *every* slave closed: the
program's, the ones its children inherited, and the helper's own hold. A child the program leaves behind — a `cmd &` a
tool spawned, a preview server the agent started and walked away from — keeps one open for as long as it lives, and the
helper is a session's main process, so an unbounded wait there is a session that never ends, whatever the program's own
status was. So the helper waits a second for the pump, and if the pump has not ended it sends `SIGHUP` to the program's
**process group** — the group and not the program, because the program has been reaped and its pid is the kernel's again,
while the group it led still names exactly its own children — and waits one more second. Then it exits with the
program's status regardless. The trade is stated rather than hidden: the terminal's last bytes can be lost, and only
when a descendant refuses to let go of the terminal, which is the same case in which waiting for them would be waiting
for that descendant's whole life.

## `unsafe` is bounded to one module, and `libc` is the crate that was already there

A pty cannot be done from `std`: `/dev/ptmx`, `TIOCSPTLCK`, `TIOCSCTTY`, `TIOCSWINSZ`, `fork`, `setsid` and `waitpid`
have no safe API. The workspace denies `unsafe_code`, and this change does not relax that. Instead every call site is
in `crates/holosmith/src/pty.rs`, each item that needs one carrying `#[expect(unsafe_code)]` so that a call site which
stops being unsafe fails the build rather than leaving an allowance behind. The safe surface — `Pty`, `read_frame`,
the frame constants — is what the command module and the CLI use, and neither of them contains an `unsafe` block.

`libc` is the dependency, not `nix` or `portable-pty`. The design names the syscalls, and a wrapper crate would put a
second opinion about them between this code and the kernel for no gain; `portable-pty` additionally brings a
cross-platform abstraction and a dependency tree, which is the crate set this project's image vendors and
`scripts/check-crate-set.sh` compares (ADR-0127). `libc` was already in `Cargo.lock` transitively, so making it direct
adds no vendored crate — only a line in the lock's dependency list, which is why the project image has to be rebuilt
once for the gate to be green.

Three module comments said the crate "carries no `libc`" as the reason they read a file or run a program rather than
call a syscall (`identity`'s uid, `disk`'s free space, the preflight's `df`). The reason is now "the crate's one syscall
module is the pty helper's", and all three decisions stand unchanged: a `getuid` or a `statvfs` would be a second
`unsafe` module for a fact a `/proc` read and a `df` already answer. Six ADRs used the same premise as a reason — the
preflight's `df` (ADR-0028), the soft cap's `PATH` (ADR-0069), the container's uid (ADR-0087), the root refusal's
unreadable uid (ADR-0090), the key prompt's absent `termios` (ADR-0095) and the image build's `flock` (ADR-0124) — and
every one of those decisions is unchanged for the same reason. Their bodies are left as they were written; this is where
the premise moves.

## What this leaves open

**The root refusal runs before the helper does.** `main.rs` refuses uid 0 before `Cli::parse`, and that is ADR-0090's
rule: a root run writes root-owned secrets and a root-owned database and breaks the machine from then on. But the
helper runs **inside a session's container**, where `--user` is the data root's owner and may legitimately be `0` — an
operator whose account is root, or a `--user 0` a future change passes. This change does not touch the refusal and adds
no exemption for `pty`: the launch line that starts the helper is a later change's, and it is the one that has to
decide whether the container's uid is a case the refusal should see at all. Recording the tension here is deliberate;
an exemption added by the change that happens to need it is the way a rule like this one erodes.

**The launch line, and everything that hangs off it.** A session's container still runs `pi --mode rpc` on its attached
stdio, so `--protocol 1` has no caller in the tree yet, `agent.rs` is still a JSONL reader, and readiness, the
pi-version assertion, `session.log`'s definition and the recording's row shape are ADR-0135's open items and not this
file's. What exists now is the process those answers will drive, measured as a process: `tests/pty.rs` spawns the
binary and asserts the bytes, the grid read back from the terminal itself, the two refusal shapes, the exit status, and
the ending a closed stdin starts — the hangup, the escalation past a program that ignores it, and the program's own
status after it, twenty closes in a row because the race that made the escalation necessary is a window of
microseconds, and one close behind a shell that ignores the hangup first, so that the ending is measured under the
disposition a machine's `nohup`ed gate gives the helper as well as under the suite's own. With no daemon and no
network. What it cannot measure is the container: that a session's `docker run`
mounts the helper and that a replaced release leaves a live helper running the old bytes is `tests/container.rs`'s
bind count and the inode argument above.

## Consequences

`crates/holosmith/src/pty.rs` is the crate's only `unsafe` code and `libc` is a direct dependency. `Mounts` has six
entries and a session's container mounts one more read-only file. `holosmith pty --protocol 1 -- <program>` exists and
is measurable without a daemon. `AGENTS.md`'s "`unsafe_code` is denied" and "the five mounts" sentences both move to
say so, and the three module comments that gave "no `libc`" as their reason now give the real one.

## Amendment: the launch line, and the exemption this file left to it

Two of the items in "What this leaves open" are answered, and neither changes a decision above.

**The launch line has a caller.** A session's container runs `holosmith pty --protocol 1 -- pi …` at the path this
file's sixth mount binds, with the row's `--approve`, `--continue`, `--model` and `--thinking` after the `--`
(ADR-0137). `-i` is still passed without `-t`, so this file's frame protocol is the only terminal in the container, and
readiness, the version assertion, `session.log` and the exit's reason are ADR-0137's.

**The root refusal exempts this verb, and nothing else.** This file recorded the tension rather than acting on it. The
helper runs inside a session's container as the data root's owner, which may legitimately be uid 0, so
`identity::root_refusal` lets the typed command's **first word** `pty` through and refuses everything else — including
`holosmith --config x pty …`, because a global flag puts the verb out of the first word's place. The helper writes no
file of this machine's: it allocates a pty, runs one program and exits with that program's status. The amendment is
ADR-0090's, and the test is `tests/root_refusal.rs`'s.

**The resize writer exists and has a caller.** `Agent::resize` encodes a `TAG_RESIZE` frame and a unit test measures
it; what sends one is a pane's loop, with the session's effective grid — the smallest attached pane's — and a frame
naming the pair the master already has is dropped rather than applied (ADR-0139).
