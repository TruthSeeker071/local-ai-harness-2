//! Picker evaluation (phase 4): how well the rules alone, and the rules plus a
//! router model, sort a labeled set of real requests, and whether a different
//! classification changes the model the picker chooses. `harness eval` runs it.
//!
//! The set is `tests/eval/requests.jsonl`: one request per line with its gold
//! task and splittable flag. Two people labeled it; `agreed` marks the lines
//! they agreed on, and only those count for the headline numbers. The split is
//! fixed: dev is every id whose number is divisible by 3 (tune prompts, rules
//! and thresholds there), test is the rest (report it once).
//!
//! Each method runs the router at most once per request and records its answer
//! and latency, so every threshold can be scored from one run: at threshold `t`
//! a request uses the router's answer when the rules' confidence is below `t`
//! (as `picker::classify` does), and the rules result otherwise.

use crate::catalog::Catalog;
use crate::engine::{EngineManager, EngineRole, EngineSpec};
use crate::hardware::{self, HardwareSnapshot};
use crate::picker::rules::answer_room;
use crate::picker::{self, classify_rules, Attachment, Classification, PickContext, RouterModel, UserRequest};
use crate::store::ModelStore;
use crate::task::TaskKind;
use anyhow::{anyhow, bail, Context};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Profiles the pick agreement is measured on by default.
pub const DEFAULT_PROFILES: [&str; 2] = ["mac-16gb", "mac-32gb"];
/// A threshold above every confidence: the router answers every request.
pub const ALWAYS: f32 = 2.0;
/// Router time a default setting may add to an average request (docs/EVAL.md).
pub const LATENCY_BUDGET_MS: f64 = 1000.0;
/// Context of the main engine when `harness eval` loads a model as the router.
pub const EVAL_ROUTER_CONTEXT: u32 = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    /// Ids whose number is divisible by 3: tune here.
    Dev,
    /// Every other id: report once.
    Test,
    All,
}

impl Split {
    pub fn contains(self, id_number: u32) -> bool {
        match self {
            Split::Dev => id_number.is_multiple_of(3),
            Split::Test => !id_number.is_multiple_of(3),
            Split::All => true,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Split::Dev => "dev",
            Split::Test => "test",
            Split::All => "all",
        }
    }
}

/// One labeled request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalItem {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub history_tokens: u32,
    pub gold_task: TaskKind,
    pub gold_splittable: bool,
    /// Both labelers gave the same task and splittable flag.
    pub agreed: bool,
}

impl EvalItem {
    /// The number in the id ("r042" -> 42).
    pub fn number(&self) -> Option<u32> {
        self.id.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().ok()
    }

    pub fn in_split(&self, split: Split) -> bool {
        self.number().is_some_and(|n| split.contains(n))
    }

    pub fn request(&self) -> UserRequest {
        UserRequest { text: self.text.clone(), attachments: self.attachments.clone(), history_tokens: self.history_tokens }
    }
}

/// The set in this repository.
pub fn default_set_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("eval").join("requests.jsonl")
}

/// Read a JSON Lines eval set. Every id needs a number and must be unique.
pub fn load(path: &Path) -> anyhow::Result<Vec<EvalItem>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let item: EvalItem =
            serde_json::from_str(line).with_context(|| format!("{} line {}", path.display(), i + 1))?;
        if item.number().is_none() {
            bail!("{} line {}: id {:?} has no number", path.display(), i + 1, item.id);
        }
        if !seen.insert(item.id.clone()) {
            bail!("{} line {}: id {} appears twice", path.display(), i + 1, item.id);
        }
        items.push(item);
    }
    Ok(items)
}

/// The gold classification: the rules' reading of the inputs (vision, context)
/// with the gold task and splittable flag, and the context recomputed for that task.
pub fn gold_classification(item: &EvalItem, rules: &Classification) -> Classification {
    let input = rules.context_tokens_needed.saturating_sub(answer_room(rules.task));
    Classification {
        task: item.gold_task,
        confidence: 1.0,
        splittable: item.gold_splittable,
        context_tokens_needed: input.saturating_add(answer_room(item.gold_task)),
        ..rules.clone()
    }
}

/// One router call.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RouterCall {
    pub ms: f64,
    /// The router's classification, or why it failed (the rules result is used then).
    pub result: Result<Classification, String>,
}

/// What the rules and the router said about one request.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outcome {
    pub id: String,
    pub rules: Classification,
    /// None when the router was not asked.
    pub router: Option<RouterCall>,
}

