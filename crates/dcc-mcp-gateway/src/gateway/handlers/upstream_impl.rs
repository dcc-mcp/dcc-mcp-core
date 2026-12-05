//! `/v1/upstreams*` REST surface.
//!
//! Mutating routes are mounted on the loopback listener only: the upstream
//! file holds credentials, so a LAN client must never be able to add one.
//! This mirrors the trust model of the local configuration directory rather
//! than papering over it with a network auth scheme the rest of `/v1` does not
//! have.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::gateway::state::GatewayState;
use crate::gateway::upstream::{
    UpstreamEntry, UpstreamError, import_mcp_client_config, linked_instance_for,
};

/// `GET /v1/upstreams` — configured upstreams with secrets redacted.
pub async fn handle_v1_upstreams_list(State(gs): State<GatewayState>) -> Response {
    let rows = gs.upstreams.status_rows();
    let instances = gs.live_instances_async().await;
    Json(json!({
        "ok": true,
        "total": rows.len(),
        "upstreams": rows,
        "native_bridge_hints": gs.upstreams.unconfigured_native_bridges(&instances),
    }))
    .into_response()
}

/// `POST /v1/upstreams/import` — import a pasted MCP client config.
#[derive(Debug, serde::Deserialize)]
pub struct UpstreamImportRequest {
    /// Raw JSON copied from the application's client-config UI.
    pub config: String,
    /// Optional name override applied to every imported entry.
    #[serde(default)]
    pub name: Option<String>,
    /// Optional DCC bucket override (defaults to the entry name).
    #[serde(default)]
    pub dcc_type: Option<String>,
}

pub async fn handle_v1_upstreams_import(
    State(gs): State<GatewayState>,
    Json(body): Json<UpstreamImportRequest>,
) -> Response {
    let imported = match import_mcp_client_config(
        &body.config,
        body.name.as_deref(),
        body.dcc_type.as_deref(),
    ) {
        Ok(imported) => imported,
        Err(err) => {
            return upstream_error_response(
                StatusCode::BAD_REQUEST,
                "upstream-invalid-import",
                &err.to_string(),
            );
        }
    };

    let mut saved = Vec::new();
    for item in imported {
        let mut entry = item.entry;
        // Imported entries are vendor-native by definition: the snippet came
        // from the host application's own client-config builder.
        entry.native = true;
        match gs.upstreams.upsert(entry) {
            Ok(entry) => saved.push(json!({
                "name": entry.name,
                "dcc_type": entry.dcc_type,
                "url": entry.url,
                "has_credentials": item.has_credentials,
                "instance_id": crate::gateway::upstream::upstream_instance_id(&entry.name).to_string(),
            })),
            Err(err) => return upstream_registry_error(err),
        }
    }
    Json(json!({ "ok": true, "imported": saved })).into_response()
}

