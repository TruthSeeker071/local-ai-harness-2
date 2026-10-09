//! Orchestrator control flow against a fake llama-server: a small HTTP server
//! on a local port that answers /v1/chat/completions with scripted JSON (plan,
//! helper steps) and a scripted SSE stream (merge). No model needed.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness_core::agents::orchestrator::Cancelled;
use harness_core::agents::{
    run_solo_agent, run_solo_agent_with_context, run_team, AgentEvent, PermissionDecision, PermissionGate,
    PermissionRequest, TeamMode, TeamPlan, TeamRuntime, ToolRegistry,
};
use harness_core::agents::orchestrator::HELPER_RESULT_CHARS;
use harness_core::engine::ChatClient;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio_util::sync::CancellationToken;

// ---------------------------------------------------------------------------
// Fake server

/// What the fake server sends back for one request.
enum Reply {
    /// A normal (non-streamed) chat completion with this message content.
    Content(String),
    /// An SSE stream with these content pieces.
    Stream(Vec<String>),
    /// An HTTP error.
    Error(u16, String),
}

type Handler = dyn Fn(&Value) -> (Reply, Duration) + Send + Sync;

struct FakeServer {
    url: String,
    /// Every request body, in arrival order.
    requests: Arc<Mutex<Vec<Value>>>,
    /// Most requests the server was working on at the same moment.
    peak: Arc<AtomicU32>,
}

impl FakeServer {
    fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

/// Starts a server that answers each request with `handler(body)` after the
/// returned delay. One request per connection (`Connection: close`).
async fn fake_server(handler: impl Fn(&Value) -> (Reply, Duration) + Send + Sync + 'static) -> FakeServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handler: Arc<Handler> = Arc::new(handler);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let in_flight = Arc::new(AtomicU32::new(0));
    let peak = Arc::new(AtomicU32::new(0));
    let (reqs, peak2) = (requests.clone(), peak.clone());
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let (handler, reqs, in_flight, peak) = (handler.clone(), reqs.clone(), in_flight.clone(), peak2.clone());
            tokio::spawn(async move {
                let _ = serve(sock, handler, reqs, in_flight, peak).await;
            });
        }
    });
    FakeServer { url, requests, peak }
}

async fn serve(
    mut sock: TcpStream,
    handler: Arc<Handler>,
    requests: Arc<Mutex<Vec<Value>>>,
    in_flight: Arc<AtomicU32>,
    peak: Arc<AtomicU32>,
) -> std::io::Result<()> {
    let body = read_request(&mut sock).await?;
    let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    requests.lock().unwrap().push(value.clone());
    let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
    peak.fetch_max(now, Ordering::SeqCst);
    let (reply, delay) = handler(&value);
    tokio::time::sleep(delay).await;
    // Done before replying, so the client's next request cannot overlap this one.
    in_flight.fetch_sub(1, Ordering::SeqCst);
    write_reply(&mut sock, reply).await
}

