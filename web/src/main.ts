// The app shell: the screens that share one header and one stream. `/` is the machine's health, the
// session list and the new-session form; `/sessions/<id>` is one session's terminal and the chrome around it.
// Every value either screen shows came from a response or from a stream frame, so a
// reconnect has nothing to reconcile and there is no cache to invalidate (ADR-0017). The one value
// the list keeps that is not on screen is the pending Idempotency-Key a retry has to repeat.
//
// The screen's words and paths are `copy.ts`'s — every sentence it prints is a pure function tested without a DOM.
// The terminal's own rules are two modules: the pane is `terminal.ts`'s (ADR-0142) and the keystrokes a phone
// cannot type are `keys.ts`'s (ADR-0143). What the event stream still carries is the machine's own frames — a
// `session.status` per transition and an `error` per policy — and they are drawn beside the pane rather than folded
// into a transcript (ADR-0147).

import {
  CANCEL_LABEL,
  COMPUTERS_INTRO,
  COUNTS_UNKNOWN,
  DELETE_LABEL,
  DELETE_QUESTION,
  FORCED_DELETE_LABEL,
  GROUP_WAITING,
  HOST_ADD_LABEL,
  HOST_FORCE_LABEL,
  HOST_REMOVE_LABEL,
  LIVE_STATES,
  LOCAL_HOST,
  NOTHING_COMMITTED,
  NO_CREATE_TARGET,
  RESUME_LABEL,
  STRATEGIES,
  UNSAVED_WORK_NOTICE,
  AWAY_DETAIL,
  awaySentence,
  isAwayCode,
  apiPath,
  ciWarning,
  createFailure,
  createTargets,
  expiryText,
  conflictLine,
  countsLine,
  deletedNotice,
  deleteSessionLabel,
  diffPath,
  drainText,
  fileLine,
  forwards,
  forwardingNote,
  hostFailure,
  hostForceOffered,
  hostLabel,
  hostRemoveQuestion,
  isLocalRow,
  lastCheckText,
  mergeBlocked,
  mergedNotice,
  modelPrefill,
  networkText,
  ownLabel,
  paneText,
  preselectedTarget,
  previewShown,
  previewUrl,
  publishQuestion,
  publishVisible,
  publishedNotice,
  reachText,
  relativeTime,
  resumeOffered,
  resumeSessionLabel,
  sessionActionPath,
  sessionCounts,
  sessionCountsText,
  sessionHref,
  sessionIdFromPath,
  sessionPath,
  sheetFailure,
  skewNote,
  startLabel,
  stateText,
  stoppedDetail,
  STREAM_LOST,
  streamPath,
  targetKeyFacts,
  targetNoKeyNotice,
  targetOptions,
  uptimeText,
  type Changes,
  type Kept,
  type KeyFacts,
  type Merged,
  type Published,
  type SessionState,
} from "./copy";
import {
  SERVICE_PATH,
  CANDIDATE_PATH,
  POLL_INTERVAL_MS,
  PROMOTE_LABEL,
  PROMOTE_WAIT,
  SERVICE_CARD_SENTENCE,
  SERVICE_LINK_LABEL,
  UPDATE_PATH,
  candidateFacts,
  candidateText,
  detailText,
  endingText,
  jobHead,
  jobLines,
  jobRunning,
  liveText,
  isThisRun,
  promoteBody,
  promoteOffered,
  type Candidate,
  type Report,
} from "./service";
// The pane's emulator, and the app's only import of it: every other module knows one by its nine functions
// (`terminal.ts`, ADR-0142).
import { open as openPane, type Grid, type Pane } from "./terminal";
// The terminal's keys: what a key sends and what a sticky Ctrl does, which are rules a node test can measure and a
// screen cannot show (`keys.ts`, ADR-0143).
import { Ctrl, KEYS, sequence, type KeyId } from "./keys";

type Health = {
  name: string;
  version: string;
  role: string;
  uptime_s: number;
  // What this machine calls itself: the `machine_name` config key, `local` for a machine that has no name of its
  // own. The create form's first option is labelled with it, so the string a forwarded call is built from is one the
  // operator can see.
  machine_name: string;
  // The origin a session's preview is served on: the listener's own origin, never the control one.
  preview_origin: string;
  // Whether this machine is refusing new work while it waits for its turns and a restart. The Service screen draws it
  // beside the version, and withholds the promotion button while it is set.
  draining: boolean;
};

type ErrorEnvelope = {
  code: string;
  message: string;
};

// The four provisioning steps, in order (ADR-0015).
type Step = "worktree" | "network" | "container" | "pi";

// One list element: the columns this screen renders out of the row's fifteen.
type Session = {
  id: string;
  project: string;
  model: string;
  status: SessionState;
  status_reason: string | null;
  last_active_at: number;
  // When the state became `stopped`, and `null` in every other state (ADR-0016's one writer keeps the two in
  // step). The list draws the days it has left from this and the machine's window.
  stopped_at: number | null;
};

// One session's row as the session screen reads it: the same fifteen columns, of which the list only
// draws six. `thinking` and `network` are what the create was accepted with, so the screen can say
// how the agent is configured without a second endpoint.
type SessionDetail = Session & {
  thinking: string;
  network: boolean;
};

