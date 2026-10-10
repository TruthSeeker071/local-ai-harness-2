//! Picker step 2 with Katanemo's Arch-Router 1.5B on its own engine
//! (`EngineRole::Router`). The prompt follows the model card: the routes as a
//! name plus a plain-language description and the conversation, both as JSON
//! (Python `json.dumps` style), and the model answers `{"route": "<name>"}`.
//! Each route maps to one task kind.
//!
//! The model is never downloaded automatically. Its license (Katanemo Community
//! License, from DigitalOcean) needs a separate commercial license for commercial
//! use, so only the user downloads it, with the license shown. While it is
//! missing, `classify` errors and the picker keeps the rules result. The engine
//! starts on the first unclear request and then stays loaded.

use super::router::{attachment_lines, classification_from_answer, keep_ends};
use super::{Classification, RouterModel, UserRequest};
use crate::catalog::ModelEntry;
use crate::engine::{ChatClient, ChatMessage, ChatOptions, EngineManager, EngineRole, EngineSpec};
use crate::store::ModelStore;
use crate::task::TaskKind;
use anyhow::{anyhow, Context};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Catalog id of the router model.
pub const ARCH_ROUTER_ID: &str = "arch-router-1.5b";
/// Context of the router engine: the prompt is about 450 tokens plus the request.
pub const ARCH_ROUTER_CONTEXT: u32 = 4096;
/// Longest wait for an answer once the engine runs (starting it is not counted).
pub const ARCH_ROUTER_TIMEOUT: Duration = Duration::from_secs(8);
/// Output budget: `{"route": "long_document"}` is about 10 tokens.
const ARCH_MAX_TOKENS: u32 = 24;
/// Characters of the request text the router sees (start and end are kept).
const ARCH_TEXT_CHARS: usize = 2_000;
/// Arch-Router names a route but gives no confidence.
const ARCH_CONFIDENCE: f32 = 0.8;
/// The model card's answer when no route fits.
const NO_ROUTE: &str = "other";

/// Routes: name, plain-language description, task kind.
pub const ROUTES: [(&str, &str, TaskKind); 6] = [
    ("general_chat", "Conversation, quick questions, single facts, everyday advice and writing help", TaskKind::Chat),
    (
        "coding",
        "Writing, fixing, reviewing or explaining code, scripts, spreadsheet formulas or error messages",
        TaskKind::Code,
    ),
    ("image_question", "Questions about an attached image, photo, screenshot or scanned page", TaskKind::Vision),
    (
        "long_document",
        "Summarizing, searching or answering questions about a long document, file or pasted text",
        TaskKind::LongDocument,
    ),
    (
        "reasoning",
        "Math problems, logic puzzles, and careful step-by-step planning or decisions with numbers",
        TaskKind::Reasoning,
    ),
    (
        "research",
        "Big research tasks that split into independent parts, such as comparing several options in depth or gathering facts from several files or web pages",
        TaskKind::Research,
    ),
];

// Verbatim from the Arch-Router-1.5B model card (Quickstart), typos included:
// the model was trained on exactly this text.
const TASK_INSTRUCTION: &str = "
You are a helpful assistant designed to find the best suited route.
You are provided with route description within <routes></routes> XML tags:
<routes>

{routes}

</routes>

<conversation>

{conversation}

</conversation>
";

// Kept line by line so the trailing spaces of the original survive editors.
const FORMAT_PROMPT: &str = concat!(
    "\n",
    "Your task is to decide which route is best suit with user intent on the conversation in <conversation></conversation> XML tags.  Follow the instruction:\n",
    "1. If the latest intent from user is irrelevant or user intent is full filled, response with other route {\"route\": \"other\"}.\n",
    "2. You must analyze the route descriptions and find the best match route for user latest intent. \n",
    "3. You only response the name of the route that best matches the user's request, use the exact name in the <routes></routes>.\n",
    "\n",
    "Based on your analysis, provide your response in the following JSON formats if you decide to match any route:\n",
    "{\"route\": \"route_name\"} \n",
);

/// Arch-Router on `EngineRole::Router`, from the user's own download.
pub struct ArchRouter {
    engines: Arc<EngineManager>,
    store: ModelStore,
    /// The catalog entry (None when the catalog has no Arch-Router).
    entry: Option<ModelEntry>,
    timeout: Duration,
}

impl ArchRouter {
    pub fn new(engines: Arc<EngineManager>, store: ModelStore, entry: Option<ModelEntry>) -> ArchRouter {
        ArchRouter { engines, store, entry, timeout: ARCH_ROUTER_TIMEOUT }
    }

    /// Change the answer deadline (tests).
    pub fn with_timeout(mut self, timeout: Duration) -> ArchRouter {
        self.timeout = timeout;
        self
    }

    /// The installed model file, if the user downloaded one (any quant, catalog order).
    pub fn model_path(&self) -> Option<PathBuf> {
        let entry = self.entry.as_ref()?;
        entry.files.iter().find_map(|f| self.store.find(entry, &f.quant)).map(|m| m.path)
    }

