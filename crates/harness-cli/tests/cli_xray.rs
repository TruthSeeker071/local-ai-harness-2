//! `harness2 xray` against the fake llama-server from harness-core's test
//! fixtures (python3, no model needed): the live steps and the five parts of
//! the X-ray in plain words, and `--json` events with the full trace. Skips
//! (with a note) when python3 is missing.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn python_available() -> bool {
    Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success())
}

/// A temp data dir with a sparse stand-in 2B and a fake llama-server script.
fn setup() -> Option<(tempfile::TempDir, PathBuf)> {
    // The stand-in below is a shell script: Windows cannot start it, even with python3 present.
    if !cfg!(unix) {
        eprintln!("note: the fake llama-server is a shell script, skipping on this system");
        return None;
    }
    if !python_available() {
        eprintln!("note: python3 not found, skipping");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let catalog = harness_core::catalog::Catalog::embedded();
    let file = catalog.get("qwen3.5-2b").unwrap().file("Q4_K_M").unwrap();
    let model = dir.path().join("models").join("qwen3.5-2b").join(&file.hf_file);
    std::fs::create_dir_all(model.parent().unwrap()).unwrap();
    std::fs::File::create(&model).unwrap().set_len(file.size_bytes).unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../harness-core/tests/fixtures/fake_llama_server.py");
    let record = dir.path().join("record");
    std::fs::create_dir_all(&record).unwrap();
    let script = dir.path().join("fake-llama-server");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nexec python3 -I '{}' --record '{}' \"$@\"\n", fixture.display(), record.display()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    Some((dir, script))
}

fn xray(data_dir: &Path, server: &Path, extra: &[&str]) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_harness2"))
        .arg("--data-dir")
        .arg(data_dir)
        .arg("--sim")
        .arg("mac-16gb")
        .args(extra)
        .arg("xray")
        .arg("hi, what's a good name for a cat?")
        .env("LAH_LLAMA_SERVER", server)
        .output()
        .expect("run harness2");
    println!("{}", String::from_utf8_lossy(&out.stdout));
    println!("(stderr)\n{}", String::from_utf8_lossy(&out.stderr));
    out
}

#[test]
fn xray_prints_the_steps_and_the_five_parts_in_plain_words() {
    let Some((dir, server)) = setup() else { return };
    let out = xray(dir.path(), &server, &[]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let checked = format!("> Checked this {}:", harness_core::hardware::machine_word());
    for line in [
        checked.as_str(),
        "> Sorted your message:",
        "> Chose a model:",
        "> Planned memory use:",
        "> Solo or team:",
        "> Wrote what the model reads:",
        "> Loaded the model:",
        "> Wrote the answer:",
        "> Learned for next time:",
        "Hello, world!",
        "X-RAY OF THIS ANSWER",
        "1. How it decided",
        "* Qwen 3.5 2B",
        "2. What it was told",
        "App instructions",
        "Your message",
        "from the model's own tokenizer",
        "3. Its notes",
        "4. Word by word",
        "\" world\"   90%",
        "\" maybe\" 9%",
        "5. Engine and answer",
    ] {
        assert!(text.contains(line), "missing {line:?}");
    }
    assert!(!text.contains('\u{2014}'));
}

#[test]
fn xray_json_has_steps_tokens_and_the_trace() {
    let Some((dir, server)) = setup() else { return };
    let out = xray(dir.path(), &server, &["--json"]);
    assert!(out.status.success());
    let events: Vec<Value> =
        String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).expect("one JSON event per line")).collect();
    let count = |t: &str| events.iter().filter(|e| e["type"] == t).count();
    assert_eq!(count("step"), 9);
    assert_eq!(count("token"), 4);
    let trace = &events.iter().find(|e| e["type"] == "trace").expect("a trace event")["trace"];
    assert_eq!(trace["steps"].as_array().unwrap().len(), 9);
    assert_eq!(trace["tokens"]["top_n"], 5);
    assert_eq!(events.last().unwrap()["type"], "done");
}
