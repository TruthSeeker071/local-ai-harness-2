//! Version 2 facade: controls, what-if previews, the prompt and token X-ray
//! inside `respond`, tokenizer and next-word views, and branching an answer
//! from a chosen word.

use super::{EventSink, Harness, Reply, RespondRequest};
use crate::controls::{Change, Controls, InvalidControls};
use crate::engine::sampling::{SamplingParams, TokenAlt, TokenPiece};
use crate::picker::{Classification, Pick, UserRequest};
use crate::trace::Scoreboard;
use crate::agents::TeamPlan;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

/// What the harness would do for a message under some controls, without running anything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WhatIf {
    pub classification: Classification,
    pub scoreboard: Scoreboard,
    pub pick: Option<Pick>,
    pub team: Option<TeamPlan>,
    /// One plain sentence: "A coding question would use Qwen 3.6 27B (was Qwen 3.5 9B)".
    pub summary: String,
}

/// Rewrite an answer from a chosen word.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BranchRequest {
    /// The original message, with its history, assistant and overrides.
    pub request: RespondRequest,
    /// The answer text up to and including the replacement word.
    pub answer_prefix: String,
    /// The model that wrote the original answer (the branch uses the same one).
    pub model_id: String,
    #[serde(default)]
    pub sampling: Option<SamplingParams>,
}

impl Harness {
    pub fn controls(&self) -> Controls {
        self.controls.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Validate, apply (logging plain-language changes) and save.
    pub fn save_controls(&self, next: Controls) -> Result<Vec<Change>, InvalidControls> {
        let _ = (next, &self.controls_path);
        todo!("Harness::save_controls")
    }

    pub fn undo_change(&self, change_id: u64) -> anyhow::Result<Change> {
        let _ = change_id;
        todo!("Harness::undo_change")
    }

    pub fn reset_controls(&self, section: &str) -> anyhow::Result<Vec<Change>> {
        let _ = section;
        todo!("Harness::reset_controls")
    }

    pub fn export_controls(&self) -> String {
        todo!("Harness::export_controls")
    }

    /// Parse and validate an exported file without applying it.
    pub fn preview_import(&self, json: &str) -> Result<Controls, InvalidControls> {
        let _ = json;
        todo!("Harness::preview_import")
    }

    /// Classify and score under `controls` (and optionally a simulated machine
    /// profile) without running anything: the live preview behind every slider.
    pub async fn what_if(&self, req: &UserRequest, controls: &Controls, profile: Option<&str>) -> anyhow::Result<WhatIf> {
        let _ = (req, controls, profile);
        todo!("Harness::what_if")
    }

    /// How the given model's tokenizer splits `text` (starts that model's engine
    /// if needed; uses the loaded model when `model_id` is None).
    pub async fn tokenize(&self, model_id: Option<&str>, text: &str) -> anyhow::Result<Vec<TokenPiece>> {
        let _ = (model_id, text);
        todo!("Harness::tokenize")
    }

    /// The model's most likely next words after `text` (rendered as an
    /// assistant reply start), for the choice-wheel demo.
    pub async fn next_words(&self, model_id: Option<&str>, text: &str, top_n: u32) -> anyhow::Result<Vec<TokenAlt>> {
        let _ = (model_id, text, top_n);
        todo!("Harness::next_words")
    }

    /// Rewrite an answer from a chosen word: render the original prompt, append
    /// `answer_prefix`, continue with the same model. Emits Delta, Token, Step
    /// and Trace events like `respond`, then Done.
    pub async fn branch(&self, req: BranchRequest, events: EventSink, cancel: CancellationToken) -> anyhow::Result<Reply> {
        let _ = (req, events, cancel);
        todo!("Harness::branch")
    }
}
