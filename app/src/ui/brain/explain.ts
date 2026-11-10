// Plain-language explainers for the brain views: a "?" button next to every
// concept opens a short paragraph (with optional "Learn more" depth), and a
// "Show details" disclosure for numbers. One explainer is open at a time.

import { type Child, h } from "../dom";

export interface Concept {
  title: string;
  /** One plain paragraph. */
  text: string;
  /** Deeper, more technical paragraphs behind "Learn more". */
  more?: string[];
}

export const CONCEPTS = {
  layer: {
    title: "Layer",
    text: "A model works in steps called layers, stacked one on top of the other. Your text goes in at the bottom; each layer takes the numbers the layer below produced for every word and adjusts them a little. The last layer's numbers are turned into the next word. Qwen 3.5 2B has 24 layers; Qwen 3.5 9B has 32.",
    more: [
      "Technically, each layer is a transformer block (attention plus a small neural network). It adds its result to a running list of numbers per word, called the residual stream. The brain scan records that list after every layer (the tensor named l_out-N in llama.cpp).",
    ],
  },
  activity: {
    title: "Activity",
    text: "How much a layer changed its numbers for a word, compared with what it received from the layer below. A dark square means a big change, a light one a small change. It measures size of change only: it does not say what the change means, whether it was important, or anything about thoughts or feelings.",
    more: [
      "Formula: the length of (output of layer L minus output of layer L-1), divided by the length of the output of layer L-1, clipped to 0 to 1 for display. Layer 1 is compared with the word's starting numbers (its embedding).",
      "Early and last layers often change a lot because they translate between words and the model's internal numbers; middle layers tend to do the heavy mixing of context. Big numbers are not the same as more understanding.",
    ],
  },
  lens: {
    title: "Layer-by-layer guesses (logit lens)",
    text: "For each layer, we take its numbers and run them through the model's final step that turns numbers into words, as if the model stopped there. That gives a guess of the next word per layer. It is an approximation: the final step was trained only for the last layer, so guesses from early layers are rough and often look like nonsense. Later layers usually agree with the real answer.",
    more: [
      "This technique is called the logit lens (first described by nostalgebraist in 2020). We apply the model's final normalization (output_norm) and its output matrix to each layer's residual stream, then take the most likely words.",
      "Because early layers were never trained to feed the output matrix directly, their guesses mostly show which words are 'nearby' in the model's number space, not what the model 'believes'.",
    ],
  },
  position: {
    title: "Which word to inspect",
    text: "The model predicts one word at a time. Pick a word in your text to see what the model would have predicted right after it, layer by layer. The last word shows what it would write next.",
    more: [
      "Models read pieces of words (tokens), so long words may appear split in two. Special markers such as [message start] are part of the chat format the model sees.",
    ],
  },
  dial: {
    title: "Brain dial",
    text: "A brain dial nudges the model's internal numbers toward a direction you define with examples: 'more like these' and 'less like these'. Turn it up to lean toward the first set, down (negative) to lean toward the second. It does not change your instructions or retrain the model, and you can turn it off at any time. Strong settings can make the model ramble or break.",
    more: [
      "Technically this is a steering vector (control vector). We run both sets of examples through the model, average each layer's numbers for each set, and keep the difference. While answering, that difference times the strength is added at the chosen layers (llama-server --control-vector-scaled).",
      "A dial is tied to the model it was built for: another model's layers use different numbers, so the dial would mean nothing there.",
    ],
  },
  strength: {
    title: "Strength",
    text: "How hard the dial pushes. Positive values lean toward your 'more like these' examples, negative values toward 'less like these', and 0 turns it off. The suggested strength gives a clear but sensible effect; going far beyond it often makes answers repetitive or broken.",
  },
  dialLayers: {
    title: "Layers the dial acts on",
    text: "When the dial was built, we measured on which layers your two sets of examples differ the most. The dial is applied only there, which keeps its effect focused.",
  },
  examples: {
    title: "Examples",
    text: "Short sentences that show the difference you want. Pairs work best: say the same thing both ways (cheerful and gloomy, formal and casual). Use 5 to 30 per side; more varied examples make a cleaner dial.",
  },
  seed: {
    title: "Same random seed",
    text: "Models pick words with a bit of chance. Using the same seed (a starting number for that chance) for every run makes the runs comparable: differences come from the setting you changed, not from luck.",
  },
  creativity: {
    title: "Creativity (temperature)",
    text: "Low values make the model pick its most likely words (steady, predictable). High values let it pick less likely words more often (varied, sometimes odd). 'Model default' leaves it to the engine's standard settings.",
  },
  confidence: {
    title: "Confidence",
    text: "For each word it wrote, how likely the model thought that word was (from its own probabilities). The average gives a rough sense of how sure it was overall. High confidence is not the same as being right.",
  },
  promptSize: {
    title: "Prompt size",
    text: "How much text the model read before answering, in tokens (word pieces): your message plus the assistant's instructions, memory notes and examples. Bigger prompts take longer to read.",
  },
  speed: {
    title: "Speed",
    text: "How many tokens (word pieces) per second the model wrote. Smaller models are usually faster; bigger ones are usually more capable.",
  },
} satisfies Record<string, Concept>;

