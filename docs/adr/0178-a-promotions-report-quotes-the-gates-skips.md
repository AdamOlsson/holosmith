# A promotion's report quotes the gate's skips

A promotion's report carries the gate's endings as values. `gate.failure` is the gate's red line verbatim (ADR-0166) and
`gate.repair` is the class and the commands that re-run it (ADR-0175, ADR-0177) — both quoted from the gate's own output
because the log they came out of is fourteen thousand lines of a refusal and nothing in the app.

**Amends ADR-0166 D1**: the report now quotes a second kind of line from the gate, its `SKIP ` lines, and `failure`
stays the one *red* line it quotes.

The one ending that stayed a number is the one where the gate says it measured nothing: `gate.skips`, and the clause the
phase line and a refusal's sentence carry, `, 1 SKIP (a line the gate measured nothing for)`. `phase_gate`'s loop already
reads every line the gate prints — `SKIP ` increments a count, `FAIL ` is kept verbatim, everything else is dropped — so
which case skipped, and why, is a fact that loop held and threw away. A session's gate skips these 26 by design (ADR-0171
D3), and a project whose image carries less skips more, so a refusal read on a phone could say only how many.

## D1 — The lines are quoted beside the count, and the count stays

`gate` gains one field, `skipped`: the `SKIP …` lines, verbatim and in the order the gate printed them, `[]` when there
are none. It is the same rule `gate.failure` follows — quote the line rather than describe it — and the same loop that
counts them keeps them, so nothing new reads the log:

```json
{"command": "…/scripts/verify-in-container.sh", "image": "…", "exit_code": 1, "ending": "refused",
 "skips": 2, "skipped": ["SKIP case_container_mounts: no Docker daemon answers here, so a mount was never reconciled",
 "SKIP case_terminal_pane: no python3 to speak the pane's WebSocket with"], "failure": "…", "repair": {…}}
```

`skips` is unchanged, and stays the field it is: it is what the sentence's clause is composed from, it is what a client
that parses no array reads, and two spellings of one fact are what a report of this shape already does everywhere else
(`failure` beside the sentence that quotes it). A marker rule is measured where it already was: `SKIP ` at column 0 is a
line, an indented one and `SKIPPED:` are not, so the list holds exactly the lines the count was made of.

Nothing else moves. `detail` is byte for byte the sentence it was, `gate.failure` and `gate.repair` are untouched, and a
report a previous release's job wrote has no such field at all — which is why the app treats it as optional.

## D2 — The app draws them, and only when there are any

`Report.gate` gains `skipped?: string[] | null`, optional for the reason `since` and `repair` are: a report an older
job wrote carries none, and a page that required it would draw nothing for that report.

`detailBlockText` draws the lines verbatim and in the gate's order, as one part of the composition it already is, and
drops an entry that is blank so a ragged list draws what it has. **Their place in the block is decided here**: after
`gate.failure` and before the run's `detail` sentence, with the log's path and the repair block still under both — the
block draws the gate's own words first, because they answer the reader's first question and are the two things the gate
said in its own voice, and the run's sentence after them, which is the run talking about itself.

The empty shapes produce exactly the bytes the block produced before this field existed: no field, `null`, and `[]` are
one answer — no line. So a verified promotion that skipped nothing draws what it drew, and that is the whole reason the
lines are a part of the composition rather than a block of their own.

## What measures it

- `case_deploy_with_gate` declares `gate.skipped` on every arm whose report has a gate: the two column-0 lines
  `read_report.py` renders in order, and its two decoys — the indented `SKIP` and the `SKIPPED:` word — asserted **by
  their absence**, which is the same marker rule the count is held to. The green arm is the one gate the fixture can
  withhold those lines from, so it is where the file's `[]` is measured; the stale-`dist` promotion keeps the two lines
  on a **verified** ending, so a verified run's list is measured too and the `[]` is not bought with it.
- `case_web_update` prints one `SKIP ` line from the green gate the two promotion arms already run and asserts through
  `GET /api/update` that the array came back as a value — not a `null` the route dropped — with `skips` 1 beside it, and
  that the run's own gate line still carries its skip clause byte for byte.
- `crates/holosmith/tests/update_api.rs` writes the field into the job's report and asserts the `GET` relays it; the
  route relays the file's bytes through `serde_json`'s `Value`, so no production code changed for it.
- `npm test` covers the non-empty block, the order against `failure`, `[]`, `null`, a report without the field, and the
  blank and `null` entries a hand-written file could carry — the only layer that can see the block, because the gate
  keeps a browser out of `scripts/verify.sh`.

## Consequences

- A refusal read on a phone names the cases that measured nothing, and the log stops being the only place they are.
- The report's `gate` object gains a key, and the two places that spell the object's field set moved with it:
  `read_report.py`'s `gate.keys` line, which `case_deploy_with_gate` compares against the seven keys plus this one, and
  `update_api.rs`'s job fixture, which now writes the list as a value.
- `docs/gate.md`'s promotion section states the pair, and the glossary's **Deploy report** entry lists the field, because
  it is one of the keys a reader of a report meets.
