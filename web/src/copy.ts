// The app's copy: the sentences, labels and questions a screen prints, the paths its buttons call, and the small
// formatting rules beside them.
//
// These lived in `transcript.ts`, beside the transcript's fold, because the screen that printed them was the one
// the fold fed. The transcript is retired — a session's output is its terminal's bytes (ADR-0147) — so the fold went
// with it and what a screen actually says stayed, under a name that says what it is. Nothing here touches the DOM,
// a `fetch` or an `EventSource`: every rule is a pure function of plain values, which is what lets `npm test`
// measure a sentence with no browser.
//
// The clock is not read here either: a rule that needs "now" takes it as an argument (`expiryText`).

// The six states, spelled as the API spells them (spec item 8).
export type SessionState = "starting" | "idle" | "running" | "stopped" | "error" | "deleting";

// Whether a session offers Resume: the transition table's only two `resume` rows are `stopped` and `error`, and
// every other state either has a container already or has no way back at all (`deleting`).
//
// Two things draw the button from this one rule — a row on the sessions screen, and the box a session without a
// terminal draws its sentence in — because a resume is a request about a session whose container is gone, and a
// screen that decided for itself which states are resumable would be the second spelling of the transition table
// (ADR-0145). Prompt, steer and abort are not in it: all three are keystrokes now — typing, typing, and Ctrl-C —
// which is what this replaced `affordances` for.
export function resumeOffered(state: SessionState): boolean {
  return state === "stopped" || state === "error";
}

// How much of a reason the badge shows, in characters.
//
// A reason is normally one word (`evicted`, `idle_stop`) or one short sentence, and fits. An unexpected
// exit's is not: it is the last few lines the container printed (spec item 6), so the badge shows
// the *last* of them — the error itself, not the oldest line of the tail — on one line and clipped.
// `session.log` keeps every line; the badge has one ellipsis' worth of room.
export const REASON_MAX = 48;

// A reason as one line a badge can hold: its last non-empty line, clipped.
export function headline(reason: string): string {
  const lines = reason
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "");
  // A reason with no content at all keeps what it was given: an empty badge is the producer's answer, not
  // this function's to invent.
  const text = lines.length === 0 ? reason.trim() : lines[lines.length - 1]!;
  return text.length > REASON_MAX ? `${text.slice(0, REASON_MAX)}…` : text;
}

// What a row's badge says: the state, and its reason when there is one.
//
// One function because the badge is written in five places — the list row, the screen's badge, and the
// three paths a `session.status` frame takes — and because a reason's *shape* is the renderer's business:
// the row keeps what happened, and this decides how much of it a phone shows.
export function stateText(state: SessionState, reason: string | null): string {
  return reason === null ? state : `${state} · ${headline(reason)}`;
}

// What a stopped session's row says beyond its state, or `null` when its reason needs no sentence.
//
// Three reasons earn one, and they are the three the machine writes without being asked: `evicted` is a
// create stopping the least recently active idle session to take its slot, `idle_stop` is a
// session left alone for longer than `idle_stop_min`, and `disk_quota` is a session whose worktree
// went over `session_disk_soft_gb` (spec item 14). Spec item 9 is emphatic about the first two —
// "history, worktree, events and images are kept. Nothing is deleted by the cap." — and the third is the
// same promise with a different cause, which is why the three stay in one function: the operator reads
// whether anything was lost the same way in all three, and the *fix* is what differs (make room, or sit idle
// less, or clean the worktree up). Every other reason is the caller's to show as it is: a forced abort and a
// delete's own word are not this sentence, and inventing a cause here would be a claim about work nobody
// preserved. The box a session with no terminal draws is not an exception to that: it says `STOPPED_NOTICE` for
// the rest of these reasons — a `pi_exit`, a forced abort, a `server_restart`, a stop with no reason at all — and
// that sentence names no cause, promising only what a *stop* keeps: the worktree, the transcript and the row. So
// `paneSentence` can show it without this function having to vouch for one.
export function stoppedNotice(reason: string | null): string | null {
  if (reason === "evicted") {
    return "stopped to make room — nothing was deleted, resume it to continue";
  }
  if (reason === "idle_stop") {
    return "stopped after sitting idle — nothing was deleted, resume it to continue";
  }
  if (reason === "disk_quota") {
    return "stopped for using too much disk — nothing was deleted, clean it up and resume it";
  }
  return null;
}

// The machine's drain, or `null` when it is taking work: a draining machine is stopping its sessions and coming back
// when the restart does. It is here rather than in `service.ts` because a session's screen draws it above the box, and
// this file is where every sentence a screen shows is a pure function with a test. The Service screen has no line of
// its own about the drain: that screen's fact is the why-the-button-is-off sentence (ADR-0158).
export function drainText(draining: boolean): string | null {
  return draining
    ? "this machine is draining for a restart: its sessions are stopping, and it comes back when the restart does"
    : null;
}

// ---- the box a session with no terminal draws (ADR-0145) -------------------------------------
//
// Four states have no process behind them, so there is nothing for the emulator to render: `starting` is a session
// being provisioned, `stopped` and `error` are sessions whose container is gone, and `deleting` is one being torn
// down. What the screen says about each of them used to be one sentence for all four — the pane's own
// "the machine opened no pane for this session" — which is wrong twice over: it offers a resume to a session that
// is already starting, and it says nothing about what actually happened. So the state earns its own sentence, the
// transition table's resume is its action, and the machine's drain is the third thing the box says.

// What a session being provisioned says. `starting` covers both a create and a resume, and neither has an action:
// the container is on its way and the next state is the one the page is waiting for.
export const STARTING_NOTICE =
  "this session is being provisioned, and its terminal appears here when the agent is ready";

// What a stopped session says when its reason earns no sentence of its own: a `pi_exit`, a forced abort, a machine
// that restarted and resumed it, or a stop with no reason at all. It promises what a stop keeps (the worktree, the
// transcript and the row, which is `stoppedNotice`'s promise) without claiming a cause it does not know.
export const STOPPED_NOTICE =
  "this session is stopped and its container is gone — its work is kept, and a resume provisions it again";

// What a failed session says. Its reason is the machine's own — the exit classifier's last lines, or the provisioning
// step that refused — and it is drawn under this sentence rather than inside it, because it is several lines and
// this one is not (see `PaneText.detail`).
export const ERROR_NOTICE =
  "this session failed and its container is gone — a resume provisions it again, and the machine's own reason is below";

// What a session being removed says, in the delete's own words (`DELETE_QUESTION`'s order: the turn, the container and
// the worktree). There is no action: a delete is accepted and answered elsewhere, and the row this screen was opened
// from is where it was confirmed.
export const DELETING_NOTICE =
  "this session is being deleted: its container and its worktree are being removed";

