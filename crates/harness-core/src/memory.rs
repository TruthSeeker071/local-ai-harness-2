//! Memory math shared by the picker (Part C) and the agent manager (Part D).
//!
//! Rules from the plan:
//! - The engine may only use the GPU working-set cap (`ai_budget_bytes`), about
//!   75% of RAM on Apple Silicon. Never raise it for the user.
//! - Keep the model file under 60-70% of total memory so the OS and the
//!   conversation still fit: under 60% is comfortable, 60-70% is tight, above
//!   70% does not fit.
//! - Conversation memory (KV cache) counts too, per parallel sequence. Helpers
//!   share one loaded model; each adds only its own KV cache.

use crate::catalog::{KvSpec, ModelEntry, ModelFile};
use crate::hardware::HardwareSnapshot;
use serde::{Deserialize, Serialize};

/// Weights at or under this share of total RAM are comfortable.
pub const COMFORT_SHARE: f64 = 0.60;
/// Weights above this share of total RAM never fit.
pub const MAX_SHARE: f64 = 0.70;
/// Engine compute buffers and runtime, independent of slots.
pub const OVERHEAD_BASE_BYTES: u64 = 600_000_000;
/// Extra compute buffer per parallel slot.
pub const OVERHEAD_PER_SLOT_BYTES: u64 = 64_000_000;
/// Smallest context worth running.
pub const MIN_CONTEXT: u32 = 4096;
/// Contexts are rounded down to this step.
pub const CONTEXT_STEP: u32 = 1024;
/// Fraction of peak memory bandwidth llama.cpp achieves when decoding.
pub const DECODE_EFFICIENCY: f32 = 0.55;
/// llama.cpp's default physical batch (`-ub`, `n_ubatch`). The sliding-window
/// cache holds this many cells beyond the window.
pub const LLAMA_UBATCH: u32 = 512;
/// llama.cpp pads per-sequence context and sliding-window cells to this.
pub const KV_PAD: u32 = 256;
/// Share of RAM, beyond what the OS reports as available, that a new model may
/// take before the machine counts as too busy for it (caches and compression
/// macOS gives back under pressure).
pub const BUSY_SLACK_SHARE: f64 = 0.25;
/// Lowest fit multiplier the busy-machine penalty applies.
pub const BUSY_MIN_FACTOR: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Need {
    pub weights_bytes: u64,
    pub kv_bytes: u64,
    pub overhead_bytes: u64,
}

