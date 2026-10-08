//! Fixed hardware profiles for simulation ("mac-16gb", "pc-rtx2080ti", ...).
use super::{GIB, GpuInfo, GpuVendor, HardwareSnapshot, Os, PowerSource, ThermalState, cpu_budget};

/// Names accepted by `simulate()`.
pub fn profile_names() -> &'static [&'static str] {
    &[
        "mac-8gb", "mac-16gb", "mac-24gb", "mac-32gb", "mac-48gb", "mac-64gb", "mac-128gb",
        "pc-rtx2080ti", "pc-rtx4090", "pc-cpu-16gb",
    ]
}

/// Returns a snapshot for a named profile: plugged in, nominal thermal, 500 GB
/// free disk, 60% of RAM available, `simulated = Some(name)`. Memory sizes are
/// GiB. None for unknown names.
pub fn simulate(profile: &str) -> Option<HardwareSnapshot> {
    let snapshot = match profile {
        "mac-8gb" => mac(profile, "Apple M2", 8, (8, 4), 100.0),
        "mac-16gb" => mac(profile, "Apple M1 Pro", 16, (8, 6), 200.0),
        "mac-24gb" => mac(profile, "Apple M4 Pro", 24, (12, 8), 273.0),
        "mac-32gb" => mac(profile, "Apple M2 Max", 32, (12, 8), 400.0),
        "mac-48gb" => mac(profile, "Apple M4 Pro", 48, (14, 10), 273.0),
        "mac-64gb" => mac(profile, "Apple M4 Max", 64, (16, 12), 546.0),
        "mac-128gb" => mac(profile, "Apple M4 Max", 128, (16, 12), 546.0),
        "pc-rtx2080ti" => pc(
            profile,
            Os::Windows,
            ("Intel Core i7-9700K", 8),
            32,
            Some(("NVIDIA GeForce RTX 2080 Ti", 11)),
            616.0,
        ),
        "pc-rtx4090" => pc(
            profile,
            Os::Linux,
            ("AMD Ryzen 9 7950X", 16),
            64,
            Some(("NVIDIA GeForce RTX 4090", 24)),
            1008.0,
        ),
        "pc-cpu-16gb" => pc(profile, Os::Linux, ("AMD Ryzen 5 5600X", 6), 16, None, 60.0),
        _ => return None,
    };
    Some(snapshot)
}

/// Free disk every profile reports.
const SIM_FREE_DISK_BYTES: u64 = 500_000_000_000;

/// Metal `recommendedMaxWorkingSetSize` measured on real Macs, as
/// (total RAM, working-set cap).
const MEASURED_APPLE_BUDGETS: &[(u64, u64)] = &[
    // 16 GiB M1 Pro, macOS 26.5 (the dev machine).
    (16 * GIB, 12_713_115_648),
];

/// Metal reports the working-set cap in whole 16 KiB pages.
const APPLE_PAGE_BYTES: u64 = 16 * 1024;

/// Metal's working-set cap for an Apple Silicon Mac with `total` bytes of RAM:
/// the measured value when known, otherwise `apple_budget_rule`.
pub(crate) fn apple_budget_estimate(total: u64) -> u64 {
    MEASURED_APPLE_BUDGETS
        .iter()
        .find(|&&(ram, _)| ram == total)
        .map_or_else(|| apple_budget_rule(total), |&(_, budget)| budget)
}

/// Apple does not document how `recommendedMaxWorkingSetSize` is derived.
/// Evidence: on macOS 26.5 the 16 GiB dev machine reports exactly 74% of RAM
/// rounded up to a 16 KiB page (12,713,115,648 bytes), and reports from 64 and
/// 128 GiB Macs give 75% (48 and 96 GiB). Older macOS releases (13 and 14)
/// reported about two thirds below 36 GiB, so budgets there can be lower.
/// Rule used: 74% below 36 GiB, 75% at 36 GiB and above, rounded up to a page.
fn apple_budget_rule(total: u64) -> u64 {
    let percent = if total >= 36 * GIB { 75 } else { 74 };
    let raw = total.saturating_mul(percent) / 100;
    raw.div_ceil(APPLE_PAGE_BYTES).saturating_mul(APPLE_PAGE_BYTES)
}

/// An Apple Silicon Mac. `cores` is (all cores, performance cores).
fn mac(name: &str, chip: &str, ram_gib: u64, cores: (u32, u32), bandwidth_gbps: f32) -> HardwareSnapshot {
    let total = ram_gib * GIB;
    let budget = apple_budget_estimate(total);
    let gpu = GpuInfo {
        name: chip.to_string(),
        vendor: GpuVendor::Apple,
        vram_bytes: budget,
        unified: true,
    };
    snapshot(name, Os::Macos, "aarch64", (chip, cores.0), Some(cores.1), total, vec![gpu], budget, bandwidth_gbps)
}

/// An x86_64 PC with an optional NVIDIA card, given as (name, VRAM in GiB).
/// Without a card the budget is the CPU share of RAM.
fn pc(
    name: &str,
    os: Os,
    cpu: (&str, u32),
    ram_gib: u64,
    card: Option<(&str, u64)>,
    bandwidth_gbps: f32,
) -> HardwareSnapshot {
    let total = ram_gib * GIB;
    let gpus: Vec<GpuInfo> = card
        .map(|(card_name, vram_gib)| GpuInfo {
            name: card_name.to_string(),
            vendor: GpuVendor::Nvidia,
            vram_bytes: vram_gib * GIB,
            unified: false,
        })
        .into_iter()
        .collect();
    let budget = gpus.first().map_or_else(|| cpu_budget(total), |g| g.vram_bytes);
    snapshot(name, os, "x86_64", cpu, None, total, gpus, budget, bandwidth_gbps)
}

#[allow(clippy::too_many_arguments)]
fn snapshot(
    name: &str,
    os: Os,
    arch: &str,
    cpu: (&str, u32),
    perf_cores: Option<u32>,
    total: u64,
    gpus: Vec<GpuInfo>,
    budget: u64,
    bandwidth_gbps: f32,
) -> HardwareSnapshot {
    HardwareSnapshot {
        os,
        arch: arch.to_string(),
        chip: cpu.0.to_string(),
        cpu_cores: cpu.1,
        perf_cores,
        total_memory_bytes: total,
        available_memory_bytes: total / 10 * 6,
        gpus,
        ai_budget_bytes: budget,
        memory_bandwidth_gbps: Some(bandwidth_gbps),
        free_disk_bytes: SIM_FREE_DISK_BYTES,
        power: PowerSource::Ac,
        battery_percent: None,
        thermal: ThermalState::Nominal,
        simulated: Some(name.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_reproduces_measured_16gib_budget() {
        assert_eq!(apple_budget_rule(16 * GIB), 12_713_115_648);
        assert_eq!(apple_budget_estimate(16 * GIB), 12_713_115_648);
    }

    #[test]
    fn rule_steps_to_75_percent_at_36gib() {
        assert_eq!(apple_budget_rule(64 * GIB), 48 * GIB);
        assert_eq!(apple_budget_rule(128 * GIB), 96 * GIB);
        assert_eq!(apple_budget_rule(36 * GIB), 27 * GIB);
        let below = apple_budget_rule(32 * GIB);
        assert!(below > 32 * GIB * 73 / 100 && below < 32 * GIB * 3 / 4);
        assert_eq!(below % APPLE_PAGE_BYTES, 0);
    }
}
