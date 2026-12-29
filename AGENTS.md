## User guidelines

- When reporting information to me, be extremely precise. Sacrifice grammar for the sake of concision

# Holosmith

Holosmith runs coding agents in isolated Docker containers on one machine you own, through a single Docker Compose
stack, and lets you drive them from a browser or phone. The repository's root `Dockerfile` builds the Compose service
images (`controller`, `broker`, `proxy`, `tls`, `cli`, `workspace`, `updater`, `dictation`) and the two GPU overlay
targets (`dictation-vulkan`, `dictation-rocm`); `compose.yaml` owns the stack, its fixed names and its pinned build
inputs; `web/` is the app the controller embeds.

The README is the human overview. This file is the compact always-on core — repository map, required gates,
invariants and working style. Detailed build, gate, configuration, credential and troubleshooting notes live under
`docs/` and are linked where they belong.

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
| `docs/keys.md` | The tool-key runbook: rotating a stored key, why no restart is needed, the `tool-key` and `linear` lines `doctor --full` prints, and the by-hand credential checks |
| `docs/gate.md` | What a full verification measures, phase by phase and case by case, the shapes of a run, cleanup, fixtures and indicative costs |
| `docs/architecture.md` | The Compose topology, session state, isolation and image-build architecture |
| `docs/requirements.md` | Host prerequisites, Compose stack dependencies, the offline workflow, build traps and the provider key |
| `docs/troubleshooting.md` | Operating the stack, schema mismatch, workspace/Sysbox verification and refusals |
| `docs/adr/` | Architecture decisions, one decision per file |
| `prompts/` | The texts Holosmith gives pi: `session.md`, written to a session's `<pi-home>/AGENTS.md` on every start — the container's environment facts and the one way to extend the image (ADR-0183) — `APPEND_SYSTEM.md`, written to `<pi-home>/APPEND_SYSTEM.md`, and `retrospective.md`, the Retrospective feature's embedded prompt template. Skills and prompt templates are host resource directories configured under `[agent]` `skill_dirs` / `prompt_dirs` (ADR-0215) |
| `pins/pinned-hosts.txt` | The fixed hosts the pinned-source proxy allows an inner Docker daemon to reach — the only file under `pins/` |
| `GLOSSARY.md` | The project vocabulary. Do not read it whole: use the term index at the top, then grep the term or read its section entry |

The machine's config (`docs/config.md`) owns host `[runtimes]` only. A project's `holosmith.toml` owns its `[devices]`
bindings (`path`, optional `gid`/`projects`), and its `[session] devices` / companion `devices` select logical names from
that table; the broker reads the host project checkout and resolves them against that project's bindings (ADR-0216).
`[devices]` in machine config is an unknown key.

## Where the details live

