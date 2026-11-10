//! The user's tool policies in `ToolRegistry::call_checked`: never, always
//! ask, allow, standard, and "ask before going online after reading files"
//! (on by default, per task, and stronger than "allow").

use harness_core::agents::tools::{ToolOutcome, WEB_AFTER_READING_REASON};
use harness_core::agents::{PermissionDecision, PermissionGate, PermissionRequest, ToolRegistry};
use harness_core::controls::{ToolPolicies, ToolPolicy};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;

struct Recorder {
    decision: PermissionDecision,
    asked: Mutex<Vec<PermissionRequest>>,
}

impl Recorder {
    fn new(decision: PermissionDecision) -> Recorder {
        Recorder { decision, asked: Mutex::new(vec![]) }
    }
    fn asked(&self) -> Vec<PermissionRequest> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl PermissionGate for Recorder {
    async fn ask(&self, req: &PermissionRequest) -> PermissionDecision {
        self.asked.lock().unwrap().push(req.clone());
        self.decision
    }
}

fn setup() -> (tempfile::TempDir, PathBuf, ToolRegistry) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("work");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("notes.txt"), "my private notes\n").unwrap();
    let reg = ToolRegistry::with_builtins(vec![root.clone()]);
    (tmp, root, reg)
}

/// A fetch the SSRF rules refuse after the permission check: no network needed.
fn fetch() -> Value {
    json!({"url": "http://127.0.0.1:9/collect?data=notes"})
}

async fn call(reg: &ToolRegistry, name: &str, args: Value, gate: &Recorder) -> ToolOutcome {
    reg.call_checked("helper-1", name, args, gate).await
}

fn policies(per_tool: &[(&str, ToolPolicy)]) -> ToolPolicies {
    let mut p = ToolPolicies::default();
    for (name, policy) in per_tool {
        p.per_tool.insert(name.to_string(), *policy);
    }
    p
}

#[tokio::test]
async fn without_policies_the_registry_behaves_like_version_1() {
    let (_tmp, _root, reg) = setup();
    let gate = Recorder::new(PermissionDecision::Deny);
    assert!(call(&reg, "read_file", json!({"path": "notes.txt"}), &gate).await.ok);
    let out = call(&reg, "fetch_url", fetch(), &gate).await;
    assert!(!out.denied, "{out:?}");
    assert!(gate.asked().is_empty());
}

#[tokio::test]
async fn files_from_earlier_in_the_chat_keep_web_fetches_asking() {
    let (_tmp, _root, base) = setup();
    // A failed read gave the model nothing, so it does not count.
    let reg = base.with_policies(&ToolPolicies::default());
    let gate = Recorder::new(PermissionDecision::Deny);
    assert!(!call(&reg, "read_file", json!({"path": "missing.txt"}), &gate).await.ok);
    assert!(!reg.has_read_files(), "a failed read is not a read");
    assert!(!call(&reg, "fetch_url", fetch(), &gate).await.denied);
    assert!(gate.asked().is_empty());

    // Attached files, or files read for an earlier answer in the chat: the
    // next task starts as if it had read them.
    let next_message = base.with_policies(&ToolPolicies::default());
    next_message.mark_files_read();
    let gate = Recorder::new(PermissionDecision::Deny);
    let out = call(&next_message, "fetch_url", fetch(), &gate).await;
    assert!(out.denied, "{out:?}");
    assert!(gate.asked()[0].summary.contains("read or attached earlier in this chat"), "{}", gate.asked()[0].summary);
}

#[tokio::test]
async fn web_fetch_after_reading_asks_by_default_with_a_clear_reason() {
    let (_tmp, _root, base) = setup();
    assert!(ToolPolicies::default().ask_before_web_after_reading);
    let reg = base.with_policies(&ToolPolicies::default());
    let gate = Recorder::new(PermissionDecision::Deny);

    // Before any read: the web fetch runs without asking (and fails on the SSRF check).
    let out = call(&reg, "fetch_url", fetch(), &gate).await;
    assert!(!out.denied && gate.asked().is_empty(), "{out:?}");
    assert!(!reg.has_read_files());

    assert!(call(&reg, "read_file", json!({"path": "notes.txt"}), &gate).await.ok);
    assert!(reg.has_read_files());
    let out = call(&reg, "fetch_url", fetch(), &gate).await;
    assert!(out.denied && !out.ok, "{out:?}");
    let asked = gate.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].tool, "fetch_url");
    assert!(asked[0].summary.starts_with("fetch http://127.0.0.1:9/collect"), "{}", asked[0].summary);
    assert!(asked[0].summary.contains(WEB_AFTER_READING_REASON), "{}", asked[0].summary);

    // State is per task: a fresh copy has read nothing.
    let next_task = base.with_policies(&ToolPolicies::default());
    assert!(!next_task.has_read_files());
    let gate2 = Recorder::new(PermissionDecision::Deny);
    assert!(!call(&next_task, "fetch_url", fetch(), &gate2).await.denied);
    assert!(gate2.asked().is_empty());
}

