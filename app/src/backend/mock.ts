// A realistic simulation of the Tauri backend for working on the UI in a plain
// browser: first-run download, streamed answers with decisions, a team run with
// one permission request, NeedsDownload for image requests, models and settings.
//
// URL switches: ?mock-reset clears saved mock state, ?mock-fail=disk|network makes
// the setup download fail, ?autosend=<text>&exit=1 drives the E2E flow,
// ?drive=1 runs the click-through check (app/src/ui/e2e-drive.ts).

import * as mockBrain from "./mock-v2/brain";
import type { MockV2Context } from "./mock-v2/context";
import * as mockControls from "./mock-v2/controls";
import * as mockModels from "./mock-v2/models";
import * as mockXray from "./mock-v2/xray";
import type { BranchRequest } from "./index";
import type {
  BrainScan,
  BrainTarget,
  Change,
  Controls,
  ControlsSection,
  CustomModel,
  CustomPreview,
  Dial,
  DialDraft,
  Knob,
  Quality,
  TestResult,
  TokenAlt,
  TokenInfo,
  TokenPiece,
  TraceStep,
  UserRequestLite,
  WhatIf,
} from "./v2types";
import type { Backend, FileDropHandler } from "./index";
import type {
  AppEvent,
  AttachmentData,
  ConversationSummary,
  DownloadProgress,
  E2eConfig,
  EventEnvelope,
  ModelRow,
  PermissionDecision,
  Reply,
  RespondRequest,
  RouterStatus,
  Settings,
  Signal,
  SpeedSample,
  Status,
  SubTask,
  TaskKind,
} from "./types";
import {
  DEFAULT_MODEL_ID,
  REASONING_TEXT,
  answerText,
  classify,
  decide,
  mockHardware,
  mockModel,
  modelRows,
  pickFor,
} from "./mock-data";

const STATE_KEY = "lah-mock-state";
const CONV_KEY = "lah-mock-conversations";
const TEXT_LIMIT = 2 * 1024 * 1024;
const IMAGE_LIMIT = 20 * 1024 * 1024;
const IMAGE_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"];

interface MockState {
  installed: string[];
  projectors: string[];
  settings: Settings;
  /** Bytes already downloaded per model, so a paused download resumes. */
  partial: Record<string, number>;
  /** Speed-test results (tokens/second) per model id. */
  speeds: Record<string, number>;
}

class Cancelled extends Error {
  constructor() {
    super("cancelled");
  }
}

function defaultSettings(): Settings {
  return { agents_enabled: true, router: "off", workspace_roots: [], mcp_servers: [], show_reasoning: false };
}

function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

function writeJson(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Storage can be unavailable (private mode); the mock keeps working in memory.
  }
}

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

/** One running stream: cancellation plus pending permission answers. */
class MockStream {
  cancelled = false;
  waiters: (() => void)[] = [];

  readonly id: string;

  constructor(id: string) {
    this.id = id;
  }

  check(): void {
    if (this.cancelled) throw new Cancelled();
  }

  async wait(ms: number): Promise<void> {
    await sleep(ms);
    this.check();
  }

  cancel(): void {
    this.cancelled = true;
    for (const w of this.waiters) w();
    this.waiters = [];
  }
}

/** The browser simulation of every backend command. */
export class MockBackend implements Backend {
  readonly kind = "mock" as const;

  private state: MockState;
  private loaded: string | null = null;
  private handlers = new Set<(e: EventEnvelope) => void>();
  private streams = new Map<string, MockStream>();
  private permissions = new Map<number, { stream: MockStream; resolve: (d: PermissionDecision) => void }>();
  private nextRequestId = 1;
  private files = new Map<string, File>();
  private nextFile = 1;
  private folderCount = 0;
  private params = new URLSearchParams(location.search);

  constructor() {
    if (this.params.has("mock-reset")) {
      try {
        localStorage.removeItem(STATE_KEY);
        localStorage.removeItem(CONV_KEY);
      } catch {
        // Nothing saved.
      }
    }
    mockModels.loadCustom(this.params.has("mock-reset"));
    const saved = readJson<Partial<MockState>>(STATE_KEY, {});
    this.state = {
      installed: saved.installed ?? [],
      projectors: saved.projectors ?? [],
      settings: { ...defaultSettings(), ...(saved.settings ?? {}) },
      partial: saved.partial ?? {},
      speeds: saved.speeds ?? {},
    };
  }

