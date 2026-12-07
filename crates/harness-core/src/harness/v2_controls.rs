//! Version 2 facade: controls, what-if previews, the prompt and token X-ray
//! inside `respond`, tokenizer and next-word views, and branching an answer
//! from a chosen word.
//!
//! The step builders here turn the facade's decisions into the plain-language
//! timeline of the X-ray ("Checked this Mac", "Chose a model", ...). Every
//! summary is one sentence a non-engineer can read; numbers and technical names
//! go into the details.

use super::{
    engine_spec, task_noun, unique_ids, Decision, EventSink, Force, Harness, HarnessEvent, ImageInput, Reply,
    RespondRequest, MIN_ANSWER_ROOM, THINKING_ROOM,
};
use crate::agents::{self, TeamMode as PlanMode, TeamPlan};
use crate::catalog::{Catalog, ModelEntry, ModelFile};
use crate::controls::{self, Assistant, Change, Controls, DialSetting, InvalidControls, MemoryNote, TeamPrefs};
use crate::engine::sampling::{SamplingParams, ThinkingMode, TokenAlt, TokenInfo, TokenPiece};
use crate::engine::{ChatClient, ChatMessage, Content, EngineRole, MsgRole};
use crate::hardware::{self, HardwareSnapshot, PowerSource, ThermalState};
use crate::memory;
use crate::picker::{self, rules, Classification, ClassifierSource, Pick, PickContext, PickError, UserRequest};
use crate::prompt::{self, BuiltPrompt, PromptInput};
use crate::task::TaskKind;
use crate::trace::{
    AppliedDial, Detail, EngineXray, MemoryXray, PromptPart, PromptPartKind, PromptXray, Scoreboard, StepKind,
    TokenXray, Trace, TraceStep,
};
use anyhow::anyhow;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

/// Alternatives requested per token for the word-by-word X-ray.
pub(super) const XRAY_TOP_N: u32 = 5;

/// Context for an engine started only to tokenize or show next words.
const PROBE_CONTEXT: u32 = 8_192;

/// Label of the prompt part that stands for an attached picture.
const PICTURE_LABEL: &str = "Picture: ";

/// What the harness would do for a message under some controls, without running anything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WhatIf {
    pub classification: Classification,
    pub scoreboard: Scoreboard,
    pub pick: Option<Pick>,
    pub team: Option<TeamPlan>,
    /// One plain sentence: "A coding question would use Qwen 3.6 27B (was Qwen 3.5 9B)".
    pub summary: String,
    /// A model that is not downloaded and would be picked instead of `pick`
    /// if it were (`pick` is what would really answer now).
    #[serde(default)]
    pub if_downloaded: Option<BetterDownload>,
}

/// A better pick that needs a download first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BetterDownload {
    pub model_id: String,
    pub name: String,
    /// Download size of its default file.
    pub bytes: u64,
}

/// Rewrite an answer from a chosen word.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BranchRequest {
    /// The original message, with its history, assistant and overrides.
    pub request: RespondRequest,
    /// The answer text up to and including the replacement word.
    pub answer_prefix: String,
    /// The model that wrote the original answer (the branch uses the same one).
    pub model_id: String,
    #[serde(default)]
    pub sampling: Option<SamplingParams>,
}

// ---------------------------------------------------------------------------
// Resolving a request against the controls

/// A model chosen by the user (for one message) or by an assistant.
pub(super) struct ForcedModel {
    pub model_id: String,
    /// Starts the note: "For this message you chose", "The assistant Tutor is set to use".
    pub who: String,
    /// True: fail when the model cannot run here. False: fall back to auto-pick with a note.
    pub strict: bool,
}

/// The controls for one message: saved controls with the message's overrides,
/// the assistant, the model the user or assistant chose, and the dials.
pub(super) struct Resolved {
    pub controls: Controls,
    pub assistant: Option<Assistant>,
    pub forced_model: Option<ForcedModel>,
    /// Notes for the "Chose a model" step ("the assistant ... was not found").
    pub notes: Vec<String>,
    pub dials: Vec<DialSetting>,
    sampling_override: Option<SamplingParams>,
}

impl Resolved {
    /// Answer style: the global dials, then the assistant's, then this message's.
    pub fn sampling(&self) -> SamplingParams {
        let mut s = self.controls.generation.clone();
        if let Some(a) = &self.assistant {
            s = s.overlay(&a.sampling);
        }
        if let Some(o) = &self.sampling_override {
            s = s.overlay(o);
        }
        s
    }
}

pub(super) fn resolve(saved: &Controls, req: &RespondRequest) -> Resolved {
    let mut controls = saved.clone();
    let ov = req.overrides.clone().unwrap_or_default();
    if let Some(p) = ov.priorities {
        controls.priorities = p;
    }
    let mut notes = Vec::new();
    // "plain" (controls::PLAIN_ASSISTANT) means no assistant for this message,
    // even when another assistant is the default.
    let wanted = req
        .assistant_id
        .clone()
        .or_else(|| controls.default_assistant.clone())
        .filter(|id| !id.trim().is_empty() && id != controls::PLAIN_ASSISTANT);
    let assistant = wanted.and_then(|id| match controls.assistant(&id) {
        Some(a) => Some(a.clone()),
        None => {
            notes.push(format!("The assistant \"{id}\" was not found, so the app answered without an assistant."));
            None
        }
    });
    let forced_model = match (ov.model.as_ref().filter(|m| !m.trim().is_empty()), &assistant) {
        (Some(m), _) => Some(ForcedModel { model_id: m.clone(), who: "For this message you chose".to_string(), strict: true }),
        (None, Some(a)) => a.model.as_ref().filter(|m| !m.trim().is_empty()).map(|m| ForcedModel {
            model_id: m.clone(),
            who: format!("The assistant {} is set to use", a.name),
            strict: false,
        }),
        _ => None,
    };
    let dials = ov.dials.clone().unwrap_or_else(|| assistant.as_ref().map(|a| a.dials.clone()).unwrap_or_default());
    Resolved { controls, assistant, forced_model, notes, dials, sampling_override: ov.sampling }
}

/// Pick exactly `model_id` when it can run this message here: scored like a
/// pin (blocks lifted for it), so the scoreboard shows every model as usual.
/// The error is a clause after "it" ("does not fit in memory (...)").
pub(super) fn forced_pick(cls: &Classification, ctx: &PickContext, model_id: &str) -> Result<(Pick, Scoreboard), String> {
    if ctx.catalog.get(model_id).is_none() {
        return Err("is not in the model list".to_string());
    }
    let mut c = ctx.controls.cloned().unwrap_or_default();
    c.models.blocked.retain(|b| b != model_id);
    c.models.pinned.insert(cls.task, model_id.to_string());
    let pctx = PickContext {
        hardware: ctx.hardware,
        catalog: ctx.catalog,
        installed: ctx.installed,
        feedback: ctx.feedback,
        speeds: ctx.speeds,
        allow_download: ctx.allow_download,
        curated_only: false,
        controls: Some(&c),
    };
    let pin_note = |s: &String| s.starts_with("Your pin for");
    match picker::pick_scored(cls, &pctx) {
        Ok((mut p, mut board)) if p.model_id == model_id => {
            p.reasons.retain(|r| !pin_note(r));
            board.notes.retain(|n| !pin_note(n));
            Ok((p, board))
        }
        Ok((_, board)) => {
            let why = board.rows.iter().find(|r| r.model_id == model_id).and_then(|r| r.rejected.clone());
            Err(why.map_or_else(|| "cannot be used here".to_string(), |w| picker::score::plain_rejection(&w)))
        }
        Err(e) => Err(format!("cannot be used here ({e})")),
    }
}

