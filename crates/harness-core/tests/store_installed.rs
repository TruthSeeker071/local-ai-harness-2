//! Finding installed models: our folder, fake LM Studio and Hugging Face cache
//! trees, exact-size matching, projectors beside the weights, and `remove`.

use harness_core::catalog::{Capability, Catalog, KvSpec, License, ModelEntry, ModelFile, Quality};
use harness_core::store::{InstallSource, InstalledModel, ModelStore};
use std::path::{Path, PathBuf};

fn model_file(quant: &str, repo: &str, name: &str, size: u64) -> ModelFile {
    ModelFile {
        quant: quant.into(),
        bits: 4.8,
        size_bytes: size,
        hf_repo: repo.into(),
        hf_file: name.into(),
        sha256: None,
        local_path: None,
    }
}

fn entry(id: &str, files: Vec<ModelFile>, mmproj: Option<ModelFile>) -> ModelEntry {
    ModelEntry {
        id: id.into(),
        name: id.into(),
        family: "test".into(),
        vendor: "test".into(),
        params_b: 1.0,
        active_params_b: None,
        context_max: 4096,
        kv: KvSpec::default(),
        capabilities: vec![Capability::Chat],
        quality: Quality::default(),
        license: License {
            id: "MIT".into(),
            name: "MIT".into(),
            url: "https://opensource.org/license/mit".into(),
            commercial_use: true,
            notes: None,
        },
        files,
        mmproj,
        roles: vec![],
        curated: true,
        thinking_toggle: false,
        released: None,
        sources: vec![],
    }
}

fn write(path: &Path, len: u64) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![7u8; len as usize]).unwrap();
}

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    lmstudio: PathBuf,
    lmstudio_legacy: PathBuf,
    hub: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        Fixture {
            root: base.join("models"),
            lmstudio: base.join("lmstudio").join("models"),
            lmstudio_legacy: base.join("cache").join("lm-studio").join("models"),
            hub: base.join("hf").join("hub"),
            _tmp: tmp,
        }
    }

    fn store(&self) -> ModelStore {
        ModelStore::new(self.root.clone())
            .with_external_roots(vec![self.lmstudio.clone(), self.lmstudio_legacy.clone()], self.hub.clone())
    }
}

#[test]
fn own_folder_needs_exact_size() {
    let fx = Fixture::new();
    let q4 = model_file("Q4_K_M", "org/A-GGUF", "A-Q4_K_M.gguf", 1000);
    let q8 = model_file("Q8_0", "org/A-GGUF", "A-Q8_0.gguf", 2000);
    let mp = model_file("F16", "org/A-GGUF", "mmproj-A-F16.gguf", 300);
    let e = entry("model-a", vec![q4.clone(), q8.clone()], Some(mp.clone()));
    let store = fx.store();

    assert!(store.find(&e, "Q4_K_M").is_none());
    write(&store.path_for(&e, &q4), 999);
    assert!(store.find(&e, "Q4_K_M").is_none(), "short file must not count");
    write(&store.path_for(&e, &q4), 1001);
    assert!(store.find(&e, "Q4_K_M").is_none(), "long file must not count");
    write(&store.path_for(&e, &q4), 1000);
    // A partial download is never an install.
    write(&fx.root.join("model-a").join("A-Q8_0.gguf.part"), 2000);

    let got = store.find(&e, "q4_k_m").unwrap();
    assert_eq!(
        got,
        InstalledModel {
            model_id: "model-a".into(),
            quant: "Q4_K_M".into(),
            path: fx.root.join("model-a").join("A-Q4_K_M.gguf"),
            mmproj_path: None,
            source: InstallSource::Harness,
        }
    );
    assert!(store.find(&e, "Q8_0").is_none());
    assert!(store.find(&e, "Q2_K").is_none());

    // Projector only counts with the exact size too.
    write(&store.path_for(&e, &mp), 299);
    assert_eq!(store.find(&e, "Q4_K_M").unwrap().mmproj_path, None);
    write(&store.path_for(&e, &mp), 300);
    assert_eq!(store.find(&e, "Q4_K_M").unwrap().mmproj_path, Some(store.path_for(&e, &mp)));
}

