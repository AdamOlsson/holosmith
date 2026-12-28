// The installable app (ADR-0072, ADR-0163): the manifest and the icons a home screen reads, the shell's tags, and the
// worker a browser wants before it treats the page as an app. Installability itself is a browser's judgement and no
// gate may have one (ADR-0018's rule), so what is asserted here are the facts that judgement reads, in the files the
// binary serves.
//
// `case_pwa` is the other half and reads the same bytes off a booted artifact, which is the only place a served content
// type can be seen. This file reads them from the tree, which is the only place a file's own address can be read: that
// the worker sits at the root of `public/` is the whole of its scope rule, and no served answer expresses it.
//
// Run with `npm test` in `web/`: node's own runner, which strips the types. This file sits outside `src`, so
// `tsc --noEmit` does not typecheck it — but the gate runs it, and every path below is read as bytes rather than
// imported, so node's ESM resolver has nothing to require an extension of.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

type Icon = { src: string; sizes: string; type: string; purpose: string };

type Manifest = {
  id: string;
  name: string;
  short_name: string;
  description: string;
  lang: string;
  dir: string;
  start_url: string;
  scope: string;
  display: string;
  background_color: string;
  theme_color: string;
  icons: Icon[];
};

function read(path: string): string {
  return readFileSync(new URL(path, import.meta.url), "utf8");
}

// The app's files, named once so a test's failure names the file it read.
const MANIFEST = "../public/manifest.webmanifest";
const WORKER = "../public/sw.js";
const SHELL = "../index.html";
const PAGE = "../src/main.ts";

const manifest = JSON.parse(read(MANIFEST)) as Manifest;

// One PNG's header: the eleven bytes every icon is judged by. `IHDR` is the first chunk of a PNG by the format's own
// rule, and its data begins at byte 16 — the signature, the chunk's length and its type are the fifteen before it —
// as two 32-bit dimensions, then the bit depth and the colour type.
const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

function ihdr(path: string): {
  width: number;
  height: number;
  depth: number;
  colour: number;
} {
  const bytes = readFileSync(new URL(path, import.meta.url));
  assert.deepEqual(
    [...bytes.subarray(0, 8)],
    PNG_SIGNATURE,
    `${path} is not a PNG`,
  );
  assert.equal(
    bytes.subarray(12, 16).toString("latin1"),
    "IHDR",
    `${path} does not start with an IHDR chunk`,
  );
  return {
    width: bytes.readUInt32BE(16),
    height: bytes.readUInt32BE(20),
    depth: bytes[24],
    colour: bytes[25],
  };
}

test("the manifest is one app at the root, and an install reads it as standalone", () => {
  // `id` is the name the browser files the installed app under, and it defaults to `start_url`. Naming it equal pins
  // the identity: an app whose `id` moved later would be a second app on the home screen, beside the first one's tile.
  assert.equal(manifest.id, "/");
  assert.equal(manifest.start_url, "/");
  // The scope is what makes every screen a member of the app rather than a browser page: the shell answers every
  // non-`/api/` path (ADR-0007), so a session's screen opened from the list is still inside it.
  assert.equal(manifest.scope, "/");
  assert.equal(manifest.display, "standalone");
});

test("the manifest says which words the app is called, in which language, and in which direction", () => {
  // A home screen draws the `name` from the manifest in the manifest's own `lang` and `dir`, not the page's, so an
  // entry with no language is a name in whatever the launcher guesses.
  assert.equal(manifest.name, "Holosmith");
  assert.equal(manifest.short_name, "Holosmith");
  assert.equal(manifest.lang, "en");
  assert.equal(manifest.dir, "ltr");
  assert.ok(manifest.description.length > 0, "the manifest has no description");
});

test("the manifest names two `any` icons and one `maskable`", () => {
  // Two `any` sizes because a launcher picks the closest and will not install without a 192 and a 512; the third is the
  // `maskable` one, which is what Android's adaptive mask crops — a non-maskable icon cropped by guesswork loses the
  // mark's edges.
  assert.deepEqual(
    manifest.icons.map((icon) => [icon.sizes, icon.purpose]),
    [
      ["192x192", "any"],
      ["512x512", "any"],
      ["512x512", "maskable"],
    ],
  );
  for (const icon of manifest.icons) {
    assert.equal(icon.type, "image/png", icon.src);
  }
});

test("every icon is an 8-bit RGB PNG of the size it claims", () => {
  // A launcher reads the header and trusts it: a file whose `sizes` says 512 and whose `IHDR` says 256 is an icon drawn
  // at half size, and a colour type the browser cannot decode is no icon at all. The fourth file is iOS's, which is
  // read from the shell's link rather than the manifest's list (ADR-0072 D8).
  const icons = [
    ...manifest.icons.map((icon) => [icon.src, icon.sizes]),
    ["/icons/apple-touch-icon-180.png", "180x180"],
  ];
  for (const [src, sizes] of icons) {
    const header = ihdr(`../public${src}`);
    assert.equal(`${header.width}x${header.height}`, sizes, `${src} is not ${sizes}`);
    assert.equal(header.depth, 8, `${src} is not 8 bits per channel`);
    assert.equal(header.colour, 2, `${src} is not truecolour RGB`);
  }
});

