# A session's gate names what it cannot measure

> **Amended by ADR-0200.** The mode is `HS_SESSION_ID` plus whether a Docker daemon answers: a Sysbox session's inner
> daemon answers, so it runs the 20 daemon-tier cases and ends with the full-gate line; only a daemon-free session
> withholds `ok` and prints the sentence below. A host's line is unchanged.

> **Amended by ADR-0188**, which moved six of the cases D3 collects from `daemon` to `sandbox`: the counts here were
> 26 when this ADR was written and are 20 in the tree. D3's table is where the rows lost them; ADR-0188 D2 says what
> each sandbox arm measures instead.

A run of `scripts/verify.sh` inside a session's container cannot measure the 20 serve-phase cases collected below, and
until now its last line read `verify: <n> assertions, ok` either way, so a session's green was a green over the
daemon-free half of the tree presented in the same words as a host's proof of the whole of it. The cases it cannot
measure there are the ones a server-side change is most likely to break, which is what made the sentence worth fixing
rather than tolerating.

Two answers were possible: hand the session a daemon, or say what the green covers. **The first stays refused.**
`scripts/verify-in-container.sh`'s wrapper hands a gate a daemon on a **host**, over the host's socket (ADR-0109); a
session has neither the socket nor a daemon, and that is deliberate — a socket in a session's container is host root by
another name, because anything that reaches it can mount `/` (ADR-0105 D6, ADR-0106). So this ADR takes the other arm:
the split is **recorded**, in the run's own last line and here.

## D1 — The line, and only the line, changes

`scripts/verify.sh` ends with one call to `gate_summary <assertions> <checks_not_measured> <in_session>`, which lives in
`scripts/gates.sh` beside the two commands and the predicate that file already holds. Two shapes, one spelling:

| The run | Its last line |
| --- | --- |
| a host (`in_session` = 0) | `verify: <n> assertions, ok` — byte for byte the line this gate has always printed, whatever the counts are |
| a session (`in_session` = 1) | `verify: <n> assertions, <k> checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven` |

**Amended by ADR-0173.** The call is `gate_summary <assertions> <checks_not_measured> <in_session> <selection>
<cases_run> <cases_total>` and there is a third shape, for a run that was **selected** with `--case` or `--phase`: a
host's says `verify: <n> assertions over <k> of <m> cases, ok` and prints `gate_not_run`'s sentence above it, and a
session's adds that same `over <k> of <m> cases` clause to the sentence in the row above and keeps withholding `ok`.
So a session's run is refused the word for two independent reasons now, and only one of them is this ADR's; what this
ADR settles — that the mode is `HS_SESSION_ID`, that the exit status stays 0, and that a host's `verify: <n>
assertions, ok` is byte for byte unchanged — is unchanged.

**The mode is `HS_SESSION_ID` and nothing else.** The product already writes it into the session's container
(`container::SESSION_ID_ENV`, pushed by `SessionContainer::run_args`), it is the signal the ticket flow reads a session
by (ADR-0156 D1), and a flag, a second variable or a config key would be a second spelling of a fact the image already
states. A host has it unset. `holosmith image run` carries no session id and does so deliberately — it writes no row and
is the daemon-free shape a project's own CI runs — so a gate it runs keeps the host's line.

**The exit status is 0 in both shapes.** A `SKIP` measures nothing and is never a red gate — that rule is older than
this ADR and this ADR does not touch it. A session's run is a **smaller** proof, and the sentence says so; making it a
non-zero exit would turn every session's turn into a failed gate and would make `scripts/deploy.sh`'s gate statuses
mean something else than they mean.

**A host's line is deliberately unchanged**, for three reasons and none of them sentiment: `prompts/orchestrate.md`
polls for `verify: <n> assertions, ok` on the last line; `docs/gate.md` and the ADRs record green runs by that sentence;
and a promotion's report reads a gate by its **status**, its `SKIP ` lines and its failing line, never by this text. A
host that skipped half a run measured the tree a host can measure, and its line has never claimed otherwise.

## D2 — The count is this gate's own cases, and it survives a subshell

**`<k>` is the lines `skip` wrote, and the sentence says whose skips they are.** Every case's skip in
`scripts/verify.sh` is `skip '<format>' [args...]`: it prints the caller's line unchanged and appends one line to
`<work dir>/skips`, which is what the last line counts. Hence `by this gate's own cases` in the sentence — the count is
exactly the checks this script's cases named as not measurable, and the words say so rather than leaving a reader to
assume it is every line above. A skip that is the run's rather than a case's — `--no-build`, a tree with no `web/dist` —
prints through `skip_phase`, which appends nothing, so the phrase is exactly the cases; and a counted skip is a case's
whatever stopped it, which is why the daemon clause after the colon is a claim about the run and not a cause claimed for
each line.

