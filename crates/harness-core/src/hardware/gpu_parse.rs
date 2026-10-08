//! Parsers for discrete-GPU tools (nvidia-smi, rocm-smi, sysfs) used on Windows
//! and Linux, plus Linux power-supply entries. Pure functions over text (and
//! small readers over a sysfs-shaped folder) so they are unit-tested on any OS.

// Linux uses every item here; other systems only part of it (macOS: tests only).
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use super::PowerSource;
use std::fs;
use std::path::{Path, PathBuf};

const MIB: u64 = 1024 * 1024;

/// PCI vendor id of AMD GPUs, as in `/sys/class/drm/cardN/device/vendor`.
pub(super) const AMD_PCI_VENDOR: u16 = 0x1002;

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
