//! Permission dialog plumbing. The harness emits `HarnessEvent::Permission` and
//! then asks the gate; the UI answers with `answer_permission(request_id, ...)`.
//!
//! Request ids restart at 1 in every `Harness`, and settings re-open the
//! harness, so the UI never sees the harness's ids: each request gets an
//! app-wide id when its event goes out, and the stream remembers which harness
//! id maps to which waiting answer.

use harness_core::agents::{PermissionDecision, PermissionGate, PermissionRequest};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

/// A request nobody answers is denied after this long.
pub const PERMISSION_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// App-wide state: questions waiting for the user and the tools the user
/// allowed for the rest of this app session.
#[derive(Default)]
pub struct Permissions {
    next_id: AtomicU64,
    inner: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    /// By app-wide request id: where the answer goes, and the tool asked about.
    answers: HashMap<u64, (oneshot::Sender<PermissionDecision>, String)>,
    /// Tools answered with "allow for this session".
    session_allowed: HashSet<String>,
}

/// One stream's hand-off from its event sink to its gate, by harness request id.
#[derive(Default)]
pub struct StreamPermissions {
    handoff: Mutex<HashMap<u64, Handoff>>,
}

enum Handoff {
    /// Already decided (the tool is allowed for the session); the UI was not asked.
    Decided(PermissionDecision),
    /// The UI was asked under `app_id`; the answer arrives on `rx`.
    Ask { app_id: u64, rx: oneshot::Receiver<PermissionDecision> },
}

impl Permissions {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called by a stream's event sink for each `HarnessEvent::Permission`.
    /// Returns the app-wide id to show the UI, or None when no question is
    /// needed because the user already allowed this tool for the session.
    pub fn register(&self, stream: &StreamPermissions, harness_id: u64, req: &PermissionRequest) -> Option<u64> {
        let mut waiting = self.lock();
        let handoff = if waiting.session_allowed.contains(&req.tool) {
            Handoff::Decided(PermissionDecision::Allow)
        } else {
            let app_id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
            let (tx, rx) = oneshot::channel();
            waiting.answers.insert(app_id, (tx, req.tool.clone()));
            Handoff::Ask { app_id, rx }
        };
        let app_id = match &handoff {
            Handoff::Decided(_) => None,
            Handoff::Ask { app_id, .. } => Some(*app_id),
        };
        stream.handoff.lock().unwrap_or_else(|e| e.into_inner()).insert(harness_id, handoff);
        app_id
    }

    /// The user's answer. Returns false for an id that is no longer waiting
    /// (answered already, its stream was cancelled, or it timed out).
    pub fn answer(&self, app_id: u64, decision: PermissionDecision) -> bool {
        let mut waiting = self.lock();
        let Some((tx, tool)) = waiting.answers.remove(&app_id) else {
            return false;
        };
        if decision == PermissionDecision::AllowSession {
            waiting.session_allowed.insert(tool);
        }
        tx.send(decision).is_ok()
    }

    fn forget(&self, app_id: u64) {
        self.lock().answers.remove(&app_id);
    }
}

/// The gate a message's agents ask. Waits for the user's answer; denies when
/// the stream is cancelled or nobody answers within `PERMISSION_TIMEOUT`.
pub struct AppGate {
    permissions: Arc<Permissions>,
    stream: Arc<StreamPermissions>,
    cancel: CancellationToken,
    timeout: Duration,
}

impl AppGate {
    pub fn new(permissions: Arc<Permissions>, stream: Arc<StreamPermissions>, cancel: CancellationToken) -> AppGate {
        AppGate { permissions, stream, cancel, timeout: PERMISSION_TIMEOUT }
    }
}

#[async_trait::async_trait]
impl PermissionGate for AppGate {
    /// Without the harness's request id the answer cannot be matched to a
    /// question the UI saw, so this denies.
    async fn ask(&self, req: &PermissionRequest) -> PermissionDecision {
        tracing::warn!(tool = %req.tool, "permission asked without a request id: denied");
        PermissionDecision::Deny
    }

