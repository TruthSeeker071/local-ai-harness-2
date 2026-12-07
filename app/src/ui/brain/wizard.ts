// The "new brain dial" wizard: 1 name, 2 examples, 3 model, 4 build (with
// progress). Starter templates fill in editable examples.

import type { Backend, ModelRow } from "../../backend";
import type { Dial } from "../../backend/v2types";
import { h, setChildren } from "../dom";
import { fmtBytes } from "../format";
import { icon } from "../icons";
import { announce } from "../toast";
import { confirmDialog } from "./confirm";
import { aboutSecs, buildEstimateSecs, chatModels } from "./data";
import { helpButton, labelWithHelp } from "./explain";
import { CANCELLED, type Running, errText, withProgress } from "./run";
import { TEMPLATES } from "./templates";
import { MACHINE } from "../machine";

/** What the person typed so far (examples as one per line). */
export interface WizardDraft {
  template: string | null;
  name: string;
  description: string;
  positive: string;
  negative: string;
  model_id: string;
}

export const MIN_EXAMPLES = 5;
export const MAX_EXAMPLES = 30;
const STEPS = ["Name", "Examples", "Model", "Build"] as const;

export function lines(text: string): string[] {
  return text
    .split("\n")
    .map((s) => s.trim())
    .filter(Boolean);
}

function emptyDraft(models: ModelRow[]): WizardDraft {
  return { template: null, name: "", description: "", positive: "", negative: "", model_id: chatModels(models)[0]?.id ?? "" };
}

/** Rough share done (0..1) from a progress message, for the bar. */
function shareFrom(message: string): number | null {
  const m = message.match(/(\d+) of (\d+)/);
  if (m && /more like these/i.test(message)) return 0.12 + 0.36 * (Number(m[1]) / Number(m[2]));
  if (m && /less like these/i.test(message)) return 0.48 + 0.36 * (Number(m[1]) / Number(m[2]));
  if (/^loading/i.test(message)) return 0.06;
  if (/comparing/i.test(message)) return 0.86;
  if (/saving/i.test(message)) return 0.95;
  if (/^done/i.test(message)) return 1;
  return null;
}

