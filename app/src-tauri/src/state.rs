//! Shared app state: the Harness (behind a tokio RwLock so saving settings can
//! swap in a re-opened one), settings, running streams and permission questions.

use crate::files::{self, Conversations};
use crate::gate::Permissions;
use harness_core::agents::mcp::McpServerConfig;
use harness_core::harness::{Harness, HarnessConfig, RouterChoice};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

/// User settings, stored at `<data_dir>/settings.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Allow lead + helper teams for splittable tasks.
    pub agents_enabled: bool,
    /// Who classifies unclear requests.
    pub router: RouterChoice,
    /// Folders agent tools may read (and, with permission, write).
    pub workspace_roots: Vec<PathBuf>,
    pub mcp_servers: Vec<McpServerConfig>,
    /// UI only: show the model's reasoning text.
    pub show_reasoning: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let cfg = HarnessConfig::default();
        Settings {
            agents_enabled: cfg.agents_enabled,
            router: cfg.router,
            workspace_roots: cfg.workspace_roots,
            mcp_servers: cfg.mcp_servers,
            show_reasoning: false,
        }
    }
}

impl Settings {
    /// Saved settings, or the defaults when the file is missing or unreadable.
    pub fn load(path: &Path) -> Settings {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                tracing::warn!(path = %path.display(), "settings are unreadable, using defaults: {e}");
                Settings::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(e) => {
                tracing::warn!(path = %path.display(), "settings could not be read, using defaults: {e}");
                Settings::default()
            }
        }
    }

    /// The harness configuration these settings give for `data_dir`.
    pub fn harness_config(&self, data_dir: &Path) -> HarnessConfig {
        HarnessConfig {
            data_dir: data_dir.to_path_buf(),
            agents_enabled: self.agents_enabled,
            router: self.router,
            workspace_roots: self.workspace_roots.clone(),
            mcp_servers: self.mcp_servers.clone(),
            ..HarnessConfig::default()
        }
    }

    /// Plain-language problems that would make the harness misbehave.
    pub fn validate(&self) -> anyhow::Result<()> {
        let mut names = HashSet::new();
        for s in &self.mcp_servers {
            if s.name.trim().is_empty() {
                anyhow::bail!("every MCP server needs a name");
            }
            if s.command.trim().is_empty() {
                anyhow::bail!("MCP server {:?} needs a command", s.name);
            }
            if !names.insert(s.name.as_str()) {
                anyhow::bail!("two MCP servers are named {:?}", s.name);
            }
        }
        for root in &self.workspace_roots {
            if !root.is_absolute() {
                anyhow::bail!("workspace folder {} must be a full path", root.display());
            }
        }
        Ok(())
    }
}

/// Where the harness is in its life.
enum Slot {
    /// Not opened yet (commands wait on the lock while it opens).
    Opening,
    Ready(Arc<Harness>),
    Failed(String),
}

/// What a running stream does, so saving settings can stop message streams
/// (which hold engines) and leave downloads running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Message,
    Download,
}

struct Stream {
    token: CancellationToken,
    kind: StreamKind,
}

