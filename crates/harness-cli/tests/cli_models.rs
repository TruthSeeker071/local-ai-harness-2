//! `add-model`, `remove-model`, `test-model` and `models` with a model of your
//! own: the dev 2B file hard-linked into a temp folder (never copied). Skips
//! with a note when the model is missing; the live `test-model` also needs llama-server.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn harness(data_dir: &Path, args: &[&str]) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_harness2"))
        .arg("--data-dir")
        .arg(data_dir)
        .arg("--sim")
        .arg("mac-16gb")
        .args(args)
        .output()
        .expect("run harness2");
    println!("$ harness2 {}\n{}", args.join(" "), String::from_utf8_lossy(&out.stdout));
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        println!("(stderr)\n{err}");
    }
    out
}

fn dev_model() -> Option<PathBuf> {
    let p = std::env::var_os("LAH_DEV_MODEL").map(PathBuf::from).unwrap_or_else(|| {
        harness_core::paths::v1_models_folder()
            .unwrap_or_else(harness_core::paths::models_dir)
            .join("qwen3.5-2b")
            .join("Qwen3.5-2B-Q4_K_M.gguf")
    });
    p.is_file().then_some(p)
}

fn text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn add_list_test_and_remove_a_model_of_your_own() {
    let Some(model) = dev_model() else {
        eprintln!("note: dev model missing, skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("Mine-Q4_K_M.gguf");
    if std::fs::hard_link(&model, &link).is_err() {
        eprintln!("note: cannot hard-link the dev model, skipping");
        return;
    }
    let link_s = link.to_str().unwrap();

    // Without --yes and without a terminal it asks for --yes instead of adding.
    let out = harness(dir.path(), &["add-model", link_s]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--yes"));

    let out = harness(dir.path(), &["--json", "add-model", link_s, "--name", "CLI Qwen", "--yes"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let added: Value = serde_json::from_slice(&out.stdout).unwrap();
    let id = added["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("my-"));
    assert_eq!(added["name"], "CLI Qwen");

    // Adding it again is refused.
    let out = harness(dir.path(), &["add-model", link_s, "--yes"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("already added"));

    // `models` marks it.
    let out = harness(dir.path(), &["models"]);
    let listing = text(&out);
    let line = listing.lines().find(|l| l.contains(&id)).expect("listed");
    assert!(line.contains("(yours)") && line.contains("yes"), "{line}");
    let rows: Value = serde_json::from_slice(&harness(dir.path(), &["--json", "models"]).stdout).unwrap();
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == id.as_str()).unwrap();
    assert_eq!(row["custom"], true);
    assert_eq!(row["installed"], true);
    let builtin = rows.as_array().unwrap().iter().find(|r| r["id"] == "qwen3.5-9b").unwrap();
    assert_eq!(builtin["custom"], false);

    // A live test when an engine is around.
    if harness_core::engine::find_llama_server().is_some() {
        let out = harness(dir.path(), &["--json", "test-model", &id]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        // Progress events come first, one per line; the result is the last, pretty-printed object.
        let out_text = text(&out);
        let start = out_text.rfind("\n{\n").map_or(0, |i| i + 1);
        let result: Value = serde_json::from_str(&out_text[start..]).unwrap();
        assert_eq!(result["ok"], true);
        assert!(result["decode_tps"].as_f64().unwrap() > 0.0);
    }

    // Removing keeps the user's file, even with --delete-download.
    let out = harness(dir.path(), &["remove-model", &id, "--delete-download"]);
    assert!(out.status.success());
    assert!(link.is_file());
    assert!(!text(&harness(dir.path(), &["models"])).contains(&id));
    assert!(!harness(dir.path(), &["remove-model", &id]).status.success(), "already gone");

    // A file that is not a model is refused in plain words.
    let junk = dir.path().join("junk.gguf");
    std::fs::write(&junk, vec![b'q'; 2 << 20]).unwrap();
    let out = harness(dir.path(), &["add-model", junk.to_str().unwrap(), "--yes"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("This is not a GGUF model file"));
}
