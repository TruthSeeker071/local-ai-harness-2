import type { CustomModel, HarnessEventV2, Overrides, Trace } from "./v2types";
export type * from "./v2types";
// TypeScript mirrors of the JSON the Rust backend produces with serde.
// Field names are snake_case exactly as serialized; tagged enums use {"type": "..."}.
// Sources of truth live in crates/harness-core/src (see each comment).

/** task.rs TaskKind. */
export type TaskKind = "chat" | "code" | "vision" | "long_document" | "reasoning" | "research";

/** harness.rs RouterChoice. */
export type RouterChoice = "off" | "loaded_model" | "arch_router" | "apple_foundation";

/** engine/client.rs MsgRole (lowercase). */
export type MsgRole = "system" | "user" | "assistant";

/** hardware/mod.rs Os. */
export type Os = "macos" | "windows" | "linux" | "other";

/** hardware/mod.rs GpuVendor. */
export type GpuVendor = "apple" | "nvidia" | "amd" | "intel" | "other";

/** hardware/mod.rs ThermalState (mirrors Apple's ProcessInfo.ThermalState). */
export type ThermalState = "nominal" | "fair" | "serious" | "critical";

/** hardware/mod.rs PowerSource. */
export type PowerSource = "ac" | "battery" | "unknown";

/** memory.rs FitVerdict. */
export type FitVerdict = "comfortable" | "tight" | "split" | "no_fit";

/** picker/mod.rs ClassifierSource. */
export type ClassifierSource = "rules" | "router_model" | "fallback";

/** agents/mod.rs TeamMode. */
export type TeamMode = "solo" | "team";

/** agents/tools.rs Risk. */
export type Risk = "read_only" | "network" | "risky";

/** catalog.rs Capability. */
export type Capability = "chat" | "code" | "vision" | "tool_use" | "reasoning" | "long_context" | "multilingual";

/** catalog.rs Role. */
export type Role = "lead" | "helper" | "router";

/** store.rs InstallSource. */
export type InstallSource = "harness" | "lm_studio" | "hf_cache" | "version1";

/** agents/permission.rs PermissionDecision. */
export type PermissionDecision = "allow" | "allow_session" | "deny";

/** feedback.rs Signal. */
export type Signal = "thumbs_up" | "thumbs_down" | "retry";

/** hardware/mod.rs GpuInfo. */
export interface GpuInfo {
  name: string;
  vendor: GpuVendor;
  vram_bytes: number;
  unified: boolean;
}

/** hardware/mod.rs HardwareSnapshot. */
export interface HardwareSnapshot {
  os: Os;
  arch: string;
  chip: string;
  cpu_cores: number;
  perf_cores: number | null;
  total_memory_bytes: number;
  available_memory_bytes: number;
  gpus: GpuInfo[];
  ai_budget_bytes: number;
  memory_bandwidth_gbps: number | null;
  free_disk_bytes: number;
  power: PowerSource;
  battery_percent: number | null;
  thermal: ThermalState;
  simulated: string | null;
}

/** picker/mod.rs Classification. */
export interface Classification {
  task: TaskKind;
  confidence: number;
  source: ClassifierSource;
  needs_vision: boolean;
  needs_tools: boolean;
  context_tokens_needed: number;
  splittable: boolean;
  signals: string[];
}

/** picker/mod.rs ScoreBreakdown. */
export interface ScoreBreakdown {
  quality: number;
  fit: number;
  speed: number;
  feedback: number;
  installed: number;
  conditions: number;
  total: number;
}

/** picker/mod.rs Candidate. `rejected` is omitted when the candidate was not rejected. */
export interface Candidate {
  model_id: string;
  quant: string;
  fit: FitVerdict;
  context_tokens: number;
  est_tokens_per_sec: number | null;
  score: ScoreBreakdown;
  rejected?: string;
}

/** picker/mod.rs Pick. */
export interface Pick {
  model_id: string;
  quant: string;
  context_tokens: number;
  task: TaskKind;
  classification: Classification;
  fit: FitVerdict;
  score: ScoreBreakdown;
  est_tokens_per_sec: number | null;
  with_mmproj: boolean;
  thinking: boolean;
  needs_download: boolean;
  reasons: string[];
  alternatives: Candidate[];
}

/** agents/mod.rs TeamPlan. */
export interface TeamPlan {
  mode: TeamMode;
  helpers_parallel: number;
  max_subtasks: number;
  ctx_per_helper: number;
  lead_ctx: number;
  engine_slots: number;
  helper_model_id: string | null;
  limited_by: string | null;
  reasons: string[];
}

/** harness.rs Decision. */
export interface Decision {
  hardware: HardwareSnapshot;
  classification: Classification;
  pick: Pick;
  team: TeamPlan;
  kept_loaded: boolean;
}

/** harness.rs Turn. */
export interface Turn {
  role: MsgRole;
  text: string;
}

/** harness.rs FileInput. */
export interface FileInput {
  name: string;
  text: string;
}

/** harness.rs ImageInput. `bytes` is base64. */
export interface ImageInput {
  name: string;
  mime: string;
  bytes: string;
}

/** harness.rs RespondRequest. */
export interface RespondRequest {
  history: Turn[];
  text: string;
  files: FileInput[];
  images: ImageInput[];
  allow_download: boolean;
  force_solo: boolean;
  /** Version 2: answer as this assistant (absent = the default assistant). */
  assistant_id?: string | null;
  /** Version 2: settings for this message only. */
  overrides?: Overrides | null;
  /** Version 2: files were attached or read earlier in this chat (web fetches then ask first). */
  files_read_earlier?: boolean;
  /** Version 2: a plain answer with no tools, even for research-style messages (compare lab, dial test bench). */
  no_tools?: boolean;
}

