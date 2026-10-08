//! Facade with the real engine and the dev model (qwen3.5-2b) symlinked into a
//! temp data dir: a streamed solo answer that reuses the engine, the router on
//! the loaded model, a team on a simulated 64 GB Mac, and cancel mid-stream.
//! Each test skips (with a note) when llama-server or the dev model is missing.
//! The tests take turns so only one of them runs an engine at a time.

mod harness_support;

use harness_core::agents::permission::DenyAll;
use harness_core::agents::{AgentEvent, TeamMode};
use harness_core::agents::orchestrator::Cancelled;
use harness_core::engine::{EngineManager, EngineRole, EngineSpec, MsgRole};
use harness_core::harness::{EventSink, Harness, HarnessEvent, RespondRequest, Turn};
use harness_core::picker::router::{LoadedModelRouter, ROUTER_TIMEOUT};
use harness_core::picker::{classify_rules, ClassifierSource, RouterModel, UserRequest};
use harness_core::task::TaskKind;
use harness_support::{config, data_dir, dev_model, llama_server, Recorder, DEV_MODEL_ID};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// One engine at a time on the test machine.
static LIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A message the rules are unsure about (no clear task signals).
const UNCLEAR: &str = "I keep going back and forth about moving to a smaller apartment near my office or staying in the bigger place with the long commute, so what would you weigh here?";

fn decision(rec: &Recorder) -> harness_core::harness::Decision {
    rec.all()
        .into_iter()
        .find_map(|e| match e {
            HarnessEvent::Decided { decision } => Some(*decision),
            _ => None,
        })
        .expect("a Decided event")
}

#[tokio::test]
async fn live_solo_answer_streams_and_reuses_the_engine() {
    let _turn = LIVE.lock().await;
    let Some(dir) = data_dir(true) else { return };
    if llama_server().is_none() {
        return;
    }
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.expect("open");

    let rec = Recorder::default();
    let req = RespondRequest { text: "Name the capital of France in one word.".into(), ..Default::default() };
    let first = h.respond(req, Arc::new(DenyAll), rec.sink(), CancellationToken::new()).await;
    let first = match first {
        Ok(r) => r,
        Err(e) => {
            h.shutdown().await;
            panic!("first answer failed: {e:#}");
        }
    };
    println!("first: {:?} in {:.1} s, {:?} tok/s, events {:?}", first.text, first.secs, first.decode_tps, rec.kinds());
    let kinds = rec.kinds();
    assert_eq!(kinds.first().map(String::as_str), Some("decided"));
    assert!(kinds.iter().any(|k| k == "engine_loading") && kinds.iter().any(|k| k == "engine_ready"), "{kinds:?}");
    assert!(kinds.iter().any(|k| k == "delta"), "{kinds:?}");
    assert_eq!(kinds.last().map(String::as_str), Some("done"));
    assert_eq!(first.model_id, DEV_MODEL_ID);
    assert_eq!(first.task, TaskKind::Chat);
    assert!(!first.team);
    assert_eq!(rec.text(), first.text, "the streamed deltas make up the answer");
    assert!(first.text.to_lowercase().contains("paris"), "{:?}", first.text);
    assert!(first.decode_tps.is_some_and(|t| t > 0.0));
    assert_eq!(decision(&rec).pick.model_id, DEV_MODEL_ID);
    assert_eq!(h.status().await.loaded_model.as_deref(), Some(DEV_MODEL_ID));
    if first.completion_tokens >= 16 {
        assert!(h.speed_table().get(DEV_MODEL_ID, "Q4_K_M").is_some(), "measured speed is recorded");
    }

    // A follow-up with history runs on the engine that is already loaded.
    rec.clear();
    let req = RespondRequest {
        history: vec![
            Turn { role: MsgRole::User, text: "Name the capital of France in one word.".into() },
            Turn { role: MsgRole::Assistant, text: first.text.clone() },
        ],
        text: "And the capital of Italy? One word.".into(),
        ..Default::default()
    };
    let second = h.respond(req, Arc::new(DenyAll), rec.sink(), CancellationToken::new()).await;
    let kinds = rec.kinds();
    println!("second: {:?}, events {kinds:?}", second.as_ref().map(|r| r.text.clone()));
    let second = second.expect("second answer");
    assert!(!kinds.iter().any(|k| k == "engine_loading" || k == "engine_ready"), "no reload: {kinds:?}");
    assert!(second.text.to_lowercase().contains("rome"), "{:?}", second.text);

    // With a model loaded, an unclear message goes to the router.
    let unclear = UserRequest { text: UNCLEAR.into(), ..Default::default() };
    let rules = classify_rules(&unclear);
    let d = h.decide(&unclear, false).await.expect("decision");
    println!("unclear: rules {:?} {:.2} -> {:?} {:?} {:?}", rules.task, rules.confidence, d.classification.task, d.classification.source, d.classification.signals);
    if rules.confidence < h.config().router_threshold {
        assert_eq!(d.classification.source, ClassifierSource::RouterModel);
        assert!(d.classification.signals.iter().any(|s| s.starts_with("router: ")));
    }

    h.shutdown().await;
    assert_eq!(h.status().await.loaded_model, None, "shutdown stops the engine");
}

