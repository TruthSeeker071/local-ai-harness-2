//! The GGUF header reader: the real 2B model (fast), a small made-up model, and
//! hostile files. None of them may panic or allocate anything big.

mod harness_support;

use harness_core::custom::{read_gguf_info, MAX_KV_PAIRS};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// Remembers the biggest single allocation any test in this binary asked for.
struct Tracking;
static BIGGEST: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BIGGEST.fetch_max(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        BIGGEST.fetch_max(new_size, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}
#[global_allocator]
static A: Tracking = Tracking;

/// No single allocation above 4 MB (the reader's window is 256 KB).
fn assert_small_allocations() {
    let biggest = BIGGEST.load(Ordering::Relaxed);
    assert!(biggest < 4 << 20, "a {biggest} byte allocation");
}

// ---------- a tiny GGUF builder ----------

fn put_str(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u64).to_le_bytes());
    out.extend(s.as_bytes());
}

#[derive(Default)]
struct Gguf {
    kv: Vec<u8>,
    n_kv: u64,
    tensors: Vec<u8>,
    n_tensors: u64,
}

impl Gguf {
    fn string(&mut self, key: &str, value: &str) {
        put_str(&mut self.kv, key);
        self.kv.extend(8u32.to_le_bytes());
        put_str(&mut self.kv, value);
        self.n_kv += 1;
    }
    fn u32(&mut self, key: &str, value: u32) {
        put_str(&mut self.kv, key);
        self.kv.extend(4u32.to_le_bytes());
        self.kv.extend(value.to_le_bytes());
        self.n_kv += 1;
    }
    fn u32_list(&mut self, key: &str, values: &[u32]) {
        put_str(&mut self.kv, key);
        self.kv.extend(9u32.to_le_bytes());
        self.kv.extend(4u32.to_le_bytes());
        self.kv.extend((values.len() as u64).to_le_bytes());
        for v in values {
            self.kv.extend(v.to_le_bytes());
        }
        self.n_kv += 1;
    }
    fn string_list(&mut self, key: &str, values: &[&str]) {
        put_str(&mut self.kv, key);
        self.kv.extend(9u32.to_le_bytes());
        self.kv.extend(8u32.to_le_bytes());
        self.kv.extend((values.len() as u64).to_le_bytes());
        for v in values {
            put_str(&mut self.kv, v);
        }
        self.n_kv += 1;
    }
    fn tensor(&mut self, name: &str, dims: &[u64], ty: u32, offset: u64) {
        put_str(&mut self.tensors, name);
        self.tensors.extend((dims.len() as u32).to_le_bytes());
        for d in dims {
            self.tensors.extend(d.to_le_bytes());
        }
        self.tensors.extend(ty.to_le_bytes());
        self.tensors.extend(offset.to_le_bytes());
        self.n_tensors += 1;
    }
    /// Header, metadata, tensor list, padding to 32 and `data` bytes of weights.
    fn bytes(&self, data: usize) -> Vec<u8> {
        let mut out = b"GGUF".to_vec();
        out.extend(3u32.to_le_bytes());
        out.extend(self.n_tensors.to_le_bytes());
        out.extend(self.n_kv.to_le_bytes());
        out.extend(&self.kv);
        out.extend(&self.tensors);
        while out.len() % 32 != 0 {
            out.push(0);
        }
        out.extend(std::iter::repeat_n(7u8, data));
        out
    }
}

fn small_model() -> Gguf {
    let mut g = Gguf::default();
    g.string("general.architecture", "llama");
    g.string("general.name", "Tiny Test");
    g.string("general.license", "mit");
    g.u32("general.file_type", 15);
    g.u32("llama.context_length", 2048);
    g.u32("llama.block_count", 2);
    g.u32("llama.embedding_length", 64);
    g.u32("llama.attention.head_count", 4);
    g.u32_list("llama.attention.head_count_kv", &[2, 2]);
    g.string("tokenizer.chat_template", "{{ messages }}");
    g.string_list("tokenizer.ggml.tokens", &["a", "b", "c"]);
    g.tensor("w", &[64, 64], 12, 0);
    g.tensor("v", &[64], 0, 128);
    g
}

fn write(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.path().join(name);
    std::fs::File::create(&p).unwrap().write_all(bytes).unwrap();
    p
}

// ---------- the real model ----------

