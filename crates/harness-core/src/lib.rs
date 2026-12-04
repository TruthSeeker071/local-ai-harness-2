//! Local AI Harness core: decides, per request, which local model runs and whether
//! helper agents join, based on this machine's hardware and the task.
//!
//! Parts (see docs/ARCHITECTURE.md):
//! - A `hardware`: how much model can this machine run right now
//! - B `catalog` + `memory`: what each model needs and is good at
//! - C `picker`: best fitting model per message (rules, optional router model, scoring)
//! - D `agents`: solo vs lead + helpers, how many helpers, tools and permissions
//! - E `engine`: llama.cpp server process + OpenAI-compatible client
//! - `store`: finds and downloads model files; `feedback`: on-device learning
//! - `eval`: scores the picker's classification against a labeled request set

pub mod agents;
pub mod catalog;
pub mod controls;
pub mod custom;
pub mod engine;
pub mod eval;
pub mod feedback;
pub mod hardware;
pub mod harness;
pub mod memory;
pub mod paths;
pub mod picker;
pub mod prompt;
pub mod store;
pub mod task;
pub mod trace;
pub mod xray;

pub use catalog::{Catalog, ModelEntry};
pub use hardware::HardwareSnapshot;
pub use picker::{Classification, Pick, UserRequest};
pub use task::TaskKind;
