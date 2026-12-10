# The worker gate's contract case stands in for cargo

`scripts/gate-quick.sh`'s phases are `fmt`, `clippy`, `web` when `web/dist` is present, `lib` and then each named test
binary, and the arm of `case_gate_quick` that runs it end to end ran `scripts/gate-quick.sh config_cli` against all of
them. That made a full `scripts/verify.sh` run `cargo test --lib` **twice**: once in its own `test` phase, and once
inside a case whose subject is a shell script's phase order. The arm's own comment stated the subject — *the phases are
named in the output and the footer counts one binary of `total`* — and the suite was never part of it.

Both known flake sites refused a promotion through that doubling:

```text
FAIL case_gate_quick/real/exit
     expected '0', got '1'
```

with the inner run's `error: test failed, to rerun pass --lib` above it. `update::tests`'
`one_start_is_a_transient_unit_writing_to_the_data_roots_log` reached the gate's own `test` phase and this arm;
`tests/config_cli.rs`'s `edit_reports_a_non_zero_editor_exit_as_its_own_failure` — the `Text file busy` errno ADR-0170
gave one retry spelling to — reached this arm alone. Neither is a fact about `scripts/gate-quick.sh`, and a case about a
script's contract should not be able to refuse a promotion because of a race in the suite the script happens to run.

## D1 — The arm's subject is the script, and the engine is stood in for

`case_gate_quick`'s end-to-end arm writes a second `cargo` into a directory of its own and puts that directory first on
`PATH` for one real invocation of `scripts/gate-quick.sh config_cli`. The script is the thing under test and runs unchanged:
its `--list`, its refusals, its toolchain check, its crate-set preflight and its phase list are the same code. What is
stood in for is what a phase spawns.

The stand-in answers for the pinned compiler, so the arm is an ordinary run and not one behind
`GATE_QUICK_ALLOW_TOOLCHAIN=1`, and it appends every argv it is asked for to a file before it answers. The arm asserts
that file:

| Line | Who asked |
| --- | --- |
| `--version` | the toolchain check, before any phase |
| `fmt --check` | the `fmt` phase |
| `clippy --all-targets -- -D warnings` | the `clippy` phase |
| `test --lib` | the `lib` phase, in either spelling — `env HOLOSMITH_REQUIRE_WEB=1 cargo test --lib` reaches the engine as `test --lib` too |
| `test --test config_cli` | the named binary, through `timeout "$timeout_s" cargo test --test config_cli` |

`web` is absent from the record because `scripts/build-web.sh` spawns no cargo; the phase is still asserted, by its
label and by its order above `ok lib:`, in both of its spellings.

**The stand-in is strict.** Anything outside those five is written to the record and answered **1**, so a phase added to
`scripts/gate-quick.sh` that asks cargo a new question is a red line in this arm rather than a phase it never noticed.
The record is asserted before the exit status for that reason: the argv that is not in the five names itself, where the
status alone would say only that the run was not green. `test result: ok` blocks are printed so the run reads like a
cargo run's; they count nothing, and the stand-in runs no test at all.

## D2 — What was refused

- **A flag on `scripts/gate-quick.sh` naming the phases to run.** A product flag added for the gate's own convenience is
  the shape this tree's scripts resist, it would need its own case, and it would leave the same arm measuring a run the
  script no longer performs by default. The script stays the thing under test, and the engine is what moved.
- **Dropping the arm.** The footer and the phase order are the worker gate's whole contract with the parent, and nothing
  else measures either. An arm removed to dodge a flake is a contract with no measurement behind it.

## D3 — What the arm does and does not measure

- **It measures**: the run's exit status, the four phase labels that never depend on the tree's shape, the `web` phase
  above the `lib` phase in both spellings, the footer's `1 of <total> test binaries run` with its not-proven sentence,
  and the five argvs above, in that order.
- **It does not measure the suite**, and cannot: `cargo test --lib`'s answer is the gate's `test` phase's business, and a
  case is not a run of the gate it is a phase of. A change that breaks a unit test is red there, once, which is where a
  flake in the suite is answered (ADR-0165).
- **It does not measure "one `cargo test --lib` per full run" directly.** `scripts/verify.sh` keeps no log of its own
  output — its summary site says so — so there is no log for a case to grep, and a case that invented one would be
  measuring its own file. What the run does measure is the half it can: no case reaches real cargo for a test run, and
  this arm's record is that claim for the one case that used to. The gate's own `test` phase is then the run's only real
  `cargo test --lib`, which the phase's own `ok test: cargo test` line records.

## D4 — What moved with it

`docs/gate.md`'s `quick` row said *one real run of it* and carried 14 s, which was the recorded run's figure for the
version of the case that ran the suite. The run is real and its engine is a stand-in, so the row says both, and the
time the arm no longer spends — `fmt`, `clippy`, the lib suite and `config_cli` — went with it: under a second,
measured by hand on this host with the arm's own lines over stand-in helpers and **not** by the run the table records,
because the gate prints no timings of its own, so a figure exists only where someone took one by hand. What the row
still spends is the `scripts/build-web.sh` each of the two runs that reach the phases makes. ADR-0170
describes this arm as the case that runs `scripts/gate-quick.sh config_cli` for real, which was true of the tree it was
written in; its amendment line records that the case no longer reaches the suite, so the red run it narrates is history
rather than a shape the case can still be red in.