  private persist(): void {
    writeJson(STATE_KEY, this.state);
  }

  private emit(streamId: string, event: AppEvent): void {
    const env: EventEnvelope = { stream_id: streamId, event };
    // Deliver asynchronously, like IPC.
    setTimeout(() => {
      for (const h of this.handlers) h(env);
    }, 0);
  }

  private installedSet(): Set<string> {
    return new Set(this.state.installed);
  }

  private setupNeeded(): boolean {
    return !this.state.installed.some((id) => {
      const m = mockModel(id);
      return m !== undefined && m.capabilities.includes("chat") && !m.roles.includes("router");
    });
  }

  // ---- Version 2 (delegates to mock-v2/*) ---------------------------------

  private v2(): MockV2Context {
    return {
      emit: (streamId, event) => this.emit(streamId, event),
      installed: () => [...this.state.installed],
      setInstalled: (id, on) => {
        this.state.installed = this.state.installed.filter((x) => x !== id);
        if (on) this.state.installed.push(id);
        if (!on && this.loaded === id) this.loaded = null;
        this.persist();
      },
      setSpeed: (id, tps) => {
        this.state.speeds[id] = tps;
        this.persist();
      },
      wait: async (streamId, ms) => {
        const s = streamId ? this.streams.get(streamId) : undefined;
        if (s) await s.wait(ms);
        else await sleep(ms);
      },
    };
  }

  listCustomModels(): Promise<CustomModel[]> {
    return mockModels.listCustomModels(this.v2());
  }
  pickModelFile(): Promise<CustomPreview | null> {
    return mockModels.pickModelFile(this.v2());
  }
  addModelFile(path: string, name: string | null): Promise<CustomModel> {
    return mockModels.addModelFile(this.v2(), path, name);
  }
  previewModelLink(link: string): Promise<CustomPreview> {
    return mockModels.previewModelLink(this.v2(), link);
  }
  async addModelLink(streamId: string, link: string, name: string | null): Promise<void> {
    this.open(streamId);
    void mockModels.addModelLink(this.v2(), streamId, link, name).finally(() => this.streams.delete(streamId));
  }
  updateCustomModel(id: string, name: string | null, quality: Quality | null): Promise<CustomModel> {
    return mockModels.updateCustomModel(this.v2(), id, name, quality);
  }
  removeCustomModel(id: string, deleteDownload: boolean): Promise<void> {
    return mockModels.removeCustomModel(this.v2(), id, deleteDownload);
  }
  async testModel(streamId: string, modelId: string): Promise<TestResult> {
    this.open(streamId);
    try {
      return await mockModels.testModel(this.v2(), streamId, modelId);
    } finally {
      this.streams.delete(streamId);
    }
  }

  getControls(): Promise<Controls> {
    return mockControls.getControls(this.v2());
  }
  saveControls(controls: Controls): Promise<Change[]> {
    return mockControls.saveControls(this.v2(), controls);
  }
  undoChange(changeId: number): Promise<Change> {
    return mockControls.undoChange(this.v2(), changeId);
  }
  resetControls(section: ControlsSection): Promise<Change[]> {
    return mockControls.resetControls(this.v2(), section);
  }
  exportControlsFile(): Promise<string | null> {
    return mockControls.exportControlsFile(this.v2());
  }
  importControlsFile(): Promise<Controls | null> {
    return mockControls.importControlsFile(this.v2());
  }
  listKnobs(): Promise<Knob[]> {
    return mockControls.listKnobs(this.v2());
  }
  whatIf(request: UserRequestLite, controls: Controls, profile: string | null): Promise<WhatIf> {
    return mockControls.whatIf(this.v2(), request, controls, profile);
  }
  listProfiles(): Promise<string[]> {
    return mockControls.listProfiles(this.v2());
  }
  tokenize(modelId: string | null, text: string): Promise<TokenPiece[]> {
    return mockXray.tokenize(this.v2(), modelId, text);
  }
  nextWords(modelId: string | null, text: string, topN: number): Promise<TokenAlt[]> {
    return mockXray.nextWords(this.v2(), modelId, text, topN);
  }
  async branchMessage(streamId: string, request: BranchRequest): Promise<void> {
    this.open(streamId);
    void mockXray
      .runBranch(this.v2(), streamId, request)
      .then((reply) => this.emit(streamId, { type: "done", reply }))
      .catch((e: unknown) => this.emit(streamId, { type: "error", message: errorText(e) }))
      .finally(() => this.streams.delete(streamId));
  }
  brainScan(streamId: string, target: BrainTarget): Promise<BrainScan> {
    return mockBrain.brainScan(this.v2(), streamId, target);
  }
  buildDial(streamId: string, draft: DialDraft): Promise<Dial> {
    return mockBrain.buildDial(this.v2(), streamId, draft);
  }
  deleteDial(dialId: string): Promise<void> {
    return mockBrain.deleteDial(this.v2(), dialId);
  }

