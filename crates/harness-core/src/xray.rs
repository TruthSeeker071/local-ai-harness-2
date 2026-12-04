//! Brain scan and brain dials: a Rust wrapper around the native `lah-brain`
//! tool (native/lah-brain, built on libllama), which runs the model itself
//! and reads its internal layer outputs (`l_out-N`).
//!
//! - `scan`: for chosen positions in a text, how much each layer changed the
//!   model's internal state ("activity"), and the "logit lens": the words the
//!   model would predict if it stopped at that layer (each layer's output passed
//!   through the final norm and the output matrix).
//! - `build_dial`: a steering vector from examples ("more like these, less like
//!   those"): per layer, the mean layer output over the positive texts minus the
//!   mean over the negative texts, saved as a llama.cpp control vector file that
//!   llama-server loads with `--control-vector-scaled FILE:STRENGTH`.
//!
//! Honest scope (shown in the UI): activity is how much a layer rewrote the
//! numbers, not "thinking"; the logit lens is a well-known approximation that
//! is rough in early layers; steering pushes the model's internal state in a
//! direction learned from your examples and can also change other things.
//!
//! The tool speaks JSON on stdout; it is spawned per job with a timeout, never
//! while the same model would not fit beside the running engine (the caller
//! stops the engine first when memory is short).

use anyhow::{bail, Context};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Longest a scan or dial build may run.
pub const BRAIN_TIMEOUT: Duration = Duration::from_secs(300);
/// Most positions one scan may lens (each costs one pass through the output matrix per layer).
pub const MAX_LENS_POSITIONS: usize = 4;
/// Most example texts per side for a dial build.
pub const MAX_DIAL_EXAMPLES: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanRequest {
    pub model_path: PathBuf,
    /// Exact text to run (usually the rendered chat template plus the answer so far).
    pub text: String,
    /// Token positions to lens (None = the last token). Indices into the tokenized text.
    #[serde(default)]
    pub positions: Option<Vec<usize>>,
    /// Words per layer in the lens.
    pub top_k: u32,
    /// GPU layers for the scan run (-1 = all).
    #[serde(default = "all_layers")]
    pub gpu_layers: i32,
    /// Optional brain dials to apply during the scan (file, strength), to see their effect inside.
    #[serde(default)]
    pub dials: Vec<(PathBuf, f32)>,
    /// Let the tool render a chat with the model's own template instead of
    /// scanning `text` as is (`text` is then ignored and may be empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ScanChat>,
}

/// A one-message chat for the tool to render: the user's message, the
/// assistant turn opened (with thinking switched off for models that think,
/// unless `thinking`), then the answer so far.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanChat {
    pub user: String,
    #[serde(default)]
    pub answer_so_far: String,
    #[serde(default)]
    pub thinking: bool,
}

