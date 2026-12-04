//! Bring your own model: models the user added from a file on this Mac or from
//! a Hugging Face link, next to the built-in catalog.
//!
//! - `read_gguf_info`: a bounded reader of a GGUF file's header (never the weights).
//! - `CustomModel` / `CustomStore`: what the user added, saved in `custom-models.json`.
//! - `to_entry`: turns one of them into a catalog entry so the picker, the
//!   X-ray and the model list treat it like any other model.
//! - `estimate_quality`: made-up-but-fair quality scores from the model's size.
//! - `parse_hf_link`: a safe reading of a Hugging Face file link.

use crate::catalog::{Capability, Catalog, KvSpec, License, ModelEntry, ModelFile, Quality};
use crate::memory::FitVerdict;
use anyhow::{anyhow, bail, Context};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Ids of added models start with this; no built-in model does.
pub const CUSTOM_ID_PREFIX: &str = "my-";
/// The most models a user may add.
pub const MAX_CUSTOM_MODELS: usize = 50;
/// The most metadata entries a GGUF file may declare before it is refused.
pub const MAX_KV_PAIRS: u64 = 100_000;
/// The most tensors a GGUF file may declare before it is refused.
const MAX_TENSORS: u64 = 1_000_000;
/// Longest metadata key accepted.
const MAX_KEY_BYTES: u64 = 1024;
/// Longest text value read into memory (longer ones are skipped).
const MAX_TEXT_VALUE: u64 = 64 * 1024;
/// Longest list of numbers read into memory (longer ones are skipped).
const MAX_NUMBER_LIST: u64 = 4096;
/// Nested lists deeper than this are refused.
const MAX_ARRAY_DEPTH: u32 = 3;
/// Read-ahead buffer of the GGUF reader.
const READ_BUF: usize = 256 * 1024;
/// A name's longest length, in characters.
pub const MAX_NAME_CHARS: usize = 80;
/// The `sources` entry that marks a model the user added.
pub const ADDED_BY_YOU: &str = "added by you";

/// Why an added file is not usable any more.
pub const FILE_GONE: &str = "The file was moved or deleted";

const NOT_GGUF: &str = "This is not a GGUF model file";
const DAMAGED: &str = "This GGUF file looks damaged or cut short";

/// True for ids of models the user added.
pub fn is_custom_id(id: &str) -> bool {
    id.starts_with(CUSTOM_ID_PREFIX)
}

/// True for a catalog entry made from a user-added model.
pub fn is_custom_entry(entry: &ModelEntry) -> bool {
    is_custom_id(&entry.id) && entry.sources.iter().any(|s| s == ADDED_BY_YOU)
}

// ---------------------------------------------------------------------------
// Types

/// What a GGUF file says about itself (read from its header only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GgufInfo {
    pub architecture: String,
    pub name: Option<String>,
    /// Total parameters, summed from the tensor list.
    pub params: Option<u64>,
    pub context_length: Option<u32>,
    pub block_count: Option<u32>,
    pub embedding_length: Option<u32>,
    pub head_count: Option<u32>,
    pub head_count_kv: Option<u32>,
    /// "Q4_K_M", "Q8_0", "F16" ... or "unknown".
    pub quant_label: String,
    pub has_chat_template: bool,
    pub license: Option<String>,
    pub size_bytes: u64,
}

/// Where an added model came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CustomSource {
    /// A file on this Mac, used where it is (never copied).
    File { path: String },
    /// A file on Hugging Face, downloaded into the app's models folder.
    HuggingFace { repo: String, file: String },
}

/// The outcome of the last "try it" run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestResult {
    pub ok: bool,
    pub decode_tps: Option<f32>,
    pub error: Option<String>,
    /// When it ran, "2026-11-08T15:04:05Z".
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomModel {
    /// Starts with "my-".
    pub id: String,
    pub name: String,
    pub source: CustomSource,
    pub info: GgufInfo,
    pub quality: Quality,
    /// True until the user sets the scores themselves.
    pub quality_estimated: bool,
    pub added: String,
    pub tested: Option<TestResult>,
}

/// What the user sees before adding a file or a link.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomPreview {
    pub source: CustomSource,
    pub info: GgufInfo,
    pub suggested_name: String,
    pub fit: FitVerdict,
    /// One plain sentence about the fit.
    pub fit_explain: String,
    pub est_tokens_per_sec: Option<f32>,
    pub quality: Quality,
    pub warnings: Vec<String>,
    pub license: Option<String>,
    pub size_bytes: u64,
    pub already_added: bool,
}

