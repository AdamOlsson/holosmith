// The session screen's only way back: a drag that starts at the left edge and travels right (ADR-0153).
//
// The screen draws no header and no back link — it is the terminal — so this gesture is the whole of the navigation
// off it, and its rule lives here rather than in `main.ts` because a browser cannot be asked whether a drag was a back
// swipe: `web/test/` drives the rule and the wiring without a DOM (ADR-0018's rule, one screen over).

/** How far in from the left edge a drag may start and still be a back swipe. */
export const EDGE_PX = 24;

/** How far right the finger must travel before the drag is a swipe rather than a nudge. */
export const TRAVEL_PX = 64;

/** A finger's position, in the viewport's pixels. */
export type Point = { x: number; y: number };

// Three conditions, and each is a judgement rather than a measurement:
//
// - **It has to start at the edge.** The pane scrolls and selects under the same finger, so a drag that began in the
//   middle of the terminal is that gesture and not this one.
// - **It has to travel.** A tap's wobble at the edge would otherwise leave the screen, and a cell is 11 pixels — 64 is
//   a swipe, not a twitch.
// - **It has to be mostly horizontal.** `dy * 2 <= dx` is a drag heading right within about 27 degrees of level; a
//   diagonal drag is a scroll with a thumb that drifted, and it stays on the screen.
export function backSwipe(start: Point, now: Point): boolean {
  const dx = now.x - start.x;
  const dy = Math.abs(now.y - start.y);
  return start.x <= EDGE_PX && dx >= TRAVEL_PX && dy * 2 <= dx;
}

// One listener on the **document**, in the **capture** phase so the pane's own touch handling cannot swallow the
// gesture before the screen sees it. The document rather than the screen's element: `#app` is a centred column with
// the page's padding around it, so a drag that starts at the viewport's left edge may start outside the screen's own
// box — and the edge is the whole gesture. Nothing is prevented until the rule fires, so a scroll is a scroll, and
// the navigation happens mid-drag rather than on the finger's way up — a swipe that has already travelled far enough is
// not one the operator wants to finish. `start` is cleared on the first firing, so one gesture is one navigation
// however many more moves arrive before the page goes.
//
// It answers the call that takes the listeners back: a screen is drawn in place rather than loaded, so a listener the
// document keeps is one the app has to own and undo (`main.ts`'s `leaveScreen`, ADR-0181).
export function onBackSwipe(target: EventTarget, back: () => void): () => void {
  let start: Point | null = null;

  const begin = (event: Event): void => {
    const touch = (event as TouchEvent).touches[0];
    start = touch === undefined ? null : { x: touch.clientX, y: touch.clientY };
  };

  const move = (event: Event): void => {
    const touch = (event as TouchEvent).touches[0];
    if (start === null || touch === undefined) {
      return;
    }
    if (!backSwipe(start, { x: touch.clientX, y: touch.clientY })) {
      return;
    }
    start = null;
    event.preventDefault();
    back();
  };

  const end = (): void => {
    start = null;
  };

  target.addEventListener("touchstart", begin, { capture: true, passive: true });
  target.addEventListener("touchmove", move, { capture: true, passive: false });
  target.addEventListener("touchend", end, { capture: true, passive: true });
  target.addEventListener("touchcancel", end, { capture: true, passive: true });
  // Only the capture flag is part of a listener's identity, so the remove is the adds with their last option dropped.
  return () => {
    target.removeEventListener("touchstart", begin, { capture: true });
    target.removeEventListener("touchmove", move, { capture: true });
    target.removeEventListener("touchend", end, { capture: true });
    target.removeEventListener("touchcancel", end, { capture: true });
  };
}
