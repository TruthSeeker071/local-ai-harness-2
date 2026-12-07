// X-ray tab 1, "How it decided": the steps timeline, the scoreboard of every
// model the picker looked at, the memory plan and the engine settings.

import { getItButton } from "../models/get";
import { shell } from "../views/shell";
import type { EngineXray, MemoryXray, ScoreRow, Scoreboard, TraceStep } from "../../backend/v2types";
import { h } from "../dom";
import { fitLabel, taskLabel } from "../format";
import { detailList, meter, note } from "./bits";
import { section } from "./explain";
import type { TabCtx, TabView } from "./host";
import { decisionSteps, fmtGb, fmtInt, fmtMs, scoreboardFromDecision, showPiece, STEP_WORDS } from "./model";
import { MACHINE } from "../machine";

export function decidedTab(ctx: TabCtx): TabView {
  const { msg, version } = ctx;
  const branch = version.branch;
  const steps: TraceStep[] = branch ? (version.trace?.steps ?? branch.steps ?? []) : decisionSteps(msg);
  const original = msg.trace ?? null;
  let board: Scoreboard | null = original?.scoreboard ?? null;
  if ((!board || !board.rows.length) && msg.decision) board = scoreboardFromDecision(msg.decision, (id) => ctx.host.modelName(id));
  const memory = version.trace?.memory ?? original?.memory ?? null;
  const engine = version.trace?.engine ?? original?.engine ?? null;

  const el = h("div", { class: "xr-tab-body" }, lead(ctx, board, engine));
  if (steps.length) {
    el.append(section("The steps", "steps", timeline(steps)));
  } else {
    el.append(section("The steps", "steps", note("The steps were not recorded for this answer. It was probably written before the X-ray existed, or it stopped early.")));
  }
  if (board && board.rows.length) {
    const notes = [...(branch ? (version.trace?.scoreboard.notes ?? []) : []), ...board.notes];
    el.append(
      section(
        "Models it compared",
        "score",
        branch ? note("This comparison is from the original answer; the rewrite used the same model.") : null,
        notes.length ? h("ul", { class: "xr-bullets" }, notes.map((n) => h("li", { text: n }))) : null,
        scoreboard(board, ctx),
      ),
    );
  }
  if (memory) el.append(section("How memory was used", "memory", memoryBar(memory)));
  if (engine) el.append(section("Answer settings", "settings", engineInfo(engine)));
  return { el };
}

function lead(ctx: TabCtx, board: Scoreboard | null, engine: EngineXray | null): HTMLElement {
  const { msg, version } = ctx;
  const name = version.reply?.model_name ?? engine?.model_name ?? msg.reply?.model_name ?? (msg.decision ? ctx.host.modelName(msg.decision.pick.model_id) : "The model");
  const task = msg.reply?.task ?? msg.decision?.pick.task ?? board?.task ?? null;
  const lines: (HTMLElement | string)[] = [];
  const b = version.branch;
  if (b) {
    lines.push(
      h("p", null, h("strong", { text: name }), ` wrote this rewrite. It kept the answer up to the word "${showPiece(b.replaced)}", put "${showPiece(b.word)}" there instead, and carried on writing from that point.`),
    );
  } else {
    const choose = decisionSteps(msg).find((s) => s.kind === "choose");
    lines.push(h("p", null, h("strong", { text: name }), task ? ` answered this ${taskLabel(task)} request.` : " answered."));
    if (choose) lines.push(h("p", { class: "xr-lead-sub", text: choose.summary }));
    else if (msg.decision?.pick.reasons.length) lines.push(h("p", { class: "xr-lead-sub", text: msg.decision.pick.reasons.join(" ") }));
    const others = board ? board.rows.filter((r) => !r.chosen).length : 0;
    if (others) lines.push(h("p", { class: "xr-lead-sub", text: `It compared ${others + 1} models; the others are listed below with the reason each lost.` }));
  }
  return h("div", { class: "xr-lead" }, lines);
}

function timeline(steps: TraceStep[]): HTMLElement {
  return h(
    "ol",
    { class: "xr-steps" },
    steps.map((s, i) =>
      h(
        "li",
        { class: `xr-step k-${s.kind}` },
        h("span", { class: "xr-step-num", "aria-hidden": "true", text: String(i + 1) }),
        h(
          "div",
          { class: "xr-step-main" },
          h("div", { class: "xr-step-top" }, h("strong", { class: "xr-step-title", text: s.title || STEP_WORDS[s.kind] }), h("span", { class: "xr-step-ms", text: fmtMs(s.ms) })),
          h("p", { class: "xr-step-sum", text: s.summary }),
          s.details.length ? h("details", { class: "xr-more" }, h("summary", null, "Show details"), detailList(s.details)) : null,
        ),
      ),
    ),
  );
}

