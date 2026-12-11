// The update screen's rules (ADR-0110, ADR-0158), tested without a browser.
//
// `npm test` is the only gate that can see a sentence, and no gate may need a browser, so everything the screen
// decides is a pure function in `web/src/service.ts` and is asserted here: the four reasons the button is withheld,
// the three states the one status line has, the rule that a **finished** run draws no lines at all (so a fresh visit
// draws none), the rule that a failure's block names the gate's failing line and the log it sends the reader to, the
// repair a refusal carries — the issue a session starts from, which of its two commands that issue's actor can run, a
// host's sentence, and the one command this machine can run — the rule that an accepted press takes the previous run's
// ending back rather than rendering it as this one, the body a press sends, and the candidate line the press is about.
//
// Run with `npm test` in `web/`: node 24's own runner, which strips the types. Like the other suites this file sits
// outside `src`, so `tsc --noEmit` does not typecheck it — but the gate runs it, and the extension in the
// `../src/service.ts` import is what node's ESM resolver requires.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  CANDIDATE_PATH,
  JOB_LINES_SHOWN,
  POLL_INTERVAL_MS,
  REPAIR_HOST_FACT,
  REPAIR_MACHINE_STATE,
  REPAIR_TREE_FACT,
  REPAIR_TREE_FACT_HOST,
  REPAIR_UNATTRIBUTED,
  REPAIR_VERB,
  REPAIR_VERB_HELP,
  SHORT_CANDIDATE,
  UPDATE_DRAINING,
  UPDATE_FOOT,
  UPDATE_FOOT_RUNNING,
  UPDATE_HELP,
  UPDATE_HUB,
  UPDATE_LABEL,
  UPDATE_NOTE,
  UPDATE_RUNNING,
  UPDATE_SCREEN_PATH,
  STATUS_FAILED,
  STATUS_LIVE,
  STATUS_RUNNING,
  UPDATE_PATH,
  candidateFacts,
  candidateText,
  detailBlockText,
  detailText,
  drawnReport,
  failedEnding,
  failureText,
  isThisRun,
  jobLines,
  jobRunning,
  repairBlockText,
  skippedText,
  updateBody,
  updateOffered,
  refusalSentence,
  statusLine,
  type Candidate,
  type Repair,
  type Report,
} from "../src/service.ts";

// The commit a promotion would make live, as the candidate route answers it.
const CANDIDATE: Candidate = {
  source: "/home/operator/holosmith-src",
  commit: "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c",
  tag: "v0.1.0",
};

// A job that never ran: what `GET /api/update` refuses with before a promotion, as the page holds it.
const NOTHING: Report | null = null;

// The report of a job under way, as the job's own seed writes it: `running`, dated, and nothing claimed.
function running(since = 1_700_000_000, lines: string[] = []): Report {
  return {
    state: "running",
    since,
    detail: null,
    log: { path: "/home/operator/.local/share/holosmith/update.log", lines },
  };
}

// The report of a job that ended with the state and the sentence the test names.
function ended(state: string, overrides: Partial<Report> = {}): Report {
  return {
    state,
    since: 1_700_000_000,
    detail: null,
    ...overrides,
  };
}

// ---- idle: no job, and the button ------------------------------------------------

test("a machine that has promoted nothing draws no status line, no lines and no detail, and offers the button", () => {
  // The `404 not_found` before any run is a `null` report here (`no_promotion`, the route's own sentence). There is
  // no status to announce, no lines and no ending: the screen is the candidate, the button and the way back.
  assert.equal(statusLine(false, NOTHING), null);
  assert.deepEqual(jobLines(NOTHING), []);
  assert.equal(detailText(NOTHING), null);

  const offered = updateOffered({
    role: "server",
    draining: false,
    running: false,
    candidate: candidateFacts({ ok: true, value: CANDIDATE }),
  });
  assert.deepEqual(offered, { allowed: true, sentence: null });
  assert.equal(UPDATE_LABEL, "Update");
});

test("the candidate line names the commit and the tag a press would send", () => {
  const sentence = candidateText(candidateFacts({ ok: true, value: CANDIDATE }));
  // `master`'s commit **and** its tag, and the cleanliness a candidate's existence implies: a dirty tree is the
  // route's refusal, not a candidate with a flag. The commit is abbreviated to git's own seven, which is what a phone
  // reads; the body a press sends carries it whole (`a press sends the commit the page rendered`).
  assert.ok(sentence.includes(CANDIDATE.commit.slice(0, 7)), sentence);
  assert.ok(sentence.includes(CANDIDATE.tag), sentence);
  assert.ok(sentence.includes("clean"), sentence);
});

