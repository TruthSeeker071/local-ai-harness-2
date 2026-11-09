//! The picker under the user's controls: default controls score exactly like
//! version 1, priorities change picks, pins and blocks, the user's task rules
//! run before the built-in ones, and the scoreboard explains every factor.
//! Real embedded catalog, simulated Macs, nothing installed, downloads allowed.

use harness_core::catalog::Catalog;
use harness_core::controls::{Controls, Priorities, TaskRule};
use harness_core::hardware::{self, HardwareSnapshot, PowerSource};
use harness_core::picker::rules::classify_with_user_rules;
use harness_core::picker::{self, classify_rules, Classification, ClassifierSource, PickContext, PickError, UserRequest};
use harness_core::task::TaskKind;
use std::collections::HashSet;

fn sim(profile: &str) -> HardwareSnapshot {
    hardware::simulate(profile).unwrap()
}

fn chat() -> Classification {
    classify_rules(&UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() })
}

fn code() -> Classification {
    classify_rules(&UserRequest {
        text: "Why does this crash?\n```python\nprint(1/0)\n```".into(),
        ..Default::default()
    })
}

fn pick_with(hw: &HardwareSnapshot, cls: &Classification, controls: Option<&Controls>) -> Result<(picker::Pick, harness_core::trace::Scoreboard), PickError> {
    let cat = Catalog::embedded();
    let installed = HashSet::new();
    let ctx = PickContext {
        hardware: hw,
        catalog: &cat,
        installed: &installed,
        feedback: None,
        speeds: None,
        allow_download: true,
        curated_only: true,
        controls,
    };
    picker::pick_scored(cls, &ctx)
}

fn weights_gb(id: &str) -> f64 {
    let cat = Catalog::embedded();
    cat.get(id).unwrap().default_file().size_bytes as f64 / 1e9
}

#[test]
fn default_controls_score_exactly_like_version_1() {
    let defaults = Controls::default();
    for profile in hardware::profile_names() {
        let hw = sim(profile);
        for cls in [chat(), code()] {
            let (a, _) = pick_with(&hw, &cls, None).unwrap();
            let (b, _) = pick_with(&hw, &cls, Some(&defaults)).unwrap();
            assert_eq!(a, b, "{profile} {:?}", cls.task);
        }
        let mut battery = hw.clone();
        battery.power = PowerSource::Battery;
        battery.battery_percent = Some(15);
        let (a, _) = pick_with(&battery, &chat(), None).unwrap();
        let (b, _) = pick_with(&battery, &chat(), Some(&defaults)).unwrap();
        assert_eq!(a, b, "{profile} on battery");
    }
}

#[test]
fn speed_and_headroom_priorities_pick_smaller_models() {
    let hw = sim("mac-16gb");
    let (base, _) = pick_with(&hw, &chat(), None).unwrap();
    assert_eq!(base.model_id, "qwen3.5-9b");

    let fast = Controls { priorities: Priorities { quality: 0.3, speed: 2.0, ..Default::default() }, ..Default::default() };
    let (p, board) = pick_with(&hw, &chat(), Some(&fast)).unwrap();
    assert_ne!(p.model_id, base.model_id);
    assert!(weights_gb(&p.model_id) < weights_gb(&base.model_id), "{}", p.model_id);
    let row = &board.rows[0];
    assert!(row.chosen && row.model_id == p.model_id);
    let w = |key: &str| row.factors.iter().find(|f| f.key == key).unwrap().weight;
    assert_eq!((w("quality"), w("speed"), w("conditions"), w("headroom")), (0.3, 2.0, 1.0, 0.0));

    let roomy = Controls { priorities: Priorities { headroom: 2.0, ..Default::default() }, ..Default::default() };
    let (p, board) = pick_with(&hw, &chat(), Some(&roomy)).unwrap();
    assert!(weights_gb(&p.model_id) < weights_gb(&base.model_id), "{}", p.model_id);
    let head = board.rows[0].factors.iter().find(|f| f.key == "headroom").unwrap();
    assert!(head.value > 0.0 && head.value <= 1.0 && head.weight == 2.0 && head.explain.contains("free for other apps"));

    // Quality first: never a weaker model than the default.
    let strong = Controls { priorities: Priorities { quality: 2.0, speed: 0.0, ..Default::default() }, ..Default::default() };
    let (p, _) = pick_with(&sim("mac-32gb"), &chat(), Some(&strong)).unwrap();
    let (d, _) = pick_with(&sim("mac-32gb"), &chat(), None).unwrap();
    assert!(p.score.quality >= d.score.quality, "{} vs {}", p.model_id, d.model_id);
}

#[test]
fn battery_priority_zero_ignores_battery_and_heat() {
    let mut hw = sim("mac-16gb");
    hw.power = PowerSource::Battery;
    hw.battery_percent = Some(10);
    let ignore = Controls { priorities: Priorities { battery: 0.0, ..Default::default() }, ..Default::default() };
    let (p, board) = pick_with(&hw, &chat(), Some(&ignore)).unwrap();
    let (plugged, _) = pick_with(&sim("mac-16gb"), &chat(), None).unwrap();
    assert_eq!(p.model_id, plugged.model_id);
    let cond = board.rows[0].factors.iter().find(|f| f.key == "conditions").unwrap();
    assert!(cond.explain.contains("not matter"), "{}", cond.explain);
}

