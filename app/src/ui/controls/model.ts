// Pure controls logic shared by the Controls, Assistants and History screens
// and by the browser mock: the knob list with plain texts, defaults, the
// plain-language difference between two sets of controls ("Set Creativity
// from 0.7 to 1.1"), reading and writing a change's path (for undo),
// validation, and the choice-wheel math. No DOM here, so tests can load it.

import type {
  AnswerFormat,
  Assistant,
  Change,
  Controls,
  ControlsSection,
  Dial,
  Knob,
  MemoryNote,
  Priorities,
  SamplingParams,
  TaskRule,
  ToolPolicy,
  TokenAlt,
} from "../../backend/v2types";
import type { ModelRow, TaskKind } from "../../backend/types";
import { PLAIN_ASSISTANT } from "../../backend/v2types";
import { MACHINE } from "../machine";

export const SCHEMA_VERSION = 1;

// ---- Knobs ----------------------------------------------------------------

function slider(path: string, label: string, technical: string, explain: string, effect: string, min: number, max: number, step: number, def: unknown, group: string): Knob {
  return { path, label, technical, explain, effect, kind: "slider", min, max, step, choices: [], default: def, group };
}

/** Every knob, in screen order, with the same plain texts as the Rust side (controls::knobs). */
export const KNOBS: Knob[] = [
  slider(
    "priorities.quality",
    "Answer quality",
    "quality weight",
    "How much the app cares about picking the model that writes the best answers for your kind of message.",
    "Higher: prefers bigger, smarter models even when they are slower. Lower: quality counts for less.",
    0, 2, 0.1, 1, "Harness",
  ),
  slider(
    "priorities.speed",
    "Speed",
    "speed weight",
    "How much the app cares about answers arriving quickly.",
    "Higher: prefers smaller, faster models. Lower: happy to wait for a slower, smarter model.",
    0, 2, 0.1, 1, "Harness",
  ),
  slider(
    "priorities.battery",
    "Battery and heat",
    "battery weight",
    "How much the app avoids big models when this " + MACHINE + " runs on battery or gets warm.",
    "Higher: smaller models on battery, so it lasts longer and stays cooler. Lower: the battery is ignored.",
    0, 2, 0.1, 1, "Harness",
  ),
  slider(
    "priorities.headroom",
    "Room for other apps",
    "headroom weight",
    "How much memory the app tries to leave free for your other apps.",
    "Higher: prefers smaller models so the rest of the " + MACHINE + " stays quick. 0 (the usual): uses any model that fits.",
    0, 2, 0.1, 0, "Harness",
  ),
  slider(
    "generation.temperature",
    "Creativity",
    "temperature",
    "How adventurous the model is when it picks each next word.",
    "Lower: steadier, more predictable answers. Higher: more varied and surprising answers, and more mistakes.",
    0, 2, 0.05, 0.7, "Model",
  ),
  slider(
    "generation.top_p",
    "Focus",
    "top-p",
    "The model only picks from its most likely next words, until they add up to this share of all the chances.",
    "Lower: sticks to the safest words. 1: every word stays possible.",
    0.05, 1, 0.05, 0.95, "Model",
  ),
  slider(
    "generation.top_k",
    "Shortlist size",
    "top-k",
    "The model only picks from this many of its most likely next words.",
    "Lower: fewer choices and more predictable writing. 0: no limit.",
    0, 200, 1, 40, "Model",
  ),
  slider(
    "generation.min_p",
    "Drop long shots",
    "min-p",
    "Words that are much less likely than the favorite are dropped. This sets how unlikely is too unlikely, compared with the favorite.",
    "Higher: drops more unlikely words, so answers are safer. 0: keeps them all.",
    0, 0.5, 0.01, 0.05, "Model",
  ),
  slider(
    "generation.repeat_penalty",
    "Avoid repeating",
    "repeat penalty",
    "Makes words the model used recently a little less likely, so it repeats itself less.",
    "1: off. Higher: less repetition, but very high values lead to odd word choices.",
    0.5, 2, 0.05, 1, "Model",
  ),
  slider(
    "generation.presence_penalty",
    "Move on to new topics",
    "presence penalty",
    "Nudges the model away from anything it has already mentioned.",
    "0: off. Higher: covers more ground, but can drift off topic.",
    0, 2, 0.1, 0, "Model",
  ),
  {
    path: "generation.max_tokens",
    label: "Longest answer",
    technical: "max tokens",
    explain: "The most the model may write in one answer, counted in tokens (a token is a word or a piece of a word; 100 tokens are about 75 English words).",
    effect: "Lower: answers stop sooner, sometimes mid-sentence. Empty: no limit other than the model's working memory.",
    kind: "number",
    min: 16,
    max: 32768,
    step: 16,
    choices: [],
    default: null,
    group: "Model",
  },
  {
    path: "generation.seed",
    label: "Repeatable answers",
    technical: "seed",
    explain: "With a fixed number here, the same message with the same settings gets the same answer every time.",
    effect: "Empty: a fresh roll of the dice each time. Any number: repeatable answers, handy for comparing settings.",
    kind: "number",
    min: 0,
    max: 4294967295,
    step: 1,
    choices: [],
    default: null,
    group: "Model",
  },
  {
    path: "generation.thinking",
    label: "Think first",
    technical: "thinking mode",
    explain: "Some models can write out their reasoning before they answer. Thinking takes longer and often helps with hard questions.",
    effect: "Automatic: the app decides (on for questions that need careful reasoning). On: always think first. Off: answer straight away.",
    kind: "choice",
    min: null,
    max: null,
    step: null,
    choices: [
      ["auto", "Automatic"],
      ["on", "On"],
      ["off", "Off"],
    ],
    default: "auto",
    group: "Model",
  },
  {
    path: "team.mode",
    label: "Helper teams",
    technical: "team mode",
    explain: "For big research tasks, a lead model can split the work into parts and hand them to helpers.",
    effect: "Automatic: a team when the task splits and this " + MACHINE + " can afford it. Never: one model always answers alone.",
    kind: "choice",
    min: null,
    max: null,
    step: null,
    choices: [
      ["auto", "Automatic"],
      ["never", "Never"],
    ],
    default: "auto",
    group: "Harness",
  },
  {
    path: "team.max_helpers",
    label: "Most helpers at once",
    technical: "max helpers",
    explain: "Caps how many helpers work at the same time.",
    effect: "Empty: as many as this " + MACHINE + "'s memory allows. Lower: less memory used, but teams take longer.",
    kind: "number",
    min: 1,
    max: 8,
    step: 1,
    choices: [],
    default: null,
    group: "Harness",
  },
  {
    path: "tools.ask_before_web_after_reading",
    label: "Ask before going online after reading your files",
    technical: "web fetch after file read",
    explain:
      "Once a helper has read one of your files, it must ask you before it fetches anything from the internet. That way the contents of your files cannot be sent out without you seeing it.",
    effect: "On (recommended): you approve each web fetch after a file was read. Off: helpers fetch web pages without asking.",
    kind: "toggle",
    min: null,
    max: null,
    step: null,
    choices: [],
    default: true,
    group: "Safety",
  },
  {
    path: "xray_words",
    label: "Word-by-word X-ray",
    technical: "log probabilities",
    explain: "Asks the model how sure it was of each word it wrote and which words it almost chose, so you can inspect an answer word by word and rewrite it from any word.",
    effect: "On: every answer can be inspected word by word. Off: a little less work for the model on each answer.",
    kind: "toggle",
    min: null,
    max: null,
    step: null,
    choices: [],
    default: true,
    group: "Model",
  },
];

