# Troubleshooting

Read this when something refuses, or when the Compose services will not stay up. [Back to README](../README.md).

## Is it serving?

```bash
docker compose ps
curl -fsS http://127.0.0.1:8080/api/health
docker compose logs --tail 100 controller broker dictation
```

All services running and a JSON body from `/api/health` is the machine working. A restarting service means a refusal
or crash: the Compose logs name it, and `doctor` through the cli service reports the composed environment:

```bash
docker compose --profile cli run --rm cli holosmith doctor --quick
docker compose --profile cli run --rm cli holosmith doctor --full
```

`doctor --quick` is the default and reports the Compose plugin, Docker, git, merge trial, disk, database, project,
runtime and device catalogue lines, dictation when enabled and archive. `doctor --full` adds the network self-test, the
four fixed session proxy services, openssl, the base image's pi version and labels, the controller's health, the
dictation backend/overlay check and the tool-key/linear checks. It exits 1 only on a failing finding; `unknown` and
`info` are not failures.

`controller` and `broker` have Compose healthchecks: `controller` probes `/api/health` through its loaded config, and
`broker` connects to `<data_root>/run/broker.sock` and expects a Ping/Pong answer. The four session proxies,
`tls-proxy` and `dictation` have no healthcheck and use `restart: unless-stopped`.

## Compose bootstrap and ownership

The fixed layout is created before `docker compose up -d --build`, because the bind mounts use `create_host_path:
false`:

```bash
sudo install -d -o "$(id -u)" -g "$(id -g)" -m 0755 /var/lib/holosmith /var/lib/holosmith/projects
sudo install -d -o "$(id -u)" -g "$(id -g)" -m 0700 /var/lib/holosmith/data /var/lib/holosmith/data/secrets /var/lib/holosmith/data/dictation
sudo install -o "$(id -u)" -g "$(id -g)" -m 0644 /dev/null /var/lib/holosmith/config.toml
```

The operator account must own `/var/lib/holosmith`, its `data/` and `projects/`, and `config.toml` (0644). Compose
runs the state-writing services as `HOLOSMITH_UID:HOLOSMITH_GID` from `.env`. The dictation model lives at
`/var/lib/holosmith/data/dictation/model.bin` (0600, operator-owned) in the fixed layout; the directory (0700) must
exist even when dictation is disabled because Compose mounts `/var/lib/holosmith/data/dictation` with
`create_host_path: false`. A relocated `data_root` requires a matching edit to that Compose mount, since `doctor`
checks `<data_root>/dictation/model.bin` on the host and the service reads the same configured path in its container.
`~/.gitconfig` must exist too, because
Compose mounts `${HOME}/.gitconfig` read-only with `create_host_path: false`; `${HOME}/.ssh` and
`${HOME}/.config/git` are mounted read-only as well. If a mount fails, check which path is absent with `ls -ld` and
create or fix it on the host rather than changing Compose.

Store the provider key before or around starting the stack:

```bash
docker compose --profile cli build cli
docker compose --profile cli run --rm cli holosmith key set <provider>
docker compose up -d --build
```

`key set` writes `/var/lib/holosmith/data/secrets/keys.toml` mode 0600 as `HOLOSMITH_UID:HOLOSMITH_GID`. The
`key-proxy` and `mcp-proxy` services bind-mount the `/var/lib/holosmith/data/secrets` **directory** read-only as that
owner, never a missing file path, so create the directory before `docker compose up`. If the stack was already started
before the key was stored, recreate or restart `key-proxy` and `mcp-proxy` (`docker compose restart key-proxy
mcp-proxy`). If the host Docker socket refuses the services, the account needs the `docker` group on the host and the
GID Compose runs as must be able to read `/var/run/docker.sock`:

```bash
stat -c '%U:%G %a' /var/run/docker.sock
```

If the socket's group differs from your primary group, set `HOLOSMITH_GID` to the socket's numeric group id in `.env`
and own `/var/lib/holosmith` by that same `HOLOSMITH_UID:HOLOSMITH_GID`. Run `docker compose up -d --build` again
after correcting ownership or ids.

## Schema mismatch

The database is created from one embedded schema (`schema.sql`, `SCHEMA_VERSION = 12`). If it records another
version, the controller refuses before writes and `doctor`'s database finding prints the same sentence:

```text
the database at /var/lib/holosmith/data/app.db records schema <recorded>, and this build uses schema 12: this build does not migrate old databases — delete and recreate the data directory /var/lib/holosmith/data
```

