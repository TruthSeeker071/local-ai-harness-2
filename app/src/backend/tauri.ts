// Backend over Tauri IPC. Argument names are camelCase; Tauri maps them to the
// snake_case Rust parameters.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { copyText } from "../ui/clipboard";
import { toast } from "../ui/toast";
import type { Backend, BranchRequest, FileDropHandler } from "./index";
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
  TokenAlt,
  TokenPiece,
  UserRequestLite,
  WhatIf,
} from "./v2types";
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

/** Name of the Tauri event that carries every stream's events. */
export const EVENT_NAME = "harness://event";

/** The real backend: Tauri commands plus the "harness://event" event. */
export class TauriBackend implements Backend {
  readonly kind = "tauri" as const;

  getStatus(): Promise<Status> {
    return invoke<Status>("get_status");
  }

  getSettings(): Promise<Settings> {
    return invoke<Settings>("get_settings");
  }

  async saveSettings(settings: Settings): Promise<void> {
    await invoke("save_settings", { settings });
  }

  async startSetup(streamId: string): Promise<void> {
    await invoke("start_setup", { streamId });
  }

  async sendMessage(streamId: string, request: RespondRequest): Promise<void> {
    await invoke("send_message", { streamId, request });
  }

  async cancelStream(streamId: string): Promise<void> {
    await invoke("cancel_stream", { streamId });
  }

  async answerPermission(requestId: number, decision: PermissionDecision): Promise<void> {
    await invoke("answer_permission", { requestId, decision });
  }

  async recordFeedback(modelId: string, task: TaskKind, signal: Signal): Promise<void> {
    await invoke("record_feedback", { modelId, task, signal });
  }

  async downloadModel(streamId: string, modelId: string): Promise<void> {
    await invoke("download_model", { streamId, modelId });
  }

  listModels(): Promise<ModelRow[]> {
    return invoke<ModelRow[]>("list_models");
  }

  async removeModel(modelId: string): Promise<void> {
    await invoke("remove_model", { modelId });
  }

  runSpeedTest(): Promise<SpeedSample> {
    return invoke<SpeedSample>("run_speed_test");
  }

  getRouterStatus(): Promise<RouterStatus> {
    return invoke<RouterStatus>("get_router_status");
  }

  listConversations(): Promise<ConversationSummary[]> {
    return invoke<ConversationSummary[]>("list_conversations");
  }

  loadConversation(id: string): Promise<unknown | null> {
    return invoke<unknown | null>("load_conversation", { id });
  }

  async saveConversation(id: string, data: object): Promise<void> {
    await invoke("save_conversation", { id, data });
  }

  async deleteConversation(id: string): Promise<void> {
    await invoke("delete_conversation", { id });
  }

  readAttachment(path: string): Promise<AttachmentData> {
    return invoke<AttachmentData>("read_attachment", { path });
  }

  getE2eConfig(): Promise<E2eConfig> {
    return invoke<E2eConfig>("get_e2e_config");
  }

  async writeE2eResult(result: object): Promise<void> {
    await invoke("write_e2e_result", { result });
  }

  async e2eSnapshot(name: string): Promise<void> {
    await invoke("e2e_snapshot", { name });
  }

  async quitApp(): Promise<void> {
    await invoke("quit_app");
  }

  async onEvent(handler: (envelope: EventEnvelope) => void): Promise<() => void> {
    return listen<EventEnvelope>(EVENT_NAME, (e) => handler(e.payload));
  }

  pickFiles(): Promise<string[]> {
    // The backend's picker: only files chosen there (or dropped) can be read.
    return invoke<string[]>("pick_files");
  }

  async pickFolder(): Promise<string | null> {
    const picked = await open({ multiple: false, directory: true });
    return typeof picked === "string" ? picked : null;
  }

  async onFileDrop(handler: FileDropHandler): Promise<() => void> {
    return getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") handler.hover(true);
      else if (p.type === "leave") handler.hover(false);
      else if (p.type === "drop") {
        handler.hover(false);
        if (p.paths.length > 0) handler.drop(p.paths);
      }
    });
  }

  async openExternal(url: string): Promise<void> {
    // tauri-plugin-opener, allowed for http and https URLs only (capabilities/default.json).
    // If it refuses, the link is copied so the user can paste it into a browser.
    try {
      await openUrl(url);
    } catch {
      const copied = await copyText(url);
      toast(copied ? `Link copied. Paste it into your browser: ${url}` : `Open this link in your browser: ${url}`);
    }
  }

  // ---- Version 2 ----------------------------------------------------------

  getControls(): Promise<Controls> {
    return invoke<Controls>("get_controls");
  }

  saveControls(controls: Controls): Promise<Change[]> {
    return invoke<Change[]>("save_controls", { controls });
  }

  undoChange(changeId: number): Promise<Change> {
    return invoke<Change>("undo_change", { changeId });
  }

  resetControls(section: ControlsSection): Promise<Change[]> {
    return invoke<Change[]>("reset_controls", { section });
  }

  exportControlsFile(): Promise<string | null> {
    return invoke<string | null>("export_controls_file");
  }

  importControlsFile(): Promise<Controls | null> {
    return invoke<Controls | null>("import_controls_file");
  }

  listKnobs(): Promise<Knob[]> {
    return invoke<Knob[]>("list_knobs");
  }

  whatIf(request: UserRequestLite, controls: Controls, profile: string | null): Promise<WhatIf> {
    return invoke<WhatIf>("what_if", { request, controls, profile });
  }

  listProfiles(): Promise<string[]> {
    return invoke<string[]>("list_profiles");
  }

  tokenize(modelId: string | null, text: string): Promise<TokenPiece[]> {
    return invoke<TokenPiece[]>("tokenize_text", { modelId, text });
  }

  nextWords(modelId: string | null, text: string, topN: number): Promise<TokenAlt[]> {
    return invoke<TokenAlt[]>("next_words", { modelId, text, topN });
  }

  branchMessage(streamId: string, request: BranchRequest): Promise<void> {
    return invoke<void>("branch_message", { streamId, request });
  }

  brainScan(streamId: string, target: BrainTarget): Promise<BrainScan> {
    return invoke<BrainScan>("brain_scan", { streamId, target });
  }

  buildDial(streamId: string, draft: DialDraft): Promise<Dial> {
    return invoke<Dial>("build_dial", { streamId, draft });
  }

  deleteDial(dialId: string): Promise<void> {
    return invoke<void>("delete_dial", { dialId });
  }

  // ---- Bring your own model ----

  listCustomModels(): Promise<CustomModel[]> {
    return invoke<CustomModel[]>("list_custom_models");
  }

  pickModelFile(): Promise<CustomPreview | null> {
    return invoke<CustomPreview | null>("pick_model_file");
  }

  addModelFile(path: string, name: string | null): Promise<CustomModel> {
    return invoke<CustomModel>("add_model_file", { path, name });
  }

  previewModelLink(link: string): Promise<CustomPreview> {
    return invoke<CustomPreview>("preview_model_link", { link });
  }

  async addModelLink(streamId: string, link: string, name: string | null): Promise<void> {
    await invoke("add_model_link", { streamId, link, name });
  }

  updateCustomModel(id: string, name: string | null, quality: Quality | null): Promise<CustomModel> {
    return invoke<CustomModel>("update_custom_model", { id, name, quality });
  }

  async removeCustomModel(id: string, deleteDownload: boolean): Promise<void> {
    await invoke("remove_custom_model", { id, deleteDownload });
  }

  testModel(streamId: string, modelId: string): Promise<TestResult> {
    return invoke<TestResult>("test_model", { streamId, modelId });
  }
}
