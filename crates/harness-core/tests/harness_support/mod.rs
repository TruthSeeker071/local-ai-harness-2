//! Shared setup for the `harness_*` tests: a temp data dir with the dev model
//! symlinked in (never copied), an event recorder, and skip checks.
#![allow(dead_code)]

use harness_core::harness::{EventSink, HarnessConfig, HarnessEvent, RouterChoice};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const DEV_MODEL_ID: &str = "qwen3.5-2b";
pub const DEV_MODEL_FILE: &str = "Qwen3.5-2B-Q4_K_M.gguf";

/// The dev model: `LAH_DEV_MODEL`, else the app's models folder.
pub fn dev_model() -> Option<PathBuf> {
    let path = std::env::var_os("LAH_DEV_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| harness_core::paths::v1_models_folder().unwrap_or_else(harness_core::paths::models_dir).join(DEV_MODEL_ID).join(DEV_MODEL_FILE));
    path.is_file().then_some(path)
}

/// A temp data dir; with `link_dev_model` the dev model is symlinked into
/// `models/qwen3.5-2b/`. Returns None (with a note) when the model is wanted but missing.
pub fn data_dir(link_dev_model: bool) -> Option<tempfile::TempDir> {
    let dir = tempfile::tempdir().expect("temp dir");
    if link_dev_model {
        let Some(model) = dev_model() else {
            eprintln!("note: dev model not found, skipping");
            return None;
        };
        let target = dir.path().join("models").join(DEV_MODEL_ID);
        std::fs::create_dir_all(&target).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&model, target.join(DEV_MODEL_FILE)).expect("symlink the dev model");
        // Symlinks need Developer Mode on Windows; a hard link only the same volume.
        #[cfg(not(unix))]
        std::fs::hard_link(&model, target.join(DEV_MODEL_FILE)).expect("hard-link the dev model");
    }
    Some(dir)
}

/// Config for a temp data dir: curated only, the loaded-model router on (the
/// default is rules only), agents on.
pub fn config(dir: &tempfile::TempDir, simulate: Option<&str>) -> HarnessConfig {
    HarnessConfig {
        data_dir: dir.path().to_path_buf(),
        simulate: simulate.map(str::to_string),
        router: RouterChoice::LoadedModel,
        ..HarnessConfig::default()
    }
}

/// llama-server, or None with a note.
pub fn llama_server() -> Option<PathBuf> {
    let found = harness_core::engine::find_llama_server();
    if found.is_none() {
        eprintln!("note: llama-server not found, skipping live test");
    }
    found
}

/// Collects every event with the time it arrived.
#[derive(Clone, Default)]
pub struct Recorder {
    pub events: Arc<Mutex<Vec<(std::time::Instant, HarnessEvent)>>>,
}

impl Recorder {
    pub fn sink(&self) -> EventSink {
        let events = self.events.clone();
        Arc::new(move |e| events.lock().unwrap().push((std::time::Instant::now(), e)))
    }

    pub fn all(&self) -> Vec<HarnessEvent> {
        self.events.lock().unwrap().iter().map(|(_, e)| e.clone()).collect()
    }

    pub fn clear(&self) {
        self.events.lock().unwrap().clear();
    }

    /// Concatenated `Delta` text.
    pub fn text(&self) -> String {
        self.all()
            .into_iter()
            .filter_map(|e| match e {
                HarnessEvent::Delta { text } => Some(text),
                _ => None,
            })
            .collect()
    }

    /// Event type names in order, with runs of the same type collapsed.
    pub fn kinds(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in self.all() {
            let v = serde_json::to_value(&e).unwrap();
            let kind = v["type"].as_str().unwrap_or("?").to_string();
            if out.last() != Some(&kind) {
                out.push(kind);
            }
        }
        out
    }
}
