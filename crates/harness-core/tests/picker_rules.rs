//! Picker step 1: rule classification and token estimates.
use harness_core::TaskKind;
use harness_core::picker::rules::{answer_room, estimate_tokens};
use harness_core::picker::{Attachment, AttachmentKind, ClassifierSource, UserRequest, classify_rules};

fn req(text: &str) -> UserRequest {
    UserRequest { text: text.to_string(), attachments: vec![], history_tokens: 0 }
}

fn with_files(text: &str, files: Vec<Attachment>) -> UserRequest {
    UserRequest { text: text.to_string(), attachments: files, history_tokens: 0 }
}

fn file(name: &str, kind: AttachmentKind, bytes: u64, text_chars: Option<u64>) -> Attachment {
    Attachment { name: name.to_string(), kind, bytes, text_chars }
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn has_signal(c: &harness_core::Classification, needle: &str) -> bool {
    c.signals.iter().any(|s| s.contains(needle))
}

#[test]
fn greeting_is_confident_chat() {
    let c = classify_rules(&req("hi there!"));
    assert_eq!(c.task, TaskKind::Chat);
    assert!(approx(c.confidence, 0.9));
    assert!(has_signal(&c, "greeting"), "{:?}", c.signals);
    assert!(!c.needs_tools && !c.needs_vision && !c.splittable);
    assert_eq!(c.source, ClassifierSource::Rules);
}

#[test]
fn short_question_is_confident_chat() {
    let c = classify_rules(&req("What's the capital of France?"));
    assert_eq!(c.task, TaskKind::Chat);
    assert!(approx(c.confidence, 0.9));
    assert!(has_signal(&c, "short message"));
}

#[test]
fn ambiguous_medium_text_is_unsure_chat() {
    let text = "I have been thinking about whether to move to a new city next year. \
                My friends are mostly here, but the job market there looks better and the \
                weather is nicer. I am not sure how much each of those things should matter to me.";
    let c = classify_rules(&req(text));
    assert_eq!(c.task, TaskKind::Chat);
    assert!(approx(c.confidence, 0.5), "{}", c.confidence);
    assert!(has_signal(&c, "no clear task signals"));
}

#[test]
fn image_is_vision() {
    let c = classify_rules(&with_files("What is in this picture?", vec![file("a.png", AttachmentKind::Image, 300_000, None)]));
    assert_eq!(c.task, TaskKind::Vision);
    assert!(approx(c.confidence, 0.97));
    assert!(c.needs_vision);
    assert!(has_signal(&c, "image attached"));
    assert!(c.context_tokens_needed >= answer_room(TaskKind::Vision) + 1024);
}

#[test]
fn image_beats_code_but_keeps_the_evidence() {
    let text = "Why does this fail?\n```\nlet x = 1;\n```";
    let c = classify_rules(&with_files(text, vec![file("err.png", AttachmentKind::Image, 90_000, None)]));
    assert_eq!(c.task, TaskKind::Vision);
    assert!(c.needs_vision);
    assert!(has_signal(&c, "code fence"));
}

#[test]
fn two_images_are_counted() {
    let imgs = vec![
        file("a.jpg", AttachmentKind::Image, 1, None),
        file("b.jpg", AttachmentKind::Image, 1, None),
    ];
    let c = classify_rules(&with_files("compare", imgs));
    assert_eq!(c.task, TaskKind::Vision);
    assert!(has_signal(&c, "2 images attached"));
}

#[test]
fn code_fence_is_code() {
    let c = classify_rules(&req("Can you clean this up?\n```python\nprint('hi')\n```"));
    assert_eq!(c.task, TaskKind::Code);
    assert!(approx(c.confidence, 0.9));
    assert!(has_signal(&c, "code fence"));
    assert_eq!(c.context_tokens_needed, estimate_tokens("Can you clean this up?\n```python\nprint('hi')\n```") + 4096);
}

#[test]
fn python_traceback_is_code() {
    let text = "Traceback (most recent call last):\n  File \"app.py\", line 3, in <module>\n    main()\nValueError: bad input";
    let c = classify_rules(&req(text));
    assert_eq!(c.task, TaskKind::Code);
    assert!(approx(c.confidence, 0.9));
    assert!(has_signal(&c, "stack trace"));
}

#[test]
fn rust_panic_is_code() {
    let c = classify_rules(&req("thread 'main' panicked at src/main.rs:4:5: index out of bounds"));
    assert_eq!(c.task, TaskKind::Code);
    assert!(has_signal(&c, "stack trace"));
    assert!(has_signal(&c, ".rs"));
}

#[test]
fn file_extension_is_code() {
    let c = classify_rules(&req("Why does utils.ts fail to import my helper?"));
    assert_eq!(c.task, TaskKind::Code);
    assert!(approx(c.confidence, 0.9));
    assert!(has_signal(&c, "file name ending in .ts"), "{:?}", c.signals);
}

#[test]
fn python_definition_is_code() {
    let c = classify_rules(&req("def add(x, y):\n    return x + y\n\nwhy is this slow"));
    assert_eq!(c.task, TaskKind::Code);
    assert!(approx(c.confidence, 0.9));
    assert!(has_signal(&c, "code-like syntax"));
}

#[test]
fn javascript_arrow_function_is_code() {
    let c = classify_rules(&req("const add = (a, b) => a + b;"));
    assert_eq!(c.task, TaskKind::Code);
    assert!(approx(c.confidence, 0.9));
}

#[test]
fn sql_query_is_code() {
    let c = classify_rules(&req("SELECT name, email FROM users WHERE id = 3 returns nothing"));
    assert_eq!(c.task, TaskKind::Code);
    assert!(approx(c.confidence, 0.9));
}

#[test]
fn single_code_word_is_weak_code() {
    let c = classify_rules(&req("How do I write a regex that matches email addresses?"));
    assert_eq!(c.task, TaskKind::Code);
    assert!(approx(c.confidence, 0.65), "{}", c.confidence);
    assert!(has_signal(&c, "code words: regex"));
}

#[test]
fn several_code_words_raise_confidence_but_stay_weak() {
    let c = classify_rules(&req("My function has a bug and will not compile"));
    assert_eq!(c.task, TaskKind::Code);
    assert!(c.confidence > 0.65 && c.confidence <= 0.75, "{}", c.confidence);
}

#[test]
fn code_attachment_is_code() {
    let c = classify_rules(&with_files("Review this please", vec![file("lib.rs", AttachmentKind::Code, 4_000, Some(3_900))]));
    assert_eq!(c.task, TaskKind::Code);
    assert!(approx(c.confidence, 0.9));
    assert!(has_signal(&c, "code file attached"));
    assert_eq!(c.context_tokens_needed, estimate_tokens("Review this please") + 1300 + 4096);
}

#[test]
fn long_paste_is_long_document() {
    let text = "The committee met on Tuesday to discuss the budget. ".repeat(2_400);
    let c = classify_rules(&req(&format!("Summarize this report:\n{text}")));
    assert_eq!(c.task, TaskKind::LongDocument);
    assert!(approx(c.confidence, 0.9));
    assert!(has_signal(&c, "long input"));
    assert!(c.context_tokens_needed > 24_000 + 4096);
}

#[test]
fn long_pdf_attachment_is_long_document() {
    let pdf = file("annual-report.pdf", AttachmentKind::Pdf, 2_000_000, Some(200_000));
    let c = classify_rules(&with_files("What are the key risks?", vec![pdf]));
    assert_eq!(c.task, TaskKind::LongDocument);
    assert!(c.context_tokens_needed >= 50_000 + 4096);
}

#[test]
fn text_attachment_without_extracted_text_uses_file_size() {
    let notes = file("notes.txt", AttachmentKind::Text, 120_000, None);
    let c = classify_rules(&with_files("summarize", vec![notes]));
    assert_eq!(c.task, TaskKind::LongDocument);
    assert!(c.context_tokens_needed >= 30_000);
}

#[test]
fn multi_option_research_is_research() {
    let c = classify_rules(&req("Research the pros and cons of React, Vue and Svelte and find sources for each"));
    assert_eq!(c.task, TaskKind::Research);
    assert!(c.confidence >= 0.8 && c.confidence <= 0.85, "{}", c.confidence);
    assert!(c.splittable && c.needs_tools);
    assert!(has_signal(&c, "3 or more options"));
    assert!(c.context_tokens_needed >= 8192);
}

#[test]
fn single_research_word_is_unsure_research() {
    let c = classify_rules(&req("Can you research the history of the bicycle for me?"));
    assert_eq!(c.task, TaskKind::Research);
    assert!(approx(c.confidence, 0.6), "{}", c.confidence);
    assert!(c.splittable && c.needs_tools);
}

#[test]
fn three_attachments_to_compare_is_research() {
    let docs = vec![
        file("a.pdf", AttachmentKind::Pdf, 200_000, Some(20_000)),
        file("b.pdf", AttachmentKind::Pdf, 200_000, Some(20_000)),
        file("c.pdf", AttachmentKind::Pdf, 200_000, Some(20_000)),
    ];
    let c = classify_rules(&with_files("Compare these proposals", docs));
    assert_eq!(c.task, TaskKind::Research);
    assert!(approx(c.confidence, 0.85));
    assert!(has_signal(&c, "3 attachments to compare"));
    assert!(c.splittable);
}

#[test]
fn proof_is_reasoning() {
    let c = classify_rules(&req("Prove that the square root of 2 is irrational."));
    assert_eq!(c.task, TaskKind::Reasoning);
    assert!(c.confidence >= 0.6 && c.confidence <= 0.8);
    assert!(has_signal(&c, "math"));
    assert_eq!(c.context_tokens_needed, estimate_tokens("Prove that the square root of 2 is irrational.") + 8192);
}

#[test]
fn arithmetic_is_reasoning() {
    let c = classify_rules(&req("What is 37 * 49 + 12?"));
    assert_eq!(c.task, TaskKind::Reasoning);
    assert!(has_signal(&c, "math expression"));
}

#[test]
fn step_by_step_planning_is_reasoning() {
    let c = classify_rules(&req("Help me plan my week step by step: gym, work and study"));
    assert_eq!(c.task, TaskKind::Reasoning);
    assert!(c.confidence >= 0.7 - 1e-4, "{}", c.confidence);
    assert!(has_signal(&c, "planning"));
    assert!(!c.splittable);
}

#[test]
fn math_function_is_reasoning_not_code() {
    let c = classify_rules(&req("Find the derivative of the function f(x) = x^2 + 3x"));
    assert_eq!(c.task, TaskKind::Reasoning, "{:?}", c.signals);
}

#[test]
fn code_word_ties_go_to_code() {
    let c = classify_rules(&req("Calculate a running total in SQL"));
    assert_eq!(c.task, TaskKind::Code, "{:?}", c.signals);
}

#[test]
fn url_needs_tools() {
    let c = classify_rules(&req("Summarize https://example.com/blog/post-1"));
    assert!(c.needs_tools);
    assert!(has_signal(&c, "mentions a URL"));
    assert_eq!(c.task, TaskKind::Chat);
}

#[test]
fn file_path_needs_tools() {
    let c = classify_rules(&req("Read ~/Documents/notes/todo.txt and list the items"));
    assert!(c.needs_tools);
    assert!(has_signal(&c, "mentions a file path"));
}

#[test]
fn history_counts_toward_context() {
    let c = classify_rules(&UserRequest { text: "hi".into(), attachments: vec![], history_tokens: 5_000 });
    assert_eq!(c.task, TaskKind::Chat);
    assert_eq!(c.context_tokens_needed, 5_000 + estimate_tokens("hi") + 1024);
}

#[test]
fn cjk_short_message_is_chat() {
    let c = classify_rules(&req("你好，今天天气怎么样？"));
    assert_eq!(c.task, TaskKind::Chat);
    assert!(approx(c.confidence, 0.9));
}

#[test]
fn every_classification_has_evidence() {
    for t in ["hi", "```x```", "research this", "prove it", "a b c d e f g h i j k l m n o p q r s t u v w x y z aa bb cc"] {
        let c = classify_rules(&req(t));
        assert!(!c.signals.is_empty(), "{t}");
        assert!(c.signals.iter().all(|s| !s.contains('\u{2014}')), "{t}");
    }
}

#[test]
fn prose_is_about_four_chars_per_token() {
    assert_eq!(estimate_tokens(""), 0);
    assert_eq!(estimate_tokens(&"word ".repeat(80)), 100);
}

#[test]
fn cjk_is_about_one_token_per_char() {
    assert_eq!(estimate_tokens("你好世界"), 4);
    assert_eq!(estimate_tokens("こんにちは"), 5);
}

#[test]
fn code_is_denser_than_prose() {
    let code = "fn main() { let v: Vec<u32> = (0..10).map(|x| x * 2).collect(); println!(\"{:?}\", v); }\n".repeat(4);
    let chars = code.chars().count() as u32;
    assert_eq!(estimate_tokens(&code), chars.div_ceil(3));
    let fenced = format!("```\n{}\n```", "a".repeat(297));
    assert_eq!(estimate_tokens(&fenced), (fenced.chars().count() as u32).div_ceil(3));
}

/// Everyday requests (no router): the rules must land on the task a person
/// would expect. Every failure is listed at once.
#[test]
fn everyday_requests_classify_sensibly() {
    let pdf = |chars: u64| vec![file("report.pdf", AttachmentKind::Pdf, chars * 3, Some(chars))];
    let cases: Vec<(UserRequest, TaskKind)> = vec![
        (req("fix this error"), TaskKind::Code),
        (req("fix this error: TypeError: Cannot read properties of undefined (reading 'map')"), TaskKind::Code),
        (req("Error: Cannot find module 'express'"), TaskKind::Code),
        (req("npm install fails with EACCES permission denied"), TaskKind::Code),
        (req("how do I center a div"), TaskKind::Code),
        (req("why does my React app re-render twice in development"), TaskKind::Code),
        (req("write a python script to rename all the photos in a folder by date"), TaskKind::Code),
        (req("write unit tests for this function"), TaskKind::Code),
        (with_files("summarize this pdf", pdf(40_000)), TaskKind::Chat),
        (with_files("summarize this pdf", pdf(400_000)), TaskKind::LongDocument),
        (req("summarize this pdf"), TaskKind::Chat),
        (req("what's the weather like on Mars"), TaskKind::Chat),
        (req("translate to French: Where is the nearest train station?"), TaskKind::Chat),
        (req("what's the difference between affect and effect"), TaskKind::Chat),
        (req("which is better for a beginner, a Kindle or a Kobo?"), TaskKind::Chat),
        (req("write a haiku about autumn leaves"), TaskKind::Chat),
        (req("my laptop fan is really loud, how do I fix it"), TaskKind::Chat),
        (req("rewrite this email to sound more professional: hey, can u send me the report by friday"), TaskKind::Chat),
        (req("convert 5 miles to kilometers"), TaskKind::Chat),
        (req("compare iPhone and Pixel cameras using reviews"), TaskKind::Research),
        (req("find sources on the health effects of intermittent fasting"), TaskKind::Research),
        (req("help me plan a 3 day trip to Rome"), TaskKind::Reasoning),
        (req("make a weekly meal plan for a vegetarian"), TaskKind::Reasoning),
        (req("solve 2x + 5 = 13"), TaskKind::Reasoning),
        (req("calculate the monthly payment on a $300,000 mortgage at 6% over 30 years"), TaskKind::Reasoning),
        // Words with an everyday meaning are not code on their own.
        (req("what is the function of the liver"), TaskKind::Chat),
        (req("how do I get rid of bugs on my tomato plants"), TaskKind::Chat),
        (req("I think I have a stomach bug, what should I eat"), TaskKind::Chat),
        (req("compile a list of fun things to do in Chicago"), TaskKind::Chat),
        (req("how much yarn do I need to knit a scarf"), TaskKind::Chat),
        (req("what is a pip in forex trading"), TaskKind::Chat),
        // ... but they are in programming phrases.
        (req("fix this bug"), TaskKind::Code),
        (req("write a function that reverses a string"), TaskKind::Code),
        (req("yarn add react fails with a peer dependency warning"), TaskKind::Code),
        (req("pip install numpy says permission denied"), TaskKind::Code),
        (req("how do I set up a docker container for postgres"), TaskKind::Code),
        (req("I need a regex that matches email addresses"), TaskKind::Code),
    ];
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(r, want)| {
            let c = classify_rules(r);
            (c.task != *want).then(|| format!("{:?}: got {} want {want} ({:?})", r.text, c.task, c.signals))
        })
        .collect();
    assert!(failures.is_empty(), "{} misclassified:\n{}", failures.len(), failures.join("\n"));
}

