# The Service screen is one button and a status line, and a promotion's log is one run's

**Renamed and redrawn by ADR-0160:** the screen is the app's **update** screen at `/update`, reached from the app bar's
gear, and its two lettered blocks are the design's `Running here` and `Candidate` cards. Every rule this ADR decided
still holds — the one button, the one status line beside it, the log's lines only while a run is going, the ending's
composed `detail` with the log's path under it, and the refused-press notice — and what changed is the words (every
sentence an operator reads says "update"; the machine and `scripts/deploy.sh` still say "promotion") and the page's
own shape. The Computers screen's card that linked here went with the screen.

ADR-0110 shipped the Service screen with nine things on it: a heading, the live version, the machine's drain, the
candidate, a button, a paragraph stating the wait before the press, the sentence that says why the button is off, the
press's refusal, and a job block with its own heading, last lines, ending sentence and the report's `detail`. Nine is
more than a job that is one button and a log earns, and two of them were the same fact in two places: the version is
already in the page header the screen shares, and the ending's sentence and the report's `detail` were a second telling
of what the status line exists for. This ADR cuts the screen down, gives the one line a table of its own, and makes the
log **one run's** rather than a file every run appends to.

## D1 — the screen is the header, the candidate, the button, one status line, the detail and the log

**What is drawn**, top to bottom: the shared page header and nav (ADR-0017: every screen but a session's draws them,
and the header carries the version), the section's own **`<h2>Service</h2>`** — every screen's section keeps its `h2`
(`Sessions`, `Computers`, `New session`), and it is what says which screen this is — the **candidate line** —
`` `master` is <commit> (<tag>), and the tree is clean `` — the **press row** (the button, the spinner and the one
status line), the sentence that says why the button is off when it is off (`promoteOffered`), the press's refusal
notice, the report's `detail` as its own bordered block with the log's path under it when the run failed, and the log's
last lines in a `<pre>`.

**What goes.** `liveText` and `.service-live` (the version is in the header, which a promotion's restart refreshes on
the next load like everything else); `PROMOTE_WAIT`, the paragraph that stated the wait before the press;
`JOB_ACCEPTED` and `JOB_RUNNING`, the job block's heading; `endingText`, `gateText`, `ENDINGS` and `UNKNOWN_ENDING`,
the ending's sentence and the gate's record clause; and `.service-drain`, the drain's own line.

**The drain reaches an operator one way now**: `promoteOffered`'s `PROMOTE_DRAINING` sentence, when it withholds the
button. A draining machine's screen is not a place to read a status line about the drain — it is a machine that will
not take the press, and the why sentence is where the app says that everywhere (`createOffered`, `resumeOffered`,
`hostForceOffered`). `copy.ts`'s `drainText` stays for the session screen, which still draws the machine's line above
its box.

**In that one arm, and only that one.** `promoteOffered` answers the hub first and a job under way second, so the drain
sentence is reachable on a machine that is not a hub and has no promotion running: a draining **hub** says it is a hub,
and a draining machine with a job under way says one is running, and neither says the machine is draining. That is the
order ADR-0110's rule had and this ADR keeps — the larger fact first, because a hub promotes nothing at all and a job
under way is the thing the page is watching — so the drain sentence is the arm that is left rather than a line every
draining machine's screen shows.

**The detail block is kept and given its own place.** It is `report.detail`: the run's own composed sentence for its
ending — a refused gate's exit status and what the script put back, or why the promotion failed — and never a tail of
a child's output. `scripts/deploy.sh` composes it from this run's own facts and leaves the gate's lines in the log (its
header says so twice, and its `refused` ending sends the reader there). The block is bordered and
`white-space: pre-wrap`, and **a failure names the log's path under the sentence**: `detailBlockText`'s rule, and the
thing that makes the status line's "see the log" point somewhere once the run is over and no lines are drawn (`D4`).

**The wait is no longer stated before a press.** `PROMOTE_WAIT`'s "about 45 minutes" was the only place the page said
how long a promotion takes, and the status line's running sentence (`D2`) does not carry a duration. What a press
costs is described where a promotion is, and restating it on this screen every load was one of the nine things this
ADR removes. A status line that counted up would be a clock this page has no honest source for: `since` is the last
report's, and a report the previous release's job wrote has none.

## D2 — one status line, one pure function, three sentences

`web/src/service.ts`'s `statusLine(waiting, report)` is the whole rule, and it answers two values — the text and
whether the spinner turns — or `null` for a machine the page has heard no job from:

| what the page holds | the line |
| --- | --- |
| a `202` whose report it has not seen yet (`waiting`), or a report saying `running` | spinner + **Promotion ongoing...** |
| a report saying `live` | **Promotion complete, reload the page.** |
| `refused`, `could-not-verify`, `failed`, or a state this build does not know | **Promotion failed, see the log for more info.** |