async fn read_request(sock: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        let n = sock.read(&mut chunk).await?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_ascii_lowercase();
    let len: usize = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    while buf.len() < header_end + len {
        let n = sock.read(&mut chunk).await?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(buf[header_end..header_end + len].to_vec())
}

async fn write_reply(sock: &mut TcpStream, reply: Reply) -> std::io::Result<()> {
    match reply {
        Reply::Content(content) => {
            let body = json!({
                "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 5}
            })
            .to_string();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            sock.write_all(head.as_bytes()).await?;
            sock.write_all(body.as_bytes()).await?;
        }
        Reply::Error(code, text) => {
            let head = format!(
                "HTTP/1.1 {code} Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                text.len()
            );
            sock.write_all(head.as_bytes()).await?;
            sock.write_all(text.as_bytes()).await?;
        }
        Reply::Stream(pieces) => {
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await?;
            for piece in pieces {
                let event = json!({"choices": [{"index": 0, "delta": {"content": piece}, "finish_reason": null}]});
                sock.write_all(format!("data: {event}\n\n").as_bytes()).await?;
                sock.flush().await?;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let last = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
            sock.write_all(format!("data: {last}\n\ndata: [DONE]\n\n").as_bytes()).await?;
        }
    }
    sock.shutdown().await
}

// ---------------------------------------------------------------------------
// Request helpers

fn is_plan(req: &Value) -> bool {
    req.pointer("/response_format/json_schema/schema/properties/subtasks").is_some()
}

fn is_merge(req: &Value) -> bool {
    req["stream"] == json!(true)
}

fn is_step(req: &Value) -> bool {
    !is_plan(req) && !is_merge(req)
}

/// The first user message (task or helper part).
fn first_user(req: &Value) -> String {
    req["messages"][1]["content"].as_str().unwrap_or_default().to_string()
}

fn last_message(req: &Value) -> String {
    req["messages"].as_array().and_then(|m| m.last()).and_then(|m| m["content"].as_str()).unwrap_or_default().to_string()
}

fn system_prompt(req: &Value) -> String {
    req["messages"][0]["content"].as_str().unwrap_or_default().to_string()
}

/// Tool steps already taken in this conversation.
fn steps_taken(req: &Value) -> usize {
    req["messages"].as_array().map(|m| m.iter().filter(|m| m["role"] == "assistant").count()).unwrap_or(0)
}

fn thinking(req: &Value) -> Option<bool> {
    req.pointer("/chat_template_kwargs/enable_thinking").and_then(Value::as_bool)
}

fn step_actions(req: &Value) -> Value {
    req.pointer("/response_format/json_schema/schema/properties/action/enum").cloned().unwrap_or(Value::Null)
}

// ---------------------------------------------------------------------------
// Fixtures

/// Records every permission question and denies it.
#[derive(Default)]
struct CountingDeny {
    asked: Mutex<Vec<PermissionRequest>>,
}

#[async_trait::async_trait]
impl PermissionGate for CountingDeny {
    async fn ask(&self, req: &PermissionRequest) -> PermissionDecision {
        self.asked.lock().unwrap().push(req.clone());
        PermissionDecision::Deny
    }
}

fn team_plan(parallel: u32, max_subtasks: u32) -> TeamPlan {
    TeamPlan {
        mode: TeamMode::Team,
        helpers_parallel: parallel,
        max_subtasks,
        ctx_per_helper: 8192,
        lead_ctx: 8192,
        engine_slots: parallel,
        helper_model_id: None,
        limited_by: None,
        reasons: vec![],
    }
}

fn drain(rx: &mut UnboundedReceiver<AgentEvent>) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    while let Ok(e) = rx.try_recv() {
        events.push(e);
    }
    events
}

const HELPER_DELAY: Duration = Duration::from_millis(150);

/// Plan: Alpha (reads a file), Beta (tries a risky write), Gamma (server error).
/// Helper steps are slow so helpers overlap; the merge streams three pieces.
fn team_handler(req: &Value) -> (Reply, Duration) {
    if is_plan(req) {
        let plan = json!({"subtasks": [
            {"title": "Alpha", "instructions": "Read a.txt and report the secret word."},
            {"title": "Beta", "instructions": "Save notes to notes.txt."},
            {"title": "Gamma", "instructions": "Look up Gamma."}
        ]});
        return (Reply::Content(plan.to_string()), Duration::ZERO);
    }
    if is_merge(req) {
        let pieces = ["Alpha: the word is heron. ", "Beta: no notes. ", "Gamma is missing."];
        return (Reply::Stream(pieces.iter().map(|s| s.to_string()).collect()), Duration::ZERO);
    }
    let part = first_user(req);
    let step = steps_taken(req);
    let content = if part.contains("Your part: Alpha") {
        if step == 0 {
            json!({"action": "tool", "tool": "read_file", "args": {"path": "a.txt"}, "text": "read the file"})
        } else {
            json!({"action": "answer", "tool": "", "args": {}, "text": "Alpha report: the secret word is heron."})
        }
    } else if part.contains("Your part: Beta") {
        if step == 0 {
            json!({"action": "tool", "tool": "write_file", "args": {"path": "notes.txt", "content": "x"}, "text": ""})
        } else {
            json!({"action": "answer", "tool": "", "args": {}, "text": "Beta report: the notes were not saved."})
        }
    } else {
        return (Reply::Error(500, "boom".to_string()), HELPER_DELAY);
    };
    (Reply::Content(content.to_string()), HELPER_DELAY)
}

fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "The secret word is heron.").unwrap();
    dir
}

