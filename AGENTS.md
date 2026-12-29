## User guidelines

- When reporting information to me, be extremely precise. Sacrifice grammar for the sake of concision

# Holosmith

Holosmith runs coding agents in isolated Docker containers on one machine you own, through a single Docker Compose
stack, and lets you drive them from a browser or phone. The repository's root `Dockerfile` builds the Compose service
images (`controller`, `broker`, `proxy`, `tls`, `cli`, `workspace`, `updater`, `dictation`) and the two GPU overlay
targets (`dictation-vulkan`, `dictation-rocm`); `compose.yaml` owns the stack, its fixed names and its pinned build
inputs; `web/` is the app the controller embeds.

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
| `crates/holosmith-core/src/` | Shared domain rules and types: config, project/companion/runtime/device declarations, paths, identity, pins, version, container shape and mounts, broker and pty protocols, dictation config/contract/sanitizer |
| `crates/holosmith-core/tests/` | Core integration tests, including the version/pin single-source checks |
| `crates/holosmith-controller/src/` | Controller: control listener, HTTP/PWA, SQLite state, session host, git operations, broker-backed session backend, dictation status/stream routes and VAD/orchestration, embedded web app and embedded recipes; `schema.sql` is the one database schema |
| `crates/holosmith-controller/tests/` | Controller integration tests, including `compose_contract`; `tests/support/` holds shared helpers and `tests/fixtures/` the node fixture project |
| `crates/holosmith-broker/src/` | Broker: the Docker socket owner, semantic broker server, session/companion/proxy containers, base image recipe (`images/base.Dockerfile`) |
| `crates/holosmith-broker/tests/` | Broker integration and healthcheck tests |
| `crates/holosmith-proxy/src/` | Proxy binary (`holosmith-proxy`): egress, key, MCP and pinned-source proxies, the TLS proxy (`tls`), the local dictation service (with its worker source under `crates/holosmith-proxy/worker/`) and the key store |
| `crates/holosmith-session/src/` | Session helper (`holosmith-session`): pty helper, Docker shim, Sysbox `session-init`, fake pi |
| `crates/holosmith-session/tests/` | Session helper tests |
| `crates/holosmith-updater/src/` | Updater binary (`holosmith-updater`): archives the deployment checkout's local `master`, selects the Compose GPU overlay from `[dictation] gpu`, rebuilds the Compose stack, polls health, and rolls back to the recorded previous commit |
| `crates/holosmith-cli/src/` | Operator CLI (`holosmith` binary): version, config, key, doctor (including the dictation model/backend check), project, image, proxy, drain, container helpers, pty; `tests/` holds CLI integration tests and `tests/golden/` the golden config fixture |
| `compose.yaml` | The single-machine Compose stack: fixed services `controller`, `broker`, `egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`, `tls-proxy` and `dictation`, profile-gated `cli`, `workspace` and `updater`; fixed `egress` network and project-scoped `dictation` bridge network; tracked `compose.vulkan.yaml`/`compose.rocm.yaml` GPU overlays; `broker` and `cli` bind host `/dev` read-only; top-level `x-build-args` is the one tracked pin source |
| `Dockerfile` | Multi-stage root Dockerfile with ten targets: `controller`, `broker`, `proxy`, `tls`, `cli`, `workspace`, `updater`, `dictation`, `dictation-vulkan`, `dictation-rocm`; it declares ARG names and repeats no pinned value |
| `.env.example` | The four `.env` values: required `HOLOSMITH_UID`/`HOLOSMITH_GID` and optional GPU-overlay `HOLOSMITH_VIDEO_GID`/`HOLOSMITH_RENDER_GID` |
| `VERSION` | The single semantic version source, read into the binaries |
| `holosmith.toml` | This repository's own **project file**: names its recipe `docker/Dockerfile`, requests `runtime = "sysbox"`, and carries any `[devices]` bindings selected by `[session] devices` |
| `docker/Dockerfile` | This repository's session/project recipe, built from the project root; installs Docker Engine for a Sysbox inner daemon |
| `web/` | Vite + TypeScript PWA (including the terminal bar and dictation client); built into `web/dist` and embedded in the controller binary |
| `scripts/` | `verify.sh` (full gate), `gate-quick.sh` (worker gate), `gates.sh` (shared gate contract), `gate-cleanup.sh`, `build.sh` (workspace/test helper only), `build-web.sh`, `check-static.sh`, `check-crate-set.sh`, `check-embed.sh` |
| `README.md` | Human overview: quick start, Compose layout, secrets, schema, everyday commands, building and testing |
| `docs/*.md` | Operator guides: requirements, egress, remote access, keys, troubleshooting, architecture, config, project file, gate |
| `docs/config.md` | Every config key: type, default, rule, and what reads it — the **machine's** file, not a project's |
| `docs/project-file.md` | The project's own `holosmith.toml`: the recipe it names, its `[devices]` bindings and `[session]`/companion selections, what writes it, and what a project without one runs |
| `docs/keys.md` | The tool-key runbook: rotating a stored key, why no restart is needed, and the `tool-key` and `linear` lines `doctor --full` prints |
| `docs/gate.md` | What a full verification measures, phase by phase and case by case, and indicative costs |
| `docs/adr/` | Architecture decisions, one decision per file |
| `prompts/` | The texts Holosmith gives pi: `session.md`, written to a session's `<pi-home>/AGENTS.md` on every start — the container's environment facts and the one way to extend the image (ADR-0183) — `APPEND_SYSTEM.md`, written to `<pi-home>/APPEND_SYSTEM.md`, and `retrospective.md`, the Retrospective feature's embedded prompt template. Skills and prompt templates are host resource directories configured under `[agent]` `skill_dirs` / `prompt_dirs` (ADR-0215) |
| `pins/pinned-hosts.txt` | The fixed hosts the pinned-source proxy allows an inner Docker daemon to reach — the only file under `pins/` |
| `GLOSSARY.md` | The project vocabulary — read it before naming anything |

The machine's config (`docs/config.md`) owns host `[runtimes]` only. A project's `holosmith.toml` owns its `[devices]`
bindings (`path`, optional `gid`/`projects`), and its `[session] devices` / companion `devices` select logical names from
that table; the broker reads the host project checkout and resolves them against that project's bindings (ADR-0216).
`[devices]` in machine config is an unknown key.

## Build and gates

The workspace is Rust 2024, `rust-version = "1.100"`: the shared `holosmith-core` library, the controller, broker, proxy,
session, cli and updater crates. `unsafe_code` is denied and `unwrap_used` is warned; CI treats warnings as errors. The denial
has exactly one bound exception: the pty helper's syscall module, `crates/holosmith-session/src/pty.rs`, where each
item that needs a system call carries `#[expect(unsafe_code)]` — so an allowance that stops being used fails the build,
and no other file has one (ADR-0136).

The proof of the tree is `scripts/verify.sh`, run in the workspace Compose service on a machine with Docker. On a
fresh checkout copy `.env.example` to `.env` and set `HOLOSMITH_UID` and `HOLOSMITH_GID` first (or export both
variables), because the service runs as that user. The two optional GPU-overlay group ids (`HOLOSMITH_VIDEO_GID` and
`HOLOSMITH_RENDER_GID`) are read only by `compose.vulkan.yaml`/`compose.rocm.yaml`; the base stack does not require
them, and the gate passes stand-ins only for the overlay checks:

```bash
docker compose --profile workspace build workspace
docker compose --profile workspace run --rm workspace scripts/verify.sh
```

