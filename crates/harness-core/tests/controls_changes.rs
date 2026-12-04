//! Version 2 controls: validation in plain words, the change log's wording,
//! undo, reset by section, export/import round trip, corrupt files moved aside
//! and atomic saves.

use harness_core::controls::{
    knobs, AnswerFormat, Assistant, Controls, Dial, DialSetting, Example, KnobKind, MemoryNote, TaskRule, ToolPolicy,
};
use harness_core::engine::sampling::{SamplingParams, ThinkingMode};
use harness_core::task::TaskKind;
use std::path::PathBuf;

const NOW: &str = "2026-11-06T12:00:00Z";

fn tutor() -> Assistant {
    Assistant {
        id: "tutor".into(),
        name: "Friendly tutor".into(),
        icon: "cap".into(),
        instructions: "You are a patient tutor. Explain with small steps.".into(),
        examples: vec![Example { user: "What is 2+2?".into(), assistant: "Let's count: 2, then 2 more makes 4.".into() }],
        format: AnswerFormat::StepByStep,
        sampling: SamplingParams::default(),
        dials: vec![],
        model: None,
        use_memory: true,
    }
}

fn note(id: &str, text: &str) -> MemoryNote {
    MemoryNote { id: id.into(), text: text.into(), enabled: true }
}

fn dial(id: &str, file: &str) -> Dial {
    Dial {
        id: id.into(),
        name: "Cheerful".into(),
        description: "+ more cheerful, - more gloomy".into(),
        positive: vec!["What a lovely day!".into()],
        negative: vec!["Everything is grey.".into()],
        model_id: "qwen3.5-2b".into(),
        file: PathBuf::from(file),
        layer_start: 6,
        layer_end: 18,
        recommended_strength: 1.0,
        created: NOW.into(),
    }
}

#[test]
fn defaults_are_valid_and_match_version_1() {
    let c = Controls::default();
    c.validate().expect("defaults are valid");
    assert_eq!(c.priorities.quality, 1.0);
    assert_eq!(c.priorities.headroom, 0.0, "headroom off by default keeps version 1's picks");
    assert!(c.tools.ask_before_web_after_reading, "web-after-reading safety is on by default");
    assert!(c.xray_words);
}

#[test]
fn every_knob_explains_itself_and_has_a_matching_range() {
    let ks = knobs();
    for path in [
        "priorities.quality",
        "priorities.speed",
        "priorities.battery",
        "priorities.headroom",
        "generation.temperature",
        "generation.top_p",
        "generation.top_k",
        "generation.min_p",
        "generation.repeat_penalty",
        "generation.presence_penalty",
        "generation.max_tokens",
        "generation.thinking",
        "generation.seed",
        "team.mode",
        "team.max_helpers",
        "tools.ask_before_web_after_reading",
        "xray_words",
    ] {
        let k = ks.iter().find(|k| k.path == path).unwrap_or_else(|| panic!("no knob for {path}"));
        assert!(k.explain.ends_with('.') && k.effect.ends_with('.'), "{path}: full sentences");
        assert!(!k.technical.is_empty(), "{path}: technical name for the glossary");
        if k.kind == KnobKind::Choice {
            assert!(k.choices.len() >= 2, "{path}");
        }
        if matches!(k.kind, KnobKind::Slider | KnobKind::Number) {
            assert!(k.min.is_some() && k.max.is_some(), "{path}");
        }
    }
    assert_eq!(ks.iter().find(|k| k.path == "generation.temperature").unwrap().label, "Creativity");
}

