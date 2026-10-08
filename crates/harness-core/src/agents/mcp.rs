//! Model Context Protocol client (stdio transport, JSON-RPC 2.0) so agents can
//! use tools from any MCP server. MCP tools are Risky (ask first) unless the
//! server marks them `annotations.readOnlyHint: true`.
//!
//! Messages are newline-delimited JSON on the child's stdin and stdout. A
//! reader task routes each response to the request waiting on its id, answers
//! the server's `ping` requests and ignores notifications.

use super::tools::{wrap_untrusted, Risk, Tool, ToolSpec};
use anyhow::{anyhow, bail, Context};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// Longest wait for any one response from the server.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// Most `tools/list` pages followed before giving up.
const MAX_LIST_PAGES: usize = 100;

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

/// Requests waiting for an answer. `closed` is set once the server is gone so
/// new requests fail at once instead of waiting for the timeout.
#[derive(Default)]
struct PendingState {
    waiting: HashMap<u64, oneshot::Sender<Result<Value, String>>>,
    closed: bool,
}

type Pending = Arc<Mutex<PendingState>>;
type Writer = Arc<tokio::sync::Mutex<Option<ChildStdin>>>;

pub struct McpClient {
    pub config: McpServerConfig,
    child: tokio::sync::Mutex<Option<Child>>,
    stdin: Writer,
    pending: Pending,
    next_id: AtomicU64,
    /// Reader and stderr-drain tasks.
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl McpClient {
    /// Spawn the server, send `initialize` + `notifications/initialized`.
    /// `config.env` is added to the inherited environment.
    pub async fn connect(config: McpServerConfig) -> anyhow::Result<McpClient> {
        let mut child = Command::new(&config.command)
            .args(&config.args)
            .envs(&config.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting MCP server {} ({})", config.name, config.command))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("MCP server {}: no stdin", config.name))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("MCP server {}: no stdout", config.name))?;
        let pending: Pending = Arc::default();
        let writer: Writer = Arc::new(tokio::sync::Mutex::new(Some(stdin)));
        let mut tasks = vec![tokio::spawn(read_loop(stdout, pending.clone(), writer.clone(), config.name.clone()))];
        if let Some(stderr) = child.stderr.take() {
            let name = config.name.clone();
            tasks.push(tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!("mcp {name} stderr: {line}");
                }
            }));
        }
        let client = McpClient {
            config,
            child: tokio::sync::Mutex::new(Some(child)),
            stdin: writer,
            pending,
            next_id: AtomicU64::new(1),
            tasks: Mutex::new(tasks),
        };

