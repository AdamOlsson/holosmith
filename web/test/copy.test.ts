// The app's copy: the sentences a screen prints, the paths its buttons call, and the rules beside them. There is no
// browser on the machine these gates run on, so these are the tests the screens get.
//
// Run with `npm test` in `web/`: node 24's own test runner, which strips the types. No dependency and no lock-file
// change (ADR-0017). This file sits outside `src`, so `tsc --noEmit` does not typecheck it — typing it would mean
// adding `@types/node` — but the gate *runs* it, and the extension in the `../src/copy.ts` import is what node's ESM
// resolver requires.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  CHANGES_LABEL,
  CI_WARNING,
  CLOSE_LABEL,
  DEFAULT_DOCUMENT_TITLE,
  DEFAULT_THINKING,
  DEVICE_NOTICE_OK_LABEL,
  COMMITS_TITLE,
  DELETE_COMMITS_LABEL,
  DELETE_LABEL,
  DELETE_TITLE,
  DICTATION_BUSY_NOTICE,
  DICTATION_EMPTY_NOTICE,
  DICTATION_FAILED_NOTICE,
  DICTATION_MAX_NOTICE,
  DICTATION_MIC_DENIED_NOTICE,
  DICTATION_MIC_LABEL,
  DICTATION_NOTICE_MS,
  DICTATION_TERMINAL_GONE_NOTICE,
  DICTATION_UNAVAILABLE_NOTICE,
  dictationBarVisible,
  dictationErrorNotice,
  dictationPath,
  dictationRefusalNotice,
  dictationStreamPath,
  DELETING_NOTICE,
  DIRTY_MERGE_REASON,
  DOT_COUNT,
  ERROR_NOTICE,
  INTERRUPTED_NOTICE,
  KEEP_LABEL,
  LIVE_STATES,
  MODELS,
  NETWORK_HINT,
  NEW_PROJECT_TITLE,
  NEW_SESSION_TITLE,
  NO_SESSIONS_YET,
  NO_TARGET_REASON,
  NOTHING_COMMITTED,
  PROJECT_REFUSALS,
  RESUME_ATTEMPTS,
  RESUME_BACKOFF_MS,
  RESUME_LABEL,
  RETRO_BACK_LABEL,
  RETRO_COPIED_LABEL,
  RETRO_COPY_FAILED,
  RETRO_COPY_TICKET_LABEL,
  RETRO_HISTORY_EMPTY,
  RETRO_MENU_LABEL,
  RETRO_NOTHING_NEW,
  RETRO_PATH,
  RETRO_RUN_LABEL,
  RETRO_RUNNING_TEXT,
  RETRO_TITLE,
  MENU_LABEL,
  retroCopyLabel,
  retroHistoryTime,
  retroOutcome,
  retroReportTitle,
  retroRunDisabled,
  retroRunningText,
  retroStampFromPath,
  retrospectPath,
  retrospectReportHref,
  retrospectReportPath,
  RUNNING_MERGE_REASON,
  STARTING_NOTICE,
  STREAM_LOST,
  STOPPED_NOTICE,
  STRATEGIES as STRATEGY_WORDS,
  THINKING_OPTIONS,
  UPDATE_BUTTON_LABEL,
  UPDATE_FAILED_TEXT,
  UPDATE_IDLE_TEXT,
  UPDATE_LOG_LINES,
  UPDATE_MENU_LABEL,
  UPDATE_POLL_MS,
  UPDATE_REPAIR_BUTTON_LABEL,
  UPDATE_ROLLED_BACK_TEXT,
  UPDATE_RUNNING_TEXT,
  UPDATE_SUCCEEDED_TEXT,
  UPDATE_TITLE,
  apiPath,
  autoResumeOnEnter,
  canStartSession,
  changesBoxVisible,
  ciWarning,
  conflictLine,
  countsLine,
  countsText,
  createFailure,
  deleteQuestion,
  deleteSessionLabel,
  deletedNotice,
  deviceNoticeAckPath,
  deviceNoticeText,
  diffPath,
  dotIndex,
  drainText,
  FETCH_UNANSWERED_NOTICE,
  fileLine,
  keepsScreen,
  lastActiveTitle,
  mergeBlocked,
  mergedNotice,
  paneText,
  preselectedTarget,
  GIT_URL_PLACEHOLDER,
  PROJECT_NAME_PLACEHOLDER,
  CLONE_NOT_AVAILABLE,
  cloneHint,
  commitsQuestion,
  projectNameRefusal,
  projectOptions,
  publishQuestion,
  publishVisible,
  publishedNotice,
  resumeAfterWait,
  resumeFailure,
  resumeOffered,
  resumeRetry,
  resumeSessionLabel,
  rowMeta,
  sessionActionPath,
  sessionDocumentTitle,
  sessionHref,
  sessionIdFromPath,
  sessionPath,
  sheetFailure,
  shortAge,
  stateWord,
  statusWord,
  stoppedNotice,
  streamPath,
  targetOptions,
  updateButtonDisabled,
  updateCommitLine,
  updateLogPath,
  updateLogTail,
  updateMessage,
  updatePath,
  updatePolling,
  updatePreviousLine,
  updateRepairMessage,
  updateRepairPath,
  updateRepairVisible,
  updateStatusText,
  shortCommit,
  type Changes,
  type SessionState,
  type UpdateReport,
} from "../src/copy.ts";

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
  // One button per row means ten buttons called "Resume" unless the name carries the row: a screen reader hears the
  // session's name and knows which row the button is on.
  assert.equal(resumeSessionLabel("brisk-otter-3f"), "Resume session brisk-otter-3f");
  assert.notEqual(resumeSessionLabel("brisk-otter-3f"), resumeSessionLabel("warm-pelican-bc"));
  // What the button says is the word a thumb reads, and it is the word the accessible name starts with.
  assert.equal(RESUME_LABEL, "Resume");
  assert.ok(resumeSessionLabel("brisk-otter-3f").startsWith(RESUME_LABEL));
});

test("the stream is the ADR-0014 path and no resume parameter is invented", () => {
  assert.equal(streamPath("0123456789abcdef"), "/api/sessions/0123456789abcdef/events");
  assert.ok(
    !streamPath("abc").includes("since="),
    "the browser sends Last-Event-ID, not the page",
  );
});

// ---- the device-attachment notice ---------------------------------------------------------------
//
// The row carries the logical names that could not be attached when a session started, in requested order, or `null`
// when every requested device attached. The sentence, its one button's word and the acknowledgement path are here so
// `npm test` can see them; the dialog that shows them is `main.ts`'s and has source-shape tests in
// `session-screen.test.ts`.

test("the device notice names the failed devices in requested order", () => {
  assert.equal(
    deviceNoticeText(["esp32_0", "esp32_1"]),
    "Devices could not be attached: esp32_0, esp32_1. The session started without them.",
  );
  assert.equal(
    deviceNoticeText(["esp32_0"]),
    "Devices could not be attached: esp32_0. The session started without them.",
  );
  assert.equal(
    deviceNoticeText(["esp32_1", "esp32_0"]),
    "Devices could not be attached: esp32_1, esp32_0. The session started without them.",
  );
});

test("a row with no failed device has no notice, whether absent, null or empty", () => {
  assert.equal(deviceNoticeText(null), null);
  assert.equal(deviceNoticeText(undefined), null, "an older row carries no device_notice key");
  assert.equal(deviceNoticeText([]), null, "an empty list is not a sentence with no names");
});

test("the device notice's button and acknowledgement path are the contract's", () => {
  assert.equal(DEVICE_NOTICE_OK_LABEL, "Okay");
  assert.equal(deviceNoticeAckPath("abc"), "/api/sessions/abc/device-notice/ack");
  assert.equal(deviceNoticeAckPath("a/b"), "/api/sessions/a%2Fb/device-notice/ack");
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
});