// The key the create carries. `crypto.randomUUID` is the platform's own UUID, but it exists only in
// a secure context, and the control listener is plain HTTP unless it sits behind `tailscale serve`.
// The fallback is the same CSPRNG (`getRandomValues` works everywhere), formatted as a v4 UUID by
// hand: six lines rather than a dead button on the dev instance the operator actually opens.
function newKey(): string {
  if (typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

// The list's body: the rows and the machine settings the screen starts from (ADR-0017).
type SessionList = {
  sessions: Session[];
  network_default: boolean;
  // The machine's stopped-session window in days: the row carries `stopped_at`, this carries the
  // number, and the page adds them. One clock — the browser's — draws the countdown.
  stopped_ttl_days: number;
  // The providers this machine has a key for, in the provider table's order (`KeyFacts`), and which id
  // is the table's first row. Ids only, never a value: the form's model example and its no-key sentence are
  // both built from these two, so the page spells neither.
  providers: string[];
  default_provider: string;
};

// The payload of a `session.status` event (ADR-0016). `from === to` is a provisioning step report.
type StatusFrame = {
  from: SessionState;
  to: SessionState;
  step: Step | null;
  reason: string | null;
};

// The six states are `SessionState` in `copy.ts`: one spelling, shared by the list, the screen
// and the stream.

// A response or the ADR-0008 envelope that refused it, so one path renders either.
type Answer<T> =
  | { ok: true; value: T }
  | { ok: false; code: string; message: string };

// The app shell's one node, and the only element every render starts from.
const app = document.querySelector<HTMLElement>("#app");

// The Computers screen's address, and the header's rule: one link per **other** screen, and never one to the page
// you are on — a link to the page you are reading is a no-op the operator has to read before ignoring it. Three
// screens are listed, and a session's own page is not among them: it is reached from a row.
const COMPUTERS_PATH = "/computers";

type NavLink = { href: string; label: string };

// Every screen the app serves, in the order the header lists them.
const SCREENS: readonly NavLink[] = [
  { href: "/", label: "Sessions" },
  { href: COMPUTERS_PATH, label: "Computers" },
  { href: SERVICE_PATH, label: "Service" },
];

function navLinks(pathname: string): NavLink[] {
  return SCREENS.filter((screen) => screen.href !== pathname);
}

// The open stream per row, and every open stream: a row that leaves a live state lets go of its
// own, and the window closing lets go of them all.
const rowSources = new WeakMap<HTMLLIElement, EventSource>();
const openSources = new Set<EventSource>();

// The open pane sockets, for the same reason: a session's pane is one connection, and a page that navigated away
// should not leave the machine counting a reader nobody is looking at (ADR-0141's sweep asks that count).
const openSockets = new Set<WebSocket>();

function make<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className: string,
  text = "",
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  if (className !== "") {
    element.className = className;
  }
  element.textContent = text;
  return element;
}

function textInput(name: string, value: string): HTMLInputElement {
  const input = document.createElement("input");
  input.type = "text";
  input.name = name;
  input.value = value;
  input.autocomplete = "off";
  return input;
}

// One labelled control. `HTMLElement` rather than `HTMLInputElement`: the create form's machine is a
// `<select>`, and a field helper that only took an input would have had the picker drawn outside its own label.
function field(label: string, input: HTMLElement): HTMLLabelElement {
  const element = make("label", "field");
  element.append(make("span", "field-name", label), input);
  return element;
}

// "3 min ago", coarse on purpose, is `copy.ts`'s `relativeTime`: the Computers screen's last-check line
// asked for it too, and a sentence written twice is the pair that drifts.

// One row: the project and the state with its reason, then the id, the model and the last
// activity, then the provisioning step (while starting) or what the stop means (stopped).
// Every node is built with `createElement` and filled with `textContent`: the payload carries
// operator- and agent-controlled text and none of it is parsed as markup.
//
// The row is two columns: everything above, and the trash button at the far right (ADR-0133). The button is the
// link's **sibling** and never its child — a button inside an `<a>` is invalid nesting and the tap would navigate
// — which is what keeps a mis-tap on the row a read rather than a delete.
//
// `host` is the machine that owns the row: it is the row's link's first segment, the machine every request
// for this row is made against, and the stream's own path. A row is the *peer's* row, forwarded byte for byte
// (ADR-0074), so the machine it lives on is the page's fact and not a column of the answer.
function sessionRow(session: Session, ttlDays: number, host: string): HTMLLIElement {
  const row = make("li", "session");
  row.dataset.session = session.id;
  row.dataset.host = host;

  const main = make("div", "session-main");

  const head = document.createElement("a");
  head.className = "session-head session-link";
  head.href = sessionHref(host, session.id);
  head.append(
    make("span", "project", session.project),
    make("span", "state", stateText(session.status, session.status_reason)),
  );

  const meta = make("div", "session-meta");
  meta.append(
    make("span", "id", session.id),
    make("span", "model", session.model),
    make("span", "activity", `active ${relativeTime(session.last_active_at, secondsNow())}`),
  );

  const step = make("span", "step");
  // What a stopped row says: the sentence its reason earns (an eviction lost nothing, and the badge alone would
  // read like a loss —) and the days it has left before the daily job reaches it. One span,
  // because both are "what this row's state means", and one function, because the frame path writes it too.
  const detail = stoppedDetail(
    session.status,
    session.status_reason,
    expiryText(session.stopped_at, ttlDays, secondsNow()),
  );
  const retention = make("span", "retention", detail);
  retention.title = detail;
  retention.hidden = session.status !== "stopped";
  main.append(head, meta, step, retention);

  // The one excluded state is `deleting`, whose transition table has no way out (ADR-0023): every other row is
  // deletable — `stopped` is what the daily expiry deletes, `running` is a turn the flow ends itself, and a
  // peer's row is a request the hub forwards (ADR-0074).
  const remove = make("button", "session-delete");
  remove.type = "button";
  remove.title = DELETE_TITLE;
  remove.setAttribute("aria-label", deleteSessionLabel(session.id));
  remove.append(trashGlyph());
  remove.hidden = session.status === "deleting";
  remove.addEventListener("click", () => {
    openDeleteDialog(row);
  });

  // Resume, the row's third control and the one a session screen no longer has: a resume is a request about a session
  // whose container is gone, not a keystroke, so it belongs where every other thing done to a session is done — the row
  // (ADR-0133's rule, one action over; ADR-0143 D3). Like the trash it is the link's sibling, because a button inside an
  // `<a>` is invalid nesting and the tap would navigate.
  const resume = make("button", "session-resume", RESUME_LABEL);
  resume.type = "button";
  resume.title = RESUME_TITLE;
  resume.setAttribute("aria-label", resumeSessionLabel(session.id));
  // The transition table's two `resume` rows and no others: a row that is alive has a container already, and a
  // `deleting` one has no way out at all.
  resume.hidden = !resumeOffered(session.status);
  resume.addEventListener("click", () => {
    void sendResume(row);
  });

  row.append(main, resume, remove);
  syncStream(row, session.status);
  return row;
}

// The machine's stopped-session window in days, as the list carried it.
//
// Read from the DOM rather than kept in a module variable, because `main.ts` keeps no state beyond the DOM (the
// same rule that makes a row's id a `data-` attribute): the list element carries the number, and every reader —
// a row built at load time, a row a create prepends, a row a frame patches — asks the same element. `0` when the
// list is not there or the answer carried nothing, and `expiryText` says nothing for a non-positive window.
function stoppedTtlDays(list: HTMLElement | null): number {
  const raw = list?.dataset.stoppedTtlDays;
  if (raw === undefined) {
    return 0;
  }
  const days = Number(raw);
  return Number.isFinite(days) ? days : 0;
}

function secondsNow(): number {
  return Math.floor(Date.now() / 1000);
}

// One source exactly while the row is live, and none otherwise: the row that comes back to a live
// state opens one again. The server replays a session's whole log first — a `session.status` per transition — so a
// frame that arrives later is the later state, and the last one a row sees is the truth.
function syncStream(row: HTMLLIElement, state: SessionState): void {
  const open = rowSources.get(row);
  if (LIVE_STATES.has(state)) {
    if (open === undefined) {
      openSource(row);
    }
    return;
  }
  if (open !== undefined) {
    open.close();
    rowSources.delete(row);
    openSources.delete(open);
  }
}

function openSource(row: HTMLLIElement): void {
  const id = row.dataset.session;
  const host = row.dataset.host;
  if (id === undefined || host === undefined) {
    return;
  }
  // The create's answer carries `events` and a list element does not; both spell this path, so one
  // rule opens a stream for a row however it arrived. The row's own machine is where the stream is:
  // a remote row's frames come through the hub's forwarding route, which relays the peer's stream event for
  // event (ADR-0074).
  const source = new EventSource(streamPath(host, id));
  rowSources.set(row, source);
  openSources.add(source);
  source.addEventListener("session.status", (event) => {
    const frame = parseStatusFrame((event as MessageEvent<string>).data);
    if (frame === null) {
      return;
    }
    applyStatus(row, frame);
    syncStream(row, frame.to);
  });
}

function parseStatusFrame(data: string): StatusFrame | null {
  try {
    return JSON.parse(data) as StatusFrame;
  } catch {
    return null;
  }
}

// Patch one row from one frame, in arrival order. A step report (`from === to`) names the step now
// running and changes nothing else; a transition is the new state, its reason, and the end of the
// step line.
function applyStatus(row: HTMLLIElement, frame: StatusFrame): void {
  if (frame.from === frame.to) {
    const step = row.querySelector<HTMLElement>(".step");
    if (step !== null && frame.step !== null) {
      step.textContent = `${frame.step}…`;
    }
    return;
  }
  patchRowState(row, frame.to, frame.reason);
}

// What one row's state means, written into the nodes that carry it: the badge, the step line, the retention
// detail, and the two buttons a transition can take away (the trash, and the Resume the state stops offering). One
// function because a frame, a delete's 202 and a resume's 202 are answers about one row, and a second writer of the
// same nodes is the pair that drifts (`stoppedDetail` serves the row's build and its patch the same way).
function patchRowState(row: HTMLLIElement, status: SessionState, reason: string | null): void {
  const state = row.querySelector<HTMLElement>(".state");
  if (state !== null) {
    state.textContent = stateText(status, reason);
  }
  const step = row.querySelector<HTMLElement>(".step");
  if (step !== null) {
    step.textContent = "";
  }
  const retention = row.querySelector<HTMLElement>(".retention");
  if (retention !== null) {
    // A state change is the only path by which a row *becomes* stopped while the operator is looking at
    // it — an eviction lands exactly this way — so the detail line is written here too, not only
    // where the row was built. One function, so the two paths cannot say different things.
    //
    // A frame carries no `stopped_at`: the transition that produced it just wrote the clock, so this
    // instant *is* the row's stop as far as the page can tell, and the countdown starts from a number no
    // fresher answer could improve on.
    //
    // Two numbers that happen to be equal, named apart: the transition just wrote `stopped_at`, so the stop
    // instant is the frame's arrival, while `now` is what the countdown is measured against.
    const stoppedAt = secondsNow();
    const now = stoppedAt;
    const expires =
      status === "stopped"
        ? expiryText(stoppedAt, stoppedTtlDays(row.closest(".session-list")), now)
        : null;
    const detail = stoppedDetail(status, reason, expires);
    retention.hidden = status !== "stopped";
    retention.textContent = detail;
    retention.title = detail;
  }
  // `deleting` has no way out of the transition table, so its row offers nothing to delete (ADR-0023): the same
  // write that says the row is being removed is what takes the button away, whether the delete was asked for
  // here or arrived on another page's frame.
  const remove = row.querySelector<HTMLElement>(".session-delete");
  if (remove !== null) {
    remove.hidden = status === "deleting";
  }
  // Resume is the same kind of fact about the same row: it exists in the two states the transition table resumes from,
  // and a row that moves into or out of one of them is drawn by this write rather than by a reload (ADR-0143 D3).
  const resume = row.querySelector<HTMLElement>(".session-resume");
  if (resume !== null) {
    resume.hidden = !resumeOffered(status);
  }
}

// One machine's sessions, in the payload the sessions list answers with: a group is one machine's answer, the
// refusal that stood in for it, or `null` while its answer is still in flight. The `host` is the machine's
// registry name, whose own answer carries the stopped window the rows count down against — the **peer's**
// `stopped_ttl_days` and not this machine's, which is what makes a countdown a fact about the machine that owns the
// row.
type SessionGroup = {
  host: string;
  answer: Answer<SessionList> | null;
};

// The list, and the one way a machine's section is filled once its answer arrives.
//
// The groups are drawn **before** the reads land, each with a word saying it is reading, and each section is filled
// by its own answer: the reads run in parallel and a machine that is away answers at the hop's bound (ADR-0074's
// 5 s, plus the connect), so waiting for all of them would be a blank home screen for the slowest machine — where the
// Computers screen's cards are right to degrade one at a time (ADR-0076 D1). One writer per section: `fillGroup` is
// called once for each host, from whichever answer arrives.
type SessionsList = { element: HTMLElement; fill: (host: string, answer: Answer<SessionList>) => void };

function sessionList(groups: SessionGroup[], note: string | null): SessionsList {
  const section = make("section", "sessions");
  section.append(make("h2", "", "Sessions"));
  const bodies = new Map<string, HTMLElement>();
  for (const group of groups) {
    const machine = make("section", "machine-group");
    machine.dataset.host = group.host;
    const body = make("div", "machine-body");
    machine.append(make("h3", "machine-name", hostLabel(group.host)), body);
    bodies.set(group.host, body);
    section.append(machine);
    if (group.answer === null) {
      body.append(make("p", "waiting", GROUP_WAITING));
    } else {
      fillGroup(body, group.host, group.answer);
    }
  }
  if (note !== null) {
    // A machine that forwards nothing cannot read another machine's rows, and the seed is copied to every machine —
    // so the screen says why those machines are missing rather than drawing a section per row that would answer
    // `404 not_found` (ADR-0076 D3).
    section.append(make("p", "notice", note));
  }
  return {
    element: section,
    fill: (host, answer) => {
      const body = bodies.get(host);
      if (body !== undefined) {
        fillGroup(body, host, answer);
      }
    },
  };
}

// One machine's body: its rows, or the sentence that stood in for them.
function fillGroup(body: HTMLElement, host: string, answer: Answer<SessionList>): void {
  if (!answer.ok) {
    // The refusal's own sentence, in the place the rows would have been: an empty list would read as a machine with
    // no sessions, which is a claim nothing measured (ADR-0076 D3). The sentence alone and not through `hostFailure`:
    // it already names the machine and what went wrong, and the code in front of it would be a word to look up about
    // a machine that is simply away.
    body.replaceChildren(make("p", "notice", answer.message));
    return;
  }
  const rows = answer.value.sessions;
  const ttlDays = answer.value.stopped_ttl_days;
  const list = make("ul", "session-list");
  // The one place the window enters the page: a row's own columns do not carry the machine's setting, and
  // the frame path has no request to ask, so the element is the junction. Since there is one such element per
  // machine, and the row's `.closest()` finds its own — which is why the selector is a class and not the single
  // `#session-list` id it was.
  list.dataset.stoppedTtlDays = String(ttlDays);
  list.dataset.host = host;
  if (rows.length === 0) {
    list.append(make("li", "empty", "No sessions yet."));
  }
  for (const session of rows) {
    list.append(sessionRow(session, ttlDays, host));
  }
  body.replaceChildren(list);
}

function addSession(session: Session, host: string): void {
  // A session a create just made belongs to **the machine the form named**: the form posts to
  // `/api/hosts/<host>/sessions`, and the answer is that machine's own row, so the row is drawn in that machine's
  // group rather than in this machine's. A group that is not on screen is a row with nowhere to land, and the
  // operator's own reload is the honest answer.
  const list = document.querySelector<HTMLUListElement>(`.session-list[data-host="${host}"]`);
  if (list === null) {
    return;
  }
  // One row per id: a retry can be answered with a session the list already holds, and two rows
  // for one session would mean two streams applying every frame twice.
  const existing = list.querySelector<HTMLElement>(`[data-session="${session.id}"]`);
  if (existing !== null) {
    return;
  }
  list.querySelector<HTMLElement>(".empty")?.remove();
  // Prepended because the repository lists newest activity first and a create is the newest. The window comes
  // off the list's own dataset: a create's answer carries the row and not the machine's setting.
  list.prepend(sessionRow(session, stoppedTtlDays(list), host));
}

// The new-session form. `own` is this machine's own answer to the session list: the checkbox starts where the config
// says, and the model field and the key sentence start from the **selected** machine's key facts (`targetKeyFacts`,
// `targetNoKeyNotice`) — a bare model id is a question pi's resolver may answer with `ambiguous`, and a prefill
// derived from this machine for a session that runs on a peer is a model the peer may have no key for at all. The
// operator may still change both for this session.
//
// Since the form also says **which machine** the session runs on, and it says so in the request rather than
// in the body: the post goes to `POST /api/hosts/<host>/sessions`, so a hub forwards it to the machine the operator
// picked and a machine that runs no sessions still answers `403 sessions_disabled` for its own path. `targets` is
// `createTargets`' answer — this machine first when it can create, then every reachable peer — and `groups` carries
// the answer each peer's rows came in, which is also where the form's facts about a peer come from.
function createSection(
  own: SessionList,
  targets: string[],
  ownName: string,
  groups: SessionGroup[],
): { element: HTMLElement; fill: (host: string, answer: Answer<SessionList>) => void } {
  // One machine's key facts as the page knows them. A peer's arrive with its group's answer, so this map is the one
  // place the form looks; `null` is a machine that has not answered (or refused), which `targetKeyFacts` turns into
  // the fallback that names no fact of it.
  const answers = new Map<string, KeyFacts | null>();
  for (const group of groups) {
    answers.set(group.host, peerKeyFacts(group.answer));
  }
  const factsFor = (host: string): KeyFacts => targetKeyFacts(host, own, answers.get(host) ?? null);

  const section = make("section", "create");
  const form = document.createElement("form");
  const project = textInput("project", "holosmith");
  // The initial selection is `targets[0]`, which `createTargets` makes `LOCAL_HOST` exactly when this machine can
  // create — so the first draw is this machine's facts on a `server` and the first peer's on a `hub`. No form is drawn
  // for an empty list (`render`'s `targets.length > 0`).
  const model = textInput("model", modelPrefill(factsFor(targets[0])));
  const thinking = textInput("thinking", "high");
  const network = document.createElement("input");
  network.type = "checkbox";
  network.name = "network";
  network.checked = own.network_default;
  const internet = make("label", "checkbox");
  internet.append(network, make("span", "", "Internet access"));
  const button = make("button", "", "Start session");
  button.type = "submit";
  const error = make("p", "error");
  error.hidden = true;

  // The machine, as a control of its own. A `<select>` even when there is one machine: the form must say where the
  // session runs either way, and a form whose label vanishes when a second machine is registered is a form whose
  // answer changed without the operator doing anything.
  const machine = document.createElement("select");
  machine.name = "machine";
  for (const host of targets) {
    const option = document.createElement("option");
    option.value = host;
    option.textContent = host === LOCAL_HOST ? ownLabel(ownName) : hostLabel(host);
    machine.append(option);
  }
  // The notice the form draws under itself, one element so the picker can withdraw it again: a `hidden` paragraph and
  // not an appended one, because a `change` that had to remove and re-add a node would have to remember its place.
  const noKey = make("p", "notice");

  // The model the page last put in the field. The field is written again only while it still holds this value: a model
  // the operator typed is theirs, and a picker that changed it under them would be a form editing an answer.
  let prefilled = model.value;
  const redraw = (): void => {
    button.textContent = startLabel(machine.value);
    const facts = factsFor(machine.value);
    const next = modelPrefill(facts);
    if (model.value === prefilled) {
      model.value = next;
    }
    prefilled = next;
    const notice = targetNoKeyNotice(machine.value, facts);
    noKey.textContent = notice ?? "";
    noKey.hidden = notice === null;
  };
  // Before the click, not only after it: the button names the machine the picker holds, so the one thing about this
  // form that can point at the wrong computer is on the button (item 11's "the UI shows which machine it will run
  // on"). The label, the model and the sentence are all that machine's, which is why one function moves all three. A
  // create's answer then puts the row in that machine's own group with its own `hostLabel` badge.
  machine.addEventListener("change", redraw);
  redraw();

  // The key of the submission in flight or last refused. A retry has to repeat the same request,
  // so a refusal keeps the key; a 202 means the next press is a new intent, so it is dropped
  // (ADR-0017).
  let pendingKey: string | null = null;

  const fail = (code: string, message: string): void => {
    // A project's refusal is a sentence about the repository and the operator reads it as one: the code
    // in front of it would be a word to act on and this is not one (`createFailure`).
    error.textContent = createFailure(code, message);
    error.hidden = false;
  };

  const submit = async (key: string): Promise<void> => {
    button.disabled = true;
    error.hidden = true;
    try {
      const target = machine.value;
      const response = await fetch(apiPath(target, "sessions"), {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-holosmith-client": "1",
          "idempotency-key": key,
        },
        body: JSON.stringify({
          project: project.value,
          model: model.value,
          thinking: thinking.value,
          network: network.checked,
        }),
      });
      if (!response.ok) {
        const envelope = (await response.json()) as ErrorEnvelope;
        fail(envelope.code, envelope.message);
        return;
      }
      const created = (await response.json()) as Session;
      // The row is on screen before its stream has said anything: the 202's row is `starting`, and it lands in the
      // group of the machine the request named — the peer's own row, the peer's own group.
      addSession(created, target);
      // Only now is the submission finished: a body that did not parse is a retry of this key, not
      // a new intent, so the key survives it.
      pendingKey = null;
    } catch (failure) {
      fail("unreachable", String(failure));
    } finally {
      button.disabled = false;
    }
  };

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (button.disabled) {
      return;
    }
    if (pendingKey === null) {
      try {
        pendingKey = newKey();
      } catch (failure) {
        // A browser with no CSPRNG cannot make a request the server will accept, and a dead button
        // explains nothing: say which failure it is.
        fail("unreachable", `this page cannot create a key: ${String(failure)}`);
        return;
      }
    }
    void submit(pendingKey);
  });

  form.append(
    field("machine", machine),
    field("project", project),
    field("model", model),
    field("thinking", thinking),
    internet,
    button,
  );
  section.append(make("h2", "", "New session"), form);
  // The machine's answer about keys, beside the form and never in `error`: a refusal replaces that paragraph on the
  // next submit, and this sentence is true whether or not anyone has pressed the button.
  section.append(noKey, error);
  return {
    element: section,
    fill: (host, answer) => {
      // A peer's answer is the only way the form learns a peer's keys, and it is worth redrawing only when the picker
      // is on that machine: every other host's facts are drawn the moment it is selected.
      answers.set(host, peerKeyFacts(answer));
      if (host === machine.value) {
        redraw();
      }
    },
  };
}

// The key facts one machine's list answer carries, or `null` for an answer that has not arrived or was a refusal.
// The three fields are picked out rather than the whole answer passed on: the facts are what the form draws, and an
// `Answer` in the map would be a second spelling of "has this machine answered" that `targetKeyFacts` re-decides.
function peerKeyFacts(answer: Answer<SessionList> | null): KeyFacts | null {
  if (answer === null || !answer.ok) {
    return null;
  }
  return { providers: answer.value.providers, default_provider: answer.value.default_provider };
}

// What a machine with nothing to offer draws instead of a form: a hub whose registry has no reachable peer, or a
// machine whose only candidate is itself and a `hub` role. A control whose one choice can only be refused is the
// affordance `createOffered`'s rule exists to withhold, one step out.
function noCreateSection(): HTMLElement {
  const section = make("section", "create");
  section.append(make("h2", "", "New session"), make("p", "empty", NO_CREATE_TARGET));
  return section;
}

// The header every screen shares: the machine's own facts, and the links between the screens. Which links exist is
// `copy.ts`'s `navLinks` rule — one per screen other than this one — so another screen is a row in `SCREENS` and
// not a branch here, and `case_pwa` sees the class in the served bundle. The links carry a **class** and no id
// four screens mean three links on every page, and an id two elements share is not an id.
function header(health: Health, navs: NavLink[]): HTMLElement {
  const element = make("header", "machine");
  const nav_ = make("nav", "machine-nav");
  nav_.id = "nav";
  for (const nav of navs) {
    const link = make("a", "nav-link", nav.label);
    link.href = nav.href;
    nav_.append(link);
  }
  element.append(
    make("h1", "", health.name),
    make("p", "meta", `${health.version} · ${health.role} · up ${health.uptime_s}s`),
    nav_,
  );
  return element;
}

