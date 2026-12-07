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
    /// The name of a built-in line icon for the gallery (for example "book"
    /// or "compass"): lowercase letters, digits and hyphens, at most
    /// MAX_ICON_CHARS characters. Empty means "show the first letter of the name".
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
    use KnobKind::*;
    let none = serde_json::Value::Null;
    vec![
        // How the app decides.
        knob(
            "priorities.quality",
            "Answer quality",
            "How much the app cares about choosing the model that scores best on public tests for your kind of question.",
            "Lower: quality counts less, so faster or smaller models win more often. Higher: the strongest model that fits wins more often, even when it is slower. 0 ignores quality.",
            "quality priority (exponent on the benchmark score)",
            Slider,
            (Some(0.0), Some(2.0), Some(0.1)),
            serde_json::json!(1.0),
            "Harness",
        ),
        knob(
            "priorities.speed",
            "Speed",
            "How much the app cares about how quickly the words appear on screen.",
            "Lower: slower but stronger models are fine. Higher: faster models win more often. 0 ignores speed.",
            "speed priority (exponent on the tokens-per-second factor)",
            Slider,
            (Some(0.0), Some(2.0), Some(0.1)),
            serde_json::json!(1.0),
            "Harness",
        ),
        knob(
            "priorities.battery",
            "Battery and heat",
            format!("How much the app prefers smaller models while your {m} is on battery or getting warm. It changes nothing while the {m} is plugged in and cool.", m = crate::hardware::machine_word()).as_str(),
            "Lower: keeps using big models on battery. Higher: switches to smaller, lighter models sooner. 0 ignores battery and heat completely.",
            "conditions priority (exponent on the battery and heat factor)",
            Slider,
            (Some(0.0), Some(2.0), Some(0.1)),
            serde_json::json!(1.0),
            "Harness",
        ),
        knob(
            "priorities.headroom",
            "Room for other apps",
            "How much the app prefers models that leave memory free for your other apps.",
            "0 (the default): no preference, so the app may use most of the memory set aside for AI. Higher: smaller models win more often and your other apps stay quick.",
            "headroom priority (exponent on the free-memory factor)",
            Slider,
            (Some(0.0), Some(2.0), Some(0.1)),
            serde_json::json!(0.0),
            "Harness",
        ),
        // How the model writes.
        knob(
            "generation.temperature",
            "Creativity",
            "How adventurous the model is when it chooses each next word. At 0 it always takes the word it finds most likely.",
            "Lower: steadier, more predictable answers that come out the same way each time. Higher: more varied and surprising answers, with more mistakes. Above about 1.2 answers can drift into nonsense.",
            "temperature",
            Slider,
            (Some(0.0), Some(2.0), Some(0.05)),
            none.clone(),
            "Model",
        ),
        knob(
            "generation.top_p",
            "Focus",
            "Before each word, the model keeps only its most likely options that together make up this share of its confidence, and picks among those.",
            "Lower (like 0.5): sticks to safe, likely words. Higher (1.0): every word stays possible.",
            "top-p (nucleus sampling)",
            Slider,
            (Some(0.0), Some(1.0), Some(0.01)),
            none.clone(),
            "Model",
        ),
        knob(
            "generation.top_k",
            "Word choices kept",
            "Before each word, the model keeps only this many of its most likely options. 0 means no limit.",
            "Lower (like 5): plainer, more predictable wording. Higher, or 0: more variety.",
            "top-k",
            Number,
            (Some(0.0), Some(1000.0), Some(1.0)),
            none.clone(),
            "Model",
        ),
        knob(
            "generation.min_p",
            "Drop unlikely words",
            "Throws away any word that is less than this share as likely as the model's favorite word.",
            "Higher (like 0.2): only strong candidates survive, so answers are safer. Lower, or 0: rare words stay possible.",
            "min-p",
            Slider,
            (Some(0.0), Some(1.0), Some(0.01)),
            none.clone(),
            "Model",
        ),
        knob(
            "generation.repeat_penalty",
            "Avoid repeating",
            "Makes words the model has just used a little less likely to be used again.",
            "1 means no effect. Higher (like 1.2): fewer loops and repeated phrases, but it may avoid words it really needs. Below 1 encourages repeating.",
            "repeat penalty",
            Slider,
            (Some(0.5), Some(2.0), Some(0.05)),
            none.clone(),
            "Model",
        ),
        knob(
            "generation.presence_penalty",
            "Try new topics",
            "Nudges the model away from anything it has already mentioned, so it moves on to new points.",
            "0 means no effect. Positive: covers more different points. Negative: stays with what it already said.",
            "presence penalty",
            Slider,
            (Some(-2.0), Some(2.0), Some(0.1)),
            none.clone(),
            "Model",
        ),
        knob(
            "generation.max_tokens",
            "Answer length limit",
            "The longest answer the model may write, counted in tokens (a token is a word or a piece of a word; 100 tokens is about 75 English words).",
            "Lower: answers stop sooner, sometimes in the middle of a sentence. Higher: room for long answers. Empty: as long as the conversation memory allows.",
            "max tokens",
            Number,
            (Some(16.0), Some(32768.0), Some(16.0)),
            none.clone(),
            "Model",
        ),
        Knob {
            choices: vec![
                ("auto".to_string(), "Automatic".to_string()),
                ("on".to_string(), "On".to_string()),
                ("off".to_string(), "Off".to_string()),
            ],
            ..knob(
                "generation.thinking",
                "Think first",
                "Some models can write notes before they answer. You can read these notes in the X-ray; they are text the model wrote, not a record of how it worked.",
                "Automatic: on for math and reasoning questions, on models that can do it. On: slower but more careful answers. Off: answers start right away.",
                "thinking mode (enable_thinking)",
                Choice,
                (None, None, None),
                serde_json::json!("auto"),
                "Model",
            )
        },
        knob(
            "generation.seed",
            "Fixed seed",
            "A number that fixes the model's dice rolls. With the same seed, the same settings and the same message, you get the same answer again.",
            "Empty: a fresh roll every time. Any number: repeatable answers, handy when comparing settings.",
            "seed",
            Number,
            (Some(0.0), Some(4_294_967_295.0), Some(1.0)),
            none.clone(),
            "Model",
        ),
        knob(
            "xray_words",
            "Word-by-word confidence",
            "Asks the model how sure it was of each word it wrote, and which other words it almost chose.",
            "On: click any word of an answer to see the words it almost chose. Off: the word view stays empty.",
            "logprobs and top_logprobs (5 alternatives per word)",
            Toggle,
            (None, None, None),
            serde_json::json!(true),
            "Model",
        ),
        // Teams.
        Knob {
            choices: vec![
                ("auto".to_string(), "Automatic".to_string()),
                ("never".to_string(), "Never".to_string()),
            ],
            ..knob(
                "team.mode",
                "Helper teams",
                "For big research tasks with separate parts, the app can split the work between several helper copies of a model that work at the same time.",
                format!("Automatic: a team when the task splits into parts and the {} has room. Never: one model always answers alone.", crate::hardware::machine_word()).as_str(),
                "agent team mode",
                Choice,
                (None, None, None),
                serde_json::json!("auto"),
                "Harness",
            )
        },
        knob(
            "team.max_helpers",
            "Most helpers at once",
            "The largest number of helpers that may work at the same time.",
            format!("Lower: less memory and heat, but teamwork takes longer. Empty: as many as the {} can afford.", crate::hardware::machine_word()).as_str(),
            "maximum parallel helper agents",
            Number,
            (Some(1.0), Some(MAX_HELPERS as f32), Some(1.0)),
            none,
            "Harness",
        ),
        // Safety.
        knob(
            "tools.ask_before_web_after_reading",
            "Ask before going online after reading your files",
            "Once your files were read by a helper or attached in a chat, a helper must ask you before it opens any web page in that chat.",
            "On (recommended): a helper cannot open a web page (which could carry your file contents to a website) without asking you first. Tools you set to Allow that are not web tools are not covered. Off: web pages open without asking, as in version 1.",
            "fetch_url permission after read_file, list_dir or search_text",
            Toggle,
            (None, None, None),
            serde_json::json!(true),
            "Safety",
        ),
    ]
}

