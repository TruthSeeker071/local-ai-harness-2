//! `Harness::brain_scan`, `build_dial` and `delete_dial`. Error cases run
//! everywhere; live cases need the dev model (Qwen 3.5 2B) and the dev build
//! of `lah-brain` in app/src-tauri/binaries (found beside the llama-server the
//! config names), and skip with a note otherwise.
//!
//! `build_dial` and `delete_dial` save through `Harness::save_controls`.

mod harness_support;

use harness_core::controls::{Controls, Dial};
use harness_core::harness::{BrainTarget, DialDraft, Harness, HarnessConfig, HarnessEvent};
use harness_support::{config, data_dir, Recorder, DEV_MODEL_ID};
use std::path::{Path, PathBuf};

/// Live jobs run one at a time (a scan and an engine side by side can run out of memory).
static LIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn binaries() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/src-tauri/binaries")
}

/// Config whose llama-server sits beside the dev `lah-brain`, or None (with a note).
fn brain_config(dir: &tempfile::TempDir) -> Option<HarnessConfig> {
    let bin = binaries();
    if !bin.join("lah-brain-aarch64-apple-darwin").is_file() {
        eprintln!("note: lah-brain not built (scripts/build-brain.sh), skipping live test");
        return None;
    }
    Some(HarnessConfig { llama_server: Some(bin.join("llama-server-aarch64-apple-darwin")), ..config(dir, None) })
}

fn france(dials: Vec<(String, f32)>) -> BrainTarget {
    BrainTarget {
        model_id: DEV_MODEL_ID.into(),
        message: "Complete the sentence: The capital of France is".into(),
        answer_so_far: String::new(),
        positions: None,
        top_k: 5,
        dials,
        prompt: None,
    }
}

fn progress(rec: &Recorder) -> Vec<String> {
    rec.all()
        .into_iter()
        .filter_map(|e| match e {
            HarnessEvent::BrainProgress { message } => Some(message),
            _ => None,
        })
        .collect()
}

fn draft(name: &str) -> DialDraft {
    DialDraft {
        name: name.into(),
        description: String::new(),
        positive: vec!["What a wonderful morning, I feel so happy!".into(), "Everyone is smiling today.".into(), "  ".into()],
        negative: vec!["Everything is grey and hopeless.".into(), "I feel tired, sad and alone.".into()],
        model_id: DEV_MODEL_ID.into(),
    }
}

fn write_controls(dir: &Path, controls: &Controls) {
    std::fs::write(dir.join("controls.json"), serde_json::to_vec_pretty(controls).unwrap()).unwrap();
}

fn dial(id: &str, model_id: &str) -> Dial {
    Dial {
        id: id.into(),
        name: "Cheerful".into(),
        description: "+ more cheerful, - more gloomy".into(),
        positive: vec!["Happy!".into()],
        negative: vec!["Sad.".into()],
        model_id: model_id.into(),
        file: PathBuf::from("dials").join(format!("{id}.gguf")),
        layer_start: 12,
        layer_end: 17,
        recommended_strength: 1.5,
        created: "2026-11-08T12:00:00Z".into(),
    }
}

// ---------------------------------------------------------------- errors (no model needed)

#[tokio::test]
async fn brain_jobs_explain_what_is_missing() {
    let dir = data_dir(false).unwrap();
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.unwrap();
    let rec = Recorder::default();

    let err = h.brain_scan(BrainTarget { message: " ".into(), ..france(vec![]) }, rec.sink()).await.unwrap_err();
    assert_eq!(err.to_string(), "Type a message to scan first.");
    let err = h.brain_scan(BrainTarget { model_id: "no-such-model".into(), ..france(vec![]) }, rec.sink()).await.unwrap_err();
    assert!(err.to_string().contains("is not a model this app knows"), "{err}");
    let err = h.brain_scan(france(vec![]), rec.sink()).await.unwrap_err();
    assert!(err.to_string().contains("is not downloaded yet"), "{err}");

    let err = h.build_dial(DialDraft { name: "  ".into(), ..draft("x") }, rec.sink()).await.unwrap_err();
    assert_eq!(err.to_string(), "Give the dial a name first.");
    let err = h.build_dial(DialDraft { name: "n".repeat(65), ..draft("x") }, rec.sink()).await.unwrap_err();
    assert!(err.to_string().contains("at most 64 characters"), "{err}");
    let err = h.build_dial(draft("Cheerful"), rec.sink()).await.unwrap_err();
    assert!(err.to_string().contains("is not downloaded yet"), "{err}");

    let err = h.delete_dial("cheerful").unwrap_err();
    assert!(err.to_string().contains("There is no brain dial called \"cheerful\""), "{err}");
    assert!(progress(&rec).is_empty(), "nothing started, so nothing was reported");
}