// ---- the Computers screen (ADR-0076) -------------------------------------------------

// One registry row as `GET /api/hosts` answers it: the struct's field order, with `preview`, `version` and
// `last_error` nullable because a machine that never answered has none of them.
type HostRow = {
  name: string;
  url: string;
  preview: string | null;
  reach: string;
  version: string | null;
  last_error: string | null;
  last_checked_at: number;
};

type HostList = { hosts: HostRow[] };

// The two facts a card cannot read out of the registry: what the machine is running **now** and what it holds
// **now**. Both are one forwarded read each (ADR-0074), and both are fetched together so N machines cost two
// hops each rather than four.
//
// This machine's own health is the answer the page already made, so its card costs one read and not two: asking
// itself `/api/health` over loopback to learn a value it holds would be the round trip that adds nothing.
async function readMachine(
  host: string,
  own: Health,
): Promise<[Answer<Health>, Answer<SessionList>]> {
  const health =
    host === LOCAL_HOST
      ? Promise.resolve<Answer<Health>>({ ok: true, value: own })
      : getJson<Health>(apiPath(host, "health"));
  return Promise.all([health, getJson<SessionList>(apiPath(host, "sessions"))]);
}

// One machine's card: what the registry knows (its name, its origin, its last check, and what that check found)
// and what it answers now (its role, its version, its uptime, and how many sessions it holds).
//
// `row` is `null` for this page's own machine when the registry does not name it — a machine's own row is a row
// like any other, but the page is served by it and does not need one to describe it (ADR-0076 D3).
function machineCard(
  own: Health,
  host: string,
  url: string,
  row: HostRow | null,
  refresh: () => void,
): HTMLLIElement {
  const card = make("li", "computer");
  card.dataset.host = host;

  const head = make("div", "computer-head");
  head.append(
    make("span", "computer-name", hostLabel(host)),
    make("span", "computer-url", url),
  );

  const facts = make("div", "computer-facts");
  const role = make("span", "computer-role");
  const version = make("span", "computer-version");
  const uptime = make("span", "computer-uptime");
  const reach = make("span", "computer-reach", row === null ? "" : reachText(row.reach));
  const checked = make("span", "computer-checked");
  const counts = make("span", "computer-counts", COUNTS_UNKNOWN);
  facts.append(role, version, uptime, reach, checked, counts);
  if (row === null) {
    // A machine the registry does not name has no probe behind it — but it *was* just asked: this page's own health
    // answer is that check (ADR-0076 D1), so `reachable` and "checked just now" are the same words the rows use
    // rather than a second way of saying "the page is being served by it".
    reach.textContent = reachText("reachable");
    checked.textContent = lastCheckText(secondsNow(), secondsNow());
  } else {
    checked.textContent = lastCheckText(row.last_checked_at, secondsNow());
    // The probe's own sentence, on hover: the row's `reach` is as old as the boot (ADR-0073), and the fresh answer
    // is the read below. A title is where a stale fact belongs — beside the word, not instead of the current one.
    if (row.last_error !== null) {
      reach.title = row.last_error;
    }
  }

  // The one sentence area: the skew about a version that differs, or the reason a read was refused. One area
  // because they are one question — "is there something about this machine I have to act on" — and two lines of
  // refusal for one unreachable machine is noise (the health hop and the sessions hop fail together).
  const sentence = make("p", "computer-sentence");
  sentence.hidden = true;
  const say = (text: string | null): void => {
    sentence.textContent = text ?? "";
    sentence.hidden = text === null;
  };

  const section = document.createDocumentFragment();
  section.append(head, facts, sentence);

  // Removal is a request to **this** machine's registry, never a forwarded one: a registry is each machine's own
  // and the hub's route refuses to relay `hosts/…` (ADR-0074). It exists only when there is a row to delete.
  if (row !== null) {
    const start = make("button", "secondary", HOST_REMOVE_LABEL);
    start.type = "button";
    const confirm = make("div", "confirm");
    confirm.hidden = true;
    const question = make("p", "question", hostRemoveQuestion(host));
    const yes = make("button", "danger", HOST_REMOVE_LABEL);
    yes.type = "button";
    const cancel = make("button", "secondary", "Cancel");
    cancel.type = "button";
    // The retry a `409 host_busy` earns: the row names live sessions, and `?force=true` is the operator saying
    // they meant it (a session delete's `unsaved_work` arm, one registry out).
    const forced = make("button", "danger", HOST_FORCE_LABEL);
    forced.type = "button";
    forced.hidden = true;
    confirm.append(question, yes, cancel);
    const notice = make("p", "notice");
    notice.hidden = true;

    const send = async (force: boolean): Promise<void> => {
      yes.disabled = true;
      forced.disabled = true;
      try {
        const path = apiPath(LOCAL_HOST, `hosts/${encodeURIComponent(host)}`);
        const response = await fetch(`${path}${force ? "?force=true" : ""}`, {
          method: "DELETE",
          headers: { "content-type": "application/json", "x-holosmith-client": "1" },
        });
        if (response.ok) {
          refresh();
          return;
        }
        const envelope = (await response.json()) as ErrorEnvelope;
        // The API's own sentence, verbatim: it is the one the CLI will show too (ADR-0076 D6).
        notice.textContent = hostFailure(envelope.code, envelope.message);
        notice.hidden = false;
        if (hostForceOffered(envelope.code)) {
          confirm.hidden = true;
          forced.hidden = false;
        }
      } catch (failure) {
        notice.textContent = `unreachable: ${String(failure)}`;
        notice.hidden = false;
      } finally {
        yes.disabled = false;
        forced.disabled = false;
      }
    };

    start.addEventListener("click", () => {
      confirm.hidden = false;
      start.hidden = true;
      notice.hidden = true;
    });
    cancel.addEventListener("click", () => {
      confirm.hidden = true;
      start.hidden = false;
    });
    yes.addEventListener("click", () => {
      void send(false);
    });
    forced.addEventListener("click", () => {
      void send(true);
    });
    section.append(start, confirm, forced, notice);
  }

  // This machine's own service, one sentence and the link to the screen that draws it (ADR-0110 D2's placement: a
  // job's lines while it runs do not fit in a card, so the card says what the screen is for and the screen is where
  // the button is). Only this machine's card: a peer's card is a peer's, and a promotion is asked of the machine it
  // would restart.
  if (host === LOCAL_HOST) {
    const service = make("p", "computer-service");
    const link = make("a", "computer-service-link", SERVICE_LINK_LABEL);
    link.href = SERVICE_PATH;
    service.append(make("span", "", SERVICE_CARD_SENTENCE), link);
    section.append(service);
  }

  card.append(section);

  // This machine's own facts are the ones the page already fetched, so its card is complete before it is drawn —
  // except for its session count, which is one local read.
  if (row === null || host === LOCAL_HOST) {
    role.textContent = own.role;
    version.textContent = own.version;
    uptime.textContent = uptimeText(own.uptime_s);
  }

  void (async () => {
    if (host !== LOCAL_HOST && !forwards(own.role)) {
      // The same fact the sessions list carries: a machine that forwards nothing has no route to a peer's health or
      // sessions, so the card says why instead of drawing two `404 not_found` sentences about an endpoint that does
      // not exist here (ADR-0076 D3). What the *registry* knows — the origin, the reach, the last check — is drawn
      // above, because that is this machine's own row and needs no hop.
      say(forwardingNote(own.role));
      return;
    }
    const [health, sessions] = await readMachine(host, own);
    if (health.ok) {
      role.textContent = health.value.role;
      version.textContent = health.value.version;
      uptime.textContent = uptimeText(health.value.uptime_s);
      // The skew is about the API a call can use, and it is about the machine we just asked — never the registry's
      // boot-time `version`, which a redeploy makes stale (ADR-0076 D5).
      say(skewNote(health.value.version, own.version));
    } else {
      // The machine did not answer: the registry's boot-time version is the only one there is (a redeploy makes it
      // stale, which is why it is the fallback and not the first answer), and the sentence is about this read
      // rather than about a skew nothing measured.
      if (row !== null && row.version !== null) {
        version.textContent = row.version;
      }
      // The hop's `message` alone, not through `hostFailure`: that function keeps a code in front of a sentence the
      // operator has to act on (`bad_body`, `unsupported`), and this sentence already says which machine was asked
      // and what went wrong. A code here would be a word to look up about a machine that is simply away.
      say(health.message);
    }
    if (sessions.ok) {
      counts.textContent = sessionCountsText(sessionCounts(sessions.value.sessions));
    } else if (health.ok) {
      // One sentence per failed machine, and the count says that nothing measured it rather than `0`.
      say(sessions.message);
    }
  })();

  return card;
}

// The screen: this machine first, then every registry row that is not this machine, then the form that registers
// one. `refresh` redraws the whole screen, which is what an add or a remove means — the page holds no state, so a
// fresh answer is the whole of updating it (ADR-0017).
function computersSection(health: Health, rows: HostRow[]): HTMLElement {
  const section = make("section", "computers");
  section.id = "computers";
  section.append(
    make("h2", "", "Computers"),
    make("p", "computers-intro", COMPUTERS_INTRO),
  );

  const list = make("ul", "computer-list");
  list.id = "computer-list";
  const refresh = (): void => {
    void show();
  };
  const local = rows.find((row) => isLocalRow(row.url, location.origin)) ?? null;
  list.append(machineCard(health, LOCAL_HOST, location.origin, local, refresh));
  for (const row of rows) {
    if (isLocalRow(row.url, location.origin)) {
      continue;
    }
    list.append(machineCard(health, row.name, row.url, row, refresh));
  }
  section.append(list);

  // The registration form: the two fields `POST /api/hosts` takes, and its own refusal area. The API owns every rule
  // — the name's alphabet, the URL's host and port, and whether the machine answers as a Holosmith — so this form
  // validates nothing and prints the sentence it is given (ADR-0076 D6).
  const form = document.createElement("form");
  form.id = "computers-add";
  const name = textInput("name", "");
  name.id = "computers-name";
  name.placeholder = "workshop";
  const url = textInput("url", "");
  url.id = "computers-url";
  url.placeholder = "https://workshop.tail1a2b.ts.net";
  const submit = make("button", "", HOST_ADD_LABEL);
  submit.type = "submit";
  submit.id = "computers-submit";
  const error = make("p", "error");
  error.id = "computers-error";
  error.hidden = true;
  form.append(field("name", name), field("url", url), submit);
  form.addEventListener("submit", (event) => {
    // A form with no action is a GET of this path with the fields in the query string: a reload that throws away
    // the screen. The submit is swallowed whether or not there is anything to send.
    event.preventDefault();
    if (submit.disabled) {
      return;
    }
    submit.disabled = true;
    error.hidden = true;
    void (async () => {
      try {
        const response = await fetch(apiPath(LOCAL_HOST, "hosts"), {
          method: "POST",
          headers: { "content-type": "application/json", "x-holosmith-client": "1" },
          body: JSON.stringify({ name: name.value, url: url.value }),
        });
        if (!response.ok) {
          const envelope = (await response.json()) as ErrorEnvelope;
          error.textContent = hostFailure(envelope.code, envelope.message);
          error.hidden = false;
          return;
        }
        // Registered: the row (and the probe's verdict on it) is an answer the server already has, so the whole
        // screen is redrawn rather than the new card being drawn from a guess.
        refresh();
      } catch (failure) {
        error.textContent = `unreachable: ${String(failure)}`;
        error.hidden = false;
      } finally {
        submit.disabled = false;
      }
    })();
  });
  section.append(make("h2", "", "Add a machine"), form, error);
  return section;
}

// ---- the Service screen (ADR-0110) -----------------------------------------------------------

