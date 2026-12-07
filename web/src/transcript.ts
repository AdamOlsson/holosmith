// The transcript: what a session screen knows about the agent's output, and nothing about the DOM.
//
// The stream is the only source (ADR-0014): a delta arrives per message id, a snapshot replaces a
// message by id, a tool call arrives as its own start and end keyed by tool id, a message's usage
// arrives as its end, and a turn's start and end arrive as their own events. This file turns one SSE
// frame into the list of DOM changes it implies, so the rules can be tested without a browser by
// folding synthetic frames through it (`transcript.test.ts`, ADR-0018). It touches no `document`,
// no `fetch` and no `EventSource`.
//
// The three rules that keep the screen responsive are here rather than in the page:
//   * a message id owns exactly one block, wherever its deltas arrive;
//   * a delta is an append — never a re-read of what is already on screen, which would make one
//     turn's cost quadratic in its own length;
//   * a snapshot is a replacement by id, so receiving one after partial deltas is safe.

// The six states, spelled as the API spells them (spec item 8).
export type SessionState = "starting" | "idle" | "running" | "stopped" | "error" | "deleting";

// The two kinds a message's output arrives on. Thinking is rendered apart from text, and the spec's
// coalescing rule ("consecutive deltas of the same kind and message") is per kind.
export type DeltaKind = "text" | "thinking";

// One picture a tool's result carried, as `tool.end` names it: the block's index in pi's result, its
// mime type, and the path that serves its bytes. The page links it rather than drawing it in — an inline image
// on a phone is a screen decision with a size cost, and nothing owns it yet (ADR-0043).
export type ToolImage = {
  index: number;
  mime: string;
  outputRef: string;
};

// One parsed frame of the session's stream.
export type Frame =
  | { type: "delta"; messageId: string; delta: DeltaKind; text: string }
  | { type: "snapshot"; messageId: string; text: string; thinking: string }
  | { type: "usage"; messageId: string; input: number; output: number }
  | { type: "tool-start"; toolId: string; name: string; arguments: string }
  | {
      type: "tool-end";
      toolId: string;
      // The whole output's first `PREVIEW_MAX` characters: the rest is at the session's tool-output
      // endpoint.
      output: string;
      // `"ok"`/`"error"` — pi's own verdict for the tool. `null` for a row written added
      // the key: the log is durable, so such a row is replayed for ever and must still draw.
      status: string | null;
      durationMs: number | null;
      // The path the full output can be fetched from, or `null` when nothing was stored.
      outputRef: string | null;
      // The pictures the result carried, each with the path that serves it. Empty for a frame
      // written before the key existed, and for a call that returned none.
      images: ToolImage[];
    }
  | { type: "boundary"; boundary: "start" | "end" }
  | { type: "steer"; text: string }
  // Something a turn could not do: an extension asked for a dialog a session cannot answer, so it was
  // cancelled. Drawn like a steer — one frame, one block, no message id — because it belongs where in the turn
  // it happened and nothing continues it.
  | { type: "error"; reason: string; method: string }
  // The machine ended this session for a policy of its own: the per-session disk soft cap reaching
  // `session_disk_soft_gb` is the first. One frame, one block, nothing continues it — and unlike `error` above
  // it is not the agent failing at something, so `code` is the API's word (`disk_quota`) and `message` the
  // sentence the server composed from the measurement.
  | { type: "session-error"; code: string; message: string };

// What the page must do for one frame, in this order. `message` and `tool` come first when the
// block is not on screen yet, so a consumer can create the nodes the next change names.
export type Change =
  | { op: "message"; messageId: string }
  | { op: "delta"; messageId: string; delta: DeltaKind; text: string }
  | { op: "snapshot"; messageId: string; text: string; thinking: string }
  | { op: "usage"; messageId: string; input: number; output: number }
  | { op: "tool"; toolId: string }
  | { op: "tool-start"; toolId: string; name: string; arguments: string }
  | {
      op: "tool-end";
      toolId: string;
      output: string;
      status: string | null;
      durationMs: number | null;
      outputRef: string | null;
      images: ToolImage[];
    }
  | { op: "boundary"; boundary: "start" | "end"; turn: number }
  | { op: "steer"; text: string }
  | { op: "error"; reason: string; method: string }
  | { op: "session-error"; code: string; message: string };

