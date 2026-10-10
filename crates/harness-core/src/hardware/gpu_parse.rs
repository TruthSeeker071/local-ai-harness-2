//! Parsers for discrete-GPU tools (nvidia-smi, rocm-smi, sysfs, the Windows
//! registry through `reg query`) used on Windows and Linux, plus Linux
//! power-supply entries and Windows power status. Pure functions over text
//! (and small readers over a sysfs-shaped folder) so they are unit-tested on
//! any OS.

// Linux and Windows each use only part of this; macOS uses it in tests only.
#![allow(dead_code)]

use super::{GpuVendor, PowerSource};
use std::fs;
use std::path::{Path, PathBuf};

const MIB: u64 = 1024 * 1024;

/// PCI vendor id of AMD GPUs, as in `/sys/class/drm/cardN/device/vendor`.
pub(super) const AMD_PCI_VENDOR: u16 = 0x1002;
/// PCI vendor ids of NVIDIA and Intel GPUs.
pub(super) const NVIDIA_PCI_VENDOR: u16 = 0x10de;
pub(super) const INTEL_PCI_VENDOR: u16 = 0x8086;

/// Windows display adapter class key. Each installed display driver has a
/// numbered subkey ("0000", "0001", ...) with its `DriverDesc` and the memory
/// size the driver publishes.
pub(super) const DISPLAY_CLASS_KEY: &str =
    r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

/// Registry memory sizes below this are not byte counts: the WDK documents
/// `HardwareInformation.MemorySize` in megabytes, and a driver that follows
/// it to the letter writes "8192" for an 8 GB card (same floor as llmfit).
const MIN_PLAUSIBLE_VRAM_BYTES: u64 = 64 * MIB;

/// One GPU as a vendor tool reports it. `vram_bytes` is None when the tool
/// reports no dedicated memory (NVIDIA unified parts print "[N/A]") or a
/// value that does not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedGpu {
    pub name: String,
    pub vram_bytes: Option<u64>,
}

/// Parses `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits`:
/// one "name, MiB" line per GPU. Lines that do not parse are skipped.
pub(super) fn parse_nvidia_smi(csv: &str) -> Vec<ParsedGpu> {
    csv.lines()
        .filter_map(|line| {
            let (name, memory) = line.rsplit_once(',')?;
            let name = name.trim();
            if name.is_empty() {
                return None;
            }
            let memory = memory.trim().trim_end_matches("MiB").trim();
            let vram_bytes = if is_not_available(memory) {
                None
            } else {
                Some(memory.parse::<u64>().ok()?.saturating_mul(MIB))
            };
            Some(ParsedGpu { name: name.to_string(), vram_bytes })
        })
        .collect()
}

/// nvidia-smi's markers for a value the card does not have.
fn is_not_available(value: &str) -> bool {
    let value = value.trim_matches(|c| c == '[' || c == ']').trim();
    value.eq_ignore_ascii_case("n/a") || value.eq_ignore_ascii_case("not supported")
}

/// Parses `rocm-smi --showproductname` (`product`) and
/// `rocm-smi --showmeminfo vram` (`vram`). Understands both the block layout
/// ("GPU[0] : VRAM Total Memory (B): 8573157376") and the table layout (a
/// header row starting with "Device", one row per GPU). GPUs come back in
/// device order; a GPU without a name is called "AMD GPU <n>".
pub(super) fn parse_rocm_smi(product: &str, vram: &str) -> Vec<ParsedGpu> {
    let names = rocm_records(product);
    let totals = rocm_records(vram);
    let mut devices: Vec<u32> = names.iter().chain(&totals).map(|r| r.device).collect();
    devices.sort_unstable();
    devices.dedup();
    devices
        .into_iter()
        .map(|device| {
            let field = |records: &[RocmRecord], wanted: &str| {
                records
                    .iter()
                    .find(|r| r.device == device && r.field == wanted && !r.value.is_empty())
                    .map(|r| r.value.clone())
            };
            let name = ["card series", "marketing name", "card model"]
                .iter()
                .find_map(|wanted| field(&names, wanted))
                .unwrap_or_else(|| format!("AMD GPU {device}"));
            let vram_bytes = field(&totals, "vram total memory (b)").and_then(|v| v.parse().ok());
            ParsedGpu { name, vram_bytes }
        })
        .collect()
}

