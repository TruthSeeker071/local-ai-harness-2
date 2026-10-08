//! The facade the CLI and the app both drive: scan, decide, download, load the
//! engine, answer (solo or with an agent team), learn from feedback.
//!
//! Per message: classify (rules, then the router when unsure) -> pick among
//! installed models -> plan solo or team -> ensure the engine (reusing the loaded
//! model when it is nearly as good, to avoid a reload) -> stream the answer ->
//! record measured speed. When no installed model can do the task, emit
//! `NeedsDownload` instead of choosing for the user silently.

use crate::agents::mcp::McpServerConfig;
use crate::agents::{AgentEvent, PermissionGate, PermissionRequest, TeamPlan};
use crate::catalog::{Catalog, License, RefreshOutcome};
use crate::engine::MsgRole;
use crate::feedback::{Signal, SpeedSample};
use crate::hardware::HardwareSnapshot;
use crate::picker::{Classification, Pick, UserRequest};
use crate::store::{DownloadProgress, InstalledModel};
use crate::task::TaskKind;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Picker step 2 options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouterChoice {
    /// Rules only.
    Off,
    /// The already-loaded main model classifies unclear requests with
    /// schema-forced output. No extra memory, no extra license.
    LoadedModel,
    /// Katanemo Arch-Router 1.5B on its own engine. Its license requires a
    /// separate commercial license from DigitalOcean for commercial use.
    ArchRouter,
    /// Apple's on-device Foundation Model via the Swift helper (needs Apple
    /// Intelligence enabled).
    AppleFoundation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessConfig {
    pub data_dir: PathBuf,
    /// None: `engine::find_llama_server()`.
    pub llama_server: Option<PathBuf>,
    /// Hardware profile to simulate instead of scanning (CLI `--sim`).
    pub simulate: Option<String>,
    /// None: `LAH_CATALOG_URL` or `catalog::DEFAULT_CATALOG_URL`.
    pub catalog_url: Option<String>,
    pub curated_only: bool,
    pub router: RouterChoice,
    /// Rule confidence below this consults the router.
    pub router_threshold: f32,
    /// Allow lead + helper teams for splittable tasks.
    pub agents_enabled: bool,
    /// Folders agent tools may read (and, with permission, write).
    pub workspace_roots: Vec<PathBuf>,
    pub mcp_servers: Vec<McpServerConfig>,
}

impl Default for HarnessConfig {
    fn default() -> Self {
        HarnessConfig {
            data_dir: crate::paths::app_data_dir(),
            llama_server: None,
            simulate: None,
            catalog_url: None,
            curated_only: true,
            router: RouterChoice::LoadedModel,
            router_threshold: 0.6,
            agents_enabled: true,
            workspace_roots: Vec::new(),
            mcp_servers: Vec::new(),
        }
    }
}

/// Everything decided before the engine runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub hardware: HardwareSnapshot,
    pub classification: Classification,
    pub pick: Pick,
    pub team: TeamPlan,
    /// The loaded model was kept although another scored slightly higher.
    pub kept_loaded: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub role: MsgRole,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileInput {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageInput {
    pub name: String,
    pub mime: String,
    #[serde(with = "serde_bytes_base64")]
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RespondRequest {
    /// Earlier turns, oldest first (text only).
    pub history: Vec<Turn>,
    pub text: String,
    #[serde(default)]
    pub files: Vec<FileInput>,
    #[serde(default)]
    pub images: Vec<ImageInput>,
    /// Download a better model automatically when one is needed (CLI `--yes`).
    /// When false and nothing installed can do the task, `NeedsDownload` is emitted.
    #[serde(default)]
    pub allow_download: bool,
    /// Never form a team for this message.
    #[serde(default)]
    pub force_solo: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub text: String,
    pub model_id: String,
    pub model_name: String,
    pub task: TaskKind,
    pub team: bool,
    pub prompt_tps: Option<f32>,
    pub decode_tps: Option<f32>,
    pub completion_tokens: u32,
    pub secs: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub hardware: HardwareSnapshot,
    /// Model ids with a usable local file.
    pub installed: Vec<String>,
    /// What first launch sets up on this machine.
    pub default_model: Option<Pick>,
    /// True when no installed curated model can chat (first launch).
    pub setup_needed: bool,
    /// Model loaded in the main engine, if any.
    pub loaded_model: Option<String>,
    pub llama_server: Option<PathBuf>,
    pub catalog_updated: String,
}

/// Progress and results, in order. Serialized for the app as
/// `{"type": "...", ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HarnessEvent {
    Decided { decision: Box<Decision> },
    NeedsDownload { model_id: String, name: String, bytes: u64, license: License, reason: String },
    Download { progress: DownloadProgress },
    EngineLoading { model_id: String, context: u32, slots: u32 },
    EngineReady { model_id: String, secs: f32 },
    Delta { text: String },
    Reasoning { text: String },
    Agent { event: AgentEvent },
    Permission { request_id: u64, request: PermissionRequest },
    Done { reply: Reply },
    Error { message: String },
}

pub type EventSink = Arc<dyn Fn(HarnessEvent) + Send + Sync>;

pub struct Harness {
    cfg: HarnessConfig,
    // catalog (RwLock), store, engine manager, feedback (Mutex), tools, router
}

impl Harness {
    /// Load catalog (cache or embedded), feedback, tools and MCP servers; find
    /// llama-server. Does not start the engine.
    pub async fn open(cfg: HarnessConfig) -> anyhow::Result<Harness> {
        let _ = cfg;
        todo!("Harness::open")
    }

    pub fn config(&self) -> &HarnessConfig {
        &self.cfg
    }

    /// Fresh scan (or the simulated profile).
    pub fn hardware(&self) -> HardwareSnapshot {
        todo!("Harness::hardware")
    }

    pub fn catalog(&self) -> Catalog {
        todo!("Harness::catalog")
    }

    pub fn installed(&self) -> Vec<InstalledModel> {
        todo!("Harness::installed")
    }

    pub async fn status(&self) -> Status {
        todo!("Harness::status")
    }

    /// Classify and pick without running anything.
    pub async fn decide(&self, req: &UserRequest, allow_download: bool) -> anyhow::Result<Decision> {
        let _ = (req, allow_download);
        todo!("Harness::decide")
    }

    /// First launch: download the default model for this machine if missing.
    pub async fn setup_default(&self, events: EventSink, cancel: CancellationToken) -> anyhow::Result<InstalledModel> {
        let _ = (events, cancel);
        todo!("Harness::setup_default")
    }

    /// Download one catalog model (weights, plus projector when `with_mmproj`).
    pub async fn download(
        &self,
        model_id: &str,
        with_mmproj: bool,
        events: EventSink,
        cancel: CancellationToken,
    ) -> anyhow::Result<InstalledModel> {
        let _ = (model_id, with_mmproj, events, cancel);
        todo!("Harness::download")
    }

    /// Answer one message: decide, maybe download a projector, ensure the
    /// engine, then stream (solo) or run the team. Ends with `Done` or `Error`.
    pub async fn respond(
        &self,
        req: RespondRequest,
        gate: Arc<dyn PermissionGate>,
        events: EventSink,
        cancel: CancellationToken,
    ) -> anyhow::Result<Reply> {
        let _ = (req, gate, events, cancel);
        todo!("Harness::respond")
    }

    pub fn record_feedback(&self, model_id: &str, task: TaskKind, signal: Signal) -> anyhow::Result<()> {
        let _ = (model_id, task, signal);
        todo!("Harness::record_feedback")
    }

    /// Short fixed benchmark on a model (default: the default model), stored in
    /// the speed table.
    pub async fn speed_test(&self, model_id: Option<&str>, events: EventSink) -> anyhow::Result<SpeedSample> {
        let _ = (model_id, events);
        todo!("Harness::speed_test")
    }

    pub async fn refresh_catalog(&self) -> anyhow::Result<RefreshOutcome> {
        todo!("Harness::refresh_catalog")
    }

    /// Stop every engine and MCP server.
    pub async fn shutdown(&self) {
        todo!("Harness::shutdown")
    }
}

/// Image bytes travel as base64 strings in JSON (Tauri IPC).
mod serde_bytes_base64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD.decode(s).map_err(serde::de::Error::custom)
    }
}
