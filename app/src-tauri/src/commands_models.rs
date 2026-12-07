//! Bring your own model commands (docs/APP_CONTRACT.md, "Bring your own
//! model"): list the models the user added, pick a .gguf file (native dialog
//! opened from Rust, so only a file the user chose can be added), preview and
//! add a Hugging Face link, rename, remove and test. Errors reach the UI as
//! plain strings.

use crate::events::{emit, emit_error, AppOnlyEvent};
use crate::state::{AppState, StreamKind};
use harness_core::catalog::Quality;
use harness_core::custom::{CustomModel, CustomPreview, TestResult};
use harness_core::harness::{EventSink, HarnessEvent};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

type CmdResult<T> = Result<T, String>;

fn plain(e: anyhow::Error) -> String {
    format!("{e:#}")
}

fn stream_sink(app: &AppHandle, stream_id: &str) -> EventSink {
    let (app, stream_id) = (app.clone(), stream_id.to_string());
    Arc::new(move |event: HarnessEvent| emit(&app, &stream_id, event))
}

fn cancelled_or(e: &anyhow::Error, cancel: &tokio_util::sync::CancellationToken) -> String {
    use harness_core::agents::orchestrator::Cancelled;
    if cancel.is_cancelled() || e.chain().any(|c| c.is::<Cancelled>()) { "cancelled".to_string() } else { format!("{e:#}") }
}

/// The models the user added.
#[tauri::command]
pub async fn list_custom_models(state: State<'_, AppState>) -> CmdResult<Vec<CustomModel>> {
    Ok(state.harness().await?.custom_models())
}