// ---- the four reasons the button is withheld ---------------------------------------

test("a job under way withholds the button and says the job is the reason", () => {
  const offered = updateOffered({
    role: "server",
    draining: false,
    running: true,
    candidate: candidateFacts({ ok: true, value: CANDIDATE }),
  });
  assert.deepEqual(offered, { allowed: false, sentence: UPDATE_RUNNING });
});

test("a draining machine withholds the button even with a candidate in hand", () => {
  // The drain's sentence is the **whole** of how that fact reaches an operator: the screen draws no line of its own
  // about it (ADR-0158).
  const offered = updateOffered({
    role: "server",
    draining: true,
    running: false,
    candidate: candidateFacts({ ok: true, value: CANDIDATE }),
  });
  assert.deepEqual(offered, { allowed: false, sentence: UPDATE_DRAINING });
  assert.ok(UPDATE_DRAINING.includes("draining"), UPDATE_DRAINING);
});

test("a hub is refused as a hub, whatever its candidate read answered", () => {
  // The role comes first: "there is no candidate" about a hub would be a smaller fact than the reason, and the route
  // refuses that machine for the same reason (`hub_cannot_promote`).
  const offered = updateOffered({
    role: "hub",
    draining: false,
    running: false,
    candidate: candidateFacts({ ok: false, code: "update_disabled", message: "a hub promotes nothing" }),
  });
  assert.deepEqual(offered, { allowed: false, sentence: UPDATE_HUB });
});

test("no candidate withholds the button with the route's own sentence", () => {
  // `no_candidate` and `update_disabled` are a press's answers too, and each names its repair — so the page prints
  // the API's sentence rather than a second one that could drift from it.
  const noCandidate = "this machine has no candidate: … point that key at the checkout with `holosmith config edit`";
  assert.deepEqual(
    updateOffered({
      role: "server",
      draining: false,
      running: false,
      candidate: candidateFacts({ ok: false, code: "no_candidate", message: noCandidate }),
    }),
    { allowed: false, sentence: noCandidate },
  );
  const disabled = "this machine's `[update] enabled` config key is false, so no promotion may be started";
  assert.deepEqual(
    updateOffered({
      role: "server",
      draining: false,
      running: false,
      candidate: candidateFacts({ ok: false, code: "update_disabled", message: disabled }),
    }),
    { allowed: false, sentence: disabled },
  );

  // A refusal whose code the page has nothing to add to keeps it in front, as `copy.ts`'s `createFailure` does.
  assert.equal(
    refusalSentence({ code: "unreachable", sentence: "TypeError: fetch failed" }),
    "unreachable: TypeError: fetch failed",
  );
  assert.equal(refusalSentence({ code: "no_candidate", sentence: noCandidate }), noCandidate);
});

// ---- the one status line ------------------------------------------------------------

test("a running job's status line is the running sentence, and it is the one that spins", () => {
  assert.deepEqual(statusLine(false, running()), { text: STATUS_RUNNING, spinning: true });
  assert.equal(STATUS_RUNNING, "Update ongoing...");
});

test("a live run says the update is complete and names the way back to the machine", () => {
  assert.deepEqual(statusLine(false, ended("live")), { text: STATUS_LIVE, spinning: false });
  // The words are the press's route and not a reload: the gear's item is a `noop` on this screen, so the screen's facts
  // are drawn again by leaving (the mark, which is the list) and coming back (the gear) — ADR-0181 D1.
  assert.equal(STATUS_LIVE, "Update complete. Leave this screen and come back to see the machine it left behind.");
});

test("every ending that is not live is the failure sentence, and none of them spins", () => {
  // The four words a report carries, and one this build does not know: a report is a file, so a state from a newer
  // release is a reason to send the operator to the log rather than a throw.
  for (const state of ["refused", "could-not-verify", "failed", "something_new"]) {
    assert.deepEqual(
      statusLine(false, ended(state)),
      { text: STATUS_FAILED, spinning: false },
      state,
    );
  }
  assert.equal(STATUS_FAILED, "Update failed, see the log for more info.");
});

// ---- running: the job's lines -------------------------------------------------------