// What the pane's box draws for one state: the sentence, the machine's drain, and whether Resume is offered.
//
// `sentence` is `null` for the two states a container is up and drawing in — `idle` and `running` — which is the
// rule's whole distinction, and it is deliberately not "has no terminal": a `stopped` or `error` session may hold a
// recorded screen the box draws under the sentence, and one that never launched holds nothing at all. The route
// answers which, and the box says the sentence either way.
export type PaneText = {
  /** The sentence drawn above the box's screen, or `null` when the box is only a terminal. */
  sentence: string | null;
  /** The machine's reason in full, for the one state whose reason is the whole story — `error`'s tail. */
  detail: string | null;
  /** Whether the box offers Resume: `resumeOffered`'s two states, and no others. */
  resume: boolean;
  /** The machine's drain, or `null` when it is taking work: `drainText`'s sentence, drawn above the box. */
  drain: string | null;
};

export function paneText(facts: {
  status: SessionState;
  reason: string | null;
  draining: boolean;
}): PaneText {
  return {
    sentence: paneSentence(facts.status, facts.reason),
    detail: facts.status === "error" ? facts.reason : null,
    // The table's rule and not this file's: the row's button is drawn from the same predicate, so a state that gained
    // a resume row gains both buttons at once and a state that lost one loses both (ADR-0145).
    resume: resumeOffered(facts.status),
    drain: drainText(facts.draining),
  };
}

function paneSentence(status: SessionState, reason: string | null): string | null {
  if (status === "starting") {
    return STARTING_NOTICE;
  }
  if (status === "stopped") {
    // The three reasons the machine writes without being asked keep the row's own sentences: an operator reads
    // "nothing was deleted" in the same words on the row and on the screen it opens, and the *fix* is what differs.
    return stoppedNotice(reason) ?? STOPPED_NOTICE;
  }
  if (status === "error") {
    return ERROR_NOTICE;
  }
  if (status === "deleting") {
    return DELETING_NOTICE;
  }
  // `idle` and `running`: the box is the terminal, and a sentence over a working agent would be one to read past.
  return null;
}

// ---- entering a session resumes it (ADR-0154) -------------------------------------------------
//
// The box above says why a session has no terminal and offers the press that gives it one. Entering the screen is the
// same request made by arriving: the operator opened this session to use it, so a session whose container is gone comes
// back without a press. Four rules, all pure and all here, because the gate has no browser (ADR-0018's rule, one screen
// over): whether this entry resumes, how long to wait before the next POST, what the row says once that wait is over, and
// what the two halves of the failure dialog say.

/**
 * Whether entering a session's screen resumes it without a press.
 *
 * The status half is `resumeOffered` — the table's two `resume` rows, `stopped` and `error`, and nothing else — and the
 * two other facts are about the screen rather than the row:
 *
 * - **`local`**: a hub forwards a request but not a terminal (ADR-0076, ADR-0138), so resuming a peer's session here
 *   would start a container on a machine whose screen this page cannot open. The peer's own screen, opened on the
 *   peer, resumes it.
 * - **`draining`**: the machine is stopping its sessions and coming back when the restart does, so every POST would be
 *   refused `draining`. Waiting for the restart is the operator's, and a reload after it resumes.
 *
 * **The stop's reason does not narrow it**: `evicted`, `idle_stop`, `disk_quota`, `pi_exit` and a `server_restart` the
 * boot's reconcile did not reach are all the same state, and every one of them is resumable. A rule that read the
 * reason would be a second copy of the transition table in the app, which is what `resumeOffered` exists to prevent.
 */
export function autoResumeOnEnter(facts: {
  status: SessionState;
  local: boolean;
  draining: boolean;
}): boolean {
  return facts.local && !facts.draining && resumeOffered(facts.status);
}

/**
 * The ladder before a retry, in milliseconds, and the order it is spent in: the first entry is the wait before the
 * second POST and the second is the wait before the third.
 *
 * The third rung is the ticket's and it is **never spent** — three POSTs are the whole of one entry's attempt, so
 * nothing waits before a fourth that is not made. It stays written here because the ladder is one value with one
 * meaning, and a rule that made a fourth attempt would need it.
 */
export const RESUME_BACKOFF_MS: readonly number[] = [1_000, 2_000, 4_000];

/** How many POSTs one entry makes. */
export const RESUME_ATTEMPTS = 3;

/**
 * How long to wait before the next POST, or `null` when this entry's attempt is over.
 *
 * **Three kinds of failure, and what a second POST can change is the question.**
 *
 * - **A refusal** is the machine's answer about a state, a project or a request, and the same POST a second later
 *   earns the same refusal: a `4xx` therefore ends the attempt at once, and so do the two `5xx` codes that are waits
 *   rather than failures — `draining` (503) is a restart in progress and `disk_floor` (507) is free space, and each
 *   sentence says how long it lasts. What is left of the refusals is the machine falling over (`internal`, and the two
 *   a hub answers for a peer it could not reach).
 * - **No answer at all** (`accepted: false`, `code` and `status` `null`) is the transport: the request either never
 *   arrived or its answer was lost, and that is the one failure a second POST can fix.
 * - **An accepted POST that settled** (`accepted: true`) is the 202 whose row went `error` or `stopped` afterwards — the
 *   outcome `watchResume` reads off the stream, and not a refusal at all. It is retried, because the attempt is the
 *   POSTs it makes and not only the ones whose answers were lost: a session that comes back `stopped` did not come
 *   back, so this POST was spent on a failure, and its own `status_reason` says which one before the next one is sent.
 *   Three POSTs are the whole attempt, so a settled failure spends a rung of the ladder as a lost answer does.
 *
 * `attempt` is how many POSTs have already been made, which is what bounds the loop: the third POST's trouble is the
 * last answer this entry reads, whatever it says.
 */
export function resumeRetry(facts: {
  attempt: number;
  code: string | null;
  status: number | null;
  accepted: boolean;
}): number | null {
  if (facts.attempt >= RESUME_ATTEMPTS) {
    return null;
  }
  if (!retryWorth(facts.code, facts.status, facts.accepted)) {
    return null;
  }
  return RESUME_BACKOFF_MS[facts.attempt - 1] ?? null;
}

