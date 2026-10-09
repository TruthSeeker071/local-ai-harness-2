//! Files the app keeps or reads for the UI: conversations (stored opaquely as
//! `<data_dir>/conversations/<id>.json`), attachments and small JSON files.

use anyhow::{anyhow, bail, Context};
use base64::Engine;
use serde::Serialize;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Largest text attachment.
pub const MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;
/// Largest image attachment.
pub const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

/// Stream and conversation ids: `[A-Za-z0-9_-]{1,64}`.
pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn check_id(id: &str) -> anyhow::Result<()> {
    if valid_id(id) { Ok(()) } else { bail!("invalid id {id:?}: use 1-64 letters, digits, '_' or '-'") }
}

/// Write `bytes` to `path` through a temporary file in the same folder, so a
/// crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let dir = path.parent().ok_or_else(|| anyhow!("{} has no parent folder", path.display()))?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| {
        let _ = std::fs::remove_file(&tmp);
        format!("saving {}", path.display())
    })
}

/// Write `value` as pretty JSON, atomically.
pub fn write_json(path: &Path, value: &impl Serialize) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec_pretty(value).context("encoding JSON")?;
    write_atomic(path, &bytes)
}

/// One row of `list_conversations`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConversationSummary {
    pub id: String,
    pub title: String,
    /// As the UI stored it (milliseconds since the epoch).
    pub updated: Value,
}

/// Conversations stored as `<root>/<id>.json`. The UI owns the JSON shape;
/// only `title` and `updated` are read here.
pub struct Conversations {
    root: PathBuf,
}

impl Conversations {
    pub fn new(root: PathBuf) -> Conversations {
        Conversations { root }
    }

    fn path(&self, id: &str) -> anyhow::Result<PathBuf> {
        check_id(id)?;
        Ok(self.root.join(format!("{id}.json")))
    }

    /// Every readable conversation, newest first. Unreadable files are skipped.
    pub fn list(&self) -> anyhow::Result<Vec<ConversationSummary>> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", self.root.display())),
        };
        let mut rows = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".json"))
                .filter(|id| valid_id(id))
            else {
                continue;
            };
            let data: Value = match std::fs::read(&path).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice(&b)?)) {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(path = %path.display(), "skipping an unreadable conversation: {e:#}");
                    continue;
                }
            };
            let title = data.get("title").and_then(Value::as_str).unwrap_or("Untitled").to_string();
            let updated = data.get("updated").cloned().unwrap_or(Value::Null);
            rows.push(ConversationSummary { id: id.to_string(), title, updated });
        }
        rows.sort_by(|a, b| sort_key(&b.updated).total_cmp(&sort_key(&a.updated)).then_with(|| a.id.cmp(&b.id)));
        Ok(rows)
    }

    /// The stored JSON, or None when there is no such conversation.
    pub fn load(&self, id: &str) -> anyhow::Result<Option<Value>> {
        let path = self.path(id)?;
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display()))?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    pub fn save(&self, id: &str, data: &Value) -> anyhow::Result<()> {
        if !data.is_object() {
            bail!("a conversation must be a JSON object");
        }
        write_json(&self.path(id)?, data)
    }

    /// Delete a conversation; a missing one is not an error.
    pub fn delete(&self, id: &str) -> anyhow::Result<()> {
        let path = self.path(id)?;
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| format!("deleting {}", path.display())),
            _ => Ok(()),
        }
    }
}

/// `updated` as a number for sorting: a number as is, a numeric string parsed,
/// anything else oldest.
fn sort_key(updated: &Value) -> f64 {
    match updated {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// Result of `read_attachment`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attachment {
    pub name: String,
    /// "text" or "image".
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
    /// Size of the file on disk.
    pub bytes: u64,
}

/// Image types the engine can take, by extension.
fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn mb(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

/// Read a dropped or picked file: images (png, jpeg, gif, webp) up to 20 MB as
/// base64, other files up to 2 MB as UTF-8 text (invalid bytes replaced).
/// Binary files, folders and larger files are refused with a plain message.
pub fn read_attachment(path: &Path) -> anyhow::Result<Attachment> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    let meta = std::fs::metadata(path).with_context(|| format!("{name} could not be opened"))?;
    if !meta.is_file() {
        bail!("{name} is not a file");
    }
    let size = meta.len();
    if let Some(mime) = image_mime(path) {
        if size > MAX_IMAGE_BYTES {
            bail!("{name} is too large to attach ({} MB; images can be up to {} MB)", mb(size), mb(MAX_IMAGE_BYTES));
        }
        let bytes = read_capped(path, MAX_IMAGE_BYTES).with_context(|| format!("{name} could not be read"))?;
        return Ok(Attachment {
            name,
            kind: "image",
            text: None,
            mime: Some(mime),
            base64: Some(base64::engine::general_purpose::STANDARD.encode(&bytes)),
            bytes: size,
        });
    }
    if size > MAX_TEXT_BYTES {
        bail!("{name} is too large to attach ({} MB; text files can be up to {} MB)", mb(size), mb(MAX_TEXT_BYTES));
    }
    let bytes = read_capped(path, MAX_TEXT_BYTES).with_context(|| format!("{name} could not be read"))?;
    if looks_binary(&bytes) {
        bail!("{name} is not a text file or a supported image (png, jpeg, gif, webp)");
    }
    Ok(Attachment {
        name,
        kind: "text",
        text: Some(String::from_utf8_lossy(&bytes).into_owned()),
        mime: None,
        base64: None,
        bytes: size,
    })
}

/// Read at most `cap` bytes; a file that grew past the cap is refused.
fn read_capped(path: &Path, cap: u64) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        bail!("the file is larger than {} MB", mb(cap));
    }
    Ok(bytes)
}

