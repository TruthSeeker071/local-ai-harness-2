//! Picker step 3: score every candidate and pick the best that fits.
//!
//! Score = quality x fit x speed x feedback x installed x conditions, where
//! quality is the catalog score for the task (0-100, scaled to 0..1). Battery
//! and heat never pick a larger model than the plugged-in, cool pick: the
//! unconstrained pick is computed first and caps the size of the constrained one.
//! Models compete on their default (4-bit) file; plugged in and cool, the winner
//! moves to its 8-bit file when that fits comfortably and stays fast enough.
//!
//! Version 2: the user's priorities are exponents on the factors (quality^q x
//! fit x speed^s x feedback x installed x conditions^b x headroom^h, where
//! headroom rewards memory left free and has exponent 0 by default, so the
//! default controls score exactly like version 1). Blocked models are rejected
//! ("blocked by you"); a model pinned for the task is used when it fits.
use super::rules::fmt_thousands;
use super::{Candidate, Classification, ClassifierSource, Pick, PickContext, PickError, ScoreBreakdown};
use crate::catalog::{ModelEntry, ModelFile, Role};
use crate::controls::Priorities;
use crate::feedback::SpeedTable;
use crate::hardware::{HardwareSnapshot, PowerSource, ThermalState};
use crate::memory::{self, CONTEXT_STEP, FitReport, FitVerdict, MIN_CONTEXT};
use crate::task::TaskKind;
use crate::trace::{Factor, ScoreRow, Scoreboard};
use std::cmp::Ordering;

/// Multiplier for models already on disk (no download wait).
pub const INSTALLED_BONUS: f32 = 1.05;
/// Speed factor when neither an estimate nor a measurement exists. The same for
/// every unknown model, so it does not change their order.
pub const UNKNOWN_SPEED_FACTOR: f32 = 0.85;
/// Fit factor for a model that runs split between GPU and CPU.
pub const SPLIT_FIT: f32 = 0.6;
/// At Serious or Critical heat, "clearly smaller" means weights at most this
/// share of the plugged-in pick.
pub const HOT_SIZE_SHARE: f64 = 0.75;
/// How many alternatives a pick lists.
pub const MAX_ALTERNATIVES: usize = 6;
/// Context a typical chat is set up with (used by `default_model`).
pub const TYPICAL_CHAT_CONTEXT: u32 = 16_384;
/// Higher-precision file the picker moves to when there is room and speed to spare.
pub const HIGH_QUANT: &str = "Q8_0";
/// Start of the reason added when the pick moved to `HIGH_QUANT`.
pub const HIGH_QUANT_REASON: &str = "Uses the 8-bit file";
/// Rejection reason for a model the user blocked.
pub const BLOCKED_REASON: &str = "blocked by you";
/// Least headroom factor (a model that leaves almost nothing free).
pub const MIN_HEADROOM: f32 = 0.05;

/// Context to start the engine with when the model allows it, before capping.
pub fn default_context(task: TaskKind, needed: u32) -> u32 {
    let preferred = match task {
        TaskKind::Chat => 16_384,
        TaskKind::Code => 32_768,
        TaskKind::Vision => 8_192,
        TaskKind::LongDocument => needed.saturating_add(4_096),
        TaskKind::Reasoning => 16_384,
        TaskKind::Research => 16_384,
    };
    preferred.max(needed)
}

/// Decode speed (tokens/second) that feels fast enough for the task, and how
/// much falling short of it costs (exponent on the ratio; lower = quality
/// dominates).
fn speed_target(task: TaskKind) -> (f32, f32) {
    match task {
        TaskKind::Chat => (20.0, 0.5),
        // Code is read as it streams, so reading speed (~8 tok/s) is enough. A
        // 15 tok/s target let a weaker MoE beat the plan's 24 GB coding pick
        // (qwen3.6-27b, ~9 tok/s on an M4 Pro) by 11 points of coding score.
        // Below reading speed every line is a wait, so the cost is as steep as
        // chat's; a milder 0.25 kept a 6.5 tok/s dense model on 24 GB that a
        // faster MoE displaced on 32 GB at the same chip speed (rule 7).
        TaskKind::Code => (8.0, 0.5),
        TaskKind::Vision => (12.0, 0.4),
        TaskKind::LongDocument => (12.0, 0.4),
        TaskKind::Reasoning => (15.0, 0.35),
        TaskKind::Research => (15.0, 0.35),
    }
}

/// Fit factor for a tight fit: milder where a stronger model is worth the squeeze.
fn tight_fit(task: TaskKind) -> f32 {
    match task {
        TaskKind::Code => 0.95,
        TaskKind::Reasoning | TaskKind::Research => 0.92,
        TaskKind::Chat | TaskKind::Vision | TaskKind::LongDocument => 0.85,
    }
}

fn router_only(m: &ModelEntry) -> bool {
    !m.roles.is_empty() && m.roles.iter().all(|r| *r == Role::Router)
}