/// A Hugging Face file link, reduced to what a download needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HfFileRef {
    pub repo: String,
    pub file: String,
}

// ---------------------------------------------------------------------------
// GGUF reader

/// A read-ahead window over a file with checked positions: every read and skip
/// is tested against the file's length first.
struct Reader {
    file: std::fs::File,
    len: u64,
    pos: u64,
    buf: Vec<u8>,
    buf_start: u64,
}

impl Reader {
    fn new(file: std::fs::File, len: u64) -> Reader {
        Reader { file, len, pos: 0, buf: Vec::new(), buf_start: 0 }
    }

    fn remaining(&self) -> u64 {
        self.len.saturating_sub(self.pos)
    }

    /// The next `n` bytes (n at most `READ_BUF`).
    fn take(&mut self, n: usize) -> anyhow::Result<&[u8]> {
        if n as u64 > self.remaining() {
            bail!(DAMAGED);
        }
        let inside = self.pos >= self.buf_start && (self.pos - self.buf_start) as usize + n <= self.buf.len();
        if !inside {
            self.file.seek(SeekFrom::Start(self.pos))?;
            let want = (READ_BUF as u64).min(self.remaining()) as usize;
            self.buf.clear();
            self.buf.resize(want, 0);
            self.file.read_exact(&mut self.buf).context(DAMAGED)?;
            self.buf_start = self.pos;
        }
        let start = (self.pos - self.buf_start) as usize;
        self.pos += n as u64;
        Ok(&self.buf[start..start + n])
    }

    fn skip(&mut self, n: u64) -> anyhow::Result<()> {
        if n > self.remaining() {
            bail!(DAMAGED);
        }
        self.pos += n;
        Ok(())
    }

    fn u32(&mut self) -> anyhow::Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> anyhow::Result<u64> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    /// A length-prefixed string's length, checked against what is left.
    fn str_len(&mut self) -> anyhow::Result<u64> {
        let n = self.u64()?;
        if n > self.remaining() {
            bail!(DAMAGED);
        }
        Ok(n)
    }
}

/// Bytes of one value of a fixed-size GGUF type; None for strings and arrays.
fn fixed_size(ty: u32) -> anyhow::Result<Option<u64>> {
    Ok(match ty {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        8 | 9 => None,
        _ => bail!("{DAMAGED} (an unknown value type)"),
    })
}

/// A metadata value we kept.
enum Val {
    Int(u64),
    Text(String),
    Ints(Vec<u64>),
    Other,
}

fn is_int_type(ty: u32) -> bool {
    matches!(ty, 0 | 1 | 2 | 3 | 4 | 5 | 10 | 11)
}

/// An integer value of type `ty` (signed negatives count as 0).
fn read_int(r: &mut Reader, ty: u32) -> anyhow::Result<u64> {
    Ok(match ty {
        0 => u64::from(r.take(1)?[0]),
        1 => i64::from(r.take(1)?[0] as i8).max(0) as u64,
        2 => {
            let b = r.take(2)?;
            u64::from(u16::from_le_bytes([b[0], b[1]]))
        }
        3 => {
            let b = r.take(2)?;
            i64::from(i16::from_le_bytes([b[0], b[1]])).max(0) as u64
        }
        4 => u64::from(r.u32()?),
        5 => i64::from(r.u32()? as i32).max(0) as u64,
        10 => r.u64()?,
        11 => (r.u64()? as i64).max(0) as u64,
        _ => bail!(DAMAGED),
    })
}

fn skip_value(r: &mut Reader, ty: u32, depth: u32) -> anyhow::Result<()> {
    match fixed_size(ty)? {
        Some(size) => r.skip(size),
        None if ty == 8 => {
            let n = r.str_len()?;
            r.skip(n)
        }
        None => {
            if depth >= MAX_ARRAY_DEPTH {
                bail!("{DAMAGED} (lists nested too deep)");
            }
            let elem = r.u32()?;
            let count = r.u64()?;
            match fixed_size(elem)? {
                Some(size) => r.skip(count.checked_mul(size).ok_or_else(|| anyhow!(DAMAGED))?),
                None => {
                    // Each string needs at least its 8 length bytes, each list 12.
                    let least = if elem == 8 { 8 } else { 12 };
                    if count.checked_mul(least).is_none_or(|b| b > r.remaining()) {
                        bail!(DAMAGED);
                    }
                    for _ in 0..count {
                        skip_value(r, elem, depth + 1)?;
                    }
                    Ok(())
                }
            }
        }
    }
}

