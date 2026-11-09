//! Human-readable formatting: sizes, tables, decisions and the event printer
//! that streams answers to stdout and progress to stderr.

use harness_core::agents::{AgentEvent, TeamMode, TeamPlan};
use harness_core::harness::{Decision, EventSink, HarnessEvent, Reply};
use harness_core::memory::FitVerdict;
use harness_core::picker::{ClassifierSource, Classification, Pick};
use serde::Serialize;
use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Decimal gigabytes, as Hugging Face shows file sizes.
pub fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// Binary gigabytes, as macOS shows memory ("16 GB" of RAM is 16 GiB).
pub fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / GIB)
}

pub fn fit(v: FitVerdict) -> &'static str {
    match v {
        FitVerdict::Comfortable => "comfortable",
        FitVerdict::Tight => "tight",
        FitVerdict::Split => "split",
        FitVerdict::NoFit => "no fit",
    }
}

pub fn tps(v: Option<f32>) -> String {
    v.map_or_else(|| "?".to_string(), |t| format!("{t:.0}"))
}

/// "32k" style context size.
pub fn ctx(tokens: u32) -> String {
    if tokens >= 1024 && tokens.is_multiple_of(1024) { format!("{}k", tokens / 1024) } else { tokens.to_string() }
}

pub fn print_json<T: Serialize>(value: &T) {
    match serde_json::to_string_pretty(value) {
        Ok(s) => println!("{s}"),
        Err(e) => eprintln!("error: encoding JSON: {e}"),
    }
}

/// Plain text table: left-aligned columns, except those marked right-aligned.
pub struct Table {
    headers: Vec<String>,
    right: Vec<bool>,
    rows: Vec<Vec<String>>,
}

impl Table {
    /// Headers ending in '>' are right-aligned (the '>' is not printed).
    pub fn new(headers: &[&str]) -> Table {
        Table {
            headers: headers.iter().map(|h| h.trim_end_matches('>').to_string()).collect(),
            right: headers.iter().map(|h| h.ends_with('>')).collect(),
            rows: Vec::new(),
        }
    }

    pub fn row(&mut self, cells: Vec<String>) {
        self.rows.push(cells);
    }

    pub fn render(&self) -> String {
        let n = self.headers.len();
        let mut widths: Vec<usize> = self.headers.iter().map(|h| h.chars().count()).collect();
        for r in &self.rows {
            for (i, c) in r.iter().enumerate().take(n) {
                widths[i] = widths[i].max(c.chars().count());
            }
        }
        let line = |cells: &[String]| {
            let mut out = String::new();
            for (i, w) in widths.iter().enumerate() {
                let c = cells.get(i).map(String::as_str).unwrap_or("");
                let pad = w.saturating_sub(c.chars().count());
                if i > 0 {
                    out.push_str("  ");
                }
                if self.right[i] {
                    out.push_str(&" ".repeat(pad));
                    out.push_str(c);
                } else {
                    out.push_str(c);
                    if i + 1 < n {
                        out.push_str(&" ".repeat(pad));
                    }
                }
            }
            out.trim_end().to_string()
        };
        let mut out = line(&self.headers);
        for r in &self.rows {
            out.push('\n');
            out.push_str(&line(r));
        }
        out
    }
}

pub fn source(s: ClassifierSource) -> &'static str {
    match s {
        ClassifierSource::Rules => "rules",
        ClassifierSource::RouterModel => "router model",
        ClassifierSource::Fallback => "fallback",
    }
}

/// One line: task, confidence, source, needs, context.
pub fn classification_line(c: &Classification) -> String {
    let mut needs = Vec::new();
    if c.needs_vision {
        needs.push("vision");
    }
    if c.needs_tools {
        needs.push("tools");
    }
    if c.splittable {
        needs.push("splittable");
    }
    let needs = if needs.is_empty() { String::new() } else { format!(", {}", needs.join(", ")) };
    format!(
        "{} (confidence {:.2}, {}){needs}, needs {} tokens of context",
        c.task,
        c.confidence,
        source(c.source),
        c.context_tokens_needed
    )
}

