# A refused promotion names the case that failed

Four presses on one machine on 2026-12-10 were refused at the gate, and all four reports carried the same `detail`:

```text
the gate ran and the tree failed it (exit 1), so nothing was promoted: nothing was asked of
the machine — no smoke run, no drain, nothing switched. Its `FAIL` line and the rest of what
it printed are this run's log
```

The only place the fact existed was the log. For the 09:12 press that file was
`<data>/update.log`, **14 688 lines**, and the line that mattered was 14 685:

```text
== quick ==
FAIL case_gate_quick/real/exit
     expected '0', got '1'
```

So a red press read on a phone — the one device this screen exists for — cost a log download and a search, and it usually
ended with an agent launched outside Holosmith to work out what broke. `gate_verdict` could not name the case by
construction rather than by omission: its exit-1 sentence was composed and never quoted a child.

## D1 — `gate.failure`: one line of the gate's own output, and the report's only line quoted from the gate

The report's `gate` object gains `failure`, a string or `null`. It is the gate's red line:

- the last `FAIL <case>/<assertion>` line with the indented detail under it, joined by one space — `scripts/verify.sh`'s
  `fail` writes the assertion at column 0 and its `expected`/`got` sentence five columns in;
- or, when the log's red line is a test's rather than an assertion's, the **first** `panicked at` line of the **last**
  `---- <test> stdout ----` block: the last block is the one nearest the gate's death, so it is the failure that
  stopped the run, and the first panic inside it is the one that names its test and its line rather than whatever the
  block printed after;
- `null` when the gate printed neither — every verified gate, and every refusal that stopped before a case ran.

Three shapes of red line are therefore **not** carried. A red gate log can say `error: test failed` with no block
around it, it can be a compile error, and it can be an `UNREACHABLE <case>` line, and none of those names a case or a
test: the field stays `null` and the refusal keeps the sentence that points at the log. That is narrower than the
ticket's "the log's own last red line", on purpose — a line that is not a fact about the tree reads like an answer and
searches for none.

**A `FAIL ` line wins when the log holds both**, because it is the gate's own last word on which assertion failed and it
is printed after the test output it summarizes. The panicked-at arm is what a gate that printed no `FAIL ` line still
says. The cost of that order is stated rather than hidden: a `cargo test` failure inside a phase reaches the log with
both shapes, and `scripts/verify.sh`'s own summary of it is `FAIL <phase>/failed … exited non-zero`, which names the
phase rather than the test. The field is then less specific than the panic above it — and it is still the gate's own
answer about where the run stopped, which is what a reader acts on.

**This is the one string in the report that came out of the gate.** The script's header used to promise the opposite, on
the grounds that a child's output is the most likely place for a quote, a backslash or a newline and that the log
already answers it. One escaped line is a bounded exception: `json_string` flattens its breaks, because a field the
report and the screen draw as one line should be one line, and the log keeps the two-line shape for a reader who wants
it. `detail` is still the script's own sentence and never a tail, and everything else the gate printed stays in the log.

**Amended by ADR-0178:** the report also quotes the gate's `SKIP ` lines as `gate.skipped`; `failure` is still the one
*red* line quoted from the gate.

## D2 — the refusal's sentence quotes it

`gate_verdict`'s exit-1 sentence keeps the half the screenshot had — *nothing was asked of the machine — no smoke run, no
drain, nothing switched* — and replaces the half that sent the reader to the log:

```text
the gate ran and the tree failed it (exit 1), so nothing was promoted: nothing was asked of the machine — no smoke run,
no drain, nothing switched. The gate's own line is: FAIL case_gate_quick/real/exit expected '0', got '1'
```

A gate that exited 1 having printed no recognisable line keeps the old sentence, because there is nothing to quote and
the pointer is then the honest answer. `detail` is what a phone polls, what `deploy.sh`'s own `deploy: gate: failed`
line carries, and what `curl /api/update` shows, so the quote belongs there and not only in `gate.failure`.

## D3 — the screen draws it first, and a report without one draws what it drew before

`web/src/service.ts`'s `Report` declared nothing of `gate` and said why: the gate's lines were the log's. That is no
longer true of this one, so the type declares `gate.failure` and nothing else of the object — the rest is still the
file's business.

**Amended by ADR-0175 D1:** the type also declares `gate.repair`, the refusal's class and what re-runs it, for the
same reason `gate.failure` is there — it is a field the screen acts on. The rest of the object is still the file's
business, and a report an older release's job wrote draws no block.

`detailBlockText` composes the block in one place, top to bottom: the gate's failing line, the run's sentence, and — for
a failure that names one — the log's path. `main.ts` still draws one text node and needed no change. A `null` or blank
failure is dropped before the join, so the block a report without one draws is byte-identical to the one it drew before
this field existed, and never gains an empty first line.

The failing line is drawn **twice** on purpose, once as the block's first line and once as the last clause of the
sentence under it: `detail` is what a reader outside the app sees — `curl /api/update`, or the `deploy: gate: failed`
line in `deploy.log`, neither of which draws a block — and the block is what the phone draws, so the line is written
where each of those readers looks for it.

## D4 — what is measured where

- **`case_deploy_with_gate`** (`scripts/verify.sh`) drives one stand-in gate through its statuses and now through three
  bodies: an assertion's line with the detail under it, a log of two test blocks whose field has to be the last
  block's first panic, and a log holding both — a block's panic and then a `FAIL ` line with its detail — whose field
  has to be the `FAIL ` line, which is what measures the precedence above instead of asserting it. All three assert the
  field, that the run's `detail` quotes the line it carries, the drain, `current` and the phase list; the first two also
  assert the `refused (exit 1)` word and grep the refusal's output for the half about the machine, and the first for the
  quoted line the run prints. The green arm's report is the control with `failure: null`, and the exit-1 arm of the
  status table is the control for a gate that printed no red line.
- **`npm test`** (`web/test/service.test.ts`) is the only gate that can see the block: the three-line composition, the
  `null` and blank arms drawing the old block unchanged, and a failure that is not a gate's refusal.
- **`tests/update_api.rs`** writes a report and asserts the field comes back out of `GET /api/update`: the route relays
  the file's object, and a value in this field is what says so — a dropped `null` and a written one answer the same.
- **Not measured by anything cheap**: this field's own extraction over a real 14 000-line gate log. Only a full
  `scripts/verify.sh` run measures the arms above, and the byte-for-byte shape of a real gate's output is the wrapper's
  business — which is why the stand-in prints the three shapes and not a recording of one.
