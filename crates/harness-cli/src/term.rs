//! Terminal input: stdin lines shared by the chat prompt and permission
//! questions, and the y/n/a permission gate.

use harness_core::agents::tools::Risk;
use harness_core::agents::{PermissionDecision, PermissionGate, PermissionRequest};
use std::io::{BufRead, Write};
use std::sync::{Arc, OnceLock};
use tokio::sync::{mpsc, Mutex};

/// Lines from stdin, read on a background thread started on first use. One
/// reader serves both the chat prompt and permission questions, so neither
/// swallows input meant for the other.
#[derive(Clone, Default)]
pub struct LineInput {
    rx: Arc<OnceLock<Mutex<mpsc::UnboundedReceiver<String>>>>,
}

impl LineInput {
    /// Next line without its line ending; None at end of input.
    pub async fn next_line(&self) -> Option<String> {
        let rx = self.rx.get_or_init(|| {
            let (tx, rx) = mpsc::unbounded_channel();
            std::thread::spawn(move || {
                for line in std::io::stdin().lock().lines() {
                    let Ok(line) = line else { break };
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
            Mutex::new(rx)
        });
        rx.lock().await.recv().await
    }
}

/// Asks on the terminal: y (once), n, a (this tool for the rest of the
/// session; wrap in `SessionGate` to remember it). End of input denies.
pub struct TerminalGate {
    input: LineInput,
    /// One question at a time.
    asking: Mutex<()>,
}

impl TerminalGate {
    pub fn new(input: LineInput) -> TerminalGate {
        TerminalGate { input, asking: Mutex::new(()) }
    }
}

#[async_trait::async_trait]
impl PermissionGate for TerminalGate {
    async fn ask(&self, req: &PermissionRequest) -> PermissionDecision {
        let _one = self.asking.lock().await;
        let risk = match req.risk {
            Risk::ReadOnly => "reads local files",
            Risk::Network => "uses the network",
            Risk::Risky => "changes or sends something",
        };
        loop {
            eprint!("\n{} wants to use {} ({risk}): {}\nAllow? [y]es / [n]o / [a]lways this session: ", req.agent, req.tool, req.summary);
            let _ = std::io::stderr().flush();
            let Some(line) = self.input.next_line().await else {
                eprintln!("\n(no input: denied)");
                return PermissionDecision::Deny;
            };
            match line.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" => return PermissionDecision::Allow,
                "n" | "no" | "" => return PermissionDecision::Deny,
                "a" | "always" => return PermissionDecision::AllowSession,
                other => eprintln!("please answer y, n or a (got {other:?})"),
            }
        }
    }
}
