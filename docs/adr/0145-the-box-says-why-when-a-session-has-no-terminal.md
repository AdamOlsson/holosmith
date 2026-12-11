# The box says why when a session has no terminal, and keeps the record under it

**Amended by ADR-0154:** the box's Resume is no longer the only way a session's own screen brings one back — entering the
screen resumes it once, and a failure is a dialog with the machine's words in it. D4's button and its `boxNotice` stay for
the press, which is the path an operator makes deliberately.

**Amended by ADR-0152:** the key row that D5 draws and hides is gone, so nothing is drawn under the box and a state's
sentence is the whole of what a box with no terminal says.

ADR-0143 made the session screen a page around a terminal and moved Resume to the row, with one sentence for the
reason: "a resume is a request about a session whose container is gone, not a keystroke". ADR-0142 D6 decided what an
*ended* terminal looks like — the record is sent and "the screen stays", with a sibling sentence saying a resume gives
the session a terminal again. Both were about a screen whose box is a terminal. Four states have no process behind
them at all — `starting`, `stopped`, `error` and `deleting` — and those boxes said one thing for four different
situations: the pane route's `no_terminal` refusal arrived as `PANE_UNSERVED` ("the machine opened no pane for this
session: a session that never launched has no terminal, and a resume gives it one"), which offers a resume to a
session that is already starting and says nothing about what happened to the other three.

This is that screen: the box says why, offers the one action the transition table allows, and keeps the recorded
screen where the route still serves it.

## D1 — The box is the sentence and the screen, in one element

`div.terminal-pane` is the screen's flexible row and stays so (`style.css`, ADR-0142 D5). What changes is its
interior: it is a flex **column** of two rows now —

- `.box-head`, `flex: none`: the sentence the state earns, the machine's reason in full for a failure, and the one
  action beside them. Its padding lives on its children, because a live session's head has every child hidden and must
  cost the column no height at all.
- `.box-screen`, `flex: 1 1 auto; min-height: 0; overflow: hidden`: the element the emulator is opened into, and
  nothing else. The fit measures *this* box, so a head that appears under a running pane shrinks the grid rather than
  drawing over it — the `ResizeObserver` on the element `terminal.ts` was handed is what re-fits it.

**Why one element and not a notice over the box.** The ticket's constraint is that the pane and these sentences are
the same box, and the two shapes it rules out are exactly the two the tree had: a sentence *beside* a box (today's
`#terminal-notice`, which leaves an empty black rectangle under it, or a stale one under a sentence) and a sheet over
a terminal. A sentence at the top of the box is neither, and it is where the operator is already looking.

**A box with no screen is the height of what it says.** `.terminal-pane.no-screen` is `flex: none; min-height: 0`: the
floor the pane keeps (`min(12rem, 25vh)`) is a *terminal's* claim on the column, and a sentence does not need it. Set
by `drawBox` from the rule's answer, so `starting`, `deleting` and a peer's session have no screen, and a phone does not
get a sheet of paper with one line at the top of it. A *live* peer's head is empty too — this machine's rule has no
sentence for a state it does not run — so that box is no box at all: the sentence is `paneElsewhere`'s, in the sibling
notice below it (see *Out of scope*). The one path that decides it outside that rule is a handshake the machine refused
(`giveUpScreen`), and it goes through the same `showScreen` helper for the same reason: the flag, the box's height and
the row of keys have to agree about whether there is a screen.

## D2 — One rule decides the sentence, the action and the machine's line

`transcript.ts` gains `paneText({ status, reason, draining }): PaneText` — `sentence`, `detail`, `resume`, `drain` —
with the sentences as named constants (`STARTING_NOTICE`, `STOPPED_NOTICE`, `ERROR_NOTICE`, `DELETING_NOTICE`), the
same shape `stateText` and `stoppedNotice` have. It is a pure function with no DOM, and `web/test/transcript.test.ts`
has one case per state and per reason.

