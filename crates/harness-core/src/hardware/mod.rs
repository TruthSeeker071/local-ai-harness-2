//! Part A: hardware scanner. Answers one question before every request:
//! how much model can this machine run right now?
//!
//! Reads chip, total memory, the share of memory AI may use (Metal's
//! `recommendedMaxWorkingSetSize` on Apple Silicon), free disk, power source and
//! thermal state. `simulate()` returns fixed profiles so picks can be tested for
//! machines we do not own.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[cfg(target_os = "macos")]
mod macos;
mod gpu_parse;
mod profiles;

pub use profiles::{profile_names, simulate};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Os {
    Macos,
    Windows,
    Linux,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Apple,
    Nvidia,
    Amd,
    Intel,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: GpuVendor,
    /// Dedicated VRAM, or for unified memory the GPU's working-set cap.
    pub vram_bytes: u64,
    /// True for Apple Silicon (and other shared-memory iGPUs).
    pub unified: bool,
}

/// Mirrors Apple's `ProcessInfo.ThermalState`. Apple: defer background work at
/// `Fair`, cut heavy work at `Serious`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalState {
    Nominal,
    Fair,
    Serious,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerSource {
    Ac,
    Battery,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareSnapshot {
    pub os: Os,
    pub arch: String,
    /// e.g. "Apple M1 Pro", "AMD Ryzen 9 7950X".
    pub chip: String,
    pub cpu_cores: u32,
    pub perf_cores: Option<u32>,
    pub total_memory_bytes: u64,
    /// Memory the OS reports as free or reclaimable right now.
    pub available_memory_bytes: u64,
    pub gpus: Vec<GpuInfo>,
    /// Bytes the engine may place on the GPU. Apple Silicon: Metal's
    /// `recommendedMaxWorkingSetSize` (about 74-75% of RAM). Discrete GPU: the
    /// largest card's VRAM. No usable GPU: a share of RAM for CPU inference.
    pub ai_budget_bytes: u64,
    /// Memory bandwidth in GB/s, used to estimate tokens per second.
    pub memory_bandwidth_gbps: Option<f32>,
    /// Free space on the volume that holds the models folder.
    pub free_disk_bytes: u64,
    pub power: PowerSource,
    pub battery_percent: Option<u8>,
    pub thermal: ThermalState,
    /// Profile name when this snapshot came from `simulate()`.
    pub simulated: Option<String>,
}

impl HardwareSnapshot {
    pub fn total_gb(&self) -> f64 {
        self.total_memory_bytes as f64 / 1e9
    }

    pub fn budget_gb(&self) -> f64 {
        self.ai_budget_bytes as f64 / 1e9
    }

    pub fn is_apple_silicon(&self) -> bool {
        self.os == Os::Macos && self.arch == "aarch64"
    }

    /// On battery or warmer than nominal: prefer smaller models, fewer helpers.
    pub fn is_constrained(&self) -> bool {
        self.power == PowerSource::Battery || self.thermal >= ThermalState::Fair
    }
}

/// Scan this machine. Never fails: unknown values fall back to conservative
/// defaults. `models_dir` decides which volume's free space is reported.
pub fn scan(models_dir: &Path) -> HardwareSnapshot {
    let _ = models_dir;
    todo!("hardware::scan")
}

/// Typical memory bandwidth (GB/s) for a chip name such as "Apple M1 Pro" or
/// "NVIDIA GeForce RTX 2080 Ti". None when unknown.
pub fn bandwidth_for_chip(chip: &str) -> Option<f32> {
    let _ = chip;
    todo!("hardware::bandwidth_for_chip")
}
