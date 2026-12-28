# A delete takes everything, and the session record is not kept work

A delete can be **refused**: `DELETE /api/sessions/{id}` takes a **WIP snapshot** first and answers `409 unsaved_work`
when it fails, with `?force=true` as the way past it. The refusal arrives *after* the operator has decided and
confirmed, and on a release without the forced-delete button it made a session undeletable — a row whose worktree
directory was already gone answered `the session's uncommitted work could not be snapshotted` for ever, because the
snapshot could not be taken and nothing the operator pressed could say "go ahead anyway".

This record decides that **a delete is never refused**, that it destroys **every** artifact of the session, and that the
only thing kept is a small **session record** — pi's transcript and the launch/exit log — kept for later analysis and
**not for recovery**.

**It supersedes ADR-0049** (the WIP snapshot: a temporary index and a ref), whose module, backend method, refusal, keep
rule, container mode and recovery sentence all retire here. **It amends ADR-0023** (the delete flow's 409 and its
`?force=true`), **ADR-0164** (a missing worktree's exemption from that refusal — there is no refusal to be exempt from),
**ADR-0052** (what a delete keeps — it keeps nothing a repository holds), **ADR-0065** (rule 5's `delete_session` and
the keep-rule that decided it), **ADR-0070** (the expiry's snapshot-and-skip) and **ADR-0160 D4** (the sheet's
forced-delete button, which has nothing left to force).

## D1 — A delete is never refused

There is no pre-check, no snapshot gate and no query. The request reads the row, moves it to `deleting` through the
table's `any + delete` row, answers `202` with the row and hands everything else to the background task
([`crate::deleter`]). The manual path, the stopped-session expiry and a session removed by hand all proceed
unconditionally.

The reasons the refusal existed do not survive the decision to keep nothing: a snapshot was a way to *keep* uncommitted
work, and a delete that keeps no work has nothing to save before it. The `409 unsaved_work` code, the
`ApiError::unsaved_work` sentence, `force_requested` on the session route, `BackendError::NothingToSnapshot` and the
stub's two snapshot knobs are all gone rather than left unread — an API that accepts a query it ignores is an API whose
clients cannot tell support from silence.

**A refusal that arrives after a confirmation is backwards.** The operator's answer to "delete this session?" is given
before the machine looks at anything, so a fact discovered afterwards belongs in the log (and in the app's *first*
sentence) rather than in a second question.

## D2 — Two dialogs, and only the second one is conditional

The manual path asks twice, in two dialogs rather than one two-step sheet:

1. **The first is today's confirmation.** Its sentence names the session, the stop, the container and the worktree, and
   now says the uncommitted work in that worktree goes too: the operator is told once, and there is **no** confirmation
   for uncommitted work — a second question about a subset of the first answer would be two ways to say one thing.
2. **The second appears iff `ahead > 0`**: `git rev-list --count <base_commit>..agent/<id>`, which is
   `Worktree::ahead`. It reads "This session has N commits that are ahead of its base. Deleting the session deletes them
   too. This can't be undone." — and one commit takes the singular throughout, "1 commit that is ahead of its base …
   deletes it too". It is absent for a branch at its base and absent when there is no branch.

**Amended by ADR-0219 D3:** the second dialog's sentence leads with the session name instead of "This session":
`commitsQuestion(name, commits)` reads "`<name>` has N commits that are not on main or master. Deleting the session
deletes them too. This can't be undone." — with the singular throughout for one commit; the count and the condition are
unchanged.

**Anything ahead of base counts, including a branch whose work was landed elsewhere** (publish plus a pull request). That
is a true statement about the branch, and the dialog is look-before-you-leap rather than proof that work would be lost.
No target-branch comparison is made, so there is no "no target" case and no second way for the two screens to disagree.

**The race is accepted.** A commit that lands between the `GET …/commits` read and the press is deleted without a second
dialog. The alternative — a lock over the repository held across a human's decision — would be a worse machine, and the
window is one the operator opened themselves.

**`delete_session` is named only so it can be refused.** `POST /api/sessions/{id}/merge` reads three fields: `target`,
`strategy` and `message`. A body that carries `delete_session` is refused on **presence**, whatever its value holds —
`true`, `false` and `null` alike — with `422 bad_body`, which is what this route answers for a request it cannot make.
The key is not parsed and is not read by anything: one answer for every value is what makes a merge that deletes a
session unreachable rather than merely discouraged, and it leaves no reading of `false`/`null` as "not asked". A `200`
that ignored the key would tell the operator a merge deleted a session, which is the one thing a fixed answer must not
do. Rule 5's delete retired with the key: a landing and a delete are two requests, and the `DELETE` is the second one.

**`GET /api/sessions/{id}/commits` → `{"ahead": n}` is the read, and it is deliberately not `GET …/changes`.** That route
runs `merge-tree`, the full diff and the file list; every one of those can fail for a reason that has nothing to do with
deleting (a target that moved, a checkout somewhere else), and the sheet must not be blocked by one. The sheet keeps
*Delete session* disabled until this read lands, so a fast thumb cannot skip the second dialog; a read that cannot answer
(a row with no `base_commit`, no branch) answers `0` silently — neither is a failure, and a delete is never refused, so
a button disabled for ever is worse than a dialog that did not appear — and a repository git cannot read answers `0` with
one `warn` line, because that one is a failure.

**Amended by ADR-0190: the second dialog is conditional on `unmerged`, not `ahead`.** The route now answers
`{"ahead": n, "unmerged": n}`; `unmerged` is how many of the branch's commits no existing local `main` or `master` holds
(`git rev-list --count refs/heads/agent/<id> --not refs/heads/<target> <base_commit>`, minimum across the existing
targets, zero short-circuiting), and the dialog appears only when it is above zero. So there **is** a target comparison,
there **is** a "no target" case — a repository with neither branch falls back to `unmerged = ahead` and still warns —
and the sentence's count is the commits the delete would destroy rather than the branch's distance from its base. The
comparison is strict ancestry: a squash merge or a cherry-pick writes new ids and still warns, and nothing fetches.
`ahead` stays in the body and is unchanged, and every "cannot ask" answer is still zero with the delete proceeding.

**No confirmation exists on the expiry or on any other path with nobody to ask.** A policy that asked a question would
have no answer to wait for; the expiry removes what it found and the log says so.

## D3 — The delete removes every name

The container, its private network, the worktree directory and its registration, the branch `agent/<id>` — whatever it
holds — the session directory, the dummy key, the row, the event log, the recorded terminal chunks, and
`refs/holosmith/wip/<id>` if a previous release's snapshot left one. `Worktree::remove` takes the last three, so the
function that deletes the branch is also the function that stops asking whether it should.

**The branch is no longer conditionally kept.** A branch with commits no target has goes with the session, and the second
dialog is the whole of the warning the operator gets. Work that landed in a target goes too: the target has it, and a
branch is a name rather than a copy of the work.

**A repository git cannot read does not stop the delete.** The backend's teardown logs the failure and the row goes
anyway, because a session nothing can remove is worse than a directory the startup sweep will take on the next boot.
That sweep ([`crate::reconcile`]) removes `<data>/sessions/<id>` directories and `refs/holosmith/wip/<id>` refs that no
row owns — **never a branch**, which is work an operator may still merge. A session directory the daemon made as root
cannot always be removed, so the sweep logs it and carries on; the container step creates `pi-home` before `docker run`,
which is what keeps that shape from being made in the first place.

## D4 — The archive is a record, and it is not kept work

Every deletion — manual, expiry, and the retried removal a second `DELETE` runs — writes one directory before it removes
anything:

```text
<data>/archive/<project>/<UTC timestamp>-<session id>/
  session.log
  transcript/<pi's session>.jsonl
```

`transcript/` is pi's own session file copied out of `<data>/sessions/<id>/pi-home/sessions/**/*.jsonl` and flattened:
the level above the file encodes the container's working directory and nothing else. `session.log` is the launch line
and the exit tail ([`crate::exit`]). There is no `meta.json`, no terminal-chunk dump and no event dump — the transcript
carries its own facts.

**It is an allow-list, not a copy of `pi-home`.** `auth.json`, `models.json`, `models-store.json` and `mcp.json` all carry
the session's dummy key material and none of them may land in the corpus; the module copies two names and walks one
directory, and there is no arm that copies anything else.

**The `<project>` level is the project's own name, and the rule that owns a project name is
`projects::name_is_valid`.** A dot is legal there — `project add` derives a name from a URL's last segment, so
`https://host/my.repo` is a project this build creates — and the archive asks that module rather than restating an
alphabet of its own. A narrower guard would have answered one `warn` per delete for a whole class of projects and left
the corpus with a hole nothing surfaced.

**No graceful stop is needed.** The container is removed with `docker rm --force`, so a transcript may be cut
mid-write; half a transcript is what the corpus can have, and a delete that waited for pi to flush would be a delete that
can hang. The order stays archive → delete.

**Ten per project, oldest pruned, pruned after every write**, sorted by the fixed-width UTC timestamp in the name. Ten
is a constant in this build and not a config key: it is a retention policy this build chose, and `docs/config.md` names
no key for it.

**A failed archive logs one `warn` and the delete proceeds.** The corpus can have holes, and a delete is never blocked by
its own archive.

**`doctor` names the archive and its size once**, so a corpus nothing else reads is not invisible disk. It is a fact in
both depths and never a refusal: `serve` does not read the archive, so nothing about it is a machine requirement.

**The archive is not a backup, and nothing in it can restore a worktree.** That distinction is this record's whole point:
the retired keep-rule was justified as "recovery", and a record kept for analysis is not a way to get work back. The
delete never reads it, `doctor` only measures it, and no route answers with it. A future change that wants to rebuild a
worktree from the corpus would be a different decision with its own ADR.

## What this is not

- **Not a recovery path.** Nothing is kept so that work can be restored, deliberately.
- **Not the analysis feature.** This produces the corpus; reading it is somebody else's change.
- **Not a confirmation on any path nobody can answer.** The expiry, a retried delete and a host's forwarded delete all
  run without asking.
- **Not a config key for the retention.** Ten is a constant until somebody decides otherwise in an ADR of its own.
