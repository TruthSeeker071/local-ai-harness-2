//! plan_team on hand-built hardware snapshots and catalogs.

use harness_core::agents::{plan_team, TeamMode, MAX_SUBTASKS};
use harness_core::catalog::{Catalog, KvSpec, License, ModelEntry, ModelFile, Quality, Role};
use harness_core::hardware::{HardwareSnapshot, Os, PowerSource, ThermalState};
use harness_core::memory::{self, MIN_CONTEXT};
use harness_core::picker::{Classification, ClassifierSource, Pick, ScoreBreakdown};
use harness_core::task::TaskKind;

const GIB: u64 = 1 << 30;

fn mac(total_gib: u64, budget: u64) -> HardwareSnapshot {
    HardwareSnapshot {
        os: Os::Macos,
        arch: "aarch64".into(),
        chip: "Apple M1 Pro".into(),
        cpu_cores: 10,
        perf_cores: Some(8),
        total_memory_bytes: total_gib * GIB,
        available_memory_bytes: total_gib * GIB / 2,
        gpus: vec![],
        ai_budget_bytes: budget,
        memory_bandwidth_gbps: Some(200.0),
        free_disk_bytes: 500_000_000_000,
        power: PowerSource::Ac,
        battery_percent: None,
        thermal: ThermalState::Nominal,
        simulated: Some("test".into()),
    }
}

fn mac16() -> HardwareSnapshot {
    mac(16, 12_713_115_648)
}

fn mac_big(total_gib: u64) -> HardwareSnapshot {
    mac(total_gib, (total_gib * GIB) * 3 / 4)
}

fn model(id: &str, name: &str, params_b: f32, size_bytes: u64, kv: KvSpec, roles: Vec<Role>, tool_use: f32) -> ModelEntry {
    ModelEntry {
        id: id.into(),
        name: name.into(),
        family: "qwen".into(),
        vendor: "Qwen".into(),
        params_b,
        active_params_b: None,
        context_max: 262_144,
        kv,
        capabilities: vec![],
        quality: Quality { general: 50.0, coding: 50.0, tool_use, reasoning: 50.0, vision: 0.0, long_context: 50.0 },
        license: License {
            id: "Apache-2.0".into(),
            name: "Apache 2.0".into(),
            url: String::new(),
            commercial_use: true,
            notes: None,
        },
        files: vec![ModelFile {
            quant: "Q4_K_M".into(),
            bits: 4.8,
            size_bytes,
            hf_repo: format!("x/{id}"),
            hf_file: format!("{id}.gguf"),
            sha256: None,
            local_path: None,
        }],
        mmproj: None,
        roles,
        curated: true,
        thinking_toggle: false,
        released: None,
        sources: vec![],
    }
}

fn hybrid_kv(bytes_per_token: u64) -> KvSpec {
    KvSpec { bytes_per_token, state_bytes_per_seq: 50_000_000, ..Default::default() }
}

fn qwen9b() -> ModelEntry {
    model("qwen3.5-9b", "Qwen 3.5 9B", 9.0, 5_680_000_000, hybrid_kv(32_768), vec![Role::Lead], 55.0)
}

fn qwen35b() -> ModelEntry {
    let mut m = model("qwen3.6-35b-a3b", "Qwen 3.6 35B", 35.0, 21_000_000_000, hybrid_kv(20_480), vec![Role::Lead], 70.0);
    m.active_params_b = Some(3.0);
    m
}

fn qwen4b() -> ModelEntry {
    model("qwen3.5-4b", "Qwen 3.5 4B", 4.0, 2_740_000_000, hybrid_kv(32_768), vec![Role::Helper], 60.0)
}

fn qwen2b() -> ModelEntry {
    model("qwen3.5-2b", "Qwen 3.5 2B", 2.0, 1_280_835_840, hybrid_kv(8_192), vec![Role::Helper], 30.0)
}

fn catalog(models: Vec<ModelEntry>) -> Catalog {
    Catalog { schema_version: 1, updated: "2026-10-01".into(), models }
}

