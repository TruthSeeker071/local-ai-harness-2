//! The prompt builder: labeled parts in order, memory and examples included,
//! trimming (earlier messages oldest first, then examples last first), files
//! cut with a note, and the token budget respected.

use harness_core::controls::{AnswerFormat, Assistant, Example, MemoryNote};
use harness_core::engine::sampling::SamplingParams;
use harness_core::engine::{Content, MsgRole};
use harness_core::harness::{FileInput, Turn};
use harness_core::prompt::{build, format_instruction, PromptInput, BASE_INSTRUCTIONS, FILES_NOTE};
use harness_core::trace::PromptPartKind as K;

fn tutor(examples: usize) -> Assistant {
    Assistant {
        id: "tutor".into(),
        name: "Friendly tutor".into(),
        icon: String::new(),
        instructions: "You are a patient tutor.".into(),
        examples: (0..examples)
            .map(|i| Example { user: format!("Question {i} {}", "word ".repeat(40)), assistant: format!("Answer {i} {}", "word ".repeat(40)) })
            .collect(),
        format: AnswerFormat::Bullets,
        sampling: SamplingParams::default(),
        dials: vec![],
        model: None,
        use_memory: true,
    }
}

fn notes() -> Vec<MemoryNote> {
    vec![
        MemoryNote { id: "veg".into(), text: "I am vegetarian".into(), enabled: true },
        MemoryNote { id: "cat".into(), text: "I have a cat called Miso".into(), enabled: false },
    ]
}

fn turns(n: usize) -> Vec<Turn> {
    (0..n)
        .map(|i| Turn {
            role: if i % 2 == 0 { MsgRole::User } else { MsgRole::Assistant },
            text: format!("turn {i} {}", "talk ".repeat(100)),
        })
        .collect()
}

fn text(c: &Content) -> &str {
    match c {
        Content::Text(t) => t,
        Content::Parts(_) => panic!("text only"),
    }
}

#[test]
fn format_instructions_exist_for_every_format_but_free() {
    assert_eq!(format_instruction(AnswerFormat::Free), None);
    for f in [AnswerFormat::Short, AnswerFormat::Bullets, AnswerFormat::StepByStep, AnswerFormat::Table] {
        assert!(format_instruction(f).is_some_and(|s| s.ends_with('.')));
    }
}

#[test]
fn everything_fits_in_order_with_labels() {
    let a = tutor(2);
    let memory = notes();
    let history = turns(2);
    let files = vec![FileInput { name: "notes.txt".into(), text: "buy milk".into() }];
    let built = build(&PromptInput {
        base: BASE_INSTRUCTIONS,
        assistant: Some(&a),
        memory: &memory,
        history: &history,
        files: &files,
        user_text: "What should I cook tonight?",
        context_tokens: 16_384,
        answer_room: 1_024,
    });
    let kinds: Vec<K> = built.xray.parts.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        vec![K::Base, K::Assistant, K::Format, K::Memory, K::Memory, K::Example, K::Example, K::Example, K::Example, K::History, K::History, K::File, K::User]
    );
    let labels: Vec<&str> = built.xray.parts.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels[1], "Assistant: Friendly tutor");
    assert_eq!(labels[2], "Answer format: Bullet points");
    assert_eq!(labels[5], "Example 1 (question)");
    assert_eq!(labels[9], "Earlier message 1 (you)");
    assert_eq!(labels[11], "File: notes.txt");
    assert_eq!(labels[12], "Your message");

    // The disabled note is shown but not sent.
    let cat = &built.xray.parts[4];
    assert!(!cat.included && cat.note.contains("Turned off"));
    // Messages: system, 2 example pairs, 2 history turns, the user turn.
    assert_eq!(built.messages.len(), 1 + 4 + 2 + 1);
    let system = text(&built.messages[0].content);
    assert!(system.starts_with(BASE_INSTRUCTIONS) && system.contains(FILES_NOTE));
    assert!(system.contains("You are a patient tutor."));
    assert!(system.contains("Note about the user: I am vegetarian"));
    assert!(!system.contains("Miso"));
    assert_eq!(built.messages[1].role, MsgRole::User);
    assert!(text(&built.messages[1].content).starts_with("Question 0"));
    assert_eq!(built.messages[2].role, MsgRole::Assistant);
    let last = text(&built.messages.last().unwrap().content);
    assert!(last.starts_with("File: notes.txt") && last.ends_with("What should I cook tonight?"), "{last}");

    // Every included part's text is in the messages, and the sizes add up.
    let all: String = built.messages.iter().map(|m| text(&m.content).to_string()).collect::<Vec<_>>().join("\n");
    for p in built.xray.parts.iter().filter(|p| p.included) {
        assert!(all.contains(&p.text), "{} missing", p.label);
    }
    let sum: u32 = built.xray.parts.iter().filter(|p| p.included).map(|p| p.tokens).sum();
    assert_eq!(built.xray.used_tokens, sum);
    assert_eq!(built.xray.context_tokens, 16_384);
    assert!(!built.xray.exact_tokens);
}

