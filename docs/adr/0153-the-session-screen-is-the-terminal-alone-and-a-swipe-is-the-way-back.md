# The session screen is the terminal alone, and a swipe is the way back

**Amended by ADR-0159:** the reason below for leaving a drag outside the edge to the pane — "the terminal scrolls and
selects under the same finger" — was wrong about the emulator. xterm 6 has no touch handling at all, so that drag
scrolled nothing. The gesture split this ADR sets out stands unchanged, and the pane's half of it is ADR-0159's.

ADR-0152 removed the session screen's own head and key row but left the page's shared header above it: the machine's
name, its `version · role · up Ns` line, and one link per other screen. That was still chrome over a terminal — four
lines and a rule before the first row of the agent's screen, on the phone that has least room for them — and its links
are not this session's business. This removes the header from this screen only, and makes a rightward drag from the
left edge the way back to the list.

## D1 — The session screen draws no header

**What goes.** `sessionScreen` composes `header(health, navLinks(pathname))` no longer: the machine's `h1`, the
`.meta` line (`version · role · up Ns`) and the three `.nav-link`s are absent from this screen, and `main` holds the
screen alone. The box takes the header's height, which on a phone is the difference between the terminal's last rows
fitting and a keyboard's arrival pushing them out.

**The header stays on every other screen.** The list is where a machine says whose it is and where the app's other
screens are reached from; the Computers and Service screens are reached from there. A session's screen is opened *from*
the list, so returning to it is the same trip in reverse — and the header is the first thing it draws again.

**The screen also loses `section`'s bottom margin** (`margin-bottom: 0`). Every other screen is a document that grows
below its content and wants the gap before the next thing; this screen is the page, and two rem of margin under the
pane is two rem the terminal does not get.

**What still draws above the box is about this session, not about the app:** the drain sentence (this machine is about
to restart), the pane's own notice (the connection, the terminal's ending), the Changes sheet and the box's head. Those
are sentences the screen owes its operator; the header was the app talking about itself.

## D2 — The way back is a drag from the left edge

**The rule is a pure function.** `web/src/swipe.ts`'s `backSwipe(start, now)` answers one question with three
conditions: the drag **started within 24 pixels of the left edge**, it **travelled at least 64 pixels to the right**, and
it is **mostly horizontal** (`dy * 2 <= dx`, about 27 degrees).
`onBackSwipe(target, back)` is the wiring — capture-phase `touchstart`/`touchmove`/`touchend` on the **document**, not
on the screen's element, because `#app` is a centred column with the page's padding around it and a drag from the
viewport's edge can start outside the screen's own box — and `web/test/swipe.test.ts` drives both with no DOM.

**The edge is the gesture phones already trained operators on.** iOS's back swipe and Android's predictive back both
start at the left edge, so the muscle memory exists before the app does. The 24 pixels are inside that zone without
being the strip a resting thumb sits in, and 64 is far enough that a tap's wobble at the edge is not a navigation — a
cell is 11 pixels, so 64 is a swipe.

**A drag that starts anywhere else is the pane's.** The terminal scrolls and selects under the same finger, and an
unconstrained horizontal drag is how a phone scrolls something wide; the edge is what tells the two apart.

**Nothing is cancelled until the rule fires, and the navigation happens mid-drag.** The listener is registered in the
capture phase on the document, so the pane's own touch handling cannot swallow the gesture before the screen sees it
and an edge that falls in the page's padding is still an edge; until the finger has travelled far enough, nothing is
prevented and a scroll stays a scroll. Once it has, the move's default is cancelled and the page goes — waiting for the
finger's way up makes a gesture that has already said what it means feel late. The gesture's start is cleared on the
first firing, so one gesture is one navigation however many moves arrive before the page unloads.

**It navigates to `/`, not `history.back()`.** A session's path is named in the address (`/hosts/<host>/sessions/<id>`)
and a reload lands on it with no history behind it, so the list's own path — the one the removed back link used — is the
destination.

**Rejected: relying on the browser's or the platform's own back gesture.** It works only where history exists, which a
reloaded or deeply linked session page is exactly the case without — and the screen would have no way out at all.
**Rejected: a floating back button or an edge strip.** That is the chrome this change removes, drawn over the terminal
instead of above it. **Rejected: a mouse drag as a second spelling.** A desktop has the browser's back, and a second
way to leave is a second thing to get wrong.

## Consequences

- **Two files arrive:** `web/src/swipe.ts` with the rule and its wiring, and `web/test/swipe.test.ts` with seven tests —
  five for the rule (the swipe, an inside start, a nudge, a vertical drag, a leftward drag) and two for the wiring (one
  navigation per gesture and the cancelled default; a scroll left alone and an ended gesture forgotten).
- **`main.ts` drops the header and gains one call:** `sessionScreen`'s `app.replaceChildren(header(...), section)` becomes
  `app.replaceChildren(section)` plus `onBackSwipe(document, () => location.assign("/"))`.
- **The bundle does not move:** 375.7 kB of JavaScript (98.8 kB gzipped) and 11.76 kB of CSS become 376.3 kB
  (99.0 kB gzipped) and 11.77 kB.
- **`scripts/verify.sh` needs no change.** `case_pwa` reads the served bundle for `id="nav"` and `nav-link`, and the
  bundle still carries both — the list, Computers and Service screens draw the header, and a needle is about the
  bundle rather than about one screen.
- **The session screen has no visible control on it at all.** Every touch on it is the terminal's but the one that
  starts at the left edge.

## What this does not measure

- **No browser has drawn this, and no phone has swiped it.** The 24- and 64-pixel numbers are judgements about a thumb,
  the capture-phase listener's behaviour against xterm's own touch handling is a browser fact, and whether iOS's own
  edge swipe fires beside this one — and which navigation wins when both do — can only be seen on a device.
- **Whether a standalone PWA can be left with the browser's back button alone.** An installed app has no chrome of its
  own, so the gesture is the whole of the navigation off this screen; a desktop reachable only by mouse is left with
  the browser's back.
- **How much height the header was taking.** That the pane gains it is arithmetic; that a phone's keyboard then fits
  another row of the agent's screen is the measurement this change is for and does not have.
