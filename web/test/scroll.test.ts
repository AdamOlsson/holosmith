// The transcript's scroll latch, driven against a fake pane. There is no browser on the machine this
// gate runs on and `web/test/` must not grow one (no `jsdom`: it is a lock-file edit, ADR-0018), so what
// is measured here is the *rule* — when the latch writes and when it does not — and not the wiring.
// Nothing here proves a real `scrollTop` on a real pane lands where a stream's newest block is; that is
// one manual browser pass, and the ADR beside this change says so.
//
// Run with `npm test` in `web/`: node's own test runner strips the types, so this file needs no
// dependency and the `../src/scroll.ts` extension is what its ESM resolver requires.

import assert from "node:assert/strict";
import { test } from "node:test";

import { BOTTOM_SLACK, atBottom, bottomLatch } from "../src/scroll.ts";

// A pane that is three numbers and a write counter: `toBottom` clamps the way a browser does, so a write
// is observable as both the counter and the offset it left behind.
function fakePane(clientHeight: number, scrollHeight: number) {
  const pane = {
    scrollTop: 0,
    clientHeight,
    scrollHeight,
  };
  let writes = 0;
  return {
    pane,
    writes: () => writes,
    port: {
      metrics: () => ({ ...pane }),
      toBottom: () => {
        writes += 1;
        pane.scrollTop = Math.max(0, pane.scrollHeight - pane.clientHeight);
      },
    },
  };
}

test("atBottom's bound is the slack, and one pixel past it is not the bottom", () => {
  // A pane that does not overflow is at its bottom, which is what makes a short transcript latched with
  // no scroll event ever having been dispatched.
  assert.equal(atBottom({ scrollTop: 0, clientHeight: 400, scrollHeight: 400 }), true);
  // Exactly at the bottom.
  assert.equal(atBottom({ scrollTop: 300, clientHeight: 100, scrollHeight: 400 }), true);
  // Exactly the slack short, which a phone's momentum does.
  assert.equal(
    atBottom({ scrollTop: 300 - BOTTOM_SLACK, clientHeight: 100, scrollHeight: 400 }),
    true,
  );
  // One pixel further is a reader who has moved.
  assert.equal(
    atBottom({ scrollTop: 300 - BOTTOM_SLACK - 1, clientHeight: 100, scrollHeight: 400 }),
    false,
  );
  // The number itself, pinned here so that a change to it is visible in a test and not only in a pane.
  assert.equal(BOTTOM_SLACK, 24);
});

test("both of iOS's bounces: past the bottom edge is the bottom, above the top edge is not", () => {
  // Overscroll past the maximum leaves a negative distance, which is still the bottom.
  assert.equal(atBottom({ scrollTop: 340, clientHeight: 100, scrollHeight: 400 }), true);
  // A negative `scrollTop` is the top edge, which is as far from the bottom as a pane gets.
  assert.equal(atBottom({ scrollTop: -10, clientHeight: 100, scrollHeight: 400 }), false);
});

test("a fresh latch follows a grow no scroll event has reported", () => {
  const { pane, port, writes } = fakePane(100, 400);
  pane.scrollTop = 300;
  const latch = bottomLatch(port);
  // A turn's block grows by more than the slack; no scroll event has been dispatched.
  pane.scrollHeight = 900;
  latch.follow();
  assert.equal(writes(), 1);
  assert.equal(pane.scrollTop, 800);
  // And the next append, too: following is not a one-shot.
  pane.scrollHeight = 1200;
  latch.follow();
  assert.equal(writes(), 2);
  assert.equal(pane.scrollTop, 1100);
});

test("an operator who scrolls up is not pulled back by the frames that keep arriving", () => {
  const { pane, port, writes } = fakePane(100, 400);
  pane.scrollTop = 300;
  const latch = bottomLatch(port);
  pane.scrollHeight = 900;
  latch.follow();
  assert.equal(pane.scrollTop, 800);

  // Up to the middle of the transcript, which is where their scroll event says they are.
  pane.scrollTop = 200;
  latch.scrolled();
  // Frames keep landing. Nothing writes, so the pane stays exactly where they put it.
  for (let i = 0; i < 3; i += 1) {
    pane.scrollHeight += 200;
    latch.follow();
  }
  assert.equal(writes(), 1);
  assert.equal(pane.scrollTop, 200);
});

test("an operator who scrolls back to the bottom is followed again, with no button", () => {
  const { pane, port, writes } = fakePane(100, 400);
  pane.scrollTop = 300;
  const latch = bottomLatch(port);
  pane.scrollHeight = 900;
  latch.follow();
  pane.scrollTop = 200;
  latch.scrolled();
  pane.scrollHeight = 1100;
  latch.follow();
  assert.equal(writes(), 1);

  // Back to the bottom — within the slack counts, which is what a finger's last flick leaves.
  pane.scrollTop = pane.scrollHeight - pane.clientHeight - 8;
  latch.scrolled();
  pane.scrollHeight = 1300;
  latch.follow();
  assert.equal(writes(), 2);
  assert.equal(pane.scrollTop, 1200);
});

test("a wheel tick releases the latch before its scroll event arrives", () => {
  const { pane, port, writes } = fakePane(100, 400);
  pane.scrollTop = 300;
  const latch = bottomLatch(port);

  // A frame lands in the same animation frame as the wheel: the eager release is what keeps it from
  // pulling the pane back down under a scroll the operator has already started.
  latch.away();
  pane.scrollHeight = 900;
  latch.follow();
  assert.equal(writes(), 0);

  // And the scroll event that follows is what reads the pane again: at the bottom, it latches.
  pane.scrollTop = pane.scrollHeight - pane.clientHeight;
  latch.scrolled();
  pane.scrollHeight = 1100;
  latch.follow();
  assert.equal(writes(), 1);
  assert.equal(pane.scrollTop, 1000);
});

test("a prepended page calls the same follow, so an unlatched reader does not move", () => {
  const { pane, port, writes } = fakePane(100, 400);
  pane.scrollTop = 300;
  const latch = bottomLatch(port);

  // Latched: a page prepended above the transcript keeps the operator on the newest block.
  pane.scrollHeight = 900;
  latch.follow();
  assert.equal(writes(), 1);
  assert.equal(pane.scrollTop, 800);

  // Unlatched: the page grows the pane above their reading position and `follow()` writes nothing, so
  // the reading position is not re-derived and not yanked anywhere.
  pane.scrollTop = 200;
  latch.scrolled();
  pane.scrollHeight = 1500;
  latch.follow();
  assert.equal(writes(), 1);
  assert.equal(pane.scrollTop, 200);
});
