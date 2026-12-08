// A finger scrolls the pane the way a wheel does, driven with no DOM (ADR-0159).
//
// xterm has no touch path, so the drag is `web/src/touchscroll.ts`'s, and this file is where the rule is measured: which
// drags are the pane's and which are the back swipe's, which direction the notches go, and that a slow drag still scrolls
// because the travel it did not spend is carried. The wiring runs against a stub element that only stores the listeners
// it is given, which is all `onTouchScroll` asks of one (`web/test/` has no DOM; ADR-0018's rule, one screen over).

import assert from "node:assert/strict";
import { test } from "node:test";

import { NOTCH_PX, SLOP_PX, notches, onTouchScroll } from "../src/touchscroll.ts";

test("a finger moving down is a wheel turning up, which is towards what came before", () => {
  assert.deepEqual(notches(NOTCH_PX, 0), { ticks: -1, rest: 0 });
  assert.deepEqual(notches(-NOTCH_PX, 0), { ticks: 1, rest: 0 });
});

test("travel that does not fill a notch is carried, so a slow drag still scrolls", () => {
  // Four moves of a quarter of a notch are one notch, and the first three are nothing.
  let rest = 0;
  const earned: number[] = [];
  for (let move = 0; move < 4; move += 1) {
    const step = notches(NOTCH_PX / 4, rest);
    rest = step.rest;
    if (step.ticks !== 0) {
      earned.push(step.ticks);
    }
  }
  assert.deepEqual(earned, [-1], "four quarters are one notch, and not four");
  assert.equal(rest, 0);
});

test("a drag and its reverse spend the travel rather than each earning a notch", () => {
  // Half a notch down and half a notch back up is no notch at all: the travel was spent on the way, not banked.
  const down = notches(NOTCH_PX / 2, 0);
  assert.equal(down.ticks, 0);
  assert.deepEqual(notches(-NOTCH_PX / 2, down.rest), { ticks: 0, rest: 0 });
});

// A stub target: the listeners `onTouchScroll` registers, and nothing else.
type Handlers = Record<string, (event: Event) => void>;

function target(): { target: EventTarget; handlers: Handlers } {
  const handlers: Handlers = {};
  const stub = {
    addEventListener: (name: string, listener: (event: Event) => void): void => {
      handlers[name] = listener;
    },
  };
  return { target: stub as unknown as EventTarget, handlers };
}

/**
 * One gesture: a touchstart at the first point and a touchmove for each point after it, answered with how many moves took
 * their default with them — the wiring's own fact, and the one a scroll has to have and a tap must not.
 */
function drag(handlers: Handlers, points: [number, number][]): number {
  let prevented = 0;
  const touch = (x: number, y: number): Event =>
    ({
      touches: [{ clientX: x, clientY: y }],
      preventDefault: () => (prevented += 1),
    }) as unknown as Event;
  handlers.touchstart(touch(...points[0]));
  for (const point of points.slice(1)) {
    handlers.touchmove(touch(...point));
  }
  handlers.touchend({} as Event);
  return prevented;
}

// A pane whose notches are recorded: the wiring's whole output.
function scrolls(): { element: EventTarget; handlers: Handlers; earned: number[] } {
  const { target: element, handlers } = target();
  const earned: number[] = [];
  onTouchScroll(element, (ticks) => earned.push(ticks));
  return { element, handlers, earned };
}

test("a vertical drag scrolls, and nothing is prevented until it has passed the slop", () => {
  const { handlers, earned } = scrolls();
  const prevented = drag(handlers, [
    [100, 400],
    [100, 400 - SLOP_PX - 1],
    [100, 400 - SLOP_PX - 1 - NOTCH_PX],
  ]);
  assert.deepEqual(earned, [1], "one notch towards the newest line, for a finger moving up");
  assert.equal(
    prevented,
    2,
    "the move that classified the drag and the one that scrolled: the slop's move and the nudge's take nothing",
  );
});

test("a mostly horizontal drag is the back swipe's gesture, not a scroll", () => {
  const { handlers, earned } = scrolls();
  // A drag from the left edge that travels right: ADR-0153's way back, which this must not spend — even though it has
  // passed the slop by its own vertical distance.
  const prevented = drag(handlers, [
    [0, 400],
    [20, 415],
    [80, 440],
  ]);
  assert.deepEqual(earned, []);
  assert.equal(prevented, 0);
});

test("a vertical drag from the left edge is a scroll, because the back swipe is mostly horizontal", () => {
  const { handlers, earned } = scrolls();
  drag(handlers, [
    [0, 400],
    [1, 400 - SLOP_PX - 1],
    [2, 400 - SLOP_PX - 1 - NOTCH_PX],
  ]);
  assert.deepEqual(earned, [1]);
});

test("a nudge is a tap's wobble: no scroll, and the pane keeps the tap", () => {
  const { handlers, earned } = scrolls();
  const prevented = drag(handlers, [
    [100, 400],
    [100, 400 - SLOP_PX],
  ]);
  assert.deepEqual(earned, []);
  assert.equal(prevented, 0);
});

test("a new touch starts the carry again", () => {
  const { handlers, earned } = scrolls();
  // Half a notch of travel after the slop, let go of, and then the same again: a gesture is one sum, and two gestures are
  // two. Two halves that were never added up are no notch.
  const half: [number, number][] = [
    [100, 400],
    [100, 400 - SLOP_PX - 1],
    [100, 400 - SLOP_PX - 1 - NOTCH_PX / 2],
  ];
  drag(handlers, half);
  drag(handlers, half);
  assert.deepEqual(earned, []);
});