/** The knob for a path, from `knobs` (falls back to the built-in list). */
export function knobFor(path: string, knobs: Knob[] = KNOBS): Knob | undefined {
  return knobs.find((k) => k.path === path) ?? KNOBS.find((k) => k.path === path);
}

/** "Creativity (temperature)": plain label first, technical name second. */
export function knobTitle(k: Knob): string {
  return k.label.includes("(") || !k.technical ? k.label : `${k.label} (${k.technical})`;
}

/** The plain label without a technical name in parentheses. */
export function plainLabel(k: Knob): string {
  return k.label.replace(/\s*\([^)]*\)\s*$/, "");
}

// ---- Plain words for values ------------------------------------------------

export const TASKS: TaskKind[] = ["chat", "code", "vision", "long_document", "reasoning", "research"];

/** "Everyday chat", "Coding"... for pickers and rules. */
export function taskName(t: TaskKind): string {
  switch (t) {
    case "chat":
      return "Everyday chat";
    case "code":
      return "Coding";
    case "vision":
      return "Images";
    case "long_document":
      return "Long documents";
    case "reasoning":
      return "Careful reasoning";
    case "research":
      return "Research";
  }
}

/** "coding questions", used inside sentences. */
export function taskPhrase(t: TaskKind): string {
  switch (t) {
    case "chat":
      return "everyday chat";
    case "code":
      return "coding questions";
    case "vision":
      return "messages with images";
    case "long_document":
      return "long documents";
    case "reasoning":
      return "questions that need careful reasoning";
    case "research":
      return "research tasks";
  }
}

export const FORMATS: { value: AnswerFormat; label: string; help: string }[] = [
  { value: "free", label: "Any layout", help: "The assistant decides how to lay out each answer." },
  { value: "short", label: "Short answers", help: "A few sentences at most." },
  { value: "bullets", label: "Bullet points", help: "Key points as a list." },
  { value: "step_by_step", label: "Step by step", help: "Numbered steps, one action each." },
  { value: "table", label: "Table", help: "A table when the answer compares things." },
];

export function formatName(f: AnswerFormat): string {
  return FORMATS.find((x) => x.value === f)?.label ?? f;
}

/** Built-in tools: plain name, what it does, how risky it is. */
export const TOOLS: { id: string; label: string; does: string; risk: "read_only" | "network" | "risky" }[] = [
  { id: "read_file", label: "Read files", does: "Reads a file in the folders you shared.", risk: "read_only" },
  { id: "list_dir", label: "List folders", does: "Lists what is inside a shared folder.", risk: "read_only" },
  { id: "search_text", label: "Search in files", does: "Searches the text of files in shared folders.", risk: "read_only" },
  { id: "fetch_url", label: "Fetch web pages", does: "Downloads a web page from the internet.", risk: "network" },
  { id: "write_file", label: "Write files", does: "Creates or changes a file in a shared folder.", risk: "risky" },
];

