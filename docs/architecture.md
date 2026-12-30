# Architecture

Read this before trusting the machine with a repository: the Compose stack, the state machine, and where isolation
actually comes from. [Back to README](../README.md).

```text
                    phone / browser
                          │  HTTPS on the control_origin port, tailnet address
                          ▼
                 ┌────────────────────────────┐
                 │ tls-proxy (host network)   │  Caddy internal CA on tailscale0 IPv4
                 └──────────────┬─────────────┘
                                │ http://<control_listen>
                 ┌──────────────▼─────────────┐
                 │ controller (control listener) │  API + embedded PWA
                 └──────────────┬─────────────┘
                                ├─ loopback 127.0.0.1:8091 ──► dictation (own bridge network, read-only model, one local worker)
                                │ Unix socket <data_root>/run/broker.sock
                          ┌─────▼─────┐
                          │  broker   │── Docker socket ──► session container s_<id>
                          └───────────┘                         │
                                                            agents_<id> (--internal)
                                                            ├─ key-proxy      (alias key-proxy)
                                                            ├─ mcp-proxy      (alias mcp-proxy, while [linear] mcp configures)
                                                            ├─ pinned-proxy   (alias pinned-proxy, always)
                                                            └─ egress-proxy   (alias egress-proxy, when Internet access is on)

fixed Compose session proxy services on the non-internal egress network:
  egress-proxy · key-proxy · mcp-proxy · pinned-proxy
TLS proxy (not a session proxy, not on egress): tls-proxy
dictation service (not a session proxy, not on egress or any agents_<id>, own bridge network, read-only model): dictation
profile-gated services: cli (operator CLI) · workspace (tests and full gate) · updater (builds the updater image)
```

**The broker is the only Docker seam.** The controller talks to `holosmith-broker` over a Unix socket with semantic
requests (session image, network, session container, companions, attach stream, container lifecycle) and never holds
the Docker socket or runs `docker`; the broker validates policy, composes containers and owns the host Docker adapter.
The controller still owns rows, events, git worktrees and recorded terminal chunks, and attaches each session's stdio
through the broker's stream (ADR-0191, ADR-0194). The broker also launches the ephemeral `holosmith-updater` container
for an update; that one broker-composed request is the sole exception that may mount the host Docker socket, and it
cannot name arbitrary mounts or flags. The broker stages its embedded `holosmith` helper at
`<data_root>/bin/holosmith`, the host-visible path a session mounts read-only and the controller names in its requests
(ADR-0203).

**One Compose stack.** `compose.yaml` describes one single-machine stack: `controller`, `broker`, the four session
proxy services, the fixed TLS proxy service (`tls-proxy`), the fixed dictation service (`dictation`) and the
profile-gated `cli`, `workspace` and `updater` services. The tracked `compose.vulkan.yaml` and `compose.rocm.yaml`
overlays switch the dictation build target and device mappings for AMD GPUs.
Service names, container names, the proxies' fixed names (`egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`),
`tls-proxy`, `dictation` and the `egress` network name are fixed by the deployment rather than composed from config
prefixes. The root `Dockerfile` has ten targets: the eight service images built by default (`controller`, `broker`,
`proxy`, `tls`, `cli`, `workspace`, `updater`, `dictation`) and the two GPU overlay targets (`dictation-vulkan`,
`dictation-rocm`); local images use fixed `:local` tags. The pinned builder images and build inputs live in
`compose.yaml`'s top-level `x-build-args`; the Dockerfiles declare `ARG` names and repeat no pinned value. The
controller and broker expose `--healthcheck` modes used by Compose healthchecks; the four session proxies rely on
`restart: unless-stopped`. `tls-proxy` is the one non-loopback listener: it binds the `tailscale0` IPv4 address on
the non-zero port its `https://` `control_origin` names (use an unprivileged port such as 8080; it holds no
capabilities), serves Caddy's internal-CA HTTPS and forwards to the configured loopback `control_listen` (default
`127.0.0.1:8080`), refuses a non-loopback or port-0 `control_listen`, has no healthcheck and also relies on
`restart: unless-stopped` (ADR-0213). The `dictation` service publishes `127.0.0.1:8091` loopback-only on its own
`dictation` bridge network, binds `0.0.0.0:8091` inside only, runs hardened with all capabilities dropped and
`no-new-privileges` at 2 CPUs and no healthcheck, and mounts `config.toml` and `/var/lib/holosmith/data/dictation`
read-only with `create_host_path: false`; it is never on `egress` or a session network.

