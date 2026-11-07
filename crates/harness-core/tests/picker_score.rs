//! Picker step 3 on the test catalog: phase 1 acceptance rules 1-8
//! (docs/ARCHITECTURE.md), feedback, downloads, errors and reasons.
//!
//! Hardware snapshots are built by hand (Apple budgets: 74% of RAM below 36 GiB,
//! 75% from 36 GiB, the measured 16 GB value exactly).
use harness_core::catalog::Catalog;
use harness_core::feedback::{FeedbackStore, Signal, SpeedTable};
use harness_core::hardware::{GpuInfo, GpuVendor, HardwareSnapshot, Os, PowerSource, ThermalState};
use harness_core::memory::{self, FitVerdict, MIN_CONTEXT};
use harness_core::picker::score::{HOT_SIZE_SHARE, UNKNOWN_SPEED_FACTOR, task_quality};
use harness_core::picker::{Classification, ClassifierSource, PickContext, PickError, default_model, pick};
use harness_core::{Pick, TaskKind};
use std::collections::HashSet;

const GIB: u64 = 1024 * 1024 * 1024;

fn mac(name: &str, gib: u64, chip: &str, bandwidth: f32) -> HardwareSnapshot {
    let total = gib * GIB;
    let budget = if name == "mac-16gb" {
        12_713_115_648
    } else if gib >= 36 {
        (total as f64 * 0.75) as u64
    } else {
        (total as f64 * 0.74) as u64
    };
    HardwareSnapshot {
        os: Os::Macos,
        arch: "aarch64".into(),
        chip: chip.into(),
        cpu_cores: 10,
        perf_cores: Some(8),
        total_memory_bytes: total,
        available_memory_bytes: total / 2,
        gpus: vec![GpuInfo { name: chip.into(), vendor: GpuVendor::Apple, vram_bytes: budget, unified: true }],
        ai_budget_bytes: budget,
        memory_bandwidth_gbps: Some(bandwidth),
        free_disk_bytes: 500 * 1_000_000_000,
        power: PowerSource::Ac,
        battery_percent: None,
        thermal: ThermalState::Nominal,
        simulated: Some(name.into()),
    }
}

fn mac8() -> HardwareSnapshot {
    mac("mac-8gb", 8, "Apple M2", 100.0)
}
fn mac16() -> HardwareSnapshot {
    mac("mac-16gb", 16, "Apple M1 Pro", 200.0)
}
fn mac24() -> HardwareSnapshot {
    mac("mac-24gb", 24, "Apple M4 Pro", 273.0)
}
fn mac32() -> HardwareSnapshot {
    mac("mac-32gb", 32, "Apple M2 Max", 400.0)
}
fn mac64() -> HardwareSnapshot {
    mac("mac-64gb", 64, "Apple M4 Max", 546.0)
}

/// Smallest to largest.
fn tiers() -> Vec<HardwareSnapshot> {
    vec![mac8(), mac16(), mac24(), mac32(), mac64()]
}

fn catalog() -> Catalog {
    serde_json::from_str(include_str!("fixtures/catalog_test.json")).expect("fixture parses")
}

/// A classification built by hand, sized like a typical request of that kind.
fn cls(task: TaskKind) -> Classification {
    let (needed, vision, tools, split) = match task {
        TaskKind::Chat => (1_100, false, false, false),
        TaskKind::Code => (4_600, false, false, false),
        TaskKind::Vision => (3_200, true, false, false),
        TaskKind::LongDocument => (44_000, false, false, false),
        TaskKind::Reasoning => (8_300, false, false, false),
        TaskKind::Research => (8_400, false, true, true),
    };
    Classification {
        task,
        confidence: 0.9,
        source: ClassifierSource::Rules,
        needs_vision: vision,
        needs_tools: tools,
        context_tokens_needed: needed,
        splittable: split,
        signals: vec!["test".into()],
    }
}

fn run(hw: &HardwareSnapshot, cat: &Catalog, c: &Classification) -> Pick {
    let installed = HashSet::new();
    let ctx = PickContext {
        hardware: hw,
        catalog: cat,
        installed: &installed,
        feedback: None,
        speeds: None,
        allow_download: true,
        curated_only: true,
        controls: None,
    };
    pick(c, &ctx).unwrap_or_else(|e| panic!("{:?} {:?}: {e}", hw.simulated, c.task))
}