/// One "device, field, value" fact from rocm-smi output. `field` is lowercase.
struct RocmRecord {
    device: u32,
    field: String,
    value: String,
}

/// Collects records from either rocm-smi layout. Banner lines ("=====") and
/// anything unrecognised are skipped.
fn rocm_records(text: &str) -> Vec<RocmRecord> {
    let mut records = Vec::new();
    let mut header: Option<Vec<String>> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('=') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("GPU[") {
            // Block layout: "GPU[0] : Card Series: AMD Radeon RX 7600".
            let Some((index, rest)) = rest.split_once(']') else { continue };
            let Ok(device) = index.trim().parse() else { continue };
            let rest = rest.trim_start().trim_start_matches(':');
            let Some((field, value)) = rest.split_once(':') else { continue };
            records.push(RocmRecord {
                device,
                field: field.trim().to_ascii_lowercase(),
                value: value.trim().to_string(),
            });
            continue;
        }
        let cells = split_columns(line);
        match &header {
            None => {
                let first = cells.first().map(|c| c.to_ascii_lowercase());
                if cells.len() > 1 && matches!(first.as_deref(), Some("device" | "gpu")) {
                    header = Some(cells.iter().map(|c| c.to_ascii_lowercase()).collect());
                }
            }
            Some(columns) => {
                let Some(Ok(device)) = cells.first().map(|c| c.parse::<u32>()) else { continue };
                for (field, value) in columns.iter().zip(&cells).skip(1) {
                    records.push(RocmRecord { device, field: field.clone(), value: value.clone() });
                }
            }
        }
    }
    records
}

/// Splits a table row on runs of two or more spaces (or tabs), so cells with
/// single spaces ("Instinct MI60 / MI50") stay whole.
fn split_columns(line: &str) -> Vec<String> {
    line.replace('\t', "  ")
        .split("  ")
        .map(str::trim)
        .filter(|cell| !cell.is_empty())
        .map(str::to_string)
        .collect()
}

/// Reads AMD GPUs from a DRM sysfs root (normally `/sys/class/drm`): every
/// `cardN/device` whose `vendor` is 0x1002, with `mem_info_vram_total` bytes
/// and `product_name` when the driver provides one. Connector entries such as
/// `card0-HDMI-A-1` are ignored.
pub(super) fn read_drm_amd(root: &Path) -> Vec<ParsedGpu> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut cards: Vec<(u32, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let index = name.strip_prefix("card")?.parse::<u32>().ok()?;
            Some((index, entry.path().join("device")))
        })
        .collect();
    cards.sort();
    cards
        .into_iter()
        .filter_map(|(index, device)| {
            let vendor = parse_sysfs_hex(&fs::read_to_string(device.join("vendor")).ok()?)?;
            if vendor != AMD_PCI_VENDOR {
                return None;
            }
            let vram_bytes = fs::read_to_string(device.join("mem_info_vram_total"))
                .ok()
                .and_then(|text| parse_sysfs_u64(&text));
            let name = fs::read_to_string(device.join("product_name"))
                .ok()
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| format!("AMD GPU (card{index})"));
            Some(ParsedGpu { name, vram_bytes })
        })
        .collect()
}

/// A decimal sysfs value such as `mem_info_vram_total`.
pub(super) fn parse_sysfs_u64(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}

/// A hex sysfs id such as `vendor` ("0x1002").
pub(super) fn parse_sysfs_hex(text: &str) -> Option<u16> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    u16::from_str_radix(digits, 16).ok()
}

