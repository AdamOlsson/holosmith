// The app shell: the sessions screen, the sheets it opens, and a session's terminal.
//
// `/` is the machine's sessions and its three sheets — a create, a delete and the new project's — and
// `/sessions/<id>` is one session's terminal alone, with a left-edge swipe as the way back (ADR-0153). Every value a
// screen shows came from a response or from a stream frame, so a reconnect has nothing to reconcile and there is no
// cache to invalidate (ADR-0017). The one value the list keeps that is not on screen is the pending Idempotency-Key a
// create's retry has to repeat.
//
// **A press draws a screen; it does not load a document** (ADR-0181). `screens.ts`'s `screenFor` says which of the
// two an address is and its `navigationOf` says what the press does to history; `navigate` lets the drawn screen go,
// reads, draws, and only then pushes. So the browser never paints the shell's seed between two screens, and back or
// forward is the same draw rather than a reload. What a screen leaves running is `leaveScreen`'s to undo: a listener
// on `document` or `window` is added by a function that returns its disposer, which is the price of a swap.
//
// The screens' words and paths are `copy.ts`'s and the address's two rules are `screens.ts`'s — every sentence or rule
// either prints or obeys is a pure function tested without a DOM. The terminal is `terminal.ts`'s behind one interface
// (ADR-0142). What the event stream still carries is `session.status` — a transition, or a step report (`from === to`)
// for a state the session is already in — and nothing the agent printed (ADR-0147): a screen reads it to patch a row's
// line and the box and, on a step report, to read a row-only column (the device notice), while the agent's own output
// reaches it as bytes in the pane.

import {
  CHANGES_LABEL,
  CLONE_NOT_AVAILABLE,
  CLOSE_LABEL,
  DEFAULT_DOCUMENT_TITLE,
  DEFAULT_THINKING,
  DEVICE_NOTICE_OK_LABEL,
  COMMITS_TITLE,
  DELETE_COMMITS_LABEL,
  DELETE_LABEL,
  DELETE_TITLE,
  dictationBarVisible,
  dictationPath,
  HOME_PATH,
  KEEP_LABEL,
  LIVE_STATES,
  MENU_LABEL,
  MODELS,
  NETWORK_HINT,
  NEW_PROJECT_TITLE,
  NEW_SESSION_TITLE,
  NO_SESSIONS_YET,
  NOTHING_COMMITTED,
  RESUME_LABEL,
  RETRO_BACK_LABEL,
  RETRO_COPIED_LABEL,
  RETRO_COPY_FAILED,
  RETRO_COPY_TICKET_LABEL,
  RETRO_HISTORY_EMPTY,
  RETRO_MENU_LABEL,
  RETRO_PATH,
  RETRO_RUN_LABEL,
  RETRO_TITLE,
  STRATEGIES,
  THINKING_OPTIONS,
  UPDATE_BUTTON_LABEL,
  UPDATE_MENU_LABEL,
  UPDATE_POLL_MS,
  UPDATE_REPAIR_BUTTON_LABEL,
  UPDATE_TITLE,
  autoResumeOnEnter,
  apiPath,
  canStartSession,
  changesBoxVisible,
  ciWarning,
  cloneHint,
  conflictLine,
  countsLine,
  createFailure,
  commitsQuestion,
  deleteQuestion,
  deleteSessionLabel,
  deletedNotice,
  deviceNoticeAckPath,
  deviceNoticeText,
  diffPath,
  dotIndex,
  fileLine,
  GIT_URL_PLACEHOLDER,
  keepsScreen,
  lastActiveTitle,
  mergeBlocked,
  mergedNotice,
  paneText,
  PROJECT_NAME_PLACEHOLDER,
  projectNameRefusal,
  projectOptions,
  publishQuestion,
  publishVisible,
  publishedNotice,
  resumeAfterWait,
  resumeFailure,
  resumeRetry,
  resumeSessionLabel,
  retroCopyLabel,
  retroHistoryTime,
  retroOutcome,
  retroReportTitle,
  retroRunDisabled,
  retroRunningText,
  retrospectPath,
  retrospectReportHref,
  retrospectReportPath,
  rowMeta,
  sessionActionPath,
  sessionDocumentTitle,
  sessionHref,
  sessionPath,
  preselectedTarget,
  sheetFailure,
  STREAM_LOST,
  targetOptions,
  streamPath,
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
  type Changes,
  type Merged,
  type Published,
  type ResumeFailure,
  type RetroReport,
  type RetroStatus,
  type SessionState,
  type UpdateReport,
} from "./copy";
// A session's human-readable name derived from its id, never stored (ADR-0219).
import { sessionName } from "./session-name";
// The Retrospective report's local renderer and finding splitter (ADR-0211): no dependency, and all report text is
// untrusted.
import { renderMarkdown } from "./markdown";
import { findingCopyText, levelThreeHeadings } from "./retro";
// The dictation protocol and its bar: the one bottom dock under a live terminal, whose final text is inserted through
// the same terminal WebSocket as typed bytes.
import { parseDictationStatus } from "./dictation";
import { mountDictationBar } from "./dictation-bar";
// The pane's emulator, and the app's only import of it: every other module knows one by its eight functions
// (`terminal.ts`, ADR-0142).
import { open as openPane, type Grid, type Pane } from "./terminal";
// The session screen's two gestures: a drag from the left edge is the way back to the list, because the screen draws no
// app bar and no back link (`swipe.ts`, ADR-0153), and a drag anywhere else is the pane's scroll, because the emulator
// has no touch path of its own (`touchscroll.ts`, ADR-0159).
import { onBackSwipe } from "./swipe";
import { onTouchScroll } from "./touchscroll";
// The visible page, which every screen follows rather than only the one with a pane in it: the keyboard is opened by a
// sheet, and a shell and a sheet sized from the layout viewport are a page the keyboard can pan (`viewport.ts`).
import { follow, settle } from "./viewport";
// The address's two rules: which screen an address is, and what a press on it does to history (ADR-0181). Pure, and
// imported by a test, so this is the one file whose imports carry their extension (see `screens.ts`).
import { navigationOf, screenFor } from "./screens";
// The repair session's opening-message rule: one send-once message per idle terminal, retained while starting or
// running or the socket refuses it, and dropped when the session leaves the live states.
import { deliverRepairMessage } from "./repair";

type Health = {
  name: string;
  version: string;
  uptime_s: number;
  // What this machine calls itself: the `machine_name` config key, `local` for a machine that has no name of its
  // own. The sessions list does not draw it (ADR-0219); health still answers it for callers that name the machine.
  machine_name: string;
  // Whether this machine is refusing new work while it waits for its turns and a restart. A session's screen draws
  // it above the box.
  draining: boolean;
};

type ErrorEnvelope = {
  code: string;
  message: string;
};

// The four provisioning steps, in order (ADR-0015). A step report (`from === to`) names the one now running; the row
// does not draw them any more, so the frame's `step` is read and dropped.
type Step = "worktree" | "network" | "container" | "pi";

// One list element: the columns this screen renders out of the row.
type Session = {
  id: string;
  project: string;
  model: string;
  status: SessionState;
  status_reason: string | null;
  // The pinned download a failed build could not reach — `pi` or `cross_toolchain` — and `null` for every failure the
  // machine's classification does not name. A create answers 202 before its image is built, so this is the only thing
  // on the row that tells a host that was away from an image that is broken (ADR-0111); the sentence beside it names
  // the host and is drawn as the box's detail.
  //
  // **Optional, because the key is this release's.** A row written by a release before the class carries no
  // `status_fetch` at all; `undefined` there means "no class" exactly as `null` does, which is what `paneText`'s rule
  // says and why every read site normalises with `?? null`.
  status_fetch?: string | null;
  // Logical device names that could not be attached when this session was created, in requested order; `null` when
  // none failed. Optional because a row from a release before the column carries no key; `deviceNoticeText` treats
  // absent, `null`, and empty alike.
  device_notice?: string[] | null;
  last_active_at: number;
  // When the state became `stopped`, and `null` in every other state (ADR-0016's one writer keeps the two in step).
  // The row does not draw it — the design's row is one line — and a session's screen knows the state without it; it is
  // here because the row is the API's row and a screen that counts the window down again would read it.
  stopped_at: number | null;
};

// One session's row as the session screen reads it: the same columns, of which the list draws four.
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

// The one sentence both sheets show when the browser has no CSPRNG to make an idempotency key with: a dead button
// explains nothing, so say which failure it is.
function keyFailure(failure: unknown): string {
  return `this page cannot make a key: ${String(failure)}`;
}

// The list's body: the rows and the machine settings the screen starts from (ADR-0017).
type SessionList = {
  sessions: Session[];
  network_default: boolean;
  // The machine's stopped-session window in days. No screen draws it (ADR-0160): the countdown was the four-line row's,
  // and the daily job that holds a stopped session to the window is the machine's.
  stopped_ttl_days: number;
  // The providers this machine has a key for, in the provider table's order, and which id is the table's first row.
  // Ids only, never a value: a key never leaves the machine it is stored on (ADR-0093).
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

// A response or the ADR-0008 envelope that refused it, so one path renders either.
type Answer<T> =
  | { ok: true; value: T }
  | { ok: false; code: string; message: string };

// The app shell's one node, and the only element every render starts from.
const app = document.querySelector<HTMLElement>("#app");
// Final dictated text reaches the terminal as the same bytes typing produces.
const textEncoder = new TextEncoder();

// The open stream per row, and every open stream: a row that leaves a live state lets go of its
// own, and the window closing lets go of them all.
const rowSources = new WeakMap<HTMLLIElement, EventSource>();
const openSources = new Set<EventSource>();

// The open pane sockets, for the same reason: a session's pane is one connection, and a page that navigated away
// should not leave the machine counting a reader nobody is looking at (ADR-0141's sweep asks that count).
const openSockets = new Set<WebSocket>();

// What the drawn screen left running, and the one call that undoes it: the session screen's two gestures and its
// resume. `draw` makes it the drawn screen's and `leaveScreen` runs it once, so nothing a screen installs outlives the
// screen — which is what a reload used to do for free (ADR-0181). A screen that leaves nothing running leaves `null`.
let live: (() => void) | null = null;

// Let the drawn screen go, before the next one is read: its streams and its pane sockets, whose count the machine reads
// (ADR-0141's sweep), the dialogs it left open over the page, and then whatever the screen itself added. One function,
// because these are one order.
function leaveScreen(): void {
  for (const source of openSources) {
    source.close();
  }
  openSources.clear();
  for (const socket of openSockets) {
    socket.close();
  }
  openSockets.clear();
  // A sheet is `document.body`'s and only its own `close` handler removes it, so a swap would leave it open over the
  // screen that replaced it — where a load used to take it with the document (ADR-0181). Every open dialog goes: the
  // three sheets and the per-showing device-notice dialog remove themselves on that event, and the resume-failure
  // dialog is one element for the page's whole life (ADR-0154), so it is closed and kept.
  for (const dialog of Array.from(document.querySelectorAll<HTMLDialogElement>("dialog[open]"))) {
    dialog.close();
  }
  const leave = live;
  live = null;
  leave?.();
}

// Which draw the page belongs to (ADR-0181's consequences). Every draw takes the next number before it reads and
// compares it after, so a read a later press overtook installs nothing and pushes nothing: two presses in one read's
// window end with `#app` and the address describing the one that finished, and the press that lost is never in the
// document — so its disposer is not left orphaned either.
let generation = 0;

/** Take the page for one draw, and answer the number it now owns. */
function takePage(): number {
  generation += 1;
  return generation;
}

/** Whether `mine` is still the draw the page belongs to: a later press, or a back press, takes it away. */
function ownsPage(mine: number): boolean {
  return mine === generation;
}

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

// One labelled control. `HTMLElement` rather than `HTMLInputElement`: the sheets' pickers are `<select>`s, and a
// helper that only took an input would have had the picker drawn outside its own label.
function field(label: string, input: HTMLElement): HTMLLabelElement {
  const element = make("label", "field");
  element.append(make("span", "field-name", label), input);
  return element;
}

// The two things a sheet owes the page when it closes: its node goes, and the browser's own scroll to keep the sheet's
// field above the keyboard goes with it — a page left scrolled is a shell drawn off the top of the screen with the
// browser's answer to a scroll still on it (`viewport.ts`'s `settle`). One function rather than two lines in each
// sheet's `close`, so a sheet added later cannot keep the scroll and forget to give it back.
function dismissOnClose(dialog: HTMLDialogElement): void {
  dialog.addEventListener("close", () => {
    dialog.remove();
    settle();
  });
}

// ---- the icons ---------------------------------------------------------------------------------
//
// One `<svg>` per glyph, drawn here rather than fetched: the app ships no icon set, a set is a dependency, and a
// dependency is a rebuild of the project image that this app's sessions run in. Every glyph takes `currentColor`,
// which is what lets one of them sit on the navy, in the muted ink and on the primary button without a second copy.

const ns = "http://www.w3.org/2000/svg";

type Glyph = {
  /** The viewBox's own box. */
  box: string;
  /** One path's `d`: every glyph here is a single path. */
  d: string;
  /** The stroke's width, in the viewBox's units. */
  stroke: number;
  /** Filled rather than stroked, for a glyph whose shape is a silhouette. */
  filled?: boolean;
};

function glyphOf(shape: Glyph, width: number, height: number): SVGSVGElement {
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", shape.box);
  svg.setAttribute("width", String(width));
  svg.setAttribute("height", String(height));
  svg.setAttribute("aria-hidden", "true");
  if (shape.filled === true) {
    svg.setAttribute("fill", "currentColor");
  } else {
    svg.setAttribute("fill", "none");
    svg.setAttribute("stroke", "currentColor");
    svg.setAttribute("stroke-width", String(shape.stroke));
    svg.setAttribute("stroke-linecap", "round");
    svg.setAttribute("stroke-linejoin", "round");
  }
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", shape.d);
  svg.append(path);
  return svg;
}

const GEAR: Glyph = {
  box: "0 0 24 24",
  stroke: 1.8,
  d:
    "M12 15.2a3.2 3.2 0 1 0 0-6.4 3.2 3.2 0 0 0 0 6.4Z" +
    "M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z",
};

const TRASH: Glyph = {
  box: "0 0 16 16",
  stroke: 1.4,
  d:
    "M3 4.5h10M6.5 4.5V3a.5.5 0 0 1 .5-.5h2a.5.5 0 0 1 .5.5v1.5M4.5 4.5l.6 8.2a.5.5 0 0 0 .5.3h5.8a.5.5 0 0 0 .5-.3l.6-8.2M6.8 7.2v3.6M9.2 7.2v3.6",
};

const FOLDER_PLUS: Glyph = {
  box: "0 0 24 24",
  stroke: 1.8,
  d: "M21 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2ZM12 11v6M9 14h6",
};

const PUZZLE: Glyph = {
  box: "0 0 24 24",
  stroke: 1.7,
  d:
    "M19.44 7.85c-.05.32.06.65.29.88l1.57 1.57c.47.47.7 1.09.7 1.7s-.23 1.24-.7 1.71l-1.61 1.61a.98.98 0 0 1-.84.27c-.47-.07-.8-.48-.97-.92a2.5 2.5 0 1 0-3.21 3.21c.45.17.86.5.93.97a.98.98 0 0 1-.28.84l-1.61 1.61a2.4 2.4 0 0 1-1.7.7 2.4 2.4 0 0 1-1.71-.7l-1.57-1.57a1.03 1.03 0 0 0-.87-.29c-.5.07-.85.5-1.03.97a2.5 2.5 0 1 1-3.23-3.24c.46-.18.89-.53.96-1.02a1.03 1.03 0 0 0-.29-.88L2.7 13.7a2.4 2.4 0 0 1-.7-1.7c0-.62.23-1.24.7-1.71L4.23 8.77c.24-.24.58-.35.92-.3.51.08.87.53 1.07 1.01a2.5 2.5 0 1 0 3.26-3.26c-.48-.2-.93-.56-1.01-1.07-.05-.34.06-.68.3-.92L10.3 2.7a2.4 2.4 0 0 1 1.7-.7c.62 0 1.24.23 1.71.7l1.57 1.57c.23.23.55.34.87.29.5-.07.85-.5 1.03-.97a2.5 2.5 0 1 1 3.23 3.24c-.46.18-.89.53-.96 1.02Z",
};

const PLAY: Glyph = { box: "0 0 24 24", stroke: 1.8, d: "M6 3.8 20 12 6 20.2Z" };

// The Changes trigger's glyph: a branch being compared with its target, drawn inline as the app's other icons are.
const CHANGES: Glyph = {
  box: "0 0 24 24",
  stroke: 1.8,
  d:
    "M18 15a3 3 0 1 0 0 6 3 3 0 0 0 0-6ZM6 3a3 3 0 1 0 0 6 3 3 0 0 0 0-6Z" +
    "M13 6h3a2 2 0 0 1 2 2v7M11 18H8a2 2 0 0 1-2-2V9",
};

// The new-project sheet's press: the design's plus, drawn at 16.
const PLUS: Glyph = { box: "0 0 24 24", stroke: 1.8, d: "M12 4.5v15M4.5 12h15" };

// ---- the app bar -------------------------------------------------------------------------------

// Every screen but the session screen draws this: the mark and wordmark home, the version this machine runs, the
// inert running text while a Retrospective is active, and the gear whose one item opens the Retrospective screen
// (ADR-0211). The session screen draws nothing (ADR-0153) — it is the terminal.
//
// **The mark and the wordmark are one link home** (ADR-0161). The menu's document listeners are the bar's and are
// removed by `dispose()`, which every screen composes into its `live` disposer so swaps never accumulate them.
type AppBar = {
  element: HTMLElement;
  setRunning: (running: boolean) => void;
  dispose: () => void;
};

function appBar(health: Health, initialRunning: boolean): AppBar {
  const bar = make("header", "app-bar");

  const home = document.createElement("a");
  home.className = "brand-link";
  home.href = HOME_PATH;
  // A press on the bar of the screen it leads to is a noop rather than a second read of the list underneath it, and
  // the address the page is on is what says so (`navigationOf`).
  onPress(home, HOME_PATH);

  const brand = document.createElement("img");
  brand.className = "brand";
  brand.src = "/logo.png";
  brand.alt = "";
  brand.width = 36;
  brand.height = 36;

  const name = make("span", "brand-name", "Holosmith");
  home.append(brand, name);

  const version = make("span", "version", health.version);
  const runningText = retroRunningText(initialRunning);
  const running = make("span", "retro-running", runningText ?? "");
  running.hidden = runningText === null;

  const spacer = make("span", "app-bar-spacer");

  const gearWrap = make("div", "gear-wrap");
  const gear = make("button", "gear");
  gear.type = "button";
  gear.setAttribute("aria-label", MENU_LABEL);
  gear.setAttribute("aria-haspopup", "menu");
  gear.setAttribute("aria-expanded", "false");
  gear.setAttribute("aria-controls", "app-menu");
  gear.append(glyphOf(GEAR, 16, 16));

  const menu = make("div", "menu");
  menu.id = "app-menu";
  menu.setAttribute("role", "menu");
  menu.hidden = true;
  const item = document.createElement("a");
  item.className = "menu-item";
  item.href = RETRO_PATH;
  item.setAttribute("role", "menuitem");
  item.textContent = RETRO_MENU_LABEL;
  onPress(item, RETRO_PATH);
  const updateItem = make("button", "menu-item", UPDATE_MENU_LABEL);
  updateItem.type = "button";
  updateItem.id = "app-menu-update";
  updateItem.setAttribute("role", "menuitem");
  menu.append(item, updateItem);

  const close = (): void => {
    if (menu.hidden) {
      return;
    }
    menu.hidden = true;
    gear.setAttribute("aria-expanded", "false");
  };

  gear.addEventListener("click", (event) => {
    // The document's own listener closes the menu on the next click anywhere; a click on the gear is the one that
    // must not close what it just opened.
    event.stopPropagation();
    const opening = menu.hidden;
    menu.hidden = !opening;
    gear.setAttribute("aria-expanded", opening ? "true" : "false");
    // A keyboard opens the menu and lands on its first item; a thumb opens it and reads it.
    if (opening && event.detail === 0) {
      item.focus();
    }
  });
  gear.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") {
      return;
    }
    event.preventDefault();
    if (menu.hidden) {
      menu.hidden = false;
      gear.setAttribute("aria-expanded", "true");
    }
    item.focus();
  });
  item.addEventListener("click", close);
  updateItem.addEventListener("click", () => {
    close();
    openUpdateSheet();
  });

  const onDocumentClick = (): void => close();
  const onDocumentKeyDown = (event: KeyboardEvent): void => {
    if (event.key !== "Escape" || menu.hidden) {
      return;
    }
    close();
    gear.focus();
  };
  document.addEventListener("click", onDocumentClick);
  document.addEventListener("keydown", onDocumentKeyDown);

  gearWrap.append(gear, menu);
  bar.append(home, version, running, spacer, gearWrap);

  return {
    element: bar,
    setRunning: (next: boolean): void => {
      const text = retroRunningText(next);
      running.textContent = text ?? "";
      running.hidden = text === null;
    },
    dispose: (): void => {
      document.removeEventListener("click", onDocumentClick);
      document.removeEventListener("keydown", onDocumentKeyDown);
    },
  };
}

