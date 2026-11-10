//! Runs the built `harness` binary. Commands that need no engine always run;
//! `run` and `team` use a temp data dir with the dev model symlinked in and
//! skip (with a note) when the dev model or llama-server is missing.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;

/// One engine at a time.
static LIVE: Mutex<()> = Mutex::new(());

const DEV_MODEL_ID: &str = "qwen3.5-2b";
const DEV_MODEL_FILE: &str = "Qwen3.5-2B-Q4_K_M.gguf";

fn harness(data_dir: &Path, args: &[&str]) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_harness2"))
        .arg("--data-dir")
        .arg(data_dir)
        .args(args)
        .output()
        .expect("run harness");
    println!("$ harness {}\n{}", args.join(" "), String::from_utf8_lossy(&out.stdout));
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        println!("(stderr)\n{err}");
    }
    out
}

fn json(out: &Output) -> Value {
    assert!(out.status.success(), "exit {:?}: {}", out.status, String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("JSON on stdout")
}

/// Temp data dir with the dev model symlinked into models/qwen3.5-2b/, or None.
fn linked_data_dir() -> Option<tempfile::TempDir> {
    let model = std::env::var_os("LAH_DEV_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| harness_core::paths::v1_models_folder().unwrap_or_else(harness_core::paths::models_dir).join(DEV_MODEL_ID).join(DEV_MODEL_FILE));
    if !model.is_file() || harness_core::engine::find_llama_server().is_none() {
        eprintln!("note: dev model or llama-server missing, skipping");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("models").join(DEV_MODEL_ID);
    std::fs::create_dir_all(&target).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&model, target.join(DEV_MODEL_FILE)).unwrap();
    // Symlinks need Developer Mode on Windows; a hard link only the same volume.
    #[cfg(not(unix))]
    std::fs::hard_link(&model, target.join(DEV_MODEL_FILE)).unwrap();
    Some(dir)
}

#[test]
fn scan_status_and_models_on_a_simulated_mac() {
    let dir = tempfile::tempdir().unwrap();
    let scan = json(&harness(dir.path(), &["--sim", "mac-16gb", "--json", "scan"]));
    assert_eq!(scan["simulated"], "mac-16gb");
    assert!(harness(dir.path(), &["scan"]).status.success());

    let status = json(&harness(dir.path(), &["--sim", "mac-16gb", "--json", "status"]));
    assert_eq!(status["setup_needed"], true);
    assert_eq!(status["default_model"]["model_id"], "qwen3.5-9b");
    let human = harness(dir.path(), &["--sim", "mac-16gb", "status"]);
    assert!(String::from_utf8_lossy(&human.stdout).contains("harness pull --default"));

    let models = json(&harness(dir.path(), &["--sim", "mac-16gb", "--json", "models"]));
    let rows = models.as_array().unwrap();
    assert!(rows.iter().any(|r| r["id"] == "qwen3.5-9b" && r["fit"] == "comfortable"));
    assert!(harness(dir.path(), &["--sim", "mac-16gb", "models"]).status.success());

    let bad = harness(dir.path(), &["--sim", "mac-3gb", "status"]);
    assert!(!bad.status.success());
}

#[test]
fn matrix_covers_every_profile_and_task() {
    let dir = tempfile::tempdir().unwrap();
    let cells = json(&harness(dir.path(), &["--json", "matrix"]));
    let cells = cells.as_array().unwrap();
    assert_eq!(cells.len(), harness_core::hardware::profile_names().len() * 6);
    let at = |profile: &str, request: &str| {
        cells.iter().find(|c| c["profile"] == profile && c["request"] == request).unwrap()["pick"]["model_id"].clone()
    };
    assert_eq!(at("mac-16gb", "chat"), "qwen3.5-9b");
    assert_eq!(at("mac-32gb", "chat"), "qwen3.6-35b-a3b");
    let human = harness(dir.path(), &["matrix"]);
    assert!(human.status.success());
    assert!(String::from_utf8_lossy(&human.stdout).lines().count() >= 12);
}

#[test]
fn pick_several_requests() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("photo.png");
    std::fs::write(&image, b"\x89PNG\r\n\x1a\n").unwrap();
    let code = dir.path().join("main.py");
    std::fs::write(&code, "def average(xs):\n    return sum(xs) / len(xs)\n").unwrap();
    let image = image.to_str().unwrap();
    let code = code.to_str().unwrap();

    let chat = json(&harness(dir.path(), &["--sim", "mac-16gb", "--json", "pick", "hi, what's a good name for a cat?"]));
    assert_eq!(chat["classification"]["task"], "chat");
    assert_eq!(chat["pick"]["model_id"], "qwen3.5-9b");

    let vision = json(&harness(dir.path(), &["--sim", "mac-8gb", "--json", "pick", "What is in this picture?", "--image", image]));
    assert_eq!(vision["classification"]["task"], "vision");
    assert_eq!(vision["pick"]["with_mmproj"], true);

    let fix = json(&harness(dir.path(), &["--sim", "mac-32gb", "--json", "pick", "Why does this crash on an empty list?", "--file", code]));
    assert_eq!(fix["classification"]["task"], "code");

    let research = json(&harness(
        dir.path(),
        &["--sim", "mac-64gb", "--json", "pick", "Research and compare React, Vue and Svelte using web sources: performance, ecosystem and learning curve. Cite sources."],
    ));
    assert_eq!(research["team"]["mode"], "team");
    assert!(research["team"]["helpers_parallel"].as_u64().unwrap() >= 3);

    let hot = json(&harness(dir.path(), &["--sim", "mac-16gb", "--json", "pick", "hi, what's a good name for a cat?", "--battery", "--thermal", "serious"]));
    assert_ne!(hot["pick"]["model_id"], "qwen3.5-9b", "smaller than the plugged-in pick when hot on battery");

    // Nothing installed (models from LM Studio or the Hugging Face cache would
    // count): installed-only has no answer and exits 2 with a suggestion.
    let status = json(&harness(dir.path(), &["--sim", "mac-16gb", "--json", "status"]));
    if status["installed"].as_array().is_some_and(|a| a.is_empty()) {
        let none = harness(dir.path(), &["--sim", "mac-16gb", "pick", "--installed-only", "hello there"]);
        assert_eq!(none.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&none.stdout).contains("with downloads"));
    }

    for args in [
        &["--sim", "mac-16gb", "pick", "hi, what's a good name for a cat?"][..],
        &["--sim", "mac-24gb", "pick", "Why does this crash?", "--file", code][..],
    ] {
        assert!(harness(dir.path(), args).status.success());
    }
}

