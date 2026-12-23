# Holosmith

Holosmith runs coding agents in isolated Docker containers on one machine. One Docker Compose stack serves a browser app for laptop and phone. Each agent gets its own git worktree, network and terminal. You review the diff and land it. Provider keys never enter a container.

## Dependencies

Required on the host:

- Linux with Docker Engine.
- Docker Compose plugin (`docker compose`).
- `~/.gitconfig` must exist because Compose mounts it read-only.

Optional:

- Sysbox CE (`sysbox-runc`, `sysbox-fs`, `sysbox-mgr`, registered as the `sysbox-runc` Docker runtime) for projects whose `holosmith.toml` sets `runtime = "sysbox"`. This repository does. Add `sysbox = "sysbox-runc"` under `[runtimes]` in `/var/lib/holosmith/config.toml`. Plain `runc` sessions need nothing extra. Holosmith never installs Sysbox.

See [requirements](docs/requirements.md) for what each dependency is for.

## Quick start

Run every deployment command from a clone's project root. That clone is the **deployment checkout**: an update builds its local `master` and ignores uncommitted changes. The stack lives at fixed root `/var/lib/holosmith`. Compose mounts that same absolute path into `controller`, `broker`, `cli` and `tls-proxy`. The four session proxies mount only read-only `config.toml`, plus `data/secrets` for `key-proxy` and `mcp-proxy`; `tls-proxy` also mounts `config.toml` read-only and writes `<data_root>/tls`. The `workspace` service mounts the checkout and the Docker socket; the broker mounts the checkout read-only to validate it for the updater.

Clone and set `.env`:

```bash
git clone https://github.com/AdamOlsson/holosmith
cd holosmith

# broker, cli and workspace run as HOLOSMITH_UID:HOLOSMITH_GID and open the mounted Docker socket.
# HOLOSMITH_GID must be the socket's group.
stat -c %G /var/run/docker.sock
HOLOSMITH_UID="$(id -u)"
HOLOSMITH_GID="$(stat -c %g /var/run/docker.sock)"

cp .env.example .env
# edit .env and set HOLOSMITH_UID and HOLOSMITH_GID to those values
```

Create the fixed layout:

```bash
sudo install -d -o "$HOLOSMITH_UID" -g "$HOLOSMITH_GID" -m 0755 \
  /var/lib/holosmith /var/lib/holosmith/projects
sudo install -d -o "$HOLOSMITH_UID" -g "$HOLOSMITH_GID" -m 0700 \
  /var/lib/holosmith/data /var/lib/holosmith/data/secrets
sudo install -o "$HOLOSMITH_UID" -g "$HOLOSMITH_GID" -m 0644 /dev/null /var/lib/holosmith/config.toml
```

Ensure the read-only gitconfig bind source exists:

```bash
git config --global --get user.name >/dev/null || git config --global user.name "Your Name"
git config --global --get user.email >/dev/null || git config --global user.email "you@example.com"
```

Build the updater and CLI images, and store the provider key before starting the stack:

```bash
docker compose --profile updater build updater
docker compose --profile cli build cli
docker compose --profile cli run --rm cli holosmith key set opencode-go
```

`key set` reads from stdin and hides it on a terminal. To pipe a key:

```bash
printf '%s' '<key>' | docker compose --profile cli run --rm -T cli holosmith key set opencode-go
```

It writes `/var/lib/holosmith/data/secrets/keys.toml` mode 0600 as `HOLOSMITH_UID:HOLOSMITH_GID`. `key-proxy` and `mcp-proxy` mount `/var/lib/holosmith/data/secrets` read-only as that owner. The directory must exist before `docker compose up`. If you store the key after starting the stack, restart the proxies:

```bash
docker compose restart key-proxy mcp-proxy
```

Build and start the stack, then check health:

```bash
docker compose up -d --build
curl -fsS http://127.0.0.1:8080/api/health
```

Clone a project:

```bash
docker compose --profile cli run --rm cli holosmith project add https://github.com/you/project
```

The command clones into `/var/lib/holosmith/projects` and prints the name the new-session form takes. Open http://localhost:8080, type that name in **New session**, choose the model and press **Start session**.

To serve the app over HTTPS on a tailnet, set `control_origin` and `allowed_hosts` to the node's tailnet name, restart `controller` and `tls-proxy`, and install `/var/lib/holosmith/data/tls/root.crt` as a CA on the phone or laptop. See [remote access over a tailnet](docs/remote-access.md).

If Docker refuses the socket with permission denied:

```bash
sudo usermod -aG docker "$USER"
# log out and back in
```

`HOLOSMITH_GID` is the Docker socket's group, not necessarily your primary group. Check with `stat -c %G /var/run/docker.sock` and `stat -c %g`. If you created the layout earlier or changed `HOLOSMITH_GID`, re-run the three `install` lines or run:

```bash
sudo chown -R "$HOLOSMITH_UID:$HOLOSMITH_GID" /var/lib/holosmith
```

## Secrets, layout and schema

Fixed layout `/var/lib/holosmith`:

