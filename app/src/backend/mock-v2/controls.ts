// Version 2 mock: controls, knobs, what-if previews, change history.
// Owned by the Controls UI engineer. The brain mock adds and removes dials
// through addDial / removeDial.
//
// Everything lives in memory and in localStorage ("lah2-mock-controls"), so a
// reload keeps the demo state; ?mock-reset starts over. The plain-language
// wording, validation and undo come from ui/controls/model.ts, the same
// rules the Rust side follows.

import {
  ALL_PATH,
  KNOBS,
  clone,
  defaultControls,
  diffControls,
  exportable,
  getPath,
  parseControls,
  sectionOf,
  setPath,
  taskPhrase,
  validateControls,
  withSectionDefaults,
  type ChangeDraft,
} from "../../ui/controls/model";
import { MOCK_MODELS, classify, mockHardware, mockModel, teamPlan, type MockModel } from "../mock-data";
import type { Candidate, FitVerdict, HardwareSnapshot, Pick, Settings, TaskKind } from "../types";
import type { Change, Controls, ControlsSection, Dial, Factor, Knob, ScoreRow, UserRequestLite, WhatIf } from "../v2types";
import { PLAIN_ASSISTANT } from "../v2types";
import type { MockV2Context } from "./context";

const KEY = "lah2-mock-controls";
const GB = 1e9;
const MAX_CHANGES = 500;

let state: Controls | null = null;

function now(): string {
  return new Date().toISOString();
}

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

function namer() {
  return { model: (id: string) => mockModel(id)?.name ?? id };
}

/** First run of the demo: two assistants and two memory notes, logged as changes so they can be undone. */
function seeded(): Controls {
  const c = defaultControls();
  const day = 86_400_000;
  const t0 = Date.now() - 2 * day;
  const next = clone(c);
  next.assistants = [
    {
      id: "friendly-tutor",
      name: "Friendly tutor",
      icon: "cap",
      instructions:
        "You are a patient tutor. Explain ideas step by step in simple words, check that I understood with a short question at the end, and never make me feel silly for asking.",
      examples: [
        {
          user: "What is a variable?",
          assistant: "Think of a variable as a labeled box. You put a value in it, like 5, and later you can look in the box by its label. Want to try making one?",
        },
      ],
      format: "step_by_step",
      sampling: { temperature: 0.6, thinking: "auto" },
      dials: [],
      model: null,
      use_memory: true,
    },
    {
      id: "fact-checker",
      name: "Careful fact-checker",
      icon: "magnifier",
      instructions:
        "You check claims carefully. Separate what is well established from what is uncertain, say how sure you are, and point out when a question cannot be answered without a source.",
      examples: [],
      format: "bullets",
      sampling: { temperature: 0.2, thinking: "on" },
      dials: [],
      model: null,
      use_memory: false,
    },
  ];
  next.memory = [
    { id: "note-python", text: "I am learning Python and use a Mac.", enabled: true },
    { id: "note-metric", text: "I prefer metric units.", enabled: true },
  ];
  // One sample brain dial, so the demo shows strength sliders before the
  // person builds their own on the Brain dials screen.
  next.dials = [
    {
      id: "cheerful",
      name: "Cheerful",
      description: "More upbeat and warm. Negative strength: more gloomy.",
      positive: ["What a lovely morning, I can't wait to get started!", "That went really well, thank you so much!", "Good news: the garden is finally blooming."],
      negative: ["Another grey morning, nothing to look forward to.", "That went badly, as usual.", "Bad news: the garden died again."],
      model_id: "qwen3.5-9b",
      file: "dials/cheerful.gguf",
      layer_start: 10,
      layer_end: 22,
      recommended_strength: 0.8,
      created: new Date(t0 + 3 * 60_000).toISOString(),
    },
  ];
  const drafts = diffControls(c, next, KNOBS, namer());
  next.changes = drafts.map((d, i) => ({ ...d, id: i + 1, at: new Date(t0 + i * 60_000).toISOString(), undone: false }));
  return next;
}

