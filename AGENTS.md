## User guidelines

- When reporting information to me, be extremely precise. Sacrifice grammar for the sake of concision

# Holosmith

Holosmith runs coding agents in containers on machines you own, and lets you drive them from a browser or phone. One static `holosmith` binary is the server, the hub and the proxies, and `scripts/deploy.sh` is the machine's lifecycle; `web/` is the app the binary embeds.

The README is the human overview. This file is what an agent needs before changing code.

## Linear scope

This repository tracks work in exactly one Linear project:

| Field | Value |
|---|---|
| Project | **Holosmith** |
| Project ID | `P-HOL-2` |
| Project UUID | `f3a9d020-848a-437b-baec-eba402b25b15` |
| Team | `Holosmith` (`HOL`) |
| URL | https://linear.app/adamolsson/project/holosmith-761104bbb042 |

Rules:

- Always pass `project: "Holosmith"` when calling `list_issues` or `save_issue`.
- When creating an issue, set the Holosmith project and the `HOL` team explicitly. Never leave either implicit.
- Issues created before the move keep their `PER-*` identifiers and now belong to the same project, so they are in scope; new issues are `HOL-*`.
- Never create, read, update, comment on, or close issues in another project. In particular, `VulkanRenderAPI` belongs to a different repository and is out of scope here — do not list it, do not borrow its issue numbers, and do not treat it as precedent.
- If a Linear call cannot be scoped to Holosmith, report that to the user and stop. Do not fall back to a workspace-wide query.

Issue tracking is remote only. Do not add `HS-*`/`HOL-*`/`PER-*` citations to code, comments, help text, or docs, and do not recreate `docs/stories`, `docs/review`, `docs/notes.md`, `RESUME.md`, `PROMPT.md`, or `HolosmithSpec.md`.

## Repository map

| Path | What lives there |
|---|---|
| `crates/holosmith/src/` | The binary: CLI, HTTP, sessions, events, Docker backend, proxies, the release tree the script writes and this crate reads |
| `crates/holosmith/tests/` | Integration tests; `tests/support/` holds the shared helpers and `tests/fixtures/` the node fixture project |
| `crates/holosmith/migrations/` | Embedded, forward-only SQL migrations |
| `crates/holosmith/images/` | Embedded Dockerfiles for the proxy and base images (the smoke run's recipe is `scripts/smoke.sh`'s) |
| `docker/Dockerfile` | This repository's own session recipe — a project's image, built from the project root, not a product one |
| `holosmith.toml` | This repository's own **project file**: the setting the resolver and `scripts/project-image.sh` follow for its recipe's path, committed with the project — not read by `scripts/build.sh`, which builds this tree's release from the default `docker/Dockerfile` because it is not a project-image reader |
| `web/` | Vite + TypeScript PWA; built into `web/dist` and embedded in the binary |
| `scripts/` | Build, static-artifact checks, embed checks and the end-to-end gate |
| `README.md` | The human overview, including the getting-started path: install, key, project, phone, tailnet |
| `docs/*.md` | Operator guides: requirements, egress, remote access, hub, keys, troubleshooting, architecture |
| `docs/config.md` | Every config key: type, default, rule, and what reads it — the **machine's** file, not a project's |
| `docs/project-file.md` | The project's own `holosmith.toml`: the recipe it names, what writes it, and what a project without one runs |
| `docs/keys.md` | The tool-key runbook: rotating a stored key, why no restart is needed, and the `tool-key` and `linear` lines `doctor --full` prints |
| `docs/gate.md` | What a full verification measures, phase by phase and case by case, and what each piece costs |
| `docs/adr/` | Architecture decisions, one decision per file |
| `docs/schema/previous.sql` | The previous release's schema; `tests/schema_previous.rs` compares it |
| `prompts/` | The texts Holosmith gives pi: `session.md`, written to a session's `<pi-home>/AGENTS.md` on every start — the container's environment facts and the one way to extend the image (ADR-0183) — and `orchestrate.md`, this repository's `/orchestrate` ticket flow |
| `pins/pi.txt` | The single pinned pi version |
| `pins/subagents.txt` | The single pinned `pi-subagents` version — the delegation extension the base image installs |
| `pins/rust.txt` | The rust base's whole reference — tag and digest — the recipe takes as `HOLOSMITH_RUST_IMAGE` |
| `GLOSSARY.md` | The project vocabulary — read it before naming anything |

## Build and gates

The workspace is Rust 2024, `rust-version = "1.100"`, one binary crate. `unsafe_code` is denied and
`unwrap_used` is warned; CI treats warnings as errors. The denial has exactly one bound exception: the pty helper's
syscall module, `crates/holosmith/src/pty.rs`, where each item that needs a system call carries
`#[expect(unsafe_code)]` — so an allowance that stops being used fails the build, and no other file has one (ADR-0136).

One command proves the tree:

```bash
scripts/verify.sh
```

It takes 1149 s, about nineteen minutes, on this host once `target/` is warm — the run recorded in `docs/gate.md`, which
predates the `web` phase that adds one `scripts/build-web.sh` and not a second recompile — 619 s of it the serve phase,
and a fifth of it `case_server_images`, which builds the three images — and a cold worktree with an empty `target/` adds
the compile: the release build alone, from an empty `target/` in this tree, was 2 m 17 s, a second measurement here and
not part of that run. What the image cases cost is the machine's layer cache, not the tags `case_server_images` removes:
a removal leaves the cache intact, and the three label-only build arguments sit below every `RUN` — a changed git tag
or a rebuilt binary used to bust every one of them, for values nothing above `LABEL` reads (ADR-0115). But a `RUN` the
cache cannot answer is a `RUN` that runs again, and the run above shows both answers: the base's two `RUN`s re-ran
in `case_base_image_lazy` — about 11 s of its 45 s — while `case_server_images`'s 236 s is this repository's
project image built over a base the cache answered, about 100 s of it the musl cross-toolchain fetch. A project's
image is `FROM` the base, so a rebuilt base is every layer of this tree's recipe above it (ADR-0126).
Green is its last line: `verify: <n> assertions, ok` — on a host, which is where the whole tree is measured when that
host holds the daemon. The line keys on where the run is, not on what it measured: a host with no daemon prints that same
`ok` over a run that measured the daemon-free half, and a session's run ends by naming the checks it could not measure
instead. What that green does and does not cover is stated below.
A `FAIL case_x/assertion` line above it names the case and the assertion; a case that cannot measure its
fact prints `SKIP` with the reason instead of passing quietly. A `FAIL` is a measurement of this tree and never a
retry's leftover: there is no tolerated list and no known-flaky ledger, a case that fails one run in four is a defect at
its site (a raced port, an iteration count standing in for a duration), and the one retry the tree allows is a syscall
that handed back a transient errno and ran nothing (ADR-0165). The count moves as cases are added, so read
the shape of that line, not its number. It wants a working Docker daemon for the container cases.

`scripts/verify.sh` can also re-run just what failed: `--case <name>` (repeatable) or `--phase <name>`, `--list`
printing the names, and every phase the selection does not reach saying so in one `SKIP <phase>:` line. That run is a
smaller one and is never the proof — its last line counts the cases it ran (`verify: <n> assertions over <k> of <m>
cases, ok`) and the sentence above it says what it did not run. It exists to learn whether a repair worked without
spending the nineteen minutes again, and a refused promotion's report prints the command that re-runs what its `FAIL`
line names — one case, or the one phase whose own command failed (`docs/gate.md`, ADR-0173).

The same gate is three commands of its own, cheapest first, when one of them is all you need:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