#[allow(clippy::too_many_arguments)]
fn knob(
    path: &str,
    label: &str,
    explain: &str,
    effect: &str,
    technical: &str,
    kind: KnobKind,
    (min, max, step): (Option<f32>, Option<f32>, Option<f32>),
    default: serde_json::Value,
    group: &str,
) -> Knob {
    Knob {
        path: path.to_string(),
        label: label.to_string(),
        explain: explain.to_string(),
        effect: effect.to_string(),
        technical: technical.to_string(),
        kind,
        min,
        max,
        step,
        choices: Vec::new(),
        default,
        group: group.to_string(),
    }
}

/// Most assistants kept.
pub const MAX_ASSISTANTS: usize = 64;
/// Longest allowed `Assistant::icon` name.
pub const MAX_ICON_CHARS: usize = 24;

/// True when `icon` is empty or a short lowercase icon name (letters, digits, hyphen).
pub fn is_valid_icon(icon: &str) -> bool {
    icon.chars().count() <= MAX_ICON_CHARS
        && icon.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}
/// Longest assistant instructions, in characters.
pub const MAX_INSTRUCTIONS_CHARS: usize = 8000;
/// Brain dial strengths stay within -this..=this.
pub const MAX_DIAL_STRENGTH: f32 = 4.0;
/// `TeamPrefs::max_helpers` at most.
pub const MAX_HELPERS: u32 = 16;
/// Longest id (rules, assistants, memory notes, dials).
pub const MAX_ID_CHARS: usize = 64;
/// Size limits the app's screens already keep to, checked again here for
/// imported files and direct saves (memory notes go into every prompt).
pub const MAX_NOTE_CHARS: usize = 400;
pub const MAX_NOTES: usize = 50;
pub const MAX_RULES: usize = 200;
pub const MAX_RULE_WORDS: usize = 50;
pub const MAX_WORD_CHARS: usize = 100;
pub const MAX_TOOL_SETTINGS: usize = 200;
pub const MAX_EXAMPLES: usize = 8;
pub const MAX_EXAMPLE_CHARS: usize = 4000;
pub const MAX_NAME_CHARS: usize = 64;
pub const MAX_SHORT_TEXT_CHARS: usize = 400;
pub const MAX_DIALS: usize = 200;
pub const MAX_DIAL_EXAMPLES: usize = 64;
/// Reserved assistant id: `RespondRequest.assistant_id = Some("plain")` answers
/// with no assistant even when another assistant is the default. No user
/// assistant may use it.
pub const PLAIN_ASSISTANT: &str = "plain";

/// Sections `Controls::reset` accepts.
pub const SECTIONS: [&str; 10] =
    ["priorities", "rules", "models", "generation", "tools", "team", "assistants", "memory", "dials", "all"];

/// Problems found by `Controls::validate`, in plain words.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("these settings cannot be used: {}", .0.join("; "))]
pub struct InvalidControls(pub Vec<String>);

