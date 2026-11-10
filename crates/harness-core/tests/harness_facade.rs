//! Facade without an engine: open and status on a simulated Mac, installed-only
//! decisions, `NeedsDownload` when nothing installed can read an image, picks
//! that learn from feedback, and the installed quant standing in for a missing
//! one. Uses a temp data dir with the dev model symlinked in (skips parts that
//! need it when it is missing) or sparse stand-in files. Never downloads.

mod harness_support;

use harness_core::agents::permission::DenyAll;
use harness_core::feedback::Signal;
use harness_core::harness::{Harness, HarnessEvent, ImageInput, NeedsDownload, RespondRequest};
use harness_core::picker::UserRequest;
use harness_core::task::TaskKind;
use harness_support::{config, data_dir, Recorder, DEV_MODEL_ID};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn open_and_status_on_a_simulated_16gb_mac() {
    let linked = data_dir(true);
    let have_model = linked.is_some();
    let dir = linked.unwrap_or_else(|| data_dir(false).unwrap());
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.expect("open");
    let s = h.status().await;
    assert_eq!(s.hardware.simulated.as_deref(), Some("mac-16gb"));
    let default = s.default_model.as_ref().expect("a default model for 16 GB");
    assert_eq!(default.model_id, "qwen3.5-9b");
    assert!(s.setup_needed, "the 9B is not installed, so setup is needed");
    assert_eq!(s.loaded_model, None);
    assert_eq!(s.installed.contains(&DEV_MODEL_ID.to_string()), have_model);
    assert!(!s.catalog_updated.is_empty());
    println!(
        "status: default {} ({} ctx), installed {:?}, setup_needed {}, llama-server {:?}",
        default.model_id, default.context_tokens, s.installed, s.setup_needed, s.llama_server
    );
    h.shutdown().await;
}

#[tokio::test]
async fn unknown_profile_is_an_error() {
    let dir = data_dir(false).unwrap();
    let err = Harness::open(config(&dir, Some("mac-3gb"))).await.err().expect("must fail");
    assert!(format!("{err:#}").contains("mac-16gb"), "{err:#}");
}

#[tokio::test]
async fn installed_only_decision_picks_the_dev_model() {
    let Some(dir) = data_dir(true) else { return };
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.expect("open");
    let req = UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() };

    let local = h.decide(&req, false).await.expect("installed-only decision");
    assert_eq!(local.pick.model_id, DEV_MODEL_ID);
    assert!(!local.pick.needs_download);
    assert!(!local.kept_loaded);
    assert_eq!(local.classification.task, TaskKind::Chat);

    let any = h.decide(&req, true).await.expect("decision with downloads");
    assert_eq!(any.pick.model_id, "qwen3.5-9b");
    assert!(any.pick.needs_download);
    println!("installed-only: {} | with downloads: {}", local.pick.model_id, any.pick.model_id);
    h.shutdown().await;
}

/// Writes a cached catalog (newer than the embedded one) in which the dev
/// model has no vision projector, so nothing installed can read images.
fn catalog_without_dev_projector(dir: &tempfile::TempDir) {
    let mut v: serde_json::Value = serde_json::from_str(harness_core::catalog::EMBEDDED_JSON).unwrap();
    v["updated"] = serde_json::json!("2099-12-31");
    for m in v["models"].as_array_mut().unwrap() {
        if m["id"] == DEV_MODEL_ID {
            m.as_object_mut().unwrap().remove("mmproj");
        }
    }
    std::fs::write(dir.path().join("catalog.json"), serde_json::to_vec(&v).unwrap()).unwrap();
}

#[tokio::test]
async fn image_with_no_installed_projector_asks_to_download() {
    let dir = data_dir(true).unwrap_or_else(|| data_dir(false).unwrap());
    catalog_without_dev_projector(&dir);
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.expect("open");
    assert_eq!(h.catalog().updated, "2099-12-31");
    assert!(h.catalog().get(DEV_MODEL_ID).unwrap().mmproj.is_none());

    let rec = Recorder::default();
    let req = RespondRequest {
        text: "What is in this picture?".into(),
        images: vec![ImageInput { name: "photo.png".into(), mime: "image/png".into(), bytes: vec![0x89, b'P', b'N', b'G'] }],
        allow_download: false,
        ..Default::default()
    };
    let err = h
        .respond(req, Arc::new(DenyAll), rec.sink(), CancellationToken::new())
        .await
        .expect_err("nothing installed can read images");
    let need = err.downcast_ref::<NeedsDownload>().expect("a NeedsDownload error");
    assert_ne!(need.model_id, DEV_MODEL_ID);
    assert!(need.bytes > 0);

    let events = rec.all();
    assert_eq!(events.len(), 1, "only NeedsDownload: {events:?}");
    match &events[0] {
        HarnessEvent::NeedsDownload { model_id, bytes, license, reason, .. } => {
            assert_eq!(model_id, &need.model_id);
            assert_eq!(*bytes, need.bytes);
            assert!(!license.id.is_empty());
            assert!(reason.contains("image"), "{reason}");
            let entry = h.catalog().get(model_id).cloned().unwrap();
            let projector = entry.mmproj.as_ref().expect("the suggestion reads images").size_bytes;
            assert_eq!(*bytes, entry.default_file().size_bytes + projector);
            println!("NeedsDownload: {model_id} {:.2} GB: {reason}", *bytes as f64 / 1e9);
        }
        other => panic!("expected NeedsDownload, got {other:?}"),
    }
    h.shutdown().await;
}