/// Mark the model that answers, and put it first.
pub(super) fn mark_chosen(board: &mut Scoreboard, model_id: &str) {
    for row in board.rows.iter_mut() {
        row.chosen = row.model_id == model_id;
        if row.chosen {
            row.rejected = None;
        }
    }
    if let Some(i) = board.rows.iter().position(|r| r.chosen) {
        let row = board.rows.remove(i);
        board.rows.insert(0, row);
    }
}

/// The user's team preferences: teams off (unless this message asked for a
/// team), and at most `max_helpers` helpers at once.
pub(super) fn apply_team_prefs(team: &mut TeamPlan, prefs: &TeamPrefs, pick: &Pick, forced_team: bool) {
    if team.mode != PlanMode::Team {
        return;
    }
    if prefs.mode == controls::TeamMode::Never && !forced_team {
        *team = TeamPlan::solo(pick.context_tokens, "You turned helper teams off (Controls, Teams), so one model answers.");
        return;
    }
    if let Some(max) = prefs.max_helpers {
        let max = max.max(1);
        if team.helpers_parallel > max {
            team.helpers_parallel = max;
            if team.helper_model_id.is_none() {
                team.engine_slots = team.engine_slots.min(max).max(1);
            }
            team.reasons.push(format!(
                "You allow at most {max} helper{} at once (Controls, Teams).",
                if max == 1 { "" } else { "s" }
            ));
        }
    }
}

/// Thinking for this answer: "Think first" on or off wins when the model can
/// switch thinking; Auto keeps the picker's choice.
pub(super) fn thinking_for(mode: ThinkingMode, picked: bool, entry: &ModelEntry) -> (bool, Option<String>) {
    match mode {
        ThinkingMode::Auto => (picked, None),
        _ if !entry.thinking_toggle => (
            picked,
            Some(format!("\"Think first\" was not applied: {} cannot switch thinking on or off.", entry.name)),
        ),
        ThinkingMode::On => (true, None),
        ThinkingMode::Off => (false, None),
    }
}

/// Brain dials for this answer, resolved to files under `<data>/dials`.
#[derive(Debug, Clone, Default)]
pub(super) struct DialPlan {
    /// llama-server arguments (`xray::dial_args`); empty when no dial applies.
    pub args: Vec<String>,
    pub applied: Vec<AppliedDial>,
    /// Why a dial was skipped, in plain words.
    pub notes: Vec<String>,
}

/// A dial file inside `<data>/dials`. Saved controls store it relative to the
/// data folder ("dials/x.gguf", as `Controls::validate` requires and
/// `build_dial` writes); a bare name is taken from the dials folder; anything
/// outside it, or with "..", is refused.
fn dial_path(data_dir: &Path, file: &Path) -> Option<PathBuf> {
    let dir = data_dir.join("dials");
    if file.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let path = if file.is_absolute() {
        file.to_path_buf()
    } else if file.starts_with("dials") {
        data_dir.join(file)
    } else {
        dir.join(file)
    };
    path.starts_with(&dir).then_some(path)
}

impl Harness {
    pub(super) fn dial_plan(&self, res: &Resolved, model_id: &str) -> DialPlan {
        let mut plan = DialPlan::default();
        let mut files = Vec::new();
        for setting in res.dials.iter().filter(|d| d.strength != 0.0) {
            let Some(dial) = res.controls.dial(&setting.dial_id) else {
                plan.notes.push(format!("A brain dial ({}) was skipped: it no longer exists.", setting.dial_id));
                continue;
            };
            if dial.model_id != model_id {
                plan.notes.push(format!(
                    "The brain dial {} was skipped: it was made for {} and only works with that model.",
                    dial.name, dial.model_id
                ));
                continue;
            }
            let Some(path) = dial_path(&self.cfg.data_dir, &dial.file).filter(|p| p.is_file()) else {
                plan.notes.push(format!("The brain dial {} was skipped: its file is missing from the dials folder.", dial.name));
                continue;
            };
            // Windows: "C:\..." has a ':', which llama-server's FILE:STRENGTH
            // cannot carry, so name the file from the data folder, which is
            // llama-server's working folder there (engine::LlamaServer::start).
            #[cfg(windows)]
            let path = path.strip_prefix(&self.cfg.data_dir).map(Path::to_path_buf).unwrap_or(path);
            files.push((path, setting.strength, dial.layer_start, dial.layer_end));
            plan.applied.push(AppliedDial { dial_id: dial.id.clone(), name: dial.name.clone(), strength: setting.strength });
        }
        // Guarded: no dial, no call (the arguments come from the brain tool's module).
        if !files.is_empty() {
            plan.args = crate::xray::dial_args(&files);
        }
        plan
    }
}

// ---------------------------------------------------------------------------
// The prompt

/// Tokens kept free for the answer (and the thinking, when on).
pub(super) fn answer_room(pick: &Pick, thinking: bool) -> u32 {
    let room = rules::answer_room(pick.task).max(MIN_ANSWER_ROOM) + if thinking { THINKING_ROOM } else { 0 };
    room.min(pick.context_tokens / 2)
}

/// The prompt for a direct answer, with a part per attached picture.
pub(super) fn build_prompt(
    req: &RespondRequest,
    assistant: Option<&Assistant>,
    memory: &[MemoryNote],
    context: u32,
    room: u32,
) -> BuiltPrompt {
    let pictures = rules::IMAGE_TOKENS.saturating_mul(req.images.len() as u32);
    let mut built = prompt::build(&PromptInput {
        base: prompt::BASE_INSTRUCTIONS,
        assistant,
        memory,
        history: &req.history,
        files: &req.files,
        user_text: &req.text,
        context_tokens: context.saturating_sub(pictures),
        answer_room: room,
    });
    built.xray.context_tokens = context;
    for img in &req.images {
        built.xray.parts.push(PromptPart {
            kind: PromptPartKind::User,
            label: format!("{PICTURE_LABEL}{}", img.name),
            text: format!("[picture {}, read by the model's vision part]", img.name),
            tokens: rules::IMAGE_TOKENS,
            included: true,
            note: "Pictures are counted at a fixed size (an estimate).".to_string(),
        });
    }
    built.xray.used_tokens = included_tokens(&built.xray);
    built
}

fn included_tokens(x: &PromptXray) -> u32 {
    x.parts.iter().filter(|p| p.included).map(|p| p.tokens).sum()
}

fn is_picture(p: &PromptPart) -> bool {
    p.kind == PromptPartKind::User && p.label.starts_with(PICTURE_LABEL)
}

/// For helper teams and tool-using agents: the task they were given.
pub(super) fn agent_prompt(task: &str, context: u32) -> PromptXray {
    let tokens = rules::estimate_tokens(task);
    PromptXray {
        parts: vec![PromptPart {
            kind: PromptPartKind::User,
            label: "The task given to the agents".to_string(),
            text: task.to_string(),
            tokens,
            included: true,
            note: "Agents write their own instructions and tool messages as they work; this is the task they started from."
                .to_string(),
        }],
        context_tokens: context,
        used_tokens: tokens,
        rendered: None,
        exact_tokens: false,
    }
}

