# Docker Compose builds role binaries and owns the single-machine stack

**Amended by ADR-0212:** the updater, web update flow and rollback return in the local-master form; the signed
release manifest, release tree, deploy script and remote deploy remain removed.

The host deployed binaries that a script built and copied into thin role images, kept a release tree with a `current`
symlink, supported upgrade, rollback, remote deploys and a signed browser updater, and divided machines into hub, server
and both roles. None of that is preserved: there are no existing installations to migrate, the deploy script is removed,
and one machine runs one Compose stack.

## Decisions

- `compose.yaml` describes one single-machine stack: `controller`, `broker`, the four proxy services, and the
  profile-gated `cli` and `workspace` services. A hub, multi-machine forwarding, host registry and the `role` config
  key are removed. The container names and service names are fixed by the deployment rather than composed from config
  prefixes.
- The repository root is `/var/lib/holosmith`, with `config.toml`, `data/` and `projects/` under it. Compose mounts
  the same absolute host paths into the containers because the broker passes session paths to the host Docker daemon.
  `.env` carries only the operator's `HOLOSMITH_UID` and `HOLOSMITH_GID`. Config keys that existed only for the
  removed deploy, release, hub or prefix machinery are removed; operational keys stay.
- A single multi-stage root `Dockerfile` builds each service image in its own target: `controller`, `broker`,
  `proxy`, `cli` and `workspace`. Final images contain only the binary and runtime tools they actually need. The
  broker image carries the main `holosmith` helper/product binary and Docker CLI; the proxy image carries the proxy
  binary; the cli image carries the main CLI and its operator tools; the workspace image carries the pinned Rust, Node
  and musl toolchain for tests. Local service images use fixed `:local` tags. Host-computed binary-hash role labels and
  version-tag coupling for proxy/role images are removed; `VERSION` remains the repository semver and is compiled into
  the binaries. Session base and project images remain lazily built by the broker, not Compose services.
- The pinned builder images and build inputs live in one tracked top-level `x-build-args` anchor in `compose.yaml`;
  Dockerfiles declare `ARG` names and do not repeat the values. The Rust builder receives the runtime pins as build
  arguments so the binary still embeds the values its project recipes pass to Docker builds.
- Compose owns the lifecycle: `docker compose up -d --build` builds the service images and starts the stack. Updating is
  replacing the stack from the checkout; running sessions are dropped, no drain is performed, and the old deploy script,
  release tree, upgrade/rollback/ssh/dry-run machine, saved-config restoration, signed release manifest, updater,
  browser update screen and host binary releases are deleted.
- The four proxies are long-lived Compose services on the non-internal `egress` network. They read the mounted config
  themselves; key/mcp proxies mount the secrets directory read-only as its owner. The broker no longer starts or
  replaces proxies: it only creates each session's internal network and attaches the existing proxy containers under
  their aliases.
- `cli` is a profile-gated Compose service built from a dedicated target with git, openssl and Docker CLI/Compose. It
  mounts config read-only, state/projects read-write, git credentials read-only and the Docker socket, and runs on the
  host network. Operator commands use `docker compose --profile cli run --rm cli ...`; stack logs/status/teardown are
  Compose commands rather than CLI verbs. `doctor` checks the deployed container environment. `README.md` documents
  this usage.
- `workspace` is a profile-gated test/developer service built from the same toolchain target, mounted at the same
  absolute repository path, on the host network with the Docker socket. It runs tests and the full gate on a clean
  checkout without a host Rust or Node installation; inside a Sysbox session the same image may use the inner daemon.
  `scripts/build.sh` survives only as a test helper inside the workspace image; deployment and Compose image builds
  never call it.
- Controller and broker expose `--healthcheck` modes used by Compose healthchecks: the controller probes
  `/api/health` through its loaded config, the broker connects to its configured Unix socket. Proxies rely on
  `restart: unless-stopped`. No curl dependency and no extra auto-heal container are added.
- Tests and gate cases of removed features are deleted, core behavior coverage stays, and a real Compose build/start
  smoke case replaces the old deploy/smoke coverage so the Dockerfile path is exercised.

## Consequences

The only deployment path is Docker Compose from a checkout; a machine needs Docker Engine and Compose, while Sysbox
remains an operator-installed prerequisite for sessions that request a nested Docker daemon. Local host toolchains are
no longer required for deployment or tests. Updates lose live sessions by design, and no compatibility path preserves an
old installation or old database.