// The SSE event names. Four are pinned by ADR-0018; `message.end`, `tool.start` and `tool.end` are
// that story's, and the payloads are the plan's D8.
const DELTA = "message.delta";
const SNAPSHOT = "message.snapshot";
const MESSAGE_END = "message.end";
const TOOL_START = "tool.start";
const TOOL_END = "tool.end";
const TURN_START = "turn.start";
const TURN_END = "turn.end";
// The operator's guidance reaching a running turn. One frame, one block, never continued:
// a steer has no message id because it has nothing a second frame would update, and a reconnect
// replays the log and rebuilds the page anyway (ADR-0021).
const TURN_STEER = "turn.steer";
// Something a turn could not do, said out loud: `{reason, method}`. Its one producer is an
// extension's dialog, which a session has no way to answer and therefore cancels. Like a steer it has no
// message id — one frame, one block, nothing that continues it.
const TURN_ERROR = "turn.error";
// A machine policy ending the session: `{code, message, …}`. Its one producer is the per-session disk
// soft cap, whose `code` is `disk_quota`. A new kind rather than a `turn.error` because the two are different
// failures — the agent could not do something, versus the machine deciding the session must stop — and an
// unknown kind is dropped rather than refused (ADR-0018), so adding one costs a client nothing until it
// renders it.
const ERROR = "error";

// The stream's own frame announcing that the replay it is about to send does not reach the beginning of
// the log. Not a transcript block: it is a cursor, and it is the only frame on this stream that
// is about the stream rather than about the agent.
export const HISTORY_TRUNCATED = "history.truncated";

// How many events one "Load earlier" click asks for. The server's own default and its ceiling are its
// business; this is the page size the button sends, and it is one spelling so the fetch and the test
// cannot disagree.
export const HISTORY_PAGE_LIMIT = 200;

// The event types `parseFrame` renders, so the page subscribes to exactly these and a new kind is
// added in one place.
export const TRANSCRIPT_EVENTS: readonly string[] = [
  DELTA,
  SNAPSHOT,
  MESSAGE_END,
  TOOL_START,
  TOOL_END,
  TURN_START,
  TURN_END,
  TURN_STEER,
  TURN_ERROR,
  ERROR,
];

// The one id a block is keyed by. A frame that cannot name a message is not a frame: it is
// dropped rather than rendered under a blank heading.
function messageId(payload: Record<string, unknown>): string | null {
  const id = payload["message_id"];
  return typeof id === "string" && id !== "" ? id : null;
}

