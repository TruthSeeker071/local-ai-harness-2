//! Part D: agent manager. Decides one model alone or a lead agent plus helpers,
//! and how many helpers this machine can afford.
//!
//! - Simple task: one model, no team.
//! - Big task that splits into independent parts: the lead plans, helpers run in
//!   parallel, the lead merges. Teams cost ~15x the work of plain chat, so only
//!   when it pays off; poor fit when parts depend on each other (most coding).
//! - Helpers share one loaded model; each adds only its own KV cache. Max helpers
//!   = memory left after the model / KV per helper, lowered on battery or heat
//!   (Apple: defer background work at Fair; at Serious pause helpers first).

use crate::catalog::{Catalog, ModelEntry, ModelFile, Role};
use crate::hardware::{HardwareSnapshot, PowerSource, ThermalState};
use crate::memory::{self, FitVerdict, Need};
use crate::picker::{Classification, Pick};
use crate::task::TaskKind;
use serde::{Deserialize, Serialize};

pub mod mcp;
pub mod orchestrator;
pub mod permission;
pub mod tools;

pub use orchestrator::{run_solo_agent, run_solo_agent_with_context, run_team, AgentEvent, SubTask, TeamOutcome, TeamRuntime};
pub use permission::{PermissionDecision, PermissionGate, PermissionRequest};
pub use tools::{Risk, Tool, ToolRegistry, ToolSpec};

