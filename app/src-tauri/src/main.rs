#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Local AI Harness desktop app: the Tauri backend that drives `harness-core`
//! for the web UI. The command and event contract is in docs/APP_CONTRACT.md.

mod commands;
mod commands_models;
mod commands_v2;
mod events;
mod files;
mod gate;
mod router_status;
mod snapshot;
mod state;

use state::AppState;
use std::path::PathBuf;
use tauri::{AppHandle, DragDropEvent, Manager, RunEvent, WebviewEvent, WindowEvent};

/// Testing aids read from the environment (docs/APP_CONTRACT.md, "E2E flow"
/// and "Testing aids"). They make the app send a message on its own, write
/// files where they say, use another data folder (whose settings name MCP
/// commands to run) or run another program as its engine or router helper,
/// all with this app's identity and macOS permissions.
const TESTING_ENV: &[&str] = &[
    "LAH_E2E_AUTOSEND",
    "LAH_E2E_EXIT",
    "LAH_E2E_SNAPSHOT",
    // The click-through check: run it, where its pictures go, and the model
    // file "Choose a file..." returns instead of opening the file window.
    "LAH_E2E_DRIVE",
    "LAH_E2E_SHOTS",
    "LAH_E2E_MODEL_FILE",
    "LAH_DEFAULT_MODEL",
    "LAH_DATA_DIR",
    "LAH_LLAMA_SERVER",
    "LAH_APPLE_ROUTER",
    "LAH_CATALOG_URL",
    // Version 2: the brain tool (run with the user's texts and model) and the
    // models folder (read, downloaded into, removed from).
    "LAH_BRAIN",
    "LAH_MODELS_DIR",
];

/// Debug builds and builds with the `e2e` feature honor `TESTING_ENV`; release
/// builds remove it before anything reads it.
const TESTING_ENV_ALLOWED: bool = cfg!(any(debug_assertions, feature = "e2e"));

/// Removes the `TESTING_ENV` variables unless `allowed`. Child processes
/// (engines, MCP servers) do not get them either.
///
/// # Safety
/// No other thread may read or write the environment meanwhile: `main` calls
/// this first, before any thread starts.
unsafe fn apply_testing_env_policy(allowed: bool) {
    if allowed {
        return;
    }
    for name in TESTING_ENV {
        // SAFETY: the caller guarantees no other thread uses the environment.
        unsafe { std::env::remove_var(name) };
    }
}

fn main() {
    // SAFETY: first statement of `main`, still single-threaded.
    unsafe { apply_testing_env_policy(TESTING_ENV_ALLOWED) };
    init_logging();
    // LAH_DATA_DIR overrides the data folder (tests and smoke runs).
    let data_dir = harness_core::paths::app_data_dir();
    tracing::info!(data_dir = %data_dir.display(), "starting");

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            let state = AppState::new(data_dir.clone());
            state.start_open();
            app.manage(state);
            Ok(())
        })
        // Files dropped on the window may be attached (see `read_attachment`).
        .on_window_event(|window, event| {
            if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                grant_dropped(window.app_handle(), paths);
            }
        })
        .on_webview_event(|webview, event| {
            if let WebviewEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                grant_dropped(webview.app_handle(), paths);
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_status,
            commands::get_settings,
            commands::save_settings,
            commands::start_setup,
            commands::send_message,
            commands::cancel_stream,
            commands::answer_permission,
            commands::record_feedback,
            commands::download_model,
            commands::list_models,
            commands::remove_model,
            commands::run_speed_test,
            commands::get_router_status,
            commands::list_conversations,
            commands::load_conversation,
            commands::save_conversation,
            commands::delete_conversation,
            commands::pick_files,
            commands::read_attachment,
            commands::get_e2e_config,
            commands::write_e2e_result,
            commands::e2e_snapshot,
            commands::quit_app,
            commands_v2::get_controls,
            commands_v2::save_controls,
            commands_v2::undo_change,
            commands_v2::reset_controls,
            commands_v2::export_controls_file,
            commands_v2::import_controls_file,
            commands_v2::list_knobs,
            commands_v2::what_if,
            commands_v2::list_profiles,
            commands_v2::tokenize_text,
            commands_v2::next_words,
            commands_v2::branch_message,
            commands_v2::brain_scan,
            commands_v2::build_dial,
            commands_v2::delete_dial,
            commands_models::list_custom_models,
            commands_models::pick_model_file,
            commands_models::add_model_file,
            commands_models::preview_model_link,
            commands_models::add_model_link,
            commands_models::update_custom_model,
            commands_models::remove_custom_model,
            commands_models::test_model,
        ])
        .build(tauri::generate_context!())
        .expect("error while building the app");

    app.run(|handle, event| {
        // Stop the engines before the process goes away, so no llama-server
        // outlives the app. `shutdown` runs once; the second event is a no-op.
        if matches!(event, RunEvent::ExitRequested { .. } | RunEvent::Exit)
            && let Some(state) = handle.try_state::<AppState>()
        {
            tauri::async_runtime::block_on(state.shutdown());
        }
    });
}

/// Native drops come from the user, never from the webview, so their paths may
/// be read once each by `read_attachment`.
fn grant_dropped(app: &AppHandle, paths: &[PathBuf]) {
    if let Some(state) = app.try_state::<AppState>() {
        state.grant_files(paths.iter().cloned());
    }
}

/// Logs to stderr; `RUST_LOG` overrides the default level.
fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_builds_ignore_the_testing_env() {
        assert!(TESTING_ENV_ALLOWED, "test builds are debug builds");
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fake-tool");
        std::fs::write(&fake, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let set = || {
            for name in TESTING_ENV {
                let value = if name.ends_with("_EXIT") { "1".into() } else { fake.to_string_lossy().into_owned() };
                // SAFETY: std's env lock serializes Rust readers; other tests here
                // only read LAH_DATA_DIR (through HarnessConfig::default) and ignore it.
                unsafe { std::env::set_var(name, value) };
            }
        };
        set();
        // SAFETY: as above.
        unsafe { apply_testing_env_policy(true) };
        assert!(commands::E2eConfig::from_env().exit_after, "debug and e2e builds keep them");
        assert_eq!(harness_core::engine::find_llama_server(), Some(fake.clone()));
        assert_eq!(harness_core::xray::find_brain_tool(), Some(fake.clone()));
        assert_eq!(harness_core::paths::models_dir(), fake);

        // SAFETY: as above.
        unsafe { apply_testing_env_policy(false) };
        assert_eq!(commands::E2eConfig::from_env(), commands::E2eConfig { autosend: None, exit_after: false, drive: false });
        assert_eq!(snapshot::snapshot_path(), None);
        assert_eq!(snapshot::shots_dir(), None);
        assert!(std::env::var_os("LAH_E2E_MODEL_FILE").is_none());
        assert_ne!(harness_core::paths::app_data_dir(), fake);
        assert_ne!(harness_core::engine::find_llama_server(), Some(fake.clone()));
        assert_ne!(router_status::find_apple_helper(), Some(fake.clone()));
        assert_ne!(harness_core::xray::find_brain_tool(), Some(fake.clone()));
        assert_ne!(harness_core::paths::models_dir(), fake);
        assert!(TESTING_ENV.iter().all(|name| std::env::var_os(name).is_none()));
    }
}