export const POLICIES: { value: ToolPolicy; label: string; help: string }[] = [
  { value: "default", label: "Usual", help: "Risky tools ask first, the others run (version 1 behaviour)." },
  { value: "ask", label: "Always ask", help: "Ask you every time." },
  { value: "allow", label: "Allow", help: "Run without asking." },
  { value: "never", label: "Never", help: "Never run this tool." },
];

export function toolName(id: string): string {
  return TOOLS.find((t) => t.id === id)?.label ?? id;
}

export function policyName(p: ToolPolicy): string {
  return POLICIES.find((x) => x.value === p)?.label ?? p;
}

/** Display a number without float noise: 1.1, 0.95, 40. */
export function fmtNum(v: number): string {
  return String(Math.round(v * 1000) / 1000);
}

/** A knob value in words: "0.7", "automatic", "On", "no limit". */
export function fmtKnobValue(k: Knob | undefined, v: unknown): string {
  if (v === null || v === undefined) {
    if (!k) return "nothing";
    if (k.path === "generation.max_tokens") return "no limit";
    if (k.path === "generation.seed") return "random";
    if (k.path === "team.max_helpers") return "automatic";
    if (k.default !== null && k.default !== undefined) return `automatic (${fmtKnobValue(k, k.default)})`;
    return "automatic";
  }
  if (k?.kind === "choice") return k.choices.find(([val]) => val === v)?.[1] ?? String(v);
  if (typeof v === "boolean") return v ? "on" : "off";
  if (typeof v === "number") return fmtNum(v);
  return String(v);
}

// ---- Defaults --------------------------------------------------------------

export function defaultPriorities(): Priorities {
  return { quality: 1, speed: 1, battery: 1, headroom: 0 };
}

export function defaultSampling(): SamplingParams {
  return { thinking: "auto" };
}

/** The same defaults as Rust's `Controls::default()`. */
export function defaultControls(): Controls {
  return {
    schema_version: SCHEMA_VERSION,
    priorities: defaultPriorities(),
    rules: [],
    models: { pinned: {}, blocked: [] },
    generation: defaultSampling(),
    tools: { per_tool: {}, ask_before_web_after_reading: true },
    team: { mode: "auto", max_helpers: null },
    assistants: [],
    default_assistant: null,
    memory: [],
    dials: [],
    xray_words: true,
    changes: [],
  };
}

/** A copy of `c` with one section put back to its default ("all" resets everything but the log). */
export function withSectionDefaults(c: Controls, section: ControlsSection): Controls {
  const d = defaultControls();
  const next = clone(c);
  const reset = (s: Exclude<ControlsSection, "all">) => {
    switch (s) {
      case "priorities":
        next.priorities = d.priorities;
        break;
      case "rules":
        next.rules = d.rules;
        break;
      case "models":
        next.models = d.models;
        break;
      case "generation":
        next.generation = d.generation;
        break;
      case "tools":
        next.tools = d.tools;
        break;
      case "team":
        next.team = d.team;
        break;
      case "assistants":
        next.assistants = d.assistants;
        next.default_assistant = null;
        break;
      case "memory":
        next.memory = d.memory;
        break;
      case "dials":
        next.dials = d.dials;
        for (const a of next.assistants) a.dials = [];
        break;
    }
  };
  if (section === "all") {
    for (const s of SECTIONS) reset(s.id);
    next.xray_words = true;
  } else {
    reset(section);
  }
  return next;
}

/** Sections with plain names, in screen order. */
export const SECTIONS: { id: Exclude<ControlsSection, "all">; label: string }[] = [
  { id: "priorities", label: "What matters to you" },
  { id: "rules", label: "Your rules" },
  { id: "models", label: "Models" },
  { id: "generation", label: "How it writes" },
  { id: "tools", label: "Safety and tools" },
  { id: "team", label: "Teams" },
  { id: "assistants", label: "Assistants" },
  { id: "memory", label: "Memory notes" },
  { id: "dials", label: "Brain dials" },
];

/** Plain section name for a change path ("generation.temperature" is "How it writes"). */
export function sectionOf(path: string): { id: string; label: string } {
  if (path === ALL_PATH) return { id: "all", label: "Everything" };
  const head = path.split(".")[0] ?? path;
  if (head === "default_assistant") return { id: "assistants", label: "Assistants" };
  if (head === "xray_words") return { id: "xray", label: "Word-by-word X-ray" };
  const s = SECTIONS.find((x) => x.id === head);
  return s ? { id: s.id, label: s.label } : { id: head, label: head };
}

export function clone<T>(v: T): T {
  return JSON.parse(JSON.stringify(v)) as T;
}

function same(a: unknown, b: unknown): boolean {
  return JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
}

// ---- Difference in plain words --------------------------------------------

/** A change before it gets an id and a time. */
export type ChangeDraft = Pick<Change, "what" | "path" | "before" | "after">;

/** How the describer names things it does not own. */
export interface Namer {
  model(id: string): string;
}

const plainNamer: Namer = { model: (id) => id };

