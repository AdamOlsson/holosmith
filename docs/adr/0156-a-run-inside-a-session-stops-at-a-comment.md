# A run inside a session proves what it can and stops at a comment

> **Amended by ADR-0200.** A Sysbox session whose inner Docker daemon answers runs the full `scripts/verify.sh` and
> ends `verify: <n> assertions, ok`; a plain session with no answering daemon still runs only the quick gate and leaves
> the full gate to the host. The session still has no host socket or `ssh`, and the merge still stops at a comment
> because the host checkout owns the refs.

The ticket flow (`prompts/orchestrate.md`, registered as `/orchestrate`) was written for a host. It reads the ticket,
cuts a worktree, delegates the implementation and the review, runs `scripts/verify.sh` in full, squashes, merges to
`master`, removes the worktree and moves the ticket to Done. A session can do some of that and not the rest, and until
now nothing said which — the flow assumed a daemon, a writable main checkout and a shell that could reach a second
machine.

**A session's container carries no Docker daemon** (ADR-0105 D6, ADR-0106), and `scripts/verify-in-container.sh`'s
wrapper hands one to a gate on a **host**, over the host's socket (ADR-0109) — a session has neither. So the container
cases, the product image builds and the artifact boot cannot be measured from inside one, and the merge is a second
thing a session cannot do: it writes the refs of a repository whose checkout is the host's.

Two sentences, and only two, say where a run stops. They are in `prompts/orchestrate.md` verbatim, at the gate step and
where the flow closes, and nothing else in the flow branches on the environment:

> The proof is `scripts/verify.sh` where a daemon answers and this run is the one that holds it; in a session it is
> `scripts/gate-quick.sh` over every binary the change touched — `--lib-only`, and said out loud, when it touched none —
> and its own last line says the tree is not proven, because the container cases, the image builds and the artifact
> boot are the parent's run and stay outstanding.

The second is the paragraph that precedes the two closing steps:

> Where this run holds the machine, close it: one squashed commit, `git merge --no-ff` into `master`, the worktree
> removed, the ticket to Done; in a session, stop at a Linear comment naming the branch, the worktree, what the quick
> gate covered and what is still unrun — the ticket stays In Progress, and the merge and the Done are the host's.

## D1 — the signal is `HS_SESSION_ID`, and step 0 says what it implies

The product already tells a container which session it is (`container::SESSION_ID_ENV`), so the flow reads that and
nothing else: no second boolean in the image, no image label, no config key. Step 0 states the facts it implies —
`/work` is this session's own worktree on `agent/<id>`, no daemon and no `ssh`, the writable paths — and then the eight
steps are one flow. The paths they use are derived from the tree (`git rev-parse --show-toplevel`,
`--git-common-dir`) rather than hard-coded, so the worktree step and the reviewer's findings file need no condition of
their own.

**There is no second entry point.** One prompt and one invocation; the host's tail is the host's work, and the prompt
does not grow a `finish` argument. The ticket stays In Progress in a session: team `HOL` has no In Review state, and
Done belongs to the run that merged.

## D2 — the merge is a host's because of the one-writer rule

A merge is a write to a repository, and the repository a host has is a **checkout**: refs, an index and a working tree
that have to describe one commit. A session that moved `master` with a ref-only update would leave that checkout's index
and its files describing the commit before it — a clean tree that is not the tree `master` names, which is the state the
one-writer rule exists to prevent. The session's own work is on `agent/<id>`, and its handoff is the comment; the merge,
the cleanup and the Done are the host's, and the host's `scripts/verify.sh` is what makes the merged commit verified
rather than promised.

**The durable record is the Linear comment.** A session's worktree is removed by whoever merges, so a file under it is
not a record: the reviewer's findings are `<git rev-parse --show-toplevel>/target/review/<TICKET>.md` while the run is
open — under `target/`, which `.gitignore` ignores — and the comment is what a person reads afterwards. The old
`target/review-<TICKET>.md` sentence and its "survives the worktree's removal" rationale are gone with it.

## D3 — every text Holosmith gives pi is a markdown file under `prompts/`

Two files, each with a header naming its consumer: `prompts/session.md`, `include_str!`ed and written to a session's
`<pi-home>/AGENTS.md` on every start (ADR-0155), and `prompts/orchestrate.md`, **moved** from `.pi/prompts/` so there is
one copy, registered as `/orchestrate` by this repository's `.pi/settings.json` (`"prompts": ["../prompts/orchestrate.md"]`,
resolved from the `.pi` directory the settings file sits in). `.pi/APPEND_SYSTEM.md` stays where it is and there is no
reviewer file.

No prose an agent is given is authored inline in a Rust string, a Dockerfile or a shell script. The step-8 clause that
kept `target/review-<TICKET>.md` as the record is deleted rather than carried, and the reviewer's findings path is the
tree-derived directory above. Step 5 names the user-scoped `reviewer` agent, which has `write` for that one file —
the builtin reviewer cannot write.

## Consequences

- `AGENTS.md`'s "Build and gates" records the two halves and the daemon rule behind them, and "Working style" records
  the closing split and the one-writer rule it keeps.
- The flow's own text is one file both a host and a session run, so a change to the gate's name or to the ticket
  tooling's shape is one edit rather than two copies that drift.
- A run inside a session leaves its branch and worktree where they are, names them in a comment, and says what the
  quick gate covered and what is still unrun; the host that merges re-runs the full gate, because a quick gate's last
  line says the tree is not proven.
