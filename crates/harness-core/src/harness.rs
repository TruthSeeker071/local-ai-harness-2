//! The facade the CLI and the app both drive: scan, decide, download, load the
//! engine, answer (solo or with an agent team), learn from feedback.
//!
//! Per message: classify (rules, then the router when unsure) -> pick among
//! installed models -> plan solo or team -> ensure the engine (reusing the loaded
//! model when it is nearly as good, to avoid a reload) -> stream the answer ->
//! record measured speed. When no installed model can do the task, emit
//! `NeedsDownload` instead of choosing for the user silently.

use crate::agents::mcp::{McpClient, McpServerConfig};
use crate::agents::orchestrator::Cancelled;
use crate::agents::{
    self, run_solo_agent_with_context, run_team, AgentEvent, PermissionDecision, PermissionGate, PermissionRequest, TeamMode,
    TeamPlan, TeamRuntime, ToolRegistry,
};
use crate::catalog::{Catalog, License, ModelEntry, ModelFile, RefreshOutcome, Role};
use crate::engine::{
    self, ChatClient, ChatMessage, ChatOptions, ChatResult, Delta, EngineManager, EngineRole, EngineSpec,
    MsgRole,
};
use crate::feedback::{FeedbackStore, Signal, SpeedSample, SpeedTable};
use crate::hardware::{self, HardwareSnapshot};
use crate::memory::{self, Need};
use crate::picker::apple::AppleRouter;
use crate::picker::arch_router::{ArchRouter, ARCH_ROUTER_ID};
use crate::picker::router::LoadedModelRouter;
use crate::picker::{
    self, rules, Attachment, AttachmentKind, Candidate, Classification, Pick, PickContext, PickError, RouterModel,
    UserRequest,
};
use crate::store::{DownloadProgress, InstallSource, InstalledModel, ModelStore, StoreError};
use crate::task::TaskKind;
use anyhow::{anyhow, bail, Context};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

// Version 2 facade methods, split by owner so they can be built in parallel:
// controls, what-if, prompt and token X-ray, branching (v2_controls); brain
// scan and brain dials (v2_brain). Child modules see `Harness`'s private fields.
mod v2_brain;
mod v2_controls;
mod v2_models;

pub use v2_brain::{BrainTarget, DialDraft, SCAN_READS_THE_ANSWER_TEXT, SCAN_READS_THE_MESSAGE_ONLY};
pub use v2_controls::{BetterDownload, BranchRequest, WhatIf};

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
    /// Where this app's own model files live (downloads, removes). None:
    /// `<data_dir>/models`. The app and CLI pass `paths::models_dir()`.
    #[serde(default)]
    pub models_dir: Option<PathBuf>,
    /// A folder of model files that is only read, never written: version 1's
    /// (`paths::shared_models_dir()`).
    #[serde(default)]
    pub shared_models_dir: Option<PathBuf>,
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
    /// Where Hugging Face links are fetched from. None: https://huggingface.co.
    /// Tests point it at a local server.
    #[serde(default)]
    pub hf_base_url: Option<String>,
}

impl Default for HarnessConfig {
    fn default() -> Self {
        HarnessConfig {
            data_dir: crate::paths::app_data_dir(),
            models_dir: None,
            shared_models_dir: None,
            llama_server: None,
            simulate: None,
            catalog_url: None,
            curated_only: true,
            // Rules only: on the test split no router beat the rules on picks
            // within the latency budget (docs/EVAL.md). 0.6 is in the dev-tuned
            // range (0.55, 0.6] for the loaded 9B, for users who turn a router on.
            router: RouterChoice::Off,
            router_threshold: 0.6,
            agents_enabled: true,
            workspace_roots: Vec::new(),
            mcp_servers: Vec::new(),
            hf_base_url: None,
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
    /// Version 2: every model considered, with its factors and plain
    /// explanations; `chosen` marks the model that answers.
    #[serde(default)]
    pub scoreboard: crate::trace::Scoreboard,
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
    /// Treat this message as a splittable research task and form a team when
    /// the machine can afford one, even with agents turned off (CLI `team`).
    /// `force_solo` wins when both are set.
    #[serde(default)]
    pub force_team: bool,
    /// Version 2: answer as this assistant (None = `Controls::default_assistant`).
    #[serde(default)]
    pub assistant_id: Option<String>,
    /// Version 2: one-message overrides (compare lab, "try with these settings").
    #[serde(default)]
    pub overrides: Option<Overrides>,
    /// Version 2: files were attached or read earlier in this chat (an earlier
    /// `Reply::files_read`). Earlier answers may quote them, so a web fetch asks
    /// first when the user's "ask before going online" switch is on.
    #[serde(default)]
    pub files_read_earlier: bool,
    /// Version 2: a plain answer, no tool-using agent even for research-style
    /// messages (compare lab and dial test bench: only the setup differs).
    #[serde(default)]
    pub no_tools: bool,
}

/// Version 2: settings for one message only, on top of the saved controls.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Overrides {
    /// Use this installed model (skips auto-pick; the X-ray says so).
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub sampling: Option<crate::engine::sampling::SamplingParams>,
    /// Replace the assistant's brain dials for this message.
    #[serde(default)]
    pub dials: Option<Vec<crate::controls::DialSetting>>,
    #[serde(default)]
    pub priorities: Option<crate::controls::Priorities>,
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
    /// Most helper agents seen running at the same moment (0 without a team).
    #[serde(default)]
    pub max_concurrency: u32,
    /// Version 2: the X-ray of this answer (also emitted as `HarnessEvent::Trace`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<Box<crate::trace::Trace>>,
    /// Version 2: files were attached to this message, read by a tool for this
    /// answer, or earlier in the chat. Send it as `files_read_earlier` with the
    /// next messages of the same chat.
    #[serde(default)]
    pub files_read: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub hardware: HardwareSnapshot,
    /// Model ids with a usable local file.
    pub installed: Vec<String>,
    /// What first launch sets up on this machine.
    pub default_model: Option<Pick>,
    /// True when the default model for this machine (`picker::default_model`)
    /// is not installed, so first-launch setup should offer it. When no model
    /// fits this machine at all, true only when nothing is installed.
    pub setup_needed: bool,
    /// Model loaded in the main engine, if any.
    pub loaded_model: Option<String>,
    pub llama_server: Option<PathBuf>,
    pub catalog_updated: String,
}

/// Progress and results, in order. Serialized for the app as
/// `{"type": "...", ...}`.
///
/// `Permission` is emitted just before the permission gate is asked, so logs and
/// UIs can show the question; the answer always comes from the gate.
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
    /// Version 2: one X-ray step, as soon as it is known (the live "under the hood" timeline).
    Step { step: crate::trace::TraceStep },
    /// Version 2: confidence for the token just written (word-by-word X-ray, live).
    Token { token: crate::engine::sampling::TokenInfo },
    /// Version 2: the whole X-ray, just before `Done`.
    Trace { trace: Box<crate::trace::Trace> },
    /// Version 2: progress of a brain scan or dial build, in plain words.
    BrainProgress { message: String },
}

pub type EventSink = Arc<dyn Fn(HarnessEvent) + Send + Sync>;

/// Error `respond` returns when no installed model can handle the message and
/// downloads are off. The same details were emitted as
/// `HarnessEvent::NeedsDownload` (and no `Error` event was emitted).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeedsDownload {
    pub model_id: String,
    pub name: String,
    /// Bytes to download: the weights when missing, plus the vision projector
    /// when the request needs it and it is missing.
    pub bytes: u64,
    pub license: License,
    pub reason: String,
}

impl std::fmt::Display for NeedsDownload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} Download {} ({}, about {:.1} GB) to continue.",
            self.reason,
            self.name,
            self.model_id,
            self.bytes as f64 / 1e9
        )
    }
}

impl std::error::Error for NeedsDownload {}

/// The loaded model is kept when it scores at least this share of the best pick.
pub const KEEP_LOADED_SHARE: f32 = 0.92;
/// Reason added to a pick that kept the loaded model.
pub const KEPT_LOADED_REASON: &str = "kept the loaded model to avoid a reload";
/// Tool-use steps each agent may take before it must answer.
pub const AGENT_MAX_STEPS: u32 = 6;
/// Testing aid, not a user setting: names a catalog model id that replaces the
/// picker's first-launch default in `status` and `setup_default`, e.g.
/// `LAH_DEFAULT_MODEL=qwen3.5-2b` to smoke-test the app with a small model
/// already on disk instead of downloading this machine's real default.
/// Unknown ids are ignored with a warning.
pub const DEFAULT_MODEL_ENV: &str = "LAH_DEFAULT_MODEL";
/// Tokens a history turn costs beyond its text (role markers, separators).
const TURN_OVERHEAD_TOKENS: u32 = 8;
/// Least room kept for the answer in solo chat.
const MIN_ANSWER_ROOM: u32 = 1_024;
/// Extra answer room when the model thinks first.
const THINKING_ROOM: u32 = 4_096;
/// Earlier conversation passed to agents, at most this many tokens.
const AGENT_HISTORY_TOKENS: u32 = 2_048;
/// Fewer generated tokens than this make a noisy speed sample; not recorded.
const MIN_SPEED_SAMPLE_TOKENS: u32 = 16;
/// Speed test: context, output tokens and the repeated prompt paragraph.
const BENCH_CONTEXT: u32 = 4_096;
const BENCH_MAX_TOKENS: u32 = 128;
const BENCH_PARAGRAPH: &str = "The harbor town wakes before dawn. Fishing boats slip past the breakwater while the bakery on the corner fires its ovens, and the smell of bread drifts down to the docks where crates of ice wait for the first catch. By seven the market square fills with stalls: apples from the hill farms, wool from the valley, copper pots hammered in the old smithy. Children run between the carts and gulls circle above the fish stalls, waiting for scraps.";
const BENCH_REPEATS: usize = 5;

