// The session screen's terminal: one emulator, behind one interface, in the only file that imports it (ADR-0142).
//
// **Why a module rather than the library in `main.ts`.** xterm.js is the app's first runtime dependency, and the
// choice is meant to stay reversible in a file rather than turn into a rewrite: the alternatives speak this same API
// (the replay test drives `@xterm/headless`, which is this emulator under node), so the page knows a pane through
// seven functions and none of them is named after the library. `open(element)` is the entry, and the object it
// answers is `write`, `onData`, `onResize`, `fit`, `focus`, `wheel`, `dispose` — the whole surface a screen needs and no
// more. `wheel` arrived with ADR-0159: the library has no touch path, so a finger's drag is fed in as the notches a wheel
// would have produced, and the DOM that has to receive them is the library's own.
//
// **What this module does not own is the connection.** A pane's bytes arrive on the terminal channel and a close code
// says why they stopped (ADR-0138, ADR-0140); `main.ts` owns that socket, hands this module the bytes of a recording
// and takes back the bytes an operator typed. So there is no socket, no `location` and no retry here, which is also
// what lets a test drive the whole interface from node.
//
// **The theme is the app's, and the mapping is this file's.** The eighteen colours are `style.css`'s custom
// properties, because a terminal in one product's colours beside a session list in another's is two products. Which app
// colour is `black` and which is `brightBlack` is a rule rather than a colour, and it lives here as a pure function of
// the record read out of the sheet. The app is one scheme — a dark screen and no twin of it (ADR-0160) — so the
// eighteen are one block, and the page's preference is still watched: the palette is a record read out of the sheet and
// the emulator is the one surface the sheet cannot reach, so a sheet that ever gains a second block re-themes it here.
//
// **The renderer is the DOM one.** xterm 6 renders into DOM nodes and has no renderer option; the WebGL addon is the
// opt-out, and it is deliberately not loaded. Real text is what keeps native selection, find-in-page and a screen
// reader working, and a canvas renderer loses all three (ADR-0135's table, ADR-0142 D4). An addon that trades those
// away has to arrive with that sentence beside it.
//
// **The box's height is the page's.** A terminal's size is pixels until something divides it into cells, and a canvas
// sized in pixels will not shrink itself, so the pane's box is a flex child with a definite height in `style.css` and
// this keeps that height the *visible* page's: a phone's on-screen keyboard takes half the visual viewport and none of
// the layout one, so the number can only come from the browser (ADR-0142 D5).

import * as addonFit from "@xterm/addon-fit";
import * as addonWebLinks from "@xterm/addon-web-links";
import * as xterm from "@xterm/xterm";

/** A terminal's size in cells: what the pty is set to and what pi lays its screen out in. */
export type Grid = { cols: number; rows: number };

/** The app's screen palette: the sixteen ANSI slots and the ink and paper they are drawn on, as `style.css` names it. */
export type Palette = {
  ink: string;
  paper: string;
  black: string;
  red: string;
  green: string;
  yellow: string;
  blue: string;
  magenta: string;
  cyan: string;
  white: string;
  brightBlack: string;
  brightRed: string;
  brightGreen: string;
  brightYellow: string;
  brightBlue: string;
  brightMagenta: string;
  brightCyan: string;
  brightWhite: string;
};

/** The emulator's theme, as the library's `ITheme` spells the same eighteen colours plus the cursor's two. */
type ScreenTheme = {
  foreground: string;
  background: string;
  cursor: string;
  cursorAccent: string;
  black: string;
  red: string;
  green: string;
  yellow: string;
  blue: string;
  magenta: string;
  cyan: string;
  white: string;
  brightBlack: string;
  brightRed: string;
  brightGreen: string;
  brightYellow: string;
  brightBlue: string;
  brightMagenta: string;
  brightCyan: string;
  brightWhite: string;
};

/**
 * One screen's terminal, and the whole of what a caller may ask of it.
 *
 * The seven functions are the interface the library is kept behind: a pane is not an emulator, so nothing here names
 * a library type and a replacement is a change to this file.
 */
export type Pane = {
  /** Draw terminal bytes. They are bytes and not text: a screen's output is not required to be valid UTF-8. */
  write(bytes: Uint8Array): void;
  /** Bytes an operator typed, encoded once, as the terminal channel's own binary message. */
  onData(listener: (bytes: Uint8Array) => void): void;
  /**
   * The grid the pane is drawing in: the grid it has as soon as this is asked, then every change. A phone whose
   * keyboard opens and a rotation are both a new grid, and the terminal channel reports it as its one text frame.
   */
  onResize(listener: (grid: Grid) => void): void;
  /** Recompute the grid from the box. The pane does this itself on a resize; this is for a box that moved quietly. */
  fit(): void;
  /**
   * Scroll by `ticks` wheel notches: negative towards what came before, positive towards the newest line.
   *
   * A notch is the emulator's own input rather than a scroll performed here, because one notch already means two things:
   * a scroll when the buffer has a scrollback, and an Up/Down sequence for a program on the alternate buffer. A second
   * spelling of that rule here is a second rule to keep in agreement (ADR-0159).
   */
  wheel(ticks: number): void;
  focus(): void;
  dispose(): void;
};