**And that word is load-bearing, because a session's log holds `SKIP` lines this run does not count.** `cargo test`
prints one per daemon-shaped integration binary, `scripts/build.sh` prints the two `scripts/check-static.sh` cannot
measure there, and `phase_serve` prints its own tally (`SKIP <k> of <n> cases measured nothing`), which counts cases and
is not a check. None of those is a `skip` call, and the run keeps no log of its own stdout — `run_phase` forwards a
child's output rather than capturing it, which is what lets a nineteen-minute run be watched as it happens — so a number
claiming to be "every `SKIP` line above" is one this script cannot compute. The other arm was to capture the whole run
to a file and count it, which is a change to every phase's plumbing to make one sentence's second clause true. So the
sentence was **scoped** instead: a reader who counts the log's `SKIP` lines is told by the line itself that the number is
the gate's own cases', and this paragraph is why the two differ. `scripts/deploy.sh --with-gate` already counts every
`SKIP ` line in the log for a promotion's report (`skips_clause`); that is a question about the log and it stays as it
is, and this count is a question about this script's cases.

**The arithmetic that makes it true is a file, not a variable.** An append lands in a command substitution, a pipeline
and a backgrounded case; an increment made in any of those dies with the shell that made it, and a counter would name
fewer checks than the log had just shown skipping. Most of this gate's cases run in the current shell today — `phase_serve`
calls each one with its output redirected, not in a subshell — so a counter would serve every skip the tree has, and the
file is what stays right for one that does not.

The file's one write is guarded — a missing path or a write that does not land reads as one check fewer — because a run
stopped under `set -e` by a bookkeeping file would be this script failing on the shape of its own log rather than on the
tree. `skip` still **returns 0** when the file cannot be written, so a `SKIP` stays a `SKIP` and the exit status stays 0.

**Three statements print a skip's own line without the helper, and the gate asserts that they are the only ones.** One is
`phase_serve`'s own tally (above); the other two are the `SKIP ` lines of the stand-in gate `case_deploy_with_gate`
writes, whose count that case asserts as **2** and where a `skip` call would be a call to a function the stand-in does
not have. (That stand-in writes four lines: the padded `  SKIP indented:` and the `SKIPPED:` one are exactly the two
shapes the needle is built not to match, which is why the asserted count is two and not four.) `case_gate_summary` fails
the run if any statement spells a skip's own line — `printf` then a quote then `SKIP ` with the space every skip's text
has, so both quote spellings count — outside those three.

## D3 — What a session's green covers, and what it does not

The cases a session's run cannot measure, by why the daemon is in them. Each name is a `case_*` function in
`scripts/verify.sh`, and the guard is the `command -v docker` / `docker info` test near its top: with no `docker` on
`PATH` and no daemon answering, the case prints one `SKIP` and returns before it measures anything.

| Why the daemon is in it | Cases | The guard |
| --- | --- | --- |
| the subject is a container | `case_container_mounts`, `case_agent_launch`, `case_terminal_chunks`, `case_terminal_pane`, `case_docker_resume`, `case_root_refusal` | `! command -v docker \|\| ! docker info` (`case_container_mounts` and `case_root_refusal` ask the CLI first and then for an answering daemon) |
| the subject is the isolation topology | `case_network_selftest`, `case_internet_toggle` | the same |
| the subject is an image | `case_server_images`, `case_project_image`, `case_project_image_failure`, `case_base_image_lazy`, `case_session_build`, `case_image_run` | the same, and `! docker version` for `case_server_images`, which builds the three product images |
| a deployed machine run in a container | `case_deploy_install`, `case_deploy_repair`, `case_deploy_upgrade`, `case_deploy_rollback`, `case_deploy_dry_run` | the same |
| the command under test is the daemon's own | *(none — ADR-0188 moved the four that were here)* | — |
| a promotion that builds and smoke-runs | `case_web_update` | `! command -v docker \|\| ! timeout 60 docker version` |