// This machine's own service: the version it is running, the commit a promotion would make live, the one button, and
// the job's lines while it runs.
//
// Every sentence is `service.ts`'s and every branch that matters is a rule there, which is what lets `npm test` see
// them without a browser. This function turns those answers into nodes; the only state it keeps is the page's own —
// the machine's facts, the `202`'s `since` while it waits for a report of its own, and the poll's one timer. The
// candidate is read once, at the load: it is five `git` children on the machine, and a promotion makes the commit a
// press sent live rather than moving `master`. The machine's facts are the ones that move, so they are read again
// when a job **stops** being under way and never on a poll that finds it running (`poll` says why).
function serviceSection(
  health: Health,
  candidate: Answer<Candidate>,
  report: Answer<Report>,
): HTMLElement {
  const section = make("section", "service");
  section.id = "service";
  const facts = candidateFacts(candidate);
  // What this machine answered about itself, and the two lines its version and its drain decide. Both are kept as
  // nodes and redrawn from `machine` on every `draw()`: the load's answer is a fact about the process that served the
  // page, and a promotion replaces that process — so a sentence appended once here would print the version the press
  // was made against for the rest of the page's life, and would never say a machine was left draining.
  let machine = health;
  const live = make("p", "service-live");
  const drain = make("p", "service-drain");
  section.append(make("h2", "", "Service"), live, drain, make("p", "service-candidate", candidateText(facts)));

  // The press: the sentence that says what it will do and how long it takes, the button, and the sentence that says
  // why it is off while it is.
  const press = make("button", "", PROMOTE_LABEL);
  press.type = "button";
  press.id = "service-promote";
  const wait = make("p", "service-wait", PROMOTE_WAIT);
  wait.id = "service-wait";
  const why = make("p", "service-why");
  why.id = "service-why";
  const notice = make("p", "error");
  notice.id = "service-notice";
  notice.hidden = true;
  section.append(press, wait, why, notice);

  // The job: its heading, its own last lines, and its ending. The lines are one text node in a `<pre>` — a build's
  // output is text and never markup — and the detail keeps the refusal's own newlines, because it carries the gate's
  // last lines inside its one sentence.
  const job = make("div", "service-job");
  job.id = "service-job";
  const heading = make("p", "service-job-head");
  const lines = make("pre", "service-lines");
  lines.id = "service-lines";
  const ending = make("p", "service-ending");
  ending.id = "service-ending";
  const detail = make("p", "service-detail");
  detail.id = "service-detail";
  job.append(heading, lines, ending, detail);
  section.append(job);

  // The last answer to `GET /api/update` this page holds, and the `202`'s `since` while it waits for a report of its
  // own. `accepted` is the whole of `http/update.rs`'s window: a report written before it is the **previous** run's.
  let last = report;
  let accepted: number | null = null;
  let timer: number | null = null;

  const waiting = (): boolean =>
    accepted !== null && !(last.ok && isThisRun(last.value.since, accepted));
  const underWay = (): boolean => waiting() || (last.ok && jobRunning(last.value));

  const draw = (): void => {
    live.textContent = liveText(machine.version);
    const draining = drainText(machine.draining);
    drain.textContent = draining ?? "";
    drain.hidden = draining === null;

    const offered = promoteOffered({
      role: machine.role,
      draining: machine.draining,
      running: underWay(),
      candidate: facts,
    });
    press.disabled = !offered.allowed;
    why.textContent = offered.sentence ?? "";
    why.hidden = offered.sentence === null;

    const shown = last.ok ? last.value : null;
    heading.textContent = jobHead(waiting(), shown) ?? "";
    heading.hidden = heading.textContent === "";
    const text = jobLines(shown);
    lines.textContent = text.join("\n");
    lines.hidden = text.length === 0;
    ending.textContent = endingText(shown) ?? "";
    ending.hidden = ending.textContent === "";
    detail.textContent = detailText(shown) ?? "";
    detail.hidden = detail.textContent === "";
    job.hidden = heading.hidden && lines.hidden && ending.hidden && detail.hidden;

    // One timer, and the next read only while something is still coming: an ending stops the poll. A job that was
    // killed leaves `running` in the file (`http/update.rs` names that cost), so that page polls until it is closed.
    if (underWay() && timer === null) {
      timer = window.setTimeout(() => {
        timer = null;
        void poll();
      }, POLL_INTERVAL_MS);
    }
  };

  // One re-read of this machine's own facts, asked when a job has stopped being under way. That ending is the one
  // moment they can have moved: a promotion that ended `live` restarted the process, so the version is new, and a
  // pass that refused *after* the drain (a backup or a release write that failed, so no restart ever happens) or a
  // restart that failed leaves the process the page is talking to draining — a fact no other line on the screen can
  // carry, and the one that withholds the button.
  //
  // A refused read keeps the facts the page already has rather than blanking the line or throwing: the version it
  // drew is still the true one for the process that answered the load, and a machine in the middle of a restart is
  // away for a moment rather than wrong.
  const readMachine = async (): Promise<void> => {
    const answer = await getJson<Health>(apiPath(LOCAL_HOST, "health"));
    if (answer.ok) {
      machine = answer.value;
    }
  };

  // One re-read of the job, and of the machine's facts **only** once it has ended. A refused read — no promotion has
  // run on this machine, or it went away — keeps the lines the page already has and the press it is waiting for.
  const poll = async (): Promise<void> => {
    const answer = await getJson<Report>(UPDATE_PATH);
    if (answer.ok) {
      last = answer;
      if (accepted !== null && isThisRun(answer.value.since, accepted)) {
        // This run's own report: the job's state is the truth from here, and the press's clock has done its work.
        accepted = null;
      }
    }
    // The ending, once: a poll is scheduled only while a job is under way (`draw`), so a poll that finds none is the
    // first read after it stopped, and the last until the next press. Asking on every poll would be a read whose
    // answer cannot have moved — the version changes across a restart and a drain across a stop or a failure.
    if (!underWay()) {
      await readMachine();
    }
    draw();
  };

  press.addEventListener("click", () => {
    void (async () => {
      if (!candidate.ok) {
        // The button is never offered without a candidate (`promoteOffered`), so this is a press that arrived between
        // two draws rather than a request to make.
        return;
      }
      press.disabled = true;
      notice.hidden = true;
      try {
        const response = await fetch(UPDATE_PATH, {
          method: "POST",
          headers: { "content-type": "application/json", "x-holosmith-client": "1" },
          // The commit the page rendered, never one read again: a `master` that moved while this page was open is the
          // `422` that says so (`promoteBody`).
          body: promoteBody(candidate.value.commit),
        });
        if (!response.ok) {
          const envelope = (await response.json()) as ErrorEnvelope;
          notice.textContent = `${envelope.code}: ${envelope.message}`;
          notice.hidden = false;
          // `409 update_running` is the one refusal that names a job this page did not start — a second phone's
          // press, or a job this page's own earlier load started (the transient unit is the lock, and only the route
          // starts it). `last` is still the load's answer, so `underWay()` is false, `draw` schedules no timer and the
          // button stays offered for a job the screen's own rule says is under way; one report read puts the job in
          // hand. The refusal's notice stays: it is the sentence the operator pressed for.
          if (envelope.code === "update_running") {
            await poll();
          }
          return;
        }
        // The `202`: the job exists, and the page waits for a report that is its own rather than rendering the last
        // run's ending as this one.
        const started = (await response.json()) as { job: string; since: number };
        accepted = started.since;
      } catch (failure) {
        notice.textContent = `unreachable: ${String(failure)}`;
        notice.hidden = false;
      } finally {
        draw();
      }
    })();
  });

  draw();
  return section;
}

// ---- the session screen ----------------------------------------------------------

// The one kind of frame this screen draws as a block: a machine policy ended or stopped something and said why.
// `session.status` is the other kind it reads, and it patches the badge and the box rather than adding a block.
// The kinds are `crates/holosmith/src/events/mod.rs`'s spellings; the transcript's other seven retired with it
// (ADR-0147), so a page that still listened for them would be waiting for producers that no longer exist.
const SESSION_ERROR = "error";

// One `error` frame's payload, as the server composes it: the code (the same word the row's `status_reason` carries)
// and the sentence a screen shows.
type ErrorFrame = { code: string; message: string };

// Parse one `error` payload, or `null` for anything this screen cannot draw. A frame with no sentence is dropped
// rather than drawn as an empty block, and a missing `code` is `""` — the sentence is what the operator reads.
function parseErrorFrame(data: string): ErrorFrame | null {
  let fields: unknown;
  try {
    fields = JSON.parse(data);
  } catch {
    return null;
  }
  if (typeof fields !== "object" || fields === null || Array.isArray(fields)) {
    return null;
  }
  const record = fields as Record<string, unknown>;
  const message = record["message"];
  if (typeof message !== "string" || message === "") {
    return null;
  }
  const code = record["code"];
  return { code: typeof code === "string" ? code : "", message };
}

// The nodes the stream writes into, bundled so its signature says what it needs: the frame container and its
// placeholder, the one way a state change patches the screen, and the line that says the machine stopped answering.
type StreamTarget = {
  frames: HTMLElement;
  placeholder: HTMLElement;
  // The one way a `session.status` frame patches the screen: the badge, the preview link, the Changes sheet and the
  // box. The pane is not a reader: a terminal's state is its bytes.
  showState: (state: SessionState, reason: string | null) => void;
  lost: HTMLElement;
};

// The session's stream: the machine's own frames, one connection per screen. The browser owns `Last-Event-ID` and
// resends the last seq it saw (ADR-0014), so a reconnect resumes after what is already on screen and the page needs
// no cursor of its own.
//
// There is no fold and no paging: the replay is the session's whole log, which holds a `session.status` per
// transition and an `error` per policy — tens of rows, because nothing the agent printed is in it (ADR-0147).
function openSessionStream(host: string, id: string, target: StreamTarget): void {
  const { frames, placeholder, showState, lost } = target;
  const source = new EventSource(streamPath(host, id));
  openSources.add(source);

  // A connection that fails is not a frame: `EventSource` dispatches a plain `Event` named `error` and retries on
  // its own, and a machine that went away leaves the frames below as the last thing it sent. The sentence says
  // exactly that rather than letting a stale screen read as live (ADR-0017).
  source.addEventListener("error", (event) => {
    if (!(event instanceof MessageEvent)) {
      lost.textContent = STREAM_LOST;
      lost.hidden = false;
    }
  });
  source.addEventListener("open", () => {
    lost.hidden = true;
  });

  source.addEventListener(SESSION_ERROR, (event) => {
    // `error` is the one name the platform uses as well as the server: an `EventSource` dispatches a plain `Event`
    // of that type when its own connection fails, and that is not a stored frame.
    if (!(event instanceof MessageEvent)) {
      return;
    }
    const frame = parseErrorFrame(event.data as string);
    if (frame === null) {
      return;
    }
    if (placeholder.isConnected) {
      placeholder.remove();
    }
    lost.hidden = true;
    // One frame, one block, nothing continues it: the code is kept as a data attribute rather than shown, because
    // `disk_quota` is a word for a client and the sentence is for the operator.
    const block = make("article", "session-error");
    block.dataset.code = frame.code;
    block.append(
      make("div", "session-error-label", "Stopped by the machine"),
      make("div", "session-error-text", frame.message),
    );
    frames.append(block);
  });

  source.addEventListener("session.status", (event) => {
    if (!(event instanceof MessageEvent)) {
      return;
    }
    const frame = parseStatusFrame(event.data as string);
    if (frame === null) {
      return;
    }
    // A step report is `from === to`: the state did not move, so there is nothing on the screen to patch.
    if (frame.from !== frame.to) {
      showState(frame.to, frame.reason);
    }
  });
}

// ---- the session's pane (ADR-0142) ------------------------------------------------------------

// The route's four endings, and each one is a sentence because each one leaves the screen in a different state
// (ADR-0138, ADR-0140): `1013` the pane fell behind the terminal's fan-out and must connect again, `1000` the
// session's terminal has ended and its whole record was sent before the close, `1003` a text message that was not the
// pane's grid, and `1011` the write into the pty failed.
const CLOSE_ENDED = 1000;
const CLOSE_REFUSED = 1003;
const CLOSE_FAILED = 1011;
const CLOSE_AGAIN = 1013;

// How many times a pane that fell behind reconnects by itself, and how long it waits. A reconnect starts the emulator
// over, because the replay is the session's whole record rather than a delta of it: a screen this pane cannot keep up
// with would otherwise be redrawn from the first byte for ever.
const PANE_RECONNECTS = 3;
const PANE_RECONNECT_MS = 1000;

const PANE_ENDED =
  "The session's terminal has ended, and the screen above is the record of everything it drew. A resume gives the session a terminal again.";
const PANE_BEHIND =
  "This pane could not keep up with the terminal's output. Reload to read the record again.";
const PANE_REFUSED =
  "The machine closed this pane: it received a message a pane does not send, which is this page's bug rather than anything the session did.";
const PANE_FAILED =
  "The machine could not write into the session's terminal, so it closed the pane. The session itself is untouched.";
const PANE_DROPPED =
  "The connection to the machine dropped, so the screen above is what arrived. Reload to connect again.";
const PANE_UNSERVED =
  "The machine opened no pane for this session: a session that never launched has no terminal, and a resume gives it one.";

// A session on another machine has no pane here, and the sentence says why rather than leaving a socket to hang: a
// **hub** forwards a request and its body, and an upgrade is neither (ADR-0138 names the forwarding of one as
// unowned).
function paneElsewhere(host: string): string {
  return `${hostLabel(host)} owns this session, and this machine forwards requests rather than a terminal's connection. Open the session on ${hostLabel(host)} to type into it.`;
}

// One session's pane: an emulator from `terminal.ts` and the socket under it (ADR-0138, ADR-0139, ADR-0140). The bytes
// down are the terminal's and go into the emulator unchanged; the bytes up are what the operator typed; and the one
// text frame up is the grid this pane is drawing in, which is the channel's only control frame.
//
// The pane's own box is `style.css`'s `.box-screen`: the flexible row of the box, under the head a state with no process
// behind it says its sentence in, so the emulator has a definite height it can lose. This function is called once the
// screen is in the document, because a box that is not laid out has no size to divide into cells, and only for a
// session this machine owns — a session on another machine has no pane here at all.
//
// It answers a handle rather than nothing, because the chrome around the pane has to reach the emulator the socket is
// under: the way back lets the keyboard go, the key row writes into it (ADR-0143), and a state that has no terminal at
// all lets the whole record go (ADR-0145). A reconnect disposes the emulator and opens another, so the handle reads
// `pane` rather than holding it.
type TerminalView = {
  /** The pane as it is now, or `null` before the first connection and after a dispose. */
  pane(): Pane | null;
  /** Let the keyboard go, as the link off this screen does before it navigates. */
  blur(): void;
  /**
   * Let the terminal go — the socket, the emulator, and the box's record with them, because the session moved to a state
   * with no terminal at all. Nothing is explained: a close this call caused is not news, and a sentence about it would
   * be a second one beside the box's own (ADR-0145).
   */
  close(): void;
};

// What a pane tells the screen, in three channels because the screen answers each one differently.
//
// `says` is the *connection*: a close that is about the socket rather than the session (`1013` a pane that fell behind,
// `1003` a message a pane never sends, `1011` a write into the pty that failed, a dropped socket), and `null` when a
// socket opens and the last one is no longer true. It **never consults the state and speaks in every one of them**,
// because a record that stopped arriving is news the state's own sentence cannot carry — a phone reading a stopped
// session's replay is exactly where a pane falls behind.
//
// `ended` is the *terminal*: the session's pty ended and its whole record was sent before the close (`1000`). `refused`
// is the machine opening *no* pane: a handshake that never upgraded, which is a session that never launched rather than
// a connection that dropped, and which the box answers by giving its emulator back (`refusedFromPane`, `giveUpScreen`).
// Both of those **do** consult the state, because the four states with a sentence of their own — `starting`, `stopped`,
// `error`, `deleting` — have already said what they have to say about this session in the box's own head, and a second
// sentence beside it would be the weaker of the two.
type PaneNews = {
  says(sentence: string | null): void;
  ended(): void;
  refused(): void;
};