fn quality(cat: &Catalog, p: &Pick) -> f32 {
    task_quality(cat.get(&p.model_id).unwrap(), p.task)
}

fn weights(cat: &Catalog, p: &Pick) -> u64 {
    let m = cat.get(&p.model_id).unwrap();
    memory::weights_bytes(m, m.default_file(), p.with_mmproj)
}

/// Independent check that a pick really fits at its context.
fn assert_fits(hw: &HardwareSnapshot, cat: &Catalog, p: &Pick) {
    let m = cat.get(&p.model_id).unwrap();
    let r = memory::fit_model(hw, m, m.default_file(), p.with_mmproj, p.context_tokens, 1);
    assert!(r.verdict.fits(), "{:?} {} {:?}: {}", hw.simulated, p.model_id, p.task, r.reason);
    assert_eq!(r.verdict, p.fit);
    assert!(p.context_tokens >= MIN_CONTEXT);
}

fn no_em_dash(p: &Pick) {
    for r in &p.reasons {
        assert!(!r.contains('\u{2014}'), "em dash in reason: {r}");
    }
}

// Rule 1: every pick fits and has at least MIN_CONTEXT.
#[test]
fn rule1_every_pick_fits() {
    let cat = catalog();
    for hw in tiers() {
        for task in TaskKind::ALL {
            let p = run(&hw, &cat, &cls(task));
            assert_fits(&hw, &cat, &p);
            assert_ne!(p.fit, FitVerdict::NoFit);
            assert!(p.alternatives.len() <= 6);
            assert!(p.alternatives.iter().all(|a| a.model_id != p.model_id));
            assert!(p.alternatives.iter().filter(|a| a.rejected.is_some()).all(|a| !a.rejected.as_ref().unwrap().is_empty()));
            no_em_dash(&p);
        }
    }
}

// Rule 2: an 8 GB Mac chats with a model of at most ~4B params, never the 9B.
#[test]
fn rule2_8gb_chat_is_small() {
    let cat = catalog();
    let p = run(&mac8(), &cat, &cls(TaskKind::Chat));
    assert!(cat.get(&p.model_id).unwrap().params_b <= 4.5, "{}", p.model_id);
    assert_ne!(p.model_id, "qwen3.5-9b");
    assert_eq!(p.context_tokens, 16_384);
}

// Rule 3: a 16 GB Mac chats with Qwen 3.5 9B.
#[test]
fn rule3_16gb_chat_is_9b() {
    let cat = catalog();
    let p = run(&mac16(), &cat, &cls(TaskKind::Chat));
    assert_eq!(p.model_id, "qwen3.5-9b", "{:#?}", p.alternatives);
    assert_eq!(p.fit, FitVerdict::Comfortable);
    assert!(p.reasons.iter().any(|r| r.contains("6.9 of 12.7 GB")), "{:#?}", p.reasons);
    assert!(p.reasons.iter().any(|r| r.contains("tokens/s")));
    assert!(p.needs_download && !p.thinking && !p.with_mmproj);
}

// Rule 4: 24 GB codes with the 27B (tight) and chats with a comfortable model.
#[test]
fn rule4_24gb_code_is_27b_and_chat_is_comfortable() {
    let cat = catalog();
    let hw = mac24();
    let code = run(&hw, &cat, &cls(TaskKind::Code));
    assert_eq!(code.model_id, "qwen3.6-27b", "{:#?}", code.alternatives);
    assert_eq!(code.fit, FitVerdict::Tight);
    assert!(code.context_tokens >= cls(TaskKind::Code).context_tokens_needed);
    let chat = run(&hw, &cat, &cls(TaskKind::Chat));
    assert_eq!(chat.fit, FitVerdict::Comfortable, "{}", chat.model_id);
}

// Rule 5: 32 GB chats with the 35B-A3B and codes with the 27B.
#[test]
fn rule5_32gb_chat_moe_and_code_27b() {
    let cat = catalog();
    let hw = mac32();
    assert_eq!(run(&hw, &cat, &cls(TaskKind::Chat)).model_id, "qwen3.6-35b-a3b");
    assert_eq!(run(&hw, &cat, &cls(TaskKind::Code)).model_id, "qwen3.6-27b");
}