That is **20 cases**, and the count is a correction of the 23 that prompted this ADR: the three the observation did not
name are `case_container_mounts` (a fact about a real `docker run`'s mounts, whose guard asks for the CLI and then for an
answering daemon), `case_root_refusal` (the artifact run as uid 0 in a container made from its own bytes, guarded the
same two ways) and `case_web_update` (a promotion whose smoke run is `failed`, not skipped, when the machine has a daemon
and the candidate does not run). The guards are the evidence and they are in the script, not in this paragraph: every
case in `serve_cases` whose body holds a `command -v docker` / `docker info` guard that prints a `SKIP` and returns is
one of these 20, and no other case in that list is.

**The row that read "the command under test is the daemon's own" held four cases and now holds none**, and that is
ADR-0188's doing: `case_stopped_expiry`, `case_doctor_full`, `case_uninstall` and `case_disk_quota` all moved to
`sandbox`, because what each needed a daemon for was bookkeeping around containers — a row, a ledger's call, a report's
line — rather than a container's own enforcement. The row's own removals are not the whole story: ADR-0188 also moved
`case_delete_takes_everything` and `case_reconcile_orphans` out of **"the subject is a container"**, which is where this
table had them, so the six movers came from two rows and the container row is six names long now rather than eight.

**These 20 are the facts a session can never reach, on any image; the rest of the phase depends on what its image
carries.** A case that needs python3, `openssl`, `git` or `setsid` — or a socket path short enough for `AF_UNIX` — prints
its own `SKIP` when the image has none of it. This repository's own project recipe installs python3 for that reason
(`docker/Dockerfile`, and the comment beside the package says so), so a session here skips these 20; a project whose
image carries less skips more, and every one of those is a case the image could be given a tool for — which is the
distinction this ADR draws, and why it names cases rather than counting `SKIP` lines.

Two neighbours are **not** in the list and must not be read as covered. `case_smoke` degrades with a `note` rather than
a `SKIP`: its four daemon-free arms run and it says out loud that the real smoke run was not measured, so its `ok` line
is a partial measurement whose own output names the missing part. `case_status` has a daemon in it and does not skip at
all: its proxy arm asserts whichever of `status`'s **three** arms the daemon's own answer leaves possible (ADR-0054) —
`running` or `not running` when a daemon answers, `proxy <name> unknown: whether it is running was not measured:
<sentence>` when the question could not be put — and which **kind** it is comes from `doctor --quick` on the case's
own config, whose `docker:` line **is** `preflight::daemon`'s finding, the identical function `status` asks first,
while the choice between the two measured words is `docker inspect`'s, the only reader of a container there is. So a
session's run measures the `unknown:` arm and a host's the two measured ones, and the sentence the third arm repeats is
the binary's own rather than this script's guess: a measurement of the same line either way rather than a missing one,
so an `ok` there is not a claim about a daemon — and it is why this list is the cases that **skip**, not every case
with `docker` in it.
The phases above the serve phase are daemon-free and unchanged in a session — `fmt`, `clippy`, `web`, `test`,
`migrations`, `quick`, `summary`, `cleanup` — and so are the two artifact phases, `build` and `embed`, which need the
toolchain the image carries rather than a daemon.

**That sentence was true of each of those phases and false of a whole session run until the cleanup's lock root was
fixed.** A session's full `verify.sh` stopped at `case_gate_cleanup/wiring/path`, before `serve`: the preamble's claim
asks `scripts/gate-cleanup.sh` for `<repository>/target/`, the container's uid does not own that checkout, the claim
exited 2 with nothing on stdout, and that arm — an assertion about the record the run had just failed to claim — is red
in the `cleanup` phase. It was the container's permissions and not the tree, and it cost the whole daemon-free half.
ADR-0089's fallback to the calling worktree's `target/` is what makes the paragraph above true of a whole run;
`case_gate_cleanup` measures the fallback in a scratch repository, in both shapes, with no container. What is left
unmeasured here is a **real** session's run reaching `serve` and printing the line in the table, which a case cannot
be the subject of — that run is the parent's.

