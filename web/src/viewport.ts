// The visible page: the rectangle an operator is actually looking at, which a phone's keyboard shrinks and pans
// (ADR-0142 D5).
//
// **Why this is a module of its own.** The pane was the only thing that measured, because the pane's box is a grid
// divided by a cell and a keyboard that took half the screen left the grid drawing rows nobody could see. But the pane
// is one screen of three, and the keyboard is opened by a *sheet* — on the sessions screen, where nothing had a reason
// to measure and the shell and the sheets were laid out against the layout viewport a keyboard leaves alone. So the
// numbers have one writer, `follow` installs it once for every screen rather than for a pane, and `terminal.ts`'s seam
// takes the same reader for the fit it has to do anyway.
//
// **Why the sheets could not read the shell's box instead.** A top-layer `<dialog>` is positioned against the layout
// viewport and cannot inherit `#app`'s `top`, so the rectangle has to be written where a sheet can read it: two custom
// properties on the document element, which `style.css` spends on the shell and on the sheets' own rule.
//
// **Nothing here is read at import time**, and the reader is a value a caller hands in rather than four imports of
// `window`: `web/test/` has no DOM, so the tests build a stub reader and drive this file's three functions against it.

/**
 * Where the visible page is: its height, and how far the browser has panned it into the layout viewport.
 *
 * It is a rectangle rather than a height because a phone's keyboard does both — it shrinks the visible page and it
 * pushes it down into the layout to keep the focused field on screen. A shell that followed only the height would be
 * drawn above the page an operator is looking at (ADR-0142 D5).
 */
export type Visible = { height: number; top: number };

/**
 * How much shorter than the layout viewport the visible page must be before the difference counts as a keyboard,
 * rather than a browser's own toolbar or a URL bar. Phone keyboards are several hundred pixels tall; the threshold
 * only has to be larger than the chrome a browser adds and removes around the page.
 */
export const KEYBOARD_MIN_HEIGHT = 120;

/** Whether the visible page is shorter than the layout viewport by a keyboard's height. */
export function keyboardOpen(visibleHeight: number, layoutHeight: number): boolean {
  return layoutHeight - visibleHeight > KEYBOARD_MIN_HEIGHT;
}

/** The visible page, which a phone's keyboard shrinks and the layout viewport does not. */
export type VisiblePage = {
  /** Its rectangle in CSS pixels, or `null` for a browser that cannot say. */
  measure(): Visible | null;
  /** Give the page the rectangle its own rule (`style.css`) should use. */
  apply(page: Visible): void;
  /** Call `listener` when that rectangle, or the element's box, can have changed; answer with the way to stop. */
  watch(element: HTMLElement, listener: () => void): () => void;
};

/** The page's own reader: `visualViewport` is the only thing that knows what a keyboard did. */
export function visiblePage(): VisiblePage {
  return {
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
      const root = document.documentElement;
      root.style.setProperty("--screen-visible-height", `${height}px`);
      root.style.setProperty("--screen-visible-top", `${top}px`);
      // iOS can keep a nonzero bottom safe-area inset while its keyboard is open. The class lets the dock use a small
      // margin above the keyboard instead of the home-indicator inset, and returns the inset when the keyboard closes.
      root.classList.toggle("keyboard-open", keyboardOpen(height, window.innerHeight));
    },
    watch: (element, listener) => {
      const viewport = window.visualViewport;
      window.addEventListener("resize", listener);
      viewport?.addEventListener("resize", listener);
      viewport?.addEventListener("scroll", listener);
      // The box changes without the window too: the Changes sheet above the pane folding open is the same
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
  };
}

/**
 * Follow the visible page for the whole app: write its rectangle now, and again whenever it or `element` moves.
 *
 * Every screen calls this, because the keyboard is opened by a sheet on a screen with no pane in it and a shell sized
 * from the layout viewport is a shell the keyboard did not move. The element is the document's root, which is the box
 * whose resize is the layout viewport's.
 */
export function follow(element: HTMLElement, seam: VisiblePage = visiblePage()): void {
  const write = (): void => {
    const page = seam.measure();
    if (page !== null) {
      seam.apply(page);
    }
  };
  seam.watch(element, write);
  write();
}

/** What `settle` asks: the page's own scroll, which is `window`'s in a browser. */
export type Surface = { scrollTo(x: number, y: number): void };

/**
 * Put the page back at the corner of its layout viewport.
 *
 * A phone's keyboard does not always give back the pan it made. iOS scrolls the page to keep a focused field above the
 * keyboard, the keyboard goes, and the page stays where it was scrolled to — which is a shell drawn off the top of the
 * screen with the browser's own answer to a scroll still on it. `scrollTo(0, 0)` is the write that asks for it back, and
 * `settle` runs after a field has blurred rather than while one is focused, so the corner it asks for is the one nobody
 * is typing in.
 */
export function settle(surface: Surface = window): void {
  surface.scrollTo(0, 0);
}
