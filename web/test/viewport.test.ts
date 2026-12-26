// The visible page: the rectangle a phone's keyboard shrinks and pans, and the rules that spend it (ADR-0142 D5).
//
// **Why this file and not `terminal.test.ts`.** The reader used to be the pane's, because the pane's box is a grid
// divided by a cell; the keyboard, though, is opened by a sheet on a screen with no pane in it, so the numbers are the
// app's rather than one screen's, and the rules that read them are the root's, the shell's and the sheets'. What a
// browser does with them is a browser fact and no gate may have one (ADR-0144), so what is asserted here is the two
// halves that can be read without one: the module's three writes against a stub, and the rules themselves as bytes out
// of `style.css` and `index.html`.
//
// Run with `npm test` in `web/`: node's own test runner, which strips the types. This file sits outside `src`, so
// `tsc --noEmit` does not typecheck it — the `../src/viewport.ts` extension is what node's ESM resolver requires.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { follow, keyboardOpen, settle } from "../src/viewport.ts";
import type { Visible, VisiblePage } from "../src/viewport.ts";

const SHEET = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
const SHELL = readFileSync(new URL("../index.html", import.meta.url), "utf8");

/**
 * One rule out of the sheet, as text.
 *
 * Read as bytes rather than through a stylesheet engine, because there is none here — and the assertion is about the
 * rule the page is drawn by, which is the rule's own declarations and not the cascade: a second rule that overrode one
 * of them would be the thing to write a second test for.
 */
function rule(selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  // The lookbehind is what keeps `body` from being answered by the `html,\nbody` rule above it: a selector that is the
  // second of two on one line is a rule of its own, and this reads the one the page is drawn by.
  const found = new RegExp(`(?<!,)\\n${escaped} \\{([\\s\\S]*?)\\n\\}`).exec(SHEET);
  assert.notEqual(found, null, `the sheet has no \`${selector}\` rule`);
  return found[1];
}

/** The `font-size` a rule declares in pixels, or `null` for a rule that leaves the size to what it inherits. */
function fontSize(selector: string): number | null {
  // The declaration is matched whole and then read as pixels, rather than the pixels being matched out of it: a size
  // spelled another way — `0.8rem`, `small`, a `clamp()` — is a size this helper cannot read, and a helper that answered
  // `null` for it would report the inheriting case for a field that sets a size after all.
  const declared = /font-size:\s*([^;]+);/.exec(rule(selector));
  if (declared === null) {
    return null;
  }
  const pixels = /^(\d+(?:\.\d+)?)px$/.exec(declared[1].trim());
  assert.notEqual(pixels, null, `\`${selector}\` sets a font-size this test cannot read: ${declared[1].trim()}`);
  return Number(pixels[1]);
}

// The page's own reader, stubbed: what it answered, what it was told to write, and the listener it was handed.
function parts(height: number | null) {
  const applied: Visible[] = [];
  const watched: HTMLElement[] = [];
  let watchers: (() => void)[] = [];
  let visible: Visible | null = height === null ? null : { height, top: 0 };

  const seam: VisiblePage = {
    measure: () => visible,
    apply: (page: Visible) => {
      applied.push(page);
    },
    watch: (element: HTMLElement, listener: () => void) => {
      watched.push(element);
      watchers.push(listener);
      return () => {
        watchers = watchers.filter((watcher) => watcher !== listener);
      };
    },
  };

  return {
    seam,
    applied,
    watched,
    // What the browser does when the visible page changes: a rotation, a keyboard, a page it panned.
    changed: () => {
      for (const watcher of watchers) {
        watcher();
      }
    },
    shrinkTo: (next: number | null) => {
      visible = next === null ? null : { height: next, top: visible?.top ?? 0 };
    },
    panTo: (next: number) => {
      if (visible !== null) {
        visible = { height: visible.height, top: next };
      }
    },
  };
}

// A page's root: the stub reader is the only thing that would have touched it.
const ROOT = {} as HTMLElement;

test("every screen follows the visible page, and a browser that cannot say changes nothing", () => {
  const { seam, applied, watched, changed, shrinkTo, panTo } = parts(640);
  follow(ROOT, seam);
  // Written on the way in: a shell and a sheet drawn before the first keyboard are drawn from the layout viewport
  // otherwise, and this is the install that makes them the visible page's.
  assert.deepEqual(applied, [{ height: 640, top: 0 }]);
  // The root is what is watched, and one listener is enough: the pane watches its own box as well because the Changes
  // sheet folding open above it is the same subtraction with no event of its own, and both write the same numbers.
  assert.deepEqual(watched, [ROOT]);
  shrinkTo(410);
  changed();
  panTo(120);
  changed();
  assert.deepEqual(applied, [
    { height: 640, top: 0 },
    { height: 410, top: 0 },
    { height: 410, top: 120 },
  ]);
  // A browser with no `visualViewport` leaves the sheet's own `100dvh` and a zero offset alone: a rectangle of no size
  // would be a shell of no height.
  shrinkTo(null);
  changed();
  assert.equal(applied.length, 3);
});

