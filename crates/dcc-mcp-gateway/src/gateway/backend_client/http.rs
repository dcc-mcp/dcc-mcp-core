use std::time::Duration;

use serde_json::Value;

use super::error::BackendCallError;
use super::urls::rest_base_from_mcp_url;
use crate::gateway::admin::trace::TraceContext;
use crate::gateway::metrics::record_gateway_backend_error_kind;
use crate::gateway::resilience::{GatewayResilienceState, is_circuit_worthy_jsonrpc_error};

/// Percent-encode a URI string for use as a URL path segment.
///
/// Encodes `:`, `/`, `?`, `#`, and other chars that would be
/// misinterpreted in a URL path.  We avoid pulling in a full
/// percent-encoding crate by covering the characters that appear in
/// MCP resource URIs (`scheme://path`).
pub(super) fn percent_encode_uri(uri: &str) -> String {
    let mut out = String::with_capacity(uri.len() * 2);
    for b in uri.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            other => {
                out.push('%');
                out.push(char::from_digit((other >> 4) as u32, 16).unwrap_or('0'));
                out.push(char::from_digit((other & 0xf) as u32, 16).unwrap_or('0'));
            }
        }
    }
    out
}

/// Issue a `GET` to a backend REST endpoint and return the parsed JSON body.
///
/// Does **not** perform a readiness probe — callers that route traffic
/// to a backend have already verified it is ready.
pub(super) async fn rest_get(
    client: &reqwest::Client,
    url: &str,
    timeout: Duration,
    max_bytes: Option<usize>,
) -> Result<Value, String> {
    let mut resp = client
        .get(url)
        .timeout(timeout)
        .header("accept", "application/json, text/event-stream")
        .send()
        .await
        .map_err(|e| format!("{url}: transport error: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        if max_bytes.is_some() {
            return Err(format!("{url}: HTTP {status}"));
        }
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("{url}: HTTP {status}: {body}"));
    }

    if let Some(limit) = max_bytes {
        let too_large = || format!("Resource response exceeds {limit} bytes");
        if resp.content_length().is_some_and(|n| n > limit as u64) {
            return Err(too_large());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("{url}: read error: {e}"))?
        {
            if chunk.len() > limit - bytes.len() {
                return Err(too_large());
            }
            bytes.extend_from_slice(&chunk);
        }
        return serde_json::from_slice(&bytes)
            .map_err(|e| format!("{url}: invalid JSON response: {e}"));
    }

    resp.json::<Value>()
        .await
        .map_err(|e| format!("{url}: invalid JSON response: {e}"))
}

/// Outcome of a conditional `POST` that sends `If-None-Match` when cached.
pub(super) enum ConditionalPostResponse {
    Ok { body: Value, etag: Option<String> },
    NotModified,
}

/// Issue a `POST` with optional `If-None-Match` ETag header, returning
/// [`ConditionalPostResponse::NotModified`] on HTTP `304 Not Modified`.
pub(super) async fn rest_post_conditional(
    client: &reqwest::Client,
    url: &str,
    body: Value,
    timeout: Duration,
    if_none_match: Option<&str>,
) -> Result<ConditionalPostResponse, String> {
    let mut request = client
        .post(url)
        .timeout(timeout)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(body.to_string());
    if let Some(etag) = if_none_match {
        request = request.header(reqwest::header::IF_NONE_MATCH, etag);
    }

    let resp = request
        .send()
        .await
        .map_err(|e| format!("{url}: transport error: {e}"))?;

    let status = resp.status();
    if status == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(ConditionalPostResponse::NotModified);
    }
    let etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let body = resp
        .text()
        .await
        .map_err(|e| format!("{url}: invalid JSON response: {e}"))?;
    if !status.is_success() {
        return Err(format!("{url}: HTTP {status}: {body}"));
    }
    let response: Value =
        serde_json::from_str(&body).map_err(|e| format!("{url}: invalid JSON response: {e}"))?;
    Ok(ConditionalPostResponse::Ok {
        body: response,
        etag,
    })
}

