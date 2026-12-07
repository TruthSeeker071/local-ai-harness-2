//! Version 2 facade: brain scan and brain dials (steering vectors).
//!
//! Both run the native `lah-brain` tool (see `crate::xray`), which loads the
//! model a second time in its own process. One brain job runs at a time, and
//! when the job would not fit in memory beside the running engines, the chat
//! engines are stopped first (they start again with the next message).

use super::{EventSink, Harness, HarnessEvent};
use crate::catalog::{Catalog, ModelEntry};
use crate::controls::Dial;
use crate::engine::{EngineRole, EngineSpec};
use crate::hardware::HardwareSnapshot;
use crate::memory::{self, Need};
use crate::store::InstalledModel;
use crate::xray::{self, BrainScan, DialBuildRequest, ScanChat, ScanRequest};
use anyhow::{anyhow, bail, Context};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use tokio_util::sync::CancellationToken;

/// What to scan: a message and (optionally) the answer so far, on one model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrainTarget {
    pub model_id: String,
    /// The user's message (rendered with the chat template before scanning).
    pub message: String,
    /// The answer text so far; the scan looks at what comes after it.
    #[serde(default)]
    pub answer_so_far: String,
    /// Token positions to lens (None = the last one).
    #[serde(default)]
    pub positions: Option<Vec<usize>>,
    #[serde(default = "default_top_k")]
    pub top_k: u32,
    /// Brain dials to apply during the scan (dial id, strength).
    #[serde(default)]
    pub dials: Vec<(String, f32)>,
    /// The exact text the model read for the answer (the X-ray's rendered
    /// prompt, `PromptXray::rendered`). When set, the scan reads it and then
    /// `answer_so_far`, instead of rendering `message` alone.
    #[serde(default)]
    pub prompt: Option<String>,
}

/// Said with every scan of the answer's exact text.
pub const SCAN_READS_THE_ANSWER_TEXT: &str = "This scan read the exact text the model read for this answer: the app's instructions, any assistant, memory notes, examples and earlier messages, and your message.";
/// Said with every scan of the message alone.
pub const SCAN_READS_THE_MESSAGE_ONLY: &str = "This scan read only your message, not the app's instructions, assistant, memory notes or earlier messages, so its numbers can differ from the answer's.";

fn default_top_k() -> u32 {
    5
}

/// A new brain dial, before it is built.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialDraft {
    pub name: String,
    pub description: String,
    pub positive: Vec<String>,
    pub negative: Vec<String>,
    pub model_id: String,
}

/// Context the brain tool allocates at most: 2048 pieces of text, padded the
/// way llama.cpp pads it (native/lah-brain MAX_TOKENS).
const BRAIN_CONTEXT: u32 = 2304;
/// Working memory of a brain job beyond the usual engine overhead: the layer
/// outputs it keeps (last 64 tokens) and the layer guesses over the whole
/// vocabulary for up to 4 positions.
const BRAIN_WORK_BYTES: u64 = 400_000_000;
/// Longest dial name, in characters.
const MAX_DIAL_NAME: usize = 64;
/// Longest dial id (also the file name).
const MAX_DIAL_ID: usize = 40;
/// Largest strength stored as a dial's recommendation (`Controls::validate` range).
const MAX_RECOMMENDED_STRENGTH: f32 = 4.0;

/// Where deleted dial files wait, so an undo can bring them back.
const DIAL_TRASH: &str = "dials/.trash";
/// Days a deleted dial's file is kept for undo.
const TRASH_DAYS: u64 = 30;

/// One brain job at a time: each loads a whole model into memory.
static BRAIN_JOB: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

impl Harness {
    /// Scan the model's layers for a message. Stops the main engine first when
    /// both would not fit in memory (the X-ray says so). Emits BrainProgress.
    ///
    /// The message is rendered by the tool with the model's own chat template,
    /// the answer turn opened and thinking switched off (Qwen 3 and 3.5 get the
    /// empty thinking block the template writes for that), then `answer_so_far`.
    pub async fn brain_scan(&self, target: BrainTarget, events: EventSink) -> anyhow::Result<BrainScan> {
        self.brain_scan_until(target, events, &CancellationToken::new()).await
    }