#[test]
fn run_answers_with_the_dev_model() {
    let _turn = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(dir) = linked_data_dir() else { return };
    let out = harness(dir.path(), &["run", "What is 2+2?"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let answer = String::from_utf8_lossy(&out.stdout);
    assert!(answer.contains('4'), "{answer}");
    let progress = String::from_utf8_lossy(&out.stderr);
    assert!(progress.contains("model: qwen3.5-2b"), "{progress}");
    assert!(progress.contains("done:"), "{progress}");
}

#[test]
fn team_reads_three_files() {
    let _turn = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(dir) = linked_data_dir() else { return };
    let workspace = tempfile::tempdir().unwrap();
    for (name, text) in [
        ("a.txt", "Northport is a harbor city of 420,000 people on a cold northern coast. It was founded in 1612 as a fishing post."),
        ("b.txt", "Sunvale is an inland desert city of 1.2 million people with very hot, dry summers. It began in 1890 as a railway junction."),
        ("c.txt", "Greenhollow is a river valley town of 65,000 people with a mild, rainy climate. It dates to Roman times as a river crossing."),
    ] {
        std::fs::write(workspace.path().join(name), text).unwrap();
    }
    let root = workspace.path().to_str().unwrap();
    let out = harness(
        dir.path(),
        &["--sim", "mac-64gb", "team", "Compare the three cities described in the files a.txt, b.txt and c.txt: population, climate and history. Read each file.", "--root", root],
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("lead is planning"), "{text}");
    assert_eq!(text.matches("started:").count(), 3, "three helpers: {text}");
    let line = text.lines().find(|l| l.starts_with("max concurrency: ")).expect("max concurrency line");
    let n: u32 = line["max concurrency: ".len()..].split_whitespace().next().unwrap().parse().unwrap();
    assert!(n >= 2, "{line}");
}