function load(): Controls {
  if (state) return state;
  let reset = false;
  try {
    reset = new URLSearchParams(location.search).has("mock-reset");
    if (reset) localStorage.removeItem(KEY);
  } catch {
    // No storage: start fresh in memory.
  }
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) {
      const json = JSON.parse(raw) as Controls;
      const parsed = parseControls(json);
      if (parsed.ok) {
        parsed.controls.changes = Array.isArray(json.changes) ? json.changes : [];
        state = parsed.controls;
        return state;
      }
    }
  } catch {
    // Corrupt: fall through to the seed, like the Rust side moving it aside.
  }
  state = seeded();
  persist();
  return state;
}

function persist(): void {
  try {
    if (state) localStorage.setItem(KEY, JSON.stringify(state));
  } catch {
    // Storage unavailable: keep working in memory.
  }
}

function nextId(c: Controls): number {
  return c.changes.reduce((n, x) => Math.max(n, x.id), 0) + 1;
}

function log(c: Controls, drafts: ChangeDraft[]): Change[] {
  const at = now();
  let id = nextId(c);
  const made = drafts.map((d) => ({ ...d, id: id++, at, undone: false }));
  c.changes.push(...made);
  if (c.changes.length > MAX_CHANGES) c.changes.splice(0, c.changes.length - MAX_CHANGES);
  return made;
}

export async function getControls(_ctx: MockV2Context): Promise<Controls> {
  await sleep(60);
  return clone(load());
}

export async function saveControls(_ctx: MockV2Context, controls: Controls): Promise<Change[]> {
  await sleep(220);
  const cur = load();
  const problems = validateControls(controls);
  if (problems.length) throw new Error(`these settings cannot be used: ${problems.join("; ")}`);
  const next = clone(controls);
  next.changes = cur.changes;
  const made = log(next, diffControls(cur, next, KNOBS, namer()));
  state = next;
  persist();
  return clone(made);
}

export async function undoChange(_ctx: MockV2Context, changeId: number): Promise<Change> {
  await sleep(150);
  const cur = load();
  const ch = cur.changes.find((x) => x.id === changeId);
  if (!ch) throw new Error(`no change ${changeId}`);
  if (ch.undone) throw new Error("this change was already undone");
  const next = clone(cur);
  const current = getPath(next, ch.path);
  setPath(next, ch.path, ch.before);
  const problems = validateControls(next);
  if (problems.length) throw new Error(`undoing this would leave settings that cannot be used: ${problems.join("; ")}`);
  next.changes = cur.changes;
  ch.undone = true;
  const [made] = log(next, [{ what: `Undid: ${ch.what}`, path: ch.path, before: current, after: clone(ch.before) }]);
  state = next;
  persist();
  return clone(made!);
}

export async function resetControls(_ctx: MockV2Context, section: ControlsSection): Promise<Change[]> {
  await sleep(180);
  const cur = load();
  const next = withSectionDefaults(cur, section);
  next.changes = cur.changes;
  if (section === "all") {
    // One entry with one Undo, like the real backend (controls.rs reset_all).
    const before = getPath(cur, ALL_PATH);
    const after = getPath(next, ALL_PATH);
    const parts = ["priorities", "rules", "models", "generation", "tools", "team", "assistants", "memory", "dials", "default_assistant", "xray_words"] as const;
    const differ = parts.filter((p) => JSON.stringify(getPath(cur, p)) !== JSON.stringify(getPath(next, p))).length;
    const made = differ ? log(next, [{ what: `Reset everything to the defaults (${differ} part${differ === 1 ? "" : "s"})`, path: ALL_PATH, before, after }]) : [];
    state = next;
    persist();
    return clone(made);
  }
  const sections = [section];
  const drafts: ChangeDraft[] = [];
  for (const s of sections) {
    const before = getPath(cur, s);
    const after = getPath(next, s);
    if (JSON.stringify(before) === JSON.stringify(after)) continue;
    drafts.push({ what: `Reset ${sectionOf(s).label} to the defaults`, path: s, before, after });
    if (s === "assistants" && cur.default_assistant) drafts.push({ what: "Went back to the plain default assistant", path: "default_assistant", before: cur.default_assistant, after: null });
  }
  const made = log(next, drafts);
  state = next;
  persist();
  return clone(made);
}