    /// `brain_scan` that stops when `cancel` fires: the brain tool is killed
    /// (it would otherwise hold a whole model in memory for minutes).
    pub async fn brain_scan_until(&self, target: BrainTarget, events: EventSink, cancel: &CancellationToken) -> anyhow::Result<BrainScan> {
        until_cancelled(cancel, "The brain scan was stopped.", self.scan_job(target, events)).await
    }

    async fn scan_job(&self, target: BrainTarget, events: EventSink) -> anyhow::Result<BrainScan> {
        if target.message.trim().is_empty() && target.prompt.as_deref().is_none_or(|p| p.trim().is_empty()) {
            bail!("Type a message to scan first.");
        }
        let (entry, model) = self.brain_model(&target.model_id).await?;
        let controls = self.controls();
        let mut dials = Vec::new();
        for (id, strength) in &target.dials {
            if *strength == 0.0 {
                continue;
            }
            let dial = controls.dial(id).ok_or_else(|| anyhow!("There is no brain dial called {id:?}."))?;
            if dial.model_id != entry.id {
                bail!(
                    "The brain dial \"{}\" was built for {} and only works with that model.",
                    dial.name,
                    model_name(&self.catalog(), &dial.model_id)
                );
            }
            dials.push((self.dial_path(dial), *strength));
        }
        let tool = self.brain_tool()?;
        let say = progress_sink(&events);
        let _job = brain_job(&say).await;
        let _alone = self.engines_alone(&say).await;
        say(&format!("Getting {} ready for the brain scan", entry.name));
        self.make_room_for_brain(&entry, &model, &say).await?;
        let (text, chat, note) = match target.prompt.filter(|p| !p.trim().is_empty()) {
            Some(prompt) => (format!("{prompt}{}", target.answer_so_far), None, SCAN_READS_THE_ANSWER_TEXT),
            None => (
                String::new(),
                Some(ScanChat { user: target.message, answer_so_far: target.answer_so_far, thinking: false }),
                SCAN_READS_THE_MESSAGE_ONLY,
            ),
        };
        let req = ScanRequest { model_path: model.path.clone(), text, positions: target.positions, top_k: target.top_k, gpu_layers: -1, dials, chat };
        let mut scan = xray::scan_with(&tool, &req, xray::BRAIN_TIMEOUT, |m| say(m)).await?;
        scan.notes.insert(0, note.to_string());
        Ok(scan)
    }

    /// Build a dial from examples, save its vector under `<data>/dials/`, add it
    /// to the controls (logged as a change) and return it. Emits BrainProgress.
    pub async fn build_dial(&self, draft: DialDraft, events: EventSink) -> anyhow::Result<Dial> {
        self.build_dial_until(draft, events, &CancellationToken::new()).await
    }

    /// `build_dial` that stops when `cancel` fires: the brain tool is killed,
    /// its half-written file removed and nothing is saved.
    pub async fn build_dial_until(&self, draft: DialDraft, events: EventSink, cancel: &CancellationToken) -> anyhow::Result<Dial> {
        until_cancelled(cancel, "The dial build was stopped. Nothing was saved.", self.dial_job(draft, events)).await
    }

