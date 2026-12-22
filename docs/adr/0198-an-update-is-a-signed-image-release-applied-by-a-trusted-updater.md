# An update is a signed image release applied by a trusted updater container

**Superseded by ADR-0212:** the machine updates by building the local `master` of its deployment checkout in an
ephemeral `holosmith-updater` container; the signed release manifest, pinned signing key and GitHub candidate flow
are not restored.

An update used to read a local checkout's `master`, run the candidate tree's own gate, switch the release link and
restart a systemd unit. The machine now updates from a signed release published on GitHub: the browser asks the
latest stable release of `[update] repository`, verifies its manifest against `[update] public_key`, and requests a
detached trusted `holosmith-updater` container through the broker. No source checkout and no systemd unit are on
the path.

## D1 — The candidate is a signed GitHub release, not a checkout

`[update] repository` defaults to `AdamOlsson/holosmith` and names the repository whose latest stable GitHub release
is the candidate; draft and prerelease releases are refused. The release API's two asset URLs are fetched for the
release manifest (`release-manifest.json`) and its detached signature (`release-manifest.json.sig`), following a
bounded chain of `301`/`302`/`303`/`307`/`308` redirects because GitHub asset downloads normally redirect to a
storage host. The manifest is verified with `holosmith-core`'s RSA-SHA256 checker against `[update] public_key`
before any field is read, and its tag, commit and image digests are the candidate shown by
`GET /api/update/candidate` and sent back by a press.

`[update] source` is legacy and belongs only to `scripts/deploy.sh --with-gate`; the browser update flow never reads
it. `[update] public_key` is the one machine-pinned signing key and an absent or unusable key is a `404 no_candidate`
naming the config key.

## D2 — A press pins the release and the broker launches an ephemeral updater

`POST /api/update` carries the candidate's `{tag, commit, digests}`. The controller resolves the latest stable
candidate again, refuses a stale pin (`422 stale_candidate`), and asks the broker's semantic `LaunchUpdater`
operation for `holosmith-updater:<version>`. The broker starts it detached (`--rm`, no-new-privileges, capability
drop, the data root's owner) with the Docker socket, the install root, the config file writable and — when the data
root is outside the install root — the data root mounted. There is no systemd unit, no local checkout and no
`--privileged` flag.

The updater re-verifies the manifest and signature, requires the signed manifest's tag to equal the release API's
tag, and when a press pinned a release requires both to equal the pin and the pin's image digests. It snapshots the
current `compose.yaml` and config file, renders and pulls the manifest's exact immutable image references, runs a
smoke `docker run` of the controller image, brings the deployment up, and polls `/api/health` for a fresh process of
the manifest's version. The report is `<data_root>/update.json` and its log is `<data_root>/update.log`; the
controller answers `GET /api/update` from those files, so the report survives the restart the update performs.

## D3 — Rollback restores the previous Compose file and config, and starts it

On any failure after the snapshot, the updater writes the previous `compose.yaml` back and restores the config's
previous bytes, then runs `docker compose up -d --remove-orphans` again even if one restore failed. The config is a
single-file bind mount, so it is restored in place (compare and truncate/rewrite, never rename a sibling onto the
mount point), and unchanged bytes are not written at all.

## D4 — The updater role image carries Docker CLI and Compose

The generic `holosmith-base` image deliberately carries no Docker CLI. The updater is the only role that runs
`docker compose` and `docker run` from inside its image, so the role recipe for `updater` installs the pinned
`docker-ce-cli` and `docker-compose-plugin` packages from Docker's Debian repository and asserts
`docker compose version` at build time. The other role recipes install neither.

The new Compose file passes the broker `/usr/local/bin/holosmith`, the helper baked into its own role image, as
`--helper` and `--product-binary`; it no longer passes `<root>/current/holosmith` from the host. An image update
therefore cannot leave new controller/broker images running with a previous release's session helper.

## D5 — The gate measures the new path with stand-ins

`scripts/verify.sh`'s update case boots the artifact as a server, serves the fixture manifest and signature from a
plain-HTTP stand-in GitHub API/asset server (including a redirect), answers `/api/health` from a stand-in fresh
process, and has the broker stand-in launch the real `holosmith-updater` binary against a stand-in `docker` CLI. It
asserts the candidate, the pinned press, the report read from a restarted server, and a failed pull that restores
both the previous Compose file and mutated config bytes and starts the deployment again. The case needs no Docker
daemon, no systemd unit and no source checkout.
