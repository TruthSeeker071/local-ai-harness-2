// The one interface the UI talks to. `createBackend` returns the Tauri
// implementation inside the app and a realistic simulation in a plain browser.

import type {
  AttachmentData,
  ConversationSummary,
  E2eConfig,
  EventEnvelope,
  ModelRow,
  PermissionDecision,
  RespondRequest,
  RouterStatus,
  Settings,
  Signal,
  SpeedSample,
  Status,
  TaskKind,
} from "./types";
import type {
  BrainScan,
  BrainTarget,
  Change,
  Controls,
  CustomModel,
  CustomPreview,
  Quality,
  TestResult,
  ControlsSection,
  Dial,
  DialDraft,
  Knob,
  SamplingParams,
  TokenAlt,
  TokenPiece,
  UserRequestLite,
  WhatIf,
} from "./v2types";

export type * from "./types";

/** Callbacks for files dragged onto the window. */
export interface FileDropHandler {
  /** Files are over the window (true) or left it (false). */
  hover(active: boolean): void;
  /** Files were dropped; paths are passed to `readAttachment`. */
  drop(paths: string[]): void;
}


/** Version 2 calls: X-ray, controls, brain. Mirrors the version 2 Tauri commands one to one. */
export interface BackendV2 {
  /** All controls (with the change log). */
  getControls(): Promise<Controls>;
  /** Validates, applies and saves; returns the plain-language changes it logged. Rejects with the problems when invalid. */
  saveControls(controls: Controls): Promise<Change[]>;
  undoChange(changeId: number): Promise<Change>;
  resetControls(section: ControlsSection): Promise<Change[]>;
  /** Opens a native save dialog and writes the exported controls; returns the path or null when cancelled. */
  exportControlsFile(): Promise<string | null>;
  /** Opens a native open dialog and returns the validated controls to preview (not applied), or null when cancelled. */
  importControlsFile(): Promise<Controls | null>;
  /** Every knob with its label, explanation, range and default. */
  listKnobs(): Promise<Knob[]>;
  /** What the harness would do for a message under these controls (and optionally a simulated machine). */
  whatIf(request: UserRequestLite, controls: Controls, profile: string | null): Promise<WhatIf>;
  /** Simulated machine profiles for what-if ("mac-8gb", "mac-64gb", ...). */
  listProfiles(): Promise<string[]>;
  /** How the model's tokenizer splits text. */
  tokenize(modelId: string | null, text: string): Promise<TokenPiece[]>;
  /** The model's most likely next words after `text`, for the choice wheel. */
  nextWords(modelId: string | null, text: string, topN: number): Promise<TokenAlt[]>;
  /** Rewrites an answer from a chosen word; events (delta, token, step, trace, done) arrive on `streamId`. */
  branchMessage(streamId: string, request: BranchRequest): Promise<void>;
  /** Scans the model's layers; brain_progress events arrive on `streamId`. */
  brainScan(streamId: string, target: BrainTarget): Promise<BrainScan>;
  /** Builds a brain dial from examples (takes about a minute); brain_progress events arrive on `streamId`. */
  buildDial(streamId: string, draft: DialDraft): Promise<Dial>;
  deleteDial(dialId: string): Promise<void>;

  // ---- Bring your own model ----
  /** The models the person added, newest last. */
  listCustomModels(): Promise<CustomModel[]>;
  /** Opens the native file dialog (only .gguf files) and returns a preview of the chosen file, or null when cancelled. The picked path counts as granted. */
  pickModelFile(): Promise<CustomPreview | null>;
  /** Adds a picked model file in place (no copy). Only a path that pickModelFile returned is accepted. */
  addModelFile(path: string, name: string | null): Promise<CustomModel>;
  /** Looks up a Hugging Face link (size, license, whether it is gated). Rejects with a plain message when it cannot be used. */
  previewModelLink(link: string): Promise<CustomPreview>;
  /** Downloads a model from a Hugging Face link and adds it; download events arrive on `streamId`, then {"type":"model_added"} or an error. */
  addModelLink(streamId: string, link: string, name: string | null): Promise<void>;
  /** Renames a model and/or replaces its quality estimate. */
  updateCustomModel(id: string, name: string | null, quality: Quality | null): Promise<CustomModel>;
  /** Removes a model from the list; the downloaded file goes too only when `deleteDownload` is true and the app downloaded it. */
  removeCustomModel(id: string, deleteDownload: boolean): Promise<void>;
  /** Loads the model and asks for one short sentence; returns the measured speed or a plain error. */
  testModel(streamId: string, modelId: string): Promise<TestResult>;
}