    async fn dial_job(&self, draft: DialDraft, events: EventSink) -> anyhow::Result<Dial> {
        let name = draft.name.trim().to_string();
        if name.is_empty() {
            bail!("Give the dial a name first.");
        }
        if name.chars().count() > MAX_DIAL_NAME {
            bail!("A dial name can be at most {MAX_DIAL_NAME} characters.");
        }
        let examples = |texts: Vec<String>| -> Vec<String> {
            texts.into_iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
        };
        let (positive, negative) = (examples(draft.positive), examples(draft.negative));
        let (entry, model) = self.brain_model(&draft.model_id).await?;
        let tool = self.brain_tool()?;
        let say = progress_sink(&events);
        let _job = brain_job(&say).await;
        let _alone = self.engines_alone(&say).await;

        let dials_dir = self.cfg.data_dir.join("dials");
        std::fs::create_dir_all(&dials_dir)
            .with_context(|| format!("could not create the folder for brain dials ({})", dials_dir.display()))?;
        let taken: Vec<String> = self.controls().dials.into_iter().map(|d| d.id).collect();
        // Not the id of a deleted dial either: undoing that delete brings its file back.
        let trash = self.cfg.data_dir.join(DIAL_TRASH);
        let id = unique_dial_id(&name, |id| {
            taken.iter().any(|t| t == id) || dials_dir.join(format!("{id}.gguf")).exists() || trash.join(format!("{id}.gguf")).exists()
        });
        // Always with "/", on every system: `Controls::validate` refuses "\\", and an exported
        // settings file must read the same on a Mac and a PC. Windows accepts "/" in paths.
        let file = PathBuf::from(format!("dials/{id}.gguf"));
        let out_path = self.cfg.data_dir.join(&file);

        // Removes a half-written file when the job is stopped (dropped) before saving.
        let mut unsaved = RemoveOnDrop(Some(out_path.clone()));
        say(&format!("Getting {} ready to build the dial", entry.name));
        self.make_room_for_brain(&entry, &model, &say).await?;
        let req = DialBuildRequest {
            model_path: model.path.clone(),
            positive: positive.clone(),
            negative: negative.clone(),
            out_path: out_path.clone(),
            gpu_layers: -1,
        };
        let built = match xray::build_dial_with(&tool, &req, xray::BRAIN_TIMEOUT, |m| say(m)).await {
            Ok(built) => built,
            Err(e) => {
                let _ = std::fs::remove_file(&out_path);
                return Err(e);
            }
        };

        let description = match draft.description.trim() {
            "" => format!("+ more {0}, - less {0}", name.to_lowercase()),
            text => text.to_string(),
        };
        let dial = Dial {
            id,
            name,
            description,
            positive,
            negative,
            model_id: entry.id.clone(),
            file,
            layer_start: built.layer_start,
            layer_end: built.layer_end,
            recommended_strength: built.recommended_strength.clamp(0.0, MAX_RECOMMENDED_STRENGTH),
            created: now_iso(),
        };
        let mut next = self.controls();
        if next.dial(&dial.id).is_some() {
            let _ = std::fs::remove_file(&out_path);
            bail!("A brain dial with the same name was added while this one was being built; try again.");
        }
        next.dials.push(dial.clone());
        if let Err(e) = self.save_controls(next) {
            let _ = std::fs::remove_file(&out_path);
            return Err(anyhow::Error::new(e).context("the dial was built but could not be saved"));
        }
        unsaved.0 = None;
        say(&format!("The \"{}\" dial is ready", dial.name));
        Ok(dial)
    }

    /// Delete a dial (logged as a change); assistants that used it drop it.
    /// Its vector file moves to `dials/.trash/`, so undoing the change in the
    /// history brings the dial back working; trashed files older than
    /// `TRASH_DAYS` are removed.
    pub fn delete_dial(&self, dial_id: &str) -> anyhow::Result<()> {
        let mut next = self.controls();
        let Some(at) = next.dials.iter().position(|d| d.id == dial_id) else {
            bail!("There is no brain dial called {dial_id:?}.");
        };
        let dial = next.dials.remove(at);
        for assistant in &mut next.assistants {
            assistant.dials.retain(|s| s.dial_id != dial_id);
        }
        self.save_controls(next).map_err(|e| anyhow::Error::new(e).context("the dial could not be deleted"))?;
        // Only a plain file under `<data>/dials/` is ever deleted.
        if !is_dial_file(&dial.file) {
            tracing::warn!(file = %dial.file.display(), "not deleting a dial file outside the dials folder");
            return Ok(());
        }
        let trash = self.cfg.data_dir.join(DIAL_TRASH);
        purge_old_trash(&trash);
        let from = self.dial_path(&dial);
        let moved = std::fs::create_dir_all(&trash).and_then(|()| {
            let to = trash.join(from.file_name().unwrap_or_default());
            std::fs::rename(&from, &to)?;
            // Dated by the deletion, for the purge.
            std::fs::File::options().write(true).open(&to)?.set_modified(std::time::SystemTime::now())
        });
        match moved {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => {
                // The dial is gone from the list either way; a stray file is harmless.
                tracing::warn!(file = %dial.file.display(), "could not move the dial file to the trash: {e}");
                Ok(())
            }
        }
    }

