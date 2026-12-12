# A missing worktree is nothing to save, and a refusal names its cause

**Retired by ADR-0182.** There is no snapshot before a delete and therefore no `409 unsaved_work` for a missing
worktree to be exempt from, and no refusal whose sentence needed a cause: a worktree that is not there, a worktree that
is dirty and a repository git cannot read are all things the delete's removal meets after it has answered 202. What
this record decided about the *shape* of a brief (`SnapshotError::brief`) went with the module; what it decided about
where a failure is reported — the log, for the operator who is not in front of the sheet — is ADR-0182's too.

A delete snapshots the session's uncommitted work before it removes anything, which is what makes `409 unsaved_work`
mean something. Two things about that refusal were wrong, and both were about the cases its one sentence covered:

- **A session whose worktree is not there at all answered it**, so a session a failed provision never gave a worktree
  to could not be deleted from the app at all: there are no files under a path that does not exist, so the refusal was
  protecting nothing, and the operator's only way out was a `?force=true` no screen sent (ADR-0160 D4 had taken the
  button away).
- **The refusal did not say what failed.** `the session's uncommitted work could not be snapshotted` is true of a
  permission problem, of a repository git cannot read and of a container that died mid-stop, and an operator told that
  much can only force the delete — which is the one answer that discards the work the refusal exists to protect. The
  failure was not in the log either, on the path where the request answered: `complete_deletion` logged it only when the
  call had already been forced.

## D1 — A missing worktree is nothing to save

`SnapshotError::NotAWorktree` is raised in exactly one place, and only when `!worktree.is_dir()`: no files exist under
the path, so a delete cannot discard anything. The Docker backend maps that variant — and only it — to
`BackendError::NothingToSnapshot { detail }`, and `complete_deletion` treats the variant as `Taken::Removed`: it logs
one `info` line naming the session and carries on to the keep-rule and the transition. `Stopper::stop` has the matching
arm, so a session with no worktree stops without an `error!` line claiming its snapshot failed.

**A worktree that exists but cannot be read is deliberately not this case.** It holds real work, so its refusal stands —
now with its cause (D2) and a way past it (D3). The line between the two is the filesystem fact `is_dir()` answers and
nothing about intent: a directory that is there is somebody's work until they say otherwise.

The expiry needed no change: it calls `complete_deletion`, so after this decision a failed-provision row expires
normally, while a row whose snapshot fails for a real reason is still skipped and re-tried tomorrow. **A policy does not
force** — "discard the work" is an operator's decision and a job has nobody to ask — and that sentence stays true here
because the first case never reaches the refusal at all.

## D2 — The refusal names its cause, and the failure is logged

`SnapshotError::brief()` mints the one-sentence form: `NotAWorktree` and `Index` answer their whole display sentence,
and `Git { detail, .. }` answers git's own stderr — first line, trimmed, never a newline, capped at 200 characters with
an ellipsis when the cap cut something. The command is not in it: `git -C <worktree> <args>` spends the cap on a path
the session's row already names, and the words an operator needs are the ones git answered with.

**The cap lives in `brief()` and nowhere else.** The Docker backend puts that brief where the error travels —
`NothingToSnapshot { detail }` and `Failed { reason }` — and the http layer reads `Display` of the `BackendError`, which
is the field it was given. So the plumbing is one direction: a `SnapshotError` is made brief at the source, the
`BackendError` carries it, and `ApiError::unsaved_work(detail)` puts it in the envelope's one sentence.

The cost is stated rather than hidden: a snapshot failure's line no longer carries the
`git -C <worktree> <args>` prefix that `Display` spells, because a `BackendError`'s reason is one field and the one
sentence is what that field is read for. The worktree the prefix named is the session's own row, so nothing an operator
needs went with it.

`unsaved_work(detail)`'s message is now one sentence with the cause in the middle:

```text
the session's uncommitted work could not be snapshotted, so the session was not deleted: <brief>; repeat the delete with `?force=true` to discard it
```

An owned `message`, which the envelope already does for a measured sentence (`unusable_image`). `complete_deletion` also
logs the refusing path at `warn`, naming the session and the error: the sheet shows one sentence to a thumb, and the
machine's record is what a promotion's log or a merge's refusal after a landed commit is read for.

## D3 — The delete sheet gets *Delete anyway* back

ADR-0160 D4 removed the sheet's second request and `FORCED_DELETE_LABEL` with it, on the grounds that a screen whose one
sentence is "this can't be undone" is not the place to offer a force. The sentence is unchanged; the argument was about
a screen that offered the force *first*, and a refusal is the one moment the question is real. So:

- the sheet has a third button, `FORCED_DELETE_LABEL = "Delete anyway"`, hidden until a refusal's `code` is
  `unsaved_work`, and its press re-sends `DELETE …?force=true`;
- `deleteQuestion` is unchanged, because a force that has to be earned needs no word in the question;
- `unsavedWorkNotice` changes rule. It used to split the message on `;` and drop every clause containing `force` or `?`,
  which would now eat a cause holding a semicolon or a path with a `?` in it. It cuts at `repeat the delete with` and
  trims, keeping the whole explanation — so the notice is the machine's cause and the advice is the button.

**No CLI verb.** `holosmith session delete <id> [--force]` was considered and left out: it is a second client with its
own refusal handling, and the sheet's button plus a documented curl cover every case. `docs/troubleshooting.md` carries
the curl, the two causes and the log lines.

## D4 — What the gate measures, and what only a browser can

`tests/delete.rs` proves both halves over the stub — a session whose snapshot answers `NothingToSnapshot` is removed by
one DELETE and its answer's `kept` is the keep-rule's, while a failed snapshot refuses with the cause in the message and
`?force=true` after it, leaving the row where it was. `tests/expiry.rs` proves the policy removes the first kind and
still skips the second, and `snapshot.rs`'s unit tests pin `brief()`'s three arms: the first line, the cap and the
ellipsis, and the two sentences that are already one line. `scripts/verify.sh`'s `case_delete_keeps` greps the shipped
bundle for `Delete anyway`, so a build whose app lost the button fails a case rather than a hand.

**Not measured**: the button's press and the sheet's third state are DOM, and `web/test/` has no DOM by rule. What a
gate can see of them is `main.ts`'s size in a bundle grep and `copy.ts`'s words; the press itself is a browser's, and it
is checked by hand — refuse a delete of a session whose worktree is unreadable, read the cause, press *Delete anyway*.
