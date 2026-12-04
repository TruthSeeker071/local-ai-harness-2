// Version 2 types: mirrors of the Rust JSON (serde, snake_case) in
// crates/harness-core/src/{trace.rs, controls.rs, xray.rs, engine/sampling.rs,
// harness.rs, harness/v2_controls.rs, harness/v2_brain.rs}. Keep them in sync.

import type { Classification, FitVerdict, Pick, TaskKind, TeamPlan } from "./types";

/**
 * Reserved assistant id: `RespondRequest.assistant_id = "plain"` answers with no
 * assistant even when another assistant is the default. No user assistant may
 * use this id (controls.rs PLAIN_ASSISTANT).
 */
export const PLAIN_ASSISTANT = "plain";

// ---- engine/sampling.rs -------------------------------------------------

export type ThinkingMode = "auto" | "on" | "off";

/** Generation dials; absent or null = the engine's default. */
export interface SamplingParams {
  temperature?: number | null;
  top_p?: number | null;
  top_k?: number | null;
  min_p?: number | null;
  repeat_penalty?: number | null;
  presence_penalty?: number | null;
  max_tokens?: number | null;
  seed?: number | null;
  thinking: ThinkingMode;
}

export interface TokenAlt {
  text: string;
  /** 0..1 */
  prob: number;
}

export interface TokenInfo {
  text: string;
  prob: number;
  logprob: number;
  alternatives: TokenAlt[];
}

export interface TokenPiece {
  id: number;
  text: string;
}

// ---- trace.rs -------------------------------------------------------------

export type StepKind = "machine" | "task" | "choose" | "memory" | "team" | "prompt" | "engine" | "generate" | "learn";

export interface Detail {
  label: string;
  value: string;
  explain?: string;
}

export interface TraceStep {
  kind: StepKind;
  title: string;
  summary: string;
  details: Detail[];
  ms: number;
}

export interface Factor {
  key: string;
  label: string;
  value: number;
  weight: number;
  explain: string;
}

export interface ScoreRow {
  model_id: string;
  name: string;
  installed: boolean;
  fit: FitVerdict;
  factors: Factor[];
  total: number;
  chosen: boolean;
  rejected?: string | null;
  tokens_per_sec?: number | null;
}

export interface Scoreboard {
  task: TaskKind | null;
  rows: ScoreRow[];
  notes: string[];
}

export interface MemoryXray {
  budget_bytes: number;
  model_bytes: number;
  conversation_bytes: number;
  overhead_bytes: number;
  other_bytes: number;
  free_bytes: number;
  context_tokens: number;
  slots: number;
  explain: string;
}

export type PromptPartKind = "base" | "assistant" | "memory" | "example" | "format" | "history" | "file" | "user" | "data";

export interface PromptPart {
  kind: PromptPartKind;
  label: string;
  text: string;
  tokens: number;
  included: boolean;
  note?: string;
}

export interface PromptXray {
  parts: PromptPart[];
  context_tokens: number;
  used_tokens: number;
  rendered?: string | null;
  exact_tokens: boolean;
}

export interface TokenXray {
  tokens: TokenInfo[];
  top_n: number;
}

export interface AppliedDial {
  dial_id: string;
  name: string;
  strength: number;
}

export interface EngineXray {
  model_id: string;
  model_name: string;
  quant: string;
  model_file: string;
  context_tokens: number;
  slots: number;
  sampling: SamplingParams;
  dials: AppliedDial[];
  thinking: boolean;
  restarted: boolean;
  load_secs: number | null;
  prompt_tokens: number;
  completion_tokens: number;
  prompt_tps: number | null;
  decode_tps: number | null;
}

export interface Trace {
  steps: TraceStep[];
  scoreboard: Scoreboard;
  memory: MemoryXray;
  prompt: PromptXray;
  tokens?: TokenXray | null;
  thinking?: string | null;
  engine: EngineXray;
  assistant?: string | null;
  total_secs: number;
}

// ---- controls.rs ----------------------------------------------------------

export interface Priorities {
  quality: number;
  speed: number;
  battery: number;
  headroom: number;
}

export interface TaskRule {
  id: string;
  enabled: boolean;
  when_contains: string[];
  treat_as: TaskKind;
  splittable: boolean;
  note: string;
}

export interface ModelPrefs {
  pinned: Partial<Record<TaskKind, string>>;
  blocked: string[];
}

export type ToolPolicy = "default" | "ask" | "allow" | "never";

export interface ToolPolicies {
  per_tool: Record<string, ToolPolicy>;
  ask_before_web_after_reading: boolean;
}

export type TeamModeV2 = "auto" | "never";

export interface TeamPrefs {
  mode: TeamModeV2;
  max_helpers: number | null;
}

export type AnswerFormat = "free" | "short" | "bullets" | "step_by_step" | "table";

export interface Example {
  user: string;
  assistant: string;
}

export interface DialSetting {
  dial_id: string;
  /** -2..2 typical, -4..4 allowed */
  strength: number;
}

export interface Assistant {
  id: string;
  name: string;
  icon: string;
  instructions: string;
  examples: Example[];
  format: AnswerFormat;
  sampling: SamplingParams;
  dials: DialSetting[];
  model: string | null;
  use_memory: boolean;
}

