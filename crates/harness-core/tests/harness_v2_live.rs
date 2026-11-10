//! Version 2 facade with the real engine and the dev model (qwen3.5-2b)
//! symlinked into a temp data dir: a respond with every X-ray step, a prompt
//! X-ray whose parts add up, tokens with probabilities, an assistant whose
//! memory and examples are visibly included and change the answer, branching
//! from a chosen word, and the tokenizer. Skips (with a note) when llama-server
//! or the dev model is missing. One engine at a time.

mod harness_support;

use harness_core::agents::permission::DenyAll;
use harness_core::controls::Controls;
use harness_core::harness::{BranchRequest, Harness, HarnessConfig, HarnessEvent, RespondRequest, RouterChoice};
use harness_core::trace::{PromptPartKind, StepKind};
use harness_support::{config, data_dir, llama_server, Recorder, DEV_MODEL_ID};
use serde_json::json;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

static LIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn live() -> Option<(tempfile::TempDir, HarnessConfig)> {
    llama_server()?;
    let dir = data_dir(true)?;
    let mut cfg = config(&dir, None);
    cfg.router = RouterChoice::Off;
    Some((dir, cfg))
}

/// An assistant with instructions, a memory note and two examples that teach
/// a visible habit (answers start with "Ahoy!"), greedy so runs repeat.
fn pirate(base: &Controls) -> Controls {
    let mut c = base.clone();
    c.assistants.push(
        serde_json::from_value(json!({
            "id": "pirate",
            "name": "Pirate guide",
            "icon": "",
            "instructions": "You are a cheerful guide. Keep answers to one or two sentences.",
            "examples": [
                {"user": "What is the capital of Italy?", "assistant": "Ahoy! Rome, matey."},
                {"user": "What is the capital of Spain?", "assistant": "Ahoy! Madrid, matey."}
            ],
            "format": "free",
            "sampling": {"temperature": 0.0, "seed": 1},
            "dials": [],
            "use_memory": true
        }))
        .unwrap(),
    );
    c.memory.push(serde_json::from_value(json!({"id": "name", "text": "The user's name is Sam.", "enabled": true})).unwrap());
    c
}

