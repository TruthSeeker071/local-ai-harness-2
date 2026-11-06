//! Brain scan and brain dials: a Rust wrapper around the native `lah-brain`
//! tool (native/lah-brain, built on libllama), which runs the model itself
//! and reads its internal layer outputs (`l_out-N`).
//!
//! - `scan`: for chosen positions in a text, how much each layer changed the
//!   model's internal state ("activity"), and the "logit lens": the words the
//!   model would predict if it stopped at that layer (each layer's output passed
//!   through the final norm and the output matrix).
//! - `build_dial`: a steering vector from examples ("more like these, less like
//!   those"): per layer, the mean layer output over the positive texts minus the
//!   mean over the negative texts, saved as a llama.cpp control vector file that
//!   llama-server loads with `--control-vector-scaled FILE:STRENGTH`.
//!
//! Honest scope (shown in the UI): activity is how much a layer rewrote the
//! numbers, not "thinking"; the logit lens is a well-known approximation that
//! is rough in early layers; steering pushes the model's internal state in a
//! direction learned from your examples and can also change other things.
//!
//! The tool speaks JSON on stdout; it is spawned per job with a timeout, never
//! while the same model would not fit beside the running engine (the caller
//! stops the engine first when memory is short).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Longest a scan or dial build may run.
pub const BRAIN_TIMEOUT: Duration = Duration::from_secs(300);
/// Most positions one scan may lens (each costs one pass through the output matrix per layer).
pub const MAX_LENS_POSITIONS: usize = 4;
/// Most example texts per side for a dial build.
pub const MAX_DIAL_EXAMPLES: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanRequest {
    pub model_path: PathBuf,
    /// Exact text to run (usually the rendered chat template plus the answer so far).
    pub text: String,
    /// Token positions to lens (None = the last token). Indices into the tokenized text.
    #[serde(default)]
    pub positions: Option<Vec<usize>>,
    /// Words per layer in the lens.
    pub top_k: u32,
    /// GPU layers for the scan run (-1 = all).
    #[serde(default = "all_layers")]
    pub gpu_layers: i32,
    /// Optional brain dials to apply during the scan (file, strength), to see their effect inside.
    #[serde(default)]
    pub dials: Vec<(PathBuf, f32)>,
}

fn all_layers() -> i32 {
    -1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LensGuess {
    pub text: String,
    pub prob: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LensLayer {
    /// 0-based layer index.
    pub layer: u32,
    pub top: Vec<LensGuess>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LensPosition {
    pub token_index: usize,
    /// The token at that position.
    pub token: String,
    /// What the model actually predicts next at the final layer (same as the last LensLayer).
    pub layers: Vec<LensLayer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrainScan {
    pub n_layers: u32,
    pub n_embd: u32,
    /// Token pieces of the scanned text.
    pub tokens: Vec<String>,
    /// activity[layer][token]: how much that layer changed that token's state,
    /// as |l_out(L) - l_out(L-1)| / |l_out(L-1)| (layer 0 against the input
    /// embedding), clipped to 0..=1 for display. Only for the last 64 tokens.
    pub activity: Vec<Vec<f32>>,
    /// Index of the first token `activity` covers.
    pub activity_from: usize,
    pub lens: Vec<LensPosition>,
    pub secs: f32,
    /// Plain caveats to show with the result.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialBuildRequest {
    pub model_path: PathBuf,
    pub positive: Vec<String>,
    pub negative: Vec<String>,
    /// Where to write the control vector GGUF.
    pub out_path: PathBuf,
    #[serde(default = "all_layers")]
    pub gpu_layers: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialBuild {
    pub n_layers: u32,
    /// Size of the difference per layer (where the concept lives most strongly).
    pub layer_strength: Vec<f32>,
    /// Suggested layers to apply it to (inclusive).
    pub layer_start: u32,
    pub layer_end: u32,
    /// A strength that gives a clear but sane effect on this model.
    pub recommended_strength: f32,
    pub secs: f32,
    pub notes: Vec<String>,
}

/// `LAH_BRAIN` env var, then `lah-brain` (or `lah-brain-<triple>`) next to the
/// current executable, then PATH.
pub fn find_brain_tool() -> Option<PathBuf> {
    todo!("xray::find_brain_tool")
}

/// Run `lah-brain scan` with the request as JSON on stdin; parse its JSON.
/// Errors carry the tool's last stderr lines in plain words.
pub async fn scan(tool: &Path, req: &ScanRequest) -> anyhow::Result<BrainScan> {
    let _ = (tool, req);
    todo!("xray::scan")
}

/// Run `lah-brain steer`; validates example counts (1..=MAX_DIAL_EXAMPLES per
/// side, non-empty texts) first.
pub async fn build_dial(tool: &Path, req: &DialBuildRequest) -> anyhow::Result<DialBuild> {
    let _ = (tool, req);
    todo!("xray::build_dial")
}

/// llama-server arguments for applied dials: one `--control-vector-scaled
/// FILE:STRENGTH` per dial (strength 0 skipped) and one
/// `--control-vector-layer-range START END` covering the union of their ranges.
pub fn dial_args(dials: &[(PathBuf, f32, u32, u32)]) -> Vec<String> {
    let _ = dials;
    todo!("xray::dial_args")
}