/** Mounts the wizard into `el`; `done` gets the new dial, or null when cancelled. Returns a cleanup function. */
export function mountWizard(el: HTMLElement, backend: Backend, models: ModelRow[], initial: WizardDraft | null, taken: string[], done: (dial: Dial | null) => void): () => void {
  const draft: WizardDraft = initial ? { ...initial } : emptyDraft(models);
  if (!chatModels(models).some((m) => m.id === draft.model_id)) draft.model_id = chatModels(models)[0]?.id ?? "";
  const start = JSON.stringify(draft);
  let step = 0;
  let building: Running<Dial> | null = null;
  let timer: number | null = null;
  let destroyed = false;
  let undoTemplate: WizardDraft | null = null;

  const heading = h("h2", { class: "bx-h2", tabindex: "-1" });
  const stepper = h("ol", { class: "bx-stepper", "aria-label": "Steps" });
  const stepBody = h("div", { class: "bx-step-body" });
  const problem = h("div", { class: "bx-problem", role: "alert" });
  const backBtn = h("button", { class: "btn", type: "button" }, "Back");
  const nextBtn = h("button", { class: "btn primary", type: "button" }, "Next");
  const cancelBtn = h("button", { class: "link-btn", type: "button" }, "Cancel");
  const nav = h("div", { class: "bx-wizard-nav" }, cancelBtn, h("span", { class: "bx-spacer" }), backBtn, nextBtn);

  setChildren(el, h("div", { class: "bx-wizard" }, heading, stepper, stepBody, problem, nav));

  const changed = () => JSON.stringify(draft) !== start;

  const cancel = async () => {
    if (building) return;
    if (changed()) {
      const ok = await confirmDialog({ title: "Stop making this dial?", text: "What you typed will be lost.", confirm: "Discard", cancel: "Keep editing", danger: true });
      if (!ok) return;
    }
    done(null);
  };

  /** The problem that blocks leaving `s`, or null. */
  const blocker = (s: number): string | null => {
    if (s === 0 && !draft.name.trim()) return "Give the dial a name first, for example “Cheerful”.";
    if (s === 0 && isTaken(draft.name, taken)) return `You already have a dial called “${draft.name.trim()}”. Try “${freeName(draft.name, taken)}”, so you can tell them apart.`;
    if (s === 1) {
      const p = lines(draft.positive).length;
      const n = lines(draft.negative).length;
      if (p < MIN_EXAMPLES || n < MIN_EXAMPLES) return `Each side needs at least ${MIN_EXAMPLES} examples (now ${p} “more like these” and ${n} “less like these”).`;
      if (p > MAX_EXAMPLES || n > MAX_EXAMPLES) return `Each side can have at most ${MAX_EXAMPLES} examples (now ${p} and ${n}).`;
    }
    if (s === 2 && !draft.model_id) return "Pick a model. If none is listed, download one in Settings first.";
    return null;
  };

  const show = (s: number, focus = true) => {
    step = s;
    setChildren(problem);
    heading.textContent = `New brain dial: ${STEPS[s]!.toLowerCase()}`;
    setChildren(
      stepper,
      STEPS.map((label, i) =>
        h(
          "li",
          { class: `${i === s ? "current" : ""}${i < s ? " done" : ""}`, "aria-current": i === s ? "step" : null },
          h("span", { class: "bx-stepper-n", "aria-hidden": "true", text: i < s ? "✓" : String(i + 1) }),
          h("span", { text: label }),
          i < s ? h("span", { class: "sr-only", text: " (done)" }) : null,
        ),
      ),
    );
    backBtn.hidden = s === 0;
    nextBtn.hidden = s === 3;
    nextBtn.textContent = s === 2 ? "Next: build" : "Next";
    if (s === 0) renderName();
    else if (s === 1) renderExamples();
    else if (s === 2) renderModel();
    else renderBuild();
    if (focus) heading.focus();
  };

  backBtn.addEventListener("click", () => {
    if (building) return;
    show(step - 1);
  });
  nextBtn.addEventListener("click", () => {
    const b = blocker(step);
    if (b) {
      setChildren(problem, h("p", { class: "msg-error" }, icon("alert", 16), h("span", { text: b })));
      return;
    }
    show(step + 1);
  });
  cancelBtn.addEventListener("click", () => void cancel());

  // ---- 1. Name ----------------------------------------------------------------

  const renderName = () => {
    const nameInput = h("input", { class: "bx-input", type: "text", maxlength: "40", value: draft.name, id: "bx-wz-name", autocomplete: "off" }) as HTMLInputElement;
    const desc = h("textarea", { class: "bx-input", rows: "2", id: "bx-wz-desc", maxlength: "200" }) as HTMLTextAreaElement;
    desc.value = draft.description;
    nameInput.addEventListener("input", () => (draft.name = nameInput.value));
    desc.addEventListener("input", () => (draft.description = desc.value));
    const undoSlot = h("div", { role: "status", "aria-live": "polite" });
    const pick = (id: string | null) => {
      const hadText = lines(draft.positive).length + lines(draft.negative).length > 0;
      const before = { ...draft };
      const t = TEMPLATES.find((x) => x.id === id);
      draft.template = id;
      if (t) {
        draft.name = freeName(t.name, taken);
        draft.description = t.description;
        draft.positive = t.positive.join("\n");
        draft.negative = t.negative.join("\n");
      } else if (hadText && before.template) {
        draft.name = "";
        draft.description = "";
        draft.positive = "";
        draft.negative = "";
      }
      undoTemplate = hadText && JSON.stringify(before) !== JSON.stringify(draft) ? before : null;
      renderName();
      el.querySelector<HTMLElement>(`[data-template="${id ?? "none"}"]`)?.focus();
    };
    const chips = [
      ...TEMPLATES.map((t) => h("button", { class: "bx-template", type: "button", "data-template": t.id, "aria-pressed": String(draft.template === t.id), onclick: () => pick(t.id) }, t.label)),
      h("button", { class: "bx-template", type: "button", "data-template": "none", "aria-pressed": String(draft.template === null), onclick: () => pick(null) }, "Start from scratch"),
    ];
    if (undoTemplate) {
      const prev = undoTemplate;
      setChildren(
        undoSlot,
        h(
          "p",
          { class: "bx-notice" },
          h("span", { text: "Your earlier examples were replaced." }),
          h(
            "button",
            {
              class: "btn small",
              type: "button",
              onclick: () => {
                Object.assign(draft, prev);
                undoTemplate = null;
                renderName();
                announce("Your earlier examples are back.");
              },
            },
            "Undo",
          ),
        ),
      );
    }
    setChildren(
      stepBody,
      h("p", { class: "bx-sub", text: "A dial is defined by two sets of example sentences. Start from a ready-made set and change it, or write your own." }),
      h("div", { class: "bx-field" }, h("span", { class: "bx-field-label", id: "bx-wz-tpl" }, "Start from"), h("div", { class: "bx-templates", role: "group", "aria-labelledby": "bx-wz-tpl" }, chips)),
      undoSlot,
      h("label", { class: "bx-field", for: "bx-wz-name" }, h("span", { class: "bx-field-label", text: "Name" }), h("span", { class: "bx-hint", text: "What turning the dial up does, in a word or two: “Cheerful”, “Formal”." }), nameInput),
      h("label", { class: "bx-field", for: "bx-wz-desc" }, h("span", { class: "bx-field-label", text: "Plain description (optional)" }), h("span", { class: "bx-hint", text: "Shown in your list, so you remember what it does." }), desc),
    );
  };

  // ---- 2. Examples ---------------------------------------------------------------

  const counter = (text: string, out: HTMLElement) => {
    const n = lines(text).length;
    out.textContent = n < MIN_EXAMPLES ? `${n} example${n === 1 ? "" : "s"}: add at least ${MIN_EXAMPLES - n} more` : n > MAX_EXAMPLES ? `${n} examples: at most ${MAX_EXAMPLES}` : `${n} examples`;
    out.classList.toggle("ok", n >= MIN_EXAMPLES && n <= MAX_EXAMPLES);
  };

  const renderExamples = () => {
    const side = (key: "positive" | "negative", title: string, hint: string) => {
      const id = `bx-wz-${key}`;
      const area = h("textarea", { class: "bx-input bx-examples-input", rows: "10", id, spellcheck: "true", "aria-describedby": `${id}-n ${id}-h` }) as HTMLTextAreaElement;
      area.value = draft[key];
      const count = h("span", { class: "bx-count", id: `${id}-n` });
      counter(area.value, count);
      area.addEventListener("input", () => {
        draft[key] = area.value;
        counter(area.value, count);
      });
      return h(
        "div",
        { class: `bx-side ${key}` },
        h("label", { class: "bx-field-label", for: id, text: title }),
        h("span", { class: "bx-hint", id: `${id}-h`, text: hint }),
        area,
        count,
      );
    };
    const swap = h("button", { class: "btn small", type: "button" }, "Swap the two sides");
    swap.addEventListener("click", () => {
      [draft.positive, draft.negative] = [draft.negative, draft.positive];
      renderExamples();
      announce("Swapped the two sides.");
    });
    setChildren(
      stepBody,
      h(
        "p",
        { class: "bx-sub" },
        `One sentence per line, ${MIN_EXAMPLES} to ${MAX_EXAMPLES} on each side. Pairs work best: say the same thing both ways, so the only difference is the one you want. `,
        helpButton("examples"),
      ),
      h(
        "div",
        { class: "bx-sides" },
        side("positive", "More like these", "Turning the dial up leans this way."),
        side("negative", "Less like these", "Turning it down (negative) leans this way."),
      ),
      h("div", { class: "bx-actions" }, swap),
    );
  };

  // ---- 3. Model ---------------------------------------------------------------------

  const renderModel = () => {
    const list = chatModels(models);
    const examples = lines(draft.positive).length + lines(draft.negative).length;
    if (list.length === 0) {
      setChildren(stepBody, h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: "No chat model is installed. Download one in Settings, then come back." })));
      return;
    }
    const rows = list.map((m, i) => {
      const id = `bx-wz-m-${m.id}`;
      const radio = h("input", { type: "radio", name: "bx-wz-model", id, value: m.id, checked: draft.model_id === m.id }) as HTMLInputElement;
      radio.addEventListener("change", () => {
        if (radio.checked) draft.model_id = m.id;
      });
      const est = aboutSecs(buildEstimateSecs(m, examples));
      return h(
        "label",
        { class: "bx-model-opt", for: id },
        radio,
        h(
          "span",
          { class: "bx-model-text" },
          h("strong", { text: m.name }),
          h("span", { class: "muted small", text: `${i === 0 ? "Quickest to build and test. " : ""}Building takes ${est}. The model itself is ${fmtBytes(m.size_bytes)}; the dial file is tiny.` }),
        ),
      );
    });
    setChildren(
      stepBody,
      h("p", { class: "bx-sub", text: "Which model is the dial for? It will work only with this model: each model keeps its numbers in its own way. To use the same idea with another model, build it again for that one." }),
      h("fieldset", { class: "bx-models" }, h("legend", { class: "sr-only", text: "Model" }), rows),
    );
  };

  // ---- 4. Build ----------------------------------------------------------------------

  const renderBuild = () => {
    const model = models.find((m) => m.id === draft.model_id);
    const pos = lines(draft.positive);
    const neg = lines(draft.negative);
    const est = buildEstimateSecs(model, pos.length + neg.length);
    const buildBtn = h("button", { class: "btn primary", type: "button" }, "Build the dial");
    const area = h("div", { class: "bx-build" });
    const summary = h(
      "dl",
      { class: "bx-summary-list" },
      h("dt", { text: "Name" }),
      h("dd", { text: draft.name.trim() }),
      h("dt", { text: "Examples" }),
      h("dd", { text: `${pos.length} “more like these”, ${neg.length} “less like these”` }),
      h("dt", { text: "Model" }),
      h("dd", { text: model?.name ?? draft.model_id }),
    );

    const run = () => {
      buildBtn.hidden = true;
      backBtn.disabled = true;
      cancelBtn.disabled = true;
      const fill = h("div", { class: "bar-fill", style: "width:2%" });
      const bar = h("div", { class: "bar large", role: "progressbar", "aria-label": "Building the dial", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": "2" }, fill);
      const now = h("p", { class: "bx-build-now", text: "Starting..." });
      const log = h("ol", { class: "bx-steps" });
      const stop = h("button", { class: "btn small", type: "button" }, "Stop");
      setChildren(area, h("div", { class: "bx-build-head" }, h("span", { class: "spinner" }), now, stop), bar, h("details", { class: "bx-details" }, h("summary", { text: "Show every step" }), log));
      const started = performance.now();
      let share = 0.02;
      const setShare = (v: number) => {
        share = Math.max(share, Math.min(1, v));
        fill.style.width = `${(share * 100).toFixed(1)}%`;
        bar.setAttribute("aria-valuenow", String(Math.round(share * 100)));
      };
      // Between messages the bar creeps on by time, never past 90%.
      timer = window.setInterval(() => setShare(Math.min(0.9, ((performance.now() - started) / 1000 / est) * 0.9)), 500);
      let lastMsg = "";
      const r = withProgress(
        backend,
        (m) => {
          if (lastMsg) log.append(h("li", { text: lastMsg }));
          lastMsg = m;
          now.textContent = m;
          const s = shareFrom(m);
          if (s !== null) setShare(s);
        },
        (id) => backend.buildDial(id, { name: draft.name.trim(), description: draft.description.trim(), positive: pos, negative: neg, model_id: draft.model_id }),
      );
      building = r;
      stop.addEventListener("click", () => r.cancel());
      r.result.then(
        (dial) => {
          if (destroyed) return;
          finish();
          setShare(1);
          done(dial);
        },
        (e: unknown) => {
          if (destroyed) return;
          finish();
          const m = errText(e);
          const again = h("button", { class: "btn primary", type: "button", onclick: run }, m === CANCELLED ? "Build again" : "Try again");
          setChildren(
            area,
            m === CANCELLED
              ? h("p", { class: "bx-notice", role: "status", text: "Stopped. Nothing was saved." })
              : h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `The dial could not be built: ${m}` })),
            h("div", { class: "bx-actions" }, again),
          );
          announce(m === CANCELLED ? "Build stopped." : "The dial could not be built.");
        },
      );
    };
    const finish = () => {
      building = null;
      if (timer !== null) clearInterval(timer);
      timer = null;
      backBtn.disabled = false;
      cancelBtn.disabled = false;
    };
    buildBtn.addEventListener("click", run);
    setChildren(
      stepBody,
      h("p", { class: "bx-sub" }, "The model reads every example, then we measure, layer by layer, how its internal numbers differ between your two sets. That difference becomes the dial. ", helpButton("dial")),
      summary,
      h("p", { class: "muted small" }, `This takes ${aboutSecs(est)} on this ${MACHINE} and stays on your computer. Bigger models may pause the chat while they build.`),
      h("div", { class: "bx-actions" }, buildBtn),
      area,
      h("p", { class: "muted small" }, labelWithHelp("When it is done, you can try it at different strengths before using it.", "strength")),
    );
  };

  show(0, false);
  return () => {
    destroyed = true;
    building?.cancel();
    if (timer !== null) clearInterval(timer);
    el.replaceChildren();
  };
}

function isTaken(name: string, taken: string[]): boolean {
  const n = name.trim().toLowerCase();
  return taken.some((t) => t.trim().toLowerCase() === n);
}

/** `name`, or "name 2", "name 3"... when a dial already has it. */
export function freeName(name: string, taken: string[]): string {
  const base = name.trim();
  if (!isTaken(base, taken)) return base;
  for (let i = 2; ; i++) if (!isTaken(`${base} ${i}`, taken)) return `${base} ${i}`;
}
