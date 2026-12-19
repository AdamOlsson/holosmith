# The gate does not nest Sysbox

`case_sysbox_session` launched a session with `--runtime=sysbox-runc` inside the gate's Docker daemon, to measure a
Sysbox session inside another Sysbox session. A session's own inner daemon runs standard `runc`; the nested runtime is
not required for a session to run inside the container, and the case skipped on every session whose inner daemon does
not offer `sysbox-runc` (ADR-0200, ADR-0206).

## Decision

`scripts/verify.sh` drops `case_sysbox_session` and its `daemon_cases` entry. The daemon-tier container, network,
terminal, isolation and image cases remain the gate's measurement of session containers on a standard runtime; a
Sysbox host still runs those cases on its own daemon. `docs/gate.md` keeps the historical BuildKit acceptance figures
with the removal noted.

## Consequences

- A full gate run in a Sysbox session no longer prints a `case_sysbox_session` `SKIP`; the nested-runtime check is not
  part of the proof.
- The Rust session-helper tests and the product's `session-init` entry point are unchanged.
- `case_gate_selection` reads `--list`'s case inventory from the script itself, so the removal changes the total without
  a second list to maintain.
