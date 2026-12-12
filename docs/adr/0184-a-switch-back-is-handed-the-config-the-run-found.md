# A switch back is handed the config the run found, and a file the live release cannot load is refused before the drain

A promotion's revert arm restarts the release it replaced, and a config file is the one thing a release cannot start
without. Two facts put the two together badly. The **walk refuses a key it does not know** (ADR-0117 D4), so no file
that spells a renamed key loads in both releases: `agent_image` is `unknown key` to the release that has `base_image`,
and `base_image` is `unknown key` to the one that had `agent_image`. And the **tree phase writes this binary's whole key
table over the machine's file** — `config show` is the rendering — so even a promotion nobody typed a key for leaves a
file the previous release may refuse.

Either way the ending is the same, and it is the one nobody caused: the candidate's restart does not answer, the switch
back puts `current` back, the manager restarts the previous release on a file a newer release wrote, that release's
`ExecStartPre` (`doctor --quick`) refuses the file, and the run ends `nothing is confirmed live` on a machine that was
serving when it began.

**Two facts close it, and neither alone is the guarantee** — the refusal, and the file the switch back is handed. This
record decides both, and this is the only place they are decided: `scripts/deploy.sh` is the machine's lifecycle
(ADR-0134), and `docs/config.md`'s "Keys that are gone" states the order an operator is meant to follow.

**Amends ADR-0117's** consequences: the renamed key's cost at a promotion is no longer "the poll says the new release
did not answer, and the key's name is in the log". **Amends ADR-0134's** switch back — the link and the config file move
back together, and the `health` phase's ending says so — and leaves its phase lists alone: the refusal is the
`preflight` phase's question and the restore is the ending helpers'.

## D1 — Why the refusal alone, or the copy alone, is not enough

**A copy taken when the run starts cannot cover the operator's edit.** An operator told to migrate first writes a file
the *running* release can no longer load, and the run's copy is a copy of that file. The machine still serves — the
release loaded its config at start and holds it in memory — so nothing announces the problem until the switch back
restarts it. So the file the run *found* has to be asked of the release that would be restarted on it.

**A refusal alone cannot cover the run's own rewrite, and would make a whole class of release unpromotable.** The tree
phase renders the candidate's key table; a release that *adds* a key writes a file the previous release refuses, and no
file that names the added key starts both. Refusing that would refuse every release that grows the key table — which is
most releases this product has had — so the run has to be able to put the bytes it found back instead.

So both, each at the point where it is the only answer: the refusal is a fact about the file being promoted, taken
before the machine is touched; the copy is a fact about the file this run writes, restored when the run ends with the
machine on the release it found.

## D2 — The question is the preflight's, and it is asked with the previous release's own binary

`phase_preflight` asks `doctor --quick --deploy` with the binary this run installs (as it always has), and then, when
the mode is `upgrade` and a config file exists, `switch_back_loads_config` asks the release `current` names:

```
<root>/current/holosmith config validate --config <the file>
```

`config validate` loads the file and prints the walk's problems, so the answer is about the file and nothing else — a
held port, a full disk or a machine's missing daemon cannot refuse a promotion through this line, which a
`doctor --quick` invocation of the same release would let them do. It is a verb of the config module's first landing
(ADR-0006), the module `scripts/deploy.sh` already reaches the file through (`config show` for the rendering, `config
get` for a value), so it is the same surface and not a new one. A release too old to know the verb answers clap's
sentence instead; the run then refuses before the drain rather than deciding anything, which is the safe half of that
residual.

`<root>/current/holosmith` is the path the unit's `ExecStart` names, so the question is asked of the file systemd would
start, through the link a switch back would point at that release. It is asked **before** `images`, `smoke`, `drain`
and `tree`: a refusal there costs an image build, a session-shaped smoke run and a drain on a machine whose turns have
been stopped, whereas a question asked at the switch back costs the machine's uptime.

The sentence names both sides and the key, and says nothing was touched, because an operator has to know that editing
the file and trying again is safe:

> `releases/0.1.1` cannot load `/home/x/.config/holosmith.toml` (`…:3:1: base_image: unknown key`), and it is the
> release `current` names — the one a switch back restarts on the file this run leaves — so a revert would restart it on
> a file that refuses it and leave nothing live, an ending neither arm caused. The release this run installs
> (`…/dist/x86_64-unknown-linux-musl/holosmith`) does load that file, so this run will not guess a file both releases
> can load: nothing was drained, nothing was written and nothing was switched — edit the file so both releases can load
> it (a key one release no longer names is left out, not renamed), and run this again

The candidate's half of that claim is measured rather than assumed: the `doctor` call above is the same file loaded by
the binary this run installs, and a file the candidate refused would already have failed the phase.

**Scoped to an upgrade, deliberately.** A **rollback** needs no second question: its preflight already asks `$bin`,
which for a rollback *is* the release being switched to, so a file that release cannot load is refused there — before
the drain, with that release's own problem line. An **install** has nothing to switch back to, and a **repair** writes
no file at all.

## D3 — The file and the release move back together

