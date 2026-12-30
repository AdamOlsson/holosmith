// The app's copy: the sentences, labels and questions a screen prints, the paths its buttons call, and the small
// formatting rules beside them.
//
// These lived in `transcript.ts`, beside the transcript's fold, because the screen that printed them was the one
// the fold fed. The transcript is retired — a session's output is its terminal's bytes (ADR-0147) — so the fold went
// with it and what a screen actually says stayed, under a name that says what it is. Nothing here touches the DOM,
// a `fetch` or an `EventSource`: every rule is a pure function of plain values, which is what lets `npm test`
// measure a sentence with no browser.
//
// The clock is not read here either: a rule that needs "now" takes it as an argument (`shortAge`).

// The six states, spelled as the API spells them (spec item 8).
export type SessionState = "starting" | "idle" | "running" | "stopped" | "error" | "deleting";

// The states in which a session has (or is getting) a running container. One spelling, shared by the row's stream (a
// live row holds one open) and by anything that counts the work in flight.
export const LIVE_STATES: ReadonlySet<SessionState> = new Set<SessionState>([
  "starting",
  "idle",
  "running",
]);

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
// when the restart does. It is here because a session's screen draws it above the box, and this file is where every
// sentence a screen shows is a pure function with a test.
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
//
// A fifth sentence belongs to a state that *does* have a process behind it: `interrupted` is the reason the startup
// reconcile leaves on a row whose turn it cut (ADR-0053), and the box is the only place the page draws it.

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

// What a failed session says when the thing that failed was **a pinned download that did not answer**: the machine's
// build could not reach a host it fetches from, so nothing about the image was judged — the recipe is not what is
// wrong, and the machine's own reason below names the host. It is a sentence of its own because the row carries the
// class (`status_fetch`) and an operator who read `ERROR_NOTICE` would go looking for a broken image; the repair is a
// host that has its network back, and a resume is what tries the build again (ADR-0111).
export const FETCH_UNANSWERED_NOTICE =
  "this session's image could not be built: a download its recipe pins did not answer, so this is the machine's network rather than the image — the machine's own reason is below, and a resume tries the build again";

// What a session being removed says, in the delete's own words (`deleteQuestion`'s order: the stop, the container and
// the worktree). There is no action: a delete is accepted and answered elsewhere, and the row this screen was opened
// from is where it was confirmed.
export const DELETING_NOTICE =
  "this session is being deleted: its container and its worktree are being removed";

// What a live session says when the turn it was in the middle of was cut.
//
// `interrupted` on a live row is the one reason that is news: the process died, the boot's reconcile recovered the row
// and re-provisioned it, and the session settles `idle` carrying that reason so the operator learns what happened to the
// turn (ADR-0053). It is **not** an error — the container is back — so this sentence says what was cut and what was
// kept, and stops there; `ERROR_NOTICE` is the one that reports a failure.
export const INTERRUPTED_NOTICE =
  "the machine restarted mid-turn, so that turn was cut — the session is back and its work is kept";

// What the pane's box draws for one state: the sentence, the machine's drain, and whether Resume is offered.
//
// `sentence` is `null` for the two states a container is up and drawing in — `idle` and `running` — which is the
// rule's whole distinction, and it is deliberately not "has no terminal": a `stopped` or `error` session may hold a
// recorded screen the box draws under the sentence, and one that never launched holds nothing at all. The route
// answers which, and the box says the sentence either way. The one live row that does earn a sentence is the one
// whose reason is `interrupted`: a cut turn is drawn nowhere else on the screen.
export type PaneText = {
  /** The sentence drawn above the box's screen, or `null` when the box has nothing to say. */
  sentence: string | null;
  /** The machine's reason in full, for the one state whose reason is the whole story — `error`'s tail. */
  detail: string | null;
  /** Whether the box offers Resume: `resumeOffered`'s two states, and no others. */
  resume: boolean;
  /** The machine's drain, or `null` when it is taking work: `drainText`'s sentence, drawn above the box. */
  drain: string | null;
};

// ---- the box's emulator outlives its connection (ADR-0180) ------------------------------------
//
// A screen that keeps its emulator keeps the only thing that can say what a session's terminal has drawn: a terminal's
// state is not reconstructible from less than its bytes (ADR-0140), so a pane that is thrown away with its screen is a
// pane whose whole record is replayed the next time somebody looks. The socket is a different question and has a
// different answer — `sweeper` never stops a session with an attached pane (ADR-0141), so the connection goes with the
// screen and the emulator stays.