// ---------------------------------------------------------------- live

#[tokio::test]
async fn live_brain_scan_through_the_harness() {
    let _turn = LIVE.lock().await;
    let Some(dir) = data_dir(true) else { return };
    let Some(cfg) = brain_config(&dir) else { return };
    let h = Harness::open(cfg).await.unwrap();
    let rec = Recorder::default();
    let scan = h.brain_scan(france(vec![]), rec.sink()).await.unwrap();

    assert_eq!(scan.n_layers, 24);
    // The chat was rendered with the model's template, thinking off, answer turn open.
    let text: String = scan.tokens.concat();
    assert!(text.contains("<|im_start|>user\nComplete the sentence: The capital of France is<|im_end|>"), "{text:?}");
    assert!(text.ends_with("<|im_start|>assistant\n<think>\n\n</think>\n\n"), "{text:?}");
    let lens = &scan.lens[0];
    assert!(
        lens.layers[16..].iter().any(|l| l.top.iter().any(|g| g.text.trim() == "Paris")),
        "Paris should be among the later layers' guesses"
    );

    let said = progress(&rec);
    assert_eq!(said.first().map(String::as_str), Some("Getting Qwen 3.5 2B ready for the brain scan"), "{said:?}");
    assert!(said.iter().any(|m| m.starts_with("Loading the model")), "{said:?}");
    assert!(said.iter().any(|m| m.starts_with("Scan finished")), "{said:?}");
    assert!(!said.iter().any(|m| m.contains("Closing the chat model")), "nothing was running, so nothing was stopped");
}

#[tokio::test]
async fn live_brain_scan_with_a_saved_dial() {
    let _turn = LIVE.lock().await;
    let Some(dir) = data_dir(true) else { return };
    let Some(cfg) = brain_config(&dir) else { return };
    // A dial built by the tool directly, listed in controls.json (no save_controls needed).
    let tool = binaries().join("lah-brain-aarch64-apple-darwin");
    std::fs::create_dir_all(dir.path().join("dials")).unwrap();
    let model = harness_support::dev_model().unwrap();
    let req = harness_core::xray::DialBuildRequest {
        model_path: model,
        positive: vec!["What a wonderful morning, I feel so happy!".into(), "Everyone is smiling today.".into()],
        negative: vec!["Everything is grey and hopeless.".into(), "I feel tired, sad and alone.".into()],
        out_path: dir.path().join("dials/cheerful.gguf"),
        gpu_layers: -1,
    };
    harness_core::xray::build_dial(&tool, &req).await.unwrap();
    let controls = Controls { dials: vec![dial("cheerful", DEV_MODEL_ID), dial("other", "qwen3.5-9b")], ..Controls::default() };
    write_controls(dir.path(), &controls);

    let h = Harness::open(cfg).await.unwrap();
    let rec = Recorder::default();
    let scan = h.brain_scan(france(vec![("cheerful".into(), 1.5)]), rec.sink()).await.unwrap();
    assert!(scan.notes.iter().any(|n| n.contains("Brain dials were on")), "{:?}", scan.notes);

    // Strength 0 means off: the dial is not applied.
    let scan = h.brain_scan(france(vec![("cheerful".into(), 0.0)]), rec.sink()).await.unwrap();
    assert!(!scan.notes.iter().any(|n| n.contains("Brain dials were on")), "{:?}", scan.notes);

    let err = h.brain_scan(france(vec![("missing".into(), 1.0)]), rec.sink()).await.unwrap_err();
    assert!(err.to_string().contains("There is no brain dial called \"missing\""), "{err}");
    let err = h.brain_scan(france(vec![("other".into(), 1.0)]), rec.sink()).await.unwrap_err();
    assert!(err.to_string().contains("was built for Qwen 3.5 9B and only works with that model"), "{err}");
}