pub struct AppState {
    pub data_dir: PathBuf,
    pub conversations: Conversations,
    pub permissions: Arc<Permissions>,
    harness: Arc<RwLock<Slot>>,
    settings: Mutex<Settings>,
    /// Serializes `apply_settings`, so two saves never open two harnesses at once.
    reopening: tokio::sync::Mutex<()>,
    streams: Mutex<HashMap<String, Stream>>,
    /// Models whose last `NeedsDownload` came from a message with images: their
    /// download also fetches the vision projector.
    vision_wanted: Mutex<HashSet<String>>,
    shut_down: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AppState {
    pub fn new(data_dir: PathBuf) -> AppState {
        if let Err(e) = std::fs::create_dir_all(&data_dir) {
            tracing::warn!(path = %data_dir.display(), "creating the data folder: {e}");
        }
        let settings = Settings::load(&data_dir.join("settings.json"));
        AppState {
            conversations: Conversations::new(data_dir.join("conversations")),
            data_dir,
            permissions: Arc::new(Permissions::default()),
            harness: Arc::new(RwLock::new(Slot::Opening)),
            settings: Mutex::new(settings),
            reopening: tokio::sync::Mutex::new(()),
            streams: Mutex::new(HashMap::new()),
            vision_wanted: Mutex::new(HashSet::new()),
            shut_down: AtomicBool::new(false),
        }
    }

    /// Open the harness in the background. Commands that need it wait until
    /// it is open (the write lock is taken before this returns).
    pub fn start_open(&self) {
        let mut guard = self.harness.clone().try_write_owned().expect("the harness lock is free at startup");
        let cfg = self.settings().harness_config(&self.data_dir);
        tauri::async_runtime::spawn(async move {
            *guard = match Harness::open(cfg).await {
                Ok(h) => {
                    let llama_server = h.status().await.llama_server;
                    tracing::info!(?llama_server, "harness ready");
                    Slot::Ready(Arc::new(h))
                }
                Err(e) => {
                    tracing::error!("opening the harness: {e:#}");
                    Slot::Failed(format!("the harness could not start: {e:#}"))
                }
            };
        });
    }

    /// The current harness, waiting while it opens.
    pub async fn harness(&self) -> Result<Arc<Harness>, String> {
        match &*self.harness.read().await {
            Slot::Ready(h) => Ok(h.clone()),
            Slot::Failed(e) => Err(e.clone()),
            Slot::Opening => Err("the harness is still starting".to_string()),
        }
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    /// Save settings and, when they change the harness configuration, re-open
    /// the harness with it: running messages are cancelled, the new harness is
    /// swapped in and the old one is shut down (its engines stop).
    pub async fn apply_settings(&self, new: Settings) -> anyhow::Result<()> {
        new.validate()?;
        let _one_at_a_time = self.reopening.lock().await;
        let old = self.settings();
        let cfg = new.harness_config(&self.data_dir);
        let reopen = old.harness_config(&self.data_dir) != cfg;
        let fresh = if reopen { Some(Arc::new(Harness::open(cfg).await?)) } else { None };
        files::write_json(&self.data_dir.join("settings.json"), &new)?;
        *lock(&self.settings) = new;
        let Some(fresh) = fresh else {
            return Ok(());
        };
        self.cancel_streams(Some(StreamKind::Message));
        let previous = std::mem::replace(&mut *self.harness.write().await, Slot::Ready(fresh));
        if let Slot::Ready(previous) = previous {
            previous.shutdown().await;
        }
        tracing::info!("settings saved; harness re-opened");
        Ok(())
    }

    /// Register a stream. Ids must be `[A-Za-z0-9_-]{1,64}` and not in use.
    pub fn open_stream(&self, id: &str, kind: StreamKind) -> Result<CancellationToken, String> {
        if !files::valid_id(id) {
            return Err(format!("invalid stream id {id:?}: use 1-64 letters, digits, '_' or '-'"));
        }
        if self.shut_down.load(Ordering::SeqCst) {
            return Err("the app is quitting".to_string());
        }
        let mut streams = lock(&self.streams);
        if streams.contains_key(id) {
            return Err(format!("stream {id:?} is already running"));
        }
        let token = CancellationToken::new();
        streams.insert(id.to_string(), Stream { token: token.clone(), kind });
        Ok(token)
    }

    pub fn close_stream(&self, id: &str) {
        lock(&self.streams).remove(id);
    }

    /// Cancel one stream. Unknown ids (already finished) are ignored.
    pub fn cancel_stream(&self, id: &str) {
        if let Some(s) = lock(&self.streams).get(id) {
            s.token.cancel();
        }
    }

    /// Cancel every stream of `kind` (every stream when None).
    fn cancel_streams(&self, kind: Option<StreamKind>) {
        for s in lock(&self.streams).values() {
            if kind.is_none_or(|k| k == s.kind) {
                s.token.cancel();
            }
        }
    }

    pub fn note_vision_wanted(&self, model_id: &str) {
        lock(&self.vision_wanted).insert(model_id.to_string());
    }

    /// Whether the last suggestion to download `model_id` was for an image.
    pub fn take_vision_wanted(&self, model_id: &str) -> bool {
        lock(&self.vision_wanted).remove(model_id)
    }

    /// Stop everything before the app exits: cancel streams, then stop the
    /// engines and MCP servers. Runs once; later calls return at once.
    pub async fn shutdown(&self) {
        if self.shut_down.swap(true, Ordering::SeqCst) {
            return;
        }
        self.cancel_streams(None);
        if let Slot::Ready(h) = &*self.harness.read().await {
            h.shutdown().await;
        }
        tracing::info!("harness shut down");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_serialize_as_the_ui_expects() {
        let s = Settings::default();
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "agents_enabled": true,
                "router": "loaded_model",
                "workspace_roots": [],
                "mcp_servers": [],
                "show_reasoning": false
            })
        );
        let back: Settings = serde_json::from_value(serde_json::json!({
            "router": "off",
            "workspace_roots": ["/Users/me/notes"],
            "mcp_servers": [{"name": "fs", "command": "npx", "args": ["x"], "env": {"A": "1"}}]
        }))
        .unwrap();
        assert_eq!(back.router, RouterChoice::Off);
        assert!(back.agents_enabled, "missing fields take defaults");
        assert_eq!(back.mcp_servers[0].env["A"], "1");
    }

    #[test]
    fn settings_load_falls_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::write(&path, b"{oops").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::write(&path, br#"{"show_reasoning": true}"#).unwrap();
        assert!(Settings::load(&path).show_reasoning);
    }

    #[test]
    fn show_reasoning_alone_does_not_change_the_harness_config() {
        let dir = Path::new("/tmp/lah");
        let a = Settings::default();
        let b = Settings { show_reasoning: true, ..Settings::default() };
        assert_eq!(a.harness_config(dir), b.harness_config(dir));
        let c = Settings { agents_enabled: false, ..Settings::default() };
        assert_ne!(a.harness_config(dir), c.harness_config(dir));
    }

    #[test]
    fn invalid_settings_are_refused() {
        let server = |name: &str, command: &str| McpServerConfig {
            name: name.into(),
            command: command.into(),
            args: vec![],
            env: Default::default(),
        };
        let bad = [
            Settings { mcp_servers: vec![server("", "npx")], ..Settings::default() },
            Settings { mcp_servers: vec![server("a", " ")], ..Settings::default() },
            Settings { mcp_servers: vec![server("a", "x"), server("a", "y")], ..Settings::default() },
            Settings { workspace_roots: vec![PathBuf::from("relative/dir")], ..Settings::default() },
        ];
        for s in bad {
            assert!(s.validate().is_err(), "{s:?}");
        }
        assert!(Settings::default().validate().is_ok());
    }

    #[test]
    fn streams_need_valid_unique_ids() {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::new(dir.path().to_path_buf());
        assert!(st.open_stream("../x", StreamKind::Message).is_err());
        let t = st.open_stream("s-1", StreamKind::Message).unwrap();
        assert!(st.open_stream("s-1", StreamKind::Message).is_err());
        let d = st.open_stream("d-1", StreamKind::Download).unwrap();
        st.cancel_streams(Some(StreamKind::Message));
        assert!(t.is_cancelled() && !d.is_cancelled());
        st.close_stream("s-1");
        assert!(st.open_stream("s-1", StreamKind::Message).is_ok());
    }
}
