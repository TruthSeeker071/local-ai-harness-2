//! Version 2 controls: everything a person can change about how the harness
//! and the model behave, in one file (`<data>/controls.json`) with a plain
//! language change log, undo, reset and export/import.
//!
//! Every knob has a `Knob` descriptor (label, plain explanation, range,
//! default) so the UI renders controls and their explanations from one source.

use crate::engine::sampling::SamplingParams;
use crate::task::TaskKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const CONTROLS_SCHEMA_VERSION: u32 = 1;
/// Most change-log entries kept (oldest dropped).
pub const MAX_CHANGES: usize = 500;

/// How much the picker cares about each thing. 1.0 = version 1's behaviour;
/// 0 = ignore it; 2 = care twice as much. Applied as exponents on the score
/// factors (quality^q x fit x speed^s x ... ), so 0 turns a factor off.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Priorities {
    /// Answer quality for the task (benchmarks).
    pub quality: f32,
    /// Speed (tokens per second).
    pub speed: f32,
    /// Battery life and heat: how strongly to prefer smaller models when on battery or warm.
    pub battery: f32,
    /// Memory headroom: prefer models that leave more memory free for other apps.
    pub headroom: f32,
}

impl Default for Priorities {
    fn default() -> Self {
        Priorities { quality: 1.0, speed: 1.0, battery: 1.0, headroom: 0.0 }
    }
}