function retryWorth(code: string | null, status: number | null, accepted: boolean): boolean {
  // The row, not the request: the POST was answered `202` and the row settled where a resume did not want it. A second
  // POST is a second attempt at the same provisioning, which is what the three POSTs are for.
  if (accepted) {
    return true;
  }
  // No answer at all: the transport, which is the only thing here that a retry can be expected to change.
  if (status === null) {
    return true;
  }
  // The two `5xx` codes that name a wait the machine measured, rather than a failure it may have recovered from.
  if (code === "draining" || code === "disk_floor") {
    return false;
  }
  return status >= 500;
}

/**
 * What the attempt does once the ladder's wait is over, read from the row's state.
 *
 * **A lost answer is not always a lost request** (ADR-0154 D2): the machine may have taken the POST the transport gave
 * up on, and the row says so by having left the two states a resume accepts.
 *
 * - **`done`**: the row is `idle`, so the session is back and the attempt is over.
 * - **`watch`**: the row is `starting`, so a provisioning run of ours is on its way; the entry watches it rather than
 *   sending a POST whose only answer is a refusal about a session that is coming back (`not_resumable`).
 * - **`post`**: the row is resumable again — or the machine has moved it somewhere a POST will answer about — so the
 *   next POST is the one worth making. A row that has gone on to `running` or `deleting` lands here too, and the
 *   machine's refusal (`session_running`, `session_deleting`) is what ends the attempt then.
 */
export function resumeAfterWait(status: SessionState): "done" | "watch" | "post" {
  if (status === "idle") {
    return "done";
  }
  return status === "starting" ? "watch" : "post";
}

/**
 * What the failure dialog says, as the sentence it leads with and the machine's own words under it.
 *
 * Three facts, and the third is the one this dialog exists for: a POST can be **accepted** and the row go `error` or
 * `stopped` anyway — the `202` promises `starting`, and the provisioning's failure is a `session.status` frame, not a
 * refusal. So when no refusal was read (`code` is `null`), the reason is the row's whole `status_reason`, which is where
 * the container's own last lines and the failing step are.
 *
 * `detail` is `code: message` and the reason joined by newlines, and `null` when there is neither.
 */
export type ResumeFailure = { sentence: string; detail: string | null };

export function resumeFailure(facts: {
  attempts: number;
  code: string | null;
  message: string | null;
  reason: string | null;
}): ResumeFailure {
  const tries = facts.attempts === 1 ? "one attempt" : `${facts.attempts} attempts`;
  const reason = facts.reason === null || facts.reason.trim() === "" ? null : facts.reason;
  const sentence =
    facts.code !== null
      ? `the machine refused the resume after ${tries}`
      : reason === null
        ? `the session did not come back after ${tries}`
        : `the session did not come back after ${tries}, and the machine's own reason is below`;
  const parts: string[] = [];
  if (facts.code !== null) {
    parts.push(sheetFailure(facts.code, facts.message ?? "the machine gave no sentence"));
  }
  if (reason !== null) {
    parts.push(reason);
  }
  return { sentence, detail: parts.length === 0 ? null : parts.join("\n") };
}

// What a dialog's one button says when it is acknowledging a sentence rather than answering a question: the resume's
// failure, which the operator can only dismiss.
export const CLOSE_LABEL = "Close";

// What the row's detail span holds: the notice when the state and its reason earn one, and a dash
// otherwise. One function because the span is written in two places — when the row is built, and when
// a `session.status` frame turns a live row into a stopped one, which is how an eviction or
// an idle stop arrives — and two spellings there would show the operator different things
// depending on whether they were watching.
//
export const NO_DETAIL = "—";

// A day, in the whole seconds every timestamp on this wire is in (`stopped_at`, `last_active_at`).
export const DAY = 86_400;

// What a stopped row says about how long it has left before the daily job reaches it (spec item 15).
//
// `null` when there is nothing to say: a row that never stopped has no `stopped_at`, and a machine that is not
// expiring anything has no positive window (`stopped_ttl_days` refuses `0` in the config, so this arm is a
// defensive one). `now` is passed in rather than read here, because a sentence is a rule and a rule with a
// clock inside it cannot be tested — `main.ts` reads `Date.now()` and hands it over.
//
// **It says "expires", never "will be deleted".** The job snapshots before it removes anything and skips a row
// whose snapshot fails, so a session on this list may well outlive its window with its work intact; a sentence
// that promised a delete would be a claim the server refuses to make.
//
// The boundaries are a whole number of days because that is what an operator counts. `remaining <= 0` is a row
// the job has not reached yet (it ran, or will run, on its own tick) and not an error: saying "past its
// retention window" is the truth and leaves the fix to the operator.
export function expiryText(stoppedAt: number | null, ttlDays: number, now: number): string | null {
  if (stoppedAt === null || !Number.isFinite(ttlDays) || ttlDays <= 0) {
    return null;
  }
  const remaining = stoppedAt + ttlDays * DAY - now;
  if (remaining <= 0) {
    return "past its retention window";
  }
  // Rounded up, so a row with six days and twenty hours left reads "7 days": a countdown that dropped a day
  // the moment a second passed would tell the operator the window was shorter than it is.
  const days = Math.ceil(remaining / DAY);
  return days === 1 ? "expires within a day" : `expires in ${days} days`;
}

export function stoppedDetail(
  state: SessionState,
  reason: string | null,
  expires: string | null = null,
): string {
  if (state !== "stopped") {
    return NO_DETAIL;
  }
  // Two facts, never both at once: what the stop was (when its reason earns a sentence) and how
  // long it has left. A row with neither keeps the dash, because an empty span is the producer's answer and not
  // this function's to invent.
  const parts = [stoppedNotice(reason), expires].filter((part): part is string => part !== null);
  return parts.length === 0 ? NO_DETAIL : parts.join(" · ");
}

// What a create's refusal says in the form's error area.
//
// The project's refusals are the project's, not the request's: the operator has to be told what is wrong with
// the repository — or with the recipe its sessions' image is built from, whose sentence names the file to edit —
// and a `git_not_directory:` prefix in front of that sentence is a machine word the phone cannot act on. The
// story asks for exactly this — "the UI explains the refusal in one sentence rather than showing a code" — so
// these codes drop the prefix and every other answer keeps the `code: message` shape the rest of the page uses.
export const PROJECT_REFUSALS: readonly string[] = [
  "git_not_directory",
  "submodules_present",
  "worktree_config_enabled",
  "unusable_image",
];

export function createFailure(code: string, message: string): string {
  return PROJECT_REFUSALS.includes(code) ? message : sheetFailure(code, message);
}

