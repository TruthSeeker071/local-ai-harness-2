//! `xray` without a model: `dial_args`, request checks, and the wrapper
//! driving a fake `lah-brain` (a shell script) for JSON parsing, errors,
//! progress lines, timeouts and kill on drop.

// The fake brain tools here are shell scripts, so most of this file is Unix only.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use harness_core::xray::{
    build_dial, build_dial_with, dial_args, scan, scan_with, DialBuildRequest, ScanChat, ScanRequest, MAX_DIAL_EXAMPLES,
    MAX_LENS_POSITIONS,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SCAN_JSON: &str = r#"{"n_layers":2,"n_embd":4,"tokens":["The"," capital"],"activity":[[0.5,0.25],[0.75,1.0]],"activity_from":0,"lens":[{"token_index":1,"token":" capital","layers":[{"layer":0,"top":[{"text":"ouc","prob":0.01}]},{"layer":1,"top":[{"text":" Paris","prob":0.83},{"text":" **","prob":0.1}]}]}],"secs":0.5,"notes":["Activity is a measurement of change."]}"#;

fn dial_json(n_layers: usize) -> String {
    let strengths: Vec<String> = (0..n_layers).map(|i| format!("0.{}", i + 1)).collect();
    format!(
        r#"{{"n_layers":{n_layers},"layer_strength":[{}],"layer_start":1,"layer_end":2,"recommended_strength":1.5,"secs":0.2,"notes":["It works only with the model it was built for."]}}"#,
        strengths.join(",")
    )
}

/// A temp folder with a stand-in model file.
struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("model.gguf"), b"GGUF").unwrap();
        Fixture { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn model(&self) -> PathBuf {
        self.path("model.gguf")
    }

    /// Write an executable fake tool. `body` runs after the request is saved
    /// to `request.json` and the command to `command.txt` (unless `body`
    /// starts with `#raw`, which skips reading stdin).
    #[cfg(unix)]
    fn tool(&self, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = self.dir.path().display().to_string();
        let script = if let Some(raw) = body.strip_prefix("#raw\n") {
            format!("#!/bin/sh\n{raw}\n")
        } else {
            format!("#!/bin/sh\ncat > '{dir}/request.json'\necho \"$1\" > '{dir}/command.txt'\n{body}\n")
        };
        let path = self.path("lah-brain");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn request(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(self.path("request.json")).unwrap()).unwrap()
    }

    fn command(&self) -> String {
        std::fs::read_to_string(self.path("command.txt")).unwrap().trim().to_string()
    }

    fn scan_req(&self) -> ScanRequest {
        ScanRequest {
            model_path: self.model(),
            text: "The capital".into(),
            positions: None,
            top_k: 5,
            gpu_layers: -1,
            dials: vec![],
            chat: None,
        }
    }

    fn dial_req(&self) -> DialBuildRequest {
        DialBuildRequest {
            model_path: self.model(),
            positive: vec!["What a lovely day!".into()],
            negative: vec!["Everything is grey.".into()],
            out_path: self.path("dial.gguf"),
            gpu_layers: -1,
        }
    }
}

fn shell_quote_json(json: &str) -> String {
    format!("printf '%s' '{}'", json.replace('\'', "'\\''"))
}

// ---------------------------------------------------------------- dial_args

#[test]
fn dial_args_empty_and_zero_strength_give_nothing() {
    assert!(dial_args(&[]).is_empty());
    let dials = vec![(PathBuf::from("/d/a.gguf"), 0.0, 3, 5), (PathBuf::from("/d/b.gguf"), f32::NAN, 3, 5)];
    assert!(dial_args(&dials).is_empty(), "strength 0 and NaN are skipped, and no layer range is added");
}

#[test]
fn dial_args_one_flag_per_dial_and_the_union_of_ranges() {
    let dials = vec![
        (PathBuf::from("/data/dials/cheerful.gguf"), 1.5, 12, 17),
        (PathBuf::from("/data/dials/formal.gguf"), -0.5, 8, 14),
        (PathBuf::from("/data/dials/off.gguf"), 0.0, 1, 23),
    ];
    assert_eq!(
        dial_args(&dials),
        vec![
            "--control-vector-scaled",
            "/data/dials/cheerful.gguf:1.5",
            "--control-vector-scaled",
            "/data/dials/formal.gguf:-0.5",
            "--control-vector-layer-range",
            "8",
            "17",
        ]
    );
}

