//! Version 2 facade against a fake llama-server (a small Python script, no
//! model needed): `respond` emits every X-ray step live and a full trace; the
//! prompt X-ray shows the assistant, its memory and examples, with exact token
//! counts that add up; per-token confidence arrives as `Token` events; answer
//! style reaches the engine; `branch` continues from an answer prefix; tokenize
//! and next words; controls save, undo, reset, export and import; what-if
//! previews. Skips (with a note) when python3 is missing.

mod harness_support;

use harness_core::agents::permission::DenyAll;
use harness_core::controls::Controls;
use harness_core::engine::sampling::SamplingParams;
use harness_core::harness::{BranchRequest, Harness, HarnessConfig, HarnessEvent, Overrides, RespondRequest, RouterChoice};
use harness_core::picker::UserRequest;
use harness_core::trace::{PromptPartKind, StepKind, Trace};
use harness_support::{config, data_dir, Recorder, DEV_MODEL_ID};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

/// One fake engine at a time (each harness starts its own server).
static FAKE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const STEPS: [StepKind; 9] = [
    StepKind::Machine,
    StepKind::Task,
    StepKind::Choose,
    StepKind::Memory,
    StepKind::Team,
    StepKind::Prompt,
    StepKind::Engine,
    StepKind::Generate,
    StepKind::Learn,
];

/// JSON numbers sent as f32 are not exactly the decimal typed.
fn assert_close(v: &Value, want: f64, why: &str) {
    let got = v.as_f64().unwrap_or_else(|| panic!("{why}: not a number: {v}"));
    assert!((got - want).abs() < 1e-4, "{why}: {got} != {want}");
}

fn python_available() -> bool {
    std::process::Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success())
}

/// A sparse stand-in for one catalog file (counts as installed, uses no disk).
fn fake_install(dir: &Path, model_id: &str, quant: &str) {
    let catalog = harness_core::catalog::Catalog::embedded();
    let entry = catalog.get(model_id).unwrap();
    let file = entry.file(quant).unwrap();
    let path = dir.join("models").join(model_id).join(&file.hf_file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::File::create(&path).unwrap().set_len(file.size_bytes).unwrap();
}

struct Fake {
    dir: TempDir,
    record: TempDir,
    cfg: HarnessConfig,
}

impl Fake {
    fn requests(&self, path: &str) -> Vec<Value> {
        let text = std::fs::read_to_string(self.record.path().join("requests.jsonl")).unwrap_or_default();
        text.lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|v| v["path"] == path)
            .map(|v| v["body"].clone())
            .collect()
    }

    fn args(&self) -> String {
        std::fs::read_to_string(self.record.path().join("args.txt")).unwrap_or_default()
    }
}

/// A temp data dir with a stand-in 2B and a fake llama-server; rules only.
fn fake() -> Option<Fake> {
    // The stand-in below is a shell script: Windows cannot start it, even with python3 present.
    if !cfg!(unix) {
        eprintln!("note: the fake llama-server is a shell script, skipping on this system");
        return None;
    }
    if !python_available() {
        eprintln!("note: python3 not found, skipping");
        return None;
    }
    let dir = data_dir(false).unwrap();
    fake_install(dir.path(), DEV_MODEL_ID, "Q4_K_M");
    let record = tempfile::tempdir().unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_llama_server.py");
    let script = dir.path().join("fake-llama-server");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nexec python3 -I '{}' --record '{}' \"$@\"\n", fixture.display(), record.path().display()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut cfg = config(&dir, Some("mac-16gb"));
    cfg.router = RouterChoice::Off;
    cfg.llama_server = Some(script);
    Some(Fake { dir, record, cfg })
}

