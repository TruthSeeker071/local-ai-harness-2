//! Phase 1 acceptance (docs/ARCHITECTURE.md, rules 1-9): the REAL embedded
//! catalog on simulated hardware profiles, plugged in, nominal thermal,
//! downloads allowed, curated models only, nothing installed.
//!
//! Print the pick table with:
//! cargo test -p harness-core --test phase1_acceptance -- --nocapture

use harness_core::agents::{TeamMode, plan_team};
use harness_core::catalog::{Capability, Catalog, ModelEntry};
use harness_core::hardware::{self, HardwareSnapshot, PowerSource, ThermalState};
use harness_core::memory::{self, FitVerdict, MIN_CONTEXT};
use harness_core::picker::{
    self, Attachment, AttachmentKind, Classification, Pick, PickContext, UserRequest,
};
use harness_core::task::TaskKind;
use std::collections::HashSet;

/// Mac tiers in increasing memory order (rule 7 walks this list).
const MAC_TIERS: [&str; 7] = ["mac-8gb", "mac-16gb", "mac-24gb", "mac-32gb", "mac-48gb", "mac-64gb", "mac-128gb"];

/// Every simulated profile (macs first, then PCs) for the table and rule 1.
fn all_profiles() -> Vec<&'static str> {
    hardware::profile_names().to_vec()
}

struct Case {
    label: &'static str,
    task: TaskKind,
    req: UserRequest,
}

fn cases() -> Vec<Case> {
    let attach = |name: &str, kind: AttachmentKind, bytes: u64, text_chars: Option<u64>| Attachment {
        name: name.into(),
        kind,
        bytes,
        text_chars,
    };
    vec![
        Case {
            label: "chat",
            task: TaskKind::Chat,
            req: UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() },
        },
        Case {
            label: "code",
            task: TaskKind::Code,
            req: UserRequest {
                text: "Why does this crash, and how do I fix it?\n```python\ndef average(xs):\n    return sum(xs) / len(xs)\n\nprint(average([]))\n```"
                    .into(),
                ..Default::default()
            },
        },
        Case {
            label: "vision",
            task: TaskKind::Vision,
            req: UserRequest {
                text: "What is in this picture?".into(),
                attachments: vec![attach("photo.jpg", AttachmentKind::Image, 850_000, None)],
                history_tokens: 0,
            },
        },
        Case {
            label: "long doc",
            task: TaskKind::LongDocument,
            req: UserRequest {
                text: "Summarize this report and list its main recommendations.".into(),
                // 80k tokens at the classifier's 4 characters per token.
                attachments: vec![attach("report.txt", AttachmentKind::Text, 320_000, Some(320_000))],
                history_tokens: 0,
            },
        },
        Case {
            label: "reasoning",
            task: TaskKind::Reasoning,
            req: UserRequest {
                text: "A train leaves at 3pm at 60 mph. A second train leaves the same station at 4pm at 80 mph on the same track. At what time does the second train catch up? Solve it step by step."
                    .into(),
                ..Default::default()
            },
        },
        Case {
            label: "research",
            task: TaskKind::Research,
            req: UserRequest {
                text: "Research and compare React, Vue and Svelte using web sources: performance, ecosystem and learning curve. Cite sources."
                    .into(),
                ..Default::default()
            },
        },
    ]
}

fn sim(profile: &str) -> HardwareSnapshot {
    hardware::simulate(profile).unwrap_or_else(|| panic!("unknown profile {profile}"))
}

fn pick_on(hw: &HardwareSnapshot, cat: &Catalog, cls: &Classification) -> Pick {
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
    picker::pick(cls, &ctx).unwrap_or_else(|e| panic!("{:?} on {:?}: no pick: {e:?}", cls.task, hw.simulated))
}

struct Row {
    profile: &'static str,
    label: &'static str,
    task: TaskKind,
    cls: Classification,
    pick: Pick,
}

fn grid(profiles: &[&'static str]) -> Vec<Row> {
    let cat = Catalog::embedded();
    let mut rows = Vec::new();
    for &p in profiles {
        let hw = sim(p);
        for c in cases() {
            let cls = picker::classify_rules(&c.req);
            let pick = pick_on(&hw, &cat, &cls);
            rows.push(Row { profile: p, label: c.label, task: c.task, cls, pick });
        }
    }
    rows
}

fn entry<'a>(cat: &'a Catalog, id: &str) -> &'a ModelEntry {
    cat.get(id).unwrap_or_else(|| panic!("catalog has no {id}"))
}

