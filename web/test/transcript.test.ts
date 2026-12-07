// The transcript's rules, folded over synthetic frames. There is no browser on the machine these
// gates run on, so these are the tests the session screen gets: the wire format the producer
// emits, the append-or-replace rule per message id, a tool call's own block and order, a message's
// usage, the turn boundary, the row's resume rule, the sentence a session with no terminal shows in its box
// (ADR-0145) and the 10k-delta budget (ADR-0018).
//
// Run with `npm test` in `web/`: node 24's own test runner, which strips the types. No dependency and
// no lock-file change (ADR-0017). This file sits outside `src`, so `tsc --noEmit` does not typecheck
// it — typing it would mean adding `@types/node` — but the gate *runs* it, and the extension in the
// `../src/transcript.ts` import is what node's ESM resolver requires.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  AWAY_DETAIL,
  COMPUTERS_INTRO,
  COUNTS_UNKNOWN,
  GROUP_WAITING,
  HISTORY_PAGE_LIMIT,
  HOST_ADD_LABEL,
  HOST_FORCE_LABEL,
  NO_CREATE_TARGET,
  DEFAULT_MODEL,
  FALLBACK_MODEL,
  modelPrefill,
  noKeyNotice,
  targetKeyFacts,
  targetNoKeyNotice,
  STREAM_LOST,
  awaySentence,
  createTargets,
  isAwayCode,
  ownLabel,
  registryMissing,
  startLabel,
  HOST_REFUSALS,
  HOST_REMOVE_LABEL,
  LIVE_STATES,
  NEVER_CHECKED,
  NO_DETAIL,
  REASON_MAX,
  RESUME_LABEL,
  Transcript,
  budgetNotice,
  PROJECT_REFUSALS,
  CANCEL_LABEL,
  DELETE_LABEL,
  DELETE_QUESTION,
  createFailure,
  deletedNotice,
  deleteSessionLabel,
  resumeOffered,
  resumeSessionLabel,
  FORCED_DELETE_LABEL,
  UNSAVED_WORK_NOTICE,
  DAY,
  expiryText,
  apiPath,
  createOffered,
  forwards,
  forwardingNote,
  historyPath,
  hostFailure,
  hostForceOffered,
  hostLabel,
  hostRef,
  hostRemoveQuestion,
  isLocalRow,
  lastCheckText,
  LOCAL_HOST,
  networkText,
  parseFrame,
  previewOffered,
  previewPath,
  previewUrl,
  parseTruncated,
  sessionActionPath,
  sessionCounts,
  sessionCountsText,
  sessionHref,
  sessionIdFromPath,
  sessionPath,
  skewNote,
  stateText,
  stoppedDetail,
  stoppedNotice,
  type Kept,
  streamPath,
  uptimeText,
  relativeTime,
  reachText,
  previewShown,
  type Change,
  type Frame,
  type SessionState,
  CI_WARNING,
  COMMIT_ASKED,
  COMMIT_LABEL,
  COMMIT_PROMPT,
  DIRTY_MERGE_REASON,
  NO_TARGET_REASON,
  NOTHING_COMMITTED,
  RESOLVE_ASKED,
  RESOLVE_LABEL,
  RESOLVE_PROMPT,
  RUNNING_MERGE_REASON,
  ciWarning,
  conflictLine,
  countsLine,
  countsText,
  diffPath,
  fileLine,
  mergeBlocked,
  mergedNotice,
  preselectedTarget,
  publishQuestion,
  publishVisible,
  publishedNotice,
  sheetFailure,
  statusWord,
  DELETING_NOTICE,
  ERROR_NOTICE,
  STARTING_NOTICE,
  STOPPED_NOTICE,
  drainText,
  paneText,
  STRATEGIES as STRATEGY_WORDS,
  targetOptions,
  type Changes,
} from "../src/transcript.ts";

// One delta, spelled the way the producer must spell it.
function delta(messageId: string, kind: "text" | "thinking", text: string): Frame {
  return { type: "delta", messageId, delta: kind, text };
}

// The single text a run of changes appended to one kind, so a test can assert the transcript's
// content without a DOM.
function appended(changes: Change[], messageId: string, kind: "text" | "thinking"): string {
  return changes
    .map((change) =>
      change.op === "delta" && change.messageId === messageId && change.delta === kind
        ? change.text
        : "",
    )
    .join("");
}

test("a delta frame is the pinned wire shape, and its kind names its output", () => {
  assert.deepEqual(
    parseFrame("message.delta", '{"message_id":"m1","kind":"text","text":"hi"}'),
    delta("m1", "text", "hi"),
  );
  assert.deepEqual(
    parseFrame("message.delta", '{"message_id":"m1","kind":"thinking","text":"hmm"}'),
    delta("m1", "thinking", "hmm"),
  );
});

test("a snapshot frame carries the whole message, and an absent channel is empty", () => {
  assert.deepEqual(
    parseFrame(
      "message.snapshot",
      '{"message_id":"m1","text":"done","thinking":"thought"}',
    ),
    { type: "snapshot", messageId: "m1", text: "done", thinking: "thought" },
  );
  // A text-only snapshot clears thinking that deltas had put on screen: replacement, not merge.
  assert.deepEqual(parseFrame("message.snapshot", '{"message_id":"m1","text":"done"}'), {
    type: "snapshot",
    messageId: "m1",
    text: "done",
    thinking: "",
  });
  // Neither kind named is an empty message, not a frame to drop: the producer said what the message
  // is, and the answer is "nothing" — which clears both nodes rather than leaving a stale half.
  assert.deepEqual(parseFrame("message.snapshot", '{"message_id":"m1"}'), {
    type: "snapshot",
    messageId: "m1",
    text: "",
    thinking: "",
  });
});

test("the turn boundary is its own frame and reads no payload", () => {
  assert.deepEqual(parseFrame("turn.start", "{}"), { type: "boundary", boundary: "start" });
  assert.deepEqual(parseFrame("turn.end", '{"reason":"settled"}'), {
    type: "boundary",
    boundary: "end",
  });
});

test("a frame this screen cannot render is dropped, not rendered blank", () => {
  for (const frame of [
    ["message.delta", "not json"],
    ["message.delta", "[]"],
    ["message.delta", "null"],
    ["message.delta", '"m1"'],
    ["message.delta", '{"kind":"text","text":"hi"}'],
    ["message.delta", '{"message_id":"","kind":"text","text":"hi"}'],
    ["message.delta", '{"message_id":"m1","kind":"tool","text":"hi"}'],
    ["message.delta", '{"message_id":"m1","kind":"text"}'],
    // A snapshot without an id names no block, which is the one field it cannot omit.
    ["message.snapshot", '{"text":"done"}'],
    // A tool call needs its own id, a `message.end` needs its usage, and a kind the page does not
    // render — a later story's — is ignored without a release, which is the point.
    ["tool.start", '{"message_id":"m1","name":"read_file"}'],
    ["tool.end", '{"tool_id":"","output":"x"}'],
    ["message.end", '{"message_id":"m1"}'],
    ["message.end", '{"message_id":"m1","usage":{"in":1}}'],
    ["message.end", '{"message_id":"m1","usage":[1,2]}'],
    ["usage", '{"in":1,"out":2}'],
    ["", ""],
  ] as const) {
    assert.equal(parseFrame(frame[0], frame[1]), null, `${frame[0]} ${frame[1]}`);
  }
});

test("a message's end carries its usage, keyed to the message it ends", () => {
  assert.deepEqual(
    parseFrame("message.end", '{"message_id":"m1","usage":{"in":1200,"out":340}}'),
    { type: "usage", messageId: "m1", input: 1200, output: 340 },
  );
  const transcript = new Transcript();
  transcript.apply(delta("m1", "text", "answered"));
  assert.deepEqual(
    transcript.apply({
      type: "usage",
      messageId: "m1",
      input: 1200,
      output: 340,
    }),
    [{ op: "usage", messageId: "m1", input: 1200, output: 340 }],
    "the usage names the message it belongs to and creates no block of its own",
  );
  assert.deepEqual(transcript.order(), ["m1"]);
  // A usage for a message never seen creates its block first, like a snapshot.
  const unseen = transcript.apply({ type: "usage", messageId: "m2", input: 1, output: 2 });
  assert.deepEqual(
    unseen.map((change) => change.op),
    ["message", "usage"],
  );
  assert.deepEqual(transcript.order(), ["m1", "m2"]);
});

test("a tool call is its own block, in its own order, never a message", () => {
  assert.deepEqual(
    parseFrame(
      "tool.start",
      '{"tool_id":"tool-1","name":"read_file","arguments":"src/main.ts"}',
    ),
    { type: "tool-start", toolId: "tool-1", name: "read_file", arguments: "src/main.ts" },
  );
  assert.deepEqual(
    parseFrame("tool.end", '{"tool_id":"tool-1","name":"read_file","output":"1  // The app"}'),
    {
      type: "tool-end",
      toolId: "tool-1",
      output: "1  // The app",
      // the three keys: a frame written without them (a durable log) parses with all three `null`.
      status: null,
      durationMs: null,
      outputRef: null,
      // the key: a frame written before it existed carries no pictures, which is the empty list.
      images: [],
    },
  );

  const transcript = new Transcript();
  const start = transcript.apply({
    type: "tool-start",
    toolId: "tool-1",
    name: "read_file",
    arguments: "src/main.ts",
  });
  assert.deepEqual(start, [
    { op: "tool", toolId: "tool-1" },
    { op: "tool-start", toolId: "tool-1", name: "read_file", arguments: "src/main.ts" },
  ]);
  // The second call interleaves with a message: two tool blocks keep their own order, and neither
  // is a message block.
  const second = transcript.apply({
    type: "tool-start",
    toolId: "tool-2",
    name: "grep",
    arguments: "turn",
  });
  assert.deepEqual(second.map((change) => change.op), ["tool", "tool-start"]);
  transcript.apply(delta("m1", "text", "read both"));
  const end = transcript.apply({
    type: "tool-end",
    toolId: "tool-1",
    output: "done",
    status: "ok",
    durationMs: 400,
    outputRef: "/api/sessions/0123456789abcdef/tool-output/tool-1",
    images: [],
  });
  assert.deepEqual(end, [
    {
      op: "tool-end",
      toolId: "tool-1",
      output: "done",
      status: "ok",
      durationMs: 400,
      outputRef: "/api/sessions/0123456789abcdef/tool-output/tool-1",
      images: [],
    },
  ]);
  assert.deepEqual(transcript.toolOrder(), ["tool-1", "tool-2"]);
  assert.deepEqual(transcript.order(), ["m1"], "a tool call is never a message block");
});

test("a tool.end without its tool.start creates the block first", () => {
  const transcript = new Transcript();
  const changes = transcript.apply({
    type: "tool-end",
    toolId: "tool-9",
    output: "the output",
    status: null,
    durationMs: null,
    outputRef: null,
    images: [],
  });
  assert.deepEqual(changes, [
    { op: "tool", toolId: "tool-9" },
    {
      op: "tool-end",
      toolId: "tool-9",
      output: "the output",
      status: null,
      durationMs: null,
      outputRef: null,
      images: [],
    },
  ]);
  assert.deepEqual(transcript.toolOrder(), ["tool-9"]);
  assert.deepEqual(transcript.order(), []);
});

test("two messages interleaved keep one block each, thinking apart from text", () => {
  const transcript = new Transcript();
  const first = transcript.apply(delta("a", "thinking", "let me "));
  const second = transcript.apply(delta("b", "text", "hello "));
  const third = transcript.apply(delta("a", "text", "look"));
  const fourth = transcript.apply(delta("b", "thinking", "hm"));
  assert.deepEqual(transcript.order(), ["a", "b"]);
  // The block is created once, before its first delta, and only for its own id.
  assert.deepEqual(first, [
    { op: "message", messageId: "a" },
    { op: "delta", messageId: "a", delta: "thinking", text: "let me " },
  ]);
  assert.deepEqual(second[0], { op: "message", messageId: "b" });
  assert.deepEqual(
    third,
    [{ op: "delta", messageId: "a", delta: "text", text: "look" }],
    "a seen id creates no second block",
  );
  assert.deepEqual(fourth, [{ op: "delta", messageId: "b", delta: "thinking", text: "hm" }]);
  assert.equal(appended([first[1], third[0]], "a", "text"), "look");
  assert.equal(appended([second[1], fourth[0]], "b", "thinking"), "hm");
});