// What a request that failed says: `code: message`, and the message alone when there is no code to put in front of it.
//
// One spelling for the page's one idea, because **every** failure a screen prints is this pair: the Changes sheet's
// (hence the name), a create's refusal when it is not one of the project codes above, a row's notice for a resume the
// machine refused (`main.ts`'s `showRowNotice`), the box's, and the entry's failure dialog. A request that answered
// nothing at all carries its transport's own sentence in `message` and no code, which is why the code is nullable: an
// `unreachable: Error: failed to fetch` printed as `null: unreachable: …` would be a word about the page rather than
// about the machine.
//
// **Not** `createFailure`: its three project codes are the only refusals that drop the prefix, and no route the other
// callers reach answers one of them.
export function sheetFailure(code: string | null, message: string): string {
  return code === null ? message : `${code}: ${message}`;
}

// What a delete's 202 carries about the work it keeps (spec item 9).
//
// Three keys, and every one may be `null`. `kept` itself is `null` when the keep-rule had no answer — an
// unreadable repository, or a row with no base commit — which is *not* the same as answering "nothing
// survived", and the two sentences below keep them apart.
export type Kept = {
  branch: string | null;
  wip: string | null;
  recovery: string | null;
};

// What the session screen says after a delete was accepted.
//
// The story's fourth bullet is that the delete response **and the UI** show the recovery command, so this
// function takes the command from the answer (`kept.recovery`) and never spells it: two spellings of one
// command is how the copy an operator taps stops being the command that works. Three shapes, and none of
// them is `stoppedNotice`'s "nothing was deleted" — that promise belongs to a stop, not to a delete.
export function deletedNotice(kept: Kept | null): string {
  if (kept === null) {
    // The repository did not answer, so the page says the one thing it knows. Claiming "nothing was kept"
    // here would be a claim the server refused to make.
    return "deleted";
  }
  const names: string[] = [];
  if (kept.branch !== null) {
    names.push(`branch ${kept.branch}`);
  }
  if (kept.wip !== null) {
    names.push(`uncommitted work at ${kept.wip}`);
  }
  if (names.length === 0) {
    return "deleted — nothing was kept";
  }
  const sentence = `deleted — ${names.join(" and ")} kept`;
  return kept.recovery === null ? sentence : `${sentence}; recover it with ${kept.recovery}`;
}

// What a delete refused with `409 unsaved_work` says, and the word the button that goes ahead carries.
//
// The envelope's own message names `?force=true`, which is a query string rather than a button: on a phone
// the screen offers the second request instead of telling the operator how to type one, so the sentence
// here says what is being decided.
export const UNSAVED_WORK_NOTICE =
  "the uncommitted work could not be saved, so nothing was deleted";

export const FORCED_DELETE_LABEL = "Delete anyway";

// What a delete's confirmation asks, and the words on its two buttons.
//
// A row on the sessions screen can be `running`, and a delete ends its turn before it removes anything
// (ADR-0023), so the question says so: the trash glyph is the only thing an operator taps, and this sentence is
// the only place that says a turn is about to stop. The order is the request's own — the turn, the container and
// the worktree, the snapshot — because that is the order the delete does them in.
//
export const DELETE_QUESTION =
  "Delete this session? A running turn is ended, its container and its worktree are removed, " +
  "and uncommitted work is snapshotted first.";

export const DELETE_LABEL = "Delete";

export const CANCEL_LABEL = "Cancel";

// The trash button's accessible name, with its row's id in it.
//
// A screen reader hears one button per row and would otherwise hear ten called "Delete session", with no way to
// tell which row it is on. The id is the row's, and it is also what keeps the words "Delete session" in the
// shipped bundle, where a case greps for them.
export function deleteSessionLabel(id: string): string {
  return `Delete session ${id}`;
}

// What a row's Resume button says, and its accessible name with the row's id in it.
//
// The same split the trash button's has, for the same reason: "Resume" is what a thumb reads, and a screen reader
// hearing ten buttons called "Resume" with no way to tell which row is the thing an id in the name fixes.
export const RESUME_LABEL = "Resume";

export function resumeSessionLabel(id: string): string {
  return `Resume session ${id}`;
}

// The host name this machine uses for its own sessions (GLOSSARY's **Local**).
//
// It is the one word that means *this* machine: `apiPath` shortens it into `/api/…` and `sessionHref` into
// `/sessions/…`, and the API agrees — `/api/hosts/local/<rest>` is a `308` to `/api/<rest>` (ADR-0076).
export const LOCAL_HOST = "local";

// --- the machine a request is for (ADR-0076) ---------------------------------------------
//
// One page, every machine's data. A session lives on exactly one machine, and the hub reaches it at
// `/api/hosts/<host>/<rest>` where the peer serves it at `/api/<rest>` (ADR-0074) — so **every** path the page
// spells takes the host it is for, and `local` is the one name that means *this* machine. The API agrees about
// that word: `/api/hosts/local/<rest>` is a `308` to `/api/<rest>`, so the two spellings of "here" are the same
// request.
//
// Why a function rather than a `${host}` in each caller: a path the page spells is a string a `web/test/` case
// pins (ADR-0067's lesson), and seven call sites spelling one prefix is how the eighth forgets it.

export function apiPath(host: string, rest: string): string {
  const tail = rest.replace(/^\/+/, "");
  return host === LOCAL_HOST ? `/api/${tail}` : `/api/hosts/${encodeURIComponent(host)}/${tail}`;
}

// One session's route on the machine that owns it.
export function sessionPath(host: string, id: string): string {
  return apiPath(host, `sessions/${encodeURIComponent(id)}`);
}

// One of a session's four actions, on the machine that owns it.
export function sessionActionPath(host: string, id: string, action: string): string {
  return `${sessionPath(host, id)}/${action}`;
}

// Where a session's page is. `/sessions/<id>` is this machine's, and `/hosts/<host>/sessions/<id>` is another
// machine's — the API's own prefix, one level out: the address bar names whose session the operator is looking at,
// a reload lands on the same machine's terminal, and a forwarded call has a path built the same way.
export function sessionHref(host: string, id: string): string {
  return host === LOCAL_HOST
    ? `/sessions/${encodeURIComponent(id)}`
    : `/hosts/${encodeURIComponent(host)}/sessions/${encodeURIComponent(id)}`;
}

// Which roles forward another machine's requests (spec Roles, `Role` in the config). The app asks it wherever a
// peer's data would otherwise be shown as if it were this machine's (ADR-0074).
export function forwards(role: string): boolean {
  return role === "hub" || role === "both";
}

// Where the stream is. One spelling, so the list and the screen cannot ask for different paths,
// and no `since=` parameter is invented: the browser resends the last SSE `id` (a seq) as
// `Last-Event-ID` and the server replays after it (ADR-0014).
export function streamPath(host: string, id: string): string {
  return sessionActionPath(host, id, "events");
}