#[test]
fn history_goes_first_oldest_first_then_examples_last_first() {
    let a = tutor(3);
    let history = turns(10);
    let input = |context| PromptInput {
        base: BASE_INSTRUCTIONS,
        assistant: Some(&a),
        memory: &[],
        history: &history,
        files: &[],
        user_text: "hi",
        context_tokens: context,
        answer_room: 100,
    };
    // Room for the examples and a few recent turns only.
    let built = build(&input(700));
    let hist: Vec<bool> = built.xray.parts.iter().filter(|p| p.kind == K::History).map(|p| p.included).collect();
    let kept = hist.iter().filter(|i| **i).count();
    assert!(kept > 0 && kept < 10, "{hist:?}");
    assert!(hist[10 - kept..].iter().all(|i| *i) && hist[..10 - kept].iter().all(|i| !*i), "newest kept: {hist:?}");
    assert!(built.xray.parts.iter().filter(|p| p.kind == K::Example).all(|p| p.included));
    let dropped = built.xray.parts.iter().find(|p| p.kind == K::History && !p.included).unwrap();
    assert!(dropped.note.contains("oldest messages are dropped first"), "{}", dropped.note);
    assert!(built.xray.used_tokens <= 600);

    // Less room (one example costs about 122 tokens): all history goes, then
    // examples from the last one, keeping only the first.
    let built = build(&input(360));
    assert!(built.xray.parts.iter().filter(|p| p.kind == K::History).all(|p| !p.included));
    let ex: Vec<bool> = built.xray.parts.iter().filter(|p| p.kind == K::Example).map(|p| p.included).collect();
    assert_eq!(ex, vec![true, true, false, false, false, false], "{ex:?}");
    assert!(built.xray.used_tokens <= 260);
    assert_eq!(built.messages.len(), 1 + 2 + 1);
}

#[test]
fn an_over_long_file_is_cut_with_a_note_never_dropped_silently() {
    let big = "lorem ipsum dolor sit amet ".repeat(2_000);
    let files = vec![FileInput { name: "big.txt".into(), text: big.clone() }];
    let built = build(&PromptInput {
        base: BASE_INSTRUCTIONS,
        assistant: None,
        memory: &notes(),
        history: &turns(4),
        files: &files,
        user_text: "Summarize this.",
        context_tokens: 4_096,
        answer_room: 1_024,
    });
    let file = built.xray.parts.iter().find(|p| p.kind == K::File).unwrap();
    assert!(file.included);
    assert!(file.note.contains("Cut to fit") && file.note.contains(&format!("of {} characters", big.chars().count())), "{}", file.note);
    assert!(file.text.contains("The rest of this file was cut"));
    assert!(built.xray.parts.iter().filter(|p| p.kind == K::History).all(|p| !p.included));
    let user = built.xray.parts.last().unwrap();
    assert!(user.included && user.text == "Summarize this." && user.note.is_empty());
    // Memory is used without an assistant.
    assert!(built.xray.parts.iter().any(|p| p.kind == K::Memory && p.included));
    assert!(built.xray.used_tokens <= 4_096 - 1_024, "{}", built.xray.used_tokens);
}

#[test]
fn an_assistant_without_memory_shows_notes_as_left_out() {
    let mut a = tutor(0);
    a.use_memory = false;
    a.format = AnswerFormat::Free;
    let built = build(&PromptInput {
        base: BASE_INSTRUCTIONS,
        assistant: Some(&a),
        memory: &notes(),
        history: &[],
        files: &[],
        user_text: "hello",
        context_tokens: 8_192,
        answer_room: 1_024,
    });
    let veg = built.xray.parts.iter().find(|p| p.label == "Memory note 1").unwrap();
    assert!(!veg.included && veg.note.contains("does not use memory"));
    assert!(!built.xray.parts.iter().any(|p| p.kind == K::Format));
    assert!(!text(&built.messages[0].content).contains("vegetarian"));
}
