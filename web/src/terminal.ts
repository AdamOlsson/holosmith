// The session screen's terminal: one emulator, behind one interface, in the only file that imports it (ADR-0142).
//
// **Why a module rather than the library in `main.ts`.** xterm.js is the app's first runtime dependency, and the
// choice is meant to stay reversible in a file rather than turn into a rewrite: the alternatives speak this same API
// (the replay test drives `@xterm/headless`, which is this emulator under node), so the page knows a pane through
// nine functions and none of them is named after the library. `open(element)` is the entry, and the object it
// answers is `write`, `onData`, `onResize`, `fit`, `focus`, `blur`, `input`, `applicationCursorKeys`, `dispose` — the
// whole surface a screen needs and no more. Three of those arrived with the screen's chrome (ADR-0143): a back link
// has to take the keyboard away, a key button has to arrive as a keystroke, and an arrow key has to be spelled the
// way the program currently inside the terminal asked for.
//
// **What this module does not own is the connection.** A pane's bytes arrive on the terminal channel and a close code
// says why they stopped (ADR-0138, ADR-0140); `main.ts` owns that socket, hands this module the bytes of a recording
// and takes back the bytes an operator typed. So there is no socket, no `location` and no retry here, which is also
// what lets a test drive the whole interface from node.
//
// **The theme is the app's, and the mapping is this file's.** The eighteen colours are `style.css`'s custom
// properties in both schemes, because a terminal in one product's colours beside a session list in another's is two
// products. Which app colour is `black` and which is `brightBlack` is a rule rather than a colour, and it lives here
// as a pure function of the record read out of the sheet. The scheme itself is the page's and it can change under a
// running pane, so the preference is watched and the palette re-read when it fires: the app around the pane re-themes
// live, and a terminal left in the scheme the page loaded in is the one surface in the other product.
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
 * The nine functions are the interface the library is kept behind: a pane is not an emulator, so nothing here names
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
  focus(): void;
  /**
   * Give the keyboard back. A page that navigates with the emulator's hidden textarea still focused leaves the screen
   * where the keyboard put it — iOS keeps the visual viewport shrunk — so the link that leaves this screen asks for
   * this first, and the navigation follows.
   */
  blur(): void;
  /**
   * Put bytes into the terminal as if they had been typed: what a key button sends.
   *
   * The second argument is what says whose bytes these are. The data reaches `onData` either way — that is what makes
   * a key a keystroke rather than a second way into the session — but the library treats it as *user* input only when
   * it is told to: `wasUserInput` defaults to true and `false` says the bytes are a feed rather than an operator's
   * keystroke, which skips the library's own user-input behaviour. A key button passes `true`, because the bytes are
   * exactly a keystroke, and then the row puts the same byte into the same stream as the keyboard does.
   */
  input(data: string, wasUserInput?: boolean): void;
  /**
   * Whether the program inside the terminal has asked for application cursor keys (`DECCKM`), which changes what an
   * arrow key is: `ESC O A` while it is set and `ESC [ A` while it is not. Read at the moment of the press and never
   * cached, because the program that asked is the program that may exit — and a cached answer sends the wrong
   * spelling, which a program reads as the two characters `OA` rather than a cursor move.
   */
  applicationCursorKeys(): boolean;
  dispose(): void;
};

/** What a pane reads the page's own custom properties through: `getComputedStyle(document.documentElement)`. */
export type Styles = { getPropertyValue(name: string): string };

/**
 * The page's light-or-dark preference.
 *
 * A media query rather than a value read once: `style.css`'s `prefers-color-scheme` block is what re-themes the app
 * around the pane, and it fires while a pane is open.
 */
export type Scheme = {
  /** Call `listener` when the preference changes; answer with the way to stop. */
  watch(listener: () => void): () => void;
};

/** The visible page, which a phone's keyboard shrinks and the layout viewport does not. */
export type VisiblePage = {
  /** Its height in CSS pixels, or `null` for a browser that cannot say. */
  height(): number | null;
  /** Give the page the height its own rule (`style.css`) should use. */
  apply(height: number): void;
  /** Call `listener` when that height, or the pane's box, can have changed; answer with the way to stop. */
  watch(element: HTMLElement, listener: () => void): () => void;
};

// The cell's size in pixels, and the one number that decides how much of the pty a phone can see: the emulator divides
// its box by a cell, so a smaller cell is more columns and more rows of the agent's screen rather than a smaller picture
// of the same one. The library's own default is 15 px, and 70% of it is 10.5 — 11 at the nearest integer.
const CELL_FONT_PX = 11;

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
  blur(): void;
  input(data: string, wasUserInput?: boolean): void;
  // The modes a program sets on the terminal, of which one changes what a key means: `applicationCursorKeysMode` is
  // `DECCKM`, and it is the only one this module reads. Narrow on purpose — the library exposes ten, and a member here
  // that nobody calls is a member every stub would have to invent.
  modes: { applicationCursorKeysMode: boolean };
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
      height: () => window.visualViewport?.height ?? null,
      apply: (height) =>
        document.documentElement.style.setProperty("--screen-visible-height", `${height}px`),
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

  // The scheme is the page's and it can change under a running pane, so the palette is re-read when it does: the app
  // around the pane is already re-themed by the sheet's own media query, and the emulator is the one surface the sheet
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
    const height = seam.page.height();
    if (height !== null) {
      seam.page.apply(height);
    }
    fitter.fit();
    // The addon resizes the emulator only when the grid it proposes differs from the one the emulator already has, so a
    // box that fits exactly the emulator's starting 80×24 would report nothing at all — and a pane that reports no grid
    // contributes nothing to the session's smallest-wins answer (ADR-0139). So the grid is read back from the emulator
    // here, and the event above stays for the changes.
    setGrid({ cols: emulator.cols, rows: emulator.rows });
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
    focus: () => emulator.focus(),
    blur: () => emulator.blur(),
    input: (data, wasUserInput) => emulator.input(data, wasUserInput),
    applicationCursorKeys: () => emulator.modes.applicationCursorKeysMode,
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
// keeps the light and the dark scheme one mapping rather than two.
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
// eighteen in both schemes, so a rename here is a failing test rather than a screen in the library's default blue.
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
