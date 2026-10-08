//! Picker step 1: instant rules over the request text and attachments.
use super::{Classification, UserRequest};

/// Classify by rules: image -> Vision, code signals -> Code, long input ->
/// LongDocument, multi-part research asks -> Research, math/planning -> Reasoning,
/// otherwise Chat. Confidence reflects how clear the signals are.
pub fn classify_rules(req: &UserRequest) -> Classification {
    let _ = req;
    todo!("picker::rules::classify_rules")
}

/// Rough token estimate for text (about 4 characters per token for English, denser for code/CJK).
pub fn estimate_tokens(text: &str) -> u32 {
    let _ = text;
    todo!("picker::rules::estimate_tokens")
}
