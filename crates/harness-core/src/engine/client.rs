//! OpenAI-compatible client for llama-server: plain, streaming (SSE) and
//! schema-forced JSON chat. Schema-forced output uses llama.cpp's grammar
//! support (`response_format: json_schema`), so even tiny models emit valid JSON.
//!
//! Version 2 adds the X-ray's engine side: the user's sampling dials on every
//! request, per-token confidence (`logprobs`), the tokenizer (`/tokenize`), the
//! rendered chat template (`/apply-template`) and raw continuation
//! (`/completion`), used to branch an answer from a chosen word.
//!
//! How per-token confidence lines up with the answer (checked on llama-server
//! 0.6.0, builds 11429 and 11476, Qwen 3.5 2B, `--reasoning-format deepseek`):
//! - Non-streamed chat returns `logprobs` for every generated token: the
//!   thinking text, the `</think>` marker, the blank line after it, the answer
//!   and the end-of-turn token. The client keeps only the tokens that wrote the
//!   visible answer (`content`): the run of tokens at the end whose text is the
//!   answer, cut at the answer's first and last character.
//! - Streamed chat attaches each token's `logprobs` to the chunk whose `delta`
//!   that token produced (`reasoning_content` or `content`), and sends no chunk
//!   for tokens that produce no text (`</think>`, the blank line, end of turn).
//!   The client keeps tokens from `content` chunks only. Tokens from a chunk
//!   with no text (text the server held back) wait for the next `content`
//!   chunk and are kept only if they are part of its text.
//! - Control tokens with no text (end of turn) are never reported.
//! - The reported probabilities are the model's own distribution before the
//!   sampling dials reshape it (llama-server's default, `post_sampling_probs`
//!   off), so they answer "how sure was the model", not "how likely was the dice".

use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use base64::Engine as _;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::sampling::{RawCompletion, SamplingParams, TokenAlt, TokenInfo, TokenPiece};

/// Longest piece of a server body or model output quoted in an error.
const SNIPPET_CHARS: usize = 400;

/// `/health` must answer within this.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(5);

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
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        ChatMessage {
            role: MsgRole::User,
            content: Content::Parts(vec![
                json!({"type": "text", "text": text.into()}),
                json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{data}")}}),
            ]),
        }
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
    /// Version 2: the user's generation dials (temperature, top_p, top_k, min_p,
    /// repeat_penalty, presence_penalty, seed; `max_tokens` here wins over
    /// `self.max_tokens` when set). `sampling.thinking` is not sent: callers map
    /// it to `thinking`. `temperature` here wins over `self.temperature`.
    pub sampling: super::sampling::SamplingParams,
    /// Version 2: ask for per-token confidence with this many alternatives
    /// (`logprobs: true, top_logprobs: n`); results land in `ChatResult::tokens`.
    /// `Some(0)` reports each token's own confidence without alternatives
    /// (llama-server sends no log probabilities at all for `top_logprobs: 0`,
    /// so the client asks for 1 and drops it).
    pub top_logprobs: Option<u32>,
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
    /// Version 2: per-token confidence when `ChatOptions::top_logprobs` was set.
    #[serde(default)]
    pub tokens: Vec<super::sampling::TokenInfo>,
}

/// One streamed piece.
#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    Content(String),
    Reasoning(String),
}

#[derive(Clone)]
pub struct ChatClient {
    base_url: String,
    http: reqwest::Client,
    /// Bearer key the server was started with (`LLAMA_API_KEY`), if any.
    api_key: Option<std::sync::Arc<str>>,
}

impl std::fmt::Debug for ChatClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatClient")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<hidden>"))
            .finish()
    }
}