/// Read a value, keeping small numbers and short text; skip everything else.
fn read_value(r: &mut Reader, ty: u32, keep: bool) -> anyhow::Result<Val> {
    if keep {
        if is_int_type(ty) {
            return Ok(Val::Int(read_int(r, ty)?));
        }
        if ty == 8 {
            let n = r.str_len()?;
            if n <= MAX_TEXT_VALUE {
                let text = String::from_utf8_lossy(r.take(n as usize)?).into_owned();
                return Ok(Val::Text(text));
            }
            r.skip(n)?;
            return Ok(Val::Other);
        }
        if ty == 9 {
            let elem = r.u32()?;
            let count = r.u64()?;
            if is_int_type(elem) && count <= MAX_NUMBER_LIST {
                let size = fixed_size(elem)?.unwrap_or(1);
                if count * size > r.remaining() {
                    bail!(DAMAGED);
                }
                let mut out = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    out.push(read_int(r, elem)?);
                }
                return Ok(Val::Ints(out));
            }
            // Not kept: step back over the two header fields and skip it whole.
            r.pos -= 12;
        }
    }
    skip_value(r, ty, 0)?;
    Ok(Val::Other)
}

/// Metadata keys whose value we use (besides the ones under the model's own prefix).
const ARCH_SUFFIXES: [&str; 5] =
    [".context_length", ".block_count", ".embedding_length", ".attention.head_count", ".attention.head_count_kv"];

fn wanted_key(key: &str) -> bool {
    matches!(key, "general.architecture" | "general.name" | "general.license" | "general.file_type" | "general.alignment")
        || ARCH_SUFFIXES.iter().any(|s| key.ends_with(s))
}

/// Name of a `general.file_type` value ("Q4_K_M").
fn file_type_label(ft: u64) -> Option<&'static str> {
    Some(match ft {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4",
        _ => return None,
    })
}

/// Name of a ggml tensor type, for files with no `general.file_type`.
fn tensor_type_label(ty: u32) -> Option<&'static str> {
    Some(match ty {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        6 => "Q5_0",
        7 => "Q5_1",
        8 => "Q8_0",
        10 => "Q2_K",
        11 => "Q3_K",
        12 => "Q4_K",
        13 => "Q5_K",
        14 => "Q6_K",
        16 => "IQ2_XXS",
        17 => "IQ2_XS",
        18 => "IQ3_XXS",
        19 => "IQ1_S",
        20 => "IQ4_NL",
        21 => "IQ3_S",
        22 => "IQ2_S",
        23 => "IQ4_XS",
        29 => "IQ1_M",
        30 => "BF16",
        39 => "MXFP4",
        _ => return None,
    })
}

fn to_u32(v: u64) -> Option<u32> {
    u32::try_from(v).ok()
}