#[test]
fn pins_are_used_when_they_fit_and_explained_when_not() {
    let mut c = Controls::default();
    c.models.pinned.insert(TaskKind::Chat, "qwen3.5-2b".into());
    let (p, board) = pick_with(&sim("mac-16gb"), &chat(), Some(&c)).unwrap();
    assert_eq!(p.model_id, "qwen3.5-2b");
    assert!(p.reasons.iter().any(|r| r.starts_with("Your pin for chat")), "{:?}", p.reasons);
    assert!(board.notes.iter().any(|n| n == "Your pin for chat: Qwen 3.5 2B."), "{:?}", board.notes);
    assert!(board.rows[0].chosen && board.rows[0].model_id == "qwen3.5-2b");
    // The pin is per task: code is still picked automatically.
    let (p, _) = pick_with(&sim("mac-16gb"), &code(), Some(&c)).unwrap();
    assert_ne!(p.model_id, "qwen3.5-2b");

    // A pin that does not fit: auto-pick, with a note saying why.
    let mut c = Controls::default();
    c.models.pinned.insert(TaskKind::Chat, "qwen3.6-27b".into());
    let (p, board) = pick_with(&sim("mac-8gb"), &chat(), Some(&c)).unwrap();
    assert_ne!(p.model_id, "qwen3.6-27b");
    assert!(
        board.notes.iter().any(|n| n.contains("was not used because it does not fit in memory") && n.contains("chose automatically")),
        "{:?}",
        board.notes
    );
}

#[test]
fn blocked_models_are_rejected_and_blocking_everything_says_so() {
    let mut c = Controls::default();
    c.models.blocked.push("qwen3.5-9b".into());
    let (p, board) = pick_with(&sim("mac-16gb"), &chat(), Some(&c)).unwrap();
    assert_ne!(p.model_id, "qwen3.5-9b");
    let row = board.rows.iter().find(|r| r.model_id == "qwen3.5-9b").unwrap();
    assert_eq!(row.rejected.as_deref(), Some("blocked by you"));
    assert_eq!(row.total, 0.0);
    assert!(!p.alternatives.iter().any(|a| a.model_id == "qwen3.5-9b" && a.rejected.is_none()));
    assert!(board.notes.iter().any(|n| n.contains("you blocked") && n.contains("Qwen 3.5 9B")));

    let all: Vec<String> = Catalog::embedded().models.iter().map(|m| m.id.clone()).collect();
    let c = Controls { models: harness_core::controls::ModelPrefs { blocked: all, ..Default::default() }, ..Default::default() };
    match pick_with(&sim("mac-16gb"), &chat(), Some(&c)) {
        Err(PickError::NothingFits(why)) => assert!(why.contains("blocked by you"), "{why}"),
        other => panic!("expected an error, got {other:?}"),
    }
}

#[test]
fn user_rules_run_before_the_built_in_rules() {
    let rule = TaskRule {
        id: "inv".into(),
        enabled: true,
        when_contains: vec!["Invoice".into(), "receipt".into()],
        treat_as: TaskKind::Research,
        splittable: true,
        note: "Bookkeeping questions".into(),
    };
    let c = Controls { rules: vec![rule.clone()], ..Default::default() };
    let req = UserRequest { text: "hi, where is my invoice from March?".into(), ..Default::default() };
    assert_eq!(classify_rules(&req).task, TaskKind::Chat);
    let cls = classify_with_user_rules(&req, Some(&c));
    assert_eq!(cls.task, TaskKind::Research);
    assert_eq!(cls.confidence, 1.0);
    assert_eq!(cls.source, ClassifierSource::Rules);
    assert!(cls.splittable && cls.needs_tools);
    assert_eq!(cls.signals[0], "your rule: \"Bookkeeping questions\" (the message mentions 'Invoice')");
    assert!(cls.context_tokens_needed > classify_rules(&req).context_tokens_needed);

    // Disabled or not matching: the built-in rules decide.
    let off = Controls { rules: vec![TaskRule { enabled: false, ..rule.clone() }], ..Default::default() };
    assert_eq!(classify_with_user_rules(&req, Some(&off)), classify_rules(&req));
    let other = UserRequest { text: "hello there".into(), ..Default::default() };
    assert_eq!(classify_with_user_rules(&other, Some(&c)), classify_rules(&other));

    // The async classifier skips the router when a rule matched.
    let cls = futures_lite_block_on(picker::classify_with(&req, None, 0.6, Some(&c)));
    assert_eq!(cls.task, TaskKind::Research);
}

fn futures_lite_block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f)
}

#[test]
fn the_scoreboard_lists_every_candidate_with_plain_factors() {
    let (p, board) = pick_with(&sim("mac-16gb"), &code(), Some(&Controls::default())).unwrap();
    let curated = Catalog::embedded().models.iter().filter(|m| m.curated && !m.files.is_empty()).count();
    assert_eq!(board.rows.len(), curated);
    assert_eq!(board.task, Some(TaskKind::Code));
    assert_eq!(board.rows.iter().filter(|r| r.chosen).count(), 1);
    assert_eq!(board.rows[0].model_id, p.model_id);
    assert!((board.rows[0].total - p.score.total).abs() < 1e-6);
    // Best first, rejected last.
    let first_rejected = board.rows.iter().position(|r| r.rejected.is_some()).unwrap_or(board.rows.len());
    assert!(board.rows[first_rejected..].iter().all(|r| r.rejected.is_some() && r.total == 0.0));
    assert!(board.rows[..first_rejected].windows(2).all(|w| w[0].total >= w[1].total || w[0].chosen));
    for row in &board.rows {
        let keys: Vec<&str> = row.factors.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["quality", "fit", "speed", "feedback", "installed", "conditions", "headroom"]);
        for f in &row.factors {
            assert!(!f.label.is_empty() && f.explain.ends_with('.') && !f.explain.contains('\u{2014}'), "{}: {}", row.model_id, f.explain);
        }
    }
    let q = &board.rows[0].factors[0];
    assert!(q.explain.starts_with("Scores ") && q.explain.contains("for coding"), "{}", q.explain);
}