export type SessionAddress = { host: string; id: string };

export function sessionIdFromPath(pathname: string): SessionAddress | null {
  const segments = pathname.split("/");
  // A leading slash gives an empty first segment: ["", "sessions", "<id>"].
  if (segments[0] !== "") {
    return null;
  }
  // ["", "hosts", "<host>", "sessions", "<id>"]
  if (segments.length === 5 && segments[1] === "hosts" && segments[3] === "sessions") {
    const host = segments[2];
    const id = segments[4];
    return host === "" || id === "" ? null : { host, id };
  }
  if (segments.length === 3 && segments[1] === "sessions") {
    const id = segments[2];
    return id === "" ? null : { host: LOCAL_HOST, id };
  }
  return null;
}

// --- the Changes sheet (ADR-0067) --------------------------------------------------------
//
// Item 12's screen, and the reason every string below is a function: `npm test` is the only gate that can see a
// sentence, so the sheet's rules live here rather than in `main.ts`'s event handlers (ADR-0018's rule, applied to
// the first story since phase 1 that adds a screen's worth of copy).

// One entry of the changes answer's `files[]`: git's own status letter and the two counts, which are `null` for a
// file git could not count (a binary). `0` here would be a claim about a file nothing measured.
export type ChangedFile = {
  path: string;
  status: string;
  additions: number | null;
  deletions: number | null;
};

// The options the two pickers offer, in the one additive key put on the answer: the configured merge
// targets **that exist**, and the configured publish remotes verbatim (ADR-0067).
export type Choices = { targets: string[]; remotes: string[] };

// The changes answer as the sheet reads it: item 12's eleven keys, the one sentence a fallible `mergeable` needs,
// and the pickers' options. `target`, `behind`, `mergeable` and `mergeable_reason` are nullable because they are
// answers rather than absences — no target is a real state with a sentence of its own.
export type Changes = {
  branch: string;
  base_commit: string;
  head: string;
  target: string | null;
  ahead: number;
  behind: number | null;
  dirty: boolean;
  mergeable: boolean | null;
  mergeable_reason: string | null;
  files: ChangedFile[];
  touches_ci: boolean;
  choices: Choices;
};

// What a merge answers: rule 6's three keys.
export type Merged = { merged_commit: string; target: string; strategy: string };

// What a publish answers: the commit that landed on the remote.
export type Published = { remote: string; branch: string; commit: string };

// The contract's three strategies, in item 12's order, with `ff-only` first because it is the default and the
// picker preselects its first entry. Spelled exactly as the route spells them, so the UI cannot produce a
// `422 bad_strategy`.
export const STRATEGIES = ["ff-only", "merge", "squash"] as const;

// git's status letter as a word. The four letters are exactly the ones `diff --name-status` emits with
// `--no-renames --no-ext-diff` (A, M, D and T, a mode change), and the map stops there on purpose: a letter this
// build cannot produce has no word here, and `statusWord` shows it as itself rather than inventing one.
const STATUS_WORDS: Readonly<Record<string, string>> = {
  A: "added",
  M: "modified",
  D: "deleted",
  T: "type changed",
};

export function statusWord(status: string): string {
  return STATUS_WORDS[status] ?? status;
}

// A file's two counts. A binary file is git's `-`/`-`, which the answer carries as `null`: the em dash says "not
// counted" and `0` would say "no lines changed" about a file that changed entirely (rendered).
export function countsText(additions: number | null, deletions: number | null): string {
  const plus = additions === null ? NO_DETAIL : `+${additions}`;
  const minus = deletions === null ? NO_DETAIL : `−${deletions}`;
  return `${plus} ${minus}`;
}

// One row of the file list: the path, git's status as a word, and the counts.
export function fileLine(file: ChangedFile): string {
  return `${file.path} · ${statusWord(file.status)} · ${countsText(file.additions, file.deletions)}`;
}

// The two counts under the list, and the target they are relative to. `behind` is `null` exactly when there is no
// target (`target: null`), and the line then says so rather than printing a zero for a branch that is not there.
export function countsLine(changes: Changes): string {
  const ahead = `${changes.ahead} ahead`;
  if (changes.target === null) {
    return `${ahead} · no target`;
  }
  return `${ahead} · ${changes.behind ?? 0} behind ${changes.target}`;
}

// ADR-0066 D11's sentence — the one the publish's confirm step shows, and the one the sheet shows beside the
// counts. One constant in one function because it is shown in two places and two spellings would be one of them
// lying about what the operator agreed to.
export const CI_WARNING =
  "this branch changes CI configuration, so publishing it may run workflows in the remote repository";

export function ciWarning(touches: boolean): string | null {
  return touches ? CI_WARNING : null;
}

// Why the Merge button is disabled, or `null` when it is not.
//
// The order is `http::merge`'s: the row's state first (a running turn is `409 session_running`), then the
// target (a repository with none of the configured targets has nothing to merge into), then the session's own
// uncommitted work (`409 dirty_worktree`). The no-target sentence is the server's own `mergeable_reason`, so this
// side does not re-spell it; the two reasons that *are* the client's name the same next step the refusals'
// sentences do, and the `409` path stays as the backstop because a turn can start between the read and the tap.
export const RUNNING_MERGE_REASON =
  "the agent is working in this branch, so a merge waits for the turn to end";

export const DIRTY_MERGE_REASON = "the session has uncommitted work, so only commits can be merged";

// The sentence for a repository whose read carried no reason at all — a shape the server does not send (a
// `target: null` always comes with a `mergeable_reason`), kept so a missing one cannot disable the button with
// no explanation.
export const NO_TARGET_REASON = "this repository has no merge target, so there is nothing to merge into";

export function mergeBlocked(state: SessionState, changes: Changes | null): string | null {
  // Before the first answer there is nothing to decide: the button is disabled by the sheet's own loading state
  // and says nothing, rather than naming a reason about a session nothing has read yet.
  if (changes === null) {
    return null;
  }
  if (state === "running") {
    return RUNNING_MERGE_REASON;
  }
  if (changes.target === null) {
    return changes.mergeable_reason ?? NO_TARGET_REASON;
  }
  if (changes.dirty) {
    return DIRTY_MERGE_REASON;
  }
  return null;
}

// The target picker's options: the configured targets the repository has, in the config's order. A server that
// answered the target but no list still gets one option, so the picker is never empty for a mergeable session.
export function targetOptions(changes: Changes): string[] {
  if (changes.choices.targets.length > 0) {
    return changes.choices.targets;
  }
  return changes.target === null ? [] : [changes.target];
}

