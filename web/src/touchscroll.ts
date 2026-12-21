// A finger scrolls the pane the way a wheel does (ADR-0159).
//
// xterm 6 has no touch path at all: its viewport is a custom scrollbar fed by `wheel` events and no `touchstart` or
// pointer handler exists anywhere in the library, so a drag on a phone is a text selection at best and the agent's screen
// cannot be moved. Rather than implement scrolling a second time, this turns a drag into the notches a wheel would have
// produced and lets the pane decide what a notch means (`terminal.ts`'s `wheel`): a scroll of a buffer that has a
// scrollback, and, for a program on the alternate buffer, the Up/Down sequence xterm already sends for a wheel.
//
// The rule is here rather than inside the listener because a browser cannot be asked what a drag was, and `web/test/`
// drives it with no DOM (ADR-0018's rule, one screen over).

/** How far a finger travels before a drag is a scroll rather than a tap's wobble. */
export const SLOP_PX = 8;

/** The travel one notch is worth: about a row, which is one cell plus its leading at the phone's 11 px cell or a
 * precise-pointer desktop's 13 px cell (`--cell-font`, ADR-0210), while `NOTCH_PX` stays 16. */
export const NOTCH_PX = 16;

/** How many notches a drag has earned, and the travel that did not fill one. */
export type Notches = { ticks: number; rest: number };

/**
 * The notches a drag is worth, carried from the one before it.
 *
 * `drag` is how far the finger has moved since the last move, positive downwards, and `rest` is what the previous move
 * left over — a slow drag has to scroll eventually, so the remainder is this move's. The sign is the **wheel's** rather
 * than the finger's: a finger moving down is a wheel turning up, which is towards what came before.
 */
export function notches(drag: number, rest: number): Notches {
  const total = rest - drag;
  // `|| 0` because truncating a small negative answers `-0`, and a notch that is no notch has to read as zero.
  const ticks = Math.trunc(total / NOTCH_PX) || 0;
  return { ticks, rest: total - ticks * NOTCH_PX };
}

// A finger's position, in the viewport's pixels.
type Point = { x: number; y: number };

/**
 * Wire a drag on `target` to `wheel`, which is handed the notches one move earned.
 *
 * **The pane's gesture unless it is the back swipe's.** A drag that is not mostly vertical is left alone — ADR-0153 gives
 * a mostly horizontal drag from the left edge to the screen's way back — and nothing is prevented until a move has passed
 * `SLOP_PX` and been classified as vertical, so a tap still reaches the pane and the back swipe still navigates.
 *
 * It answers the call that takes the listeners back: a screen is drawn in place rather than loaded, so a listener the
 * pane's box keeps is the app's to undo (`main.ts`'s `leaveScreen`, ADR-0181).
 */
export function onTouchScroll(target: EventTarget, wheel: (ticks: number) => void): () => void {
  let start: Point | null = null;
  // Where the finger was at the last notch, and the travel still owed a notch. Both are the gesture's, not the page's:
  // a new touch starts the sum again.
  let last = 0;
  let rest = 0;
  let dragging = false;

  const begin = (event: Event): void => {
    const touch = (event as TouchEvent).touches[0];
    start = touch === undefined ? null : { x: touch.clientX, y: touch.clientY };
    last = start?.y ?? 0;
    rest = 0;
    dragging = false;
  };

  const move = (event: Event): void => {
    const touch = (event as TouchEvent).touches[0];
    if (start === null || touch === undefined) {
      return;
    }
    const dy = touch.clientY - start.y;
    if (Math.abs(dy) <= SLOP_PX || Math.abs(dy) <= Math.abs(touch.clientX - start.x)) {
      // Not a scroll: a nudge is a tap's wobble, and a mostly horizontal drag is the way back's.
      return;
    }
    // From this move on the drag is the pane's, and the default goes with it — on the move that was classified, not on
    // the one after: a mobile browser decides whether a drag is its own when the drag first qualifies, and a scroll that
    // let that move through is a scroll the browser ate.
    event.preventDefault();
    if (!dragging) {
      dragging = true;
      // The slop is not travel: the gesture is measured from here, so its first move scrolls nothing.
      last = touch.clientY;
      return;
    }
    const step = notches(touch.clientY - last, rest);
    last = touch.clientY;
    rest = step.rest;
    if (step.ticks !== 0) {
      wheel(step.ticks);
    }
  };

  const end = (): void => {
    start = null;
    dragging = false;
  };

  target.addEventListener("touchstart", begin, { passive: true });
  // `passive: false` because a scroll is exactly the default this handler takes: a listener that cannot prevent has no
  // way to stop the browser reading the drag as a gesture of its own.
  target.addEventListener("touchmove", move, { passive: false });
  target.addEventListener("touchend", end, { passive: true });
  target.addEventListener("touchcancel", end, { passive: true });
  // None of the four was registered with options a remove has to match: the listener is the identity.
  return () => {
    target.removeEventListener("touchstart", begin);
    target.removeEventListener("touchmove", move);
    target.removeEventListener("touchend", end);
    target.removeEventListener("touchcancel", end);
  };
}