#[test]
fn real_2b_model_is_read_fast() {
    let Some(path) = harness_support::dev_model() else {
        eprintln!("note: dev model not found, skipping");
        return;
    };
    // The first read may fill the file cache; time the second.
    let first = read_gguf_info(&path).unwrap();
    let started = Instant::now();
    let info = read_gguf_info(&path).unwrap();
    let took = started.elapsed();
    assert_eq!(info, first);
    assert!(info.architecture.starts_with("qwen"), "{}", info.architecture);
    assert!(info.context_length.is_some_and(|c| c >= 4096), "{:?}", info.context_length);
    assert!(info.block_count.is_some_and(|b| b >= 10), "{:?}", info.block_count);
    assert!(info.has_chat_template);
    assert_eq!(info.quant_label, "Q4_K_M");
    assert!(info.params.is_some_and(|p| p > 1_000_000_000 && p < 4_000_000_000), "{:?}", info.params);
    assert_eq!(info.size_bytes, std::fs::metadata(&path).unwrap().len());
    assert!(took.as_millis() < 50, "reading the header took {took:?}");
    assert_small_allocations();
}

// ---------- a made-up small model ----------

#[test]
fn small_model_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "tiny.gguf", &small_model().bytes(256));
    let info = read_gguf_info(&path).unwrap();
    assert_eq!(info.architecture, "llama");
    assert_eq!(info.name.as_deref(), Some("Tiny Test"));
    assert_eq!(info.license.as_deref(), Some("mit"));
    assert_eq!(info.quant_label, "Q4_K_M");
    assert_eq!(info.context_length, Some(2048));
    assert_eq!(info.block_count, Some(2));
    assert_eq!(info.embedding_length, Some(64));
    assert_eq!(info.head_count, Some(4));
    assert_eq!(info.head_count_kv, Some(2));
    assert!(info.has_chat_template);
    assert_eq!(info.params, Some(64 * 64 + 64));
}

#[test]
fn quant_label_falls_back_to_the_tensors() {
    let mut g = Gguf::default();
    g.string("general.architecture", "llama");
    g.tensor("w", &[64, 64], 8, 0);
    let dir = tempfile::tempdir().unwrap();
    let info = read_gguf_info(&write(&dir, "q8.gguf", &g.bytes(64))).unwrap();
    assert_eq!(info.quant_label, "Q8_0");
    assert!(!info.has_chat_template);
    assert_eq!(info.license, None);
}

// ---------- hostile files ----------

fn must_fail(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> String {
    let started = Instant::now();
    let err = read_gguf_info(&write(dir, name, bytes)).expect_err(name);
    assert!(started.elapsed().as_millis() < 500, "{name} took {:?}", started.elapsed());
    assert_small_allocations();
    format!("{err:#}")
}

#[test]
fn not_a_gguf_file_is_said_plainly() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(must_fail(&dir, "text.gguf", b"hello, this is a text file"), "This is not a GGUF model file");
    assert_eq!(must_fail(&dir, "empty.gguf", b""), "This is not a GGUF model file");
    assert_eq!(must_fail(&dir, "short.gguf", b"GG"), "This is not a GGUF model file");
    let mut wrong = small_model().bytes(256);
    wrong[0] = b'X';
    assert_eq!(must_fail(&dir, "magic.gguf", &wrong), "This is not a GGUF model file");
    assert!(read_gguf_info(dir.path()).is_err(), "a folder");
    assert!(read_gguf_info(&dir.path().join("missing.gguf")).is_err());
}

#[test]
fn truncated_files_are_refused_at_every_length() {
    let dir = tempfile::tempdir().unwrap();
    let full = small_model().bytes(256);
    // The second tensor starts 128 bytes into the weights: any cut before that must be caught.
    let must_catch = full.len() - 256 + 128;
    for cut in (0..=must_catch).step_by(7) {
        let msg = must_fail(&dir, "cut.gguf", &full[..cut]);
        assert!(msg.contains("GGUF"), "{cut}: {msg}");
    }
    // Header and metadata intact, weights cut off: caught by the tensor offsets.
    let header_only = small_model().bytes(0);
    assert!(must_fail(&dir, "nodata.gguf", &header_only).contains("damaged"));
}

#[test]
fn old_and_new_versions_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = small_model().bytes(256);
    v[4..8].copy_from_slice(&1u32.to_le_bytes());
    assert!(must_fail(&dir, "v1.gguf", &v).contains("version 1"));
    v[4..8].copy_from_slice(&9u32.to_le_bytes());
    assert!(must_fail(&dir, "v9.gguf", &v).contains("version 9"));
}