Holosmith never automatically deletes data. The operator deletes and recreates the data directory explicitly, which
also deletes sessions, archives, `data/secrets` and the dictation model under `data/dictation`: stop the stack
(`docker compose down`), then remove and recreate `/var/lib/holosmith/data`, recreate
`/var/lib/holosmith/data/secrets` (0700) and `/var/lib/holosmith/data/dictation` (0700) owned by
`HOLOSMITH_UID:HOLOSMITH_GID`, install the model again if dictation is enabled, start the stack again and store the
provider/tool keys again with `key set`.

## Updating and stopping the stack

Update from the deployment checkout's local `master` either by hand or from the app. By hand, check out `master` and
replace the stack:

```bash
git pull
docker compose up -d --build
```

The Compose service images are rebuilt and replaced; running sessions are dropped and no drain wait is performed. Data
under `/var/lib/holosmith` persists. Build the updater image with
`docker compose --profile updater build updater` when you update the tree manually so the next press from the app uses
the new updater. With `[dictation] gpu = "vulkan"` or `"rocm"` use the matching overlay by hand too:
`docker compose -f compose.yaml -f compose.vulkan.yaml up -d --build` (or `compose.rocm.yaml`), with
`HOLOSMITH_VIDEO_GID` and `HOLOSMITH_RENDER_GID` set in `.env`.

From the app, open **Update** in the app bar menu and press the button. The broker launches the ephemeral
`holosmith-updater` container, which archives the deployment checkout's local `refs/heads/master` (ignoring
uncommitted changes and the checked-out branch), rebuilds its own image then the core stack, waits for a fresh healthy
controller and `--wait`-healthy broker, and writes the report and log under `/var/lib/holosmith/data/update/`. If the
build or health check fails and a previous deployment commit is recorded in `data/update/deployment.json`, it rebuilds
that commit from local git history and brings the old stack back; the report says `rolled_back`. The updater reads
`[dictation] gpu` from `/var/lib/holosmith/config.toml` (mounted read-only) and passes the matching overlay to its
`compose up` calls, including rollback; a malformed or unknown `gpu` value fails closed before any Docker call. The
first updater run has no previous state and reports `failed` without a rollback. A schema mismatch in the new commit is
a failed health check and rolls back: the database is never migrated or deleted automatically. Rolling back across a
commit whose tree lacks the selected overlay fails closed as `rollback_failed`.

`docker compose down` stops and removes the stack's services, containers and networks; it does not delete
`/var/lib/holosmith` unless the operator deletes it. There is no release tree or synthetic rollback image tag.

## Running verification in a workspace or Sysbox session

The full gate in a checkout runs in the workspace Compose service. As for every Compose service, `.env` must carry
`HOLOSMITH_UID` and `HOLOSMITH_GID` (or both must be exported) because the service runs as that user:

```bash
docker compose --profile workspace build workspace
docker compose --profile workspace run --rm workspace scripts/verify.sh
```

A worker runs `scripts/gate-quick.sh <binary>...` (or `--lib-only`, `--list`) in the same service.

A Sysbox session's container has no host Docker socket and no `ssh`, but its `session-init` starts an **inner** Docker
daemon local to `/var/run/docker.sock` with storage under `<data>/sessions/<id>/docker`. Run `docker info` first:
when it answers, `scripts/verify.sh` detects that working daemon and runs the full gate in `/work` — daemon, network
and image cases included — ending `verify: <n> assertions, ok`. The inner daemon reaches only the fixed pinned
package and toolchain sources through `pinned-proxy`; the session still has no general Internet access.

If `docker info` does not answer, the project's recipe does not install Docker Engine or the session did not resolve to
Sysbox: check that `/var/lib/holosmith/config.toml` maps `sysbox = "sysbox-runc"` under `[runtimes]`, that `docker info
--format '{{json .Runtimes}}'` on the host names `sysbox-runc`, and that the project's `holosmith.toml` requests
`runtime = "sysbox"` and its recipe installs Docker Engine, the CLI, containerd, buildx and compose. A plain `runc`
session has no daemon and runs only the daemon-free half of the gate. The workspace service is the checkout/CI
spelling and is not a command inside a session.

