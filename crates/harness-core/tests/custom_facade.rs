//! Bring your own model through the facade, with a temp data dir: adding a file
//! (the dev 2B model, hard-linked in, never copied), the catalog merge, the
//! picker, pins, blocks, removal that never deletes the user's file, a missing
//! file, the saved list, links against a local stand-in for Hugging Face
//! (size, license, gated, missing, resume, delete only with delete_download),
//! and live tests (skipped without llama-server or the model).

mod custom_support;
mod harness_support;

use custom_support::{tiny_gguf, FakeHub};
use harness_core::agents::permission::DenyAll;
use harness_core::catalog::Quality;
use harness_core::custom::{CustomModel, CustomSource, CustomStore, GgufInfo, FILE_GONE};
use harness_core::harness::{Harness, HarnessConfig, HarnessEvent, RespondRequest};
use harness_core::picker::UserRequest;
use harness_core::store::InstallSource;
use harness_core::task::TaskKind;
use harness_support::{config, data_dir, dev_model, llama_server, Recorder};
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// One engine at a time on the test machine.
static LIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The dev model, hard-linked into `dir/user/` (never copied). None when it is
/// missing or the folders are on different volumes.
fn link_dev_model(dir: &tempfile::TempDir) -> Option<PathBuf> {
    let model = dev_model()?;
    let user = dir.path().join("user");
    std::fs::create_dir_all(&user).unwrap();
    let link = user.join("My-Qwen-Q4_K_M.gguf");
    match std::fs::hard_link(&model, &link) {
        Ok(()) => Some(link),
        Err(e) => {
            eprintln!("note: cannot hard-link the dev model ({e}), skipping");
            None
        }
    }
}

fn chat_request() -> UserRequest {
    UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() }
}

fn hub_config(dir: &tempfile::TempDir, hub: &FakeHub) -> HarnessConfig {
    HarnessConfig { hf_base_url: Some(hub.url()), ..config(dir, Some("mac-16gb")) }
}

