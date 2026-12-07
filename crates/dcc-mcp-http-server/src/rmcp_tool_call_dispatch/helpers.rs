//! Shared helpers for rmcp `tools/call` dispatch (gates, results, notifications).

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::{Value, json};

use dcc_mcp_actions::registry::ToolMeta;
use dcc_mcp_gateway_core::capability_naming::{decode_skill_tool_name, extract_bare_tool_name};
use dcc_mcp_jsonrpc::{
    CallToolResult, DELTA_TOOLS_METHOD, NotificationBuilder, ToolContent,
    error_codes::{BACKEND_NOT_READY, CAPABILITY_MISSING},
};
use dcc_mcp_models::NextTools;
use dcc_mcp_protocols::error_envelope::ToolCallErrorEnvelope;

use crate::mcp_tool_catalog::missing_capabilities;
use crate::mcp_tool_list_builder::{group_stub_name, parse_group_stub_name};
use crate::rmcp_registry_context::RegistryContext;
use crate::server_state::{BareNameIndex, ServerState};
use crate::session::SessionManager;

use super::adapter_jobs::attach_direct_adapter_job_contract;

const MAX_INLINE_IMAGE_BASE64_BYTES: usize = 32 * 1024 * 1024;
const NATIVE_IMAGE_PLACEHOLDER: &str = "<omitted; see native MCP image content>";
const INVALID_IMAGE_PLACEHOLDER: &str = "<omitted; invalid inline image data>";

pub(super) fn project_registry_result(
    state: &ServerState,
    name: &str,
    action: &dcc_mcp_actions::registry::ToolMeta,
    output: Result<Value, String>,
) -> CallToolResult {
    let mut result = match output {
        Ok(mut output) => {
            attach_direct_adapter_job_contract(state, action, &mut output);
            dispatch_json_result(output)
        }
        Err(error) => dispatch_err_result(name, error),
    };
    attach_next_tools_meta(&mut result, &action.next_tools);
    result
}

#[cfg(feature = "mcp-2026-07-28")]
pub(crate) fn project_mcp_task_result(
    state: &ServerState,
    name: &str,
    action: &dcc_mcp_actions::registry::ToolMeta,
    output: Result<Value, String>,
) -> Result<Value, String> {
    let result = project_registry_result(state, name, action, output);
    let mut value = serde_json::to_value(result).map_err(|error| error.to_string())?;
    let server_info = dcc_mcp_jsonrpc::ServerInfo {
        name: state.server_name.clone(),
        version: state.server_version.clone(),
    };
    let payload = value
        .as_object_mut()
        .ok_or("Unexpected tool result shape")?;
    dcc_mcp_jsonrpc::complete_modern_result("tools/call", payload, &server_info)?;
    Ok(value)
}

fn notify_tools_list_changed(sessions: &SessionManager, session_id: &str) {
    let event = NotificationBuilder::new("notifications/tools/list_changed")
        .with_empty_params()
        .as_sse_event();
    sessions.push_event(session_id, event);
}

pub(in crate::rmcp_tool_call_dispatch) fn notify_tools_changed(
    sessions: &SessionManager,
    session_id: &str,
    added: &[String],
    removed: &[String],
) {
    if sessions.supports_delta_tools(session_id) {
        let event = NotificationBuilder::new(DELTA_TOOLS_METHOD)
            .with_params(json!({ "added": added, "removed": removed }))
            .as_sse_event();
        sessions.push_event(session_id, event);
    } else {
        notify_tools_list_changed(sessions, session_id);
    }
}

pub(crate) fn attach_next_tools_meta(result: &mut CallToolResult, next_tools: &NextTools) {
    let list = if result.is_error {
        &next_tools.on_failure
    } else {
        &next_tools.on_success
    };
    if list.is_empty() {
        return;
    }
    let key = if result.is_error {
        "on_failure"
    } else {
        "on_success"
    };
    let mut next_tools_meta = serde_json::Map::new();
    next_tools_meta.insert(
        key.to_string(),
        Value::Array(
            list.iter()
                .map(|name| Value::String(name.clone()))
                .collect(),
        ),
    );
    let meta = result.meta.get_or_insert_with(serde_json::Map::new);
    meta.insert("dcc.next_tools".to_string(), Value::Object(next_tools_meta));
}