const NO_LLAMA_SERVER: &str = "llama-server was not found: install llama.cpp (brew install llama.cpp), set LAH_LLAMA_SERVER, or pass its path in the config";

/// File extensions treated as code attachments (others are text, PDFs are PDF).
const CODE_EXTENSIONS: &[&str] = &[
    "py", "rs", "ts", "tsx", "js", "jsx", "mjs", "go", "java", "kt", "swift", "c", "cc", "cpp", "h", "hpp", "cs", "rb",
    "php", "scala", "sh", "bash", "zsh", "sql", "lua", "dart", "zig", "vue", "svelte", "ipynb", "toml", "yaml", "yml",
];

/// Per-message overrides of the team decision.
#[derive(Debug, Clone, Copy, Default)]
struct Force {
    solo: bool,
    team: bool,
}

pub struct Harness {
    cfg: HarnessConfig,
    catalog_path: PathBuf,
    /// The built-in catalog; `catalog()` adds the user's own models to it.
    catalog: RwLock<Catalog>,
    /// Version 2: models the user added (a file or a Hugging Face link).
    custom: Mutex<crate::custom::CustomStore>,
    store: ModelStore,
    llama_server: Option<PathBuf>,
    engines: Arc<EngineManager>,
    feedback: Mutex<FeedbackStore>,
    tools: ToolRegistry,
    mcp: Vec<Arc<McpClient>>,
    router: Option<Box<dyn RouterModel>>,
    /// Ids for `HarnessEvent::Permission`.
    permission_ids: Arc<AtomicU64>,
    /// Version 2: the user's controls and where they are saved.
    controls: Mutex<crate::controls::Controls>,
    controls_path: PathBuf,
    /// Where model files live (shared with version 1 by default).
    #[allow(dead_code)] // read by the version 2 brain and dial code
    models_dir: PathBuf,
    /// Version 2: answers, rewrites and word probes share the engines (read);
    /// a brain scan or dial build holds it alone (write), so it never stops an
    /// engine mid-answer and no message loads a model beside it.
    engine_gate: tokio::sync::RwLock<()>,
}

impl Harness {
    /// Load catalog (cache or embedded), feedback, tools and MCP servers; find
    /// llama-server. Does not start the engine.
    ///
    /// Files live under `cfg.data_dir` (models under `cfg.models_dir` when set): `models/`, `logs/`, `feedback.json` and
    /// `catalog.json`. A missing llama-server is not an error here, only when an
    /// engine is needed. MCP servers that fail to connect are logged and skipped.
    pub async fn open(cfg: HarnessConfig) -> anyhow::Result<Harness> {
        if let Some(profile) = &cfg.simulate
            && hardware::simulate(profile).is_none()
        {
            bail!("unknown hardware profile {profile:?}; known: {}", hardware::profile_names().join(", "));
        }
        let catalog_path = cfg.data_dir.join("catalog.json");
        let cfg_controls_path = cfg.data_dir.join("controls.json");
        let catalog = Catalog::load(&catalog_path);
        let models_dir = cfg.models_dir.clone().unwrap_or_else(|| cfg.data_dir.join("models"));
        let mut store = ModelStore::new(models_dir.clone()).with_shared_root(cfg.shared_models_dir.clone());
        if let Some(base) = &cfg.hf_base_url {
            store = store.with_base_url(base);
        }
        let custom_path = cfg.data_dir.join("custom-models.json");
        let custom = crate::custom::CustomStore::load(&custom_path);
        let llama_server = cfg.llama_server.clone().or_else(engine::find_llama_server);
        if llama_server.is_none() {
            tracing::warn!("{NO_LLAMA_SERVER}");
        }
        let engines = Arc::new(EngineManager::new(llama_server.clone().unwrap_or_default(), cfg.data_dir.join("logs")));
        let feedback = FeedbackStore::load(&cfg.data_dir.join("feedback.json"));

        // Agents never touch the app's own files (settings name MCP commands to run).
        let mut tools = ToolRegistry::with_builtins_excluding(cfg.workspace_roots.clone(), vec![cfg.data_dir.clone()]);
        let mut mcp = Vec::new();
        for server in &cfg.mcp_servers {
            match connect_mcp(server.clone()).await {
                Ok((client, server_tools)) => {
                    tracing::info!(server = %server.name, tools = server_tools.len(), "MCP server connected");
                    for tool in server_tools {
                        tools.register(tool);
                    }
                    mcp.push(client);
                }
                Err(e) => tracing::warn!(server = %server.name, "skipping MCP server: {e:#}"),
            }
        }

        let router: Option<Box<dyn RouterModel>> = match cfg.router {
            RouterChoice::Off => None,
            RouterChoice::LoadedModel => Some(Box::new(LoadedModelRouter::new(engines.clone()))),
            // Never downloaded here: while the user has not downloaded it, rules are used.
            RouterChoice::ArchRouter => Some(Box::new(ArchRouter::new(
                engines.clone(),
                ModelStore::new(models_dir.clone()).with_shared_root(cfg.shared_models_dir.clone()),
                catalog.get(ARCH_ROUTER_ID).cloned(),
            ))),
            // Errors (so rules are used) when the helper or Apple Intelligence is unavailable.
            RouterChoice::AppleFoundation => Some(Box::new(AppleRouter::new())),
        };

        Ok(Harness {
            cfg,
            catalog_path,
            catalog: RwLock::new(catalog),
            custom: Mutex::new(custom),
            store,
            llama_server,
            engines,
            feedback: Mutex::new(feedback),
            tools,
            mcp,
            router,
            permission_ids: Arc::new(AtomicU64::new(1)),
            controls: Mutex::new(crate::controls::Controls::load(&cfg_controls_path)),
            controls_path: cfg_controls_path,
            models_dir,
            engine_gate: tokio::sync::RwLock::new(()),
        })
    }

    pub fn config(&self) -> &HarnessConfig {
        &self.cfg
    }

    /// Fresh scan (or the simulated profile).
    pub fn hardware(&self) -> HardwareSnapshot {
        if let Some(hw) = self.cfg.simulate.as_deref().and_then(hardware::simulate) {
            return hw;
        }
        hardware::scan(self.store.root())
    }

    /// The built-in catalog plus the models the user added.
    pub fn catalog(&self) -> Catalog {
        let mut catalog = self.builtin_catalog();
        let custom = self.custom.lock().unwrap_or_else(|e| e.into_inner());
        catalog.models.extend(custom.models.iter().map(crate::custom::to_entry));
        catalog
    }

