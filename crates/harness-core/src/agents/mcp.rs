//! Model Context Protocol client (stdio transport, JSON-RPC 2.0) so agents can
//! use tools from any MCP server. MCP tools are Risky (ask first) unless the
//! server marks them `annotations.readOnlyHint: true`.

use super::tools::Tool;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const PROTOCOL_VERSION: &str = "2025-06-18";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "inputSchema", default)]
    pub input_schema: serde_json::Value,
    #[serde(default)]
    pub read_only: bool,
}

pub struct McpClient {
    pub config: McpServerConfig,
    // child process, stdin writer, pending-request map, reader task
}

impl McpClient {
    /// Spawn the server, send `initialize` + `notifications/initialized`.
    pub async fn connect(config: McpServerConfig) -> anyhow::Result<McpClient> {
        let _ = config;
        todo!("McpClient::connect")
    }

    pub async fn list_tools(&self) -> anyhow::Result<Vec<McpToolInfo>> {
        todo!("McpClient::list_tools")
    }

    /// Calls a tool; joins text content blocks. `isError: true` becomes Err.
    pub async fn call_tool(&self, name: &str, args: serde_json::Value) -> anyhow::Result<String> {
        let _ = (name, args);
        todo!("McpClient::call_tool")
    }

    /// Each MCP tool as a harness `Tool`, named "<server>.<tool>".
    pub async fn tools(self: Arc<Self>) -> anyhow::Result<Vec<Arc<dyn Tool>>> {
        todo!("McpClient::tools")
    }

    pub async fn close(&self) -> anyhow::Result<()> {
        todo!("McpClient::close")
    }
}
