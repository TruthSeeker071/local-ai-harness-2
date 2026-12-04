//! Part B: model catalog. A hosted data file (refreshed weekly, no app update
//! needed) listing every model the app may download: file sizes per quant, KV
//! cache cost, strengths, license and quality scores. A copy is embedded in the
//! binary as the offline fallback.

use crate::task::TaskKind;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// Embedded fallback, built from `catalog/catalog.json` at the workspace root.
pub const EMBEDDED_JSON: &str = include_str!("../../../catalog/catalog.json");

/// Default hosted location. Overridable with the `LAH_CATALOG_URL` env var.
pub const DEFAULT_CATALOG_URL: &str =
    "https://raw.githubusercontent.com/local-ai-harness/catalog/main/catalog.json";

pub const SCHEMA_VERSION: u32 = 1;

/// Largest hosted catalog `refresh` accepts (the real one is about 50 KB).
pub const MAX_CATALOG_BYTES: usize = 4 * 1024 * 1024;
/// Largest model file a catalog may list (4 TiB).
const MAX_FILE_BYTES: u64 = 1 << 42;
/// KV cost per token above this is not believable (real models: under 1 MB).
/// With `MAX_CONTEXT` it keeps the memory math far from u64 overflow.
const MAX_KV_BYTES_PER_TOKEN: u64 = 1 << 30;
/// Fixed recurrent state per sequence above this is not believable.
const MAX_STATE_BYTES: u64 = 1 << 40;
/// Longest context a catalog may claim, tokens.
const MAX_CONTEXT: u32 = 1 << 24;
/// Most parameters a catalog may claim, billions.
const MAX_PARAMS_B: f32 = 100_000.0;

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
    /// A model the user added from a file on this Mac: the absolute path of the
    /// file, used where it is. The store looks only there, never downloads it
    /// and never deletes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
}

/// KV-cache cost. Total for one sequence of `ctx` tokens (f16 cache), with `ctx`
/// padded to 256 cells as llama.cpp does:
/// `bytes_per_token * ctx + swa_bytes_per_token * pad256(min(ctx, swa_window + 512)) + state_bytes_per_seq`
/// (see `memory::kv_bytes`).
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
    /// Router-only models (Arch-Router) score 0 for every task: they sort requests
    /// and are never picked to answer one. Research weighs tool use, reasoning and
    /// general knowledge: `0.4 * tool_use + 0.3 * reasoning + 0.3 * general`.
    pub fn quality_for(&self, task: TaskKind) -> f32 {
        if self.is_router_only() {
            return 0.0;
        }
        let q = &self.quality;
        match task {
            TaskKind::Chat => q.general,
            TaskKind::Code => q.coding,
            TaskKind::Vision => {
                if self.has(Capability::Vision) && self.mmproj.is_some() {
                    q.vision
                } else {
                    0.0
                }
            }
            TaskKind::LongDocument => q.long_context,
            TaskKind::Reasoning => q.reasoning,
            TaskKind::Research => 0.4 * q.tool_use + 0.3 * q.reasoning + 0.3 * q.general,
        }
    }

    /// True when the model's only role is `Router`.
    pub fn is_router_only(&self) -> bool {
        self.has_role(Role::Router) && self.roles.iter().all(|r| *r == Role::Router)
    }
}

impl Catalog {
    /// Parse and validate (schema version, unique plain ids, non-empty files,
    /// believable sizes and KV numbers, Hugging Face repo and file names that
    /// cannot leave the models folder, sha256 format, an https license link). The hosted
    /// copy comes from the network, so it is checked like any outside data.
    /// Every problem found is reported in one error.
    pub fn from_json(json: &str) -> anyhow::Result<Catalog> {
        let catalog: Catalog = serde_json::from_str(json)
            .map_err(|e| anyhow::anyhow!("catalog is not valid JSON for schema {SCHEMA_VERSION}: {e}"))?;
        let problems = catalog.problems();
        if problems.is_empty() {
            Ok(catalog)
        } else {
            anyhow::bail!("invalid catalog ({} problems): {}", problems.len(), problems.join("; "))
        }
    }

