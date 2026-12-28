# The session screen's chrome is a back link, a badge and a key row

**Amended by ADR-0154:** a resume is **no longer only the operator's action**. Entering a session's screen resumes a
`stopped` or `error` session once, on this machine only, so "opening a screen is a read" no longer holds: the screen is
an entry, and a session whose container is gone comes back because the operator arrived. The row's and the box's buttons
stay for the press, which is what D3 decides below.

**Amended by ADR-0152:** the head and the key row are gone. D1's back link, project name and state badge are no
longer drawn, and D2's key row, its `keys.ts` and the pane seam's `blur`, `input` and `applicationCursorKeys` went
with it, so what this ADR says about arming, arrow spellings and focus-preserving presses describes a row the screen
no longer has. **ADR-0153 takes the page header too:** the session screen draws none, and the way back is a drag from
the left edge.

**Amended by ADR-0149:** nothing is drawn below the terminal. The machine's frames block and its placeholder are gone,
and the pane's own sentence is the row above the box rather than the row under it — so the only row beneath the pane is
D2's key row, which is the last row of the screen rather than one chrome row among several.

**Amended by ADR-0150:** the meta row of facts and the preview link it ended in are gone from the session screen, so
D1's "the meta row with the preview link ... stays where it was" no longer describes it.

**Amended by ADR-0147:** `transcript.ts` no longer exists. The file it names as the home of a screen's rules is
`web/src/copy.ts`, which keeps the sentences, labels and paths and loses the fold; `resumeOffered` and `stateText` live
there, and the scroll latch the composer's removal left behind (`web/src/scroll.ts`) went with the transcript.

ADR-0142 put the app's emulator behind one module and named this change as out of scope in one sentence: "The chrome's
**terminal keys** (Esc, Tab, Ctrl and the four arrows — ADR-0135 D6) and the composer's retirement". ADR-0135 D6 had
already decided the shape of the page — no prompt box, no steer, no send, typing happens in the terminal — and left the
composer standing. This is the screen that decision implied: the terminal is a component in a page rather than the page,
so what surrounds it is a way back, the state badge and its reason, the Changes sheet, and a row of the keystrokes a
phone's keyboard cannot produce. The composer goes, and Resume moves to the row it always belonged to.

## D1 — The chrome is a back link, a badge and a key row; the terminal is the page's body

**What stays.** The **state badge and its reason**, drawn from the row's `status` and `status_reason` by `stateText` and
patched by the same `session.status` write as before: it is the one part of the old screen that moves across intact.
The meta row with the **preview link**, the **Changes sheet**, the "Load earlier" button and the retiring transcript
stay where they were. The preview link and the sheet are not part of the terminal, and a screen that dropped them
because the transcript's block list went would take two reachable things away to remove a third that is still here.

**The way back is in the head, and it lets the keyboard go first.** It is an ordinary `<a href="/">` at the start of the
screen's one head row, 44 pixels tall because a thumb on a phone is what hits it, and it does not shrink: a squeezed
link wraps into two lines of escape text. Its click calls `blur()` on the pane before the navigation happens, because
**iOS leaves the visual viewport where the keyboard put it while a focused textarea keeps it there** — the emulator's
hidden textarea is such a textarea, so a page that navigated with the terminal still focused arrives shrunken and the
session list is drawn into half a screen. It is a click handler that lets go and nothing else: nothing is prevented, and
a middle-click or a browser back button is the browser's business.

**No page-level scroll, on this screen only.** The terminal scrolls its own scrollback and the transcript its own few
lines, and a page that also moved under a finger already scrolling the pane is two scrollers for one gesture. `body`
already has the visible page's height (`var(--screen-visible-height, 100dvh)`, ADR-0142 D5); what was missing is
`overflow: hidden`, and it is written as `body:has(> #app > .session-screen)` rather than as a class the screen sets.
The constraint decides the selector: every other screen **is** a document that grows and scrolls, so a class on `body`
is state a screen has to remember to remove — and the bug it leaves behind is on the *next* screen rather than on the
one that made it. `:has` is the sheet asking a question about the document it is styling, and a browser that cannot
answer it falls back to today's behaviour rather than to a broken page. The class is this page's in both of its
states, since a machine that did not answer draws the same full-height column (`#session-away`), and neither holds
content that a phone cannot fit: an away screen is four sentences and one link.

