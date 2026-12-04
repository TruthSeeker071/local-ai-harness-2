//! Download tests against a hand-rolled local HTTP/1.1 server: fresh download,
//! resume after a dropped connection, a server that ignores Range, cancel, a
//! complete `.part` answered with 416, disk full and a wrong sha256.

use harness_core::catalog::{Capability, KvSpec, License, ModelEntry, ModelFile, Quality};
use harness_core::store::{DownloadProgress, InstallSource, ModelStore, StoreError};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const REPO: &str = "test-org/Test-Model-GGUF";
const WEIGHTS: &str = "Test-Model-Q4_K_M.gguf";
const MMPROJ: &str = "mmproj-Test-Model-F16.gguf";

// ---------- test server ----------

#[derive(Default)]
struct ServerState {
    /// Served blobs by file name (last path segment).
    files: HashMap<String, Arc<Vec<u8>>>,
    /// Answer `Range: bytes=N-` with 206 (else always 200 with the full body).
    honor_range: bool,
    /// Send `/<repo>/resolve/main/<file>` to `/cdn/<file>` with a 302, like Hugging Face.
    redirect: bool,
    /// Close the connection after this many body bytes.
    drop_after: Option<usize>,
    /// Stop sending (connection stays open) after this many body bytes.
    stall_after: Option<usize>,
    /// Every request: (path, Range header).
    log: Vec<(String, Option<String>)>,
    /// Body bytes written, all responses.
    body_sent: usize,
}

struct TestServer {
    addr: SocketAddr,
    state: Arc<Mutex<ServerState>>,
}

impl TestServer {
    async fn start(files: &[(&str, Arc<Vec<u8>>)]) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(ServerState {
            files: files.iter().map(|(n, b)| (n.to_string(), b.clone())).collect(),
            honor_range: true,
            redirect: true,
            ..ServerState::default()
        }));
        let st = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else { return };
                let st = st.clone();
                tokio::spawn(async move {
                    let _ = serve(sock, addr, st).await;
                });
            }
        });
        TestServer { addr, state }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn set(&self, f: impl FnOnce(&mut ServerState)) {
        f(&mut self.state.lock().unwrap());
    }

    fn log(&self) -> Vec<(String, Option<String>)> {
        self.state.lock().unwrap().log.clone()
    }

    fn body_sent(&self) -> usize {
        self.state.lock().unwrap().body_sent
    }
}

/// One request per connection (`Connection: close`).
async fn serve(mut sock: TcpStream, addr: SocketAddr, state: Arc<Mutex<ServerState>>) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = sock.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let mut lines = text.split("\r\n");
    let path = lines.next().unwrap_or("").split(' ').nth(1).unwrap_or("/").to_string();
    let range = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("range"))
        .map(|(_, v)| v.trim().to_string());
    let name = path.rsplit('/').next().unwrap_or("").to_string();

    let (head, body, drop_after, stall_after) = {
        let mut st = state.lock().unwrap();
        st.log.push((path.clone(), range.clone()));
        if st.redirect && path.contains("/resolve/main/") {
            let head = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{addr}/cdn/{name}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            (head, Vec::new(), None, None)
        } else if let Some(blob) = st.files.get(&name).cloned() {
            let len = blob.len();
            let from = range
                .as_deref()
                .and_then(|r| r.strip_prefix("bytes="))
                .and_then(|r| r.strip_suffix('-'))
                .and_then(|n| n.parse::<usize>().ok());
            match from {
                Some(from) if st.honor_range && from >= len => (
                    format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                    Vec::new(),
                    None,
                    None,
                ),
                Some(from) if st.honor_range => (
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{len}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        len - 1,
                        len - from
                    ),
                    blob[from..].to_vec(),
                    st.drop_after,
                    st.stall_after,
                ),
                _ => (
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"),
                    blob.to_vec(),
                    st.drop_after,
                    st.stall_after,
                ),
            }
        } else {
            ("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(), Vec::new(), None, None)
        }
    };

    sock.write_all(head.as_bytes()).await?;
    let limit = drop_after.or(stall_after).unwrap_or(usize::MAX).min(body.len());
    for chunk in body[..limit].chunks(16 * 1024) {
        sock.write_all(chunk).await?;
        state.lock().unwrap().body_sent += chunk.len();
    }
    sock.flush().await?;
    if limit < body.len() {
        if stall_after.is_some() && drop_after.is_none() {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        let _ = sock.shutdown().await;
    }
    Ok(())
}