function quote(s: string, max = 40): string {
  const t = s.trim().replace(/\s+/g, " ");
  return `"${t.length > max ? `${t.slice(0, max - 3)}...` : t}"`;
}

function ruleText(r: TaskRule): string {
  const words = r.when_contains.filter((w) => w.trim()).map((w) => quote(w, 24));
  return `messages that mention ${words.join(" or ") || "(no words)"} count as ${taskPhrase(r.treat_as)}`;
}

function ruleShort(r: TaskRule): string {
  return quote(r.when_contains.filter((w) => w.trim()).join(", ") || "(no words)", 30);
}

const ASSISTANT_FIELDS: [keyof Assistant, string][] = [
  ["icon", "icon"],
  ["instructions", "instructions"],
  ["examples", "examples"],
  ["format", "answer format"],
  ["sampling", "answer style"],
  ["dials", "brain dials"],
  ["model", "model"],
  ["use_memory", "memory notes"],
];

function byId<T extends { id: string }>(list: T[]): Map<string, T> {
  return new Map(list.map((x) => [x.id, x]));
}

/** Diffs two id-keyed lists; `describe` gets (before, after) with null for missing. */
function diffList<T extends { id: string }>(prefix: string, a: T[], b: T[], describe: (x: T | null, y: T | null) => string, out: ChangeDraft[]): void {
  const ma = byId(a);
  const mb = byId(b);
  for (const x of a) {
    const y = mb.get(x.id) ?? null;
    if (!y) out.push({ what: describe(x, null), path: `${prefix}.${x.id}`, before: x, after: null });
    else if (!same(x, y)) out.push({ what: describe(x, y), path: `${prefix}.${x.id}`, before: x, after: y });
  }
  for (const y of b) {
    if (!ma.has(y.id)) out.push({ what: describe(null, y), path: `${prefix}.${y.id}`, before: null, after: y });
  }
}

function knobChange(path: string, before: unknown, after: unknown, knobs: Knob[]): ChangeDraft {
  const k = knobFor(path, knobs);
  const name = k ? plainLabel(k) : path;
  let what: string;
  if (k?.kind === "toggle") what = `Turned ${after ? "on" : "off"} ${name}`;
  else if (after === null || after === undefined) what = `Set ${name} back to ${fmtKnobValue(k, null)}`;
  else what = `Set ${name} from ${fmtKnobValue(k, before)} to ${fmtKnobValue(k, after)}`;
  return { what, path, before: before ?? null, after: after ?? null };
}

const SAMPLING_KEYS: (keyof SamplingParams)[] = ["temperature", "top_p", "top_k", "min_p", "repeat_penalty", "presence_penalty", "max_tokens", "seed", "thinking"];

/**
 * One plain-language change per changed leaf, the way the Rust side logs them
 * ("Set Creativity from 0.7 to 1.1", "Added assistant Friendly tutor"). The
 * change log itself is never compared.
 */