export type ConceptKey = keyof typeof CONCEPTS;

let open: { pop: HTMLElement; btn: HTMLElement; off: () => void } | null = null;

/** Closes the open explainer; returns focus to its "?" button when asked. */
export function closeExplainer(restoreFocus = false): void {
  if (!open) return;
  const { pop, btn, off } = open;
  open = null;
  off();
  pop.remove();
  btn.setAttribute("aria-expanded", "false");
  if (restoreFocus && document.contains(btn)) btn.focus();
}

function place(pop: HTMLElement, btn: HTMLElement): void {
  const r = btn.getBoundingClientRect();
  const w = Math.min(340, window.innerWidth - 24);
  pop.style.width = `${w}px`;
  let left = r.left + r.width / 2 - w / 2;
  left = Math.max(12, Math.min(left, window.innerWidth - w - 12));
  pop.style.left = `${left}px`;
  const below = r.bottom + 8;
  const height = pop.offsetHeight;
  pop.style.top = `${below + height > window.innerHeight - 12 && r.top - height - 8 > 12 ? r.top - height - 8 : below}px`;
}

/** The "?" button for a concept. */
export function helpButton(key: ConceptKey): HTMLButtonElement {
  const c: Concept = CONCEPTS[key];
  const btn = h("button", {
    class: "bx-help",
    type: "button",
    "aria-label": `What is "${c.title}"?`,
    "aria-expanded": "false",
    "aria-haspopup": "dialog",
    title: `What is "${c.title}"?`,
    text: "?",
  });
  btn.addEventListener("click", (e) => {
    e.stopPropagation();
    if (open?.btn === btn) {
      closeExplainer(true);
      return;
    }
    closeExplainer();
    const more = c.more?.length
      ? h("details", { class: "bx-more" }, h("summary", { text: "Learn more" }), c.more.map((p) => h("p", { text: p })))
      : null;
    const closeBtn = h("button", { class: "icon-btn bx-pop-close", type: "button", "aria-label": "Close", text: "×" });
    const pop = h(
      "div",
      { class: "bx-pop", role: "dialog", "aria-label": c.title, tabindex: "-1" },
      h("div", { class: "bx-pop-head" }, h("h3", { class: "bx-pop-title", text: c.title }), closeBtn),
      h("p", { class: "bx-pop-text", text: c.text }),
      more,
    );
    closeBtn.addEventListener("click", () => closeExplainer(true));
    document.body.appendChild(pop);
    place(pop, btn);
    btn.setAttribute("aria-expanded", "true");
    const onDoc = (ev: Event) => {
      if (!pop.contains(ev.target as Node) && ev.target !== btn) closeExplainer();
    };
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.stopPropagation();
        closeExplainer(true);
      }
    };
    const onMove = () => closeExplainer();
    document.addEventListener("pointerdown", onDoc, true);
    pop.addEventListener("keydown", onKey);
    window.addEventListener("resize", onMove);
    window.addEventListener("scroll", onMove, true);
    // Toggling "Learn more" changes the height; keep it on screen.
    pop.addEventListener("toggle", () => place(pop, btn), true);
    open = {
      pop,
      btn,
      off: () => {
        document.removeEventListener("pointerdown", onDoc, true);
        window.removeEventListener("resize", onMove);
        window.removeEventListener("scroll", onMove, true);
      },
    };
    pop.focus();
  });
  return btn;
}

/** A label followed by its "?" button. */
export function labelWithHelp(text: string, key: ConceptKey, tag: "span" | "h3" | "h4" | "label" = "span", attrs: Record<string, unknown> = {}): HTMLElement {
  return h(tag, { class: "bx-label", ...attrs }, h("span", { text }), helpButton(key));
}

/** A "Show details" disclosure. */
export function details(summary: string, ...body: Child[]): HTMLDetailsElement {
  return h("details", { class: "bx-details" }, h("summary", { text: summary }), h("div", { class: "bx-details-body" }, ...body));
}
