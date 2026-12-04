//! Part B: catalog data and loader tests.

use harness_core::TaskKind;
use harness_core::catalog::{Capability, Catalog, EMBEDDED_JSON, RefreshOutcome, Role};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const REQUIRED_IDS: [&str; 8] = [
    "gemma-4-e2b",
    "qwen3.5-2b",
    "qwen3.5-4b",
    "qwen3.5-9b",
    "qwen3-14b",
    "qwen3.6-27b",
    "qwen3.6-35b-a3b",
    "arch-router-1.5b",
];

/// The embedded catalog with its `updated` date replaced, as JSON.
fn embedded_with_date(date: &str) -> String {
    let mut c = Catalog::embedded();
    c.updated = date.to_string();
    serde_json::to_string(&c).unwrap()
}

#[test]
fn catalog_embedded_parses() {
    let c = Catalog::from_json(EMBEDDED_JSON).expect("embedded catalog is valid");
    assert_eq!(c.schema_version, harness_core::catalog::SCHEMA_VERSION);
    assert!(c.models.len() >= 12, "expected 12-15 models, got {}", c.models.len());
    assert!(c.models.len() <= 15, "expected 12-15 models, got {}", c.models.len());
}

#[test]
fn catalog_required_ids_present() {
    let c = Catalog::embedded();
    for id in REQUIRED_IDS {
        assert!(c.get(id).is_some(), "missing required model {id}");
    }
}

#[test]
fn catalog_ids_unique() {
    let c = Catalog::embedded();
    let mut seen = HashSet::new();
    for m in &c.models {
        assert!(seen.insert(m.id.clone()), "duplicate id {}", m.id);
    }
}

#[test]
fn catalog_sorted_by_params() {
    let c = Catalog::embedded();
    for w in c.models.windows(2) {
        assert!(w[0].params_b <= w[1].params_b, "{} before {}", w[0].id, w[1].id);
    }
}

#[test]
fn catalog_weight_files_are_real() {
    let c = Catalog::embedded();
    for m in &c.models {
        assert!(!m.files.is_empty(), "{} has no files", m.id);
        for f in &m.files {
            assert!(
                f.size_bytes > 100_000_000,
                "{} {} is only {} bytes",
                m.id,
                f.hf_file,
                f.size_bytes
            );
            assert!(f.hf_file.ends_with(".gguf"), "{} {} is not a GGUF", m.id, f.hf_file);
            let sha = f.sha256.as_deref().unwrap_or_default();
            assert!(
                sha.len() == 64 && sha.chars().all(|ch| ch.is_ascii_hexdigit()),
                "{} {} sha256 {sha:?}",
                m.id,
                f.hf_file
            );
        }
    }
}

#[test]
fn catalog_dev_model_matches_disk_size() {
    // ARCHITECTURE.md: unsloth/Qwen3.5-2B-GGUF Q4_K_M is 1,280,835,840 bytes on disk.
    let c = Catalog::embedded();
    let f = c.get("qwen3.5-2b").unwrap().file("Q4_K_M").unwrap();
    assert_eq!(f.size_bytes, 1_280_835_840);
}

#[test]
fn catalog_vision_models_have_mmproj() {
    let c = Catalog::embedded();
    for m in &c.models {
        if m.has(Capability::Vision) {
            let p = m
                .mmproj
                .as_ref()
                .unwrap_or_else(|| panic!("{} is vision without mmproj", m.id));
            assert!(
                p.size_bytes > 100_000_000,
                "{} mmproj is only {} bytes",
                m.id,
                p.size_bytes
            );
            assert!(m.quality_for(TaskKind::Vision) > 0.0, "{} vision quality is 0", m.id);
        } else {
            assert_eq!(m.quality_for(TaskKind::Vision), 0.0, "{} cannot see images", m.id);
        }
    }
}

#[test]
fn catalog_quality_in_range() {
    let c = Catalog::embedded();
    for m in &c.models {
        let q = m.quality;
        for v in [q.general, q.coding, q.tool_use, q.reasoning, q.vision, q.long_context] {
            assert!((0.0..=100.0).contains(&v), "{} quality {v}", m.id);
        }
        for t in TaskKind::ALL {
            let v = m.quality_for(t);
            assert!((0.0..=100.0).contains(&v), "{} {t} quality {v}", m.id);
        }
    }
}

