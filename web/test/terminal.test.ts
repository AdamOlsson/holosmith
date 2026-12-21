// The pane's interface, driven against a stub (ADR-0142). The module is one interface over an emulator, so what a test
// can measure without a browser is that interface and the colour rule behind it: the eight functions, the grid a rotation
// moves, a grid read back when the fit changes nothing, the mark a connection resumes from, the scheme a running page
// switches under the pane, and the eighteen colours read out of the sheet in both schemes. Nothing here proves that xterm prints a character where a
// cursor is — that is a browser fact, and the gate has no browser (ADR-0018's rule, one screen over).
//
// The stub is why the module takes what it draws: `web/test/` has no DOM, so an emulator, its two addons, the sheet and
// the visible page are all passed in, and the plain object below is a pane's element because nothing here touches one.
//
// Run with `npm test` in `web/`: node's own test runner, which strips the types. This file sits outside `src`, so
// `tsc --noEmit` does not typecheck it — the `../src/terminal.ts` extension is what node's ESM resolver requires.

import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";

import { open } from "../src/terminal.ts";
import type { Grid, Pane, Seam, Visible } from "../src/terminal.ts";

// The ANSI slots, in the order the emulator's theme names them. `ink` and `paper` are the app's own two and are the
// `foreground` and `background`; the sixteen are the pairs every terminal program writes into.
const SLOTS = [
  "black",
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
];