impl Outcome {
    /// The classification `picker::classify` gives at `threshold`, and the router
    /// call it made (None when the rules were sure enough).
    pub fn at(&self, threshold: f32) -> (&Classification, Option<&RouterCall>) {
        if self.rules.confidence >= threshold {
            return (&self.rules, None);
        }
        match &self.router {
            Some(call) => match &call.result {
                Ok(c) => (c, Some(call)),
                Err(_) => (&self.rules, Some(call)),
            },
            None => (&self.rules, None),
        }
    }
}

/// Classify every item with the rules, and with `router` when the rules'
/// confidence is below `call_below` (`ALWAYS`: every item). One call at a time,
/// so latencies do not overlap. `progress(done, total)` runs after each item.
pub async fn classify_all(
    items: &[&EvalItem],
    router: Option<&dyn RouterModel>,
    call_below: f32,
    mut progress: impl FnMut(usize, usize),
) -> Vec<Outcome> {
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let req = item.request();
        let rules = classify_rules(&req);
        let router = match router {
            Some(r) if rules.confidence < call_below => {
                let started = Instant::now();
                let result = r.classify(&req, &rules).await.map_err(|e| format!("{e:#}"));
                Some(RouterCall { ms: started.elapsed().as_secs_f64() * 1000.0, result })
            }
            _ => None,
        };
        out.push(Outcome { id: item.id.clone(), rules, router });
        progress(i + 1, items.len());
    }
    out
}

/// Picks models on simulated profiles (plugged in, nominal thermal, downloads
/// allowed, curated models only, no feedback), as phase 1 acceptance does.
pub struct PickJudge {
    catalog: Catalog,
    profiles: Vec<(String, HardwareSnapshot)>,
}

