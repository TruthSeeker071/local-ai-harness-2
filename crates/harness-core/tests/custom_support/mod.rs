//! Shared by the bring-your-own-model tests: a small made-up GGUF and a local
//! stand-in for Hugging Face.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn put_str(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u64).to_le_bytes());
    out.extend(s.as_bytes());
}

/// A valid GGUF of about `data` bytes: llama, 2 layers, one chat template.
pub fn tiny_gguf(data: usize, license: Option<&str>) -> Vec<u8> {
    let mut kv = Vec::new();
    let mut n_kv = 0u64;
    let mut string = |kv: &mut Vec<u8>, k: &str, v: &str| {
        put_str(kv, k);
        kv.extend(8u32.to_le_bytes());
        put_str(kv, v);
        n_kv += 1;
    };
    string(&mut kv, "general.architecture", "llama");
    string(&mut kv, "general.name", "Fake Hub Model");
    if let Some(l) = license {
        string(&mut kv, "general.license", l);
    }
    string(&mut kv, "tokenizer.chat_template", "{{ messages }}");
    for (k, v) in [
        ("general.file_type", 15u32),
        ("llama.context_length", 8192),
        ("llama.block_count", 2),
        ("llama.embedding_length", 64),
        ("llama.attention.head_count", 4),
        ("llama.attention.head_count_kv", 2),
    ] {
        put_str(&mut kv, k);
        kv.extend(4u32.to_le_bytes());
        kv.extend(v.to_le_bytes());
        n_kv += 1;
    }
    let mut tensors = Vec::new();
    put_str(&mut tensors, "w");
    tensors.extend(2u32.to_le_bytes());
    tensors.extend(64u64.to_le_bytes());
    tensors.extend(64u64.to_le_bytes());
    tensors.extend(12u32.to_le_bytes());
    tensors.extend(0u64.to_le_bytes());
    let mut out = b"GGUF".to_vec();
    out.extend(3u32.to_le_bytes());
    out.extend(1u64.to_le_bytes());
    out.extend(n_kv.to_le_bytes());
    out.extend(&kv);
    out.extend(&tensors);
    while out.len() % 32 != 0 {
        out.push(0);
    }
    out.extend((0..data).map(|i| (i % 251) as u8));
    out
}

#[derive(Default)]
pub struct HubState {
    /// Served files by path ("org/repo/file.gguf").
    pub files: HashMap<String, Arc<Vec<u8>>>,
    /// Paths that answer 401 (gated).
    pub gated: HashSet<String>,
    /// License answered by /api/models/<repo>.
    pub license: Option<String>,
    /// Close the connection after this many body bytes (first GET only, then cleared).
    pub drop_after: Option<usize>,
    /// Every request: (method, path, Range header).
    pub log: Vec<(String, String, Option<String>)>,
}

pub struct FakeHub {
    pub addr: SocketAddr,
    pub state: Arc<Mutex<HubState>>,
}

impl FakeHub {
    pub async fn start() -> FakeHub {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(HubState::default()));
        let st = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else { return };
                let st = st.clone();
                tokio::spawn(async move {
                    let _ = serve(sock, st).await;
                });
            }
        });
        FakeHub { addr, state }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn set(&self, f: impl FnOnce(&mut HubState)) {
        f(&mut self.state.lock().unwrap());
    }

    pub fn log(&self) -> Vec<(String, String, Option<String>)> {
        self.state.lock().unwrap().log.clone()
    }
}

async fn serve(mut sock: TcpStream, state: Arc<Mutex<HubState>>) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if sock.read(&mut byte).await? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.lines();
    let mut first = lines.next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("").to_string();
    let path = first.next().unwrap_or("").trim_start_matches('/').to_string();
    let range = lines.find_map(|l| l.to_ascii_lowercase().starts_with("range:").then(|| l[6..].trim().to_string()));
    let (body, gated, license, drop_after) = {
        let mut st = state.lock().unwrap();
        st.log.push((method.clone(), path.clone(), range.clone()));
        let key = path.replace("/resolve/main/", "/");
        let drop = if method == "GET" && path.contains("/resolve/") { st.drop_after.take() } else { None };
        (st.files.get(&key).cloned(), st.gated.contains(&key), st.license.clone(), drop)
    };
    if path.starts_with("api/models/") {
        let json = match license {
            Some(l) => format!("{{\"cardData\":{{\"license\":\"{l}\"}}}}"),
            None => "{}".to_string(),
        };
        let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}", json.len());
        return sock.write_all(resp.as_bytes()).await;
    }
    if gated {
        return sock.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
    }
    let Some(body) = body else {
        return sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
    };
    let len = body.len();
    if method == "HEAD" {
        let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n");
        return sock.write_all(resp.as_bytes()).await;
    }
    let from = range
        .as_deref()
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.strip_suffix('-'))
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| *n < len);
    let (status, chunk) = match from {
        Some(n) => (
            format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {n}-{}/{len}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", len - 1, len - n),
            &body[n..],
        ),
        None => (format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"), &body[..]),
    };
    sock.write_all(status.as_bytes()).await?;
    match drop_after {
        Some(n) => {
            sock.write_all(&chunk[..n.min(chunk.len())]).await?;
            sock.flush().await?;
            Ok(())
        }
        None => sock.write_all(chunk).await,
    }
}