fn cls(task: TaskKind, splittable: bool) -> Classification {
    Classification {
        task,
        confidence: 0.9,
        source: ClassifierSource::Rules,
        needs_vision: false,
        needs_tools: true,
        context_tokens_needed: 8192,
        splittable,
        signals: vec![],
    }
}

fn pick(model: &ModelEntry, ctx: u32, c: &Classification) -> Pick {
    Pick {
        model_id: model.id.clone(),
        quant: "Q4_K_M".into(),
        context_tokens: ctx,
        task: c.task,
        classification: c.clone(),
        fit: memory::FitVerdict::Comfortable,
        score: ScoreBreakdown::default(),
        est_tokens_per_sec: None,
        with_mmproj: false,
        thinking: false,
        needs_download: false,
        reasons: vec![],
        alternatives: vec![],
    }
}

#[test]
fn sixteen_gb_mac_runs_helpers_one_at_a_time() {
    let lead = qwen9b();
    let cat = catalog(vec![lead.clone(), qwen2b()]);
    let c = cls(TaskKind::Research, true);
    let plan = plan_team(&c, &pick(&lead, 32_768, &c), &mac16(), &cat);
    assert_eq!(plan.mode, TeamMode::Team, "{plan:?}");
    assert_eq!(plan.helpers_parallel, 1);
    assert_eq!(plan.engine_slots, 1);
    assert_eq!(plan.helper_model_id, None, "no separate helper below 64 GB");
    assert_eq!(plan.lead_ctx, 32_768);
    assert_eq!(plan.max_subtasks, 3);
    assert!(plan.ctx_per_helper >= MIN_CONTEXT);
    assert_eq!(plan.limited_by, None);
    assert!(plan.reasons.iter().any(|r| r == "16 GB Mac: helpers take turns"), "{:?}", plan.reasons);
}

#[test]
fn lead_context_is_at_least_16k() {
    let lead = qwen9b();
    let cat = catalog(vec![lead.clone()]);
    let c = cls(TaskKind::Research, true);
    let plan = plan_team(&c, &pick(&lead, 8192, &c), &mac16(), &cat);
    assert_eq!(plan.lead_ctx, 16_384);
    assert_eq!(plan.ctx_per_slot(), 16_384);
}

#[test]
fn thirty_two_gb_shares_the_lead_with_three_helpers() {
    let lead = qwen9b();
    let cat = catalog(vec![lead.clone(), qwen4b()]);
    let c = cls(TaskKind::Research, true);
    let plan = plan_team(&c, &pick(&lead, 32_768, &c), &mac_big(32), &cat);
    assert_eq!(plan.mode, TeamMode::Team);
    assert_eq!(plan.helpers_parallel, 3);
    assert_eq!(plan.engine_slots, 3);
    assert_eq!(plan.helper_model_id, None);
    assert_eq!(plan.max_subtasks, 6);
}

#[test]
fn sixty_four_gb_shares_the_lead_when_no_helper_model() {
    let lead = qwen35b();
    let cat = catalog(vec![lead.clone()]);
    let c = cls(TaskKind::Research, true);
    let plan = plan_team(&c, &pick(&lead, 65_536, &c), &mac_big(64), &cat);
    assert_eq!(plan.mode, TeamMode::Team);
    assert!(plan.helpers_parallel >= 3, "{plan:?}");
    assert_eq!(plan.engine_slots, plan.helpers_parallel);
    assert_eq!(plan.helper_model_id, None);
    assert_eq!(plan.max_subtasks, MAX_SUBTASKS.min(2 * plan.helpers_parallel));
}

