# Entering a session resumes it, and a resume at the cap stops a session

ADR-0143 and ADR-0145 decided that Resume is the operator's action: a button on the row and a second one in the box a
session with no terminal says why in, on the argument that a resume is a request about a session whose container is gone
rather than a keystroke. That is still what a resume *is*. What changed is the fact underneath it: an idle session is
stopped by the idle-stop sweeper after `idle_stop_min`, so coming back to a session after a while means pressing the
button that exists because you came back. This ADR makes **arriving** the action, bounds what the page does when that
does not work, and gives the resume the eviction the create already had.

## D1 — Entering a session's screen resumes it, on this machine only

`sessionScreen` attempts one resume per page entry, from `copy.ts`'s `autoResumeOnEnter({ status, local, draining })`.
The status half is `resumeOffered` — the table's two rows, `stopped` and `error`, so a **failed** session is resumed
too and the ticket's "stopped (or failed)" is one rule rather than two.

- **`local`**: a hub forwards a request and its body, and a terminal's WebSocket upgrade is neither (ADR-0076,
  ADR-0138). A resume of a peer's session from this machine would therefore start a container whose screen this page
  cannot open — capability spent, nothing shown. The peer's own screen, opened on the peer, does it.
- **`draining`**: the machine is stopping its sessions for a restart, and every POST would be refused `draining`. The
  restart is the operator's to wait for, and a reload after it resumes.

**A reload is a new entry and resumes again.** The page keeps no memory of a previous entry's refusal: a screen that
remembered one would need state the app does not keep (ADR-0017), and a reload is the operator asking the same question
again. Gating on `performance.getEntriesByType("navigation")[0].type` was considered and rejected — a phone that
discarded a tab and restored it is a reload that looks like a first visit, so the gate would be a rule about browsers
rather than about sessions.

**What this costs, accepted:** every entry into a stopped session starts a container, even when the operator came to
read the recorded screen the box still replays under its sentence (ADR-0140, ADR-0145). The record is still there, and
it arrives on the same pane either way; what an entry spends is the machine's time, not the operator's. The alternative —
a "Resume" press by default and an entry that only reads — is the behaviour this ADR replaces.

## D2 — A retry is for a failure a second POST can change, and three POSTs are the whole attempt

`copy.ts`'s `resumeRetry({ attempt, code, status, accepted })` answers the wait before the next POST, or `null` when
the attempt is over. There are three kinds of failure, and the third is the one a rule phrased as "transport and `5xx`"
leaves out:

- **A `4xx` ends the attempt at once**, and so do the machine's two `5xx` codes that name a wait rather than a failure:
  `draining` (503) and `disk_floor` (507). Each sentence says how long it lasts, and the same POST a second later earns
  the same answer. What is retried of the refusals is the machine falling over (`internal`, and the two a hub answers for
  a peer it could not reach).
- **No answer at all** — `code` and `status` `null` with `accepted: false` — where the request either never arrived or
  its answer was lost, which is the one failure a second POST can fix.
- **An accepted POST whose row settled in `error` or `stopped`** (`accepted: true`) is a **failed attempt** and is
  retried too. It is not a refusal: the machine answered `202`, and the failure arrived on the stream as the row's own
  next state. The attempt is the POSTs it makes rather than only the ones whose answers were lost, so this one spends a
  rung like a lost answer does — a session that comes back `stopped` did not come back, and its `status_reason` is what
  the next attempt is sent against.
- **Three POSTs, and no fourth.** The ladder is `RESUME_BACKOFF_MS`'s `1 s, 2 s, 4 s`, spent between POSTs, so the
  second wait is the last one a three-POST attempt can spend and the 4 s rung is the wait before a fourth that is never
  made. The ladder is written whole because it is one value with one meaning, and the third rung is what a rule that
  allowed a fourth attempt would need.

