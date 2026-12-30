// The session screen's wide column on a precise-pointer desktop, and the cell font it is measured in (ADR-0210).
//
// **Why these are a node test over the sheet.** The wide cap, the 13 px cell and the typography reset are CSS rules,
// and no gate has a browser to draw them (ADR-0018's rule, one screen over). What can be read without one is the rule
// text itself: `:root`'s `--cell-font: 11px`, the fine-pointer media query's `13px` and `#app:has(> .session-screen)`
// cap, and `.session-screen`'s reset to the UI face and 16 px. The browser-only landing (120 cells dividing to 120
// columns at 13 px) stays unmeasured by the gate.
//
// Run with `npm test` in `web/`: node's own test runner, which strips the types. This file sits outside `src`, so
// `tsc --noEmit` does not typecheck it.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const SHEET = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
const PAGE = readFileSync(new URL("../src/main.ts", import.meta.url), "utf8");

// One flat rule's declarations from `text`, anchored at line start so `#app` is not answered by `#app:has(...)` and
// `:has(...)`/`>` are matched literally (their brackets are regex-escaped). Indentation is allowed for a rule inside a
// media block.
function block(text: string, selector: string): string {
  const escaped = selector
    .replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
    .replace(/\s*,\s*/g, ",\\s*");
  const found = new RegExp(`(?:^|\\n)[ \\t]*${escaped} \\{([\\s\\S]*?)\\n[ \\t]*\\}`).exec(text);
  assert.notEqual(found, null, `the sheet has no \`${selector}\` rule`);
  return found[1];
}

// A `@media` block's contents by brace depth: the nested rules' own braces close before the media block does.
function media(query: string): string {
  const header = `@media ${query} {`;
  const start = SHEET.indexOf(header);
  assert.notEqual(start, -1, `the sheet has no \`${header}\` block`);
  const open = start + header.length - 1;
  let depth = 0;
  for (let i = open; i < SHEET.length; i += 1) {
    if (SHEET[i] === "{") depth += 1;
    else if (SHEET[i] === "}") {
      depth -= 1;
      if (depth === 0) return SHEET.slice(open + 1, i);
    }
  }
  assert.fail(`the sheet's \`${header}\` block is not closed`);
}

// One declaration's trimmed value, or null when the rule omits it (the declaration helper pattern viewport.test.ts
// uses for font-size, generalised to any property).
function declaration(body: string, property: string): string | null {
  const found = new RegExp(`(?:^|\\n)[ \\t]*${property}:\\s*([^;]+);`).exec(body);
  return found === null ? null : found[1].trim();
}

// One function's source, from its `function <name>(` to its closing brace at brace depth zero. Strings and comments
// are skipped so a brace or quote inside them cannot close the slice early, and the body's own `{` is found after the
// parameter list so an inline parameter type's braces do not end the slice at the signature.
function functionSource(name: string): string {
  const start = PAGE.indexOf(`function ${name}(`);
  assert.notEqual(start, -1, `main.ts has no \`${name}\` function`);
  let i = PAGE.indexOf("(", start);
  let parens = 0;
  let quote: string | null = null;
  let lineComment = false;
  let blockComment = false;
  let bodyStart = -1;
  for (; i < PAGE.length; i += 1) {
    const ch = PAGE[i];
    const next = PAGE[i + 1];
    if (lineComment) {
      if (ch === "\n") lineComment = false;
      continue;
    }
    if (blockComment) {
      if (ch === "*" && next === "/") {
        blockComment = false;
        i += 1;
      }
      continue;
    }
    if (quote !== null) {
      if (ch === "\\") {
        i += 1;
        continue;
      }
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === "/" && next === "/") {
      lineComment = true;
      i += 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      blockComment = true;
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
      continue;
    }
    if (ch === "(") parens += 1;
    if (ch === ")") {
      parens -= 1;
      if (parens === 0) {
        bodyStart = PAGE.indexOf("{", i + 1);
        break;
      }
    }
  }
  assert.notEqual(bodyStart, -1, `\`${name}\` has no body`);
  let depth = 0;
  quote = null;
  lineComment = false;
  blockComment = false;
  for (i = bodyStart; i < PAGE.length; i += 1) {
    const ch = PAGE[i];
    const next = PAGE[i + 1];
    if (lineComment) {
      if (ch === "\n") lineComment = false;
      continue;
    }
    if (blockComment) {
      if (ch === "*" && next === "/") {
        blockComment = false;
        i += 1;
      }
      continue;
    }
    if (quote !== null) {
      if (ch === "\\") {
        i += 1;
        continue;
      }
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === "/" && next === "/") {
      lineComment = true;
      i += 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      blockComment = true;
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
      continue;
    }
    if (ch === "{") depth += 1;
    if (ch === "}") {
      depth -= 1;
      if (depth === 0) return PAGE.slice(start, i + 1);
    }
  }
  assert.fail(`\`${name}\` has no closing brace`);
}

