// The browser simulation of "bring your own model": picking a file, pasting a
// Hugging Face link, adding, testing, renaming and removing. Custom models are
// put into the mock catalog (MOCK_MODELS) so the picker, the pins and the
// X-ray treat them like any other model.

import type { FitVerdict, License, TaskKind } from "../types";
import { MOCK_MODELS, mockHardware, mockModel, type MockModel } from "../mock-data";
import type { MockV2Context } from "./context";
import type { CustomModel, CustomPreview, CustomSource, GgufInfo, Quality, TestResult } from "../v2types";

const KEY = "lah-mock-custom-models";
const GB = 1e9;

interface Saved {
  models: CustomModel[];
}

let models: CustomModel[] = [];
/** Paths the file dialog returned: only these can be added. */
const granted = new Set<string>();
let pickCount = 0;

function save(): void {
  try {
    localStorage.setItem(KEY, JSON.stringify({ models } satisfies Saved));
  } catch {
    // Storage can be unavailable; the mock keeps working in memory.
  }
}

/** Loads the saved custom models into the mock catalog. Call once when the mock starts. */
export function loadCustom(reset: boolean): void {
  if (reset) {
    try {
      localStorage.removeItem(KEY);
    } catch {
      // Nothing saved.
    }
  }
  let saved: Saved = { models: [] };
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) saved = JSON.parse(raw) as Saved;
  } catch {
    // Start empty.
  }
  models = Array.isArray(saved.models) ? saved.models : [];
  for (const m of models) putInCatalog(m);
}

// ---- estimates -------------------------------------------------------------------

/** Quality scores for a model size: interpolated over the built-in models by log(size), like the real app. */
export function estimateQuality(paramsB: number): Quality {
  const pts = [
    { p: 2, general: 52, coding: 48, tool_use: 45, reasoning: 44, long_context: 42 },
    { p: 4, general: 63, coding: 60, tool_use: 58, reasoning: 58, long_context: 55 },
    { p: 9, general: 74, coding: 72, tool_use: 70, reasoning: 71, long_context: 70 },
    { p: 27, general: 84, coding: 86, tool_use: 80, reasoning: 85, long_context: 82 },
  ];
  const x = Math.log(Math.min(Math.max(paramsB, 2), 27));
  let i = 0;
  while (i < pts.length - 2 && x > Math.log(pts[i + 1].p)) i++;
  const a = pts[i];
  const b = pts[i + 1];
  const t = (x - Math.log(a.p)) / (Math.log(b.p) - Math.log(a.p));
  const mix = (k: "general" | "coding" | "tool_use" | "reasoning" | "long_context") => Math.round(a[k] + (b[k] - a[k]) * t);
  return { general: mix("general"), coding: mix("coding"), tool_use: mix("tool_use"), reasoning: mix("reasoning"), vision: 0, long_context: mix("long_context") };
}

function fitFor(bytes: number): FitVerdict {
  const budget = mockHardware().ai_budget_bytes;
  if (bytes > budget * 0.95) return "no_fit";
  if (bytes > budget * 0.6) return "tight";
  return "comfortable";
}

function fitWords(fit: FitVerdict, bytes: number): string {
  const size = (bytes / GB).toFixed(1);
  const budget = (mockHardware().ai_budget_bytes / GB).toFixed(1);
  switch (fit) {
    case "comfortable":
      return `Takes about ${size} GB of the ${budget} GB this Mac lets AI use, with plenty left over.`;
    case "tight":
      return `Takes about ${size} GB of the ${budget} GB this Mac lets AI use. It fits, but other apps may slow down while it runs.`;
    case "split":
      return `Only partly fits in the fast memory, so part of it would run on the slower processor.`;
    case "no_fit":
      return `Needs about ${size} GB but this Mac only lets AI use ${budget} GB, so it cannot run here.`;
  }
}

