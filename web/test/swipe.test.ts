// The session screen's way back, driven with no DOM (ADR-0153).
//
// A browser cannot be asked whether a drag was a back swipe, so the rule is `web/src/swipe.ts`'s and this file is where
// it is measured: which drags navigate and which are the pane's own gesture, and that one gesture is one navigation.
// The wiring runs against a stub element that only stores the listeners it is given, which is all `onBackSwipe` asks
// of one (`web/test/` has no DOM; ADR-0018's rule, one screen over).

import assert from "node:assert/strict";
import { test } from "node:test";

import { EDGE_PX, TRAVEL_PX, backSwipe, onBackSwipe } from "../src/swipe.ts";

test("a drag that starts at the left edge and travels right is the way back", () => {
  assert.equal(backSwipe({ x: 0, y: 300 }, { x: TRAVEL_PX, y: 300 }), true);
  assert.equal(backSwipe({ x: EDGE_PX, y: 100 }, { x: EDGE_PX + TRAVEL_PX, y: 110 }), true);
});

test("a drag that starts inside the screen is the pane's gesture, not a navigation", () => {
  assert.equal(backSwipe({ x: EDGE_PX + 1, y: 300 }, { x: 400, y: 300 }), false);
});

test("a nudge at the edge is a tap's wobble, not a swipe", () => {
  assert.equal(backSwipe({ x: 0, y: 300 }, { x: TRAVEL_PX - 1, y: 300 }), false);
});

test("a mostly vertical drag is a scroll even when it starts at the edge", () => {
  assert.equal(backSwipe({ x: 0, y: 100 }, { x: TRAVEL_PX, y: 200 }), false);
});

test("a leftward drag is not the way back", () => {
  assert.equal(backSwipe({ x: EDGE_PX, y: 300 }, { x: EDGE_PX - TRAVEL_PX, y: 300 }), false);
});

// A stub target: the listeners `onBackSwipe` registers, and the ones it takes back. What comes back is compared with
// what went in, function for function: a disposer that removed *a* listener under the same name is the one way a
// disposer is wrong, and a stub that keyed on the event name alone could not tell that from a correct one (ADR-0181).
type Handlers = Record<string, (event: Event) => void>;

function target(): { target: EventTarget; handlers: Handlers; removed: string[] } {
  const handlers: Handlers = {};
  const removed: string[] = [];
  const stub = {
    addEventListener: (name: string, listener: (event: Event) => void): void => {
      handlers[name] = listener;
    },
    removeEventListener: (name: string, listener: (event: Event) => void): void => {
      assert.equal(handlers[name], listener, `the ${name} listener taken back is not the one added`);
      removed.push(name);
      delete handlers[name];
    },
  };
  return { target: stub as unknown as EventTarget, handlers, removed };
}

function drag(handlers: Handlers, from: [number, number], to: [number, number]): number {
  let prevented = 0;
  const touch = (x: number, y: number): Event =>
    ({ touches: [{ clientX: x, clientY: y }], preventDefault: () => (prevented += 1) }) as unknown as Event;
  handlers.touchstart(touch(...from));
  handlers.touchmove(touch(...to));
  return prevented;
}

test("a back swipe navigates once and takes the move's default with it", () => {
  const { target: element, handlers } = target();
  let navigations = 0;
  onBackSwipe(element, () => (navigations += 1));
  assert.equal(drag(handlers, [0, 300], [TRAVEL_PX, 300]), 1, "the move's default was not cancelled");
  assert.equal(navigations, 1);
  // The finger keeps moving before the page goes, and the gesture is still one navigation.
  handlers.touchmove({ touches: [{ clientX: TRAVEL_PX * 2, clientY: 300 }] } as unknown as Event);
  assert.equal(navigations, 1);
});

test("a scroll is left alone, and a new gesture needs a new start", () => {
  const { target: element, handlers } = target();
  let navigations = 0;
  onBackSwipe(element, () => (navigations += 1));
  assert.equal(drag(handlers, [TRAVEL_PX, 300], [TRAVEL_PX * 3, 300]), 0, "a scroll was prevented");
  assert.equal(navigations, 0);
  // Ending the gesture forgets where it started: a move with no `touchstart` behind it is nobody's swipe.
  handlers.touchend({ touches: [] } as unknown as Event);
  handlers.touchmove({ touches: [{ clientX: TRAVEL_PX * 3, clientY: 300 }] } as unknown as Event);
  assert.equal(navigations, 0);
});

test("the four listeners come back when the screen that wanted them is gone", () => {
  // A screen is drawn in place, so the document's listeners outlive neither the screen nor the operator's press: the
  // call answers the one that takes them back (ADR-0181), and it is the same install's listeners that go — the stub
  // compares each one with the function it was given.
  const { target: element, handlers, removed } = target();
  const leave = onBackSwipe(element, () => {});
  assert.deepEqual(Object.keys(handlers).sort(), ["touchcancel", "touchend", "touchmove", "touchstart"]);
  leave();
  assert.deepEqual(handlers, {});
  assert.deepEqual(removed, ["touchstart", "touchmove", "touchend", "touchcancel"]);
});
