//! Live `scan()` on the machine running the tests. Apple-specific checks run on
//! Apple Silicon Macs only; elsewhere they print a note and return.

use harness_core::hardware::{GpuVendor, Os, scan};
use std::time::Instant;

#[test]
fn live_scan_is_sane() {
    if !cfg!(target_os = "macos") {
        println!("skipping live scan checks: only macOS is tested live");
        return;
    }
    // A folder that does not exist yet: free space comes from its nearest ancestor.
    let models = std::env::temp_dir().join("lah-hardware-test/not/created/models");

    let started = Instant::now();
    let snap = scan(&models);
    let first = started.elapsed();
    let started = Instant::now();
    let again = scan(&models);
    let second = started.elapsed();

    println!("{}", serde_json::to_string_pretty(&snap).unwrap());
    println!("first scan {first:?}, cached scan {second:?}");

    assert_eq!(snap.os, Os::Macos);
    assert!(snap.simulated.is_none());
    assert!(snap.total_memory_bytes > 0);
    assert!(snap.available_memory_bytes > 0);
    assert!(snap.available_memory_bytes <= snap.total_memory_bytes);
    assert!(snap.ai_budget_bytes > 0);
    assert!(snap.ai_budget_bytes < snap.total_memory_bytes);
    assert!(snap.free_disk_bytes > 0);
    assert!(snap.cpu_cores > 0);
    assert!(snap.battery_percent.is_none_or(|p| p <= 100));

    // Static facts are cached and identical between calls.
    assert_eq!(again.chip, snap.chip);
    assert_eq!(again.total_memory_bytes, snap.total_memory_bytes);
    assert_eq!(again.ai_budget_bytes, snap.ai_budget_bytes);
    assert_eq!(again.gpus, snap.gpus);
    assert!(second.as_secs_f64() < 1.0, "cached scan took {second:?}");

    if !snap.is_apple_silicon() {
        println!("skipping Apple Silicon checks: this Mac is {}", snap.arch);
        return;
    }
    assert!(snap.chip.contains("Apple"), "chip {}", snap.chip);
    assert!(snap.perf_cores.is_some_and(|p| p > 0 && p <= snap.cpu_cores));
    assert_eq!(snap.gpus.len(), 1);
    let gpu = &snap.gpus[0];
    assert_eq!(gpu.vendor, GpuVendor::Apple);
    assert!(gpu.unified);
    assert_eq!(gpu.vram_bytes, snap.ai_budget_bytes);
    // Metal's cap sits between half and all of RAM.
    assert!(snap.ai_budget_bytes > snap.total_memory_bytes / 2);
    assert!(snap.memory_bandwidth_gbps.is_some(), "no bandwidth for {}", snap.chip);
}

#[test]
fn scan_with_relative_and_empty_paths_does_not_panic() {
    for dir in ["", "relative/models/dir", "/"] {
        let snap = scan(std::path::Path::new(dir));
        if cfg!(unix) {
            assert!(snap.free_disk_bytes > 0, "no free disk for {dir:?}");
        }
    }
}
