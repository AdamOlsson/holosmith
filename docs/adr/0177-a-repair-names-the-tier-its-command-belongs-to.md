# A repair names the tier its command belongs to

> **Amended by ADR-0200.** The wrapper remains the host/CI replay spelling, while a Sysbox session with an answering
> inner daemon can run `scripts/verify.sh --case <case>` itself. The tier still names what a case needs (a daemon, not
> a location).

ADR-0175 D1 classifies a refusal by who repairs it, and a **tree fact** is "a session, with the case line and a replay".
The replay it named is one command, composed by `scripts/deploy.sh`'s `gate_replay`:

```text
cd '<candidate tree>' && scripts/verify-in-container.sh --case <case>
```

That is the wrapper, and a session's container has no Docker daemon to run it in — the product deliberately gives it
none (ADR-0105 D6, ADR-0106), and `case_gate_wrapper` measures the refusal that follows: one sentence, exit 2. So the
command a session was handed to start its repair, and the same line the app pasted into a Linear issue
(`web/src/service.ts`'s `issueBlockText`, its `Replay:` line), **exited 2 before it measured anything**. The class was
right and its command was the host's spelling of it.

Two facts were already in the tree and neither was written down where a reader could use them. `scripts/verify.sh
--case <case>` is the gate's own selection — no daemon, and its last line names what it could not measure (ADR-0171,
ADR-0173) — so the tree's spelling of the same case existed and was measured. And whether a case can be measured
without a daemon is the **gate's** answer: it is the `command -v docker` guard each of ADR-0171 D3's case bodies
opens with — that test, the daemon question beside it (`docker info`, or `docker version` where the case asks for the
version) and the `SKIP` they print — which is exactly the fact `deploy.sh` was guessing at by handing every case the
wrapper. What was missing is the one word that ties them together.

**Amends ADR-0175 D1**: the class still says who repairs the refusal, and the object now also says which tier its
command belongs to and carries that tier's command. ADR-0175's other decisions — the four classes, `detail` as the
sentence `curl` and `deploy.log` read, the route relaying the file's bytes — are unchanged.

## D1 — The gate prints the tier, and `deploy.sh` keeps no list

> ADR-0179 amends the words below: the column now prints `sandbox`, `daemon` and `network`, and `host` and `session` are
> the older names of two of them. What this section decides — that the tier is the gate's answer, derived from the case
> bodies in both directions, and read by `scripts/deploy.sh` rather than kept in a list — is unchanged.

`scripts/verify.sh --list` prints `<phase> <case> <tier>`: `host` for a case whose subject is a container, a session
network, an image or a machine deployed in one, and `session` for every other case the script has. They are declared
once, in `daemon_cases` beside `serve_cases`, and `case_gate_selection` holds the declaration to the script's own bytes
in **both** directions: a declared name whose body holds no guard is red, and so is a `serve_cases` entry whose body
holds one and was not declared. The guard is read as one statement rather than as three words somewhere in the body:
the CLI test, the daemon's own question, and the `SKIP` that condition prints are looked for in the window of the
CLI test's `if` and the few lines under it, which is what the two-statement shapes and `case_web_update`'s two-line
skip need and what keeps a case that probes the daemon in one arm and skips for something else in another from reading
`host`. Comments are dropped before the body is read, because the wrapper's case discusses both tests in prose and
skips for neither — and that, two directions against the bytes, is what makes the declaration a measurement of
ADR-0171 D3's table rather than a second copy of it.

`scripts/deploy.sh` reads that third column and keeps nothing of its own: a case's tier is its own line's, and a phase's
is `host` when any case the list credits to it is and `session` when none of them is — so `serve` is a host's. **A
candidate tree too old to print a third column, and a phase the list does not carry (the seven that are a command and no
case, `test` among them), leave the tier `null` rather than a guess.** Guessing `session` there would re-create the
defect on the one machine that has no way to say otherwise, and guessing `host` would tell a session to run a wrapper it
cannot start.

## D2 — Two commands and one word, in the report

`gate.repair` gains exactly two fields and keeps `replay` byte-identical:

```json
{"class": "tree fact", "case": "case_agent_launch", "tier": "host",
 "replay": "cd '/srv/tree' && scripts/verify-in-container.sh --case case_agent_launch",
 "tree_replay": "cd '/srv/tree' && scripts/verify.sh --case case_agent_launch", "verb": null}
```

`replay` stays the wrapper's because that is what the promotion ran and what a host re-runs; `tree_replay` is the gate's
own spelling, `--case` or `--phase` as `gate_replay` decided, and it is `null` for `unattributed` and for the classes
that are not a tree's. `tier` is `session`, `host` or `null`, and `null` is the absence of an answer and not a third
tier. **`detail` does not move**: it is the sentence `curl` and `deploy.log` read, its replay clause is the wrapper's,
and every byte of it is asserted unchanged by the case that already quotes it.

## D3 — The app draws the command the actor it named can run

`Repair` gains `tier?: string | null` and `tree_replay?: string | null`, both optional for the reason `repair` itself
is optional: a report an older job wrote has no such fields, and a page that required them would draw nothing for it.

For a `tree fact`: a `host` tier draws the wrapper's command and says why — one sentence beside the existing
`REPAIR_*` constants, because a session reads an issue and then types a command, and the reason is the difference
between a command that measures and one that exits 2. Every other answer draws `tree_replay` when the report carries
one, which includes the `null` tier: the tree's command is the one a session can run whatever the case's tier is. A
report carrying neither field draws the block it always drew, byte for byte. The other three classes do not change:
their fields are `null` and their sentences are the same.

## What measures it

- `case_gate_selection` measures `--list`'s third column against the case bodies, and the declaration against them.
- `case_deploy_with_gate` asserts the new fields on every arm it already reads — so the `machine state`, `host fact` and
  `unattributed` objects are asserted to carry no tier and no tree command — and its two arms at different tiers are
  `FAIL case_x` (a session's case, the tree's command) and `FAIL case_daemon` (`--list`'s `host` line, the wrapper's),
  with a third arm whose stand-in prints a **two-column** list so the `null` tier is measured rather than described.
- `case_web_update` asserts the report a promotion's refusal leaves names the tree's command for a session's case, and
  `npm test` pins both blocks and the older-report shape. **That split is narrower than the proof this change was
  asked for** — a tree fact's block and a host-class ending's, both asserted in the gate's own case — and it is
  narrower on purpose: the block is `service.ts`'s, and this repository keeps a browser out of `scripts/verify.sh`. The
  layers are split by what each can see, so the case measures the object a refusal leaves and `npm test` measures the
  block drawn from it; a second promotion arm would measure `deploy.sh`'s object again and the app's sentence not at
  all.
- Nothing here lists the daemon-shaped cases outside `scripts/verify.sh`, so a case that gains or loses its guard moves
  the tier with it and no second list has to be remembered.

## Consequences

- A session handed a tree fact gets a command that runs, and an issue whose `Replay:` line is the same one — and a case
  only a host can measure says so, which is a fact a session can act on (hand the case back) rather than one it learns
  by watching exit 2.
- `--list` has a third column, so its readers moved with it: the `--case` lookup reads the second column, the refusal
  prints the whole line, and every stand-in in the gate's own cases prints one. A checkout whose gate is older prints
  two columns and is still read.
- `docs/gate.md`'s "Where a selection came from" and the glossary's **Deploy report** entry state the pair, and
  **Tier** is a glossary word now, because it is two values a reader meets in a report and in a list.
