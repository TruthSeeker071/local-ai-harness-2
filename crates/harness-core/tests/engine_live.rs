//! Live tests against a real llama-server and the dev model (Qwen 3.5 2B).
//! Each test skips with a note when either is missing. The tests share one lock
//! so at most one of them loads models at a time.

use std::path::PathBuf;
use std::time::Duration;

use harness_core::engine::{
    ChatClient, ChatMessage, ChatOptions, Delta, EngineManager, EngineRole, EngineSpec, LlamaServer, find_llama_server,
};
use serde_json::json;

static LIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// llama-server binary and dev model, or None (with a printed note) when missing.
fn live_setup() -> Option<(PathBuf, PathBuf)> {
    let Some(bin) = find_llama_server() else {
        eprintln!("note: llama-server not found, skipping live engine test");
        return None;
    };
    let model = std::env::var_os("LAH_DEV_MODEL").map(PathBuf::from).unwrap_or_else(|| {
        harness_core::paths::v1_models_folder().unwrap_or_else(harness_core::paths::models_dir).join("qwen3.5-2b").join("Qwen3.5-2B-Q4_K_M.gguf")
    });
    if !model.is_file() {
        eprintln!("note: dev model {} not found, skipping live engine test", model.display());
        return None;
    }
    Some((bin, model))
}

fn dev_spec(model: PathBuf, ctx_per_slot: u32) -> EngineSpec {
    EngineSpec { model_path: model, mmproj_path: None, ctx_per_slot, slots: 2, gpu_layers: -1, extra_args: vec![] }
}

fn quick(max_tokens: u32) -> ChatOptions {
    ChatOptions { max_tokens: Some(max_tokens), temperature: Some(0.0), thinking: Some(false), ..Default::default() }
}

/// True when no process with this pid exists.
#[cfg(windows)]
fn gone(pid: u32) -> bool {
    let filter = format!("PID eq {pid}");
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &filter, "/NH", "/FO", "CSV"])
        .output()
        .expect("tasklist runs");
    !String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

