//! One function per subcommand. Commands that start an engine always shut the
//! harness down (engines and MCP servers) before returning.

use crate::output::{self, ctx, fit, gb, gib, print_json, tps, Printer, Style, Table};
use crate::term::{LineInput, TerminalGate};
use crate::{ChatArgs, Cli, Command, EvalArgs, EvalRouter, EvalSplit, PickArgs, RunArgs, TeamArgs, Thermal, Vote};
use anyhow::{anyhow, bail, Context};
use harness_core::agents::orchestrator::Cancelled;
use harness_core::agents::permission::SessionGate;
use harness_core::agents::{self, PermissionGate, TeamMode, TeamPlan};
use harness_core::catalog::{Catalog, RefreshOutcome};
use harness_core::engine::{self, MsgRole};
use harness_core::eval;
use harness_core::feedback::Signal;
use harness_core::hardware::{self, HardwareSnapshot, PowerSource, ThermalState};
use harness_core::harness::{
    self as facade, FileInput, Harness, HarnessConfig, ImageInput, NeedsDownload, Reply, RespondRequest, Turn,
};
use harness_core::memory::{self, FitVerdict};
use harness_core::picker::apple::AppleRouter;
use harness_core::picker::arch_router::{ArchRouter, ARCH_ROUTER_ID};
use harness_core::picker::router::LoadedModelRouter;
use harness_core::picker::{self, Attachment, AttachmentKind, Pick, PickContext, PickError, UserRequest};
use harness_core::store::ModelStore;
use harness_core::task::TaskKind;
use serde::Serialize;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

/// Exit code when a model download is needed and was not allowed.
const EXIT_NEEDS_DOWNLOAD: u8 = 2;
/// Exit code after Ctrl-C.
const EXIT_CANCELLED: u8 = 130;

pub async fn dispatch(cli: Cli) -> ExitCode {
    match run_command(&cli).await {
        Ok(code) => code,
        Err(e) if e.is::<Cancelled>() => {
            eprintln!("cancelled");
            ExitCode::from(EXIT_CANCELLED)
        }
        Err(e) => {
            if cli.json {
                print_json(&serde_json::json!({ "error": format!("{e:#}") }));
            } else {
                eprintln!("error: {e:#}");
            }
            ExitCode::FAILURE
        }
    }
}

async fn run_command(cli: &Cli) -> anyhow::Result<ExitCode> {
    match &cli.command {
        Command::Scan => {
            let h = open(cli, &[]).await?;
            scan(&h, cli.json);
        }
        Command::Status => {
            let h = open(cli, &[]).await?;
            status(&h, cli.json).await;
        }
        Command::Models { all } => {
            let h = open(cli, &[]).await?;
            models(&h, cli.json, *all);
        }
        Command::Pick(args) => {
            let h = open(cli, &[]).await?;
            return pick(&h, cli.json, args).await;
        }
        Command::Matrix => {
            let h = open(cli, &[]).await?;
            matrix(&h, cli.json);
        }
        Command::Run(args) => return run(cli, args).await,
        Command::Chat(args) => return chat(cli, args).await,
        Command::Pull { model_id, default, mmproj } => pull(cli, model_id.as_deref(), *default, *mmproj).await?,
        Command::Bench { model_id } => bench(cli, model_id.as_deref()).await?,
        Command::Feedback { model, task, vote } => {
            let h = open(cli, &[]).await?;
            feedback(&h, cli.json, model, task, *vote)?;
        }
        Command::AddModel { source, name, yes } => add_model(cli, source, name.clone(), *yes).await?,
        Command::RemoveModel { model_id, delete_download } => {
            let h = open(cli, &[]).await?;
            remove_model(&h, cli.json, model_id, *delete_download).await?;
        }
        Command::TestModel { model_id } => return test_model(cli, model_id).await,
        Command::CatalogRefresh => {
            let h = open(cli, &[]).await?;
            catalog_refresh(&h, cli.json).await?;
        }
        Command::Team(args) => return team(cli, args).await,
        Command::Eval(args) => return eval(cli, args).await,
        Command::Xray(args) => return crate::xray::xray(cli, args).await,
    }
    Ok(ExitCode::SUCCESS)
}

/// The model store for `eval`: its own data folder's models, or this app's
/// models plus version 1's (read only).
fn eval_store(cli: &Cli, data_dir: &std::path::Path) -> ModelStore {
    match cli.data_dir {
        Some(_) => ModelStore::new(data_dir.join("models")),
        None => ModelStore::new(harness_core::paths::models_dir()).with_shared_root(harness_core::paths::shared_models_dir()),
    }
}

/// Harness for the global flags; `roots` become the agents' workspace folders.
pub(crate) async fn open(cli: &Cli, roots: &[PathBuf]) -> anyhow::Result<Harness> {
    let mut cfg = HarnessConfig::default();
    if cli.data_dir.is_none() {
        cfg.models_dir = Some(harness_core::paths::models_dir());
        cfg.shared_models_dir = harness_core::paths::shared_models_dir();
    }
    if let Some(dir) = &cli.data_dir {
        cfg.data_dir = dir.clone();
    }
    cfg.simulate = cli.sim.clone();
    for root in roots {
        let dir = std::fs::canonicalize(root).with_context(|| format!("--root {}", root.display()))?;
        if !dir.is_dir() {
            bail!("--root {} is not a folder", root.display());
        }
        cfg.workspace_roots.push(dir);
    }
    Harness::open(cfg).await
}

// ---------------------------------------------------------------------------
// scan, status, models

