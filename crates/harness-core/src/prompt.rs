//! Builds what the model is told, as labeled parts, so the X-ray can show
//! exactly what went in and why something was left out.
//!
//! Order: base instructions, assistant instructions, answer format, memory
//! notes, teach-by-example pairs (as earlier user/assistant turns), earlier
//! messages (newest kept first when trimming), attached files, the message.
//! When the context cannot hold everything, earlier messages are dropped first
//! (oldest first), then examples (last first); instructions, memory, files and
//! the message are never dropped silently (an over-long file is cut with a note).

use crate::controls::{AnswerFormat, Assistant, MemoryNote};
use crate::engine::ChatMessage;
use crate::harness::{FileInput, Turn};
use crate::trace::PromptXray;

/// Version 1's base system prompt, kept as the base part.
pub const BASE_INSTRUCTIONS: &str = "You are a helpful assistant running locally on the user's own computer. Answer clearly and accurately. If you are not sure, say so.";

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
    let _ = format;
    todo!("prompt::format_instruction")
}

/// Build the prompt; never exceeds `context_tokens - answer_room` by its own
/// estimate (picker::rules::estimate_tokens).
pub fn build(input: &PromptInput) -> BuiltPrompt {
    let _ = input;
    todo!("prompt::build")
}
