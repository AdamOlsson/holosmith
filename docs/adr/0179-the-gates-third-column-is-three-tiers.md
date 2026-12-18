# The gate's third column is three tiers, and a daemon case names its fact

> **Amended by ADR-0200.** A `daemon` or `network` tier says the case needs an answering Docker daemon; a host or a
> Sysbox session's inner daemon can measure it, while a daemon-free session skips it.

ADR-0177 gave `scripts/verify.sh --list` a third column and gave it two words: `host` for a case whose subject is a
container, a session network, an image or a machine deployed in one, and `session` for every other case. The words
answer **who can measure a case**, and that was the fact a refusal's reader needed. Two things were missing from them.

The first is that a third answer exists in the tree and had no name. Three of them build an image through
`run_build`, which is the one code path that can end with **4** and `UNREACHABLE <case>` when the pinned source a build
fetches does not answer (ADR-0111, ADR-0167) — so "needs a daemon" says too little about them: they also need the
internet, and a machine with a daemon and no route measures nothing. `case_gate_summary` already asserts that every
`image build` in the script is `run_build`'s or a marked direct read, so the distinction existed as a code shape and not
as a word.

The second is a misreading the words invited. `host` and `session` are *places*, and a reader arriving from another
project's test suite reads a two-word column as a level — unit, integration, system — which is the axis this column is
not. A case's level is a property of its subject; its tier is a property of what the machine has to carry.

## D1 — Three words: `sandbox`, `daemon`, `network`

- **`sandbox`** needs no Docker daemon, so a session's container and a CI runner can measure it. It may still need
  `python3`, `git`, `openssl` or a socket, which are the image's business and print their own `SKIP`.
- **`daemon`** needs a reachable Docker daemon, because its subject is a container, a session network, an image or a
  machine deployed in one. These are ADR-0171 D3's, 20 of them since ADR-0188 moved six down.
- **`network`** is a `daemon` case whose measurement builds an image through `run_build`, so the source that build
  fetches has to answer. **`network` implies `daemon`**, which is why it is a refinement and not a fourth shape.

The gate answers it and nothing else does: `--list` prints it, `scripts/deploy.sh` reads the column into the report, and
the report carries **the gate's own word** rather than a normalised one — the three words are the answer to one
question, and a second spelling for the report would be a second thing to keep true. Two readers were widened for it
and neither guesses: `web/src/service.ts`'s `hostTier` draws the wrapper's command for `daemon` and `network` alike, and
`scripts/deploy.sh` reads `network` as the strongest answer a phase can have. The words ADR-0177 printed, `session` and
`host`, are **read as the same answers** — a promotion writes its report with the candidate tree's script while the
running release's app draws it, so the older names meet the newer reader on the machine that upgrades.

## D2 — `network` is derived from the call, not guessed

`network_cases` beside `daemon_cases` is the declaration, and `case_gate_selection` holds it to the script's own bytes:
a `network` name is a `daemon_cases` name whose body calls `run_build` on its own name, and a body that calls it must be
listed. Both directions, the discipline `daemon_cases` already had — so a case that gains or loses its build without the
declaration moving is red, and the three words cannot drift into a hand-maintained tally of names.

## D3 — A daemon-tier case names the fact only a real daemon can show

Each `daemon` and `network` case carries one line in its body:

```text
# daemon-only: the three recipes' layers, and the pinned source each build fetches
```

and `case_gate_selection` asserts the set in both directions: the cases carrying exactly one such line are the `daemon`
and `network` ones, no case carries two, and a `sandbox` case carries none — so a case that moves down cannot leave its
reason behind. The line is what makes *can this move?* a question with an answer rather than an audit, and it is the
barrier against a case being tiered by accident: a case that cannot name a fact a fake would miss is a case that never
needed the daemon.

## D4 — The tier is a ceiling, not a backlog

The `daemon` tier is not expected to reach zero. A fake faithful enough to carry `case_container_mounts`,
`case_network_selftest` or `case_terminal_pane` would be a second Docker, and the product's central claim — isolation is
topology (ADR-0044) — is measured by a real daemon or not at all. So moving a case down is permitted exactly when its
`# daemon-only:` fact can be stated about a fake honestly; the six bookkeeping-shaped cases were the first candidates and
their work was its own ticket, not this decision's. This ADR moved **no** case: those 26 kept their tier, and `case_smoke`
stays `sandbox` — it is the near miss `case_gate_selection`'s guard window exists to keep out. **ADR-0188 is that
ticket, and it moved all six**: a stand-in for the `docker` CLI answers the calls a case's subject makes, and where a
case's subject is a *row*, the column a launch would have written is one a case can write and an ordered pass can then
measure — so only a fact that needs a container to *run* keeps the tier, and `case_disk_quota`'s row, which the first
round thought was such a fact, is not one.

## D5 — What this is not

It is not a level. `unit`, `integration`, `system` name a case's subject and scope; the tier names what the machine must
carry. `sandbox` is not "the unit tests" — `cargo test --lib` is not in `--list` at all, and the 675 tests in it are a
mix of unit and in-process component tests. A vocabulary that named them one level would be false about most of them;
naming where each can run is true of every one.

It is not the run's shape either. Worker, proof and promotion are **suite profiles** — `docs/gate.md` said "three tiers"
over a two-row table and meant those; its heading and table now say so, and the counts it carried for the lib and the
integration binaries (792, 71) are corrected to the tree's own (675, 61) — a number in prose is a number that drifts.