// ---- Retrospective status, polling and clipboard (ADR-0211) ------------------------------------

const RETRO_POLL_MS = 1500;

// The status answer, with the report list normalised so a malformed entry or a missing key cannot break a screen. A
// response without a boolean `running` is not a status answer at all.
async function fetchRetroStatus(): Promise<Answer<RetroStatus>> {
  const answer = await getJson<unknown>(retrospectPath());
  if (!answer.ok) {
    return answer;
  }
  const raw = answer.value;
  if (typeof raw !== "object" || raw === null) {
    return { ok: false, code: "unreachable", message: "the retrospective status answer was malformed" };
  }
  const data = raw as { running?: unknown; error?: unknown; reports?: unknown };
  if (typeof data.running !== "boolean") {
    return { ok: false, code: "unreachable", message: "the retrospective status answer was malformed" };
  }
  const reports: RetroReport[] = [];
  if (Array.isArray(data.reports)) {
    for (const entry of data.reports) {
      if (typeof entry !== "object" || entry === null) {
        continue;
      }
      const stamp = (entry as { stamp?: unknown }).stamp;
      const title = (entry as { title?: unknown }).title;
      if (typeof stamp === "string" && typeof title === "string") {
        reports.push({ stamp, title });
      }
    }
  }
  return {
    ok: true,
    value: {
      running: data.running,
      error: typeof data.error === "string" ? data.error : null,
      reports,
    },
  };
}

// One report's markdown, with the same envelope fallback as every other read: a 404 keeps the backend's own sentence.
async function fetchMarkdown(stamp: string): Promise<Answer<string>> {
  try {
    const response = await fetch(retrospectReportPath(stamp), {
      headers: { accept: "text/markdown" },
    });
    const text = await response.text();
    if (!response.ok) {
      const envelope = envelopeOf(text);
      return {
        ok: false,
        code: envelope?.code ?? "internal",
        message: envelope?.message ?? (text.trim() !== "" ? text.trim() : response.statusText),
      };
    }
    return { ok: true, value: text };
  } catch (error) {
    return { ok: false, code: "unreachable", message: String(error) };
  }
}

// One timeout chain, never `setInterval`: a tick cannot overlap the one before it, a dropped request retries while the
// run is still active, and the returned disposer makes any in-flight answer a no-op.
function startRetroPolling(
  initial: RetroStatus,
  onStatus: (status: RetroStatus) => void,
  onFailure: (message: string) => void,
): () => void {
  if (!initial.running) {
    return () => {};
  }
  let stopped = false;
  let inFlight = false;
  let timer: number | null = null;

  const schedule = (): void => {
    if (stopped) {
      return;
    }
    timer = window.setTimeout(() => {
      timer = null;
      void tick();
    }, RETRO_POLL_MS);
  };

  const tick = async (): Promise<void> => {
    if (stopped || inFlight) {
      return;
    }
    inFlight = true;
    const answer = await fetchRetroStatus();
    inFlight = false;
    if (stopped) {
      return;
    }
    if (answer.ok) {
      onStatus(answer.value);
      if (answer.value.running) {
        schedule();
      }
      return;
    }
    onFailure(sheetFailure(answer.code, answer.message));
    schedule();
  };

  schedule();
  return () => {
    stopped = true;
    if (timer !== null) {
      window.clearTimeout(timer);
      timer = null;
    }
  };
}

// Copy one finding's ticket text: the platform clipboard when it exists, and a hidden read-only textarea with
// `execCommand("copy")` when a plain-HTTP origin has no `navigator.clipboard` or refuses it.
async function copyToClipboard(text: string): Promise<boolean> {
  if (typeof navigator.clipboard?.writeText === "function") {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall through to the textarea path.
    }
  }
  const area = document.createElement("textarea");
  area.value = text;
  area.readOnly = true;
  area.setAttribute("aria-hidden", "true");
  area.style.position = "fixed";
  area.style.left = "-9999px";
  area.style.top = "0";
  area.style.opacity = "0";
  document.body.append(area);
  try {
    area.focus();
    area.select();
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    area.remove();
  }
}

function secondsNow(): number {
  return Math.floor(Date.now() / 1000);
}

// ---- one row -----------------------------------------------------------------------------------

// One session's card: the mark that tells it apart, the derived session name over the one mono line (project tag,
// state, last-active age), and the trash. The meta line's `title` carries the exact last-active timestamp.
//
// The button is the link's **sibling** and never its child — a button inside an `<a>` is invalid nesting and the tap
// would navigate — which is what keeps a mis-tap on the row a read rather than a delete.
function sessionRow(session: Session): HTMLLIElement {
  const row = make("li", "session");
  row.dataset.session = session.id;
  row.dataset.project = session.project;
  row.dataset.active = String(session.last_active_at);
  row.dataset.dot = String(dotIndex(session.id));

  const name = sessionName(session.id);
  const meta = make(
    "span",
    "session-meta",
    rowMeta(session.project, session.status, session.last_active_at, secondsNow()),
  );
  meta.title = lastActiveTitle(session.last_active_at);

  const head = document.createElement("a");
  head.className = "session-link";
  const address = sessionHref(session.id);
  head.href = address;
  onPress(head, address);

  const text = make("span", "session-text");
  text.append(make("span", "session-name", name), meta);
  head.append(make("span", "dot"), text);

  const remove = make("button", "session-delete");
  remove.type = "button";
  remove.title = DELETE_LABEL;
  remove.setAttribute("aria-label", deleteSessionLabel(name));
  remove.append(withRing(glyphOf(TRASH, 14, 15)));
  remove.hidden = session.status === "deleting";
  remove.addEventListener("click", () => {
    openDeleteSheet(row);
  });

  row.append(head, remove);
  syncStream(row, session.status);
  return row;
}

// The trash's ring: the design's 30-pixel box inside the button's 44-pixel tap area.
function withRing(icon: SVGSVGElement): HTMLElement {
  const ring = make("span", "delete-ring");
  ring.append(icon);
  return ring;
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
  if (id === undefined) {
    return;
  }
  const source = new EventSource(streamPath(id));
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

// Patch one row from one frame, in arrival order. A step report (`from === to`) names the step now running and
// changes nothing the row draws; a transition is the new state, and it is the row's one line that says it.
function applyStatus(row: HTMLLIElement, frame: StatusFrame): void {
  if (frame.from === frame.to) {
    return;
  }
  patchRowState(row, frame.to);
}

// What one row's state means, written into the nodes that carry it: the meta line and its exact timestamp, and the
// trash a `deleting` row does not offer. One function because a frame, a delete's 202 and a resume's 202 are answers
// about one row, and a second writer of the same nodes is the pair that drifts.
function patchRowState(row: HTMLLIElement, status: SessionState): void {
  row.dataset.active = row.dataset.active ?? String(secondsNow());
  const active = Number(row.dataset.active);
  const meta = row.querySelector<HTMLElement>(".session-meta");
  if (meta !== null) {
    // A frame carries no clock, so `last_active_at` is the row's last known one — except that a transition to a
    // parked state (a stop, an eviction, a failure) *is* the last activity, and the row says `now` for it.
    const at = status === "stopped" || status === "error" ? secondsNow() : active;
    row.dataset.active = String(at);
    meta.textContent = rowMeta(row.dataset.project ?? "", status, at, secondsNow());
    meta.title = lastActiveTitle(at);
  }
  // `deleting` has no way out of the transition table, so its row offers nothing to delete (ADR-0023): the same
  // write that says the row is being removed is what takes the button away.
  const remove = row.querySelector<HTMLElement>(".session-delete");
  if (remove !== null) {
    remove.hidden = status === "deleting";
  }
}

// ---- the sessions screen -----------------------------------------------------------------------

// What a screen hangs on to: the list it appends a created row to and the one place a sentence about the machine's own
// answer can be drawn (`say`), plus the refresh that re-evaluates its primary button.
type SessionsScreen = {
  element: HTMLElement;
  list: HTMLUListElement;
  addRow: (session: Session) => void;
  say: (text: string) => void;
  refresh: () => void;
  dispose: () => void;
};

// The screen: the app bar, the eyebrow, the list, and the bar pinned to the bottom.
//
// `$projects` is read when the button state is re-evaluated — at the known refresh points, and when the sheet opens:
// a create's own answer adds a row, and the next sheet should offer the project that row named. `left` is the
// screen's own latch, asked here rather than passed as a value because it changes once, after this screen was drawn.
//
// `$projectAdded` is the New project sheet's answer reaching that same list: a project created here has no sessions yet,
// so nothing on screen names it and the read `$projects` makes was taken before it existed — the name has to be handed
// back, or the create that made it cannot be used until the page is reloaded. The screen re-evaluates its `New session`
// button after handing the name back.
function sessionsScreen(
  health: Health,
  own: SessionList,
  $projects: () => string[],
  $projectAdded: (name: string) => void,
  left: () => boolean,
  retro: RetroStatus | null,
): SessionsScreen {
  const screen = make("div", "screen");
  const body = make("div", "body");
  const list = make("ul", "session-list");
  list.id = "session-list";
  body.append(list);
  const top = appBar(health, retro?.running ?? false);
  screen.append(top.element, make("p", "eyebrow", "Sessions"), body);
  // A status read that failed is non-fatal here: the list still draws, the running text stays hidden and no poll
  // starts. Once running, a dropped poll is retried by the poller at the same interval.
  const stopPoll =
    retro === null
      ? () => {}
      : startRetroPolling(
          retro,
          (status) => top.setRunning(status.running),
          () => {},
        );

  const say = (text: string): void => {
    const existing = body.querySelector<HTMLElement>(".notice");
    const notice = existing ?? make("p", "notice");
    notice.textContent = text;
    if (existing === null) {
      body.append(notice);
    }
  };

  const bar = make("div", "bar");
  const actions = make("div", "bar-row");
  const newProject = make("button", "button button-quiet");
  newProject.type = "button";
  newProject.append(glyphOf(FOLDER_PLUS, 16, 14), make("span", "", "New project"));
  newProject.addEventListener("click", () => {
    openProjectSheet((name) => {
      $projectAdded(name);
      refresh();
    });
  });
  const addMcp = make("button", "button button-quiet");
  addMcp.type = "button";
  addMcp.append(glyphOf(PUZZLE, 16, 15), make("span", "", "Add MCP"));
  actions.append(newProject, addMcp);

  const start = make("button", "button button-primary");
  start.type = "button";
  start.append(glyphOf(PLAY, 14, 16), make("span", "", "New session"));
  const refresh = (): void => {
    start.disabled = !canStartSession($projects());
  };
  start.addEventListener("click", () => {
    const projects = $projects();
    if (!canStartSession(projects)) {
      return;
    }
    openCreateSheet(own, projects, (session) => {
      addRow(session);
    });
  });
  refresh();
  bar.append(actions, start);
  screen.append(bar);

  // A create's 202 can land after the press that left this screen, and a row appended to a list nobody is looking at
  // opens an `EventSource` (`sessionRow` → `syncStream`) the machine counts (ADR-0181 D2). So this asks the same `left`
  // the screen's own reads answer behind — the sheet's `created` callback is the other late answer.
  const addRow = (session: Session): void => {
    if (left()) {
      return;
    }
    const existing = list.querySelector<HTMLElement>(`[data-session="${session.id}"]`);
    if (existing !== null) {
      return;
    }
    list.querySelector<HTMLElement>(".empty")?.remove();
    // Prepended because the machine lists newest activity first and a create is the newest.
    list.prepend(sessionRow(session));
  };

  return {
    element: screen,
    list,
    addRow,
    say,
    refresh,
    dispose: () => {
      stopPoll();
      top.dispose();
    },
  };
}

// The machine bar's other action, MCP, is scaffolding this build has no route behind: MCP is one machine-level key and
// no screen here sets one. It is drawn and inert, which is what the design asks for and what a reader of this file
// should know before wiring it up. `New project` is beside it and opens its own sheet, whose press is
// `POST /api/projects` — see `openProjectSheet`.

// ---- the new-session sheet ---------------------------------------------------------------------

// The design's one form, in a bottom sheet: the project, the model, the thinking level and the internet switch. A
// native `<dialog>`: `showModal()` brings the focus trap, Escape and the top layer with no dependency, and a tap on the
// backdrop is the way out without a Cancel button.
//
// There is one machine, so there is no target picker and no unreachable-machine branch: the create posts to this
// machine's own `/api/sessions`.
function openCreateSheet(
  own: SessionList,
  projects: string[],
  created: (session: Session) => void,
): void {
  const dialog = document.createElement("dialog");
  dialog.className = "sheet-dialog";
  dialog.id = "new-session";
  dialog.append(make("div", "sheet-handle"));

  const form = document.createElement("form");
  form.className = "sheet-body";

  const project = document.createElement("select");
  project.name = "project";
  for (const name of projectOptions(projects)) {
    const option = document.createElement("option");
    option.value = name;
    option.textContent = name;
    project.append(option);
  }

  const model = document.createElement("select");
  model.name = "model";
  for (const id of MODELS) {
    const option = document.createElement("option");
    option.value = id;
    option.textContent = id;
    model.append(option);
  }

  // The thinking level, as the design's three pills. Real radios under them: a keyboard gets arrow keys and one tab
  // stop out of the platform rather than out of a listener.
  //
  // The row is built here rather than by `field()` because a group is not one control: that helper wraps its control in
  // a `<label>`, a label may hold no other label, and its activation runs on the first labelable descendant — so a tap
  // on the word "Thinking" would check the first pill, which is `low`, and change the create's `thinking` under the
  // operator. A `<span>` names the group instead, and `aria-labelledby` is what tells a screen reader what it is.
  const thinking = make("div", "thinking");
  thinking.setAttribute("role", "group");
  thinking.setAttribute("aria-labelledby", "thinking-label");
  for (const level of THINKING_OPTIONS) {
    const choice = make("label", "");
    const radio = document.createElement("input");
    radio.type = "radio";
    radio.name = "thinking";
    radio.value = level.value;
    radio.checked = level.value === DEFAULT_THINKING;
    choice.append(radio, make("span", "", level.label));
    thinking.append(choice);
  }
  const thinkingName = make("span", "field-name", "Thinking");
  thinkingName.id = "thinking-label";
  const thinkingField = make("div", "field");
  thinkingField.append(thinkingName, thinking);

  const network = document.createElement("input");
  network.type = "checkbox";
  network.name = "network";
  network.checked = own.network_default;
  const internet = make("label", "check");
  internet.append(
    network,
    make("span", "check-name", "Internet access"),
    make("span", "check-hint", NETWORK_HINT),
  );

  const error = make("p", "error");
  error.hidden = true;

  const button = make("button", "button button-primary");
  button.type = "submit";
  button.append(glyphOf(PLAY, 14, 16), make("span", "", "Start session"));

  // The sheet's startability is the same `canStartSession` rule the sessions screen's button obeys, plus a selected
  // project: with no project options nothing can be posted.
  const startable = (): boolean => canStartSession(projects) && project.value !== "";
  button.disabled = !startable();

  form.append(
    make("h2", "sheet-title", NEW_SESSION_TITLE),
    field("Project", project),
    field("Model", model),
    thinkingField,
    internet,
    error,
    button,
  );
  dialog.append(form);

  // The key of the submission in flight or last refused. A retry has to repeat the same request, so a refusal keeps
  // the key; a 202 means the next press is a new intent, so it is dropped (ADR-0017).
  let pendingKey: string | null = null;

  const fail = (code: string, message: string): void => {
    // A project's refusal is a sentence about the repository and the operator reads it as one: the code in front of
    // it would be a word to act on and this is not one (`createFailure`).
    error.textContent = createFailure(code, message);
    error.hidden = false;
  };

  const submit = async (key: string): Promise<void> => {
    if (!startable()) {
      return;
    }
    button.disabled = true;
    error.hidden = true;
    const chosen = form.querySelector<HTMLInputElement>('input[name="thinking"]:checked');
    try {
      const response = await fetch(apiPath("sessions"), {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-holosmith-client": "1",
          "idempotency-key": key,
        },
        body: JSON.stringify({
          project: project.value,
          model: model.value,
          thinking: chosen?.value ?? DEFAULT_THINKING,
          network: network.checked,
        }),
      });
      if (!response.ok) {
        const envelope = (await response.json()) as ErrorEnvelope;
        fail(envelope.code, envelope.message);
        return;
      }
      const session = (await response.json()) as Session;
      // The row is on screen before its stream has said anything: the 202's row is `starting`, drawn by this page.
      created(session);
      pendingKey = null;
      dialog.close();
    } catch (failure) {
      fail("unreachable", String(failure));
    } finally {
      button.disabled = !startable();
    }
  };

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (button.disabled || !startable()) {
      return;
    }
    if (pendingKey === null) {
      try {
        pendingKey = newKey();
      } catch (failure) {
        fail("unreachable", keyFailure(failure));
        return;
      }
    }
    void submit(pendingKey);
  });

  dialog.addEventListener("click", (event) => {
    // A click whose target is the dialog itself is a click on the backdrop: the sheet's own box is a child.
    if (event.target === dialog) {
      dialog.close();
    }
  });
  dismissOnClose(dialog);

  // The sheet opens with the focus on itself: the first field would otherwise be ringed before the operator has typed
  // anything, and a dialog that takes focus is what a screen reader announces. `aria-label` is the name it announces,
  // because the title is a child rather than a label.
  dialog.tabIndex = -1;
  dialog.setAttribute("aria-label", NEW_SESSION_TITLE);
  document.body.append(dialog);
  dialog.showModal();
  dialog.focus();
}

