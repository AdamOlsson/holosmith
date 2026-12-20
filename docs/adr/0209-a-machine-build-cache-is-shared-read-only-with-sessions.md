# A machine build cache is shared read-only with sessions

The broker's image builds run on the host daemon, so their images and Docker build cache persist across sessions. A
Sysbox session's inner daemon is different: its storage is `<data>/sessions/<id>/docker`, private to that session and
deleted when the session is deleted, so every new session starts with a cold layer cache. `scripts/verify.sh`'s image
cases run builds inside that inner daemon and pay a full project-image build (measured 533.7 s cold) and a full Compose
build (measured 576 s when layers miss). The glossary carried the rule behind that cold start: session caches are
their own and nothing a session mounts is shared except the project's `.git` (ADR-0195 D2, ADR-0206).

## Decision

A host-owned **machine build cache** is shared read-only with Sysbox sessions.

- **Layout.** The host cache lives under the data root: `<data>/cache/buildkit/base` for the generic base image's
  layers, and `<data>/cache/buildkit/projects/<project>` for one project's recipe layers. A Sysbox session mounts only
  the base cache content at `/var/cache/holosmith/buildkit/base` and its own project cache content at
  `/var/cache/holosmith/buildkit/project`, both read-only; other projects' directories are never mounted. BuildKit's
  local cache importer needs a writable lock file inside its source directory, so the broker also mounts a
  per-session writable file over `<scope>/index.json.lock` (backed by
  `<data>/sessions/<id>/build-cache-locks/{base,project}.lock`, with a zero-byte placeholder target in the read-only
  scope). That lock is the only writable path, and it is the session's own file, never the host cache. `session-init`
  exports `HOLOSMITH_BUILD_CACHE=/var/cache/holosmith/buildkit` for the product build path; the CLI is the explicit
  boundary that reads it into `ContainerSettings.session_build_cache`, while broker and ordinary host builds construct
  settings without a session cache root, so an ambient environment variable cannot switch a host build into session
  mode.
- **Producers and consumers.** Every actual host `images::imagebuild` build of the base image, a project image or a
  companion imports and exports its matching scope (`--cache-from type=local,src=…` and
  `--cache-to type=local,dest=…,mode=max`). Sessions import only; sessions never write the shared cache. The Compose
  service images built by `docker compose up -d --build` are outside this decision.
- **When it updates.** Only when a real host build runs: a missing or changed tag, a lazy session image build, a
  companion build, `holosmith image build`, or a `--force` build. A tag that already exists skips the build and does
  not refresh the cache. If a cache scope is evicted while the host image remains, `--force` is the documented way to
  rebuild and repopulate it; the cache is an accelerator, not a correctness requirement.
- **Import gating.** Session builds add `--cache-from` only when the mounted directory has a valid BuildKit cache
  index (`index.json`: an OCI image index with `schemaVersion: 2` and a `manifests` array); host mode reads
  `machine_build_cache_gb`, creating and writing `<data>/cache/buildkit` only when it is non-zero. When the feature is
  off or a directory is absent, no mount, environment or build flag is added and behavior is unchanged.
  Classic-builder mode (`DOCKER_BUILDKIT=0`) omits the local-cache flags; the plan owns that decision once and a
  classic build's request carries `--force-rm` with no local-cache flags.
- **Size and cleanup.** `machine_build_cache_gb` in the machine config defaults to 10 GiB; `0` switches the cache off.
  The cache is host-owned and outside a session's disk cap. Enforcement runs under the existing machine build lock
  after a successful host build — not after a tag-exists or skipped build: evict whole cache scopes (project scopes
  first, oldest last-used first; the base scope only if it alone exceeds the cap), and remove scopes whose project is
  no longer under the projects root. Stale-scope removal is skipped when the projects root itself is missing or
  unreadable, so a temporarily unmounted root cannot evict every scope. The broker updates a project scope's last-used
  stamp when it mounts that scope into a session.
- **Failure and concurrency.** The cache is best-effort and never fails a build. Host plan construction proves the
  scope's directory and both lock files (`cache.lock`, `index.json.lock`) are actually openable for writing; a scope
  that cannot be proved writable gets no cache flags. If a cache-enabled build still fails with a BuildKit cache
  lock/export/import error, the build is retried once without cache flags, while an ordinary recipe failure is never
  retried. Host exports write directly into the live cache under the machine lock; BuildKit updates a local cache
  directory incrementally. Sessions import read-only without that lock, coordinated only on their per-session lock
  file. A missing or corrupt import is ignored and the build proceeds; no staging snapshot is introduced unless
  corruption is observed in practice.
- **`--force`.** `--force` still means `--no-cache`, so the imported cache is ignored; the build may still export its
  result to the scope.

## Validation and consequences

- Unit tests cover argument construction, import/export gating, config default, path/scoping, classic-builder skip,
  `--force` behavior, index shape validation, the explicit session-root selector, cache-failure classification,
  stale-root skip, and eviction ordering.
- Broker/controller tests cover read-only content mounts plus per-session writable lock mounts and environment: base
  visible to every Sysbox session, project scope only to that project's sessions, nothing mounted when disabled,
  non-Sysbox sessions unchanged; skipped builds do not run cache enforcement, and a cache layer failure retries once
  without cache flags while a recipe failure does not.
- Real-daemon checks build a fixture twice through the product with a temporary cache directory and assert the second
  build reuses cache while `--force` rebuilds; a session-mode check prunes its own BuildKit record to a cold cache,
  imports a read-only prewarmed scope through a writable lock file, asserts the step is `CACHED` and the host cache
  index is unchanged; a mount check asserts a real container sees read-only content and a writable nested lock.
- The CLI boundary test asserts `HOLOSMITH_BUILD_CACHE` unset selects host export and set selects session import, and
  `session-init` clears an ambient variable while exporting only a mounted root.
- Manual acceptance — prewarming the host cache with `holosmith image build`, starting a fresh cache-mounted Sysbox
  session, and recording cold versus cache-imported `case_images` and gate timing — is **deferred and not yet
  recorded**; no timing claims are made until it runs.
- `GLOSSARY.md` defines **Machine build cache** and amends **Session disk cap** and **Data root**; `docs/config.md`,
  the default config fixture and the architecture/deployment docs carry `machine_build_cache_gb = 10` and the one
  shared-cache exception.
