# A red line is a measurement, so a flake is fixed where it happened

Four `scripts/verify.sh` runs of one tree on one host on the same day, with the same diff and nothing in it that touched
Rust, ended three reds and one green:

| Run | Red | Standalone |
| -- | -- | -- |
| 1 | `update::tests::an_is_active_that_cannot_reach_the_manager_does_not_say_the_unit_is_missing` — `could not be run (Text file busy (os error 26))` | 8/8 |
| 2 | `FAIL serve/banner` — `serve printed no control_listen line: `, with an **empty** capture | 3/3 by hand |
| 3 | two `tests/forward.rs` tests at once (10 passed, 2 failed) | 8/8 |
| 4 | — | `verify: 2383 assertions, ok` |

**A red line is a claim about the tree**, and `scripts/deploy.sh --with-gate` turns it into a promotion record: the
refusal in `update.json` and on the app's update screen, about a candidate nobody refused. So "the measurement was
disturbed" is not something a red can say — it says *this tree failed the gate*, in the one sentence `AGENTS.md` says a
`FAIL` must never be — and two real promotions were refused this way. Each red also ends the run at the phase it
happened in (5, 14 and 9 minutes of a 20-minute gate) and the only recovery is a full retry.

The three sites were three different defects, and none of them was the tree's.

## D1 — No retry of a measurement, no tolerated list, no ledger

The tempting answers are refused here, and the reason is the same one that keeps a `SKIP` from counting as a
measurement: a verdict that is retried, or tolerated, is a verdict about the retry and not about the tree.

- **A retry makes one run's verdict into two runs' verdicts**, and a green second attempt says nothing about the first,
  which is the one the promotion is recorded from. It also hides the site: a case that fails one run in four is a case
  whose measurement the machine can change under it.
- **A tolerated list is worse.** "Known flaky" is a red line an operator is told to ignore, and the next real refusal at
  that site is read through it.
- **So each of the three is a defect at its site**, and each is fixed where it happened: the spawn that hit a transient
  errno (D2), a budget that was a count of iterations rather than a duration (D3), and an assertion that depended on
  another process's behaviour (D4).

**The one retry this ADR does allow is a syscall that hands back a transient errno and ran nothing** (D2). That is not a
measurement retried: there is no first measurement to disagree with a second, and the call is asked again because it
never happened.

## D2 — `ETXTBSY`: the spawn is asked again, and nothing else is

`exec` refuses with `ETXTBSY` while *any* process holds the program open for writing. Those tests write a stand-in and
then run it, in a binary of some hundreds of tests; every `fork` copies every thread's descriptors, so a thread writing
a file while another thread starts a child hands that child a descriptor the write outlives, and the exec that follows
is refused for an errno no line of `update.rs` caused.

`update::output_of` is now the one place this module runs a child: it asks again while the kernel answers `ETXTBSY`, up
to 20 times 25 ms apart — half a second in all, and the window is one `fork`→`exec` of another thread's child rather
than that child's lifetime, because `std::fs` opens its files `O_CLOEXEC`. Two things follow:

- **`version()` goes through it too.** It execs `systemctl --version` and maps any failure to `None`, which
  `below_floor` reads as "refuses nothing" — so an `ETXTBSY` there was a silent wrong answer rather than a loud one, the
  same defect with the opposite symptom.
- **The bound is counted, not open-ended**, and the errno is named rather than every spawn failure being retried. A
  process that holds the descriptor for longer than the bound still gets today's sentence: a `systemd-run` that could
  not be run.

**A lock among this module's tests would not do instead**, and that is worth writing down because six integration
binaries do have one (`tests/quota.rs`, `tests/disk.rs`, `tests/preflight.rs`, `tests/doctor.rs`, `tests/uninstall.rs`,
`tests/serve_cli.rs`). There, nothing else in the binary forks, so one mutex covers every writer of an executable. The
library binary is the opposite — the writers are the rest of the crate's tests, and the descriptor a foreign `fork`
inherited is the whole mechanism — so a seventh lock would cover only its own holders. **And the tests keep writing an
executable and running it**: a recorder in process would not be a child, and what they assert is what a **child** is
given.

