//! Part B: model catalog. A hosted data file (refreshed weekly, no app update
//! needed) listing every model the app may download: file sizes per quant, KV
//! cache cost, strengths, license and quality scores. A copy is embedded in the
//! binary as the offline fallback.

use crate::task::TaskKind;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Embedded fallback, built from `catalog/catalog.json` at the workspace root.
pub const EMBEDDED_JSON: &str = include_str!("../../../catalog/catalog.json");

/// Default hosted location. Overridable with the `LAH_CATALOG_URL` env var.
pub const DEFAULT_CATALOG_URL: &str =
    "https://raw.githubusercontent.com/local-ai-harness/catalog/main/catalog.json";

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Chat,
    Code,
    Vision,
    ToolUse,
    Reasoning,
    LongContext,
    Multilingual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Can lead an agent team (plans, merges).
    Lead,
    /// Small fast model suited to helper agents on big machines.
    Helper,
    /// Request-sorting model for picker step 2 (e.g. Arch-Router).
    Router,
}

/// Quality scores, 0-100, normalised across the catalog. 0 means "cannot".
/// `tool_use` comes from the Berkeley Function Calling Leaderboard where known.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Quality {
    pub general: f32,
    pub coding: f32,
    pub tool_use: f32,
    pub reasoning: f32,
    pub vision: f32,
    pub long_context: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct License {
    /// SPDX id when one exists ("Apache-2.0", "MIT"), else a vendor name ("gemma", "llama3.1").
    pub id: String,
    pub name: String,
    pub url: String,
    /// False when the license restricts some commercial use (shown before download).
    pub commercial_use: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// One downloadable GGUF file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelFile {
    /// "Q4_K_M", "Q8_0", "F16" ...
    pub quant: String,
    /// Effective bits per weight, e.g. 4.8 for Q4_K_M.
    pub bits: f32,
    /// Exact file size in bytes (from the Hugging Face API).
    pub size_bytes: u64,
    pub hf_repo: String,
    pub hf_file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// KV-cache cost. Total for one sequence of `ctx` tokens (f16 cache):
/// `bytes_per_token * ctx + swa_bytes_per_token * min(ctx, swa_window) + state_bytes_per_seq`.
/// Full-attention layers go in `bytes_per_token`; sliding-window layers (Gemma)
/// in `swa_*`; fixed recurrent state of hybrid models (Qwen 3.5 DeltaNet) in
/// `state_bytes_per_seq`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct KvSpec {
    pub bytes_per_token: u64,
    #[serde(default)]
    pub swa_bytes_per_token: u64,
    #[serde(default)]
    pub swa_window: u32,
    #[serde(default)]
    pub state_bytes_per_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelEntry {
    /// Stable id, also the folder name under `models/`: "qwen3.5-9b".
    pub id: String,
    pub name: String,
    pub family: String,
    pub vendor: String,
    /// Total parameters, billions.
    pub params_b: f32,
    /// Active parameters per token for mixture-of-experts models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_params_b: Option<f32>,
    /// Longest context the model supports, tokens.
    pub context_max: u32,
    pub kv: KvSpec,
    pub capabilities: Vec<Capability>,
    pub quality: Quality,
    pub license: License,
    /// Weight files; `files[0]` is the default (Q4_K_M unless noted).
    pub files: Vec<ModelFile>,
    /// Vision projector, required for image input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mmproj: Option<ModelFile>,
    #[serde(default)]
    pub roles: Vec<Role>,
    /// Part of the hand-picked set the app offers (10-15 models).
    #[serde(default)]
    pub curated: bool,
    /// Supports a thinking mode toggled via `chat_template_kwargs.enable_thinking`.
    #[serde(default)]
    pub thinking_toggle: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released: Option<String>,
    /// Where the numbers came from (URLs).
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub schema_version: u32,
    /// ISO date of the last refresh.
    pub updated: String,
    pub models: Vec<ModelEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshOutcome {
    Updated { updated: String, models: usize },
    NotModified,
}

impl ModelEntry {
    pub fn default_file(&self) -> &ModelFile {
        &self.files[0]
    }

    pub fn file(&self, quant: &str) -> Option<&ModelFile> {
        self.files.iter().find(|f| f.quant.eq_ignore_ascii_case(quant))
    }

    pub fn has(&self, cap: Capability) -> bool {
        self.capabilities.contains(&cap)
    }

    pub fn has_role(&self, role: Role) -> bool {
        self.roles.contains(&role)
    }

    /// Params that run per token (active params for MoE), billions.
    pub fn compute_params_b(&self) -> f32 {
        self.active_params_b.unwrap_or(self.params_b)
    }

    /// Quality for a task kind, 0-100. 0 when the model cannot do the task at all
    /// (e.g. Vision without a projector).
    pub fn quality_for(&self, task: TaskKind) -> f32 {
        let _ = task;
        todo!("catalog::quality_for")
    }
}

impl Catalog {
    /// Parse and validate (schema version, unique ids, non-empty files, sizes > 0).
    pub fn from_json(json: &str) -> anyhow::Result<Catalog> {
        let _ = json;
        todo!("Catalog::from_json")
    }

    pub fn embedded() -> Catalog {
        Catalog::from_json(EMBEDDED_JSON).expect("embedded catalog must be valid")
    }

    /// Cached hosted copy if present, valid and newer than the embedded one; else embedded.
    pub fn load(cache_path: &Path) -> Catalog {
        let _ = cache_path;
        todo!("Catalog::load")
    }

    /// Fetch the hosted catalog; on success write it to `cache_path`.
    /// Uses If-None-Match with the ETag stored beside the cache file.
    pub async fn refresh(url: &str, cache_path: &Path) -> anyhow::Result<RefreshOutcome> {
        let _ = (url, cache_path);
        todo!("Catalog::refresh")
    }

    pub fn get(&self, id: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn curated(&self) -> impl Iterator<Item = &ModelEntry> {
        self.models.iter().filter(|m| m.curated)
    }
}