#[test]
fn catalog_every_model_has_sources_and_license() {
    let c = Catalog::embedded();
    for m in &c.models {
        assert!(!m.sources.is_empty(), "{} has no sources", m.id);
        assert!(m.license.url.starts_with("https://"), "{} license url", m.id);
        assert!(m.context_max >= 8192, "{} context_max {}", m.id, m.context_max);
        assert!(m.kv.bytes_per_token > 0, "{} has no KV cost", m.id);
    }
}

#[test]
fn catalog_arch_router_is_router_only() {
    let c = Catalog::embedded();
    let r = c.get("arch-router-1.5b").unwrap();
    assert!(r.has_role(Role::Router));
    assert!(r.is_router_only());
    assert!(!r.curated);
    assert!(
        !r.license.commercial_use,
        "Arch-Router license restricts commercial use"
    );
    for t in TaskKind::ALL {
        assert_eq!(r.quality_for(t), 0.0, "router scored {t}");
    }
}

#[test]
fn catalog_roles_cover_lead_and_helper() {
    let c = Catalog::embedded();
    let helpers: Vec<_> = c
        .curated()
        .filter(|m| m.has_role(Role::Helper))
        .map(|m| m.id.as_str())
        .collect();
    assert!((2..=3).contains(&helpers.len()), "helpers: {helpers:?}");
    for id in &helpers {
        let m = c.get(id).unwrap();
        assert!(
            m.params_b < 5.0 && m.has(Capability::ToolUse),
            "{id} is not a small tool-capable helper"
        );
    }
    assert!(c.curated().filter(|m| m.has_role(Role::Lead)).count() >= 3);
}

#[test]
fn catalog_quality_for_maps_tasks() {
    let c = Catalog::embedded();
    let m = c.get("qwen3.5-9b").unwrap();
    let q = m.quality;
    assert_eq!(m.quality_for(TaskKind::Chat), q.general);
    assert_eq!(m.quality_for(TaskKind::Code), q.coding);
    assert_eq!(m.quality_for(TaskKind::Vision), q.vision);
    assert_eq!(m.quality_for(TaskKind::LongDocument), q.long_context);
    assert_eq!(m.quality_for(TaskKind::Reasoning), q.reasoning);
    let research = 0.4 * q.tool_use + 0.3 * q.reasoning + 0.3 * q.general;
    assert!((m.quality_for(TaskKind::Research) - research).abs() < 1e-4);

    // Vision needs the projector file, not just the capability.
    let mut no_proj = m.clone();
    no_proj.mmproj = None;
    assert_eq!(no_proj.quality_for(TaskKind::Vision), 0.0);
}

#[test]
fn catalog_qwen35_2b_kv_matches_llama_cpp() {
    // Measured 2026-10-08 with llama-server 0.6.0 (build 11429) on the dev model,
    // `-c 8192 -np 1`: "llama_kv_cache: size = 96.00 MiB (8192 cells, 6 layers)" and
    // "llama_memory_recurrent: size = 19.27 MiB, R (f32): 1.27 MiB, S (f32): 18.00 MiB".
    let c = Catalog::embedded();
    let kv = c.get("qwen3.5-2b").unwrap().kv;
    assert_eq!(kv.bytes_per_token * 8192, 96 * 1024 * 1024);
    let ssm = 18 * 16 * 128 * 128 * 4; // S: 18 linear layers, 16 value heads, 128x128 f32
    let conv = 18 * 3 * 6144 * 4; // R: 18 layers, (kernel 4 - 1) x conv_dim 6144, f32
    assert_eq!(ssm, 18 * 1024 * 1024);
    assert_eq!(kv.state_bytes_per_seq, ssm + conv);
    assert_eq!(format!("{:.2}", kv.state_bytes_per_seq as f64 / 1048576.0), "19.27");
}