fn can_see(m: &ModelEntry) -> bool {
    m.mmproj.is_some() && m.quality.vision > 0.0
}

/// The picker's quality for a task, 0-100; 0 means the model cannot do it.
/// Router-only models score 0 everywhere; Vision needs a projector.
///
/// Delegates to `ModelEntry::quality_for` so the catalog owns the task
/// formulas (Research included); Vision also needs a non-zero vision score.
/// A non-finite score (an unvalidated catalog) counts as 0: NaN would sort as
/// equal to everything and could win.
pub fn task_quality(m: &ModelEntry, task: TaskKind) -> f32 {
    if matches!(task, TaskKind::Vision) && !can_see(m) {
        return 0.0;
    }
    let q = m.quality_for(task);
    if q.is_finite() { q.clamp(0.0, 100.0) } else { 0.0 }
}

/// Quality for this classification: also 0 when the request has an image and
/// the model cannot see.
fn capable_quality(m: &ModelEntry, cls: &Classification) -> f32 {
    if cls.needs_vision && !can_see(m) {
        return 0.0;
    }
    task_quality(m, cls.task)
}

fn task_noun(task: TaskKind) -> &'static str {
    match task {
        TaskKind::Chat => "chat",
        TaskKind::Code => "coding",
        TaskKind::Vision => "image questions",
        TaskKind::LongDocument => "long documents",
        TaskKind::Reasoning => "reasoning",
        TaskKind::Research => "research",
    }
}

fn task_phrase(task: TaskKind) -> &'static str {
    match task {
        TaskKind::Chat => "a chat message",
        TaskKind::Code => "a coding request",
        TaskKind::Vision => "a question about an image",
        TaskKind::LongDocument => "a long document",
        TaskKind::Reasoning => "a reasoning or math problem",
        TaskKind::Research => "a multi-part research task",
    }
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / 1e9
}

/// Why a candidate was left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Status {
    Viable,
    /// Larger than battery or heat allow.
    Conditions,
    NoFit,
    NotDownloaded,
    Incapable,
    /// The user blocked it.
    Blocked,
}

struct Scored<'a> {
    entry: &'a ModelEntry,
    file: &'a ModelFile,
    installed: bool,
    /// Weights to load (with the projector when the request has an image).
    weights: u64,
    /// Task quality, 0-100.
    quality: f32,
    context: u32,
    report: FitReport,
    tps: Option<f32>,
    measured: bool,
    /// The model cannot hold the whole conversation.
    short_context: bool,
    /// Busy-machine multiplier already folded into `score.fit` (1.0 = none).
    busy: f32,
    score: ScoreBreakdown,
    status: Status,
    rejected: Option<String>,
    /// The user's priorities (exponents on quality, speed, conditions, headroom).
    prio: Priorities,
    /// What its status would be if the user had not blocked it.
    unblocked: Option<Status>,
}

impl Scored<'_> {
    /// Everything but battery and heat, with the user's priorities applied.
    fn nominal_total(&self) -> f32 {
        let s = &self.score;
        let p = &self.prio;
        s.quality.powf(p.quality) * s.fit * s.speed.powf(p.speed) * s.feedback * s.installed * s.headroom.powf(p.headroom)
    }

    /// The full score: `nominal_total` times battery and heat.
    fn full_total(&self) -> f32 {
        self.nominal_total() * self.score.conditions.powf(self.prio.battery)
    }

    fn candidate(&self) -> Candidate {
        Candidate {
            model_id: self.entry.id.clone(),
            quant: self.file.quant.clone(),
            fit: self.report.verdict,
            context_tokens: self.context,
            est_tokens_per_sec: self.tps,
            score: self.score,
            rejected: self.rejected.clone(),
        }
    }
}

/// Measured decode speed if we have one, else the bandwidth estimate (halved
/// when the model runs split with the CPU).
fn speed_of(
    hw: &HardwareSnapshot,
    speeds: Option<&SpeedTable>,
    m: &ModelEntry,
    file: &ModelFile,
    verdict: FitVerdict,
) -> (Option<f32>, bool) {
    if let Some(s) = speeds.and_then(|t| t.get(&m.id, &file.quant))
        && s.samples > 0
        && s.decode_tps > 0.0
    {
        return (Some(s.decode_tps), true);
    }
    let est = memory::est_decode_tps(hw, m, file).filter(|t| t.is_finite() && *t > 0.0);
    let est = if verdict == FitVerdict::Split { est.map(|t| t / 2.0) } else { est };
    (est, false)
}

/// How hard battery and heat push toward smaller models, 0 (no push) to 0.9.
fn condition_strength(hw: &HardwareSnapshot) -> f32 {
    let mut p: f32 = 0.0;
    if hw.power == PowerSource::Battery {
        p += 0.25;
        if hw.battery_percent.is_some_and(|b| b <= 20) {
            p += 0.15;
        }
    }
    p += match hw.thermal {
        ThermalState::Nominal => 0.0,
        ThermalState::Fair => 0.2,
        ThermalState::Serious => 0.5,
        ThermalState::Critical => 0.8,
    };
    p.min(0.9)
}