// ---------- helpers ----------

/// Deterministic pseudo-random bytes (xorshift64).
fn blob(len: usize, seed: u64) -> Arc<Vec<u8>> {
    let mut x = seed | 1;
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(len);
    Arc::new(out)
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn model_file(name: &str, data: &[u8], sha256: Option<String>) -> ModelFile {
    ModelFile {
        quant: if name.starts_with("mmproj") { "F16".into() } else { "Q4_K_M".into() },
        bits: 4.8,
        size_bytes: data.len() as u64,
        hf_repo: REPO.into(),
        hf_file: name.into(),
        sha256,
        local_path: None,
    }
}

fn entry(id: &str, file: ModelFile, mmproj: Option<ModelFile>) -> ModelEntry {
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
        files: vec![file],
        mmproj,
        roles: vec![],
        curated: true,
        thinking_toggle: false,
        released: None,
        sources: vec![],
    }
}

fn store(root: &Path, server: &TestServer) -> ModelStore {
    ModelStore::new(root.to_path_buf()).with_base_url(&server.url()).without_external()
}

fn part_of(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

fn no_progress(_: DownloadProgress) {}

// ---------- tests ----------

#[tokio::test]
async fn fresh_download_with_projector_verifies_sha256() {
    let weights = blob(3_000_000, 1);
    let proj = blob(400_000, 2);
    let server = TestServer::start(&[(WEIGHTS, weights.clone()), (MMPROJ, proj.clone())]).await;
    let tmp = tempfile::tempdir().unwrap();
    let store = store(&tmp.path().join("models"), &server);
    let file = model_file(WEIGHTS, &weights, Some(sha256_hex(&weights)));
    let mp = model_file(MMPROJ, &proj, Some(sha256_hex(&proj)));
    let e = entry("test-model", file.clone(), Some(mp.clone()));

    let events = Mutex::new(Vec::<DownloadProgress>::new());
    let report = |p: DownloadProgress| events.lock().unwrap().push(p);
    let got = store.download(&e, &file, true, &report, CancellationToken::new()).await.unwrap();

    assert_eq!(got.model_id, "test-model");
    assert_eq!(got.quant, "Q4_K_M");
    assert_eq!(got.source, InstallSource::Harness);
    assert_eq!(got.path, store.path_for(&e, &file));
    assert_eq!(got.mmproj_path.as_deref(), Some(store.path_for(&e, &mp).as_path()));
    assert_eq!(std::fs::read(&got.path).unwrap(), *weights);
    assert_eq!(std::fs::read(got.mmproj_path.as_ref().unwrap()).unwrap(), *proj);
    assert!(!part_of(&got.path).exists());

    // Went through the redirect, no Range on a fresh start.
    let log = server.log();
    assert!(log.iter().any(|(p, r)| p == &format!("/cdn/{WEIGHTS}") && r.is_none()), "{log:?}");

    {
        let events = events.lock().unwrap();
        let last = events.iter().rev().find(|p| p.file == WEIGHTS).unwrap();
        assert_eq!((last.downloaded_bytes, last.total_bytes), (weights.len() as u64, weights.len() as u64));
        assert!(events.iter().any(|p| p.file == MMPROJ && p.downloaded_bytes == proj.len() as u64));
    }

    // Installed now, and a second download is a no-op.
    assert_eq!(store.find(&e, "q4_k_m"), Some(got.clone()));
    let requests = server.log().len();
    let again = store.download(&e, &file, true, &no_progress, CancellationToken::new()).await.unwrap();
    assert_eq!(again, got);
    assert_eq!(server.log().len(), requests);
}

#[tokio::test]
async fn interrupted_download_resumes_byte_identical() {
    let weights = blob(2_500_000, 3);
    let server = TestServer::start(&[(WEIGHTS, weights.clone())]).await;
    server.set(|s| s.drop_after = Some(1_000_000));
    let tmp = tempfile::tempdir().unwrap();
    let store = store(tmp.path(), &server);
    let file = model_file(WEIGHTS, &weights, Some(sha256_hex(&weights)));
    let e = entry("resume-model", file.clone(), None);
    let final_path = store.path_for(&e, &file);

    let err = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, StoreError::Http(_)), "{err:?}");
    assert!(!final_path.exists());
    let part = part_of(&final_path);
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 1_000_000);
    assert_eq!(std::fs::read(&part).unwrap(), weights[..1_000_000]);

    server.set(|s| s.drop_after = None);
    let got = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&got.path).unwrap(), *weights);
    assert!(!part.exists());

    // The resume asked for the rest, and the Range survived the redirect.
    let log = server.log();
    let ranged: Vec<_> = log.iter().filter(|(_, r)| r.as_deref() == Some("bytes=1000000-")).collect();
    assert!(ranged.iter().any(|(p, _)| p.starts_with("/cdn/")), "{log:?}");
    assert!(ranged.iter().any(|(p, _)| p.contains("/resolve/main/")), "{log:?}");
}