#[tokio::test]
async fn a_file_is_added_in_place_and_behaves_like_a_catalog_model() {
    let dir = data_dir(false).unwrap();
    let Some(link) = link_dev_model(&dir) else { return };
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.unwrap();
    let canonical = std::fs::canonicalize(&link).unwrap();

    let preview = h.inspect_model_file(&link).unwrap();
    assert!(preview.info.architecture.starts_with("qwen"));
    assert!(preview.fit.fits(), "{:?} {}", preview.fit, preview.fit_explain);
    assert!(!preview.already_added);
    assert!(!preview.suggested_name.is_empty());
    assert_eq!(preview.size_bytes, std::fs::metadata(&link).unwrap().len());
    assert!(preview.quality.general > 0.0 && preview.quality.vision == 0.0);
    assert!(preview.warnings.iter().any(|w| w.contains("estimates")), "{:?}", preview.warnings);
    assert!(h.custom_models().is_empty(), "inspecting adds nothing");

    let model = h.add_model_file(&link, Some("  My little Qwen ".into())).unwrap();
    assert!(model.id.starts_with("my-"), "{}", model.id);
    assert_eq!(model.name, "My little Qwen");
    assert!(model.quality_estimated);
    assert_eq!(model.source, CustomSource::File { path: canonical.to_string_lossy().into_owned() });
    let again = h.add_model_file(&link, None).unwrap_err();
    assert!(format!("{again:#}").contains("already added"), "{again:#}");
    assert!(h.inspect_model_file(&link).unwrap().already_added);

    // In the catalog, installed in place, with its own source.
    let entry = h.catalog().get(&model.id).cloned().expect("in the catalog");
    assert_eq!(entry.default_file().local_path.as_deref(), canonical.to_str());
    assert!(entry.curated && entry.sources == ["added by you"]);
    let installed = h.installed();
    let mine = installed.iter().find(|m| m.model_id == model.id).expect("installed");
    assert_eq!((mine.source, &mine.path), (InstallSource::Custom, &canonical));
    assert_eq!(InstallSource::Custom.owner_label(), Some("Your file"));

    // The picker can pick it (it is the only installed model), and says it is an estimate.
    let d = h.decide(&chat_request(), false).await.unwrap();
    assert_eq!(d.pick.model_id, model.id);
    let row = d.scoreboard.rows.iter().find(|r| r.model_id == model.id).unwrap();
    let quality = row.factors.iter().find(|f| f.key == "quality").unwrap();
    assert!(quality.explain.starts_with("Your model (quality is an estimate)"), "{}", quality.explain);

    // Pin and block work like for any model.
    let mut c = h.controls();
    c.models.pinned.insert(TaskKind::Chat, model.id.clone());
    h.save_controls(c).unwrap();
    assert_eq!(h.decide(&chat_request(), false).await.unwrap().pick.model_id, model.id);
    let mut c = h.controls();
    c.models.blocked.push(model.id.clone());
    h.save_controls(c).unwrap();
    assert!(h.decide(&chat_request(), false).await.is_err(), "the only installed model is blocked");
    let mut c = h.controls();
    c.models.blocked.clear();
    h.save_controls(c).unwrap();

    // Rename and set quality.
    let q = Quality { general: 61.0, coding: 50.0, tool_use: 40.0, reasoning: 55.0, vision: 0.0, long_context: 45.0 };
    let updated = h.update_custom_model(&model.id, Some("Renamed".into()), Some(q)).unwrap();
    assert_eq!((updated.name.as_str(), updated.quality_estimated, updated.quality), ("Renamed", false, q));
    assert!(h.update_custom_model(&model.id, Some(" ".into()), None).is_err());
    assert!(h.update_custom_model(&model.id, None, Some(Quality { general: 101.0, ..q })).is_err());
    assert!(h.update_custom_model("my-nope", Some("x".into()), None).is_err());

    // Saved: a reopened harness has it, pin included.
    let reopened = Harness::open(config(&dir, Some("mac-16gb"))).await.unwrap();
    assert_eq!(reopened.custom_models().len(), 1);
    assert_eq!(reopened.custom_models()[0].name, "Renamed");
    assert!(reopened.catalog().get(&model.id).is_some());

    // Removing takes the pin along and never deletes the user's file.
    assert!(h.controls().models.pinned.contains_key(&TaskKind::Chat));
    h.remove_custom_model(&model.id, true).await.unwrap();
    assert!(link.exists(), "the user's file is untouched, even with delete_download");
    assert!(h.custom_models().is_empty());
    assert!(h.catalog().get(&model.id).is_none());
    assert!(h.controls().models.pinned.is_empty());
    assert!(h.installed().iter().all(|m| m.model_id != model.id));
    assert!(h.remove_custom_model(&model.id, false).await.is_err());
    let reopened = Harness::open(config(&dir, Some("mac-16gb"))).await.unwrap();
    assert!(reopened.custom_models().is_empty());
}

#[tokio::test]
async fn a_moved_file_shows_as_not_installed_and_is_never_picked() {
    let dir = data_dir(false).unwrap();
    let Some(link) = link_dev_model(&dir) else { return };
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.unwrap();
    let model = h.add_model_file(&link, None).unwrap();
    std::fs::remove_file(&link).unwrap(); // our own hard link, not the model itself

    assert!(h.catalog().get(&model.id).is_some(), "still listed");
    assert!(h.installed().iter().all(|m| m.model_id != model.id));
    let d = h.decide(&chat_request(), true).await.unwrap();
    assert_ne!(d.pick.model_id, model.id, "a missing file cannot be downloaded again");
    let err = h.download(&model.id, false, Arc::new(|_| {}), CancellationToken::new()).await.unwrap_err();
    assert!(format!("{err:#}").contains(FILE_GONE), "{err:#}");

    let result = h.test_model(&model.id, Arc::new(|_| {})).await.unwrap();
    assert!(!result.ok);
    assert_eq!(result.error.as_deref(), Some(FILE_GONE));
    assert_eq!(h.custom_models()[0].tested.as_ref(), Some(&result), "the failed test is saved");
    // Take it off the list works without the file.
    h.remove_custom_model(&model.id, false).await.unwrap();
}

