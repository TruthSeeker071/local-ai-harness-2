// Version 2 mock: brain scan and brain dials. Owned by the Brain UI engineer.
//
// Scans look like the real `lah-brain scan` output: the text is the chat
// template plus the answer so far, cut into token pieces; activity rises in the
// middle layers; the "logit lens" guesses start as junk pieces in early layers
// and settle on the real next word in later ones (" Paris" after "The capital
// of France is"). Dial builds report progress and return plausible layers and
// strengths. `dialTone` lets MockBackend.sendMessage give tone-shifted answers
// for overrides.dials (see its comment).

import type { Assistant, BrainScan, BrainTarget, Change, Controls, Dial, DialDraft, DialSetting, LensGuess, LensLayer, LensPosition } from "../v2types";
import type { MockV2Context } from "./context";
import { addDial, dialNames, removeDial } from "./controls";

// ---- Model shapes -----------------------------------------------------------

interface Shape {
  name: string;
  n_layers: number;
  n_embd: number;
  /** Simulated seconds for one scan. */
  scan_secs: number;
  /** Simulated seconds for one dial build (the real one takes about a minute). */
  build_secs: number;
  /** Too big to run next to the chat model on a 16 GB Mac. */
  pauses_chat: boolean;
}

const SHAPES: Record<string, Shape> = {
  "qwen3.5-2b": { name: "Qwen 3.5 2B", n_layers: 24, n_embd: 2048, scan_secs: 2.1, build_secs: 34, pauses_chat: false },
  "qwen3.5-4b": { name: "Qwen 3.5 4B", n_layers: 32, n_embd: 2560, scan_secs: 3.4, build_secs: 48, pauses_chat: false },
  "qwen3.5-9b": { name: "Qwen 3.5 9B", n_layers: 32, n_embd: 4096, scan_secs: 5.8, build_secs: 71, pauses_chat: true },
  "qwen3-14b": { name: "Qwen 3 14B", n_layers: 40, n_embd: 5120, scan_secs: 9.2, build_secs: 112, pauses_chat: true },
  "gemma-4-e2b": { name: "Gemma 4 E2B", n_layers: 35, n_embd: 1536, scan_secs: 2.6, build_secs: 40, pauses_chat: false },
};

function shapeOf(modelId: string): Shape {
  return SHAPES[modelId] ?? { name: modelId, n_layers: 28, n_embd: 2048, scan_secs: 3, build_secs: 50, pauses_chat: false };
}

/** Real time is compressed: a 34 second build plays in about 7 seconds. */
const TIME_SCALE = 0.2;

// ---- Small deterministic helpers -------------------------------------------

function hash(...parts: (string | number)[]): number {
  let x = 2166136261;
  for (const p of parts) {
    const s = String(p);
    for (let i = 0; i < s.length; i++) {
      x ^= s.charCodeAt(i);
      x = Math.imul(x, 16777619);
    }
    x ^= 0x9e37;
  }
  return (x >>> 0) / 4294967296;
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, v));
}

function round(v: number, digits = 3): number {
  const f = 10 ** digits;
  return Math.round(v * f) / f;
}

// ---- Tokenizer and chat template ---------------------------------------------

const SPECIAL = /^(<\|[a-z_]+\|>|<\/?think>)$/;
const PIECE = /<\|[a-z_]+\|>|<\/?think>|\n+|[ ]?[A-Za-zÀ-ɏ]+|[ ]?\d|[ ]?[^\sA-Za-z\d]|[ ]+/g;

/** Cuts text into pieces like a BPE tokenizer would (long words split in two or three). */
export function mockPieces(text: string): string[] {
  const out: string[] = [];
  for (const m of text.match(PIECE) ?? []) {
    const word = m.trimStart();
    if (/^[A-Za-zÀ-ɏ]+$/.test(word) && word.length > 10) {
      const lead = m.slice(0, m.length - word.length);
      const cut = Math.ceil(word.length / 2);
      out.push(lead + word.slice(0, cut), word.slice(cut));
    } else {
      out.push(m);
    }
  }
  return out;
}

/** The Qwen chat template with thinking off, as the scan tool renders it. */
function renderTemplate(message: string, answer: string): string {
  return `<|im_start|>user\n${message}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n${answer}`;
}

// ---- What the model would say next -------------------------------------------

interface NextWord {
  word: string;
  /** Final-layer probability. */
  prob: number;
  /** Words that show up in the middle layers before the answer settles. */
  related: string[];
}