#[test]
fn absurd_counts_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = small_model().bytes(256);
    v[16..24].copy_from_slice(&(MAX_KV_PAIRS + 1).to_le_bytes());
    assert!(must_fail(&dir, "kv.gguf", &v).contains("damaged"));
    v[16..24].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(must_fail(&dir, "kvmax.gguf", &v).contains("damaged"));
    let mut v = small_model().bytes(256);
    v[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(must_fail(&dir, "tensors.gguf", &v).contains("damaged"));
    // Many entries declared, none present.
    let mut v = small_model().bytes(256);
    v[16..24].copy_from_slice(&MAX_KV_PAIRS.to_le_bytes());
    assert!(must_fail(&dir, "kvmissing.gguf", &v).contains("damaged"));
}

fn header(n_kv: u64) -> Vec<u8> {
    let mut out = b"GGUF".to_vec();
    out.extend(3u32.to_le_bytes());
    out.extend(0u64.to_le_bytes());
    out.extend(n_kv.to_le_bytes());
    out
}

#[test]
fn a_one_gigabyte_string_in_a_one_kilobyte_file() {
    let dir = tempfile::tempdir().unwrap();
    // A wanted key whose text claims 1 GB.
    let mut f = header(1);
    put_str(&mut f, "general.architecture");
    f.extend(8u32.to_le_bytes());
    f.extend((1u64 << 30).to_le_bytes());
    f.resize(1024, b'x');
    assert!(must_fail(&dir, "bigstr.gguf", &f).contains("damaged"));
    // An unwanted key, and a chat template, claiming 1 GB.
    for key in ["some.other.key", "tokenizer.chat_template"] {
        let mut f = header(1);
        put_str(&mut f, key);
        f.extend(8u32.to_le_bytes());
        f.extend((1u64 << 30).to_le_bytes());
        f.resize(1024, b'x');
        assert!(must_fail(&dir, "bigstr2.gguf", &f).contains("damaged"), "{key}");
    }
    // A key name claiming 1 GB.
    let mut f = header(1);
    f.extend((1u64 << 30).to_le_bytes());
    f.resize(1024, b'x');
    assert!(must_fail(&dir, "bigkey.gguf", &f).contains("damaged"));
}

#[test]
fn absurd_lists_are_refused_without_allocating() {
    let dir = tempfile::tempdir().unwrap();
    for (key, elem) in [("general.architecture", 4u32), ("x.y", 4), ("x.y", 8), ("x.y", 9), ("tokenizer.ggml.tokens", 8)] {
        for count in [1u64 << 40, u64::MAX, 1 << 28] {
            let mut f = header(1);
            put_str(&mut f, key);
            f.extend(9u32.to_le_bytes());
            f.extend(elem.to_le_bytes());
            f.extend(count.to_le_bytes());
            f.resize(1024, 0);
            must_fail(&dir, "biglist.gguf", &f);
        }
    }
    // An unknown value type.
    let mut f = header(1);
    put_str(&mut f, "x.y");
    f.extend(99u32.to_le_bytes());
    f.resize(1024, 0);
    must_fail(&dir, "badtype.gguf", &f);
}

#[test]
fn deeply_nested_lists_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = header(1);
    put_str(&mut f, "x.y");
    for _ in 0..200 {
        f.extend(9u32.to_le_bytes());
        f.extend(9u32.to_le_bytes());
        f.extend(1u64.to_le_bytes());
    }
    f.resize(8192, 0);
    assert!(must_fail(&dir, "nested.gguf", &f).contains("damaged"));
}

#[test]
fn random_garbage_never_panics() {
    let dir = tempfile::tempdir().unwrap();
    let mut seed = 0x9E3779B97F4A7C15u64;
    let base = small_model().bytes(256);
    for round in 0..300 {
        let mut bytes = base.clone();
        // Flip a few bytes of a valid file, sometimes in the first 64 bytes.
        for _ in 0..4 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let at = if round % 2 == 0 { (seed >> 33) as usize % 64 } else { (seed >> 33) as usize % bytes.len() };
            bytes[at] = (seed >> 20) as u8;
        }
        let path = write(&dir, "fuzz.gguf", &bytes);
        let _ = read_gguf_info(&path);
    }
    assert_small_allocations();
}