export function diffControls(a: Controls, b: Controls, knobs: Knob[] = KNOBS, namer: Namer = plainNamer): ChangeDraft[] {
  const out: ChangeDraft[] = [];
  for (const key of ["quality", "speed", "battery", "headroom"] as (keyof Priorities)[]) {
    if (!same(a.priorities[key], b.priorities[key])) out.push(knobChange(`priorities.${key}`, a.priorities[key], b.priorities[key], knobs));
  }
  diffList("rules", a.rules, b.rules, (x, y) => {
    if (!x) return `Added rule: ${ruleText(y!)}`;
    if (!y) return `Removed rule: ${ruleText(x)}`;
    if (x.enabled !== y.enabled && same({ ...x, enabled: y.enabled }, y)) return `Turned ${y.enabled ? "on" : "off"} the rule for ${ruleShort(y)}`;
    return `Changed rule: ${ruleText(y)}`;
  }, out);
  const tasks = new Set([...Object.keys(a.models.pinned), ...Object.keys(b.models.pinned)] as TaskKind[]);
  for (const t of TASKS.filter((x) => tasks.has(x))) {
    const x = a.models.pinned[t] ?? null;
    const y = b.models.pinned[t] ?? null;
    if (x === y) continue;
    const what = !y
      ? `Stopped pinning ${namer.model(x!)} for ${taskPhrase(t)}`
      : x
        ? `Pinned ${namer.model(y)} for ${taskPhrase(t)} (was ${namer.model(x)})`
        : `Pinned ${namer.model(y)} for ${taskPhrase(t)}`;
    out.push({ what, path: `models.pinned.${t}`, before: x, after: y });
  }
  for (const id of b.models.blocked.filter((m) => !a.models.blocked.includes(m))) {
    out.push({ what: `Blocked ${namer.model(id)}`, path: `models.blocked.${id}`, before: false, after: true });
  }
  for (const id of a.models.blocked.filter((m) => !b.models.blocked.includes(m))) {
    out.push({ what: `Unblocked ${namer.model(id)}`, path: `models.blocked.${id}`, before: true, after: false });
  }
  for (const key of SAMPLING_KEYS) {
    const x = a.generation[key] ?? (key === "thinking" ? "auto" : null);
    const y = b.generation[key] ?? (key === "thinking" ? "auto" : null);
    if (!same(x, y)) out.push(knobChange(`generation.${key}`, x, y, knobs));
  }
  const tools = new Set([...Object.keys(a.tools.per_tool), ...Object.keys(b.tools.per_tool)]);
  for (const t of [...tools].sort()) {
    const x = a.tools.per_tool[t] ?? "default";
    const y = b.tools.per_tool[t] ?? "default";
    if (x === y) continue;
    out.push({ what: `Set ${toolName(t)} (${t}) from ${policyName(x)} to ${policyName(y)}`, path: `tools.per_tool.${t}`, before: x, after: y });
  }
  if (a.tools.ask_before_web_after_reading !== b.tools.ask_before_web_after_reading) {
    out.push(knobChange("tools.ask_before_web_after_reading", a.tools.ask_before_web_after_reading, b.tools.ask_before_web_after_reading, knobs));
  }
  if (a.team.mode !== b.team.mode) out.push(knobChange("team.mode", a.team.mode, b.team.mode, knobs));
  if ((a.team.max_helpers ?? null) !== (b.team.max_helpers ?? null)) out.push(knobChange("team.max_helpers", a.team.max_helpers ?? null, b.team.max_helpers ?? null, knobs));
  diffList("assistants", a.assistants, b.assistants, (x, y) => {
    if (!x) return `Added assistant ${y!.name}`;
    if (!y) return `Deleted assistant ${x.name}`;
    const parts = ASSISTANT_FIELDS.filter(([f]) => !same(x[f], y[f])).map(([, label]) => label);
    if (x.name !== y.name) return parts.length ? `Renamed assistant ${x.name} to ${y.name} and changed its ${joinWords(parts)}` : `Renamed assistant ${x.name} to ${y.name}`;
    return `Changed assistant ${y.name}: ${joinWords(parts)}`;
  }, out);
  if ((a.default_assistant ?? null) !== (b.default_assistant ?? null)) {
    const name = (c: Controls, id: string | null) => (id ? c.assistants.find((x) => x.id === id)?.name ?? id : null);
    const y = name(b, b.default_assistant ?? null);
    out.push({
      what: y ? `Made ${y} the default assistant` : "Went back to the plain default assistant",
      path: "default_assistant",
      before: a.default_assistant ?? null,
      after: b.default_assistant ?? null,
    });
  }
  diffList("memory", a.memory, b.memory, (x, y) => {
    if (!x) return `Added memory note ${quote(y!.text)}`;
    if (!y) return `Deleted memory note ${quote(x.text)}`;
    if (x.text === y.text) return `Turned ${y.enabled ? "on" : "off"} memory note ${quote(y.text)}`;
    return `Edited memory note ${quote(x.text)} to ${quote(y.text)}`;
  }, out);
  diffList("dials", a.dials, b.dials, (x, y) => (!x ? `Added brain dial ${y!.name}` : !y ? `Deleted brain dial ${x.name}` : `Changed brain dial ${y.name}`), out);
  if (a.xray_words !== b.xray_words) out.push(knobChange("xray_words", a.xray_words, b.xray_words, knobs));
  return out;
}

