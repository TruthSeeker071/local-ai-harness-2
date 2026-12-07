//! Version 2 facade: bring your own model. Add a GGUF file from this Mac (used
//! where it is) or from a Hugging Face link (downloaded into the models
//! folder), preview it, rename it, try it, remove it.
//!
//! Added models join the catalog (`Harness::catalog`), so the picker, pins and
//! blocks, the model list and the X-ray treat them like built-in models.

use super::v2_controls::utc_now;
use super::{
    engine_spec, is_cancelled, store_error, EventSink, Harness, HarnessEvent, BENCH_CONTEXT, MIN_SPEED_SAMPLE_TOKENS,
};
use crate::catalog::{ModelEntry, Quality};
use crate::custom::{
    self, clean_name, custom_id, estimate_quality, guess_from_file_name, parse_hf_link, read_gguf_info, suggested_name,
    to_entry, CustomModel, CustomPreview, CustomSource, GgufInfo, HfFileRef, TestResult, FILE_GONE,
};
use crate::engine::{ChatMessage, ChatOptions, EngineRole};
use crate::hardware::HardwareSnapshot;
use crate::memory::{self, FitVerdict};
use crate::store::DownloadProgress;
use anyhow::{anyhow, bail, Context};
use std::path::Path;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// A file smaller than this cannot be a model.
const MIN_MODEL_BYTES: u64 = 1 << 20;

/// The sentence a test run asks for.
const TEST_PROMPT: &str = "Say hello in one short sentence.";
/// Room for one sentence (thinking is off for the test).
const TEST_MAX_TOKENS: u32 = 64;

fn gb(bytes: u64) -> f64 {
    bytes as f64 / 1e9
}

fn plain_fit(verdict: FitVerdict, reason: &str, need: u64, hw: &HardwareSnapshot) -> String {
    match verdict {
        FitVerdict::Comfortable => format!(
            "Fits comfortably: needs about {:.1} of the {:.1} GB this {} can use for AI.",
            gb(need),
            gb(hw.ai_budget_bytes),
            crate::hardware::machine_word()
        ),
        FitVerdict::Tight => format!(
            "A tight fit: needs about {:.1} of {:.1} GB, so other big apps may slow it down.",
            gb(need),
            gb(hw.ai_budget_bytes)
        ),
        FitVerdict::Split => {
            "Only fits split between the graphics chip and the main processor, which is slower.".to_string()
        }
        FitVerdict::NoFit => format!("Does not fit: {reason}."),
    }
}

impl Harness {
    /// The models the user added.
    pub fn custom_models(&self) -> Vec<CustomModel> {
        self.custom.lock().unwrap_or_else(|e| e.into_inner()).models.clone()
    }

    /// Read a model file on this Mac and say what it is and whether it would run
    /// here. Changes nothing.
    pub fn inspect_model_file(&self, path: &Path) -> anyhow::Result<CustomPreview> {
        let (source, info) = read_local_file(path)?;
        let license = info.license.clone();
        Ok(self.preview_for(source, info, license, true))
    }

    /// Add a model file from this Mac. The file stays where it is (it is not
    /// copied) and is never deleted by this app.
    pub fn add_model_file(&self, path: &Path, name: Option<String>) -> anyhow::Result<CustomModel> {
        let (source, info) = read_local_file(path)?;
        self.insert_custom(source, info, name)
    }

    /// Look up a Hugging Face link: the file's size (a HEAD request) and the
    /// repository's license. Downloads nothing.
    pub async fn preview_model_link(&self, link: &str) -> anyhow::Result<CustomPreview> {
        let file = parse_hf_link(link)?;
        let (size, license) = self.hf_lookup(&file).await?;
        let source = CustomSource::HuggingFace { repo: file.repo.clone(), file: file.file.clone() };
        Ok(self.preview_for(source, link_info(&file, size, license.clone()), license, false))
    }

