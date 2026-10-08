//! On-device learning: thumbs up/down and retries adjust each model's score for
//! each task kind; measured speeds replace estimates. Stored only on this device
//! (`paths::feedback_path()`), never sent anywhere.

use crate::task::TaskKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    ThumbsUp,
    ThumbsDown,
    /// The user asked again for the same message: a mild negative.
    Retry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Tally {
    pub ups: u32,
    pub downs: u32,
    pub retries: u32,
}

/// A measured speed for one model on this machine (first-launch speed test or
/// real use).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpeedSample {
    pub prompt_tps: f32,
    pub decode_tps: f32,
    pub samples: u32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpeedTable {
    /// Keyed by "model_id/quant".
    pub models: BTreeMap<String, SpeedSample>,
}

impl SpeedTable {
    pub fn get(&self, model_id: &str, quant: &str) -> Option<SpeedSample> {
        let _ = (model_id, quant);
        todo!("SpeedTable::get")
    }

    /// Running average with existing samples.
    pub fn record(&mut self, model_id: &str, quant: &str, prompt_tps: f32, decode_tps: f32) {
        let _ = (model_id, quant, prompt_tps, decode_tps);
        todo!("SpeedTable::record")
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct FeedbackData {
    /// Keyed by "model_id/task".
    pub tallies: BTreeMap<String, Tally>,
    #[serde(default)]
    pub speeds: SpeedTable,
}

#[derive(Debug, Clone)]
pub struct FeedbackStore {
    path: PathBuf,
    pub data: FeedbackData,
}

impl FeedbackStore {
    /// Load from disk; a missing or corrupt file starts empty (corrupt files are
    /// moved aside to `*.corrupt`).
    pub fn load(path: &Path) -> FeedbackStore {
        let _ = path;
        todo!("FeedbackStore::load")
    }

    /// Write atomically (temp file + rename).
    pub fn save(&self) -> anyhow::Result<()> {
        let _ = &self.path;
        todo!("FeedbackStore::save")
    }

    pub fn record(&mut self, model_id: &str, task: TaskKind, signal: Signal) {
        let _ = (model_id, task, signal);
        todo!("FeedbackStore::record")
    }

    pub fn tally(&self, model_id: &str, task: TaskKind) -> Tally {
        let _ = (model_id, task);
        todo!("FeedbackStore::tally")
    }

    /// Score multiplier in [0.7, 1.3]: Beta-prior posterior mean of "good" versus
    /// the prior, so a few votes move it a little and many votes move it more.
    /// Exactly 1.0 with no feedback.
    pub fn adjustment(&self, model_id: &str, task: TaskKind) -> f32 {
        let _ = (model_id, task);
        todo!("FeedbackStore::adjustment")
    }
}