    async fn ask_with_id(&self, request_id: u64, req: &PermissionRequest) -> PermissionDecision {
        let handoff = self.stream.handoff.lock().unwrap_or_else(|e| e.into_inner()).remove(&request_id);
        let (app_id, rx) = match handoff {
            Some(Handoff::Decided(d)) => return d,
            Some(Handoff::Ask { app_id, rx }) => (app_id, rx),
            None => {
                tracing::warn!(tool = %req.tool, request_id, "permission request was never shown: denied");
                return PermissionDecision::Deny;
            }
        };
        let decision = tokio::select! {
            r = rx => r.unwrap_or(PermissionDecision::Deny),
            _ = self.cancel.cancelled() => PermissionDecision::Deny,
            _ = tokio::time::sleep(self.timeout) => {
                tracing::warn!(tool = %req.tool, "permission request timed out: denied");
                PermissionDecision::Deny
            }
        };
        self.permissions.forget(app_id);
        decision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_core::agents::Risk;

    fn req(tool: &str) -> PermissionRequest {
        PermissionRequest {
            agent: "lead".into(),
            tool: tool.into(),
            summary: format!("use {tool}"),
            args: serde_json::json!({}),
            risk: Risk::Risky,
        }
    }

    fn setup() -> (Arc<Permissions>, Arc<StreamPermissions>, CancellationToken, AppGate) {
        let perms = Arc::new(Permissions::default());
        let stream = Arc::new(StreamPermissions::default());
        let cancel = CancellationToken::new();
        let gate = AppGate::new(perms.clone(), stream.clone(), cancel.clone());
        (perms, stream, cancel, gate)
    }

    #[tokio::test]
    async fn the_answer_reaches_the_waiting_call_under_the_app_id() {
        let (perms, stream, _cancel, gate) = setup();
        let r = req("write_file");
        let app_id = perms.register(&stream, 1, &r).expect("asks the UI");
        let p = perms.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(p.answer(app_id, PermissionDecision::Allow));
        });
        assert_eq!(gate.ask_with_id(1, &r).await, PermissionDecision::Allow);
        assert!(!perms.answer(app_id, PermissionDecision::Allow), "answered ids stop waiting");
    }

    #[tokio::test]
    async fn ids_from_two_harnesses_do_not_collide() {
        let perms = Arc::new(Permissions::default());
        let (a, b) = (Arc::new(StreamPermissions::default()), Arc::new(StreamPermissions::default()));
        let id_a = perms.register(&a, 1, &req("write_file")).unwrap();
        let id_b = perms.register(&b, 1, &req("write_file")).unwrap();
        assert_ne!(id_a, id_b);
        let gate_b = AppGate::new(perms.clone(), b, CancellationToken::new());
        assert!(perms.answer(id_b, PermissionDecision::Deny));
        assert_eq!(gate_b.ask_with_id(1, &req("write_file")).await, PermissionDecision::Deny);
    }

    #[tokio::test]
    async fn cancelling_the_stream_denies_and_forgets_the_question() {
        let (perms, stream, cancel, gate) = setup();
        let r = req("write_file");
        let app_id = perms.register(&stream, 7, &r).unwrap();
        cancel.cancel();
        assert_eq!(gate.ask_with_id(7, &r).await, PermissionDecision::Deny);
        assert!(!perms.answer(app_id, PermissionDecision::Allow));
    }

    #[tokio::test]
    async fn nobody_answering_denies_after_the_timeout() {
        let (perms, stream, cancel, _) = setup();
        let gate = AppGate { timeout: Duration::from_millis(30), ..AppGate::new(perms.clone(), stream.clone(), cancel) };
        let r = req("write_file");
        perms.register(&stream, 2, &r).unwrap();
        assert_eq!(gate.ask_with_id(2, &r).await, PermissionDecision::Deny);
    }

    #[tokio::test]
    async fn allow_for_the_session_skips_later_questions_for_that_tool_only() {
        let (perms, stream, _cancel, gate) = setup();
        let r = req("write_file");
        let app_id = perms.register(&stream, 1, &r).unwrap();
        assert!(perms.answer(app_id, PermissionDecision::AllowSession));
        assert_eq!(gate.ask_with_id(1, &r).await, PermissionDecision::AllowSession);

        assert_eq!(perms.register(&stream, 2, &r), None, "no second question");
        assert_eq!(gate.ask_with_id(2, &r).await, PermissionDecision::Allow);
        assert!(perms.register(&stream, 3, &req("fetch_url")).is_some(), "other tools still ask");
    }

    #[tokio::test]
    async fn a_late_answer_neither_approves_a_newer_question_nor_the_session() {
        let (perms, stream, cancel, _) = setup();
        let gate = AppGate { timeout: Duration::from_millis(20), ..AppGate::new(perms.clone(), stream.clone(), cancel) };
        let r = req("write_file");
        let old_id = perms.register(&stream, 1, &r).unwrap();
        assert_eq!(gate.ask_with_id(1, &r).await, PermissionDecision::Deny, "timed out");
        let new_id = perms.register(&stream, 2, &r).unwrap();
        assert_ne!(new_id, old_id, "ids are never reused");
        assert!(!perms.answer(old_id, PermissionDecision::AllowSession), "the old question is gone");
        assert!(perms.register(&stream, 3, &r).is_some(), "the late answer allowed nothing for the session");
        assert!(perms.answer(new_id, PermissionDecision::Deny));
        assert_eq!(gate.ask_with_id(2, &r).await, PermissionDecision::Deny);
    }

    #[tokio::test]
    async fn a_request_that_was_never_shown_is_denied() {
        let (_perms, _stream, _cancel, gate) = setup();
        assert_eq!(gate.ask_with_id(42, &req("write_file")).await, PermissionDecision::Deny);
        assert_eq!(gate.ask(&req("write_file")).await, PermissionDecision::Deny);
    }
}