#[tokio::test]
async fn server_ignoring_range_restarts_cleanly() {
    let weights = blob(1_500_000, 4);
    let server = TestServer::start(&[(WEIGHTS, weights.clone())]).await;
    server.set(|s| s.honor_range = false);
    let tmp = tempfile::tempdir().unwrap();
    let store = store(tmp.path(), &server);
    let file = model_file(WEIGHTS, &weights, Some(sha256_hex(&weights)));
    let e = entry("norange-model", file.clone(), None);
    let final_path = store.path_for(&e, &file);

    // A stale .part whose bytes do not match: a 200 must throw it away, not append.
    std::fs::create_dir_all(final_path.parent().unwrap()).unwrap();
    std::fs::write(part_of(&final_path), vec![0xAB; 600_000]).unwrap();

    let got = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&got.path).unwrap(), *weights);
    assert!(!part_of(&final_path).exists());
    assert!(server.log().iter().any(|(_, r)| r.as_deref() == Some("bytes=600000-")));
}

#[tokio::test]
async fn cancel_keeps_part_and_resume_finishes() {
    let weights = blob(2_000_000, 5);
    let server = TestServer::start(&[(WEIGHTS, weights.clone())]).await;
    server.set(|s| s.stall_after = Some(700_000));
    let tmp = tempfile::tempdir().unwrap();
    let store = store(tmp.path(), &server);
    let file = model_file(WEIGHTS, &weights, Some(sha256_hex(&weights)));
    let e = entry("cancel-model", file.clone(), None);
    let final_path = store.path_for(&e, &file);

    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let watch = server.state.clone();
    tokio::spawn(async move {
        for _ in 0..500 {
            if watch.lock().unwrap().body_sent >= 700_000 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        trigger.cancel();
    });
    let err = store.download(&e, &file, false, &no_progress, cancel).await.unwrap_err();
    assert!(matches!(err, StoreError::Cancelled), "{err:?}");
    assert_eq!(server.body_sent(), 700_000);
    assert!(!final_path.exists());
    let part_len = std::fs::metadata(part_of(&final_path)).unwrap().len();
    assert!(part_len > 0 && part_len <= 700_000, "part has {part_len} bytes");

    // Cancelled before it starts: nothing is fetched and the .part stays.
    let done = CancellationToken::new();
    done.cancel();
    let err = store.download(&e, &file, false, &no_progress, done).await.unwrap_err();
    assert!(matches!(err, StoreError::Cancelled), "{err:?}");
    assert_eq!(std::fs::metadata(part_of(&final_path)).unwrap().len(), part_len);

    server.set(|s| s.stall_after = None);
    let got = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&got.path).unwrap(), *weights);
}

