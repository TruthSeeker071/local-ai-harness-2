//! Part E: engine. Runs llama.cpp's `llama-server` as a child process (bundled
//! as a sidecar in the app) and talks to it over its OpenAI-compatible API.
//!
//! One server holds one model (one per `EngineRole`); parallel slots (`-np`) let helper agents share it,
//! each slot with its own context (`-c` is the total: ctx_per_slot x slots).

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};

pub mod client;
pub mod sampling;

pub use client::{ChatClient, ChatMessage, ChatOptions, ChatResult, Content, Delta, MsgRole};

/// How long `EngineManager::ensure` waits for a new server to load its model.
/// A crashing server is reported as soon as it exits, so this only bounds a hang.
pub const START_TIMEOUT: Duration = Duration::from_secs(300);

/// `-ngl` value meaning "every layer on the GPU".
const ALL_GPU_LAYERS: i32 = 999;

/// How often `LlamaServer::start` polls `/health`.
const HEALTH_POLL: Duration = Duration::from_millis(200);

/// Grace period between SIGTERM and kill in `LlamaServer::stop`.
#[cfg(unix)]
const STOP_GRACE: Duration = Duration::from_secs(5);

/// Log lines quoted in a start error.
const LOG_TAIL_LINES: usize = 20;

/// Shell script of the parent-death watchdog (see `spawn_watchdog`). `$1` is
/// the llama-server pid; its start time is checked again before the kill so a
/// pid reused after the server already exited is never touched. `ps` comes
/// from the system folders only.
#[cfg(unix)]
const WATCHDOG_SCRIPT: &str = r#"PATH=/bin:/usr/bin
start=$(ps -o lstart= -p "$1") || exit 0
read -r _
[ -n "$start" ] && [ "$(ps -o lstart= -p "$1")" = "$start" ] && kill -9 "$1"
exit 0"#;

#[derive(Debug, Clone, PartialEq)]
pub struct EngineSpec {
    pub model_path: PathBuf,
    pub mmproj_path: Option<PathBuf>,
    /// Context per slot, tokens.
    pub ctx_per_slot: u32,
    /// Parallel slots (`-np`).
    pub slots: u32,
    /// Layers on the GPU; -1 means all.
    pub gpu_layers: i32,
    pub extra_args: Vec<String>,
}

impl EngineSpec {
    /// Can a running server with spec `self` serve a request needing `want`
    /// without restarting? Same model and projector, enough context per slot and
    /// enough slots.
    pub fn satisfies(&self, want: &EngineSpec) -> bool {
        self.model_path == want.model_path
            && self.mmproj_path == want.mmproj_path
            && self.gpu_layers == want.gpu_layers
            && self.extra_args == want.extra_args
            && self.ctx_per_slot >= want.ctx_per_slot
            && self.slots >= want.slots
    }

    /// Command-line arguments for llama-server (without the binary), binding to
    /// 127.0.0.1 on `port`, no web UI.
    ///
    /// `--reasoning-format deepseek` makes the server return thinking text in
    /// `reasoning_content` instead of mixing it into `content`. `--cache-ram 0`
    /// turns off llama-server's host-RAM prompt cache (8 GiB by default), which
    /// the memory math does not count and which shares unified memory on a Mac.
    /// `extra_args` come last, so a caller can set a cache size. A slot count of
    /// 0 is treated as 1.
    pub fn args(&self, port: u16) -> Vec<String> {
        let slots = self.slots.max(1);
        let total_ctx = u64::from(self.ctx_per_slot) * u64::from(slots);
        let gpu_layers = if self.gpu_layers < 0 { ALL_GPU_LAYERS } else { self.gpu_layers };
        let mut args = vec![
            "-m".to_string(),
            self.model_path.to_string_lossy().into_owned(),
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            port.to_string(),
            "-c".to_string(),
            total_ctx.to_string(),
            "-np".to_string(),
            slots.to_string(),
            "-ngl".to_string(),
            gpu_layers.to_string(),
            "--no-webui".to_string(),
            "--cache-ram".to_string(),
            "0".to_string(),
        ];
        if let Some(mmproj) = &self.mmproj_path {
            args.push("--mmproj".to_string());
            args.push(mmproj.to_string_lossy().into_owned());
        }
        args.push("--reasoning-format".to_string());
        args.push("deepseek".to_string());
        args.extend(self.extra_args.iter().cloned());
        args
    }
}

