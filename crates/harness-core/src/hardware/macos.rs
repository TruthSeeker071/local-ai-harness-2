//! macOS readers: sysctl, Metal working-set cap, NSProcessInfo thermal state,
//! pmset power source.

use super::{
    GpuInfo, GpuVendor, Os, PowerSource, StaticFacts, ThermalState, bandwidth_for_chip, cpu_budget,
    cpu_core_count, profiles, run_tool, sysinfo_chip, sysinfo_total_memory,
};
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState};
use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice};
use std::ffi::CString;

// `MTLCreateSystemDefaultDevice` needs CoreGraphics linked (objc2-metal docs).
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {}

/// Chip, memory, cores and the Metal GPU with its working-set cap.
pub(super) fn static_facts() -> StaticFacts {
    let total = sysctl_u64("hw.memsize")
        .filter(|&n| n > 0)
        .unwrap_or_else(sysinfo_total_memory);
    let chip = sysctl_string("machdep.cpu.brand_string").unwrap_or_else(sysinfo_chip);
    // The real hardware, even when this binary runs as x86_64 under Rosetta.
    let arch = if sysctl_u64("hw.optional.arm64") == Some(1) {
        "aarch64".to_string()
    } else {
        std::env::consts::ARCH.to_string()
    };
    let cpu_cores = sysctl_u32("hw.physicalcpu").unwrap_or_else(cpu_core_count);
    let perf_cores = sysctl_u32("hw.perflevel0.physicalcpu");

    let gpu = metal_gpu(total).or_else(|| {
        // No Metal answer: Apple Silicon still has its GPU and Apple's usual
        // cap; an Intel Mac falls back to CPU inference.
        (arch == "aarch64").then(|| GpuInfo {
            name: chip.clone(),
            vendor: GpuVendor::Apple,
            vram_bytes: profiles::apple_budget_estimate(total),
            unified: true,
        })
    });
    let ai_budget_bytes = gpu.as_ref().map_or_else(|| cpu_budget(total), |g| g.vram_bytes);
    let memory_bandwidth_gbps = match &gpu {
        Some(g) if !g.unified => bandwidth_for_chip(&g.name),
        _ => bandwidth_for_chip(&chip),
    };

    StaticFacts {
        os: Os::Macos,
        arch,
        chip,
        cpu_cores,
        perf_cores,
        total_memory_bytes: total,
        gpus: gpu.into_iter().collect(),
        ai_budget_bytes,
        memory_bandwidth_gbps,
    }
}

/// The default Metal device, with `vram_bytes` set to Metal's
/// `recommendedMaxWorkingSetSize`. That value follows a raised
/// `iogpu.wired_limit_mb`, so it is capped at physical RAM. None without a
/// Metal device or when it reports no working set.
fn metal_gpu(total_memory_bytes: u64) -> Option<GpuInfo> {
    autoreleasepool(|_| {
        let device = MTLCreateSystemDefaultDevice()?;
        let mut working_set = device.recommendedMaxWorkingSetSize();
        if working_set == 0 {
            return None;
        }
        if total_memory_bytes > 0 {
            working_set = working_set.min(total_memory_bytes);
        }
        let name = device.name().to_string();
        let unified = device.hasUnifiedMemory();
        Some(GpuInfo {
            vendor: vendor_from_name(&name),
            name,
            vram_bytes: working_set,
            unified,
        })
    })
}

/// GPU vendor from a Metal device name ("Apple M1 Pro", "AMD Radeon Pro 5500M").
fn vendor_from_name(name: &str) -> GpuVendor {
    let name = name.to_ascii_lowercase();
    if name.contains("apple") {
        GpuVendor::Apple
    } else if name.contains("amd") || name.contains("radeon") {
        GpuVendor::Amd
    } else if name.contains("intel") {
        GpuVendor::Intel
    } else if name.contains("nvidia") || name.contains("geforce") {
        GpuVendor::Nvidia
    } else {
        GpuVendor::Other
    }
}

/// `NSProcessInfo.thermalState`, read fresh on every call.
pub(super) fn thermal() -> ThermalState {
    let state = autoreleasepool(|_| NSProcessInfo::processInfo().thermalState());
    if state >= NSProcessInfoThermalState::Critical {
        ThermalState::Critical
    } else if state >= NSProcessInfoThermalState::Serious {
        ThermalState::Serious
    } else if state >= NSProcessInfoThermalState::Fair {
        ThermalState::Fair
    } else {
        ThermalState::Nominal
    }
}