/// One display adapter from its registry key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RegistryAdapter {
    pub name: String,
    pub vendor: GpuVendor,
    /// None when the driver publishes no plausible memory size.
    pub vram_bytes: Option<u64>,
}

/// One value line of `reg query` output: name, type ("REG_SZ", ...) and data
/// as reg.exe prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RegValue {
    pub name: String,
    pub kind: String,
    pub data: String,
}

/// The numbered adapter subkeys ("...\0000") listed by
/// `reg query <DISPLAY_CLASS_KEY>`. "Configuration", "Properties" and the
/// class key itself are skipped.
pub(super) fn parse_reg_adapter_keys(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| line.starts_with("HKEY_"))
        .filter(|line| {
            line.rsplit('\\')
                .next()
                .is_some_and(|last| last.len() == 4 && last.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(str::to_string)
        .collect()
}

/// Values of the queried key in `reg query <key>` output (no `/s`). reg.exe
/// prints the key path, its values indented by four spaces with fields
/// separated by four spaces, then the paths of its subkeys. Lines that do not
/// have that shape are skipped.
pub(super) fn parse_reg_values(text: &str) -> Vec<RegValue> {
    let mut values = Vec::new();
    let mut headers = 0;
    for line in text.lines() {
        if line.starts_with("HKEY_") {
            headers += 1;
            continue;
        }
        if headers != 1 || !line.starts_with(' ') {
            continue;
        }
        let mut fields = line.trim_start().splitn(3, "    ");
        let (Some(name), Some(kind)) = (fields.next(), fields.next()) else { continue };
        if name.is_empty() || !kind.starts_with("REG_") {
            continue;
        }
        values.push(RegValue {
            name: name.to_string(),
            kind: kind.trim().to_string(),
            data: fields.next().unwrap_or("").trim().to_string(),
        });
    }
    values
}

/// Reads one adapter from `reg query <class key>\00xx` output. None when the
/// key has no `DriverDesc`. The memory size is the 64-bit
/// `HardwareInformation.qwMemorySize` (Windows 10 and later drivers), else the
/// older 32-bit `HardwareInformation.MemorySize` (REG_DWORD or REG_BINARY),
/// which caps at 4 GB. The vendor comes from the PCI id in
/// `MatchingDeviceId`, else from the name.
pub(super) fn parse_reg_adapter(text: &str) -> Option<RegistryAdapter> {
    let values = parse_reg_values(text);
    let value = |name: &str| values.iter().find(|v| v.name.eq_ignore_ascii_case(name));
    let name = value("DriverDesc").map(|v| v.data.clone()).filter(|d| !d.is_empty())?;
    let vram_bytes = ["HardwareInformation.qwMemorySize", "HardwareInformation.MemorySize"]
        .iter()
        .find_map(|wanted| value(wanted).and_then(reg_number).filter(|&bytes| bytes >= MIN_PLAUSIBLE_VRAM_BYTES));
    let vendor = value("MatchingDeviceId")
        .and_then(|v| pci_vendor_in(&v.data))
        .map(vendor_for_pci)
        .unwrap_or_else(|| vendor_for_name(&name));
    Some(RegistryAdapter { name, vendor, vram_bytes })
}

/// A numeric registry value as reg.exe prints it: REG_DWORD and REG_QWORD as
/// "0x..." hex, REG_BINARY as hex bytes in memory order (little-endian, at
/// most 8 of them).
fn reg_number(value: &RegValue) -> Option<u64> {
    match value.kind.as_str() {
        "REG_DWORD" | "REG_QWORD" => {
            let digits = value.data.strip_prefix("0x").or_else(|| value.data.strip_prefix("0X"))?;
            u64::from_str_radix(digits, 16).ok()
        }
        "REG_BINARY" => {
            let hex = value.data.as_bytes();
            if hex.is_empty() || !hex.len().is_multiple_of(2) || hex.len() > 16 {
                return None;
            }
            hex.chunks(2).rev().try_fold(0u64, |acc, pair| {
                let byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
                Some((acc << 8) | u64::from(byte))
            })
        }
        _ => None,
    }
}

/// The vendor id in a PnP id such as `pci\ven_10de&dev_1e07` (any case).
fn pci_vendor_in(device_id: &str) -> Option<u16> {
    let lower = device_id.to_ascii_lowercase();
    let start = lower.find("ven_")? + 4;
    u16::from_str_radix(lower.get(start..start + 4)?, 16).ok()
}

fn vendor_for_pci(id: u16) -> GpuVendor {
    match id {
        NVIDIA_PCI_VENDOR => GpuVendor::Nvidia,
        AMD_PCI_VENDOR => GpuVendor::Amd,
        INTEL_PCI_VENDOR => GpuVendor::Intel,
        _ => GpuVendor::Other,
    }
}

fn vendor_for_name(name: &str) -> GpuVendor {
    let name = name.to_ascii_lowercase();
    if name.contains("nvidia") || name.contains("geforce") {
        GpuVendor::Nvidia
    } else if name.contains("amd") || name.contains("radeon") {
        GpuVendor::Amd
    } else if name.contains("intel") {
        GpuVendor::Intel
    } else {
        GpuVendor::Other
    }
}

/// Decides the power source from Windows' `SYSTEM_POWER_STATUS` fields. A
/// machine without a system battery (`BatteryFlag` 128, a desktop) runs on
/// mains. `ACLineStatus`: 0 offline, 1 online, 255 unknown.
/// `BatteryLifePercent`: 255 unknown.
pub(super) fn interpret_windows_power(ac_line_status: u8, battery_flag: u8, battery_life_percent: u8) -> (PowerSource, Option<u8>) {
    const NO_SYSTEM_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    if battery_flag != UNKNOWN && battery_flag & NO_SYSTEM_BATTERY != 0 {
        return (PowerSource::Ac, None);
    }
    let percent = (battery_life_percent != UNKNOWN).then(|| battery_life_percent.min(100));
    let source = match ac_line_status {
        0 => PowerSource::Battery,
        1 => PowerSource::Ac,
        _ => PowerSource::Unknown,
    };
    (source, percent)
}

/// One entry of `/sys/class/power_supply`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct PowerSupply {
    /// "Mains", "Battery", "USB", ...
    pub kind: String,
    pub online: Option<bool>,
    /// Battery status: "Charging", "Discharging", "Full", "Not charging", "Unknown".
    pub status: Option<String>,
    /// Battery charge in percent.
    pub capacity: Option<u8>,
    /// "Device" for peripherals (mouse, keyboard) that do not power this machine.
    pub scope: Option<String>,
}

/// Reads one power-supply folder (`type`, `online`, `status`, `capacity`, `scope`).
pub(super) fn read_power_supply(dir: &Path) -> PowerSupply {
    let read = |file: &str| {
        fs::read_to_string(dir.join(file))
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    };
    PowerSupply {
        kind: read("type").unwrap_or_default(),
        online: read("online").map(|v| v == "1"),
        status: read("status"),
        capacity: read("capacity").and_then(|v| v.parse::<u8>().ok()).map(|v| v.min(100)),
        scope: read("scope"),
    }
}

/// Decides the power source from power-supply entries. A machine without a
/// system battery (a desktop) runs on mains, so it reports `Ac`.
pub(super) fn interpret_power_supplies(supplies: &[PowerSupply]) -> (PowerSource, Option<u8>) {
    let system: Vec<&PowerSupply> = supplies
        .iter()
        .filter(|s| !s.scope.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("device")))
        .collect();
    let (batteries, external): (Vec<&PowerSupply>, Vec<&PowerSupply>) =
        system.into_iter().partition(|s| s.kind.eq_ignore_ascii_case("battery"));
    if batteries.is_empty() {
        return (PowerSource::Ac, None);
    }
    let percent = batteries.iter().find_map(|b| b.capacity);
    let status_is = |wanted: &str| {
        batteries
            .iter()
            .any(|b| b.status.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(wanted)))
    };
    let mains_online = external.iter().any(|s| s.online == Some(true));
    let mains_offline = !external.is_empty() && external.iter().all(|s| s.online == Some(false));
    // External supplies that report their state are believed first: a battery
    // can still say "Full" for a while after the charger is unplugged.
    let source = if mains_online {
        PowerSource::Ac
    } else if mains_offline || status_is("discharging") {
        PowerSource::Battery
    } else if status_is("charging") || status_is("full") || status_is("not charging") {
        PowerSource::Ac
    } else {
        PowerSource::Unknown
    };
    (source, percent)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * MIB;

    fn fixture_dir(rel: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hardware")
            .join(rel)
    }

    fn gpu(name: &str, vram_bytes: Option<u64>) -> ParsedGpu {
        ParsedGpu { name: name.to_string(), vram_bytes }
    }

    #[test]
    fn nvidia_single_and_multi() {
        let single = include_str!("../../tests/fixtures/hardware/nvidia/single.csv");
        assert_eq!(
            parse_nvidia_smi(single),
            vec![gpu("NVIDIA GeForce RTX 4090", Some(24564 * MIB))]
        );
        let distinct = include_str!("../../tests/fixtures/hardware/nvidia/distinct.csv");
        assert_eq!(
            parse_nvidia_smi(distinct),
            vec![
                gpu("NVIDIA GeForce RTX 4090", Some(24564 * MIB)),
                gpu("NVIDIA GeForce RTX 4080", Some(16376 * MIB)),
            ]
        );
        let identical = include_str!("../../tests/fixtures/hardware/nvidia/identical.csv");
        assert_eq!(parse_nvidia_smi(identical).len(), 2);
        let ti = include_str!("../../tests/fixtures/hardware/nvidia/rtx2080ti.csv");
        assert_eq!(
            parse_nvidia_smi(ti),
            vec![gpu("NVIDIA GeForce RTX 2080 Ti", Some(11264 * MIB))]
        );
    }

    #[test]
    fn nvidia_unified_and_garbage() {
        let unified = include_str!("../../tests/fixtures/hardware/nvidia/unified.csv");
        assert_eq!(parse_nvidia_smi(unified), vec![gpu("NVIDIA GB10", None)]);
        let empty = include_str!("../../tests/fixtures/hardware/nvidia/empty.txt");
        assert!(parse_nvidia_smi(empty).is_empty());
        let errors = include_str!("../../tests/fixtures/hardware/nvidia/error.txt");
        assert!(parse_nvidia_smi(errors).is_empty());
    }

    #[test]
    fn rocm_block_layout() {
        let product = include_str!("../../tests/fixtures/hardware/rocm/block-product.txt");
        let vram = include_str!("../../tests/fixtures/hardware/rocm/block-vram.txt");
        assert_eq!(
            parse_rocm_smi(product, vram),
            vec![
                gpu("AMD Radeon RX 7600", Some(8_573_157_376)),
                gpu("AMD Radeon AI PRO R9700", Some(34_208_743_424)),
            ]
        );
    }

    #[test]
    fn rocm_real_banners_and_tabs() {
        let product = include_str!("../../tests/fixtures/hardware/rocm/banner-product.txt");
        let vram = include_str!("../../tests/fixtures/hardware/rocm/banner-vram.txt");
        assert_eq!(
            parse_rocm_smi(product, vram),
            vec![gpu("Navi 31 [Radeon RX 7900 XTX]", Some(25_753_026_560))]
        );
    }

    #[test]
    fn rocm_table_layout() {
        let product = include_str!("../../tests/fixtures/hardware/rocm/tabular-product.txt");
        let vram = include_str!("../../tests/fixtures/hardware/rocm/tabular-vram.txt");
        assert_eq!(
            parse_rocm_smi(product, vram),
            vec![
                gpu("Instinct MI60 / MI50", Some(34_342_961_152)),
                gpu("Instinct MI60 / MI50", Some(34_342_961_152)),
            ]
        );
    }

    #[test]
    fn rocm_mixed_missing_and_malformed() {
        let product = include_str!("../../tests/fixtures/hardware/rocm/mixed-product.txt");
        let vram = include_str!("../../tests/fixtures/hardware/rocm/mixed-vram.txt");
        assert_eq!(
            parse_rocm_smi(product, vram),
            vec![
                gpu("AMD Radeon Graphics", Some(512 * MIB)),
                gpu("AMD Radeon AI PRO R9700", Some(34_208_743_424)),
            ]
        );
        // VRAM without product names still yields GPUs.
        let unnamed = parse_rocm_smi("", vram);
        assert_eq!(unnamed[0].name, "AMD GPU 0");
        assert_eq!(unnamed[1].vram_bytes, Some(34_208_743_424));
        let malformed = include_str!("../../tests/fixtures/hardware/rocm/malformed.txt");
        assert!(parse_rocm_smi(malformed, malformed).is_empty());
    }

    #[test]
    fn sysfs_values() {
        assert_eq!(parse_sysfs_hex("0x1002\n"), Some(0x1002));
        assert_eq!(parse_sysfs_hex("10de"), Some(0x10de));
        assert_eq!(parse_sysfs_hex("vendor"), None);
        assert_eq!(parse_sysfs_u64("25769803776\n"), Some(24 * GIB));
        assert_eq!(parse_sysfs_u64("not-a-number"), None);
    }

    #[test]
    fn drm_mixed_cards() {
        // card0: AMD 1 GiB, card1: AMD 24 GiB with a product name, card2:
        // NVIDIA (skipped), card0-HDMI-A-1: connector (skipped).
        assert_eq!(
            read_drm_amd(&fixture_dir("sysfs/mixed")),
            vec![
                gpu("AMD GPU (card0)", Some(GIB)),
                gpu("AMD Radeon RX 7900 XTX", Some(24 * GIB)),
            ]
        );
    }

    #[test]
    fn drm_strix_halo_missing_and_malformed() {
        assert_eq!(
            read_drm_amd(&fixture_dir("sysfs/strix-halo")),
            vec![gpu("AMD GPU (card1)", Some(96 * GIB))]
        );
        assert_eq!(
            read_drm_amd(&fixture_dir("sysfs/missing-vram")),
            vec![gpu("AMD GPU (card0)", None)]
        );
        assert_eq!(
            read_drm_amd(&fixture_dir("sysfs/malformed-vram")),
            vec![gpu("AMD GPU (card0)", None)]
        );
        assert!(read_drm_amd(&fixture_dir("sysfs/does-not-exist")).is_empty());
    }

    fn adapter(name: &str, vendor: GpuVendor, vram_bytes: Option<u64>) -> Option<RegistryAdapter> {
        Some(RegistryAdapter { name: name.to_string(), vendor, vram_bytes })
    }

    #[test]
    fn registry_class_lists_numbered_adapter_keys() {
        let class = include_str!("../../tests/fixtures/hardware/windows/reg-class.txt");
        let keys = parse_reg_adapter_keys(class);
        let base = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
        let expected: Vec<String> = ["0000", "0001", "0002", "0003"].iter().map(|n| format!("{base}\\{n}")).collect();
        assert_eq!(keys, expected);
        // reg.exe prints CRLF line ends.
        assert_eq!(parse_reg_adapter_keys(&class.replace('\n', "\r\n")), expected);
        assert!(parse_reg_adapter_keys("ERROR: The system was unable to find the specified registry key or value.").is_empty());
    }

    #[test]
    fn registry_adapters_from_fixtures() {
        // The 64-bit size wins over the 32-bit one capped at 4 GB.
        let ti = include_str!("../../tests/fixtures/hardware/windows/reg-0000-rtx2080ti.txt");
        assert_eq!(parse_reg_adapter(ti), adapter("NVIDIA GeForce RTX 2080 Ti", GpuVendor::Nvidia, Some(11 * GIB)));
        assert_eq!(parse_reg_adapter(&ti.replace('\n', "\r\n")), parse_reg_adapter(ti));
        let amd = include_str!("../../tests/fixtures/hardware/windows/reg-0001-amd-v710.txt");
        assert_eq!(parse_reg_adapter(amd), adapter("AMD Radeon PRO V710", GpuVendor::Amd, Some(30_064_771_072)));
        let intel = include_str!("../../tests/fixtures/hardware/windows/reg-0002-intel-uhd.txt");
        assert_eq!(parse_reg_adapter(intel), adapter("Intel(R) UHD Graphics 770", GpuVendor::Intel, Some(128 * MIB)));
        let basic = include_str!("../../tests/fixtures/hardware/windows/reg-0003-basic-display.txt");
        assert_eq!(parse_reg_adapter(basic), adapter("Microsoft Basic Display Adapter", GpuVendor::Other, None));
    }

    #[test]
    fn registry_adapters_with_only_the_old_32_bit_size() {
        // REG_BINARY bytes are little-endian: 00 00 00 80 is 2 GiB.
        let binary = include_str!("../../tests/fixtures/hardware/windows/reg-legacy-binary.txt");
        assert_eq!(parse_reg_adapter(binary), adapter("AMD Radeon R7 200 Series", GpuVendor::Amd, Some(2 * GIB)));
        // No MatchingDeviceId: the vendor comes from the name.
        let dword = include_str!("../../tests/fixtures/hardware/windows/reg-legacy-dword.txt");
        assert_eq!(parse_reg_adapter(dword), adapter("NVIDIA GeForce GTX 1060 3GB", GpuVendor::Nvidia, Some(3 * GIB)));
    }

    #[test]
    fn registry_malformed_and_implausible_values() {
        let key = |values: &str| format!("\nHKEY_LOCAL_MACHINE\\X\\0000\n{values}\n");
        // Megabyte units (the WDK's documented meaning) are not trusted.
        let megabytes = key("    DriverDesc    REG_SZ    Some Adapter\n    HardwareInformation.MemorySize    REG_DWORD    0x2000");
        assert_eq!(parse_reg_adapter(&megabytes), adapter("Some Adapter", GpuVendor::Other, None));
        let garbage = key("    DriverDesc    REG_SZ    Malformed Adapter\n    HardwareInformation.qwMemorySize    REG_QWORD    not-a-number");
        assert_eq!(parse_reg_adapter(&garbage).unwrap().vram_bytes, None);
        let zero = key("    DriverDesc    REG_SZ    Zero Adapter\n    HardwareInformation.qwMemorySize    REG_QWORD    0x0");
        assert_eq!(parse_reg_adapter(&zero).unwrap().vram_bytes, None);
        // An unusable 64-bit size falls back to the 32-bit one.
        let fallback = format!("{zero}    HardwareInformation.MemorySize    REG_DWORD    0x80000000\n");
        assert_eq!(parse_reg_adapter(&fallback).unwrap().vram_bytes, Some(2 * GIB));
        let odd_binary = key("    DriverDesc    REG_SZ    Odd\n    HardwareInformation.MemorySize    REG_BINARY    0000080");
        assert_eq!(parse_reg_adapter(&odd_binary).unwrap().vram_bytes, None);
        // A key without a DriverDesc, or an empty one, is no adapter.
        assert_eq!(parse_reg_adapter(&key("    HardwareInformation.qwMemorySize    REG_QWORD    0x2c0000000")), None);
        assert_eq!(parse_reg_adapter(&key("    DriverDesc    REG_SZ    ")), None);
        assert_eq!(parse_reg_adapter(""), None);
        // Values of subkeys (a `/s` dump) are not the adapter's.
        let nested = format!("{}HKEY_LOCAL_MACHINE\\X\\0000\\Settings\n    DriverDesc    REG_SZ    Other\n", key(""));
        assert_eq!(parse_reg_adapter(&nested), None);
    }

    #[test]
    fn windows_power_status() {
        // Desktop: no system battery.
        assert_eq!(interpret_windows_power(1, 128, 255), (PowerSource::Ac, None));
        assert_eq!(interpret_windows_power(255, 128, 255), (PowerSource::Ac, None));
        // Laptop plugged in and charging (flag 8), then unplugged at 54%.
        assert_eq!(interpret_windows_power(1, 8, 80), (PowerSource::Ac, Some(80)));
        assert_eq!(interpret_windows_power(0, 0, 54), (PowerSource::Battery, Some(54)));
        // Unknown everything.
        assert_eq!(interpret_windows_power(255, 255, 255), (PowerSource::Unknown, None));
    }

    fn supplies(rel: &str) -> Vec<PowerSupply> {
        let mut dirs: Vec<PathBuf> = fs::read_dir(fixture_dir(rel))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        dirs.sort();
        dirs.iter().map(|d| read_power_supply(d)).collect()
    }

    #[test]
    fn power_supply_fixtures() {
        assert_eq!(
            interpret_power_supplies(&supplies("power_supply/laptop-battery")),
            (PowerSource::Battery, Some(54))
        );
        assert_eq!(
            interpret_power_supplies(&supplies("power_supply/laptop-ac")),
            (PowerSource::Ac, Some(80))
        );
        // A desktop whose only battery is a wireless mouse.
        assert_eq!(
            interpret_power_supplies(&supplies("power_supply/desktop-mouse")),
            (PowerSource::Ac, None)
        );
    }

    /// Unplugged at full charge, some firmware keeps reporting the battery as
    /// "Full" (or "Not charging") for a while. Mains that say they are offline
    /// win: the machine runs on its battery.
    #[test]
    fn mains_offline_beats_a_full_battery_status() {
        let battery = |status: &str| PowerSupply {
            kind: "Battery".into(),
            status: Some(status.into()),
            capacity: Some(100),
            ..Default::default()
        };
        let mains = |online: bool| PowerSupply { kind: "Mains".into(), online: Some(online), ..Default::default() };
        for status in ["Full", "Not charging", "Charging"] {
            assert_eq!(
                interpret_power_supplies(&[mains(false), battery(status)]),
                (PowerSource::Battery, Some(100)),
                "{status}"
            );
            assert_eq!(interpret_power_supplies(&[mains(true), battery(status)]), (PowerSource::Ac, Some(100)), "{status}");
        }
    }

    #[test]
    fn power_supply_rules() {
        assert_eq!(interpret_power_supplies(&[]), (PowerSource::Ac, None));
        let battery = |status: &str| PowerSupply {
            kind: "Battery".into(),
            status: Some(status.into()),
            capacity: Some(40),
            ..Default::default()
        };
        assert_eq!(interpret_power_supplies(&[battery("Full")]), (PowerSource::Ac, Some(40)));
        assert_eq!(
            interpret_power_supplies(&[battery("Discharging")]),
            (PowerSource::Battery, Some(40))
        );
        assert_eq!(
            interpret_power_supplies(&[battery("Unknown")]),
            (PowerSource::Unknown, Some(40))
        );
        let mains_off = PowerSupply { kind: "Mains".into(), online: Some(false), ..Default::default() };
        assert_eq!(
            interpret_power_supplies(&[mains_off, battery("Unknown")]),
            (PowerSource::Battery, Some(40))
        );
    }
}