  async getStatus(): Promise<Status> {
    await sleep(120);
    const hw = mockHardware();
    const cls = classify("hello", 0, 0, this.state.settings);
    const pick = pickFor(cls, this.installedSet(), hw, this.loaded, true);
    if (pick) {
      pick.reasons = [
        "The best everyday model that fits this Mac comfortably",
        `Leaves about ${((hw.total_memory_bytes - (mockModel(pick.model_id)?.size_bytes ?? 0)) / 1e9 - 2).toFixed(0)} GB for your other apps`,
        "Good at chat, code and long documents, and can lead a team of helpers",
      ];
    }
    return {
      hardware: hw,
      installed: [...this.state.installed],
      default_model: pick,
      setup_needed: this.setupNeeded(),
      loaded_model: this.loaded,
      llama_server: "/opt/homebrew/bin/llama-server",
      catalog_updated: "2026-09-30",
    };
  }

  async getSettings(): Promise<Settings> {
    return structuredClone(this.state.settings);
  }

  async saveSettings(settings: Settings): Promise<void> {
    await sleep(400);
    this.state.settings = structuredClone(settings);
    this.persist();
  }

  async startSetup(streamId: string): Promise<void> {
    const s = this.open(streamId);
    void this.runDownload(s, DEFAULT_MODEL_ID, false)
      .then((installed) => this.emit(streamId, { type: "setup_done", installed }))
      .catch((e: unknown) => this.emit(streamId, { type: "error", message: errorText(e) }))
      .finally(() => this.streams.delete(streamId));
  }

  async downloadModel(streamId: string, modelId: string): Promise<void> {
    if (!mockModel(modelId)) throw new Error(`unknown model ${modelId}`);
    const s = this.open(streamId);
    void this.runDownload(s, modelId, false)
      .then((installed) => this.emit(streamId, { type: "download_done", installed }))
      .catch((e: unknown) => this.emit(streamId, { type: "error", message: errorText(e) }))
      .finally(() => this.streams.delete(streamId));
  }

  private open(streamId: string): MockStream {
    const s = new MockStream(streamId);
    this.streams.set(streamId, s);
    return s;
  }

  /** Simulated resumable download. Real time is compressed; reported speeds are realistic. */
  private async runDownload(s: MockStream, modelId: string, projectorOnly: boolean) {
    const m = mockModel(modelId)!;
    const fail = this.params.get("mock-fail");
    const file = projectorOnly && m.mmproj ? m.mmproj.file : `${m.name.replace(/\s+/g, "-")}-${m.quant}.gguf`;
    const total = projectorOnly && m.mmproj ? m.mmproj.bytes : m.size_bytes;
    if (fail === "disk") {
      await s.wait(500);
      throw new Error(`not enough disk space: need ${total + 2e9} bytes, ${1.4e9} free (keeping ${2e9} spare)`);
    }
    const key = projectorOnly ? `${modelId}:mmproj` : modelId;
    let done = this.state.partial[key] ?? 0;
    const ticks = projectorOnly ? 18 : 60;
    const step = total / ticks;
    while (done < total) {
      try {
        await s.wait(100);
      } catch (e) {
        this.state.partial[key] = done;
        this.persist();
        throw e;
      }
      done = Math.min(total, done + step);
      if (fail === "network" && done > total * 0.4) {
        this.state.partial[key] = done;
        this.persist();
        throw new Error("download failed: connection reset by peer (network unreachable)");
      }
      const progress: DownloadProgress = {
        model_id: modelId,
        file,
        downloaded_bytes: Math.round(done),
        total_bytes: total,
        bytes_per_sec: 38e6 + Math.random() * 14e6,
      };
      this.emit(s.id, { type: "download", progress });
    }
    delete this.state.partial[key];
    if (projectorOnly) {
      if (!this.state.projectors.includes(modelId)) this.state.projectors.push(modelId);
    } else if (!this.state.installed.includes(modelId)) {
      this.state.installed.push(modelId);
    }
    this.persist();
    return {
      model_id: modelId,
      quant: m.quant,
      path: `/Users/you/Library/Application Support/com.localaiharness.app/models/${modelId}/${file}`,
      mmproj_path: this.state.projectors.includes(modelId) && m.mmproj ? `/Users/you/Library/Application Support/com.localaiharness.app/models/${modelId}/${m.mmproj.file}` : null,
      source: "harness" as const,
    };
  }