/// `POST /v1/upstreams` — add or replace one entry explicitly.
#[derive(Debug, serde::Deserialize)]
pub struct UpstreamUpsertRequest {
    pub name: String,
    pub url: String,
    pub dcc_type: String,
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
    #[serde(default = "default_native")]
    pub native: bool,
    #[serde(default)]
    pub protocol_version: Option<String>,
    #[serde(default)]
    pub tool_ttl_secs: Option<u64>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_native() -> bool {
    true
}

fn default_enabled() -> bool {
    true
}

pub async fn handle_v1_upstreams_upsert(
    State(gs): State<GatewayState>,
    Json(body): Json<UpstreamUpsertRequest>,
) -> Response {
    let entry = UpstreamEntry {
        name: body.name,
        url: body.url,
        dcc_type: body.dcc_type,
        headers: body.headers,
        native: body.native,
        protocol_version: body.protocol_version,
        tool_ttl_secs: body.tool_ttl_secs,
        enabled: body.enabled,
    };
    match gs.upstreams.upsert(entry) {
        Ok(entry) => Json(json!({
            "ok": true,
            "upstream": entry.redacted(),
        }))
        .into_response(),
        Err(err) => upstream_registry_error(err),
    }
}

/// `DELETE /v1/upstreams/{name}` — remove one upstream.
pub async fn handle_v1_upstreams_remove(
    State(gs): State<GatewayState>,
    Path(name): Path<String>,
) -> Response {
    match gs.upstreams.remove(&name) {
        Ok(()) => Json(json!({ "ok": true, "removed": name })).into_response(),
        Err(err) => upstream_registry_error(err),
    }
}

/// `POST /v1/upstreams/{name}/test` — probe without touching the cache.
pub async fn handle_v1_upstreams_test(
    State(gs): State<GatewayState>,
    Path(name): Path<String>,
) -> Response {
    let Some(entry) = gs.upstreams.entries().into_iter().find(|e| e.name == name) else {
        return upstream_error_response(
            StatusCode::NOT_FOUND,
            "upstream-not-found",
            &format!("no upstream named {name:?}"),
        );
    };
    let outcome = gs.upstreams.probe(&entry).await;
    let status = if outcome.ok {
        StatusCode::OK
    } else {
        StatusCode::BAD_GATEWAY
    };
    (
        status,
        Json(json!({
            "ok": outcome.ok,
            "name": name,
            "probe": outcome,
        })),
    )
        .into_response()
}

/// `POST /v1/upstreams/{name}/refresh` — force a refetch and reproject.
pub async fn handle_v1_upstreams_refresh(
    State(gs): State<GatewayState>,
    Path(name): Path<String>,
) -> Response {
    let Some(entry) = gs.upstreams.entries().into_iter().find(|e| e.name == name) else {
        return upstream_error_response(
            StatusCode::NOT_FOUND,
            "upstream-not-found",
            &format!("no upstream named {name:?}"),
        );
    };
    let instances = gs.live_instances_async().await;
    let linked = linked_instance_for(&entry, &instances);
    match gs.upstreams.refresh(&entry, linked).await {
        Ok(snapshot) => Json(json!({
            "ok": true,
            "name": name,
            "tool_count": snapshot.tools.len(),
            "protocol_version": snapshot.protocol_version,
            "linked_instance_id": linked.map(|id| id.to_string()),
            "tools": snapshot.tools.iter().map(|tool| json!({
                "gateway_name": tool.gateway_name,
                "native_name": tool.native_name,
                "description": tool.definition.description,
            })).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(err) => upstream_registry_error(err),
    }
}

fn upstream_registry_error(err: UpstreamError) -> Response {
    let status = match err {
        UpstreamError::NotFound(_) => StatusCode::NOT_FOUND,
        UpstreamError::Invalid(_) | UpstreamError::Config(_) => StatusCode::BAD_REQUEST,
        UpstreamError::UnknownTool { .. } => StatusCode::NOT_FOUND,
        UpstreamError::Probe(_) => StatusCode::BAD_GATEWAY,
    };
    upstream_error_response(status, err.kind(), &err.message())
}

fn upstream_error_response(status: StatusCode, kind: &str, message: &str) -> Response {
    (
        status,
        Json(json!({
            "ok": false,
            "success": false,
            "error": { "kind": kind, "message": message },
        })),
    )
        .into_response()
}

/// Build the loopback-only upstream management router.
///
/// These routes write a credential-bearing config file, so the gateway
/// merges them into the local listener only; the remote listener never
/// exposes `/v1/upstreams*`.
pub fn build_upstream_admin_router(state: GatewayState) -> axum::Router {
    use axum::routing::{delete, get, post};
    axum::Router::new()
        .route(
            "/v1/upstreams",
            get(handle_v1_upstreams_list).post(handle_v1_upstreams_upsert),
        )
        .route("/v1/upstreams/import", post(handle_v1_upstreams_import))
        .route("/v1/upstreams/{name}", delete(handle_v1_upstreams_remove))
        .route("/v1/upstreams/{name}/test", post(handle_v1_upstreams_test))
        .route(
            "/v1/upstreams/{name}/refresh",
            post(handle_v1_upstreams_refresh),
        )
        .with_state(state)
}