- Build traps, pins, toolchain, offline images and disk: [docs/requirements.md](docs/requirements.md#build-settings-that-bite)
  and [docs/requirements.md](docs/requirements.md#the-offline-workflow).
- Compose stack, updates and by-hand traps: [docs/config.md](docs/config.md#compose-stack-and-updates) and
  [docs/config.md](docs/config.md#running-the-stack-by-hand-and-the-traps-in-it).
- Credentials: [docs/keys.md](docs/keys.md#measuring-the-credential-path), [docs/keys.md](docs/keys.md#the-stored-tool-key-the-by-hand-procedure)
  and [docs/egress.md](docs/egress.md).
- Schema: [docs/troubleshooting.md](docs/troubleshooting.md#schema-mismatch) and [docs/troubleshooting.md](docs/troubleshooting.md#schema).
- Fixtures, gate cases, selection and cleanup: [docs/gate.md](docs/gate.md).
- Prerequisites and what a `SKIP` means: [docs/requirements.md](docs/requirements.md) and [docs/gate.md](docs/gate.md#what-a-case-needs-and-what-a-skip-means).

## Build and gates

The workspace is Rust 2024, `rust-version = "1.100"`: the shared `holosmith-core` library, the controller, broker, proxy,
session, cli and updater crates. `unsafe_code` is denied and `unwrap_used` is warned; CI treats warnings as errors. The denial
has exactly one bound exception: the pty helper's syscall module, `crates/holosmith-session/src/pty.rs`, where each
item that needs a system call carries `#[expect(unsafe_code)]` — so an allowance that stops being used fails the build,
and no other file has one (ADR-0136).

**The proof of the tree is `scripts/verify.sh`.** In the workspace Compose service (or a Sysbox session whose inner
daemon answers `docker info`), after `.env` carries `HOLOSMITH_UID`/`HOLOSMITH_GID` or both are exported:

```bash
docker compose --profile workspace build workspace
docker compose --profile workspace run --rm workspace scripts/verify.sh
```

A full green run's last line is `verify: <n> assertions, ok`. A selection (`--case`, `--phase`) is never the proof,
and `--list` is the authoritative case vocabulary. A daemon-free session runs only the daemon-free half and its last
line says the tree is not proven; a plain `runc` session has no Docker daemon.

**A worker runs only the worker gate:**

```bash
scripts/gate-quick.sh <test-binary>...     # fmt, clippy, web when present, cargo test --lib, then the named binaries
scripts/gate-quick.sh --lib-only           # fmt, clippy, web, lib only (say so when no binary is named)
scripts/gate-quick.sh --list               # the integration binary names to choose from
```

Name every test binary whose module you touched; the footer counts the binaries that did not run. A worker's full gate
is **one run, at the end of its turn**; a second run answers a question the first is still answering. If work is cut
short, report the changed files, the gate state last seen and what remains rather than begin again. `cargo test` and
`scripts/verify.sh` belong to the parent.

Both gates exit 3 when this project's image vendors a crate set or npm cache from another lock file
(`scripts/check-crate-set.sh` — a stale image, rebuild it; a host or the workspace image has no marker), and
`scripts/verify.sh` exits 4 when a pinned build source cannot be fetched. Both are run-level endings, not code fixes;
see [docs/gate.md](docs/gate.md) for the full contract.

**Which half a run can do is the daemon's, not the session's label.** A plain `runc` session's container carries no
Docker daemon; a **Sysbox** session's `session-init` starts an inner Docker daemon local to the container (socket at
`/var/run/docker.sock`, storage under `<data>/sessions/<id>/docker`, no host socket and no `ssh`), reaches pinned
package and toolchain sources only through the fixed `pinned-proxy` service, and when `docker info` answers it runs the
full `scripts/verify.sh`. The workspace service is the checkout/CI spelling, not a session command. A gate boot owns its
own fixed names, sweeps its containers and networks, keeps scratch repositories under `target/` and short socket
paths; run a long gate detached to `target/verify.log` and poll the file. Never `pgrep -f` a pattern that also appears
in your command line; `scripts/gate-cleanup.sh` sweeps dead runs' children.

The web app has its own gate:

```bash
cd web && npm ci && npm test && npm run build
```

The app is one dark surface with four screens: the sessions list, one session's terminal, the Retrospective screen the
app bar menu opens, and a report at `/retrospective/<stamp>` — with the two bottom sheets and no navigation but the
app bar's mark, wordmark, version and menu (ADR-0160, ADR-0211). A screen's words are `copy.ts`'s, and `npm test` — the
only gate with no browser in it — is what can see a sentence; the faces and the mark are files under `web/public`,
vendored rather than depended on, because a new npm package is a rebuild of the image this project's sessions run in.

Build traps that always apply (full detail in [docs/requirements.md](docs/requirements.md#build-settings-that-bite)):
**never export `RUSTFLAGS`** (cargo ignores `.cargo/config.toml`, silently breaking the static artifact); the version is
`VERSION`, and `Cargo.toml` stays `0.0.0`; `compose.yaml`'s `x-build-args` is the one pin source (never repeat a pinned
value or digest elsewhere); use `bash -c`, never `bash -lc`, in a session; a new crate or npm package needs a host lock
update and an image rebuild (`Cargo.lock`/`web/package-lock.json` are vendored into the project image).

## Lanes and worktrees

- **Lane worktrees stay outside `/work`.** Parallel lane worktrees (from `git worktree add` or `subagent worktree: true`)
  must live outside the session's `/work` tree, for example under `/tmp/hs-lanes/<lane>`, and never nested inside
  `/work` or the repository checkout. A lane nested under `/work` inherits `/work/AGENTS.md` and also carries the
  lane's own copy, so pi discovers and injects `AGENTS.md` twice in the child's system context; outside `/work` the lane
  sees one copy. If a managed worktree base can be configured (`worktreeBaseDir` / `PI_SUBAGENTS_WORKTREE_DIR`), point
  it at a path outside `/work`.
- Remove lane worktrees and temporary branches when merged, before finishing.
- Brief children on the exact files, terms and doc sections they need. Do not instruct a worker or reviewer to read
  `AGENTS.md` or `GLOSSARY.md` whole; point at the specific section or term instead.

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
- Prefer one spelling for one idea. Use `GLOSSARY.md`'s term index and targeted entry reads (grep the term or read its
  section) instead of reading the whole file; when writing a brief or review request, name the exact term or section.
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
