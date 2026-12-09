# The mark comes home, and a double tap does nothing

Two things the app did on a phone that nobody asked it to. A double tap anywhere zoomed the page, which on the session
screen is a page zoom over a grid of cells the pty has already sized — the pane and the screen disagree until the
operator pinches back, and `terminal.ts`'s font is the one thing that decided the cell. And the app bar's mark and
wordmark, which ADR-0160's design draws as the top-left anchor of every screen that has a bar, did nothing at all when
pressed: an operator on the update screen had the browser's back button and the gear's menu, and the latter's one item
is the screen they were already on.

## D1 — A double tap zooms nothing, and a single tap waits for no second one

**`touch-action: manipulation` on every element.** `web/src/style.css` sets it once, in a `*` rule beside the body's,
with the reason written where it bites.

- **Why not the root alone.** `touch-action` is not inherited. A browser intersects the value taken from the element
  that was touched with its ancestors' on the way to the element that owns the gesture, and this app has more than one
  such element: the list's scroller (`.body`), the two sheets, the pane's own scroll host. A rule on `html` alone is a
  rule each of those can be the end of.
- **Why not the viewport meta.** `user-scalable=no` is the other spelling, and it takes **pinch**-zoom away with the
  double tap: a page an operator cannot zoom into is an accessibility regression, and it is not what was asked for. iOS
  Safari has ignored `user-scalable=no` since iOS 10 anyway, so the meta is a rule that does not do what it says.
  `manipulation` is precisely the value that keeps panning and pinch and drops the double tap's zoom.
- **The tap delay goes with it.** The 300 ms a browser holds a tap for in case a second is coming is that same gesture's,
  so a row opens when it is pressed rather than a third of a second later. Nothing in the app wanted the wait.
- **Nothing else is taken.** The back swipe (ADR-0153) and the pane's drag-to-wheel (ADR-0159) are single-touch and
  `preventDefault` their own moves; `manipulation` allows both, and a drag on the pane still reaches the same listeners.
  A double tap on the terminal is still two taps the emulator sees — xterm selects the word under them — and that is the
  emulator's answer, not the page's.

## D2 — The bar's mark is the way home

**The mark and the wordmark are one `<a href="/">`** (`appBar` in `main.ts`, `.brand-link` in the stylesheet), and `/` is
`copy.ts`'s `HOME_PATH` — the address `show()` already draws the sessions screen at for every path that is not one
session's or the update screen's, so the bar links to the page every other page falls back to and knows nothing about
which screen it was drawn over.

- **A press on the bar of the screen it leads to is a noop.** `location.pathname === HOME_PATH` prevents the default, so
  the sessions screen does not re-read its list because a thumb landed on the logo. Every other address navigates for
  real, which is also what canonicalises an address from before the computers screen was removed.
- **The two nodes became one link, and the gap is unchanged.** The bar's own `gap: 10px` is repeated inside the link, so
  the mark sits the same 10 px from the wordmark. `.brand-name` is a `<span>` now rather than a `<p>`: a paragraph in a
  link is legal and semantically wrong.
- **ADR-0160 D1's "the gear is the only navigation" is amended to "the gear and the mark".** The gear's menu still has
  one item; the difference is that the bar's left end leads to the list rather than nowhere.
- **The session screen is untouched** (ADR-0153): it draws no bar, so it gains no link, and its left-edge swipe is still
  the whole of the way back. A tap near the top of a terminal is a tap on the terminal.

## Consequences

- **The bundle grows by 180 B of JavaScript and 120 B of CSS**: 375.71 kB (99.14 kB gzipped) becomes 375.89 kB
  (99.20 kB), and 19.61 kB (4.46 kB) becomes 19.73 kB (4.49 kB), measured by `npm run build` on this tree.
- **`npm test` is unchanged at 124**: node has no DOM and no CSS, and neither decision is a rule `web/test/` can drive.
- **`scripts/verify.sh` needs no change.** `case_pwa`'s needles are the screens' (`id="session-list"`, `app-bar`,
  `id="new-session"`, …) and the bar is still `app-bar`; no case greps the mark's `href` or the stylesheet's gesture
  rules, and adding a needle for a class name would prove the string is in the bundle rather than that a tap goes home.

## What this does not measure

- **No browser has drawn this.** Whether a real double tap on a real phone still zooms is the thing a browser would
  answer and this container cannot (ADR-0143 D4, ADR-0144). `touch-action` is honoured by Safari from 13 and by Chrome
  for Android; a browser older than that keeps its zoom, and nothing here says otherwise.
- **Whether the link is reachable under a thumb** on a phone held in one hand is a fact about the arm, not the DOM: the
  target is the design's 36 px mark plus the wordmark beside it, which is larger than the mark alone was.
