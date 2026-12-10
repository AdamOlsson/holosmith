// The update screen's rules (ADR-0110, ADR-0158): the commit a press would make live, the one button, the status line
// beside it, and the run's lines while it runs.
//
// The screen is the app's word for what the machine and `scripts/deploy.sh` call a **promotion**: an operator is
// updating this machine, so every sentence here says "update" and nothing in the artifact or the script changes.
//
// `main.ts` turns these answers into nodes and decides nothing, and `web/test/service.test.ts` is the only gate that
// can see a sentence — `npm test`, with no browser, so every branch here is a pure function of plain values. The clock
// is not read here either: the two times a rule compares are arguments (`isThisRun`'s `since` and `accepted`), which is
// what makes a report's dates testable.
//
// The screen exists for **one wait**: a press is not a request that answers, it is a job whose progress is a log file,
// so the page's work is making that wait legible — the candidate the button would send, one status line, the run's own
// last lines while it runs, and the run's `detail` when it ends. The log is **one run's** (`update.rs`'s `truncate:`):
// a finished run's lines are not drawn at all — its `detail`, and the log's path when it failed, are — and a fresh
// visit to a machine with no job under way shows none.
//
// Two things are **not** here: the checkout's own refusal sentences (`candidate::Refusal`'s, which the route answers
// with and which a press would answer with — one spelling of "why there is no candidate", and its repair is a
// command the operator runs on the machine) and the report's shape (`scripts/deploy.sh --report`, which the route
// relays as the file's own bytes).
//
// No state, no I/O, no DOM.

// The screen's own address, and the two routes it reads and posts to — which are two paths, because a press and its
// job's record are one route and the candidate is another. Spelled once, here: `copy.ts` keeps the other screens'
// paths, and a path spelled twice is a read that 404s in one place.
export const UPDATE_SCREEN_PATH = "/update";
export const UPDATE_PATH = "/api/update";
export const CANDIDATE_PATH = "/api/update/candidate";

// How often the page re-reads the job while one is under way. Three seconds because the job's own record is a file
// and a gate prints a line every few seconds: faster is a poll with nothing new in it, slower reads as a page that
// stopped.
export const POLL_INTERVAL_MS = 3000;

// How many of the log's last lines the screen shows. More than a phone screen and fewer than the route's hundred: the
// lines are what a run is doing, and the whole log is the file's, at the path the job names.
export const JOB_LINES_SHOWN = 12;

// How much of the candidate's commit a phone reads: git's own abbreviation length, which is what `git log --oneline`
// prints and what an operator recognises. The full id is the body a press sends, never this line.
export const SHORT_CANDIDATE = 7;

// The commit a press would make live, as `GET /api/update/candidate` answers it. `source` is the checkout it was
// read from, rendered as a string by the route: it is the machine's fact and the page only prints it.
export type Candidate = { source: string; commit: string; tag: string };

// What the page knows about the candidate: the commit a press would send, or the refusal and the sentence that says
// why there is none. One value rather than a candidate and a refusal that could disagree.
export type CandidateFacts =
  | { found: true; candidate: Candidate }
  | { found: false; code: string; sentence: string };

// One job, as `GET /api/update` answers it: the report file's own object plus the log's last lines. Only the fields
// this screen draws are declared — the report has more (`candidate`, `artifact`, `steps` and the rest of `gate`), and a
// type that named them would be a second spelling of a shape the file owns. The one field of `gate` that is here is
// `failure`: the gate's own red line — the assertion, or the test whose block panicked — which `scripts/deploy.sh`
// copies out of the gate's output into the report because it is the line a refusal's reader would otherwise open a
// log of fourteen thousand lines to find, and draws above the status line (ADR-0166). The log keeps that line, and
// everything else the gate printed is still the log's.
//
// `since` is `number | null` because a report the **previous** release's job wrote carries no `since` at all: that
// run's start is unknown to this page, and a client that defaulted it would render the previous run as this one.
export type Report = {
  state: string;
  since?: number | null;
  detail: string | null;
  gate?: { failure: string | null } | null;
  log?: { path: string; lines: string[] };
};

// ---- the sentences -----------------------------------------------------------------------------

// The button's one word.
export const UPDATE_LABEL = "Update";

// What the button does, beside it, while there is no run to describe.
export const UPDATE_HELP = "Runs the gate, then switches this machine's release.";

// The line under the press, before it is made: what the restart costs the sessions that are idle.
export const UPDATE_NOTE = "Idle sessions are stopped for the restart and resume on the next boot.";

// The paragraph at the foot of the screen: the same fact as `UPDATE_NOTE`, said about the job rather than the sessions
// — the run outlives the restart because it is a unit of its own. While a run is going the foot says what the page is
// doing with the log instead, because that is the reader's question then.
export const UPDATE_FOOT =
  "The update is asked of this machine and runs in a transient unit, so it outlives the restart it performs.";