#[tokio::test]
async fn files_that_are_not_models_are_refused_in_plain_words() {
    let dir = data_dir(false).unwrap();
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.unwrap();
    let text = dir.path().join("notes.gguf");
    std::fs::write(&text, vec![b'a'; 2 << 20]).unwrap();
    let err = h.inspect_model_file(&text).unwrap_err();
    assert_eq!(format!("{err:#}"), "This is not a GGUF model file");
    assert!(h.add_model_file(&text, None).is_err());
    assert!(h.inspect_model_file(&dir.path().join("missing.gguf")).is_err());
    assert!(h.inspect_model_file(dir.path()).is_err());
    let tiny = dir.path().join("tiny.gguf");
    std::fs::write(&tiny, tiny_gguf(100, None)).unwrap();
    assert!(format!("{:#}", h.inspect_model_file(&tiny).unwrap_err()).contains("too small"));
    assert!(h.custom_models().is_empty());
}

#[tokio::test]
async fn a_corrupt_saved_list_is_moved_aside() {
    let dir = data_dir(false).unwrap();
    std::fs::write(dir.path().join("custom-models.json"), "{ this is not json").unwrap();
    let h = Harness::open(config(&dir, Some("mac-16gb"))).await.unwrap();
    assert!(h.custom_models().is_empty());
    assert!(!dir.path().join("custom-models.json").exists());
    let aside: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("custom-models.corrupt-"))
        .collect();
    assert_eq!(aside.len(), 1);
}

fn fake_model(id: &str, name: &str) -> CustomModel {
    CustomModel {
        id: id.into(),
        name: name.into(),
        source: CustomSource::File { path: format!("/x/{id}.gguf") },
        info: GgufInfo {
            architecture: "llama".into(),
            name: None,
            params: Some(1_000_000_000),
            context_length: Some(4096),
            block_count: Some(2),
            embedding_length: Some(64),
            head_count: Some(4),
            head_count_kv: Some(2),
            quant_label: "Q4_K_M".into(),
            has_chat_template: true,
            license: None,
            size_bytes: 1 << 20,
        },
        quality: Quality::default(),
        quality_estimated: true,
        added: "2026-01-01T00:00:00Z".into(),
        tested: None,
    }
}

#[test]
fn the_saved_list_is_checked() {
    let one = vec![fake_model("my-a", "A")];
    assert!(CustomStore::validate(&one).is_ok());
    let many: Vec<_> = (0..50).map(|i| fake_model(&format!("my-m{i}"), "M")).collect();
    assert!(CustomStore::validate(&many).is_ok());
    let too_many: Vec<_> = (0..51).map(|i| fake_model(&format!("my-m{i}"), "M")).collect();
    assert!(CustomStore::validate(&too_many).is_err());
    assert!(CustomStore::validate(&[fake_model("my-a", "A"), fake_model("my-a", "B")]).is_err(), "unique ids");
    assert!(CustomStore::validate(&[fake_model("my-a", "")]).is_err());
    assert!(CustomStore::validate(&[fake_model("my-a", &"x".repeat(81))]).is_err());
    assert!(CustomStore::validate(&[fake_model("my-a", &"x".repeat(80))]).is_ok());
    assert!(CustomStore::validate(&[fake_model("qwen3.5-9b", "A")]).is_err(), "ids start with my-");
    assert!(CustomStore::validate(&[fake_model("my-../x", "A")]).is_err());
}

#[test]
fn the_saved_list_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("custom-models.json");
    let mut store = CustomStore::load(&path);
    assert!(store.models.is_empty());
    store.models.push(fake_model("my-a", "A"));
    store.models.push(CustomModel { source: CustomSource::HuggingFace { repo: "o/r".into(), file: "f.gguf".into() }, ..fake_model("my-b", "B") });
    store.save().unwrap();
    let json = std::fs::read_to_string(&path).unwrap();
    assert!(json.contains("\"type\": \"hugging_face\"") && json.contains("\"type\": \"file\""), "{json}");
    assert_eq!(CustomStore::load(&path).models, store.models);
    // No temp files left behind.
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}

// ---------- links, against a local stand-in for Hugging Face ----------

const KEY: &str = "test-org/Fake-GGUF/dir/fake-Q4_K_M.gguf";
const LINK: &str = "https://huggingface.co/test-org/Fake-GGUF/resolve/main/dir/fake-Q4_K_M.gguf";

fn models_dir(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("models")
}

fn downloaded_file(dir: &tempfile::TempDir, id: &str) -> PathBuf {
    models_dir(dir).join(id).join("dir").join("fake-Q4_K_M.gguf")
}