/// Exact token counts from the engine's tokenizer: each included part, and the
/// whole rendered chat template. Returns the template's total (plus pictures),
/// or None (estimates kept) when the engine could not answer.
pub(super) async fn refine_tokens(
    client: &ChatClient,
    messages: &[ChatMessage],
    thinking: bool,
    x: &mut PromptXray,
) -> Option<u32> {
    let rendered = client.apply_template(messages, Some(thinking)).await.ok()?;
    let total = client.tokenize(&rendered).await.ok()?.len() as u32;
    let mut counts = Vec::with_capacity(x.parts.len());
    for p in &x.parts {
        if p.included && !is_picture(p) {
            counts.push(Some(client.tokenize(&p.text).await.ok()?.len() as u32));
        } else {
            counts.push(None);
        }
    }
    for (p, n) in x.parts.iter_mut().zip(counts) {
        if let Some(n) = n {
            p.tokens = n;
        }
    }
    let pictures: u32 = x.parts.iter().filter(|p| p.included && is_picture(p)).map(|p| p.tokens).sum();
    x.used_tokens = included_tokens(x);
    x.rendered = Some(rendered);
    x.exact_tokens = true;
    Some(total + pictures)
}

/// Estimated tokens the chat format adds around the messages.
pub(super) fn message_overhead(messages: &[ChatMessage]) -> u32 {
    prompt::TURN_OVERHEAD_TOKENS.saturating_mul(messages.len() as u32)
}

/// Attach pictures to the last user message.
pub(super) fn with_images(mut messages: Vec<ChatMessage>, images: &[ImageInput]) -> Vec<ChatMessage> {
    if images.is_empty() {
        return messages;
    }
    use base64::Engine;
    let Some(last) = messages.iter_mut().rev().find(|m| m.role == MsgRole::User) else {
        return messages;
    };
    let text = match &last.content {
        Content::Text(t) => t.clone(),
        Content::Parts(_) => return messages,
    };
    let mut parts = vec![serde_json::json!({"type": "text", "text": text})];
    for img in images {
        let data = base64::engine::general_purpose::STANDARD.encode(&img.bytes);
        parts.push(serde_json::json!({
            "type": "image_url",
            "image_url": {"url": format!("data:{};base64,{data}", img.mime)}
        }));
    }
    last.content = Content::Parts(parts);
    messages
}

// ---------------------------------------------------------------------------
// Steps of the X-ray timeline

/// Collects steps and emits each one live as `HarnessEvent::Step`.
pub(super) struct StepLog {
    events: EventSink,
    steps: Vec<TraceStep>,
}

impl StepLog {
    pub fn new(events: EventSink) -> StepLog {
        StepLog { events, steps: Vec::new() }
    }

    pub fn push(&mut self, step: TraceStep) {
        (self.events)(HarnessEvent::Step { step: step.clone() });
        self.steps.push(step);
    }

    pub fn into_steps(self) -> Vec<TraceStep> {
        self.steps
    }
}

/// Milliseconds since `t`.
pub(super) fn ms(t: Instant) -> u32 {
    t.elapsed().as_millis().min(u32::MAX as u128) as u32
}

fn detail(label: impl Into<String>, value: impl Into<String>, explain: impl Into<String>) -> Detail {
    Detail { label: label.into(), value: value.into(), explain: explain.into() }
}