export const UPDATE_FOOT_RUNNING =
  "The page reads the run's log until it ends. Reload after the restart to see the machine it left behind.";

// The status line beside the button, one sentence per ending (ADR-0158): what a phone needs is whether the run is
// still going and how it ended. The wait is not stated before the press any more — that paragraph went with the rest
// of the screen's prose — and the running sentence carries no duration, because no rule here knows one.
export const STATUS_RUNNING = "Update ongoing...";
export const STATUS_LIVE = "Update complete, reload the page.";
export const STATUS_FAILED = "Update failed, see the log for more info.";

// Why the button is off. Three of them are the page's own facts — a machine that refuses the route at all, one that is
// draining, one with a job already under way — and the rest are the route's sentences, passed through below. The drain
// is one of them and only one: the screen draws no line of its own about it, so in the one arm that answers it — a
// machine that is not a hub and has no job under way — this sentence is the whole of how the fact reaches an operator
// (ADR-0158).
export const UPDATE_HUB =
  "this machine is a hub: it has no release tree and no Docker to run the gate in, so an update is asked of a server";
export const UPDATE_DRAINING =
  "this machine is draining for a restart, so it takes no new work and starts no update until it comes back";
export const UPDATE_RUNNING =
  "an update is already under way on this machine: the page shows its lines until it ends";

// One sentence for a refusal the page has to show, in the API's own words — `no_candidate` and `update_disabled` are
// a press's answers too, and each names the repair (`holosmith config edit`, the config key and the restart). A code
// a page has nothing to add to keeps its word in front, as `copy.ts`'s `createFailure` does for a create's project
// codes: `unreachable` and `internal` are the operator's next question, not a sentence to read twice.
export function refusalSentence(refusal: { code: string; sentence: string }): string {
  const known = refusal.code === "no_candidate" || refusal.code === "update_disabled";
  return known ? refusal.sentence : `${refusal.code}: ${refusal.sentence}`;
}

// ---- what the page says ------------------------------------------------------------------------

// The candidate: `master`'s commit and the tag it describes itself with, or the refusal's own sentence. A candidate
// is only ever a **clean** checkout on `master` (`candidate::resolve` refuses anything else), so "the tree is clean"
// is a fact of the value's existence rather than a second check: a dirty tree is a refusal, with the files named.
export function candidateText(facts: CandidateFacts): string {
  if (!facts.found) {
    return refusalSentence(facts);
  }
  return `\`master\` is ${facts.candidate.commit.slice(0, SHORT_CANDIDATE)} (${facts.candidate.tag}), and the tree is clean`;
}

// Whether the page offers the button, and the one sentence that says why not: the control is drawn and disabled rather
// than hidden, because the reason is what the operator needs — the shape every offered action on the app's screens has
// (`createOffered`, `resumeOffered`, `hostForceOffered`).
//
// The order is the machine's own facts first (a hub promotes nothing whatever it says, then a job already running,
// then the drain), and the candidate last: a machine that could not start a promotion at all is the sentence that
// answers the question, and "there is no candidate" about a hub would be a smaller fact than the reason.
export function updateOffered(facts: {
  role: string;
  draining: boolean;
  running: boolean;
  candidate: CandidateFacts;
}): { allowed: boolean; sentence: string | null } {
  if (facts.role === "hub") {
    return { allowed: false, sentence: UPDATE_HUB };
  }
  if (facts.running) {
    return { allowed: false, sentence: UPDATE_RUNNING };
  }
  if (facts.draining) {
    return { allowed: false, sentence: UPDATE_DRAINING };
  }
  if (!facts.candidate.found) {
    return { allowed: false, sentence: refusalSentence(facts.candidate) };
  }
  return { allowed: true, sentence: null };
}

// The body a press posts: the commit **the page rendered**, not one read again. The route compares it against
// `master`'s now, so a commit that landed while the page was open is a `422` rather than an update nobody saw.
export function updateBody(commit: string): string {
  return JSON.stringify({ commit });
}

// ---- the job -----------------------------------------------------------------------------------

// Whether the report the page holds is the run it pressed for.
//
// `since` is the `202`'s, and the report's is the instant the job's pass began, which is later — so a report written
// **before** the one the page accepted is the previous promotion's ending, and rendering it as this run's is the
// window `http/update.rs`'s header describes. A report with no `since` at all is a previous **release**'s job, which
// this page cannot date: it is not this run either.
export function isThisRun(since: number | null | undefined, accepted: number): boolean {
  return typeof since === "number" && since >= accepted;
}

// Whether a job is under way, from the report alone: `running` is the job's own first write, so this is true of a job
// this page never pressed (one a command or another phone started) and of a job whose process was killed — which
// leaves `running` in place until the next run writes its seed.
export function jobRunning(report: Report | null): boolean {
  return report !== null && report.state === "running";
}