test("a snapshot replaces by message id, safe after partial deltas", () => {
  const transcript = new Transcript();
  transcript.apply(delta("m1", "text", "half"));
  transcript.apply(delta("m1", "thinking", "thought"));
  const changes = transcript.apply({
    type: "snapshot",
    messageId: "m1",
    text: "the whole message",
    thinking: "",
  });
  assert.deepEqual(
    changes,
    [
      {
        op: "snapshot",
        messageId: "m1",
        text: "the whole message",
        thinking: "",
      },
    ],
    "one replacement, and no new block",
  );
  assert.deepEqual(transcript.order(), ["m1"]);
  // A snapshot of a message never seen creates the block first, then replaces it.
  const unseen = transcript.apply({
    type: "snapshot",
    messageId: "m2",
    text: "imported",
    thinking: "why",
  });
  assert.deepEqual(
    unseen.map((change) => change.op),
    ["message", "snapshot"],
  );
  assert.deepEqual(transcript.order(), ["m1", "m2"]);
});

test("a turn boundary is in order, and turn.start numbers the turn", () => {
  const transcript = new Transcript();
  const start = transcript.apply({ type: "boundary", boundary: "start" });
  transcript.apply(delta("m1", "text", "answer"));
  const end = transcript.apply({ type: "boundary", boundary: "end" });
  const second = transcript.apply({ type: "boundary", boundary: "start" });
  assert.deepEqual(start, [{ op: "boundary", boundary: "start", turn: 1 }]);
  assert.deepEqual(end, [{ op: "boundary", boundary: "end", turn: 1 }]);
  assert.deepEqual(second, [{ op: "boundary", boundary: "start", turn: 2 }]);
  assert.deepEqual(transcript.order(), ["m1"]);
});

test("a delta with no text changes nothing, but its block still exists", () => {
  const transcript = new Transcript();
  const changes = transcript.apply(delta("m1", "text", ""));
  assert.deepEqual(changes, [{ op: "message", messageId: "m1" }]);
  assert.deepEqual(transcript.order(), ["m1"]);
});

test("a row offers Resume in exactly the two states the transition table resumes from", () => {
  // The table has two `resume` rows — `stopped` and `error` — so those are the two states whose row carries the button,
  // and every other state either has a container already or has no way out at all.
  for (const state of ["stopped", "error"] as SessionState[]) {
    assert.equal(resumeOffered(state), true, state);
  }
  for (const state of ["starting", "idle", "running", "deleting"] as SessionState[]) {
    assert.equal(resumeOffered(state), false, state);
  }
});

test("a row's Resume button is named per row, and the trash's rule is its precedent", () => {
  // One button per row means ten buttons called "Resume" unless the name carries the row: a screen reader hears the id
  // and knows which session it is about, and the row the button sits on is the only place that id is on screen.
  assert.equal(resumeSessionLabel("0123456789abcdef"), "Resume session 0123456789abcdef");
  assert.notEqual(resumeSessionLabel("a"), resumeSessionLabel("b"));
  // What the button says is the word a thumb reads, and it is the word the accessible name starts with.
  assert.equal(RESUME_LABEL, "Resume");
  assert.ok(resumeSessionLabel("ab").startsWith(RESUME_LABEL));
});

test("the stream is the ADR-0014 path and no resume parameter is invented", () => {
  assert.equal(streamPath(LOCAL_HOST, "0123456789abcdef"), "/api/sessions/0123456789abcdef/events");
  assert.ok(
    !streamPath(LOCAL_HOST, "abc").includes("since="),
    "the browser sends Last-Event-ID, not the page",
  );
});

test("an evicted session's row says nothing was deleted", () => {
  // the reason word, and spec item 9's promise: the cap stops a session, it never removes one.
  const notice = stoppedNotice("evicted");
  assert.ok(notice !== null, "an evicted row said nothing");
  assert.match(notice, /nothing was deleted/);
  assert.match(notice, /resume/);
});

test("a session stopped for sitting idle says so, and says nothing was deleted", () => {
  // the reason word. The cap's sentence is wrong here — an idle stop did not run out of room —
  // but the promise is the same one, and spec item 9's "nothing is deleted" covers this stop too:
  // the worktree, the transcript and the row are all still there, and a resume continues the session.
  const notice = stoppedNotice("idle_stop");
  assert.ok(notice !== null, "an idle-stopped row said nothing");
  assert.match(notice, /nothing was deleted/);
  assert.match(notice, /resume/);
  assert.doesNotMatch(notice, /make room/, "an idle stop is not the cap's sentence");
  assert.notEqual(notice, stoppedNotice("evicted"), "two reasons, one sentence");
});

test("a session stopped by the disk cap says so, and promises the same nothing", () => {
  // the reason word, which is also the event's code (spec item 14). It is the third machine-written
  // reason, so it gets the third sentence: the cause differs from the other two (the worktree's size, not a
  // slot and not quiet), the promise does not, and the fix is the one an operator can actually take — clean
  // the worktree up — rather than "resume it" alone, which would trip the same cap again.
  const notice = stoppedNotice("disk_quota");
  assert.ok(notice !== null, "a quota-stopped row said nothing");
  assert.match(notice, /nothing was deleted/);
  assert.match(notice, /disk/, "the sentence does not say what it was for");
  assert.match(notice, /resume/);
  assert.notEqual(notice, stoppedNotice("evicted"), "two reasons, one sentence");
  assert.notEqual(notice, stoppedNotice("idle_stop"), "three reasons, one sentence");
  assert.equal(stoppedDetail("stopped", "disk_quota"), notice);
});

test("every other reason is the caller's to show, so no sentence is invented for it", () => {
  // The map is three words wide: a forced abort is not data loss and a delete's own reason must not be
  // softened, so both get `null` and the badge's `state · reason` stands alone.
  for (const reason of [
    null,
    "",
    "forced_abort",
    "deleted",
    "turn_timeout",
    "server_restart",
    // the clean exit: `stopped · pi_exit` is the whole message, and the badge already carries it.
    "pi_exit",
  ]) {
    assert.equal(stoppedNotice(reason), null, String(reason));
  }
});

// ---- the box a session with no terminal draws (ADR-0145) -------------------------------------
//
// Four states have no process behind them, so the emulator has nothing to render and the box says why in a sentence.
// The rule is one function over the row's own two facts plus the machine's drain, and these are its cases: one per
// state, the reasons inside `stopped` that earn a sentence of their own, and the two rules it borrows rather than
// respells — `resumeOffered` for the action and `drainText` for the machine's line.

test("a session being provisioned says so, and offers nothing to press", () => {
  // `starting` is the first of the four states with no process behind it: a create's container is not up and a
  // resume's is on its way. There is no action, because the transition table has no row out of `starting` a person can
  // take — the provisioner walks it to `idle` and the terminal appears.
  const text = paneText({ status: "starting", reason: null, draining: false });
  assert.equal(text.sentence, STARTING_NOTICE);
  assert.equal(text.resume, false, "a starting session was offered a resume it cannot take");
  assert.equal(text.detail, null);
});

test("a stopped session's box keeps the row's own sentence, and offers Resume", () => {
  // The three reasons the machine writes without being asked already have a sentence, and the screen shows the same
  // one the row does: an operator reads "nothing was deleted" in one spelling wherever they meet it, and the fix — make
  // room, sit idle less, clean the worktree up — is what differs between them.
  for (const reason of ["evicted", "idle_stop", "disk_quota"]) {
    const text = paneText({ status: "stopped", reason, draining: false });
    assert.equal(text.sentence, stoppedNotice(reason), reason);
    assert.equal(text.detail, null, `a stopped row's ${reason} is one line, not a tail`);
    assert.equal(text.resume, true, `${reason}: a stopped session's box lost the way back`);
  }
});

test("a stopped session with no sentence of its own still says what a stop kept", () => {
  // `stoppedNotice` is deliberately three words wide — a `pi_exit`, a forced abort, a drain that restarted the machine
  // and a stop with no reason at all are none of them a reassurance about data loss — so the box has a sentence of its
  // own for exactly those, and it claims only what a stop keeps: the worktree, the transcript and the row.
  for (const reason of [null, "pi_exit", "forced_abort", "server_restart", "turn_timeout"]) {
    const text = paneText({ status: "stopped", reason, draining: false });
    assert.equal(text.sentence, STOPPED_NOTICE, String(reason));
    assert.match(text.sentence as string, /kept/, "the generic sentence stopped promising what a stop keeps");
  }
});

test("a failed session's box carries the machine's reason whole, where the badge clips it", () => {
  // An `error` row's reason is the exit classifier's last few lines or the provisioning step that refused, so it is
  // several lines of the machine's own words rather than a badge's one. The badge keeps its clipped last line
  // (`stateText`), and this is the box's: the operator reads the whole tail once.
  const tail = "error: no turn will run\nstack: frame 3\nstack: frame 0";
  const text = paneText({ status: "error", reason: tail, draining: false });
  assert.equal(text.sentence, ERROR_NOTICE);
  assert.equal(text.detail, tail, "the box dropped lines the badge is the only thing clipping");
  assert.ok((text.detail as string).length > REASON_MAX, "the tail is longer than the badge's room");
  assert.equal(text.resume, true, "a failed session is one the table resumes from");
});

test("a session being deleted says so, and offers nothing", () => {
  // `deleting` is the fourth of the four, and it is the one state with no way back at all: the container, the worktree
  // and the row are going. A resume button here would be a request the table refuses.
  const text = paneText({ status: "deleting", reason: null, draining: false });
  assert.equal(text.sentence, DELETING_NOTICE);
  assert.equal(text.resume, false);
});

test("the two states a container is drawing in have no sentence at all", () => {
  // The rule's whole distinction is this pair: `idle` and `running` are the box's terminal, and a sentence over a
  // working agent is one to read past. Every other state says something, so no state is a blank box.
  for (const state of ["idle", "running"] as SessionState[]) {
    const text = paneText({ status: state, reason: null, draining: false });
    assert.equal(text.sentence, null, state);
    assert.equal(text.detail, null, state);
  }
  for (const state of ["starting", "stopped", "error", "deleting"] as SessionState[]) {
    assert.notEqual(paneText({ status: state, reason: null, draining: false }).sentence, null, state);
  }
});

test("the box's Resume is the row's rule, in all six states", () => {
  // One predicate decides both buttons: a state that gained or lost a `resume` row in the table would otherwise have a
  // row that offers the way back and a screen that does not.
  for (const state of ["starting", "idle", "running", "stopped", "error", "deleting"] as SessionState[]) {
    assert.equal(
      paneText({ status: state, reason: null, draining: false }).resume,
      resumeOffered(state),
      state,
    );
  }
});

test("a draining machine says so on a session's screen, in the Service screen's words", () => {
  // The drain is the machine's fact and not the session's, so it is drawn above the box whatever the state is — a
  // session that is still `idle` on a draining machine is about to stop under the operator. One sentence for both
  // screens: the Service screen draws `drainText`'s, and this is the same function's answer.
  const draining = paneText({ status: "running", reason: null, draining: true });
  assert.equal(draining.drain, drainText(true));
  assert.ok((draining.drain as string).includes("draining"), "the drain line does not say the machine is draining");
  // A machine taking work says nothing, and a running session is otherwise silent: no sentence, no action, no line.
  const taking = paneText({ status: "running", reason: null, draining: false });
  assert.equal(taking.drain, drainText(false));
  assert.equal(taking.drain, null, "a machine that is taking work was said to be draining");
});