#[test]
fn validation_lists_every_problem_in_plain_words() {
    let mut c = Controls::default();
    c.priorities.speed = 3.0;
    c.generation.temperature = Some(2.5);
    c.generation.top_p = Some(1.5);
    c.generation.top_k = Some(5000);
    c.generation.max_tokens = Some(8);
    c.generation.repeat_penalty = Some(0.1);
    c.rules.push(TaskRule {
        id: "r1".into(),
        enabled: true,
        when_contains: vec!["  ".into()],
        treat_as: TaskKind::Code,
        splittable: false,
        note: String::new(),
    });
    c.models.pinned.insert(TaskKind::Chat, "Not A Model!".into());
    c.models.blocked.push("../etc".into());
    let mut a = tutor();
    a.name = " ".into();
    a.instructions = "x".repeat(8001);
    a.dials.push(DialSetting { dial_id: "d".into(), strength: 5.0 });
    c.assistants.push(a.clone());
    c.assistants.push(Assistant { name: "Second".into(), ..a });
    c.default_assistant = Some("ghost".into());
    c.dials.push(dial("cheer", "/etc/passwd"));
    c.dials.push(dial("cheer2", "dials/../../x.gguf"));
    c.memory.push(note("m.1", "x"));
    let err = c.validate().unwrap_err();
    let all = err.0.join("\n");
    for expect in [
        "Speed must be between 0 and 2 (it is 3)",
        "Creativity must be between 0 and 2 (it is 2.5)",
        "Focus must be between 0 and 1",
        "Word choices kept must be at most 1000",
        "Answer length limit must be between 16 and 32768",
        "Avoid repeating must be between 0.5 and 2",
        "needs at least one word",
        "is not a model id",
        "the blocked model \"../etc\"",
        "needs a name",
        "instructions of assistant",
        "brain dial strength must be between -4 and 4",
        "two assistants share the id \"tutor\"",
        "default assistant \"ghost\" does not exist",
        "outside the dials folder (/etc/passwd)",
        "outside the dials folder (dials/../../x.gguf)",
        "without dots or spaces",
    ] {
        assert!(all.contains(expect), "missing {expect:?} in:\n{all}");
    }
    assert!(!all.contains('\u{2014}'));
}

#[test]
fn too_many_assistants_is_refused() {
    let mut c = Controls::default();
    for i in 0..65 {
        c.assistants.push(Assistant { id: format!("a{i}"), name: format!("A{i}"), ..tutor() });
    }
    assert!(c.validate().unwrap_err().0.iter().any(|e| e.contains("at most 64 assistants")));
}

#[test]
fn apply_logs_each_leaf_in_plain_words() {
    let mut c = Controls::default();
    c.generation.temperature = Some(0.7);
    c.memory.push(note("veg", "I am vegetarian"));
    let mut next = c.clone();
    next.generation.temperature = Some(1.1);
    next.generation.top_k = Some(40);
    next.generation.thinking = ThinkingMode::Off;
    next.priorities.speed = 1.5;
    next.assistants.push(tutor());
    next.default_assistant = Some("tutor".into());
    next.memory[0].enabled = false;
    next.models.pinned.insert(TaskKind::Code, "qwen3.5-9b".into());
    next.models.blocked.push("gpt-oss-20b".into());
    next.tools.per_tool.insert("fetch_url".into(), ToolPolicy::Never);
    next.tools.ask_before_web_after_reading = false;
    next.team.max_helpers = Some(2);
    next.xray_words = false;

    let changes = c.apply(next.clone(), NOW).expect("valid");
    let whats: Vec<&str> = changes.iter().map(|ch| ch.what.as_str()).collect();
    for expect in [
        "Set Speed from 1 to 1.5",
        "Pinned qwen3.5-9b for coding",
        "Blocked gpt-oss-20b",
        "Set Creativity from 0.7 to 1.1",
        "Set Word choices kept to 40 (was automatic)",
        "Set Think first to Off (was Automatic)",
        "Turned off Ask before going online after reading your files",
        "Set Open a web page (fetch_url) to Never (was Standard (risky tools ask, others run))",
        "Set Most helpers at once to 2 (was automatic)",
        "Added assistant Friendly tutor",
        "Set the default assistant to Friendly tutor (was none (the plain assistant))",
        "Turned off memory note 'I am vegetarian'",
        "Turned off Word-by-word confidence",
    ] {
        assert!(whats.contains(&expect), "missing {expect:?} in {whats:#?}");
    }
    assert_eq!(changes.len(), 13, "{whats:#?}");
    assert!(changes.windows(2).all(|w| w[1].id == w[0].id + 1), "ids increase");
    assert_eq!(c.changes.len(), 13);
    assert_eq!(c.generation.temperature, Some(1.1));
    let temp = changes.iter().find(|ch| ch.path == "generation.temperature").unwrap();
    assert!(temp.before.as_f64().is_some() && temp.after.as_f64().is_some());

    // Nothing changed: nothing logged. The change log of `next` is never used.
    let mut again = c.clone();
    again.changes.clear();
    assert!(c.apply(again, NOW).unwrap().is_empty());
    assert_eq!(c.changes.len(), 13, "the log is kept, not replaced");
}

