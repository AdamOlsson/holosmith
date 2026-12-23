# The gate seeds its stand-in test image over the base

A fresh Sysbox session's inner Docker daemon starts with no host images. `scripts/verify.sh`'s image-dependent cases
look for `$HOLOSMITH_TEST_IMAGE` (default `pi-agent:local`), and with no such image they printed `SKIP`: 9 of the 94
controller cases measured nothing in the full run, and five more ran only their daemon-free arm. The BuildKit Sysbox
acceptance run had seeded an unlabeled stand-in by hand, which ADR-0206 recorded as a validation limitation of that
evidence.

## Decision

`scripts/verify.sh` seeds the stand-in itself, and the reconcile real arm waits for the whole sweep it asserts.

### D1 — A seeded stand-in when the daemon has no image

`ensure_test_image` runs before each controller case. When a Docker daemon answers, `$HOLOSMITH_TEST_IMAGE` is unset,
`pi-agent:local` is absent, and `holosmith-base:<version>` exists, it builds `hs-verify-agent:<pid>` from the base image
with one layer: a stub `pi` that answers `--version` with `compose.yaml`'s pinned pi version and otherwise prints one
line and sleeps. The base supplies `sh`, `git`, `node` and the non-root `node` default user; the stub stands in for
`pi` here because a real `pi` exits with no provider authenticated in the gate's offline session. The function exports
`$HOLOSMITH_TEST_IMAGE` to that tag for the run and the exit cleanup removes the tag, so the next run seeds from the
freshly rebuilt base. An explicit `$HOLOSMITH_TEST_IMAGE`, an existing `pi-agent:local`, or a machine with no base image
is left alone and keeps the callers' own `SKIP` lines.

`case_images`, which builds the base, moves earlier in `controller_cases` before `case_stopped_expiry`, so the base
exists before the cases that need the stand-in. No case before it needs the base image.

### D2 — The reconcile real arm waits for the filesystem sweep

`reconcile_orphans_on_a_daemon` waited only for the orphan container and network to disappear before asserting the
worktree, WIP ref and session directory were gone; the controller logs show it removes those three after the network,
so the real arm could fail when the image they were enabled with existed. The wait condition now includes all five
removals.

## Consequences

- A full gate in a fresh Sysbox session measures the container, terminal, proxy-upstream and live-session arms that
  previously `SKIP`ped for want of the test image; the five partial notes from the same cause are measured too.
- A machine with an explicit `$HOLOSMITH_TEST_IMAGE` or a hand-tagged `pi-agent:local` still uses it unchanged, and a
  daemon-free session or a selected case before the base is built still `SKIP`s with the image's name.
- The gate adds one short image layer per run, removed at exit; product code and pinned values are unchanged.
