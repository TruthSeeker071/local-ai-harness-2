//! Testing aid: a PNG of the main window's web content, rendered by WebKit
//! itself (`WKWebView takeSnapshot`), so smoke runs can record what the app
//! showed without the Screen Recording permission `screencapture` needs.
//! Used only when `LAH_E2E_SNAPSHOT` names an output file.

use std::path::{Path, PathBuf};
use tauri::AppHandle;

/// Environment variable naming the PNG file `write_e2e_result` also writes.
pub const SNAPSHOT_ENV: &str = "LAH_E2E_SNAPSHOT";

/// Download percentages at which `start_setup` also saves the window, as
/// `<stem>-setup-<percent>.png` next to the `LAH_E2E_SNAPSHOT` file.
pub const SETUP_SNAPSHOT_PERCENTS: [u64; 2] = [10, 60];

/// The `LAH_E2E_SNAPSHOT` file, when set.
pub fn snapshot_path() -> Option<PathBuf> {
    std::env::var_os(SNAPSHOT_ENV).filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// Folder the click-through check saves its window pictures in.
pub const SHOTS_ENV: &str = "LAH_E2E_SHOTS";

/// The `LAH_E2E_SHOTS` folder, when set.
pub fn shots_dir() -> Option<PathBuf> {
    std::env::var_os(SHOTS_ENV).filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// A snapshot name for `e2e_snapshot`: 1 to 64 of a-z, 0-9 and `-`, so it
/// can never leave the shots folder.
pub fn valid_shot_name(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `<dir>/<stem>-<suffix>.png`, a snapshot file next to `base`.
pub fn sibling_path(base: &Path, suffix: &str) -> PathBuf {
    let stem = base.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "snapshot".to_string());
    base.with_file_name(format!("{stem}-{suffix}.png"))
}

/// Snapshot the main window's web content into `path` (PNG).
#[cfg(target_os = "macos")]
pub async fn snapshot_main_window(app: &AppHandle, path: &Path) -> anyhow::Result<()> {
    use anyhow::{Context, anyhow};
    use block2::RcBlock;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSError;
    use objc2_web_kit::WKWebView;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tauri::Manager;

    let window = app.get_webview_window("main").ok_or_else(|| anyhow!("the main window is gone"))?;
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<Vec<u8>, String>>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    window
        .with_webview(move |platform| {
            // Runs on the main thread. `inner()` is the window's WKWebView.
            let webview = platform.inner() as *const WKWebView;
            let tx = tx.clone();
            let done = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
                // SAFETY: WebKit passes either a valid image or a valid error, alive for this call.
                let result = match unsafe { image.as_ref() } {
                    Some(image) => png_bytes(image),
                    None => Err(unsafe { error.as_ref() }
                        .map(|e| e.localizedDescription().to_string())
                        .unwrap_or_else(|| "WebKit returned no image".to_string())),
                };
                if let Some(tx) = tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = tx.send(result);
                }
            });
            // SAFETY: the pointer is the live WKWebView of this window, used on the main thread.
            unsafe { (*webview).takeSnapshotWithConfiguration_completionHandler(None, &done) };
        })
        .context("reaching the window's web view")?;
    let png = tokio::time::timeout(Duration::from_secs(10), rx)
        .await
        .context("the snapshot took too long")?
        .context("the snapshot was dropped")?
        .map_err(|e| anyhow!("snapshot failed: {e}"))?;
    crate::files::write_atomic(path, &png)
}

/// PNG encoding of an AppKit image.
#[cfg(target_os = "macos")]
fn png_bytes(image: &objc2_app_kit::NSImage) -> Result<Vec<u8>, String> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    use objc2_foundation::NSDictionary;
    let tiff = image.TIFFRepresentation().ok_or("the image has no bitmap data")?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff).ok_or("the image data is not a bitmap")?;
    // SAFETY: an empty properties dictionary is valid for every file type.
    let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }
        .ok_or("PNG encoding failed")?;
    Ok(png.to_vec())
}

/// Other platforms have no snapshot support.
#[cfg(not(target_os = "macos"))]
pub async fn snapshot_main_window(_app: &AppHandle, _path: &Path) -> anyhow::Result<()> {
    anyhow::bail!("window snapshots are only implemented on macOS")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_path_keeps_the_folder_and_stem() {
        let base = Path::new("/tmp/shots/app-e2e-answer.png");
        assert!(valid_shot_name("01-answer"));
        assert!(!valid_shot_name("../x") && !valid_shot_name("") && !valid_shot_name("A"));
        assert_eq!(sibling_path(base, "setup-10"), PathBuf::from("/tmp/shots/app-e2e-answer-setup-10.png"));
    }
}