test("a running job has its own last lines", () => {
  const report = running(1_700_000_000, ["update: candidate: 0f1e2d at v0.1.0", "update: gate: started"]);
  assert.equal(jobRunning(report), true);
  assert.deepEqual(jobLines(report), [
    "update: candidate: 0f1e2d at v0.1.0",
    "update: gate: started",
  ]);
  // Nothing has ended, so the ending's own block says nothing.
  assert.equal(detailText(report), null);
});

test("the lines are the log's last few, and a job with none is no lines", () => {
  const many = Array.from({ length: JOB_LINES_SHOWN + 3 }, (_, index) => `line ${index}`);
  const shown = jobLines(running(1_700_000_000, many));
  assert.equal(shown.length, JOB_LINES_SHOWN);
  assert.equal(shown[shown.length - 1], `line ${JOB_LINES_SHOWN + 2}`);
  assert.deepEqual(jobLines(running()), []);
});

test("a fresh load of a finished run draws no lines, though the route still answers them", () => {
  // `truncate:` gives one log per promotion, and the file still holds the run that just ended when the page reads it
  // — so a tail is an answer, not a reason to draw it. The run is over, its lines are not the page's, and what says
  // how it ended is the status line and the run's own `detail`.
  const report = ended("failed", {
    detail: "the promotion ran and the new process did not answer `/api/health` within twenty seconds",
    log: {
      path: "/home/operator/.local/share/holosmith/update.log",
      lines: ["update: gate: started", "FAIL case_x/assertion", "update: failed"],
    },
  });
  assert.equal(jobRunning(report), false);
  assert.deepEqual(jobLines(report), []);
});

// ---- the ending's own block ---------------------------------------------------------

test("a failed promotion's ending is the run's own sentence, kept whole", () => {
  const detail = "the promotion ran and the new process did not answer `/api/health` within twenty seconds";
  const report = ended("failed", { detail });
  assert.deepEqual(statusLine(false, report), { text: STATUS_FAILED, spinning: false });
  assert.equal(detailText(report), detail);
});

// The sentence `scripts/deploy.sh` composes for a gate that did not verify — this run's own facts, with the gate's own
// output left in the log. `detail` is that composed sentence and never a tail: the script's header says so twice. This is
// the arm a gate that printed no recognisable red line still answers, and a report an older release's job wrote carries
// it too.
const GATE_REFUSED =
  "the gate ran and the tree failed it (exit 1), so nothing was promoted: nothing was asked of the machine — no smoke " +
  "run, no drain, nothing switched. Its `FAIL` line and the rest of what it printed are this run's log";

// The gate's own failing line — the field `scripts/deploy.sh` keeps from the gate's output — and the sentence a refusal
// quotes it in, which is the other arm of the same ending.
const GATE_FAILED_LINE = "FAIL case_gate_quick/real/exit expected '0', got '1'";
const GATE_REFUSED_QUOTING =
  "the gate ran and the tree failed it (exit 1), so nothing was promoted: nothing was asked of the machine — no smoke " +
  `run, no drain, nothing switched. The gate's own line is: ${GATE_FAILED_LINE}`;

const LOG_PATH = "/home/operator/.local/share/holosmith/update.log";

// The gate's `SKIP ` lines, as `scripts/deploy.sh` quotes them out of the gate's output into the report: one per case
// that measured nothing, in the gate's own order (ADR-0178). The sentence above them still states how many there were.
const SKIPPED_ONE = "SKIP case_container_mounts: no Docker daemon answers, so a mount was never reconciled";
const SKIPPED_TWO = "SKIP case_terminal_pane: no python3 to speak the pane's WebSocket with";

