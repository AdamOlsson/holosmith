# Worktree ownership adoption and inner-Docker storage accounting

A Sysbox session's root-in-userns passthrough can create host-root-owned files in two places the unprivileged
controller must later read or remove: the session's git worktree and its inner Docker storage under
`<data>/sessions/<id>/docker`. The broker owns both host-storage operations because it already holds the Docker seam.

## D1 — Ownership adoption is a broker-owned fixed helper

`WorktreeOwnership` is the broker's ownership port, with `DockerWorktreeOwnership` over `Docker::run_ephemeral` and
`holosmith_core::container::ownership_mismatches` as the pure physical walk. `adopt` and `ensure_owned` are idempotent:
when every entry already carries the target owner, or the worktree is absent, no helper runs and the answer is empty.
Otherwise the broker launches one trusted minimal container with `--rm`, no network, `--user 0:0`, all capabilities
dropped except `CHOWN` and `DAC_OVERRIDE`, `no-new-privileges`, a single bind mount of the session's own worktree at
`/work`, and the fixed `chown -R -h <owner> /work` action. There is no caller-supplied command or mount.

The broker derives the worktree from the validated session id and project under `<projects_root>/.worktrees/<id>`; the
policy refuses bad ids, non-directory paths, symlinks at the worktree chain and paths that resolve outside the projects
root. The controller passes the data-root owner as the target identity. The walk is physical, so a symlink inside the
worktree is checked as a link and never followed outside it.

## D2 — Stop, merge and delete adopt the worktree

The controller's single stop path (`Stopper`) asks the broker to adopt after stopping the container; the merge route
adopts before its dirty-work read and git work; and the delete flow adopts before host git removes the worktree. Each
hook is best effort: a broker refusal is a warning, because a stop, merge or delete must not become impossible when the
broker is away. A successful adoption leaves the worktree host-owner-owned so host git and deletion can traverse and
remove it.

## D3 — Quota sums the worktree and the session's inner Docker storage

`SessionUsage::measure` measures the session's worktree with the configured `du` and, when it exists, the session's
`<data>/sessions/<id>/docker` directory, summing both in kibibytes. The existing `disk_quota` watchdog compares that one
total with `session_disk_soft_gb` and applies the existing stop policy and event. A measurement that cannot run still
stops nothing. The inner Docker directory persists across stop and resume and is removed with the rest of the session
on delete (through the broker's storage-cleanup helper) and by startup reconcile for orphan session directories.

> **Amended by ADR-0205:** the controller no longer measures the Docker directory with its own `du`. The worktree is
> still measured locally, and `<data>/sessions/<id>/docker` is measured through the broker's trusted read-only helper
> behind `Operation::MeasureSessionStorage`, because root-in-userns content is unreadable to the controller. A broker
> measurement failure stops nothing, like a local `du` failure.