impl Controls {
    /// Load `path`; a missing file gives defaults; a corrupt or invalid file is
    /// moved to `*.corrupt` and defaults are returned (with a warning logged).
    pub fn load(path: &Path) -> Controls {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Controls::default(),
            Err(e) => {
                tracing::warn!("cannot read controls file {} ({e}); using defaults", path.display());
                return Controls::default();
            }
        };
        let parsed = serde_json::from_slice::<Controls>(&bytes)
            .map_err(|e| format!("not valid settings: {e}"))
            .map(Controls::clear_legacy_icons)
            .and_then(|c| c.validate().map(|()| c).map_err(|e| e.to_string()));
        match parsed {
            Ok(c) => c,
            Err(why) => {
                let aside = corrupt_path(path);
                match std::fs::rename(path, &aside) {
                    Ok(()) => tracing::warn!(
                        "controls file {} is unusable ({why}); moved it to {} and using defaults",
                        path.display(),
                        aside.display()
                    ),
                    Err(e) => tracing::warn!(
                        "controls file {} is unusable ({why}) and could not be moved aside ({e}); using defaults",
                        path.display()
                    ),
                }
                Controls::default()
            }
        }
    }

    /// Validate, then write atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        use anyhow::Context;
        use std::io::Write;
        self.validate()?;
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let json = serde_json::to_vec_pretty(self).context("writing the controls as JSON")?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "controls.json".into());
        let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
        let result = (|| -> anyhow::Result<()> {
            let mut f = std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
            f.write_all(&json)?;
            f.sync_all()?;
            std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }

    /// Ranges (priorities 0..=2, temperature 0..=2, top_p 0..=1, top_k <= 1000,
    /// min_p 0..=1, repeat_penalty 0.5..=2, presence_penalty -2..=2, max_tokens
    /// 16..=32768), unique ids (1 to 64 characters, no dots or spaces), rules
    /// with at least one word, pins and blocks name catalog-style ids,
    /// assistant names non-empty and at most 64 assistants, instructions at most
    /// 8000 characters, the default assistant exists, max helpers 1..=16, dial
    /// files are plain relative paths under "dials/" (no "..", not absolute),
    /// dial strengths within -4..=4.
    pub fn validate(&self) -> Result<(), InvalidControls> {
        let mut errs: Vec<String> = Vec::new();
        if self.schema_version > CONTROLS_SCHEMA_VERSION {
            errs.push(format!(
                "they were made by a newer version of the app (settings format {}, this app reads up to {})",
                self.schema_version, CONTROLS_SCHEMA_VERSION
            ));
        }
        let p = &self.priorities;
        for (path, v) in [
            ("priorities.quality", p.quality),
            ("priorities.speed", p.speed),
            ("priorities.headroom", p.headroom),
            ("priorities.battery", p.battery),
        ] {
            check_range(&mut errs, "", label_of(path), v, 0.0, 2.0);
        }
        check_sampling(&mut errs, "", &self.generation);

        check_ids(&mut errs, "rule", self.rules.iter().map(|r| r.id.as_str()));
        check_count(&mut errs, "rules", self.rules.len(), MAX_RULES);
        for r in &self.rules {
            if !r.when_contains.iter().any(|w| !w.trim().is_empty()) {
                errs.push(format!("the rule \"{}\" needs at least one word to look for", r.id));
            }
            check_count(&mut errs, &format!("words in the rule \"{}\"", r.id), r.when_contains.len(), MAX_RULE_WORDS);
            if r.when_contains.iter().any(|w| w.chars().count() > MAX_WORD_CHARS) {
                errs.push(format!("a word in the rule \"{}\" is longer than {MAX_WORD_CHARS} characters", r.id));
            }
            check_len(&mut errs, &format!("the note of rule \"{}\"", r.id), &r.note, MAX_SHORT_TEXT_CHARS);
        }

        for (task, id) in &self.models.pinned {
            if !is_model_id(id) {
                errs.push(format!("the model pinned for {} (\"{id}\") is not a model id", task_noun(*task)));
            }
        }
        for id in &self.models.blocked {
            if !is_model_id(id) {
                errs.push(format!("the blocked model \"{id}\" is not a model id"));
            }
        }
        check_count(&mut errs, "tool settings", self.tools.per_tool.len(), MAX_TOOL_SETTINGS);
        for name in self.tools.per_tool.keys() {
            if name.trim().is_empty() || name.chars().any(char::is_control) || name.chars().count() > MAX_ID_CHARS {
                errs.push("a tool setting has no valid tool name".to_string());
            }
        }
        if let Some(n) = self.team.max_helpers
            && !(1..=MAX_HELPERS).contains(&n)
        {
            errs.push(format!("Most helpers at once must be between 1 and {MAX_HELPERS} (it is {n})"));
        }

        if self.assistants.len() > MAX_ASSISTANTS {
            errs.push(format!("there can be at most {MAX_ASSISTANTS} assistants (there are {})", self.assistants.len()));
        }
        check_ids(&mut errs, "assistant", self.assistants.iter().map(|a| a.id.as_str()));
        if self.assistants.iter().any(|a| a.id == PLAIN_ASSISTANT) {
            errs.push(format!("the assistant id \"{PLAIN_ASSISTANT}\" is reserved for answering without an assistant; pick another id"));
        }
        for a in &self.assistants {
            let who = if a.name.trim().is_empty() { a.id.clone() } else { a.name.clone() };
            if a.name.trim().is_empty() {
                errs.push(format!("the assistant \"{}\" needs a name", a.id));
            }
            check_len(&mut errs, &format!("the name of assistant {}", a.id), &a.name, MAX_NAME_CHARS);
            if !is_valid_icon(&a.icon) {
                errs.push(format!(
                    "the icon of assistant {who} must be a short icon name (lowercase letters, digits and hyphens, at most {MAX_ICON_CHARS})"
                ));
            }
            check_count(&mut errs, &format!("examples of assistant {who}"), a.examples.len(), MAX_EXAMPLES);
            if a.examples.iter().any(|e| e.user.chars().count() > MAX_EXAMPLE_CHARS || e.assistant.chars().count() > MAX_EXAMPLE_CHARS) {
                errs.push(format!("an example of assistant {who} is longer than {MAX_EXAMPLE_CHARS} characters"));
            }
            check_count(&mut errs, &format!("brain dials of assistant {who}"), a.dials.len(), MAX_DIALS);
            let chars = a.instructions.chars().count();
            if chars > MAX_INSTRUCTIONS_CHARS {
                errs.push(format!(
                    "the instructions of assistant {who} are too long ({chars} characters, at most {MAX_INSTRUCTIONS_CHARS})"
                ));
            }
            check_sampling(&mut errs, &format!("assistant {who}: "), &a.sampling);
            for d in &a.dials {
                check_range(&mut errs, &format!("assistant {who}: "), "brain dial strength", d.strength, -MAX_DIAL_STRENGTH, MAX_DIAL_STRENGTH);
            }
            if let Some(m) = &a.model
                && !is_model_id(m)
            {
                errs.push(format!("the model of assistant {who} (\"{m}\") is not a model id"));
            }
        }
        if let Some(d) = &self.default_assistant
            && self.assistant(d).is_none()
        {
            errs.push(format!("the default assistant \"{d}\" does not exist"));
        }

        check_ids(&mut errs, "memory note", self.memory.iter().map(|m| m.id.as_str()));
        check_count(&mut errs, "memory notes", self.memory.len(), MAX_NOTES);
        for m in &self.memory {
            if m.text.trim().is_empty() {
                errs.push(format!("the memory note \"{}\" is empty", m.id));
            }
            check_len(&mut errs, &format!("the memory note \"{}\"", m.id), &m.text, MAX_NOTE_CHARS);
        }

        check_ids(&mut errs, "brain dial", self.dials.iter().map(|d| d.id.as_str()));
        check_count(&mut errs, "brain dials", self.dials.len(), MAX_DIALS);
        for d in &self.dials {
            check_len(&mut errs, &format!("the name of brain dial {}", d.id), &d.name, MAX_NAME_CHARS);
            check_len(&mut errs, &format!("the description of brain dial {}", d.id), &d.description, MAX_SHORT_TEXT_CHARS);
            check_count(&mut errs, &format!("examples of brain dial {}", d.id), d.positive.len().max(d.negative.len()), MAX_DIAL_EXAMPLES);
            if d.positive.iter().chain(&d.negative).any(|e| e.chars().count() > MAX_EXAMPLE_CHARS) {
                errs.push(format!("an example of brain dial {} is longer than {MAX_EXAMPLE_CHARS} characters", d.id));
            }
            if !is_dial_file(&d.file) {
                errs.push(format!(
                    "the brain dial {} points to a file outside the dials folder ({})",
                    d.name,
                    d.file.display()
                ));
            }
            check_range(&mut errs, &format!("brain dial {}: ", d.name), "recommended strength", d.recommended_strength, -MAX_DIAL_STRENGTH, MAX_DIAL_STRENGTH);
            if d.layer_start > d.layer_end {
                errs.push(format!("the brain dial {} has its first layer after its last", d.name));
            }
            if !is_model_id(&d.model_id) {
                errs.push(format!("the brain dial {} names no valid model (\"{}\")", d.name, d.model_id));
            }
        }

        if errs.is_empty() { Ok(()) } else { Err(InvalidControls(errs)) }
    }

    /// Replace `self` with `next` and log one plain-language Change per
    /// changed leaf (using knob labels where they exist: "Set Creativity from
    /// 0.7 to 1.1"; "Added assistant Friendly tutor"; "Turned off memory note
    /// 'I am vegetarian'"). The change log itself is never diffed. Returns the
    /// new changes. Validates first; on error nothing changes.
    pub fn apply(&mut self, next: Controls, now: &str) -> Result<Vec<Change>, InvalidControls> {
        let mut next = next;
        next.schema_version = CONTROLS_SCHEMA_VERSION;
        next.validate()?;
        let diffs = diff(self, &next);
        let first = self.next_change_id();
        let mut made = Vec::new();
        for (id, (path, before, after)) in (first..).zip(diffs) {
            let what = describe(&path, &before, &after, self, &next);
            made.push(Change { id, at: now.to_string(), what, path, before, after, undone: false });
        }
        next.changes = std::mem::take(&mut self.changes);
        next.changes.extend(made.iter().cloned());
        trim_log(&mut next.changes);
        *self = next;
        Ok(made)
    }

    /// Undo one change (restore its `before` value at its `path`), logging the
    /// undo itself as a new change and marking the old one undone.
    pub fn undo(&mut self, change_id: u64, now: &str) -> anyhow::Result<Change> {
        let Some(old) = self.changes.iter().find(|c| c.id == change_id).cloned() else {
            anyhow::bail!("that change is no longer in the history");
        };
        if old.undone {
            anyhow::bail!("that change was already undone");
        }
        let current = get_path(self, &old.path)?;
        let mut next = set_path(self, &old.path, &old.before)?;
        next.validate().map_err(|e| anyhow::anyhow!("undoing it would leave settings that cannot be used: {}", e.0.join("; ")))?;
        let change = Change {
            id: self.next_change_id(),
            at: now.to_string(),
            what: format!("Undid: {}", old.what),
            path: old.path.clone(),
            before: current,
            after: old.before.clone(),
            undone: false,
        };
        next.changes = std::mem::take(&mut self.changes);
        if let Some(c) = next.changes.iter_mut().find(|c| c.id == change_id) {
            c.undone = true;
        }
        next.changes.push(change.clone());
        trim_log(&mut next.changes);
        *self = next;
        Ok(change)
    }

    /// Reset one section ("priorities", "rules", "models", "generation",
    /// "tools", "team", "assistants", "memory", "dials", or "all") to defaults,
    /// logged as changes. "all" keeps the change log. Resetting "assistants"
    /// also clears the default assistant.
    pub fn reset(&mut self, section: &str, now: &str) -> anyhow::Result<Vec<Change>> {
        let d = Controls::default();
        let mut next = self.clone();
        match section {
            "priorities" => next.priorities = d.priorities,
            "rules" => next.rules = d.rules,
            "models" => next.models = d.models,
            "generation" => next.generation = d.generation,
            "tools" => next.tools = d.tools,
            "team" => next.team = d.team,
            "assistants" => {
                next.assistants = d.assistants;
                next.default_assistant = None;
            }
            "memory" => next.memory = d.memory,
            "dials" => next.dials = d.dials,
            "all" => return self.reset_all(now),
            other => anyhow::bail!("there is no settings section called \"{other}\" (known: {})", SECTIONS.join(", ")),
        }
        self.apply(next, now).map_err(|e| anyhow::anyhow!("{e}"))
    }

    /// Reset everything as one change (path `ALL_PATH`), so one Undo brings
    /// every section back. Nothing is logged when nothing differs.
    fn reset_all(&mut self, now: &str) -> anyhow::Result<Vec<Change>> {
        let d = Controls { changes: Vec::new(), ..Controls::default() };
        let settings = diff(self, &d).len();
        if settings == 0 {
            return Ok(Vec::new());
        }
        let change = Change {
            id: self.next_change_id(),
            at: now.to_string(),
            what: format!("Reset everything to the defaults ({settings} setting{})", if settings == 1 { "" } else { "s" }),
            path: ALL_PATH.to_string(),
            before: get_path(self, ALL_PATH)?,
            after: get_path(&d, ALL_PATH)?,
            undone: false,
        };
        let mut next = d;
        next.changes = std::mem::take(&mut self.changes);
        next.changes.push(change.clone());
        trim_log(&mut next.changes);
        *self = next;
        Ok(vec![change])
    }

    /// Export as pretty JSON without the change log (dial vector files are not
    /// included: dials are exported as recipes and rebuilt on import).
    pub fn export_json(&self) -> String {
        let mut out = self.clone();
        out.changes.clear();
        out.schema_version = CONTROLS_SCHEMA_VERSION;
        serde_json::to_string_pretty(&out).unwrap_or_else(|_| "{}".to_string())
    }

    /// Parse an exported file and validate it. Never applied automatically: the
    /// caller shows the result and applies it with `apply`. An imported file
    /// never brings a change log.
    pub fn import_json(json: &str) -> Result<Controls, InvalidControls> {
        let mut c: Controls = serde_json::from_str(json).map_err(|e| {
            InvalidControls(vec![format!("this file is not a settings export from this app ({e})")])
        })?;
        c.changes.clear();
        let c = c.clear_legacy_icons();
        c.validate()?;
        Ok(c)
    }

    /// Older versions stored an emoji or symbol as the icon. Those are cleared
    /// (the gallery then shows the first letter) so old settings still load.
    fn clear_legacy_icons(mut self) -> Controls {
        for a in &mut self.assistants {
            if !is_valid_icon(&a.icon) {
                a.icon.clear();
            }
        }
        self
    }

    pub fn assistant(&self, id: &str) -> Option<&Assistant> {
        self.assistants.iter().find(|a| a.id == id)
    }

    pub fn dial(&self, id: &str) -> Option<&Dial> {
        self.dials.iter().find(|d| d.id == id)
    }

    /// The user's rule that matches `text` first, if any: the first enabled
    /// rule with a word or phrase that appears in `text`, ignoring case, at the
    /// start of a word ("art" matches "artist", not "start").
    pub fn matching_rule(&self, text: &str) -> Option<&TaskRule> {
        self.matching_rule_word(text).map(|(r, _)| r)
    }

    /// `matching_rule`, with the word or phrase that matched (trimmed, as the user typed it).
    pub fn matching_rule_word(&self, text: &str) -> Option<(&TaskRule, &str)> {
        let hay = text.to_lowercase();
        self.rules.iter().filter(|r| r.enabled).find_map(|r| {
            r.when_contains.iter().find_map(|w| {
                let needle = w.trim().to_lowercase();
                (!needle.is_empty() && mentions(&hay, &needle)).then_some((r, w.trim()))
            })
        })
    }

    fn next_change_id(&self) -> u64 {
        self.changes.iter().map(|c| c.id).max().map_or(1, |m| m + 1)
    }
}

