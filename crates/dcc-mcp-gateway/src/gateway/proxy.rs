//! HTTP reverse-proxy helper for the gateway.

use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;

/// Forward `body` to `target_url` via POST, forwarding relevant headers.
/// Returns the upstream response (or a `502 Bad Gateway` on error).
pub async fn proxy_request(
    client: &reqwest::Client,
    target_url: &str,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let mut req = client.post(target_url).body(body.to_vec());

    for (key, val) in &headers {
        let name = key.as_str();
        if matches!(
            name,
            "content-type"
                | "accept"
                | "mcp-session-id"
                | "authorization"
                | "mcp-protocol-version"
                | "mcp-method"
                | "mcp-name"
        ) || name.starts_with("mcp-param-")
        {
            req = req.header(key, val);
        }
    }

    match req.send().await {
        Ok(resp) => {
            let status =
                StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let resp_headers = resp.headers().clone();
            let bytes = resp.bytes().await.unwrap_or_default();
            let mut response = Response::new(axum::body::Body::from(bytes));
            *response.status_mut() = status;
            for (k, v) in &resp_headers {
                let n = k.as_str().to_lowercase();
                if n == "content-type" || n.starts_with("mcp-") {
                    response.headers_mut().insert(k, v.clone());
                }
            }
            response
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({"error": format!("Upstream unreachable: {e}")})),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn proxy_keeps_stateless_protocol_and_routing_headers() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let backend = axum::Router::new().route(
            "/mcp",
            axum::routing::post(|headers: HeaderMap, body: axum::body::Bytes| async move {
                assert_eq!(headers["mcp-protocol-version"], "2026-07-28");
                assert_eq!(headers["mcp-method"], "tools/call");
                assert_eq!(headers["mcp-name"], "render_frames");
                assert_eq!(headers["mcp-param-region"], "studio");
                assert!(headers.get("x-unrelated").is_none());
                assert_eq!(body, "request");
                ([("mcp-protocol-version", "2026-07-28")], "response")
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, backend).await.unwrap() });
        let mut headers = HeaderMap::new();
        for (key, value) in [
            ("mcp-protocol-version", "2026-07-28"),
            ("mcp-method", "tools/call"),
            ("mcp-name", "render_frames"),
            ("mcp-param-region", "studio"),
            ("x-unrelated", "ignore"),
        ] {
            headers.insert(key, value.parse().unwrap());
        }
        let response = proxy_request(
            &reqwest::Client::new(),
            &format!("http://{addr}/mcp"),
            headers,
            axum::body::Bytes::from_static(b"request"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["mcp-protocol-version"], "2026-07-28");
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap(),
            "response"
        );
        server.abort();
    }
}