test("a refused gate's failing line is drawn above the run's sentence and the log's path", () => {
  // The reader's first question is which case broke, so the gate's own line is the block's first line — above the
  // sentence, which says what the refusal cost and where the rest of the gate's output is. One composition, in
  // `detailBlockText`, and `pre-wrap` keeps the three facts three lines.
  const report = ended("refused", {
    detail: GATE_REFUSED_QUOTING,
    gate: { failure: GATE_FAILED_LINE },
    log: { path: LOG_PATH, lines: [] },
  });
  assert.equal(failureText(report), GATE_FAILED_LINE);
  assert.equal(
    detailBlockText(report),
    `${GATE_FAILED_LINE}\n${GATE_REFUSED_QUOTING}\nThe run's log is ${LOG_PATH}`,
  );
  // A report with no failing line — a verified gate's `null`, an older release's absent `gate`, a blank string — draws
  // exactly the block it drew before the field existed, and never an empty first line.
  assert.equal(failureText(ended("refused")), null);
  assert.equal(failureText(ended("refused", { gate: { failure: null } })), null);
  assert.equal(failureText(ended("refused", { gate: { failure: "   " } })), null);
  assert.equal(
    detailBlockText(ended("refused", { detail: GATE_REFUSED, gate: { failure: null }, log: { path: LOG_PATH } })),
    `${GATE_REFUSED}\nThe run's log is ${LOG_PATH}`,
  );
  assert.equal(
    detailBlockText(ended("refused", { gate: { failure: "" }, log: { path: LOG_PATH } })),
    `The run's log is ${LOG_PATH}`,
  );
  // A failed run that is not a gate's refusal is the same block: the gate printed a line, so the phone reads it.
  assert.equal(
    detailBlockText(ended("failed", { gate: { failure: GATE_FAILED_LINE }, log: { path: LOG_PATH } })),
    `${GATE_FAILED_LINE}\nThe run's log is ${LOG_PATH}`,
  );
});

test("a refused gate's detail is drawn as its own block, with the log's path under it", () => {
  // The status line says "see the log", and the block is what makes that sentence point somewhere: a finished run draws
  // no lines (`jobLines`), so the path is the one fact about the log the page can still give. This report carries no
  // `gate.failure` — the shape an older release's job wrote and the one a gate that printed no red line leaves — so the
  // block is the two lines it has always been. The block is `pre-wrap`, and nothing is collapsed into one sentence.
  const report = ended("refused", { detail: GATE_REFUSED, log: { path: LOG_PATH, lines: [] } });
  assert.equal(detailText(report), GATE_REFUSED);
  assert.equal(detailBlockText(report), `${GATE_REFUSED}\nThe run's log is ${LOG_PATH}`);
  // A refused gate left the machine as it found it, so nothing withholds a second press: the candidate is still
  // there and the operator may press again once the tree is fixed.
  assert.deepEqual(
    updateOffered({
      role: "server",
      draining: false,
      running: false,
      candidate: candidateFacts({ ok: true, value: CANDIDATE }),
    }),
    { allowed: true, sentence: null },
  );
});

test("a gate's skipped lines are drawn verbatim and in order, and a gate that skipped nothing draws nothing", () => {
  // The count says a case measured nothing; these are the lines that say which case and why, and a phone reads them
  // without opening a log of fourteen thousand lines. They are the gate's own words, in the gate's own order, above the
  // run's sentence — the reader's first question is still which case broke, so the failing line would be above them.
  const log = { path: LOG_PATH, lines: [] };
  const report = ended("refused", {
    detail: GATE_REFUSED,
    gate: { failure: null, skipped: [SKIPPED_ONE, SKIPPED_TWO] },
    log,
  });
  assert.equal(skippedText(report), `${SKIPPED_ONE}\n${SKIPPED_TWO}`);
  assert.equal(
    detailBlockText(report),
    `${SKIPPED_ONE}\n${SKIPPED_TWO}\n${GATE_REFUSED}\nThe run's log is ${LOG_PATH}`,
  );
  assert.equal(
    detailBlockText(ended("refused", { gate: { failure: GATE_FAILED_LINE, skipped: [SKIPPED_ONE] }, log })),
    `${GATE_FAILED_LINE}\n${SKIPPED_ONE}\nThe run's log is ${LOG_PATH}`,
  );
  // The empty shapes, each drawing exactly the bytes the block drew before this field existed: `[]`, which is what a
  // gate that skipped nothing writes; `null`; and a report an older release's job wrote, which has no field at all.
  assert.equal(skippedText(ended("refused", { gate: { failure: null, skipped: [] } })), null);
  assert.equal(skippedText(ended("refused", { gate: { failure: null, skipped: null } })), null);
  assert.equal(skippedText(ended("refused", { gate: { failure: null } })), null);
  assert.equal(skippedText(NOTHING), null);
  for (const empty of [[], null] as (string[] | null)[]) {
    assert.equal(
      detailBlockText(ended("refused", { detail: GATE_REFUSED, gate: { failure: null, skipped: empty }, log })),
      `${GATE_REFUSED}\nThe run's log is ${LOG_PATH}`,
    );
  }
  // A verified run is the shape this field is on almost every time, and its block is unchanged: a `SKIP ` line on a
  // verified gate is drawn too, because the case that measured nothing is worth knowing about either way.
  assert.equal(detailBlockText(ended("live", { gate: { failure: null, skipped: [] } })), null);
  assert.equal(
    detailBlockText(ended("live", { gate: { failure: null, skipped: [SKIPPED_ONE] }, log })),
    SKIPPED_ONE,
  );
  // A file a hand wrote could carry an entry that is no line at all: an empty string, or spaces. They are dropped
  // rather than drawn as blank lines, so a ragged list draws what it has and never an empty line of its own.
  const ragged = {
    ...ended("failed", { log }),
    gate: { failure: null, skipped: [null, "", "   ", SKIPPED_TWO] },
  } as unknown as Report;
  assert.equal(skippedText(ragged), SKIPPED_TWO);
  assert.equal(detailBlockText(ragged), `${SKIPPED_TWO}\nThe run's log is ${LOG_PATH}`);
});

