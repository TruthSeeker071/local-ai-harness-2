// The Markdown renderer gets model text, which prompt injection can shape: it
// must never produce markup, script, or URLs other than http(s), and hostile
// shapes must not freeze or crash the window. Run with `npm test`.

import { elements } from "./fake-dom.mjs";
import assert from "node:assert/strict";
import { test } from "node:test";
import { renderMarkdown } from "../src/ui/markdown.ts";

const opened = [];
const render = (src) => renderMarkdown(src, { openLink: (url) => opened.push(url) });

test("model text never becomes markup, script or a non-http link", () => {
  const src = [
    '<img src=x onerror="alert(1)"> <script>alert(1)</script> <a href="javascript:alert(1)">x</a>',
    "[click](javascript:alert(1)) [data](data:text/html,<b>x</b>) [file](file:///etc/passwd) [ok](https://example.com/a?b=1)",
    "Plain https://example.org/x and javascript:alert(2) and <style>body{}</style>",
    "| a | b |",
    "| --- | --- |",
    '| <iframe src="https://evil"> | [t](vbscript:x) |',
    "```html",
    "<script>alert(3)</script>",
    "```",
  ].join("\n");
  const frag = render(src);
  const els = elements(frag);
  const allowed = new Set(["P", "BR", "A", "SPAN", "CODE", "PRE", "DIV", "BUTTON", "SVG", "PATH", "TABLE", "THEAD", "TBODY", "TR", "TH", "TD"]);
  for (const el of els) {
    assert.ok(allowed.has(el.tagName), `unexpected <${el.tagName}>`);
    for (const name of el.attributes.keys()) {
      assert.ok(!name.startsWith("on") && name !== "style" && name !== "src", `<${el.tagName} ${name}>`);
    }
  }
  const links = els.filter((el) => el.tagName === "A").map((a) => a.getAttribute("href"));
  assert.deepEqual(links, ["https://example.com/a?b=1", "https://example.org/x"]);
  assert.ok(frag.textContent.includes("<script>alert(1)</script>"), "markup stays visible text");
  assert.ok(frag.textContent.includes("<script>alert(3)</script>"), "code stays visible text");
});

test("headings drop closing hashes and outer spaces", () => {
  const heads = elements(render("# Title\n## Setup ##\n###   Spaced   #  \n#   \n####### seven")).filter((el) => /^H\d$/.test(el.tagName));
  assert.deepEqual(
    heads.map((el) => [el.tagName, el.textContent]),
    [
      ["H2", "Title"],
      ["H3", "Setup"],
      ["H4", "Spaced"],
      ["H2", ""],
    ],
  );
});

test("a heading with a long run of spaces renders at once", () => {
  // The old heading pattern backtracked cubically: 2,000 spaces took about 4 s,
  // and the answer re-renders on every frame while it streams.
  const line = `# Title${" ".repeat(20000)}end`;
  const started = performance.now();
  const heads = elements(render(`${line}\ntext\n${line} ##`)).filter((el) => el.tagName === "H2");
  const ms = performance.now() - started;
  assert.ok(ms < 1000, `took ${ms.toFixed(0)} ms`);
  assert.deepEqual(
    heads.map((el) => el.textContent),
    [`Title${" ".repeat(20000)}end`, `Title${" ".repeat(20000)}end`],
  );
});

test("deeply nested quotes do not overflow the stack", () => {
  // 6,000 ">" used to throw "Maximum call stack size exceeded", so the answer
  // (and the conversation holding it) could not be shown.
  const frag = render(`${">".repeat(20000)} deep`);
  const quotes = elements(frag).filter((el) => el.tagName === "BLOCKQUOTE");
  assert.ok(quotes.length > 1 && quotes.length <= 32, `${quotes.length} levels`);
  assert.ok(frag.textContent.includes("deep"));
});

test("a list item followed by an unindented line renders (no crash)", () => {
  for (const [src, tag, items] of [
    ["- a\nb", "UL", ["ab"]],
    ["1. a\n2", "OL", ["a2"]],
    ["1. first\n2. sec\nond", "OL", ["first", "second"]],
  ]) {
    const els = elements(render(src));
    assert.ok(els.some((el) => el.tagName === tag), `${JSON.stringify(src)} renders a list`);
    assert.deepEqual(
      els.filter((el) => el.tagName === "LI").map((el) => el.textContent),
      items,
      JSON.stringify(src),
    );
  }
});
