# Six bookkeeping cases come down a tier, and the instrument is a ledger and a socket

ADR-0179 gave `--list` three words and said what a movement along that axis would mean: a case may come down exactly when
its `# daemon-only:` fact can be stated about a fake honestly, and a fake faithful enough to carry
`case_container_mounts`, `case_network_selftest` or `case_terminal_pane` would be a second Docker. It named six
bookkeeping-shaped cases as the first candidates and left them where they were. This is that movement.

**All six are now `sandbox`, and a session's run measures them**: `case_stopped_expiry`,
`case_delete_takes_everything`, `case_reconcile_orphans`, `case_doctor_full`, `case_uninstall` and `case_disk_quota`.
The last one came in a second round, and D2 says what the first round got wrong about it: the fact a fake could not
carry there is the row's *provenance*, not the row.

The sixth name in that earlier list was `case_delete_keeps_the_work`; the case was renamed `case_delete_takes_everything`
when a delete became "everything the session named, and only the record kept" (ADR-0182), and it is that case this ADR
means.

## D1 — The instrument is two halves, because the daemon is two halves

A boot with `backend = "docker"` and no daemon needs two things, and the tree already had one of them.

**The pre-flight is HTTP.** `preflight`'s docker check opens `docker_host` and asks `GET /_ping` — four hand-written lines
and one status — and that is the *only* place this build speaks the daemon's API. `fake_docker_ping` already answered it,
which is how the cases that boot a Docker-backed `serve` with no daemon have done it since `case_worktree` — thirteen
call sites before this one, seventeen in the tree now.

**Everything past it is the CLI.** `crate::docker`'s header says so and its one `Command::new("docker")` is the reason
there is no HTTP client to grow: mounts, networks and the attached pty are argument vectors, and an operator's diagnosis
of a failed row is a command they can paste. So a socket grown to answer `/containers/json` would have had **no caller**
in this tree — the ticket that asked for one assumed a client the product does not have.

**What was added is therefore the other half: `fake_docker_bookkeeping`, a `docker` on `PATH`.** It answers a **ledger**
of containers, networks, images and endpoints out of a state directory, records every invocation in `argv.log`, and is
inert unless `HS_FAKE_DOCKER` names that directory — so a case can put it on `PATH` for one arm and still ask the
machine's own daemon in another, because an inert stand-in answers `docker info` with a failure and says why. Four
helpers plant what a machine already holds (`fake_docker_container`, `fake_docker_network`, `fake_docker_attach`,
`fake_docker_image`), and `fake_docker_asked` reads the log: a case asserts what the daemon was **asked**, not only what
the ledger ended up holding, because an empty ledger cannot tell a removal from an absence.

**It runs nothing**, and that is the line D4 of ADR-0179 drew. No `run` without `--detach`, no `exec`, no `attach`, no
probe. `run --detach` makes a container because the three proxies every boot starts are containers by name; `stop` and
`kill` move one to `exited` as Docker's own keep it; `rm`, `network create|rm|connect|disconnect`, `ps`, `network ls`,
`inspect` and `image inspect` are the bookkeeping. What a container's *process* is — the pty, the launch, the exit — is
not in it, which is why a session this machine provisions ends `error` in its container step: a bookkeeping daemon has
nothing to attach.

## D2 — What came down, and what each real arm kept

Each moved case keeps its **real** arm. The old body is unchanged and runs inside a plain `if`, which adds assertions when
a daemon answers and prints one `note` — never a `SKIP` — when it does not. That is `case_smoke`'s shape, and it is what
keeps the tier's guard rule intact: the marker rule and the body rule read the *skip-shaped* guard
(`if ! command -v docker … skip … return`), and a case that no longer has one is a sandbox case by the gate's own
definition. So a moved case carries **no** `# daemon-only:` line at all, and the rule needs no new form.

Five of the six ask all three questions — `if command -v docker && docker info && docker image inspect "$image"` —
because each boots a session whose image is part of its subject. `case_uninstall` asks only the first two: its subject is
a teardown's children and the machine's `egress` network, so no image is its business, and a machine with the CLI and a
daemon has everything the arm needs.