// ---- the new-project sheet ---------------------------------------------------------------------

// The bar's other action, and the design's three frames: the sheet opens empty with the name focused, a typed name
// fills the address's own sentence, and a name the rule refuses is drawn red beside the field it is about.
//
// **The empty address is what the press sends**, and it is a request: `POST /api/projects {name}`, which makes
// `projects/<name>` an empty repository on `master` with its own committed `holosmith.toml` (ADR-0189). The name is
// asked against the one rule the sheet can answer for itself first — one path segment, because the project lands at
// `projects/<name>` — so the common mistake costs no round trip, and the machine's own answer replaces it in the same
// place, through `createFailure`'s list: a refusal from this route is a sentence about a project and not a code.
//
// **A name in the address field is answered here, without a request.** Cloning is a job with progress rather than a
// request that holds for as long as a clone takes, so a clone is `holosmith project add <url>` and this sheet says so in
// one sentence beside the field (ADR-0162). The address field stays as it is drawn: it is what the design has, and the
// sentence names it as the field to leave empty.
//
// A native `<dialog>` like the two sheets beside it, so the focus trap, Escape and a tap on the backdrop are the
// platform's. The difference is where the focus starts: the create sheet focuses itself, and this one focuses the name
// field, because the design's first frame is that field ringed with the keyboard up.
function openProjectSheet(created: (name: string) => void): void {
  const dialog = document.createElement("dialog");
  dialog.className = "sheet-dialog";
  dialog.id = "new-project";
  dialog.append(make("div", "sheet-handle"));

  const form = document.createElement("form");
  form.className = "sheet-body";

  // The name: the sheet's one required control, and the field the refusal belongs to. A `<div>` field with a `<label>`
  // naming the well, rather than `field()`'s wrapping label, because the refusal is a `<p>` and a `<p>` inside a
  // `<label>` is content the platform will not accept.
  const name = textWell("project", "project-name", PROJECT_NAME_PLACEHOLDER, "");
  const refusal = make("p", "refusal");
  refusal.id = "project-name-refusal";
  refusal.hidden = true;
  name.setAttribute("aria-describedby", refusal.id);

  const nameLabel = make("label", "field-name", "Project name");
  nameLabel.htmlFor = name.id;
  const nameField = make("div", "field");
  nameField.append(nameLabel, name, refusal);

  // The address: optional, so it is the only field with a pill beside its eyebrow, and in the mono face because a URL
  // is a machine fact. Both the pill and the sentence are the field's description rather than a second label: the
  // pill says the field may stay empty, and the sentence says where the clone lands — `<name>` until there is a name.
  const address = textWell("url", "project-url", GIT_URL_PLACEHOLDER, "well-address");
  const optional = make("span", "optional", "optional");
  optional.id = "project-url-optional";
  const hint = make("p", "field-note", cloneHint(""));
  hint.id = "project-url-hint";
  address.setAttribute("aria-describedby", `${optional.id} ${hint.id}`);

  const addressLabel = make("label", "field-name", "Git URL");
  addressLabel.htmlFor = address.id;
  const labelRow = make("div", "field-row");
  labelRow.append(addressLabel, optional);

  const addressField = make("div", "field");
  addressField.append(labelRow, address, hint);

  // The press, off until there is a name: the design draws it at half strength rather than hidden, because a button
  // that appears is a layout that moves under the thumb.
  const press = make("button", "button button-primary");
  press.type = "submit";
  press.disabled = true;
  press.append(glyphOf(PLUS, 16, 16), make("span", "", "Add project"));

  form.append(make("h2", "sheet-title", NEW_PROJECT_TITLE), nameField, addressField, press);
  dialog.append(form);

  // A refusal is about the name that was pressed, so typing again takes it away rather than leaving a red sentence
  // under a field the operator has already changed. Its text goes with it: `aria-describedby` names that node for the
  // field's whole life, and a hidden node still describes what it holds.
  const clear = (): void => {
    if (!refusal.hidden) {
      refusal.textContent = "";
      refusal.hidden = true;
      name.removeAttribute("aria-invalid");
    }
  };

  // The field's value **is** the name, untrimmed: it is what the route this press will call receives, and `" atlas"` is
  // a name `crates/holosmith-controller/src/projects/projects.rs` refuses, so trimming here would accept a string the machine never will.
  name.addEventListener("input", () => {
    press.disabled = name.value === "";
    hint.textContent = cloneHint(name.value);
    clear();
  });

  // One press at a time: a second while the first is in flight would be a second project, and the route answers 409 for
  // the one that lost. The press comes back with the refusal, or with nothing because the sheet closed.
  const create = async (wanted: string): Promise<void> => {
    press.disabled = true;
    try {
      const response = await fetch(apiPath("projects"), {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-holosmith-client": "1",
        },
        body: JSON.stringify({ name: wanted }),
      });
      if (!response.ok) {
        const envelope = (await response.json()) as ErrorEnvelope;
        // `createFailure`, the create sheet's own: a project's refusals are sentences and every other answer keeps its
        // code (`bad_project`, `project_exists`, `disk_floor`).
        refusal.textContent = createFailure(envelope.code, envelope.message);
        refusal.hidden = false;
        name.setAttribute("aria-invalid", "true");
        return;
      }
      // The name is handed back before the sheet closes: the project has no sessions yet, so nothing else on screen
      // names it and the next sheet offers it only because of this call.
      created(wanted);
      dialog.close();
    } catch (failure) {
      refusal.textContent = createFailure("unreachable", String(failure));
      refusal.hidden = false;
    } finally {
      press.disabled = name.value === "";
    }
  };

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (press.disabled) {
      return;
    }
    const text = projectNameRefusal(name.value);
    if (text !== null) {
      refusal.textContent = text;
      refusal.hidden = false;
      name.setAttribute("aria-invalid", "true");
      name.focus();
      return;
    }
    // The address field is the one thing this press cannot act on, and the sentence says where the clone happens
    // instead. The focus goes to that field, because emptying it is the next move.
    if (address.value.trim() !== "") {
      refusal.textContent = CLONE_NOT_AVAILABLE;
      refusal.hidden = false;
      address.focus();
      return;
    }
    void create(name.value);
  });

  dialog.addEventListener("click", (event) => {
    // A click whose target is the dialog itself is a click on the backdrop: the sheet's own box is a child.
    if (event.target === dialog) {
      dialog.close();
    }
  });
  dismissOnClose(dialog);

  dialog.tabIndex = -1;
  dialog.setAttribute("aria-label", NEW_PROJECT_TITLE);
  document.body.append(dialog);
  dialog.showModal();
  name.focus();
}

// One text control in the design's paper well: the class carries the shape, and the two attributes a phone's keyboard
// would otherwise capitalise or correct a directory name with are off, because a name is a machine fact too.
function textWell(name: string, id: string, placeholder: string, extra: string): HTMLInputElement {
  const input = document.createElement("input");
  input.type = "text";
  input.name = name;
  input.id = id;
  input.className = extra === "" ? "well" : `well ${extra}`;
  input.placeholder = placeholder;
  input.autocomplete = "off";
  input.spellcheck = false;
  input.setAttribute("autocapitalize", "none");
  input.setAttribute("autocorrect", "off");
  return input;
}

// ---- the Update sheet (ADR-0212, ADR-0216) ----------------------------------------------------

// The server's six-key report, checked defensively: a response without a string `status` is not a report, and every
// optional field becomes null unless it has the type the contract names. A newer updater's unknown status word is kept
// as a string; `updateStatusText` decides how it reads.
function normalizeUpdateReport(raw: unknown): UpdateReport | null {
  if (typeof raw !== "object" || raw === null) {
    return null;
  }
  const data = raw as Record<string, unknown>;
  if (typeof data.status !== "string") {
    return null;
  }
  return {
    status: data.status,
    commit: typeof data.commit === "string" ? data.commit : null,
    previous_commit: typeof data.previous_commit === "string" ? data.previous_commit : null,
    started_at:
      typeof data.started_at === "number" && Number.isFinite(data.started_at)
        ? data.started_at
        : null,
    finished_at:
      typeof data.finished_at === "number" && Number.isFinite(data.finished_at)
        ? data.finished_at
        : null,
    message: typeof data.message === "string" ? data.message : null,
  };
}

// The repair session's opening message, keyed by the session id its route answered. Memory only: a tab closed before
// the session goes idle loses its pending message, and a session that reaches a terminal state drops it.
const pendingRepairMessages = new Map<string, string>();

