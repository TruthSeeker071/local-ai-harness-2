//! Part C: task picker. For every message it picks the best model that fits,
//! cheapest step first:
//! 1. Quick rules (instant): image -> vision model, code -> coding model,
//!    long file -> long-context model, short chat -> fastest model.
//! 2. Router model, only when the rules are unsure (Arch-Router or Apple's
//!    on-device model), behind the `RouterModel` trait.
//! 3. Score and pick: quality for this task x fits in memory x fast enough. On
//!    battery or running hot, prefer smaller. Feedback adjusts the scores.

use crate::catalog::Catalog;
use crate::feedback::{FeedbackStore, SpeedTable};
use crate::hardware::HardwareSnapshot;
use crate::memory::FitVerdict;
use crate::task::TaskKind;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub mod apple;
pub mod arch_router;
pub mod router;
pub mod rules;
pub mod score;

pub use rules::classify_rules;
pub use score::{default_model, pick, pick_if_all_downloaded, pick_scored};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    Image,
    Text,
    Code,
    Pdf,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub kind: AttachmentKind,
    pub bytes: u64,
    /// Extracted text length when known (text, code, PDF).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_chars: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UserRequest {
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// Tokens already in the conversation that must stay in context.
    #[serde(default)]
    pub history_tokens: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClassifierSource {
    Rules,
    RouterModel,
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Classification {
    pub task: TaskKind,
    /// 0..1. Below the router threshold the router model is consulted.
    pub confidence: f32,
    pub source: ClassifierSource,
    pub needs_vision: bool,
    /// The task will call tools (files, web) when run by agents.
    pub needs_tools: bool,
    /// Context the request needs: history + input + room for the answer.
    pub context_tokens_needed: u32,
    /// Splits into independent parts; candidate for an agent team.
    pub splittable: bool,
    /// Human-readable evidence, e.g. "code fence", "image attached".
    pub signals: Vec<String>,
}

/// Step 2 of the picker: a small sorting model consulted only when rules are unsure.
#[async_trait::async_trait]
pub trait RouterModel: Send + Sync {
    fn name(&self) -> &str;
    async fn classify(&self, req: &UserRequest, rules: &Classification) -> anyhow::Result<Classification>;
}

/// Version 2: the user's task rules first (a match decides the task and skips
/// the router), then `classify`.
pub async fn classify_with(
    req: &UserRequest,
    router: Option<&dyn RouterModel>,
    threshold: f32,
    controls: Option<&crate::controls::Controls>,
) -> Classification {
    if let Some(c) = controls
        && c.matching_rule(&req.text).is_some()
    {
        return rules::classify_with_user_rules(req, Some(c));
    }
    classify(req, router, threshold).await
}

/// Rules first; the router only runs when rule confidence is below `threshold`.
/// Router errors fall back to the rules result.
pub async fn classify(
    req: &UserRequest,
    router: Option<&dyn RouterModel>,
    threshold: f32,
) -> Classification {
    let rules = classify_rules(req);
    match router {
        Some(r) if rules.confidence < threshold => match r.classify(req, &rules).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("router {} failed: {e:#}", r.name());
                rules
            }
        },
        _ => rules,
    }
}

/// Everything the scorer needs besides the classification.
pub struct PickContext<'a> {
    pub hardware: &'a HardwareSnapshot,
    pub catalog: &'a Catalog,
    /// Model ids with a usable local file.
    pub installed: &'a HashSet<String>,
    pub feedback: Option<&'a FeedbackStore>,
    pub speeds: Option<&'a SpeedTable>,
    /// When false, only installed models are candidates.
    pub allow_download: bool,
    /// Restrict to curated models (the app) or allow the whole catalog (CLI).
    pub curated_only: bool,
    /// Version 2: the user's controls (priorities, pins, blocks). None scores
    /// exactly like version 1.
    pub controls: Option<&'a crate::controls::Controls>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    /// Task quality, 0..1.
    pub quality: f32,
    /// Fit factor, 0..1 (comfortable 1.0, tight lower, split lower still).
    pub fit: f32,
    /// Speed factor, 0..1 versus the task's target tokens/second.
    pub speed: f32,
    /// Feedback multiplier, around 1.0.
    pub feedback: f32,
    /// Small preference for models already on disk.
    pub installed: f32,
    /// Penalty multiplier for battery or heat, 0..1.
    pub conditions: f32,
    /// Version 2: share of the machine's memory left free with the model
    /// loaded, 0.05..1 (counts only with a headroom priority above 0).
    #[serde(default = "one")]
    pub headroom: f32,
    pub total: f32,
}

fn one() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub model_id: String,
    pub quant: String,
    pub fit: FitVerdict,
    pub context_tokens: u32,
    pub est_tokens_per_sec: Option<f32>,
    pub score: ScoreBreakdown,
    /// Why it was rejected, if it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejected: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pick {
    pub model_id: String,
    pub quant: String,
    /// Context to start the engine with, per sequence.
    pub context_tokens: u32,
    pub task: TaskKind,
    pub classification: Classification,
    pub fit: FitVerdict,
    pub score: ScoreBreakdown,
    pub est_tokens_per_sec: Option<f32>,
    pub with_mmproj: bool,
    /// Turn the model's thinking mode on (reasoning tasks on capable models).
    pub thinking: bool,
    pub needs_download: bool,
    /// Plain-language reasons, shown in the UI's "why this model" popover.
    pub reasons: Vec<String>,
    /// Other candidates, best first, including rejected ones.
    pub alternatives: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PickError {
    #[error("no model can do {0} on this machine")]
    NoCapableModel(TaskKind),
    #[error("nothing fits: {0}")]
    NothingFits(String),
}