/// Bytes of weights the pick loads (projector included when used).
fn pick_weights(cat: &Catalog, p: &Pick) -> u64 {
    let m = entry(cat, &p.model_id);
    let f = m.file(&p.quant).unwrap_or_else(|| panic!("{} has no {}", p.model_id, p.quant));
    memory::weights_bytes(m, f, p.with_mmproj)
}

#[test]
fn acceptance_table() {
    let cat = Catalog::embedded();
    let rows = grid(&all_profiles());
    println!();
    println!("Phase 1 picks: catalog {} (plugged in, nominal, download allowed, curated only)", cat.updated);
    println!(
        "{:<13} {:<10} {:<17} {:<7} {:>8} {:<12} {:>7} {:>6}",
        "profile", "task", "model", "quant", "context", "fit", "tok/s", "score"
    );
    for r in &rows {
        let p = &r.pick;
        let tps = p.est_tokens_per_sec.map(|t| format!("{t:.1}")).unwrap_or_else(|| "?".into());
        let fit = format!("{:?}", p.fit).to_lowercase();
        let model = if p.with_mmproj { format!("{}+mmproj", p.model_id) } else { p.model_id.clone() };
        println!(
            "{:<13} {:<10} {:<17} {:<7} {:>8} {:<12} {:>7} {:>6.3}",
            r.profile, r.label, model, p.quant, p.context_tokens, fit, tps, p.score.total
        );
    }
    println!();
    println!("Research team plans:");
    for r in rows.iter().filter(|r| r.task == TaskKind::Research) {
        let hw = sim(r.profile);
        let plan = plan_team(&r.cls, &r.pick, &hw, &cat);
        println!(
            "{:<13} {:?} helpers_parallel={} helper_model={} lead_ctx={} ctx_per_helper={} slots={}",
            r.profile,
            plan.mode,
            plan.helpers_parallel,
            plan.helper_model_id.as_deref().unwrap_or("(shares lead)"),
            plan.lead_ctx,
            plan.ctx_per_helper,
            plan.engine_slots
        );
    }
}

/// The rule classifier puts every acceptance request in the intended task.
#[test]
fn requests_classify_as_intended() {
    for c in cases() {
        let cls = picker::classify_rules(&c.req);
        assert_eq!(cls.task, c.task, "{}: classified as {:?} ({:?})", c.label, cls.task, cls.signals);
    }
}

/// Rule 1: every pick fits and has at least MIN_CONTEXT, rechecked with memory.rs.
#[test]
fn rule_1_every_pick_fits() {
    let cat = Catalog::embedded();
    for r in grid(&all_profiles()) {
        let p = &r.pick;
        let hw = sim(r.profile);
        let m = entry(&cat, &p.model_id);
        let f = m.file(&p.quant).unwrap();
        assert!(p.fit.fits(), "{} {}: {} reported NoFit", r.profile, r.label, p.model_id);
        assert!(p.context_tokens >= MIN_CONTEXT, "{} {}: context {}", r.profile, r.label, p.context_tokens);
        let again = memory::fit_model(&hw, m, f, p.with_mmproj, p.context_tokens, 1);
        assert!(
            again.verdict.fits(),
            "{} {}: {} {} at ctx {} does not fit: {}",
            r.profile, r.label, p.model_id, p.quant, p.context_tokens, again.reason
        );
    }
}

/// Rule 2: mac-8gb chat picks a model of about 4B params at most, never qwen3.5-9b.
#[test]
fn rule_2_mac_8gb_chat_is_small() {
    let cat = Catalog::embedded();
    let p = pick_on(&sim("mac-8gb"), &cat, &picker::classify_rules(&cases()[0].req));
    let m = entry(&cat, &p.model_id);
    assert_ne!(p.model_id, "qwen3.5-9b");
    // gemma-4-e2b stores 4.65 B total params (2.3 B effective), the plan's "~4B class".
    assert!(m.params_b <= 5.0, "mac-8gb chat picked {} ({} B params)", p.model_id, m.params_b);
}

/// Rule 3: mac-16gb chat picks qwen3.5-9b.
#[test]
fn rule_3_mac_16gb_chat_is_qwen35_9b() {
    let cat = Catalog::embedded();
    let p = pick_on(&sim("mac-16gb"), &cat, &picker::classify_rules(&cases()[0].req));
    assert_eq!(p.model_id, "qwen3.5-9b");
}