// Fixes from the phase 4 dev-split review (docs/EVAL.md).

#[test]
fn signal_free_requests_past_a_few_words_are_unsure() {
    // Short enough to be small talk: sure.
    let c = classify_rules(&req("Any tips for sleeping better tonight?"));
    assert_eq!(c.task, TaskKind::Chat);
    assert!(approx(c.confidence, 0.9), "{}", c.confidence);
    // A real ask the rules cannot read (no listed words, or another language): unsure, so a router may decide.
    for text in [
        "go through every supplier contract in the shared folder and tell me which renewal dates are coming up",
        "Fasse mir die wichtigsten Unterschiede der beiden Mietverträge zusammen, Punkt für Punkt bitte",
    ] {
        let c = classify_rules(&req(text));
        assert_eq!(c.task, TaskKind::Chat, "{text}");
        assert!(c.confidence < 0.6, "{text}: {}", c.confidence);
        assert!(has_signal(&c, "no task signals"), "{:?}", c.signals);
    }
}

#[test]
fn a_greeting_word_does_not_make_a_long_request_small_talk() {
    let c = classify_rules(&req("thanks, now turn the meeting notes from earlier into a list of action items with owners"));
    assert!(!has_signal(&c, "greeting"), "{:?}", c.signals);
    assert!(c.confidence < 0.6, "{}", c.confidence);
    let c = classify_rules(&req("thanks, that worked!"));
    assert!(has_signal(&c, "greeting"));
    assert!(approx(c.confidence, 0.9));
}