impl Need {
    /// Sum of the parts, saturating (catalog numbers come from the network).
    pub fn total(&self) -> u64 {
        self.weights_bytes.saturating_add(self.kv_bytes).saturating_add(self.overhead_bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitVerdict {
    /// Fits on the GPU with the weights under 60% of RAM.
    Comfortable,
    /// Fits, but weights are 60-70% of RAM or headroom is thin.
    Tight,
    /// Discrete GPU only: does not fit in VRAM, runs split between GPU and CPU (slower).
    Split,
    NoFit,
}

impl FitVerdict {
    pub fn fits(self) -> bool {
        self != FitVerdict::NoFit
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FitReport {
    pub verdict: FitVerdict,
    pub need: Need,
    pub budget_bytes: u64,
    /// Budget minus need; negative when over.
    pub headroom_bytes: i64,
    /// Weights as a share of total RAM.
    pub weights_share: f64,
    pub reason: String,
}

/// Bytes of weights to load: the GGUF file, plus the vision projector when needed.
pub fn weights_bytes(entry: &ModelEntry, file: &ModelFile, with_mmproj: bool) -> u64 {
    let mmproj = if with_mmproj {
        entry.mmproj.as_ref().map(|m| m.size_bytes).unwrap_or(0)
    } else {
        0
    };
    file.size_bytes.saturating_add(mmproj)
}

/// KV cache for `n_seq` sequences of `ctx_per_seq` tokens each, sized the way
/// llama-server allocates it with `-np n_seq` and no `--kv-unified`
/// (src/llama-context.cpp and src/llama-kv-cache-iswa.cpp, build 11429):
/// - each sequence gets `ctx = GGML_PAD(ctx_per_seq, 256)` cells;
/// - sliding-window layers get `GGML_PAD(min(ctx, swa_window + n_ubatch), 256)`
///   cells, with the default `n_ubatch` of 512;
/// - recurrent state is a fixed amount per sequence.
///
/// Saturates instead of overflowing.
pub fn kv_bytes(kv: &KvSpec, ctx_per_seq: u32, n_seq: u32) -> u64 {
    let pad = |cells: u64| cells.div_ceil(KV_PAD as u64).saturating_mul(KV_PAD as u64);
    let ctx = pad(ctx_per_seq as u64);
    let swa_ctx = if kv.swa_window == 0 { 0 } else { pad(ctx.min(kv.swa_window as u64 + LLAMA_UBATCH as u64)) };
    let per_seq = kv
        .bytes_per_token
        .saturating_mul(ctx)
        .saturating_add(kv.swa_bytes_per_token.saturating_mul(swa_ctx))
        .saturating_add(kv.state_bytes_per_seq);
    per_seq.saturating_mul(n_seq.max(1) as u64)
}

pub fn overhead_bytes(n_seq: u32) -> u64 {
    OVERHEAD_BASE_BYTES.saturating_add(OVERHEAD_PER_SLOT_BYTES.saturating_mul(n_seq.max(1) as u64))
}

fn has_discrete_gpu(hw: &HardwareSnapshot) -> bool {
    hw.gpus.iter().any(|g| !g.unified && g.vram_bytes > 0)
}

/// Can `need` run on `hw`? Unified memory: everything must fit the GPU budget and
/// weights must stay under 70% of RAM. Discrete GPU: if it overflows VRAM but the
/// weights fit the RAM share, it runs split (slower).
pub fn check_fit(hw: &HardwareSnapshot, need: Need) -> FitReport {
    let total_ram = hw.total_memory_bytes.max(1);
    let weights_share = need.weights_bytes as f64 / total_ram as f64;
    let budget = hw.ai_budget_bytes;
    let as_i64 = |b: u64| i64::try_from(b).unwrap_or(i64::MAX);
    let headroom = as_i64(budget).saturating_sub(as_i64(need.total()));
    let gb = |b: u64| b as f64 / 1e9;

    let (verdict, reason) = if weights_share > MAX_SHARE {
        (
            FitVerdict::NoFit,
            format!(
                "model file {:.1} GB is {:.0}% of {:.0} GB RAM (limit {:.0}%)",
                gb(need.weights_bytes),
                weights_share * 100.0,
                gb(total_ram),
                MAX_SHARE * 100.0
            ),
        )
    } else if headroom >= 0 {
        // Thin headroom (under 5% of budget) also counts as tight.
        let thin = (headroom as f64) < budget as f64 * 0.05;
        if weights_share <= COMFORT_SHARE && !thin {
            (FitVerdict::Comfortable, format!("needs {:.1} of {:.1} GB", gb(need.total()), gb(budget)))
        } else {
            (
                FitVerdict::Tight,
                format!(
                    "tight: needs {:.1} of {:.1} GB, model file {:.0}% of RAM",
                    gb(need.total()),
                    gb(budget),
                    weights_share * 100.0
                ),
            )
        }
    } else if has_discrete_gpu(hw) {
        // llama.cpp can keep some layers on the CPU. The overflow must fit in RAM
        // next to the OS (weights share already checked above).
        let overflow = (-headroom) as u64;
        let ram_room = (total_ram as f64 * MAX_SHARE) as u64;
        if overflow <= ram_room {
            (
                FitVerdict::Split,
                format!(
                    "{:.1} GB over the {:.1} GB GPU; runs split with the CPU (slower)",
                    gb(overflow),
                    gb(budget)
                ),
            )
        } else {
            (FitVerdict::NoFit, format!("needs {:.1} GB, too big for GPU plus RAM", gb(need.total())))
        }
    } else {
        (
            FitVerdict::NoFit,
            format!("needs {:.1} GB, only {:.1} GB available to AI", gb(need.total()), gb(budget)),
        )
    };

    FitReport { verdict, need, budget_bytes: budget, headroom_bytes: headroom, weights_share, reason }
}

/// Full fit check for a model file at a given context and slot count.
pub fn fit_model(
    hw: &HardwareSnapshot,
    entry: &ModelEntry,
    file: &ModelFile,
    with_mmproj: bool,
    ctx_per_seq: u32,
    n_seq: u32,
) -> FitReport {
    let need = Need {
        weights_bytes: weights_bytes(entry, file, with_mmproj),
        kv_bytes: kv_bytes(&entry.kv, ctx_per_seq, n_seq),
        overhead_bytes: overhead_bytes(n_seq),
    };
    check_fit(hw, need)
}

/// Largest per-sequence context (multiple of `CONTEXT_STEP`, capped at the
/// model's maximum) that fits with `n_seq` sequences. 0 when even `MIN_CONTEXT`
/// does not fit. `Split` counts as fitting only on discrete GPUs.
pub fn max_context(
    hw: &HardwareSnapshot,
    entry: &ModelEntry,
    file: &ModelFile,
    with_mmproj: bool,
    n_seq: u32,
) -> u32 {
    let cap = entry.context_max.max(MIN_CONTEXT);
    if !fit_model(hw, entry, file, with_mmproj, MIN_CONTEXT, n_seq).verdict.fits() {
        return 0;
    }
    // Binary search over steps; fit is monotonic in context.
    let (mut lo, mut hi) = (MIN_CONTEXT / CONTEXT_STEP, cap / CONTEXT_STEP);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fit_model(hw, entry, file, with_mmproj, mid * CONTEXT_STEP, n_seq).verdict.fits() {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo * CONTEXT_STEP
}

/// How many sequences of `ctx_per_seq` fit beside one loaded copy of the model,
/// up to `cap`. This is "max helpers" before speed, heat and battery limits.
pub fn max_parallel(
    hw: &HardwareSnapshot,
    entry: &ModelEntry,
    file: &ModelFile,
    ctx_per_seq: u32,
    cap: u32,
) -> u32 {
    let mut n = 0;
    while n < cap && fit_model(hw, entry, file, false, ctx_per_seq, n + 1).verdict.fits() {
        n += 1;
    }
    n
}

/// Bytes by which `need` exceeds what this machine can hand over right now: the
/// memory free at the last scan (`available_memory_bytes`) plus `BUSY_SLACK_SHARE`
/// of RAM that macOS can usually reclaim from caches and compression. On a
/// discrete GPU only the part that spills out of VRAM into RAM counts. 0 when it
/// fits, or when available memory is unknown (0).
pub fn ram_shortfall(hw: &HardwareSnapshot, need: &Need) -> u64 {
    if hw.available_memory_bytes == 0 {
        return 0;
    }
    let in_ram = if has_discrete_gpu(hw) { need.total().saturating_sub(hw.ai_budget_bytes) } else { need.total() };
    let slack = (hw.total_memory_bytes as f64 * BUSY_SLACK_SHARE) as u64;
    in_ram.saturating_sub(hw.available_memory_bytes.saturating_add(slack))
}

/// Fit multiplier, `BUSY_MIN_FACTOR..=1`, for a tight or split model on a busy
/// machine: what can be handed over (available plus slack) over what the model
/// needs, when the model needs more. Comfortable models are never marked down,
/// so a busy machine only steers a squeeze toward a comfortable choice. The
/// snapshot's available memory must count the harness's own engines as free
/// (see `HardwareSnapshot::available_memory_bytes`).
pub fn busy_factor(hw: &HardwareSnapshot, report: &FitReport) -> f32 {
    if !matches!(report.verdict, FitVerdict::Tight | FitVerdict::Split) {
        return 1.0;
    }
    let short = ram_shortfall(hw, &report.need);
    if short == 0 {
        return 1.0;
    }
    let in_ram = if has_discrete_gpu(hw) {
        report.need.total().saturating_sub(hw.ai_budget_bytes)
    } else {
        report.need.total()
    };
    let room = in_ram.saturating_sub(short);
    ((room as f64 / in_ram.max(1) as f64) as f32).clamp(BUSY_MIN_FACTOR, 1.0)
}

/// Estimated decode speed, tokens/second: memory bandwidth times efficiency over
/// the bytes read per token (active share of the weights). Halved when split.
pub fn est_decode_tps(hw: &HardwareSnapshot, entry: &ModelEntry, file: &ModelFile) -> Option<f32> {
    let bw = hw.memory_bandwidth_gbps?;
    let active_share = (entry.compute_params_b() / entry.params_b.max(0.001)).clamp(0.01, 1.0);
    let bytes_per_token = file.size_bytes as f32 * active_share;
    if bytes_per_token <= 0.0 {
        return None;
    }
    Some(bw * 1e9 * DECODE_EFFICIENCY / bytes_per_token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{License, Quality};
    use crate::hardware::{GpuInfo, GpuVendor, Os, PowerSource, ThermalState};

    const GB: u64 = 1_000_000_000;

    fn mac(total_gb: u64) -> HardwareSnapshot {
        let total = total_gb * 1024 * 1024 * 1024;
        HardwareSnapshot {
            os: Os::Macos,
            arch: "aarch64".into(),
            chip: "Apple M1 Pro".into(),
            cpu_cores: 8,
            perf_cores: Some(6),
            total_memory_bytes: total,
            available_memory_bytes: total / 2,
            gpus: vec![],
            ai_budget_bytes: (total as f64 * 0.74) as u64,
            memory_bandwidth_gbps: Some(200.0),
            free_disk_bytes: 100 * GB,
            power: PowerSource::Ac,
            battery_percent: None,
            thermal: ThermalState::Nominal,
            simulated: Some("test".into()),
        }
    }

    fn model(size_gb: f64, kv_per_token: u64) -> (ModelEntry, ModelFile) {
        let file = ModelFile {
            quant: "Q4_K_M".into(),
            bits: 4.8,
            size_bytes: (size_gb * 1e9) as u64,
            hf_repo: "x/y".into(),
            hf_file: "y.gguf".into(),
            sha256: None,
            local_path: None,
        };
        let entry = ModelEntry {
            id: "m".into(),
            name: "M".into(),
            family: "m".into(),
            vendor: "v".into(),
            params_b: 9.0,
            active_params_b: None,
            context_max: 262_144,
            kv: KvSpec { bytes_per_token: kv_per_token, ..Default::default() },
            capabilities: vec![],
            quality: Quality::default(),
            license: License {
                id: "Apache-2.0".into(),
                name: "Apache 2.0".into(),
                url: String::new(),
                commercial_use: true,
                notes: None,
            },
            files: vec![file.clone()],
            mmproj: None,
            roles: vec![],
            curated: true,
            thinking_toggle: false,
            released: None,
            sources: vec![],
        };
        (entry, file)
    }

    #[test]
    fn kv_formula_handles_swa_and_state() {
        let kv = KvSpec { bytes_per_token: 100, swa_bytes_per_token: 10, swa_window: 1000, state_bytes_per_seq: 5 };
        // 4000 pads to 4096 cells; the window is 1000 + 512 padded to 1536.
        assert_eq!(kv_bytes(&kv, 4000, 1), 100 * 4096 + 10 * 1536 + 5);
        // 500 pads to 512 cells; the window cache is capped by that.
        assert_eq!(kv_bytes(&kv, 500, 2), 2 * (100 * 512 + 10 * 512 + 5));
    }

    #[test]
    fn swa_cells_follow_llama_cpp() {
        // llama.cpp (src/llama-kv-cache-iswa.cpp, b11429) gives each sequence
        // GGML_PAD(min(ctx, n_swa + n_ubatch), 256) sliding-window cells, n_ubatch 512.
        let kv = |window| KvSpec { bytes_per_token: 0, swa_bytes_per_token: 1, swa_window: window, state_bytes_per_seq: 0 };
        assert_eq!(kv_bytes(&kv(1024), 16_384, 1), 1536, "gemma 4: 1024 + 512");
        assert_eq!(kv_bytes(&kv(128), 16_384, 1), 768, "gpt-oss: 128 + 512 padded to 768");
        assert_eq!(kv_bytes(&kv(512), 16_384, 2), 2 * 1024, "per sequence");
        assert_eq!(kv_bytes(&kv(4096), 4096, 1), 4096, "capped by the context");
        assert_eq!(kv_bytes(&kv(0), 16_384, 1), 0, "no sliding window");
    }

    #[test]
    fn context_cells_are_padded_to_256() {
        // Without --kv-unified, llama.cpp pads the per-sequence context to 256.
        let kv = KvSpec { bytes_per_token: 1, swa_bytes_per_token: 1, swa_window: 1000, state_bytes_per_seq: 0 };
        assert_eq!(kv_bytes(&kv, 4000, 1), 4096 + 1536);
        assert_eq!(kv_bytes(&kv, 1000, 1), 1024 + 1024);
    }

    #[test]
    fn huge_catalog_numbers_never_wrap_into_a_fit() {
        // The hosted catalog is data from the network: absurd sizes must not
        // overflow (a panic in debug, a wrapped "fit" in release).
        let hw = mac(16);
        let (mut e, f) = model(1.0, u64::MAX / 4);
        assert_eq!(kv_bytes(&e.kv, 262_144, 8), u64::MAX);
        assert_eq!(fit_model(&hw, &e, &f, false, 262_144, 8).verdict, FitVerdict::NoFit);
        e.kv.bytes_per_token = 1;
        let need = Need { weights_bytes: GB, kv_bytes: 1 << 63, overhead_bytes: OVERHEAD_BASE_BYTES };
        let r = check_fit(&hw, need);
        assert_eq!(r.verdict, FitVerdict::NoFit, "{}", r.reason);
        assert!(r.headroom_bytes < 0);
        let mut hw = hw.clone();
        hw.ai_budget_bytes = u64::MAX;
        let r = check_fit(&hw, Need { weights_bytes: GB, kv_bytes: 0, overhead_bytes: 0 });
        assert_eq!(r.headroom_bytes, i64::MAX - GB as i64);
    }

    #[test]
    fn nine_b_is_comfortable_on_16gb() {
        let hw = mac(16);
        let (e, f) = model(5.68, 32_768);
        let r = fit_model(&hw, &e, &f, false, 16_384, 1);
        assert_eq!(r.verdict, FitVerdict::Comfortable, "{}", r.reason);
    }

    #[test]
    fn nine_b_does_not_fit_8gb() {
        let hw = mac(8);
        let (e, f) = model(5.68, 32_768);
        assert_eq!(fit_model(&hw, &e, &f, false, MIN_CONTEXT, 1).verdict, FitVerdict::NoFit);
        assert_eq!(max_context(&hw, &e, &f, false, 1), 0);
    }

    #[test]
    fn twenty_seven_b_is_tight_on_24gb() {
        let hw = mac(24);
        let (e, f) = model(16.8, 65_536);
        let r = fit_model(&hw, &e, &f, false, 8192, 1);
        assert_eq!(r.verdict, FitVerdict::Tight, "{}", r.reason);
    }

    #[test]
    fn max_context_is_monotonic_and_capped() {
        let hw = mac(16);
        let (e, f) = model(5.68, 131_072);
        let c1 = max_context(&hw, &e, &f, false, 1);
        let c3 = max_context(&hw, &e, &f, false, 3);
        assert!(c1 >= c3 && c3 >= MIN_CONTEXT, "c1={c1} c3={c3}");
        assert!(c1 <= e.context_max && c1 % CONTEXT_STEP == 0);
    }

    #[test]
    fn helpers_scale_with_memory() {
        let (e, f) = model(5.68, 131_072);
        let small = max_parallel(&mac(16), &e, &f, 16_384, 8);
        let big = max_parallel(&mac(64), &e, &f, 16_384, 8);
        assert!(big > small, "big={big} small={small}");
    }

    #[test]
    fn discrete_gpu_overflow_runs_split() {
        let mut hw = mac(32);
        hw.os = Os::Windows;
        hw.arch = "x86_64".into();
        hw.ai_budget_bytes = 11 * 1024 * 1024 * 1024;
        hw.gpus = vec![GpuInfo {
            name: "NVIDIA GeForce RTX 2080 Ti".into(),
            vendor: GpuVendor::Nvidia,
            vram_bytes: hw.ai_budget_bytes,
            unified: false,
        }];
        let (e, f) = model(16.8, 65_536);
        assert_eq!(fit_model(&hw, &e, &f, false, 8192, 1).verdict, FitVerdict::Split);
    }

    #[test]
    fn speed_estimate_uses_active_params() {
        let hw = mac(32);
        let (mut e, f) = model(20.0, 1);
        let dense = est_decode_tps(&hw, &e, &f).unwrap();
        e.params_b = 35.0;
        e.active_params_b = Some(3.0);
        let moe = est_decode_tps(&hw, &e, &f).unwrap();
        assert!(moe > dense * 5.0);
    }
}