fn tutor_controls(base: &Controls) -> Controls {
    let mut c = base.clone();
    c.assistants.push(
        serde_json::from_value(json!({
            "id": "tutor",
            "name": "Friendly tutor",
            "icon": "",
            "instructions": "You are a patient tutor. Explain like I am twelve.",
            "examples": [
                {"user": "What is rain?", "assistant": "Rain is water falling from clouds."},
                {"user": "What is wind?", "assistant": "Wind is air on the move."}
            ],
            "format": "short",
            "sampling": {"temperature": 0.3},
            "dials": [],
            "use_memory": true
        }))
        .unwrap(),
    );
    c.memory.push(serde_json::from_value(json!({"id": "m1", "text": "My name is Sam.", "enabled": true})).unwrap());
    c.memory.push(serde_json::from_value(json!({"id": "m2", "text": "I live in Oslo.", "enabled": false})).unwrap());
    c.default_assistant = Some("tutor".to_string());
    c
}

fn steps(rec: &Recorder) -> Vec<StepKind> {
    rec.all()
        .into_iter()
        .filter_map(|e| match e {
            HarnessEvent::Step { step } => Some(step.kind),
            _ => None,
        })
        .collect()
}

fn trace_event(rec: &Recorder) -> Trace {
    rec.all()
        .into_iter()
        .find_map(|e| match e {
            HarnessEvent::Trace { trace } => Some(*trace),
            _ => None,
        })
        .expect("a Trace event")
}

#[tokio::test]
async fn respond_shows_every_step_the_prompt_parts_and_word_confidence() {
    let _turn = FAKE.lock().await;
    let Some(f) = fake() else { return };
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    let changes = h.save_controls(tutor_controls(&h.controls())).expect("valid controls");
    assert!(changes.iter().any(|c| c.what.contains("Friendly tutor")), "{changes:?}");

    let rec = Recorder::default();
    let req = RespondRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() };
    let reply = h.respond(req, Arc::new(DenyAll), rec.sink(), CancellationToken::new()).await.expect("answer");
    assert_eq!(reply.text, "Hello, world!");
    assert_eq!(steps(&rec), STEPS, "every step, live, in order");

    // The trace comes just before Done, and in the reply.
    let kinds = rec.kinds();
    let n = kinds.len();
    assert_eq!(&kinds[n - 2..], ["trace", "done"], "{kinds:?}");
    let trace = trace_event(&rec);
    assert_eq!(reply.trace.as_deref(), Some(&trace));
    assert_eq!(trace.assistant.as_deref(), Some("Friendly tutor"));
    for s in &trace.steps {
        assert!(!s.summary.is_empty() && !s.summary.contains('\u{2014}'), "{s:?}");
    }

    // What it was told: labeled parts, exact counts that add up.
    let p = &trace.prompt;
    assert!(p.exact_tokens, "counted by the engine's tokenizer");
    let sum: u32 = p.parts.iter().filter(|x| x.included).map(|x| x.tokens).sum();
    assert_eq!(sum, p.used_tokens);
    let rendered = p.rendered.as_deref().expect("rendered template");
    let label = |kind| p.parts.iter().filter(move |x| x.kind == kind);
    assert_eq!(label(PromptPartKind::Assistant).next().unwrap().label, "Assistant: Friendly tutor");
    assert_eq!(label(PromptPartKind::Example).count(), 4, "2 examples, question and answer each");
    assert!(label(PromptPartKind::Format).next().is_some());
    let notes: Vec<_> = label(PromptPartKind::Memory).collect();
    assert!(notes[0].included && notes[0].text.contains("Sam"));
    assert!(!notes[1].included && notes[1].note.contains("Turned off"));
    for part in p.parts.iter().filter(|x| x.included) {
        assert!(rendered.contains(part.text.trim()), "{} is in the rendered prompt", part.label);
        assert_eq!(part.tokens as usize, part.text.split_whitespace().count().max(1), "{}", part.label);
    }
    assert!(!rendered.contains("Oslo"), "a note that is off is not sent");

    // Word by word: live Token events and the same tokens in the trace.
    let tokens: Vec<_> = rec
        .all()
        .into_iter()
        .filter_map(|e| match e {
            HarnessEvent::Token { token } => Some(token),
            _ => None,
        })
        .collect();
    assert_eq!(tokens.len(), 4);
    let x = trace.tokens.as_ref().expect("token X-ray");
    assert_eq!(x.tokens, tokens);
    assert_eq!(x.top_n, 5);
    assert!((tokens[0].prob - 0.9).abs() < 0.01 && tokens[0].alternatives.len() == 3, "{:?}", tokens[0]);

    // The engine got the answer style and the confidence request.
    let chat = f.requests("/v1/chat/completions");
    let body = chat.last().expect("a chat request");
    assert_close(&body["temperature"], 0.3, "the assistant's creativity");
    assert_eq!(body["logprobs"], json!(true));
    assert_eq!(body["top_logprobs"], json!(5));
    let msgs = body["messages"].as_array().unwrap();
    assert_eq!(msgs[1]["content"], "What is rain?");
    assert_eq!(msgs[2]["role"], "assistant");
    assert!(msgs[0]["content"].as_str().unwrap().contains("My name is Sam."));
    let engine = trace.step(StepKind::Engine).unwrap();
    assert!(engine.title.contains("Loaded"), "{engine:?}");
    assert_eq!(trace.engine.sampling.temperature, Some(0.3));
    let generate = trace.step(StepKind::Generate).unwrap();
    assert!(generate.summary.contains("90%"), "{}", generate.summary);
    let choose = trace.step(StepKind::Choose).unwrap();
    assert!(choose.summary.contains("Qwen 3.5 2B"), "{}", choose.summary);
    assert!(trace.scoreboard.rows[0].chosen && trace.scoreboard.rows[0].model_id == DEV_MODEL_ID);

    // A second message reuses the engine.
    let rec2 = Recorder::default();
    let req = RespondRequest { text: "and a name for a dog?".into(), ..Default::default() };
    let reply = h.respond(req, Arc::new(DenyAll), rec2.sink(), CancellationToken::new()).await.expect("answer");
    let engine = reply.trace.as_ref().unwrap().step(StepKind::Engine).unwrap().clone();
    assert!(engine.title.contains("Reused"), "{engine:?}");
    h.shutdown().await;
}

