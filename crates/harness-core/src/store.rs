//! Model files on disk: find what is installed, download what is missing.
//! Downloads resume (HTTP Range on a `.part` file), check free disk space first,
//! verify size (and sha256 when the catalog has one) and finish with an atomic
//! rename.
//!
//! Note: Ollama's blobs are not reused. Its GGUF variants can fail to load in
//! llama.cpp (verified: Ollama's qwen3.5:9b fails with "rope.dimension_sections
//! has wrong array length").

use crate::catalog::{Catalog, ModelEntry, ModelFile};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;

/// Keep at least this much disk free after a download.
pub const DISK_RESERVE_BYTES: u64 = 2_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallSource {
    /// Our own models folder.
    Harness,
    /// LM Studio's models folder (`~/.lmstudio/models`).
    LmStudio,
    /// Hugging Face hub cache (`~/.cache/huggingface/hub`).
    HfCache,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalledModel {
    pub model_id: String,
    pub quant: String,
    pub path: PathBuf,
    pub mmproj_path: Option<PathBuf>,
    pub source: InstallSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub model_id: String,
    pub file: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub bytes_per_sec: f64,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not enough disk space: need {needed} bytes, {free} free (keeping {reserve} spare)")]
    DiskFull { needed: u64, free: u64, reserve: u64 },
    #[error("download cancelled")]
    Cancelled,
    #[error("download failed: {0}")]
    Http(String),
    #[error("file check failed: {0}")]
    Verify(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub struct ModelStore {
    root: PathBuf,
    /// "https://huggingface.co" by default; tests point it at a local server.
    base_url: String,
    /// Also look in LM Studio and the Hugging Face cache.
    scan_external: bool,
}

impl ModelStore {
    pub fn new(root: PathBuf) -> ModelStore {
        ModelStore { root, base_url: "https://huggingface.co".into(), scan_external: true }
    }

    pub fn with_base_url(mut self, base_url: &str) -> ModelStore {
        self.base_url = base_url.trim_end_matches('/').to_string();
        self
    }

    pub fn without_external(mut self) -> ModelStore {
        self.scan_external = false;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/<model-id>/<hf_file>`.
    pub fn path_for(&self, entry: &ModelEntry, file: &ModelFile) -> PathBuf {
        self.root.join(&entry.id).join(&file.hf_file)
    }

    /// `<base_url>/<repo>/resolve/main/<file>`.
    pub fn url_for(&self, file: &ModelFile) -> String {
        format!("{}/{}/resolve/main/{}", self.base_url, file.hf_repo, file.hf_file)
    }

    /// Every catalog model with a complete local file (size matches), any quant.
    pub fn installed(&self, catalog: &Catalog) -> Vec<InstalledModel> {
        let _ = (catalog, self.scan_external);
        todo!("ModelStore::installed")
    }

    /// Local copy of this model at this quant, with its projector when present.
    pub fn find(&self, entry: &ModelEntry, quant: &str) -> Option<InstalledModel> {
        let _ = (entry, quant);
        todo!("ModelStore::find")
    }

    /// Error if `needed_bytes` would leave less than `DISK_RESERVE_BYTES` free.
    pub fn check_disk(&self, needed_bytes: u64) -> Result<(), StoreError> {
        let _ = needed_bytes;
        todo!("ModelStore::check_disk")
    }

    /// Download the weights (and the projector if `with_mmproj`), resuming any
    /// `.part` file. Checks disk first for the remaining bytes. Reports progress
    /// about every 250 ms. Honors `cancel` between chunks (keeps the `.part`).
    pub async fn download(
        &self,
        entry: &ModelEntry,
        file: &ModelFile,
        with_mmproj: bool,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
        cancel: CancellationToken,
    ) -> Result<InstalledModel, StoreError> {
        let _ = (entry, file, with_mmproj, progress, cancel, &self.base_url);
        todo!("ModelStore::download")
    }

    /// Delete our own copy of a model (never touches LM Studio or HF cache files).
    pub fn remove(&self, entry: &ModelEntry) -> std::io::Result<()> {
        let _ = entry;
        todo!("ModelStore::remove")
    }
}
