//! Picker step 2 with Apple's on-device Foundation Model (macOS 26 or later,
//! Apple Intelligence turned on). A small Swift helper (`helpers/apple-router`,
//! bundled as `Contents/MacOS/lah-apple-router`) runs the guided generation; this
//! side finds it, asks it once per process whether the model is available, and
//! sends it one request per call. When the helper or the model is unavailable,
//! slow or wrong, `classify` errors and the picker keeps the rules result.
//!
//! Protocol: `lah-apple-router --check` prints `{"available": bool, "reason": string}`.
//! Without arguments it reads `{"text", "attachments", "history_tokens"}` on stdin
//! and prints an answer shaped like `router::router_schema()`, or
//! `{"error": string}` with exit status 1.

use super::router::{attachment_lines, classification_from_answer, keep_ends};
use super::{Classification, RouterModel, UserRequest};
use crate::engine::{is_executable, target_triple};
use anyhow::{anyhow, bail, Context};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// Longest wait for the helper (one classification, or the availability check).
pub const APPLE_ROUTER_TIMEOUT: Duration = Duration::from_secs(4);
/// The helper's name in the app bundle (Tauri drops the target triple).
pub const HELPER_NAME: &str = "lah-apple-router";
/// Characters of request text sent to the helper. It cuts further, to about
/// 3,500 tokens with its instructions, because Apple's model reads 4,096 in all.
const SEND_TEXT_CHARS: usize = 12_000;

/// What `lah-apple-router --check` says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Availability {
    pub available: bool,
    /// Plain-language reason, such as "Apple Intelligence is turned off in System Settings".
    pub reason: String,
}

/// Availability per helper path, checked once per process.
static CHECKED: LazyLock<tokio::sync::Mutex<HashMap<PathBuf, Availability>>> = LazyLock::new(Default::default);

/// Locate the helper: `LAH_APPLE_ROUTER`, then next to the current executable
/// (`Contents/MacOS/lah-apple-router` in the app bundle, `target/debug/lah-apple-router`
/// after a Tauri build), with or without the target triple.
pub fn find_helper() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LAH_APPLE_ROUTER") {
        let p = PathBuf::from(p);
        if is_executable(&p) {
            return Some(p);
        }
        tracing::warn!(path = %p.display(), "LAH_APPLE_ROUTER is not an executable file, ignoring it");
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let mut names = vec![HELPER_NAME.to_string()];
    if let Some(triple) = target_triple() {
        names.push(format!("{HELPER_NAME}-{triple}"));
    }
    names.into_iter().map(|name| dir.join(name)).find(|p| is_executable(p))
}

/// Apple's on-device model as the router, through the Swift helper.
pub struct AppleRouter {
    helper: Option<PathBuf>,
    timeout: Duration,
}

impl Default for AppleRouter {
    fn default() -> Self {
        AppleRouter::new()
    }
}

impl AppleRouter {
    /// Uses the helper `find_helper()` finds now (None: every call errors).
    pub fn new() -> AppleRouter {
        AppleRouter { helper: find_helper(), timeout: APPLE_ROUTER_TIMEOUT }
    }

    /// Uses this helper binary (tests, `harness eval`).
    pub fn with_helper(helper: PathBuf) -> AppleRouter {
        AppleRouter { helper: Some(helper), timeout: APPLE_ROUTER_TIMEOUT }
    }

    /// Change the answer deadline (tests).
    pub fn with_timeout(mut self, timeout: Duration) -> AppleRouter {
        self.timeout = timeout;
        self
    }

    pub fn helper(&self) -> Option<&Path> {
        self.helper.as_deref()
    }

    /// Whether Apple's model can be used, asked of the helper once per process
    /// (a failed or slow check counts as unavailable, with the reason).
    pub async fn availability(&self) -> Availability {
        let Some(helper) = &self.helper else {
            return Availability { available: false, reason: format!("the {HELPER_NAME} helper was not found") };
        };
        // Held across the check, so concurrent callers run it only once.
        let mut checked = CHECKED.lock().await;
        if let Some(a) = checked.get(helper) {
            return a.clone();
        }
        let a = match run_helper(helper, &["--check"], None, self.timeout).await {
            Ok(out) => serde_json::from_slice::<Availability>(&out).unwrap_or_else(|e| Availability {
                available: false,
                reason: format!("the helper's --check answer is not valid ({e}): {}", String::from_utf8_lossy(&out).trim()),
            }),
            Err(e) => Availability { available: false, reason: format!("{e:#}") },
        };
        if a.available {
            tracing::info!(helper = %helper.display(), "Apple's on-device model is available");
        } else {
            tracing::info!(helper = %helper.display(), "Apple's on-device model is not available: {}", a.reason);
        }
        checked.insert(helper.clone(), a.clone());
        a
    }
}

#[async_trait::async_trait]
impl RouterModel for AppleRouter {
    fn name(&self) -> &str {
        "Apple on-device model"
    }

