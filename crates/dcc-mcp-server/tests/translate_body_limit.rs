//! End-to-end CLI test for `dcc-mcp-server translate --max-request-body-bytes`.

use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::json;

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().unwrap().port()
}

fn padded_notification(dcc: &str, target_bytes: usize) -> String {
    let mut body = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": {
            "dcc": dcc,
            "padding": ""
        }
    });
    let overhead = body.to_string().len();
    let pad = target_bytes
        .checked_sub(overhead)
        .expect("target_bytes smaller than JSON overhead");
    body["params"]["padding"] = json!("x".repeat(pad));
    let encoded = body.to_string();
    assert_eq!(encoded.len(), target_bytes);
    encoded
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn translate_cli_max_request_body_bytes_enforces_limit_end_to_end() {
    let temp = tempfile::tempdir().expect("tempdir");
    let port = free_port();
    let bin = env!("CARGO_BIN_EXE_dcc-mcp-server");
    let stdio_cmd = if cfg!(windows) { "cmd /c more" } else { "cat" };

    let mut cmd = Command::new(bin);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("DCC_MCP_") {
            cmd.env_remove(key);
        }
    }
    cmd.env("HOME", temp.path());
    cmd.env("USERPROFILE", temp.path());

    let child = cmd
        .args([
            "translate",
            "--stdio",
            stdio_cmd,
            "--no-register",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--expose-sse",
            "true",
            "--max-request-body-bytes",
            "1024",
            "--max-restarts",
            "0",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn dcc-mcp-server translate");
    let mut guard = ChildGuard(child);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let health_url = format!("http://127.0.0.1:{port}/health");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = guard.0.try_wait().expect("try_wait child") {
            panic!("dcc-mcp-server translate exited prematurely with status {status}");
        }
        if let Ok(resp) = client.get(&health_url).send().await
            && resp.status() == reqwest::StatusCode::OK
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "dcc-mcp-server translate failed to become healthy on port {port}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    for path in ["/mcp", "/sse"] {
        let url = format!("http://127.0.0.1:{port}{path}");
        let ok_resp = client
            .post(&url)
            .header("content-type", "application/json")
            .header("origin", "http://localhost:3000")
            .body(padded_notification("maya", 1024))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), reqwest::StatusCode::ACCEPTED);

        let err_resp = client
            .post(&url)
            .header("content-type", "application/json")
            .header("origin", "http://localhost:3000")
            .body(padded_notification("maya", 1025))
            .send()
            .await
            .unwrap();
        assert_eq!(err_resp.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(
            err_resp
                .headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some("*")
        );
    }
}
