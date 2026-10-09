//! Whether the optional task routers can run, for the settings screen: Apple's
//! on-device model (asked through the `lah-apple-router` helper) and the
//! Arch-Router model (installed or not, and its license).

use harness_core::catalog::{Catalog, License, Role};
use harness_core::store::InstalledModel;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// File name of the Apple router helper, next to the app's executable.
pub const APPLE_HELPER: &str = "lah-apple-router";
/// Testing aid: path of the Apple router helper to use instead.
pub const APPLE_HELPER_ENV: &str = "LAH_APPLE_ROUTER";
/// How long `--check` may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RouterStatus {
    pub apple: AppleRouterStatus,
    pub arch_router: ArchRouterStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppleRouterStatus {
    pub available: bool,
    /// Plain-language detail, e.g. why it is not available.
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArchRouterStatus {
    pub installed: bool,
    /// The router model's license, None when the catalog has no router model.
    pub license: Option<License>,
}

/// The Apple router helper: `LAH_APPLE_ROUTER`, else `lah-apple-router` next to
/// the executable (`Contents/MacOS` in the app bundle, `target/<profile>` in dev).
pub fn find_apple_helper() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(APPLE_HELPER_ENV) {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(APPLE_HELPER)).filter(|p| p.is_file())
}

/// Runs `<helper> --check`. The helper may print `{"available": bool,
/// "reason": string}`; otherwise its exit status decides and its first output
/// line is the reason. No helper: not available, "helper not built".
pub async fn apple_status(helper: Option<&Path>) -> AppleRouterStatus {
    let unavailable = |reason: String| AppleRouterStatus { available: false, reason };
    let Some(helper) = helper.filter(|p| p.is_file()) else {
        return unavailable("helper not built".to_string());
    };
    let run = tokio::process::Command::new(helper)
        .arg("--check")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let out = match tokio::time::timeout(CHECK_TIMEOUT, run).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return unavailable(format!("the helper could not run: {e}")),
        Err(_) => return unavailable("the helper did not answer in time".to_string()),
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(stdout.trim())
        && let Some(available) = v.get("available").and_then(|a| a.as_bool())
    {
        let reason = v.get("reason").and_then(|r| r.as_str()).unwrap_or_default().trim().to_string();
        return AppleRouterStatus { available, reason };
    }
    let first_line = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes).lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
    };
    if out.status.success() {
        AppleRouterStatus { available: true, reason: first_line(&out.stdout).unwrap_or_default() }
    } else {
        let said = first_line(&out.stderr).or_else(|| first_line(&out.stdout));
        unavailable(said.unwrap_or_else(|| format!("the helper reported it is not available ({})", out.status)))
    }
}

/// The catalog's router model: installed (any quant, any location) and its license.
pub fn arch_router_status(catalog: &Catalog, installed: &[InstalledModel]) -> ArchRouterStatus {
    match catalog.models.iter().find(|m| m.roles.contains(&Role::Router)) {
        Some(m) => ArchRouterStatus {
            installed: installed.iter().any(|i| i.model_id == m.id),
            license: Some(m.license.clone()),
        },
        None => ArchRouterStatus { installed: false, license: None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_core::store::InstallSource;

    #[cfg(unix)]
    fn helper(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(APPLE_HELPER);
        std::fs::write(&p, format!("#!/bin/sh\n[ \"$1\" = --check ] || exit 9\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn apple_status_reads_the_helper() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(apple_status(None).await, AppleRouterStatus { available: false, reason: "helper not built".into() });
        assert!(!apple_status(Some(&dir.path().join("missing"))).await.available);

        let json = helper(dir.path(), r#"echo '{"available": false, "reason": "Apple Intelligence is off"}'"#);
        assert_eq!(
            apple_status(Some(&json)).await,
            AppleRouterStatus { available: false, reason: "Apple Intelligence is off".into() }
        );
        let ok = helper(dir.path(), "echo ready");
        assert_eq!(apple_status(Some(&ok)).await, AppleRouterStatus { available: true, reason: "ready".into() });
        let fails = helper(dir.path(), "echo 'model not ready' >&2\nexit 1");
        assert_eq!(apple_status(Some(&fails)).await, AppleRouterStatus { available: false, reason: "model not ready".into() });
        let silent = helper(dir.path(), "exit 3");
        let s = apple_status(Some(&silent)).await;
        assert!(!s.available && s.reason.contains("not available"), "{s:?}");
    }

    #[test]
    fn arch_router_status_follows_the_store() {
        let catalog = Catalog::embedded();
        let router = catalog.models.iter().find(|m| m.roles.contains(&Role::Router)).expect("a router model");
        let none = arch_router_status(&catalog, &[]);
        assert!(!none.installed);
        assert_eq!(none.license.as_ref(), Some(&router.license));
        let have = InstalledModel {
            model_id: router.id.clone(),
            quant: "Q4_K_M".into(),
            path: PathBuf::from("/x.gguf"),
            mmproj_path: None,
            source: InstallSource::Harness,
        };
        assert!(arch_router_status(&catalog, &[have]).installed);
        let empty = Catalog { models: vec![], ..catalog.clone() };
        assert_eq!(arch_router_status(&empty, &[]), ArchRouterStatus { installed: false, license: None });
    }
}