/// Power source and battery level from `pmset -g batt`.
pub(super) fn power() -> (PowerSource, Option<u8>) {
    run_tool("/usr/bin/pmset", &["-g", "batt"])
        .map_or((PowerSource::Unknown, None), |out| parse_pmset_batt(&out))
}

/// Parses `pmset -g batt`: the source from "Now drawing from 'AC Power'"
/// ('Battery Power' and 'UPS Power' count as battery) and the first "NN%"
/// figure. Desktop Macs print no battery line, so the percent is None.
fn parse_pmset_batt(text: &str) -> (PowerSource, Option<u8>) {
    let source = text
        .lines()
        .find_map(|line| line.split_once("drawing from '"))
        .map(|(_, rest)| rest);
    let power = match source {
        Some(rest) if rest.starts_with("AC Power") => PowerSource::Ac,
        Some(rest) if rest.starts_with("Battery Power") || rest.starts_with("UPS Power") => {
            PowerSource::Battery
        }
        _ => PowerSource::Unknown,
    };
    let percent = text
        .split_whitespace()
        .find_map(|word| word.trim_end_matches(';').strip_suffix('%')?.parse::<u8>().ok())
        .map(|p| p.min(100));
    (power, percent)
}

/// Reads a string sysctl such as `machdep.cpu.brand_string`.
fn sysctl_string(name: &str) -> Option<String> {
    let name = CString::new(name).ok()?;
    let mut len: libc::size_t = 0;
    // SAFETY: a null buffer asks only for the value's size, written to `len`.
    let rc = unsafe {
        libc::sysctlbyname(name.as_ptr(), std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0)
    };
    if rc != 0 || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len];
    // SAFETY: `buf` has `len` writable bytes; the kernel writes at most that
    // many and stores the written size in `len`.
    let rc = unsafe {
        libc::sysctlbyname(name.as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0)
    };
    if rc != 0 {
        return None;
    }
    buf.truncate(len);
    let text = String::from_utf8_lossy(&buf);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Reads an integer sysctl (4 or 8 bytes wide) such as `hw.memsize`.
fn sysctl_u64(name: &str) -> Option<u64> {
    let name = CString::new(name).ok()?;
    let mut buf = [0u8; 8];
    let mut len: libc::size_t = buf.len();
    // SAFETY: `buf` has `len` writable bytes; the kernel writes at most that
    // many and stores the written size in `len`.
    let rc = unsafe {
        libc::sysctlbyname(name.as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0)
    };
    if rc != 0 {
        return None;
    }
    match len {
        4 => Some(u64::from(u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]))),
        8 => Some(u64::from_ne_bytes(buf)),
        _ => None,
    }
}

/// A positive integer sysctl that fits in u32 (core counts).
fn sysctl_u32(name: &str) -> Option<u32> {
    sysctl_u64(name)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pmset_on_battery() {
        let out = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=7012451)\t54%; discharging; 1:52 remaining present: true\n";
        assert_eq!(parse_pmset_batt(out), (PowerSource::Battery, Some(54)));
    }

    #[test]
    fn pmset_on_ac_charged() {
        let out = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=4653155)\t100%; charged; 0:00 remaining present: true\n";
        assert_eq!(parse_pmset_batt(out), (PowerSource::Ac, Some(100)));
    }

    #[test]
    fn pmset_desktop_and_garbage() {
        assert_eq!(parse_pmset_batt("Now drawing from 'AC Power'\n"), (PowerSource::Ac, None));
        assert_eq!(parse_pmset_batt("Now drawing from 'UPS Power'\n"), (PowerSource::Battery, None));
        assert_eq!(parse_pmset_batt(""), (PowerSource::Unknown, None));
        assert_eq!(parse_pmset_batt("garbage 999%"), (PowerSource::Unknown, None));
    }

    #[test]
    fn sysctls_read_on_this_mac() {
        assert!(sysctl_u64("hw.memsize").is_some_and(|n| n > 0));
        assert!(sysctl_string("machdep.cpu.brand_string").is_some());
        assert_eq!(sysctl_u64("no.such.sysctl"), None);
        assert_eq!(sysctl_string("no.such.sysctl"), None);
    }

    #[test]
    fn metal_vendor_names() {
        assert_eq!(vendor_from_name("Apple M1 Pro"), GpuVendor::Apple);
        assert_eq!(vendor_from_name("AMD Radeon Pro 5500M"), GpuVendor::Amd);
        assert_eq!(vendor_from_name("Intel(R) UHD Graphics 630"), GpuVendor::Intel);
        assert_eq!(vendor_from_name("NVIDIA GeForce GT 750M"), GpuVendor::Nvidia);
        assert_eq!(vendor_from_name("Mystery GPU"), GpuVendor::Other);
    }
}
