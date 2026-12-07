// The pane's interface, driven against a stub (ADR-0142). The module is one interface over an emulator, so what a test
// can measure without a browser is that interface and the colour rule behind it: the nine functions, the one encode
// between a keystroke and a byte, the grid a rotation moves, a grid read back when the fit changes nothing, the scheme a
// running page switches under the pane, the eighteen colours read out of the sheet in both schemes, and the three
// members the screen's chrome needs — a key button's bytes arriving as a keystroke, the keyboard being let go, and the
// cursor-key mode read off the emulator (ADR-0143). Nothing here proves that xterm prints a character where a cursor
// is — that is a browser fact, and the gate has no browser (ADR-0018's rule, one screen over).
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
import type { Grid, Pane, Seam } from "../src/terminal.ts";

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
 * `style.css`, split into its two schemes: the custom properties of `:root`, and the ones the
 * `prefers-color-scheme: dark` block overrides them with.
 *
 * Read as text rather than through a stylesheet engine, because there is no engine here and because the assertion is
 * about the sheet being one home for the colours: every name the pane reads is a name the sheet carries, twice.
 */
function sheet(): { light: Map<string, string>; dark: Map<string, string> } {
  const css = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
  const [before, after] = css.split("@media (prefers-color-scheme: dark)");
  return { light: declarations(before), dark: declarations(after ?? "") };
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
  const applied: number[] = [];
  let watchers: (() => void)[] = [];
  let schemeWatchers: (() => void)[] = [];
  let cells: Grid = { cols: 80, rows: 24 };
  // The scheme the page is in, which changes while a pane is open and which a styles read answers from.
  let scheme = colours;
  let visible = height;
  // How many times the fit actually resized the emulator, which is what makes "the addon fired nothing" assertable.
  let resizes = 0;

  class StubTerminal {
    options: Options;
    // The grid the emulator is drawing in: the fit addon resizes these, and the pane reads them back.
    cols = 80;
    rows = 24;
    written: Uint8Array[] = [];
    opened: unknown[] = [];
    addons: unknown[] = [];
    disposed = false;
    focused = 0;
    blurred = 0;
    // Every `input` call, with the flag it carried: the flag is a fact about the call rather than about the emulator's
    // state, so the stub records the pair.
    inputted: [string, boolean | undefined][] = [];
    // The modes a program sets on the terminal: one of them changes what an arrow key means.
    modes = { applicationCursorKeysMode: false };
    data: ((data: string) => void) | null = null;
    resize: ((size: Grid) => void) | null = null;
    constructor(options: Options) {
      this.options = options;
      made.push(this);
    }
    open(element: HTMLElement): void {
      this.opened.push(element);
    }
    write(data: Uint8Array): void {
      this.written.push(data);
    }
    focus(): void {
      this.focused += 1;
    }
    blur(): void {
      this.blurred += 1;
    }
    input(data: string, wasUserInput?: boolean): void {
      this.inputted.push([data, wasUserInput]);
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
      height: () => visible,
      apply: (value: number) => {
        applied.push(value);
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
    // The visible page's new height.
    shrinkTo: (next: number | null) => {
      visible = next;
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

test("the theme is the sheet's eighteen colours, in whichever scheme the page is in", () => {
  const { light, dark } = sheet();
  for (const scheme of [light, dark]) {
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

test("neither scheme leaves a colour to the library's default", () => {
  const { light, dark } = sheet();
  const themes = [light, dark].map((scheme) => {
    const { seam, made } = parts(640, scheme);
    open(BOX, seam);
    return made[0].options.theme;
  });
  for (const theme of themes) {
    const values = [...SLOTS.map((slot) => theme[slot]), theme.foreground, theme.background];
    for (const value of values) {
      // An empty string is a custom property the sheet does not carry, and the library's own default colour rather
      // than a colour of the app's.
      assert.notEqual(value, "", "a theme entry is empty: the sheet and the mapping disagree about a name");
    }
    // Eighteen colours, not one colour eighteen times: a mapping that read one property for every slot would pass the
    // assertions above.
    assert.equal(new Set(values).size, values.length, "two slots of one scheme are the same colour");
  }
  // And the two schemes are two schemes: every one of the eighteen differs, which is what a `prefers-color-scheme`
  // block is for.
  const [themed, dimmed] = themes;
  for (const slot of [...SLOTS, "foreground", "background"]) {
    assert.notEqual(themed[slot], dimmed[slot], `${slot} is the same colour in both schemes`);
  }
});

test("the cell's font is the sheet's monospace stack", () => {
  const { light } = sheet();
  const { seam, made } = parts(640, light);
  open(BOX, seam);
  assert.equal(made[0].options.fontFamily, light.get("--mono"));
  assert.notEqual(light.get("--mono"), "");
});

test("the cell is smaller than the library's default, so a phone reads more of the screen", () => {
  const { light } = sheet();
  const { seam, made } = parts(640, light);
  open(BOX, seam);
  // The library's own cell is 15 px, and the pane asks for 70% of it at the nearest integer. A whole number because a
  // cell is what the emulator divides its box by, and 10.5 px is not a cell.
  assert.equal(made[0].options.fontSize, 11);
  assert.equal(Number.isInteger(made[0].options.fontSize), true);
});

test("a byte written reaches the emulator unchanged, including one that is not text", () => {
  const { light } = sheet();
  const { seam, made } = parts(640, light);
  const pane = open(BOX, seam);
  // A terminal's output is not required to be valid UTF-8, and `0xff` alone is not: a pane that decoded on the way in
  // would replace it.
  const bytes = new Uint8Array([0xff, 0x1b, 0x5b, 0x33, 0x32, 0x6d]);
  pane.write(bytes);
  assert.deepEqual([...made[0].written[0]], [0xff, 0x1b, 0x5b, 0x33, 0x32, 0x6d]);
});

test("a keystroke comes back as bytes, encoded once", () => {
  const { light } = sheet();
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
  const { light } = sheet();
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
  const { light } = sheet();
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

test("a scheme change under a running pane re-themes the emulator", () => {
  const { light, dark } = sheet();
  const { seam, made, schemeTo } = parts(640, light);
  open(BOX, seam);
  assert.equal(made[0].options.theme.foreground, light.get("--screen-ink"));
  // The sheet's dark block is a media query, so the app around the pane re-themes the moment an operator switches; the
  // emulator's colours are a JavaScript object and have to be handed the new scheme's.
  schemeTo(dark);
  const theme = made[0].options.theme;
  assert.equal(theme.foreground, dark.get("--screen-ink"));
  assert.equal(theme.background, dark.get("--screen-paper"));
  for (const slot of SLOTS) {
    assert.equal(theme[slot], dark.get(property(slot)), `${slot} did not follow the scheme`);
  }
});

test("a fit asks the addon and hands the page its visible height", () => {
  const { light } = sheet();
  const { seam, applied, changed, shrinkTo } = parts(640, light);
  const pane = open(BOX, seam);
  // The number `style.css`'s height rule reads, written once on the way in: a pane that never reports one leaves the
  // page on its own `100%`, which is the layout viewport a phone's keyboard does not shrink.
  assert.deepEqual(applied, [640]);
  // The on-screen keyboard is a visual-viewport change and no window resize, so the page is what says so.
  shrinkTo(410);
  changed();
  assert.deepEqual(applied, [640, 410]);
  // A browser that cannot say leaves the page's own rule alone rather than reporting a zero height.
  shrinkTo(null);
  pane.fit();
  assert.deepEqual(applied, [640, 410]);
});

test("dispose lets go of the emulator, the page and every listener", () => {
  const { light } = sheet();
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
  schemeTo(sheet().dark);
  pane.fit();
  assert.deepEqual(grids, [{ cols: 80, rows: 24 }]);
});

test("a pane brings the emulator and its two addons, and focuses when it is asked to", () => {
  const { light } = sheet();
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

test("a key button's bytes go into the emulator as a keystroke, and the keyboard can be let go", () => {
  const { light } = sheet();
  const { seam, made } = parts(640, light);
  const pane = open(BOX, seam);
  // The row's key is `input` and not a write to the socket: the pane's own path puts the bytes on `onData`, so the
  // channel sees one kind of input. `true` is the flag that says these bytes are the operator's, and the stub records it
  // because a stub cannot prove what the library does with it — that is a browser fact.
  pane.input("\x1b[A", true);
  assert.deepEqual(made[0].inputted, [["\x1b[A", true]]);
  // The way back asks for this before it navigates: iOS leaves the visual viewport where the keyboard put it while the
  // emulator's hidden textarea keeps focus.
  pane.blur();
  assert.equal(made[0].blurred, 1);
});

test("whether a program asked for application cursor keys is read off the emulator", () => {
  const { light } = sheet();
  const { seam, made } = parts(640, light);
  const pane = open(BOX, seam);
  // The mode is the program's, and it moves while the pane runs: a row that cached it would send a TUI the escape
  // spelling of a keyboard that is not the one it asked for.
  assert.equal(pane.applicationCursorKeys(), false);
  made[0].modes.applicationCursorKeysMode = true;
  assert.equal(pane.applicationCursorKeys(), true);
});

// A `Pane` is what `open` answers, and this is the assertion that an unchecked file still says so: the annotation is
// erased by node's type stripping, and the nine functions are the ones `main.ts` calls.
test("open answers the interface, and nothing more", () => {
  const { light } = sheet();
  const { seam } = parts(640, light);
  const pane: Pane = open(BOX, seam);
  assert.deepEqual(Object.keys(pane).sort(), [
    "applicationCursorKeys",
    "blur",
    "dispose",
    "fit",
    "focus",
    "input",
    "onData",
    "onResize",
    "write",
  ]);
});
