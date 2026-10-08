//! `harness`: the Local AI Harness test tool. Scans the machine, shows what the
//! picker would choose, downloads models and answers messages with the local
//! engine. Human-readable output by default; `--json` prints JSON (one object,
//! or one event per line for streaming commands).

mod commands;
mod output;
mod term;

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "harness", version, about = "Local AI Harness: pick, load and run local models")]
pub struct Cli {
    /// Simulate a hardware profile instead of scanning (mac-8gb, mac-16gb, ... pc-rtx4090).
    #[arg(long, global = true, value_name = "PROFILE")]
    pub sim: Option<String>,
    /// Data folder with models/, logs/, feedback.json and catalog.json
    /// (default: the app's folder).
    #[arg(long, global = true, value_name = "PATH")]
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
    /// Fetch the latest model catalog.
    CatalogRefresh,
    /// Run a task with a lead and helper agents, printing each agent event.
    Team(TeamArgs),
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