function tpsFor(bytes: number, fit: FitVerdict): number | null {
  if (fit === "no_fit") return null;
  // About 200 GB/s of memory bandwidth, divided by the bytes read for each word piece, with real-world loss.
  return Math.round(((200 * GB) / bytes) * 0.55 * 10) / 10;
}

function licenseOf(text: string | null): License {
  if (!text) {
    return {
      id: "unknown",
      name: "Unknown license",
      url: "",
      commercial_use: true,
      notes: "The file does not say which license applies. Check where it came from before using it for work.",
    };
  }
  const restricted = /non-?commercial|research/i.test(text);
  return {
    id: text,
    name: text,
    url: "",
    commercial_use: !restricted,
    ...(restricted ? { notes: "This license limits commercial use." } : {}),
  };
}

function putInCatalog(c: CustomModel): void {
  const i = MOCK_MODELS.findIndex((m) => m.id === c.id);
  if (i >= 0) MOCK_MODELS.splice(i, 1);
  const fit = fitFor(c.info.size_bytes);
  const q = c.quality;
  const quality: Record<TaskKind, number> = {
    chat: q.general / 100,
    code: q.coding / 100,
    vision: 0,
    long_document: q.long_context / 100,
    reasoning: q.reasoning / 100,
    research: ((q.general + q.reasoning) / 2) / 100,
  };
  const m: MockModel = {
    id: c.id,
    name: c.name,
    vendor: "Added by you",
    params_b: c.info.params ? c.info.params / 1e9 : 0,
    size_bytes: c.info.size_bytes,
    quant: c.info.quant_label,
    license: licenseOf(c.info.license),
    fit,
    tps: c.tested?.ok && c.tested.decode_tps ? c.tested.decode_tps : tpsFor(c.info.size_bytes, fit),
    capabilities: ["chat", "code"],
    roles: [],
    quality,
    custom: true,
  };
  MOCK_MODELS.push(m);
}

// ---- sample files and links ------------------------------------------------------

function infoFor(file: string, bytes: number, over: Partial<GgufInfo> = {}): GgufInfo {
  const pm = /(\d+(?:\.\d+)?)\s*b/i.exec(file);
  const params = pm ? Math.round(parseFloat(pm[1]) * 1e9) : null;
  const quant = /(Q\d_K_[SML]|Q\d_K|Q\d_\d|Q\d|F16|BF16|IQ\d_[A-Z]+)/i.exec(file)?.[1]?.toUpperCase() ?? "Q4_K_M";
  return {
    architecture: "llama",
    name: file.replace(/\.gguf$/i, "").replace(/[-_.]?(Q\d\S*|F16|BF16)$/i, ""),
    params,
    context_length: 32768,
    block_count: 32,
    embedding_length: 4096,
    head_count: 32,
    head_count_kv: 8,
    quant_label: quant,
    has_chat_template: true,
    license: "apache-2.0",
    size_bytes: bytes,
    ...over,
  };
}

function previewOf(source: CustomSource, info: GgufInfo, licenseOverride?: string | null): CustomPreview {
  const fit = fitFor(info.size_bytes);
  const paramsB = info.params ? info.params / 1e9 : Math.max(1, info.size_bytes / 0.6 / 1e9);
  const warnings: string[] = [];
  const license = licenseOverride === undefined ? info.license : licenseOverride;
  if (!license) warnings.push("The file does not name a license, so you cannot tell if you may use it for work.");
  else if (/non-?commercial|research/i.test(license)) warnings.push("This license limits commercial use. Read it before using the model for work.");
  if (!info.has_chat_template) warnings.push("This file has no chat format built in, so answers may look odd or run on. It may be a base model rather than a chat model.");
  if (fit === "tight") warnings.push("It will fit, but it uses most of the memory this Mac gives to AI.");
  if (fit === "no_fit") warnings.push("This model is too big for this Mac. You can add it, but it will not run here.");
  if (info.context_length && info.context_length < 4096) warnings.push("It can only read a short conversation at once.");
  warnings.push("Only add model files from sources you trust. A model file is not a program, but you should still know who made it.");
  const file = source.type === "file" ? source.path.split("/").pop()! : source.file;
  const suggested = (info.name ?? file.replace(/\.gguf$/i, "")).replace(/[-_]+/g, " ").trim().slice(0, 80);
  const id = idFor(source);
  return {
    source,
    info,
    suggested_name: suggested || "My model",
    fit,
    fit_explain: fitWords(fit, info.size_bytes),
    est_tokens_per_sec: tpsFor(info.size_bytes, fit),
    quality: estimateQuality(paramsB),
    warnings,
    license: license ?? null,
    size_bytes: info.size_bytes,
    already_added: models.some((m) => m.id === id),
  };
}