function occurrences(text: string, needle: string): number {
  return text.split(needle).length - 1;
}

test("the phone keeps the 11 px cell and the 27.5 rem column", () => {
  const root = block(SHEET, ":root");
  assert.equal(declaration(root, "--cell-font"), "11px");
  assert.equal(declaration(root, "--column"), "27.5rem");
  assert.match(block(SHEET, "#app"), /max-width: var\(--column\);/);
});

test("a precise pointer's cell is 13 px and its session screen caps at 120 cells", () => {
  const fine = media("(hover: hover) and (pointer: fine)");
  assert.equal(declaration(block(fine, ":root"), "--cell-font"), "13px");
  const wide = block(fine, "#app:has(> .session-screen)");
  assert.equal(declaration(wide, "max-width"), "calc(120ch + 14px + 32px)");
  assert.equal(declaration(wide, "font-family"), "var(--mono)");
  assert.equal(declaration(wide, "font-size"), "var(--cell-font)");
  // The cap lives in exactly one rule, and that rule is inside the fine-pointer query.
  assert.equal(SHEET.match(/(?:^|\n)[ \t]*#app:has\(> \.session-screen\) \{/g)?.length, 1);
  assert.ok(fine.includes("#app:has(> .session-screen) {"));
});

test("the session screen resets the UI typography for the Box, Changes and notices", () => {
  const screen = block(SHEET, ".session-screen");
  assert.equal(declaration(screen, "font-family"), "var(--ui)");
  assert.equal(declaration(screen, "font-size"), "16px");
});

// The dictation terminal bar's layout: a non-overlay dock at the bottom of the visible page, above the safe area or
// keyboard, with the microphone rightmost and a non-interactive draft bubble above it. The browser-only keyboard and
// pointer behaviour is not measured here; these are the sheet rules the layout rests on.
test("the dictation dock is a flex column at the bottom, clear of the safe area", () => {
  const dock = block(SHEET, ".terminal-dock");
  assert.equal(declaration(dock, "flex"), "none");
  assert.equal(declaration(dock, "display"), "flex");
  assert.equal(declaration(dock, "flex-direction"), "column");
  assert.equal(declaration(dock, "padding-bottom"), "max(4px, env(safe-area-inset-bottom))");
  const keyboard = block(SHEET, ":root.keyboard-open .terminal-dock");
  assert.equal(declaration(keyboard, "padding-bottom"), "4px");
});

test("the session screen gives its bottom padding to a visible dock and keeps it otherwise", () => {
  const screen = block(SHEET, ".session-screen");
  assert.match(screen, /padding:\s*0 16px max\(8px, env\(safe-area-inset-bottom\)\);/);
  const withDock = block(SHEET, ".session-screen:has(> .terminal-dock:not([hidden]))");
  assert.equal(declaration(withDock, "padding-bottom"), "0");
});

test("the terminal bar keeps the microphone rightmost and the bar is not an overlay", () => {
  const bar = block(SHEET, ".terminal-bar");
  assert.equal(declaration(bar, "display"), "flex");
  assert.equal(declaration(bar, "justify-content"), "flex-end");
  assert.equal(declaration(bar, "align-items"), "center");
  assert.equal(declaration(bar, "position"), null);
  // The Changes icon is a flex sibling before the microphone, so the microphone no longer pushes itself right alone.
  assert.equal(declaration(block(SHEET, ".dictation-mic"), "margin-left"), null);
  const dock = block(SHEET, ".terminal-dock");
  assert.equal(declaration(dock, "position"), null);
  const pane = block(SHEET, ".session-screen > .terminal-pane");
  assert.equal(declaration(pane, "flex"), "1");
});

test("the Changes trigger is a round terminal-bar icon and a compact Box button, not a top toggle", () => {
  assert.equal(SHEET.includes(".changes-toggle"), false, "the full-width top toggle rule is still in the sheet");
  const barToggle = block(SHEET, ".changes-bar-toggle");
  assert.equal(declaration(barToggle, "width"), "48px");
  assert.equal(declaration(barToggle, "height"), "48px");
  assert.equal(declaration(barToggle, "border-radius"), "50%");
  assert.equal(declaration(barToggle, "display"), "grid");
  assert.equal(declaration(barToggle, "place-items"), "center");
  const barOpen = block(SHEET, '.changes-bar-toggle[aria-expanded="true"]');
  assert.equal(declaration(barOpen, "border-color"), "var(--action)");
  assert.equal(declaration(barOpen, "color"), "var(--action)");

  const boxChanges = block(SHEET, ".box-resume, .box-changes");
  assert.equal(declaration(boxChanges, "height"), "40px");
  assert.equal(declaration(boxChanges, "padding"), "0 14px");
  assert.equal(declaration(boxChanges, "border-radius"), "10px");
  const boxOpen = block(SHEET, '.box-changes[aria-expanded="true"]');
  assert.equal(declaration(boxOpen, "border-color"), "var(--action)");
  assert.equal(declaration(boxOpen, "color"), "var(--action)");

  const scroll = block(SHEET, ".session-screen > .changes");
  assert.equal(declaration(scroll, "flex"), "0 1 auto");
  assert.equal(declaration(scroll, "min-height"), "0");
  assert.equal(declaration(scroll, "overflow-y"), "auto");
  // Closed consumes no height or margin: the section is hidden with the one [hidden] rule.
  assert.equal(declaration(block(SHEET, "[hidden]"), "display"), "none");
});

test("the Changes body puts merge controls before the files, diff and publish block", () => {
  // `main.ts` touches `document` at module scope, so tests read its bytes as they do the sheet's (ADR-0018).
  const start = PAGE.indexOf('const body = make("div", "changes-body");');
  assert.notEqual(start, -1, "main.ts has no Changes body node");
  const end = PAGE.indexOf("section.append(body);", start);
  assert.notEqual(end, -1, "the Changes body is never appended to its section");
  const source = PAGE.slice(start, end);
  const append = /body\.append\(([^)]*)\);/.exec(source);
  assert.notEqual(append, null, "the Changes body is not built by one body.append call");
  assert.deepEqual(
    append[1].split(",").map((child) => child.trim()),
    ["notice", "counts", "warning", "actions", "conflict", "files", "diff", "publish"],
  );
  const actions = /actions\.append\(([^)]*)\);/.exec(source);
  assert.notEqual(actions, null, "the Changes actions row is not built by one actions.append call");
  assert.deepEqual(
    actions[1].split(",").map((child) => child.trim()),
    ["targetField", "strategyField", "merge", "reason"],
  );
});