// Rule 6: an image always gets a model with a vision projector.
#[test]
fn rule6_vision_on_every_tier() {
    let cat = catalog();
    for hw in tiers() {
        let p = run(&hw, &cat, &cls(TaskKind::Vision));
        let m = cat.get(&p.model_id).unwrap();
        assert!(m.mmproj.is_some(), "{:?}: {}", hw.simulated, p.model_id);
        assert!(p.with_mmproj);
        assert!(p.reasons.iter().any(|r| r.contains("vision projector")));
        assert_fits(&hw, &cat, &p);
    }
    assert_eq!(run(&mac8(), &cat, &cls(TaskKind::Vision)).model_id, "gemma-4-e2b");
}

// Rule 7: more memory never gives a lower-quality pick for the same task.
#[test]
fn rule7_more_memory_never_lowers_quality() {
    let cat = catalog();
    for task in TaskKind::ALL {
        let mut last = (String::from("none"), 0.0f32);
        for hw in tiers() {
            let p = run(&hw, &cat, &cls(task));
            let q = quality(&cat, &p);
            assert!(q >= last.1, "{task}: {:?} picked {} ({q}) below {} ({})", hw.simulated, p.model_id, last.0, last.1);
            last = (p.model_id.clone(), q);
        }
    }
}

fn variants(hw: &HardwareSnapshot) -> Vec<HardwareSnapshot> {
    let mut out = Vec::new();
    for (power, pct) in [(PowerSource::Ac, None), (PowerSource::Battery, Some(80)), (PowerSource::Battery, Some(15))] {
        for thermal in [ThermalState::Nominal, ThermalState::Fair, ThermalState::Serious, ThermalState::Critical] {
            if power == PowerSource::Ac && thermal == ThermalState::Nominal {
                continue;
            }
            let mut h = hw.clone();
            h.power = power;
            h.battery_percent = pct;
            h.thermal = thermal;
            out.push(h);
        }
    }
    out
}

/// Weights of the smallest capable model that fits at all.
fn smallest_capable(hw: &HardwareSnapshot, cat: &Catalog, c: &Classification) -> Option<u64> {
    cat.curated()
        .filter(|m| task_quality(m, c.task) > 0.0 && (!c.needs_vision || m.mmproj.is_some()))
        .filter(|m| memory::max_context(hw, m, m.default_file(), c.needs_vision, 1) > 0)
        .map(|m| memory::weights_bytes(m, m.default_file(), c.needs_vision))
        .min()
}

// Rule 8: battery or heat never picks larger; Serious/Critical picks clearly smaller when possible.
#[test]
fn rule8_battery_and_heat_never_pick_larger() {
    let cat = catalog();
    for hw in tiers() {
        for task in TaskKind::ALL {
            let c = cls(task);
            let nominal = run(&hw, &cat, &c);
            let nominal_w = weights(&cat, &nominal);
            for h in variants(&hw) {
                let p = run(&h, &cat, &c);
                assert_fits(&h, &cat, &p);
                let w = weights(&cat, &p);
                assert!(
                    w <= nominal_w,
                    "{:?} {task} {:?}/{:?}: {} is larger than {}",
                    hw.simulated,
                    h.power,
                    h.thermal,
                    p.model_id,
                    nominal.model_id
                );
                let limit = (nominal_w as f64 * HOT_SIZE_SHARE) as u64;
                if h.thermal >= ThermalState::Serious && smallest_capable(&h, &cat, &c).is_some_and(|s| s <= limit) {
                    assert!(w <= limit, "{:?} {task} {:?}: {} not clearly smaller", hw.simulated, h.thermal, p.model_id);
                }
                assert!(p.score.conditions > 0.0 && p.score.conditions <= 1.0);
                assert!(
                    p.reasons.iter().any(|r| r.contains("battery") || r.contains("warm") || r.contains("hot")),
                    "{:#?}",
                    p.reasons
                );
            }
        }
    }
}

#[test]
fn serious_heat_switches_16gb_chat_to_a_smaller_model() {
    let cat = catalog();
    let mut hw = mac16();
    hw.thermal = ThermalState::Serious;
    let p = run(&hw, &cat, &cls(TaskKind::Chat));
    assert_ne!(p.model_id, "qwen3.5-9b");
    assert!(p.reasons.iter().any(|r| r.contains("to cut heat") && r.contains("Qwen 3.5 9B")), "{:#?}", p.reasons);
    assert!(p.alternatives.iter().any(|a| a.model_id == "qwen3.5-9b" && a.rejected.is_some()));
}