  async sendMessage(streamId: string, request: RespondRequest): Promise<void> {
    const s = this.open(streamId);
    void this.respond(s, request)
      .then((reply) => this.emit(streamId, { type: "done", reply }))
      .catch((e: unknown) => this.emit(streamId, { type: "error", message: errorText(e) }))
      .finally(() => this.streams.delete(streamId));
  }

  private async respond(s: MockStream, req: RespondRequest): Promise<Reply> {
    const started = performance.now();
    const steps: TraceStep[] = [];
    const step = (st: TraceStep) => {
      steps.push(st);
      this.emit(s.id, { type: "step", step: st });
    };
    const hw = mockHardware();
    const controls = await mockXray.readControls(this.v2());
    step(mockXray.machineStep(hw));
    const fileChars = req.files.reduce((n, f) => n + f.text.length, 0);
    const cls = classify(req.text, fileChars, req.images.length, this.state.settings);
    await s.wait(250);
    step(mockXray.taskStep(cls, null));
    const installed = this.installedSet();
    const firstPick = pickFor(cls, installed, hw, this.loaded, req.allow_download);
    if (!firstPick) {
      const wanted = pickFor(cls, installed, hw, this.loaded, true);
      const m = wanted ? mockModel(wanted.model_id) : undefined;
      if (!m) throw new Error(`no model can do ${cls.task} on this machine`);
      this.emit(s.id, {
        type: "needs_download",
        model_id: m.id,
        name: m.name,
        bytes: m.size_bytes + (m.mmproj?.bytes ?? 0),
        license: m.license,
        reason:
          cls.task === "vision"
            ? `Working with images needs a model that can see. None of the installed models can; ${m.name} is the best one that fits this Mac.`
            : `None of the installed models can do ${cls.task}. ${m.name} is the best one that fits this Mac.`,
      });
      throw new Error(`needs download: ${m.id}`);
    }
    const { pick, notes } = mockXray.applyControls(firstPick, hw, controls, req);
    const decision = decide(cls, pick, hw, this.state.settings, req.force_solo, this.loaded);
    this.emit(s.id, { type: "decided", decision });
    const m = mockModel(pick.model_id)!;
    const scoreboard = mockXray.buildScoreboard(pick, hw, controls, notes);
    step(mockXray.chooseStep(pick, scoreboard, (id) => mockModel(id)?.name ?? id));
    const slots = decision.team.mode === "team" ? decision.team.engine_slots : 1;
    const memory = mockXray.memoryXray(m.id, pick.context_tokens, slots, hw);
    step(mockXray.memoryStep(memory));
    step(mockXray.teamStep(decision.team));
    const { sampling, thinking } = mockXray.resolveSampling(controls, req, pick.thinking);
    const prompt = mockXray.buildPrompt(req, controls, pick.context_tokens, thinking);
    await s.wait(40);
    step(mockXray.promptStep(prompt));

    if (pick.with_mmproj && !this.state.projectors.includes(m.id)) {
      await this.runDownload(s, m.id, true);
    }
    let loadSecs: number | null = null;
    if (this.loaded !== m.id) {
      this.emit(s.id, { type: "engine_loading", model_id: m.id, context: pick.context_tokens, slots });
      await s.wait(1400);
      this.loaded = m.id;
      loadSecs = 1.4;
      this.emit(s.id, { type: "engine_ready", model_id: m.id, secs: loadSecs });
    }
    const engine = mockXray.engineXray(m, pick.context_tokens, slots, sampling, thinking, loadSecs !== null, loadSecs, controls, req);
    step(mockXray.engineStep(engine));

    const imageNames = req.images.map((i) => i.name);
    const fileNames = req.files.map((f) => f.name);
    let text = mockXray.demoAnswer(req.text) ?? answerText(cls.task, req.text, fileNames, imageNames);
    text = mockControls.styleAnswer(req.assistant_id ?? null, text);
    // Brain dials (this message's, else the assistant's), only those built for
    // the answering model, like the real dial plan.
    const known = controls?.dials ?? [];
    const dialSet = (req.overrides?.dials ?? mockXray.assistantFor(controls, req)?.dials ?? []).filter((d) => {
      const dial = known.find((x) => x.id === d.dial_id) ?? mockBrain.localDials().find((x) => x.id === d.dial_id);
      return !dial || dial.model_id === m.id;
    });
    text = mockBrain.dialTone(dialSet, req.text, text, known) ?? text;
    const team = decision.team.mode === "team";
    const record: TokenInfo[] | null = controls?.xray_words === false ? null : [];
    let thought: string | null = null;
    const genStart = performance.now();
    if (team) {
      text = await this.runTeam(s, text, record, req.text);
    } else {
      if (thinking) {
        thought = mockXray.thinkingText(cls.task, REASONING_TEXT, req.text);
        for (const t of mockXray.splitTokens(thought)) {
          await s.wait(18);
          this.emit(s.id, { type: "reasoning", text: t });
        }
      }
      await this.stream(s, text, m.tps ?? 20, record, req.text);
    }
    const genSecs = (performance.now() - genStart) / 1000;
    const completion = mockXray.splitTokens(text).length;
    const decodeTps = (m.tps ?? 20) * (0.92 + Math.random() * 0.12);
    const promptTps = 280 + Math.random() * 80;
    step(mockXray.generateStep(completion, mockXray.wordCount(text), genSecs, decodeTps, record ? mockXray.shareSure(record) : null, team));
    step(mockXray.learnStep(m.name, decodeTps, cls.task, !team && completion >= 16));
    engine.prompt_tokens = prompt.used_tokens;
    engine.completion_tokens = completion;
    engine.prompt_tps = promptTps;
    engine.decode_tps = decodeTps;
    const secs = (performance.now() - started) / 1000;
    const trace = mockXray.makeTrace({ req, controls, steps, scoreboard, memory, prompt, tokens: record, thinking: thought, engine, totalSecs: secs });
    this.emit(s.id, { type: "trace", trace });
    return {
      text,
      model_id: m.id,
      model_name: m.name,
      task: cls.task,
      team,
      prompt_tps: promptTps,
      decode_tps: decodeTps,
      completion_tokens: completion,
      secs,
      trace,
    };
  }