test("a badge shows a one-word reason as it is", () => {
  // The five reason words the machine writes on its own, and the two a client request does. Nothing about a
  // single-line reason is the renderer's to change.
  for (const reason of ["evicted", "idle_stop", "disk_quota", "forced_abort", "deleted", "turn_timeout", "pi_exit"]) {
    assert.equal(stateText("stopped", reason), `stopped · ${reason}`);
  }
  assert.equal(stateText("idle", null), "idle", "a reasonless row is its state alone");
});

test("interrupted is a reason on an idle row, not a state and not a notice", () => {
  // a `kill -9` mid-turn comes back as an `idle` row whose reason says what happened to the turn.
  // The badge is the only place the operator learns it — so it has to render, and it must not borrow a
  // sentence from the two reasons that promise nothing was lost (`stoppedNotice` is for stopped rows, and
  // an interrupted turn is not a loss to explain but a fact to state).
  assert.equal(stateText("idle", "interrupted"), "idle · interrupted");
  assert.equal(stoppedNotice("interrupted"), null);
  for (const state of ["starting", "idle", "running", "stopped", "error", "deleting"] as const) {
    assert.notEqual(state, "interrupted" as never, "interrupted became a state");
  }
});

test("a badge shows a multi-line reason's last line, clipped", () => {
  // the unexpected exit is the first reason that is more than a sentence: the last few lines the
  // container printed, one per line. The badge has room for one of them, and the useful one is the last —
  // the error itself rather than the oldest line of the tail. `session.log` keeps all of it.
  const tail = "error: no turn will run\nstack: frame 3\nstack: frame 0";
  assert.equal(stateText("error", tail), "error · stack: frame 0");

  const long = "".padEnd(REASON_MAX + 20, "x");
  const clipped = stateText("error", long);
  assert.equal(clipped, `error · ${"x".repeat(REASON_MAX)}…`);
  assert.ok(clipped.length < long.length, "the badge clipped nothing");

  // Blank lines are not lines: a tail padded with them still shows its last real one.
  assert.equal(stateText("error", "boom\n\n  \n"), "error · boom");
});

test("the detail line says the same thing whether the row was drawn or turned", () => {
  // the lesson from the review: the span is written twice — by `sessionRow` when the list is
  // drawn, and by `applyStatus` when a `session.status` frame turns a live row into a stopped one,
  // which is how an eviction arrives while the operator watches. One function, so they cannot differ.
  assert.equal(stoppedDetail("stopped", "evicted"), stoppedNotice("evicted"));
  assert.notEqual(stoppedDetail("stopped", "evicted"), NO_DETAIL);
  assert.equal(stoppedDetail("stopped", "idle_stop"), stoppedNotice("idle_stop"));
  assert.notEqual(stoppedDetail("stopped", "idle_stop"), NO_DETAIL);

  // A stopped row whose reason earns no sentence keeps the dash, and so does every other state: the
  // span is only visible on a stopped row anyway, and a stale sentence under `running` would be a
  // claim about a session that is working.
  assert.equal(stoppedDetail("stopped", null), NO_DETAIL);
  assert.equal(stoppedDetail("stopped", "forced_abort"), NO_DETAIL);
  for (const state of ["starting", "idle", "running", "error", "deleting"] as SessionState[]) {
    assert.equal(stoppedDetail(state, "evicted"), NO_DETAIL, state);
  }
});

test("a stopped row counts the days it has left, in whole days, from the machine's window", () => {
  // spec item 15: the row carries `stopped_at`, the answer carries `stopped_ttl_days`, and the page
  // adds them. `now` is passed in so these are facts about the arithmetic and not about when the suite ran.
  const now = 1_700_000_000;
  // Just stopped: the whole window is left.
  assert.equal(expiryText(now, 7, now), "expires in 7 days");
  // Six days in: one day left, and it is not "in 1 days".
  assert.equal(expiryText(now - 6 * DAY, 7, now), "expires within a day");
  // A second further, and it is still one day: rounding *up* is what keeps a countdown from dropping a day the
  // moment a second passes.
  assert.equal(expiryText(now - 6 * DAY - 1, 7, now), "expires within a day");
  assert.equal(expiryText(now - 3 * DAY, 7, now), "expires in 4 days");
  // The cutoff itself, and a row the job has not reached yet: both are past the window, and neither is a claim
  // that anything was removed.
  assert.equal(expiryText(now - 7 * DAY, 7, now), "past its retention window");
  assert.equal(expiryText(now - 8 * DAY, 7, now), "past its retention window");
  // The window is the machine's, not a constant of the renderer.
  assert.equal(expiryText(now, 1, now), "expires within a day");
});

test("a row with no stop and a machine with no window say nothing at all", () => {
  // `stopped_at` is null in every state but `stopped`, so a row that never stopped has no countdown; and a
  // non-positive window is the config's `0` (which it refuses) reaching a defensive arm. Neither invents a
  // sentence — the span keeps its dash, which is the producer's answer and not this function's to make up.
  const now = 1_700_000_000;
  assert.equal(expiryText(null, 7, now), null);
  assert.equal(expiryText(now, 0, now), null);
  assert.equal(expiryText(now, -1, now), null);
  assert.equal(expiryText(now, Number.NaN, now), null);
});

test("the days-remaining sentence never claims the session will be deleted", () => {
  // The job snapshots first and skips a row whose snapshot fails, so a session can outlive its window with its
  // work intact. "expires" is what the answer can promise; "will be deleted" is a claim it cannot make.
  const now = 1_700_000_000;
  for (const stoppedAt of [now, now - 6 * DAY, now - 8 * DAY]) {
    const text = expiryText(stoppedAt, 7, now);
    assert.ok(text !== null);
    assert.doesNotMatch(text, /delet/i, text);
  }
});

test("the detail line carries the stop's sentence and the countdown, and only on a stopped row", () => {
  //  joins the two facts a stopped row has. One function, because the span is written by `sessionRow` and
  // by `applyStatus` — and a row that is not stopped shows neither.
  const idle = stoppedNotice("idle_stop");
  assert.ok(idle !== null);
  assert.equal(stoppedDetail("stopped", "idle_stop", "expires in 3 days"), `${idle} · expires in 3 days`);
  // A reason with no sentence still gets the countdown, and vice versa.
  assert.equal(stoppedDetail("stopped", null, "expires in 3 days"), "expires in 3 days");
  assert.equal(stoppedDetail("stopped", "forced_abort", "expires in 3 days"), "expires in 3 days");
  assert.equal(stoppedDetail("stopped", "evicted", null), stoppedDetail("stopped", "evicted"));
  // Neither fact: the dash.
  assert.equal(stoppedDetail("stopped", "forced_abort", null), NO_DETAIL);
  for (const state of ["starting", "idle", "running", "error", "deleting"] as SessionState[]) {
    assert.equal(stoppedDetail(state, "evicted", "expires in 3 days"), NO_DETAIL, state);
  }
});

test("the screen reads which machine's session it is from the address", () => {
  assert.deepEqual(sessionIdFromPath("/sessions/0123456789abcdef"), {
    host: LOCAL_HOST,
    id: "0123456789abcdef",
  });
  // The hub's own shape for another machine's session, which is the API's prefix one level out.
  assert.deepEqual(sessionIdFromPath("/hosts/workshop/sessions/0123456789abcdef"), {
    host: "workshop",
    id: "0123456789abcdef",
  });
  for (const path of [
    "/",
    "/sessions",
    "/sessions/",
    "/sessions/a/b",
    "/api/sessions/abc",
    "/hosts/workshop/sessions",
    "/hosts/workshop/sessions/",
    "/hosts//sessions/abc",
    "/hosts/workshop/sessions/abc/diff",
    "/computers",
    "",
  ]) {
    assert.equal(sessionIdFromPath(path), null, path);
  }
});

test("a steer is one block per frame, drawn once, and it is not a message", () => {
  // the frame: `turn.steer` with the operator's guidance. It carries no message id because it
  // has nothing a later frame would update, so the model does no bookkeeping for it at all.
  const frame = parseFrame("turn.steer", JSON.stringify({ text: "and the lexer too" }));
  assert.deepEqual(frame, { type: "steer", text: "and the lexer too" });

  const transcript = new Transcript();
  const first = transcript.apply(frame as Frame);
  assert.deepEqual(first, [{ op: "steer", text: "and the lexer too" }]);
  assert.deepEqual(transcript.apply(delta("m1", "text", "still working")), [
    { op: "message", messageId: "m1" },
    { op: "delta", messageId: "m1", delta: "text", text: "still working" },
  ]);
  // A second steer is a second block, and three steers are three: no id means no folding.
  transcript.apply({ type: "steer", text: "and the tests" });
  assert.deepEqual(transcript.apply({ type: "steer", text: "and the commit" }), [
    { op: "steer", text: "and the commit" },
  ]);
  // Steers are not messages, so the message order is untouched by them.
  assert.deepEqual(transcript.order(), ["m1"]);
  assert.deepEqual(transcript.toolOrder(), []);
});

test("a steer with no text is dropped, and a non-string text with it", () => {
  for (const payload of [JSON.stringify({}), JSON.stringify({ text: 7 }), JSON.stringify({ text: null })]) {
    assert.equal(parseFrame("turn.steer", payload), null, payload);
  }
  assert.equal(parseFrame("turn.steer", "not json"), null);
  assert.equal(parseFrame("turn.steer", "[]"), null);
});

test("a cancelled extension dialog is one block per frame, drawn once, and it is not a message", () => {
  // the frame: `turn.error` with the reason and the method an extension asked for. It has no message id
  // for a steer's reason — one frame, one block, nothing a later frame would update — so the model keeps no
  // bookkeeping for it and the block lands where in the turn it happened.
  const frame = parseFrame(
    "turn.error",
    JSON.stringify({
      reason: "an extension asked for select, and a session cannot answer a dialog, so it was cancelled",
      method: "select",
    }),
  );
  assert.deepEqual(frame, {
    type: "error",
    reason: "an extension asked for select, and a session cannot answer a dialog, so it was cancelled",
    method: "select",
  });

  const transcript = new Transcript();
  assert.deepEqual(transcript.apply(frame as Frame), [
    {
      op: "error",
      reason: "an extension asked for select, and a session cannot answer a dialog, so it was cancelled",
      method: "select",
    },
  ]);
  // It creates no message block and no tool block: a frame about what the turn could not do is not part of
  // either, and a turn that read one has no message to fold it into.
  assert.deepEqual(transcript.order(), []);
  assert.deepEqual(transcript.toolOrder(), []);
  // Two dialogs in one turn are two blocks, and the second does not overwrite the first.
  const second = {
    type: "error",
    reason: "an extension asked for confirm, and a session cannot answer a dialog, so it was cancelled",
    method: "confirm",
  } as const;
  assert.deepEqual(transcript.apply(second), [
    { op: "error", reason: second.reason, method: "confirm" },
  ]);
});

test("a turn error with no reason is dropped, and one that is not an object with it", () => {
  // The reason is the whole point of the frame: a block with a method and no sentence would be a heading with
  // nothing under it. A missing method is the empty string instead — the sentence carries the meaning.
  for (const payload of [
    JSON.stringify({}),
    JSON.stringify({ reason: "" }),
    JSON.stringify({ reason: 7 }),
    JSON.stringify({ reason: null, method: "select" }),
  ]) {
    assert.equal(parseFrame("turn.error", payload), null, payload);
  }
  assert.equal(parseFrame("turn.error", "not json"), null);
  assert.equal(parseFrame("turn.error", "[]"), null);
  assert.deepEqual(parseFrame("turn.error", JSON.stringify({ reason: "why" })), {
    type: "error",
    reason: "why",
    method: "",
  });
});

