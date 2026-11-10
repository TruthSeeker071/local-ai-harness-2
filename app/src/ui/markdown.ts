// A small, safe Markdown renderer. It builds DOM nodes directly: model text only
// ever becomes text nodes (never parsed as HTML), and links are created only for
// http and https URLs. Supports fenced code (with a copy button), inline code,
// bold, italics, strikethrough, headings, lists, quotes, rules, tables and links.

import { copyText } from "./clipboard";
import { h } from "./dom";
import { icon } from "./icons";

/** Hooks the renderer needs from the app. */
export interface MarkdownOptions {
  /** Opens an http(s) link outside the app. */
  openLink(url: string): void;
}

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^`\s]*)[^`]*$/;
// Only the opening hashes: the text is trimmed by `headingText` in linear time
// (a pattern that also matched the closing hashes backtracked cubically on a
// long run of spaces and froze the window).
const HEADING = /^ {0,3}(#{1,6})\s/;
const RULE = /^ {0,3}([-*_])(\s*\1){2,}\s*$/;
const QUOTE = /^ {0,3}>\s?/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
const TABLE_SEP = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;
/** Quotes nested deeper than this show their remaining text as is (each level
 * recursed, and thousands of ">" overflowed the stack). */
const MAX_QUOTE_DEPTH = 16;

/** Renders Markdown into a fragment of safe DOM nodes. */
export function renderMarkdown(src: string, opts: MarkdownOptions): DocumentFragment {
  const frag = document.createDocumentFragment();
  renderBlocks(src.replace(/\r\n?/g, "\n").split("\n"), frag, opts);
  return frag;
}

function startsBlock(line: string, next: string | undefined): boolean {
  return (
    FENCE.test(line) ||
    HEADING.test(line) ||
    RULE.test(line) ||
    QUOTE.test(line) ||
    ITEM.test(line) ||
    (line.includes("|") && next !== undefined && TABLE_SEP.test(next) && next.includes("-"))
  );
}

function renderBlocks(lines: string[], parent: Node, opts: MarkdownOptions, depth = 0): void {
  let i = 0;
  while (i < lines.length) {
    const line = lines[i]!;
    if (line.trim() === "") {
      i++;
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence) {
      const marker = fence[1]!;
      const closing = new RegExp(`^ {0,3}${marker.charAt(0)}{${marker.length},}\\s*$`);
      const body: string[] = [];
      i++;
      let closed = false;
      while (i < lines.length) {
        const l = lines[i]!;
        if (closing.test(l)) {
          closed = true;
          i++;
          break;
        }
        body.push(l);
        i++;
      }
      parent.appendChild(codeBlock(body.join("\n"), fence[2] ?? "", closed));
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      const level = heading[1]!.length;
      const tag = (`h${Math.min(6, level + 1)}`) as "h2" | "h3" | "h4" | "h5" | "h6";
      parent.appendChild(h(tag, { class: `md-h md-h${level}` }, inline(headingText(line.slice(heading[0].length)), opts)));
      i++;
      continue;
    }
    if (RULE.test(line)) {
      parent.appendChild(h("hr"));
      i++;
      continue;
    }
    if (QUOTE.test(line)) {
      const body: string[] = [];
      while (i < lines.length && QUOTE.test(lines[i]!)) {
        body.push(lines[i]!.replace(QUOTE, ""));
        i++;
      }
      const bq = h("blockquote");
      if (depth < MAX_QUOTE_DEPTH) renderBlocks(body, bq, opts, depth + 1);
      else bq.appendChild(h("p", { text: body.join("\n") }));
      parent.appendChild(bq);
      continue;
    }
    if (line.includes("|") && i + 1 < lines.length && TABLE_SEP.test(lines[i + 1]!) && lines[i + 1]!.includes("-")) {
      const rows: string[] = [line];
      i += 2;
      while (i < lines.length && lines[i]!.includes("|") && lines[i]!.trim() !== "") {
        rows.push(lines[i]!);
        i++;
      }
      parent.appendChild(table(rows, opts));
      continue;
    }
    if (ITEM.test(line)) {
      const block: string[] = [];
      const head = ITEM.exec(line)!;
      const headIndent = head[1]!.length;
      const headOrdered = /\d/.test(head[2]!);
      while (i < lines.length) {
        const l = lines[i]!;
        const item = ITEM.exec(l);
        // A top-level item with the other marker type starts a new list.
        if (item && block.length > 0 && item[1]!.length <= headIndent && /\d/.test(item[2]!) !== headOrdered) break;
        if (l.trim() === "") {
          const next = lines[i + 1];
          if (next !== undefined && (ITEM.test(next) || /^\s{2,}\S/.test(next))) {
            i++;
            continue;
          }
          break;
        }
        if (!ITEM.test(l) && !/^\s+\S/.test(l) && block.length > 0 && startsBlock(l, lines[i + 1])) break;
        if (!ITEM.test(l) && !/^\s/.test(l) && block.length > 0) {
          // A lazy continuation line of the previous item.
          block[block.length - 1] += `\n${l}`;
          i++;
          continue;
        }
        block.push(l);
        i++;
      }
      parent.appendChild(list(block, opts));
      continue;
    }
    const para: string[] = [];
    while (i < lines.length && lines[i]!.trim() !== "" && (para.length === 0 || !startsBlock(lines[i]!, lines[i + 1]))) {
      para.push(lines[i]!.trim());
      i++;
    }
    const p = h("p");
    para.forEach((l, n) => {
      if (n > 0) p.appendChild(h("br"));
      p.append(...inline(l, opts));
    });
    parent.appendChild(p);
  }
}

/** Heading text without outer spaces and closing hashes ("## Setup ##" gives
 * "Setup"), scanned from the end instead of with a backtracking pattern. */
function headingText(rest: string): string {
  const space = (c: string) => /\s/.test(c);
  let end = rest.length;
  while (end > 0 && space(rest.charAt(end - 1))) end--;
  while (end > 0 && rest.charAt(end - 1) === "#") end--;
  while (end > 0 && space(rest.charAt(end - 1))) end--;
  return rest.slice(0, end).trimStart();
}

function codeBlock(code: string, lang: string, closed: boolean): HTMLElement {
  const label = lang.replace(/[^\w+#.-]/g, "").slice(0, 24);
  const btn = h("button", { class: "code-copy", type: "button", "aria-label": "Copy code" }, icon("copy", 14), h("span", { text: "Copy" }));
  btn.addEventListener("click", async () => {
    const ok = await copyText(code);
    const span = btn.querySelector("span");
    if (span) span.textContent = ok ? "Copied" : "Copy failed";
    setTimeout(() => {
      if (span) span.textContent = "Copy";
    }, 1500);
  });
  return h(
    "div",
    { class: `code-block${closed ? "" : " streaming"}` },
    h("div", { class: "code-head" }, h("span", { class: "code-lang", text: label || "text" }), btn),
    h("pre", { tabindex: "0" }, h("code", { text: code })),
  );
}

function splitRow(row: string): string[] {
  let r = row.trim();
  if (r.startsWith("|")) r = r.slice(1);
  if (r.endsWith("|") && !r.endsWith("\\|")) r = r.slice(0, -1);
  const cells: string[] = [];
  let cur = "";
  for (let i = 0; i < r.length; i++) {
    const c = r.charAt(i);
    if (c === "\\" && r.charAt(i + 1) === "|") {
      cur += "|";
      i++;
    } else if (c === "|") {
      cells.push(cur.trim());
      cur = "";
    } else {
      cur += c;
    }
  }
  cells.push(cur.trim());
  return cells;
}

function table(rows: string[], opts: MarkdownOptions): HTMLElement {
  const header = splitRow(rows[0]!);
  const t = h("table");
  t.appendChild(h("thead", null, h("tr", null, header.map((c) => h("th", { scope: "col" }, inline(c, opts))))));
  const tbody = h("tbody");
  for (const r of rows.slice(1)) {
    const cells = splitRow(r);
    tbody.appendChild(h("tr", null, header.map((_, n) => h("td", null, inline(cells[n] ?? "", opts)))));
  }
  t.appendChild(tbody);
  return h("div", { class: "table-wrap" }, t);
}

interface ListFrame {
  indent: number;
  el: HTMLOListElement | HTMLUListElement;
  ordered: boolean;
}

/**
 * Matches the list item on the first line of a block entry. Later lines are
 * lazy continuations ("- a\nb") and are kept in the item text, after a "\n".
 */
function itemOf(raw: string): RegExpExecArray | null {
  const nl = raw.indexOf("\n");
  const m = ITEM.exec(nl < 0 ? raw : raw.slice(0, nl));
  if (m && nl >= 0) m[3] += raw.slice(nl);
  return m;
}

function list(block: string[], opts: MarkdownOptions): HTMLElement {
  const first = itemOf(block[0]!)!;
  const root = makeList(first[2]!);
  const stack: ListFrame[] = [{ indent: first[1]!.length, el: root, ordered: /\d/.test(first[2]!) }];
  let lastLi: HTMLLIElement | null = null;
  for (const raw of block) {
    const m = itemOf(raw);
    if (!m) {
      if (lastLi) {
        lastLi.appendChild(h("br"));
        lastLi.append(...inline(raw.trim(), opts));
      }
      continue;
    }
    const indent = m[1]!.length;
    const ordered = /\d/.test(m[2]!);
    let top = stack[stack.length - 1]!;
    if (indent > top.indent + 1 && lastLi) {
      const nested = makeList(m[2]!);
      lastLi.appendChild(nested);
      stack.push({ indent, el: nested, ordered });
    } else {
      while (stack.length > 1 && indent < top.indent) {
        stack.pop();
        top = stack[stack.length - 1]!;
      }
    }
    const li = h("li");
    const [firstLine, ...rest] = m[3]!.split("\n");
    li.append(...inline(firstLine ?? "", opts));
    for (const r of rest) {
      li.appendChild(h("br"));
      li.append(...inline(r.trim(), opts));
    }
    stack[stack.length - 1]!.el.appendChild(li);
    lastLi = li;
  }
  return root;
}

function makeList(marker: string): HTMLOListElement | HTMLUListElement {
  if (/\d/.test(marker)) {
    const start = parseInt(marker, 10);
    const ol = h("ol");
    if (start !== 1) ol.start = start;
    return ol;
  }
  return h("ul");
}

function safeUrl(url: string): string | null {
  try {
    const u = new URL(url);
    return u.protocol === "http:" || u.protocol === "https:" ? u.href : null;
  } catch {
    return null;
  }
}

function link(textSrc: string | Node[], url: string, opts: MarkdownOptions): Node {
  const label = typeof textSrc === "string" ? [document.createTextNode(textSrc)] : textSrc;
  const href = safeUrl(url);
  if (!href) return h("span", { class: "md-badlink" }, label);
  const a = h("a", { href, target: "_blank", rel: "noopener noreferrer", title: href }, label);
  a.addEventListener("click", (e) => {
    e.preventDefault();
    opts.openLink(href);
  });
  return a;
}

/** Inline Markdown to nodes. Exported for single-line labels. */
export function inline(src: string, opts: MarkdownOptions): Node[] {
  const out: Node[] = [];
  let buf = "";
  let i = 0;
  const flush = () => {
    if (buf) out.push(document.createTextNode(buf));
    buf = "";
  };
  while (i < src.length) {
    const c = src.charAt(i);
    if (c === "\\" && i + 1 < src.length && /[\\`*_{}[\]()#+\-.!|~>]/.test(src.charAt(i + 1))) {
      buf += src.charAt(i + 1);
      i += 2;
      continue;
    }
    if (c === "`") {
      const run = /^`+/.exec(src.slice(i))![0];
      const close = src.indexOf(run, i + run.length);
      if (close !== -1) {
        flush();
        let code = src.slice(i + run.length, close);
        if (code.startsWith(" ") && code.endsWith(" ") && code.trim() !== "") code = code.slice(1, -1);
        out.push(h("code", { class: "md-code", text: code }));
        i = close + run.length;
        continue;
      }
      buf += run;
      i += run.length;
      continue;
    }
    if (c === "[") {
      const m = /^\[((?:[^\]\n\\]|\\.)*)\]\(\s*<?([^\s()<>]+(?:\([^\s()<>]*\))?)>?(?:\s+"[^"]*")?\s*\)/.exec(src.slice(i));
      if (m) {
        flush();
        out.push(link(inline(m[1]!, opts), m[2]!, opts));
        i += m[0].length;
        continue;
      }
    }
    if (c === "h" && (i === 0 || /[\s(*_[]/.test(src.charAt(i - 1))) && /^https?:\/\//.test(src.slice(i, i + 8))) {
      const m = /^https?:\/\/[^\s<>"'`]+/.exec(src.slice(i));
      if (m) {
        let url = m[0].replace(/[.,;:!?'"*_]+$/, "");
        if (url.endsWith(")") && !url.includes("(")) url = url.slice(0, -1);
        flush();
        out.push(link(url, url, opts));
        i += url.length;
        continue;
      }
    }
    if (c === "*" || c === "_") {
      const wordInside = c === "_" && i > 0 && /[A-Za-z0-9]/.test(src.charAt(i - 1));
      if (!wordInside && src.startsWith(c + c, i) && i + 2 < src.length && !/\s/.test(src.charAt(i + 2))) {
        const close = src.indexOf(c + c, i + 2);
        if (close > i + 2 && !/\s/.test(src.charAt(close - 1))) {
          flush();
          out.push(h("strong", null, inline(src.slice(i + 2, close), opts)));
          i = close + 2;
          continue;
        }
      } else if (!wordInside && src.charAt(i + 1) !== c && i + 1 < src.length && !/\s/.test(src.charAt(i + 1))) {
        let j = i + 1;
        let found = -1;
        while (j < src.length) {
          j = src.indexOf(c, j);
          if (j === -1) break;
          if (src.charAt(j + 1) === c || src.charAt(j - 1) === c) {
            j += 2;
            continue;
          }
          if (!/\s/.test(src.charAt(j - 1)) && !(c === "_" && /[A-Za-z0-9]/.test(src.charAt(j + 1)))) {
            found = j;
            break;
          }
          j++;
        }
        if (found > i + 1) {
          flush();
          out.push(h("em", null, inline(src.slice(i + 1, found), opts)));
          i = found + 1;
          continue;
        }
      }
    }
    if (c === "~" && src.startsWith("~~", i)) {
      const close = src.indexOf("~~", i + 2);
      if (close > i + 2) {
        flush();
        out.push(h("del", null, inline(src.slice(i + 2, close), opts)));
        i = close + 2;
        continue;
      }
    }
    buf += c;
    i++;
  }
  flush();
  return out;
}