/// Conditions multiplier: energy per token follows the bytes read per token
/// (active weights), measured against the memory available to AI.
fn conditions_factor(hw: &HardwareSnapshot, m: &ModelEntry, file: &ModelFile) -> f32 {
    let p = condition_strength(hw);
    if p == 0.0 {
        return 1.0;
    }
    let active_share = (m.compute_params_b() / m.params_b.max(0.001)).clamp(0.01, 1.0) as f64;
    let share = (file.size_bytes as f64 * active_share / hw.ai_budget_bytes.max(1) as f64).min(1.0);
    (1.0 - p * share as f32).clamp(0.1, 1.0)
}

fn conditions_cause(hw: &HardwareSnapshot) -> String {
    let mut parts = Vec::new();
    if hw.power == PowerSource::Battery {
        match hw.battery_percent {
            Some(b) => parts.push(format!("on battery ({b}%)")),
            None => parts.push("on battery".to_string()),
        }
    }
    match hw.thermal {
        ThermalState::Nominal => {}
        ThermalState::Fair => parts.push("warm".to_string()),
        ThermalState::Serious => parts.push("running hot".to_string()),
        ThermalState::Critical => parts.push("very hot".to_string()),
    }
    parts.join(" and ")
}

/// Best first: higher total, then smaller weights, then id (stable output).
fn by_total(a: &Scored, b: &Scored) -> Ordering {
    b.score
        .total
        .partial_cmp(&a.score.total)
        .unwrap_or(Ordering::Equal)
        .then(a.weights.cmp(&b.weights))
        .then(a.entry.id.cmp(&b.entry.id))
}

/// Evaluate one model: context, fit, speed and the nominal score.
fn evaluate<'a>(
    m: &'a ModelEntry,
    cls: &Classification,
    ctx: &PickContext,
    hw: &HardwareSnapshot,
    allow_download: bool,
    installed_bonus: bool,
) -> Scored<'a> {
    let task = cls.task;
    let file = m.default_file();
    let installed = ctx.installed.contains(&m.id);
    let with_mmproj = cls.needs_vision;
    let quality = capable_quality(m, cls);
    let needed = cls.context_tokens_needed.max(MIN_CONTEXT);
    let target = default_context(task, needed).div_ceil(CONTEXT_STEP).saturating_mul(CONTEXT_STEP);
    let cap = memory::max_context(hw, m, file, with_mmproj, 1);
    let context = if cap == 0 { MIN_CONTEXT } else { target.min(cap).max(MIN_CONTEXT) };
    let report = memory::fit_model(hw, m, file, with_mmproj, context, 1);
    let short_context = cap > 0 && context < needed;
    let (tps, measured) = speed_of(hw, ctx.speeds.or(ctx.feedback.map(|f| &f.data.speeds)), m, file, report.verdict);

    let (status, rejected) = if quality <= 0.0 {
        let why = if router_only(m) {
            "request-sorting model only, not for answers".to_string()
        } else if cls.needs_vision {
            "cannot read images (no vision projector)".to_string()
        } else {
            format!("not rated for {}", task_noun(task))
        };
        (Status::Incapable, Some(why))
    } else if !installed && !allow_download {
        (Status::NotDownloaded, Some("not downloaded, and downloads are off".to_string()))
    } else if cap == 0 || !report.verdict.fits() {
        (Status::NoFit, Some(format!("does not fit: {}", report.reason)))
    } else {
        (Status::Viable, None)
    };

    let mut fit = match report.verdict {
        FitVerdict::Comfortable => 1.0,
        FitVerdict::Tight => tight_fit(task),
        FitVerdict::Split => SPLIT_FIT,
        FitVerdict::NoFit => 0.0,
    };
    if short_context {
        // Losing part of a long document hurts more than trimming old chat.
        let exp = if task == TaskKind::LongDocument { 1.0 } else { 0.5 };
        fit *= (context as f32 / needed as f32).powf(exp);
    }
    // Other apps holding memory make a squeeze worse; prefer a comfortable model.
    let busy = memory::busy_factor(hw, &report);
    fit *= busy;
    let (target_tps, power) = speed_target(task);
    let speed = match tps {
        Some(t) => (t / target_tps).min(1.0).powf(power).max(0.05),
        None => UNKNOWN_SPEED_FACTOR,
    };
    let feedback = ctx.feedback.map(|f| f.adjustment(&m.id, task)).unwrap_or(1.0);
    let bonus = if installed_bonus && installed { INSTALLED_BONUS } else { 1.0 };
    let headroom = headroom_factor(hw, report.need.total());
    let blocked = ctx.controls.is_some_and(|c| c.models.blocked.iter().any(|b| b == &m.id));
    let (status, rejected, unblocked) =
        if blocked { (Status::Blocked, Some(BLOCKED_REASON.to_string()), Some(status)) } else { (status, rejected, None) };

    let mut s = Scored {
        entry: m,
        file,
        installed,
        weights: memory::weights_bytes(m, file, with_mmproj),
        quality,
        context,
        report,
        tps,
        measured,
        short_context,
        busy,
        score: ScoreBreakdown {
            quality: quality / 100.0,
            fit,
            speed,
            feedback,
            installed: bonus,
            conditions: 1.0,
            headroom,
            total: 0.0,
        },
        status,
        rejected,
        prio: priorities(ctx),
        unblocked,
    };
    if s.status == Status::Viable {
        s.score.total = s.nominal_total();
    }
    s
}

