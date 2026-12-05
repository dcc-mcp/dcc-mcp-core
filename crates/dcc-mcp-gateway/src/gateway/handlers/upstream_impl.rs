//! `/v1/upstreams*` REST surface.
//!
//! The upstream file holds credentials, so every route here is guarded by
//! [`require_loopback_peer`]: the request must come from a loopback peer
//! address. The guard does not rely on which listener the router is merged
//! into, because the primary listener itself may be bound to a non-loopback
//! host. This mirrors the trust model of the local configuration directory.

use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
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

    let credentials: Vec<bool> = imported.iter().map(|item| item.has_credentials).collect();
    let entries = imported
        .into_iter()
        .map(|item| {
            // Imported entries are vendor-native by definition: the snippet
            // came from the host application's own client-config builder.
            UpstreamEntry {
                native: true,
                ..item.entry
            }
        })
        .collect();
    // One atomic write: either every server in the snippet is saved or none.
    match gs.upstreams.upsert_many(entries) {
        Ok(saved) => {
            let saved: Vec<_> = saved
                .into_iter()
                .zip(credentials)
                .map(|(entry, has_credentials)| {
                    json!({
                        "name": entry.name,
                        "dcc_type": entry.dcc_type,
                        "url": entry.url,
                        "has_credentials": has_credentials,
                        "instance_id": crate::gateway::upstream::upstream_instance_id(&entry.name).to_string(),
                    })
                })
                .collect();
            Json(json!({ "ok": true, "imported": saved })).into_response()
        }
        Err(err) => upstream_registry_error(err),
    }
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
    let entry = match gs.upstreams.routable_entry(&name) {
        Ok(entry) => entry,
        Err(err) => return upstream_registry_error(err),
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
        UpstreamError::Disabled(_) => StatusCode::CONFLICT,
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

/// Reject any request whose peer address is not loopback.
///
/// Fails closed: a request without connection info (a router served without
/// `into_make_service_with_connect_info`) is rejected too.
pub async fn require_loopback_peer(request: Request, next: Next) -> Response {
    // Same resolution order as the `ConnectInfo` extractor: real connection
    // info first, then the `MockConnectInfo` used by in-process callers.
    let extensions = request.extensions();
    let peer = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| *addr)
        .or_else(|| {
            extensions
                .get::<axum::extract::connect_info::MockConnectInfo<SocketAddr>>()
                .map(|mock| mock.0)
        });
    let peer_is_loopback = peer.is_some_and(|addr| addr.ip().to_canonical().is_loopback());
    if !peer_is_loopback {
        return upstream_error_response(
            StatusCode::FORBIDDEN,
            "upstream-loopback-only",
            "upstream management is only available from the local machine",
        );
    }
    next.run(request).await
}

/// Build the upstream management router.
///
/// These routes write a credential-bearing config file. Every route is
/// guarded by [`require_loopback_peer`]; in addition the gateway merges the
/// router into its primary listener only, never the remote listener.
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
        .route_layer(axum::middleware::from_fn(require_loopback_peer))
        .with_state(state)
}