**The failure that matters is not a refused POST.** A resume answers `202` and the row goes `starting → error` on the
stream, so a page that only counted refusals would call a provisioning failure a success. The attempt's outcome is
therefore the **stream's**: `watchResume` resolves an accepted POST as `idle` (the session is back) or as a failure with
the row's `status_reason` (`error`, and `stopped` — the exit classifier calls a clean exit `stopped`, and a session
whose agent quits at once did not come back either). Nothing is sent while the row is `starting`: that request is
refused `not_resumable`, which is correct and is not news.

**A lost answer is not always a lost request.** A retry after a transport failure waits the ladder first, and if the row
has meanwhile left the two resumable states the machine took the POST — `idle` is the session back and `starting` is one
to watch — so the attempt becomes the watch rather than a second POST whose only possible answer is a refusal about a
session that is on its way back. `copy.ts`'s `resumeAfterWait(status)` is that rule, with its third arm for the case
that earns another POST: a row that is resumable again (or that the machine has moved somewhere a POST answers about).

## D3 — The failure is a dialog with the machine's words in it

When the ladder is exhausted, `copy.ts`'s `resumeFailure({ attempts, code, message, reason })` gives the dialog its two
halves: a sentence that says how many attempts were made and whether the machine refused them, and the machine's own
words under it — `code: message` when there was a refusal, and the row's **whole** `status_reason` when there was not
(an exit classifier's tail is several lines, so it is drawn in the box's own `pre-wrap` block rather than folded into a
paragraph; the badge's `headline` clipping is a badge's rule, not a dialog's). **Amended by ADR-0219 D3:** `name` is now a
required argument and the dialog's sentence names the session.

A `<dialog>`, following the delete confirmation's pattern (ADR-0133): the whole of what this entry produced is that the
session did not come back, it has to be dismissed before the operator types into a screen with no terminal, and Escape
closes it natively.

**The box's `boxNotice` stays for the press.** A resume the operator asked for by pressing Resume in the box is answered
where they pressed, with the API's sentence — that path is unchanged, and the dialog is the entry's alone.

## D4 — A resume at the cap stops a session, exactly as a create does

`http::sessions::resume` replaced its `live_at_cap` refusal with `room_for_resume`: the create's bounded
evict-and-retry loop (ADR-0024), one `evict_one` per turn of it. Everything the resume can be refused for now happens
**before** the transition and before any eviction, in the order the handler already had — drain, row, state, disk floor,
project refusals, then the cap — so nothing is stopped for a resume that cannot run. If nothing is idle, the answer is the
create's own `409 cap_reached` with the sentence that says so; `ApiError::cap_reached`'s shorter sentence retired with its
only caller.

ADR-0022 and ADR-0024 both recorded the asymmetry deliberately: the eviction belonged to "the request that asks for a new
slot". That argument does not survive this ADR, because the request that asks for a slot is now the one an operator makes
by coming back. The two answers are one policy again: the machine makes room, and says why when it cannot.

The row being resumed is not guarded for, and one eviction is enough only while nothing races it: it is `stopped` or
`error` when the handler decided to resume it and `oldest_idle` chooses from `idle` alone, so it is a candidate only if
a concurrent resume of it finished provisioning first. That same concurrent resume is the cost the loop accepts — this
call can find the machine full again (`starting` is live), have a third, innocent idle session handed to it, and stop it
before losing the transition and answering the row's state code. The create's loop pays the same price for the same
race.

## D5 — The victim is the machine's least recently active idle session, not "the last entered"

The ticket asks for "the last entered session" to be stopped, and this ADR does not implement that literally. The server
has no "entered" fact — `last_active_at` moves with a request, and viewing is a read — and only `idle` rows are
evictable, so a literal rule would need new state. Two shapes were available and both were rejected:

- **A client-named victim** (`POST …/resume?evict=<id>`, with the page remembering the previous entry in
  `sessionStorage`): a query parameter and one validation server-side, but the choice of victim becomes the client's,
  which is a second policy beside the machine's own, and a hub's forward would carry a session id the peer never saw.
- **A persisted "last opened"** (a migration, a mutating `POST …/viewed`, the greatest value as the victim): the heaviest
  of the three, and two devices watching two sessions overwrite one column — the fact is per-operator, and the machine
  has one row per session.

What runs instead is the rule the machine already has: the least recently active `idle` session, the same one a create
would stop. It is not "the last entered" in general — it is, in the case the ticket is about, because the session the
operator was in a moment ago is the one they were active in.

**The implications, accepted and written down so they are not rediscovered:**

- **Ping-pong.** Entering B stops A, entering A stops B. At `max_live_sessions = 1` every entry stops the other session,
  which is what "make room" means when there is exactly one slot.
- **Eviction ignores attached panes** — only the sweeper exempts them (ADR-0141) — so a session another device is
  watching can be stopped by an entry here.
- **`server_restart` stopped sessions are already resumed by the next boot's reconcile** (ADR-0053), so an entry's resume
  for one is a no-op that costs one request and one `409`-free transition.

## Consequences

- `crates/holosmith/src/http/sessions.rs` gains `room_for_resume`, and its `resume` no longer refuses at the cap.
  `crates/holosmith/src/http/error.rs` loses `ApiError::cap_reached` and keeps `cap_without_idle` (whose unit test is the
  one the retired constructor had).
- `crates/holosmith/tests/resume.rs`'s at-the-cap case became two: a resume at the cap **evicts and answers 202** (the
  target `starting` and then `idle`, the victim `stopped · evicted` with its `stopped_at` moved, the victim's log
  carrying `idle → stopped` with that reason), and a resume at the cap with nothing idle is still refused with the cap's
  code and sentence, with the row untouched and a running turn still running.
