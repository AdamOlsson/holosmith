# The session disk cap is 40 after a BuildKit Sysbox full gate

> **Amended by ADR-0214.** A full gate run in a fresh inner daemon now seeds its stand-in test image over the base
> image, so the missing-image `SKIP`s recorded here no longer apply, and the reconcile real arm waits for the whole
> sweep it asserts.

The per-session disk cap (`session_disk_soft_gb`) defaulted to 20 since ADR-0107, when the measured subject was one
Rust session's `target/`. ADR-0197 and ADR-0205 made the cap count a Sysbox session's inner Docker storage
(`<data>/sessions/<id>/docker`) beside the worktree, and ADR-0200 made a Sysbox session with an answering inner daemon
run the full gate. A BuildKit Sysbox full-gate session then measured a worktree and inner Docker storage whose total is
over 20 GiB, so a server-managed session at the default would be stopped with `disk_quota` partway through its own
full gate. This is the measurement and the new default.

## Measurement

Measured on the integrated tree at `d2f8e83` in a project-image container run with `--runtime=sysbox-runc`,
`--user 0:0`, `--cpus 2`, `--memory 4096m`, `--cap-drop ALL`,
`--security-opt no-new-privileges`, `/work` and `/tmp/hs` short paths, the session's proxies attached, and its inner
daemon answering `docker info` with BuildKit enabled. Evidence is `evidence-run8` under the manual session's data
directory.

- The gate ended exactly `verify: 1940 assertions, ok`, exit 0, from 2026-12-18T19:23:16Z to 20:07:34Z: wall
  **2658.362435 s** (about 44m18s).
- Measured after the container exited with the controller's `du -sk` on the worktree and the broker's trusted
  read-only helper argv (ADR-0205) on the inner Docker directory: worktree **9,843,156 KiB** (9.39 GiB), inner Docker
  storage **16,674,260 KiB** (15.90 GiB), total **26,517,416 KiB** (25.29 GiB). The monitor's high-water minimum
  available on the data-root filesystem was **18,104,360,960 bytes** (about 16.86 GiB).
- Two `SKIP` lines: the `web` phase had no `web/dist/index.html` in a fresh worktree (a tree without one serves a
  placeholder on purpose), and `case_sysbox_session` skipped because the session's inner daemon does not offer
  `sysbox-runc`. The `web` phase is not a controller case, so the summary counted **1 of 88 cases** measuring nothing.

Two validation preconditions sit beside that evidence. First, a fresh inner daemon has no host images, so the run
seeded an **unlabeled stand-in image** carrying `sh`, `git`, `node`, a non-root default user and a stub `pi` answering
the pinned version; the host's `pi-agent:local` tag carried an older `pi` release and was not used. The unlabeled
stand-in is not the exact labeled shape ADR-0200's earlier run used, and a real Sysbox session with no stand-in image
seeded into its inner daemon legitimately `SKIP`s the cases that need `$HOLOSMITH_TEST_IMAGE`. Second, the acceptance
container was not server-managed, so the quota watchdog was not enforcing the key; `case_disk_quota` tests the
mechanism over fixtures.

## D1 — the default is 40

The quota predicate is `total_kib > limit_gb * 1048576`, strictly greater. The measured total is 25.29 GiB; leaving at
least 10 GiB of headroom gives 35.29 GiB, which rounds up to a whole ten at **40 GiB**. At 40 the limit is 41,943,040
KiB against the measured 26,517,416 KiB, leaving 14.71 GiB of headroom for the next configuration or a second full
gate, while remaining a watchdog over a session that hoards. The old default 20 was lower than the measured total
once the inner Docker storage counted, so it would stop a normal Sysbox full gate rather than a hoarder. The cap's
`0` off switch, five-minute tick, measurement, stop and `disk_quota` event are unchanged.

`docs/config.md`'s worked example follows the product: `max_live_sessions` defaults to 3, so the three-session ceiling
is `3 × 40 = 120 GB` and the example sets `min_free_gb = 120` beside `session_disk_soft_gb = 40`. ADR-0107's 20 and
`min_free_gb = 60` remain its historical worktree-only arithmetic.

## D2 — built storage is kept until session deletion

No gate cleanup script is added or run. The inner Docker storage a full gate builds stays until the session is
deleted, when the existing broker helper removes `<data>/sessions/<id>/docker` (ADR-0195, ADR-0197, ADR-0205) on
operator delete or on startup reconcile for an orphan directory. A later run reuses the warm storage instead of paying
for a cold one, and neither a gate nor a watchdog removes it. This is deliberate: the measured total is what a normal
Sysbox full gate holds, so the cap must cover it and the lifecycle keeps it.

## D3 — timeout bounds were checked and stay unchanged

The run completed without any wait reaching its bound; the bounds are unchanged: the gate's `DOCKER_CREATE_WAIT=6300`
is about double the measured run; the broker's base `BUILD_TIMEOUT=2400`, project `PROJECT_BUILD_TIMEOUT=3600` and
machine lock `LOCK_WAIT=6060` are unchanged; the controller's create timeout `BUILD_TIMEOUT=3600` is unchanged;
`session-init`'s `SOCKET_TIMEOUT=60` and the broker storage measurement's 30-second bound are unchanged.

The measured wall is over the default `idle_stop_min = 30` minutes. A detached full gate whose output is redirected to
a log is quiet at the terminal for longer than that, so an operator running one in a server-managed session sets
`idle_stop_min = 0` or a bound above the run (`idle_stop_min`'s default is unchanged here); a gate printing to the
session's terminal keeps the quiet question answered because the terminal is not quiet.

## Consequences

- `Config::default()`, `tests/golden/config-default.toml`, `docs/config.md`'s row and worked example, `GLOSSARY.md`'s
  **Session disk cap**, `AGENTS.md`'s disk section, `quota.rs`'s module doc and `scripts/verify.sh`'s quota-case
  comments carry the 40 default; no explicit test cap changes.
- ADR-0200's acceptance evidence is amended with this BuildKit run (the earlier classic-builder 35 GiB / 1975 s run is
  kept as superseded history), ADR-0205's consequence about the default points here, and ADR-0107 and its
  predecessors keep their historical numbers with amendment notes pointing at this ADR.
- No product behavior beyond the config default changes, and no pinned value or digest is added to a tracked file.