/// NUL bytes in the first 8 KB mean a binary file (the heuristic git uses).
fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|&b| b == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ids_are_plain_names_only() {
        assert!(valid_id("0b5f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5b"));
        assert!(valid_id("a_B-9"));
        for bad in ["", "../x", "a/b", "a.b", "a b", &"x".repeat(65), "caf\u{e9}"] {
            assert!(!valid_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn conversations_round_trip_and_list_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let c = Conversations::new(dir.path().join("conversations"));
        assert_eq!(c.list().unwrap(), vec![]);
        assert_eq!(c.load("a").unwrap(), None);

        c.save("old", &json!({"version": 1, "title": "Old", "updated": 1000, "messages": []})).unwrap();
        c.save("new", &json!({"version": 1, "title": "New", "updated": 2000, "messages": [{"x": 1}]})).unwrap();
        c.save("str", &json!({"title": "Text date", "updated": "1500"})).unwrap();
        std::fs::write(dir.path().join("conversations/broken.json"), b"{not json").unwrap();
        std::fs::write(dir.path().join("conversations/notes.txt"), b"ignored").unwrap();

        let ids: Vec<_> = c.list().unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["new", "str", "old"]);
        let rows = c.list().unwrap();
        assert_eq!(rows[0].title, "New");
        assert_eq!(rows[0].updated, json!(2000));
        assert_eq!(c.load("new").unwrap().unwrap()["messages"][0]["x"], 1);

        c.delete("new").unwrap();
        c.delete("new").unwrap();
        assert_eq!(c.load("new").unwrap(), None);
    }

    #[test]
    fn conversation_ids_cannot_escape_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let c = Conversations::new(dir.path().join("conversations"));
        assert!(c.save("../evil", &json!({})).is_err());
        assert!(c.load("../../etc/passwd").is_err());
        assert!(c.delete("a/b").is_err());
        assert!(c.save("ok", &json!([1, 2])).is_err(), "must be an object");
    }

    #[test]
    fn attachments_read_text_and_images_and_refuse_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("notes.md");
        std::fs::write(&text, "hello \u{e9}\n").unwrap();
        let a = read_attachment(&text).unwrap();
        assert_eq!((a.kind, a.text.as_deref(), a.bytes), ("text", Some("hello \u{e9}\n"), 9));
        let v = serde_json::to_value(&a).unwrap();
        assert!(v.get("base64").is_none() && v.get("mime").is_none());

        let png = dir.path().join("shot.PNG");
        std::fs::write(&png, [0x89, b'P', b'N', b'G', 0, 1]).unwrap();
        let a = read_attachment(&png).unwrap();
        assert_eq!((a.kind, a.mime), ("image", Some("image/png")));
        assert_eq!(a.base64.as_deref(), Some("iVBORwAB"));

        let bin = dir.path().join("app.bin");
        std::fs::write(&bin, [1u8, 0, 2, 3]).unwrap();
        assert!(read_attachment(&bin).unwrap_err().to_string().contains("not a text file"));

        let big = dir.path().join("big.txt");
        std::fs::File::create(&big).unwrap().set_len(MAX_TEXT_BYTES + 1).unwrap();
        assert!(read_attachment(&big).unwrap_err().to_string().contains("too large"));

        assert!(read_attachment(dir.path()).is_err(), "folders are refused");
        assert!(read_attachment(&dir.path().join("missing.txt")).is_err());
    }

    #[test]
    fn atomic_writes_leave_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/e2e-result.json");
        write_json(&path, &json!({"ok": true})).unwrap();
        write_json(&path, &json!({"ok": false})).unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v, json!({"ok": false}));
        assert_eq!(std::fs::read_dir(dir.path().join("sub")).unwrap().count(), 1);
    }
}