/// What a GGUF file says about itself. Reads the header, the metadata and the
/// tensor list only, never the weights; every length is checked against the
/// file's size, big strings and lists are skipped by seeking, and at most
/// `MAX_KV_PAIRS` entries are accepted, so a hostile file cannot make this
/// allocate much or run long.
pub fn read_gguf_info(path: &Path) -> anyhow::Result<GgufInfo> {
    let file = std::fs::File::open(path).with_context(|| format!("The file {} could not be opened", path.display()))?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        bail!("That is a folder, not a model file");
    }
    let len = meta.len();
    let mut r = Reader::new(file, len);
    if len < 4 || r.take(4)? != b"GGUF" {
        bail!(NOT_GGUF);
    }
    let version = r.u32().context(NOT_GGUF)?;
    if !(2..=3).contains(&version) {
        bail!("This GGUF file uses format version {version}, which this app cannot read (it reads versions 2 and 3)");
    }
    let tensor_count = r.u64()?;
    let kv_count = r.u64()?;
    if kv_count > MAX_KV_PAIRS || tensor_count > MAX_TENSORS {
        bail!("{DAMAGED} (it claims an impossible number of entries)");
    }

    let mut found: HashMap<String, Val> = HashMap::new();
    let mut has_chat_template = false;
    for _ in 0..kv_count {
        let klen = r.str_len()?;
        if klen > MAX_KEY_BYTES {
            bail!("{DAMAGED} (a name that is far too long)");
        }
        let key = String::from_utf8_lossy(r.take(klen as usize)?).into_owned();
        let ty = r.u32()?;
        if key == "tokenizer.chat_template" {
            has_chat_template = true;
            skip_value(&mut r, ty, 0)?;
        } else if wanted_key(&key) {
            let v = read_value(&mut r, ty, true)?;
            found.insert(key, v);
        } else {
            skip_value(&mut r, ty, 0)?;
        }
    }

    // The tensor list: names and shapes only. Parameters are the sum of the shapes.
    let mut params = 0u64;
    let mut max_offset = 0u64;
    let mut by_type: HashMap<u32, u64> = HashMap::new();
    for _ in 0..tensor_count {
        let n = r.str_len()?;
        r.skip(n)?;
        let dims = r.u32()?;
        if dims > 8 {
            bail!("{DAMAGED} (a tensor with too many dimensions)");
        }
        let mut elems = 1u64;
        for _ in 0..dims {
            elems = elems.saturating_mul(r.u64()?);
        }
        let ty = r.u32()?;
        let offset = r.u64()?;
        params = params.saturating_add(elems);
        max_offset = max_offset.max(offset);
        let slot = by_type.entry(ty).or_insert(0);
        *slot = slot.saturating_add(elems);
    }
    let alignment = match found.get("general.alignment") {
        Some(Val::Int(a)) if *a > 0 && a.is_power_of_two() && *a <= 1 << 20 => *a,
        _ => 32,
    };
    let data_start = r.pos.div_ceil(alignment).saturating_mul(alignment);
    if tensor_count > 0 && data_start.saturating_add(max_offset) >= len {
        bail!("{DAMAGED} (the file ends before the model's numbers do)");
    }

    let text = |k: &str| match found.get(k) {
        Some(Val::Text(t)) if !t.trim().is_empty() => Some(t.trim().to_string()),
        _ => None,
    };
    let Some(architecture) = text("general.architecture") else {
        bail!("This file does not say what kind of model it holds, so it is probably not a language model");
    };
    // Numbers sit under the model's own prefix ("qwen35.context_length").
    let number = |suffix: &str| -> Option<u32> {
        match found.get(&format!("{architecture}{suffix}")) {
            Some(Val::Int(v)) => to_u32(*v),
            // Some models list one value per layer: the biggest is the safe one.
            Some(Val::Ints(list)) => list.iter().copied().max().and_then(to_u32),
            _ => None,
        }
        .filter(|v| *v > 0)
    };
    let quant_label = match found.get("general.file_type") {
        Some(Val::Int(ft)) => file_type_label(*ft).map(str::to_string),
        _ => None,
    }
    .or_else(|| {
        by_type
            .iter()
            .max_by_key(|(ty, n)| (**n, std::cmp::Reverse(**ty)))
            .and_then(|(ty, _)| tensor_type_label(*ty))
            .map(str::to_string)
    })
    .unwrap_or_else(|| "unknown".to_string());

    Ok(GgufInfo {
        name: text("general.name"),
        params: Some(params).filter(|p| *p > 0),
        context_length: number(".context_length"),
        block_count: number(".block_count"),
        embedding_length: number(".embedding_length"),
        head_count: number(".attention.head_count"),
        head_count_kv: number(".attention.head_count_kv"),
        quant_label,
        has_chat_template,
        license: text("general.license"),
        size_bytes: len,
        architecture,
    })
}

// ---------------------------------------------------------------------------
// Hugging Face links