        let init = client
            .request(
                "initialize",
                Some(json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {"name": "local-ai-harness", "version": env!("CARGO_PKG_VERSION")},
                })),
            )
            .await;
        let result = match init {
            Ok(r) => r,
            Err(e) => {
                let _ = client.close().await;
                return Err(e);
            }
        };
        let server_version = result.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
        if server_version != PROTOCOL_VERSION {
            tracing::warn!(
                "MCP server {} speaks protocol {server_version:?}, this client {PROTOCOL_VERSION}; continuing",
                client.config.name
            );
        }
        if let Err(e) = client.notify("notifications/initialized", None).await {
            let _ = client.close().await;
            return Err(e);
        }
        Ok(client)
    }

    /// All tools the server offers, following `nextCursor` pages.
    /// `read_only` comes from `annotations.readOnlyHint`.
    pub async fn list_tools(&self) -> anyhow::Result<Vec<McpToolInfo>> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let params = cursor.as_ref().map(|c| json!({"cursor": c}));
            let result = self.request("tools/list", params).await?;
            for raw in result.get("tools").and_then(Value::as_array).into_iter().flatten() {
                let mut info: McpToolInfo = serde_json::from_value(raw.clone())
                    .with_context(|| format!("MCP server {}: bad tool entry {raw}", self.config.name))?;
                info.read_only = raw.pointer("/annotations/readOnlyHint").and_then(Value::as_bool) == Some(true);
                out.push(info);
            }
            match result.get("nextCursor").and_then(Value::as_str) {
                Some(next) if !next.is_empty() && cursor.as_deref() != Some(next) => cursor = Some(next.to_string()),
                _ => return Ok(out),
            }
        }
        bail!("MCP server {}: tools/list returned more than {MAX_LIST_PAGES} pages", self.config.name)
    }

    /// Calls a tool; joins text content blocks. `isError: true` becomes Err.
    pub async fn call_tool(&self, name: &str, args: serde_json::Value) -> anyhow::Result<String> {
        let arguments = if args.is_null() { json!({}) } else { args };
        let result = self.request("tools/call", Some(json!({"name": name, "arguments": arguments}))).await?;
        let mut parts: Vec<String> = Vec::new();
        let mut skipped = 0;
        for block in result.get("content").and_then(Value::as_array).into_iter().flatten() {
            let text = match block.get("type").and_then(Value::as_str) {
                Some("text") => block.get("text").and_then(Value::as_str),
                Some("resource") => block.pointer("/resource/text").and_then(Value::as_str),
                _ => None,
            };
            match text {
                Some(t) => parts.push(t.to_string()),
                None => skipped += 1,
            }
        }
        if parts.is_empty()
            && let Some(structured) = result.get("structuredContent")
        {
            parts.push(structured.to_string());
        }
        if skipped > 0 {
            parts.push(format!("[{skipped} non-text content block(s) left out]"));
        }
        let text = parts.join("\n");
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            if text.is_empty() {
                bail!("{} reported an error", name);
            }
            bail!("{text}");
        }
        Ok(text)
    }

    /// Each MCP tool as a harness `Tool`, named "<server>.<tool>". ReadOnly only
    /// when the server marks it `readOnlyHint: true`; otherwise Risky.
    pub async fn tools(self: Arc<Self>) -> anyhow::Result<Vec<Arc<dyn Tool>>> {
        let infos = self.list_tools().await?;
        Ok(infos
            .into_iter()
            .map(|info| {
                let spec = ToolSpec {
                    name: format!("{}.{}", self.config.name, info.name),
                    description: if info.description.trim().is_empty() {
                        format!("Tool {} from MCP server {}", info.name, self.config.name)
                    } else {
                        format!("{} (MCP server {})", info.description.trim(), self.config.name)
                    },
                    parameters: if info.input_schema.is_object() {
                        info.input_schema.clone()
                    } else {
                        json!({"type": "object", "properties": {}})
                    },
                    risk: if info.read_only { Risk::ReadOnly } else { Risk::Risky },
                };
                Arc::new(McpTool { client: self.clone(), tool: info.name, spec }) as Arc<dyn Tool>
            })
            .collect())
    }

    /// Stop the server: close its stdin, kill it, fail anything still waiting.
    /// Safe to call more than once.
    pub async fn close(&self) -> anyhow::Result<()> {
        self.stdin.lock().await.take();
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        }
        for task in self.tasks.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            task.abort();
        }
        fail_all(&self.pending, "MCP server was closed");
        Ok(())
    }

    /// Send a request and wait (up to `REQUEST_TIMEOUT`) for its response.
    async fn request(&self, method: &str, params: Option<Value>) -> anyhow::Result<Value> {
        let server = &self.config.name;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut st = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if st.closed {
                bail!("MCP server {server} is not running");
            }
            st.waiting.insert(id, tx);
        }
        let mut msg = json!({"jsonrpc": "2.0", "id": id, "method": method});
        if let Some(p) = params {
            msg["params"] = p;
        }
        if let Err(e) = write_message(&self.stdin, &msg).await {
            self.forget(id);
            return Err(e.context(format!("MCP server {server}: sending {method}")));
        }
        match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(e))) => Err(anyhow!("MCP server {server}: {method}: {e}")),
            Ok(Err(_)) => Err(anyhow!("MCP server {server}: connection closed during {method}")),
            Err(_) => {
                self.forget(id);
                let cancel = json!({"requestId": id, "reason": "timed out"});
                let _ = self.notify("notifications/cancelled", Some(cancel)).await;
                Err(anyhow!("MCP server {server}: {method} timed out after {} s", REQUEST_TIMEOUT.as_secs()))
            }
        }
    }

    async fn notify(&self, method: &str, params: Option<Value>) -> anyhow::Result<()> {
        let mut msg = json!({"jsonrpc": "2.0", "method": method});
        if let Some(p) = params {
            msg["params"] = p;
        }
        write_message(&self.stdin, &msg)
            .await
            .with_context(|| format!("MCP server {}: sending {method}", self.config.name))
    }

    fn forget(&self, id: u64) {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).waiting.remove(&id);
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        // The child is killed by `kill_on_drop`; stop the background tasks too.
        if let Ok(mut tasks) = self.tasks.lock() {
            for task in tasks.drain(..) {
                task.abort();
            }
        }
    }
}

