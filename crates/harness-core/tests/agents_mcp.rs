//! MCP client round trip against tests/fixtures/fake_mcp_server.py.
//! Skips (with a note) when python3 is not installed.

use harness_core::agents::mcp::{McpClient, McpServerConfig};
use harness_core::agents::permission::{AllowAll, DenyAll};
use harness_core::agents::{Risk, ToolRegistry};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

fn python_available() -> bool {
    std::process::Command::new("python3")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn fake_server() -> McpServerConfig {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_mcp_server.py");
    McpServerConfig {
        name: "fake".into(),
        command: "python3".into(),
        args: vec!["-I".into(), script.to_string_lossy().into_owned()],
        env: BTreeMap::from([("FAKE_PREFIX".to_string(), "env-ok:".to_string())]),
    }
}

#[tokio::test]
async fn mcp_round_trip() {
    if !python_available() {
        eprintln!("skipping mcp_round_trip: python3 not found");
        return;
    }
    let client = Arc::new(McpClient::connect(fake_server()).await.expect("connect"));

    // Two pages of tools/list.
    let tools = client.list_tools().await.unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["echo", "write_note"]);
    assert!(tools[0].read_only && !tools[1].read_only);
    assert_eq!(tools[0].input_schema["type"], "object");
    assert_eq!(tools[0].description, "Echo text back");

    // Env reached the server; text blocks are joined; the ping was answered.
    assert_eq!(client.call_tool("echo", json!({"text": "hi"})).await.unwrap(), "env-ok:hi");
    assert_eq!(client.call_tool("echo", json!({"text": "__pong__"})).await.unwrap(), "env-ok:pong yes");
    assert_eq!(
        client.call_tool("write_note", json!({"text": "x"})).await.unwrap(),
        "saved\nok\n[1 non-text content block(s) left out]"
    );

    // isError result and JSON-RPC error both become Err.
    let err = client.call_tool("write_note", json!({"text": "fail"})).await.unwrap_err();
    assert!(format!("{err:#}").contains("disk full"), "{err:#}");
    let err = client.call_tool("nope", json!({})).await.unwrap_err();
    assert!(format!("{err:#}").contains("unknown tool nope"), "{err:#}");

    // Concurrent requests are routed to the right caller by id.
    let calls = (0..8).map(|i| {
        let c = client.clone();
        async move { c.call_tool("echo", json!({"text": format!("n{i}")})).await.unwrap() }
    });
    let results = futures_util::future::join_all(calls).await;
    for (i, r) in results.iter().enumerate() {
        assert_eq!(r, &format!("env-ok:n{i}"));
    }

    // As harness tools.
    let harness_tools = client.clone().tools().await.unwrap();
    let specs: Vec<(String, Risk)> = harness_tools.iter().map(|t| (t.spec().name, t.spec().risk)).collect();
    assert_eq!(
        specs,
        vec![("fake.echo".to_string(), Risk::ReadOnly), ("fake.write_note".to_string(), Risk::Risky)]
    );
    let mut reg = ToolRegistry::new();
    for t in harness_tools {
        reg.register(t);
    }

    let out = reg.call_checked("lead", "fake.echo", json!({"text": "hello"}), &DenyAll).await;
    assert!(out.ok, "{}", out.text);
    assert!(out.text.starts_with("<untrusted-data source=\"MCP tool fake.echo\">\nenv-ok:hello\n"), "{}", out.text);

    let out = reg.call_checked("lead", "fake.write_note", json!({"text": "x"}), &DenyAll).await;
    assert!(out.denied && !out.ok, "{out:?}");
    let out = reg.call_checked("lead", "fake.write_note", json!({"text": "x"}), &AllowAll).await;
    assert!(out.ok && out.text.contains("saved"), "{out:?}");
    let out = reg.call_checked("lead", "fake.write_note", json!({"text": "fail"}), &AllowAll).await;
    assert!(!out.ok && !out.denied && out.text.contains("disk full"), "{out:?}");
    assert!(out.text.contains("<untrusted-data"), "server error text is wrapped: {}", out.text);

    // After close, calls fail at once.
    client.close().await.unwrap();
    client.close().await.unwrap();
    let err = client.call_tool("echo", json!({"text": "late"})).await.unwrap_err();
    assert!(format!("{err:#}").contains("not running") || format!("{err:#}").contains("closed"), "{err:#}");
}

#[tokio::test]
async fn connect_fails_for_missing_command() {
    let mut cfg = fake_server();
    cfg.command = "/nonexistent/mcp-server-binary".into();
    let err = McpClient::connect(cfg).await.err().expect("must fail");
    assert!(format!("{err:#}").contains("starting MCP server fake"), "{err:#}");
}

#[tokio::test]
async fn server_that_exits_fails_initialize_quickly() {
    if !python_available() {
        eprintln!("skipping server_that_exits_fails_initialize_quickly: python3 not found");
        return;
    }
    let cfg = McpServerConfig {
        name: "quitter".into(),
        command: "python3".into(),
        args: vec!["-I".into(), "-c".into(), "import sys; sys.exit(0)".into()],
        env: BTreeMap::new(),
    };
    let started = std::time::Instant::now();
    let err = McpClient::connect(cfg).await.err().expect("must fail");
    assert!(started.elapsed().as_secs() < 10, "should not wait for the 60 s timeout");
    assert!(format!("{err:#}").contains("quitter"), "{err:#}");
}