**`sentence` is `null` for exactly `idle` and `running`** — the two states a container is up and drawing in — and it is
deliberately not "has no terminal": a `stopped` or `error` session may hold a recorded screen (D3), and one that never
launched holds nothing at all. The route answers which, and the box says the sentence either way.

**Three sentences are reused rather than rewritten.** A stopped session whose reason is `evicted`, `idle_stop` or
`disk_quota` shows `stoppedNotice`'s own words — the same sentence its row shows — because the operator reads "nothing
was deleted" the same way on a row and on the screen it opens, and the fix is what differs. `resume` is
`resumeOffered`'s answer and nothing else, so a state that gained or lost a `resume` row in the transition table would
gain or lose both buttons at once. `STOPPED_NOTICE` is the sentence for every other reason — a `pi_exit`, a forced
abort, a drain that restarted the machine, a stop with no reason — and it claims only what a stop keeps ("its work is
kept"), because `stoppedNotice`'s silence about those reasons is a decision and not an oversight.

**`error`'s reason is the box's, whole.** The badge clips a reason to one line and 48 characters (`headline`,
`REASON_MAX`) because a badge is one line; an exit classifier's tail is several lines of the container's own words, so
`detail` carries them unclipped and `.box-detail` bounds them with its own scrollbar. The sentence is the state's and
the reason is the machine's: mixing them into one paragraph would put a stack trace inside a sentence.

**The drain is the machine's and `drainText`'s.** A draining machine says so on a session's screen too, drawn above the
box and from the health answer the page was served — for every state, because an `idle` session on a draining machine
is about to stop under the operator — and only for a session this machine runs: a peer's session is the peer's, and this
machine's restart says nothing about it. The sentence moved from `service.ts` into `transcript.ts` with this change and is
still one function: two screens draw it, and `transcript.ts` is where every sentence a screen shows lives. It also
cannot be imported *into* that file — the app's modules are imported without extensions for Vite, and node's ESM
resolver (which `npm test` runs) needs one — so the shared sentence is where both screens are, not pulled in.

## D3 — The recorded screen is kept, and the rule owns the sentence about it

**What the route does.** A `stopped` or `error` session whose terminal launched still answers a pane: the backend
returns the *ended* terminal on purpose ("a handle on an ended terminal is what lets a pane read the session's recorded
screen and then be closed, which is the operator coming back to a container that exited hours ago", ADR-0140), the
route streams the whole record and closes with `1000`. `starting`, `deleting`, and a stopped or error session that
never launched answer `409 no_terminal` instead.

**So the box asks, and the route decides.** For a live state the box is the terminal. For `stopped` and `error` the
pane is opened under the sentence, and whether there is a record is the route's answer: bytes arrive and the record is
drawn, or the handshake is refused and the box is the sentence alone (`.no-screen`). Nothing is guessed from the row —
"this session never launched" is not a fact a status carries.

**This is the reversal, and it is deliberately a narrow one.** ADR-0142 D6's "the screen stays" is superseded in one
respect: the box a stopped session draws now opens with a sentence that says what happened, where it used to be the
emulator with a sentence about it in the sibling notice. The record itself is **kept, not retired** — it is drawn
under the sentence, and a reload of a stopped session's screen draws it again. ADR-0143's "Resume is a row action and
not a terminal one" is reversed too, and reasonably so: the screen that says "a resume provisions it again" is where the
operator acts on it, and the request is one spelling shared with the row (D4).

**One sentence, and the pane's close is not a second one.** A `stopped` session's pane closes with `1000` *after*
sending its whole record by design, so `PANE_ENDED` would be a second sentence about the same moment. `openTerminal`
therefore reports through a callback (`PaneNews`) with one channel per kind rather than writing into a notice itself:
`ended()` is the terminal's own ending, `says()` is everything about the connection (`1013`, `1003`, `1011`, a dropped
socket), and `refused()` is the machine opening *no* pane — a handshake that never upgraded, which is a session that
never launched rather than a connection that dropped. **`says()` never consults the state and speaks in every one of
them; `ended()` and `refused()` consult it, because the four states with a sentence of their own have already said what
they have to say in the box's head.** `PANE_ENDED` is suppressed where the rule has a sentence of its own, because the
record's close is the moment that sentence already describes; what is left for it is the live state whose terminal ended
before the `session.status` frame that explains why arrived. `PANE_UNSERVED` is written only where the rule's sentence
is `null` — a live `idle` or `running` session whose terminal never launched — for the same reason: a `stopped` or
`error` box's head says what became of that session, and offers the resume in a button where the sibling notice offered
it in words. `refused()` gives the emulator back whatever the state says, because nothing will ever be sent to it. A
later frame with a sentence of its own takes the notice back — the notice carries whether the state owns its sentence —
and leaves a connection's sentence alone, because a pane that dropped is still dropped whatever the row says. The
connection's sentences speak in **every** state, because a pane that fell behind is `1013` — "Leave this screen and
come back to read the record again", the wording ADR-0181 gave that sentence — and that is the only way back to a
truncated record, which is exactly what a stopped session's whole-record replay produces on a phone. A suppression
wider than those two would swallow that recovery sentence on the two states this screen exists to serve, and leave a
lagging phone with half a record and nothing to do about it.

**A state with no terminal at all lets the pane go.** A resume pressed in the box moves a `stopped` session to
`starting`, which has nothing to draw: the handle gains `close()`, which closes the socket, disposes the emulator and
empties the box's screen, and explains nothing — a close this page caused is not news. Without it the previous
terminal's record would sit under `starting`'s sentence as exactly the stale screen the ticket ruled out.

## D4 — Resume is in the box and on the row, and it is one request

`main.ts` gains `postResume(host, id): Promise<ResumeAnswer>` — the empty-body `POST /api/sessions/{id}/resume` with
the two headers every mutating request carries — and both callers use it: `sendResume` for a row (which patches the row
from the 202 and opens its stream, because a stopped row has none) and the box's button (which patches the screen's own
state, and whose screen already holds a stream for every state, so the stream's `session.status` frame says the same a
moment later). A second copy of that `fetch` is the review finding this avoids by construction.