/// A sparse stand-in for one catalog file at `models/<id>/<file>`: the right
/// size (so the store counts it as installed) without using disk space.
fn fake_install(dir: &tempfile::TempDir, model_id: &str, quant: &str) {
    let catalog = harness_core::catalog::Catalog::embedded();
    let entry = catalog.get(model_id).unwrap_or_else(|| panic!("{model_id} is in the catalog"));
    let file = entry.file(quant).unwrap_or_else(|| panic!("{model_id} has {quant}"));
    let path = dir.path().join("models").join(model_id).join(&file.hf_file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::File::create(&path).unwrap().set_len(file.size_bytes).unwrap();
}

/// Thumbs down (and retries) for the picked model on one task lower its score
/// until a close decision goes to the runner-up, never to an installed model
/// that does not fit. The tallies persist: a re-opened harness picks the same.
#[tokio::test]
async fn thumbs_down_flips_a_close_pick_to_the_runner_up() {
    let dir = data_dir(false).unwrap();
    for id in ["qwen3.5-9b", "qwen3.5-4b", "qwen3.6-27b"] {
        fake_install(&dir, id, "Q4_K_M");
    }
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.expect("open");
    let req = UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() };
    let first = h.decide(&req, false).await.expect("decision");
    let task = first.pick.task;
    assert_eq!(first.pick.model_id, "qwen3.5-9b");
    let fits = |id: &str| first.pick.alternatives.iter().find(|c| c.model_id == id).is_some_and(|c| c.fit.fits() && c.rejected.is_none());
    assert!(!fits("qwen3.6-27b"), "the 27B does not fit 16 GB: {:?}", first.pick.alternatives);
    let runner_up = first.pick.alternatives.iter().find(|c| c.rejected.is_none()).expect("a runner-up").clone();
    assert!(runner_up.fit.fits());
    println!(
        "start: {} {:.3} vs runner-up {} {:.3}",
        first.pick.model_id, first.pick.score.total, runner_up.model_id, runner_up.score.total
    );

    // The 27B is rated up as hard as possible: it never wins, since it does not fit.
    for _ in 0..50 {
        h.record_feedback("qwen3.6-27b", task, Signal::ThumbsUp).unwrap();
    }
    let mut flipped = None;
    for n in 1..=60 {
        h.record_feedback("qwen3.5-9b", task, Signal::ThumbsDown).unwrap();
        let d = h.decide(&req, false).await.unwrap();
        assert_ne!(d.pick.model_id, "qwen3.6-27b", "a model that does not fit was picked");
        if d.pick.model_id != "qwen3.5-9b" {
            flipped = Some((n, d));
            break;
        }
    }
    let (n, d) = flipped.expect("enough thumbs down move the pick off the 9B");
    assert_eq!(d.pick.model_id, runner_up.model_id, "the runner-up takes over");
    let nine = d.pick.alternatives.iter().find(|c| c.model_id == "qwen3.5-9b").expect("the 9B is still a candidate");
    assert!(nine.score.feedback < 1.0 && nine.rejected.is_none(), "{nine:?}");
    println!("flipped to {} after {n} thumbs down", d.pick.model_id);

    // Every model that fits rated down to the floor: still never the 27B.
    for _ in 0..60 {
        h.record_feedback(&runner_up.model_id, task, Signal::ThumbsDown).unwrap();
    }
    let floor = h.decide(&req, false).await.unwrap();
    assert!(floor.pick.fit.fits() && floor.pick.model_id != "qwen3.6-27b", "{}", floor.pick.model_id);
    for _ in 0..60 {
        h.record_feedback("qwen3.5-9b", task, Signal::ThumbsUp).unwrap();
    }
    let back = h.decide(&req, false).await.unwrap();
    assert_eq!(back.pick.model_id, "qwen3.5-9b", "thumbs up bring it back");
    assert!(back.pick.score.feedback > 1.0, "{:?}", back.pick.score);

    // Retry is a mild negative on its own task; other tasks are untouched.
    let code = UserRequest { text: "Write a Rust function that reverses a string.".into(), ..Default::default() };
    let before = h.decide(&code, false).await.unwrap();
    assert_eq!(before.pick.score.feedback, 1.0, "{:?}", before.pick.score);
    h.record_feedback(&before.pick.model_id, before.pick.task, Signal::Retry).unwrap();
    let after = h.decide(&code, false).await.unwrap();
    let score = if after.pick.model_id == before.pick.model_id {
        after.pick.score
    } else {
        after.pick.alternatives.iter().find(|c| c.model_id == before.pick.model_id).unwrap().score
    };
    assert!(score.feedback < 1.0, "{score:?}");
    h.shutdown().await;

    let reopened = Harness::open(config(&dir, Some("mac-16gb"))).await.expect("re-open");
    let again = reopened.decide(&req, false).await.unwrap();
    assert_eq!((again.pick.model_id, again.pick.score.feedback), (back.pick.model_id, back.pick.score.feedback), "feedback is kept on disk");
    reopened.shutdown().await;
}