/// Issue a `POST` to a backend REST endpoint with a JSON body and
/// return the parsed JSON response body.
pub(super) async fn rest_post(
    client: &reqwest::Client,
    url: &str,
    body: Value,
    timeout: Duration,
) -> Result<Value, String> {
    rest_post_with_trace_context(client, url, body, timeout, None, None).await
}

/// Issue a `POST` with optional W3C Trace Context propagation headers.
pub(super) async fn rest_post_with_trace_context(
    client: &reqwest::Client,
    url: &str,
    body: Value,
    timeout: Duration,
    request_id: Option<&str>,
    trace_context: Option<&TraceContext>,
) -> Result<Value, String> {
    let mut request = client
        .post(url)
        .timeout(timeout)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(body.to_string());
    let expected_request_id =
        request_id.or_else(|| trace_context.map(|ctx| ctx.request_id.as_str()));
    if let Some(request_id) = expected_request_id {
        request = request.header("x-request-id", request_id);
    }
    if let Some(ctx) = trace_context {
        if let Some(parent_request_id) = ctx.parent_request_id.as_deref() {
            request = request.header("x-dcc-mcp-parent-request-id", parent_request_id);
        }
        if let Some(traceparent) = ctx.traceparent() {
            request = request.header("traceparent", traceparent);
        }
        if let Some(tracestate) = ctx.trace_state.as_deref() {
            request = request.header("tracestate", tracestate);
        }
    }

    let resp = request
        .send()
        .await
        .map_err(|e| format!("{url}: transport error: {e}"))?;

    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| format!("{url}: invalid JSON response: {e}"))?;
    if expected_request_id.is_none() && !status.is_success() {
        return Err(format!("{url}: HTTP {status}: {body}"));
    }
    let response: Value =
        serde_json::from_str(&body).map_err(|e| format!("{url}: invalid JSON response: {e}"))?;
    if let Some(expected) = expected_request_id {
        let actual = response.get("request_id").and_then(Value::as_str);
        if actual != Some(expected) {
            return Err(format!(
                "{url}: transport desync: expected response request_id {expected:?}, got {}",
                actual.map_or_else(
                    || response
                        .get("request_id")
                        .map_or_else(|| "<missing>".to_string(), Value::to_string),
                    |value| format!("{value:?}"),
                ),
            ));
        }
    }
    if !status.is_success() {
        return Err(format!("{url}: HTTP {status}: {body}"));
    }
    Ok(response)
}

pub(super) async fn post_jsonrpc_optional(
    client: &reqwest::Client,
    mcp_url: &str,
    req_body: Value,
    timeout: Duration,
) -> Result<Value, BackendCallError> {
    let expected_id = req_body.get("id").cloned().unwrap_or(Value::Null);
    let mut request = client
        .post(mcp_url)
        .timeout(timeout)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(req_body.to_string());
    if let Some(request_id) = expected_id.as_str() {
        request = request.header("x-request-id", request_id);
    }

    let resp = request
        .send()
        .await
        .map_err(|e| BackendCallError::Transport {
            mcp_url: mcp_url.to_string(),
            reason: e.to_string(),
        })?;

    if !resp.status().is_success() {
        let status = resp.status().to_string();
        let body = resp.text().await.unwrap_or_default();
        return Err(BackendCallError::Http {
            mcp_url: mcp_url.to_string(),
            status,
            body,
        });
    }

    let text = resp.text().await.map_err(|e| BackendCallError::ReadBody {
        mcp_url: mcp_url.to_string(),
        reason: e.to_string(),
    })?;

    parse_jsonrpc_result(mcp_url, &text, &expected_id)
}