test("a machine policy's event is one block, and it is not a turn error", () => {
  // the frame: the `error` kind with the API's code and the sentence the server composed from the
  // measurement. It has no message id for a steer's reason — one frame, one block, nothing that continues it —
  // and it must not be mistaken for `turn.error`, which is about the agent failing at something the turn asked
  // for. The two are distinct frame kinds on purpose, so a client can render one without guessing at the other.
  const frame = parseFrame(
    "error",
    JSON.stringify({
      code: "disk_quota",
      message: "the session's worktree holds 15.0 GB, over the 10 GB soft cap",
      size_kib: 15728640,
      limit_gb: 10,
    }),
  );
  assert.deepEqual(frame, {
    type: "session-error",
    code: "disk_quota",
    message: "the session's worktree holds 15.0 GB, over the 10 GB soft cap",
  });
  // The two extra keys are the server's own record of the measurement; a screen shows the sentence, so they
  // are not carried into the frame at all.
  assert.deepEqual(
    Object.keys(frame as object).sort(),
    ["code", "message", "type"],
    "the frame carries what the block draws and nothing else",
  );

  const transcript = new Transcript();
  assert.deepEqual(transcript.apply(frame as Frame), [
    {
      op: "session-error",
      code: "disk_quota",
      message: "the session's worktree holds 15.0 GB, over the 10 GB soft cap",
    },
  ]);
  // No message block and no tool block: it is not part of a message, and a turn that was ended has nothing to
  // fold it into.
  assert.deepEqual(transcript.order(), []);
  assert.deepEqual(transcript.toolOrder(), []);
});

test("a machine policy's event with no code or no sentence is dropped", () => {
  // The code is what a client groups by and the sentence is what the operator reads; a frame missing either has
  // nothing to draw, so it is dropped like any other malformed frame rather than shown as a blank block.
  for (const payload of [
    JSON.stringify({}),
    JSON.stringify({ code: "disk_quota" }),
    JSON.stringify({ message: "it was too big" }),
    JSON.stringify({ code: "", message: "it was too big" }),
    JSON.stringify({ code: "disk_quota", message: "" }),
    JSON.stringify({ code: 7, message: "it was too big" }),
  ]) {
    assert.equal(parseFrame("error", payload), null, payload);
  }
  assert.equal(parseFrame("error", "not json"), null);
  assert.equal(parseFrame("error", "[]"), null);
});

test("10k deltas are 10k appends into one block, never a re-render", () => {
  const transcript = new Transcript();
  const piece = "0123456789";
  const total = 10_000;
  let appends = 0;
  let replacements = 0;
  let createdAt = 0;
  let written = "";
  for (let index = 0; index < total; index += 1) {
    const changes = transcript.apply(delta("m1", "text", piece));
    for (const change of changes) {
      if (change.op === "message") {
        createdAt += 1;
      } else if (change.op === "delta") {
        appends += 1;
        written += change.text;
      } else {
        replacements += 1;
      }
    }
  }
  assert.equal(createdAt, 1, "one message id is one block");
  assert.equal(appends, total, "one delta is one append");
  assert.equal(replacements, 0, "a delta never replaces what is already on screen");
  assert.equal(written, piece.repeat(total), "the appends reconstruct the message exactly");
  assert.deepEqual(transcript.order(), ["m1"]);
});

test("the budget's sentence needs a settled turn and no reported usage", () => {
  // Spec item 13's contingency, as a rule. Four cases, and the two that must stay silent are
  // the two a row's totals cannot tell apart: "no turn has run yet" and "the agent did report usage".
  assert.equal(
    budgetNotice({ settled: 0, usage: false }),
    null,
    "a session no turn has run in says nothing about usage",
  );
  assert.equal(
    budgetNotice({ settled: 1, usage: true }),
    null,
    "a session whose usage was reported says nothing",
  );
  assert.equal(budgetNotice({ settled: 2, usage: true }), null);
  assert.equal(
    budgetNotice({ settled: 1, usage: false }),
    "no usage reported — the token budget has nothing to count",
    "a settled turn that reported no usage is what the screen says so about",
  );
});

test("the budget's sentence is not one of the stopped row's sentences", () => {
  // Two vocabularies, one screen: `stoppedNotice` reassures about work that was preserved, and this
  // one is about a guard that cannot count. Sharing a word would conflate the two policies.
  const budget = budgetNotice({ settled: 1, usage: false });
  assert.notEqual(budget, stoppedNotice("evicted"));
  assert.notEqual(budget, stoppedNotice("idle_stop"));
  assert.notEqual(budget, stoppedNotice("forced_abort"));
});

test("the model counts settled turns and notices a usage frame", () => {
  // The two facts `budgetNotice` reads, folded from the stream: a `turn.start` is not a settle, a
  // `message.end` with counts is what "usage was reported" means, and a `message.end` without them
  // never becomes a frame at all.
  const transcript = new Transcript();
  assert.deepEqual(transcript.spend(), { settled: 0, usage: false });

  transcript.apply({ type: "boundary", boundary: "start" });
  assert.deepEqual(transcript.spend(), { settled: 0, usage: false }, "a turn that started has not settled");

  transcript.apply({ type: "usage", messageId: "m1", input: 1200, output: 340 });
  transcript.apply({ type: "boundary", boundary: "end" });
  assert.deepEqual(transcript.spend(), { settled: 1, usage: true });
  assert.equal(budgetNotice(transcript.spend()), null, "a turn that reported usage says nothing");

  const quiet = new Transcript();
  quiet.apply({ type: "boundary", boundary: "start" });
  quiet.apply({ type: "boundary", boundary: "end" });
  assert.deepEqual(quiet.spend(), { settled: 1, usage: false });
  assert.equal(budgetNotice(quiet.spend()), "no usage reported — the token budget has nothing to count");
});

test("a message.end with no usage is dropped, so it cannot claim a spend of zero", () => {
  // The parse rule the writer's tally and the screen share: no `usage` object is no frame, not a
  // frame of zeros. A screen that rendered `in 0 · out 0` would say the message was free.
  assert.equal(parseFrame("message.end", '{"message_id":"m1"}'), null);
  assert.equal(parseFrame("message.end", '{"message_id":"m1","usage":{}}'), null);
  assert.equal(parseFrame("message.end", '{"message_id":"m1","usage":{"in":"1","out":2}}'), null);
  // A count is a non-negative integer, the same rule the writer's tally applies in Rust: a
  // negative or fractional cost is not a cost, and rendering one would show a number the budget never
  // added.
  assert.equal(parseFrame("message.end", '{"message_id":"m1","usage":{"in":-5,"out":340}}'), null);
  assert.equal(parseFrame("message.end", '{"message_id":"m1","usage":{"in":1.5,"out":340}}'), null);
  assert.deepEqual(parseFrame("message.end", '{"message_id":"m1","usage":{"in":1200,"out":340}}'), {
    type: "usage",
    messageId: "m1",
    input: 1200,
    output: 340,
  });
});

test("a project's refusal is its sentence alone, and every other answer keeps its code", () => {
  // the project's refusals are about the project, and the story asks the page to explain them in
  // one sentence rather than to show a code the phone cannot act on. The codes are the contract and
  // the page still refuses to hide a *different* failure behind a sentence alone: a client that cannot
  // tell `bad_project` from silence would not know the request never reached a repository.
  const sentence = "the project's .git is not a directory, so it was refused";
  for (const code of [
    "git_not_directory",
    "submodules_present",
    "worktree_config_enabled",
    "unusable_image",
  ]) {
    assert.equal(createFailure(code, sentence), sentence, `${code} is a project refusal`);
  }
  assert.equal(createFailure("bad_project", sentence), `bad_project: ${sentence}`);
  assert.equal(createFailure("cap_reached", sentence), `cap_reached: ${sentence}`);
  assert.equal(createFailure("unreachable", "Request timed out"), "unreachable: Request timed out");
});

test("the project refusals are four codes, not one code and four sentences", () => {
  // The story's demo asks for a distinct code per hole, so the page's list is the check that they stay
  // apart: folding them into one code would make the list below a list of one. `unusable_image` is the
  // recipe's — its sentence names the file — and it arrives from the same create answer.
  assert.deepEqual(
    [...PROJECT_REFUSALS].sort(),
    [
      "git_not_directory",
      "submodules_present",
      "unusable_image",
      "worktree_config_enabled",
    ],
  );
});

test("a coalesced delta renders exactly like the deltas it replaced", () => {
  //  merges the deltas of one message and kind inside one commit into one row. The page must not be
  // able to tell: a delta is one appended text node, so one frame of the whole sentence and three frames of
  // its parts are the same block, the same order and the same text (ADR-0018).
  const many = new Transcript();
  const split = ["The shell is ", "the session screen ", "and the list."].flatMap((text) =>
    many.apply(delta("m1", "text", text)),
  );
  const one = new Transcript();
  const merged = one.apply(delta("m1", "text", "The shell is the session screen and the list."));

  assert.equal(appended(split, "m1", "text"), appended(merged, "m1", "text"));
  assert.deepEqual(many.order(), one.order(), "one message is one block either way");
  assert.equal(many.order().length, 1, "three deltas made more than one block");
});

test("the writer's merged payload is a frame the page parses", () => {
  // The seam between the two halves of "the transcript is identical": the coalescer re-serialises a merged
  // row's payload (`events::Delta`, field order `message_id`, `kind`, `text`), and this is that exact byte
  // shape going through the renderer's own parser. Without it, each half could be right and the pair wrong.
  const frame = parseFrame("message.delta", '{"message_id":"m1","kind":"text","text":"a b"}');
  assert.notEqual(frame, null, "the coalescer's payload is not a delta frame");
  const transcript = new Transcript();
  const changes = transcript.apply(frame as Frame);
  assert.equal(appended(changes, "m1", "text"), "a b");
  // And a thinking frame lands in its own node, never in the text one — the merge must not blur the two.
  const thinking = transcript.apply(delta("m1", "thinking", "hmm"));
  assert.equal(appended(thinking, "m1", "text"), "", "a thinking delta became text");
  assert.equal(appended(thinking, "m1", "thinking"), "hmm");
});

// A turn boundary's frame, which is what a turn number is derived from.
function boundary(kind: "start" | "end"): Frame {
  return { type: "boundary", boundary: kind };
}

// The turn number a boundary change names.
function turnOf(changes: Change[]): number {
  const change = changes[0];
  assert.ok(change !== undefined && change.op === "boundary", "the change is not a boundary");
  return change.turn;
}

test("a windowed transcript numbers its turns like a whole-log one", () => {
  // the page numbers a turn from the `turn.start` frames it has seen. A replay that starts at the
  // 50th most recent message has seen none of the turns before it, so without the frame's `turns_before`
  // the first turn on screen would be labelled "turn 1" while the log says turn 40.
  const whole = new Transcript();
  const wholeTurns = [1, 2, 3, 4].map(() => turnOf(whole.apply(boundary("start"))));

  const windowed = new Transcript();
  windowed.setTurnBase(3);
  const windowedTurns = [1, 2].map(() => turnOf(windowed.apply(boundary("start"))));

  assert.deepEqual(wholeTurns, [1, 2, 3, 4]);
  assert.deepEqual(
    windowedTurns,
    [4, 5],
    "a truncated replay renumbered its turns from one",
  );
});

test("a truncation frame names a cursor and how many turns it skipped", () => {
  assert.deepEqual(parseTruncated('{"before_seq":41,"turns_before":3}'), {
    beforeSeq: 41,
    turnsBefore: 3,
  });
  // A frame with no usable cursor has nothing to offer a page request, so it is dropped.
  for (const data of ["", "{}", '{"before_seq":0}', '{"before_seq":"41"}', "not json", "[]"]) {
    assert.equal(parseTruncated(data), null, `${data} was accepted as a cursor`);
  }
  // A missing turn count is 0, not a refusal: it is wrong about labels, not about content.
  assert.deepEqual(parseTruncated('{"before_seq":7}'), { beforeSeq: 7, turnsBefore: 0 });
});