// What the target picker starts on: the first existing configured target, which is the answer's own `target`.
export function preselectedTarget(changes: Changes): string | null {
  return changes.target ?? targetOptions(changes)[0] ?? null;
}

// Whether the sheet offers Publish at all: the config's remote list is the fact (`403 publish_disabled` is the
// route's word for the same thing, and a button that has to fail to learn it is not a button).
export function publishVisible(changes: Changes | null): boolean {
  return changes !== null && changes.choices.remotes.length > 0;
}

// The publish's confirm step, before the operator taps the second button: what is pushed where, the two facts the
// request cannot change (the machine's own credentials do the push; nothing is forced), and — when the diff touches
// CI — the warning, **inside the confirm paragraph**, because item 12 says "the UI shows a warning before confirm"
// and a warning above the list is not inside the step that asks.
export function publishQuestion(branch: string, remote: string, touchesCi: boolean): string {
  const ask = `publish ${branch} to ${remote}? this machine's own git credentials do the push, and nothing is forced`;
  const warning = ciWarning(touchesCi);
  // Its own line rather than a second clause: the ask is the request and the warning is a fact about it, and a
  // paragraph that read "…nothing is forced this branch changes CI configuration…" would be two sentences the
  // operator has to separate themselves. The confirm's paragraph renders the break (`white-space: pre-line`).
  return warning === null ? ask : `${ask}\n${warning}`;
}

// What an empty `files[]` says. It is a real state (a session that has committed nothing yet) and not an error, so
// it is a sentence and not a blank list: a branch with no commits merges as a no-op, and the line says why there is
// nothing to browse.
export const NOTHING_COMMITTED = "nothing committed on this branch yet";

// The paths a `409 conflict` named, in the envelope's additive `conflicts` key. `null` is "this refusal carried no
// list" (every other error), and an empty list is git's own "no path it could name" — two different sentences.
export function conflictLine(conflicts: string[] | null): string | null {
  if (conflicts === null) {
    return null;
  }
  return conflicts.length === 0
    ? "the merge conflicts, and git named no path it could not merge"
    : `conflicting: ${conflicts.join(", ")}`;
}

// A commit id as a phone can hold it: git's own default abbreviation length.
export const SHORT_COMMIT = 12;

// What the sheet says after a merge landed.
export function mergedNotice(merged: Merged): string {
  return `merged into ${merged.target} by ${merged.strategy}: ${merged.merged_commit.slice(0, SHORT_COMMIT)}`;
}

// What the sheet says after a publish landed.
export function publishedNotice(published: Published): string {
  return `pushed ${published.branch} to ${published.remote} at ${published.commit.slice(0, SHORT_COMMIT)}`;
}

// Where one file's diff is: the changes view's second route, with the path percent-encoded exactly once. The route
// compares the decoded string against `files[]`, so a path with a space, a `?` or a `#` must survive the trip.
export function diffPath(host: string, id: string, path: string): string {
  return `${sessionPath(host, id)}/changes/diff?path=${encodeURIComponent(path)}`;
}

// ---- the Computers screen (ADR-0076) ----------------------------------------------------
//
// Item 4's screen as a hub draws it: one section per machine, and every word on it a function here. The data
// comes from three answers this build already serves and nothing new — `GET /api/hosts` (the registry's rows),
// and for each row one forwarded `GET /api/hosts/<name>/health` and one `GET /api/hosts/<name>/sessions`
// (ADR-0074). So there is no second reader of a machine's facts and no new route; what is new is that one page
// asks several machines the same two questions.

// Where one session's owner is *not* this machine. The one comparison the page can make: a row whose origin is
// the origin this page was served from is this machine. The server's own `hosts::is_local` also folds a scheme's
// default port, which a page cannot do without inventing a second copy of the folding — so a row registered with
// the port spelled out is drawn as a second machine, forwarded to over the network, exactly as ADR-0074 says the
// server treats it.
export function isLocalRow(url: string, origin: string): boolean {
  return stripOriginSlash(url) === stripOriginSlash(origin);
}

function stripOriginSlash(origin: string): string {
  return origin.replace(/\/+$/, "");
}

// The two numbers beside a machine's name: how many of its sessions could be working, and how many are parked.
//
// `live` is the three states a container can be in — `starting`, `running`, `idle` — and `stopped` is **every
// other state a row can hold**: `stopped`, `error` and the transient `deleting`. That is not a shortcut, it is
// the rule that keeps the two numbers equal to the machine's row count: a `deleting` row counted in neither would
// make a card's arithmetic something the operator has to reconcile, and a machine's own list is the authority on
// what it holds. `error` is a parked session an operator can resume, so it belongs with `stopped` and not with
// the work in flight.
export type SessionCounts = { live: number; stopped: number };

// The states in which a session has (or is getting) a running container. One spelling, shared by the row's
// stream (a live row holds one open) and the count above.
export const LIVE_STATES: ReadonlySet<SessionState> = new Set<SessionState>([
  "starting",
  "idle",
  "running",
]);

export function sessionCounts(rows: readonly { status: SessionState }[]): SessionCounts {
  let live = 0;
  for (const row of rows) {
    if (LIVE_STATES.has(row.status)) {
      live += 1;
    }
  }
  return { live, stopped: rows.length - live };
}

// One machine's two numbers, as the card draws them.
export function sessionCountsText(counts: SessionCounts): string {
  return `${counts.live} live · ${counts.stopped} stopped`;
}

// What a session count could not be read means. Never "0": a machine that did not answer has not told us it holds
// no sessions, and a zero would be a claim about a machine nothing measured.
export const COUNTS_UNKNOWN = "—";

// How a registry row's reach reads beside the time it was measured.
//
// The registry's `reach` is as old as the boot's probe (ADR-0073/0074), so the word says *when* it was measured
// and the card puts the time beside it. The row's own `last_error` is that probe's sentence, and the forwarded
// read's refusal is now's sentence — two moments, two sentences, and the card shows the fresh one when there is
// one.
export function reachText(reach: string): string {
  return reach === "reachable" ? "reachable at the last check" : "unreachable at the last check";
}

// When anything last asked a machine its health, in the same coarse words a session's activity uses.
export const NEVER_CHECKED = "never checked";

export function lastCheckText(at: number, now: number): string {
  return at > 0 ? `checked ${relativeTime(at, now)}` : NEVER_CHECKED;
}

// "3 min ago", coarse on purpose. It reads a time from an answer and never from a frame: no frame carries one,
// so the text is as fresh as the answer that drew it. Moved here from `main.ts` because the Computers
// screen's last-check line is a second caller, and a sentence written twice is the pair that drifts.
const MINUTE = 60;
const HOUR = 60 * MINUTE;