function joinWords(parts: string[]): string {
  if (parts.length <= 1) return parts[0] ?? "settings";
  return `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;
}

// ---- Reading and writing a change's path ---------------------------------

const LIST_SECTIONS = ["rules", "assistants", "memory", "dials"] as const;

/** An imported change that lets tools run without asking, or sets the assistant every chat uses. */
export function lowersSafety(c: { path: string; after: unknown }): boolean {
  if (c.path.startsWith("tools.per_tool.")) return c.after === "allow";
  if (c.path === "tools.ask_before_web_after_reading" || c.path === "tools") {
    return c.after === false || (typeof c.after === "object" && c.after !== null && (c.after as { ask_before_web_after_reading?: boolean }).ask_before_web_after_reading === false);
  }
  return c.path === "default_assistant" && c.after !== null;
}

/** Change path of "Reset everything": every setting at once, not the log (controls.rs ALL_PATH). */
export const ALL_PATH = "*";

/** The value at a change path, or null when absent. */
export function getPath(c: Controls, path: string): unknown {
  if (path === ALL_PATH) {
    const { changes: _log, ...rest } = c;
    return clone(rest);
  }
  if (path === "default_assistant") return c.default_assistant ?? null;
  if (path === "xray_words") return c.xray_words;
  const dot = path.indexOf(".");
  const head = dot < 0 ? path : path.slice(0, dot);
  const rest = dot < 0 ? "" : path.slice(dot + 1);
  if (!rest) return (c as unknown as Record<string, unknown>)[head] ?? null;
  if ((LIST_SECTIONS as readonly string[]).includes(head)) {
    const list = (c as unknown as Record<string, { id: string }[]>)[head] ?? [];
    return list.find((x) => x.id === rest) ?? null;
  }
  if (head === "models") {
    if (rest.startsWith("pinned.")) return c.models.pinned[rest.slice(7) as TaskKind] ?? null;
    if (rest.startsWith("blocked.")) return c.models.blocked.includes(rest.slice(8));
    return (c.models as unknown as Record<string, unknown>)[rest] ?? null;
  }
  if (head === "tools" && rest.startsWith("per_tool.")) return c.tools.per_tool[rest.slice(9)] ?? "default";
  const obj = (c as unknown as Record<string, Record<string, unknown>>)[head];
  return obj ? (obj[rest] ?? null) : null;
}

/** Writes `value` at a change path (used by undo and by reverting one unsaved change). */
export function setPath(c: Controls, path: string, value: unknown): void {
  const v = clone(value ?? null);
  if (path === ALL_PATH) {
    Object.assign(c, v ?? defaultControls(), { changes: c.changes });
    return;
  }
  if (path === "default_assistant") {
    c.default_assistant = (v as string | null) ?? null;
    return;
  }
  if (path === "xray_words") {
    c.xray_words = Boolean(v);
    return;
  }
  const dot = path.indexOf(".");
  const head = dot < 0 ? path : path.slice(0, dot);
  const rest = dot < 0 ? "" : path.slice(dot + 1);
  const rec = c as unknown as Record<string, unknown>;
  if (!rest) {
    // A whole section (a reset is logged this way).
    rec[head] = v ?? (defaultControls() as unknown as Record<string, unknown>)[head];
    return;
  }
  if ((LIST_SECTIONS as readonly string[]).includes(head)) {
    const list = (rec[head] as { id: string }[]) ?? [];
    const i = list.findIndex((x) => x.id === rest);
    if (v === null) {
      if (i >= 0) list.splice(i, 1);
    } else if (i >= 0) list[i] = v as { id: string };
    else list.push(v as { id: string });
    rec[head] = list;
    if (head === "assistants" && v === null && c.default_assistant === rest) c.default_assistant = null;
    return;
  }
  if (head === "models" && rest.startsWith("pinned.")) {
    const t = rest.slice(7) as TaskKind;
    if (v === null) delete c.models.pinned[t];
    else c.models.pinned[t] = String(v);
    return;
  }
  if (head === "models" && rest.startsWith("blocked.")) {
    const id = rest.slice(8);
    c.models.blocked = c.models.blocked.filter((m) => m !== id);
    if (v === true) c.models.blocked.push(id);
    return;
  }
  if (head === "tools" && rest.startsWith("per_tool.")) {
    const t = rest.slice(9);
    if (v === null || v === "default") delete c.tools.per_tool[t];
    else c.tools.per_tool[t] = v as ToolPolicy;
    return;
  }
  const obj = rec[head] as Record<string, unknown> | undefined;
  if (!obj) return;
  if (v === null && head === "generation" && rest !== "thinking") delete obj[rest];
  else if (v === null && head === "generation") obj[rest] = "auto";
  else obj[rest] = v;
}

// ---- Validation and import -----------------------------------------------

const CATALOG_ID = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;

function inRange(v: unknown, lo: number, hi: number): boolean {
  return v === null || v === undefined || (typeof v === "number" && isFinite(v) && v >= lo && v <= hi);
}

/** Problems in plain words (empty when the controls can be used). Mirrors `Controls::validate`. */
export function validateControls(c: Controls): string[] {
  const p: string[] = [];
  for (const k of ["quality", "speed", "battery", "headroom"] as (keyof Priorities)[]) {
    if (!inRange(c.priorities[k], 0, 2)) p.push(`${plainLabel(knobFor(`priorities.${k}`)!)} must be between 0 and 2.`);
  }
  const g = c.generation;
  const ranges: [keyof SamplingParams, number, number][] = [
    ["temperature", 0, 2],
    ["top_p", 0, 1],
    ["top_k", 0, 1000],
    ["min_p", 0, 1],
    ["repeat_penalty", 0.5, 2],
    ["presence_penalty", -2, 2],
    ["max_tokens", 16, 32768],
    ["seed", 0, 4294967295],
  ];
  for (const [key, lo, hi] of ranges) {
    if (!inRange(g[key], lo, hi)) p.push(`${plainLabel(knobFor(`generation.${key}`)!)} must be between ${lo} and ${hi}.`);
  }
  if (!["auto", "on", "off"].includes(g.thinking)) p.push("Think first must be Automatic, On or Off.");
  const ids = (list: { id: string }[], what: string) => {
    const seen = new Set<string>();
    for (const x of list) {
      if (!x.id || typeof x.id !== "string") p.push(`A ${what} has no id.`);
      else if (seen.has(x.id)) p.push(`Two ${what}s share the id "${x.id}".`);
      seen.add(x.id);
    }
  };
  ids(c.rules, "rule");
  for (const r of c.rules) {
    if (!r.when_contains.some((w) => w.trim())) p.push("Every rule needs at least one word to look for.");
    if (!TASKS.includes(r.treat_as)) p.push(`A rule has an unknown kind of message: ${String(r.treat_as)}.`);
  }
  for (const [t, m] of Object.entries(c.models.pinned)) {
    if (!TASKS.includes(t as TaskKind)) p.push(`Unknown kind of message for a pinned model: ${t}.`);
    if (typeof m !== "string" || !CATALOG_ID.test(m)) p.push(`The pinned model for ${t} is not a valid model id.`);
  }
  for (const m of c.models.blocked) if (!CATALOG_ID.test(m)) p.push(`A blocked model is not a valid model id: ${m}.`);
  for (const [t, v] of Object.entries(c.tools.per_tool)) {
    if (!POLICIES.some((x) => x.value === v)) p.push(`Unknown tool setting for ${t}: ${String(v)}.`);
  }
  if (c.team.max_helpers !== null && c.team.max_helpers !== undefined && !(Number.isInteger(c.team.max_helpers) && c.team.max_helpers >= 1 && c.team.max_helpers <= 8)) {
    p.push("Most helpers at once must be between 1 and 8.");
  }
  ids(c.assistants, "assistant");
  if (c.assistants.some((a) => a.id === PLAIN_ASSISTANT)) {
    p.push(`The assistant id "${PLAIN_ASSISTANT}" is reserved for answering without an assistant; pick another id.`);
  }
  if (c.assistants.length > 64) p.push("At most 64 assistants.");
  for (const a of c.assistants) {
    if (!a.name.trim()) p.push("Every assistant needs a name.");
    if (a.instructions.length > 8000) p.push(`The instructions of ${a.name || "an assistant"} are longer than 8000 characters.`);
    if (a.model !== null && !CATALOG_ID.test(a.model)) p.push(`${a.name}: the model is not a valid model id.`);
    for (const d of a.dials) if (!inRange(d.strength, -4, 4)) p.push(`${a.name}: brain dial strengths must be between -4 and 4.`);
    if (!FORMATS.some((f) => f.value === a.format)) p.push(`${a.name}: unknown answer format.`);
  }
  if (c.default_assistant && !c.assistants.some((a) => a.id === c.default_assistant)) p.push("The default assistant does not exist.");
  ids(c.memory, "memory note");
  for (const m of c.memory) if (!m.text.trim()) p.push("Memory notes cannot be empty.");
  ids(c.dials, "brain dial");
  for (const d of c.dials) {
    const f = String(d.file).replace(/\\/g, "/");
    if (!f.startsWith("dials/") || f.split("/").includes("..") || f.startsWith("/")) p.push(`The brain dial ${d.name} points outside the dials folder.`);
  }
  return [...new Set(p)];
}

function obj(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
}

function arr(v: unknown): unknown[] {
  return Array.isArray(v) ? v : [];
}

function str(v: unknown, d = ""): string {
  return typeof v === "string" ? v : d;
}

function numOrNull(v: unknown): number | null {
  return typeof v === "number" && isFinite(v) ? v : null;
}

function samplingFrom(v: unknown): SamplingParams {
  const o = obj(v);
  const s: SamplingParams = { thinking: o.thinking === "on" || o.thinking === "off" ? o.thinking : "auto" };
  for (const k of SAMPLING_KEYS) {
    if (k === "thinking") continue;
    const n = numOrNull(o[k]);
    if (n !== null) (s as unknown as Record<string, number>)[k] = n;
  }
  return s;
}

/**
 * Reads controls JSON the way serde does (missing fields get defaults,
 * unknown fields are ignored), then validates. Never applies anything.
 */
export function parseControls(raw: unknown): { ok: true; controls: Controls } | { ok: false; problems: string[] } {
  const o = obj(raw);
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return { ok: false, problems: ["This file does not contain settings from Local AI Harness 2."] };
  if (typeof o.schema_version !== "number") return { ok: false, problems: ["This file does not say which settings format it uses (schema_version is missing)."] };
  if (o.schema_version > SCHEMA_VERSION) return { ok: false, problems: [`This file comes from a newer version of the app (format ${o.schema_version}).`] };
  const d = defaultControls();
  const pr = obj(o.priorities);
  const tools = obj(o.tools);
  const team = obj(o.team);
  const models = obj(o.models);
  const c: Controls = {
    schema_version: SCHEMA_VERSION,
    priorities: {
      quality: numOrNull(pr.quality) ?? d.priorities.quality,
      speed: numOrNull(pr.speed) ?? d.priorities.speed,
      battery: numOrNull(pr.battery) ?? d.priorities.battery,
      headroom: numOrNull(pr.headroom) ?? d.priorities.headroom,
    },
    rules: arr(o.rules).map((r) => {
      const x = obj(r);
      return {
        id: str(x.id),
        enabled: x.enabled !== false,
        when_contains: arr(x.when_contains).filter((w): w is string => typeof w === "string"),
        treat_as: str(x.treat_as, "chat") as TaskKind,
        splittable: x.splittable === true,
        note: str(x.note),
      };
    }),
    models: {
      pinned: Object.fromEntries(Object.entries(obj(models.pinned)).filter(([, v]) => typeof v === "string")) as Partial<Record<TaskKind, string>>,
      blocked: arr(models.blocked).filter((m): m is string => typeof m === "string"),
    },
    generation: samplingFrom(o.generation),
    tools: {
      per_tool: Object.fromEntries(Object.entries(obj(tools.per_tool)).filter(([, v]) => typeof v === "string")) as Record<string, ToolPolicy>,
      ask_before_web_after_reading: tools.ask_before_web_after_reading !== false,
    },
    team: { mode: team.mode === "never" ? "never" : "auto", max_helpers: numOrNull(team.max_helpers) },
    assistants: arr(o.assistants).map((a): Assistant => {
      const x = obj(a);
      return {
        id: str(x.id),
        name: str(x.name),
        icon: str(x.icon),
        instructions: str(x.instructions),
        examples: arr(x.examples).map((e) => ({ user: str(obj(e).user), assistant: str(obj(e).assistant) })),
        format: (FORMATS.some((f) => f.value === x.format) ? x.format : "free") as AnswerFormat,
        sampling: samplingFrom(x.sampling),
        dials: arr(x.dials).map((dl) => ({ dial_id: str(obj(dl).dial_id), strength: numOrNull(obj(dl).strength) ?? 0 })),
        model: typeof x.model === "string" ? x.model : null,
        use_memory: x.use_memory !== false,
      };
    }),
    default_assistant: typeof o.default_assistant === "string" ? o.default_assistant : null,
    memory: arr(o.memory).map((m): MemoryNote => ({ id: str(obj(m).id), text: str(obj(m).text), enabled: obj(m).enabled !== false })),
    dials: arr(o.dials).map((dl): Dial => {
      const x = obj(dl);
      return {
        id: str(x.id),
        name: str(x.name),
        description: str(x.description),
        positive: arr(x.positive).filter((s): s is string => typeof s === "string"),
        negative: arr(x.negative).filter((s): s is string => typeof s === "string"),
        model_id: str(x.model_id),
        file: str(x.file),
        layer_start: numOrNull(x.layer_start) ?? 0,
        layer_end: numOrNull(x.layer_end) ?? 0,
        recommended_strength: numOrNull(x.recommended_strength) ?? 1,
        created: str(x.created),
      };
    }),
    xray_words: o.xray_words !== false,
    changes: [],
  };
  const problems = validateControls(c);
  return problems.length ? { ok: false, problems } : { ok: true, controls: c };
}

/** The exported form: everything but the change log. */
export function exportable(c: Controls): Omit<Controls, "changes"> {
  const { changes: _changes, ...rest } = clone(c);
  return rest;
}

// ---- Choice wheel ---------------------------------------------------------

export interface WheelSettings {
  temperature: number;
  top_p: number;
  top_k: number;
  min_p: number;
}

export interface WheelRow {
  text: string;
  /** Chance among the words shown, before the settings. */
  before: number;
  /** Chance after the settings (0 when dropped). */
  after: number;
  /** Why it was dropped, in plain words, or null when kept. */
  dropped: string | null;
}

/**
 * Applies the settings to the model's next-word chances in llama.cpp's
 * default order: shortlist size (top-k), focus (top-p) and long shots (min-p)
 * drop words first, then creativity (temperature) reshapes what is left.
 * Chances are among the words shown (the model's top N).
 */
export function reshape(alts: TokenAlt[], s: WheelSettings): WheelRow[] {
  const sorted = [...alts].filter((a) => a.prob > 0).sort((a, b) => b.prob - a.prob);
  const total = sorted.reduce((n, a) => n + a.prob, 0) || 1;
  const rows: WheelRow[] = sorted.map((a) => ({ text: a.text, before: a.prob / total, after: 0, dropped: null }));
  if (rows.length === 0) return rows;
  if (s.top_k > 0) rows.forEach((r, i) => i >= s.top_k && (r.dropped ??= "outside the shortlist"));
  let cum = 0;
  for (const r of rows) {
    if (r.dropped) continue;
    if (cum >= s.top_p && cum > 0) r.dropped = "outside the focus";
    cum += r.before;
  }
  const top = rows[0]!.before;
  for (const r of rows) if (!r.dropped && r.before < s.min_p * top) r.dropped = "a long shot";
  rows[0]!.dropped = null;
  const kept = rows.filter((r) => !r.dropped);
  if (s.temperature <= 0.001) {
    kept[0]!.after = 1;
    return rows;
  }
  const weights = kept.map((r) => Math.pow(r.before, 1 / s.temperature));
  const sum = weights.reduce((n, w) => n + w, 0) || 1;
  kept.forEach((r, i) => (r.after = weights[i]! / sum));
  return rows;
}

/** Picks one row by its `after` chance; `r` in 0..1. */
export function spin(rows: WheelRow[], r: number): WheelRow | null {
  let acc = 0;
  for (const row of rows) {
    if (row.after <= 0) continue;
    acc += row.after;
    if (r < acc) return row;
  }
  return [...rows].reverse().find((x) => x.after > 0) ?? null;
}

// ---- Small id helper -------------------------------------------------------

/** A short id from a name ("Friendly tutor" gives "friendly-tutor-x7k2"). */
export function makeId(name: string, taken: string[]): string {
  const base = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 24) || "item";
  for (;;) {
    const id = `${base}-${Math.random().toString(36).slice(2, 6)}`;
    if (!taken.includes(id)) return id;
  }
}

/** "Qwen 3 14B (not downloaded, too big for this Mac)": one bracket for every note. */
export function optionLabel(m: Pick<ModelRow, "name" | "custom" | "installed" | "fit">): string {
  const notes = [m.custom ? "your model" : "", m.installed ? "" : "not downloaded", m.fit === "no_fit" ? "too big for this " + MACHINE : ""].filter(Boolean);
  return notes.length ? `${m.name} (${notes.join(", ")})` : m.name;
}