test("a failure names the log's path, and a state that is not a failure names none", () => {
  const log = { path: LOG_PATH, lines: [] };
  // A run that wrote no sentence still names the log it wrote, because that is where the run's output is.
  assert.equal(detailBlockText(ended("failed", { log })), `The run's log is ${LOG_PATH}`);
  assert.equal(
    detailBlockText(ended("could-not-verify", { detail: "the wrapper refused to start", log })),
    `the wrapper refused to start\nThe run's log is ${LOG_PATH}`,
  );
  // A report that names no log is its sentence alone, and one with neither draws no block at all.
  assert.equal(detailBlockText(ended("refused", { detail: "the gate answered 2" })), "the gate answered 2");
  assert.equal(detailBlockText(ended("refused")), null);
  // The two states that are not failures name no path even when the report carries one: a `live` machine has nothing
  // to look up, and a `running` job has not ended.
  assert.equal(detailBlockText(ended("live", { log })), null);
  assert.equal(detailBlockText(running(1_700_000_000, ["update: gate: started"])), null);
  // A word this build does not know is a newer release's failure, so it is a failure ending like the other three.
  assert.equal(failedEnding(ended("something_new")), true);
  assert.equal(failedEnding(ended("live")), false);
  assert.equal(failedEnding(running(1_700_000_000)), false);
  assert.equal(failedEnding(NOTHING), false);
});

test("a live candidate has no detail block, and whitespace is not a sentence", () => {
  assert.equal(detailText(ended("live")), null, "a live candidate has no refusal to explain");
  assert.equal(detailText(ended("refused", { detail: "   " })), null, "whitespace is not a sentence");
  assert.equal(detailBlockText(ended("live")), null);
  assert.equal(detailBlockText(ended("refused", { detail: "   ", log: { path: " ", lines: [] } })), null);
});

// ---- the refusal's repair -----------------------------------------------------------

// The report's `gate.repair` (ADR-0175): the class of a refusal, the case the gate named, the command that re-runs it,
// and the one verb a machine-state refusal names. `scripts/deploy.sh` derives all of them from the gate's ending and its
// red line; the screen says who can repair the refusal, and for the one class a session repairs it composes the issue
// the session would start from. The machine files nothing itself.
//
// `REPAIR_TREE` is deliberately the **older job's** shape: no `tier` and no `tree_replay`, which is what a report from a
// job before ADR-0177 carries, so the block the two of them draw together is the byte-for-byte old one. The
// variants below it are the same object one release later, where the gate also says which tier its case belongs to and
// hands over that tier's command — including the two words a gate before ADR-0179 printed.
const REPLAY = `cd '${CANDIDATE.source}' && scripts/verify-in-container.sh --case case_gate_quick`;
// The tree tier's own spelling of the same case: the gate, not the wrapper, which is what a session's container can run
// — it has no Docker daemon to hand one (ADR-0105 D6, ADR-0177).
const TREE_REPLAY = `cd '${CANDIDATE.source}' && scripts/verify.sh --case case_gate_quick`;
const REPAIR_TREE: Repair = {
  class: "tree fact",
  case: "case_gate_quick",
  replay: REPLAY,
  verb: null,
};
const REPAIR_TREE_SANDBOX: Repair = { ...REPAIR_TREE, tier: "sandbox", tree_replay: TREE_REPLAY };
const REPAIR_TREE_DAEMON: Repair = { ...REPAIR_TREE, tier: "daemon", tree_replay: TREE_REPLAY };
const REPAIR_TREE_NETWORK: Repair = { ...REPAIR_TREE, tier: "network", tree_replay: TREE_REPLAY };
const REPAIR_TREE_LEGACY_HOST: Repair = { ...REPAIR_TREE, tier: "host", tree_replay: TREE_REPLAY };
const REPAIR_TREE_UNKNOWN_TIER: Repair = { ...REPAIR_TREE, tier: null, tree_replay: TREE_REPLAY };
const REPAIR_HOST: Repair = { class: "host fact", case: null, replay: null, verb: null };
const REPAIR_MACHINE: Repair = {
  class: "machine state",
  case: null,
  replay: null,
  verb: "holosmith image build holosmith --force",
};
const REPAIR_UNNAMED: Repair = { class: "unattributed", case: null, replay: null, verb: null };

