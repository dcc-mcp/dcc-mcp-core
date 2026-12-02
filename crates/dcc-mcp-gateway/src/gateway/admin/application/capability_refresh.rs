//! Explicit admin capability/skill-path refresh endpoints and read-path guards.

use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use serde_json::json;

use super::super::state::AdminState;
use super::skill_reload::reload_skill_paths_and_refresh_backends;
use crate::gateway::capability::RefreshReason;
use crate::gateway::capability_service::refresh_all_live_backends;

/// Sync capability index on explicit request (`refresh=true`) or once on initial cold boot
/// (`refresh=None && !has_admin_refreshed()`), leaving normal `GET` polling side-effect-free.
pub(super) async fn ensure_admin_capabilities_synced(
    state: &AdminState,
    refresh: Option<bool>,
    reload_skill_paths: bool,
) {
    let should_refresh = refresh == Some(true)
        || (refresh.is_none() && !state.gateway.capability_index.has_admin_refreshed());
    if !should_refresh {
        return;
    }
    if reload_skill_paths {
        reload_skill_paths_and_refresh_backends(state, RefreshReason::Periodic).await;
    } else {
        refresh_all_live_backends(&state.gateway, RefreshReason::Periodic).await;
    }
    state.gateway.capability_index.mark_admin_refreshed();
}

/// `POST /admin/api/tools/refresh` — explicitly refresh backend tool capabilities.
pub async fn handle_admin_tools_refresh(State(s): State<AdminState>) -> impl IntoResponse {
    refresh_all_live_backends(&s.gateway, RefreshReason::ToolsListChanged).await;
    let last_refresh_at_ms = s.gateway.capability_index.mark_admin_refreshed();
    let total = s.gateway.capability_index.total_records();
    let index_revision = s.gateway.capability_index.current_revision();
    Json(json!({
        "refreshed": true,
        "index_revision": index_revision,
        "last_refresh_at_ms": last_refresh_at_ms,
        "total": total,
    }))
}

/// `POST /admin/api/skills/refresh` — explicitly reload custom skill paths and backend skills.
pub async fn handle_admin_skills_refresh(State(s): State<AdminState>) -> impl IntoResponse {
    reload_skill_paths_and_refresh_backends(&s, RefreshReason::ToolsListChanged).await;
    let last_refresh_at_ms = s.gateway.capability_index.mark_admin_refreshed();
    let total = s.gateway.capability_index.total_records();
    let index_revision = s.gateway.capability_index.current_revision();
    Json(json!({
        "refreshed": true,
        "index_revision": index_revision,
        "last_refresh_at_ms": last_refresh_at_ms,
        "total": total,
    }))
}