#[tokio::test]
async fn overrides_reach_the_engine_and_a_missing_model_is_an_error() {
    let _turn = FAKE.lock().await;
    let Some(f) = fake() else { return };
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    let mut c = h.controls();
    c.generation.temperature = Some(0.9);
    c.generation.seed = Some(7);
    c.xray_words = false;
    h.save_controls(c).expect("valid");

    let over = Overrides {
        sampling: Some(SamplingParams { temperature: Some(1.1), top_k: Some(20), ..Default::default() }),
        dials: Some(vec![serde_json::from_value(json!({"dial_id": "nope", "strength": 1.0})).unwrap()]),
        ..Default::default()
    };
    let rec = Recorder::default();
    let req = RespondRequest { text: "hello there".into(), overrides: Some(over), ..Default::default() };
    let reply = h.respond(req, Arc::new(DenyAll), rec.sink(), CancellationToken::new()).await.expect("answer");
    let body = f.requests("/v1/chat/completions").pop().unwrap();
    assert_close(&body["temperature"], 1.1, "this message's setting wins");
    assert_eq!(body["top_k"], json!(20));
    assert_eq!(body["seed"], json!(7), "the saved setting stays underneath");
    assert!(body.get("logprobs").is_none(), "word-by-word X-ray off");
    let trace = reply.trace.unwrap();
    assert!(trace.tokens.is_none());
    let engine = trace.step(StepKind::Engine).unwrap();
    assert!(engine.details.iter().any(|d| d.value.contains("no longer exists")), "{engine:?}");
    assert!(!f.args().contains("control-vector"), "no dial was applied");

    // A model chosen for one message that is not here: an error, not a silent swap.
    let over = Overrides { model: Some("qwen3.5-9b".into()), ..Default::default() };
    let req = RespondRequest { text: "hello".into(), overrides: Some(over), ..Default::default() };
    let err = h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.unwrap_err();
    assert!(format!("{err:#}").contains("qwen3.5-9b cannot answer"), "{err:#}");
    h.shutdown().await;
}

