// The repair session's opening-message delivery rule: one send-once message per session, kept while the terminal is
// starting or running or the socket refused it, dropped on a terminal state, deleted only after a send the socket
// accepted. No browser, no DOM (ADR-0216).

import assert from "node:assert/strict";
import { test } from "node:test";

import { deliverRepairMessage } from "../src/repair.ts";

function recorder(answer: boolean): { calls: string[]; send: (text: string) => boolean } {
  const calls: string[] = [];
  return {
    calls,
    send: (text: string) => {
      calls.push(text);
      return answer;
    },
  };
}

test("a pending message is sent once with a carriage return when the terminal is idle", () => {
  const pending = new Map([["s1", "fix the update"]]);
  const socket = recorder(true);
  assert.equal(deliverRepairMessage(pending, "s1", "idle", socket.send), true);
  assert.deepEqual(socket.calls, ["fix the update\r"]);
  assert.equal(pending.has("s1"), false);
});

test("a second idle call for the same session sends nothing", () => {
  const pending = new Map([["s1", "fix the update"]]);
  const socket = recorder(true);
  deliverRepairMessage(pending, "s1", "idle", socket.send);
  assert.equal(deliverRepairMessage(pending, "s1", "idle", socket.send), false);
  assert.deepEqual(socket.calls, ["fix the update\r"]);
  assert.equal(pending.has("s1"), false);
});

test("a starting or running status retains the pending message and sends nothing", () => {
  for (const status of ["starting", "running"] as const) {
    const pending = new Map([["s1", "fix the update"]]);
    const socket = recorder(true);
    assert.equal(deliverRepairMessage(pending, "s1", status, socket.send), false, status);
    assert.deepEqual(socket.calls, [], status);
    assert.equal(pending.get("s1"), "fix the update", status);
  }
});

test("a terminal status drops the pending message without sending", () => {
  for (const status of ["error", "stopped", "deleting"] as const) {
    const pending = new Map([["s1", "fix the update"]]);
    const socket = recorder(true);
    assert.equal(deliverRepairMessage(pending, "s1", status, socket.send), false, status);
    assert.deepEqual(socket.calls, [], status);
    assert.equal(pending.has("s1"), false, status);
  }
});

test("a socket that refuses the send retains the pending message", () => {
  const pending = new Map([["s1", "fix the update"]]);
  const socket = recorder(false);
  assert.equal(deliverRepairMessage(pending, "s1", "idle", socket.send), false);
  assert.deepEqual(socket.calls, ["fix the update\r"]);
  assert.equal(pending.get("s1"), "fix the update");
});

test("no pending message for the session sends nothing", () => {
  const pending = new Map<string, string>();
  const socket = recorder(true);
  assert.equal(deliverRepairMessage(pending, "s1", "idle", socket.send), false);
  assert.deepEqual(socket.calls, []);
  assert.equal(pending.size, 0);
});

test("a retained message goes out once the socket accepts a later send", () => {
  const pending = new Map([["s1", "fix the update"]]);
  let open = false;
  const calls: string[] = [];
  const send = (text: string): boolean => {
    calls.push(text);
    return open;
  };
  assert.equal(deliverRepairMessage(pending, "s1", "idle", send), false);
  assert.equal(pending.get("s1"), "fix the update");
  open = true;
  assert.equal(deliverRepairMessage(pending, "s1", "idle", send), true);
  assert.equal(deliverRepairMessage(pending, "s1", "idle", send), false);
  assert.deepEqual(calls, ["fix the update\r", "fix the update\r"]);
  assert.equal(pending.has("s1"), false);
});
