//! Picker step 1: instant rules over the request text and attachments.
use super::{Attachment, AttachmentKind, Classification, ClassifierSource, UserRequest};
use crate::task::TaskKind;
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// Input (text plus attachments) above this many tokens is a long document.
pub const LONG_INPUT_TOKENS: u32 = 24_000;
/// Context one image takes in the vision encoder (rough, model dependent).
pub const IMAGE_TOKENS: u32 = 1024;
/// A message of at most this many words, with no other signal, is a short chat.
const SHORT_WORDS: usize = 25;
/// A message this short with no task signal is almost always chat. Longer ones
/// without signals can be any task the rules cannot read (other languages, words
/// not listed), so the rules are unsure about them and a router may decide.
const SURE_CHAT_WORDS: usize = 8;
/// A greeting or thanks counts only in a message of at most this many words:
/// "ok, based on the report above, write a summary" is not small talk.
const GREETING_WORDS: usize = 12;
/// Non-image attachments that, with a compare or research ask, make a research task.
const RESEARCH_ATTACHMENTS: usize = 3;

/// Room left for the answer, by task kind.
pub fn answer_room(task: TaskKind) -> u32 {
    match task {
        TaskKind::Chat => 1024,
        TaskKind::Code => 4096,
        TaskKind::Vision => 2048,
        TaskKind::LongDocument => 4096,
        TaskKind::Reasoning => 8192,
        TaskKind::Research => 8192,
    }
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("picker rule regex must compile")
}

static STACK_TRACE: LazyLock<Regex> = LazyLock::new(|| {
    re(r#"(?m)Traceback \(most recent call last\)|^\s*File "[^"]+", line \d+|^\s+at [\w$.<>\[\]]+ ?\(.*:\d+(?::\d+)?\)|^\s+at .+:\d+:\d+\)?$|panicked at|error\[E\d{4}\]|Exception in thread|Segmentation fault|goroutine \d+ \[|^\s*[A-Z]\w*(?:Error|Exception): "#)
});

/// Exception class names such as TypeError or NullPointerException, anywhere in the text.
static ERROR_NAME: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b[A-Z][a-z]+(?:[A-Z][a-z]+)*(?:Error|Exception)\b"));

static FILE_EXT: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b[\w-]+(?:/[\w.-]+)*\.(py|rs|ts|tsx|js|jsx|mjs|go|java|kt|swift|c|cc|cpp|h|hpp|cs|rb|php|scala|sh|bash|zsh|sql|lua|dart|zig|vue|svelte|ipynb|toml|ya?ml)\b")
});

static CODE_SYNTAX: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?m)^\s*(?:def|fn|func|pub fn|async fn)\s+\w+\s*[(<]",
        r"|^\s*function\s*\w*\s*\(",
        r"|^\s*(?:class|struct|enum|interface|impl|trait)\s+\w+[^\n]*[{:(<]",
        r"|^\s*(?:let|const|var|let mut)\s+\w+\s*(?::\s*[\w<>]+\s*)?=",
        r#"|^\s*(?:import\s+[\w.{*]|from\s+[\w.]+\s+import\s|#include\s*[<"]|use\s+\w+::)"#,
        r"|(?:console\.log|System\.out\.println|println!|printf|fmt\.Println)\s*\(",
        r"|\)\s*=>|\)\s*\{\s*$",
        r"|\b(?:SELECT\s+[\w*,. ]+\s+FROM|INSERT\s+INTO|DELETE\s+FROM|CREATE\s+TABLE|UPDATE\s+\w+\s+SET)\b",
        r"|</?(?:div|span|html|body|script|template)\b",
    ))
});

/// Words that lean toward code. Ones with everyday meanings (a function of the
/// liver, bugs on plants, compiling a list, a pip in forex, yarn for knitting)
/// count only in programming phrases.
static WEAK_CODE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b((?:write|writing|define|defining|call|calling|this|my|recursive|helper|lambda|async|arrow) (?:an? |the )?functions?|functions? (?:that|which|returns?|called|named)|(?:fix|fixing|find|finding|found|this|that) (?:a |the )?bugs?|bugs? in (?:my|the|this) (?:code|function|script|program|app)|buggy|compil(?:e|es|ed|ing|ation) (?:errors?|fails?|failed|time|warnings?)|(?:won'?t|will not|doesn'?t|does not|cannot|can'?t|fails? to|failed to) compile|compilers?|regex(?:es)?|regular expressions?|sql|debug(?:ging)?|refactor(?:ing)?|api|endpoints?|programming|syntax|unit tests?|git|github|repo(?:sitory)?|json|html|css|javascript|typescript|python|segfault|null pointer|localstorage|sessionstorage|jwts?|cron(?:tab)?|cron (?:jobs?|expressions?)|(?:bash|shell|unix|terminal|command[- ]line) (?:one[- ]?liners?|scripts?|commands?)|(?:my|this|the|write|source|some|following)\s+code|fix (?:this|my) (?:error|crash|exception)s?|cannot find module|module not found|command not found|npm|pip3? install|yarn (?:add|install|run|build|dev|start)|node\.?js|docker|div|flexbox|reactjs|react\.js|react (?:apps?|components?|hooks?|native))\b")
});