function openTerminal(
  host: string,
  id: string,
  box: HTMLElement,
  news: PaneNews,
  ctrl: Ctrl,
): TerminalView {
  // A pane's path is the route's (`sessionActionPath`) and the scheme is the page's: an `https` page cannot open a
  // `ws://` socket, so the origin's own scheme is the one that will be upgraded.
  const scheme = location.protocol === "https:" ? "wss:" : "ws:";
  const url = `${scheme}//${location.host}${sessionActionPath(host, id, "terminal")}`;
  // The terminal's keys are about characters and a keystroke arrives as bytes: `terminal.ts` encoded it a moment ago, so
  // the decode is exact and the encode is the same one. Both are only on the armed path (see `Ctrl`), because an
  // unarmed keystroke is already the bytes to send.
  const decoder = new TextDecoder();
  const encoder = new TextEncoder();

  let pane: Pane | null = null;
  let socket: WebSocket | null = null;
  let grid: Grid | null = null;
  let reconnects = 0;
  // Whether this pane ever reached an upgrade. A close without one is the machine refusing the pane, and a close after
  // one is a connection that dropped: two states, and one sentence each.
  let attached = false;
  // Whether this handle has let the terminal go. A released pane explains nothing and reconnects to nothing: the box it
  // drew in is being given to a sentence (see `close`).
  let released = false;

  function say(text: string): void {
    news.says(text);
  }

  // The grid goes up whenever this pane knows one and has somewhere to send it, which is why it is a function rather
  // than two `send` calls: the report a pane makes before its socket has opened is the one the socket's own `open`
  // repeats.
  function report(): void {
    if (grid === null || socket === null || socket.readyState !== WebSocket.OPEN) {
      return;
    }
    socket.send(JSON.stringify({ cols: grid.cols, rows: grid.rows }));
  }

  function explain(event: CloseEvent): void {
    // A pane this screen has let go of is not an ending to explain: the box's own sentence is the one the operator reads.
    if (released) {
      return;
    }
    switch (event.code) {
      case CLOSE_ENDED:
        // The one ending the state may already have said: a stopped session's replay closes this way by design, so the
        // screen decides whether `PANE_ENDED` is news or a second sentence.
        news.ended();
        return;
      case CLOSE_AGAIN:
        if (reconnects >= PANE_RECONNECTS) {
          say(PANE_BEHIND);
          return;
        }
        reconnects += 1;
        window.setTimeout(connect, PANE_RECONNECT_MS);
        return;
      case CLOSE_REFUSED:
        say(PANE_REFUSED);
        return;
      case CLOSE_FAILED:
        say(PANE_FAILED);
        return;
      default:
        if (attached) {
          say(PANE_DROPPED);
          return;
        }
        // No upgrade was ever reached: the machine opened no pane for this session, which is a session with no terminal
        // rather than a connection that dropped — so this is not the connection's channel at all. `refused` is the whole
        // of it, and the screen answers it from the state: the box stops holding an emulator nothing was ever sent to,
        // and its sentence is written only where the state has none of its own to repeat.
        news.refused();
    }
  }

  function connect(): void {
    // A released pane draws nothing: a reconnect's timer can land after the box was given to a sentence.
    if (released) {
      return;
    }
    // A reconnect starts the emulator over, because the replay is the session's whole record. The emulator's own `open`
    // appends its element to the box and nothing takes it away again, so the box is emptied here: a lag that reconnects
    // twice would otherwise leave two emulator roots in it, one of them the one this pane was told it had let go of.
    pane?.dispose();
    box.replaceChildren();
    pane = openPane(box);
    pane.onData((bytes) => {
      if (socket === null || socket.readyState !== WebSocket.OPEN) {
        return;
      }
      // With nothing armed the keystroke is exactly what the operator typed and goes up unchanged. With Ctrl armed it is
      // spent here, on the first keystroke the emulator reports — which is what makes Ctrl-C reach a phone: the row arms
      // the byte and the keyboard supplies the `c` (ADR-0143).
      socket.send(ctrl.armed ? encoder.encode(ctrl.keystroke(decoder.decode(bytes))) : bytes);
    });
    pane.onResize((size) => {
      grid = size;
      report();
    });

    const connection = new WebSocket(url);
    // The terminal's bytes are binary frames, and a `Blob` would have to be read asynchronously before it could be
    // drawn in the order it arrived: `arraybuffer` is the one setting that keeps a replay's pages in their order.
    connection.binaryType = "arraybuffer";
    socket = connection;
    openSockets.add(connection);
    connection.addEventListener("open", () => {
      attached = true;
      // The pane answered, so whatever the last connection said about a close is no longer true.
      news.says(null);
      report();
    });
    connection.addEventListener("message", (message) => {
      const data: unknown = message.data;
      // The route sends no text down: a text frame would be a protocol this pane does not speak, and a `Blob` is what
      // `binaryType` is set to avoid.
      if (typeof data === "string" || !(data instanceof ArrayBuffer) || pane === null) {
        return;
      }
      pane.write(new Uint8Array(data));
    });
    connection.addEventListener("close", (event) => {
      openSockets.delete(connection);
      socket = null;
      explain(event);
    });
  }

  // A tap anywhere in the pane is a tap on the terminal, including the margins the DOM renderer's own selection layer
  // does not cover.
  box.addEventListener("click", () => pane?.focus());
  connect();
  return {
    pane: () => pane,
    blur: () => pane?.blur(),
    close: () => {
      released = true;
      if (socket !== null) {
        openSockets.delete(socket);
        socket.close();
        socket = null;
      }
      pane?.dispose();
      pane = null;
      grid = null;
    },
  };
}

// The terminal's key row: the keystrokes a phone's keyboard cannot produce (ADR-0143). What each key sends and what a
// sticky Ctrl does are `keys.ts`'s rules; this is the buttons, their labels and the one handler.
//
// The row is drawn under the pane it types into, only where this machine owns that pane and only while the box is a
// live terminal, because a key is a write into the emulator: a session on another machine has no emulator here, a
// stopped one has a pty that has ended, and a row of dead buttons is worse than none (ADR-0145).
function keyRow(ctrl: Ctrl, pane: () => Pane | null): HTMLElement {
  const row = make("div", "key-row");
  const buttons = new Map<KeyId, HTMLButtonElement>();

  // What the Ctrl button says, read from the state itself. It is a *watcher* and not a paint the press handler calls:
  // the arming is spent by a keystroke too, and that path has no button in it, so a handler that painted from its own
  // press would leave an armed key over a spent arming (ADR-0143 D2).
  const drawArmed = (): void => {
    buttons.get("ctrl")?.setAttribute("aria-pressed", String(ctrl.armed));
  };

  // One press of one key. Ctrl is the row's only state; the keyboard's key is the only press that sends nothing; and
  // every other key spends the arming and sends its own sequence untransformed, because an escape sequence has no
  // control byte and a row left armed under a button would be a keyboard armed for the keystroke after it.
  const press = (id: KeyId): void => {
    if (id === "ctrl") {
      ctrl.toggle();
      return;
    }
    ctrl.disarm();
    const target = pane();
    if (id === "keyboard") {
      // The key that brings a dismissed on-screen keyboard back, and the round trip is the whole point: the phone's own
      // dismiss button leaves the emulator's hidden textarea focused, so focusing it again asks for nothing. Letting go and
      // taking it again inside one tap is the gesture both iOS and Android want before they show a keyboard again
      // (ADR-0143 D2).
      target?.blur();
      target?.focus();
      return;
    }
    const bytes = sequence(id, target?.applicationCursorKeys() ?? false);
    if (bytes !== null) {
      // `input(…, true)` and not a write to the socket: a key is a keystroke, so it takes the pane's own path to the
      // channel — the same `onData` an operator's finger produces — and the page never opens a second way into the
      // session (ADR-0143 D2).
      target?.input(bytes, true);
    }
  };

  for (const key of KEYS) {
    const button = make("button", "terminal-key", key.label);
    button.type = "button";
    // The visible label is the key as a keyboard spells it (`Esc`, `↑`), which is not what a screen reader should say:
    // the accessible name is the button's own, and it is why the row has two words per key.
    button.setAttribute("aria-label", key.name);
    button.dataset.key = key.id;
    if (key.id === "ctrl") {
      // The one key that is a state rather than a keystroke. `aria-pressed` is the statement of it — to a screen reader,
      // and to the sheet's own rule for an armed button — and the watch below is what keeps it true.
      button.setAttribute("aria-pressed", "false");
    }
    // A press must not cost the pane its focus. A button takes focus on the way down, and a phone blurs the emulator's
    // hidden textarea to give it — which dismisses the keyboard the operator is typing on, exactly the state the ⌨ key
    // exists to recover from somewhere else. Cancelling the pointer event's default keeps focus where it is: the
    // keyboard survives a key press, and a key pressed while no keyboard is up does not open one, because nothing here
    // asks for focus (ADR-0143 D2). The click still fires; what is cancelled is the focus move.
    button.addEventListener("pointerdown", (event) => event.preventDefault());
    button.addEventListener("click", () => press(key.id));
    buttons.set(key.id, button);
    row.append(button);
  }
  // No unsubscribe: the arming and the row are made by the same screen and live exactly as long as it does, so a
  // listener the row had to drop would be the row outliving the thing it painted.
  ctrl.watch(drawArmed);
  return row;
}

// The Changes sheet (spec item 12's UI): item 12's screen, folded away behind one button.
//
// A section that draws itself from an answer and is patched by the one state callback the screen already has —
// the shape the delete affordance had before it moved to the sessions screen's rows (ADR-0023's precedent) — with
// three differences the story adds: it re-reads when the row's state changes (a turn ending is what moves a
// branch), it has three actions rather than one, and every sentence it shows is a rule in `copy.ts`,
// because `npm test` is the only gate that can see one.
//
// Two closure variables hold what the server said — the last answer and the last row state — so the disabled
// reason and the pickers are derived from the answer the body rendered rather than read back out of the DOM. They
// are derived from the last update, with no lifetime of their own (ADR-0017), which is the rule `scroll.ts`'s latch
// and `keys.ts`'s arming follow one screen over.
type ChangesSheet = {
  element: HTMLElement;
  update: (state: SessionState) => void;
  // A `session.status` transition happened, so the branch may have moved: re-read if the sheet is open.
  refresh: () => void;
};

// The headers every mutating request carries (the guards read the content type as well).
const JSON_HEADERS = { "content-type": "application/json", "x-holosmith-client": "1" };

// A refusal read from a body that may not be JSON at all — the diff route answers `text/plain` when it answers.
function envelopeOf(text: string): ErrorEnvelope | null {
  try {
    const body = JSON.parse(text) as Partial<ErrorEnvelope>;
    return typeof body.code === "string" && typeof body.message === "string"
      ? { code: body.code, message: body.message }
      : null;
  } catch {
    return null;
  }
}

// One refusal as the notice area renders it, whichever shape the body has: an envelope, or the plain text a route
// that failed before it could answer JSON left behind. Four requests below need exactly this, which is why it is a
// function rather than four copies of the same three lines.
function refusalLine(status: number, text: string): string {
  const envelope = envelopeOf(text);
  return envelope === null ? sheetFailure(String(status), text) : sheetFailure(envelope.code, envelope.message);
}

