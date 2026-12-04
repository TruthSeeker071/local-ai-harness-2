//! Events to the UI. Every stream's events go out as the Tauri event
//! `harness://event` with the payload `{stream_id, event}`.

use harness_core::harness::HarnessEvent;
use harness_core::store::InstalledModel;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// Name of the Tauri event that carries every stream's events.
pub const EVENT_NAME: &str = "harness://event";

/// Terminal events of setup and model downloads. They are app-level, not part
/// of `HarnessEvent`, and use the same `{"type": ...}` tagging.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppOnlyEvent {
    /// `start_setup` finished: the default model is on disk.
    SetupDone { installed: InstalledModel },
    /// `download_model` finished.
    DownloadDone { installed: InstalledModel },
    /// `add_model_link` finished: the model is downloaded and on the user's list.
    ModelAdded { model: harness_core::custom::CustomModel },
}

/// What one stream can carry.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum AppEvent {
    Harness(HarnessEvent),
    App(AppOnlyEvent),
}

impl From<HarnessEvent> for AppEvent {
    fn from(e: HarnessEvent) -> Self {
        AppEvent::Harness(e)
    }
}

impl From<AppOnlyEvent> for AppEvent {
    fn from(e: AppOnlyEvent) -> Self {
        AppEvent::App(e)
    }
}

/// Payload of `harness://event`.
#[derive(Debug, Clone, Serialize)]
struct Envelope<'a> {
    stream_id: &'a str,
    event: &'a AppEvent,
}

/// Send one event on a stream. A failed emit (window gone) is only logged.
pub fn emit(app: &AppHandle, stream_id: &str, event: impl Into<AppEvent>) {
    let event = event.into();
    if let Err(e) = app.emit(EVENT_NAME, Envelope { stream_id, event: &event }) {
        tracing::warn!(stream_id, "emitting an event: {e}");
    }
}

/// End a stream with `{"type": "error", message}`.
pub fn emit_error(app: &AppHandle, stream_id: &str, message: impl Into<String>) {
    emit(app, stream_id, HarnessEvent::Error { message: message.into() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_core::store::InstallSource;
    use std::path::PathBuf;

    #[test]
    fn app_events_use_the_same_tagging_as_harness_events() {
        let installed = InstalledModel {
            model_id: "qwen3.5-2b".into(),
            quant: "Q4_K_M".into(),
            path: PathBuf::from("/m/a.gguf"),
            mmproj_path: None,
            source: InstallSource::Harness,
        };
        let done = AppEvent::from(AppOnlyEvent::SetupDone { installed });
        let v = serde_json::to_value(Envelope { stream_id: "s1", event: &done }).unwrap();
        assert_eq!(v["stream_id"], "s1");
        assert_eq!(v["event"]["type"], "setup_done");
        assert_eq!(v["event"]["installed"]["model_id"], "qwen3.5-2b");

        let err = AppEvent::from(HarnessEvent::Error { message: "cancelled".into() });
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(v, serde_json::json!({"type": "error", "message": "cancelled"}));
    }

    #[test]
    fn version_2_events_pass_through_the_same_envelope() {
        let progress = AppEvent::from(HarnessEvent::BrainProgress { message: "Layer 3 of 24".into() });
        let v = serde_json::to_value(Envelope { stream_id: "scan-1", event: &progress }).unwrap();
        assert_eq!(v, serde_json::json!({"stream_id": "scan-1", "event": {"type": "brain_progress", "message": "Layer 3 of 24"}}));
        let token: harness_core::engine::sampling::TokenInfo =
            serde_json::from_value(serde_json::json!({"text": " Paris", "prob": 0.9, "logprob": -0.1})).unwrap();
        let v = serde_json::to_value(AppEvent::from(HarnessEvent::Token { token })).unwrap();
        assert_eq!(v["type"], "token");
        assert_eq!(v["token"]["text"], " Paris");
    }
}
