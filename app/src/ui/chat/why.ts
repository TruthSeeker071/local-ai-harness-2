// The "Why this model" popover under each answer: task evidence, pick reasons,
// memory fit, alternatives with scores and rejection reasons, team plan reasons.

import type { Decision, Reply } from "../../backend";
import { h, trapFocus } from "../dom";
import { fitLabel, fmtBytes, fmtTokens, fmtTps, powerLabel, taskLabel, thermalLabel } from "../format";
import { icon } from "../icons";
import { MACHINE } from "../machine";

let open: { el: HTMLElement; anchor: HTMLElement; cleanup: () => void } | null = null;

/** Closes the open popover, if any, and returns focus to its chip. */
export function closeWhy(restoreFocus = true): void {
  if (!open) return;
  const { el, anchor, cleanup } = open;
  open = null;
  cleanup();
  el.remove();
  anchor.setAttribute("aria-expanded", "false");
  if (restoreFocus && document.contains(anchor)) anchor.focus();
}

function section(title: string, ...body: (Node | null)[]): HTMLElement {
  return h("section", { class: "why-section" }, h("h3", { class: "why-h", text: title }), ...body.filter((b): b is Node => b !== null));
}

function bullets(items: string[]): HTMLElement | null {
  return items.length ? h("ul", { class: "why-list" }, items.map((t) => h("li", { text: t }))) : null;
}

function pct(n: number): string {
  return `${Math.round(n * 100)}`;
}

function content(d: Decision, reply: Reply | undefined, modelName: (id: string) => string): HTMLElement[] {
  const c = d.classification;
  const p = d.pick;
  const hw = d.hardware;
  const out: HTMLElement[] = [];

  const source = c.source === "rules" ? "from simple rules" : c.source === "router_model" ? "from the router model" : "a fallback guess";
  out.push(
    section(
      "Task",
      h("p", null, h("strong", { text: taskLabel(c.task) }), ` (${pct(c.confidence)}% sure, ${source})`),
      c.signals.length ? h("div", { class: "why-chips" }, c.signals.map((s) => h("span", { class: "why-chip", text: s }))) : null,
    ),
  );

  const notes = [...p.reasons];
  if (d.kept_loaded) notes.push("Kept the model that was already loaded: another scored a little higher, but switching means a reload.");
  if (p.thinking) notes.push("Thinking mode is on for this answer.");
  if (p.with_mmproj && !notes.some((r) => /vision|image/i.test(r))) notes.push("Uses its vision add-on to read images.");
  out.push(section("Why this model", bullets(notes)));

  const conditions: string[] = [];
  if (hw.power === "battery") conditions.push(powerLabel(hw.power, hw.battery_percent));
  if (hw.thermal !== "nominal") conditions.push(`Heat: ${thermalLabel(hw.thermal).toLowerCase()}`);
  out.push(
    section(
      "Memory",
      h(
        "p",
        null,
        `${fitLabel(p.fit)}. ${fmtTokens(p.context_tokens)} tokens of context. ${fmtBytes(hw.ai_budget_bytes)} of memory is available to AI on this ${MACHINE}.`,
        p.est_tokens_per_sec ? ` Expected speed about ${fmtTps(p.est_tokens_per_sec)}.` : "",
      ),
      conditions.length ? h("p", { class: "why-muted", text: `Conditions: ${conditions.join(", ")}.` }) : null,
    ),
  );

  if (p.alternatives.length) {
    const rows = p.alternatives.map((a) =>
      h(
        "tr",
        { class: a.rejected ? "rejected" : "" },
        h("td", { text: modelName(a.model_id) }),
        h("td", { class: "num", text: pct(a.score.total) }),
        h("td", { text: fitLabel(a.fit) }),
        h("td", { text: a.rejected ?? "scored lower" }),
      ),
    );
    out.push(
      section(
        "Alternatives",
        h(
          "div",
          { class: "table-wrap" },
          h(
            "table",
            { class: "why-table" },
            h("thead", null, h("tr", null, h("th", { scope: "col", text: "Model" }), h("th", { scope: "col", class: "num", text: "Score" }), h("th", { scope: "col", text: "Fit" }), h("th", { scope: "col", text: "Result" }))),
            h("tbody", null, h("tr", { class: "chosen" }, h("td", { text: modelName(p.model_id) }), h("td", { class: "num", text: pct(p.score.total) }), h("td", { text: fitLabel(p.fit) }), h("td", { text: "chosen" })), rows),
          ),
        ),
      ),
    );
  }

  const t = d.team;
  if (t.mode === "team") {
    const how = t.helpers_parallel > 1 ? `up to ${t.helpers_parallel} helpers at once` : "helpers take turns";
    out.push(
      section(
        "Team",
        h("p", null, `A lead plans and merges, ${how}, at most ${t.max_subtasks} parts.`, t.helper_model_id ? ` Helpers use ${modelName(t.helper_model_id)}.` : ""),
        bullets(t.reasons),
        t.limited_by ? h("p", { class: "why-muted", text: `Limited by: ${t.limited_by}.` }) : null,
      ),
    );
  } else {
    out.push(section("Team", bullets(t.reasons.length ? t.reasons : ["One model answers directly."])));
  }

  if (reply) {
    const parts = [
      reply.decode_tps ? `${fmtTps(reply.decode_tps)} writing` : "",
      reply.prompt_tps ? `${fmtTps(reply.prompt_tps)} reading` : "",
      `${reply.completion_tokens} tokens in ${reply.secs.toFixed(1)} s`,
    ].filter(Boolean);
    out.push(section("This answer", h("p", { text: parts.join(", ") })));
  }
  return out;
}