/// "When my message mentions any of these words, treat it as this task."
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskRule {
    pub id: String,
    pub enabled: bool,
    /// Case-insensitive words or phrases; any one matches.
    pub when_contains: Vec<String>,
    pub treat_as: TaskKind,
    /// Optional: also split into a team when research.
    #[serde(default)]
    pub splittable: bool,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ModelPrefs {
    /// Always use this model for this task (when it fits; otherwise auto-pick, and the X-ray says why).
    #[serde(default)]
    pub pinned: BTreeMap<TaskKind, String>,
    /// Never use these models.
    #[serde(default)]
    pub blocked: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolPolicy {
    /// Version 1 behaviour: risky tools ask, others run.
    #[default]
    Default,
    /// Ask every time.
    Ask,
    /// Run without asking.
    Allow,
    /// Never run.
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolPolicies {
    /// Per tool name ("read_file", "fetch_url", "write_file", "<server>.<tool>").
    #[serde(default)]
    pub per_tool: BTreeMap<String, ToolPolicy>,
    /// Ask before any web fetch once the agent has read a shared file in the
    /// same task (closes the read-then-send-out path). On by default.
    pub ask_before_web_after_reading: bool,
}

impl Default for ToolPolicies {
    fn default() -> Self {
        ToolPolicies { per_tool: BTreeMap::new(), ask_before_web_after_reading: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamMode {
    /// Version 1: a team for research tasks that split, when the Mac can afford it.
    #[default]
    Auto,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TeamPrefs {
    pub mode: TeamMode,
    /// At most this many helpers at once (None = what the Mac affords).
    #[serde(default)]
    pub max_helpers: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnswerFormat {
    #[default]
    Free,
    Short,
    Bullets,
    StepByStep,
    Table,
}

/// A teach-by-example pair: "when asked like this, answer like that".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Example {
    pub user: String,
    pub assistant: String,
}

/// A brain dial used by an assistant or a chat, at a strength (-2..2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialSetting {
    pub dial_id: String,
    pub strength: f32,
}

/// A named personality the user builds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assistant {
    pub id: String,
    pub name: String,
    /// One emoji or short symbol for the gallery.
    #[serde(default)]
    pub icon: String,
    /// Plain instructions ("You are a patient tutor...").
    pub instructions: String,
    #[serde(default)]
    pub examples: Vec<Example>,
    #[serde(default)]
    pub format: AnswerFormat,
    /// Overrides on top of the global answer-style dials.
    #[serde(default)]
    pub sampling: SamplingParams,
    #[serde(default)]
    pub dials: Vec<DialSetting>,
    /// Use this model for this assistant (when it fits).
    #[serde(default)]
    pub model: Option<String>,
    /// Include the memory notes.
    #[serde(default = "yes")]
    pub use_memory: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryNote {
    pub id: String,
    pub text: String,
    pub enabled: bool,
}

/// A brain dial: a steering vector built from examples for one model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dial {
    pub id: String,
    /// "Cheerful".
    pub name: String,
    /// Plain description shown with the slider ("+ more cheerful, - more gloomy").
    pub description: String,
    /// Texts that show the concept ("more like these").
    pub positive: Vec<String>,
    /// Texts that show the opposite ("less like these").
    pub negative: Vec<String>,
    /// The model the vector was built for (vectors only work on that model).
    pub model_id: String,
    /// `<data>/dials/<id>.gguf`, relative to the data folder.
    pub file: PathBuf,
    /// Layers the vector is applied to (inclusive), as built.
    pub layer_start: u32,
    pub layer_end: u32,
    /// Strength the build recommends for a clear but sane effect.
    pub recommended_strength: f32,
    /// ISO date-time built.
    pub created: String,
}

/// One logged change, in plain words, with the values to undo it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub id: u64,
    /// ISO date-time.
    pub at: String,
    /// "Set Creativity from 0.7 to 1.1".
    pub what: String,
    /// Dotted path of the changed value ("generation.temperature", "assistants.tutor").
    pub path: String,
    pub before: serde_json::Value,
    pub after: serde_json::Value,
    #[serde(default)]
    pub undone: bool,
}

/// All version 2 controls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Controls {
    pub schema_version: u32,
    #[serde(default)]
    pub priorities: Priorities,
    #[serde(default)]
    pub rules: Vec<TaskRule>,
    #[serde(default)]
    pub models: ModelPrefs,
    /// Global answer-style dials.
    #[serde(default)]
    pub generation: SamplingParams,
    #[serde(default)]
    pub tools: ToolPolicies,
    #[serde(default)]
    pub team: TeamPrefs,
    #[serde(default)]
    pub assistants: Vec<Assistant>,
    /// Assistant new chats use (None = the plain default assistant).
    #[serde(default)]
    pub default_assistant: Option<String>,
    #[serde(default)]
    pub memory: Vec<MemoryNote>,
    #[serde(default)]
    pub dials: Vec<Dial>,
    /// Ask for per-word confidence with every answer (word-by-word X-ray). On by default.
    #[serde(default = "yes")]
    pub xray_words: bool,
    #[serde(default)]
    pub changes: Vec<Change>,
}

impl Default for Controls {
    fn default() -> Self {
        Controls {
            schema_version: CONTROLS_SCHEMA_VERSION,
            priorities: Priorities::default(),
            rules: Vec::new(),
            models: ModelPrefs::default(),
            generation: SamplingParams::default(),
            tools: ToolPolicies::default(),
            team: TeamPrefs::default(),
            assistants: Vec::new(),
            default_assistant: None,
            memory: Vec::new(),
            dials: Vec::new(),
            xray_words: true,
            changes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnobKind {
    Slider,
    Toggle,
    Choice,
    Number,
}

/// Describes one control for the UI: label, plain explanation, range, default,
/// and what moving it does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Knob {
    /// Dotted path ("generation.temperature", "priorities.speed").
    pub path: String,
    /// "Creativity".
    pub label: String,
    /// One or two plain sentences.
    pub explain: String,
    /// "Lower: steadier, more predictable answers. Higher: more varied, more surprising, more mistakes."
    pub effect: String,
    /// Glossary term for the technical name ("temperature").
    pub technical: String,
    pub kind: KnobKind,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub step: Option<f32>,
    /// For Choice: (value, label) pairs.
    #[serde(default)]
    pub choices: Vec<(String, String)>,
    pub default: serde_json::Value,
    /// "Harness" (how the app decides) or "Model" (how the model writes) or "Safety".
    pub group: String,
}

/// Every knob the controls screen shows, with plain explanations: the four
/// priorities, every generation dial, thinking, team mode and max helpers, the
/// web-after-reading safety switch, word-by-word X-ray.
pub fn knobs() -> Vec<Knob> {
    todo!("controls::knobs")
}

/// Problems found by `Controls::validate`, in plain words.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("these settings cannot be used: {}", .0.join("; "))]
pub struct InvalidControls(pub Vec<String>);

impl Controls {
    /// Load `path`; a missing file gives defaults; a corrupt or invalid file is
    /// moved to `*.corrupt` and defaults are returned (with a warning logged).
    pub fn load(path: &Path) -> Controls {
        // Minimal version so `Harness::open` works while the full one
        // (validation, moving corrupt files aside) is built.
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                tracing::warn!("controls file {} unreadable ({e}); using defaults", path.display());
                Controls::default()
            }),
            Err(_) => Controls::default(),
        }
    }

    /// Validate, then write atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let _ = path;
        todo!("Controls::save")
    }

    /// Ranges (priorities 0..=2, temperature 0..=2, top_p 0..=1, top_k <= 1000,
    /// min_p 0..=1, repeat_penalty 0.5..=2, max_tokens 16..=32768), unique ids,
    /// rules with at least one word, pins and blocks name catalog-style ids,
    /// assistant names non-empty and at most 64 assistants, instructions at most
    /// 8000 characters, dial files are plain relative paths under "dials/"
    /// (no "..", not absolute), dial strengths within -4..=4.
    pub fn validate(&self) -> Result<(), InvalidControls> {
        todo!("Controls::validate")
    }

    /// Replace `self` with `next` and log one plain-language Change per
    /// changed leaf (using knob labels where they exist: "Set Creativity from
    /// 0.7 to 1.1"; "Added assistant Friendly tutor"; "Turned off memory note
    /// 'I am vegetarian'"). The change log itself is never diffed. Returns the
    /// new changes. Validates first; on error nothing changes.
    pub fn apply(&mut self, next: Controls, now: &str) -> Result<Vec<Change>, InvalidControls> {
        let _ = (next, now);
        todo!("Controls::apply")
    }

    /// Undo one change (restore its `before` value at its `path`), logging the
    /// undo itself as a new change and marking the old one undone.
    pub fn undo(&mut self, change_id: u64, now: &str) -> anyhow::Result<Change> {
        let _ = (change_id, now);
        todo!("Controls::undo")
    }

    /// Reset one section ("priorities", "rules", "models", "generation",
    /// "tools", "team", "assistants", "memory", "dials", or "all") to defaults,
    /// logged as changes. "all" keeps the change log.
    pub fn reset(&mut self, section: &str, now: &str) -> anyhow::Result<Vec<Change>> {
        let _ = (section, now);
        todo!("Controls::reset")
    }

    /// Export as pretty JSON without the change log (dial vector files are not
    /// included: dials are exported as recipes and rebuilt on import).
    pub fn export_json(&self) -> String {
        todo!("Controls::export_json")
    }

    /// Parse an exported file and validate it. Never applied automatically: the
    /// caller shows the result and applies it with `apply`.
    pub fn import_json(json: &str) -> Result<Controls, InvalidControls> {
        let _ = json;
        todo!("Controls::import_json")
    }

    pub fn assistant(&self, id: &str) -> Option<&Assistant> {
        self.assistants.iter().find(|a| a.id == id)
    }

    pub fn dial(&self, id: &str) -> Option<&Dial> {
        self.dials.iter().find(|d| d.id == id)
    }

    /// The user's rule that matches `text` first, if any.
    pub fn matching_rule(&self, text: &str) -> Option<&TaskRule> {
        let _ = text;
        todo!("Controls::matching_rule")
    }
}
