// The terminal key row's rules, driven with no DOM (ADR-0143). What a screen can *show* of these two rules is a
// button's label; what can be wrong is what the button sends, and that is only visible in the program on the other end
// of the socket — so it is measured here, in node, before any browser is in the picture (ADR-0018's rule, one screen
// over).
//
// The three subjects are the row itself (which keys, in which order, with which accessible names), what one key sends
// (the arrow that changes spelling with the terminal's cursor-key mode, and the two keys that send nothing), and the
// sticky Ctrl (a phone keyboard produces no control byte, so one is armed and spent — and the spend is announced, which
// is why a rule about *painting* a button is measurable here at all: the arming changes from a path no button handler
// sees).
//
// Run with `npm test` in `web/`: node's own test runner, which strips the types. This file sits outside `src`, so
// `tsc --noEmit` does not typecheck it — the `../src/keys.ts` extension is what node's ESM resolver requires.

import assert from "node:assert/strict";
import { test } from "node:test";

import { Ctrl, KEYS, controlByte, sequence } from "../src/keys.ts";
import type { KeyId } from "../src/keys.ts";

test("the row is Esc, Tab, Ctrl, the four arrows and the keyboard, in that order", () => {
  // The order is the frequency order: an escape and a tab are what a TUI asks for most, the arrows next, and the key
  // that only brings a dismissed keyboard back last.
  assert.deepEqual(
    KEYS.map((key) => key.id),
    ["esc", "tab", "ctrl", "up", "left", "down", "right", "keyboard"],
  );
  // Eight buttons whose only text is a glyph would be eight buttons a screen reader cannot tell apart, so every key
  // carries a name of its own and no two are the same word.
  assert.equal(new Set(KEYS.map((key) => key.name)).size, KEYS.length);
  for (const key of KEYS) {
    assert.notEqual(key.label, "", `${key.id} has no label`);
    assert.notEqual(key.name, "", `${key.id} has no accessible name`);
  }
  // The four arrows say which way they point and nothing else: a row of `Up`/`Down`/`Left`/`Right` would be four
  // buttons a thumb has to read rather than recognise, and the word is the accessible name's job.
  assert.deepEqual(
    KEYS.filter((key) => ["up", "left", "down", "right"].includes(key.id)).map((key) => key.label),
    ["↑", "←", "↓", "→"],
  );
});

test("Esc and Tab send their own bytes, and nothing about the terminal changes them", () => {
  for (const applicationCursorKeys of [false, true]) {
    assert.equal(sequence("esc", applicationCursorKeys), "\x1b");
    assert.equal(sequence("tab", applicationCursorKeys), "\t");
  }
});

test("an arrow is ESC [ X in the normal mode and ESC O X in the application one", () => {
  // The four final bytes, in the order the keys are drawn: up, left, down, right.
  const finals: [KeyId, string][] = [
    ["up", "A"],
    ["left", "D"],
    ["down", "B"],
    ["right", "C"],
  ];
  for (const [id, final] of finals) {
    assert.equal(sequence(id, false), `\x1b[${final}`, `${id} in a terminal's own mode`);
    assert.equal(sequence(id, true), `\x1bO${final}`, `${id} while a program asked for application cursor keys`);
  }
  // The two spellings differ in one byte, and the byte is the whole point: a program reading `OA` where it wanted a
  // cursor key sees two characters it will insert into its input.
  assert.equal(sequence("up", true)?.slice(0, 2), "\x1bO");
  assert.equal(sequence("up", false)?.slice(0, 2), "\x1b[");
});

test("Ctrl and the keyboard key send nothing at all", () => {
  for (const applicationCursorKeys of [false, true]) {
    assert.equal(sequence("ctrl", applicationCursorKeys), null);
    assert.equal(sequence("keyboard", applicationCursorKeys), null);
  }
});

test("a letter's control byte, which is what makes Ctrl-C an abort", () => {
  // Ctrl-C is the row's whole reason: `0x03` is the byte a terminal's line discipline turns into `SIGINT`, so a phone
  // that can only type `c` reaches the same signal a keyboard's chord does.
  assert.equal(controlByte("c"), "\x03");
  assert.equal(controlByte("C"), "\x03");
  // Every letter, by its own position in the alphabet: a lowercase and an uppercase letter are one chord, because a
  // phone's keyboard does not offer the shift that would distinguish them.
  for (let index = 0; index < 26; index += 1) {
    const letter = String.fromCharCode("a".charCodeAt(0) + index);
    const expected = String.fromCharCode(index + 1);
    assert.equal(controlByte(letter), expected, letter);
    assert.equal(controlByte(letter.toUpperCase()), expected, letter.toUpperCase());
  }
});

test("the two punctuation keys ASCII spells a control byte with", () => {
  // Ctrl-[ is ESC, which is the other way out of a TUI that will not give the row its own key.
  assert.equal(controlByte("["), "\x1b");
  // Ctrl-? is DEL, which is a backspace on a terminal that has no backspace key.
  assert.equal(controlByte("?"), "\x7f");
});

