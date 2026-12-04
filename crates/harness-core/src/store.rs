//! Model files on disk: find what is installed, download what is missing.
//! Downloads resume (HTTP Range on a `.part` file), check free disk space first,
//! verify size (and sha256 when the catalog has one) and finish with an atomic
//! rename.
//!
//! Note: Ollama's blobs are not reused. Its GGUF variants can fail to load in
//! llama.cpp (verified: Ollama's qwen3.5:9b fails with "rope.dimension_sections
//! has wrong array length").

use crate::catalog::{Catalog, ModelEntry, ModelFile};
use futures_util::StreamExt;
use reqwest::{StatusCode, header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::SeekFrom;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufWriter};
use tokio_util::sync::CancellationToken;

/// Keep at least this much disk free after a download.
pub const DISK_RESERVE_BYTES: u64 = 2_000_000_000;

/// How often `download` reports progress.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// Weight of the newest sample in the smoothed download speed (0-1).
const SPEED_SMOOTHING: f64 = 0.3;
/// Write buffer for downloads and read buffer for hashing a resumed `.part`.
const IO_BUF: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallSource {
    /// Our own models folder.
    Harness,
    /// LM Studio's models folder (`~/.lmstudio/models`).
    LmStudio,
    /// Hugging Face hub cache (`~/.cache/huggingface/hub`).
    HfCache,
    /// Version 1's models folder, read only (`paths::shared_models_dir`).
    Version1,
    /// A file the user added from their own folder (shown as "Your file"). Used
    /// where it is; never copied, never deleted by this app.
    Custom,
}

impl InstallSource {
    /// Who owns a copy that is not ours, in plain words; None for our own.
    pub fn owner_label(self) -> Option<&'static str> {
        match self {
            InstallSource::Harness => None,
            InstallSource::LmStudio => Some("LM Studio"),
            InstallSource::HfCache => Some("the Hugging Face cache"),
            InstallSource::Version1 => Some("Local AI Harness 1"),
            InstallSource::Custom => Some("Your file"),
        }
    }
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
    /// LM Studio model folders, laid out as `<root>/<publisher>/<repo>/<file>`.
    lmstudio_roots: Vec<PathBuf>,
    /// Hugging Face hub cache, laid out as `<hub>/models--<org>--<repo>/snapshots/<rev>/<file>`.
    hf_hub: Option<PathBuf>,
    /// Another app's models folder (version 1's), laid out like `root`. Only
    /// read: downloads and removes never touch it.
    shared_root: Option<PathBuf>,
}

impl ModelStore {
    pub fn new(root: PathBuf) -> ModelStore {
        let home = dirs::home_dir();
        let lmstudio_roots = home
            .iter()
            .flat_map(|h| {
                [h.join(".lmstudio").join("models"), h.join(".cache").join("lm-studio").join("models")]
            })
            .collect();
        ModelStore {
            root,
            base_url: "https://huggingface.co".into(),
            scan_external: true,
            lmstudio_roots,
            hf_hub: default_hf_hub(home.as_deref()),
            shared_root: None,
        }
    }

    /// Also read model files from `shared` (version 1's models folder), never
    /// writing or deleting there. Ignored when it is our own root.
    pub fn with_shared_root(mut self, shared: Option<PathBuf>) -> ModelStore {
        self.shared_root = shared.filter(|s| *s != self.root);
        self
    }

    pub fn with_base_url(mut self, base_url: &str) -> ModelStore {
        self.base_url = base_url.trim_end_matches('/').to_string();
        self
    }

    pub fn without_external(mut self) -> ModelStore {
        self.scan_external = false;
        self
    }

    /// Look for LM Studio models in `lmstudio` (each laid out as
    /// `<publisher>/<repo>/<file>`) and for the Hugging Face hub cache at `hf_hub`
    /// instead of the default locations. Tests point these at temp dirs.
    pub fn with_external_roots(mut self, lmstudio: Vec<PathBuf>, hf_hub: PathBuf) -> ModelStore {
        self.lmstudio_roots = lmstudio;
        self.hf_hub = Some(hf_hub);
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
        catalog
            .models
            .iter()
            .flat_map(|entry| entry.files.iter().filter_map(move |f| self.find(entry, &f.quant)))
            .collect()
    }

