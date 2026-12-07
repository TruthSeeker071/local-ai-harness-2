//! Part A: hardware scanner. Answers one question before every request:
//! how much model can this machine run right now?
//!
//! Reads chip, total memory, the share of memory AI may use (Metal's
//! `recommendedMaxWorkingSetSize` on Apple Silicon), free disk, power source and
//! thermal state. `simulate()` returns fixed profiles so picks can be tested for
//! machines we do not own.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::{CpuRefreshKind, System};

#[cfg(target_os = "macos")]
mod macos;
mod gpu_parse;
mod profiles;

/// One binary gibibyte.
const GIB: u64 = 1024 * 1024 * 1024;

/// How long an external tool (`pmset`, `nvidia-smi`, `rocm-smi`, `reg`) may run
/// before it is killed and its answer treated as unknown.
const TOOL_TIMEOUT: Duration = Duration::from_secs(3);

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
    /// Memory the OS reports as free or reclaimable right now. The picker marks
    /// down tight models that need far more than this (`memory::busy_factor`),
    /// so a caller that already runs an engine should add that engine's memory
    /// back before picking; otherwise the loaded model looks like another app.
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

/// The word for this machine in texts shown to the person: "Mac", "PC" or "computer".
pub fn machine_word() -> &'static str {
    if cfg!(target_os = "macos") {
        "Mac"
    } else if cfg!(windows) {
        "PC"
    } else {
        "computer"
    }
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
///
/// Facts that cannot change while the app runs (chip, total memory, GPUs, AI
/// budget, bandwidth) are read once per process. Available memory, free disk,
/// power and thermal state are read on every call.
pub fn scan(models_dir: &Path) -> HardwareSnapshot {
    let facts = static_facts();
    let (power, battery_percent) = platform::power();
    HardwareSnapshot {
        os: facts.os,
        arch: facts.arch.clone(),
        chip: facts.chip.clone(),
        cpu_cores: facts.cpu_cores,
        perf_cores: facts.perf_cores,
        total_memory_bytes: facts.total_memory_bytes,
        available_memory_bytes: available_memory_bytes(facts.total_memory_bytes),
        gpus: facts.gpus.clone(),
        ai_budget_bytes: facts.ai_budget_bytes,
        memory_bandwidth_gbps: facts.memory_bandwidth_gbps,
        free_disk_bytes: free_disk_bytes(models_dir),
        power,
        battery_percent,
        thermal: platform::thermal(),
        simulated: None,
    }
}

/// Typical memory bandwidth (GB/s) for a chip name such as "Apple M1 Pro" or
/// "NVIDIA GeForce RTX 2080 Ti". None when unknown.
///
/// The most specific name wins ("M1 Pro" before "M1", "7900 XTX" before
/// "7900 XT"). Laptop GPUs return None: they share model numbers with desktop
/// cards but have narrower memory buses.
pub fn bandwidth_for_chip(chip: &str) -> Option<f32> {
    let name = chip.to_ascii_lowercase();
    if ["laptop", "mobile", "max-q"].iter().any(|term| contains_term(&name, term)) {
        return None;
    }
    BANDWIDTH_GBPS
        .iter()
        .filter(|(term, _)| contains_term(&name, term))
        .max_by_key(|(term, _)| term.len())
        .map(|&(_, gbps)| gbps)
}

/// Memory bandwidth in GB/s by lowercase chip or card name. Apple figures are
/// for the full GPU variant of each chip (binned parts are lower, e.g. an M5
/// Max with the 32-core GPU has 460).
const BANDWIDTH_GBPS: &[(&str, f32)] = &[
    // Apple Silicon (unified memory).
    ("m1", 68.0),
    ("m1 pro", 200.0),
    ("m1 max", 400.0),
    ("m1 ultra", 800.0),
    ("m2", 100.0),
    ("m2 pro", 200.0),
    ("m2 max", 400.0),
    ("m2 ultra", 800.0),
    ("m3", 100.0),
    ("m3 pro", 150.0),
    ("m3 max", 400.0),
    ("m3 ultra", 819.0),
    ("m4", 120.0),
    ("m4 pro", 273.0),
    ("m4 max", 546.0),
    ("m5", 153.0),
    ("m5 pro", 307.0),
    ("m5 max", 614.0),
    // NVIDIA GeForce (desktop).
    ("rtx 2080 ti", 616.0),
    ("rtx 3060", 360.0),
    ("rtx 3070", 448.0),
    ("rtx 3080", 760.0),
    ("rtx 3090", 936.0),
    ("rtx 4060", 272.0),
    ("rtx 4070", 504.0),
    ("rtx 4080", 717.0),
    ("rtx 4090", 1008.0),
    ("rtx 5090", 1792.0),
    // AMD Radeon (desktop).
    ("rx 6800", 512.0),
    ("rx 7900 xt", 800.0),
    ("rx 7900 xtx", 960.0),
    ("rx 9070 xt", 640.0),
];

