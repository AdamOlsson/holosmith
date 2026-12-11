# The pane's emulator is one module, in the app's own colours

**Amended by ADR-0159:** the pane's interface is seven functions, not six. `wheel(ticks)` joined it so a finger's drag
could be fed into the emulator's own scroll path — the library has no touch handling, and the DOM a wheel event has to
reach is the library's. The seam, the module boundary and the rule that the library's types stop here are unchanged.

**Amended by ADR-0180:** it is eight, and the eighth is `mark()`. A screen is now kept across a connection, and where it
has drawn to is a fact only the emulator's own write callback can answer — so the pane answers it, and `write` takes the
seq the channel named for the bytes it is given. The seam, the boundary and the rule are unchanged again.

ADR-0140 recorded a session's terminal output, gave a pane a replay, and named one thing out of scope in as many
words: "the web app's actual pane drawing a replay (the browser half is the session screen's own ticket)". ADR-0135
turned the session screen into a terminal and left the renderer's question open — its table's last row says real text
"depends on the renderer: a DOM renderer keeps it, a canvas one does not", and that no decision of the eight had
settled it. This is both, in one change. The app gains its first **runtime** dependency, xterm.js, and the library is
contained in `web/src/terminal.ts`: one module, one interface, one theme, and a screen that now draws a session's
terminal where it used to draw the agent's prose.

## D1 — One module, one interface, and a seam a test can drive

`web/src/terminal.ts` is the only file in the app that imports `@xterm/xterm`, `@xterm/addon-fit` or
`@xterm/addon-web-links`, and the test that says so reads `web/src/` rather than trusting a reviewer
(`the library is imported by one file, and it is the pane's`). Its surface is one entry and one interface: `open(element)`
answers a pane, and a pane is `write(bytes)`, `onData(listener)`, `onResize(listener)`, `fit()`, `focus()`,
`wheel(ticks)` (ADR-0159) and `dispose()`. Nothing in that list is named after the library, and `main.ts` never sees an
emulator.

**The constraint is that the choice stays reversible in a file rather than turning into a rewrite.** xterm.js is the
app's first runtime dependency and it is a young one, and its alternatives speak this same API — `@xterm/headless` is
this emulator under node, and `web/test/terminal-replay.test.ts` already drives it — so a screen's dependence on the
library is a dependence on seven functions rather than on thirty. A successor is a change to this file and a check that
the seven functions still mean the same thing.

**The seam is why a node test can drive it.** `web/test/` has no DOM and the gate has no browser (ADR-0018's rule, one
screen over), so `open` takes a second, optional argument: the emulator constructor, its two addons, a styles reader and
the visible page. `page()` is the real one — the library, `getComputedStyle(document.documentElement)`, `visualViewport`
— and a test passes a stub for each, which is what makes the interface, the theme and the fit measurable at all. The
stub is an emulator of the seam's own shape, deliberately narrower than the library's: a member nobody calls is a member
a stub would have to invent.

**The packages are published twice, and one function knows it.** Each is a `.mjs` with named exports, which is the build
a bundler takes, and a UMD `.js`, which is the build node's ESM loader takes as one `default`. A named import reads as
`undefined` under `npm test` and a default import reads as `undefined` in the browser, so `classes()` unwraps whichever
shape answered — one place, with the reason beside it.

**Rejected: importing the library in `main.ts`.** It is one import today and a second one tomorrow, and the ticket's
sentence — nothing in `main.ts` imports `@xterm/xterm` — is the property that keeps a library swap from being a rewrite.
**Rejected: re-exporting the library's own types through the module.** An interface that leaks `ITerminalOptions` is the
library's interface with a path in front of it.

## D2 — The dependency list is honest, and the image's tag moves with the lock

`web/package.json` gains `@xterm/xterm@^6`, `@xterm/addon-fit@^0.11` and `@xterm/addon-web-links@^0.12` as
**dependencies** (they are bundled into the app), and `@xterm/headless` stays a **devDependency** (it is the node-side
emulator the replay test runs). The lock changes by twenty-six lines and nothing else: the three entries and the root's
`dependencies` block.

**A lock edit alone does not move this image, which is why the recipe changes in the same diff.** A project's tag is a
content address over the recipe's bytes and the base image's tag and over nothing else (ADR-0123 D2), and it says so:
what the digest does not cover is the files the recipe `COPY`s. So a `web/package-lock.json` edit with an unchanged
recipe leaves `hs-holosmith:<digest>` naming an image whose `/opt/npm-cache` was filled from the *old* lock, and a
session's `npm ci` — offline, by the image's own `ENV` — answers that a package the tree declares cannot be found. The
recipe therefore writes the lock's digest beside the cache, in the `RUN` that filled it:

```
sha256sum package-lock.json | cut -d' ' -f1 > /opt/npm-cache/.holosmith-web-lock
```

That is the crate set's pattern one ecosystem over (ADR-0106 D7): derived in the instruction that did the work, so the
marker cannot disagree with the tarballs beside it, and the recipe's bytes change, so the tag moves.

**And the diagnosis is extended rather than left to a reader.** `scripts/check-crate-set.sh` now checks both markers —
`/opt/cargo-vendor/.holosmith-cargo-lock` against `Cargo.lock` and `/opt/npm-cache/.holosmith-web-lock` against
`web/package-lock.json` — and prints one sentence per stale set, naming which it is, before exiting **3**. Two gates, an
ADR and a project's reference copy point at that file by name, so it keeps the crate set's name and says in its header
why; `HOLOSMITH_WEB_LOCK` is the second path override, for the same reason the first one exists. The second half is
measured where the first one is: `case_gate_quick` drives both sets through their three shapes (absent, stale, matching)
by moving each marker's path, and `crates/holosmith/tests/images.rs` asserts the fill instruction writes the marker from
`sha256sum package-lock.json`. `AGENTS.md`'s two paragraphs and `docs/gate.md`'s row describe the check as covering the
two sets now, because a document that still said "the crate set" would send an operator looking for the wrong lock.

**Rejected: a second script** (`check-web-lock.sh`) called beside the first. Two preconditions in two gates, two
sentences that would drift, and an operator with two lines to read instead of one — for a rule that is the same rule.
**Rejected: leaving the gap and naming it here.** It would name a failure mode with no sentence an operator ever sees:
`npm ci`'s "not found in the offline cache" is a dependency problem's sentence, not a stale image's, which is exactly
what the crate check exists to replace.

**The deploy report's ending keeps its word.** An exit 3 is reported as `stale crate set`, and that word is the exit
*code*'s name in `scripts/deploy.sh`'s vocabulary and in five of `update_api.rs`'s assertions rather than the name of a
set — renaming it would reach the report's own schema for a sentence that no longer means "only crates". What changed is
the sentence beside it: `scripts/deploy.sh`'s 3-arm answer and `docs/troubleshooting.md` both name the two locks now.

`scripts/build-web.sh` needs no change: it reinstalls when `package-lock.json` is newer than its stamp, which is what
the stamp was for.

## D3 — The theme is the app's: eighteen properties in one home, and the mapping in the module

`web/src/style.css` gains the screen's colours as custom properties — `--screen-ink`, `--screen-paper`, and
`--ansi-black` through `--ansi-bright-white` — in `:root`, with a `prefers-color-scheme: dark` block that overrides the
same eighteen names. The app draws on them: `body` is the paper in the ink, the composer's and the delete dialog's
`Canvas` became that paper, and the one red literal (`#b3261e`, three rules) became `--danger: var(--ansi-red)` so the
ANSI slot is the red's only home. `--mono` joins them, because a cell's width is a font fact the emulator has to be told
and a second monospace stack would be a second product.

**The constraint is one colour, one home.** A terminal in one product's colours beside a session list in another's is
two products, and the sheet is where the app's colours already live (`color-scheme: light dark` and the scheme's own
literals). **But a slot assignment is a rule and not a colour**: which of the eighteen is `black` and which is
`brightBlack`, and that the cursor is the ink and the cell under it the paper, is `terminal.ts`'s — a pure function of a
palette record, read out of the computed style by a second, equally pure function. So the sheet says what the colours
are and the module says what each one is *for*.