The session's three limits (`container_cpus`, `container_memory_mb`, `container_pids`) bound the session, its inner
daemon and nested containers together, and `session_disk_soft_gb` counts the worktree's `target/` plus
`<data>/sessions/<id>/docker`. A mapped device (`[devices]` in the project's `holosmith.toml`) is attached at
container create. Every provision — new session create, resume, startup recovery and update repair — tries the
session's full `[session] devices` set once; when a mapped host path is absent (`device_absent`) or Docker refuses the
device arguments, the session starts without any requested devices (device fallback, all-or-nothing), and a new
user-initiated session records a one-shot device notice naming the omitted logical devices. Plug the device in and
resume or recreate to attach it; unknown, invalid or restricted device selections still refuse, and a resume, startup
recovery or update repair records no notice.

## When something refuses

| What you see | What it means |
| --- | --- |
| `sysbox` missing | the host daemon does not offer `sysbox-runc`; install Sysbox CE on the host and register the runtime, then add `sysbox = "sysbox-runc"` under `[runtimes]` in `/var/lib/holosmith/config.toml`. `doctor --quick` reports a missing/unavailable configured mapping as `info`; `--full` reports it as `fail` |
| inner `docker info` fails in a session | the project does not request a mapped `sysbox` runtime, or its recipe installs no Docker Engine; check `holosmith.toml`, `[runtimes]`, the recipe and the host's `sysbox-runc` |
| Session started without devices / device notice (`Devices could not be attached: …`) | one or more mapped logical devices had an absent host path (`device_absent`) or had their device arguments refused by Docker; all requested devices were omitted (all-or-nothing). A new user-initiated create records a one-shot notice naming the omitted devices in requested order, shown once on the session screen until acknowledged and cleared on session error; resume, startup recovery and update repair record none. Plug the device in and resume or recreate to attach it (devices attach at create), and run `doctor --full` to name missing paths. The broker and `cli` mount the host `/dev` tree read-only (ADR-0218), so a *host* path outside `/dev` and outside Compose's existing mounts is reported absent — triggering fallback — while paths under those mounts (such as `/var/lib/holosmith`) or in the image can still exist. After updating an existing deployment, recreate `broker` (`docker compose up -d --force-recreate broker` or `docker compose up -d --build`); the profile-gated `cli` gets the mount on its next `docker compose --profile cli run --rm cli ...` |
| `device_not_allowed`, `unknown_device` or `invalid_device` | hard refusal: the logical device is restricted to another project, not mapped in the project's `holosmith.toml` `[devices]`, or invalid. Fix the `[devices]` binding or allow-list in that file, then retry |
| `403 bad_host` | the `Host` sent is not in `allowed_hosts`: add the exact name. `localhost` and `127.0.0.1` always load, `[::1]` does not |
| `403 bad_origin` | a write whose `Origin` is not `control_origin`, character for character, port included — a scheme or port change needs the controller restarted (`docker compose restart controller`) |
| `403 bad_client` | the request carried neither `X-Holosmith-Client: 1` nor a JSON content type: a stale tab, a script or `curl`, not the app |
| `403 bad_owner` | `owner` is set and no matching login header arrived: unset it, or point the proxy at the right login. `tls-proxy` injects no `Tailscale-User-Login`, so through it `owner` adds no check — use tailnet ACLs |
| `tls-proxy` restart-loops on a host with no tailnet, with `control_origin` refusing `http://`, port 0 or an invalid port, a non-loopback or port-0 `control_listen`, or with the origin's port in use | `tls-proxy` fails closed without `tailscale0` (Tailscale/Headscale up?) and requires `control_origin = "https://<tailnet name>:<port>"` with a valid non-zero port, the bare name in `allowed_hosts` and a loopback fixed-port `control_listen`; use an unprivileged port such as 8080 because `tls-proxy` holds no capabilities, and check that no other process (for example `tailscale serve`) owns that port on the tailnet address. `docker compose logs tls-proxy` names the missing interface, origin or bind failure, and after fixing the config run `docker compose restart controller tls-proxy` |
| a device warns on the HTTPS tailnet name | install `<data_root>/tls/root.crt` as a trusted CA on that device once; the file is the public **TLS root** (Caddy's internal CA root) while its private key stays host-only under `<data_root>/tls`. A deleted data root creates a new root and needs a fresh install |
| `409 cap_reached` | `max_live_sessions` reached with nothing idle to evict: stop or delete a session |
| `507 disk_floor` | free space below `min_free_gb` on the data root: free space or lower the key, then restart the controller |
| `422 git_not_directory` | the project has no `.git` directory, has submodules, or sets `extensions.worktreeConfig` |
| a service restart-loops on ownership | something under `/var/lib/holosmith` is not owned by `HOLOSMITH_UID:HOLOSMITH_GID` — a `sudo` wrote it. Fix it with the command below |
| session `error` at the container step | `docker compose logs controller broker`, `docker ps -a`, `docker inspect s_<id>`, `docker image ls`, and the session log at `/var/lib/holosmith/data/sessions/<id>/session.log` name it |
| a tool call fails at `mcp-proxy:8090` | the `mcp-proxy` service is not running (`docker compose ps` / `docker compose logs mcp-proxy`), `[linear] mcp` is `off` (that mode writes no `mcp.json` and leaves the proxy off the session's network), or no key is stored — `key set <tool>` stores the one it spends, and `doctor --full` via the cli service says which of those other two it is. Internet access is not one of them: the attach follows the file, so a network-off session reaches the proxy (ADR-0157). A `fetch failed` for a server named `linear` is a repository's own `.pi/mcp.json`: it points at the public host, which a session cannot reach — the machine's server is `holosmith-linear` and a project's entry never replaces it |
| dictation unavailable / missing model | `[dictation] enabled = true` needs a readable regular file at `<data_root>/dictation/model.bin` (default `/var/lib/holosmith/data/dictation/model.bin`; directory 0700, file 0600, owned by the data root owner). The Compose service mounts the fixed layout `/var/lib/holosmith/data/dictation`; a relocated `data_root` needs a matching Compose mount edit, while `doctor` checks the configured path. `doctor --quick` reports a missing or unreadable model as `dictation: info` and `--full` as `dictation: fail`; install the model or set `[dictation] enabled = false`, then `docker compose restart controller dictation`. The directory must exist even when disabled |
| dictation button is disabled | `[dictation] enabled = false` (the default) disables the microphone with no explanation, with no distinction between off and down; an unavailable service or missing/unreadable model does the same when enabled. Check `docker compose --profile cli run --rm cli holosmith doctor --quick` and `--full` and `docker compose logs dictation`, fix the config/model, then `docker compose restart controller dictation` (a `language`-only change needs only `docker compose restart dictation`). Browser microphone capture, pointer hold, draft rendering and insertion are not measured by the gate; node tests cover the pure rules |
| dictation microphone permission denied | the browser microphone needs a secure context: use HTTPS through `tls-proxy` with the device trusting `<data_root>/tls/root.crt`, or `http://localhost` on the machine itself. A plain HTTP LAN address cannot record. Grant microphone permission in the browser and hold again |
| dictation notice: busy, no speech, failure or terminal gone | `busy`: another hold is already recording machine-wide; wait for it to end. `no speech`: nothing was recognized, so nothing is inserted. `dictation failed`/`unavailable`: nothing is inserted; check `doctor --full` and `docker compose logs dictation`. `maximum hold`: the 300 s server cap auto-finalized and closed the hold. Terminal gone or disconnected: the final text is discarded when the pane is no longer live. Errors never persist audio or transcript text |
| dictation backend/overlay mismatch | `[dictation] gpu = "vulkan"` or `"rocm"` requires the matching `compose.vulkan.yaml`/`compose.rocm.yaml` overlay and `dictation-vulkan`/`dictation-rocm` target; the service reports the backend it actually loaded and never falls back to CPU. `doctor --full` reports the mismatch naming the overlay, target, observed backend and both rebuild commands: rebuild/start with the overlay `docker compose -f compose.yaml -f compose.<backend>.yaml up -d --build dictation` (or `docker compose up -d --build dictation` for CPU), or change `gpu` to the observed backend's word (`off`, `vulkan` or `rocm`) and rebuild that target, then `docker compose restart controller dictation` |
| GPU overlay refuses `HOLOSMITH_VIDEO_GID`/`HOLOSMITH_RENDER_GID` | the overlay's `:?` interpolation fails when either optional `.env` value is empty. Set both to the numeric host groups of `/dev/dri/card0` or `/dev/kfd` (`HOLOSMITH_VIDEO_GID`) and `/dev/dri/renderD128` (`HOLOSMITH_RENDER_GID`) with `stat -c %g ...`; the CPU stack ignores both |
| dictation cannot open the GPU device | the container needs the AMD device mapping (`/dev/dri` for Vulkan; `/dev/kfd` and `/dev/dri` for ROCm) and the matching supplementary groups. Check `docker compose logs dictation`, confirm the overlay was passed and the GIDs are correct; there is no CPU fallback for a requested GPU backend |
| dictation restart-loops | check `docker compose logs dictation` and `docker compose --profile cli run --rm cli holosmith config validate`; a malformed or unreadable config, a missing `/var/lib/holosmith/data/dictation` host directory (`create_host_path: false`), port `8091` already bound on loopback, or an unsatisfied GPU overlay `HOLOSMITH_VIDEO_GID`/`HOLOSMITH_RENDER_GID` interpolation prevents a start. Fix the host path, config or `.env` values, then `docker compose restart controller dictation` |

## Ownership and a restart loop

Something under `/var/lib/holosmith` is not owned by the operator account named in `.env` — a file from a hand-run
command or one a `sudo` wrote. The controller or broker refuses its preflight and Compose restart-loops the service.
Fix ownership on the host:

```bash
sudo chown -R "$(id -u):$(id -g)" /var/lib/holosmith
```

Keep `/var/lib/holosmith/config.toml` at 0644 and `/var/lib/holosmith/data/secrets` and `/var/lib/holosmith/data/dictation`
at 0700. If the services run with
a different `HOLOSMITH_GID` (to match the Docker socket's group), use that uid:gid in the command.

## A delete that takes more than the operator expected

**A delete is never refused.** There is no `409` and no `?force=true`: the request moves the row to `deleting`, answers
`202` and the removal finishes off its own task. What it removes is everything the session named — the container, its
network, the worktree and its registration, the branch (whatever it holds), the WIP ref an earlier release left, the
session directory, the key, the row and its event log. What it keeps is the session's record, under
`/var/lib/holosmith/data/archive/<project>/`: `session.log` and pi's transcript, ten per project. **That record is not
a backup** — nothing in it can restore a worktree or a branch.

Two dialogs in the app are the whole of the warning. The first names the session and its worktree's uncommitted work;
the second names the session and appears only when the session's commits are not on an existing local `main` or
`master` — `GET /api/sessions/<id>/commits` answers `{"ahead": n, "unmerged": n}`, and `unmerged` is the number that
opens it and the number it draws — so a
branch whose work already landed in a target is deleted after one confirmation. The comparison is strict ancestry and
its limits are deliberate: a squash merge or a cherry-pick writes new commit ids and still warns, nothing is fetched
from a remote, and a repository with neither `main` nor `master` falls back to the ahead count and warns. From a machine
with no app, the request is:

```bash
curl -fsS -X DELETE http://127.0.0.1:8080/api/sessions/<id> \
  -H 'Origin: http://localhost:8080' \
  -H 'Content-Type: application/json' -H 'X-Holosmith-Client: 1'
```

A `202` is the accepted delete and its body is the row. The log is where a removal that could not take everything says
so — `the session's worktree and branch could not all be removed; the row goes and the startup sweep takes what is
left` — and the next boot's reconcile removes a session directory or a WIP ref whose row is gone. **The branch is never
swept**: a branch with no row is work an operator may still merge.

A record that could not be written is one `warn` (`the session's record could not be archived; the delete goes ahead`)
and the deletion still finishes: the corpus can have holes.

## A session that never leaves `error`

```bash
docker compose logs controller broker
docker ps -a
docker inspect s_<id>
docker image ls
sed -n '1,200p' /var/lib/holosmith/data/sessions/<id>/session.log
```

The session base image is `holosmith-base:<version>`, lazily built by the broker from the embedded recipe; a project
with a recipe runs `hs-<project>:<digest>`, built from its own `docker/Dockerfile`. `docker image ls` shows both tags,
and `docker compose --profile cli run --rm cli holosmith image build --base` (or `image build <project>`) rebuilds a
missing image. The row's `status_reason` carries the failed build's tail and `<data>/images/<repository>.log` holds the
whole build log.

## Schema

The database is created from one embedded schema, `crates/holosmith-controller/schema.sql`, and `SCHEMA_VERSION = 12`
is a literal in `crates/holosmith-controller/src/state/schema.rs` because `version --json` must answer without opening
a database. The schema has `schema_version`, `sessions`, `events` and `terminal_chunks` only; tables that belonged to
removed hub, multi-machine and push features are deliberately absent (ADR-0202).

Opening a missing or empty database creates the schema and records the version in one transaction; opening a database
recording the matching version proceeds; any other recorded version refuses before writes with the exact sentence from
`state::schema::mismatch_sentence`:

```text
the database at <database path> records schema <recorded>, and this build uses schema 12: this build does not migrate old databases — delete and recreate the data directory <data directory>
```

`doctor`'s `database` finding prints the same sentence for a mismatch and a pass for an absent or empty database.
Holosmith never automatically deletes a mismatched database; the operator deletes and recreates the data directory
explicitly (which also removes `data/secrets` and the dictation model under `data/dictation`; recreate both mode 0700,
install the model again if dictation is enabled, and run `key set` again). There is no migration runner, no numbered migration files, no previous-schema snapshot test and no
migration gate phase. A future schema change edits `schema.sql` and bumps `SCHEMA_VERSION`; automatic migrations are
not part of this build.

Compaction (ADR-0032) retired with the message kinds it folded (ADR-0147), but the rule it left behind is a fact about
the log: a seq is **strictly increasing with gaps** and the next one is `last_seq + 1`, never `MAX(seq) + 1`.