/// Moves the chosen model to its `HIGH_QUANT` file when that is the better
/// trade: the 8-bit file fits comfortably at the same context with no shortfall
/// against the machine's current load, and its speed (measured or estimated)
/// stays at or above the task's target. Not for splittable (team) requests. The
/// model is chosen on its default file first, so this never changes which model
/// wins. Callers skip it on battery or heat (more bytes per token costs energy).
/// Returns true when it switched.
fn upgrade_quant(best: &mut Scored, cls: &Classification, ctx: &PickContext, hw: &HardwareSnapshot) -> bool {
    let m = best.entry;
    let Some(file) = m.file(HIGH_QUANT) else { return false };
    // A research team runs several helpers on this model at once: they share
    // its speed, and every helper's memory comes on top.
    if cls.splittable || best.status != Status::Viable || file.size_bytes <= best.file.size_bytes {
        return false;
    }
    let report = memory::fit_model(hw, m, file, cls.needs_vision, best.context, 1);
    if report.verdict != FitVerdict::Comfortable || memory::ram_shortfall(hw, &report.need) > 0 {
        return false;
    }
    let (tps, measured) = speed_of(hw, ctx.speeds.or(ctx.feedback.map(|f| &f.data.speeds)), m, file, report.verdict);
    let (target_tps, power) = speed_target(cls.task);
    let Some(t) = tps.filter(|t| *t >= target_tps) else { return false };
    best.file = file;
    best.weights = memory::weights_bytes(m, file, cls.needs_vision);
    best.report = report;
    best.tps = tps;
    best.measured = measured;
    best.score.speed = (t / target_tps).min(1.0).powf(power).max(0.05);
    best.score.headroom = headroom_factor(hw, best.report.need.total());
    best.score.total = best.full_total();
    true
}