#[tokio::test]
async fn live_router_classifies_with_the_dev_model() {
    let _turn = LIVE.lock().await;
    let (Some(model), Some(server)) = (dev_model(), llama_server()) else {
        eprintln!("note: dev model or llama-server missing, skipping");
        return;
    };
    let logs = tempfile::tempdir().unwrap();
    let engines = Arc::new(EngineManager::new(server, logs.path().to_path_buf()));
    let spec = EngineSpec { model_path: model, mmproj_path: None, ctx_per_slot: 4096, slots: 1, gpu_layers: -1, extra_args: vec![] };
    engines.ensure(EngineRole::Main, spec).await.expect("start the dev model");
    let router = LoadedModelRouter::new(engines.clone());

    let cases = [
        ("Write a Python function that reverses a singly linked list.", Some(TaskKind::Code)),
        (UNCLEAR, None),
    ];
    let mut failures = Vec::new();
    for (text, want) in cases {
        let req = UserRequest { text: text.into(), ..Default::default() };
        let rules = classify_rules(&req);
        let started = Instant::now();
        let got = router.classify(&req, &rules).await;
        let secs = started.elapsed().as_secs_f32();
        match got {
            Ok(c) => {
                println!("router: {:?} {:.2} split={} tools={} in {secs:.1} s for {text:?}", c.task, c.confidence, c.splittable, c.needs_tools);
                assert_eq!(c.source, ClassifierSource::RouterModel);
                assert_eq!(c.signals.last().cloned(), Some(format!("router: {}", c.task)));
                assert_eq!(c.needs_vision, rules.needs_vision);
                assert!(started.elapsed() <= ROUTER_TIMEOUT + Duration::from_secs(1));
                if let Some(want) = want
                    && c.task != want
                {
                    failures.push(format!("{text:?}: expected {want:?}, got {:?}", c.task));
                }
            }
            Err(e) => failures.push(format!("{text:?}: {e:#}")),
        }
    }
    engines.shutdown().await.expect("stop the engine");
    assert!(failures.is_empty(), "{failures:?}");
}