// What the page draws from the report it holds: the report of **this** run, or `null` while an accepted press has no
// report of its own yet. A press clears the previous run's lines, `detail` and ending from the page by making
// `waiting` true — and a **refused** press leaves `accepted` null, so nothing is cleared and a job already under way
// keeps its lines on the screen (`http/update.rs`'s window, seen from the page's side).
export function drawnReport(waiting: boolean, report: Report | null): Report | null {
  return waiting ? null : report;
}

// The status line beside the button: the run's own word while it is going and how it ended, or `null` for a machine
// this page has heard no job from. `waiting` is the `202` the page has not seen a report for yet: the job exists and
// its first line has not been written, so the line says it is ongoing rather than rendering the previous run's ending
// as this one (`http/update.rs`'s window). A state this build does not know is a report from a newer release, which is
// a failure to read rather than a reason to throw: a phone is told to look at the log, which is where the new word
// would be explained.
export function statusLine(
  waiting: boolean,
  report: Report | null,
): { text: string; spinning: boolean } | null {
  if (waiting) {
    return { text: STATUS_RUNNING, spinning: true };
  }
  if (report === null) {
    return null;
  }
  if (report.state === "running") {
    return { text: STATUS_RUNNING, spinning: true };
  }
  if (report.state === "live") {
    return { text: STATUS_LIVE, spinning: false };
  }
  return { text: STATUS_FAILED, spinning: false };
}

// The run's lines, newest last, capped at what a screen holds — and **only while the report says `running`**. A
// finished run's log is still on the disk the route reads (the file holds that one run until the next unit start), so
// this rule is what a fresh visit to a finished run draws no lines from; a job that has printed nothing yet, or one
// whose log this page could not read, is no lines rather than a sentence.
export function jobLines(report: Report | null): string[] {
  if (report === null || !jobRunning(report)) {
    return [];
  }
  return (report.log?.lines ?? []).slice(-JOB_LINES_SHOWN);
}

// The report's `detail`: the sentence the run wrote for its own ending — this run's own facts, composed by
// `scripts/deploy.sh`, and never a tail of a child's output. It is the one place that says what to do next: a refused
// gate's sentence names the exit status and quotes the gate's own failing line, and a refusal whose gate printed no
// recognisable line keeps the older sentence, which sends the reader to the log instead. The log's path is not this
// sentence's: `detailBlockText` adds it under this one. `null` when the report has none, which is every `live` ending.
export function detailText(report: Report | null): string | null {
  const detail = report?.detail ?? null;
  return detail === null || detail.trim() === "" ? null : detail;
}

// Whether a report is a failure ending: the states whose status line is the failure sentence. Asked of `statusLine`
// rather than listing `refused`, `could-not-verify`, `failed` and a newer release's word a second time, so the two
// answers — what the line says and whether the ending is worth a log's path — cannot disagree.
export function failedEnding(report: Report | null): boolean {
  return statusLine(false, report)?.text === STATUS_FAILED;
}

// The gate's failing line, as the report carries it: the case that failed and the line that says why, which
// `scripts/deploy.sh` keeps from the gate's own output. `null` when there is none — a verified gate, a run that asked no
// gate, and a report an older release's job wrote all answer nothing here, and nothing is drawn for them.
export function failureText(report: Report | null): string | null {
  const failure = report?.gate?.failure ?? null;
  return failure === null || failure.trim() === "" ? null : failure;
}

// What the detail block draws, top to bottom: the gate's failing line, the run's own sentence (`detailText`) and, for a
// failure, the path of the log the status line sends the reader to. **The failure is drawn first** because it is the
// answer to the reader's first question — which case broke — and it is one composition here rather than a second node in
// `main.ts`, which turns this answer into text and decides nothing. The log's path is the last line, and `detail` is
// composed, so the block never ends in a tail.
//
// The empty shapes, each answered rather than dropped: a failure with no `detail` draws the gate's line and the path; a
// failure with no failure line draws its `detail` and the path, which is every report an older release's job wrote; a
// failure whose report names no path draws what it has; and a failure with none of the three draws nothing, which is
// what the block is before any run. A `live` ending and a `running` one name no path either way — one has nothing to
// look up and the other has not ended — and the block is `white-space: pre-wrap`, so its lines stay lines.
export function detailBlockText(report: Report | null): string | null {
  const failure = failureText(report);
  const detail = detailText(report);
  const path = report?.log?.path ?? "";
  const log = failedEnding(report) && path.trim() !== "" ? `The run's log is ${path}` : null;
  const parts = [failure, detail, log].filter((part): part is string => part !== null);
  return parts.length === 0 ? null : parts.join("\n");
}

// What the page asks for the candidate, from the route's answer — the two halves of one value, so a refusal cannot be
// held beside a candidate that is not there.
export function candidateFacts(
  answer: { ok: true; value: Candidate } | { ok: false; code: string; message: string },
): CandidateFacts {
  return answer.ok
    ? { found: true, candidate: answer.value }
    : { found: false, code: answer.code, sentence: answer.message };
}
