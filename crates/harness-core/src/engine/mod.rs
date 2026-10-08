//! Part E: engine. Runs llama.cpp's `llama-server` as a child process (bundled
//! as a sidecar in the app) and talks to it over its OpenAI-compatible API.
//!
//! One server holds one model (one per `EngineRole`); parallel slots (`-np`) let helper agents share it,
//! each slot with its own context (`-c` is the total: ctx_per_slot x slots).

use std::path::{Path, PathBuf};
use std::time::Duration;

pub mod client;

pub use client::{ChatClient, ChatMessage, ChatOptions, ChatResult, Content, Delta, MsgRole};

#[derive(Debug, Clone, PartialEq)]
pub struct EngineSpec {
    pub model_path: PathBuf,
    pub mmproj_path: Option<PathBuf>,
    /// Context per slot, tokens.
    pub ctx_per_slot: u32,
    /// Parallel slots (`-np`).
    pub slots: u32,
    /// Layers on the GPU; -1 means all.
    pub gpu_layers: i32,
    pub extra_args: Vec<String>,
}

impl EngineSpec {
    /// Can a running server with spec `self` serve a request needing `want`
    /// without restarting? Same model and projector, enough context per slot and
    /// enough slots.
    pub fn satisfies(&self, want: &EngineSpec) -> bool {
        let _ = want;
        todo!("EngineSpec::satisfies")
    }

    /// Command-line arguments for llama-server (without the binary), binding to
    /// 127.0.0.1 on `port`, no web UI.
    pub fn args(&self, port: u16) -> Vec<String> {
        let _ = port;
        todo!("EngineSpec::args")
    }
}

/// A running llama-server child process. Killed on drop.
pub struct LlamaServer {
    pub spec: EngineSpec,
    pub port: u16,
    pub base_url: String,
    child: tokio::process::Child,
}

impl LlamaServer {
    /// Spawn on a free local port, log stdout/stderr to `log_path`, and wait until
    /// `/health` answers 200 (or the process exits, or `timeout` passes).
    pub async fn start(binary: &Path, spec: EngineSpec, log_path: &Path, timeout: Duration) -> anyhow::Result<LlamaServer> {
        let _ = (binary, spec, log_path, timeout);
        todo!("LlamaServer::start")
    }

    pub fn client(&self) -> ChatClient {
        ChatClient::new(&self.base_url)
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Graceful stop (SIGTERM, then kill after 5 s).
    pub async fn stop(mut self) -> anyhow::Result<()> {
        let _ = &mut self.child;
        todo!("LlamaServer::stop")
    }
}

/// Which server a request goes to. Main holds the picked model; Helper holds a
/// separate small helper model on 64 GB+ machines; Router holds the optional
/// sorting model (picker step 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EngineRole {
    Main,
    Helper,
    Router,
}

/// Keeps at most one server per role running and swaps it when a request needs
/// a different model or more context/slots.
pub struct EngineManager {
    binary: PathBuf,
    log_dir: PathBuf,
    servers: tokio::sync::Mutex<std::collections::BTreeMap<EngineRole, LlamaServer>>,
}

impl EngineManager {
    pub fn new(binary: PathBuf, log_dir: PathBuf) -> EngineManager {
        EngineManager { binary, log_dir, servers: tokio::sync::Mutex::new(Default::default()) }
    }

    /// Reuse the running server for `role` if it satisfies `spec`, else stop it
    /// and start a new one. Returns a client for the running server.
    pub async fn ensure(&self, role: EngineRole, spec: EngineSpec) -> anyhow::Result<ChatClient> {
        let _ = (role, spec, &self.binary, &self.log_dir, &self.servers);
        todo!("EngineManager::ensure")
    }

    /// Spec of the running server for `role`, if any.
    pub async fn current_spec(&self, role: EngineRole) -> Option<EngineSpec> {
        let _ = role;
        todo!("EngineManager::current_spec")
    }

    /// Stop one role's server (e.g. free the helper model when heat rises).
    pub async fn stop(&self, role: EngineRole) -> anyhow::Result<()> {
        let _ = role;
        todo!("EngineManager::stop")
    }

    pub async fn shutdown(&self) -> anyhow::Result<()> {
        todo!("EngineManager::shutdown")
    }
}

/// Locate llama-server: `LAH_LLAMA_SERVER` env var, then a sidecar next to the
/// current executable (Tauri puts it in `Contents/MacOS/`), then `PATH`.
pub fn find_llama_server() -> Option<PathBuf> {
    todo!("engine::find_llama_server")
}