#[tokio::test]
async fn live_team_on_a_simulated_64gb_mac_runs_helpers_at_once() {
    let _turn = LIVE.lock().await;
    let Some(dir) = data_dir(true) else { return };
    if llama_server().is_none() {
        return;
    }
    let workspace = tempfile::tempdir().unwrap();
    let files = [
        ("a.txt", "Northport is a harbor city of 420,000 people on a cold northern coast. Winters are long and snowy, summers mild. It was founded in 1612 as a fishing post and grew rich from the cod trade."),
        ("b.txt", "Sunvale is an inland desert city of 1.2 million people. Summers are very hot and dry and it rarely rains. It began in 1890 as a railway junction and boomed with irrigation farming."),
        ("c.txt", "Greenhollow is a river valley town of 65,000 people with a mild, rainy climate all year. It dates to Roman times as a river crossing and is known for its old stone bridge and wool market."),
    ];
    for (name, text) in files {
        std::fs::write(workspace.path().join(name), text).unwrap();
    }
    let mut cfg = config(&dir, Some("mac-64gb"));
    cfg.workspace_roots = vec![workspace.path().canonicalize().unwrap()];
    let h = Harness::open(cfg).await.expect("open");

    let rec = Recorder::default();
    let req = RespondRequest {
        text: "Compare the three cities described in the files a.txt, b.txt and c.txt: population, climate and history. Read each file.".into(),
        force_team: true,
        ..Default::default()
    };
    let result = h.respond(req, Arc::new(DenyAll), rec.sink(), CancellationToken::new()).await;
    h.shutdown().await;

    let events = rec.events.lock().unwrap().clone();
    let t0 = events.first().map(|(t, _)| *t).unwrap_or_else(Instant::now);
    for (t, e) in &events {
        match e {
            HarnessEvent::Delta { .. } | HarnessEvent::Reasoning { .. } => {}
            HarnessEvent::Decided { decision } => {
                println!("[{:>5.1}s] decided {} team {:?}", t.duration_since(t0).as_secs_f32(), decision.pick.model_id, decision.team)
            }
            other => println!("[{:>5.1}s] {}", t.duration_since(t0).as_secs_f32(), serde_json::to_string(other).unwrap()),
        }
    }
    let reply = result.expect("team answer");
    println!("answer ({:.1} s, max concurrency {}):\n{}", reply.secs, reply.max_concurrency, reply.text);

    let d = decision(&rec);
    assert_eq!(d.pick.model_id, DEV_MODEL_ID, "only the 2B is installed");
    assert_eq!(d.team.mode, TeamMode::Team);
    match &d.team.helper_model_id {
        None => assert!(d.team.engine_slots >= 2, "helpers share the 2B: {:?}", d.team),
        Some(id) => assert_eq!(id, DEV_MODEL_ID, "the 2B runs the helpers: {:?}", d.team),
    }
    assert!(d.team.helpers_parallel >= 2, "{:?}", d.team);

    let planned = events.iter().find_map(|(_, e)| match e {
        HarnessEvent::Agent { event: AgentEvent::Planned { subtasks, .. } } => Some(subtasks.len()),
        _ => None,
    });
    assert_eq!(planned, Some(3), "three files, three subtasks");
    let started = events
        .iter()
        .filter(|(_, e)| matches!(e, HarnessEvent::Agent { event: AgentEvent::HelperStarted { .. } }))
        .count();
    assert_eq!(started, 3);
    assert!(reply.team);
    assert!(reply.max_concurrency >= 2, "helpers overlapped: {}", reply.max_concurrency);
    assert!(!reply.text.trim().is_empty());
    assert_eq!(rec.text().trim(), reply.text.trim(), "the merged answer is streamed");
    assert!(matches!(events.last().map(|(_, e)| e), Some(HarnessEvent::Done { .. })));
}

#[tokio::test]
async fn live_cancel_mid_stream_returns_quickly() {
    let _turn = LIVE.lock().await;
    let Some(dir) = data_dir(true) else { return };
    if llama_server().is_none() {
        return;
    }
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.expect("open");

    let rec = Recorder::default();
    let cancel = CancellationToken::new();
    let cancelled_at: Arc<Mutex<Option<Instant>>> = Arc::default();
    let sink: EventSink = {
        let inner = rec.sink();
        let cancel = cancel.clone();
        let cancelled_at = cancelled_at.clone();
        Arc::new(move |e| {
            let delta = matches!(e, HarnessEvent::Delta { .. });
            inner(e);
            if delta && !cancel.is_cancelled() {
                *cancelled_at.lock().unwrap() = Some(Instant::now());
                cancel.cancel();
            }
        })
    };
    let req = RespondRequest {
        text: "Write a long story, at least 1500 words, about a lighthouse keeper and a storm.".into(),
        ..Default::default()
    };
    let result = h.respond(req, Arc::new(DenyAll), sink, cancel).await;
    let returned = Instant::now();
    h.shutdown().await;

    let err = result.expect_err("cancelled answers end in an error");
    assert!(err.is::<Cancelled>(), "{err:#}");
    let at = cancelled_at.lock().unwrap().expect("cancelled after the first delta");
    let lag = returned.duration_since(at);
    println!("returned {:.0} ms after cancel; events {:?}", lag.as_secs_f64() * 1000.0, rec.kinds());
    assert!(lag < Duration::from_secs(2), "took {lag:?}");
    let events = rec.all();
    assert!(!events.iter().any(|e| matches!(e, HarnessEvent::Done { .. })));
    assert_eq!(events.last(), Some(&HarnessEvent::Error { message: "cancelled".into() }));
}