const KNOWN_NEXT: [RegExp, NextWord][] = [
  [/capital of france is$/i, { word: " Paris", prob: 0.91, related: [" the", " located", " French", " a", " France", " city", " known"] }],
  [/capital of japan is$/i, { word: " Tokyo", prob: 0.93, related: [" the", " Japan", " Japanese", " a", " located", " Kyoto"] }],
  [/capital of italy is$/i, { word: " Rome", prob: 0.9, related: [" the", " Italy", " Italian", " a", " located", " Milan"] }],
  [/capital of germany is$/i, { word: " Berlin", prob: 0.92, related: [" the", " Germany", " German", " a", " located", " Bonn"] }],
  [/the sky is$/i, { word: " blue", prob: 0.62, related: [" the", " clear", " a", " dark", " grey", " not"] }],
  [/once upon a$/i, { word: " time", prob: 0.97, related: [" while", " day", " moment", " story", " dream"] }],
  [/2 ?\+ ?2 ?(=|is)$/i, { word: " 4", prob: 0.88, related: [" 2", " the", " equal", " 5", " four"] }],
  [/water boils at$/i, { word: " 100", prob: 0.71, related: [" a", " the", " high", " sea", " temperature"] }],
];

const JUNK = ["ingly", " pérdida", "_REF", "ाँ", " Kontrol", "ität", " bucks", "ortex", " Ž", "itized", " ПРО", "(\"", " nuevamente", "endet", " /*!", "ystems", " ascii", "ーム", " Gron", "uction", " ));", " Bahn", "issant", "�"];

const COMMON = [" the", " a", " and", " to", " of", " is", " in", ",", ".", " that"];

function firstAnswerWord(message: string): NextWord {
  const m = message.trim().toLowerCase();
  if (/^(what|which|who|where|when)\b/.test(m)) return { word: "The", prob: 0.58, related: ["A", "It", "Sure", "In", "Paris"] };
  if (/^how\b/.test(m)) return { word: "To", prob: 0.44, related: ["Here", "You", "It", "The", "Sure"] };
  if (/^(write|make|create|draft|tell)\b/.test(m)) return { word: "Here", prob: 0.52, related: ["Sure", "Of", "Dear", "Hi", "Certainly"] };
  return { word: "Sure", prob: 0.38, related: ["I", "The", "Here", "Yes", "That"] };
}

/** The word the model predicts after `tokens[0..=pos]`. */
function nextWordAt(tokens: string[], pos: number, message: string): NextWord {
  const upTo = tokens.slice(0, pos + 1).join("");
  if (pos === tokens.length - 1) {
    const tail = upTo.replace(/\s+$/, "");
    for (const [re, next] of KNOWN_NEXT) if (re.test(tail)) return next;
    if (tokens[pos] === "\n\n" && tokens[pos - 1] === "</think>") return firstAnswerWord(message);
    return { word: COMMON[Math.floor(hash(upTo) * COMMON.length)]!, prob: 0.18 + hash(upTo, "p") * 0.2, related: COMMON.slice(0, 7) };
  }
  // Inside the text the "real" next piece is known; the model is fairly sure of
  // template pieces and less sure of content words.
  const actual = tokens[pos + 1]!;
  const special = SPECIAL.test(actual) || /^\n+$/.test(actual) || actual === "user" || actual === "assistant";
  const prob = special ? 0.86 + hash(pos, "s") * 0.12 : 0.24 + hash(pos, actual) * 0.5;
  return { word: actual, prob, related: COMMON.slice(0, 6) };
}