/**
 * Whether the screen's box keeps the emulator the page already has for this session.
 *
 * **The rule is "while the screen may draw it again".** `idle`, `running`, `stopped` and `error` are the four states
 * whose box draws something — the first two a live terminal, the last two its record (ADR-0145) — and `starting` is
 * kept *across* because every state it can move to is one of those four. `deleting` is the one state that lets go: the
 * record of a deleted session is not a screen anything comes back to.
 *
 * Keeping it across `starting` is what makes a stopped session's resume one screen rather than two replays: entering
 * one draws the record, the automatic resume moves the row to `starting`, and the terminal that comes back at `idle` is
 * a new pty whose bytes are drawn *after* the screen in the box instead of replayed from the session's first chunk
 * (ADR-0154, ADR-0180). A resumed terminal is a new pi on the alternate buffer, so it clears the buffer and repaints —
 * the pane's own grid report is what makes it — and what the kept screen held is never the last thing the operator sees.
 *
 * `kept` is whether the page holds an emulator keyed to this session id. A screen with none has nothing to keep and
 * opens one either way.
 */
export function keepsScreen(state: SessionState, kept: boolean): boolean {
  return kept && state !== "deleting";
}

export function paneText(facts: {
  status: SessionState;
  reason: string | null;
  /**
   * The pinned download a failed build did not reach: the row's `status_fetch`, `null` when the failure is not one the
   * classification names, and **absent** for a row a release before the class wrote. Both mean "no class".
   */
  fetch?: string | null;
  draining: boolean;
}): PaneText {
  return {
    sentence: paneSentence(facts.status, facts.reason, facts.fetch),
    detail: facts.status === "error" ? facts.reason : null,
    // The table's rule and not this file's: the row's button is drawn from the same predicate, so a state that gained
    // a resume row gains both buttons at once and a state that lost one loses both (ADR-0145).
    resume: resumeOffered(facts.status),
    drain: drainText(facts.draining),
  };
}

