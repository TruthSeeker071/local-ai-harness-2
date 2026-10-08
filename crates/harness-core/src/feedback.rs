//! On-device learning: thumbs up/down and retries adjust each model's score for
//! each task kind; measured speeds replace estimates. Stored only on this device
//! (`paths::feedback_path()`), never sent anywhere.

use crate::task::TaskKind;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Beta prior strength (a = b) for the feedback posterior: this many imaginary
/// good and bad votes keep a handful of real votes from swinging the score.
pub const PRIOR: f32 = 4.0;
/// A retry counts as this much of a thumbs down.
pub const RETRY_WEIGHT: f32 = 0.5;
/// How strongly the posterior mean moves the multiplier.
pub const ADJUST_GAIN: f32 = 1.2;
/// Bounds of the feedback multiplier.
pub const ADJUST_MIN: f32 = 0.7;
pub const ADJUST_MAX: f32 = 1.3;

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

fn speed_key(model_id: &str, quant: &str) -> String {
    format!("{model_id}/{quant}")
}

fn tally_key(model_id: &str, task: TaskKind) -> String {
    format!("{model_id}/{}", task.as_str())
}

impl SpeedTable {
    pub fn get(&self, model_id: &str, quant: &str) -> Option<SpeedSample> {
        self.models.get(&speed_key(model_id, quant)).copied()
    }

    /// Running average with existing samples. A sample that decoded nothing
    /// (`decode_tps` 0) measures no speed and is ignored.
    pub fn record(&mut self, model_id: &str, quant: &str, prompt_tps: f32, decode_tps: f32) {
        let valid = |v: f32| v.is_finite() && v >= 0.0;
        if !valid(prompt_tps) || !valid(decode_tps) || decode_tps == 0.0 {
            tracing::warn!("ignoring invalid speed sample for {model_id}/{quant}: {prompt_tps} / {decode_tps}");
            return;
        }
        let e = self
            .models
            .entry(speed_key(model_id, quant))
            .or_insert(SpeedSample { prompt_tps: 0.0, decode_tps: 0.0, samples: 0 });
        let n = e.samples as f32;
        e.prompt_tps = (e.prompt_tps * n + prompt_tps) / (n + 1.0);
        e.decode_tps = (e.decode_tps * n + decode_tps) / (n + 1.0);
        e.samples = e.samples.saturating_add(1);
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct FeedbackData {
    /// Keyed by "model_id/task".
    #[serde(default)]
    pub tallies: BTreeMap<String, Tally>,
    #[serde(default)]
    pub speeds: SpeedTable,
}

#[derive(Debug, Clone)]
pub struct FeedbackStore {
    path: PathBuf,
    pub data: FeedbackData,
}

/// `path` with `.suffix` appended to the file name ("feedback.json.corrupt").
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s: OsString = path.as_os_str().to_owned();
    s.push(".");
    s.push(suffix);
    PathBuf::from(s)
}

impl FeedbackStore {
    /// Load from disk; a missing or corrupt file starts empty (corrupt files are
    /// moved aside to `*.corrupt`).
    pub fn load(path: &Path) -> FeedbackStore {
        let data = match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<FeedbackData>(&bytes) {
                Ok(d) => d,
                Err(e) => {
                    let aside = with_suffix(path, "corrupt");
                    tracing::warn!("feedback file {} is corrupt ({e}); moving it to {}", path.display(), aside.display());
                    if let Err(e) = std::fs::rename(path, &aside) {
                        tracing::warn!("could not move corrupt feedback file aside: {e}");
                    }
                    FeedbackData::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => FeedbackData::default(),
            Err(e) => {
                tracing::warn!("could not read feedback file {}: {e}", path.display());
                FeedbackData::default()
            }
        };
        FeedbackStore { path: path.to_path_buf(), data }
    }

    /// Where this store is saved.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Write atomically (temp file + rename).
    pub fn save(&self) -> anyhow::Result<()> {
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let json = serde_json::to_vec_pretty(&self.data)?;
        let tmp = with_suffix(&self.path, &format!("tmp{}", std::process::id()));
        let written = (|| -> std::io::Result<()> {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
            std::fs::rename(&tmp, &self.path)
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("saving feedback to {}", self.path.display()));
        }
        Ok(())
    }

    pub fn record(&mut self, model_id: &str, task: TaskKind, signal: Signal) {
        let t = self.data.tallies.entry(tally_key(model_id, task)).or_default();
        match signal {
            Signal::ThumbsUp => t.ups = t.ups.saturating_add(1),
            Signal::ThumbsDown => t.downs = t.downs.saturating_add(1),
            Signal::Retry => t.retries = t.retries.saturating_add(1),
        }
    }

    pub fn tally(&self, model_id: &str, task: TaskKind) -> Tally {
        self.data.tallies.get(&tally_key(model_id, task)).copied().unwrap_or_default()
    }

    /// Score multiplier in [0.7, 1.3]: Beta-prior posterior mean of "good" versus
    /// the prior, so a few votes move it a little and many votes move it more.
    /// Exactly 1.0 with no feedback.
    pub fn adjustment(&self, model_id: &str, task: TaskKind) -> f32 {
        let t = self.tally(model_id, task);
        let good = t.ups as f32;
        let bad = t.downs as f32 + RETRY_WEIGHT * t.retries as f32;
        if good + bad == 0.0 {
            return 1.0;
        }
        let mean = (good + PRIOR) / (good + bad + 2.0 * PRIOR);
        (1.0 + (mean - 0.5) * ADJUST_GAIN).clamp(ADJUST_MIN, ADJUST_MAX)
    }
}