A worker runs none of that block. `scripts/gate-quick.sh <test-binary>...` runs `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings`, `scripts/build-web.sh` when `web/dist` is present (the `web` phase: the
app the unit tests assert is one this run built), `cargo test --lib`, and only the integration binaries you
name; `--list` prints their names. Name every binary whose module you touched, and if your change names
none, run `--lib-only` and say so in your report. The footer counts the binaries that did not run —
`<n> of <total> test binaries run` — so an under-named change is visible in the run's own last line.
Relinking every test binary costs about a minute and running them about two and a half, which is where
a worker's turn goes when it re-runs `cargo test` two or three times. `cargo test` and `scripts/verify.sh`
belong to the parent: its run is the proof, and a green quick gate says on its last line that the tree
is not proven. The two tiers are therefore recorded here and not in an ADR — ADR-0003 still reads as if
there is one gate, which is the cost of keeping the rule where an agent will read it.

**Which half a run can do is the daemon's.** A session's container carries no Docker daemon (ADR-0105 D6, ADR-0106), so
the container cases, the product image builds and the artifact boot are a host's measurements — `scripts/verify.sh` in
full, on the machine that holds the daemon, and the merge that follows it. What a run inside a session can prove is
`scripts/gate-quick.sh` over the binaries its change touched, and that gate's own last line says the tree is not
proven. The same split is what `prompts/orchestrate.md` states at its gate step and again where it closes, and those
two sentences are the only place that flow branches: one flow, one invocation, and the branch is about where it stops.

**A session's `scripts/verify.sh` is the daemon-free half, and its last line now says so.** The same script runs in a
session's container — `HS_SESSION_ID` is set there and is the only thing that tells it — and **only its last line
changes**: a host's is byte for byte `verify: <n> assertions, ok`, while a session's ends `verify: <n> assertions, <k>
checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this
run is the daemon-free half and the tree is not proven`. Every case's skip goes through `skip`, which appends to a file in
the work dir — an append survives a command substitution or a backgrounded case, where an increment would be lost — and
`<k>` is that file's lines, so it counts this gate's own cases (a phase's own skip prints and is not counted) and not the
`SKIP` lines `cargo test`'s daemon-shaped binaries and the build print beside them.
Every shape exits **0** — a `SKIP` measures nothing and is never a red gate — and the `summary` phase
(`case_gate_summary`) is what holds the sentences. The 20 cases a session's run can never measure are named, with the
guard each one skips at, in ADR-0171 D3, which `docs/gate.md`'s "Three shapes of run" points at. A session's proof of the
tree is unchanged: `scripts/gate-quick.sh` over the binaries its change touched, plus the host's run.

Both gates also exit 3 when this project's image vendors a crate set from another `Cargo.lock` or an npm cache from
another `web/package-lock.json` (`scripts/check-crate-set.sh`, which both run as a precondition before their first
phase): a stale project image, and an image rebuild rather than a code fix. **That check is this repository's own, not a
product mechanism**: the recipe writes the digest of the lock it vendored beside the crates and beside the npm cache,
and this project's script compares each with the tree's own file, naming which set is stale. Holosmith checks
no other project's image — it reads no project's lock, writes no label for one, and a session's start compares nothing
(ADR-0127). A project that vendors content copies the recipe's two `sha256sum` clauses and writes a script of its own.
`scripts/verify.sh` also exits 4 when a case could not measure because a build
could not fetch a source it pins — the case prints `UNREACHABLE <case>` at column 0 and stops the run (ADR-0111). The
classification is per pinned download — the musl cross toolchain from `musl.cc`, and the base recipe's pi install from
npm's registry — so `run_build` is the gate's one place for a command whose 4 is the run's rather than the case's
(ADR-0167). That
one is a host that did not answer and not a red tree: a `FAIL` there would make a promotion record a gate refusal
nobody made, which is why `scripts/deploy.sh`'s images phase answers 4 as well (ADR-0134).

`scripts/verify.sh` runs those three — after a `web` phase that runs `scripts/build-web.sh` when `web/dist` is
present, so the arm asserting the embedded app asserts one this run built and not one a previous run or a promoting
checkout left behind, and that prints a `SKIP` naming the reason when the tree carries no app — then `scripts/build.sh`
(which builds the web app again and checks what the artifact ships), `scripts/check-embed.sh`, and a boot of
`dist/<host-triple>/holosmith` — the artifact the `build` phase just produced, never `target/debug`. What that boot
measures about a session's terminal is the real thing and not a stub's: a container's pty on this machine's daemon,
driven through the pane's own
WebSocket with a stand-in `pi` that runs what is typed at it — a typed command and the answer it computes, a resize
read back with `stty size` through the pty, a reconnect's replay of the recorded screen, two panes at two widths and
the grid that follows them, and the screen an evicted session still hands a pane before closing it
(`case_terminal_pane`, ADR-0144). It measures no browser: the emulator is the app's, and `npm test` is where a
renderer is asserted. Do not invent a second build path: the phases are the build.

**A gate boot is another machine, and its names say so (ADR-0186).** Every `serve` a case boots to measure
something is booted with `container_prefix` and `network_prefix` set to `gate_` — one value, `scripts/verify.sh`'s,
injected by `ensure_gate_prefixes` where every boot passes — so its session containers (`gate_s_<id>`), session networks
(`gate_agents_<id>`), its three proxies (`gate_hs_egress`/`gate_hs_key`/`gate_hs_mcp`) and its self-test's probe network
(`gate_holosmith-selftest`) are the run's own. That is why **a gate run on a serving machine leaves that machine's three
proxies alone**: they are `hs_egress`, `hs_key` and `hs_mcp`, names no boot of this run composes, and no case may remove
one. A case that composes a name spells it with the four helpers beside `gate_prefix` and never with a literal, a sweep
takes `${gate_prefix}` and nothing of the machine's, and the run sweeps its own containers and networks at its start and
at its exit — a killed run's leftovers otherwise pin `holosmith-proxy:<version>` and make the next run's image case red
for a reason that is not the tree. Two names are still the machine's and a run may not take them. The **product image
tags**: a container of the machine's pins the tag it was built from, so `tag_held_by` is what the four cases that would
assert an absent tag ask first, each printing one `SKIP` per held tag naming the container (a serving machine's proxies
hold `holosmith-proxy:<version>`; a live session in a project without a recipe holds `holosmith-base:<version>`) and
reading the build's sentence for the tags it *could* make absent. And the **`egress` network**: `case_uninstall` measures
the teardown's refusal over it when the machine's proxies are attached, and removes and re-creates it — as it always did —
when nothing of the machine's is.

`scripts/verify-in-container.sh [<verify.sh argument>...]` runs that same gate **in a container** on this
machine's daemon (ADR-0109): this repository's own **project** image, `hs-holosmith:<digest>` from the recipe at
`docker/Dockerfile` (ADR-0126), by default — the same image a session here runs, which is the first time the gate's
container and a session's container are one artifact on purpose. It mounts the tree and its git dirs at their own
absolute paths, the invoking uid, `--network host`, and the host's `docker` CLI and socket for the run. It parses no
argument of its own — every argument and every exit status is `scripts/verify.sh`'s, so `--help` there is the gate's
usage — and it needs no host toolchain, because the image's is the gate's. Its refusals (root, no `docker` CLI, a
`DOCKER_CONTEXT` with no `DOCKER_HOST`, no daemon, a tree the daemon cannot see, a tag that cannot be composed, a named
image the daemon does not have, a project image that could not be built, a work root it cannot create or does not
own) are exit 2 with the fix named on the last line, above `scripts/project-image.sh`'s own cause where that is the
script that answered, and this tree's own image, when it is not on the daemon, is **built** (`scripts/project-image.sh
ensure`) rather than refused — an image a caller names (`HOLOSMITH_VERIFY_IMAGE`) must already exist. Its work root is
`/var/tmp/holosmith-verify-<6 hex of the tree's path>` — one short directory both sides of the container name, so a
case's own scratch is a bind source the daemon resolves — and the gate's own `work dir kept:` line prints that same
path, kept after a failed run for a reader to open (ADR-0169).

**Nothing here sources a file outside the tree.** The one prerequisite the gate cannot supply itself is the compiler:
`scripts/build.sh` refuses a rustc that is not `pins/rust.txt`'s, so a host whose `cargo` is another version fails the
`build` phase on the compiler rather than on the linker — putting the pinned rustc on `PATH` is that host's own act, and
this tree reads no toolchain file to do it. The linker is the script's problem, resolved in three places in order: `PATH`,
then this tree's `toolchains/`, then the pinned tarball fetched into `toolchains/` with its SHA-256 checked before
anything is extracted (ADR-0120). Nothing else is searched — no `~/.pi`, no `env.sh`, no `rustup` — and a session's
container already carries both.

Run it detached with the output going to `target/verify.log`, and poll that file for the sentinel; do
not block on the command's own stdout. That one fixed name is deliberate — the poller has to find the
log — and the honesty about the rest of `target/` is worth stating: `$WORK` is a `mktemp -d` and is the
only place a failed run's evidence lives, while every scratch tree a *case* makes is
`target/verify-<case>-$$` and carries the run's pid — except the few that have to be short, the `$WORK` trees a
case builds its machine under (`case_deploy_with_gate`'s whole machine among them) and the socket gardens, which a
killed run leaves behind under its own `TMPDIR` — `/tmp` on a host run, the wrapper's `/var/tmp` work root in a
container — where the sweep does not look. So a run that is killed leaves its scratch behind under a pid that is gone, and `target/verify.log` from it
stays where a poller would read it: check the file's mtime against the run you started before trusting a sentinel.

A failed case says where its evidence is: the `work dir kept:` line under the `FAIL` names `$WORK`, the tree
the case built its state in — its config, its responses, its shims, its log, and its socket. Read that tree
before the next run's cleanup removes it.

**A case that binds a unix socket must keep its path short.** `AF_UNIX` caps one at 107 bytes, and a name
built under the checkout is `$repo_root` plus 38 to 56 bytes — `target/verify-<case>-<pid>/docker.sock`,
`…/data/run/drain.sock` for a boot's admin socket, `…/data/smoke/admin/drain.sock` for a smoke run's,
depending on the case's name and the pid's digits — so a case binding there would need `$repo_root` itself
under 51 bytes (107 − 56), and the 83-byte worktree that made one fail built names of 122 to 139. No case
binds a host-to-host socket there any more: every `fake_docker_ping` stand-in is in `$WORK`, a `mktemp -d` of
about 20 bytes, as are the boots' `--admin-dir`s except `case_web_update`'s, so no segment of those names is the
checkout's. The exceptions are the sockets whose directory is also a container mount source, since a mount source
has to be a path the daemon can see: `case_smoke`'s smoke root, and `case_web_update`'s data root because a
promotion puts the smoke root at `<data root>/smoke`. Those roots stay under the checkout; `case_web_update` audits
its name with `scripts/verify.sh`'s `unix_socket_fits` — a checkout too deep for one is a `SKIP` naming the depth
rather than a `FAIL` naming a missing socket, which is why its root is `verify-web-` and the pid, eleven bytes
before the digits. The five deploy cases that boot a machine bind their socket **inside** a container, where the
tree is mounted a second time at `deploy_short_tree`, so `AF_UNIX`'s cap is the container path's business and not
the checkout's; the three that do not boot one (`case_deploy_ssh` and `case_deploy_with_gate` keep their sockets under
`$WORK` and audit them, and `case_deploy_switch_back` binds none — it never serves: one arm refuses at the preflight and
the other is a plan). `case_smoke`'s drain socket is the one binder a long path costs nothing, because `serve` warns
rather than refusing and the case measures the turn, not the drain. Every socket a case binds for itself except
that one is audited by the same helper, so a `TMPDIR` deep enough to overrun the cap is a `SKIP` naming the byte
count and the cap: the bind raises in a python child whose stderr the gate discards, and a missing socket is
also what a too-long path looks like.

And never `pgrep -f` a pattern that also appears in the command line you are running: the match is your
own shell, and `verify.sh` boots processes named for the binary anyway, so the name proves nothing
either way.

## Child hygiene: a killed run's children are the next run's problem

`cleanup` is an `EXIT` trap, and SIGKILL runs no trap. A run that is killed — a worker's turn ending, a
tool timeout, `kill -9` — leaves its children reparented to `systemd --user`: a `holosmith serve` that
holds a port, node stand-ins, python servers. They do not exit on their own, and the gate never
notices, so they accumulate across runs.

`verify.sh` therefore sweeps *before* its first phase and claims a record for itself (ADR-0089):

- `--claim` writes `target/verify-run-<pid>/owner` (`<pid> <starttime>`) and the run exports the
  directory as `HOLOSMITH_GATE_RUN`, so **every child a case spawns carries the marker with no spawn site
  opting in** — which is what makes the next case someone adds leak-proof too.
- The record is **not** removed when the run ends, not even a green one: the trap cannot know it left no
  survivor (one `extra_pid` slot is shared by several cases, and a case can forget its own child). The
  next run reports it, kills what still carries it, and removes it. That is one directory and one line of
  log per run, and it is what turns "every case behaves" into "the gate converges anyway".
- The sweep kills only processes carrying a **dead** run's marker (element equality on the NUL-separated
  `environ`, so `verify-run-12` never matches `verify-run-123`), and removes `target/verify-*-<pid>` whose
  trailing pid is gone. It never touches a container, a network, a session row, or anything outside a
  worktree's `target/`. **The run's own containers and networks are `scripts/verify.sh`'s to sweep and not this
  script's**: `gate_sweep` removes what `gate_prefix` names, at the run's start and in its `EXIT` trap (ADR-0186),
  because a name this run can compose is the one handle a killed run leaves behind.