fn pick_inner(
    cls: &Classification,
    ctx: &PickContext,
    hw: &HardwareSnapshot,
    allow_download: bool,
    installed_bonus: bool,
) -> Result<(Pick, Scoreboard), PickError> {
    let task = cls.task;
    let prio = priorities(ctx);
    let mut all: Vec<Scored> = ctx
        .catalog
        .models
        .iter()
        .filter(|m| !m.files.is_empty() && (!ctx.curated_only || m.curated))
        // A file the user added that has gone missing cannot be downloaded again.
        .filter(|m| m.files[0].local_path.is_none() || ctx.installed.contains(&m.id))
        .map(|m| evaluate(m, cls, ctx, hw, allow_download, installed_bonus))
        .collect();

    if !all.iter().any(|c| c.status == Status::Viable) && all.iter().any(|c| c.unblocked == Some(Status::Viable)) {
        return Err(PickError::NothingFits(format!(
            "every model that could do {} here is blocked by you (unblock one in Controls, Models)",
            task_noun(task)
        )));
    }
    if !all.iter().any(|c| c.status < Status::NotDownloaded) {
        return Err(PickError::NoCapableModel(task));
    }
    if !all.iter().any(|c| c.status == Status::Viable) {
        let smallest = all
            .iter()
            .filter(|c| c.status == Status::NoFit)
            .min_by_key(|c| c.report.need.total())
            .expect("a capable, available model exists");
        return Err(PickError::NothingFits(format!(
            "the smallest model that can do {} ({}) {}",
            task_noun(task),
            smallest.entry.name,
            smallest.report.reason
        )));
    }

    // Unconstrained pick first: battery and heat may only choose smaller.
    // A battery priority of 0 ignores battery and heat completely.
    all.sort_by(by_total);
    let nominal = all.iter().find(|c| c.status == Status::Viable).expect("viable exists");
    let nominal_id = nominal.entry.id.clone();
    let nominal_name = nominal.entry.name.clone();
    let nominal_weights = nominal.weights;
    let constrained = hw.is_constrained() && prio.battery > 0.0;
    let mut switched_hot = false;
    if constrained {
        let hot = hw.thermal >= ThermalState::Serious;
        let clearly_smaller = (nominal_weights as f64 * HOT_SIZE_SHARE) as u64;
        let has_smaller = all.iter().any(|c| c.status == Status::Viable && c.weights <= clearly_smaller);
        let limit = if hot && has_smaller { clearly_smaller } else { nominal_weights };
        switched_hot = hot && has_smaller;
        let cause = conditions_cause(hw);
        for c in all.iter_mut().filter(|c| c.status == Status::Viable) {
            c.score.conditions = conditions_factor(hw, c.entry, c.file);
            c.score.total = c.full_total();
            if c.weights > limit {
                c.status = Status::Conditions;
                c.rejected = Some(format!("set aside while the {} is {cause}: larger than the plugged-in choice", crate::hardware::machine_word()));
            }
        }
        all.sort_by(by_total);
    }

    // Viable best first, then the rejected ones grouped by reason, best quality first.
    all.sort_by(|a, b| {
        a.status.cmp(&b.status).then_with(|| {
            if a.status == Status::Viable {
                by_total(a, b)
            } else {
                b.quality.partial_cmp(&a.quality).unwrap_or(Ordering::Equal).then(a.entry.id.cmp(&b.entry.id))
            }
        })
    });

    // The user's pin for this task wins when the model can run it here.
    let mut notes = Vec::new();
    let mut pinned = false;
    if let Some(pin) = ctx.controls.and_then(|c| c.models.pinned.get(&task)) {
        let pin_name = ctx.catalog.get(pin).map_or_else(|| pin.clone(), |m| m.name.clone());
        match all.iter().position(|c| &c.entry.id == pin) {
            Some(i) if matches!(all[i].status, Status::Viable | Status::Conditions) => {
                let mut chosen = all.remove(i);
                if chosen.status == Status::Conditions {
                    chosen.status = Status::Viable;
                    chosen.rejected = None;
                    notes.push(format!(
                        "Your pin for {}: {pin_name}, used although the {} is {} (it is larger than the plugged-in choice).",
                        task_noun(task),
                        crate::hardware::machine_word(),
                        conditions_cause(hw)
                    ));
                } else {
                    notes.push(format!("Your pin for {}: {pin_name}.", task_noun(task)));
                }
                all.insert(0, chosen);
                pinned = true;
            }
            Some(i) => notes.push(format!(
                "Your pin for {} ({pin_name}) was not used because it {}; the app chose automatically instead.",
                task_noun(task),
                all[i].rejected.as_deref().map_or("cannot be used here".to_string(), plain_rejection)
            )),
            None => notes.push(format!(
                "Your pin for {} ({pin_name}) was not used because that model is not available here; the app chose automatically instead.",
                task_noun(task)
            )),
        }
    }
    let blocked: Vec<&str> = all.iter().filter(|c| c.status == Status::Blocked).map(|c| c.entry.name.as_str()).collect();
    if !blocked.is_empty() {
        notes.push(format!("Left out because you blocked {}: {}.", if blocked.len() == 1 { "it" } else { "them" }, blocked.join(", ")));
    }

    let upgraded = !constrained && upgrade_quant(&mut all[0], cls, ctx, hw);
    let best = &all[0];
    let mut reasons = if pinned {
        pinned_reasons(cls, best, hw)
    } else {
        reasons(cls, best, &all, hw, constrained, &nominal_id, &nominal_name, switched_hot)
    };
    if pinned {
        reasons.insert(1, notes[0].clone());
    }
    if upgraded {
        reasons.push(format!(
            "{HIGH_QUANT_REASON} ({}, {:.1} GB) instead of the default 4-bit one: it fits comfortably and stays fast enough, \
             and loses less quality to compression.",
            best.file.quant,
            gb(best.file.size_bytes)
        ));
    }
    let alternatives = all.iter().skip(1).take(MAX_ALTERNATIVES).map(Scored::candidate).collect();
    let board = Scoreboard {
        task: Some(task),
        rows: all.iter().enumerate().map(|(i, c)| score_row(c, cls, hw, i == 0)).collect(),
        notes,
    };

    let pick = Pick {
        model_id: best.entry.id.clone(),
        quant: best.file.quant.clone(),
        context_tokens: best.context,
        task,
        classification: cls.clone(),
        fit: best.report.verdict,
        score: best.score,
        est_tokens_per_sec: best.tps,
        with_mmproj: cls.needs_vision,
        thinking: task == TaskKind::Reasoning && best.entry.thinking_toggle,
        needs_download: !best.installed,
        reasons,
        alternatives,
    };
    Ok((pick, board))
}

/// "does not fit: ..." as a clause after "because it".
pub fn plain_rejection(why: &str) -> String {
    if let Some(rest) = why.strip_prefix("does not fit: ") {
        format!("does not fit in memory ({rest})")
    } else if why.starts_with("cannot ") {
        why.to_string()
    } else if why.starts_with("not ") {
        format!("is {why}")
    } else if why.starts_with("request-sorting") {
        format!("is a {why}")
    } else {
        format!("was {why}")
    }
}