#[test]
fn plain_battery_keeps_a_good_16gb_chat_pick() {
    let cat = catalog();
    let mut hw = mac16();
    hw.power = PowerSource::Battery;
    hw.battery_percent = Some(70);
    let p = run(&hw, &cat, &cls(TaskKind::Chat));
    assert_eq!(p.model_id, "qwen3.5-9b");
    assert!(p.score.conditions < 1.0);
}

#[test]
fn reasoning_turns_thinking_on() {
    let cat = catalog();
    let p = run(&mac16(), &cat, &cls(TaskKind::Reasoning));
    assert!(p.thinking, "{}", p.model_id);
    assert!(p.reasons.iter().any(|r| r.contains("Thinking mode")));
    assert!(!run(&mac16(), &cat, &cls(TaskKind::Chat)).thinking);
}

#[test]
fn long_document_gets_the_context_it_needs() {
    let cat = catalog();
    let c = cls(TaskKind::LongDocument);
    for hw in tiers() {
        let p = run(&hw, &cat, &c);
        assert!(p.context_tokens >= c.context_tokens_needed, "{:?}: {} at {}", hw.simulated, p.model_id, p.context_tokens);
        assert!(!p.reasons.iter().any(|r| r.contains("trimmed")));
    }
    // Qwen 3 14B cannot reach it on 16 GB: it scores lower for the short context.
    let p = run(&mac16(), &cat, &c);
    assert_ne!(p.model_id, "qwen3-14b");
}

#[test]
fn context_beyond_every_model_is_trimmed_with_a_reason() {
    let cat = catalog();
    let mut c = cls(TaskKind::Chat);
    c.context_tokens_needed = 400_000;
    let p = run(&mac64(), &cat, &c);
    assert!(p.context_tokens < 400_000);
    assert!(p.reasons.iter().any(|r| r.contains("oldest messages will be trimmed")), "{:#?}", p.reasons);
    assert!(p.score.fit < 1.0);

    // A document too long for any model: the document is cut, not old messages.
    let mut d = cls(TaskKind::LongDocument);
    d.context_tokens_needed = 400_000;
    let p = run(&mac64(), &cat, &d);
    assert!(p.context_tokens < 400_000);
    assert!(p.reasons.iter().any(|r| r.contains("document will be trimmed")), "{:#?}", p.reasons);
}

#[test]
fn code_context_defaults_to_32k_when_it_fits() {
    let cat = catalog();
    let p = run(&mac32(), &cat, &cls(TaskKind::Code));
    assert_eq!(p.context_tokens, 32_768);
    let v = run(&mac16(), &cat, &cls(TaskKind::Vision));
    assert_eq!(v.context_tokens, 8_192);
}

#[test]
fn router_model_is_never_picked() {
    let cat = catalog();
    for hw in tiers() {
        for task in TaskKind::ALL {
            assert_ne!(run(&hw, &cat, &cls(task)).model_id, "arch-router-1.5b");
        }
    }
}

#[test]
fn curated_only_hides_uncurated_models() {
    let cat = catalog();
    let hw = mac32();
    let installed = HashSet::new();
    let mut ctx = PickContext {
        hardware: &hw,
        catalog: &cat,
        installed: &installed,
        feedback: None,
        speeds: None,
        allow_download: true,
        curated_only: true,
        controls: None,
    };
    let curated = pick(&cls(TaskKind::Code), &ctx).unwrap();
    assert_eq!(curated.model_id, "qwen3.6-27b");
    assert!(curated.alternatives.iter().all(|a| a.model_id != "qwen3-coder-30b-a3b"));
    ctx.curated_only = false;
    let all = pick(&cls(TaskKind::Code), &ctx).unwrap();
    assert_eq!(all.model_id, "qwen3-coder-30b-a3b");
}

#[test]
fn without_downloads_only_installed_models_are_picked() {
    let cat = catalog();
    let hw = mac32();
    let installed: HashSet<String> = ["qwen3.5-4b".to_string()].into_iter().collect();
    let ctx = PickContext {
        hardware: &hw,
        catalog: &cat,
        installed: &installed,
        feedback: None,
        speeds: None,
        allow_download: false,
        curated_only: true,
        controls: None,
    };
    let p = pick(&cls(TaskKind::Chat), &ctx).unwrap();
    assert_eq!(p.model_id, "qwen3.5-4b");
    assert!(!p.needs_download);
    assert!(!p.reasons.iter().any(|r| r.contains("download")));
    assert!(p.alternatives.iter().any(|a| a.rejected.as_deref().is_some_and(|r| r.contains("not downloaded"))));
    // Nothing installed can see: no capable model.
    assert_eq!(pick(&cls(TaskKind::Vision), &ctx).unwrap_err(), PickError::NoCapableModel(TaskKind::Vision));
}

