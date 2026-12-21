// The address → screen map and what a press does to history, driven with no DOM (ADR-0181).
//
// `main.ts` cannot be imported by a test — it touches `document` at module scope — so the branch it draws and the
// history rule it obeys live in `web/src/screens.ts` and are measured here. That a swap is invisible, that focus lands
// somewhere sane and that back/forward feels right are a phone's measurements, which no gate may have (ADR-0018's
// rule); these are the rules the swap is made of.
//
// The app has four screens: `/` is the sessions list, `/sessions/<id>` is one session's terminal, `/retrospective` is
// the retrospective list and `/retrospective/<stamp>` is one report (ADR-0211). Retired addresses and invalid report
// stamps fall back to the sessions screen.

import assert from "node:assert/strict";
import { test } from "node:test";

import { navigationOf, screenFor } from "../src/screens.ts";

test("a session address is the session screen and carries its id", () => {
  assert.deepEqual(screenFor("/sessions/abc123"), { name: "session", id: "abc123" });
});

test("`/` is the sessions screen and retired `/update` falls back to it", () => {
  assert.deepEqual(screenFor("/"), { name: "sessions" });
  assert.deepEqual(screenFor("/update"), { name: "sessions" });
});

test("anything that is not one session's address is the sessions screen", () => {
  // The address a screen or machine used to be at is still answered with the app's shell, so a link from before it
  // was removed draws the list rather than nothing.
  assert.deepEqual(screenFor("/computers"), { name: "sessions" });
  assert.deepEqual(screenFor("/sessions"), { name: "sessions" });
  assert.deepEqual(screenFor("/update/"), { name: "sessions" });
  assert.deepEqual(screenFor("/hosts/hub/sessions/abc123"), { name: "sessions" });
  assert.deepEqual(screenFor("/hosts/local/sessions/abc123"), { name: "sessions" });
});

test("a press on the address the page is already at does nothing at all", () => {
  // The bar on the screen it leads to: no read of the list underneath it, and no history entry (ADR-0161 D2).
  assert.equal(navigationOf("/", "/"), "noop");
  assert.equal(navigationOf("/sessions/abc123", "/sessions/abc123"), "noop");
});

test("a press to another screen is an entry of its own", () => {
  assert.equal(navigationOf("/", "/sessions/abc123"), "push");
  assert.equal(navigationOf("/sessions/abc123", "/"), "push");
});

test("another session is another screen", () => {
  assert.equal(navigationOf("/sessions/abc123", "/sessions/def456"), "push");
});

test("a press onto the screen already drawn rewrites the address instead of reading it again", () => {
  // A stale address that is the sessions screen, pressed home: the address is canonicalised and nothing is read.
  assert.equal(navigationOf("/computers", "/"), "replace");
  assert.equal(navigationOf("/nonsense", "/"), "replace");
  assert.equal(navigationOf("/update", "/"), "replace");
  // A retired machine-qualified session address is the sessions screen, so pressing home rewrites it and reads nothing.
  assert.equal(navigationOf("/hosts/local/sessions/abc123", "/"), "replace");
});

test("the retrospective list and a report are their own screens", () => {
  assert.deepEqual(screenFor("/retrospective"), { name: "retrospective" });
  assert.deepEqual(screenFor("/retrospective/"), { name: "retrospective" });
  assert.deepEqual(screenFor("/retrospective/20240607T081509Z"), {
    name: "report",
    stamp: "20240607T081509Z",
  });
  // Invalid stamps and extra segments are not a report, and fall back to the sessions screen.
  assert.deepEqual(screenFor("/retrospective/not-a-stamp"), { name: "sessions" });
  assert.deepEqual(screenFor("/retrospective/20240607T081509Z/extra"), { name: "sessions" });
});

test("a press between the retrospective screens pushes, and a trailing slash canonicalises", () => {
  assert.equal(navigationOf("/", "/retrospective"), "push");
  assert.equal(navigationOf("/retrospective", "/"), "push");
  assert.equal(navigationOf("/retrospective", "/retrospective/20240607T081509Z"), "push");
  assert.equal(navigationOf("/retrospective/20240607T081509Z", "/retrospective"), "push");
  assert.equal(
    navigationOf("/retrospective/20240607T081509Z", "/retrospective/20240701T000000Z"),
    "push",
  );
  assert.equal(navigationOf("/retrospective", "/retrospective"), "noop");
  assert.equal(navigationOf("/retrospective/", "/retrospective"), "replace");
});
