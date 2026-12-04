// Fixtures and decision logic for the browser mock: a 16 GB M1 Pro, a small
// catalog with the plan's model ids, and a picker that explains itself like the
// real one does.

import type {
  Candidate,
  Capability,
  Classification,
  Decision,
  FitVerdict,
  HardwareSnapshot,
  License,
  ModelRow,
  Pick,
  Role,
  Settings,
  TaskKind,
  TeamPlan,
} from "./types";

const GB = 1e9;

/** The simulated machine (the dev Mac). */
export function mockHardware(): HardwareSnapshot {
  return {
    os: "macos",
    arch: "aarch64",
    chip: "Apple M1 Pro",
    cpu_cores: 10,
    perf_cores: 8,
    total_memory_bytes: 17_179_869_184,
    available_memory_bytes: 9_400_000_000,
    gpus: [{ name: "Apple M1 Pro", vendor: "apple", vram_bytes: 12_713_115_648, unified: true }],
    ai_budget_bytes: 12_713_115_648,
    memory_bandwidth_gbps: 200,
    free_disk_bytes: 214_000_000_000,
    power: "ac",
    battery_percent: 88,
    thermal: "nominal",
    simulated: null,
  };
}

/** A catalog entry with the extra facts the mock picker needs. */
export interface MockModel {
  id: string;
  name: string;
  vendor: string;
  params_b: number;
  size_bytes: number;
  quant: string;
  license: License;
  fit: FitVerdict;
  tps: number | null;
  capabilities: Capability[];
  roles: Role[];
  /** Task quality 0..1. */
  quality: Record<TaskKind, number>;
  /** Vision projector file, when the model can see. */
  mmproj?: { file: string; bytes: number };
  /** A model the person added (see mock-v2/models.ts). */
  custom?: boolean;
}

const APACHE: License = {
  id: "Apache-2.0",
  name: "Apache License 2.0",
  url: "https://www.apache.org/licenses/LICENSE-2.0",
  commercial_use: true,
};

const GEMMA: License = {
  id: "gemma",
  name: "Gemma Terms of Use",
  url: "https://ai.google.dev/gemma/terms",
  commercial_use: true,
  notes: "A prohibited use policy applies.",
};

const ARCH: License = {
  id: "katanemo-research",
  name: "Katanemo Research License",
  url: "https://huggingface.co/katanemo/Arch-Router-1.5B/blob/main/LICENSE",
  commercial_use: false,
  notes: "Commercial use needs a separate license from DigitalOcean.",
};

function q(chat: number, code: number, vision: number, long: number, reasoning: number, research: number): Record<TaskKind, number> {
  return { chat, code, vision, long_document: long, reasoning, research };
}

