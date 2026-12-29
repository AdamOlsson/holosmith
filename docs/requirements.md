# Requirements

What a machine needs before it runs sessions, and what the Compose stack writes. Read this if you are preparing a
machine, or wondering why one dependency is there. [Back to README](../README.md).

Holosmith's host lifecycle is a Docker Compose deployment of `controller`, `broker`, the four session proxy services,
`tls-proxy` and the fixed `dictation` service under an operator-installed Sysbox runtime when a project requests it.
There is no Holosmith systemd unit.

| Dependency | Why |
| --- | --- |
| Linux with Docker Engine and the Docker Compose plugin (`docker compose`) | every session is a container on its own `--internal` network, with four fixed session proxy Compose services beside it: `egress-proxy`, `key-proxy`, `mcp-proxy` and `pinned-proxy` on the fixed `egress` network. The root `Dockerfile` has ten targets: the eight service images built by default (`controller`, `broker`, `proxy`, `tls`, `cli`, `workspace`, `updater`, `dictation`) and the AMD GPU overlay targets (`dictation-vulkan`, `dictation-rocm`). `controller` runs on the host network and binds `127.0.0.1:8080` (or `control_listen`) with no Docker socket, `broker` is the only service that holds `/var/run/docker.sock`, the fixed **TLS proxy** (`tls-proxy`) serves HTTPS on the tailnet address when one exists, and `dictation` publishes `127.0.0.1:8091` loopback-only on its own bridge network |
| Whisper-compatible model file at `/var/lib/holosmith/data/dictation/model.bin`, optional | `[dictation] enabled = true` needs the operator-provided model (directory `0700`, file `0600`, owned by the data root owner); it is not distributed or downloaded by Holosmith or the service. With the default `enabled = false` the dictation service stays up unavailable and needs no model; `doctor --quick` reports a missing or unreadable model as `info` and `--full` as `fail` only when dictation is enabled |
| AMD GPU with Vulkan or ROCm, optional | `dictation` runs CPU-only by default; `[dictation] gpu = "vulkan"` or `"rocm"` selects the tracked `compose.vulkan.yaml` or `compose.rocm.yaml` overlay, which builds the matching `dictation-vulkan`/`dictation-rocm` target (the ROCm target from the pinned ROCm base image in `compose.yaml`'s `x-build-args`, whose whisper.cpp build requires HIP >= 6.1), passes `/dev/dri` (and `/dev/kfd` for ROCm) and requires `HOLOSMITH_VIDEO_GID`/`HOLOSMITH_RENDER_GID`. NVIDIA is not supported and a requested GPU backend never falls back to CPU |
| Sysbox CE installed by the operator (`sysbox-runc`, `sysbox-fs`, `sysbox-mgr`) and registered as Docker runtime `sysbox-runc` | sessions whose project requests `runtime = "sysbox"` run in Sysbox containers with an inner Docker daemon local to the container (no host socket or `ssh`); plain `runc` sessions run in ordinary containers. Holosmith never installs or escalates Sysbox, and `doctor --quick` reports a configured mapping that is missing or unavailable as information while `--full` reports it as a failure |
| git 2.38 or newer | a session is a worktree plus an `agent/<id>` branch; merges use `git merge-tree --write-tree`. The `controller`, `cli` and `workspace` images carry git; a host checkout uses its own git for cloning and credentials |
| a provider key | `opencode-go` (the default), `anthropic`, `openai` and nine more — a name it does not know is refused with the full list |
| free space | `min_free_gb` (default **20** GB) on the data root: checked before a boot and before a create |
| openssl | the key and MCP proxies read a provider's or tool's certificate through it, because the artifact is static and has no TLS stack; the proxy, `cli` and `workspace` images carry it |

A project requesting `runtime = "sysbox"` needs the logical mapping `sysbox = "sysbox-runc"` under `[runtimes]` in
`/var/lib/holosmith/config.toml`; the built-in default writes only the `runc` row, so add `sysbox = "sysbox-runc"`
after Sysbox is installed (this repository's own `holosmith.toml` requests `sysbox`). A plain `runc` session needs no
such mapping. The project's recipe must install Docker Engine for the inner daemon (this repository's
`docker/Dockerfile` does), keep no `ENTRYPOINT`, and leave the base's final `USER node` because the launch passes
`--user`.

Optional, for reaching the machine from other devices:

| Dependency | Why |
| --- | --- |
| Tailscale or Headscale | the tailnet path: `tls-proxy` (the **TLS proxy**) binds `tailscale0`'s IPv4 address on the non-zero port its `https://` `control_origin` names (use an unprivileged port such as 8080; it holds no capabilities) with Caddy's internal CA and forwards to the controller's configured loopback `control_listen`; Headscale works because the certificate is not issued by the tailnet. Local loopback use needs neither, and exposing the machine to the open Internet or a LAN is unsupported (ADR-0213) |

Nothing else is required: no host Rust, Node, musl toolchain, Python or database server, and no reverse proxy for the
local path. The `workspace` Compose service carries the pinned Rust, Node and musl toolchain plus the operator tools
for tests and the full gate.

## The Compose stack

The repository root carries `compose.yaml`, the tracked `compose.vulkan.yaml` and `compose.rocm.yaml` overlays, and the
multi-stage `Dockerfile` whose targets are `controller`, `broker`, `proxy`, `tls`, `cli`, `workspace`, `updater`,
`dictation`, `dictation-vulkan` and `dictation-rocm`. Compose builds and starts the stack:

- `controller` runs the control listener, state, HTTP API and embedded app. It mounts `/var/lib/holosmith`, the
  read-only config file and the host git credentials, has no Docker socket, and has a healthcheck that probes
  `/api/health` through its loaded config.
- `broker` owns the Docker socket, runs as `HOLOSMITH_UID:HOLOSMITH_GID`, has a healthcheck that connects to its Unix
  socket (`<data_root>/run/broker.sock`) and expects a broker Ping/Pong answer, and mounts `/var/lib/holosmith`, the
  read-only config file, the read-only deployment checkout at `/deployment`, `/var/run/docker.sock` and the host `/dev`
  tree read-only. Compose passes `${PWD}` as `HOLOSMITH_DEPLOYMENT_ROOT` and `${HOME}` to it, and every deployment
  command runs from the checkout's project root; a missing `compose.yaml` or `.git` refuses the broker at startup.
  Its image carries the main `holosmith` helper binary, `holosmith-broker` and the Docker CLI, and no git. It stages
  the helper at `<data_root>/bin/holosmith` before serving, so the host Docker daemon can mount it into a session and
  the controller names the same path. The broker launches the ephemeral `holosmith-updater` container for an update;
  that fixed, broker-composed request is the one container allowed to mount the host Docker socket.
- `egress-proxy`, `key-proxy`, `mcp-proxy` and `pinned-proxy` are long-lived session-proxy Compose services on the
  fixed `egress` network with fixed container names. They mount only `config.toml` read-only and read it themselves;
  `key-proxy` and `mcp-proxy` also mount `/var/lib/holosmith/data/secrets` read-only as the owner. The broker attaches
  existing proxies to a session network and never starts or replaces them.
- `tls-proxy` is the fixed host-network **TLS proxy** service (`holosmith-tls:local`, built from the `tls` target). It
  is not a session proxy and is not attached to `egress` or a session network. Its `holosmith proxy tls` mode derives
  the site host and port from an `https://` `control_origin` with a valid non-zero port, discovers the `tailscale0`
  IPv4 address, binds that address on the origin's port, renders Caddy's internal-CA Caddyfile under
  `<data_root>/tls`, exposes `<data_root>/tls/root.crt`, and forwards to the configured loopback `control_listen`
  (default `127.0.0.1:8080`). It mounts `/var/lib/holosmith` read-write for a configurable `data_root` and
  `config.toml` read-only, drops all capabilities and adds none, enforces `no-new-privileges`, and has no healthcheck.
  It fails closed without the tailnet interface, an `https://` origin on a valid non-zero port, or a loopback
  fixed-port `control_listen`; an unprivileged port such as 8080 needs no capability (ADR-0213).
- `dictation` is the fixed always-on dictation service (`holosmith-dictation:local`, built from the `dictation`
  target) on its own `dictation` bridge network, publishing `127.0.0.1:8091:8091` loopback-only and never attached to
  `egress` or a session network. It runs as `HOLOSMITH_UID:HOLOSMITH_GID`, drops all capabilities, enforces
  `no-new-privileges`, is fixed at 2 CPUs with no memory cap, and mounts `config.toml` and
  `/var/lib/holosmith/data/dictation` read-only with `create_host_path: false`. The GPU overlays switch its build
  target and add the AMD devices and optional `.env` group ids. It has no healthcheck and relies on `restart:
  unless-stopped`; `doctor` reports a missing/unreadable model (`info` under `--quick`, `fail` under `--full` when
  enabled) and `--full` reports a config/overlay/backend mismatch through the controller's status.
- `cli` is a profile-gated operator service: it mounts the full `/var/lib/holosmith`, config read-only, git
  credentials read-only, the Docker socket and the host `/dev` tree read-only, and runs on the host network.
- `workspace` is a profile-gated test/developer service from the same toolchain target, mounting the checkout at its
  absolute path and the Docker socket on the host network (not `/var/lib/holosmith`); it carries the pinned toolchain
  and runs tests or the full gate without a host installation.
- `updater` is a profile-gated service that exists to build the `holosmith-updater:local` image, not to start with the
  stack. The binary requires `--apply`; its image carries git, the Docker CLI, buildx and Compose. The broker runs it
  ephemerally with `--rm`, network host, the host Docker socket, the deployment checkout read-only at `/deploy`,
  `<data_root>/update` read-write for the report, state and log, and `/var/lib/holosmith/config.toml` read-only. It
  reads `[dictation] gpu` from that fixed config and adds `compose.vulkan.yaml` or `compose.rocm.yaml` to its
  `docker compose up` calls (including rollback) when a GPU backend is configured; malformed or unknown values fail
  closed before any Docker call.

`.env` carries the operator's numeric ids for every stack, plus two optional GPU-overlay group ids:

```bash
cp .env.example .env
# fill HOLOSMITH_UID=$(id -u) and HOLOSMITH_GID with the Docker socket's group id
# (stat -c %g /var/run/docker.sock); broker, cli and workspace open the mounted socket as that user.
# For compose.vulkan.yaml / compose.rocm.yaml also set HOLOSMITH_VIDEO_GID and HOLOSMITH_RENDER_GID
# (the numeric groups of /dev/dri/card0 or /dev/kfd and /dev/dri/renderD128).
```

The fixed layout is `/var/lib/holosmith`: `config.toml` (0644, owned by `HOLOSMITH_UID:HOLOSMITH_GID`), `data/` and
`data/secrets/` (0700), `data/dictation/` (0700, holding the operator-provided `model.bin` mode 0600 when dictation is
enabled), `projects/`, update state under `data/update/`, and the TLS state under `data/tls/` (0700) with its exposed
public **TLS root** `root.crt` symlink. Compose mounts the root at the same absolute path into `controller`, `broker`,
`cli` and `tls-proxy` because the broker passes session paths to the host daemon; the four session proxies mount only
`config.toml` read-only (plus `data/secrets` for `key-proxy` and `mcp-proxy`), the `dictation` service mounts
`config.toml` and `data/dictation` read-only, `workspace` mounts the checkout and the Docker socket, and `broker` and
`cli` also mount the host `/dev` tree read-only. `config.toml`, `${HOME}/.gitconfig`, the secrets directory and the
dictation directory are bind mounts whose missing host path fails the mount (`create_host_path: false`); the dictation
directory must exist even while dictation is disabled. Create the directories and config file first, ensure
`~/.gitconfig` exists, build the updater and CLI images, and store the provider key with `docker compose --profile cli
run --rm cli holosmith key set <provider>` before (or around) `docker compose up -d --build`.

The stack starts with:

```bash
docker compose --profile updater build updater
docker compose up -d --build
docker compose ps
curl -fsS http://127.0.0.1:8080/api/health
```

`docker compose ps` shows the services, `docker compose logs -f [service...]` follows logs, and `docker compose down`
removes the stack. Data stays under `/var/lib/holosmith` unless the operator deletes it. An update is either a manual
`docker compose up -d --build` from the deployment checkout's updated `master`, or a press in the app's **Update**
sheet: the ephemeral `holosmith-updater` archives local `master` (ignoring uncommitted changes), rebuilds its image
then the stack, waits for a fresh healthy controller and broker, records the deployed commit under
`data/update/deployment.json`, and rebuilds the recorded previous commit when the new stack fails. Running sessions
are dropped and no drain is performed. When an update fails or rolls back, `POST /api/update/repair` creates one
session in `holosmith` at the report's commit with the report and log snapshotted under its agent directory (ADR-0216).

The database is created from one embedded schema (`crates/holosmith-controller/schema.sql`, `SCHEMA_VERSION = 11`). A
missing or empty database creates the schema and records the version in one transaction; a database recording any
other version refuses before writes with the sentence naming the database path, the recorded version, the schema this
build uses and the data directory to delete and recreate. Holosmith never automatically deletes mismatched data; the
operator deletes and recreates `/var/lib/holosmith/data` explicitly and then recreates `data/secrets` and
`data/dictation` (both mode 0700), stores the keys again, and reinstalls the dictation model if dictation is enabled.

## The provider key

`docker compose --profile cli run --rm cli holosmith key set <provider>` reads the key from stdin only, never argv, and
writes it to `/var/lib/holosmith/data/secrets/keys.toml` with mode 0600. On a terminal it asks for the key and hides it
as you type, so Enter finishes it; for a pipe or a script use:

```bash
printf '%s' '<key>' | docker compose --profile cli run --rm -T cli holosmith key set <provider>
```

Run it as the account named by `HOLOSMITH_UID:HOLOSMITH_GID`: the file's owner must be the data root's owner, because
the services run as that uid:gid and the key and MCP proxies mount the secrets directory read-only as its owner. No
restart is needed after storing or rotating a key — the proxies read the store per request, and the container only ever
holds a per-session dummy.

A tool's credential lives in the same file: `holosmith key set <tool-id>` stores one — `linear` is the tool this build
knows — and `holosmith key revoke <tool-id>` forgets it. The MCP proxy (`mcp-proxy`, attached to a session's network
under the alias `mcp-proxy` when `[linear] mcp` configures it) spends it, so a session with Internet access off still
reads and writes Linear through that one proxy and reaches no general Internet; a Sysbox inner daemon reaches only its
fixed pinned sources through `pinned-proxy` (ADR-0098, ADR-0099, ADR-0157, ADR-0199). [Rotating a tool key](keys.md)
is the runbook for that credential, including the `tool-key` and `linear` lines that say whether the host accepts the
stored one and whether there is one at all.

## Building and testing

The root `Dockerfile` builds the eight default Compose service images (`controller`, `broker`, `proxy`, `tls`, `cli`,
`workspace`, `updater`, `dictation`) and the two GPU overlay targets (`dictation-vulkan`, `dictation-rocm`) directly from
the checkout with the pinned builder images and versions in `compose.yaml`'s `x-build-args`, the one tracked pin source;
no host Rust or Node installation is needed for the stack. The images build the web app and the Rust workspace inside the build, label nothing for role
images, and do not call `scripts/build.sh`.

Tests and the full gate run in the `workspace` service. As for every Compose service, `.env` must carry `HOLOSMITH_UID`
and `HOLOSMITH_GID` (or both must be exported) because the service runs as that user:

```bash
docker compose --profile workspace build workspace
docker compose --profile workspace run --rm workspace scripts/verify.sh
```

The workspace image carries the pinned Rust, Node and musl toolchain and the operator tools, on the host network with
the Docker socket. A worker uses `scripts/gate-quick.sh <binary>...` (or `--lib-only` / `--list`) inside the same
service. The workspace image is the pinned checkout/CI image, not an offline session image; a session's project
image (`docker/Dockerfile`) is the offline one that vendors the crate set and npm cache. Inside a Sysbox session whose
inner daemon answers `docker info`, `scripts/verify.sh` runs the full gate in that session; a plain `runc` session has
no daemon and runs only the daemon-free half. `scripts/build.sh` survives only as a test helper for the workspace image
and the artifact tests; it is never part of deployment.

The base session image (`holosmith-base:<version>`) and a project image (`hs-<project>:<digest>`) remain lazily built
by the broker: `holosmith image build --base` pre-warms the base, `holosmith image build <project>` builds a project's
image, and `holosmith image run <project> -- <cmd>` checks it in the session shape. Each runs in the cli service
(`docker compose --profile cli run --rm cli holosmith ...`). [AGENTS.md](../AGENTS.md) has the repository rules.

## The offline workflow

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
