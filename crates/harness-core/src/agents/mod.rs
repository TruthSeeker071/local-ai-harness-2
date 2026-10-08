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

use crate::catalog::Catalog;
use crate::hardware::HardwareSnapshot;
use crate::picker::{Classification, Pick};
use serde::{Deserialize, Serialize};

pub mod mcp;
pub mod orchestrator;
pub mod permission;
pub mod tools;

pub use orchestrator::{run_solo_agent, run_team, AgentEvent, SubTask, TeamOutcome, TeamRuntime};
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
pub fn plan_team(cls: &Classification, pick: &Pick, hw: &HardwareSnapshot, catalog: &Catalog) -> TeamPlan {
    let _ = (cls, pick, hw, catalog);
    todo!("agents::plan_team")
}