/** The mock catalog, best quality last within each family. */
export const MOCK_MODELS: MockModel[] = [
  {
    id: "gemma-4-e2b", name: "Gemma 4 E2B", vendor: "Google", params_b: 5.1, size_bytes: 3_110_000_000, quant: "Q4_K_M",
    license: GEMMA, fit: "comfortable", tps: 44, capabilities: ["chat", "vision", "multilingual"], roles: [],
    quality: q(0.58, 0.4, 0.66, 0.45, 0.42, 0.4), mmproj: { file: "mmproj-gemma-4-e2b-F16.gguf", bytes: 420_000_000 },
  },
  {
    id: "qwen3.5-2b", name: "Qwen 3.5 2B", vendor: "Qwen", params_b: 2, size_bytes: 1_280_835_840, quant: "Q4_K_M",
    license: APACHE, fit: "comfortable", tps: 50, capabilities: ["chat", "code", "tool_use", "multilingual"], roles: ["helper"],
    quality: q(0.52, 0.48, 0, 0.42, 0.44, 0.4),
  },
  {
    id: "qwen3.5-4b", name: "Qwen 3.5 4B", vendor: "Qwen", params_b: 4, size_bytes: 2_740_000_000, quant: "Q4_K_M",
    license: APACHE, fit: "comfortable", tps: 33, capabilities: ["chat", "code", "tool_use", "reasoning", "multilingual"], roles: ["helper"],
    quality: q(0.63, 0.6, 0, 0.55, 0.58, 0.55),
  },
  {
    id: "qwen3.5-9b", name: "Qwen 3.5 9B", vendor: "Qwen", params_b: 9, size_bytes: 5_680_000_000, quant: "Q4_K_M",
    license: APACHE, fit: "comfortable", tps: 21, capabilities: ["chat", "code", "tool_use", "reasoning", "long_context", "multilingual"], roles: ["lead"],
    quality: q(0.74, 0.72, 0, 0.7, 0.71, 0.7),
  },
  {
    id: "qwen3-14b", name: "Qwen 3 14B", vendor: "Qwen", params_b: 14.8, size_bytes: 9_000_000_000, quant: "Q4_K_M",
    license: APACHE, fit: "tight", tps: 13, capabilities: ["chat", "code", "tool_use", "reasoning"], roles: ["lead"],
    quality: q(0.76, 0.75, 0, 0.66, 0.77, 0.72),
  },
  {
    id: "qwen3.6-27b", name: "Qwen 3.6 27B", vendor: "Qwen", params_b: 27, size_bytes: 16_500_000_000, quant: "Q4_K_M",
    license: APACHE, fit: "no_fit", tps: null, capabilities: ["chat", "code", "tool_use", "reasoning", "long_context"], roles: ["lead"],
    quality: q(0.84, 0.86, 0, 0.82, 0.85, 0.83),
  },
  {
    id: "qwen3.6-35b-a3b", name: "Qwen 3.6 35B A3B", vendor: "Qwen", params_b: 35, size_bytes: 21_200_000_000, quant: "Q4_K_M",
    license: APACHE, fit: "no_fit", tps: null, capabilities: ["chat", "code", "tool_use", "reasoning", "long_context"], roles: ["lead"],
    quality: q(0.86, 0.82, 0, 0.84, 0.83, 0.85),
  },
  {
    id: "arch-router-1.5b", name: "Arch-Router 1.5B", vendor: "Katanemo", params_b: 1.5, size_bytes: 990_000_000, quant: "Q4_K_M",
    license: ARCH, fit: "comfortable", tps: 60, capabilities: ["chat"], roles: ["router"],
    quality: q(0, 0, 0, 0, 0, 0),
  },
];

/** The model first launch sets up on this machine. */
export const DEFAULT_MODEL_ID = "qwen3.5-9b";

/** Finds a catalog model by id. */
export function mockModel(id: string): MockModel | undefined {
  return MOCK_MODELS.find((m) => m.id === id);
}

/** Catalog rows for list_models; `measured` holds speed-test results by model id. */
export function modelRows(installed: Set<string>, measured: Record<string, number> = {}): ModelRow[] {
  return MOCK_MODELS.map((m) => ({
    id: m.id,
    name: m.name,
    vendor: m.vendor,
    params_b: m.params_b,
    size_bytes: m.size_bytes,
    license: m.license,
    installed: installed.has(m.id),
    installed_elsewhere: null,
    fit: m.fit,
    est_tokens_per_sec: measured[m.id] ?? m.tps,
    speed_measured: m.id in measured,
    curated: true,
    capabilities: m.capabilities,
    roles: m.roles,
    is_default: m.id === DEFAULT_MODEL_ID,
    custom: m.custom === true,
    can_download: m.custom !== true && !installed.has(m.id),
    unavailable_reason: null,
  }));
}

