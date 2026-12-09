# An install is a worker at the root, and it caches nothing

A phone that added Holosmith to its home screen showed a tile the launcher drew itself instead of the mark. The
manifest and the four icons were right — `case_pwa` asserted every one of them — and what the phone was missing was
the file that makes a browser treat a page as an app. `/sw.js` fell through the SPA fallback and answered the shell's
HTML with 200, which no browser registers as a worker.

Chrome's installability check wants a worker whose scope covers the page and a `fetch` handler on it. Without one,
"Add to home screen" makes a **bookmark shortcut**: the launcher picks its own tile — the 32-pixel `favicon-32.png`
scaled up, or nothing — and the manifest's icon list is read by no one. iOS was unaffected, because it reads
`<link rel="apple-touch-icon">` (ADR-0072 D8), so the same page looked installed on one platform and not on the other.

The worker went with ADR-0147 D6, and that is what this undoes: the notification channel retired with the turn it
existed for, and the worker was written for the push, so it went too. What it was *also* doing was carrying the
install. So the file comes back with none of the push in it — no cache, no `respondWith`, no subscription — and the
three statements it is made of are all the browser's own API.

## D1 — `web/public/sw.js` is a plain file, and the URL is the whole contract

A service worker must be a file of its own at a **fixed** URL, and its scope is its own directory. So the app's worker
is `web/public/sw.js`: Vite copies `public/` into `web/dist` verbatim and unhashed (ADR-0160 already vendors the faces
and the mark that way), the served path is `/sw.js`, and the scope is `/` from the file's own address. No
`{scope}` option is passed: a scope named in the call would be a second spelling of where the file lives.

**ADR-0072 D4 chose the other arm — `build.lib` in a second Vite config, built from `web/src/sw.ts` — and it did so to
put the four sentences, the id rule and the flattened body in one home.** There is no copy in this file any more: it
is three `addEventListener` calls, with `skipWaiting()` on install and `clients.claim()` on activate, and nothing to
import and nothing for `npm test` to own. A second Rollup shape, `emptyOutDir: false`, `publicDir: false` and
`minify: false` would then exist to produce a file a reader can already read, so this ADR takes the arm D4 rejected,
for the reason D4's own table gives: the plain file had to restate copy that no longer exists.

**The events are exactly three.** There is no old state to migrate, so the take-over is immediate, and only a worker
with a predecessor has anything to wait for — waiting for every tab of it to close would leave the page that
registered it uninstallable until the operator closed the app it was in. `fetch` has a listener and an empty body:
**the listener is the fact the check reads**, and the handler answering no request is what keeps every one of them the
network's.

**A cache is the one thing this file may not have.** A worker that caches is a second copy of an app that
`scripts/deploy.sh` cannot move (ADR-0134): an upgrade writes the release tree, and the phone would go on drawing the
old shell until the cache's own rule let go. It is the same rule the app already keeps — every value a screen shows
came from a response or a stream frame, so a reconnect has nothing to reconcile and there is no cache to invalidate
(ADR-0017) — and a cache-less worker is what ADR-0072 D9's demo measured as installable.

## D2 — The page registers it, and a refusal is swallowed

`main.ts`'s `registerWorker()` is the whole of the page's half: `navigator.serviceWorker.register("/sw.js")` behind
`"serviceWorker" in navigator`, with the refusal caught and dropped.

**Why the guard as well as the catch.** A browser with no worker API at all has no `serviceWorker` property, and the
guard is what makes the page's own code say so rather than a `TypeError` in a promise nobody reads.

**Why the refusal is dropped.** Workers exist only in a **secure context**. `docs/remote-access.md`'s wifi path is
plain HTTP and can never install, and that is the operator's address rather than a page that failed: a page that drew
its unreachable screen over a browser rule would tell the operator the machine had broken. The registration is the
page's only act with no screen behind it, so it is the only one whose failure has nothing to say.