The workspace image carries the pinned Rust, Node and musl toolchain and the operator tools; no host Rust or Node
installation is needed. `scripts/verify.sh` runs, in order: `fmt`, `clippy`, `web` when `web/dist` is present,
`test` (the whole suite with `HOLOSMITH_REQUIRE_WEB=1` when the app is present), `quick`, `summary`, `cleanup`,
`selection`, `build` (`scripts/build.sh` test helper plus `scripts/check-static.sh`), `embed`
(`scripts/check-embed.sh`), and the `controller` cases against the built artifact and role binaries. A full green run's
last line on a host or in a Sysbox session whose inner daemon answers is `verify: <n> assertions, ok`; a daemon-free
session's run ends by naming the checks it could not measure and says the tree is not proven. What a run covers and
indicative costs are in `docs/gate.md`.

`scripts/verify.sh` supports `--list` (one `<phase> <case> <tier>` line per case), `--case <name>` (repeatable), `--phase
<name>`, `--no-build`, `--keep`, and detached runs logged to `target/verify.log`. Selected runs print a sentence above
their last line naming what did not run and end `verify: <n> assertions over <k> of <m> cases, ok`; they are never the
proof. `--list` is the authoritative case vocabulary. The gate includes `case_compose_stack` (a real Compose build of
the root Dockerfile's eight default service images, a workspace, tls and dictation image smoke, overlay
config rendering, and a start with a generated override asserting the controller/broker healthchecks, the broker's
read-only `/dev` mount, the four session proxies, `dictation`'s hardening/loopback/mounts and `tls-proxy`'s refusal and
shape),
`case_tls_proxy` (the TLS proxy over the shipped artifact with the shared stand-in `ip`/`caddy` fixtures), `case_tls_proxy_serve`
(the built Caddy image against a node upstream for TLS, WebSocket, SSE and socket/move facts), `case_doctor_quick`
(whose dictation arms cover disabled, quick missing/present, and full mismatch/unknown; the full missing-model `fail`
is doctor's integration-test coverage) and `case_doctor_full`, `case_update` (the updater binary over a real git
archive with a stand-in Docker CLI and GPU-overlay selection) and `case_schema_mismatch` (the single-schema refusal).

A worker runs none of `cargo test` or `scripts/verify.sh` itself. The worker gate is:

```bash
scripts/gate-quick.sh <test-binary>...     # fmt, clippy, web when present, cargo test --lib, then the named binaries
scripts/gate-quick.sh --lib-only           # fmt, clippy, web, lib only (say so in the report when no binary is named)
scripts/gate-quick.sh --list               # the integration binary names to choose from
```

Name every test binary whose module you touched; the footer counts the binaries that did not run. A worker runs only
`scripts/gate-quick.sh`; in the workspace service that is the same `.env`/`HOLOSMITH_UID`/`HOLOSMITH_GID` setup as
above. `cargo test` and `scripts/verify.sh` belong to the parent. `scripts/gate-quick.sh` runs the
same `fmt`, `clippy`, `web`, `lib` and named-binary phases with the pinned toolchain and runs
`scripts/check-crate-set.sh` first; it derives the Rust pin from `compose.yaml`'s `x-build-args`. Inside a session its
toolchain is the image's; in the workspace service it is the workspace image's. If the tree has no `web/dist`, the
`web` phase reports a `SKIP` with that reason.

`scripts/build.sh` is a workspace/test helper only: it builds the web app, the static binaries into
`dist/<triple>/` and runs `scripts/check-static.sh`. It is never called by `docker compose build`, the root
`Dockerfile` or deployment. The root `Dockerfile` builds the web app directly with npm and the Rust workspace inside its
own build; `HOLOSMITH_REQUIRE_WEB=1` makes a missing app a build failure.

**Which half a run can do is the daemon's, not the session's label.** A plain `runc` session's container carries no
Docker daemon, so the container cases, the image cases and the controller boots are machine measurements —
`scripts/verify.sh` in full on a host, in the workspace service, or in a Sysbox session whose inner daemon answers, and
the merge that follows it. A **Sysbox** session's `session-init`
starts an inner Docker daemon local to the container (its socket at `/var/run/docker.sock`, storage under
`<data>/sessions/<id>/docker`, no host socket and no `ssh`); its project recipe installs Docker Engine (this repository's
`docker/Dockerfile` does), and its inner daemon reaches pinned package and toolchain sources through the fixed
`pinned-proxy` service (ADR-0195, ADR-0199, ADR-0200). When `docker info` answers there, the session runs the full
`scripts/verify.sh` — daemon, network and image cases included — and that gate is the proof. A session whose daemon
does not answer runs only `scripts/gate-quick.sh` over the binaries its change touched, and that gate's own last line
says the tree is not proven; the host's run or the workspace service run is then what proves the tree. The workspace
service is the checkout/CI spelling of the full gate; it is not a session command.