impl PickJudge {
    pub fn new(catalog: Catalog, profiles: &[String]) -> anyhow::Result<PickJudge> {
        let profiles = profiles
            .iter()
            .map(|p| {
                hardware::simulate(p)
                    .map(|hw| (p.clone(), hw))
                    .ok_or_else(|| anyhow!("unknown hardware profile {p:?}; known: {}", hardware::profile_names().join(", ")))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(PickJudge { catalog, profiles })
    }

    pub fn profiles(&self) -> Vec<String> {
        self.profiles.iter().map(|(p, _)| p.clone()).collect()
    }

    /// The model picked for `cls` on each profile, or the pick error.
    pub fn picks(&self, cls: &Classification) -> Vec<Result<String, String>> {
        let installed = HashSet::new();
        self.profiles
            .iter()
            .map(|(_, hw)| {
                let ctx = PickContext {
                    hardware: hw,
                    catalog: &self.catalog,
                    installed: &installed,
                    feedback: None,
                    speeds: None,
                    allow_download: true,
                    curated_only: true,
                    controls: None,
                };
                picker::pick(cls, &ctx).map(|p| p.model_id).map_err(|e| e.to_string())
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProfileAgreement {
    pub profile: String,
    /// Share of requests where the model picked from the predicted
    /// classification is the one picked from the gold classification.
    pub agreement: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Metrics {
    pub items: usize,
    pub task_accuracy: f64,
    /// Mean F1 over the task kinds present in the gold labels or the predictions.
    pub macro_f1: f64,
    pub splittable_accuracy: f64,
    pub pick_agreement: Vec<ProfileAgreement>,
    /// Mean of `pick_agreement` over the profiles.
    pub mean_pick_agreement: f64,
    pub router_calls: usize,
    pub router_call_rate: f64,
    /// Calls that failed or timed out (the rules result was used).
    pub router_errors: usize,
    /// Mean latency of the router calls, failed ones included.
    pub mean_router_ms: Option<f64>,
}

impl Metrics {
    /// Router time added to an average request: call rate times mean call latency.
    pub fn added_ms_per_request(&self) -> f64 {
        self.router_call_rate * self.mean_router_ms.unwrap_or(0.0)
    }
}

/// Outcomes of one method on a set of items, with the gold picks.
pub struct Scored<'a> {
    pub items: Vec<&'a EvalItem>,
    pub outcomes: Vec<Outcome>,
    gold_picks: Vec<Vec<Result<String, String>>>,
}

impl<'a> Scored<'a> {
    pub fn new(items: Vec<&'a EvalItem>, outcomes: Vec<Outcome>, judge: &PickJudge) -> Scored<'a> {
        assert_eq!(items.len(), outcomes.len(), "one outcome per item");
        let gold_picks =
            items.iter().zip(&outcomes).map(|(item, o)| judge.picks(&gold_classification(item, &o.rules))).collect();
        Scored { items, outcomes, gold_picks }
    }

    /// Metrics at `threshold`, over the agreed lines only or over all lines.
    pub fn metrics(&self, threshold: f32, agreed_only: bool, judge: &PickJudge) -> Metrics {
        let profiles = judge.profiles();
        let mut n = 0usize;
        let mut task_ok = 0usize;
        let mut split_ok = 0usize;
        let mut pick_ok = vec![0usize; profiles.len()];
        let mut calls = 0usize;
        let mut errors = 0usize;
        let mut ms = 0.0f64;
        let mut pairs: Vec<(TaskKind, TaskKind)> = Vec::new();
        for ((item, o), gold_picks) in self.items.iter().zip(&self.outcomes).zip(&self.gold_picks) {
            if agreed_only && !item.agreed {
                continue;
            }
            n += 1;
            let (cls, call) = o.at(threshold);
            task_ok += usize::from(cls.task == item.gold_task);
            split_ok += usize::from(cls.splittable == item.gold_splittable);
            pairs.push((item.gold_task, cls.task));
            for (ok, (got, want)) in pick_ok.iter_mut().zip(judge.picks(cls).iter().zip(gold_picks)) {
                *ok += usize::from(got == want);
            }
            if let Some(call) = call {
                calls += 1;
                ms += call.ms;
                errors += usize::from(call.result.is_err());
            }
        }
        let share = |k: usize| if n == 0 { 0.0 } else { k as f64 / n as f64 };
        let pick_agreement: Vec<ProfileAgreement> = profiles
            .into_iter()
            .zip(&pick_ok)
            .map(|(profile, &ok)| ProfileAgreement { profile, agreement: share(ok) })
            .collect();
        let mean_pick_agreement = if pick_agreement.is_empty() {
            0.0
        } else {
            pick_agreement.iter().map(|p| p.agreement).sum::<f64>() / pick_agreement.len() as f64
        };
        Metrics {
            items: n,
            task_accuracy: share(task_ok),
            macro_f1: macro_f1(&pairs),
            splittable_accuracy: share(split_ok),
            pick_agreement,
            mean_pick_agreement,
            router_calls: calls,
            router_call_rate: share(calls),
            router_errors: errors,
            mean_router_ms: if calls == 0 { None } else { Some(ms / calls as f64) },
        }
    }

    /// Thresholds worth trying: never (0), between each pair of neighboring rule
    /// confidences, and always (`ALWAYS`). Each changes which requests reach the router.
    pub fn candidate_thresholds(&self) -> Vec<f32> {
        let confidences: BTreeSet<u32> =
            self.outcomes.iter().map(|o| (o.rules.confidence * 1000.0).round() as u32).collect();
        let confidences: Vec<f32> = confidences.into_iter().map(|c| c as f32 / 1000.0).collect();
        let mut out = vec![0.0];
        for pair in confidences.windows(2) {
            out.push(((pair[0] + pair[1]) / 2.0 * 1000.0).round() / 1000.0);
        }
        out.push(ALWAYS);
        out
    }

    /// The best threshold on these outcomes (agreed lines): highest mean pick
    /// agreement, then highest task accuracy, then fewest router calls. With
    /// `max_added_ms`, only thresholds whose added latency per request stays
    /// within it compete (0, rules only, always does).
    pub fn tune(&self, judge: &PickJudge, max_added_ms: Option<f64>) -> (f32, Metrics) {
        let mut best: Option<(f32, Metrics)> = None;
        for t in self.candidate_thresholds() {
            let m = self.metrics(t, true, judge);
            if t > 0.0 && max_added_ms.is_some_and(|max| m.added_ms_per_request() > max) {
                continue;
            }
            let better = match &best {
                None => true,
                Some((_, b)) => {
                    (m.mean_pick_agreement, m.task_accuracy, std::cmp::Reverse(m.router_calls))
                        .partial_cmp(&(b.mean_pick_agreement, b.task_accuracy, std::cmp::Reverse(b.router_calls)))
                        == Some(std::cmp::Ordering::Greater)
                }
            };
            if better {
                best = Some((t, m));
            }
        }
        best.expect("there is always at least one candidate threshold")
    }

    /// Items (agreed or not) whose task or splittable flag is wrong at
    /// `threshold`, or whose pick differs from the gold pick on some profile.
    pub fn mistakes(&self, threshold: f32, judge: &PickJudge) -> Vec<Mistake<'_>> {
        let profiles = judge.profiles();
        self.items
            .iter()
            .zip(&self.outcomes)
            .zip(&self.gold_picks)
            .filter_map(|((item, o), gold_picks)| {
                let (cls, _) = o.at(threshold);
                let picks: Vec<PickMiss> = profiles
                    .iter()
                    .zip(judge.picks(cls).into_iter().zip(gold_picks))
                    .filter(|(_, (got, want))| got != *want)
                    .map(|(profile, (got, want))| PickMiss { profile: profile.clone(), got, gold: want.clone() })
                    .collect();
                let wrong = cls.task != item.gold_task || cls.splittable != item.gold_splittable || !picks.is_empty();
                wrong.then_some(Mistake { item, cls, picks })
            })
            .collect()
    }
}

/// A request sorted wrongly, or picked differently from its gold classification.
pub struct Mistake<'a> {
    pub item: &'a EvalItem,
    pub cls: &'a Classification,
    /// Profiles where the pick differs from the gold pick.
    pub picks: Vec<PickMiss>,
}

/// The model picked from the predicted and from the gold classification on one profile.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PickMiss {
    pub profile: String,
    pub got: Result<String, String>,
    pub gold: Result<String, String>,
}

/// Mean F1 over the task kinds that appear as gold or predicted in `pairs` (gold, predicted).
pub fn macro_f1(pairs: &[(TaskKind, TaskKind)]) -> f64 {
    let mut f1s = Vec::new();
    for kind in TaskKind::ALL {
        let tp = pairs.iter().filter(|(g, p)| *g == kind && *p == kind).count() as f64;
        let gold = pairs.iter().filter(|(g, _)| *g == kind).count() as f64;
        let predicted = pairs.iter().filter(|(_, p)| *p == kind).count() as f64;
        if gold == 0.0 && predicted == 0.0 {
            continue;
        }
        let precision = if predicted == 0.0 { 0.0 } else { tp / predicted };
        let recall = if gold == 0.0 { 0.0 } else { tp / gold };
        f1s.push(if precision + recall == 0.0 { 0.0 } else { 2.0 * precision * recall / (precision + recall) });
    }
    if f1s.is_empty() { 0.0 } else { f1s.iter().sum::<f64>() / f1s.len() as f64 }
}

/// Load installed `model_id` in the main engine (one slot, `EVAL_ROUTER_CONTEXT`)
/// so `LoadedModelRouter` can ask it, as it would in the app once a model is loaded.
pub async fn load_router_model(engines: &EngineManager, store: &ModelStore, catalog: &Catalog, model_id: &str) -> anyhow::Result<()> {
    let entry = catalog.get(model_id).ok_or_else(|| anyhow!("{model_id} is not in the catalog"))?;
    let installed = entry
        .files
        .iter()
        .find_map(|f| store.find(entry, &f.quant))
        .ok_or_else(|| anyhow!("{model_id} is not installed (harness pull {model_id})"))?;
    let spec = EngineSpec {
        model_path: installed.path,
        mmproj_path: None,
        ctx_per_slot: EVAL_ROUTER_CONTEXT,
        slots: 1,
        gpu_layers: -1,
        extra_args: Vec::new(),
    };
    engines.ensure(EngineRole::Main, spec).await.with_context(|| format!("loading {model_id}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picker::ClassifierSource;

    fn item(id: &str, text: &str, task: TaskKind, splittable: bool, agreed: bool) -> EvalItem {
        EvalItem {
            id: id.into(),
            text: text.into(),
            attachments: Vec::new(),
            history_tokens: 0,
            gold_task: task,
            gold_splittable: splittable,
            agreed,
        }
    }

    /// Answers a fixed task for every request.
    struct Always(TaskKind);

    #[async_trait::async_trait]
    impl RouterModel for Always {
        fn name(&self) -> &str {
            "always"
        }
        async fn classify(&self, _req: &UserRequest, rules: &Classification) -> anyhow::Result<Classification> {
            Ok(Classification { task: self.0, confidence: 0.9, source: ClassifierSource::RouterModel, ..rules.clone() })
        }
    }

    #[test]
    fn split_is_by_id_number() {
        let a = item("r003", "x", TaskKind::Chat, false, true);
        let b = item("r004", "x", TaskKind::Chat, false, true);
        assert!(a.in_split(Split::Dev) && !a.in_split(Split::Test));
        assert!(b.in_split(Split::Test) && !b.in_split(Split::Dev));
        assert!(a.in_split(Split::All) && b.in_split(Split::All));
        assert_eq!(item("x", "x", TaskKind::Chat, false, true).number(), None);
    }

    #[test]
    fn macro_f1_averages_present_classes() {
        use TaskKind::*;
        assert!((macro_f1(&[(Chat, Chat), (Code, Code)]) - 1.0).abs() < 1e-9);
        // chat: p 1/2, r 1 -> 2/3; code: p 0, r 0 -> 0. Mean 1/3.
        assert!((macro_f1(&[(Chat, Chat), (Code, Chat)]) - 1.0 / 3.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn thresholds_route_only_unsure_requests() {
        let judge = PickJudge::new(Catalog::embedded(), &["mac-16gb".to_string()]).unwrap();
        // Rules: a sure greeting (0.9) and an unsure medium message (0.5).
        let unsure = "I have been thinking about whether to move to a new city next year. My friends are mostly here, \
                      but the job market there looks better and the weather is nicer. I am not sure how much each matters.";
        let items = [
            item("r001", "hi there!", TaskKind::Chat, false, true),
            item("r002", unsure, TaskKind::Reasoning, false, true),
            item("r003", "hello", TaskKind::Chat, false, false),
        ];
        let refs: Vec<&EvalItem> = items.iter().collect();
        let router = Always(TaskKind::Reasoning);
        let mut seen = 0;
        let outcomes = classify_all(&refs, Some(&router), ALWAYS, |done, _| seen = done).await;
        assert_eq!(seen, 3);
        let scored = Scored::new(refs, outcomes, &judge);

        let rules_only = scored.metrics(0.0, true, &judge);
        assert_eq!(rules_only.items, 2);
        assert!((rules_only.task_accuracy - 0.5).abs() < 1e-9);
        assert_eq!(rules_only.router_calls, 0);
        assert_eq!(rules_only.mean_router_ms, None);

        let unsure_only = scored.metrics(0.6, true, &judge);
        assert!((unsure_only.task_accuracy - 1.0).abs() < 1e-9);
        assert_eq!(unsure_only.router_calls, 1);
        assert!((unsure_only.router_call_rate - 0.5).abs() < 1e-9);
        assert!((unsure_only.mean_pick_agreement - 1.0).abs() < 1e-9);

        let always = scored.metrics(ALWAYS, false, &judge);
        assert_eq!(always.items, 3);
        assert_eq!(always.router_calls, 3);
        assert!((always.task_accuracy - 1.0 / 3.0).abs() < 1e-9, "the router calls the greetings reasoning");

        let ts = scored.candidate_thresholds();
        assert_eq!(ts, vec![0.0, 0.7, ALWAYS]);
        let (best, m) = scored.tune(&judge, None);
        assert_eq!(best, 0.7);
        assert!((m.task_accuracy - 1.0).abs() < 1e-9);
        // A budget no call fits leaves the rules.
        let (best, m) = scored.tune(&judge, Some(-1.0));
        assert_eq!(best, 0.0);
        assert_eq!(m.router_calls, 0);
        assert!((unsure_only.added_ms_per_request() - 0.5 * unsure_only.mean_router_ms.unwrap()).abs() < 1e-9);

        let wrong: Vec<&str> = scored.mistakes(0.0, &judge).iter().map(|m| m.item.id.as_str()).collect();
        assert_eq!(wrong, vec!["r002"]);
    }

    #[test]
    fn gold_classification_keeps_inputs_and_moves_the_answer_room() {
        let it = item("r001", "what's in this?", TaskKind::Research, true, true);
        let rules = classify_rules(&it.request());
        let gold = gold_classification(&it, &rules);
        assert_eq!(gold.task, TaskKind::Research);
        assert!(gold.splittable);
        assert_eq!(gold.needs_vision, rules.needs_vision);
        assert_eq!(
            gold.context_tokens_needed - answer_room(TaskKind::Research),
            rules.context_tokens_needed - answer_room(rules.task)
        );
    }

    #[test]
    fn the_repository_set_loads() {
        let items = load(&default_set_path()).expect("eval set");
        assert_eq!(items.len(), 160);
        let dev = items.iter().filter(|i| i.in_split(Split::Dev)).count();
        assert_eq!(dev, 53);
        assert!(items.iter().filter(|i| i.agreed).count() >= 150);
    }
}