#[tokio::test]
async fn link_preview_reads_size_and_license_and_explains_gated_and_missing() {
    let hub = FakeHub::start().await;
    let body = Arc::new(tiny_gguf(1_500_000, Some("mit")));
    hub.set(|s| {
        s.files.insert(KEY.into(), body.clone());
        s.license = Some("apache-2.0".into());
    });
    let dir = data_dir(false).unwrap();
    let h = Harness::open(hub_config(&dir, &hub)).await.unwrap();

    let p = h.preview_model_link(LINK).await.unwrap();
    assert_eq!(p.size_bytes, body.len() as u64);
    assert_eq!(p.license.as_deref(), Some("apache-2.0"));
    assert_eq!(p.source, CustomSource::HuggingFace { repo: "test-org/Fake-GGUF".into(), file: "dir/fake-Q4_K_M.gguf".into() });
    assert_eq!(p.info.quant_label, "Q4_K_M", "guessed from the file name");
    assert!(p.fit.fits() && !p.already_added);
    assert!(p.warnings.iter().any(|w| w.contains("after it is downloaded")), "{:?}", p.warnings);
    // The short form works too.
    assert_eq!(h.preview_model_link("test-org/Fake-GGUF/dir/fake-Q4_K_M.gguf").await.unwrap().size_bytes, p.size_bytes);
    let log = hub.log();
    assert!(log.iter().any(|(m, path, _)| m == "HEAD" && path == "test-org/Fake-GGUF/resolve/main/dir/fake-Q4_K_M.gguf"));
    assert!(log.iter().any(|(m, path, _)| m == "GET" && path == "api/models/test-org/Fake-GGUF"));
    assert!(log.iter().all(|(m, ..)| m != "GET" || !m.is_empty()));
    assert!(!log.iter().any(|(m, path, _)| m == "GET" && path.contains("resolve")), "a preview downloads nothing");

    hub.set(|s| {
        s.gated.insert(KEY.into());
    });
    let gated = format!("{:#}", h.preview_model_link(LINK).await.unwrap_err());
    assert!(gated.contains("gated"), "{gated}");
    let missing = format!("{:#}", h.preview_model_link("https://huggingface.co/test-org/Fake-GGUF/resolve/main/nope.gguf").await.unwrap_err());
    assert!(missing.contains("does not have that file"), "{missing}");
    // Bad links never reach the network.
    let before = hub.log().len();
    for bad in ["https://evil.example/test-org/Fake-GGUF/resolve/main/x.gguf", "https://huggingface.co.evil.example/a/b/resolve/main/x.gguf", "a/b/c.txt", ""] {
        assert!(h.preview_model_link(bad).await.is_err(), "{bad}");
    }
    assert_eq!(hub.log().len(), before);
}

#[tokio::test]
async fn link_download_adds_the_model_and_delete_download_decides_the_file() {
    let hub = FakeHub::start().await;
    hub.set(|s| {
        s.files.insert(KEY.into(), Arc::new(tiny_gguf(1_500_000, Some("mit"))));
        s.license = Some("mit".into());
    });
    let dir = data_dir(false).unwrap();
    let h = Harness::open(hub_config(&dir, &hub)).await.unwrap();
    let rec = Recorder::default();

    let model = h.add_model_link(LINK, None, rec.sink(), CancellationToken::new()).await.unwrap();
    assert!(model.id.starts_with("my-fake-q4-k-m-"), "{}", model.id);
    assert_eq!(model.name, "Fake Hub Model", "the model's own name");
    assert_eq!(model.info.architecture, "llama");
    assert_eq!(model.info.context_length, Some(8192));
    let file = downloaded_file(&dir, &model.id);
    assert!(file.is_file(), "{}", file.display());
    assert!(rec.all().iter().any(|e| matches!(e, HarnessEvent::Download { progress } if progress.model_id == model.id)));
    let mine = h.installed().into_iter().find(|m| m.model_id == model.id).expect("installed");
    assert_eq!((mine.source, mine.path.clone()), (InstallSource::Harness, file.clone()));
    let again = h.add_model_link(LINK, None, rec.sink(), CancellationToken::new()).await.unwrap_err();
    assert!(format!("{again:#}").contains("already added"));

    // Removing without delete_download keeps the file; with it, the folder goes.
    h.remove_custom_model(&model.id, false).await.unwrap();
    assert!(file.is_file(), "kept");
    let model = h.add_model_link(LINK, Some("  Hub copy ".into()), rec.sink(), CancellationToken::new()).await.unwrap();
    assert_eq!(model.name, "Hub copy");
    h.remove_custom_model(&model.id, true).await.unwrap();
    assert!(!models_dir(&dir).join(&model.id).exists(), "the downloaded folder is gone");
    assert!(h.custom_models().is_empty());
}