#[tokio::test]
async fn live_build_dial_rejects_blank_examples_before_running() {
    let _turn = LIVE.lock().await;
    let Some(dir) = data_dir(true) else { return };
    let Some(cfg) = brain_config(&dir) else { return };
    let h = Harness::open(cfg).await.unwrap();
    let rec = Recorder::default();
    let err = h.build_dial(DialDraft { negative: vec![" ".into(), "\n".into()], ..draft("Cheerful") }, rec.sink()).await.unwrap_err();
    assert!(err.to_string().contains("at least one example under \"less like these\""), "{err}");
    let leftovers: Vec<_> = std::fs::read_dir(dir.path().join("dials")).unwrap().collect();
    assert!(leftovers.is_empty(), "a failed build leaves no file behind");
    assert!(h.controls().dials.is_empty());
}

#[tokio::test]
async fn live_build_then_delete_a_dial() {
    let _turn = LIVE.lock().await;
    let Some(dir) = data_dir(true) else { return };
    let Some(cfg) = brain_config(&dir) else { return };
    let h = Harness::open(cfg).await.unwrap();
    let rec = Recorder::default();
    let built = h.build_dial(draft("Cheerful mood"), rec.sink()).await.unwrap();
    assert_eq!(built.id, "cheerful-mood");
    assert_eq!(built.file, PathBuf::from("dials/cheerful-mood.gguf"));
    assert_eq!(built.description, "+ more cheerful mood, - less cheerful mood");
    assert_eq!(built.positive.len(), 2, "blank examples are dropped");
    assert_eq!(built.model_id, DEV_MODEL_ID);
    assert!(built.layer_start >= 1 && built.layer_start <= built.layer_end && built.layer_end < 23);
    assert!(h.dial_path(&built).is_file());
    assert_eq!(h.controls().dial("cheerful-mood"), Some(&built));
    assert!(progress(&rec).iter().any(|m| m == "The \"Cheerful mood\" dial is ready"));

    // The same name again gets its own id and file.
    let again = h.build_dial(draft("Cheerful mood"), rec.sink()).await.unwrap();
    assert_eq!(again.id, "cheerful-mood-2");

    // Saved: a fresh harness sees both.
    let h2 = Harness::open(brain_config(&dir).unwrap()).await.unwrap();
    assert_eq!(h2.controls().dials.len(), 2);

    // Assistants that use a deleted dial drop it.
    let mut next = h.controls();
    next.assistants.push(harness_core::controls::Assistant {
        id: "sunny".into(),
        name: "Sunny".into(),
        icon: String::new(),
        instructions: "Be kind.".into(),
        examples: vec![],
        format: Default::default(),
        sampling: Default::default(),
        dials: vec![harness_core::controls::DialSetting { dial_id: "cheerful-mood".into(), strength: 1.0 }],
        model: None,
        use_memory: true,
    });
    h.save_controls(next).unwrap();
    h.delete_dial("cheerful-mood").unwrap();
    let after = h.controls();
    assert!(after.dial("cheerful-mood").is_none());
    assert!(after.assistant("sunny").unwrap().dials.is_empty());
    assert!(!h.dial_path(&built).exists());
    assert!(h.dial_path(&again).is_file());
}

