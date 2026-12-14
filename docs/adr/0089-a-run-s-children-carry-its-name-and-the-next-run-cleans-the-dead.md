# A run's children carry its name, and the next run cleans up the dead ones

A gate run is a process tree that is supposed to be gone when the run ends. `verify.sh`'s `cleanup` is an `EXIT`
trap, so it is gone when the run *fails* and when it *finishes* — and it is not gone when the run is killed, because
SIGKILL runs no trap. That is not an edge case on this machine: a worker's turn ends, a tool call times out, the
parent reaps the shell. The children do not die with it. They are reparented to `systemd --user` and stay.

Measured before deciding, on the development machine: four `node …/push-receiver.mjs` from two different checkouts
of this repository, all with `ppid 2458` = `systemd --user`, the oldest ~3 hours old, none of them attached to
anything alive; one `holosmith serve` from four hours earlier in the same state; 284 `target/verify-*` directories
across the repository's worktrees, 262 MB in one of them. The directories explain themselves: every case builds
`root="$repo_root/target/verify-<case>-$$"` and deletes it at its **start**, so a later run with a different pid
never touches an earlier one's — the delete is dead code across runs, and the count only ever grows.

## The decision

Ownership is inherited, not registered.

- **The marker.** `verify.sh` claims `target/verify-run-<pid>/owner` (`<pid> <starttime>`) before anything of the run
  exists, and exports the directory as `HOLOSMITH_GATE_RUN`. Every child a case spawns inherits it — the artifact, a
  second machine, a node receiver, a python stand-in, a `docker` CLI — with no spawn site doing anything. That is the
  property that matters: a hygiene mechanism each new spawn site has to remember is a mechanism that is wrong about
  the next case someone adds.
- **The cleanup.** `scripts/gate-cleanup.sh` kills only what carries a **dead** run's marker, and removes
  `target/verify-<name>-<pid>` whose trailing pid is gone. It runs at the start of `verify.sh`, under one
  repository-wide `flock`, and it warns rather than failing the gate.
- **The lock root is asked for rather than assumed, because it is the first directory the claim needs.** The file is
  `<repository>/target/gate-cleanup.lock`, with `target/` created when it is absent. Assuming that directory writable
  was this ADR's one wrong premise: a session's container runs this tree as a uid the checkout does not belong to — on
  the machine this was found `<projects>/holosmith` is `root root 0755` and the container's uid is 1000 — so
  `mkdir -p` answered `Permission denied`, `--claim` exited 2 with nothing on stdout, `verify.sh` printed
  `warn gate-cleanup: no run record was claimed`, and `case_gate_cleanup/wiring/path` — an assertion about a record
  that run had failed to claim — was red in the `cleanup` phase, which runs before `serve`, so a session's full run
  never reached a single serve case. An **implicit** repository root that cannot host the lock now falls back to
  `${resolved[0]}/target`, the directory the record is written under anyway, and one line on stderr names both paths.
  **The record's path is unchanged in both shapes**: `${resolved[0]}/target/verify-run-<pid>/owner`, which for a
  session is its own worktree, so the next run that can clean this run's children is a run in that worktree. A root the
  caller **named** with `--worktree` keeps the refusal it always got — that caller named a root it expects to work in,
  and the gate's own lock arm rests on it.
- **A checkout this host cannot see is skipped.** The repository is shared with container sessions, whose paths
  (`/work`, `/home/node/...`) stay registered after their containers are gone; a root that is not a directory here is
  passed over with one line rather than refused, because nothing could clean it and a gate that stopped over one would
  measure nothing at all. A `--worktree` the caller names is still refused — that one is a typo, not a fact about the
  machine.
- **Match exactly.** `environ` is NUL-separated and read as NUL-separated records, so the marker test is whole-element
  equality: `verify-run-12` cannot match `verify-run-123`. An argv *mention* of a dead run's path is reported, never
  signalled.
- **A pid is evidence in one direction.** A live pid spares both a stale record and a stale directory, even when the
  number now belongs to an unrelated process. A run whose pid was reused keeps its scratch forever; that is the
  accepted cost of never deleting a directory somebody is working in, and both directions are written down in the
  script so they are not "fixed" later.
- **`--legacy`** exists for what predates the marker, is printed before it acts, and requires a terminal or `--yes`.
  It kills three shapes only: an argv naming this repository's `target/verify-<name>-<dead pid>`; a `holosmith serve`
  booted from a temporary config with a worktree cwd; a push receiver in `/tmp` with a worktree cwd. Each is further
  restricted to executables this gate itself starts.

## Rejected, and why

- **A pidfile per spawn site.** `start_serve`, `start_peer`, `case_push`'s receiver and four more would each append
  to `target/verify-run-$$/pids`. It works for the spawn sites that exist and silently fails for the next one, which
  is exactly the failure being fixed. It also has no answer for the directories, which need no marker at all.
- **`setsid` plus a negative-pgid kill.** The run's process group belongs to whatever started it — an agent harness,
  a shell, a service manager — and a group kill would reach processes the gate never made. Per-child `setsid` fixes
  that and then depends on a pidfile again to find the children.
