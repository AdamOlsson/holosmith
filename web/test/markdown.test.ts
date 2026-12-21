// The Retrospective report renderer's safety and supported subset (ADR-0211), measured without a browser.

import assert from "node:assert/strict";
import { test } from "node:test";

import { escapeHtml, renderMarkdown } from "../src/markdown.ts";

test("headings render h1 through h6, with trailing hashes trimmed", () => {
  assert.equal(
    renderMarkdown("# one\n## two ##\n### three\n#### four\n##### five\n###### six"),
    "<h1>one</h1><h2>two</h2><h3>three</h3><h4>four</h4><h5>five</h5><h6>six</h6>",
  );
});

test("paragraphs, bold and inline code render inline, with malformed markers literal", () => {
  assert.equal(renderMarkdown("two\nlines"), "<p>two\nlines</p>");
  assert.equal(renderMarkdown("**bold** and `code`"), "<p><strong>bold</strong> and <code>code</code></p>");
  assert.equal(renderMarkdown("**bold with `code`**"), "<p><strong>bold with <code>code</code></strong></p>");
  // Malformed markers are ordinary escaped text, never a dangling tag.
  assert.equal(renderMarkdown("**open"), "<p>**open</p>");
  assert.equal(renderMarkdown("`unclosed"), "<p>`unclosed</p>");
  assert.equal(renderMarkdown("[label]"), "<p>[label]</p>");
});

test("unordered and ordered lists render as ul and ol, with continuations flattened", () => {
  assert.equal(
    renderMarkdown("- one\n- **two**"),
    "<ul><li>one</li><li><strong>two</strong></li></ul>",
  );
  assert.equal(
    renderMarkdown("1. first\n2) second"),
    "<ol><li>first</li><li>second</li></ol>",
  );
  assert.equal(
    renderMarkdown("- one\n  continued\n- two"),
    "<ul><li>one\ncontinued</li><li>two</li></ul>",
  );
  // Nested indentation is flattened to one level, and a different marker starts a new list.
  assert.equal(
    renderMarkdown("- one\n  - nested"),
    "<ul><li>one</li><li>nested</li></ul>",
  );
  assert.equal(
    renderMarkdown("- one\n1. two"),
    "<ul><li>one</li></ul><ol><li>two</li></ol>",
  );
});

test("fenced code blocks escape verbatim and never render markdown inside them", () => {
  assert.equal(
    renderMarkdown("before\n```js\n# not heading\n**not bold** <script>\n```\nafter"),
    "<p>before</p><pre><code># not heading\n**not bold** &lt;script&gt;</code></pre><p>after</p>",
  );
  // The info string is ignored, and a tilde fence is the same block.
  assert.equal(renderMarkdown("~~~text\na\n~~~"), "<pre><code>a</code></pre>");
  // An unclosed fence consumes to EOF and still closes its tags.
  assert.equal(renderMarkdown("```\ncode"), "<pre><code>code</code></pre>");
});

test("links allow only http(s), mailto and root-relative URLs", () => {
  assert.equal(
    renderMarkdown("[site](https://example.com/a?x=1&y=2)"),
    '<p><a href="https://example.com/a?x=1&amp;y=2" target="_blank" rel="noopener noreferrer">site</a></p>',
  );
  assert.equal(
    renderMarkdown("[site](http://example.com)"),
    '<p><a href="http://example.com" target="_blank" rel="noopener noreferrer">site</a></p>',
  );
  assert.equal(
    renderMarkdown("[mail](mailto:a@b.test)"),
    '<p><a href="mailto:a@b.test">mail</a></p>',
  );
  assert.equal(
    renderMarkdown("[home](/docs/a?b=1&c=2)"),
    '<p><a href="/docs/a?b=1&amp;c=2">home</a></p>',
  );
  // The label is rendered with the inline rules too.
  assert.equal(
    renderMarkdown("[**bold** link](/x)"),
    '<p><a href="/x"><strong>bold</strong> link</a></p>',
  );
});

test("blocked link schemes render only the visible label", () => {
  for (const url of [
    "javascript:alert",
    "data:text/html,hi",
    "vbscript:msgbox",
    "//evil.example/x",
    "relative/path",
  ]) {
    const html = renderMarkdown(`[click](${url})`);
    assert.equal(html, "<p>click</p>", url);
  }
});

test("raw HTML, ampersands and quotes are escaped everywhere", () => {
  assert.equal(
    renderMarkdown("<script>alert(1)</script>"),
    "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>",
  );
  assert.equal(
    renderMarkdown('<img src=x onerror="alert(1)">'),
    "<p>&lt;img src=x onerror=&quot;alert(1)&quot;&gt;</p>",
  );
  assert.equal(renderMarkdown("a & 'b' \"c\""), "<p>a &amp; &#39;b&#39; &quot;c&quot;</p>");
  assert.equal(renderMarkdown("# <b>x</b>"), "<h1>&lt;b&gt;x&lt;/b&gt;</h1>");
  assert.equal(renderMarkdown("[<b>](/x)"), '<p><a href="/x">&lt;b&gt;</a></p>');
  assert.equal(escapeHtml("<&>\"'"), "&lt;&amp;&gt;&quot;&#39;");
});

test("inline code is escaped and not scanned for bold or links", () => {
  assert.equal(
    renderMarkdown("`**bold** [x](https://example.com) <b>`"),
    "<p><code>**bold** [x](https://example.com) &lt;b&gt;</code></p>",
  );
});

test("CRLF and CR line endings normalise to LF", () => {
  assert.equal(renderMarkdown("# Hi\r\n\r\ntext\r\n- a\r- b"), "<h1>Hi</h1><p>text</p><ul><li>a</li><li>b</li></ul>");
});