/** Rules-style classification of one message, with human-readable evidence. */
export function classify(text: string, fileChars: number, imageCount: number, settings: Settings): Classification {
  const t = text.toLowerCase();
  const signals: string[] = [];
  let task: TaskKind = "chat";
  let confidence = 0.7;
  const mentionsImage = /\b(image|photo|picture|screenshot)s?\b/.test(t);
  if (imageCount > 0) {
    task = "vision";
    confidence = 0.97;
    signals.push(`${imageCount} image${imageCount > 1 ? "s" : ""} attached`);
  } else if (mentionsImage) {
    task = "vision";
    confidence = 0.74;
    signals.push("mentions an image");
  } else if (/\b(research|compare|find out|survey|team)\b/.test(t)) {
    task = "research";
    confidence = 0.81;
    signals.push("asks to research or compare several things");
  } else if (fileChars > 20_000) {
    task = "long_document";
    confidence = 0.9;
    signals.push(`long attachment (${Math.round(fileChars / 1000)}k characters)`);
  } else if (/```|\b(code|function|bug|python|rust|typescript|javascript|regex|sql|compile)\b/.test(t)) {
    task = "code";
    confidence = 0.86;
    if (t.includes("```")) signals.push("code fence");
    signals.push("programming words");
  } else if (/\b(prove|why|math|plan|step by step|think|puzzle|calculate)\b/.test(t)) {
    task = "reasoning";
    confidence = 0.68;
    signals.push("asks for step by step reasoning");
  } else {
    signals.push(t.length < 80 ? "short message" : "general question");
  }
  if (fileChars > 0 && task !== "long_document") signals.push(`file attached (${Math.max(1, Math.round(fileChars / 1000))}k characters)`);
  const splittable = task === "research";
  if (settings.router !== "off" && confidence < 0.6) signals.push("router consulted");
  return {
    task,
    confidence,
    source: "rules",
    needs_vision: task === "vision",
    needs_tools: splittable,
    context_tokens_needed: 2048 + Math.round(fileChars / 3.5) + Math.round(text.length / 3.5),
    splittable,
    signals,
  };
}

function can(m: MockModel, task: TaskKind): boolean {
  if (m.roles.includes("router")) return false;
  if (task === "vision") return m.capabilities.includes("vision");
  return m.quality[task] > 0;
}

function fitFactor(fit: FitVerdict): number {
  return fit === "comfortable" ? 1 : fit === "tight" ? 0.82 : fit === "split" ? 0.6 : 0;
}

function contextFor(m: MockModel): number {
  return m.fit === "tight" ? 16_384 : 32_768;
}

function score(m: MockModel, task: TaskKind, installed: boolean) {
  const quality = m.quality[task];
  const fit = fitFactor(m.fit);
  const target = task === "chat" ? 25 : 15;
  const speed = m.tps === null ? 0 : Math.min(1, m.tps / target);
  const inst = installed ? 1.03 : 1;
  const total = quality * fit * (0.6 + 0.4 * speed) * inst;
  return { quality, fit, speed, feedback: 1, installed: inst, conditions: 1, total: Math.round(total * 1000) / 1000 };
}

function rejection(m: MockModel, task: TaskKind, installed: boolean, budget: number): string | undefined {
  if (!can(m, task)) return task === "vision" ? "cannot read images" : `not good at ${task.replace("_", " ")}`;
  if (m.fit === "no_fit") {
    return `needs about ${(m.size_bytes / GB + 1.5).toFixed(1)} GB, this Mac has ${(budget / GB).toFixed(1)} GB for AI`;
  }
  if (!installed) return "not installed";
  return undefined;
}

function candidate(m: MockModel, task: TaskKind, installed: Set<string>, budget: number): Candidate {
  const inst = installed.has(m.id);
  const c: Candidate = {
    model_id: m.id,
    quant: m.quant,
    fit: m.fit,
    context_tokens: contextFor(m),
    est_tokens_per_sec: m.tps,
    score: score(m, task, inst),
  };
  const r = rejection(m, task, inst, budget);
  if (r !== undefined) c.rejected = r;
  return c;
}