/// True when `term` appears in `haystack` as whole words: "m1" matches
/// "apple m1 pro" but not "apple m10", "rx 6800" does not match "rx 6800m".
fn contains_term(haystack: &str, term: &str) -> bool {
    haystack.match_indices(term).any(|(start, _)| {
        let before = haystack[..start].chars().next_back();
        let after = haystack[start + term.len()..].chars().next();
        !before.is_some_and(|c| c.is_ascii_alphanumeric())
            && !after.is_some_and(|c| c.is_ascii_alphanumeric())
    })
}

/// Facts read once per process because they cannot change while it runs.
#[derive(Debug, Clone)]
struct StaticFacts {
    os: Os,
    arch: String,
    chip: String,
    cpu_cores: u32,
    perf_cores: Option<u32>,
    total_memory_bytes: u64,
    gpus: Vec<GpuInfo>,
    ai_budget_bytes: u64,
    memory_bandwidth_gbps: Option<f32>,
}

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(target_os = "macos"))]
use other as platform;

fn static_facts() -> &'static StaticFacts {
    static FACTS: OnceLock<StaticFacts> = OnceLock::new();
    FACTS.get_or_init(platform::static_facts)
}

/// Share of RAM given to CPU inference when there is no usable GPU.
fn cpu_budget(total_memory_bytes: u64) -> u64 {
    total_memory_bytes / 2
}

/// Total RAM from sysinfo, the fallback when a platform reader fails.
fn sysinfo_total_memory() -> u64 {
    let mut sys = System::new();
    sys.refresh_memory();
    sys.total_memory()
}

/// CPU brand string from sysinfo, e.g. "AMD Ryzen 9 7950X".
fn sysinfo_chip() -> String {
    let mut sys = System::new();
    sys.refresh_cpu_list(CpuRefreshKind::nothing());
    sys.cpus()
        .first()
        .map(|cpu| cpu.brand().trim().to_string())
        .filter(|brand| !brand.is_empty())
        .unwrap_or_else(|| "Unknown CPU".to_string())
}

/// Physical cores, or logical cores when that is unknown. At least 1.
fn cpu_core_count() -> u32 {
    System::physical_core_count()
        .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get()))
        .map_or(1, |n| u32::try_from(n).unwrap_or(u32::MAX))
        .max(1)
}

/// Memory the OS reports as free or reclaimable now. When the OS reports
/// nothing, assumes half of RAM.
fn available_memory_bytes(total_memory_bytes: u64) -> u64 {
    static SYSTEM: OnceLock<Mutex<System>> = OnceLock::new();
    let mut sys = SYSTEM
        .get_or_init(|| Mutex::new(System::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    sys.refresh_memory();
    match sys.available_memory() {
        0 => total_memory_bytes / 2,
        n if total_memory_bytes > 0 => n.min(total_memory_bytes),
        n => n,
    }
}

/// Free bytes on the volume that holds `models_dir`, measured at its nearest
/// existing ancestor (the folder may not exist before the first download).
/// 0 when unknown.
fn free_disk_bytes(models_dir: &Path) -> u64 {
    nearest_existing(models_dir)
        .and_then(|dir| volume_free_bytes(&dir))
        .unwrap_or(0)
}

/// `path` itself or its closest ancestor that exists. A relative path with no
/// existing ancestor resolves to the current directory.
fn nearest_existing(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p })
        .find(|p| p.exists())
        .map(Path::to_path_buf)
}

#[cfg(unix)]
#[allow(clippy::useless_conversion)] // statvfs field widths differ by platform
fn volume_free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs is plain old data, so all-zero bytes are a valid value.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is NUL-terminated and `stat` is a valid, writable statvfs.
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    // macOS has 32-bit block counts, Linux 64-bit.
    Some(u64::from(stat.f_bavail).saturating_mul(u64::from(stat.f_frsize)))
}