test("a keyboard is the visible page shrinking well below the layout viewport", () => {
  assert.equal(keyboardOpen(410, 640), true);
  assert.equal(keyboardOpen(640, 640), false);
  // A browser's own toolbar is a small difference, not a keyboard.
  assert.equal(keyboardOpen(560, 640), false);
});

test("a sheet that closed asks the page for its corner back", () => {
  // The platform's own scroll to keep a focused field above the keyboard is not always given back when the keyboard
  // goes, and the write that asks for it is the page's scroll to zero. Stubbed because there is no `window` here.
  const asked: number[][] = [];
  settle({ scrollTo: (x: number, y: number) => asked.push([x, y]) });
  assert.deepEqual(asked, [[0, 0]]);
});

test("the root is a fixed frame, and not a page with its scrollbar hidden", () => {
  // `overflow: hidden` takes the scrollbar away and leaves a box a browser may still scroll: the platform's
  // scroll-into-view for a focused field goes past it, and that scroll is the one that is left behind. A fixed,
  // inset-zero root has nowhere to be scrolled to.
  const root = rule("html");
  assert.match(root, /position: fixed;/);
  assert.match(root, /inset: 0;/);
  assert.match(root, /overflow: hidden;/);
  // The rubber band and the pull-to-refresh are the same gesture as a scroll the page does not have.
  assert.match(root, /overscroll-behavior: none;/);
  assert.match(rule("body"), /overflow: hidden;/);
  // And the shell is a clipping box inside it, so a row wider than the column is clipped rather than a document wider
  // than the screen.
  assert.match(rule("#app"), /overflow: hidden;/);
});

test("the shell and a sheet are the visible page's rectangle, not the layout viewport's", () => {
  // The shell offsets itself by the pan and takes the height, which is the pane's own rule and the sessions screen's.
  const shell = rule("#app");
  assert.match(shell, /top: var\(--screen-visible-top, 0px\);/);
  assert.match(shell, /height: var\(--screen-visible-height, 100dvh\);/);
  // A sheet is a top-layer element and its containing block is the viewport, so it cannot inherit the shell's `top`:
  // it spends both numbers again, lifting its bottom edge by the part of the layout viewport the visible page does not
  // cover — the keyboard's height when one is up. That is the rule that keeps a sheet's lower half out from behind the
  // keyboard.
  const sheet = rule(".sheet-dialog");
  assert.match(sheet, /position: fixed;/);
  assert.match(
    sheet,
    /bottom: calc\(\s*100dvh - var\(--screen-visible-top, 0px\) - var\(--screen-visible-height, 100dvh\)\s*\);/,
  );
  assert.match(sheet, /max-height: calc\(var\(--screen-visible-height, 100dvh\) - 2rem\);/);
});

test("no control a finger types into is under WebKit's auto-zoom threshold", () => {
  // WebKit zooms the page into a focused field whose text is under 16 px, and the zoom is the page's: the visible page
  // becomes smaller than the layout viewport, which is a page that can be panned and a shell drawn inside the wrong
  // rectangle long after the keyboard has gone. The three selectors below are every text control the app draws: the
  // sheet's wells (`textWell`), the address well on the same class, and the bare `select` rule the create sheet's three
  // pickers and the Changes sheet's pickers are all sized by.
  assert.equal(fontSize(".well"), 16);
  assert.equal(fontSize("select"), 16);
  // The address well is a well with the mono face; a size of its own below the well's would be a field the page zooms
  // into while the field above it is left alone.
  // The absence of the declaration, not a size the helper could not read: the well's 16 px is what this field inherits,
  // and any `font-size` here is a size of its own.
  assert.doesNotMatch(rule(".well-address"), /font-size:/, "the address well sets a size of its own");
  assert.match(rule(".well-address"), /font-family: var\(--mono\);/);
  // The second half, which is the only clamp a browser that cannot be told by `touch-action` reads: iOS honours a
  // maximum scale for the automatic zoom and ignores it for a user's pinch, which is why the CSS value is the rule.
  assert.match(SHELL, /maximum-scale=1/);
  assert.match(SHELL, /user-scalable=no/);
});

test("a pinch and a double tap are both nothing, and both scrolls still are", () => {
  // `pan-x pan-y` is the value that keeps the two gestures the app is made of — a list that scrolls and a pane that
  // scrolls — and drops the zoom's two. `manipulation` was the value that kept pinch (ADR-0161 D1, amended): the app is
  // a fixed frame, and on the session screen a page zoom lands on a grid of cells the pty has already sized.
  assert.match(rule("*"), /touch-action: pan-x pan-y;/);
  // On every element rather than on the root, because `touch-action` is not inherited and a browser intersects the
  // value down from the element that was touched: either scroller can be the end of a rule on `html` alone.
  assert.ok(SHEET.includes("\n* {"), "the gesture rule is not the wildcard one");
});