    /// The catalog without the user's own models.
    pub(crate) fn builtin_catalog(&self) -> Catalog {
        self.catalog.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn installed(&self) -> Vec<InstalledModel> {
        self.store.installed(&self.catalog())
    }

    /// Measured speeds (speed tests and earlier answers), keyed by model and quant.
    pub fn speed_table(&self) -> SpeedTable {
        self.feedback_snapshot().data.speeds
    }

    /// Tools agents can use: the built-ins plus every connected MCP server's.
    pub fn tools(&self) -> &ToolRegistry {
        &self.tools
    }

    pub async fn status(&self) -> Status {
        let hw = self.hardware();
        let catalog = self.catalog();
        let installed_models = self.store.installed(&catalog);
        let installed = unique_ids(&installed_models);
        let set: HashSet<String> = installed.iter().cloned().collect();
        let default_model = self.default_pick(&hw, &catalog, &set).ok();
        let setup_needed = match &default_model {
            Some(d) => !set.contains(&d.model_id),
            None => installed.is_empty(),
        };
        let loaded_model = self.loaded(EngineRole::Main, &installed_models).await.map(|m| m.model_id);
        Status {
            hardware: hw,
            installed,
            default_model,
            setup_needed,
            loaded_model,
            llama_server: self.llama_server.clone(),
            catalog_updated: catalog.updated,
        }
    }

    /// Classify and pick without running anything.
    pub async fn decide(&self, req: &UserRequest, allow_download: bool) -> anyhow::Result<Decision> {
        self.decide_on(self.hardware_for_pick().await, req, allow_download).await
    }

    /// `hardware()` with the memory held by this harness's own engines counted
    /// as available, so the picker's busy-machine penalty does not mistake the
    /// loaded model for another app's memory. Simulated profiles are unchanged.
    async fn hardware_for_pick(&self) -> HardwareSnapshot {
        let mut hw = self.hardware();
        if self.cfg.simulate.is_some() || hw.available_memory_bytes == 0 {
            return hw;
        }
        for role in [EngineRole::Main, EngineRole::Helper] {
            if let Some(spec) = self.engines.current_spec(role).await {
                let files = std::iter::once(&spec.model_path).chain(spec.mmproj_path.as_ref());
                let bytes: u64 = files.filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
                hw.available_memory_bytes = hw.available_memory_bytes.saturating_add(bytes);
            }
        }
        hw.available_memory_bytes = hw.available_memory_bytes.min(hw.total_memory_bytes);
        hw
    }

    /// `decide` on a given hardware snapshot (CLI `pick --battery`, `--thermal`).
    pub async fn decide_on(&self, hw: HardwareSnapshot, req: &UserRequest, allow_download: bool) -> anyhow::Result<Decision> {
        let controls = self.controls();
        self.decide_inner(hw, req, allow_download, Force::default(), &controls, None).await
    }

    /// First launch: download the default model for this machine if missing.
    pub async fn setup_default(&self, events: EventSink, cancel: CancellationToken) -> anyhow::Result<InstalledModel> {
        let hw = self.hardware();
        let catalog = self.catalog();
        let set: HashSet<String> = unique_ids(&self.store.installed(&catalog)).into_iter().collect();
        let default = self.default_pick(&hw, &catalog, &set)?;
        let entry = catalog
            .get(&default.model_id)
            .ok_or_else(|| anyhow!("{} is not in the catalog", default.model_id))?;
        if let Some(found) = self.find_installed(entry, &default.quant) {
            return Ok(found);
        }
        self.download(&default.model_id, false, events, cancel).await
    }

    /// Download one catalog model (weights, plus projector when `with_mmproj`).
    ///
    /// Weights already installed anywhere (any quant) are not downloaded again;
    /// with `with_mmproj` only a missing projector is fetched.
    pub async fn download(
        &self,
        model_id: &str,
        with_mmproj: bool,
        events: EventSink,
        cancel: CancellationToken,
    ) -> anyhow::Result<InstalledModel> {
        let catalog = self.catalog();
        let entry = catalog.get(model_id).ok_or_else(|| anyhow!("unknown model {model_id:?}"))?;
        let file = entry.default_file();
        if file.local_path.is_some() && self.find_installed(entry, &file.quant).is_none() {
            bail!("{}: {}", entry.name, crate::custom::FILE_GONE);
        }
        let progress = move |p: DownloadProgress| events(HarnessEvent::Download { progress: p });
        if let Some(have) = self.find_installed(entry, &file.quant) {
            if !with_mmproj || have.mmproj_path.is_some() {
                return Ok(have);
            }
            let Some(mp) = &entry.mmproj else {
                bail!("{} has no vision projector", entry.name);
            };
            // The projector alone: `download` fetches the given file into the model's folder.
            self.store.download(entry, mp, false, &progress, cancel).await.map_err(store_error)?;
            return self
                .find_installed(entry, &have.quant)
                .filter(|m| m.mmproj_path.is_some())
                .ok_or_else(|| anyhow!("the vision projector for {} was downloaded but is not usable", entry.name));
        }
        let got = self.store.download(entry, file, with_mmproj, &progress, cancel).await.map_err(store_error)?;
        Ok(self.find_installed(entry, &file.quant).unwrap_or(got))
    }

    /// Answer one message: decide, maybe download a projector, ensure the
    /// engine, then stream (solo) or run the team. Ends with `Done` or `Error`.
    ///
    /// When no installed model can do the task and `req.allow_download` is
    /// false, emits `NeedsDownload` and returns a [`NeedsDownload`] error
    /// without an `Error` event. On cancel, emits `Error { message: "cancelled" }`
    /// and returns an error that `is::<Cancelled>()`.
    pub async fn respond(
        &self,
        req: RespondRequest,
        gate: Arc<dyn PermissionGate>,
        events: EventSink,
        cancel: CancellationToken,
    ) -> anyhow::Result<Reply> {
        let result = self.respond_inner(req, gate, &events, &cancel).await;
        match result {
            Ok(reply) => Ok(reply),
            Err(e) if e.is::<NeedsDownload>() => Err(e),
            Err(e) if is_cancelled(&e) || cancel.is_cancelled() => {
                events(HarnessEvent::Error { message: "cancelled".to_string() });
                Err(if e.is::<Cancelled>() { e } else { anyhow::Error::new(Cancelled) })
            }
            Err(e) => {
                events(HarnessEvent::Error { message: format!("{e:#}") });
                Err(e)
            }
        }
    }

    pub fn record_feedback(&self, model_id: &str, task: TaskKind, signal: Signal) -> anyhow::Result<()> {
        let mut fb = self.feedback.lock().unwrap_or_else(|e| e.into_inner());
        fb.record(model_id, task, signal);
        fb.save()
    }

    /// Short fixed benchmark on a model (default: the default model), stored in
    /// the speed table.
    ///
    /// About 500 tokens in, 128 out, thinking off. With no model given and the
    /// default model not installed, the best installed chat model is measured.
    /// Returns this run's measurement (`samples` = 1).
    pub async fn speed_test(&self, model_id: Option<&str>, events: EventSink) -> anyhow::Result<SpeedSample> {
        let hw = self.hardware();
        let catalog = self.catalog();
        let installed_models = self.store.installed(&catalog);
        let set: HashSet<String> = unique_ids(&installed_models).into_iter().collect();
        let id = match model_id {
            Some(id) => id.to_string(),
            None => match self.default_pick(&hw, &catalog, &set) {
                Ok(d) if set.contains(&d.model_id) => d.model_id,
                _ => self.best_installed_chat(&hw, &catalog, &set)?,
            },
        };
        let entry = catalog.get(&id).ok_or_else(|| anyhow!("unknown model {id:?}"))?;
        let inst = self
            .find_installed(entry, &entry.default_file().quant)
            .ok_or_else(|| anyhow!("{} is not installed; download it first (harness pull {id})", entry.name))?;
        let spec = engine_spec(inst.path.clone(), None, BENCH_CONTEXT, 1);
        let _turn = self.engine_turn(&events, &CancellationToken::new()).await?;
        let client = self.ensure_engine(EngineRole::Main, &id, spec, &events, &CancellationToken::new()).await?;

        // A fresh first line keeps llama-server's prompt cache from skipping the prompt.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let text: Vec<String> = (1..=BENCH_REPEATS).map(|i| format!("Part {i}. {BENCH_PARAGRAPH}")).collect();
        let messages = vec![
            ChatMessage::system(format!("Speed test {nonce}. You are a storyteller.")),
            ChatMessage::user(format!(
                "Read this description, then continue the story at length in the same style.\n\n{}",
                text.join("\n\n")
            )),
        ];
        let opts = ChatOptions {
            max_tokens: Some(BENCH_MAX_TOKENS),
            temperature: Some(0.0),
            thinking: Some(false),
            ..Default::default()
        };
        let result = client.chat(&messages, &opts).await.context("speed test request")?;
        let t = result.timings.ok_or_else(|| anyhow!("llama-server returned no timings"))?;
        let sample = SpeedSample { prompt_tps: t.prompt_per_second, decode_tps: t.predicted_per_second, samples: 1 };
        {
            let mut fb = self.feedback.lock().unwrap_or_else(|e| e.into_inner());
            fb.data.speeds.record(&id, &inst.quant, sample.prompt_tps, sample.decode_tps);
            fb.save()?;
        }
        Ok(sample)
    }

    pub async fn refresh_catalog(&self) -> anyhow::Result<RefreshOutcome> {
        let url = self.cfg.catalog_url.clone().unwrap_or_else(Catalog::hosted_url);
        let outcome = Catalog::refresh(&url, &self.catalog_path).await?;
        let fresh = Catalog::load(&self.catalog_path);
        *self.catalog.write().unwrap_or_else(|e| e.into_inner()) = fresh;
        Ok(outcome)
    }

    /// Delete the harness's own copy of a model (never version 1's, LM Studio
    /// or Hugging Face cache files), first stopping any engine that runs one
    /// of its files. A model that only another app holds is refused in plain
    /// words.
    pub async fn remove_model(&self, model_id: &str) -> anyhow::Result<()> {
        if crate::custom::is_custom_id(model_id) {
            return self.remove_custom_model(model_id, true).await;
        }
        let catalog = self.catalog();
        let entry = catalog.get(model_id).ok_or_else(|| anyhow!("unknown model {model_id:?}"))?;
        let copies: Vec<InstalledModel> =
            self.store.installed(&catalog).into_iter().filter(|m| m.model_id == entry.id).collect();
        if let Some(first) = copies.first()
            && copies.iter().all(|m| m.source != InstallSource::Harness)
        {
            let owner = first.source.owner_label().unwrap_or("another app");
            bail!("{} belongs to {owner}, so this app does not remove it. Remove it there if you no longer need it.", entry.name);
        }
        let files: Vec<PathBuf> =
            copies.into_iter().filter(|m| m.source == InstallSource::Harness).map(|m| m.path).collect();
        for role in [EngineRole::Main, EngineRole::Helper] {
            if let Some(spec) = self.engines.current_spec(role).await
                && files.contains(&spec.model_path)
            {
                self.engines.stop(role).await.with_context(|| format!("stopping the engine running {}", entry.name))?;
            }
        }
        self.store.remove(entry).with_context(|| format!("removing {}", entry.name))
    }

    /// Stop every engine and MCP server.
    pub async fn shutdown(&self) {
        if let Err(e) = self.engines.shutdown().await {
            tracing::warn!("stopping engines: {e:#}");
        }
        for client in &self.mcp {
            if let Err(e) = client.close().await {
                tracing::warn!(server = %client.config.name, "closing MCP server: {e:#}");
            }
        }
    }

    // -----------------------------------------------------------------------
    // Deciding

    async fn decide_inner(
        &self,
        hw: HardwareSnapshot,
        req: &UserRequest,
        allow_download: bool,
        force: Force,
        controls: &crate::controls::Controls,
        model: Option<&v2_controls::ForcedModel>,
    ) -> anyhow::Result<Decision> {
        // The loaded-model router has nothing to ask until a model is loaded.
        let router = match self.cfg.router {
            RouterChoice::LoadedModel if self.engines.client(EngineRole::Main).await.is_none() => None,
            _ => self.router.as_deref(),
        };
        let mut cls = picker::classify_with(req, router, self.cfg.router_threshold, Some(controls)).await;
        if force.team && !force.solo {
            cls = as_team_task(cls);
        }
        let catalog = self.catalog();
        let installed_models = self.store.installed(&catalog);
        let installed: HashSet<String> = unique_ids(&installed_models).into_iter().collect();
        let fb = self.feedback_snapshot();
        let ctx = PickContext {
            hardware: &hw,
            catalog: &catalog,
            installed: &installed,
            feedback: Some(&fb),
            speeds: Some(&fb.data.speeds),
            allow_download,
            curated_only: self.cfg.curated_only,
            controls: Some(controls),
        };
        let auto = picker::pick_scored(&cls, &ctx);
        // A model the user chose (for this message or for the assistant) wins
        // over the auto-pick when it can run here.
        let (mut pick, mut board, chosen_by_user) = match model {
            Some(m) => match v2_controls::forced_pick(&cls, &ctx, &m.model_id) {
                Ok((mut p, mut board)) => {
                    let name = catalog.get(&m.model_id).map_or(m.model_id.clone(), |e| e.name.clone());
                    let note = match auto.as_ref() {
                        Ok((a, _)) if a.model_id != p.model_id => {
                            let auto_name = catalog.get(&a.model_id).map_or(a.model_id.clone(), |e| e.name.clone());
                            format!("{} {name}; on its own the app would have chosen {auto_name}.", m.who)
                        }
                        _ => format!("{} {name}.", m.who),
                    };
                    p.reasons.insert(p.reasons.len().min(1), note.clone());
                    board.notes.insert(0, note);
                    (p, board, true)
                }
                Err(why) if m.strict => bail!("{} cannot answer this message here: it {why}", m.model_id),
                Err(why) => {
                    let (p, mut board) = auto?;
                    let name = catalog.get(&m.model_id).map_or(m.model_id.clone(), |e| e.name.clone());
                    board.notes.insert(
                        0,
                        format!("{} {name}, but it was not used because it {why}; the app chose automatically instead.", m.who),
                    );
                    (p, board, false)
                }
            },
            None => {
                let (p, board) = auto?;
                (p, board, false)
            }
        };
        let pinned = controls.models.pinned.get(&cls.task) == Some(&pick.model_id);
        let mut kept_loaded = false;
        let loaded = self.loaded(EngineRole::Main, &installed_models).await;
        if !chosen_by_user
            && !pinned
            && let Some(loaded) = loaded
            && loaded.model_id != pick.model_id
            && let Some(kept) = keep_loaded(&cls, &ctx, &pick, &loaded.model_id)
        {
            board.notes.push(format!(
                "Kept {}, which is already loaded, to avoid a reload: it scores within {:.0}% of the best choice.",
                catalog.get(&kept.model_id).map_or(kept.model_id.clone(), |e| e.name.clone()),
                (1.0 - KEEP_LOADED_SHARE) * 100.0
            ));
            pick = kept;
            kept_loaded = true;
        }
        // The picker knows which models are installed, not which of their files:
        // when the chosen file is missing but another of the model's files is on
        // disk, that copy is what runs (downloads never fetch a second file).
        if let Some(entry) = catalog.get(&pick.model_id)
            && self.store.find(entry, &pick.quant).is_none()
            && let Some(have) = self.find_installed(entry, &pick.quant)
        {
            use_installed_quant(&mut pick, entry, &have.quant, &hw, &fb.data.speeds);
        }
        v2_controls::mark_chosen(&mut board, &pick.model_id);

        let mut team = if force.solo {
            TeamPlan::solo(pick.context_tokens, "solo requested for this message: one model answers")
        } else if !self.cfg.agents_enabled && !force.team {
            TeamPlan::solo(pick.context_tokens, "agent teams are turned off: one model answers")
        } else {
            agents::plan_team(&cls, &pick, &hw, &catalog)
        };
        v2_controls::apply_team_prefs(&mut team, &controls.team, &pick, force.team);
        fix_helper_model(&mut team, &pick, &hw, &catalog, &installed, allow_download, self.cfg.curated_only);
        Ok(Decision { hardware: hw, classification: cls, pick, team, kept_loaded, scoreboard: board })
    }

    fn default_pick(&self, hw: &HardwareSnapshot, catalog: &Catalog, installed: &HashSet<String>) -> anyhow::Result<Pick> {
        let only;
        let catalog = match default_model_override(catalog) {
            Some(c) => {
                only = c;
                &only
            }
            None => catalog,
        };
        let fb = self.feedback_snapshot();
        let ctx = PickContext {
            hardware: hw,
            catalog,
            installed,
            feedback: Some(&fb),
            speeds: Some(&fb.data.speeds),
            allow_download: true,
            curated_only: self.cfg.curated_only,
            controls: None,
        };
        Ok(picker::default_model(&ctx)?)
    }

    /// Best installed model for a typical chat on this machine.
    fn best_installed_chat(&self, hw: &HardwareSnapshot, catalog: &Catalog, installed: &HashSet<String>) -> anyhow::Result<String> {
        let fb = self.feedback_snapshot();
        let ctx = PickContext {
            hardware: hw,
            catalog,
            installed,
            feedback: Some(&fb),
            speeds: Some(&fb.data.speeds),
            allow_download: false,
            curated_only: self.cfg.curated_only,
            controls: None,
        };
        let req = UserRequest { text: "Hello! How are you today?".to_string(), ..Default::default() };
        picker::pick(&picker::classify_rules(&req), &ctx)
            .map(|p| p.model_id)
            .map_err(|e| anyhow!("no installed model to measure: {e}"))
    }

    // -----------------------------------------------------------------------
    // Answering

    async fn respond_inner(
        &self,
        req: RespondRequest,
        gate: Arc<dyn PermissionGate>,
        events: &EventSink,
        cancel: &CancellationToken,
    ) -> anyhow::Result<Reply> {
        use crate::trace::{EngineXray, Trace, TokenXray};
        use v2_controls as v2;
        let _turn = self.engine_turn(events, cancel).await?;
        if let Some(ov) = &req.overrides {
            crate::controls::check_message_settings(ov.sampling.as_ref(), ov.priorities.as_ref(), ov.dials.as_deref().unwrap_or_default())
                .map_err(|e| anyhow!("{e}"))?;
        }
        let started = Instant::now();
        let mut log = v2::StepLog::new(events.clone());
        let res = v2::resolve(&self.controls(), &req);
        let ureq = user_request(&req);

        let t = Instant::now();
        let hw = self.hardware_for_pick().await;
        let machine = v2::machine_step(&hw, v2::ms(t));
        let force = Force { solo: req.force_solo, team: req.force_team && !req.force_solo };

        let t = Instant::now();
        let forced = res.forced_model.as_ref();
        let decision = match self.decide_inner(hw.clone(), &ureq, req.allow_download, force, &res.controls, forced).await {
            Ok(d) => d,
            Err(e) if !req.allow_download && e.is::<PickError>() => {
                // Nothing installed can do it: find what to suggest, and ask.
                let Ok(suggestion) = self.decide_inner(hw, &ureq, true, force, &res.controls, forced).await else {
                    return Err(e);
                };
                let need = self.needs_download(&suggestion)?;
                events(HarnessEvent::NeedsDownload {
                    model_id: need.model_id.clone(),
                    name: need.name.clone(),
                    bytes: need.bytes,
                    license: need.license.clone(),
                    reason: need.reason.clone(),
                });
                return Err(need.into());
            }
            Err(e) => return Err(e),
        };
        let decide_ms = v2::ms(t);
        // `Decided` stays the first event (version 1); steps start once the app
        // goes ahead (never before a NeedsDownload question).
        events(HarnessEvent::Decided { decision: Box::new(decision.clone()) });
        log.push(machine);
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }

        let Decision { classification: cls, pick, team, .. } = &decision;
        let catalog = self.catalog();
        let entry = catalog.get(&pick.model_id).ok_or_else(|| anyhow!("{} is not in the catalog", pick.model_id))?;
        log.push(v2::task_step(cls));
        log.push(v2::choose_step(&decision, &catalog, &res.notes, decide_ms));

        // Weights (when the pick needs a download) and the projector (always
        // fetched when missing: it belongs to the same model).
        let lead = self.ensure_files(entry, &pick.quant, pick.with_mmproj, events, cancel).await?;
        let mmproj = if pick.with_mmproj {
            Some(lead.mmproj_path.clone().ok_or_else(|| anyhow!("{} has no vision projector on disk", entry.name))?)
        } else {
            None
        };
        let file = entry.file(&lead.quant).unwrap_or(entry.default_file());
        let helper_entry = team.helper_model_id.as_deref().and_then(|id| catalog.get(id));
        let memory_x = v2::memory_xray(&hw, &decision, entry, file, helper_entry);
        log.push(v2::memory_step(&memory_x));
        log.push(v2::team_step(team, &catalog));

        // Answer style, thinking and brain dials.
        let sampling = res.sampling();
        let (thinking, thinking_note) = v2::thinking_for(sampling.thinking, pick.thinking, entry);
        let dials = self.dial_plan(&res, &pick.model_id);

        let t = Instant::now();
        let (main, helper, load_secs) = match (team.mode, &team.helper_model_id) {
            (TeamMode::Solo, _) => {
                self.free_helper_engine().await;
                let mut spec = engine_spec(lead.path.clone(), mmproj, pick.context_tokens, 1);
                spec.extra_args = dials.args.clone();
                let (c, secs) = self.ensure_engine_timed(EngineRole::Main, &pick.model_id, spec, events, cancel).await?;
                (c.clone(), c, secs)
            }
            (TeamMode::Team, None) => {
                self.free_helper_engine().await;
                let mut spec = engine_spec(lead.path.clone(), mmproj, team.ctx_per_slot(), team.engine_slots.max(1));
                spec.extra_args = dials.args.clone();
                let (c, secs) = self.ensure_engine_timed(EngineRole::Main, &pick.model_id, spec, events, cancel).await?;
                (c.clone(), c, secs)
            }
            (TeamMode::Team, Some(helper_id)) => {
                let hentry = catalog.get(helper_id).ok_or_else(|| anyhow!("{helper_id} is not in the catalog"))?;
                let hfile = self.ensure_files(hentry, &hentry.default_file().quant, false, events, cancel).await?;
                let mut lead_spec = engine_spec(lead.path.clone(), mmproj, team.lead_ctx, 1);
                lead_spec.extra_args = dials.args.clone();
                let (m, secs) = self.ensure_engine_timed(EngineRole::Main, &pick.model_id, lead_spec, events, cancel).await?;
                let helper_spec = engine_spec(hfile.path.clone(), None, team.ctx_per_helper, team.helpers_parallel.max(1));
                let h = self.ensure_engine(EngineRole::Helper, helper_id, helper_spec, events, cancel).await?;
                (m, h, secs)
            }
        };
        let engine_ms = v2::ms(t);
        let solo = req.no_tools || !(team.mode == TeamMode::Team || cls.task == TaskKind::Research);
        let top_n = if res.controls.xray_words && solo { Some(v2::XRAY_TOP_N) } else { None };

        // What the model is told.
        let t = Instant::now();
        let (messages, mut prompt_x, room) = if solo {
            let room = v2::answer_room(pick, thinking);
            let built = v2::build_prompt(&req, res.assistant.as_ref(), &res.controls.memory, pick.context_tokens, room);
            (built.messages, built.xray, room)
        } else {
            (Vec::new(), v2::agent_prompt(&agent_task(&req), pick.context_tokens), 0)
        };
        let rendered_tokens = if solo { v2::refine_tokens(&main, &messages, thinking, &mut prompt_x).await } else { None };
        log.push(v2::prompt_step(&prompt_x, solo, v2::ms(t)));

        let mut engine_x = EngineXray {
            model_id: pick.model_id.clone(),
            model_name: entry.name.clone(),
            quant: lead.quant.clone(),
            model_file: lead.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            context_tokens: pick.context_tokens,
            slots: if team.mode == TeamMode::Team && team.helper_model_id.is_none() { team.engine_slots.max(1) } else { 1 },
            sampling: sampling.clone(),
            dials: dials.applied.clone(),
            thinking,
            restarted: load_secs.is_some(),
            load_secs,
            ..Default::default()
        };
        let mut engine_notes = dials.notes.clone();
        engine_notes.extend(thinking_note);
        if !solo {
            engine_notes.push(
                "Helper teams and tool-using agents use their own answer settings; your answer-style dials apply to direct answers."
                    .to_string(),
            );
        }
        log.push(v2::engine_step(&engine_x, &engine_notes, engine_ms));

        // The answer.
        let t = Instant::now();
        let gate: Arc<dyn PermissionGate> =
            Arc::new(EventGate { inner: gate, events: events.clone(), ids: self.permission_ids.clone() });
        let mut thinking_text = String::new();
        let mut files_read = req.files_read_earlier || !req.files.is_empty();
        let (text, completion_tokens, timings, max_concurrency, tokens, prompt_used) = if solo {
            let used = rendered_tokens.unwrap_or(prompt_x.used_tokens + v2::message_overhead(&messages));
            let available = pick.context_tokens.saturating_sub(used).max(room);
            let mut send = sampling.clone();
            send.max_tokens = Some(send.max_tokens.map_or(available, |m| m.min(available)));
            let opts = ChatOptions {
                max_tokens: Some(available),
                thinking: Some(thinking),
                sampling: send,
                top_logprobs: top_n,
                ..Default::default()
            };
            let messages = v2::with_images(messages, &req.images);
            let result = self.solo_chat(&messages, &opts, &main, events, cancel, &mut thinking_text).await?;
            let tokens = if top_n.is_some() { Some(result.tokens.clone()) } else { None };
            (result.content, result.usage.completion_tokens, result.timings, 0, tokens, result.usage.prompt_tokens)
        } else {
            let task = agent_task(&req);
            let tools = self.tools.with_policies(&res.controls.tools);
            if files_read {
                // Attached files are in the task text; earlier answers may quote files.
                tools.mark_files_read();
            }
            let (answer, concurrency) = self
                .run_agents(team.mode == TeamMode::Team, &task, team, main, helper, &tools, gate.as_ref(), events, cancel, thinking)
                .await?;
            files_read |= tools.has_read_files();
            // Agent runs report no usage: estimate the answer's tokens.
            let tokens = rules::estimate_tokens(&answer);
            (answer, tokens, None, concurrency, None, 0)
        };
        let (prompt_tps, decode_tps) = match timings {
            Some(t) => (Some(t.prompt_per_second), Some(t.predicted_per_second)),
            None => (None, None),
        };
        engine_x.prompt_tokens = if prompt_used > 0 { prompt_used } else { prompt_x.used_tokens };
        engine_x.completion_tokens = completion_tokens;
        engine_x.prompt_tps = prompt_tps;
        engine_x.decode_tps = decode_tps;
        log.push(v2::generate_step(&engine_x, tokens.as_deref(), !thinking_text.is_empty(), solo, team, max_concurrency, v2::ms(t)));

        // Learn.
        let mut recorded = None;
        if let (Some(p), Some(d)) = (prompt_tps, decode_tps)
            && completion_tokens >= MIN_SPEED_SAMPLE_TOKENS
            && p > 0.0
            && d > 0.0
        {
            let mut fb = self.feedback.lock().unwrap_or_else(|e| e.into_inner());
            fb.data.speeds.record(&pick.model_id, &lead.quant, p, d);
            match fb.save() {
                Ok(()) => recorded = Some(d),
                Err(e) => tracing::warn!("saving measured speed: {e:#}"),
            }
        }
        log.push(v2::learn_step(recorded, entry, cls.task));

        let trace = Trace {
            steps: log.into_steps(),
            scoreboard: decision.scoreboard.clone(),
            memory: memory_x,
            prompt: prompt_x,
            tokens: tokens.map(|tokens| TokenXray { tokens, top_n: top_n.unwrap_or(0) }),
            thinking: (!thinking_text.is_empty()).then_some(thinking_text),
            engine: engine_x,
            assistant: res.assistant.as_ref().map(|a| a.name.clone()),
            total_secs: started.elapsed().as_secs_f32(),
        };
        let reply = Reply {
            text,
            model_id: pick.model_id.clone(),
            model_name: entry.name.clone(),
            task: cls.task,
            team: team.mode == TeamMode::Team,
            prompt_tps,
            decode_tps,
            completion_tokens,
            secs: started.elapsed().as_secs_f32(),
            max_concurrency,
            trace: Some(Box::new(trace.clone())),
            files_read,
        };
        events(HarnessEvent::Trace { trace: Box::new(trace) });
        events(HarnessEvent::Done { reply: reply.clone() });
        Ok(reply)
    }