#[cfg(windows)]
fn volume_free_bytes(dir: &Path) -> Option<u64> {
    // `absolute` keeps the plain "C:\..." form that sysinfo mount points use.
    let dir = std::path::absolute(dir).ok()?.to_string_lossy().to_lowercase();
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|disk| dir.starts_with(&disk.mount_point().to_string_lossy().to_lowercase()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(|disk| disk.available_space())
}

#[cfg(not(any(unix, windows)))]
fn volume_free_bytes(_dir: &Path) -> Option<u64> {
    None
}

/// Runs a command-line tool and returns its stdout. None when the tool is
/// missing, exits with an error, or runs longer than `TOOL_TIMEOUT` (it is
/// then killed). Stdout is read while the tool runs: a tool that fills the
/// pipe (4 KB on Windows, where one display adapter's `reg query` is often
/// larger) would otherwise block until the timeout.
fn run_tool(program: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes up behind the app.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).map(|_| out)
    });
    let deadline = Instant::now() + TOOL_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(1)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let out = reader.join().ok()?.ok()?;
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// Readers for Linux, Windows and other systems without Metal: GPUs from
/// vendor tools (and the registry on Windows), power from sysfs on Linux and
/// `GetSystemPowerStatus` on Windows, thermal state always nominal.
#[cfg(not(target_os = "macos"))]
mod other {
    use super::{
        GIB, GpuInfo, GpuVendor, Os, PowerSource, StaticFacts, ThermalState, bandwidth_for_chip,
        cpu_budget, cpu_core_count, gpu_parse, run_tool, sysinfo_chip, sysinfo_total_memory,
    };

    /// GPUs with less dedicated memory than this (small iGPU carve-outs, old
    /// cards) are not worth offloading to; the machine counts as CPU only.
    const MIN_USABLE_VRAM_BYTES: u64 = 2 * GIB;

    pub(super) fn static_facts() -> StaticFacts {
        let total = sysinfo_total_memory();
        let chip = sysinfo_chip();
        let mut gpus: Vec<GpuInfo> = detect_gpus(total)
            .into_iter()
            .filter(|gpu| gpu.vram_bytes >= MIN_USABLE_VRAM_BYTES)
            .collect();
        gpus.sort_by(|a, b| b.vram_bytes.cmp(&a.vram_bytes));
        let (ai_budget_bytes, memory_bandwidth_gbps) = match gpus.first() {
            Some(gpu) => (gpu.vram_bytes, bandwidth_for_chip(&gpu.name)),
            None => (cpu_budget(total), bandwidth_for_chip(&chip)),
        };
        StaticFacts {
            os: current_os(),
            arch: std::env::consts::ARCH.to_string(),
            chip,
            cpu_cores: cpu_core_count(),
            perf_cores: None,
            total_memory_bytes: total,
            gpus,
            ai_budget_bytes,
            memory_bandwidth_gbps,
        }
    }

    fn current_os() -> Os {
        if cfg!(target_os = "linux") {
            Os::Linux
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Other
        }
    }

    fn detect_gpus(total_memory_bytes: u64) -> Vec<GpuInfo> {
        #[allow(unused_mut)]
        let mut gpus = nvidia_gpus(total_memory_bytes);
        #[cfg(target_os = "linux")]
        gpus.extend(amd_gpus());
        #[cfg(windows)]
        {
            // nvidia-smi knows NVIDIA cards best; the registry adds the rest.
            let have_nvidia = !gpus.is_empty();
            gpus.extend(
                registry_gpus()
                    .into_iter()
                    .filter(|gpu| !(have_nvidia && gpu.vendor == GpuVendor::Nvidia)),
            );
        }
        gpus
    }

    /// NVIDIA, AMD and Intel display adapters from the Windows registry, with
    /// the dedicated memory their drivers publish. Adapters of other vendors
    /// (Microsoft Basic Display, virtual displays) and adapters without a
    /// memory size are left out.
    #[cfg(windows)]
    fn registry_gpus() -> Vec<GpuInfo> {
        // reg.exe from System32, not whatever a PATH folder holds.
        let reg = std::env::var_os("SystemRoot")
            .map(|root| std::path::Path::new(&root).join(r"System32\reg.exe").to_string_lossy().into_owned())
            .unwrap_or_else(|| "reg".to_string());
        let Some(class) = run_tool(&reg, &["query", gpu_parse::DISPLAY_CLASS_KEY]) else {
            return Vec::new();
        };
        gpu_parse::parse_reg_adapter_keys(&class)
            .iter()
            .filter_map(|key| gpu_parse::parse_reg_adapter(&run_tool(&reg, &["query", key])?))
            .filter(|adapter| adapter.vendor != GpuVendor::Other)
            .filter_map(|adapter| {
                Some(GpuInfo {
                    vram_bytes: adapter.vram_bytes?,
                    name: adapter.name,
                    vendor: adapter.vendor,
                    unified: false,
                })
            })
            .collect()
    }

