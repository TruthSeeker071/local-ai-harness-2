//! Version 2 live tests of the X-ray's engine side against a real llama-server
//! and the dev model (Qwen 3.5 2B): per-token confidence, the tokenizer, the
//! rendered chat template, raw continuation and the sampling dials. Each test
//! skips with a note when the server or the model is missing. Set
//! `LAH_LLAMA_SERVER` to test another llama-server build.
//!
//! `live_logprob_overhead` is ignored by default; it measures how much asking
//! for per-token confidence slows decoding:
//! `cargo test -p harness-core --test engine_v2_xray -- --ignored --nocapture`.

use std::path::PathBuf;
use std::time::Duration;

use harness_core::engine::sampling::{SamplingParams, TokenInfo};
use harness_core::engine::{ChatMessage, ChatOptions, Delta, EngineSpec, LlamaServer, find_llama_server};

static LIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// llama-server binary and dev model, or None (with a printed note) when missing.
fn live_setup() -> Option<(PathBuf, PathBuf)> {
    let Some(bin) = find_llama_server() else {
        eprintln!("note: llama-server not found, skipping live X-ray test");
        return None;
    };
    let model = std::env::var_os("LAH_DEV_MODEL").map(PathBuf::from).unwrap_or_else(|| {
        harness_core::paths::v1_models_folder().unwrap_or_else(harness_core::paths::models_dir).join("qwen3.5-2b").join("Qwen3.5-2B-Q4_K_M.gguf")
    });
    if !model.is_file() {
        eprintln!("note: dev model {} not found, skipping live X-ray test", model.display());
        return None;
    }
    Some((bin, model))
}

/// Starts a one-slot server on the dev model. Keep the returned tempdir alive
/// with the server (it holds the log).
async fn start() -> Option<(LlamaServer, tempfile::TempDir)> {
    let (bin, model) = live_setup()?;
    let logs = tempfile::tempdir().unwrap();
    let spec = EngineSpec { model_path: model, mmproj_path: None, ctx_per_slot: 4096, slots: 1, gpu_layers: -1, extra_args: vec![] };
    let server = LlamaServer::start(&bin, spec, &logs.path().join("llama-xray.log"), Duration::from_secs(120))
        .await
        .expect("server starts");
    eprintln!("note: testing {}", bin.display());
    Some((server, logs))
}

fn greedy(max_tokens: u32, thinking: bool) -> ChatOptions {
    ChatOptions { max_tokens: Some(max_tokens), temperature: Some(0.0), thinking: Some(thinking), ..Default::default() }
}

fn joined(tokens: &[TokenInfo]) -> String {
    tokens.iter().map(|t| t.text.as_str()).collect()
}

fn check_confidence(tokens: &[TokenInfo], want_alts: usize) {
    for t in tokens {
        assert!(t.prob > 0.0 && t.prob <= 1.0, "probability out of range: {t:?}");
        assert!((t.prob - t.logprob.exp()).abs() < 1e-5, "prob is exp(logprob): {t:?}");
        assert!(!t.text.is_empty(), "no empty tokens: {tokens:?}");
        assert_eq!(t.alternatives.len(), want_alts, "{t:?}");
        assert!(t.alternatives.windows(2).all(|w| w[0].prob >= w[1].prob), "best first: {t:?}");
    }
}