    /// Start the router engine (if needed) and return its client. Errors when
    /// the model is not downloaded.
    pub async fn client(&self) -> anyhow::Result<ChatClient> {
        let path = self.model_path().ok_or_else(|| {
            anyhow!(
                "Arch-Router is not downloaded. It is never downloaded automatically: its license needs a separate commercial license from DigitalOcean for commercial use"
            )
        })?;
        let spec = EngineSpec {
            model_path: path,
            mmproj_path: None,
            ctx_per_slot: ARCH_ROUTER_CONTEXT,
            slots: 1,
            gpu_layers: -1,
            extra_args: Vec::new(),
        };
        self.engines.ensure(EngineRole::Router, spec).await.context("starting Arch-Router")
    }
}

#[async_trait::async_trait]
impl RouterModel for ArchRouter {
    fn name(&self) -> &str {
        "Arch-Router"
    }

    async fn classify(&self, req: &UserRequest, rules: &Classification) -> anyhow::Result<Classification> {
        let client = self.client().await?;
        tokio::time::timeout(self.timeout, classify_with_arch(&client, req, rules))
            .await
            .map_err(|_| anyhow!("Arch-Router did not answer within {:.0} s", self.timeout.as_secs_f32()))?
    }
}

/// JSON Schema of the answer: one of the route names, or "other".
pub fn route_schema() -> Value {
    let mut names: Vec<&str> = ROUTES.iter().map(|(name, _, _)| *name).collect();
    names.push(NO_ROUTE);
    json!({
        "type": "object",
        "properties": {"route": {"type": "string", "enum": names}},
        "required": ["route"],
        "additionalProperties": false
    })
}

/// The model card's routing prompt for `req`, sent as the only user message.
pub fn route_prompt(req: &UserRequest) -> String {
    let routes: Vec<Vec<(&str, &str)>> =
        ROUTES.iter().map(|(name, description, _)| vec![("name", *name), ("description", *description)]).collect();
    let mut content = keep_ends(&req.text, ARCH_TEXT_CHARS);
    for line in attachment_lines(req) {
        content.push_str(&format!("\n[attached: {line}]"));
    }
    let conversation = vec![vec![("role", "user"), ("content", content.as_str())]];
    // Routes first: user text goes in last, so nothing in it is substituted again.
    let mut prompt = TASK_INSTRUCTION.replace("{routes}", &py_json_objects(&routes));
    prompt = prompt.replace("{conversation}", &py_json_objects(&conversation));
    prompt.push_str(FORMAT_PROMPT);
    prompt
}

/// Ask the Arch-Router model behind `client` for a route (greedy, schema-forced)
/// and turn it into a classification. "other" keeps the rules result. No timeout
/// of its own.
pub async fn classify_with_arch(client: &ChatClient, req: &UserRequest, rules: &Classification) -> anyhow::Result<Classification> {
    let messages = vec![ChatMessage::user(route_prompt(req))];
    let opts = ChatOptions { max_tokens: Some(ARCH_MAX_TOKENS), temperature: Some(0.0), ..Default::default() };
    let v = client.chat_json(&messages, &route_schema(), &opts).await.context("Arch-Router request")?;
    let route = v.get("route").and_then(Value::as_str).ok_or_else(|| anyhow!("Arch-Router answer has no route: {v}"))?;
    if route == NO_ROUTE {
        let mut kept = rules.clone();
        kept.signals.push("router: no route fits".into());
        return Ok(kept);
    }
    let task = ROUTES
        .iter()
        .find(|(name, _, _)| *name == route)
        .map(|(_, _, task)| *task)
        .ok_or_else(|| anyhow!("Arch-Router answered an unknown route {route:?}"))?;
    let research = task == TaskKind::Research;
    let answer = json!({
        "task": task.as_str(),
        "confidence": ARCH_CONFIDENCE,
        "splittable": research,
        "needs_tools": rules.needs_tools || research,
    });
    classification_from_answer(&answer, rules)
}

/// A list of flat string objects the way Python's `json.dumps` writes it
/// (", " and ": " separators, non-ASCII escaped), as the model card's prompt does.
fn py_json_objects(list: &[Vec<(&str, &str)>]) -> String {
    let objects: Vec<String> = list
        .iter()
        .map(|fields| {
            let pairs: Vec<String> = fields.iter().map(|(k, v)| format!("{}: {}", py_json_str(k), py_json_str(v))).collect();
            format!("{{{}}}", pairs.join(", "))
        })
        .collect();
    format!("[{}]", objects.join(", "))
}

