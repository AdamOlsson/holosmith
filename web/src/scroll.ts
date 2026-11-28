// The transcript's scroll latch: a pane that follows its newest block until the operator scrolls away
// from it, and follows again when they come back. Nothing about the DOM — no `document`, no `window`,
// no `Element` — for the reason `transcript.ts` gives (ADR-0018): the rule is tested in node against a
// pane that is three numbers and a write counter, and `main.ts` owns the two places a frame lands.
//
// The latch exists because the two obvious alternatives are worse. An unlatched pane opens a session at
// the *oldest* block of its replay window, and appends a streaming turn below the fold. A pane that
// always pins to the bottom cannot be read while a turn streams: every delta would yank a reader who
// scrolled up back to the end. So the pane follows while the operator is watching the end, and stops
// the moment they are not.
//
// The slack is a constant in this file rather than a parameter because it is a fact about panes, not a
// setting: a phone's momentum stops a few pixels short of the edge, `scrollTop` and `scrollHeight` are
// rounded integers, and a last line that is half visible is still the line being read. One number,
// `BOTTOM_SLACK`, so the test that pins it is the one place a change to it is visible.

export const BOTTOM_SLACK = 24;

// Where a pane is, in the three numbers the browser reports. `scrollTop` may be negative at the top
// edge (iOS's bounce) and may exceed the maximum at the bottom edge, and neither is an error.
export type ScrollMetrics = { scrollTop: number; clientHeight: number; scrollHeight: number };

// A pane that does not overflow is at its bottom; a bounce past the bottom edge leaves a negative
// distance, which is still the bottom, and a negative `scrollTop` at the top edge is not.
export function atBottom(m: ScrollMetrics): boolean {
  return m.scrollHeight - m.clientHeight - m.scrollTop <= BOTTOM_SLACK;
}

// The one port: where the pane is, and the one write that puts it where the newest block is. A caller
// that cannot supply these two is not scrolling anything.
export type ScrollPane = { metrics(): ScrollMetrics; toBottom(): void };

export type Latch = { scrolled(): void; away(): void; follow(): void };

// The latch itself: `follow()` is the write, `scrolled()` re-reads whether the operator is still at the
// bottom, and `away()` releases eagerly for a wheel tick whose scroll event has not been dispatched yet
// — otherwise a frame landing first would pull the pane back under a scroll already under way.
export function bottomLatch(pane: ScrollPane): Latch {
  let latched = true; // a session opens at its newest block
  return {
    scrolled: () => {
      latched = atBottom(pane.metrics());
    },
    away: () => {
      latched = false;
    },
    follow: () => {
      if (latched) {
        pane.toBottom();
      }
    },
  };
}