/// Acceptance 6 through the facade: a dial built from cheerful versus gloomy
/// examples, then the same message (greedy, thinking off, no instructions)
/// answered at -1.5, 0 and +1.5. The dial reaches the engine (the answers
/// differ only by strength) and the trace lists it.
#[tokio::test]
async fn live_dial_changes_answers_through_respond() {
    let _turn = LIVE.lock().await;
    use harness_core::agents::permission::DenyAll;
    use harness_core::harness::{Overrides, RespondRequest, RouterChoice};
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    let Some(dir) = data_dir(true) else { return };
    let Some(cfg) = brain_config(&dir) else { return };
    // Answers come from the llama-server the other live tests use
    // (LAH_LLAMA_SERVER, else PATH): the staged one in binaries/ finds its
    // dylibs only inside the app bundle (or target/Frameworks).
    let Some(server) = harness_support::llama_server() else { return };
    let h = Harness::open(cfg).await.unwrap();
    let request: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/brain-evidence/dial-cheerful-gloomy.request.json")).unwrap(),
    )
    .unwrap();
    let examples = |k: &str| -> Vec<String> { request[k].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect() };
    let dial = h
        .build_dial(
            DialDraft { name: "Cheerful".into(), description: String::new(), positive: examples("positive"), negative: examples("negative"), model_id: DEV_MODEL_ID.into() },
            Recorder::default().sink(),
        )
        .await
        .unwrap();

    let answer_cfg = HarnessConfig { llama_server: Some(server), router: RouterChoice::Off, ..config(&dir, None) };
    let h = Harness::open(answer_cfg).await.unwrap();
    let mut answers = Vec::new();
    for strength in [-1.5f32, 0.0, 1.5] {
        let over: Overrides = serde_json::from_value(serde_json::json!({
            "model": DEV_MODEL_ID,
            "sampling": {"temperature": 0.0, "seed": 1, "max_tokens": 60, "thinking": "off"},
            "dials": [{"dial_id": dial.id, "strength": strength}]
        }))
        .unwrap();
        let req = RespondRequest { text: "Write one sentence about Monday morning.".into(), force_solo: true, overrides: Some(over), ..Default::default() };
        let reply = h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.unwrap();
        let trace = reply.trace.clone().unwrap();
        if strength == 0.0 {
            assert!(trace.engine.dials.is_empty(), "strength 0 applies nothing");
        } else {
            assert!(trace.engine.dials.iter().any(|d| d.dial_id == dial.id && d.strength == strength), "{:?}", trace.engine.dials);
        }
        eprintln!("{strength:+}: {}", reply.text);
        answers.push(reply.text);
    }
    assert_ne!(answers[0], answers[1], "-1.5 changes the answer");
    assert_ne!(answers[2], answers[1], "+1.5 changes the answer");
    assert_ne!(answers[0], answers[2]);
    h.shutdown().await;
}

// ---------------------------------------------------------------- stopping (fake tool)

