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
  AWAY_DETAIL,
  CI_WARNING,
  CLOSE_LABEL,
  DEFAULT_THINKING,
  DELETE_LABEL,
  DELETE_TITLE,
  DELETING_NOTICE,
  DIRTY_MERGE_REASON,
  DOT_COUNT,
  ERROR_NOTICE,
  FORCED_DELETE_LABEL,
  INTERRUPTED_NOTICE,
  KEEP_LABEL,
  LIVE_STATES,
  LOCAL_HOST,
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
  RUNNING_MERGE_REASON,
  STARTING_NOTICE,
  STREAM_LOST,
  STOPPED_NOTICE,
  STRATEGIES as STRATEGY_WORDS,
  THINKING_OPTIONS,
  UPSTREAM_CODES,
  apiPath,
  autoResumeOnEnter,
  awaySentence,
  ciWarning,
  conflictLine,
  countsLine,
  countsText,
  createFailure,
  createOffered,
  createTargets,
  deleteQuestion,
  deleteSessionLabel,
  deletedNotice,
  diffPath,
  dotIndex,
  drainText,
  FETCH_UNANSWERED_NOTICE,
  fileLine,
  forwards,
  hostLabel,
  isAwayCode,
  isLocalRow,
  keepsScreen,
  mergeBlocked,
  mergedNotice,
  ownLabel,
  paneText,
  preselectedTarget,
  GIT_URL_PLACEHOLDER,
  PROJECT_NAME_PLACEHOLDER,
  cloneHint,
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
  rowHostLabel,
  rowMeta,
  sessionActionPath,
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
  unsavedWorkNotice,
  uptimeText,
  type Changes,
  type Kept,
  type SessionState,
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

