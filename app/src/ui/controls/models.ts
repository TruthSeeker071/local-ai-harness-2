// "Models": which model to always use for a kind of message (pin), which
// models never to use (block), and model cards in plain words.

import type { Capability, ModelRow } from "../../backend";
import type { TaskKind } from "../../backend/types";
import { h } from "../dom";
import { fitLabel, fmtBytes } from "../format";
import { addModelButton } from "../models/add";
import { downloadBlock } from "../models/get";
import { manageModel } from "../models/manage";
import { modelsManager } from "../models/manager";
import { vicon } from "../views/icons";
import { shell } from "../views/shell";
import { liveSection, type Ctx, type LiveSection } from "./ctx";
import { optionLabel, TASKS, taskName, taskPhrase } from "./model";
import { hub } from "./store";
import { switchControl, uid } from "./widgets";
import { MACHINE } from "../machine";

const CAN: Record<Capability, string> = {
  chat: "everyday chat",
  code: "coding",
  vision: "reading images",
  reasoning: "careful reasoning",
  long_context: "long documents",
  tool_use: "using tools",
  multilingual: "many languages",
};

/** Models that answer messages (not the task router). */
export function answerModels(): ModelRow[] {
  return hub.models.filter((m) => !m.roles.includes("router"));
}

/** Whether `m` can take messages of kind `t` at all. */
function canDo(m: ModelRow, t: TaskKind): boolean {
  if (t === "vision") return m.capabilities.includes("vision");
  return true;
}

/** "writes about 50 word pieces a second (about 38 words)". */
export function speedWords(tps: number | null): string {
  if (tps === null) return "too big to run on this " + MACHINE;
  return `writes about ${Math.max(1, Math.round(tps))} word pieces a second (about ${Math.max(1, Math.round(tps * 0.75))} words)`;
}

/** Why a chosen model will not be used yet (shown under the select), or null. */
export function pinWarning(id: string): string | null {
  const m = hub.models.find((x) => x.id === id);
  if (!m) return null;
  if (m.fit === "no_fit") return `${m.name} does not fit this ${MACHINE}, so the app will keep picking automatically.`;
  if (!m.installed) return `${m.name} is not downloaded yet. Until it is, the app picks automatically. Use the Download button on its card under "The models" below.`;
  return null;
}

/** A model option; models too big for this Mac cannot be chosen (unless already chosen). */
export function modelOption(m: ModelRow, current: string | null): HTMLElement {
  return h("option", {
    value: m.id,
    text: optionLabel(m),
    selected: m.id === current,
    disabled: m.fit === "no_fit" && m.id !== current,
  });
}

function pinRow(ctx: Ctx, t: TaskKind): HTMLElement {
  const id = uid("pin");
  const cur = ctx.draft.models.pinned[t] ?? "";
  const sel = h(
    "select",
    { class: "select", id },
    h("option", { value: "", text: "Automatic", selected: cur === "" }),
    answerModels()
      .filter((m) => canDo(m, t))
      .map((m) => modelOption(m, cur)),
  );
  if (cur && !hub.models.some((m) => m.id === cur)) sel.append(h("option", { value: cur, text: cur, selected: true }));
  const warn = h("p", { class: "field-warn small", role: "status", id: `${id}-w` });
  const showWarn = () => {
    warn.textContent = pinWarning(sel.value) ?? "";
    warn.hidden = !warn.textContent;
  };
  showWarn();
  sel.addEventListener("change", () => {
    if (sel.value) ctx.draft.models.pinned[t] = sel.value;
    else delete ctx.draft.models.pinned[t];
    showWarn();
    ctx.changed(["models"]);
  });
  return h("div", { class: "pin-row" }, h("label", { for: id, class: "pin-label", text: taskName(t) }), sel, warn);
}