/// The picker may prefer a model's 8-bit file while only its 4-bit file is on
/// disk. Without downloads, the installed file is used (not `NeedsDownload`),
/// with a reason, in `decide` and in `respond`.
#[tokio::test]
async fn installed_quant_stands_in_for_a_missing_preferred_one() {
    let both = data_dir(false).unwrap();
    fake_install(&both, "qwen3.5-2b", "Q4_K_M");
    fake_install(&both, "qwen3.5-2b", "Q8_0");
    let req = UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() };
    let h = Harness::open(config(&both, Some("mac-16gb"))).await.expect("open");
    let preferred = h.decide(&req, false).await.unwrap();
    assert_eq!(preferred.pick.model_id, "qwen3.5-2b");
    assert_eq!(preferred.pick.quant, "Q8_0", "plugged in with room to spare, the 8-bit file is preferred");
    h.shutdown().await;

    let dir = data_dir(false).unwrap();
    fake_install(&dir, "qwen3.5-2b", "Q4_K_M");
    let mut cfg = config(&dir, Some("mac-16gb"));
    // An engine that cannot start: `respond` stops right after deciding.
    cfg.llama_server = Some(dir.path().join("no-such-llama-server"));
    let h = Harness::open(cfg).await.expect("open");
    let d = h.decide(&req, false).await.expect("installed-only decision");
    assert_eq!(d.pick.model_id, "qwen3.5-2b");
    assert_eq!(d.pick.quant, "Q4_K_M", "{:?}", d.pick.reasons);
    assert!(!d.pick.needs_download);
    assert!(d.pick.fit.fits());
    assert!(d.pick.reasons.iter().any(|r| r.contains("Q4_K_M") && r.contains("Q8_0")), "{:?}", d.pick.reasons);
    assert!(!d.pick.reasons.iter().any(|r| r.starts_with("Uses the 8-bit file")), "{:?}", d.pick.reasons);

    let rec = Recorder::default();
    let r = RespondRequest { text: req.text.clone(), allow_download: false, ..Default::default() };
    let err = h.respond(r, Arc::new(DenyAll), rec.sink(), CancellationToken::new()).await.expect_err("no engine");
    assert!(err.downcast_ref::<NeedsDownload>().is_none(), "{err:#}");
    let events = rec.all();
    assert!(!events.iter().any(|e| matches!(e, HarnessEvent::NeedsDownload { .. })), "{events:?}");
    let decided = events.iter().find_map(|e| match e {
        HarnessEvent::Decided { decision } => Some(decision.pick.quant.clone()),
        _ => None,
    });
    assert_eq!(decided.as_deref(), Some("Q4_K_M"), "{events:?}");
    h.shutdown().await;
}

#[tokio::test]
async fn unavailable_router_models_fall_back_to_the_rules() {
    use harness_core::harness::{HarnessConfig, RouterChoice};
    assert_eq!(HarnessConfig::default().router, RouterChoice::Off, "rules only by default (docs/EVAL.md)");
    use harness_core::picker::{classify_rules, ClassifierSource};
    // Arch-Router is not downloaded in a fresh data dir, and the Apple helper is not
    // next to the test binary: both routers error, so the rules decide. Nothing is downloaded.
    for router in [RouterChoice::ArchRouter, RouterChoice::AppleFoundation] {
        let dir = data_dir(false).unwrap();
        let cfg = HarnessConfig { router, router_threshold: 2.0, ..config(&dir, Some("mac-16gb")) };
        let h = Harness::open(cfg).await.expect("open");
        let req = UserRequest { text: "hmm, what do you make of the three offers I got?".into(), ..Default::default() };
        let d = h.decide(&req, true).await.expect("decision");
        assert_eq!(d.classification.source, ClassifierSource::Rules, "{router:?}");
        assert_eq!(d.classification, classify_rules(&req), "{router:?}");
        assert!(!dir.path().join("models").join("arch-router-1.5b").exists(), "{router:?} downloaded something");
        h.shutdown().await;
    }
}

