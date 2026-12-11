# The mark comes home, and a double tap does nothing

Two things the app did on a phone that nobody asked it to. A double tap anywhere zoomed the page, which on the session
screen is a page zoom over a grid of cells the pty has already sized — the pane and the screen disagree until the
operator pinches back, and `terminal.ts`'s font is the one thing that decided the cell. **Amended: a pinch does nothing
either, and the app is not zoomable at all** — D1's value and its accessibility sentence are what changed, and the
reasoning is there. And the app bar's mark and wordmark, which ADR-0160's design draws as the top-left anchor of every
screen that has a bar, did nothing at all when pressed: an operator on the update screen had the browser's back button
and the gear's menu, and the latter's one item is the screen they were already on.

## D1 — A pinch and a double tap zoom nothing, and a single tap waits for no second one

**`touch-action: pan-x pan-y` on every element.** `web/src/style.css` sets it once, in a `*` rule beside the body's,
with the reason written where it bites.

- **Why not the root alone.** `touch-action` is not inherited. A browser intersects the value taken from the element
  that was touched with its ancestors' on the way to the element that owns the gesture, and this app has more than one
  such element: the list's scroller (`.body`), the two sheets, the pane's own scroll host. A rule on `html` alone is a
  rule each of those can be the end of.
- **Why the value changed.** This decision first took `manipulation`, which is the one value that keeps **pinch** and
  drops the double tap, and refused `user-scalable=no` as an accessibility regression: a page an operator cannot zoom
  into was the objection. **That sentence is withdrawn, and the objection with it.** The app is a fixed frame — sheets
  that fit inside the visible page, a list that scrolls only if it overflows, and a terminal whose history is the only
  thing on its screen that moves — and a page zoom inside a frame is not a magnification of the frame: it is a smaller
  window onto it that can be dragged about, which is the state this app is not in. On the session screen it is worse
  than untidy: the emulator has already divided its box into cells, so a page zoom lands on a grid the pty has already
  sized and the pane and the screen disagree about how wide a cell is until the operator pinches back out. `pan-x pan-y`
  keeps exactly the two gestures the app is made of — a drag scrolls the list, a drag scrolls the pane — and drops the
  zoom's two.
- **The accessibility path is the system's.** iOS Zoom and Android magnification magnify the screen's pixels rather than
  the page's layout, and they are the reader's own setting on every app they open; a page zoom is one screen's answer to
  a problem the system already solves for the whole phone.
- **The viewport meta is the second half, and not the rule.** `index.html` now carries `maximum-scale=1` and
  `user-scalable=no` beside `initial-scale=1`. iOS 10+ ignores both for a user's pinch, so the CSS value is what takes
  the gesture away; what the meta clamps is the **input auto-zoom**, the magnification WebKit applies to a focused field
  whose text is under 16 px and does not undo on blur. That is the other half of the same bug: a zoom nobody asked for,
  left behind as a `visualViewport.scale` above 1. The controls a finger can type into — the sheets' wells and every
  picker — are 16 px for the same reason, which is what `.well`'s own rule says.
- **The tap delay goes with it.** The 300 ms a browser holds a tap for in case a second is coming is that same gesture's,
  so a row opens when it is pressed rather than a third of a second later. Nothing in the app wanted the wait.
- **Nothing else is taken.** The back swipe (ADR-0153) and the pane's drag-to-wheel (ADR-0159) are single-touch and
  `preventDefault` their own moves; `pan-x pan-y` allows both, and a drag on the pane still reaches the same listeners.
  A double tap on the terminal is still two taps the emulator sees — xterm selects the word under them — and that is the
  emulator's answer, not the page's.

## D2 — The bar's mark is the way home

**The mark and the wordmark are one `<a href="/">`** (`appBar` in `main.ts`, `.brand-link` in the stylesheet), and `/` is
`copy.ts`'s `HOME_PATH` — the address `show()` already draws the sessions screen at for every path that is not one
session's or the update screen's, so the bar links to the page every other page falls back to and knows nothing about
which screen it was drawn over.