#[test]
fn catalog_from_json_collects_all_problems() {
    let mut c = Catalog::embedded();
    c.schema_version = 99;
    let dup = c.models[0].clone();
    c.models.push(dup);
    c.models[1].files.clear();
    c.models[2].files[0].size_bytes = 0;
    let err = Catalog::from_json(&serde_json::to_string(&c).unwrap())
        .unwrap_err()
        .to_string();
    assert!(err.contains("schema_version is 99"), "{err}");
    assert!(err.contains("duplicate id"), "{err}");
    assert!(err.contains("no weight files"), "{err}");
    assert!(err.contains("size 0"), "{err}");
    assert!(err.contains("4 problems"), "{err}");

    assert!(Catalog::from_json("{ not json").is_err());
    assert!(Catalog::from_json(r#"{"schema_version":1,"updated":"2026-10-07","models":[]}"#).is_err());
}

/// A downloaded catalog cannot point a model at a file on this computer (only
/// models the user added may), nor take an id reserved for them.
#[test]
fn catalog_from_the_network_cannot_claim_local_files_or_user_ids() {
    let mut c = Catalog::embedded();
    c.models[0].files[0].local_path = Some("/Users/someone/secret.gguf".to_string());
    let err = Catalog::from_json(&serde_json::to_string(&c).unwrap()).unwrap_err().to_string();
    assert!(err.contains("local_path"), "{err}");

    let mut c = Catalog::embedded();
    c.models[0].id = "my-own-model-abc123".to_string();
    let err = Catalog::from_json(&serde_json::to_string(&c).unwrap()).unwrap_err().to_string();
    assert!(err.contains("reserved"), "{err}");
}

#[test]
fn catalog_load_prefers_newer_valid_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    std::fs::write(&path, embedded_with_date("2099-01-01")).unwrap();
    assert_eq!(Catalog::load(&path).updated, "2099-01-01");
}

#[test]
fn catalog_load_ignores_older_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    std::fs::write(&path, embedded_with_date("2000-01-01")).unwrap();
    assert_eq!(Catalog::load(&path).updated, Catalog::embedded().updated);
}

#[test]
fn catalog_load_ignores_corrupt_or_missing_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    let embedded = Catalog::embedded();
    assert_eq!(Catalog::load(&path), embedded, "missing cache");

    std::fs::write(
        &path,
        "{\"schema_version\": 1, \"updated\": \"2099-01-01\", \"models\": [",
    )
    .unwrap();
    assert_eq!(Catalog::load(&path), embedded, "truncated cache");

    let mut bad = Catalog::embedded();
    bad.updated = "2099-01-01".into();
    bad.models[0].files.clear();
    std::fs::write(&path, serde_json::to_string(&bad).unwrap()).unwrap();
    assert_eq!(Catalog::load(&path), embedded, "newer but invalid cache");
}

/// One canned HTTP response per connection. Records each request's If-None-Match.
async fn serve(responses: Vec<(u16, Option<&'static str>, String)>) -> (String, Arc<Mutex<Vec<Option<String>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/catalog.json", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        for (status, etag, body) in responses {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = sock.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let req = String::from_utf8_lossy(&buf).to_string();
            let inm = req.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("if-none-match")
                    .then(|| v.trim().to_string())
            });
            log.lock().unwrap().push(inm);
            let reason = match status {
                200 => "OK",
                304 => "Not Modified",
                _ => "Error",
            };
            let mut head = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            if let Some(tag) = etag {
                head.push_str(&format!("ETag: {tag}\r\n"));
            }
            head.push_str("\r\n");
            sock.write_all(head.as_bytes()).await.unwrap();
            sock.write_all(body.as_bytes()).await.unwrap();
            sock.shutdown().await.ok();
        }
    });
    (url, seen)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[tokio::test]
