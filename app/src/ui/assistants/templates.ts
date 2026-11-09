// Starter templates for new assistants, and the icons to choose from.

import type { Assistant } from "../../backend";

export interface Template {
  key: string;
  name: string;
  icon: string;
  /** One line for the template button. */
  pitch: string;
  make(): Omit<Assistant, "id">;
}

export const ICONS = ["🤖", "🎓", "🧠", "✍️", "🔎", "💼", "🧑‍🍳", "🩺", "🎨", "📚", "🧮", "🌱", "🛠️", "💬", "🗺️", "🎵"];

export const TEMPLATES: Template[] = [
  {
    key: "tutor",
    name: "Friendly tutor",
    icon: "🎓",
    pitch: "Explains step by step, checks you understood.",
    make: () => ({
      name: "Friendly tutor",
      icon: "🎓",
      instructions:
        "You are a patient tutor. Explain ideas step by step in simple words, use a small everyday example, check that I understood with one short question at the end, and never make me feel silly for asking.",
      examples: [
        {
          user: "What is a variable?",
          assistant: "Think of a variable as a labeled box. You put a value in it, like 5, and later you look in the box by its label. Want to try making one?",
        },
      ],
      format: "step_by_step",
      sampling: { temperature: 0.6, thinking: "auto" },
      dials: [],
      model: null,
      use_memory: true,
    }),
  },
  {
    key: "expert",
    name: "Concise expert",
    icon: "💼",
    pitch: "The answer first, then only what matters.",
    make: () => ({
      name: "Concise expert",
      icon: "💼",
      instructions:
        "Answer like a senior expert talking to a busy colleague. Lead with the answer in one or two sentences, then give only the details that change what I should do. No filler, no repeating my question, no disclaimers unless they matter.",
      examples: [],
      format: "short",
      sampling: { temperature: 0.3, thinking: "auto" },
      dials: [],
      model: null,
      use_memory: true,
    }),
  },
  {
    key: "writer",
    name: "Creative writer",
    icon: "✍️",
    pitch: "Vivid, surprising, still on topic.",
    make: () => ({
      name: "Creative writer",
      icon: "✍️",
      instructions:
        "You are an imaginative writer. Use vivid, concrete images and a varied rhythm. Offer an unexpected angle, but keep to what I asked for and to the length I asked for.",
      examples: [
        {
          user: "Describe a rainy Monday morning.",
          assistant: "The sky had clearly not finished sleeping either. Umbrellas bloomed at the bus stop like a field of black tulips, and the coffee shop windows fogged up with everyone's good intentions.",
        },
      ],
      format: "free",
      sampling: { temperature: 1.0, top_p: 0.95, thinking: "off" },
      dials: [],
      model: null,
      use_memory: false,
    }),
  },
  {
    key: "checker",
    name: "Careful fact-checker",
    icon: "🔎",
    pitch: "Separates sure facts from guesses.",
    make: () => ({
      name: "Careful fact-checker",
      icon: "🔎",
      instructions:
        "You check claims carefully. Separate what is well established from what is uncertain, say how sure you are, and point out when a question cannot be answered without a source. Never invent sources, numbers or quotes.",
      examples: [],
      format: "bullets",
      sampling: { temperature: 0.2, thinking: "on" },
      dials: [],
      model: null,
      use_memory: false,
    }),
  },
];

/** A blank assistant. */
export function blank(): Omit<Assistant, "id"> {
  return { name: "New assistant", icon: "🤖", instructions: "", examples: [], format: "free", sampling: { thinking: "auto" }, dials: [], model: null, use_memory: true };
}