fn is_plain_part(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Percent-decode one path segment; None for bad escapes or non-UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

const LINK_HELP: &str = "Paste the link to one model file on Hugging Face (open the file there and copy its address), or write it as organization/repository/file.gguf";

/// Read a Hugging Face file link: `https://huggingface.co/<org>/<repo>/resolve/<rev>/<file>.gguf`,
/// the same with `/blob/`, or `<org>/<repo>/<file>.gguf`. The host must be exactly
/// huggingface.co; the file must end in .gguf; no ".." anywhere.
pub fn parse_hf_link(text: &str) -> anyhow::Result<HfFileRef> {
    let text = text.trim();
    if text.is_empty() {
        bail!("Paste a Hugging Face link first. {LINK_HELP}");
    }
    // The address parser quietly resolves "a/../b", so look for dot segments first.
    if text
        .to_ascii_lowercase()
        .replace("%2e", ".")
        .split(['/', '\\', '?', '#'])
        .any(|part| part == ".." || part == ".")
    {
        bail!("That link has \"..\" in it, which is not allowed. {LINK_HELP}");
    }
    // A link copied without "https://" ("huggingface.co/org/repo/resolve/...").
    let with_scheme;
    let text = if text.get(..15).is_some_and(|h| h.eq_ignore_ascii_case("huggingface.co/")) {
        with_scheme = format!("https://{text}");
        with_scheme.as_str()
    } else {
        text
    };
    let segments: Vec<String> = if text.contains("://") {
        let url = url::Url::parse(text).map_err(|_| anyhow!("That does not look like a web link. {LINK_HELP}"))?;
        if url.scheme() != "https" {
            bail!("Only https links are accepted. {LINK_HELP}");
        }
        if url.host_str() != Some("huggingface.co") || url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
            bail!("Only links on huggingface.co are accepted. {LINK_HELP}");
        }
        let raw: Vec<&str> = url.path_segments().map(|s| s.collect()).unwrap_or_default();
        let mut out = Vec::new();
        for s in raw {
            out.push(percent_decode(s).ok_or_else(|| anyhow!("That link has a broken character in it. {LINK_HELP}"))?);
        }
        // org / repo / resolve|blob / revision / file...
        if out.len() < 5 || !matches!(out[2].as_str(), "resolve" | "blob") {
            bail!("That link does not point to one model file. {LINK_HELP}");
        }
        out.drain(2..4);
        out
    } else {
        text.split('/').map(str::to_string).collect()
    };
    if segments.len() < 3 {
        bail!("That does not name a file inside a repository. {LINK_HELP}");
    }
    let (org, repo) = (&segments[0], &segments[1]);
    let file_parts = &segments[2..];
    if !is_plain_part(org) || !is_plain_part(repo) {
        bail!("That repository name has characters Hugging Face does not use. {LINK_HELP}");
    }
    for part in file_parts {
        if part.is_empty() || part == "." || part == ".." || part.contains(['/', '\\', '?', '#', '%']) || part.chars().any(char::is_control) {
            bail!("That file path is not valid. {LINK_HELP}");
        }
    }
    let file = file_parts.join("/");
    if !file.to_ascii_lowercase().ends_with(".gguf") {
        bail!("That is not a .gguf file. This app runs models saved as .gguf files");
    }
    Ok(HfFileRef { repo: format!("{org}/{repo}"), file })
}

// ---------------------------------------------------------------------------
// Entries, ids, names

/// Bits per weight for a quant label (a rough figure, used for estimates only).
fn bits_for(label: &str) -> f32 {
    let l = label.to_ascii_uppercase();
    if l.starts_with("F32") {
        32.0
    } else if l.starts_with("F16") || l.starts_with("BF16") {
        16.0
    } else if l.starts_with("Q8") {
        8.5
    } else if l.starts_with("Q6") {
        6.6
    } else if l.starts_with("Q5") {
        5.7
    } else if l.starts_with("Q4") {
        4.8
    } else if l.starts_with("Q3") {
        3.9
    } else if l.starts_with("Q2") {
        3.0
    } else if l.starts_with("IQ") {
        3.0
    } else {
        5.0
    }
}

/// KV cache cost per token, estimated as full attention on every layer:
/// 2 (keys and values) x kv heads x head size x 2 bytes x layers. Missing
/// numbers fall back to cautious values.
fn kv_bytes_per_token(info: &GgufInfo) -> u64 {
    let (Some(blocks), Some(emb)) = (info.block_count, info.embedding_length) else {
        // Nothing known about the shape: scale with the file (a 4 GB model is about 160 KB a token).
        return (info.size_bytes / 25_000).max(32 * 1024);
    };
    let heads = info.head_count.unwrap_or_else(|| (emb / 128).max(1)).max(1);
    let kv_heads = info.head_count_kv.unwrap_or(heads).max(1);
    let head_dim = u64::from(emb / heads).max(1);
    // Saturating: the numbers come from the file, and a hostile one must not wrap
    // around to a tiny cost (a too-big model would then look like it fits).
    [u64::from(kv_heads), head_dim, 2, u64::from(blocks)].into_iter().fold(2u64, u64::saturating_mul)
}