/** Picks the best model for `task`. `allowDownload` lets non-installed models win. */
export function pickFor(
  cls: Classification,
  installed: Set<string>,
  hw: HardwareSnapshot,
  loaded: string | null,
  allowDownload: boolean,
): Pick | null {
  const task = cls.task;
  const all = MOCK_MODELS.filter((m) => !m.roles.includes("router"))
    .map((m) => candidate(m, task, installed, hw.ai_budget_bytes))
    .sort((a, b) => b.score.total - a.score.total);
  const usable = all.filter((c) => {
    if (c.rejected === undefined) return true;
    return allowDownload && c.rejected === "not installed";
  });
  const best = usable[0];
  if (!best) return null;
  const m = mockModel(best.model_id)!;
  const budgetGb = hw.ai_budget_bytes / GB;
  const reasons: string[] = [];
  const taskWord = task === "long_document" ? "long documents" : task === "vision" ? "reading images" : task;
  reasons.push(`Best score for ${taskWord} among the models ${allowDownload ? "that fit this Mac" : "on this Mac"}`);
  reasons.push(
    m.fit === "comfortable"
      ? `Fits comfortably: ${(m.size_bytes / GB).toFixed(1)} GB of the ${budgetGb.toFixed(1)} GB available to AI`
      : `Tight fit: ${(m.size_bytes / GB).toFixed(1)} GB of the ${budgetGb.toFixed(1)} GB available to AI, other apps may slow down`,
  );
  if (m.tps !== null) reasons.push(`About ${m.tps} tokens per second on this Mac`);
  if (loaded === m.id) reasons.push("Already loaded, so the answer starts right away");
  if (task === "vision") reasons.push("Can see images through its vision add-on");
  const alternatives = all.filter((c) => c.model_id !== m.id).slice(0, 6);
  return {
    model_id: m.id,
    quant: m.quant,
    context_tokens: contextFor(m),
    task,
    classification: cls,
    fit: m.fit,
    score: best.score,
    est_tokens_per_sec: m.tps,
    with_mmproj: task === "vision" && m.mmproj !== undefined,
    thinking: task === "reasoning",
    needs_download: !installed.has(m.id),
    reasons,
    alternatives,
  };
}

/** Solo or team, the way the real agent manager explains it on a 16 GB Mac. */
export function teamPlan(cls: Classification, settings: Settings, forceSolo: boolean, ctx: number): TeamPlan {
  if (!cls.splittable || !settings.agents_enabled || forceSolo) {
    const why = !cls.splittable
      ? "One model answers directly: the task does not split into independent parts"
      : !settings.agents_enabled
        ? "Agent teams are turned off in Settings"
        : "Team turned off for this message";
    return {
      mode: "solo", helpers_parallel: 0, max_subtasks: 0, ctx_per_helper: 0, lead_ctx: ctx,
      engine_slots: 1, helper_model_id: null, limited_by: null, reasons: [why],
    };
  }
  return {
    mode: "team",
    helpers_parallel: 1,
    max_subtasks: 4,
    ctx_per_helper: 16_384,
    lead_ctx: 32_768,
    engine_slots: 1,
    helper_model_id: null,
    limited_by: null,
    reasons: [
      "The task splits into independent parts, so a lead plans and helpers work on the parts",
      "Helpers share the lead model and take turns: two copies of their memory would not fit in 12.7 GB",
    ],
  };
}

/** Builds the full decision for one message. */
export function decide(
  cls: Classification,
  pick: Pick,
  hw: HardwareSnapshot,
  settings: Settings,
  forceSolo: boolean,
  loaded: string | null,
): Decision {
  return {
    hardware: hw,
    classification: cls,
    pick,
    team: teamPlan(cls, settings, forceSolo, pick.context_tokens),
    kept_loaded: loaded === pick.model_id && pick.alternatives.some((a) => !a.rejected && a.score.total > pick.score.total),
  };
}