    /// One model, streamed, with per-token confidence when `opts.top_logprobs`
    /// is set: `Delta`, `Reasoning` and `Token` events as they arrive. The
    /// thinking text is collected into `thinking`.
    async fn solo_chat(
        &self,
        messages: &[ChatMessage],
        opts: &ChatOptions,
        client: &ChatClient,
        events: &EventSink,
        cancel: &CancellationToken,
        thinking: &mut String,
    ) -> anyhow::Result<ChatResult> {
        let sink = events.clone();
        let reasoning = Arc::new(Mutex::new(String::new()));
        let collect = reasoning.clone();
        let mut on_delta = move |d: Delta| match d {
            Delta::Content(text) => sink(HarnessEvent::Delta { text }),
            Delta::Reasoning(text) => {
                collect.lock().unwrap_or_else(|e| e.into_inner()).push_str(&text);
                sink(HarnessEvent::Reasoning { text })
            }
        };
        let token_sink = events.clone();
        let mut on_token = move |token: crate::engine::sampling::TokenInfo| token_sink(HarnessEvent::Token { token });
        let result = tokio::select! {
            r = client.chat_stream_tokens(messages, opts, &mut on_delta, &mut on_token) => r,
            _ = cancel.cancelled() => Err(Cancelled.into()),
        };
        thinking.push_str(&reasoning.lock().unwrap_or_else(|e| e.into_inner()));
        result
    }