/// Upper bound on helpers running at once, whatever the memory says.
pub const MAX_PARALLEL_HELPERS: u32 = 6;
/// Upper bound on subtasks the lead may create.
pub const MAX_SUBTASKS: u32 = 8;
/// Context each helper gets by default (its instructions, tool results, notes).
pub const DEFAULT_HELPER_CONTEXT: u32 = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamMode {
    /// One model answers directly (it may still use tools).
    Solo,
    /// Lead plans, helpers work, lead merges.
    Team,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamPlan {
    pub mode: TeamMode,
    /// Helpers that run at the same time. 1 means helpers take turns.
    pub helpers_parallel: u32,
    /// Most subtasks the lead may create.
    pub max_subtasks: u32,
    pub ctx_per_helper: u32,
    /// Context for the lead (planning and merging all helper results).
    pub lead_ctx: u32,
    /// Slots to start on the main engine. When helpers share the lead model this
    /// is `helpers_parallel` (the lead plans before and merges after helpers run,
    /// reusing a slot); every slot gets `max(lead_ctx, ctx_per_helper)`.
    /// With a separate helper model it is 1: the main engine holds only the lead
    /// (`lead_ctx`), and a second engine runs the helper model with
    /// `helpers_parallel` slots of `ctx_per_helper` each.
    pub engine_slots: u32,
    /// A separate small helper model (64 GB+ machines). None = helpers share the
    /// lead model.
    pub helper_model_id: Option<String>,
    /// Set when heat or battery reduced the team ("paused helpers: thermal serious").
    pub limited_by: Option<String>,
    pub reasons: Vec<String>,
}

impl TeamPlan {
    pub fn solo(ctx: u32, reason: &str) -> TeamPlan {
        TeamPlan {
            mode: TeamMode::Solo,
            helpers_parallel: 0,
            max_subtasks: 0,
            ctx_per_helper: 0,
            lead_ctx: ctx,
            engine_slots: 1,
            helper_model_id: None,
            limited_by: None,
            reasons: vec![reason.to_string()],
        }
    }

    /// Context per engine slot when helpers share the lead model.
    pub fn ctx_per_slot(&self) -> u32 {
        self.lead_ctx.max(self.ctx_per_helper)
    }
}

/// Decide solo versus team for this request on this machine.
///
/// Team only when the classification is splittable (Research) and the machine
/// can afford it. Helper count comes from `memory::max_parallel` with the picked
/// model, then: battery halves it, thermal Fair caps at 2, Serious or Critical
/// forces 1 (helpers take turns). On 64 GB+ with a catalog model that has the
/// Helper role and fits beside the lead, use it as a separate helper model.
/// 8-16 GB machines run helpers one at a time; 24-48 GB a few share the model.
///
/// Details:
/// - `lead_ctx` = `max(pick.context_tokens, 16384)`, lowered only if the lead
///   cannot hold that much with one slot.
/// - Helpers sharing the lead model each get a slot of
///   `max(lead_ctx, ctx_per_helper)`; their count is what fits in memory, capped
///   by total RAM (up to 16 GiB: 1, up to 48 GiB: 3, above: 6), then by battery
///   and heat. `engine_slots` = `helpers_parallel`.
/// - Separate helper model (total RAM >= 64 GiB): the Helper-role model with the
///   best tool-use score whose weights and KV fit beside the lead (lead weights,
///   lead KV for one slot, helper weights, helper KV per helper, both engines'
///   overheads) with at least as many helpers as sharing would give. Then
///   `engine_slots` = 1 (the main engine holds only the lead) and
///   `helpers_parallel` counts the helper engine's slots, `ctx_per_helper` each.
pub fn plan_team(cls: &Classification, pick: &Pick, hw: &HardwareSnapshot, catalog: &Catalog) -> TeamPlan {
    if cls.task != TaskKind::Research {
        return TeamPlan::solo(pick.context_tokens, &format!("{} task: one model answers directly", cls.task));
    }
    if !cls.splittable {
        return TeamPlan::solo(
            pick.context_tokens,
            "research task without independent parts: one model works through it, using tools as needed",
        );
    }
    let Some(lead) = catalog.get(&pick.model_id) else {
        return TeamPlan::solo(
            pick.context_tokens,
            &format!("{} is not in the catalog: one model answers", pick.model_id),
        );
    };
    let Some(lead_file) = lead.file(&pick.quant).or(lead.files.first()) else {
        return TeamPlan::solo(pick.context_tokens, &format!("{} has no model file: one model answers", lead.name));
    };
    let mmproj = pick.with_mmproj;

    // The lead needs room to plan and to merge every helper's notes.
    let lead_fit_ctx = memory::max_context(hw, lead, lead_file, mmproj, 1);
    if lead_fit_ctx < memory::MIN_CONTEXT {
        return TeamPlan::solo(
            pick.context_tokens,
            &format!("{} leaves no room for helpers on this machine: one model answers", lead.name),
        );
    }
    let lead_ctx = pick.context_tokens.max(MIN_LEAD_CONTEXT).min(lead_fit_ctx);

    // Helpers sharing the lead model: one slot each beside one loaded copy.
    let mut ctx_per_helper = DEFAULT_HELPER_CONTEXT;
    let ctx_per_slot = lead_ctx.max(ctx_per_helper);
    let mut mem_helpers = memory::max_parallel(hw, lead, lead_file, ctx_per_slot, MAX_PARALLEL_HELPERS);
    while mem_helpers > 0
        && !team_fits(memory::fit_model(hw, lead, lead_file, mmproj, ctx_per_slot, mem_helpers).verdict, mem_helpers)
    {
        mem_helpers -= 1;
    }
    if mem_helpers == 0 {
        return TeamPlan::solo(
            pick.context_tokens,
            &format!("{} leaves no room for helpers on this machine: one model answers", lead.name),
        );
    }
    ctx_per_helper = ctx_per_helper
        .min(memory::max_context(hw, lead, lead_file, mmproj, mem_helpers))
        .max(memory::MIN_CONTEXT);

    let tier_cap = if hw.total_memory_bytes <= 16 * GIB {
        1
    } else if hw.total_memory_bytes <= 48 * GIB {
        3
    } else {
        MAX_PARALLEL_HELPERS
    };
    let base = mem_helpers.min(tier_cap);

    let gb = (hw.total_memory_bytes as f64 / GIB as f64).round() as u64;
    let machine = if hw.is_apple_silicon() { format!("{gb} GB Mac") } else { format!("{gb} GB machine") };
    let mut reasons = vec!["research task that splits into independent parts: a lead plans, helpers work, the lead merges".to_string()];

    // Separate helper model on big machines.
    let separate = if hw.total_memory_bytes >= 64 * GIB {
        best_helper_model(hw, catalog, lead, lead_file, mmproj, lead_ctx, base, tier_cap)
    } else {
        None
    };

    let (raw, helper_model_id, engine_slots_shared) = match &separate {
        Some((helper, n, hctx)) => {
            ctx_per_helper = *hctx;
            (*n, Some(helper.id.clone()), false)
        }
        None => {
            if mem_helpers < tier_cap {
                reasons.push(format!(
                    "memory fits {mem_helpers} helper slot{} of {ctx_per_slot} tokens beside {}",
                    if mem_helpers == 1 { "" } else { "s" },
                    lead.name
                ));
            }
            (base, None, true)
        }
    };

    let (helpers, limits, condition_reasons) = apply_conditions(hw, raw);

    match &separate {
        Some((helper, _, _)) if helpers == 1 => reasons.push(format!(
            "{gb} GB: lead {} plus {} helpers taking turns",
            lead.name, helper.name
        )),
        Some((helper, _, _)) => reasons.push(format!(
            "{gb} GB: lead {} plus {helpers} {} helpers at once",
            lead.name, helper.name
        )),
        None if helpers == 1 => reasons.push(format!("{machine}: helpers take turns")),
        None => reasons.push(format!("{machine}: {helpers} helpers share {} at once", lead.name)),
    }
    reasons.extend(condition_reasons);

    TeamPlan {
        mode: TeamMode::Team,
        helpers_parallel: helpers,
        max_subtasks: MAX_SUBTASKS.min((2 * helpers).max(3)),
        ctx_per_helper,
        lead_ctx,
        engine_slots: if engine_slots_shared { helpers } else { 1 },
        helper_model_id,
        limited_by: if limits.is_empty() { None } else { Some(limits.join("; ")) },
        reasons,
    }
}

const GIB: u64 = 1 << 30;

/// A team layout counts only when it fits without splitting onto the CPU: on a
/// discrete GPU, helpers that push the lead out of VRAM slow every step. One
/// helper taking turns needs no more than the lead alone, so it is allowed
/// whenever the lead fits at all.
fn team_fits(verdict: FitVerdict, helpers: u32) -> bool {
    verdict.fits() && (helpers <= 1 || verdict != FitVerdict::Split)
}

/// Least context the lead gets for planning and merging.
const MIN_LEAD_CONTEXT: u32 = 16_384;

/// Battery halves the helpers (at least 1), thermal Fair caps at 2, Serious or
/// Critical forces 1. Returns the count, `limited_by` parts and reasons, the
/// last two only for conditions that actually lowered the count.
fn apply_conditions(hw: &HardwareSnapshot, helpers: u32) -> (u32, Vec<String>, Vec<String>) {
    let mut n = helpers;
    let mut limits = Vec::new();
    let mut reasons = Vec::new();
    if hw.power == PowerSource::Battery {
        let halved = (n / 2).max(1);
        if halved < n {
            limits.push("battery: helpers halved".to_string());
            reasons.push(format!("on battery: helpers halved from {n} to {halved}"));
            n = halved;
        }
    }
    match hw.thermal {
        ThermalState::Nominal => {}
        ThermalState::Fair => {
            if n > 2 {
                limits.push("thermal fair: at most 2 helpers".to_string());
                reasons.push(format!("running warm: helpers cut from {n} to 2"));
                n = 2;
            }
        }
        ThermalState::Serious | ThermalState::Critical => {
            if n > 1 {
                let state = if hw.thermal == ThermalState::Serious { "serious" } else { "critical" };
                limits.push(format!("paused helpers: thermal {state}"));
                reasons.push(format!("running hot ({state}): helpers take turns"));
                n = 1;
            }
        }
    }
    (n, limits, reasons)
}

/// Best Helper-role model (by tool-use quality) that fits beside the lead with
/// at least `min_helpers` helpers. Returns it with the most helpers that fit (up
/// to `cap`) and the context per helper.
#[allow(clippy::too_many_arguments)]
fn best_helper_model<'a>(
    hw: &HardwareSnapshot,
    catalog: &'a Catalog,
    lead: &ModelEntry,
    lead_file: &ModelFile,
    lead_mmproj: bool,
    lead_ctx: u32,
    min_helpers: u32,
    cap: u32,
) -> Option<(&'a ModelEntry, u32, u32)> {
    let fits = |helper: &ModelEntry, hfile: &ModelFile, hctx: u32, n: u32| {
        let need = Need {
            weights_bytes: memory::weights_bytes(lead, lead_file, lead_mmproj)
                .saturating_add(memory::weights_bytes(helper, hfile, false)),
            kv_bytes: memory::kv_bytes(&lead.kv, lead_ctx, 1).saturating_add(memory::kv_bytes(&helper.kv, hctx, n)),
            overhead_bytes: memory::overhead_bytes(1).saturating_add(memory::overhead_bytes(n)),
        };
        // A second engine must never push the lead out of VRAM.
        team_fits(memory::check_fit(hw, need).verdict, 2)
    };

    let mut best: Option<(&ModelEntry, u32, u32)> = None;
    for helper in catalog.models.iter().filter(|m| m.has_role(Role::Helper) && m.id != lead.id) {
        let Some(hfile) = helper.files.first() else { continue };
        let hctx = DEFAULT_HELPER_CONTEXT.min(helper.context_max);
        if hctx < memory::MIN_CONTEXT || !fits(helper, hfile, hctx, min_helpers.max(1)) {
            continue;
        }
        let mut n = min_helpers.max(1);
        while n < cap && fits(helper, hfile, hctx, n + 1) {
            n += 1;
        }
        // Best tool use first; ties go to curated, then more helpers, then smaller.
        let better = best.is_none_or(|(b, bn, _)| {
            let order = helper
                .quality
                .tool_use
                .total_cmp(&b.quality.tool_use)
                .then((helper.curated, n).cmp(&(b.curated, bn)))
                .then(b.files[0].size_bytes.cmp(&hfile.size_bytes));
            order == std::cmp::Ordering::Greater
        });
        if better {
            best = Some((helper, n, hctx));
        }
    }
    best
}
