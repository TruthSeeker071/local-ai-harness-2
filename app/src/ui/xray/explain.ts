// The "?" next to every concept in the X-ray: a button that opens a one-paragraph
// explainer in plain words right below the heading it belongs to.

import { h, newId } from "../dom";
import { MACHINE } from "../machine";

export type Topic =
  | "steps"
  | "score"
  | "weights"
  | "memory"
  | "kv"
  | "prompt"
  | "tokens"
  | "context"
  | "template"
  | "left_out"
  | "thinking"
  | "confidence"
  | "alternatives"
  | "rewrite"
  | "brain"
  | "layers"
  | "lens"
  | "settings";

/** One paragraph per concept: what it is, then what the X-ray shows about it. */
export const EXPLAIN: Record<Topic, { title: string; text: string }> = {
  steps: {
    title: "The steps",
    text: "Before the model writes a single word, the app makes a few quick decisions: it checks this " + MACHINE + ", works out what kind of request this is, picks a model, plans the memory, and prepares the text the model will read. These are those decisions in order, with the time each one took.",
  },
  score: {
    title: "How the score works",
    text: "Each model gets a mark from about 0 to 1 (being downloaded already adds a small bonus above 1) for a few things: how good it is at this kind of task, whether it fits in memory, whether it is fast enough, your ratings, whether it is already downloaded, and battery and heat. The marks are multiplied together, so one bad mark pulls the whole score down. The highest score wins, unless a model is ruled out.",
  },
  weights: {
    title: "Weights",
    text: "A weight says how much one mark counts. 1 is normal, 2 counts double, 0 means the mark is ignored. Weights come from the priorities you set in Controls (quality, speed, battery life and memory headroom).",
  },
  memory: {
    title: "Memory",
    text: "AI models run in your " + MACHINE + "'s memory. The app keeps part of it for your other apps and uses the rest (the budget) for the model file, the conversation memory and the engine itself. If a model does not fit, it would slow the whole " + MACHINE + " down, so the app picks one that does.",
  },
  kv: {
    title: "Conversation memory",
    text: "While the model reads and writes, it keeps notes on every word piece so far so it does not have to re-read everything for each new word (engineers call this the KV cache). More room for words means more of this memory.",
  },
  prompt: {
    title: "What the model reads",
    text: "A model does not remember anything between messages. Each time, the app sends it one long text: its instructions, any assistant personality and memory notes, examples, the earlier messages, your files and your message. These are the parts of that text, exactly as sent.",
  },
  tokens: {
    title: "Tokens (word pieces)",
    text: "Models read and write in small pieces of text called tokens. A short common word is usually one piece; a long or rare word is split into a few (\"Unbelievably\" becomes \"Un|belie|vably\"). As a rough guide, 100 tokens is about 75 English words.",
  },
  context: {
    title: "Working memory (context)",
    text: "The model can only look at a limited number of word pieces at once: its working memory (engineers call it the context window). The text it reads and the answer it writes must both fit. When there is not enough room, the oldest messages or large files are left out.",
  },
  template: {
    title: "The raw text",
    text: "Each model family expects its text in a particular layout, with special markers that say who is speaking (system, user, assistant). This is the exact text after the app put all the parts into that layout (engineers call it the chat template).",
  },
  left_out: {
    title: "Left out",
    text: "Parts that did not fit in the working memory, or that the app skipped on purpose (for example very old messages). The model never saw them, which can explain an answer that seems to forget something.",
  },
  thinking: {
    title: "Thinking mode",
    text: "Some models can write notes to themselves before answering, working through the problem step by step. This helps with math, logic and planning, but it takes longer. The notes are text the model generated, like a rough draft; they are not a recording of how it computed the answer, and they can contain mistakes the final answer avoids.",
  },
  confidence: {
    title: "How sure it was",
    text: "The model writes one word piece at a time. For each piece it gives every possible next piece a chance (a probability); the answer-style dials reshape those chances, then one is drawn. The X-ray shows the model's own chances, before the dials. A high chance means the model strongly expected that piece; a low one means several pieces were close and it could easily have written something else. This measures the model's word choice, not whether the fact is true: a model can be very sure and still wrong.",
  },
  alternatives: {
    title: "Words it almost chose",
    text: "These are the other word pieces with the highest chances at this spot, as reported by the engine. The bars show each chance. \"Everything else\" is the total chance of all the pieces not listed.",
  },
  rewrite: {
    title: "Rewrite from here",
    text: "Keeps the answer up to this spot, puts the word you picked in place of the model's word, and lets the same model carry on writing from there. The original stays, so you can compare the two and switch between them. Rewrites are also how you can see that a single word can steer everything after it.",
  },
  brain: {
    title: "Brain scan",
    text: "An experimental look inside the model at one moment: just before it wrote the word you pick. The model processes text in a stack of layers, one after another. The scan measures how much each layer changes the model's internal numbers, and asks at each layer which word the model would pick if it stopped there. It does not show thoughts, feelings or reasons, only these measurements.",
  },
  layers: {
    title: "Layers",
    text: "A model is a stack of identical-looking processing steps called layers (Qwen 3.5 2B has 24). Each layer reads the internal numbers from the one before and adjusts them. Early layers tend to work on spelling and grammar, later ones on meaning, but this is a tendency, not a rule.",
  },
  lens: {
    title: "Guess at each layer",
    text: "At each layer, the scan takes the internal numbers as they are at that point and runs them through the model's last step, the one that turns numbers into words (engineers call this the logit lens). Early layers usually give odd guesses; the final word tends to appear in later layers.",
  },
  settings: {
    title: "Answer settings",
    text: "The dials the engine used while writing: how creative or predictable to be (temperature), how many likely words to consider (top-p, top-k), how long the answer may be, and whether it thought first. You can change them in Controls, How it writes.",
  },
};

/** A "?" button and the hidden explainer it opens. Place `panel` right after the heading row. */
export function explainer(topic: Topic): { button: HTMLButtonElement; panel: HTMLElement } {
  const e = EXPLAIN[topic];
  const id = `xr-help-${newId()}`;
  const panel = h("div", { class: "xr-explain", id, hidden: true }, h("strong", { text: `${e.title}. ` }), e.text);
  const button = h("button", {
    class: "xr-help",
    type: "button",
    "aria-expanded": "false",
    "aria-controls": id,
    "aria-label": `What is this? ${e.title}`,
    title: `What is this? ${e.title}`,
    text: "?",
  });
  button.addEventListener("click", () => {
    const open = panel.hidden;
    panel.hidden = !open;
    button.setAttribute("aria-expanded", String(open));
  });
  return { button, panel };
}

/** A section heading with its "?" and explainer: [heading row, explainer]. */
export function heading(text: string, topic: Topic | null, level: "h3" | "h4" = "h3", extra?: Node | null): HTMLElement[] {
  if (!topic) return [h("div", { class: "xr-head" }, h(level, { class: "xr-h", text }), extra ?? null)];
  const { button, panel } = explainer(topic);
  return [h("div", { class: "xr-head" }, h(level, { class: "xr-h", text }), button, extra ?? null), panel];
}

/** A labeled section of an X-ray tab. */
export function section(title: string, topic: Topic | null, ...body: (Node | null | false | undefined)[]): HTMLElement {
  return h("section", { class: "xr-section" }, heading(title, topic), ...body.filter((b): b is Node => !!b));
}