/// `needle` occurs in `hay` starting at a word boundary.
fn mentions(hay: &str, needle: &str) -> bool {
    let mut from = 0;
    while let Some(i) = hay[from..].find(needle) {
        let at = from + i;
        let starts_word = hay[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let first_is_word = needle.chars().next().is_some_and(char::is_alphanumeric);
        if starts_word || !first_is_word {
            return true;
        }
        from = at + needle.chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn corrupt_path(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "controls.json".into());
    path.with_file_name(format!("{name}.corrupt"))
}

/// Change path of "Reset everything": every setting at once (not the log).
pub const ALL_PATH: &str = "*";

fn trim_log(changes: &mut Vec<Change>) {
    if changes.len() > MAX_CHANGES {
        let extra = changes.len() - MAX_CHANGES;
        changes.drain(..extra);
    }
}

// ---------------------------------------------------------------------------
// Validation helpers

fn check_count(errs: &mut Vec<String>, what: &str, n: usize, max: usize) {
    if n > max {
        errs.push(format!("there can be at most {max} {what} (there are {n})"));
    }
}

fn check_len(errs: &mut Vec<String>, what: &str, text: &str, max: usize) {
    let n = text.chars().count();
    if n > max {
        errs.push(format!("{what} is too long ({n} characters, at most {max})"));
    }
}

/// Settings sent with one message (compare lab, chat dials, rewrites): the
/// same ranges as saved settings.
pub fn check_message_settings(
    sampling: Option<&SamplingParams>,
    priorities: Option<&Priorities>,
    dials: &[DialSetting],
) -> Result<(), InvalidControls> {
    let mut errs = Vec::new();
    if let Some(s) = sampling {
        check_sampling(&mut errs, "this message: ", s);
    }
    if let Some(p) = priorities {
        for (path, v) in [
            ("priorities.quality", p.quality),
            ("priorities.speed", p.speed),
            ("priorities.headroom", p.headroom),
            ("priorities.battery", p.battery),
        ] {
            check_range(&mut errs, "this message: ", label_of(path), v, 0.0, 2.0);
        }
    }
    for d in dials {
        check_range(&mut errs, "this message: ", "brain dial strength", d.strength, -MAX_DIAL_STRENGTH, MAX_DIAL_STRENGTH);
    }
    if dials.len() > MAX_DIALS {
        errs.push(format!("this message: there can be at most {MAX_DIALS} brain dials"));
    }
    if errs.is_empty() { Ok(()) } else { Err(InvalidControls(errs)) }
}

fn check_range(errs: &mut Vec<String>, prefix: &str, label: &str, v: f32, min: f32, max: f32) {
    if !v.is_finite() || v < min || v > max {
        errs.push(format!("{prefix}{label} must be between {} and {} (it is {})", num(min as f64), num(max as f64), num(v as f64)));
    }
}

fn check_sampling(errs: &mut Vec<String>, prefix: &str, s: &SamplingParams) {
    let f = |errs: &mut Vec<String>, path: &str, v: Option<f32>, min: f32, max: f32| {
        if let Some(v) = v {
            check_range(errs, prefix, label_of(path), v, min, max);
        }
    };
    f(errs, "generation.temperature", s.temperature, 0.0, 2.0);
    f(errs, "generation.top_p", s.top_p, 0.0, 1.0);
    f(errs, "generation.min_p", s.min_p, 0.0, 1.0);
    f(errs, "generation.repeat_penalty", s.repeat_penalty, 0.5, 2.0);
    f(errs, "generation.presence_penalty", s.presence_penalty, -2.0, 2.0);
    if let Some(k) = s.top_k
        && k > 1000
    {
        errs.push(format!("{prefix}{} must be at most 1000 (it is {k})", label_of("generation.top_k")));
    }
    if let Some(n) = s.max_tokens
        && !(16..=32768).contains(&n)
    {
        errs.push(format!("{prefix}{} must be between 16 and 32768 tokens (it is {n})", label_of("generation.max_tokens")));
    }
}

fn check_ids<'a>(errs: &mut Vec<String>, what: &str, ids: impl Iterator<Item = &'a str>) {
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        if id.is_empty() || id.chars().count() > MAX_ID_CHARS || id.contains('.') || id.chars().any(|c| c.is_whitespace() || c.is_control()) {
            errs.push(format!("the {what} id \"{id}\" must be 1 to {MAX_ID_CHARS} characters without dots or spaces"));
        } else if !seen.insert(id) {
            errs.push(format!("two {what}s share the id \"{id}\""));
        }
    }
}