/// The catalog entry for an added model, so the picker, the model list and the
/// X-ray treat it like any other. A file on this Mac carries its path in
/// `files[0].local_path`; a downloaded one lives at `<models>/<id>/<file>`.
pub fn to_entry(m: &CustomModel) -> ModelEntry {
    let info = &m.info;
    let params_b = match info.params {
        Some(p) => p as f32 / 1e9,
        None => info.size_bytes as f32 * 8.0 / bits_for(&info.quant_label) / 1e9,
    }
    .max(0.01);
    let (hf_repo, hf_file, local_path) = match &m.source {
        CustomSource::File { path } => {
            let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "model.gguf".into());
            ("added/by-you".to_string(), name, Some(path.clone()))
        }
        CustomSource::HuggingFace { repo, file } => (repo.clone(), file.clone(), None),
    };
    let license_id = info.license.clone().unwrap_or_else(|| "unknown".to_string());
    ModelEntry {
        id: m.id.clone(),
        name: m.name.clone(),
        family: info.architecture.clone(),
        vendor: "You".to_string(),
        params_b,
        active_params_b: None,
        context_max: info.context_length.unwrap_or(4096).clamp(512, 1 << 24),
        kv: KvSpec { bytes_per_token: kv_bytes_per_token(info), ..KvSpec::default() },
        capabilities: vec![Capability::Chat, Capability::Code],
        quality: m.quality,
        license: License {
            id: license_id.clone(),
            name: if info.license.is_some() { license_id } else { "Unknown license".to_string() },
            url: "https://huggingface.co/docs/hub/repositories-licenses".to_string(),
            commercial_use: true,
            notes: Some("You added this model, so check its license yourself before using it commercially.".to_string()),
        },
        files: vec![ModelFile {
            quant: info.quant_label.clone(),
            bits: bits_for(&info.quant_label),
            size_bytes: info.size_bytes,
            hf_repo,
            hf_file,
            sha256: None,
            local_path,
        }],
        mmproj: None,
        roles: Vec::new(),
        curated: true,
        thinking_toggle: false,
        released: None,
        sources: vec![ADDED_BY_YOU.to_string()],
    }
}

/// Quality scores for a model of `params_b` billion parameters: each score is
/// interpolated against the log of the size over the built-in curated models.
/// Vision is 0 (an added model has no image projector).
pub fn estimate_quality(params_b: f32, catalog: &Catalog) -> Quality {
    let x = f64::from(params_b.max(0.01)).ln();
    let points = |pick: fn(&Quality) -> f32| -> Vec<(f64, f64)> {
        let mut pts: Vec<(f64, f64)> = catalog
            .curated()
            .filter(|m| !is_custom_id(&m.id) && !m.is_router_only())
            .filter(|m| pick(&m.quality) > 0.0)
            .map(|m| (f64::from(m.params_b.max(0.01)).ln(), f64::from(pick(&m.quality))))
            .collect();
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Models of the same size: one point, their average.
        let mut merged: Vec<(f64, f64, f64)> = Vec::new();
        for (px, py) in pts {
            match merged.last_mut() {
                Some(last) if (last.0 - px).abs() < 1e-9 => {
                    last.1 += py;
                    last.2 += 1.0;
                }
                _ => merged.push((px, py, 1.0)),
            }
        }
        merged.into_iter().map(|(px, sum, n)| (px, sum / n)).collect()
    };
    let at = |pts: Vec<(f64, f64)>| -> f32 {
        let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return 0.0 };
        let v = if x <= first.0 {
            first.1
        } else if x >= last.0 {
            last.1
        } else {
            let i = pts.windows(2).position(|w| x >= w[0].0 && x <= w[1].0).unwrap_or(0);
            let (a, b) = (pts[i], pts[i + 1]);
            a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0)
        };
        (v as f32).clamp(0.0, 100.0)
    };
    Quality {
        general: at(points(|q| q.general)),
        coding: at(points(|q| q.coding)),
        tool_use: at(points(|q| q.tool_use)),
        reasoning: at(points(|q| q.reasoning)),
        vision: 0.0,
        long_context: at(points(|q| q.long_context)),
    }
}