#[test]
fn installed_bonus_breaks_near_ties_only() {
    let cat = catalog();
    let hw = mac16();
    let installed: HashSet<String> = ["qwen3.5-4b".to_string()].into_iter().collect();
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
    let p = pick(&cls(TaskKind::Chat), &ctx).unwrap();
    assert_eq!(p.model_id, "qwen3.5-9b", "a small bonus must not beat a clearly better model");
    let four = p.alternatives.iter().find(|a| a.model_id == "qwen3.5-4b").unwrap();
    assert!(four.score.installed > 1.0);
    assert_eq!(p.score.installed, 1.0);
}

#[test]
fn nothing_fits_on_a_tiny_machine() {
    let cat = catalog();
    let hw = mac("tiny", 2, "Apple M1", 68.0);
    let installed = HashSet::new();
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
    match pick(&cls(TaskKind::Chat), &ctx) {
        Err(PickError::NothingFits(msg)) => assert!(msg.contains("GB"), "{msg}"),
        other => panic!("expected NothingFits, got {other:?}"),
    }
}

#[test]
fn no_projector_anywhere_means_no_capable_model() {
    let mut cat = catalog();
    for m in &mut cat.models {
        m.mmproj = None;
    }
    let hw = mac64();
    let installed = HashSet::new();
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
    assert_eq!(pick(&cls(TaskKind::Vision), &ctx).unwrap_err(), PickError::NoCapableModel(TaskKind::Vision));
}

fn feedback_store() -> (tempfile::TempDir, FeedbackStore) {
    let dir = tempfile::tempdir().unwrap();
    let s = FeedbackStore::load(&dir.path().join("feedback.json"));
    (dir, s)
}

#[test]
fn thumbs_down_streak_flips_a_close_decision() {
    let cat = catalog();
    let hw = mac16();
    let installed = HashSet::new();
    let (_d, mut fb) = feedback_store();
    for _ in 0..12 {
        fb.record("qwen3.5-9b", TaskKind::Chat, Signal::ThumbsDown);
    }
    let ctx = PickContext {
        hardware: &hw,
        catalog: &cat,
        installed: &installed,
        feedback: Some(&fb),
        speeds: None,
        allow_download: true,
        curated_only: true,
        controls: None,
    };
    let p = pick(&cls(TaskKind::Chat), &ctx).unwrap();
    assert_ne!(p.model_id, "qwen3.5-9b");
    assert_fits(&hw, &cat, &p);
    let nine = p.alternatives.iter().find(|a| a.model_id == "qwen3.5-9b").unwrap();
    assert!((nine.score.feedback - 0.7).abs() < 1e-4);
    // Other tasks are untouched.
    assert_eq!(pick(&cls(TaskKind::Reasoning), &ctx).unwrap().model_id, run(&hw, &cat, &cls(TaskKind::Reasoning)).model_id);
}

#[test]
fn feedback_never_selects_a_model_that_does_not_fit() {
    let cat = catalog();
    let hw = mac16();
    let installed = HashSet::new();
    let (_d, mut fb) = feedback_store();
    for task in TaskKind::ALL {
        for _ in 0..50 {
            for m in ["qwen3.6-27b", "qwen3.6-35b-a3b"] {
                fb.record(m, task, Signal::ThumbsUp);
            }
            for m in ["gemma-4-e2b", "qwen3.5-2b", "qwen3.5-4b", "qwen3.5-9b", "qwen3-14b"] {
                fb.record(m, task, Signal::ThumbsDown);
            }
        }
    }
    let ctx = PickContext {
        hardware: &hw,
        catalog: &cat,
        installed: &installed,
        feedback: Some(&fb),
        speeds: None,
        allow_download: true,
        curated_only: true,
        controls: None,
    };
    for task in TaskKind::ALL {
        let p = pick(&cls(task), &ctx).unwrap();
        assert!(p.model_id != "qwen3.6-27b" && p.model_id != "qwen3.6-35b-a3b", "{task}: {}", p.model_id);
        assert_fits(&hw, &cat, &p);
        assert!(p.reasons.iter().any(|r| r.contains("ratings")), "{:#?}", p.reasons);
    }
}