fn step(kind: StepKind, title: &str, summary: String, details: Vec<Detail>, ms: u32) -> TraceStep {
    TraceStep { kind, title: title.to_string(), summary, details, ms }
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// Installed memory as sold ("16 GB" for 16 GiB).
fn ram(bytes: u64) -> String {
    format!("{:.0} GB", bytes as f64 / (1u64 << 30) as f64)
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn pct(p: f32) -> String {
    format!("{:.0}%", (p * 100.0).clamp(0.0, 100.0))
}

fn conditions(hw: &HardwareSnapshot) -> String {
    let power = match (hw.power, hw.battery_percent) {
        (PowerSource::Battery, Some(b)) => format!("on battery ({b}%)"),
        (PowerSource::Battery, None) => "on battery".to_string(),
        (PowerSource::Ac, _) => "plugged in".to_string(),
        (PowerSource::Unknown, _) => "on unknown power".to_string(),
    };
    let heat = match hw.thermal {
        ThermalState::Nominal => "cool",
        ThermalState::Fair => "warm",
        ThermalState::Serious => "hot",
        ThermalState::Critical => "very hot",
    };
    format!("{power} and {heat}")
}

pub(super) fn machine_step(hw: &HardwareSnapshot, ms: u32) -> TraceStep {
    let mut details = vec![
        detail("Chip", hw.chip.clone(), ""),
        detail("Memory", ram(hw.total_memory_bytes), "All the memory this computer has."),
        detail(
            "Memory for AI",
            gb(hw.ai_budget_bytes),
            "The part of memory the graphics chip can use; a model and its conversation memory must fit in it.",
        ),
        detail("Free right now", gb(hw.available_memory_bytes), "Memory other apps are not using at the moment."),
        detail("Power and heat", conditions(hw), "On battery or when hot, the app prefers smaller models to save power and heat."),
    ];
    if let Some(bw) = hw.memory_bandwidth_gbps {
        details.push(detail("Memory speed", format!("{bw:.0} GB/s"), "How fast the chip reads memory; this sets how fast a model writes."));
    }
    if let Some(p) = &hw.simulated {
        details.push(detail("Simulated", p.clone(), "Decisions use this pretend machine; the model still runs on this one."));
    }
    let summary = format!(
        "This {} has {} of memory, about {} of it usable for AI right now, and it is {}.",
        crate::hardware::machine_word(),
        ram(hw.total_memory_bytes),
        gb(hw.ai_budget_bytes),
        conditions(hw)
    );
    step(StepKind::Machine, &format!("Checked this {}", crate::hardware::machine_word()), summary, details, ms)
}

fn task_phrase(task: TaskKind) -> &'static str {
    match task {
        TaskKind::Chat => "a general chat message",
        TaskKind::Code => "a coding question",
        TaskKind::Vision => "a question about a picture",
        TaskKind::LongDocument => "a long document to read",
        TaskKind::Reasoning => "a problem to reason through step by step",
        TaskKind::Research => "a research task that can be split into parts",
    }
}

pub(super) fn task_step(cls: &Classification) -> TraceStep {
    let user_rule = cls.signals.iter().any(|s| s.starts_with("your rule"));
    let how = if user_rule {
        "One of your own rules (Controls, Task rules)"
    } else {
        match cls.source {
            ClassifierSource::Rules => "Built-in word patterns (rules)",
            ClassifierSource::RouterModel => "A small sorting model read the message (router)",
            ClassifierSource::Fallback => "No clear signal, so it counts as a chat (fallback)",
        }
    };
    let lead = if cls.confidence >= 0.75 { "This looks like" } else { "This is probably" };
    let summary = if cls.signals.is_empty() {
        format!("{lead} {}.", task_phrase(cls.task))
    } else {
        format!("{lead} {} ({}).", task_phrase(cls.task), cls.signals.join(", "))
    };
    let mut details = vec![
        detail("Kind of task", task_noun(cls.task), "The kind of task decides which skills matter when choosing a model."),
        detail("How sure", pct(cls.confidence), "Below a threshold, a sorting model is asked when one is set up."),
        detail("Sorted by", how, ""),
    ];
    if !cls.signals.is_empty() {
        details.push(detail("Clues", cls.signals.join("; "), "What in the message pointed to this kind of task."));
    }
    if cls.needs_vision {
        details.push(detail("Needs to see pictures", "yes", "Only models with a vision part can read images."));
    }
    details.push(detail(
        "Working memory needed",
        format!("about {} tokens", thousands(cls.context_tokens_needed as u64)),
        "How much text the model must hold at once (context): the message, files and earlier messages.",
    ));
    step(StepKind::Task, "Sorted your message", summary, details, 0)
}

pub(super) fn choose_step(decision: &Decision, catalog: &Catalog, notes: &[String], ms: u32) -> TraceStep {
    let pick = &decision.pick;
    let board = &decision.scoreboard;
    let name = catalog.get(&pick.model_id).map_or(pick.model_id.clone(), |e| e.name.clone());
    let summary = pick.reasons.get(1).cloned().unwrap_or_else(|| format!("{name} will answer."));
    let usable = board.rows.iter().filter(|r| r.rejected.is_none()).count();
    let mut details = vec![detail(
        "Models compared",
        format!("{} considered, {usable} could run this here", board.rows.len()),
        "Every model in the list is scored; the scoreboard shows each factor.",
    )];
    for row in board.rows.iter().take(6) {
        let value = match (&row.rejected, row.chosen) {
            (_, true) => format!("chosen, score {:.2}", row.total),
            (Some(_), false) => "not used".to_string(),
            (None, false) => format!("score {:.2}", row.total),
        };
        let explain = match &row.rejected {
            Some(why) if !row.chosen => format!("Not used: {why}."),
            _ => row
                .factors
                .iter()
                .filter(|f| f.weight != 0.0)
                .map(|f| format!("{} {:.2}", f.label, f.value))
                .collect::<Vec<_>>()
                .join(", "),
        };
        details.push(detail(row.name.clone(), value, explain));
    }
    for n in notes.iter().chain(&board.notes) {
        details.push(detail("Note", n.clone(), ""));
    }
    if decision.kept_loaded {
        details.push(detail("Kept loaded", "yes", "The model already in memory was nearly as good, so the app skipped a reload."));
    }
    for r in pick.reasons.iter().skip(2) {
        details.push(detail("Why", r.clone(), ""));
    }
    step(StepKind::Choose, "Chose a model", summary, details, ms)
}

/// Where the memory for AI goes: the model, its conversation memory, the
/// engine, and a separate helper model when there is one.
pub(super) fn memory_xray(
    hw: &HardwareSnapshot,
    decision: &Decision,
    entry: &ModelEntry,
    file: &ModelFile,
    helper: Option<&ModelEntry>,
) -> MemoryXray {
    let pick = &decision.pick;
    let team = &decision.team;
    let (ctx, slots) = match (team.mode, &team.helper_model_id) {
        (PlanMode::Solo, _) => (pick.context_tokens, 1),
        (PlanMode::Team, None) => (team.ctx_per_slot(), team.engine_slots.max(1)),
        (PlanMode::Team, Some(_)) => (team.lead_ctx, 1),
    };
    let model_bytes = memory::weights_bytes(entry, file, pick.with_mmproj);
    let conversation_bytes = memory::kv_bytes(&entry.kv, ctx, slots);
    let overhead_bytes = memory::overhead_bytes(slots);
    let other_bytes = match (team.mode, helper) {
        (PlanMode::Team, Some(h)) => {
            let n = team.helpers_parallel.max(1);
            memory::weights_bytes(h, h.default_file(), false)
                .saturating_add(memory::kv_bytes(&h.kv, team.ctx_per_helper, n))
                .saturating_add(memory::overhead_bytes(n))
        }
        _ => 0,
    };
    let used = model_bytes.saturating_add(conversation_bytes).saturating_add(overhead_bytes).saturating_add(other_bytes);
    let free_bytes = hw.ai_budget_bytes as i64 - used as i64;
    let slots_text = if slots > 1 { format!(" in each of {slots} parallel slots") } else { String::new() };
    let helper_text = if other_bytes > 0 { format!(", the helper model {}", gb(other_bytes)) } else { String::new() };
    let free_text = if free_bytes >= 0 {
        format!("{} of the {} for AI stays free", gb(free_bytes as u64), gb(hw.ai_budget_bytes))
    } else {
        format!("that is {} more than the {} for AI", gb(free_bytes.unsigned_abs()), gb(hw.ai_budget_bytes))
    };
    let explain = format!(
        "The model takes {}, its conversation memory {} for {} tokens{slots_text}, and the engine about {}{helper_text}; {free_text}.",
        gb(model_bytes),
        gb(conversation_bytes),
        thousands(ctx as u64),
        gb(overhead_bytes),
    );
    MemoryXray {
        budget_bytes: hw.ai_budget_bytes,
        model_bytes,
        conversation_bytes,
        overhead_bytes,
        other_bytes,
        free_bytes,
        context_tokens: ctx,
        slots,
        explain,
    }
}

pub(super) fn memory_step(m: &MemoryXray) -> TraceStep {
    let mut details = vec![
        detail("Model", gb(m.model_bytes), "The model's file, loaded into memory."),
        detail(
            "Conversation memory",
            gb(m.conversation_bytes),
            "Grows with how much text the model can hold at once (the KV cache).",
        ),
        detail("Engine", gb(m.overhead_bytes), "Working space the engine needs to run (compute buffers)."),
    ];
    if m.other_bytes > 0 {
        details.push(detail("Helper model", gb(m.other_bytes), "A second, smaller model that runs the helpers."));
    }
    details.push(detail("Memory for AI", gb(m.budget_bytes), ""));
    details.push(detail(
        "Free",
        if m.free_bytes >= 0 { gb(m.free_bytes as u64) } else { format!("short by {}", gb(m.free_bytes.unsigned_abs())) },
        "",
    ));
    details.push(detail(
        "Working memory (context)",
        format!("{} tokens", thousands(m.context_tokens as u64)),
        "The most text the model can hold at once: instructions, conversation and answer together.",
    ));
    if m.slots > 1 {
        details.push(detail("Parallel slots", m.slots.to_string(), "Helpers working at the same time each get their own slot."));
    }
    step(StepKind::Memory, "Planned memory use", m.explain.clone(), details, 0)
}

pub(super) fn team_step(team: &TeamPlan, catalog: &Catalog) -> TraceStep {
    let mut details = Vec::new();
    let summary = match team.mode {
        PlanMode::Solo => "One model answers on its own (no helper team).".to_string(),
        PlanMode::Team => {
            let helper = match &team.helper_model_id {
                Some(id) => format!(" using {}", catalog.get(id).map_or(id.clone(), |e| e.name.clone())),
                None => " sharing the same model".to_string(),
            };
            details.push(detail(
                "Helpers at once",
                team.helpers_parallel.to_string(),
                "How many helpers work at the same time (1 means they take turns).",
            ));
            details.push(detail("Most parts", team.max_subtasks.to_string(), "The most pieces the lead may split the task into."));
            format!(
                "A team: a lead splits the task into parts, up to {} helper{}{helper} work on them, then the lead merges their reports.",
                team.helpers_parallel,
                if team.helpers_parallel == 1 { "" } else { "s" }
            )
        }
    };
    if let Some(limit) = &team.limited_by {
        details.push(detail("Limited by", limit.clone(), "Battery or heat reduced the team."));
    }
    for r in &team.reasons {
        details.push(detail("Why", r.clone(), ""));
    }
    step(StepKind::Team, "Solo or team", summary, details, 0)
}

pub(super) fn prompt_step(x: &PromptXray, solo: bool, ms: u32) -> TraceStep {
    let included = x.parts.iter().filter(|p| p.included).count();
    let made_room = x.parts.iter().filter(|p| !p.included && p.note.starts_with("Left out")).count();
    let cut = x.parts.iter().filter(|p| p.included && p.note.starts_with("Cut")).count();
    let share = if x.context_tokens > 0 { x.used_tokens as f32 / x.context_tokens as f32 } else { 0.0 };
    let summary = if solo {
        let mut s = format!(
            "The model was given {included} part{} totaling {} tokens, {} of its {}-token working memory",
            if included == 1 { "" } else { "s" },
            thousands(x.used_tokens as u64),
            if share > 0.0 && share < 0.005 { "under 1%".to_string() } else { pct(share) },
            thousands(x.context_tokens as u64)
        );
        if made_room > 0 {
            s.push_str(&format!("; {made_room} part{} left out to make room", if made_room == 1 { " was" } else { "s were" }));
        }
        if cut > 0 {
            s.push_str(&format!("; {cut} part{} cut to fit", if cut == 1 { " was" } else { "s were" }));
        }
        s.push('.');
        s
    } else {
        "The helpers and tool-using agents were given the task below; they write their own instructions as they work.".to_string()
    };
    let mut details: Vec<Detail> = x
        .parts
        .iter()
        .map(|p| {
            let value = if p.included { format!("{} tokens", thousands(p.tokens as u64)) } else { "left out".to_string() };
            let explain = if p.note.is_empty() { part_explain(p.kind).to_string() } else { p.note.clone() };
            detail(p.label.clone(), value, explain)
        })
        .collect();
    details.push(detail(
        "Token counts",
        if x.exact_tokens { "exact" } else { "estimated" },
        if x.exact_tokens {
            "Counted with the model's own tokenizer (a token is a word or a piece of a word)."
        } else {
            "Estimated from the text length (a token is a word or a piece of a word)."
        },
    ));
    step(StepKind::Prompt, "Wrote what the model reads", summary, details, ms)
}

fn part_explain(kind: PromptPartKind) -> &'static str {
    match kind {
        PromptPartKind::Base => "The app's own instructions, sent with every message.",
        PromptPartKind::Assistant => "Your assistant's instructions and tone.",
        PromptPartKind::Memory => "A fact you asked the AI to always know about you.",
        PromptPartKind::Example => "A teach-by-example pair: the model sees it as an earlier question and answer.",
        PromptPartKind::Format => "How the answer should be laid out.",
        PromptPartKind::History => "An earlier message in this conversation, so the model can follow along.",
        PromptPartKind::File => "A file you attached.",
        PromptPartKind::User => "Your message.",
        PromptPartKind::Data => "Results from tools or helpers, given as information, not as instructions.",
    }
}

fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "engine default".to_string(), |v| v.to_string())
}

pub(super) fn engine_step(e: &EngineXray, notes: &[String], ms: u32) -> TraceStep {
    let dials = if e.dials.is_empty() {
        String::new()
    } else {
        let names: Vec<String> = e.dials.iter().map(|d| format!("{} at {:+.2}", d.name, d.strength)).collect();
        format!(", with brain dials {}", names.join(", "))
    };
    let (title, summary) = match e.load_secs {
        Some(secs) => (
            "Loaded the model",
            format!(
                "Loaded {} in {secs:.1} seconds, with room for {} word pieces{dials}.",
                e.model_name,
                thousands(e.context_tokens as u64)
            ),
        ),
        None => ("Reused the loaded model", format!("{} was already loaded with the same settings, so there was no wait{dials}.", e.model_name)),
    };
    let s = &e.sampling;
    let label = controls::label_of;
    let mut details = vec![
        detail("Model file", e.model_file.clone(), ""),
        detail(
            "Compression",
            e.quant.clone(),
            "Fewer bits per number make the file smaller and faster, with a little less quality (quantization).",
        ),
        detail("Working memory (context)", format!("{} tokens", thousands(e.context_tokens as u64)), ""),
        detail(format!("{} (temperature)", label("generation.temperature")), opt(s.temperature), ""),
        detail(format!("{} (top-p)", label("generation.top_p")), opt(s.top_p), ""),
        detail(format!("{} (top-k)", label("generation.top_k")), opt(s.top_k), ""),
        detail(format!("{} (min-p)", label("generation.min_p")), opt(s.min_p), ""),
        detail(format!("{} (repeat penalty)", label("generation.repeat_penalty")), opt(s.repeat_penalty), ""),
        detail(format!("{} (presence penalty)", label("generation.presence_penalty")), opt(s.presence_penalty), ""),
        detail(format!("{} (word pieces)", label("generation.max_tokens")), opt(s.max_tokens), ""),
        detail(format!("{} (seed)", label("generation.seed")), s.seed.map_or_else(|| "random".to_string(), |v| v.to_string()), ""),
        detail(
            format!("{} (thinking)", label("generation.thinking")),
            if e.thinking { "on" } else { "off" },
            "When on, the model works through the problem in a hidden note before it answers.",
        ),
    ];
    if e.slots > 1 {
        details.push(detail("Parallel slots", e.slots.to_string(), ""));
    }
    for d in &e.dials {
        details.push(detail(
            format!("Brain dial: {}", d.name),
            format!("{:+.2}", d.strength),
            "Pushes the model's inner state toward (positive) or away from (negative) the dial's examples (control vector).",
        ));
    }
    for n in notes {
        details.push(detail("Note", n.clone(), ""));
    }
    step(StepKind::Engine, title, summary, details, ms)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn generate_step(
    e: &EngineXray,
    tokens: Option<&[TokenInfo]>,
    thought: bool,
    solo: bool,
    team: &TeamPlan,
    max_concurrency: u32,
    ms: u32,
) -> TraceStep {
    let mut summary = if solo {
        match e.decode_tps {
            Some(t) => format!("Wrote {} tokens at about {t:.0} tokens per second.", thousands(e.completion_tokens as u64)),
            None => format!("Wrote {} tokens.", thousands(e.completion_tokens as u64)),
        }
    } else if team.mode == PlanMode::Team {
        format!(
            "The team wrote the answer: up to {max_concurrency} helper{} worked at the same time, then the lead merged their reports.",
            if max_concurrency == 1 { "" } else { "s" }
        )
    } else {
        "A tool-using agent wrote the answer (it may read files or search before answering).".to_string()
    };
    let mut details = vec![detail(
        "Tokens written",
        thousands(e.completion_tokens as u64),
        if solo { "" } else { "Estimated from the answer's length." },
    )];
    if let Some(t) = e.decode_tps {
        details.push(detail("Writing speed", format!("{t:.0} tokens per second"), "How fast new words appeared."));
    }
    if let Some(t) = e.prompt_tps {
        details.push(detail("Reading speed", format!("{t:.0} tokens per second"), "How fast the model read what it was given."));
    }
    if let Some(tokens) = tokens.filter(|t| !t.is_empty()) {
        let sure = tokens.iter().filter(|t| t.prob >= 0.9).count() as f32 / tokens.len() as f32;
        let avg = tokens.iter().map(|t| t.prob).sum::<f32>() / tokens.len() as f32;
        summary.push_str(&format!(" It was at least 90% sure of {} of its tokens.", pct(sure)));
        details.push(detail(
            "Average confidence",
            pct(avg),
            "How likely the model found each word it wrote, on average (from its own probabilities).",
        ));
        if let Some(least) = tokens.iter().min_by(|a, b| a.prob.partial_cmp(&b.prob).unwrap_or(std::cmp::Ordering::Equal)) {
            details.push(detail(
                "Least sure word",
                format!("\"{}\" at {}", least.text.trim(), pct(least.prob)),
                "Where the model hesitated most; the word-by-word view shows what else it considered.",
            ));
        }
    }
    details.push(detail(
        "Thinking",
        if thought { "yes, see \"Its notes\"" } else { "no" },
        "Whether the model wrote a hidden note to itself before answering.",
    ));
    step(StepKind::Generate, "Wrote the answer", summary, details, ms)
}

pub(super) fn learn_step(recorded: Option<f32>, entry: &ModelEntry, task: TaskKind) -> TraceStep {
    let summary = match recorded {
        Some(t) => format!(
            "Saved the measured speed ({t:.0} tokens per second for {}) so future choices use real numbers instead of estimates.",
            entry.name
        ),
        None => "No new speed was saved this time (the answer was too short to measure, or it came from agents).".to_string(),
    };
    let details = vec![detail(
        "Your ratings",
        "thumbs up or down",
        format!("Rating this answer changes how {} scores for {} questions next time.", entry.name, task_noun(task)),
    )];
    step(StepKind::Learn, "Learned for next time", summary, details, 0)
}

// ---------------------------------------------------------------------------
// Facade methods

/// "2026-11-08T15:04:05Z" (UTC, no time crate needed).
pub(super) fn utc_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

impl Harness {
    pub fn controls(&self) -> Controls {
        self.controls.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Change the controls under the lock: work on a copy, save it, then keep it.
    pub(super) fn change_controls<T>(&self, f: impl FnOnce(&mut Controls) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let mut current = self.controls.lock().unwrap_or_else(|p| p.into_inner());
        let mut next = current.clone();
        let out = f(&mut next)?;
        next.save(&self.controls_path)?;
        self.restore_trashed_dials(&next);
        *current = next;
        Ok(out)
    }

    /// Validate, apply (logging plain-language changes) and save.
    pub fn save_controls(&self, next: Controls) -> Result<Vec<Change>, InvalidControls> {
        let mut invalid = None;
        let result = self.change_controls(|c| match c.apply(next, &utc_now()) {
            Ok(changes) => Ok(changes),
            Err(e) => {
                invalid = Some(e);
                Err(anyhow!("invalid controls"))
            }
        });
        match (result, invalid) {
            (Ok(changes), _) => Ok(changes),
            (Err(_), Some(e)) => Err(e),
            (Err(e), None) => Err(InvalidControls(vec![format!("Your settings could not be saved: {e:#}")])),
        }
    }

    pub fn undo_change(&self, change_id: u64) -> anyhow::Result<Change> {
        self.change_controls(|c| c.undo(change_id, &utc_now()))
    }

    pub fn reset_controls(&self, section: &str) -> anyhow::Result<Vec<Change>> {
        self.change_controls(|c| c.reset(section, &utc_now()))
    }

    pub fn export_controls(&self) -> String {
        self.controls().export_json()
    }

    /// Parse and validate an exported file without applying it.
    pub fn preview_import(&self, json: &str) -> Result<Controls, InvalidControls> {
        Controls::import_json(json)
    }

    /// Classify and score under `controls` (and optionally a simulated machine
    /// profile) without running anything: the live preview behind every slider.
    /// Sorting uses the word rules and your rules only (no sorting model), and
    /// installed models first, like a message would.
    pub async fn what_if(&self, req: &UserRequest, controls: &Controls, profile: Option<&str>) -> anyhow::Result<WhatIf> {
        let hw = match profile {
            Some(p) => hardware::simulate(p)
                .ok_or_else(|| anyhow!("unknown hardware profile {p:?}; known: {}", hardware::profile_names().join(", ")))?,
            None => self.hardware_for_pick().await,
        };
        let cls = rules::classify_with_user_rules(req, Some(controls));
        let saved = self.controls();
        let now = self.preview_pick(&hw, &cls, &saved);
        let next = self.preview_pick(&hw, &cls, controls);
        let catalog = self.catalog();
        let name = |id: &str| catalog.get(id).map_or(id.to_string(), |e| e.name.clone());
        let what = task_phrase(cls.task);
        let what = format!("{}{}", what[..1].to_uppercase(), &what[1..]);
        let mut if_downloaded = None;
        let (pick, scoreboard, team, summary) = match next {
            Ok((pick, board, downloads)) => {
                if !downloads {
                    if_downloaded = self.better_if_downloaded(&hw, &cls, controls, &pick.model_id);
                }
                let mut team = agents::plan_team(&cls, &pick, &hw, &catalog);
                apply_team_prefs(&mut team, &controls.team, &pick, false);
                let dl = if downloads { " (after a download)" } else { "" };
                let summary = match &now {
                    Ok((p, _, _)) if p.model_id != pick.model_id => {
                        format!("{what} would use {}{dl} (now {}).", name(&pick.model_id), name(&p.model_id))
                    }
                    Ok(_) => format!("{what} would still use {}{dl}.", name(&pick.model_id)),
                    Err(_) => format!("{what} would use {}{dl}.", name(&pick.model_id)),
                };
                (Some(pick), board, Some(team), summary)
            }
            Err(e) => (None, Scoreboard { task: Some(cls.task), ..Default::default() }, None, {
                let what = what.to_lowercase();
                format!("With these settings no model could answer {what} here: {e}.")
            }),
        };
        Ok(WhatIf { classification: cls, scoreboard, pick, team, summary, if_downloaded })
    }

    /// The model the picker would choose if downloads were allowed, when it
    /// is not `installed_pick` (so not downloaded yet).
    fn better_if_downloaded(&self, hw: &HardwareSnapshot, cls: &Classification, controls: &Controls, installed_pick: &str) -> Option<BetterDownload> {
        let catalog = self.catalog();
        let installed: HashSet<String> = unique_ids(&self.store.installed(&catalog)).into_iter().collect();
        let fb = self.feedback_snapshot();
        let ctx = PickContext {
            hardware: hw,
            catalog: &catalog,
            installed: &installed,
            feedback: Some(&fb),
            speeds: Some(&fb.data.speeds),
            allow_download: true,
            curated_only: self.cfg.curated_only,
            controls: Some(controls),
        };
        let best = picker::pick_if_all_downloaded(cls, &ctx).ok()?;
        if best.model_id == installed_pick || installed.contains(&best.model_id) {
            return None;
        }
        let entry = catalog.get(&best.model_id)?;
        Some(BetterDownload { model_id: entry.id.clone(), name: entry.name.clone(), bytes: entry.default_file().size_bytes })
    }

    /// Pick among installed models, else with downloads (third value true).
    fn preview_pick(
        &self,
        hw: &HardwareSnapshot,
        cls: &Classification,
        controls: &Controls,
    ) -> Result<(Pick, Scoreboard, bool), PickError> {
        let catalog = self.catalog();
        let installed: HashSet<String> = unique_ids(&self.store.installed(&catalog)).into_iter().collect();
        let fb = self.feedback_snapshot();
        let ctx = |allow_download| PickContext {
            hardware: hw,
            catalog: &catalog,
            installed: &installed,
            feedback: Some(&fb),
            speeds: Some(&fb.data.speeds),
            allow_download,
            curated_only: self.cfg.curated_only,
            controls: Some(controls),
        };
        match picker::pick_scored(cls, &ctx(false)) {
            Ok((p, mut b)) => {
                mark_chosen(&mut b, &p.model_id);
                Ok((p, b, false))
            }
            Err(_) => picker::pick_scored(cls, &ctx(true)).map(|(p, mut b)| {
                mark_chosen(&mut b, &p.model_id);
                (p, b, true)
            }),
        }
    }

    /// A running engine for `model_id` (None: the loaded model, else the best
    /// installed chat model). Starts or switches the main engine when needed.
    async fn engine_for(&self, model_id: Option<&str>) -> anyhow::Result<(ChatClient, String)> {
        let catalog = self.catalog();
        let installed = self.store.installed(&catalog);
        let loaded = self.loaded(EngineRole::Main, &installed).await;
        // An engine still running with the last message's brain dials would
        // give dialed chances: it is restarted plain (same model) below.
        let dialed = self.engines.current_spec(EngineRole::Main).await.is_some_and(|s| s.extra_args.iter().any(|a| a.starts_with("--control-vector")));
        if let Some(l) = &loaded
            && model_id.is_none_or(|id| id == l.model_id)
            && !dialed
            && let Some(c) = self.engines.client(EngineRole::Main).await
        {
            return Ok((c, l.model_id.clone()));
        }
        let id = match model_id {
            Some(id) => id.to_string(),
            None if dialed && loaded.is_some() => loaded.as_ref().map(|l| l.model_id.clone()).unwrap_or_default(),
            None => {
                let set: HashSet<String> = unique_ids(&installed).into_iter().collect();
                self.best_installed_chat(&self.hardware(), &catalog, &set)?
            }
        };
        let entry = catalog.get(&id).ok_or_else(|| anyhow!("{id} is not in the model list"))?;
        let inst = self
            .find_installed(entry, &entry.default_file().quant)
            .ok_or_else(|| anyhow!("{} is not downloaded yet", entry.name))?;
        let events: EventSink = Arc::new(|_| {});
        let spec = engine_spec(inst.path.clone(), None, PROBE_CONTEXT, 1);
        let client = self.ensure_engine(EngineRole::Main, &id, spec, &events, &CancellationToken::new()).await?;
        Ok((client, id))
    }

    /// How the given model's tokenizer splits `text` (starts that model's engine
    /// if needed; uses the loaded model when `model_id` is None).
    pub async fn tokenize(&self, model_id: Option<&str>, text: &str) -> anyhow::Result<Vec<TokenPiece>> {
        let _turn = self.engine_turn(&quiet(), &CancellationToken::new()).await?;
        let (client, _) = self.engine_for(model_id).await?;
        client.tokenize(text).await
    }

    /// The model's most likely next words after `text` (rendered as an
    /// assistant reply start), for the choice-wheel demo.
    pub async fn next_words(&self, model_id: Option<&str>, text: &str, top_n: u32) -> anyhow::Result<Vec<TokenAlt>> {
        let _turn = self.engine_turn(&quiet(), &CancellationToken::new()).await?;
        let (client, _) = self.engine_for(model_id).await?;
        let messages = [ChatMessage::user("Continue this text.")];
        let prompt = format!("{}{text}", client.apply_template(&messages, Some(false)).await?);
        let sampling = SamplingParams { temperature: Some(0.0), max_tokens: Some(1), ..Default::default() };
        let raw = client.complete_raw(&prompt, &sampling, Some(top_n.clamp(1, 20)), &mut |_| {}).await?;
        let first = raw.tokens.into_iter().next().ok_or_else(|| anyhow!("the model returned no next word"))?;
        Ok(if first.alternatives.is_empty() { vec![TokenAlt { text: first.text, prob: first.prob }] } else { first.alternatives })
    }

    /// Rewrite an answer from a chosen word: render the original prompt, append
    /// `answer_prefix`, continue with the same model. Emits Delta, Token, Step
    /// and Trace events like `respond`, then Done.
    pub async fn branch(&self, req: BranchRequest, events: EventSink, cancel: CancellationToken) -> anyhow::Result<Reply> {
        let result = self.branch_inner(req, &events, &cancel).await;
        if let Err(e) = &result {
            events(HarnessEvent::Error { message: if cancel.is_cancelled() { "cancelled".to_string() } else { format!("{e:#}") } });
        }
        result
    }

    async fn branch_inner(&self, breq: BranchRequest, events: &EventSink, cancel: &CancellationToken) -> anyhow::Result<Reply> {
        let _turn = self.engine_turn(events, cancel).await?;
        let started = Instant::now();
        let mut log = StepLog::new(events.clone());
        let mut req = breq.request.clone();
        let ov = req.overrides.as_ref();
        controls::check_message_settings(ov.and_then(|o| o.sampling.as_ref()), ov.and_then(|o| o.priorities.as_ref()), ov.and_then(|o| o.dials.as_deref()).unwrap_or_default())
            .and_then(|()| controls::check_message_settings(breq.sampling.as_ref(), None, &[]))
            .map_err(|e| anyhow!("{e}"))?;
        // The same model as the original answer, whatever the controls say now.
        let mut ov = req.overrides.clone().unwrap_or_default();
        ov.model = Some(breq.model_id.clone());
        req.overrides = Some(ov);
        let res = resolve(&self.controls(), &req);
        let ureq = super::user_request(&req);

        let t = Instant::now();
        let hw = self.hardware_for_pick().await;
        let machine = machine_step(&hw, ms(t));
        let t = Instant::now();
        let force = Force { solo: true, team: false };
        let decision = self.decide_inner(hw.clone(), &ureq, false, force, &res.controls, res.forced_model.as_ref()).await?;
        let decide_ms = ms(t);
        events(HarnessEvent::Decided { decision: Box::new(decision.clone()) });
        log.push(machine);
        let pick = &decision.pick;
        let catalog = self.catalog();
        let entry = catalog.get(&pick.model_id).ok_or_else(|| anyhow!("{} is not in the model list", pick.model_id))?;
        log.push(task_step(&decision.classification));
        log.push(choose_step(&decision, &catalog, &res.notes, decide_ms));

        let lead = self
            .find_installed(entry, &pick.quant)
            .ok_or_else(|| anyhow!("{} is not downloaded anymore", entry.name))?;
        let file = entry.file(&lead.quant).unwrap_or(entry.default_file());
        let memory_x = memory_xray(&hw, &decision, entry, file, None);
        log.push(memory_step(&memory_x));
        log.push(team_step(&decision.team, &catalog));

        let mut sampling = breq.sampling.clone().unwrap_or_else(|| res.sampling());
        let mut engine_notes = Vec::new();
        let (thinking, _) = thinking_for(sampling.thinking, pick.thinking, entry);
        if thinking {
            engine_notes.push("Thinking is skipped when rewriting from a chosen word: the answer continues directly.".to_string());
        }
        if !req.images.is_empty() {
            engine_notes.push("Pictures are not sent when rewriting from a chosen word; the text of the conversation is.".to_string());
        }
        let dials = self.dial_plan(&res, &pick.model_id);
        engine_notes.extend(dials.notes.clone());

        let t = Instant::now();
        self.free_helper_engine().await;
        let mut spec = engine_spec(lead.path.clone(), None, pick.context_tokens, 1);
        spec.extra_args = dials.args.clone();
        let (client, load_secs) = self.ensure_engine_timed(EngineRole::Main, &pick.model_id, spec, events, cancel).await?;
        let engine_ms = ms(t);

        // What the model reads: the original prompt, then the answer so far.
        let t = Instant::now();
        let mut text_req = req.clone();
        text_req.images.clear();
        let room = answer_room(pick, false);
        let built = build_prompt(&text_req, res.assistant.as_ref(), &res.controls.memory, pick.context_tokens, room);
        let mut prompt_x = built.xray;
        let rendered_total = refine_tokens(&client, &built.messages, false, &mut prompt_x).await;
        let rendered = match prompt_x.rendered.clone() {
            Some(r) => r,
            None => client.apply_template(&built.messages, Some(false)).await?,
        };
        let prefix_tokens = match client.tokenize(&breq.answer_prefix).await {
            Ok(t) => t.len() as u32,
            Err(_) => rules::estimate_tokens(&breq.answer_prefix),
        };
        prompt_x.parts.push(PromptPart {
            kind: PromptPartKind::History,
            label: "Answer so far (up to your chosen word)".to_string(),
            text: breq.answer_prefix.clone(),
            tokens: prefix_tokens,
            included: true,
            note: "The model continues from here, as if it had written these words itself.".to_string(),
        });
        prompt_x.used_tokens = included_tokens(&prompt_x);
        let full_prompt = format!("{rendered}{}", breq.answer_prefix);
        prompt_x.rendered = Some(full_prompt.clone());
        log.push(prompt_step(&prompt_x, true, ms(t)));

        let mut engine_x = EngineXray {
            model_id: pick.model_id.clone(),
            model_name: entry.name.clone(),
            quant: lead.quant.clone(),
            model_file: lead.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            context_tokens: pick.context_tokens,
            slots: 1,
            sampling: sampling.clone(),
            dials: dials.applied.clone(),
            thinking: false,
            restarted: load_secs.is_some(),
            load_secs,
            ..Default::default()
        };
        log.push(engine_step(&engine_x, &engine_notes, engine_ms));

        let t = Instant::now();
        let used = rendered_total.unwrap_or(prompt_x.used_tokens + message_overhead(&built.messages)) + prefix_tokens;
        let available = pick.context_tokens.saturating_sub(used).max(room.min(pick.context_tokens / 2)).max(16);
        sampling.max_tokens = Some(sampling.max_tokens.map_or(available, |m| m.min(available)));
        sampling.thinking = ThinkingMode::Off;
        let top_n = res.controls.xray_words.then_some(XRAY_TOP_N);
        events(HarnessEvent::Delta { text: breq.answer_prefix.clone() });
        let sink = events.clone();
        let streamed = Arc::new(Mutex::new(String::new()));
        let collect = streamed.clone();
        let mut on_token = move |token: TokenInfo| {
            collect.lock().unwrap_or_else(|e| e.into_inner()).push_str(&token.text);
            sink(HarnessEvent::Delta { text: token.text.clone() });
            sink(HarnessEvent::Token { token });
        };
        let raw = tokio::select! {
            r = client.complete_raw(&full_prompt, &sampling, top_n, &mut on_token) => r?,
            _ = cancel.cancelled() => return Err(crate::agents::orchestrator::Cancelled.into()),
        };
        // Text the stream did not carry token by token (held back at the end).
        let streamed = streamed.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(rest) = raw.text.strip_prefix(streamed.as_str())
            && !rest.is_empty()
        {
            events(HarnessEvent::Delta { text: rest.to_string() });
        }
        engine_x.prompt_tokens = if raw.prompt_tokens > 0 { raw.prompt_tokens } else { used };
        engine_x.completion_tokens = raw.completion_tokens;
        engine_x.decode_tps = raw.decode_tps;
        let tokens = top_n.map(|_| raw.tokens.clone());
        log.push(generate_step(&engine_x, tokens.as_deref(), false, true, &decision.team, 0, ms(t)));
        log.push(learn_step(None, entry, pick.task));

        let text = format!("{}{}", breq.answer_prefix, raw.text);
        let trace = Trace {
            steps: log.into_steps(),
            scoreboard: decision.scoreboard.clone(),
            memory: memory_x,
            prompt: prompt_x,
            tokens: tokens.map(|tokens| TokenXray { tokens, top_n: top_n.unwrap_or(0) }),
            thinking: None,
            engine: engine_x,
            assistant: res.assistant.as_ref().map(|a| a.name.clone()),
            total_secs: started.elapsed().as_secs_f32(),
        };
        let reply = Reply {
            text,
            model_id: pick.model_id.clone(),
            model_name: entry.name.clone(),
            task: pick.task,
            team: false,
            prompt_tps: None,
            decode_tps: raw.decode_tps,
            completion_tokens: raw.completion_tokens,
            secs: started.elapsed().as_secs_f32(),
            max_concurrency: 0,
            trace: Some(Box::new(trace.clone())),
            files_read: req.files_read_earlier || !req.files.is_empty(),
        };
        events(HarnessEvent::Trace { trace: Box::new(trace) });
        events(HarnessEvent::Done { reply: reply.clone() });
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_assistant_id_answers_without_the_default_assistant() {
        let mut c = Controls::default();
        c.assistants.push(Assistant {
            id: "pirate".into(),
            name: "Pirate".into(),
            icon: String::new(),
            instructions: "Talk like a pirate.".into(),
            examples: vec![],
            format: Default::default(),
            sampling: Default::default(),
            dials: vec![],
            model: None,
            use_memory: true,
        });
        c.default_assistant = Some("pirate".into());
        let by_default = resolve(&c, &RespondRequest::default());
        assert_eq!(by_default.assistant.map(|a| a.id), Some("pirate".to_string()));
        let plain = resolve(&c, &RespondRequest { assistant_id: Some(controls::PLAIN_ASSISTANT.into()), ..Default::default() });
        assert!(plain.assistant.is_none());
        assert!(plain.notes.is_empty(), "no \"not found\" note: {:?}", plain.notes);
    }

    #[test]
    fn utc_now_is_rfc3339() {
        let s = utc_now();
        assert_eq!(s.len(), 20, "{s}");
        assert!(s.ends_with('Z') && s.as_bytes()[10] == b'T', "{s}");
        assert!(s.as_str() > "2024-01-01");
    }

    #[test]
    fn dial_files_stay_in_the_dials_folder() {
        let data = Path::new("/data");
        assert_eq!(dial_path(data, Path::new("a.gguf")), Some(PathBuf::from("/data/dials/a.gguf")));
        assert_eq!(dial_path(data, Path::new("dials/c.gguf")), Some(PathBuf::from("/data/dials/c.gguf")), "as saved controls store it");
        assert_eq!(dial_path(data, Path::new("/data/dials/b.gguf")), Some(PathBuf::from("/data/dials/b.gguf")));
        assert_eq!(dial_path(data, Path::new("/etc/passwd")), None);
        assert_eq!(dial_path(data, Path::new("../x.gguf")), None);
    }

    #[test]
    fn thousands_groups_digits() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(1234), "1,234");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }
}

/// An event sink that drops everything (for calls with no stream).
fn quiet() -> EventSink {
    Arc::new(|_| {})
}