function srcKey(s: CustomSource): string {
  return s.type === "file" ? s.path : `${s.repo}/${s.file}`;
}

function idFor(s: CustomSource): string {
  let h = 5381;
  for (const ch of srcKey(s)) h = ((h << 5) + h + ch.codePointAt(0)!) >>> 0;
  return `my-${h.toString(16).padStart(8, "0")}`;
}

const SAMPLE_FILES: { file: string; gb: number; over?: Partial<GgufInfo> }[] = [
  { file: "Mistral-7B-Instruct-v0.3.Q4_K_M.gguf", gb: 4.37, over: { license: "apache-2.0" } },
  { file: "tinyllama-1.1b-base.Q8_0.gguf", gb: 1.17, over: { has_chat_template: false, license: null, architecture: "llama", block_count: 22, embedding_length: 2048, head_count: 32, head_count_kv: 4, context_length: 2048 } },
  { file: "Llama-3.3-70B-Instruct-Q4_K_M.gguf", gb: 42.5, over: { license: "llama3.3", block_count: 80, embedding_length: 8192, head_count: 64 } },
  { file: "Phi-3.5-mini-instruct-Q4_K_M.gguf", gb: 2.39, over: { license: "mit", block_count: 32, embedding_length: 3072 } },
];

/** Plain error for the "choose a file" flow. */
export function badFileError(): Error {
  return new Error("This is not a GGUF model file. Model files for this app end in .gguf.");
}

export async function listCustomModels(ctx: MockV2Context): Promise<CustomModel[]> {
  await ctx.wait(null, 80);
  return structuredClone(models);
}

export async function pickModelFile(ctx: MockV2Context): Promise<CustomPreview | null> {
  await ctx.wait(null, 400);
  if (new URLSearchParams(location.search).get("mock-pick") === "cancel") return null;
  const s = SAMPLE_FILES[pickCount++ % SAMPLE_FILES.length];
  const path = `/Users/you/Models/${s.file}`;
  granted.add(path);
  return previewOf({ type: "file", path }, infoFor(s.file, Math.round(s.gb * GB), s.over));
}

function newModel(source: CustomSource, info: GgufInfo, name: string): CustomModel {
  const paramsB = info.params ? info.params / 1e9 : Math.max(1, info.size_bytes / 0.6 / 1e9);
  return {
    id: idFor(source),
    name: name.trim().slice(0, 80),
    source,
    info,
    quality: estimateQuality(paramsB),
    quality_estimated: true,
    added: new Date().toISOString(),
    tested: null,
  };
}

function checkName(name: string | null, fallback: string): string {
  const n = (name ?? "").trim() || fallback;
  if (n.length < 1 || n.length > 80) throw new Error("The name must be 1 to 80 characters.");
  return n;
}