test("every other reason is the caller's to show, so no sentence is invented for it", () => {
  // The map is three words wide: a forced abort is not data loss and a delete's own reason must not be
  // softened, so both get `null` and the box's own sentence stands alone.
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

// ---- the box's emulator outlives its connection (ADR-0180) -----------------------------------
//
// The socket goes with a screen that stops drawing and the emulator stays, because a pane thrown away is a pane whose
// whole record is replayed the next time somebody looks (ADR-0140). The rule is one function of the state and of
// whether the page holds an emulator for this session, and these are its cases: the six states, the two answers of
// `kept`, and the one state that lets go.

test("the box keeps its emulator while the screen may draw it again", () => {
  // Four states draw — a live terminal, or the record under a sentence (ADR-0145) — and `starting` is kept across
  // because every state it can move to is one of those four. What that buys is the stop -> resume path: the record is
  // drawn once on entry, the resume moves the row to `starting`, and the terminal that comes back at `idle` draws its
  // own bytes after the screen instead of replaying the session's first chunk into a fresh emulator.
  for (const state of ["idle", "running", "stopped", "error", "starting"] as SessionState[]) {
    assert.equal(keepsScreen(state, true), true, `${state} let go of a screen a later state draws`);
  }
  // `deleting` is the one state with no screen after it: the record of a deleted session is not one to come back to.
  assert.equal(keepsScreen("deleting", true), false);
  // A screen with no emulator has nothing to keep, whatever the state says: this is the answer to "is there one to put
  // back", not to "should there be one".
  for (const state of ["starting", "idle", "running", "stopped", "error", "deleting"] as SessionState[]) {
    assert.equal(keepsScreen(state, false), false, state);
  }
});

// ---- the box a session with no terminal draws (ADR-0145) -------------------------------------
//
// Four states have no process behind them, so the emulator has nothing to render and the box says why in a sentence.
// The rule is one function over the row's own facts — the state, its reason and, on a failure, the class of the build
// that failed — plus the machine's drain, and these are its cases: one per state, the reasons inside `stopped` that
// earn a sentence of their own, the class an image build that could not reach a host leaves, and the two rules it
// borrows rather than respells — `resumeOffered` for the action and `drainText` for the machine's line.

test("a session being provisioned says so, and offers nothing to press", () => {
  // `starting` is the first of the four states with no process behind it: a create's container is not up and a
  // resume's is on its way. There is no action, because the transition table has no row out of `starting` a person can
  // take — the provisioner walks it to `idle` and the terminal appears.
  const text = paneText({ status: "starting", reason: null, fetch: null, draining: false });
  assert.equal(text.sentence, STARTING_NOTICE);
  assert.equal(text.resume, false, "a starting session was offered a resume it cannot take");
  assert.equal(text.detail, null);
});

test("a stopped session's box keeps the row's own sentence, and offers Resume", () => {
  // The three reasons the machine writes without being asked already have a sentence, and the screen shows the same
  // one the row does: an operator reads "nothing was deleted" in one spelling wherever they meet it, and the fix — make
  // room, sit idle less, clean the worktree up — is what differs between them.
  for (const reason of ["evicted", "idle_stop", "disk_quota"]) {
    const text = paneText({ status: "stopped", reason, fetch: null, draining: false });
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
    const text = paneText({ status: "stopped", reason, fetch: null, draining: false });
    assert.equal(text.sentence, STOPPED_NOTICE, String(reason));
    assert.match(text.sentence as string, /kept/, "the generic sentence stopped promising what a stop keeps");
  }
});

test("a failed session's box carries the machine's reason whole, where the row's one line cannot", () => {
  // An `error` row's reason is the exit classifier's last few lines or the provisioning step that refused, so it is
  // several lines of the machine's own words — and a row's one line has no room for them. This is the box's: the
  // operator reads the whole tail once.
  const tail = "error: no turn will run\nstack: frame 3\nstack: frame 0";
  const text = paneText({ status: "error", reason: tail, fetch: null, draining: false });
  assert.equal(text.sentence, ERROR_NOTICE);
  assert.equal(text.detail, tail, "the box dropped lines the row's one line has no room for");
  assert.equal(text.resume, true, "a failed session is one the table resumes from");
});

test("a failure the machine classified as a pinned download is not read as a broken image", () => {
  // A create answers 202 before its image is built, so a build that could not reach a host it pins leaves the class on
  // the row and nothing else that a screen can act on (ADR-0111). The box is where an operator would otherwise read
  // "this session failed" and go looking at the image: the class says the machine's network is the subject, and the
  // machine's own sentence — which names the host and what it serves — is the detail under it either way.
  for (const fetch of ["pi", "cross_toolchain"]) {
    const text = paneText({ status: "error", reason: "the host did not answer", fetch, draining: false });
    assert.equal(text.sentence, FETCH_UNANSWERED_NOTICE, fetch);
    assert.equal(text.detail, "the host did not answer", "the machine's own sentence left the box");
    assert.equal(text.resume, true, "a failed session is one the table resumes from");
    assert.notEqual(text.sentence, ERROR_NOTICE, `${fetch}: a host that was away read as an image that is broken`);
  }
  // And a class this build has not heard of is still a fetch, because that is what the column records: a newer machine
  // may name a download this page does not know, and the sentence is about the fact rather than about the download.
  assert.equal(
    paneText({ status: "error", reason: "the host did not answer", fetch: "apt", draining: false }).sentence,
    FETCH_UNANSWERED_NOTICE,
  );
  // Nothing else draws it: a live session has no failed build, and a stop's reasons are the stop's.
  assert.equal(paneText({ status: "idle", reason: null, fetch: "pi", draining: false }).sentence, null);
});

test("a row that does not carry the class key has no class, not a download that did not answer", () => {
  // `status_fetch` is this release's key, and a row from an earlier release carries no such key: the screen reads
  // `undefined` where it reads `null` from this release's answer. Both are "no class" — read as a class, every one of
  // those failures would say a download did not answer, which is the one wrong sentence this rule can produce.
  const absent = paneText({ status: "error", reason: "the host did not answer", draining: false });
  assert.equal(absent.sentence, ERROR_NOTICE, "a row with no class key drew the fetch sentence");
  assert.equal(absent.detail, "the host did not answer", "the machine's own sentence left the box");
  // The two spellings of "no class" are one sentence, so an absent key and a `null` one cannot drift.
  assert.equal(
    paneText({ status: "error", reason: "the host did not answer", fetch: null, draining: false }).sentence,
    absent.sentence,
    "a missing class and a null one are two sentences",
  );
});

test("a session being deleted says so, and offers nothing", () => {
  // `deleting` is the fourth of the four, and it is the one state with no way back at all: the container, the worktree
  // and the row are going. A resume button here would be a request the table refuses.
  const text = paneText({ status: "deleting", reason: null, fetch: null, draining: false });
  assert.equal(text.sentence, DELETING_NOTICE);
  assert.equal(text.resume, false);
});

test("the two states a container is drawing in have no sentence at all", () => {
  // The rule's whole distinction is this pair: `idle` and `running` are the box's terminal, and a sentence over a
  // working agent is one to read past. Every other state says something, so no state is a blank box.
  for (const state of ["idle", "running"] as SessionState[]) {
    const text = paneText({ status: state, reason: null, fetch: null, draining: false });
    assert.equal(text.sentence, null, state);
    assert.equal(text.detail, null, state);
  }
  for (const state of ["starting", "stopped", "error", "deleting"] as SessionState[]) {
    assert.notEqual(paneText({ status: state, reason: null, fetch: null, draining: false }).sentence, null, state);
  }
});

test("a live session whose turn was cut says so, and it is not a failure", () => {
  // The startup reconcile recovers a row that was `running`, re-provisions it and settles it `idle` carrying
  // `interrupted` as its reason (ADR-0053) — a reason and not a state, and the box is where the page draws it now that
  // the row has one line. It is the one sentence a live row earns, and it must not read as the failure beside it: the
  // container is back and only the turn was lost.
  const cut = paneText({ status: "idle", reason: "interrupted", fetch: null, draining: false });
  assert.equal(cut.sentence, INTERRUPTED_NOTICE);
  assert.equal(cut.detail, null, "a cut turn is one sentence, not a tail");
  assert.equal(cut.resume, false, "the session is back, so there is nothing to resume");
  assert.doesNotMatch(cut.sentence as string, /failed|error/, INTERRUPTED_NOTICE);
  assert.match(cut.sentence as string, /kept/, "the sentence does not promise what the cut turn kept");
  // `running` is the other live state a reason can be drawn on, and every other reason on a live row is still silent.
  assert.equal(
    paneText({ status: "running", reason: "interrupted", fetch: null, draining: false }).sentence,
    INTERRUPTED_NOTICE,
  );
  for (const reason of [null, "deleted", "server_restart"]) {
    assert.equal(paneText({ status: "idle", reason, fetch: null, draining: false }).sentence, null, String(reason));
  }
});

test("the box's Resume is the row's rule, in all six states", () => {
  // One predicate decides both buttons: a state that gained or lost a `resume` row in the table would otherwise have a
  // row that offers the way back and a screen that does not.
  for (const state of ["starting", "idle", "running", "stopped", "error", "deleting"] as SessionState[]) {
    assert.equal(
      paneText({ status: state, reason: null, fetch: null, draining: false }).resume,
      resumeOffered(state),
      state,
    );
  }
});

test("a draining machine says so on a session's screen, in the app's one drain sentence", () => {
  // The drain is the machine's fact and not the session's, so it is drawn above the box whatever the state is — a
  // session that is still `idle` on a draining machine is about to stop under the operator. A session's screen draws
  // `drainText`'s sentence, and this is the same function's answer.
  const draining = paneText({ status: "running", reason: null, fetch: null, draining: true });
  assert.equal(draining.drain, drainText(true));
  assert.ok((draining.drain as string).includes("draining"), "the drain line does not say the machine is draining");
  // A machine taking work says nothing, and a running session is otherwise silent: no sentence, no action, no line.
  const taking = paneText({ status: "running", reason: null, fetch: null, draining: false });
  assert.equal(taking.drain, drainText(false));
  assert.equal(taking.drain, null, "a machine that is taking work was said to be draining");
});

// ---- entering a session resumes it (ADR-0154) ------------------------------------------------
//
// The screen resumes a session whose container is gone when it is opened on it, retries the failures a retry can fix, and
// says why in a dialog when it cannot come back. The gate has no browser, so these are the cases the entry gets: the
// rule that decides whether to attempt, the ladder and what is worth spending it on, and the dialog's two halves.

test("entering a stopped or failed session's screen resumes it", () => {
  // The two states the transition table resumes from, and the entry is the same request the box offers as a press.
  for (const status of ["stopped", "error"] as SessionState[]) {
    assert.equal(autoResumeOnEnter({ status, draining: false }), true, status);
  }
  for (const status of ["starting", "idle", "running", "deleting"] as SessionState[]) {
    assert.equal(autoResumeOnEnter({ status, draining: false }), false, status);
  }
  // A draining machine refuses every POST with `draining`, and it is about to restart; the next entry resumes it.
  assert.equal(autoResumeOnEnter({ status: "stopped", draining: true }), false);
});

test("a retry is worth the machine falling over, an answer that was lost, and a POST that settled", () => {
  // The ladder as the ticket states it. Three POSTs are one entry's whole attempt, so the second wait is the last one
  // spent and the 4 s rung is the wait before a fourth POST that is never made.
  assert.deepEqual([...RESUME_BACKOFF_MS], [1000, 2000, 4000]);
  assert.equal(RESUME_ATTEMPTS, 3);
  assert.equal(resumeRetry({ attempt: 1, accepted: false, code: null, status: null }), 1000, "a lost answer");
  assert.equal(resumeRetry({ attempt: 2, accepted: false, code: null, status: null }), 2000);
  // An accepted POST whose row settled in `error` or `stopped` is a failed attempt and spends a rung like a lost answer
  // does: the attempt is the POSTs it made, and a session that comes back `stopped` did not come back.
  assert.equal(resumeRetry({ attempt: 1, accepted: true, code: null, status: null }), 1000, "a settled attempt");
  assert.equal(resumeRetry({ attempt: 2, accepted: true, code: null, status: null }), 2000);
  assert.equal(resumeRetry({ attempt: 3, accepted: true, code: null, status: null }), null);
  // The machine's own failure, and any other 5xx the machine did not name a wait with.
  const transient: [string, number][] = [
    ["internal", 500],
    ["bad_gateway", 502],
    ["gateway_timeout", 504],
  ];
  for (const [code, status] of transient) {
    assert.equal(resumeRetry({ attempt: 1, accepted: false, code, status }), 1000, code);
  }
  // Deterministic: a refusal about a state, a project or a request, and the two `5xx` codes that name a wait.
  const deterministic: [string, number][] = [
    ["session_idle", 409],
    ["session_starting", 409],
    ["cap_reached", 409],
    ["bad_project", 422],
    ["draining", 503],
    ["disk_floor", 507],
  ];
  for (const [code, status] of deterministic) {
    assert.equal(resumeRetry({ attempt: 1, accepted: false, code, status }), null, code);
  }
  // Three POSTs and no fourth, whatever the third answered.
  assert.equal(resumeRetry({ attempt: 3, accepted: false, code: null, status: null }), null);
  assert.equal(resumeRetry({ attempt: 4, accepted: false, code: null, status: null }), null);
});

test("after the wait, the row says whether the attempt is over, watching, or another POST", () => {
  // A lost answer is not always a lost request: the row is the evidence, and it has three answers.
  assert.equal(resumeAfterWait("idle"), "done", "the session came back");
  assert.equal(resumeAfterWait("starting"), "watch", "a provisioning run is on its way, and a POST would be refused");
  for (const status of ["stopped", "error", "running", "deleting"] as SessionState[]) {
    assert.equal(resumeAfterWait(status), "post", status);
  }
});

test("the failure dialog says how many tries it made and what the machine said", () => {
  // A refusal: one sentence with the count, and the API's own pair under it.
  const refused = resumeFailure({
    name: "brisk-otter-3f",
    attempts: 1,
    code: "cap_reached",
    message: "this machine already runs the maximum number of live sessions and none of them is idle",
    reason: null,
  });
  assert.equal(refused.sentence, "the machine refused the resume of brisk-otter-3f after one attempt");
  assert.equal(
    refused.detail,
    "cap_reached: this machine already runs the maximum number of live sessions and none of them is idle",
  );
  // Every attempt the ladder allowed failed the same way, and the sentence says how many that was.
  const thrice = resumeFailure({
    name: "warm-pelican-bc",
    attempts: 3,
    code: "internal",
    message: "the server could not complete the request",
    reason: null,
  });
  assert.equal(thrice.sentence, "the machine refused the resume of warm-pelican-bc after 3 attempts");
  assert.match(thrice.detail as string, /^internal: /);
  // The failure the dialog exists for: every POST was accepted and the row went `error` anyway, so there is no code at all
  // and the machine's words are the row's whole reason — several lines of them, which the dialog does not clip.
  const tail = "error: no turn will run\nstack: frame 3\nstack: frame 0";
  const failed = resumeFailure({ name: "brisk-otter-3f", attempts: 1, code: null, message: null, reason: tail });
  assert.equal(
    failed.sentence,
    "brisk-otter-3f did not come back after one attempt, and the machine's own reason is below",
  );
  assert.equal(failed.detail, tail);
  // Nothing to quote: no code and no reason is one sentence and no second half, and the sentence does not promise one.
  const silent = resumeFailure({ name: "quiet-puma-1e", attempts: 2, code: null, message: null, reason: null });
  assert.equal(silent.sentence, "quiet-puma-1e did not come back after 2 attempts");
  assert.equal(silent.detail, null);
  assert.doesNotMatch(silent.sentence, /below/);
  // A refusal with no sentence, and a blank reason, are the same rule: neither becomes an empty line.
  assert.equal(
    resumeFailure({ name: "brisk-otter-3f", attempts: 1, code: "draining", message: null, reason: "  \n " }).detail,
    "draining: the machine gave no sentence",
  );
  assert.equal(CLOSE_LABEL, "Close");
});

test("a refusal is one code-and-message pair, or the transport's own sentence", () => {
  // One spelling for every failure a screen prints: the sheet's, a row's notice, the box's and the entry's dialog. A
  // request that answered nothing at all already carries its own sentence, so the code is nullable and the null arm is
  // the message alone.
  assert.equal(sheetFailure("cap_reached", "this machine is full"), "cap_reached: this machine is full");
  assert.equal(sheetFailure(null, "unreachable: Error: failed to fetch"), "unreachable: Error: failed to fetch");
});

test("the address names one session by id", () => {
  assert.equal(sessionIdFromPath("/sessions/0123456789abcdef"), "0123456789abcdef");
  // The retired machine-qualified shape is not a session address any more.
  assert.equal(sessionIdFromPath("/hosts/workshop/sessions/0123456789abcdef"), null);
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
    "project_file",
  ]) {
    assert.equal(createFailure(code, sentence), sentence, `${code} is a project refusal`);
  }
  assert.equal(createFailure("bad_project", sentence), `bad_project: ${sentence}`);
  assert.equal(createFailure("cap_reached", sentence), `cap_reached: ${sentence}`);
  assert.equal(createFailure("unreachable", "Request timed out"), "unreachable: Request timed out");
});