export async function exportControlsFile(_ctx: MockV2Context): Promise<string | null> {
  const json = JSON.stringify(exportable(load()), null, 2);
  const name = `local-ai-harness-2-settings-${new Date().toISOString().slice(0, 10)}.json`;
  const url = URL.createObjectURL(new Blob([json], { type: "application/json" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
  return `~/Downloads/${name}`;
}

export async function importControlsFile(_ctx: MockV2Context): Promise<Controls | null> {
  const file = await new Promise<File | null>((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = ".json,application/json";
    input.addEventListener("change", () => resolve(input.files?.[0] ?? null));
    input.addEventListener("cancel", () => resolve(null));
    input.click();
  });
  if (!file) return null;
  if (file.size > 2 * 1024 * 1024) throw new Error("this file is larger than 2 MB, so it is not a settings file");
  let raw: unknown;
  try {
    raw = JSON.parse(await file.text());
  } catch {
    throw new Error(`${file.name} is not a settings file (it is not valid JSON)`);
  }
  const parsed = parseControls(raw);
  if (!parsed.ok) throw new Error(`these settings cannot be used: ${parsed.problems.join("; ")}`);
  return parsed.controls;
}

export async function listKnobs(_ctx: MockV2Context): Promise<Knob[]> {
  return clone(KNOBS);
}

// ---- What-if ----------------------------------------------------------------

interface Profile {
  chip: string;
  total: number;
  budget: number;
  bandwidth: number;
}

const PROFILES: Record<string, Profile> = {
  "mac-8gb": { chip: "Apple M2", total: 8, budget: 5.3, bandwidth: 100 },
  "mac-16gb": { chip: "Apple M1 Pro", total: 16, budget: 12.7, bandwidth: 200 },
  "mac-24gb": { chip: "Apple M4", total: 24, budget: 18, bandwidth: 120 },
  "mac-32gb": { chip: "Apple M2 Max", total: 32, budget: 24, bandwidth: 400 },
  "mac-48gb": { chip: "Apple M4 Pro", total: 48, budget: 36, bandwidth: 273 },
  "mac-64gb": { chip: "Apple M3 Max", total: 64, budget: 48, bandwidth: 400 },
  "mac-128gb": { chip: "Apple M4 Max", total: 128, budget: 96, bandwidth: 546 },
};

/** Writing speed on a 200 GB/s Mac for models the catalog marks as not fitting the dev Mac. */
const BASE_TPS: Record<string, number> = { "qwen3.6-27b": 7, "qwen3.6-35b-a3b": 38 };

export async function listProfiles(_ctx: MockV2Context): Promise<string[]> {
  return Object.keys(PROFILES);
}

function hardwareFor(profile: string | null): HardwareSnapshot {
  const hw = mockHardware();
  const p = profile ? PROFILES[profile] : undefined;
  if (!p) return hw;
  return {
    ...hw,
    chip: p.chip,
    total_memory_bytes: p.total * 2 ** 30,
    available_memory_bytes: p.total * 0.55 * GB,
    ai_budget_bytes: p.budget * GB,
    memory_bandwidth_gbps: p.bandwidth,
    gpus: [{ ...hw.gpus[0]!, name: p.chip, vram_bytes: p.budget * GB }],
    simulated: profile,
  };
}

function need(m: MockModel): number {
  return m.size_bytes + (m.mmproj?.bytes ?? 0) + 1.5 * GB;
}

function fitOn(m: MockModel, budget: number): FitVerdict {
  const n = need(m);
  if (n <= budget * 0.8) return "comfortable";
  if (n <= budget) return "tight";
  return "no_fit";
}

function tpsOn(m: MockModel, bandwidth: number): number {
  const base = m.tps ?? BASE_TPS[m.id] ?? 10;
  return Math.round(base * (bandwidth / 200) * 10) / 10;
}

function canDo(m: MockModel, t: TaskKind): boolean {
  if (m.roles.includes("router")) return false;
  if (t === "vision") return m.capabilities.includes("vision");
  return m.quality[t] > 0;
}

const r3 = (x: number) => Math.round(x * 1000) / 1000;

export async function whatIf(ctx: MockV2Context, request: UserRequestLite, controls: Controls, profile: string | null): Promise<WhatIf> {
  await sleep(70 + Math.random() * 60);
  const hw = hardwareFor(profile);
  const budget = hw.ai_budget_bytes;
  const installed = new Set(ctx.installed());
  const fileChars = request.attachments.reduce((n, a) => n + (a.text_chars ?? (a.kind === "image" ? 0 : a.bytes)), 0);
  const images = request.attachments.filter((a) => a.kind === "image").length;
  const settings: Settings = { agents_enabled: true, router: "off", workspace_roots: [], mcp_servers: [], show_reasoning: false };
  const cls = classify(request.text, fileChars, images, settings);
  cls.context_tokens_needed += request.history_tokens;
  const lower = request.text.toLowerCase();
  const rule = controls.rules.find((r) => r.enabled && r.when_contains.some((w) => w.trim() && lower.includes(w.trim().toLowerCase())));
  if (rule) {
    const word = rule.when_contains.find((w) => w.trim() && lower.includes(w.trim().toLowerCase()))!;
    cls.task = rule.treat_as;
    cls.confidence = 0.95;
    cls.signals = [`your rule: mentions "${word.trim()}"`, ...cls.signals];
    cls.splittable = rule.treat_as === "research" || rule.splittable;
    cls.needs_vision = rule.treat_as === "vision";
  }
  const task = cls.task;
  const pr = controls.priorities;
  const onBattery = hw.power === "battery" || hw.thermal === "serious" || hw.thermal === "critical";
  const batteryWeight = pr.battery * (onBattery ? 1 : 0.3);
  const notes: string[] = [];
  if (!onBattery && pr.battery > 0) notes.push("This Mac is plugged in and cool, so battery and heat count for less right now.");

  const rows: (ScoreRow & { cand: Candidate; m: MockModel })[] = [];
  for (const m of MOCK_MODELS.filter((x) => !x.roles.includes("router"))) {
    const fit = fitOn(m, budget);
    const tps = fit === "no_fit" ? null : tpsOn(m, hw.memory_bandwidth_gbps ?? 200);
    const quality = m.quality[task];
    const fitF = fit === "comfortable" ? 1 : fit === "tight" ? 0.82 : 0;
    const target = task === "chat" ? 25 : 15;
    const speedRatio = tps === null ? 0 : Math.min(1, tps / target);
    const speedTerm = 0.6 + 0.4 * speedRatio;
    const share = need(m) / budget;
    const headTerm = 0.5 + 0.5 * Math.max(0.02, 1 - share);
    const battTerm = Math.max(0.05, 1 - 0.5 * Math.min(1, share));
    const inst = installed.has(m.id) ? 1.03 : 1;
    let rejected: string | null = null;
    if (!canDo(m, task)) rejected = task === "vision" ? "cannot read images" : `not good at ${taskPhrase(task)}`;
    else if (fit === "no_fit") rejected = `needs about ${(need(m) / GB).toFixed(1)} GB, this Mac has ${(budget / GB).toFixed(1)} GB for AI`;
    else if (controls.models.blocked.includes(m.id)) rejected = "you blocked this model";
    const total = rejected
      ? 0
      : Math.pow(quality, pr.quality) * fitF * Math.pow(speedTerm, pr.speed * pr.speed) * Math.pow(headTerm, pr.headroom) * Math.pow(battTerm, batteryWeight) * inst;
    const factors: Factor[] = [
      { key: "quality", label: `Quality for ${taskPhrase(task)}`, value: r3(quality), weight: pr.quality, explain: "From public test results for this kind of message (0 to 1)." },
      { key: "fit", label: "Fits in memory", value: r3(fitF), weight: 1, explain: fit === "comfortable" ? "Fits comfortably." : fit === "tight" ? "Fits, but leaves little room for other apps." : "Does not fit." },
      { key: "speed", label: "Speed", value: r3(speedTerm), weight: pr.speed, explain: tps === null ? "Cannot run here." : `About ${Math.round(tps)} tokens a second on this Mac.` },
      { key: "headroom", label: "Room for other apps", value: r3(headTerm), weight: pr.headroom, explain: `Leaves about ${Math.max(0, (budget - need(m)) / GB).toFixed(1)} GB free for other apps.` },
      { key: "battery", label: "Battery and heat", value: r3(battTerm), weight: r3(batteryWeight), explain: "Smaller models use less power and heat." },
    ];
    const cand: Candidate = {
      model_id: m.id,
      quant: m.quant,
      fit,
      context_tokens: fit === "tight" ? 16_384 : 32_768,
      est_tokens_per_sec: tps,
      score: { quality, fit: fitF, speed: speedTerm, feedback: 1, installed: inst, conditions: 1, total: r3(total) },
    };
    if (rejected) cand.rejected = rejected;
    rows.push({ model_id: m.id, name: m.name, installed: installed.has(m.id), fit, factors, total: r3(total), chosen: false, rejected, tokens_per_sec: tps, cand, m });
  }
  rows.sort((a, b) => b.total - a.total);
  // Like the real picker: a downloaded model answers when one can; others only after a download.
  const best = rows.find((r) => !r.rejected) ?? null;
  let chosen = rows.find((r) => !r.rejected && r.installed) ?? best;
  const pinnedId = controls.models.pinned[task];
  const reasons: string[] = [];
  if (pinnedId) {
    const pinned = rows.find((r) => r.model_id === pinnedId);
    if (pinned && !pinned.rejected && (pinned.installed || !chosen?.installed)) {
      chosen = pinned;
      reasons.push(`You pinned this model for ${taskPhrase(task)}`);
    } else {
      const why = pinned?.rejected ?? (pinned ? "it is not downloaded yet" : "unknown model");
      notes.push(`You pinned ${mockModel(pinnedId)?.name ?? pinnedId} for ${taskPhrase(task)}, but it cannot be used here (${why}), so the app picked automatically.`);
    }
  }
  let pick: Pick | null = null;
  let team = null;
  if (chosen) {
    chosen.chosen = true;
    const m = chosen.m;
    if (!reasons.length) reasons.push(`Best score for ${taskPhrase(task)} with your priorities`);
    reasons.push(chosen.fit === "comfortable" ? `Fits comfortably: ${(m.size_bytes / GB).toFixed(1)} GB of the ${(budget / GB).toFixed(1)} GB for AI` : `Tight fit: ${(m.size_bytes / GB).toFixed(1)} GB of the ${(budget / GB).toFixed(1)} GB for AI`);
    if (chosen.tokens_per_sec) reasons.push(`About ${Math.round(chosen.tokens_per_sec)} tokens a second`);
    if (!chosen.installed) notes.push(`${m.name} is not downloaded yet; the app would offer to download it.`);
    pick = {
      model_id: m.id,
      quant: m.quant,
      context_tokens: chosen.cand.context_tokens,
      task,
      classification: cls,
      fit: chosen.fit,
      score: chosen.cand.score,
      est_tokens_per_sec: chosen.tokens_per_sec ?? null,
      with_mmproj: task === "vision" && m.mmproj !== undefined,
      thinking: controls.generation.thinking === "on" || (controls.generation.thinking === "auto" && task === "reasoning"),
      needs_download: !chosen.installed,
      reasons,
      alternatives: rows.filter((r) => r !== chosen).slice(0, 6).map((r) => r.cand),
    };
    if (cls.splittable) {
      if (controls.team.mode === "never") {
        team = { ...teamPlan({ ...cls, splittable: false }, settings, true, pick.context_tokens), reasons: ["You turned helper teams off, so one model answers alone"] };
      } else {
        team = teamPlan(cls, settings, false, pick.context_tokens);
        const cap = controls.team.max_helpers;
        const affordable = Math.max(1, Math.floor(budget / GB / 12));
        team.helpers_parallel = Math.min(affordable, cap ?? affordable);
        if (cap !== null && cap !== undefined) team.limited_by = `your limit of ${cap} helper${cap === 1 ? "" : "s"} at once`;
      }
    }
  } else {
    notes.push(`No model can do ${taskPhrase(task)} on this Mac with these settings.`);
  }
  const ifDownloaded = pick && best && best !== chosen && !best.installed ? { model_id: best.m.id, name: best.m.name, bytes: best.m.size_bytes } : null;
  const summary = pick
    ? `${sentenceStart(task)} would use ${mockModel(pick.model_id)!.name}${pick.needs_download ? " (not downloaded yet)" : ""}${team?.mode === "team" ? " with a team of helpers" : ""}.`
    : `${sentenceStart(task)} could not be answered on this Mac with these settings.`;
  return {
    classification: cls,
    scoreboard: { task, rows: rows.map(({ cand: _c, m: _m, ...r }) => r), notes },
    pick,
    team,
    summary,
    if_downloaded: ifDownloaded,
  };
}

function sentenceStart(t: TaskKind): string {
  switch (t) {
    case "chat":
      return "An everyday message";
    case "code":
      return "A coding question";
    case "vision":
      return "A message with images";
    case "long_document":
      return "A long document";
    case "reasoning":
      return "A question that needs careful reasoning";
    case "research":
      return "A research task";
  }
}

// ---- Dials (used by the brain mock) -------------------------------------

/** Names of the dials saved now (the brain mock skips a demo dial already there). */
export function dialNames(): string[] {
  return load().dials.map((d) => d.name);
}

/** Used by the brain mock after a dial is built. */
export function addDial(dial: Dial): void {
  const c = load();
  const next = clone(c);
  next.dials = [...next.dials.filter((d) => d.id !== dial.id), clone(dial)];
  next.changes = c.changes;
  log(next, diffControls(c, next, KNOBS, namer()));
  state = next;
  persist();
}

/** Used by the brain mock when a dial is deleted. */
export function removeDial(dialId: string): void {
  const c = load();
  if (!c.dials.some((d) => d.id === dialId)) return;
  const next = clone(c);
  next.dials = next.dials.filter((d) => d.id !== dialId);
  for (const a of next.assistants) a.dials = a.dials.filter((d) => d.dial_id !== dialId);
  next.changes = c.changes;
  log(next, diffControls(c, next, KNOBS, namer()));
  state = next;
  persist();
}

// ---- Assistant flavor for mock answers --------------------------------------

/**
 * Makes a canned mock answer look like it came from the chosen assistant
 * (null = the default assistant), so "Try it" and the chat chooser show a
 * visible difference in the browser demo. The real app sends the assistant's
 * instructions, examples and format to the model instead.
 */
export function styleAnswer(assistantId: string | null, text: string): string {
  const c = load();
  const id = assistantId ?? c.default_assistant;
  const a = id && id !== PLAIN_ASSISTANT ? c.assistants.find((x) => x.id === id) : undefined;
  if (!a) return text;
  let body = text;
  const paras = body.split(/\n{2,}/);
  if (a.format === "short") {
    // The first paragraph; when it only leads in ("...:"), the first two points after it.
    const first = paras[0] ?? body;
    body = first.trim().endsWith(":") && paras[1] ? `${first}\n\n${paras[1].split("\n").slice(0, 2).join("\n")}` : first;
  }
  else if (a.format === "bullets" && !/^\s*[-*] /m.test(body)) {
    const sentences = (paras[0] ?? body).split(/(?<=[.!?])\s+/).filter((s) => s.trim());
    body = sentences.map((s) => `- ${s.trim()}`).join("\n");
  } else if (a.format === "step_by_step" && !/^\s*\d+\. /m.test(body)) {
    if (/^\s*[-*] /m.test(body)) {
      // Turn the bullet list into numbered steps and keep the rest.
      let n = 0;
      body = body.replace(/^\s*[-*] /gm, () => `${++n}. `);
    } else {
      const sentences = (paras[0] ?? body).split(/(?<=[.!?])\s+/).filter((s) => s.trim());
      body = sentences.map((s, i) => `${i + 1}. ${s.trim()}`).join("\n");
    }
  }
  return flavor(a, body, paras);
}

/** Opening and closing lines that match the assistant's instructions. */
function flavor(a: { instructions: string; format: string }, text: string, paras: string[]): string {
  const ins = a.instructions.toLowerCase();
  let body = text;
  if (/tutor|teach|patient|explain/.test(ins)) body = `Great question! Let's go through it together.\n\n${body}\n\nDoes that make sense? Try putting it in your own words.`;
  else if (/creative|story|imaginative|playful/.test(ins)) body = `Here is a fresh way to look at it.\n\n${body}`;
  else if (/concise|brief|expert|short/.test(ins)) body = paras.length > 1 && a.format === "free" ? paras.slice(0, 2).join("\n\n") : body;
  if (/fact|check claims|how sure|uncertain|source/.test(ins)) body = `${body}\n\n**How sure I am:** fairly sure about the main points. Check numbers and dates against a source before relying on them.`;
  return body;
}