**What a session's green therefore does not cover:** every fact whose subject is a container, a session network, an
image or a machine deployed in one — the launch line, the pty and the terminal's recorded bytes, the resume, the
isolation probe, the internet toggle, the three product images and a project's own, the session's
build shape, `image run`, the five deploy modes, and a promotion. The same facts are also the ones `cargo test`'s
daemon-shaped integration binaries skip in a session, so the gap is at both layers and a green session run does not
narrow it.

## D4 — The line is measured by a phase, not by prose

`scripts/verify.sh` gains a phase of its own, `summary`, right after `quick`: `run_phase summary case_gate_summary`
calls `gate_summary` directly (the script sources `scripts/gates.sh`, so a case can assert the function rather than a
copy of its text) and asserts, with no daemon and no cargo:

- a host's line with and without skips — both exactly `verify: 7 assertions, ok`;
- a session's line in full, with the count, so a word moved is a red line — and with `by this gate's own cases` asserted
  as part of it, because a sentence that dropped the scope would be claiming the log's every `SKIP` line (D2);
- that the word `ok` is absent from a session's line however the count reads, and that `the tree is not proven` is in it;
- that the script's last line is that call, that the mode is read from `HS_SESSION_ID`, and that the count comes from
  the file `skip` appends to;
- that `skip` prints its caller's line and moves that file's line count by one — measured on a log of the case's own, a
  `local` shadowing the run's, so proving the helper cannot move the number the run ends with;
- and that no statement spells a skip's own line past the helper — `printf` then a quote then `SKIP ` — except the serve
  tally and the stand-in gate's two lines, with a **floor** on the sites that go through `skip` so a wholesale move of
  them to a spelling that needle cannot see is red too, while a new case's skip costs nothing here;
- that `skip_phase` prints the caller's line and moves that count by nothing, so a phase's own skip cannot enter `<k>`.

What no case can measure is a **real** session's run printing that line, because a case cannot be a run of the gate it
is a phase of: the run in a session's container is that measurement, and it is the parent's.

## Consequences

- A session's `scripts/verify.sh` ends by naming the checks it could not measure and saying the tree is not proven; a
  host's is unchanged, so a promotion's report, `docs/gate.md`'s recorded runs and `prompts/orchestrate.md`'s sentinel
  all still read what they read.
- `docs/gate.md` records both shapes and the `summary` phase, and `AGENTS.md`'s "Build and gates" says what a session's
  run covers — so the split is stated where a reader meets the gate, not only here. The count's **scope** is stated in
  six places for one reason: a reader who counts the log's `SKIP` lines will get a larger number than `<k>`, and the
  line, `scripts/gates.sh`'s comment, `scripts/verify.sh`'s comment at its tail, `docs/gate.md`, `AGENTS.md` and D2 here
  each had to say whose skips it counts.
- `prompts/orchestrate.md`'s two sentences that say where a run stops are **unchanged**, and deliberately: ADR-0156
  quotes them verbatim, and neither claims what a session's `scripts/verify.sh` prints — that script was not what the flow
  told a session to run — so nothing they state became false. Its step-4 sentinel does name the second shape now, in one
  clause, so a parent that ran the gate in a session anyway polls for something a run can print instead of for a line
  that run can never print. What a session's operator sees if they do run it is this ADR's line, which says the same
  thing the flow's sentence says: a session's green is not the tree proven.
- A session's proof of the tree stays `scripts/gate-quick.sh` over the binaries its change touched plus the host's full
  run, which is the rule ADR-0156's two sentences already state; this ADR is why that rule is not a limitation to be
  removed later but a fact about what a container can hold.
- **Nothing hands a session a daemon**, and a future change that wants to should read D6 of ADR-0105 first.
