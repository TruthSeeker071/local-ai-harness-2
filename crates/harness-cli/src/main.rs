//! `harness`: the Local AI Harness test tool. Scans the machine, shows what the
//! picker would choose, downloads models and answers messages with the local
//! engine. Human-readable output by default; `--json` prints JSON (one object,
//! or one event per line for streaming commands).

mod commands;
mod output;
mod term;
mod xray;

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "harness2", version, about = "Local AI Harness 2: pick, load, run, see inside and steer local models")]
pub struct Cli {
    /// Simulate a hardware profile instead of scanning (mac-8gb, mac-16gb, ... pc-rtx4090).
    #[arg(long, global = true, value_name = "PROFILE")]
    pub sim: Option<String>,
    /// Data folder with models/, logs/, feedback.json and catalog.json
    /// (default: the app's folder).
    #[arg(long, global = true, value_name = "PATH", value_parser = absolute_path)]
    pub data_dir: Option<PathBuf>,
    /// Machine-readable JSON output.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Show this machine's hardware (or the simulated profile).
    Scan,
    /// Installed models, the default model for this machine and whether setup is needed.
    Status,
    /// Catalog models with their size, fit and speed on this machine.
    Models {
        /// Also list models outside the curated set.
        #[arg(long)]
        all: bool,
    },
    /// Show what the picker would choose for a message, without running anything.
    Pick(PickArgs),
    /// Picks for every simulated profile and the six task kinds.
    Matrix,
    /// Answer one message: the answer goes to stdout, progress to stderr.
    Run(RunArgs),
    /// Chat in the terminal; every message is picked on its own.
    Chat(ChatArgs),
    /// Download a catalog model, or the default model for this machine.
    Pull {
        /// Catalog id, e.g. qwen3.5-9b.
        #[arg(required_unless_present = "default", conflicts_with = "default")]
        model_id: Option<String>,
        /// The default model for this machine.
        #[arg(long)]
        default: bool,
        /// Also download the vision projector.
        #[arg(long)]
        mmproj: bool,
    },
    /// Measure a model's speed on this machine (default: the default model).
    Bench {
        model_id: Option<String>,
    },
    /// Record a thumbs up or down for a model on a task kind.
    Feedback {
        model: String,
        /// chat, code, vision, long_document, reasoning or research.
        task: String,
        vote: Vote,
    },
    /// Add a model of your own: a .gguf file on this computer (used where it is) or
    /// a Hugging Face link (downloaded).
    AddModel {
        /// A .gguf file, or a Hugging Face link to one.
        source: String,
        /// The name to show for it (default: the model's own name).
        #[arg(long)]
        name: Option<String>,
        /// Add it without asking.
        #[arg(long)]
        yes: bool,
    },
    /// Take a model you added off the list. Files you added from your own
    /// folder are never deleted.
    RemoveModel {
        /// The id shown by `harness2 models` (starts with "my-").
        model_id: String,
        /// Also delete the file this app downloaded for it.
        #[arg(long)]
        delete_download: bool,
    },
    /// Load an installed model and ask it for one short sentence, to see that it runs.
    TestModel {
        model_id: String,
    },
    /// Fetch the latest model catalog.
    CatalogRefresh,
    /// Run a task with a lead and helper agents, printing each agent event.
    Team(TeamArgs),
    /// Score the picker's sorting on the labeled request set: rules only, and
    /// rules plus a router model.
    Eval(EvalArgs),
    /// Answer one message and show what happened under the hood: each step as it
    /// happens, then how it decided, what the model was told, and how sure it was
    /// of each word.
    Xray(XrayArgs),
}

#[derive(Args)]
pub struct PickArgs {
    pub text: String,
    /// Attach an image (repeatable).
    #[arg(long = "image", value_name = "FILE")]
    pub images: Vec<PathBuf>,
    /// Attach a text or code file (repeatable).
    #[arg(long = "file", value_name = "FILE")]
    pub files: Vec<PathBuf>,
    /// Pretend the machine runs on battery.
    #[arg(long)]
    pub battery: bool,
    /// Pretend the machine is this warm.
    #[arg(long, value_enum)]
    pub thermal: Option<Thermal>,
    /// Choose among installed models only (no downloads).
    #[arg(long)]
    pub installed_only: bool,
}