**Both schemes are asserted with no DOM.** `web/test/terminal.test.ts` reads `style.css` as text, splits the `:root`
block from the dark one, and drives `open` once per scheme with a styles reader over each. It asserts that every slot's
theme entry is that scheme's own property (`black` is `--ansi-black`, not the app's ink), that no entry is empty (an
empty one is the library's default colour, which is how a renamed property would fail), that the sixteen slots are
sixteen *different* colours in a scheme (a mapping that read one property for every slot would pass the equality
checks), and that all eighteen differ between the schemes (which is what a `prefers-color-scheme` block is for).

**Rejected: the library's default theme.** It is a terminal's palette on one screen of an app that has one of its own.
**Rejected: eighteen colour literals in `terminal.ts`.** That is a second palette, and the light and dark schemes would
then be two code paths rather than one rule over two records.

**The scheme is watched rather than read once at `open()`.** The dark block is a media query, so the app around the
pane re-themes the moment an operator switches schemes, and the emulator is the one surface the sheet cannot reach —
its colours are a JavaScript object rather than custom properties. The seam therefore carries a `scheme`
(`matchMedia('(prefers-color-scheme: dark)')`'s `change` event, in `page()`), and on it the pane re-reads
`palette(seam.styles)` and assigns `emulator.options.theme`: the library repaints its rows and its viewport from
`onChangeColors`, so nothing has to be reopened. The second read is the new scheme's values and not a cached copy,
because `getComputedStyle`'s declaration is live. `a scheme change under a running pane re-themes the emulator` drives
it by swapping the stub's colours and firing the listener.

## D4 — The renderer is the DOM one, because the library's other built-in renderer is gone

xterm 6 has **no `renderer` option**: the DOM renderer is the default and the WebGL addon is the opt-out. ADR-0135's
table named what is at stake — "text is real text: find-in-page, long-press copy" — and the DOM renderer is the one that
keeps that, plus the native selection a tool's output is copied with and the screen-reader text a canvas renderer
replaces with pixels. **So no WebGL addon is loaded, and an addon that trades those three away has to arrive with that
sentence beside it**, because the trade is a decision and not a performance tweak.

The cost, said plainly: the DOM renderer is the slower of the two on a screen printing a build's worth of output, and
that is the price of the three facts above. It is not measured here.

## D5 — Fit is the box's, and the box's height is the visible page's

`FitAddon` divides the box it is given into cells. The box is the layout's: `.session-screen` is a full-height column and
`.session-screen > .terminal-pane` is its flexible row — `flex: 1`, because a terminal sized in pixels will not shrink
itself, with `min-height: min(12rem, 25vh)` as the floor it may not be squeezed past. Every other child of the screen
(and of `main`) is `flex: none`, so the chrome keeps its content height; the one exception is the transcript, which is
`flex: 1 1 auto; min-height: 0; max-height: 6rem` so that it gives its height to the pane rather than taking the pane's
(D6). The floor is what makes the two compatible on the form factor the product is sold for: `12rem` is a desktop's
minimum and `25vh` is the same claim on a phone, where the chrome and the composer have already taken most of a short
screen — so a small portrait phone draws a terminal of a few rows rather than a clipped empty box. (The app is
portrait-only now — `web/public/manifest.webmanifest`'s `"orientation": "portrait"` is the only place that is asked for,
and it is honoured by an installed app where a browser tab still rotates — and nothing lays out for a short wide one, so
the floor is a claim about how little of a phone's height the pane can be given rather than about which way the phone is
turned.)

**The grid is read back from the emulator, and not only from its event.** `FitAddon.fit()` calls `resize` only when the
grid it proposes differs from the one the emulator already has, and an emulator starts at 80×24: a box that fits
exactly that emits no resize at all, so a pane reporting only from the event would report nothing, and a pane that has
reported nothing contributes nothing to the session's smallest-wins answer (ADR-0139). `fit()` therefore sets the grid
from `emulator.cols`/`emulator.rows` once the addon has run, keeps the resize event for the changes after it, and tells
a listener only a grid that actually changed. The seam carries those two fields for the reason it carries the emulator:
the module reads them off the thing it drew in.

**A phone's keyboard is not a resize of the layout viewport**, so the page's height cannot be CSS alone. `body` is
`height: var(--screen-visible-height, 100dvh)`, `terminal.ts` reads `visualViewport.height` and writes that property
before every fit, and it re-fits when the visible page or the box can have changed: the window's `resize`, the visual
viewport's `resize` and `scroll`, and a `ResizeObserver` on the pane — because the Changes sheet folding open above the
pane is the same subtraction and no `resize` event announces it. A browser that cannot answer (`height()` returning
`null`) leaves the page's own `100dvh` alone rather than reporting a zero.

**Amended: the visible page is a rectangle, not a height.** The shell's rule moved from `body` to `#app` when the app
became one column (ADR-0160), and the number a pane had was only half the fact. A phone's keyboard *pans* the visible
page into the layout as well as shrinking it, and iOS answers that pan as `visualViewport.offsetTop`; a shell that
followed only the height was drawn above the page an operator was looking at, so the top of the terminal slid under the
status bar and the bar's own glass showed it as a blur. The seam therefore measures one rectangle,
`{height, top}` — `visualViewport.height` with `offsetTop` — writes both (`--screen-visible-height`,
`--screen-visible-top`), and `#app` reads both, offsetting its box by the pan with `position: relative`'s `top` rather
than a transform, because a transform would make the shell the containing block of the sheets' dialogs. `offsetLeft`
has no reader: no phone's keyboard moves the page sideways. A browser that cannot answer (`measure()` returning
`null`) leaves the sheet's `100dvh` and a zero offset alone, as before.

**Amended again: the reader is the app's, not the pane's.** The paragraph above is what the pane needed; it was not
what the *keyboard* needed. The keyboard on the screens that matter is opened by a sheet, and the sheet is on the
sessions screen, where no pane exists and nothing measured — so the shell and the sheets were laid out against the
layout viewport the keyboard leaves alone, the browser scrolled the page to keep the focused field above the keyboard,
and the page it scrolled was still scrolled when the sheet closed. The three writes are now `viewport.ts`'s —
`measure`, `apply` and `watch`, the same code, moved out of `terminal.ts`'s seam — and `follow` installs the reader once
for the whole app rather than for a pane. A pane still applies the rectangle in its `fit`, before it divides the box,
because the box's height is what the grid is divided by and the grid must be the one the box is about to be. A sheet
cannot read the shell's box instead, because a top-layer `<dialog>` is positioned against the layout viewport and no
element's `top` reaches it; it spends the same two properties in its own rule, lifting its bottom edge by the part of
the layout viewport the visible page does not cover. And the page itself is a fixed, inset-zero frame (`html`, with
`#app` clipping inside it), so the platform's scroll-into-view has nowhere to go and the browser's own pan of the
visible page is what a reset answers for.

**The device's insets are the padding's, and the padding is the page's.** `index.html` gains `viewport-fit=cover` and
`body` pads with `max(1rem, env(safe-area-inset-*))` on all four sides, so neither the notch nor the home indicator sits
over a row of text — and the pane's box, which is what the grid is divided into, excludes them because they are outside
it.

**The font is the sheet's `--mono`, which is a system stack.** That is not an accident: a cell measured before a webfont
loads is a grid that changes when the font arrives, and the replay would be redrawn at a different width a second after
the screen appeared.

## D6 — The screen is a terminal with the machine's own frames beside it, and one sentence where there is no pane

**Where the terminal sits.** It is the screen's body, in the slot the transcript occupied: the chrome (head, badge, meta,
spend, preview link, Changes sheet) above it and the composer below it, with the pane taking what the chrome, the
composer and the retiring transcript leave — and with a floor it does not go below (D5), because the transcript is the
sibling that yields. **The transcript element stays**, below the pane, and it is not a second renderer of the same
output: what the event stream still produces is the machine's own frames — a `turn.steer` that was delivered, a
`turn.error`, a policy stop's `session.error` — while the agent's output reaches the screen as bytes in the pane above.
Its placeholder sentence now says exactly that, because the one it carried ("the agent's text, its thinking, its tool
calls … appear here") stopped being true the moment the pane landed. Both retire together, with the transcript's own
ticket.

**Amended by ADR-0147 D5/D7:** the ticket this paragraph names was this one, and the transcript element did retire. The
pane is the box's screen and nothing sits under it but the machine's own `error` blocks; `turn.steer` and `turn.error`
have no producer, and the three frame kinds this paragraph listed are down to one.

**The channel is the route's.** The pane's URL is `wss://` or `ws://` from `location`, over the route's own path
(`sessionActionPath(host, id, "terminal")`); a binary message down goes into `write` unchanged, the bytes from `onData`
go up, and the one text frame is `JSON.stringify({ cols, rows })` — the channel's only control frame, exactly as the
route parses it (ADR-0139). `binaryType` is `arraybuffer`, because a `Blob` would have to be read asynchronously and a
replay's pages would arrive in the order their reads finished rather than the order they were sent.

**A close code is a sentence, and only one of them reconnects.** `1000` is a terminal that has ended, whose whole record
was sent first: the screen stays and a sentence says a resume gives the session a terminal again. `1013` is a pane that
fell behind: it reconnects, up to three times a second apart, and a reconnect **starts the emulator over**, because the
replay is the session's whole record and drawing it into the existing screen would double it — the box is emptied
before the new emulator opens into it, since `open` appends its own element and nothing removes it, so a box left alone
would hold one emulator root per lag. `1003` and `1011` are the machine refusing a message and a failed write into the
pty, each with its own sentence because each is a different thing to tell an operator. A close with no upgrade ever seen is the machine opening no pane (`409 no_terminal`, which a
failed handshake cannot report any other way); a close after one is a connection that dropped. The sockets are closed on
`beforeunload` beside the event streams, because the sweep asks the pane registry for attached readers (ADR-0141) and a
page that navigated away is not one.

**A session on another machine has no pane, and says so.** A hub forwards a request and its body, and a WebSocket
upgrade is neither — ADR-0138 named the forwarding of one as out of scope and unowned — so the screen shows one
sentence naming the machine that owns the session, rather than a socket that would hang.

## Consequences

- **Thirteen tests, at the layer that can fail**: `web/test/terminal.test.ts` — the theme in both schemes, no scheme
  leaving a colour to the library's default, the font from the sheet, bytes written unchanged (including `0xff`, which
  is not valid UTF-8), a keystroke back as bytes, the grid reported when it is known and again when it changes, a grid
  reported by a box that fits exactly the emulator's starting 80×24 (where the fit addon emits no resize at all), a
  scheme change under a running pane re-theming it, a fit that hands the page its visible rectangle — the height and,
  after a pan, the top — and that the shell's rule spends both, `dispose` letting go
  of the emulator, the page and the scheme listener, the two addons loaded, the one-importer rule, and the interface's
  six keys. They are `npm test`'s, and `scripts/verify.sh` gains nothing: there is no browser in the gate.