async fn catalog_refresh_uses_etag() {
    let body = embedded_with_date("2099-02-02");
    let (url, seen) = serve(vec![
        (200, Some("\"v1\""), body.clone()),
        (304, Some("\"v1\""), String::new()),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache").join("catalog.json");

    let first = Catalog::refresh(&url, &cache).await.unwrap();
    let models = Catalog::embedded().models.len();
    assert_eq!(
        first,
        RefreshOutcome::Updated {
            updated: "2099-02-02".into(),
            models
        }
    );
    assert_eq!(read(&cache), body);
    assert_eq!(read(&cache.with_extension("etag")), "\"v1\"");

    let second = Catalog::refresh(&url, &cache).await.unwrap();
    assert_eq!(second, RefreshOutcome::NotModified);
    assert_eq!(*seen.lock().unwrap(), vec![None, Some("\"v1\"".to_string())]);

    assert_eq!(Catalog::load(&cache).updated, "2099-02-02");
    // No temp files left behind.
    let names: Vec<_> = std::fs::read_dir(cache.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[tokio::test]
async fn catalog_refresh_rejects_invalid_download() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("catalog.json");
    let good = embedded_with_date("2099-03-03");
    std::fs::write(&cache, &good).unwrap();

    let mut bad = Catalog::embedded();
    bad.schema_version = 2;
    let (url, _) = serve(vec![
        (200, Some("\"bad\""), serde_json::to_string(&bad).unwrap()),
        (500, None, "boom".into()),
    ])
    .await;

    assert!(Catalog::refresh(&url, &cache).await.is_err());
    assert_eq!(read(&cache), good, "invalid download must not replace the cache");
    assert!(!cache.with_extension("etag").exists());

    assert!(Catalog::refresh(&url, &cache).await.is_err(), "HTTP 500 is an error");
    assert_eq!(read(&cache), good);
}

#[test]
fn catalog_rejects_hostile_paths_sizes_and_links() {
    // Each change alone must make an otherwise valid catalog invalid.
    type Change = fn(&mut Catalog);
    let cases: Vec<(&str, Change)> = vec![
        ("id with ..", |c| c.models[0].id = "..".into()),
        ("id with a slash", |c| c.models[0].id = "../../Library/x".into()),
        ("hidden id", |c| c.models[0].id = ".ssh".into()),
        ("absolute hf_file", |c| c.models[0].files[0].hf_file = "/etc/passwd".into()),
        ("hf_file with ..", |c| c.models[0].files[0].hf_file = "a/../../b.gguf".into()),
        ("URL-escaped ..", |c| c.models[0].files[0].hf_file = "%2e%2e/%2e%2e/x.gguf".into()),
        ("hf_repo with a host", |c| c.models[0].files[0].hf_repo = "@evil.example/x".into()),
        ("hf_repo with three parts", |c| c.models[0].files[0].hf_repo = "a/b/c".into()),
        ("mmproj path", |c| {
            let mut mp = c.models[0].files[0].clone();
            mp.hf_file = "../mmproj.gguf".into();
            c.models[0].mmproj = Some(mp);
        }),
        ("bad sha256", |c| c.models[0].files[0].sha256 = Some("not-a-hash".into())),
        ("huge file", |c| c.models[0].files[0].size_bytes = u64::MAX),
        ("huge kv", |c| c.models[0].kv.bytes_per_token = u64::MAX / 2),
        ("huge state", |c| c.models[0].kv.state_bytes_per_seq = u64::MAX),
        ("huge context", |c| c.models[0].context_max = u32::MAX),
        ("absurd params", |c| c.models[0].params_b = 1e9),
        ("negative active params", |c| c.models[0].active_params_b = Some(-1.0)),
        ("absurd bits", |c| c.models[0].files[0].bits = 1000.0),
        ("script link", |c| c.models[0].license.url = "javascript:alert(1)".into()),
        ("plain http link", |c| c.models[0].license.url = "http://example.com/license".into()),
    ];
    for (what, change) in cases {
        let mut c = Catalog::embedded();
        change(&mut c);
        let err = Catalog::from_json(&serde_json::to_string(&c).unwrap()).expect_err(what);
        assert!(err.to_string().contains("invalid catalog (1 problems)"), "{what}: {err}");
    }
}

#[tokio::test]
async fn catalog_refresh_refuses_a_huge_download() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("catalog.json");
    // Valid JSON (the real catalog padded with spaces), just far too big.
    let huge = format!("{}{}", embedded_with_date("2099-04-04"), " ".repeat(harness_core::catalog::MAX_CATALOG_BYTES));
    let (url, _) = serve(vec![(200, None, huge)]).await;
    let err = Catalog::refresh(&url, &cache).await.unwrap_err();
    assert!(format!("{err:#}").contains("larger than"), "{err:#}");
    assert!(!cache.exists(), "nothing is cached");
}