#[tokio::test]
async fn an_assistant_model_that_is_missing_falls_back_with_a_note() {
    let _turn = FAKE.lock().await;
    let Some(f) = fake() else { return };
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    let mut c = tutor_controls(&h.controls());
    c.assistants[0].model = Some("qwen3.5-9b".into());
    h.save_controls(c).expect("valid");
    let req = RespondRequest { text: "hi".into(), ..Default::default() };
    let reply = h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.expect("answer");
    assert_eq!(reply.model_id, DEV_MODEL_ID);
    let notes = &reply.trace.unwrap().scoreboard.notes;
    assert!(
        notes[0].starts_with("The assistant Friendly tutor is set to use Qwen 3.5 9B, but it was not used because it"),
        "{notes:?}"
    );
    h.shutdown().await;
}

#[tokio::test]
async fn files_read_in_a_chat_carry_over_to_its_next_messages() {
    let _turn = FAKE.lock().await;
    let Some(f) = fake() else { return };
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    let ask = |req: RespondRequest| {
        let h = &h;
        async move { h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.expect("answer") }
    };
    let plain = ask(RespondRequest { text: "hi".into(), ..Default::default() }).await;
    assert!(!plain.files_read, "nothing was read");
    let attached = ask(RespondRequest {
        text: "Summarize this".into(),
        files: vec![harness_core::harness::FileInput { name: "notes.txt".into(), text: "secret plans".into() }],
        ..Default::default()
    })
    .await;
    assert!(attached.files_read, "an attached file counts as read");
    let next = ask(RespondRequest { text: "thanks".into(), files_read_earlier: attached.files_read, ..Default::default() }).await;
    assert!(next.files_read, "it stays read for the rest of the chat");
    h.shutdown().await;
}

#[tokio::test]
async fn branch_continues_from_the_chosen_word() {
    let _turn = FAKE.lock().await;
    let Some(f) = fake() else { return };
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    h.save_controls(tutor_controls(&h.controls())).expect("valid");
    let rec = Recorder::default();
    let breq = BranchRequest {
        request: RespondRequest { text: "What is your favorite fruit?".into(), ..Default::default() },
        answer_prefix: "My favorite fruit is the".into(),
        model_id: DEV_MODEL_ID.into(),
        sampling: None,
    };
    let reply = h.branch(breq, rec.sink(), CancellationToken::new()).await.expect("branch");
    assert_eq!(reply.text, "My favorite fruit is the banana is sweet.");
    assert_eq!(rec.text(), reply.text, "the prefix, then the new words, as deltas");
    assert_eq!(steps(&rec), STEPS);
    let body = f.requests("/completion").pop().expect("a raw completion");
    let prompt = body["prompt"].as_str().unwrap();
    assert!(prompt.starts_with("<|im_start|>system\n"), "{prompt}");
    assert!(prompt.ends_with("<|im_start|>assistant\nMy favorite fruit is the"), "{prompt}");
    assert!(prompt.contains("What is rain?"), "same assistant examples");
    assert_close(&body["temperature"], 0.3, "same answer style");
    assert_eq!(body["n_probs"], json!(5));
    let trace = reply.trace.unwrap();
    let last = trace.prompt.parts.last().unwrap();
    assert!(last.label.starts_with("Answer so far"), "{last:?}");
    assert_eq!(trace.tokens.unwrap().tokens.len(), 4);
    assert_eq!(rec.kinds().last().map(String::as_str), Some("done"));
    h.shutdown().await;
}

#[tokio::test]
async fn tokenize_and_next_words_use_the_engine() {
    let _turn = FAKE.lock().await;
    let Some(f) = fake() else { return };
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    let pieces = h.tokenize(None, "Unbelievably good news").await.expect("tokenize");
    let texts: Vec<_> = pieces.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["Unbelievably", " good", " news"]);
    let words = h.next_words(Some(DEV_MODEL_ID), "My favorite fruit is the", 3).await.expect("next words");
    assert_eq!(words.len(), 3);
    assert!(words[0].prob > words[1].prob && words[1].prob > words[2].prob, "{words:?}");
    let body = f.requests("/completion").pop().unwrap();
    assert!(body["prompt"].as_str().unwrap().ends_with("My favorite fruit is the"));
    assert_eq!(body["n_predict"], json!(1));
    h.shutdown().await;
}