  /** Streams `text` as word pieces: a delta per piece, plus its confidence when `record` collects them. */
  private async stream(s: MockStream, text: string, tps: number, record: TokenInfo[] | null, salt: string): Promise<void> {
    const delay = Math.max(8, Math.min(40, 1000 / (tps * 1.6)));
    const pieces = mockXray.splitTokens(text);
    const infos = record ? mockXray.tokenInfos(pieces, salt) : [];
    for (let i = 0; i < pieces.length; i++) {
      await s.wait(delay);
      this.emit(s.id, { type: "delta", text: pieces[i]! });
      if (record) {
        record.push(infos[i]!);
        this.emit(s.id, { type: "token", token: infos[i]! });
      }
    }
  }

  /** Lead plans three subtasks, helpers take turns, one asks to write a file. */
  private async runTeam(s: MockStream, answer: string, record: TokenInfo[] | null, salt: string): Promise<string> {
    const agent = (event: Extract<AppEvent, { type: "agent" }>["event"]) => this.emit(s.id, { type: "agent", event });
    agent({ type: "planning" });
    await s.wait(900);
    const subtasks: SubTask[] = [
      { id: 1, title: "Read the notes on option A", instructions: "Summarize notes/a.md: cost, memory, speed." },
      { id: 2, title: "Read the notes on option B", instructions: "Summarize notes/b.md: cost, memory, speed." },
      { id: 3, title: "Check public benchmarks", instructions: "Fetch the benchmark page and list the numbers for A, B and C." },
    ];
    agent({ type: "planned", subtasks, parallel: 1 });
    await s.wait(300);
    let denied = false;
    for (const st of subtasks) {
      agent({ type: "helper_started", id: st.id, title: st.title });
      const who = `helper-${st.id}`;
      await s.wait(500);
      if (st.id === 3) {
        agent({ type: "tool_call", agent: who, tool: "web_fetch", summary: "GET https://example.com/benchmarks" });
        await s.wait(700);
        agent({ type: "tool_result", agent: who, tool: "web_fetch", ok: true, chars: 18_204 });
      } else {
        const file = st.id === 1 ? "notes/a.md" : "notes/b.md";
        agent({ type: "tool_call", agent: who, tool: "read_file", summary: `read ${file}` });
        await s.wait(450);
        agent({ type: "tool_result", agent: who, tool: "read_file", ok: true, chars: 4_120 + st.id * 731 });
      }
      if (st.id === 2) {
        const summary = "write 2 KB to notes/summary.md";
        agent({ type: "tool_call", agent: who, tool: "write_file", summary });
        const decision = await this.askPermission(s, {
          agent: who,
          tool: "write_file",
          summary,
          args: { path: "notes/summary.md", content: "# Option B\n\n- Cost: low\n- Memory: 6 GB\n- Speed: 21 tok/s\n" },
          risk: "risky",
        });
        denied = decision === "deny";
        agent({ type: "tool_result", agent: who, tool: "write_file", ok: !denied, chars: denied ? 0 : 2_048 });
      }
      await s.wait(600);
      agent({ type: "helper_finished", id: st.id, chars: 900 + st.id * 120, secs: 2.1 + st.id * 0.4 });
    }
    agent({ type: "merging" });
    await s.wait(700);
    const full = denied ? `${answer}\n\nI did not save notes/summary.md because you said no.` : `${answer}\n\nI saved the notes to \`notes/summary.md\`.`;
    await this.stream(s, full, 21, record, salt);
    agent({ type: "done", answer: full });
    return full;
  }