/// A running llama-server child process. Killed on drop, and by its watchdog
/// if this process dies without dropping it (crash, SIGKILL). On Windows the
/// watchdog is a kill-on-close job object instead of a shell.
///
/// Each launch gets a random API key, passed in the environment so it does
/// not show in `ps` (only processes of the same user can read another's
/// environment). Requests without it get 401, so other local users cannot
/// use the server; clients from `client()` send it. `/health` stays open.
pub struct LlamaServer {
    pub spec: EngineSpec,
    pub port: u16,
    pub base_url: String,
    api_key: String,
    // Declared before `child`: dropped (killed) first, so it never fires on
    // a normal drop.
    _watchdog: Option<Watchdog>,
    child: tokio::process::Child,
}

/// What keeps llama-server from outliving this process (see `spawn_watchdog`).
#[cfg(unix)]
type Watchdog = tokio::process::Child;
#[cfg(windows)]
type Watchdog = job::KillOnClose;
#[cfg(not(any(unix, windows)))]
type Watchdog = ();

impl LlamaServer {
    /// Spawn on a free local port, log stdout/stderr to `log_path`, and wait until
    /// `/health` answers 200 (or the process exits, or `timeout` passes).
    pub async fn start(binary: &Path, spec: EngineSpec, log_path: &Path, timeout: Duration) -> anyhow::Result<LlamaServer> {
        anyhow::ensure!(spec.model_path.is_file(), "model file not found: {}", spec.model_path.display());
        if let Some(mmproj) = &spec.mmproj_path {
            anyhow::ensure!(mmproj.is_file(), "vision projector file not found: {}", mmproj.display());
        }

        let port = free_port()?;
        let args = spec.args(port);

        if let Some(dir) = log_path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating log folder {}", dir.display()))?;
        }
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
            .with_context(|| format!("opening log file {}", log_path.display()))?;
        {
            use std::io::Write;
            writeln!(log, "\n--- starting {} {}", binary.display(), args.join(" "))?;
        }
        let log_err = log.try_clone()?;
        let api_key = random_key().context("making an API key for llama-server")?;

