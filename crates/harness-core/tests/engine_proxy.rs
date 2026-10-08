//! ChatClient talks to the local server directly even when the environment
//! names a proxy. Its own test binary: it changes process-wide env vars.

use harness_core::engine::ChatClient;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Answers every connection with `status` and counts them.
async fn answer_all(status: &'static str) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let reply = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = sock.write_all(reply.as_bytes()).await;
        }
    });
    (format!("http://{addr}"), hits)
}

#[tokio::test]
async fn chat_client_never_sends_local_traffic_through_a_proxy() {
    let (server, server_hits) = answer_all("200 OK").await;
    let (proxy, proxy_hits) = answer_all("502 Bad Gateway").await;
    // SAFETY: this binary holds only this test and its runtime is single
    // threaded, so nothing else reads the environment while it changes.
    unsafe {
        for key in ["NO_PROXY", "no_proxy"] {
            std::env::remove_var(key);
        }
        for key in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
            std::env::set_var(key, &proxy);
        }
    }
    let healthy = ChatClient::new(&server).health().await;
    assert_eq!(proxy_hits.load(Ordering::SeqCst), 0, "prompts would go through the proxy");
    assert!(healthy);
    assert_eq!(server_hits.load(Ordering::SeqCst), 1);
}
