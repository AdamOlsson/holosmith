---
description: Orchestrate one Linear ticket end to end — worker implements in a worktree, the run that holds a daemon runs the full gate, reviewer writes findings to a file, worker fixes, one squashed commit merges to master, worktree cleaned up; a session stops at a comment instead
argument-hint: "<TICKET> [notes]"
---
<!-- Registered as `/orchestrate` by the repository's `.pi/settings.json`, whose `prompts` entry names this file: this is the one copy, and `.pi/prompts/` holds none. -->

Start the `$1` implementation. `$1` is the Linear ticket id the invoker names (an `HOL-` identifier, or a
`PER-` one from before the move); `${@:2}` is the further instructions the invoker types after that id, and they
are binding: they refine the ticket — a narrower scope, a seam to prefer, an approach to avoid, an extra check —
and they travel verbatim into the worker's task and the reviewer's criteria. Where they contradict the ticket's
acceptance criteria, the invoker's instruction wins; where they contradict `AGENTS.md`, the gate, or the
Holosmith scope below, stop and report instead of choosing. An instruction that cannot be applied to this ticket
(names another subsystem, another project) is a report, not a detour.

**`$1` is supplied by the invoker. If it is empty, stop and ask for one.** Never pick a ticket yourself, never
invent an id, and never start from an issue you happened to read. The instructions after the id are optional too:
never invent those either.

Linear work here is scoped to the project **Holosmith** (`P-HOL-2`, team `HOL`). Every `list_issues` and
`save_issue` call carries `project: "Holosmith"`; an issue outside that project is a blocker to report to the
invoker, not a thing to work on. Invoking this prompt is the delegation authorization: use `subagent` directly,
one writer per worktree at a time.

**Step 0 — which machine this run holds.** Read `HS_SESSION_ID`. Holosmith sets it in a session's container and
nothing sets it on a host, and it is the whole of what tells the two apart: there is no second signal and none is
added. Where it is set, this run is inside a session — `/work` is that session's own worktree on `agent/<id>`, there
is no host Docker socket and no `ssh`, and the writable paths are `/work`, `/tmp` and the agent directory. A Sysbox
session's container (`runtime = "sysbox"`, mapped to `sysbox-runc`, with Docker Engine in the project's recipe) starts
an **inner** Docker daemon local to `/var/run/docker.sock`; `docker info` answers when that daemon is up, so the
daemon, network and image cases and the full `scripts/verify.sh` run here. A plain session's container has no daemon,
so only the daemon-free half runs there. **`<worktree>` and `<branch>` below mean that tree there** — `/work` on
`agent/<id>` — so the steps that name them run against it and step 2 has nothing to cut: its `git fetch` and `git
worktree add` are not attempted. On a host the two placeholders mean the worktree step 2 cuts.
`<pi-home>/AGENTS.md` says so on every turn and is the product's file, so it is not edited here. Everything below is
one flow and none of the eight steps branches on this; what the value and an answering `docker info` decide is **where
the flow stops and which gate is the proof**, and the gate step and the two closing steps say that in their own words.

Then, in this order:

1. **Read the ticket.** `mcp__linear__get_issue` on `$1`. State its title and what "done" means in one line
   before touching the tree, and restate `${@:2}` verbatim beside it when the invoker supplied any — those lines
   together are the specification this run is held to. Move it to **In Progress** and comment the branch, the
   worktree you are about to create, and the invoker's extra instructions when there are any.