#[test]
fn a_long_conversation_is_a_long_document() {
    let long = UserRequest { text: "now pull out every deadline mentioned in it".into(), attachments: vec![], history_tokens: 40_000 };
    let c = classify_rules(&long);
    assert_eq!(c.task, TaskKind::LongDocument);
    assert!(approx(c.confidence, 0.7), "{}", c.confidence);
    assert!(has_signal(&c, "long conversation: about 40,0"), "{:?}", c.signals);
    assert_eq!(c.context_tokens_needed, 40_000 + estimate_tokens(&long.text) + answer_room(TaskKind::LongDocument));
    // Clear task signals still win over the history.
    let code = UserRequest { text: "write a function that parses those dates".into(), attachments: vec![], history_tokens: 40_000 };
    assert_eq!(classify_rules(&code).task, TaskKind::Code);
    // A short history changes nothing.
    let short = UserRequest { text: "now pull out every deadline mentioned in it".into(), attachments: vec![], history_tokens: 3_000 };
    assert_eq!(classify_rules(&short).task, TaskKind::Chat);
}

#[test]
fn more_programming_and_math_and_research_phrases() {
    let cases = [
        ("what does this crontab line do: 0 4 * * 1", TaskKind::Code),
        ("set up a cron job that backs up my photos nightly", TaskKind::Code),
        ("give me a shell one-liner that counts lines in all csv files", TaskKind::Code),
        ("should session tokens go in sessionStorage or a cookie", TaskKind::Code),
        ("how long should a JWT stay valid", TaskKind::Code),
        ("how many ways can 6 people sit around a round table", TaskKind::Reasoning),
        ("how many different arrangements of the letters in BANANA are there", TaskKind::Reasoning),
        ("write a lit review of studies on four day work weeks", TaskKind::Research),
        // Everyday senses stay chat.
        ("tell me a funny one-liner about cats", TaskKind::Chat),
        ("what are some good color combinations for a living room", TaskKind::Chat),
    ];
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(text, want)| {
            let c = classify_rules(&req(text));
            (c.task != *want).then(|| format!("{text:?}: got {} want {want} ({:?})", c.task, c.signals))
        })
        .collect();
    assert!(failures.is_empty(), "{} misclassified:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn ranking_several_files_is_research() {
    let resumes: Vec<Attachment> =
        ["jd.txt", "cv_a.pdf", "cv_b.pdf", "cv_c.pdf"].iter().map(|n| file(n, AttachmentKind::Pdf, 200_000, Some(8_000))).collect();
    for text in ["score each resume against the JD one by one", "rank these candidates for the role"] {
        let c = classify_rules(&with_files(text, resumes.clone()));
        assert_eq!(c.task, TaskKind::Research, "{text}: {:?}", c.signals);
        assert!(c.splittable, "{text}");
        assert!(has_signal(&c, "4 attachments to compare"), "{:?}", c.signals);
    }
    // One file is not a team task, ranked or not.
    let c = classify_rules(&with_files("rank the risks in this plan", vec![file("plan.pdf", AttachmentKind::Pdf, 200_000, Some(8_000))]));
    assert_ne!(c.task, TaskKind::Research, "{:?}", c.signals);
}
