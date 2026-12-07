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

/// `LlamaServer::start`, tried again while Linux answers "Text file busy": a test thread that
/// forks while another test's script is still open for writing keeps it open for a moment, and
/// a file open for writing cannot be run.
async fn start(bin: &Path, spec: EngineSpec, log: &Path, limit: Duration) -> anyhow::Result<LlamaServer> {
    let mut tries = 0;
    loop {
        match LlamaServer::start(bin, spec.clone(), log, limit).await {
            Err(e) if tries < 40 && format!("{e:#}").contains("Text file busy") => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            other => return other,
        }
    }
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
    let err = start(&bin, spec(dir.path()), &log, Duration::from_secs(30)).await.err().expect("must fail");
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
    let err = start(&bin, spec(dir.path()), &log, Duration::from_millis(800)).await.err().expect("must time out");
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
    let err = start(&bin, s, &dir.path().join("l.log"), Duration::from_secs(5)).await.err().unwrap();
    assert!(err.to_string().contains("model file not found"), "{err:#}");
}

fn python_available() -> bool {
    std::process::Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success())
}

/// A fake llama-server: python3 serves 200 on /health from a folder, and the
/// script records its pid and the API key it got in `dir`.
fn fake_llama(dir: &Path) -> PathBuf {
    let www = dir.join("www");
    std::fs::create_dir_all(&www).unwrap();
    std::fs::write(www.join("health"), "ok").unwrap();
    script(
        dir,
        "fake-llama",
        &format!(
            "while [ $# -gt 0 ]; do [ \"$1\" = --port ] && port=$2; shift; done\n\
             echo $$ > '{pid}'\n\
             printf '%s' \"$LLAMA_API_KEY\" > '{key}'\n\
             exec python3 -I -m http.server \"$port\" --bind 127.0.0.1 --directory '{www}'",
            pid = dir.join("pid").display(),
            key = dir.join("key").display(),
            www = www.display()
        ),
    )
}

