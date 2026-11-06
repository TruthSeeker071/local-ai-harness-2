//! Where the harness keeps its files. The app identifier matches the Tauri bundle
//! identifier so the CLI and the app share one data folder.
//!
//! Version 2 has its own data folder (settings, conversations, steering dials,
//! logs) so it never touches version 1's, but it reuses version 1's models
//! folder when one exists: model files are many GB and identical.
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

/// Downloaded model files: `<models>/<model-id>/<file>`. In order: the
/// `LAH_MODELS_DIR` environment variable; `<data>/models` when `LAH_DATA_DIR`
/// is set (tests); version 1's models folder when it exists; else
/// `<data>/models`.
pub fn models_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("LAH_MODELS_DIR") {
        return PathBuf::from(p);
    }
    if std::env::var_os("LAH_DATA_DIR").is_some() {
        return app_data_dir().join("models");
    }
    let v1 = dirs::data_local_dir().map(|d| d.join(V1_APP_ID).join("models"));
    match v1 {
        Some(dir) if dir.is_dir() => dir,
        _ => app_data_dir().join("models"),
    }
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