/** Version 2 BranchRequest (harness/v2_controls.rs). */
export interface BranchRequest {
  request: RespondRequest;
  answer_prefix: string;
  model_id: string;
  sampling?: SamplingParams | null;
}

/** Everything the UI needs from the backend. Mirrors the Tauri commands one to one. */
export interface Backend extends BackendV2 {
  /** "tauri" inside the app, "mock" in a plain browser. */
  readonly kind: "tauri" | "mock";

  getStatus(): Promise<Status>;
  getSettings(): Promise<Settings>;
  /** Saves and re-opens the harness with the new config. */
  saveSettings(settings: Settings): Promise<void>;

  /** Downloads the default model; progress and the terminal event arrive on `streamId`. */
  startSetup(streamId: string): Promise<void>;
  /** Answers one message in the background; events arrive on `streamId`. */
  sendMessage(streamId: string, request: RespondRequest): Promise<void>;
  /** Stops a running stream; it ends with {"type":"error","message":"cancelled"}. */
  cancelStream(streamId: string): Promise<void>;
  answerPermission(requestId: number, decision: PermissionDecision): Promise<void>;
  recordFeedback(modelId: string, task: TaskKind, signal: Signal): Promise<void>;
  /** Downloads one catalog model; ends with download_done or error on `streamId`. */
  downloadModel(streamId: string, modelId: string): Promise<void>;

  listModels(): Promise<ModelRow[]>;
  removeModel(modelId: string): Promise<void>;
  runSpeedTest(): Promise<SpeedSample>;
  /** Whether Apple's on-device model and the Arch-Router model can be used. */
  getRouterStatus(): Promise<RouterStatus>;

  listConversations(): Promise<ConversationSummary[]>;
  loadConversation(id: string): Promise<unknown | null>;
  saveConversation(id: string, data: object): Promise<void>;
  deleteConversation(id: string): Promise<void>;

  readAttachment(path: string): Promise<AttachmentData>;

  getE2eConfig(): Promise<E2eConfig>;
  writeE2eResult(result: object): Promise<void>;
  /** Click-through check: saves a picture of the window as <name>.png (does nothing unless the check asked for pictures). */
  e2eSnapshot(name: string): Promise<void>;
  quitApp(): Promise<void>;

  /** Subscribes to every stream's events. Returns an unsubscribe function. */
  onEvent(handler: (envelope: EventEnvelope) => void): Promise<() => void>;
  /** Native file picker; returns file paths (empty when cancelled). */
  pickFiles(): Promise<string[]>;
  /** Native folder picker; returns the folder path or null when cancelled. */
  pickFolder(): Promise<string | null>;
  /** Subscribes to files dragged onto the window. Returns an unsubscribe function. */
  onFileDrop(handler: FileDropHandler): Promise<() => void>;
  /** Opens an http(s) link in the default browser. */
  openExternal(url: string): Promise<void>;
}

/** True when running inside the Tauri webview. */
export function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** Picks the Tauri backend inside the app and the mock everywhere else. */
export async function createBackend(): Promise<Backend> {
  if (inTauri()) {
    const { TauriBackend } = await import("./tauri");
    return new TauriBackend();
  }
  const { MockBackend } = await import("./mock");
  return new MockBackend();
}
