//! Real HTTP ingress fixtures and the documented configurable body budget.

use dcc_mcp_actions::ToolRegistry;
use dcc_mcp_http::{McpHttpConfig, McpHttpServer};
use dcc_mcp_jsonrpc::JsonRpcRequestBuilder;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

fn legacy_body(bytes: usize) -> String {
    let body = JsonRpcRequestBuilder::new("legacy-limit", "initialize")
        .with_params(json!({"protocolVersion":"2025-06-18", "capabilities":{},
            "clientInfo":{"name":"bounded-test","version":"1"}, "padding":""}))
        .to_value();
    padded_body(body, bytes)
}

fn padded_body(mut body: Value, bytes: usize) -> String {
    let overhead = body.to_string().len();
    body["params"]["padding"] = json!("x".repeat(bytes.checked_sub(overhead).unwrap()));
    let encoded = body.to_string();
    assert_eq!(encoded.len(), bytes);
    encoded
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn configured_request_body_limit_covers_mcp_and_honors_larger_values() {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    for limit in [1024, 16 * 1024 * 1024 + 1024] {
        let mut config = McpHttpConfig::default();
        config.server.port = 0;
        config.gateway.gateway_port = 0;
        config.queue.max_request_body_bytes = limit;
        let handle = McpHttpServer::new(Arc::new(ToolRegistry::new()), config)
            .start()
            .await
            .unwrap();
        let url = format!("http://127.0.0.1:{}/mcp", handle.port);
        let sizes = if limit == 1024 {
            vec![limit - 1, limit, limit + 1]
        } else {
            vec![16 * 1024 * 1024 + 1]
        };
        for bytes in sizes {
            let response = client
                .post(&url)
                .header("Accept", "application/json, text/event-stream")
                .header("Content-Type", "application/json")
                .header("MCP-Protocol-Version", "2025-06-18")
                .body(legacy_body(bytes))
                .send()
                .await
                .unwrap();
            if bytes > limit {
                assert_eq!(response.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE);
            } else {
                assert_eq!(response.status(), reqwest::StatusCode::OK);
                let body: Value = response.json().await.unwrap();
                assert_eq!(body["id"], "legacy-limit");
                assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
                assert!(body["result"].get("resultType").is_none());
            }
            #[cfg(feature = "mcp-2026-07-28")]
            {
                let modern = modern::request("tools/list", json!({"padding":""}));
                let response = client
                    .post(&url)
                    .header("Accept", "application/json, text/event-stream")
                    .header("Content-Type", "application/json")
                    .header("MCP-Protocol-Version", "2026-07-28")
                    .header("Mcp-Method", "tools/list")
                    .body(padded_body(modern, bytes))
                    .send()
                    .await
                    .unwrap();
                if bytes > limit {
                    assert_eq!(response.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE);
                } else {
                    assert_eq!(response.status(), reqwest::StatusCode::OK);
                    let body: Value = response.json().await.unwrap();
                    assert_eq!(body["result"]["resultType"], "complete");
                }
            }
        }
        if limit == 1024 {
            // Unknown Content-Length must not bypass the same configured
            // budget (the outer layer cannot reject it from headers alone).
            for bytes in [limit, limit + 1] {
                let stream = futures::stream::iter([Ok::<_, std::io::Error>(legacy_body(bytes))]);
                let response = client
                    .post(&url)
                    .header("Accept", "application/json, text/event-stream")
                    .header("Content-Type", "application/json")
                    .header("MCP-Protocol-Version", "2025-06-18")
                    .body(reqwest::Body::wrap_stream(stream))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(
                    response.status().as_u16(),
                    if bytes > limit { 413 } else { 200 }
                );
            }
        } else {
            // Verify McpHttpConfig.queue.max_request_body_bytes propagates to
            // /v1/* REST routes (a > 4 MiB payload must succeed when limit is 16 MiB).
            let rest_url = format!("http://127.0.0.1:{}/v1/search", handle.port);
            let five_mib = 5 * 1024 * 1024;
            let search_ok = padded_body(json!({"params": {"padding": ""}, "query": ""}), five_mib);
            let rest_ok = client
                .post(&rest_url)
                .header("Content-Type", "application/json")
                .body(search_ok)
                .send()
                .await
                .unwrap();
            assert_eq!(
                rest_ok.status(),
                reqwest::StatusCode::OK,
                "/v1/search must honor 16 MiB McpHttpConfig limit above 4 MiB default"
            );

            let too_large_rest =
                padded_body(json!({"params": {"padding": ""}, "query": ""}), limit + 1);
            // Use split TCP stream so Windows does not raise WSAECONNABORTED
            // (10053) when the server replies 413 and closes the socket before
            // a 16 MiB+ client write completes.
            let addr = format!("127.0.0.1:{}", handle.port);
            let stream = tokio::net::TcpStream::connect(&addr).await.unwrap();
            let (mut reader, mut writer) = stream.into_split();
            let header = format!(
                "POST /v1/search HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                too_large_rest.len()
            );
            tokio::io::AsyncWriteExt::write_all(&mut writer, header.as_bytes())
                .await
                .unwrap();
            let write_task = tokio::spawn(async move {
                let _ = tokio::io::AsyncWriteExt::write_all(&mut writer, too_large_rest.as_bytes())
                    .await;
            });
            let mut resp_buf = Vec::new();
            tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut resp_buf)
                .await
                .unwrap();
            write_task.abort();
            let status_line = String::from_utf8_lossy(&resp_buf);
            assert!(
                status_line.starts_with("HTTP/1.1 413 "),
                "expected HTTP/1.1 413, got: {}",
                status_line.lines().next().unwrap_or("")
            );
        }
        handle.shutdown().await;
    }
}

