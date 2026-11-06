//! The X-ray record of one answer: what the harness saw, decided and sent, and
//! how the model responded, in plain words first and numbers second.
//!
//! Built by the facade while it answers (steps arrive live as
//! `HarnessEvent::Step`, the whole trace at the end as `HarnessEvent::Trace`) and
//! stored with the message by the app, so any answer can be X-rayed later.

use crate::engine::sampling::{SamplingParams, TokenInfo};
use crate::memory::FitVerdict;
use crate::task::TaskKind;
use serde::{Deserialize, Serialize};

/// The steps of one answer, in order. The UI draws them as a timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// Read the machine: memory for AI, power, heat.
    Machine,
    /// Sorted the message into a task kind (rules, your rules, router).
    Task,
    /// Scored every model and chose one.
    Choose,
    /// Worked out memory use and conversation length.
    Memory,
    /// Solo or a team of helpers.
    Team,
    /// Built the text the model receives.
    Prompt,
    /// Loaded or reused the engine, with which settings and brain dials.
    Engine,
    /// The model wrote the answer.
    Generate,
    /// Recorded speed and feedback for next time.
    Learn,
}

/// One labeled value under a step, with a plain explanation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    pub label: String,
    pub value: String,
    /// One plain sentence; may name a glossary term the UI links.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub explain: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TraceStep {
    pub kind: StepKind,
    /// "Chose a model".
    pub title: String,
    /// One sentence a non-engineer understands: "Qwen 3.5 9B, the strongest
    /// model for chat that fits comfortably in this Mac's 12.7 GB for AI."
    pub summary: String,
    #[serde(default)]
    pub details: Vec<Detail>,
    /// Milliseconds the step took.
    #[serde(default)]
    pub ms: u32,
}

/// One factor of a model's score, as shown in the scoreboard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Factor {
    /// "quality", "fit", "speed", "feedback", "installed", "conditions", "headroom".
    pub key: String,
    /// "Good at this task".
    pub label: String,
    /// The factor, 0..1 (feedback around 1.0).
    pub value: f32,
    /// The user's priority exponent applied to it (1.0 = default).
    pub weight: f32,
    pub explain: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreRow {
    pub model_id: String,
    pub name: String,
    pub installed: bool,
    pub fit: FitVerdict,
    pub factors: Vec<Factor>,
    /// Product of the weighted factors; 0 when rejected.
    pub total: f32,
    pub chosen: bool,
    /// Why it could not be used ("does not fit in memory", "blocked by you").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejected: Option<String>,
    /// Est. or measured tokens per second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_per_sec: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Scoreboard {
    pub task: Option<TaskKind>,
    /// Best first, rejected last.
    pub rows: Vec<ScoreRow>,
    /// "Your pin for code: Qwen 3.6 27B" or "Kept the loaded model to avoid a reload".
    #[serde(default)]
    pub notes: Vec<String>,
}

/// Where the memory for AI goes for this answer.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MemoryXray {
    pub budget_bytes: u64,
    pub model_bytes: u64,
    /// Conversation memory (KV cache) for all slots.
    pub conversation_bytes: u64,
    pub overhead_bytes: u64,
    /// Other loaded engines (helper, router).
    #[serde(default)]
    pub other_bytes: u64,
    pub free_bytes: i64,
    pub context_tokens: u32,
    pub slots: u32,
    pub explain: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptPartKind {
    /// The app's own base instructions.
    Base,
    /// The chosen assistant's instructions and tone.
    Assistant,
    /// Memory notes.
    Memory,
    /// Teach-by-example pairs.
    Example,
    /// Answer format instruction.
    Format,
    /// An earlier message in the conversation.
    History,
    /// An attached file.
    File,
    /// The user's message.
    User,
    /// Tool results, helper reports (untrusted data).
    Data,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PromptPart {
    pub kind: PromptPartKind,
    /// "Assistant: Friendly tutor", "Earlier message 3 (you)".
    pub label: String,
    /// The exact text sent.
    pub text: String,
    /// Tokens (from the engine's tokenizer when available, else estimated).
    pub tokens: u32,
    /// False when it was left out to fit the context; then `note` says why.
    pub included: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Everything the model was given, in labeled parts.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PromptXray {
    pub parts: Vec<PromptPart>,
    pub context_tokens: u32,
    /// Tokens of all included parts.
    pub used_tokens: u32,
    /// The rendered chat template (what the engine actually tokenized), when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered: Option<String>,
    /// True when token counts came from the engine's tokenizer.
    pub exact_tokens: bool,
}

/// How sure the model was of each word it wrote.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TokenXray {
    pub tokens: Vec<TokenInfo>,
    /// Alternatives requested per token.
    pub top_n: u32,
}

/// A brain dial applied to this answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppliedDial {
    pub dial_id: String,
    pub name: String,
    pub strength: f32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct EngineXray {
    pub model_id: String,
    pub model_name: String,
    pub quant: String,
    pub model_file: String,
    pub context_tokens: u32,
    pub slots: u32,
    pub sampling: SamplingParams,
    #[serde(default)]
    pub dials: Vec<AppliedDial>,
    pub thinking: bool,
    /// The engine was (re)started for this answer.
    pub restarted: bool,
    pub load_secs: Option<f32>,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub prompt_tps: Option<f32>,
    pub decode_tps: Option<f32>,
}

/// The X-ray of one answer.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Trace {
    pub steps: Vec<TraceStep>,
    pub scoreboard: Scoreboard,
    pub memory: MemoryXray,
    pub prompt: PromptXray,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<TokenXray>,
    /// Thinking text, when thinking was on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    pub engine: EngineXray,
    /// Assistant used, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant: Option<String>,
    pub total_secs: f32,
}

impl Trace {
    pub fn step(&self, kind: StepKind) -> Option<&TraceStep> {
        self.steps.iter().find(|s| s.kind == kind)
    }
}