/** The custom property a slot is spelled as: `brightBlack` is `--ansi-bright-black`. */
function property(slot: string): string {
  return `--ansi-${slot.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`)}`;
}

/**
 * `style.css`'s custom properties: one `:root` block, because the app is one scheme (ADR-0160).
 *
 * Read as text rather than through a stylesheet engine, because there is no engine here and because the assertion is
 * about the sheet being one home for the colours: every name the pane reads is a name the sheet carries.
 */
function sheet(): Map<string, string> {
  return declarations(readFileSync(new URL("../src/style.css", import.meta.url), "utf8"));
}

/** The `--name: value;` pairs of the first block in `text`, which is the `:root` a scheme is written in. */
function declarations(text: string): Map<string, string> {
  const start = text.indexOf(":root {");
  assert.notEqual(start, -1, "the sheet has no `:root` block to read a scheme out of");
  const end = text.indexOf("}", start);
  assert.notEqual(end, -1, "the sheet's `:root` block is not closed");
  const found = new Map<string, string>();
  for (const line of text.slice(start, end).split("\n")) {
    const match = /^\s*(--[a-z-]+):\s*(.+);\s*$/.exec(line);
    if (match !== null) {
      found.set(match[1], match[2].trim());
    }
  }
  return found;
}

// What the stub emulator was made with and told, which is everything the pane's interface is.
type Options = {
  theme: Record<string, string>;
  fontFamily: string;
  fontSize: number;
  cursorBlink: boolean;
};

/**
 * The pane's four parts, all stubbed: the emulator (which records what it was made with and what it was written), the
 * fit addon (which hands the emulator a grid), the web-links addon (which is never asked anything), and the page.
 *
 * `made` is one entry per emulator the pane has made, in order, which is also how the fit addon finds the emulator: a
 * real `FitAddon` is given one by the emulator, and this stub finds it the way a test can.
 */
function parts(height: number | null, colours: Map<string, string>) {
  const made: StubTerminal[] = [];
  const applied: Visible[] = [];
  let watchers: (() => void)[] = [];
  let schemeWatchers: (() => void)[] = [];
  let cells: Grid = { cols: 80, rows: 24 };
  // The scheme the page is in, which changes while a pane is open and which a styles read answers from.
  let scheme = colours;
  let visible: Visible | null = height === null ? null : { height, top: 0 };
  // How many times the fit actually resized the emulator, which is what makes "the addon fired nothing" assertable.
  let resizes = 0;

  class StubTerminal {
    options: Options;
    // The grid the emulator is drawing in: the fit addon resizes these, and the pane reads them back.
    cols = 80;
    rows = 24;
    written: Uint8Array[] = [];
    // What each write's callback was, in hand-over order: the test fires them one at a time, because a real emulator
    // parses asynchronously and "these bytes are drawn" is the only fact a resume point may be built on.
    pending: (() => void)[] = [];
    opened: unknown[] = [];
    addons: unknown[] = [];
    disposed = false;
    focused = 0;
    data: ((data: string) => void) | null = null;
    resize: ((size: Grid) => void) | null = null;
    constructor(options: Options) {
      this.options = options;
      made.push(this);
    }
    open(element: HTMLElement): void {
      this.opened.push(element);
    }
    write(data: Uint8Array, done: () => void): void {
      this.written.push(data);
      this.pending.push(done);
    }
    /** Draw what was written: the emulator's own callback for the oldest write still queued. */
    draw(): void {
      this.pending.shift()?.();
    }
    focus(): void {
      this.focused += 1;
    }
    dispose(): void {
      this.disposed = true;
    }
    loadAddon(addon: unknown): void {
      this.addons.push(addon);
    }
    onData(listener: (data: string) => void) {
      this.data = listener;
      return { dispose: () => (this.data = null) };
    }
    onResize(listener: (size: Grid) => void) {
      this.resize = listener;
      return { dispose: () => (this.resize = null) };
    }
  }

  // A fit addon is a size: `fit()` is what a real one does with the box, which is to resize the emulator it was loaded
  // into **only when the grid it computed differs from the one the emulator already has**. That condition is the whole
  // reason this stub may not always fire: an emulator starts at 80×24, so an always-firing fit hides the box that fits
  // exactly the starting grid and emits nothing.
  class StubFit {
    fit(): void {
      const emulator = made.at(-1);
      if (emulator === undefined || (emulator.cols === cells.cols && emulator.rows === cells.rows)) {
        return;
      }
      emulator.cols = cells.cols;
      emulator.rows = cells.rows;
      resizes += 1;
      emulator.resize?.(cells);
    }
  }

  class StubWebLinks {}

  const seam: Seam = {
    terminal: StubTerminal as unknown as Seam["terminal"],
    fit: StubFit as unknown as Seam["fit"],
    webLinks: StubWebLinks as unknown as Seam["webLinks"],
    // A styles read is live, as `getComputedStyle`'s declaration is: it answers the scheme the page is in now.
    styles: { getPropertyValue: (name: string) => scheme.get(name) ?? "" },
    scheme: {
      watch: (listener: () => void) => {
        schemeWatchers.push(listener);
        return () => {
          schemeWatchers = schemeWatchers.filter((watcher) => watcher !== listener);
        };
      },
    },
    page: {
      measure: () => visible,
      apply: (page: Visible) => {
        applied.push(page);
      },
      watch: (_element: HTMLElement, listener: () => void) => {
        watchers.push(listener);
        return () => {
          watchers = watchers.filter((watcher) => watcher !== listener);
        };
      },
    },
  };

  return {
    seam,
    made,
    applied,
    // What the browser does when the visible page changes: a rotation, a keyboard, a box that moved.
    changed: () => {
      for (const watcher of watchers) {
        watcher();
      }
    },
    watching: () => watchers.length,
    // The grid the next fit will land on.
    resize: (next: Grid) => {
      cells = next;
    },
    // The visible page's new height, at the pan it already had: a rotation, or a keyboard with the page where it was.
    shrinkTo: (next: number | null) => {
      visible = next === null ? null : { height: next, top: visible?.top ?? 0 };
    },
    // The browser pans the visible page into the layout, which is what iOS does for a keyboard and what `offsetTop`
    // answers: the height stays and the page moves.
    panTo: (next: number) => {
      if (visible !== null) {
        visible = { height: visible.height, top: next };
      }
    },
    // The operator switches the OS scheme: the sheet re-themes the app, and the pane is told.
    schemeTo: (next: Map<string, string>) => {
      scheme = next;
      for (const watcher of schemeWatchers) {
        watcher();
      }
    },
    schemeWatching: () => schemeWatchers.length,
    // How many times the fit handed the emulator a grid, which is what a box that fits exactly emits none of.
    resizes: () => resizes,
  };
}

// A pane's element: the stub emulator and the stub page are the only two things that would have touched it.
const BOX = {} as HTMLElement;

test("the theme is the sheet's eighteen colours", () => {
  {
    const scheme = sheet();
    const { seam, made } = parts(640, scheme);
    open(BOX, seam);
    const theme = made[0].options.theme;
    // Ink is the foreground and paper the background, and the cursor is those two rather than a nineteenth colour.
    assert.equal(theme.foreground, scheme.get("--screen-ink"));
    assert.equal(theme.background, scheme.get("--screen-paper"));
    assert.equal(theme.cursor, scheme.get("--screen-ink"));
    assert.equal(theme.cursorAccent, scheme.get("--screen-paper"));
    // Every ANSI slot is the sheet's own, which is the mapping: `black` is `--ansi-black` and not, say, the app's ink.
    for (const slot of SLOTS) {
      assert.equal(theme[slot], scheme.get(property(slot)), `${slot} is not the sheet's ${property(slot)}`);
    }
  }
});