test("a character with no control form has none, and is not an empty byte", () => {
  // `null` rather than `""`: "no control byte applies" and "a control byte that sends nothing" are different facts, and
  // only one of them is true about a space.
  for (const text of [" ", "1", "-", "é", "\\", "]", "^", "_"]) {
    assert.equal(controlByte(text), null, JSON.stringify(text));
  }
  // Two letters whose uppercase is a *mapping* rather than an ASCII case fold, and the reason the rule reads a code
  // unit: `"ß".toUpperCase()` is `"SS"` and `"ı".toUpperCase()` is `"I"`, so a check over the uppercased string would
  // give a German keyboard's `ß` the DC3 byte — which stops a terminal's output — and a Turkish `ı` a Tab. A phone
  // keyboard produces both, and both have no chord.
  for (const text of ["ß", "ı"]) {
    assert.equal(controlByte(text), null, JSON.stringify(text));
  }
  // Not one character, so not a chord: a paste, an IME's composed word, and a function key's own escape sequence.
  assert.equal(controlByte(""), null);
  assert.equal(controlByte("hello"), null);
  assert.equal(controlByte("\x1b[A"), null);
});

test("Ctrl starts let go, and one press arms it", () => {
  const ctrl = new Ctrl();
  assert.equal(ctrl.armed, false, "the row drew an armed Ctrl before anybody armed it");
  assert.equal(ctrl.toggle(), true);
  assert.equal(ctrl.armed, true);
  assert.equal(ctrl.toggle(), false);
  assert.equal(ctrl.armed, false);
});

test("an armed Ctrl is spent by the next keystroke, and only by it", () => {
  const ctrl = new Ctrl();
  // Unarmed, a keystroke is exactly what was typed: the row adds nothing to a keyboard that works.
  assert.equal(ctrl.keystroke("c"), "c");
  ctrl.toggle();
  assert.equal(ctrl.keystroke("c"), "\x03");
  // And it is spent: the letter after Ctrl-C is a letter, not a second `0x03`.
  assert.equal(ctrl.armed, false);
  assert.equal(ctrl.keystroke("c"), "c");
});

test("a keystroke with no control form is sent as it was typed, and still spends the arming", () => {
  const ctrl = new Ctrl();
  ctrl.toggle();
  // Nothing is swallowed: a letter that vanished under a Ctrl that did not apply is a worse surprise than a Ctrl that
  // did not apply, and the operator can see what happened and press it again.
  assert.equal(ctrl.keystroke("1"), "1");
  // And the arming it did not use is gone rather than waiting for the keystroke after this one.
  assert.equal(ctrl.armed, false);
  assert.equal(ctrl.keystroke("c"), "c");
});

test("a paste is not a chord, and it spends the arming too", () => {
  const ctrl = new Ctrl();
  ctrl.toggle();
  // A keystroke can be more than one character — an IME, a paste — and a control byte is a chord of exactly one.
  assert.equal(ctrl.keystroke("holosmith"), "holosmith");
  assert.equal(ctrl.armed, false);
});

test("the arming announces every change, which is what keeps a button's paint true", () => {
  const ctrl = new Ctrl();
  // What the listener saw, and what the arming was when it was told: a paint reads the state inside the notification, so
  // a notification that arrived before the value moved would paint the state it is announcing.
  const seen: boolean[] = [];
  ctrl.watch(() => seen.push(ctrl.armed));
  ctrl.toggle();
  // A keystroke is the *common* way the arming changes and it has no button in it. A paint written from a press handler
  // would leave an armed Ctrl over a spent arming — the failure the sticky rule exists to prevent — and the operator's
  // next tap would re-arm what already looked armed.
  ctrl.keystroke("c");
  assert.deepEqual(seen, [true, false]);
});

test("nothing is announced when nothing changed, and a watcher can stop watching", () => {
  const ctrl = new Ctrl();
  let announced = 0;
  const unwatch = ctrl.watch(() => {
    announced += 1;
  });
  // A keystroke with nothing armed and a `disarm` on an unarmed Ctrl are the same state as before, so a paint of an
  // unchanged value is work nobody asked for.
  ctrl.keystroke("c");
  ctrl.disarm();
  assert.equal(announced, 0);
  // The row keeps its subscription for its whole life, but a subscription is still a caller's to drop.
  unwatch();
  ctrl.toggle();
  assert.equal(announced, 0);
  assert.equal(ctrl.armed, true);
});

test("a key button is not transformed, and it lets the arming go", () => {
  const ctrl = new Ctrl();
  ctrl.toggle();
  // An escape sequence has no meaningful control byte, so the row does not pretend it has one: `disarm` is what a key
  // button does before it sends its own bytes, and the keystroke after it is a keystroke again.
  ctrl.disarm();
  assert.equal(ctrl.armed, false);
  assert.equal(ctrl.keystroke("c"), "c");
});