  private askPermission(s: MockStream, request: Extract<AppEvent, { type: "permission" }>["request"]): Promise<PermissionDecision> {
    const id = this.nextRequestId++;
    return new Promise<PermissionDecision>((resolve, reject) => {
      this.permissions.set(id, { stream: s, resolve });
      s.waiters.push(() => {
        this.permissions.delete(id);
        reject(new Cancelled());
      });
      this.emit(s.id, { type: "permission", request_id: id, request });
    });
  }

  async cancelStream(streamId: string): Promise<void> {
    this.streams.get(streamId)?.cancel();
  }

  async answerPermission(requestId: number, decision: PermissionDecision): Promise<void> {
    const p = this.permissions.get(requestId);
    if (!p) throw new Error(`no pending permission request ${requestId}`);
    this.permissions.delete(requestId);
    p.resolve(decision);
  }

  async recordFeedback(modelId: string, task: TaskKind, signal: Signal): Promise<void> {
    console.info(`[mock] feedback ${signal} for ${modelId} on ${task}`);
  }

  async listModels(): Promise<ModelRow[]> {
    await sleep(150);
    return modelRows(this.installedSet(), this.state.speeds);
  }

  async removeModel(modelId: string): Promise<void> {
    await sleep(200);
    this.state.installed = this.state.installed.filter((id) => id !== modelId);
    this.state.projectors = this.state.projectors.filter((id) => id !== modelId);
    if (this.loaded === modelId) this.loaded = null;
    this.persist();
  }

  async runSpeedTest(): Promise<SpeedSample> {
    await sleep(1800);
    const id = this.loaded ?? DEFAULT_MODEL_ID;
    const base = mockModel(id)?.tps ?? 21;
    const sample = { prompt_tps: 300 + Math.random() * 60, decode_tps: base * (0.95 + Math.random() * 0.1), samples: 1 };
    this.state.speeds[id] = sample.decode_tps;
    this.persist();
    return sample;
  }

  async getRouterStatus(): Promise<RouterStatus> {
    await sleep(120);
    const arch = mockModel("arch-router-1.5b");
    return {
      apple: { available: false, reason: "helper not built" },
      arch_router: { installed: this.installedSet().has("arch-router-1.5b"), license: arch?.license ?? null },
    };
  }