#[cfg(feature = "mcp-2026-07-28")]
mod modern {
    use super::*;
    use dcc_mcp_jsonrpc::{
        CLIENT_CAPABILITIES_META_KEY as CAPS, PROTOCOL_VERSION_META_KEY as VERSION,
        StatelessRequestMeta,
    };

    pub(super) fn request(method: &str, params: Value) -> Value {
        let meta =
            StatelessRequestMeta::parse(Some(&json!({VERSION:"2026-07-28",CAPS:{}}))).unwrap();
        JsonRpcRequestBuilder::new("positive", method)
            .with_params(params)
            .with_stateless_metadata(&meta)
            .unwrap()
            .to_value()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn final_request_boundaries_match_pinned_negative_cases_and_sdk() {
        let mut config = McpHttpConfig::default();
        config.server.port = 0;
        config.gateway.gateway_port = 0;
        let handle = McpHttpServer::new(Arc::new(ToolRegistry::new()), config)
            .start()
            .await
            .unwrap();
        let url = format!("http://127.0.0.1:{}/mcp", handle.port);
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../dcc-mcp-jsonrpc/tests/fixtures/modern_request_cases.json"
        ))
        .unwrap();
        for case in cases {
            // Routing-only fixtures are also asserted by the pure classifier
            // and the official SDK's public isLegacyRequest predicate.
            if case["route"] == "legacy" {
                continue;
            }
            let mut req = client
                .post(&url)
                .header("Accept", "application/json, text/event-stream")
                .json(&case["body"]);
            for (name, value) in case["headers"].as_object().unwrap() {
                req = req.header(name.as_str(), value.as_str().unwrap());
            }
            let response = req.send().await.unwrap();
            assert_eq!(
                response.status().as_u16(),
                case["status"].as_u64().unwrap_or(400) as u16,
                "{}",
                case["name"]
            );
            assert!(response.headers().get("Mcp-Session-Id").is_none());
            if case["status"] == 202 {
                assert!(response.text().await.unwrap().is_empty());
                continue;
            }
            let body: Value = response.json().await.unwrap();
            assert_eq!(
                body["error"]["code"], case["code"],
                "{}: {body}",
                case["name"]
            );
            if case["code"] == -32600 {
                assert!(body["id"].is_null());
            } else {
                assert_eq!(body["id"], case["body"]["id"]);
            }
            if case["code"] == -32022 {
                assert_eq!(
                    body["error"]["data"],
                    json!({"supported":["2026-07-28"],"requested":"2099-01-01"})
                );
            }
        }

        for (method, params, name) in [
            ("server/discover", json!({}), None),
            ("tools/list", json!({}), None),
            (
                "tools/call",
                json!({"name":"search_tools","arguments":{"query":"scene"}}),
                Some("search_tools"),
            ),
        ] {
            let mut req = client
                .post(&url)
                .header("Accept", "application/json, text/event-stream")
                .header("MCP-Protocol-Version", "2026-07-28")
                .header("Mcp-Method", method)
                .json(&request(method, params));
            if let Some(name) = name {
                req = req.header("Mcp-Name", name);
            }
            let response = req.send().await.unwrap();
            assert_eq!(response.status(), reqwest::StatusCode::OK);
            let body: Value = response.json().await.unwrap();
            assert!(body.get("error").is_none(), "{body}");
            assert_eq!(body["result"]["resultType"], "complete");
        }

        // Business invalid-params remains in-band, not a blanket HTTP 400.
        let response = client
            .post(&url)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", "tools/call")
            .json(&request("tools/call", json!({})))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"]["code"],
            -32602
        );

        // A missing tool is a tools/call business result, not an unregistered
        // JSON-RPC method. It stays HTTP 200 with isError=true.
        let response = client
            .post(&url)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", "tools/call")
            .header("Mcp-Name", "missing-fixture-tool")
            .json(&request(
                "tools/call",
                json!({"name":"missing-fixture-tool","arguments":{}}),
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(
            response.json::<Value>().await.unwrap()["result"]["isError"],
            true
        );

        // Duplicate standard headers must not hide a disagreeing second value.
        let response = client
            .post(&url)
            .header("MCP-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", "tools/list")
            .header("Mcp-Method", "tools/call")
            .json(&request("tools/list", json!({})))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"]["code"],
            -32020
        );

        if std::env::var_os("DCC_MCP_SDK_SMOKE").is_some() {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/interop/mcp-2026");
            for script in ["client.mjs", "request-oracle.mjs"] {
                let output = std::process::Command::new("node")
                    .arg(root.join(script))
                    .arg(&url)
                    .output()
                    .expect("pinned SDK check");
                assert!(
                    output.status.success(),
                    "{script}: {}\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                println!("{}", String::from_utf8_lossy(&output.stdout));
            }
        }
        handle.shutdown().await;
    }
}