/** harness.rs Reply. */
export interface Reply {
  text: string;
  model_id: string;
  model_name: string;
  task: TaskKind;
  team: boolean;
  prompt_tps: number | null;
  decode_tps: number | null;
  completion_tokens: number;
  secs: number;
  /** Version 2: the X-ray of this answer. */
  trace?: Trace | null;
  /** Version 2: files were attached or read for this answer (or earlier in the chat). */
  files_read?: boolean;
}

/** harness.rs Status. */
export interface Status {
  hardware: HardwareSnapshot;
  installed: string[];
  default_model: Pick | null;
  setup_needed: boolean;
  loaded_model: string | null;
  llama_server: string | null;
  catalog_updated: string;
}

/** catalog.rs License. `notes` is omitted when absent. */
export interface License {
  id: string;
  name: string;
  url: string;
  commercial_use: boolean;
  notes?: string;
}

/** store.rs DownloadProgress. */
export interface DownloadProgress {
  model_id: string;
  file: string;
  downloaded_bytes: number;
  total_bytes: number;
  bytes_per_sec: number;
}

/** store.rs InstalledModel. */
export interface InstalledModel {
  model_id: string;
  quant: string;
  path: string;
  mmproj_path: string | null;
  source: InstallSource;
}

/** agents/orchestrator.rs SubTask. */
export interface SubTask {
  id: number;
  title: string;
  instructions: string;
}

/** agents/orchestrator.rs AgentEvent. AnswerDelta reaches the UI as a HarnessEvent delta. */
export type AgentEvent =
  | { type: "planning" }
  | { type: "planned"; subtasks: SubTask[]; parallel: number }
  | { type: "helper_started"; id: number; title: string }
  | { type: "tool_call"; agent: string; tool: string; summary: string }
  | { type: "tool_result"; agent: string; tool: string; ok: boolean; chars: number }
  | { type: "helper_finished"; id: number; chars: number; secs: number }
  | { type: "helper_failed"; id: number; error: string }
  | { type: "merging" }
  | { type: "answer_delta"; text: string }
  | { type: "done"; answer: string };

/** agents/permission.rs PermissionRequest. */
export interface PermissionRequest {
  agent: string;
  tool: string;
  summary: string;
  args: unknown;
  risk: Risk;
}

/** feedback.rs SpeedSample. */
export interface SpeedSample {
  prompt_tps: number;
  decode_tps: number;
  samples: number;
}

/** harness.rs HarnessEvent. */
export type HarnessEvent =
  | { type: "decided"; decision: Decision }
  | { type: "needs_download"; model_id: string; name: string; bytes: number; license: License; reason: string }
  | { type: "download"; progress: DownloadProgress }
  | { type: "engine_loading"; model_id: string; context: number; slots: number }
  | { type: "engine_ready"; model_id: string; secs: number }
  | { type: "delta"; text: string }
  | { type: "reasoning"; text: string }
  | { type: "agent"; event: AgentEvent }
  | { type: "permission"; request_id: number; request: PermissionRequest }
  | { type: "done"; reply: Reply }
  | { type: "error"; message: string }
  | HarnessEventV2;

/** App-level terminal events that are not part of HarnessEvent. */
export type AppEvent =
  | HarnessEvent
  | { type: "setup_done"; installed: InstalledModel }
  | { type: "download_done"; installed: InstalledModel }
  | { type: "model_added"; model: CustomModel };

/** Payload of the Tauri event "harness://event". */
export interface EventEnvelope {
  stream_id: string;
  event: AppEvent;
}

/** agents/mcp.rs McpServerConfig. */
export interface McpServerConfig {
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
}

/** App settings stored by the backend (get_settings / save_settings). */
export interface Settings {
  agents_enabled: boolean;
  router: RouterChoice;
  workspace_roots: string[];
  mcp_servers: McpServerConfig[];
  show_reasoning: boolean;
}

/** One row of list_models. */
export interface ModelRow {
  id: string;
  name: string;
  vendor: string;
  params_b: number;
  size_bytes: number;
  license: License;
  installed: boolean;
  /** Who owns the installed copy when this app has none ("Local AI Harness 1"); it is never removed from here. */
  installed_elsewhere?: string | null;
  fit: FitVerdict;
  est_tokens_per_sec: number | null;
  /** True when est_tokens_per_sec was measured on this Mac (speed test or answers). */
  speed_measured: boolean;
  curated: boolean;
  capabilities: Capability[];
  roles: Role[];
  is_default: boolean;
  /** A model the person added themselves. */
  custom: boolean;
  /** A catalog model that is not installed (so it can be downloaded). */
  can_download: boolean;
  /** Why an added model cannot be used right now (for example "The file was moved or deleted"), or null. */
  unavailable_reason: string | null;
}

/** get_router_status: whether the optional task routers can run. */
export interface RouterStatus {
  apple: { available: boolean; reason: string };
  arch_router: { installed: boolean; license: License | null };
}

/** One row of list_conversations. `updated` is whatever the UI stored (milliseconds since epoch). */
export interface ConversationSummary {
  id: string;
  title: string;
  updated: number | string;
}

/** Result of read_attachment. */
export interface AttachmentData {
  name: string;
  kind: "text" | "image";
  text?: string;
  mime?: string;
  base64?: string;
  bytes: number;
}

/** Result of get_e2e_config. */
export interface E2eConfig {
  autosend: string | null;
  exit_after: boolean;
  /** Run the click-through check of the real screens (app/src/ui/e2e-drive.ts). */
  drive?: boolean;
}