- **A registered worktree this host cannot see is skipped, not refused**, with one line naming it. `git worktree list`
  is the repository's answer and the repository is shared, so a session's container path (`/work`, `/home/node/…`)
  stays registered after its container is gone, and a gate that stopped over one would measure nothing on a machine
  that runs several sessions. A `--worktree` the caller names still refuses a missing path, because that one is a typo.
- A pid is evidence in one direction only: a live pid spares both a stale record and a stale directory,
  even when that pid belongs to something else. That is deliberate; the header of
  `scripts/gate-cleanup.sh` says why, and says not to "fix" it.
- A leak from before the marker is cleared once with
  `scripts/gate-cleanup.sh --legacy --dry-run` (read the listing), then `--legacy --yes`. It prints what
  it will kill first, refuses without a terminal or `--yes`, and only touches argv shapes this gate makes.

A cleanup problem warns and never fails the gate: a leftover listener on a pinned port already fails in
the case that wanted it.

A worker's full gate is **one run, at the end of its turn**. A second run answers a question the first is
still answering, and holding one `bash` call open for the whole run is the mistake this rule
exists to prevent: the call outlives the worker, and the run ends with nothing said. If the work is cut
short, report the changed files, the gate state you last saw and what remains, rather than begin again.

Run deadlines are not repository config **for the machine's own agents**: `timeoutMs` and
`checkpointBeforeDeadlineMs` live only in `~/.pi/agent/extensions/subagent/config.json` — the tracked copy is
`.pi/subagents-config.json`, copied there by hand — and they are **user-scoped**, so they apply to every project
on the machine and to the end-of-turn drain of a `pi -p` run. A new value takes effect in a new Pi session. A
**session's** deadlines are repository config and a different file: `[agent]`'s `subagent_timeout_ms` and
`subagent_checkpoint_ms`, rendered into that session's agent directory on every start.

