# The transition is in the page, and the shell's seed is the bar

Every press the app offers was a full document navigation: the bar's mark, the gear's one item, each row's link, and the
session screen's left-edge swipe all left the document the operator was on. What a browser paints while the next one
loads is `web/index.html`'s body — until this change `<h1>Holosmith</h1><p>Loading…</p>`, a heading over a bare word with
no `.screen`, no `.app-bar` and no card — so a press read as broken markup for as long as the load took, and the load was
made of three stacked costs:

1. **The bundle was re-fetched every time.** `http/app.rs`'s fallback answered an asset with its `Content-Type` and
   nothing else, so nothing was cacheable and each navigation downloaded about 100 kB gzipped of JavaScript again.
2. **First paint cost two round trips in sequence.** `show()` awaited `/api/health` and only then read the screen's own
   answer, though neither read needs the other.
3. **Every screen was rebuilt from nothing**, one `EventSource` per live row included.

**It amends four decisions.** ADR-0017's consequence "no framework, router or state library arrives with the first
list" — a router arrives, and D1 says what it is not. ADR-0161 D2's "Every other address navigates for real" — every
address is now drawn by the page. ADR-0160 D1's navigation sentence — the gear and the mark are still the way between
screens, and what changed is that a press no longer leaves the document. ADR-0180's "every way into a session is a page
load" — a press is the page's now, so the screens it keeps span the page, while what it decides about a reload and
about keeping the emulator stands.

The scope is every press: the bar, the gear's item, a row, the back swipe, and back/forward. A target whose read fails
is a **screen**, exactly as it was: the old page stays until the answer arrives and then the target's screen or the
failure screen is drawn. There is no fallback to a real navigation.

## D1 — The address decides the screen, and a press is the page's

`web/src/screens.ts` holds the two rules, because `main.ts` cannot be imported by a test — it touches `document` at
module scope — and these are the rules the swap is made of:

- **`screenFor(path)`** is the branch `show()` used to hold: one session's address is the session screen, `/update` is
  the update screen, and anything else is the sessions screen. That last arm is not a fallthrough, it is the decision:
  the server answers the app shell for every non-`/api/` path (ADR-0007), so an address from before the computers screen
  was removed still lands somewhere.
- **`navigationOf(from, to)`** is what a press does to history, in three arms. **`noop`** — the press is on the address
  the page is already at, which is ADR-0161 D2's rule and is what keeps a thumb on the bar from reading the list
  underneath it. **`replace`** — the press leads to the screen already drawn under another address, so the address is
  canonicalised and nothing is read. **`push`** — a screen not on show.

**One press is still a load**, and it is the away screen's `Try again`: a retry there names the address the page is
already on, which is exactly the press `navigationOf` answers `noop` — so a press there would read nothing and draw
nothing, and the retry stays an `<a href>` where that screen's way back to the list is a press.

**What this is not.** There is no route table beyond the three screens, no matching beyond the session id
`sessionIdFromPath` already read, no nested outlet, no data store, no data cache and no dependency: a press that
changes the screen still reads that screen's answer, which is why there is nothing to invalidate.

**The gear's one item is a `noop` on the screen it leads to**, and that is a decision taken here rather than one
ADR-0161 D2 states: the item names the address the page is already at, so pressing it on `/update` reads nothing, draws
nothing and pushes nothing — where a load used to re-read the machine. The way to see what a run left behind is the two
presses that reach the screen anyway: the mark, which is the list, and the gear, which draws this screen again from
fresh health. That is also the way a home-screen launch has, where there is no reload button on the page at all, and
`service.ts`'s sentences name those presses rather than a reload.

`show()` splits in two. **`draw(address)`** is the branch, the reads and the swap, and touches no history. **`navigate`**
is a press: it asks `navigationOf`, and on `push` runs `leaveScreen()`, then the reads, then the draw, and only then
`history.pushState`. `show()` is the cold entry, which sets `history.scrollRestoration = "manual"` and calls `draw` once
for the address the document was loaded with. A back or forward press is `popstate`'s: the entry is already chosen, so
the address it landed on is let go of and drawn in place, and nothing is pushed for it.

**The reads are the load's, and they are parallel.** Health is asked on every draw — `version`, `role` and `draining`
are the machine's current answer, and a screen drawn from a stale one would offer the update button over a release that
has already moved — and it runs beside the screen's own read, which is the second round trip a load used to spend in
sequence. A failure on either is the failure screen it always was: `renderFailure` for an address whose read refused,
the away screen for a session whose machine did not answer, and the sessions screen's `say` line for a registry that
could not be read.