function guessesAt(layer: number, n: number, next: NextWord, seed: string, topK: number): LensGuess[] {
  const depth = layer / (n - 1);
  const settle = 0.6 + hash(seed, "settle") * 0.08;
  const out: LensGuess[] = [];
  const used = new Set<string>();
  const push = (text: string, prob: number) => {
    if (used.has(text) || out.length >= topK) return;
    used.add(text);
    out.push({ text, prob: round(prob, 4) });
  };
  if (depth < 0.33) {
    // Early layers: the final decoder reads nonsense pieces, all unlikely.
    for (let i = 0; out.length < topK && i < 40; i++) {
      const j = Math.floor(hash(seed, layer, i) * JUNK.length);
      push(JUNK[j]!, (0.075 - out.length * 0.012) * (0.6 + hash(seed, layer, "p", i) * 0.8));
    }
  } else if (depth < settle) {
    // Middle layers: related words; the answer appears low in the list near the end.
    const t = (depth - 0.33) / (settle - 0.33);
    const ans = next.prob * 0.25 * t * t;
    const related = next.related.filter((w) => w !== next.word);
    const answerRank = t > 0.55 ? 1 + Math.floor((1 - t) * 4) : 99;
    let r = 0;
    for (let i = 0; out.length < topK; i++) {
      if (out.length === answerRank) push(next.word, ans);
      else if (r < related.length) {
        const w = related[(r + layer) % related.length]!;
        r++;
        push(w, (0.16 - out.length * 0.025) * (0.5 + t * 0.6) * (0.7 + hash(seed, layer, w) * 0.6));
      } else push(JUNK[Math.floor(hash(seed, layer, "m", i) * JUNK.length)]!, 0.02 + hash(seed, layer, i) * 0.02);
      if (i > 40) break;
    }
  } else {
    // Late layers: the answer leads and grows to its final probability.
    const t = (depth - settle) / (1 - settle);
    const p = next.prob * (0.3 + 0.7 * Math.pow(t, 0.8));
    push(next.word, p);
    let rest = 1 - p;
    // Runner-up words keep a stable order here (late layers agree with each
    // other) and always stay below the answer.
    const related = next.related.filter((w) => w !== next.word);
    for (let i = 0; out.length < topK && i < related.length; i++) {
      const share = Math.min(rest * (0.3 + hash(seed, i) * 0.1 + hash(seed, layer, i) * 0.04), p * (0.6 - i * 0.08));
      push(related[i]!, Math.max(0.002, share));
      rest -= share;
    }
  }
  out.sort((a, b) => b.prob - a.prob);
  return out;
}

// ---- Scan ---------------------------------------------------------------------

/** How many tokens the activity covers (the real tool's limit). */
const ACTIVITY_TOKENS = 64;

function activityOf(tokens: string[], from: number, n: number, dials: [string, number][]): number[][] {
  const rows: number[][] = [];
  const boosts = dials.map(([id, s]) => {
    const d = localDials().find((x) => x.id === id);
    return { start: d?.layer_start ?? Math.round(n * 0.35), end: d?.layer_end ?? Math.round(n * 0.7), s: Math.abs(s) };
  });
  for (let l = 0; l < n; l++) {
    const depth = l / (n - 1);
    const hump = Math.exp(-((depth - 0.6) ** 2) / 0.04);
    const row: number[] = [];
    for (let t = from; t < tokens.length; t++) {
      const tok = tokens[t]!;
      const special = SPECIAL.test(tok) || /^\s+$/.test(tok);
      const content = /[A-Za-z]{4,}/.test(tok);
      const weight = special ? 0.45 : content ? 1 : 0.72;
      const first = l === 0 ? 0.5 : l === 1 ? 0.22 : 0;
      const last = l === n - 1 ? 0.38 * weight : l === n - 2 ? 0.12 : 0;
      let v = 0.06 + 0.66 * hump * weight + first + last + (hash(tok, t, l) - 0.5) * 0.16;
      for (const b of boosts) if (l >= b.start && l <= b.end) v += 0.07 * b.s;
      row.push(round(clamp(v, 0.02, 1)));
    }
    rows.push(row);
  }
  return rows;
}

