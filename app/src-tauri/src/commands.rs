//! Tauri commands, one per entry of the app contract (docs/APP_CONTRACT.md).
//! Errors reach the UI as plain strings. Long work (setup, downloads, answers)
//! runs in the background and reports on its stream through `harness://event`.

use crate::events::{emit, emit_error, AppOnlyEvent};
use crate::files::{self, Attachment, ConversationSummary};
use crate::gate::{AppGate, StreamPermissions};
use crate::router_status::{self, RouterStatus};
use crate::snapshot;
use crate::state::{AppState, Settings, StreamKind};
use harness_core::agents::orchestrator::Cancelled;
use harness_core::agents::PermissionDecision;
use harness_core::catalog::{Capability, License, Role};
use harness_core::feedback::{Signal, SpeedSample};
use harness_core::store::InstallSource;
use harness_core::harness::{EventSink, HarnessEvent, NeedsDownload, RespondRequest, Status};
use harness_core::memory::{self, FitVerdict};
use harness_core::task::TaskKind;
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::{AppHandle, Manager, State};
use tokio_util::sync::CancellationToken;

type CmdResult<T> = Result<T, String>;

fn plain(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// Event sink that forwards every harness event on `stream_id` unchanged.
fn stream_sink(app: &AppHandle, stream_id: &str) -> EventSink {
    let (app, stream_id) = (app.clone(), stream_id.to_string());
    Arc::new(move |event: HarnessEvent| emit(&app, &stream_id, event))
}

/// "cancelled" for a stopped stream, the error chain otherwise.
fn error_message(e: &anyhow::Error, cancel: &CancellationToken) -> String {
    if cancel.is_cancelled() || e.chain().any(|c| c.is::<Cancelled>()) { "cancelled".to_string() } else { format!("{e:#}") }
}

#[tauri::command]
pub async fn get_status(state: State<'_, AppState>) -> CmdResult<Status> {
    Ok(state.harness().await?.status().await)
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings()
}

#[tauri::command]
pub async fn save_settings(state: State<'_, AppState>, settings: Settings) -> CmdResult<()> {
    state.apply_settings(settings).await.map_err(plain)
}

/// Download the default model when missing. Ends with `setup_done` or `error`.
#[tauri::command]
pub async fn start_setup(app: AppHandle, state: State<'_, AppState>, stream_id: String) -> CmdResult<()> {
    let h = state.harness().await?;
    let cancel = state.open_stream(&stream_id, StreamKind::Download)?;
    let sink = setup_snapshots(&app, stream_sink(&app, &stream_id));
    tauri::async_runtime::spawn(async move {
        let result = h.setup_default(sink, cancel.clone()).await;
        app.state::<AppState>().close_stream(&stream_id);
        match result {
            Ok(installed) => emit(&app, &stream_id, AppOnlyEvent::SetupDone { installed }),
            Err(e) => emit_error(&app, &stream_id, error_message(&e, &cancel)),
        }
    });
    Ok(())
}

/// Testing aid: with `LAH_E2E_SNAPSHOT` set, `sink` also saves the window as
/// `<stem>-setup-<percent>.png` when the download first reaches each of
/// `snapshot::SETUP_SNAPSHOT_PERCENTS`. Without it, `sink` is returned as is.
fn setup_snapshots(app: &AppHandle, sink: EventSink) -> EventSink {
    let Some(base) = snapshot::snapshot_path() else { return sink };
    let app = app.clone();
    let next = AtomicUsize::new(0);
    Arc::new(move |event: HarnessEvent| {
        let percent = match &event {
            HarnessEvent::Download { progress } => {
                progress.downloaded_bytes.saturating_mul(100).checked_div(progress.total_bytes)
            }
            _ => None,
        };
        sink(event);
        let Some(percent) = percent else { return };
        let i = next.load(Ordering::Relaxed);
        let Some(&target) = snapshot::SETUP_SNAPSHOT_PERCENTS.get(i) else { return };
        if percent < target || next.compare_exchange(i, i + 1, Ordering::Relaxed, Ordering::Relaxed).is_err() {
            return;
        }
        let (app, path) = (app.clone(), snapshot::sibling_path(&base, &format!("setup-{target}")));
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(SNAPSHOT_SETTLE).await;
            match snapshot::snapshot_main_window(&app, &path).await {
                Ok(()) => tracing::info!(path = %path.display(), "setup snapshot saved"),
                Err(e) => tracing::warn!("setup snapshot: {e:#}"),
            }
        });
    })
}

