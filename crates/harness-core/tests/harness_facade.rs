//! Facade without an engine: open and status on a simulated Mac, installed-only
//! decisions, and `NeedsDownload` when nothing installed can read an image.
//! Uses a temp data dir with the dev model symlinked in (skips parts that need
//! it when it is missing). Never downloads.

mod harness_support;

use harness_core::agents::permission::DenyAll;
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
