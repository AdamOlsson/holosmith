# The gate's work root is one short name both namespaces share

`case_web_update` — the case about promotions — was skipped in **3 of 3** promotion runs recorded in
`data/deploy.log`, each time with its own honest sentence:

```text
SKIP case_web_update: /verify-work/tmp.7QayhQNOLk/case_web_update/machine/data/smoke is not a bind
source this machine's daemon resolves, so a container started from under it reads an empty directory
instead (holosmith: config show: no such file: /probe/probe.toml)
```

The case hands the **host's** daemon a path from the **container's** namespace. `scripts/verify-in-container.sh`
mounted the tree's durable work root at `/verify-work` and set `TMPDIR=/verify-work`, so every scratch path a case
built under `$WORK` was a name only the container had. The cases whose sources are under the checkout measured fine,
because the tree is mounted at its own absolute path — which is why the defect looked like one case's problem and was
the wrapper's shape.

The cost is not the skip. That case is the only automated evidence that a promotion promotes; the promotion's own
record counts its skip as `1 SKIP`, a number that reads as incidental, and `scripts/deploy.sh --with-gate` is the run
that decides whether a candidate goes live.

## D1 — `TMPDIR` is one directory under `/var/tmp`, named from the tree's path

The work root is `/var/tmp/holosmith-verify-<six hex of the tree's path>`, created by the wrapper, mounted at that same
path, and handed to `scripts/verify.sh` as `TMPDIR`. Three facts decide the shape, and each was measured:

- **One path, two namespaces.** A bind source is resolved in the *host's* namespace (ADR-0035). A gate-side translation
  of a case's mount source — what `daemon_sees_mount` measures before `case_web_update` starts — is not enough for this
  case: the case builds `machine/data` and the **product** hands `<data root>/smoke` and `<data root>/run` to the
  daemon, because the candidate's own `scripts/smoke.sh` runs the smoke container. Nothing this gate could do to the
  path it passes would reach a path the candidate passes.
- **Short enough for `AF_UNIX`.** `unix_socket_fits` caps a socket name at 107 bytes and takes `$WORK` out of that
  budget. In the 82-byte worktree this was measured in:

  | path | bytes |
  | -- | -- |
  | `<repo_root>` | 82 |
  | `<repo_root>/target/tmp-verify-in-container` (the old durable root) | 113 |
  | `…/tmp.XXXXXXXXXX` → `$WORK` under it | 128 |
  | `/verify-work/tmp.XXXXXXXXXX` → `$WORK` under the old mount point | 27 |
  | `$WORK/case_deploy_with_gate/machine/tree/data/run/drain.sock` (the longest guarded name, 55 with its slash) | 82 |
  | `/var/tmp/holosmith-verify-XXXXXX` → the new work root | 32 |
  | `…/tmp.XXXXXXXXXX` → `$WORK` | 47 |
  | `$WORK/case_deploy_with_gate/machine/tree/data/run/drain.sock` | 102 |
  | `$WORK/case_web_update/machine/data/run/drain.sock` | 91 |
  | `$WORK/case_web_update/machine/data/smoke` (the case's bind source) | 82 |
  | `$WORK/docker-doctor-quick.sock` | 72 |

  Measured in a container built from this project's image with that root mounted at itself and `TMPDIR` set to it:
  `mktemp -d` printed a 47-byte `$WORK`, and the three guarded sockets bound at 102, 91 and 72 bytes — so every
  guarded case measures in there, and `unix_socket_fits`' arms stay live rather than dead.
- **Evidence that survives, and a name a reader is given.** The root is created by the wrapper and never removed by it,
  so a failed run's work dir outlives the container — which is what a host run's evidence already does, under its own
  `TMPDIR` (`/tmp/tmp.XXXX`). Nothing in this tree clears an old work dir: it is the machine's temporary space, and the
  operator — or `/var/tmp`'s own age rule — is what removes one nobody is reading. The wrapper's first line names the
  one path, which is what the gate's `work dir kept:` line needs. The name is a fingerprint of the tree rather than of
  the run: a second run of the same tree keeps its evidence in the same place, two worktrees never share one, and
  nothing accumulates per run. The directory is made `0700` and the wrapper refuses one it does not own, because a bind
  source another account can write is a file the gate would read.

## D2 — What was rejected

- **A same-path `TMPDIR` under the checkout**, which is the shape ADR-0109 D2 already measured and refused: 105-plus-
  fifteen bytes, turned into fourteen `SKIP`s by `unix_socket_fits` in the cases whose socket paths are longest. That
  trade is worse than the defect: it buys one case with fourteen, and a `SKIP` measures nothing either way.
- **A short symlink to a root under `target/`.** The arithmetic is better (a symlink is 30-ish bytes and the durable
  root stays where it was), and it does not survive the daemon: measured on this host, a bind source whose last
  component is a symlink sitting **directly** in a sticky world-writable directory (`/tmp`, `/var/tmp`) is refused with
  `error while creating mount source path '…': mkdir …: file exists` (Docker 29.9.2), while the same symlink nested
  inside a directory the account owns is accepted, and a file written through the mount at the nested alias landed in
  the durable root. A difference nothing documents, with the whole gate's evidence and every case's scratch on one side
  of it, is not a foundation.
- **Translating the bind source gate-side**, for the reason D1 gives: the product is the process that hands this case's
  paths over.

## D3 — What stays, and what is left

- **`daemon_sees_mount` stays.** It is a measurement, not a workaround: it asks the daemon whether it resolves the
  directory about to be mounted, and with this root it passes in there. A `TMPDIR` on a tmpfs, or a daemon in another
  namespace, is still a machine where the case cannot measure its fact, and the guard is what says so. Its doc comment
  no longer claims the wrapper mounts anything at `/verify-work`.
- **`unix_socket_fits` is unchanged**, arms and sentences alike; the numbers above are what its arms read.
- **The wrapper's contract is unchanged**: it parses no argument of its own, forwards every argument and every exit
  status, and `scripts/verify.sh` still decides what a case does. Removing it swallows nothing, so `exec docker run`
  stays what it is and a signal to the wrapper reaches the container.

## D4 — What is measured, and where

- **By hand, in this change's own turn**: the container probe in D1's arithmetic row — this project's image, the work
  root mounted at itself, `TMPDIR` set to it, `mktemp -d`, the three guarded socket paths bound, and a file written to
  `$WORK/case_web_update/machine/data/smoke` read back from `/var/tmp/…` on this machine; and
  `scripts/verify-in-container.sh --help`, which is the wrapper's whole plumbing — the work root made, mounted,
  `TMPDIR` set, the argument forwarded, exit 0 — without a gate phase.
- **In situ, by the run this change was merged from**: a full `scripts/verify-in-container.sh --no-build` of the same
  tree, which printed the work root it was given and then **`ok case_web_update`** — no `SKIP` line, which is the fact
  this ADR is about — and ended `verify: 2461 assertions, ok` with no `FAIL`. Its `daemon_sees_mount` guard passed,
  which is the measurement D3 keeps rather than a workaround. The host `scripts/verify.sh` of the same tree ended on the
  same assertion count, and the only `SKIP`s either run printed were its own two phase skips (`web`, `build and embed`,
  both `--no-build`'s) — so nothing a case could not measure was counted as measured. What the `SKIP` above used to cost
  was a case that never ran on the path that decides a promotion; that path now measures it.
- **`docs/gate.md` needs no change**: it records what the phases cost and names no work-root path.