    /// Put back trashed vector files of dials that are in the controls again
    /// (after an undo). Runs after every controls change.
    pub(crate) fn restore_trashed_dials(&self, controls: &crate::controls::Controls) {
        let trash = self.cfg.data_dir.join(DIAL_TRASH);
        for dial in &controls.dials {
            if !is_dial_file(&dial.file) {
                continue;
            }
            let path = self.dial_path(dial);
            let Some(name) = path.file_name() else { continue };
            let trashed = trash.join(name);
            if !path.exists() && trashed.is_file()
                && let Err(e) = std::fs::rename(&trashed, &path)
            {
                tracing::warn!(file = %dial.file.display(), "could not restore the dial file: {e}");
            }
        }
    }

    /// Absolute path of a dial's vector file (inside `<data>/dials/`).
    pub fn dial_path(&self, dial: &Dial) -> PathBuf {
        self.cfg.data_dir.join(&dial.file)
    }

    /// The `lah-brain` tool: `LAH_BRAIN`, next to the app, next to the
    /// llama-server in use, then PATH.
    fn brain_tool(&self) -> anyhow::Result<PathBuf> {
        xray::find_brain_tool_beside(self.llama_server.as_deref()).ok_or_else(|| {
            anyhow!(
                "The brain scan tool (lah-brain) is missing from this installation. Reinstall the app (developers: run scripts/build-brain.sh)."
            )
        })
    }

    /// The model's catalog entry and the installed file to scan: the file the
    /// main engine runs when it runs this model, else the catalog's first
    /// (default) quantization, else any installed one.
    async fn brain_model(&self, model_id: &str) -> anyhow::Result<(ModelEntry, InstalledModel)> {
        let catalog = self.catalog();
        let entry = catalog.get(model_id).cloned().ok_or_else(|| anyhow!("{model_id:?} is not a model this app knows."))?;
        let installed: Vec<InstalledModel> = self.installed().into_iter().filter(|m| m.model_id == entry.id).collect();
        let main = self.engines.current_spec(EngineRole::Main).await.map(|s| s.model_path);
        let default_quant = entry.default_file().quant.clone();
        let chosen = installed
            .iter()
            .find(|m| main.as_ref() == Some(&m.path))
            .or_else(|| installed.iter().find(|m| m.quant.eq_ignore_ascii_case(&default_quant)))
            .or_else(|| installed.first())
            .cloned()
            .ok_or_else(|| anyhow!("{} is not downloaded yet. Download it first, then try again.", entry.name))?;
        Ok((entry, chosen))
    }

    /// Stop the chat engines when the brain job would not fit beside them.
    async fn make_room_for_brain(&self, entry: &ModelEntry, model: &InstalledModel, say: &impl Fn(&str)) -> anyhow::Result<()> {
        let hw = self.hardware();
        let brain = brain_need(entry, model);
        let alone = memory::check_fit(&hw, brain);
        if !alone.verdict.fits() {
            bail!("{} is too big to look inside on this {} ({}).", entry.name, crate::hardware::machine_word(), alone.reason);
        }
        let catalog = self.catalog();
        let installed = self.installed();
        let mut running = Vec::new();
        for role in [EngineRole::Main, EngineRole::Helper, EngineRole::Router] {
            if let Some(spec) = self.engines.current_spec(role).await {
                running.push(engine_need(&spec, &catalog, &installed));
            }
        }
        if fits_beside(&hw, brain, &running) {
            return Ok(());
        }
        say("Closing the chat model for a moment to make room in memory (it starts again with your next message)");
        for role in [EngineRole::Helper, EngineRole::Main] {
            self.engines.stop(role).await.with_context(|| format!("stopping the {} engine to make room", role.as_str()))?;
        }
        Ok(())
    }
}