#[test]
fn dial_args_swapped_range_and_comma_paths() {
    let dials = vec![(PathBuf::from("/d/a.gguf"), 2.0, 9, 4), (PathBuf::from("/d/x,y.gguf"), 1.0, 1, 20)];
    assert_eq!(
        dial_args(&dials),
        vec!["--control-vector-scaled", "/d/a.gguf:2", "--control-vector-layer-range", "4", "9"],
        "a reversed range is put in order; a path with a comma (which llama-server would split) is skipped"
    );
}

/// llama-server b11476 splits each `FILE:STRENGTH` at every ':' and refuses
/// three parts, so a Windows path ("C:\\...") would stop the engine from
/// starting at all. Such a path is skipped; a relative one goes through.
#[test]
fn dial_args_skip_paths_with_a_colon() {
    let dials = vec![
        (PathBuf::from(r"C:\Users\me\AppData\Roaming\app\dials\a.gguf"), 1.0, 2, 3),
        (PathBuf::from("dials/b.gguf"), 0.5, 4, 5),
    ];
    assert_eq!(dial_args(&dials), vec!["--control-vector-scaled", "dials/b.gguf:0.5", "--control-vector-layer-range", "4", "5"]);
}

// ---------------------------------------------------------------- request checks (no tool is started)

#[tokio::test]
async fn scan_requests_are_checked_before_starting_the_tool() {
    let f = Fixture::new();
    let no_tool = f.path("does-not-exist");
    let check = |req: ScanRequest, want: &'static str| {
        let no_tool = no_tool.clone();
        async move {
            let err = format!("{:#}", scan(&no_tool, &req).await.unwrap_err());
            assert!(err.contains(want), "{err:?} should mention {want:?}");
        }
    };
    check(ScanRequest { model_path: f.path("missing.gguf"), ..f.scan_req() }, "model file is missing").await;
    check(ScanRequest { text: "  ".into(), ..f.scan_req() }, "no text to scan").await;
    check(
        ScanRequest { chat: Some(ScanChat { user: " ".into(), answer_so_far: String::new(), thinking: false }), ..f.scan_req() },
        "no message to scan",
    )
    .await;
    check(ScanRequest { top_k: 0, ..f.scan_req() }, "words per layer").await;
    check(ScanRequest { top_k: 51, ..f.scan_req() }, "words per layer").await;
    check(ScanRequest { positions: Some(vec![0; MAX_LENS_POSITIONS + 1]), ..f.scan_req() }, "at most").await;
    check(ScanRequest { dials: vec![(f.model(), 9.0)], ..f.scan_req() }, "dial strength").await;
    check(ScanRequest { dials: vec![(f.path("gone.gguf"), 1.0)], ..f.scan_req() }, "dial file is missing").await;
    // With a chat, an empty `text` is fine: the request reaches the (missing) tool.
    let req = ScanRequest {
        text: String::new(),
        chat: Some(ScanChat { user: "Hi".into(), answer_so_far: String::new(), thinking: false }),
        ..f.scan_req()
    };
    let err = format!("{:#}", scan(&no_tool, &req).await.unwrap_err());
    assert!(err.contains("could not start the brain tool"), "{err}");
}

#[tokio::test]
async fn dial_requests_are_checked_before_starting_the_tool() {
    let f = Fixture::new();
    let no_tool = f.path("does-not-exist");
    let cases: Vec<(DialBuildRequest, &str)> = vec![
        (DialBuildRequest { positive: vec![], ..f.dial_req() }, "at least one example"),
        (DialBuildRequest { negative: vec![], ..f.dial_req() }, "at least one example"),
        (DialBuildRequest { positive: vec!["x".into(); MAX_DIAL_EXAMPLES + 1], ..f.dial_req() }, "at most"),
        (DialBuildRequest { negative: vec!["ok".into(), "\n".into()], ..f.dial_req() }, "is empty"),
        (DialBuildRequest { out_path: f.path("no/such/folder/d.gguf"), ..f.dial_req() }, "folder for the dial file"),
        (DialBuildRequest { model_path: f.path("missing.gguf"), ..f.dial_req() }, "model file is missing"),
    ];
    for (req, want) in cases {
        let err = format!("{:#}", build_dial(&no_tool, &req).await.unwrap_err());
        assert!(err.contains(want), "{err:?} should mention {want:?}");
    }
}