    /// Local copy of this model at this quant, with its projector when present.
    pub fn find(&self, entry: &ModelEntry, quant: &str) -> Option<InstalledModel> {
        let file = entry.file(quant)?;
        let (path, source) = self
            .locations(entry, file)
            .into_iter()
            .find(|(p, _)| has_size(p, file.size_bytes))?;
        let mmproj_path = entry.mmproj.as_ref().and_then(|mp| {
            // Beside the weights first, then anywhere a projector may live.
            let beside = Path::new(&mp.hf_file)
                .file_name()
                .and_then(|name| path.parent().map(|dir| dir.join(name)));
            beside
                .into_iter()
                .chain(self.locations(entry, mp).into_iter().map(|(p, _)| p))
                .find(|p| has_size(p, mp.size_bytes))
        });
        Some(InstalledModel {
            model_id: entry.id.clone(),
            quant: file.quant.clone(),
            path,
            mmproj_path,
            source,
        })
    }

    /// Error if `needed_bytes` would leave less than `DISK_RESERVE_BYTES` free.
    pub fn check_disk(&self, needed_bytes: u64) -> Result<(), StoreError> {
        let free = free_space(&self.root)?;
        if needed_bytes.saturating_add(DISK_RESERVE_BYTES) > free {
            return Err(StoreError::DiskFull { needed: needed_bytes, free, reserve: DISK_RESERVE_BYTES });
        }
        Ok(())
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
        if file.local_path.is_some() {
            return Err(StoreError::Verify("this model is a file you added from your own folder, so there is nothing to download".to_string()));
        }
        // Catalog data comes from the network: never let it write outside the root.
        if !is_plain_name(&entry.id) {
            return Err(StoreError::Verify(format!("unsafe model id {:?}", entry.id)));
        }
        let mut files = vec![file];
        if with_mmproj && let Some(mp) = &entry.mmproj {
            files.push(mp);
        }
        if let Some(bad) = files.iter().find(|f| !is_safe_relative(&f.hf_file)) {
            return Err(StoreError::Verify(format!("unsafe file name {:?}", bad.hf_file)));
        }

        let remaining = files
            .iter()
            .fold(0u64, |sum, f| sum.saturating_add(self.remaining_bytes(entry, f)));
        self.check_disk(remaining)?;

        let client = reqwest::Client::builder()
            .user_agent(concat!("local-ai-harness/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(http_error)?;

        let path = self.fetch(&client, entry, file, progress, &cancel).await?;
        let mmproj_path = match &entry.mmproj {
            Some(mp) if with_mmproj => Some(self.fetch(&client, entry, mp, progress, &cancel).await?),
            Some(mp) => Some(self.path_for(entry, mp)).filter(|p| has_size(p, mp.size_bytes)),
            None => None,
        };
        Ok(InstalledModel {
            model_id: entry.id.clone(),
            quant: file.quant.clone(),
            path,
            mmproj_path,
            source: InstallSource::Harness,
        })
    }

    /// Delete our own copy of a model (never touches version 1's, LM Studio or
    /// HF cache files).
    pub fn remove(&self, entry: &ModelEntry) -> std::io::Result<()> {
        if !is_plain_name(&entry.id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("unsafe model id {:?}", entry.id),
            ));
        }
        match std::fs::remove_dir_all(self.root.join(&entry.id)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    /// Every place this file may already be, in order of preference.
    fn locations(&self, entry: &ModelEntry, file: &ModelFile) -> Vec<(PathBuf, InstallSource)> {
        // A file the user added is exactly where they put it, and nowhere else.
        if let Some(path) = &file.local_path {
            return vec![(PathBuf::from(path), InstallSource::Custom)];
        }
        let mut out = vec![(self.path_for(entry, file), InstallSource::Harness)];
        if let Some(shared) = &self.shared_root {
            out.push((shared.join(&entry.id).join(&file.hf_file), InstallSource::Version1));
        }
        if !self.scan_external {
            return out;
        }
        for root in &self.lmstudio_roots {
            // The file's own repo first, then any repo holding a file with the same name.
            out.push((root.join(&file.hf_repo).join(&file.hf_file), InstallSource::LmStudio));
            for publisher in subdirs(root) {
                for repo in subdirs(&publisher) {
                    out.push((repo.join(&file.hf_file), InstallSource::LmStudio));
                }
            }
        }
        if let Some(hub) = &self.hf_hub {
            let own = hub.join(format!("models--{}", file.hf_repo.replace('/', "--")));
            let others = subdirs(hub).into_iter().filter(|d| {
                *d != own && d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("models--"))
            });
            for repo in std::iter::once(own.clone()).chain(others) {
                for snapshot in subdirs(&repo.join("snapshots")) {
                    out.push((snapshot.join(&file.hf_file), InstallSource::HfCache));
                }
            }
        }
        out
    }

    /// Bytes still to fetch for this file into our folder.
    fn remaining_bytes(&self, entry: &ModelEntry, file: &ModelFile) -> u64 {
        let final_path = self.path_for(entry, file);
        if has_size(&final_path, file.size_bytes) {
            return 0;
        }
        let have = file_len(&part_path(&final_path)).filter(|&n| n <= file.size_bytes).unwrap_or(0);
        file.size_bytes - have
    }

    /// Download one file into `<root>/<id>/<hf_file>` via its `.part`.
    async fn fetch(
        &self,
        client: &reqwest::Client,
        entry: &ModelEntry,
        file: &ModelFile,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<PathBuf, StoreError> {
        let final_path = self.path_for(entry, file);
        if has_size(&final_path, file.size_bytes) {
            return Ok(final_path);
        }
        if let Some(dir) = final_path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let part = part_path(&final_path);
        let url = self.url_for(file);
        let total = file.size_bytes;
        // The `.part` must be our own plain file: resuming into a link planted
        // in its place would write model bytes into whatever it points at.
        if tokio::fs::symlink_metadata(&part).await.is_ok_and(|m| !m.is_file()) {
            tokio::fs::remove_file(&part).await?;
        }

        let mut restarted = false;
        let (resp, start) = loop {
            let mut have = file_len(&part).unwrap_or(0);
            if have > total {
                remove_if_exists(&part).await?;
                have = 0;
            }
            let mut req = client.get(&url);
            if have > 0 {
                req = req.header(header::RANGE, format!("bytes={have}-"));
            }
            let resp = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(StoreError::Cancelled),
                r = req.send() => r.map_err(http_error)?,
            };
            let status = resp.status();
            match status {
                // Full body: the server ignored the range (or there was none). Start from zero.
                StatusCode::OK => {
                    if let Some(len) = resp.content_length()
                        && len != total
                    {
                        return Err(StoreError::Verify(format!(
                            "server has {len} bytes for {}, catalog says {total}",
                            file.hf_file
                        )));
                    }
                    break (resp, 0);
                }
                StatusCode::PARTIAL_CONTENT => {
                    let (from, size) = resp
                        .headers()
                        .get(header::CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok())
                        .and_then(parse_content_range)
                        .ok_or_else(|| StoreError::Http(format!("206 without a valid Content-Range from {url}")))?;
                    if let Some(size) = size
                        && size != total
                    {
                        return Err(StoreError::Verify(format!(
                            "server has {size} bytes for {}, catalog says {total}",
                            file.hf_file
                        )));
                    }
                    if from == have {
                        break (resp, have);
                    }
                }
                // Nothing left to send: the `.part` is already complete.
                StatusCode::RANGE_NOT_SATISFIABLE if have == total => {
                    drop(resp);
                    let mut hasher = file.sha256.as_ref().map(|_| Sha256::new());
                    if let Some(h) = hasher.as_mut() {
                        hash_prefix(&part, have, h, cancel).await?;
                    }
                    return finish(&part, &final_path, file, hasher).await;
                }
                StatusCode::RANGE_NOT_SATISFIABLE => {}
                s => return Err(StoreError::Http(format!("HTTP {s} for {url}"))),
            }
            // The server cannot continue from our offset: start this file over, once.
            if restarted {
                return Err(StoreError::Http(format!("server would not resume {url} (HTTP {status})")));
            }
            restarted = true;
            drop(resp);
            remove_if_exists(&part).await?;
        };

        // When resuming, the sha256 has to cover the bytes already on disk first.
        let mut hasher = file.sha256.as_ref().map(|_| Sha256::new());
        if start > 0
            && let Some(h) = hasher.as_mut()
        {
            hash_prefix(&part, start, h, cancel).await?;
        }

        let mut options = tokio::fs::OpenOptions::new();
        options.create(true).write(true).truncate(false);
        // Never follow a link that appeared since the check above.
        #[cfg(unix)]
        options.custom_flags(libc::O_NOFOLLOW);
        let mut out = options.open(&part).await?;
        // Drops anything past `start`; a 200 restart truncates to zero.
        out.set_len(start).await?;
        out.seek(SeekFrom::Start(start)).await?;
        let mut out = BufWriter::with_capacity(IO_BUF, out);

        let mut meter = Meter::new(progress, &entry.id, &file.hf_file, total, start);
        meter.emit(start);
        let mut stream = std::pin::pin!(resp.bytes_stream());
        let streamed: Result<u64, StoreError> = async {
            let mut have = start;
            loop {
                let next = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(StoreError::Cancelled),
                    next = stream.next() => next,
                };
                let Some(chunk) = next else { return Ok(have) };
                let chunk = chunk.map_err(|e| {
                    StoreError::Http(format!(
                        "connection lost after {have} of {total} bytes ({}), partial file kept for resume",
                        error_chain(&e)
                    ))
                })?;
                if have + chunk.len() as u64 > total {
                    return Err(StoreError::Verify(format!(
                        "server sent more than the {total} bytes expected for {}",
                        file.hf_file
                    )));
                }
                out.write_all(&chunk).await?;
                if let Some(h) = hasher.as_mut() {
                    h.update(&chunk);
                }
                have += chunk.len() as u64;
                meter.update(have);
            }
        }
        .await;

        // Keep every byte received so far in the `.part`, whatever happened.
        let flushed = out.flush().await;
        let have = match streamed {
            Ok(have) => have,
            Err(e @ StoreError::Verify(_)) => {
                drop(out);
                remove_if_exists(&part).await?;
                return Err(e);
            }
            Err(e) => return Err(e),
        };
        flushed?;
        if have < total {
            return Err(StoreError::Http(format!(
                "connection closed after {have} of {total} bytes, partial file kept for resume"
            )));
        }
        out.into_inner().sync_all().await?;
        meter.emit(have);
        finish(&part, &final_path, file, hasher).await
    }
}

