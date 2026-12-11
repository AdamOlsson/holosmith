# A finger scrolls the pane the way the wheel does

ADR-0153 said that leaving the pane alone under a finger is right because "the terminal scrolls and selects under the
same finger". Neither half was true. `@xterm/xterm` 6.0.0 has no touch path at all, so on a phone the agent's screen
could not be moved: a desktop operator scrolled through a session with a wheel and the same session on a phone was a
still picture of whatever pi had last drawn. This makes a drag into the wheel it would have been, so the pane keeps one
answer to what scrolling means.

## D1 — The wheel, not a scroll of our own

**What the library does, read out of the pinned source rather than assumed.**

- **No touch path exists.** No `touchstart`, `touchmove` or pointer handler is registered anywhere in `browser/` or the
  scrollbar code. The viewport is VS Code's `SmoothScrollableElement` (`browser/Viewport.ts`), a custom scrollbar widget
  inside the pane's root, and its only input is a `wheel` listener
  (`vs/base/browser/ui/scrollbar/scrollableElement.ts`). The `.xterm-viewport { overflow-y: scroll }` rule that is still
  in `xterm.css` belongs to a div the library now creates empty, so it scrolls nothing. **Native scrolling is therefore
  not an option that was overlooked** — there is no scroll container for a browser to move.
- **A notch already means two things**, chosen by the emulator. With scrollback it is a scroll of the buffer. Without
  scrollback — pi draws on the alternate buffer, `ESC[?1049h` first — it is one `ESC [ A` / `ESC [ B` (or `ESC O A/B`
  under `applicationCursorKeys`) sent to the program. That is what a desktop's wheel does today: it is not reading history
  back, it is telling pi to move its own view.

**So the pane grows a seventh function, `wheel(ticks)`.** It dispatches one `WheelEvent` per notch, `deltaMode` line with
`deltaY: ±1`, at the element the library registers its own wheel listener on, falling back to the pane's root. One event
per notch because the alternate-buffer branch sends exactly one sequence per event and discards the event's magnitude; a
line rather than a pixel delta because the library's pixel path runs a trackpad guess that needs tens of pixels before it
answers a single line, and a notch is a line by definition. Dispatching into the library's own path rather than
implementing scrolling again is the whole point: the alternate buffer, a buffer with scrollback, and a program that asks
for wheel-reporting mouse mode all answer correctly, and none of them can disagree with the desktop.

**The library's DOM stays in `terminal.ts`.** That is what keeps ADR-0142's boundary intact: the gesture module knows a
number of notches, and the pane knows that a notch is an event on `.xterm-scrollable-element`.

**Rejected: `attachCustomWheelEventHandler`.** The library exposes it, but its purpose is to let a caller take the wheel
away from the emulator — using it would mean reimplementing the alternate-buffer branch it would then suppress.

**Rejected: arrow bytes through `pane.onData`.** The shortest code, and it is a second manufacturer of keystrokes beside
the emulator, which is the branch ADR-0152 deleted. It would also send arrows to a program that asked for wheel escapes.

## D2 — The drag is the rule's, in its own module

`web/src/touchscroll.ts` holds the rule and the wiring, in the shape `swipe.ts` has, because a browser cannot be asked
what a drag was and `web/test/` has no DOM: `notches(drag, rest)` answers how many notches a move earned and what it left
over, and `onTouchScroll(element, wheel)` is the four listeners.

- **A slop of 8 px** before a drag counts at all, so a tap's wobble still reaches the pane, and the gesture's travel is
  measured from the point the slop was passed — the slop is not scroll.
- **One notch per 16 px** of travel, with the remainder carried to the next move, so a slow drag scrolls instead of
  never filling a notch. A notch is about a row — one 11 px cell plus its leading — which makes the finger's speed and the
  screen's speed the same order.
- **The sign is the wheel's, not the finger's.** A finger moving down is a wheel turning up, which is towards what came
  before — the sign the emulator's own wheel handling reads.

## D3 — The edge stays the back swipe's

ADR-0153's rule already answers which gesture a drag is, and this does not change it: mostly horizontal within `EDGE_PX`
navigates, everything else is the pane's. So a mostly vertical drag that starts at the left edge scrolls, a mostly
horizontal one navigates, and nothing is `preventDefault`ed until the drag has been classified — a listener that
prevented first would take the back swipe's gesture away on the phone that has no other way back.

## Consequences

- **The pane's interface is seven functions**, not six, and `terminal.ts`'s header says why. `web/test/terminal.test.ts`
  asserts the set, so a sixth-and-a-half would be a failing test. **Amended by ADR-0180:** it is eight, and `mark()` is
  the one that joined — the same test asserts the set, so the count is still a test's business rather than prose's.
- **The bundle grows** by about 3.4 kB of JavaScript: 375.7 kB (98.8 kB gzipped) becomes 379.1 kB (99.8 kB gzipped),
  and the CSS is unchanged in kind (11.8 kB → 12.1 kB, from the sheet's existing rules).
- **`npm test` goes from 127 tests to 137**: eight in `web/test/touchscroll.test.ts` (the rule's three and the wiring's
  five) and two in `terminal.test.ts` (a notch reaches the scroll host signed and counted; a box with no host is not an
  error). node has no `WheelEvent`, so that file builds the smallest one — an `Event` carrying the two deltas — and
  `terminal.ts` calls the real constructor.
- **`scripts/verify.sh` needs no change.** Its session-screen needles are `id="terminal"` and `id="box-screen"`, and neither
  node moves.

## What this does not measure

- **No browser has drawn this.** A real finger, a real emulator, iOS's and Android's own gesture arbitration and whether
  the drag scrolls at a speed that reads as natural are all facts a browser would show and the gate cannot (ADR-0143 D4,
  ADR-0144).
- **Momentum.** One notch per 16 px and no inertia: a flick scrolls as far as the finger travelled and stops. A fling is a
  second rule with a decay constant, and nothing yet says which decay is right.
- **History the alternate screen overwrote.** This buys the phone exactly what the desktop has, and the desktop has no
  earlier output either: a session's record is an alternate-screen image, so there is nothing behind it to reveal. That is
  a question about the record (ADR-0140, ADR-0147), not about a gesture.