#[test]
fn sixty_four_gb_uses_best_tool_use_helper_model() {
    let lead = qwen35b();
    let cat = catalog(vec![lead.clone(), qwen2b(), qwen4b()]);
    let c = cls(TaskKind::Research, true);
    let hw = mac_big(64);
    let plan = plan_team(&c, &pick(&lead, 65_536, &c), &hw, &cat);
    assert_eq!(plan.mode, TeamMode::Team);
    assert_eq!(plan.helper_model_id.as_deref(), Some("qwen3.5-4b"), "{plan:?}");
    assert!(plan.helpers_parallel >= 3, "{plan:?}");
    assert_eq!(plan.engine_slots, 1, "main engine holds only the lead");
    assert_eq!(plan.ctx_per_helper, 16_384);
    assert!(
        plan.reasons.iter().any(|r| r.starts_with("64 GB: lead Qwen 3.6 35B plus") && r.contains("Qwen 3.5 4B helpers at once")),
        "{:?}",
        plan.reasons
    );

    // Both engines together fit the budget.
    let helper = cat.get("qwen3.5-4b").unwrap();
    let need = memory::Need {
        weights_bytes: lead.files[0].size_bytes + helper.files[0].size_bytes,
        kv_bytes: memory::kv_bytes(&lead.kv, plan.lead_ctx, 1)
            + memory::kv_bytes(&helper.kv, plan.ctx_per_helper, plan.helpers_parallel),
        overhead_bytes: memory::overhead_bytes(1) + memory::overhead_bytes(plan.helpers_parallel),
    };
    assert!(memory::check_fit(&hw, need).verdict.fits());
}

#[test]
fn helper_model_too_big_to_sit_beside_the_lead_is_skipped() {
    let lead = qwen35b();
    let huge = model("huge-helper", "Huge", 40.0, 30_000_000_000, hybrid_kv(65_536), vec![Role::Helper], 95.0);
    let cat = catalog(vec![lead.clone(), huge, qwen2b()]);
    let c = cls(TaskKind::Research, true);
    let plan = plan_team(&c, &pick(&lead, 65_536, &c), &mac_big(64), &cat);
    assert_eq!(plan.helper_model_id.as_deref(), Some("qwen3.5-2b"), "{plan:?}");
}

#[test]
fn battery_halves_helpers() {
    let lead = qwen35b();
    let cat = catalog(vec![lead.clone()]);
    let c = cls(TaskKind::Research, true);
    let p = pick(&lead, 65_536, &c);
    let plugged = plan_team(&c, &p, &mac_big(64), &cat);
    let mut hw = mac_big(64);
    hw.power = PowerSource::Battery;
    let battery = plan_team(&c, &p, &hw, &cat);
    assert_eq!(battery.helpers_parallel, (plugged.helpers_parallel / 2).max(1));
    assert!(battery.limited_by.as_deref().unwrap_or("").contains("battery"), "{battery:?}");

    // Already at one helper: battery cannot halve further and does not claim it did.
    let mut small = mac16();
    small.power = PowerSource::Battery;
    let lead9 = qwen9b();
    let cat9 = catalog(vec![lead9.clone()]);
    let plan = plan_team(&c, &pick(&lead9, 16_384, &c), &small, &cat9);
    assert_eq!(plan.helpers_parallel, 1);
    assert_eq!(plan.limited_by, None);
}

#[test]
fn thermal_fair_caps_at_two_and_serious_forces_one() {
    let lead = qwen35b();
    let cat = catalog(vec![lead.clone(), qwen4b()]);
    let c = cls(TaskKind::Research, true);
    let p = pick(&lead, 65_536, &c);

    let mut fair = mac_big(64);
    fair.thermal = ThermalState::Fair;
    let plan = plan_team(&c, &p, &fair, &cat);
    assert_eq!(plan.helpers_parallel, 2);
    assert!(plan.limited_by.as_deref().unwrap_or("").contains("fair"));

    let mut serious = mac_big(64);
    serious.thermal = ThermalState::Serious;
    let plan = plan_team(&c, &p, &serious, &cat);
    assert_eq!(plan.mode, TeamMode::Team);
    assert_eq!(plan.helpers_parallel, 1);
    assert_eq!(plan.max_subtasks, 3);
    assert_eq!(plan.limited_by.as_deref(), Some("paused helpers: thermal serious"));
}

