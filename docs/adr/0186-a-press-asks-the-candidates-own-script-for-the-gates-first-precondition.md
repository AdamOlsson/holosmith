# A press asks the candidate's own script for the gate's first precondition

ADR-0110 closed with a debt in two halves. The **after** landed: `scripts/verify.sh` runs
`scripts/check-crate-set.sh` before its first phase and exits the check's own **3**, and a promotion's script turns that
into `stale crate set` with the host act's sentence — the repair is read, and it is not read as a broken registry. The
**before** did not: nothing refused a candidate whose `Cargo.lock` the image the gate would run in never vendored until
the job was already spawned, so an operator learned it by pressing promote and reading a report a minute later.

This record decides the before, and it decides it in the one place that can answer it without moving a fact this tree
has already settled: **`POST /api/update` asks the candidate tree's own `scripts/deploy.sh` one question, before the
unit exists**, and only that script's `3` refuses the press. ADR-0127 D3 stands untouched in substance — no code in this
binary knows a marker's path, reads a project's lock or runs a project's check — and the amendment it takes is the one
sentence it owes: the route calls the **project's own script**, which a promotion already trusts with the machine.

## D1 — The question is the script's, and the route reads no lock

The route's argv is already the candidate tree's `scripts/deploy.sh --with-gate`, so the tree a press would promote is
the tree whose code answers this question too. `--check` is that script's own entry point:

1. **the tag**: `scripts/project-image.sh tag`, which composes `hs-<project>:<digest>` from this tree's recipe over the
   base — no daemon, no build, and the same script `scripts/verify-in-container.sh` composes its own image with, so the
   two names cannot drift. `HOLOSMITH_VERIFY_IMAGE` and `HOLOSMITH_BASE_IMAGE` are removed first, because the gate phase
   removes them before it runs the wrapper: a tag composed over a caller's base is not the tag the gate would use.
2. **the image**: absent from the daemon is a pass, because the gate's wrapper builds it from this tree, so the crate set
   the gate would run against is this tree's whatever the daemon holds now.
3. **the check**: this tree's own `scripts/check-crate-set.sh`, in that image, with the tree mounted read-only at its own
   path — the mount shape the wrapper asks its own "can the daemon see this tree" question with — and under `/bin/bash`,
   because that script is bash and a `/bin/sh` reading it stops at `set -o pipefail` with a 2, which would read as "not
   measured" on every machine.

**Rejected: the binary comparing the candidate's `Cargo.lock` with the image's marker.** It is the shortest diff and it
is ADR-0127 D3's exact subject: the marker's path is this project's, the lock's digest is this project's, and a binary
that knew both would be a product mechanism for one project's convention. The refusal would then be wrong for every
project that vendors nothing.

**Rejected: a fourth `scripts/verify-in-container.sh` flag.** That wrapper parses no argument of its own — every argument
and exit status is `scripts/verify.sh`'s — and the question here is asked by a script that never runs the gate. `--check`
is `scripts/deploy.sh`'s for the same reason `--with-gate` is: the press already runs this script, and one script
answering for one tree is what makes the answer the gate's own.

## D2 — Only `3` refuses, and a question nobody could put refuses nothing

`--check` answers two codes: **3** when a marker in the image names another lock, and **0** for everything else — a
matching set, an absent image, no `docker` CLI, a tag that could not be composed, a `docker run` that itself failed, an
older checkout whose script does not know `--check` and answers its own misuse with a 2. The route maps exactly that:
`3` is `409 stale_crate_set` carrying the child's sentence, and every other status is the press going on to
`update::start`.

That is `update::below_floor`'s rule one layer over (ADR-0044): a fact nobody measured does not refuse a request. It
matters more here than there, because this check runs `docker` — a daemon that is stopping, an image being rebuilt and a
tree on a filesystem the daemon cannot see are all ordinary, and a check that refused on any of them would refuse presses
on machines whose images are fine. The one thing that would be worse than the debt ADR-0110 named is a refusal nobody
can act on.