test("no slot is left to the library's default, and no two are one colour", () => {
  const scheme = sheet();
  const { seam, made } = parts(640, scheme);
  open(BOX, seam);
  const theme = made[0].options.theme;
  const values = [...SLOTS.map((slot) => theme[slot]), theme.foreground, theme.background];
  for (const value of values) {
    // An empty string is a custom property the sheet does not carry, and the library's own default colour rather than
    // a colour of the app's.
    assert.notEqual(value, "", "a theme entry is empty: the sheet and the mapping disagree about a name");
  }
  // Eighteen colours, not one colour eighteen times: a mapping that read one property for every slot would pass the
  // assertions above.
  assert.equal(new Set(values).size, values.length, "two slots are the same colour");
});

test("the cell's font is the sheet's monospace stack", () => {
  const light = sheet();
  const { seam, made } = parts(640, light);
  open(BOX, seam);
  assert.equal(made[0].options.fontFamily, light.get("--mono"));
  assert.notEqual(light.get("--mono"), "");
});

test("the emulator's cell is the sheet's --cell-font: a phone's 11 px", () => {
  const phone = sheet();
  assert.equal(phone.get("--cell-font"), "11px");
  const { seam, made } = parts(640, phone);
  open(BOX, seam);
  assert.equal(made[0].options.fontSize, 11);
  assert.equal(Number.isInteger(made[0].options.fontSize), true);
});

test("the emulator's cell is the sheet's --cell-font: a desktop's 13 px", () => {
  const desktop = new Map(sheet());
  desktop.set("--cell-font", "13px");
  const { seam, made } = parts(640, desktop);
  open(BOX, seam);
  assert.equal(made[0].options.fontSize, 13);
  assert.equal(Number.isInteger(made[0].options.fontSize), true);
});

test("a --cell-font that is absent or not whole pixels falls back to the phone's 11 px", () => {
  const absent = new Map(sheet());
  absent.delete("--cell-font");
  for (const declared of [absent, "13", "13.5px", "0px", "-13px", "calc(13px)", "large"]) {
    const styles = declared instanceof Map ? declared : new Map(sheet());
    if (typeof declared === "string") {
      styles.set("--cell-font", declared);
    }
    const { seam, made } = parts(640, styles);
    open(BOX, seam);
    assert.equal(
      made[0].options.fontSize,
      11,
      `--cell-font: ${typeof declared === "string" ? declared : "(absent)"} did not fall back to 11`,
    );
  }
  // Padded whitespace is still the pixel value it spells.
  const padded = new Map(sheet());
  padded.set("--cell-font", " 13px ");
  const { seam, made } = parts(640, padded);
  open(BOX, seam);
  assert.equal(made[0].options.fontSize, 13);
});