pub(super) async fn post_jsonrpc(
    client: &reqwest::Client,
    resilience: &GatewayResilienceState,
    mcp_url: &str,
    req_body: Value,
    session_id: Option<&str>,
    timeout: Duration,
) -> Result<Value, BackendCallError> {
    post_jsonrpc_with_trace_context(
        client, resilience, mcp_url, req_body, session_id, timeout, None,
    )
    .await
}

/// Send a JSON-RPC POST with a read-only circuit-breaker check, without
/// mutating shared circuit-breaker state or recording business backend error
/// metrics. Intended for optional, fail-soft calls such as
/// `completion/complete`.
pub(super) async fn post_jsonrpc_isolated(
    client: &reqwest::Client,
    resilience: &GatewayResilienceState,
    mcp_url: &str,
    req_body: Value,
    session_id: Option<&str>,
    timeout: Duration,
) -> Result<Value, BackendCallError> {
    let circuit_key = rest_base_from_mcp_url(mcp_url);
    if resilience.circuits().is_open(&circuit_key) {
        return Err(BackendCallError::Transport {
            mcp_url: mcp_url.to_string(),
            reason: format!("circuit breaker open (backend {circuit_key})"),
        });
    }
    let expected_id = req_body.get("id").cloned().unwrap_or(Value::Null);
    send_jsonrpc_post(
        client,
        mcp_url,
        &req_body,
        &expected_id,
        session_id,
        timeout,
        None,
    )
    .await
}

async fn send_jsonrpc_post(
    client: &reqwest::Client,
    mcp_url: &str,
    req_body: &Value,
    expected_id: &Value,
    session_id: Option<&str>,
    timeout: Duration,
    trace_context: Option<&TraceContext>,
) -> Result<Value, BackendCallError> {
    let mut request = client
        .post(mcp_url)
        .timeout(timeout)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(req_body.to_string());
    if let Some(session_id) = session_id {
        request = request.header("Mcp-Session-Id", session_id);
    }
    if let Some(request_id) = expected_id.as_str() {
        request = request.header("x-request-id", request_id);
    }
    if let Some(ctx) = trace_context {
        if let Some(parent_request_id) = ctx.parent_request_id.as_deref() {
            request = request.header("x-dcc-mcp-parent-request-id", parent_request_id);
        }
        if let Some(traceparent) = ctx.traceparent() {
            request = request.header("traceparent", traceparent);
        }
        if let Some(tracestate) = ctx.trace_state.as_deref() {
            request = request.header("tracestate", tracestate);
        }
    }

    let resp = request
        .send()
        .await
        .map_err(|e| BackendCallError::Transport {
            mcp_url: mcp_url.to_string(),
            reason: e.to_string(),
        })?;

    if !resp.status().is_success() {
        let status = resp.status().to_string();
        let body = resp.text().await.unwrap_or_default();
        return Err(BackendCallError::Http {
            mcp_url: mcp_url.to_string(),
            status,
            body,
        });
    }

    let text = resp.text().await.map_err(|e| BackendCallError::ReadBody {
        mcp_url: mcp_url.to_string(),
        reason: e.to_string(),
    })?;

    parse_jsonrpc_result(mcp_url, &text, expected_id)
}

pub(super) async fn post_jsonrpc_with_trace_context(
    client: &reqwest::Client,
    resilience: &GatewayResilienceState,
    mcp_url: &str,
    req_body: Value,
    session_id: Option<&str>,
    timeout: Duration,
    trace_context: Option<&TraceContext>,
) -> Result<Value, BackendCallError> {
    let circuit_key = rest_base_from_mcp_url(mcp_url);
    let expected_id = req_body.get("id").cloned().unwrap_or(Value::Null);
    if let Err(reason) = resilience.circuits().check_open(&circuit_key) {
        let err = BackendCallError::Transport {
            mcp_url: mcp_url.to_string(),
            reason,
        };
        record_gateway_backend_error_kind(err.prometheus_error_kind());
        return Err(err);
    }

    let out = send_jsonrpc_post(
        client,
        mcp_url,
        &req_body,
        &expected_id,
        session_id,
        timeout,
        trace_context,
    )
    .await;
    match &out {
        Ok(_) => resilience.circuits().on_success(&circuit_key),
        Err(e) => {
            if is_circuit_worthy_jsonrpc_error(e) {
                resilience.circuits().on_transport_failure(&circuit_key);
            } else {
                resilience.circuits().on_success(&circuit_key);
            }
            record_gateway_backend_error_kind(e.prometheus_error_kind());
        }
    }
    out
}