function changesSection(host: string, id: string, initial: SessionState): ChangesSheet {
  const section = make("section", "changes");
  section.id = "changes";
  const toggle = make("button", "changes-toggle", "Changes");
  toggle.type = "button";
  toggle.id = "changes-toggle";

  const body = make("div", "changes-body");
  body.id = "changes-body";
  body.hidden = true;

  const notice = make("p", "notice");
  notice.id = "changes-notice";
  notice.hidden = true;

  const counts = make("p", "changes-counts");
  counts.id = "changes-counts";
  // ADR-0066 D11's sentence, shown beside the counts whenever the diff touches CI — and again in the confirm
  // step, from the same constant, because the confirm is what the operator agrees to.
  const warning = make("p", "warning");
  warning.id = "changes-warning";
  warning.hidden = true;

  const files = make("ul", "changes-files");
  files.id = "changes-files";
  const diff = make("pre", "changes-diff");
  diff.id = "changes-diff";
  diff.hidden = true;

  const targetField = make("label", "field");
  const target = document.createElement("select");
  target.id = "changes-target";
  targetField.append(make("span", "field-name", "Target"), target);
  const strategyField = make("label", "field");
  const strategy = document.createElement("select");
  strategy.id = "changes-strategy";
  for (const word of STRATEGIES) {
    const option = document.createElement("option");
    option.value = word;
    option.textContent = word;
    strategy.append(option);
  }
  strategy.value = STRATEGIES[0];
  strategyField.append(make("span", "field-name", "Strategy"), strategy);

  const merge = make("button", "", "Merge");
  merge.type = "button";
  merge.id = "changes-merge";
  // The disabled reason, in the same notice area every other answer on the page uses.
  const reason = make("p", "notice");
  reason.id = "changes-reason";
  reason.hidden = true;
  // Rule 3's state: either the read says the merge conflicts (its reason names the paths) or a `409 conflict`
  // came back with the paths in its additive key. One area, because they are one state.
  const conflict = make("div", "changes-conflict");
  conflict.id = "changes-conflict";
  conflict.hidden = true;
  const conflictText = make("p", "question");
  conflictText.id = "changes-conflict-text";
  const conflictPaths = make("p", "notice");
  conflictPaths.id = "changes-conflict-paths";
  conflict.append(conflictText, conflictPaths);

  // The publish half: a button only when a remote is configured, a remote picker when several are, and a confirm
  // step whose paragraph carries the CI warning (ADR-0066 D11). `confirm: true` is the request's own opt-in.
  const publish = make("div", "changes-publish");
  publish.id = "changes-publish";
  publish.hidden = true;
  const publishStart = make("button", "", "Publish");
  publishStart.type = "button";
  publishStart.id = "changes-publish-start";
  const confirm = make("div", "confirm");
  confirm.id = "changes-confirm";
  confirm.hidden = true;
  const question = make("p", "question");
  question.id = "changes-question";
  const remoteField = make("label", "field");
  const remote = document.createElement("select");
  remote.id = "changes-remote";
  remoteField.append(make("span", "field-name", "Remote"), remote);
  const yes = make("button", "", "Publish");
  yes.type = "button";
  yes.id = "changes-publish-yes";
  const no = make("button", "secondary", "Cancel");
  no.type = "button";
  no.id = "changes-publish-cancel";
  confirm.append(question, remoteField, yes, no);
  publish.append(publishStart, confirm);

  const actions = make("div", "changes-actions");
  actions.append(targetField, strategyField, merge, reason);

  body.append(notice, counts, warning, files, diff, actions, conflict, publish);
  section.append(toggle, body);

  // The last answer, the last row state, and the three transient facts the body's own actions set. All of them
  // are "what the server said last", never a cache of the repository.
  let last: Changes | null = null;
  let state = initial;
  let selected: string | null = null;
  let opened = false;
  // True while one of the sheet's own requests is in flight, so a second tap sends nothing.
  let busy = false;
  // A `409 conflict`'s two facts, kept only until the next read says what is true now.
  let conflictMessage: string | null = null;
  let conflicts: string[] | null = null;

  const say = (message: string): void => {
    notice.textContent = message;
    notice.hidden = false;
  };
  const clearNotice = (): void => {
    notice.hidden = true;
  };

  // One select's options, rebuilt only when the list changed: a re-render that replaced them would move the
  // operator's own pick back to the preselection under their finger.
  const fillOptions = (select: HTMLSelectElement, options: string[]): void => {
    const have = Array.from(select.options, (option) => option.value);
    if (have.length !== options.length || have.some((value, index) => value !== options[index])) {
      select.replaceChildren();
      for (const value of options) {
        const option = document.createElement("option");
        option.value = value;
        option.textContent = value;
        select.append(option);
      }
    }
  };

  const render = (): void => {
    const answer = last;
    // Every shape the body can take is decided here, from `answer`, `state` and `busy`: an element that is not
    // re-decided keeps last render's state, which is exactly how a button stays enabled after its refusal.
    merge.disabled = true;
    reason.hidden = true;
    target.disabled = true;
    conflict.hidden = true;
    publish.hidden = true;
    if (answer === null) {
      counts.textContent = "";
      warning.hidden = true;
      files.replaceChildren();
      diff.hidden = true;
      return;
    }
    counts.textContent = countsLine(answer);
    const ci = ciWarning(answer.touches_ci);
    warning.textContent = ci ?? "";
    warning.hidden = ci === null;

    files.replaceChildren();
    if (answer.files.length === 0) {
      files.append(make("li", "empty", NOTHING_COMMITTED));
    }
    for (const file of answer.files) {
      const item = make("li", "change");
      const button = make("button", "change-file", fileLine(file));
      button.type = "button";
      button.dataset.path = file.path;
      if (file.path === selected) {
        button.classList.add("selected");
      }
      button.addEventListener("click", () => {
        selected = file.path;
        void loadDiff(file.path);
        render();
      });
      item.append(button);
      files.append(item);
    }

    const targets = targetOptions(answer);
    fillOptions(target, targets);
    const chosen = preselectedTarget(answer);
    if (!targets.includes(target.value) && chosen !== null) {
      target.value = chosen;
    }
    target.disabled = busy || targets.length === 0;
    strategy.disabled = busy;

    const blocked = mergeBlocked(state, answer);
    merge.disabled = busy || blocked !== null;
    if (blocked !== null) {
      reason.textContent = blocked;
      reason.hidden = false;
    }

    // The conflict area is drawn from the read or from the last `409 conflict`. `render()` never *clears* the
    // refusal: a render also happens on a state frame and in a request's `finally`, where the answer on screen is
    // still the one from before the tap — and a stale `mergeable: true` would then wipe the paths the refusal just
    // named. A fresh answer clears it in `load()`, because the agent's commit is what a fixed conflict looks like.
    const paths = conflictLine(conflicts);
    const said =
      conflictMessage ?? (answer.mergeable === false ? answer.mergeable_reason : null);
    conflict.hidden = said === null && paths === null;
    conflictText.textContent = said ?? "";
    conflictText.hidden = said === null;
    conflictPaths.textContent = paths ?? "";
    conflictPaths.hidden = paths === null;

    publish.hidden = !publishVisible(answer);
    if (publish.hidden) {
      confirm.hidden = true;
      publishStart.hidden = false;
    } else {
      fillOptions(remote, answer.choices.remotes);
      if (!answer.choices.remotes.includes(remote.value)) {
        remote.value = answer.choices.remotes[0] ?? "";
      }
      publishStart.disabled = busy;
      yes.disabled = busy;
      remote.disabled = busy;
      if (!confirm.hidden) {
        question.textContent = publishQuestion(answer.branch, remote.value, answer.touches_ci);
      }
    }
  };

  const loadDiff = async (path: string): Promise<void> => {
    diff.textContent = "";
    diff.hidden = true;
    try {
      const response = await fetch(diffPath(host, id, path), { headers: { accept: "text/plain" } });
      const text = await response.text();
      if (!response.ok) {
        say(refusalLine(response.status, text));
        return;
      }
      // The body as the route wrote it: a patch, with the cap's marker line already inside it. Never `innerHTML`
      // with server data, and never re-measured — the marker names what git printed.
      diff.textContent = text;
      diff.hidden = false;
    } catch (failure) {
      say(`unreachable: ${String(failure)}`);
    }
  };

  const load = async (): Promise<void> => {
    const answer = await getJson<Changes>(sessionActionPath(host, id, "changes"));
    if (!answer.ok) {
      last = null;
      render();
      say(sheetFailure(answer.code, answer.message));
      return;
    }
    // A new answer is the authority, and a clean one clears a refusal's words: the agent's commit is what a fixed
    // conflict looks like, and this is the only place that can tell.
    if (answer.value.mergeable === true) {
      conflicts = null;
      conflictMessage = null;
    }
    last = answer.value;
    render();
    if (selected === null) {
      return;
    }
    // A branch that moved has a new patch for the same path, and a path that left the list has no patch at all.
    if (answer.value.files.some((file) => file.path === selected)) {
      void loadDiff(selected);
    } else {
      selected = null;
      diff.textContent = "";
      diff.hidden = true;
    }
  };

  // The merge, with its own `fetch`: rule 6's 60 seconds belongs to the hub, and a blanket timeout on the shared helper
  // would cut a request the server is honestly slow about (ADR-0065 D8, ADR-0066 D12). A delete no longer waits out an
  // `abort_grace` — the turn it ended retired with the transcript (ADR-0147) — but the merge is five git children and
  // that is the wait this timeout exists for.
  const sendMerge = async (): Promise<void> => {
    busy = true;
    clearNotice();
    render();
    try {
      const response = await fetch(sessionActionPath(host, id, "merge"), {
        method: "POST",
        headers: JSON_HEADERS,
        body: JSON.stringify({ target: target.value, strategy: strategy.value }),
      });
      const text = await response.text();
      if (!response.ok) {
        // The one refusal with a payload: rule 3's paths travel in the envelope's additive `conflicts` key, and a
        // phone needs the list (ADR-0008's fixed sentence cannot carry it).
        const envelope = envelopeOf(text);
        if (envelope?.code === "conflict") {
          conflictMessage = envelope.message;
          const payload = JSON.parse(text) as { conflicts?: unknown };
          conflicts = Array.isArray(payload.conflicts)
            ? payload.conflicts.filter((path): path is string => typeof path === "string")
            : [];
        }
        say(refusalLine(response.status, text));
        // A refusal is also news about the branch: `dirty_worktree` means the answer on screen is stale, and
        // `session_running` means a turn just started. Re-read so the disabled reason converges on what the
        // refusal named rather than staying a button that would refuse again.
        await load();
        return;
      }
      const merged = JSON.parse(text) as Merged;
      say(mergedNotice(merged));
      conflicts = null;
      conflictMessage = null;
      selected = null;
      diff.textContent = "";
      diff.hidden = true;
      // The target moved, so the counts and the branch's own list have changed: the answer on screen is a
      // pre-merge one and the sentence above says what landed.
      await load();
    } catch (failure) {
      say(`unreachable: ${String(failure)}`);
    } finally {
      busy = false;
      render();
    }
  };

  const sendPublish = async (): Promise<void> => {
    busy = true;
    clearNotice();
    render();
    try {
      const response = await fetch(sessionActionPath(host, id, "publish"), {
        method: "POST",
        headers: JSON_HEADERS,
        // `confirm` is the request's opt-in, not a second button: the operator's second tap *is* the confirmation.
        body: JSON.stringify({ remote: remote.value, confirm: true }),
      });
      const text = await response.text();
      if (!response.ok) {
        say(refusalLine(response.status, text));
        return;
      }
      say(publishedNotice(JSON.parse(text) as Published));
      confirm.hidden = true;
      publishStart.hidden = false;
    } catch (failure) {
      say(`unreachable: ${String(failure)}`);
    } finally {
      busy = false;
      render();
    }
  };

  toggle.addEventListener("click", () => {
    opened = !opened;
    body.hidden = !opened;
    if (opened) {
      clearNotice();
      void load();
    }
  });
  merge.addEventListener("click", () => {
    void sendMerge();
  });
  publishStart.addEventListener("click", () => {
    publishStart.hidden = true;
    confirm.hidden = false;
    if (last !== null) {
      question.textContent = publishQuestion(last.branch, remote.value, last.touches_ci);
    }
  });
  remote.addEventListener("change", () => {
    if (last !== null) {
      question.textContent = publishQuestion(last.branch, remote.value, last.touches_ci);
    }
  });
  no.addEventListener("click", () => {
    confirm.hidden = true;
    publishStart.hidden = false;
  });
  yes.addEventListener("click", () => {
    void sendPublish();
  });

  render();
  return {
    element: section,
    update: (next: SessionState) => {
      state = next;
      render();
    },
    refresh: () => {
      if (opened) {
        void load();
      }
    },
  };
}

// The delete confirmation the sessions screen's rows share (ADR-0133).
//
// A native `<dialog>`: `showModal()` brings the backdrop, the focus trap, Escape and the top layer with no CSS
// stack and no dependency, and the alternative — an inline `.confirm` inside a row's `li` — reflows a phone's list
// and has no room for the refusal's sentence. One element is created on first use and found again by its id,
// because `main.ts` keeps no state beyond the DOM (ADR-0017): the row it was opened for is in its `dataset`, the
// same way a row's id is on the row.
//
// Nothing is requested until *Delete*, *Cancel* and Escape leave the session exactly as it was, and the buttons
// are never the default focus — *Cancel* is, because a destructive default is the wrong thing under a thumb.
const DELETE_DIALOG_ID = "delete-dialog";

// The button's tooltip. Its accessible name is `deleteSessionLabel(id)`, one id per row; this is the mouse's
// shorter one, and the glyph itself is `aria-hidden`, so it contributes nothing to either.
const DELETE_TITLE = "Delete session";

// The Resume button's tooltip, on the delete's split: `RESUME_LABEL` is the text, `resumeSessionLabel(id)` the
// accessible name and this the mouse's sentence.
const RESUME_TITLE = "Resume session";

// The row's glyph: one inline `<svg>` and no icon set (ADR-0133). `currentColor` is what makes it survive the
// dark theme and a row's muted opacity, and one path is enough for a lid, a body and two slats.
function trashGlyph(): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("width", "16");
  svg.setAttribute("height", "16");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.5");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", "M3 4.5h10M6.5 4.5V3a.5.5 0 0 1 .5-.5h2a.5.5 0 0 1 .5.5v1.5M4.5 4.5l.6 8.2a.5.5 0 0 0 .5.3h5.8a.5.5 0 0 0 .5-.3l.6-8.2M6.8 7.2v3.6M9.2 7.2v3.6");
  svg.append(path);
  return svg;
}

type DeleteDialogParts = {
  question: HTMLElement;
  yes: HTMLButtonElement;
  forced: HTMLButtonElement;
  cancel: HTMLButtonElement;
  notice: HTMLElement;
};

// The dialog's parts, looked up rather than captured: the element outlives every open, and a listener bound at
// its build has nothing else to read at click time.
function deleteDialogParts(dialog: HTMLDialogElement): DeleteDialogParts | null {
  const question = dialog.querySelector<HTMLElement>(".question");
  const yes = dialog.querySelector<HTMLButtonElement>(".delete-yes");
  const forced = dialog.querySelector<HTMLButtonElement>(".delete-forced");
  const cancel = dialog.querySelector<HTMLButtonElement>(".delete-cancel");
  const notice = dialog.querySelector<HTMLElement>(".notice");
  if (question === null || yes === null || forced === null || cancel === null || notice === null) {
    return null;
  }
  return { question, yes, forced, cancel, notice };
}

// The element once, then the same one every time. The buttons reuse `.confirm`'s block layout, which is the one
// the host card and the publish step already draw.
function deleteDialog(): HTMLDialogElement {
  const existing = document.getElementById(DELETE_DIALOG_ID);
  if (existing !== null) {
    return existing as HTMLDialogElement;
  }
  const dialog = document.createElement("dialog");
  dialog.id = DELETE_DIALOG_ID;
  dialog.className = "delete-dialog";

  const confirm = make("div", "confirm");
  const question = make("p", "question", DELETE_QUESTION);
  const yes = make("button", "danger delete-yes", DELETE_LABEL);
  yes.type = "button";
  const forced = make("button", "danger delete-forced", FORCED_DELETE_LABEL);
  forced.type = "button";
  forced.hidden = true;
  const cancel = make("button", "secondary delete-cancel", CANCEL_LABEL);
  cancel.type = "button";
  confirm.append(question, yes, forced, cancel);

  const notice = make("p", "notice");
  notice.hidden = true;
  dialog.append(confirm, notice);

  yes.addEventListener("click", () => {
    void sendDelete(dialog, false);
  });
  forced.addEventListener("click", () => {
    void sendDelete(dialog, true);
  });
  cancel.addEventListener("click", () => {
    dialog.close();
  });
  // Escape closes a modal dialog natively; this one listener is the whole of "the dialog is over", so a
  // `dataset` naming a row nobody is asking about cannot be left behind for the next open to trust.
  dialog.addEventListener("close", () => {
    delete dialog.dataset.session;
    delete dialog.dataset.host;
  });

  document.body.append(dialog);
  return dialog;
}

// One row's click: reset the element to the question, name the row, and open it.
function openDeleteDialog(row: HTMLLIElement): void {
  const id = row.dataset.session;
  const host = row.dataset.host;
  if (id === undefined || host === undefined) {
    return;
  }
  const dialog = deleteDialog();
  const parts = deleteDialogParts(dialog);
  if (parts === null) {
    return;
  }
  // The question state on every open: the element outlives the row it was opened for, so the last open's
  // refusal notice, forced button and disabled pair may not survive into this one.
  parts.question.hidden = false;
  parts.yes.hidden = false;
  parts.yes.disabled = false;
  parts.forced.hidden = true;
  parts.forced.disabled = false;
  parts.cancel.hidden = false;
  parts.notice.textContent = "";
  parts.notice.hidden = true;
  dialog.dataset.session = id;
  dialog.dataset.host = host;
  dialog.showModal();
  parts.cancel.focus();
}

// The row a dialog's `dataset` names, found again rather than held: the list is one read's answer and a later
// read can replace its rows, so a held element could be a node no longer on the page.
function rowFor(host: string, id: string): HTMLLIElement | null {
  return document.querySelector<HTMLLIElement>(
    `.session-list[data-host="${host}"] .session[data-session="${id}"]`,
  );
}

// A row's own sentence, under its facts: a delete's `kept` read through `deletedNotice`, and a resume's refusal read
// through nothing, because the API's own sentence is the one an operator acts on. The row is the sentence's home
// because the row is what stays until the next read (ADR-0133 D4) — a delete has only been accepted, and a row removed
// on the 202 would tell the operator it had finished.
function showRowNotice(row: HTMLLIElement, text: string): void {
  const existing = row.querySelector<HTMLElement>(".row-notice");
  const notice = existing ?? make("p", "notice row-notice");
  if (existing === null) {
    const meta = row.querySelector(".session-meta");
    if (meta !== null) {
      meta.after(notice);
    } else {
      row.querySelector(".session-main")?.append(notice);
    }
  }
  notice.textContent = text;
  notice.hidden = false;
}

// One resume, and the page's only spelling of it: the empty-body `POST /api/sessions/{id}/resume` ADR-0022 describes,
// with the two headers every mutating request carries (the guard reads the content type as well).
//
// Two things ask for it — the button on a stopped or failed row, and the box a session with no terminal draws
// (ADR-0145) — so the request is here once and the two callers keep what differs, which is what each does with the
// answer: a row is patched from the 202 and its stream opened (a stopped row has none), while the session screen already
// holds a stream for every state, so it takes the row from the same answer and lets the stream's own `session.status`
// frame say the same a moment later.
type ResumeAnswer =
  | { ok: true; session: Partial<Session> }
  | { ok: false; sentence: string };

async function postResume(host: string, id: string): Promise<ResumeAnswer> {
  try {
    const response = await fetch(sessionActionPath(host, id, "resume"), {
      method: "POST",
      headers: { "content-type": "application/json", "x-holosmith-client": "1" },
    });
    const body = (await response.json()) as Partial<Session> & Partial<ErrorEnvelope>;
    if (!response.ok) {
      // A refusal is the sentence an operator works from: a slot taken, the disk floor, the project's own refusal — each
      // names what is wrong, and a code in front of it is the pair the API's own answers use.
      return {
        ok: false,
        sentence: `${body.code ?? response.status}: ${body.message ?? "the resume did not answer"}`,
      };
    }
    return { ok: true, session: body };
  } catch (failure) {
    return { ok: false, sentence: `unreachable: ${String(failure)}` };
  }
}