    /// A solo agent with tools, or a full team. Agent events are forwarded:
    /// `AnswerDelta` as `Delta`, everything else as `Agent`. When the answer was
    /// not streamed, it is sent as one `Delta` just before the agent's `Done`.
    /// Returns the answer and the most helpers that ran at once (0 when solo).
    #[allow(clippy::too_many_arguments)]
    async fn run_agents(
        &self,
        team_mode: bool,
        task: &str,
        plan: &TeamPlan,
        lead: ChatClient,
        helper: ChatClient,
        tools: &ToolRegistry,
        gate: &dyn PermissionGate,
        events: &EventSink,
        cancel: &CancellationToken,
        thinking: bool,
    ) -> anyhow::Result<(String, u32)> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let rt = TeamRuntime {
            lead,
            helper,
            tools,
            gate,
            events: tx,
            cancel: cancel.clone(),
            thinking,
            max_steps: AGENT_MAX_STEPS,
        };
        let mut streamed = false;
        let mut forward = |event: AgentEvent| match event {
            AgentEvent::AnswerDelta { text } => {
                streamed = true;
                events(HarnessEvent::Delta { text });
            }
            AgentEvent::Done { answer } => {
                if !streamed {
                    events(HarnessEvent::Delta { text: answer.clone() });
                }
                events(HarnessEvent::Agent { event: AgentEvent::Done { answer } });
            }
            other => events(HarnessEvent::Agent { event: other }),
        };
        let result = {
            let run = async {
                if team_mode {
                    run_team(task, plan, &rt).await.map(|outcome| (outcome.answer, outcome.max_concurrency))
                } else {
                    run_solo_agent_with_context(task, plan.lead_ctx, &rt).await.map(|answer| (answer, 0))
                }
            };
            tokio::pin!(run);
            loop {
                tokio::select! {
                    r = &mut run => break r,
                    Some(event) = rx.recv() => forward(event),
                }
            }
        };
        drop(rt);
        while let Ok(event) = rx.try_recv() {
            forward(event);
        }
        result
    }

    // -----------------------------------------------------------------------
    // Files and engines

    /// Local copy of `entry`: `quant` first, else any installed quant.
    fn find_installed(&self, entry: &ModelEntry, quant: &str) -> Option<InstalledModel> {
        self.store
            .find(entry, quant)
            .or_else(|| entry.files.iter().find_map(|f| self.store.find(entry, &f.quant)))
    }

    /// The model's files on disk, downloading the weights when missing and the
    /// projector when `with_mmproj` and missing.
    async fn ensure_files(
        &self,
        entry: &ModelEntry,
        quant: &str,
        with_mmproj: bool,
        events: &EventSink,
        cancel: &CancellationToken,
    ) -> anyhow::Result<InstalledModel> {
        match self.find_installed(entry, quant) {
            Some(have) if !with_mmproj || have.mmproj_path.is_some() => Ok(have),
            _ => self.download(&entry.id, with_mmproj, events.clone(), cancel.clone()).await,
        }
    }

    /// Ensure a server for `role` runs `spec`. `EngineLoading` and
    /// `EngineReady` are emitted only when a server is (re)started.
    async fn ensure_engine(
        &self,
        role: EngineRole,
        model_id: &str,
        spec: EngineSpec,
        events: &EventSink,
        cancel: &CancellationToken,
    ) -> anyhow::Result<ChatClient> {
        self.ensure_engine_timed(role, model_id, spec, events, cancel).await.map(|(c, _)| c)
    }

    /// `ensure_engine`, also returning the load time when the server was (re)started.
    async fn ensure_engine_timed(
        &self,
        role: EngineRole,
        model_id: &str,
        spec: EngineSpec,
        events: &EventSink,
        cancel: &CancellationToken,
    ) -> anyhow::Result<(ChatClient, Option<f32>)> {
        if self.llama_server.is_none() {
            bail!("{NO_LLAMA_SERVER}");
        }
        let before = self.engines.current_spec(role).await;
        let restart = !before.as_ref().is_some_and(|s| s.satisfies(&spec));
        let loading = HarnessEvent::EngineLoading {
            model_id: model_id.to_string(),
            context: spec.ctx_per_slot,
            slots: spec.slots.max(1),
        };
        if restart {
            events(loading.clone());
        }
        let started = Instant::now();
        let client = tokio::select! {
            r = self.engines.ensure(role, spec) => r?,
            _ = cancel.cancelled() => return Err(Cancelled.into()),
        };
        let after = self.engines.current_spec(role).await;
        let mut load_secs = None;
        if restart || after != before {
            if !restart {
                events(loading);
            }
            let secs = started.elapsed().as_secs_f32();
            load_secs = Some(secs);
            events(HarnessEvent::EngineReady { model_id: model_id.to_string(), secs });
        }
        Ok((client, load_secs))
    }

    /// Stop a separate helper engine left from an earlier team, freeing its memory.
    async fn free_helper_engine(&self) {
        if self.engines.current_spec(EngineRole::Helper).await.is_some()
            && let Err(e) = self.engines.stop(EngineRole::Helper).await
        {
            tracing::warn!("stopping the helper engine: {e:#}");
        }
    }

    /// The installed model a role's server is running, if any.
    async fn loaded(&self, role: EngineRole, installed: &[InstalledModel]) -> Option<InstalledModel> {
        let spec = self.engines.current_spec(role).await?;
        installed.iter().find(|m| m.path == spec.model_path).cloned()
    }

    fn feedback_snapshot(&self) -> FeedbackStore {
        self.feedback.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// What to suggest when nothing installed can do the task.
    fn needs_download(&self, suggestion: &Decision) -> anyhow::Result<NeedsDownload> {
        let pick = &suggestion.pick;
        let catalog = self.catalog();
        let entry = catalog.get(&pick.model_id).ok_or_else(|| anyhow!("{} is not in the catalog", pick.model_id))?;
        let have = self.find_installed(entry, &pick.quant);
        let mut bytes = 0u64;
        if have.is_none() {
            bytes += entry.file(&pick.quant).unwrap_or(entry.default_file()).size_bytes;
        }
        let projector = pick.with_mmproj && have.as_ref().is_none_or(|m| m.mmproj_path.is_none());
        if projector && let Some(mp) = &entry.mmproj {
            bytes += mp.size_bytes;
        }
        let what = if have.is_some() { "its image projector" } else { "a download" };
        Ok(NeedsDownload {
            model_id: entry.id.clone(),
            name: entry.name.clone(),
            bytes,
            license: entry.license.clone(),
            reason: format!(
                "No installed model can handle this {} request on this machine. {} is the best fit and needs {what}.",
                task_noun(pick.task),
                entry.name
            ),
        })
    }
}