test("the microphone is a 48 px touch target with no touch delay and a plain disabled state", () => {
  const mic = block(SHEET, ".dictation-mic");
  assert.equal(declaration(mic, "width"), "48px");
  assert.equal(declaration(mic, "height"), "48px");
  assert.equal(declaration(mic, "touch-action"), "none");
  assert.equal(declaration(mic, "user-select"), "none");
  const disabled = block(SHEET, ".dictation-mic:disabled");
  assert.equal(declaration(disabled, "opacity"), "0.45");
  const holding = block(SHEET, ".dictation-mic.holding");
  assert.match(holding, /var\(--action\)/);
  assert.equal(declaration(block(SHEET, ".dictation-spinner"), "display"), "none");
  assert.equal(
    declaration(block(SHEET, ".dictation-mic.processing .dictation-spinner"), "display"),
    "block",
  );
  assert.equal(
    declaration(block(SHEET, ".dictation-mic.processing .dictation-mic-icon"), "display"),
    "none",
  );
  assert.match(SHEET, /@keyframes dictation-spin\s*\{/);
});

test("the listening indicator is a fixed translucent pill with animated bars and reduced motion", () => {
  const overlay = block(SHEET, ".dictation-overlay");
  assert.equal(declaration(overlay, "position"), "fixed");
  assert.equal(declaration(overlay, "left"), "50%");
  assert.equal(declaration(overlay, "transform"), "translateX(-50%)");
  const top = declaration(overlay, "top");
  assert.notEqual(top, null);
  assert.match(top ?? "", /var\(--screen-visible-top/);
  assert.match(top ?? "", /env\(safe-area-inset-top/);
  assert.equal(declaration(overlay, "pointer-events"), "none");
  assert.match(declaration(overlay, "background") ?? "", /rgb\([^)]*\/\s*0?\.\d+\)/);
  assert.equal(declaration(overlay, "border-radius"), "999px");

  const bar = block(SHEET, ".dictation-overlay-bar");
  assert.match(declaration(bar, "animation") ?? "", /dictation-bar-pulse/);
  for (const child of [1, 2, 3]) {
    const delay = declaration(block(SHEET, `.dictation-overlay-bar:nth-child(${child})`), "animation-delay");
    assert.notEqual(delay, null, `the indicator bar ${child} has no animation delay`);
  }
  assert.match(SHEET, /@keyframes dictation-bar-pulse\s*\{/);

  const reducedStart = SHEET.indexOf(
    "@media (prefers-reduced-motion: reduce) {",
    SHEET.indexOf(".dictation-overlay-bar {"),
  );
  assert.notEqual(reducedStart, -1, "the sheet has no reduced-motion rule for the indicator bars");
  const reducedBar = block(SHEET.slice(reducedStart), ".dictation-overlay-bar");
  assert.equal(declaration(reducedBar, "animation"), "none");
});

test("the draft bubble is non-interactive and bounded, and the notice is above it", () => {
  const draft = block(SHEET, ".dictation-draft");
  assert.equal(declaration(draft, "pointer-events"), "none");
  assert.equal(declaration(draft, "user-select"), "none");
  assert.equal(declaration(draft, "max-height"), "5.5rem");
  assert.equal(declaration(draft, "overflow"), "hidden");
  assert.equal(declaration(draft, "overflow-wrap"), "anywhere");
  const notice = block(SHEET, ".dictation-notice");
  assert.equal(declaration(notice, "margin"), "0");
  assert.ok(
    SHEET.lastIndexOf("[hidden] {") > SHEET.lastIndexOf(".dictation-draft {"),
    "[hidden] is not last",
  );
  assert.equal(SHEET.slice(SHEET.lastIndexOf("[hidden] {")).match(/\}/g)?.length, 1);
  assert.ok(SHEET.trimEnd().endsWith("[hidden] {\n  display: none;\n}"));
});

// ---- the device-attachment notice ---------------------------------------------------------------
//
// The dialog is markup in `main.ts`, and the gate has no browser (ADR-0018): these read the source's shape, while
// `copy.test.ts` pins the sentence, button word and acknowledgement path as pure functions.

test("the device notice is a single-Okay modal whose three dismissals acknowledge once", () => {
  const source = functionSource("openDeviceNotice");
  assert.equal(occurrences(source, 'make("button"'), 1, "the notice has one button");
  assert.ok(source.includes('make("button", "button button-primary", DEVICE_NOTICE_OK_LABEL)'));
  assert.ok(source.includes('dialog.className = "sheet-dialog"'));
  assert.ok(source.includes("dialog.showModal()"));
  assert.ok(source.includes("dismissOnClose(dialog)"));
  assert.ok(source.includes('okay.addEventListener("click", dismiss)'));
  assert.ok(source.includes("event.target === dialog"), "a backdrop click is not handled");
  assert.ok(source.includes('addEventListener("cancel"'));
  assert.ok(source.includes("event.preventDefault()"), "Escape is not routed through dismiss");
  assert.equal(occurrences(source, "ackDeviceNotice(id)"), 1, "ack is not exactly once");
  assert.ok(!source.includes('addEventListener("close"'), "a programmatic close must not acknowledge");
  const dismissAt = source.indexOf("const dismiss = ");
  assert.notEqual(dismissAt, -1, "the dismissal is not one function");
  const dismiss = source.slice(dismissAt);
  assert.ok(dismiss.includes("if (dismissed) {"), "a second dismissal is not ignored");
  assert.ok(
    dismiss.indexOf("if (dismissed)") < dismiss.indexOf("dismissed = true"),
    "dismissed is set before the guard",
  );
});

test("the device notice acknowledgement is an empty-body POST with the mutating headers", () => {
  const source = functionSource("ackDeviceNotice");
  assert.ok(source.includes("deviceNoticeAckPath(id)"));
  assert.ok(source.includes('method: "POST"'));
  assert.ok(source.includes("headers: JSON_HEADERS"));
  assert.ok(!source.includes("body:"), "the ack carries no body");
});

test("a confirmed error closes the device notice without acknowledging it", () => {
  const suppress = functionSource("suppressDeviceNotice");
  assert.ok(suppress.includes(".close()"), "suppression does not close the open dialog");
  assert.ok(!suppress.includes("ackDeviceNotice"), "a suppressed notice was acknowledged");
  const showState = functionSource("showState");
  assert.ok(showState.includes('state === "error"'));
  assert.ok(showState.includes("suppressDeviceNotice()"));
  const showFor = functionSource("showDeviceNoticeFor");
  assert.ok(showFor.includes("if (gone || noticeHandled) {"), "the show guard is missing");
  assert.ok(showFor.includes('row.status === "error"'));
  assert.ok(showFor.includes("suppressDeviceNotice()"));
  assert.ok(PAGE.includes("let noticeHandled = session.status === \"error\";"));
  assert.ok(PAGE.includes("let watchingNotice = session.status === \"starting\";"));
});

test("every stream frame reaches the screen, and step reports read the row for a device notice", () => {
  const stream = functionSource("openSessionStream");
  assert.ok(stream.includes("const { onFrame, lost } = target;"));
  assert.ok(stream.includes("onFrame(frame)"), "the stream drops a decoded frame");
  assert.ok(!stream.includes("frame.from !== frame.to"), "step reports are still filtered out");
  assert.ok(!stream.includes("showState"), "the stream still patches state directly");
  assert.ok(PAGE.includes("onFrame: (frame: StatusFrame) => void;"));

  const start = PAGE.indexOf("openSessionStream(session.id, {");
  assert.notEqual(start, -1, "the session screen never opens the stream");
  const end = PAGE.indexOf("});", start);
  assert.notEqual(end, -1, "the session screen's stream target is not closed");
  const target = PAGE.slice(start, end);
  assert.ok(target.includes('if (frame.from === frame.to)'));
  assert.ok(target.includes("if (watchingNotice) {"));
  assert.equal(occurrences(target, "refreshDeviceNotice();"), 2, "a step report and the exit from starting read the row");
  assert.ok(target.includes('if (watchingNotice && frame.to !== "error")'));
  assert.ok(target.includes("showFrame(frame.to, frame.reason)"));
  assert.ok(target.includes("watchResume(frame.to, frame.reason)"));

  const refresh = functionSource("refreshDeviceNotice");
  assert.ok(refresh.includes("getJson<SessionDetail>(sessionPath(session.id))"));
  assert.ok(
    refresh.includes('if (gone || noticeHandled || shown.status === "error") {'),
    "the call-time guard is missing",
  );
  assert.ok(
    refresh.includes('if (!answer.ok || gone || noticeHandled || shown.status === "error") {'),
    "the resolution-time guard is missing",
  );
  assert.equal(
    occurrences(refresh, 'gone || noticeHandled || shown.status === "error"'),
    2,
    "both the call-time and the resolution-time guards are checked",
  );
});

test("the device notice shows on the session screen only, after the initial row is drawn", () => {
  assert.equal(occurrences(PAGE, "= openDeviceNotice("), 1, "the notice has more than one showing site");
  const showFor = functionSource("showDeviceNoticeFor");
  assert.ok(showFor.includes("openDeviceNotice(session.id, sentence)"));
  const drawStart = PAGE.indexOf("drawBox(session.status, session.status_reason");
  const showStart = PAGE.indexOf("showDeviceNoticeFor(session);", drawStart);
  const streamStart = PAGE.indexOf("openSessionStream(session.id, {", drawStart);
  assert.notEqual(drawStart, -1, "the session screen does not draw the initial box");
  assert.notEqual(showStart, -1, "the initial row's notice is not checked");
  assert.notEqual(streamStart, -1);
  assert.ok(showStart > drawStart && showStart < streamStart, "the initial notice is checked after the box and before the stream");
  const listStart = PAGE.indexOf("function sessionsScreen(");
  const listEnd = PAGE.indexOf("function openCreateSheet(", listStart);
  assert.notEqual(listStart, -1);
  assert.notEqual(listEnd, -1);
  const list = PAGE.slice(listStart, listEnd);
  assert.ok(!list.includes("deviceNotice") && !list.includes("openDeviceNotice"));
});
