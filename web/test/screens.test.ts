// The address → screen map and what a press does to history, driven with no DOM (ADR-0181).
//
// `main.ts` cannot be imported by a test — it touches `document` at module scope — so the branch it draws and the
// history rule it obeys live in `web/src/screens.ts` and are measured here. That a swap is invisible, that focus lands
// somewhere sane and that back/forward feels right are a phone's measurements, which no gate may have (ADR-0018's
// rule); these are the rules the swap is made of.

import assert from "node:assert/strict";
import { test } from "node:test";

import { navigationOf, screenFor } from "../src/screens.ts";

test("a session's two addresses are the session screen, and the host is its own segment", () => {
  // `/sessions/<id>` is this machine's and `/hosts/<host>/sessions/<id>` is another's, which is the API's own prefix one
  // level out: the screen reads the machine from the address rather than being told it.
  assert.deepEqual(screenFor("/sessions/abc123"), { name: "session", host: "local", id: "abc123" });
  assert.deepEqual(screenFor("/hosts/hub/sessions/abc123"), {
    name: "session",
    host: "hub",
    id: "abc123",
  });
});

test("`/update` is the update screen and `/` is the sessions screen", () => {
  assert.deepEqual(screenFor("/"), { name: "sessions" });
  assert.deepEqual(screenFor("/update"), { name: "update" });
});

test("anything that is neither one session's address nor the update screen is the sessions screen", () => {
  // The address a screen used to be at is still answered with the app's shell, so a link from before it was removed
  // draws the list rather than nothing.
  assert.deepEqual(screenFor("/computers"), { name: "sessions" });
  assert.deepEqual(screenFor("/sessions"), { name: "sessions" });
  assert.deepEqual(screenFor("/update/"), { name: "sessions" });
});

test("a press on the address the page is already at does nothing at all", () => {
  // The bar on the screen it leads to: no read of the list underneath it, and no history entry (ADR-0161 D2).
  assert.equal(navigationOf("/", "/"), "noop");
  assert.equal(navigationOf("/update", "/update"), "noop");
  assert.equal(navigationOf("/sessions/abc123", "/sessions/abc123"), "noop");
});

test("a press to another screen is an entry of its own", () => {
  assert.equal(navigationOf("/", "/update"), "push");
  assert.equal(navigationOf("/update", "/"), "push");
  assert.equal(navigationOf("/", "/sessions/abc123"), "push");
  assert.equal(navigationOf("/sessions/abc123", "/"), "push");
});

test("another session is another screen, and so is the same session on another machine", () => {
  assert.equal(navigationOf("/sessions/abc123", "/sessions/def456"), "push");
  assert.equal(navigationOf("/sessions/abc123", "/hosts/hub/sessions/abc123"), "push");
});

test("a press onto the screen already drawn rewrites the address instead of reading it again", () => {
  // A stale address that is the sessions screen, pressed home: the address is canonicalised and nothing is read.
  assert.equal(navigationOf("/computers", "/"), "replace");
  assert.equal(navigationOf("/nonsense", "/"), "replace");
  // And the same session under the long spelling.
  assert.equal(navigationOf("/hosts/local/sessions/abc123", "/sessions/abc123"), "replace");
});