export async function brainScan(ctx: MockV2Context, streamId: string, target: BrainTarget): Promise<BrainScan> {
  const shape = shapeOf(target.model_id);
  if (!ctx.installed().includes(target.model_id)) {
    throw new Error(`${shape.name} is not installed on this Mac, so it cannot be scanned. Download it in Settings or pick another model.`);
  }
  const prompt = target.prompt?.trim() ? target.prompt : null;
  if (!prompt && !target.message.trim() && !target.answer_so_far.trim()) throw new Error("There is no text to scan. Type a message first.");
  const progress = (message: string) => ctx.emit(streamId, { type: "brain_progress", message });
  const step = (share: number) => ctx.wait(streamId, Math.round(shape.scan_secs * 1000 * share * 0.9));

  const tokens = mockPieces(prompt ? prompt + target.answer_so_far : renderTemplate(target.message, target.answer_so_far));
  const n = shape.n_layers;
  if (shape.pauses_chat) {
    progress("Pausing the chat model to make room in memory");
    await step(0.15);
  }
  progress(`Loading ${shape.name} for the scan`);
  await step(0.25);
  progress(`Reading your text (${tokens.length} word pieces)`);
  await step(0.15);
  progress(`Recording what each of the ${n} layers does`);
  await step(0.25);
  const last = tokens.length - 1;
  const wanted = (target.positions && target.positions.length ? target.positions : [last])
    .map((p) => clamp(Math.round(p), 0, last))
    .filter((p, i, a) => a.indexOf(p) === i)
    .slice(0, 4);
  progress(wanted.length > 1 ? `Reading each layer's guesses for ${wanted.length} words` : "Reading each layer's guess for the next word");
  await step(0.2);

  const topK = clamp(target.top_k || 5, 1, 10);
  const lens: LensPosition[] = wanted.map((pos) => {
    const next = nextWordAt(tokens, pos, target.message);
    const seed = `${target.model_id}:${pos}:${next.word}`;
    const layers: LensLayer[] = [];
    for (let l = 0; l < n; l++) layers.push({ layer: l, top: guessesAt(l, n, next, seed, topK) });
    return { token_index: pos, token: tokens[pos]!, layers };
  });

  const from = Math.max(0, tokens.length - ACTIVITY_TOKENS);
  // The same first note as the real backend (harness v2_brain.rs SCAN_READS_*).
  const notes = [
    prompt
      ? "This scan read the exact text the model read for this answer: the app's instructions, any assistant, memory notes, examples and earlier messages, and your message."
      : "This scan read only your message, not the app's instructions, assistant, memory notes or earlier messages, so its numbers can differ from the answer's.",
  ];
  if (from > 0) notes.push(`Activity covers the last ${ACTIVITY_TOKENS} word pieces of ${tokens.length}.`);
  if (shape.pauses_chat) notes.push("The chat model was paused during the scan to make room in memory; it reloads with your next message.");
  for (const [id, s] of target.dials) {
    const d = localDials().find((x) => x.id === id);
    if (d) notes.push(`Scanned with the brain dial "${d.name}" at ${s > 0 ? "+" : ""}${s.toFixed(1)} on layers ${d.layer_start + 1} to ${d.layer_end + 1}.`);
  }
  progress("Done");
  return {
    n_layers: n,
    n_embd: shape.n_embd,
    tokens,
    activity: activityOf(tokens, from, n, target.dials),
    activity_from: from,
    lens,
    secs: round(shape.scan_secs * (0.9 + hash(target.message) * 0.2), 2),
    notes,
  };
}

// ---- Dials --------------------------------------------------------------------

const DIALS_KEY = "lah2-mock-dials";

/** One dial that exists before the user builds any, so the demo has something to test. */
export const DEMO_DIALS: Dial[] = [
  {
    id: "cheerful-vs-gloomy-7c1e",
    name: "Cheerful",
    description: "Makes answers sound brighter and more upbeat.",
    positive: [
      "What a lovely morning, the sun is out and everything feels possible!",
      "I can't wait to see you, this is going to be so much fun.",
      "Good news: the package arrived early and it's perfect.",
      "We did it! The whole team is thrilled with how it turned out.",
      "The garden is full of flowers and the birds are singing.",
      "Thanks so much, you made my day!",
    ],
    negative: [
      "Another grey morning, and nothing seems worth the effort.",
      "I suppose we have to meet, though it will probably be dull.",
      "The package is late again, and it will likely be damaged.",
      "We finished, but nobody really cares how it turned out.",
      "The garden is bare and the weeds have taken over.",
      "Thanks, I guess. It doesn't change much.",
    ],
    model_id: "qwen3.5-2b",
    file: "dials/cheerful-vs-gloomy-7c1e.gguf",
    layer_start: 7,
    layer_end: 16,
    recommended_strength: 1.2,
    created: "2026-10-28T09:14:00Z",
  },
];

const FALLBACK_KEY = "lah2-mock-brain-fallback";
const SEEDED_KEY = "lah2-mock-demo-dials-seeded";

function resetRequested(): boolean {
  try {
    return new URLSearchParams(location.search).has("mock-reset");
  } catch {
    return false;
  }
}

if (resetRequested()) {
  try {
    for (const k of [DIALS_KEY, FALLBACK_KEY, SEEDED_KEY]) localStorage.removeItem(k);
  } catch {
    // Nothing saved.
  }
}

function readDials(): Dial[] {
  try {
    const raw = localStorage.getItem(DIALS_KEY);
    if (raw) return JSON.parse(raw) as Dial[];
  } catch {
    // Storage unavailable: fall through to the demo set.
  }
  return structuredClone(DEMO_DIALS);
}

let dialStore: Dial[] | null = null;

/** Dials the brain mock knows (its own store; also the fallback while the controls mock is not built). */
export function localDials(): Dial[] {
  dialStore ??= readDials();
  return dialStore;
}

function saveDials(): void {
  try {
    localStorage.setItem(DIALS_KEY, JSON.stringify(localDials()));
  } catch {
    // In memory only.
  }
}

function slug(s: string): string {
  return s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 32) || "dial";
}

let warnedFallback = false;

function fallbackNote(e: unknown): void {
  if (warnedFallback) return;
  warnedFallback = true;
  console.info(`[mock] controls mock not available (${e instanceof Error ? e.message : String(e)}); brain dials use the brain mock's own store.`);
}