#[test]
fn measured_speed_replaces_the_estimate() {
    let cat = catalog();
    let hw = mac16();
    let installed = HashSet::new();
    let mut speeds = SpeedTable::default();
    speeds.record("qwen3.5-9b", "Q4_K_M", 300.0, 23.5);
    let ctx = PickContext {
        hardware: &hw,
        catalog: &cat,
        installed: &installed,
        feedback: None,
        speeds: Some(&speeds),
        allow_download: true,
        curated_only: true,
        controls: None,
    };
    let p = pick(&cls(TaskKind::Chat), &ctx).unwrap();
    assert_eq!(p.model_id, "qwen3.5-9b");
    assert_eq!(p.est_tokens_per_sec, Some(23.5));
    assert!(p.reasons.iter().any(|r| r.contains("About 24 tokens/s") && r.contains("measured")), "{:#?}", p.reasons);
    // A painfully slow measurement pushes the model down.
    let mut slow = SpeedTable::default();
    slow.record("qwen3.5-9b", "Q4_K_M", 10.0, 0.5);
    let ctx = PickContext { speeds: Some(&slow), ..ctx };
    assert_ne!(pick(&cls(TaskKind::Chat), &ctx).unwrap().model_id, "qwen3.5-9b");
}

#[test]
fn unknown_bandwidth_is_neutral() {
    let cat = catalog();
    let mut hw = mac16();
    hw.memory_bandwidth_gbps = None;
    let p = run(&hw, &cat, &cls(TaskKind::Chat));
    assert_fits(&hw, &cat, &p);
    assert_eq!(p.est_tokens_per_sec, None);
    assert_eq!(p.score.speed, UNKNOWN_SPEED_FACTOR);
    assert!(p.alternatives.iter().filter(|a| a.rejected.is_none()).all(|a| a.score.speed == UNKNOWN_SPEED_FACTOR));
}

#[test]
fn discrete_gpu_split_is_allowed_but_penalised() {
    let cat = catalog();
    let mut hw = mac32();
    hw.os = Os::Windows;
    hw.arch = "x86_64".into();
    hw.chip = "AMD Ryzen 9 7950X".into();
    hw.ai_budget_bytes = 11 * GIB;
    hw.memory_bandwidth_gbps = Some(616.0);
    hw.gpus = vec![GpuInfo {
        name: "NVIDIA GeForce RTX 2080 Ti".into(),
        vendor: GpuVendor::Nvidia,
        vram_bytes: 11 * GIB,
        unified: false,
    }];
    for task in TaskKind::ALL {
        let p = run(&hw, &cat, &cls(task));
        assert_fits(&hw, &cat, &p);
        if p.fit == FitVerdict::Split {
            assert!(p.score.fit <= 0.6 + 1e-6);
            assert!(p.reasons.iter().any(|r| r.contains("split")));
        }
    }
}

#[test]
fn default_model_is_the_typical_chat_pick() {
    let cat = catalog();
    let expected = [("mac-8gb", "qwen3.5-4b"), ("mac-16gb", "qwen3.5-9b"), ("mac-32gb", "qwen3.6-35b-a3b")];
    for hw in tiers() {
        // Something small is installed, the Mac is on battery: neither changes the default.
        let mut h = hw.clone();
        h.power = PowerSource::Battery;
        h.thermal = ThermalState::Fair;
        let installed: HashSet<String> = ["qwen3.5-2b".to_string()].into_iter().collect();
        let ctx = PickContext {
            hardware: &h,
            catalog: &cat,
            installed: &installed,
            feedback: None,
            speeds: None,
            allow_download: false,
            curated_only: true,
            controls: None,
        };
        let p = default_model(&ctx).unwrap();
        assert_eq!(p.task, TaskKind::Chat);
        assert_eq!(p.context_tokens, 16_384, "{:?} {}", hw.simulated, p.model_id);
        assert_eq!(p.score.installed, 1.0);
        assert_fits(&hw, &cat, &p);
        if let Some((_, id)) = expected.iter().find(|(n, _)| Some(*n) == hw.simulated.as_deref()) {
            assert_eq!(&p.model_id, id, "{:?}", hw.simulated);
        }
    }
}