// A refused gate's report, carrying one repair object and the sentence a phone polls.
function refused(repair: Repair | null, overrides: Partial<Report> = {}): Report {
  return ended("refused", {
    candidate: CANDIDATE,
    detail: GATE_REFUSED_QUOTING,
    gate: { failure: GATE_FAILED_LINE, repair },
    log: { path: LOG_PATH, lines: [] },
    ...overrides,
  });
}

test("a tree fact draws the issue a session starts from", () => {
  // The next actor for a failed case is a session, and a session starts from a Linear issue: the title names the
  // candidate and the case, and the body carries every field the report already has. Nothing is filed by the app —
  // no request leaves the page — so this block is what makes filing one paste.
  const report = refused(REPAIR_TREE);
  assert.equal(
    repairBlockText(report),
    [
      REPAIR_TREE_FACT,
      `Title: update refused at ${CANDIDATE.commit.slice(0, SHORT_CANDIDATE)} (${CANDIDATE.tag}): case_gate_quick failed`,
      "Body:",
      `Candidate: ${CANDIDATE.commit} at ${CANDIDATE.tag}`,
      `Gate: ${GATE_FAILED_LINE}`,
      `Replay: ${REPLAY}`,
      `Log: ${LOG_PATH}`,
    ].join("\n"),
  );
  // The block is the detail block's last part, under the run's own sentence and the log's path, and it is not offered
  // a verb it does not carry.
  assert.equal(
    detailBlockText(report),
    [GATE_FAILED_LINE, GATE_REFUSED_QUOTING, `The run's log is ${LOG_PATH}`, repairBlockText(report)].join("\n"),
  );
  assert.equal(repairBlockText(report)?.includes(REPAIR_VERB), false);
});

test("a tree fact's tier decides which of the two commands the issue carries", () => {
  // The object names the tier as well as the command (ADR-0177, ADR-0179). A case a session's container can measure is
  // re-run with
  // the gate's own spelling; a case whose subject is a container, an image or a deployed machine is a host's, so the
  // wrapper's command — the one the promotion ran — is the one the issue carries, and the block says why. The issue is
  // the session's either way: the tier decides a command, not the work.
  assert.equal(
    repairBlockText(refused(REPAIR_TREE_SANDBOX)),
    [
      REPAIR_TREE_FACT,
      `Title: update refused at ${CANDIDATE.commit.slice(0, SHORT_CANDIDATE)} (${CANDIDATE.tag}): case_gate_quick failed`,
      "Body:",
      `Candidate: ${CANDIDATE.commit} at ${CANDIDATE.tag}`,
      `Gate: ${GATE_FAILED_LINE}`,
      `Replay: ${TREE_REPLAY}`,
      `Log: ${LOG_PATH}`,
    ].join("\n"),
  );
  assert.equal(
    repairBlockText(refused(REPAIR_TREE_DAEMON)),
    [
      REPAIR_TREE_FACT,
      REPAIR_TREE_FACT_HOST,
      `Title: update refused at ${CANDIDATE.commit.slice(0, SHORT_CANDIDATE)} (${CANDIDATE.tag}): case_gate_quick failed`,
      "Body:",
      `Candidate: ${CANDIDATE.commit} at ${CANDIDATE.tag}`,
      `Gate: ${GATE_FAILED_LINE}`,
      `Replay: ${REPLAY}`,
      `Log: ${LOG_PATH}`,
    ].join("\n"),
  );
  // A `network` case is a daemon case whose build fetches a pinned source: the same actor, so the same command.
  assert.equal(repairBlockText(refused(REPAIR_TREE_NETWORK))?.includes(`Replay: ${REPLAY}`), true);
  assert.equal(repairBlockText(refused(REPAIR_TREE_NETWORK))?.includes(REPAIR_TREE_FACT_HOST), true);
  // And a report a gate before ADR-0179 wrote says `host`, which is the answer under its older name.
  assert.equal(repairBlockText(refused(REPAIR_TREE_LEGACY_HOST))?.includes(`Replay: ${REPLAY}`), true);
  assert.match(REPAIR_TREE_FACT_HOST, /host/, "the sentence does not say whose command it is");
  assert.match(REPAIR_TREE_FACT_HOST, /Docker daemon/, "the sentence does not say why a session cannot run it");
  // A tier the candidate's gate could not answer is `null`, and the tree's command is still the one to hand over: it is
  // the command a session can run whatever the case's tier turns out to be.
  assert.equal(repairBlockText(refused(REPAIR_TREE_UNKNOWN_TIER))?.includes(`Replay: ${TREE_REPLAY}`), true);
  assert.equal(repairBlockText(refused(REPAIR_TREE_UNKNOWN_TIER))?.includes(REPAIR_TREE_FACT_HOST), false);
  // And the older job's report — neither field — is the block the first test in this group pins, byte for byte.
  assert.equal(repairBlockText(refused(REPAIR_TREE))?.includes(`Replay: ${REPLAY}`), true);
  assert.equal(repairBlockText(refused(REPAIR_TREE))?.includes(REPAIR_TREE_FACT_HOST), false);
});