function badge(r: ScoreRow): HTMLElement {
  if (r.chosen) return h("span", { class: "xr-badge chosen", text: "Chosen" });
  if (r.rejected) return h("span", { class: "xr-badge out", text: "Ruled out" });
  return h("span", { class: "xr-badge", text: "Scored lower" });
}

function factorRows(r: ScoreRow): HTMLElement {
  return h(
    "ul",
    { class: "xr-factors" },
    r.factors.map((f) => {
      const bonus = f.value > 1;
      const val = bonus ? `${f.value.toFixed(2)} (bonus)` : f.value.toFixed(2);
      const w = Number.isInteger(f.weight) ? String(f.weight) : f.weight.toFixed(1);
      return h(
        "li",
        { class: `xr-factor${f.weight === 0 ? " ignored" : ""}` },
        h("span", { class: "xr-factor-label", text: f.label }),
        meter(f.value, `${f.label}: ${val} out of 1`),
        h("span", { class: "xr-factor-val", text: val }),
        h("span", { class: "xr-factor-w", title: "Weight: how much this mark counts (weight 2 means it counts twice)", text: f.weight === 0 ? "not counted (set to 0)" : `weight ${w}` }),
      );
    }),
  );
}

function why(r: ScoreRow): HTMLElement | null {
  const items = r.factors.filter((f) => f.explain);
  if (!items.length) return null;
  return h(
    "details",
    { class: "xr-more" },
    h("summary", null, "Why these marks"),
    h("dl", { class: "xr-dl" }, items.map((f) => [h("dt", { text: f.label }), h("dd", { text: f.explain })])),
  );
}

function qualityOf(r: ScoreRow): number {
  return r.factors.find((f) => f.key === "quality")?.value ?? 0;
}

function scoreboard(board: Scoreboard, ctx: TabCtx): HTMLElement {
  const best = Math.max(0.0001, ...board.rows.map((r) => r.total));
  const chosen = board.rows.find((r) => r.chosen);
  return h(
    "ol",
    { class: "xr-models", "aria-label": "Models compared, best first" },
    board.rows.map((r) => {
      const meta = [fitLabel(r.fit), r.tokens_per_sec ? `about ${fmtInt(r.tokens_per_sec)} word pieces a second here` : "", r.installed ? "downloaded" : "not downloaded"].filter(Boolean).join(" · ");
      const name = r.name || ctx.host.modelName(r.model_id);
      const total = r.rejected ? "no score" : `score ${r.total.toFixed(2)}`;
      const row = shell.store?.models.find((x) => x.id === r.model_id);
      // A model that would write better here but is not on this Mac: offer the download.
      const better = !!row && !r.installed && !row.installed && r.fit !== "no_fit" && !!chosen && qualityOf(r) > qualityOf(chosen) + 0.001;
      return h(
        "li",
        { class: `xr-model${r.chosen ? " chosen" : ""}${r.rejected ? " out" : ""}` },
        h("div", { class: "xr-model-head" }, h("strong", { class: "xr-model-name", text: name }), row?.custom ? h("span", { class: "tag mine", text: "Your model" }) : null, badge(r), h("span", { class: "xr-model-total", text: total })),
        r.rejected ? null : meter(r.total / best, `${name}: ${total}, compared with the best score`, "xr-total"),
        h("p", { class: "xr-model-meta", text: meta }),
        better && row
          ? h("div", { class: "xr-getit" }, h("span", { class: "muted small", text: "It should write better answers for this kind of message, but it is not downloaded." }), getItButton(row))
          : null,
        r.rejected ? h("p", { class: "xr-model-why", text: r.rejected }) : null,
        r.rejected ? h("details", { class: "xr-more" }, h("summary", null, "Show its marks"), factorRows(r), why(r)) : [factorRows(r), why(r)],
      );
    }),
  );
}

interface Seg {
  key: string;
  label: string;
  bytes: number;
}