// ---------------------------------------------------------------- fake tool

#[cfg(unix)]
#[tokio::test]
async fn scan_sends_json_on_stdin_and_parses_the_answer_and_progress() {
    let f = Fixture::new();
    let tool = f.tool(&format!(
        "echo 'progress: Loading the model into memory' >&2\necho 'llama: some log line' >&2\necho 'progress: Scan finished in 0.5 seconds' >&2\n{}",
        shell_quote_json(SCAN_JSON)
    ));
    let req = ScanRequest {
        text: String::new(),
        positions: Some(vec![1]),
        dials: vec![(f.model(), -1.5)],
        chat: Some(ScanChat { user: "Complete the sentence: The capital of France is".into(), answer_so_far: String::new(), thinking: false }),
        ..f.scan_req()
    };
    let progress = Arc::new(Mutex::new(Vec::<String>::new()));
    let p = progress.clone();
    let out = scan_with(&tool, &req, Duration::from_secs(30), move |m| p.lock().unwrap().push(m.to_string())).await.unwrap();

    assert_eq!(f.command(), "scan");
    let sent = f.request();
    assert_eq!(sent["top_k"], 5);
    assert_eq!(sent["positions"], serde_json::json!([1]));
    assert_eq!(sent["chat"]["user"], "Complete the sentence: The capital of France is");
    assert_eq!(sent["dials"][0][1], -1.5);
    assert_eq!(sent["dials"][0][0], f.model().display().to_string());

    assert_eq!(out.n_layers, 2);
    assert_eq!(out.tokens, vec!["The", " capital"]);
    assert_eq!(out.activity[1][1], 1.0);
    assert_eq!(out.lens[0].layers[1].top[0].text, " Paris");
    assert!((out.lens[0].layers[1].top[0].prob - 0.83).abs() < 1e-6);
    assert_eq!(*progress.lock().unwrap(), vec!["Loading the model into memory", "Scan finished in 0.5 seconds"]);
}