    /// Download a model from a Hugging Face link into `<models>/<id>/` (resumable,
    /// disk checked first), read its header and add it.
    pub async fn add_model_link(
        &self,
        link: &str,
        name: Option<String>,
        events: EventSink,
        cancel: CancellationToken,
    ) -> anyhow::Result<CustomModel> {
        let file = parse_hf_link(link)?;
        let source = CustomSource::HuggingFace { repo: file.repo.clone(), file: file.file.clone() };
        if let Some(have) = self.custom.lock().unwrap_or_else(|e| e.into_inner()).from_source(&source) {
            bail!("You already added this model (as \"{}\")", have.name);
        }
        let name = name.map(|n| clean_name(&n)).transpose()?;
        let (size, license) = self.hf_lookup(&file).await?;
        // A stand-in with the link's own facts, to download against.
        let stand_in = CustomModel {
            id: custom_id(&source),
            name: name.clone().unwrap_or_else(|| "New model".to_string()),
            source: source.clone(),
            info: link_info(&file, size, license),
            quality: Quality::default(),
            quality_estimated: true,
            added: utc_now(),
            tested: None,
        };
        let entry = to_entry(&stand_in);
        let wanted = entry.default_file().clone();
        let progress = {
            let events = events.clone();
            move |p: DownloadProgress| events(HarnessEvent::Download { progress: p })
        };
        let got = self.store.download(&entry, &wanted, false, &progress, cancel).await.map_err(store_error)?;
        let info = match read_gguf_info(&got.path) {
            Ok(info) => info,
            Err(e) => {
                // Not a usable model: do not leave a big useless file behind.
                let _ = self.store.remove(&entry);
                bail!("{e}. The download was removed.");
            }
        };
        self.insert_custom(source, info, name)
    }

    /// Rename a model of the user's and/or set its quality scores themselves
    /// (setting them ends the "estimated" label).
    pub fn update_custom_model(
        &self,
        id: &str,
        name: Option<String>,
        quality: Option<Quality>,
    ) -> anyhow::Result<CustomModel> {
        let name = name.map(|n| clean_name(&n)).transpose()?;
        if let Some(q) = &quality {
            let scores = [q.general, q.coding, q.tool_use, q.reasoning, q.vision, q.long_context];
            if scores.iter().any(|v| !(v.is_finite() && (0.0..=100.0).contains(v))) {
                bail!("Quality scores must be between 0 and 100");
            }
        }
        let mut custom = self.custom.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = custom.clone();
        let model = next.models.iter_mut().find(|m| m.id == id).ok_or_else(|| anyhow!("{id:?} is not one of your models"))?;
        if let Some(n) = name {
            model.name = n;
        }
        if let Some(q) = quality {
            model.quality = q;
            model.quality_estimated = false;
        }
        let updated = model.clone();
        next.save()?;
        *custom = next;
        Ok(updated)
    }