        let mut command = tokio::process::Command::new(binary);
        command
            .args(&args)
            .env("LLAMA_API_KEY", &api_key)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_err))
            .kill_on_drop(true);
        // Its own process group: a terminal Ctrl-C (SIGINT to the foreground
        // group) is for the CLI, which cancels the turn; the engine keeps running.
        #[cfg(unix)]
        command.process_group(0);
        // CREATE_NO_WINDOW: llama-server is a console program; without this a
        // console window opens next to the (GUI) app.
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        // Windows: brain dial files are named relative to the data folder (the
        // log folder's parent), because a drive letter's ':' breaks llama-server's
        // FILE:STRENGTH (see xray::dial_args).
        #[cfg(windows)]
        if let Some(dir) = log_path.parent().and_then(Path::parent).filter(|d| d.is_dir()) {
            command.current_dir(dir);
        }
        let mut child = command.spawn().with_context(|| format!("starting {}", binary.display()))?;
        #[cfg(unix)]
        let watchdog = child.id().and_then(spawn_watchdog);
        #[cfg(windows)]
        let watchdog = child.raw_handle().and_then(|h| job::kill_on_close(h, "llama-server"));
        #[cfg(not(any(unix, windows)))]
        let watchdog: Option<Watchdog> = None;

        let base_url = format!("http://127.0.0.1:{port}");
        let client = ChatClient::new(&base_url).with_api_key(&api_key);
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = child.try_wait()? {
                bail!(
                    "llama-server exited ({status}) before it was ready. Last lines of {}:\n{}",
                    log_path.display(),
                    log_tail(log_path, LOG_TAIL_LINES)
                );
            }
            if client.health().await {
                tracing::info!(port, model = %spec.model_path.display(), "llama-server ready");
                return Ok(LlamaServer { spec, port, base_url, api_key, _watchdog: watchdog, child });
            }
            if Instant::now() >= deadline {
                let _ = child.start_kill();
                let _ = child.wait().await;
                bail!(
                    "llama-server was not ready after {:.1} s. Last lines of {}:\n{}",
                    timeout.as_secs_f32(),
                    log_path.display(),
                    log_tail(log_path, LOG_TAIL_LINES)
                );
            }
            tokio::time::sleep(HEALTH_POLL).await;
        }
    }

    /// A client that carries this launch's API key.
    pub fn client(&self) -> ChatClient {
        ChatClient::new(&self.base_url).with_api_key(&self.api_key)
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Graceful stop (SIGTERM, then kill after 5 s). Windows has no SIGTERM
    /// for a console program without a console, so there it is killed at once
    /// (llama-server keeps nothing on disk that a hard stop could damage).
    pub async fn stop(mut self) -> anyhow::Result<()> {
        let Some(pid) = self.child.id() else {
            // Already exited and reaped.
            return Ok(());
        };
        #[cfg(unix)]
        {
            // SAFETY: plain syscall; `pid` is our own child, not yet reaped, so it cannot have been reused.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
            match tokio::time::timeout(STOP_GRACE, self.child.wait()).await {
                Ok(status) => {
                    status.context("waiting for llama-server to exit")?;
                }
                Err(_) => {
                    tracing::warn!(pid, "llama-server ignored SIGTERM, killing it");
                    self.child.kill().await.context("killing llama-server")?;
                }
            }
        }
        #[cfg(not(unix))]
        {
            tracing::debug!(pid, "stopping llama-server");
            self.child.kill().await.context("killing llama-server")?;
        }
        Ok(())
    }

    /// True while the child process has not exited.
    fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// Which server a request goes to. Main holds the picked model; Helper holds a
/// separate small helper model on 64 GB+ machines; Router holds the optional
/// sorting model (picker step 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EngineRole {
    Main,
    Helper,
    Router,
}

impl EngineRole {
    /// Lowercase name, used in log file names (`llama-<role>.log`).
    pub fn as_str(&self) -> &'static str {
        match self {
            EngineRole::Main => "main",
            EngineRole::Helper => "helper",
            EngineRole::Router => "router",
        }
    }
}

/// Keeps at most one server per role running and swaps it when a request needs
/// a different model or more context/slots.
pub struct EngineManager {
    binary: PathBuf,
    log_dir: PathBuf,
    servers: tokio::sync::Mutex<std::collections::BTreeMap<EngineRole, LlamaServer>>,
}

impl EngineManager {
    pub fn new(binary: PathBuf, log_dir: PathBuf) -> EngineManager {
        EngineManager { binary, log_dir, servers: tokio::sync::Mutex::new(Default::default()) }
    }

    /// Reuse the running server for `role` if it satisfies `spec`, else stop it
    /// and start a new one. Returns a client for the running server.
    ///
    /// The lock is held while a new server starts, so concurrent calls never
    /// start two servers for the same role.
    pub async fn ensure(&self, role: EngineRole, spec: EngineSpec) -> anyhow::Result<ChatClient> {
        let mut servers = self.servers.lock().await;
        if let Some(server) = servers.get_mut(&role)
            && server.spec.satisfies(&spec)
            && server.is_running()
        {
            return Ok(server.client());
        }
        if let Some(old) = servers.remove(&role) {
            tracing::info!(role = role.as_str(), port = old.port, "replacing llama-server");
            if let Err(e) = old.stop().await {
                tracing::warn!(role = role.as_str(), "stopping old llama-server failed: {e:#}");
            }
        }
        let log_path = self.log_dir.join(format!("llama-{}.log", role.as_str()));
        let server = LlamaServer::start(&self.binary, spec, &log_path, START_TIMEOUT)
            .await
            .with_context(|| format!("starting the {} model server", role.as_str()))?;
        let client = server.client();
        servers.insert(role, server);
        Ok(client)
    }