/// One line: model, quant, context, fit, speed, thinking, projector, download.
pub fn pick_line(p: &Pick) -> String {
    let mut s = format!(
        "{} {} with {} context, {}, ~{} tok/s, score {:.3}",
        p.model_id,
        p.quant,
        ctx(p.context_tokens),
        fit(p.fit),
        tps(p.est_tokens_per_sec),
        p.score.total
    );
    if p.with_mmproj {
        s.push_str(", vision projector");
    }
    s.push_str(if p.thinking { ", thinking on" } else { ", thinking off" });
    if p.needs_download {
        s.push_str(", needs a download");
    }
    s
}

/// One line describing the team plan.
pub fn team_line(t: &TeamPlan) -> String {
    match t.mode {
        TeamMode::Solo => format!("solo, {} context", ctx(t.lead_ctx)),
        TeamMode::Team => {
            let helpers = match &t.helper_model_id {
                Some(id) => format!("on {id}"),
                None => "sharing the lead model".to_string(),
            };
            format!(
                "lead + up to {} subtasks, {} helper{} at once {helpers}; lead {} context, {} per helper, {} engine slot{}",
                t.max_subtasks,
                t.helpers_parallel,
                if t.helpers_parallel == 1 { "" } else { "s" },
                ctx(t.lead_ctx),
                ctx(t.ctx_per_helper),
                t.engine_slots,
                if t.engine_slots == 1 { "" } else { "s" }
            )
        }
    }
}

/// Short decision summary for `run` and `chat` (stderr).
pub fn decision_summary(d: &Decision) -> String {
    let p = &d.pick;
    let mut s = format!("{} {} for {} ({} context", p.model_id, p.quant, d.classification.task, ctx(p.context_tokens));
    if p.with_mmproj {
        s.push_str(", vision");
    }
    if p.thinking {
        s.push_str(", thinking");
    }
    s.push(')');
    match d.team.mode {
        TeamMode::Solo => s.push_str(", solo"),
        TeamMode::Team => s.push_str(&format!(", team of {} helper{} at once", d.team.helpers_parallel, if d.team.helpers_parallel == 1 { "" } else { "s" })),
    }
    if d.kept_loaded {
        s.push_str(", kept the loaded model");
    }
    if p.needs_download {
        s.push_str(", downloading it first");
    }
    s
}

pub fn agent_line(e: &AgentEvent) -> Option<String> {
    Some(match e {
        AgentEvent::Planning => "lead is planning".to_string(),
        AgentEvent::Planned { subtasks, parallel } => {
            let mut s = format!("planned {} subtask{}, up to {parallel} at once", subtasks.len(), if subtasks.len() == 1 { "" } else { "s" });
            for t in subtasks {
                s.push_str(&format!("\n    {}. {}", t.id, t.title));
            }
            s
        }
        AgentEvent::HelperStarted { id, title } => format!("helper {id} started: {title}"),
        AgentEvent::ToolCall { agent, tool, summary } => format!("{agent} calls {tool}: {summary}"),
        AgentEvent::ToolResult { agent, tool, ok, chars } => {
            format!("{agent} {tool} {} ({chars} chars)", if *ok { "ok" } else { "failed" })
        }
        AgentEvent::HelperFinished { id, chars, secs } => format!("helper {id} finished in {secs:.1} s ({chars} chars)"),
        AgentEvent::HelperFailed { id, error } => format!("helper {id} failed: {error}"),
        AgentEvent::Merging => "lead is merging the results".to_string(),
        AgentEvent::AnswerDelta { .. } => return None,
        AgentEvent::Done { .. } => "agents done".to_string(),
    })
}