#[tokio::test]
async fn controls_save_undo_reset_export_and_import() {
    let Some(f) = fake() else { return };
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    let mut c = h.controls();
    c.generation.temperature = Some(1.1);
    let changes = h.save_controls(c).expect("valid");
    assert_eq!(changes.len(), 1);
    assert!(changes[0].what.starts_with("Set Creativity"), "{}", changes[0].what);
    let saved = f.dir.path().join("controls.json");
    assert!(std::fs::read_to_string(&saved).unwrap().contains("1.1"));

    // A reopened harness has them; undo puts the value back and is logged.
    let h = Harness::open(f.cfg.clone()).await.expect("reopen");
    assert_eq!(h.controls().generation.temperature, Some(1.1));
    let undone = h.undo_change(changes[0].id).expect("undo");
    assert!(undone.undone || h.controls().changes.iter().any(|c| c.undone));
    assert_eq!(h.controls().generation.temperature, None);

    // Invalid controls are refused and nothing changes.
    let mut bad = h.controls();
    bad.generation.temperature = Some(9.0);
    let err = h.save_controls(bad).unwrap_err();
    assert!(err.0.iter().any(|e| e.contains("Creativity")), "{err:?}");
    assert_eq!(h.controls().generation.temperature, None);

    // Export, change, import preview (not applied), reset.
    let mut c = tutor_controls(&h.controls());
    c.priorities.speed = 2.0;
    h.save_controls(c).expect("valid");
    let exported = h.export_controls();
    let recipe: Value = serde_json::from_str(&exported).unwrap();
    assert!(recipe["changes"].as_array().is_none_or(|c| c.is_empty()), "recipes carry no change log");
    let preview = h.preview_import(&exported).expect("valid file");
    assert_eq!(preview.priorities.speed, 2.0);
    assert_eq!(preview.assistants.len(), 1);
    assert!(h.preview_import("{not json").is_err());
    let reset = h.reset_controls("priorities").expect("reset");
    assert!(!reset.is_empty());
    assert_eq!(h.controls().priorities.speed, 1.0);
    assert_eq!(h.controls().assistants.len(), 1, "other sections stay");
}

#[tokio::test]
async fn the_preview_names_the_model_that_would_really_answer() {
    // Only the 9B is downloaded. Speed first would prefer a smaller model that
    // is not downloaded: the preview still names the 9B (it is what answers)
    // and mentions the other one as a download.
    let dir = data_dir(false).unwrap();
    fake_install(dir.path(), "qwen3.5-9b", "Q4_K_M");
    let mut cfg = config(&dir, Some("mac-16gb"));
    cfg.router = RouterChoice::Off;
    let h = Harness::open(cfg).await.expect("open");
    let req = UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() };
    let mut fast = h.controls();
    fast.priorities.quality = 0.3;
    fast.priorities.speed = 2.0;
    let w = h.what_if(&req, &fast, None).await.expect("preview");
    let pick = w.pick.as_ref().unwrap();
    assert_eq!(pick.model_id, "qwen3.5-9b", "the downloaded model is what would answer");
    assert!(!pick.needs_download);
    assert!(w.summary.starts_with("A general chat message would still use Qwen 3.5 9B."), "{}", w.summary);
    let better = w.if_downloaded.expect("a faster model that is not downloaded");
    assert_ne!(better.model_id, "qwen3.5-9b");
    assert!(better.bytes > 0, "{better:?}");
    println!("would pick {} ({} bytes) if downloaded", better.name, better.bytes);
    // With the saved controls the 9B is also the best overall: no hint.
    let now = h.what_if(&req, &h.controls(), None).await.expect("preview");
    assert_eq!(now.pick.unwrap().model_id, "qwen3.5-9b");
    assert!(now.if_downloaded.is_none(), "{:?}", now.if_downloaded);
}