**Only a daemon-free session's `scripts/verify.sh` withholds `ok`, and its last line says so.** The script runs in a
session's container — `HS_SESSION_ID` is set there — and `gate_daemon_free_session` is true only when that session has
no answering Docker daemon (ADR-0200). **Only its last line changes**: a full run's is byte for byte `verify: <n>
assertions, ok`, while a daemon-free session's ends with a sentence naming `<k>` checks its own cases could not measure
and saying this run is the daemon-free half and the tree is not proven. Every case's skip goes through `skip`, which
appends to a file in the work dir; `<k>` is that file's lines, so it counts this gate's own cases and not the `SKIP`
lines `cargo test`'s daemon-shaped binaries and the build print beside them. Every shape exits **0** — a `SKIP`
measures nothing and is never a red gate — and `case_gate_summary` holds the sentences and the daemon predicate. A
Sysbox session whose inner daemon answers runs the daemon cases and ends in the full-gate shape.

Both gates also exit 3 when this project's image vendors a crate set from another `Cargo.lock` or an npm cache from
another `web/package-lock.json` (`scripts/check-crate-set.sh`, which both run as a precondition before their first
phase): a stale project image, and an image rebuild rather than a code fix (a host or the workspace image has no
marker, so it passes). That check is this repository's own, not a product mechanism: the recipe writes the digest of the
lock it vendored beside the crates and beside the npm cache, and this project's script compares each with the tree's own file. Holosmith checks no other project's image — it reads no
project's lock, writes no label for one, and a session's start compares nothing (ADR-0127). A project that vendors
content copies the recipe's two `sha256sum` clauses and writes a script of its own. `scripts/verify.sh` also exits 4
when a case could not measure because a build could not fetch a source it pins — the case prints `UNREACHABLE <case>` at
column 0 and stops the run (ADR-0111). The classification is per pinned download — the musl cross toolchain from
`musl.cc`, and the base recipe's pi install from npm's registry — so `run_build` is the gate's one place for a command
whose 4 is the run's rather than the case's (ADR-0167).

**A gate boot is a machine the run owns.** A boot starts its own controller state under `target/` or a case work dir,
with fixed session names `s_<id>`, fixed network `agents_<id>`, fixed companion `c_<session>_<name>`, fixed session
proxy container names (`egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`), the fixed `tls-proxy` and
`dictation` containers when a case measures them, and the fixed probe network
`holosmith-selftest`. A gate run on a machine that is serving must leave that machine's existing containers, proxies and
`egress` network alone: cases own their fixture proxies and clean up only what they created, and the Compose smoke case
uses a generated Compose override with a unique project, a host root mapped to `/var/lib/holosmith`, a unique host port
and a unique network name (and prefixed container names when a fixed-name service container exists, including
`tls-proxy` and `dictation`) so it never collides with a live stack while still building and starting the root
Dockerfile's eight default service images, running the workspace, tls and dictation image smokes, and asserting the
controller and broker healthchecks, the four session proxies' mounts and security, `dictation`'s hardening, 2 CPUs,
loopback-only publish, strict read-only mounts and bridge network, and `tls-proxy`'s HTTP-origin refusal, mount shape
and absence from `egress`. The gate sweeps its own fixture containers and networks at its start and in its
`EXIT` trap; a killed run's leftovers otherwise pin tags and make the next image case red for a reason that is not the
tree.

Run a long gate detached with output going to `target/verify.log` and poll that file for the sentinel; do not block on
the command's own stdout. `$WORK` is a `mktemp -d` and is the only place a failed run's evidence lives; every scratch
tree a case makes is under `target/` and carries the run's pid. A failed case's `work dir kept:` line under the `FAIL`
names `$WORK`, the tree the case built its state in — read that tree before the next run's cleanup removes it.

**A case that binds a unix socket must keep its path short.** `AF_UNIX` caps one at 107 bytes; a socket path under a
deep checkout can exceed it. A case audits its socket path and prints a `SKIP` naming the byte count and cap rather than
binding and failing cryptically. A mount source must be a path the daemon can see: keep scratch repositories under
`target/`, never a `mktemp -d` under a tmpfs `/tmp`.

And never `pgrep -f` a pattern that also appears in the command line you are running: the match is your own shell, and
`verify.sh` boots processes named for the binary anyway, so the name proves nothing either way.

## Child hygiene: a killed run's children are the next run's problem

`cleanup` is an `EXIT` trap, and SIGKILL runs no trap. A run that is killed — a worker's turn ending, a tool timeout,
`kill -9` — leaves its children reparented to `systemd --user`: a controller that holds a port, node stand-ins, python
servers. They do not exit on their own, and the gate never notices, so they accumulate across runs.

`verify.sh` therefore sweeps *before* its first phase and claims a record for itself (ADR-0089):

- `--claim` writes `target/verify-run-<pid>/owner` (`<pid> <starttime>`) and the run exports the directory as
  `HOLOSMITH_GATE_RUN`, so **every child a case spawns carries the marker with no spawn site opting in** — which is what
  makes the next case someone adds leak-proof too.
- The record is **not** removed when the run ends, not even a green one: the trap cannot know it left no survivor (one
  `extra_pid` slot is shared by several cases, and a case can forget its own child). The next run reports it, kills
  what still carries it, and removes it. That is one directory and one line of log per run, and it is what turns "every
  case behaves" into "the gate converges anyway".
- The sweep kills only processes carrying a **dead** run's marker (element equality on the NUL-separated `environ`, so
  `verify-run-12` never matches `verify-run-123`), and removes `target/verify-*-<pid>` whose trailing pid is gone. It
  never touches a container, a network, a session row, or anything outside a worktree's `target/`. **The run's own
  Compose/fixture containers and networks are the gate's to sweep and not this script's**, because a name this run
  created is the one handle a killed run leaves behind.
- **A registered worktree this host cannot see is skipped, not refused**, with one line naming it. `git worktree list`
  is the repository's answer and the repository is shared, so a session's container path (`/work`, `/home/node/…`) stays
  registered after its container is gone, and a gate that stopped over one would measure nothing on a machine that runs
  several sessions. A `--worktree` the caller names still refuses a missing path, because that one is a typo.
- A pid is evidence in one direction only: a live pid spares both a stale record and a stale directory, even when that
  pid belongs to something else. That is deliberate; the header of `scripts/gate-cleanup.sh` says why, and says not to
  "fix" it.
- A leak from before the marker is cleared once with `scripts/gate-cleanup.sh --legacy --dry-run` (read the listing),
  then `--legacy --yes`. It prints what it will kill first, refuses without a terminal or `--yes`, and only touches argv
  shapes this gate makes.

A cleanup problem warns and never fails the gate: a leftover listener on a pinned port already fails in the case that
wanted it.

A worker's full gate is **one run, at the end of its turn**. A second run answers a question the first is still
answering, and holding one `bash` call open for the whole run is the mistake this rule exists to prevent: the call
outlives the worker, and the run ends with nothing said. If the work is cut short, report the changed files, the gate
state you last saw and what remains, rather than begin again.

Run deadlines are not repository config **for the machine's own agents**: `timeoutMs` and `checkpointBeforeDeadlineMs`
live only in `~/.pi/agent/extensions/subagent/config.json` — the tracked copy is `.pi/subagents-config.json`, copied
there by hand — and they are **user-scoped**, so they apply to every project on the machine and to the end-of-turn
drain of a `pi -p` run. A new value takes effect in a new Pi session. A **session's** deadlines are repository config
and a different file: `[agent]`'s `subagent_timeout_ms` and `subagent_checkpoint_ms`, rendered into that session's
agent directory on every start.

The web app has its own gate:

```bash
cd web && npm ci && npm test && npm run build
```

The app is one dark surface with four screens: the sessions list, one session's terminal, the Retrospective screen
the app bar menu opens, and a report at `/retrospective/<stamp>` — with the two bottom sheets and no navigation but
the app bar's mark, wordmark, version and menu (ADR-0160, ADR-0211). A screen's words are `copy.ts`'s, and `npm test` —
the only gate with no browser in it — is what can see a sentence; the faces and the mark are files under `web/public`,
vendored rather than depended on, because a new npm package is a rebuild of the image this project's sessions run in.

`scripts/build-web.sh` runs `npm ci` unless `web/node_modules/.holosmith-install` is there and no older than
`web/package-lock.json`, so a half-finished install is a reinstall rather than a `tsc: Permission denied` two steps
later (ADR-0122). A `node_modules` that only exists is not an install: delete it, or let the guard do it.

## Prerequisites, and what a `SKIP` means

The Compose stack needs Docker Engine and the Docker Compose plugin (`docker compose`). Sysbox CE
(`sysbox-runc`, `sysbox-fs`, `sysbox-mgr`, registered as the Docker runtime `sysbox-runc`) is optional and
operator-installed; it is needed only by projects requesting `runtime = "sysbox"` (this repository's own project does),
and Holosmith never installs or escalates it. The workspace Compose service carries the pinned Rust, Node and musl
toolchain; no host Rust, Node, musl, openssl or systemd is required for deployment, tests or the gate. A host checkout
needs git for cloning and its own git credentials, and `~/.gitconfig` must exist because Compose mounts it read-only.

For a host that runs the gate outside the workspace service, `scripts/build.sh` refuses a cargo/rustc that is not the
version `compose.yaml`'s `x-build-args` pins; a session's compiler comes from its image, not the host. The musl
cross toolchain is in the workspace image and is fetched by the root Dockerfile build from its pinned URL and SHA-256;
the workspace image also carries Node and npm for `web/`.

Optional, and each one is a `SKIP` with a reason rather than a failure — a machine without it is supported:

- **python3**: the gate cases that read a database or speak a socket by hand and `case_terminal_pane`, which speaks
  the pane's WebSocket, print a `SKIP` where python3 is absent. `cargo test` covers the behaviour either way: **treat a
  `SKIP` line as "not measured here", never as a defect in your change.**
- **`$HOLOSMITH_TEST_IMAGE`** (default `pi-agent:local`): a Docker image with `sh`, `git` **and `node`** (the network
  self-test's probe is a node script, ADR-0044) whose default user is not root, for the daemon cases that use a
  stand-in session image (broker, container, terminal, self-test and internet-toggle). It is run
  as the config's `base_image`, so a development machine may point that key at an image it tagged by hand. A full gate
  run in a fresh Sysbox inner daemon, where neither the caller's image nor `pi-agent:local` exists, seeds an unlabeled
  stand-in over `holosmith-base:<version>` after `case_images` builds it (ADR-0214). The lazily
  built session base image is `holosmith-base:<version>`, which `base_image` defaults to (ADR-0057, ADR-0114,
  ADR-0117); this repository's own toolchain is its project image `hs-holosmith:<digest>` (ADR-0126).
- **`dist/x86_64-unknown-linux-musl/holosmith`, or `$HOLOSMITH_TEST_HELPER` naming another** — for the cases that
  launch a real session or check the static artifact. A session's container runs the **helper** as its main process,
  and a container cannot run the dynamically linked debug build `cargo test` links, so those cases need the static
  artifact `scripts/build.sh` writes and print one `SKIP` naming it when it is not there. `scripts/verify.sh` builds the
  artifact in its `build` phase before the controller cases; `cargo test` on a cold tree prints those `SKIP`s.
- **A Docker daemon.** A plain `runc` session's container has none; a Sysbox session's inner daemon is local to that
  container and answers `docker info` there, which is what puts a session's `scripts/verify.sh` in the full-gate shape.
  `scripts/check-static.sh` makes an empty-root `FROM scratch` container on the host daemon (ADR-0108), so a machine
  without one prints a `SKIP` where it used to measure.

## The offline workflow: what a session can run

**A session has no general Internet access, so a project's image installs and caches everything at build time: an
image build has internet and a session does not.** What a session can run is therefore what the image its container was
started from put there, and that image is the **project's own**: a project with `<project root>/docker/Dockerfile` runs
`hs-<project>:<digest>` — the digest over the recipe's bytes and the base image's tag — and one without runs
`base_image`, the generic `holosmith-base:<version>` by default, which carries pi, the delegation extension
(`pi-subagents`), git, node and certificates and no compiler (ADR-0123). Nothing inside a session adds a toolchain to
that list: an allow-list entry names a host, which is `docs/egress.md`'s subject, and a Sysbox session's inner daemon
reaches only the fixed pinned package and toolchain hosts through the fixed `pinned-proxy` service; neither supplies a
compiler or package manager the image lacks. This repository's own recipe (`docker/Dockerfile`) additionally installs
Docker Engine, CLI, containerd, buildx and compose from Docker's pinned Debian repository with the `docker` shim — it
keeps the base's final `USER node` and sets no `ENTRYPOINT` — which is what lets its Sysbox sessions start an inner
daemon and run the full gate.

**Nothing builds that image ahead of time, so the container step builds what `docker run` needs** — the base first, the
project's own tag after, one build at a time per machine, under lock files in `<data>/images/locks` (ADR-0124). The
whole log is `<data>/images/<repository>.log` and the row's `status_reason` carries a bounded tail, so `building
hs-foo:…` and then the failing `RUN` are both facts an operator reads in the app. `holosmith image build <project>` is
that build on its own — it needs a daemon and it is idempotent on the tag's existence — and `image build --base`
pre-warms the base. An image build has the internet and the session it produces has no general Internet (a Sysbox inner
daemon reaches only the fixed pinned sources through `pinned-proxy`), which is why a project's `apt-get` belongs in its
recipe.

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

**The workspace image is not an offline session image.** It carries the pinned Rust, Node and musl toolchain and the
operator tools and runs on the host network with the Docker socket; it does not carry the vendored crate set or npm
cache that `docker/Dockerfile` builds into a project image. Use `docker compose --profile workspace run --rm workspace
scripts/verify.sh` for checkout/CI work and the project image for a session.

**A session's build spends disk, and that number has a key.** Measured in a session's shape (`--network none`, the
invoking uid, a session's `--cpus 2 --memory 4096m`): `cargo build --locked`, `cargo clippy --all-targets` and
`cargo test --no-run` write **9.2 GB** of `target/`, and the release builds took that to **9.6 GB** when the tree
built two architectures (ADR-0107). Almost all of it is debug info — a linked test binary here is 111 MB and 18 MB once
stripped, because each of the integration binaries links the whole crate and carries its own copy of its DWARF.
`session_disk_soft_gb` measures the **whole worktree** plus a Sysbox session's inner Docker storage
(`<data>/sessions/<id>/docker`, measured through the broker's trusted helper — ADR-0205), **40 by default**: a
BuildKit Sysbox full-gate session measured 9.39 GiB of worktree plus 15.90 GiB of inner Docker storage, 25.29 GiB
together (ADR-0206), so a session that cleans up and builds again deletes `target/` between the two rather than
meeting the watchdog mid-turn; the built inner Docker storage is kept until the session is deleted, and a tree left
behind is what a later session pays for. The host-owned machine build cache under `<data>/cache/buildkit` is outside
this cap and bounded separately by `machine_build_cache_gb` (ADR-0209).

**`bash -c`, never `bash -lc`.** Measured in this repository's image: `bash -c 'command -v cargo'` answers
`/usr/local/cargo/bin/cargo`, and `bash -lc` answers nothing, as this host's uid and as a uid the image has no passwd
entry for. `-l` makes bash a login shell, Debian's `/etc/profile` re-sets `PATH` to its own literal list, and the two
prefixes the recipe's `ENV` adds — cargo and the musl.cc cross linker — are gone with it; an arbitrary uid's `HOME` is
`/` and holds no profile, so that reset is the whole of what `-l` buys a session.

**A new crate is the project's act, in two: a manifest and lock edit, then a rebuild of the image its sessions run.**
The vendored crate set is the lock's and nothing else, and measured under `--network none`, `cargo add rand` answers
``error: the crate `rand` could not be found in registry index.`` — a sentence about the image, not about a broken
registry. A crate the lock *does* name resolves, which is how the two are told apart. So a dependency the lock has never
seen is a manifest and lock edit that a host makes with its own `cargo fetch --locked`, then a rebuild of the image that
project's sessions run — for this repository, that recipe at `docker/Dockerfile`, giving `hs-holosmith:<digest>`.
`scripts/check-crate-set.sh` is what refuses the old image with its own sentence instead of letting every phase report
the same symptom (the exit-3 rule is in "Build and gates"). **An npm package is the same act in the same two halves**:
the lock is what the image's cache was filled from, so a `web/package-lock.json` edit alone does not move the image's
tag and a session's `npm ci` answers a package it cannot find in the offline cache, which is why the recipe writes that
lock's digest beside the cache and the same script compares it. That refusal is **this project's**: another project with
a recipe of its own writes its own check, copying `docker/Dockerfile`'s two `sha256sum` clauses and putting a script
beside them, because Holosmith reads no project's vendored crate set or npm cache (ADR-0127).

**A `SKIP` measures nothing.** In a daemon-free container `cargo test` prints a `SKIP` for each integration binary that
wants a Docker daemon, and `scripts/build.sh`'s last step prints one for `git_tag` (the case builds in a `git ls-files`
copy, so there is no `.git` to `git describe`) and one for the empty-root run (a daemon-free container has no Docker
daemon to make one with): a green suite there says the tree compiles and its daemon-free half passes, and the proof is
`scripts/verify.sh` on a host or in a Sysbox session whose inner daemon answers (`docker info`) or in the workspace
service, see "Build and gates".

## Running it by hand, and the traps in it

The stack is `docker compose up -d --build` from a checkout, and the operator commands run through `docker compose
--profile cli run --rm cli holosmith ...` against `/var/lib/holosmith/config.toml`. The controller refuses a machine
its preflight cannot pass — daemon, git, disk — prints one sentence per failure naming the fix, and Compose restart-loops
the service; `--backend stub` skips the provisioning checks. Facts that cost an hour when you learn them the hard way:

- **A mount source must be a path the daemon can see, and `-v` does not say when it is not.** Docker resolves a bind
  source in the *host's* namespace, so a `mktemp -d` under a tmpfs `/tmp` becomes an empty root-owned directory with no
  error anywhere: the agent gets an empty `/work` and a `.git` that is not the repository. Keep scratch repositories
  under `target/` and create every Compose bind source before `docker compose up`.
- **`docker_host`**: unset means `unix:///var/run/docker.sock`; a rootless daemon lives at
  `unix:///run/user/<uid>/docker.sock`; `tcp://` and `ssh://` are the other accepted spellings, and `ssh://` is
  reported *not checked* rather than passed. `permission denied` on the socket means the host account needs the `docker`
  group, and the container's `HOLOSMITH_GID` must be able to read the mounted socket.