#[test]
fn lm_studio_trees_match_by_name_and_size() {
    let fx = Fixture::new();
    let file = model_file("Q4_K_M", "unsloth/B-GGUF", "B-Q4_K_M.gguf", 1500);
    let mp = model_file("F16", "unsloth/B-GGUF", "mmproj-B-F16.gguf", 200);
    let e = entry("model-b", vec![file.clone()], Some(mp.clone()));
    let store = fx.store();

    // Another publisher's re-upload with the same name: wrong size first.
    let dir = fx.lmstudio.join("lmstudio-community").join("B-GGUF");
    write(&dir.join("B-Q4_K_M.gguf"), 1499);
    assert!(store.find(&e, "Q4_K_M").is_none());
    write(&dir.join("B-Q4_K_M.gguf"), 1500);
    write(&dir.join("mmproj-B-F16.gguf"), 200);

    let got = store.find(&e, "Q4_K_M").unwrap();
    assert_eq!(got.source, InstallSource::LmStudio);
    assert_eq!(got.path, dir.join("B-Q4_K_M.gguf"));
    assert_eq!(got.mmproj_path, Some(dir.join("mmproj-B-F16.gguf")));

    // Not scanned when external lookups are off.
    assert!(fx.store().without_external().find(&e, "Q4_K_M").is_none());

    // Our own copy wins over LM Studio.
    write(&store.path_for(&e, &file), 1500);
    assert_eq!(store.find(&e, "Q4_K_M").unwrap().source, InstallSource::Harness);
}

#[test]
fn legacy_lm_studio_folder_is_scanned() {
    let fx = Fixture::new();
    let file = model_file("Q4_K_M", "org/C-GGUF", "C-Q4_K_M.gguf", 800);
    let e = entry("model-c", vec![file], None);
    let path = fx.lmstudio_legacy.join("org").join("C-GGUF").join("C-Q4_K_M.gguf");
    write(&path, 800);
    let got = fx.store().find(&e, "Q4_K_M").unwrap();
    assert_eq!((got.source, got.path), (InstallSource::LmStudio, path));
}

#[cfg(unix)]
#[test]
fn hugging_face_cache_follows_symlinks() {
    let fx = Fixture::new();
    let file = model_file("Q4_K_M", "org/D-GGUF", "D-Q4_K_M.gguf", 1200);
    let mp = model_file("F16", "org/D-GGUF", "mmproj-D-F16.gguf", 250);
    let e = entry("model-d", vec![file.clone()], Some(mp.clone()));
    let store = fx.store();

    let repo = fx.hub.join("models--org--D-GGUF");
    let blobs = repo.join("blobs");
    write(&blobs.join("aaa111"), 1200);
    write(&blobs.join("bbb222"), 250);
    // Weights in one snapshot, projector in an older one (downloaded at another revision).
    let new_snap = repo.join("snapshots").join("rev2");
    let old_snap = repo.join("snapshots").join("rev1");
    std::fs::create_dir_all(&new_snap).unwrap();
    std::fs::create_dir_all(&old_snap).unwrap();
    std::os::unix::fs::symlink("../../blobs/aaa111", new_snap.join("D-Q4_K_M.gguf")).unwrap();
    std::os::unix::fs::symlink("../../blobs/bbb222", old_snap.join("mmproj-D-F16.gguf")).unwrap();

    let got = store.find(&e, "Q4_K_M").unwrap();
    assert_eq!(got.source, InstallSource::HfCache);
    assert_eq!(got.path, new_snap.join("D-Q4_K_M.gguf"));
    assert_eq!(got.mmproj_path, Some(old_snap.join("mmproj-D-F16.gguf")));

    // A dangling symlink (blob deleted) or a wrong-size blob is not an install.
    std::fs::remove_file(blobs.join("aaa111")).unwrap();
    assert!(store.find(&e, "Q4_K_M").is_none());
    write(&blobs.join("aaa111"), 1199);
    assert!(store.find(&e, "Q4_K_M").is_none());
}