// One resume from a row. There is no resume-and-retry ladder here any more — that was the prompt box's, and a resume *is*
// the way back (ADR-0143 D3) — so a refusal is its own sentence under the row's facts and nothing is retried.
//
// The 202 carries the row, now `starting`, so the badge, the retention line and the button are patched from it and its
// stream is opened: a stopped row has none (only a live state does), so the answer is what puts the provisioner's steps
// on the screen rather than a wait for a frame nothing is listening for.
async function sendResume(row: HTMLLIElement): Promise<void> {
  const id = row.dataset.session;
  const host = row.dataset.host;
  const resume = row.querySelector<HTMLButtonElement>(".session-resume");
  if (id === undefined || host === undefined || resume === null) {
    return;
  }
  resume.disabled = true;
  const answer = await postResume(host, id);
  resume.disabled = false;
  if (!answer.ok) {
    showRowNotice(row, answer.sentence);
    return;
  }
  if (answer.session.status !== undefined) {
    patchRowState(row, answer.session.status, answer.session.status_reason ?? null);
    syncStream(row, answer.session.status);
  }
}

// One DELETE, with the two headers every mutating request carries (the guard reads the content type as well) and
// the request's one spelling of force. The 202's body is the row plus `kept`; a refusal is ADR-0008's envelope,
// and `409 unsaved_work` is the one code with a second request of its own.
async function sendDelete(dialog: HTMLDialogElement, force: boolean): Promise<void> {
  const id = dialog.dataset.session;
  const host = dialog.dataset.host;
  const parts = deleteDialogParts(dialog);
  if (id === undefined || host === undefined || parts === null) {
    return;
  }
  parts.yes.disabled = true;
  parts.forced.disabled = true;
  try {
    const response = await fetch(`${sessionPath(host, id)}${force ? "?force=true" : ""}`, {
      method: "DELETE",
      headers: { "content-type": "application/json", "x-holosmith-client": "1" },
    });
    const body = (await response.json()) as Partial<Session> &
      Partial<ErrorEnvelope> & { kept?: Kept | null };
    if (!response.ok) {
      if (body.code === "unsaved_work") {
        // The question is answered: the same request without force will only earn this 409 again, so the question
        // and the primary button go and the one button that can go ahead takes their place. *Cancel* stays, which
        // is the only way out of a dialog whose question has just been withdrawn.
        parts.question.hidden = true;
        parts.yes.hidden = true;
        parts.forced.hidden = false;
        parts.notice.textContent = UNSAVED_WORK_NOTICE;
        parts.notice.hidden = false;
        return;
      }
      parts.notice.textContent = `${body.code ?? response.status}: ${body.message ?? "the delete did not answer"}`;
      parts.notice.hidden = false;
      return;
    }
    // Accepted: the row is `deleting`, so its stream closes with the state (`deleting` is not live), its trash
    // goes with it, and the answer's `kept` is what the row says under its facts. The list is **not** re-read —
    // the page holds no state of its own, and a reload is the honest way to see a finished teardown's row gone.
    const row = rowFor(host, id);
    if (row !== null) {
      patchRowState(row, "deleting", null);
      syncStream(row, "deleting");
      showRowNotice(row, deletedNotice(body.kept ?? null));
    }
    dialog.close();
  } catch (failure) {
    parts.notice.textContent = `unreachable: ${String(failure)}`;
    parts.notice.hidden = false;
  } finally {
    parts.yes.disabled = false;
    parts.forced.disabled = false;
  }
}

// `host` is the machine the session lives on, from the address: the preview link's first segment names
// it, every request the screen makes is made against it, and the meta line says whose session this is — the list's
// grouping is gone on a screen that shows one row.
// What a session's page draws when the machine that owns it did not answer.
//
// Not a bare notice: the operator came here from the list, so the screen keeps the way back and the name of the
// machine whose session it is, and says the machine's own sentence — `hostFailure` drops the code of the two
// upstream words, because "upstream_unreachable: workshop could not be reached" reads as a word to look up about a
// machine that is simply away (on the one screen that did not have it yet).
//
// Nothing is invented: no cached screen, no counts, no false `idle`. The one affordance is a reload, which is a
// new read of the same address — the sentence the machine would answer if it came back.
function awayScreen(health: Health, host: string, code: string, message: string): void {
  if (app === null) {
    return;
  }
  const section = make("section", "session-screen");
  section.id = "session-away";
  section.dataset.host = host;

  const back = document.createElement("a");
  back.className = "back";
  back.href = "/";
  back.textContent = "← All sessions";

  const retry = document.createElement("a");
  retry.className = "secondary";
  retry.href = location.pathname;
  retry.textContent = "Try again";

  const head = make("div", "session-head");
  // `state` is the badge's look; `machine-state` says which fact this badge is (a machine's reach, not a session's
  // state) — `stateText`'s slot on the normal screen is the session's, and the two must not read as one vocabulary.
  head.append(
    make("span", "project", hostLabel(host)),
    make("span", "state machine-state", "unreachable"),
  );

  section.append(
    back,
    head,
    make("p", "error", awaySentence(code, message)),
    make("p", "notice", AWAY_DETAIL),
    retry,
  );
  app.replaceChildren(header(health, navLinks(location.pathname)), section);
}

// The session screen: the terminal, and the chrome the terminal does not draw. The state badge is drawn from the
// answer and then patched by `session.status`, so a reconnect has nothing to reconcile; the row that is not live still
// opens a stream, because this is the screen the operator asked by name.
//
// **What the chrome is, and what it is not.** A back link in the head, the badge and its reason, the meta row with the
// preview link, the Changes sheet, the box (the sentence a state earns, and the terminal or its record under it), the
// key row under a live pane, and the machine's own frames below it. What is *not* here is a prompt box: typing happens in
// the terminal, so the screen composes no keystroke and no prompt of its own — and the Changes sheet no longer composes
// one either: its two request buttons are Merge and Publish, and the agent's half (a commit, a resolved conflict) is
// typed in the pane (ADR-0064 D10, ADR-0065 D4, ADR-0147 D5).
//
// **Resume is here as well as on the row** (ADR-0145): a session with no terminal has a box whose sentence is the whole
// of what the screen can say about it, and an operator reading "a resume provisions it again" should not have to go back
// to the list to act on it. Delete stays the row's: it is the affordance the row was opened from and confirmed in, and
// the screen's job is to get the session back rather than to remove it (ADR-0133).
function sessionScreen(health: Health, host: string, session: SessionDetail): void {
  if (app === null) {
    return;
  }
  // The pane's handle, filled in once the box is in the document (see `drawBox`) and read by the two things that need
  // it before then: the way back, and the key row's buttons.
  let view: TerminalView | null = null;

  // The way back is in the head, beside the badge, and it is the first thing in the chrome: the terminal is a
  // component in a page and this is the only way out of it, so it cannot be below the fold or behind a fold.
  const back = document.createElement("a");
  back.className = "back";
  back.href = "/";
  back.textContent = "← All sessions";
  // `blur()` before the page moves. iOS leaves the visual viewport where the keyboard put it while the emulator's
  // hidden textarea keeps focus, so a page that navigated with the terminal still focused arrives shrunken and the session
  // list is drawn into half a screen (ADR-0143).
  back.addEventListener("click", () => view?.blur());

  const head = make("div", "session-head");
  const badge = make("span", "state", stateText(session.status, session.status_reason));
  head.append(back, make("span", "project", session.project), badge);

  // The link to what the agent built, on the preview listener's own origin (spec item 3). It is drawn
  // from the state, so a session whose container is gone does not offer a page nobody is serving — and it is
  // patched by the same callback that patches the badge, so a session that stops stops offering it.
  const preview = document.createElement("a");
  preview.className = "preview";
  preview.href = previewUrl(health.preview_origin, host, session.id);
  preview.textContent = "preview ↗";
  preview.rel = "noreferrer";
  preview.target = "_blank";

  const meta = make("div", "session-meta");
  meta.append(
    make("span", "host", hostLabel(host)),
    make("span", "id", session.id),
    make("span", "model", session.model),
    make("span", "level", `thinking ${session.thinking}`),
    make("span", "network", networkText(session.network)),
    make("span", "activity", `active ${relativeTime(session.last_active_at, secondsNow())}`),
    preview,
  );
  preview.hidden = !previewShown(session.status, host, health.role);

  const lost = make("p", "notice");
  lost.id = "stream-lost";
  lost.textContent = STREAM_LOST;
  lost.hidden = true;

  // The box, and it is one box (ADR-0145): the sentence a state earns at the top of it, and the screen the pane draws
  // in under that sentence. Not a sheet over a stale terminal and not an empty rectangle — a session with no terminal to
  // draw puts its sentence and its action in the same box the terminal would be in, which is why the sentence is the
  // box's own head rather than a notice beside one.
  const terminal = make("div", "terminal-pane");
  terminal.id = "terminal";
  const boxHead = make("div", "box-head");
  boxHead.id = "box-head";
  const boxSentence = make("p", "box-sentence");
  const boxDetail = make("pre", "box-detail");
  const boxActions = make("div", "box-actions");
  const boxResume = make("button", "box-resume", RESUME_LABEL);
  boxResume.type = "button";
  // The accessible name carries the session's id, the row's own rule: a reader hears which session this button is about
  // without the badge being read to them first (ADR-0145 reuses `resumeSessionLabel` rather than spelling a second one).
  boxResume.setAttribute("aria-label", resumeSessionLabel(session.id));
  boxResume.addEventListener("click", () => void resumeFromBox(boxResume));
  boxActions.append(boxResume);
  // A refusal is the API's own sentence, where the operator pressed: a resume at the cap names the slot it could not
  // take, and nothing about the screen's state changed, so the box is still the box it was.
  const boxNotice = make("p", "error box-notice");
  boxNotice.hidden = true;
  boxHead.append(boxSentence, boxDetail, boxActions, boxNotice);
  const boxScreen = make("div", "box-screen");
  boxScreen.id = "box-screen";
  terminal.append(boxHead, boxScreen);

  // The line a pane's own sentences are written on, a sibling of the box and not a part of it: a close code is about the
  // connection, and the box's header is about the session's state. Two of the pane's channels are answered from the
  // state — the terminal's own ending, whose `1000` is the moment a stopped session's sentence describes, and the machine
  // opening no pane at all — because the four states with a sentence of their own have already said what became of this
  // session in the box's head; those two are written only where the state says nothing, and taken back when it says
  // (`endedFromPane`, `refusedFromPane`, `noticeEnded`). A connection's sentence is the other way round: it speaks in
  // every state, because a connection that dropped is news the row cannot carry.
  const terminalNotice = make("p", "notice");
  terminalNotice.id = "terminal-notice";
  terminalNotice.hidden = true;
  // Whether this screen owns a pane at all: a session on another machine has none, and one sentence is the whole of
  // what this screen says about that rather than a socket that would hang (ADR-0138).
  const ownsPane = host === LOCAL_HOST;
  if (!ownsPane) {
    terminalNotice.textContent = paneElsewhere(host);
    terminalNotice.hidden = false;
  }

  // The machine's own state, drawn from the health answer under the session's facts: a machine draining for a restart
  // is about to stop this session under the operator and bring it back afterwards, which is the one fact the row and
  // the badge cannot say. The sentence is `drainText`'s — the same one the Service screen shows.
  const drain = make("p", "notice");
  drain.id = "drain";
  drain.hidden = true;

  // The machine's own frames, under the pane: a policy stop, or a drain, with the sentence the server composed. The
  // agent's output is not here — it is the terminal above (ADR-0147).
  const frames = make("div", "frames");
  frames.id = "frames";
  const placeholder = make(
    "p",
    "empty",
    "Nothing yet: a session the machine itself stops — its disk cap, a restart — says so here. The agent's output is the terminal above.",
  );
  frames.append(placeholder);

  // The key row's arming, made once and shared with the pane: the keystrokes the *pane* reports spend it as well as the
  // row's own buttons, and two of them would be two keyboards. Nothing is drawn for a session on another machine — a key
  // writes into the pane, and a peer's session has none here (ADR-0138, ADR-0143).
  const ctrl = new Ctrl();
  const keys = keyRow(ctrl, () => view?.pane() ?? null);

  const changes = changesSection(host, session.id, session.status);

  // The state the screen is showing, so the things that are not the badge's — the box and the pane's notice — can ask
  // what the current state says without the frame's own copy of it. One value, written by `showState`.
  const shown = { status: session.status, reason: session.status_reason };

  // Whether the notice holds a sentence the *state* owns: `PANE_ENDED` from `endedFromPane` or `PANE_UNSERVED` from
  // `refusedFromPane`, each written only where the rule's sentence for the current state is `null`. A state that arrives
  // with a sentence of its own says the same fact better in the box's head, so `drawBox` takes the notice back when it
  // sees this latch set. A connection's sentence is never in here, because it is not the state's to take back.
  let noticeEnded = false;

  // The box's screen, drawn or not, and the key row that types into it. It is one function because two paths decide it —
  // the rule's answer, and a handshake the machine refused (`giveUpScreen`) — and the three writes it owns
  // (`boxScreen`'s `[hidden]`, `.no-screen`, which is the box's height, and the row's own `[hidden]`) are the set that has
  // to agree about whether there is a terminal here: a row left drawn over a box a refusal collapsed is every key a
  // button whose whole action is `null` (`keyRow`). `sentenceOwned` is the state's answer, and it is the caller's because
  // only the caller knows which question it asked — `drawBox` passes the rule's, `giveUpScreen` the one the state was
  // drawn for. The claim that narrows to this is the box's *presentation*: the state itself is still `showState`'s alone.
  function showScreen(drawn: boolean, sentenceOwned: boolean): void {
    boxScreen.hidden = !drawn;
    terminal.classList.toggle("no-screen", !drawn);
    keys.hidden = !ownsPane || !drawn || sentenceOwned;
  }

  // The record goes: the emulator, the handle and the bytes in the box. A close this page causes explains nothing, so
  // the handle's own `close` is what says the socket is not to be reported (see `TerminalView.close`).
  function releaseScreen(): void {
    view?.close();
    view = null;
    boxScreen.replaceChildren();
  }

  // The box's one writer *for the state's answer*, and it is a reader of the state's one writer: the first paint and
  // every `session.status` transition come through here, because the moments that change what the box says are the
  // moments that change the state — a resume's `starting` and then its `idle`, an idle stop or a drain arriving while the
  // operator watches, a delete from the list a tab away. Two writers of one state is the blocker ADR-0135 records.
  function drawBox(state: SessionState, reason: string | null): void {
    const text = paneText({ status: state, reason, draining: health.draining });
    boxSentence.textContent = text.sentence ?? "";
    boxSentence.hidden = text.sentence === null;
    // The failed state's reason is the machine's own tail, whole: the badge clips it to one line (`headline`) and this
    // is where an operator reads the lines the container printed (ADR-0145).
    boxDetail.textContent = text.detail ?? "";
    boxDetail.hidden = text.detail === null;
    boxActions.hidden = !text.resume;
    // A refusal was the answer to *this* state's question, so a state that has moved on has nothing left to refuse.
    boxNotice.hidden = true;
    // The drain is the *local* machine's sentence, so it is drawn only for a session this machine runs: a peer's session
    // is the peer's, and this machine's restart says nothing about it.
    drain.textContent = text.drain ?? "";
    drain.hidden = !ownsPane || text.drain === null;

    // What the box can hold. `idle` and `running` are the two states whose container is up and drawing in, so the box is
    // the terminal; `stopped` and `error` are the two whose container is gone but whose *record* the route may still
    // serve, drawn under the sentence (ADR-0140, ADR-0145). Whether there is one is the route's answer and not this
    // line's: bytes arrive and the record is drawn, or the handshake is refused and the box keeps only what its head says
    // (`giveUpScreen`). `starting` and `deleting` have nothing to draw — a create's container is not up and a delete's is
    // being removed — and a peer's session has no pane here at all, so those boxes are the sentence alone; a *live* peer
    // has no sentence either and is no box at all, its `paneElsewhere` notice being the sibling below this one.
    const drawing = state === "idle" || state === "running";
    const drawsRecord = ownsPane && (drawing || state === "stopped" || state === "error");
    if (!drawsRecord) {
      // The session has moved to a state with no terminal at all — a resume's `starting` is the one an operator's own
      // press causes — so the record goes with it rather than sitting under the sentence as a stale screen.
      releaseScreen();
    }
    // The keys write into a live terminal, so the row is drawn exactly where the box is one — a stopped session's record
    // is a pty that has ended, and a key pressed into it is a keystroke into nothing (ADR-0145). Its visibility is
    // `showScreen`'s so that the screen and the row cannot disagree.
    showScreen(drawsRecord, text.sentence !== null);
    if (drawsRecord && view === null) {
      // The pane is opened once: a live state moving to another live state is the same terminal, and a stopped one is a
      // record that has already been sent.
      view = openTerminal(
        host,
        session.id,
        boxScreen,
        { says: sayFromPane, ended: endedFromPane, refused: refusedFromPane },
        ctrl,
      );
    }
    // The box's sentence is the state's own, so the pane's sentence about the same fact — the terminal's ending, or the
    // machine opening no pane — is not a second one: the notice the state owns is taken back once the state says it. A
    // connection's sentence is not this line's to take — a pane that dropped is still dropped whatever the row says. A
    // peer's session has no pane here, and its notice is the sentence that says why there is none.
    if (ownsPane && text.sentence !== null && noticeEnded) {
      noticeEnded = false;
      terminalNotice.hidden = true;
      terminalNotice.textContent = "";
    }
  }

  // Where a pane's sentences about the *connection* go: a close's reason, or the clear a socket's open makes. These
  // speak in every state, so nothing here asks what the state says — a lagging pane over a stopped session's record is
  // exactly the case the operator needs told, and `PANE_BEHIND` ("reload to read the record again") is the only way back
  // to a truncated one.
  function sayFromPane(sentence: string | null): void {
    noticeEnded = false;
    terminalNotice.textContent = sentence ?? "";
    terminalNotice.hidden = sentence === null;
  }

  // Where the terminal's own *ending* goes, and one of the two channels that consult the state: a stopped session's pane
  // closes with code 1000 *after* sending its whole record by design (ADR-0140), so the box's own sentence has already
  // said it and `PANE_ENDED` would be a second one. The states it still explains are the live ones whose terminal ended
  // before the `session.status` frame that explains why arrived.
  function endedFromPane(): void {
    if (paneText({ status: shown.status, reason: shown.reason, draining: health.draining }).sentence !== null) {
      return;
    }
    noticeEnded = true;
    terminalNotice.textContent = PANE_ENDED;
    terminalNotice.hidden = false;
  }

  // Where the machine *opening no pane at all* goes — the other channel that consults the state, and it consults it the
  // same way: a handshake that never upgraded is a session that never launched, which is `no_terminal`, and a `stopped`
  // or `error` box's head has already said what became of that session in its own words. The sentence is therefore news
  // only where the state has none — a live `idle` or `running` session whose terminal never launched. The box gives its
  // emulator back whatever the state says, because nothing will ever be sent to it.
  function refusedFromPane(): void {
    const text = paneText({ status: shown.status, reason: shown.reason, draining: health.draining });
    giveUpScreen(text.sentence !== null);
    if (text.sentence !== null) {
      return;
    }
    noticeEnded = true;
    terminalNotice.textContent = PANE_UNSERVED;
    terminalNotice.hidden = false;
  }

  // The box's screen after a refusal: the machine has no terminal for this session at all — a row that never launched
  // answers `no_terminal` — so the box gives the emulator back rather than drawing an empty screen under nothing. What
  // is left is whatever the box's head says, and the box is the height of that; the sentence beside it, where the head
  // says nothing, is `refusedFromPane`'s rather than this one's. The handle is released with it, so a state that later has
  // a terminal — the resume's own `idle` — opens a pane of its own. `sentenceOwned` is handed to `showScreen` rather than
  // read here: this is the one path that collapses the box outside the rule, and the key row has to follow the screen —
  // with no screen there is nothing for a key to type into, however silent the state is.
  function giveUpScreen(sentenceOwned: boolean): void {
    releaseScreen();
    showScreen(false, sentenceOwned);
  }

  // The box's Resume: the row's own request, shared with the sessions screen (see `postResume`). The 202 carries the
  // row now `starting`, so the box is patched from it and the stream's own `session.status` frame says the same a
  // moment later; the panel is not the row, so there is no row notice and no stream to open — this screen holds a
  // stream for every state, which is what makes the resume's `starting` and its `idle` arrive here.
  async function resumeFromBox(button: HTMLButtonElement): Promise<void> {
    button.disabled = true;
    boxNotice.hidden = true;
    const answer = await postResume(host, session.id);
    button.disabled = false;
    if (!answer.ok) {
      boxNotice.textContent = answer.sentence;
      boxNotice.hidden = false;
      return;
    }
    if (answer.session.status !== undefined) {
      showState(answer.session.status, answer.session.status_reason ?? null);
    }
  }

  // The one place a state change patches the screen: the badge, the preview link, the Changes sheet and the box. Two
  // writers of one state is the blocker the review found, so it is one function — and the sheet is the reader that
  // *acts* on the transition: a turn ending is what moves the branch, so it re-reads. The delete affordance is not one
  // of the readers: it is a button on a list row, and the row it was pressed from is what the answer patches
  // (ADR-0133). Neither is the pane: a terminal's state is its bytes, not this row's word.
  function showState(state: SessionState, reason: string | null): void {
    shown.status = state;
    shown.reason = reason;
    badge.textContent = stateText(state, reason);
    preview.hidden = !previewShown(state, host, health.role);
    changes.update(state);
    changes.refresh();
    drawBox(state, reason);
  }

  const section = make("section", "session-screen");
  section.id = "session";
  section.dataset.session = session.id;
  // The box, then the keys that type into it, then the pane's own notice: one block, in the order a phone reads it, and
  // the box is the column's flexible child (`style.css`).
  section.append(head, meta, drain, changes.element, lost, terminal, keys);
  // The machine's frames are not a second renderer of the terminal's output: what the event stream still produces is
  // the machine's own news, and the agent's output reaches the screen as bytes in the pane above.
  section.append(terminalNotice, frames);
  app.replaceChildren(header(health, navLinks(location.pathname)), section);
  // The box is decided here rather than with the nodes, for the same reason the pane opens here: a box that is not in the
  // document has no size, and the grid is what a size is divided by. This is also the first paint of everything the box
  // says, so a reload and a transition go through one writer.
  drawBox(session.status, session.status_reason);
  openSessionStream(host, session.id, { frames, placeholder, showState, lost });
}