#[tokio::test]
async fn a_stopped_link_download_resumes() {
    let hub = FakeHub::start().await;
    let body = Arc::new(tiny_gguf(1_500_000, None));
    hub.set(|s| {
        s.files.insert(KEY.into(), body.clone());
        s.drop_after = Some(600_000);
    });
    let dir = data_dir(false).unwrap();
    let h = Harness::open(hub_config(&dir, &hub)).await.unwrap();
    let sink: harness_core::harness::EventSink = Arc::new(|_| {});

    // The connection drops after 600 KB; whether the first call fails or the
    // store resumes by itself, the end result must be the whole file.
    let first = h.add_model_link(LINK, None, sink.clone(), CancellationToken::new()).await;
    let model = match first {
        Ok(model) => model,
        Err(e) => {
            println!("first try stopped: {e:#}");
            assert!(h.custom_models().is_empty());
            h.add_model_link(LINK, None, sink, CancellationToken::new()).await.unwrap()
        }
    };
    let got = std::fs::read(downloaded_file(&dir, &model.id)).unwrap();
    assert_eq!(got.as_slice(), body.as_slice(), "byte for byte");
    let ranges: Vec<_> = hub.log().into_iter().filter(|(m, _, r)| m == "GET" && r.is_some()).collect();
    assert!(!ranges.is_empty(), "the second try asked only for the rest: {:?}", hub.log());
}

#[tokio::test]
async fn a_download_that_is_not_a_model_is_removed() {
    let hub = FakeHub::start().await;
    hub.set(|s| {
        s.files.insert(KEY.into(), Arc::new(vec![b'z'; 2 << 20]));
    });
    let dir = data_dir(false).unwrap();
    let h = Harness::open(hub_config(&dir, &hub)).await.unwrap();
    let err = h.add_model_link(LINK, None, Arc::new(|_| {}), CancellationToken::new()).await.unwrap_err();
    assert!(format!("{err:#}").contains("This is not a GGUF model file"), "{err:#}");
    assert!(format!("{err:#}").contains("removed"));
    assert!(h.custom_models().is_empty());
    let left: Vec<_> = std::fs::read_dir(models_dir(&dir)).map(|r| r.flatten().collect()).unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

// ---------- live ----------

#[tokio::test]
async fn live_test_model_and_respond_with_a_custom_model() {
    let _turn = LIVE.lock().await;
    let dir = data_dir(false).unwrap();
    let Some(link) = link_dev_model(&dir) else { return };
    let Some(server) = llama_server() else { return };
    let cfg = HarnessConfig { llama_server: Some(server), ..config(&dir, Some("mac-16gb")) };
    let h = Harness::open(cfg).await.unwrap();
    let model = h.add_model_file(&link, Some("Live 2B".into())).unwrap();

    let rec = Recorder::default();
    let result = h.test_model(&model.id, rec.sink()).await.unwrap();
    println!("test_model: {result:?}");
    assert!(result.ok, "{:?}", result.error);
    assert!(result.decode_tps.is_some_and(|t| t > 0.0), "{result:?}");
    assert_eq!(h.custom_models()[0].tested.as_ref(), Some(&result));

    let rec = Recorder::default();
    let req = RespondRequest { text: "Name the capital of France in one word.".into(), ..Default::default() };
    let reply = h.respond(req, Arc::new(DenyAll), rec.sink(), CancellationToken::new()).await.expect("an answer");
    h.shutdown().await;
    assert_eq!(reply.model_id, model.id);
    assert_eq!(reply.model_name, "Live 2B");
    assert!(!reply.text.trim().is_empty());
    println!("answer: {}", reply.text.trim());
}
