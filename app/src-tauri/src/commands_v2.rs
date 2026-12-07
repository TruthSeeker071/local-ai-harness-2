//! Version 2 commands (docs/APP_CONTRACT.md, "Version 2"): controls with their
//! change log, the what-if preview, the tokenizer and next-word peeks, rewrites
//! from a chosen word ("branch"), brain scans and brain dials. Errors reach the
//! UI as plain strings. Progress and answers use the same `harness://event`
//! envelope as version 1 (step, token, trace and brain_progress events).

use crate::events::emit_error;
use crate::files;
use crate::state::{AppState, StreamKind};
use harness_core::controls::{self, Change, Controls, Dial, Knob};
use harness_core::engine::sampling::{TokenAlt, TokenPiece};
use harness_core::harness::{BrainTarget, BranchRequest, DialDraft, EventSink, Harness, HarnessEvent, WhatIf};
use harness_core::picker::UserRequest;
use harness_core::xray::BrainScan;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

type CmdResult<T> = Result<T, String>;

/// Largest settings file `import_controls_file` reads.
pub const MAX_IMPORT_BYTES: u64 = 1024 * 1024;

fn plain(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// Event sink that forwards every harness event on `stream_id` unchanged.
fn stream_sink(app: &AppHandle, stream_id: &str) -> EventSink {
    let (app, stream_id) = (app.clone(), stream_id.to_string());
    Arc::new(move |event: HarnessEvent| crate::events::emit(&app, &stream_id, event))
}

// ---- controls ---------------------------------------------------------------

#[tauri::command]
pub async fn get_controls(state: State<'_, AppState>) -> CmdResult<Controls> {
    Ok(state.harness().await?.controls())
}

/// Validate, apply and save; the error lists every problem in plain words.
#[tauri::command]
pub async fn save_controls(state: State<'_, AppState>, controls: Controls) -> CmdResult<Vec<Change>> {
    state.harness().await?.save_controls(controls).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn undo_change(state: State<'_, AppState>, change_id: u64) -> CmdResult<Change> {
    state.harness().await?.undo_change(change_id).map_err(plain)
}

#[tauri::command]
pub async fn reset_controls(state: State<'_, AppState>, section: String) -> CmdResult<Vec<Change>> {
    state.harness().await?.reset_controls(&section).map_err(plain)
}

/// Asks where to save (native save dialog), then writes the exported controls
/// there. The path comes from the dialog only, never from the webview.
/// Returns the path, or None when the user cancelled.
#[tauri::command]
pub async fn export_controls_file(window: tauri::Window, state: State<'_, AppState>) -> CmdResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let h = state.harness().await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    #[allow(unused_mut)]
    let mut dialog = window
        .dialog()
        .file()
        .set_title("Export your settings")
        .set_file_name("Local AI Harness 2 settings.json")
        .add_filter("Settings file", &["json"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }
    dialog.save_file(move |picked| {
        let _ = tx.send(picked);
    });
    let Some(picked) = rx.await.map_err(|_| "the save dialog closed unexpectedly".to_string())? else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|_| format!("that place cannot be saved to; choose a folder on this {}", harness_core::hardware::machine_word()))?;
    let json = h.export_controls();
    let shown = path.display().to_string();
    tokio::task::spawn_blocking(move || files::write_atomic(&path, json.as_bytes()))
        .await
        .map_err(|e| format!("saving the file failed: {e}"))?
        .map_err(|e| format!("Could not save {shown}: {e:#}"))?;
    Ok(Some(shown))
}

/// Asks for a settings file (native open dialog), reads at most 1 MB of it and
/// returns the validated controls for the UI to preview. Never applies them:
/// applying is a separate `save_controls` after the user saw the changes.
/// Returns None when the user cancelled.
#[tauri::command]
pub async fn import_controls_file(window: tauri::Window, state: State<'_, AppState>) -> CmdResult<Option<Controls>> {
    use tauri_plugin_dialog::DialogExt;
    let h = state.harness().await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    #[allow(unused_mut)]
    let mut dialog = window.dialog().file().set_title("Import settings").add_filter("Settings file", &["json"]);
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
    let text = tokio::task::spawn_blocking(move || read_settings_file(&path))
        .await
        .map_err(|e| format!("reading the file failed: {e}"))??;
    h.preview_import(&text).map(Some).map_err(|e| e.to_string())
}

/// Reads a settings file of at most `MAX_IMPORT_BYTES`, as text.
pub fn read_settings_file(path: &Path) -> CmdResult<String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let file = std::fs::File::open(path).map_err(|e| format!("Could not open {name}: {e}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_IMPORT_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("Could not read {name}: {e}"))?;
    if bytes.len() as u64 > MAX_IMPORT_BYTES {
        return Err(format!("{name} is larger than 1 MB, so it is not a settings export from this app."));
    }
    String::from_utf8(bytes).map_err(|_| format!("{name} is not a text file, so it is not a settings export from this app."))
}

/// Every knob with its label, explanation, range and default.
#[tauri::command]
pub fn list_knobs() -> Vec<Knob> {
    controls::knobs()
}

/// What the app would do for a message under `controls` (not saved), on this
/// Mac or a simulated one. Runs nothing.
#[tauri::command]
pub async fn what_if(
    state: State<'_, AppState>,
    request: UserRequest,
    controls: Controls,
    profile: Option<String>,
) -> CmdResult<WhatIf> {
    state.harness().await?.what_if(&request, &controls, profile.as_deref()).await.map_err(plain)
}

/// Simulated machines for the what-if preview.
#[tauri::command]
pub fn list_profiles() -> Vec<String> {
    harness_core::hardware::profile_names().iter().map(|s| s.to_string()).collect()
}

// ---- words ------------------------------------------------------------------

#[tauri::command]
pub async fn tokenize_text(state: State<'_, AppState>, model_id: Option<String>, text: String) -> CmdResult<Vec<TokenPiece>> {
    state.harness().await?.tokenize(model_id.as_deref(), &text).await.map_err(plain)
}

#[tauri::command]
pub async fn next_words(
    state: State<'_, AppState>,
    model_id: Option<String>,
    text: String,
    top_n: u32,
) -> CmdResult<Vec<TokenAlt>> {
    state.harness().await?.next_words(model_id.as_deref(), &text, top_n.clamp(1, 20)).await.map_err(plain)
}

/// Rewrite an answer from a chosen word, in the background, streamed like
/// `send_message` (decided, step, delta, token, trace, then done or error) and
/// stopped with `cancel_stream`.
#[tauri::command]
pub async fn branch_message(
    app: AppHandle,
    state: State<'_, AppState>,
    stream_id: String,
    request: BranchRequest,
) -> CmdResult<()> {
    let (cancel, h) = state.open_message(&stream_id).await?;
    let sink = stream_sink(&app, &stream_id);
    tauri::async_runtime::spawn(async move {
        let branch_cancel = cancel.clone();
        // `branch` emits `done` or `error` itself; a panic ends the stream with `error`.
        let result = tokio::spawn(async move { h.branch(request, sink, branch_cancel).await }).await;
        app.state::<AppState>().close_stream(&stream_id);
        if let Err(e) = result {
            tracing::error!(stream_id, "rewrite stopped: {e}");
            let message = if cancel.is_cancelled() {
                "cancelled".to_string()
            } else {
                "the rewrite stopped because of an internal error".to_string()
            };
            emit_error(&app, &stream_id, message);
        }
    });
    Ok(())
}

// ---- brain --------------------------------------------------------------------

/// Scan the model's layers for one word; `brain_progress` events arrive on
/// `stream_id` while it runs.
#[tauri::command]
pub async fn brain_scan(app: AppHandle, state: State<'_, AppState>, stream_id: String, target: BrainTarget) -> CmdResult<BrainScan> {
    let (cancel, h) = open_brain(&state, &stream_id).await?;
    let result = h.brain_scan_until(target, stream_sink(&app, &stream_id), &cancel).await;
    state.close_stream(&stream_id);
    result.map_err(plain)
}

/// Build a brain dial from examples and save it; `brain_progress` events
/// arrive on `stream_id`.
#[tauri::command]
pub async fn build_dial(app: AppHandle, state: State<'_, AppState>, stream_id: String, draft: DialDraft) -> CmdResult<Dial> {
    let (cancel, h) = open_brain(&state, &stream_id).await?;
    let result = h.build_dial_until(draft, stream_sink(&app, &stream_id), &cancel).await;
    state.close_stream(&stream_id);
    result.map_err(plain)
}

/// Register a brain job as a stream, so `cancel_stream` (the Stop button) and
/// quitting the app stop it, then take the harness.
async fn open_brain(state: &AppState, stream_id: &str) -> CmdResult<(tokio_util::sync::CancellationToken, Arc<Harness>)> {
    let cancel = state.open_stream(stream_id, StreamKind::Brain)?;
    match state.harness().await {
        Ok(h) => Ok((cancel, h)),
        Err(e) => {
            state.close_stream(stream_id);
            Err(e)
        }
    }
}

#[tauri::command]
pub async fn delete_dial(state: State<'_, AppState>, dial_id: String) -> CmdResult<()> {
    state.harness().await?.delete_dial(&dial_id).map_err(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_read_at_most_one_megabyte_of_text() {
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("ok.json");
        std::fs::write(&ok, Controls::default().export_json()).unwrap();
        let text = read_settings_file(&ok).unwrap();
        assert!(Controls::import_json(&text).is_ok());

        let big = dir.path().join("big.json");
        std::fs::write(&big, vec![b' '; MAX_IMPORT_BYTES as usize + 1]).unwrap();
        assert!(read_settings_file(&big).unwrap_err().contains("larger than 1 MB"));

        let exact = dir.path().join("exact.json");
        std::fs::write(&exact, vec![b' '; MAX_IMPORT_BYTES as usize]).unwrap();
        assert!(read_settings_file(&exact).is_ok(), "exactly 1 MB is allowed");

        let binary = dir.path().join("bin.json");
        std::fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_settings_file(&binary).unwrap_err().contains("not a text file"));

        assert!(read_settings_file(&dir.path().join("missing.json")).unwrap_err().contains("Could not open"));
    }

    #[test]
    fn profiles_are_listed() {
        let p = list_profiles();
        assert!(p.iter().any(|n| n == "mac-16gb"), "{p:?}");
    }
}
