//! Hugging Face link reading, quality estimates and the catalog entry made for
//! an added model.

use harness_core::catalog::{Capability, Catalog};
use harness_core::custom::{estimate_quality, parse_hf_link, to_entry, CustomModel, CustomSource, GgufInfo};

fn ok(text: &str) -> (String, String) {
    let r = parse_hf_link(text).unwrap_or_else(|e| panic!("{text}: {e:#}"));
    (r.repo, r.file)
}

#[test]
fn links_that_are_accepted() {
    let want = ("org/Repo-GGUF".to_string(), "Model-Q4_K_M.gguf".to_string());
    assert_eq!(ok("https://huggingface.co/org/Repo-GGUF/resolve/main/Model-Q4_K_M.gguf"), want);
    assert_eq!(ok("https://huggingface.co/org/Repo-GGUF/blob/main/Model-Q4_K_M.gguf"), want);
    assert_eq!(ok("  https://huggingface.co/org/Repo-GGUF/resolve/abc123/Model-Q4_K_M.gguf?download=true#x  "), want);
    assert_eq!(ok("org/Repo-GGUF/Model-Q4_K_M.gguf"), want);
    assert_eq!(ok("https://huggingface.co/org/Repo-GGUF/resolve/main/sub/dir/Model.GGUF").1, "sub/dir/Model.GGUF");
    assert_eq!(ok("https://huggingface.co/org/Repo-GGUF/resolve/main/My%20Model.gguf").1, "My Model.gguf");
    assert_eq!(ok("org/Repo/a/b.gguf"), ("org/Repo".to_string(), "a/b.gguf".to_string()));
}

#[test]
fn links_that_are_refused() {
    for bad in [
        "",
        "   ",
        // other hosts, look-alikes, wrong scheme, tricks in the address
        "https://example.com/org/repo/resolve/main/m.gguf",
        "https://hf.co/org/repo/resolve/main/m.gguf",
        "https://huggingface.co.evil.com/org/repo/resolve/main/m.gguf",
        "https://evilhuggingface.co/org/repo/resolve/main/m.gguf",
        "https://huggingface.co@evil.com/org/repo/resolve/main/m.gguf",
        "https://user:pw@huggingface.co/org/repo/resolve/main/m.gguf",
        "https://huggingface.co:8443/org/repo/resolve/main/m.gguf",
        "http://huggingface.co/org/repo/resolve/main/m.gguf",
        "ftp://huggingface.co/org/repo/resolve/main/m.gguf",
        "file:///etc/passwd",
        "https://www.huggingface.co/org/repo/resolve/main/m.gguf",
        "//huggingface.co/org/repo/resolve/main/m.gguf",
        // not a gguf
        "https://huggingface.co/org/repo/resolve/main/model.safetensors",
        "https://huggingface.co/org/repo/resolve/main/m.gguf.txt",
        "org/repo/model.bin",
        // dots and slashes
        "https://huggingface.co/org/repo/resolve/main/../secret.gguf",
        "https://huggingface.co/org/repo/resolve/main/%2e%2e/secret.gguf",
        "https://huggingface.co/org/repo/resolve/main/a/%2E%2E/b.gguf",
        "https://huggingface.co/org/repo/resolve/main/a%2Fb.gguf",
        "https://huggingface.co/org/repo/resolve/main/a%5Cb.gguf",
        "https://huggingface.co/org/repo/resolve/main/%zz.gguf",
        "org/repo/../m.gguf",
        "../org/m.gguf",
        "org/../m.gguf",
        "org/repo/./m.gguf",
        "org/repo//m.gguf",
        "/org/repo/m.gguf",
        "org\\repo\\m.gguf",
        // not pointing at a file
        "https://huggingface.co/org/repo",
        "https://huggingface.co/org/repo/tree/main",
        "https://huggingface.co/org/repo/resolve/main",
        "https://huggingface.co/api/models/org/repo/resolve/main/m.gguf",
        "org/m.gguf",
        "m.gguf",
        "org/re po/m.gguf",
        "org/repo/m?.gguf",
    ] {
        let r = parse_hf_link(bad);
        assert!(r.is_err(), "{bad:?} was accepted as {r:?}");
    }
}

#[test]
fn error_messages_are_plain() {
    for bad in ["https://example.com/a/b/resolve/main/m.gguf", "org/repo/model.bin", "", "https://huggingface.co/org/repo"] {
        let msg = format!("{:#}", parse_hf_link(bad).unwrap_err());
        assert!(!msg.contains("Url") && !msg.contains("ParseError") && !msg.contains("panicked"), "{msg}");
    }
}

fn info(params: Option<u64>, size: u64) -> GgufInfo {
    GgufInfo {
        architecture: "llama".into(),
        name: None,
        params,
        context_length: Some(8192),
        block_count: Some(32),
        embedding_length: Some(4096),
        head_count: Some(32),
        head_count_kv: Some(8),
        quant_label: "Q4_K_M".into(),
        has_chat_template: true,
        license: Some("apache-2.0".into()),
        size_bytes: size,
    }
}

fn model(info: GgufInfo) -> CustomModel {
    CustomModel {
        id: "my-x-123456".into(),
        name: "X".into(),
        source: CustomSource::File { path: "/models/x.gguf".into() },
        info,
        quality: Default::default(),
        quality_estimated: true,
        added: "2026-01-01T00:00:00Z".into(),
        tested: None,
    }
}