- **Docker Desktop's published ports are the VM's**: a `-p` port is reachable from that machine and not from a phone,
  which is why the listener is the controller's own process.
- **The container appears seconds after the step returns**, and a killed `docker` CLI does not stop its container:
  anything that inspects a session waits for the row to say `idle`, and the next boot's reconcile is what makes a leftover
  boring.
- **A session's files**: the worktree is `<projects_root>/.worktrees/<id>` on branch `agent/<id>`, made with
  `git worktree add` from a commit the repository already has — no fetch, no remote — so a repository with no commit
  cannot be provisioned from. The mounts are the worktree at `/work`, the repository's `.git` at its own host path, and
  `.git/hooks` + `.git/config` read-only over it (ADR-0035). The agent's `pi-home` and its logs live under the **data
  root**, so a Docker session's data root has to be a path the daemon can see too. Every start writes
  `<data>/sessions/<id>/pi-home/gitconfig` and names it with `GIT_CONFIG_GLOBAL`, which is what lets a plain `git commit`
  in the container work: without it the image has no author to stamp and git refuses (ADR-0103).
- **The container is the agent**, and its shape is one value (ADR-0039, `container.rs`): attached (`-i`, never
  `--detach`), `--rm --init --cap-drop ALL --security-opt no-new-privileges`, one `--internal` network per session
  (`agents_<id>`), the six standard mounts (the four git paths, pi's directory, and this binary read-only at its own path
  for the pty helper, ADR-0136) plus, for a Sysbox session when `machine_build_cache_gb` is non-zero, the host-owned
  machine build cache scopes mounted read-only at `/var/cache/holosmith/buildkit/{base,project}` with a per-session
  writable `index.json.lock` overlaid, the four switches that keep pi off the network (`NO_PROXY=key-proxy,mcp-proxy`,
  `PI_OFFLINE=1`, `PI_SKIP_VERSION_CHECK=1`, `PI_TELEMETRY=0`) and `TERM=xterm-256color`, without which a container
  started without a local terminal has no terminal type for pi's screen. Its main process is `holosmith pty --protocol 1
  -- pi …` — the helper, with pi on the pty it owns (ADR-0137) — so the container lives as long as the helper and the
  helper exits with pi's code. A **Sysbox** session's launch is `--runtime sysbox-runc --user 0:0` so `session-init`
  starts the inner `dockerd`, mounts `<data>/sessions/<id>/docker` at `/var/lib/docker`, waits for the socket, then
  drops to the worktree uid for the helper and `pi`; it still has no host Docker socket, no `ssh` and no `--privileged`.
  **Two questions are asked of the image before that launch, once per image per process**: the pi version, asserted
  against the one `compose.yaml`'s `x-build-args` pins, and whether it carries the delegation extension, which decides
  whether the launch carries `-e /usr/local/lib/node_modules/pi-subagents`. The second is a fact about the image and not
  about a session — a host cannot read a container's filesystem — and the launch line names the answer (`(pi <version>,
  subagents present|absent)`), because pi fed an `-e` for a path that is not there prints one error and exits instead of
  starting (ADR-0155). "Ready" is the **first bytes** off the helper, under a 30 s bound. Every start is `docker rm -f`
  then `docker run`, serialised per session (ADR-0037). **Typing reaches the terminal through one WebSocket per pane**
  (`GET /api/sessions/{id}/terminal`, ADR-0138), which attaches to the pty the launch made and never spawns one. There
  is no prompt route: typing is the pane's, and the turn the server used to run retired with the transcript (ADR-0147).
- **The isolation is measured at every boot** (ADR-0044): a probe from `base_image` on a temporary internal network.
  `Passed` is a debug line, `Unknown` (no image, no daemon, a probe that did not finish) one warn, and `Failed` refuses
  the boot with the sentence naming what was reached. `stub` runs neither, and the broker's selftest cases print one
  `SKIP` without a daemon.
- **The fixed Compose session proxies are long-lived.** `egress-proxy`, `key-proxy`, `mcp-proxy` and `pinned-proxy` run
  on the `egress` network; the broker only creates each session's internal network and attaches those existing
  containers under their aliases. It never starts or replaces a proxy, and a session's delete leaves the proxies alone.
- **The TLS proxy is a separate fixed service.** `tls-proxy` (`holosmith-tls:local`, root Dockerfile target `tls`,
  `holosmith proxy tls`) is host-network, unprivileged (`cap_drop: [ALL]`, no capabilities added or file capability,
  `no-new-privileges:true`), and is not a session proxy or on `egress`. It derives its one site host and port from
  `https://` `control_origin` (a valid non-zero port; use an unprivileged port such as 8080 because it holds no
  capabilities; the default `http://localhost:8080` stays valid for local controller use), discovers `tailscale0`'s
  single IPv4 address, binds that address on the origin's port, fails
  closed without it (never `0.0.0.0`, loopback or another interface), renders Caddy's internal-CA Caddyfile under
  `<data_root>/tls`, exposes the relative `<data_root>/tls/root.crt` symlink and forwards WebSocket/SSE to the
  configured loopback `control_listen` (default `127.0.0.1:8080`), refusing a non-loopback or port-0 `control_listen`. Operators set the same tailnet name in `allowed_hosts`, install the **TLS root** (`root.crt`) on devices, and
  `docker compose restart controller tls-proxy` after an origin/data_root edit. It injects no `Tailscale-User-Login`
  header, so `owner` is not enforced through it; Tailscale/Headscale and tailnet ACLs are the prerequisite. No doctor
  check is added for it (ADR-0213).