**The one child that can outgrow the column is the sheet.** With the page no longer scrolling, a Changes sheet folded
open above the pane could push its own buttons off a phone's screen — the pane keeps a floor (`min(12rem, 25vh)`,
ADR-0142 D5) and refuses to yield it. So the sheet is `flex: 0 1 auto; min-height: 0; overflow-y: auto`: it is the row
that gives way, and what it gives way to is its own scrollbar. The transcript below the pane already had that rule
(ADR-0142 D6).

**Rejected: a floating back button or a chrome menu.** There is one link, and a menu for one link is a second navigation
between the operator and it. **Rejected: keeping the page scroll and letting the pane take its floor.** A phone then
scrolls the whole screen to reach the bottom of a terminal that is itself scrollable, and the two gestures are
indistinguishable.

## D2 — The key row is seven keystrokes and one state, and its rules are a module

**Which keys, and why those.** Esc, Tab, Ctrl, the four arrows, and one key that asks the pane for the on-screen
keyboard back. The first two are what a TUI asks for most and a phone keyboard has no key for at all; the arrows are
the same fact one step further — a program's cursor is not reachable from a soft keyboard, and a terminal UI is mostly a
cursor; Ctrl is the only way a phone can produce a control byte (below); and the keyboard key exists because a dismissed
soft keyboard has no other way back: the emulator still holds focus after the phone's own dismiss button, so tapping the
pane again focuses an element that is already focused and asks for nothing. The key lets go and takes the focus again
inside one tap, which is the gesture both iOS and Android want before they will show a keyboard again. That round trip
is a browser behaviour and is not measured here.

**The row is drawn only for a session this machine owns.** A key writes into the pane, and a session on another machine
has none here — a hub forwards a request and its body, and a WebSocket upgrade is neither (ADR-0138) — so a peer's
session gets the sentence it already gets and no row of buttons that would write nowhere.

**An arrow is two spellings, and the mode is read from the emulator.** A terminal has a cursor-key mode (`DECCKM`)
that a full-screen program sets while it runs: in the normal mode an arrow is `ESC [ A`, and in the application mode it
is `ESC O A`. A TUI like pi sets the second, so a row that always sent the first would put the two characters `OA` on
the program's input instead of moving its cursor — the bug is not a wrong pixel but wrong input. The mode is therefore
read at the moment of the press, through the pane (`terminal.ts`'s `applicationCursorKeys()`, off xterm's own
`modes.applicationCursorKeysMode`), and never cached here: the program that asked for it is the program that can exit.

**The row's bytes go by `input(…, true)`, not by a write to the socket.** The alternative is a second way into the
session — the page composing bytes for the channel — and it would skip the pane's own path, which is what keeps one
input stream for one terminal. The library's `input` puts the bytes through `onData` as though they had been typed, and
its second argument is the one that says so: the data is treated as typed **only when the library is told it is the
operator's**, with `true` being the default and `false` reserved for bytes that are a feed rather than a keystroke
(which would skip the library's user-input behaviour). What `false` does *not* do is keep the bytes off the channel —
the event fires either way — so the argument is about how the library treats a keystroke, not about whether the session
receives it. The row passes `true` and says why where it does it.

**Ctrl is sticky, and "armed" means exactly one keystroke.** A phone keyboard produces letters and no control byte, and
there is no key to hold on glass, so a chord has to be a state: the button arms it, and the next keystroke the emulator
reports is turned into that keystroke's control byte — `c`/`C` → `0x03` (the byte the line discipline turns into
`SIGINT`), `[` → `0x1b` (`ESC`), `?` → `0x7f` (`DEL`), and any letter → `0x01`–`0x1a`. Then it is spent, always:

- **A keystroke with no control form is sent as it was typed, and still spends the arming.** Nothing is swallowed — a
  letter that vanished under a Ctrl that did not apply is a worse surprise than a Ctrl that did not apply — and the
  arming is not left waiting for the keystroke after it, which would turn a character the operator meant into a control
  byte they did not.
- **A key button lets the arming go and sends its own sequence untransformed.** An escape sequence has no meaningful
  control byte; the alternative is either a silently changed arrow or an arming that survives the button press.
- **A paste or an IME's composed word is not a chord.** The rule applies to exactly one character, and anything longer
  is sent unchanged.