fn scan(h: &Harness, json: bool) {
    let hw = h.hardware();
    if json {
        print_json(&hw);
        return;
    }
    let sim = hw.simulated.as_ref().map(|p| format!(" (simulated: {p})")).unwrap_or_default();
    println!("{}{sim}", hw.chip);
    let cores = match hw.perf_cores {
        Some(p) => format!("{} cores ({p} performance)", hw.cpu_cores),
        None => format!("{} cores", hw.cpu_cores),
    };
    println!("  cpu        {cores}");
    println!("  memory     {} total, {} available now", gib(hw.total_memory_bytes), gib(hw.available_memory_bytes));
    let share = 100.0 * hw.ai_budget_bytes as f64 / hw.total_memory_bytes.max(1) as f64;
    println!("  AI budget  {} ({share:.0}% of memory)", gib(hw.ai_budget_bytes));
    match hw.memory_bandwidth_gbps {
        Some(bw) => println!("  bandwidth  {bw:.0} GB/s"),
        None => println!("  bandwidth  unknown"),
    }
    for g in &hw.gpus {
        let kind = if g.unified { "unified memory" } else { "dedicated" };
        println!("  gpu        {} ({}, {kind})", g.name, gib(g.vram_bytes));
    }
    println!("  disk       {} free for models", gb(hw.free_disk_bytes));
    println!("  power      {}", power(&hw));
    println!("  thermal    {}", thermal(hw.thermal));
}

fn power(hw: &HardwareSnapshot) -> String {
    match hw.power {
        PowerSource::Ac => "plugged in".to_string(),
        PowerSource::Battery => match hw.battery_percent {
            Some(p) => format!("on battery ({p}%)"),
            None => "on battery".to_string(),
        },
        PowerSource::Unknown => "unknown".to_string(),
    }
}

fn thermal(t: ThermalState) -> &'static str {
    match t {
        ThermalState::Nominal => "nominal",
        ThermalState::Fair => "fair",
        ThermalState::Serious => "serious",
        ThermalState::Critical => "critical",
    }
}

fn machine_line(hw: &HardwareSnapshot) -> String {
    let sim = hw.simulated.as_ref().map(|p| format!(", simulated {p}")).unwrap_or_default();
    format!("{} with {}{sim}", hw.chip, gib(hw.total_memory_bytes))
}

async fn status(h: &Harness, json: bool) {
    let s = h.status().await;
    if json {
        print_json(&s);
        return;
    }
    let catalog = h.catalog();
    println!("machine    {}", machine_line(&s.hardware));
    match &s.llama_server {
        Some(p) => println!("engine     {}", p.display()),
        None => println!("engine     llama-server not found (brew install llama.cpp, or set LAH_LLAMA_SERVER)"),
    }
    println!("catalog    {} ({} models)", s.catalog_updated, catalog.models.len());
    println!("data       {}", h.config().data_dir.display());
    println!("installed  {}", if s.installed.is_empty() { "none".to_string() } else { s.installed.join(", ") });
    match &s.default_model {
        Some(d) => {
            let have = s.installed.contains(&d.model_id);
            let size = catalog.get(&d.model_id).map(|m| gb(m.default_file().size_bytes)).unwrap_or_default();
            let state = if have { "installed".to_string() } else { format!("not installed, {size}") };
            println!("default    {} {} with {} context ({state})", d.model_id, d.quant, ctx(d.context_tokens));
        }
        None => println!("default    none: no catalog model fits this machine"),
    }
    if s.setup_needed {
        println!("setup      needed: run `harness pull --default`");
    } else {
        println!("setup      done");
    }
    if let Some(m) = &s.loaded_model {
        println!("loaded     {m}");
    }
}

#[derive(Serialize)]
struct ModelRow {
    id: String,
    name: String,
    quant: String,
    size_bytes: u64,
    fit: FitVerdict,
    max_context: u32,
    est_tokens_per_sec: Option<f32>,
    measured: bool,
    installed: bool,
    vision_installed: bool,
    license: String,
    commercial_use: bool,
    curated: bool,
    /// A model you added yourself.
    custom: bool,
    /// For a custom model whose file is gone: why it cannot run.
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable_reason: Option<String>,
}

fn models(h: &Harness, json: bool, all: bool) {
    let hw = h.hardware();
    let catalog = h.catalog();
    let installed = h.installed();
    let speeds = h.speed_table();
    let mut rows = Vec::new();
    for m in &catalog.models {
        let mine: Vec<_> = installed.iter().filter(|i| i.model_id == m.id).collect();
        if !all && !m.curated && mine.is_empty() {
            continue;
        }
        let file = m.default_file();
        let verdict = memory::fit_model(&hw, m, file, false, memory::MIN_CONTEXT, 1).verdict;
        let measured = mine.iter().find_map(|i| speeds.get(&m.id, &i.quant)).or_else(|| speeds.get(&m.id, &file.quant));
        let (speed, was_measured) = match measured {
            Some(s) => (Some(s.decode_tps), true),
            None => (memory::est_decode_tps(&hw, m, file).filter(|_| verdict.fits()), false),
        };
        rows.push(ModelRow {
            id: m.id.clone(),
            name: m.name.clone(),
            quant: file.quant.clone(),
            size_bytes: file.size_bytes,
            fit: verdict,
            max_context: memory::max_context(&hw, m, file, false, 1),
            est_tokens_per_sec: speed,
            measured: was_measured,
            installed: !mine.is_empty(),
            vision_installed: mine.iter().any(|i| i.mmproj_path.is_some()),
            license: m.license.id.clone(),
            commercial_use: m.license.commercial_use,
            curated: m.curated,
            custom: harness_core::custom::is_custom_entry(m),
            unavailable_reason: (harness_core::custom::is_custom_entry(m) && m.default_file().local_path.is_some() && mine.is_empty())
                .then(|| harness_core::custom::FILE_GONE.to_string()),
        });
    }
    if json {
        print_json(&rows);
        return;
    }
    println!("{}", machine_line(&hw));
    let mut t = Table::new(&["model", "size>", "fit", "max ctx>", "tok/s>", "installed", "license"]);
    for r in &rows {
        let speed = match r.est_tokens_per_sec {
            Some(s) if r.measured => format!("{s:.0} m"),
            Some(s) => format!("{s:.0}"),
            None => "-".to_string(),
        };
        let inst = match (r.installed, r.vision_installed) {
            (true, true) => "yes, vision",
            (true, false) => "yes",
            _ if r.unavailable_reason.is_some() => "file gone",
            _ => "-",
        };
        let lic = if r.commercial_use { r.license.clone() } else { format!("{} *", r.license) };
        let max_ctx = if r.max_context == 0 { "-".to_string() } else { ctx(r.max_context) };
        let id = if r.custom { format!("{} (yours)", r.id) } else { r.id.clone() };
        t.row(vec![id, gb(r.size_bytes), fit(r.fit).to_string(), max_ctx, speed, inst.to_string(), lic]);
    }
    println!("{}", t.render());
    println!("tok/s: estimated decode speed (m = measured here). * license limits commercial use.");
    if rows.iter().any(|r| r.custom) {
        println!("(yours): a model you added with `harness2 add-model`; its quality scores are estimates.");
    }
}