fn all_layers() -> i32 {
    -1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LensGuess {
    pub text: String,
    pub prob: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LensLayer {
    /// 0-based layer index.
    pub layer: u32,
    pub top: Vec<LensGuess>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LensPosition {
    pub token_index: usize,
    /// The token at that position.
    pub token: String,
    /// What the model actually predicts next at the final layer (same as the last LensLayer).
    pub layers: Vec<LensLayer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrainScan {
    pub n_layers: u32,
    pub n_embd: u32,
    /// Token pieces of the scanned text.
    pub tokens: Vec<String>,
    /// activity[layer][token]: how much that layer changed that token's state,
    /// as |l_out(L) - l_out(L-1)| / |l_out(L-1)| (layer 0 against the input
    /// embedding), clipped to 0..=1 for display. Only for the last 64 tokens.
    pub activity: Vec<Vec<f32>>,
    /// Index of the first token `activity` covers.
    pub activity_from: usize,
    pub lens: Vec<LensPosition>,
    pub secs: f32,
    /// Plain caveats to show with the result.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialBuildRequest {
    pub model_path: PathBuf,
    pub positive: Vec<String>,
    pub negative: Vec<String>,
    /// Where to write the control vector GGUF.
    pub out_path: PathBuf,
    #[serde(default = "all_layers")]
    pub gpu_layers: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialBuild {
    pub n_layers: u32,
    /// Size of the difference per layer (where the concept lives most strongly).
    pub layer_strength: Vec<f32>,
    /// Suggested layers to apply it to (inclusive).
    pub layer_start: u32,
    pub layer_end: u32,
    /// A strength that gives a clear but sane effect on this model.
    pub recommended_strength: f32,
    pub secs: f32,
    pub notes: Vec<String>,
}

/// Name of the tool (Tauri sidecars may also carry the target triple).
const TOOL_NAME: &str = "lah-brain";
/// Lines of the tool's stderr kept for error messages.
const STDERR_TAIL: usize = 6;
/// Most words per layer the tool returns (keep in step with native/lah-brain).
pub const MAX_TOP_K: u32 = 50;
/// Largest dial strength a scan accepts (keep in step with native/lah-brain).
pub const MAX_SCAN_DIAL_STRENGTH: f32 = 8.0;

/// `LAH_BRAIN` env var, then `lah-brain` (or `lah-brain-<triple>`) next to the
/// current executable, then PATH.
pub fn find_brain_tool() -> Option<PathBuf> {
    find_brain_tool_beside(None)
}

/// `find_brain_tool`, also looking in the folder of the llama-server in use
/// (before PATH): the sidecars are built and bundled side by side, so a
/// llama-server set by hand (or the dev `binaries/` folder) brings its
/// `lah-brain` with it.
pub fn find_brain_tool_beside(llama_server: Option<&Path>) -> Option<PathBuf> {
    use crate::engine::is_executable;
    if let Some(p) = std::env::var_os("LAH_BRAIN") {
        let p = PathBuf::from(p);
        if is_executable(&p) {
            return Some(p);
        }
        tracing::warn!(path = %p.display(), "LAH_BRAIN is not an executable file, ignoring it");
    }
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let server_dir = llama_server.and_then(Path::parent).map(Path::to_path_buf);
    if let Some(found) = exe_dir.into_iter().chain(server_dir).find_map(|dir| brain_tool_in(&dir)) {
        return Some(found);
    }
    let plain = format!("{TOOL_NAME}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(&plain)).find(|p| is_executable(p))
}

/// `lah-brain` or `lah-brain-<triple>` (the Tauri sidecar name) in `dir`.
fn brain_tool_in(dir: &Path) -> Option<PathBuf> {
    use crate::engine::{is_executable, target_triple};
    let mut names = vec![format!("{TOOL_NAME}{}", std::env::consts::EXE_SUFFIX)];
    if let Some(triple) = target_triple() {
        names.push(format!("{TOOL_NAME}-{triple}{}", std::env::consts::EXE_SUFFIX));
    }
    names.into_iter().map(|n| dir.join(n)).find(|p| is_executable(p))
}

/// Run `lah-brain scan` with the request as JSON on stdin; parse its JSON.
/// Errors carry the tool's last stderr lines in plain words.
pub async fn scan(tool: &Path, req: &ScanRequest) -> anyhow::Result<BrainScan> {
    scan_with(tool, req, BRAIN_TIMEOUT, |_| {}).await
}

/// `scan` with a time limit and a callback for the tool's progress lines
/// (plain sentences such as "Loading the model into memory").
pub async fn scan_with(
    tool: &Path,
    req: &ScanRequest,
    timeout: Duration,
    on_progress: impl FnMut(&str) + Send,
) -> anyhow::Result<BrainScan> {
    check_scan_request(req)?;
    let body = serde_json::to_vec(req).context("encoding the scan request")?;
    let out = run_tool(tool, "scan", &body, timeout, on_progress).await?;
    let scan: BrainScan = parse_result(&out, "brain scan")?;
    if scan.lens.is_empty() || scan.activity.len() != scan.n_layers as usize {
        bail!("the brain scan tool gave an incomplete result (no layer guesses or a missing activity row)");
    }
    Ok(scan)
}

/// Run `lah-brain steer`; validates example counts (1..=MAX_DIAL_EXAMPLES per
/// side, non-empty texts) first.
pub async fn build_dial(tool: &Path, req: &DialBuildRequest) -> anyhow::Result<DialBuild> {
    build_dial_with(tool, req, BRAIN_TIMEOUT, |_| {}).await
}

/// `build_dial` with a time limit and a progress callback.
pub async fn build_dial_with(
    tool: &Path,
    req: &DialBuildRequest,
    timeout: Duration,
    on_progress: impl FnMut(&str) + Send,
) -> anyhow::Result<DialBuild> {
    check_dial_request(req)?;
    let body = serde_json::to_vec(req).context("encoding the dial request")?;
    let out = run_tool(tool, "steer", &body, timeout, on_progress).await?;
    let built: DialBuild = parse_result(&out, "brain dial")?;
    if built.layer_strength.len() != built.n_layers as usize || built.layer_start > built.layer_end {
        bail!("the brain dial tool gave an inconsistent result (layer list or layer range)");
    }
    if !req.out_path.is_file() {
        bail!("the brain dial tool finished but did not save the dial file {}", req.out_path.display());
    }
    Ok(built)
}

/// llama-server arguments for applied dials: one `--control-vector-scaled
/// FILE:STRENGTH` per dial (strength 0 skipped) and one
/// `--control-vector-layer-range START END` covering the union of their ranges.
/// Each dial file holds zeros outside its own range (native/lah-brain), so
/// the union range still pushes every dial only on its own layers.
///
/// llama-server (b11476) adds repeated `--control-vector-scaled` flags
/// together, the same as its comma-separated form. It splits each value at
/// commas and each item at every ':' (more than one ':' is refused, and the
/// engine then does not start), so a dial whose path contains a comma or a
/// ':' is skipped with a warning. On Windows the paths are therefore relative
/// to the data folder (llama-server's working folder there), with no drive letter.
pub fn dial_args(dials: &[(PathBuf, f32, u32, u32)]) -> Vec<String> {
    let mut args = Vec::new();
    let mut range: Option<(u32, u32)> = None;
    for (path, strength, start, end) in dials {
        if *strength == 0.0 || !strength.is_finite() {
            continue;
        }
        let shown = path.to_string_lossy();
        if shown.contains([',', ':']) {
            tracing::warn!(path = %shown, "skipping a brain dial whose file path contains a comma or a colon (llama-server cannot read it)");
            continue;
        }
        args.push("--control-vector-scaled".to_string());
        args.push(format!("{shown}:{strength}"));
        let (lo, hi) = ((*start).min(*end), (*start).max(*end));
        range = Some(match range {
            None => (lo, hi),
            Some((a, b)) => (a.min(lo), b.max(hi)),
        });
    }
    if let Some((lo, hi)) = range {
        args.push("--control-vector-layer-range".to_string());
        args.push(lo.to_string());
        args.push(hi.to_string());
    }
    args
}

fn check_scan_request(req: &ScanRequest) -> anyhow::Result<()> {
    if !req.model_path.is_file() {
        bail!("the model file is missing: {}", req.model_path.display());
    }
    match &req.chat {
        Some(chat) if chat.user.trim().is_empty() => bail!("there is no message to scan"),
        None if req.text.trim().is_empty() => bail!("there is no text to scan"),
        _ => {}
    }
    if req.top_k == 0 || req.top_k > MAX_TOP_K {
        bail!("the number of words per layer must be between 1 and {MAX_TOP_K}");
    }
    if req.positions.as_ref().is_some_and(|p| p.len() > MAX_LENS_POSITIONS) {
        bail!("at most {MAX_LENS_POSITIONS} positions can be looked at in one scan");
    }
    for (file, strength) in &req.dials {
        if !strength.is_finite() || strength.abs() > MAX_SCAN_DIAL_STRENGTH {
            bail!("a dial strength must be between -{MAX_SCAN_DIAL_STRENGTH} and {MAX_SCAN_DIAL_STRENGTH}");
        }
        if !file.is_file() {
            bail!("a brain dial file is missing: {}", file.display());
        }
    }
    Ok(())
}

fn check_dial_request(req: &DialBuildRequest) -> anyhow::Result<()> {
    if !req.model_path.is_file() {
        bail!("the model file is missing: {}", req.model_path.display());
    }
    for (side, texts) in [("\"more like these\"", &req.positive), ("\"less like these\"", &req.negative)] {
        if texts.is_empty() {
            bail!("a dial needs at least one example under {side}");
        }
        if texts.len() > MAX_DIAL_EXAMPLES {
            bail!("a dial takes at most {MAX_DIAL_EXAMPLES} examples under {side}");
        }
        if texts.iter().any(|t| t.trim().is_empty()) {
            bail!("one of the examples under {side} is empty");
        }
    }
    if req.out_path.as_os_str().is_empty() {
        bail!("there is no place to save the dial");
    }
    match req.out_path.parent() {
        Some(dir) if dir.as_os_str().is_empty() || dir.is_dir() => {}
        _ => bail!("the folder for the dial file does not exist: {}", req.out_path.display()),
    }
    Ok(())
}

/// Parse the tool's stdout as `T`, or its `{"error": ...}` as an error.
fn parse_result<T: serde::de::DeserializeOwned>(out: &[u8], what: &str) -> anyhow::Result<T> {
    if let Some(msg) = tool_error(out) {
        bail!("the {what} failed: {msg}");
    }
    serde_json::from_slice(out).with_context(|| {
        let shown = String::from_utf8_lossy(&out[..out.len().min(200)]).into_owned();
        format!("the {what} tool gave an answer this app cannot read: {shown:?}")
    })
}

fn tool_error(out: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(out).ok()?;
    v.get("error")?.as_str().map(str::to_string)
}

/// Spawn `tool command`, write `request` to its stdin, collect stdout, pass
/// "progress: ..." stderr lines to `on_progress`, and keep the last stderr
/// lines for errors. Killed when `timeout` passes (or the future is dropped).
async fn run_tool(
    tool: &Path,
    command: &str,
    request: &[u8],
    timeout: Duration,
    mut on_progress: impl FnMut(&str) + Send,
) -> anyhow::Result<Vec<u8>> {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let what = if command == "scan" { "brain scan" } else { "brain dial build" };
    // The tool stops itself a little before the app gives up on it, so it can
    // still say why in plain words.
    let tool_secs = timeout.as_secs().saturating_sub(5).max(1);
    let mut cmd = tokio::process::Command::new(tool);
    cmd.arg(command)
        .env("LAH_BRAIN_TIMEOUT_SECS", tool_secs.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // CREATE_NO_WINDOW: the tool is a console program; without this a console
    // window flashes up next to the (GUI) app.
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd
        .spawn()
        .with_context(|| format!("could not start the brain tool ({})", tool.display()))?;
    // Windows: a kill-on-close job, so the tool dies with the app (a crash or
    // Task Manager included) and with any helper it started. Dropped when this
    // function returns, which only ends a tool that is already gone or timed out.
    #[cfg(windows)]
    let _job = child.raw_handle().and_then(|h| crate::engine::job::kill_on_close(h, "the brain tool"));
    let mut stdin = child.stdin.take().context("brain tool stdin")?;
    let mut stdout = child.stdout.take().context("brain tool stdout")?;
    let stderr = child.stderr.take().context("brain tool stderr")?;

    let work = async {
        let write = async {
            // A tool that exits early closes the pipe; its exit status explains why.
            let _ = stdin.write_all(request).await;
            let _ = stdin.shutdown().await;
            drop(stdin);
        };
        let read_out = async {
            let mut buf = Vec::new();
            stdout.read_to_end(&mut buf).await.map(|_| buf)
        };
        let read_err = async {
            let mut tail: VecDeque<String> = VecDeque::with_capacity(STDERR_TAIL);
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(msg) = line.strip_prefix("progress: ") {
                    on_progress(msg.trim());
                }
                if line.trim().is_empty() {
                    continue;
                }
                if tail.len() == STDERR_TAIL {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
            tail
        };
        let ((), out, tail) = tokio::join!(write, read_out, read_err);
        let status = child.wait().await;
        (out, tail, status)
    };

    let (out, tail, status) = match tokio::time::timeout(timeout, work).await {
        Ok(done) => done,
        Err(_) => {
            let _ = child.start_kill();
            bail!(
                "the {what} took longer than {} and was stopped; try a shorter text or a smaller model",
                plain_duration(timeout)
            );
        }
    };
    let status = status.with_context(|| format!("waiting for the {what}"))?;
    let out = out.with_context(|| format!("reading the {what} result"))?;
    if status.success() {
        return Ok(out);
    }
    let said = tool_error(&out);
    let last = tail.iter().map(String::as_str).collect::<Vec<_>>().join(" | ");
    let code = status.code().map(|c| c.to_string()).unwrap_or_else(|| "none (stopped by a signal)".to_string());
    match (said, last.is_empty()) {
        (Some(msg), true) => bail!("the {what} failed: {msg}"),
        (Some(msg), false) => bail!("the {what} failed: {msg} (exit code {code}; last messages: {last})"),
        (None, true) => bail!("the {what} failed without saying why (exit code {code})"),
        (None, false) => bail!("the {what} failed (exit code {code}; last messages: {last})"),
    }
}

fn plain_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 60 && secs.is_multiple_of(60) {
        let m = secs / 60;
        format!("{m} minute{}", if m == 1 { "" } else { "s" })
    } else {
        format!("{:.1} seconds", d.as_secs_f32())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_durations() {
        assert_eq!(plain_duration(Duration::from_secs(300)), "5 minutes");
        assert_eq!(plain_duration(Duration::from_secs(60)), "1 minute");
        assert_eq!(plain_duration(Duration::from_millis(1500)), "1.5 seconds");
    }

    #[test]
    fn scan_request_without_chat_serializes_like_the_contract() {
        let req = ScanRequest {
            model_path: "/m.gguf".into(),
            text: "hi".into(),
            positions: None,
            top_k: 5,
            gpu_layers: -1,
            dials: vec![],
            chat: None,
        };
        let v = serde_json::to_value(&req).unwrap();
        assert!(v.get("chat").is_none());
        let back: ScanRequest = serde_json::from_value(serde_json::json!({
            "model_path": "/m.gguf", "text": "hi", "top_k": 5
        }))
        .unwrap();
        assert_eq!(back, req);
    }
}