impl ChatClient {
    /// Version 2: like `chat_stream`, and also calls `on_token` with each
    /// token's confidence as it arrives (needs `opts.top_logprobs`). The result's
    /// `tokens` holds them all.
    pub async fn chat_stream_tokens(
        &self,
        messages: &[ChatMessage],
        opts: &ChatOptions,
        on_delta: &mut (dyn FnMut(Delta) + Send),
        on_token: &mut (dyn FnMut(TokenInfo) + Send),
    ) -> anyhow::Result<ChatResult> {
        let body = request_body(messages, opts, true)?;
        let resp = self.post_json("/v1/chat/completions", &body).await?;
        let mut stream = resp.bytes_stream();
        let mut parser = SseParser { alts: wants_alternatives(opts.top_logprobs), ..Default::default() };
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("reading the llama-server stream")?;
            if parser.push(&chunk, on_delta, on_token)? {
                break;
            }
        }
        parser.finish(on_delta, on_token)
    }

    /// Version 2: how the model's tokenizer splits `text` (POST /tokenize with
    /// pieces). The pieces' texts join back to `text`: a character split
    /// across tokens (emoji, some accents) appears whole in the token that
    /// completes it, and the earlier tokens show only what they complete.
    pub async fn tokenize(&self, text: &str) -> anyhow::Result<Vec<TokenPiece>> {
        let resp = self.post_json("/tokenize", &json!({"content": text, "with_pieces": true})).await?;
        let body = resp.text().await.context("reading the llama-server tokenize response")?;
        parse_tokenize(&body)
    }

    /// Version 2: the chat template rendered for these messages (POST
    /// /apply-template), i.e. the exact text the model reads, with the
    /// assistant turn opened at the end.
    pub async fn apply_template(&self, messages: &[ChatMessage], thinking: Option<bool>) -> anyhow::Result<String> {
        let mut body = Map::new();
        body.insert("messages".into(), serde_json::to_value(messages)?);
        if let Some(thinking) = thinking {
            body.insert("chat_template_kwargs".into(), json!({"enable_thinking": thinking}));
        }
        let resp = self.post_json("/apply-template", &Value::Object(body)).await?;
        let text = resp.text().await.context("reading the llama-server apply-template response")?;
        #[derive(Deserialize)]
        struct Rendered {
            prompt: String,
        }
        let parsed: Rendered = serde_json::from_str(&text)
            .with_context(|| format!("unexpected llama-server apply-template response: {}", snippet(&text)))?;
        Ok(parsed.prompt)
    }

    /// Version 2: continue raw text (POST /completion), e.g. a rendered prompt
    /// plus the start of an answer, to branch an answer from a chosen word.
    /// Reports per-token confidence when `top_logprobs` is set, to `on_token`
    /// as tokens arrive and in the result. Special tokens in `prompt` (chat
    /// markers like `<|im_start|>`) are read as markers, as in a chat request.
    /// `sampling.thinking` is not used (the prompt already decides it).
    pub async fn complete_raw(
        &self,
        prompt: &str,
        sampling: &SamplingParams,
        top_logprobs: Option<u32>,
        on_token: &mut (dyn FnMut(TokenInfo) + Send),
    ) -> anyhow::Result<RawCompletion> {
        let body = completion_body(prompt, sampling, top_logprobs);
        let resp = self.post_json("/completion", &body).await?;
        let mut stream = resp.bytes_stream();
        let mut parser = CompletionParser { alts: wants_alternatives(top_logprobs), ..Default::default() };
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("reading the llama-server completion stream")?;
            if parser.push(&chunk, on_token)? {
                break;
            }
        }
        parser.finish(on_token)
    }
}

impl ChatClient {
    /// `base_url` like "http://127.0.0.1:18080" (no trailing /v1).
    ///
    /// Never uses a proxy from the environment (`HTTP_PROXY`, `ALL_PROXY`):
    /// prompts, file contents and the key are for the local server only.
    pub fn new(base_url: &str) -> ChatClient {
        // Same failure mode as `reqwest::Client::new()`, which panics there too.
        let http = reqwest::Client::builder().no_proxy().build().expect("building the HTTP client");
        ChatClient { base_url: base_url.trim_end_matches('/').to_string(), http, api_key: None }
    }

