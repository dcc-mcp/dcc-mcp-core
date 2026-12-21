//! Capability declarations must match the selected lifecycle's handlers.

use std::sync::Arc;
use std::time::Duration;

use dcc_mcp_actions::ToolRegistry;
use dcc_mcp_http::{McpHttpConfig, McpHttpServer};
use dcc_mcp_jsonrpc::JsonRpcRequestBuilder;
use serde_json::{Value, json};

async fn request(
    client: &reqwest::Client,
    url: &str,
    method: &str,
    mut params: Value,
    modern: bool,
) -> Value {
    let mut request = client
        .post(url)
        .header("Accept", "application/json, text/event-stream");
    if modern {
        request = request
            .header("MCP-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", method);
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": {
                "name": "capability-contract", "version": "1"
            }
        });
    }
    let envelope = JsonRpcRequestBuilder::new("capability-check", method)
        .with_params(params)
        .to_value();
    let response = request.json(&envelope).send().await.expect("MCP response");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: Value = response.json().await.expect("JSON-RPC body");
    assert_eq!(body["id"], "capability-check");
    body
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_capabilities_match_provider_support_without_changing_legacy() {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("HTTP client");
    for enable_resources in [false, true] {
        for enable_prompts in [false, true] {
            let mut config = McpHttpConfig::default();
            config.server.port = 0;
            config.gateway.gateway_port = 0;
            config.features.enable_resources = enable_resources;
            config.features.enable_prompts = enable_prompts;
            let handle = McpHttpServer::new(Arc::new(ToolRegistry::new()), config)
                .start()
                .await
                .expect("start server");
            let url = format!("http://127.0.0.1:{}/mcp", handle.port);

            #[cfg(feature = "mcp-2026-07-28")]
            {
                let discovery = request(&client, &url, "server/discover", json!({}), true).await;
                let mut expected = json!({"tools": {"listChanged": false}, "extensions": {"io.modelcontextprotocol/tasks": {}}});
                if enable_resources {
                    expected["resources"] = json!({"subscribe": false, "listChanged": false});
                    // The skills extension is served over the Resources
                    // primitive, so a server advertising resources also
                    // advertises the extension. It is implemented, so this
                    // "advertises only implemented capabilities" contract
                    // must list it.
                    expected["extensions"]["io.modelcontextprotocol/skills"] =
                        json!({"directoryRead": true});
                }
                if enable_prompts {
                    expected["prompts"] = json!({"listChanged": false});
                }
                if enable_resources || enable_prompts {
                    expected["completions"] = json!({});
                }
                assert_eq!(
                    discovery["result"]["capabilities"], expected,
                    "resources={enable_resources}, prompts={enable_prompts}"
                );
                let tools = request(&client, &url, "tools/list", json!({}), true).await;
                assert!(
                    !tools["result"]["tools"]
                        .as_array()
                        .expect("tools")
                        .is_empty()
                );
            }

            let legacy = request(
                &client,
                &url,
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "capability-contract", "version": "1"}
                }),
                false,
            )
            .await;
            let capabilities = &legacy["result"]["capabilities"];
            // The extension is stateless-only; the legacy lifecycle never
            // advertises it.
            assert!(capabilities.get("extensions").is_none());
            assert_eq!(capabilities.get("resources").is_some(), enable_resources);
            assert_eq!(capabilities.get("prompts").is_some(), enable_prompts);
            assert_eq!(
                capabilities.get("completions").is_some(),
                enable_resources || enable_prompts
            );
            assert_eq!(capabilities["tools"]["listChanged"], true);
            handle.shutdown().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_completion_complete_loopback_enforces_invalid_params_on_both_protocols() {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("HTTP client");

    let mut config = McpHttpConfig::default();
    config.server.port = 0;
    config.gateway.gateway_port = 0;
    config.features.enable_resources = true;
    config.features.enable_prompts = true;
    let server = McpHttpServer::new(Arc::new(ToolRegistry::new()), config);
    server
        .resources()
        .register_output_buffer(dcc_mcp_http::output::OutputBuffer::new("maya-loopback-1"));
    server
        .resources()
        .register_output_buffer(dcc_mcp_http::output::OutputBuffer::new(
            "blender-loopback-2",
        ));
    let handle = server.start().await.expect("start server");
    let url = format!("http://127.0.0.1:{}/mcp", handle.port);

    // Initialize a legacy session first.
    let legacy_init = request(
        &client,
        &url,
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "completion-loopback", "version": "1"}
        }),
        false,
    )
    .await;
    assert_eq!(
        legacy_init["result"]["capabilities"]["completions"],
        json!({})
    );

    let valid_params = json!({
        "ref": {"type": "ref/resource", "uri": "output://instance/{instance_id}"},
        "argument": {"name": "instance_id", "value": "ma"}
    });
    let legacy_ok = request(
        &client,
        &url,
        "completion/complete",
        valid_params.clone(),
        false,
    )
    .await;
    assert_eq!(
        legacy_ok["result"]["completion"],
        json!({
            "values": ["maya-loopback-1"],
            "total": 1,
            "hasMore": false
        }),
        "{legacy_ok}"
    );

    #[cfg(feature = "mcp-2026-07-28")]
    {
        let modern_ok = request(
            &client,
            &url,
            "completion/complete",
            valid_params.clone(),
            true,
        )
        .await;
        assert_eq!(modern_ok["result"]["resultType"], "complete", "{modern_ok}");
        assert!(
            modern_ok["result"]["_meta"][dcc_mcp_jsonrpc::SERVER_INFO_META_KEY].is_object(),
            "{modern_ok}"
        );
        assert!(modern_ok["result"].get("ttlMs").is_none(), "{modern_ok}");
        assert!(
            modern_ok["result"].get("cacheScope").is_none(),
            "{modern_ok}"
        );
        assert_eq!(
            modern_ok["result"]["completion"]["values"],
            json!(["maya-loopback-1"]),
            "{modern_ok}"
        );
    }

    // Invalid shapes must return -32602 (never -32601) on BOTH lifecycles,
    // and unknown skill:// URIs must return -32602 instead of empty success.
    let invalid_cases = [
        json!({}),
        json!({"ref": {"type": "ref/tool", "name": "x"}, "argument": {"name": "a", "value": ""}}),
        json!({"ref": {"type": "ref/prompt", "name": "p", "title": 123}, "argument": {"name": "a", "value": ""}}),
        json!({"ref": {"type": "ref/prompt", "name": "p", "title": null}, "argument": {"name": "a", "value": ""}}),
        json!({"ref": {"type": "ref/prompt", "name": "p"}}),
        json!({"ref": {"type": "ref/prompt", "name": "p"}, "argument": {"name": "a", "value": 42}}),
        json!({"ref": {"type": "ref/prompt", "name": "p"}, "argument": {"name": "a", "value": ""}, "context": {"arguments": {"k": 1}}}),
        json!({"ref": {"type": "ref/resource", "uri": "output://instance/{instance_id}"}, "argument": {"name": "instance_id", "value": "ma"}, "context": null}),
        json!({"ref": {"type": "ref/resource", "uri": "output://instance/{instance_id}"}, "argument": {"name": "instance_id", "value": "ma"}, "context": {"arguments": null}}),
        json!({"ref": {"type": "ref/resource", "uri": "skill://nonexistent/SKILL.md"}, "argument": {"name": "uri", "value": ""}}),
    ];

    for params in invalid_cases {
        let legacy_err = request(&client, &url, "completion/complete", params.clone(), false).await;
        assert_eq!(
            legacy_err["error"]["code"],
            dcc_mcp_jsonrpc::error_codes::INVALID_PARAMS,
            "legacy params={params}, body={legacy_err}"
        );

        #[cfg(feature = "mcp-2026-07-28")]
        {
            let modern_err =
                request(&client, &url, "completion/complete", params.clone(), true).await;
            assert_eq!(
                modern_err["error"]["code"],
                dcc_mcp_jsonrpc::error_codes::INVALID_PARAMS,
                "modern params={params}, body={modern_err}"
            );
        }
    }

    handle.shutdown().await;

    // When both resources and prompts are disabled, completion/complete returns -32601.
    let mut disabled_cfg = McpHttpConfig::default();
    disabled_cfg.server.port = 0;
    disabled_cfg.gateway.gateway_port = 0;
    disabled_cfg.features.enable_resources = false;
    disabled_cfg.features.enable_prompts = false;
    let disabled_handle = McpHttpServer::new(Arc::new(ToolRegistry::new()), disabled_cfg)
        .start()
        .await
        .expect("start disabled server");
    let disabled_url = format!("http://127.0.0.1:{}/mcp", disabled_handle.port);
    let legacy_disabled = request(
        &client,
        &disabled_url,
        "completion/complete",
        json!({}),
        false,
    )
    .await;
    assert_eq!(
        legacy_disabled["error"]["code"],
        dcc_mcp_jsonrpc::error_codes::METHOD_NOT_FOUND,
        "{legacy_disabled}"
    );
    disabled_handle.shutdown().await;
}