#[tokio::test]
async fn what_if_previews_a_different_pick_without_running_anything() {
    let dir = data_dir(false).unwrap();
    let mut cfg = config(&dir, Some("mac-16gb"));
    cfg.router = RouterChoice::Off;
    let h = Harness::open(cfg).await.expect("open");
    let req = UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() };
    let now = h.what_if(&req, &h.controls(), None).await.expect("preview");
    assert_eq!(now.pick.as_ref().unwrap().model_id, "qwen3.5-9b");
    assert!(now.summary.starts_with("A general chat message would still use Qwen 3.5 9B"), "{}", now.summary);
    let mut fast = h.controls();
    fast.priorities.quality = 0.3;
    fast.priorities.speed = 2.0;
    let a = h.what_if(&req, &fast, None).await.expect("preview");
    println!("speed first: {}", a.summary);
    assert_ne!(a.pick.as_ref().unwrap().model_id, "qwen3.5-9b", "priorities change the pick");
    assert!(a.summary.starts_with("A general chat message would use"), "{}", a.summary);
    assert!(a.summary.contains("(now Qwen 3.5 9B)"), "{}", a.summary);
    assert!(a.scoreboard.rows[0].chosen);
    let w = a.scoreboard.rows[0].factors.iter().find(|f| f.key == "speed").unwrap().weight;
    assert_eq!(w, 2.0);
    // The saved controls did not change.
    assert_eq!(h.controls().priorities.speed, 1.0);

    // Teams off: a research task stays solo in the preview.
    let research = UserRequest {
        text: "Research and compare React, Vue and Svelte using web sources: performance, ecosystem and learning curve. Cite sources.".into(),
        ..Default::default()
    };
    let on = h.what_if(&research, &h.controls(), Some("mac-64gb")).await.unwrap();
    let mut off = h.controls();
    off.team.mode = harness_core::controls::TeamMode::Never;
    let off = h.what_if(&research, &off, Some("mac-64gb")).await.unwrap();
    assert_eq!(on.team.unwrap().mode, harness_core::agents::TeamMode::Team);
    assert_eq!(off.team.unwrap().mode, harness_core::agents::TeamMode::Solo);

    // A simulated profile.
    let big = h.what_if(&research, &h.controls(), Some("mac-64gb")).await.unwrap();
    assert!(big.pick.is_some() && big.summary.contains("research"), "{}", big.summary);
    assert!(h.what_if(&req, &h.controls(), Some("mac-3gb")).await.is_err());
}

/// A brain dial chosen for one message restarts the engine with the control
/// vector (`--control-vector-scaled FILE:STRENGTH` and its layer range) and
/// is listed in the trace; the next message without it restarts without it.
#[tokio::test]
async fn brain_dials_reach_the_engine_and_the_trace() {
    let _turn = FAKE.lock().await;
    let Some(f) = fake() else { return };
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    let dials_dir = f.cfg.data_dir.join("dials");
    std::fs::create_dir_all(&dials_dir).unwrap();
    std::fs::write(dials_dir.join("cheerful.gguf"), b"stand-in control vector").unwrap();
    let mut c = h.controls();
    c.dials.push(
        serde_json::from_value(json!({
            "id": "cheerful", "name": "Cheerful", "description": "+ cheerful, - gloomy",
            "positive": ["What a lovely day!"], "negative": ["Everything is grey."],
            "model_id": DEV_MODEL_ID, "file": "dials/cheerful.gguf",
            "layer_start": 12, "layer_end": 17, "recommended_strength": 1.5,
            "created": "2026-11-09T12:00:00Z"
        }))
        .unwrap(),
    );
    h.save_controls(c).expect("valid");

    let over = Overrides { dials: Some(vec![serde_json::from_value(json!({"dial_id": "cheerful", "strength": 1.5})).unwrap()]), ..Default::default() };
    let req = RespondRequest { text: "hello there".into(), overrides: Some(over), ..Default::default() };
    let reply = h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.expect("answer");
    let args = f.args();
    let file = dials_dir.join("cheerful.gguf");
    assert!(args.contains(&format!("--control-vector-scaled {}:1.5", file.display())), "{args}");
    assert!(args.contains("--control-vector-layer-range 12 17"), "{args}");
    let trace = reply.trace.unwrap();
    assert!(trace.engine.dials.iter().any(|d| d.dial_id == "cheerful" && d.strength == 1.5), "{:?}", trace.engine.dials);
    let engine = trace.step(StepKind::Engine).unwrap();
    assert!(engine.summary.contains("Cheerful at +1.50"), "{}", engine.summary);

    // The choice wheel's next-word chances never come from a dialed engine.
    h.next_words(None, "The capital of France is", 5).await.expect("next words");
    assert!(!f.args().contains("control-vector"), "the wheel restarted the engine plain: {}", f.args());
    let again = Overrides { dials: Some(vec![serde_json::from_value(json!({"dial_id": "cheerful", "strength": 1.5})).unwrap()]), ..Default::default() };
    let req = RespondRequest { text: "hello there".into(), overrides: Some(again), ..Default::default() };
    h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.expect("answer");
    assert!(f.args().contains("control-vector"));

    let req = RespondRequest { text: "hello again".into(), ..Default::default() };
    let reply = h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.expect("answer");
    assert!(!f.args().contains("control-vector"), "restarted without the dial: {}", f.args());
    assert!(reply.trace.unwrap().engine.dials.is_empty());
    h.shutdown().await;
}

