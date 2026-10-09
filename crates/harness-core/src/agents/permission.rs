//! Ask before risky actions. The CLI asks on the terminal; the app shows a dialog.

use super::tools::Risk;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRequest {
    /// "lead", "helper-2", ...
    pub agent: String,
    pub tool: String,
    /// One line, e.g. "write 2 KB to notes/summary.md".
    pub summary: String,
    pub args: serde_json::Value,
    pub risk: Risk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    Allow,
    /// Allow this tool for the rest of the session.
    AllowSession,
    Deny,
}

#[async_trait::async_trait]
pub trait PermissionGate: Send + Sync {
    async fn ask(&self, req: &PermissionRequest) -> PermissionDecision;

    /// `ask`, with the id the harness put on the `HarnessEvent::Permission` it
    /// emitted for this request, so a UI gate can match the user's answer to
    /// the waiting call. The default ignores the id.
    async fn ask_with_id(&self, request_id: u64, req: &PermissionRequest) -> PermissionDecision {
        let _ = request_id;
        self.ask(req).await
    }
}

/// Denies everything risky. Default when no one can be asked.
pub struct DenyAll;

#[async_trait::async_trait]
impl PermissionGate for DenyAll {
    async fn ask(&self, _req: &PermissionRequest) -> PermissionDecision {
        PermissionDecision::Deny
    }
}

/// Allows everything. Tests only.
pub struct AllowAll;

#[async_trait::async_trait]
impl PermissionGate for AllowAll {
    async fn ask(&self, _req: &PermissionRequest) -> PermissionDecision {
        PermissionDecision::Allow
    }
}

/// Wraps a gate and remembers `AllowSession` answers per tool name.
pub struct SessionGate<G: PermissionGate> {
    inner: G,
    allowed: std::sync::Mutex<std::collections::HashSet<String>>,
}

impl<G: PermissionGate> SessionGate<G> {
    pub fn new(inner: G) -> Self {
        SessionGate { inner, allowed: Default::default() }
    }
}

#[async_trait::async_trait]
impl<G: PermissionGate> PermissionGate for SessionGate<G> {
    async fn ask(&self, req: &PermissionRequest) -> PermissionDecision {
        if self.allowed.lock().unwrap().contains(&req.tool) {
            return PermissionDecision::Allow;
        }
        let d = self.inner.ask(req).await;
        if d == PermissionDecision::AllowSession {
            self.allowed.lock().unwrap().insert(req.tool.clone());
        }
        d
    }

    async fn ask_with_id(&self, request_id: u64, req: &PermissionRequest) -> PermissionDecision {
        if self.allowed.lock().unwrap().contains(&req.tool) {
            return PermissionDecision::Allow;
        }
        let d = self.inner.ask_with_id(request_id, req).await;
        if d == PermissionDecision::AllowSession {
            self.allowed.lock().unwrap().insert(req.tool.clone());
        }
        d
    }
}