#[tokio::test]
async fn complete_part_answered_with_416_counts_as_done() {
    let weights = blob(800_000, 6);
    let server = TestServer::start(&[(WEIGHTS, weights.clone())]).await;
    let tmp = tempfile::tempdir().unwrap();
    let store = store(tmp.path(), &server);
    let file = model_file(WEIGHTS, &weights, Some(sha256_hex(&weights)));
    let e = entry("complete-model", file.clone(), None);
    let final_path = store.path_for(&e, &file);
    std::fs::create_dir_all(final_path.parent().unwrap()).unwrap();
    std::fs::write(part_of(&final_path), &*weights).unwrap();

    let got = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&got.path).unwrap(), *weights);
    assert!(!part_of(&final_path).exists());
    assert!(server.log().iter().any(|(_, r)| r.as_deref() == Some("bytes=800000-")));
    assert_eq!(server.body_sent(), 0);
}

#[tokio::test]
async fn huge_file_is_disk_full_before_any_request() {
    let weights = blob(1000, 7);
    let server = TestServer::start(&[(WEIGHTS, weights.clone())]).await;
    let tmp = tempfile::tempdir().unwrap();
    // The root does not exist yet: the check uses its nearest existing ancestor.
    let store = store(&tmp.path().join("not").join("yet"), &server);
    let mut file = model_file(WEIGHTS, &weights, None);
    file.size_bytes = 1 << 60;
    let e = entry("huge-model", file.clone(), None);

    let err = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap_err();
    match err {
        StoreError::DiskFull { needed, free, reserve } => {
            assert_eq!(needed, 1 << 60);
            assert!(free < needed);
            assert_eq!(reserve, harness_core::store::DISK_RESERVE_BYTES);
        }
        other => panic!("expected DiskFull, got {other:?}"),
    }
    assert!(server.log().is_empty());
    assert!(store.check_disk(0).is_ok());
    assert!(matches!(store.check_disk(u64::MAX), Err(StoreError::DiskFull { .. })));
}

#[tokio::test]
async fn wrong_sha256_is_a_verify_error_and_leaves_nothing() {
    let weights = blob(500_000, 8);
    let server = TestServer::start(&[(WEIGHTS, weights.clone())]).await;
    let tmp = tempfile::tempdir().unwrap();
    let store = store(tmp.path(), &server);
    let file = model_file(WEIGHTS, &weights, Some("00".repeat(32)));
    let e = entry("badsha-model", file.clone(), None);
    let final_path = store.path_for(&e, &file);

    let err = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap_err();
    assert!(matches!(&err, StoreError::Verify(m) if m.contains("sha256")), "{err:?}");
    assert!(!final_path.exists());
    assert!(!part_of(&final_path).exists());
    assert!(store.find(&e, "Q4_K_M").is_none());
}

#[tokio::test]
async fn catalog_size_mismatch_is_a_verify_error() {
    let weights = blob(300_000, 9);
    let server = TestServer::start(&[(WEIGHTS, weights.clone())]).await;
    let tmp = tempfile::tempdir().unwrap();
    let store = store(tmp.path(), &server);
    let mut file = model_file(WEIGHTS, &weights, None);
    file.size_bytes += 10;
    let e = entry("size-model", file.clone(), None);

    let err = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, StoreError::Verify(_)), "{err:?}");
    assert!(!store.path_for(&e, &file).exists());
}

#[tokio::test]
async fn missing_file_is_an_http_error() {
    let server = TestServer::start(&[]).await;
    let tmp = tempfile::tempdir().unwrap();
    let store = store(tmp.path(), &server);
    let data = blob(10, 10);
    let file = model_file(WEIGHTS, &data, None);
    let e = entry("missing-model", file.clone(), None);
    let err = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap_err();
    assert!(matches!(&err, StoreError::Http(m) if m.contains("404")), "{err:?}");
}