test("a byte written reaches the emulator unchanged, including one that is not text", () => {
  const light = sheet();
  const { seam, made } = parts(640, light);
  const pane = open(BOX, seam);
  // A terminal's output is not required to be valid UTF-8, and `0xff` alone is not: a pane that decoded on the way in
  // would replace it.
  const bytes = new Uint8Array([0xff, 0x1b, 0x5b, 0x33, 0x32, 0x6d]);
  pane.write(bytes, 1);
  assert.deepEqual([...made[0].written[0]], [0xff, 0x1b, 0x5b, 0x33, 0x32, 0x6d]);
});

test("a keystroke comes back as bytes, encoded once", () => {
  const light = sheet();
  const { seam, made } = parts(640, light);
  const pane = open(BOX, seam);
  const typed: Uint8Array[] = [];
  pane.onData((bytes) => typed.push(bytes));
  // What a real emulator reports for a typed command: a string, because the library's own event is a string.
  made[0].data?.("ls -la\r");
  assert.equal(typed.length, 1);
  // The terminal channel carries bytes, so what the channel would send is the same characters as UTF-8.
  assert.equal(new TextDecoder().decode(typed[0]), "ls -la\r");
});

test("a grid is reported as soon as it is known, and again when it changes", () => {
  const light = sheet();
  const { seam, resize } = parts(640, light);
  const pane = open(BOX, seam);
  const grids: Grid[] = [];
  pane.onResize((grid) => grids.push(grid));
  // `open` fits before it answers, so a listener registered a moment later is told the grid the pane is already
  // drawing in — which is the report the channel needs and the reason a pane does not have to be fitted twice.
  assert.deepEqual(grids, [{ cols: 80, rows: 24 }]);
  // A rotation is a new box and a new grid.
  resize({ cols: 40, rows: 18 });
  pane.fit();
  assert.deepEqual(grids, [
    { cols: 80, rows: 24 },
    { cols: 40, rows: 18 },
  ]);
});

test("a pane that fits exactly the emulator's starting grid still reports it", () => {
  const light = sheet();
  // The box divides into the 80×24 an emulator already draws in, so a real `FitAddon` proposes the grid the emulator has
  // and calls no `resize` at all.
  const { seam, resizes } = parts(640, light);
  const pane = open(BOX, seam);
  const grids: Grid[] = [];
  pane.onResize((grid) => grids.push(grid));
  assert.equal(resizes(), 0, "the fit resized an emulator that was already in the box's grid");
  // And the pane knows it anyway: the grid is the channel's one control frame, and a pane that reported nothing would
  // contribute nothing to the session's smallest-wins answer, so a second pane's larger grid would become the session's.
  assert.deepEqual(grids, [{ cols: 80, rows: 24 }]);
});

test("a scheme change under a running pane re-reads the sheet", () => {
  const light = sheet();
  const { seam, made, schemeTo } = parts(640, light);
  open(BOX, seam);
  assert.equal(made[0].options.theme.foreground, light.get("--screen-ink"));
  // The pane's colours are a JavaScript object, and the sheet is what re-themes the app around it — so the emulator is
  // handed the sheet's properties again when the page says the preference moved. There is one scheme to read today
  // (ADR-0160) and the seam is still the pane's way of re-reading, which is what this pins.
  const moved = new Map(light);
  moved.set("--screen-ink", "#101010");
  moved.set("--screen-paper", "#020202");
  moved.set("--ansi-red", "#ff0000");
  schemeTo(moved);
  const theme = made[0].options.theme;
  assert.equal(theme.foreground, "#101010");
  assert.equal(theme.background, "#020202");
  assert.equal(theme.red, "#ff0000");
  for (const slot of SLOTS) {
    assert.equal(theme[slot], moved.get(property(slot)), `${slot} did not follow the sheet`);
  }
});