/// Catalog-style model id: lowercase letters, digits, '.', '-', '_'.
fn is_model_id(id: &str) -> bool {
    let mut chars = id.chars();
    id.len() <= 80
        && chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'))
}

/// "dials/<name>", relative, plain names only.
fn is_dial_file(file: &Path) -> bool {
    use std::path::Component;
    let text = file.to_string_lossy();
    if text.contains('\\') || text.contains(':') || file.is_absolute() {
        return false;
    }
    let parts: Vec<Component> = file.components().collect();
    parts.len() >= 2
        && parts.iter().all(|c| matches!(c, Component::Normal(_)))
        && parts[0] == Component::Normal(std::ffi::OsStr::new("dials"))
}

// ---------------------------------------------------------------------------
// Change log: diffing, wording, and setting values by path

const PRIORITY_FIELDS: [&str; 4] = ["quality", "speed", "battery", "headroom"];
const SAMPLING_FIELDS: [&str; 9] =
    ["temperature", "top_p", "top_k", "min_p", "repeat_penalty", "presence_penalty", "max_tokens", "seed", "thinking"];
/// Sections holding lists of items with ids, logged per item.
const KEYED: [&str; 4] = ["rules", "assistants", "memory", "dials"];

/// The knob label for a dotted path, or the path itself.
pub fn label_of(path: &str) -> &'static str {
    static KNOBS: std::sync::LazyLock<Vec<Knob>> = std::sync::LazyLock::new(knobs);
    KNOBS.iter().find(|k| k.path == path).map(|k| k.label.as_str()).unwrap_or("this setting")
}

fn knob_for(path: &str) -> Option<Knob> {
    knobs().into_iter().find(|k| k.path == path)
}