**The arming announces itself, because two different paths change it.** A press of Ctrl changes it, and so does a
keystroke — the common case, since spending the arming is what the button is for — and only one of those has a button
in it. A paint written from the press handler therefore shows an armed key after the keystroke that spent it, and the
operator's next tap on Ctrl then *re-arms* what already looked armed: the exact failure rejected below, arriving through
the paint instead of through the state. So `Ctrl` has one private writer and a `watch` a paint subscribes to, only a
real change is announced, and nobody outside the class writes `aria-pressed` from a handler.

**A press must not cost the pane its focus.** A `<button>` takes focus on the way down, and a phone gives it the focus
by blurring the emulator's hidden textarea — which dismisses the soft keyboard the operator is typing on, so Esc would
leave them in the state the ⌨ key exists to recover from. The row therefore cancels the `pointerdown`'s default instead
of taking focus and handing it back: the keyboard **survives** a key press, and a key pressed while no keyboard is up
does not **open** one, because nothing on that path asks for focus. `focus()` after the byte — the other shape available
— is wrong for this row in the direction that matters: it would open a keyboard for an operator who pressed Esc to reach
a program. The ⌨ key is the row's one press that does ask, and it asks by letting go and taking focus again.

**The rule is a module, because a browser cannot measure it.** `web/src/keys.ts` holds the row's list, what one key
sends, what a control byte is and the arming's state machine, and `web/test/keys.test.ts` drives all four with no DOM
(ADR-0018's rule, one screen over): what a screen can *show* of these rules is a label, and what can go wrong is only
visible in the program on the other end of the socket. The arming's *announcement* is deliberately one of the measurable
parts rather than a listener nobody asserts — a stale `aria-pressed` is a rule a test can only hold if the rule is the
module's — and `main.ts` draws the buttons, reads the mode at the moment of a click, and never touches the arming's
state.

**Rejected: a key that sent text rather than a byte.** The pty is a terminal, so what a program reads is a byte: a key
that sent the three letters `Esc` would type them into the prompt instead of leaving it. **Rejected: Ctrl armed until
it is pressed again.** An arming outlives its keystroke that way, and the operator sees a control byte where they typed
a letter long after they stopped thinking about Ctrl. **Rejected: a second `POST` route for the keys.** That is the
composer's shape again — a request that composes a keystroke — and ADR-0135 D6's constraint is that one process has one
input.

## D3 — The composer goes, and what survives of the abort ladder is rung 2 and Ctrl-C

**Deleted, whole.** `composerSection` and its textarea, its four buttons, `post()` with its resume-and-retry ladder, the
`waitIdle` poll that bounded it, the state notice, and `affordances` with its four-field matrix. `web/src/style.css`
loses `.composer`, `.actions` and the `textarea` rule with them. `transcript.ts` keeps everything else: the fold, the
blocks, `previewShown`, `stoppedDetail`, `expiryText`, `budgetNotice` and the rest, because the transcript retires in
its own change (ADR-0135) and the spend line in another.

**What survives is a rule, and it moved to the row that acts on it.** `affordances` answered four questions and only
one is still a question a screen asks: **Resume** appears in the two states the transition table has a `resume` row for
(`stopped`, `error`) and nowhere else. It is a row action and not a terminal one — a resume is a request about a session
whose container is gone, not a keystroke — so `transcript.ts` exports `resumeOffered(state)`, `main.ts` draws the button
as the row link's **sibling** (a button inside an `<a>` is invalid nesting and the tap would navigate), and
`patchRowState` patches it with the same write that patches the badge, the retention line and the trash. Its request is
the plain empty-body `POST /api/sessions/{id}/resume`, its accessible name carries the row's id (`resumeSessionLabel`),
and a refusal is its own sentence under the row's facts. **Amended by ADR-0219 D3:** the accessible name carries the
session's name (`resumeSessionLabel(name)`), not the row's id. The 202 carries the row, now `starting`, so the row is patched
from it and its stream opened: a stopped row has no stream (only a live state does), so the answer is what puts the
provisioner's steps on screen.

**Amended by ADR-0145:** Resume is on a session's own screen as well, in the box a session with no terminal draws, and
the request is one spelling (`main.ts`'s `postResume`) shared by the row and the box. The rule that draws it is still
`resumeOffered`, and delete stays the row's.

**The abort ladder keeps rung 2, and the page climbs nothing.** ADR-0020's ladder is the server's and this change does
not touch it. What the page did with it — a button that posted `/abort`, and the resume-and-retry ladder around it — is
gone, and that is not a loss of capability. **Rung 1 has no command channel to ask**: `clear_queue` and `abort` are
requests to an agent on a protocol, and a session whose agent is on a terminal answers both with
`backend/docker.rs`'s `NO_PROMPT_CHANNEL` sentence (ADR-0137), so a climb on such a session goes straight to the grace
and then to rung 2 (ADR-0141 states the same fact from the sweeper's side). **Rung 2 survives and is still climbed** by
the three things that end a turn without a keyboard: the delete of a `running` session, the disk cap, and the token
budget, all through `Ladder::end_turn` or `climb`. **And the operator's cheap path is Ctrl-C**, one byte the kernel's
line discipline turns into `SIGINT` for the program that owns the terminal: nothing in the server is asked, nothing
escalates and no grace is waited out, so it is cheaper than either rung for the same ending.

**The Changes sheet's two prompts stay.** "Have the agent commit" and "Resolve the conflicts" are the sheet's own
actions (ADR-0064 D10, ADR-0067) rather than a second prompt box, and they are not part of this change: a session whose
agent is on a terminal answers that route with its own sentence, which is the sentence the sheet shows.

## D4 — The column does not scroll, and none of that is measured

The screen is a column of fixed chrome with one flexible row — the pane — and the key row is pinned under the row it
types into. **Nothing about the layout is measured**: a phone's keyboard, the safe-area insets, a row of eight keys
scrolling sideways on a 375-pixel screen, `:has` and the sheet's own scrollbar are browser facts, and the gate has no
browser (ADR-0018's rule, one screen over). What is measured is what a node test can fail on: `keys.ts`'s four rules
(`web/test/keys.test.ts`, fourteen tests — the announcement is two of them), the pane's three new members and its interface
(`web/test/terminal.test.ts`), the row's resume rule and its per-row accessible name (`web/test/transcript.test.ts` in
place of the affordance matrix), and the app's own build (`npm run build`, which typechecks).

**Rejected: measuring the row through a simulated DOM.** It would need a dependency the app does not have, and what it
would measure — that a button's handler calls a function — is the part least likely to be wrong.

## Consequences

- **Two files arrive and two shrink.** `web/src/keys.ts` and `web/test/keys.test.ts` are new; `main.ts` loses the
  composer and gains the key row, the pane's handle and `sendResume`; `terminal.ts` gains `blur`, `input` and
  `applicationCursorKeys` — the seam is nine functions now, and its doc comment says so; `transcript.ts` loses
  `affordances` and gains `resumeOffered`, `RESUME_LABEL` and `resumeSessionLabel`. `style.css` loses the composer's
  three rules and gains the row's, the sheet's yielding and the body's no-scroll rule.
- **The bundle does not move**: 392.9 kB of JavaScript (104.5 kB gzipped) and 13.6 kB of CSS, against ADR-0142's 393 kB
  and 13 kB — a composer's worth of DOM swapped for a key row's.
- **`scripts/verify.sh` gains nothing and needs nothing.** It asserts no session-screen DOM needle: the shipped-bundle
  case reads `index.html` and the manifest, and the terminal's own cases are the artifact's and the container's.
- **The screen composes no keystroke and no prompt of its own any more.** The pane's channel, the Changes sheet's own
  three requests and the row's resume are the whole of what an operator can make it do — and the third of those is on a
  different screen.

## What this does not measure

- **No browser has drawn this page.** The row's height, its sideways scroll on a narrow phone, `:has`, the Changes
  sheet's own scrollbar, the safe-area insets and the iOS keyboard's effect on the visual viewport are all browser
  facts. The three that matter most are the `blur()` before the way back, the keyboard key's let-go-and-take-focus
  round trip, and a byte key's cancelled `pointerdown` keeping the textarea focused — and all three are unverified on a
  device, including the sub-question the last one turns on: whether a cancelled pointer event still delivers the click.
  If one of them went the other way the row would be silent, not merely awkward.
- **Whether a real TUI wants these keys.** That pi sets application cursor keys, and that `ESC O A` moves its cursor
  where `ESC [ A` does not, is a fact about pi's terminal handling rather than about this page.
- **The key row's ergonomics**: eight 44-pixel buttons and one horizontal scrollbar is a judgement, not a measurement.