// ---------------------------------------------------------------------------
// Helpers

/// The catalog cut down to the one model `DEFAULT_MODEL_ENV` names, when it is
/// set to a known id; the picker then sizes that model's context for this machine.
fn default_model_override(catalog: &Catalog) -> Option<Catalog> {
    let id = std::env::var(DEFAULT_MODEL_ENV).ok()?;
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    let Some(entry) = catalog.get(id) else {
        tracing::warn!("{DEFAULT_MODEL_ENV}={id:?} is not in the catalog, ignoring it");
        return None;
    };
    Some(Catalog { models: vec![entry.clone()], ..catalog.clone() })
}

/// Forwards to the caller's gate after emitting `HarnessEvent::Permission`.
struct EventGate {
    inner: Arc<dyn PermissionGate>,
    events: EventSink,
    ids: Arc<AtomicU64>,
}

#[async_trait::async_trait]
impl PermissionGate for EventGate {
    async fn ask(&self, req: &PermissionRequest) -> PermissionDecision {
        let request_id = self.ids.fetch_add(1, Ordering::Relaxed);
        (self.events)(HarnessEvent::Permission { request_id, request: req.clone() });
        self.inner.ask_with_id(request_id, req).await
    }
}

async fn connect_mcp(config: McpServerConfig) -> anyhow::Result<(Arc<McpClient>, Vec<Arc<dyn agents::Tool>>)> {
    let client = Arc::new(McpClient::connect(config).await?);
    match client.clone().tools().await {
        Ok(tools) => Ok((client, tools)),
        Err(e) => {
            let _ = client.close().await;
            Err(e.context("listing MCP tools"))
        }
    }
}

/// The picker's view of a message: its text, attachments (files as code, PDF
/// or text by extension; images) and the history's estimated tokens.
pub fn user_request(req: &RespondRequest) -> UserRequest {
    let mut attachments: Vec<Attachment> = req
        .files
        .iter()
        .map(|f| Attachment {
            name: f.name.clone(),
            kind: file_kind(&f.name),
            bytes: f.text.len() as u64,
            text_chars: Some(f.text.chars().count() as u64),
        })
        .collect();
    attachments.extend(req.images.iter().map(|i| Attachment {
        name: i.name.clone(),
        kind: AttachmentKind::Image,
        bytes: i.bytes.len() as u64,
        text_chars: None,
    }));
    let history_tokens = req
        .history
        .iter()
        .map(|t| rules::estimate_tokens(&t.text).saturating_add(TURN_OVERHEAD_TOKENS))
        .fold(0u32, u32::saturating_add);
    UserRequest { text: req.text.clone(), attachments, history_tokens }
}

fn extension(name: &str) -> Option<String> {
    Path::new(name).extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase())
}

fn file_kind(name: &str) -> AttachmentKind {
    match extension(name).as_deref() {
        Some("pdf") => AttachmentKind::Pdf,
        Some(ext) if CODE_EXTENSIONS.contains(&ext) => AttachmentKind::Code,
        _ => AttachmentKind::Text,
    }
}

