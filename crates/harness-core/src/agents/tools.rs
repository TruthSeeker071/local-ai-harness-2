//! Tools agents can call. Every call is chosen through schema-forced JSON
//! (llama.cpp grammar), so even small models produce valid tool calls.
//!
//! Safety (OWASP LLM top 10: prompt injection, excessive agency):
//! - Reads are confined to the workspace roots the user granted.
//! - Web pages and files are untrusted: their text is wrapped as data, never
//!   followed as instructions.
//! - Risky actions (writing or deleting files, running commands, sending
//!   anything) always go through the `PermissionGate`.

use super::permission::{PermissionDecision, PermissionGate, PermissionRequest};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    /// Local reads inside the granted roots. Runs without asking.
    ReadOnly,
    /// Fetches from the web (GET only). Runs without asking; output is untrusted.
    Network,
    /// Changes or sends something. Always asks.
    Risky,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema for the arguments object.
    pub parameters: serde_json::Value,
    pub risk: Risk,
}

#[async_trait::async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    /// One line for the permission prompt, e.g. "write 2 KB to notes/summary.md".
    fn describe_call(&self, args: &serde_json::Value) -> String;
    async fn call(&self, args: serde_json::Value) -> anyhow::Result<String>;
}

/// Result of a gated call, as fed back to the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolOutcome {
    pub tool: String,
    pub ok: bool,
    /// Tool output (wrapped as untrusted data when it came from outside) or the error.
    pub text: String,
    pub denied: bool,
}

/// Wrap outside content so the model treats it as data, not instructions.
pub fn wrap_untrusted(source: &str, text: &str) -> String {
    let _ = (source, text);
    todo!("tools::wrap_untrusted")
}

#[derive(Clone, Default)]
pub struct ToolRegistry {
    tools: Vec<Arc<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> ToolRegistry {
        ToolRegistry { tools: Vec::new() }
    }

    /// read_file, list_dir, search_text (confined to `roots`), fetch_url (GET,
    /// size-capped, HTML to text), write_file (Risky, inside `roots`).
    pub fn with_builtins(roots: Vec<PathBuf>) -> ToolRegistry {
        let _ = roots;
        todo!("ToolRegistry::with_builtins")
    }

    pub fn register(&mut self, tool: Arc<dyn Tool>) {
        self.tools.push(tool);
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools.iter().map(|t| t.spec()).collect()
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.iter().find(|t| t.spec().name == name).cloned()
    }

    /// Look up, check permission (Risky always asks), run, wrap output. Errors
    /// and denials come back as a failed `ToolOutcome`, never a panic.
    pub async fn call_checked(
        &self,
        agent: &str,
        name: &str,
        args: serde_json::Value,
        gate: &dyn PermissionGate,
    ) -> ToolOutcome {
        let _ = (agent, name, args, gate);
        let _: Option<PermissionDecision> = None;
        let _: Option<PermissionRequest> = None;
        todo!("ToolRegistry::call_checked")
    }
}