Measured: `update::tests::a_stand_in_another_process_is_writing_is_spawned_once_the_writer_is_gone` holds a write
descriptor on the stand-in from a child that names the moment it is open, spawns the version question on a thread, and
closes the writer a fifth of the way into the retry's half second — so the child that has to act on that EOF has the
other four fifths to be scheduled in — and the answer is the version below the floor, which a spawn that was never
retried cannot produce. **That test is a timed measurement in both directions**, and saying so is the half nobody enjoys
writing: with `BUSY_ATTEMPTS = 0` it failed when this change was measured, and that failure — one measurement, not a
property of the test — is the retry's proof; and on a machine that does not schedule the asking thread inside those
hundred milliseconds, the first spawn lands after the close and the test passes without the retry ever being asked for.
The rate is not this module's invention either: `tests/preflight.rs` measured it, at roughly 3 runs in 40 before that
binary's lock, and the two other binaries that mention the number (`tests/disk.rs`, `tests/quota.rs`) cite that
measurement rather than making one.

**Amended by ADR-0170:** `output_of` is no longer where the retry lives. It and `config edit`'s one `$EDITOR` spawn both
go through `crate::busy::asking_again`, whose module header carries the reasoning above — the errno, the twenty beats of
twenty-five milliseconds, the counted bound, and that a spawn handed a transient errno ran nothing to measure twice.
The editor is the second caller because an operator's `$EDITOR` can be a file another process is rewriting at the moment
it is spawned; what a promotion's sentences say, and what the four ways of not measuring a version answer, are unchanged.
**The const the record above names is `busy::ATTEMPTS` now:** it moved out of `update.rs` with the retry, so the
reproduction recipe above is that const set to zero.

## D3 — The banner is waited for by the clock, and "printed nothing" is its own sentence

`start_serve` and `start_peer` waited `for _ in $(seq 1 200); … sleep 0.05`, i.e. **ten seconds if the loop's own
forks were free, and the machine's process latency times 200 in fact**: every iteration forks `grep` and `kill -0`, so
the budget a boot is actually given is a number nobody wrote and nobody can predict from the script. `case_reconcile_orphans`'s restart after
a `kill -9`, with a Docker backend under a daemon busy with other cases' images, came up short against it.

So one duration, `BANNER_WAIT = 30`, is read from bash's `SECONDS` (whole seconds, so the wait can fall up to a second
short of the number and never past it), and `wait_for_banner` is the one wait every boot whose banner the gate reads
uses: `start_serve`, `start_peer`, and the two cases that boot a machine of their own instead of through those helpers —
`case_doctor_full`, whose 600 iterations were this half-minute counted, and `case_status`, whose 400 were twenty
seconds counted. Thirty seconds is `case_doctor_full`'s patience for the container probe a Docker boot runs before its banner,
so the number is read from one place now instead of written twice. `scripts/check-static.sh` is a script a builder also
runs on its own, with no access to this helper, so it carries this number and its own two sentences rather than a count.
**What is still counted is counted deliberately, and none of it is a banner**: the `wait_for_idle*` and `wait_for_gone`
family polls for something already there to be gone, each with its own measured patience, and none of them was this red.

**And the four ways a boot can end get four sentences, because they are four facts.** A boot that printed **nothing at
all** never reached its first line: `serve` prints its four header lines (`log`, `holosmith`, `config`, `data_root`)
only after the pre-flight (`docker`, `git`, the disk), the backend and the self-test a Docker boot runs, so what it is in
is one of those, or it has exited — and the sentence says which. A boot that printed lines and no banner got past some
of that and stopped somewhere else, and its sentence quotes the lines it did print. Reading the first as "serve printed
no control_listen line: " with an empty capture is a claim about the tree where the machine was only busy saying nothing
yet, which is what run 2 recorded.

**Amended by ADR-0168:** the four header lines are printed **before** the pre-flight now, so an empty capture is a boot
that did not get past reading its config and creating its data root, and the "printed lines" arm names the last line it
printed and the step that follows it. The paragraph above is what was decided here and what the sentences then meant;
what a red line is, and that a flake is fixed where it happened, is unchanged.