test("the project refusals are five codes, not one code and five sentences", () => {
  // The story's demo asks for a distinct code per hole, so the page's list is the check that they stay
  // apart: folding them into one code would make the list below a list of one. `unusable_image` is the
  // recipe's and `project_file` the project's own file's — each sentence names the file to edit — and both
  // arrive from the same create answer.
  assert.deepEqual(
    [...PROJECT_REFUSALS].sort(),
    [
      "git_not_directory",
      "project_file",
      "submodules_present",
      "unusable_image",
      "worktree_config_enabled",
    ],
  );
});

// ---- the delete's two dialogs ---------------------------------------------------------

test("a delete's first sentence names the session and says the worktree goes with the uncommitted work", () => {
  // The order is the request's own — the stop, the container, the worktree — and the worktree clause carries the
  // uncommitted work, because there is no second confirmation for a dirty worktree: the operator is told once. The
  // sentence names the session rather than its project, because a sheet over the list has no row to point at.
  const question = deleteQuestion("brisk-otter-3f");
  assert.equal(
    question,
    "brisk-otter-3f will be stopped, its container removed and its worktree deleted, along with any uncommitted work in it. This can't be undone.",
  );
  assert.match(question, /^brisk-otter-3f will be stopped/, question);
  assert.match(question, /uncommitted work/, question);
  assert.match(question, /can't be undone\.$/, question);
  // No word about forcing and no query: there is nothing a delete can refuse, so there is nothing to force.
  assert.doesNotMatch(question, /force|\?/, question);
  assert.notEqual(deleteQuestion("warm-pelican-bc"), question);
});

test("the second dialog counts commits no main or master holds, and one commit is a singular sentence", () => {
  // The count is the whole of what the second dialog adds, so the sentence has to be true for one and for many: one
  // commit takes a singular verb and a singular pronoun, and a zero (the count that draws no dialog at all) is
  // still a sentence rather than "0 commits that is". The claim is about where the commits are, not how far the
  // branch is from its base: a landed branch is still ahead, and it draws no dialog. The session's name leads, as in
  // the first sheet's sentence.
  assert.equal(
    commitsQuestion("brisk-otter-3f", 0),
    "brisk-otter-3f has 0 commits that are not on main or master. Deleting the session deletes them too. This can't be undone.",
  );
  assert.equal(
    commitsQuestion("brisk-otter-3f", 1),
    "brisk-otter-3f has 1 commit that is not on main or master. Deleting the session deletes it too. This can't be undone.",
  );
  assert.equal(
    commitsQuestion("brisk-otter-3f", 2),
    "brisk-otter-3f has 2 commits that are not on main or master. Deleting the session deletes them too. This can't be undone.",
  );
  assert.equal(
    commitsQuestion("brisk-otter-3f", 3),
    "brisk-otter-3f has 3 commits that are not on main or master. Deleting the session deletes them too. This can't be undone.",
  );
  assert.notEqual(commitsQuestion("warm-pelican-bc", 2), commitsQuestion("brisk-otter-3f", 2));
  // A second dialog is a different question from the first, and its title says which one.
  assert.notEqual(COMMITS_TITLE, DELETE_TITLE);
  assert.match(COMMITS_TITLE, /commits/, COMMITS_TITLE);
  // Its button is the act plus what it costs, and it is not the first sheet's word: a thumb that meant the first
  // dialog must not find the second dialog's button by muscle memory.
  assert.notEqual(DELETE_COMMITS_LABEL, DELETE_LABEL);
  assert.notEqual(DELETE_COMMITS_LABEL, KEEP_LABEL);
  assert.match(DELETE_COMMITS_LABEL, /commits/, DELETE_COMMITS_LABEL);
});

test("what the row says after a delete names the session and promises the record and nothing a backup would", () => {
  // A delete keeps the session's record — the log and pi's transcript — and nothing that can restore a worktree. A
  // sentence promising recovery would be the keep-rule rebuilt under a new name.
  const notice = deletedNotice("brisk-otter-3f");
  assert.equal(notice, "brisk-otter-3f deleted — only the session's record was kept");
  assert.match(notice, /^brisk-otter-3f deleted/, notice);
  assert.match(notice, /record/, notice);
  assert.doesNotMatch(notice, /recover|rescue|restore/, notice);
  assert.doesNotMatch(notice, /nothing was kept/, notice);
  assert.notEqual(deletedNotice("warm-pelican-bc"), notice);
});

// The two sheets' own words: the titles, the hint under the form's checkbox, and what the list says when it is empty.
// They are assertions rather than a proof of markup — `npm test` has no DOM — and they are here because a sentence the
// page prints is a sentence this gate can see, which a string built in `main.ts` is not.
test("the sheets' words and the empty list's are the copy's", () => {
  assert.equal(NEW_SESSION_TITLE, "New session");
  // The delete sheet names the act and the session in its title, and its button is the act alone: two sentences, so
  // neither is the other misspelled.
  assert.equal(DELETE_TITLE, "Delete this session?");
  assert.notEqual(DELETE_TITLE, DELETE_LABEL);
  assert.equal(NETWORK_HINT, "Off means the session has no egress at all.");
  assert.match(NETWORK_HINT, /no egress/, NETWORK_HINT);
  assert.equal(NO_SESSIONS_YET, "No sessions yet.");
});

test("the buttons are words, and the trash names the row it would delete", () => {
  assert.equal(DELETE_LABEL, "Delete session");
  assert.equal(KEEP_LABEL, "Keep session");
  assert.notEqual(KEEP_LABEL, DELETE_LABEL);
  // A screen reader hears one button per row: the session's name is part of the accessible name, and "Delete
  // session" is what the shipped bundle is grepped for.
  const label = deleteSessionLabel("brisk-otter-3f");
  assert.equal(label, "Delete session brisk-otter-3f");
  assert.match(label, /\bbrisk-otter-3f\b/, label);
  assert.notEqual(deleteSessionLabel("warm-pelican-bc"), label);
});

// ---- the row's one line ----------------------------------------------------------------------

test("a row's age is the compact form the line has room for", () => {
  const now = 1_700_000_000;
  assert.equal(shortAge(now, now), "now");
  assert.equal(shortAge(now - 59, now), "now");
  assert.equal(shortAge(now - 60, now), "1m");
  assert.equal(shortAge(now - 59 * 60, now), "59m");
  assert.equal(shortAge(now - 3_600, now), "1h");
  assert.equal(shortAge(now - 23 * 3_600, now), "23h");
  assert.equal(shortAge(now - 30 * 3_600, now), "yesterday");
  assert.equal(shortAge(now - 2 * 86_400, now), "2d");
});

test("a row's mark is its id's, and it never moves when the list does", () => {
  // Five marks, and the same id always gets the same one: a row's index would change when another session is created,
  // and a colour that moved under the operator would be a second signal pretending to be the first.
  assert.equal(DOT_COUNT, 5);
  const id = "0123456789abcdef";
  assert.equal(dotIndex(id), dotIndex(id));
  assert.ok(dotIndex(id) >= 0 && dotIndex(id) < DOT_COUNT, String(dotIndex(id)));
  const marks = new Set<string>();
  for (let index = 0; index < 200; index += 1) {
    marks.add(String(dotIndex(`session-${index}`)));
  }
  // Every mark is reachable, so five colours are five and not a hash that lands on two.
  assert.equal(marks.size, DOT_COUNT, [...marks].join(","));
});

test("a row's state word is the wire's, except the one the design spells differently", () => {
  for (const state of ["starting", "idle", "running", "stopped", "deleting"] as SessionState[]) {
    assert.equal(stateWord(state), state);
  }
  assert.equal(stateWord("error"), "failed");
});

test("a row's line is the project tag, the state and the age", () => {
  const now = 1_700_000_000;
  assert.equal(rowMeta("holosmith", "running", now - 12 * 60, now), "holosmith · running · 12m");
  assert.equal(rowMeta("atlas-web", "error", now - 30 * 3_600, now), "atlas-web · failed · yesterday");
  assert.notEqual(
    rowMeta("holosmith", "idle", now, now),
    rowMeta("atlas-web", "idle", now, now),
  );
});

test("a row's exact last-active title is a fixed local timestamp with no locale dependence", () => {
  // Constructed and read through the local Date getters, so the assertion holds in every timezone; the format is
  // fixed rather than `toLocaleString`, which a phone's locale would change.
  const afternoon = new Date(2026, 5, 7, 8, 15, 9).getTime() / 1000;
  assert.equal(lastActiveTitle(afternoon), "last active 2026-06-07 08:15:09");
  const padded = new Date(2026, 0, 2, 3, 4, 5).getTime() / 1000;
  assert.equal(lastActiveTitle(padded), "last active 2026-01-02 03:04:05");
});

test("a session's document title is its name and project, and the default is the app's name", () => {
  assert.equal(DEFAULT_DOCUMENT_TITLE, "Holosmith");
  assert.equal(sessionDocumentTitle("brisk-otter-3f", "holosmith"), "brisk-otter-3f · holosmith");
  assert.notEqual(
    sessionDocumentTitle("brisk-otter-3f", "atlas-web"),
    sessionDocumentTitle("brisk-otter-3f", "holosmith"),
  );
  assert.notEqual(
    sessionDocumentTitle("warm-pelican-bc", "holosmith"),
    sessionDocumentTitle("brisk-otter-3f", "holosmith"),
  );
});

// The new-project sheet's words: its title, the two placeholders the design draws, the sentence under the address and
// the one rule the sheet can answer without asking the machine. The sheet itself is markup in `main.ts`, which this
// gate cannot see, so the two things it can see are here.
test("the new-project sheet names itself, and its title is not the create's", () => {
  assert.equal(NEW_PROJECT_TITLE, "New project");
  assert.notEqual(NEW_PROJECT_TITLE, NEW_SESSION_TITLE);
  // Both placeholders are the design's, and the address's is a URL rather than a word: it is the shape the field
  // wants, and a reader of the code can tell which field is which without the sheet.
  assert.equal(PROJECT_NAME_PLACEHOLDER, "holosmith");
  assert.match(GIT_URL_PLACEHOLDER, /^https:\/\//, GIT_URL_PLACEHOLDER);
  assert.match(GIT_URL_PLACEHOLDER, /\.git$/, GIT_URL_PLACEHOLDER);
});

// The sentence under the address is where the project lands, and it is `projects/<name>` until there is a name to
// print — the design's empty frame prints the placeholder, and the filled one prints the typed name. It says which
// address the press can act on, because only one of the two is a request this build makes.
test("the address's sentence follows the name that was typed, and says which address the press acts on", () => {
  assert.match(cloneHint(""), /^Creates projects\/<name>\./);
  assert.match(cloneHint("atlas-web"), /^Creates projects\/atlas-web\./);
  for (const name of ["", "atlas-web"]) {
    assert.match(cloneHint(name), /Leave the address empty — cloning from this page is not available yet\.$/, name);
  }
});

// What a press with an address in the field says instead of asking the machine: the command that does clone, and the
// field to leave empty. One sentence, no code, and it names the program rather than a route this page does not have.
test("an address is answered in the page, naming the command and the empty field", () => {
  assert.match(CLONE_NOT_AVAILABLE, /^Cloning from this page is not available yet: /);
  assert.match(CLONE_NOT_AVAILABLE, /holosmith project add <url>/, CLONE_NOT_AVAILABLE);
  assert.match(CLONE_NOT_AVAILABLE, /address empty\.$/, CLONE_NOT_AVAILABLE);
  // No backticks and no code prefix: this is painted into a `<p>` beside a field on a phone, not into a terminal.
  assert.doesNotMatch(CLONE_NOT_AVAILABLE, /`/, CLONE_NOT_AVAILABLE);
  assert.doesNotMatch(CLONE_NOT_AVAILABLE, /^[a-z_]+: /, CLONE_NOT_AVAILABLE);
});

// One path segment, because the checkout is `projects/<name>`: a name carrying a separator invents a directory outside
// the projects root, `.` and `..` are the two names spelled like one that leave it, and past 255 characters the
// directory name no longer fits what a filesystem takes for one. An empty name is not a refusal — the press is off
// until a character is typed — so `""` answers `null` here like a good name does. The rule is
// `crates/holosmith-controller/src/projects/projects.rs`'s `name_is_valid`, copied, so these are its cases.
test("a project name is one path segment, and an empty one is not a refusal", () => {
  for (const good of ["holosmith", "atlas-web", "v0.2.1", "a_b", "9", "A".repeat(255)]) {
    assert.equal(projectNameRefusal(good), null, good);
  }
  assert.equal(projectNameRefusal(""), null, "the press is off rather than refused");
  for (const bad of ["a/b", "..", ".", "a b", "a\tb", " atlas", "atlas ", "A".repeat(256), "caf\u00e9"]) {
    const refusal = projectNameRefusal(bad);
    assert.equal(typeof refusal, "string", bad);
    // The sentence says what the field will take rather than what the operator did: it is read while the field is red
    // and the next character typed is the answer to it. It names the bound too — a 300-character name has no separator
    // in it, so a sentence about separators alone would be false of the field it is drawn under.
    assert.match(refusal as string, /one path segment/, bad);
    assert.match(refusal as string, /1 to 255 characters/, bad);
  }
});

// `.worktrees` spells like a name and is not one: it is the directory every session's worktree lives in, which
// `worktree.rs` skips by name, so a project created there is one no list and no report would show. The name is in the
// sentence because a field red over a name that looks legal cannot be fixed by reading it otherwise.
test("the reserved worktree directory is not a project name", () => {
  const refusal = projectNameRefusal(".worktrees");
  assert.equal(typeof refusal, "string", "the reserved name is refused");
  assert.match(refusal as string, /\.worktrees/, refusal as string);
  assert.equal(projectNameRefusal("worktrees"), null, "only the dotted name is reserved");
});

test("a project list is the unique non-empty names it knows, and none when it knows none", () => {
  // An empty input is empty: no synthetic `holosmith` option.
  assert.deepEqual(projectOptions([]), []);
  assert.deepEqual(projectOptions(["", ""]), []);
  assert.deepEqual(projectOptions(["hs-b", "hs-a"]), ["hs-b", "hs-a"]);
  // One name per project, in the order the machine answered them: two sessions in one project are one option.
  assert.deepEqual(projectOptions(["hs-a", "hs-b", "hs-a"]), ["hs-a", "hs-b"]);
  assert.deepEqual(projectOptions(["", "hs-a", "", "hs-a"]), ["hs-a"]);
});

// The pure rule both buttons in `main.ts` call — the sessions screen's `New session` and the new-session sheet's
// `Start session` — so a create with no project option never posts an empty project. This is the rule's own cases; no
// browser or DOM measurement is claimed.
test("a session can start only when at least one project option exists", () => {
  assert.equal(canStartSession([]), false);
  assert.equal(canStartSession(["", ""]), false);
  assert.equal(canStartSession(["hs-a"]), true);
  assert.equal(canStartSession(["", "hs-a"]), true);
  assert.equal(canStartSession(["hs-a", "hs-a"]), true);
  for (const input of [[], [""], ["", ""], ["hs-a"], ["", "hs-a"], ["hs-a", "hs-a"]]) {
    assert.equal(
      canStartSession(input),
      projectOptions(input).length > 0,
      JSON.stringify(input),
    );
  }
});

test("the sheet offers three thinking levels and the one model this build knows", () => {
  assert.deepEqual(
    THINKING_OPTIONS.map((option) => option.value),
    ["low", "medium", "high"],
  );
  assert.deepEqual(
    THINKING_OPTIONS.map((option) => option.label),
    ["Low", "Medium", "High"],
  );
  // The design's own selection, and one of the three it draws.
  assert.ok(THINKING_OPTIONS.some((option) => option.value === DEFAULT_THINKING), DEFAULT_THINKING);
  assert.equal(DEFAULT_THINKING, "medium");
  assert.deepEqual([...MODELS], ["deepseek-v4.1-flash"]);
});

// --- the Changes sheet's rules ----------------------------------------------------------
//
// The sheet is the first screen since phase 1 with rules of its own, and `npm test` is the only gate that can see
// them: no `case_*` may need a browser. Every assertion below is a sentence or a branch the screen shows.

test("the Changes sheet's trigger label is copy's one word", () => {
  assert.equal(CHANGES_LABEL, "Changes");
});

test("the Box carries Changes only in the two recorded states, not while provisioning or deleting", () => {
  for (const state of ["stopped", "error"] as SessionState[]) {
    assert.equal(changesBoxVisible(state), true, state);
  }
  for (const state of ["starting", "idle", "running", "deleting"] as SessionState[]) {
    assert.equal(changesBoxVisible(state), false, state);
  }
});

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
  assert.equal(countsText(null, null), "— —");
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

test("the sheet's empty list is a sentence with a test", () => {
  // Every sentence the sheet shows is a rule in this file (D2). The line an empty `files[]` shows used to be a
  // literal in `main.ts`; the two prompt notices that sat beside it went with the prompt route (ADR-0147 D5).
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
    diffPath("0123456789abcdef", "src/a.txt"),
    "/api/sessions/0123456789abcdef/changes/diff?path=src%2Fa.txt",
  );
  // A `#` that reached the server unencoded would end the path at the fragment; a `?` would start a query.
  const odd = diffPath("0123456789abcdef", "a b?c#d&e.txt");
  assert.ok(odd.endsWith("path=a%20b%3Fc%23d%26e.txt"), odd);
  // The id is encoded too, because a route segment is not a place to trust the alphabet.
  assert.ok(diffPath("a/b", "x").startsWith("/api/sessions/a%2Fb/"), diffPath("a/b", "x"));
});

test("a sheet's failure is the envelope's code and message, even for a project refusal", () => {
  // `createFailure` drops the prefix for the create's three project codes; no route this sheet calls answers one,
  // so the sheet keeps the shape every other failure on the page has.
  assert.equal(sheetFailure("not_found", "no such file"), "not_found: no such file");
  assert.equal(sheetFailure("dirty_worktree", "the session has uncommitted work"), "dirty_worktree: the session has uncommitted work");
  // A transport failure has no code, and the sheet prints its sentence without inventing a prefix for it.
  assert.equal(sheetFailure(null, "unreachable: Error: failed to fetch"), "unreachable: Error: failed to fetch");
  assert.notEqual(sheetFailure("git_not_directory", "x"), createFailure("git_not_directory", "x"));
});

// ---- the single machine's paths -------------------------------------------------------
//
// One machine, one API: every path the page spells goes straight to `/api/<rest>`. These are the rules `main.ts`
// cannot get wrong silently: a path with the wrong prefix is a 404.

test("an API path is the single machine's", () => {
  assert.equal(apiPath("sessions/abc"), "/api/sessions/abc");
  // A leading slash is the same path: one rule, so a caller cannot make a doubled separator.
  assert.equal(apiPath("/sessions/abc"), "/api/sessions/abc");
  assert.equal(apiPath("projects"), "/api/projects");
  assert.equal(apiPath("health"), "/api/health");
});

test("one session's routes are spelled once", () => {
  const id = "0123456789abcdef";
  assert.equal(sessionPath(id), `/api/sessions/${id}`);
  assert.equal(streamPath(id), `/api/sessions/${id}/events`);
});

test("a session's page names its id, and the address reads back", () => {
  const id = "0123456789abcdef";
  assert.equal(sessionHref(id), `/sessions/${id}`);
  // The pair round-trips, which is what makes a reload land on the same session's terminal.
  assert.equal(sessionIdFromPath(sessionHref(id)), id);
});

test("a session's action is spelled once", () => {
  const id = "0123456789abcdef";
  assert.equal(sessionActionPath(id, "resume"), `/api/sessions/${id}/resume`);
  // Every action is one shape, so the callers cannot disagree about the separator.
  for (const action of ["resume", "changes", "merge", "publish", "terminal"]) {
    assert.equal(sessionActionPath(id, action), `${sessionPath(id)}/${action}`, action);
  }
});

// ---- a lost stream -----------------------------------------------------------------------------

test("a stream lost to the machine says it stopped answering", () => {
  assert.match(STREAM_LOST, /stopped answering/);
});

// ---- the Retrospective screen's copy, paths and time rule (ADR-0211) ---------------------------

test("the retrospective paths and history addresses are the API's and the screen's", () => {
  assert.equal(retrospectPath(), "/api/retrospect");
  assert.equal(retrospectReportPath("20240607T081509Z"), "/api/retrospect/reports/20240607T081509Z");
  assert.equal(retrospectReportHref("20240607T081509Z"), "/retrospective/20240607T081509Z");
  // The report path encodes its stamp once, as every path's dynamic segment does.
  assert.equal(retrospectReportPath("a/b"), "/api/retrospect/reports/a%2Fb");
  assert.equal(retrospectReportHref("a/b"), "/retrospective/a%2Fb");
  assert.equal(RETRO_PATH, "/retrospective");
});

test("a report address carries only a fixed UTC stamp, and every other shape is not a report", () => {
  assert.equal(retroStampFromPath("/retrospective/20240607T081509Z"), "20240607T081509Z");
  for (const path of [
    "/retrospective",
    "/retrospective/",
    "/retrospective/not-a-stamp",
    "/retrospective/20240607T081509",
    "/retrospective/20240607T081509Z/extra",
    "/retrospective/20240607T081509Zx",
    "/sessions/20240607T081509Z",
  ]) {
    assert.equal(retroStampFromPath(path), null, path);
  }
});

test("the running text is shown only while a run is active, and it is inert copy", () => {
  assert.equal(RETRO_RUNNING_TEXT, "retrospective running...");
  assert.equal(retroRunningText(true), RETRO_RUNNING_TEXT);
  assert.equal(retroRunningText(false), null);
  // The remaining retrospective words are the screen's fixed labels.
  assert.equal(MENU_LABEL, "Menu");
  assert.equal(RETRO_MENU_LABEL, "Retrospective");
  assert.equal(RETRO_TITLE, "Retrospective");
  assert.equal(RETRO_RUN_LABEL, "Run retrospective");
  assert.equal(RETRO_NOTHING_NEW, "nothing new to analyze");
  assert.equal(RETRO_HISTORY_EMPTY, "No retrospectives yet.");
  assert.equal(RETRO_BACK_LABEL, "Back");
  assert.equal(RETRO_COPY_TICKET_LABEL, "Copy ticket");
  assert.equal(RETRO_COPIED_LABEL, "Copied");
  assert.equal(RETRO_COPY_FAILED, "the ticket could not be copied to the clipboard");
});

test("Run is disabled while a run is active or a POST is in flight", () => {
  assert.equal(retroRunDisabled(false, false), false);
  assert.equal(retroRunDisabled(true, false), true);
  assert.equal(retroRunDisabled(false, true), true);
  assert.equal(retroRunDisabled(true, true), true);
});

test("only the nothing_new answer has a sentence of its own", () => {
  assert.equal(retroOutcome("nothing_new"), RETRO_NOTHING_NEW);
  assert.equal(retroOutcome(null), null);
  assert.equal(retroOutcome("something_else"), null);
  assert.equal(retroOutcome(""), null);
});

test("a report's title trims, and falls back to its stamp when empty", () => {
  assert.equal(retroReportTitle({ stamp: "20240607T081509Z", title: "  A title  " }), "A title");
  assert.equal(retroReportTitle({ stamp: "20240607T081509Z", title: "" }), "20240607T081509Z");
  assert.equal(retroReportTitle({ stamp: "20240607T081509Z", title: "   " }), "20240607T081509Z");
});

test("a report's stamp is shown in the browser's local date and time, and invalid input is unchanged", () => {
  // Built from local getters, so the rule is measured without pinning a timezone.
  const at = new Date(Date.UTC(2024, 5, 7, 8, 15, 9));
  const pad = (value: number, width = 2): string => String(value).padStart(width, "0");
  const expected = `${pad(at.getFullYear(), 4)}-${pad(at.getMonth() + 1)}-${pad(at.getDate())} ${pad(at.getHours())}:${pad(at.getMinutes())}`;
  assert.equal(retroHistoryTime("20240607T081509Z"), expected);
  for (const invalid of ["not-a-stamp", "20240607T081509", "20241301T000000Z", ""]) {
    assert.equal(retroHistoryTime(invalid), invalid, invalid);
  }
});

test("a copy button's accessible name carries the finding heading", () => {
  assert.equal(retroCopyLabel("R1 — duplicated prompt"), "Copy ticket for R1 — duplicated prompt");
  assert.notEqual(retroCopyLabel("R1"), retroCopyLabel("R2"));
});

// ---- the Update sheet's copy, paths and rules (ADR-0212, ADR-0216) ----------------------------

function updateReport(overrides: Partial<UpdateReport> = {}): UpdateReport {
  return {
    status: "idle",
    commit: null,
    previous_commit: null,
    started_at: null,
    finished_at: null,
    message: null,
    ...overrides,
  };
}

test("the update paths are the API's and the sheet's words are fixed", () => {
  assert.equal(updatePath(), "/api/update");
  assert.equal(updateLogPath(), "/api/update/log");
  assert.equal(UPDATE_MENU_LABEL, "Update");
  assert.equal(UPDATE_TITLE, "Update");
  assert.equal(UPDATE_BUTTON_LABEL, "Update");
  assert.equal(UPDATE_IDLE_TEXT, "No update has run on this machine yet.");
  assert.equal(UPDATE_RUNNING_TEXT, "Update running...");
  assert.equal(UPDATE_SUCCEEDED_TEXT, "Update complete.");
  assert.equal(UPDATE_FAILED_TEXT, "Update failed.");
  assert.equal(
    UPDATE_ROLLED_BACK_TEXT,
    "Update failed and the previous version was restored.",
  );
  assert.equal(UPDATE_POLL_MS, 1500);
  assert.equal(UPDATE_LOG_LINES, 40);
});

test("the status line names waiting, every known status and a forward-compatible unknown word", () => {
  assert.equal(updateStatusText(null, true), UPDATE_RUNNING_TEXT);
  assert.equal(updateStatusText(updateReport({ status: "succeeded" }), true), UPDATE_RUNNING_TEXT);
  assert.equal(updateStatusText(null, false), UPDATE_IDLE_TEXT);
  assert.equal(updateStatusText(updateReport(), false), UPDATE_IDLE_TEXT);
  assert.equal(updateStatusText(updateReport({ status: "running" }), false), UPDATE_RUNNING_TEXT);
  assert.equal(
    updateStatusText(updateReport({ status: "succeeded" }), false),
    UPDATE_SUCCEEDED_TEXT,
  );
  assert.equal(updateStatusText(updateReport({ status: "failed" }), false), UPDATE_FAILED_TEXT);
  assert.equal(
    updateStatusText(updateReport({ status: "rolled_back" }), false),
    UPDATE_ROLLED_BACK_TEXT,
  );
  assert.equal(updateStatusText(updateReport({ status: "newer-word" }), false), UPDATE_FAILED_TEXT);
});

test("a commit line is short and hidden when there is no commit", () => {
  assert.equal(shortCommit(null), null);
  assert.equal(shortCommit(""), null);
  assert.equal(shortCommit("abc"), "abc");
  assert.equal(shortCommit("abcdef1234567890"), "abcdef1");
  assert.equal(updateCommitLine(null), null);
  assert.equal(updateCommitLine(updateReport()), null);
  assert.equal(updateCommitLine(updateReport({ commit: "" })), null);
  assert.equal(updateCommitLine(updateReport({ commit: "abcdef1234567890" })), "commit abcdef1");
  assert.equal(updatePreviousLine(null), null);
  assert.equal(updatePreviousLine(updateReport({ previous_commit: "def5678" })), "previous def5678");
  assert.equal(updatePreviousLine(updateReport({ previous_commit: "" })), null);
});

test("Update is disabled while a run is active, posting or waiting", () => {
  assert.equal(updateButtonDisabled(null, false, false), false);
  assert.equal(updateButtonDisabled(updateReport(), false, false), false);
  assert.equal(updateButtonDisabled(updateReport({ status: "succeeded" }), false, false), false);
  assert.equal(updateButtonDisabled(updateReport({ status: "failed" }), false, false), false);
  assert.equal(updateButtonDisabled(updateReport({ status: "running" }), false, false), true);
  assert.equal(updateButtonDisabled(updateReport({ status: "succeeded" }), true, false), true);
  assert.equal(updateButtonDisabled(updateReport({ status: "succeeded" }), false, true), true);
});

test("polling runs while waiting or while the report says running", () => {
  assert.equal(updatePolling(null, true), true);
  assert.equal(updatePolling(updateReport({ status: "running" }), false), true);
  assert.equal(updatePolling(updateReport({ status: "running" }), true), true);
  assert.equal(updatePolling(null, false), false);
  assert.equal(updatePolling(updateReport(), false), false);
  assert.equal(updatePolling(updateReport({ status: "succeeded" }), false), false);
  assert.equal(updatePolling(updateReport({ status: "failed" }), false), false);
});

test("the log tail keeps the last lines and preserves an empty log", () => {
  assert.equal(updateLogTail(""), "");
  assert.equal(updateLogTail("one\ntwo\n"), "one\ntwo\n");
  assert.equal(updateLogTail("one\ntwo\nthree", 2), "two\nthree");
  assert.equal(updateLogTail("one\ntwo\nthree", 0), "");
  const lines = Array.from({ length: UPDATE_LOG_LINES + 5 }, (_, index) => `line ${index}`);
  const tail = updateLogTail(lines.join("\n"));
  assert.equal(tail, lines.slice(5).join("\n"));
  assert.ok(!tail.includes("line 0\n"), "the head survived the bound");
});

test("the report message is trimmed and hidden when empty", () => {
  assert.equal(updateMessage(null), null);
  assert.equal(updateMessage(updateReport()), null);
  assert.equal(updateMessage(updateReport({ message: "   " })), null);
  assert.equal(updateMessage(updateReport({ message: "  deployed abc  " })), "deployed abc");
});

test("the repair path and label are the API's and the button's words", () => {
  assert.equal(updateRepairPath(), "/api/update/repair");
  assert.equal(UPDATE_REPAIR_BUTTON_LABEL, "Fix update");
});

test("repair is offered only for a failed or rolled-back update and not while waiting", () => {
  for (const status of ["failed", "rolled_back"]) {
    assert.equal(updateRepairVisible(updateReport({ status }), false), true, status);
    assert.equal(updateRepairVisible(updateReport({ status }), true), false, `${status} waiting`);
  }
  assert.equal(updateRepairVisible(null, false), false);
  assert.equal(updateRepairVisible(null, true), false);
  for (const status of ["idle", "running", "succeeded", "unknown"]) {
    assert.equal(updateRepairVisible(updateReport({ status }), false), false, status);
  }
});

const REPAIR_FOOTER =
  "Read $PI_CODING_AGENT_DIR/update/report.json and $PI_CODING_AGENT_DIR/update/update.log, diagnose and fix the update failure in /work, and commit the fix on the current branch.";

test("the repair message names every report field and both copied files", () => {
  const report = updateReport({
    status: "rolled_back",
    commit: "abcdef1234567890",
    previous_commit: "def5678901234567",
    message: "compose up failed",
  });
  assert.equal(
    updateRepairMessage(report),
    `The last update failed (status: rolled_back, commit: abcdef1234567890, previous commit: def5678901234567, message: compose up failed). ${REPAIR_FOOTER}`,
  );
});

test("the repair message stays complete with no report fields and omits blank ones", () => {
  assert.equal(updateRepairMessage(null), `The last update failed. ${REPAIR_FOOTER}`);
  assert.equal(
    updateRepairMessage(updateReport({ status: "failed", commit: "", previous_commit: "  ", message: "" })),
    `The last update failed (status: failed). ${REPAIR_FOOTER}`,
  );
  assert.equal(
    updateRepairMessage(
      updateReport({ status: "  failed \n ", commit: " abc ", previous_commit: null, message: " boom " }),
    ),
    `The last update failed (status: failed, commit: abc, message: boom). ${REPAIR_FOOTER}`,
  );
});

test("the repair message is one line with control characters turned into spaces", () => {
  const message = updateRepairMessage(
    updateReport({
      status: "rolled\r_back",
      commit: "abc\u001bdef",
      previous_commit: "def\u007fghi",
      message: "line one\nline two\t\u0007\u009b  three",
    }),
  );
  assert.doesNotMatch(message, /[\u0000-\u001f\u007f-\u009f]/, message);
  assert.equal(message.includes("\n"), false);
  assert.equal(message.includes("\r"), false);
  assert.equal(message.includes("\u001b"), false);
  assert.equal(message.endsWith("\r"), false, "the message ended with CR");
  assert.ok(message.includes("rolled _back"), message);
  assert.ok(message.includes("abc def"), message);
  assert.ok(message.includes("def ghi"), message);
  assert.ok(message.includes("line one line two three"), message);
});

// ---- the dictation terminal bar's copy, paths and rules ---------------------------------------

test("the dictation bar's named words are exact and its notice duration is fixed", () => {
  assert.equal(DICTATION_MIC_LABEL, "Hold to dictate");
  assert.equal(DICTATION_NOTICE_MS, 6000);
  assert.equal(
    DICTATION_MIC_DENIED_NOTICE,
    "microphone permission was denied, so dictation did not record",
  );
  assert.equal(
    DICTATION_BUSY_NOTICE,
    "another dictation is already recording on this machine",
  );
  assert.equal(DICTATION_EMPTY_NOTICE, "no speech was recognized, so nothing was inserted");
  assert.equal(DICTATION_FAILED_NOTICE, "dictation failed, so nothing was inserted");
  assert.equal(
    DICTATION_UNAVAILABLE_NOTICE,
    "dictation is unavailable right now, so nothing was inserted",
  );
  assert.equal(
    DICTATION_MAX_NOTICE,
    "dictation reached its maximum hold time, so recording stopped",
  );
  assert.equal(
    DICTATION_TERMINAL_GONE_NOTICE,
    "the terminal is no longer connected, so the dictated text was discarded",
  );
});

test("the dictation bar is visible only while the terminal is live", () => {
  for (const state of ["idle", "running"] as SessionState[]) {
    assert.equal(dictationBarVisible(state), true, state);
  }
  for (const state of ["starting", "stopped", "error", "deleting"] as SessionState[]) {
    assert.equal(dictationBarVisible(state), false, state);
  }
});

test("the dictation paths are the API's two endpoints", () => {
  assert.equal(dictationPath(), "/api/dictation");
  assert.equal(dictationStreamPath(), "/api/dictation/stream");
});

test("dictation error tokens map unavailable specially and everything else to failure", () => {
  assert.equal(dictationErrorNotice("unavailable"), DICTATION_UNAVAILABLE_NOTICE);
  assert.equal(dictationErrorNotice("failed"), DICTATION_FAILED_NOTICE);
  assert.equal(dictationErrorNotice("invalid_frame"), DICTATION_FAILED_NOTICE);
  assert.equal(dictationErrorNotice("busy"), DICTATION_FAILED_NOTICE);
  assert.equal(dictationErrorNotice("max_duration"), DICTATION_FAILED_NOTICE);
  assert.equal(dictationErrorNotice("other"), DICTATION_FAILED_NOTICE);
});

test("a pre-open refusal is classified from the status read", () => {
  assert.equal(dictationRefusalNotice(null), DICTATION_FAILED_NOTICE);
  assert.equal(dictationRefusalNotice(true), DICTATION_BUSY_NOTICE);
  assert.equal(dictationRefusalNotice(false), DICTATION_UNAVAILABLE_NOTICE);
});