    /// Send `key` as `Authorization: Bearer` on every request (llama-server
    /// started with `LLAMA_API_KEY` refuses requests without it).
    pub fn with_api_key(mut self, key: &str) -> ChatClient {
        self.api_key = Some(key.into());
        self
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// GET /health is 200.
    pub async fn health(&self) -> bool {
        let url = format!("{}/health", self.base_url);
        match self.authed(self.http.get(url)).timeout(HEALTH_TIMEOUT).send().await {
            Ok(resp) => resp.status() == reqwest::StatusCode::OK,
            Err(_) => false,
        }
    }

    pub async fn chat(&self, messages: &[ChatMessage], opts: &ChatOptions) -> anyhow::Result<ChatResult> {
        let body = request_body(messages, opts, false)?;
        let resp = self.post_chat(&body).await?;
        let text = resp.text().await.context("reading the llama-server response")?;
        let parsed: RawResponse = serde_json::from_str(&text)
            .with_context(|| format!("unexpected llama-server response: {}", snippet(&text)))?;
        let choice = parsed
            .choices
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("llama-server response has no choices: {}", snippet(&text)))?;
        Ok(ChatResult {
            content: choice.message.content.unwrap_or_default(),
            reasoning: choice.message.reasoning_content.filter(|r| !r.is_empty()),
            finish_reason: choice.finish_reason,
            usage: parsed.usage.map(RawUsage::into_usage).unwrap_or_default(),
            timings: parsed.timings.map(RawTimings::into_timings),
            tokens: Vec::new(),
        })
    }

    /// Streams deltas to `on_delta` and returns the assembled result.
    pub async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        opts: &ChatOptions,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> anyhow::Result<ChatResult> {
        let body = request_body(messages, opts, true)?;
        let resp = self.post_chat(&body).await?;
        let mut stream = resp.bytes_stream();
        let mut parser = SseParser::default();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("reading the llama-server stream")?;
            if parser.push(&chunk, on_delta)? {
                break;
            }
        }
        parser.finish(on_delta)
    }

    /// Schema-forced JSON, parsed. Retries once on a parse failure.
    ///
    /// The retry runs at temperature 0. `opts.grammar` is ignored (the schema
    /// becomes the grammar).
    pub async fn chat_json(
        &self,
        messages: &[ChatMessage],
        schema: &serde_json::Value,
        opts: &ChatOptions,
    ) -> anyhow::Result<serde_json::Value> {
        let mut opts = ChatOptions { json_schema: Some(schema.clone()), grammar: None, ..opts.clone() };
        let first = self.chat(messages, &opts).await?;
        match parse_json(&first.content) {
            Ok(v) => return Ok(v),
            Err(e) => tracing::warn!("model output was not valid JSON ({e}), retrying at temperature 0"),
        }
        opts.temperature = Some(0.0);
        let second = self.chat(messages, &opts).await?;
        parse_json(&second.content).map_err(|e| {
            anyhow!(
                "model output was not valid JSON after a retry ({e}, finish reason {:?}): {}",
                second.finish_reason,
                snippet(&second.content)
            )
        })
    }

    /// `req` with the bearer key when there is one.
    fn authed(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.api_key {
            Some(key) => req.bearer_auth(key),
            None => req,
        }
    }

    /// POST /v1/chat/completions; non-2xx statuses become errors with a body snippet.
    async fn post_chat(&self, body: &Value) -> anyhow::Result<reqwest::Response> {
        let url = format!("{}/v1/chat/completions", self.base_url);
        let resp = self
            .authed(self.http.post(&url))
            .json(body)
            .send()
            .await
            .with_context(|| format!("sending a chat request to {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("llama-server returned {status}: {}", snippet(&text));
        }
        Ok(resp)
    }
}