export function relativeTime(at: number, now: number): string {
  const elapsed = now - at;
  if (elapsed < MINUTE) {
    return "just now";
  }
  if (elapsed < HOUR) {
    return `${Math.floor(elapsed / MINUTE)} min ago`;
  }
  if (elapsed < DAY) {
    return `${Math.floor(elapsed / HOUR)} h ago`;
  }
  return `${Math.floor(elapsed / DAY)} d ago`;
}

// What a machine runs, beside its version: the health answer's third and second keys.
export function uptimeText(uptimeS: number): string {
  const hours = Math.floor(uptimeS / HOUR);
  const minutes = Math.floor((uptimeS % HOUR) / MINUTE);
  if (hours > 0) {
    return `up ${hours}h ${minutes}m`;
  }
  return `up ${minutes}m`;
}

// The sentence a version skew earns (item 4's "version skew is visible, since it affects which API a call can
// use"). `null` when the machine runs this build's version — which is the common case and needs no sentence at
// all, where a "same version" note would be one more line to read.
//
// Not a refusal, and never one: ADR-0074 forwards to a peer whatever version it reports, because refusing to
// would make an upgrade a flag day. What the operator needs is that a call the older build does not know answers
// `404` — a fact about an API, not about a machine being wrong.
export function skewNote(version: string, own: string): string | null {
  return version === own
    ? null
    : `version ${version} · this machine runs ${own}, so a call one of them does not know answers 404`;
}

// The three refusals a registration can give, by ADR-0008's codes (ADR-0073): the name, the URL, and a machine
// that answered and is not a Holosmith.
//
// A refusal from this list is a **sentence about the value the operator typed**, and the code in front of it
// would be a word to act on that is not one (`createFailure`'s rule for a project's refusals). Every
// other code keeps its word, because it names something the operator cannot see in the form.
export const HOST_REFUSALS: readonly string[] = ["bad_host_name", "bad_host_url", "not_holosmith"];

export function hostFailure(code: string, message: string): string {
  return HOST_REFUSALS.includes(code) ? message : `${code}: ${message}`;
}

// The two codes that mean **the machine did not answer**: the hub's own `502` and `504` for a forwarded
// call. They earn the peer's message alone, without the code in front, for `hostFailure`'s own reason one step out —
// `upstream_unreachable: workshop could not be reached at http://…` reads as a word to look up about a machine that is
// simply away (the rule on the list's groups, and this is the same rule for the two screens that did not have
// it: a session's page and the settings screen's rows).
export const UPSTREAM_CODES: readonly string[] = ["upstream_unreachable", "upstream_timeout"];

export function isAwayCode(code: string): boolean {
  return UPSTREAM_CODES.includes(code);
}

export function awaySentence(code: string, message: string): string {
  return isAwayCode(code) ? message : hostFailure(code, message);
}

// What a session's machine is called on the screen. `local` is the name this machine's own sessions are reached
// by (GLOSSARY's **Local**), and on a page that shows several machines the operator needs to know that this one is
// the page's own host rather than another row in the registry.
export function hostLabel(host: string): string {
  return host === LOCAL_HOST ? "local · this machine" : host;
}

// What **this** machine is called on its own screens.
//
// `hostLabel` answers for a name in the URL space, where this machine's is the reserved `local`; a machine that has
// been given a `machine_name` of its own says so instead, because that is the string its notifications carry and the
// operator needs to see it — a mismatch with the hub's registry row is then visible on this screen rather than only
// as a `404` when a notification is tapped. The `· this machine` half stays: it is *whose* page this is, which no
// name can say (two machines may be called the same thing by mistake).
export function ownLabel(machineName: string): string {
  return machineName === "" || machineName === LOCAL_HOST
    ? "local · this machine"
    : `${machineName} · this machine`;
}

// One sentence for a machine whose role forwards nothing. A `server` still keeps a registry — the seed is copied to
// every machine so the lists stay aligned — but the forwarding route exists only where a machine forwards
// (ADR-0074), so a hop out of a `server` is its own `404 not_found`, a sentence about no endpoint rather than about
// the machine that was asked. Drawn where the other machines' rows would be, so the screen says why they are absent
// instead of offering a control whose only answer is a refusal (`createOffered`'s rule, one screen over).
export function forwardingNote(role: string): string | null {
  return forwards(role) ? null : `a ${role} machine forwards nothing, so it can read only its own sessions`;
}

// What the Computers screen says about itself, above its cards.
export const COMPUTERS_INTRO =
  "Every machine this one may send a request to. A session lives on exactly one of them.";

// The Add form's one button, and the Remove affordance's question and button.
export const HOST_ADD_LABEL = "Add machine";
export const HOST_REMOVE_LABEL = "Remove";

export function hostRemoveQuestion(host: string): string {
  return `Remove ${host}? Its row is forgotten here; the machine itself is not changed.`;
}

// What a machine's section says while its own answer is still in flight. The list is drawn with this machine's rows
// at once and each machine's group filled as its answer arrives, so one machine that is away cannot hold the whole
// screen back for the hop's bound.
export const GROUP_WAITING = "reading…";

// Whether a refused removal can be retried with `?force=true`: `409 host_busy` is the only code that says the
// request would work if the operator meant it, and its own message names the sessions that are still live.
export function hostForceOffered(code: string): boolean {
  return code === "host_busy";
}

export const HOST_FORCE_LABEL = "Remove anyway";

// Whether this machine offers the new-session form **for itself** (item 5's "a hub-only machine shows no
// new-session affordance for itself").
//
// From `/api/health`'s `role`, which the page already fetches — no new field and no probe. A `hub` runs no
// sessions and refuses `POST /api/sessions` with `403 sessions_disabled` (ADR-0074), so a button there is a button
// whose only answer is that refusal.
export function createOffered(role: string): boolean {
  return role !== "hub";
}