test("a history path carries the cursor and the page size", () => {
  assert.equal(
    historyPath(LOCAL_HOST, "0123456789abcdef", 41),
    `/api/sessions/0123456789abcdef/events/history?before=41&limit=${HISTORY_PAGE_LIMIT}`,
  );
  // The page size the button sends is the server's own default, so the two cannot drift.
  assert.equal(HISTORY_PAGE_LIMIT, 200);
});

test("a page folded at its own turn base continues the live transcript's numbering", () => {
  // The two halves of "load earlier" meeting: the live model has already numbered its turns from the
  // truncation frame, and the page that is prepended to it must end where the live transcript begins.
  const live = new Transcript();
  live.setTurnBase(5);
  assert.equal(turnOf(live.apply(boundary("start"))), 6);

  const page = new Transcript();
  page.setTurnBase(3);
  const pageTurns = [1, 2].map(() => turnOf(page.apply(boundary("start"))));
  assert.deepEqual(pageTurns, [4, 5], "the page did not end where the live transcript began");
});

test("a tool.end carries the verdict, the duration and the output's own address", () => {
  // the three keys, and the two ways a frame can arrive without them: a row written before they
  // existed (a durable log) and a producer whose store refused the file.
  assert.deepEqual(
    parseFrame(
      "tool.end",
      '{"tool_id":"tool-1","name":"bash","output":"hello\\n","status":"error",' +
        '"duration_ms":1234,"output_ref":"/api/sessions/0123456789abcdef/tool-output/tool-1"}',
    ),
    {
      type: "tool-end",
      toolId: "tool-1",
      output: "hello\n",
      status: "error",
      durationMs: 1234,
      outputRef: "/api/sessions/0123456789abcdef/tool-output/tool-1",
      images: [],
    },
  );
  // A duration that is not a whole number of milliseconds is not a duration: both refusals are the same
  // rule the usage counts follow (`count`), so a `1.5` renders as "the log did not say" rather than "1.5s".
  const fractional = parseFrame(
    "tool.end",
    '{"tool_id":"tool-1","output":"x","status":"ok","duration_ms":1.5}',
  );
  assert.deepEqual(fractional, {
    type: "tool-end",
    toolId: "tool-1",
    output: "x",
    status: "ok",
    durationMs: null,
    outputRef: null,
    images: [],
  });
  // The change the DOM half applies, in one object: no second frame can update a tool block.
  const transcript = new Transcript();
  transcript.apply({
    type: "tool-start",
    toolId: "tool-1",
    name: "bash",
    arguments: "ls",
  });
  const [change] = transcript.apply({
    type: "tool-end",
    toolId: "tool-1",
    output: "preview",
    status: "ok",
    durationMs: 20,
    outputRef: "/api/sessions/0123456789abcdef/tool-output/tool-1",
    images: [],
  });
  assert.deepEqual(change, {
    op: "tool-end",
    toolId: "tool-1",
    output: "preview",
    status: "ok",
    durationMs: 20,
    outputRef: "/api/sessions/0123456789abcdef/tool-output/tool-1",
    images: [],
  });
});

test("a message.end that reports nothing is the same as one that reports no usage", () => {
  // ADR-0042's rule, on the client's side of the wire: the producer omits `usage` for a zero sum, so this
  // parse is what keeps a *durable* row written before the rule from hiding "no usage reported".
  assert.equal(
    parseFrame("message.end", '{"message_id":"m1","usage":{"in":0,"out":0}}'),
    null,
  );
  // A prompt served entirely from cache is a real cost, and one count of zero is not silence.
  assert.deepEqual(parseFrame("message.end", '{"message_id":"m1","usage":{"in":512,"out":0}}'), {
    type: "usage",
    messageId: "m1",
    input: 512,
    output: 0,
  });
  // And the sentence the screen draws for it: a turn settled and nothing was reported.
  assert.equal(budgetNotice({ settled: 1, usage: false }), "no usage reported — the token budget has nothing to count");
});

test("a tool.end names the pictures its result carried, and one it cannot link is dropped", () => {
  // the frame carries the block's index, pi's mime and the path that serves the bytes — never a byte of
  // the picture, for the reason a tool's output is a file (the log is replayed on every reconnect).
  const payload = JSON.stringify({
    tool_id: "call_1",
    name: "read",
    output: "Read image file [image/png][image]",
    status: "ok",
    duration_ms: 73,
    output_ref: "/api/sessions/s/tool-output/call_1",
    images: [
      { index: 1, mime: "image/png", output_ref: "/api/sessions/s/tool-image/call_1/1" },
      // No path: there is nothing to link, so it is dropped rather than drawn as a dead anchor.
      { index: 2, mime: "image/png" },
      // Not an object at all.
      "image",
      // No index: the pair the frame is keyed by is incomplete.
      { mime: "image/png", output_ref: "/api/sessions/s/tool-image/call_1/3" },
    ],
  });
  const frame = parseFrame("tool.end", payload);
  assert.deepEqual(frame, {
    type: "tool-end",
    toolId: "call_1",
    output: "Read image file [image/png][image]",
    status: "ok",
    durationMs: 73,
    outputRef: "/api/sessions/s/tool-output/call_1",
    images: [{ index: 1, mime: "image/png", outputRef: "/api/sessions/s/tool-image/call_1/1" }],
  });
  // The transcript hands the list to the page unchanged: a picture is nothing the model folds or counts.
  const transcript = new Transcript();
  transcript.apply({ type: "tool-start", toolId: "call_1", name: "read", arguments: "{}" });
  const changes = transcript.apply(frame as Frame);
  assert.deepEqual(changes, [
    {
      op: "tool-end",
      toolId: "call_1",
      output: "Read image file [image/png][image]",
      status: "ok",
      durationMs: 73,
      outputRef: "/api/sessions/s/tool-output/call_1",
      images: [{ index: 1, mime: "image/png", outputRef: "/api/sessions/s/tool-image/call_1/1" }],
    },
  ]);
  // And `images` being something other than a list is the empty list, not a crash: a frame is text off a wire.
  for (const wrong of [JSON.stringify({ tool_id: "call_1", images: {} }), JSON.stringify({ tool_id: "call_1", images: 7 })]) {
    const parsed = parseFrame("tool.end", wrong);
    assert.deepEqual((parsed as { images: unknown }).images, [], wrong);
  }
});

test("the Internet-access phrase is two words, and neither promises a route", () => {
  // spec item 2's checkbox is **topology**, so the page must not describe it as a setting with a direct
  // route behind it. The assertions are about what each case *claims*, because a phrase that read the same either
  // way would make the checkbox look inert — which is the bug the story is about.
  assert.equal(networkText(true), "internet on");
  assert.equal(networkText(false), "internet off");
  assert.notEqual(networkText(true), networkText(false));
  for (const phrase of [networkText(true), networkText(false)]) {
    // The feature's name is the checkbox's label, not the state's: "internet access" would not say which way it
    // is set, and it is not what the session screen's own span has ever said.
    assert.doesNotMatch(phrase, /access/i, phrase);
    // Nor a configuration: the environment is identical in both cases (ADR-0045), so naming one would be a lie
    // about the difference and would send an operator looking for something to change.
    assert.doesNotMatch(phrase, /HTTPS_PROXY|http_proxy|environment variable/i, phrase);
  }
});

// ---- the preview link --------------------------------------------------------------

// The session screen's link to what the agent built is the preview listener's own origin plus the path the
// listener parses. Two rules, because either half can be wrong on its own: the host segment (that is the
// listener's, not the page's) and which states offer a link at all.
test("a preview path spells the host segment the listener parses", () => {
  assert.equal(previewPath(LOCAL_HOST, "0123456789abcdef"), "/local/0123456789abcdef/");
  assert.equal(LOCAL_HOST, "local");
  assert.equal(previewPath(LOCAL_HOST, "0123456789abcdef").startsWith(`/${LOCAL_HOST}/`), true);
  // Another machine's preview: the first segment is the **row's** name, because the listener that serves it is
  // this machine's and it is the one that forwards (ADR-0076 D4).
  assert.equal(previewPath("workshop", "0123456789abcdef"), "/workshop/0123456789abcdef/");
});

test("a preview URL is the origin and the path, with one slash between them", () => {
  const id = "0123456789abcdef";
  for (const origin of ["https://machine.tailnet.ts.net:8444", "https://machine.tailnet.ts.net:8444/"]) {
    assert.equal(
      previewUrl(origin, LOCAL_HOST, id),
      `https://machine.tailnet.ts.net:8444/local/${id}/`,
      origin,
    );
  }
  assert.equal(
    previewUrl("http://localhost:8081", LOCAL_HOST, id),
    `http://localhost:8081/local/${id}/`,
  );
});

test("a preview is offered exactly by the states that have a container", () => {
  const offered: SessionState[] = ["starting", "running", "idle"];
  const hidden: SessionState[] = ["stopped", "error", "deleting"];
  for (const state of offered) {
    assert.equal(previewOffered(state), true, state);
  }
  for (const state of hidden) {
    assert.equal(previewOffered(state), false, state);
  }
});

// ---- what a delete keeps (spec item 9) ------------------------------------------------

// The session screen's sentence after a delete was accepted. The command comes from the answer, so these
// cases are about the three shapes the server can send and never about the command's spelling: a second
// spelling in the page is how the copy an operator taps stops being the command that works.
function kept(branch: string | null, wip: string | null): Kept {
  return {
    branch,
    wip,
    recovery: wip === null ? null : `git branch rescue ${wip}`,
  };
}

test("a delete that kept nothing says so", () => {
  assert.equal(deletedNotice(kept(null, null)), "deleted — nothing was kept");
});

test("a delete says an answer it could not get is not an empty one", () => {
  // `null` is the repository refusing to answer (a base commit a row does not have, a repository git cannot
  // read), and the page may not turn that into "nothing was kept" — a claim the server declined to make.
  const answer = deletedNotice(null);
  assert.equal(answer, "deleted");
  assert.doesNotMatch(answer, /nothing was kept/i, answer);
});

test("a kept branch is named, and a kept ref brings the command that recovers it", () => {
  const branch = "agent/0123456789abcdef";
  const wip = "refs/holosmith/wip/0123456789abcdef";
  const both = deletedNotice(kept(branch, wip));
  assert.match(both, /deleted/, both);
  assert.match(both, new RegExp(branch), both);
  assert.match(both, new RegExp(wip), both);
  assert.match(both, new RegExp(`git branch rescue ${wip}`), both);
  // The command is the answer's, character for character: the page adds no prefix and no punctuation.
  assert.equal(both.includes(kept(branch, wip).recovery as string), true, both);
});

test("a delete that kept only the ref still names the command, and one that kept only a branch does not", () => {
  const wip = "refs/holosmith/wip/0123456789abcdef";
  const refOnly = deletedNotice(kept(null, wip));
  assert.match(refOnly, new RegExp(`git branch rescue ${wip}`), refOnly);

  const branchOnly = deletedNotice(kept("agent/0123456789abcdef", null));
  assert.equal(branchOnly.includes("git branch rescue"), false, branchOnly);
  assert.equal(branchOnly.includes("nothing was kept"), false, branchOnly);
});

test("a delete's sentence is not a stop's", () => {
  // `stoppedNotice` promises "nothing was deleted", which a stop may and a delete may not. The two families
  // share no sentence, so a delete that kept something can never read like a reassurance.
  const deleteSentence = deletedNotice(kept("agent/0123456789abcdef", null));
  for (const reason of ["evicted", "idle_stop"]) {
    const stopSentence = stoppedNotice(reason) as string;
    assert.notEqual(deleteSentence, stopSentence, reason);
    assert.equal(deleteSentence.includes(stopSentence), false, reason);
  }
});

