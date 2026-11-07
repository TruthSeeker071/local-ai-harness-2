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

use super::sampling::{RawCompletion, SamplingParams, TokenAlt, TokenInfo, TokenPiece, prob};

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
        let mut parser = SseParser::new(wants_alternatives(opts.top_logprobs));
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
        let mut parser = CompletionParser::new(wants_alternatives(top_logprobs));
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
        let resp = self.post_json("/v1/chat/completions", &body).await?;
        let text = resp.text().await.context("reading the llama-server response")?;
        parse_chat_response(&text, opts.top_logprobs)
    }

    /// Streams deltas to `on_delta` and returns the assembled result (with
    /// per-token confidence in `tokens` when `opts.top_logprobs` is set).
    pub async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        opts: &ChatOptions,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> anyhow::Result<ChatResult> {
        self.chat_stream_tokens(messages, opts, on_delta, &mut |_| {}).await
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
        opts.sampling.temperature = None;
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

    /// POST a JSON body to `path` (like "/v1/chat/completions"); non-2xx
    /// statuses become errors with a body snippet.
    async fn post_json(&self, path: &str, body: &Value) -> anyhow::Result<reqwest::Response> {
        let url = format!("{}{path}", self.base_url);
        let resp = self
            .authed(self.http.post(&url))
            .json(body)
            .send()
            .await
            .with_context(|| format!("sending a request to {url}"))?;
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
    let dials = &opts.sampling;
    if let Some(n) = dials.max_tokens.or(opts.max_tokens) {
        body.insert("max_tokens".into(), json!(n));
    }
    if let Some(t) = dials.temperature.or(opts.temperature) {
        body.insert("temperature".into(), json!(t));
    }
    insert_dials(&mut body, dials);
    if let Some(n) = opts.top_logprobs {
        body.insert("logprobs".into(), json!(true));
        body.insert("top_logprobs".into(), json!(n.max(1)));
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

/// The sampling dials both endpoints name the same way (temperature and the
/// length limit differ per endpoint and are set by the caller).
fn insert_dials(body: &mut Map<String, Value>, dials: &SamplingParams) {
    if let Some(v) = dials.top_p {
        body.insert("top_p".into(), json!(v));
    }
    if let Some(v) = dials.top_k {
        body.insert("top_k".into(), json!(v));
    }
    if let Some(v) = dials.min_p {
        body.insert("min_p".into(), json!(v));
    }
    if let Some(v) = dials.repeat_penalty {
        body.insert("repeat_penalty".into(), json!(v));
    }
    if let Some(v) = dials.presence_penalty {
        body.insert("presence_penalty".into(), json!(v));
    }
    if let Some(v) = dials.seed {
        body.insert("seed".into(), json!(v));
    }
}

/// JSON body for /completion (always streamed). `top_logprobs` becomes
/// `n_probs`; `Some(0)` asks for 1 (see `ChatOptions::top_logprobs`).
fn completion_body(prompt: &str, dials: &SamplingParams, top_logprobs: Option<u32>) -> Value {
    let mut body = Map::new();
    body.insert("prompt".into(), json!(prompt));
    body.insert("stream".into(), json!(true));
    body.insert("cache_prompt".into(), json!(true));
    if let Some(n) = dials.max_tokens {
        body.insert("n_predict".into(), json!(n));
    }
    if let Some(t) = dials.temperature {
        body.insert("temperature".into(), json!(t));
    }
    insert_dials(&mut body, dials);
    if let Some(n) = top_logprobs {
        body.insert("n_probs".into(), json!(n.max(1)));
    }
    Value::Object(body)
}

/// Whether alternatives are reported (`Some(0)` asks for the chosen token's
/// confidence only).
fn wants_alternatives(top_logprobs: Option<u32>) -> bool {
    matches!(top_logprobs, Some(n) if n > 0)
}

/// Parses a non-streamed chat response. When `top_logprobs` was asked for,
/// `tokens` holds the tokens of the visible answer only (see the module notes).
fn parse_chat_response(text: &str, top_logprobs: Option<u32>) -> anyhow::Result<ChatResult> {
    let parsed: RawResponse =
        serde_json::from_str(text).with_context(|| format!("unexpected llama-server response: {}", snippet(text)))?;
    let choice = parsed
        .choices
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("llama-server response has no choices: {}", snippet(text)))?;
    let content = choice.message.content.unwrap_or_default();
    let tokens = match choice.logprobs.and_then(|l| l.content) {
        Some(raw) if top_logprobs.is_some() => answer_tokens(raw, &content, wants_alternatives(top_logprobs)),
        _ => Vec::new(),
    };
    Ok(ChatResult {
        content,
        reasoning: choice.message.reasoning_content.filter(|r| !r.is_empty()),
        finish_reason: choice.finish_reason,
        usage: parsed.usage.map(RawUsage::into_usage).unwrap_or_default(),
        timings: parsed.timings.map(RawTimings::into_timings),
        tokens,
    })
}

/// The tokens that wrote `content`, out of every token generated (thinking
/// included): the tokens covering the last place `content` appears in their
/// joined text. If it does not appear (the server changed the text), the
/// tokens after the last end-of-thinking marker, without leading blank ones.
fn answer_tokens(raw: Vec<RawToken>, content: &str, alts: bool) -> Vec<TokenInfo> {
    let mut asm = TokenAssembler { alts, ..Default::default() };
    let mut all = Vec::with_capacity(raw.len());
    for r in raw {
        asm.push(r, &mut all);
    }
    match align_to_text(all, content) {
        Ok(tokens) => tokens,
        Err(all) => {
            tracing::warn!("per-token confidence does not spell the answer; keeping the tokens after the thinking");
            let start = all.iter().rposition(|t| t.text.contains("</think>")).map_or(0, |i| i + 1);
            all.into_iter().skip(start).skip_while(|t| t.text.trim().is_empty()).collect()
        }
    }
}

/// The tokens that wrote `text`: those covering the last place `text` appears
/// in the tokens' joined text, with the first and last cut to it (a cut at
/// the front is also taken off the alternatives that share it). `Err` gives
/// the tokens back unchanged when `text` does not appear.
fn align_to_text(tokens: Vec<TokenInfo>, text: &str) -> Result<Vec<TokenInfo>, Vec<TokenInfo>> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let joined: String = tokens.iter().map(|t| t.text.as_str()).collect();
    if joined == text {
        return Ok(tokens);
    }
    let Some(start) = joined.rfind(text) else {
        return Err(tokens);
    };
    let end = start + text.len();
    let mut out = Vec::new();
    let mut pos = 0;
    for mut t in tokens {
        let (from, to) = (pos, pos + t.text.len());
        pos = to;
        if to <= start || from >= end {
            continue;
        }
        // Token texts and `text` start and end on character boundaries of
        // `joined`, so these cuts do too.
        let front = start.saturating_sub(from);
        let back = end.min(to) - from;
        if front > 0 {
            let lead = t.text[..front].to_string();
            for alt in &mut t.alternatives {
                if let Some(rest) = alt.text.strip_prefix(lead.as_str()) {
                    alt.text = rest.to_string();
                }
            }
        }
        t.text = t.text[front..back].to_string();
        out.push(t);
    }
    Ok(out)
}

/// Floor for a log probability the server reports as missing or infinite
/// (probability 0), so results stay finite and serializable.
const NO_CHANCE_LOGPROB: f32 = -1000.0;

fn finite_logprob(lp: Option<f64>) -> f32 {
    match lp {
        Some(v) if v.is_finite() => (v as f32).max(NO_CHANCE_LOGPROB),
        _ => NO_CHANCE_LOGPROB,
    }
}

/// One generated token as llama-server reports it: `logprobs.content[]` in
/// chat, `completion_probabilities[]` in /completion. `token` and `bytes` are
/// the text this token released, which can include text held back from
/// earlier tokens (see `TokenAssembler`).
#[derive(Deserialize, Debug, Clone, Default)]
struct RawToken {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    token: String,
    #[serde(default)]
    bytes: Option<Vec<u8>>,
    #[serde(default)]
    logprob: Option<f64>,
    #[serde(default)]
    top_logprobs: Vec<RawAlt>,
}

/// One of the most likely tokens at a position. `bytes` are this token's own.
#[derive(Deserialize, Debug, Clone, Default)]
struct RawAlt {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    token: String,
    #[serde(default)]
    bytes: Option<Vec<u8>>,
    #[serde(default)]
    logprob: Option<f64>,
}

impl RawToken {
    fn bytes(&self) -> &[u8] {
        self.bytes.as_deref().unwrap_or(self.token.as_bytes())
    }

    /// The token's own bytes, from its entry among the alternatives (known
    /// only when it is one of them).
    fn own_bytes(&self) -> Option<&[u8]> {
        let id = self.id?;
        self.top_logprobs.iter().find(|a| a.id == Some(id)).map(RawAlt::bytes)
    }
}

impl RawAlt {
    fn bytes(&self) -> &[u8] {
        self.bytes.as_deref().unwrap_or(self.token.as_bytes())
    }
}

/// Turns llama-server's per-token entries into `TokenInfo`s whose texts join
/// to the generated text.
///
/// llama-server reports each token with the text it released. When it held
/// text back (part of a character split across tokens, or a possible stop
/// word), the holding tokens come with empty text (stop words) or not at all
/// (split characters), and the releasing token carries all of it with its
/// own probability and alternatives. The assembler gives held-back tokens
/// their own text and confidence back when their alternatives show it and
/// each piece is whole text; otherwise it keeps the merged text and puts the
/// held-back part in front of every alternative, so each alternative still
/// reads as a replacement for the whole piece (a split emoji's alternatives
/// become other emoji). Tokens that never release text (end of turn) are
/// dropped.
#[derive(Default)]
struct TokenAssembler {
    alts: bool,
    pending: Vec<RawToken>,
}

impl TokenAssembler {
    fn push(&mut self, raw: RawToken, out: &mut Vec<TokenInfo>) {
        let bytes = raw.bytes();
        if bytes.is_empty() {
            self.pending.push(raw);
            return;
        }
        let mut held = std::mem::take(&mut self.pending);
        // Markers with no text of their own (end of turn) are never reported.
        held.retain(|h| h.own_bytes().is_none_or(|own| !own.is_empty()));
        if let Some(pieces) = split_held(&held, &raw) {
            for (tok, piece) in held.iter().chain(std::iter::once(&raw)).zip(pieces) {
                out.push(self.info(tok, piece, &[]));
            }
            return;
        }
        let prefix = match raw.own_bytes() {
            Some(own) if bytes.ends_with(own) => &bytes[..bytes.len() - own.len()],
            _ => &[][..],
        };
        out.push(self.info(&raw, String::from_utf8_lossy(bytes).into_owned(), prefix));
    }

    /// Forget held-back tokens (their text went somewhere not reported, like thinking).
    fn clear(&mut self) {
        self.pending.clear();
    }

    fn info(&self, raw: &RawToken, text: String, prefix: &[u8]) -> TokenInfo {
        let logprob = finite_logprob(raw.logprob);
        let mut alternatives = Vec::new();
        if self.alts {
            alternatives = raw
                .top_logprobs
                .iter()
                .map(|a| {
                    let mut b = prefix.to_vec();
                    b.extend_from_slice(a.bytes());
                    TokenAlt { text: String::from_utf8_lossy(&b).into_owned(), prob: prob(finite_logprob(a.logprob)) }
                })
                .collect();
            alternatives.sort_by(|a, b| b.prob.total_cmp(&a.prob));
        }
        TokenInfo { text, prob: prob(logprob), logprob, alternatives }
    }
}

/// The own texts of `held` and then `raw` when together they spell `raw`'s
/// text exactly and each is whole UTF-8 text.
fn split_held(held: &[RawToken], raw: &RawToken) -> Option<Vec<String>> {
    if held.is_empty() {
        return None;
    }
    let mut pieces = Vec::with_capacity(held.len() + 1);
    let mut rest = raw.bytes();
    for h in held {
        let own = h.own_bytes()?;
        rest = rest.strip_prefix(own)?;
        pieces.push(std::str::from_utf8(own).ok()?.to_string());
    }
    if rest.is_empty() || raw.own_bytes().is_some_and(|own| own != rest) {
        return None;
    }
    pieces.push(std::str::from_utf8(rest).ok()?.to_string());
    Some(pieces)
}

/// Removes and returns the longest start of `buf` that is whole UTF-8 text;
/// an incomplete character at the end stays in `buf`. Invalid bytes become
/// U+FFFD.
fn take_whole_text(buf: &mut Vec<u8>) -> String {
    let mut out = String::new();
    loop {
        match std::str::from_utf8(buf) {
            Ok(s) => {
                out.push_str(s);
                buf.clear();
                return out;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                out.push_str(&String::from_utf8_lossy(&buf[..valid]));
                match e.error_len() {
                    None => {
                        buf.drain(..valid);
                        return out;
                    }
                    Some(bad) => {
                        out.push('\u{FFFD}');
                        buf.drain(..valid + bad);
                    }
                }
            }
        }
    }
}

/// `/tokenize` with pieces: each piece is text, or a byte list when it is not
/// whole UTF-8 on its own. Bytes of a split character move to the piece that
/// completes it, so the pieces join back to the text.
fn parse_tokenize(body: &str) -> anyhow::Result<Vec<TokenPiece>> {
    #[derive(Deserialize)]
    struct Tokenized {
        tokens: Vec<Piece>,
    }
    #[derive(Deserialize)]
    struct Piece {
        id: i64,
        #[serde(default)]
        piece: Option<PieceText>,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum PieceText {
        Text(String),
        Bytes(Vec<u8>),
    }
    let parsed: Tokenized = serde_json::from_str(body)
        .with_context(|| format!("unexpected llama-server tokenize response: {}", snippet(body)))?;
    let mut out = Vec::with_capacity(parsed.tokens.len());
    let mut carry = Vec::new();
    for t in parsed.tokens {
        match t.piece {
            Some(PieceText::Text(s)) => carry.extend_from_slice(s.as_bytes()),
            Some(PieceText::Bytes(b)) => carry.extend_from_slice(&b),
            None => {}
        }
        out.push(TokenPiece { id: t.id, text: take_whole_text(&mut carry) });
    }
    if let (false, Some(last)) = (carry.is_empty(), out.last_mut()) {
        last.text.push_str(&String::from_utf8_lossy(&carry));
    }
    Ok(out)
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
    #[serde(default)]
    logprobs: Option<RawLogprobs>,
}

/// OpenAI-format `logprobs`: `{"content": [token, ...]}`.
#[derive(Deserialize, Default)]
struct RawLogprobs {
    #[serde(default)]
    content: Option<Vec<RawToken>>,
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
    #[serde(default)]
    logprobs: Option<RawLogprobs>,
}

/// Splits a byte stream into lines. Bytes are buffered until a full line
/// arrives, so lines and UTF-8 characters split across network chunks are
/// handled.
#[derive(Default)]
struct LineBuffer {
    buf: Vec<u8>,
}

impl LineBuffer {
    fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next complete line (with its line break), if one has arrived.
    fn next_line(&mut self) -> Option<String> {
        let end = self.buf.iter().position(|&b| b == b'\n')?;
        let line: Vec<u8> = self.buf.drain(..=end).collect();
        Some(String::from_utf8_lossy(&line).into_owned())
    }

    /// Whatever is left after the last line break (end of stream).
    fn rest(&mut self) -> Option<String> {
        if self.buf.is_empty() {
            return None;
        }
        let rest = std::mem::take(&mut self.buf);
        Some(String::from_utf8_lossy(&rest).into_owned())
    }
}

/// The JSON payload of one server-sent event line: `Ok(None)` for blank
/// lines, comments and other fields, an error for an `error:` line.
fn sse_data(line: &str) -> anyhow::Result<Option<&str>> {
    let line = line.trim();
    if let Some(err) = line.strip_prefix("error:") {
        bail!("llama-server stream error: {}", snippet(err));
    }
    Ok(line.strip_prefix("data:").map(str::trim))
}

/// Matches the tokens of one streamed piece of text to that text (see
/// `align_to_text`); tokens that do not spell it are kept as they are.
fn fit_tokens(tokens: Vec<TokenInfo>, text: &str) -> Vec<TokenInfo> {
    align_to_text(tokens, text).unwrap_or_else(|tokens| tokens)
}

/// Incremental parser for llama-server's chat server-sent events.
///
/// Per-token confidence comes attached to the chunk whose text the tokens
/// released. Tokens of thinking chunks are dropped; tokens of chunks without
/// text wait for the next answer chunk (see the module notes).
#[derive(Default)]
struct SseParser {
    lines: LineBuffer,
    result: ChatResult,
    reasoning: String,
    done: bool,
    tokens: TokenAssembler,
    /// Tokens from chunks without text, waiting for the next answer chunk.
    waiting: Vec<TokenInfo>,
}

impl SseParser {
    /// `alts`: report alternatives with each token.
    fn new(alts: bool) -> SseParser {
        SseParser { tokens: TokenAssembler { alts, ..Default::default() }, ..Default::default() }
    }

    /// Feed raw bytes. Returns true once `data: [DONE]` has been seen.
    fn push(
        &mut self,
        bytes: &[u8],
        on_delta: &mut (dyn FnMut(Delta) + Send),
        on_token: &mut (dyn FnMut(TokenInfo) + Send),
    ) -> anyhow::Result<bool> {
        self.lines.push(bytes);
        while !self.done {
            let Some(line) = self.lines.next_line() else {
                break;
            };
            self.line(&line, on_delta, on_token)?;
        }
        Ok(self.done)
    }

    /// End of stream: handle a last line without a newline and return the result.
    fn finish(
        mut self,
        on_delta: &mut (dyn FnMut(Delta) + Send),
        on_token: &mut (dyn FnMut(TokenInfo) + Send),
    ) -> anyhow::Result<ChatResult> {
        if !self.done
            && let Some(rest) = self.lines.rest()
        {
            self.line(&rest, on_delta, on_token)?;
        }
        if !self.done && self.result.finish_reason.is_none() {
            bail!("llama-server stream ended early (no finish reason, no [DONE])");
        }
        if !self.reasoning.is_empty() {
            self.result.reasoning = Some(self.reasoning);
        }
        Ok(self.result)
    }

    fn line(
        &mut self,
        line: &str,
        on_delta: &mut (dyn FnMut(Delta) + Send),
        on_token: &mut (dyn FnMut(TokenInfo) + Send),
    ) -> anyhow::Result<()> {
        let Some(data) = sse_data(line)? else {
            return Ok(());
        };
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
            let delta = choice.delta.unwrap_or_default();
            let raw = choice.logprobs.and_then(|l| l.content).unwrap_or_default();
            let reasoning = delta.reasoning_content.filter(|r| !r.is_empty());
            let content = delta.content.filter(|c| !c.is_empty());
            if let Some(r) = reasoning {
                self.reasoning.push_str(&r);
                on_delta(Delta::Reasoning(r));
                // Thinking tokens are not part of the answer.
                self.tokens.clear();
                self.waiting.clear();
            } else {
                let mut out = std::mem::take(&mut self.waiting);
                for r in raw {
                    self.tokens.push(r, &mut out);
                }
                match &content {
                    Some(c) => {
                        for t in fit_tokens(out, c) {
                            self.result.tokens.push(t.clone());
                            on_token(t);
                        }
                    }
                    None => self.waiting = out,
                }
            }
            if let Some(c) = content {
                self.result.content.push_str(&c);
                on_delta(Delta::Content(c));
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

/// One streamed event from /completion.
#[derive(Deserialize)]
struct RawCompletionChunk {
    #[serde(default)]
    content: String,
    #[serde(default)]
    completion_probabilities: Vec<RawToken>,
    #[serde(default)]
    stop: bool,
    #[serde(default)]
    tokens_predicted: Option<u32>,
    #[serde(default)]
    tokens_evaluated: Option<u32>,
    #[serde(default)]
    timings: Option<RawTimings>,
    #[serde(default)]
    error: Option<Value>,
}

/// Incremental parser for /completion's server-sent events (llama.cpp's own
/// format: no `[DONE]`, the last event has `"stop": true`).
#[derive(Default)]
struct CompletionParser {
    lines: LineBuffer,
    result: RawCompletion,
    done: bool,
    tokens: TokenAssembler,
    /// Tokens from events without text, waiting for the next text.
    waiting: Vec<TokenInfo>,
}

impl CompletionParser {
    /// `alts`: report alternatives with each token.
    fn new(alts: bool) -> CompletionParser {
        CompletionParser { tokens: TokenAssembler { alts, ..Default::default() }, ..Default::default() }
    }

    /// Feed raw bytes. Returns true once the last event has been seen.
    fn push(&mut self, bytes: &[u8], on_token: &mut (dyn FnMut(TokenInfo) + Send)) -> anyhow::Result<bool> {
        self.lines.push(bytes);
        while !self.done {
            let Some(line) = self.lines.next_line() else {
                break;
            };
            self.line(&line, on_token)?;
        }
        Ok(self.done)
    }

    fn finish(mut self, on_token: &mut (dyn FnMut(TokenInfo) + Send)) -> anyhow::Result<RawCompletion> {
        if !self.done
            && let Some(rest) = self.lines.rest()
        {
            self.line(&rest, on_token)?;
        }
        if !self.done {
            bail!("llama-server completion stream ended early (no stop event)");
        }
        Ok(self.result)
    }

    fn line(&mut self, line: &str, on_token: &mut (dyn FnMut(TokenInfo) + Send)) -> anyhow::Result<()> {
        let Some(data) = sse_data(line)? else {
            return Ok(());
        };
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let chunk: RawCompletionChunk = serde_json::from_str(data)
            .with_context(|| format!("bad completion event from llama-server: {}", snippet(data)))?;
        if let Some(err) = chunk.error {
            bail!("llama-server completion error: {}", snippet(&err.to_string()));
        }
        let mut out = std::mem::take(&mut self.waiting);
        for r in chunk.completion_probabilities {
            self.tokens.push(r, &mut out);
        }
        if chunk.content.is_empty() {
            self.waiting = out;
        } else {
            for t in fit_tokens(out, &chunk.content) {
                self.result.tokens.push(t.clone());
                on_token(t);
            }
            self.result.text.push_str(&chunk.content);
        }
        if let Some(n) = chunk.tokens_predicted {
            self.result.completion_tokens = n;
        }
        if let Some(n) = chunk.tokens_evaluated {
            self.result.prompt_tokens = n;
        }
        if let Some(t) = chunk.timings {
            self.result.decode_tps = t.predicted_per_second.map(|v| v as f32);
        }
        if chunk.stop {
            self.done = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(stream: &[u8], split_every: usize) -> (Vec<Delta>, anyhow::Result<ChatResult>) {
        let (deltas, _, out) = collect_tokens(stream, split_every, true);
        (deltas, out)
    }

    /// Feeds `stream` to a chat parser `split_every` bytes at a time; returns
    /// the deltas, the tokens passed to `on_token`, and the result.
    fn collect_tokens(
        stream: &[u8],
        split_every: usize,
        alts: bool,
    ) -> (Vec<Delta>, Vec<TokenInfo>, anyhow::Result<ChatResult>) {
        let mut deltas = Vec::new();
        let mut tokens = Vec::new();
        let mut on_delta = |d: Delta| deltas.push(d);
        let mut on_token = |t: TokenInfo| tokens.push(t);
        let mut parser = SseParser::new(alts);
        let mut result = Ok(());
        for piece in stream.chunks(split_every) {
            match parser.push(piece, &mut on_delta, &mut on_token) {
                Ok(true) => break,
                Ok(false) => {}
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let out = result.and_then(|_| parser.finish(&mut on_delta, &mut on_token));
        (deltas, tokens, out)
    }

    /// Feeds `stream` to a /completion parser `split_every` bytes at a time.
    fn collect_completion(stream: &[u8], split_every: usize) -> (Vec<TokenInfo>, anyhow::Result<RawCompletion>) {
        let mut tokens = Vec::new();
        let mut on_token = |t: TokenInfo| tokens.push(t);
        let mut parser = CompletionParser::new(true);
        let mut result = Ok(());
        for piece in stream.chunks(split_every) {
            match parser.push(piece, &mut on_token) {
                Ok(true) => break,
                Ok(false) => {}
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let out = result.and_then(|_| parser.finish(&mut on_token));
        (tokens, out)
    }

    /// A token entry in llama-server's format: `text` released, own `id`, and
    /// alternatives `(id, own text, logprob)`.
    fn tok(id: i64, text: &str, logprob: f64, alts: &[(i64, &str, f64)]) -> Value {
        json!({
            "id": id,
            "token": text,
            "bytes": text.as_bytes(),
            "logprob": logprob,
            "top_logprobs": alts
                .iter()
                .map(|(id, t, lp)| json!({"id": id, "token": t, "bytes": t.as_bytes(), "logprob": lp}))
                .collect::<Vec<_>>(),
        })
    }

    fn raw_tokens(v: Value) -> Vec<RawToken> {
        serde_json::from_value(v).unwrap()
    }

    fn texts(tokens: &[TokenInfo]) -> Vec<&str> {
        tokens.iter().map(|t| t.text.as_str()).collect()
    }

    fn chat_chunk(delta: Value, tokens: Value) -> String {
        format!(
            "data: {}\n\n",
            json!({"choices": [{"index": 0, "finish_reason": null, "delta": delta, "logprobs": {"content": tokens}}]})
        )
    }

    #[test]
    fn body_carries_dials_and_logprobs() {
        let opts = ChatOptions {
            max_tokens: Some(64),
            temperature: Some(0.5),
            sampling: SamplingParams {
                temperature: Some(1.0),
                top_p: Some(0.9),
                top_k: Some(1),
                min_p: Some(0.05),
                repeat_penalty: Some(1.1),
                presence_penalty: Some(0.5),
                seed: Some(42),
                max_tokens: Some(128),
                thinking: super::super::sampling::ThinkingMode::On,
            },
            top_logprobs: Some(3),
            ..Default::default()
        };
        for stream in [false, true] {
            let body = request_body(&[ChatMessage::user("hi")], &opts, stream).unwrap();
            assert_eq!(body["temperature"], json!(1.0), "the dial wins over opts.temperature");
            assert_eq!(body["max_tokens"], json!(128), "the dial wins over opts.max_tokens");
            assert_eq!(body["top_p"], json!(0.9f32));
            assert_eq!(body["top_k"], json!(1));
            assert_eq!(body["min_p"], json!(0.05f32));
            assert_eq!(body["repeat_penalty"], json!(1.1f32));
            assert_eq!(body["presence_penalty"], json!(0.5));
            assert_eq!(body["seed"], json!(42));
            assert_eq!(body["logprobs"], json!(true));
            assert_eq!(body["top_logprobs"], json!(3));
            assert!(body.get("chat_template_kwargs").is_none(), "sampling.thinking is the caller's to map");
        }
        // Unset dials fall back to the plain options.
        let plain = ChatOptions { max_tokens: Some(8), temperature: Some(0.2), ..Default::default() };
        let body = request_body(&[], &plain, false).unwrap();
        assert_eq!(body["temperature"], json!(0.2f32));
        assert_eq!(body["max_tokens"], json!(8));
        for key in ["top_p", "top_k", "min_p", "repeat_penalty", "presence_penalty", "seed", "logprobs", "top_logprobs"] {
            assert!(body.get(key).is_none(), "{key} is not sent unless set");
        }
        // Some(0): ask for 1 (the server sends nothing for 0) and drop it.
        let zero = ChatOptions { top_logprobs: Some(0), ..Default::default() };
        let body = request_body(&[], &zero, false).unwrap();
        assert_eq!(body["top_logprobs"], json!(1));
        assert!(!wants_alternatives(Some(0)) && wants_alternatives(Some(2)) && !wants_alternatives(None));
    }

    #[test]
    fn completion_body_from_dials() {
        let dials = SamplingParams { temperature: Some(0.0), top_k: Some(1), seed: Some(7), max_tokens: Some(20), ..Default::default() };
        let body = completion_body("<|im_start|>assistant\nMy", &dials, Some(5));
        assert_eq!(body["prompt"], json!("<|im_start|>assistant\nMy"));
        assert_eq!(body["stream"], json!(true));
        assert_eq!(body["n_predict"], json!(20));
        assert_eq!(body["temperature"], json!(0.0));
        assert_eq!(body["top_k"], json!(1));
        assert_eq!(body["seed"], json!(7));
        assert_eq!(body["n_probs"], json!(5));
        assert!(body.get("max_tokens").is_none());
        let bare = completion_body("x", &SamplingParams::default(), None);
        let keys: Vec<&String> = bare.as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), 3, "only prompt, stream, cache_prompt: {keys:?}");
    }

    #[test]
    fn plain_chat_keeps_only_the_answer_tokens() {
        // Thinking on: logprobs cover the thinking, the end-of-thinking marker,
        // the blank line, the answer and the end-of-turn marker.
        let raw = json!([
            tok(1, "Paris", -0.1, &[(1, "Paris", -0.1)]),
            tok(2, " it", -0.2, &[(2, " it", -0.2)]),
            tok(3, " is", -0.2, &[(3, " is", -0.2)]),
            tok(4, "</think>", 0.0, &[(4, "</think>", 0.0)]),
            tok(5, "\n\n", -0.001, &[(5, "\n\n", -0.001)]),
            tok(6, "Paris", -0.011, &[(6, "Paris", -0.011), (7, "Par", -5.36), (8, "The", -6.0)]),
            tok(9, ".", -0.5, &[(9, ".", -0.5)]),
            tok(10, "", -0.015, &[(10, "", -0.015), (9, ".", -4.3)]),
        ]);
        let body = json!({
            "choices": [{"message": {"content": "Paris.", "reasoning_content": "Paris it is"},
                          "finish_reason": "stop", "logprobs": {"content": raw}}],
        });
        let r = parse_chat_response(&body.to_string(), Some(3)).unwrap();
        assert_eq!(texts(&r.tokens), ["Paris", "."]);
        let first = &r.tokens[0];
        assert!((first.prob - (-0.011f32).exp()).abs() < 1e-6);
        assert_eq!(first.logprob, -0.011);
        let alts: Vec<&str> = first.alternatives.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(alts, ["Paris", "Par", "The"], "best first");
        // No logprobs asked: no tokens even if the server sent some.
        assert!(parse_chat_response(&body.to_string(), None).unwrap().tokens.is_empty());
        // Some(0): confidence without alternatives.
        assert!(parse_chat_response(&body.to_string(), Some(0)).unwrap().tokens.iter().all(|t| t.alternatives.is_empty()));
    }

    #[test]
    fn answer_tokens_cut_at_the_answer_edges() {
        // A token straddling the start of the answer is cut, and so are its
        // alternatives that share the cut part.
        let raw = raw_tokens(json!([
            tok(1, "ok</think>", -0.1, &[]),
            tok(2, "\n\nHi", -0.3, &[(2, "\n\nHi", -0.3), (3, "\n\nHello", -1.5), (4, "Yo", -3.0)]),
            tok(5, " there!!", -0.2, &[(5, " there!!", -0.2)]),
        ]));
        let tokens = answer_tokens(raw, "Hi there", true);
        assert_eq!(texts(&tokens), ["Hi", " there"]);
        let alts: Vec<&str> = tokens[0].alternatives.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(alts, ["Hi", "Hello", "Yo"]);
        // Text the tokens do not spell: the tokens after the thinking.
        let raw = raw_tokens(json!([
            tok(1, "</think>", 0.0, &[]),
            tok(2, "\n\n", 0.0, &[]),
            tok(3, "A", -0.1, &[]),
        ]));
        assert_eq!(texts(&answer_tokens(raw, "something else", false)), ["A"]);
    }

    #[test]
    fn held_back_tokens_get_their_own_text_back() {
        // A possible stop word held "Paris" back: its token comes with no text
        // and the next token releases "Paris is".
        let mut asm = TokenAssembler { alts: true, ..Default::default() };
        let mut out = Vec::new();
        for r in raw_tokens(json!([
            {"id": 57590, "token": "", "bytes": [], "logprob": -0.021,
             "top_logprobs": [{"id": 57590, "token": "Paris", "bytes": b"Paris", "logprob": -0.021},
                              {"id": 37436, "token": "Repeat", "bytes": b"Repeat", "logprob": -4.0}]},
            {"id": 369, "token": "Paris is", "bytes": b"Paris is", "logprob": -0.001,
             "top_logprobs": [{"id": 369, "token": " is", "bytes": b" is", "logprob": -0.001},
                              {"id": 11, "token": ",", "bytes": b",", "logprob": -7.0}]},
        ])) {
            asm.push(r, &mut out);
        }
        assert_eq!(texts(&out), ["Paris", " is"]);
        assert_eq!(out[0].logprob, -0.021);
        assert_eq!(out[1].alternatives[1].text, ",");

        // Not recoverable (the held token is missing): one merged token whose
        // alternatives carry the held-back part.
        let mut out = Vec::new();
        asm.push(
            raw_tokens(json!([{"id": 369, "token": " Paris is", "bytes": b" Paris is", "logprob": -0.001,
              "top_logprobs": [{"id": 369, "token": " is", "bytes": b" is", "logprob": -0.001},
                               {"id": 11, "token": ",", "bytes": b",", "logprob": -7.0}]}]))
            .remove(0),
            &mut out,
        );
        assert_eq!(texts(&out), [" Paris is"]);
        let alts: Vec<&str> = out[0].alternatives.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(alts, [" Paris is", " Paris,"]);
    }

    #[test]
    fn split_characters_keep_whole_alternatives() {
        // An emoji split over tokens: the server reports the completing token
        // with the whole emoji; its own bytes (and its alternatives') are the
        // last byte only.
        let mut asm = TokenAssembler { alts: true, ..Default::default() };
        let mut out = Vec::new();
        asm.push(
            raw_tokens(json!([{"id": 105, "token": "🧬", "bytes": "🧬".as_bytes(), "logprob": -0.0001,
              "top_logprobs": [{"id": 105, "token": "\u{FFFD}", "bytes": [172], "logprob": -0.0001},
                               {"id": 102, "token": "\u{FFFD}", "bytes": [169], "logprob": -12.7},
                               {"id": 9, "token": "", "bytes": [233, 177], "logprob": -13.0}]}]))
            .remove(0),
            &mut out,
        );
        assert_eq!(texts(&out), ["🧬"]);
        let alts: Vec<&str> = out[0].alternatives.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(alts[0], "🧬");
        assert_eq!(alts[1], "🧩", "the held-back bytes complete the alternative");
        assert!(alts[2].contains('\u{FFFD}'), "an incomplete alternative stays visible: {:?}", alts[2]);
        // End-of-turn markers with no text are never reported.
        let mut out = Vec::new();
        asm.push(raw_tokens(json!([tok(10, "", -0.01, &[(10, "", -0.01)])])).remove(0), &mut out);
        asm.push(raw_tokens(json!([tok(11, "Next", -0.2, &[(11, "Next", -0.2)])])).remove(0), &mut out);
        assert_eq!(texts(&out), ["Next"]);
        assert_eq!(out[0].logprob, -0.2);
    }

    #[test]
    fn missing_or_infinite_logprobs_stay_finite() {
        let mut asm = TokenAssembler { alts: true, ..Default::default() };
        let mut out = Vec::new();
        asm.push(
            raw_tokens(json!([{"id": 1, "token": "a", "logprob": null,
                                "top_logprobs": [{"id": 2, "token": "b", "logprob": null}]}]))
            .remove(0),
            &mut out,
        );
        assert_eq!(out[0].prob, 0.0);
        assert!(out[0].logprob.is_finite());
        assert_eq!(out[0].alternatives[0].text, "b", "no bytes: the token text");
        assert!(serde_json::to_string(&out[0]).is_ok());
    }

    #[test]
    fn streamed_tokens_follow_the_answer_across_any_chunk_boundary() {
        let stream = [
            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":null},\"index\":0}]}\n\n".to_string(),
            chat_chunk(json!({"reasoning_content": "Hm"}), json!([tok(1, "Hm", -0.5, &[(1, "Hm", -0.5)])])),
            // A thinking token held back, then dropped with the thinking.
            chat_chunk(json!({}), json!([{"id": 2, "token": "", "bytes": [], "logprob": -0.1, "top_logprobs": []}])),
            chat_chunk(json!({"reasoning_content": "m."}), json!([tok(3, "m.", -0.1, &[(3, "m.", -0.1)])])),
            // Answer, with a held-back word released by the next token.
            chat_chunk(
                json!({}),
                json!([{"id": 4, "token": "", "bytes": [], "logprob": -0.02,
                        "top_logprobs": [{"id": 4, "token": "Héllo", "bytes": "Héllo".as_bytes(), "logprob": -0.02}]}]),
            ),
            chat_chunk(
                json!({"content": "Héllo,"}),
                json!([{"id": 5, "token": "Héllo,", "bytes": "Héllo,".as_bytes(), "logprob": -0.3,
                        "top_logprobs": [{"id": 5, "token": ",", "bytes": b",", "logprob": -0.3},
                                         {"id": 6, "token": "!", "bytes": b"!", "logprob": -1.4}]}]),
            ),
            chat_chunk(json!({"content": " wörld 🌍"}), json!([tok(7, " wörld 🌍", -0.7, &[(7, " wörld 🌍", -0.7)])])),
            "data: {\"choices\":[{\"delta\":{},\"index\":0,\"finish_reason\":\"stop\"}]}\n\n".to_string(),
            "data: [DONE]\n\n".to_string(),
        ]
        .concat();
        for split in [1, 2, 3, 7, 64, stream.len()] {
            let (deltas, streamed, result) = collect_tokens(stream.as_bytes(), split, true);
            let result = result.unwrap_or_else(|e| panic!("split {split}: {e:#}"));
            assert_eq!(result.content, "Héllo, wörld 🌍");
            assert_eq!(result.reasoning.as_deref(), Some("Hmm."));
            assert_eq!(deltas.len(), 4);
            assert_eq!(texts(&streamed), ["Héllo", ",", " wörld 🌍"], "split {split}");
            assert_eq!(streamed, result.tokens, "on_token saw every result token");
            assert_eq!(result.tokens.iter().map(|t| t.text.as_str()).collect::<String>(), result.content);
            assert_eq!(result.tokens[1].alternatives[1].text, "!");
        }
        // Without alternatives.
        let (_, streamed, _) = collect_tokens(stream.as_bytes(), 9, false);
        assert!(streamed.iter().all(|t| t.alternatives.is_empty()));
    }

    #[test]
    fn completion_stream_parses_tokens_and_timings() {
        let ev = |content: &str, probs: Value, extra: Value| {
            let mut v = json!({"index": 0, "content": content, "stop": false, "completion_probabilities": probs});
            for (k, val) in extra.as_object().unwrap() {
                v[k] = val.clone();
            }
            format!("data: {v}\n\n")
        };
        let stream = [
            ev(" apple", json!([tok(1, " apple", -1.375, &[(1, " apple", -1.375), (2, " **", -1.57)])]), json!({})),
            // A split character: no text yet, then released whole.
            ev("", json!([]), json!({})),
            ev(" 🍎", json!([{"id": 3, "token": " 🍎", "bytes": " 🍎".as_bytes(), "logprob": -0.5,
                              "top_logprobs": [{"id": 3, "token": "", "bytes": [142], "logprob": -0.5}]}]), json!({})),
            ev("", json!([tok(4, "", -0.02, &[(4, "", -0.02)])]), json!({})),
            ev("", json!([]), json!({"stop": true, "tokens_predicted": 4, "tokens_evaluated": 29,
                                     "timings": {"prompt_per_second": 237.2, "predicted_per_second": 54.5}})),
        ]
        .concat();
        for split in [1, 5, 13, stream.len()] {
            let (streamed, result) = collect_completion(stream.as_bytes(), split);
            let result = result.unwrap_or_else(|e| panic!("split {split}: {e:#}"));
            assert_eq!(result.text, " apple 🍎");
            assert_eq!(texts(&streamed), [" apple", " 🍎"]);
            assert_eq!(streamed, result.tokens);
            assert_eq!(result.tokens[0].alternatives[1].text, " **");
            assert_eq!(result.tokens[1].alternatives[0].text, " 🍎");
            assert_eq!(result.prompt_tokens, 29);
            assert_eq!(result.completion_tokens, 4);
            assert_eq!(result.decode_tps, Some(54.5));
        }
        let (_, result) = collect_completion(ev("cut", json!([]), json!({})).as_bytes(), 4);
        assert!(result.unwrap_err().to_string().contains("ended early"));
        let (_, result) = collect_completion(b"data: {\"error\":{\"message\":\"no slot\"}}\n\n", 7);
        assert!(result.unwrap_err().to_string().contains("no slot"));
    }

    #[test]
    fn tokenize_pieces_join_back() {
        let body = r#"{"tokens":[{"id":1743,"piece":"Un"},{"id":30754,"piece":"belie"},{"id":85098,"piece":"vably"},{"id":10838,"piece":[32,240,159]},{"id":100,"piece":[167]},{"id":105,"piece":[172]},{"id":91603,"piece":" naï"},{"id":571,"piece":"ve"}]}"#;
        let pieces = parse_tokenize(body).unwrap();
        let t: Vec<&str> = pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(t, ["Un", "belie", "vably", " ", "", "🧬", " naï", "ve"]);
        assert_eq!(pieces[5].id, 105);
        assert_eq!(t.concat(), "Unbelievably 🧬 naïve");
        // A character cut off at the end and invalid bytes show as U+FFFD.
        let pieces = parse_tokenize(r#"{"tokens":[{"id":1,"piece":"a"},{"id":2,"piece":[255,98]},{"id":3,"piece":[240,159]}]}"#).unwrap();
        let t: Vec<&str> = pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(t, ["a", "\u{FFFD}b", "\u{FFFD}"]);
        assert!(parse_tokenize("{\"oops\":1}").is_err());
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