- `crates/holosmith/tests/eviction.rs` grows the resume's own victim rule: the least recently active `idle` session goes,
  the more recent one stays, the victim's backend is asked to snapshot and stop, the session that stayed is not called,
  and the target is `starting` on the 202.
- `scripts/verify.sh` grows `case_resume_at_cap_evicts`, a self-contained stub case beside `case_create_at_cap_evicts`:
  a create's eviction produces the `stopped · evicted` row, the resume answers 202 with `starting`, the victim's row and
  its replayed stream both say `evicted`, and the case leaves the slot holding a settled `idle` session for
  `case_exit_classification`. `docs/gate.md`'s serve count is 97 and its lifecycle row 23.
- `web/src/copy.ts` gains `autoResumeOnEnter`, `resumeRetry`, `resumeAfterWait`, `resumeFailure`, `RESUME_BACKOFF_MS`,
  `RESUME_ATTEMPTS` and `CLOSE_LABEL`, `web/test/copy.test.ts` five cases over them, and `web/src/main.ts` the one
  attempt per entry, the stream's watch and the failure dialog. `style.css`'s dialog rule is `.sheet-dialog` now that two
  dialogs draw it, and `sheetFailure` takes a `string | null` code so the page has one spelling of `code: message` — the
  row's notice, the box's and the dialog's — instead of a second one beside it.
- No config key changed: `docs/config.md`'s `max_live_sessions` row says a resume evicts too, and `GLOSSARY.md`'s
  **Resume**, **Cap** and **Evict** entries say the same.

## What this does not measure

- **No browser has drawn this.** The dialog, the one attempt per entry, the wait on the stream, the backoff and the
  reload semantics are browser facts, and the gate has no browser (ADR-0018's rule). `npm test` measures the pure rules —
  whether this entry resumes, what a retry is worth, what the row says once a wait is over, and what the dialog says — and
  nothing measures the wiring.
- **Whether a phone's tab restore behaves like a reload** is the same browser fact one step further; D1 says a reload is
  a new entry, and does not try to tell a restore from a first visit.
- **A POST whose answer was lost while the stream was down too**: D2's row check is the recovery, and it is a heuristic
  over a state the page read, not a guarantee.
