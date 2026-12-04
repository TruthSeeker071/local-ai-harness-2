//! The JSON the UI reads for "bring your own model" (app/src/backend/v2types.ts):
//! every field name and the tagged source shape, so a Rust rename breaks here
//! instead of silently in the app.

use harness_core::catalog::Quality;
use harness_core::custom::{CustomModel, CustomPreview, CustomSource, GgufInfo, TestResult};
use harness_core::memory::FitVerdict;
use serde_json::Value;

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().expect("an object").keys().cloned().collect();
    k.sort();
    k
}

fn sorted(names: &[&str]) -> Vec<String> {
    let mut k: Vec<String> = names.iter().map(|s| (*s).to_string()).collect();
    k.sort();
    k
}

fn info() -> GgufInfo {
    GgufInfo {
        architecture: "qwen35".into(),
        name: Some("Qwen".into()),
        params: Some(2_000_000_000),
        context_length: Some(4096),
        block_count: Some(24),
        embedding_length: Some(2048),
        head_count: Some(16),
        head_count_kv: Some(4),
        quant_label: "Q4_K_M".into(),
        has_chat_template: true,
        license: None,
        size_bytes: 1234,
    }
}

#[test]
fn gguf_info_quality_and_test_result_fields() {
    let v = serde_json::to_value(info()).unwrap();
    assert_eq!(
        keys(&v),
        sorted(&[
            "architecture", "name", "params", "context_length", "block_count", "embedding_length", "head_count",
            "head_count_kv", "quant_label", "has_chat_template", "license", "size_bytes",
        ])
    );
    assert_eq!(v["license"], Value::Null, "missing values are null, not left out");

    let q = serde_json::to_value(Quality::default()).unwrap();
    assert_eq!(keys(&q), sorted(&["general", "coding", "tool_use", "reasoning", "vision", "long_context"]));

    let t = serde_json::to_value(TestResult { ok: false, decode_tps: None, error: Some("x".into()), at: "now".into() }).unwrap();
    assert_eq!(keys(&t), sorted(&["ok", "decode_tps", "error", "at"]));
    assert_eq!(t["decode_tps"], Value::Null);
}

#[test]
fn sources_are_tagged_by_type() {
    let f = serde_json::to_value(CustomSource::File { path: "/a.gguf".into() }).unwrap();
    assert_eq!(f, serde_json::json!({"type": "file", "path": "/a.gguf"}));
    let h = serde_json::to_value(CustomSource::HuggingFace { repo: "o/r".into(), file: "f.gguf".into() }).unwrap();
    assert_eq!(h, serde_json::json!({"type": "hugging_face", "repo": "o/r", "file": "f.gguf"}));
}

#[test]
fn custom_model_and_preview_fields() {
    let m = CustomModel {
        id: "my-q-1".into(),
        name: "Q".into(),
        source: CustomSource::File { path: "/a.gguf".into() },
        info: info(),
        quality: Quality::default(),
        quality_estimated: true,
        added: "2026-12-01T00:00:00Z".into(),
        tested: None,
    };
    let v = serde_json::to_value(&m).unwrap();
    assert_eq!(
        keys(&v),
        sorted(&["id", "name", "source", "info", "quality", "quality_estimated", "added", "tested"])
    );
    assert_eq!(v["tested"], Value::Null);
    let back: CustomModel = serde_json::from_value(v).unwrap();
    assert_eq!(back, m);

    let p = CustomPreview {
        source: m.source.clone(),
        info: info(),
        suggested_name: "Q".into(),
        fit: FitVerdict::NoFit,
        fit_explain: "x".into(),
        est_tokens_per_sec: None,
        quality: Quality::default(),
        warnings: vec![],
        license: None,
        size_bytes: 1,
        already_added: false,
    };
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(
        keys(&v),
        sorted(&[
            "source", "info", "suggested_name", "fit", "fit_explain", "est_tokens_per_sec", "quality", "warnings",
            "license", "size_bytes", "already_added",
        ])
    );
    assert_eq!(v["fit"], "no_fit");
}
