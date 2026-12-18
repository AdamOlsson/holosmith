# Inner Docker storage is measured through a broker helper

A Sysbox session's inner Docker daemon writes into `<data>/sessions/<id>/docker` as root-in-userns, so the
unprivileged controller's `du` cannot traverse that tree. The quota watchdog still has to count that storage beside the
worktree, so measurement moved behind the broker's existing semantic Docker seam (ADR-0191, ADR-0194).

## Decisions

- `Operation::MeasureSessionStorage { session_id }` (`{"kind":"measure_session_storage"}`) and
  `Outcome::StorageSize { kib }` (`{"outcome":"storage_size"}`) are additive protocol variants; `PROTOCOL_VERSION`,
  framing and the request/reply envelopes are unchanged.
- The broker validates the session id and path chain through `SessionStorage::of`, the same rule cleanup uses:
  symlinks, non-directories, an unclean data root and paths resolving outside the data root are refused
  `storage_not_allowed`; a bad id is `invalid_session`. An absent `docker/` directory answers `StorageSize { kib: 0 }`
  without starting a helper.
- The helper's fixed argv is `run --rm --network none --user 0:0 --cap-drop ALL --cap-add DAC_OVERRIDE
  --security-opt no-new-privileges --entrypoint du -v <docker_dir>:/measure:ro <image> -sk /measure`. It mounts only the
  validated Docker directory, read-only; there is no `--privileged`, no host socket, no shell and no caller-supplied
  command or mount.
- A helper or daemon failure under the 30-second bound is refused `docker_failed`; a successful helper whose stdout is
  not a `du -sk` count is refused `storage_measure_failed`.
- The controller measures the worktree locally with its configured `du` and asks its backend's broker client for the
  inner Docker storage. `Quota` holds `Option<Arc<dyn BrokerPort>>`: a stub backend has no inner daemon, so its
  storage half is zero, while a broker error, refusal or non-size outcome is a measurement failure. Either failure
  stops nothing — the existing "a measurement that cannot run is not a pass" rule.
- `Docker::run_ephemeral` returns the helper's trimmed stdout; cleanup and worktree-ownership callers discard it.

## Consequences

The cap default (`session_disk_soft_gb = 20` at the time), worktree-ownership adoption, storage cleanup and the
controller's privileges are unchanged by this ADR. **Amended by ADR-0206:** the default is 40 after a BuildKit Sysbox
full-gate session measured 9.39 GiB of worktree plus 15.90 GiB of inner Docker storage, 25.29 GiB together; the
helper's argv, the 30-second bound and storage-kept-until-session-deletion are unchanged. The broker request and its
helper are bounded to 30 seconds, so a slow broker or helper fails the measurement safely rather than stopping a
session; the local worktree `du` keeps its existing behavior with no timeout.
