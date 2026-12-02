use std::sync::OnceLock;

use axum::Json;
use axum::extract::{OriginalUri, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use serde_json::json;

use super::super::state::AdminState;
use super::debug_response::DebugListQuery;
use dcc_mcp_gateway_admin::{ADMIN_HTML, AdminLinkBuilder};

fn traffic_export_filename() -> &'static str {
    "dcc-mcp-traffic-capture.jsonl"
}

fn admin_html_etag() -> &'static str {
    static ETAG: OnceLock<String> = OnceLock::new();
    ETAG.get_or_init(|| {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in ADMIN_HTML.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        format!("\"{hash:016x}-{}\"", ADMIN_HTML.len())
    })
}

fn etag_matches(if_none_match: &str, current_etag: &str) -> bool {
    let current_bare = current_etag.trim_matches('"');
    if_none_match.split(',').any(|candidate| {
        let trimmed = candidate.trim();
        let without_weak = trimmed.strip_prefix("W/").unwrap_or(trimmed).trim();
        without_weak == "*"
            || without_weak == current_etag
            || without_weak.trim_matches('"') == current_bare
    })
}

/// `GET /admin` — serve the inline HTML dashboard.
pub async fn handle_admin_ui(headers: HeaderMap) -> impl IntoResponse {
    let etag = admin_html_etag();
    let etag_header = HeaderValue::from_static(etag);
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| etag_matches(value, etag))
    {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, etag_header),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            ],
        )
            .into_response();
    }
    let mut resp = axum::response::Html(ADMIN_HTML).into_response();
    resp.headers_mut().insert(header::ETAG, etag_header);
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    resp
}

/// `GET /admin/api/activity` — unified operator / agent activity timeline.
pub async fn handle_admin_activity(
    State(s): State<AdminState>,
    axum::extract::Query(params): axum::extract::Query<DebugListQuery>,
) -> impl IntoResponse {
    let limit = params.limit(200, 1_000);
    Json(crate::gateway::admin::activity::build_activity_payload(&s, limit).await)
}

/// `GET /admin/api/governance` — effective traffic governance policy and decisions.
pub async fn handle_admin_governance(
    State(s): State<AdminState>,
    axum::extract::Query(params): axum::extract::Query<DebugListQuery>,
) -> impl IntoResponse {
    let limit = params.limit(200, 1_000);
    Json(crate::gateway::admin::governance::build_governance_payload(&s, limit).await)
}

/// `GET /admin/api/traffic?limit=200` — retained live traffic frames.
pub async fn handle_admin_traffic(
    State(s): State<AdminState>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Query(params): Query<DebugListQuery>,
) -> impl IntoResponse {
    let links = AdminLinkBuilder::from_request(&headers, &uri);
    let limit = params.limit(200, 1_000);
    Json(
        crate::gateway::admin::application::traffic::build_traffic_payload(
            &s.gateway.traffic_capture,
            limit,
            json!({
                "admin_traffic_url": links.panel_url("traffic"),
                "traffic_api_url": links.api_url("/traffic"),
                "traffic_export_jsonl_url": links.api_url("/traffic/export"),
            }),
        ),
    )
}

/// `GET /admin/api/traffic/export?limit=1000` — retained live frames as JSONL.
pub async fn handle_admin_traffic_export(
    State(s): State<AdminState>,
    Query(params): Query<DebugListQuery>,
) -> impl IntoResponse {
    let limit = params.limit(1_000, 10_000);
    let body = crate::gateway::admin::application::traffic::build_traffic_export_body(
        &s.gateway.traffic_capture,
        limit,
    );
    let mut response = (StatusCode::OK, body).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!(
            "attachment; filename=\"{}\"",
            traffic_export_filename()
        ))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    response
}