One thing this gate teaches the hard way: `doctor`'s `perms` check reads the file `--config` names and
compares it against the **0644** `scripts/deploy.sh`'s tree phase installs, so a fixture that writes a config with a
redirect under the shell's umask (0664) fails a case that has nothing to do with modes — write fixture configs with
`chmod 0644`, as `deploy_config` does.

The web app has its own gate:

```bash
cd web && npm ci && npm test && npm run build
```

The app is one dark surface: the sessions list, two bottom sheets and the update screen, with the session's terminal
unchanged and no navigation but the app bar's gear (ADR-0160). A screen's words are `copy.ts`'s and the update screen's
are `service.ts`'s, and `npm test` — the only gate with no browser in it — is what can see a sentence; the faces and
the mark are files under `web/public`, vendored rather than depended on, because a new npm package is a rebuild of the
image this project's sessions run in.

`scripts/build-web.sh` runs `npm ci` unless `web/node_modules/.holosmith-install` is there and no older than
`web/package-lock.json`, so a half-finished install is a reinstall rather than a `tsc: Permission denied` two steps
later (ADR-0122). A `node_modules` that only exists is not an install: delete it, or let the guard do it.

## Prerequisites, and what a `SKIP` means

`cargo build` needs rustc only. Everything past a debug run wants these on `PATH`, and a step that failed for
no visible reason is usually one of them missing:

- **rustc 1.100.0** on `PATH` — `pins/rust.txt` holds the version, and `scripts/build.sh` refuses a compiler that
  is not it. There is no `rust-toolchain.toml`: a `cargo build` fetches nothing beyond its declared dependencies, and the
  one fetch a script of this tree may make is `scripts/build.sh`'s cross toolchain into `toolchains/` (ADR-0120).
  A *session's* compiler is not this host's — it comes from the image its container runs — and "The offline workflow"
  below says which image that is and why. Full verification has two shapes: on the machine (`scripts/verify.sh`) or in
  this repository's image on that machine's daemon (`scripts/verify-in-container.sh`, ADR-0109). A *session's* container
  still carries no Docker daemon (ADR-0105, ADR-0106) — the daemon stays outside, and the wrapper is what hands one to a
  gate for the length of a run.
