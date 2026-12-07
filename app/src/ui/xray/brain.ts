// X-ray tab 5, "Brain scan": pick the moment to look at (the start of the answer
// or just before a chosen word), then mount the brain scan view for it.

import type { BrainTarget } from "../../backend/v2types";
import { mountBrainScan } from "../brain/scan";
import { h, newId } from "../dom";
import { note } from "./bits";
import { section } from "./explain";
import type { TabCtx, TabView } from "./host";
import { isBlank, isFormatting, scannablePrompt, showPiece, wordOfPiece } from "./model";
import { MACHINE } from "../machine";

/** Words offered in the picker (the scan looks at one moment; later words rarely matter more). */
const PICKABLE = 300;

/** The scan's target: the question, the answer before word `at` (or none), the model and its dials. */
export function brainTarget(ctx: TabCtx, at: number | null): BrainTarget {
  const v = ctx.version;
  const toks = v.tokens;
  const engine = v.trace?.engine ?? ctx.msg.trace?.engine ?? null;
  const modelId = v.reply?.model_id ?? engine?.model_id ?? ctx.msg.reply?.model_id ?? ctx.msg.decision?.pick.model_id ?? "";
  const before = at === null ? "" : toks.length ? toks.slice(0, at).map((t) => t.text).join("") : "";
  return {
    model_id: modelId,
    message: ctx.host.question(ctx.msg),
    answer_so_far: before,
    positions: null,
    top_k: 5,
    dials: (engine?.dials ?? []).map((d) => [d.dial_id, d.strength] as [string, number]),
    prompt: scannablePrompt(v.trace ?? ctx.msg.trace ?? null, v.branch ? v.text.slice(0, v.branch.prefixChars) : ""),
  };
}

export function brainTab(ctx: TabCtx): TabView {
  const toks = ctx.version.tokens;
  const el = h("div", { class: "xr-tab-body" });
  const out = h("div", { class: "xr-brain-out" });
  let cleanup: (() => void) | null = null;
  const stop = (): void => {
    cleanup?.();
    cleanup = null;
  };

  el.append(
    h(
      "div",
      { class: "xr-lead" },
      h("p", null, h("strong", { text: "Experimental. " }), "Looks inside the model at one moment of writing: just before it wrote the word you pick."),
      h(
        "p",
        { class: "xr-lead-sub", text: "It shows how much each layer (processing step) changed the model's internal numbers, and which word the model would have written if it had stopped at that layer. It measures numbers, not thoughts or feelings." },
      ),
    ),
  );

  const selId = `xr-brain-word-${newId()}`;
  const select = h("select", { id: selId, class: "xr-select" });
  select.append(h("option", { value: "start" }, "The first word of the answer"));
  let count = 0;
  const pieces = toks.map((t) => t.text);
  toks.forEach((t, i) => {
    // Formatting marks ("**") are not offered: the chat does not show them as words.
    if (i === 0 || isBlank(t.text) || isFormatting(t.text) || count >= PICKABLE) return;
    count++;
    const whole = wordOfPiece(pieces, i);
    const label = `Word piece ${i + 1}: "${showPiece(t.text)}"${whole ? ` (part of "${whole}")` : ""}`;
    select.append(h("option", { value: String(i) }, label));
  });
  if (ctx.word !== null && ctx.word > 0 && select.querySelector(`option[value="${ctx.word}"]`)) select.value = String(ctx.word);

  const at = (): number | null => (select.value === "start" ? null : Number(select.value));
  const preview = h("p", { class: "xr-plain" });
  const describe = (): void => {
    const i = at();
    const t = brainTarget(ctx, i);
    const word = i === null ? (toks.find((x) => !isBlank(x.text))?.text ?? null) : (toks[i]?.text ?? null);
    const name = ctx.host.modelName(t.model_id);
    const given = t.prompt
      ? "the exact text it read for this answer (the app's instructions, any assistant, memory notes, examples, earlier messages and your message)"
      : "only your message (not the app's instructions, assistant, memory notes or earlier messages, so its numbers can differ from the answer's)";
    preview.textContent =
      i === null
        ? `The scan gives ${name} ${given} and looks at the moment it chose the first word of its answer${word ? ` ("${showPiece(word)}")` : ""}.`
        : `The scan gives ${name} ${given}, plus the answer up to just before "${showPiece(word ?? "")}", then looks at the moment it chose that word.`;
  };
  select.addEventListener("change", describe);
  describe();

  const run = h("button", { class: "btn primary", type: "button" }, "Run the brain scan");
  run.addEventListener("click", () => {
    stop();
    out.replaceChildren();
    const target = brainTarget(ctx, at());
    if (!target.model_id) {
      out.append(note("The model that wrote this answer is not known, so it cannot be scanned."));
      return;
    }
    try {
      cleanup = mountBrainScan(out, ctx.host.backend, target);
    } catch (e) {
      out.append(note(`The brain scan could not start: ${e instanceof Error ? e.message : String(e)}`));
    }
  });

  el.append(
    section(
      "Choose the moment",
      "brain",
      h("div", { class: "xr-brain-pick" }, h("label", { for: selId, text: "Look at" }), select, run),
      preview,
      h("p", { class: "xr-note", text: "It runs the model again on this " + MACHINE + ", which takes a few seconds (longer if the model has to load first)." }),
      ctx.version.status === "streaming" ? note("This version is still being written; the scan uses what is there so far.") : null,
    ),
    out,
    section("How to read it", "lens", h("p", { class: "xr-plain", text: "Early layers usually guess odd or generic words; the word the model finally wrote tends to appear in the later layers. A layer with high activity changed the internal numbers a lot. None of this says why the model wrote what it did, only in which layers the choice took shape." })),
  );

  // Coming from "Brain scan at this word": the person already chose, so start.
  if (ctx.word !== null) queueMicrotask(() => run.click());
  return { el, cleanup: stop };
}