type Diff = (String, serde_json::Value, serde_json::Value);

fn json(c: &Controls) -> serde_json::Value {
    serde_json::to_value(c).unwrap_or(serde_json::Value::Null)
}

/// Every changed leaf between `a` and `b`, in screen order.
fn diff(a: &Controls, b: &Controls) -> Vec<Diff> {
    let (ja, jb) = (json(a), json(b));
    let mut out = Vec::new();
    fields(&mut out, "priorities", &ja["priorities"], &jb["priorities"], &PRIORITY_FIELDS);
    keyed(&mut out, "rules", &ja["rules"], &jb["rules"]);
    map(&mut out, "models.pinned", &ja["models"]["pinned"], &jb["models"]["pinned"]);
    set(&mut out, "models.blocked", &ja["models"]["blocked"], &jb["models"]["blocked"]);
    fields(&mut out, "generation", &ja["generation"], &jb["generation"], &SAMPLING_FIELDS);
    fields(&mut out, "tools", &ja["tools"], &jb["tools"], &["ask_before_web_after_reading"]);
    map(&mut out, "tools.per_tool", &ja["tools"]["per_tool"], &jb["tools"]["per_tool"]);
    fields(&mut out, "team", &ja["team"], &jb["team"], &["mode", "max_helpers"]);
    keyed(&mut out, "assistants", &ja["assistants"], &jb["assistants"]);
    leaf(&mut out, "default_assistant", &ja["default_assistant"], &jb["default_assistant"]);
    keyed(&mut out, "memory", &ja["memory"], &jb["memory"]);
    keyed(&mut out, "dials", &ja["dials"], &jb["dials"]);
    leaf(&mut out, "xray_words", &ja["xray_words"], &jb["xray_words"]);
    out
}

fn leaf(out: &mut Vec<Diff>, path: &str, a: &serde_json::Value, b: &serde_json::Value) {
    if a != b {
        out.push((path.to_string(), a.clone(), b.clone()));
    }
}

fn fields(out: &mut Vec<Diff>, prefix: &str, a: &serde_json::Value, b: &serde_json::Value, names: &[&str]) {
    for f in names {
        leaf(out, &format!("{prefix}.{f}"), &a[*f], &b[*f]);
    }
}

fn map(out: &mut Vec<Diff>, prefix: &str, a: &serde_json::Value, b: &serde_json::Value) {
    let mut keys: Vec<String> = Vec::new();
    for v in [a, b] {
        if let Some(o) = v.as_object() {
            for k in o.keys() {
                if !keys.contains(k) {
                    keys.push(k.clone());
                }
            }
        }
    }
    for k in keys {
        leaf(out, &format!("{prefix}.{k}"), &a[k.as_str()], &b[k.as_str()]);
    }
}

fn set(out: &mut Vec<Diff>, prefix: &str, a: &serde_json::Value, b: &serde_json::Value) {
    let items = |v: &serde_json::Value| -> Vec<String> {
        v.as_array().map(|x| x.iter().filter_map(|i| i.as_str().map(str::to_string)).collect()).unwrap_or_default()
    };
    let (ia, ib) = (items(a), items(b));
    for id in &ib {
        if !ia.contains(id) {
            out.push((format!("{prefix}.{id}"), false.into(), true.into()));
        }
    }
    for id in &ia {
        if !ib.contains(id) {
            out.push((format!("{prefix}.{id}"), true.into(), false.into()));
        }
    }
}

fn item_id(v: &serde_json::Value) -> Option<&str> {
    v.get("id").and_then(|i| i.as_str())
}

fn keyed(out: &mut Vec<Diff>, section: &str, a: &serde_json::Value, b: &serde_json::Value) {
    let empty = Vec::new();
    let la = a.as_array().unwrap_or(&empty);
    let lb = b.as_array().unwrap_or(&empty);
    let find = |list: &'_ [serde_json::Value], id: &str| list.iter().find(|i| item_id(i) == Some(id)).cloned();
    for item in lb {
        let Some(id) = item_id(item) else { continue };
        match find(la, id) {
            None => out.push((format!("{section}.{id}"), serde_json::Value::Null, item.clone())),
            Some(before) if &before != item => {
                let mut names: Vec<String> = Vec::new();
                for v in [&before, item] {
                    if let Some(o) = v.as_object() {
                        for k in o.keys() {
                            if !names.contains(k) {
                                names.push(k.clone());
                            }
                        }
                    }
                }
                for f in names {
                    if f == "id" {
                        continue;
                    }
                    let path = format!("{section}.{id}.{f}");
                    if section == "assistants" && f == "sampling" {
                        fields(out, &path, &before[f.as_str()], &item[f.as_str()], &SAMPLING_FIELDS);
                    } else {
                        leaf(out, &path, &before[f.as_str()], &item[f.as_str()]);
                    }
                }
            }
            Some(_) => {}
        }
    }
    for item in la {
        let Some(id) = item_id(item) else { continue };
        if find(lb, id).is_none() {
            out.push((format!("{section}.{id}"), item.clone(), serde_json::Value::Null));
        }
    }
}

/// Number for people: at most 3 decimals, no trailing zeros.
fn num(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let r = (v * 1000.0).round() / 1000.0;
    let s = format!("{r:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_string() } else { s.to_string() }
}

fn show(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "automatic".to_string(),
        serde_json::Value::Bool(true) => "on".to_string(),
        serde_json::Value::Bool(false) => "off".to_string(),
        serde_json::Value::Number(n) => n.as_f64().map(num).unwrap_or_else(|| n.to_string()),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn choice_label(k: &Knob, v: &serde_json::Value) -> String {
    v.as_str()
        .and_then(|s| k.choices.iter().find(|(val, _)| val == s).map(|(_, l)| l.clone()))
        .unwrap_or_else(|| show(v))
}

fn short(text: &str) -> String {
    let t = text.trim();
    if t.chars().count() <= 40 { t.to_string() } else { format!("{}...", t.chars().take(37).collect::<String>().trim_end()) }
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

fn task_noun_str(key: &str) -> String {
    serde_json::from_value::<TaskKind>(serde_json::Value::String(key.to_string()))
        .map(|t| task_noun(t).to_string())
        .unwrap_or_else(|_| key.to_string())
}

/// Plain label for a tool name.
pub fn tool_label(name: &str) -> String {
    match name {
        "read_file" => "Read a file (read_file)".to_string(),
        "list_dir" => "List a folder (list_dir)".to_string(),
        "search_text" => "Search inside files (search_text)".to_string(),
        "fetch_url" => "Open a web page (fetch_url)".to_string(),
        "write_file" => "Write a file (write_file)".to_string(),
        other => format!("the tool {other}"),
    }
}

/// Plain label for a tool policy.
pub fn policy_label(p: ToolPolicy) -> &'static str {
    match p {
        ToolPolicy::Default => "Standard (risky tools ask, others run)",
        ToolPolicy::Ask => "Always ask",
        ToolPolicy::Allow => "Allow without asking",
        ToolPolicy::Never => "Never",
    }
}

/// Plain label for an answer format.
pub fn format_label(f: AnswerFormat) -> &'static str {
    match f {
        AnswerFormat::Free => "Any layout",
        AnswerFormat::Short => "Short answers",
        AnswerFormat::Bullets => "Bullet points",
        AnswerFormat::StepByStep => "Step by step",
        AnswerFormat::Table => "Table",
    }
}

fn policy_of(v: &serde_json::Value) -> String {
    match serde_json::from_value::<ToolPolicy>(v.clone()) {
        Ok(p) => policy_label(p).to_string(),
        Err(_) => policy_label(ToolPolicy::Default).to_string(),
    }
}

fn format_of(v: &serde_json::Value) -> &'static str {
    serde_json::from_value::<AnswerFormat>(v.clone()).map(format_label).unwrap_or("Free")
}