/// Acceptance 2: the priorities preview shows a different pick before saving,
/// and once saved the next message follows it.
#[tokio::test]
async fn saved_priorities_change_the_next_message_like_the_preview_said() {
    let _turn = FAKE.lock().await;
    let Some(f) = fake() else { return };
    fake_install(f.dir.path(), "qwen3.5-9b", "Q4_K_M");
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    let text = "hi, what's a good name for a cat?";
    let req = UserRequest { text: text.into(), ..Default::default() };
    let before = h.what_if(&req, &h.controls(), None).await.unwrap().pick.unwrap().model_id;
    // Speed is already near its best for both installed models on this Mac;
    // caring about memory headroom (and less about quality) favors the small one.
    let mut fast = h.controls();
    fast.priorities.quality = 0.3;
    fast.priorities.speed = 2.0;
    fast.priorities.headroom = 2.0;
    let preview = h.what_if(&req, &fast, None).await.unwrap().pick.unwrap().model_id;
    assert_ne!(preview, before, "the preview shows a different pick");

    let send = || {
        let req = RespondRequest { text: text.into(), force_solo: true, ..Default::default() };
        h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new())
    };
    assert_eq!(send().await.unwrap().model_id, before, "unsaved previews change nothing");
    h.save_controls(fast).expect("valid");
    assert_eq!(send().await.unwrap().model_id, preview, "the next message follows the saved priorities");
    h.shutdown().await;
}

#[tokio::test]
async fn out_of_range_settings_for_one_message_are_refused() {
    let dir = data_dir(false).unwrap();
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.expect("open");
    let over: Overrides = serde_json::from_value(json!({"dials": [{"dial_id": "cheerful", "strength": 100.0}]})).unwrap();
    let req = RespondRequest { text: "hi".into(), overrides: Some(over), ..Default::default() };
    let err = h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.unwrap_err();
    assert!(format!("{err:#}").contains("brain dial strength must be between -4 and 4"), "{err:#}");
}

#[tokio::test]
async fn compare_runs_answer_research_messages_without_tools() {
    let _turn = FAKE.lock().await;
    let Some(f) = fake() else { return };
    let h = Harness::open(f.cfg.clone()).await.expect("open");
    let text = "Research the latest reviews of the Framework laptop and summarize them with sources";
    let req = RespondRequest { text: text.into(), force_solo: true, no_tools: true, ..Default::default() };
    let reply = h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.expect("answer");
    assert_eq!(reply.task, harness_core::task::TaskKind::Research, "classified as research");
    assert!(!reply.team);
    // A plain answer: streamed with word confidence, and no tools offered to the model.
    assert!(reply.trace.as_ref().unwrap().tokens.is_some(), "a plain answer has word-by-word confidence");
    assert!(f.requests("/v1/chat/completions").iter().all(|b| b.get("tools").is_none()), "no tools were offered");
    h.shutdown().await;
}
