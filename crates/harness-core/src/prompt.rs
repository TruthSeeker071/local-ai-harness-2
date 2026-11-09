//! Builds what the model is told, as labeled parts, so the X-ray can show
//! exactly what went in and why something was left out.
//!
//! Order: base instructions, assistant instructions, answer format, memory
//! notes, teach-by-example pairs (as earlier user/assistant turns), earlier
//! messages (newest kept first when trimming), attached files, the message.
//! When the context cannot hold everything, earlier messages are dropped first
//! (oldest first), then examples (last first); instructions, memory, files and
//! the message are never dropped silently (an over-long file is cut with a note).

use crate::controls::{format_label, AnswerFormat, Assistant, MemoryNote};
use crate::engine::{ChatMessage, Content};
use crate::harness::{FileInput, Turn};
use crate::picker::rules::estimate_tokens;
use crate::trace::{PromptPart, PromptPartKind, PromptXray};

/// Version 1's base system prompt, kept as the base part.
pub const BASE_INSTRUCTIONS: &str = "You are a helpful assistant running locally on the user's own computer. Answer clearly and accurately. If you are not sure, say so.";

/// Added to the base part when files are attached.
pub const FILES_NOTE: &str = "Files the user attached come before their message as named blocks (\"File: <name>\" followed by the contents); refer to them by name.";

/// Tokens one message costs beyond its text (role markers, separators), for budgeting.
pub const TURN_OVERHEAD_TOKENS: u32 = 8;

/// Shown on a file that was cut, inside the text the model reads.
const CUT_MARK: &str = "(The rest of this file was cut to fit the model's working memory.)";

pub struct PromptInput<'a> {
    pub base: &'a str,
    pub assistant: Option<&'a Assistant>,
    /// Enabled notes only are used (and only when the assistant uses memory).
    pub memory: &'a [MemoryNote],
    pub history: &'a [Turn],
    pub files: &'a [FileInput],
    pub user_text: &'a str,
    /// Tokens the model may see in total (the pick's context).
    pub context_tokens: u32,
    /// Tokens kept free for the answer.
    pub answer_room: u32,
}

pub struct BuiltPrompt {
    /// Messages for the engine, text only (the facade adds image parts to the last user message).
    pub messages: Vec<ChatMessage>,
    /// Labeled parts with estimated token counts (`exact_tokens` false); the
    /// facade replaces counts with the engine tokenizer's when it can.
    pub xray: PromptXray,
}

/// One plain instruction per format (Free has none).
pub fn format_instruction(format: AnswerFormat) -> Option<&'static str> {
    match format {
        AnswerFormat::Free => None,
        AnswerFormat::Short => Some("Keep your answer short: a few sentences at most, with no introduction."),
        AnswerFormat::Bullets => Some("Answer as a short list of bullet points, one idea per bullet."),
        AnswerFormat::StepByStep => Some("Answer step by step, as a numbered list of steps."),
        AnswerFormat::Table => Some("When the answer can be laid out as a table, give it as a Markdown table."),
    }
}

fn part(kind: PromptPartKind, label: impl Into<String>, text: impl Into<String>) -> PromptPart {
    let text = text.into();
    PromptPart { kind, label: label.into(), tokens: estimate_tokens(&text), text, included: true, note: String::new() }
}

fn left_out(mut p: PromptPart, note: &str) -> PromptPart {
    p.included = false;
    p.note = note.to_string();
    p
}

/// "File: <name>" and the contents in a fence longer than any backtick run inside.
pub fn file_block(name: &str, text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("File: {name}\n{fence}\n{}\n{fence}", text.trim_end_matches('\n'))
}

/// The longest start of `text` whose estimate is at most `max_tokens`.
fn cut_to_tokens(text: &str, max_tokens: u32) -> String {
    if estimate_tokens(text) <= max_tokens {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let s: String = chars[..mid].iter().collect();
        if estimate_tokens(&s) <= max_tokens { lo = mid } else { hi = mid - 1 }
    }
    chars[..lo].iter().collect()
}