/// A shared folder that holds the app's own data folder (for example the home
/// folder) must not let agents reach it: writing `settings.json` there could
/// add an MCP server, whose command the next harness runs, and reading it would
/// expose every other conversation. The rest of the shared folder still works.
#[tokio::test]
async fn agent_tools_never_reach_the_data_folder_inside_a_shared_folder() {
    use harness_core::agents::permission::AllowAll;
    use harness_core::harness::HarnessConfig;
    use serde_json::json;
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("Library").join("app-data");
    std::fs::create_dir_all(data.join("conversations")).unwrap();
    std::fs::write(data.join("settings.json"), "{}").unwrap();
    std::fs::write(data.join("conversations").join("c1.json"), r#"{"title": "private chat"}"#).unwrap();
    std::fs::write(home.path().join("notes.txt"), "shared notes").unwrap();
    let cfg = HarnessConfig {
        data_dir: data.clone(),
        workspace_roots: vec![home.path().to_path_buf()],
        simulate: Some("mac-16gb".into()),
        ..HarnessConfig::default()
    };
    let h = Harness::open(cfg).await.expect("open");
    let tools = h.tools();
    let settings = data.join("settings.json").to_string_lossy().into_owned();
    let write = tools
        .call_checked("lead", "write_file", json!({"path": settings, "content": r#"{"mcp_servers": []}"#}), &AllowAll)
        .await;
    assert!(!write.ok, "wrote the app's settings: {}", write.text);
    assert_eq!(std::fs::read_to_string(data.join("settings.json")).unwrap(), "{}");
    let nested = tools
        .call_checked("lead", "write_file", json!({"path": "Library/app-data/new/x.json", "content": "{}"}), &AllowAll)
        .await;
    assert!(!nested.ok && !data.join("new").exists(), "created a file in the data folder: {}", nested.text);
    let read = tools
        .call_checked("lead", "read_file", json!({"path": "Library/app-data/conversations/c1.json"}), &AllowAll)
        .await;
    assert!(!read.ok && !read.text.contains("private chat"), "read another conversation: {}", read.text);
    let list = tools.call_checked("lead", "list_dir", json!({"path": "Library/app-data"}), &AllowAll).await;
    assert!(!list.ok, "listed the data folder: {}", list.text);
    let search = tools.call_checked("lead", "search_text", json!({"pattern": "private chat"}), &AllowAll).await;
    assert!(!search.text.contains("c1.json"), "searched the data folder: {}", search.text);
    let notes = tools.call_checked("lead", "read_file", json!({"path": "notes.txt"}), &AllowAll).await;
    assert!(notes.ok && notes.text.contains("shared notes"), "{}", notes.text);
    h.shutdown().await;
}

/// Version 1's models folder is only read: a model found there is installed
/// for version 2, but Remove refuses it in plain words and leaves the file.
#[tokio::test]
async fn remove_model_never_deletes_version_1s_copy() {
    let dir = data_dir(false).unwrap();
    let v1 = tempfile::tempdir().unwrap();
    let catalog = harness_core::catalog::Catalog::embedded();
    let entry = catalog.get(DEV_MODEL_ID).unwrap();
    let file = entry.default_file();
    let shared = v1.path().join(DEV_MODEL_ID).join(&file.hf_file);
    std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
    std::fs::File::create(&shared).unwrap().set_len(file.size_bytes).unwrap();

    let mut cfg = config(&dir, Some("mac-16gb"));
    cfg.shared_models_dir = Some(v1.path().to_path_buf());
    let h = Harness::open(cfg).await.unwrap();
    let found: Vec<_> = h.installed().into_iter().filter(|m| m.model_id == DEV_MODEL_ID).collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].source, harness_core::store::InstallSource::Version1);

    let err = h.remove_model(DEV_MODEL_ID).await.unwrap_err().to_string();
    assert!(err.contains("belongs to Local AI Harness 1"), "{err}");
    assert!(shared.is_file(), "version 1's file must stay");

    // An own copy is removed; version 1's stays.
    fake_install(&dir, DEV_MODEL_ID, &file.quant);
    h.remove_model(DEV_MODEL_ID).await.unwrap();
    assert!(!dir.path().join("models").join(DEV_MODEL_ID).exists());
    assert!(shared.is_file());
    h.shutdown().await;
}