// A native `<dialog>` sheet opened from the app bar menu. The report and log are read on open and polled only while a
// run is known to be active; a controller restart during an update makes the polls fail without dropping the last
// report, and the timer keeps retrying until the restarted controller answers with the report from disk.
function openUpdateSheet(): void {
  const dialog = document.createElement("dialog");
  dialog.className = "sheet-dialog";
  dialog.id = "update-sheet";
  dialog.tabIndex = -1;
  dialog.setAttribute("aria-label", UPDATE_TITLE);

  const body = make("div", "sheet-body");
  const statusLine = make("p", "sheet-sentence update-status");
  statusLine.setAttribute("role", "status");
  const facts = make("div", "update-facts");
  const commitLine = make("p", "update-fact");
  commitLine.hidden = true;
  const previousLine = make("p", "update-fact");
  previousLine.hidden = true;
  facts.append(commitLine, previousLine);
  const messageLine = make("p", "sheet-sentence update-message");
  messageLine.hidden = true;
  const logBlock = make("pre", "update-log");
  logBlock.hidden = true;
  const errorLine = make("p", "notice update-error");
  errorLine.setAttribute("role", "status");
  errorLine.hidden = true;
  const button = make("button", "button button-primary", UPDATE_BUTTON_LABEL);
  button.type = "button";
  const repairButton = make("button", "button button-secondary", UPDATE_REPAIR_BUTTON_LABEL);
  repairButton.type = "button";
  repairButton.hidden = true;
  const closeButton = make("button", "button button-secondary", CLOSE_LABEL);
  closeButton.type = "button";
  closeButton.addEventListener("click", () => {
    dialog.close();
  });

  body.append(
    make("h2", "sheet-title", UPDATE_TITLE),
    statusLine,
    facts,
    messageLine,
    logBlock,
    errorLine,
    button,
    repairButton,
    closeButton,
  );
  dialog.append(make("div", "sheet-handle"), body);

  let report: UpdateReport | null = null;
  let logText = "";
  let waiting = false;
  let posting = false;
  let stopped = false;
  let inFlight = false;
  let timer: number | null = null;
  let errorText: string | null = null;
  let errorSource: "status" | "action" | null = null;
  let repairing = false;
  let repairKey: string | null = null;

  function render(): void {
    statusLine.textContent = updateStatusText(report, waiting);
    const commit = updateCommitLine(report);
    commitLine.textContent = commit ?? "";
    commitLine.hidden = commit === null;
    const previous = updatePreviousLine(report);
    previousLine.textContent = previous ?? "";
    previousLine.hidden = previous === null;
    const message = updateMessage(report);
    messageLine.textContent = message ?? "";
    messageLine.hidden = message === null;
    const tail = updateLogTail(logText);
    logBlock.textContent = tail;
    logBlock.hidden = tail === "";
    errorLine.textContent = errorText ?? "";
    errorLine.hidden = errorText === null;
    button.disabled = updateButtonDisabled(report, posting, waiting) || repairing;
    repairButton.hidden = !updateRepairVisible(report, waiting);
    repairButton.disabled = repairing || posting;
  }

  function clearTimer(): void {
    if (timer !== null) {
      window.clearTimeout(timer);
      timer = null;
    }
  }

  function schedule(): void {
    if (stopped || timer !== null || inFlight) {
      return;
    }
    timer = window.setTimeout(() => {
      timer = null;
      void refresh();
    }, UPDATE_POLL_MS);
  }

  async function refresh(): Promise<void> {
    if (stopped || inFlight) {
      return;
    }
    inFlight = true;
    let nextReport: UpdateReport | null = null;
    let statusFailure: string | null = null;
    const answer = await getJson<unknown>(updatePath());
    if (stopped) {
      inFlight = false;
      return;
    }
    if (answer.ok) {
      nextReport = normalizeUpdateReport(answer.value);
      if (nextReport === null) {
        statusFailure = sheetFailure("internal", "the update report answer was malformed");
      }
    } else {
      statusFailure = sheetFailure(answer.code, answer.message);
    }
    if (nextReport !== null) {
      report = nextReport;
      waiting = false;
      if (errorSource === "status") {
        errorText = null;
        errorSource = null;
      }
      try {
        const logResponse = await fetch(updateLogPath(), { headers: { accept: "text/plain" } });
        if (stopped) {
          inFlight = false;
          return;
        }
        if (logResponse.ok) {
          logText = await logResponse.text();
        } else {
          const text = await logResponse.text();
          if (logText === "") {
            statusFailure = refusalLine(logResponse.status, text);
          }
        }
      } catch (failure) {
        if (stopped) {
          inFlight = false;
          return;
        }
        if (logText === "") {
          statusFailure = sheetFailure("unreachable", String(failure));
        }
      }
    }
    inFlight = false;
    if (stopped) {
      return;
    }
    if (statusFailure !== null) {
      errorText = statusFailure;
      errorSource = "status";
    }
    render();
    if (updatePolling(report, waiting)) {
      schedule();
    }
  }

  async function startUpdate(): Promise<void> {
    if (button.disabled || posting) {
      return;
    }
    posting = true;
    waiting = false;
    errorText = null;
    errorSource = null;
    render();
    try {
      const response = await fetch(updatePath(), {
        method: "POST",
        headers: { accept: "application/json", ...JSON_HEADERS },
        body: "{}",
      });
      const text = await response.text();
      if (stopped) {
        return;
      }
      if (!response.ok) {
        const refusal = refusalEnvelope(response, text);
        errorText = sheetFailure(refusal.code, refusal.message);
        errorSource = "action";
        if (refusal.code === "update_running") {
          posting = false;
          await refresh();
          return;
        }
        return;
      }
      let parsed: unknown = null;
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = null;
      }
      const record =
        typeof parsed === "object" && parsed !== null
          ? (parsed as { started?: unknown })
          : null;
      if (record?.started === true) {
        waiting = true;
        report = null;
        logText = "";
        posting = false;
        render();
        await refresh();
        return;
      }
      errorText = sheetFailure("internal", "the update did not start");
      errorSource = "action";
    } catch (failure) {
      if (stopped) {
        return;
      }
      errorText = sheetFailure("unreachable", String(failure));
      errorSource = "action";
    } finally {
      if (!stopped) {
        posting = false;
        render();
        if (updatePolling(report, waiting)) {
          schedule();
        }
      }
    }
  }

  async function startRepair(): Promise<void> {
    if (repairing || posting || !updateRepairVisible(report, waiting)) {
      return;
    }
    repairing = true;
    errorText = null;
    errorSource = null;
    const snapshot = report;
    if (repairKey === null) {
      try {
        repairKey = newKey();
      } catch (failure) {
        repairing = false;
        errorText = sheetFailure("unreachable", keyFailure(failure));
        errorSource = "action";
        render();
        return;
      }
    }
    const key = repairKey;
    render();
    try {
      const response = await fetch(updateRepairPath(), {
        method: "POST",
        headers: { accept: "application/json", ...JSON_HEADERS, "idempotency-key": key },
        body: "{}",
      });
      if (!response.ok) {
        if (stopped) {
          return;
        }
        const text = await response.text();
        if (stopped) {
          return;
        }
        const refusal = refusalEnvelope(response, text);
        errorText = sheetFailure(refusal.code, refusal.message);
        errorSource = "action";
        if (refusal.code === "update_not_failed") {
          repairing = false;
          await refresh();
          return;
        }
        return;
      }
      // A 2xx means the session exists; a sheet closed while the answer was in flight still stages its opening message,
      // without touching the closed sheet or navigating.
      const text = await response.text();
      let parsed: unknown = null;
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = null;
      }
      const record =
        typeof parsed === "object" && parsed !== null
          ? (parsed as { id?: unknown })
          : null;
      const id =
        record !== null && typeof record.id === "string" ? record.id.trim() : "";
      if (id !== "") {
        pendingRepairMessages.set(id, updateRepairMessage(snapshot));
      }
      if (stopped) {
        return;
      }
      if (id === "") {
        errorText = sheetFailure("internal", "the repair session did not start");
        errorSource = "action";
        return;
      }
      repairKey = null;
      dialog.close();
      void navigate(sessionHref(id));
    } catch (failure) {
      if (stopped) {
        return;
      }
      errorText = sheetFailure("unreachable", String(failure));
      errorSource = "action";
    } finally {
      if (!stopped) {
        repairing = false;
        render();
      }
    }
  }

  button.addEventListener("click", () => {
    void startUpdate();
  });
  repairButton.addEventListener("click", () => {
    void startRepair();
  });
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog) {
      dialog.close();
    }
  });
  dialog.addEventListener("close", () => {
    stopped = true;
    clearTimer();
  });
  dismissOnClose(dialog);

  document.body.append(dialog);
  dialog.showModal();
  render();
  button.focus();
  void refresh();
}

// ---- the delete sheet --------------------------------------------------------------------------

// The delete sheet's two buttons, so the presses that send a request hand `sendDelete` the same set it disables.
type DeleteButtons = { yes: HTMLButtonElement; keep: HTMLButtonElement };

// One row's click: the design's confirmation, over a dimmed list. Nothing is requested until *Delete session*, and
// *Keep session*, Escape or a tap on the backdrop leave the session exactly as it was.
//
// **The second dialog is a read, not a guess.** *Delete session* asks `GET …/commits` first and keeps both buttons
// disabled until the answer lands, so a fast thumb cannot press past it; `unmerged > 0` — commits no existing local
// `main` or `master` holds — opens the second confirmation, and zero sends the request. There is no second
// confirmation for uncommitted work: the first sentence says the worktree goes and what it holds goes with it.
function openDeleteSheet(row: HTMLLIElement): void {
  const id = row.dataset.session;
  if (id === undefined) {
    return;
  }
  const name = sessionName(id);

  const dialog = document.createElement("dialog");
  dialog.className = "sheet-dialog";
  dialog.id = "delete-dialog";
  const actions = make("div", "sheet-body");

  const yes = make("button", "button button-danger");
  yes.type = "button";
  yes.append(glyphOf(TRASH, 15, 16), make("span", "", DELETE_LABEL));
  const keep = make("button", "button button-secondary");
  keep.type = "button";
  keep.textContent = KEEP_LABEL;
  const notice = make("p", "error");
  notice.hidden = true;

  actions.append(yes, keep);
  dialog.append(
    make("div", "sheet-handle"),
    make("h2", "sheet-title", DELETE_TITLE),
    make("p", "sheet-sentence", deleteQuestion(name)),
    actions,
    notice,
  );

  keep.addEventListener("click", () => {
    dialog.close();
  });
  yes.addEventListener("click", () => {
    void confirmDelete(row, id, { yes, keep }, notice, dialog);
  });
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog) {
      dialog.close();
    }
  });
  dismissOnClose(dialog);

  document.body.append(dialog);
  dialog.showModal();
  keep.focus();
}

// The first sheet's press: one cheap read, then either the second dialog or the request.
//
// *Delete session* stays disabled from the press to the answer, which is what makes the second dialog unskippable.
// A read that fails is not a refusal and not a reason to keep a session: it answers zero, the log says why, and the
// delete goes — a repository the machine cannot read is one of the things a delete must not be blocked by.
async function confirmDelete(
  row: HTMLLIElement,
  id: string,
  buttons: DeleteButtons,
  notice: HTMLElement,
  dialog: HTMLDialogElement,
): Promise<void> {
  buttons.yes.disabled = true;
  buttons.keep.disabled = true;
  notice.hidden = true;
  const counted = await getJson<{ ahead: number; unmerged: number }>(
    sessionActionPath(id, "commits"),
  );
  if (!counted.ok) {
    // The read's failure is the page's to report: a delete that cannot tell how many commits there are still
    // proceeds, and the sentence says the count is unknown rather than zero.
    notice.textContent = sheetFailure(counted.code, counted.message);
    notice.hidden = false;
  }
  buttons.yes.disabled = false;
  buttons.keep.disabled = false;
  const unmerged = counted.ok ? counted.value.unmerged : 0;
  if (unmerged > 0) {
    dialog.close();
    openCommitsSheet(row, id, unmerged);
    return;
  }
  await sendDelete(row, id, buttons, notice, dialog);
}

// The second confirmation: the session's commits no existing local `main` or `master` holds, and the two answers.
//
// A dialog of its own rather than a step inside the first, because the operator is being asked a different question —
// not "delete this session" but "delete these commits" — and two questions in one sheet is how the second one gets
// answered by a thumb that meant the first.
function openCommitsSheet(row: HTMLLIElement, id: string, unmerged: number): void {
  const dialog = document.createElement("dialog");
  dialog.className = "sheet-dialog";
  dialog.id = "delete-commits-dialog";
  const actions = make("div", "sheet-body");

  const yes = make("button", "button button-danger");
  yes.type = "button";
  yes.append(glyphOf(TRASH, 15, 16), make("span", "", DELETE_COMMITS_LABEL));
  const keep = make("button", "button button-secondary");
  keep.type = "button";
  keep.textContent = KEEP_LABEL;
  const notice = make("p", "error");
  notice.hidden = true;

  actions.append(yes, keep);
  dialog.append(
    make("div", "sheet-handle"),
    make("h2", "sheet-title", COMMITS_TITLE),
    make("p", "sheet-sentence", commitsQuestion(sessionName(id), unmerged)),
    actions,
    notice,
  );

  keep.addEventListener("click", () => {
    dialog.close();
  });
  yes.addEventListener("click", () => {
    void sendDelete(row, id, { yes, keep }, notice, dialog);
  });
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog) {
      dialog.close();
    }
  });
  dismissOnClose(dialog);

  document.body.append(dialog);
  dialog.showModal();
  keep.focus();
}

// One DELETE, with the two headers every mutating request carries (the guard reads the content type as well). The
// 202's body is the row; a refusal is ADR-0008's envelope, and its words are the sheet's notice. There is no query:
// a delete has nothing for a caller to say beyond "this one", and nothing that can refuse it for the work it takes.
async function sendDelete(
  row: HTMLLIElement,
  id: string,
  buttons: DeleteButtons,
  notice: HTMLElement,
  dialog: HTMLDialogElement,
): Promise<void> {
  for (const button of [buttons.yes, buttons.keep]) {
    button.disabled = true;
  }
  notice.hidden = true;
  try {
    const response = await fetch(sessionPath(id), {
      method: "DELETE",
      headers: { "content-type": "application/json", "x-holosmith-client": "1" },
    });
    const body = (await response.json()) as Partial<Session> & Partial<ErrorEnvelope>;
    if (!response.ok) {
      notice.textContent = sheetFailure(body.code ?? null, body.message ?? "the delete did not answer");
      notice.hidden = false;
      return;
    }
    // Accepted: the row is `deleting`, so its stream closes with the state (`deleting` is not live), its trash goes
    // with it, and the row says what a delete kept — its record, and nothing else. The list is **not** re-read — the
    // page holds no state of its own, and the next visit to the list is the honest way to see a finished teardown's
    // row gone.
    patchRowState(row, "deleting");
    syncStream(row, "deleting");
    showRowNotice(row, deletedNotice(sessionName(id)));
    dialog.close();
  } catch (failure) {
    notice.textContent = `unreachable: ${String(failure)}`;
    notice.hidden = false;
  } finally {
    for (const button of [buttons.yes, buttons.keep]) {
      button.disabled = false;
    }
  }
}

// A row's own sentence, under its facts: a delete's `deletedNotice`, and a resume's refusal.
// The row is the sentence's home because the row is what stays until the next read (ADR-0133 D4).
function showRowNotice(row: HTMLLIElement, text: string): void {
  const existing = row.querySelector<HTMLElement>(".row-notice");
  const notice = existing ?? make("p", "notice row-notice");
  if (existing === null) {
    row.append(notice);
  }
  notice.textContent = text;
  notice.hidden = false;
}

// ---- one session's stream ----------------------------------------------------------------------

// The nodes the stream writes into, bundled so its signature says what it needs: the one way a `session.status` frame
// reaches the screen, and the line that says the machine stopped answering.
//
// **The one kind it reads is `session.status`**, and there is no second: the log's `error` frame, whose one producer is
// the disk cap (ADR-0069), is answered by the `session.status` transition the same stop writes, and the sentence a
// screen shows for it is the box's — the row's `status_reason` (ADR-0149).
type StreamTarget = {
  // Every decoded `session.status` frame, transition or step report. The pane is not a reader: a terminal's state is
  // its bytes. A frame carries a state and its reason and **no build class** — that is the row's, and the screen reads
  // it for the one state that has one (see `showFrame`). A step report (`from === to`) is the screen's chance to read a
  // row-only column the frame does not carry (the device notice).
  onFrame: (frame: StatusFrame) => void;
  lost: HTMLElement;
};

// The session's stream: the machine's own frames, one connection per screen. The browser owns `Last-Event-ID` and
// resends the last seq it saw (ADR-0014), so a reconnect resumes after what is already on screen and the page needs
// no cursor of its own.
function openSessionStream(id: string, target: StreamTarget): void {
  const { onFrame, lost } = target;
  const source = new EventSource(streamPath(id));
  openSources.add(source);

  // A connection that fails is not a frame: `EventSource` dispatches a plain `Event` named `error` and retries on
  // its own, and a machine that went away leaves the record below as the last thing it sent.
  source.addEventListener("error", (event) => {
    if (!(event instanceof MessageEvent)) {
      lost.textContent = STREAM_LOST;
      lost.hidden = false;
    }
  });
  source.addEventListener("open", () => {
    lost.hidden = true;
  });

  source.addEventListener("session.status", (event) => {
    if (!(event instanceof MessageEvent)) {
      return;
    }
    const frame = parseStatusFrame(event.data as string);
    if (frame === null) {
      return;
    }
    // Every decoded frame reaches the screen, step reports included: the screen decides what each frame patches, and a
    // step report is its chance to read a row-only column the frame does not carry (the device notice). What a frame
    // does not carry is the failed build's class, and the screen fills that gap for a frame that lands in `error`
    // (`main.ts`'s `showFrame`, ADR-0176).
    onFrame(frame);
  });
}

// ---- the session's pane (ADR-0142) ------------------------------------------------------------

// The route's four endings, and each one is a sentence because each one leaves the screen in a different state
// (ADR-0138, ADR-0140).
const CLOSE_ENDED = 1000;
const CLOSE_REFUSED = 1003;
const CLOSE_FAILED = 1011;
const CLOSE_AGAIN = 1013;

// How many times a pane that fell behind reconnects by itself, and how long it waits. A reconnect starts the emulator
// over, because the replay is the session's whole record rather than a delta of it.
const PANE_RECONNECTS = 3;
const PANE_RECONNECT_MS = 1000;

const PANE_ENDED =
  "The session's terminal has ended, and the screen above is the record of everything it drew. A resume gives the session a terminal again.";
