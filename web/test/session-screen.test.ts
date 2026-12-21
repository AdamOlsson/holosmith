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

// One flat rule's declarations from `text`, anchored at line start so `#app` is not answered by `#app:has(...)` and
// `:has(...)`/`>` are matched literally (their brackets are regex-escaped). Indentation is allowed for a rule inside a
// media block.
function block(text: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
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