// The sessions list: one group per machine, and the create form only where this machine can create.
//
// `own` is this machine's answer, which is also where the form's `network_default` comes from and the only place a
// create can post to. `groups` carries every machine's rows, and is also where the form reads a peer's key facts;
// `health.role` decides the affordance.
//
// The returned `fill` has two readers: the machine's group, which always wants the answer, and the form, which wants
// it only while the picker names that machine (`createSection`'s `fill` decides). One callback, so a peer's answer
// cannot reach one of them and not the other.
function render(
  health: Health,
  own: SessionList,
  groups: SessionGroup[],
  note: string | null,
  targets: string[],
): SessionsList | null {
  if (app === null) {
    return null;
  }
  const list = sessionList(groups, note);
  const sections: HTMLElement[] = [header(health, navLinks(location.pathname)), list.element];
  // The form is drawn when there is somewhere to put a session: this machine (a role that runs sessions) or a peer
  // that said it was reachable. A hub with no reachable peer says why instead of offering a choice that can only be
  // refused (§1.5's question 2, `createOffered`'s rule one machine out).
  const create = targets.length > 0 ? createSection(own, targets, health.machine_name, groups) : null;
  sections.push(create === null ? noCreateSection() : create.element);
  app.replaceChildren(...sections);
  const fillGroup = list.fill;
  return {
    element: list.element,
    fill: (host, answer) => {
      fillGroup(host, answer);
      create?.fill(host, answer);
    },
  };
}

function renderFailure(code: string, message: string): void {
  if (app === null) {
    return;
  }
  const notice = make("p", "error", `${code}: ${message}`);
  app.replaceChildren(notice);
}

async function getJson<T>(path: string): Promise<Answer<T>> {
  try {
    const response = await fetch(path, { headers: { accept: "application/json" } });
    if (!response.ok) {
      const envelope = (await response.json()) as ErrorEnvelope;
      return { ok: false, code: envelope.code, message: envelope.message };
    }
    return { ok: true, value: (await response.json()) as T };
  } catch (error) {
    return { ok: false, code: "unreachable", message: String(error) };
  }
}

async function show(): Promise<void> {
  const health = await getJson<Health>(apiPath(LOCAL_HOST, "health"));
  if (!health.ok) {
    renderFailure(health.code, health.message);
    return;
  }
  // The path decides the screen. `/sessions/<id>` is read from the address rather than from a
  // router: the server already answers the app shell for every non-`/api/` path (ADR-0007), so a
  // reload of one session's screen lands here with nothing installed (ADR-0017). Since the address also
  // names **whose** session it is — `/hosts/<host>/sessions/<id>` — and every request below is made against it.
  const address = sessionIdFromPath(location.pathname);
  if (address !== null) {
    const session = await getJson<SessionDetail>(sessionPath(address.host, address.id));
    if (!session.ok) {
      // A machine that is away is a **state of this session**, not a page that failed to load (, item 11's
      // "degrades to a clear state per session rather than an empty list"): the hub's own `502 upstream_unreachable`
      // and `504 upstream_timeout` say the machine did not answer, and everything this page could offer —
      // the pane, the keys, the delete, the Changes sheet — is a request to that same machine. So the screen
      // says whose session it is and what happened, and offers one thing that can now work: the same read again.
      // Anything else (a `404`, a refusal) keeps the plain notice, because the page has nothing to add to it.
      if (isAwayCode(session.code)) {
        awayScreen(health.value, address.host, session.code, session.message);
        return;
      }
      renderFailure(session.code, session.message);
      return;
    }
    sessionScreen(health.value, address.host, session.value);
    return;
  }
  // `/computers` is the registry's own screen: one row per machine, and this machine's row first. A registry that
  // cannot be read is not a reason to draw nothing, and the notice says the rest are missing rather than absent.
  if (location.pathname === COMPUTERS_PATH) {
    const hosts = await getJson<HostList>(apiPath(LOCAL_HOST, "hosts"));
    if (!hosts.ok) {
      renderFailure(hosts.code, hosts.message);
      return;
    }
    app?.replaceChildren(
      header(health.value, navLinks(location.pathname)),
      computersSection(health.value, hosts.value.hosts),
    );
    return;
  }
  // `/service` is this machine's own (ADR-0110): what it is running, the commit a promotion would make live, one
  // button, and the job's lines while it runs. Both reads are asked once — the candidate is five `git` children on
  // the machine, and the section polls the job alone and reads this machine's health again only when a job **ends**,
  // because a promotion replaces the process the load's answer came from — and a refusal from either is a **state of
  // this screen**, not a page that failed: a hub answers `403` and a machine that never promoted answers `404`, and
  // both are sentences the section draws.
  if (location.pathname === SERVICE_PATH) {
    const [candidate, report] = await Promise.all([
      getJson<Candidate>(CANDIDATE_PATH),
      getJson<Report>(UPDATE_PATH),
    ]);
    app?.replaceChildren(
      header(health.value, navLinks(location.pathname)),
      serviceSection(health.value, candidate, report),
    );
    return;
  }
  // The list after the health: a machine whose database is not open answers 500 here, and that
  // envelope is what the operator needs to see rather than a page that half drew.
  //
  // One request per machine: this machine's own list, then each registry row's own — the peer's rows are the
  // peer's, forwarded byte for byte, so the page gets a `host` for each group rather than adding one to somebody
  // else's row (ADR-0074). A machine that cannot be reached is a group with its refusal's sentence, not a group
  // that vanished (ADR-0076 D3).
  const own = await getJson<SessionList>(apiPath(LOCAL_HOST, "sessions"));
  if (!own.ok) {
    renderFailure(own.code, own.message);
    return;
  }
  const hosts = await getJson<HostList>(apiPath(LOCAL_HOST, "hosts"));
  if (!hosts.ok) {
    renderFailure(hosts.code, hosts.message);
    return;
  }
  const skipped = hosts.value.hosts.filter((row) => !isLocalRow(row.url, location.origin));
  // A machine that forwards nothing cannot read another machine's rows: its own route for one is its `404 not_found`
  // (ADR-0074 registers the forwarding route only where a machine forwards), so those rows are reported as the reason
  // they are missing rather than as a section each (ADR-0076 D3).
  const readable = forwards(health.value.role);
  const note = readable || skipped.length === 0 ? null : forwardingNote(health.value.role);
  const remote = readable ? skipped : [];
  const list = render(
    health.value,
    own.value,
    [{ host: LOCAL_HOST, answer: own }, ...remote.map((row) => ({ host: row.name, answer: null }))],
    note,
    createTargets(health.value.role, hosts.value.hosts, location.origin),
  );
  if (list === null) {
    return;
  }
  // Each machine's group is filled by its own answer, so one machine that is away cannot hold the list back for the
  // hop's whole bound (ADR-0076 D3).
  for (const row of remote) {
    void getJson<SessionList>(apiPath(row.name, "sessions")).then((answer) => {
      list.fill(row.name, answer);
    });
  }
}

// Navigating away ends the streams: the server counts them, and a source the page forgets
// would keep one open until the browser decides to drop it.
window.addEventListener("beforeunload", () => {
  for (const source of openSources) {
    source.close();
  }
  openSources.clear();
  for (const socket of openSockets) {
    socket.close();
  }
  openSockets.clear();
});

show().catch((error: unknown) => {
  renderFailure("unreachable", String(error));
});