#[tokio::test]
async fn live_respond_xray_with_an_assistant() {
    let _turn = LIVE.lock().await;
    let Some((_dir, cfg)) = live() else { return };
    let h = Harness::open(cfg).await.expect("open");

    // Before the assistant and its memory note exist: a plain answer that knows
    // nothing about the user. (Memory notes apply to every chat once saved, so
    // the baseline comes first.)
    let ask = |text: &str, assistant: Option<&str>| RespondRequest {
        text: text.into(),
        assistant_id: assistant.map(str::to_string),
        ..Default::default()
    };
    let gate = || Arc::new(DenyAll);
    let quiet = || Recorder::default().sink();
    let plain = h.respond(ask("What is the capital of France?", None), gate(), quiet(), CancellationToken::new()).await.unwrap();
    let plain_name = h.respond(ask("What is my name?", None), gate(), quiet(), CancellationToken::new()).await.unwrap();
    h.save_controls(pirate(&h.controls())).expect("valid controls");

    // With it: the examples set the habit, the memory note answers the question.
    let named = h.respond(ask("What is my name?", Some("pirate")), gate(), quiet(), CancellationToken::new()).await.unwrap();
    let rec = Recorder::default();
    let reply = h.respond(ask("What is the capital of France?", Some("pirate")), gate(), rec.sink(), CancellationToken::new()).await.unwrap();
    println!("without the assistant: {} | {}\nwith it: {} | {}", plain.text, plain_name.text, reply.text, named.text);
    assert!(reply.text.trim_start().starts_with("Ahoy"), "the examples are followed: {}", reply.text);
    assert!(!plain.text.trim_start().starts_with("Ahoy"), "{}", plain.text);
    assert!(named.text.contains("Sam"), "the memory note is used: {}", named.text);
    assert!(!plain_name.text.contains("Sam"), "{}", plain_name.text);

    let steps: Vec<StepKind> = rec
        .all()
        .into_iter()
        .filter_map(|e| match e {
            HarnessEvent::Step { step } => Some(step.kind),
            _ => None,
        })
        .collect();
    assert_eq!(steps.len(), 9, "{steps:?}");
    let trace = reply.trace.as_deref().expect("trace");
    for s in &trace.steps {
        println!("{:?}: {}", s.kind, s.summary);
    }

    // What it was told: labeled parts, exact counts that add up, all in the rendered text.
    let p = &trace.prompt;
    assert!(p.exact_tokens);
    let sum: u32 = p.parts.iter().filter(|x| x.included).map(|x| x.tokens).sum();
    assert_eq!(sum, p.used_tokens);
    assert!(trace.engine.prompt_tokens >= p.used_tokens, "the template adds markers around the parts");
    let rendered = p.rendered.as_deref().unwrap();
    for part in p.parts.iter().filter(|x| x.included) {
        assert!(part.tokens > 0, "{}", part.label);
        assert!(rendered.contains(part.text.trim()), "{} is in the rendered prompt", part.label);
        println!("  {:<28} {:>4} tokens", part.label, part.tokens);
    }
    assert!(p.parts.iter().any(|x| x.kind == PromptPartKind::Assistant && x.label == "Assistant: Pirate guide"));
    assert!(p.parts.iter().any(|x| x.kind == PromptPartKind::Memory && x.text.contains("Sam")));
    assert_eq!(p.parts.iter().filter(|x| x.kind == PromptPartKind::Example).count(), 4);

    // Word by word: real probabilities and alternatives.
    let tokens = &trace.tokens.as_ref().expect("token X-ray").tokens;
    assert!(!tokens.is_empty());
    let joined: String = tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(joined, reply.text, "the tokens spell the answer");
    assert!(tokens.iter().all(|t| t.prob > 0.0 && t.prob <= 1.0));
    assert!(tokens.iter().any(|t| !t.alternatives.is_empty()));
    let live_tokens = rec.all().into_iter().filter(|e| matches!(e, HarnessEvent::Token { .. })).count();
    assert_eq!(live_tokens, tokens.len());
    h.shutdown().await;
}

#[tokio::test]
async fn live_branch_and_tokenize() {
    let _turn = LIVE.lock().await;
    let Some((_dir, cfg)) = live() else { return };
    let h = Harness::open(cfg).await.expect("open");
    let mut c = h.controls();
    c.generation.temperature = Some(0.0);
    h.save_controls(c).expect("valid");

    let request = RespondRequest { text: "What is your favorite fruit? Answer in one sentence.".into(), ..Default::default() };
    let first = h.respond(request.clone(), Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.unwrap();
    let rec = Recorder::default();
    let breq = BranchRequest {
        request,
        answer_prefix: "My favorite fruit is the".into(),
        model_id: first.model_id.clone(),
        sampling: None,
    };
    let reply = h.branch(breq, rec.sink(), CancellationToken::new()).await.expect("branch");
    println!("original: {}\nbranch: {}", first.text, reply.text);
    assert!(reply.text.starts_with("My favorite fruit is the "), "{}", reply.text);
    assert!(reply.text.len() > "My favorite fruit is the".len() + 2);
    assert_eq!(rec.text(), reply.text);
    let trace = reply.trace.unwrap();
    assert_eq!(trace.steps.len(), 9);
    assert!(trace.step(StepKind::Engine).unwrap().title.contains("Reused"), "same model, same settings");
    let tokens = trace.tokens.unwrap().tokens;
    assert!(!tokens.is_empty() && tokens[0].prob > 0.0);

    let pieces = h.tokenize(Some(DEV_MODEL_ID), "Unbelievably").await.expect("tokenize");
    let texts: Vec<&str> = pieces.iter().map(|p| p.text.as_str()).collect();
    println!("tokens: {texts:?}");
    assert_eq!(texts.concat(), "Unbelievably");
    let words = h.next_words(None, "The capital of France is", 5).await.expect("next words");
    println!("next words: {words:?}");
    assert!(words.iter().any(|w| w.text.contains("Paris")), "{words:?}");
    h.shutdown().await;
}