    /// Take a model off the list: stops the engine if it holds the model, drops
    /// its pins and blocks, and, only when this app downloaded the file and
    /// `delete_download` is true, deletes the downloaded file. A file the user
    /// added from their own folder is never deleted.
    pub async fn remove_custom_model(&self, id: &str, delete_download: bool) -> anyhow::Result<()> {
        let model = self
            .custom
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("{id:?} is not one of your models"))?;
        let entry = to_entry(&model);
        if let Some(have) = self.find_installed(&entry, &entry.default_file().quant) {
            for role in [EngineRole::Main, EngineRole::Helper] {
                if let Some(spec) = self.engines.current_spec(role).await
                    && spec.model_path == have.path
                {
                    self.engines.stop(role).await.with_context(|| format!("stopping the engine running {}", model.name))?;
                }
            }
        }
        {
            let mut custom = self.custom.lock().unwrap_or_else(|e| e.into_inner());
            let mut next = custom.clone();
            next.models.retain(|m| m.id != id);
            next.save()?;
            *custom = next;
        }
        self.change_controls(|c| {
            c.models.pinned.retain(|_, pinned| pinned != id);
            c.models.blocked.retain(|b| b != id);
            Ok(())
        })?;
        if delete_download && matches!(model.source, CustomSource::HuggingFace { .. }) {
            self.store.remove(&entry).with_context(|| format!("deleting the downloaded file of {}", model.name))?;
        }
        Ok(())
    }

    /// Load an installed model on the main engine and ask it for one short
    /// sentence. Works for any installed model. For a model of the user's the
    /// result is saved; a speed measured on enough words also goes to the speed
    /// table. A model that fails to start is a failed result, not an error.
    pub async fn test_model(&self, model_id: &str, events: EventSink) -> anyhow::Result<TestResult> {
        let catalog = self.catalog();
        let entry = catalog.get(model_id).ok_or_else(|| anyhow!("unknown model {model_id:?}"))?;
        let is_custom = custom::is_custom_id(model_id);
        let quant = entry.default_file().quant.clone();
        let Some(inst) = self.find_installed(entry, &quant) else {
            if !is_custom {
                bail!("{} is not installed; download it first", entry.name);
            }
            let why = if entry.default_file().local_path.is_some() { FILE_GONE } else { "The model file is not downloaded" };
            let result = TestResult { ok: false, decode_tps: None, error: Some(why.to_string()), at: utc_now() };
            self.save_test(model_id, &result)?;
            return Ok(result);
        };

        let cancel = CancellationToken::new();
        let run = async {
            let _turn = self.engine_turn(&events, &cancel).await?;
            let spec = engine_spec(inst.path.clone(), None, BENCH_CONTEXT, 1);
            let client = self.ensure_engine(EngineRole::Main, model_id, spec, &events, &cancel).await?;
            let opts = ChatOptions {
                max_tokens: Some(TEST_MAX_TOKENS),
                temperature: Some(0.2),
                thinking: Some(false),
                ..Default::default()
            };
            client.chat(&[ChatMessage::user(TEST_PROMPT.to_string())], &opts).await.context("the test message")
        };
        let result = match run.await {
            Ok(chat) => {
                let timings = chat.timings;
                if let Some(t) = timings
                    && chat.usage.completion_tokens >= MIN_SPEED_SAMPLE_TOKENS
                {
                    let mut fb = self.feedback.lock().unwrap_or_else(|e| e.into_inner());
                    fb.data.speeds.record(model_id, &inst.quant, t.prompt_per_second, t.predicted_per_second);
                    fb.save()?;
                }
                let decode_tps = timings.map(|t| t.predicted_per_second).filter(|v| v.is_finite() && *v > 0.0);
                if chat.content.trim().is_empty() {
                    TestResult {
                        ok: false,
                        decode_tps,
                        error: Some("The model started but gave an empty answer. Its chat format may not suit this app.".to_string()),
                        at: utc_now(),
                    }
                } else {
                    TestResult { ok: true, decode_tps, error: None, at: utc_now() }
                }
            }
            Err(e) if is_cancelled(&e) => return Err(e),
            Err(e) => TestResult {
                ok: false,
                decode_tps: None,
                error: Some(format!(
                    "The model did not start or did not answer. The file may be damaged, or this version of the engine may not support this kind of model. Details: {e:#}"
                )),
                at: utc_now(),
            },
        };
        if is_custom {
            self.save_test(model_id, &result)?;
        }
        Ok(result)
    }

    // -----------------------------------------------------------------------
    // Helpers

    /// Remember the last test of one of the user's models.
    fn save_test(&self, id: &str, result: &TestResult) -> anyhow::Result<()> {
        let mut custom = self.custom.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = custom.clone();
        if let Some(m) = next.models.iter_mut().find(|m| m.id == id) {
            m.tested = Some(result.clone());
            next.save()?;
            *custom = next;
        }
        Ok(())
    }

    /// Add a checked source to the list.
    fn insert_custom(&self, source: CustomSource, info: GgufInfo, name: Option<String>) -> anyhow::Result<CustomModel> {
        let name = match name {
            Some(n) => clean_name(&n)?,
            None => suggested_name(&info, &source),
        };
        let builtin = self.builtin_catalog();
        let mut custom = self.custom.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(have) = custom.from_source(&source) {
            bail!("You already added this model (as \"{}\")", have.name);
        }
        let mut id = custom_id(&source);
        let mut n = 2;
        while custom.get(&id).is_some() || builtin.get(&id).is_some() {
            id = format!("{}-{n}", custom_id(&source));
            n += 1;
        }
        let mut model = CustomModel {
            id,
            name,
            source,
            info,
            quality: Quality::default(),
            quality_estimated: true,
            added: utc_now(),
            tested: None,
        };
        model.quality = estimate_quality(to_entry(&model).params_b, &builtin);
        let mut next = custom.clone();
        next.models.push(model.clone());
        next.save()?;
        *custom = next;
        Ok(model)
    }

    /// What the user sees before adding: fit, speed, quality and warnings.
    /// `known_shape` is false for a link, whose file has not been read yet.
    fn preview_for(&self, source: CustomSource, info: GgufInfo, license: Option<String>, known_shape: bool) -> CustomPreview {
        let builtin = self.builtin_catalog();
        let already_added = self.custom.lock().unwrap_or_else(|e| e.into_inner()).from_source(&source).is_some();
        let mut stand_in = CustomModel {
            id: custom_id(&source),
            name: suggested_name(&info, &source),
            source: source.clone(),
            info: info.clone(),
            quality: Quality::default(),
            quality_estimated: true,
            added: utc_now(),
            tested: None,
        };
        let params_b = to_entry(&stand_in).params_b;
        stand_in.quality = estimate_quality(params_b, &builtin);
        let entry: ModelEntry = to_entry(&stand_in);
        let file = entry.default_file();
        let hw = self.hardware();
        let report = memory::fit_model(&hw, &entry, file, false, memory::MIN_CONTEXT, 1);
        let est = memory::est_decode_tps(&hw, &entry, file).filter(|_| report.verdict.fits());

        let mut warnings = Vec::new();
        if known_shape && !info.has_chat_template {
            warnings.push("This file has no chat format built in, so answers may look odd or run on.".to_string());
        }
        if known_shape && info.context_length.is_some_and(|c| c < 4096) {
            warnings.push("It can only read a short conversation (under 4,000 words of context).".to_string());
        }
        if !known_shape {
            warnings.push("The details of this file are read after it is downloaded, so the fit and speed here are rough guesses from its size.".to_string());
        }
        if !report.verdict.fits() {
            warnings.push(format!("It does not fit in this {}'s memory, so it cannot run here.", crate::hardware::machine_word()));
        } else if report.verdict == FitVerdict::Tight {
            warnings.push("It fits, but only just. Close other big apps before using it.".to_string());
        }
        if license.is_none() {
            warnings.push("No license was found. Check that you may use this model the way you plan to.".to_string());
        }
        warnings.push("Its quality scores are estimates guessed from its size. You can change them after adding it.".to_string());

        CustomPreview {
            suggested_name: stand_in.name.clone(),
            fit: report.verdict,
            fit_explain: plain_fit(report.verdict, &report.reason, report.need.total(), &hw),
            est_tokens_per_sec: est,
            quality: stand_in.quality,
            warnings,
            license,
            size_bytes: info.size_bytes,
            already_added,
            source,
            info,
        }
    }

    fn hf_base(&self) -> String {
        self.cfg.hf_base_url.clone().unwrap_or_else(|| "https://huggingface.co".to_string()).trim_end_matches('/').to_string()
    }

    /// The size of the file (a HEAD request on its download address) and the
    /// repository's license (best effort). Gated and missing files are errors in plain words.
    async fn hf_lookup(&self, file: &HfFileRef) -> anyhow::Result<(u64, Option<String>)> {
        let client = reqwest::Client::builder()
            .user_agent(concat!("local-ai-harness/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .build()?;
        let base = self.hf_base();
        let url = format!("{base}/{}/resolve/main/{}", file.repo, file.file);
        let resp = client.head(&url).send().await.map_err(|e| {
            anyhow!("Could not reach Hugging Face. Check your internet connection and try again ({})", short_error(&e))
        })?;
        let status = resp.status();
        match status.as_u16() {
            401 | 403 => bail!(
                "This model is gated: Hugging Face wants you to sign in and accept its terms first, and this app cannot do that. Download the file in your browser after accepting, then add it from your folder"
            ),
            404 => bail!("Hugging Face does not have that file. Check the link, and that the file ends in .gguf"),
            s if !(200..300).contains(&s) => bail!("Hugging Face answered with an error ({s}). Try again in a moment"),
            _ => {}
        }
        let size = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or_else(|| anyhow!("Hugging Face did not say how big that file is"))?;
        if size < MIN_MODEL_BYTES {
            bail!("That file is only {size} bytes, too small to be a model. Check the link");
        }
        let license = fetch_license(&client, &base, &file.repo).await;
        Ok((size, license))
    }
}

/// Facts about a file we only know from its link: its size, and a guess at its
/// quant and size class from its name.
fn link_info(file: &HfFileRef, size: u64, license: Option<String>) -> GgufInfo {
    let (quant_label, params) = guess_from_file_name(&file.file);
    GgufInfo {
        architecture: "unknown".to_string(),
        name: None,
        params,
        context_length: None,
        block_count: None,
        embedding_length: None,
        head_count: None,
        head_count_kv: None,
        quant_label,
        has_chat_template: false,
        license,
        size_bytes: size,
    }
}

/// The license named on a repository's page, from the Hugging Face API.
async fn fetch_license(client: &reqwest::Client, base: &str, repo: &str) -> Option<String> {
    let resp = client.get(format!("{base}/api/models/{repo}")).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    let from_card = json.pointer("/cardData/license").and_then(|v| v.as_str()).map(str::to_string);
    let from_tags = || {
        json.get("tags")?.as_array()?.iter().filter_map(|t| t.as_str()).find_map(|t| t.strip_prefix("license:")).map(str::to_string)
    };
    from_card.or_else(from_tags).filter(|l| !l.trim().is_empty() && l.len() <= 100)
}

fn short_error(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "it took too long".to_string()
    } else if e.is_connect() {
        "no connection".to_string()
    } else {
        "network error".to_string()
    }
}