#[tokio::test]
async fn live_chat_reports_word_by_word_confidence() {
    let _guard = LIVE.lock().await;
    let Some((server, _logs)) = start().await else { return };
    let client = server.client();
    let msgs = [ChatMessage::user("What is the capital of France? Answer in one short sentence.")];

    // Plain chat, thinking off.
    let opts = ChatOptions { top_logprobs: Some(3), ..greedy(40, false) };
    let r = client.chat(&msgs, &opts).await.expect("chat");
    assert!(r.content.contains("Paris"), "content: {:?}", r.content);
    assert!(!r.tokens.is_empty());
    assert_eq!(joined(&r.tokens), r.content, "tokens spell the answer");
    check_confidence(&r.tokens, 3);
    let paris = r.tokens.iter().find(|t| t.text.contains("Paris")).expect("a Paris token");
    assert!(paris.prob > 0.5, "the model is sure of Paris: {paris:?}");
    assert_eq!(paris.alternatives[0].text, paris.text, "at temperature 0 the chosen word is the top one: {paris:?}");
    eprintln!("chat tokens: {:?}", r.tokens.iter().map(|t| (t.text.as_str(), t.prob)).collect::<Vec<_>>());

    // Streaming, thinking off: tokens arrive with the text and match it.
    let mut streamed = Vec::new();
    let mut content = String::new();
    let mut on_delta = |d: Delta| {
        if let Delta::Content(c) = d {
            content.push_str(&c)
        }
    };
    let mut on_token = |t: TokenInfo| streamed.push(t);
    let s = client.chat_stream_tokens(&msgs, &opts, &mut on_delta, &mut on_token).await.expect("stream");
    assert_eq!(content, s.content);
    assert_eq!(s.content, r.content, "same greedy answer streamed or not");
    assert_eq!(streamed, s.tokens, "on_token saw every token");
    assert_eq!(joined(&s.tokens), s.content, "streamed tokens spell the answer");
    check_confidence(&s.tokens, 3);

    // `chat_stream` fills tokens too.
    let s2 = client.chat_stream(&msgs, &opts, &mut |_| {}).await.expect("chat_stream");
    assert_eq!(joined(&s2.tokens), s2.content);

    // Thinking on: tokens cover the visible answer only, streamed or not.
    let think = ChatOptions { top_logprobs: Some(2), ..greedy(400, true) };
    let q = [ChatMessage::user("What is 12 times 3? Reply with just the number.")];
    let r = client.chat(&q, &think).await.expect("chat with thinking");
    assert!(r.reasoning.is_some(), "thinking was on: {r:?}");
    if r.finish_reason.as_deref() == Some("stop") {
        assert!(r.content.contains("36"), "content: {:?}", r.content);
        assert_eq!(joined(&r.tokens), r.content, "only the answer's tokens: {:?}", r.tokens);
        check_confidence(&r.tokens, 2);
    } else {
        eprintln!("note: thinking ran out of room ({:?}), answer checks skipped", r.finish_reason);
    }
    let mut thinking_seen = false;
    let mut on_delta = |d: Delta| thinking_seen |= matches!(d, Delta::Reasoning(_));
    let s = client.chat_stream_tokens(&q, &think, &mut on_delta, &mut |_| {}).await.expect("stream with thinking");
    assert!(thinking_seen);
    assert_eq!(joined(&s.tokens), s.content, "streamed: only the answer's tokens: {:?}", s.tokens);
    if r.finish_reason.as_deref() == Some("stop") {
        assert_eq!(s.content, r.content);
    }

    // Some(0): the chosen token's confidence, no alternatives.
    let opts0 = ChatOptions { top_logprobs: Some(0), ..greedy(16, false) };
    let r0 = client.chat(&msgs, &opts0).await.expect("chat top_logprobs 0");
    assert!(!r0.tokens.is_empty());
    check_confidence(&r0.tokens, 0);

    // Not asked: no tokens.
    let plain = client.chat(&msgs, &greedy(8, false)).await.expect("plain chat");
    assert!(plain.tokens.is_empty());

    // chat_json still works with logprobs and dials set.
    let schema = serde_json::json!({"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]});
    let js = ChatOptions { top_logprobs: Some(2), sampling: SamplingParams { top_k: Some(1), ..Default::default() }, ..greedy(40, false) };
    let v = client.chat_json(&[ChatMessage::user("Capital of France as JSON {\"city\": ...}")], &schema, &js).await.expect("chat_json");
    assert!(v["city"].as_str().is_some_and(|c| c.contains("Paris")), "{v}");

    server.stop().await.expect("stop");
}

#[tokio::test]
async fn live_tokenize_template_and_branch() {
    let _guard = LIVE.lock().await;
    let Some((server, _logs)) = start().await else { return };
    let client = server.client();

    // Tokenizer pieces join back to the text, split characters included.
    for text in ["Unbelievably, the cat sat.", "naïve 🧬 鳄鱼 café", "<|im_start|>user"] {
        let pieces = client.tokenize(text).await.expect("tokenize");
        assert!(!pieces.is_empty());
        let back: String = pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(back, text, "pieces: {pieces:?}");
        eprintln!("tokenize {text:?}: {:?}", pieces.iter().map(|p| p.text.as_str()).collect::<Vec<_>>());
    }
    let pieces = client.tokenize("Unbelievably").await.unwrap();
    assert!(pieces.len() >= 2, "a long word is several pieces: {pieces:?}");

    // The rendered template has the chat markers and opens the answer.
    let msgs = [ChatMessage::system("Be brief."), ChatMessage::user("Name a fruit.")];
    let prompt = client.apply_template(&msgs, Some(false)).await.expect("apply_template");
    assert!(prompt.contains("<|im_start|>system\nBe brief."), "{prompt:?}");
    assert!(prompt.contains("<|im_start|>user\nName a fruit."), "{prompt:?}");
    assert!(prompt.contains("<|im_start|>assistant"), "{prompt:?}");
    let thinking = client.apply_template(&msgs, Some(true)).await.expect("apply_template thinking");
    assert_ne!(prompt, thinking, "thinking changes the rendered prompt");

    // Branch: continue an answer from a chosen prefix.
    let dials = SamplingParams { temperature: Some(0.0), max_tokens: Some(24), ..Default::default() };
    let mut streamed = Vec::new();
    let full = format!("{prompt}My favorite fruit is the");
    let raw = client.complete_raw(&full, &dials, Some(3), &mut |t| streamed.push(t)).await.expect("complete_raw");
    eprintln!("branch: {:?} ({:?} tokens/s)", raw.text, raw.decode_tps);
    assert!(!raw.text.trim().is_empty(), "a continuation: {raw:?}");
    assert!(raw.text.starts_with(' ') || raw.text.starts_with('*'), "continues the sentence: {:?}", raw.text);
    assert!(!raw.text.contains("<|im_start|>"), "{:?}", raw.text);
    assert_eq!(joined(&raw.tokens), raw.text, "tokens spell the continuation");
    assert_eq!(streamed, raw.tokens);
    check_confidence(&raw.tokens, 3);
    assert!(raw.prompt_tokens > 10, "{raw:?}");
    assert!(raw.completion_tokens >= raw.tokens.len() as u32, "{raw:?}");
    assert!(raw.decode_tps.is_some_and(|t| t > 0.0), "{raw:?}");

    server.stop().await.expect("stop");
}

#[tokio::test]
async fn live_sampling_dials_take_effect() {
    let _guard = LIVE.lock().await;
    let Some((server, _logs)) = start().await else { return };
    let client = server.client();
    let msgs = [ChatMessage::user("Write one sentence about the sea.")];
    let base = ChatOptions { max_tokens: Some(40), thinking: Some(false), ..Default::default() };

    // A fixed seed at temperature 1 gives the same answer twice.
    let seeded = ChatOptions {
        sampling: SamplingParams { temperature: Some(1.0), seed: Some(1234), ..Default::default() },
        ..base.clone()
    };
    let a = client.chat(&msgs, &seeded).await.expect("seeded chat");
    let b = client.chat(&msgs, &seeded).await.expect("seeded chat again");
    assert!(!a.content.is_empty());
    assert_eq!(a.content, b.content, "same seed, same answer");

    // A top-k of 1 at temperature 1 is the greedy answer.
    let greedy = client.chat(&msgs, &ChatOptions { temperature: Some(0.0), ..base.clone() }).await.expect("greedy");
    let top1 = ChatOptions {
        sampling: SamplingParams { temperature: Some(1.0), top_k: Some(1), seed: Some(99), ..Default::default() },
        ..base.clone()
    };
    let k1 = client.chat(&msgs, &top1).await.expect("top_k 1");
    assert_eq!(k1.content, greedy.content, "top_k 1 is greedy");

    // The dials' length limit wins over the plain one.
    let short = ChatOptions { sampling: SamplingParams { max_tokens: Some(3), ..Default::default() }, ..base.clone() };
    let s = client.chat(&msgs, &short).await.expect("short");
    assert_eq!(s.usage.completion_tokens, 3, "{s:?}");
    assert_eq!(s.finish_reason.as_deref(), Some("length"));

    // The same dials work on raw continuation.
    let prompt = client.apply_template(&msgs, Some(false)).await.unwrap();
    let dials = SamplingParams { temperature: Some(1.0), seed: Some(7), max_tokens: Some(16), ..Default::default() };
    let x = client.complete_raw(&prompt, &dials, None, &mut |_| {}).await.unwrap();
    let y = client.complete_raw(&prompt, &dials, None, &mut |_| {}).await.unwrap();
    assert_eq!(x.text, y.text, "same seed, same continuation");
    assert!(x.tokens.is_empty(), "no confidence asked");

    server.stop().await.expect("stop");
}

/// Decode speed with and without per-token confidence (median of runs).
#[tokio::test]
#[ignore = "measurement; run with --ignored --nocapture"]
async fn live_logprob_overhead() {
    let _guard = LIVE.lock().await;
    let Some((server, _logs)) = start().await else { return };
    let client = server.client();
    let msgs = [ChatMessage::user("Write a long story about a lighthouse keeper. Keep going.")];
    let runs = 7;
    // Warm up.
    client.chat(&msgs, &greedy(32, false)).await.unwrap();
    let setups = [
        ("off", None, false),
        ("top 1", Some(0), false),
        ("top 5", Some(5), false),
        ("top 20", Some(20), false),
        ("off, streamed", None, true),
        ("top 5, streamed", Some(5), true),
    ];
    // Runs are interleaved across setups so slow drift (heat, background
    // work) does not favor one setup.
    let mut speeds = vec![Vec::new(); setups.len()];
    for _ in 0..runs {
        for (i, (_, top, stream)) in setups.iter().enumerate() {
            let opts = ChatOptions { top_logprobs: *top, ..greedy(256, false) };
            let r = if *stream {
                client.chat_stream(&msgs, &opts, &mut |_| {}).await.unwrap()
            } else {
                client.chat(&msgs, &opts).await.unwrap()
            };
            speeds[i].push(r.timings.unwrap().predicted_per_second);
        }
    }
    let mut report = Vec::new();
    for ((label, _, _), mut s) in setups.into_iter().zip(speeds) {
        s.sort_by(f32::total_cmp);
        report.push((label, s[runs / 2]));
    }
    let base = report[0].1;
    for (label, tps) in &report {
        eprintln!("{label:>16}: {tps:6.1} tokens/s ({:+.1}% vs off)", (tps / base - 1.0) * 100.0);
    }
    server.stop().await.expect("stop");
}