static RESEARCH: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(research|survey|lit(?:erature)? reviews?|find sources|cite sources|with sources|with citations|compare these|compare the following|compare them|deep dive|investigate|look into|state of the art|market analysis|competitive analysis|pros and cons|trade-?offs between|(?:using|based on|from|reading) (?:online |user |customer |expert )?reviews|search (?:the web|online))\b")
});

/// A compare ask. Ranking several things, or going through them one by one, is one too.
static COMPARE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(compar(?:e|es|ing|ison)|pros and cons|differences?|versus|vs\.?|which (?:is|one is) (?:best|better)|summari[sz]e (?:each|all|them)|rank(?:s|ed|ing)?|one by one)\b")
});

/// "X, Y and Z" or "X vs Y vs Z": three or more options.
static LIST3: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)[\w.+#-]+(?: [\w.+#-]+)?, *[\w.+#-]+(?: [\w.+#-]+)?,? +(?:and|or|vs\.?|versus) +[\w.+#-]+|\b(?:vs\.?|versus)\b.+\b(?:vs\.?|versus)\b")
});

static MATH_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(prove|proof|theorem|lemma|derivative|integral|integrate|differentiate|equations?|solve for|calculate|probability|algebra|geometry|calculus|arithmetic|maths?|mathematical|factorial|prime numbers?|matrix|eigen\w*|logarithm|combinatorics|permutations?|how many (?:different |possible )?(?:ways|combinations|arrangements))\b")
});

static MATH_EXPR: LazyLock<Regex> = LazyLock::new(|| {
    re(r"\d+\s*[+*^×÷]\s*\d+|\b\d*[a-z]\s*[-+*/]\s*\d+\s*=\s*-?\d|\b[a-z]\s*\^\s*\d|\b[fgh]\([a-z]\)|[∫∑√≤≥]|\bsqrt\(")
});

static PLANNING: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(step[- ]by[- ]step|make a plan|plan (?:out|for|my|a|an|the|our)|planning|schedule|itinerary|roadmap|strategy|think (?:it |this )?through|reason through|figure out how|work out (?:how|whether|the)|logic puzzle|riddle|puzzle)\b")
});

static GREETING: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^\s*(hi|hello|hey|hiya|yo|howdy|greetings|good (?:morning|afternoon|evening|night)|thanks|thank you|thx|cheers|bye|goodbye|see you|how are you|what'?s up|hola|bonjour|ciao|hallo|salut|ok|okay|cool|nice|great)\b")
});

static URL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bhttps?://\S+|\bwww\.\S+\.\w+"));

static FILE_PATH: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?:^|[\s"'(`])(?:~|\.{1,2})?/(?:[\w.-]+/)+[\w.-]*|\b[A-Za-z]:\\[\w\\. -]+"#));

fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3000}'..='\u{303F}'   // CJK punctuation
        | '\u{3040}'..='\u{30FF}' // Hiragana, Katakana
        | '\u{3400}'..='\u{4DBF}' // CJK extension A
        | '\u{4E00}'..='\u{9FFF}' // CJK unified ideographs
        | '\u{AC00}'..='\u{D7AF}' // Hangul syllables
        | '\u{F900}'..='\u{FAFF}' // CJK compatibility ideographs
        | '\u{FF00}'..='\u{FFEF}' // full-width forms
        | '\u{20000}'..='\u{2FA1F}')
}

/// Share of non-space characters that are code punctuation. Parentheses, `=`,
/// `*` and `^` are left out: math uses them just as much.
fn code_density(text: &str) -> (f32, usize) {
    let mut symbols = 0usize;
    let mut solid = 0usize;
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        solid += 1;
        if matches!(c, '{' | '}' | '[' | ']' | '<' | '>' | ';' | '&' | '|' | '\\' | '$' | '#' | '@' | '~' | '_') {
            symbols += 1;
        }
    }
    if solid == 0 { (0.0, 0) } else { (symbols as f32 / solid as f32, solid) }
}

/// Dense code punctuation over a non-trivial stretch of text.
fn looks_code_dense(text: &str) -> bool {
    let (density, solid) = code_density(text);
    solid >= 30 && density >= 0.07
}