/** What a pane reads the page's own custom properties through: `getComputedStyle(document.documentElement)`. */
export type Styles = { getPropertyValue(name: string): string };

/**
 * The page's light-or-dark preference.
 *
 * A media query rather than a value read once: it fires while a pane is open, and the pane answers it by reading the
 * sheet again. The app has one scheme today (ADR-0160), so the re-read answers the same eighteen colours; the seam is
 * the pane's way of not assuming that, and `web/test/terminal.test.ts` is what pins it.
 */
export type Scheme = {
  /** Call `listener` when the preference changes; answer with the way to stop. */
  watch(listener: () => void): () => void;
};

/**
 * Where the visible page is: its height, and how far the browser has panned it into the layout viewport.
 *
 * It is a rectangle rather than a height because a phone's keyboard does both — it shrinks the visible page and it
 * pushes it down into the layout to keep the focused field on screen. A shell that followed only the height would be
 * drawn above the page an operator is looking at (ADR-0142 D5).
 */
export type Visible = { height: number; top: number };

/** The visible page, which a phone's keyboard shrinks and the layout viewport does not. */
export type VisiblePage = {
  /** Its rectangle in CSS pixels, or `null` for a browser that cannot say. */
  measure(): Visible | null;
  /** Give the page the rectangle its own rule (`style.css`) should use. */
  apply(page: Visible): void;
  /** Call `listener` when that rectangle, or the pane's box, can have changed; answer with the way to stop. */
  watch(element: HTMLElement, listener: () => void): () => void;
};

// The cell's size in pixels, and the one number that decides how much of the pty a phone can see: the emulator divides
// its box by a cell, so a smaller cell is more columns and more rows of the agent's screen rather than a smaller picture
// of the same one. The library's own default is 15 px, and 70% of it is 10.5 — 11 at the nearest integer.
const CELL_FONT_PX = 11;

// Where a `wheel` event has to land, innermost first. The scroll host is the element the library registers its own wheel
// listener on — the one that scrolls a buffer with a scrollback — and it sits inside the pane's root, whose listener is
// the alternate-buffer one (see `wheel`). The root is the fallback for a build that renames the host: less of the wheel
// would answer, but the alternate buffer, which is the case a phone has, still would (ADR-0159).
const SCROLL_HOST = ".xterm-scrollable-element";
const PANE_ROOT = ".xterm";

// One notch, as the emulator reads it: a line-mode delta of one. A pixel delta goes through the library's trackpad guess,
// which needs tens of pixels before it answers a single line; a notch is one line by definition and needs no guess.
const NOTCH = 1;

/**
 * What a pane draws with.
 *
 * It is a value rather than four imports because `web/test/` has no DOM and no browser is ever in the gate: the test
 * supplies an emulator, its two addons, a stylesheet and a page, and measures the interface against those. The page
 * gets `page()`.
 */
export type Seam = {
  terminal: new (options: {
    theme: ScreenTheme;
    fontFamily: string;
    fontSize: number;
    cursorBlink: boolean;
  }) => Emulator;
  fit: new () => { fit(): void };
  webLinks: new () => object;
  styles: Styles;
  scheme: Scheme;
  page: VisiblePage;
};

// What the module needs of an emulator, and it is deliberately narrower than the library's own type: the seam is a
// contract a stub can meet, and a member nobody calls is a member a stub has to invent.
type Emulator = {
  open(element: HTMLElement): void;
  write(data: Uint8Array): void;
  focus(): void;
  dispose(): void;
  // The grid the emulator is drawing in *now*, which is read back after a fit: the fit addon resizes the emulator only
  // when the grid it proposes differs from this one, so a box that fits exactly the 80×24 an emulator starts in fires
  // no resize event at all (see `fit`).
  cols: number;
  rows: number;
  // The live options, which is where a scheme change lands: assigning `theme` is what repaints in the other palette.
  // `object` rather than the library's `ITheme`, because restating that type here would be a second spelling of the
  // theme this file already maps.
  options: { theme?: object };
  // `unknown` rather than the library's `ITerminalAddon`: what an addon is, is the addon's business, and a seam that
  // restated it would be a shape every stub has to meet for nothing it does.
  loadAddon(addon: unknown): void;
  onData(listener: (data: string) => void): { dispose(): void };
  onResize(listener: (size: Grid) => void): { dispose(): void };
};