#[tokio::test]
async fn unsafe_catalog_paths_are_refused() {
    let server = TestServer::start(&[]).await;
    let tmp = tempfile::tempdir().unwrap();
    let store = store(&tmp.path().join("models"), &server);
    let data = blob(10, 11);
    let mut file = model_file(WEIGHTS, &data, None);
    file.hf_file = "../../escape.gguf".into();
    let e = entry("ok-id", file.clone(), None);
    let err = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, StoreError::Verify(_)), "{err:?}");

    let file = model_file(WEIGHTS, &data, None);
    let e = entry("..", file.clone(), None);
    let err = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, StoreError::Verify(_)), "{err:?}");
    assert!(store.remove(&e).is_err());
    assert!(server.log().is_empty());
}

/// Real Hugging Face download (network): `cargo test -p harness-core --test store_download -- --ignored`.
/// Downloads a small GGUF, then resumes it from a half-size `.part` across the CDN redirect.
#[tokio::test]
#[ignore]
async fn real_hugging_face_download_and_resume() {
    let repo = "ggml-org/models";
    let name = "tinyllamas/stories260K.gguf";
    let url = format!("https://huggingface.co/{repo}/resolve/main/{name}");
    let head = match reqwest::Client::new().head(&url).send().await {
        Ok(r) if r.status().is_success() => r,
        other => {
            eprintln!("skipping: cannot reach {url}: {other:?}");
            return;
        }
    };
    let Some(size) = head
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
    else {
        eprintln!("skipping: no Content-Length for {url}");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let store = ModelStore::new(tmp.path().to_path_buf()).without_external();
    let file = ModelFile {
        quant: "F32".into(),
        bits: 32.0,
        size_bytes: size,
        hf_repo: repo.into(),
        hf_file: name.into(),
        sha256: None,
        local_path: None,
    };
    let e = entry("stories260k", file.clone(), None);
    let got = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap();
    let full = std::fs::read(&got.path).unwrap();
    assert_eq!(full.len() as u64, size);

    std::fs::remove_file(&got.path).unwrap();
    std::fs::write(part_of(&got.path), &full[..full.len() / 2]).unwrap();
    let again = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&again.path).unwrap(), full);
}

#[cfg(unix)]
#[tokio::test]
async fn a_part_file_swapped_for_a_link_is_replaced_not_followed() {
    let weights = blob(1_500_000, 11);
    let server = TestServer::start(&[(WEIGHTS, weights.clone())]).await;
    let tmp = tempfile::tempdir().unwrap();
    let store = store(&tmp.path().join("models"), &server);
    let file = model_file(WEIGHTS, &weights, Some(sha256_hex(&weights)));
    let e = entry("linked-part", file.clone(), None);
    let final_path = store.path_for(&e, &file);
    std::fs::create_dir_all(final_path.parent().unwrap()).unwrap();

    // Someone plants `<file>.part` as a link to a file the user cares about.
    let victim = tmp.path().join("victim.txt");
    std::fs::write(&victim, "precious settings\n").unwrap();
    std::os::unix::fs::symlink(&victim, part_of(&final_path)).unwrap();

    let got = store.download(&e, &file, false, &no_progress, CancellationToken::new()).await;
    let victim_now = std::fs::read(&victim).unwrap();
    assert!(victim_now == b"precious settings\n", "the link target was written ({} bytes now)", victim_now.len());
    let got = got.unwrap();
    assert_eq!(std::fs::read(&got.path).unwrap(), *weights);
    assert!(!std::fs::symlink_metadata(&got.path).unwrap().file_type().is_symlink());
}

#[test]
fn disk_check_math_cannot_overflow() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ModelStore::new(tmp.path().to_path_buf()).without_external();
    assert!(matches!(store.check_disk(u64::MAX), Err(StoreError::DiskFull { .. })));
    assert!(matches!(store.check_disk(u64::MAX - 1), Err(StoreError::DiskFull { .. })));
}
