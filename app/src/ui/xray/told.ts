// X-ray tab 2, "What it was told": the labeled parts of the text the model read,
// how full its working memory was, what was left out, and the raw text.

import type { PromptPart, PromptPartKind, PromptXray } from "../../backend/v2types";
import { h } from "../dom";
import { note } from "./bits";
import { heading, section } from "./explain";
import type { TabCtx, TabView } from "./host";
import { fmtInt } from "./model";

/** Plain names for the kinds of parts, in the order the model reads them. */
export const PART_KINDS: Record<PromptPartKind, string> = {
  base: "The app's instructions",
  assistant: "Assistant",
  memory: "Memory notes",
  format: "Answer format",
  example: "Example",
  history: "Earlier message",
  file: "File",
  user: "Your message",
  data: "Other text",
};

/** Characters shown before "Show all". */
const PREVIEW = 600;

export function toldTab(ctx: TabCtx): TabView {
  const p = ctx.version.trace?.prompt ?? null;
  const el = h("div", { class: "xr-tab-body" });
  if (!p || !p.parts.length) {
    el.append(
      h("div", { class: "xr-lead" }, h("p", { text: "The text the model read was not recorded for this answer." })),
      note("Answers written before the X-ray existed, or ones that stopped before the model started, have no record of it."),
    );
    return { el };
  }
  const included = p.parts.filter((x) => x.included);
  const left = p.parts.filter((x) => !x.included);
  const partsTokens = included.reduce((n, x) => n + x.tokens, 0);
  el.append(
    h(
      "div",
      { class: "xr-lead" },
      h("p", null, `Before writing, the model read `, h("strong", { text: `${included.length} part${included.length === 1 ? "" : "s"}` }), `, about ${fmtInt(p.used_tokens)} word pieces in all.`),
      h("p", { class: "xr-lead-sub", text: "It remembers nothing between messages: this text is everything it was given for this answer. Everything else it knows, like general facts, comes from what it learned in training." }),
    ),
    section("Working memory", "context", gauge(p, included, partsTokens)),
    h("section", { class: "xr-section" }, heading("The parts, in reading order", "prompt"), h("ol", { class: "xr-parts" }, included.map((x) => partCard(x)))),
  );
  if (left.length) {
    el.append(section("Left out", "left_out", h("ul", { class: "xr-parts out" }, left.map((x) => partCard(x)))));
  }
  el.append(section("The raw text", "template", raw(p)));
  return { el };
}

function gauge(p: PromptXray, included: PromptPart[], partsTokens: number): HTMLElement {
  const cap = Math.max(1, p.context_tokens);
  const byKind = new Map<PromptPartKind, number>();
  for (const x of included) byKind.set(x.kind, (byKind.get(x.kind) ?? 0) + x.tokens);
  const segs: { key: string; label: string; tokens: number }[] = [...byKind.entries()].map(([k, n]) => ({ key: k, label: groupLabel(k), tokens: n }));
  const layout = Math.max(0, p.used_tokens - partsTokens);
  if (layout > 0) segs.push({ key: "layout", label: "Chat layout markers", tokens: layout });
  const used = Math.max(p.used_tokens, partsTokens);
  const share = Math.round((used / cap) * 100);
  return h(
    "div",
    { class: "xr-gauge" },
    h(
      "p",
      { class: "xr-gauge-sum" },
      "Used ",
      h("strong", { text: fmtInt(used) }),
      ` of ${fmtInt(cap)} word pieces of working memory (${share < 1 && used > 0 ? "under 1" : share}%)`,
      p.exact_tokens ? "." : ", counted roughly.",
      ` The rest, ${fmtInt(Math.max(0, cap - used))}, was room for the answer.`,
    ),
    h(
      "div",
      { class: "xr-gauge-bar", role: "img", "aria-label": `${share}% of the working memory used: ${segs.map((s) => `${s.label} ${fmtInt(s.tokens)}`).join(", ")}` },
      segs.map((s) => h("span", { class: `xr-gauge-seg p-${s.key}`, style: `width: ${Math.max(0.4, (s.tokens / cap) * 100).toFixed(2)}%`, title: `${s.label}: ${fmtInt(s.tokens)} word pieces` })),
    ),
    h(
      "ul",
      { class: "xr-legend" },
      segs.map((s) => h("li", null, h("span", { class: `xr-swatch p-${s.key}`, "aria-hidden": "true" }), h("span", { text: s.label }), h("span", { class: "xr-legend-val", text: fmtInt(s.tokens) }))),
      h("li", null, h("span", { class: "xr-swatch p-room", "aria-hidden": "true" }), h("span", { text: "Room for the answer" }), h("span", { class: "xr-legend-val", text: fmtInt(Math.max(0, cap - used)) })),
    ),
  );
}

function groupLabel(k: PromptPartKind): string {
  switch (k) {
    case "example":
      return "Examples";
    case "history":
      return "Earlier messages";
    case "file":
      return "Files";
    default:
      return PART_KINDS[k];
  }
}

function partCard(x: PromptPart): HTMLElement {
  const long = x.text.length > PREVIEW;
  const body = h("pre", { class: "xr-part-text", text: long ? `${x.text.slice(0, PREVIEW).trimEnd()} ...` : x.text });
  const head = h(
    "div",
    { class: "xr-part-head" },
    h("span", { class: `xr-swatch p-${x.kind}`, "aria-hidden": "true" }),
    x.label.toLowerCase() === PART_KINDS[x.kind].toLowerCase() ? null : h("span", { class: "xr-part-kind", text: PART_KINDS[x.kind] }),
    h("strong", { class: "xr-part-label", text: x.label }),
    h("span", { class: "xr-part-tokens", text: `${fmtInt(x.tokens)} word piece${x.tokens === 1 ? "" : "s"}` }),
  );
  let more: HTMLButtonElement | null = null;
  if (long) {
    more = h("button", { class: "link-btn", type: "button", "aria-expanded": "false" }, `Show all ${fmtInt(x.text.length)} characters`);
    const btn = more;
    btn.addEventListener("click", () => {
      const open = btn.getAttribute("aria-expanded") === "true";
      body.textContent = open ? `${x.text.slice(0, PREVIEW).trimEnd()} ...` : x.text;
      btn.setAttribute("aria-expanded", String(!open));
      btn.textContent = open ? `Show all ${fmtInt(x.text.length)} characters` : "Show less";
    });
  }
  return h("li", { class: `xr-part k-${x.kind}${x.included ? "" : " out"}` }, head, x.note ? h("p", { class: "xr-part-note", text: x.note }) : null, body, more);
}

function raw(p: PromptXray): HTMLElement {
  if (!p.rendered) return note("The exact raw text was not recorded for this answer; the parts above are what it was built from.");
  const pre = h("pre", { class: "xr-raw", tabindex: "0", "aria-label": "The raw text the model read", text: p.rendered });
  return h(
    "details",
    { class: "xr-more" },
    h("summary", null, "Show the raw text the model read"),
    h("p", { class: "xr-plain", text: "The markers like <|im_start|> tell the model who is speaking. The answer starts right after the last line." }),
    /<think>\s*<\/think>\s*$/.test(p.rendered) ? h("p", { class: "xr-plain", text: "The empty <think></think> at the end is an empty notes area: thinking was off, so the model answers directly." }) : null,
    pre,
  );
}
