//! Skills over MCP requests backed by the shared disk-backed catalog provider.

use dcc_mcp_jsonrpc::{JsonRpcRequest, JsonRpcResponse, McpResource, encode_cursor, error_codes};
use rmcp::model::{GetSkillRequestParams, ReadResourceDirectoryRequestParams};
use serde_json::Value;
use tracing::debug;

use super::StatelessDispatchOutcome;
use crate::rmcp_providers::{ProviderError, SkillProvider};
use crate::server_state::ServerState;
use crate::skill_catalog_provider::SkillCatalogProvider;

const SKILLS_LIST_PAGE_SIZE: usize = 32;
const DIRECTORY_PAGE_SIZE: usize = 64;

pub(super) fn extension_enabled(state: &ServerState) -> bool {
    state.features.enable_resources && state.features.enable_skills_extension
}

pub(super) fn handle_skills_list(
    state: &ServerState,
    request: &JsonRpcRequest,
    id: Value,
) -> StatelessDispatchOutcome {
    let offset = match list_offset(request) {
        Ok(offset) => offset,
        Err(message) => return invalid_params(id, message),
    };
    let mut result = SkillCatalogProvider.list_skills(&state.catalog);
    match page(&mut result.skills, offset, SKILLS_LIST_PAGE_SIZE) {
        Ok(cursor) => result.next_cursor = cursor,
        Err(message) => return invalid_params(id, message),
    }
    ok(id, result)
}

pub(super) fn handle_skills_get(
    state: &ServerState,
    request: &JsonRpcRequest,
    id: Value,
) -> StatelessDispatchOutcome {
    let params = match parse_params::<GetSkillRequestParams>(request) {
        Ok(params) => params,
        Err(message) => return invalid_params(id, message),
    };
    match SkillCatalogProvider.get_skill(&params.uri, &state.catalog) {
        Ok(result) => ok(id, result),
        Err(error) => provider_error(id, error),
    }
}

pub(super) fn handle_resources_directory_read(
    state: &ServerState,
    request: &JsonRpcRequest,
    id: Value,
) -> StatelessDispatchOutcome {
    let params = match parse_params::<ReadResourceDirectoryRequestParams>(request) {
        Ok(params) => params,
        Err(message) => return invalid_params(id, message),
    };
    let offset = match cursor_offset(params.cursor.as_deref()) {
        Ok(offset) => offset,
        Err(message) => return invalid_params(id, message),
    };
    let mut result = match SkillCatalogProvider.read_skill_directory(&params.uri, &state.catalog) {
        Ok(result) => result,
        Err(error) => return provider_error(id, error),
    };
    match page(&mut result.resources, offset, DIRECTORY_PAGE_SIZE) {
        Ok(cursor) => result.next_cursor = cursor,
        Err(message) => return invalid_params(id, message),
    }
    ok(id, result)
}

pub(super) fn handle_resources_read(
    state: &ServerState,
    request: &JsonRpcRequest,
    id: Value,
) -> Option<StatelessDispatchOutcome> {
    if !extension_enabled(state) {
        return None;
    }
    let uri = request.params.as_ref()?.get("uri")?.as_str()?;
    dcc_mcp_skills::skill_content::parse_skill_uri(uri)?;
    Some(
        match SkillCatalogProvider.read_skill_resource(uri, &state.catalog) {
            Ok(result) => ok(id, result),
            Err(error) => provider_error(id, error),
        },
    )
}

pub(super) fn list_skill_resources(state: &ServerState) -> Vec<McpResource> {
    if extension_enabled(state) {
        SkillCatalogProvider.list_skill_resources(&state.catalog)
    } else {
        Vec::new()
    }
}

fn page<T>(items: &mut Vec<T>, offset: usize, size: usize) -> Result<Option<String>, &'static str> {
    if offset > items.len() {
        return Err("cursor is past the end of the listing");
    }
    let end = offset.saturating_add(size).min(items.len());
    let cursor = (end < items.len()).then(|| encode_cursor(end));
    items.truncate(end);
    items.drain(..offset);
    Ok(cursor)
}

fn provider_error(id: Value, error: ProviderError) -> StatelessDispatchOutcome {
    match error {
        ProviderError::Internal(_) => {
            debug!(%error, "skills: catalog operation failed");
            StatelessDispatchOutcome::Response(
                serde_json::to_value(JsonRpcResponse::internal_error(
                    Some(id),
                    "Skill catalog operation failed",
                ))
                .expect("skill error is serializable"),
            )
        }
        ProviderError::NotFound(message)
        | ProviderError::MissingArg(message)
        | ProviderError::NotEnabled(message) => invalid_params(id, message),
    }
}

// ── Params / response helpers ──────────────────────────────────────────────

fn parse_params<T: serde::de::DeserializeOwned>(request: &JsonRpcRequest) -> Result<T, String> {
    let params = request
        .params
        .clone()
        .ok_or_else(|| "Missing params".to_string())?;
    serde_json::from_value::<T>(params).map_err(|_| "Invalid params".to_string())
}

fn list_offset(request: &JsonRpcRequest) -> Result<usize, String> {
    let Some(params) = request.params.as_ref() else {
        return Ok(0);
    };
    let Some(cursor) = params.get("cursor") else {
        return Ok(0);
    };
    let Some(cursor) = cursor.as_str() else {
        return Err("cursor must be a string".to_string());
    };
    cursor_offset(Some(cursor))
}

fn cursor_offset(cursor: Option<&str>) -> Result<usize, String> {
    let Some(cursor) = cursor else {
        return Ok(0);
    };
    if cursor.len() > 40 || !cursor.is_ascii() {
        return Err("cursor is not a valid pagination cursor".to_string());
    }
    dcc_mcp_jsonrpc::decode_cursor(cursor)
        .ok_or_else(|| "cursor is not a valid pagination cursor".to_string())
}

fn ok<T: serde::Serialize>(id: Value, result: T) -> StatelessDispatchOutcome {
    match serde_json::to_value(result) {
        Ok(result) => StatelessDispatchOutcome::Response(
            serde_json::to_value(JsonRpcResponse::success(Some(id), result)).unwrap_or(Value::Null),
        ),
        Err(error) => {
            debug!(%error, "skills: result serialization failed");
            StatelessDispatchOutcome::Response(
                serde_json::to_value(JsonRpcResponse::internal_error(
                    Some(id),
                    "Skill result serialization failed",
                ))
                .unwrap_or(Value::Null),
            )
        }
    }
}

fn invalid_params(id: Value, message: impl Into<String>) -> StatelessDispatchOutcome {
    StatelessDispatchOutcome::Response(
        serde_json::to_value(JsonRpcResponse::error(
            Some(id),
            // The extension mandates -32602 for an unknown skill URI and for a
            // `resources/directory/read` URI that is not a directory.
            error_codes::INVALID_PARAMS,
            message.into(),
        ))
        .unwrap_or(Value::Null),
    )
}

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;
