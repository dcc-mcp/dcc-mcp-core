//! Admin HTTP handlers for unified node lifecycle state and transition replay.

use axum::Json;
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::json;

use super::super::state::AdminState;

/// Query parameters for `GET /admin/api/nodes/transitions`.
#[derive(Debug, Deserialize)]
pub struct NodeTransitionsQuery {
    pub since_seq: Option<u64>,
    pub limit: Option<usize>,
}

/// `GET /admin/api/nodes` — reconcile and return the SSOT node snapshot.
pub async fn handle_admin_nodes(State(s): State<AdminState>) -> impl IntoResponse {
    s.gateway.reconcile_node_state().await;
    Json(s.gateway.node_state().snapshot())
}

/// `GET /admin/api/nodes/transitions` — return recent lifecycle transition events.
pub async fn handle_admin_node_transitions(
    State(s): State<AdminState>,
    Query(params): Query<NodeTransitionsQuery>,
) -> impl IntoResponse {
    let limit = params.limit.unwrap_or(64).clamp(1, 256);
    let store = s.gateway.node_state();
    let transitions = store.recent_transitions(params.since_seq, limit);
    Json(json!({
        "revision": store.revision(),
        "total": transitions.len(),
        "transitions": transitions,
    }))
}
