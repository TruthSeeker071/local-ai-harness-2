//! Permission gates: DenyAll, AllowAll and SessionGate memory.

use harness_core::agents::permission::{AllowAll, DenyAll, SessionGate};
use harness_core::agents::{PermissionDecision, PermissionGate, PermissionRequest, Risk};
use serde_json::json;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

fn req(tool: &str) -> PermissionRequest {
    PermissionRequest {
        agent: "lead".into(),
        tool: tool.into(),
        summary: format!("call {tool}"),
        args: json!({}),
        risk: Risk::Risky,
    }
}

/// Answers from a fixed script and counts how often it was asked.
struct Scripted {
    answer: fn(&str) -> PermissionDecision,
    asked: Arc<AtomicU32>,
}

#[async_trait::async_trait]
impl PermissionGate for Scripted {
    async fn ask(&self, req: &PermissionRequest) -> PermissionDecision {
        self.asked.fetch_add(1, Ordering::SeqCst);
        (self.answer)(&req.tool)
    }
}

#[tokio::test]
async fn deny_all_and_allow_all() {
    assert_eq!(DenyAll.ask(&req("write_file")).await, PermissionDecision::Deny);
    assert_eq!(AllowAll.ask(&req("write_file")).await, PermissionDecision::Allow);
}

#[tokio::test]
async fn session_gate_remembers_allow_session_per_tool() {
    let asked = Arc::new(AtomicU32::new(0));
    let gate = SessionGate::new(Scripted {
        answer: |tool| if tool == "write_file" { PermissionDecision::AllowSession } else { PermissionDecision::Deny },
        asked: asked.clone(),
    });

    assert_eq!(gate.ask(&req("write_file")).await, PermissionDecision::AllowSession);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    // Remembered: allowed without asking again.
    assert_eq!(gate.ask(&req("write_file")).await, PermissionDecision::Allow);
    assert_eq!(gate.ask(&req("write_file")).await, PermissionDecision::Allow);
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    // Other tools are still asked every time.
    assert_eq!(gate.ask(&req("fake.write_note")).await, PermissionDecision::Deny);
    assert_eq!(gate.ask(&req("fake.write_note")).await, PermissionDecision::Deny);
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn session_gate_does_not_remember_one_time_allow() {
    let asked = Arc::new(AtomicU32::new(0));
    let gate = SessionGate::new(Scripted { answer: |_| PermissionDecision::Allow, asked: asked.clone() });
    assert_eq!(gate.ask(&req("write_file")).await, PermissionDecision::Allow);
    assert_eq!(gate.ask(&req("write_file")).await, PermissionDecision::Allow);
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}
