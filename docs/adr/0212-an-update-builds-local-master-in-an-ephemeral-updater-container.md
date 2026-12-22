# An update builds local master in an ephemeral updater container

An update is replacing the Compose stack with images built from the local `master` of the deployment checkout. A web
press asks the broker to launch an ephemeral `holosmith-updater` container; the updater archives `refs/heads/master`,
runs `docker compose build` and `docker compose up` against the host daemon, polls health, and rebuilds the previous
recorded commit when the new stack does not come up. No source pull, signed release manifest or image tag is on the
path. The signed-release updater remains retired; this record supersedes the updater and rollback removals in
ADR-0201 and ADR-0198.

## D1 — The source is the deployment checkout's local `master`

The deployment checkout is the host checkout of Holosmith whose project root every deployment command runs from.
Compose passes the operator's `${PWD}` as `HOLOSMITH_DEPLOYMENT_ROOT` and `${HOME}` to the broker, and mounts that
checkout read-only at `/deployment` so the broker can validate that `compose.yaml` and `.git` are present. A missing
or unreadable deployment root refuses at broker startup with the sentence naming the fix. The `.env` file stays the
operator's two numeric ids; the updater copies it into its scratch tree when building.

The updater never pulls and never stashes. It resolves `refs/heads/master`, ignores uncommitted and untracked changes,
and exports that exact commit with `git archive` into a writable scratch directory inside the updater. The checked-out
branch is irrelevant; only the presence of `refs/heads/master` matters. A missing `master` refuses the press with a
report sentence. No `[update]` config key returns: the previous signed-release keys stay refused as unknown keys.

## D2 — The updater is its own binary, image and profile-gated Compose service

`holosmith-updater` is its own workspace crate, binary and image target (`updater`, tagged locally as
`holosmith-updater:local`). Its image carries git, the Docker CLI, buildx, the Compose plugin and CA certificates
from the pins already in `compose.yaml`; it never fetches source. Its Compose service is named `updater` and gated by
the `updater` profile, so the normal stack never starts it. The binary requires `--apply` so accidentally starting the
service cannot begin an update. The updater rebuilds its own image from the new `master` before replacing the core
stack; the running updater container keeps its old image id and survives that build and the broker restart it causes.

The broker's semantic protocol gains `LaunchUpdater`. The broker composes the complete run vector and launches the
updater detached (`--rm`, fixed name `holosmith-updater`, network host, capability drop, `no-new-privileges`, the data
root's owner as user) with only:

- `/var/run/docker.sock` read-write,
- the deployment checkout mounted read-only at `/deploy`,
- `<data_root>/update` read-write for its report, state and log,

plus `HOME` and `PWD` set to the operator's values. The Docker socket exception belongs to this one broker-composed
updater request and to nothing else: sessions and companions still cannot mount the socket, and no update request can
name arbitrary mounts or flags. The fixed container name is the lock: a second press is `409 update_running` while it
exists, and if a report still says `running` while the container is gone, the controller reports the updater stopped
without writing a result.

## D3 — Build, health and rollback

The updater's ordered run:

1. Resolve `refs/heads/master`; read `<data_root>/update/deployment.json` when present. If it names the same commit,
   report `succeeded` with “already at `<short-sha>`” and stop without building.
2. Write the report as `running` with the commit, prior commit, start time and truncate `update.log`.
3. `git archive refs/heads/master` into scratch; copy `.env`; run with `HOME` and host `PWD`.
4. Build its own image first with `docker compose --profile updater build updater`. A failure here is reported
   `failed` and stops: the core stack was not touched and no rollback is performed.
5. Capture the current `controller` container id, then run
   `docker compose up -d --build --wait --wait-timeout 120s`. Success requires a different controller container id
   and healthy controller and broker healthchecks. Running sessions are dropped and no drain is performed.
6. On success write `<data_root>/update/deployment.json` with the deployed commit and report `succeeded`.
7. On failure after step 4 begins, append the controller and broker log tail to `update.log`. If a previous
   deployment commit is recorded, export that commit from local git history into a fresh scratch tree and run the same
   Compose build/up/wait; success writes `rolled_back` naming both the failure and the previous commit. A failed
   rollback writes `failed` naming both failures. A first update with no recorded deployment state writes `failed`
   saying there is no previous state to roll back to. `deployment.json` changes only on success.

There are no synthetic rollback image tags and no commit build-arg labels: the previous stack is rebuilt from the
recorded commit, and Compose's fixed `:local` tags stay as ADR-0201 left them. A schema bump is a failed healthcheck
and therefore a rollback; Holosmith still never migrates or deletes the database. The previous commit missing from
local history refuses rollback with a report sentence.

## D4 — Report, API and update sheet

`<data_root>/update/report.json` carries `status` (`running`, `succeeded`, `failed`, `rolled_back`), `commit`,
`previous_commit`, `started_at`, `finished_at` and a plain `message`, with timestamps in Unix seconds;
`<data_root>/update/update.log` carries the run's output.

`POST /api/update` starts the updater through `LaunchUpdater`, answers `202 {"started":true}`, `409 update_running`,
or the refusal envelope. `GET /api/update` returns the report, or `idle` when none exists, with a stale `running`
downgraded when the container is gone. `GET /api/update/log` returns the log as `text/plain`. The app's app bar menu
gains an **Update** item opening an **Update sheet** with the status, report, log tail and Update button; there is no
`/update` route and no restored Update screen. The report survives the controller restart the update performs.

## D5 — The gate measures the path with stand-ins

The gate's `case_update` drives the updater binary over a scratch git repository, a stand-in `docker` CLI and a
stand-in health answer, and asserts: the archive of local `master` ignoring a dirty working tree, the already-current
no-op, the updater image built before the stack, the fresh container id and health gate, the recorded deployment
state, and rollback rebuilding the previous commit on a failed pull up; it needs no real Docker daemon. Unit tests pin
the pure status transitions and report serialisation.
