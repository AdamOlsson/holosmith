# Holosmith

Holosmith runs coding agents in isolated Docker containers on one machine you own, through a single Docker Compose
stack, and you drive them from a browser — the same page on a laptop and on a phone. Each agent gets its own git
worktree, its own network and its own terminal; you review the diff and land it. Provider keys never enter a
container.

## Requirements

Linux with Docker Engine and the Docker Compose plugin (`docker compose`), and a provider key —
[what each one is for](docs/requirements.md).

A project whose own `holosmith.toml` requests `runtime = "sysbox"` (this repository's does) also needs
operator-installed Sysbox CE (`sysbox-runc`, `sysbox-fs`, `sysbox-mgr`, registered as the `sysbox-runc` Docker runtime)
and the mapping `sysbox = "sysbox-runc"` under `[runtimes]` in `/var/lib/holosmith/config.toml`; plain `runc` sessions
need nothing extra. Holosmith never installs Sysbox. No host Rust, Node or musl toolchain is needed: the stack's
images build the app and binaries, and the workspace Compose service carries the toolchain for tests and the gate.
There is no Holosmith systemd unit. The host needs git for cloning and its own git credentials; `~/.gitconfig` must
exist because Compose mounts it read-only.

## Quick start

Run these from a clone of this repository. The stack lives at the fixed root `/var/lib/holosmith`; Compose mounts that
same absolute path into `controller`, `broker` and `cli`, the four proxies mount only the read-only `config.toml`
(plus `data/secrets` for `key-proxy` and `mcp-proxy`), and the `workspace` service mounts the checkout and the Docker
socket.

```bash
git clone https://github.com/AdamOlsson/holosmith
cd holosmith

# the broker, cli and workspace containers run as HOLOSMITH_UID:HOLOSMITH_GID and
# open the mounted Docker socket, so HOLOSMITH_GID must be the socket's group
stat -c %G /var/run/docker.sock
HOLOSMITH_UID="$(id -u)"
HOLOSMITH_GID="$(stat -c %g /var/run/docker.sock)"

cp .env.example .env
# edit .env and set HOLOSMITH_UID and HOLOSMITH_GID to those two values

# fixed layout, owned by the operator account with that group
sudo install -d -o "$HOLOSMITH_UID" -g "$HOLOSMITH_GID" -m 0755 \
  /var/lib/holosmith /var/lib/holosmith/projects
sudo install -d -o "$HOLOSMITH_UID" -g "$HOLOSMITH_GID" -m 0700 \
  /var/lib/holosmith/data /var/lib/holosmith/data/secrets
sudo install -o "$HOLOSMITH_UID" -g "$HOLOSMITH_GID" -m 0644 /dev/null /var/lib/holosmith/config.toml

# ensure the read-only gitconfig bind source exists
git config --global --get user.name >/dev/null || git config --global user.name "Your Name"
git config --global --get user.email >/dev/null || git config --global user.email "you@example.com"

# build the cli image and store the provider key before starting the stack
docker compose --profile cli build cli
docker compose --profile cli run --rm cli holosmith key set opencode-go

# build and start the stack, then check its health
docker compose up -d --build
curl -fsS http://127.0.0.1:8080/api/health

# clone a project, then open http://localhost:8080 and start a session
docker compose --profile cli run --rm cli holosmith project add https://github.com/you/project
```

`key set` reads the key from stdin and hides it on a terminal; for a pipe use `printf '%s' '<key>' | docker compose
--profile cli run --rm -T cli holosmith key set opencode-go`. It writes `/var/lib/holosmith/data/secrets/keys.toml`
mode 0600 as `HOLOSMITH_UID:HOLOSMITH_GID`. The `key-proxy` and `mcp-proxy` services mount
`/var/lib/holosmith/data/secrets` read-only as that owner, so the directory must exist before `docker compose up`; if
you store the key after starting the stack, recreate or restart those services (`docker compose restart key-proxy
mcp-proxy`).

The last command clones the repository into `/var/lib/holosmith/projects` and prints the name the new-session form
takes. Open <http://localhost:8080>, type that name in **New session**, choose the model and press **Start session**.

If Docker refuses the socket with permission denied, your account is not in the `docker` group on the host. Add it and
log back in:

```bash
sudo usermod -aG docker "$USER"
```

`HOLOSMITH_GID` is the Docker socket's group, not necessarily your primary group: check its group with
`stat -c %G /var/run/docker.sock` (and its numeric id with `stat -c %g`) before setting it and creating
`/var/lib/holosmith`. If you created the layout earlier or changed `HOLOSMITH_GID`, re-run the three `install` lines
(or `sudo chown -R "$HOLOSMITH_UID:$HOLOSMITH_GID" /var/lib/holosmith`) so broker, cli and workspace can open the
mounted socket.

## Secrets, layout and schema

The fixed layout is `/var/lib/holosmith`:

- `/var/lib/holosmith/config.toml` — machine settings, 0644, owned by `HOLOSMITH_UID:HOLOSMITH_GID`;
- `/var/lib/holosmith/data` — database, session directories, archives and run sockets;
- `/var/lib/holosmith/data/secrets` — 0700, owned by `HOLOSMITH_UID:HOLOSMITH_GID`, holding `keys.toml` (0600) written
  by `holosmith key set`;
- `/var/lib/holosmith/projects` — cloned repositories, with session worktrees under `.worktrees/`.

`key-proxy` and `mcp-proxy` mount the secrets directory read-only as its owner; never mount a missing file path. The
database is created from one embedded schema (`SCHEMA_VERSION = 11`). A database that records a different schema
version refuses before any write with:

```text
the database at /var/lib/holosmith/data/app.db records schema <recorded>, and this build uses schema 11: this build does not migrate old databases — delete and recreate the data directory /var/lib/holosmith/data
```

Holosmith never automatically deletes data. Delete and recreate `/var/lib/holosmith/data` explicitly, which also
removes `data/secrets`; recreate `data/secrets` (0700) and run `key set` again.

## Next steps

- [The agent cannot reach the Internet](docs/egress.md) — off by default, and what pinned builds and the four proxies
  reach.
- [Use it from your phone](docs/remote-access.md) — the LAN and the tailnet.
- [Rotate a tool key](docs/keys.md) — store a new one and prove the host accepts it.
- [Something broke](docs/troubleshooting.md) — start with `doctor` through the cli service.
- [Configuration](docs/config.md), [architecture](docs/architecture.md), [glossary](GLOSSARY.md),
  [decisions](docs/adr/).

## Everyday commands

The stack is Compose's:

```bash
docker compose ps                                  # service state
docker compose logs -f controller broker           # follow logs
docker compose up -d --build                       # rebuild service images from this checkout and replace the stack
docker compose down                                # stop and remove the stack; /var/lib/holosmith persists unless deleted
```

Updating is checking out the new tree and running `docker compose up -d --build`. Running sessions are dropped and no
drain wait is performed. Data at `/var/lib/holosmith` stays until the operator deletes it.

Operator commands run through the profile-gated `cli` service, which mounts the config, state, projects, git
credentials and Docker socket:

```bash
docker compose --profile cli run --rm cli holosmith version
docker compose --profile cli run --rm cli holosmith doctor --quick      # default; composed environment checks
docker compose --profile cli run --rm cli holosmith doctor --full       # adds network self-test, proxies, image, health, keys
docker compose --profile cli run --rm cli holosmith key list
docker compose --profile cli run --rm cli holosmith project list
docker compose --profile cli run --rm cli holosmith project add <url>
docker compose --profile cli run --rm cli holosmith drain              # stop new work and wait for running turns
docker compose --profile cli run --rm cli holosmith image build --base  # pre-warm the lazily built base image
docker compose --profile cli run --rm cli holosmith image build <project>
docker compose --profile cli run --rm cli holosmith image run <project> -- <cmd>
```

`doctor` exits 1 only when a finding fails. There are no `serve`, `status`, `logs`, `uninstall` or `hub` CLI verbs:
Compose provides stack lifecycle, logs and teardown, and the API provides sessions.

## Building and testing

The root `Dockerfile` builds all five Compose service images from `compose.yaml`'s build targets (`controller`,
`broker`, `proxy`, `cli`, `workspace`) with the pinned builder images and inputs in `compose.yaml`'s `x-build-args`.
No host Rust, Node or musl toolchain is needed — the images build the web app and binaries directly, and
`scripts/build.sh` survives only as a test helper inside the workspace image.

The full gate runs in the workspace Compose service. On a fresh checkout copy `.env.example` to `.env` and set
`HOLOSMITH_UID` and `HOLOSMITH_GID` first (or export both variables), because the service runs as that user:

```bash
docker compose --profile workspace build workspace
docker compose --profile workspace run --rm workspace scripts/verify.sh
```

A worker runs `scripts/gate-quick.sh <binary>...` in the same service (`--list` prints the binary names, `--lib-only`
runs the library phases without an integration binary). The workspace image carries the pinned Rust, Node and musl
toolchain and the operator tools; it is the checkout/CI image, not an offline session image. Inside a Sysbox session
whose inner daemon answers `docker info`, `scripts/verify.sh` runs the full gate in that session; a plain `runc`
session has no daemon and runs only the daemon-free half.

There is no release artifact, release tree or promotion path: the deployed stack is the Compose services built from a
checkout. [AGENTS.md](AGENTS.md) has the repository rules.