/** Opens the popover for `decision` next to `anchor`. A second click on the same chip closes it. */
export function openWhy(anchor: HTMLElement, decision: Decision, reply: Reply | undefined, modelName: (id: string) => string): void {
  if (open?.anchor === anchor) {
    closeWhy();
    return;
  }
  closeWhy(false);
  const title = `Why ${reply?.model_name ?? modelName(decision.pick.model_id)}`;
  const closeBtn = h("button", { class: "icon-btn", type: "button", "aria-label": "Close", onclick: () => closeWhy() }, icon("close", 16));
  const el = h(
    "div",
    { class: "popover why", role: "dialog", "aria-label": title, tabindex: "-1" },
    h("div", { class: "popover-head" }, h("h2", { class: "popover-title", text: title }), closeBtn),
    h("div", { class: "popover-body" }, content(decision, reply, modelName)),
  );
  document.body.appendChild(el);
  position(el, anchor);

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeWhy();
    }
  };
  const onDown = (e: MouseEvent) => {
    const t = e.target as Node;
    if (!el.contains(t) && !anchor.contains(t)) closeWhy(false);
  };
  const onResize = () => closeWhy(false);
  const untrap = trapFocus(el);
  document.addEventListener("keydown", onKey, true);
  document.addEventListener("mousedown", onDown, true);
  window.addEventListener("resize", onResize);
  open = {
    el,
    anchor,
    cleanup: () => {
      untrap();
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("resize", onResize);
    },
  };
  anchor.setAttribute("aria-expanded", "true");
  el.focus();
}

function position(el: HTMLElement, anchor: HTMLElement): void {
  const r = anchor.getBoundingClientRect();
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const width = Math.min(480, vw - 24);
  el.style.width = `${width}px`;
  const left = Math.max(12, Math.min(r.left, vw - width - 12));
  el.style.left = `${left}px`;
  const below = vh - r.bottom - 12;
  const above = r.top - 12;
  if (below >= 320 || below >= above) {
    el.style.top = `${r.bottom + 6}px`;
    el.style.maxHeight = `${Math.max(160, below - 6)}px`;
  } else {
    el.style.bottom = `${vh - r.top + 6}px`;
    el.style.maxHeight = `${Math.max(160, above - 6)}px`;
  }
}