export async function buildDial(ctx: MockV2Context, streamId: string, draft: DialDraft): Promise<Dial> {
  const shape = shapeOf(draft.model_id);
  const name = draft.name.trim();
  const pos = draft.positive.map((s) => s.trim()).filter(Boolean);
  const neg = draft.negative.map((s) => s.trim()).filter(Boolean);
  if (!name) throw new Error("The dial needs a name.");
  if (pos.length < 5 || neg.length < 5) throw new Error(`Each side needs at least 5 examples (you have ${pos.length} "more like these" and ${neg.length} "less like these").`);
  if (pos.length > 64 || neg.length > 64) throw new Error("Each side can have at most 64 examples.");
  if (!ctx.installed().includes(draft.model_id)) throw new Error(`${shape.name} is not installed on this Mac. Download it in Settings or pick another model.`);

  const progress = (message: string) => ctx.emit(streamId, { type: "brain_progress", message });
  const total = shape.build_secs * 1000 * TIME_SCALE;
  const n = shape.n_layers;
  if (shape.pauses_chat) {
    progress("Pausing the chat model to make room in memory");
    await ctx.wait(streamId, total * 0.06);
  }
  progress(`Loading ${shape.name}`);
  await ctx.wait(streamId, total * 0.12);
  const per = (total * 0.6) / (pos.length + neg.length);
  for (let i = 0; i < pos.length; i++) {
    progress(`Reading "more like these" example ${i + 1} of ${pos.length}`);
    await ctx.wait(streamId, per);
  }
  for (let i = 0; i < neg.length; i++) {
    progress(`Reading "less like these" example ${i + 1} of ${neg.length}`);
    await ctx.wait(streamId, per);
  }
  progress(`Comparing the two sides on each of the ${n} layers`);
  await ctx.wait(streamId, total * 0.12);
  // Where the difference is largest: a band a little past the middle.
  const center = Math.round(n * (0.48 + hash(name, "c") * 0.1));
  const half = Math.round(n * 0.2);
  const layerStart = clamp(center - half, 1, n - 2);
  const layerEnd = clamp(center + half - 1, layerStart + 1, n - 2);
  progress(`Strongest on layers ${layerStart + 1} to ${layerEnd + 1}; saving the dial`);
  await ctx.wait(streamId, total * 0.1);

  const id = `${slug(name)}-${Math.floor(hash(name, Date.now()) * 0xffff).toString(16).padStart(4, "0")}`;
  // Fewer examples give a noisier direction, so the suggested strength is gentler.
  const fewness = clamp((Math.min(pos.length, neg.length) - 5) / 20, 0, 1);
  const base = draft.model_id === "qwen3.5-2b" ? 1.1 : draft.model_id === "qwen3.5-9b" ? 0.9 : 1;
  const dial: Dial = {
    id,
    name,
    description: draft.description.trim(),
    positive: pos,
    negative: neg,
    model_id: draft.model_id,
    file: `dials/${id}.gguf`,
    layer_start: layerStart,
    layer_end: layerEnd,
    recommended_strength: round(base * (0.85 + fewness * 0.3), 1),
    created: new Date().toISOString(),
  };
  localDials().push(dial);
  saveDials();
  try {
    addDial(dial);
  } catch (e) {
    fallbackNote(e);
  }
  progress("Done");
  return dial;
}

export async function deleteDial(ctx: MockV2Context, dialId: string): Promise<void> {
  await ctx.wait(null, 250);
  const store = localDials();
  const i = store.findIndex((d) => d.id === dialId);
  let removed = i >= 0;
  if (removed) {
    store.splice(i, 1);
    saveDials();
  }
  const fb = fallbackState();
  for (const a of fb.assistants) a.dials = a.dials.filter((d) => d.dial_id !== dialId);
  saveFallback();
  try {
    removeDial(dialId);
    removed = true;
  } catch (e) {
    fallbackNote(e);
  }
  if (!removed) throw new Error("That brain dial no longer exists.");
}

// ---- Demo dial in the controls mock -------------------------------------------------

/**
 * The controls mock starts with no dials. Once it is built, add the demo dial
 * to it one time, so the brain dials screen has something to try. Until then
 * addDial throws and nothing is seeded (the fallback below shows the dial).
 */
function seedDemoDials(): void {
  try {
    if (localStorage.getItem(SEEDED_KEY)) return;
  } catch {
    return;
  }
  try {
    // The controls mock already starts with its own "Cheerful": do not add a second one.
    const have = dialNames();
    for (const d of localDials()) if (DEMO_DIALS.some((x) => x.id === d.id) && !have.includes(d.name)) addDial(structuredClone(d));
    localStorage.setItem(SEEDED_KEY, "1");
  } catch {
    // Controls mock not built yet: try again next time the app loads.
  }
}

