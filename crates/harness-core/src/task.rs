use serde::{Deserialize, Serialize};

/// What kind of work a request is. The picker scores models per task kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// Short conversational message; the fastest good model wins.
    Chat,
    /// Writing, fixing or explaining code.
    Code,
    /// An image is attached; needs a vision-capable model.
    Vision,
    /// A long file or paste; needs a model (and context setting) with long memory.
    LongDocument,
    /// Multi-step reasoning, math, planning; may enable the model's thinking mode.
    Reasoning,
    /// Big task that splits into independent parts (research, comparing many files);
    /// candidate for a lead agent plus helpers.
    Research,
}

impl TaskKind {
    pub const ALL: [TaskKind; 6] = [
        TaskKind::Chat,
        TaskKind::Code,
        TaskKind::Vision,
        TaskKind::LongDocument,
        TaskKind::Reasoning,
        TaskKind::Research,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            TaskKind::Chat => "chat",
            TaskKind::Code => "code",
            TaskKind::Vision => "vision",
            TaskKind::LongDocument => "long_document",
            TaskKind::Reasoning => "reasoning",
            TaskKind::Research => "research",
        }
    }

    pub fn parse(s: &str) -> Option<TaskKind> {
        TaskKind::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

impl std::fmt::Display for TaskKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