#[test]
fn assistant_edits_are_logged_per_field() {
    let mut c = Controls::default();
    c.apply(Controls { assistants: vec![tutor()], ..Controls::default() }, NOW).unwrap();
    let mut next = c.clone();
    let a = &mut next.assistants[0];
    a.name = "Kind tutor".into();
    a.sampling.temperature = Some(0.3);
    a.format = AnswerFormat::Bullets;
    a.use_memory = false;
    a.instructions.push_str(" Use simple words.");
    a.examples.push(Example { user: "Hi".into(), assistant: "Hello!".into() });
    let whats: Vec<String> = c.apply(next, NOW).unwrap().into_iter().map(|ch| ch.what).collect();
    for expect in [
        "Renamed assistant Friendly tutor to Kind tutor",
        "Set Creativity for assistant Kind tutor to 0.3 (was automatic)",
        "Set the answer format of assistant Kind tutor to Bullet points (was Step by step)",
        "Turned off memory notes for assistant Kind tutor",
        "Changed the instructions of assistant Kind tutor",
        "Changed the examples of assistant Kind tutor (now 2)",
    ] {
        assert!(whats.iter().any(|w| w == expect), "missing {expect:?} in {whats:#?}");
    }
    let mut gone = c.clone();
    gone.assistants.clear();
    let whats: Vec<String> = c.apply(gone, NOW).unwrap().into_iter().map(|ch| ch.what).collect();
    assert_eq!(whats, vec!["Removed assistant Kind tutor".to_string()]);
}

#[test]
fn invalid_apply_changes_nothing() {
    let mut c = Controls::default();
    let before = c.clone();
    let mut bad = c.clone();
    bad.generation.temperature = Some(9.0);
    assert!(c.apply(bad, NOW).is_err());
    assert_eq!(c, before);
}

#[test]
fn undo_restores_the_value_and_is_logged() {
    let mut c = Controls::default();
    let mut next = c.clone();
    next.generation.temperature = Some(1.4);
    next.memory.push(note("veg", "I am vegetarian"));
    next.models.blocked.push("qwen3.5-9b".into());
    let changes = c.apply(next, NOW).unwrap();
    let temp = changes.iter().find(|ch| ch.path == "generation.temperature").unwrap().id;
    let mem = changes.iter().find(|ch| ch.path == "memory.veg").unwrap().id;
    let block = changes.iter().find(|ch| ch.path == "models.blocked.qwen3.5-9b").unwrap().id;

    let undo = c.undo(temp, NOW).unwrap();
    assert_eq!(c.generation.temperature, None);
    assert_eq!(undo.what, "Undid: Set Creativity to 1.4 (was automatic)");
    assert!(c.changes.iter().find(|ch| ch.id == temp).unwrap().undone);
    assert!(c.undo(temp, NOW).is_err(), "cannot undo twice");

    c.undo(mem, NOW).unwrap();
    assert!(c.memory.is_empty());
    c.undo(block, NOW).unwrap();
    assert!(c.models.blocked.is_empty());

    // Undoing the undo brings the value back.
    c.undo(undo.id, NOW).unwrap();
    assert_eq!(c.generation.temperature, Some(1.4));
    assert!(c.undo(9999, NOW).is_err());
}

#[test]
fn undo_of_a_field_on_a_deleted_item_is_refused_plainly() {
    let mut c = Controls::default();
    c.apply(Controls { memory: vec![note("veg", "I am vegetarian")], ..Controls::default() }, NOW).unwrap();
    let mut off = c.clone();
    off.memory[0].enabled = false;
    let id = c.apply(off, NOW).unwrap()[0].id;
    let mut gone = c.clone();
    gone.memory.clear();
    c.apply(gone, NOW).unwrap();
    let err = c.undo(id, NOW).unwrap_err().to_string();
    assert!(err.contains("deleted"), "{err}");
}

#[test]
fn reset_by_section_logs_changes_and_keeps_the_log() {
    let mut c = Controls::default();
    let mut next = c.clone();
    next.priorities.quality = 2.0;
    next.generation.temperature = Some(1.2);
    next.assistants.push(tutor());
    next.default_assistant = Some("tutor".into());
    c.apply(next, NOW).unwrap();

    let r = c.reset("priorities", NOW).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].what, "Set Answer quality from 2 to 1");
    assert_eq!(c.generation.temperature, Some(1.2), "other sections untouched");

    let r = c.reset("assistants", NOW).unwrap();
    assert!(c.assistants.is_empty() && c.default_assistant.is_none());
    assert_eq!(r.len(), 2);

    let logged = c.changes.len();
    let r = c.reset("all", NOW).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(c.changes.len(), logged + 1, "all keeps the log");
    let mut plain = c.clone();
    plain.changes.clear();
    assert_eq!(plain, Controls::default());
    assert!(c.reset("everything", NOW).unwrap_err().to_string().contains("priorities"));
}