// ---------------------------------------------------------------------------
// pick, matrix

async fn pick(h: &Harness, json: bool, args: &PickArgs) -> anyhow::Result<ExitCode> {
    let req = build_request(&args.text, &args.files, &args.images)?;
    let ureq = facade::user_request(&req);
    let mut hw = h.hardware();
    if args.battery {
        hw.power = PowerSource::Battery;
    }
    if let Some(t) = args.thermal {
        hw.thermal = match t {
            Thermal::Fair => ThermalState::Fair,
            Thermal::Serious => ThermalState::Serious,
            Thermal::Critical => ThermalState::Critical,
        };
    }
    let allow_download = !args.installed_only;
    let d = match h.decide_on(hw.clone(), &ureq, allow_download).await {
        Ok(d) => d,
        Err(e) if !allow_download && e.is::<PickError>() => {
            let suggestion = h.decide_on(hw, &ureq, true).await.ok();
            if json {
                print_json(&serde_json::json!({ "error": e.to_string(), "with_downloads": suggestion }));
            } else {
                println!("no installed model can do this: {e}");
                if let Some(s) = suggestion {
                    println!("with downloads: {}", output::pick_line(&s.pick));
                }
            }
            return Ok(ExitCode::from(EXIT_NEEDS_DOWNLOAD));
        }
        Err(e) => return Err(e),
    };
    if json {
        print_json(&d);
        return Ok(ExitCode::SUCCESS);
    }
    let c = &d.classification;
    println!("machine     {}, {}, thermal {}", machine_line(&d.hardware), power(&d.hardware), thermal(d.hardware.thermal));
    println!("request     {}", output::classification_line(c));
    if !c.signals.is_empty() {
        println!("signals     {}", c.signals.join("; "));
    }
    println!("pick        {}", output::pick_line(&d.pick));
    print_list("why", &d.pick.reasons);
    if !d.pick.alternatives.is_empty() {
        println!("alternatives");
        let mut t = Table::new(&["  model", "quant", "fit", "context>", "tok/s>", "score>", "note"]);
        for a in &d.pick.alternatives {
            t.row(vec![
                format!("  {}", a.model_id),
                a.quant.clone(),
                fit(a.fit).to_string(),
                ctx(a.context_tokens),
                tps(a.est_tokens_per_sec),
                format!("{:.3}", a.score.total),
                a.rejected.clone().unwrap_or_default(),
            ]);
        }
        println!("{}", t.render());
    }
    println!("team        {}", output::team_line(&d.team));
    if let Some(limit) = &d.team.limited_by {
        println!("            limited by {limit}");
    }
    print_list("", &d.team.reasons);
    Ok(ExitCode::SUCCESS)
}

fn print_list(label: &str, items: &[String]) {
    for (i, item) in items.iter().enumerate() {
        let head = if i == 0 { label } else { "" };
        println!("{head:<11} - {item}");
    }
}

/// The six requests of the phase 1 acceptance table.
fn matrix_cases() -> Vec<(&'static str, UserRequest)> {
    let attach = |name: &str, kind: AttachmentKind, bytes: u64, text_chars: Option<u64>| Attachment {
        name: name.into(),
        kind,
        bytes,
        text_chars,
    };
    vec![
        ("chat", UserRequest { text: "hi, what's a good name for a cat?".into(), ..Default::default() }),
        (
            "code",
            UserRequest {
                text: "Why does this crash, and how do I fix it?\n```python\ndef average(xs):\n    return sum(xs) / len(xs)\n\nprint(average([]))\n```".into(),
                ..Default::default()
            },
        ),
        (
            "vision",
            UserRequest {
                text: "What is in this picture?".into(),
                attachments: vec![attach("photo.jpg", AttachmentKind::Image, 850_000, None)],
                history_tokens: 0,
            },
        ),
        (
            "long doc",
            UserRequest {
                text: "Summarize this report and list its main recommendations.".into(),
                attachments: vec![attach("report.txt", AttachmentKind::Text, 320_000, Some(320_000))],
                history_tokens: 0,
            },
        ),
        (
            "reasoning",
            UserRequest {
                text: "A train leaves at 3pm at 60 mph. A second train leaves the same station at 4pm at 80 mph on the same track. At what time does the second train catch up? Solve it step by step.".into(),
                ..Default::default()
            },
        ),
        (
            "research",
            UserRequest {
                text: "Research and compare React, Vue and Svelte using web sources: performance, ecosystem and learning curve. Cite sources.".into(),
                ..Default::default()
            },
        ),
    ]
}

