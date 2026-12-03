//! Regression and concurrency tests for HTTP request body size limits on `dcc-mcp-skill-rest`.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use dcc_mcp_actions::dispatcher::ToolDispatcher;
use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
use dcc_mcp_models::SkillMetadata;
use dcc_mcp_skill_rest::{
    AllowLocalhostGate, DEFAULT_MAX_REQUEST_BODY_BYTES, SkillRestConfig, SkillRestService,
    build_skill_rest_router,
};
use dcc_mcp_skills::SkillCatalog;
use futures_util::stream;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

async fn spawn_rest_server(max_body_bytes: usize) -> (SocketAddr, JoinHandle<()>) {
    let registry = Arc::new(ToolRegistry::new());
    for (name, skill, dcc) in [
        ("create_sphere", "spheres", "maya"),
        ("subdivide", "modeling", "blender"),
        ("export_layer", "layers", "photoshop"),
    ] {
        registry.register_action(ToolMeta {
            name: name.into(),
            dcc: dcc.into(),
            description: format!("{dcc} {name}"),
            input_schema: json!({"type": "object"}),
            skill_name: Some(skill.into()),
            enabled: true,
            ..Default::default()
        });
    }

    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    for name in ["create_sphere", "subdivide", "export_layer"] {
        dispatcher.register_handler(name, move |params: Value| {
            Ok(json!({"action": name, "ok": true, "params": params}))
        });
    }

    let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
        registry,
        dispatcher.clone(),
    ));
    for (skill, dcc) in [
        ("spheres", "maya"),
        ("modeling", "blender"),
        ("layers", "photoshop"),
    ] {
        catalog.add_skill(SkillMetadata {
            name: skill.into(),
            dcc: dcc.into(),
            description: format!("{dcc} {skill}"),
            ..Default::default()
        });
        let _ = catalog.load_skill(skill);
    }

    let service = SkillRestService::from_catalog_and_dispatcher(catalog, dispatcher);
    let config = SkillRestConfig::new(service)
        .with_auth(Arc::new(AllowLocalhostGate::new()))
        .with_max_request_body_bytes(max_body_bytes);
    let app = build_skill_rest_router(config);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind test listener");
    let addr = listener.local_addr().expect("local addr");
    let join = tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve skill-rest");
    });
    (addr, join)
}

fn padded_json(mut value: Value, target_bytes: usize, pad_key: &str) -> String {
    let overhead = value.to_string().len();
    let pad_len = target_bytes
        .checked_sub(overhead)
        .expect("target_bytes smaller than JSON overhead");
    value[pad_key] = json!("x".repeat(pad_len));
    let encoded = value.to_string();
    assert_eq!(encoded.len(), target_bytes);
    encoded
}