**The box's button is named per session** (`resumeSessionLabel`), as the row's is, and a refusal is the API's sentence
drawn where the operator pressed (`code: message`), because "a slot is taken" and "the disk floor" are what they act
on.

**Delete stays the row's.** The ticket allows resume *or* delete for a failed session, and this screen offers resume
only: a delete is asked for and confirmed on the row the session is listed under (ADR-0133), it snapshots uncommitted
work first and asks a second question about it, and a screen whose purpose is to get a session back is the wrong place
to remove one. The gap is not a loss of capability — the row is one tap away, and it is the same row that was opened to
get here.

## D5 — The keys are drawn where typing reaches a terminal

The key row is the keystrokes a phone cannot type, and each one is a write into the emulator (ADR-0143 D2). A session
with no terminal has nothing to write into, and a stopped session's record is a *dead* pty — a key pressed into it is a
byte into a socket that has closed. So the row is drawn exactly where the box is a live terminal — the rule has no
sentence *and* there is a screen for it, both decided by the one writer `showScreen` — and it goes for all four states,
including the two that keep a record. That is the same rule the row already followed for a session on another machine,
one state over.

## What this does not measure

- **No browser has drawn this box.** The head's height against a phone's pane floor, a record that shrinks when a
  sentence appears above it, the fit that follows it through the `ResizeObserver`, `.box-detail`'s own scrollbar and
  `no-screen` on a small portrait phone are browser facts, and the gate has no browser.
