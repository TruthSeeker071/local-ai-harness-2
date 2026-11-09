// "Look inside" tab of the brain screen: type a message and the start of an
// answer, pick a model, and run a brain scan on it (the same view the X-ray
// drawer shows for an answer).

import type { Backend, ModelRow } from "../../backend";
import type { BrainTarget, Dial } from "../../backend/v2types";
import { h, setChildren } from "../dom";
import { icon } from "../icons";
import { chatModels, getControls } from "./data";
import { helpButton } from "./explain";
import { errText } from "./run";
import { mountBrainScan } from "./scan";
import { signed } from "./words";

interface Preset {
  label: string;
  message: string;
  answer: string;
}

const PRESETS: Preset[] = [
  { label: "The capital of France is", message: "What is the capital of France? Answer in one sentence.", answer: "The capital of France is" },
  { label: "Once upon a", message: "Tell me a very short fairy tale.", answer: "Once upon a" },
  { label: "2 + 2 =", message: "What is 2 + 2?", answer: "2 + 2 =" },
  { label: "The first word of an answer", message: "What is the tallest mountain in the world?", answer: "" },
];

/** Kept while the app runs, so coming back shows the same text. */
const form = { model: "", message: PRESETS[0]!.message, answer: PRESETS[0]!.answer, dial: "", strength: 0 };

/** Mounts the tab; returns a cleanup function. */
export function mountLookInside(el: HTMLElement, backend: Backend): () => void {
  let scanOff: (() => void) | null = null;
  let destroyed = false;
  const result = h("div", { class: "bx-look-result" });

  const render = (models: ModelRow[], dials: Dial[]) => {
    const list = chatModels(models);
    if (!list.some((m) => m.id === form.model)) form.model = list[0]?.id ?? "";
    const model = h("select", { class: "bx-select", id: "bx-li-model" }, list.map((m) => h("option", { value: m.id, text: m.name }))) as HTMLSelectElement;
    model.value = form.model;
    const message = h("textarea", { class: "bx-input", id: "bx-li-msg", rows: "2" }) as HTMLTextAreaElement;
    message.value = form.message;
    const answer = h("input", { class: "bx-input", id: "bx-li-ans", type: "text", value: form.answer, autocomplete: "off" }) as HTMLInputElement;
    const dialSel = h("select", { class: "bx-select", id: "bx-li-dial" }) as HTMLSelectElement;
    const strength = h("input", { type: "range", min: "-4", max: "4", step: "0.1", class: "bx-slider", id: "bx-li-s", "aria-label": "Dial strength during the scan" }) as HTMLInputElement;
    const sval = h("output", { class: "bx-strength-val", for: "bx-li-s" });
    const dialRow = h("div", { class: "bx-strength-row" }, strength, sval);
    const note = h("p", { class: "muted small" });
    const scanBtn = h("button", { class: "btn primary", type: "button" }, "Scan");

    const fillDials = () => {
      const mine = dials.filter((d) => d.model_id === model.value);
      setChildren(dialSel, h("option", { value: "", text: "None" }), mine.map((d) => h("option", { value: d.id, text: d.name })));
      if (!mine.some((d) => d.id === form.dial)) form.dial = "";
      dialSel.value = form.dial;
      const d = mine.find((x) => x.id === form.dial);
      if (d && !form.strength) form.strength = d.recommended_strength;
      strength.value = String(form.strength);
      sval.textContent = signed(form.strength);
      dialRow.hidden = !d;
      dialSel.disabled = mine.length === 0;
      const big = /9b|14b|27b|35b/i.test(model.value);
      note.textContent = `${mine.length === 0 ? "No brain dials are built for this model yet. " : ""}${big ? "Scanning a bigger model may pause the chat for a few seconds to make room in memory." : "Takes a few seconds."}`;
    };
    model.addEventListener("change", () => {
      form.model = model.value;
      fillDials();
    });
    message.addEventListener("input", () => (form.message = message.value));
    answer.addEventListener("input", () => (form.answer = answer.value));
    dialSel.addEventListener("change", () => {
      form.dial = dialSel.value;
      form.strength = dials.find((d) => d.id === form.dial)?.recommended_strength ?? 0;
      fillDials();
    });
    strength.addEventListener("input", () => {
      form.strength = Number(strength.value);
      sval.textContent = signed(form.strength);
    });
    fillDials();

    const presets = PRESETS.map((p) =>
      h(
        "button",
        {
          class: "bx-template",
          type: "button",
          onclick: () => {
            form.message = p.message;
            form.answer = p.answer;
            message.value = p.message;
            answer.value = p.answer;
          },
        },
        p.label,
      ),
    );

    const run = () => {
      if (!form.model) return;
      if (!form.message.trim() && !form.answer.trim()) {
        message.focus();
        return;
      }
      scanOff?.();
      const target: BrainTarget = {
        model_id: form.model,
        message: form.message.trim(),
        answer_so_far: form.answer.replace(/\s+$/, ""),
        positions: null,
        top_k: 5,
        dials: form.dial ? [[form.dial, Math.round(form.strength * 10) / 10]] : [],
      };
      scanOff = mountBrainScan(result, backend, target);
      result.scrollIntoView({ block: "start", behavior: "smooth" });
    };
    scanBtn.addEventListener("click", run);

    setChildren(
      el,
      h(
        "section",
        { class: "bx-look card", "aria-labelledby": "bx-li-t" },
        h("h2", { id: "bx-li-t", class: "bx-h2", tabindex: "-1" }, "Look inside the model ", helpButton("layer")),
        h("p", { class: "bx-sub", text: "Give the model a message and the start of its answer. The scan shows how much each layer changes each word, and what the model would write next if it stopped at each layer. It measures the model's numbers; it does not read thoughts." }),
        list.length === 0
          ? h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: "No chat model is installed. Download one in Settings to scan it." }))
          : null,
        h("div", { class: "bx-field" }, h("span", { class: "bx-field-label", id: "bx-li-p" }, "Try an example"), h("div", { class: "bx-templates", role: "group", "aria-labelledby": "bx-li-p" }, presets)),
        h(
          "div",
          { class: "bx-look-grid" },
          h("label", { class: "bx-field", for: "bx-li-msg" }, h("span", { class: "bx-field-label", text: "Message" }), message),
          h("label", { class: "bx-field", for: "bx-li-ans" }, h("span", { class: "bx-field-label", text: "Start of the answer (optional)" }), h("span", { class: "bx-hint", text: "The scan looks at what comes right after this." }), answer),
          h("label", { class: "bx-field", for: "bx-li-model" }, h("span", { class: "bx-field-label", text: "Model" }), model),
          h("div", { class: "bx-field" }, h("label", { class: "bx-field-label", for: "bx-li-dial", text: "With a brain dial on (optional)" }), dialSel, dialRow),
        ),
        note,
        h("div", { class: "bx-actions" }, scanBtn),
      ),
      result,
    );
    scanBtn.disabled = list.length === 0;
  };

  setChildren(el, h("p", { class: "bx-loading" }, h("span", { class: "spinner" }), " Loading..."));
  void Promise.all([backend.listModels(), getControls(backend).then((c) => c.dials).catch(() => [] as Dial[])]).then(
    ([models, dials]) => {
      if (!destroyed) render(models, dials);
    },
    (e: unknown) => {
      if (!destroyed) setChildren(el, h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `Could not load the models: ${errText(e)}` })));
    },
  );
  return () => {
    destroyed = true;
    scanOff?.();
    el.replaceChildren();
  };
}