/// The file block holding the longest start of `text` (with the cut mark)
/// whose estimate is at most `max_tokens`, and how many characters it kept.
/// The whole block is measured, since its fence changes the estimate.
fn cut_file(name: &str, text: &str, max_tokens: u32) -> Option<(String, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let block = |n: usize| {
        let kept: String = chars[..n].iter().collect();
        file_block(name, &format!("{}\n{CUT_MARK}", kept.trim_end()))
    };
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if estimate_tokens(&block(mid)) <= max_tokens { lo = mid } else { hi = mid - 1 }
    }
    let kept: String = chars[..lo].iter().collect();
    if kept.trim().is_empty() { None } else { Some((block(lo), lo)) }
}

/// Build the prompt; never exceeds `context_tokens - answer_room` by its own
/// estimate (picker::rules::estimate_tokens).
pub fn build(input: &PromptInput) -> BuiltPrompt {
    use PromptPartKind as K;
    let limit = input.context_tokens.saturating_sub(input.answer_room);

    // The system message: base, assistant, format, memory.
    let mut base = input.base.trim().to_string();
    if !input.files.is_empty() {
        base.push(' ');
        base.push_str(FILES_NOTE);
    }
    let mut system: Vec<PromptPart> = vec![part(K::Base, "App instructions", base)];
    if let Some(a) = input.assistant {
        if !a.instructions.trim().is_empty() {
            system.push(part(K::Assistant, format!("Assistant: {}", a.name), a.instructions.trim()));
        }
        if let Some(f) = format_instruction(a.format) {
            system.push(part(K::Format, format!("Answer format: {}", format_label(a.format)), f));
        }
    }
    let use_memory = input.assistant.is_none_or(|a| a.use_memory);
    for (i, note) in input.memory.iter().enumerate() {
        let p = part(K::Memory, format!("Memory note {}", i + 1), format!("Note about the user: {}", note.text.trim()));
        system.push(if !note.enabled {
            left_out(p, "Turned off in your memory notes.")
        } else if !use_memory {
            left_out(p, "This assistant does not use memory notes.")
        } else {
            p
        });
    }
    let system_cost: u32 = system.iter().filter(|p| p.included).map(|p| p.tokens).sum::<u32>() + TURN_OVERHEAD_TOKENS;

    // Files and the message: never dropped silently; cut to fit as a last resort.
    let mut user = part(K::User, "Your message", input.user_text);
    let mut files: Vec<(PromptPart, &FileInput)> =
        input.files.iter().map(|f| (part(K::File, format!("File: {}", f.name), file_block(&f.name, &f.text)), f)).collect();
    let files_cost: u32 = files.iter().map(|(p, _)| p.tokens).sum();
    let fixed = system_cost + TURN_OVERHEAD_TOKENS + user.tokens + files_cost;
    if fixed > limit {
        let mut room_for_files = limit.saturating_sub(system_cost + TURN_OVERHEAD_TOKENS + user.tokens);
        for (p, f) in files.iter_mut() {
            if p.tokens <= room_for_files {
                room_for_files -= p.tokens;
                continue;
            }
            let Some((block, n)) = cut_file(&f.name, &f.text, room_for_files) else {
                p.included = false;
                p.tokens = 0;
                p.note = "Left out: this file did not fit in the model's working memory (context), even after cutting.".to_string();
                continue;
            };
            let total = f.text.chars().count();
            p.text = block;
            p.tokens = estimate_tokens(&p.text);
            p.note = format!(
                "Cut to fit the model's working memory (context): kept the first {n} of {total} characters."
            );
            room_for_files = room_for_files.saturating_sub(p.tokens);
        }
        let files_now: u32 = files.iter().filter(|(p, _)| p.included).map(|(p, _)| p.tokens).sum();
        let room_for_user = limit.saturating_sub(system_cost + TURN_OVERHEAD_TOKENS + files_now);
        if user.tokens > room_for_user {
            let total = input.user_text.chars().count();
            user.text = cut_to_tokens(input.user_text, room_for_user);
            user.tokens = estimate_tokens(&user.text);
            user.note = format!(
                "Cut to fit the model's working memory (context): kept the first {} of {total} characters.",
                user.text.chars().count()
            );
        }
    }
    let files_now: u32 = files.iter().filter(|(p, _)| p.included).map(|(p, _)| p.tokens).sum();
    let mut room = limit.saturating_sub(system_cost + TURN_OVERHEAD_TOKENS + user.tokens + files_now);

    // Examples outrank earlier messages: messages go first (oldest first), then examples (last first).
    let examples: &[crate::controls::Example] = input.assistant.map_or(&[], |a| a.examples.as_slice());
    let example_cost = |e: &crate::controls::Example| {
        estimate_tokens(&e.user) + estimate_tokens(&e.assistant) + 2 * TURN_OVERHEAD_TOKENS
    };
    let all_examples: u32 = examples.iter().map(example_cost).sum();
    let mut keep_examples = examples.len();
    let mut keep_history_from = input.history.len();
    if all_examples <= room {
        room -= all_examples;
        for (i, turn) in input.history.iter().enumerate().rev() {
            let cost = estimate_tokens(&turn.text) + TURN_OVERHEAD_TOKENS;
            if cost > room {
                break;
            }
            room -= cost;
            keep_history_from = i;
        }
    } else {
        let mut cost = all_examples;
        while keep_examples > 0 && cost > room {
            keep_examples -= 1;
            cost -= example_cost(&examples[keep_examples]);
        }
    }

    let mut example_parts = Vec::new();
    for (i, e) in examples.iter().enumerate() {
        let q = part(K::Example, format!("Example {} (question)", i + 1), e.user.as_str());
        let a = part(K::Example, format!("Example {} (answer)", i + 1), e.assistant.as_str());
        if i < keep_examples {
            example_parts.push((q, a));
        } else {
            let note = "Left out to make room: examples are dropped (last first) after earlier messages when the model's working memory (context) is full.";
            example_parts.push((left_out(q, note), left_out(a, note)));
        }
    }
    let history_parts: Vec<(PromptPart, &Turn)> = input
        .history
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let who = match t.role {
                crate::engine::MsgRole::User => "you",
                crate::engine::MsgRole::Assistant => "assistant",
                crate::engine::MsgRole::System => "app",
            };
            let p = part(K::History, format!("Earlier message {} ({who})", i + 1), t.text.as_str());
            if i >= keep_history_from {
                (p, t)
            } else {
                (left_out(p, "Left out to make room: the oldest messages are dropped first when the conversation no longer fits in the model's working memory (context)."), t)
            }
        })
        .collect();

    // Messages for the engine.
    let system_text: Vec<&str> = system.iter().filter(|p| p.included).map(|p| p.text.as_str()).collect();
    let mut messages = vec![ChatMessage::system(system_text.join("\n\n"))];
    for (q, a) in example_parts.iter().filter(|(q, _)| q.included) {
        messages.push(ChatMessage::user(q.text.clone()));
        messages.push(ChatMessage::assistant(a.text.clone()));
    }
    for (p, t) in history_parts.iter().filter(|(p, _)| p.included) {
        messages.push(ChatMessage { role: t.role, content: Content::Text(p.text.clone()) });
    }
    let mut user_blocks: Vec<&str> = files.iter().filter(|(p, _)| p.included).map(|(p, _)| p.text.as_str()).collect();
    user_blocks.push(user.text.as_str());
    messages.push(ChatMessage::user(user_blocks.join("\n\n")));

    // Parts in prompt order.
    let mut parts = system;
    for (q, a) in example_parts {
        parts.push(q);
        parts.push(a);
    }
    parts.extend(history_parts.into_iter().map(|(p, _)| p));
    parts.extend(files.into_iter().map(|(p, _)| p));
    parts.push(user);
    let used_tokens = parts.iter().filter(|p| p.included).map(|p| p.tokens).sum();
    BuiltPrompt {
        messages,
        xray: PromptXray { parts, context_tokens: input.context_tokens, used_tokens, rendered: None, exact_tokens: false },
    }
}