#[test]
fn non_splittable_or_non_research_is_solo() {
    let lead = qwen9b();
    let cat = catalog(vec![lead.clone()]);
    for c in [cls(TaskKind::Research, false), cls(TaskKind::Chat, true), cls(TaskKind::Code, false)] {
        let plan = plan_team(&c, &pick(&lead, 32_768, &c), &mac_big(64), &cat);
        assert_eq!(plan.mode, TeamMode::Solo, "{c:?}");
        assert_eq!(plan.helpers_parallel, 0);
        assert_eq!(plan.engine_slots, 1);
        assert_eq!(plan.lead_ctx, 32_768);
        assert!(!plan.reasons.is_empty());
    }
}

#[test]
fn unknown_lead_is_solo() {
    let lead = qwen9b();
    let cat = catalog(vec![qwen2b()]);
    let c = cls(TaskKind::Research, true);
    let plan = plan_team(&c, &pick(&lead, 16_384, &c), &mac16(), &cat);
    assert_eq!(plan.mode, TeamMode::Solo);
}

/// Memory verdict of the whole team as planned: one engine with
/// `engine_slots` slots, plus the helper engine when there is one.
fn team_verdict(plan: &harness_core::agents::TeamPlan, pick: &Pick, hw: &HardwareSnapshot, cat: &Catalog) -> memory::FitVerdict {
    let lead = cat.get(&pick.model_id).unwrap();
    let file = lead.file(&pick.quant).unwrap();
    match &plan.helper_model_id {
        None => memory::fit_model(hw, lead, file, pick.with_mmproj, plan.ctx_per_slot(), plan.engine_slots).verdict,
        Some(id) => {
            let helper = cat.get(id).unwrap();
            let need = memory::Need {
                weights_bytes: memory::weights_bytes(lead, file, pick.with_mmproj)
                    + memory::weights_bytes(helper, &helper.files[0], false),
                kv_bytes: memory::kv_bytes(&lead.kv, plan.lead_ctx, 1)
                    + memory::kv_bytes(&helper.kv, plan.ctx_per_helper, plan.helpers_parallel),
                overhead_bytes: memory::overhead_bytes(1) + memory::overhead_bytes(plan.helpers_parallel),
            };
            memory::check_fit(hw, need).verdict
        }
    }
}

/// On a discrete GPU, helpers must never push a lead that fits in VRAM into a
/// split with the CPU (layers on the CPU run many times slower). The real
/// catalog on the simulated PCs, the research request from the acceptance test.
#[test]
fn helpers_never_split_a_lead_that_fits_the_gpu() {
    use harness_core::hardware;
    use harness_core::picker::{self, PickContext, UserRequest};
    let cat = Catalog::embedded();
    let req = UserRequest {
        text: "Research and compare Rust, Go and Zig for building a CLI tool, with sources.".into(),
        ..Default::default()
    };
    let cls = picker::classify_rules(&req);
    for profile in ["pc-rtx2080ti", "pc-rtx4090"] {
        let hw = hardware::simulate(profile).unwrap();
        let installed = std::collections::HashSet::new();
        let ctx = PickContext {
            hardware: &hw,
            catalog: &cat,
            installed: &installed,
            feedback: None,
            speeds: None,
            allow_download: true,
            curated_only: true,
            controls: None,
        };
        let pick = picker::pick(&cls, &ctx).unwrap();
        assert_ne!(pick.fit, memory::FitVerdict::Split, "{profile}: the lead alone fits the GPU");
        let plan = plan_team(&cls, &pick, &hw, &cat);
        assert_eq!(plan.mode, TeamMode::Team, "{profile}: {:?}", plan.reasons);
        let verdict = team_verdict(&plan, &pick, &hw, &cat);
        assert_ne!(verdict, memory::FitVerdict::Split, "{profile}: {plan:?}");
    }
}