export async function addModelFile(ctx: MockV2Context, path: string, name: string | null): Promise<CustomModel> {
  await ctx.wait(null, 300);
  if (!granted.has(path)) throw new Error("That file was not chosen with the file picker, so it cannot be added.");
  if (models.length >= 50) throw new Error("You can add up to 50 models. Remove one first.");
  const source: CustomSource = { type: "file", path };
  if (models.some((m) => m.id === idFor(source))) throw new Error("You already added this file.");
  const file = path.split("/").pop()!;
  const s = SAMPLE_FILES.find((x) => x.file === file);
  const info = infoFor(file, Math.round((s?.gb ?? 4) * GB), s?.over);
  const m = newModel(source, info, checkName(name, previewOf(source, info).suggested_name));
  models.push(m);
  putInCatalog(m);
  ctx.setInstalled(m.id, true);
  save();
  return structuredClone(m);
}

/** Understands the link forms the real app accepts. */
export function parseLink(text: string): { repo: string; file: string } {
  const t = text.trim();
  const bad = new Error("That does not look like a Hugging Face link. Paste a link such as https://huggingface.co/org/repo/resolve/main/model.gguf");
  let rest: string;
  if (/^https?:\/\//i.test(t)) {
    let u: URL;
    try {
      u = new URL(t);
    } catch {
      throw bad;
    }
    if (u.protocol !== "https:" || u.hostname !== "huggingface.co") throw new Error("Only links from huggingface.co are accepted.");
    const parts = u.pathname.split("/").filter(Boolean).map(decodeURIComponent);
    if (parts.length < 5 || (parts[2] !== "resolve" && parts[2] !== "blob")) throw bad;
    rest = [parts[0], parts[1], ...parts.slice(4)].join("/");
  } else {
    rest = t;
  }
  const parts = rest.split("/").filter(Boolean);
  if (parts.length < 3) throw bad;
  const file = parts.slice(2).join("/");
  if (parts.some((p) => p === ".." || p === ".")) throw bad;
  if (!/\.gguf$/i.test(file)) throw new Error("That link does not point to a .gguf model file.");
  return { repo: `${parts[0]}/${parts[1]}`, file };
}

function linkInfo(ref: { repo: string; file: string }): { info: GgufInfo; license: string | null } {
  const file = ref.file.split("/").pop()!;
  const pm = /(\d+(?:\.\d+)?)\s*b/i.exec(file) ?? /(\d+(?:\.\d+)?)\s*b/i.exec(ref.repo);
  const gb = pm ? parseFloat(pm[1]) * 0.6 : 2.5;
  const license = /research|nc\b/i.test(ref.repo) ? "cc-by-nc-4.0" : /unlicensed/i.test(ref.repo) ? null : "apache-2.0";
  return { info: infoFor(file, Math.round(gb * GB), { license }), license };
}

export async function previewModelLink(ctx: MockV2Context, link: string): Promise<CustomPreview> {
  const ref = parseLink(link);
  await ctx.wait(null, 700);
  if (/gated|meta-llama/i.test(ref.repo)) {
    throw new Error("This model is gated: Hugging Face asks you to sign in and accept the maker's terms first, which this app cannot do. Download the file in your browser, then choose it with \"Choose a file on this Mac\".");
  }
  if (/missing|notfound/i.test(ref.repo) || /missing/i.test(ref.file)) {
    throw new Error("Hugging Face has no file at that link. Check the spelling, or that the file was not renamed.");
  }
  const { info, license } = linkInfo(ref);
  return previewOf({ type: "hugging_face", repo: ref.repo, file: ref.file }, info, license);
}