/// Lowercase letters and digits joined by single dashes, at most `max` characters.
fn slug(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= max {
            break;
        }
    }
    out.trim_matches('-').to_string()
}

/// The file name without its folder and ".gguf" ("sub/My-Model-Q4_K_M.gguf" -> "My-Model-Q4_K_M").
fn file_stem(file: &str) -> String {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".gguf") { name[..name.len() - 5].to_string() } else { name.to_string() }
}

/// Stable id for a source: "my-<name>-<6 hex of the source>". The same file or
/// link always gets the same id, so a stopped download resumes where it stopped.
pub fn custom_id(source: &CustomSource) -> String {
    let (stem, key) = match source {
        CustomSource::File { path } => (file_stem(path), format!("file:{path}")),
        CustomSource::HuggingFace { repo, file } => (file_stem(file), format!("hf:{repo}/{file}")),
    };
    let digest = hex::encode(Sha256::digest(key.as_bytes()));
    let slug = slug(&stem, 48);
    let slug = if slug.is_empty() { "model".to_string() } else { slug };
    format!("{CUSTOM_ID_PREFIX}{slug}-{}", &digest[..6])
}

/// A readable default name: the model's own name when it has one, else the file name.
pub fn suggested_name(info: &GgufInfo, source: &CustomSource) -> String {
    let raw = info.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| match source {
        CustomSource::File { path } => file_stem(path),
        CustomSource::HuggingFace { file, .. } => file_stem(file),
    });
    let raw = raw.trim();
    let name: String = raw.chars().take(MAX_NAME_CHARS).collect();
    if name.is_empty() { "My model".to_string() } else { name }
}

/// A name the user typed: trimmed, 1 to 80 characters.
pub fn clean_name(name: &str) -> anyhow::Result<String> {
    let name = name.trim();
    let n = name.chars().count();
    if n == 0 {
        bail!("Give the model a name");
    }
    if n > MAX_NAME_CHARS {
        bail!("The name can be at most {MAX_NAME_CHARS} characters (it is {n})");
    }
    if name.chars().any(char::is_control) {
        bail!("The name cannot contain control characters");
    }
    Ok(name.to_string())
}

/// Guess "Q4_K_M" and a size like "7B" from a file name, for a link we have not downloaded.
pub fn guess_from_file_name(file: &str) -> (String, Option<u64>) {
    let stem = file_stem(file).to_ascii_uppercase();
    let parts: Vec<&str> = stem.split(['-', '.', ' ']).collect();
    let mut quant = String::from("unknown");
    // "Q4_K_M", "IQ3_XS", "F16", "BF16", "Q8_0" are one piece when split on '-' and '.'.
    for p in &parts {
        let looks = (p.starts_with('Q') || p.starts_with("IQ")) && p.chars().any(|c| c.is_ascii_digit())
            || matches!(*p, "F16" | "BF16" | "F32");
        if looks && p.len() <= 8 {
            quant = (*p).to_string();
        }
    }
    let mut params = None;
    for p in &parts {
        if let Some(num) = p.strip_suffix('B').filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            params = num.parse::<u64>().ok().map(|b| b * 1_000_000_000);
        }
    }
    (quant, params)
}

// ---------------------------------------------------------------------------
// The saved list

const STORE_SCHEMA: u32 = 1;

#[derive(Serialize, Deserialize)]
struct StoreFile {
    schema_version: u32,
    models: Vec<CustomModel>,
}

/// The models the user added, saved at `<data>/custom-models.json`.
#[derive(Debug, Clone, Default)]
pub struct CustomStore {
    path: PathBuf,
    pub models: Vec<CustomModel>,
}

