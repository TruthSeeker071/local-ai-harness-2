#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Local AI Harness desktop app: the Tauri backend that drives `harness-core`
//! for the web UI. The command and event contract is in docs/APP_CONTRACT.md.

mod commands;
mod events;
mod files;
mod gate;
mod router_status;
mod snapshot;
mod state;

use state::AppState;
use tauri::{Manager, RunEvent};

fn main() {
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
            commands::read_attachment,
            commands::get_e2e_config,
            commands::write_e2e_result,
            commands::quit_app,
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

/// Logs to stderr; `RUST_LOG` overrides the default level.
fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).try_init();
}