function modelCard(ctx: Ctx, m: ModelRow): HTMLElement {
  const blocked = ctx.draft.models.blocked.includes(m.id);
  const pinnedFor = TASKS.filter((t) => ctx.draft.models.pinned[t] === m.id);
  const good = m.capabilities.map((c) => CAN[c]).filter(Boolean);
  return h(
    "li",
    { class: `model-card${blocked ? " blocked" : ""}` },
    h(
      "div",
      { class: "model-card-head" },
      h("strong", { class: "model-card-name", text: m.name }),
      h("span", { class: `tag${m.installed ? " installed" : ""}`, text: m.installed ? "On this " + MACHINE : "Not downloaded" }),
      m.custom ? h("span", { class: "tag mine", text: "Your model" }) : null,
      m.is_default ? h("span", { class: "tag default", text: "Default" }) : null,
    ),
    h(
      "p",
      { class: "model-card-facts" },
      `${fmtBytes(m.size_bytes)}. ${fitLabel(m.fit)}. ${speedWords(m.est_tokens_per_sec)[0]!.toUpperCase()}${speedWords(m.est_tokens_per_sec).slice(1)}.`,
    ),
    good.length ? h("p", { class: "model-card-good" }, h("span", { class: "muted", text: "Good at: " }), good.join(", ")) : null,
    pinnedFor.length ? h("p", { class: "model-card-pins" }, h("span", { class: "muted", text: "Always used for: " }), pinnedFor.map(taskPhrase).join(", ")) : null,
    h(
      "details",
      { class: "mini-details" },
      h("summary", null, "Show details"),
      h(
        "dl",
        { class: "facts" },
        h("dt", { text: "Made by" }),
        h("dd", { text: m.vendor }),
        h("dt", { text: "Size" }),
        h("dd", { text: m.params_b > 0 ? `${m.params_b} billion parameters (the numbers it learned), ${fmtBytes(m.size_bytes)} on disk` : `${fmtBytes(m.size_bytes)} on disk` }),
        h("dt", { text: "Speed" }),
        h("dd", { text: m.est_tokens_per_sec === null ? "Does not fit" : `${Math.round(m.est_tokens_per_sec)} word pieces a second${m.speed_measured ? ", measured on this ${MACHINE}" : ", estimated"}` }),
        h("dt", { text: "License" }),
        h("dd", { text: m.license.name }),
        h("dt", { text: "Id" }),
        h("dd", { class: "mono", text: m.id }),
      ),
    ),
    m.unavailable_reason ? h("p", { class: "small warn-text", text: m.unavailable_reason }) : null,
    !m.installed && m.can_download ? downloadBlock(m) : null,
    m.custom && modelsManager.custom(m.id) ? manageModel(ctx.backend, modelsManager.custom(m.id)!, m.installed) : null,
    switchControl("Never use this model", blocked, (v) => {
      ctx.draft.models.blocked = ctx.draft.models.blocked.filter((x) => x !== m.id);
      if (v) ctx.draft.models.blocked.push(m.id);
      ctx.changed(["models"]);
    }),
  );
}

export function modelsSection(ctx: Ctx): LiveSection {
  return liveSection(
    {
      id: "models",
      title: "Models",
      lead: "The app picks a model for every message by itself. Here you can always use a particular model for one kind of message, or never use a model at all.",
      explain:
        "A model is the AI program that writes the answers. Bigger models usually write better answers but are slower and need more memory. Pinning a model means the app always uses it for that kind of message, as long as it fits this " + MACHINE + ". A blocked model is never used, even when it would score best.",
      onReset: () => {
        ctx.draft.models = { pinned: {}, blocked: [] };
        ctx.changed(["models"]);
      },
    },
    () => {
      const models = answerModels();
      return [
        h("h3", { class: "sub-title", text: "Always use a particular model" }),
        h("p", { class: "muted small", text: "Automatic is usually best: the app weighs your priorities for every message." }),
        h("div", { class: "pin-grid" }, TASKS.map((t) => pinRow(ctx, t))),
        h("h3", { class: "sub-title", text: "The models" }),
        h("p", { class: "model-add-line" }, addModelButton(ctx.backend), h("span", { class: "muted small", text: "Use a model file you already have, or one from a Hugging Face link. It then shows up here and can be chosen above." })),
        models.length
          ? h("ul", { class: "model-cards" }, models.map((m) => modelCard(ctx, m)))
          : h("p", { class: "empty-note", text: "The model list is not available yet." }),
        h(
          "p",
          { class: "sec-foot" },
          h("button", { class: "btn small", type: "button", onclick: () => shell.openSettings() }, vicon("gear", 14), "Download or remove models"),
          h("span", { class: "muted small", text: " in App settings." }),
        ),
      ];
    },
  );
}