    /// Client for the server running for `role`, without starting or replacing
    /// anything. None when no server is loaded for that role or it has exited.
    pub async fn client(&self, role: EngineRole) -> Option<ChatClient> {
        let mut servers = self.servers.lock().await;
        let server = servers.get_mut(&role)?;
        if server.is_running() { Some(server.client()) } else { None }
    }

    /// Spec of the running server for `role`, if any.
    pub async fn current_spec(&self, role: EngineRole) -> Option<EngineSpec> {
        self.servers.lock().await.get(&role).map(|s| s.spec.clone())
    }

    /// Stop one role's server (e.g. free the helper model when heat rises).
    pub async fn stop(&self, role: EngineRole) -> anyhow::Result<()> {
        let server = self.servers.lock().await.remove(&role);
        match server {
            Some(server) => server.stop().await,
            None => Ok(()),
        }
    }

    /// Stop every server. All are stopped even if one fails; the first error is returned.
    pub async fn shutdown(&self) -> anyhow::Result<()> {
        let servers = std::mem::take(&mut *self.servers.lock().await);
        let mut first_err = None;
        for (role, server) in servers {
            if let Err(e) = server.stop().await {
                tracing::warn!(role = role.as_str(), "stopping llama-server failed: {e:#}");
                first_err.get_or_insert(e);
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// Locate llama-server: `LAH_LLAMA_SERVER` env var, then a sidecar next to the
/// current executable (Tauri puts it in `Contents/MacOS/` on macOS, the install
/// folder on Windows, `/usr/bin` on Linux), then `PATH`.
pub fn find_llama_server() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LAH_LLAMA_SERVER") {
        let p = PathBuf::from(p);
        if is_executable(&p) {
            return Some(p);
        }
        tracing::warn!(path = %p.display(), "LAH_LLAMA_SERVER is not an executable file, ignoring it");
    }

    let plain = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let mut names = vec![plain.clone()];
        if let Some(triple) = target_triple() {
            names.push(format!("llama-server-{triple}{}", std::env::consts::EXE_SUFFIX));
        }
        for name in names {
            let p = dir.join(name);
            if is_executable(&p) {
                return Some(p);
            }
        }
    }

    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(&plain)).find(|p| is_executable(p))
}

/// Rust target triple of this build, as Tauri uses it in sidecar file names.
pub(crate) fn target_triple() -> Option<&'static str> {
    if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
        Some("aarch64-apple-darwin")
    } else if cfg!(all(target_arch = "x86_64", target_os = "macos")) {
        Some("x86_64-apple-darwin")
    } else if cfg!(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu")) {
        Some("x86_64-unknown-linux-gnu")
    } else if cfg!(all(target_arch = "aarch64", target_os = "linux", target_env = "gnu")) {
        Some("aarch64-unknown-linux-gnu")
    } else if cfg!(all(target_arch = "x86_64", target_os = "windows", target_env = "msvc")) {
        Some("x86_64-pc-windows-msvc")
    } else if cfg!(all(target_arch = "aarch64", target_os = "windows", target_env = "msvc")) {
        Some("aarch64-pc-windows-msvc")
    } else {
        None
    }
}

/// A regular file we may run.
pub(crate) fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// 32 random bytes from the OS, hex-encoded.
#[cfg(unix)]
fn random_key() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(hex::encode(bytes))
}

/// 256 bits from std's randomly keyed SipHash (seeded by the OS), hex-encoded.
#[cfg(not(unix))]
fn random_key() -> std::io::Result<String> {
    use std::hash::{BuildHasher, Hasher};
    let state = std::collections::hash_map::RandomState::new();
    let words: Vec<u64> = (0u8..4)
        .map(|i| {
            let mut h = state.build_hasher();
            h.write_u8(i);
            h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
            h.finish()
        })
        .collect();
    Ok(words.iter().map(|w| format!("{w:016x}")).collect())
}