// **The two sentences that name the way back to a pane** — this one and `PANE_DROPPED` — say leaving and coming back
// rather than a reload: the pane is drawn from a fresh read when the session's row is pressed again, so the way back is
// the back swipe or the mark (the list) and then the row, and a home-screen launch has no reload button to name at all
// (ADR-0181 D1).
const PANE_BEHIND =
  "This pane could not keep up with the terminal's output. Leave this screen and come back to read the record again.";
const PANE_REFUSED =
  "The machine closed this pane: it received a message a pane does not send, which is this page's bug rather than anything the session did.";
const PANE_FAILED =
  "The machine could not write into the session's terminal, so it closed the pane. The session itself is untouched.";
const PANE_DROPPED =
  "The connection to the machine dropped, so the screen above is what arrived. Leave this screen and come back to connect again.";
const PANE_UNSERVED =
  "The machine opened no pane for this session: a session that never launched has no terminal, and a resume gives it one.";

// ---- the screen the page keeps (ADR-0180) ------------------------------------------------------
//
// A session's terminal is one emulator and one box for as long as the page holds them, because a terminal's state is
// not reconstructible from less than its bytes (ADR-0140): a pane thrown away with its screen is a pane whose whole
// record is replayed the next time somebody looks. The **socket** is not kept — `sweeper` never stops a session with an
// attached pane (ADR-0141), so a page that kept one would keep every session it ever visited awake, and that is a money
// rule rather than a UI one.

// One session's terminal as the page keeps it: the emulator, the box it draws in, and where its bytes go.
type KeptScreen = {
  /** The box the emulator draws in, and the same node for as long as this screen is kept: the library is given its
   * element once, and everything an operator can see — pi's own view, the cursor — is inside it. */
  box: HTMLElement;
  /** The emulator, which is the screen. */
  pane: Pane;
  /** The connection drawing into this screen now, or `null` while none is open. */
  connection: Connection | null;
  /** The grid the pane last reported. A connection that opens later repeats it, because it is the session's grid and
   * not the connection's (ADR-0139). */
  grid: Grid | null;
};

// What a connection owes the emulator it draws through: the bytes an operator typed (or a final dictation inserts),
// and the pane's grid on the session's terminal. `send` answers whether the socket took the bytes, which is what lets
// a dictation final tell a gone terminal from a sent insertion.
type Connection = {
  send(bytes: Uint8Array): boolean;
  report(): void;
};

// One per session id. **The map holds every session this page kept**: a press is a screen let go and another drawn
// rather than a page load, so a session visited twice finds its own emulator again, and what empties the map is the
// page's own end or a screen no return can reach (`dropScreen`). What the keeping buys is the three cases ADR-0180 is
// about: a state change that let the socket go, a `1013` reconnect, and a press away and back — each of which used to
// start a fresh emulator on the whole record.
const keptScreens = new Map<string, KeptScreen>();

// This session's screen, opened on first use and put into `into`: one emulator and one box for as long as the page
// keeps them, and the box re-parented into whichever screen asks for it.
//
// **The element goes into the page before the emulator is opened into it**, because the library measures a cell from
// the element's computed style: a cell measured in a detached node is a grid that is wrong until something refits.
//
// The pane's two listeners are installed here and not by a screen, because the emulator outlives every connection: a
// keystroke is sent on whatever socket is open now, and the grid a rotation produces is remembered so the next
// connection can report it. The two DOM listeners are here for the same reason — the element outlives every screen that
// borrows it — and a tap anywhere in the pane is a tap on the terminal, including the margins the DOM renderer's own
// selection layer does not cover.
function keepScreen(id: string, into: HTMLElement): KeptScreen {
  const kept = keptScreens.get(id);
  if (kept !== undefined) {
    into.append(kept.box);
    return kept;
  }
  const box = make("div", "box-screen");
  box.id = "box-screen";
  into.append(box);
  const screen: KeptScreen = { box, pane: openPane(box), connection: null, grid: null };
  screen.pane.onData((bytes) => screen.connection?.send(bytes));
  screen.pane.onResize((size) => {
    screen.grid = size;
    screen.connection?.report();
  });
  box.addEventListener("click", () => screen.pane.focus());
  onTouchScroll(box, (ticks) => screen.pane.wheel(ticks));
  keptScreens.set(id, screen);
  return screen;
}

// Let one session's terminal go: the emulator, the box and the bytes in it. Only where no screen can come back to it —
// `deleting` (`keepsScreen`), a handshake the machine refused, and the page's own unload — because finding it again is
// the whole point of keeping it. The box takes the two listeners `keepScreen` put on it with it, which is why no screen
// owns them and a screen that is merely swapped away releases none of them (ADR-0180).
function dropScreen(id: string): void {
  const kept = keptScreens.get(id);
  if (kept === undefined) {
    return;
  }
  keptScreens.delete(id);
  kept.box.remove();
  kept.pane.dispose();
}

// One screen's *connection*: the socket under a kept emulator, and the one thing a screen that stops drawing lets go of
// (ADR-0138, ADR-0180). The emulator is not this handle's — it is the page's — which is why there is no `pane()` here:
// nothing a screen does may dispose it.
type TerminalView = {
  close(): void;
};

// The seq a text message down names: `{"seq": n}` is the channel's only frame in that direction (ADR-0180). A message
// that is not it is ignored rather than acted on, because the frame names bytes this page has: a misread costs one
// chunk replayed when the connection opens again, and inventing a seq costs a screen that is quietly missing bytes.
function seqOf(text: string): number | null {
  try {
    const frame = JSON.parse(text) as { seq?: unknown };
    const seq = frame.seq;
    return typeof seq === "number" && Number.isInteger(seq) && seq >= 0 ? seq : null;
  } catch {
    return null;
  }
}

// What a pane tells the screen, in four channels because the screen answers each one differently.
type PaneNews = {
  says(sentence: string | null): void;
  ended(): void;
  refused(): void;
  opened(): void;
};

function openTerminal(id: string, kept: KeptScreen, news: PaneNews): TerminalView {
  // A pane's path is the route's (`sessionActionPath`) and the scheme is the page's: an `https` page cannot open a
  // `ws://` socket, so the origin's own scheme is the one that will be upgraded.
  const scheme = location.protocol === "https:" ? "wss:" : "ws:";
  const path = `${scheme}//${location.host}${sessionActionPath(id, "terminal")}`;

  let socket: WebSocket | null = null;
  // The reconnect a pane that fell behind waits on. It is this handle's to clear: a timer that outlived the screen
  // would open a terminal on a box the page has thrown away (ADR-0181). The grid is not held here — it is the kept
  // screen's, because a connection that opens later repeats it (ADR-0139, ADR-0180).
  let reconnect: number | null = null;
  let reconnects = 0;
  // Whether this pane ever reached an upgrade. A close without one is the machine refusing the pane, and a close after
  // one is a connection that dropped: two states, and one sentence each.
  let attached = false;
  // Whether this handle has let the connection go.
  let released = false;
  // The binary message whose seq frame has not arrived yet. The channel sends the bytes and *then* the seq that names
  // them, so the pair is held here until both are in hand and the emulator is given them together — which is what makes
  // its mark a seq whose bytes are drawn (ADR-0180).
  let unsequenced: Uint8Array | null = null;

  function say(text: string): void {
    news.says(text);
  }

  // The grid goes up whenever this pane knows one and has somewhere to send it: the report a pane makes before its
  // socket has opened is the one the socket's own `open` repeats.
  function report(): void {
    const grid = kept.grid;
    if (grid === null || socket === null || socket.readyState !== WebSocket.OPEN) {
      return;
    }
    socket.send(JSON.stringify({ cols: grid.cols, rows: grid.rows }));
  }

  function explain(event: CloseEvent): void {
    // A pane this screen has let go of is not an ending to explain.
    if (released) {
      return;
    }
    switch (event.code) {
      case CLOSE_ENDED:
        news.ended();
        return;
      case CLOSE_AGAIN:
        if (reconnects >= PANE_RECONNECTS) {
          say(PANE_BEHIND);
          return;
        }
        reconnects += 1;
        reconnect = window.setTimeout(() => {
          reconnect = null;
          connect();
        }, PANE_RECONNECT_MS);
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
        news.refused();
    }
  }

  function connect(): void {
    // A released pane draws nothing: a reconnect's timer can land after the box was given to a sentence.
    if (released) {
      return;
    }
    // **The emulator is not restarted.** A connection is the same screen asking for the rest of the record: the mark is
    // the last seq the emulator has drawn, so the route sends what came after it and nothing before it. The pane is
    // fitted first, because it is in a screen with a size again — this one, or a phone whose keyboard moved it.
    kept.pane.fit();
    const mark = kept.pane.mark();
    const connection = new WebSocket(mark === null ? path : `${path}?since=${mark}`);
    // The terminal's bytes are binary frames, and a `Blob` would have to be read asynchronously before it could be
    // drawn in the order it arrived: `arraybuffer` is the one setting that keeps a replay's pages in their order.
    connection.binaryType = "arraybuffer";
    socket = connection;
    unsequenced = null;
    openSockets.add(connection);
    connection.addEventListener("open", () => {
      attached = true;
      news.says(null);
      report();
      news.opened();
    });
    connection.addEventListener("message", (message) => {
      const data: unknown = message.data;
      if (released) {
        return;
      }
      if (typeof data === "string") {
        const seq = seqOf(data);
        if (seq !== null && unsequenced !== null) {
          kept.pane.write(unsequenced, seq);
          unsequenced = null;
        }
        return;
      }
      if (data instanceof ArrayBuffer) {
        unsequenced = new Uint8Array(data);
      }
    });
    connection.addEventListener("close", (event) => {
      openSockets.delete(connection);
      socket = null;
      unsequenced = null;
      explain(event);
    });
  }

  // The bytes an operator types go up whenever there is a socket that will take them, and the grid is repeated on an
  // `open` (see `report`): a keystroke typed before the upgrade finished belongs to the `open`, not to a send that would
  // throw.
  kept.connection = {
    send: (bytes) => {
      if (socket !== null && socket.readyState === WebSocket.OPEN) {
        try {
          socket.send(bytes);
          return true;
        } catch {
          return false;
        }
      }
      return false;
    },
    report,
  };
  connect();
  return {
    close: () => {
      // The connection goes and the emulator stays: the box, the bytes in it and the mark are the page's, and a screen
      // that kept none of them would replay the session's whole record the next time it was opened (ADR-0180).
      released = true;
      kept.connection = null;
      // And the reconnect it is waiting on, which is this handle's rather than the kept screen's: the emulator stays,
      // and a timer that fired after this screen let go would open a terminal nobody is drawing into (ADR-0181).
      if (reconnect !== null) {
        window.clearTimeout(reconnect);
        reconnect = null;
      }
      if (socket !== null) {
        openSockets.delete(socket);
        socket.close();
        socket = null;
      }
      unsequenced = null;
    },
  };
}

// ---- the Changes sheet (ADR-0067) --------------------------------------------------------------

// A section that draws itself from an answer and is patched by the one state callback the screen already has: it
// re-reads when the row's state changes (a turn ending is what moves a branch), it has three actions rather than one,
// and every sentence it shows is a rule in `copy.ts`, because `npm test` is the only gate that can see one. It owns
// the folded section and both triggers — the terminal-bar icon while a live terminal exists and the Box button
// otherwise — so `opened` has one writer (ADR-0220).
type ChangesSheet = {
  element: HTMLElement;
  triggers: { bar: HTMLButtonElement; box: HTMLButtonElement };
  update: (state: SessionState) => void;
  // A `session.status` transition happened, so the branch may have moved: re-read if the sheet is open.
  refresh: () => void;
};

// The headers every mutating request carries (the guards read the content type as well).
const JSON_HEADERS = { "content-type": "application/json", "x-holosmith-client": "1" };

// One error envelope, whichever shape a body carries: the standard `{ code, message }` at the top level and a
// nested `{ error: { code, message } }` both read the same way.
function envelopeFrom(value: unknown): ErrorEnvelope | null {
  if (typeof value !== "object" || value === null) {
    return null;
  }
  const body = value as { code?: unknown; message?: unknown; error?: unknown };
  if (typeof body.code === "string" && typeof body.message === "string") {
    return { code: body.code, message: body.message };
  }
  if (typeof body.error === "object" && body.error !== null) {
    const nested = body.error as { code?: unknown; message?: unknown };
    if (typeof nested.code === "string" && typeof nested.message === "string") {
      return { code: nested.code, message: nested.message };
    }
  }
  return null;
}

// A refusal read from a body that may not be JSON at all — the diff route answers `text/plain` when it answers.
function envelopeOf(text: string): ErrorEnvelope | null {
  try {
    return envelopeFrom(JSON.parse(text));
  } catch {
    return null;
  }
}

// One refused action response: its envelope when the body carries one, else `internal` with the body's plain text,
// or the status line when the body is empty.
function refusalEnvelope(response: Response, text: string): ErrorEnvelope {
  const envelope = envelopeOf(text);
  return (
    envelope ?? {
      code: "internal",
      message: text.trim() !== "" ? text.trim() : response.statusText,
    }
  );
}

// One refusal as the notice area renders it, whichever shape the body has: an envelope, or the plain text a route
// that failed before it could answer JSON left behind.
function refusalLine(status: number, text: string): string {
  const envelope = envelopeOf(text);
  return envelope === null ? sheetFailure(String(status), text) : sheetFailure(envelope.code, envelope.message);
}