/// JSON body for /v1/chat/completions.
fn request_body(messages: &[ChatMessage], opts: &ChatOptions, stream: bool) -> anyhow::Result<Value> {
    if opts.json_schema.is_some() && opts.grammar.is_some() {
        bail!("ChatOptions: json_schema and grammar cannot both be set");
    }
    let mut body = Map::new();
    body.insert("messages".into(), serde_json::to_value(messages)?);
    body.insert("stream".into(), json!(stream));
    body.insert("cache_prompt".into(), json!(true));
    if stream {
        body.insert("stream_options".into(), json!({"include_usage": true}));
    }
    if let Some(n) = opts.max_tokens {
        body.insert("max_tokens".into(), json!(n));
    }
    if let Some(t) = opts.temperature {
        body.insert("temperature".into(), json!(t));
    }
    if !opts.stop.is_empty() {
        body.insert("stop".into(), json!(opts.stop));
    }
    if let Some(schema) = &opts.json_schema {
        body.insert(
            "response_format".into(),
            json!({"type": "json_schema", "json_schema": {"name": "output", "strict": true, "schema": schema}}),
        );
    }
    if let Some(grammar) = &opts.grammar {
        body.insert("grammar".into(), json!(grammar));
    }
    if let Some(thinking) = opts.thinking {
        body.insert("chat_template_kwargs".into(), json!({"enable_thinking": thinking}));
    }
    if let Some(slot) = opts.slot {
        body.insert("id_slot".into(), json!(slot));
    }
    Ok(Value::Object(body))
}

fn parse_json(text: &str) -> Result<Value, serde_json::Error> {
    serde_json::from_str(text.trim())
}

/// First `SNIPPET_CHARS` characters of `text`, for error messages.
fn snippet(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(SNIPPET_CHARS) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text.to_string(),
    }
}

#[derive(Deserialize)]
struct RawResponse {
    #[serde(default)]
    choices: Vec<RawChoice>,
    #[serde(default)]
    usage: Option<RawUsage>,
    #[serde(default)]
    timings: Option<RawTimings>,
}

#[derive(Deserialize)]
struct RawChoice {
    message: RawMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

/// A full message (`message`) or a streamed piece (`delta`).
#[derive(Deserialize, Default)]
struct RawMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
}

#[derive(Deserialize)]
struct RawUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
}

impl RawUsage {
    fn into_usage(self) -> Usage {
        Usage { prompt_tokens: self.prompt_tokens, completion_tokens: self.completion_tokens }
    }
}

/// llama.cpp's `timings` extension. Rates can be null (0 tokens in 0 ms).
#[derive(Deserialize)]
struct RawTimings {
    #[serde(default)]
    prompt_per_second: Option<f64>,
    #[serde(default)]
    predicted_per_second: Option<f64>,
}

impl RawTimings {
    fn into_timings(self) -> Timings {
        Timings {
            prompt_per_second: self.prompt_per_second.unwrap_or(0.0) as f32,
            predicted_per_second: self.predicted_per_second.unwrap_or(0.0) as f32,
        }
    }
}

#[derive(Deserialize)]
struct RawChunk {
    #[serde(default)]
    choices: Vec<RawStreamChoice>,
    #[serde(default)]
    usage: Option<RawUsage>,
    #[serde(default)]
    timings: Option<RawTimings>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Deserialize)]
struct RawStreamChoice {
    #[serde(default)]
    delta: Option<RawMessage>,
    #[serde(default)]
    finish_reason: Option<String>,
}

/// Incremental parser for llama-server's server-sent events. Bytes are buffered
/// until a full line arrives, so events and UTF-8 characters split across
/// network chunks are handled.
#[derive(Default)]
struct SseParser {
    buf: Vec<u8>,
    result: ChatResult,
    reasoning: String,
    done: bool,
}

impl SseParser {
    /// Feed raw bytes. Returns true once `data: [DONE]` has been seen.
    fn push(&mut self, bytes: &[u8], on_delta: &mut (dyn FnMut(Delta) + Send)) -> anyhow::Result<bool> {
        self.buf.extend_from_slice(bytes);
        while !self.done {
            let Some(end) = self.buf.iter().position(|&b| b == b'\n') else {
                break;
            };
            let line: Vec<u8> = self.buf.drain(..=end).collect();
            self.line(&String::from_utf8_lossy(&line), on_delta)?;
        }
        Ok(self.done)
    }