The route must not read `1` as a stale set either: `1` is this script's own "a phase failed" and `2` its "this
invocation", and neither says anything about the crate set.

## D3 — `409 stale_crate_set` on the press, and not on the candidate route

The status is `409` for `systemd_too_old`'s reason and not `422` for `stale_candidate`'s: the request is the page's own
— that commit is `master`'s — and what refuses is the **pair** (this candidate's locks, the image this machine has), which
a host act changes. Fetch the lock, rebuild this project's image from it, press again: the same request, answered.

`GET /api/update/candidate` does not ask it, for the reason it does not ask the systemd floor: the check is a `docker
image inspect` and, when the image is there, a `docker run`, per page load, and the answer belongs to the press, which is
the one place a caller can act on it. The page draws the button and the press answers `409` in the script's sentence,
which the page passes through as it passes an unknown code through (`code: sentence`).

**The sentence is the script's**, not composed here, because the repair is: `cargo fetch --locked` in the candidate tree
on a host that has a registry, then `holosmith image build holosmith --force`, then press again. One helper in
`scripts/deploy.sh` (`stale_crate_set_sentence`) is read twice — by `gate_verdict`'s exit-3 arm and by `--check` — so the
repair an operator reads is one spelling whether it arrives before the gate is asked for or after it. The route composes
a sentence only when the child printed nothing, because a `3` with an empty message is not one a page can act on.

## D4 — The gate's exit-3 path is unchanged

`scripts/deploy.sh --with-gate` still answers `3` as `stale crate set`, still ends the run there, and still carries the
same words in its report's `detail` and its `gate.repair.verb`. The check adds a refusal **in front of** the unit and
changes nothing behind it: a candidate can still reach a stale set after the press — a script older than `--check`, an
image rebuilt between the two reads, a lock that moves while a job runs — and that ending is the one an operator already
knows, with the same `machine_state_verb` and the same sentence.

## D5 — What this costs, and what is not measured here

One child on a press: a `bash` for the tag, one `sha256sum`, one `docker image inspect` and — only where the image is
already on the daemon — one `docker run` that reads two files. It is the gate's own first precondition and not a pass of
the gate, and it costs no `systemd-run`.

Nothing bounds that child's duration: a daemon that accepts a connection and never answers would hold the request, as
`update::start`'s `systemd-run` already can. That is stated rather than fixed here — a timeout would need a kill and a
signal, which is a seam this tree has in one place (`pty.rs`'s helper) and not in a route.

**The real `docker run` is a host's measurement**: `scripts/verify.sh` on a machine with a daemon, where the image is and
`scripts/check-crate-set.sh` answers inside it. What the gate measures without one is `case_deploy_with_gate`'s seven
`--check` arms, over a stand-in `docker` in a directory of their own so no other arm of that case is answered by it. The
tag the check inspects is the one `scripts/project-image.sh tag` composes with both variables unset; its `image inspect`
argv is that tag, and an absent image is a pass with no `docker run` at all. A `docker run` answering `3` leaves `3` with
the exit-3 sentence — the host act and the clause that nothing was asked of the machine — on stderr and nothing on
stdout, and the check's own line about which set is stale is `--verbose`'s, because the sentence a page relays is the one
spelling `gate_verdict` also reads (D3). `0`, `125` and `127` leave `0`, with `--verbose`'s "not measured" line for the
two that measured nothing and not for the set that matched. A run's flag beside `--check` is `2` with no data root, no
log and no report written, and the recorded `docker run` argv is the mount shape D1 lists, under the composed tag,
running that script. So the stand-in shows the **argv, the mapping and the no-write property**, and what no arm shows
is a marker's actual answer — that is the check's own measurement at gate time. Beside it, the route's mapping is
`http/update.rs`'s unit test, and the two arms of the press itself against a stand-in candidate script are
`tests/update_api.rs`'s.