/** Starts the download and returns the promise of the whole run (the caller does not wait for it). Bad links reject at once. */
export function addModelLink(ctx: MockV2Context, streamId: string, link: string, name: string | null): Promise<void> {
  const ref = parseLink(link);
  const source: CustomSource = { type: "hugging_face", repo: ref.repo, file: ref.file };
  const { info } = linkInfo(ref);
  const id = idFor(source);
  const run = async () => {
    if (models.some((m) => m.id === id)) throw new Error("You already added this model.");
    if (models.length >= 50) throw new Error("You can add up to 50 models. Remove one first.");
    const fail = new URLSearchParams(location.search).get("mock-fail");
    const total = info.size_bytes;
    if (fail === "disk") {
      await ctx.wait(streamId, 400);
      throw new Error(`Not enough disk space: this needs ${(total / GB + 2).toFixed(1)} GB and only 1.4 GB is free (the app keeps 2 GB spare).`);
    }
    const file = ref.file.split("/").pop()!;
    let done = 0;
    const step = total / 50;
    while (done < total) {
      await ctx.wait(streamId, 100);
      done = Math.min(total, done + step);
      if (fail === "network" && done > total * 0.4) throw new Error("The download stopped: the connection was lost. Try again and it will carry on where it left off.");
      ctx.emit(streamId, {
        type: "download",
        progress: { model_id: id, file, downloaded_bytes: Math.round(done), total_bytes: total, bytes_per_sec: 38e6 + Math.random() * 14e6 },
      });
    }
    const m = newModel(source, info, checkName(name, previewOf(source, info).suggested_name));
    models.push(m);
    putInCatalog(m);
    ctx.setInstalled(m.id, true);
    save();
    ctx.emit(streamId, { type: "model_added", model: structuredClone(m) });
  };
  return run().catch((e: unknown) => ctx.emit(streamId, { type: "error", message: e instanceof Error ? e.message : String(e) }));
}

export async function updateCustomModel(ctx: MockV2Context, id: string, name: string | null, quality: Quality | null): Promise<CustomModel> {
  await ctx.wait(null, 120);
  const m = models.find((x) => x.id === id);
  if (!m) throw new Error("That model is not in your list any more.");
  if (name !== null) m.name = checkName(name, m.name);
  if (quality) {
    m.quality = { ...quality, vision: 0 };
    m.quality_estimated = false;
  }
  putInCatalog(m);
  save();
  return structuredClone(m);
}

export async function removeCustomModel(ctx: MockV2Context, id: string, _deleteDownload: boolean): Promise<void> {
  await ctx.wait(null, 200);
  const i = models.findIndex((x) => x.id === id);
  if (i < 0) throw new Error("That model is not in your list any more.");
  models.splice(i, 1);
  const j = MOCK_MODELS.findIndex((m) => m.id === id);
  if (j >= 0) MOCK_MODELS.splice(j, 1);
  ctx.setInstalled(id, false);
  save();
}

export async function testModel(ctx: MockV2Context, streamId: string, modelId: string): Promise<TestResult> {
  const m = mockModel(modelId);
  const at = new Date().toISOString();
  const record = (r: TestResult): TestResult => {
    const c = models.find((x) => x.id === modelId);
    if (c) {
      c.tested = r;
      putInCatalog(c);
      save();
    }
    return r;
  };
  if (!m) throw new Error("That model is not in the list.");
  if (!ctx.installed().includes(modelId)) return { ok: false, decode_tps: null, error: "This model is not on this Mac yet. Download it first.", at };
  if (m.fit === "no_fit") return record({ ok: false, decode_tps: null, error: "This model is too big for this Mac, so it could not be loaded.", at });
  ctx.emit(streamId, { type: "engine_loading", model_id: modelId, context: 4096, slots: 1 });
  await ctx.wait(streamId, 1400);
  ctx.emit(streamId, { type: "engine_ready", model_id: modelId, secs: 1.4 });
  await ctx.wait(streamId, 900);
  if (/broken/i.test(m.name)) return record({ ok: false, decode_tps: null, error: "The model loaded but gave no answer. The file may be damaged or not a chat model.", at });
  const tps = Math.round((tpsFor(m.size_bytes, m.fit) ?? 10) * (0.9 + Math.random() * 0.2) * 10) / 10;
  ctx.setSpeed(modelId, tps);
  return record({ ok: true, decode_tps: tps, error: null, at });
}