test("a fit asks the addon and hands the page its visible rectangle", () => {
  const light = sheet();
  const { seam, applied, changed, shrinkTo, panTo } = parts(640, light);
  const pane = open(BOX, seam);
  // The two numbers `style.css`'s shell reads, written once on the way in: a pane that never reports them leaves the
  // page on its own `100dvh` at the top of the layout viewport, which a phone's keyboard does not shrink.
  assert.deepEqual(applied, [{ height: 640, top: 0 }]);
  // The on-screen keyboard is a visual-viewport change and no window resize, so the page is what says so.
  shrinkTo(410);
  changed();
  assert.deepEqual(applied, [
    { height: 640, top: 0 },
    { height: 410, top: 0 },
  ]);
  // And the keyboard pans the visible page into the layout as well as shrinking it: iOS answers that pan as
  // `offsetTop`, and the shell is drawn at it so its box is the page an operator is looking at rather than the top of
  // a layout whose first rows the status bar's glass is blurring (ADR-0142 D5).
  panTo(120);
  changed();
  assert.deepEqual(applied, [
    { height: 640, top: 0 },
    { height: 410, top: 0 },
    { height: 410, top: 120 },
  ]);
  // A browser that cannot say leaves the page's own rule alone rather than reporting a rectangle of no size.
  shrinkTo(null);
  pane.fit();
  assert.equal(applied.length, 3);
});

test("dispose lets go of the emulator, the page and every listener", () => {
  const light = sheet();
  const { seam, made, changed, resize, watching, schemeWatching, schemeTo } = parts(640, light);
  const pane = open(BOX, seam);
  const grids: Grid[] = [];
  pane.onResize((grid) => grids.push(grid));
  pane.dispose();
  assert.equal(made[0].disposed, true);
  assert.equal(watching(), 0, "the page still holds a listener for a pane that is gone");
  assert.equal(schemeWatching(), 0, "the page still tells a pane that is gone about the scheme");
  // A box that moved afterwards fits nothing, and a grid nothing reports — and a scheme the page switched after the
  // pane was let go does not reach it either.
  resize({ cols: 10, rows: 10 });
  changed();
  schemeTo(sheet());
  pane.fit();
  assert.deepEqual(grids, [{ cols: 80, rows: 24 }]);
});

test("a pane brings the emulator and its two addons, and focuses when it is asked to", () => {
  const light = sheet();
  const { seam, made } = parts(640, light);
  const pane = open(BOX, seam);
  // One emulator, two addons: the fit that divides the box, and the links a program's URLs become.
  assert.equal(made.length, 1);
  assert.equal(made[0].addons.length, 2);
  assert.equal(made[0].opened[0], BOX);
  pane.focus();
  assert.equal(made[0].focused, 1);
});

test("the library is imported by one file, and it is the pane's", () => {
  // The module boundary is the whole point of the ticket: a second `@xterm/` import is a second place the choice of
  // emulator is made, and the app's answer to "which terminal" would have two answers.
  const source = new URL("../src/", import.meta.url);
  const importers = readdirSync(source)
    .filter((name) => name.endsWith(".ts"))
    .filter((name) => readFileSync(new URL(name, source), "utf8").includes("@xterm/"));
  assert.deepEqual(importers, ["terminal.ts"]);
});

// A `Pane` is what `open` answers, and this is the assertion that an unchecked file still says so: the annotation is
// erased by node's type stripping, and the eight functions are the ones `main.ts` calls.
test("open answers the interface, and nothing more", () => {
  const light = sheet();
  const { seam } = parts(640, light);
  const pane: Pane = open(BOX, seam);
  assert.deepEqual(Object.keys(pane).sort(), [
    "dispose",
    "fit",
    "focus",
    "mark",
    "onData",
    "onResize",
    "wheel",
    "write",
  ]);
});

// The resume point, which is the one fact a kept screen adds (ADR-0180): a connection may only resume from a seq whose
// bytes the emulator has drawn, and the emulator draws asynchronously.
test("the mark is null until the emulator has drawn, and then the seq of what it drew", () => {
  const light = sheet();
  const { seam, made } = parts(640, light);
  const pane = open(BOX, seam);
  assert.equal(pane.mark(), null, "a pane that has drawn nothing has no mark");
  pane.write(new Uint8Array([0x61]), 7);
  // Handed over is not drawn: a mark named here would make the next connection skip bytes the screen never showed.
  assert.equal(pane.mark(), null, "bytes still in the emulator's queue were counted as drawn");
  made[0].draw();
  assert.equal(pane.mark(), 7);
});