- **The app's bundle grows**: `web/dist`'s JavaScript is 393 kB (104 kB gzipped) with the emulator in it and its CSS
  13 kB, measured by `npm run build` on this tree. The image's npm cache is 14 MB, measured by filling a scratch cache
  from the new lock.
- **One red, one paper, one ink**: `.error`, `.turn-error` and `.session-error` read `--danger`, the composer and the
  delete dialog read `--screen-paper`, and `body` is the paper in the ink. The palette is the app's, and the terminal's
  is the same eighteen values through one mapping.
- **`main.ts` gains a pane's worth of wiring** and nothing else: `openTerminal`, the four close codes, one sentence per
  ending, and `openSockets`. It still owns every request the screen makes, which is what keeps a pane a connection and
  not a screen.
- **The image's tag moves**, twice over: the recipe's bytes carry the new marker clause, and the tag is a content
  address over them. A machine holding the previous tag rebuilds on the next session, and the gate's `case_server_images`
  rebuilds this repository's project image in any case.

## What this does not measure

- **No browser has drawn a session.** The tests above are the interface, the colour rule and the wiring's shape; that
  xterm prints a character where the pty put it, that a selection copies, that find-in-page finds, and that a phone's
  keyboard shrinks the box are browser facts, and the gate has no browser.