function changesSection(id: string, initial: SessionState): ChangesSheet {
  const section = make("section", "changes");
  section.id = "changes";
  section.hidden = true;

  const barToggle = make("button", "changes-bar-toggle");
  barToggle.type = "button";
  barToggle.id = "changes-bar-toggle";
  barToggle.setAttribute("aria-label", CHANGES_LABEL);
  barToggle.setAttribute("aria-expanded", "false");
  barToggle.setAttribute("aria-controls", "changes-body");
  barToggle.append(glyphOf(CHANGES, 22, 22));

  const boxToggle = make("button", "box-changes", CHANGES_LABEL);
  boxToggle.type = "button";
  boxToggle.id = "changes-box-toggle";
  boxToggle.setAttribute("aria-expanded", "false");
  boxToggle.setAttribute("aria-controls", "changes-body");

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

  // Merge controls sit above the file list and diff so landing a branch needs no scrolling to the bottom (ADR-0220).
  body.append(notice, counts, warning, actions, conflict, files, diff, publish);
  section.append(body);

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
    const said = conflictMessage ?? (answer.mergeable === false ? answer.mergeable_reason : null);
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
      const response = await fetch(diffPath(id, path), { headers: { accept: "text/plain" } });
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
    const answer = await getJson<Changes>(sessionActionPath(id, "changes"));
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

  // The merge, with its own `fetch`: rule 6's 60 seconds is the server's bound, and a blanket timeout on the shared
  // helper would cut a request the server is honestly slow about (ADR-0065 D8, ADR-0066 D12).
  const sendMerge = async (): Promise<void> => {
    busy = true;
    clearNotice();
    render();
    try {
      const response = await fetch(sessionActionPath(id, "merge"), {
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
        // A refusal is also news about the branch: re-read so the disabled reason converges on what the refusal named
        // rather than staying a button that would refuse again.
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
      const response = await fetch(sessionActionPath(id, "publish"), {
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

  const setOpened = (next: boolean): void => {
    opened = next;
    section.hidden = !opened;
    body.hidden = !opened;
    const expanded = opened ? "true" : "false";
    barToggle.setAttribute("aria-expanded", expanded);
    boxToggle.setAttribute("aria-expanded", expanded);
    if (opened) {
      clearNotice();
      void load();
    }
  };
  const flip = (): void => {
    setOpened(!opened);
  };
  barToggle.addEventListener("click", flip);
  boxToggle.addEventListener("click", flip);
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

  setOpened(false);
  render();
  return {
    element: section,
    triggers: { bar: barToggle, box: boxToggle },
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

// ---- the resume failure an entry answers with (ADR-0154) ---------------------------------------

// A `<dialog>` and not the box's `boxNotice`: that sentence is the answer to a press the operator just made, and this
// one is the answer to having opened the screen — the session is not back, and the whole of what this entry produced
// is the reason.
type ResumeDialogParts = {
  sentence: HTMLElement;
  detail: HTMLElement;
  close: HTMLButtonElement;
};

const RESUME_DIALOG_ID = "resume-dialog";

// The parts looked up rather than captured, for the delete sheet's reason: the element outlives every open.
function resumeDialogParts(dialog: HTMLDialogElement): ResumeDialogParts | null {
  const sentence = dialog.querySelector<HTMLElement>(".question");
  const detail = dialog.querySelector<HTMLElement>(".resume-detail");
  const close = dialog.querySelector<HTMLButtonElement>(".resume-close");
  if (sentence === null || detail === null || close === null) {
    return null;
  }
  return { sentence, detail, close };
}

// The element once, then the same one every time: a session's screen is drawn once per address, but the dialog lives
// in the document and a second entry — a reload, or another session — resets its words rather than appending a
// second box.
function resumeFailureDialog(): HTMLDialogElement {
  const existing = document.getElementById(RESUME_DIALOG_ID);
  if (existing !== null) {
    return existing as HTMLDialogElement;
  }
  const dialog = document.createElement("dialog");
  dialog.id = RESUME_DIALOG_ID;
  dialog.className = "sheet-dialog";

  const sentence = make("p", "sheet-title");
  // The machine's own words — a refusal's `code: message`, and the row's whole `status_reason` — in a `pre-wrap`
  // block, because an exit classifier's tail is several lines and a paragraph would fold them into one.
  const detail = make("pre", "box-detail resume-detail");
  const close = make("button", "button button-secondary resume-close", CLOSE_LABEL);
  close.type = "button";
  dialog.append(make("div", "sheet-handle"), sentence, detail, close);

  close.addEventListener("click", () => {
    dialog.close();
  });
  // The box stays in the document rather than being removed with the sheet it is (`resumeFailureDialog` answers the
  // same node every time), so it is `settle` alone that closing owes the page.
  dialog.addEventListener("close", () => {
    settle();
  });
  document.body.append(dialog);
  return dialog;
}

// One failure, in the one dialog. Every open writes both halves, so nothing the previous entry said survives into
// this one: `detail` is hidden when the machine gave no words at all.
function showResumeFailure(text: ResumeFailure): void {
  const dialog = resumeFailureDialog();
  const parts = resumeDialogParts(dialog);
  if (parts === null) {
    return;
  }
  parts.sentence.textContent = text.sentence;
  parts.detail.textContent = text.detail ?? "";
  parts.detail.hidden = text.detail === null;
  if (!dialog.open) {
    dialog.showModal();
  }
  parts.close.focus();
}

// ---- the device-attachment notice ----------------------------------------------------------------

// A device notice's acknowledgement: the empty-body `POST /api/sessions/{id}/device-notice/ack` with the two headers
// every mutating request carries. The route answers `204 No Content`; a lost answer leaves the row unacknowledged,
// which is what a later read sees again. Nothing on the screen waits for or reports it.
function ackDeviceNotice(id: string): void {
  void fetch(deviceNoticeAckPath(id), { method: "POST", headers: JSON_HEADERS }).catch(() => {});
}

// The device-attachment notice: one native `<dialog>` per showing, tied to the drawn session screen through its
// close handler. Only Okay, Escape (`cancel`), and a backdrop click acknowledge; a programmatic close (error, screen
// leave) removes the dialog without acknowledging, so the notice survives a reload/navigation until explicitly
// dismissed.
function openDeviceNotice(id: string, sentence: string): HTMLDialogElement {
  const dialog = document.createElement("dialog");
  dialog.className = "sheet-dialog";
  dialog.id = "device-notice-dialog";
  const message = make("p", "sheet-title", sentence);
  message.id = "device-notice-sentence";
  dialog.setAttribute("aria-labelledby", message.id);
  const okay = make("button", "button button-primary", DEVICE_NOTICE_OK_LABEL);
  okay.type = "button";

  let dismissed = false;
  const dismiss = (): void => {
    if (dismissed) {
      return;
    }
    dismissed = true;
    dialog.close();
    ackDeviceNotice(id);
  };

  okay.addEventListener("click", dismiss);
  dialog.addEventListener("click", (event) => {
    // A click whose target is the dialog itself is a click on the backdrop: the sheet's own box is a child.
    if (event.target === dialog) {
      dismiss();
    }
  });
  dialog.addEventListener("cancel", (event) => {
    event.preventDefault();
    dismiss();
  });
  dismissOnClose(dialog);

  const body = make("div", "sheet-body");
  body.append(message, okay);
  dialog.append(make("div", "sheet-handle"), body);
  document.body.append(dialog);
  dialog.showModal();
  okay.focus();
  return dialog;
}

// ---- one resume, and the page's only spelling of it ---------------------------------------------

// One resume: the empty-body `POST /api/sessions/{id}/resume` ADR-0022 describes, with the two headers every mutating
// request carries.
//
// A refusal carries the machine's words rather than one composed sentence — the entry's dialog prints them beside the
// reason, and a retry needs the status the sentence does not carry. No answer at all is `code`/`status` `null` with
// the transport's own sentence, which is the one failure a retry can fix.
type ResumeAnswer =
  | { ok: true; session: Partial<Session> }
  | { ok: false; code: string | null; message: string; status: number | null };

async function postResume(id: string): Promise<ResumeAnswer> {
  try {
    const response = await fetch(sessionActionPath(id, "resume"), {
      method: "POST",
      headers: { "content-type": "application/json", "x-holosmith-client": "1" },
    });
    const body = (await response.json()) as Partial<Session> & Partial<ErrorEnvelope>;
    if (!response.ok) {
      return {
        ok: false,
        code: body.code ?? null,
        message: body.message ?? "the resume did not answer",
        status: response.status,
      };
    }
    return { ok: true, session: body };
  } catch (failure) {
    return {
      ok: false,
      code: null,
      message: `unreachable: ${String(failure)}`,
      status: null,
    };
  }
}

// The session screen: the terminal, and the chrome the terminal does not draw. The box is drawn from the answer and
// then patched by `session.status`, so a reconnect has nothing to reconcile.
//
// **What is here, and what is not.** The Changes sheet, the box (the sentence a state earns, and the terminal or its
// record under it), and the dictation dock under the pane — the deliberate bottom chrome that reverses ADR-0149's
// empty bottom for dictation and no other helper button (no facts row is drawn above the pane either, ADR-0150).
// There is no app bar either: the screen is the terminal and fills the page, and the way back is a drag from the left
// edge (`swipe.ts`, ADR-0153). What is *not* here is a prompt box: typing happens in the terminal (ADR-0147).
//
// **Resume is here** (ADR-0145): a session with no terminal has a box whose sentence is the whole of what the screen
// can say about it, and an operator reading "a resume provisions it again" should not have to go back to the list to
// act on it.
function sessionScreen(
  health: Health,
  session: SessionDetail,
): (() => void) | null {
  if (app === null) {
    return null;
  }
  const name = sessionName(session.id);
  document.title = sessionDocumentTitle(name, session.project);
  // The connection's handle, filled in once the box is in the document (see `drawBox`), and the screen the page keeps
  // under it: an emulator that outlives this screen's connection, or this screen (ADR-0180).
  let view: TerminalView | null = null;
  let kept: KeptScreen | null = null;

  const lost = make("p", "notice");
  lost.id = "stream-lost";
  lost.textContent = STREAM_LOST;
  lost.hidden = true;

  const changes = changesSection(session.id, session.status);

  // The box, and it is one box (ADR-0145): the sentence a state earns at the top of it, and the screen the pane draws
  // in under that sentence.
  const terminal = make("div", "terminal-pane");
  terminal.id = "terminal";
  const boxHead = make("div", "box-head");
  boxHead.id = "box-head";
  const boxSentence = make("p", "box-sentence");
  const boxDetail = make("pre", "box-detail");
  const boxActions = make("div", "box-actions");
  const boxResume = make("button", "box-resume", RESUME_LABEL);
  boxResume.type = "button";
  boxResume.setAttribute("aria-label", resumeSessionLabel(name));
  boxResume.addEventListener("click", () => void resumeFromBox(boxResume));
  boxActions.append(boxResume, changes.triggers.box);
  // A refusal is the API's own sentence, where the operator pressed.
  const boxNotice = make("p", "error box-notice");
  boxNotice.hidden = true;
  boxHead.append(boxSentence, boxDetail, boxActions, boxNotice);
  // The box the pane draws in is the page's and not this screen's, so it is appended by `drawBox` when a state draws:
  // a screen that already has one finds the emulator it left, and a state with nothing to draw leaves the box out.
  terminal.append(boxHead);

  // The line a pane's own sentences are written on, a sibling of the box and not a part of it, and **above** it rather
  // than under it: a close code is about the connection, and the box's header is about the session's state (ADR-0149).
  const terminalNotice = make("p", "notice");
  terminalNotice.id = "terminal-notice";
  terminalNotice.hidden = true;

  // The machine's own state, drawn from the health answer under the session's facts: a machine draining for a restart
  // is about to stop this session under the operator and bring it back afterwards.
  const drain = make("p", "notice");
  drain.id = "drain";
  drain.hidden = true;

  // The state the screen is showing, so the box and the pane's notice can ask what the current state says without the
  // frame's own copy of it. One value, written by `showState`. `fetch` is the row's failed-build class, which a frame
  // does not carry (a frame is a state change, and the class is a fact about one failure): `showFrame` reads the row for
  // a failure and hands the class on with it, and every other state clears it. `?? null` because the key is this
  // release's — a row from an earlier release carries no `status_fetch` at all.
  const shown: { status: SessionState; reason: string | null; fetch: string | null } = {
    status: session.status,
    reason: session.status_reason,
    fetch: session.status_fetch ?? null,
  };

  // Whether the notice holds a sentence the *state* owns: `PANE_ENDED` or `PANE_UNSERVED`, each written only where
  // the rule's sentence for the current state is `null`. A state that arrives with a sentence of its own says the same
  // fact better in the box's head, so `drawBox` takes the notice back when it sees this latch set.
  let noticeEnded = false;

  // Whether the address has moved on. A frame or a request's answer can land after it did, and neither may open a
  // terminal on a box the page has thrown away or ask a machine a second time about a screen nobody is looking at.
  let gone = false;

  // One device notice per screen: whether it has been shown/suppressed (so later row reads cannot reopen it), whether
  // a still-starting session can gain one (written during the container provisioning step), and the one dialog this
  // screen opened.
  let noticeHandled = session.status === "error";
  let watchingNotice = session.status === "starting";
  let noticeDialog: HTMLDialogElement | null = null;

  function suppressDeviceNotice(): void {
    noticeHandled = true;
    watchingNotice = false;
    if (noticeDialog !== null && noticeDialog.open) {
      noticeDialog.close();
    }
    noticeDialog = null;
  }

  function showDeviceNoticeFor(row: { status: SessionState; device_notice?: string[] | null }): void {
    if (gone || noticeHandled) {
      return;
    }
    if (row.status === "error" || shown.status === "error") {
      suppressDeviceNotice();
      return;
    }
    const sentence = deviceNoticeText(row.device_notice);
    if (sentence === null) {
      return;
    }
    noticeHandled = true;
    watchingNotice = false;
    noticeDialog = openDeviceNotice(session.id, sentence);
  }

  function refreshDeviceNotice(): void {
    if (gone || noticeHandled || shown.status === "error") {
      return;
    }
    void getJson<SessionDetail>(sessionPath(session.id)).then((answer) => {
      if (!answer.ok || gone || noticeHandled || shown.status === "error") {
        return;
      }
      showDeviceNoticeFor(answer.value);
    });
  }

  // Final dictation reaches the terminal through the same WebSocket bytes as typing, with no newline appended. The
  // controller only calls this with a sanitized final, and only while the session is live; a missing connection or a
  // closed socket answers false so the controller reports the terminal-gone notice.
  function insertDictationText(text: string): boolean {
    if (gone || !dictationBarVisible(shown.status)) {
      return false;
    }
    const connection = kept?.connection;
    return connection?.send(textEncoder.encode(text)) === true;
  }

  const dictation = mountDictationBar({
    leading: changes.triggers.bar,
    status: async () => {
      const answer = await getJson<unknown>(dictationPath());
      return answer.ok ? parseDictationStatus(answer.value) : null;
    },
    insert: insertDictationText,
    onLayout: () => kept?.pane.fit(),
  });

  // The box's screen, drawn or not. Two paths decide it — the rule's answer, and a handshake the machine refused
  // (`giveUpScreen`) — and the two writes it owns are the set that has to agree about whether there is a terminal here.
  // The element itself is the kept screen's, so hiding it is this screen's to write and the emulator's to survive.
  function showScreen(present: boolean): void {
    if (kept !== null) {
      kept.box.hidden = !present;
    }
    terminal.classList.toggle("no-screen", !present);
  }

  // The connection goes and the emulator stays: a session with an attached pane is never idle-stopped (ADR-0141), so a
  // screen that stops drawing lets the socket go, and the bytes in the box are what a return does not draw again
  // (ADR-0180). A close this page causes explains nothing, so the handle's own `close` is what says so.
  function releaseScreen(): void {
    view?.close();
    view = null;
    showScreen(false);
  }

  // And the emulator with it, where no screen can come back to it: `deleting`, a handshake the machine refused, and the
  // page's own unload. This is the only path that ends a kept screen's life while the page lives (ADR-0180).
  function letGo(): void {
    if (kept === null) {
      return;
    }
    dropScreen(session.id);
    kept = null;
  }

  // The box's one writer *for the state's answer*, and it is a reader of the state's one writer: the first paint and
  // every `session.status` transition come through here. The sentence is written on every call and not only when the
  // state changes, so a reason that has gone — a cut turn a later transition cleared — is taken back with it, and a
  // live session's `interrupted` sentence (`paneText`) is drawn above its terminal like any other.
  function drawBox(state: SessionState, reason: string | null, fetch: string | null): void {
    const text = paneText({ status: state, reason, fetch, draining: health.draining });
    boxSentence.textContent = text.sentence ?? "";
    boxSentence.hidden = text.sentence === null;
    // The failed state's reason is the machine's own tail, whole.
    boxDetail.textContent = text.detail ?? "";
    boxDetail.hidden = text.detail === null;
    // A refusal was the answer to *this* state's question, so a state that has moved on has nothing left to refuse.
    boxNotice.hidden = true;
    drain.textContent = text.drain ?? "";
    drain.hidden = text.drain === null;

    // What the box can hold. `idle` and `running` are the two states whose container is up and drawing in, so the box
    // is the terminal; `stopped` and `error` are the two whose container is gone but whose *record* the route may still
    // serve (ADR-0140, ADR-0145). `starting` and `deleting` have nothing to draw.
    const drawing = dictationBarVisible(state);
    // Resume stays the row's rule, while Changes is offered by the Box only where a stopped or failed session has a
    // record to inspect; provisioning and deleting show no action (ADR-0220, ADR-0221).
    boxResume.hidden = !text.resume;
    changes.triggers.box.hidden = !changesBoxVisible(state);
    boxActions.hidden = boxResume.hidden && changes.triggers.box.hidden;
    const drawsRecord = drawing || state === "stopped" || state === "error";
    if (!drawsRecord) {
      // A state that draws nothing closes the connection and keeps the emulator, unless the rule says no screen can
      // come back to it (`keepsScreen`): `starting` is the state that keeps it, which is what makes a stopped
      // session's resume one screen rather than two replays (ADR-0154, ADR-0180).
      releaseScreen();
      if (!keepsScreen(state, kept !== null)) {
        letGo();
      }
    } else {
      if (kept === null) {
        kept = keepScreen(session.id, terminal);
      }
      showScreen(true);
      if (view === null) {
        view = openTerminal(session.id, kept, {
          says: sayFromPane,
          ended: endedFromPane,
          refused: refusedFromPane,
          opened: sendPendingRepair,
        });
      }
    }
    // The box's sentence is the state's own, so the pane's sentence about the same fact is not a second one.
    if (text.sentence !== null && noticeEnded) {
      noticeEnded = false;
      terminalNotice.hidden = true;
      terminalNotice.textContent = "";
    }
    // The dictation bar exists only while a live terminal exists; each state paint tells it which side it is on.
    dictation.setLive(drawing);
    sendPendingRepair();
  }

  // A repair session's opening message goes in once its terminal is open and idle; starting and running keep it, a
  // socket that is not open yet (or refused the send) keeps it for the next open, and a terminal state drops it.
  // Memory only, so a tab closed before idle loses it.
  function sendPendingRepair(): void {
    if (gone) {
      return;
    }
    deliverRepairMessage(pendingRepairMessages, session.id, shown.status, (text) => {
      const connection = kept?.connection;
      return connection?.send(textEncoder.encode(text)) === true;
    });
  }

  // Where a pane's sentences about the *connection* go: a close's reason, or the clear a socket's open makes.
  function sayFromPane(sentence: string | null): void {
    noticeEnded = false;
    terminalNotice.textContent = sentence ?? "";
    terminalNotice.hidden = sentence === null;
  }

  // Where the terminal's own *ending* goes: a stopped session's pane closes with code 1000 *after* sending its whole
  // record by design, so the box's own sentence has already said it.
  function endedFromPane(): void {
    if (
      paneText({ status: shown.status, reason: shown.reason, fetch: shown.fetch, draining: health.draining })
        .sentence !== null
    ) {
      return;
    }
    noticeEnded = true;
    terminalNotice.textContent = PANE_ENDED;
    terminalNotice.hidden = false;
  }

  // Where the machine *opening no pane at all* goes: a handshake that never upgraded is a session that never launched.
  function refusedFromPane(): void {
    const text = paneText({ status: shown.status, reason: shown.reason, fetch: shown.fetch, draining: health.draining });
    giveUpScreen();
    if (text.sentence !== null) {
      return;
    }
    noticeEnded = true;
    terminalNotice.textContent = PANE_UNSERVED;
    terminalNotice.hidden = false;
  }

  // The box's screen after a refusal: the machine has no terminal for this session at all, so the box gives the
  // emulator back rather than drawing an empty screen under nothing. `letGo` is the one path that ends a kept screen's
  // life while the page lives (ADR-0180).
  function giveUpScreen(): void {
    releaseScreen();
    letGo();
  }

  // The box's Resume: the row's own request, shared with the list (see `postResume`). The 202 carries the row now
  // `starting`, so the box is patched from it and the stream's own `session.status` frame says the same a moment later.
  async function resumeFromBox(button: HTMLButtonElement): Promise<void> {
    button.disabled = true;
    boxNotice.hidden = true;
    const answer = await postResume(session.id);
    button.disabled = false;
    if (!answer.ok) {
      boxNotice.textContent = sheetFailure(answer.code, answer.message);
      boxNotice.hidden = false;
      return;
    }
    if (answer.session.status !== undefined) {
      showState(
        answer.session.status,
        answer.session.status_reason ?? null,
        answer.session.status_fetch ?? null,
      );
    }
  }

  // One frame, as the screen shows it: the reader in front of `showState`, for the one state whose sentence is not in
  // the frame. A frame carries the state and its reason and no build class — the payload does not grow a field for a
  // fact that only ever follows one failure (ADR-0176) — so a frame that lands in `error` reads the row **once** and
  // shows that row's state, reason and class together.
  //
  // **Why the read, and not the frame.** A replay is the whole log (`resume_point` answers 0 without a `Last-Event-ID`),
  // so opening a screen on a session that is still `error` replays the transition that failed it: painting that frame
  // as it came would draw the unclassified sentence over the classified one the row was just read in. Reading the row
  // is what makes a replay and a live failure one answer — a resume whose build fails again lands in `error`, reads the
  // row the resume wrote, and draws the new class — and it costs one request for each `error` frame and nothing on any
  // other frame, which is the difference between this and a poll of a machine that is already talking to the screen.
  //
  // A row that has left `error` paints nothing: it moved on because a later transition said so (the resume's own 202,
  // or a frame already shown), so an old failure's frame is not news about the state the row holds now.
  function showFrame(state: SessionState, reason: string | null): void {
    if (state !== "error") {
      showState(state, reason, null);
      return;
    }
    void getJson<SessionDetail>(sessionPath(session.id)).then((answer) => {
      if (!answer.ok) {
        // The machine did not answer the read, so the frame is the last thing it said about this session — **unless the
        // box is already showing this failure**, which on a replay is the row's own classified sentence painted before
        // the stream opened. The read failing is not news that the sentence was wrong, so it must not replace it; the
        // live case is unaffected, because a resume whose build fails leaves the box `starting` when the frame lands.
        if (shown.status === "error") {
          return;
        }
        showState(state, reason, null);
        return;
      }
      if (answer.value.status !== "error") {
        return;
      }
      showState(
        "error",
        answer.value.status_reason ?? null,
        answer.value.status_fetch ?? null,
      );
    });
  }

  // The one place a state change patches the screen: the Changes sheet and the box. The sheet is the reader that
  // *acts* on the transition: a turn ending is what moves the branch, so it re-reads.
  function showState(state: SessionState, reason: string | null, fetch: string | null): void {
    if (gone) {
      return;
    }
    if (state === "error") {
      suppressDeviceNotice();
    } else if (state !== "starting") {
      watchingNotice = false;
    }
    shown.status = state;
    shown.reason = reason;
    shown.fetch = fetch;
    changes.update(state);
    changes.refresh();
    drawBox(state, reason, fetch);
  }

  // ---- entering the session resumes it (ADR-0154) --------------------------------------------
  //
  // The screen was opened on a session whose container is gone, so the session is resumed without a press — one
  // guarded attempt per entry, retried only for the failures `resumeRetry` says a retry can fix.

  /**
   * One attempt's trouble. `accepted` is where it came from: `false` is the request (a refusal, or no answer at all,
   * whose `code` and `status` are `null` together), and `true` is the row of a POST the machine took, whose failure is
   * the 202 that settled in `error` or `stopped`.
   */
  type ResumeTrouble = {
    accepted: boolean;
    code: string | null;
    message: string | null;
    status: number | null;
    reason: string | null;
  };

  // An accepted POST's pending ending, while the screen is watching the row for it.
  let settleResume: ((trouble: ResumeTrouble | null) => void) | null = null;

  // The stream's half of the watch, called for every `session.status` frame: `idle` is the session back with a
  // terminal, and `error` or `stopped` is the attempt over.
  function watchResume(state: SessionState, reason: string | null): void {
    if (settleResume === null || state === "starting" || state === "running" || state === "deleting") {
      return;
    }
    const settle = settleResume;
    settleResume = null;
    settle(state === "idle" ? null : { accepted: true, code: null, message: null, status: null, reason });
  }

  // How long an answer waits for the row: no bound, because the machine's own transition is the signal and a
  // provisioning that takes a minute (a project's first image build is one) is not a failure.
  function resumeSettled(): Promise<ResumeTrouble | null> {
    return new Promise((resolve) => {
      settleResume = resolve;
    });
  }

  // One POST and, when it was accepted, the row's own ending.
  async function resumeOnce(): Promise<ResumeTrouble | null> {
    const answer = await postResume(session.id);
    if (!answer.ok) {
      return { accepted: false, code: answer.code, message: answer.message, status: answer.status, reason: null };
    }
    if (answer.session.status !== undefined) {
      showState(
        answer.session.status,
        answer.session.status_reason ?? null,
        answer.session.status_fetch ?? null,
      );
    }
    return await resumeSettled();
  }

  // The attempt: a POST, then the retry rule's wait, then either another POST or the watch above.
  async function resumeOnEntry(): Promise<void> {
    if (!autoResumeOnEnter({ status: shown.status, draining: health.draining })) {
      return;
    }
    // How many POSTs this entry has made, which is what `resumeRetry` bounds.
    let posted = 0;
    for (;;) {
      if (gone) {
        return;
      }
      posted += 1;
      const first = await resumeOnce();
      if (first === null || gone) {
        return;
      }
      let trouble = first;
      for (;;) {
        if (gone) {
          return;
        }
        const wait = resumeRetry({
          attempt: posted,
          accepted: trouble.accepted,
          code: trouble.code,
          status: trouble.status,
        });
        if (wait === null) {
          showResumeFailure(
            resumeFailure({
              name,
              attempts: posted,
              code: trouble.code,
              message: trouble.message,
              reason: trouble.reason,
            }),
          );
          return;
        }
        await new Promise((done) => setTimeout(done, wait));
        if (gone) {
          return;
        }
        // The row, not the POST, decides what is left to do.
        const next = resumeAfterWait(shown.status);
        if (next === "done") {
          return;
        }
        if (next === "post") {
          break;
        }
        const watched = await resumeSettled();
        if (watched === null) {
          return;
        }
        trouble = watched;
      }
    }
  }

  const section = make("section", "session-screen");
  section.id = "session";
  section.dataset.session = session.id;
  // The box, in the order a phone reads it, and the box is the column's flexible child. The pane's own notice is above
  // the box; the dictation dock is the one thing under the terminal, and it is absent while the session has no live
  // terminal (the deliberate reversal of ADR-0149's empty bottom).
  section.append(drain, changes.element, lost, terminalNotice, terminal, dictation.element);
  app.replaceChildren(section);
  // The gesture listens on the document, because the edge it starts at is the viewport's and this screen's box is a
  // centred column with the page's padding around it (ADR-0153). It answers the call that takes it back: a listener the
  // document keeps outlives the screen that wanted it (ADR-0181).
  const backSwipe = onBackSwipe(document, () => void navigate(HOME_PATH));
  // The other gesture — a drag in the pane is the notches a wheel would have sent (ADR-0159) — is registered by
  // `keepScreen`, with the element it belongs to: the box outlives this screen, and a listener per screen on one
  // element would turn one drag into a notch for every visit (ADR-0180). So this screen has one listener to release.
  //
  // The box is decided here rather than with the nodes: a box that is not in the document has no size, and the grid is
  // what a size is divided by.
  drawBox(session.status, session.status_reason, session.status_fetch ?? null);
  showDeviceNoticeFor(session);
  openSessionStream(session.id, {
    onFrame: (frame) => {
      if (frame.from === frame.to) {
        // Step reports are the only frames during provisioning; the notice is written during the container step, so
        // read the row while the session is still starting and no notice has been handled.
        if (watchingNotice) {
          refreshDeviceNotice();
        }
        return;
      }
      // The transition out of `starting` is the last chance to see a notice written during provisioning.
      if (watchingNotice && frame.to !== "error") {
        refreshDeviceNotice();
      }
      showFrame(frame.to, frame.reason);
      watchResume(frame.to, frame.reason);
    },
    lost,
  });
  // The entry is the last thing this function does, so the box and the stream are in place before an answer arrives.
  void resumeOnEntry();

  // What the screen leaves running, and the one call that undoes it: the pane's connection, the back swipe, and this
  // entry's resume — which is a request about a session nobody is looking at once the address has moved. The stream, the
  // sockets and the pane's emulator are not this screen's: `leaveScreen` takes the first two for every screen alike, and
  // a swap empties no entry of the kept map — only the page's own end, a session that is `deleting` and a handshake the
  // machine refused take one away (ADR-0180 D1).
  return () => {
    gone = true;
    document.title = DEFAULT_DOCUMENT_TITLE;
    // A loop waiting on the stream's next frame is waiting for a screen that has gone: one `null` ends it without a
    // sentence about a failure nobody saw.
    const settle = settleResume;
    settleResume = null;
    settle?.(null);
    dictation.dispose();
    releaseScreen();
    backSwipe();
  };
}

// ---- the Retrospective screens (ADR-0211) -------------------------------------------------------

// `/retrospective`: the Run button at the top and the last ten reports below it. The app bar carries the running
// text and polls only while a run is active; a POST that starts or refuses refreshes the status once so the button,
// text and history describe what the machine now says.
function retrospectiveScreen(health: Health, statusAnswer: Answer<RetroStatus>): () => void {
  const initial = statusAnswer.ok ? statusAnswer.value : null;
  const bar = appBar(health, initial?.running ?? false);

  const screen = make("div", "screen");
  const body = make("div", "body");
  const runRow = make("div", "retro-run-row");
  const runButton = make("button", "button button-primary", RETRO_RUN_LABEL);
  runButton.type = "button";
  runButton.setAttribute("aria-label", RETRO_RUN_LABEL);
  runRow.append(runButton);

  const notice = make("p", "notice retro-notice");
  notice.setAttribute("role", "status");
  notice.hidden = true;
  const error = make("p", "error retro-error");
  error.hidden = true;
  const empty = make("p", "empty", RETRO_HISTORY_EMPTY);
  const list = make("ul", "retro-list");
  list.hidden = true;
  body.append(runRow, notice, error, empty, list);
  screen.append(bar.element, make("p", "eyebrow", RETRO_TITLE), body);

  if (app !== null) {
    app.replaceChildren(screen);
  }

  let shownStatus: RetroStatus | null = initial;
  let known = statusAnswer.ok;
  let posting = false;
  let stopped = false;
  let polling = false;
  let stopPoll: () => void = () => {};
  let backendError: string | null = null;
  let localError: string | null = null;
  let localKind: "status" | "post" | null = null;
  let lastReportKey: string | null = null;

  function updateError(): void {
    const text = backendError ?? localError;
    error.textContent = text ?? "";
    error.hidden = text === null;
  }

  function setLocalError(kind: "status" | "post", text: string): void {
    localKind = kind;
    localError = text;
    updateError();
  }

  function clearLocalError(): void {
    localKind = null;
    localError = null;
    updateError();
  }

  function showNotice(text: string): void {
    notice.textContent = text;
    notice.hidden = false;
  }

  function clearNotice(): void {
    notice.textContent = "";
    notice.hidden = true;
  }

  function syncRun(): void {
    runButton.disabled = !known || retroRunDisabled(shownStatus?.running ?? false, posting);
  }

  function renderHistory(reports: RetroReport[]): void {
    const key = reports.map((report) => `${report.stamp}\u0000${report.title}`).join("\u0001");
    if (key === lastReportKey) {
      return;
    }
    lastReportKey = key;
    list.replaceChildren();
    if (reports.length === 0) {
      list.hidden = true;
      empty.hidden = false;
      return;
    }
    list.hidden = false;
    empty.hidden = true;
    for (const report of reports) {
      const item = document.createElement("a");
      item.className = "retro-item";
      const href = retrospectReportHref(report.stamp);
      item.href = href;
      onPress(item, href);
      item.append(
        make("span", "retro-item-title", retroReportTitle(report)),
        make("span", "retro-item-time", retroHistoryTime(report.stamp)),
      );
      const entry = document.createElement("li");
      entry.append(item);
      list.append(entry);
    }
  }

  function onPolled(status: RetroStatus): void {
    applyStatus(status);
  }

  function onPollFailure(message: string): void {
    if (stopped) {
      return;
    }
    setLocalError("status", message);
  }

  function applyStatus(next: RetroStatus, fromStatus = true): void {
    if (stopped) {
      return;
    }
    known = true;
    shownStatus = next;
    if (fromStatus && localKind === "status") {
      localKind = null;
      localError = null;
    }
    backendError = next.error;
    bar.setRunning(next.running);
    updateError();
    renderHistory(next.reports);
    syncRun();
    if (next.running) {
      if (!polling) {
        polling = true;
        stopPoll = startRetroPolling(next, onPolled, onPollFailure);
      }
    } else if (polling) {
      polling = false;
      const stop = stopPoll;
      stopPoll = () => {};
      stop();
    }
  }

  async function refreshStatus(reportFailure: boolean): Promise<RetroStatus | null> {
    const answer = await fetchRetroStatus();
    if (stopped) {
      return null;
    }
    if (!answer.ok) {
      if (reportFailure) {
        setLocalError("status", sheetFailure(answer.code, answer.message));
      }
      return null;
    }
    applyStatus(answer.value);
    return answer.value;
  }

  async function startRetro(): Promise<void> {
    if (runButton.disabled || retroRunDisabled(shownStatus?.running ?? false, posting)) {
      return;
    }
    posting = true;
    syncRun();
    clearNotice();
    clearLocalError();
    try {
      // The guard refuses a mutating request without a JSON content type; the route takes no fields, so `{}`.
      const response = await fetch(retrospectPath(), {
        method: "POST",
        headers: { accept: "application/json", ...JSON_HEADERS },
        body: "{}",
      });
      const text = await response.text();
      if (stopped) {
        return;
      }
      if (!response.ok) {
        const envelope = envelopeOf(text);
        const code = envelope?.code ?? "internal";
        const message =
          envelope?.message ?? (text.trim() !== "" ? text.trim() : response.statusText);
        setLocalError("post", sheetFailure(code, message));
        await refreshStatus(false);
        return;
      }
      let body: unknown = null;
      try {
        body = JSON.parse(text);
      } catch {
        body = null;
      }
      const record =
        typeof body === "object" && body !== null
          ? (body as { started?: unknown; reason?: unknown })
          : null;
      if (record?.started === true) {
        bar.setRunning(true);
        if (shownStatus !== null) {
          shownStatus = { ...shownStatus, running: true };
        }
        syncRun();
        const refreshed = await refreshStatus(true);
        if (stopped) {
          return;
        }
        if (refreshed === null) {
          const fallback: RetroStatus = {
            running: true,
            error: null,
            reports: shownStatus?.reports ?? [],
          };
          applyStatus(fallback, false);
        }
        return;
      }
      if (record?.started === false) {
        const reason = typeof record.reason === "string" ? record.reason : null;
        showNotice(
          retroOutcome(reason) ??
            `the retrospective did not start${reason === null ? "" : `: ${reason}`}`,
        );
        await refreshStatus(true);
        return;
      }
      await refreshStatus(true);
    } catch (failure) {
      if (stopped) {
        return;
      }
      setLocalError("post", sheetFailure("unreachable", String(failure)));
      await refreshStatus(false);
    } finally {
      if (!stopped) {
        posting = false;
        syncRun();
      }
    }
  }

  runButton.addEventListener("click", () => {
    void startRetro();
  });

  if (statusAnswer.ok) {
    applyStatus(statusAnswer.value);
  } else {
    setLocalError("status", sheetFailure(statusAnswer.code, statusAnswer.message));
  }
  syncRun();

  return () => {
    stopped = true;
    const stop = stopPoll;
    stopPoll = () => {};
    stop();
    bar.dispose();
  };
}

// `/retrospective/<stamp>`: the report rendered by the local escaping markdown renderer, with a copy-ticket button
// per `### R...` finding. A failed read still draws the bar and the back link with the error; a status read failure
// or poll error never replaces the report.
function reportScreen(
  health: Health,
  stamp: string,
  statusAnswer: Answer<RetroStatus>,
  reportAnswer: Answer<string>,
): () => void {
  const status = statusAnswer.ok ? statusAnswer.value : null;
  const report = status?.reports.find((entry) => entry.stamp === stamp) ?? null;
  const bar = appBar(health, status?.running ?? false);

  const screen = make("div", "screen");
  const body = make("div", "body");
  const back = document.createElement("a");
  back.className = "back-link";
  back.href = RETRO_PATH;
  back.textContent = RETRO_BACK_LABEL;
  onPress(back, RETRO_PATH);
  body.append(back);
  screen.append(
    bar.element,
    make("p", "eyebrow", report !== null ? retroReportTitle(report) : RETRO_TITLE),
    body,
  );

  if (app !== null) {
    app.replaceChildren(screen);
  }

  let stopped = false;
  let stopPoll: () => void = () => {};
  const timers = new Set<number>();

  function onPolled(next: RetroStatus): void {
    if (stopped) {
      return;
    }
    bar.setRunning(next.running);
    if (!next.running) {
      const stop = stopPoll;
      stopPoll = () => {};
      stop();
    }
  }

  if (status !== null && status.running) {
    stopPoll = startRetroPolling(status, onPolled, () => {});
  }

  if (!reportAnswer.ok) {
    body.append(make("p", "error", sheetFailure(reportAnswer.code, reportAnswer.message)));
  } else {
    const article = make("article", "markdown");
    article.innerHTML = renderMarkdown(reportAnswer.value);
    body.append(article);

    const headings = Array.from(article.querySelectorAll<HTMLHeadingElement>("h3"));
    const sourceHeadings = levelThreeHeadings(reportAnswer.value);
    const copyError = make("p", "error retro-copy-error", RETRO_COPY_FAILED);
    copyError.hidden = true;
    for (let sourceHeadingIndex = 0; sourceHeadingIndex < sourceHeadings.length; sourceHeadingIndex += 1) {
      const finding = sourceHeadings[sourceHeadingIndex]!.finding;
      if (finding === null) {
        continue;
      }
      const heading = headings[sourceHeadingIndex];
      if (heading === undefined) {
        continue;
      }
      const head = make("div", "finding-head");
      const button = make("button", "copy-ticket", RETRO_COPY_TICKET_LABEL);
      button.type = "button";
      button.setAttribute("aria-label", retroCopyLabel(finding.heading));
      let reset: number | null = null;
      button.addEventListener("click", () => {
        void (async () => {
          const copied = await copyToClipboard(findingCopyText(finding));
          if (stopped) {
            return;
          }
          if (!copied) {
            copyError.hidden = false;
            head.after(copyError);
            return;
          }
          copyError.hidden = true;
          button.textContent = RETRO_COPIED_LABEL;
          if (reset !== null) {
            window.clearTimeout(reset);
            timers.delete(reset);
            reset = null;
          }
          reset = window.setTimeout(() => {
            if (reset !== null) {
              timers.delete(reset);
            }
            reset = null;
            if (!stopped) {
              button.textContent = RETRO_COPY_TICKET_LABEL;
            }
          }, 1500);
          timers.add(reset);
        })();
      });
      const parent = heading.parentNode;
      if (parent !== null) {
        parent.insertBefore(head, heading);
      }
      head.append(heading, button);
    }
  }

  return () => {
    stopped = true;
    const stop = stopPoll;
    stopPoll = () => {};
    stop();
    for (const timer of timers) {
      window.clearTimeout(timer);
    }
    timers.clear();
    bar.dispose();
  };
}

// ---- the shell ---------------------------------------------------------------------------------

// `GET /api/projects`: the names this machine's projects root holds, sorted. A wrapper rather than a bare array, so a
// second fact can join without moving the first.
type ProjectList = { projects: string[] };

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
    const text = await response.text();
    if (!response.ok) {
      const envelope = envelopeOf(text);
      return {
        ok: false,
        code: envelope?.code ?? "internal",
        message: envelope?.message ?? (text.trim() !== "" ? text.trim() : response.statusText),
      };
    }
    return { ok: true, value: JSON.parse(text) as T };
  } catch (error) {
    return { ok: false, code: "unreachable", message: String(error) };
  }
}

// The sessions screen: the one machine's rows.
//
// `own` is the list answer `draw` already asked for, beside the health one: the screen's own read is the load's, so
// the second round trip a load used to spend waiting for health is gone (ADR-0181).
async function home(
  health: Health,
  own: Answer<SessionList>,
  retro: Answer<RetroStatus>,
): Promise<void> {
  if (!own.ok) {
    renderFailure(own.code, own.message);
    return;
  }
  // Whether this screen has been left, because this screen returns before its project read answers. A late answer must
  // append nothing — a row appended to a list nobody is looking at opens an `EventSource` (`sessionRow` → `syncStream`)
  // and the machine counts those (ADR-0181 D2). Asked of this flag rather than of `row.isConnected`: `sessionRow` opens
  // the row's stream before the row is appended, so a row outside the document is the ordinary case. `sessionsScreen`
  // asks it for the other late answer — a create's 202, whose row arrives through the sheet's `created` callback.
  let left = false;
  // The machine's project list, read below, and the projects this page has just made: a project created from the
  // New-project sheet has no sessions yet, so nothing on screen names it and the read was taken before it existed.
  const named: string[] = [];
  const projects = (): string[] => [
    ...named,
    ...Array.from(
      document.querySelectorAll<HTMLElement>(".session"),
      (row) => row.dataset.project ?? "",
    ),
  ];
  const screen = sessionsScreen(
    health,
    own.value,
    projects,
    (name) => named.push(name),
    () => left,
    retro.ok ? retro.value : null,
  );
  if (app !== null) {
    app.replaceChildren(screen.element);
  }
  live = () => {
    left = true;
    screen.dispose();
  };
  if (own.value.sessions.length === 0) {
    screen.list.append(make("li", "empty", NO_SESSIONS_YET));
  }
  for (const session of own.value.sessions) {
    screen.list.append(sessionRow(session));
  }
  screen.refresh();

  // The projects this machine has, as its own route names them: the sheet's `<select>` is drawn from this list, and a
  // project with no session — the one an operator has just added — is only in front of them because of it. A machine
  // that cannot answer still offers the projects its rows name, and the notice says why the rest are missing. The
  // `New session` button is re-evaluated once this read settles.
  const listing = await getJson<ProjectList>(apiPath("projects"));
  if (left) {
    return;
  }
  if (listing.ok) {
    named.push(...listing.value.projects);
  } else {
    screen.say(
      `the project list could not be read, so the sheet offers only the projects the sessions name: ${listing.message}`,
    );
  }
  screen.refresh();
}

// ---- the address, and the one press that changes it --------------------------------------------

// One address's screen, drawn: the branch, the reads, and the swap. This is what `show()` was, except that it starts no
// navigation and touches no history — `navigate` runs it once the last screen has let go, and `show` runs it once for
// the document the browser loaded.
//
// **The reads are the load's, and they are parallel.** The machine's health is asked on every draw — `version` and
// `draining` are the machine's current answer — and it runs beside the screen's own read because neither needs the
// other. That is the second round trip a load used to spend in sequence, gone (ADR-0181).
//
// **A draw is one number's**, and the number is the draw's caller's: once a later press has taken the page, this draw
// installs nothing at all — not a screen, and not the failure it read (see `takePage`).
async function draw(address: string, mine: number): Promise<void> {
  const screen = screenFor(address);
  const health = getJson<Health>(apiPath("health"));
  if (screen.name === "session") {
    // A session's address names its id: `/sessions/<id>`, read from the address rather than from a router, and the
    // server answers the app shell for every non-`/api/` path (ADR-0007, ADR-0017).
    const [machine, session] = await Promise.all([
      health,
      getJson<SessionDetail>(sessionPath(screen.id)),
    ]);
    if (!ownsPage(mine)) {
      return;
    }
    if (!machine.ok) {
      renderFailure(machine.code, machine.message);
      return;
    }
    if (!session.ok) {
      renderFailure(session.code, session.message);
      return;
    }
    live = sessionScreen(machine.value, session.value);
    return;
  }
  if (screen.name === "retrospective") {
    const [machine, retro] = await Promise.all([health, fetchRetroStatus()]);
    if (!ownsPage(mine)) {
      return;
    }
    if (!machine.ok) {
      renderFailure(machine.code, machine.message);
      return;
    }
    live = retrospectiveScreen(machine.value, retro);
    return;
  }
  if (screen.name === "report") {
    const [machine, retro, report] = await Promise.all([
      health,
      fetchRetroStatus(),
      fetchMarkdown(screen.stamp),
    ]);
    if (!ownsPage(mine)) {
      return;
    }
    if (!machine.ok) {
      renderFailure(machine.code, machine.message);
      return;
    }
    live = reportScreen(machine.value, screen.stamp, retro, report);
    return;
  }
  // Everything else — including retired addresses — is the sessions screen.
  const [machine, own, retro] = await Promise.all([
    health,
    getJson<SessionList>(apiPath("sessions")),
    fetchRetroStatus(),
  ]);
  if (!ownsPage(mine)) {
    return;
  }
  if (!machine.ok) {
    renderFailure(machine.code, machine.message);
    return;
  }
  await home(machine.value, own, retro);
}

// One press that changes the screen, drawn by the page rather than loaded: the drawn screen lets go, the address's
// screen is read and drawn, and only then does history learn where the operator went.
//
// **The order is the decision** (ADR-0181). A push before the draw would leave the address describing a screen a failed
// read never drew; a draw before the teardown would leave two screens' listeners on one document. A draw that threw
// draws the failure it is and pushes nothing, so the address the operator can go back to is still the one they were on.
//
// **Two presses are the newer one's** (`takePage`): a press that a later one overtook installs nothing, pushes nothing and
// leaves nothing of its own to release, so the address and the DOM cannot be describing different screens.
async function navigate(address: string): Promise<void> {
  const step = navigationOf(location.pathname, address);
  if (step === "noop") {
    // The bar on the screen it leads to: no read of the list underneath it, and no history entry (ADR-0161 D2).
    return;
  }
  if (step === "replace") {
    // The screen already drawn, under an address that is stale: the press canonicalises the address and reads nothing.
    history.replaceState(null, "", address);
    return;
  }
  const mine = takePage();
  leaveScreen();
  try {
    await draw(address, mine);
  } catch (error) {
    if (ownsPage(mine)) {
      renderFailure("unreachable", String(error));
    }
    return;
  }
  if (!ownsPage(mine)) {
    // A later press took the page while this one read, and it has drawn its own screen and pushed its own entry.
    return;
  }
  arrive();
  history.pushState(null, "", address);
}

// A press on one of the app's links: the page draws the address rather than the browser loading it. A press that asks
// the browser for something else — a modified click is another tab, not this page's move — is left alone, and so is one
// a handler above has already answered.
function onPress(anchor: HTMLAnchorElement, address: string): void {
  anchor.addEventListener("click", (event) => {
    if (
      event.defaultPrevented ||
      event.button !== 0 ||
      event.metaKey ||
      event.ctrlKey ||
      event.shiftKey ||
      event.altKey
    ) {
      return;
    }
    event.preventDefault();
    void navigate(address);
  });
}

// After a draw: the page is at the top of what it now shows, and the focus is inside it. A load does both — the browser
// restores the offset it recorded and focuses the document — and a swap does neither, so a screen reader left on a node
// this draw removed would announce a screen that is not there. The first heading is the eyebrow; a screen that draws
// none (a session's terminal, a failure) is focused itself.
function arrive(): void {
  window.scrollTo(0, 0);
  // A modal dialog opened while the screen drew owns focus; moving focus to the screen behind it would take it away.
  if (document.querySelector("dialog[open]") !== null) {
    return;
  }
  const drawn = app?.firstElementChild;
  if (!(drawn instanceof HTMLElement)) {
    return;
  }
  const target = drawn.querySelector<HTMLElement>(".eyebrow") ?? drawn;
  target.tabIndex = -1;
  target.focus();
}

// The cold entry: the address the document was loaded with, drawn once. Every press after it is `navigate`, so the
// load and the press differ in one thing — the load has nothing to let go of and no entry to push.
//
// The browser's own scroll restoration is a load's courtesy and it is taken away here: the page draws screens now, so
// putting a swapped screen at its top is `arrive`'s, and a restored offset would belong to the screen before it.
async function show(): Promise<void> {
  history.scrollRestoration = "manual";
  await draw(location.pathname, takePage());
}

// A document that is going away keeps nothing. **This is where the whole kept map goes** — `leaveScreen` is a swap's
// teardown and empties no entry of it, because a press back to a session draws the bytes it already has rather than
// replaying them (ADR-0180) — and a reload has no emulator at all, so its pane replays from the session's first chunk.
//
// The streams and the sockets are `leaveScreen`'s, so the two paths differ in one loop: a swap lets go of the
// connection a screen was drawing through, and an unload lets go of the screen as well.
window.addEventListener("beforeunload", () => {
  leaveScreen();
  for (const kept of keptScreens.values()) {
    kept.connection = null;
    kept.pane.dispose();
  }
  keptScreens.clear();
});

// A back or forward press is the browser's own entry, already chosen: the address it landed on is drawn in place, and
// nothing is pushed for it (ADR-0181). It takes the page like a press does, so a press still reading when the browser
// went back is the one that loses.
window.addEventListener("popstate", () => {
  const mine = takePage();
  leaveScreen();
  draw(location.pathname, mine)
    .then(() => {
      if (ownsPage(mine)) {
        arrive();
      }
    })
    .catch((error: unknown) => {
      if (ownsPage(mine)) {
        renderFailure("unreachable", String(error));
      }
    });
});

// A page is an app to a browser when a worker with a `fetch` handler claims its scope, and until then a phone's
// "Add to home screen" makes a bookmark whose tile the launcher draws itself (ADR-0163). The worker caches nothing, so
// there is nothing to ask it for: registering is the whole of the page's half.
//
// The refusal is swallowed on purpose. A plain-HTTP origin has no workers at all, and that is the operator's address
// rather than a page that failed — the wifi path can never install, and a tailnet is how an origin gets a secure
// context (docs/remote-access.md).
function registerWorker(): void {
  if (!("serviceWorker" in navigator)) {
    return;
  }
  navigator.serviceWorker.register("/sw.js").catch(() => {});
}

registerWorker();

// The visible page is written once for the app and watched from here on, before the first screen is drawn: the shell,
// the sheets and the pane's box are all sized from it, and the screen with no pane in it is the one an operator opens
// the keyboard on. `follow` answers the rectangle a browser cannot give (`null`) by leaving the sheet's own `100dvh`
// and a zero offset alone.
follow(document.documentElement);

// And a field's blur is where the platform's scroll is left behind: the keyboard is gone and the page it scrolled to
// reach the field is not put back. The listener is the document's and there is one of it, so a sheet this file has not
// drawn yet needs nothing of its own — and `settle` is a write of the page's corner, which is where a page with no
// scroll already is when a checkbox or a button was what held the focus.
document.addEventListener("focusout", (event) => {
  const target = event.target;
  if (
    target instanceof HTMLInputElement ||
    target instanceof HTMLSelectElement ||
    target instanceof HTMLTextAreaElement
  ) {
    settle();
  }
});

show().catch((error: unknown) => {
  renderFailure("unreachable", String(error));
});