#[derive(Serialize)]
struct MatrixCell {
    profile: &'static str,
    request: &'static str,
    classified_as: TaskKind,
    pick: Option<Pick>,
    team: Option<TeamPlan>,
    error: Option<String>,
}

fn matrix(h: &Harness, json: bool) {
    let catalog = h.catalog();
    let installed = HashSet::new();
    let cases = matrix_cases();
    let mut cells = Vec::new();
    for &profile in hardware::profile_names() {
        let Some(hw) = hardware::simulate(profile) else { continue };
        for (label, req) in &cases {
            let cls = picker::classify_rules(req);
            let pctx = PickContext {
                hardware: &hw,
                catalog: &catalog,
                installed: &installed,
                feedback: None,
                speeds: None,
                allow_download: true,
                curated_only: h.config().curated_only,
                controls: None,
            };
            let (pick, team, error) = match picker::pick(&cls, &pctx) {
                Ok(p) => {
                    let team = agents::plan_team(&cls, &p, &hw, &catalog);
                    (Some(p), Some(team), None)
                }
                Err(e) => (None, None, Some(e.to_string())),
            };
            cells.push(MatrixCell { profile, request: label, classified_as: cls.task, pick, team, error });
        }
    }
    if json {
        print_json(&cells);
        return;
    }
    println!("Picks per simulated profile (plugged in, nominal thermal, downloads allowed), catalog {}", catalog.updated);
    let mut headers = vec!["profile"];
    headers.extend(cases.iter().map(|(label, _)| *label));
    let mut t = Table::new(&headers);
    for &profile in hardware::profile_names() {
        let mut row = vec![profile.to_string()];
        for c in cells.iter().filter(|c| c.profile == profile) {
            let cell = match (&c.pick, &c.team) {
                (Some(p), team) => {
                    let mut s = p.model_id.clone();
                    if p.fit == FitVerdict::Tight {
                        s.push('*');
                    }
                    if c.request == "research"
                        && let Some(team) = team
                    {
                        match team.mode {
                            TeamMode::Team => s.push_str(&format!(" x{}", team.helpers_parallel)),
                            TeamMode::Solo => s.push_str(" solo"),
                        }
                    }
                    s
                }
                (None, _) => "none".to_string(),
            };
            row.push(cell);
        }
        t.row(row);
    }
    println!("{}", t.render());
    println!("* tight fit. Research: xN = helpers running at once, solo = no team.");
}

// ---------------------------------------------------------------------------
// run, team, chat

/// Files and images from disk. Images need a known extension.
pub(crate) fn build_request(text: &str, files: &[PathBuf], images: &[PathBuf]) -> anyhow::Result<RespondRequest> {
    let mut req = RespondRequest { text: text.to_string(), ..Default::default() };
    for path in files {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        req.files.push(FileInput { name: file_name(path), text: String::from_utf8_lossy(&bytes).into_owned() });
    }
    for path in images {
        let mime = image_mime(path).ok_or_else(|| anyhow!("{}: not a png, jpeg, gif, webp or bmp image", path.display()))?;
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        req.images.push(ImageInput { name: file_name(path), mime: mime.to_string(), bytes });
    }
    Ok(req)
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => return None,
    })
}

/// First Ctrl-C cancels `cancel`; a second one exits at once.
pub(crate) fn cancel_on_ctrl_c(cancel: CancellationToken) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_err() {
            return;
        }
        eprintln!("\ncancelling (Ctrl-C again to quit now)");
        cancel.cancel();
        if tokio::signal::ctrl_c().await.is_ok() {
            std::process::exit(i32::from(EXIT_CANCELLED));
        }
    })
}

fn sim_note(cli: &Cli) {
    if let Some(p) = &cli.sim
        && !cli.json
    {
        eprintln!("note: decisions use the simulated {p}; the engine still runs on this machine");
    }
}

/// One `respond` call; errors were already shown by the printer.
async fn respond_once(
    h: &Harness,
    req: RespondRequest,
    gate: Arc<dyn PermissionGate>,
    printer: &Printer,
    cancel: CancellationToken,
) -> Result<Reply, ExitCode> {
    respond_with_sink(h, req, gate, printer, printer.sink(), cancel).await
}

/// `respond_once` with a custom event sink (`harness2 xray` adds the steps).
pub(crate) async fn respond_with_sink(
    h: &Harness,
    req: RespondRequest,
    gate: Arc<dyn PermissionGate>,
    printer: &Printer,
    sink: facade::EventSink,
    cancel: CancellationToken,
) -> Result<Reply, ExitCode> {
    let result = h.respond(req, gate, sink, cancel).await;
    printer.finish_answer();
    result.map_err(|e| {
        if e.is::<NeedsDownload>() {
            ExitCode::from(EXIT_NEEDS_DOWNLOAD)
        } else if e.is::<Cancelled>() {
            ExitCode::from(EXIT_CANCELLED)
        } else {
            ExitCode::FAILURE
        }
    })
}

async fn run(cli: &Cli, args: &RunArgs) -> anyhow::Result<ExitCode> {
    let h = open(cli, &args.roots).await?;
    let mut req = build_request(&args.text, &args.files, &args.images)?;
    req.allow_download = args.yes;
    req.force_solo = args.solo;
    sim_note(cli);
    let printer = Printer::new(if cli.json { Style::Json } else { Style::Answer });
    let gate: Arc<dyn PermissionGate> = Arc::new(SessionGate::new(TerminalGate::new(LineInput::default())));
    let cancel = CancellationToken::new();
    let watcher = cancel_on_ctrl_c(cancel.clone());
    let result = respond_once(&h, req, gate, &printer, cancel).await;
    watcher.abort();
    h.shutdown().await;
    Ok(match result {
        Ok(_) => ExitCode::SUCCESS,
        Err(code) => code,
    })
}