#[cfg(unix)]
#[tokio::test]
async fn tool_errors_come_back_in_plain_words_with_the_last_messages() {
    let f = Fixture::new();
    // The tool's own {"error": ...} plus a failing exit code.
    let tool = f.tool(&format!(
        "echo 'llama_model_load: error loading model' >&2\n{}\nexit 2",
        shell_quote_json(r#"{"error":"this model file could not be loaded"}"#)
    ));
    let err = format!("{:#}", scan(&tool, &f.scan_req()).await.unwrap_err());
    assert!(err.contains("the brain scan failed: this model file could not be loaded"), "{err}");
    assert!(err.contains("exit code 2"), "{err}");
    assert!(err.contains("error loading model"), "the last stderr lines are kept: {err}");

    // A crash without any JSON.
    let tool = f.tool("echo 'GGML_ASSERT failed' >&2\nkill -9 $$");
    let err = format!("{:#}", scan(&tool, &f.scan_req()).await.unwrap_err());
    assert!(err.contains("the brain scan failed (exit code none (stopped by a signal)"), "{err}");
    assert!(err.contains("GGML_ASSERT failed"), "{err}");

    // Success exit code but an {"error": ...} answer.
    let tool = f.tool(&shell_quote_json(r#"{"error":"the text is longer than 2048 pieces"}"#));
    let err = format!("{:#}", scan(&tool, &f.scan_req()).await.unwrap_err());
    assert!(err.contains("the brain scan failed: the text is longer than 2048 pieces"), "{err}");

    // Output that is not the expected JSON.
    let tool = f.tool("echo 'hello'");
    let err = format!("{:#}", scan(&tool, &f.scan_req()).await.unwrap_err());
    assert!(err.contains("gave an answer this app cannot read"), "{err}");

    // JSON of the right shape but incomplete (no lens).
    let tool = f.tool(&shell_quote_json(&SCAN_JSON.replace(r#""lens":[{"#, r#""lens":[],"x":[{"#)));
    let err = format!("{:#}", scan(&tool, &f.scan_req()).await.unwrap_err());
    assert!(err.contains("incomplete result"), "{err}");

    // Silent failure.
    let tool = f.tool("exit 3");
    let err = format!("{:#}", scan(&tool, &f.scan_req()).await.unwrap_err());
    assert!(err.contains("failed without saying why (exit code 3)"), "{err}");
}

#[cfg(unix)]
#[tokio::test]
async fn build_dial_parses_the_answer_and_checks_the_file() {
    let f = Fixture::new();
    let out = f.path("dial.gguf");
    let tool = f.tool(&format!(
        "echo 'progress: Reading example 1 of 2' >&2\n: > '{}'\n{}",
        out.display(),
        shell_quote_json(&dial_json(4))
    ));
    let progress = Arc::new(Mutex::new(Vec::<String>::new()));
    let p = progress.clone();
    let built = build_dial_with(&tool, &f.dial_req(), Duration::from_secs(30), move |m| p.lock().unwrap().push(m.to_string()))
        .await
        .unwrap();
    assert_eq!(f.command(), "steer");
    let sent = f.request();
    assert_eq!(sent["positive"][0], "What a lovely day!");
    assert_eq!(sent["out_path"], out.display().to_string());
    assert_eq!(built.n_layers, 4);
    assert_eq!(built.layer_strength.len(), 4);
    assert_eq!((built.layer_start, built.layer_end), (1, 2));
    assert_eq!(built.recommended_strength, 1.5);
    assert_eq!(*progress.lock().unwrap(), vec!["Reading example 1 of 2"]);

    // Claims success but saved nothing.
    std::fs::remove_file(&out).unwrap();
    let tool = f.tool(&shell_quote_json(&dial_json(4)));
    let err = format!("{:#}", build_dial(&tool, &f.dial_req()).await.unwrap_err());
    assert!(err.contains("did not save the dial file"), "{err}");

    // A layer list that does not match the layer count.
    let tool = f.tool(&format!(": > '{}'\n{}", out.display(), shell_quote_json(&dial_json(4).replace(r#""n_layers":4"#, r#""n_layers":5"#))));
    let err = format!("{:#}", build_dial(&tool, &f.dial_req()).await.unwrap_err());
    assert!(err.contains("inconsistent result"), "{err}");
}

fn process_gone(pid: u32) -> bool {
    // Gone, or a zombie waiting to be reaped (it no longer runs).
    let out = std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
    let stat = String::from_utf8_lossy(&out.stdout).trim().to_string();
    stat.is_empty() || stat.starts_with('Z')
}

fn wait_gone(pid: u32) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if process_gone(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn read_pid(path: &Path) -> u32 {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(s) = std::fs::read_to_string(path)
            && let Ok(pid) = s.trim().parse()
        {
            return pid;
        }
        assert!(Instant::now() < until, "the fake tool never wrote its pid");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_tool_that_hangs_is_stopped_at_the_time_limit() {
    let f = Fixture::new();
    let pid_file = f.path("pid");
    let tool = f.tool(&format!(
        "echo \"$LAH_BRAIN_TIMEOUT_SECS\" > '{}/tool-timeout.txt'\necho $$ > '{}'\nexec sleep 30",
        f.dir.path().display(),
        pid_file.display()
    ));
    let started = Instant::now();
    let err = format!("{:#}", scan_with(&tool, &f.scan_req(), Duration::from_secs(2), |_| {}).await.unwrap_err());
    assert!(started.elapsed() < Duration::from_secs(10), "took {:?}", started.elapsed());
    assert!(err.contains("the brain scan took longer than 2.0 seconds and was stopped"), "{err}");
    // The tool is told to stop itself a little earlier (at least 1 second).
    assert_eq!(std::fs::read_to_string(f.path("tool-timeout.txt")).unwrap().trim(), "1");
    assert!(wait_gone(read_pid(&pid_file)), "the hung tool was not killed");
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_the_job_kills_the_tool() {
    let f = Fixture::new();
    let pid_file = f.path("pid");
    let tool = f.tool(&format!("echo $$ > '{}'\nexec sleep 30", pid_file.display()));
    let req = f.dial_req();
    let job = tokio::spawn(async move { build_dial(&tool, &req).await });
    let pid = tokio::task::spawn_blocking(move || read_pid(&pid_file)).await.unwrap();
    assert!(!process_gone(pid));
    job.abort();
    let _ = job.await;
    assert!(tokio::task::spawn_blocking(move || wait_gone(pid)).await.unwrap(), "the tool outlived its job");
}