## Measuring the credential path (V3–V5)

Three checks no gate may run, because they need **a real provider key**. Columns and verdicts are covered by the proxies'
unit tests and the gate's proxy cases with no key; the by-hand procedure is below. It needs a daemon and `base_image`, a
git repository under `projects_root`, a data root under `target/`, and `min_free_gb` low enough for the machine.

**Two of the three are not runnable in this build, and saying so is the point.** A session's terminal has an input
channel — one WebSocket per pane — and there is no prompt route behind it: the agent's calls are what spend a provider
key, and they happen on the terminal Holosmith hands it. V3's end-to-end and V5's "real turn" both needed a prompt and a
transcript, and neither exists (ADR-0147).

- **Never put the key on argv**: `… holosmith key set <provider>` reads it from **stdin**; through the cli service pipe
  it as `printf '%s' '<key>' | docker compose --profile cli run --rm -T cli holosmith key set <provider>`.
- **V3** — **the half that runs today reads the container, not the agent.** `docker inspect s_<id>` must show no
  provider key in the environment, and the `pi-home` must carry the dummy. That is a fact about the credential path and
  needs no turn. The end-to-end half — a prompt, a transcript read back — no longer exists: there is no prompt route and
  no transcript (ADR-0147), and the agent's own calls are what spend the key, on the terminal Holosmith hands it.