fn rule_name(v: &serde_json::Value) -> String {
    let note = v["note"].as_str().unwrap_or("").trim();
    if !note.is_empty() {
        return format!("\"{}\"", short(note));
    }
    let words: Vec<String> = v["when_contains"]
        .as_array()
        .map(|w| w.iter().filter_map(|x| x.as_str()).map(|x| format!("'{}'", short(x))).collect())
        .unwrap_or_default();
    format!("for {}", words.join(", "))
}

fn item_name(section: &str, v: &serde_json::Value) -> String {
    match section {
        "rules" => format!("rule {}", rule_name(v)),
        "assistants" => format!("assistant {}", v["name"].as_str().unwrap_or("(unnamed)")),
        "memory" => format!("memory note '{}'", short(v["text"].as_str().unwrap_or(""))),
        "dials" => format!("brain dial {}", v["name"].as_str().unwrap_or("(unnamed)")),
        _ => section.to_string(),
    }
}

fn assistant_name(c: &Controls, id: &serde_json::Value) -> String {
    match id.as_str() {
        None => "none (the plain assistant)".to_string(),
        Some(id) => c.assistant(id).map(|a| a.name.clone()).unwrap_or_else(|| id.to_string()),
    }
}

/// The item of a keyed section in `c`, as JSON.
fn item_json(c: &Controls, section: &str, id: &str) -> Option<serde_json::Value> {
    json(c)[section].as_array()?.iter().find(|i| item_id(i) == Some(id)).cloned()
}

/// One plain sentence for a changed leaf.
fn describe(path: &str, before: &serde_json::Value, after: &serde_json::Value, old: &Controls, new: &Controls) -> String {
    if let Some(k) = knob_for(path) {
        return knob_sentence(&k, "", before, after);
    }
    let mut parts = path.splitn(3, '.');
    let head = parts.next().unwrap_or("");
    let second = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("");
    match head {
        "models" if second == "pinned" => {
            let task = task_noun_str(rest);
            match (before.as_str(), after.as_str()) {
                (None, Some(a)) => format!("Pinned {a} for {task}"),
                (Some(b), None) => format!("Removed the pin for {task} (was {b})"),
                (Some(b), Some(a)) => format!("Changed the pin for {task} from {b} to {a}"),
                (None, None) => format!("Changed the pin for {task}"),
            }
        }
        "models" if second == "blocked" => {
            if after == &serde_json::Value::Bool(true) { format!("Blocked {rest}") } else { format!("Unblocked {rest}") }
        }
        "tools" if second == "per_tool" => {
            format!("Set {} to {} (was {})", tool_label(rest), policy_of(after), policy_of(before))
        }
        "default_assistant" => {
            format!("Set the default assistant to {} (was {})", assistant_name(new, after), assistant_name(old, before))
        }
        h if KEYED.contains(&h) => {
            let (id, field) = match path[h.len() + 1..].split_once('.') {
                Some((id, field)) => (id, Some(field)),
                None => (&path[h.len() + 1..], None),
            };
            let Some(field) = field else {
                return if before.is_null() {
                    format!("Added {}", item_name(h, after))
                } else {
                    format!("Removed {}", item_name(h, before))
                };
            };
            let item = item_json(new, h, id).or_else(|| item_json(old, h, id)).unwrap_or_default();
            let name = item_name(h, &item);
            field_sentence(h, &name, field, before, after, &item_json(old, h, id).unwrap_or_default())
        }
        _ => format!("Changed {path}"),
    }
}

fn knob_sentence(k: &Knob, suffix: &str, before: &serde_json::Value, after: &serde_json::Value) -> String {
    let label = &k.label;
    match k.kind {
        KnobKind::Toggle => {
            if after == &serde_json::Value::Bool(true) {
                format!("Turned on {label}{suffix}")
            } else {
                format!("Turned off {label}{suffix}")
            }
        }
        KnobKind::Choice => {
            let a = if after.is_null() { choice_label(k, &k.default) } else { choice_label(k, after) };
            let b = if before.is_null() { choice_label(k, &k.default) } else { choice_label(k, before) };
            format!("Set {label}{suffix} to {a} (was {b})")
        }
        _ => match (before.is_null(), after.is_null()) {
            (true, false) => format!("Set {label}{suffix} to {} (was automatic)", show(after)),
            (false, true) => format!("Set {label}{suffix} back to automatic (was {})", show(before)),
            _ => format!("Set {label}{suffix} from {} to {}", show(before), show(after)),
        },
    }
}

