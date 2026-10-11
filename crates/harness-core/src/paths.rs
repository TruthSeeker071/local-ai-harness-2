//! Where the harness keeps its files. The app identifier matches the Tauri bundle
//! identifier so the CLI and the app share one models folder.
use std::path::PathBuf;

pub const APP_ID: &str = "com.localaiharness.app";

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

/// Downloaded model files: `<data>/models/<model-id>/<file>`.
pub fn models_dir() -> PathBuf {
    app_data_dir().join("models")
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