- **V4** — the bundled catalog, asked of the image's pi in a container of its own:
  `docker run --rm --network none --entrypoint pi <base_image> --version` answers the pi version
  `compose.yaml`'s `x-build-args` pins, which is what the launch's version assertion reads. (What this used to be —
  `printf '{"type":"get_available_models","id":"m1"}\n' | docker exec -i s_<id> pi --mode rpc --no-session` — described a
  session's process, and a session's process is now pi on a terminal: there is no RPC mode to ask. The session's own
  screen is the terminal, and the record mapping's fixtures went with the mapping (ADR-0147).)
- **V5** — `docker compose logs key-proxy` (or `docker logs key-proxy`) names the session for a real turn
  (`session=<id> … status=forwarded`). Put a competing value where precedence says it wins
  (`<data>/sessions/<id>/pi-home/auth.json`) and the proxy logs `status=bad-key` with `session=-`; remove it and the
  turn works again. The provider's environment variable is the **weakest** source and does not displace the `models.json`
  key — which is why the seeded `pi-home` carries no `auth.json` and the container environment no provider key. **The
  "real turn" half is gone with the prompt route**, so what runs today is the precedence one — the competing `auth.json`
  and the proxy's `bad-key` line, which a `docker exec`'d or restarted container's own first request produces.

Two failure signatures worth recognising first: a `502 the provider closed the connection before answering` means the
forwarded request declared a `Content-Length` it did not carry, and `401 … session=- … status=bad-key` for a session
that exists means the proxy is reading a `keys.toml` from before the create — a file mount rather than the directory.

## The stored tool key

The tool table is a second credential (ADR-0098), spent by `mcp-proxy` (ADR-0099), and **measured** by `doctor --full`'s
`tool-key` finding (ADR-0101). A rotation is `printf '%s' '<new key>' | docker compose --profile cli run --rm -T cli
holosmith key set linear` and needs no restart — the proxy loads the store per request and mounts the directory — and
this is the end-to-end that proves the new key is one Linear accepts. It needs a real key from the workspace's security
settings, the internet, a daemon and a session whose `[linear] mcp` is not `off`:

- inside the session's container, `pi mcp list` shows the **`holosmith-linear`** server, and one `list_projects` tool
  call answers;
- `docker compose logs --tail 100 mcp-proxy` shows the call attributed to it — `session=<id> tool=linear
  host=mcp.linear.app status=forwarded` (the fixed container name is `mcp-proxy`);
- `docker compose --profile cli run --rm cli holosmith doctor --full` shows `tool-key: pass` for the key, and the same
  line turns `fail` on a key revoked in the workspace's settings.

The machine's own configuration is the other half of the same credential, and `doctor --full` prints it as one
`linear` line (ADR-0157): `fail` when `[linear] mcp` is `readonly` or `write` with no key stored — the session's tool
call answers `503` and goes on — and `pass` or `unknown` otherwise, with the key's validity left to `tool-key`.

What the gate measures instead, with **no key and no internet**: `scripts/verify.sh`'s `case_doctor_tool_key` runs the
artifact against a stand-in `openssl` on `PATH` and asserts the findings — `unknown` with no key stored, `fail` for a
`401`, `pass` for a `200`, `linear: fail` for a configured mode with no key, `linear: pass` with one — plus that
`--quick` says nothing about either, and that the `linear` line starts no TLS client at all (the stand-in counts its
`s_client` calls). The layers under that are split by what each can see: `doctor`'s own unit tests pin the sentences,
`tests/doctor.rs` drives the report's shape over a store it wrote with no socket, and `mcpproxy`'s and `relay`'s unit
tests pin the probe's bytes and the one `openssl s_client` argument list.

## Fixtures

`tests/fixtures/node-project/` is the one fixture left: a project carrying node and no compiler, which
`case_session_build` and the gate's build case run in a session's shape. It is a fixture of an **image**, not of a
recording.

The five recorded pi turns and the replay that folded them through the production mapping are gone (ADR-0147). They
were the only automated driver the record mapping ever had, and a recording replayed through a mapping has nothing to
replay through once the mapping is deleted; what a session's output is now is bytes, and `case_terminal_pane` measures
those. **Do not re-record them**: a fixture whose subject does not exist is a file that can only drift.

## Schema

The database is created from one embedded schema, `crates/holosmith-controller/schema.sql`, and `SCHEMA_VERSION = 11`
is a literal in `crates/holosmith-controller/src/state/schema.rs` because `version --json` must answer without opening
a database. The schema has `schema_version`, `sessions`, `events` and `terminal_chunks` only; tables that belonged to
removed hub, multi-machine and push features are deliberately absent (ADR-0202).

Opening a missing or empty database creates the schema and records the version in one transaction; opening a database
recording the matching version proceeds; any other recorded version refuses before writes with the exact sentence from
`state::schema::mismatch_sentence`:

```text
the database at <database path> records schema <recorded>, and this build uses schema 11: this build does not migrate old databases — delete and recreate the data directory <data directory>
```

`doctor`'s `database` finding prints the same sentence for a mismatch and a pass for an absent or empty database.
Holosmith never automatically deletes a mismatched database; the operator deletes and recreates the data directory
explicitly (which also removes `data/secrets` and the dictation model under `data/dictation`; recreate both mode 0700,
install the model again if dictation is enabled, and run `key set` again). There is no migration runner, no numbered migration files, no previous-schema snapshot test and no
migration gate phase. A future schema change edits `schema.sql` and bumps `SCHEMA_VERSION`; automatic migrations are
not part of this build.

Compaction (ADR-0032) retired with the message kinds it folded (ADR-0147), but the rule it left behind is a fact about
the log: a seq is **strictly increasing with gaps** and the next one is `last_seq + 1`, never `MAX(seq) + 1`.

## The Compose stack and updates

`compose.yaml` is the single-machine stack and its names are fixed:

- Services and container names: `controller`, `broker`, `egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`,
  `tls-proxy` and `dictation`; profile-gated `cli`, `workspace` and `updater` (the updater service is built, not started,
  by the stack). Images: `holosmith-controller:local`, `holosmith-broker:local`, `holosmith-proxy:local`,
  `holosmith:local`, `holosmith-workspace:local`, `holosmith-updater:local`, `holosmith-tls:local` and
  `holosmith-dictation:local`. Networks: `egress` (fixed, non-internal) and the project-scoped `dictation` bridge network
  for `dictation`, which publishes `127.0.0.1:8091` loopback-only and is never attached to `egress` or a session network.
- Session names: container `s_<id>`, network `agents_<id>` (internal), companion `c_<session>_<name>`, self-test probe
  network `holosmith-selftest`, proxy aliases `egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`.
- `x-build-args` at the top of `compose.yaml` is the one tracked source for pinned builder images and build inputs
  (rust, node, alpine/debian/ROCm bases, the Caddy pin, pi and subagents versions, Docker packages, musl toolchain URL
  and SHA-256, whisper-rs-sys crate URL and SHA-256, Khronos Vulkan-Headers URL and SHA-256). The Dockerfiles declare
  `ARG` names and repeat no value; the
  workspace target exports the values as `ENV`; the binary's embedded pins read the same compose values when built
  (ADR-0201).
- The root `Dockerfile` has ten targets: the eight default service images `controller`, `broker`, `proxy`, `tls`, `cli`,
  `workspace`, `updater` and `dictation`, plus the AMD GPU overlay targets `dictation-vulkan` and `dictation-rocm`. Each
  service image contains only the binary and runtime tools it needs. The `controller` image has git, openssl and
  certificates and no Docker socket; the `broker` image holds the main `holosmith` helper/product binary,
  `holosmith-broker` and Docker CLI and has the healthcheck, staging the helper at `<data_root>/bin/holosmith` for
  sessions to mount; the `proxy` image holds `holosmith-proxy` on Alpine with openssl and certificates; the `tls`
  image holds `holosmith-proxy` and the pinned Caddy binary with ca-certificates and iproute2 and no file capability;
  the `dictation`/`dictation-vulkan`/`dictation-rocm` images hold `holosmith-proxy` and the whisper.cpp-backed C++
  worker with only its runtime libraries (the ROCm builder and runtime use the pinned ROCm base image, for which
  whisper.cpp requires HIP >= 6.1);
  the `cli` image holds the main CLI, git, openssl and Docker CLI/Compose; the `workspace` image holds the pinned Rust, Node and
  musl toolchain plus the operator tools; the `updater` image holds `holosmith-updater`, git, Docker CLI, buildx and
  Compose and no source-fetching client. No service build calls `scripts/build.sh`.
- `controller` and `broker` expose `--healthcheck`: the controller probes `/api/health` through its loaded config and
  validates the five-key payload (`name`, `version`, `uptime_s`, `machine_name`, `draining`); the broker connects to its
  configured Unix socket (`<data_root>/run/broker.sock`) with a bounded timeout and expects a Ping/Pong answer. The
  four session proxies, `tls-proxy` and `dictation` have no healthcheck and use `restart: unless-stopped`.
- Fixed layout `/var/lib/holosmith`: `config.toml`, `data/`, `data/secrets/` (0700), `data/tls/` (0700),
  `data/dictation/` (0700, operator-provided `model.bin` 0600), `projects/`; update state lives
  under `data/update/`. `.env` carries `HOLOSMITH_UID` and `HOLOSMITH_GID`, plus the optional `HOLOSMITH_VIDEO_GID`
  and `HOLOSMITH_RENDER_GID` used only by the GPU overlays (`compose.vulkan.yaml`/`compose.rocm.yaml`). Every deployment command runs from the
  deployment checkout's project root; Compose passes `${PWD}` as `HOLOSMITH_DEPLOYMENT_ROOT` and `${HOME}` to the
  broker, and mounts the deployment checkout read-only at `/deployment` for validation. Compose mounts the same
  absolute `/var/lib/holosmith` path into `controller`, `broker`, `cli` and `tls-proxy`; the four session proxies mount `config.toml`
  read-only (plus `data/secrets` for `key-proxy` and `mcp-proxy`); `tls-proxy` also mounts `config.toml` read-only and
  writes `<data_root>/tls`; `dictation` mounts `config.toml` and `data/dictation` read-only with `create_host_path:
  false` on its own bridge network and loopback publish `127.0.0.1:8091`; `workspace` mounts the checkout and the
  Docker socket; `broker` and `cli` also mount host `/dev` read-only (ADR-0218). Config and git credentials bind
  read-only with `create_host_path: false`, so the operator creates them first.
- `key-proxy` and `mcp-proxy` mount `/var/lib/holosmith/data/secrets` read-only as the owner. The broker attaches
  existing proxy containers to a session network under their aliases; it never starts or replaces proxies.
- **Dictation is a fixed local service.** `[dictation]` has only `enabled` (default `false`), `language` (default
  `"en"`) and `gpu` (default `"off"`); the operator-provided model lives at `<data_root>/dictation/model.bin` and is
  never built into an image or downloaded. The service reads config once at startup and the controller snapshots
  `enabled` and `gpu`, so an `enabled` or `gpu` change needs `docker compose restart controller dictation` (a
  `language`-only change needs `docker compose restart dictation`); `gpu` selects the AMD-only
  `compose.vulkan.yaml`/`compose.rocm.yaml` overlay (no NVIDIA/CUDA, no CPU fallback; the updater selects the overlay
  from the key and a malformed `gpu` fails closed before any Docker call). The controller owns status, PCM framing,
  energy VAD, partial scheduling, final assembly and the one machine-wide hold; the server sanitizer is authoritative
  and partials never touch the pty, while the browser inserts the final text once through the terminal WebSocket as
  keyboard bytes with no Enter. Audio and transcript text are never
  logged, persisted, put in the database, events or session record. `doctor` reports a missing/unreadable model
  (`info` under `--quick`, `fail` under `--full` when enabled, silent when disabled) and a `--full` backend mismatch.
  The terminal bar is a deliberate ADR-0152 exception (ADR-0214) and the retired key row does not return.
- Updates are replacing the stack by hand with `docker compose up -d --build` from the deployment checkout, or from
  the app through the ephemeral `holosmith-updater` container. The updater archives the local `master` (ignoring
  uncommitted changes), reads `[dictation] gpu` from the fixed read-only `config.toml` to select
  `compose.vulkan.yaml`/`compose.rocm.yaml`, rebuilds its own image then the core stack, polls health, records the
  deployed commit under `data/update/deployment.json`, and rebuilds the recorded previous commit when the new stack
  fails. Running sessions
  are dropped and no drain is performed. A browser press is `POST /api/update`, status is `GET /api/update` and its
  log `GET /api/update/log`; when the last update failed or rolled back, `POST /api/update/repair` creates an Update
  repair session; the app's app bar menu opens the Update sheet. There is no release tree, `current`
  symlink, promotion, remote deploy, signed manifest, systemd unit, or synthetic rollback image tag. The updater
  container is the one container request allowed to mount the host Docker socket; it is broker-composed and fixed,
  and its name is the single-flight lock. The database's single-schema refusal is a manual delete-and-recreate
  operation by the operator, never automatic; a schema bump makes the update fail health and roll back.
- Image subcommand: `holosmith image build <project>`, `holosmith image build --base`, `holosmith image build --force`,
  `holosmith image run <project> -- <cmd>`. Base and project images are lazily built by the broker, not Compose services;
  there is no product image build verb.

## Build settings that bite

- **Never export `RUSTFLAGS`.** `.cargo/config.toml` sets the linker and `relocation-model=static` per target, and
  cargo silently ignores `target.*.rustflags` when that variable is set — the build would ship a static-PIE binary with
  no error. `scripts/check-static.sh` asserts `statically linked` and an empty `readelf -d`, so the mistake fails loudly
  instead.
- **The version is `VERSION`, and `Cargo.toml` says `0.0.0`.** `crates/holosmith-core/build.rs` is the one reader of
  the file into `holosmith_core::VERSION` (the version `version`, `/api/health` and every image tag report). The
  placeholder in `[workspace.package]` keeps a bump out of `Cargo.lock` — whose digest `scripts/check-crate-set.sh`
  compares against the crate set this project's image vendors. Never read `env!("CARGO_PKG_VERSION")`: it answers the
  placeholder, and `crates/holosmith-cli/tests/version_single_source.rs` and
  `crates/holosmith-core/tests/version_pin_single_source.rs` fail on it. The golden config fixture
  (`crates/holosmith-cli/tests/golden/config-default.toml`) and the tests that read it substitute `<version>`, so a bump
  edits one file.
- **The git tag and commit** come from `HOLOSMITH_GIT_TAG` and `HOLOSMITH_GIT_COMMIT`, else `git describe --tags --always
  --dirty` and `git rev-parse HEAD`, else `unknown`. `scripts/build.sh` sets them; a bare `cargo build` does not, and
  because `build.rs`'s `rerun-if-changed` lines opt out of cargo's default rerun, only the script guarantees fresh
  values.
- **`compose.yaml`'s `x-build-args` is the only copy of every pin.** It also carries the Whisper source crate URL and
  SHA-256 and the Khronos Vulkan-Headers URL and SHA-256, without adding a pinned host. Do not repeat a pinned value
  or digest in code,
  comments, docs or tests — `crates/holosmith-controller/tests/pin_single_source.rs` and
  `crates/holosmith-core/tests/version_pin_single_source.rs` fail if it appears in a second tracked file. There is no
  pin file under `pins/` other than `pins/pinned-hosts.txt`, which is the runtime allow-list and not a build pin.
- The workspace root has seven members, so commands from the root name the package they mean: the CLI is `-p
  holosmith-cli` (`cargo run -p holosmith-cli -- version`), the controller is `-p holosmith-controller`, the broker is
  `-p holosmith-broker`, the proxy is `-p holosmith-proxy`, the session helper is `-p holosmith-session`, the updater
  is `-p holosmith-updater`, and the shared library is `-p holosmith-core`. Dictation adds no crate: the whisper.cpp
  worker is a C++ binary built by the root Dockerfile from the source tarball pinned in `x-build-args` (from
  `static.crates.io`, so no new pinned host); do not add it to `Cargo.toml` or `Cargo.lock`.
- **The fetch-nothing proof** of a project image: `cargo fetch --locked`, then a release build under `docker run
  --network none` in that project image. `scripts/check-static.sh` also rejects a `source = "git+…"` entry in
  `Cargo.lock`. It covers cargo only: the binary embeds the web app, so a cargo-only build of a clone without
  `web/dist` still succeeds and serves a placeholder — build the app first and set `HOLOSMITH_REQUIRE_WEB=1`, which
  `scripts/build.sh` does and the root Dockerfile's web build produces.

## Invariants an agent must not break

- **One Compose stack, fixed names.** One machine runs `controller`, `broker`, the four fixed session proxies,
  `tls-proxy` (the TLS proxy, not a session proxy; ADR-0213) and `dictation` (the fixed local dictation service on its
  own bridge network with loopback-only publish, never on `egress` or a session network; ADR-0214), plus the
  profile-gated `cli`/`workspace` services; the profile-gated `updater` service exists to build the updater image and
  the broker launches its fixed-name container ephemerally for an update; there is no hub, server/both role, prefix
  config or multi-machine forwarding.
- **The event log is the source of truth for a session's *state*, and the terminal's record is the source of truth for
  what the agent printed.** One writer commits batches to SQLite (WAL, `synchronous=FULL`), then broadcasts; the log
  carries `session.status` and `error` and nothing else. Do not add a second writer or bypass the transition table in
  `sessions/state.rs`, and do not add an event kind for agent output — that stream is `terminal_chunks` (ADR-0140,
  ADR-0147).
- **All git work happens on the host.** Sessions get a git worktree and an `agent/<id>` branch; the controller merges,
  diffs and publishes, and a delete removes the worktree, the branch and any WIP ref an earlier release left. A container
  never owns the repository.
- **Isolation is topology, not configuration.** Per-session internal Docker networks, a fixed egress proxy for
  allow-listed HTTPS, a fixed key proxy that keeps provider keys out of containers, a fixed MCP proxy that spends a
  tool's key for one host (attached while `[linear] mcp` configures a session, so a network-off session reaches Linear
  and nothing else — ADR-0157), a fixed pinned-source proxy for an inner daemon's fixed hosts (ADR-0199), hardened
  read-only `.git` mounts, `--cap-drop ALL`, and no host Docker socket or `ssh` in a session; a Sysbox session's daemon
  is inner and its storage is the session's own (ADR-0195). The broker attaches existing proxies and never starts or
  replaces them. The fixed `dictation` service is machine-local and controller-only — not a session proxy or a
  companion, never attached to a session network — and audio and transcript text are not persisted or logged.
