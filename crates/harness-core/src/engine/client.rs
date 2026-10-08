//! OpenAI-compatible client for llama-server: plain, streaming (SSE) and
//! schema-forced JSON chat. Schema-forced output uses llama.cpp's grammar
//! support (`response_format: json_schema`), so even tiny models emit valid JSON.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MsgRole {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Content {
    Text(String),
    /// OpenAI content parts: `{"type":"text","text":..}` and
    /// `{"type":"image_url","image_url":{"url":"data:image/png;base64,..."}}`.
    Parts(Vec<serde_json::Value>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: MsgRole,
    pub content: Content,
}

impl ChatMessage {
    pub fn system(text: impl Into<String>) -> Self {
        ChatMessage { role: MsgRole::System, content: Content::Text(text.into()) }
    }
    pub fn user(text: impl Into<String>) -> Self {
        ChatMessage { role: MsgRole::User, content: Content::Text(text.into()) }
    }
    pub fn assistant(text: impl Into<String>) -> Self {
        ChatMessage { role: MsgRole::Assistant, content: Content::Text(text.into()) }
    }
    /// User message with an image (bytes are base64-encoded into a data URI).
    pub fn user_with_image(text: impl Into<String>, mime: &str, bytes: &[u8]) -> Self {
        let _ = (text.into(), mime, bytes);
        todo!("ChatMessage::user_with_image")
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChatOptions {
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    /// Forces output to match this JSON Schema (grammar-constrained).
    pub json_schema: Option<serde_json::Value>,
    /// Raw GBNF grammar; mutually exclusive with `json_schema`.
    pub grammar: Option<String>,
    pub stop: Vec<String>,
    /// Sent as `chat_template_kwargs.enable_thinking` when Some.
    pub thinking: Option<bool>,
    /// Pin a llama-server slot (`id_slot`) so a helper reuses its own cache.
    pub slot: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Timings {
    pub prompt_per_second: f32,
    pub predicted_per_second: f32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ChatResult {
    pub content: String,
    /// Thinking text when the server separates it (`reasoning_content`).
    pub reasoning: Option<String>,
    pub finish_reason: Option<String>,
    pub usage: Usage,
    pub timings: Option<Timings>,
}

/// One streamed piece.
#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    Content(String),
    Reasoning(String),
}

#[derive(Debug, Clone)]
pub struct ChatClient {
    base_url: String,
    http: reqwest::Client,
}

impl ChatClient {
    /// `base_url` like "http://127.0.0.1:18080" (no trailing /v1).
    pub fn new(base_url: &str) -> ChatClient {
        ChatClient { base_url: base_url.trim_end_matches('/').to_string(), http: reqwest::Client::new() }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// GET /health is 200.
    pub async fn health(&self) -> bool {
        let _ = &self.http;
        todo!("ChatClient::health")
    }

    pub async fn chat(&self, messages: &[ChatMessage], opts: &ChatOptions) -> anyhow::Result<ChatResult> {
        let _ = (messages, opts);
        todo!("ChatClient::chat")
    }

    /// Streams deltas to `on_delta` and returns the assembled result.
    pub async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        opts: &ChatOptions,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> anyhow::Result<ChatResult> {
        let _ = (messages, opts, on_delta);
        todo!("ChatClient::chat_stream")
    }

    /// Schema-forced JSON, parsed. Retries once on a parse failure.
    pub async fn chat_json(
        &self,
        messages: &[ChatMessage],
        schema: &serde_json::Value,
        opts: &ChatOptions,
    ) -> anyhow::Result<serde_json::Value> {
        let _ = (messages, schema, opts);
        todo!("ChatClient::chat_json")
    }
}