**No sentence claims more than the helper measured**, which is what four arms are for. The two a wait by the clock
produces say `within ${BANNER_WAIT}s`, because the clock is what those measured — a boot that printed its lines and
exited in 80 ms is not reported as one that sat out thirty seconds. A boot this shell found gone gets its own two arms,
and those carry the status `wait` just reaped. And "not gone" is `kill -0`'s answer and nothing beyond it: a zombie
this shell has not reaped answers it too, so the arm for a boot that printed nothing says it **has not exited as far as
this shell can see** and never that it is running.

**The helper asks for both of the lines it is about to be read for** — `control_listen` **and** `control_origin` — and
not just the first. They are two `eprintln!`s, so a boot preempted between them had the first line present and the
second absent, which made the read that followed a check racing a write rather than a check of the banner: this ADR's own
class of defect, inside this ADR's own fix. Waiting for both is also what leaves one content check per boot instead of
two — `serve` writes `control_listen <socket address>` and never an empty one, so the re-worded "names no address"
sentence had become a check nothing could reach, and this gate deletes those (`stop_peer`'s comment says why). What is
left is the origin's, whose sentence says what it measures: the origin the guard compares is there to compare.

**The cost is stated rather than hidden:** a boot that is genuinely stuck now costs 30 s rather than 10 before the red.
A claim made twenty seconds later is worth more than a claim made too early, and the sentences say which claim each
one is.

## D4 — A refused dial is not a port this process just freed

`tests/forward.rs`'s `a_peer_that_is_gone_is_a_bad_gateway_with_its_name_in_the_sentence` dialled a port it had bound
and closed, and expected the refusal. A closed ephemeral port goes back to the machine's pool — measured on this host:
one `bind(…, 0)` in twenty thousand is handed a port another socket just released — so the dial could land on a listener
that is not the peer: another test's stand-in in the same binary, a gate case's python server, a published container
port. That is one defect with two faces, and it explains run 3's pair better than two do: the refusal is not the
process's to give, and **a stand-in that a stranger dials records a request its own test then asserts on** — which is
exactly a test reporting that a forwarded head "lost the client's own encoding" it had never carried. Nothing in the
four runs' logs settles whether run 3 was this collision; the class it belongs to is the same.

The fix is an address nothing can ever be listening on: **port 0 as the destination**. `bind` reads `0` as "choose one
for me", so no listener can hold it, and the dial is refused by construction (measured: `ECONNREFUSED`) on any machine
at any load. Whatever the hub does with that refusal is the test's subject; what the machine does with the port is no
longer part of it.

**Refused: accepting both a `502` and a clean refusal.** That is a tolerated list wearing a test's clothes, and it would
have left the second failure — the stand-in asserting on a stranger's request — exactly where it was.

## D5 — What is measured where, and what is not

- **`cargo test --lib`**: the 25 `--lib` tests whose path contains `update` (12 in `update::tests`, 13 in
  `http::update::tests`), the new one among them — and, once, the same test with `BUSY_ATTEMPTS = 0` failing, which is
  D2's proof of the retry and not a property the test always has.
- **`cargo test --test forward`**: 10 consecutive runs green after D4, and `a_peer_that_is_gone…` alone.
- **`cargo test --test update_api`**: the eight API-level tests of a press, which run `start`'s sentences over HTTP
  through the same stand-ins — named with `--lib`'s 673 and `forward`'s 12 in the one `scripts/gate-quick.sh` run this
  change was measured by.
- **`scripts/verify.sh`**: only a full run measures `wait_for_banner` in situ — `case_reconcile_orphans`'s restart is
  the arm that hit it, `case_doctor_full`'s and `case_status`'s boots go through it too now, and no cheaper gate boots
  the artifact. The helper was driven by hand, extracted from the script and sourced, against each of its five endings
  (a banner; `control_listen` without `control_origin` and the boot alive; nothing at all and alive; nothing at all and
  exited 7; lines and exited 3), and against `target/debug/holosmith` itself in a healthy stub boot — where the two
  lines were read back from a real banner — and in a configuration whose pre-flight refuses and exits.
- **Not measured by anything, and deliberately not claimed**: whether run 1's, 2's and 3's reds were the only
  instances, and whether run 3's pair was one collision. What this ADR settles is that each site now measures something
  the machine cannot change under it, and that no verdict was bought with a retry of a measurement or a list of
  tolerated failures.

`docs/gate.md` needs no change: it records what a boot costs, and the new number is a bound rather than a measurement.