fn assert_send<T: Send>(_: &T) {}

// ---------------------------------------------------------------------------
// Tests

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn team_runs_helpers_in_parallel_and_merges() {
    let server = fake_server(team_handler).await;
    let dir = workspace();
    let tools = ToolRegistry::with_builtins(vec![dir.path().to_path_buf()]);
    let gate = CountingDeny::default();
    let (tx, mut rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: true,
        max_steps: 3,
    };
    let plan = team_plan(3, 4);

    let fut = run_team("Report on Alpha, Beta and Gamma.", &plan, &rt);
    assert_send(&fut);
    let out = fut.await.expect("team run");

    // Plan and concurrency.
    let titles: Vec<&str> = out.subtasks.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Alpha", "Beta", "Gamma"]);
    assert_eq!(out.subtasks.iter().map(|s| s.id).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(out.max_concurrency, 3, "all three helpers should overlap");
    assert!(server.peak.load(Ordering::SeqCst) >= 2, "server saw requests overlap");

    // Results: two reports and one failure.
    assert_eq!(out.helper_results.len(), 3);
    assert!(matches!(&out.helper_results[0], (1, Ok(r)) if r.contains("heron")), "{:?}", out.helper_results);
    assert!(matches!(&out.helper_results[1], (2, Ok(r)) if r.contains("not saved")), "{:?}", out.helper_results);
    assert!(matches!(&out.helper_results[2], (3, Err(e)) if e.contains("500")), "{:?}", out.helper_results);
    assert_eq!(out.answer, "Alpha: the word is heron. Beta: no notes. Gamma is missing.");

    // The risky write was asked about once, denied, and nothing was written.
    let asked = gate.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!((asked[0].agent.as_str(), asked[0].tool.as_str()), ("helper-2", "write_file"));
    assert!(!dir.path().join("notes.txt").exists());

    // Events.
    let events = drain(&mut rx);
    assert_eq!(events[0], AgentEvent::Planning);
    assert!(matches!(&events[1], AgentEvent::Planned { subtasks, parallel: 3 } if subtasks.len() == 3), "{:?}", events[1]);
    assert_eq!(events.last(), Some(&AgentEvent::Done { answer: out.answer.clone() }));
    let started = events.iter().filter(|e| matches!(e, AgentEvent::HelperStarted { .. })).count();
    assert_eq!(started, 3);
    let pos = |pred: &dyn Fn(&AgentEvent) -> bool| events.iter().position(pred).expect("event present");
    let merging = pos(&|e| *e == AgentEvent::Merging);
    let failed = pos(&|e| matches!(e, AgentEvent::HelperFailed { id: 3, .. }));
    let finished1 = pos(&|e| matches!(e, AgentEvent::HelperFinished { id: 1, .. }));
    let finished2 = pos(&|e| matches!(e, AgentEvent::HelperFinished { id: 2, .. }));
    assert!(failed < merging && finished1 < merging && finished2 < merging);
    assert!(events.iter().any(|e| matches!(e,
        AgentEvent::ToolCall { agent, tool, summary } if agent == "helper-1" && tool == "read_file" && !summary.is_empty())));
    assert!(events.iter().any(|e| matches!(e,
        AgentEvent::ToolResult { agent, tool, ok: true, chars } if agent == "helper-1" && tool == "read_file" && *chars > 0)));
    assert!(events.iter().any(|e| matches!(e,
        AgentEvent::ToolResult { agent, tool, ok: false, .. } if agent == "helper-2" && tool == "write_file")));
    let streamed: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::AnswerDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, out.answer);

    // Requests: thinking for plan and merge only, schemas, wrapping, safety rules.
    let reqs = server.requests();
    let plan_req = reqs.iter().find(|r| is_plan(r)).unwrap();
    assert_eq!(thinking(plan_req), Some(true));
    assert_eq!(plan_req.pointer("/response_format/json_schema/schema/properties/subtasks/maxItems"), Some(&json!(4)));
    // The lead plans knowing what the shared folder holds, with names wrapped as data.
    let plan_input = first_user(plan_req);
    assert!(plan_input.starts_with("Report on Alpha, Beta and Gamma.") && plan_input.contains("a.txt"), "{plan_input}");
    assert!(plan_input.contains("<untrusted-data source=\"names in folder .\">"), "{plan_input}");
    let merge_req = reqs.iter().find(|r| is_merge(r)).unwrap();
    assert_eq!(thinking(merge_req), Some(true));
    let merge_input = last_message(merge_req);
    assert!(merge_input.contains("<untrusted-data source=\"helper-1 report\">"), "{merge_input}");
    assert!(merge_input.contains("Part 3: Gamma\nThis part failed"), "{merge_input}");
    let steps: Vec<&Value> = reqs.iter().filter(|r| is_step(r)).collect();
    assert!(steps.iter().all(|r| thinking(r) == Some(false)), "helpers think off");
    let tool_enum = steps[0].pointer("/response_format/json_schema/schema/properties/tool/enum").unwrap();
    for name in ["read_file", "write_file", ""] {
        assert!(tool_enum.as_array().unwrap().contains(&json!(name)), "{tool_enum}");
    }
    for req in [plan_req, merge_req, steps[0]] {
        let sys = system_prompt(req);
        assert!(sys.contains("untrusted") && sys.contains("permission"), "{sys}");
    }
    let alpha_second = steps
        .iter()
        .find(|r| first_user(r).contains("Your part: Alpha") && steps_taken(r) == 1)
        .expect("Alpha's second step");
    let fed_back = last_message(alpha_second);
    assert!(fed_back.contains("<untrusted-data") && fed_back.contains("heron"), "{fed_back}");
    let beta_second = steps.iter().find(|r| first_user(r).contains("Your part: Beta") && steps_taken(r) == 1).unwrap();
    assert!(last_message(beta_second).contains("(denied)"), "{}", last_message(beta_second));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_parallel_helper_means_no_overlap() {
    let server = fake_server(team_handler).await;
    let dir = workspace();
    let tools = ToolRegistry::with_builtins(vec![dir.path().to_path_buf()]);
    let gate = CountingDeny::default();
    let (tx, _rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: false,
        max_steps: 3,
    };
    let started = Instant::now();
    let out = run_team("Report on Alpha, Beta and Gamma.", &team_plan(1, 4), &rt).await.expect("team run");
    assert_eq!(out.max_concurrency, 1);
    assert_eq!(server.peak.load(Ordering::SeqCst), 1);
    // Five slow helper requests one after another.
    assert!(started.elapsed() >= HELPER_DELAY * 5, "{:?}", started.elapsed());
    assert!(server.requests().iter().all(|r| thinking(r) == Some(false)));
    assert_eq!(out.helper_results.iter().filter(|(_, r)| r.is_ok()).count(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn solo_agent_is_forced_to_answer_after_max_steps() {
    // Always asks for a tool when the schema allows it: list the folder, then read a.txt.
    let server = fake_server(|req| {
        let content = if step_actions(req) == json!(["tool", "answer"]) {
            if steps_taken(req) == 0 {
                json!({"action": "tool", "tool": "list_dir", "args": {"path": "."}, "text": ""})
            } else {
                json!({"action": "tool", "tool": "read_file", "args": {"path": "a.txt"}, "text": ""})
            }
        } else {
            json!({"action": "answer", "tool": "", "args": {}, "text": "  final answer  "})
        };
        (Reply::Content(content.to_string()), Duration::ZERO)
    })
    .await;
    let dir = workspace();
    let tools = ToolRegistry::with_builtins(vec![dir.path().to_path_buf()]);
    let gate = CountingDeny::default();
    let (tx, mut rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: false,
        max_steps: 2,
    };
    let answer = run_solo_agent("What is in the folder?", &rt).await.expect("solo run");
    assert_eq!(answer, "final answer");

    let reqs = server.requests();
    assert_eq!(reqs.len(), 3);
    assert_eq!(step_actions(&reqs[2]), json!(["answer"]));
    assert!(last_message(&reqs[2]).contains("no tool calls left"), "{}", last_message(&reqs[2]));
    assert!(last_message(&reqs[1]).contains("a.txt"), "{}", last_message(&reqs[1]));
    assert!(last_message(&reqs[2]).contains("heron"), "{}", last_message(&reqs[2]));
    let sys = system_prompt(&reqs[0]);
    assert!(sys.contains("untrusted") && sys.contains("permission"), "{sys}");

    let events = drain(&mut rx);
    let calls = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::ToolCall { agent, .. } if agent == "lead"))
        .count();
    assert_eq!(calls, 2);
    assert_eq!(events.last(), Some(&AgentEvent::Done { answer: "final answer".into() }));
    assert!(gate.asked.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn solo_agent_without_tools_answers_at_once() {
    let server = fake_server(|_| {
        (Reply::Content(json!({"action": "answer", "tool": "", "args": {}, "text": "42"}).to_string()), Duration::ZERO)
    })
    .await;
    let tools = ToolRegistry::new();
    let gate = CountingDeny::default();
    let (tx, _rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: true,
        max_steps: 5,
    };
    assert_eq!(run_solo_agent("Answer?", &rt).await.unwrap(), "42");
    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(step_actions(&reqs[0]), json!(["answer"]));
    assert_eq!(thinking(&reqs[0]), Some(true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_during_helpers_stops_quickly() {
    let server = fake_server(|req| {
        if is_plan(req) {
            let plan = json!({"subtasks": [{"title": "A", "instructions": "a"}, {"title": "B", "instructions": "b"}]});
            return (Reply::Content(plan.to_string()), Duration::ZERO);
        }
        let step = json!({"action": "answer", "tool": "", "args": {}, "text": "late"});
        (Reply::Content(step.to_string()), Duration::from_secs(10))
    })
    .await;
    let tools = ToolRegistry::new();
    let gate = CountingDeny::default();
    let (tx, mut rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let cancel = CancellationToken::new();
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: cancel.clone(),
        thinking: false,
        max_steps: 2,
    };
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        cancel.cancel();
    });
    let started = Instant::now();
    let err = run_team("two parts", &team_plan(2, 4), &rt).await.expect_err("cancelled run fails");
    canceller.await.unwrap();
    assert!(err.is::<Cancelled>(), "{err:#}");
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    let events = drain(&mut rx);
    assert!(events.iter().any(|e| matches!(e, AgentEvent::HelperStarted { .. })));
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Merging | AgentEvent::Done { .. })), "{events:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_during_planning_stops_quickly() {
    let server = fake_server(|_| (Reply::Content("{}".to_string()), Duration::from_secs(10))).await;
    let tools = ToolRegistry::new();
    let gate = CountingDeny::default();
    let (tx, mut rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let cancel = CancellationToken::new();
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: cancel.clone(),
        thinking: true,
        max_steps: 2,
    };
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        cancel.cancel();
    });
    let started = Instant::now();
    let err = run_team("anything", &team_plan(2, 4), &rt).await.expect_err("cancelled run fails");
    canceller.await.unwrap();
    assert!(err.is::<Cancelled>(), "{err:#}");
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    assert_eq!(drain(&mut rx), vec![AgentEvent::Planning]);
    // Cancelled before it started: no request at all.
    let rt2 = TeamRuntime { cancel: rt.cancel.clone(), events: unbounded_channel().0, ..rt };
    let before = server.requests().len();
    assert!(run_solo_agent("x", &rt2).await.unwrap_err().is::<Cancelled>());
    assert_eq!(server.requests().len(), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn planning_without_thinking_after_a_thinking_failure() {
    // The thinking plan request fails; the plain one works.
    let server = fake_server(|req| {
        if is_plan(req) {
            if thinking(req) == Some(true) {
                return (Reply::Error(500, "thinking broke".to_string()), Duration::ZERO);
            }
            let plan = json!({"subtasks": [{"title": "Only", "instructions": "do it"}]});
            return (Reply::Content(plan.to_string()), Duration::ZERO);
        }
        if is_merge(req) {
            return (Reply::Stream(vec!["merged".to_string()]), Duration::ZERO);
        }
        (Reply::Content(json!({"action": "answer", "tool": "", "args": {}, "text": "part done"}).to_string()), Duration::ZERO)
    })
    .await;
    let tools = ToolRegistry::new();
    let gate = CountingDeny::default();
    let (tx, _rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: true,
        max_steps: 2,
    };
    let out = run_team("one thing", &team_plan(3, 4), &rt).await.expect("team run");
    assert_eq!(out.answer, "merged");
    assert_eq!(out.subtasks.len(), 1);
    assert_eq!(out.max_concurrency, 1);
    let plans: Vec<Option<bool>> = server.requests().iter().filter(|r| is_plan(r)).map(thinking).collect();
    assert_eq!(plans, [Some(true), Some(false)]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeated_tool_call_is_not_run_again() {
    // Reads a.txt twice, then answers.
    let server = fake_server(|req| {
        let content = if steps_taken(req) < 2 {
            json!({"action": "tool", "tool": "read_file", "args": {"path": "a.txt"}, "text": ""})
        } else {
            json!({"action": "answer", "tool": "", "args": {}, "text": "heron"})
        };
        (Reply::Content(content.to_string()), Duration::ZERO)
    })
    .await;
    let dir = workspace();
    let tools = ToolRegistry::with_builtins(vec![dir.path().to_path_buf()]);
    let gate = CountingDeny::default();
    let (tx, mut rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: false,
        max_steps: 4,
    };
    assert_eq!(run_solo_agent("Secret word?", &rt).await.unwrap(), "heron");
    let reqs = server.requests();
    assert_eq!(reqs.len(), 3);
    let second = last_message(&reqs[2]);
    assert!(second.contains("already called read_file"), "{second}");
    assert!(second.contains("2 tool call(s) left"), "{second}");
    // History echoes steps in schema key order.
    let echoed = reqs[2]["messages"][2]["content"].as_str().unwrap();
    assert_eq!(echoed, r#"{"action":"tool","tool":"read_file","args":{"path":"a.txt"},"text":""}"#);
    let calls = drain(&mut rx).into_iter().filter(|e| matches!(e, AgentEvent::ToolCall { .. })).count();
    assert_eq!(calls, 1, "the repeat must not run the tool");
}

// ---------------------------------------------------------------------------
// Context budgets: a fake server with a fixed context per slot that rejects any
// request whose prompt plus answer budget does not fit, the way llama-server
// rejects a prompt over the slot's context.

/// Prompt tokens as the fake server counts them: 3 characters of message text
/// per token, plus 10 per message for the chat template.
fn fake_prompt_tokens(req: &Value) -> u64 {
    req["messages"]
        .as_array()
        .map(|ms| ms.iter().map(|m| m["content"].as_str().map_or(0, |c| c.chars().count() as u64).div_ceil(3) + 10).sum())
        .unwrap_or(0)
}

fn fits(req: &Value, n_ctx: u64) -> bool {
    fake_prompt_tokens(req) + req["max_tokens"].as_u64().unwrap_or(0) <= n_ctx
}

/// `inner`, behind a context check that answers llama-server's 400 error.
fn within_context(
    n_ctx: u64,
    inner: impl Fn(&Value) -> (Reply, Duration) + Send + Sync + 'static,
) -> impl Fn(&Value) -> (Reply, Duration) + Send + Sync + 'static {
    move |req| {
        if !fits(req, n_ctx) {
            let error = json!({"error": {"code": 400, "type": "exceed_context_size_error", "message": format!(
                "the request exceeds the available context size: {} prompt tokens + {} max_tokens > {n_ctx}",
                fake_prompt_tokens(req),
                req["max_tokens"]
            )}});
            return (Reply::Error(400, error.to_string()), Duration::ZERO);
        }
        inner(req)
    }
}

/// Eight parts. With `read_first`, each helper reads big.txt before it answers;
/// every helper report is `report_chars` long with markers at both ends.
fn eight_part_handler(read_first: bool, report_chars: usize) -> impl Fn(&Value) -> (Reply, Duration) + Send + Sync + 'static {
    move |req| {
        if is_plan(req) {
            let parts: Vec<Value> =
                (1..=8).map(|i| json!({"title": format!("Part{i}"), "instructions": format!("Cover topic {i}.")})).collect();
            return (Reply::Content(json!({"subtasks": parts}).to_string()), Duration::ZERO);
        }
        if is_merge(req) {
            return (Reply::Stream(vec!["merged".to_string()]), Duration::ZERO);
        }
        let part = first_user(req);
        let id = (1..=8).find(|i| part.contains(&format!("Your part: Part{i}\n"))).unwrap_or(0);
        let content = if read_first && steps_taken(req) == 0 {
            json!({"action": "tool", "tool": "read_file", "args": {"path": "big.txt"}, "text": ""})
        } else {
            let body = "r".repeat(report_chars.saturating_sub(40));
            json!({"action": "answer", "tool": "", "args": {}, "text": format!("START-{id} {body} END-{id}")})
        };
        (Reply::Content(content.to_string()), Duration::ZERO)
    }
}

fn plan_with_context(parallel: u32, ctx: u32) -> TeamPlan {
    TeamPlan { ctx_per_helper: ctx, lead_ctx: ctx, ..team_plan(parallel, 8) }
}

/// Eight helper reports of 6,000 characters (48,000 in all, about 16,000
/// tokens) cannot all go into a 16k merge prompt: they are cut so the merge
/// fits with its full answer budget, and every part keeps both ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn eight_long_reports_fit_a_16k_merge() {
    let server = fake_server(within_context(16_384, eight_part_handler(false, HELPER_RESULT_CHARS))).await;
    let tools = ToolRegistry::new();
    let gate = CountingDeny::default();
    let (tx, _rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: false,
        max_steps: 2,
    };
    let out = run_team("Cover eight topics.", &plan_with_context(3, 16_384), &rt).await.expect("team run");
    assert_eq!(out.answer, "merged");
    assert_eq!(out.helper_results.iter().filter(|(_, r)| r.is_ok()).count(), 8);
    let reqs = server.requests();
    assert!(reqs.iter().all(|r| fits(r, 16_384)));
    let merge = reqs.iter().find(|r| is_merge(r)).expect("merge request");
    assert_eq!(merge["max_tokens"], json!(4096), "the answer keeps its full budget");
    let input = last_message(merge);
    for i in 1..=8 {
        assert!(input.contains(&format!("START-{i} ")) && input.contains(&format!(" END-{i}")), "part {i} lost an end");
    }
    assert!(input.contains("characters cut"));
}

/// An 8k context with thinking on: planning, helper steps after a large tool
/// result, and the merge of eight reports all fit, and the merge still has
/// room to answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn small_context_team_fits_every_request() {
    let server = fake_server(within_context(8_192, eight_part_handler(true, HELPER_RESULT_CHARS))).await;
    let dir = workspace();
    std::fs::write(dir.path().join("big.txt"), "word ".repeat(12_000)).unwrap();
    let tools = ToolRegistry::with_builtins(vec![dir.path().to_path_buf()]);
    let gate = CountingDeny::default();
    let (tx, _rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: true,
        max_steps: 2,
    };
    let out = run_team("Cover eight topics.", &plan_with_context(2, 8_192), &rt).await.expect("team run");
    assert_eq!(out.helper_results.iter().filter(|(_, r)| r.is_ok()).count(), 8, "{:?}", out.helper_results);
    let reqs = server.requests();
    let over: Vec<u64> = reqs.iter().filter(|r| !fits(r, 8_192)).map(fake_prompt_tokens).collect();
    assert!(over.is_empty(), "requests over the context: {over:?}");
    let plan = reqs.iter().find(|r| is_plan(r)).unwrap();
    assert_eq!(thinking(plan), Some(true), "planning kept thinking on");
    let merge = reqs.iter().find(|r| is_merge(r)).unwrap();
    assert!(merge["max_tokens"].as_u64().unwrap() >= 4_000, "{}", merge["max_tokens"]);
    // Helpers saw the file, cut to fit.
    assert!(reqs.iter().any(|r| is_step(r) && last_message(r).contains("word word") && last_message(r).contains("characters cut")));
}

/// A solo agent on a 4k slot: two large tool results and the answer step all fit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn solo_agent_fits_a_small_context() {
    let server = fake_server(within_context(4_096, |req| {
        let content = match steps_taken(req) {
            0 => json!({"action": "tool", "tool": "read_file", "args": {"path": "big.txt"}, "text": ""}),
            1 => json!({"action": "tool", "tool": "read_file", "args": {"path": "big2.txt"}, "text": ""}),
            _ => json!({"action": "answer", "tool": "", "args": {}, "text": "done"}),
        };
        (Reply::Content(content.to_string()), Duration::ZERO)
    }))
    .await;
    let dir = workspace();
    std::fs::write(dir.path().join("big.txt"), "alpha ".repeat(10_000)).unwrap();
    std::fs::write(dir.path().join("big2.txt"), "beta ".repeat(10_000)).unwrap();
    let tools = ToolRegistry::with_builtins(vec![dir.path().to_path_buf()]);
    let gate = CountingDeny::default();
    let (tx, _rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: false,
        max_steps: 3,
    };
    assert_eq!(run_solo_agent_with_context("Read both files.", 4_096, &rt).await.expect("solo run"), "done");
    let reqs = server.requests();
    assert_eq!(reqs.len(), 3);
    assert!(reqs.iter().all(|r| fits(r, 4_096)));
    assert!(reqs.iter().all(|r| r["max_tokens"].as_u64().unwrap() >= 1_024), "steps keep room to answer");
}

/// Two quick helper parts, a one-piece merge, and the lead's save step: a
/// write of summary.txt, then a sentence about the outcome.
fn save_handler(req: &Value) -> (Reply, Duration) {
    if is_plan(req) {
        let plan = json!({"subtasks": [
            {"title": "Alpha", "instructions": "Report on Alpha."},
            {"title": "Beta", "instructions": "Report on Beta."}
        ]});
        return (Reply::Content(plan.to_string()), Duration::ZERO);
    }
    if is_merge(req) {
        return (Reply::Stream(vec!["Alpha and Beta compared.".to_string()]), Duration::ZERO);
    }
    let content = if system_prompt(req).contains("Your only job now") {
        if steps_taken(req) == 0 {
            json!({"action": "tool", "tool": "write_file", "args": {"path": "summary.txt", "content": "Alpha and Beta compared."}, "text": ""})
        } else {
            json!({"action": "answer", "tool": "", "args": {}, "text": "summary.txt was not saved: permission was denied."})
        }
    } else {
        json!({"action": "answer", "tool": "", "args": {}, "text": "A report."})
    };
    (Reply::Content(content.to_string()), Duration::ZERO)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn team_saves_a_file_only_when_asked_and_only_through_the_gate() {
    let server = fake_server(save_handler).await;
    let dir = workspace();
    let tools = ToolRegistry::with_builtins(vec![dir.path().to_path_buf()]);
    let gate = CountingDeny::default();
    let (tx, mut rx) = unbounded_channel();
    let client = ChatClient::new(&server.url);
    let rt = TeamRuntime {
        lead: client.clone(),
        helper: client,
        tools: &tools,
        gate: &gate,
        events: tx,
        cancel: CancellationToken::new(),
        thinking: false,
        max_steps: 3,
    };

    // No save asked: no save step, no question.
    let out = run_team("Compare Alpha and Beta.", &team_plan(2, 4), &rt).await.expect("team run");
    assert_eq!(out.answer, "Alpha and Beta compared.");
    assert!(!server.requests().iter().any(|r| system_prompt(r).contains("Your only job now")));
    assert!(gate.asked.lock().unwrap().is_empty());
    drain(&mut rx);

    // Save asked: the lead's write goes through the gate, is denied, and the note ends the answer.
    let out = run_team("Compare Alpha and Beta and save the comparison to summary.txt.", &team_plan(2, 4), &rt)
        .await
        .expect("team run");
    let asked = gate.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!((asked[0].agent.as_str(), asked[0].tool.as_str()), ("lead", "write_file"));
    assert!(!dir.path().join("summary.txt").exists(), "a denied write must not create the file");
    assert_eq!(out.answer, "Alpha and Beta compared.\n\nsummary.txt was not saved: permission was denied.");
    let events = drain(&mut rx);
    let streamed: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::AnswerDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, out.answer);
    assert_eq!(events.last(), Some(&AgentEvent::Done { answer: out.answer.clone() }));
    assert!(events.iter().any(|e| matches!(e,
        AgentEvent::ToolResult { agent, tool, ok: false, .. } if agent == "lead" && tool == "write_file")));
}
