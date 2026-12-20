//! `initialize` negotiation for the rmcp handler (issue #239, #354, delta tools).

#![allow(deprecated)]

use std::collections::BTreeMap;

use rmcp::model::{
    ClientCapabilities, ExperimentalCapabilities, InitializeRequestParams, InitializeResult,
    JsonObject, ProtocolVersion, ServerCapabilities,
};
use serde_json::{Value, json};

use crate::server_state::ServerState;
use dcc_mcp_jsonrpc::{DELTA_TOOLS_UPDATE_CAP, negotiate_protocol_version};

fn parse_protocol_version(raw: &str) -> ProtocolVersion {
    serde_json::from_value(json!(raw)).unwrap_or_default()
}

/// Build negotiated server capabilities + session flags from client params.
pub(crate) fn build_initialize_result(
    state: &ServerState,
    session_id: Option<&str>,
    params: &InitializeRequestParams,
    skills_extension_enabled: bool,
    completions_enabled: bool,
) -> InitializeResult {
    let negotiated = negotiate_protocol_version(Some(params.protocol_version.as_str()));

    let client_wants_delta = params
        .capabilities
        .experimental
        .as_ref()
        .and_then(|e| e.get(DELTA_TOOLS_UPDATE_CAP))
        .and_then(|d| d.get("enabled"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let client_supports_roots = params.capabilities.roots.is_some();

    if let Some(sid) = session_id {
        let _ = state.sessions.set_protocol_version(sid, negotiated);
        let _ = state
            .sessions
            .set_supports_delta_tools(sid, client_wants_delta);
        let _ = state
            .sessions
            .set_supports_roots(sid, client_supports_roots);
    }

    let mut result = InitializeResult::new(server_capabilities(
        state,
        client_wants_delta,
        skills_extension_enabled,
        completions_enabled,
    ));
    result.protocol_version = parse_protocol_version(negotiated);
    result.server_info =
        rmcp::model::Implementation::new(state.server_name.clone(), state.server_version.clone());
    result.instructions = Some(
        "Direct DCC workflow: search_tools(query) or search_skills(query), inspect get_skill_info(skill_name), load_skill only when needed, then tools/call. tools/list is paginated; follow nextCursor if you list it."
            .to_string(),
    );
    result
}

/// Lenient parse for clients that omit `protocolVersion` (falls back to latest).
pub(crate) fn build_initialize_result_from_value(
    state: &ServerState,
    session_id: Option<&str>,
    params: Option<&Value>,
    skills_extension_enabled: bool,
    completions_enabled: bool,
) -> InitializeResult {
    let p = params.cloned().unwrap_or(json!({}));
    let capabilities: ClientCapabilities =
        serde_json::from_value(p.get("capabilities").cloned().unwrap_or(json!({})))
            .unwrap_or_default();
    let client_info = p
        .get("clientInfo")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_else(|| rmcp::model::Implementation::new("unknown", "0"));

    let mut init_params = InitializeRequestParams::new(capabilities, client_info);
    if let Some(version) = p.get("protocolVersion").and_then(|v| v.as_str()) {
        init_params = init_params.with_protocol_version(parse_protocol_version(version));
    }
    build_initialize_result(
        state,
        session_id,
        &init_params,
        skills_extension_enabled,
        completions_enabled,
    )
}

pub(crate) fn server_capabilities(
    state: &ServerState,
    client_wants_delta: bool,
    skills_extension_enabled: bool,
    completions_enabled: bool,
) -> ServerCapabilities {
    let mut caps = match (
        state.features.enable_resources,
        state.features.enable_prompts,
    ) {
        (true, true) => ServerCapabilities::builder()
            .enable_logging()
            .enable_tools()
            .enable_tool_list_changed()
            .enable_resources()
            .enable_resources_list_changed()
            .enable_resources_subscribe()
            .enable_prompts()
            .build(),
        (true, false) => ServerCapabilities::builder()
            .enable_logging()
            .enable_tools()
            .enable_tool_list_changed()
            .enable_resources()
            .enable_resources_list_changed()
            .enable_resources_subscribe()
            .build(),
        (false, true) => ServerCapabilities::builder()
            .enable_logging()
            .enable_tools()
            .enable_tool_list_changed()
            .enable_prompts()
            .build(),
        (false, false) => ServerCapabilities::builder()
            .enable_logging()
            .enable_tools()
            .enable_tool_list_changed()
            .build(),
    };
    if client_wants_delta {
        let mut enabled = JsonObject::new();
        enabled.insert("enabled".to_string(), json!(true));
        let mut experimental: ExperimentalCapabilities = BTreeMap::new();
        experimental.insert(DELTA_TOOLS_UPDATE_CAP.to_string(), enabled);
        caps.experimental = Some(experimental);
    }
    if skills_extension_enabled {
        let mut extensions = BTreeMap::new();
        extensions.insert(
            "io.modelcontextprotocol/skills".to_string(),
            serde_json::json!({"directoryRead": true})
                .as_object()
                .cloned()
                .unwrap_or_default(),
        );
        caps.extensions = Some(extensions);
    }
    if completions_enabled {
        caps.completions = Some(JsonObject::new());
    }
    caps
}
