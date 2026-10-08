//! Runs a team: the lead plans subtasks (schema-forced JSON), helpers work on
//! them with tools (up to `helpers_parallel` at once, sharing the engine's
//! slots), and the lead merges their results into one answer.

use super::permission::PermissionGate;
use super::tools::ToolRegistry;
use super::TeamPlan;
use crate::engine::ChatClient;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubTask {
    pub id: usize,
    pub title: String,
    pub instructions: String,
}

/// Progress for the UI / CLI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    Planning,
    Planned { subtasks: Vec<SubTask>, parallel: u32 },
    HelperStarted { id: usize, title: String },
    ToolCall { agent: String, tool: String, summary: String },
    ToolResult { agent: String, tool: String, ok: bool, chars: usize },
    HelperFinished { id: usize, chars: usize, secs: f32 },
    HelperFailed { id: usize, error: String },
    Merging,
    AnswerDelta { text: String },
    Done { answer: String },
}

pub struct TeamRuntime<'a> {
    pub lead: ChatClient,
    /// Same client as `lead` when helpers share the lead model.
    pub helper: ChatClient,
    pub tools: &'a ToolRegistry,
    pub gate: &'a dyn PermissionGate,
    pub events: UnboundedSender<AgentEvent>,
    pub cancel: CancellationToken,
    /// Enable the model's thinking mode for planning and merging.
    pub thinking: bool,
    /// Tool-use steps a helper may take before it must answer.
    pub max_steps: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamOutcome {
    pub answer: String,
    pub subtasks: Vec<SubTask>,
    /// Helper results by subtask id; Err text for failed helpers.
    pub helper_results: Vec<(usize, Result<String, String>)>,
    /// Most helpers observed running at the same moment.
    pub max_concurrency: u32,
    pub elapsed_secs: f32,
}

/// Lead plans (at most `plan.max_subtasks`), helpers run with a semaphore of
/// `plan.helpers_parallel`, lead merges (streamed as `AnswerDelta`). A failed
/// helper does not fail the team; the merge notes the gap. Cancellation stops
/// new work and returns an error.
pub async fn run_team(task: &str, plan: &TeamPlan, rt: &TeamRuntime<'_>) -> anyhow::Result<TeamOutcome> {
    let _ = (task, plan, rt);
    todo!("orchestrator::run_team")
}

/// One agent with tools: loop of schema-forced steps
/// `{"action":"tool","tool":..,"args":{..}}` or `{"action":"answer","text":..}`
/// for at most `rt.max_steps` tool calls, using `rt.lead`.
pub async fn run_solo_agent(task: &str, rt: &TeamRuntime<'_>) -> anyhow::Result<String> {
    let _ = (task, rt);
    todo!("orchestrator::run_solo_agent")
}