/// Reasons for a pinned model: the task, the pin, memory, speed, context.
fn pinned_reasons(cls: &Classification, best: &Scored, hw: &HardwareSnapshot) -> Vec<String> {
    let mut out = Vec::new();
    let lead = if cls.confidence >= 0.75 { "This looks like" } else { "This is probably" };
    if cls.signals.is_empty() {
        out.push(format!("{lead} {}.", task_phrase(cls.task)));
    } else {
        out.push(format!("{lead} {} ({}).", task_phrase(cls.task), cls.signals.join(", ")));
    }
    out.push(format!(
        "Uses about {:.1} of {:.1} GB available to AI{}.",
        gb(best.report.need.total()),
        gb(hw.ai_budget_bytes),
        if best.report.verdict == FitVerdict::Tight { "; that is a tight fit, so other big apps may slow it down" } else { "" }
    ));
    match best.tps {
        Some(t) if best.measured => out.push(format!("About {t:.0} tokens/s on this machine (measured).")),
        Some(t) => out.push(format!("About {t:.0} tokens/s on this machine (estimated from memory bandwidth).")),
        None => out.push("Speed on this hardware is not known yet.".to_string()),
    }
    out.push(format!("Context set to {} tokens.", fmt_thousands(best.context as u64)));
    if cls.task == TaskKind::Reasoning && best.entry.thinking_toggle {
        out.push("Thinking mode is on, so it works through the problem before answering.".to_string());
    }
    if !best.installed {
        out.push(format!("Needs a one-time download of about {:.1} GB.", gb(best.weights)));
    }
    out
}

/// The user's priorities, or version 1's when there are no controls.
fn priorities(ctx: &PickContext) -> Priorities {
    ctx.controls.map(|c| c.priorities).unwrap_or_default()
}

/// Share of this machine's memory left free for other apps with the model
/// loaded, at least `MIN_HEADROOM`.
pub fn headroom_factor(hw: &HardwareSnapshot, need_bytes: u64) -> f32 {
    let total = hw.total_memory_bytes.max(1) as f64;
    let free = (total - need_bytes as f64) / total;
    (free as f32).clamp(MIN_HEADROOM, 1.0)
}

/// One scoreboard row with every factor, its weight and a plain explanation.
fn score_row(c: &Scored, cls: &Classification, hw: &HardwareSnapshot, chosen: bool) -> ScoreRow {
    let s = &c.score;
    let p = &c.prio;
    let task = cls.task;
    let (target, _) = speed_target(task);
    let factor = |key: &str, label: &str, value: f32, weight: f32, explain: String| Factor {
        key: key.to_string(),
        label: label.to_string(),
        value,
        weight,
        explain,
    };
    let fit_explain = match c.report.verdict {
        FitVerdict::Comfortable => format!(
            "Fits comfortably: needs about {:.1} of the {:.1} GB this {} can use for AI.",
            gb(c.report.need.total()),
            gb(hw.ai_budget_bytes),
            crate::hardware::machine_word()
        ),
        FitVerdict::Tight => format!(
            "A tight fit: needs about {:.1} of {:.1} GB, so other big apps may slow it down.",
            gb(c.report.need.total()),
            gb(hw.ai_budget_bytes)
        ),
        FitVerdict::Split => "Only fits split between the graphics chip and the main processor, which is slower.".to_string(),
        FitVerdict::NoFit => format!("Does not fit: {}.", c.report.reason),
    };
    let fit_explain = if c.short_context {
        format!("{fit_explain} It cannot hold the whole conversation, which costs points.")
    } else if c.busy < 1.0 {
        format!("{fit_explain} Other apps hold a lot of memory right now, which costs points.")
    } else {
        fit_explain
    };
    let speed_explain = match c.tps {
        Some(t) => format!(
            "About {t:.0} tokens per second here ({}); {target:.0} feels fast enough for {}.",
            if c.measured { "measured" } else { "estimated from memory speed" },
            task_noun(task)
        ),
        None => "Its speed on this machine is not known yet.".to_string(),
    };
    let feedback_explain = if (s.feedback - 1.0).abs() < 0.005 {
        "No thumbs up or down for this kind of question yet, so no change.".to_string()
    } else if s.feedback > 1.0 {
        format!("Your thumbs up for {} move it up (x{:.2}).", task_noun(task), s.feedback)
    } else {
        format!("Your thumbs down and retries for {} move it down (x{:.2}).", task_noun(task), s.feedback)
    };
    let conditions_explain = if s.conditions >= 0.9995 {
        if hw.is_constrained() && p.battery == 0.0 {
            "You set battery and heat to not matter, so no change.".to_string()
        } else if hw.is_constrained() {
            format!("The {} is {}, but this choice was not marked down.", crate::hardware::machine_word(), conditions_cause(hw))
        } else {
            "Plugged in and cool, so no change.".to_string()
        }
    } else {
        format!("The {} is {}, so bigger models are marked down to save power and heat.", crate::hardware::machine_word(), conditions_cause(hw))
    };
    let headroom_explain = format!(
        "Leaves about {:.0}% of this {}'s {:.0} GB free for other apps.{}",
        s.headroom * 100.0,
        crate::hardware::machine_word(),
        gb(hw.total_memory_bytes),
        if p.headroom == 0.0 { " It does not count unless you raise \"Room for other apps\" in Controls." } else { "" }
    );
    ScoreRow {
        model_id: c.entry.id.clone(),
        name: c.entry.name.clone(),
        installed: c.installed,
        fit: c.report.verdict,
        factors: vec![
            factor(
                "quality",
                "Good at this task",
                s.quality,
                p.quality,
                if c.quality > 0.0 && crate::custom::is_custom_entry(c.entry) {
                    format!(
                        "Your model (quality is an estimate): about {:.0} out of 100 for {}, guessed from its size.",
                        c.quality,
                        task_noun(task)
                    )
                } else if c.quality > 0.0 {
                    format!("Scores {:.0} out of 100 on public tests for {}.", c.quality, task_noun(task))
                } else {
                    "Cannot do this kind of task.".to_string()
                },
            ),
            factor("fit", "Fits in memory", s.fit, 1.0, fit_explain),
            factor("speed", "Fast enough", s.speed, p.speed, speed_explain),
            factor("feedback", "Your ratings", s.feedback, 1.0, feedback_explain),
            factor(
                "installed",
                "Already downloaded",
                s.installed,
                1.0,
                if s.installed > 1.0 {
                    format!("Already on this {}, so a small bonus: no download wait.", crate::hardware::machine_word())
                } else if c.installed {
                    format!("Already on this {}.", crate::hardware::machine_word())
                } else {
                    "Not downloaded yet.".to_string()
                },
            ),
            factor("conditions", "Battery and heat", s.conditions, p.battery, conditions_explain),
            factor("headroom", "Room for other apps", s.headroom, p.headroom, headroom_explain),
        ],
        total: if c.status == Status::Viable { s.total } else { 0.0 },
        chosen,
        rejected: if chosen { None } else { c.rejected.clone() },
        tokens_per_sec: c.tps,
    }
}