fn field_sentence(
    section: &str,
    name: &str,
    field: &str,
    before: &serde_json::Value,
    after: &serde_json::Value,
    old_item: &serde_json::Value,
) -> String {
    if let Some(sub) = field.strip_prefix("sampling.")
        && let Some(k) = knob_for(&format!("generation.{sub}"))
    {
        return knob_sentence(&k, &format!(" for {name}"), before, after);
    }
    let on_off = |what: &str| {
        if after == &serde_json::Value::Bool(true) { format!("Turned on {what}") } else { format!("Turned off {what}") }
    };
    match (section, field) {
        (_, "enabled") => on_off(name),
        ("assistants", "name") | ("dials", "name") => {
            let noun = if section == "assistants" { "assistant" } else { "brain dial" };
            format!("Renamed {noun} {} to {}", show(before), show(after))
        }
        ("assistants", "instructions") => format!("Changed the instructions of {name}"),
        ("assistants", "examples") => {
            let n = after.as_array().map_or(0, Vec::len);
            format!("Changed the examples of {name} (now {n})")
        }
        ("assistants", "format") => {
            format!("Set the answer format of {name} to {} (was {})", format_of(after), format_of(before))
        }
        ("assistants", "dials") => format!("Changed the brain dials of {name}"),
        ("assistants", "model") => {
            let a = after.as_str().unwrap_or("automatic");
            let b = before.as_str().unwrap_or("automatic");
            format!("Set the model of {name} to {a} (was {b})")
        }
        ("assistants", "use_memory") => on_off(&format!("memory notes for {name}")),
        ("assistants", "icon") => format!("Changed the icon of {name}"),
        ("memory", "text") => {
            format!("Changed memory note '{}' to '{}'", short(before.as_str().unwrap_or("")), short(after.as_str().unwrap_or("")))
        }
        ("rules", "when_contains") => format!("Changed the words of {}", item_name("rules", old_item)),
        ("rules", "treat_as") => format!(
            "Changed {name} to treat messages as {} (was {})",
            task_noun_str(after.as_str().unwrap_or("")),
            task_noun_str(before.as_str().unwrap_or(""))
        ),
        ("rules", "splittable") => on_off(&format!("team splitting for {name}")),
        ("rules", "note") => format!("Changed the note of {}", item_name("rules", old_item)),
        (_, f) => format!("Changed the {} of {name}", f.replace('_', " ")),
    }
}

/// The value at a change-log path.
fn get_path(c: &Controls, path: &str) -> anyhow::Result<serde_json::Value> {
    let mut j = json(c);
    if path == ALL_PATH {
        if let Some(o) = j.as_object_mut() {
            o.remove("changes");
        }
        return Ok(j);
    }
    let mut parts = path.splitn(3, '.');
    let head = parts.next().unwrap_or("");
    let second = parts.next();
    let rest = parts.next();
    Ok(match (head, second, rest) {
        ("models", Some("blocked"), Some(id)) => serde_json::Value::Bool(c.models.blocked.iter().any(|b| b == id)),
        (h, Some(_), _) if KEYED.contains(&h) => {
            let tail = &path[h.len() + 1..];
            let (id, field) = match tail.split_once('.') {
                Some((id, f)) => (id, Some(f)),
                None => (tail, None),
            };
            let item = item_json(c, h, id).unwrap_or(serde_json::Value::Null);
            match field {
                None => item,
                Some(f) => f.split('.').fold(item, |v, k| v.get(k).cloned().unwrap_or(serde_json::Value::Null)),
            }
        }
        (h, None, _) => j.get(h).cloned().unwrap_or(serde_json::Value::Null),
        (h, Some(s), None) => j[h].get(s).cloned().unwrap_or(serde_json::Value::Null),
        (h, Some(s), Some(r)) => j[h][s].get(r).cloned().unwrap_or(serde_json::Value::Null),
    })
}

/// A copy of `c` with the value at a change-log path replaced (`null` removes
/// optional values, map entries and keyed items).
fn set_path(c: &Controls, path: &str, value: &serde_json::Value) -> anyhow::Result<Controls> {
    use anyhow::{anyhow, bail};
    if path == ALL_PATH {
        let mut all: Controls = serde_json::from_value(value.clone()).map_err(|e| anyhow!("the saved settings could not be read back ({e})"))?;
        all.changes = c.changes.clone();
        return Ok(all);
    }
    let mut j = json(c);
    let mut parts = path.splitn(3, '.');
    let head = parts.next().unwrap_or("");
    let second = parts.next();
    let rest = parts.next();
    let put = |obj: &mut serde_json::Value, key: &str, value: &serde_json::Value| -> anyhow::Result<()> {
        let o = obj.as_object_mut().ok_or_else(|| anyhow!("the settings file has an unexpected shape at {path}"))?;
        if value.is_null() {
            o.remove(key);
        } else {
            o.insert(key.to_string(), value.clone());
        }
        Ok(())
    };
    match (head, second, rest) {
        ("models", Some("blocked"), Some(id)) => {
            let list = j["models"]["blocked"].as_array_mut().ok_or_else(|| anyhow!("blocked models are missing"))?;
            list.retain(|v| v.as_str() != Some(id));
            if value == &serde_json::Value::Bool(true) {
                list.push(serde_json::Value::String(id.to_string()));
            }
        }
        (h, Some(_), _) if KEYED.contains(&h) => {
            let tail = &path[h.len() + 1..];
            let (id, field) = match tail.split_once('.') {
                Some((id, f)) => (id, Some(f)),
                None => (tail, None),
            };
            let list = j[h].as_array_mut().ok_or_else(|| anyhow!("the {h} list is missing"))?;
            let pos = list.iter().position(|i| item_id(i) == Some(id));
            match (field, pos) {
                (None, Some(p)) if value.is_null() => {
                    list.remove(p);
                }
                (None, Some(p)) => list[p] = value.clone(),
                (None, None) if value.is_null() => {}
                (None, None) => list.push(value.clone()),
                (Some(_), None) => bail!("that item was deleted since, so this change cannot be undone"),
                (Some(f), Some(p)) => {
                    let keys: Vec<&str> = f.split('.').collect();
                    let (last, inner) = keys.split_last().ok_or_else(|| anyhow!("empty path"))?;
                    let mut target = &mut list[p];
                    for k in inner {
                        if target.get(*k).is_none() {
                            target[*k] = serde_json::json!({});
                        }
                        target = &mut target[*k];
                    }
                    put(target, last, value)?;
                }
            }
        }
        (h, None, _) => put(&mut j, h, value)?,
        (h, Some(s), None) => put(&mut j[h], s, value)?,
        (h, Some(s), Some(r)) => {
            if j[h].get(s).is_none() {
                j[h][s] = serde_json::json!({});
            }
            put(&mut j[h][s], r, value)?
        }
    }
    serde_json::from_value(j).map_err(|e| anyhow!("that value no longer fits these settings ({e})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_well() {
        assert_eq!(num(0.7f32 as f64), "0.7");
        assert_eq!(num(1.0), "1");
        assert_eq!(num(1.1f32 as f64), "1.1");
        assert_eq!(num(-0.0001), "0");
    }

    #[test]
    fn rule_words_match_at_word_starts() {
        assert!(mentions("my invoices are late", "invoice"));
        assert!(!mentions("start the engine", "art"));
        assert!(mentions("the artist", "art"));
        assert!(mentions("use c++ here", "c++"));
    }

    #[test]
    fn every_knob_has_a_plain_explanation() {
        for k in knobs() {
            assert!(!k.label.is_empty() && k.explain.len() > 20 && k.effect.len() > 20, "{}", k.path);
            assert!(!k.explain.contains('\u{2014}') && !k.effect.contains('\u{2014}'));
        }
    }
}