/// "X, Y and Z" style lists of three or more options. A list that starts right
/// after "for" is who or what the options are for, not a third option: in
/// "which is better for a beginner, a Kindle or a Kobo" there are two.
fn has_three_options(text: &str) -> bool {
    LIST3.find_iter(text).any(|m| {
        let before = text[..m.start()].split_whitespace().next_back().unwrap_or("");
        !before.eq_ignore_ascii_case("for")
    })
}

/// Rough token estimate for text (about 4 characters per token for English, denser for code/CJK).
pub fn estimate_tokens(text: &str) -> u32 {
    let (mut cjk, mut other) = (0u64, 0u64);
    for c in text.chars() {
        if is_cjk(c) {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    let per_token = if text.contains("```") || looks_code_dense(text) { 3 } else { 4 };
    (cjk + other.div_ceil(per_token)).min(u32::MAX as u64) as u32
}

/// Tokens an attachment adds to the prompt. Without extracted text, file size
/// stands in (PDFs carry much more than their text, so they count less per byte).
fn attachment_tokens(a: &Attachment) -> u64 {
    match a.kind {
        AttachmentKind::Image => IMAGE_TOKENS as u64,
        AttachmentKind::Text => a.text_chars.unwrap_or(a.bytes).div_ceil(4),
        AttachmentKind::Code => a.text_chars.unwrap_or(a.bytes).div_ceil(3),
        AttachmentKind::Pdf => a.text_chars.unwrap_or(a.bytes / 8).div_ceil(4),
        AttachmentKind::Other => a.text_chars.unwrap_or(0).div_ceil(4),
    }
}

/// "31200" -> "31,200".
pub(crate) fn fmt_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Distinct matches of `re` in `text`, lowercased, in first-seen order.
fn distinct_matches(re: &Regex, text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for m in re.find_iter(text) {
        let word = m.as_str().trim().to_lowercase();
        if seen.insert(word.clone()) {
            out.push(word);
        }
    }
    out
}

/// Confidence that grows with the number of independent hits, capped at `max`.
fn graded(hits: usize, base: f32, step: f32, max: f32) -> f32 {
    (base + step * hits.saturating_sub(1) as f32).min(max)
}

/// Version 2: the user's own rules run before the built-in ones. When an
/// enabled rule's word or phrase appears in the message, the rule decides the
/// task (confidence 1, recorded first in the signals as "your rule: ...");
/// everything else (images, context needed, tools) still comes from the
/// built-in rules. Without a match this is `classify_rules`.
pub fn classify_with_user_rules(req: &UserRequest, controls: Option<&crate::controls::Controls>) -> Classification {
    let mut cls = classify_rules(req);
    let Some((rule, word)) = controls.and_then(|c| c.matching_rule_word(&req.text)) else {
        return cls;
    };
    if rule.treat_as != cls.task {
        let input = cls.context_tokens_needed.saturating_sub(answer_room(cls.task));
        cls.context_tokens_needed = input.saturating_add(answer_room(rule.treat_as));
    }
    cls.task = rule.treat_as;
    cls.confidence = 1.0;
    cls.source = ClassifierSource::Rules;
    let research = rule.treat_as == TaskKind::Research;
    cls.splittable = research && rule.splittable;
    cls.needs_tools |= research;
    let what = if rule.note.trim().is_empty() {
        format!("the message mentions '{word}'")
    } else {
        format!("\"{}\" (the message mentions '{word}')", rule.note.trim())
    };
    cls.signals.insert(0, format!("your rule: {what}"));
    cls
}

/// Classify by rules: image -> Vision, code signals -> Code, long input ->
/// LongDocument, multi-part research asks -> Research, math/planning -> Reasoning,
/// otherwise Chat. Confidence reflects how clear the signals are.
pub fn classify_rules(req: &UserRequest) -> Classification {
    let text = req.text.as_str();
    let mut signals: Vec<String> = Vec::new();

    // Inputs.
    let images = req.attachments.iter().filter(|a| a.kind == AttachmentKind::Image).count();
    let docs: Vec<&Attachment> = req.attachments.iter().filter(|a| a.kind != AttachmentKind::Image).collect();
    let text_tokens = estimate_tokens(text) as u64;
    let doc_tokens: u64 = docs.iter().map(|a| attachment_tokens(a)).sum();
    let image_tokens = images as u64 * IMAGE_TOKENS as u64;
    let long_input = text_tokens + doc_tokens > LONG_INPUT_TOKENS as u64;
    // Earlier turns stay in context too: a short follow-up on a long paste.
    let history = req.history_tokens as u64;
    let long_history = !long_input && text_tokens + doc_tokens + history > LONG_INPUT_TOKENS as u64;

    // Vision.
    if images == 1 {
        signals.push("image attached".into());
    } else if images > 1 {
        signals.push(format!("{images} images attached"));
    }

    // Strong code signals.
    let mut strong_code = false;
    if text.contains("```") {
        signals.push("code fence".into());
        strong_code = true;
    }
    if STACK_TRACE.is_match(text) {
        signals.push("stack trace".into());
        strong_code = true;
    }
    if let Some(m) = ERROR_NAME.find(text) {
        signals.push(format!("error name {}", m.as_str()));
        strong_code = true;
    }
    if let Some(c) = FILE_EXT.captures(text) {
        signals.push(format!("file name ending in .{}", c[1].to_lowercase()));
        strong_code = true;
    }
    if docs.iter().any(|a| a.kind == AttachmentKind::Code) {
        signals.push("code file attached".into());
        strong_code = true;
    }
    if !strong_code && (CODE_SYNTAX.is_match(text) || looks_code_dense(text)) {
        signals.push("code-like syntax".into());
        strong_code = true;
    }

    // Long input.
    if long_input {
        signals.push(format!("long input: about {} tokens", fmt_thousands(text_tokens + doc_tokens)));
    }
    if long_history {
        signals.push(format!("long conversation: about {} tokens", fmt_thousands(text_tokens + doc_tokens + history)));
    }

    // Research.
    let research_words = distinct_matches(&RESEARCH, text);
    let compare_ask = COMPARE.is_match(text) || !research_words.is_empty();
    let many_docs = docs.len() >= RESEARCH_ATTACHMENTS && compare_ask;
    let many_options = has_three_options(text) && compare_ask;
    let mut research_hits = research_words.len();
    if !research_words.is_empty() {
        signals.push(format!("research ask: {}", research_words.join(", ")));
    }
    if many_options {
        research_hits += 1;
        signals.push("asks about 3 or more options".into());
    }
    if many_docs {
        research_hits += 2;
        signals.push(format!("{} attachments to compare", docs.len()));
    }

    // Reasoning.
    let math_words = distinct_matches(&MATH_WORDS, text);
    let math_expr = MATH_EXPR.is_match(text);
    let planning = distinct_matches(&PLANNING, text);
    let reasoning_hits = math_words.len() + usize::from(math_expr) + planning.len();
    if !math_words.is_empty() {
        signals.push(format!("math: {}", math_words.join(", ")));
    }
    if math_expr {
        signals.push("math expression".into());
    }
    if !planning.is_empty() {
        signals.push(format!("planning: {}", planning.join(", ")));
    }

    // Weak code words.
    let code_words = distinct_matches(&WEAK_CODE, text);
    if !strong_code && !code_words.is_empty() {
        signals.push(format!("code words: {}", code_words.join(", ")));
    }

    // Short chat.
    let words = text.split_whitespace().count();
    let greeting = words <= GREETING_WORDS && GREETING.is_match(text);

    // Tools.
    let url = URL.is_match(text);
    let path = FILE_PATH.is_match(text);
    if url {
        signals.push("mentions a URL".into());
    }
    if path {
        signals.push("mentions a file path".into());
    }

    // Decide, strongest evidence first.
    let (task, confidence) = if images > 0 {
        (TaskKind::Vision, 0.97)
    } else if many_docs {
        (TaskKind::Research, 0.85)
    } else if long_input {
        (TaskKind::LongDocument, 0.9)
    } else if strong_code {
        (TaskKind::Code, 0.9)
    } else if research_hits > 0 {
        (TaskKind::Research, graded(research_hits, 0.6, 0.12, 0.85))
    } else if reasoning_hits > code_words.len() {
        (TaskKind::Reasoning, graded(reasoning_hits, 0.6, 0.1, 0.8))
    } else if !code_words.is_empty() {
        (TaskKind::Code, graded(code_words.len(), 0.65, 0.05, 0.75))
    } else if long_history {
        (TaskKind::LongDocument, 0.7)
    } else if greeting {
        signals.push("greeting".into());
        (TaskKind::Chat, 0.9)
    } else if words <= SURE_CHAT_WORDS {
        signals.push("short message".into());
        (TaskKind::Chat, 0.9)
    } else if words <= SHORT_WORDS {
        signals.push("short message, no task signals".into());
        (TaskKind::Chat, 0.55)
    } else {
        signals.push("no clear task signals".into());
        (TaskKind::Chat, 0.5)
    };

    let research = task == TaskKind::Research;
    let input = text_tokens + doc_tokens + image_tokens;
    let needed = req.history_tokens as u64 + input + answer_room(task) as u64;

    Classification {
        task,
        confidence,
        source: ClassifierSource::Rules,
        needs_vision: images > 0,
        needs_tools: research || url || path,
        context_tokens_needed: needed.min(u32::MAX as u64) as u32,
        splittable: research,
        signals,
    }
}