/// Rule 4: mac-24gb code picks qwen3.6-27b (tight) or the best coding model that
/// fits; chat picks a comfortable model.
#[test]
fn rule_4_mac_24gb_code_and_chat() {
    let cat = Catalog::embedded();
    let hw = sim("mac-24gb");
    let code = pick_on(&hw, &cat, &picker::classify_rules(&cases()[1].req));
    if code.model_id != "qwen3.6-27b" {
        // Best coding model with any file that fits at MIN_CONTEXT.
        let best = cat
            .curated()
            .filter(|m| {
                m.files.iter().any(|f| memory::fit_model(&hw, m, f, false, MIN_CONTEXT, 1).verdict.fits())
            })
            .map(|m| m.quality.coding)
            .fold(0.0f32, f32::max);
        let got = entry(&cat, &code.model_id).quality.coding;
        assert!(got >= best, "mac-24gb code picked {} (coding {got}) but {best} fits", code.model_id);
    }
    let chat = pick_on(&hw, &cat, &picker::classify_rules(&cases()[0].req));
    assert_eq!(chat.fit, FitVerdict::Comfortable, "mac-24gb chat picked {} {:?}", chat.model_id, chat.fit);
}

/// Rule 5: mac-32gb chat picks qwen3.6-35b-a3b, code picks qwen3.6-27b.
#[test]
fn rule_5_mac_32gb_chat_and_code() {
    let cat = Catalog::embedded();
    let hw = sim("mac-32gb");
    let chat = pick_on(&hw, &cat, &picker::classify_rules(&cases()[0].req));
    let code = pick_on(&hw, &cat, &picker::classify_rules(&cases()[1].req));
    assert_eq!(chat.model_id, "qwen3.6-35b-a3b");
    assert_eq!(code.model_id, "qwen3.6-27b");
}

/// Rule 6: an attached image picks a model with a vision projector on every tier.
#[test]
fn rule_6_image_picks_a_vision_model_everywhere() {
    let cat = Catalog::embedded();
    for r in grid(&all_profiles()).iter().filter(|r| r.task == TaskKind::Vision) {
        let m = entry(&cat, &r.pick.model_id);
        assert!(r.cls.needs_vision, "{}: image request not flagged needs_vision", r.profile);
        assert!(
            r.pick.with_mmproj && m.mmproj.is_some() && m.has(Capability::Vision),
            "{}: vision picked {} (mmproj {})",
            r.profile,
            r.pick.model_id,
            r.pick.with_mmproj
        );
    }
}

/// Compares every pair of rungs (smaller memory first) for every task. Pairs
/// where the bigger machine has a slower chip are only reported, not failed,
/// when `skip_slower` is set. Returns the failures.
fn ladder_failures(cat: &Catalog, name: &str, ladder: &[(&str, HardwareSnapshot)], skip_slower: bool) -> Vec<String> {
    let mut failures = Vec::new();
    for c in cases() {
        let cls = picker::classify_rules(&c.req);
        let picks: Vec<(String, f32)> = ladder
            .iter()
            .map(|(_, hw)| {
                let p = pick_on(hw, cat, &cls);
                let q = entry(cat, &p.model_id).quality_for(c.task);
                (p.model_id, q)
            })
            .collect();
        for i in 0..ladder.len() {
            for j in i + 1..ladder.len() {
                let (small, big) = (&ladder[i], &ladder[j]);
                if big.1.total_memory_bytes <= small.1.total_memory_bytes || picks[j].1 >= picks[i].1 {
                    continue;
                }
                let msg = format!(
                    "{name}: {} {} picked {} ({}) below {}'s {} ({})",
                    c.label, big.0, picks[j].0, picks[j].1, small.0, picks[i].0, picks[i].1
                );
                if skip_slower && big.1.memory_bandwidth_gbps < small.1.memory_bandwidth_gbps {
                    println!("rule 7 note (bigger Mac has a slower chip, not a memory effect): {msg}");
                } else {
                    failures.push(msg);
                }
            }
        }
    }
    failures
}

