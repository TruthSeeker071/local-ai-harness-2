// X-ray tab 3, "Its notes": the model's notes to itself when thinking mode was
// on, or why it was off.

import { h } from "../dom";
import { taskLabel } from "../format";
import { note } from "./bits";
import { section } from "./explain";
import type { TabCtx, TabView } from "./host";
import { aOrAn, fmtInt } from "./model";

export function thinkingTab(ctx: TabCtx): TabView {
  const { msg, version } = ctx;
  const t = version.trace;
  const text = (t?.thinking ?? (version.index === 0 ? msg.reasoning : "")) || "";
  const on = t ? t.engine.thinking : text.length > 0;
  const mode = t?.engine.sampling.thinking ?? null;
  const task = msg.reply?.task ?? msg.decision?.pick.task ?? null;
  const el = h("div", { class: "xr-tab-body" });

  if (text.trim()) {
    const words = (text.match(/\S+/g) ?? []).length;
    el.append(
      h(
        "div",
        { class: "xr-lead" },
        h("p", null, "Thinking was ", h("strong", { text: "on" }), `. Before answering, the model wrote about ${fmtInt(words)} words of notes to itself.`),
        h("p", { class: "xr-lead-sub", text: "These notes are text the model generated, like a rough draft. They often show how it broke the problem down, but they are not a recording of its inner workings and can contain mistakes." }),
      ),
      section("The notes", "thinking", h("div", { class: "xr-thinking", tabindex: "0", role: "region", "aria-label": "The model's notes", text: text.trim() })),
    );
    return { el };
  }

  let why: string;
  if (version.branch) why = "Rewrites go straight on from the word you chose, so they never think first.";
  else if (mode === "off") why = "You turned thinking off in Controls (How it writes, Think first), so the model answered directly.";
  else if (on) why = "Thinking was on, but the model wrote no notes before its answer. Small models sometimes skip them when a question is easy.";
  else if (mode === "on") why = "Thinking was set to always on, but this model cannot think first, so it answered directly.";
  else if (t || task) {
    why = `Thinking is on "automatic": the app turns it on for reasoning tasks such as math, logic and planning, where it helps most. This looked like ${task ? `${aOrAn(taskLabel(task))} ${taskLabel(task)} request` : "a different kind of request"}, so the model answered directly, which is faster.`;
  } else why = "No thinking was recorded for this answer.";

  el.append(
    h("div", { class: "xr-lead" }, h("p", null, "Thinking was ", h("strong", { text: on && !version.branch ? "on, with no notes" : "off" }), " for this answer."), h("p", { class: "xr-lead-sub", text: why })),
    section("What thinking mode is", "thinking", h("p", { class: "xr-plain", text: "With thinking on, a model first writes notes to itself (hidden in the chat unless you turn on \"Show those notes under answers\" in App settings, under Think first), then the answer. It helps with problems that need several steps and costs extra time: often a few seconds, sometimes much more." })),
  );
  if (!t) el.append(note("This answer has no X-ray record, so the setting it used is not known."));
  return { el };
}