    /// Errors when the helper is missing or the model is unavailable, so the
    /// caller keeps the rules result.
    async fn classify(&self, req: &UserRequest, rules: &Classification) -> anyhow::Result<Classification> {
        let a = self.availability().await;
        if !a.available {
            bail!("Apple's on-device model is not available: {}", a.reason);
        }
        let helper = self.helper.as_deref().ok_or_else(|| anyhow!("the {HELPER_NAME} helper was not found"))?;
        let input = helper_input(req).to_string();
        let out = run_helper(helper, &[], Some(input.as_bytes()), self.timeout).await?;
        let v: Value = serde_json::from_slice(&out)
            .with_context(|| format!("the Apple router helper's answer is not JSON: {}", String::from_utf8_lossy(&out).trim()))?;
        if let Some(err) = v.get("error").and_then(Value::as_str) {
            bail!("the Apple router helper failed: {err}");
        }
        classification_from_answer(&v, rules)
    }
}

/// The JSON the helper reads on stdin.
pub fn helper_input(req: &UserRequest) -> Value {
    json!({
        "text": keep_ends(&req.text, SEND_TEXT_CHARS),
        "attachments": attachment_lines(req),
        "history_tokens": req.history_tokens,
    })
}

/// Run the helper with `args`, writing `stdin` to it; its stdout when it exits
/// with status 0. Killed when `timeout` passes first.
async fn run_helper(helper: &Path, args: &[&str], stdin: Option<&[u8]>, timeout: Duration) -> anyhow::Result<Vec<u8>> {
    let work = async {
        let mut child = tokio::process::Command::new(helper)
            .args(args)
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting {}", helper.display()))?;
        if let Some(bytes) = stdin
            && let Some(mut pipe) = child.stdin.take()
        {
            pipe.write_all(bytes).await.context("writing the request to the Apple router helper")?;
            // Dropping the pipe closes it, so the helper sees the end of its input.
        }
        let out = child.wait_with_output().await.context("waiting for the Apple router helper")?;
        if !out.status.success() {
            let said = serde_json::from_slice::<Value>(&out.stdout)
                .ok()
                .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| String::from_utf8_lossy(&out.stderr).trim().to_string());
            bail!("the Apple router helper failed ({}): {said}", out.status);
        }
        Ok(out.stdout)
    };
    tokio::time::timeout(timeout, work)
        .await
        .map_err(|_| anyhow!("the Apple router helper did not answer within {:.1} s", timeout.as_secs_f32()))?
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::picker::rules::answer_room;
    use crate::picker::{classify, classify_rules, Attachment, AttachmentKind, ClassifierSource};
    use crate::task::TaskKind;
    use std::os::unix::fs::PermissionsExt;

    /// Writes an executable shell script standing in for the Swift helper.
    fn fake_helper(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A router on `helper` with a deadline no busy test machine misses (the
    /// 4 s default failed once while the whole suite ran right after a build).
    fn patient(helper: PathBuf) -> AppleRouter {
        AppleRouter::with_helper(helper).with_timeout(Duration::from_secs(30))
    }

    #[tokio::test]
    async fn helper_answer_becomes_the_classification() {
        let dir = tempfile::tempdir().unwrap();
        let seen = dir.path().join("stdin.json");
        let body = format!(
            r#"if [ "$1" = "--check" ]; then echo '{{"available":true,"reason":"available"}}'; exit 0; fi
cat > '{}'
echo '{{"task":"research","confidence":0.8,"splittable":true,"needs_tools":true}}'"#,
            seen.display()
        );
        let router = patient(fake_helper(dir.path(), "ok-helper", &body));
        let req = UserRequest {
            text: "look into the three vendors and tell me which is best".into(),
            attachments: vec![Attachment { name: "notes.txt".into(), kind: AttachmentKind::Text, bytes: 4000, text_chars: Some(4000) }],
            history_tokens: 120,
        };
        let rules = classify_rules(&req);
        let c = router.classify(&req, &rules).await.expect("helper answer");
        assert_eq!(c.task, TaskKind::Research);
        assert_eq!(c.source, ClassifierSource::RouterModel);
        assert!((c.confidence - 0.8).abs() < 1e-6);
        assert!(c.splittable && c.needs_tools);
        let input = rules.context_tokens_needed - answer_room(rules.task);
        assert_eq!(c.context_tokens_needed, input + answer_room(TaskKind::Research));

        let sent: Value = serde_json::from_str(&std::fs::read_to_string(&seen).unwrap()).unwrap();
        assert_eq!(sent["text"], json!(req.text));
        assert_eq!(sent["attachments"], json!(["notes.txt (text file, about 1000 tokens)"]));
        assert_eq!(sent["history_tokens"], json!(120));
    }

    #[test]
    fn helper_instructions_are_the_router_prompt() {
        let swift = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../helpers/apple-router/main.swift");
        let swift = std::fs::read_to_string(swift).unwrap();
        let block = format!("let instructions = \"\"\"\n{}\n\"\"\"", crate::picker::router::ROUTER_SYSTEM);
        assert!(swift.contains(&block), "main.swift's instructions differ from ROUTER_SYSTEM in router.rs");
    }

    #[tokio::test]
    async fn long_text_is_cut_before_it_is_sent() {
        let req = UserRequest { text: "a".repeat(50_000), ..Default::default() };
        let v = helper_input(&req);
        let text = v["text"].as_str().unwrap();
        assert!(text.chars().count() < SEND_TEXT_CHARS + 100, "{}", text.len());
        assert!(text.contains("characters left out"));
    }

    #[tokio::test]
    async fn unavailable_model_falls_back_to_rules_and_is_checked_once() {
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("checks");
        let body = format!(
            r#"if [ "$1" = "--check" ]; then echo x >> '{}'; echo '{{"available":false,"reason":"Apple Intelligence is turned off in System Settings"}}'; exit 0; fi
echo '{{"task":"code","confidence":0.9,"splittable":false,"needs_tools":false}}'"#,
            count.display()
        );
        let router = patient(fake_helper(dir.path(), "off-helper", &body));
        let req = UserRequest { text: "hmm, thoughts on this?".into(), ..Default::default() };
        let rules = classify_rules(&req);
        let err = router.classify(&req, &rules).await.unwrap_err();
        assert!(format!("{err:#}").contains("turned off"), "{err:#}");
        assert_eq!(classify(&req, Some(&router), 1.1).await, rules);
        assert!(!router.availability().await.available);
        let checks = std::fs::read_to_string(&count).unwrap();
        assert_eq!(checks.lines().count(), 1, "availability is cached per process");
    }

    #[tokio::test]
    async fn missing_helper_is_unavailable() {
        let router = AppleRouter { helper: None, timeout: APPLE_ROUTER_TIMEOUT };
        let a = router.availability().await;
        assert!(!a.available && a.reason.contains(HELPER_NAME), "{a:?}");
        let req = UserRequest { text: "hello".into(), ..Default::default() };
        assert!(router.classify(&req, &classify_rules(&req)).await.is_err());

        let router = AppleRouter::with_helper(PathBuf::from("/nonexistent/lah-apple-router"));
        assert!(!router.availability().await.available);
    }

    #[tokio::test]
    async fn helper_errors_and_bad_answers_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        let check = r#"if [ "$1" = "--check" ]; then echo '{"available":true,"reason":"available"}'; exit 0; fi"#;
        let req = UserRequest { text: "hmm, thoughts on this?".into(), ..Default::default() };
        let rules = classify_rules(&req);

        let failing = fake_helper(dir.path(), "failing", &format!("{check}\necho '{{\"error\":\"the request did not fit\"}}'\nexit 1"));
        let err = patient(failing).classify(&req, &rules).await.unwrap_err();
        assert!(format!("{err:#}").contains("the request did not fit"), "{err:#}");

        let unknown = fake_helper(dir.path(), "unknown", &format!("{check}\necho '{{\"task\":\"poetry\",\"confidence\":0.9,\"splittable\":false,\"needs_tools\":false}}'"));
        assert!(patient(unknown).classify(&req, &rules).await.is_err());

        let garbage = fake_helper(dir.path(), "garbage", &format!("{check}\necho 'not json'"));
        assert!(patient(garbage).classify(&req, &rules).await.is_err());
    }

    #[tokio::test]
    async fn slow_helper_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let body = r#"if [ "$1" = "--check" ]; then echo '{"available":true,"reason":"available"}'; exit 0; fi
sleep 5
echo '{"task":"chat","confidence":0.9,"splittable":false,"needs_tools":false}'"#;
        let router = AppleRouter::with_helper(fake_helper(dir.path(), "slow", body)).with_timeout(Duration::from_millis(500));
        let req = UserRequest { text: "hmm".into(), ..Default::default() };
        let started = std::time::Instant::now();
        let err = router.classify(&req, &classify_rules(&req)).await.unwrap_err();
        assert!(format!("{err:#}").contains("did not answer"), "{err:#}");
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    }

    /// The real helper, when `scripts/build-apple-router.sh` has built it. On a
    /// Mac without Apple Intelligence it must say so, and classify must error.
    #[tokio::test]
    async fn live_helper_reports_availability() {
        let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src-tauri/binaries/lah-apple-router-aarch64-apple-darwin");
        if !is_executable(&built) {
            eprintln!("note: {} is not built, skipping", built.display());
            return;
        }
        let router = AppleRouter::with_helper(built);
        let a = router.availability().await;
        println!("Apple router helper --check: {a:?}");
        assert!(!a.reason.is_empty());
        let req = UserRequest { text: "Which of these is better for a beginner?".into(), ..Default::default() };
        let rules = classify_rules(&req);
        let got = router.classify(&req, &rules).await;
        if a.available {
            let c = got.expect("an available model answers");
            assert_eq!(c.source, ClassifierSource::RouterModel);
        } else {
            assert!(format!("{:#}", got.unwrap_err()).contains(&a.reason));
            assert_eq!(classify(&req, Some(&router), 1.1).await, rules);
        }
    }
}