**The repository root is fixed layout.** `/var/lib/holosmith` holds `config.toml`, `data/` (including the host-owned machine build cache under `data/cache/buildkit` and the operator-provided dictation model under `data/dictation/model.bin`) and `projects/`; update state lives under `data/update/`. Every deployment command runs from the deployment checkout's project root; Compose passes `${PWD}` as
`HOLOSMITH_DEPLOYMENT_ROOT` and `${HOME}` to the broker and mounts the checkout read-only at `/deployment` for
validation. Compose mounts the same absolute `/var/lib/holosmith` path into `controller`, `broker`, `cli` and
`tls-proxy` because the broker passes session paths to the host Docker daemon and `tls-proxy` writes `<data_root>/tls`,
while the four session proxies mount only `config.toml` read-only (plus `data/secrets` for `key-proxy` and
`mcp-proxy`); `tls-proxy` also mounts `config.toml` read-only, `dictation` mounts `config.toml` and
`data/dictation` read-only, and `workspace` mounts the checkout and the Docker socket. `broker` and `cli` also mount
the host `/dev` tree read-only so device-presence checks and `doctor` see host devices instead of Docker's minimal
container `/dev` (ADR-0218).
`.env` carries `HOLOSMITH_UID` and `HOLOSMITH_GID` for every stack and the optional `HOLOSMITH_VIDEO_GID` and
`HOLOSMITH_RENDER_GID` used only by the GPU overlays. The operator runs the CLI through the profile-gated `cli`
service (`docker compose --profile cli run --rm cli holosmith ...`); stack state, logs and teardown are Compose
commands (`ps`, `logs`, `down`). There is no hub, multi-machine forwarding, host registry, `role` key, deploy script,
release tree or signed release manifest (ADR-0201, ADR-0212).

**Sessions are a state machine.** A create answers `202` and the provisioner walks `starting → idle` (or `error`),
creating the network, worktree, container and agent. Resume, delete, idle-stop, drain, disk cap and expiry all apply
transitions through one table. Crash recovery reconciles rows and containers on boot. The session screen is the
agent's **terminal** — you type into it, and its bytes are the agent's output — beside the changes view (the diff of
`agent/<id>` against the base) and the merge into one of `merge.targets` — `main` and `master` by default.

**A session's record is two durable things, and neither is the other's.** The agent's output is the terminal's byte
stream, recorded per session (`terminal_chunks`) and replayed into a pane; the event log is the machine's news — a
`session.status` per transition and an `error` per policy — written by one writer that batches into SQLite (`WAL`,
`synchronous=FULL`) and broadcasts after commit, and read by clients as a replayable SSE stream (ADR-0140, ADR-0147).

**The database is created from one schema.** `crates/holosmith-controller/schema.sql` holds the current tables only:
`schema_version`, `sessions`, `events` and `terminal_chunks`. `SCHEMA_VERSION = 12` is reported by `version` and
recorded on creation. Opening a missing or empty database creates the schema and records the version in one
transaction; opening a database recording another version refuses before writes with the sentence naming the database
path, the recorded version, the schema this build uses and the data directory to delete and recreate. Holosmith never
automatically deletes a mismatched database. There is no migration framework and there are no migration files
(ADR-0202).

**Work happens on the host.** Each session has a git worktree and an `agent/<id>` branch. The controller reads
changes, computes diffs, merges into a target branch, and optionally pushes; the container only edits files. The
`.git` mount is hardened read-only for hooks and config. Merges and pushes run on the host as the operator, with the
operator's git credentials, so a project must be one you can push from.

**Isolation is topology.** A session gets an `--internal` network (`agents_<id>`). The fixed `dictation` service is
outside that topology like `tls-proxy`: the controller is its only caller over loopback, sessions never reach it, its
model directory is mounted read-only, and its own bridge network with loopback-only `127.0.0.1:8091` publish keeps it
off `egress` and every `agents_<id>` network. Audio and transcript text are not logged or persisted. The only routes out are the fixed
four session proxy services attached by the broker: the key proxy (provider calls, with a per-session dummy key — always attached,
because a model call works either way), the pinned-source proxy (the fixed pinned hosts an inner Docker daemon may
reach — always attached), the MCP proxy (a tool's stored key, for the hosts `key::TOOLS` names — attached while
`[linear] mcp` configures the session, so a network-off session reads and writes Linear and reaches nothing else),
and, when Internet access is enabled, the egress proxy (CONNECT/443, allow-list). The checkbox is the egress proxy's
alone (ADR-0046, ADR-0157, ADR-0199). The key and MCP proxies mount the secrets directory read-only as its owner;
provider and tool keys never enter a session's environment or mount. `tls-proxy` is outside this topology: it is not
attached to session networks and only serves HTTPS on the tailnet in front of the controller's loopback listener
(ADR-0213).

**Dictation is local to the machine.** A live **session screen** carries the **terminal bar** at the bottom with the
**live draft** above it; holding the microphone streams audio over the same-origin, Origin-checked WebSocket
`GET /api/dictation/stream`, and the browser asks `GET /api/dictation` for status on entering the live screen and after
a hold or error, with no background polling. One hold exists machine-wide; a second stream is refused busy. The
controller owns PCM framing, energy VAD, partial scheduling, one in-flight inference and final assembly, while the
fixed `dictation` service runs one local worker and keeps its model loaded. The server sanitizer is authoritative (NFC,
whitespace collapse, control/format removal, shell punctuation preserved) and the final text is inserted once through
the existing terminal WebSocket as keyboard bytes with no Enter — the controller never writes a pty or terminal.
Named transient notices cover microphone denial, busy, empty speech, service failure, maximum hold and a gone
terminal. Audio and transcript text are not logged, persisted, put in the database, events or session record; browser
capture, pointer and layout behaviour are browser facts and not measured by the gate (ADR-0214).