#[test]
fn installed_lists_every_complete_model_and_quant() {
    let fx = Fixture::new();
    let a4 = model_file("Q4_K_M", "org/A-GGUF", "A-Q4_K_M.gguf", 100);
    let a8 = model_file("Q8_0", "org/A-GGUF", "A-Q8_0.gguf", 200);
    let b4 = model_file("Q4_K_M", "org/B-GGUF", "B-Q4_K_M.gguf", 300);
    let c4 = model_file("Q4_K_M", "org/C-GGUF", "C-Q4_K_M.gguf", 400);
    let a = entry("model-a", vec![a4.clone(), a8.clone()], None);
    let b = entry("model-b", vec![b4.clone()], None);
    let c = entry("model-c", vec![c4.clone()], None);
    let catalog = Catalog { schema_version: 1, updated: "2026-10-01".into(), models: vec![a.clone(), b.clone(), c.clone()] };
    let store = fx.store();

    write(&store.path_for(&a, &a4), 100);
    write(&store.path_for(&a, &a8), 200);
    write(&fx.hub.join("models--org--B-GGUF").join("snapshots").join("x").join("B-Q4_K_M.gguf"), 300);
    write(&store.path_for(&c, &c4), 10); // incomplete

    let got: Vec<(String, String, InstallSource)> = store
        .installed(&catalog)
        .into_iter()
        .map(|m| (m.model_id, m.quant, m.source))
        .collect();
    assert_eq!(
        got,
        vec![
            ("model-a".to_string(), "Q4_K_M".to_string(), InstallSource::Harness),
            ("model-a".to_string(), "Q8_0".to_string(), InstallSource::Harness),
            ("model-b".to_string(), "Q4_K_M".to_string(), InstallSource::HfCache),
        ]
    );
    assert_eq!(store.without_external().installed(&catalog).len(), 2);
}

#[test]
fn remove_deletes_only_our_folder() {
    let fx = Fixture::new();
    let file = model_file("Q4_K_M", "org/E-GGUF", "E-Q4_K_M.gguf", 100);
    let e = entry("model-e", vec![file.clone()], None);
    let other = entry("model-f", vec![model_file("Q4_K_M", "org/F-GGUF", "F.gguf", 1)], None);
    let store = fx.store();

    let ours = store.path_for(&e, &file);
    let neighbour = fx.root.join("model-f").join("F.gguf");
    let lms = fx.lmstudio.join("org").join("E-GGUF").join("E-Q4_K_M.gguf");
    write(&ours, 100);
    write(&neighbour, 1);
    write(&lms, 100);

    store.remove(&e).unwrap();
    assert!(!fx.root.join("model-e").exists());
    assert!(neighbour.exists());
    assert!(lms.exists());
    // Still visible through LM Studio, and removing twice is fine.
    assert_eq!(store.find(&e, "Q4_K_M").unwrap().source, InstallSource::LmStudio);
    store.remove(&e).unwrap();
    assert!(store.find(&other, "Q4_K_M").is_some());
}

#[test]
fn version_1_folder_is_read_but_never_removed() {
    let fx = Fixture::new();
    let v1 = fx.root.parent().unwrap().join("v1").join("models");
    let q4 = model_file("Q4_K_M", "org/A-GGUF", "A-Q4_K_M.gguf", 1000);
    let e = entry("model-a", vec![q4.clone()], None);
    let shared = v1.join("model-a").join("A-Q4_K_M.gguf");
    write(&shared, 1000);
    let store = fx.store().with_shared_root(Some(v1.clone()));

    let got = store.find(&e, "Q4_K_M").unwrap();
    assert_eq!((got.source, got.path.clone()), (InstallSource::Version1, shared.clone()));
    assert_eq!(InstallSource::Version1.owner_label(), Some("Local AI Harness 1"));
    // Downloads land in our own folder, never in version 1's.
    assert_eq!(store.path_for(&e, &q4), fx.root.join("model-a").join("A-Q4_K_M.gguf"));

    store.remove(&e).unwrap();
    assert!(shared.is_file(), "removing must never touch version 1's copy");
    assert_eq!(store.find(&e, "Q4_K_M").unwrap().source, InstallSource::Version1);

    // Our own copy wins over version 1's, and removing it leaves version 1's.
    write(&store.path_for(&e, &q4), 1000);
    assert_eq!(store.find(&e, "Q4_K_M").unwrap().source, InstallSource::Harness);
    store.remove(&e).unwrap();
    assert!(shared.is_file());
    assert_eq!(store.find(&e, "Q4_K_M").unwrap().source, InstallSource::Version1);
}

#[test]
fn version_2_models_folder_is_never_version_1s() {
    // Unless overridden for tests, models_dir is inside version 2's data folder.
    if std::env::var_os("LAH_MODELS_DIR").is_none() {
        let own = harness_core::paths::models_dir();
        assert!(own.starts_with(harness_core::paths::app_data_dir()), "{own:?}");
        assert!(!own.to_string_lossy().contains(harness_core::paths::V1_APP_ID), "{own:?}");
    }
}
