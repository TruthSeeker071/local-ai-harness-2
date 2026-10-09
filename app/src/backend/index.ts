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

export type * from "./types";

/** Callbacks for files dragged onto the window. */
export interface FileDropHandler {
  /** Files are over the window (true) or left it (false). */
  hover(active: boolean): void;
  /** Files were dropped; paths are passed to `readAttachment`. */
  drop(paths: string[]): void;
}

/** Everything the UI needs from the backend. Mirrors the Tauri commands one to one. */
export interface Backend {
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