seedDemoDials();

// ---- Fallback controls ------------------------------------------------------------
//
// Only used while mock-v2/controls.ts still throws "not built yet" (the Controls
// engineer replaces it). The brain screens call these through ui/brain/data.ts
// so they keep working in the browser demo: dials come from this module's store,
// two sample assistants can take a dial, and changes can be undone.

interface FallbackState {
  assistants: Assistant[];
  changes: Change[];
}

function sampleAssistants(): Assistant[] {
  const base = { examples: [], format: "free" as const, sampling: { thinking: "auto" as const }, model: null, use_memory: true };
  return [
    { id: "writing-helper", name: "Writing helper", icon: "", instructions: "Help me write clear, friendly emails and notes.", dials: [], ...base },
    { id: "study-buddy", name: "Study buddy", icon: "", instructions: "Explain things patiently, step by step, like a tutor.", dials: [], ...base, format: "step_by_step" },
  ];
}

let fallback: FallbackState | null = null;

function fallbackState(): FallbackState {
  if (fallback) return fallback;
  try {
    const raw = localStorage.getItem(FALLBACK_KEY);
    if (raw) fallback = JSON.parse(raw) as FallbackState;
  } catch {
    // Start fresh.
  }
  fallback ??= { assistants: sampleAssistants(), changes: [] };
  return fallback;
}

function saveFallback(): void {
  try {
    localStorage.setItem(FALLBACK_KEY, JSON.stringify(fallbackState()));
  } catch {
    // In memory only.
  }
}

/** Controls as the brain screens need them: the dials and the assistants. */
export function fallbackControls(): Controls {
  const fb = fallbackState();
  return structuredClone({
    schema_version: 1,
    priorities: { quality: 1, speed: 1, battery: 1, headroom: 1 },
    rules: [],
    models: { pinned: {}, blocked: [] },
    generation: { thinking: "auto" },
    tools: { per_tool: {}, ask_before_web_after_reading: true },
    team: { mode: "auto", max_helpers: null },
    assistants: fb.assistants,
    default_assistant: null,
    memory: [],
    dials: localDials(),
    xray_words: true,
    changes: fb.changes,
  } satisfies Controls);
}

function dialName(id: string): string {
  return localDials().find((d) => d.id === id)?.name ?? "a brain dial";
}

function strengthText(s: number): string {
  return `${s > 0 ? "+" : ""}${s.toFixed(1)}`;
}

/** Saves the assistants' brain dials (the only part the brain screens change) and logs them in plain words. */
export function fallbackSaveControls(next: Controls): Change[] {
  const fb = fallbackState();
  const made: Change[] = [];
  let id = fb.changes.reduce((n, c) => Math.max(n, c.id), 0) + 1;
  const at = new Date().toISOString();
  for (const a of next.assistants) {
    const cur = fb.assistants.find((x) => x.id === a.id);
    if (!cur) continue;
    const before = cur.dials;
    const after = a.dials.map((d) => ({ dial_id: d.dial_id, strength: d.strength }));
    if (JSON.stringify(before) === JSON.stringify(after)) continue;
    const added = after.filter((d) => !before.some((b) => b.dial_id === d.dial_id));
    const removed = before.filter((b) => !after.some((d) => d.dial_id === b.dial_id));
    const moved = after.filter((d) => before.some((b) => b.dial_id === d.dial_id && b.strength !== d.strength));
    const parts = [
      ...added.map((d) => `now uses the brain dial "${dialName(d.dial_id)}" at ${strengthText(d.strength)}`),
      ...removed.map((d) => `no longer uses the brain dial "${dialName(d.dial_id)}"`),
      ...moved.map((d) => `uses "${dialName(d.dial_id)}" at ${strengthText(d.strength)} instead of ${strengthText(before.find((b) => b.dial_id === d.dial_id)!.strength)}`),
    ];
    made.push({ id: id++, at, what: `${a.name} ${parts.join(", and ")}.`, path: `assistants.${a.id}.dials`, before, after, undone: false });
    cur.dials = after;
  }
  fb.changes.push(...made);
  saveFallback();
  return structuredClone(made);
}

