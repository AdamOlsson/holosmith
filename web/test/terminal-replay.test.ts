// A session's recorded terminal output is a *screen*, and an emulator is the only thing that can say so:
// `@xterm/headless` is fed the bytes a session's record holds and the screen it produces is asserted (ADR-0140).
// It is a dev dependency because the browser half already runs xterm.js, and this is the same VT in node; there is no
// VT emulator in Rust, and adding one would be a crate-set change and a project-image rebuild.
//
// The byte script is written here rather than shared with `crates/holosmith-controller/tests/terminal_replay.rs`: that test's
// subject is that the server hands a pane the terminal's bytes unchanged and in order, and this one's is what an
// emulator makes of them. It is deliberately small and legible — a clear, a line, a cursor-home that overwrites the
// line's start in a colour, and a pen reset — so a failure is about the replay and not about the emulator's breadth.
//
// Run with `npm test` in `web/`. This file sits outside `src`, so `tsc --noEmit` does not typecheck it.

import assert from "node:assert/strict";
import { test } from "node:test";

import headless from "@xterm/headless";

/**
 * The recording, chunk by chunk: what one session's `terminal_chunks` rows hold, in seq order.
 *
 * The chunks are the reader's, not the emulator's, so a page boundary can fall between any two of them — which is why
 * the second test feeds the record two ways.
 */
const RECORDED = [
  "\u001b[2J", // erase the display
  "\u001b[Hholosmith", // cursor home, then nine columns of text
  "\u001b[H\u001b[32mholo", // home again: the first four columns are rewritten in green
  "\u001b[0m", // and the pen is reset, which changes no character
];

/** The screen the terminal shows after `chunks` are replayed into it, as the three facts this file asserts. */
async function screen(chunks: string[]) {
  // `allowProposedApi` because `buffer` is still a proposed API in 6.0.0, and reading the screen is the whole point
  // of this file: the alternative is asserting against the terminal's own text stream, which is the input rather than
  // the screen.
  const terminal = new headless.Terminal({ cols: 40, rows: 4, allowProposedApi: true });
  for (const chunk of chunks) {
    // `write` parses asynchronously: the callback is what makes the buffer reflect the chunk, and awaiting it per
    // chunk is also what makes the order the record's rather than the queue's.
    await new Promise<void>((resolve) => terminal.write(chunk, resolve));
  }
  const line = terminal.buffer.active.getLine(0);
  assert.ok(line, "the emulator has no first line");
  const rewritten = line.getCell(0);
  const untouched = line.getCell(5);
  const answer = {
    text: line.translateToString(true),
    rewritten: rewritten?.isFgPalette() ? rewritten.getFgColor() : "not a palette colour",
    untouched: untouched?.isFgDefault() ? "default" : "not the default pen",
  };
  terminal.dispose();
  return answer;
}

test("replaying a recording into a headless terminal gives the screen back", async () => {
  // The clear erased nothing, the line is the nine columns the record wrote, the cursor-home rewrote its first four
  // in green, and the fifth is still what the original pen drew — which is what makes this an overwrite and not a
  // second line.
  assert.deepEqual(await screen(RECORDED), {
    text: "holosmith",
    rewritten: 2,
    untouched: "default",
  });
});

test("the screen is the same however the record's chunks are grouped", async () => {
  // A replay sends pages, and a page is several rows concatenated: where the chunk boundaries fall is the server's
  // business and must not be the screen's.
  assert.deepEqual(await screen(RECORDED), await screen([RECORDED.join("")]));
});