- **A press on the bar of the screen it leads to is a noop.** `location.pathname === HOME_PATH` prevents the default, so
  the sessions screen does not re-read its list because a thumb landed on the logo. Every other address navigates for
  real, which is also what canonicalises an address from before the computers screen was removed. **Amended by
  ADR-0181:** "for real" is no longer a document load. `navigationOf` decides the press in three arms, and this
  decision's two facts are the first two of them — `noop` for the address the page is at, and `replace` for a stale
  address whose screen is already drawn, which is the canonicalisation this point asked for without the read it did
  not want. A press onto another screen is `push`, and the page draws it.
- **The two nodes became one link, and the gap is unchanged.** The bar's own `gap: 10px` is repeated inside the link, so
  the mark sits the same 10 px from the wordmark. `.brand-name` is a `<span>` now rather than a `<p>`: a paragraph in a
  link is legal and semantically wrong.
- **ADR-0160 D1's "the gear is the only navigation" is amended to "the gear and the mark".** The gear's menu still has
  one item; the difference is that the bar's left end leads to the list rather than nowhere.
- **The session screen is untouched** (ADR-0153): it draws no bar, so it gains no link, and its left-edge swipe is still
  the whole of the way back. A tap near the top of a terminal is a tap on the terminal.

## Consequences

- **The bundle grows, and the two measurements below belong to two different trees.** This decision's first form grew it by
  180 B of JavaScript and 120 B of CSS: 375.71 kB (99.14 kB gzipped) became 375.89 kB (99.20 kB), and 19.61 kB
  (4.46 kB) became 19.73 kB (4.49 kB), by `npm run build` on the tree the mark and the gesture landed on. **The
  amendment above is the second pair**, measured the same way: 381.69 kB (101.14 kB gzipped) becomes 382.04 kB
  (101.29 kB), and 20.62 kB (4.64 kB) becomes 20.77 kB (4.67 kB), for `viewport.ts` and the frame's rules. The absolutes
  moved further than either delta because other decisions landed between the two trees; each pair is the cost of the
  change named with it.
- **`npm test` carries the half a gate with no browser can hold, and it did not before.** This decision's first form said
  node has no DOM and no CSS, so neither rule was a rule `web/test/` could drive. `web/test/viewport.test.ts` says
  otherwise for the gesture and for the frame: the wildcard rule's `touch-action`, the viewport meta's two scale
  keywords and the `html` rule that makes the root a fixed frame are read out of `style.css` and `index.html` as bytes.
  That is not a browser in the gate (ADR-0144) — it is the rule the browser is given — and the browser behaviour itself
  is still hand-checked on the phone. `npm test` is 151 cases.
- **`scripts/verify.sh` needs no change.** `case_pwa`'s needles are the screens' (`id="session-list"`, `app-bar`,
  `id="new-session"`, …) and the bar is still `app-bar`; no case greps the mark's `href` or the stylesheet's gesture
  rules, and adding a needle for a class name would prove the string is in the bundle rather than that a tap goes home.

## What this does not measure

- **No browser has drawn this.** Whether a real double tap on a real phone still zooms — and whether WebKit applies
  `pan-x pan-y` to a pinch that starts on the app's own surface rather than on a gap between its boxes — is the thing a
  browser would answer and this container cannot (ADR-0143 D4, ADR-0144). `touch-action` is honoured by Safari from 13
  and by Chrome for Android; a browser older than that keeps its zoom, and nothing here says otherwise. The check is a
  phone, in Safari and in Brave — one engine, since Brave on iOS cannot ship another.
- **Whether the link is reachable under a thumb** on a phone held in one hand is a fact about the arm, not the DOM: the
  target is the design's 36 px mark plus the wordmark beside it, which is larger than the mark alone was.
