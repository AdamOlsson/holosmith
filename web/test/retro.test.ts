// The Retrospective report's finding sections and ticket copy text (ADR-0211), measured without a browser.

import assert from "node:assert/strict";
import { test } from "node:test";

import { findingCopyText, findingsOf, levelThreeHeadings } from "../src/retro.ts";

test("findings are the ### R... sections, with their exact markdown and trimmed headings", () => {
  const report = [
    "# Report",
    "",
    "### R1 — First finding",
    "",
    "Some body.",
    "",
    "```",
    "### R9 — inside fence",
    "```",
    "",
    "#### Detail",
    "kept.",
    "",
    "### R2 — Second",
    "Body two.",
    "",
    "## Not observed",
    "tail",
  ].join("\n");
  const findings = findingsOf(report);
  assert.equal(findings.length, 2);
  assert.equal(findings[0]?.heading, "R1 — First finding");
  assert.equal(
    findings[0]?.markdown,
    "### R1 — First finding\n\nSome body.\n\n```\n### R9 — inside fence\n```\n\n#### Detail\nkept.",
  );
  assert.equal(findings[1]?.heading, "R2 — Second");
  assert.equal(findings[1]?.markdown, "### R2 — Second\nBody two.");
});

test("a heading inside a fenced code block is not a finding and does not end one", () => {
  assert.deepEqual(findingsOf("```\n### R1 — fenced\n```"), []);
  const report = ["### R1", "before", "```", "## not a heading", "```", "after"].join("\n");
  assert.deepEqual(findingsOf(report), [
    { heading: "R1", markdown: "### R1\nbefore\n```\n## not a heading\n```\nafter" },
  ]);
});

test("level 1-3 headings end a section, while level 4+ stays in it", () => {
  const report = [
    "### R1 — first",
    "body",
    "#### A detail",
    "still first",
    "## Next section",
    "### R2 — second",
    "second body",
    "# Top",
  ].join("\n");
  const findings = findingsOf(report);
  assert.equal(findings.length, 2);
  assert.equal(findings[0]?.markdown, "### R1 — first\nbody\n#### A detail\nstill first");
  assert.equal(findings[1]?.markdown, "### R2 — second\nsecond body");
});

test("a finding runs to EOF and trailing whitespace is trimmed", () => {
  const report = "### R3 — last\n\nbody line\n\n   \n";
  const findings = findingsOf(report);
  assert.equal(findings.length, 1);
  assert.equal(findings[0]?.heading, "R3 — last");
  assert.equal(findings[0]?.markdown, "### R3 — last\n\nbody line");
});

test("a report with no R findings has no findings", () => {
  assert.deepEqual(findingsOf("# Report\n\n### Something else\n\nbody"), []);
  assert.deepEqual(findingsOf(""), []);
  // A finding heading's text begins with R followed by a non-space: `R1`, `Repair`, but not a bare `R`.
  assert.deepEqual(findingsOf("### R"), []);
  assert.deepEqual(findingsOf("### R text"), []);
  assert.deepEqual(findingsOf("### Repair the loop"), [
    { heading: "Repair the loop", markdown: "### Repair the loop" },
  ]);
});

test("findingsOf normalises CRLF to LF", () => {
  assert.deepEqual(findingsOf("### R1\r\nbody\r\n\r\n"), [
    { heading: "R1", markdown: "### R1\nbody" },
  ]);
});

test("the copied ticket text is the finding's exact markdown, trimmed, with no extra fence or newline", () => {
  assert.equal(
    findingCopyText({ heading: "R1", markdown: "### R1\n\nbody\n\n" }),
    "### R1\n\nbody",
  );
  const [finding] = findingsOf("### R1\nbody\n\n");
  assert.equal(finding !== undefined ? findingCopyText(finding) : null, "### R1\nbody");
});

test("a non-finding ### heading before a finding keeps its own h3 index", () => {
  const report = [
    "### **Root cause**",
    "",
    "The queue stalled.",
    "",
    "```",
    "### R9 — inside fence",
    "```",
    "",
    "### R1 — First finding",
    "",
    "Body.",
  ].join("\n");
  assert.deepEqual(
    levelThreeHeadings(report).map((heading) => ({
      line: heading.line,
      heading: heading.finding?.heading ?? null,
    })),
    [
      { line: 0, heading: null },
      { line: 8, heading: "R1 — First finding" },
    ],
  );
  assert.deepEqual(
    findingsOf(report).map((finding) => finding.heading),
    ["R1 — First finding"],
  );
});