#[allow(clippy::too_many_arguments)]
fn reasons(
    cls: &Classification,
    best: &Scored,
    all: &[Scored],
    hw: &HardwareSnapshot,
    constrained: bool,
    nominal_id: &str,
    nominal_name: &str,
    switched_hot: bool,
) -> Vec<String> {
    let task = cls.task;
    let name = &best.entry.name;
    let mut out = Vec::new();

    // Task and evidence.
    let lead = if cls.confidence >= 0.75 { "This looks like" } else { "This is probably" };
    if cls.signals.is_empty() {
        out.push(format!("{lead} {}.", task_phrase(task)));
    } else {
        out.push(format!("{lead} {} ({}).", task_phrase(task), cls.signals.join(", ")));
    }

    // Why this model.
    let stronger = all
        .iter()
        .filter(|c| c.status == Status::Viable && c.quality > best.quality)
        .max_by(|a, b| a.quality.partial_cmp(&b.quality).unwrap_or(Ordering::Equal));
    let set_aside_stronger = all.iter().any(|c| c.status == Status::Conditions && c.quality > best.quality);
    match stronger {
        None if set_aside_stronger => out.push(format!(
            "{name} is the strongest model for {} within the current battery and heat limits ({:.0}/100).",
            task_noun(task),
            best.quality
        )),
        None => out.push(format!(
            "{name} is the strongest model for {} that fits this {} ({:.0}/100).",
            task_noun(task),
            crate::hardware::machine_word(),
            best.quality
        )),
        Some(s) => {
            let why = if s.report.verdict > best.report.verdict {
                "would be a tighter fit in memory".to_string()
            } else if s.score.speed < best.score.speed {
                match s.tps {
                    Some(t) => format!("runs slower here (about {t:.0} tokens/s)"),
                    None => "runs slower here".to_string(),
                }
            } else if s.short_context && !best.short_context {
                "cannot hold the whole conversation".to_string()
            } else if s.score.feedback < best.score.feedback {
                "your ratings marked it down".to_string()
            } else {
                "comes out lower overall".to_string()
            };
            out.push(format!(
                "{name} gives the best balance of quality, speed and memory for {}; {} scores higher ({:.0} vs {:.0}) but {why}.",
                task_noun(task),
                s.entry.name,
                s.quality,
                best.quality
            ));
        }
    }

    // Memory.
    let need = best.report.need.total();
    let mut mem = format!("Uses about {:.1} of {:.1} GB available to AI", gb(need), gb(hw.ai_budget_bytes));
    if cls.needs_vision {
        mem.push_str(", including the vision projector");
    }
    match best.report.verdict {
        FitVerdict::Tight => mem.push_str("; that is a tight fit, so other big apps may slow it down."),
        FitVerdict::Split => mem.push_str("; it runs split between the graphics card and the CPU, which is slower."),
        _ => mem.push('.'),
    }
    out.push(mem);
    if all.iter().any(|c| c.status == Status::Viable && c.busy < 1.0) {
        out.push(format!(
            "Other apps hold a lot of memory right now (about {:.1} GB free), so models that would squeeze it were marked down.",
            gb(hw.available_memory_bytes)
        ));
    }

    // Speed.
    match best.tps {
        Some(t) if best.measured => out.push(format!("About {t:.0} tokens/s on this machine (measured).")),
        Some(t) => out.push(format!("About {t:.0} tokens/s on this machine (estimated from memory bandwidth).")),
        None => out.push("Speed on this hardware is not known yet.".to_string()),
    }

    // Context.
    if best.short_context {
        let what = if task == TaskKind::LongDocument {
            "the document will be trimmed to what fits"
        } else {
            "the oldest messages will be trimmed"
        };
        out.push(format!(
            "This needs about {} tokens of context but {} tops out at {} here, so {what}.",
            fmt_thousands(cls.context_tokens_needed as u64),
            name,
            fmt_thousands(best.context as u64)
        ));
    } else {
        out.push(format!("Context set to {} tokens.", fmt_thousands(best.context as u64)));
    }

    // Battery and heat.
    if constrained {
        let cause = conditions_cause(hw);
        if best.entry.id != nominal_id {
            let goal = if switched_hot { "to cut heat" } else { "to save power" };
            out.push(format!(
                "The {mac} is {cause}, so {name} was chosen over {nominal_name} (the plugged-in choice) {goal}.",
                mac = crate::hardware::machine_word()
            ));
        } else {
            out.push(format!(
                "The {mac} is {cause}; no smaller model is a better trade, so {name} stays (never larger than the plugged-in choice).",
                mac = crate::hardware::machine_word()
            ));
        }
    }

    // Feedback.
    let adj = best.score.feedback;
    if (adj - 1.0).abs() > 0.005 {
        let dir = if adj > 1.0 { "up" } else { "down" };
        out.push(format!("Your past ratings move {name} {dir} for {} (x{adj:.2}).", task_noun(task)));
    }

    if task == TaskKind::Reasoning && best.entry.thinking_toggle {
        out.push("Thinking mode is on, so it works through the problem before answering.".to_string());
    }
    if cls.needs_vision {
        out.push("Loads the vision projector to read the image.".to_string());
    }
    if !best.installed {
        out.push(format!("Needs a one-time download of about {:.1} GB.", gb(best.weights)));
    }
    out
}