- **The replay's cost into a real emulator** — a gigabyte of `yes` replayed into a phone — is nobody's measurement; the
  server's half is ADR-0140's tests, and what a phone does with the bytes is a manual pass.
- **The colours' contrast**: the eighteen values were chosen by hand for two schemes, and no test computes a ratio.
- **The DOM renderer's speed** on a screen printing a build, which is the trade D4 accepts with no number beside it.

## Amendments this record makes

Each is a short note in the amended file's own terms, where the question was left open.

- **ADR-0135** left the renderer unchosen in its table's last row; D4 answers it, and the three facts the row named are
  kept by the DOM renderer, which xterm 6 makes its only built-in one.
- **ADR-0140** named "the web app's actual pane drawing a replay" as out of scope and "no browser has opened a session"
  as unmeasured; the pane is what this change is, and what is still unmeasured is a browser drawing it.
- **ADR-0123 D2** and **ADR-0127** named the file a recipe copies as invisible to the tag and left the closing to a
  later change: for this repository, the npm cache now has the marker the crate set had, and the check that reads it is
  the same script.
- **ADR-0132**'s rotation sentence quotes `max-height: 60vh` as the transcript's whole height; on this screen the cap is
  `6rem` (D6) and the element is the column's flexible row with the pane's floor beneath it (D5), so that file carries a
  note and the reason the sentence gives — a rotation moves the box with no scroll event to say so — is untouched.

## Out of scope, by name

The chrome's **terminal keys** (Esc, Tab, Ctrl and the four arrows — ADR-0135 D6) and the composer's retirement; the
transcript's retirement and its paging; the spend line, the badge and the preview link, which this change leaves exactly
as it found them; a pane drawn from a session's state rather than attempted against the route (so a `stopped` session
shows the machine's own sentence rather than a state table's); WebGL; a font size an operator can set; and scrolling
back through the history of a *screen* rather than through the recorded bytes.

**Amended by ADR-0145:** the box a session with no terminal draws is now the state's own sentence, drawn inside the
pane's box above the recorded screen the route still serves — so a `stopped` session shows a state table's sentence and
its record, and the route is still what answers whether there is a record to draw.
