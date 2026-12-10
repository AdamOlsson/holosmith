# One retry spelling, two callers

A full `scripts/verify.sh` run went red inside `case_gate_quick` — the case that runs `scripts/gate-quick.sh config_cli`
for real — on a test the change under review had not touched:

```text
---- edit_reports_a_non_zero_editor_exit_as_its_own_failure stdout ----
thread 'edit_reports_a_non_zero_editor_exit_as_its_own_failure' panicked at crates/holosmith/tests/config_cli.rs:550:9:
assertion `left == right` failed
  left: "holosmith: config edit: cannot run /tmp/holosmith-edit-exit-code-1379220/editor.sh: Text file busy (os error 26)\n"
 right: "holosmith: config edit: editor exited with status 7\n"
```

`gate-quick: config_cli failed (cargo test --test config_cli exited 101) - the tree is not proven`, and the gate stopped
at `case_gate_quick/real/exit`. Three direct re-runs of `cargo test --test config_cli` and the next full gate were green,
so nothing about the tree was wrong: the test writes `editor.sh`, makes it executable, and a sibling test thread's `fork`
in the same binary copies the write descriptor in the microseconds before `std::fs` closes it, so the product's
`exec` of `$EDITOR` is refused with an errno no editor caused.

**Amended by ADR-0172:** the case still runs `scripts/gate-quick.sh config_cli`, and it no longer runs the suite behind
it — its phases are the script's own and its `cargo` is a stand-in that records what each phase asked it. So the red run
above is history rather than a shape this case can still be red in, and the arm is the fast half of the worker gate's
contract instead of its slowest.

ADR-0165 D2 had already answered exactly this errno, for exactly this reason, inside `update.rs`: `output_of` asks one
spawn again while the kernel answers `ETXTBSY`, twenty-five milliseconds apart, at most twenty times. That helper was
private to the module whose tests happened to hit it first, so the second site — `config edit`'s one `$EDITOR` spawn —
still had the kernel's answer to give.

## D1 — One spelling: `crate::busy::asking_again`

The retry moves out of `update.rs` into `crates/holosmith/src/busy.rs`, whose module header carries ADR-0165 D2's
reasoning — that this is not a retried measurement, why the window is one `fork`→`exec` and not a child's lifetime
(`std::fs` opens `O_CLOEXEC`), why the bound is counted rather than open-ended, and why a lock among a binary's tests
would not do instead — and the two consts move with it. `asking_again` takes one closure, asks it again only on
`raw_os_error() == Some(libc::ETXTBSY)`, and returns the first answer that is not that errno:

| Caller | The spawn | What it is given back |
| -- | -- | -- |
| `update::output_of` | `Command::output()` | a manager's whole answer: argv's status and both streams |
| `Editor::run` | `Command::status()` | the editor's exit code, on a child that inherits this process's terminal |

The two differ in the call and not in the retry, which is why the closure is the seam: a helper that only took a
`&mut Command` and called `output()` would give `config edit` a child whose stdout is a pipe, and an editor needs the tty.
`update::output_of` becomes one line through the helper and keeps its own doc comment, pointing at the module for the
why; nothing about a promotion's sentences changed.

## D2 — The editor arm is the product's, not the test's

**An operator's `$EDITOR` can be a file another process is rewriting at the moment it is spawned** — a package manager
mid-install, a wrapper script being saved, an editor's own launcher being replaced — and there the first `exec` would
report `cannot run … Text file busy (os error 26)` for a program that is about to be perfectly runnable. So the site is
the product's, and what the test below measures is a real machine's behaviour rather than a shape arranged to fail.

**What did not change: the sentence for an editor that cannot be run at all.** `holosmith: config edit: cannot run
<program>: <source>` is still `EditorError::Spawn`'s display, and a `$VISUAL`/`$EDITOR` that is genuinely missing still
fails with `No such file or directory (os error 2)` at once — the retry names one errno and no other, so nothing but
`ETXTBSY` is waited out. `tests/config_cli.rs`'s `edit_reports_an_editor_it_cannot_run` pins the sentence.

**Refused: a lock in `tests/config_cli.rs`.** Six integration binaries take one over their writers of an executable
(`tests/quota.rs`, `tests/disk.rs`, `tests/preflight.rs`, `tests/doctor.rs`, `tests/uninstall.rs`, `tests/serve_cli.rs`)
and this one would cover only its own holders: the descriptor that refuses the `exec` belongs to a thread of another
test in the same binary, one that is spawning `holosmith` while the editor is being written, and a mutex none of those
threads takes is a mutex over nothing. **Also refused: an `exec`-free stand-in for the test.** An editor that is not a
child is not the thing the product runs, and the question here is what the product does with a child's refusal.

## D3 — What is measured, and what the measurement cannot say

- **`tests/config_cli.rs`'s `edit_spawns_an_editor_another_process_held_open_when_it_started`.** A child of the test
  opens the editor script for writing and prints the moment it has, a thread runs `holosmith config edit` against it, and
  the test closes the writer a fifth of the way into the retry's half second, so the spawn that has to act on the close
  has the other four fifths to be scheduled in. The assertion is the editor's own answer —
  `holosmith: config edit: editor exited with status 7` — and not the `cannot run` sentence, which a spawn that was never
  asked again cannot turn into a success.
- **With the retry disabled, that test failed**, and with the sentence this ADR opens with: `cargo test --test config_cli
  edit_spawns_an_editor` with the attempts set to zero answered `cannot run …/editor.sh: Text file busy (os error 26)`
  where the editor's status 7 belongs. One measurement, not a property of the test.
- **With the retry in place: twenty consecutive `cargo test --test config_cli` runs green**, with the binary those runs
  execute looping beside them as the load — forty more runs of the same 22 tests, back to back, so the runs that were
  asserted on were never the only children on the machine.
- **`scripts/gate-quick.sh config_cli`**: green, twice — the second run after a comment-only edit to `update.rs`, and
  `update_api`'s eight tests green beside it. That is the arm that reddened. ADR-0165 D5's split holds: `case_gate_quick`
  under a full `scripts/verify.sh` is the parent's run. ADR-0172 has since taken the suite out of that case, so what a
  full run measures here is the script's phases and footer and not this binary's 22 tests — those are measured where
  they were run above.
- **What the measurement cannot say**: that it exercised the retry on a given machine. It is a timed shape in both
  directions, as ADR-0165 D2 says of its own: a machine that does not schedule the asking thread inside those hundred
  milliseconds lets the first spawn land after the close, and the test passes without the retry ever being asked for.
  Nor do twenty green runs prove a 1-in-some-hundreds race gone — they show the site's mechanism is answered, and the
  load-bearing evidence is the disabled-retry failure.

`docs/gate.md` needs no change: no case's cost moved — the retry sleeps only while the kernel answers `ETXTBSY`, which
no spawn of a program nothing is writing ever does.

ADR-0165 D2 carries the amendment line for this one. What it decided there is untouched — the errno, the bound, the
reason, and that a spawn handed a transient errno ran nothing to measure twice; what changed is that the helper is no
longer `update.rs`'s private answer, so a second caller whose program another process may be rewriting reaches one
spelling for one idea.