/// Best model for this classification on this machine. Never returns a model
/// that does not fit. Sets context length and thinking mode.
pub fn pick(cls: &Classification, ctx: &PickContext) -> Result<Pick, PickError> {
    pick_scored(cls, ctx).map(|(pick, _)| pick)
}

/// `pick`, plus the scoreboard behind it: every candidate (chosen first,
/// rejected last) with each factor, the user's weight on it and a plain
/// explanation, and notes on pins and blocks.
pub fn pick_scored(cls: &Classification, ctx: &PickContext) -> Result<(Pick, Scoreboard), PickError> {
    pick_inner(cls, ctx, ctx.hardware, ctx.allow_download, true)
}

/// Version 2: the pick if every model were downloaded (downloads allowed, no
/// bonus for the ones already on disk), for "would be picked if you download it".
pub fn pick_if_all_downloaded(cls: &Classification, ctx: &PickContext) -> Result<Pick, PickError> {
    pick_inner(cls, ctx, ctx.hardware, true, false).map(|(pick, _)| pick)
}

/// The model to set up on first launch (what a typical chat on this machine
/// should use). Ignores what is installed: this is what we download.
///
/// Scored for a typical chat (16,384 tokens of context) with downloads allowed,
/// no bonus for installed models, and as if plugged in, cool and idle, so a first
/// launch on battery or next to busy apps does not download a smaller model than
/// the machine deserves.
pub fn default_model(ctx: &PickContext) -> Result<Pick, PickError> {
    let cls = Classification {
        task: TaskKind::Chat,
        confidence: 1.0,
        source: ClassifierSource::Fallback,
        needs_vision: false,
        needs_tools: false,
        context_tokens_needed: TYPICAL_CHAT_CONTEXT,
        splittable: false,
        signals: vec!["typical chat, first-launch default".to_string()],
    };
    let mut hw = ctx.hardware.clone();
    hw.power = PowerSource::Ac;
    hw.thermal = ThermalState::Nominal;
    // What the machine deserves, not what happens to be free at first launch.
    hw.available_memory_bytes = hw.total_memory_bytes;
    pick_inner(&cls, ctx, &hw, true, false).map(|(pick, _)| pick)
}