## D2 — What one screen leaves running is the next one's to undo

A reload collected every listener the app had. A swap does not, so a screen's lifecycle is the app's from here, and it
is one function: **`leaveScreen()`**. It closes the open `EventSource`s and the pane's sockets first — the machine counts
them, so the count is not a page's to leave behind (ADR-0141's sweep) — then the dialogs a screen left open over the page,
and then calls the drawn screen's own disposer, which `draw` was handed when it drew it:

| What a screen leaves running | Whose it is |
| -- | -- |
| the app bar's `click` and `keydown` listeners on `document` | the bar's, because a menu closes on a press anywhere |
| the update screen's poll timer, and the read already in flight when the screen went | the update screen's, and its `draw` checks a released flag before it arms the next one |
| the pane's *connection*: the socket, and the emulator it draws through | the pane handle's, through its `close` — the emulator, its renderer and its listeners are the **page's** and outlive the screen, because a return replays nothing it has drawn (ADR-0180) |
| the pane's reconnect timer | the pane handle's, cleared with its socket |
| the back swipe's four listeners on `document` and the pane's drag-to-wheel | the two gesture modules', which now answer a disposer |
| a sheet or the resume-failure dialog, appended to `document.body` and removed by nothing but its own `close` | the screen's, closed by `leaveScreen`, which is what a load used to do for it |
| the sessions screen's peer reads and a create's 202, in flight when the press left | the screen's, behind a `left` latch — a late answer that appended a row would open an `EventSource` for a screen nobody is on |
| the session screen's automatic resume: a POST, a wait, and a watch on a stream that has closed | the screen's, stopped by a `gone` latch, because a retry that fires after the address moved is a request about a session nobody is looking at |

**The rule this imposes**: a listener on `document` or `window` is added by a function that returns its disposer.
`beforeunload` is the same call and one thing more, because a document that is going ends every listener a swap keeps:
the swap lets go of a screen's *connection*, and the unload drops the kept emulators too — a page that is ending has no
return to draw for, where a swap takes no entry away (ADR-0180 D1).

**The session screen's ordering is untouched** by all of this: the box is still decided after the nodes are in the
document, because a box that is not in the document has no size.

## D3 — The courtesies a load gave for free, and the order they impose

A swap has to give back four things a load did without being asked:

- **The page goes to the top of the new screen**, and the browser's own restoration is taken away
  (`history.scrollRestoration = "manual"`): a restored offset belongs to the screen before this one.