/** The page's own seam: the library, its CSS custom properties, and the visible page. */
export function page(): Seam {
  return {
    terminal: classes(xterm).Terminal,
    fit: classes(addonFit).FitAddon,
    webLinks: classes(addonWebLinks).WebLinksAddon,
    styles: getComputedStyle(document.documentElement),
    scheme: {
      watch: (listener) => {
        const query = window.matchMedia("(prefers-color-scheme: dark)");
        query.addEventListener("change", listener);
        return () => query.removeEventListener("change", listener);
      },
    },
    page: {
      // `offsetTop` is the browser's own pan of the visible page into the layout, which on iOS the keyboard does as
      // well as the shrink; `offsetLeft` has no such reader, because no phone's keyboard moves the page sideways.
      measure: () => {
        const viewport = window.visualViewport;
        if (!viewport) {
          return null;
        }
        return { height: viewport.height, top: viewport.offsetTop };
      },
      apply: ({ height, top }) => {
        const style = document.documentElement.style;
        style.setProperty("--screen-visible-height", `${height}px`);
        style.setProperty("--screen-visible-top", `${top}px`);
      },
      watch: (element, listener) => {
        const viewport = window.visualViewport;
        window.addEventListener("resize", listener);
        viewport?.addEventListener("resize", listener);
        viewport?.addEventListener("scroll", listener);
        // The box also changes without the window: the Changes sheet above the pane folding open is the same
        // subtraction, and no `resize` event says so.
        const observer = new ResizeObserver(listener);
        observer.observe(element);
        return () => {
          window.removeEventListener("resize", listener);
          viewport?.removeEventListener("resize", listener);
          viewport?.removeEventListener("scroll", listener);
          observer.disconnect();
        };
      },
    },
  };
}

/**
 * The library's classes, whichever of its two builds answered.
 *
 * Each package is published twice — a `.mjs` with named exports, which is the build a bundler takes, and a UMD `.js`,
 * which is the build node's ESM loader takes as one `default` — so the same import is a namespace in the browser and
 * a one-key object under `npm test`. This is the one place that knows it, and it is why the module can be imported by
 * a test at all; a named import would read as `undefined` in node and a default import as `undefined` in the browser.
 */
function classes<T extends object>(loaded: T): T {
  // SAFETY: both builds are compiled from one source, so the UMD build's `module.exports` is the namespace the `.mjs`
  // exports by name; the cast is this function's whole subject and its type is the library's own `.d.ts` read above.
  return "default" in loaded ? (loaded as unknown as { default: T }).default : loaded;
}

/**
 * Open a pane in `element` and answer the interface it is known by.
 *
 * A caller that passes no seam gets the page's — the library, its sheet, the page's own light-or-dark preference and
 * the browser's visible page. A test passes one built out of stubs, which is the only way to drive this where there is
 * no DOM. The grid the pane starts in is computed here, so a listener registered a moment later is told it (see
 * `onResize`).
 */