- **One listener.** The control listener serves the API and the app, on one origin and one port; a session's own dev
  server has no route through it (ADR-0151).
- **One embedded schema, no migrations.** A new database is created from `schema.sql`; a schema mismatch refuses with
  the mismatch sentence and is never deleted automatically (ADR-0202). A future change edits the schema and bumps
  `SCHEMA_VERSION`.
- **One pin source.** `compose.yaml`'s `x-build-args` is the only tracked copy of pinned builder images and build
  inputs (including the Whisper source crate URL and SHA-256 and the Khronos Vulkan-Headers URL and SHA-256);
  Dockerfiles declare `ARG` names only and repeat no pinned values (ADR-0201).
- **The web app is embedded.** `build.rs` embeds `web/dist` (or a placeholder when it is absent). A release build must
  set `HOLOSMITH_REQUIRE_WEB=1`; `scripts/build.sh` and the root Dockerfile do.
- **No browser in the gate.** Browser-only behaviour belongs in `web/test/` (`npm test`), not in `scripts/verify.sh`;
  browser dictation UX (microphone capture, pointer hold, layout, live draft rendering, insertion) is node tests plus
  manual facts (ADR-0214).

## Delegated work and artifacts

- Host resources are mounted under `$PI_CODING_AGENT_DIR/resources/`: skills at `skills/<index>/<name>/SKILL.md` and
  prompt templates at `prompts/<index>`. Brief children with those exact absolute paths, never `~/.config/pi` paths;
  read only the named `SKILL.md` and its references. A worker's gate is `scripts/gate-quick.sh <test-binary>...`
  (`--list`, `--lib-only`) once at the end of its turn.