`phase_tree` keeps the bytes it is about to replace — `install -m 0600 <the file> <staging>/config.toml.before`, taken
before the write and only when it will write — and `restore_config` puts them back. The rule is one invariant: **it
runs wherever the run ends with `current` still naming the release it found.** That is the switch back (`current` put
back, then the file, then the restart) and it is a refusal between the tree phase and the switch (`release`, `switch`,
and the tree phase's own two refusals) — the two helpers `refuse` and `failed` call it, in the shape
`draining_clause` already has, so a phase added later cannot forget it.

It deliberately does **not** run where `current` has moved to the candidate — a restart the manager refused, a `health`
poll that got a live candidate — because restoring the old bytes under a live candidate would leave a machine whose
next restart refuses its own config. The pairing is the point: a file is restorable exactly when the release that
matches it is what `current` names.

Nothing is restored when the run found **no** config file: there is no release that was serving that path, and an
install writes the file the release it installs will run on. An **upgrade** whose `--config` names a file that is not
there is the one sub-case that sentence is thinner than it sounds, and it predates this record: the tree phase renders
the file from `scripts/deploy/config.toml.in`, a failed poll restarts the previous release on that rendering, and there
are no bytes to put back because the path held none — an upgrade onto a machine whose config file was absent is not
covered by the release-matches-the-file pairing, and closing it would be a decision of its own. Nothing is restored when
the tree phase wrote the bytes that were already there — there is nothing to put back — which is why a second run of the
same promotion has no clause in its ending.

The switch back's sentence carries what happened, appended the way the draining clause is:

> … the candidate is not live, and nothing was guessed a second time — and `/home/x/.config/holosmith.toml` was put back
> to the bytes this run found, so `current` names a release the file it was serving can start

and a restore that could not be written says so instead, rather than leaving the reader to assume the file went back.

## D4 — What an operator is told to do

`docs/config.md`'s "Keys that are gone" now carries the order, because the tool's guarantee is only half of it: the
migration of a renamed key is a **deletion** — take the gone name out and leave the new one out too, so each release
applies its own default — and the value is written back after the promotion, when the machine serves the release that
knows the name. A rename, before the promotion, is the edit that makes the file unloadable by the release that is
serving.

## What this is not

- **Not an alias.** Accepting a removed name as a second spelling of a new one is the silent-default the walk exists to
  refuse, and ADR-0117 D4 decided against a hint mechanism in the same words.
- **Not a flag.** No `--force` skips the question: a revert arm that cannot come up is not a preference, and a flag that
  made one optional would be a promotion that leaves a machine one restart from dead.
- **Not a change to what `tree` writes.** The config is still `config show`'s rendering with three lines forced; the
  new rule is about the copy taken before it.
- **Not a second config file.** Nothing is written beside the machine's config: the copy lives in the staging directory
  the run already makes, and the run's exit trap removes it — a kept copy would be a second file to reason about on a
  machine whose one config is the file `serve` reads.
- **Not a rollback change.** A rollback writes no config, and its own preflight already asks the release it switches to
  (D2). Widening the question to it would be a second spelling of one answer.
- **Not a database migration.** The migration rule (expand/contract) is what makes switching `current` safe for the
  *schema*; this record is about the file a release loads before it opens the database at all.

## What measures it

- **`case_deploy_switch_back`** (no daemon): a machine whose `--role hub` config is loaded by a stand-in previous
  release that answers `config validate` with the walk's own sentence for a removed key. Asserted: the refusal is the
  `preflight` phase's and the run reaches no other; the sentence names the release `current` names, the file, the key
  and the binary this run installs; the release is asked exactly once, with `config validate --config <file>` through
  `<root>/current/holosmith`; and the config, the link and the release's bytes are the fingerprint they were, with no
  release directory and no staging directory left behind. The second arm is the same release answering a load: a plan
  whose `preflight` passes and whose last line is `deploy: plan: nothing was written`, so the question is measured
  against a run that goes on rather than against a wall that refuses everything. A stand-in is what a case can have —
  the gate has one build and a promotion replaces another — and what it stands for is the release's *key table*, in the
  words this build's walker uses.
- **`case_deploy_upgrade`'s first arm** (a daemon): the candidate never answers, `current` goes back, and the file the
  machine was staged with is `cmp`-identical after the arm while the sentence carries the restore's clause — the half
  only a machine that restarts can measure. The file compared is that arm's own snapshot, taken by the driver's `arm`
  and not read at the end of the case: the second arm is a successful upgrade whose tree phase renders this binary's
  table again, so the end state is its write and not the first arm's restore. That second arm also measures the same
  fact from the other side — a tree phase handed the operator's bytes has to render them, and its `tree: changed
  (1 writes: …)` line is it saying so.
- **The operator's pre-migration edit** is the case the refusal exists for: a file naming `agent_image` on a machine
  whose `current` names the release that has `base_image`. The gate's stand-in stands for that release, and
  `docs/config.md`'s order — delete, promote, write the value back — is what the run's sentence tells an operator to do.