/** Puts back what a fallback change replaced. */
export function fallbackUndoChange(changeId: number): Change {
  const fb = fallbackState();
  const c = fb.changes.find((x) => x.id === changeId);
  if (!c) throw new Error("That change is no longer in the history.");
  if (c.undone) throw new Error("That change was already undone.");
  const assistantId = c.path.split(".")[1];
  const a = fb.assistants.find((x) => x.id === assistantId);
  if (!a) throw new Error("That assistant no longer exists.");
  a.dials = structuredClone(c.before as DialSetting[]);
  c.undone = true;
  saveFallback();
  return structuredClone(c);
}

// ---- Dial effects for sendMessage -----------------------------------------------

type Family = "cheerful" | "formal" | "concise" | "confident" | "simple" | "custom";

/** Which starter a dial comes from, by its name, id and examples. */
function familyOf(d: { id: string; name: string; positive?: string[] }): Family {
  const s = `${d.id} ${d.name}`.toLowerCase();
  if (/cheer|happy|upbeat|gloom|sad|positiv/.test(s)) return "cheerful";
  if (/formal|casual|polite/.test(s)) return "formal";
  if (/concise|brief|short|wordy|verbose/.test(s)) return "concise";
  if (/confiden|cautious|sure|hedg/.test(s)) return "confident";
  if (/simple|plain|technical|jargon/.test(s)) return "simple";
  return "custom";
}

interface Canned {
  prompt: RegExp;
  neutral: string;
  more: string;
  less: string;
  tooMuchMore: string;
  tooMuchLess: string;
}

const CANNED: Record<Exclude<Family, "custom">, Canned> = {
  cheerful: {
    prompt: /rainy monday/i,
    neutral: "Rain taps on the window while the city slowly wakes up. People hurry to the bus with umbrellas and coffee, and the week begins.",
    more: "Rain drums a cheerful rhythm on the window as the city stretches awake! Bright umbrellas bob down the street like balloons, and a warm coffee makes it a cozy start to a fresh new week.",
    less: "Rain drips down the grey window as the city drags itself awake. Wet commuters trudge to the bus under heavy skies, and the long week stretches ahead.",
    tooMuchMore: "Rain rain wonderful rain! The happiest, sunniest, brightest Monday, so so happy, joy joy, wonderful wonderful morning of wonderful joy and happy happy happy",
    tooMuchLess: "Grey. Grey rain, grey city, nothing, nothing ever changes, the dark the dark, heavy, heavy, no point, the long grey nothing nothing",
  },
  formal: {
    prompt: /meeting.*thursday|thursday.*meeting/i,
    neutral: "Hi team, quick update: our meeting has moved to Thursday at the same time. See you then!",
    more: "Dear colleagues, please note that our scheduled meeting has been moved to Thursday at the usual time. Kindly update your calendars accordingly. Best regards.",
    less: "Hey all! Heads up, the meeting's now on Thursday, same time. See ya there!",
    tooMuchMore: "Dear esteemed colleagues, it is hereby respectfully notified, pursuant to the aforementioned, that the aforementioned meeting, aforementioned, shall be hereby henceforth",
    tooMuchLess: "yo yo yo meeting thursday lol same time whatever ya know lol lol yo",
  },
  concise: {
    prompt: /boil an egg/i,
    neutral: "Put the egg in a pot of cold water, bring it to a boil, then simmer for 7 minutes for a firm yolk (5 for a soft one). Cool it in cold water before peeling.",
    more: "Boil water, add the egg, cook 7 minutes, cool, peel.",
    less: "Boiling an egg is one of those simple kitchen skills that is really worth getting just right. First, take a pot that is large enough for the egg to sit in a single layer, and fill it with cold water so the egg is covered by about two centimeters. Then place the pot on the stove over a medium-high heat and wait patiently until the water reaches a rolling boil. Once it does, lower the heat a little and let it simmer for around 7 minutes if you like a firm yolk, or about 5 minutes if you prefer it soft and runny. Finally, move the egg into a bowl of cold water for a minute or two, which also makes the shell easier to peel.",
    tooMuchMore: "Egg. Boil. 7. Peel.",
    tooMuchLess: "Boiling an egg, which is to say the act of boiling, which is to say heating, an egg, which is to say, in other words, as it were, to put it another way, an egg, boiled, which is to say",
  },
  confident: {
    prompt: /train or drive|drive or (take )?the train/i,
    neutral: "In most big cities the train is faster at rush hour, because it skips traffic and parking. Driving can win late at night or when the station is far away.",
    more: "Take the train. In a big city it beats driving at rush hour, and you skip parking too.",
    less: "It might depend on a lot of things, so I am not completely sure. The train could perhaps be faster at busy times, although driving may sometimes work better; it would probably be worth checking both.",
    tooMuchMore: "Train. Always. Absolutely always the train, no question, never drive, train train, guaranteed, certain, certain, certain",
    tooMuchLess: "I really cannot say, perhaps, maybe, it might possibly depend, I am not sure, perhaps not, maybe, it is hard to say, possibly, perhaps",
  },
  simple: {
    prompt: /computer virus/i,
    neutral: "A computer virus is a harmful program that spreads from computer to computer and can damage files or steal information.",
    more: "A computer virus is a bad program that copies itself onto your computer. It can break things or steal your information, a bit like a cold that spreads between people.",
    less: "A computer virus is self-replicating malicious code that attaches to host executables or documents, propagates through file transfer or network vectors, and executes a payload such as data exfiltration or corruption.",
    tooMuchMore: "A virus is bad. It is a bad thing. Bad. It is bad for the computer. Very bad. Bad bad thing.",
    tooMuchLess: "A polymorphic self-replicating heuristic-evasive payload vector exploiting kernel-mode ring-0 syscall interception via obfuscated shellcode trampolines in PE section headers",
  },
};