pub fn reply_stats(r: &Reply) -> String {
    let mut s = format!("{} ({}), {:.1} s", r.model_name, r.model_id, r.secs);
    if let Some(d) = r.decode_tps {
        s.push_str(&format!(", {d:.1} tok/s"));
    }
    if let Some(p) = r.prompt_tps {
        s.push_str(&format!(", prompt {p:.0} tok/s"));
    }
    s.push_str(&format!(", {} tokens", r.completion_tokens));
    if r.team {
        s.push_str(&format!(", team (max {} helpers at once)", r.max_concurrency));
    }
    s
}

/// How events are shown.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// One JSON object per line on stdout.
    Json,
    /// Answer on stdout, progress on stderr (`run`, `chat`).
    Answer,
    /// Every event on stdout with a timestamp, then the answer (`team`).
    Timeline,
}

struct PrinterState {
    started: Instant,
    /// Inside a streamed answer (stdout has unterminated text).
    in_answer: bool,
    answer_ends_newline: bool,
    in_reasoning: bool,
    reasoning_started: Instant,
    last_progress: Option<Instant>,
    running_helpers: u32,
    /// stderr is a terminal: dim the thinking note.
    dim: bool,
    /// Style::Timeline (progress on stdout).
    timeline: bool,
}

/// Turns `HarnessEvent`s into terminal output.
#[derive(Clone)]
pub struct Printer {
    style: Style,
    state: Arc<Mutex<PrinterState>>,
}

impl Printer {
    pub fn new(style: Style) -> Printer {
        Printer {
            style,
            state: Arc::new(Mutex::new(PrinterState {
                started: Instant::now(),
                in_answer: false,
                answer_ends_newline: true,
                in_reasoning: false,
                reasoning_started: Instant::now(),
                last_progress: None,
                running_helpers: 0,
                dim: std::io::stderr().is_terminal(),
                timeline: style == Style::Timeline,
            })),
        }
    }

    pub fn sink(&self) -> EventSink {
        let me = self.clone();
        Arc::new(move |e| me.show(e))
    }

    /// Ends an unterminated answer line (before printing something else).
    pub fn finish_answer(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        end_answer(&mut st);
    }