#[test]
fn reset_everything_is_one_change_with_one_undo() {
    let mut c = Controls::default();
    let mut next = c.clone();
    next.priorities.speed = 2.0;
    next.assistants.push(tutor());
    next.default_assistant = Some("tutor".into());
    next.memory.push(note("veg", "I am vegetarian"));
    next.dials.push(dial("cheer", "dials/cheer.gguf"));
    c.apply(next, NOW).unwrap();
    let mut before = c.clone();
    before.changes.clear();

    let r = c.reset("all", NOW).unwrap();
    assert_eq!(r.len(), 1, "one entry in the history, not one per section");
    assert!(r[0].what.starts_with("Reset everything to the defaults ("), "{}", r[0].what);
    assert!(c.memory.is_empty() && c.dials.is_empty() && c.assistants.is_empty());

    // One undo brings every section back, memory notes included.
    c.undo(r[0].id, NOW).unwrap();
    let mut after = c.clone();
    after.changes.clear();
    assert_eq!(after, before);
    assert!(c.changes.iter().any(|x| x.id == r[0].id && x.undone));

    // Nothing to reset: nothing logged.
    let mut fresh = Controls::default();
    assert!(fresh.reset("all", NOW).unwrap().is_empty());
    assert!(fresh.changes.is_empty());
}

#[test]
fn sizes_and_counts_are_limited_like_the_screens() {
    let mut c = Controls::default();
    c.memory.push(note("big", &"x".repeat(935_000)));
    for i in 0..3000 {
        c.rules.push(TaskRule {
            id: format!("r{i}"),
            enabled: true,
            when_contains: vec!["hello".repeat(21)],
            treat_as: TaskKind::Code,
            splittable: false,
            note: String::new(),
        });
    }
    let mut a = tutor();
    a.examples = (0..9).map(|_| harness_core::controls::Example { user: "q".into(), assistant: "a".into() }).collect();
    c.assistants.push(a);
    let errs = c.validate().unwrap_err().0;
    let all = errs.join(" | ");
    assert!(all.contains("the memory note \"big\" is too long (935000 characters, at most 400)"), "{all}");
    assert!(all.contains("there can be at most 200 rules (there are 3000)"), "{all}");
    assert!(all.contains("longer than 100 characters"), "{all}");
    assert!(all.contains("there can be at most 8 examples of assistant"), "{all}");
    let ok = Controls::default();
    assert!(Controls::import_json(&serde_json::to_string(&c).unwrap()).is_err(), "imports are checked too");
    assert!(ok.validate().is_ok());

    // Settings for one message: the same ranges.
    use harness_core::controls::{check_message_settings, DialSetting};
    let wild = harness_core::engine::sampling::SamplingParams { temperature: Some(f32::NAN), ..Default::default() };
    assert!(check_message_settings(Some(&wild), None, &[]).is_err());
    let strong = [DialSetting { dial_id: "cheer".into(), strength: 100.0 }];
    let err = check_message_settings(None, None, &strong).unwrap_err().0.join(" ");
    assert!(err.contains("brain dial strength must be between -4 and 4"), "{err}");
    assert!(check_message_settings(None, None, &[DialSetting { dial_id: "cheer".into(), strength: 1.5 }]).is_ok());
}

#[test]
fn export_and_import_round_trip_without_the_log() {
    let mut c = Controls::default();
    let mut next = c.clone();
    next.generation.top_p = Some(0.9);
    next.assistants.push(tutor());
    next.memory.push(note("veg", "I am vegetarian"));
    next.dials.push(dial("cheer", "dials/cheer.gguf"));
    next.rules.push(TaskRule {
        id: "inv".into(),
        enabled: true,
        when_contains: vec!["invoice".into()],
        treat_as: TaskKind::Reasoning,
        splittable: false,
        note: String::new(),
    });
    c.apply(next, NOW).unwrap();
    assert!(!c.changes.is_empty());

    let json = c.export_json();
    assert!(!json.contains("\"what\""), "no change log in an export");
    let back = Controls::import_json(&json).expect("imports");
    let mut expected = c.clone();
    expected.changes.clear();
    assert_eq!(back, expected);

    // Import never applies by itself, and is validated.
    assert!(Controls::import_json("not json").unwrap_err().0[0].contains("not a settings export"));
    let mut bad: serde_json::Value = serde_json::from_str(&json).unwrap();
    bad["generation"]["temperature"] = serde_json::json!(7.0);
    assert!(Controls::import_json(&bad.to_string()).is_err());
    let mut future: serde_json::Value = serde_json::from_str(&json).unwrap();
    future["schema_version"] = serde_json::json!(99);
    assert!(Controls::import_json(&future.to_string()).unwrap_err().0[0].contains("newer version"));
}