- **`pkill -f` on patterns.** The pattern that catches `holosmith serve` also catches the operator's own server, and
  on a machine with several worktrees it catches another run's live one. The marker is the only discriminator that
  survives both.
- **A lock per worktree.** Two runs of one worktree are the unrecoverable case: the second run can reuse the first's
  pid, so its record path is byte-identical to the stale record being cleaned, and a pass without a shared lock would
  kill a live run's children. Worktrees share one `.git` and one lock file because they share the machine and that
  pid space. A run in another worktree has a different record path, but it cleans this root too — which is the second
  reason the lock is repository-wide. **The fallback above is not this rejection coming back:** it is still one file per
  repository wherever that file can be written, and the worktree's own only where the repository's cannot be created at
  all. A run in that shape has two options — lock what it can write, or leave itself unmarked — and a marked run is the
  one the next sweep can act on.
- **Containers, networks and sessions here.** Out of scope on purpose. A leaked serve's containers are the next
  boot's reconcile, and `s_<id>` is a real session's name; a tool that deletes by prefix would eventually delete a
  session someone is using. **One exception, named so a reader of this rule does not take it for absolute:**
  `scripts/verify.sh` sweeps the containers and networks whose names carry its own `gate_prefix`, at its start and from
  its `EXIT` trap. It can, because that prefix is not a name a stranger can hold — no boot outside that script composes
  it, and the config that wrote it is the run's own — and it must, because a killed run's `gate_hs_egress` pins
  `holosmith-proxy:<version>` and the next run would go red for a reason that is not the tree. ADR-0186 is the whole
  argument: the prefix, the sweep, and the two names that are still the machine's.

## Consequences

- Every `verify.sh` run leaves one small directory — `target/verify-run-<pid>/` — for the next cleanup to report,
  take any survivor that still carries it, and remove. A green run's record is left too, deliberately: the trap cannot
  prove it left no survivor (the `extra_pid` slot is shared, and a case can forget its own child — `case_cross_machine`
  did, on the green path, which is how this was found), and a record removed by the run it names is a survivor with no
  address.
- `case_gate_cleanup` is a gate case of its own: the marker, the prefix that must not match, the lock, an
  unremovable directory, a symlinked root, a path outside every root, the `--legacy` refusals, and the lock root in both
  of its shapes — a scratch repository whose common `target/` can be created (the lock is the repository's, and nothing
  is said) and one whose cannot (the claim succeeds, the record is the calling worktree's, one line names the move, and
  the record reads as live on the next pass), plus the refusal a **named** root still gets. The "cannot be created"
  stand-in there is a regular file where the directory must be, not a `0555` root, so the arms measure at euid 0 too
  instead of withholding. The two things it cannot test are written down instead of implied — the pid-reuse
  interleaving (a pid cannot be forced to wrap, so the mutex is what is asserted) and a descendant that scrubbed its
  environment (invisible by construction).
- **A session's run locks its own worktree, and pays for it in the lock it loses and the record a host sweep can
  misread.** Two runs of *one* worktree still share a lock file, so the reused-pid race — the unrecoverable one — is
  closed in both shapes. What the fallback gives up is the cross-worktree half: a session's run and a host's run over
  the same directory no longer serialise against each other, so their sweeps can interleave, and a run that fell back
  does not wait for the repository's lock. What that costs is a repeated look and, across the host/container pair, a
  misread record — never somebody's live child: a sweep kills only processes carrying a dead record's whole marker and
  removes only `target/verify-<name>-<pid>` under its own roots, whose trailing pid is dead. Those halves do not share a
  pid space, though: a session's worktree is registered in the host's `git worktree list` and its live record lives at
  `<worktree>/target/verify-run-<container pid>`, so a host run started while that session's gate is live reads the
  container's pid against the host's `/proc`, classifies the record as stale and its directory rule removes the record
  directory unless that number happens to be alive on the host — while still unable to kill the session's children,
  whose marker names the container's own path for the record (`/work/target/verify-run-<pid>`) and never the host's
  string, so the whole-marker match cannot reach them. A run that cannot create the shared file has no better option
  than to lock what it can.
- A session's `verify.sh` therefore reaches its phases whole: the `cleanup` phase no longer ends the run before `serve`
  over a record it could not claim. The claim's own failure is still not fatal to the gate — a machine-hygiene problem
  warns — and the assertion that a record *was* claimed is unchanged, because the fallback makes it true rather than
  relaxed.
- The gate is Linux-shaped here: the marker is read from `/proc/<pid>/environ`, and a host without `/proc` is told so
  in one sentence and cleaned by the directory rule only. That is consistent with a gate that already requires a musl
  artifact, `/dev/tcp` and a Docker daemon.
- The cleanup never fails the gate. A machine-hygiene problem warns; a leftover listener on a pinned port already fails
  in the case that wanted it, and a red gate must mean the tree.
- `A worker's gate is one run` (AGENTS.md) is unchanged: `gate-quick.sh` claims no record and cleans nothing, because
  a worker's leak is the parent's next `verify.sh` to clear, and `case_gate_quick` asserts that script's output line
  by line.
