//! Fixed hardware profiles for simulation ("mac-16gb", "pc-rtx2080ti", ...).
use super::HardwareSnapshot;

pub fn profile_names() -> &'static [&'static str] {
    &[
        "mac-8gb", "mac-16gb", "mac-24gb", "mac-32gb", "mac-48gb", "mac-64gb", "mac-128gb",
        "pc-rtx2080ti", "pc-rtx4090", "pc-cpu-16gb",
    ]
}

/// Returns a snapshot for a named profile: plugged in, nominal thermal, plenty of
/// disk, `simulated = Some(name)`. None for unknown names.
pub fn simulate(profile: &str) -> Option<HardwareSnapshot> {
    let _ = profile;
    todo!("hardware::simulate")
}
