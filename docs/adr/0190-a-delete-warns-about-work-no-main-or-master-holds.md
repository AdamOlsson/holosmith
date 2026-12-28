# A delete warns about work no main or master holds, not about commits ahead of base

A delete asks twice before it destroys a session, and the second dialog appeared whenever the session's branch had
commits beyond its **base commit** (`GET /api/sessions/{id}/commits` answered `{"ahead": n}`, ADR-0182 D2). That is a
true statement about the branch and the wrong question for the warning: a session whose work was already merged into
`main` still has its own commits ahead of base, so the operator was asked to confirm destroying work the target already
had. The sentence said as much — "including work that was landed somewhere else" — and an operator learned to press
through a dialog that warned about nothing.

This record decides that the second dialog is conditional on commits **not reachable from an existing local `main` or
`master`**, and that the read answers that count beside the old one. It **amends ADR-0182 D2** (the second dialog's
`ahead > 0` rule) and the delete-sheet sentence in **ADR-0160 D4**. Everything else ADR-0182 decided stands: a delete is
never refused, it keeps only the session's record, the expiry asks nobody, and the branch goes whatever it holds.

## D1 — The route answers two numbers, and the second one opens the dialog

`GET /api/sessions/{id}/commits` becomes `{"ahead": <n>, "unmerged": <n>}`, additively:

- **`ahead` is unchanged.** `Worktree::ahead` — `git rev-list --count <base_commit>..agent/<id>` — counts every commit
  the branch has that its base does not. The Changes sheet publishes the same number, and it remains a fact about the
  branch: landing the work does not move it.
- **`unmerged` is the new answer.** For each existing local target, `Worktree::unmerged` runs
  `git rev-list --count refs/heads/agent/<id> --not refs/heads/<target> <base_commit>`; the route answers the **minimum**
  across the targets, short-circuiting at zero. The `<base_commit>` after `--not` is what makes the number the session's:
  without it the project's own history would count, and a session that committed nothing would warn about the whole
  repository.
- **A target that is not there is not a target.** Each name is asked with `rev-parse --verify --quiet` (through
  `Worktree::has_branch`) before anything is counted against it, because counting against a missing ref is a git failure
  and not zero.
- **No target at all falls back to `unmerged = ahead`.** A repository whose mainline is neither name has nowhere the work
  could have landed, so the warning stays rather than disappearing because the branch the check looked for is absent.

Both numbers are computed in the one `spawn_blocking` closure the route already had, so this is still one read of one
repository per press. The sheet reads `unmerged`: above zero opens the second dialog and passes **that** count to the
sentence; zero sends the request. `ahead` stays in the body because it is the same read's other half and because a
caller that wants "what does this branch hold" should not have to add a second route for it.

**The dialog's sentence changes with the question.** It read "This session has N commits that are ahead of its base";
it now reads "This session has N commits that are not on main or master", with the singular throughout for one commit.
The count is what the operator is about to destroy, not a distance from a commit. **Amended by ADR-0219 D3:**
`commitsQuestion(name, commits)` leads with the session name — "`<name>` has N commits that are not on main or
master" — rather than "This session has N commits…"; the count and the condition are unchanged.

## D2 — The check is `main` and `master`, and it is not `[merge] targets`

The two names are the two conventional mainline names this build writes into the merge targets' default
(`["main", "master"]`), and the delete's read assumes them rather than reading the machine's configuration.

**The configured `[merge] targets` are a merge's policy, not a delete's.** A machine may merge into `trunk`, and a
project may name whatever branches its own history uses; the delete's warning exists to stop an operator destroying work
that is somewhere else, and asking about the names a machine happens to be configured for would make the warning
disappear whenever the config named a branch that is not the one the work actually landed on. `main` and `master` are
what the dialog can assume on any repository, and a repository whose mainline is neither gets the fallback in D1's last
bullet — a warning that is sometimes unnecessary rather than one that is silently absent. `docs/config.md`'s
`[merge] targets` entry says the delete check does not read it.

**Only local branches are read, and nothing fetches.** A commit landed on a remote's `main` and not pulled onto this
machine is not on this repository's `main`, so it counts as unmerged. That is the same no-fetch rule the rest of the
module keeps ([`crate::worktree`]), and it is the right direction for a warning: a dialog that appears unnecessarily is
one press; a dialog that fails to appear cannot be undone.

## D3 — Ancestry is strict, so a squash merge and a cherry-pick still warn

`rev-list` answers about commit **ids**, not about patches. A squash merge, a cherry-pick or a rebase onto the target
writes new commits whose contents the target already has, while the session's own commits remain unreachable from it —
so `unmerged` is above zero and the second dialog appears. This is accepted, and it is accepted deliberately: seeing
through a rewritten history would mean comparing patches (`git cherry`'s `-` marks, or a diff per commit), which is a
second, weaker question than reachability and would still be wrong for a patch that was edited when it landed. The
warning errs toward appearing.

**The race between the read and the press is unchanged and accepted.** A commit that lands between the `GET …/commits`
read and the *Delete commits too* press is deleted without a second dialog. The alternative is a lock over the
repository held across a human's decision, which ADR-0182 already refused.

## D4 — The answers for "cannot ask" are still zero, and the delete is untouched

No `base_commit` and no branch answer `{"ahead": 0, "unmerged": 0}` and say nothing: a row that never reached the
worktree step has no commits of its own. A repository git cannot read, or a blocking task that did not finish, answers
the same pair with one `warn` line — the page draws no second dialog and the delete proceeds. Nothing about the delete
flow moves: the request still moves the row to `deleting`, answers `202`, and the removal keeps nothing. The backend and
the deleter are not touched, and there is no new query, flag or refusal.

## What this is not

- **Not a merge-target restriction.** The merge's `[merge] targets` are unchanged, and this read is not one of them.
- **Not proof that work would be lost.** Strict ancestry (D3) and the read/press race mean the dialog can appear for work
  that landed in a rewritten form, and cannot see a landing that happens after it.
- **Not a fetch.** A remote-only landing counts as unmerged until it is pulled.
- **Not a new delete path.** No route, state or deletion behaviour changes; the dialog is the whole of it.
