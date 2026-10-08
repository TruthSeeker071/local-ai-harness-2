//! `LlamaServer::start` failure paths with fake server scripts (no llama-server needed).
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use harness_core::engine::{EngineSpec, LlamaServer};

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn spec(dir: &Path) -> EngineSpec {
    let model = dir.join("fake.gguf");
    std::fs::write(&model, b"not a model").unwrap();
    EngineSpec { model_path: model, mmproj_path: None, ctx_per_slot: 1024, slots: 1, gpu_layers: -1, extra_args: vec![] }
}

#[tokio::test]
async fn exit_before_ready_fails_fast_with_log_tail() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "crashy", "for i in $(seq 1 30); do echo \"log line $i\"; done\necho 'fatal: bad model' >&2\nexit 3");
    let log = dir.path().join("logs/llama-main.log");
    let t0 = Instant::now();
    let err = LlamaServer::start(&bin, spec(dir.path()), &log, Duration::from_secs(30)).await.err().expect("must fail");
    let msg = format!("{err:#}");
    assert!(t0.elapsed() < Duration::from_secs(10), "should fail fast, took {:?}", t0.elapsed());
    assert!(msg.contains("exited"), "{msg}");
    assert!(msg.contains("fatal: bad model"), "stderr is in the log tail: {msg}");
    assert!(msg.contains("log line 30"), "{msg}");
    assert!(!msg.contains("log line 5\n"), "only the last 20 lines: {msg}");
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(logged.contains("--no-webui"), "the command line is logged first");
}

#[tokio::test]
async fn hang_times_out_and_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let bin = script(dir.path(), "hangs", &format!("echo $$ > '{}'\nexec sleep 60", pid_file.display()));
    let log = dir.path().join("llama.log");
    let err = LlamaServer::start(&bin, spec(dir.path()), &log, Duration::from_millis(800)).await.err().expect("must time out");
    assert!(format!("{err:#}").contains("not ready"), "{err:#}");
    let pid: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    // SAFETY: signal 0 only checks whether the process exists.
    let alive = unsafe { libc::kill(pid, 0) } == 0;
    assert!(!alive, "the timed-out child must be killed");
}

#[tokio::test]
async fn missing_model_is_reported_before_spawning() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "never-run", "exit 0");
    let s = EngineSpec { model_path: dir.path().join("nope.gguf"), ..spec(dir.path()) };
    let err = LlamaServer::start(&bin, s, &dir.path().join("l.log"), Duration::from_secs(5)).await.err().unwrap();
    assert!(err.to_string().contains("model file not found"), "{err:#}");
}
