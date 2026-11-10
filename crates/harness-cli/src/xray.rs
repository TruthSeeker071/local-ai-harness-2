//! `harness2 xray`: answer one message and show what happened under the hood,
//! in plain words: each step as it happens, then the X-ray of the answer (how
//! it decided, what the model was told, its thinking, and how sure it was of
//! each word).

use crate::commands::{build_request, cancel_on_ctrl_c, open, respond_with_sink};
use crate::output::{ctx, Printer, Style, Table};
use crate::{Cli, XrayArgs};
use harness_core::agents::permission::SessionGate;
use harness_core::agents::PermissionGate;
use harness_core::harness::{EventSink, HarnessEvent};
use harness_core::trace::{StepKind, Trace};
use std::process::ExitCode;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

use crate::term::{LineInput, TerminalGate};

/// Words shown in the word-by-word table.
const WORDS_SHOWN: usize = 20;

pub async fn xray(cli: &Cli, args: &XrayArgs) -> anyhow::Result<ExitCode> {
    let h = open(cli, &args.roots).await?;
    let mut req = build_request(&args.text, &args.files, &[])?;
    req.allow_download = args.yes;
    req.force_solo = args.solo;
    req.assistant_id = args.assistant.clone();
    let printer = Printer::new(if cli.json { Style::Json } else { Style::Answer });
    let sink = live_sink(&printer, cli.json);
    let gate: Arc<dyn PermissionGate> = Arc::new(SessionGate::new(TerminalGate::new(LineInput::default())));
    let cancel = CancellationToken::new();
    let watcher = cancel_on_ctrl_c(cancel.clone());
    let result = respond_with_sink(&h, req, gate, &printer, sink, cancel).await;
    watcher.abort();
    h.shutdown().await;
    let reply = match result {
        Ok(r) => r,
        Err(code) => return Ok(code),
    };
    if !cli.json {
        match reply.trace.as_deref() {
            Some(t) => print_trace(t),
            None => println!("(no X-ray was recorded for this answer)"),
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Steps as they happen (stdout), everything else through the usual printer.
fn live_sink(printer: &Printer, json: bool) -> EventSink {
    let inner = printer.sink();
    let printer = printer.clone();
    Arc::new(move |e| match &e {
        HarnessEvent::Step { step } if !json => {
            printer.finish_answer();
            println!("> {}: {}", step.title, step.summary);
        }
        // Shown in the final X-ray instead of interleaved with the answer.
        HarnessEvent::Token { .. } | HarnessEvent::Trace { .. } if !json => {}
        _ => inner(e),
    })
}

fn pct(p: f32) -> String {
    format!("{:.0}%", (p * 100.0).clamp(0.0, 100.0))
}

fn short(s: &str, max: usize) -> String {
    let one_line = s.replace('\n', " ");
    if one_line.chars().count() <= max {
        one_line
    } else {
        format!("{}...", one_line.chars().take(max.saturating_sub(3)).collect::<String>())
    }
}

/// The word as typed, with spaces and line breaks visible.
fn word(text: &str) -> String {
    format!("{text:?}")
}

pub fn print_trace(t: &Trace) {
    println!();
    println!("X-RAY OF THIS ANSWER");

    println!();
    println!("1. How it decided");
    for s in t.steps.iter().filter(|s| matches!(s.kind, StepKind::Machine | StepKind::Task | StepKind::Choose | StepKind::Memory | StepKind::Team)) {
        println!("   {}: {}", s.title, s.summary);
    }
    if !t.scoreboard.rows.is_empty() {
        println!();
        println!("   Scoreboard (every model considered; the score multiplies the factors, 1.00 is best):");
        let keys = ["quality", "fit", "speed", "feedback", "installed", "conditions", "headroom"];
        let first = &t.scoreboard.rows[0];
        let mut headers = vec!["   model".to_string(), "score>".to_string()];
        for k in keys {
            let label = first.factors.iter().find(|f| f.key == k).map_or(k.to_string(), |f| f.label.clone());
            headers.push(format!("{label}>"));
        }
        headers.push("note".to_string());
        let refs: Vec<&str> = headers.iter().map(String::as_str).collect();
        let mut table = Table::new(&refs);
        for r in &t.scoreboard.rows {
            let mut cells = vec![
                format!("   {}{}", if r.chosen { "* " } else { "  " }, r.name),
                if r.rejected.is_some() && !r.chosen { "-".to_string() } else { format!("{:.2}", r.total) },
            ];
            for k in keys {
                cells.push(r.factors.iter().find(|f| f.key == k).map_or(String::new(), |f| format!("{:.2}", f.value)));
            }
            cells.push(if r.chosen { "chosen".to_string() } else { r.rejected.clone().map(|w| short(&w, 60)).unwrap_or_default() });
            table.row(cells);
        }
        println!("{}", table.render());
        let weights: Vec<String> = first
            .factors
            .iter()
            // Defaults: 1 for every factor, except "Room for other apps" (0, off).
            .filter(|f| (f.weight - if f.key == "headroom" { 0.0 } else { 1.0 }).abs() > 1e-6)
            .map(|f| format!("{} counts x{:.1}", f.label, f.weight))
            .collect();
        if !weights.is_empty() {
            println!("   Your priorities: {}.", weights.join(", "));
        }
        let ignored: Vec<&str> = first.factors.iter().filter(|f| f.weight.abs() < 1e-6).map(|f| f.label.as_str()).collect();
        if !ignored.is_empty() {
            println!("   Not counted in the score (priority 0): {}.", ignored.join(", "));
        }
        for n in &t.scoreboard.notes {
            println!("   Note: {n}");
        }
    }

    println!();
    println!("2. What it was told");
    if let Some(a) = &t.assistant {
        println!("   Assistant: {a}");
    }
    let mut table = Table::new(&["   part", "tokens>", "sent", "text or note"]);
    for p in &t.prompt.parts {
        let note = if p.note.is_empty() { short(&p.text, 60) } else { short(&p.note, 60) };
        table.row(vec![
            format!("   {}", p.label),
            p.tokens.to_string(),
            if p.included { "yes".to_string() } else { "left out".to_string() },
            note,
        ]);
    }
    println!("{}", table.render());
    let share = if t.prompt.context_tokens > 0 { t.prompt.used_tokens as f32 / t.prompt.context_tokens as f32 } else { 0.0 };
    println!(
        "   Total: {} tokens, {} of the model's {}-token working memory (counts {}).",
        t.prompt.used_tokens,
        if share > 0.0 && share < 0.005 { "under 1%".to_string() } else { pct(share) },
        ctx(t.prompt.context_tokens),
        if t.prompt.exact_tokens { "from the model's own tokenizer" } else { "estimated" }
    );
    if let Some(r) = &t.prompt.rendered {
        println!("   The exact text the engine read is {} characters long (shown with --json).", r.chars().count());
    }

    println!();
    println!("3. Its thinking");
    match &t.thinking {
        Some(th) => println!("   {}", short(th, 400)),
        None => println!("   Thinking was off for this answer."),
    }

    println!();
    println!("4. Word by word (how sure it was of each token, and what it almost wrote)");
    match &t.tokens {
        Some(x) if !x.tokens.is_empty() => {
            let mut table = Table::new(&["   #>", "token", "sure>", "almost chose"]);
            for (i, tok) in x.tokens.iter().take(WORDS_SHOWN).enumerate() {
                let alts: Vec<String> = tok
                    .alternatives
                    .iter()
                    .filter(|a| a.text != tok.text)
                    .take(3)
                    .map(|a| format!("{} {}", word(&a.text), pct(a.prob)))
                    .collect();
                table.row(vec![format!("   {}", i + 1), word(&tok.text), pct(tok.prob), alts.join(", ")]);
            }
            println!("{}", table.render());
            if x.tokens.len() > WORDS_SHOWN {
                println!("   ({} more tokens; all of them are in --json)", x.tokens.len() - WORDS_SHOWN);
            }
        }
        _ => println!("   Not recorded (the word-by-word X-ray is off in Controls, or agents wrote the answer)."),
    }

    println!();
    println!("5. Engine and answer");
    for s in t.steps.iter().filter(|s| matches!(s.kind, StepKind::Prompt | StepKind::Engine | StepKind::Generate | StepKind::Learn)) {
        println!("   {}: {}", s.title, s.summary);
    }
    let e = &t.engine;
    println!("   Model file: {} ({}), working memory {} tokens.", e.model_file, e.quant, e.context_tokens);
    println!("   Total time: {:.1} s.", t.total_secs);
}