/// "File: <name>" and the contents in a fence longer than any backtick run inside.
fn file_block(name: &str, text: &str) -> String {
    let longest = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let lang = match extension(name) {
        Some(ext) if CODE_EXTENSIONS.contains(&ext.as_str()) => ext,
        _ => String::new(),
    };
    format!("File: {name}\n{fence}{lang}\n{}\n{fence}", text.trim_end_matches('\n'))
}

/// The user's text followed by each attached file as a named block.
fn with_files(text: &str, files: &[FileInput]) -> String {
    let mut out = text.to_string();
    for f in files {
        out.push_str("\n\n");
        out.push_str(&file_block(&f.name, &f.text));
    }
    out
}

/// The task text for agents: recent conversation for context, the request,
/// then attached files as named blocks.
fn agent_task(req: &RespondRequest) -> String {
    let mut budget = AGENT_HISTORY_TOKENS;
    let mut recent: Vec<&Turn> = Vec::new();
    for turn in req.history.iter().rev() {
        let cost = rules::estimate_tokens(&turn.text).saturating_add(TURN_OVERHEAD_TOKENS);
        if cost > budget {
            break;
        }
        budget -= cost;
        recent.push(turn);
    }
    recent.reverse();
    let request = with_files(&req.text, &req.files);
    if recent.is_empty() {
        return request;
    }
    let mut out = String::from("Earlier conversation, for context:\n");
    for t in recent {
        let who = match t.role {
            MsgRole::User => "user",
            MsgRole::Assistant => "assistant",
            MsgRole::System => "system",
        };
        out.push_str(&format!("[{who}] {}\n", t.text.trim()));
    }
    out.push_str("\nCurrent request:\n");
    out.push_str(&request);
    out
}

fn engine_spec(model_path: PathBuf, mmproj_path: Option<PathBuf>, ctx_per_slot: u32, slots: u32) -> EngineSpec {
    EngineSpec { model_path, mmproj_path, ctx_per_slot, slots, gpu_layers: -1, extra_args: Vec::new() }
}

/// Model ids in `installed`, first occurrence order, no repeats.
fn unique_ids(installed: &[InstalledModel]) -> Vec<String> {
    let mut seen = HashSet::new();
    installed.iter().filter(|m| seen.insert(m.model_id.clone())).map(|m| m.model_id.clone()).collect()
}

/// Reclassify as a splittable research task (a team was asked for).
fn as_team_task(mut cls: Classification) -> Classification {
    if cls.task != TaskKind::Research {
        let input = cls.context_tokens_needed.saturating_sub(rules::answer_room(cls.task));
        cls.context_tokens_needed = input.saturating_add(rules::answer_room(TaskKind::Research));
        cls.task = TaskKind::Research;
    }
    cls.splittable = true;
    cls.needs_tools = true;
    cls.signals.push("team requested".to_string());
    cls
}

/// The loaded model's own pick when it is installed, capable, fits and scores
/// at least `KEEP_LOADED_SHARE` of `best`. Its alternatives start with `best`.
fn keep_loaded(cls: &Classification, ctx: &PickContext, best: &Pick, loaded_id: &str) -> Option<Pick> {
    let entry = ctx.catalog.get(loaded_id)?;
    if !ctx.installed.contains(loaded_id) {
        return None;
    }
    // Set aside by the full pick (battery or heat limits, for example): not a choice.
    if best.alternatives.iter().any(|c| c.model_id == loaded_id && c.rejected.is_some()) {
        return None;
    }
    let only = Catalog {
        schema_version: ctx.catalog.schema_version,
        updated: ctx.catalog.updated.clone(),
        models: vec![entry.clone()],
    };
    let installed: HashSet<String> = [loaded_id.to_string()].into_iter().collect();
    let sub = PickContext {
        hardware: ctx.hardware,
        catalog: &only,
        installed: &installed,
        feedback: ctx.feedback,
        speeds: ctx.speeds,
        allow_download: false,
        curated_only: ctx.curated_only,
        controls: ctx.controls,
    };
    let mut kept = picker::pick(cls, &sub).ok()?;
    if !kept.fit.fits() || kept.score.total < KEEP_LOADED_SHARE * best.score.total {
        return None;
    }
    kept.reasons.push(KEPT_LOADED_REASON.to_string());
    let mut alternatives = vec![Candidate {
        model_id: best.model_id.clone(),
        quant: best.quant.clone(),
        fit: best.fit,
        context_tokens: best.context_tokens,
        est_tokens_per_sec: best.est_tokens_per_sec,
        score: best.score,
        rejected: None,
    }];
    alternatives.extend(best.alternatives.iter().filter(|c| c.model_id != kept.model_id).cloned());
    alternatives.truncate(picker::score::MAX_ALTERNATIVES);
    kept.alternatives = alternatives;
    Some(kept)
}

/// Switch `pick` to the model's installed file `quant` when it fits at the
/// pick's context, with a reason, and drop the reason for the file it replaces.
/// A file that does not fit leaves the pick unchanged.
fn use_installed_quant(pick: &mut Pick, entry: &ModelEntry, quant: &str, hw: &HardwareSnapshot, speeds: &SpeedTable) {
    let Some(file) = entry.file(quant) else { return };
    let report = memory::fit_model(hw, entry, file, pick.with_mmproj, pick.context_tokens, 1);
    if !report.verdict.fits() {
        return;
    }
    let chosen = std::mem::replace(&mut pick.quant, file.quant.clone());
    pick.fit = report.verdict;
    pick.est_tokens_per_sec =
        speeds.get(&entry.id, &file.quant).map(|s| s.decode_tps).or_else(|| memory::est_decode_tps(hw, entry, file));
    pick.reasons.retain(|r| !r.starts_with(picker::score::HIGH_QUANT_REASON));
    pick.reasons.push(format!(
        "Uses the {} file already on this {}: the {chosen} file it would prefer is not downloaded.",
        file.quant,
        crate::hardware::machine_word()
    ));
}

/// When the plan names a separate helper model that is not installed and
/// downloads are off: use the best installed Helper-role model that fits beside
/// the lead, else let helpers share the lead model (as many as fit, at most the
/// planned count), else go solo. Adds a reason either way.
fn fix_helper_model(
    team: &mut TeamPlan,
    pick: &Pick,
    hw: &HardwareSnapshot,
    catalog: &Catalog,
    installed: &HashSet<String>,
    allow_download: bool,
    curated_only: bool,
) {
    let Some(planned) = team.helper_model_id.clone() else { return };
    if installed.contains(&planned) || allow_download {
        return;
    }
    let Some(lead) = catalog.get(&pick.model_id) else { return };
    let lead_file = lead.file(&pick.quant).unwrap_or(lead.default_file());
    let planned_name = catalog.get(&planned).map_or(planned.clone(), |m| m.name.clone());
    let cap = team.helpers_parallel.max(1);

    let fits_beside = |helper: &ModelEntry, hfile: &ModelFile, hctx: u32, n: u32| {
        let need = Need {
            weights_bytes: memory::weights_bytes(lead, lead_file, pick.with_mmproj) + memory::weights_bytes(helper, hfile, false),
            kv_bytes: memory::kv_bytes(&lead.kv, team.lead_ctx, 1) + memory::kv_bytes(&helper.kv, hctx, n),
            overhead_bytes: memory::overhead_bytes(1) + memory::overhead_bytes(n),
        };
        memory::check_fit(hw, need).verdict.fits()
    };
    let mut best: Option<(&ModelEntry, u32, u32)> = None;
    for helper in catalog.models.iter().filter(|m| {
        m.has_role(Role::Helper) && m.id != lead.id && installed.contains(&m.id) && (!curated_only || m.curated)
    }) {
        let hfile = helper.default_file();
        let hctx = agents::DEFAULT_HELPER_CONTEXT.min(helper.context_max);
        if hctx < memory::MIN_CONTEXT {
            continue;
        }
        let mut n = 0;
        while n < cap && fits_beside(helper, hfile, hctx, n + 1) {
            n += 1;
        }
        if n == 0 {
            continue;
        }
        let better = best.is_none_or(|(b, bn, _)| {
            helper
                .quality
                .tool_use
                .total_cmp(&b.quality.tool_use)
                .then(n.cmp(&bn))
                .then(b.default_file().size_bytes.cmp(&hfile.size_bytes))
                == std::cmp::Ordering::Greater
        });
        if better {
            best = Some((helper, n, hctx));
        }
    }

    if let Some((helper, n, hctx)) = best {
        team.helper_model_id = Some(helper.id.clone());
        team.helpers_parallel = n;
        team.ctx_per_helper = hctx;
        team.engine_slots = 1;
        team.reasons.push(format!(
            "{planned_name} is not downloaded: the installed {} runs the helpers ({n} at once)",
            helper.name
        ));
    } else {
        let ctx_per_helper = agents::DEFAULT_HELPER_CONTEXT.min(lead.context_max).max(memory::MIN_CONTEXT);
        let ctx_per_slot = team.lead_ctx.max(ctx_per_helper);
        let mut n = memory::max_parallel(hw, lead, lead_file, ctx_per_slot, cap);
        while n > 0 && !memory::fit_model(hw, lead, lead_file, pick.with_mmproj, ctx_per_slot, n).verdict.fits() {
            n -= 1;
        }
        if n == 0 {
            *team = TeamPlan::solo(
                pick.context_tokens,
                &format!("{planned_name} is not downloaded and {} leaves no room for helpers: one model answers", lead.name),
            );
            return;
        }
        team.helper_model_id = None;
        team.helpers_parallel = n;
        team.ctx_per_helper = ctx_per_helper;
        team.engine_slots = n;
        team.reasons.push(format!(
            "{planned_name} is not downloaded: {n} helper{} share {} instead",
            if n == 1 { "" } else { "s" },
            lead.name
        ));
    }
    team.max_subtasks = agents::MAX_SUBTASKS.min((2 * team.helpers_parallel).max(3));
}