export function open(element: HTMLElement, seam: Seam = page()): Pane {
  const emulator = new seam.terminal({
    theme: theme(palette(seam.styles)),
    fontFamily: mono(seam.styles),
    fontSize: CELL_FONT_PX,
    cursorBlink: true,
  });
  const fitter = new seam.fit();
  emulator.loadAddon(fitter);
  emulator.loadAddon(new seam.webLinks());

  const encoder = new TextEncoder();
  const dataListeners: ((bytes: Uint8Array) => void)[] = [];
  const resizeListeners: ((grid: Grid) => void)[] = [];
  let grid: Grid | null = null;

  // The grid is set in one place, because there are two ways to learn it — the emulator's own resize event and the
  // read-back after a fit — and a listener is told a grid that changed rather than the same one twice.
  function setGrid(next: Grid): void {
    if (grid !== null && grid.cols === next.cols && grid.rows === next.rows) {
      return;
    }
    grid = next;
    for (const listener of resizeListeners) {
      listener(next);
    }
  }

  // The preference is the page's and it can change under a running pane, so the palette is re-read when it does: the
  // app around the pane is already re-themed by the sheet's own rules, and the emulator is the one surface the sheet
  // cannot reach.
  const unwatchScheme = seam.scheme.watch(() => {
    emulator.options.theme = theme(palette(seam.styles));
  });

  const subscriptions = [
    // The library hands a keystroke back as a string and the terminal channel carries bytes: one encode here, so the
    // page's own direction never has an encoding to guess at.
    emulator.onData((data) => {
      const bytes = encoder.encode(data);
      for (const listener of dataListeners) {
        listener(bytes);
      }
    }),
    emulator.onResize((size) => setGrid({ cols: size.cols, rows: size.rows })),
  ];

  emulator.open(element);

  function fit(): void {
    const page = seam.page.measure();
    if (page !== null) {
      seam.page.apply(page);
    }
    fitter.fit();
    // The addon resizes the emulator only when the grid it proposes differs from the one the emulator already has, so a
    // box that fits exactly the emulator's starting 80×24 would report nothing at all — and a pane that reports no grid
    // contributes nothing to the session's smallest-wins answer (ADR-0139). So the grid is read back from the emulator
    // here, and the event above stays for the changes.
    setGrid({ cols: emulator.cols, rows: emulator.rows });
  }

  // A notch goes in where the emulator's own listeners are, one event per notch: the alternate-buffer listener sends
  // exactly one sequence per event and ignores the event's magnitude, so the count is the amount.
  function wheel(ticks: number): void {
    const host =
      element.querySelector<HTMLElement>(SCROLL_HOST) ?? element.querySelector<HTMLElement>(PANE_ROOT);
    if (host === null) {
      return;
    }
    const deltaY = ticks < 0 ? -NOTCH : NOTCH;
    for (let notch = 0; notch < Math.abs(ticks); notch += 1) {
      host.dispatchEvent(
        new WheelEvent("wheel", {
          deltaY,
          deltaMode: WheelEvent.DOM_DELTA_LINE,
          bubbles: true,
          cancelable: true,
        }),
      );
    }
  }

  const unwatch = seam.page.watch(element, fit);
  fit();

  return {
    write: (bytes) => emulator.write(bytes),
    onData: (listener) => {
      dataListeners.push(listener);
    },
    onResize: (listener) => {
      if (grid !== null) {
        listener(grid);
      }
      resizeListeners.push(listener);
    },
    fit,
    wheel,
    focus: () => emulator.focus(),
    dispose: () => {
      unwatch();
      unwatchScheme();
      for (const subscription of subscriptions) {
        subscription.dispose();
      }
      emulator.dispose();
      dataListeners.length = 0;
      resizeListeners.length = 0;
      grid = null;
    },
  };
}

// Which app colour is which slot. The colours are `style.css`'s and this is the only place that says so, which is what
// keeps one scheme one mapping rather than a palette per screen.
function theme(colours: Palette): ScreenTheme {
  return {
    foreground: colours.ink,
    background: colours.paper,
    // The cursor is the ink and the cell under it is the paper: neither is a nineteenth colour.
    cursor: colours.ink,
    cursorAccent: colours.paper,
    black: colours.black,
    red: colours.red,
    green: colours.green,
    yellow: colours.yellow,
    blue: colours.blue,
    magenta: colours.magenta,
    cyan: colours.cyan,
    white: colours.white,
    brightBlack: colours.brightBlack,
    brightRed: colours.brightRed,
    brightGreen: colours.brightGreen,
    brightYellow: colours.brightYellow,
    brightBlue: colours.brightBlue,
    brightMagenta: colours.brightMagenta,
    brightCyan: colours.brightCyan,
    brightWhite: colours.brightWhite,
  };
}

// The palette, read from the sheet's custom properties. A property the sheet does not carry reads as the empty
// string, which is the library's own "no colour" and not a colour of its own — the test asserts the sheet carries all
// eighteen, so a rename here is a failing test rather than a screen in the library's default blue.
function palette(styles: Styles): Palette {
  const colour = (property: string): string => styles.getPropertyValue(property).trim();
  return {
    ink: colour("--screen-ink"),
    paper: colour("--screen-paper"),
    black: colour("--ansi-black"),
    red: colour("--ansi-red"),
    green: colour("--ansi-green"),
    yellow: colour("--ansi-yellow"),
    blue: colour("--ansi-blue"),
    magenta: colour("--ansi-magenta"),
    cyan: colour("--ansi-cyan"),
    white: colour("--ansi-white"),
    brightBlack: colour("--ansi-bright-black"),
    brightRed: colour("--ansi-bright-red"),
    brightGreen: colour("--ansi-bright-green"),
    brightYellow: colour("--ansi-bright-yellow"),
    brightBlue: colour("--ansi-bright-blue"),
    brightMagenta: colour("--ansi-bright-magenta"),
    brightCyan: colour("--ansi-bright-cyan"),
    brightWhite: colour("--ansi-bright-white"),
  };
}

// The cell's font. It is the app's monospace stack from the sheet, because a cell's width is what the grid is divided
// by and a second stack here would be a second set of column counts for one screen.
function mono(styles: Styles): string {
  return styles.getPropertyValue("--mono").trim() || "ui-monospace, monospace";
}