- **Whether a resume pressed mid-drain behaves.** A `stopped · server_restart` row is one the startup reconcile brings
  back by itself, and the box offers Resume there anyway because the transition table does — a press that lands while
  the machine is draining is the cap's refusal or a container the restart takes. Nothing here measures that race.
- **The record's readability under a sentence** is a layout claim, not a measured one: on a short screen the head takes
  most of the pane's floor and the record gets the rest. The fallback (the record behind a disclosure inside
  the same box) is not taken here because it is a second control on a screen whose subject is a sentence.
- **A drain line on a page that was already open.** The line is drawn from the health answer the page was served, read
  once at load; nothing on this screen re-reads `/api/health`, and the Service screen is the one that keeps the fact in
  `machine` and redraws it. So a page loaded before a promotion starts draining the machine does not learn it from this
  line — it learns the stop from the session's own `session.status` frame (`stopped · server_restart`), which is the
  state's sentence and is the decision here. A second fetch on a session's screen would be a second reader of a fact the
  Service screen already owns.

## Consequences

- **The rule is measured, the wiring is not.** `web/test/transcript.test.ts` gains eight cases — one per state, the
  three borrowed `stopped` sentences and the fourth that covers the rest, the whole tail a failed session shows, the
  resume rule against `resumeOffered` in all six states, and the drain line against `drainText` — and
  `web/test/service.test.ts` loses the two drain assertions that moved with the function. `npm test` is 201 cases.
- **The bundle moves by a sentence's worth**: `web/dist`'s JavaScript is 395.5 kB (105.3 kB gzipped) and its CSS
  14.1 kB, against ADR-0143's 392.9 kB and 13.6 kB.
- **`main.ts` gains a writer and narrows a claim**: `drawBox` is the box's one writer for the *state's answer*, called
  by the first paint and by `showState`, and the screen it draws or hides it draws through one `showScreen`, which the
  refused handshake (`giveUpScreen`) calls too — the state itself keeps `showState`'s single writer, which is ADR-0135's
  invariant. `showScreen` is also the row's one writer of `[hidden]`, from the screen it just decided and the state's own
  answer its caller hands it, so a screen and the keys under it cannot disagree. `openTerminal` reports through
  `PaneNews`'s three channels and its handle gains `close()`; `keyRow`'s element is created once and hidden rather than
  appended per state; `sendResume` loses its own `fetch` to `postResume`.
- **`transcript.ts` gains an import-free rule and `service.ts` loses `drainText`**, which two screens now draw from
  the file every sentence lives in.
- **No Rust changes, and `crates/holosmith/tests/resume.rs` is untouched.** The route, the recording and the close
  codes are what they were; the client stopped asking for a pane in two states and started saying why in four.
- **`scripts/verify.sh` gains nothing**: it asserts no session-screen DOM needle, and the terminal cases it does run
  speak the socket by hand rather than through the app.

## Amendments this record makes

- **ADR-0142**'s out-of-scope list named "a pane drawn from a session's state rather than attempted against the
  route", and its D6 named the pane's end as "the screen stays" with a sibling sentence. Both now point here: the
  sentence is a state table's and it is *inside* the box, and the route is still the thing that answers whether a
  record is drawn.
- **ADR-0143** named Resume as a row action and not a terminal one. Its own file carries the pointer: the same rule
  now draws a second button on a session's screen, and the request is spelled once.
- **ADR-0022 and ADR-0135** carry the same claim — Resume is a row action, in 0135's D6 and in 0022's amendment
  above it — and each file now has the pointer too: the box's button is the second caller of `resumeOffered` and
  `postResume`. Nothing else about the way back moved.

## Out of scope, by name

The transcript's retirement and its paging; the spend line, the badge and the preview link; a delete from this screen;
a provisioning step's progress line in the box (`starting` says it is being provisioned and not which step it is on);
the peer's box for a *live* session, which is still its `paneElsewhere` notice and no box at all; and the record's
cost in bytes, which ADR-0140 decided and which this change does not reopen.