function text(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

// A tool call's id, the key its block is held under. Like a message id, a frame that names none is
// dropped rather than rendered under a blank heading.
function toolId(payload: Record<string, unknown>): string | null {
  const id = payload["tool_id"];
  return typeof id === "string" && id !== "" ? id : null;
}

// One token count: a non-negative integer, which is what the API's own tally adds up.
function count(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0;
}

// A message's usage: the two counts `message.end` carries. A `message.end` without them names no
// usage, so it is dropped rather than rendered as `in 0 · out 0`.
function usage(payload: Record<string, unknown>): { input: number; output: number } | null {
  const counts = payload["usage"];
  if (typeof counts !== "object" || counts === null || Array.isArray(counts)) {
    return null;
  }
  const fields = counts as Record<string, unknown>;
  const input = fields["in"];
  const output = fields["out"];
  // A count is a count: a negative or fractional value is refused rather than rendered, and the writer
  // that adds the same numbers to the session's spend refuses exactly these (`as_u64`). One rule
  // in two languages is a second spelling, so the two are written the same way on purpose — a screen that
  // showed `in -5` would be showing a cost the budget never counted.
  if (!count(input) || !count(output)) {
    return null;
  }
  // A report of nothing is not a report (ADR-0042): the producer omits the key for a zero sum, and the same
  // rule here means a *durable* row written before that rule cannot smuggle a zero past the notice either. One
  // fact in two places, spelled the same way.
  if (input === 0 && output === 0) {
    return null;
  }
  return { input, output };
}

// A tool result's pictures: the entries that name a path, in the order the frame gave them.
//
// An entry this page cannot link is dropped rather than drawn as a dead anchor, the same rule a tool block's
// own `output_ref` follows — and a frame with no `images` key (everything written before) is the empty
// list, so an old row renders exactly as it did.
function toolImages(value: unknown): ToolImage[] {
  if (!Array.isArray(value)) {
    return [];
  }
  const images: ToolImage[] = [];
  for (const entry of value) {
    if (typeof entry !== "object" || entry === null || Array.isArray(entry)) {
      continue;
    }
    const fields = entry as Record<string, unknown>;
    const index = fields["index"];
    const mime = text(fields["mime"]);
    const outputRef = text(fields["output_ref"]);
    if (!count(index) || mime === null || outputRef === null || outputRef === "") {
      continue;
    }
    images.push({ index, mime, outputRef });
  }
  return images;
}

// One SSE frame as a `Frame`, or `null` for anything this screen does not render. An unknown event
// type is not an error:, and add kinds (`tool.*`, usage) to the same stream,
// and a page that refused what it did not know would need a release to render a tool call.
export function parseFrame(eventType: string, data: string): Frame | null {
  if (eventType === TURN_START || eventType === TURN_END) {
    return { type: "boundary", boundary: eventType === TURN_START ? "start" : "end" };
  }
  if (
    eventType !== TURN_STEER &&
    eventType !== TURN_ERROR &&
    eventType !== ERROR &&
    eventType !== DELTA &&
    eventType !== SNAPSHOT &&
    eventType !== MESSAGE_END &&
    eventType !== TOOL_START &&
    eventType !== TOOL_END
  ) {
    return null;
  }
  let payload: unknown;
  try {
    payload = JSON.parse(data);
  } catch {
    return null;
  }
  if (typeof payload !== "object" || payload === null || Array.isArray(payload)) {
    return null;
  }
  const fields = payload as Record<string, unknown>;
  if (eventType === TURN_STEER) {
    // No id to read: the block is drawn from this one frame, so a payload with no text has nothing
    // to draw and is dropped like any other malformed frame.
    const guidance = text(fields["text"]);
    return guidance === null ? null : { type: "steer", text: guidance };
  }
  if (eventType === TURN_ERROR) {
    // A reason is the whole point of the frame, so a payload without one is dropped rather than drawn as a
    // blank block; the method is the detail, and absent is the empty string.
    const reason = text(fields["reason"]);
    if (reason === null || reason === "") {
      return null;
    }
    return { type: "error", reason, method: text(fields["method"]) ?? "" };
  }
  if (eventType === ERROR) {
    // A code and a sentence are the whole frame: a `disk_quota` without either has nothing to tell the
    // operator, so it is dropped like any other malformed frame rather than drawn as a blank block.
    const code = text(fields["code"]);
    const message = text(fields["message"]);
    if (code === null || code === "" || message === null || message === "") {
      return null;
    }
    return { type: "session-error", code, message };
  }
  if (eventType === TOOL_START || eventType === TOOL_END) {
    const tool = toolId(fields);
    if (tool === null) {
      return null;
    }
    // An absent `name` or `output` is the empty string, the same rule a snapshot's kinds follow:
    // the producer said what the frame is, and the answer is "nothing to render".
    if (eventType === TOOL_START) {
      return {
        type: "tool-start",
        toolId: tool,
        name: text(fields["name"]) ?? "",
        arguments: text(fields["arguments"]) ?? "",
      };
    }
    // Three optional keys added to the payload: a frame written before them (a durable log) or by a
    // producer that stored nothing has none of them, and `null` is how the model says "the log did not say".
    const duration = fields["duration_ms"];
    return {
      type: "tool-end",
      toolId: tool,
      output: text(fields["output"]) ?? "",
      status: text(fields["status"]),
      durationMs: count(duration) ? duration : null,
      outputRef: text(fields["output_ref"]),
      images: toolImages(fields["images"]),
    };
  }
  const id = messageId(fields);
  if (id === null) {
    return null;
  }
  if (eventType === MESSAGE_END) {
    const counts = usage(fields);
    return counts === null
      ? null
      : { type: "usage", messageId: id, input: counts.input, output: counts.output };
  }
  if (eventType === DELTA) {
    const kind = fields["kind"];
    if (kind !== "text" && kind !== "thinking") {
      return null;
    }
    const piece = text(fields["text"]);
    return piece === null ? null : { type: "delta", messageId: id, delta: kind, text: piece };
  }
  // An absent kind is the empty string, not "leave it alone": a snapshot is the message's whole
  // state, so a text-only snapshot clears thinking that deltas had put on screen. The same rule
  // covers a snapshot that names neither — it is an empty message, not a frame to drop, because the
  // producer said what the message is and the answer is "nothing".
  return {
    type: "snapshot",
    messageId: id,
    text: text(fields["text"]) ?? "",
    thinking: text(fields["thinking"]) ?? "",
  };
}

// The order of the blocks on screen and the number of the turn they fall in. A message block is
// created when its id is first seen and never again, so a stream that interleaves two messages keeps
// one block each and places later deltas in the block they name. A tool block is keyed by tool id and
// kept in its own order: a tool call is not a message, and a `tool.end` whose start this client never
// saw (a replay after truncates one) creates the block first.
export class Transcript {
  private readonly blocks: string[] = [];
  private readonly seen = new Set<string>();
  private readonly tools: string[] = [];
  private readonly toolsSeen = new Set<string>();
  private turn = 0;
  // What the stream has said about cost: the turns that closed and whether any message
  // declared what it spent. Both are facts about the log, so a replay re-establishes them.
  private settled = 0;
  private usage = false;

  // How many turns closed before the first frame this transcript will see.
  //
  // A turn is numbered from the `turn.start` frames a client has seen, which is true of a whole log and
  // of a windowed one only if the window says how much it skipped. A replay that starts at the 50th most
  // recent message would otherwise label its first turn "turn 1" while the operator's log says turn 40.
  // The frame is sent before any transcript frame, and a page is folded through a fresh model, so this is
  // always set before the first boundary arrives.
  setTurnBase(turnsBefore: number): void {
    this.turn = turnsBefore;
  }

  // The changes `frame` implies, in the order the page must apply them.
  apply(frame: Frame): Change[] {
    if (frame.type === "boundary") {
      if (frame.boundary === "start") {
        this.turn += 1;
      } else {
        this.settled += 1;
      }
      return [{ op: "boundary", boundary: frame.boundary, turn: this.turn }];
    }
    if (frame.type === "steer") {
      // No bookkeeping: a steer block is its own frame's, so there is no id to remember and nothing
      // a later frame could change about it (ADR-0021).
      return [{ op: "steer", text: frame.text }];
    }
    if (frame.type === "error") {
      // The same shape, for the same reason: one frame, one block, and nothing a later frame
      // updates — not even the message id a turn's other blocks are keyed by.
      return [{ op: "error", reason: frame.reason, method: frame.method }];
    }
    if (frame.type === "session-error") {
      // A machine policy's frame: one block, no message id, nothing that continues it — the same
      // shape as the two above, and drawn beside the turn it ended rather than inside a message.
      return [{ op: "session-error", code: frame.code, message: frame.message }];
    }
    if (frame.type === "tool-start" || frame.type === "tool-end") {
      const changes: Change[] = [];
      if (!this.toolsSeen.has(frame.toolId)) {
        this.toolsSeen.add(frame.toolId);
        this.tools.push(frame.toolId);
        changes.push({ op: "tool", toolId: frame.toolId });
      }
      if (frame.type === "tool-start") {
        changes.push({
          op: "tool-start",
          toolId: frame.toolId,
          name: frame.name,
          arguments: frame.arguments,
        });
      } else {
        changes.push({
          op: "tool-end",
          toolId: frame.toolId,
          output: frame.output,
          status: frame.status,
          durationMs: frame.durationMs,
          outputRef: frame.outputRef,
          images: frame.images,
        });
      }
      return changes;
    }
    const changes: Change[] = [];
    if (!this.seen.has(frame.messageId)) {
      this.seen.add(frame.messageId);
      this.blocks.push(frame.messageId);
      changes.push({ op: "message", messageId: frame.messageId });
    }
    if (frame.type === "delta") {
      if (frame.text !== "") {
        changes.push({
          op: "delta",
          messageId: frame.messageId,
          delta: frame.delta,
          text: frame.text,
        });
      }
      return changes;
    }
    if (frame.type === "usage") {
      // A `message.end` without usage never becomes a frame (`parseFrame` drops it), so reaching here
      // is the only way the model learns the agent said what a message cost.
      this.usage = true;
      changes.push({
        op: "usage",
        messageId: frame.messageId,
        input: frame.input,
        output: frame.output,
      });
      return changes;
    }
    changes.push({
      op: "snapshot",
      messageId: frame.messageId,
      text: frame.text,
      thinking: frame.thinking,
    });
    return changes;
  }

  // The message ids in the order their blocks were created. The page keeps its own nodes; this
  // exists so a test can state that one message is one block.
  order(): readonly string[] {
    return this.blocks;
  }

  // The tool ids in the order their blocks were created, kept apart from `order`: a tool call is its
  // own block, never a message block.
  toolOrder(): readonly string[] {
    return this.tools;
  }

  // What the stream has said about cost, for `budgetNotice`.
  spend(): Spend {
    return { settled: this.settled, usage: this.usage };
  }
}

// What the stream has said about what the agent spent: how many turns have closed, and
// whether any message declared what it cost.
export type Spend = { settled: number; usage: boolean };

// The sentence a session screen says when the backend told it nothing about usage, or `null` when it
// has nothing to say.
//
// The token budget counts `usage_in + usage_out`, which the writer accumulates from `message.end`
// a backend that sends no `usage` leaves the budget nothing to count, and spec item 13's
// contingency says the operator is told so rather than shown a zero. Two facts decide it, and neither
// is the row's total: a *settled turn* is what makes usage expected at all ("no turn has run yet" is
// not "the backend reports nothing"), and *a usage frame* is what makes it reported. Both are read
// from the log, which the page replays on every load, so the sentence is the same after a reload as it
// was live — and a row whose two columns are 0 cannot say which of the two cases it is in. A replay
// truncated to the newest messages carries the settled turns *inside* the window, which is
// why `history.truncated`'s `turns_before` exists: a turn count that started at zero would say "no turn
// has run yet" about a session that has run forty.
export function budgetNotice(spend: Spend): string | null {
  if (spend.settled === 0 || spend.usage) {
    return null;
  }
  return "no usage reported — the token budget has nothing to count";
}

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
// when the restart does. It is here rather than in `service.ts` because two screens draw it — the Service screen beside
// the version, and a session's screen above the box — and this file is where every sentence a screen shows is a pure
// function with a test.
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
  /** The machine's drain, or `null` when it is taking work. The same sentence the Service screen shows. */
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
  return PROJECT_REFUSALS.includes(code) ? message : `${code}: ${message}`;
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

// What a session's Internet access says on its screen.
//
// Spec item 2's checkbox is **topology, not configuration** (ADR-0045, ADR-0046): the container carries the same
// `HTTPS_PROXY` either way, and what changes is whether this machine's egress proxy is joined to the session's own
// network. So the phrase is about the choice and not about a setting an operator could go and find — and it is a
// function with a test rather than a ternary in `main.ts` because that is where this file keeps every sentence a
// screen shows (`stateText`, `stoppedNotice`, `createFailure`), and because the two spellings of "on" and "off"
// are exactly the pair a later edit drifts apart.
export function networkText(network: boolean): string {
  return network ? "internet on" : "internet off";
}

// The host name this machine uses for its own sessions (spec item 3, GLOSSARY's **Local**).
//
// The preview listener serves `/<host>/<id>/…` and refuses every other host name, so a link out of the session
// screen has to spell the segment the way the listener parses it. That is why the name and the shape are
// rules in this file rather than two strings in `main.ts`: a link and a listener that disagree are a 404 a
// browser shows and nothing explains.
//
// Since the segment is also *whose* session it is: a hub's preview listener forwards `/<peer>/<id>/…` to
// the machine that owns the session (ADR-0074), so one word is both "which machine" and "which listener".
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

// A path the **server** computed — `tool.end`'s `output_ref` and `images[].output_ref` — re-rooted at the machine
// that wrote it. The peer spells those for itself (`/api/sessions/<id>/tool-output/<tool>`), and a forwarded frame
// is the peer's bytes, so the hub's own route for that path is the 404 an operator sees as "not found" rather than
// as "wrong machine". `local` keeps the path byte for byte, because that is the path the server already made.
export function hostRef(host: string, ref: string): string {
  if (host === LOCAL_HOST) {
    return ref;
  }
  const match = /^\/api\/(.*)$/.exec(ref);
  return match === null ? ref : apiPath(host, match[1]);
}

// Where a session's page is. `/sessions/<id>` is this machine's, and `/hosts/<host>/sessions/<id>` is another
// machine's — the API's own prefix, one level out: the address bar names whose session the operator is looking at,
// a reload lands on the same machine's transcript, and the host-aware notification has a path to link to.
export function sessionHref(host: string, id: string): string {
  return host === LOCAL_HOST
    ? `/sessions/${encodeURIComponent(id)}`
    : `/hosts/${encodeURIComponent(host)}/sessions/${encodeURIComponent(id)}`;
}

// The path a session's preview is served at, on the preview origin.
//
// The first segment is the **row's** name, not always `local`: this machine's preview listener is the one the
// browser talks to, and it is the listener that forwards a peer's previews (ADR-0074). A machine that forwards
// nothing offers no remote preview at all — see `previewShown`.
export function previewPath(host: string, id: string): string {
  return `/${encodeURIComponent(host)}/${encodeURIComponent(id)}/`;
}

// The whole URL the session screen links to: the preview origin — which only the server knows, and which it
// publishes as `GET /api/health`'s fifth key — and then the path. A trailing slash on the origin is folded so a
// configured `https://host/` and `https://host` cannot make two different links.
//
// The origin is always **this** machine's: the hub's preview listener is the front door, and the row's measured
// `preview` origin is where the *hub* forwards to, never where a browser goes (ADR-0076 D4).
export function previewUrl(origin: string, host: string, id: string): string {
  return `${origin.replace(/\/+$/, "")}${previewPath(host, id)}`;
}

// Whether the session screen offers a preview: a session that has (or is getting) a container may have a dev
// server in it, and one that has none cannot. Offering a link to a session with no container would be a dead
// page an operator has to diagnose; hiding it from a `starting` session would hide the one link they came for,
// because the agent's build usually appears before the session settles.
export function previewOffered(state: SessionState): boolean {
  return state === "starting" || state === "running" || state === "idle";
}

// Which roles forward another machine's requests and previews (spec Roles, `Role` in the config).
export function forwards(role: string): boolean {
  return role === "hub" || role === "both";
}

// Whether the session screen offers the preview link at all: this machine's own session always does, and another
// machine's only where this machine is a front door for it. A `server` role forwards nothing (ADR-0074), so a
// link from it into a peer's preview would be a page nobody serves — and the peer's own preview listener would
// refuse the browser's address anyway (ADR-0075).
export function previewShown(state: SessionState, host: string, role: string): boolean {
  return previewOffered(state) && (host === LOCAL_HOST || forwards(role));
}

// Where the stream is. One spelling, so the list and the screen cannot ask for different paths,
// and no `since=` parameter is invented: the browser resends the last SSE `id` (a seq) as
// `Last-Event-ID` and the server replays after it (ADR-0014).
export function streamPath(host: string, id: string): string {
  return sessionActionPath(host, id, "events");
}

// The `history.truncated` frame's payload: where the replay starts, and how many turns it skipped.
//
// Two keys, and the second is the one a client cannot compute: the frames that would have said how many
// turns came before are exactly the ones it was not sent.
export type Truncated = { beforeSeq: number; turnsBefore: number };

function positive(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value > 0;
}

// One `history.truncated` frame, or `null` for a payload that names no cursor. A frame with no usable
// `before_seq` has nothing to offer a page request, so it is dropped like any other malformed frame — and
// a missing `turns_before` is 0 rather than a refusal, because a replay with no turn numbering is wrong
// about labels and not about content.
export function parseTruncated(data: string): Truncated | null {
  let payload: unknown;
  try {
    payload = JSON.parse(data);
  } catch {
    return null;
  }
  if (typeof payload !== "object" || payload === null || Array.isArray(payload)) {
    return null;
  }
  const fields = payload as Record<string, unknown>;
  const beforeSeq = fields["before_seq"];
  if (!positive(beforeSeq)) {
    return null;
  }
  const turnsBefore = fields["turns_before"];
  return {
    beforeSeq,
    turnsBefore: typeof turnsBefore === "number" && Number.isInteger(turnsBefore) && turnsBefore >= 0
      ? turnsBefore
      : 0,
  };
}

// One page of older history, as `GET /api/sessions/:id/events/history` answers it.
//
// `events` are stored rows, so each is a `type`/`payload` pair `parseFrame` already understands; the
// three other fields are the cursor, whether another page exists, and how many turns closed before this
// one — the same number the truncation frame carries, for the same reason.
export type HistoryPage = {
  events: { seq: number; type: string; payload: string; created_at: number }[];
  before_seq: number;
  has_more: boolean;
  turns_before: number;
};

// Where one older page lives. `before` is exclusive and is the cursor the truncation frame or the previous
// page named, so a client never computes a seq of its own.
export function historyPath(
  host: string,
  id: string,
  before: number,
  limit: number = HISTORY_PAGE_LIMIT,
): string {
  const query = `before=${before}&limit=${limit}`;
  return `${sessionPath(host, id)}/events/history?${query}`;
}

// Whose session a path names, or `null` for every other path. Two shapes and nothing deeper:
// `/sessions/<id>` is this machine's and `/hosts/<host>/sessions/<id>` is another's — the app shell is served for
// any non-`/api/` path (ADR-0007), so the screen reads its own address rather than a router that would add a
// dependency, and the host in it is what every request the screen makes is made against.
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

// The prompt the "ask the agent to commit" shortcut sends. ADR-0065 D4 named this sentence when it built the
// `409 dirty_worktree` refusal, so the shortcut and the refusal's sentence describe one next step; this side must
// not write a third spelling.
export const COMMIT_LABEL = "Ask the agent to commit";

export const COMMIT_PROMPT =
  "Commit every change in the working tree, with a message that describes it, and tell me the commit's hash.";

// The prompt "Resolve with agent" sends: ADR-0064 D10 left the affordance to this story and item 12 says what it
// does — "prompts the session to merge the target into its branch and fix the conflicts; then retry". The retry
// is the same Merge button after the turn, which is why nothing here names a second one.
export const RESOLVE_LABEL = "Resolve with agent";

export const RESOLVE_PROMPT =
  "Merge the target branch into your branch and resolve the conflicts, then commit the result and tell me the commit's hash.";

// What the sheet says after one of those prompts was accepted (a 202, so the row is `running`). Two sentences rather
// than one, because the operator has to know which thing the agent was asked to do — and each names the retry,
// which is the Merge button the row's own state now disables.
export const COMMIT_ASKED = "asked the agent to commit; merge again when the turn ends";

export const RESOLVE_ASKED = "asked the agent to resolve the conflicts; merge again when the turn ends";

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

// What a request that failed says. The `code: message` shape the rest of the page uses, and **not**
// `createFailure`: its three project codes are the only ones that drop the prefix, and no route this sheet calls
// answers one of them.
export function sheetFailure(code: string, message: string): string {
  return `${code}: ${message}`;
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
// succeeded, so there is no reply to quote; the stream's own connection failing is the observation, and a cached
// transcript kept on screen after it is a claim this machine cannot make (ADR-0017). The transcript is left where it
// is — it is what the machine last said — and this sentence says so above it.
export const STREAM_LOST =
  "this machine stopped answering: what is below is the last thing it sent before it went";