test("a host fact names the host act and draws no issue", () => {
  // A pinned fetch that did not answer is a host's to repair by running the update again; a ticket is not what starts
  // that work, so there is no title, no body and no verb — one sentence, in the class's words.
  const block = repairBlockText(refused(REPAIR_HOST));
  assert.equal(block, REPAIR_HOST_FACT);
  assert.equal(block?.includes("Title:"), false);
  assert.equal(block?.includes(REPAIR_VERB), false);
  assert.match(REPAIR_HOST_FACT, /host/, "the class does not say who repairs it");
});

test("a repair the machine can run is drawn as the one command and what running it does", () => {
  // The exit-3 refusal's whole repair is one verb, and the screen says what pressing it would do: a rebuild of this
  // project's image from the candidate's lock, minutes, this machine's daemon, and a host act rather than the update.
  // The app runs nothing (ADR-0175), so the command is drawn as a line.
  const block = repairBlockText(refused(REPAIR_MACHINE));
  assert.equal(
    block,
    [REPAIR_MACHINE_STATE, `${REPAIR_VERB} ${REPAIR_MACHINE.verb}`, REPAIR_VERB_HELP].join("\n"),
  );
  assert.equal(block?.includes("Title:"), false, "a machine-state repair is not a session's issue");
  assert.match(REPAIR_VERB_HELP, /host act/);
  assert.match(REPAIR_VERB_HELP, /minutes/);
  assert.match(REPAIR_VERB_HELP, /daemon/);
});

test("a refusal that names nothing, and a class this build does not know, draw no issue", () => {
  // The fourth class: the gate failed or answered something unreadable and named nothing a reader can act on. One
  // sentence that says so, and the log above it is still the account of what failed.
  assert.equal(repairBlockText(refused(REPAIR_UNNAMED)), REPAIR_UNATTRIBUTED);
  // A class from a newer release is a word this build has no sentence for: no block, and the report's `detail` still
  // carries the ending.
  assert.equal(repairBlockText(refused({ ...REPAIR_UNNAMED, class: "something_new" })), null);
  // A verified gate's `repair` is `null`, and an older release's report has no such field: both draw exactly the block
  // they drew before the object existed.
  assert.equal(repairBlockText(ended("live", { gate: { failure: null, repair: null } })), null);
  assert.equal(repairBlockText(ended("refused", { gate: { failure: GATE_FAILED_LINE } })), null);
  assert.equal(
    detailBlockText(refused(null)),
    [GATE_FAILED_LINE, GATE_REFUSED_QUOTING, `The run's log is ${LOG_PATH}`].join("\n"),
  );
});

test("a hub has no report, so there is no repair block to draw", () => {
  // A hub answers `403 update_disabled` for every route that could have written a report, so the page has no report to
  // draw from and the hub's own sentence is the button's (`UPDATE_HUB`), not a block. The split is the report's: a
  // block exists only where a report does.
  assert.equal(repairBlockText(NOTHING), null);
  assert.equal(detailBlockText(NOTHING), null);
  assert.deepEqual(
    updateOffered({
      role: "hub",
      draining: false,
      running: false,
      candidate: candidateFacts({ ok: false, code: "update_disabled", message: "a hub promotes nothing" }),
    }),
    { allowed: false, sentence: UPDATE_HUB },
  );
});