    /// NVIDIA cards from nvidia-smi. Parts without dedicated memory (GB10,
    /// Thor) share system RAM; they get the same 75% cap Apple uses.
    fn nvidia_gpus(total_memory_bytes: u64) -> Vec<GpuInfo> {
        let Some(csv) = run_tool(
            "nvidia-smi",
            &["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"],
        ) else {
            return Vec::new();
        };
        gpu_parse::parse_nvidia_smi(&csv)
            .into_iter()
            .map(|gpu| GpuInfo {
                unified: gpu.vram_bytes.is_none(),
                vram_bytes: gpu.vram_bytes.unwrap_or(total_memory_bytes / 4 * 3),
                name: gpu.name,
                vendor: GpuVendor::Nvidia,
            })
            .collect()
    }

    /// AMD cards from rocm-smi, or from `/sys/class/drm` when rocm-smi is
    /// missing or reports no memory.
    #[cfg(target_os = "linux")]
    fn amd_gpus() -> Vec<GpuInfo> {
        let from_rocm = match run_tool("rocm-smi", &["--showmeminfo", "vram"]) {
            Some(vram) => {
                let product = run_tool("rocm-smi", &["--showproductname"]).unwrap_or_default();
                gpu_parse::parse_rocm_smi(&product, &vram)
            }
            None => Vec::new(),
        };
        let parsed = if from_rocm.iter().any(|gpu| gpu.vram_bytes.is_some()) {
            from_rocm
        } else {
            gpu_parse::read_drm_amd(std::path::Path::new("/sys/class/drm"))
        };
        parsed
            .into_iter()
            .filter_map(|gpu| {
                Some(GpuInfo {
                    vram_bytes: gpu.vram_bytes?,
                    name: gpu.name,
                    vendor: GpuVendor::Amd,
                    unified: false,
                })
            })
            .collect()
    }

    #[cfg(target_os = "linux")]
    pub(super) fn power() -> (PowerSource, Option<u8>) {
        let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
            return (PowerSource::Unknown, None);
        };
        let supplies: Vec<gpu_parse::PowerSupply> = entries
            .flatten()
            .map(|entry| gpu_parse::read_power_supply(&entry.path()))
            .collect();
        gpu_parse::interpret_power_supplies(&supplies)
    }

    #[cfg(windows)]
    pub(super) fn power() -> (PowerSource, Option<u8>) {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        // SAFETY: the struct is plain old data, so all-zero bytes are valid.
        let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        // SAFETY: `status` is a valid, writable SYSTEM_POWER_STATUS.
        if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
            return (PowerSource::Unknown, None);
        }
        gpu_parse::interpret_windows_power(status.ACLineStatus, status.BatteryFlag, status.BatteryLifePercent)
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    pub(super) fn power() -> (PowerSource, Option<u8>) {
        (PowerSource::Unknown, None)
    }

    pub(super) fn thermal() -> ThermalState {
        ThermalState::Nominal
    }
}

#[cfg(test)]
mod tests {
    use super::run_tool;

    /// Output larger than any pipe buffer (64 KB on macOS and Linux, 4 KB on
    /// Windows) comes back whole instead of blocking the tool until the timeout.
    #[cfg(unix)]
    #[test]
    fn run_tool_reads_output_larger_than_the_pipe() {
        let out = run_tool("/bin/sh", &["-c", "yes 0123456789 | head -c 300000"]).expect("sh runs");
        assert_eq!(out.len(), 300_000);
        assert_eq!(run_tool("/bin/sh", &["-c", "exit 3"]), None);
        assert_eq!(run_tool("no-such-tool-lah", &[]), None);
    }

    #[cfg(windows)]
    #[test]
    fn run_tool_reads_output_larger_than_the_pipe() {
        let out = run_tool("cmd", &["/C", "for /L %i in (1,1,2000) do @echo 0123456789"]).expect("cmd runs");
        assert_eq!(out.lines().count(), 2000);
        assert_eq!(run_tool("cmd", &["/C", "exit 3"]), None);
        assert_eq!(run_tool("no-such-tool-lah", &[]), None);
    }
}