function memoryBar(m: MemoryXray): HTMLElement {
  const conv = `Conversation memory, room for ${fmtInt(m.context_tokens)} word pieces${m.slots > 1 ? ` in each of ${m.slots} slots` : ""}`;
  const segs: Seg[] = [
    { key: "model", label: "The model", bytes: m.model_bytes },
    { key: "conv", label: conv, bytes: m.conversation_bytes },
    { key: "over", label: "The engine (overhead)", bytes: m.overhead_bytes },
    { key: "other", label: "Other AI work", bytes: m.other_bytes },
    { key: "free", label: "Free", bytes: Math.max(0, m.free_bytes) },
  ].filter((s) => s.bytes > 0 || s.key === "free");
  const total = Math.max(m.budget_bytes, segs.reduce((n, s) => n + s.bytes, 0));
  const used = m.budget_bytes - Math.max(0, m.free_bytes);
  return h(
    "div",
    { class: "xr-mem" },
    h("p", { class: "xr-mem-sum" }, h("strong", { text: `${fmtGb(used)} of ${fmtGb(m.budget_bytes)}` }), " this " + MACHINE + " lets AI use."),
    h(
      "div",
      { class: "xr-mem-bar", role: "img", "aria-label": segs.map((s) => `${s.label}: ${fmtGb(s.bytes)}`).join(", ") },
      segs.map((s) => h("span", { class: `xr-mem-seg m-${s.key}`, style: `width: ${((s.bytes / total) * 100).toFixed(2)}%`, title: `${s.label}: ${fmtGb(s.bytes)}` })),
    ),
    h(
      "ul",
      { class: "xr-legend" },
      segs.map((s) => h("li", null, h("span", { class: `xr-swatch m-${s.key}`, "aria-hidden": "true" }), h("span", { text: s.label }), h("span", { class: "xr-legend-val", text: fmtGb(s.bytes) }))),
    ),
    m.explain ? h("p", { class: "xr-plain", text: m.explain }) : null,
    m.free_bytes < 0 ? note("This plan used more than the budget, so other apps may have been pushed out of memory for a while.") : null,
  );
}

function dialValue(v: number | null | undefined, unset = "the model's default"): string {
  return v === null || v === undefined ? unset : String(Math.round(v * 1000) / 1000);
}

function engineInfo(e: EngineXray): HTMLElement {
  const s = e.sampling;
  const speed = [
    e.prompt_tokens ? `It read ${fmtInt(e.prompt_tokens)} word pieces${e.prompt_tps ? ` at about ${fmtInt(e.prompt_tps)} a second` : ""}` : "",
    e.completion_tokens ? `wrote ${fmtInt(e.completion_tokens)}${e.decode_tps ? ` at about ${fmtInt(e.decode_tps)} a second` : ""}` : "",
  ].filter(Boolean);
  const load = e.restarted ? `The engine started fresh with this model${e.load_secs ? ` (loading took ${e.load_secs.toFixed(1)} s)` : ""}.` : "The model was already loaded, so it started right away.";
  return h(
    "div",
    null,
    h("p", { class: "xr-plain", text: `${speed.length ? `${speed.join(" and ")}. ` : ""}${load}` }),
    h(
      "details",
      { class: "xr-more" },
      h("summary", null, "Show the settings"),
      detailList([
        { label: "Model", value: `${e.model_name} (${e.quant})`, explain: `File: ${e.model_file}` },
        { label: "Working memory", value: `${fmtInt(e.context_tokens)} word pieces${e.slots > 1 ? `, ${e.slots} slots` : ""}` },
        { label: "Creativity (temperature)", value: dialValue(s.temperature), explain: "Higher means more surprising word choices." },
        { label: "Focus (top-p)", value: dialValue(s.top_p), explain: "Only the likeliest words that together make up this share are considered." },
        { label: "Variety (top-k)", value: dialValue(s.top_k), explain: "At most this many candidate words are considered." },
        { label: "Repetition (repeat penalty)", value: dialValue(s.repeat_penalty) },
        { label: "Answer length (word pieces)", value: dialValue(s.max_tokens, "no limit") },
        { label: "Fixed seed", value: dialValue(s.seed, "off (a little randomness each time)") },
        { label: "Think first", value: e.thinking ? "on" : "off" },
        { label: "Brain dials", value: e.dials.length ? e.dials.map((d) => `${d.name} at ${d.strength > 0 ? "+" : ""}${d.strength}`).join(", ") : "none" },
      ]),
    ),
  );
}