2. **Create the worktree**, from a current `master`, never inside the repository tree: put it where this
   repository's other worktrees live, which the tree answers rather than a constant — `git rev-parse
   --git-common-dir` names the repository's `.git` and `git worktree list` names the worktrees already made, so the
   directory beside them is where this one goes (it is `worktrees/` beside the repository, and a machine may keep
   them elsewhere). The directory and branch are `<TICKET>-<slug>`, the slug three to five lowercase words from the
   title.
   Read `git log --oneline --left-right master...origin/master` before you touch it: local `master` is often
   **ahead** of origin with unpushed merges, so "current" means the local branch, and nothing in this flow
   resets it — a `git reset --hard origin/master` throws those commits away. Then
   `git fetch origin && git worktree add <path> -b <TICKET>-<slug> master`.

   Everything below happens in that worktree unless a step says `master` or the main repository. Its directory is
   `<TICKET>-<slug>`, and a deep one no longer fails the gate's socket cases: the audited ones `SKIP` naming the
   depth, and `AGENTS.md` records the number once.

3. **Launch the `worker` subagent** for the implementation — the user-scoped definition at
   `~/.pi/agent/agents/worker.md`, the one `subagents.agentOverrides` in `.pi/settings.json` tunes. Give it the
   ticket's intent and acceptance criteria verbatim, the invoker's `${@:2}` instructions verbatim and marked as
   binding rather than background, the seams you found, and these rules:
   - **Only** `scripts/gate-quick.sh` verifies it: `--list` for the binaries, name every one whose module it
     touched, and `--lib-only` (saying so in its report) if the change names none. It must not run `cargo test` or
     `scripts/verify.sh` — those are the parent's.
   - Commit nothing, merge nothing, touch no Linear issue. Git and Linear belong to the parent.
   - Escalate an unapproved decision instead of deciding it.
   - **`cargo fmt` first, then one `gate-quick`**: a quick gate that stops on formatting is a cycle spent on
     nothing, and the formatter is the cheapest thing to run before it rather than after.
   - If the ticket changes an image recipe or the Compose file, a throwaway build to de-risk it is worth the wait —
     but the parent's gate rebuilds the Compose service images anyway, so ask the worker to separate what it measured
     by hand from what only `scripts/verify.sh` can measure.
   Run it async (the run wakes this session when it finishes) and return control; do not hold the turn open
   waiting or poll it.

4. **Run the full verification yourself**, in the worktree, detached with the output going to `target/verify.log`
   and poll that file for the sentinel (`verify: <n> assertions, ok` on the last line is a full run — a host's, or a
   Sysbox session's whose inner daemon answers `docker info`; a session without an answering daemon ends by naming
   what it could not measure and says the tree is not proven. A `FAIL case/assertion` line names the failure, and the
   `work dir kept:` line under it names the tree holding that case's evidence). Check the log's mtime against the run
   you started before trusting the sentinel.

   The proof is `scripts/verify.sh` where a daemon answers (`docker info`) and this run is the one that holds it —
   on a host, or in a Sysbox session with its inner daemon. A session with no answering daemon has only
   `scripts/gate-quick.sh` over every binary the change touched — `--lib-only`, and said out loud, when it touched
   none — and its own last line says the tree is not proven, because the container cases, the image builds and the
   artifact boot are the parent's run and stay outstanding. The workspace service,
   `docker compose --profile workspace run --rm workspace scripts/verify.sh`, is the checkout/CI spelling of that
   gate and not the session's command.

   **Spend ten seconds on the
   preconditions first** — the ones AGENTS.md's prerequisite list names, and each cheaper than the run it saves:
   a daemon that answers, and free disk (a run is about ten gigabytes of `target/`, and the Compose build layer cache
   is what keeps the image cases near minutes rather than a rebuild). If the diff
   touches `web/`, also run its own gate:
   `cd web && npm ci && npm test && npm run build`. A red gate goes back to the worker with the failing case or
   assertion named — not to the reviewer.

5. **Launch the `reviewer` subagent** with the diff and the tree it can read — the user-scoped definition at
   `~/.pi/agent/agents/reviewer.md`, not the builtin of the same name that it shadows and whose tool list has no
   `write`. Reviewers here have no shell but they do have `read`, so give them both: `git add -A` first (a plain `git diff` hides a new file — a new ADR can
   be a large share of the change), write `git diff --cached` and `git diff --cached --stat` to
   `<toplevel>/target/<TICKET>-diff.txt` — `<toplevel>` is `git rev-parse --show-toplevel` in the worktree, so the
   path is the tree's own rather than a directory a prompt assumes — paste the stat and `git status --short` into
   the task, and point the task at that file and at the worktree path — so the diff's claims can be checked against
   the tree, not only read. Add the ticket's acceptance criteria and the invoker's `${@:2}` instructions verbatim: a
   finding against either is a finding. Tell it to **write its findings to a file**:
   `<toplevel>/target/review/<TICKET>.md`, under the tree's `target/` — which `.gitignore` ignores, so it is never
   committed — and to write nothing else. Use the user-scoped **`reviewer`** agent: it is read-only except for that
   one file, with `write` and `contact_supervisor` among its tools.
   Ask for P0/P1/P2 with evidence and a merge verdict, and for exactly `No issues found.` when there is nothing.

6. **Launch `worker` again** to fix the review comments from that file: P0 and P1 all, P2 only where it is
   trivial or the ticket asked for it, `scripts/gate-quick.sh` over the binaries it touched, and the same
   no-commit/no-Linear/no-merge rules. Then re-run the full `scripts/verify.sh` (step 4) — a gate that ran before
   a fix says nothing about the fix. Comment the review verdict and the fix summary on the ticket.

7. **Squash to one commit** and merge with master.

   Where this run holds the machine, close it: one squashed commit, `git merge --no-ff` into `master`, the
   worktree removed, the ticket to Done; in a session, stop at a Linear comment naming the branch, the worktree,
   what the gate covered and what is still unrun — the ticket stays In Progress, and the merge and the Done are the
   host's because the host's checkout owns the refs.

   In the worktree: `git add -A`, then `git reset --soft master`
   (this folds whatever the workers committed into one — and is a no-op when they committed nothing, which is the
   usual case, so a staged tree that is already one commit's worth is the expected shape), then commit one subject
   line in the log's voice (`A refused tool key does not refuse a session, and a probe cannot hang one`) and a body
   saying why. **No ticket id and no issue citation in the message**, as in the rest of the log. Then in the main
   repository: `git merge --no-ff <branch> -m "Merge: <the same subject>"` — the shape every merge in this history
   has. Check `git log --graph -3` shows one branch commit under its `Merge:` commit and `git status` is clean.

8. **Where this run holds the machine, clean up**: `git worktree remove <worktree>`, `git branch -d <branch>`,
   `git worktree prune`. Then move the ticket to **Done** with a comment: what changed, the commit subject and its
   merge, the gate result (`verify: <n> assertions, ok`, plus the web gate when it ran), the review verdict, and —
   when `${@:2}` supplied any — how each extra instruction was met or why it could not be.

Throughout:

- **Keep the ticket current.** In Progress when the work starts; a comment when the gate goes red and again when
  it goes green; the review verdict and the fix round; Done only once the merge commit exists and the worktree is
  gone. Never Done on a red gate, an unmerged branch, or a `BLOCK` verdict.
- **The durable record is the Linear comment.** Nothing else in this flow is one: the findings file lives under the
  tree's `target/` and says what the reviewer found while the run was open, and the comment is what a person reads
  afterwards.
- **Stop and report instead of improvising**: no ticket, a ticket already `Done` whose work is in `master` (check
  before cutting a worktree: an id is not an instruction to redo merged work), a ticket outside Holosmith, a red
  gate after two fix rounds, a conflict on master, a failed subagent launch, a `BLOCK` verdict after the fix pass.
  Leave the worktree and branch where they are, say exactly what state they are in, and say the same on the ticket.
- One `scripts/verify.sh` at a time, and never `pgrep -f` a pattern that appears in your own command line.
- Nothing in this flow adds an issue identifier to code, comments, help text, docs or commit messages.

Finish with a short report: ticket, subject line, gate result, review verdict, merge commit, cleanup state.