/// Rule 7: more memory never gives a lower-quality pick for the same task.
///
/// (a) Along the simulated Mac tiers, every pair where the bigger Mac's chip is
/// not slower. The plan's mac-48gb is an M4 Pro (273 GB/s), slower than
/// mac-32gb's M2 Max (400 GB/s): there the dense 27B/31B models drop to about
/// 8-9 tok/s and the picker prefers qwen3.6-35b-a3b for vision and long
/// documents. That is a chip-speed effect, printed as a note.
/// (b) Memory alone: the whole Mac ladder re-run at each tier's bandwidth, so
/// only memory changes between rungs. This must hold with no exceptions.
#[test]
fn rule_7_more_memory_never_lowers_quality() {
    let cat = Catalog::embedded();
    let tiers: Vec<(&str, HardwareSnapshot)> = MAC_TIERS.iter().map(|p| (*p, sim(p))).collect();
    let mut failures = ladder_failures(&cat, "profiles", &tiers, true);
    let mut bandwidths: Vec<f32> = tiers.iter().filter_map(|(_, h)| h.memory_bandwidth_gbps).collect();
    bandwidths.sort_by(f32::total_cmp);
    bandwidths.dedup();
    for bw in bandwidths {
        let ladder: Vec<(&str, HardwareSnapshot)> = tiers
            .iter()
            .map(|(p, h)| {
                let mut h = h.clone();
                h.memory_bandwidth_gbps = Some(bw);
                (*p, h)
            })
            .collect();
        failures.extend(ladder_failures(&cat, &format!("all at {bw} GB/s"), &ladder, false));
    }
    assert!(failures.is_empty(), "rule 7 failures:\n{}", failures.join("\n"));
}

/// Rule 8: on battery or thermal Fair and above, the pick is never larger than
/// the plugged-in, nominal pick.
#[test]
fn rule_8_battery_and_heat_never_pick_larger() {
    let cat = Catalog::embedded();
    let conditions: [(&str, PowerSource, Option<u8>, ThermalState); 6] = [
        ("battery 50%", PowerSource::Battery, Some(50), ThermalState::Nominal),
        ("battery 15%", PowerSource::Battery, Some(15), ThermalState::Nominal),
        ("fair", PowerSource::Ac, None, ThermalState::Fair),
        ("serious", PowerSource::Ac, None, ThermalState::Serious),
        ("critical", PowerSource::Ac, None, ThermalState::Critical),
        ("battery 50% + fair", PowerSource::Battery, Some(50), ThermalState::Fair),
    ];
    for profile in MAC_TIERS {
        let base = sim(profile);
        for c in cases() {
            let cls = picker::classify_rules(&c.req);
            let cool = pick_on(&base, &cat, &cls);
            let cool_w = pick_weights(&cat, &cool);
            for (name, power, pct, thermal) in &conditions {
                let mut hw = base.clone();
                hw.power = *power;
                hw.battery_percent = *pct;
                hw.thermal = *thermal;
                let p = pick_on(&hw, &cat, &cls);
                let w = pick_weights(&cat, &p);
                assert!(
                    w <= cool_w,
                    "{profile} {} {name}: {} {} ({w} B) is larger than plugged-in {} {} ({cool_w} B)",
                    c.label,
                    p.model_id,
                    p.quant,
                    cool.model_id,
                    cool.quant
                );
                assert!(p.fit.fits() && p.context_tokens >= MIN_CONTEXT);
            }
        }
    }
}

/// Rule 9: research on mac-16gb runs helpers one at a time; mac-64gb runs at
/// least 3 at once.
#[test]
fn rule_9_research_helpers() {
    let cat = Catalog::embedded();
    let req = &cases()[5].req;
    let cls = picker::classify_rules(req);
    assert!(cls.splittable, "research request is not splittable: {:?}", cls.signals);

    let hw16 = sim("mac-16gb");
    let plan16 = plan_team(&cls, &pick_on(&hw16, &cat, &cls), &hw16, &cat);
    assert_eq!(plan16.mode, TeamMode::Team, "mac-16gb research: {:?}", plan16.reasons);
    assert_eq!(plan16.helpers_parallel, 1, "mac-16gb research: {:?}", plan16);

    let hw64 = sim("mac-64gb");
    let plan64 = plan_team(&cls, &pick_on(&hw64, &cat, &cls), &hw64, &cat);
    assert_eq!(plan64.mode, TeamMode::Team, "mac-64gb research: {:?}", plan64.reasons);
    assert!(plan64.helpers_parallel >= 3, "mac-64gb research: {:?}", plan64);
}