#[test]
fn quality_follows_size_and_stays_in_range() {
    let catalog = Catalog::embedded();
    let small = estimate_quality(0.5, &catalog);
    let mid = estimate_quality(7.0, &catalog);
    let big = estimate_quality(70.0, &catalog);
    let huge = estimate_quality(10_000.0, &catalog);
    // Below the smallest curated model and above the biggest, the scores stay put.
    let smallest = catalog.get("qwen3.5-2b").unwrap();
    let biggest = catalog.get("gpt-oss-120b").unwrap();
    assert_eq!(small.general, smallest.quality.general);
    assert_eq!(huge.general, biggest.quality.general);
    // Between two sizes it lies between their scores (35B and 117B here).
    let (lo, hi) = (catalog.get("qwen3.6-35b-a3b").unwrap(), biggest);
    let (a, b) = (lo.quality.general.min(hi.quality.general), lo.quality.general.max(hi.quality.general));
    assert!(big.general >= a - 0.01 && big.general <= b + 0.01, "{big:?}");
    assert!(mid.general > 0.0);
    for q in [small, mid, big] {
        for v in [q.general, q.coding, q.tool_use, q.reasoning, q.long_context] {
            assert!((0.0..=100.0).contains(&v), "{q:?}");
        }
        assert_eq!(q.vision, 0.0);
    }
    // Exactly at a curated model's size: its own score (when it is alone at that size).
    let curated: Vec<_> = catalog.curated().filter(|m| !m.is_router_only()).collect();
    let nine = curated.iter().find(|m| m.id == "qwen3.5-9b").unwrap();
    let same_size = curated.iter().filter(|m| (m.params_b - nine.params_b).abs() < 1e-6).count();
    if same_size == 1 {
        assert!((estimate_quality(nine.params_b, &catalog).general - nine.quality.general).abs() < 0.01);
    }
    // Garbage in, no panic.
    let _ = estimate_quality(0.0, &catalog);
    let _ = estimate_quality(f32::NAN, &catalog);
    let _ = estimate_quality(-3.0, &catalog);
}

#[test]
fn the_entry_made_for_an_added_model() {
    let mut m = model(info(Some(7_000_000_000), 4_400_000_000));
    let e = to_entry(&m);
    assert_eq!(e.id, "my-x-123456");
    assert!(e.curated && e.capabilities == [Capability::Chat, Capability::Code]);
    assert_eq!(e.sources, ["added by you"]);
    assert_eq!(e.license.id, "apache-2.0");
    assert!((e.params_b - 7.0).abs() < 1e-3);
    assert_eq!(e.context_max, 8192);
    // 2 x 8 kv heads x (4096 / 32) x 2 bytes x 32 layers
    assert_eq!(e.kv.bytes_per_token, 2 * 8 * 128 * 2 * 32);
    let f = e.default_file();
    assert_eq!((f.local_path.as_deref(), f.size_bytes, f.quant.as_str()), (Some("/models/x.gguf"), 4_400_000_000, "Q4_K_M"));
    assert!(e.mmproj.is_none());

    // A downloaded one has no local path and its repo and file.
    m.source = CustomSource::HuggingFace { repo: "o/r".into(), file: "d/x.gguf".into() };
    let f = to_entry(&m).files[0].clone();
    assert_eq!((f.local_path, f.hf_repo.as_str(), f.hf_file.as_str()), (None, "o/r", "d/x.gguf"));

    // Missing metadata gives cautious defaults, never zero.
    let bare = GgufInfo { params: None, block_count: None, embedding_length: None, head_count: None, head_count_kv: None, context_length: None, license: None, ..info(None, 4_000_000_000) };
    let e = to_entry(&model(bare));
    assert!(e.kv.bytes_per_token >= 32 * 1024);
    assert!(e.params_b > 1.0);
    assert_eq!(e.context_max, 4096);
    assert_eq!(e.license.id, "unknown");
}

#[test]
fn local_path_is_skipped_when_absent_and_round_trips_when_present() {
    let e = to_entry(&model(info(Some(1_000_000_000), 600_000_000)));
    let json = serde_json::to_string(&e).unwrap();
    assert!(json.contains("local_path"));
    let back: harness_core::ModelEntry = serde_json::from_str(&json).unwrap();
    assert_eq!(back, e);
    let builtin = serde_json::to_string(Catalog::embedded().get("qwen3.5-2b").unwrap()).unwrap();
    assert!(!builtin.contains("local_path"), "built-in models do not carry the field");
}

/// A link copied without its "https://" is still read as a link, not as
/// "huggingface.co/<org>/<file path>".
#[test]
fn a_link_without_https_is_read_as_a_link() {
    let r = parse_hf_link("huggingface.co/Qwen/Qwen3-GGUF/resolve/main/Qwen3-Q4_K_M.gguf").unwrap();
    assert_eq!((r.repo.as_str(), r.file.as_str()), ("Qwen/Qwen3-GGUF", "Qwen3-Q4_K_M.gguf"));
    let r = parse_hf_link("HuggingFace.co/Qwen/Qwen3-GGUF/blob/main/Qwen3-Q4_K_M.gguf").unwrap();
    assert_eq!(r.repo, "Qwen/Qwen3-GGUF");
}