/// The checked absolute path of a model file on this Mac, and what is in it.
fn read_local_file(path: &Path) -> anyhow::Result<(CustomSource, GgufInfo)> {
    let abs = std::fs::canonicalize(path).map_err(|_| anyhow!("That file could not be found: {}", path.display()))?;
    if !abs.is_file() {
        bail!("That is a folder, not a model file");
    }
    let text = abs.to_str().ok_or_else(|| anyhow!("That file's path has characters this app cannot handle. Move it to a simpler folder"))?;
    let text = without_verbatim_prefix(text);
    let info = read_gguf_info(&abs)?;
    if info.size_bytes < MIN_MODEL_BYTES {
        bail!("That file is too small to be a model");
    }
    Ok((CustomSource::File { path: text.to_string() }, info))
}

/// Windows: `canonicalize` returns "\\?\C:\Users\..."; keep the everyday
/// "C:\Users\..." form people know (it is shown on screen and saved), as long
/// as it stays under the old 260-character limit. Other paths are unchanged.
fn without_verbatim_prefix(text: &str) -> &str {
    match text.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.len() < 260
                && rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && rest.as_bytes().get(1..3) == Some(b":\\".as_slice()) =>
        {
            rest
        }
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::without_verbatim_prefix;

    #[test]
    fn windows_verbatim_paths_are_shown_plain() {
        assert_eq!(without_verbatim_prefix(r"\\?\C:\Users\me\Model Files\a.gguf"), r"C:\Users\me\Model Files\a.gguf");
        assert_eq!(without_verbatim_prefix(r"\\?\UNC\server\share\a.gguf"), r"\\?\UNC\server\share\a.gguf");
        assert_eq!(without_verbatim_prefix("/Users/me/Library/Application Support/a.gguf"), "/Users/me/Library/Application Support/a.gguf");
        let long = format!(r"\\?\C:\{}.gguf", "d".repeat(300));
        assert_eq!(without_verbatim_prefix(&long), long);
    }
}