test("the refused-snapshot sentence offers a decision, not a query string", () => {
  // The envelope's own message names `?force=true`; on a phone the screen shows a button instead, so the
  // sentence the page puts beside it must not send the operator looking for a URL to edit.
  assert.match(UNSAVED_WORK_NOTICE, /could not be saved/, UNSAVED_WORK_NOTICE);
  assert.doesNotMatch(UNSAVED_WORK_NOTICE, /force|\?/, UNSAVED_WORK_NOTICE);
  assert.equal(FORCED_DELETE_LABEL, "Delete anyway");
});

// The confirmation in front of a row's delete (ADR-0133). The session screen no longer draws the affordance, so
// the question is what says a turn is about to stop — the row it is asked from can be `running`.
test("the delete question names the turn, the container, the worktree and the snapshot, in that order", () => {
  const at = (text: string): number => {
    const index = DELETE_QUESTION.indexOf(text);
    assert.ok(index >= 0, `the question does not name ${text}: ${DELETE_QUESTION}`);
    return index;
  };
  const turn = at("running turn");
  const container = at("container");
  const worktree = at("worktree");
  const snapshot = at("snapshotted");
  assert.ok(turn < container, DELETE_QUESTION);
  assert.ok(container < worktree, DELETE_QUESTION);
  assert.ok(worktree < snapshot, DELETE_QUESTION);
  // It is a question, and the delete is one request either way.
  assert.match(DELETE_QUESTION, /^Delete this session\?/, DELETE_QUESTION);
});

test("the two buttons are words, and the trash names the row it would delete", () => {
  assert.equal(DELETE_LABEL, "Delete");
  assert.equal(CANCEL_LABEL, "Cancel");
  // The forced request is the same dialog's second button, so the two danger words must stay distinguishable.
  assert.notEqual(FORCED_DELETE_LABEL, DELETE_LABEL);
  // A screen reader hears one button per row: the id is part of the accessible name, and "Delete session" is
  // what the shipped bundle is grepped for.
  const label = deleteSessionLabel("0123456789abcdef");
  assert.equal(label, "Delete session 0123456789abcdef");
  assert.match(label, /\b0123456789abcdef\b/, label);
});

// --- the Changes sheet's rules ----------------------------------------------------------
//
// The sheet is the first screen since phase 1 with rules of its own, and `npm test` is the only gate that can see
// them: no `case_*` may need a browser. Every assertion below is a sentence or a branch the screen shows.

// One changes answer, with the two shapes the tests below vary. Written as a function rather than a constant so a
// test that changes one field cannot be read by the next test.
function changes(overrides: Partial<Changes> = {}): Changes {
  return {
    branch: "agent/0123456789abcdef",
    base_commit: "0".repeat(40),
    head: "1".repeat(40),
    target: "main",
    ahead: 2,
    behind: 1,
    dirty: false,
    mergeable: true,
    mergeable_reason: null,
    files: [],
    touches_ci: false,
    choices: { targets: ["main"], remotes: [] },
    ...overrides,
  };
}

test("a file row names the path, the status as a word and both counts", () => {
  assert.equal(
    fileLine({ path: "src/a.txt", status: "A", additions: 3, deletions: 0 }),
    "src/a.txt · added · +3 −0",
  );
  assert.equal(
    fileLine({ path: "b.txt", status: "M", additions: 0, deletions: 7 }),
    "b.txt · modified · +0 −7",
  );
  assert.equal(fileLine({ path: "c.txt", status: "D", additions: 0, deletions: 2 }), "c.txt · deleted · +0 −2");
  // git's fourth one-letter status, which `--no-renames` can still emit: a mode change.
  assert.equal(fileLine({ path: "run.sh", status: "T", additions: 0, deletions: 0 }), "run.sh · type changed · +0 −0");
});

test("a binary file's counts are an em dash and never a zero", () => {
  // `null` is git's `-` in `--numstat`, and the whole point of the answer carrying `null` rather than `0`: a
  // binary file changed entirely, and "no lines changed" would be the opposite of the truth.
  assert.equal(countsText(null, null), `${NO_DETAIL} ${NO_DETAIL}`);
  assert.equal(fileLine({ path: "b/bin.dat", status: "M", additions: null, deletions: null }), "b/bin.dat · modified · — —");
  const line = fileLine({ path: "b/bin.dat", status: "A", additions: null, deletions: null });
  assert.ok(!line.includes("+0") && !line.includes("−0"), `a binary file claims a count: ${line}`);
});

test("a status letter with no word is shown rather than dropped", () => {
  // Four letters are the ones this build's flags emit; every other letter is git saying *something* changed, and a
  // blank cell would read as "unchanged". The map is not padded with words for letters nothing can produce.
  assert.equal(statusWord("X"), "X");
  assert.equal(statusWord("R"), "R");
  assert.equal(statusWord("M"), "modified");
});

test("the counts line says there is no target rather than counting behind it", () => {
  assert.equal(countsLine(changes({ ahead: 2, behind: 1, target: "main" })), "2 ahead · 1 behind main");
  // `behind: null` is the same fact as `target: null`, so the line must not print a zero for a branch that is not
  // there — the number would be a claim about nothing.
  const none = countsLine(changes({ ahead: 2, behind: null, target: null }));
  assert.equal(none, "2 ahead · no target");
  assert.ok(!none.includes("0 behind"), `a repository with no target counted a behind: ${none}`);
});

test("the CI warning is ADR-0066's one sentence, and only when the diff touches CI", () => {
  assert.equal(ciWarning(false), null);
  const warning = ciWarning(true);
  assert.equal(
    warning,
    "this branch changes CI configuration, so publishing it may run workflows in the remote repository",
  );
  // The sentence the confirm step shows is the same value, so nothing here can drift into a second spelling.
  assert.equal(warning, CI_WARNING);
});

test("a running turn blocks the merge before a dirty tree does", () => {
  // Both facts hold at once (a running agent usually has uncommitted work), and the one worth naming is the turn:
  // an agent that is working will commit. This is `http::merge`'s order too.
  const both = changes({ dirty: true });
  assert.equal(mergeBlocked("running", both), RUNNING_MERGE_REASON);
  assert.equal(mergeBlocked("idle", both), DIRTY_MERGE_REASON);
  // The two reasons are different sentences about different facts — a test that passed with one of them deleted
  // would be the "a sentence in two places" bug wearing a new name.
  assert.notEqual(RUNNING_MERGE_REASON, DIRTY_MERGE_REASON);
  assert.ok(RUNNING_MERGE_REASON.includes("turn"), RUNNING_MERGE_REASON);
  assert.ok(DIRTY_MERGE_REASON.includes("uncommitted"), DIRTY_MERGE_REASON);
});

test("a repository with no target is blocked by the server's own sentence", () => {
  // The read already explains it (`mergeable_reason`), so the client renders it rather than writing a second
  // spelling of the configured list.
  const reason = "this project has none of the configured merge targets (main, master), so there is nothing to merge into";
  const none = changes({ target: null, behind: null, mergeable: null, mergeable_reason: reason });
  assert.equal(mergeBlocked("idle", none), reason);
  // A reason the server did not send still says something rather than disabling a button in silence.
  assert.equal(mergeBlocked("idle", changes({ target: null, mergeable_reason: null })), NO_TARGET_REASON);
});

test("a merge is blocked by running, and by nothing else a row can be", () => {
  // `409 session_running` is the only state refusal the route has (ADR-0065 D2): a `stopped` or `error` row is the
  // session an operator most wants to merge, so an `!== idle` guard here would disable the button for four of the
  // five states and this test is what would go red.
  const clean = changes();
  for (const state of ["idle", "stopped", "error", "starting"] as const) {
    assert.equal(mergeBlocked(state, clean), null, `${state} was blocked`);
  }
  assert.equal(mergeBlocked("running", clean), RUNNING_MERGE_REASON);
  assert.equal(mergeBlocked("deleting", clean), null);
  // Before the first answer there is no reason to give: the sheet is loading.
  assert.equal(mergeBlocked("idle", null), null);
});

test("the target picker offers the existing targets and preselects the answer's own", () => {
  const two = changes({ target: "develop", choices: { targets: ["develop", "main"], remotes: [] } });
  assert.deepEqual(targetOptions(two), ["develop", "main"]);
  assert.equal(preselectedTarget(two), "develop");
  // An answer with a target but no list (a shape the server does not send) still offers the one it measured.
  const bare = changes({ target: "main", choices: { targets: [], remotes: [] } });
  assert.deepEqual(targetOptions(bare), ["main"]);
  assert.equal(preselectedTarget(bare), "main");
  // No target and no list: nothing to pick, and the merge is blocked by the read's own sentence.
  const none = changes({ target: null, choices: { targets: [], remotes: [] } });
  assert.deepEqual(targetOptions(none), []);
  assert.equal(preselectedTarget(none), null);
});

test("the publish button exists exactly when a remote is configured", () => {
  assert.equal(publishVisible(changes({ choices: { targets: ["main"], remotes: [] } })), false);
  assert.equal(publishVisible(changes({ choices: { targets: ["main"], remotes: ["origin"] } })), true);
  // Not "a server is there", not "a session is idle": nothing has been read yet, so there is nothing to show.
  assert.equal(publishVisible(null), false);
});

test("the publish confirm names the branch and the remote and promises no force", () => {
  const question = publishQuestion("agent/0123456789abcdef", "origin", false);
  assert.ok(question.includes("agent/0123456789abcdef"), question);
  assert.ok(question.includes("origin"), question);
  // Spec item 12: the push is never forced. The confirm step is where the operator is told what they are agreeing
  // to, so the promise has to be in it.
  assert.ok(question.includes("never") || question.includes("nothing is forced"), question);
});

test("the CI warning is inside the publish confirm, not only above the list", () => {
  // Item 12: "`touches_ci` is true … and the UI shows a warning **before confirm**". A warning above the file list
  // is before the *button*; the confirm step is the paragraph the operator reads as they tap, so the sentence goes
  // in it — and this is the test that goes red if the flag stops being passed.
  const question = publishQuestion("agent/0123456789abcdef", "origin", true);
  // Its own line, not a second clause glued to the ask.
  assert.deepEqual(question.split("\n"), [
    "publish agent/0123456789abcdef to origin? this machine's own git credentials do the push, and nothing is forced",
    CI_WARNING,
  ]);
  assert.ok(!publishQuestion("agent/0123456789abcdef", "origin", false).includes(CI_WARNING));
});

test("the strategy picker defaults to ff-only, and its words are the contract's", () => {
  // `strategy.value = STRATEGIES[0]` is the preselection the acceptance names, and it is only right while
  // `ff-only` is first — reordering the array would make every merge a `merge` commit and nothing else would notice.
  assert.equal(STRATEGY_WORDS[0], "ff-only");
  assert.deepEqual([...STRATEGY_WORDS], ["ff-only", "merge", "squash"]);
});

test("the sheet's two prompt notices and its empty list are sentences with tests", () => {
  // Every sentence the sheet shows is a rule in this file (D2), including the three that used to be literals in
  // `main.ts`: a notice after each prompt, and the line an empty `files[]` shows.
  assert.ok(COMMIT_ASKED.includes("commit"), COMMIT_ASKED);
  assert.ok(COMMIT_ASKED.includes("turn"), COMMIT_ASKED);
  assert.ok(RESOLVE_ASKED.includes("conflicts"), RESOLVE_ASKED);
  assert.notEqual(COMMIT_ASKED, RESOLVE_ASKED);
  // Both name the retry, because the Merge button is disabled by the `running` row the 202 produced.
  assert.ok(COMMIT_ASKED.includes("merge again") && RESOLVE_ASKED.includes("merge again"));
  assert.ok(NOTHING_COMMITTED.includes("committed"), NOTHING_COMMITTED);
  // The empty-list line is not an error: an empty branch is a state, and the merge of it is a no-op.
  assert.ok(!NOTHING_COMMITTED.includes("error"));
});

