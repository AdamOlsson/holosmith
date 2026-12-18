# A selected run is a smaller run, and its line says so

> **Amended by ADR-0200.** A Sysbox session with an answering inner daemon takes the full-gate selected shape
> (`verify: <n> assertions over <k> of <m> cases, ok`); only a daemon-free session keeps the sentence without `ok`.

`scripts/verify.sh` was every phase and every case or nothing: it took `--keep` and `--no-build` and nothing that
selects. So the cheapest way to learn whether a repair worked was the whole gate — 1149 s on this host, about nineteen
minutes — and a refused promotion cost that twice: once to learn the name of one assertion from a log of fourteen
thousand lines, and again to believe the fix. The deploy script could not print a replay command either, because the
gate had no flag to name.

Selection is two spellings of one fact: `--case <name>`, repeatable, and `--phase <name>`. `--list` prints the
vocabulary as one `<phase> <case>` line per case, so a report, a ticket and a person can all name the same thing. **A
third column was added by ADR-0177** — `<phase> <case> <tier>`, the tier saying whether a session can measure the case
— and nothing else about the list moved: the phase, the name and the refusals are this ADR's. A run
with neither flag runs every phase and every case and its **last line** is unchanged, byte for byte, because it is the
run the project's proof is. The log is not: that run now has a twelfth phase — `== selection ==` and `ok selection:
case_gate_selection` — and its assertion count is the count with that case's assertions in it, which is a cost the proof
accepts for measuring the selection's own contract in milliseconds.

## D1 — The list, and the refusals, exist before the run does

`--list`, the refusal that names what `--case` accepts and the refusal that names the phases all read one list — every
`case_*` function the script defines, less `case_no_cors_header`, which is the sweep the serve phase makes after its
cases — and they answer **before** this run claims a record, sweeps a killed run's children or runs the crate-set
precheck. A name that is not a case is exit 2 with the names, in `scripts/gate-quick.sh`'s shape, for the same reason:
the names are the part a caller does not remember, and looking them up by failing twice is the turn this flag exists to
give back. `--list` with a selection, `--phase` twice, a phase and a case in one run, and a flag whose name is missing are
that same 2.

The serve phase's list moved above the argument loop to make that true. It is the same array, read by four readers —
`--list`, both refusals, the last line's count of cases, and the phase that iterates it — so a new case is one line in
one list and nothing else.

## D2 — A selection reaches the phases its cases belong to

A phase a selection does not reach prints **one line**, `SKIP <phase>: <why>`, in the shape `--no-build` already
used — not a phase mark, so no reader can think it ran. The rule is one per kind of selection:

- a case-shaped selection reaches the phases its cases belong to, plus the two artifact phases (`build`, `embed`) when
  one of them is a serve case, because those cases are facts about `dist/<host-triple>/holosmith` and are worthless
  against an artifact this tree did not build;
- a phase-shaped selection reaches the phase it named and what that phase needs first: `test` reads the app the `web`
  phase built, and `serve` reads the artifact the two artifact phases write.

`fmt` and `clippy` are reached by neither — they are tree-wide, and a case re-run because it failed is not a fact about
the tree's formatting — so a caller who wants them says `--phase fmt`. A selected run's serve phase dispatches the cases
it selected in `serve_cases` order and not in the order the flags were typed: those cases were written as one
sequence, a later one reads what an earlier one left, so **a case alone measures only what it can set up itself**. That
is a property of the cases and not of the selection, it is stated in `docs/gate.md` and in the script's header, and it is
why a refusal's replay names one case.

## D3 — The last line, and what a selected run may never claim

`verify: <n> assertions, ok` is the sentinel `prompts/orchestrate.md` polls and the line `docs/gate.md` records green
runs by. A selected run measured less, so it must not produce that line — the same rule ADR-0171 applied to a session,
one dimension over. Each dimension gets its own clause rather than a fourth sentence, and neither invents a second
spelling of "partially proven":

| The run | Its two last lines |
| --- | --- |
| host, every phase | *(nothing above)* `verify: <n> assertions, ok` |
| host, selected | `verify: <selection> selected <k> of <m> cases, and every phase printed as SKIP above did not run` then `verify: <n> assertions over <k> of <m> cases, ok` |
| session, selected | the same sentence, then `verify: <n> assertions over <k> of <m> cases, <u> checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven` |

The not-run sentence is printed **above** the last line rather than into it, so the last line stays the one counting
line `case_gate_summary` reads with `tail -n 1` and a reader polls; and the two shapes cannot be confused, because
`verify: <n> assertions, ok` is not `verify: <n> assertions over <k> of <m> cases, ok`. `<selection>` is the caller's own
words, so a replay copies it. `<m>` is counted from the list `--list` prints and `<k>` is the cases this run dispatched
— a phase that is one case counts one, and `--phase test` counts none — so neither is a number written down anywhere a
case would have to keep true. A session's selected line keeps the sentence that stops a container's run reading as the
proof and withholds `ok` whatever it selected: a selection never turns that word on.

`gate_summary` and the new `gate_not_run` live in `scripts/gates.sh` beside the two shapes that were already there, so
`case_gate_summary` asserts every sentence by calling the functions rather than by matching their text;
`case_gate_selection` is the new phase that measures the parser, the refusals and three real selected runs, whose cases
are
this gate's own `case_gate_summary` and `case_gate_cleanup` — a filtered run of a case that needs no artifact is
seconds, and the artifact half of the plan is asserted where it is decided, because the case runs inside the run whose
`dist/` those phases write.

## D4 — The refused promotion prints the replay

`scripts/deploy.sh`'s gate phase already records the gate's own red line — `FAIL <case|phase>/<assertion>`, with a test's
panic as the fallback — as the report's `gate.failure`, verbatim (ADR-0166). The refusal's sentence (`detail`, the field
the app's update screen polls) now appends the replay, derived from that same line: its first word is what to name, and
the clause is `cd '<candidate tree>' && scripts/verify-in-container.sh --case <case>` — or `--phase <phase>`, because the
gate's commonest red line is a phase's (`FAIL test/failed cargo test exited non-zero` is `run_phase`'s own spelling, and
`--case test` is a command the gate refuses with exit 2 and a hundred names). The wrapper is what the clause names
because the wrapper is what the promotion ran. Which of the two spellings the word belongs to is the **gate's** answer
and not a list kept in the deploy script: `--list` prints the phase of every case it prints, and the phases that are a
command and no case are the ones the gate's own phase refusal names — both of them answers it gives before a run exists.
A line that names neither gets the sentence that says so instead of an invented name, and a gate that printed no red line
gets nothing, because that sentence already points at the log. `gate.failure` itself is unchanged: it is the gate's line
and not this run's prose.

`scripts/verify-in-container.sh` parses nothing, so the new flags reach the gate through it unchanged; that it stays
true is the point of the wrapper's header naming them rather than its code handling them.