#[test]
fn reasons_explain_task_model_memory_speed_and_download() {
    let cat = catalog();
    let mut c = cls(TaskKind::Code);
    c.signals = vec!["code fence".into(), "file name ending in .rs".into()];
    let p = run(&mac24(), &cat, &c);
    let all = p.reasons.join("\n");
    assert!(all.contains("coding request (code fence, file name ending in .rs)"), "{all}");
    assert!(all.contains("Qwen 3.6 27B"), "{all}");
    assert!(all.contains("GB available to AI") && all.contains("tight fit"), "{all}");
    assert!(all.contains("tokens/s"), "{all}");
    assert!(all.contains("one-time download of about 16.8 GB"), "{all}");
    no_em_dash(&p);
}

// ---------------------------------------------------------------------------
// Busy machine and quant choice, on the real catalog and simulated profiles.

fn sim(profile: &str) -> HardwareSnapshot {
    harness_core::hardware::simulate(profile).unwrap()
}

/// A tight pick on a machine whose other apps hold most of the memory steers to
/// a comfortable model; with the usual free memory the tight pick stays.
#[test]
fn busy_machine_prefers_a_comfortable_model_over_a_squeeze() {
    let cat = Catalog::embedded();
    let c = cls(TaskKind::Code);
    let hw = sim("mac-24gb");
    let calm = run(&hw, &cat, &c);
    assert_eq!((calm.model_id.as_str(), calm.fit), ("qwen3.6-27b", FitVerdict::Tight));
    assert!(!calm.reasons.join(" ").contains("Other apps hold"), "{:?}", calm.reasons);

    let mut busy = hw.clone();
    busy.available_memory_bytes = 4_000_000_000;
    let p = run(&busy, &cat, &c);
    assert_eq!(p.fit, FitVerdict::Comfortable, "{} {:?}", p.model_id, p.reasons);
    assert!(p.reasons.join(" ").contains("Other apps hold a lot of memory right now (about 4.0 GB free)"), "{:?}", p.reasons);
    no_em_dash(&p);
}

/// The penalty is soft: a modest shortfall (macOS reclaims caches) changes nothing.
#[test]
fn small_memory_gap_is_ignored() {
    let cat = Catalog::embedded();
    let c = cls(TaskKind::Code);
    let mut hw = sim("mac-24gb");
    let need = run(&hw, &cat, &c);
    let m = cat.get(&need.model_id).unwrap();
    let report = memory::fit_model(&hw, m, m.file(&need.quant).unwrap(), false, need.context_tokens, 1);
    // Free memory a fifth of RAM short of the need: inside the slack.
    hw.available_memory_bytes = report.need.total() - hw.total_memory_bytes / 5;
    assert_eq!(memory::busy_factor(&hw, &report), 1.0);
    assert_eq!(run(&hw, &cat, &c).model_id, "qwen3.6-27b");
}

/// Comfortable picks are never marked down, however busy the machine is.
#[test]
fn busy_machine_never_shrinks_a_comfortable_pick() {
    let cat = Catalog::embedded();
    let mut hw = sim("mac-16gb");
    hw.available_memory_bytes = 500_000_000;
    let p = run(&hw, &cat, &cls(TaskKind::Chat));
    assert_eq!((p.model_id.as_str(), p.fit), ("qwen3.5-9b", FitVerdict::Comfortable));
    assert_eq!(p.score.fit, 1.0);
}

/// Unknown available memory (0) is no penalty.
#[test]
fn unknown_available_memory_is_no_penalty() {
    let cat = Catalog::embedded();
    let mut hw = sim("mac-24gb");
    hw.available_memory_bytes = 0;
    assert_eq!(run(&hw, &cat, &cls(TaskKind::Code)).model_id, "qwen3.6-27b");
}