test("a row that does not carry the class key is a machine with no class, not a download that did not answer", () => {
  // `status_fetch` is this release's key, and a hub forwards a peer's rows byte for byte: a machine still on the
  // previous release answers an `error` row with no such key, so the screen reads `undefined` where it reads `null`
  // from its own. Both are "no class" — read as a class, every one of that machine's failures would say a download did
  // not answer, which is the one wrong sentence this rule can produce.
  const absent = paneText({ status: "error", reason: "the host did not answer", draining: false });
  assert.equal(absent.sentence, ERROR_NOTICE, "a row with no class key drew the fetch sentence");
  assert.equal(absent.detail, "the host did not answer", "the machine's own sentence left the box");
  // The two spellings of "no class" are one sentence, so a peer's absent key and this machine's `null` cannot drift.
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
  // session that is still `idle` on a draining machine is about to stop under the operator. The update screen stopped
  // drawing the line and says the fact in its why-the-button-is-off sentence (ADR-0158); a session's screen still
  // draws `drainText`'s, and this is the same function's answer.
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

test("entering a stopped or failed session's screen resumes it, on this machine only", () => {
  // The two states the transition table resumes from, and the entry is the same request the box offers as a press.
  for (const status of ["stopped", "error"] as SessionState[]) {
    assert.equal(autoResumeOnEnter({ status, local: true, draining: false }), true, status);
  }
  for (const status of ["starting", "idle", "running", "deleting"] as SessionState[]) {
    assert.equal(autoResumeOnEnter({ status, local: true, draining: false }), false, status);
  }
  // A hub forwards a request and not a terminal, so a peer's resume would start a container this screen cannot show.
  assert.equal(autoResumeOnEnter({ status: "stopped", local: false, draining: false }), false);
  // A draining machine refuses every POST with `draining`, and it is about to restart; a reload after it resumes.
  assert.equal(autoResumeOnEnter({ status: "stopped", local: true, draining: true }), false);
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
  // The machine's own failure, and the two a hub answers for a peer it could not reach.
  const transient: [string, number][] = [
    ["internal", 500],
    ["upstream_unreachable", 502],
    ["upstream_timeout", 504],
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
    attempts: 1,
    code: "cap_reached",
    message: "this machine already runs the maximum number of live sessions and none of them is idle",
    reason: null,
  });
  assert.match(refused.sentence, /refused/);
  assert.match(refused.sentence, /one attempt/);
  assert.equal(
    refused.detail,
    "cap_reached: this machine already runs the maximum number of live sessions and none of them is idle",
  );
  // Every attempt the ladder allowed failed the same way, and the sentence says how many that was.
  const thrice = resumeFailure({
    attempts: 3,
    code: "internal",
    message: "the server could not complete the request",
    reason: null,
  });
  assert.match(thrice.sentence, /3 attempts/);
  assert.match(thrice.detail as string, /^internal: /);
  // The failure the dialog exists for: every POST was accepted and the row went `error` anyway, so there is no code at all
  // and the machine's words are the row's whole reason — several lines of them, which the dialog does not clip.
  const tail = "error: no turn will run\nstack: frame 3\nstack: frame 0";
  const failed = resumeFailure({ attempts: 1, code: null, message: null, reason: tail });
  assert.match(failed.sentence, /did not come back/);
  assert.match(failed.sentence, /one attempt/);
  assert.match(failed.sentence, /reason is below/);
  assert.equal(failed.detail, tail);
  // Nothing to quote: no code and no reason is one sentence and no second half, and the sentence does not promise one.
  const silent = resumeFailure({ attempts: 2, code: null, message: null, reason: null });
  assert.equal(silent.detail, null);
  assert.doesNotMatch(silent.sentence, /below/);
  // A refusal with no sentence, and a blank reason, are the same rule: neither becomes an empty line.
  assert.equal(
    resumeFailure({ attempts: 1, code: "draining", message: null, reason: "  \n " }).detail,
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

// The confirmation in front of a row's delete (ADR-0133), in the design's words: the sentence names the session,
// because the sheet covers the list, and the things it promises to take away are in the order the request does them —
// the stop, the container, the worktree.
test("the delete question names the session and what goes, in the order the delete does it", () => {
  const question = deleteQuestion("auth-refresh");
  const at = (text: string): number => {
    const index = question.indexOf(text);
    assert.ok(index >= 0, `the question does not name ${text}: ${question}`);
    return index;
  };
  const stopped = at("stopped");
  const container = at("container");
  const worktree = at("worktree");
  assert.ok(stopped < container, question);
  assert.ok(container < worktree, question);
  // The session is named, and the last thing the sentence says is that the request cannot be undone.
  assert.match(question, /^auth-refresh will be stopped/, question);
  assert.match(question, /can't be undone\.$/, question);
  // No word about forcing: the sentence is unchanged by the sheet's third button, which is what a refusal earns
  // rather than what the question offers (ADR-0164).
  assert.doesNotMatch(question, /force|\?/, question);
  // A second session's sentence is a different sentence: nothing here is a constant with a name pasted on.
  assert.notEqual(deleteQuestion("hs-loki"), question);
});

test("the buttons are words, and the trash names the row it would delete", () => {
  assert.equal(DELETE_LABEL, "Delete session");
  assert.equal(KEEP_LABEL, "Keep session");
  assert.notEqual(KEEP_LABEL, DELETE_LABEL);
  // A screen reader hears one button per row: the id is part of the accessible name, and "Delete session" is
  // what the shipped bundle is grepped for.
  const label = deleteSessionLabel("0123456789abcdef");
  assert.equal(label, "Delete session 0123456789abcdef");
  assert.match(label, /\b0123456789abcdef\b/, label);
});

// The delete sheet's third button, which only a refusal reveals: it is the word ADR-0133 used, and it is what sends
// the same request with `?force=true` (ADR-0164). A button that discards uncommitted work must not read as the ordinary
// delete, so it is not the first button's words either.
test("the forced delete is its own word, and not the ordinary button's", () => {
  assert.equal(FORCED_DELETE_LABEL, "Delete anyway");
  assert.notEqual(FORCED_DELETE_LABEL, DELETE_LABEL);
  assert.notEqual(FORCED_DELETE_LABEL, KEEP_LABEL);
  assert.match(FORCED_DELETE_LABEL, /anyway/, FORCED_DELETE_LABEL);
});

test("a refused snapshot keeps the machine's explanation and drops its advice", () => {
  // The envelope's own message names the snapshot's cause and then ends "repeat the delete with `?force=true` to
  // discard it". The advice is the sheet's *Delete anyway*, so the notice is the cause alone — and it is cut at the
  // advice rather than split on `;`, because the cause is git's own words and may hold a semicolon or a path with a
  // `?` in it.
  const envelope =
    "the session's uncommitted work could not be snapshotted, so the session was not deleted: fatal: not a git repository; a path with ? in it; repeat the delete with `?force=true` to discard it";
  const notice = unsavedWorkNotice(envelope);
  assert.match(notice, /could not be snapshotted/, notice);
  assert.match(notice, /was not deleted/, notice);
  // The cause survives whole, semicolon and question mark included: the old rule's clause filter ate exactly these.
  assert.match(notice, /fatal: not a git repository; a path with \? in it/, notice);
  assert.equal(
    notice,
    "the session's uncommitted work could not be snapshotted, so the session was not deleted: fatal: not a git repository; a path with ? in it",
    notice,
  );
  assert.doesNotMatch(notice, /force/, notice);
  // A message with no advice in it is the message: the rule cuts where the advice starts and rewrites nothing.
  const plain = "the session's uncommitted work could not be snapshotted, so the session was not deleted";
  assert.equal(unsavedWorkNotice(plain), plain);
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

test("a row's line is the machine, the state and the age, and a local row names this machine", () => {
  const now = 1_700_000_000;
  assert.equal(rowMeta("hs-thor", "running", now - 12 * 60, now), "hs-thor · running · 12m");
  assert.equal(rowMeta(LOCAL_HOST, "error", now - 30 * 3_600, now), "local · failed · yesterday");
  // A machine with a name of its own prints it; one with none is `local`, and the "· this machine" half of a
  // multi-machine picker's label has no place in a one-line row.
  assert.equal(rowHostLabel(LOCAL_HOST, "workshop"), "workshop");
  assert.equal(rowHostLabel(LOCAL_HOST, ""), LOCAL_HOST);
  assert.equal(rowHostLabel("hs-loki", "workshop"), "hs-loki");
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

// The sentence under the address is where the checkout lands, and it is `projects/<name>` until there is a name to
// print — the design's empty frame prints the placeholder, and the filled one prints the typed name.
test("the address's sentence follows the name that was typed", () => {
  assert.match(cloneHint(""), /^Cloned into projects\/<name>\./);
  assert.match(cloneHint("atlas-web"), /^Cloned into projects\/atlas-web\./);
  for (const name of ["", "atlas-web"]) {
    assert.match(cloneHint(name), /Leave empty to use a checkout that is already there\.$/, name);
  }
});

// One path segment, because the checkout is `projects/<name>`: a name carrying a separator invents a directory outside
// the projects root, `.` and `..` are the two names spelled like one that leave it, and past 255 characters the
// directory name no longer fits what a filesystem takes for one. An empty name is not a refusal — the press is off
// until a character is typed — so `""` answers `null` here like a good name does. The rule is
// `crates/holosmith/src/projects.rs`'s `name_is_valid`, copied, so these are its cases.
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

test("a project list is the names the list knows, and one name when it knows none", () => {
  assert.deepEqual(projectOptions([]), ["holosmith"]);
  assert.deepEqual(projectOptions(["hs-b", "hs-a"]), ["hs-b", "hs-a"]);
  // One name per project, in the order the machine answered them: two sessions in one project are one option.
  assert.deepEqual(projectOptions(["hs-a", "hs-b", "hs-a"]), ["hs-a", "hs-b"]);
  assert.deepEqual(projectOptions(["", "hs-a"]), ["hs-a"]);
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
  // A transport failure has no code, and the sheet prints its sentence without inventing a prefix for it.
  assert.equal(sheetFailure(null, "unreachable: Error: failed to fetch"), "unreachable: Error: failed to fetch");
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

test("uptime reads as hours and minutes", () => {
  assert.equal(uptimeText(0), "up 0m");
  assert.equal(uptimeText(90), "up 1m");
  assert.equal(uptimeText(3600), "up 1h 0m");
  assert.equal(uptimeText(3660), "up 1h 1m");
});

test("which roles forward another machine's requests", () => {
  // A `server` forwards nothing, so the page shows it its own data only (ADR-0074). The other two are front doors.
  assert.equal(forwards("hub"), true);
  assert.equal(forwards("both"), true);
  assert.equal(forwards("server"), false);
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

// ---- the model a create starts from -------------------------------------------------------

// ---- the machine the form's facts belong to ------------------------------------------------------------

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
  // Anything else keeps the envelope's own shape: the code in front of the machine's sentence.
  assert.equal(awaySentence("not_found", "no such host"), "not_found: no such host");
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