test("a conflict names its paths, and an empty list says git named none", () => {
  assert.equal(conflictLine(null), null);
  assert.equal(conflictLine(["a.txt"]), "conflicting: a.txt");
  assert.equal(conflictLine(["a.txt", "src/b.txt"]), "conflicting: a.txt, src/b.txt");
  const none = conflictLine([]);
  assert.ok(none !== null && none.includes("no path"), `${none}`);
  // The two shapes are different sentences: "git named none" is not "no list came back".
  assert.notEqual(conflictLine([]), conflictLine(null));
});

test("the two prompts are the sentences the ADRs fixed, and they are not each other", () => {
  // ADR-0065 D4 named the commit prompt when it built `409 dirty_worktree`; the shortcut sends that sentence, so a
  // third spelling is exactly what this test forbids.
  assert.equal(
    COMMIT_PROMPT,
    "Commit every change in the working tree, with a message that describes it, and tell me the commit's hash.",
  );
  // ADR-0064 D10 left the Resolve affordance; item 12 says what it does, and the prompt says the same.
  assert.ok(RESOLVE_PROMPT.includes("conflicts"), RESOLVE_PROMPT);
  assert.ok(RESOLVE_PROMPT.includes("commit"), RESOLVE_PROMPT);
  assert.notEqual(COMMIT_PROMPT, RESOLVE_PROMPT);
  assert.notEqual(COMMIT_LABEL, RESOLVE_LABEL);
});

test("a merge names the target, the strategy and an abbreviated commit", () => {
  const merged = { merged_commit: "0123456789abcdef0123456789abcdef01234567", target: "main", strategy: "ff-only" };
  assert.equal(mergedNotice(merged), "merged into main by ff-only: 0123456789ab");
  // The strategy is the answer's word, not the request's: the route answers what it did.
  assert.ok(mergedNotice({ ...merged, strategy: "squash" }).includes("by squash"));
});

test("a publish names the branch, the remote and the commit", () => {
  const published = { remote: "origin", branch: "agent/0123456789abcdef", commit: "fedcba9876543210fedcba9876543210fedcba98" };
  assert.equal(publishedNotice(published), "pushed agent/0123456789abcdef to origin at fedcba987654");
});

test("a file path is encoded once, so a name with a space or a query character survives", () => {
  assert.equal(
    diffPath(LOCAL_HOST, "0123456789abcdef", "src/a.txt"),
    "/api/sessions/0123456789abcdef/changes/diff?path=src%2Fa.txt",
  );
  // A `#` that reached the server unencoded would end the path at the fragment; a `?` would start a query.
  const odd = diffPath(LOCAL_HOST, "0123456789abcdef", "a b?c#d&e.txt");
  assert.ok(odd.endsWith("path=a%20b%3Fc%23d%26e.txt"), odd);
  // The id is encoded too, because a route segment is not a place to trust the alphabet.
  assert.ok(
    diffPath(LOCAL_HOST, "a/b", "x").startsWith("/api/sessions/a%2Fb/"),
    diffPath(LOCAL_HOST, "a/b", "x"),
  );
});

test("a sheet's failure is the envelope's code and message, even for a project refusal", () => {
  // `createFailure` drops the prefix for the create's three project codes; no route this sheet calls answers one,
  // so the sheet keeps the shape every other failure on the page has.
  assert.equal(sheetFailure("not_found", "no such file"), "not_found: no such file");
  assert.equal(sheetFailure("dirty_worktree", "the session has uncommitted work"), "dirty_worktree: the session has uncommitted work");
  assert.notEqual(sheetFailure("git_not_directory", "x"), createFailure("git_not_directory", "x"));
});

// ---- the machine a request is for (ADR-0076) -----------------------------------------
//
// A hub serves one page and every machine's data, so every path the page spells takes the host it is for. These
// are the rules `main.ts` cannot get wrong silently: a path with the wrong prefix is a 404 on a machine that never
// had the session, and an un-re-rooted `output_ref` is the same 404 one click deeper.

test("an API path is this machine's, or the hub's forwarding prefix", () => {
  assert.equal(apiPath(LOCAL_HOST, "sessions/abc"), "/api/sessions/abc");
  assert.equal(apiPath("workshop", "sessions/abc"), "/api/hosts/workshop/sessions/abc");
  // A leading slash is the same path: one rule, so a caller cannot make a doubled separator.
  assert.equal(apiPath("workshop", "/sessions/abc"), "/api/hosts/workshop/sessions/abc");
  // The registry is **each machine's own** and is never forwarded (ADR-0074), so this is the only route the page
  // spells for the machine that serves it.
  assert.equal(apiPath(LOCAL_HOST, "hosts"), "/api/hosts");
  assert.equal(apiPath(LOCAL_HOST, "health"), "/api/health");
});

test("one session's routes are spelled once, for the machine that owns it", () => {
  const id = "0123456789abcdef";
  assert.equal(sessionPath(LOCAL_HOST, id), `/api/sessions/${id}`);
  assert.equal(sessionPath("workshop", id), `/api/hosts/workshop/sessions/${id}`);
  assert.equal(streamPath("workshop", id), `/api/hosts/workshop/sessions/${id}/events`);
  assert.equal(
    historyPath("workshop", id, 41),
    `/api/hosts/workshop/sessions/${id}/events/history?before=41&limit=${HISTORY_PAGE_LIMIT}`,
  );
});

test("a path the server computed is re-rooted at the machine that wrote it", () => {
  const ref = "/api/sessions/0123456789abcdef/tool-output/tool-1";
  // This machine's own: byte for byte, because that is the path the server already made.
  assert.equal(hostRef(LOCAL_HOST, ref), ref);
  assert.equal(
    hostRef("workshop", ref),
    "/api/hosts/workshop/sessions/0123456789abcdef/tool-output/tool-1",
  );
  // Something that is not an `/api/` path is not a reference this page can re-root, and guessing would invent a
  // route: it is left alone.
  assert.equal(hostRef("workshop", "https://example.invalid/x"), "https://example.invalid/x");
});

test("a session's page names its machine, and the address reads back", () => {
  const id = "0123456789abcdef";
  assert.equal(sessionHref(LOCAL_HOST, id), `/sessions/${id}`);
  assert.equal(sessionHref("workshop", id), `/hosts/workshop/sessions/${id}`);
  // The pair round-trips, which is what makes a reload land on the same machine's transcript.
  for (const host of [LOCAL_HOST, "workshop"]) {
    assert.deepEqual(sessionIdFromPath(sessionHref(host, id)), { host, id });
  }
});

test("the two counts are live work and everything else, and they add up", () => {
  const rows: { status: SessionState }[] = [
    { status: "starting" },
    { status: "running" },
    { status: "idle" },
    { status: "stopped" },
    { status: "error" },
    { status: "deleting" },
  ];
  assert.deepEqual(sessionCounts(rows), { live: 3, stopped: 3 });
  // The rule that makes the card's arithmetic the operator's: the two numbers are the machine's row count.
  for (const row of rows) {
    const counts = sessionCounts([row]);
    assert.equal(counts.live + counts.stopped, 1, row.status);
  }
  assert.deepEqual(sessionCounts([]), { live: 0, stopped: 0 });
  // `live` is the three states a container can be in, and that set is the one the row's stream reads too.
  assert.deepEqual([...LIVE_STATES].sort(), ["idle", "running", "starting"]);
  assert.equal(sessionCountsText({ live: 2, stopped: 0 }), "2 live · 0 stopped");
  assert.equal(sessionCountsText({ live: 0, stopped: 1 }), "0 live · 1 stopped");
  // A count nothing measured is not a zero.
  assert.notEqual(COUNTS_UNKNOWN, "0");
});

test("a version skew is one sentence, and the same version is no sentence", () => {
  assert.equal(skewNote("0.1.0", "0.1.0"), null);
  const note = skewNote("0.0.1", "0.1.0");
  assert.ok(note !== null);
  // Both versions are in it: an operator has to be able to say which machine is behind.
  assert.ok(note.includes("0.0.1"), note);
  assert.ok(note.includes("0.1.0"), note);
  // It is about the API, not about a machine being wrong: the acceptance says skew "affects which API a call can
  // use", and 404 is what a call the older build does not know answers.
  assert.ok(note.includes("404"), note);
});

test("a machine's reach is as old as the last check, and says so", () => {
  assert.equal(reachText("reachable"), "reachable at the last check");
  assert.equal(reachText("unreachable"), "unreachable at the last check");
  // Any other word is not a pass: the column holds two words and a third is a corrupt row, which reads as not
  // reachable rather than as reachable.
  assert.equal(reachText("something else"), "unreachable at the last check");
  const now = 1_700_000_000;
  assert.equal(lastCheckText(now - 120, now), "checked 2 min ago");
  assert.equal(lastCheckText(0, now), NEVER_CHECKED);
  assert.equal(lastCheckText(now, now), "checked just now");
});

test("relative time is coarse, and it reads a time it is given", () => {
  const now = 1_700_000_000;
  assert.equal(relativeTime(now, now), "just now");
  assert.equal(relativeTime(now - 59, now), "just now");
  assert.equal(relativeTime(now - 60, now), "1 min ago");
  assert.equal(relativeTime(now - 3599, now), "59 min ago");
  assert.equal(relativeTime(now - 3600, now), "1 h ago");
  assert.equal(relativeTime(now - 2 * DAY, now), "2 d ago");
});

test("uptime reads as hours and minutes", () => {
  assert.equal(uptimeText(0), "up 0m");
  assert.equal(uptimeText(90), "up 1m");
  assert.equal(uptimeText(3600), "up 1h 0m");
  assert.equal(uptimeText(3660), "up 1h 1m");
});

test("a registration's refusal is the API's sentence, not a code in front of it", () => {
  for (const code of HOST_REFUSALS) {
    assert.equal(hostFailure(code, "the sentence"), "the sentence", code);
  }
  // Every other code keeps its word: it names something the operator cannot see in the form.
  assert.equal(hostFailure("upstream_unreachable", "went away"), "upstream_unreachable: went away");
  assert.equal(hostFailure("bad_body", "no"), "bad_body: no");
  // The three the acceptance names, spelled the way `http::error` spells them (ADR-0073).
  assert.deepEqual([...HOST_REFUSALS], ["bad_host_name", "bad_host_url", "not_holosmith"]);
});

test("only a busy row earns the forced retry", () => {
  assert.equal(hostForceOffered("host_busy"), true);
  for (const code of ["not_found", "bad_host_url", "internal", "upstream_unreachable"]) {
    assert.equal(hostForceOffered(code), false, code);
  }
  // The label is the operator's word for "yes, I know", and it is not the plain Delete's.
  assert.notEqual(HOST_FORCE_LABEL, "Remove");
});

test("which roles forward, and therefore which offer a remote preview", () => {
  assert.equal(forwards("hub"), true);
  assert.equal(forwards("both"), true);
  assert.equal(forwards("server"), false);
  for (const state of ["starting", "idle", "running"] as SessionState[]) {
    assert.equal(previewShown(state, LOCAL_HOST, "server"), true, state);
    assert.equal(previewShown(state, "workshop", "server"), false, state);
    assert.equal(previewShown(state, "workshop", "hub"), true, state);
  }
  for (const state of ["stopped", "error", "deleting"] as SessionState[]) {
    assert.equal(previewShown(state, LOCAL_HOST, "hub"), false, state);
  }
});

test("a hub-only machine offers no new-session affordance for itself", () => {
  assert.equal(createOffered("hub"), false);
  assert.equal(createOffered("server"), true);
  assert.equal(createOffered("both"), true);
});

test("a registry row naming this machine is this machine", () => {
  assert.equal(isLocalRow("http://localhost:8080", "http://localhost:8080"), true);
  // One trailing slash is a spelling, not a machine.
  assert.equal(isLocalRow("http://localhost:8080/", "http://localhost:8080"), true);
  assert.equal(isLocalRow("http://localhost:8080", "http://127.0.0.1:8080"), false);
  assert.equal(isLocalRow("https://workshop.tail1a2b.ts.net", "http://localhost:8080"), false);
});