- A review brief names every required artifact by exact path, including prior artifact paths — diff, issue/spec,
  standards files, prior review or report, and output path — plus the target and worktree. Give the
  leaf-reviewer skill variant inline; do not ask a leaf reviewer to load an interactive parent skill, ask the user or
  spawn children.
- Delegated results default to the compact envelope (`status`, `final`, `artifact`, `runId`, `usage`); large content
  goes to an artifact file and only its path is returned. Verbose/raw output is opt-in. Never re-inject artifact or
  JSONL transcript content into the parent context; keep `outputs/` separate from `transcripts/` and index shared
  directories with `manifest.json`.
- Keep lane worktrees outside `/work` (for example `/tmp/hs-lanes/<lane>`), one writer per worktree, and remove
  worktrees, temporary branches and scratch before handoff.

## Working style

- Read the neighbouring module's doc comment before changing it; the comments carry the reasons, not just the types.
- Prefer one spelling for one idea. The glossary records the chosen word and the words to avoid.
- Add a test at the layer that can actually fail: a unit test for a rule, an integration test for a wire shape, a
  `scripts/verify.sh` case for a shipped artifact or a real daemon.
- When a change alters a decision, add or update an ADR in `docs/adr/`. Decisions are the durable record.
- **A run that holds the machine closes its own ticket; a run inside a session stops at a comment.** The merge is a
  host's act because a merge is a write to the checkout the host has on disk: a session that moved `master` with a
  ref-only update would leave that checkout's index and working tree describing the commit before it, and the
  one-writer rule — one process owns a repository's refs and the checkout they belong to — is what the split keeps. So
  a session's handoff is a Linear comment naming the branch, the worktree, what the quick gate covered and what is
  still unrun: the ticket stays In Progress, and the merge and the Done are the host's.
- Keep the CLI help and user-facing sentences free of internal references.