/// Opens the native "choose a model file" dialog (only .gguf files), reads the
/// file's header and returns what it is and whether it would run here. The
/// chosen path is remembered on this side: `add_model_file` accepts only a
/// path picked here. Returns None when the user cancelled.
#[tauri::command]
pub async fn pick_model_file(window: tauri::Window, state: State<'_, AppState>) -> CmdResult<Option<CustomPreview>> {
    use tauri_plugin_dialog::DialogExt;
    let h = state.harness().await?;
    // Click-through check only: the file window cannot be clicked by a script,
    // so `LAH_E2E_MODEL_FILE` stands in for the user's choice. Release builds
    // without the `e2e` feature remove the variable at launch (main.rs).
    if let Some(path) = std::env::var_os("LAH_E2E_MODEL_FILE").filter(|p| !p.is_empty()).map(PathBuf::from) {
        let (shown, checked) = (path.clone(), path);
        let preview = tokio::task::spawn_blocking(move || h.inspect_model_file(&checked))
            .await
            .map_err(|e| format!("reading the file failed: {e}"))?
            .map_err(plain)?;
        state.grant_model_file(shown);
        return Ok(Some(preview));
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    #[allow(unused_mut)]
    let mut dialog = window.dialog().file().set_title("Choose a model file").add_filter("Model file (.gguf)", &["gguf"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_file(move |picked| {
        let _ = tx.send(picked);
    });
    let Some(picked) = rx.await.map_err(|_| "the file picker closed unexpectedly".to_string())? else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|_| format!("that file cannot be opened; choose a file on this {}", harness_core::hardware::machine_word()))?;
    let (shown, checked) = (path.clone(), path);
    let preview = tokio::task::spawn_blocking(move || h.inspect_model_file(&checked))
        .await
        .map_err(|e| format!("reading the file failed: {e}"))?
        .map_err(plain)?;
    state.grant_model_file(shown);
    Ok(Some(preview))
}

/// Adds a file picked with `pick_model_file` (any other path is refused). The
/// file stays where it is.
#[tauri::command]
pub async fn add_model_file(state: State<'_, AppState>, path: String, name: Option<String>) -> CmdResult<CustomModel> {
    let h = state.harness().await?;
    let path = PathBuf::from(path);
    if !state.model_file_granted(&path) {
        return Err("Choose the file with the Choose file button first; this app only adds files you picked.".to_string());
    }
    let added = path.clone();
    let model = tokio::task::spawn_blocking(move || h.add_model_file(&added, name))
        .await
        .map_err(|e| format!("adding the model failed: {e}"))?
        .map_err(plain)?;
    state.use_model_file_grant(&path);
    Ok(model)
}

/// Looks up a Hugging Face link (size and license) without downloading it.
#[tauri::command]
pub async fn preview_model_link(state: State<'_, AppState>, link: String) -> CmdResult<CustomPreview> {
    state.harness().await?.preview_model_link(&link).await.map_err(plain)
}

/// Downloads a model from a Hugging Face link and adds it. The stream carries
/// the download events, then `{"type": "model_added", "model": ...}`, or an error.
#[tauri::command]
pub async fn add_model_link(
    app: AppHandle,
    state: State<'_, AppState>,
    stream_id: String,
    link: String,
    name: Option<String>,
) -> CmdResult<()> {
    let h = state.harness().await?;
    let cancel = state.open_stream(&stream_id, StreamKind::Download)?;
    let sink = stream_sink(&app, &stream_id);
    tauri::async_runtime::spawn(async move {
        let result = h.add_model_link(&link, name, sink, cancel.clone()).await;
        app.state::<AppState>().close_stream(&stream_id);
        match result {
            Ok(model) => emit(&app, &stream_id, AppOnlyEvent::ModelAdded { model }),
            Err(e) => emit_error(&app, &stream_id, cancelled_or(&e, &cancel)),
        }
    });
    Ok(())
}

/// Renames a model of the user's and/or sets its quality scores.
#[tauri::command]
pub async fn update_custom_model(
    state: State<'_, AppState>,
    id: String,
    name: Option<String>,
    quality: Option<Quality>,
) -> CmdResult<CustomModel> {
    state.harness().await?.update_custom_model(&id, name, quality).map_err(plain)
}

/// Takes a model off the list (and its pins). Deletes the file only when this
/// app downloaded it and `delete_download` is true.
#[tauri::command]
pub async fn remove_custom_model(state: State<'_, AppState>, id: String, delete_download: bool) -> CmdResult<()> {
    state.harness().await?.remove_custom_model(&id, delete_download).await.map_err(plain)
}

/// Loads an installed model and asks it for one short sentence. The stream
/// carries the engine loading events; the result is also the return value.
#[tauri::command]
pub async fn test_model(
    app: AppHandle,
    state: State<'_, AppState>,
    stream_id: String,
    model_id: String,
) -> CmdResult<TestResult> {
    let h = state.harness().await?;
    let cancel = state.open_stream(&stream_id, StreamKind::Message)?;
    let sink = stream_sink(&app, &stream_id);
    let result = tokio::select! {
        r = h.test_model(&model_id, sink) => r.map_err(|e| cancelled_or(&e, &cancel)),
        () = cancel.cancelled() => Err("cancelled".to_string()),
    };
    state.close_stream(&stream_id);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::AppEvent;
    use harness_core::custom::{CustomSource, GgufInfo};
    use std::path::Path;

    #[test]
    fn model_added_event_has_the_contract_shape() {
        let model = CustomModel {
            id: "my-x-abc123".into(),
            name: "X".into(),
            source: CustomSource::HuggingFace { repo: "o/r".into(), file: "f.gguf".into() },
            info: GgufInfo {
                architecture: "llama".into(),
                name: None,
                params: Some(1),
                context_length: None,
                block_count: None,
                embedding_length: None,
                head_count: None,
                head_count_kv: None,
                quant_label: "Q4_K_M".into(),
                has_chat_template: true,
                license: None,
                size_bytes: 10,
            },
            quality: Quality::default(),
            quality_estimated: true,
            added: "2026-01-01T00:00:00Z".into(),
            tested: None,
        };
        let v = serde_json::to_value(AppEvent::from(AppOnlyEvent::ModelAdded { model })).unwrap();
        assert_eq!(v["type"], "model_added");
        assert_eq!(v["model"]["id"], "my-x-abc123");
        assert_eq!(v["model"]["source"], serde_json::json!({"type": "hugging_face", "repo": "o/r", "file": "f.gguf"}));
        assert_eq!(v["model"]["tested"], serde_json::Value::Null);
    }

    #[test]
    fn only_picked_model_files_are_granted_and_the_grant_is_used_up() {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::new(dir.path().to_path_buf());
        let picked = Path::new("/Users/me/models/a.gguf");
        assert!(!st.model_file_granted(picked));
        st.grant_model_file(picked.to_path_buf());
        assert!(st.model_file_granted(picked));
        assert!(!st.model_file_granted(Path::new("/Users/me/models/b.gguf")));
        // A picked attachment is not a picked model file, and the other way round.
        assert!(!st.take_file_grant(picked));
        st.use_model_file_grant(picked);
        assert!(!st.model_file_granted(picked));
    }
}