/// Plenty of memory and speed: the winner moves to its 8-bit file. Where the
/// 8-bit file would be tight or too slow, the default file stays.
#[test]
fn q8_when_it_fits_comfortably_and_stays_fast() {
    let cat = Catalog::embedded();
    // 64 GB M4 Max: the MoE chat model at 8 bits is comfortable and fast.
    let p = run(&sim("mac-64gb"), &cat, &cls(TaskKind::Chat));
    assert_eq!((p.model_id.as_str(), p.quant.as_str()), ("qwen3.6-35b-a3b", "Q8_0"), "{:?}", p.reasons);
    assert_eq!(p.fit, FitVerdict::Comfortable);
    assert!(p.est_tokens_per_sec.unwrap() >= 20.0);
    let m = cat.get(&p.model_id).unwrap();
    let r = memory::fit_model(&sim("mac-64gb"), m, m.file("Q8_0").unwrap(), false, p.context_tokens, 1);
    assert_eq!(r.verdict, FitVerdict::Comfortable);
    assert!(p.reasons.join(" ").contains("8-bit file (Q8_0"), "{:?}", p.reasons);
    assert!(p.reasons.join(" ").contains("one-time download of about 36.9 GB"), "{:?}", p.reasons);
    no_em_dash(&p);

    // 16 GB: 9B at 8 bits would fit but runs about 11 tok/s, under chat's 20.
    let p = run(&sim("mac-16gb"), &cat, &cls(TaskKind::Chat));
    assert_eq!((p.model_id.as_str(), p.quant.as_str()), ("qwen3.5-9b", "Q4_K_M"));
    // 32 GB: the 35B MoE at 8 bits does not fit.
    let p = run(&sim("mac-32gb"), &cat, &cls(TaskKind::Chat));
    assert_eq!((p.model_id.as_str(), p.quant.as_str()), ("qwen3.6-35b-a3b", "Q4_K_M"));
}

/// Battery, heat, a busy machine and research teams keep the default file.
#[test]
fn q8_only_when_plugged_in_cool_idle_and_solo() {
    let cat = Catalog::embedded();
    let base = sim("mac-64gb");
    let c = cls(TaskKind::Chat);
    for (name, hw) in [
        ("battery", HardwareSnapshot { power: PowerSource::Battery, battery_percent: Some(80), ..base.clone() }),
        ("fair", HardwareSnapshot { thermal: ThermalState::Fair, ..base.clone() }),
        ("busy", HardwareSnapshot { available_memory_bytes: 8_000_000_000, ..base.clone() }),
    ] {
        let p = run(&hw, &cat, &c);
        assert_eq!(p.quant, "Q4_K_M", "{name}: {} {:?}", p.model_id, p.reasons);
    }
    let mut research = cls(TaskKind::Research);
    research.context_tokens_needed = 8_400;
    for profile in ["mac-24gb", "mac-64gb", "pc-rtx2080ti"] {
        let p = run(&sim(profile), &cat, &research);
        assert_eq!(p.quant, "Q4_K_M", "{profile}: {}", p.model_id);
    }
}

/// The first-launch default ignores what other apps hold right now.
#[test]
fn default_model_ignores_a_busy_machine() {
    let cat = Catalog::embedded();
    let mut hw = sim("mac-24gb");
    let installed = HashSet::new();
    let pick_default = |hw: &HardwareSnapshot| {
        let ctx = PickContext {
            hardware: hw,
            catalog: &cat,
            installed: &installed,
            feedback: None,
            speeds: None,
            allow_download: true,
            curated_only: true,
            controls: None,
        };
        default_model(&ctx).unwrap()
    };
    let calm = pick_default(&hw);
    hw.available_memory_bytes = 1_000_000_000;
    let busy = pick_default(&hw);
    assert_eq!((calm.model_id, calm.quant), (busy.model_id, busy.quant));
}

/// A catalog built in code (or parsed without `Catalog::from_json`) is not
/// validated: a NaN quality must not win the sort or reach the score.
#[test]
fn nan_quality_is_never_picked() {
    let mut cat = Catalog::embedded();
    for m in cat.models.iter_mut().filter(|m| m.id == "qwen3.5-2b" || m.id == "gemma-4-e2b") {
        m.quality.general = f32::NAN;
    }
    for profile in ["mac-8gb", "mac-16gb", "mac-64gb", "pc-cpu-16gb"] {
        let p = run(&sim(profile), &cat, &cls(TaskKind::Chat));
        assert!(p.score.total.is_finite() && p.score.total > 0.0, "{profile}: {} {:?}", p.model_id, p.score);
        assert!(!["qwen3.5-2b", "gemma-4-e2b"].contains(&p.model_id.as_str()), "{profile}: {}", p.model_id);
        assert!(p.alternatives.iter().all(|c| c.score.total.is_finite()), "{profile}: {:?}", p.alternatives);
    }
}
