# The transcript follows its newest block, until the operator scrolls away

**Its subject is gone (ADR-0147):** the transcript's pane, the latch that followed its newest block and `web/src/scroll.ts`
itself are deleted. A session's output is its terminal's byte stream, drawn in a VT emulator that scrolls its own
scrollback (ADR-0142); what this decision added has nothing left to follow.

The session screen's transcript is its own scrollable pane (ADR-0018 made it bounded so a long turn cannot push the
composer off a phone's screen). Nothing owned where that pane was scrolled to, so a session opened showing the
**oldest** block of its replay window, and a streaming turn appended every delta below the fold. On a phone, where the
pane is most of the screen, that is a transcript that reads as stuck.

The rule this decision adds: the pane is **latched** to its newest block. A session opens at the bottom, every append
keeps the newest block visible while the latch holds, a scroll away from the bottom releases it, and a scroll back to
(near) the bottom takes it again — with no button and no gesture of its own. "Load earlier" neither moves the latch nor
yanks a reading operator to the bottom.

## D1 — the rule is a module of its own, with one port

`web/src/scroll.ts` holds a slack constant, an `atBottom` predicate and a `bottomLatch` over two injected operations:
`metrics()` and `toBottom()`. It touches no `document`, no `window` and no `Element`, which is `transcript.ts`'s
contract (ADR-0018), and it is tested in node against a fake pane — three numbers and a write counter — with no DOM
dependency. `web/test/` must not grow a browser (`jsdom` is a lock-file edit and a host act), `main.ts` has no test
harness at all, and `transcript.ts` is about frames, not about where a pane sits. So the rule lives between them: a
small DOM-free module, a five-line adapter in `main.ts`, and two `follow()` calls at the two places a transcript is
written.

## D2 — "the bottom" is a slack, not equality

`scrollHeight - clientHeight - scrollTop <= BOTTOM_SLACK`, with `BOTTOM_SLACK = 24`. Equality is wrong three ways: a
phone's momentum stops a few pixels short of the edge, `scrollTop` and `scrollHeight` are rounded integers, and a last
line that is half visible is still the line the operator is reading. A pane that does not overflow satisfies the
predicate trivially, which is what makes a short transcript latched with no scroll event ever having been dispatched.
The number is a constant in the module so exactly one test pins it.

`atBottom` also has to survive both of iOS's bounce edges: an overscroll past the bottom leaves a *negative* distance,
which is still the bottom, and a negative `scrollTop` at the top edge is as far from the bottom as a pane gets.

## D3 — `scrollTop = scrollHeight`, never `scrollIntoView`

The assignment is clamp-safe: the browser keeps the largest scrollable offset, so a pane that grew by less than a line
still lands at the end, and a pane that somehow reports a shorter height lands at its own bottom rather than past it.
`scrollIntoView` also scrolls *ancestors*, so it would drag the page — and the composer is `position: sticky` under
this pane, which is the ancestor it would drag.

## D4 — no `scroll-behavior: smooth`

A smooth animation per delta would lag behind a streaming turn, and worse, `atBottom` read mid-animation is false, so
every frame during a smooth scroll would be a latch pulse. `.transcript` in `style.css` carries a comment saying so,
because "smooth scrolling" is a one-line improvement waiting to be made by someone who has not read this file.

## D5 — a wheel tick away from the bottom releases eagerly; a tap does not

`wheel` with `deltaY < 0` calls `away()` — the release happens before the scroll event is dispatched, so a streaming
frame landing in the same animation frame cannot pull the pane back under a scroll the operator has already started.
`touchstart` and `click` deliberately do **not** release the latch: a tap on a tool link that turns out to be a no-op
must not stop the follows. The `scroll` listener is the one that both releases and takes the latch back, because it is
the event that knows where the pane actually is.

A rotation (`resize`) calls `follow()` rather than reading metrics: `max-height: 60vh` is the pane's whole height, so a
latched pane's bottom moves under the operator's finger without any scroll event to say so.

**Amended by ADR-0142:** on the session screen that cap is `6rem` and the element is the column's flexible row rather
than a fixed box, because the terminal above it has the height instead. The reason above is unchanged — a rotation
moves the box a latched transcript is measured in, and no scroll event announces it — and the value it quotes is the
generic rule's, which the session screen no longer uses.

## D6 — a prepended page calls the same `follow()`

"Load earlier" folds a page into a detached fragment and prepends it in one write. There is no separate anchor
arithmetic — no attempt to emulate scroll anchoring. When the operator is unlatched, `follow()` writes nothing, so their
reading position is untouched (and the browser's own anchoring, if it applies at all, is left to do what it does). When
they are latched, they are watching the newest block, and staying there is exactly right.

The prepend path calls `follow()` once, after the page has landed *and* after the placeholder's removal — the removal is
a height change too. It is **not** called inside the loop that writes the detached fragment: those writes are not on the
document, so there is nothing to scroll.

The latch scrolls and never fetches, so ADR-0033's "this is not infinite scroll" still holds: the `history.truncated`
cursor is read by the button, and by nothing here.

## What is not measured

`npm test` proves the rule against a fake pane: the slack's bounds, both bounce edges, a fresh latch following a grow,
an operator's scroll up stopping it, their scroll back resuming it, a wheel tick landing before its scroll event, and a
prepend that moves only a latched pane.

Nothing proves the *wiring*: that a real `scrollTop` assignment on a real pane scrolls it, that the browser clamps the
way D3 assumes, or that the two call sites are on the paths the screen actually runs. The gate has no browser by rule,
and the surviving measurement is one manual browser pass: a streaming turn follows; scroll up mid-stream and it stops;
scroll back and it resumes; rotate the phone; press "Load earlier" while latched and while not.

One cost is accepted rather than measured: each frame batch reads `scrollHeight` after appending, which is one forced
layout per batch. Coalescing `follow()` into a `requestAnimationFrame` would amortize it, and is not worth the extra
state until a burst profile shows it.