async fn team(cli: &Cli, args: &TeamArgs) -> anyhow::Result<ExitCode> {
    if args.roots.is_empty() && !cli.json {
        eprintln!("note: no --root given, so the agents cannot read local files");
    }
    let h = open(cli, &args.roots).await?;
    sim_note(cli);
    let req = RespondRequest { text: args.task.clone(), allow_download: args.yes, force_team: true, ..Default::default() };
    let printer = Printer::new(if cli.json { Style::Json } else { Style::Timeline });
    let gate: Arc<dyn PermissionGate> = Arc::new(SessionGate::new(TerminalGate::new(LineInput::default())));
    let cancel = CancellationToken::new();
    let watcher = cancel_on_ctrl_c(cancel.clone());
    let result = respond_once(&h, req, gate, &printer, cancel).await;
    watcher.abort();
    h.shutdown().await;
    match result {
        Ok(reply) => {
            if !cli.json {
                if reply.team {
                    println!("max concurrency: {} helper{} at once", reply.max_concurrency, if reply.max_concurrency == 1 { "" } else { "s" });
                } else {
                    println!("max concurrency: no team ran (one model answered)");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(code) => Ok(code),
    }
}

const CHAT_HELP: &str = "Commands: /up and /down rate the last answer, /retry asks again, /quit leaves. Ctrl-C stops an answer.";

async fn chat(cli: &Cli, args: &ChatArgs) -> anyhow::Result<ExitCode> {
    let h = Arc::new(open(cli, &args.roots).await?);
    sim_note(cli);
    let input = LineInput::default();
    let gate: Arc<dyn PermissionGate> = Arc::new(SessionGate::new(TerminalGate::new(input.clone())));
    let style = if cli.json { Style::Json } else { Style::Answer };

    // Ctrl-C stops the answer in progress; at the prompt it quits.
    let current: Arc<Mutex<Option<CancellationToken>>> = Arc::default();
    {
        let current = current.clone();
        let h = h.clone();
        tokio::spawn(async move {
            while tokio::signal::ctrl_c().await.is_ok() {
                let token = current.lock().unwrap_or_else(|e| e.into_inner()).take();
                match token {
                    Some(t) => {
                        eprintln!("\n(stopping)");
                        t.cancel();
                    }
                    None => {
                        eprintln!();
                        h.shutdown().await;
                        std::process::exit(i32::from(EXIT_CANCELLED));
                    }
                }
            }
        });
    }

    if !cli.json {
        eprintln!("Chat with local models; each message picks its own. {CHAT_HELP}");
    }
    let mut history: Vec<Turn> = Vec::new();
    // Files read in this chat keep later web fetches asking first.
    let mut files_read = false;
    // Model, task and text of the last answered message.
    let mut last: Option<(String, TaskKind, String)> = None;
    loop {
        if !cli.json {
            eprint!("> ");
            let _ = std::io::stderr().flush();
        }
        let Some(line) = input.next_line().await else { break };
        let line = line.trim();
        let text = match line {
            "" => continue,
            "/quit" | "/exit" | "/q" => break,
            "/help" => {
                eprintln!("{CHAT_HELP}");
                continue;
            }
            "/up" | "/down" => {
                let signal = if line == "/up" { Signal::ThumbsUp } else { Signal::ThumbsDown };
                match &last {
                    Some((model, task, _)) => match h.record_feedback(model, *task, signal) {
                        Ok(()) => eprintln!("noted: {} for {model} on {task}", if line == "/up" { "thumbs up" } else { "thumbs down" }),
                        Err(e) => eprintln!("error: saving feedback: {e:#}"),
                    },
                    None => eprintln!("nothing to rate yet"),
                }
                continue;
            }
            "/retry" => match last.take() {
                Some((model, task, text)) => {
                    if let Err(e) = h.record_feedback(&model, task, Signal::Retry) {
                        eprintln!("error: saving feedback: {e:#}");
                    }
                    // Drop the answered pair; the same message goes again.
                    history.truncate(history.len().saturating_sub(2));
                    text
                }
                None => {
                    eprintln!("nothing to retry");
                    continue;
                }
            },
            other if other.starts_with('/') => {
                eprintln!("unknown command {other}. {CHAT_HELP}");
                continue;
            }
            other => other.to_string(),
        };

        let token = CancellationToken::new();
        *current.lock().unwrap_or_else(|e| e.into_inner()) = Some(token.clone());
        let req = RespondRequest {
            history: history.clone(),
            text: text.clone(),
            allow_download: args.yes,
            files_read_earlier: files_read,
            ..Default::default()
        };
        let printer = Printer::new(style);
        let result = respond_once(&h, req, gate.clone(), &printer, token).await;
        current.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Ok(reply) = result {
            files_read |= reply.files_read;
            history.push(Turn { role: MsgRole::User, text: text.clone() });
            history.push(Turn { role: MsgRole::Assistant, text: reply.text });
            last = Some((reply.model_id, reply.task, text));
        }
    }
    h.shutdown().await;
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------------------
// pull, bench, feedback, catalog-refresh

async fn pull(cli: &Cli, model_id: Option<&str>, default: bool, mmproj: bool) -> anyhow::Result<()> {
    let h = open(cli, &[]).await?;
    let catalog = h.catalog();
    let id = match (default, model_id) {
        (true, _) => {
            let s = h.status().await;
            s.default_model.map(|d| d.model_id).ok_or_else(|| anyhow!("no catalog model fits this machine"))?
        }
        (false, Some(id)) => id.to_string(),
        (false, None) => bail!("name a model id or pass --default"),
    };
    let entry = catalog.get(&id).ok_or_else(|| anyhow!("unknown model {id:?}; see `harness models --all`"))?;
    let have = h.installed().into_iter().any(|m| m.model_id == id && (!mmproj || m.mmproj_path.is_some()));
    if !cli.json && !have {
        let mut bytes = entry.default_file().size_bytes;
        if mmproj && let Some(mp) = &entry.mmproj {
            bytes += mp.size_bytes;
        }
        let lic = if entry.license.commercial_use {
            entry.license.name.clone()
        } else {
            format!("{} (limits commercial use)", entry.license.name)
        };
        eprintln!("downloading {} ({id}): {}, license {lic}", entry.name, gb(bytes));
    }
    let printer = Printer::new(if cli.json { Style::Json } else { Style::Answer });
    let cancel = CancellationToken::new();
    let watcher = cancel_on_ctrl_c(cancel.clone());
    let got = if default {
        h.setup_default(printer.sink(), cancel).await
    } else {
        h.download(&id, mmproj, printer.sink(), cancel).await
    };
    watcher.abort();
    let got = got?;
    if cli.json {
        print_json(&got);
    } else {
        println!("installed {} {} at {}", got.model_id, got.quant, got.path.display());
        if let Some(p) = &got.mmproj_path {
            println!("vision projector at {}", p.display());
        }
    }
    Ok(())
}

async fn bench(cli: &Cli, model_id: Option<&str>) -> anyhow::Result<()> {
    let h = open(cli, &[]).await?;
    sim_note(cli);
    let printer = Printer::new(if cli.json { Style::Json } else { Style::Answer });
    let result = h.speed_test(model_id, printer.sink()).await;
    h.shutdown().await;
    let sample = result?;
    if cli.json {
        print_json(&sample);
    } else {
        println!(
            "prompt {:.1} tok/s, decode {:.1} tok/s (saved to the speed table)",
            sample.prompt_tps, sample.decode_tps
        );
    }
    Ok(())
}

fn feedback(h: &Harness, json: bool, model: &str, task: &str, vote: Vote) -> anyhow::Result<()> {
    if h.catalog().get(model).is_none() {
        bail!("unknown model {model:?}; see `harness models --all`");
    }
    let normalized = task.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    let task = TaskKind::parse(&normalized).ok_or_else(|| {
        let names: Vec<&str> = TaskKind::ALL.iter().map(|t| t.as_str()).collect();
        anyhow!("unknown task {task:?}; one of {}", names.join(", "))
    })?;
    let (signal, word) = match vote {
        Vote::Up => (Signal::ThumbsUp, "thumbs up"),
        Vote::Down => (Signal::ThumbsDown, "thumbs down"),
        Vote::Retry => (Signal::Retry, "retry"),
    };
    h.record_feedback(model, task, signal)?;
    if json {
        print_json(&serde_json::json!({ "model_id": model, "task": task, "signal": signal }));
    } else {
        println!("recorded {word} for {model} on {task}");
    }
    Ok(())
}

async fn catalog_refresh(h: &Harness, json: bool) -> anyhow::Result<()> {
    let outcome = h.refresh_catalog().await?;
    let catalog = h.catalog();
    let changed = matches!(outcome, RefreshOutcome::Updated { .. });
    if json {
        print_json(&serde_json::json!({
            "updated": changed,
            "catalog_updated": catalog.updated,
            "models": catalog.models.len(),
        }));
    } else if let RefreshOutcome::Updated { updated, models } = outcome {
        println!("catalog updated: {updated}, {models} models");
    } else {
        println!("catalog is up to date ({}, {} models)", catalog.updated, catalog.models.len());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// eval

/// One scored method, as `harness eval --json` prints it.
#[derive(Serialize)]
struct EvalRow {
    method: String,
    /// The router is asked below this rule confidence (None: rules only).
    threshold: Option<f32>,
    agreed: eval::Metrics,
    all: eval::Metrics,
}

#[derive(Serialize)]
struct EvalMistake {
    id: String,
    gold_task: TaskKind,
    gold_splittable: bool,
    task: TaskKind,
    splittable: bool,
    confidence: f32,
    source: picker::ClassifierSource,
    signals: Vec<String>,
    /// Profiles where the model differs from the one the gold classification gets.
    picks: Vec<eval::PickMiss>,
    text: String,
}

#[derive(Serialize)]
struct EvalReport {
    file: PathBuf,
    split: &'static str,
    items: usize,
    agreed_items: usize,
    profiles: Vec<String>,
    router: Option<String>,
    rows: Vec<EvalRow>,
    /// Best threshold on this split (dev sweeps only).
    best_threshold: Option<f32>,
    /// Best threshold whose added router time per request stays within
    /// `eval::LATENCY_BUDGET_MS` (dev sweeps only).
    best_threshold_within_budget: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mistakes: Option<Vec<EvalMistake>>,
}

async fn eval(cli: &Cli, args: &EvalArgs) -> anyhow::Result<ExitCode> {
    let split = match args.split {
        EvalSplit::Dev => eval::Split::Dev,
        EvalSplit::Test => eval::Split::Test,
        EvalSplit::All => eval::Split::All,
    };
    if args.router != EvalRouter::None && args.threshold.is_none() && split != eval::Split::Dev {
        bail!("tune the threshold on dev (--split dev), then pass it with --threshold for the {} split", split.as_str());
    }
    if args.errors && split != eval::Split::Dev {
        bail!("--errors lists dev requests only, so the {} split stays unseen", split.as_str());
    }
    let path = args.file.clone().unwrap_or_else(eval::default_set_path);
    let all_items = eval::load(&path)?;
    let items: Vec<&eval::EvalItem> = all_items.iter().filter(|i| i.in_split(split)).collect();
    if items.is_empty() {
        bail!("{} has no requests in the {} split", path.display(), split.as_str());
    }
    let catalog = Catalog::embedded();
    let judge = eval::PickJudge::new(catalog.clone(), &args.profiles)?;
    let data_dir = cli.data_dir.clone().unwrap_or_else(harness_core::paths::app_data_dir);

    let rules_outcomes = eval::classify_all(&items, None, 0.0, |_, _| {}).await;
    let rules = eval::Scored::new(items.clone(), rules_outcomes, &judge);

    // The router under test, and the engines it runs on (stopped before returning).
    let engines = match args.router {
        EvalRouter::Loaded | EvalRouter::Arch => {
            let server = engine::find_llama_server().ok_or_else(|| anyhow!("llama-server was not found (set LAH_LLAMA_SERVER)"))?;
            Some(Arc::new(engine::EngineManager::new(server, data_dir.join("logs"))))
        }
        EvalRouter::None | EvalRouter::Apple => None,
    };
    let routed = async {
        let router: Box<dyn picker::RouterModel> = match args.router {
            EvalRouter::None => return Ok(None),
            EvalRouter::Loaded => {
                let engines = engines.clone().expect("engines for the loaded model");
                let store = eval_store(cli, &data_dir);
                eprintln!("loading {} as the router...", args.router_model);
                eval::load_router_model(&engines, &store, &catalog, &args.router_model).await?;
                Box::new(LoadedModelRouter::new(engines))
            }
            EvalRouter::Apple => {
                let router = AppleRouter::new();
                let a = router.availability().await;
                if !a.available {
                    bail!("Apple's on-device model is not available: {}", a.reason);
                }
                Box::new(router)
            }
            EvalRouter::Arch => {
                let engines = engines.clone().expect("engines for Arch-Router");
                let router = ArchRouter::new(engines, eval_store(cli, &data_dir), catalog.get(ARCH_ROUTER_ID).cloned());
                if router.model_path().is_none() {
                    bail!(
                        "{ARCH_ROUTER_ID} is not downloaded. Read its license first (commercial use needs a separate license from DigitalOcean), then: harness pull {ARCH_ROUTER_ID}"
                    );
                }
                Box::new(router)
            }
        };
        // One untimed call first: it starts an engine that is not running yet and warms the cache.
        let warm = UserRequest { text: "Could you help me with something?".into(), ..Default::default() };
        if let Err(e) = router.classify(&warm, &picker::classify_rules(&warm)).await {
            eprintln!("warning: the warm-up request failed: {e:#}");
        }
        let label = match args.router {
            EvalRouter::Loaded => format!("loaded model {}", args.router_model),
            _ => router.name().to_string(),
        };
        let call_below = args.threshold.unwrap_or(eval::ALWAYS);
        let tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
        let outcomes = eval::classify_all(&items, Some(router.as_ref()), call_below, |done, total| {
            if tty {
                eprint!("\r  routed {done}/{total}");
                if done == total {
                    eprintln!();
                }
            }
        })
        .await;
        anyhow::Ok(Some((label, outcomes)))
    }
    .await;
    if let Some(engines) = &engines
        && let Err(e) = engines.shutdown().await
    {
        eprintln!("warning: stopping llama-server: {e:#}");
    }
    let routed = routed?;

    let mut rows = vec![EvalRow {
        method: "rules only".into(),
        threshold: None,
        agreed: rules.metrics(0.0, true, &judge),
        all: rules.metrics(0.0, false, &judge),
    }];
    let mut best_threshold = None;
    let mut best_threshold_within_budget = None;
    let mut router_label = None;
    let mut mistakes_at = (&rules, 0.0f32);
    let scored;
    if let Some((label, outcomes)) = routed {
        scored = eval::Scored::new(items.clone(), outcomes, &judge);
        let thresholds = match args.threshold {
            Some(t) => vec![t],
            None => scored.candidate_thresholds().into_iter().filter(|&t| t > 0.0).collect(),
        };
        for t in thresholds {
            let method = if t >= eval::ALWAYS { "router always".to_string() } else { format!("rules + router below {t:.3}") };
            rows.push(EvalRow { method, threshold: Some(t), agreed: scored.metrics(t, true, &judge), all: scored.metrics(t, false, &judge) });
        }
        let chosen = match args.threshold {
            Some(t) => t,
            None => {
                let (t, _) = scored.tune(&judge, None);
                best_threshold = Some(t);
                best_threshold_within_budget = Some(scored.tune(&judge, Some(eval::LATENCY_BUDGET_MS)).0);
                t
            }
        };
        mistakes_at = (&scored, chosen);
        router_label = Some(label);
    }

    let mistakes = args.errors.then(|| {
        let (s, t) = mistakes_at;
        s.mistakes(t, &judge)
            .into_iter()
            .map(|m| EvalMistake {
                id: m.item.id.clone(),
                gold_task: m.item.gold_task,
                gold_splittable: m.item.gold_splittable,
                task: m.cls.task,
                splittable: m.cls.splittable,
                confidence: m.cls.confidence,
                source: m.cls.source,
                signals: m.cls.signals.clone(),
                picks: m.picks,
                text: m.item.text.chars().take(160).collect::<String>().replace('\n', " "),
            })
            .collect::<Vec<_>>()
    });
    let report = EvalReport {
        file: path,
        split: split.as_str(),
        items: items.len(),
        agreed_items: items.iter().filter(|i| i.agreed).count(),
        profiles: judge.profiles(),
        router: router_label,
        rows,
        best_threshold,
        best_threshold_within_budget,
        mistakes,
    };
    if cli.json {
        print_json(&report);
    } else {
        print_eval(&report);
    }
    Ok(ExitCode::SUCCESS)
}

fn print_eval(r: &EvalReport) {
    println!(
        "{} split: {} requests ({} agreed) from {}. Router: {}.",
        r.split,
        r.items,
        r.agreed_items,
        r.file.display(),
        r.router.as_deref().unwrap_or("none")
    );
    println!("Pick agreement: same model from the predicted and the gold classification (downloads allowed, curated only).");
    let pct = |v: f64| format!("{:.1}", v * 100.0);
    for (title, agreed) in [("Agreed lines (headline)", true), ("All lines", false)] {
        println!("\n{title}");
        let mut headers: Vec<String> = ["method", "n>", "task %>", "macro F1>", "split %>"].iter().map(|s| s.to_string()).collect();
        headers.extend(r.profiles.iter().map(|p| format!("pick {p} %>")));
        headers.extend(["router calls %>", "mean ms>", "added ms>", "errors>"].iter().map(|s| s.to_string()));
        let header_refs: Vec<&str> = headers.iter().map(String::as_str).collect();
        let mut t = Table::new(&header_refs);
        for row in &r.rows {
            let m = if agreed { &row.agreed } else { &row.all };
            let mut cells = vec![row.method.clone(), m.items.to_string(), pct(m.task_accuracy), format!("{:.3}", m.macro_f1), pct(m.splittable_accuracy)];
            cells.extend(m.pick_agreement.iter().map(|p| pct(p.agreement)));
            cells.push(pct(m.router_call_rate));
            cells.push(m.mean_router_ms.map(|ms| format!("{ms:.0}")).unwrap_or_else(|| "-".into()));
            cells.push(format!("{:.0}", m.added_ms_per_request()));
            cells.push(m.router_errors.to_string());
            t.row(cells);
        }
        println!("{}", t.render());
    }
    if let Some(t) = r.best_threshold {
        println!("\nBest threshold on this split (pick agreement, then task accuracy, then fewer calls): {t:.3}");
    }
    if let Some(t) = r.best_threshold_within_budget {
        println!(
            "Best threshold adding at most {:.0} ms of router time per request: {t:.3}",
            harness_core::eval::LATENCY_BUDGET_MS
        );
    }
    if let Some(mistakes) = &r.mistakes {
        println!("\nWrong task, splittable flag or pick on {} requests:", mistakes.len());
        for m in mistakes {
            println!(
                "{}  gold {}{}  got {}{} ({:.2}, {})  {}",
                m.id,
                m.gold_task,
                if m.gold_splittable { "+split" } else { "" },
                m.task,
                if m.splittable { "+split" } else { "" },
                m.confidence,
                output::source(m.source),
                m.signals.join("; ")
            );
            let name = |r: &Result<String, String>| r.clone().unwrap_or_else(|e| format!("no pick ({e})"));
            for p in &m.picks {
                println!("      {}: picks {}, gold picks {}", p.profile, name(&p.got), name(&p.gold));
            }
            println!("      {}", m.text);
        }
    }
}

// ---------------------------------------------------------------------------
// add-model, remove-model, test-model

/// A file on this Mac when `source` names one, else a Hugging Face link.
async fn add_model(cli: &Cli, source: &str, name: Option<String>, yes: bool) -> anyhow::Result<()> {
    use harness_core::custom::CustomPreview;
    let h = open(cli, &[]).await?;
    let path = Path::new(source);
    let is_file = path.exists();
    let preview: CustomPreview = if is_file { h.inspect_model_file(path)? } else { h.preview_model_link(source).await? };
    if preview.already_added {
        bail!("You already added this model");
    }
    if !cli.json {
        print_preview(&preview, name.as_deref());
    }
    if !yes {
        if cli.json || !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            bail!("pass --yes to add it without asking");
        }
        eprint!("Add this model? [y/N] ");
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("not added");
            return Ok(());
        }
    }
    let model = if is_file {
        h.add_model_file(path, name)?
    } else {
        let printer = Printer::new(if cli.json { Style::Json } else { Style::Answer });
        let cancel = CancellationToken::new();
        let watcher = cancel_on_ctrl_c(cancel.clone());
        let got = h.add_model_link(source, name, printer.sink(), cancel).await;
        watcher.abort();
        got?
    };
    if cli.json {
        print_json(&model);
    } else {
        println!("added {} ({}): try it with `harness2 test-model {}`", model.name, model.id, model.id);
    }
    Ok(())
}

fn print_preview(p: &harness_core::custom::CustomPreview, name: Option<&str>) {
    println!("name       {}", name.unwrap_or(&p.suggested_name));
    println!("size       {}", gb(p.size_bytes));
    println!("fit        {}", p.fit_explain);
    match p.est_tokens_per_sec {
        Some(s) => println!("speed      about {s:.0} tokens per second (estimate)"),
        None => println!("speed      unknown"),
    }
    println!("license    {}", p.license.as_deref().unwrap_or("not found"));
    for w in &p.warnings {
        println!("note       {w}");
    }
}

async fn remove_model(h: &Harness, json: bool, model_id: &str, delete_download: bool) -> anyhow::Result<()> {
    h.remove_custom_model(model_id, delete_download).await?;
    h.shutdown().await;
    if json {
        print_json(&serde_json::json!({ "removed": model_id, "deleted_download": delete_download }));
    } else {
        println!("removed {model_id} from your models");
    }
    Ok(())
}

async fn test_model(cli: &Cli, model_id: &str) -> anyhow::Result<ExitCode> {
    let h = open(cli, &[]).await?;
    let printer = Printer::new(if cli.json { Style::Json } else { Style::Answer });
    let result = h.test_model(model_id, printer.sink()).await;
    h.shutdown().await;
    let result = result?;
    if cli.json {
        print_json(&result);
    } else if result.ok {
        match result.decode_tps {
            Some(t) => println!("{model_id} works: about {t:.0} tokens per second"),
            None => println!("{model_id} works"),
        }
    } else {
        println!("{model_id} did not work: {}", result.error.as_deref().unwrap_or("unknown reason"));
    }
    Ok(if result.ok { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