    fn show(&self, e: HarnessEvent) {
        if self.style == Style::Json {
            if let Ok(s) = serde_json::to_string(&e) {
                println!("{s}");
            }
            return;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let stamp = format!("[{:>6.1}s]", st.started.elapsed().as_secs_f32());
        let timeline = self.style == Style::Timeline;
        // Progress lines: stdout with a timestamp (team), else stderr.
        let note = |st: &mut PrinterState, text: &str| {
            end_answer(st);
            end_reasoning(st);
            if timeline {
                println!("{stamp} {text}");
            } else {
                eprintln!("{text}");
            }
        };
        match e {
            HarnessEvent::Decided { decision } => {
                note(&mut st, &format!("model: {}", decision_summary(&decision)));
                if timeline {
                    for r in &decision.team.reasons {
                        println!("{:>9} - {r}", "");
                    }
                }
            }
            HarnessEvent::NeedsDownload { model_id, name, bytes, license, reason } => {
                let lic = if license.commercial_use {
                    license.name.clone()
                } else {
                    format!("{} (limits commercial use)", license.name)
                };
                note(
                    &mut st,
                    &format!(
                        "{reason}\nNeeds {name} ({model_id}), {} to download, license {lic}.\nRun again with --yes, or download it with: harness pull {model_id}",
                        gb(bytes)
                    ),
                );
            }
            HarnessEvent::Download { progress } => {
                let done = progress.total_bytes > 0 && progress.downloaded_bytes >= progress.total_bytes;
                let due = st.last_progress.is_none_or(|t| t.elapsed().as_millis() >= 500);
                if done || due {
                    st.last_progress = Some(Instant::now());
                    end_answer(&mut st);
                    let pct = if progress.total_bytes > 0 {
                        100.0 * progress.downloaded_bytes as f64 / progress.total_bytes as f64
                    } else {
                        0.0
                    };
                    let line = format!(
                        "downloading {}: {} of {} ({pct:.0}%, {:.1} MB/s)",
                        progress.file,
                        gb(progress.downloaded_bytes),
                        gb(progress.total_bytes),
                        progress.bytes_per_sec / 1e6
                    );
                    if timeline {
                        println!("{stamp} {line}");
                    } else if std::io::stderr().is_terminal() {
                        eprint!("\r{line}\x1b[K{}", if done { "\n" } else { "" });
                    } else {
                        eprintln!("{line}");
                    }
                }
            }
            HarnessEvent::EngineLoading { model_id, context, slots } => {
                let slots = if slots > 1 { format!(", {slots} slots") } else { String::new() };
                note(&mut st, &format!("loading {model_id} ({} context{slots})", ctx(context)));
            }
            HarnessEvent::EngineReady { model_id, secs } => note(&mut st, &format!("{model_id} ready in {secs:.1} s")),
            HarnessEvent::Delta { text } => {
                end_reasoning(&mut st);
                if timeline && !st.in_answer {
                    println!("{stamp} answer:");
                }
                if !text.is_empty() {
                    st.in_answer = true;
                    st.answer_ends_newline = text.ends_with('\n');
                    print!("{text}");
                    let _ = std::io::stdout().flush();
                }
            }
            HarnessEvent::Reasoning { .. } => {
                // The thinking text itself is only in --json output.
                if !st.in_reasoning {
                    end_answer(&mut st);
                    st.in_reasoning = true;
                    st.reasoning_started = Instant::now();
                    if timeline {
                        println!("{stamp} thinking");
                    } else {
                        eprint!("{}thinking...", if st.dim { "\x1b[2m" } else { "" });
                        let _ = std::io::stderr().flush();
                    }
                }
            }
            HarnessEvent::Agent { event } => {
                match &event {
                    AgentEvent::HelperStarted { .. } => st.running_helpers += 1,
                    AgentEvent::HelperFinished { .. } | AgentEvent::HelperFailed { .. } => {
                        st.running_helpers = st.running_helpers.saturating_sub(1)
                    }
                    _ => {}
                }
                let running = st.running_helpers;
                if let Some(mut line) = agent_line(&event) {
                    if timeline && matches!(event, AgentEvent::HelperStarted { .. } | AgentEvent::HelperFinished { .. } | AgentEvent::HelperFailed { .. }) {
                        line.push_str(&format!(" [{running} running]"));
                    }
                    note(&mut st, &line);
                }
            }
            HarnessEvent::Permission { .. } => {
                // The gate asks on the terminal itself.
                end_answer(&mut st);
                end_reasoning(&mut st);
            }
            HarnessEvent::Done { reply } => note(&mut st, &format!("done: {}", reply_stats(&reply))),
            HarnessEvent::Error { message } => {
                end_answer(&mut st);
                end_reasoning(&mut st);
                eprintln!("error: {message}");
            }
            // Version 2 X-ray events: shown by `harness2 xray` (src/xray.rs), not by the plain printer.
            HarnessEvent::Step { .. }
            | HarnessEvent::Token { .. }
            | HarnessEvent::Trace { .. }
            | HarnessEvent::BrainProgress { .. } => {}
        }
    }
}

fn end_answer(st: &mut PrinterState) {
    if st.in_answer {
        if !st.answer_ends_newline {
            println!();
        }
        let _ = std::io::stdout().flush();
        st.in_answer = false;
        st.answer_ends_newline = true;
    }
}

fn end_reasoning(st: &mut PrinterState) {
    if st.in_reasoning {
        if !st.timeline {
            eprintln!(" {:.1} s{}", st.reasoning_started.elapsed().as_secs_f32(), if st.dim { "\x1b[0m" } else { "" });
        }
        st.in_reasoning = false;
    }
}
