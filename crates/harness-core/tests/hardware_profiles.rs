//! Simulated hardware profiles: every name resolves to a sane, plugged-in snapshot.

use harness_core::hardware::{
    GpuVendor, Os, PowerSource, ThermalState, bandwidth_for_chip, profile_names, simulate,
};
use std::collections::HashSet;

const GIB: u64 = 1024 * 1024 * 1024;

#[test]
fn every_profile_resolves_with_budget_below_total() {
    for name in profile_names() {
        let snap = simulate(name).unwrap_or_else(|| panic!("profile {name} does not resolve"));
        assert_eq!(snap.simulated.as_deref(), Some(*name));
        assert!(snap.ai_budget_bytes > 0, "{name}: empty budget");
        assert!(snap.ai_budget_bytes < snap.total_memory_bytes, "{name}: budget >= total");
        assert_eq!(snap.available_memory_bytes, snap.total_memory_bytes / 10 * 6, "{name}");
        assert_eq!(snap.free_disk_bytes, 500_000_000_000, "{name}");
        assert_eq!(snap.power, PowerSource::Ac, "{name}");
        assert_eq!(snap.thermal, ThermalState::Nominal, "{name}");
        assert!(!snap.is_constrained(), "{name}");
        assert!(snap.cpu_cores > 0, "{name}");
        assert!(snap.memory_bandwidth_gbps.is_some_and(|bw| bw > 0.0), "{name}");
        assert_eq!(snap.total_memory_bytes % GIB, 0, "{name}: RAM is whole GiB");
    }
}

#[test]
fn profile_names_are_unique_and_unknown_is_none() {
    let names: HashSet<&str> = profile_names().iter().copied().collect();
    assert_eq!(names.len(), profile_names().len());
    assert!(simulate("mac-3gb").is_none());
    assert!(simulate("").is_none());
}

#[test]
fn macs_are_apple_silicon_with_unified_gpu_at_budget() {
    for name in profile_names().iter().filter(|n| n.starts_with("mac-")) {
        let snap = simulate(name).unwrap();
        assert!(snap.is_apple_silicon(), "{name}");
        assert_eq!(snap.os, Os::Macos);
        assert!(snap.chip.starts_with("Apple M"), "{name}");
        assert!(snap.perf_cores.is_some_and(|p| p < snap.cpu_cores), "{name}");
        assert_eq!(snap.gpus.len(), 1, "{name}");
        let gpu = &snap.gpus[0];
        assert_eq!(gpu.vendor, GpuVendor::Apple);
        assert!(gpu.unified);
        assert_eq!(gpu.vram_bytes, snap.ai_budget_bytes);
        assert_eq!(snap.memory_bandwidth_gbps, bandwidth_for_chip(&snap.chip), "{name}");
        // Apple's cap is 74-75% of RAM.
        let share = snap.ai_budget_bytes as f64 / snap.total_memory_bytes as f64;
        assert!((0.739..=0.751).contains(&share), "{name}: share {share}");
    }
}

#[test]
fn mac_sizes_and_chips_match_the_spec() {
    let expected = [
        ("mac-8gb", 8, "Apple M2", 100.0),
        ("mac-16gb", 16, "Apple M1 Pro", 200.0),
        ("mac-24gb", 24, "Apple M4 Pro", 273.0),
        ("mac-32gb", 32, "Apple M2 Max", 400.0),
        ("mac-48gb", 48, "Apple M4 Pro", 273.0),
        ("mac-64gb", 64, "Apple M4 Max", 546.0),
        ("mac-128gb", 128, "Apple M4 Max", 546.0),
    ];
    for (name, gib, chip, bw) in expected {
        let snap = simulate(name).unwrap();
        assert_eq!(snap.total_memory_bytes, gib * GIB, "{name}");
        assert_eq!(snap.chip, chip, "{name}");
        assert_eq!(snap.memory_bandwidth_gbps, Some(bw), "{name}");
    }
    // Measured on the 16 GiB M1 Pro dev machine.
    assert_eq!(simulate("mac-16gb").unwrap().ai_budget_bytes, 12_713_115_648);
    assert_eq!(simulate("mac-64gb").unwrap().ai_budget_bytes, 48 * GIB);
    assert_eq!(simulate("mac-128gb").unwrap().ai_budget_bytes, 96 * GIB);
}

#[test]
fn more_memory_never_means_a_smaller_budget() {
    let macs: Vec<u64> = profile_names()
        .iter()
        .filter(|n| n.starts_with("mac-"))
        .map(|n| simulate(n).unwrap().ai_budget_bytes)
        .collect();
    assert!(macs.windows(2).all(|w| w[0] < w[1]), "{macs:?}");
}

#[test]
fn pc_profiles() {
    let ti = simulate("pc-rtx2080ti").unwrap();
    assert_eq!(ti.os, Os::Windows);
    assert_eq!(ti.arch, "x86_64");
    assert_eq!(ti.total_memory_bytes, 32 * GIB);
    assert_eq!(ti.gpus.len(), 1);
    assert_eq!(ti.gpus[0].name, "NVIDIA GeForce RTX 2080 Ti");
    assert_eq!(ti.gpus[0].vendor, GpuVendor::Nvidia);
    assert!(!ti.gpus[0].unified);
    assert_eq!(ti.gpus[0].vram_bytes, 11 * GIB);
    assert_eq!(ti.ai_budget_bytes, 11 * GIB);
    assert_eq!(ti.memory_bandwidth_gbps, Some(616.0));
    assert!(!ti.is_apple_silicon());

    let big = simulate("pc-rtx4090").unwrap();
    assert_eq!(big.os, Os::Linux);
    assert_eq!(big.total_memory_bytes, 64 * GIB);
    assert_eq!(big.ai_budget_bytes, 24 * GIB);
    assert_eq!(big.memory_bandwidth_gbps, Some(1008.0));
    assert_eq!(big.memory_bandwidth_gbps, bandwidth_for_chip(&big.gpus[0].name));

    let cpu = simulate("pc-cpu-16gb").unwrap();
    assert_eq!(cpu.os, Os::Linux);
    assert!(cpu.gpus.is_empty());
    assert_eq!(cpu.total_memory_bytes, 16 * GIB);
    assert_eq!(cpu.ai_budget_bytes, 8 * GIB);
    assert_eq!(cpu.memory_bandwidth_gbps, Some(60.0));
}

#[test]
fn profiles_round_trip_through_json() {
    for name in profile_names() {
        let snap = simulate(name).unwrap();
        let json = serde_json::to_string(&snap).unwrap();
        let back: harness_core::HardwareSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back, snap);
    }
}