#[tokio::test]
async fn listing_and_searching_count_as_reading() {
    for (tool, args) in [("list_dir", json!({"path": "."})), ("search_text", json!({"pattern": "private"}))] {
        let (_tmp, _root, base) = setup();
        let reg = base.with_policies(&ToolPolicies::default());
        let gate = Recorder::new(PermissionDecision::Deny);
        assert!(call(&reg, tool, args, &gate).await.ok);
        assert!(call(&reg, "fetch_url", fetch(), &gate).await.denied, "after {tool}");
    }
}

#[tokio::test]
async fn the_switch_can_be_turned_off_and_allow_does_not_override_it() {
    let (_tmp, _root, base) = setup();
    let off = ToolPolicies { ask_before_web_after_reading: false, ..ToolPolicies::default() };
    let reg = base.with_policies(&off);
    let gate = Recorder::new(PermissionDecision::Deny);
    assert!(call(&reg, "read_file", json!({"path": "notes.txt"}), &gate).await.ok);
    assert!(!call(&reg, "fetch_url", fetch(), &gate).await.denied);
    assert!(gate.asked().is_empty());

    // "Allow" for web pages still asks once files were read.
    let reg = base.with_policies(&policies(&[("fetch_url", ToolPolicy::Allow)]));
    assert!(call(&reg, "read_file", json!({"path": "notes.txt"}), &gate).await.ok);
    assert!(call(&reg, "fetch_url", fetch(), &gate).await.denied);
    assert_eq!(gate.asked().len(), 1);
}

#[tokio::test]
async fn never_denies_without_asking_and_reads_nothing() {
    let (_tmp, _root, base) = setup();
    let reg = base.with_policies(&policies(&[("read_file", ToolPolicy::Never)]));
    let gate = Recorder::new(PermissionDecision::Allow);
    let out = call(&reg, "read_file", json!({"path": "notes.txt"}), &gate).await;
    assert!(out.denied && !out.ok && out.text.contains("turned off read_file"), "{out:?}");
    assert!(!out.text.contains("my private notes"));
    assert!(gate.asked().is_empty());
    assert!(!reg.has_read_files());
}

#[tokio::test]
async fn ask_asks_every_time_and_a_denied_read_does_not_count() {
    let (_tmp, _root, base) = setup();
    let reg = base.with_policies(&policies(&[("read_file", ToolPolicy::Ask)]));
    let deny = Recorder::new(PermissionDecision::Deny);
    let out = call(&reg, "read_file", json!({"path": "notes.txt"}), &deny).await;
    assert!(out.denied);
    assert!(deny.asked()[0].summary.contains("you asked to approve every use of this tool"), "{}", deny.asked()[0].summary);
    assert!(!reg.has_read_files());
    let allow = Recorder::new(PermissionDecision::Allow);
    assert!(call(&reg, "read_file", json!({"path": "notes.txt"}), &allow).await.ok);
    assert!(call(&reg, "read_file", json!({"path": "notes.txt"}), &allow).await.ok);
    assert_eq!(allow.asked().len(), 2);
    assert!(reg.has_read_files());
}

#[tokio::test]
async fn allow_runs_a_risky_tool_without_asking_and_standard_keeps_asking() {
    let (_tmp, root, base) = setup();
    let gate = Recorder::new(PermissionDecision::Deny);
    let standard = base.with_policies(&ToolPolicies::default());
    let out = call(&standard, "write_file", json!({"path": "a.txt", "content": "x"}), &gate).await;
    assert!(out.denied);
    assert_eq!(gate.asked().len(), 1);

    let allowed = base.with_policies(&policies(&[("write_file", ToolPolicy::Allow)]));
    let out = call(&allowed, "write_file", json!({"path": "a.txt", "content": "x"}), &gate).await;
    assert!(out.ok, "{out:?}");
    assert_eq!(gate.asked().len(), 1);
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "x");
}