    /// End of stream: handle a last line without a newline and return the result.
    fn finish(mut self, on_delta: &mut (dyn FnMut(Delta) + Send)) -> anyhow::Result<ChatResult> {
        if !self.done && !self.buf.is_empty() {
            let rest = std::mem::take(&mut self.buf);
            self.line(&String::from_utf8_lossy(&rest), on_delta)?;
        }
        if !self.done && self.result.finish_reason.is_none() {
            bail!("llama-server stream ended early (no finish reason, no [DONE])");
        }
        if !self.reasoning.is_empty() {
            self.result.reasoning = Some(self.reasoning);
        }
        Ok(self.result)
    }

    fn line(&mut self, line: &str, on_delta: &mut (dyn FnMut(Delta) + Send)) -> anyhow::Result<()> {
        let line = line.trim();
        if let Some(err) = line.strip_prefix("error:") {
            bail!("llama-server stream error: {}", snippet(err));
        }
        let Some(data) = line.strip_prefix("data:") else {
            // Blank separators, comments (":") and other SSE fields.
            return Ok(());
        };
        let data = data.trim();
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let chunk: RawChunk =
            serde_json::from_str(data).with_context(|| format!("bad stream event from llama-server: {}", snippet(data)))?;
        if let Some(err) = chunk.error {
            bail!("llama-server stream error: {}", snippet(&err.to_string()));
        }
        for choice in chunk.choices {
            if let Some(delta) = choice.delta {
                if let Some(r) = delta.reasoning_content.filter(|r| !r.is_empty()) {
                    self.reasoning.push_str(&r);
                    on_delta(Delta::Reasoning(r));
                }
                if let Some(c) = delta.content.filter(|c| !c.is_empty()) {
                    self.result.content.push_str(&c);
                    on_delta(Delta::Content(c));
                }
            }
            if choice.finish_reason.is_some() {
                self.result.finish_reason = choice.finish_reason;
            }
        }
        if let Some(usage) = chunk.usage {
            self.result.usage = usage.into_usage();
        }
        if let Some(timings) = chunk.timings {
            self.result.timings = Some(timings.into_timings());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(stream: &[u8], split_every: usize) -> (Vec<Delta>, anyhow::Result<ChatResult>) {
        let mut deltas = Vec::new();
        let mut on_delta = |d: Delta| deltas.push(d);
        let mut parser = SseParser::default();
        let mut result = Ok(());
        for piece in stream.chunks(split_every) {
            match parser.push(piece, &mut on_delta) {
                Ok(true) => break,
                Ok(false) => {}
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let out = result.and_then(|_| parser.finish(&mut on_delta));
        (deltas, out)
    }

    const STREAM: &str = concat!(
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":null},\"index\":0,\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hmm \"},\"index\":0,\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Héllo\"},\"index\":0,\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\", wörld 🌍\"},\"index\":0,\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"index\":0,\"finish_reason\":\"stop\"}],",
        "\"timings\":{\"prompt_n\":5,\"prompt_per_second\":70.5,\"predicted_per_second\":50.25}}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":4,\"total_tokens\":9}}\n\n",
        "data: [DONE]\n\n",
    );

    #[test]
    fn sse_parses_across_any_chunk_boundary() {
        for split in [1, 2, 3, 7, 64, STREAM.len()] {
            let (deltas, result) = collect(STREAM.as_bytes(), split);
            let result = result.unwrap_or_else(|e| panic!("split {split}: {e:#}"));
            assert_eq!(
                deltas,
                vec![
                    Delta::Reasoning("hmm ".into()),
                    Delta::Content("Héllo".into()),
                    Delta::Content(", wörld 🌍".into()),
                ],
                "split {split}"
            );
            assert_eq!(result.content, "Héllo, wörld 🌍");
            assert_eq!(result.reasoning.as_deref(), Some("hmm "));
            assert_eq!(result.finish_reason.as_deref(), Some("stop"));
            assert_eq!(result.usage, Usage { prompt_tokens: 5, completion_tokens: 4 });
            assert_eq!(result.timings, Some(Timings { prompt_per_second: 70.5, predicted_per_second: 50.25 }));
        }
    }

    #[test]
    fn sse_handles_crlf_and_null_rates() {
        let stream = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\r\n\r\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}],\"timings\":{\"prompt_per_second\":null,\"predicted_per_second\":12.0}}\r\n\r\ndata: [DONE]";
        let (deltas, result) = collect(stream.as_bytes(), 5);
        let result = result.unwrap();
        assert_eq!(deltas, vec![Delta::Content("a".into())]);
        assert_eq!(result.finish_reason.as_deref(), Some("length"));
        assert_eq!(result.reasoning, None);
        assert_eq!(result.timings, Some(Timings { prompt_per_second: 0.0, predicted_per_second: 12.0 }));
    }

    #[test]
    fn sse_reports_errors_and_truncation() {
        let (_, result) = collect(b"error: {\"code\":500,\"message\":\"boom\"}\n\n", 4);
        assert!(result.unwrap_err().to_string().contains("boom"));
        let (_, result) = collect(b"data: {\"error\":{\"message\":\"context full\"}}\n\n", 100);
        assert!(result.unwrap_err().to_string().contains("context full"));
        let (_, result) = collect(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n", 100);
        assert!(result.unwrap_err().to_string().contains("ended early"));
    }

    #[test]
    fn body_from_options() {
        let schema = json!({"type": "object"});
        let opts = ChatOptions {
            max_tokens: Some(64),
            temperature: Some(0.5),
            json_schema: Some(schema.clone()),
            stop: vec!["END".into()],
            thinking: Some(false),
            slot: Some(1),
            ..Default::default()
        };
        let body = request_body(&[ChatMessage::user("hi")], &opts, false).unwrap();
        assert_eq!(body["stream"], json!(false));
        assert_eq!(body["cache_prompt"], json!(true));
        assert_eq!(body["max_tokens"], json!(64));
        assert_eq!(body["temperature"], json!(0.5));
        assert_eq!(body["stop"], json!(["END"]));
        assert_eq!(body["response_format"]["type"], json!("json_schema"));
        assert_eq!(body["response_format"]["json_schema"]["name"], json!("output"));
        assert_eq!(body["response_format"]["json_schema"]["strict"], json!(true));
        assert_eq!(body["response_format"]["json_schema"]["schema"], schema);
        assert_eq!(body["chat_template_kwargs"], json!({"enable_thinking": false}));
        assert_eq!(body["id_slot"], json!(1));
        assert_eq!(body["messages"], json!([{"role": "user", "content": "hi"}]));
        assert!(body.get("grammar").is_none());
        assert!(body.get("stream_options").is_none());

        let plain = request_body(&[ChatMessage::system("s")], &ChatOptions::default(), true).unwrap();
        let keys: Vec<&String> = plain.as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), 4, "only messages, stream, cache_prompt, stream_options: {keys:?}");
        assert_eq!(plain["stream"], json!(true));

        let both = ChatOptions { json_schema: Some(schema), grammar: Some("root ::= \"a\"".into()), ..Default::default() };
        assert!(request_body(&[], &both, false).is_err());
    }

    #[test]
    fn image_message_is_a_data_uri() {
        let msg = ChatMessage::user_with_image("what is this?", "image/png", b"\x89PNG");
        assert_eq!(msg.role, MsgRole::User);
        let Content::Parts(parts) = &msg.content else { panic!("expected parts") };
        assert_eq!(parts[0], json!({"type": "text", "text": "what is this?"}));
        assert_eq!(parts[1], json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw=="}}));
    }

    #[test]
    fn snippet_is_bounded_and_char_safe() {
        let long = "é".repeat(SNIPPET_CHARS + 50);
        let s = snippet(&long);
        assert!(s.ends_with("..."));
        assert_eq!(s.chars().count(), SNIPPET_CHARS + 3);
        assert_eq!(snippet("  short  "), "short");
    }

    #[tokio::test]
    async fn health_is_false_when_nothing_listens() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(!ChatClient::new(&format!("http://127.0.0.1:{port}/")).health().await);
    }
}