// ---- the stale-report rule, and the press's own window ------------------------------

test("a report written before the press is the previous run, not this one", () => {
  const accepted = 1_700_000_100;
  // The job's own `since` is later than the `202`'s, because the unit is queued before its pass begins.
  assert.equal(isThisRun(accepted + 5, accepted), true);
  assert.equal(isThisRun(accepted, accepted), true);
  assert.equal(isThisRun(accepted - 60, accepted), false, "an older report is the previous promotion");
  // A report the previous release's job wrote carries no `since` at all: this page cannot date it, so it is not this
  // run either.
  assert.equal(isThisRun(undefined, accepted), false);
  assert.equal(isThisRun(null, accepted), false);
});

test("an accepted press clears what was drawn: the previous run's ending is not this one's", () => {
  // The window `http/update.rs` names: the `202` carries the instant the page pressed, and the report still holds the
  // previous promotion. The status line says the job is ongoing, and the previous ending's detail and lines are not
  // drawn — the page draws from the report of **this** run, and while it has none it draws nothing from the last one.
  const previous = ended("failed", {
    detail: "the previous attempt did not answer `/api/health`",
    log: { path: "/home/operator/.local/share/holosmith/update.log", lines: ["update: dying"] },
  });
  assert.deepEqual(statusLine(true, previous), { text: STATUS_RUNNING, spinning: true });
  assert.equal(drawnReport(true, previous), null, "the previous run's ending is not what this run draws");
  assert.deepEqual(jobLines(drawnReport(true, previous)), [], "the previous run's lines are not drawn");
  assert.equal(detailText(drawnReport(true, previous)), null, "the previous run's sentence is not drawn");
  // With no press accepted there is nothing to clear: the report the page holds is the one it draws.
  assert.equal(drawnReport(false, previous), previous);

  // And a press that is refused is not this window at all: nothing was accepted, so the report the page already holds
  // stays drawn — a refusal must not hide a live job's lines.
  const underWay = running(1_700_000_000, ["update: gate: started"]);
  assert.deepEqual(statusLine(false, underWay), { text: STATUS_RUNNING, spinning: true });
  assert.deepEqual(jobLines(underWay), ["update: gate: started"]);
  // Once this run's own report arrives, its lines are the page's.
  assert.deepEqual(jobLines(running(1_700_000_000, ["update: candidate: 0f1e2d"])), [
    "update: candidate: 0f1e2d",
  ]);
});

test("a press sends the commit the page rendered", () => {
  // The route compares the body against `master`'s now, so a commit that landed while the page was open is a `422`
  // rather than a promotion of a tree nobody saw.
  assert.deepEqual(JSON.parse(updateBody(CANDIDATE.commit)), { commit: CANDIDATE.commit });
  assert.ok(updateBody(CANDIDATE.commit).includes(CANDIDATE.commit));
  // The line the page drew is the abbreviated one, and the body is the full id: the two are read from one value, so a
  // body built from the sentence would send a commit `git` cannot resolve.
  const line = candidateText({ found: true, candidate: CANDIDATE });
  assert.equal(line.includes(CANDIDATE.commit.slice(0, 7)), true, line);
  assert.equal(line.includes(CANDIDATE.commit), false, "the page drew the whole commit");
});

// ---- the screen, the paths and the card --------------------------------------------

test("the screen is a path in the app and two routes on the machine", () => {
  assert.equal(UPDATE_SCREEN_PATH, "/update");
  assert.equal(UPDATE_PATH, "/api/update");
  assert.equal(CANDIDATE_PATH, "/api/update/candidate");
  // One poll per few seconds: a gate prints a line every few seconds, and the report is a file.
  assert.equal(POLL_INTERVAL_MS, 3000);
  // The screen says "update" in every sentence an operator reads; the machine and the script keep the word
  // "promotion", which is what this file's own identifiers still say.
  for (const sentence of [
    UPDATE_LABEL,
    UPDATE_HELP,
    UPDATE_NOTE,
    UPDATE_FOOT,
    UPDATE_FOOT_RUNNING,
    STATUS_RUNNING,
    STATUS_LIVE,
    STATUS_FAILED,
  ]) {
    assert.doesNotMatch(sentence, /promot/i, sentence);
  }
});