- `/var/lib/holosmith/config.toml`: machine settings, 0644, owned by `HOLOSMITH_UID:HOLOSMITH_GID`.
- `/var/lib/holosmith/data`: database, session directories, archives, run sockets, the update report/state/log under `update/`, and the host-owned machine build cache under `cache/buildkit` (mounted read-only into Sysbox sessions, bounded by `machine_build_cache_gb = 10` by default, `0` off).
- `/var/lib/holosmith/data/secrets`: 0700, owned by `HOLOSMITH_UID:HOLOSMITH_GID`, holds `keys.toml` mode 0600 from `holosmith key set`.
- `/var/lib/holosmith/data/tls`: 0700, `tls-proxy`'s Caddy state (private internal-CA key under `caddy/pki/authorities/local/`, 0600 files) and the exposed public **TLS root** `root.crt` symlink into it; install `root.crt` on devices that use the TLS proxy.
- `/var/lib/holosmith/projects`: cloned repositories, with session worktrees under `.worktrees/`.

`key-proxy` and `mcp-proxy` mount the secrets directory read-only as its owner. Never mount a missing file path.

The database comes from one embedded schema (`SCHEMA_VERSION = 11`). A database recording another version refuses before any write with:

```text
the database at /var/lib/holosmith/data/app.db records schema <recorded>, and this build uses schema 11: this build does not migrate old databases — delete and recreate the data directory /var/lib/holosmith/data
```

Holosmith never deletes data automatically. Delete and recreate `/var/lib/holosmith/data` explicitly. That also removes `data/secrets`. Recreate `data/secrets` mode 0700 and run `key set` again.

## Everyday commands

Stack:

```bash
docker compose ps                                  # service state
docker compose logs -f controller broker           # follow logs
docker compose up -d --build                       # rebuild service images and replace the stack
docker compose --profile updater build updater     # rebuild the updater image after a manual update
docker compose down                                # stop and remove the stack; /var/lib/holosmith persists
```

Update either by pressing **Update** in the app bar menu (the ephemeral updater container archives local `master`, rebuilds the stack, polls health, and rolls back to the recorded previous commit on failure) or by hand: check out the new tree on `master` and run `docker compose up -d --build`. Running sessions drop with no drain wait. Data at `/var/lib/holosmith` and the update report under `/var/lib/holosmith/data/update/` persist until you delete them.

Operator commands run through the profile-gated `cli` service, which mounts config, state, projects, git credentials and Docker socket:

```bash
docker compose --profile cli run --rm cli holosmith version
docker compose --profile cli run --rm cli holosmith doctor --quick      # default environment checks
docker compose --profile cli run --rm cli holosmith doctor --full       # adds network self-test, proxies, image, health, keys
docker compose --profile cli run --rm cli holosmith key list
docker compose --profile cli run --rm cli holosmith project list
docker compose --profile cli run --rm cli holosmith project add <url>
docker compose --profile cli run --rm cli holosmith drain
docker compose --profile cli run --rm cli holosmith image build --base
docker compose --profile cli run --rm cli holosmith image build <project>
docker compose --profile cli run --rm cli holosmith image run <project> -- <cmd>
```

`doctor` exits 1 only when a finding fails. There are no `serve`, `status`, `logs`, `uninstall` or `hub` CLI verbs. Compose handles stack lifecycle, logs and teardown. The API handles sessions.

## Building and testing

The root `Dockerfile` builds the Compose service images from the targets in `compose.yaml`: `controller`, `broker`, `proxy`, `tls`, `cli`, `workspace`, `updater`. Builder images and inputs are pinned in `compose.yaml`'s `x-build-args`. No host Rust, Node or musl toolchain is needed. The images build the web app and binaries directly. `scripts/build.sh` is only a test helper inside the workspace image.

Full gate, run in the workspace Compose service:

```bash
cp .env.example .env
# set HOLOSMITH_UID and HOLOSMITH_GID, or export both

docker compose --profile workspace build workspace
docker compose --profile workspace run --rm workspace scripts/verify.sh
```

A worker runs `scripts/gate-quick.sh` in the same service:

```bash
scripts/gate-quick.sh <binary>...
scripts/gate-quick.sh --lib-only
scripts/gate-quick.sh --list
```

The workspace image carries the pinned Rust, Node and musl toolchain and operator tools. It is the checkout/CI image, not an offline session image. Inside a Sysbox session whose inner daemon answers `docker info`, `scripts/verify.sh` runs the full gate there. A plain `runc` session has no daemon and runs only the daemon-free half.

There is no release artifact, signed release manifest, release tree or promotion path. The deployed stack is the Compose services built from the deployment checkout's local `master`. [AGENTS.md](AGENTS.md) has the repository rules.

## Next steps

- [The agent cannot reach the Internet](docs/egress.md): off by default, and what pinned builds and the four session proxies reach.
- [Use it from your phone](docs/remote-access.md): HTTPS on the tailnet through `tls-proxy`, and the **TLS root** to install.
- [Rotate a tool key](docs/keys.md): store a new one and prove the host accepts it.
- [Something broke](docs/troubleshooting.md): start with `doctor` through the cli service.
- [Configuration](docs/config.md), [architecture](docs/architecture.md), [glossary](GLOSSARY.md), [decisions](docs/adr/).