/// `$HF_HUB_CACHE`, else `$HF_HOME/hub`, else `~/.cache/huggingface/hub`.
fn default_hf_hub(home: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HF_HUB_CACHE") {
        return Some(PathBuf::from(p));
    }
    if let Some(p) = std::env::var_os("HF_HOME") {
        return Some(PathBuf::from(p).join("hub"));
    }
    home.map(|h| h.join(".cache").join("huggingface").join("hub"))
}

/// Size of a file (symlinks followed), `None` when missing or not a file.
fn file_len(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// True when `path` is a file of exactly `size` bytes.
fn has_size(path: &Path, size: u64) -> bool {
    file_len(path) == Some(size)
}

/// Directories inside `dir` (symlinks followed), sorted; empty when unreadable.
fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    out.sort();
    out
}

/// `<file>.part` beside the final file.
fn part_path(final_path: &Path) -> PathBuf {
    let mut name = final_path.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

/// A relative path made only of normal parts (no `..`, root or drive).
fn is_safe_relative(p: &str) -> bool {
    !p.is_empty() && Path::new(p).components().all(|c| matches!(c, Component::Normal(_)))
}

/// A single safe path segment, usable as a folder name under the root.
fn is_plain_name(s: &str) -> bool {
    is_safe_relative(s) && Path::new(s).components().count() == 1
}

async fn remove_if_exists(path: &Path) -> std::io::Result<()> {
    match tokio::fs::remove_file(path).await {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `bytes <start>-<end>/<total>` to `(start, total)`; total is `None` for `*`.
fn parse_content_range(v: &str) -> Option<(u64, Option<u64>)> {
    let rest = v.trim().strip_prefix("bytes")?.trim_start();
    let (range, total) = rest.split_once('/')?;
    let (start, _end) = range.split_once('-')?;
    Some((start.trim().parse().ok()?, total.trim().parse().ok()))
}

/// Feed the first `len` bytes of `path` into `hasher`.
async fn hash_prefix(
    path: &Path,
    len: u64,
    hasher: &mut Sha256,
    cancel: &CancellationToken,
) -> Result<(), StoreError> {
    let mut reader = tokio::fs::File::open(path).await?.take(len);
    let mut buf = vec![0u8; IO_BUF];
    loop {
        if cancel.is_cancelled() {
            return Err(StoreError::Cancelled);
        }
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        hasher.update(&buf[..n]);
    }
}

/// Check size and sha256 of a finished `.part`, then rename it into place.
/// A `.part` that fails the check is deleted so the next try starts clean.
async fn finish(
    part: &Path,
    final_path: &Path,
    file: &ModelFile,
    hasher: Option<Sha256>,
) -> Result<PathBuf, StoreError> {
    let len = tokio::fs::metadata(part).await?.len();
    if len != file.size_bytes {
        remove_if_exists(part).await?;
        return Err(StoreError::Verify(format!(
            "{} is {len} bytes, expected {}",
            file.hf_file, file.size_bytes
        )));
    }
    if let (Some(expected), Some(h)) = (&file.sha256, hasher) {
        let got = hex::encode(h.finalize());
        if !got.eq_ignore_ascii_case(expected.trim()) {
            remove_if_exists(part).await?;
            return Err(StoreError::Verify(format!(
                "sha256 mismatch for {}: expected {expected}, got {got}",
                file.hf_file
            )));
        }
    }
    tokio::fs::rename(part, final_path).await?;
    Ok(final_path.to_path_buf())
}

fn http_error(e: reqwest::Error) -> StoreError {
    StoreError::Http(error_chain(&e))
}

/// An error and all its sources, joined with ": ".
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        s.push_str(": ");
        s.push_str(&cause.to_string());
        source = cause.source();
    }
    s
}

/// Rate-limited progress reports with a smoothed speed.
struct Meter<'a> {
    progress: &'a (dyn Fn(DownloadProgress) + Send + Sync),
    model_id: &'a str,
    file: &'a str,
    total: u64,
    last_at: Instant,
    last_bytes: u64,
    bytes_per_sec: f64,
}