fn build_bare_name_index(state: &ServerState, generation: u64) -> BareNameIndex {
    // Use the same host-scoped view as `tools/list`. A global listing can keep
    // a foreign host's same-name entry, which would publish a bare name the
    // scoped `get_action` lookup cannot resolve (ACTION_NOT_FOUND).
    let mut actions = state
        .registry
        .list_actions_arc(state.host_dcc_type.as_deref());
    // Deterministic ordering: enabled tools win over disabled ones, then lexicographical by name.
    actions.sort_by(|a, b| {
        (!a.enabled)
            .cmp(&!b.enabled)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut by_skill_bare = HashMap::new();
    let mut by_bare = HashMap::new();
    for meta in actions {
        let Some(skill_name) = meta.skill_name.as_deref() else {
            continue;
        };
        if skill_name.is_empty() {
            continue;
        }
        let bare = extract_bare_tool_name(skill_name, &meta.name);
        by_skill_bare
            .entry((skill_name.to_string(), bare.to_string()))
            .or_insert_with(|| meta.name.clone());
        by_bare
            .entry(bare.to_string())
            .or_insert_with(|| meta.name.clone());
    }

    BareNameIndex {
        initialized: true,
        generation,
        host_dcc_type: state.host_dcc_type.clone(),
        by_skill_bare,
        by_bare,
    }
}

fn should_replace_bare_name_index(
    observed: &BareNameIndex,
    candidate_gen: u64,
    host_dcc_type: Option<&str>,
) -> bool {
    !observed.initialized
        || !observed.is_for_host(host_dcc_type)
        || observed.generation < candidate_gen
}

/// DCC scope carried by a call request, if the caller selected one.
///
/// Discovery can return a host-scoped variant when several hosts register the
/// same tool name. Execution must resolve that same variant, so the scope is
/// read from `_meta.dcc.scope` (or a top-level `dcc` argument for describe).
pub(crate) fn call_dcc_scope(
    call_meta: Option<&dcc_mcp_jsonrpc::CallToolMeta>,
    arguments: Option<&Value>,
) -> Option<String> {
    let from_meta = call_meta
        .and_then(|meta| meta.dcc.as_ref())
        .and_then(|dcc| dcc.scope.as_deref())
        .map(str::trim)
        .filter(|scope| !scope.is_empty());
    if from_meta.is_some() {
        return from_meta.map(str::to_string);
    }
    arguments
        .and_then(|args| args.get("dcc").and_then(Value::as_str))
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
        .map(str::to_string)
}

/// Effective DCC scope for a call: the caller-selected host, then the
/// configured host default. Preflight and dispatch must both use this so a
/// valid call is never rejected against a different host's parameter schema.
pub(crate) fn effective_call_scope(
    state: &ServerState,
    call_meta: Option<&dcc_mcp_jsonrpc::CallToolMeta>,
    arguments: Option<&Value>,
) -> Option<String> {
    call_dcc_scope(call_meta, arguments).or_else(|| state.host_dcc_type.clone())
}

/// Attach the resolved DCC scope to the `_meta` forwarded to the dispatcher.
///
/// The dispatcher selects both the validation schema and the handler from the
/// same registration. When a call omits `_meta.dcc.scope` (a standard MCP
/// `tools/call`), the scope resolved from the configured host must still reach
/// it; otherwise only metadata is scoped while the handler falls back to the
/// last globally registered same-name tool.
pub(crate) fn with_dispatch_dcc_scope(
    call_meta: Option<&dcc_mcp_jsonrpc::CallToolMeta>,
    dcc_scope: Option<&str>,
) -> Option<Value> {
    let mut value = call_meta.and_then(|meta| serde_json::to_value(meta).ok());
    let scope = dcc_scope.filter(|scope| !scope.trim().is_empty());
    if let Some(scope) = scope {
        let map = value.get_or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Value::Object(map) = map {
            let dcc = map
                .entry("dcc")
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let Value::Object(dcc) = dcc {
                dcc.insert("scope".to_string(), Value::String(scope.to_string()));
            }
        }
    }
    // An rmcp request without dcc-specific metadata still deserializes to a
    // default CallToolMeta, which serializes to `{}`. Forwarding that injects a
    // spurious `_meta: {}` into handler params; handlers that echo their args
    // then break their argument contract. Only forward metadata that carries
    // something meaningful.
    match value {
        Some(Value::Object(map)) if map.is_empty() => None,
        other => other,
    }
}

pub(crate) fn resolve_action_name(state: &ServerState, tool_name: &str) -> String {
    let host = state.host_dcc_type.as_deref();
    // An exact name is only a shortcut when it resolves to this host's scoped
    // action; otherwise fall through to the host-scoped bare-name index below.
    if host.is_none() && state.registry.contains_action(tool_name) {
        return tool_name.to_string();
    }
    if host.is_some() && state.registry.get_action(tool_name, host).is_some() {
        return tool_name.to_string();
    }

    let mut index = state.bare_name_index.load();
    loop {
        let current_gen = state.registry.generation();
        if index.initialized && index.is_for_host(host) && index.generation >= current_gen {
            break;
        }
        let rebuilt = Arc::new(build_bare_name_index(state, current_gen));
        loop {
            let observed = state.bare_name_index.load();
            if !should_replace_bare_name_index(&observed, current_gen, host) {
                index = observed;
                break;
            }
            let prev = state
                .bare_name_index
                .compare_and_swap(&*observed, Arc::clone(&rebuilt));
            if Arc::ptr_eq(&prev, &observed) {
                index = state.bare_name_index.load();
                break;
            }
        }
        if index.initialized
            && index.is_for_host(host)
            && index.generation >= state.registry.generation()
        {
            break;
        }
    }

    if let Some((skill_part, bare_tool)) = decode_skill_tool_name(tool_name) {
        if let Some(resolved) = index
            .by_skill_bare
            .get(&(skill_part.to_string(), bare_tool.to_string()))
        {
            return resolved.clone();
        }
        return tool_name.to_string();
    }

    if let Some(resolved) = index.by_bare.get(tool_name) {
        return resolved.clone();
    }

    tool_name.to_string()
}

pub(crate) fn capability_gate_result(
    state: &ServerState,
    resolved_name: &str,
    action_meta: &ToolMeta,
) -> Option<CallToolResult> {
    let missing = missing_capabilities(
        &action_meta.required_capabilities,
        state.declared_capabilities.as_ref(),
    );
    if missing.is_empty() {
        return None;
    }
    let msg = format!(
        "tool {:?} requires capabilities not advertised by this DCC: {}",
        resolved_name,
        missing.join(", ")
    );
    Some(CallToolResult {
        content: vec![ToolContent::Text { text: msg.clone() }],
        structured_content: Some(json!({
            "code": CAPABILITY_MISSING,
            "message": msg,
            "data": {
                "tool": resolved_name,
                "required_capabilities": action_meta.required_capabilities,
                "declared_capabilities": state.declared_capabilities.as_ref(),
                "missing_capabilities": missing,
            }
        })),
        is_error: true,
        meta: None,
    })
}

pub(crate) fn readiness_gate_result(
    _state: &ServerState,
    ctx: &RegistryContext,
    tool_name: &str,
) -> Option<CallToolResult> {
    let report = ctx.readiness.report();
    if report.is_ready() {
        return None;
    }
    tracing::warn!(
        tool = tool_name,
        readiness.process = report.process,
        readiness.dcc = report.dcc,
        readiness.skill_catalog = report.skill_catalog,
        readiness.dispatcher = report.dispatcher,
        readiness.host_execution_bridge = report.host_execution_bridge,
        readiness.main_thread_executor = report.main_thread_executor,
        "tools/call refused: backend not ready (issue #714)"
    );
    let msg = format!(
        "Backend is not ready yet: {}. \
         Refusing to queue `tools/call` for `{tool_name}` — retry once \
         `/v1/readyz` reports ready.",
        report.status_hint()
    );
    Some(CallToolResult {
        content: vec![ToolContent::Text { text: msg.clone() }],
        structured_content: Some(json!({
            "code": BACKEND_NOT_READY,
            "message": msg,
            "data": {
                "tool": tool_name,
                "readiness": {
                    "process": report.process,
                    "dcc": report.dcc,
                    "skill_catalog": report.skill_catalog,
                    "dispatcher": report.dispatcher,
                    "host_execution_bridge": report.host_execution_bridge,
                    "main_thread_executor": report.main_thread_executor,
                }
            }
        })),
        is_error: true,
        meta: None,
    })
}

pub(crate) fn dispatch_json_result(output: Value) -> CallToolResult {
    let mut safe_output = output;
    let rich_image = take_native_rich_image(&mut safe_output);
    let is_error = safe_output.get("success").and_then(Value::as_bool) == Some(false);
    let text = serde_json::to_string(&safe_output).unwrap_or_else(|_| safe_output.to_string());
    let mut content = vec![ToolContent::Text { text }];
    content.extend(rich_image);
    CallToolResult {
        content,
        structured_content: Some(safe_output),
        is_error,
        meta: None,
    }
}

fn take_native_rich_image(output: &mut Value) -> Option<ToolContent> {
    let rich = output.pointer_mut("/context/__rich__")?.as_object_mut()?;
    if rich.get("kind").and_then(Value::as_str) != Some("image") {
        return None;
    }

    let data = rich.remove("data");
    rich.insert(
        "data".to_string(),
        Value::String(INVALID_IMAGE_PLACEHOLDER.to_string()),
    );
    let encoded = match data {
        Some(Value::String(data)) => data,
        Some(_) => {
            record_native_image_error(rich, "image data must be a base64 string");
            return None;
        }
        None => {
            record_native_image_error(rich, "missing image data");
            return None;
        }
    };
    let Some(mime_type) = rich
        .get("mime")
        .and_then(Value::as_str)
        .map(|mime| mime.trim().to_ascii_lowercase())
        .filter(|mime| {
            matches!(
                mime.as_str(),
                "image/png" | "image/jpeg" | "image/jpg" | "image/webp" | "image/gif"
            )
        })
    else {
        record_native_image_error(rich, "unsupported or missing image MIME type");
        return None;
    };
    let encoded = encoded.trim();
    if encoded.len() > MAX_INLINE_IMAGE_BASE64_BYTES {
        record_native_image_error(rich, "inline image exceeds the 32 MiB base64 limit");
        return None;
    }
    match BASE64_STANDARD.decode(encoded) {
        Ok(bytes) if !bytes.is_empty() => {}
        Ok(_) => {
            record_native_image_error(rich, "decoded image data is empty");
            return None;
        }
        Err(_) => {
            record_native_image_error(rich, "invalid base64 image data");
            return None;
        }
    }

    rich.insert(
        "data".to_string(),
        Value::String(NATIVE_IMAGE_PLACEHOLDER.to_string()),
    );
    rich.remove("native_image_error");
    Some(ToolContent::Image {
        data: encoded.to_string(),
        mime_type,
    })
}

fn record_native_image_error(rich: &mut serde_json::Map<String, Value>, message: &str) {
    rich.insert(
        "native_image_error".to_string(),
        Value::String(message.to_string()),
    );
}

pub(crate) fn dispatch_err_result(tool_name: &str, msg: impl Into<String>) -> CallToolResult {
    let err_msg = msg.into();
    // `DispatchError::HandlerError`'s Display impl prefixes messages with
    // "handler error: ". The synchronous thread-routed path stringifies the
    // error before it reaches us, so look through that prefix to keep
    // structured codes (SPLIT_PHASE, TIMEOUT) intact on the wire.
    let code_msg = err_msg.strip_prefix("handler error: ").unwrap_or(&err_msg);
    if let Some((code, detail)) = code_msg
        .split_once(": ")
        .filter(|(prefix, _)| prefix.starts_with(crate::split_phase::SPLIT_PHASE_ERROR_PREFIX))
    {
        let envelope = ToolCallErrorEnvelope::new("instance", code, detail);
        let structured = serde_json::from_str::<Value>(&envelope.to_json()).ok();
        return CallToolResult {
            content: vec![ToolContent::Text {
                text: envelope.to_json(),
            }],
            structured_content: structured,
            is_error: true,
            meta: None,
        };
    }
    if let Some(detail) = code_msg.strip_prefix("TIMEOUT: ") {
        let envelope = ToolCallErrorEnvelope::new(
            "instance",
            dcc_mcp_protocols::error_envelope::codes::TIMEOUT,
            detail,
        );
        let structured = serde_json::from_str::<Value>(&envelope.to_json()).ok();
        return CallToolResult {
            content: vec![ToolContent::Text {
                text: envelope.to_json(),
            }],
            structured_content: structured,
            is_error: true,
            meta: None,
        };
    }
    if err_msg.contains("no handler registered") {
        let envelope = ToolCallErrorEnvelope::new(
            "instance",
            "NO_HANDLER",
            format!("Tool '{tool_name}' is registered but has no handler."),
        )
        .with_hint("Register a handler via ToolDispatcher.register_handler().");
        return CallToolResult::error(envelope.to_json());
    }
    CallToolResult::error(err_msg)
}

fn resolve_group_stub(state: &ServerState, tool_name: &str) -> Option<(Option<String>, String)> {
    const HASHED_PREFIX: &str = "__group__scoped_";
    let hashed = tool_name.strip_prefix(HASHED_PREFIX).is_some_and(|value| {
        value.len() == 16 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    if !hashed {
        return parse_group_stub_name(tool_name)
            .map(|(skill, group)| (skill.map(str::to_owned), group.to_owned()));
    }

    // ponytail: hashed stubs are an error path, so recover their display target
    // with one registry scan instead of maintaining another runtime lookup map.
    let mut matches = state
        .registry
        .list_actions_arc(None)
        .into_iter()
        .filter(|meta| !meta.enabled && !meta.group.is_empty())
        .filter_map(|meta| {
            (group_stub_name(meta.skill_name.as_deref(), &meta.group) == tool_name)
                .then_some((meta.skill_name.clone(), meta.group.clone()))
        });
    let target = matches.next()?;
    (!matches.any(|candidate| candidate != target)).then_some(target)
}

pub(crate) fn handle_stub_tool(state: &ServerState, tool_name: &str) -> Option<CallToolResult> {
    if let Some(skill_name) = tool_name.strip_prefix("__skill__") {
        let envelope = ToolCallErrorEnvelope::new(
            "gateway",
            "SKILL_NOT_LOADED",
            format!("Skill '{skill_name}' is not loaded."),
        )
        .with_hint(format!(
            "Call load_skill with skill_name=\"{skill_name}\" to register its tools, \
             then call the specific tool you need."
        ));
        return Some(CallToolResult::error(envelope.to_json().to_string()));
    }
    if let Some((skill_name, group_name)) = resolve_group_stub(state, tool_name) {
        let envelope = ToolCallErrorEnvelope::new(
            "gateway",
            "GROUP_NOT_ACTIVATED",
            match skill_name.as_deref() {
                Some(skill_name) => {
                    format!("Tool group '{group_name}' in skill '{skill_name}' is inactive.")
                }
                None => format!("Tool group '{group_name}' is inactive."),
            },
        )
        .with_hint(match skill_name.as_deref() {
            Some(skill_name) => format!(
                "Call activate_tool_group(group_name=\"{group_name}\", \
                 skill_name=\"{skill_name}\") to enable its tools, then re-list with tools/list."
            ),
            None => format!(
                "Call activate_tool_group with group=\"{group_name}\" to enable its tools, \
                 then re-list with tools/list."
            ),
        });
        return Some(CallToolResult::error(envelope.to_json().to_string()));
    }
    None
}

// ── Test helpers ───────────────────────────────────────────────────────────
//
// Shared by every `tools/call` dispatch test, including the ones that live in
// their own `*_tests.rs` modules. Kept here rather than in `mod tests` so those
// modules can reuse them without pushing `mod.rs` over the file-size gate.

/// A registry context that reports the backend as ready, so dispatch reaches
/// the handler under test instead of short-circuiting on readiness.
#[cfg(test)]
pub(crate) fn ready_context() -> RegistryContext {
    use dcc_mcp_skill_rest::StaticReadiness;

    RegistryContext {
        resource_provider: None,
        skill_provider: None,
        prompt_provider: None,
        readiness: std::sync::Arc::new(StaticReadiness::fully_ready()),
        on_skill_catalog_mutated: std::sync::Arc::new(|| {}),
    }
}

/// Parse a handler result as JSON, failing with the offending text.
#[cfg(test)]
pub(crate) fn result_text_json(result: &dcc_mcp_jsonrpc::CallToolResult) -> Value {
    serde_json::from_str(result_text(result)).expect("handler text should be JSON")
}

/// The text body of the first content block of a handler result.
#[cfg(test)]
pub(crate) fn result_text(result: &dcc_mcp_jsonrpc::CallToolResult) -> &str {
    let Some(ToolContent::Text { text }) = result.content.first() else {
        panic!("expected text content, got {result:?}");
    };
    text
}

#[cfg(test)]
#[path = "helpers_tests.rs"]
mod tests;