/// Decode the JSON-RPC payload correlated with `expected_id` from a
/// `text/event-stream` response body.
///
/// Backends may answer a JSON-RPC POST with SSE because the gateway advertises
/// `application/json, text/event-stream` in its `Accept` header. Each SSE
/// event can carry multiple `data:` lines (joined with `\n` per the SSE spec).
/// Events that are not valid JSON or that belong to another request are
/// skipped so the correlated completion result reaches the caller.
fn decode_sse_jsonrpc_payload(text: &str, expected_id: &Value) -> Option<Value> {
    fn flush(current: &mut Vec<String>, matched: &mut Option<Value>, expected_id: &Value) {
        if current.is_empty() {
            return;
        }
        if let Ok(value) = serde_json::from_str::<Value>(&current.join("\n")) {
            if value.get("id") == Some(expected_id) {
                *matched = Some(value);
            }
        }
        current.clear();
    }

    let mut current: Vec<String> = Vec::new();
    let mut matched: Option<Value> = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("data:") {
            // WHATWG SSE: a single leading space after `data:` is optional.
            let data = rest.strip_prefix(' ').unwrap_or(rest);
            if data != "[DONE]" {
                current.push(data.to_string());
            }
        } else if line.trim().is_empty() {
            flush(&mut current, &mut matched, expected_id);
            if matched.is_some() {
                break;
            }
        }
    }
    if matched.is_none() {
        flush(&mut current, &mut matched, expected_id);
    }
    matched
}

pub(super) fn parse_jsonrpc_result(
    mcp_url: &str,
    text: &str,
    expected_id: &Value,
) -> Result<Value, BackendCallError> {
    // Preserve the plain JSON path first; only decode SSE when the body is
    // not a bare JSON document, so existing JSON semantics and errors stay
    // unchanged.
    let parsed: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(e) => decode_sse_jsonrpc_payload(text, expected_id).ok_or_else(|| {
            BackendCallError::InvalidJson {
                mcp_url: mcp_url.to_string(),
                reason: e.to_string(),
            }
        })?,
    };

    if parsed.get("id") != Some(expected_id) {
        return Err(BackendCallError::ResponseIdMismatch {
            mcp_url: mcp_url.to_string(),
            expected: expected_id.to_string(),
            actual: parsed
                .get("id")
                .map_or_else(|| "<missing>".to_string(), Value::to_string),
        });
    }

    if let Some(err) = parsed.get("error") {
        let code = err.get("code").and_then(Value::as_i64).unwrap_or(-1);
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error")
            .to_string();
        return Err(BackendCallError::Backend {
            mcp_url: mcp_url.to_string(),
            code,
            message,
        });
    }

    parsed
        .get("result")
        .cloned()
        .ok_or_else(|| BackendCallError::EmptyResult {
            mcp_url: mcp_url.to_string(),
        })
}

/// Short non-cryptographic unique ID for JSON-RPC request correlation.
///
/// We don't need uuid-level uniqueness here; the client issues one request per
/// call and reads its own response synchronously.  A timestamp-derived value is
/// enough to keep request IDs distinct in tracing.
pub(super) fn uuid_like_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CTR: AtomicU64 = AtomicU64::new(0);
    let n = CTR.fetch_add(1, Ordering::Relaxed);
    format!("gw-{n}")
}
