// The dictation wire protocol and its pure rules: constants, status and frame parsing, and sanitization. No browser,
// no socket and no DOM: `npm test` measures the protocol here, and both the page and its unit tests read this one
// spelling of the limits.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  DICTATION_MAX_CHUNK_BYTES,
  DICTATION_MAX_HOLD_MS,
  DICTATION_PROCESSOR,
  DICTATION_STOP_FRAME,
  DICTATION_TARGET_RATE,
  DICTATION_WORKLET_PATH,
  parseDictationFrame,
  parseDictationStatus,
  sanitizeDictation,
} from "../src/dictation.ts";

test("the dictation protocol constants are the contract's fixed values", () => {
  assert.equal(DICTATION_TARGET_RATE, 16000);
  assert.equal(DICTATION_MAX_CHUNK_BYTES, 65536);
  assert.equal(DICTATION_MAX_HOLD_MS, 300000);
  assert.equal(DICTATION_STOP_FRAME, '{"kind":"stop"}');
  assert.equal(DICTATION_WORKLET_PATH, "/dictation-worklet.js");
  assert.equal(DICTATION_PROCESSOR, "holosmith-dictation-capture");
});

test("a status answer is valid only with a boolean available and a known backend", () => {
  assert.deepEqual(parseDictationStatus({ available: true, backend: "cpu" }), {
    available: true,
    backend: "cpu",
  });
  assert.deepEqual(parseDictationStatus({ available: true, backend: "vulkan" }), {
    available: true,
    backend: "vulkan",
  });
  assert.deepEqual(parseDictationStatus({ available: false, backend: "rocm" }), {
    available: false,
    backend: "rocm",
  });
  for (const malformed of [
    null,
    undefined,
    "cpu",
    42,
    [],
    {},
    { available: true },
    { available: "true", backend: "cpu" },
    { available: true, backend: "cuda" },
    { available: true, backend: null },
  ]) {
    assert.equal(parseDictationStatus(malformed), null, JSON.stringify(malformed));
  }
});

test("a server frame is one string field named partial, final or error", () => {
  assert.deepEqual(parseDictationFrame('{"partial":"hel"}'), { kind: "partial", text: "hel" });
  assert.deepEqual(parseDictationFrame('{"final":"hello"}'), { kind: "final", text: "hello" });
  assert.deepEqual(parseDictationFrame('{"error":"unavailable"}'), {
    kind: "error",
    message: "unavailable",
  });
  assert.deepEqual(parseDictationFrame('{"final":""}'), { kind: "final", text: "" });
  for (const malformed of [
    "",
    "not json",
    "null",
    "[]",
    '"hello"',
    "{}",
    '{"partial":42}',
    '{"final":null}',
    '{"error":true}',
    '{"partial":"a","final":"b"}',
    '{"partial":"a","extra":1}',
    '{"kind":"stop"}',
  ]) {
    assert.equal(parseDictationFrame(malformed), null, malformed);
  }
});

test("sanitization composes, collapses whitespace, drops controls and keeps shell punctuation", () => {
  assert.equal(sanitizeDictation("cafe\u0301"), "caf\u00e9");
  assert.equal(sanitizeDictation("  hello \n\t world  "), "hello world");
  assert.equal(sanitizeDictation("a\r\nb\tc"), "a b c");
  assert.equal(sanitizeDictation("a\u000Bb\u000Cc"), "a b c");
  assert.equal(sanitizeDictation("a\u0085b\u00a0c"), "a b c");
  assert.equal(sanitizeDictation("a\u0000b\u007fc\u009fd"), "abcd");
  assert.equal(sanitizeDictation("a\u200bb\u202ec\u2066d\ufeffe"), "abcde");
  assert.equal(sanitizeDictation('echo "hi" ; ls | grep x && echo $HOME \'q\''), 'echo "hi" ; ls | grep x && echo $HOME \'q\'');
  assert.equal(sanitizeDictation("héllo 123 — ok 👋"), "héllo 123 — ok 👋");
  assert.equal(sanitizeDictation("   \n\t  "), "");
  assert.equal(sanitizeDictation("\u200b\u0000"), "");
});

// Core `dictation::sanitize`'s whitespace (Unicode White_Space, including U+0085 and U+00A0) and control (C0/C1)
// code points, and its Unicode 14.0 Cf ranges. These assert the browser mirrors core for every one of them.
const CORE_WHITESPACE = [
  0x0009, 0x000a, 0x000b, 0x000c, 0x000d, 0x0020, 0x0085, 0x00a0, 0x1680,
  0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2007, 0x2008,
  0x2009, 0x200a, 0x2028, 0x2029, 0x202f, 0x205f, 0x3000,
];
const CORE_FORMAT_RANGES = [
  [0x00ad, 0x00ad], [0x0600, 0x0605], [0x061c, 0x061c], [0x06dd, 0x06dd],
  [0x070f, 0x070f], [0x0890, 0x0891], [0x08e2, 0x08e2], [0x180e, 0x180e],
  [0x200b, 0x200f], [0x202a, 0x202e], [0x2060, 0x2064], [0x2066, 0x206f],
  [0xfeff, 0xfeff], [0xfff9, 0xfffb], [0x110bd, 0x110bd], [0x110cd, 0x110cd],
  [0x13430, 0x13438], [0x1bca0, 0x1bca3], [0x1d173, 0x1d17a], [0xe0001, 0xe0001],
  [0xe0020, 0xe007f],
] as const;
const WHITESPACE_CONTROLS = new Set(CORE_WHITESPACE);

function hex(code: number): string {
  return `U+${code.toString(16).toUpperCase().padStart(4, "0")}`;
}

test("every core whitespace code point collapses to one space", () => {
  for (const code of CORE_WHITESPACE) {
    const character = String.fromCodePoint(code);
    assert.equal(sanitizeDictation(`a${character}b`), "a b", hex(code));
    assert.equal(sanitizeDictation(`${character}${character}`), "", hex(code));
  }
  assert.equal(sanitizeDictation("a\u0085\u00a0b"), "a b");
});

test("every C0/C1 control matches core: whitespace controls become spaces, others vanish", () => {
  const controls: number[] = [];
  for (let code = 0x00; code <= 0x1f; code += 1) controls.push(code);
  for (let code = 0x7f; code <= 0x9f; code += 1) controls.push(code);
  for (const code of controls) {
    const character = String.fromCodePoint(code);
    const expected = WHITESPACE_CONTROLS.has(code) ? "a b" : "ab";
    assert.equal(sanitizeDictation(`a${character}b`), expected, hex(code));
  }
});

test("every core Cf range is dropped and characters only newer engines call Cf stay", () => {
  for (const [start, end] of CORE_FORMAT_RANGES) {
    for (let code = start; code <= end; code += 1) {
      assert.equal(sanitizeDictation(`a${String.fromCodePoint(code)}b`), "ab", hex(code));
    }
  }
  // U+13439..U+1343F are General_Category Cf in newer Unicode than core's Unicode 14 table, so core keeps them;
  // the browser must keep them too rather than stripping whatever the engine's own Unicode version calls Cf.
  assert.equal(sanitizeDictation("a\u{13439}b"), "a\u{13439}b");
  assert.equal(sanitizeDictation("a\u{1343f}b"), "a\u{1343f}b");
});