/// True when no process with this pid exists.
fn gone(pid: i32) -> bool {
    // SAFETY: signal 0 only checks whether the process exists.
    let r = unsafe { libc::kill(pid, 0) };
    r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[tokio::test]
async fn each_launch_gets_a_secret_api_key_in_the_environment() {
    if !python_available() {
        eprintln!("skipping: python3 not found");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_llama(dir.path());
    let log = dir.path().join("llama.log");
    let server = start(&bin, spec(dir.path()), &log, Duration::from_secs(20)).await.expect("fake starts");
    let key = std::fs::read_to_string(dir.path().join("key")).unwrap();
    assert_eq!(key.len(), 64, "{key:?}");
    assert!(key.bytes().all(|b| b.is_ascii_hexdigit()), "{key:?}");
    assert!(!std::fs::read_to_string(&log).unwrap().contains(&key), "the key must not be on the logged command line");
    assert!(!format!("{:?}", server.client()).contains(&key), "Debug hides the key");
    server.stop().await.unwrap();

    let again = start(&bin, spec(dir.path()), &log, Duration::from_secs(20)).await.expect("fake starts");
    assert_ne!(std::fs::read_to_string(dir.path().join("key")).unwrap(), key, "a new key per launch");
    again.stop().await.unwrap();
}

/// In child mode (env `LAH_CRASH_DIR` set) this starts a fake llama-server and
/// SIGKILLs its own process, so nothing is dropped. In normal mode it runs
/// that child and checks the orphaned server dies too.
#[tokio::test]
async fn llama_server_dies_when_the_parent_is_killed() {
    if let Some(dir) = std::env::var_os("LAH_CRASH_DIR") {
        let dir = PathBuf::from(dir);
        let server = start(&fake_llama(&dir), spec(&dir), &dir.join("llama.log"), Duration::from_secs(20))
            .await
            .expect("fake starts");
        std::fs::write(dir.join("started"), "yes").unwrap();
        std::mem::forget(server);
        // SAFETY: plain syscall on our own pid.
        unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
        unreachable!("killed");
    }
    if !python_available() {
        eprintln!("skipping: python3 not found");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["llama_server_dies_when_the_parent_is_killed", "--exact", "--nocapture"])
        .env("LAH_CRASH_DIR", dir.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success(), "the child mode must die by SIGKILL");
    assert!(dir.path().join("started").exists(), "the fake server never started");
    let pid: i32 = std::fs::read_to_string(dir.path().join("pid")).unwrap().trim().parse().unwrap();
    let t0 = Instant::now();
    while !gone(pid) && t0.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let survived = !gone(pid);
    if survived {
        // SAFETY: plain syscall; clean up the orphan before failing.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    assert!(!survived, "llama-server (pid {pid}) outlived its crashed parent");
}

/// True while the process runs: exists and is not a zombie (an exited child
/// its parent has not reaped yet still answers `kill(pid, 0)`).
fn running(pid: i32) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim_start().starts_with('Z'))
}

/// Polls until `path` exists, at most `limit`.
async fn wait_for_file(path: &Path, limit: Duration) -> bool {
    let t0 = Instant::now();
    while !path.exists() && t0.elapsed() < limit {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    path.exists()
}

/// A terminal Ctrl-C sends SIGINT to the whole foreground process group. The
/// CLI catches it to cancel the turn; the engine must keep running, and must
/// still die when the parent is killed afterwards.
///
/// In child mode (env `LAH_SIGINT_DIR` set) this catches SIGINT like the CLI,
/// starts a fake llama-server, notes when SIGINT arrived and waits to be
/// killed. In normal mode it runs that child in its own process group, sends
/// SIGINT to the group, checks the server is alive, SIGKILLs the child and
/// checks the server dies.
#[tokio::test]
async fn ctrl_c_in_the_terminal_leaves_the_engine_running() {
    if let Some(dir) = std::env::var_os("LAH_SIGINT_DIR") {
        let dir = PathBuf::from(dir);
        // A handler, not SIG_IGN: handlers reset on exec, so the server is not shielded by it.
        let mut sigint = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).unwrap();
        let server = start(&fake_llama(&dir), spec(&dir), &dir.join("llama.log"), Duration::from_secs(20))
            .await
            .expect("fake starts");
        std::fs::write(dir.join("started"), "yes").unwrap();
        if tokio::time::timeout(Duration::from_secs(30), sigint.recv()).await.is_ok() {
            std::fs::write(dir.join("got-sigint"), "yes").unwrap();
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
        drop(server);
        return;
    }
    if !python_available() {
        eprintln!("skipping: python3 not found");
        return;
    }
    use std::os::unix::process::CommandExt;
    let dir = tempfile::tempdir().unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["ctrl_c_in_the_terminal_leaves_the_engine_running", "--exact", "--nocapture"])
        .env("LAH_SIGINT_DIR", dir.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // Like a shell job: the child leads its own group, as the CLI does in a terminal.
        .process_group(0)
        .spawn()
        .unwrap();
    let child_pid = child.id() as i32;
    let started = wait_for_file(&dir.path().join("started"), Duration::from_secs(30)).await;
    let pid: Option<i32> = std::fs::read_to_string(dir.path().join("pid")).ok().and_then(|s| s.trim().parse().ok());
    // SAFETY: plain syscall; the group is the child's own (it leads it).
    unsafe { libc::killpg(child_pid, libc::SIGINT) };
    let got = wait_for_file(&dir.path().join("got-sigint"), Duration::from_secs(10)).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    let alive_after_sigint = pid.is_some_and(running);
    let _ = child.kill();
    let _ = child.wait();
    let t0 = Instant::now();
    while pid.is_some_and(|p| !gone(p)) && t0.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let survived_parent = pid.is_some_and(|p| !gone(p));
    if let Some(p) = pid.filter(|_| survived_parent) {
        // SAFETY: plain syscall; clean up the orphan before failing.
        unsafe { libc::kill(p, libc::SIGKILL) };
    }
    assert!(started && pid.is_some(), "the fake server never started");
    assert!(got, "the parent did not get SIGINT");
    assert!(alive_after_sigint, "SIGINT to the terminal's process group stopped llama-server");
    assert!(!survived_parent, "llama-server outlived its killed parent after a Ctrl-C");
}