- **`x86_64-linux-musl-gcc`** for the shipped target. SQLite is compiled from
  source (`rusqlite`'s `bundled`), so the C toolchain crosses too; the image fetches the same one from musl.cc at build
  time, where the tarball's SHA-256 is the pin and a certificate that cannot be verified is a warning over it rather
  than a failed build (ADR-0116). `scripts/build.sh` takes it from `PATH` first, then from `toolchains/`, and fetches
  the pinned tarball into `toolchains/` when neither has it (ADR-0119, ADR-0120).
- **node and npm** for `scripts/build-web.sh`: Vite 7 needs node 20.19+, and `npm test` — node's own runner over
  `web/test/`, importing TypeScript directly — needs **node 22.18 or later** (22.6–22.17 need
  `--experimental-strip-types`). A bare `cargo build` never runs npm.
- **git 2.38 or newer**: the merge check runs `git merge-tree --write-tree`. macOS' `/usr/bin/git` shim reports
  2.20 until the Command Line Tools are installed; the preflight prints the version it found.
- **`openssl`**, in a session's image and on the host, for one reason: `holosmith proxy key` runs `openssl s_client`
  (the artifact is static and has no TLS stack, ADR-0048, ADR-0071) — a missing one is a 502 from the proxy, never a
  silent fallback — and `doctor --full` reports `Check::Openssl` rather than something `serve` refuses to start over.
- **`install`, `chmod`, `openssl`, `df`, `sha256sum`** for `scripts/deploy.sh`, and **`tar`, `timeout`, `od` and
  `git`** for `scripts/smoke.sh` (the build context is an archive on stdin, every read is bounded, and the ELF header is
  read from the bytes): every file action is one child, and the script's tree, gate and `--ssh` phases run those for
  real in the gate's cases, since a shim cannot show that `install -m 0600` produces a 0600 file. The programs the cases *do* stand in for are the ones a deploy cannot own
  here — `systemctl` (which parses the unit file a run wrote and runs its `ExecStartPre` and `ExecStart`), `loginctl`,
  `tailscale`, `docker` and `ssh` — because this host has no init to ask and no second machine to copy to. The script
  spawns no `sudo` and escalates nothing: the two `systemctl --user` commands a run prints when its unit is not the
  one your manager loads are yours to type, and `--root DIR` builds an unprivileged install tree, which is what every
  gate case uses — no case needs `sudo`.
- **systemd and tailscale** as `doctor` questions only: a LAN-only machine and a hand-run `serve` are supported. A
  deploy writes the **user** unit (`enable`), enables linger (`linger`) and only commands the manager when the unit it
  wrote is the one that manager loads, so a `--root` tree is installed and not started.

Optional, and each one is a `SKIP` with a reason rather than a failure — a machine without it is supported:

- **python3**: the gate cases that read a database or speak a socket by hand (`case_worktree`,
  `case_exit_classification`, `case_schema_newer`, `case_doctor_quick`, `case_terminal_chunks`, and
  `case_terminal_pane`, which speaks the pane's WebSocket) and `case_web_update`, which needs `free_port` because a
  promotion polls the port its config names rather than the one a `--port 0` boot reports, plus
  `scripts/schema-snapshot.sh`, which needs stdlib `sqlite3` because the CLI is not assumed to exist. `cargo test` covers the behaviour either
  way: **treat a `SKIP` line as "not measured here", never as a defect in your change.**
- **`$HOLOSMITH_TEST_IMAGE`** (default `pi-agent:local`): a Docker image with `sh`, `git` **and `node`** (the
  network self-test's probe is a node script, ADR-0044) whose default user is not root, for `tests/container.rs`
  and the two mount/reconcile cases. The two install cases run the artifact in it too, as the machine the command hands
  a home of its own (ADR-0108). It is run as the config's `base_image`, so a development machine may point that key at
  an image it tagged by hand. The two product images are `holosmith-proxy:<version>` and `holosmith-base:<version>` —
  the generic session image, and what `base_image` defaults to (ADR-0057, ADR-0114, ADR-0117). This repository's own
  toolchain is not a third: it is the recipe at `docker/Dockerfile`, whose image is `hs-holosmith:<digest>`
  (ADR-0126).
- **`dist/<triple>/holosmith`, or `$HOLOSMITH_TEST_HELPER` naming another** — for the two cases that launch a real
  session: `tests/agent.rs`'s and `tests/container.rs`'s. A session's container runs the **helper** as its main process,
  and a container cannot run the dynamically linked debug build `cargo test` links (a Debian-based image answers
  `weak version 'GLIBC_2.39' not found`), so those cases need the static artifact `scripts/build.sh` writes and print one
  `SKIP` naming it when it is not there. `scripts/verify.sh` runs its `cargo test` phase **before** its `build` phase, so
  on a cold tree those two SKIP inside the gate as well: what the gate measures from the shipped artifact there is
  `case_agent_launch` and `case_smoke` (ADR-0137).
- **A Docker daemon.** The development sandbox binds its socket because every story is a fact about a real
  `docker run` — that is host root by another name (anything reaching the socket can mount `/`), so it is
  granted deliberately and only when the socket exists. The empty-root run `scripts/check-static.sh` makes is a
  `FROM scratch` container on it (ADR-0108), so a machine without one prints a `SKIP` where it used to measure.

## The offline workflow: what a session can run

**A session has no network, so a project's image installs and caches everything at build time: an image build has
internet and a session does not.** What a session can run is therefore what the image its container was started from put
there, and that image is the **project's own**: a project with `<project root>/docker/Dockerfile` runs
`hs-<project>:<digest>` — the digest over the recipe's bytes and the base image's tag — and one without runs
`base_image`, the generic `holosmith-base:<version>` by default, which carries pi, the delegation extension
(`pi-subagents`), git, node and certificates and no compiler (ADR-0123). Nothing inside a session adds a toolchain to that list: an allow-list entry names a host, which is
`docs/egress.md`'s subject, and no entry supplies a compiler or a package manager the image lacks.

**Nothing builds that image ahead of time, so the container step builds what `docker run` needs** — the base first, the
project's own tag after, one build at a time per machine, under lock files in `<data>/images/locks` (ADR-0124). The
whole log is `<data>/images/<repository>.log` and the row's `status_reason` carries a bounded tail, so `building
hs-foo:…` and then the failing `RUN` are both facts an operator reads in the app. `holosmith image build <project>` is
that build on its own — it needs a daemon and it is idempotent on the tag's existence — and `image build --base`
pre-warms the base. A build has the internet and the session it produces does not, which is why a project's `apt-get`
belongs in its recipe.

**A project can check its own image in its own CI, in a session's shape.** `holosmith image run <project> -- <cmd>` runs
one command in the image the project's sessions would run: no network, `--cap-drop ALL`, `no-new-privileges`, this
machine's three limits, the data root's owner as `--user`, and the project's checkout writable at `/work` (`--work DIR`
overrides it). It builds the tag first when it is absent, under the same lock and into the same log a create uses, and
exits with the command's own status. The flags come from one value, `container::SessionShape`, which
`SessionContainer::run_args` passes too — a second spelling of `--cap-drop ALL` is a place to forget it. The
`docker run` line is printed on stderr, so a pipeline that cannot have holosmith can carry the line instead, and
`--user` is the flag a hand-written copy gets wrong: the invoking uid may have no passwd entry inside the image. It
writes no row, creates no network and touches no event log — it is one `docker run` (ADR-0130).

This repository is the project that needs a Rust toolchain, so its own image is a **project's** image like any other:
`hs-holosmith:<digest>` over `docker/Dockerfile` at the repository root, which is `FROM` the base image and installs the
pinned rustc, this tree's crate set vendored beside it and the web app's packages in its npm cache (ADR-0106,
ADR-0126). A machine whose projects are this tree needs no `base_image` key at all: the resolver finds the recipe, and a
session there — no network, nothing mounted, `CARGO_HOME` empty — runs `cargo build --locked`, `cargo fmt`,
`cargo clippy`, `cargo test` and `npm ci`/`npm test` with no flag, and `scripts/build.sh` too. **The gate does not prove
that**: a case that compiled this repository inside that image was a project measuring itself inside the product's gate,
so what the gate measures now is the **shape** a session's build runs in — `case_session_build`, whose subject is a
fixture project carrying node and no compiler, and whose facts are the invoking uid, `--network none`, a cache that uid
reads and cannot write, and npm's own sentence for a package the image does not hold (ADR-0128). A project's build
inside its own image — this one's included — belongs to that project's own CI (ADR-0131), which gets the same shape as
one command: `holosmith image run <project> -- <cmd>` (ADR-0130). `--locked` is the flag to keep; anything that would
move the lock is a host's work. A project that is not this one gets exactly what its own image installed, and the
measurements below are this tree's.

**A session's build spends disk, and that number has a key.** Measured in a session's shape (`--network none`, the
invoking uid, a session's `--cpus 2 --memory 4096m`): `cargo build --locked`, `cargo clippy --all-targets` and
`cargo test --no-run` write **9.2 GB** of `target/`, and the release builds took that to **9.6 GB** when the tree
built two architectures (ADR-0107).
Almost all of it is debug info — a linked test binary here is 111 MB and 18 MB once stripped, because each of the
integration binaries links the whole crate and carries its own copy of its DWARF. `session_disk_soft_gb` measures the
**whole worktree**, 20 by default, so a session that cleans up and builds again deletes `target/` between the two
rather than meeting the watchdog mid-turn; a tree left behind is what a later session pays for.

**`bash -c`, never `bash -lc`.** Measured in this repository's image: `bash -c 'command -v cargo'` answers
`/usr/local/cargo/bin/cargo`, and `bash -lc` answers nothing, as this host's uid and as a uid the image has no passwd
entry for. `-l` makes bash a login shell, Debian's `/etc/profile` re-sets `PATH` to its own literal list, and the
two prefixes the recipe's `ENV` adds — cargo and the musl.cc cross linker — are gone with it; an arbitrary uid's
`HOME` is `/` and holds no profile, so that reset is the whole of what `-l` buys a session.

**A new crate is the project's act, in two: a manifest and lock edit, then a rebuild of the image its sessions run.**
The vendored crate set is the lock's and nothing else, and measured under `--network none`, `cargo add rand` answers
``error: the crate `rand` could not be found in registry index.`` — a sentence about the image, not about a broken
registry. A crate the lock *does* name resolves, which is how the two are told apart. So a dependency the lock has never
seen is a manifest and lock edit that a host makes with its own `cargo fetch --locked`, then a rebuild of the image that
project's sessions run — for this repository, that recipe at `docker/Dockerfile`, giving `hs-holosmith:<digest>`.
`scripts/check-crate-set.sh` is what refuses the old image with its own sentence instead of letting every phase report
the same symptom (the exit-3 rule is in "Build and gates"). **An npm package is the same act in the same two halves**:
the lock is what the image's cache was filled from, so a `web/package-lock.json` edit alone does not move the image's tag
and a session's `npm ci` answers a package it cannot find in the offline cache, which is why the recipe writes that
lock's digest beside the cache and the same script compares it. That refusal is **this project's**: another project with
a recipe of its own writes its own check, copying `docker/Dockerfile`'s two `sha256sum` clauses and putting a script
beside them, because Holosmith reads no project's vendored crate set or npm cache (ADR-0127).

**A `SKIP` measures nothing.** In a container `cargo test` prints a `SKIP` for each integration binary that wants a
Docker daemon, and `scripts/build.sh`'s last step prints one for `git_tag` (the case builds in a `git ls-files` copy, so
there is no `.git` to `git describe`) and one for the x86_64 empty-root run (this container has no Docker daemon to make
one with): a green suite there says the tree compiles and its daemon-free half passes, and the proof is
`scripts/verify.sh` on a host (see "Build and gates").

## Running it by hand, and the traps in it

`serve` refuses a machine that cannot run its backend: the preflight checks the daemon, git and the disk before
the listener binds, prints one sentence per failure naming the fix, and exits 1 (ADR-0028). `--backend stub`
skips all of it and so does `role = "hub"`, which is why every gate boot and every phone-only demo uses one of
the two. Facts that cost an hour when you learn them the hard way:

- **A mount source must be a path the daemon can see, and `-v` does not say when it is not.** Docker resolves a
  bind source in the *host's* namespace, so a `mktemp -d` under a tmpfs `/tmp` becomes an empty root-owned
  directory with no error anywhere: the agent gets an empty `/work` and a `.git` that is not the repository.
  Keep scratch repositories under `target/`, as `tests/container.rs` and `case_container_mounts` do.
- **`docker_host`**: unset means `unix:///var/run/docker.sock`; a rootless daemon lives at
  `unix:///run/user/<uid>/docker.sock`; `tcp://` and `ssh://` are the other accepted spellings, and `ssh://` is
  reported *not checked* rather than passed. `permission denied` on the socket means the `docker` group, and the
  preflight's sentence names the group, not `systemctl`.
- **Docker Desktop's published ports are the VM's**: a `-p` port is reachable from that machine and not from a
  phone or the hub, which is why the listener is the host's own process.
- **The container appears seconds after the step returns**, and a killed `docker` CLI does not stop its
  container: anything that inspects a session waits for the row to say `idle`, and the next boot's reconcile is
  what makes a leftover boring.
- **A session's files**: the worktree is `<projects_root>/.worktrees/<id>` on branch `agent/<id>`, made with
  `git worktree add` from a commit the repository already has — no fetch, no remote — so a repository with no
  commit cannot be provisioned from. The mounts are the worktree at `/work`, the repository's `.git` at its own
  host path, and `.git/hooks` + `.git/config` read-only over it (ADR-0035). The agent's `pi-home` and its logs
  live under the **data root**, so a Docker session's data root has to be a path the daemon can see too. Every
  start writes `<data>/sessions/<id>/pi-home/gitconfig` and names it with `GIT_CONFIG_GLOBAL`, which is what lets a
  plain `git commit` in the container work: without it the image has no author to stamp and git refuses (ADR-0103).
- **The container is the agent**, and its shape is one value (ADR-0039, `container.rs`): attached (`-i`, never
  `--detach`), `--rm --init --cap-drop ALL --security-opt no-new-privileges`, one `--internal` network per session
  (`agents_<id>`), the six mounts (the four git paths, pi's directory, and this binary read-only at its own path for
  the pty helper, ADR-0136), the four switches that keep pi off the network (`NO_PROXY=key-proxy,mcp-proxy`,
  `PI_OFFLINE=1`, `PI_SKIP_VERSION_CHECK=1`, `PI_TELEMETRY=0`) and `TERM=xterm-256color`, without which a container
  started without a local terminal has no terminal type for pi's screen. Its main process is `holosmith pty --protocol
  1 -- pi …` — the helper, with pi on the pty it owns (ADR-0137) — so the container lives as long as the helper and the
  helper exits with pi's code. **Two questions are asked of the image before that launch, once per image per process**:
  the pi version, asserted against `pins/pi.txt`, and whether it carries the delegation extension, which decides
  whether the launch carries `-e /usr/local/lib/node_modules/pi-subagents`. The second is a fact about the image and
  not about a session — a host cannot read a container's filesystem — and the launch line names the answer
  (`(pi <version>, subagents present|absent)`), because pi fed an `-e` for a path that is not there prints one error
  and exits instead of starting (ADR-0155). "Ready" is the **first bytes** off the helper, under a 30 s bound. Every
  start is `docker rm -f` then `docker run`, serialised per session (ADR-0037). **Typing reaches the terminal through
  one WebSocket per pane** (`GET /api/sessions/{id}/terminal`, ADR-0138), which attaches to the pty the launch made and
  never spawns one. There is no prompt route: typing is the pane's, and the turn the server used to run retired with the
  transcript (ADR-0147).
- **The isolation is measured at every boot** (ADR-0044): a probe from `base_image` on a temporary internal
  network. `Passed` is a debug line, `Unknown` (no image, no daemon, a probe that did not finish) one warn, and
  `Failed` refuses the boot with the sentence naming what was reached. `hub` and `stub` run neither, and
  `tests/selftest.rs` prints one `SKIP` without a daemon.

## Measuring the credential path (V3–V5)

Three checks no gate may run, because they need **a real provider key**. `case_key_proxy` covers the half that
needs none (a stand-in `openssl` on `PATH`, asserting the bytes the proxy produces), and the by-hand procedure
is below. It needs a daemon and `base_image`, a git repository under `projects_root`, a data root under
`target/`, and `min_free_gb` low enough for the machine.

**Two of the three are not runnable in this build, and saying so is the point.** A session's terminal has an input
channel — one WebSocket per pane — and there is no prompt route behind it: the agent's calls are what spend a provider
key, and they happen on the terminal Holosmith hands it. V3's end-to-end and V5's "real turn" both needed a prompt and a
transcript, and neither exists (ADR-0147); what measures the key path today is `case_key_proxy` (the proxy's bytes
against a stand-in `openssl`), the store's own checks (`holosmith key list`, `doctor --full`'s `key-*` and `tool-key`
findings, and their gate case, which names a `401` and a `200`), and V4, which still asks a container a question.

- **Never put the key on argv**: `… holosmith key set <provider>` reads it from **stdin**.
- **V3** — **the half that runs today reads the container, not the agent.** `docker inspect s_<id>` must show no
  provider key in the environment, and the `pi-home` must carry the dummy. That is a fact about the credential path and
  needs no turn. The end-to-end half — a prompt, a transcript read back — no longer exists: there is no prompt route
  and no transcript (ADR-0147), and the agent's own calls are what spend the key, on the terminal Holosmith hands it.
- **V4** — the bundled catalog, asked of the image's pi in a container of its own:
  `docker run --rm --network none --entrypoint pi <base_image> --version` answers `pins/pi.txt`, which is what the
  launch's version assertion reads. (What this used to be — `printf '{"type":"get_available_models","id":"m1"}\n' |
  docker exec -i s_<id> pi --mode rpc --no-session` — described a session's process, and a session's process is now pi
  on a terminal: there is no RPC mode to ask. The session's own screen is the terminal, and the record mapping's
  fixtures went with the mapping (ADR-0147).)
- **V5** — `docker logs hs_key` names the session for a real turn (`session=<id> … status=forwarded`). Put a
  competing value where precedence says it wins (`<data>/sessions/<id>/pi-home/auth.json`) and the proxy logs
  `status=bad-key` with `session=-`; remove it and the turn works again. The provider's environment variable is
  the **weakest** source and does not displace the `models.json` key — which is why the seeded `pi-home` carries
  no `auth.json` and the container environment no provider key. **The "real turn" half is gone with the prompt route**,
  so what runs today is the precedence one — the competing `auth.json` and the proxy's `bad-key` line, which a
  `docker exec`'d or restarted container's own first request produces.

Two failure signatures worth recognising first: a `502 the provider closed the connection before answering`
means the forwarded request declared a `Content-Length` it did not carry, and `401 … session=- … status=bad-key`
for a session that exists means the proxy is reading a `keys.toml` from before the create — a file mount rather
than the directory.

## The stored tool key

The tool table is a second credential (ADR-0098), spent by `hs_mcp` (ADR-0099), and **measured** by `doctor --full`'s
`tool-key` finding (ADR-0101). A rotation is `printf '%s' '<new key>' | holosmith key set linear` and needs no
restart — the proxy loads the store per request and mounts the directory — and this is the end-to-end that proves the
new key is one Linear accepts. It needs a real key from the workspace's security settings, the internet, a daemon and
a session whose `[linear] mcp` is not `off`:

- inside the session's container, `pi mcp list` shows the **`holosmith-linear`** server, and one `list_projects`
  tool call answers;
- `docker logs hs_mcp | tail` shows the call attributed to it — `session=<id> tool=linear host=mcp.linear.app
  status=forwarded`;
- `holosmith doctor --full` on that machine shows `tool-key: pass` for the key, and the same line turns `fail` on a
  key revoked in the workspace's settings.

The machine's own configuration is the other half of the same credential, and `doctor --full` prints it as one
`linear` line (ADR-0157): `fail` when `[linear] mcp` is `readonly` or `write` with no key stored — the session's tool
call answers `503` and goes on — and `pass` or `unknown` otherwise, with the key's validity left to `tool-key`.

What the gate measures instead, with **no key and no internet**: `scripts/verify.sh`'s `case_doctor_tool_key` runs the
artifact five times against a stand-in `openssl` on `PATH` and asserts the findings — `unknown` with no key stored,
`fail` for a `401`, `pass` for a `200`, `linear: fail` for a configured mode with no key, `linear: pass` with one —
plus that `--quick` says nothing about either, and that the `linear` line starts no TLS client at all (the stand-in
counts its `s_client` calls). The two layers under that are split by what each can see: `doctor`'s own unit tests pin
the sentences and the hub arms, `tests/doctor.rs` drives the report's shape over a store it wrote (one `unknown` per
row with no key, one `fail` per row and one `linear: unknown` over an unreadable store, and nothing at all on
`--quick`) with no socket, and `mcpproxy`'s and `relay`'s unit tests pin the probe's bytes and the one
`openssl s_client` argument list.

## Fixtures

`tests/fixtures/node-project/` is the one fixture left: a project carrying node and no compiler, which
`case_session_build` and the gate's build case run in a session's shape. It is a fixture of an **image**, not of a
recording.

The five recorded pi turns and the replay that folded them through the production mapping are gone (ADR-0147). They
were the only automated driver the record mapping ever had, and a recording replayed through a mapping has nothing to
replay through once the mapping is deleted; what a session's output is now is bytes, and `case_terminal_pane` measures
those. **Do not re-record them**: a fixture whose subject does not exist is a file that can only drift.

## Migrations and the schema snapshot

A migration may **add**. `DROP`, `ALTER … DROP COLUMN` and `RENAME` are refused in any file whose slug is not
`contract` or `contract_*` (`schema::contract_violations`), and `tests/schema_previous.rs` compares
`docs/schema/previous.sql` as a subset — every table and column there must still exist. `verify.sh`'s
`migrations` phase is that second half, named so a migration author sees the rule in the output. A new migration
needs no `build.rs` edit: `cargo:rerun-if-changed=migrations` is already there.

**Refreshing the snapshot is a release step.** Start the release you are leaving once with an empty `--data-dir`
(that migrates it), then `scripts/schema-snapshot.sh <data root>/app.db`, and commit the result **with** the
contract migration that needed it — the diff is the record of what that release gave up. The file carries a
provenance line naming the release it came from.

A database from a **newer** release is not a refusal to start: `serve` warns and continues, because that is the
case expand/contract exists to make safe. `doctor --quick` is where the sentence becomes a refusal, which is why
a rollback across a schema-migrating release cannot start its `serve`.

Compaction (ADR-0032) retired with the message kinds it folded (ADR-0147), but the rule it left behind is a fact
about the log: a seq is **strictly increasing with gaps** and the next one is `last_seq + 1`, never `MAX(seq) + 1`.

## The release path: build, then one script

A release artifact is built by **the tree's own** `scripts/build.sh`, and where that runs is the caller's business: a
worker builds with the toolchain its turn has (the project image's, or a host's own on `PATH`), and
`scripts/verify-in-container.sh` runs the whole gate in that image on this machine's daemon (ADR-0109). The artifact is
`dist/<triple>/holosmith` with `holosmith.sha256` beside it, and a directory already holding a *different* binary for
the same tag is refused. **The container bounds what build code can reach; it does not judge what it does** — the diff
review is the gate. There is no verb that starts a builder container: a recipe compiled into binary N−1 building
release N meant a recipe fix landed one release late, with nothing in the output saying so (ADR-0121).

**The lifecycle is `scripts/deploy.sh`, a repository script, and the binary is the server** (ADR-0134). There is no
`holosmith install`, `deploy`, `upgrade`, `rollback` or `update`: a script is not shipped in the artifact, so the
machine that deploys is the machine with a checkout — and a promotion started from the browser has one too, because
the job runs the *candidate* tree's own script. Read the script's header before changing it; it is the specification.

- **The mode is bytes and no flag can force it.** `current` resolving to nothing **installs**, `current` holding
  exactly `--binary`'s (or `dist/`'s) bytes **repairs**, anything else **upgrades**; `--rollback` is the one override.
  A second run of the same tree is therefore a repair — three phases that write nothing and restart nothing — which is
  the whole recovery procedure. Those bytes are the ones the run **installs**, so a run that builds reads the mode again
  once the build has written them: `dist/` before a build is the previous build's, and a checkout pulled since the last
  deploy would otherwise read as a repair of bytes the machine does not run. That is why a promotion from the app builds
  before it decides, and why its gate is skipped for a repair only when the repair installs bytes it did not build.
- **The four phase lists are the contract**, and `case_deploy_install` reads them back as words:
  `install` = `build preflight images tree release switch enable linger health full`; `upgrade` = `build preflight
  images smoke drain tree release switch restart health prune`; `repair` = `build preflight health`; `rollback` =
  `preflight images smoke drain release switch restart health`. `--with-gate` puts `gate` in front of any of them.
- **`--with-gate` is the promotion's proof**: the candidate tree's own `scripts/verify-in-container.sh`, run in that
  tree's directory after `df -Pk` answers ten gigabytes free, with `HOLOSMITH_VERIFY_IMAGE` and
  `HOLOSMITH_BASE_IMAGE` removed so the wrapper composes its own tag. A gate that ends `refused`, `stale crate set` or
  `could not verify` ends the run **before** anything touches the machine. There is no `--acknowledge-review` any more:
  a measurement is the record, and the flag that stood for a human's word is gone (ADR-0110 D2, ADR-0134 D5).
- **A restarted release is polled for twenty seconds**, not for `--wait`. An upgrade puts `current` back once,
  restarts, polls once more and then ends wherever the tree is; a rollback does not guess a second time. The poll's
  answer counts only when `name` is `holosmith`, `version` is the release's **and** `uptime_s` is younger than the
  restart — every build of this program reports the same version, so the third fact is what makes it falsifiable.
- **Four exit codes**: 0 the machine is live (or installed and switched with the commands that finish it named), 1 a
  phase failed, 2 this run could not happen here, 4 an image build's pinned fetch did not answer (ADR-0111). A gate's
  status maps onto those and never adds a fifth: 0 **verified**, 1 **refused**, 3 **stale crate set** → 2, and 2, 125,
  126, 127, 137 or anything else → **could not verify** → 2, with 4 forwarded as 4.
- **Every refusal leaves the machine as it found it and says so** — **except a refusal after the drain**, which leaves
  the machine draining and says the restart is what clears it. **No database backup is taken**: the promotion's
  `VACUUM INTO backups/app-<ts>.db` went with the verb, `backup::Snapshots` is deleted, and `db::Reader::snapshot` has
  no caller. Do not describe one in a sentence, a refusal or a doc (ADR-0134 D7).
- **The config file belongs to the release that is live, and a switch back hands that release the file it found**
  (ADR-0184). The tree phase writes this binary's whole key table over the machine's, and a release that has added or
  removed a key refuses the other release's spelling of it — so an upgrade has the release `current` names load the file
  as it stands and refuses at the preflight when it cannot, and a run that ends with `current` still naming the release
  it found puts the bytes it found back before that release is restarted. `docs/config.md`'s "Keys that are gone" states
  the order an operator is meant to follow: a removed name is deleted, not renamed.
- **One writer.** The script writes the release tree, the config and the unit; `paths::Root` is how the binary *reads*
  them, and nothing in the artifact writes any of the three. `ExecStartPre=<current/holosmith> doctor --quick` and
  `case_deploy_install`'s boot of the unit through a `systemctl` stand-in are what keep the two honest.
- **A machine with no checkout** carries the script, its two templates and the smoke script: `scripts/deploy.sh --ssh
  user@host` copies five files (`scripts/deploy.sh`, `scripts/deploy/config.toml.in`,
  `scripts/deploy/holosmith.service.in`, `scripts/smoke.sh`, `dist/<triple>/holosmith`), verifies all five digests
  **there**, and runs the same script as the login's own account (ADR-0078). The templates travel because the script
  renders the config and the unit from them, and the smoke script travels because the smoke phase runs it.
- **A promotion from the app** is `POST /api/update`: `update::start` runs the candidate tree's script `--with-gate` in
  a transient user unit (ADR-0110 D4 — it must outlive the restart it performs), and `GET /api/update` answers the
  report file the script writes and the log. The route names no verb.

`scripts/smoke.sh --binary <artifact> --root <dir>` is the deploy's own candidate check and the only automated evidence
that a candidate can serve a session at all (ADR-0081, ADR-0148). Its `pi` is `holosmith container fake-pi --terminal`,
which draws one line on the pty and exits, so **no provider call is made** and the key proxy is never exercised.
Exit **0** passed, **1** a measurement failed — including the smoke image build, so a promotion must refuse it — and
**2** could not run here (no daemon, no `git`, a `--binary` that is missing, not executable, or for another CPU). The
script's `smoke` phase maps those three onto its line: 0 `ok`, 1 `failed`, and **2 `skipped` with the child's own
sentence, and the run goes on**. `HOLOSMITH_KEEP_SCRATCH=1` keeps the root. **A story that changes the container, git
or proxy paths owes this script a green exit**; a `--backend stub` dev run does not cover those paths. A machine with
no network for the smoke image's base is a **red** smoke test, not a quiet `SKIP`. Its recipe is a heredoc in the
script — not an embedded Dockerfile — so `--ssh` can carry it, and the gate holds its `FROM` to the base recipe's.

Rollback is `scripts/deploy.sh --rollback [--to TAG]`, the emergency brake, and it is a **mode**: nothing is installed
or compared. "One back" is the order the releases were **written** onto the tree (mtime), not tag order; `--to` may
name a newer release, which is how a mistaken rollback is undone. It drains first — joining a drain already in
progress, where an upgrade refuses one — and every refusal happens **before** the drain so nothing moves. It does not
back up, restore a database, or touch a row or container — the drain stops idle sessions with `server_restart` and the
next boot resumes them.

## Build settings that bite

- **Never export `RUSTFLAGS`.** `.cargo/config.toml` sets the linker and `relocation-model=static` per
  target, and cargo silently ignores `target.*.rustflags` when that variable is set — the build would ship a
  static-PIE binary with no error. `scripts/check-static.sh` asserts `statically linked` and an empty
  `readelf -d`, so the mistake fails loudly instead.
- **The version is `VERSION`, and `Cargo.toml` says `0.0.0`.** `build.rs` reads the file into `holosmith::VERSION`
  (the version `version`, `/api/health` and every image tag report), and the placeholder in `[workspace.package]` is
  what keeps a bump out of `Cargo.lock` — whose digest `scripts/check-crate-set.sh` compares against the crate set
  this project's image vendors, so a version living in the lock would make every bump read as a stale image and be the
  one edit a tree could not promote. Never read `env!("CARGO_PKG_VERSION")`: it answers the placeholder, and
  `tests/version_single_source.rs` fails on it. The golden config fixture and the two tests that read it substitute
  `<version>`, so a bump edits one file.
- **The git tag** is `HOLOSMITH_GIT_TAG`, else `git describe --tags --always --dirty`, else `unknown`.
  `scripts/build.sh` sets it; a bare `cargo build` does not, and because `build.rs`'s `rerun-if-changed` lines opt
  out of cargo's default rerun, a new tag on an unchanged tree leaves the old value in place: only
  `scripts/build.sh` guarantees a fresh tag.
- **`pins/pi.txt` is the only copy of the pi version.** Do not repeat the number in code, comments, docs or
  tests — `tests/pin_single_source.rs` fails if it appears in a second tracked file.
- **`pins/subagents.txt` is the only copy of the delegation extension's version**, and it is the one build argument
  a product image takes that no label writes: `HOLOSMITH_SUBAGENTS_VERSION` is declared above the base recipe's second
  install and below pi's, so a bumped extension costs that install rather than the layers above it (ADR-0115). It is
  not a `VersionInfo` field, not a `version --json` key and not a label — nothing reads it back, because the recipe's
  own bytes are already in `org.holosmith.binary-sha256`.
- **The rust base's reference is `pins/rust.txt`'s**, and it is handed to the recipes as `ARG HOLOSMITH_RUST_IMAGE`, so
  no recipe holds the digest and a bump is one edit — `tests/pin_single_source.rs` fails if the digest appears in a
  second tracked file (ADR-0118).
- The workspace root has one member, so a command from the root needs `-p holosmith`
  (`cargo run -p holosmith -- version`).
- **The fetch-nothing proof**, once per target: `cargo fetch --locked`, then a release build under
  `docker run --network none` in this repository's own image, `hs-holosmith:<digest>`. No case runs it any more — the gate
  stopped compiling this tree inside a container — so it is a host's own act, and `scripts/verify-in-container.sh` is not
  a substitute, because it runs on the host's network. `scripts/check-static.sh` also rejects a
  `source = "git+…"` entry in `Cargo.lock`. It covers cargo only: the binary embeds the web app, so a cargo-only build
  of a clone without `web/dist` still succeeds and serves a placeholder — build the app first and with
  `HOLOSMITH_REQUIRE_WEB=1`, which `scripts/build.sh` always does.

## Invariants an agent must not break

- **One binary, three roles.** `serve` runs the role in the config: `hub`, `server`, or `both`. A hub has no Docker and no sessions; it forwards. A server runs containers and owns the session API.
- **The event log is the source of truth for a session's *state*, and the terminal's record is the source of truth for what the agent printed.** One writer commits batches to SQLite (WAL, `synchronous=FULL`), then broadcasts; the log carries `session.status` and `error` and nothing else. Do not add a second writer or bypass the transition table in `sessions/state.rs`, and do not add an event kind for agent output — that stream is `terminal_chunks` (ADR-0140, ADR-0147).
- **All git work happens on the host.** Sessions get a git worktree and an `agent/<id>` branch; the server merges, diffs and publishes, and a delete removes the worktree, the branch and the WIP ref a previous release left. A container never owns the repository.
- **Isolation is topology, not configuration.** Per-session internal Docker networks, an egress proxy for allow-listed HTTPS, a key proxy that keeps provider keys out of containers, an MCP proxy that spends a tool's key for one host (joined while `[linear] mcp` configures a session, so a network-off session reaches Linear and nothing else — ADR-0157), hardened read-only `.git` mounts, `--cap-drop ALL`, no Docker socket in a session.
- **One listener.** The control listener serves the API and the app, on one origin and one port; a session's own dev server has no route through it (ADR-0151).
- **Forward-only migrations.** Add columns and tables; never drop or rename something the previous release reads. `docs/schema/previous.sql` is the snapshot the contract test compares.
- **The web app is embedded.** `build.rs` embeds `web/dist` (or a placeholder when it is absent). A release build must set `HOLOSMITH_REQUIRE_WEB=1`; `scripts/build.sh` does.
- **No browser in the gate.** Browser-only behaviour belongs in `web/test/` (`npm test`), not in `scripts/verify.sh`.

## Working style

- Read the neighbouring module's doc comment before changing it; the comments carry the reasons, not just the types.
- Prefer one spelling for one idea. The glossary records the chosen word and the words to avoid.
- Add a test at the layer that can actually fail: a unit test for a rule, an integration test for a wire shape, a `scripts/verify.sh` case for a shipped artifact or a real daemon.
- When a change alters a decision, add or update an ADR in `docs/adr/`. Decisions are the durable record now that the old story/spec files are gone.
- **A run that holds the machine closes its own ticket; a run inside a session stops at a comment.** The merge is a
  host's act because a merge is a write to the checkout the host has on disk: a session that moved `master` with a
  ref-only update would leave that checkout's index and working tree describing the commit before it, and the
  one-writer rule — one process owns a repository's refs and the checkout they belong to — is what the split keeps. So
  a session's handoff is a Linear comment naming the branch, the worktree, what the quick gate covered and what is
  still unrun: the ticket stays In Progress, and the merge and the Done are the host's.
- Keep the CLI help and user-facing sentences free of internal references.
