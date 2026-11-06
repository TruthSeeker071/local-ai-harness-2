//! How the model chooses each next word (sampling), and what it reports back
//! about each word it chose (confidence and the alternatives it considered).

use serde::{Deserialize, Serialize};

/// Think before answering: the model's thinking mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingMode {
    /// The picker decides (on for reasoning tasks on models that support it).
    #[default]
    Auto,
    On,
    Off,
}

/// Generation dials sent with every request. `None` means "the engine's
/// default". Plain names in the UI: creativity (temperature), focus (top_p),
/// variety cut-off (top_k, min_p), repetition penalty, answer length.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SamplingParams {
    /// 0 = always the most likely word; 1 = the model's natural spread; above 1 = wilder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Keep only the most likely words that together make up this share of the probability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    /// Keep only this many most likely words (0 = no limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    /// Drop words less than this share as likely as the top word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f32>,
    /// Above 1 discourages repeating recent words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_penalty: Option<f32>,
    /// Positive values encourage new topics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f32>,
    /// Longest answer in tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// Same seed + same settings + same prompt = same answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    #[serde(default)]
    pub thinking: ThinkingMode,
}

impl SamplingParams {
    /// `other`'s values where set, else `self`'s (assistant overrides on top of defaults).
    pub fn overlay(&self, other: &SamplingParams) -> SamplingParams {
        SamplingParams {
            temperature: other.temperature.or(self.temperature),
            top_p: other.top_p.or(self.top_p),
            top_k: other.top_k.or(self.top_k),
            min_p: other.min_p.or(self.min_p),
            repeat_penalty: other.repeat_penalty.or(self.repeat_penalty),
            presence_penalty: other.presence_penalty.or(self.presence_penalty),
            max_tokens: other.max_tokens.or(self.max_tokens),
            seed: other.seed.or(self.seed),
            thinking: if other.thinking == ThinkingMode::Auto { self.thinking } else { other.thinking },
        }
    }
}

/// An alternative the model considered for one position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenAlt {
    pub text: String,
    /// Probability 0..1 (exp of the log probability).
    pub prob: f32,
}

/// One token the model wrote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenInfo {
    pub text: String,
    /// Probability 0..1 the model gave to this token.
    pub prob: f32,
    pub logprob: f32,
    /// The most likely tokens at this position, best first (may include the chosen one).
    #[serde(default)]
    pub alternatives: Vec<TokenAlt>,
}

/// One piece of text as the model's tokenizer splits it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenPiece {
    pub id: i64,
    pub text: String,
}

/// The result of a raw continuation (`ChatClient::complete_raw`), used to branch
/// an answer from a chosen word.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RawCompletion {
    pub text: String,
    #[serde(default)]
    pub tokens: Vec<TokenInfo>,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub decode_tps: Option<f32>,
}

/// Probability from a log probability, clamped to 0..1.
pub fn prob(logprob: f32) -> f32 {
    if logprob.is_finite() { logprob.exp().clamp(0.0, 1.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_prefers_the_override() {
        let base = SamplingParams { temperature: Some(0.7), top_p: Some(0.9), ..Default::default() };
        let over = SamplingParams { temperature: Some(1.2), thinking: ThinkingMode::On, ..Default::default() };
        let m = base.overlay(&over);
        assert_eq!(m.temperature, Some(1.2));
        assert_eq!(m.top_p, Some(0.9));
        assert_eq!(m.thinking, ThinkingMode::On);
    }

    #[test]
    fn prob_is_bounded() {
        assert!((prob(0.0) - 1.0).abs() < 1e-6);
        assert_eq!(prob(f32::NEG_INFINITY), 0.0);
        assert!(prob(-0.693) > 0.49 && prob(-0.693) < 0.51);
    }
}