fn padded_call_json(slug: &str, target_bytes: usize) -> String {
    let mut base = json!({
        "tool_slug": slug,
        "params": {"padding": ""}
    });
    let overhead = base.to_string().len();
    let pad_len = target_bytes
        .checked_sub(overhead)
        .expect("target_bytes smaller than call JSON overhead");
    base["params"]["padding"] = json!("x".repeat(pad_len));
    let encoded = base.to_string();
    assert_eq!(encoded.len(), target_bytes);
    encoded
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boundary_1024_enforces_limit_across_post_routes_and_keeps_request_id() {
    let limit = 1024;
    let (addr, server_handle) = spawn_rest_server(limit).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    let routes = [
        (
            "/v1/call",
            padded_call_json("maya.spheres.create_sphere", limit),
            padded_call_json("maya.spheres.create_sphere", limit + 1),
        ),
        (
            "/v1/dcc/maya/call",
            padded_json(
                json!({"backend_tool": "create_sphere", "params": {}, "extra": ""}),
                limit,
                "extra",
            ),
            padded_json(
                json!({"backend_tool": "create_sphere", "params": {}, "extra": ""}),
                limit + 1,
                "extra",
            ),
        ),
        (
            "/v1/search",
            padded_json(json!({"query": ""}), limit, "query"),
            padded_json(json!({"query": ""}), limit + 1, "query"),
        ),
        (
            "/v1/describe",
            padded_json(
                json!({"tool_slug": "maya.spheres.create_sphere", "extra": ""}),
                limit,
                "extra",
            ),
            padded_json(
                json!({"tool_slug": "maya.spheres.create_sphere", "extra": ""}),
                limit + 1,
                "extra",
            ),
        ),
        (
            "/v1/load_skill",
            padded_json(
                json!({"skill_name": "spheres", "extra": ""}),
                limit,
                "extra",
            ),
            padded_json(
                json!({"skill_name": "spheres", "extra": ""}),
                limit + 1,
                "extra",
            ),
        ),
    ];

    for (path, ok_body, too_large_body) in routes {
        let ok_resp = client
            .post(format!("http://{addr}{path}"))
            .header("content-type", "application/json")
            .header("x-request-id", "ok-req-id")
            .body(ok_body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            ok_resp.status(),
            reqwest::StatusCode::OK,
            "expected 200 for {path} at exact limit {limit}"
        );
        assert_eq!(
            ok_resp
                .headers()
                .get("x-request-id")
                .and_then(|v| v.to_str().ok()),
            Some("ok-req-id")
        );

        let err_resp = client
            .post(format!("http://{addr}{path}"))
            .header("content-type", "application/json")
            .header("x-request-id", "oversized-req-id")
            .body(too_large_body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            err_resp.status(),
            reqwest::StatusCode::PAYLOAD_TOO_LARGE,
            "expected 413 for {path} at limit + 1"
        );
        assert_eq!(
            err_resp
                .headers()
                .get("x-request-id")
                .and_then(|v| v.to_str().ok()),
            Some("oversized-req-id"),
            "413 response on {path} must still preserve x-request-id"
        );
    }

    server_handle.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_4mib_accepts_over_2mib_and_rejects_4mib_plus_1() {
    assert_eq!(DEFAULT_MAX_REQUEST_BODY_BYTES, 4 * 1024 * 1024);
    let (addr, server_handle) = spawn_rest_server(DEFAULT_MAX_REQUEST_BODY_BYTES).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = format!("http://{addr}/v1/call");

    // 2.5 MiB must succeed (proves Axum's 2 MiB DefaultBodyLimit is disabled).
    let two_point_five_mib = 2 * 1024 * 1024 + 512 * 1024;
    let ok_resp = client
        .post(&url)
        .header("content-type", "application/json")
        .body(padded_call_json(
            "blender.modeling.subdivide",
            two_point_five_mib,
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);

    // 4 MiB + 1 must be rejected with 413 (use split TCP stream so Windows
    // does not raise WSAECONNABORTED if the server replies 413 and closes
    // before a 4 MiB client write finishes).
    let too_large = DEFAULT_MAX_REQUEST_BODY_BYTES + 1;
    let payload = padded_call_json("blender.modeling.subdivide", too_large);
    let stream = TcpStream::connect(addr).await.unwrap();
    let (mut reader, mut writer) = stream.into_split();
    let header = format!(
        "POST /v1/call HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    writer.write_all(header.as_bytes()).await.unwrap();
    let write_task = tokio::spawn(async move {
        let _ = writer.write_all(payload.as_bytes()).await;
    });
    let mut resp_buf = Vec::new();
    reader.read_to_end(&mut resp_buf).await.unwrap();
    write_task.abort();
    let status_line = String::from_utf8_lossy(&resp_buf);
    assert!(
        status_line.starts_with("HTTP/1.1 413 "),
        "expected HTTP/1.1 413, got: {}",
        status_line.lines().next().unwrap_or("")
    );

    server_handle.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chunked_streaming_body_over_limit_returns_413() {
    let limit = 1024;
    let (addr, server_handle) = spawn_rest_server(limit).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let url = format!("http://{addr}/v1/call");

    for bytes in [limit, limit + 1] {
        let payload = padded_call_json("photoshop.layers.export_layer", bytes);
        let chunks: Vec<Result<Vec<u8>, std::io::Error>> = payload
            .into_bytes()
            .chunks(128)
            .map(|c| Ok(c.to_vec()))
            .collect();
        let body = reqwest::Body::wrap_stream(stream::iter(chunks));
        let resp = client
            .post(&url)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            if bytes > limit {
                reqwest::StatusCode::PAYLOAD_TOO_LARGE
            } else {
                reqwest::StatusCode::OK
            },
            "chunked body of {bytes} bytes with limit {limit}"
        );
    }

    server_handle.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_multi_dcc_stress_test() {
    let limit = 2048;
    let (addr, server_handle) = spawn_rest_server(limit).await;
    let client = Arc::new(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap(),
    );
    let url = format!("http://{addr}/v1/call");

    let slugs = [
        "maya.spheres.create_sphere",
        "blender.modeling.subdivide",
        "photoshop.layers.export_layer",
    ];

    let mut handles = Vec::new();
    for i in 0..36usize {
        let client = Arc::clone(&client);
        let url = url.clone();
        let slug = slugs[i % slugs.len()];
        let oversized = i % 2 == 1;
        handles.push(tokio::spawn(async move {
            let size = if oversized { limit + 64 } else { 512 };
            let resp = client
                .post(&url)
                .header("content-type", "application/json")
                .body(padded_call_json(slug, size))
                .send()
                .await
                .unwrap();
            (oversized, resp.status())
        }));
    }

    for handle in handles {
        let (oversized, status) = handle.await.unwrap();
        if oversized {
            assert_eq!(status, reqwest::StatusCode::PAYLOAD_TOO_LARGE);
        } else {
            assert_eq!(status, reqwest::StatusCode::OK);
        }
    }

    server_handle.abort();
}
