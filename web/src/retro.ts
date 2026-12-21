// The Retrospective report's findings (ADR-0211): one section per `### R...` heading, outside fenced code, copied
// verbatim with its ticket-ready markdown. Pure, so `npm test` can drive it without a browser.

export type Finding = {
  heading: string;
  markdown: string;
};

/** One level-3 heading in source order: its line index and the finding it opens, if any. */
export type LevelThreeHeading = {
  line: number;
  finding: Finding | null;
};

type Fence = { char: string; length: number };

function openingFence(line: string): Fence | null {
  const match = /^( {0,3})(`{3,}|~{3,})(.*)$/.exec(line);
  if (match === null) {
    return null;
  }
  const marker = match[2]!;
  return { char: marker[0]!, length: marker.length };
}

function closesFence(line: string, fence: Fence): boolean {
  const match = /^ {0,3}(`{3,}|~{3,})[ \t]*$/.exec(line);
  if (match === null) {
    return false;
  }
  const marker = match[1]!;
  return marker[0] === fence.char && marker.length >= fence.length;
}

const FINDING_HEADING = /^###[ \t]+R\S/;
const NEXT_SECTION = /^#{1,3}[ \t]+\S/;
// Matches `markdown.ts`'s `headingOf` for level 3: exactly three `#` then whitespace at line start.
const LEVEL_THREE_HEADING = /^###[ \t]/;

type Scan = {
  findings: Finding[];
  headings: LevelThreeHeading[];
};

function scan(markdown: string): Scan {
  const lines = markdown.replace(/\r\n?/g, "\n").split("\n");
  const findings: Finding[] = [];
  const headings: LevelThreeHeading[] = [];
  let fence: Fence | null = null;
  let start: number | null = null;
  let heading = "";
  let pending: LevelThreeHeading | null = null;

  const closeSection = (end: number): void => {
    if (start === null) {
      return;
    }
    const finding = { heading, markdown: lines.slice(start, end).join("\n").trimEnd() };
    findings.push(finding);
    if (pending !== null) {
      pending.finding = finding;
      pending = null;
    }
    start = null;
    heading = "";
  };

  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index]!;
    if (fence !== null) {
      if (closesFence(line, fence)) {
        fence = null;
      }
      continue;
    }
    const opened = openingFence(line);
    if (opened !== null) {
      fence = opened;
      continue;
    }
    if (FINDING_HEADING.test(line)) {
      closeSection(index);
      start = index;
      heading = line.slice(3).trim();
      const entry: LevelThreeHeading = { line: index, finding: null };
      headings.push(entry);
      pending = entry;
      continue;
    }
    if (LEVEL_THREE_HEADING.test(line)) {
      headings.push({ line: index, finding: null });
    }
    if (start !== null && NEXT_SECTION.test(line)) {
      closeSection(index);
    }
  }
  closeSection(lines.length);
  return { findings, headings };
}

/**
 * The `### R...` finding sections of a report, in document order.
 *
 * A heading inside a fenced code block is not a finding. A section runs from its heading up to the next level 1–3
 * heading outside a fence (another finding included), or EOF; level-4+ headings stay in the section. The section's
 * markdown is the source slice with trailing whitespace trimmed.
 */
export function findingsOf(markdown: string): Finding[] {
  return scan(markdown).findings;
}

/**
 * Every level-3 heading outside fenced code, in source order, with its zero-based line index and the finding it opens
 * (or `null`). The renderer emits one `h3` per entry in this same order, so an entry's index is the matching rendered
 * `h3` index.
 */
export function levelThreeHeadings(markdown: string): LevelThreeHeading[] {
  return scan(markdown).headings;
}

/** The exact ticket-ready text for one finding: its markdown, trimmed, with no extra fence or trailing newline. */
export function findingCopyText(finding: Finding): string {
  return finding.markdown.trim();
}