**A Sysbox session has its own inner Docker daemon, and still no host socket or `ssh`.** A project whose file requests
`runtime = "sysbox"` runs in a Sysbox system container on a host whose daemon offers `sysbox-runc`; its recipe installs
Docker Engine (this repository's `docker/Dockerfile` does) and the session's `session-init` starts an inner `dockerd`
local to the container's `/var/run/docker.sock`, with its storage under `<data>/sessions/<id>/docker`. The outer
container keeps `--cap-drop ALL`, `no-new-privileges`, the three limits and no host Docker socket or SSH material; the
agent still runs as the host worktree uid through the `docker` shim. The inner daemon reaches pinned package and
toolchain sources only through the fixed `pinned-proxy` Compose service. The one shared-cache exception beside `.git`
is the host-owned **machine build cache**: host image builds import and export `base/` and `projects/<project>/`
scopes under `<data>/cache/buildkit`, and a Sysbox session mounts `base/` and its own project scope content read-only at
`/var/cache/holosmith/buildkit/base` and `/var/cache/holosmith/buildkit/project`, with a per-session writable
`index.json.lock` overlaid so BuildKit's importer can lock without writing the shared cache. `session-init` exports
`HOLOSMITH_BUILD_CACHE=/var/cache/holosmith/buildkit` and the CLI reads it at that session boundary; broker and host
builds never take session mode from the environment, and `machine_build_cache_gb` (`machine_build_cache_gb = 10` by
default, `0` off) bounds the cache. When `docker info` answers there, the session
runs the full `scripts/verify.sh` — daemon, network and image cases included; a plain `runc` session has no daemon and
only the daemon-free half. The `workspace` Compose service, `docker compose --profile workspace run --rm workspace
scripts/verify.sh`, is the checkout/CI spelling with the pinned toolchain ([config](config.md), [gate](gate.md),
ADR-0195, ADR-0199, ADR-0200).

**A session's image is where its toolchain comes from.** A session's network is an `--internal` one whose only routes
are the proxies above, so a compiler, a linker or a package manager is either in the image or nowhere: an image build
is the step with internet, and what a session can build with is what that build installed and cached. An allow-list
entry or the Internet-access toggle changes which hosts a session reaches, never what it compiles with
([egress](egress.md)). The image a session's container runs is **its project's**: `hs-<project>:<digest>` when the
project carries a recipe at the path its own `holosmith.toml` names (`docker/Dockerfile` by default), and `base_image`
when it does not — the generic `holosmith-base:<version>` by default, which carries pi, the delegation extension
(`pi-subagents`), git, node, certificates, `fd-find` and `ripgrep` and no compiler. The base image and project images remain lazily built by
the broker: the base first, the project's tag after, one build at a time per machine, with the whole log under
`<data>/images` and the failure's tail on the row; `holosmith image build` prewarms them from the cli service
([project-file](project-file.md), ADR-0123, ADR-0124, ADR-0189).

**The Compose lifecycle is the machine's lifecycle.** An update builds the deployment checkout's local `master` and
replaces the stack with `docker compose up -d --build`; this can be run by hand or pressed in the app's **Update**
sheet, where the broker launches the ephemeral `holosmith-updater` container. The updater archives `refs/heads/master`
into scratch (ignoring uncommitted changes), rebuilds its own image then the core stack, requires a fresh controller
container id and healthy controller/broker healthchecks, records the deployed commit under
`<data_root>/update/deployment.json`, and rebuilds the recorded previous commit when the new stack fails to come up.
Running sessions are dropped and no drain is performed. Data stays under `/var/lib/holosmith` until the operator
deletes it; a schema mismatch is refused and requires the operator to delete and recreate the data directory
explicitly. There is no release tree, `current` symlink, promotion, signed manifest, synthetic rollback image tag or
remote deploy path (ADR-0212). When the last update failed or rolled back, `POST /api/update/repair` creates an Update
repair session in the `holosmith` project at the report's commit with the report and log snapshotted under its agent
directory, and the Update sheet opens that session and types the repair message (ADR-0216).

**A project is a repository directly inside `projects_root`** with a real `.git` directory; submodules and
`extensions.worktreeConfig` are refused with `422 git_not_directory`, because those are the shapes that cannot be
mounted safely. Worktrees are made under `<projects_root>/.worktrees/<id>`. The new-session form asks for the
project's directory name, the model and thinking level, and whether the session gets Internet access. Holosmith
publishes no route to a port a session's own process listens on: the control listener is the whole of its surface
(ADR-0151), and an agent's dev server is reachable only the way it would be without Holosmith. The web app has two
screens — the sessions list at `/` and one session's terminal at `/sessions/<id>` — with no `/update` route, no update
screen and no machines view; **Update** is a sheet from the app bar menu.