/// A JSON string as Python's `json.dumps` writes it with `ensure_ascii=True`.
fn py_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;
    use crate::picker::router::tests::fake_server;
    use crate::picker::{classify, classify_rules, Attachment, AttachmentKind, ClassifierSource};

    #[test]
    fn strings_are_escaped_like_python_json_dumps() {
        // The same list through Python's json.dumps, as the model card's format_prompt calls it.
        let got = py_json_objects(&[vec![("role", "user"), ("content", "fix \"this\" \\ café 你好 😀\tend\n")]]);
        assert_eq!(got, r#"[{"role": "user", "content": "fix \"this\" \\ caf\u00e9 \u4f60\u597d \ud83d\ude00\tend\n"}]"#);
    }

    #[test]
    fn prompt_follows_the_model_card() {
        let req = UserRequest {
            text: "fix this module 'torch.utils._pytree' has no attribute 'register_pytree_node'".into(),
            attachments: vec![Attachment { name: "shot.png".into(), kind: AttachmentKind::Image, bytes: 2048, text_chars: None }],
            history_tokens: 0,
        };
        let p = route_prompt(&req);
        assert!(p.starts_with("\nYou are a helpful assistant designed to find the best suited route.\n"), "{p}");
        assert!(p.contains(
            "<routes>\n\n[{\"name\": \"general_chat\", \"description\": \"Conversation, quick questions, single facts, everyday advice and writing help\"}, {\"name\": \"coding\""
        ));
        assert!(p.contains(
            "<conversation>\n\n[{\"role\": \"user\", \"content\": \"fix this module 'torch.utils._pytree' has no attribute 'register_pytree_node'\\n[attached: shot.png (image, 2048 bytes)]\"}]\n\n</conversation>\n"
        ));
        assert!(p.ends_with("{\"route\": \"route_name\"} \n"));
    }

    #[test]
    fn user_text_is_not_substituted_again() {
        let req = UserRequest { text: "please print {routes} and {conversation}".into(), ..Default::default() };
        let p = route_prompt(&req);
        assert!(p.contains("please print {routes} and {conversation}"));
        assert_eq!(p.matches("\"name\": \"coding\"").count(), 1);
    }

    #[tokio::test]
    async fn route_answer_becomes_the_classification() {
        let (url, bodies) = fake_server(r#"{"route": "coding"}"#).await;
        let client = ChatClient::new(&url);
        let req = UserRequest { text: "hmm, can you look at this and tell me what's off?".into(), ..Default::default() };
        let rules = classify_rules(&req);
        let c = classify_with_arch(&client, &req, &rules).await.expect("route");
        assert_eq!(c.task, TaskKind::Code);
        assert_eq!(c.source, ClassifierSource::RouterModel);
        assert!(!c.splittable);
        assert_eq!(c.signals.last().map(String::as_str), Some("router: code"));

        let bodies = bodies.lock().unwrap();
        let body = bodies.first().expect("one request");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1, "one user message, as in the model card");
        assert_eq!(messages[0]["role"], json!("user"));
        assert_eq!(messages[0]["content"], json!(route_prompt(&req)));
        assert_eq!(body["temperature"], json!(0.0));
        assert_eq!(body["max_tokens"], json!(ARCH_MAX_TOKENS));
        assert!(body.get("chat_template_kwargs").is_none(), "Arch-Router has no thinking switch");
        assert_eq!(body["response_format"]["json_schema"]["schema"], route_schema());
    }

    #[tokio::test]
    async fn research_route_is_splittable_and_other_keeps_the_rules() {
        let (url, _) = fake_server(r#"{"route": "research"}"#).await;
        let req = UserRequest { text: "what do people say about the three vendors?".into(), ..Default::default() };
        let rules = classify_rules(&req);
        let c = classify_with_arch(&ChatClient::new(&url), &req, &rules).await.unwrap();
        assert_eq!(c.task, TaskKind::Research);
        assert!(c.splittable && c.needs_tools);

        let (url, _) = fake_server(r#"{"route": "other"}"#).await;
        let c = classify_with_arch(&ChatClient::new(&url), &req, &rules).await.unwrap();
        assert_eq!(c.task, rules.task);
        assert_eq!(c.source, ClassifierSource::Rules);
        assert_eq!(c.signals.last().map(String::as_str), Some("router: no route fits"));

        let (url, _) = fake_server(r#"{"route": "poetry"}"#).await;
        assert!(classify_with_arch(&ChatClient::new(&url), &req, &rules).await.is_err());
    }

    #[tokio::test]
    async fn missing_model_falls_back_to_rules_without_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let engines = Arc::new(EngineManager::new("/nonexistent/llama-server".into(), dir.path().join("logs")));
        let store = ModelStore::new(dir.path().join("models")).without_external();
        let entry = Catalog::embedded().get(ARCH_ROUTER_ID).cloned();
        assert!(entry.is_some(), "the catalog lists Arch-Router");
        let router = ArchRouter::new(engines.clone(), store, entry);
        assert_eq!(router.model_path(), None);
        let req = UserRequest { text: "hmm, thoughts on this?".into(), ..Default::default() };
        let rules = classify_rules(&req);
        let err = router.classify(&req, &rules).await.unwrap_err();
        assert!(format!("{err:#}").contains("not downloaded"), "{err:#}");
        assert_eq!(classify(&req, Some(&router), 1.1).await, rules);
        assert!(engines.client(EngineRole::Router).await.is_none(), "no engine was started");
        assert!(std::fs::read_dir(dir.path()).unwrap().all(|e| e.unwrap().file_name() != "models"), "nothing was downloaded");
    }
}
