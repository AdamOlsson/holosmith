// The Retrospective's report renderer (ADR-0211): a small, dependency-free, escaping markdown subset.
//
// The report is untrusted input from the agent's `/out/report.md`. Nothing in the source may become markup: every
// text node and attribute is escaped, only renderer-created tags are emitted, and links are restricted to `http(s)`,
// `mailto` and root-relative addresses. The supported subset is headings, paragraphs, ordered and unordered lists,
// bold, inline code, fenced code blocks and links; nested lists are flattened to one level and blockquotes, tables and
// italics are out of scope.

const ALLOWED_URL_PREFIXES = [/^https?:\/\//i, /^mailto:/i];

/** Escape the five characters that can change markup in a text node or a double-quoted attribute. */
export function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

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

function headingOf(line: string): { level: number; text: string } | null {
  const match = /^(#{1,6})[ \t]+(.*)$/.exec(line);
  if (match === null) {
    return null;
  }
  const hashes = match[1]!;
  const raw = match[2]!.replace(/(^|[ \t]+)#+[ \t]*$/, "").trim();
  return { level: hashes.length, text: raw };
}

type ListItem = { kind: "ul" | "ol"; text: string };

function listItemOf(line: string): ListItem | null {
  const match = /^[ \t]*([-*+]|\d+[.)])[ \t]+(.*)$/.exec(line);
  if (match === null) {
    return null;
  }
  const marker = match[1]!;
  return { kind: marker === "-" || marker === "*" || marker === "+" ? "ul" : "ol", text: match[2]! };
}

function isBlockStart(line: string): boolean {
  return openingFence(line) !== null || headingOf(line) !== null || listItemOf(line) !== null;
}

function safeUrl(raw: string): string | null {
  const url = raw.trim();
  if (url === "") {
    return null;
  }
  if (url.startsWith("/")) {
    return url.startsWith("//") ? null : url;
  }
  return ALLOWED_URL_PREFIXES.some((prefix) => prefix.test(url)) ? url : null;
}

function renderInline(text: string): string {
  let out = "";
  let i = 0;
  while (i < text.length) {
    const char = text[i]!;
    if (char === "`") {
      const end = text.indexOf("`", i + 1);
      if (end !== -1) {
        out += `<code>${escapeHtml(text.slice(i + 1, end))}</code>`;
        i = end + 1;
        continue;
      }
      out += escapeHtml(char);
      i += 1;
      continue;
    }
    if (char === "*" && text[i + 1] === "*") {
      const end = text.indexOf("**", i + 2);
      if (end !== -1) {
        out += `<strong>${renderInline(text.slice(i + 2, end))}</strong>`;
        i = end + 2;
        continue;
      }
      out += escapeHtml("**");
      i += 2;
      continue;
    }
    if (char === "[") {
      const closeLabel = text.indexOf("]", i + 1);
      if (closeLabel !== -1 && text[closeLabel + 1] === "(") {
        const closeUrl = text.indexOf(")", closeLabel + 2);
        if (closeUrl !== -1) {
          const label = text.slice(i + 1, closeLabel);
          const url = safeUrl(text.slice(closeLabel + 2, closeUrl));
          const renderedLabel = renderInline(label);
          if (url === null) {
            out += renderedLabel;
          } else {
            const external = /^https?:\/\//i.test(url);
            const target = external ? ' target="_blank" rel="noopener noreferrer"' : "";
            out += `<a href="${escapeHtml(url)}"${target}>${renderedLabel}</a>`;
          }
          i = closeUrl + 1;
          continue;
        }
      }
      out += escapeHtml(char);
      i += 1;
      continue;
    }
    out += escapeHtml(char);
    i += 1;
  }
  return out;
}

/** Render the markdown subset for a Retrospective report to safe HTML. */
export function renderMarkdown(source: string): string {
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  const out: string[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i]!;
    if (line.trim() === "") {
      i += 1;
      continue;
    }
    const fence = openingFence(line);
    if (fence !== null) {
      i += 1;
      const code: string[] = [];
      while (i < lines.length) {
        if (closesFence(lines[i]!, fence)) {
          i += 1;
          break;
        }
        code.push(lines[i]!);
        i += 1;
      }
      out.push(`<pre><code>${escapeHtml(code.join("\n"))}</code></pre>`);
      continue;
    }
    const heading = headingOf(line);
    if (heading !== null) {
      out.push(`<h${heading.level}>${renderInline(heading.text)}</h${heading.level}>`);
      i += 1;
      continue;
    }
    const firstItem = listItemOf(line);
    if (firstItem !== null) {
      const kind = firstItem.kind;
      const items: string[] = [];
      while (i < lines.length) {
        const current = lines[i]!;
        if (current.trim() === "") {
          break;
        }
        const item = listItemOf(current);
        if (item !== null) {
          if (item.kind !== kind) {
            break;
          }
          items.push(item.text);
          i += 1;
          continue;
        }
        if (/^[ \t]/.test(current) && items.length > 0) {
          items[items.length - 1] = `${items[items.length - 1]}\n${current.trim()}`;
          i += 1;
          continue;
        }
        break;
      }
      const tag = kind === "ul" ? "ul" : "ol";
      out.push(`<${tag}>${items.map((item) => `<li>${renderInline(item)}</li>`).join("")}</${tag}>`);
      continue;
    }
    const paragraph: string[] = [];
    while (i < lines.length && lines[i]!.trim() !== "" && !isBlockStart(lines[i]!)) {
      paragraph.push(lines[i]!);
      i += 1;
    }
    if (paragraph.length > 0) {
      out.push(`<p>${renderInline(paragraph.join("\n"))}</p>`);
    } else {
      // Defensive: every block-start line is handled above, so this cannot keep the loop from advancing.
      i += 1;
    }
  }
  return out.join("");
}
