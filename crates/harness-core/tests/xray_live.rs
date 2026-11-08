//! `xray` against the real `lah-brain` and Qwen 3.5 2B. Skipped (with a
//! note) when the tool or the model is missing. The tool: `LAH_BRAIN`, else
//! the dev build in app/src-tauri/binaries (scripts/build-brain.sh).

mod harness_support;

use harness_core::xray::{build_dial, scan, DialBuildRequest, ScanChat, ScanRequest};
use harness_support::dev_model;
use std::path::PathBuf;

fn brain_tool() -> Option<PathBuf> {
    let path = std::env::var_os("LAH_BRAIN").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/src-tauri/binaries/lah-brain-aarch64-apple-darwin")
    });
    if path.is_file() {
        Some(path)
    } else {
        eprintln!("note: lah-brain not found (run scripts/build-brain.sh), skipping live test");
        None
    }
}

fn france() -> ScanChat {
    ScanChat { user: "Complete the sentence: The capital of France is".into(), answer_so_far: String::new(), thinking: false }
}

#[tokio::test]
async fn live_scan_finds_paris_in_later_layers() {
    let (Some(tool), Some(model)) = (brain_tool(), dev_model()) else { return };
    let req = ScanRequest {
        model_path: model,
        text: String::new(),
        positions: None,
        top_k: 5,
        gpu_layers: -1,
        dials: vec![],
        chat: Some(france()),
    };
    let out = scan(&tool, &req).await.unwrap();
    assert_eq!(out.n_layers, 24);
    assert_eq!(out.n_embd, 2048);
    assert_eq!(out.activity.len(), 24);
    assert!(out.activity.iter().all(|row| row.len() == out.tokens.len() - out.activity_from));
    assert!(out.activity.iter().flatten().all(|a| (0.0..=1.0).contains(a)));
    assert_eq!(out.lens.len(), 1);
    let lens = &out.lens[0];
    assert_eq!(lens.token_index, out.tokens.len() - 1, "the default position is the last token");
    assert_eq!(lens.layers.len(), 24);
    let paris_at = |l: usize| lens.layers[l].top.iter().any(|g| g.text.trim().eq_ignore_ascii_case("paris") || g.text == "巴黎");
    let first = (0..24).find(|&l| paris_at(l)).expect("Paris never appears in the layer guesses");
    assert!(first >= 12, "Paris should emerge in the later layers, not at layer {first}");
    assert!(paris_at(23), "Paris should still be among the last layer's guesses");
    assert!(!out.notes.is_empty());
}

#[tokio::test]
async fn live_dial_build_then_scan_with_it() {
    let (Some(tool), Some(model)) = (brain_tool(), dev_model()) else { return };
    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("cheerful.gguf");
    let req = DialBuildRequest {
        model_path: model.clone(),
        positive: vec![
            "What a wonderful morning, I feel so happy!".into(),
            "The sun is shining and everyone is smiling.".into(),
            "I love this, it is the best day ever!".into(),
        ],
        negative: vec![
            "Everything is grey and nothing ever gets better.".into(),
            "I feel tired, sad and alone today.".into(),
            "It is a miserable, hopeless day.".into(),
        ],
        out_path: out_path.clone(),
        gpu_layers: -1,
    };
    let built = build_dial(&tool, &req).await.unwrap();
    assert_eq!(built.n_layers, 24);
    assert_eq!(built.layer_strength.len(), 24);
    assert!(built.layer_start >= 1 && built.layer_start <= built.layer_end && built.layer_end < 23, "{built:?}");
    assert!(built.recommended_strength > 0.0 && built.recommended_strength <= 4.0, "{built:?}");
    let bytes = std::fs::read(&out_path).unwrap();
    assert_eq!(&bytes[..4], b"GGUF");

    // The dial file loads back into a scan, which says the dials were on.
    let scan_req = ScanRequest {
        model_path: model,
        text: String::new(),
        positions: None,
        top_k: 3,
        gpu_layers: -1,
        dials: vec![(out_path, built.recommended_strength)],
        chat: Some(france()),
    };
    let out = scan(&tool, &scan_req).await.unwrap();
    assert!(out.notes.iter().any(|n| n.contains("Brain dials were on")), "{:?}", out.notes);
}