- **The focus moves into the drawn screen** — its first heading, which is the eyebrow, or the screen itself when it
  draws none (a session's terminal, a failure) — so a screen reader is not left on a node the draw removed.
- **The outgoing screen's own nodes stay until the incoming one is built.** Every screen is built before `#app` is
  rewritten, so a wait shows the page it left rather than an empty column — except a session's, where what the wait
  shows is that screen's chrome and the box's own sentence and not the terminal: the box is collapsed and the kept
  screen hidden with it (`showScreen(false)`), and the connection is let go before the reads because the machine counts
  the socket (D2). The emulator behind that box is still the page's and keeps the bytes it drew, so a press back draws
  them again rather than replaying them (ADR-0180). A press that finds nothing to draw — a `noop`, a `replace` — reads
  nothing and draws nothing.
- **The draw comes before the push.** The address and the DOM can disagree if a draw throws between `pushState` and
  `replaceChildren`, so the fixed order says which way: the address the operator can go back to is the one they were
  on, and a draw that threw draws the failure screen it earned and pushes nothing.

## D4 — The shell's seed is the bar

`web/index.html`'s body becomes the app bar as `appBar` draws it: the mark, the wordmark and the gear, on the same
surface, inside the column `#app` sets. A cold load, a home-screen launch and a shared link all paint it before the
first draw, so what a browser shows while the app starts looks like the app.

**The version is missing on purpose**: it is a fact about `/api/health` and a static file cannot hold one. Four of the
bar's literals are copies of `main.ts`'s, because this file is outside the bundle and cannot import them: the wordmark
`Holosmith`, the gear's accessible name `Settings`, the mark's `/logo.png`, and the gear's glyph, which is `GEAR`'s one
path written out. The app's own bar replaces the seed at the first draw, so a drift between the two paints for a moment
and no longer — and a maintainer is what keeps them in step, because `web/test/pwa.test.ts` can assert that the seed
carries each of the four and not that they match the bundle's. `<noscript>` stays.

`crates/holosmith/build_support/web_embed.rs`'s placeholder page is **not** this and is untouched: it is a sentence about
a build that did not happen, `PLACEHOLDER_MARKER` is what `scripts/check-static.sh` greps for, and its shape is its own.

## D5 — The server's half is one header

`http/app.rs`'s fallback answers two `Cache-Control` values: `public, max-age=31536000, immutable` for a file under
`/assets/`, and `no-cache` for everything else.

`/assets/` is Vite's output directory and every name in it carries the hash of its own bytes, so a year is a truthful
answer — a changed file is a different name. Everything else the app serves is unhashed and is revalidated on every
load: the shell is the version this binary carries, and `/sw.js` is a file a deploy must be able to move, which a cache
would stop (ADR-0163). The value is chosen only for a file the app actually carries: an `/assets/` address it does not
carry falls through to the shell, and the shell is never immutable whatever the address looked like.

## What measures it

- **`npm test`** — the only gate that can see a rule: `web/test/screens.test.ts` drives `screenFor` and
  `navigationOf` (the three screens, a stale address, two sessions, one session's two spellings), `swipe.test.ts` and
  `touchscroll.test.ts` assert that the four listeners come back — compared with the functions that went in, so a
  disposer that removed another listener under the same name fails — and `pwa.test.ts` asserts the seed's shape — the
  bar's parts, no `Loading…`, and no version.
- **`crates/holosmith/tests/http_contract.rs`** pins the headers where a browser sees them: `no-cache` for the root, for
  a session's address, for an icon and for an `/assets/` address the app does not carry, and `immutable` for the bundle
  the shell names, read off the shell rather than guessed. `http/app.rs`'s own test pins `cache_control`'s two arms.
- **`scripts/verify.sh`'s `case_pwa`** reads both headers off the artifact: `no-cache` on the shell, and a year and
  `immutable` on the fingerprinted bundle fetched from the shell's own `<script src>`.

## What this does not measure

- **No browser draws any of it.** That a swap is invisible, that focus lands somewhere sane and that back/forward feels
  right are a phone's measurements, and no gate may have a browser (ADR-0018's rule). `npm test` proves the rules, not
  the transition — and neither the two-press race nor a sheet outliving a press has a test at all: both are the page's
  own bookkeeping, and both are visible only to a browser that presses twice or opens a sheet and goes back.
- **bfcache was the accidental version of this**, and it was never reliable: after this change a back press is the app's
  own draw and does not depend on whether a browser kept the document.

## Consequences

- **Every screen's lifecycle is now something the app must undo** (D2). A leak a reload used to hide is a bug the app
  owns, and a new listener on `document` or `window` arrives with a disposer or not at all.
- **The address and the DOM can disagree** if a draw throws between the two, and D3 fixes which way.
- **Two presses in one read's window are the newer one's**: each takes a number before it reads and compares it after,
  so the press a later one overtook installs nothing and pushes nothing — the address and `#app` describe the press
  that finished, and the losing press is never in the document, so its disposer is not orphaned either.
- **The bundle grows by 2.48 kB of JavaScript, 0.76 kB of it gzipped** — 382.90 kB (101.59 kB) becomes 385.38 kB
  (102.35 kB) — and the stylesheet is byte for byte the file it was, measured by `npm run build` on this tree. The
  shell's seed grows from 2.34 kB to 4.90 kB (1.12 kB to 2.05 kB gzipped), which is the gear's glyph and the comment
  that names the literals it copies.
- **`web/tsconfig.json`'s `allowImportingTsExtensions` is what `screens.ts` is checked under**, and it is the second
  module whose imports carry their extension: `terminal.ts`'s `./viewport.ts` import is the first, for the same reason —
  a module a node test imports directly has to name the file, because node's loader resolves a relative specifier as the
  literal path and only Vite resolves an extensionless one.
- **The session screen now has a teardown it did not have**, so the terminal's cases (`case_terminal_pane`,
  `case_terminal_chunks`) and `case_web_update` — whose screen's poll used to die with the document — are a host's run
  rather than a session's.