fn task_noun(task: TaskKind) -> &'static str {
    match task {
        TaskKind::Chat => "chat",
        TaskKind::Code => "coding",
        TaskKind::Vision => "image",
        TaskKind::LongDocument => "long document",
        TaskKind::Reasoning => "reasoning",
        TaskKind::Research => "research",
    }
}

fn store_error(e: StoreError) -> anyhow::Error {
    match e {
        StoreError::Cancelled => anyhow::Error::new(Cancelled),
        other => anyhow::Error::new(other),
    }
}

impl Harness {
    /// Version 2: a shared turn on the engines; waits (saying so) while a brain
    /// scan or dial build runs. Ends early with `Cancelled` when `cancel` fires.
    pub(crate) async fn engine_turn(
        &self,
        events: &EventSink,
        cancel: &CancellationToken,
    ) -> anyhow::Result<tokio::sync::RwLockReadGuard<'_, ()>> {
        if let Ok(turn) = self.engine_gate.try_read() {
            return Ok(turn);
        }
        events(HarnessEvent::BrainProgress {
            message: "Waiting for the brain scan or dial build to finish (the model is busy with it)".to_string(),
        });
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Cancelled.into()),
            turn = self.engine_gate.read() => Ok(turn),
        }
    }

    /// Version 2: the engines alone, for a brain job; waits (saying so) for
    /// answers being written to finish.
    pub(crate) async fn engines_alone(&self, say: &impl Fn(&str)) -> tokio::sync::RwLockWriteGuard<'_, ()> {
        if let Ok(alone) = self.engine_gate.try_write() {
            return alone;
        }
        say("Waiting for the answer being written to finish");
        self.engine_gate.write().await
    }
}

fn is_cancelled(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Cancelled>() || matches!(c.downcast_ref::<StoreError>(), Some(StoreError::Cancelled)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_become_attachments_by_extension() {
        let req = RespondRequest {
            text: "look".into(),
            files: vec![
                FileInput { name: "main.rs".into(), text: "fn main() {}".into() },
                FileInput { name: "notes.txt".into(), text: "hello".into() },
                FileInput { name: "paper.PDF".into(), text: "abstract".into() },
            ],
            images: vec![ImageInput { name: "a.png".into(), mime: "image/png".into(), bytes: vec![1, 2, 3] }],
            history: vec![Turn { role: MsgRole::User, text: "hi".into() }],
            ..Default::default()
        };
        let u = user_request(&req);
        let kinds: Vec<AttachmentKind> = u.attachments.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [AttachmentKind::Code, AttachmentKind::Text, AttachmentKind::Pdf, AttachmentKind::Image]);
        assert_eq!(u.attachments[0].text_chars, Some(12));
        assert_eq!(u.attachments[3].bytes, 3);
        assert!(u.history_tokens >= TURN_OVERHEAD_TOKENS);
    }

    #[test]
    fn file_fence_outlasts_backticks_inside() {
        let block = file_block("a.md", "x ```` y");
        assert!(block.starts_with("File: a.md\n`````\n"), "{block}");
        assert!(block.ends_with("\n`````"));
        assert!(file_block("b.py", "print(1)").contains("```py\nprint(1)\n```"));
    }

    #[test]
    fn history_is_trimmed_newest_first() {
        let history: Vec<Turn> = (0..50)
            .map(|i| Turn {
                role: if i % 2 == 0 { MsgRole::User } else { MsgRole::Assistant },
                text: format!("turn {i} {}", "word ".repeat(200)),
            })
            .collect();
        let req = RespondRequest { history, text: "latest question".into(), ..Default::default() };
        let built = v2_controls::build_prompt(&req, None, &[], 4096, 1024);
        let (messages, prompt) = (built.messages, built.xray.used_tokens + v2_controls::message_overhead(&[]));
        assert!(prompt <= 4096 - 1024, "prompt {prompt}");
        assert!(messages.len() > 2 && messages.len() < 52);
        // The newest kept turn comes right before the user's turn.
        let engine::Content::Text(last_history) = &messages[messages.len() - 2].content else { panic!() };
        assert!(last_history.starts_with("turn 49 "), "{last_history}");
        let engine::Content::Text(user) = &messages.last().unwrap().content else { panic!() };
        assert_eq!(user, "latest question");
    }

    fn installed(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn loaded_model_is_kept_only_when_nearly_as_good() {
        let hw = hardware::simulate("mac-16gb").unwrap();
        let catalog = Catalog::embedded();
        let set = installed(&["qwen3.5-2b", "qwen3.5-9b"]);
        let ctx = PickContext {
            hardware: &hw,
            catalog: &catalog,
            installed: &set,
            feedback: None,
            speeds: None,
            allow_download: false,
            curated_only: true,
            controls: None,
        };
        let cls = picker::classify_rules(&UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() });
        let best = picker::pick(&cls, &ctx).unwrap();
        assert_eq!(best.model_id, "qwen3.5-9b");
        // The 2B's own score decides; whatever it is, the rule must hold both ways.
        let only = Catalog { models: vec![catalog.get("qwen3.5-2b").unwrap().clone()], ..catalog.clone() };
        let sub = PickContext { catalog: &only, ..ctx };
        let small = picker::pick(&cls, &sub).unwrap();
        let ctx = PickContext { catalog: &catalog, ..sub };
        match keep_loaded(&cls, &ctx, &best, "qwen3.5-2b") {
            Some(kept) => {
                assert!(kept.score.total >= KEEP_LOADED_SHARE * best.score.total);
                assert_eq!(kept.model_id, "qwen3.5-2b");
                assert!(kept.reasons.iter().any(|r| r == KEPT_LOADED_REASON));
                assert_eq!(kept.alternatives[0].model_id, "qwen3.5-9b");
            }
            None => assert!(small.score.total < KEEP_LOADED_SHARE * best.score.total),
        }
        // Keeping the best model itself never happens through this path, and an
        // uninstalled model is never kept.
        assert!(keep_loaded(&cls, &ctx, &best, "qwen3.5-4b").is_none());
    }

    #[test]
    fn loaded_model_set_aside_by_heat_is_not_kept() {
        let mut hw = hardware::simulate("mac-16gb").unwrap();
        hw.power = hardware::PowerSource::Battery;
        hw.thermal = hardware::ThermalState::Serious;
        let catalog = Catalog::embedded();
        let set = installed(&["qwen3.5-4b", "qwen3.5-9b"]);
        let ctx = PickContext {
            hardware: &hw,
            catalog: &catalog,
            installed: &set,
            feedback: None,
            speeds: None,
            allow_download: false,
            curated_only: true,
            controls: None,
        };
        let cls = picker::classify_rules(&UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() });
        let best = picker::pick(&cls, &ctx).unwrap();
        assert_ne!(best.model_id, "qwen3.5-9b", "hot and on battery: the 9B is set aside");
        assert!(keep_loaded(&cls, &ctx, &best, "qwen3.5-9b").is_none());
    }

    #[test]
    fn missing_helper_model_falls_back_to_sharing_the_lead() {
        let hw = hardware::simulate("mac-64gb").unwrap();
        let catalog = Catalog::embedded();
        let set = installed(&["qwen3.5-2b"]);
        let ctx = PickContext {
            hardware: &hw,
            catalog: &catalog,
            installed: &set,
            feedback: None,
            speeds: None,
            allow_download: false,
            curated_only: true,
            controls: None,
        };
        let cls = as_team_task(picker::classify_rules(&UserRequest {
            text: "Compare the three cities described in the workspace files.".into(),
            ..Default::default()
        }));
        let pick = picker::pick(&cls, &ctx).unwrap();
        assert_eq!(pick.model_id, "qwen3.5-2b");
        let mut team = agents::plan_team(&cls, &pick, &hw, &catalog);
        assert_eq!(team.mode, TeamMode::Team);
        let planned = team.helper_model_id.clone();
        fix_helper_model(&mut team, &pick, &hw, &catalog, &set, false, true);
        assert_eq!(team.mode, TeamMode::Team);
        assert_eq!(team.helper_model_id, None);
        assert!(team.helpers_parallel >= 2, "{team:?}");
        assert_eq!(team.engine_slots, team.helpers_parallel);
        if planned.is_some() {
            assert!(team.reasons.last().unwrap().contains("share Qwen 3.5 2B"), "{:?}", team.reasons);
        }
        // With downloads allowed the planned helper model stays.
        let mut allowed = agents::plan_team(&cls, &pick, &hw, &catalog);
        fix_helper_model(&mut allowed, &pick, &hw, &catalog, &set, true, true);
        assert_eq!(allowed.helper_model_id, planned);
    }

    #[test]
    fn team_request_reclassifies_as_research() {
        let cls = picker::classify_rules(&UserRequest { text: "hello".into(), ..Default::default() });
        let team = as_team_task(cls.clone());
        assert_eq!(team.task, TaskKind::Research);
        assert!(team.splittable && team.needs_tools);
        assert_eq!(
            team.context_tokens_needed - rules::answer_room(TaskKind::Research),
            cls.context_tokens_needed - rules::answer_room(cls.task)
        );
    }
}