test("the shell names the manifest, the icons and both capability metas", () => {
  const shell = read(SHELL);
  for (const needle of [
    '<link rel="manifest" href="/manifest.webmanifest" />',
    // iOS picks a candidate by `sizes`; a link without one leaves the choice to a guess.
    '<link rel="apple-touch-icon" href="/icons/apple-touch-icon-180.png" sizes="180x180" />',
    '<meta name="apple-mobile-web-app-capable" content="yes" />',
    // The standard spelling beside iOS's, which is the one Android and the desktop read.
    '<meta name="mobile-web-app-capable" content="yes" />',
  ]) {
    assert.ok(shell.includes(needle), `the shell does not carry ${needle}`);
  }
});

test("the shell's seed is the app bar rather than a placeholder", () => {
  // What a browser paints between this document and the first screen `main.ts` draws (ADR-0181): the body is `appBar` as
  // markup — the mark and the wordmark — so a cold load, a home-screen launch and a shared link all look like the app
  // they are opening. It is asserted here because no gate has a browser and this file is what reads the shell as the
  // bytes it is.
  const shell = read(SHELL);
  for (const needle of [
    '<title>Holosmith</title>',
    '<header class="app-bar">',
    '<a class="brand-link" href="/"',
    'src="/logo.png"',
    '<span class="brand-name"',
    ">Holosmith</span",
    "<noscript",
  ]) {
    assert.ok(shell.includes(needle), `the seed does not carry ${needle}`);
  }
  // The restored app bar menu (ADR-0211, ADR-0212): the gear, its spacer and both items — Retrospective at
  // `/retrospective` and the Update button that opens the sheet in `appBar`.
  for (const needle of [
    'class="gear"',
    'aria-haspopup="menu"',
    'aria-label="Menu"',
    'aria-controls="app-menu"',
    '<span class="app-bar-spacer"></span>',
    'class="menu"',
    'href="/retrospective"',
    ">Retrospective</a>",
    'id="app-menu-update"',
    'role="menuitem">Update</button>',
  ]) {
    assert.ok(shell.includes(needle), `the seed does not carry ${needle}`);
  }
  assert.ok(!shell.includes('aria-label="Settings"'), "the seed still carries a settings control");
  // The banner the seed used to be: a bare heading over the word `Loading…`, which is what read as broken markup.
  assert.ok(!shell.includes("Loading…"), "the seed still paints Loading…");
  assert.ok(!shell.includes("<h1>Holosmith</h1>"), "the seed is still a bare heading");
  // The version is the one thing in the bar that a static file cannot hold: it is a fact about `/api/health`, and a
  // value written here would be a claim about a machine the file knows nothing about.
  assert.ok(!shell.includes('class="version"'), "the seed draws a version no static file can know");
});

test("the worker's three events are the whole of it, and it caches nothing", () => {
  const worker = read(WORKER);
  // The `fetch` listener is the fact the installability check reads. The other two take the worker over at once, which
  // costs nothing when there is no old state to replace.
  assert.deepEqual(
    [...worker.matchAll(/addEventListener\("([a-z]+)"/g)].map((match) => match[1]),
    ["install", "activate", "fetch"],
  );
  assert.ok(worker.includes("skipWaiting()"), "the worker does not take over on install");
  assert.ok(worker.includes("clients.claim()"), "the worker does not claim the page that registered it");
  // A cache would be a second copy of an app a deploy cannot move, and a `respondWith` would be the worker answering
  // instead of the network (ADR-0017). Neither is in the file, and neither may arrive without an ADR. The needle is the
  // call's own parentheses, so the comments above — which say what the file refuses to do — are not what it measures.
  assert.ok(!worker.includes("respondWith("), "the worker answers a request");
  assert.ok(!worker.includes("caches."), "the worker holds a cache");
});

test("the page registers the worker, and a browser without one is left alone", () => {
  // The scope is the worker's own directory, so the file has to be at the root of the served tree with the app — which
  // is what `public/sw.js` is, and why `case_pwa` reads it at `/sw.js`.
  const page = read(PAGE);
  assert.ok(
    page.includes('navigator.serviceWorker.register("/sw.js")'),
    "the page never registers the worker",
  );
  // A page whose refusal escaped would draw an unreachable screen on an origin that has no workers at all: a plain-HTTP
  // address is the operator's, not a failure of the app.
  assert.ok(
    page.includes('if (!("serviceWorker" in navigator))'),
    "the page asks for the worker API without guarding it",
  );
  assert.ok(
    page.includes('register("/sw.js").catch('),
    "the page lets a refused registration escape",
  );
});