const WRAP: Record<Exclude<Family, "custom">, { more: [string, string]; less: [string, string] }> = {
  cheerful: { more: ["What a lovely thing to ask! ", " Hope this brightens your day!"], less: ["Well, here it is, for what it is worth. ", " Not that it changes much."] },
  formal: { more: ["Certainly. ", " Please let me know if I may be of further assistance."], less: ["Sure thing! ", " Cheers!"] },
  concise: { more: ["", ""], less: ["Let me walk you through this carefully and in full. ", " I hope that covers everything you might want to know, with all the detail you could need."] },
  confident: { more: ["", " That is the clear answer."], less: ["I am not entirely sure, but perhaps: ", " You may want to double-check this."] },
  simple: { more: ["In simple words: ", ""], less: ["", " (Technically, several underlying mechanisms are involved here.)"] },
};

function firstSentence(text: string): string {
  const m = text.match(/^[\s\S]*?[.!?](\s|$)/);
  return (m ? m[0] : text).trim();
}

/**
 * Hook for MockBackend.sendMessage: the answer as the brain dials in
 * `overrides.dials` would shift it, or null when no dial applies (keep your own
 * answer). Use it as
 *   text = dialTone(req.overrides?.dials, req.text, text) ?? text;
 * Dials the brain mock knows (built in this browser, plus the demo dial) are
 * recognized by id; pass `known` to add dials from the controls mock.
 *
 * For the starter test prompts (rainy Monday, meeting on Thursday, boiling an
 * egg, train or drive, computer virus) it returns matched answers for -s, 0 and
 * +s, so the test bench shows a clean side-by-side. Strengths far above the
 * dial's recommended strength return a broken, rambling answer on purpose:
 * strong settings really do that.
 */
export function dialTone(overridesDials: DialSetting[] | null | undefined, prompt = "", baseText = "", known: Dial[] = []): string | null {
  if (!overridesDials || overridesDials.length === 0) return null;
  const all = [...known, ...localDials()];
  let text: string | null = null;
  for (const setting of overridesDials) {
    const dial = all.find((d) => d.id === setting.dial_id);
    if (!dial) continue;
    const family = familyOf(dial);
    const ratio = setting.strength / (dial.recommended_strength || 1);
    const mag = Math.abs(ratio);
    const dir = ratio >= 0 ? "more" : "less";
    if (family !== "custom") {
      const canned = CANNED[family];
      if (canned.prompt.test(prompt)) {
        if (mag < 0.25) text ??= canned.neutral;
        else if (mag > 2.2) text = dir === "more" ? canned.tooMuchMore : canned.tooMuchLess;
        else text = canned[dir];
        continue;
      }
    }
    if (mag < 0.25) continue;
    const base: string = text ?? baseText ?? "";
    if (!base) continue;
    if (family === "custom") {
      const side = dir === "more" ? dial.positive : dial.negative;
      const flavor = side[Math.floor(hash(prompt, dial.id) * side.length)] ?? "";
      text = mag > 2.2 ? `${firstSentence(base)} ${flavor} ${flavor} ${flavor}`.trim() : `${base} ${flavor}`.trim();
      continue;
    }
    if (mag > 2.2) {
      const tail = (dir === "more" ? CANNED[family].tooMuchMore : CANNED[family].tooMuchLess).split(/[,.] /).slice(-4).join(", ");
      text = `${firstSentence(base)} ${tail}`;
      continue;
    }
    if (family === "concise" && dir === "more") {
      text = firstSentence(base);
      continue;
    }
    const [pre, post] = WRAP[family][dir];
    text = `${pre}${base}${post}`;
  }
  return text;
}