**It is registered on every load, and that is not a cost worth avoiding.** The browser compares the script's bytes and
updates the worker itself; this file holds no state, so a repeated registration is one request for 1.7 kB that a
cache-less worker sends to the network like any other.

## D3 — The manifest gains an identity, a language and a direction; the shell gains two attributes

- **`"id": "/"`.** The browser files an installed app under this, and it defaults to `start_url` — which is why the two
  are spelled the same here. Naming it makes the identity explicit: an app whose `start_url` moved later would
  otherwise be filed as a second app, with the first one's tile still on the home screen.
- **`"lang": "en"` and `"dir": "ltr"`.** A home screen draws `name` and `short_name` in the manifest's own language and
  direction, not the page's, and the app's words are English in a left-to-right layout.
- **`sizes="180x180"` on the apple-touch link.** iOS chooses a candidate by the declared size; a link without one
  leaves that choice to a guess.
- **`<meta name="mobile-web-app-capable" content="yes">` beside iOS's own.** The standard spelling is what a non-Apple
  browser reads for a standalone window, and iOS reads its `apple-mobile-web-app-*` names. Both are a line; neither is
  a manifest field.
- **The manifest names no worker.** There is no such field in the manifest's own shape, so the two halves of an install
  are linked by nothing but the page: the shell links the manifest and the page registers the worker.

## D4 — What the gate measures, and what only a phone can

The facts a browser's judgement reads are on the wire, and each layer measures the one it can see:

| Layer | What it asserts |
| --- | --- |
| `web/test/pwa.test.ts` (7 tests) | the manifest's `id`, `start_url`, `scope` and `display`; its name, language and direction; the two `any` icons and the one `maskable`; every icon's `IHDR` — its claimed size, 8 bits a channel, truecolour RGB; the shell's four tags; the worker's three events, its `skipWaiting()` and `clients.claim()`, and the absent `respondWith`/`caches.`; the page's registration, its guard and its caught refusal |
| `web.rs`'s embed test | `/sw.js` is in the embedded app, is served as `text/javascript; charset=utf-8`, and carries the `fetch` listener |
| `case_pwa` | `/sw.js` is this tree's file byte for byte, not the shell, carries the listener, and the served bundle carries `serviceWorker.register("/sw.js")` |

**Installed is not a fact any gate can have.** Whether a browser offers to install the app is
`Page.getInstallabilityErrors`' answer, the check needs a browser, and no gate may have one (ADR-0018's rule).
ADR-0072 D9's demo was the last reader of that judgement — its one answer was `[in-incognito]`, the automation profile
and nothing about the app — and it is gone with the worker it drove. So what is proven here is that the file exists at
the URL a worker's scope follows from, says what the check reads, and is served as JavaScript; that a phone then draws
the mark's tile rather than one of its own is a phone's word, and this ADR's author has none: **the install was not
measured on a device.**

A launcher also keeps the icon and the name it read **at install time**. An app added before an icon changed shows the
old one however right the server is, and the only fix is to remove it and add it again — which is the sentence
`docs/remote-access.md` now carries, with the secure-context rule beside it.

## What this amends

- **ADR-0072 D4 — its arm is the one not taken, and its worker's `fetch` rule is history.** The push worker had no
  `fetch` handler **on purpose**, which is the one thing an install cannot do without; the file that comes back is the
  install's, and D4's `build.lib` shape existed for copy this file does not carry (D1).
- **ADR-0072 D9 — its split stands and its assertions are back in part.** The split is still "the files' bytes and the
  served answers are the gate's, the rules are `npm test`'s, and the browser's judgement is nobody's"; what returns is
  `case_pwa`'s worker section and a node test for the manifest, held to a worker with no cache and no push in it.
- **ADR-0147 D6 — what went was the push half.** The worker is in that decision's list because the notification
  channel was its subject; the install was not, and the file comes back at the same URL with none of the push.
- **ADR-0072's first paragraph** still reads "its subject is gone", and the push half of it is: the VAPID pair, the
  subscription routes and `/api/health`'s key are deleted and stay deleted.