impl<'a> Meter<'a> {
    fn new(
        progress: &'a (dyn Fn(DownloadProgress) + Send + Sync),
        model_id: &'a str,
        file: &'a str,
        total: u64,
        start: u64,
    ) -> Meter<'a> {
        Meter { progress, model_id, file, total, last_at: Instant::now(), last_bytes: start, bytes_per_sec: 0.0 }
    }

    /// Report if at least `PROGRESS_INTERVAL` has passed since the last sample.
    fn update(&mut self, bytes: u64) {
        let elapsed = self.last_at.elapsed();
        if elapsed < PROGRESS_INTERVAL {
            return;
        }
        let now = bytes.saturating_sub(self.last_bytes) as f64 / elapsed.as_secs_f64();
        self.bytes_per_sec = if self.bytes_per_sec == 0.0 {
            now
        } else {
            SPEED_SMOOTHING * now + (1.0 - SPEED_SMOOTHING) * self.bytes_per_sec
        };
        self.last_at = Instant::now();
        self.last_bytes = bytes;
        self.emit(bytes);
    }

    /// Report now, keeping the current speed estimate.
    fn emit(&self, bytes: u64) {
        (self.progress)(DownloadProgress {
            model_id: self.model_id.to_string(),
            file: self.file.to_string(),
            downloaded_bytes: bytes,
            total_bytes: self.total,
            bytes_per_sec: self.bytes_per_sec,
        });
    }
}