test("the mark follows the order the emulator draws in, not the order the bytes were handed over", () => {
  const light = sheet();
  const { seam, made } = parts(640, light);
  const pane = open(BOX, seam);
  // A page is one or more messages and each is named after itself, so a burst hands several writes over before any of
  // them is drawn: the mark is the last one *drawn*, which is one write behind at every point in between.
  for (const seq of [1, 2, 3]) {
    pane.write(new Uint8Array([0x30 + seq]), seq);
  }
  assert.equal(pane.mark(), null, "three queued writes were reported as drawn");
  made[0].draw();
  assert.equal(pane.mark(), 1);
  made[0].draw();
  assert.equal(pane.mark(), 2, "the mark is a write that was still queued");
  made[0].draw();
  assert.equal(pane.mark(), 3);
});

test("a pane that is let go has no mark for anything to resume from", () => {
  const light = sheet();
  const { seam, made } = parts(640, light);
  const pane = open(BOX, seam);
  pane.write(new Uint8Array([0x61]), 1);
  made[0].draw();
  assert.equal(pane.mark(), 1);
  pane.dispose();
  assert.equal(pane.mark(), null);
});

// node has no `WheelEvent`, and the pane builds one per notch, so the test builds the smallest thing that is one: an
// `Event` carrying the two deltas the emulator reads plus the prototype's `preventDefault`/`stopPropagation`. A browser
// answers with the real constructor, which is what `terminal.ts` calls.
class StubWheelEvent extends Event {
  static readonly DOM_DELTA_PIXEL = 0;
  static readonly DOM_DELTA_LINE = 1;
  static readonly DOM_DELTA_PAGE = 2;
  readonly deltaY: number;
  readonly deltaMode: number;
  constructor(type: string, init: WheelEventInit = {}) {
    super(type, init);
    this.deltaY = init.deltaY ?? 0;
    this.deltaMode = init.deltaMode ?? 0;
  }
}
globalThis.WheelEvent ??= StubWheelEvent as unknown as typeof WheelEvent;

// A box whose one answer is the emulator's scroll host, and the events dispatched at it: what a notch has to reach.
function wheelBox(): { box: HTMLElement; sent: WheelEvent[] } {
  const sent: WheelEvent[] = [];
  const scrollHost = {
    dispatchEvent: (event: Event): boolean => {
      sent.push(event as WheelEvent);
      return true;
    },
  } as unknown as HTMLElement;
  const box = {
    querySelector: (selector: string): HTMLElement | null =>
      selector === ".xterm-scrollable-element" ? scrollHost : null,
  } as unknown as HTMLElement;
  return { box, sent };
}

// A notch is not a scroll this module performs: it is the emulator's own input, so what a test can measure is the events
// that input is (ADR-0159).
test("a wheel notch goes in as the emulator's own wheel event, one event per notch and signed", () => {
  const light = sheet();
  const { seam } = parts(640, light);
  const { box, sent } = wheelBox();
  const pane = open(box, seam);
  pane.wheel(-2);
  pane.wheel(1);
  assert.deepEqual(
    sent.map((event) => event.deltaY),
    [-1, -1, 1],
    "negative is towards what came before, and one event is one notch",
  );
  assert.deepEqual(
    sent.map((event) => event.deltaMode),
    [1, 1, 1],
    "a notch is a line, not a pixel the emulator's trackpad guess would eat",
  );
  assert.equal(sent[0].type, "wheel");
  assert.equal(sent[0].bubbles, true, "the pane's root hears what the scroll host hears");
  assert.equal(sent[0].cancelable, true, "a scroll the emulator performs takes the event's default");
  assert.equal(pane.wheel(0), undefined, "no notches is no events");
  assert.equal(sent.length, 3);
});

test("a box with no scroll host in it is not an error, it is nothing to scroll", () => {
  const light = sheet();
  const { seam } = parts(640, light);
  const empty = { querySelector: (): null => null } as unknown as HTMLElement;
  const pane = open(empty, seam);
  assert.doesNotThrow(() => pane.wheel(-3));
});