/// True when no process with this pid exists.
#[cfg(unix)]
fn gone(pid: u32) -> bool {
    // SAFETY: signal 0 only checks whether the process exists.
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[tokio::test]
async fn live_server_chat_stream_json_concurrent_stop() {
    let Some((bin, model)) = live_setup() else { return };
    let _guard = LIVE.lock().await;
    let logs = tempfile::tempdir().unwrap();
    let server = LlamaServer::start(&bin, dev_spec(model, 4096), &logs.path().join("llama-main.log"), Duration::from_secs(120))
        .await
        .expect("server starts");
    let pid = server.pid().expect("running server has a pid");
    let client = server.client();
    assert!(client.health().await);

    // Plain chat.
    let msgs = [ChatMessage::user("What is the capital of France? Answer with one word.")];
    let r = client.chat(&msgs, &quick(16)).await.expect("chat");
    assert!(r.content.to_lowercase().contains("paris"), "content: {:?}", r.content);
    assert!(r.reasoning.is_none(), "thinking is off: {:?}", r.reasoning);
    assert!(r.finish_reason.is_some());
    assert!(r.usage.prompt_tokens > 0 && r.usage.completion_tokens > 0, "{:?}", r.usage);
    let t = r.timings.expect("llama.cpp timings");
    assert!(t.predicted_per_second > 0.0, "{t:?}");

    // Thinking on: the thinking text arrives separately, as reasoning.
    let think = ChatOptions { thinking: Some(true), ..quick(48) };
    let r = client.chat(&[ChatMessage::user("Is 17 prime?")], &think).await.expect("chat with thinking");
    assert!(r.reasoning.as_deref().is_some_and(|t| !t.trim().is_empty()), "expected reasoning, got {r:?}");
    assert!(!r.content.contains("<think>"), "thinking leaked into content: {:?}", r.content);
    let mut reasoning_deltas = 0;
    let mut on_think = |d: Delta| reasoning_deltas += matches!(d, Delta::Reasoning(_)) as usize;
    let s = client.chat_stream(&[ChatMessage::user("Is 17 prime?")], &think, &mut on_think).await.expect("stream with thinking");
    assert!(reasoning_deltas > 0 && s.reasoning.is_some(), "expected streamed reasoning, got {s:?}");

    // Streaming: several deltas that add up to the returned content.
    let msgs = [ChatMessage::user("Count from 1 to 10, separated by spaces. Output only the numbers.")];
    let mut deltas = Vec::new();
    let mut on_delta = |d: Delta| deltas.push(d);
    let s = client.chat_stream(&msgs, &quick(48), &mut on_delta).await.expect("stream");
    let streamed: String = deltas.iter().filter_map(|d| if let Delta::Content(c) = d { Some(c.as_str()) } else { None }).collect();
    assert!(deltas.len() >= 3, "expected several deltas, got {deltas:?}");
    assert_eq!(streamed, s.content);
    assert!(s.content.contains('5'), "content: {:?}", s.content);
    assert!(s.finish_reason.is_some());
    assert!(s.timings.is_some_and(|t| t.predicted_per_second > 0.0), "{:?}", s.timings);
    assert!(s.usage.completion_tokens > 0, "{:?}", s.usage);

    // Schema-forced JSON.
    let schema = json!({
        "type": "object",
        "properties": {"sentiment": {"type": "string", "enum": ["positive", "negative", "neutral"]}},
        "required": ["sentiment"],
        "additionalProperties": false
    });
    let msgs = [
        ChatMessage::system("Classify the sentiment of the user's message."),
        ChatMessage::user("I absolutely love this product, it works perfectly!"),
    ];
    let v = client.chat_json(&msgs, &schema, &quick(32)).await.expect("chat_json");
    let sentiment = v["sentiment"].as_str().unwrap_or_else(|| panic!("no sentiment in {v}"));
    assert!(["positive", "negative", "neutral"].contains(&sentiment), "{v}");
    assert_eq!(v.as_object().unwrap().len(), 1, "{v}");

    // Two requests at once (two slots).
    let a_msgs = [ChatMessage::user("Name one primary color. One word.")];
    let b_msgs = [ChatMessage::user("Name one planet. One word.")];
    let opts = quick(12);
    let (a, b) = tokio::join!(client.chat(&a_msgs, &opts), client.chat(&b_msgs, &opts));
    let (a, b) = (a.expect("first concurrent chat"), b.expect("second concurrent chat"));
    assert!(!a.content.trim().is_empty() && !b.content.trim().is_empty(), "{a:?} {b:?}");

    // A rejected request becomes an error quoting the server's reply.
    let bad = ChatOptions { grammar: Some("this is not a grammar".into()), ..quick(4) };
    let err = client.chat(&[ChatMessage::user("hi")], &bad).await.expect_err("invalid grammar is rejected");
    assert!(format!("{err:#}").contains("llama-server returned"), "{err:#}");

    server.stop().await.expect("stop");
    assert!(gone(pid), "pid {pid} still exists after stop");
    assert!(!client.health().await);
}

#[tokio::test]
async fn live_manager_reuses_and_restarts() {
    let Some((bin, model)) = live_setup() else { return };
    let _guard = LIVE.lock().await;
    let logs = tempfile::tempdir().unwrap();
    let mgr = EngineManager::new(bin, logs.path().to_path_buf());
    assert_eq!(mgr.current_spec(EngineRole::Main).await, None);

    let first = mgr.ensure(EngineRole::Main, dev_spec(model.clone(), 4096)).await.expect("first ensure");
    let same = mgr.ensure(EngineRole::Main, dev_spec(model.clone(), 4096)).await.expect("same spec");
    assert_eq!(first.base_url(), same.base_url(), "same spec reuses the server");
    let smaller = mgr.ensure(EngineRole::Main, dev_spec(model.clone(), 2048)).await.expect("smaller spec");
    assert_eq!(first.base_url(), smaller.base_url(), "a smaller need is satisfied by the running server");

    let bigger = mgr.ensure(EngineRole::Main, dev_spec(model.clone(), 8192)).await.expect("bigger spec");
    assert_ne!(first.base_url(), bigger.base_url(), "more context restarts on a new port");
    assert!(!first.health().await, "old server is gone");
    assert!(bigger.health().await);
    assert_eq!(mgr.current_spec(EngineRole::Main).await.map(|s| s.ctx_per_slot), Some(8192));
    let r = bigger.chat(&[ChatMessage::user("Say hi.")], &quick(8)).await.expect("chat on restarted server");
    assert!(!r.content.trim().is_empty());
    assert!(logs.path().join("llama-main.log").is_file());

    // Concurrent ensure calls for a new spec start exactly one server.
    let (x, y) = tokio::join!(
        mgr.ensure(EngineRole::Main, dev_spec(model.clone(), 6144)),
        mgr.ensure(EngineRole::Main, dev_spec(model.clone(), 6144)),
    );
    let (x, y) = (x.expect("concurrent ensure x"), y.expect("concurrent ensure y"));
    assert_eq!(x.base_url(), y.base_url());

    mgr.stop(EngineRole::Main).await.expect("stop main");
    assert_eq!(mgr.current_spec(EngineRole::Main).await, None);
    assert!(!x.health().await);
    mgr.stop(EngineRole::Helper).await.expect("stopping a role with no server is fine");

    let again = mgr.ensure(EngineRole::Main, dev_spec(model, 4096)).await.expect("start after stop");
    mgr.shutdown().await.expect("shutdown");
    assert!(!again.health().await);
    assert_eq!(mgr.current_spec(EngineRole::Main).await, None);
}

#[tokio::test]
async fn live_bad_model_fails_fast() {
    let Some((bin, _)) = live_setup() else { return };
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("broken.gguf");
    std::fs::write(&fake, b"this is not a gguf file").unwrap();
    let t0 = std::time::Instant::now();
    let err = LlamaServer::start(&bin, dev_spec(fake, 1024), &dir.path().join("l.log"), Duration::from_secs(60))
        .await
        .err()
        .expect("a broken model must not start");
    assert!(t0.elapsed() < Duration::from_secs(30), "took {:?}", t0.elapsed());
    assert!(format!("{err:#}").contains("exited"), "{err:#}");
}

#[tokio::test]
async fn live_server_refuses_requests_without_its_launch_key() {
    let Some((bin, model)) = live_setup() else { return };
    let _guard = LIVE.lock().await;
    let logs = tempfile::tempdir().unwrap();
    let spec = EngineSpec { slots: 1, ..dev_spec(model, 1024) };
    let server = LlamaServer::start(&bin, spec, &logs.path().join("llama-main.log"), Duration::from_secs(120))
        .await
        .expect("server starts");
    let msgs = [ChatMessage::user("Say hi.")];

    // Any other local process or user: /health is open, the rest is not.
    let stranger = ChatClient::new(&server.base_url);
    assert!(stranger.health().await, "/health stays open");
    let err = stranger.chat(&msgs, &quick(4)).await.expect_err("no key, no answer");
    assert!(format!("{err:#}").contains("401"), "{err:#}");
    let guess = ChatClient::new(&server.base_url).with_api_key("guess");
    assert!(format!("{:#}", guess.chat(&msgs, &quick(4)).await.unwrap_err()).contains("401"));

    server.client().chat(&msgs, &quick(4)).await.expect("the launch key works");
    server.stop().await.unwrap();
}