/// Memory a brain job needs: the model file, conversation memory for the
/// longest text, and working space. The model is counted in full even when the
/// main engine runs the same file (the two processes may share it, but the
/// check does not count on that).
fn brain_need(entry: &ModelEntry, model: &InstalledModel) -> Need {
    let weights = entry
        .file(&model.quant)
        .map(|f| memory::weights_bytes(entry, f, false))
        .or_else(|| std::fs::metadata(&model.path).ok().map(|m| m.len()))
        .unwrap_or_else(|| entry.default_file().size_bytes);
    Need {
        weights_bytes: weights,
        kv_bytes: memory::kv_bytes(&entry.kv, BRAIN_CONTEXT, 1),
        overhead_bytes: memory::overhead_bytes(1).saturating_add(BRAIN_WORK_BYTES),
    }
}

/// What a running engine holds, or None when its model is not in the catalog
/// (then it is not known to fit).
fn engine_need(spec: &EngineSpec, catalog: &Catalog, installed: &[InstalledModel]) -> Option<Need> {
    let model = installed.iter().find(|m| m.path == spec.model_path)?;
    let entry = catalog.get(&model.model_id)?;
    let file = entry.file(&model.quant)?;
    Some(Need {
        weights_bytes: memory::weights_bytes(entry, file, spec.mmproj_path.is_some()),
        kv_bytes: memory::kv_bytes(&entry.kv, spec.ctx_per_slot, spec.slots),
        overhead_bytes: memory::overhead_bytes(spec.slots),
    })
}

/// Does the brain job fit beside the running engines? An engine of unknown
/// size counts as not fitting.
fn fits_beside(hw: &HardwareSnapshot, brain: Need, running: &[Option<Need>]) -> bool {
    let mut total = brain;
    for need in running {
        let Some(n) = need else { return false };
        total = Need {
            weights_bytes: total.weights_bytes.saturating_add(n.weights_bytes),
            kv_bytes: total.kv_bytes.saturating_add(n.kv_bytes),
            overhead_bytes: total.overhead_bytes.saturating_add(n.overhead_bytes),
        };
    }
    memory::check_fit(hw, total).verdict.fits()
}

/// Run `work` until it finishes or `cancel` fires. Cancelling drops `work`,
/// which kills the brain tool (`kill_on_drop`).
async fn until_cancelled<T>(
    cancel: &CancellationToken,
    stopped: &str,
    work: impl std::future::Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => bail!("{stopped}"),
        result = work => result,
    }
}

/// Deletes a file when dropped, unless emptied first.
struct RemoveOnDrop(Option<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Progress lines as `BrainProgress` events.
fn progress_sink(events: &EventSink) -> impl Fn(&str) + Send + Sync + use<> {
    let events = events.clone();
    move |m: &str| events(HarnessEvent::BrainProgress { message: m.to_string() })
}

/// Wait for any other brain job to finish (saying so when there is one).
async fn brain_job(say: &impl Fn(&str)) -> tokio::sync::MutexGuard<'static, ()> {
    match BRAIN_JOB.try_lock() {
        Ok(guard) => guard,
        Err(_) => {
            say("Waiting for the other brain scan or dial build to finish");
            BRAIN_JOB.lock().await
        }
    }
}

fn model_name(catalog: &Catalog, model_id: &str) -> String {
    catalog.get(model_id).map_or_else(|| model_id.to_string(), |m| m.name.clone())
}