  async listConversations(): Promise<ConversationSummary[]> {
    const all = readJson<Record<string, { title?: string; updated?: number }>>(CONV_KEY, {});
    return Object.entries(all)
      .map(([id, c]) => ({ id, title: c.title ?? "Untitled", updated: c.updated ?? 0 }))
      .sort((a, b) => Number(b.updated) - Number(a.updated));
  }

  async loadConversation(id: string): Promise<unknown | null> {
    const all = readJson<Record<string, unknown>>(CONV_KEY, {});
    return all[id] ?? null;
  }

  async saveConversation(id: string, data: object): Promise<void> {
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(id)) throw new Error("invalid conversation id");
    const all = readJson<Record<string, unknown>>(CONV_KEY, {});
    all[id] = data;
    writeJson(CONV_KEY, all);
  }

  async deleteConversation(id: string): Promise<void> {
    const all = readJson<Record<string, unknown>>(CONV_KEY, {});
    delete all[id];
    writeJson(CONV_KEY, all);
  }

  async readAttachment(path: string): Promise<AttachmentData> {
    const file = this.files.get(path);
    if (!file) throw new Error(`file not found: ${path}`);
    if (IMAGE_TYPES.includes(file.type)) {
      if (file.size > IMAGE_LIMIT) throw new Error(`${file.name} is larger than 20 MB`);
      const url = await readAs(file, "url");
      return { name: file.name, kind: "image", mime: file.type, base64: url.slice(url.indexOf(",") + 1), bytes: file.size };
    }
    if (file.size > TEXT_LIMIT) throw new Error(`${file.name} is larger than 2 MB`);
    const text = await readAs(file, "text");
    if (text.slice(0, 8192).includes("\u0000")) throw new Error(`${file.name} is not a text file or a supported image`);
    return { name: file.name, kind: "text", text, bytes: file.size };
  }

  async getE2eConfig(): Promise<E2eConfig> {
    return { autosend: this.params.get("autosend"), exit_after: this.params.get("exit") === "1", drive: this.params.get("drive") === "1" };
  }

  async writeE2eResult(result: object): Promise<void> {
    console.info("[mock] e2e result", result);
    (window as unknown as { __lahE2eResult?: object }).__lahE2eResult = result;
  }

  async e2eSnapshot(name: string): Promise<void> {
    console.info("[mock] e2e snapshot", name);
  }

  async quitApp(): Promise<void> {
    console.info("[mock] quit_app");
    document.title = "Local AI Harness (quit)";
  }

  async onEvent(handler: (envelope: EventEnvelope) => void): Promise<() => void> {
    this.handlers.add(handler);
    return () => this.handlers.delete(handler);
  }

  private register(file: File): string {
    const path = `mock://${this.nextFile++}/${file.name}`;
    this.files.set(path, file);
    return path;
  }

  pickFiles(): Promise<string[]> {
    return new Promise((resolve) => {
      const input = document.createElement("input");
      input.type = "file";
      input.multiple = true;
      input.addEventListener("change", () => resolve([...(input.files ?? [])].map((f) => this.register(f))));
      input.addEventListener("cancel", () => resolve([]));
      input.click();
    });
  }

  async pickFolder(): Promise<string | null> {
    const names = ["Documents/notes", "Projects/website", "Desktop/research"];
    return `/Users/you/${names[this.folderCount++ % names.length]}`;
  }

  async onFileDrop(handler: FileDropHandler): Promise<() => void> {
    let depth = 0;
    const hasFiles = (e: DragEvent) => e.dataTransfer?.types.includes("Files") ?? false;
    const enter = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      depth++;
      handler.hover(true);
    };
    const over = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
    };
    const leave = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      depth = Math.max(0, depth - 1);
      if (depth === 0) handler.hover(false);
    };
    const drop = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      depth = 0;
      handler.hover(false);
      const paths = [...(e.dataTransfer?.files ?? [])].map((f) => this.register(f));
      if (paths.length > 0) handler.drop(paths);
    };
    window.addEventListener("dragenter", enter);
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragenter", enter);
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  }

  async openExternal(url: string): Promise<void> {
    window.open(url, "_blank", "noopener,noreferrer");
  }
}

function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function readAs(file: File, as: "text" | "url"): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result));
    r.onerror = () => reject(new Error(`could not read ${file.name}`));
    if (as === "text") r.readAsText(file);
    else r.readAsDataURL(file);
  });
}