impl CustomStore {
    /// Load the saved list. A file that cannot be read or fails the checks is
    /// moved aside (`custom-models.corrupt-<time>.json`) and the list starts empty.
    pub fn load(path: &Path) -> CustomStore {
        let empty = CustomStore { path: path.to_path_buf(), models: Vec::new() };
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(_) => return empty,
        };
        let parsed = serde_json::from_str::<StoreFile>(&text)
            .map_err(|e| anyhow!("{e}"))
            .and_then(|f| {
                if f.schema_version > STORE_SCHEMA {
                    bail!("made by a newer version of the app");
                }
                CustomStore::validate(&f.models)?;
                Ok(f.models)
            });
        match parsed {
            Ok(models) => CustomStore { path: path.to_path_buf(), models },
            Err(e) => {
                let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let aside = path.with_file_name(format!("custom-models.corrupt-{secs}.json"));
                tracing::warn!("custom-models.json could not be used ({e}); moving it to {}", aside.display());
                if std::fs::rename(path, &aside).is_err() {
                    let _ = std::fs::remove_file(path);
                }
                empty
            }
        }
    }

    /// At most 50 models, unique ids that start with "my-", names of 1 to 80 characters.
    pub fn validate(models: &[CustomModel]) -> anyhow::Result<()> {
        if models.len() > MAX_CUSTOM_MODELS {
            bail!("You can add at most {MAX_CUSTOM_MODELS} models of your own (there are {})", models.len());
        }
        let mut seen = HashSet::new();
        for m in models {
            if !is_custom_id(&m.id) || m.id.len() > 80 || !m.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.')) {
                bail!("{:?} is not a valid id for a model you added", m.id);
            }
            if !seen.insert(m.id.as_str()) {
                bail!("two of your models have the id {}", m.id);
            }
            let n = m.name.trim().chars().count();
            if n == 0 || n > MAX_NAME_CHARS {
                bail!("the name of {} must be 1 to {MAX_NAME_CHARS} characters", m.id);
            }
        }
        Ok(())
    }

    /// Check, then write atomically (temp file and rename).
    pub fn save(&self) -> anyhow::Result<()> {
        use std::io::Write;
        CustomStore::validate(&self.models)?;
        let path = &self.path;
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let json = serde_json::to_vec_pretty(&StoreFile { schema_version: STORE_SCHEMA, models: self.models.clone() })?;
        let tmp = dir.join(format!(".custom-models.tmp-{}", std::process::id()));
        let result = (|| -> anyhow::Result<()> {
            let mut f = std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
            f.write_all(&json)?;
            f.sync_all()?;
            std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }

    pub fn get(&self, id: &str) -> Option<&CustomModel> {
        self.models.iter().find(|m| m.id == id)
    }

    /// The model already added from this source, if any.
    pub fn from_source(&self, source: &CustomSource) -> Option<&CustomModel> {
        self.models.iter().find(|m| m.source == *source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_and_plain() {
        let s = CustomSource::HuggingFace { repo: "a/b".into(), file: "dir/My Model-Q4_K_M.gguf".into() };
        let id = custom_id(&s);
        assert_eq!(id, custom_id(&s));
        assert!(id.starts_with("my-my-model-q4-k-m-"), "{id}");
        assert!(id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
        let other = CustomSource::File { path: "/x/y.gguf".into() };
        assert_ne!(custom_id(&s), custom_id(&other));
    }

    #[test]
    fn names_are_checked() {
        assert!(clean_name("  ").is_err());
        assert!(clean_name(&"x".repeat(81)).is_err());
        assert_eq!(clean_name("  Hi there ").unwrap(), "Hi there");
    }

    #[test]
    fn absurd_shape_numbers_do_not_overflow_the_memory_math() {
        let info = GgufInfo {
            architecture: "llama".into(),
            name: None,
            params: Some(1_000_000_000),
            context_length: Some(u32::MAX),
            block_count: Some(u32::MAX),
            embedding_length: Some(u32::MAX),
            head_count: Some(1),
            head_count_kv: Some(u32::MAX),
            quant_label: "Q4_K_M".into(),
            has_chat_template: true,
            license: None,
            size_bytes: 1 << 30,
        };
        assert_eq!(kv_bytes_per_token(&info), u64::MAX);
        let m = CustomModel {
            id: "my-x-abcdef".into(),
            name: "X".into(),
            source: CustomSource::File { path: "/x.gguf".into() },
            info,
            quality: Quality::default(),
            quality_estimated: true,
            added: String::new(),
            tested: None,
        };
        let entry = to_entry(&m);
        let need = crate::memory::kv_bytes(&entry.kv, 4096, 1);
        assert_eq!(need, u64::MAX, "saturates, so the model never counts as fitting");
    }

    #[test]
    fn guesses_from_file_names() {
        assert_eq!(guess_from_file_name("Foo-7B-Instruct-Q4_K_M.gguf"), ("Q4_K_M".to_string(), Some(7_000_000_000)));
        assert_eq!(guess_from_file_name("model.gguf").0, "unknown");
    }
}
