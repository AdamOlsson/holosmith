// A session's name is derived from its id, not stored (ADR-0219): these are the rules a screen and a reader can rely
// on when the id is all the machine has. The literal snapshots pin the curated word lists and the hash together, so a
// change that renames existing sessions fails here rather than silently in the app.
//
// Run with `npm test` in `web/`: node's own test runner, which strips the types. This file sits outside `src`, so
// `tsc --noEmit` does not typecheck it.

import assert from "node:assert/strict";
import { test } from "node:test";

import { sessionName } from "../src/session-name.ts";

const NAME = /^[a-z]+-[a-z]+-[0-9a-f]{2}$/;

test("a session name is deterministic for its id", () => {
  const id = "0123456789abcdef";
  assert.equal(sessionName(id), sessionName(id));
});

test("a session name is a lowercase hyphenated adjective-noun and a two-hex suffix", () => {
  for (const id of [
    "0123456789abcdef",
    "0000000000000000",
    "ffffffffffffffff",
    "deadbeefdeadbeef",
  ]) {
    const name = sessionName(id);
    assert.match(name, NAME, name);
    const suffix = name.slice(-2);
    assert.equal(suffix.length, 2, name);
    assert.match(suffix, /^[0-9a-f]{2}$/, name);
  }
});

test("fixed ids keep their exact names and lengths", () => {
  const pinned: readonly (readonly [string, string, number])[] = [
    ["0000000000000000", "calm-gecko-9f", 13],
    ["ffffffffffffffff", "calm-robin-71", 13],
    ["0123456789abcdef", "warm-pelican-bc", 15],
    ["fedcba9876543210", "peppy-badger-1f", 15],
    ["deadbeefdeadbeef", "nimble-quail-37", 15],
    ["abcdefabcdefabcd", "quiet-puma-1e", 13],
    ["1111111111111111", "sleek-gopher-a6", 15],
    ["aaaaaaaaaaaaaaaa", "gilded-oasis-85", 15],
    ["7f7f7f7f7f7f7f7f", "gilded-orchid-7f", 16],
  ];
  for (const [id, name, length] of pinned) {
    const actual = sessionName(id);
    assert.equal(actual, name, id);
    assert.equal(actual.length, length, id);
  }
});

test("distinct ids get distinct names", () => {
  const names = new Set<string>();
  for (let index = 0; index < 100; index += 1) {
    const id = index.toString(16).padStart(16, "0");
    const name = sessionName(id);
    assert.match(name, NAME, id);
    names.add(name);
  }
  assert.equal(names.size, 100);
});