function paneSentence(
  status: SessionState,
  reason: string | null,
  fetch: string | null | undefined,
): string | null {
  if (status === "starting") {
    return STARTING_NOTICE;
  }
  if (status === "stopped") {
    // The three reasons the machine writes without being asked keep the row's own sentences: an operator reads
    // "nothing was deleted" in the same words on the row and on the screen it opens, and the *fix* is what differs.
    return stoppedNotice(reason) ?? STOPPED_NOTICE;
  }
  if (status === "error") {
    // Which download it was is not drawn: the machine's reason names the host and what it serves, and the class is
    // what says a host is the subject at all. Any class is therefore this session's sentence — a class this build has
    // not heard of still means a fetch, because that is what the column records.
    //
    // `== null` and not `=== null`, deliberately: a row from a release before the class does not carry the key at
    // all, so its `error` rows read `undefined` — and treating that as a class would say "a download did not answer"
    // about every failure that machine ever had.
    return fetch == null ? ERROR_NOTICE : FETCH_UNANSWERED_NOTICE;
  }
  if (status === "deleting") {
    return DELETING_NOTICE;
  }
  // `idle` and `running`: the box is the terminal, and a sentence over a working agent would be one to read past —
  // except for the one reason that is a fact about the turn rather than the state.
  if (reason === "interrupted") {
    return INTERRUPTED_NOTICE;
  }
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
 * other fact is about the machine rather than the row:
 *
 * - **`draining`**: the machine is stopping its sessions and coming back when the restart does, so every POST would be
 *   refused `draining`. Waiting for the restart is the operator's, and the next entry resumes it.
 *
 * **The stop's reason does not narrow it**: `evicted`, `idle_stop`, `disk_quota`, `pi_exit` and a `server_restart` the
 * boot's reconcile did not reach are all the same state, and every one of them is resumable. A rule that read the
 * reason would be a second copy of the transition table in the app, which is what `resumeOffered` exists to prevent.
 */
export function autoResumeOnEnter(facts: {
  status: SessionState;
  draining: boolean;
}): boolean {
  return !facts.draining && resumeOffered(facts.status);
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
 *   sentence says how long it lasts. What is left of the refusals is the machine falling over (`internal`).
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
 * What the failure dialog says, as the sentence it leads with (naming the session) and the machine's own words under it.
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
  name: string;
  attempts: number;
  code: string | null;
  message: string | null;
  reason: string | null;
}): ResumeFailure {
  const tries = facts.attempts === 1 ? "one attempt" : `${facts.attempts} attempts`;
  const reason = facts.reason === null || facts.reason.trim() === "" ? null : facts.reason;
  const sentence =
    facts.code !== null
      ? `the machine refused the resume of ${facts.name} after ${tries}`
      : reason === null
        ? `${facts.name} did not come back after ${tries}`
        : `${facts.name} did not come back after ${tries}, and the machine's own reason is below`;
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

// A number a row cannot count: the em dash says "not measured" where `0` would be a claim about a file git could
// not count (a binary's two counts, `countsText`).
export const NO_DETAIL = "—";

// What a create's refusal says in the form's error area.
//
// The project's refusals are the project's, not the request's: the operator has to be told what is wrong with
// the repository — or with the recipe its sessions' image is built from, or with the project's own `holosmith.toml`,
// whose sentence names the file, the line and the column to edit — and a `git_not_directory:` prefix in front of that
// sentence is a machine word the phone cannot act on. The story asks for exactly this — "the UI explains the refusal
// in one sentence rather than showing a code" — so these codes drop the prefix and every other answer keeps the
// `code: message` shape the rest of the page uses.
export const PROJECT_REFUSALS: readonly string[] = [
  "git_not_directory",
  "submodules_present",
  "worktree_config_enabled",
  "unusable_image",
  "project_file",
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
// **Not** `createFailure`: its five project codes are the only refusals that drop the prefix, and no route the other
// callers reach answers one of them.
export function sheetFailure(code: string | null, message: string): string {
  return code === null ? message : `${code}: ${message}`;
}

// What the row says after a delete was accepted.
//
// The sentence names the session and promises only its record: a delete keeps pi's transcript and the launch/exit log,
// under the data root, and nothing else. The record is not a backup and cannot restore a worktree, so a sentence
// promising recovery would be the promise this build retired.
export function deletedNotice(name: string): string {
  return `${name} deleted — only the session's record was kept`;
}

// What a delete's confirmation asks, and the words on its buttons.
//
// The sentence names the session, because a sheet that covers the list has no row under it to point at. The order is
// the request's own — the stop, the container, the worktree — and the worktree clause says the *uncommitted* work goes
// with it, because that is where an operator is told once: there is no second confirmation for a dirty worktree, so
// the one sentence has to carry it.
export function deleteQuestion(name: string): string {
  return `${name} will be stopped, its container removed and its worktree deleted, along with any uncommitted work in it. This can't be undone.`;
}

export const DELETE_LABEL = "Delete session";

// The delete sheet's title, which is not the button's word: the sheet covers the list and has no row under it to point
// at, so the title says which session is about to go rather than naming the action twice.
export const DELETE_TITLE = "Delete this session?";

export const KEEP_LABEL = "Keep session";

// The second confirmation's words, drawn only when the session's branch has commits no existing local `main` or
// `master` holds.
//
// The first sheet's *Delete session* reads `/commits` before it sends anything, and `unmerged > 0` is what earns this
// second dialog: the count is the operator's own look before the leap, and a branch whose work was landed in a target
// does not count, because deleting it would destroy nothing the target does not have. The sentence says what the count
// is rather than what it means. There is no dialog for a dirty worktree, which is the first sheet's sentence.
export const COMMITS_TITLE = "Delete this session's commits?";

/// The count as the second dialog says it: one commit is a commit, and everything else is commits — the verb and the
/// pronoun follow the count for the same reason, because a sentence in front of a destructive press that says "1
/// commit that are not" is a sentence the operator has to read twice. A repository with neither `main` nor `master`
/// falls back to the ahead count, and the sentence still holds: no such branch holds them.
export function commitsQuestion(name: string, commits: number): string {
  const one = commits === 1;
  const many = one ? "1 commit" : `${commits} commits`;
  const verb = one ? "is" : "are";
  const pronoun = one ? "it" : "them";
  return `${name} has ${many} that ${verb} not on main or master. Deleting the session deletes ${pronoun} too. This can't be undone.`;
}

export const DELETE_COMMITS_LABEL = "Delete commits too";

// The trash button's accessible name, with its row's session name in it.
//
// A screen reader hears one button per row and would otherwise hear ten called "Delete session", with no way to
// tell which row it is on. The name is what the row shows, and it is also what keeps the words "Delete session" in
// the shipped bundle, where a case greps for them.
export function deleteSessionLabel(name: string): string {
  return `Delete session ${name}`;
}

// What a row's Resume button says, and its accessible name with the row's session name in it.
//
// The same split the trash button's has, for the same reason: "Resume" is what a thumb reads, and a screen reader
// hearing ten buttons called "Resume" with no way to tell which row is the thing a name in the label fixes.
export const RESUME_LABEL = "Resume";

export function resumeSessionLabel(name: string): string {
  return `Resume session ${name}`;
}

// --- the single-machine paths --------------------------------------------------------------
//
// One machine, one API: every path the page spells goes straight to `/api/<rest>`. Why a function rather than a
// `${...}` in each caller: a path the page spells is a string a `web/test/` case pins (ADR-0067's lesson), and seven
// call sites spelling one prefix is how the eighth forgets it.

export function apiPath(rest: string): string {
  const tail = rest.replace(/^\/+/, "");
  return `/api/${tail}`;
}

// One session's route.
export function sessionPath(id: string): string {
  return apiPath(`sessions/${encodeURIComponent(id)}`);
}

// One of a session's actions.
export function sessionActionPath(id: string, action: string): string {
  return `${sessionPath(id)}/${action}`;
}

// The sessions screen's address, and the app bar's mark's way home (ADR-0161).
//
// `/` is the list: `screens.ts`'s `screenFor` answers this screen for every path that is not one session's address,
// and the server answers the app shell for all of them (ADR-0007) — so this is the one address every other address
// falls back to, and the one the bar can link to without knowing which screen it was drawn over.
export const HOME_PATH = "/";

// Where a session's page is: `/sessions/<id>`, which is the only session address the one machine has.
export function sessionHref(id: string): string {
  return `/sessions/${encodeURIComponent(id)}`;
}

// Where the stream is. One spelling, so the list and the screen cannot ask for different paths,
// and no `since=` parameter is invented: the browser resends the last SSE `id` (a seq) as
// `Last-Event-ID` and the server replays after it (ADR-0014).
export function streamPath(id: string): string {
  return sessionActionPath(id, "events");
}

// "Okay" for the device-attachment notice's one dismissing button.
export const DEVICE_NOTICE_OK_LABEL = "Okay";

// The device-attachment notice's sentence, or `null` when the row records no failed attachment.
//
// `names` is the row's `device_notice`: logical names in requested order, `null` when every requested device attached
// (or none were requested), and absent on a row from a release before the column wrote. An empty list means the same
// as `null` rather than a sentence with no names. `join(", ")` preserves the requested order.
export function deviceNoticeText(names: readonly string[] | null | undefined): string | null {
  if (names == null || names.length === 0) {
    return null;
  }
  return `Devices could not be attached: ${names.join(", ")}. The session started without them.`;
}

// The acknowledgement route for one session's device notice.
export function deviceNoticeAckPath(id: string): string {
  return sessionActionPath(id, "device-notice/ack");
}

// The session id from `/sessions/<id>`; every other address, including the retired machine-qualified shape, is null.
export function sessionIdFromPath(pathname: string): string | null {
  const segments = pathname.split("/");
  // A leading slash gives an empty first segment: ["", "sessions", "<id>"].
  if (segments[0] !== "" || segments.length !== 3 || segments[1] !== "sessions") {
    return null;
  }
  const id = segments[2];
  return id === "" ? null : id;
}

// --- the Changes sheet (ADR-0067) --------------------------------------------------------
//
// Item 12's screen, and the reason every string below is a function: `npm test` is the only gate that can see a
// sentence, so the sheet's rules live here rather than in `main.ts`'s event handlers (ADR-0018's rule, applied to
// the first story since phase 1 that adds a screen's worth of copy).

// The sheet's trigger word: the Box button's visible text and the terminal-bar icon's accessible name (ADR-0220).
export const CHANGES_LABEL = "Changes";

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
export function diffPath(id: string, path: string): string {
  return `${sessionPath(id)}/changes/diff?path=${encodeURIComponent(path)}`;
}

// ---- the sessions screen's rows -------------------------------------------------------------
//
// The list is one flat card per session: a mark, the derived session name over a mono line carrying the project tag,
// the state and the last-active age, and the trash. The mark's colour says nothing about the state — five colours are
// handed out by the session's own id, so two sessions are told apart at a glance and a colour that *meant* something
// would have to mean the same thing on every phone (`DOT_COUNT`). The state is a word in the meta line, which is
// where a reader gets it.

// How many marks there are, and therefore the range of `dotIndex`.
export const DOT_COUNT = 5;

// Which mark a session carries. A hash of the id rather than the row's index: a row's place in the list moves when
// another session is created or deleted, and a colour that changed under the operator would be a second signal
// pretending to be the first.
export function dotIndex(id: string): number {
  let hash = 0;
  for (const character of id) {
    hash = (hash * 31 + character.charCodeAt(0)) >>> 0;
  }
  return hash % DOT_COUNT;
}

// The state as a row says it. `error` is the wire's word for a session that failed, and "failed" is what an
// operator reads; every other state is spelled as the API spells it, so the two vocabularies cannot drift into
// four words for one state.
export function stateWord(state: SessionState): string {
  return state === "error" ? "failed" : state;
}

export const MINUTE_S = 60;
export const HOUR_S = 60 * MINUTE_S;
export const DAY_S = 24 * HOUR_S;

// How long ago, as the row's one mono line can hold it: `12m`, `2h`, `yesterday`, `3d`. A sentence ("3 min ago") is
// what the row's meta line used to carry, and one line with three facts in it has room for the compact form only.
// `now` is passed in rather than read here, because a rule with a clock inside it cannot be tested.
export function shortAge(at: number, now: number): string {
  const elapsed = now - at;
  if (elapsed < MINUTE_S) {
    return "now";
  }
  if (elapsed < HOUR_S) {
    return `${Math.floor(elapsed / MINUTE_S)}m`;
  }
  if (elapsed < DAY_S) {
    return `${Math.floor(elapsed / HOUR_S)}h`;
  }
  if (elapsed < 2 * DAY_S) {
    return "yesterday";
  }
  return `${Math.floor(elapsed / DAY_S)}d`;
}

// The row's one line: the project tag, the state, and how long ago it last did anything.
export function rowMeta(project: string, state: SessionState, at: number, now: number): string {
  return `${project} · ${stateWord(state)} · ${shortAge(at, now)}`;
}

// The row's `title`: the exact local timestamp of its last activity, which a pointer or a long press can read. The
// format is fixed rather than `toLocaleString`, so the same instant reads the same on every phone's locale.
export function lastActiveTitle(at: number): string {
  return `last active ${localStamp(new Date(at * 1000), true)}`;
}

// The browser tab's title: the app's name on the list, and the session's name and project on its screen.
export const DEFAULT_DOCUMENT_TITLE = "Holosmith";

export function sessionDocumentTitle(name: string, project: string): string {
  return `${name} · ${project}`;
}

// What the list says when it holds no sessions at all: a machine nothing has been created on yet, which is a state and
// not a failure, so it is one sentence in the list rather than an error beside it.
export const NO_SESSIONS_YET = "No sessions yet.";

// The three thinking levels the form offers, and the one it starts on. The value is what the create's body carries:
// the agent's own level name, lowercase, because that is what pi reads.
export type Thinking = { value: string; label: string };

export const THINKING_OPTIONS: readonly Thinking[] = [
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
];

export const DEFAULT_THINKING = "medium";

// The sheet's title, which is also the name a screen reader announces it by: one constant, because the `<h2>` and the
// dialog's `aria-label` are the same words and two spellings of one title is how they drift.
export const NEW_SESSION_TITLE = "New session";

// The hint under the form's one checkbox: a create's network switch decides whether the session reaches the egress
// allow-list at all, and the label says nothing about what an unticked box means.
export const NETWORK_HINT = "Off means the session has no egress at all.";

// The new-project sheet's words: its title, which is also the name a screen reader announces it by, and the two
// placeholders the design draws. A placeholder is a word the page prints, so it is here with the sentences; the sheet
// itself is `main.ts`'s, beside the two it sits next to.
export const NEW_PROJECT_TITLE = "New project";
export const PROJECT_NAME_PLACEHOLDER = "holosmith";
export const GIT_URL_PLACEHOLDER = "https://github.com/you/holosmith.git";

// The sentence under the address: where the project lands, and what an empty address does instead. `<name>` stands in
// while there is no name to print, because the sentence describes the field before it describes the operator's own
// project — the design draws it that way in the empty frame.
//
// **The empty address is the only address this page can act on.** A press with a name and no address is
// `POST /api/projects`, which makes the project and the `holosmith.toml` its sessions' image is named by; a press with
// an address in the field is [`CLONE_NOT_AVAILABLE`], because a clone takes as long as a clone takes and belongs to a
// job rather than to a request that holds. The sentence says which is which before the press, so the refusal is never
// the first time an operator hears it.
export function cloneHint(name: string): string {
  return `Creates projects/${name === "" ? "<name>" : name}. Leave the address empty — cloning from this page is not available yet.`;
}

// What a press with an address in the field answers, in the page and without a request.
//
// The route behind the press makes a project and nothing else, so an address has nowhere to go: cloning is
// `holosmith project add <url>`, which is the command that already does it, and the sentence names it and points at the
// field that has to be empty — the operator's next move is one edit to a field they are already looking at. No
// backticks and no code prefix: this is painted into a `<p>` beside the field (ADR-0162).
export const CLONE_NOT_AVAILABLE =
  "Cloning from this page is not available yet: run holosmith project add <url> on the machine, then press again with the address empty.";

// The one rule the sheet can check without asking the machine, and the sentence a name that breaks it gets: the
// checkout is `projects/<name>`, so the name is a single path segment — 1 to 255 characters of letters, digits, dot,
// underscore and dash, and not `.` or `..`, which are the two segments that leave the projects root while being spelled
// like a name — and not `.worktrees`, the reserved directory the sessions' worktrees live in, where a project is one no
// list and no report would show.
//
// **The rule has one owner and it is not this file**: `crates/holosmith-controller/src/projects/projects.rs`'s `name_is_valid` is what the
// create and `project add` ask, and this is a second spelling of it because the page has to draw the design's refusal
// frame before there is a route to refuse it. Two things keep the copy honest — `project add`'s own sentence is copied
// below word for word, and a `bad_project` answer from the route this press calls replaces it (`createFailure`, which
// the create sheet uses for the same code).
//
// **An empty name is not a refusal.** There is nothing to be wrong yet: the sheet's press is off until a character is
// typed, and a red sentence under an untouched field would be an accusation.
const PROJECT_NAME = /^[A-Za-z0-9._-]{1,255}$/;

// `crates/holosmith-controller/src/git/worktree.rs`'s `WORKTREES`: the directory every session's worktree lives in, which that file's
// two readers skip, so a project of that name is one nothing lists.
const WORKTREES = ".worktrees";

export function projectNameRefusal(name: string): string | null {
  if (
    name === "" ||
    (name !== "." && name !== ".." && name !== WORKTREES && PROJECT_NAME.test(name))
  ) {
    return null;
  }
  // `projects.rs`'s sentence, less the value it names (the field is already showing it), the markdown quotes a
  // terminal reads and a phone does not, and the trailing clauses about the projects root and the worktree directory,
  // which are the reason rather than the rule.
  return "A project name is one path segment: 1 to 255 characters of letters, digits, dot, underscore and dash, and not \".\", \"..\" or \".worktrees\".";
}

// The models the form offers. One, by the design: the machine stores a DeepSeek key and the product is scaffolding
// for that pair, so a catalog and a route to fetch one are not in this build.
export const MODELS: readonly string[] = ["deepseek-v4.1-flash"];

// The projects the form offers: the unique non-empty names the input names, in the order it answered them.
//
// Two sources and one list, because the machine's own answer is what makes a project with no sessions selectable at
// all — `GET /api/projects` — while the rows are what a machine that could not be asked still shows. A name in both is
// one option, in the order the project list put it. A select of names in front of the operator is a list with no way to
// be wrong, and a name the create refuses is one the operator has not got in front of them anyway.
//
// An empty input is empty (`[]`): no project exists unless the machine lists it or a session row names it, so there is
// no synthetic option.
export function projectOptions(projects: readonly string[]): string[] {
  const unique: string[] = [];
  for (const project of projects) {
    if (project !== "" && !unique.includes(project)) {
      unique.push(project);
    }
  }
  return unique;
}

// Whether a session can be started from the projects a screen knows. One rule for both presses — the sessions
// screen's `New session` and the new-session sheet's `Start session` — because a create with no project option would
// post an empty project. `projectOptions` is the rule: no options, no start.
export function canStartSession(projects: readonly string[]): boolean {
  return projectOptions(projects).length > 0;
}

// A session page whose machine went away **while the page was open**. The read that drew the screen
// succeeded, so there is no reply to quote; the stream's own connection failing is the observation, and a screen kept
// populated after it is a claim this machine cannot make (ADR-0017). The record is left where it is — it is what the
// machine last said — and this sentence says so above it.
export const STREAM_LOST =
  "this machine stopped answering: what is below is the last thing it sent before it went";

// ---- the Retrospective screen (ADR-0211) --------------------------------------------------------
//
// One operator-triggered analysis of archived session files: its status, its trigger, its history and one report at
// `/retrospective/<stamp>`. Everything a screen prints or compares is here, pure and tested without a browser; the
// report's markdown is `markdown.ts`'s and its finding sections are `retro.ts`'s.

export type RetroReport = {
  stamp: string;
  title: string;
};

export type RetroStatus = {
  running: boolean;
  error: string | null;
  reports: RetroReport[];
};

export const RETRO_PATH = "/retrospective";
export const MENU_LABEL = "Menu";
export const RETRO_MENU_LABEL = "Retrospective";
export const RETRO_TITLE = "Retrospective";
export const RETRO_RUN_LABEL = "Run retrospective";
export const RETRO_RUNNING_TEXT = "retrospective running...";
export const RETRO_NOTHING_NEW = "nothing new to analyze";
export const RETRO_HISTORY_EMPTY = "No retrospectives yet.";
export const RETRO_BACK_LABEL = "Back";
export const RETRO_COPY_TICKET_LABEL = "Copy ticket";
export const RETRO_COPIED_LABEL = "Copied";
export const RETRO_COPY_FAILED = "the ticket could not be copied to the clipboard";

export function retrospectPath(): string {
  return apiPath("retrospect");
}

export function retrospectReportPath(stamp: string): string {
  return `${retrospectPath()}/reports/${encodeURIComponent(stamp)}`;
}

export function retrospectReportHref(stamp: string): string {
  return `${RETRO_PATH}/${encodeURIComponent(stamp)}`;
}

const RETRO_STAMP = /^\d{8}T\d{6}Z$/;

// The stamp from `/retrospective/<stamp>`, and null for every other address: the list itself, a retired address, a
// stamp-shaped segment that is not one, or extra segments. The route and the screen agree on one rule.
export function retroStampFromPath(pathname: string): string | null {
  const segments = pathname.split("/");
  if (
    segments[0] !== "" ||
    segments.length !== 3 ||
    segments[1] !== "retrospective" ||
    segments[2] === undefined ||
    !RETRO_STAMP.test(segments[2])
  ) {
    return null;
  }
  return segments[2];
}

export function retroRunningText(running: boolean): string | null {
  return running ? RETRO_RUNNING_TEXT : null;
}

export function retroRunDisabled(running: boolean, posting: boolean): boolean {
  return running || posting;
}

export function retroOutcome(reason: string | null): string | null {
  return reason === "nothing_new" ? RETRO_NOTHING_NEW : null;
}

// A report's title, with the stamp standing in when the server gave none: the history row always has a second line,
// and an untitled report is still one that exists.
export function retroReportTitle(report: RetroReport): string {
  const title = report.title.trim();
  return title === "" ? report.stamp : title;
}

// The report's stamp as the operator's own clock reads it: `YYYY-MM-DD HH:mm` in the browser's local zone, with no
// locale-dependent `toLocaleString`. A stamp that is not the fixed UTC shape is returned unchanged rather than
// guessed at.
export function retroHistoryTime(stamp: string): string {
  const match = /^(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})Z$/.exec(stamp);
  if (match === null) {
    return stamp;
  }
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hour = Number(match[4]);
  const minute = Number(match[5]);
  const second = Number(match[6]);
  const at = new Date(Date.UTC(year, month - 1, day, hour, minute, second));
  if (
    Number.isNaN(at.getTime()) ||
    at.getUTCFullYear() !== year ||
    at.getUTCMonth() !== month - 1 ||
    at.getUTCDate() !== day ||
    at.getUTCHours() !== hour ||
    at.getUTCMinutes() !== minute ||
    at.getUTCSeconds() !== second
  ) {
    return stamp;
  }
  return localStamp(at, false);
}

function pad2(value: number): string {
  return String(value).padStart(2, "0");
}

function pad4(value: number): string {
  return String(value).padStart(4, "0");
}

// One local-time stamp: `YYYY-MM-DD HH:mm` with the seconds when asked, built from the local `Date` getters rather
// than a locale-dependent `toLocaleString` so the same instant reads the same on every phone.
function localStamp(when: Date, withSeconds: boolean): string {
  const date = `${pad4(when.getFullYear())}-${pad2(when.getMonth() + 1)}-${pad2(when.getDate())}`;
  const clock = `${pad2(when.getHours())}:${pad2(when.getMinutes())}`;
  return withSeconds ? `${date} ${clock}:${pad2(when.getSeconds())}` : `${date} ${clock}`;
}

// The copy button's accessible name: the visible word is the same on every finding, and the heading says which one.
export function retroCopyLabel(heading: string): string {
  return `Copy ticket for ${heading}`;
}

// ---- the Update sheet (ADR-0212, ADR-0216) -----------------------------------------------------
//
// The app bar menu's second item opens a sheet over the current screen: the updater's report, its log tail and two
// presses — the Update press that asks the broker to launch the fixed ephemeral updater, and the Update repair press
// (`Fix update`) that starts a repair session from a failed report. The sheet's sentences and rules are here, pure and
// tested without a browser; `main.ts` is the sheet itself and `repair.ts` holds the repair-message delivery rule.

export type UpdateStatus = "idle" | "running" | "succeeded" | "failed" | "rolled_back";

export type UpdateReport = {
  status: string;
  commit: string | null;
  previous_commit: string | null;
  started_at: number | null;
  finished_at: number | null;
  message: string | null;
};

export const UPDATE_MENU_LABEL = "Update";
export const UPDATE_TITLE = "Update";
export const UPDATE_BUTTON_LABEL = "Update";
export const UPDATE_REPAIR_BUTTON_LABEL = "Fix update";
export const UPDATE_IDLE_TEXT = "No update has run on this machine yet.";
export const UPDATE_RUNNING_TEXT = "Update running...";
export const UPDATE_SUCCEEDED_TEXT = "Update complete.";
export const UPDATE_FAILED_TEXT = "Update failed.";
export const UPDATE_ROLLED_BACK_TEXT =
  "Update failed and the previous version was restored.";
export const UPDATE_POLL_MS = 1500;
export const UPDATE_LOG_LINES = 40;

export function updatePath(): string {
  return apiPath("update");
}

export function updateLogPath(): string {
  return apiPath("update/log");
}

export function updateRepairPath(): string {
  return apiPath("update/repair");
}

// A commit id as the Update sheet shows it: seven characters or nothing, because a null or empty value names no
// commit and the line that prints it is hidden rather than left reading `commit `.
export function shortCommit(commit: string | null): string | null {
  if (commit === null || commit === "") {
    return null;
  }
  return commit.slice(0, 7);
}

// What the sheet's status line says. `waiting` is a `202 started` whose report has not arrived yet; an unknown word
// from a newer updater reads as a failure while its message and log still show.
export function updateStatusText(report: UpdateReport | null, waiting: boolean): string {
  if (waiting) {
    return UPDATE_RUNNING_TEXT;
  }
  if (report === null || report.status === "idle") {
    return UPDATE_IDLE_TEXT;
  }
  switch (report.status) {
    case "running":
      return UPDATE_RUNNING_TEXT;
    case "succeeded":
      return UPDATE_SUCCEEDED_TEXT;
    case "failed":
      return UPDATE_FAILED_TEXT;
    case "rolled_back":
      return UPDATE_ROLLED_BACK_TEXT;
    default:
      return UPDATE_FAILED_TEXT;
  }
}

export function updateCommitLine(report: UpdateReport | null): string | null {
  const short = report === null ? null : shortCommit(report.commit);
  return short === null ? null : `commit ${short}`;
}

export function updatePreviousLine(report: UpdateReport | null): string | null {
  const short = report === null ? null : shortCommit(report.previous_commit);
  return short === null ? null : `previous ${short}`;
}

export function updateButtonDisabled(
  report: UpdateReport | null,
  posting: boolean,
  waiting: boolean,
): boolean {
  return posting || waiting || report?.status === "running";
}

export function updatePolling(report: UpdateReport | null, waiting: boolean): boolean {
  return waiting || report?.status === "running";
}

// The last `lines` of the log text, joined with the newlines they arrived with. An empty log is the empty string, and a
// log shorter than the bound is the whole log.
export function updateLogTail(text: string, lines = UPDATE_LOG_LINES): string {
  if (text === "" || lines <= 0) {
    return "";
  }
  return text.split("\n").slice(-lines).join("\n");
}

// The report's plain message, trimmed, or null when there is none to show.
export function updateMessage(report: UpdateReport | null): string | null {
  if (report === null || report.message === null) {
    return null;
  }
  const trimmed = report.message.trim();
  return trimmed === "" ? null : trimmed;
}

// Whether the Update sheet offers its repair press: only a report that says the update failed or rolled back, and
// never while a newer run is waiting for its report.
export function updateRepairVisible(report: UpdateReport | null, waiting: boolean): boolean {
  if (waiting || report === null) {
    return false;
  }
  return report.status === "failed" || report.status === "rolled_back";
}

// Control characters in a report field become spaces so the repair message stays one terminal line.
const REPAIR_CONTROL_CHARS = /[\u0000-\u001f\u007f-\u009f]/g;
const REPAIR_WHITESPACE = /\s+/g;

function repairField(value: string | null): string | null {
  if (value === null) {
    return null;
  }
  const clean = value.replace(REPAIR_CONTROL_CHARS, " ").replace(REPAIR_WHITESPACE, " ").trim();
  return clean === "" ? null : clean;
}

// The opening message the repair session receives in its terminal: one line naming whichever report fields survive
// cleaning, the two copied files and the worktree, and asking for the fix to be committed on the current branch.
export function updateRepairMessage(report: UpdateReport | null): string {
  const parts: string[] = [];
  const status = repairField(report?.status ?? null);
  if (status !== null) {
    parts.push(`status: ${status}`);
  }
  const commit = repairField(report?.commit ?? null);
  if (commit !== null) {
    parts.push(`commit: ${commit}`);
  }
  const previous = repairField(report?.previous_commit ?? null);
  if (previous !== null) {
    parts.push(`previous commit: ${previous}`);
  }
  const message = repairField(report?.message ?? null);
  if (message !== null) {
    parts.push(`message: ${message}`);
  }
  const summary = parts.length === 0 ? "" : ` (${parts.join(", ")})`;
  return `The last update failed${summary}. Read $PI_CODING_AGENT_DIR/update/report.json and $PI_CODING_AGENT_DIR/update/update.log, diagnose and fix the update failure in /work, and commit the fix on the current branch.`;
}

// ---- the dictation terminal bar -----------------------------------------------------------------
//
// The session screen's bottom dock: one microphone button and the live draft bubble above it. The sentences are here
// for the same reason as every other screen's — `npm test` is the only gate that can read one — and the button has no
// tooltip: disabled means off or down and says neither.

export const DICTATION_MIC_LABEL = "Hold to dictate";
export const DICTATION_NOTICE_MS = 6000;
export const DICTATION_MIC_DENIED_NOTICE =
  "microphone permission was denied, so dictation did not record";
export const DICTATION_BUSY_NOTICE =
  "another dictation is already recording on this machine";
export const DICTATION_EMPTY_NOTICE =
  "no speech was recognized, so nothing was inserted";
export const DICTATION_FAILED_NOTICE = "dictation failed, so nothing was inserted";
export const DICTATION_UNAVAILABLE_NOTICE =
  "dictation is unavailable right now, so nothing was inserted";
export const DICTATION_MAX_NOTICE =
  "dictation reached its maximum hold time, so recording stopped";
export const DICTATION_TERMINAL_GONE_NOTICE =
  "the terminal is no longer connected, so the dictated text was discarded";

/** The bar is drawn only while the session has a live terminal; `starting`, `stopped`, `error` and `deleting` hide it. */
export function dictationBarVisible(state: SessionState): boolean {
  return state === "idle" || state === "running";
}

/**
 * The Box carries Changes only when the session has a record to inspect (`stopped` and `error`, the same two states
 * that offer Resume); `starting` and `deleting` have no action and no live terminal to carry the terminal-bar icon
 * (ADR-0220, ADR-0221).
 */
export function changesBoxVisible(state: SessionState): boolean {
  return state === "stopped" || state === "error";
}

export function dictationPath(): string {
  return apiPath("dictation");
}

export function dictationStreamPath(): string {
  return apiPath("dictation/stream");
}

/** The server's error-frame words mapped to the named notices; everything except unreachable is a failure. */
export function dictationErrorNotice(error: string): string {
  return error === "unavailable" ? DICTATION_UNAVAILABLE_NOTICE : DICTATION_FAILED_NOTICE;
}

/** A pre-upgrade refusal has no readable body in a browser, so the refreshed status read says which refusal it was. */
export function dictationRefusalNotice(available: boolean | null): string {
  if (available === null) {
    return DICTATION_FAILED_NOTICE;
  }
  return available ? DICTATION_BUSY_NOTICE : DICTATION_UNAVAILABLE_NOTICE;
}