/// The path itself or its closest existing ancestor (the root may not exist yet).
fn existing_ancestor(path: &Path) -> PathBuf {
    let abs = if path.is_relative() {
        std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    abs.ancestors()
        .find(|p| p.exists())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Bytes available to an unprivileged user on the filesystem holding `path`.
#[cfg(unix)]
fn free_space(path: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let dir = existing_ancestor(path);
    let c_path = std::ffi::CString::new(dir.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    // SAFETY: an all-zero `statvfs` is a valid value for this plain C struct.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is NUL-terminated and `st` is a valid out-pointer for the call.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut st) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

/// Bytes available on the disk whose mount point holds `path`.
#[cfg(not(unix))]
fn free_space(path: &Path) -> std::io::Result<u64> {
    let dir = existing_ancestor(path);
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|d| dir.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| d.available_space())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no disk holds the models folder"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range_parsing() {
        assert_eq!(parse_content_range("bytes 100-999/1000"), Some((100, Some(1000))));
        assert_eq!(parse_content_range("bytes 0-0/*"), Some((0, None)));
        assert_eq!(parse_content_range("bytes */1000"), None);
        assert_eq!(parse_content_range("items 1-2/3"), None);
    }

    #[test]
    fn path_safety() {
        assert!(is_safe_relative("Qwen3.5-2B-Q4_K_M.gguf"));
        assert!(is_safe_relative("Q4_K_M/model-00001-of-00002.gguf"));
        assert!(!is_safe_relative("../escape.gguf"));
        assert!(!is_safe_relative("/etc/passwd"));
        assert!(!is_safe_relative(""));
        assert!(is_plain_name("qwen3.5-2b"));
        assert!(!is_plain_name("a/b"));
        assert!(!is_plain_name(".."));
    }

    #[test]
    fn part_file_sits_beside_the_final_file() {
        assert_eq!(part_path(Path::new("/m/x/model.gguf")), PathBuf::from("/m/x/model.gguf.part"));
    }

    #[test]
    fn ancestor_of_missing_root_exists() {
        let dir = std::env::temp_dir().join("lah-store-missing").join("a").join("b");
        let found = existing_ancestor(&dir);
        assert!(found.exists());
        assert!(dir.starts_with(&found));
    }
}