// Which machine a create may name (spec item 11's "the hub is the only thing I open").
//
// A create names its machine **in the path**: the form posts to `POST /api/hosts/<host>/sessions`, which is the
// hub's forwarding route reaching that machine's own `POST /api/sessions` — so the answer is the peer's own row, the
// `403 sessions_disabled` this machine answers for itself stays true, and there is no second route and no `machine`
// key on a create's body (ADR-0074: the owning machine is the URL).
//
// The list is this machine first — when this machine can create at all — then every registry row the last probe
// called `reachable`. An unreachable machine is **not** offered: the answer would be the hop's own refusal, and a
// picker whose choice can only fail is a control with one sentence (ADR-0076 D3's rule, one screen over). The order
// is the registry's, which is by name, so the list is stable between loads.
export function createTargets(
  role: string,
  rows: readonly { name: string; reach: string; url: string }[],
  origin: string,
): string[] {
  const local = createOffered(role) ? [LOCAL_HOST] : [];
  // Two filters, both the screen's own rules one hop out. A machine that does not `forwards` reaches no peer at all
  // (its own `/api/hosts/<name>/…` is a `404 not_found`, which is the sentence `forwardingNote` already draws on the
  // list), so it must offer no peer here. And a registry row whose `url` is this machine is this machine: a seed that
  // names it would otherwise offer one computer twice.
  if (!forwards(role)) {
    return local;
  }
  const reachable = rows
    .filter((row) => row.reach === "reachable" && !isLocalRow(row.url, origin))
    .map((row) => row.name);
  return [...local, ...reachable];
}

// What the form's one button says, before and after the picker moves: the machine is the one thing about this form
// that can point at the wrong computer, so the label names it (item 11's "the UI shows which machine it will run on").
export function startLabel(host: string): string {
  return `Start session on ${hostLabel(host)}`;
}

// What a hub with nothing to offer says, instead of a form whose only choice is unavailable.
export const NO_CREATE_TARGET =
  "no machine is reachable: register one on the Computers screen, or start a session on the machine itself";

// What this machine's session list says about keys, and the two rules the new-session form draws from it.
//
// The ids only, which is the API's rule as much as this type's: a key never leaves the machine it is stored on, and a
// length or a prefix of one is a key (ADR-0093). `providers` is in the provider table's order, and `default_provider`
// is the table's first row — the same id `key set`'s refusal names first, sent by the machine so the page never
// spells it.
export type KeyFacts = { providers: string[]; default_provider: string };

// The model the form starts on when the machine's default provider has a key: `deepseek-v4.1-flash`, the tail of
// the `opencode-go` row on the `openai-completions` shape ADR-0097 added to it — the model the smoke recording
// captures and the keyed create tests store, though ADR-0097 says the real-key turn for it is still owed (ADR-0104). The
// constant is coupled to the provider table's first row, because that is what `default_provider` is: a release that
// made another provider the first row would have to pick that row's tail with it. One constant rather than a table
// of every provider's catalog, which nothing here could keep current, and the qualified form is still worth
// starting from: the bare id is resolved across every provider that has a key, and pi answers several candidates
// with `status: "ambiguous"` (the reading ADR-0050's measurement exists to remove), while `<provider>/` at least
// names one.
export const DEFAULT_MODEL = "deepseek-v4.1-flash";

// The example tail for a machine whose only key is another provider: `claude-haiku-5-5`, the tail of the pair the
// credential path measured, `opencode-go/claude-haiku-5-5` (ADR-0050, ADR-0093) — the model was measured, not this
// provider's pair. Nothing here knows this provider's catalog, so the pair stays an example the operator edits, and
// `DEFAULT_MODEL` is the tail this build's own recording captures.
export const FALLBACK_MODEL = "claude-haiku-5-5";

// The model field's starting value: `<provider>/<model>`, never a bare id.
//
// The provider is the machine's default when this machine has a key for it, else the first one it does have (the list
// is in table order, so that answer is stable), else the default again: a machine with no key starts the field at the
// provider the sentence below tells the operator to store one for, so the two agree. The tail follows the same split:
// the default arm is `DEFAULT_MODEL`, the tail the smoke recording captures and the keyed create tests store; a
// fallback provider gets `FALLBACK_MODEL` qualified with itself, an example the operator owns (see `FALLBACK_MODEL`).
export function modelPrefill(keys: KeyFacts): string {
  const provider = keys.providers.includes(keys.default_provider)
    ? keys.default_provider
    : (keys.providers[0] ?? keys.default_provider);
  const model = provider === keys.default_provider ? DEFAULT_MODEL : FALLBACK_MODEL;
  return `${provider}/${model}`;
}

// What the form says beside itself on a machine with no provider key: the command, with the machine's own default
// provider id. A session created here would start and could not answer, and the key proxy's own sentence about it is
// a `503` the agent's next model call produces — this is the same fact before the session exists, which is the only
// moment it can still be acted on.
export function noKeyNotice(keys: KeyFacts): string | null {
  return keys.providers.length === 0
    ? `no provider key is stored on this machine; run \`holosmith key set ${keys.default_provider}\``
    : null;
}

// The facts the new-session form draws from: the machine the picker names, never this one by default.
//
// A create is a request to the machine in the path, so the model the form prefills and the sentence beside it are
// facts about **that** machine. `own` answers for `LOCAL_HOST`, which `createTargets` puts first exactly when this
// machine can create; `peer` is what that machine's session-list answer carried, or `null` while it has not
// answered.
//
// A peer that has not answered has told this page nothing, and the fallback says no more than that: `providers: []`
// is "unknown" and not "none" (`noKeyNotice` is never drawn from it), and `default_provider` is the one fact every
// machine of one release shares — it is the provider table's first row, which no config key moves.
export function targetKeyFacts(host: string, own: KeyFacts, peer: KeyFacts | null): KeyFacts {
  if (host === LOCAL_HOST) {
    return own;
  }
  return peer ?? { providers: [], default_provider: own.default_provider };
}

// The no-key sentence, drawn only where its subject is: this machine's own store.
//
// It names a file on the machine the operator is looking at and a command run on it, and a peer's store is the peer's
// operator's business — a hub, which the product never asks to store a key at all (`server deploy` skips `key set`
// there), would otherwise say this about every session it forwards.
export function targetNoKeyNotice(host: string, keys: KeyFacts): string | null {
  return host === LOCAL_HOST ? noKeyNotice(keys) : null;
}

// What a session's page says under the sentence when the machine that owns it did not answer at all. The pane, the keys,
// the delete and the Changes sheet are all requests to that machine, so the page offers none of them: this sentence is
// why there is nothing else on the screen.
export const AWAY_DETAIL =
  "every action on a session is a request to the machine that owns it, so they are offered again once it answers";

// What the settings screen says when the registry could not be read: this machine's own row is still true, and the
// other machines are missing for a reason rather than absent.
export function registryMissing(sentence: string): string {
  return `the registry could not be read, so other machines are missing: ${sentence}`;
}

// A session page whose machine went away **while the page was open**. The read that drew the screen
// succeeded, so there is no reply to quote; the stream's own connection failing is the observation, and a screen kept
// populated after it is a claim this machine cannot make (ADR-0017). The record is left where it is — it is what the
// machine last said — and this sentence says so above it.
export const STREAM_LOST =
  "this machine stopped answering: what is below is the last thing it sent before it went";