#[test]
fn load_save_and_corrupt_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("controls.json");
    assert_eq!(Controls::load(&path), Controls::default(), "missing file gives defaults");

    let mut c = Controls::default();
    let mut next = c.clone();
    next.generation.temperature = Some(0.4);
    c.apply(next, NOW).unwrap();
    c.save(&path).unwrap();
    assert_eq!(Controls::load(&path), c);
    let leftovers: Vec<_> = std::fs::read_dir(dir.path()).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
    assert_eq!(leftovers.len(), 1, "no temp files left: {leftovers:?}");

    // Invalid settings are never saved.
    let mut bad = c.clone();
    bad.priorities.quality = -1.0;
    assert!(bad.save(&path).is_err());
    assert_eq!(Controls::load(&path), c);

    // A corrupt file is moved aside and defaults are used.
    std::fs::write(&path, b"{ this is not json").unwrap();
    assert_eq!(Controls::load(&path), Controls::default());
    assert!(!path.exists());
    assert_eq!(std::fs::read(dir.path().join("controls.json.corrupt")).unwrap(), b"{ this is not json");

    // So is a file that parses but is invalid.
    let mut invalid = serde_json::to_value(&c).unwrap();
    invalid["priorities"]["speed"] = serde_json::json!(50.0);
    std::fs::write(&path, invalid.to_string()).unwrap();
    assert_eq!(Controls::load(&path), Controls::default());
    assert!(dir.path().join("controls.json.corrupt").exists());
}

#[test]
fn rules_match_words_case_insensitively_first_enabled_wins() {
    let rule = |id: &str, words: &[&str], task, enabled| TaskRule {
        id: id.into(),
        enabled,
        when_contains: words.iter().map(|w| w.to_string()).collect(),
        treat_as: task,
        splittable: false,
        note: String::new(),
    };
    let c = Controls {
        rules: vec![
            rule("off", &["Invoice"], TaskKind::Chat, false),
            rule("inv", &["invoice", "receipt"], TaskKind::Reasoning, true),
            rule("art", &["art"], TaskKind::Vision, true),
        ],
        ..Controls::default()
    };
    assert_eq!(c.matching_rule("Check my INVOICES please").map(|r| r.id.as_str()), Some("inv"));
    assert_eq!(c.matching_rule("start the car"), None);
    assert_eq!(c.matching_rule("modern art").map(|r| r.id.as_str()), Some("art"));
}

#[test]
fn the_plain_assistant_id_is_reserved() {
    let mut c = Controls::default();
    c.assistants.push(Assistant { id: harness_core::controls::PLAIN_ASSISTANT.into(), ..tutor() });
    let err = c.validate().unwrap_err().0.join("; ");
    assert!(err.contains("reserved"), "{err}");
}

#[test]
fn assistant_icons_are_short_lowercase_names() {
    use harness_core::controls::is_valid_icon;
    for ok in ["", "book", "light-bulb", "star2", "abcdefghijklmnopqrstuvwx"] {
        assert!(is_valid_icon(ok), "{ok}");
    }
    for bad in ["T", "Book", "a b", "\u{1F4DA}", "abcdefghijklmnopqrstuvwxy", "x_y"] {
        assert!(!is_valid_icon(bad), "{bad}");
    }
    let mut c = Controls::default();
    let mut a = tutor();
    a.icon = "\u{1F4DA}".into();
    c.assistants.push(a);
    assert!(c.validate().is_err(), "an emoji icon is rejected when saving");

    // An old settings file with an emoji icon still loads; the icon is cleared.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("controls.json");
    std::fs::write(&path, serde_json::to_string(&c).unwrap()).unwrap();
    let loaded = Controls::load(&path);
    assert_eq!(loaded.assistants.len(), 1, "old settings are kept, not moved aside");
    assert_eq!(loaded.assistants[0].icon, "");
    let imported = Controls::import_json(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(imported.assistants[0].icon, "");
}