/// Write one JSON message as a single line.
async fn write_message(stdin: &Writer, msg: &Value) -> anyhow::Result<()> {
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    let mut guard = stdin.lock().await;
    let w = guard.as_mut().ok_or_else(|| anyhow!("connection closed"))?;
    w.write_all(&line).await?;
    w.flush().await?;
    Ok(())
}

fn fail_all(pending: &Pending, why: &str) {
    let waiting: Vec<_> = {
        let mut st = pending.lock().unwrap_or_else(|e| e.into_inner());
        st.closed = true;
        st.waiting.drain().collect()
    };
    for (_, tx) in waiting {
        let _ = tx.send(Err(why.to_string()));
    }
}

/// Route responses to waiting requests until the server closes stdout.
async fn read_loop(stdout: ChildStdout, pending: Pending, stdin: Writer, server: String) {
    let mut lines = BufReader::new(stdout).lines();
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<Value>(&line) {
                    Ok(msg) => handle_message(msg, &pending, &stdin, &server).await,
                    Err(e) => tracing::debug!("mcp {server}: ignoring non-JSON line ({e})"),
                }
            }
            Ok(None) => break,
            Err(e) => {
                tracing::warn!("mcp {server}: read error: {e}");
                break;
            }
        }
    }
    fail_all(&pending, "MCP server closed the connection");
}

async fn handle_message(msg: Value, pending: &Pending, stdin: &Writer, server: &str) {
    let method = msg.get("method").and_then(Value::as_str);
    let id = msg.get("id").filter(|v| !v.is_null());
    match (method, id) {
        // Response to one of our requests.
        (None, Some(id)) => {
            let Some(id) = id.as_u64() else { return };
            let tx = pending.lock().unwrap_or_else(|e| e.into_inner()).waiting.remove(&id);
            let Some(tx) = tx else { return };
            let outcome = match msg.get("error") {
                Some(err) => Err(format!(
                    "{} (code {})",
                    err.get("message").and_then(Value::as_str).unwrap_or("error"),
                    err.get("code").and_then(Value::as_i64).unwrap_or(0)
                )),
                None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = tx.send(outcome);
        }
        // Request from the server: answer ping, decline the rest.
        (Some(method), Some(id)) => {
            let reply = if method == "ping" {
                json!({"jsonrpc": "2.0", "id": id, "result": {}})
            } else {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("method not supported by this client: {method}")},
                })
            };
            if let Err(e) = write_message(stdin, &reply).await {
                tracing::debug!("mcp {server}: could not answer {method}: {e}");
            }
        }
        (Some(method), None) => tracing::debug!("mcp {server}: notification {method}"),
        (None, None) => {}
    }
}

/// One MCP tool exposed as a harness tool. Output (and error text, which also
/// comes from the server) is wrapped as untrusted data.
struct McpTool {
    client: Arc<McpClient>,
    tool: String,
    spec: ToolSpec,
}

#[async_trait::async_trait]
impl Tool for McpTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn describe_call(&self, args: &Value) -> String {
        let args = args.to_string();
        let mut shown: String = args.chars().take(160).collect();
        if shown.len() < args.len() {
            shown.push_str("...");
        }
        format!("{} {shown}", self.spec.name)
    }

    async fn call(&self, args: Value) -> anyhow::Result<String> {
        let source = format!("MCP tool {}", self.spec.name);
        match self.client.call_tool(&self.tool, args).await {
            Ok(text) => Ok(wrap_untrusted(&source, &text)),
            Err(e) => Err(anyhow!("{}", wrap_untrusted(&source, &format!("{e:#}")))),
        }
    }
}