/// Runs `fut` as its own task, so a panic in it comes back as a plain-language
/// error instead of ending the caller silently.
async fn catch_panic<T: Send + 'static>(fut: impl Future<Output = T> + Send + 'static) -> Result<T, String> {
    tokio::spawn(fut).await.map_err(|e| {
        let detail = match e.try_into_panic() {
            Ok(p) => p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "no details".to_string()),
            Err(e) => e.to_string(),
        };
        format!("the answer stopped because of an internal error ({detail})")
    })
}

/// Answer one message in the background. The harness ends the stream with
/// `done` or `error`; a needed download ends it with `needs_download` then
/// `error`; a panic in the harness ends it with `error`.
#[tauri::command]
pub async fn send_message(
    app: AppHandle,
    state: State<'_, AppState>,
    stream_id: String,
    request: RespondRequest,
) -> CmdResult<()> {
    let (cancel, h) = state.open_message(&stream_id).await?;
    let stream = Arc::new(StreamPermissions::default());
    let gate = Arc::new(AppGate::new(state.permissions.clone(), stream.clone(), cancel.clone()));
    let wants_vision = !request.images.is_empty();
    let sink: EventSink = {
        let (app, stream_id, permissions) = (app.clone(), stream_id.clone(), state.permissions.clone());
        Arc::new(move |event: HarnessEvent| match event {
            HarnessEvent::Permission { request_id, request } => {
                // Show the UI an app-wide id; skip the question for tools allowed this session.
                if let Some(app_id) = permissions.register(&stream, request_id, &request) {
                    emit(&app, &stream_id, HarnessEvent::Permission { request_id: app_id, request });
                }
            }
            HarnessEvent::NeedsDownload { ref model_id, .. } => {
                if wants_vision {
                    app.state::<AppState>().note_vision_wanted(model_id);
                }
                emit(&app, &stream_id, event);
            }
            other => emit(&app, &stream_id, other),
        })
    };
    tauri::async_runtime::spawn(async move {
        let respond_cancel = cancel.clone();
        let result = catch_panic(async move { h.respond(request, gate, sink, respond_cancel).await }).await;
        app.state::<AppState>().close_stream(&stream_id);
        match result {
            // `respond` emits `done` or `error` itself, except for a needed download.
            Ok(Err(e)) => {
                if let Some(nd) = e.downcast_ref::<NeedsDownload>() {
                    emit_error(&app, &stream_id, nd.to_string());
                }
            }
            Ok(Ok(_)) => {}
            Err(panicked) => {
                tracing::error!(stream_id, "{panicked}");
                let message = if cancel.is_cancelled() { "cancelled".to_string() } else { panicked };
                emit_error(&app, &stream_id, message);
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub fn cancel_stream(state: State<'_, AppState>, stream_id: String) {
    state.cancel_stream(&stream_id);
}

/// The user's answer to a permission question. Answers to questions that are
/// no longer waiting (stream stopped, timed out) are ignored.
#[tauri::command]
pub fn answer_permission(state: State<'_, AppState>, request_id: u64, decision: PermissionDecision) {
    if !state.permissions.answer(request_id, decision) {
        tracing::info!(request_id, "permission answer for a question that is no longer waiting");
    }
}

#[tauri::command]
pub async fn record_feedback(
    state: State<'_, AppState>,
    model_id: String,
    task: TaskKind,
    signal: Signal,
) -> CmdResult<()> {
    state.harness().await?.record_feedback(&model_id, task, signal).map_err(plain)
}

/// Download one catalog model. Ends with `download_done` or `error`. The
/// vision projector comes too when the download was suggested for an image.
#[tauri::command]
pub async fn download_model(
    app: AppHandle,
    state: State<'_, AppState>,
    stream_id: String,
    model_id: String,
) -> CmdResult<()> {
    let h = state.harness().await?;
    let catalog = h.catalog();
    let entry = catalog.get(&model_id).ok_or_else(|| format!("unknown model {model_id:?}"))?;
    let with_mmproj = state.take_vision_wanted(&model_id) && entry.mmproj.is_some();
    let cancel = state.open_stream(&stream_id, StreamKind::Download)?;
    let sink = stream_sink(&app, &stream_id);
    tauri::async_runtime::spawn(async move {
        let result = h.download(&model_id, with_mmproj, sink, cancel.clone()).await;
        let st = app.state::<AppState>();
        st.close_stream(&stream_id);
        match result {
            Ok(installed) => emit(&app, &stream_id, AppOnlyEvent::DownloadDone { installed }),
            Err(e) => {
                if with_mmproj {
                    st.note_vision_wanted(&model_id);
                }
                emit_error(&app, &stream_id, error_message(&e, &cancel));
            }
        }
    });
    Ok(())
}

/// One row of `list_models`.
#[derive(Debug, Clone, Serialize)]
pub struct ModelRow {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub params_b: f32,
    /// Size of the default file (or of the installed copy's quant).
    pub size_bytes: u64,
    pub license: License,
    pub installed: bool,
    /// Who owns the installed copy when this app has none of its own ("Local
    /// AI Harness 1", "LM Studio" ...). Such a copy is only read, never removed.
    pub installed_elsewhere: Option<String>,
    /// Fit of the default file at the minimum context, one sequence.
    pub fit: FitVerdict,
    /// Measured speed when known, else the estimate (None when it does not fit).
    pub est_tokens_per_sec: Option<f32>,
    /// True when `est_tokens_per_sec` was measured on this Mac (speed test or answers).
    pub speed_measured: bool,
    pub curated: bool,
    pub capabilities: Vec<Capability>,
    pub roles: Vec<Role>,
    /// The first-launch default for this machine.
    pub is_default: bool,
    /// A model the user added (a file on this Mac or a Hugging Face link).
    pub custom: bool,
    /// A catalog model that is not installed and can be downloaded. False for
    /// installed models and for added files that went missing.
    pub can_download: bool,
    /// Why an added model cannot run ("The file was moved or deleted"), else None.
    pub unavailable_reason: Option<String>,
}

/// Curated catalog models plus anything installed, in catalog order.
#[tauri::command]
pub async fn list_models(state: State<'_, AppState>) -> CmdResult<Vec<ModelRow>> {
    let h = state.harness().await?;
    let status = h.status().await;
    let hw = &status.hardware;
    let catalog = h.catalog();
    let installed = h.installed();
    let speeds = h.speed_table();
    let default_id = status.default_model.as_ref().map(|p| p.model_id.as_str());
    let mut rows = Vec::new();
    for m in &catalog.models {
        let mine: Vec<_> = installed.iter().filter(|i| i.model_id == m.id).collect();
        if !m.curated && mine.is_empty() {
            continue;
        }
        let file = mine.iter().find_map(|i| m.file(&i.quant)).unwrap_or(m.default_file());
        let fit = memory::fit_model(hw, m, file, false, memory::MIN_CONTEXT, 1).verdict;
        let measured = mine.iter().find_map(|i| speeds.get(&m.id, &i.quant)).or_else(|| speeds.get(&m.id, &file.quant));
        let est_tokens_per_sec = match measured {
            Some(s) => Some(s.decode_tps),
            None => memory::est_decode_tps(hw, m, file).filter(|_| fit.fits()),
        };
        rows.push(ModelRow {
            id: m.id.clone(),
            name: m.name.clone(),
            vendor: m.vendor.clone(),
            params_b: m.params_b,
            size_bytes: file.size_bytes,
            license: m.license.clone(),
            installed: !mine.is_empty(),
            installed_elsewhere: if mine.iter().any(|i| i.source == InstallSource::Harness) {
                None
            } else {
                mine.first().and_then(|i| i.source.owner_label()).map(str::to_string)
            },
            fit,
            est_tokens_per_sec,
            speed_measured: measured.is_some(),
            curated: m.curated,
            capabilities: m.capabilities.clone(),
            roles: m.roles.clone(),
            is_default: default_id == Some(m.id.as_str()),
            custom: harness_core::custom::is_custom_entry(m),
            can_download: mine.is_empty() && m.default_file().local_path.is_none(),
            unavailable_reason: (mine.is_empty() && m.default_file().local_path.is_some())
                .then(|| harness_core::custom::FILE_GONE.to_string()),
        });
    }
    Ok(rows)
}

#[tauri::command]
pub async fn remove_model(state: State<'_, AppState>, model_id: String) -> CmdResult<()> {
    state.harness().await?.remove_model(&model_id).await.map_err(plain)
}

/// Short fixed benchmark on the default (or best installed) model.
#[tauri::command]
pub async fn run_speed_test(state: State<'_, AppState>) -> CmdResult<SpeedSample> {
    let h = state.harness().await?;
    h.speed_test(None, Arc::new(|_| {})).await.map_err(plain)
}

/// Whether the optional task routers can run: Apple's on-device model (through
/// its helper) and the Arch-Router model (installed, and its license).
#[tauri::command]
pub async fn get_router_status(state: State<'_, AppState>) -> CmdResult<RouterStatus> {
    let h = state.harness().await?;
    let arch_router = router_status::arch_router_status(&h.catalog(), &h.installed());
    let apple = router_status::apple_status(router_status::find_apple_helper().as_deref()).await;
    Ok(RouterStatus { apple, arch_router })
}

#[tauri::command]
pub fn list_conversations(state: State<'_, AppState>) -> CmdResult<Vec<ConversationSummary>> {
    state.conversations.list().map_err(plain)
}

#[tauri::command]
pub fn load_conversation(state: State<'_, AppState>, id: String) -> CmdResult<Option<Value>> {
    state.conversations.load(&id).map_err(plain)
}

#[tauri::command]
pub fn save_conversation(state: State<'_, AppState>, id: String, data: Value) -> CmdResult<()> {
    state.conversations.save(&id, &data).map_err(plain)
}

#[tauri::command]
pub fn delete_conversation(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.conversations.delete(&id).map_err(plain)
}

/// The file picker for attachments. The chosen files become readable by
/// `read_attachment` (each once), like files dropped on the window.
#[tauri::command]
pub async fn pick_files(window: tauri::Window, state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    #[allow(unused_mut)]
    let mut dialog = window.dialog().file();
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_files(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx.await.map_err(|_| "the file picker closed unexpectedly".to_string())?.unwrap_or_default();
    // Paths that are not valid UTF-8 could not come back unchanged from the UI.
    let paths: Vec<String> =
        picked.into_iter().filter_map(|f| f.into_path().ok()).filter_map(|p| p.to_str().map(str::to_string)).collect();
    state.grant_files(paths.iter().map(PathBuf::from));
    Ok(paths)
}

/// Reads a file the user picked (`pick_files`) or dropped on the window. Any
/// other path is refused, so script in the webview cannot read other files.
#[tauri::command]
pub async fn read_attachment(state: State<'_, AppState>, path: String) -> CmdResult<Attachment> {
    let path = PathBuf::from(path);
    if !state.take_file_grant(&path) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Err(format!("{name} can only be attached by choosing it with the attach button or dropping it on the window"));
    }
    tokio::task::spawn_blocking(move || files::read_attachment(&path))
        .await
        .map_err(|e| format!("reading the file failed: {e}"))?
        .map_err(plain)
}

/// End-to-end test switches from the environment.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct E2eConfig {
    /// `LAH_E2E_AUTOSEND`: text the UI sends on launch.
    pub autosend: Option<String>,
    /// `LAH_E2E_EXIT=1`: quit after writing the result.
    pub exit_after: bool,
    /// `LAH_E2E_DRIVE=1`: the UI runs its click-through check of the real
    /// screens (app/src/ui/e2e-drive.ts) instead of one autosent message.
    pub drive: bool,
}

impl E2eConfig {
    pub fn from_env() -> E2eConfig {
        E2eConfig {
            autosend: std::env::var("LAH_E2E_AUTOSEND").ok().filter(|s| !s.trim().is_empty()),
            exit_after: std::env::var("LAH_E2E_EXIT").is_ok_and(|v| v.trim() == "1"),
            drive: std::env::var("LAH_E2E_DRIVE").is_ok_and(|v| v.trim() == "1"),
        }
    }
}

#[tauri::command]
pub fn get_e2e_config() -> E2eConfig {
    E2eConfig::from_env()
}

/// Writes `<data_dir>/e2e-result.json`. When `LAH_E2E_SNAPSHOT` names a file,
/// first saves a PNG of the window there (a failed snapshot is only logged).
/// Async, so the snapshot's main-thread work never waits on this command.
#[tauri::command]
pub async fn write_e2e_result(app: AppHandle, state: State<'_, AppState>, result: Value) -> CmdResult<()> {
    if let Some(path) = snapshot::snapshot_path() {
        // Let the UI paint the finished answer first.
        tokio::time::sleep(SNAPSHOT_SETTLE).await;
        match snapshot::snapshot_main_window(&app, &path).await {
            Ok(()) => tracing::info!(path = %path.display(), "window snapshot saved"),
            Err(e) => tracing::warn!("window snapshot: {e:#}"),
        }
    }
    files::write_json(&state.data_dir.join("e2e-result.json"), &result).map_err(plain)
}

/// Click-through check: saves the window as `<LAH_E2E_SHOTS>/<name>.png`.
/// Does nothing when `LAH_E2E_SHOTS` is not set (release builds without the
/// `e2e` feature remove it at launch). `name` may only use a-z, 0-9 and `-`.
#[tauri::command]
pub async fn e2e_snapshot(app: AppHandle, name: String) -> CmdResult<()> {
    let Some(dir) = snapshot::shots_dir() else { return Ok(()) };
    if !snapshot::valid_shot_name(&name) {
        return Err("a snapshot name uses only a-z, 0-9 and -".to_string());
    }
    let path = dir.join(format!("{name}.png"));
    // Let the UI paint first.
    tokio::time::sleep(SNAPSHOT_SETTLE).await;
    snapshot::snapshot_main_window(&app, &path).await.map_err(|e| format!("{e:#}"))
}

/// Wait before the E2E window snapshot, so the last frame is on screen. Longer
/// than a second: a hidden window renders on throttled timers, not frames.
const SNAPSHOT_SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);

/// Quit; the exit handler shuts the harness down so no engine is left running.
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The webview gets only what the UI uses: events, the folder picker for
    /// workspace folders, and http(s) links. No message or save dialogs.
    /// The fields the UI's ModelRow (app/src/backend/types.ts) reads.
    #[test]
    fn model_row_has_the_fields_the_ui_reads() {
        let row = ModelRow {
            id: "my-x".into(),
            name: "X".into(),
            vendor: "You".into(),
            params_b: 2.0,
            size_bytes: 1,
            license: License { id: "unknown".into(), name: "Unknown".into(), url: String::new(), commercial_use: false, notes: None },
            installed: false,
            installed_elsewhere: None,
            fit: FitVerdict::Comfortable,
            est_tokens_per_sec: None,
            speed_measured: false,
            curated: true,
            capabilities: vec![],
            roles: vec![],
            is_default: false,
            custom: true,
            can_download: false,
            unavailable_reason: Some("The file was moved or deleted".into()),
        };
        let v = serde_json::to_value(row).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut want = vec![
            "id", "name", "vendor", "params_b", "size_bytes", "license", "installed", "installed_elsewhere", "fit",
            "est_tokens_per_sec", "speed_measured", "curated", "capabilities", "roles", "is_default", "custom",
            "can_download", "unavailable_reason",
        ];
        want.sort_unstable();
        assert_eq!(keys, want);
        assert_eq!(v["installed_elsewhere"], Value::Null);
    }

    #[test]
    fn the_webview_has_least_privilege() {
        let caps: Value = serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let perms: Vec<String> = caps["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().map(str::to_string).unwrap_or_else(|| p["identifier"].as_str().unwrap().to_string()))
            .collect();
        assert_eq!(perms, ["core:default", "dialog:allow-open", "opener:allow-open-url"]);
        let urls: Vec<&str> = caps["permissions"][2]["allow"].as_array().unwrap().iter().map(|a| a["url"].as_str().unwrap()).collect();
        assert_eq!(urls, ["http://*", "https://*"]);
        assert_eq!(caps["windows"], serde_json::json!(["main"]));
    }

    #[tokio::test]
    async fn a_panic_comes_back_as_an_error_message() {
        assert_eq!(catch_panic(async { 7 }).await, Ok(7));
        let err = catch_panic(async {
            if std::hint::black_box(true) {
                panic!("engine table is gone");
            }
        })
        .await
        .unwrap_err();
        assert!(err.contains("internal error") && err.contains("engine table is gone"), "{err}");
        let err = catch_panic(async { panic!("{} slots", 3) }).await.unwrap_err();
        assert!(err.contains("3 slots"), "{err}");
    }
}