/// A file-name-safe id from a dial name ("Cheerful mood!" -> "cheerful-mood"),
/// with "-2", "-3"... added while `taken` says the id is in use.
fn unique_dial_id(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut base = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            base.push(c);
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
    }
    let mut base: String = base.trim_end_matches('-').chars().take(MAX_DIAL_ID).collect();
    base = base.trim_end_matches('-').to_string();
    if base.is_empty() {
        base = "dial".to_string();
    }
    if !taken(&base) {
        return base;
    }
    (2u32..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken(id))
        .expect("some numbered id is free")
}

/// Remove trashed dial files deleted more than `TRASH_DAYS` ago.
fn purge_old_trash(trash: &Path) {
    let Ok(entries) = std::fs::read_dir(trash) else { return };
    let max_age = std::time::Duration::from_secs(TRASH_DAYS * 86_400);
    for entry in entries.flatten() {
        let old = entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > max_age);
        if old && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `dials/<name>` with nothing else: no "..", not absolute.
fn is_dial_file(rel: &Path) -> bool {
    let parts: Vec<Component> = rel.components().collect();
    matches!(parts.as_slice(), [Component::Normal(dir), Component::Normal(_)] if *dir == "dials")
}

/// Now as an ISO 8601 date-time in UTC ("2026-11-08T14:03:09Z").
fn now_iso() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    iso_from_unix(secs)
}

fn iso_from_unix(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dial_ids_are_file_safe_and_unique() {
        let none = |_: &str| false;
        assert_eq!(unique_dial_id("Cheerful", none), "cheerful");
        assert_eq!(unique_dial_id("  Cheerful mood!  ", none), "cheerful-mood");
        assert_eq!(unique_dial_id("../../etc/passwd", none), "etc-passwd");
        assert_eq!(unique_dial_id("Fröhlich", none), "fr-hlich");
        assert_eq!(unique_dial_id("😀", none), "dial");
        assert_eq!(unique_dial_id(&"a".repeat(100), none).len(), MAX_DIAL_ID);
        assert_eq!(unique_dial_id(&format!("{}-b", "a".repeat(39)), none), "a".repeat(39), "no trailing dash after cutting");
        let taken = |id: &str| id == "cheerful" || id == "cheerful-2";
        assert_eq!(unique_dial_id("Cheerful", taken), "cheerful-3");
    }

    #[test]
    fn only_plain_files_under_dials_are_dial_files() {
        assert!(is_dial_file(Path::new("dials/cheerful.gguf")));
        assert!(!is_dial_file(Path::new("dials/../controls.json")));
        assert!(!is_dial_file(Path::new("/etc/passwd")));
        assert!(!is_dial_file(Path::new("models/x.gguf")));
        assert!(!is_dial_file(Path::new("dials/a/b.gguf")));
        assert!(!is_dial_file(Path::new("dials")));
    }

    #[test]
    fn iso_dates() {
        assert_eq!(iso_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_from_unix(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_from_unix(1_794_150_189), "2026-11-08T15:03:09Z");
        assert!(now_iso().starts_with("20"));
    }

    fn gb(n: f64) -> u64 {
        (n * 1e9) as u64
    }

    fn need(weights: f64) -> Need {
        Need { weights_bytes: gb(weights), kv_bytes: gb(0.3), overhead_bytes: gb(0.7) }
    }

    #[test]
    fn brain_jobs_stop_the_engine_only_when_memory_is_short() {
        let mac16 = crate::hardware::simulate("mac-16gb").unwrap();
        // Nothing running: fits.
        assert!(fits_beside(&mac16, need(1.3), &[]));
        // A 2B scan beside a 2B chat engine: fits.
        assert!(fits_beside(&mac16, need(1.3), &[Some(need(1.3))]));
        // A 9B scan beside a 9B chat engine: 11.4 GB of weights is over 70% of 16 GB.
        assert!(!fits_beside(&mac16, need(5.7), &[Some(need(5.7))]));
        // An engine of unknown size is not counted on.
        assert!(!fits_beside(&mac16, need(1.3), &[None]));
        // A big Mac has room for both.
        let mac64 = crate::hardware::simulate("mac-64gb").unwrap();
        assert!(fits_beside(&mac64, need(5.7), &[Some(need(5.7))]));
    }
}