#[derive(Args)]
pub struct RunArgs {
    pub text: String,
    /// Attach a text or code file (repeatable).
    #[arg(long = "file", value_name = "FILE")]
    pub files: Vec<PathBuf>,
    /// Attach an image (repeatable).
    #[arg(long = "image", value_name = "FILE")]
    pub images: Vec<PathBuf>,
    /// Download a better model when one is needed, without asking.
    #[arg(long)]
    pub yes: bool,
    /// Folder agent tools may read (repeatable); writes still ask first.
    #[arg(long = "root", value_name = "DIR")]
    pub roots: Vec<PathBuf>,
    /// Never form an agent team for this message.
    #[arg(long)]
    pub solo: bool,
}

#[derive(Args)]
pub struct XrayArgs {
    pub text: String,
    /// Answer as this assistant (its id in Controls; default: your default assistant).
    #[arg(long, value_name = "ID")]
    pub assistant: Option<String>,
    /// Attach a text or code file (repeatable).
    #[arg(long = "file", value_name = "FILE")]
    pub files: Vec<PathBuf>,
    /// Download a better model when one is needed, without asking.
    #[arg(long)]
    pub yes: bool,
    /// Folder agent tools may read (repeatable); writes still ask first.
    #[arg(long = "root", value_name = "DIR")]
    pub roots: Vec<PathBuf>,
    /// Never form an agent team for this message.
    #[arg(long)]
    pub solo: bool,
}

#[derive(Args)]
pub struct ChatArgs {
    /// Download a better model when one is needed, without asking.
    #[arg(long)]
    pub yes: bool,
    /// Folder agent tools may read (repeatable); writes still ask first.
    #[arg(long = "root", value_name = "DIR")]
    pub roots: Vec<PathBuf>,
}

#[derive(Args)]
pub struct TeamArgs {
    pub task: String,
    /// Folder agent tools may read (repeatable); writes still ask first.
    #[arg(long = "root", value_name = "DIR")]
    pub roots: Vec<PathBuf>,
    /// Download missing models without asking.
    #[arg(long)]
    pub yes: bool,
}

#[derive(Args)]
pub struct EvalArgs {
    /// Router to score next to the rules: none, loaded (an installed model loaded
    /// in llama-server with thinking off), apple or arch.
    #[arg(long, value_enum, default_value = "none")]
    pub router: EvalRouter,
    /// Installed model the loaded-model router runs.
    #[arg(long, default_value = "qwen3.5-9b", value_name = "MODEL")]
    pub router_model: String,
    /// Ask the router below this rule confidence (2 = every request). Without it
    /// every useful threshold is scored and the best one reported (dev only).
    #[arg(long, value_name = "T")]
    pub threshold: Option<f32>,
    /// dev (ids divisible by 3: tune here), test (the rest: report once) or all.
    #[arg(long, value_enum, default_value = "dev")]
    pub split: EvalSplit,
    /// Simulated profiles for pick agreement, comma separated.
    #[arg(long, value_delimiter = ',', default_value = "mac-16gb,mac-32gb", value_name = "PROFILES")]
    pub profiles: Vec<String>,
    /// The eval set (default: crates/harness-core/tests/eval/requests.jsonl).
    #[arg(long, value_name = "FILE")]
    pub file: Option<PathBuf>,
    /// List the requests sorted wrongly (dev only, so the test split stays unseen).
    #[arg(long)]
    pub errors: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum EvalRouter {
    None,
    Loaded,
    Apple,
    Arch,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum EvalSplit {
    Dev,
    Test,
    All,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Thermal {
    Fair,
    Serious,
    Critical,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Vote {
    Up,
    Down,
    Retry,
}

/// A relative `--data-dir` is resolved against the current folder once, here. On Windows the
/// engine runs with the data folder as its working folder, so a relative path handed on
/// unchanged would point at the wrong place.
fn absolute_path(text: &str) -> Result<PathBuf, String> {
    std::path::absolute(text).map_err(|e| format!("{text}: {e}"))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .with_env_filter(filter)
        .with_target(false)
        .init();

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: starting the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let code = runtime.block_on(commands::dispatch(cli));
    // Stdin reader threads may still be blocked on a read; do not wait for them.
    runtime.shutdown_background();
    code
}