| Case | What the sandbox arm measures | What the real arm keeps |
| --- | --- | --- |
| `case_stopped_expiry` | the row gone from the API and the list, the TTL the list carries, the branch and the WIP ref gone, the worktree directory and the session directory gone, the archive's `session.log`, the job's own log line, an `error` row left alone — and the two calls the delete flow made for `s_<id>` and `agents_<id>` | two sessions that reached `idle`, whose container and network the flow removes for real |
| `case_delete_takes_everything` | every name gone, the record kept and its two transcripts flattened, no key material, and the `rm --force s_<id>` the flow asked for | the delete of a **live** session, where the exit an attached `docker run` reports would put `session.log` back if the backend did not forget the launch first (ADR-0039) |
| `case_reconcile_orphans` | the sweep takes a container, a network, a worktree directory, a session directory and a WIP ref no row owns, **keeps the branch**, and leaves the machine's own `egress` — with `rm --force` and `network rm` asserted by name | a live session's container replaced under the same name after a crash |
| `case_doctor_full` | the report's header, the `docker` finding the `_ping` socket answers, every finding whose subject is this machine or the ledger, the three `proxy` lines read from the ledger, and that the two container questions are **reported** at all | the isolation probe and the image's pi, and the tally with zero failures |
| `case_uninstall` | unit removed by the one `rm` child, data and key store kept, the three proxies removed *by name* and asked for, the `egress` network removed **after** them, the second run's `nothing`s, the held network's refusal and exit 1, and `--purge` refused then forced | the same teardown over real containers and the machine's real network |
| `case_disk_quota` | the row `stopped` with `disk_quota`, the `du` log naming *that* worktree and not the data root, the transition on the stream, the `error` event with `code: disk_quota` and the measured size, the watchdog's log line, and the resume | the candidate's **provenance**: an `idle` row whose worktree a `container` launch recorded, so what the policy measures is the path the provisioner wrote (`Provisioned::Worktree`) rather than one the case wrote |

**`case_disk_quota` is the sixth and it came down too, because the fact a stand-in could not carry was named wrongly.**
The first round said its candidate — an `idle` row with a worktree — was a container launch's and left it at `daemon`. The
launch is not what makes the row `idle`: the **stub** backend answers `Provisioned::Nothing` for every step
(`backend/stub.rs`), so a stub create walks the row to `idle` with no container at all and records no worktree, and the
two columns a launch would have written (`worktree` and the `base_commit` beside it, `sessions::Repo::set_worktree`) are
the sandbox arm's to write. The ordering that made the first round refuse a hand-written row is a fact the tree already
answers: the boot's reconcile takes an `idle` row through the crash transition and re-provisions it, a stub lands it back
on `idle` with the written columns untouched (`tests/reconcile.rs`'s
`an_idle_row_is_restarted_with_no_reason_at_all`), and `Quota::settle` waits for no `starting` row before its first pass —
so the pass the case reads is ordered **after** the re-provisioning and not racing it. A stand-in that ran a container's
process is still the second Docker D4 refuses, and it is still not what this case needs.

What the sandbox arm therefore cannot make is the candidate's provenance: an `idle` row whose worktree a `docker run`
recorded. Every assertion the case had is still measured — the row, the `du` argument, the transition, the event, the log
line and the resume — and the real arm keeps the launch-made candidate. `tests/quota.rs` is where the arithmetic is
proven with no daemon either way.

## D3 — The count moves from 26 to 20, and a session's run says so by itself

`daemon_cases` loses all six. `--list` prints `sandbox` for each of them, and `case_gate_selection` still holds both
directions: no name in `daemon_cases` whose body lacks the skip-shaped guard, and no serve case holding that guard which
`daemon_cases` does not name. No new rule was needed for the marker set, because no moved case carries one: a case with a
real arm is not a case that has to say what a fake could not carry.

A session's `<k>` — the checks its run named as not measurable, `wc -l` of the file `skip` appends to — falls with the
count and by itself, with no arithmetic anywhere: the six no longer call `skip` for a daemon, so they stop being counted.
On this repository's own image a session's run goes from 26 to 20, and the number is still a measurement of the machine
that ran it rather than a constant (ADR-0171 D2).

## D4 — What stays: the tier is a ceiling, not a backlog

The 20 that remain are the cases whose subject is a container, a session network, an image or a machine deployed in one. A
fake that could carry them would be a second Docker, and "isolation is topology" is a claim about the kernel that a
stand-in cannot stand in for. Nothing in this ADR moves a case *up*, and nothing moves a real arm into a sandbox one: each
moved case kept its own.

## Consequences

- `scripts/verify.sh` gains `fake_docker_bookkeeping` and its four planting helpers beside the other `docker` stand-ins
  (`fake_pinned_fetch` and its neighbours), `uninstall_shims` for the one case whose `rm` child is itself the assertion,
  and six case bodies gain a sandbox arm in front of their real one. Each real arm is the body it already was, moved into
  a helper function named for what it measures (`stopped_expiry_on_a_daemon` and its five neighbours) so that the diff is
  a move rather than a rewrite.
- The six cases stop printing a `SKIP` in a session and print one `note` naming the arm a machine without a daemon did
  not measure, which is `case_smoke`'s idiom: an `ok` there is a claim about what was measured and the note says what
  was not.
- ADR-0171 D3's table loses the six from the rows it had them in, its "the command under test is the daemon's own" row is
  empty, and its counts read 20; `docs/gate.md`, ADR-0179, ADR-0177, ADR-0178's sentence about a session's gate,
  `scripts/verify.sh`'s own header and `scripts/deploy.sh`'s tier comment carry the same number.
- A case that later wants the same movement has a worked example and one question to answer: does my subject need a
  container's *process*, or only names, files and calls? Only the first stays — and a case whose subject is a *row* must
  ask which column the daemon writes and whether a stand-in's pass can be ordered behind it.