/** Canned answers per task, written in Markdown to exercise the renderer. */
export function answerText(task: TaskKind, text: string, fileNames: string[], imageNames: string[]): string {
  const topic = text.trim().replace(/\s+/g, " ").slice(0, 60);
  switch (task) {
    case "code":
      return [
        "Here is a short version that keeps the first time each item appears:",
        "",
        "```python",
        "def dedupe(items):",
        "    seen = set()",
        "    out = []",
        "    for item in items:",
        "        if item not in seen:",
        "            seen.add(item)",
        "            out.append(item)",
        "    return out",
        "```",
        "",
        "How it works:",
        "",
        "1. `seen` remembers what was already added, so each check is **fast**.",
        "2. Items go into `out` in their original order.",
        "3. Items must be hashable; for lists of lists, convert them with `tuple(x)` first.",
        "",
        "| Input | Output |",
        "| --- | --- |",
        "| `[3, 1, 3, 2, 1]` | `[3, 1, 2]` |",
        "| `[\"a\", \"a\"]` | `[\"a\"]` |",
        "",
        "For hashable items, `list(dict.fromkeys(items))` does the same in one line. See the [Python docs on dict](https://docs.python.org/3/library/stdtypes.html#dict.fromkeys).",
      ].join("\n");
    case "reasoning":
      return [
        "### Answer",
        "",
        "Yes. Step by step:",
        "",
        "1. Two trains leave 300 km apart and close the gap at 60 + 90 = **150 km/h**.",
        "2. They meet after 300 / 150 = **2 hours**.",
        "3. The fly flies the whole time at 100 km/h, so it covers *200 km*.",
        "",
        "> The trick is to ignore the zig-zag and look only at the time.",
      ].join("\n");
    case "research":
      return [
        "## Summary",
        "",
        "The three options differ mostly in **cost** and **how much memory they need**:",
        "",
        "- **Option A** is the cheapest and runs on 8 GB Macs, but it is slower on long inputs.",
        "- **Option B** is the best all-rounder for 16 GB machines.",
        "- **Option C** gives the best quality, but needs 32 GB or more.",
        "",
        "### Recommendation",
        "",
        "Start with *Option B*. Move to C only when the answers are not good enough.",
        "",
        "Sources the helpers read: `notes/a.md`, `notes/b.md` and https://example.com/benchmarks.",
      ].join("\n");
    case "long_document":
      return [
        `## Summary of ${fileNames.join(", ") || "the document"}`,
        "",
        "- The document has three parts: the goal, the plan and the open questions.",
        "- The plan is split into **four phases**, each with a clear test.",
        "- Two questions are still open: the release date and who owns support.",
      ].join("\n");
    case "vision":
      if (imageNames.length === 0) {
        return "I can work with images now. Attach one with the paperclip button, or drop it on this window, and ask your question again.";
      }
      return [
        `I looked at **${imageNames.join(", ")}**.`,
        "",
        "- It shows a window with a sidebar on the left and a list of messages.",
        "- The text is sharp and readable; the colors are light gray and blue.",
        "",
        "Ask me about any part of it.",
      ].join("\n");
    default:
      if (/^(hi|hello|hey)\b/i.test(text.trim())) {
        return "Hello! Everything here runs on this Mac, nothing leaves it. Ask me anything, attach a file, or paste some code.";
      }
      return [
        `Here is a short answer about *${topic}*:`,
        "",
        "- It runs **locally**, so it works offline and your text stays private.",
        "- The app picks the model for each message from your Mac's memory, power and heat.",
        "- Use `Shift` + `Return` for a new line in the box below.",
        "",
        "Learn more at https://example.com/local-ai.",
      ].join("\n");
  }
}

/** Thinking text streamed before a reasoning answer. */
export const REASONING_TEXT =
  "The question is about relative speed. Closing speed is the sum of both speeds. Time to meet is distance over closing speed. " +
  "The fly's path does not matter, only the time it flies.";
