//! Where the harness keeps its files. The app identifier matches the Tauri bundle
//! identifier so the CLI and the app share one data folder.
//!
//! Version 2 has its own data folder (settings, conversations, steering dials,
//! logs, its own downloaded models) so it never writes to version 1's, but it
//! reads version 1's model files when they exist: they are many GB and identical.
use std::path::PathBuf;

pub const APP_ID: &str = "com.localaiharness.v2";
/// Version 1's identifier, whose models folder version 2 shares.
pub const V1_APP_ID: &str = "com.localaiharness.app";

/// `~/Library/Application Support/com.localaiharness.app` on macOS,
/// `%LOCALAPPDATA%\com.localaiharness.app` on Windows (not the roaming
/// `%APPDATA%`: model files are many GB and belong to this machine),
/// `~/.local/share/com.localaiharness.app` on Linux.
/// Overridable with the `LAH_DATA_DIR` environment variable (tests use this).
pub fn app_data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("LAH_DATA_DIR") {
        return PathBuf::from(p);
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| std::env::temp_dir())
        .join(APP_ID)
}

/// Version 2's own model files: `<models>/<model-id>/<file>`. Downloads go
/// here and Remove deletes only from here. `LAH_MODELS_DIR` overrides it in
/// debug builds (the app scrubs it in release builds); else `<data>/models`.
/// Version 1's folder is never returned: see `shared_models_dir`.
pub fn models_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("LAH_MODELS_DIR") {
        return PathBuf::from(p);
    }
    app_data_dir().join("models")
}

/// Version 1's models folder, when it exists. Version 2 only reads model
/// files from it (never downloads, removes or writes there).
pub fn v1_models_folder() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join(V1_APP_ID).join("models")).filter(|d| d.is_dir())
}

/// The read-only model folder the app and CLI share with version 1: None when
/// `LAH_DATA_DIR` or `LAH_MODELS_DIR` is set, so test runs see only their own
/// models.
pub fn shared_models_dir() -> Option<PathBuf> {
    if std::env::var_os("LAH_DATA_DIR").is_some() || std::env::var_os("LAH_MODELS_DIR").is_some() {
        return None;
    }
    v1_models_folder()
}

/// Cached copy of the hosted model catalog.
pub fn catalog_cache_path() -> PathBuf {
    app_data_dir().join("catalog.json")
}

/// On-device feedback and speed-test results.
pub fn feedback_path() -> PathBuf {
    app_data_dir().join("feedback.json")
}

pub fn logs_dir() -> PathBuf {
    app_data_dir().join("logs")
}
