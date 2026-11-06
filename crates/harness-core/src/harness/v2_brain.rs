//! Version 2 facade: brain scan and brain dials (steering vectors).

use super::{EventSink, Harness};
use crate::controls::Dial;
use crate::xray::BrainScan;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// What to scan: a message and (optionally) the answer so far, on one model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrainTarget {
    pub model_id: String,
    /// The user's message (rendered with the chat template before scanning).
    pub message: String,
    /// The answer text so far; the scan looks at what comes after it.
    #[serde(default)]
    pub answer_so_far: String,
    /// Token positions to lens (None = the last one).
    #[serde(default)]
    pub positions: Option<Vec<usize>>,
    #[serde(default = "default_top_k")]
    pub top_k: u32,
    /// Brain dials to apply during the scan (dial id, strength).
    #[serde(default)]
    pub dials: Vec<(String, f32)>,
}

fn default_top_k() -> u32 {
    5
}

/// A new brain dial, before it is built.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialDraft {
    pub name: String,
    pub description: String,
    pub positive: Vec<String>,
    pub negative: Vec<String>,
    pub model_id: String,
}

impl Harness {
    /// Scan the model's layers for a message. Stops the main engine first when
    /// both would not fit in memory (the X-ray says so). Emits BrainProgress.
    pub async fn brain_scan(&self, target: BrainTarget, events: EventSink) -> anyhow::Result<BrainScan> {
        let _ = (target, events);
        todo!("Harness::brain_scan")
    }

    /// Build a dial from examples, save its vector under `<data>/dials/`, add it
    /// to the controls (logged as a change) and return it. Emits BrainProgress.
    pub async fn build_dial(&self, draft: DialDraft, events: EventSink) -> anyhow::Result<Dial> {
        let _ = (draft, events);
        todo!("Harness::build_dial")
    }

    /// Delete a dial and its vector file (logged as a change); assistants that
    /// used it drop it.
    pub fn delete_dial(&self, dial_id: &str) -> anyhow::Result<()> {
        let _ = dial_id;
        todo!("Harness::delete_dial")
    }

    /// Absolute path of a dial's vector file (inside `<data>/dials/`).
    pub fn dial_path(&self, dial: &Dial) -> PathBuf {
        self.cfg.data_dir.join(&dial.file)
    }
}