A state from a newer release is the failure sentence rather than a throw: the report is a file, and a phone is better
told to read the log — where the new word's own explanation is — than handed a blank line. The button is disabled
while a job is under way (`promoteOffered`'s rule, as before), and the running line says so too, so the disabled button
and the moving line are one fact.

**Amended by ADR-0181:** the ending's sentence names the way back to the machine instead of a reload — **Update
complete. Leave this screen and come back to see the machine it left behind.** — because a page's press no longer loads
a document, and the gear's one item is a `noop` on the screen it leads to.

**The spinner is the app's first animation**, and it is written as one: a `.service-spinner` rule with a
`@keyframes`, and a `@media (prefers-reduced-motion: reduce)` block where the animation stops and the text stays. A
line of text alone over a three-quarters-of-an-hour job reads as a page that stopped, which is why the motion is there
at all; an operator who asked for no motion gets the sentence and no turning. The text carries `aria-live="polite"` and
the row carries `aria-busy` while the spinner turns, so a phone defers the running sentence and announces the ending
when the run stops.

## D3 — the log is one run's, and the file says so

`<data>/update.log` was opened with `StandardOutput=append:` and `StandardError=append:`, so every promotion's output
sat on top of every earlier one's. `GET /api/update` answers that file's tail, so a page that cleared its view on a
press would still render the previous run's lines above the new run's until a hundred more pushed them out.

**Both output properties are `truncate:` now.** systemd cuts the file when the unit starts, so the file is the run the
page is watching and nothing else: one log per promotion, no window in which two runs' lines are one screen, and no
race on the page's side. A press that loses to a running job (`update::Answer::AlreadyRunning`) starts no unit and
therefore truncates nothing — the running job's file and its lines stay exactly where they were, which is the other
half of the same property.

`truncate:` and `append:` are one release's file-connection spellings — systemd 240's — so `update::FLOOR` stays
**240** and `update::below_floor`'s sentence names the spelling the argv now asks for. `docs/requirements.md`'s systemd
row states the same. That the two arrived together is the documentation's claim and not this repository's measurement:
ADR-0110's Fact 2 quotes `NEWS` naming the `append:` parameters, and a 239 is not a machine this tree can ask.

**What does not change**: the report file (`<data>/update.json`) still persists across runs and is still relayed with
the log's last lines added, and `POST`, `GET` and `GET /api/update/candidate` keep their shapes, their order of
refusals and their sentences. What changes is what the sentences claim the log is: `update.rs`'s module header,
`LOG` and `FLOOR` docs, `below_floor`'s sentence, `http/update.rs`'s `LOG_LINES`, `LOG_BYTES`, `tail` and `last` docs,
the press's floor comment, `docs/requirements.md`, `tests/update_api.rs`'s `append:` assertions, and
`scripts/verify.sh`'s `case_web_update` — whose `systemd-run` stand-in now opens the log with `>` and whose two argv
assertions name `truncate:`. ADR-0110's own measured history is left as it was measured; this file is where the
spelling moved.

## D4 — the screen shows the machine's run, and a finished run's lines are not drawn

**The page renders lines while the report says `running`, whoever started it.** `jobLines` is the rule, in
`service.ts` where `npm test` sees it: a reload in the middle of a gate, or a phone that discarded its tab, attaches to
the run the machine is doing instead of going blind, and a second phone's press is visible on the first phone's screen.

**A fresh visit that finds no job under way draws no lines at all**, although `GET /api/update` still answers the
finished run's tail from the file it left on the disk. The status line and the `detail` block — with the log's path in
it when the run failed (`detailBlockText`) — are the ending; the log was the run's while it ran, and lines under
"Promotion failed" would be the same failure twice with no way to tell that they are the last run's.

**The log's path is what a failure names, and the next press is what takes that log away.** `truncate:` cuts
`<data>/update.log` when the next unit starts, so a failed run's block points at a file that is readable until the next
promotion begins and not after: the press the failure block invites is the press that destroys the evidence. That is
the accepted loss of one file per run — a log kept across runs was the window ADR-0110's screen had to render around —
and it is why the block carries the path rather than a tail: the log is one run's, so it is the reader's while it
lasts.

**The press clears what was drawn, and only an accepted press does.** A `202` sets `accepted`, and while that `since`
has no report of its own the page draws nothing from the previous one — no lines, no `detail`, and the running status
line. A refusal (`409 update_running`, `403 update_disabled`, `422 stale_candidate`, `409 not_deployed`, or no answer)
takes nothing back: a refused press must not hide the lines of the job that is already running.

**Whose facts the button's rule reads.** `promoteOffered` needs the machine's `role` and whether it is `draining`, and
both are the load's health answer. The version line went with them: the screen no longer re-reads `/api/health` when a
job stops, so a failed run that left the machine draining is a fact the **next reload** shows. A press before that
reload is not offered-with-no-reason: it starts the candidate tree's own `deploy.sh`, whose drain phase refuses a drain
already in progress, so the machine's own sentence is what the operator reads. That is the cost the removed re-read
bought, and it is accepted the same way the killed job's spinner is.

**Amended by ADR-0181:** that fact is a **draw**'s now and not a reload's — every press and every back press reads
`/api/health` again — so leaving this screen and coming back shows a failed run's drain. What the amendment does not
change is the cost above: nothing re-reads the machine when a job stops.

**Known cost, unchanged:** a job that is killed leaves `running` in the report file until the next run seeds it, so the
spinner turns with no new output until the page is reloaded. The log no longer moving is the signal, and `running` is
the last thing the machine wrote.

## What this supersedes, and what stands

**ADR-0110's "what has landed" paragraph** described the Service screen as it shipped, and its `append:` argv and
measured Fact 2 are the record of what was measured when it was measured — both stay. What changes is the claim they
make about the shipped design, and this file is now that claim: the screen is one button, one status line and one run's
log, and the job's output is truncated per unit start rather than appended across runs. Everything else ADR-0110
decided stands unchanged — the tailnet as the authority (D1), the gate as the acknowledgement (D2), the candidate as a
clean `master` (D3), and the transient user unit with its `--collect` lock, `WorkingDirectory=` and `UMask=` (D4).
ADR-0125's floor question stands too, with `truncate:` where it used to say `append:`.

**What this ADR does not touch**: the report file, the three routes and their refusals, the candidate resolver, the
launcher's lock, and the log's `0600` mode. The mode's measurement is ADR-0110's Fact 2 and stands for both spellings:
what decides it is the unit's `UMask=0077` and the `0666` create mode, not which of the two prefixes names the file,
and the `truncate:` change is a spelling rather than a mode change for that reason.