test("this machine's host name is labelled as the page's own", () => {
  assert.notEqual(hostLabel(LOCAL_HOST), hostLabel("workshop"));
  assert.ok(hostLabel(LOCAL_HOST).includes(LOCAL_HOST));
  assert.ok(hostLabel(LOCAL_HOST).includes("this machine"));
  assert.equal(hostLabel("workshop"), "workshop");
});

test("a machine that forwards nothing says so, and a forwarding one has nothing to say", () => {
  assert.equal(forwards("server"), false);
  const note = forwardingNote("server") ?? "";
  // It names the role, because "why is this empty" is the question the sentence answers, and it says what the limit
  // is rather than apologising for it.
  assert.ok(note.includes("server"), note);
  assert.ok(note.includes("forwards nothing"), note);
  assert.equal(forwardingNote("hub"), null);
  assert.equal(forwardingNote("both"), null);
  // The waiting word is not a sentence about a machine: nothing is known yet, and a zero would be a claim.
  assert.notEqual(GROUP_WAITING, "");
});

test("the Computers screen's own words are rules too", () => {
  assert.ok(COMPUTERS_INTRO.includes("A session lives on exactly one of them."), COMPUTERS_INTRO);
  // The question names the machine, and it says the one thing an operator has to know: a row is not a machine.
  const question = hostRemoveQuestion("workshop");
  assert.ok(question.startsWith("Remove workshop?"), question);
  assert.ok(question.includes("the machine itself is not changed"), question);
  assert.notEqual(hostRemoveQuestion("workshop"), hostRemoveQuestion("attic"));
  assert.equal(HOST_REMOVE_LABEL, "Remove");
  assert.equal(HOST_ADD_LABEL, "Add machine");
});

test("a session's action is spelled on the machine that owns it", () => {
  const id = "0123456789abcdef";
  assert.equal(sessionActionPath(LOCAL_HOST, id, "prompt"), `/api/sessions/${id}/prompt`);
  assert.equal(
    sessionActionPath("workshop", id, "merge"),
    `/api/hosts/workshop/sessions/${id}/merge`,
  );
  // Every action is one shape, so the six callers cannot disagree about the separator.
  for (const action of ["prompt", "abort", "steer", "resume", "changes", "merge", "publish"]) {
    assert.equal(
      sessionActionPath("workshop", id, action),
      `${sessionPath("workshop", id)}/${action}`,
      action,
    );
  }
});

// ---- the machine a create names -----------------------------------------------------------

test("a create may name this machine or a reachable peer, and nothing else", () => {
  const origin = "https://hub.tail.ts.net";
  const rows = [
    { name: "workshop", reach: "reachable", url: "https://workshop.tail.ts.net" },
    { name: "attic", reach: "unreachable", url: "https://attic.tail.ts.net" },
    { name: "build-box", reach: "reachable", url: "https://build.tail.ts.net" },
  ];
  // This machine first on a `both` machine — it is the one a single-machine deployment uses — then the registry's own
  // order.
  assert.deepEqual(createTargets("both", rows, origin), [LOCAL_HOST, "workshop", "build-box"]);
  // A hub runs no sessions of its own, so its own path is not offered (it answers `403 sessions_disabled`).
  assert.deepEqual(createTargets("hub", rows, origin), ["workshop", "build-box"]);
  // An unreachable machine is not offered at all: the create would be the hop's own refusal, and a choice whose
  // only answer is a sentence is the control `createOffered` exists to withhold.
  assert.ok(!createTargets("both", rows, origin).includes("attic"));
  // A `server` forwards nothing — its own `/api/hosts/<name>/…` is its `404 not_found` (`forwardingNote`'s rule) — so
  // it offers no peer at all, only this machine.
  assert.deepEqual(createTargets("server", rows, origin), [LOCAL_HOST]);
  assert.deepEqual(createTargets("both", [], origin), [LOCAL_HOST]);
  assert.deepEqual(createTargets("hub", [], origin), []);
  // A registry row that said `reachable` in some other spelling is not a machine this page will post to.
  assert.deepEqual(createTargets("hub", [{ name: "odd", reach: "Reachable", url: "" }], origin), []);
  // And a row that *is* this machine is not a peer: a hub whose seed names itself would otherwise be offered twice.
  assert.deepEqual(
    createTargets("hub", [{ name: "hubrow", reach: "reachable", url: origin }], origin),
    [],
  );
});

test("the button says which machine before the click, and a hub with nothing to offer says why", () => {
  assert.equal(startLabel(LOCAL_HOST), "Start session on local · this machine");
  assert.equal(startLabel("workshop"), "Start session on workshop");
  assert.match(NO_CREATE_TARGET, /no machine is reachable/);
});

// ---- the model a create starts from -------------------------------------------------------

test("the model field starts at a provider this machine has a key for", () => {
  const defaultProvider = "opencode-go";
  // The fresh machine the story is about: one key, and it is the default provider's. The literal is the assertion —
  // interpolating the constant would pass even if the constant named a model nothing in this build replays.
  assert.equal(
    modelPrefill({ providers: [defaultProvider], default_provider: defaultProvider }),
    "opencode-go/deepseek-v4.1-flash",
  );
  assert.equal(DEFAULT_MODEL, "deepseek-v4.1-flash");
  // The default provider wins even when another key sorts (or is listed) before it: this is the machine's own
  // first row, not the list's first element.
  assert.equal(
    modelPrefill({ providers: ["anthropic", defaultProvider], default_provider: defaultProvider }),
    "opencode-go/deepseek-v4.1-flash",
  );
  // A machine with a key for something else starts at the first provider it does have — the list is in table order,
  // so that choice is the same on every load — and still names it. That pair is an **example the operator edits**:
  // nothing here can know another provider's catalog, and `claude-haiku-5-5` was measured on the default provider,
  // not on this one, so the fallback keeps the tail of that measured pair. The qualified form is still the one to
  // start from, because a bare id is the ambiguity this prefill exists to remove.
  assert.equal(
    modelPrefill({ providers: ["anthropic", "openai"], default_provider: defaultProvider }),
    "anthropic/claude-haiku-5-5",
  );
  assert.equal(FALLBACK_MODEL, "claude-haiku-5-5");
  // No key at all: the field and the sentence below it name the same provider, so `key set` is the command that makes
  // the value the operator is looking at real.
  assert.equal(
    modelPrefill({ providers: [], default_provider: defaultProvider }),
    "opencode-go/deepseek-v4.1-flash",
  );
  // Always `provider/model`: a bare id is the shape pi answers with `ambiguous` when several providers have a key.
  for (const keys of [
    { providers: [], default_provider: defaultProvider },
    { providers: [defaultProvider], default_provider: defaultProvider },
  ]) {
    assert.equal(modelPrefill(keys).split("/")[0], keys.providers[0] ?? keys.default_provider);
  }
});

test("a machine with no provider key is told which command stores one", () => {
  const notice = noKeyNotice({ providers: [], default_provider: "opencode-go" });
  assert.equal(notice, "no provider key is stored on this machine; run `holosmith key set opencode-go`");
  // The id is the machine's own answer and never a literal: a build whose first row changed says the new one.
  assert.match(
    noKeyNotice({ providers: [], default_provider: "some-other-provider" }) ?? "",
    /key set some-other-provider`$/,
  );
  // One key, and there is nothing to say: the form is a form, not a warning.
  assert.equal(
    noKeyNotice({ providers: ["opencode-go"], default_provider: "opencode-go" }),
    null,
  );
});

// ---- the machine the form's facts belong to ------------------------------------------------------------

test("the form's facts are the selected machine's, and an unanswered peer names no fact of its own", () => {
  const own = { providers: ["opencode-go"], default_provider: "opencode-go" };
  // The first target is this machine exactly when it can create, and it is this machine's own answer.
  assert.deepEqual(targetKeyFacts(LOCAL_HOST, own, null), own);
  // A peer that has answered contributes its own list: the ids it has a key for and the table's first row. The arm is
  // the peer's, so a machine whose only key is something else prefills from that key, not from this machine's.
  assert.deepEqual(
    targetKeyFacts("workshop", own, { providers: ["anthropic"], default_provider: "opencode-go" }),
    { providers: ["anthropic"], default_provider: "opencode-go" },
  );
  // A peer that has not answered — including one whose read was a refusal — has told the page nothing. The fallback is
  // `providers: []` ("unknown", and the notice is never drawn from it) and the one fact every machine of one release
  // shares: `default_provider` is the provider table's first row, so it names no machine the page has not heard from.
  const unknown = targetKeyFacts("workshop", own, null);
  assert.deepEqual(unknown, { providers: [], default_provider: "opencode-go" });
  // Which is the default provider's own qualified example: the field is never empty and never a bare id.
  assert.equal(modelPrefill(unknown), "opencode-go/deepseek-v4.1-flash");
  // A peer that has not answered yet still gets the default tail, qualified with the provider id it named — here a
  // hypothetical build whose first row is `groq`.
  assert.equal(
    modelPrefill(targetKeyFacts("workshop", { providers: ["anthropic"], default_provider: "groq" }, null)),
    "groq/deepseek-v4.1-flash",
  );
});

test("the no-key sentence is drawn only for this machine, never for a peer", () => {
  const bare = { providers: [], default_provider: "opencode-go" };
  // This machine's store: the sentence, built from the id the list carried.
  assert.match(targetNoKeyNotice(LOCAL_HOST, bare) ?? "", /key set opencode-go`$/);
  assert.equal(targetNoKeyNotice(LOCAL_HOST, { providers: ["opencode-go"], default_provider: "opencode-go" }), null);
  // A peer's store is the peer's operator's business. A hub is the machine the product never asks to hold a key at
  // all, and it would otherwise say this about every session it forwards.
  assert.equal(targetNoKeyNotice("workshop", bare), null);
});

test("an away machine's sentences name what the page cannot do", () => {
  // Both are rules rather than prose in `main.ts`: a sentence the operator reads when a machine goes away, and one
  // they read when it was already away when the page loaded.
  assert.match(AWAY_DETAIL, /request to the machine that owns it/);
  assert.match(STREAM_LOST, /stopped answering/);
  assert.notEqual(AWAY_DETAIL, STREAM_LOST);
});

test("an away machine's own words, and the two codes that earn them", () => {
  // The two codes the hub answers for a forwarded call it could not deliver — the rule that keeps
  // `upstream_unreachable: workshop could not be reached` off a screen.
  assert.equal(isAwayCode("upstream_unreachable"), true);
  assert.equal(isAwayCode("upstream_timeout"), true);
  assert.equal(isAwayCode("not_found"), false, "a machine that answered is not away");
  assert.equal(awaySentence("upstream_unreachable", "workshop could not be reached at http://x"), "workshop could not be reached at http://x");
  assert.equal(awaySentence("upstream_timeout", "workshop did not answer in time"), "workshop did not answer in time");
  // Anything else keeps `hostFailure`'s rule: the code in front of a sentence about what the operator typed.
  assert.equal(awaySentence("not_found", "no such host"), "not_found: no such host");
  assert.match(registryMissing("workshop could not be reached"), /^the registry could not be read/);
});

test("this machine's own name is what its own screens call it", () => {
  // `local` is the URL space's word for this machine; a machine given a name of its own says that instead, because it
  // is the string its notifications carry and the operator has to be able to see it.
  assert.equal(ownLabel("local"), "local · this machine");
  assert.equal(ownLabel(""), "local · this machine");
  assert.equal(ownLabel("workshop"), "workshop · this machine");
  // The `· this machine` half is not the name's: two machines may be called the same thing by mistake, and which page
  // you are on is the one thing the row can still say.
  assert.notEqual(ownLabel("workshop"), hostLabel("workshop"));
});