    /// Everything wrong with this catalog; empty when it is valid.
    fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.schema_version != SCHEMA_VERSION {
            out.push(format!(
                "schema_version is {}, expected {SCHEMA_VERSION}",
                self.schema_version
            ));
        }
        if !is_iso_date(&self.updated) {
            out.push(format!("updated \"{}\" is not a YYYY-MM-DD date", self.updated));
        }
        if self.models.is_empty() {
            out.push("no models".to_string());
        }
        let mut seen = HashSet::new();
        for m in &self.models {
            if m.id.trim().is_empty() {
                out.push("a model has an empty id".to_string());
            } else if !seen.insert(m.id.as_str()) {
                out.push(format!("duplicate id {}", m.id));
            } else if !is_plain_segment(&m.id) {
                out.push(format!("id {:?} is not a plain name (letters, digits, '.', '_', '-')", m.id));
            }
            // Ids starting with "my-" belong to the models the user added.
            if crate::custom::is_custom_id(&m.id) {
                out.push(format!("id {:?} is reserved for models you add yourself", m.id));
            }
            if m.files.is_empty() {
                out.push(format!("{}: no weight files", m.id));
            }
            for f in m.files.iter().chain(m.mmproj.as_ref()) {
                // Only a model the user added runs a file from their own folder.
                if f.local_path.is_some() {
                    out.push(format!("{}: {} has a local_path, which only models you add may have", m.id, f.hf_file));
                }
                if f.size_bytes == 0 {
                    out.push(format!("{}: {} has size 0", m.id, f.hf_file));
                } else if f.size_bytes > MAX_FILE_BYTES {
                    out.push(format!("{}: {} has an unbelievable size {}", m.id, f.hf_file, f.size_bytes));
                }
                let mut repo = f.hf_repo.split('/');
                if !(repo.clone().count() == 2 && repo.all(is_plain_segment)) {
                    out.push(format!("{}: hf_repo {:?} is not \"owner/name\"", m.id, f.hf_repo));
                }
                if !f.hf_file.split('/').all(is_plain_segment) {
                    out.push(format!("{}: hf_file {:?} is not a plain relative path", m.id, f.hf_file));
                }
                if let Some(sha) = &f.sha256
                    && !(sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    out.push(format!("{}: {} sha256 is not 64 hex digits", m.id, f.hf_file));
                }
                if !(f.bits.is_finite() && f.bits > 0.0 && f.bits <= 64.0) {
                    out.push(format!("{}: {} bits {} is outside 0-64", m.id, f.hf_file, f.bits));
                }
            }
            if m.context_max == 0 {
                out.push(format!("{}: context_max is 0", m.id));
            } else if m.context_max > MAX_CONTEXT {
                out.push(format!("{}: context_max {} is over {MAX_CONTEXT}", m.id, m.context_max));
            }
            let kv = &m.kv;
            if kv.bytes_per_token.max(kv.swa_bytes_per_token) > MAX_KV_BYTES_PER_TOKEN
                || kv.state_bytes_per_seq > MAX_STATE_BYTES
            {
                out.push(format!("{}: kv sizes are not believable", m.id));
            }
            for (name, v) in [("params_b", Some(m.params_b)), ("active_params_b", m.active_params_b)] {
                if let Some(v) = v
                    && !(v.is_finite() && v > 0.0 && v <= MAX_PARAMS_B)
                {
                    out.push(format!("{}: {name} {v} is outside 0-{MAX_PARAMS_B}", m.id));
                }
            }
            // Shown as a link before download; `sources` are notes, not links.
            if !is_https_url(&m.license.url) {
                out.push(format!("{}: license url {:?} is not an https URL", m.id, m.license.url));
            }
            let q = &m.quality;
            for (name, v) in [
                ("general", q.general),
                ("coding", q.coding),
                ("tool_use", q.tool_use),
                ("reasoning", q.reasoning),
                ("vision", q.vision),
                ("long_context", q.long_context),
            ] {
                if !(0.0..=100.0).contains(&v) {
                    out.push(format!("{}: quality.{name} {v} is outside 0-100", m.id));
                }
            }
        }
        out
    }

    pub fn embedded() -> Catalog {
        Catalog::from_json(EMBEDDED_JSON).expect("embedded catalog must be valid")
    }

    /// Cached hosted copy if present, valid and newer than the embedded one; else embedded.
    pub fn load(cache_path: &Path) -> Catalog {
        let embedded = Catalog::embedded();
        let json = match std::fs::read_to_string(cache_path) {
            Ok(json) => json,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("cannot read cached catalog {}: {e}", cache_path.display());
                }
                return embedded;
            }
        };
        match Catalog::from_json(&json) {
            // Validated dates are YYYY-MM-DD, so string order is date order.
            Ok(cached) if cached.updated > embedded.updated => cached,
            Ok(_) => embedded,
            Err(e) => {
                tracing::warn!("ignoring cached catalog {}: {e:#}", cache_path.display());
                embedded
            }
        }
    }

    /// Fetch the hosted catalog; on success write it to `cache_path`.
    /// Uses If-None-Match with the ETag stored beside the cache file.
    /// The download is validated before it replaces the cache, and the cache is
    /// written atomically (temp file, then rename).
    pub async fn refresh(url: &str, cache_path: &Path) -> anyhow::Result<RefreshOutcome> {
        use anyhow::Context;
        use reqwest::header::{ETAG, IF_NONE_MATCH};

        let etag_path = cache_path.with_extension("etag");
        // Only send the ETag when the cache it belongs to still exists.
        let etag = if cache_path.exists() {
            std::fs::read_to_string(&etag_path)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        } else {
            None
        };

        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .context("building HTTP client")?;
        let mut req = client.get(url);
        if let Some(tag) = &etag {
            req = req.header(IF_NONE_MATCH, tag.as_str());
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("fetching catalog from {url}"))?;
        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(RefreshOutcome::NotModified);
        }
        if !resp.status().is_success() {
            anyhow::bail!("fetching catalog from {url}: HTTP {}", resp.status());
        }
        let new_etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let too_big = || anyhow::anyhow!("catalog from {url} is larger than {MAX_CATALOG_BYTES} bytes");
        if resp.content_length().is_some_and(|n| n > MAX_CATALOG_BYTES as u64) {
            return Err(too_big());
        }
        let mut resp = resp;
        let mut body = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .with_context(|| format!("reading catalog body from {url}"))?
        {
            if body.len() + chunk.len() > MAX_CATALOG_BYTES {
                return Err(too_big());
            }
            body.extend_from_slice(&chunk);
        }
        let body = String::from_utf8(body).with_context(|| format!("catalog from {url} is not UTF-8"))?;
        let catalog = Catalog::from_json(&body).with_context(|| format!("catalog from {url} rejected"))?;

        write_atomic(cache_path, body.as_bytes())?;
        match new_etag {
            Some(tag) => write_atomic(&etag_path, tag.as_bytes())?,
            None => match std::fs::remove_file(&etag_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("removing stale {}", etag_path.display())),
            },
        }
        Ok(RefreshOutcome::Updated {
            updated: catalog.updated,
            models: catalog.models.len(),
        })
    }

    /// Hosted catalog URL: `LAH_CATALOG_URL` when set, else [`DEFAULT_CATALOG_URL`].
    pub fn hosted_url() -> String {
        std::env::var("LAH_CATALOG_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_CATALOG_URL.to_string())
    }

    pub fn get(&self, id: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn curated(&self) -> impl Iterator<Item = &ModelEntry> {
        self.models.iter().filter(|m| m.curated)
    }
}

/// A file or folder name: ASCII letters, digits, '.', '_', '-' or '+', not
/// starting with '.', so it can never be "..", hidden, absolute, or carry a
/// URL escape like "%2e%2e".
fn is_plain_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with('.')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
}

/// An absolute https URL with a host (no `javascript:` or `file:` links in the UI).
fn is_https_url(s: &str) -> bool {
    url::Url::parse(s).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| !h.is_empty()))
}

/// `YYYY-MM-DD` with plausible month and day.
fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| {
        b[r.clone()]
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| s[r].parse::<u32>().ok())
            .flatten()
    };
    matches!(
        (digits(0..4), digits(5..7), digits(8..10)),
        (Some(_), Some(1..=12), Some(1..=31))
    )
}

/// Write `bytes` to `path` via a temp file in the same directory and a rename,
/// so readers never see a half-written file.
fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use anyhow::Context;
    use std::io::Write;

    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut tmp_name = path.file_name().context("cache path has no file name")?.to_os_string();
    tmp_name.push(format!(".tmp-{}", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("writing {}", path.display()));
    }
    Ok(())
}