export interface MemoryNote {
  id: string;
  text: string;
  enabled: boolean;
}

export interface Dial {
  id: string;
  name: string;
  description: string;
  positive: string[];
  negative: string[];
  model_id: string;
  file: string;
  layer_start: number;
  layer_end: number;
  recommended_strength: number;
  created: string;
}

export interface Change {
  id: number;
  at: string;
  what: string;
  path: string;
  before: unknown;
  after: unknown;
  undone: boolean;
}

export interface Controls {
  schema_version: number;
  priorities: Priorities;
  rules: TaskRule[];
  models: ModelPrefs;
  generation: SamplingParams;
  tools: ToolPolicies;
  team: TeamPrefs;
  assistants: Assistant[];
  default_assistant: string | null;
  memory: MemoryNote[];
  dials: Dial[];
  xray_words: boolean;
  changes: Change[];
}

export type KnobKind = "slider" | "toggle" | "choice" | "number";

export interface Knob {
  path: string;
  label: string;
  explain: string;
  effect: string;
  technical: string;
  kind: KnobKind;
  min: number | null;
  max: number | null;
  step: number | null;
  choices: [string, string][];
  default: unknown;
  /** "Harness", "Model" or "Safety" */
  group: string;
}

/** Sections `reset_controls` accepts. */
export type ControlsSection =
  | "priorities"
  | "rules"
  | "models"
  | "generation"
  | "tools"
  | "team"
  | "assistants"
  | "memory"
  | "dials"
  | "all";

// ---- xray.rs ----------------------------------------------------------------

export interface LensGuess {
  text: string;
  prob: number;
}

export interface LensLayer {
  layer: number;
  top: LensGuess[];
}

export interface LensPosition {
  token_index: number;
  token: string;
  layers: LensLayer[];
}

export interface BrainScan {
  n_layers: number;
  n_embd: number;
  tokens: string[];
  /** activity[layer][token - activity_from], 0..1 */
  activity: number[][];
  activity_from: number;
  lens: LensPosition[];
  secs: number;
  notes: string[];
}

// ---- harness.rs and harness/v2_*.rs ---------------------------------------

export interface Overrides {
  model?: string | null;
  sampling?: SamplingParams | null;
  dials?: DialSetting[] | null;
  priorities?: Priorities | null;
}

/** Subset of the picker's UserRequest the what-if preview needs. */
export interface UserRequestLite {
  text: string;
  attachments: { name: string; kind: "image" | "text" | "code" | "pdf" | "other"; bytes: number; text_chars?: number | null }[];
  history_tokens: number;
}

export interface WhatIf {
  classification: Classification;
  scoreboard: Scoreboard;
  /** The model that would really answer (downloaded ones first). */
  pick: Pick | null;
  team: TeamPlan | null;
  summary: string;
  /** A model that is not downloaded and would be picked instead if it were. */
  if_downloaded?: { model_id: string; name: string; bytes: number } | null;
}

export interface BrainTarget {
  model_id: string;
  message: string;
  answer_so_far: string;
  positions?: number[] | null;
  top_k: number;
  /** [dial id, strength] */
  dials: [string, number][];
  /** The exact text the model read for the answer (trace.prompt.rendered); scanned instead of `message` alone. */
  prompt?: string | null;
}

export interface DialDraft {
  name: string;
  description: string;
  positive: string[];
  negative: string[];
  model_id: string;
}

/** Version 2 events that arrive on a stream next to version 1's HarnessEvent. */
export type HarnessEventV2 =
  | { type: "step"; step: TraceStep }
  | { type: "token"; token: TokenInfo }
  | { type: "trace"; trace: Trace }
  | { type: "brain_progress"; message: string };

// ---- Bring your own model (custom.rs, harness/v2_models.rs) ----------------------

/** catalog.rs Quality: scores from 0 to 100, 0 meaning "cannot". */
export interface Quality {
  general: number;
  coding: number;
  tool_use: number;
  reasoning: number;
  vision: number;
  long_context: number;
}

/** What the GGUF file header says about a model file. */
export interface GgufInfo {
  architecture: string;
  name: string | null;
  params: number | null;
  context_length: number | null;
  block_count: number | null;
  embedding_length: number | null;
  head_count: number | null;
  head_count_kv: number | null;
  /** Plain label of the precision, for example "Q4_K_M". */
  quant_label: string;
  has_chat_template: boolean;
  license: string | null;
  size_bytes: number;
}

export type CustomSource = { type: "file"; path: string } | { type: "hugging_face"; repo: string; file: string };

export interface TestResult {
  ok: boolean;
  decode_tps: number | null;
  error: string | null;
  /** When the test ran (ISO date text). */
  at: string;
}

export interface CustomModel {
  /** Starts with "my-". */
  id: string;
  name: string;
  source: CustomSource;
  info: GgufInfo;
  quality: Quality;
  /** True until the person edits the quality sliders. */
  quality_estimated: boolean;
  added: string;
  tested: TestResult | null;
}

export interface CustomPreview {
  source: CustomSource;
  info: GgufInfo;
  suggested_name: string;
  fit: FitVerdict;
  fit_explain: string;
  est_tokens_per_sec: number | null;
  quality: Quality;
  warnings: string[];
  license: string | null;
  size_bytes: number;
  already_added: boolean;
}