/// Starts a small `/bin/sh` that kills llama-server (`pid`) when this process
/// dies, however it dies. llama-server cannot watch its parent itself, so the
/// shell blocks reading a pipe whose only writer is this process; the kernel
/// closes it on exit (crash and SIGKILL included), `read` returns and the
/// shell kills the server. None, with a warning, when the shell cannot start.
#[cfg(unix)]
fn spawn_watchdog(pid: u32) -> Option<tokio::process::Child> {
    let mut command = tokio::process::Command::new("/bin/sh");
    command
        .args(["-c", WATCHDOG_SCRIPT, "lah-watchdog", &pid.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // Out of the terminal's process group too, so a Ctrl-C does not end the
    // watchdog and leave the server without one.
    #[cfg(unix)]
    command.process_group(0);
    let spawned = command.spawn();
    match spawned {
        Ok(watchdog) => Some(watchdog),
        Err(e) => {
            tracing::warn!(pid, "no watchdog for llama-server, it may outlive a crash: {e}");
            None
        }
    }
}

/// Windows watchdog: a job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
/// holding llama-server. Only this process has a handle to the job; when it
/// closes (drop, or the kernel closing every handle of a dead process, crash
/// and Task Manager included), Windows kills llama-server.
#[cfg(windows)]
pub(crate) mod job {
    use std::os::windows::io::RawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    /// Owns the job handle; closing it kills every process in the job.
    pub(crate) struct KillOnClose(HANDLE);

    // SAFETY: a job handle is a plain kernel handle, usable from any thread.
    unsafe impl Send for KillOnClose {}
    unsafe impl Sync for KillOnClose {}

    impl Drop for KillOnClose {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a job handle this value owns and closes once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    /// Puts `process` in a new kill-on-close job. None, with a warning, when
    /// Windows refuses (the server then may outlive a crash of this process).
    pub(crate) fn kill_on_close(process: RawHandle, what: &str) -> Option<KillOnClose> {
        match assign(process) {
            Ok(job) => Some(job),
            Err(e) => {
                tracing::warn!("no watchdog for {what}, it may outlive a crash: {e}");
                None
            }
        }
    }

    fn assign(process: RawHandle) -> std::io::Result<KillOnClose> {
        // SAFETY: no security attributes and no name; returns null on failure.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let job = KillOnClose(handle);
        // SAFETY: the struct is plain old data, so all-zero bytes are valid.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is a valid JOBOBJECT_EXTENDED_LIMIT_INFORMATION of the size passed.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `process` is the handle of our own running child.
        if unsafe { AssignProcessToJobObject(job.0, process.cast()) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(job)
    }
}

/// Ask the OS for a free local port. Another process could take it before
/// llama-server binds it; that shows up as a fast start failure.
fn free_port() -> anyhow::Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").context("finding a free local port")?;
    Ok(listener.local_addr()?.port())
}

/// Last `n` lines of a (possibly large) log file; reads only its end.
fn log_tail(path: &Path, n: usize) -> String {
    const MAX_READ: u64 = 64 * 1024;
    let read = || -> std::io::Result<String> {
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(MAX_READ)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    match read() {
        Ok(text) => {
            let lines: Vec<&str> = text.lines().collect();
            lines[lines.len().saturating_sub(n)..].join("\n")
        }
        Err(e) => format!("(could not read log: {e})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> EngineSpec {
        EngineSpec {
            model_path: PathBuf::from("/models/m.gguf"),
            mmproj_path: None,
            ctx_per_slot: 4096,
            slots: 2,
            gpu_layers: -1,
            extra_args: vec![],
        }
    }

    /// Value following `flag` in `args`.
    fn value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        args.iter().position(|a| a == flag).map(|i| args[i + 1].as_str())
    }

    #[test]
    fn args_basic() {
        let args = spec().args(18080);
        assert_eq!(value(&args, "-m"), Some("/models/m.gguf"));
        assert_eq!(value(&args, "--host"), Some("127.0.0.1"));
        assert_eq!(value(&args, "--port"), Some("18080"));
        assert_eq!(value(&args, "-c"), Some("8192"), "total context is ctx_per_slot x slots");
        assert_eq!(value(&args, "-np"), Some("2"));
        assert_eq!(value(&args, "-ngl"), Some("999"), "-1 means all layers");
        assert_eq!(value(&args, "--reasoning-format"), Some("deepseek"));
        assert!(args.contains(&"--no-webui".to_string()));
        assert_eq!(value(&args, "--cache-ram"), Some("0"));
        assert!(!args.contains(&"--mmproj".to_string()));
    }

    #[test]
    fn args_mmproj_layers_and_extra() {
        let s = EngineSpec {
            mmproj_path: Some(PathBuf::from("/models/mmproj.gguf")),
            gpu_layers: 20,
            slots: 1,
            ctx_per_slot: 32768,
            extra_args: vec!["--flash-attn".into(), "on".into()],
            ..spec()
        };
        let args = s.args(9000);
        assert_eq!(value(&args, "--mmproj"), Some("/models/mmproj.gguf"));
        assert_eq!(value(&args, "-ngl"), Some("20"));
        assert_eq!(value(&args, "-c"), Some("32768"));
        assert_eq!(&args[args.len() - 2..], &["--flash-attn".to_string(), "on".to_string()], "extra args go last");
    }

    #[test]
    fn args_large_context_does_not_overflow() {
        let s = EngineSpec { ctx_per_slot: u32::MAX, slots: 4, ..spec() };
        let args = s.args(1);
        assert_eq!(value(&args, "-c"), Some((u64::from(u32::MAX) * 4).to_string().as_str()));
    }

    #[test]
    fn satisfies_rules() {
        let running = spec();
        assert!(running.satisfies(&running));
        assert!(running.satisfies(&EngineSpec { ctx_per_slot: 2048, slots: 1, ..spec() }), "smaller needs fit");
        assert!(!running.satisfies(&EngineSpec { ctx_per_slot: 8192, ..spec() }), "more context per slot");
        assert!(!running.satisfies(&EngineSpec { slots: 3, ..spec() }), "more slots");
        assert!(!running.satisfies(&EngineSpec { model_path: "/models/other.gguf".into(), ..spec() }));
        assert!(!running.satisfies(&EngineSpec { mmproj_path: Some("/models/mmproj.gguf".into()), ..spec() }));
        assert!(!running.satisfies(&EngineSpec { gpu_layers: 10, ..spec() }));
        assert!(!running.satisfies(&EngineSpec { extra_args: vec!["--flash-attn".into()], ..spec() }));
    }

    #[test]
    fn role_names() {
        assert_eq!(EngineRole::Main.as_str(), "main");
        assert_eq!(EngineRole::Helper.as_str(), "helper");
        assert_eq!(EngineRole::Router.as_str(), "router");
    }

    #[test]
    fn api_keys_are_long_and_fresh() {
        let a = random_key().unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, random_key().unwrap());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn watchdog_kills_the_server_only_once_its_pipe_closes() {
        let mut server = tokio::process::Command::new("sleep").arg("60").kill_on_drop(true).spawn().unwrap();
        let mut watchdog = spawn_watchdog(server.id().unwrap()).expect("/bin/sh starts");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(server.try_wait().unwrap().is_none(), "killed while this process is alive");
        // What the kernel does to the pipe when this process dies.
        drop(watchdog.stdin.take());
        let status = tokio::time::timeout(Duration::from_secs(5), server.wait()).await.expect("killed in time").unwrap();
        assert!(!status.success());
        let _ = watchdog.wait().await;
    }

    #[test]
    fn log_tail_keeps_last_lines() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.log");
        let text: String = (1..=50).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&p, text).unwrap();
        let tail = log_tail(&p, 3);
        assert_eq!(tail, "line 48\nline 49\nline 50");
        assert!(log_tail(&dir.path().join("missing.log"), 3).contains("could not read log"));
    }
}