/// A fake `lah-brain` running `body` (sh) beside a fake llama-server, and a
/// sparse stand-in for the 2B (counts as installed, uses no disk).
#[cfg(unix)]
fn fake_brain(dir: &tempfile::TempDir, body: &str) -> HarnessConfig {
    use std::os::unix::fs::PermissionsExt;
    let catalog = harness_core::catalog::Catalog::embedded();
    let file = catalog.get(DEV_MODEL_ID).unwrap().file("Q4_K_M").unwrap().clone();
    let model = dir.path().join("models").join(DEV_MODEL_ID).join(&file.hf_file);
    std::fs::create_dir_all(model.parent().unwrap()).unwrap();
    std::fs::File::create(&model).unwrap().set_len(file.size_bytes).unwrap();

    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let tool = bin.join("lah-brain");
    std::fs::write(&tool, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    HarnessConfig { llama_server: Some(bin.join("llama-server")), ..config(dir, Some("mac-16gb")) }
}

/// A fake `lah-brain` that writes its pid, touches `touch` (a stand-in for the
/// dial file it is writing) and then hangs.
#[cfg(unix)]
fn hanging_tool(dir: &tempfile::TempDir, touch: &Path) -> (HarnessConfig, PathBuf) {
    let pid_file = dir.path().join("tool.pid");
    let body = format!("cat > /dev/null\n: > '{}'\necho $$ > '{}'\nexec sleep 30", touch.display(), pid_file.display());
    (fake_brain(dir, &body), pid_file)
}

#[cfg(unix)]
fn wait_for_pid(path: &Path) -> u32 {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Ok(s) = std::fs::read_to_string(path)
            && let Ok(pid) = s.trim().parse()
        {
            return pid;
        }
        assert!(std::time::Instant::now() < until, "the fake tool never started");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn wait_gone(pid: u32) -> bool {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < until {
        let out = std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
        let stat = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if stat.is_empty() || stat.starts_with('Z') {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

#[cfg(unix)]
#[tokio::test]
async fn stopping_a_brain_job_kills_the_tool_and_saves_nothing() {
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;
    let _turn = LIVE.lock().await;
    let dir = data_dir(false).unwrap();
    let dial_file = dir.path().join("dials").join("cheerful.gguf");
    let (cfg, pid_file) = hanging_tool(&dir, &dial_file);
    let h = Arc::new(Harness::open(cfg).await.unwrap());

    // A dial build stopped half way: tool killed, its file removed, no dial, no change logged.
    let cancel = CancellationToken::new();
    let job = {
        let (h, cancel) = (h.clone(), cancel.clone());
        tokio::spawn(async move { h.build_dial_until(draft("Cheerful"), Recorder::default().sink(), &cancel).await })
    };
    let pid = {
        let p = pid_file.clone();
        tokio::task::spawn_blocking(move || wait_for_pid(&p)).await.unwrap()
    };
    assert!(dial_file.exists(), "the fake tool started writing the dial");
    cancel.cancel();
    let err = tokio::time::timeout(std::time::Duration::from_secs(5), job).await.expect("stops at once").unwrap().unwrap_err();
    assert_eq!(err.to_string(), "The dial build was stopped. Nothing was saved.");
    assert!(tokio::task::spawn_blocking(move || wait_gone(pid)).await.unwrap(), "the brain tool outlived the stop");
    assert!(!dial_file.exists(), "the half-written dial file is removed");
    assert!(h.controls().dials.is_empty(), "no dial was saved");
    assert!(h.controls().changes.is_empty(), "no change was logged");

    // A scan stopped half way: tool killed, and the next job does not wait for it.
    std::fs::remove_file(&pid_file).unwrap();
    let cancel = CancellationToken::new();
    let job = {
        let (h, cancel) = (h.clone(), cancel.clone());
        tokio::spawn(async move { h.brain_scan_until(france(vec![]), Recorder::default().sink(), &cancel).await })
    };
    let pid = {
        let p = pid_file.clone();
        tokio::task::spawn_blocking(move || wait_for_pid(&p)).await.unwrap()
    };
    cancel.cancel();
    let err = tokio::time::timeout(std::time::Duration::from_secs(5), job).await.expect("stops at once").unwrap().unwrap_err();
    assert_eq!(err.to_string(), "The brain scan was stopped.");
    assert!(tokio::task::spawn_blocking(move || wait_gone(pid)).await.unwrap(), "the brain tool outlived the stop");

    std::fs::remove_file(&pid_file).unwrap();
    let rec = Recorder::default();
    let cancel = CancellationToken::new();
    let job = {
        let (h, cancel, sink) = (h.clone(), cancel.clone(), rec.sink());
        tokio::spawn(async move { h.brain_scan_until(france(vec![]), sink, &cancel).await })
    };
    let pid = {
        let p = pid_file.clone();
        tokio::task::spawn_blocking(move || wait_for_pid(&p)).await.unwrap()
    };
    assert!(!progress(&rec).iter().any(|m| m.starts_with("Waiting for the other")), "{:?}", progress(&rec));
    cancel.cancel();
    let _ = job.await;
    assert!(tokio::task::spawn_blocking(move || wait_gone(pid)).await.unwrap());
}

#[cfg(unix)]
#[tokio::test]
async fn a_message_waits_for_a_running_brain_job_instead_of_loading_a_second_copy() {
    use harness_core::agents::permission::DenyAll;
    use harness_core::harness::RespondRequest;
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;
    let _turn = LIVE.lock().await;
    let dir = data_dir(false).unwrap();
    let (cfg, pid_file) = hanging_tool(&dir, &dir.path().join("touched"));
    let h = Arc::new(Harness::open(cfg).await.unwrap());

    let scan_cancel = CancellationToken::new();
    let scan = {
        let (h, cancel) = (h.clone(), scan_cancel.clone());
        tokio::spawn(async move { h.brain_scan_until(france(vec![]), Recorder::default().sink(), &cancel).await })
    };
    let pid = {
        let p = pid_file.clone();
        tokio::task::spawn_blocking(move || wait_for_pid(&p)).await.unwrap()
    };

    // The message waits, says why, and touches no engine; stopping it while it waits works.
    let rec = Recorder::default();
    let msg_cancel = CancellationToken::new();
    let msg = {
        let (h, cancel, sink) = (h.clone(), msg_cancel.clone(), rec.sink());
        let req = RespondRequest { text: "hello".into(), ..Default::default() };
        tokio::spawn(async move { h.respond(req, Arc::new(DenyAll), sink, cancel).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!msg.is_finished(), "the message waits for the scan");
    let waiting: Vec<String> = progress(&rec);
    assert_eq!(waiting, vec!["Waiting for the brain scan or dial build to finish (the model is busy with it)".to_string()]);
    assert!(!rec.kinds().iter().any(|k| k == "decided" || k == "engine_loading"), "{:?}", rec.kinds());
    msg_cancel.cancel();
    let err = tokio::time::timeout(std::time::Duration::from_secs(5), msg).await.expect("stops at once").unwrap().unwrap_err();
    assert!(err.to_string().contains("cancel"), "{err}");

    scan_cancel.cancel();
    let _ = scan.await;
    assert!(tokio::task::spawn_blocking(move || wait_gone(pid)).await.unwrap());
}

#[cfg(unix)]
#[tokio::test]
async fn a_scan_of_an_answer_reads_the_exact_text_the_model_read() {
    let _turn = LIVE.lock().await;
    let dir = data_dir(false).unwrap();
    let request = dir.path().join("request.json");
    let out = r#"{"n_layers":2,"n_embd":4,"tokens":["a","b"],"activity":[[0.5,0.25],[0.75,1.0]],"activity_from":0,"lens":[{"token_index":1,"token":"b","layers":[{"layer":0,"top":[{"text":"x","prob":0.1}]},{"layer":1,"top":[{"text":" Paris","prob":0.8}]}]}],"secs":0.5,"notes":["From the tool."]}"#;
    let cfg = fake_brain(&dir, &format!("cat > '{}'\nprintf '%s' '{out}'", request.display()));
    let h = Harness::open(cfg).await.unwrap();
    let sent = || -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(&request).unwrap()).unwrap() };

    // With the answer's prompt: that text, then the answer so far, and no re-rendering.
    let prompt = "<|im_start|>system\nBe brief.<|im_end|>\n<|im_start|>user\nThe capital of France?<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n";
    let target = BrainTarget { prompt: Some(prompt.into()), answer_so_far: "The capital is".into(), ..france(vec![]) };
    let scan = h.brain_scan(target, Recorder::default().sink()).await.unwrap();
    assert_eq!(sent()["text"], format!("{prompt}The capital is"));
    assert!(sent().get("chat").is_none_or(serde_json::Value::is_null), "{}", sent());
    assert_eq!(scan.notes[0], harness_core::harness::SCAN_READS_THE_ANSWER_TEXT);
    assert_eq!(scan.notes[1], "From the tool.");

    // Without it: the message alone, and the result says so first.
    let scan = h.brain_scan(france(vec![]), Recorder::default().sink()).await.unwrap();
    assert_eq!(sent()["chat"]["user"], "Complete the sentence: The capital of France is");
    assert_eq!(scan.notes[0], harness_core::harness::SCAN_READS_THE_MESSAGE_ONLY);
    assert!(scan.notes[0].contains("only your message"));
}

/// The X-ray's brain scan of an answer matches the answer: the scan of the
/// exact rendered prompt gives the answer's first word the same chance the
/// engine reported (the scan of the message alone did not: 58% against 56%).
#[tokio::test]
async fn live_scan_of_an_answer_matches_its_first_word() {
    let _turn = LIVE.lock().await;
    use harness_core::agents::permission::DenyAll;
    use harness_core::harness::{Overrides, RespondRequest, RouterChoice};
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    let Some(dir) = data_dir(true) else { return };
    let Some(cfg) = brain_config(&dir) else { return };
    let Some(server) = harness_support::llama_server() else { return };
    let answer_cfg = HarnessConfig { llama_server: Some(server), router: RouterChoice::Off, ..config(&dir, None) };
    let h = Harness::open(answer_cfg).await.unwrap();
    let over: Overrides = serde_json::from_value(serde_json::json!({
        "model": DEV_MODEL_ID,
        "sampling": {"temperature": 0.0, "seed": 1, "max_tokens": 12, "thinking": "off"}
    }))
    .unwrap();
    let req = RespondRequest { text: "What is the capital of France?".into(), force_solo: true, overrides: Some(over), ..Default::default() };
    let reply = h.respond(req, Arc::new(DenyAll), Recorder::default().sink(), CancellationToken::new()).await.unwrap();
    h.shutdown().await;
    let trace = reply.trace.unwrap();
    let first = trace.tokens.as_ref().unwrap().tokens[0].clone();
    let rendered = trace.prompt.rendered.clone().expect("the answer's rendered prompt");

    let h = Harness::open(cfg).await.unwrap();
    let target = BrainTarget { prompt: Some(rendered.clone()), message: "What is the capital of France?".into(), ..france(vec![]) };
    let scan = h.brain_scan(target, Recorder::default().sink()).await.unwrap();
    assert_eq!(scan.tokens.concat(), rendered, "the scan read exactly the answer's text");
    let last = scan.lens[0].layers.last().unwrap();
    let top = &last.top[0];
    eprintln!("answer: {:?} {:.3}; scan: {:?} {:.3}", first.text, first.prob, top.text, top.prob);
    assert_eq!(top.text, first.text, "the scan's last layer picks the answer's first word");
    assert!((top.prob - first.prob).abs() < 0.03, "scan {:.3} vs answer {:.3}", top.prob, first.prob);
}

#[tokio::test]
async fn undoing_a_dial_delete_brings_its_file_back() {
    let dir = data_dir(false).unwrap();
    let mut c = Controls::default();
    c.dials.push(dial("cheerful", DEV_MODEL_ID));
    c.dials.push(dial("gloomy", DEV_MODEL_ID));
    write_controls(dir.path(), &c);
    let dials = dir.path().join("dials");
    std::fs::create_dir_all(dials.join(".trash")).unwrap();
    std::fs::write(dials.join("cheerful.gguf"), b"vector").unwrap();
    std::fs::write(dials.join("gloomy.gguf"), b"vector 2").unwrap();
    // A file deleted long ago is purged at the next delete.
    let stale = dials.join(".trash").join("old.gguf");
    std::fs::write(&stale, b"old").unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 86_400);
    std::fs::File::options().write(true).open(&stale).unwrap().set_modified(long_ago).unwrap();

    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.unwrap();
    h.delete_dial("cheerful").unwrap();
    assert!(!dials.join("cheerful.gguf").exists(), "gone from the dials folder");
    assert!(dials.join(".trash").join("cheerful.gguf").is_file(), "kept for undo");
    assert!(!stale.exists(), "trash older than 30 days is purged");

    let removed = h.controls().changes.last().unwrap().clone();
    assert!(removed.what.contains("Cheerful"), "{}", removed.what);
    h.undo_change(removed.id).unwrap();
    assert!(h.controls().dial("cheerful").is_some());
    assert_eq!(std::fs::read(dials.join("cheerful.gguf")).unwrap(), b"vector", "the file is back, so the dial works again");
    assert!(!dials.join(".trash").join("cheerful.gguf").exists());
    assert!(dials.join("gloomy.gguf").is_file(), "other dials are untouched");
}
