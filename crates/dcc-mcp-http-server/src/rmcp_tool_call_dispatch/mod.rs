//! `tools/call` routing for rmcp handlers.

mod adapter_jobs;
mod handlers;
mod helpers;
#[cfg(feature = "mcp-2026-07-28")]
mod schema;
mod thread_route;

pub(crate) use helpers::effective_call_scope;
#[cfg(feature = "mcp-2026-07-28")]
pub(crate) use schema::{stateless_wire_tool, warn_invalid_parameter_schema};

pub use thread_route::{
    ThreadRoutingDispatch, dispatch_action_with_thread_routing,
    dispatch_action_with_thread_routing_with_timeout,
};
pub(crate) use thread_route::{
    dispatch_action_with_thread_routing_cancellable_with_timeout, format_timeout_error,
    resolve_dispatch_timeout, use_main_thread_route, wait_timeout,
};

use serde_json::Value;

use dcc_mcp_jsonrpc::{CallToolMeta, CallToolResult, coerce_tool_arguments_object};
use dcc_mcp_protocols::error_envelope::ToolCallErrorEnvelope;

use crate::dynamic_tools::DYNAMIC_TOOL_PREFIX;
use crate::rmcp_registry_context::RegistryContext;
use crate::rmcp_tool_call_async::{async_dispatch_config, dispatch_async_registry_tool};
use crate::server_state::ServerState;

use handlers::{
    handle_activate_tool_group, handle_deactivate_tool_group, handle_deregister_tool_dynamic,
    handle_describe_action, handle_get_skill_info, handle_jobs_cleanup, handle_jobs_get_status,
    handle_jobs_poll_contract, handle_list_actions, handle_list_dynamic_tools_dynamic,
    handle_list_roots, handle_list_skills, handle_load_skill, handle_register_tool_dynamic,
    handle_search_skills, handle_search_tools, handle_unload_skill, route_dynamic_execution,
};
#[cfg(feature = "mcp-2026-07-28")]
pub(crate) use helpers::project_mcp_task_result;
use helpers::{
    attach_next_tools_meta, call_dcc_scope, capability_gate_result, dispatch_err_result,
    dispatch_json_result, handle_stub_tool, project_registry_result, readiness_gate_result,
    resolve_action_name, with_dispatch_dcc_scope,
};
use thread_route::execute_threaded_dispatch;

/// Decode rmcp request `_meta` into our JSON-RPC [`CallToolMeta`] shape.
pub(crate) fn call_meta_from_rmcp(
    meta: Option<&rmcp::model::RequestMetaObject>,
) -> Option<CallToolMeta> {
    meta.and_then(|m| serde_json::from_value(serde_json::to_value(m).ok()?).ok())
}

/// Central entry — mirrors JSON-RPC [`resolve_tool_call`] + registry dispatch (#727736b-era).
pub async fn dispatch_rmcp_tool_call(
    state: &ServerState,
    registry_ctx: &RegistryContext,
    session_id: Option<&str>,
    tool_name: &str,
    arguments: Option<Value>,
    call_meta: Option<&CallToolMeta>,
) -> Result<CallToolResult, String> {
    match dispatch_tool_call(
        state,
        registry_ctx,
        session_id,
        tool_name,
        arguments,
        call_meta,
        false,
    )
    .await?
    {
        ToolCallReply::Complete(result) => Ok(result),
        #[cfg(feature = "mcp-2026-07-28")]
        ToolCallReply::Task(_) => unreachable!("standard dispatch cannot create an MCP task"),
    }
}

pub(crate) enum ToolCallReply {
    Complete(CallToolResult),
    #[cfg(feature = "mcp-2026-07-28")]
    Task(Result<rmcp::model::CreateTaskResult, String>),
}

pub(crate) async fn dispatch_tool_call(
    state: &ServerState,
    registry_ctx: &RegistryContext,
    session_id: Option<&str>,
    tool_name: &str,
    arguments: Option<Value>,
    call_meta: Option<&CallToolMeta>,
    tasks_negotiated: bool,
) -> Result<ToolCallReply, String> {
    let arguments_value = coerce_tool_arguments_object(arguments)?;

    if tool_name == "call_action" && state.features.lazy_actions {
        return handle_call_action_async(
            state,
            registry_ctx,
            session_id,
            call_meta,
            arguments_value,
            tasks_negotiated,
        )
        .await;
    }

    let result = match tool_name {
        "list_roots" => handle_list_roots(state, session_id),
        "list_skills" => handle_list_skills(state, &arguments_value).await,
        "get_skill_info" => handle_get_skill_info(state, &arguments_value).await,
        "load_skill" => handle_load_skill(state, registry_ctx, &arguments_value, session_id).await,
        "unload_skill" => {
            handle_unload_skill(state, registry_ctx, &arguments_value, session_id).await
        }
        "search_skills" => handle_search_skills(state, &arguments_value).await,
        "activate_tool_group" => {
            handle_activate_tool_group(state, &arguments_value, session_id).await
        }
        "deactivate_tool_group" => {
            handle_deactivate_tool_group(state, &arguments_value, session_id).await
        }
        "search_tools" => handle_search_tools(state, &arguments_value).await,
        "jobs_get_status" => handle_jobs_get_status(state, &arguments_value),
        "jobs_poll_contract" => handle_jobs_poll_contract(state, &arguments_value),
        "jobs_cleanup" => handle_jobs_cleanup(state, &arguments_value).await,
        "register_tool" => handle_register_tool_dynamic(state, session_id, &arguments_value),
        "deregister_tool" => handle_deregister_tool_dynamic(state, session_id, &arguments_value),
        "list_dynamic_tools" => handle_list_dynamic_tools_dynamic(state, session_id),
        "list_actions" if state.features.lazy_actions => {
            handle_list_actions(state, &arguments_value)
        }
        "describe_action" if state.features.lazy_actions => Ok(handle_describe_action(
            state,
            &arguments_value,
            session_id,
            call_dcc_scope(call_meta, Some(&arguments_value))
                .or_else(|| state.host_dcc_type.clone()),
        )),
        name => {
            return dispatch_non_core_tool(
                state,
                registry_ctx,
                session_id,
                call_meta,
                name,
                arguments_value,
                tasks_negotiated,
            )
            .await;
        }
    };
    Ok(ToolCallReply::Complete(result))
}

async fn dispatch_non_core_tool(
    state: &ServerState,
    registry_ctx: &RegistryContext,
    session_id: Option<&str>,
    call_meta: Option<&CallToolMeta>,
    tool_name: &str,
    arguments_value: Value,
    tasks_negotiated: bool,
) -> Result<ToolCallReply, String> {
    if let Some(r) = handle_stub_tool(state, tool_name) {
        return Ok(ToolCallReply::Complete(r));
    }
    if tool_name.starts_with(DYNAMIC_TOOL_PREFIX)
        && let Some(r) =
            route_dynamic_execution(state, session_id, tool_name, arguments_value.clone())
    {
        return Ok(ToolCallReply::Complete(r));
    }
    dispatch_registry_tool(
        state,
        registry_ctx,
        session_id,
        call_meta,
        tool_name,
        arguments_value,
        tasks_negotiated,
    )
    .await
}

async fn handle_call_action_async(
    state: &ServerState,
    registry_ctx: &RegistryContext,
    session_id: Option<&str>,
    call_meta: Option<&CallToolMeta>,
    arguments_value: Value,
    tasks_negotiated: bool,
) -> Result<ToolCallReply, String> {
    let args = &arguments_value;
    let id = match args.get("id").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => {
            return Ok(ToolCallReply::Complete(CallToolResult::error(
                "Missing required parameter: id",
            )));
        }
    };

    if matches!(
        id.as_str(),
        "list_actions" | "describe_action" | "call_action"
    ) {
        let envelope = ToolCallErrorEnvelope::new(
            "registry",
            "RECURSIVE_META_CALL",
            format!("`call_action` refuses to dispatch meta-tool `{id}`."),
        )
        .with_hint("Call the meta-tool directly via tools/call instead.");
        return Ok(ToolCallReply::Complete(CallToolResult::error(
            envelope.to_json().to_string(),
        )));
    }

    let inner_args = args.get("args").cloned();

    Box::pin(dispatch_tool_call(
        state,
        registry_ctx,
        session_id,
        &id,
        inner_args,
        call_meta,
        tasks_negotiated,
    ))
    .await
}

async fn dispatch_registry_tool(
    state: &ServerState,
    registry_ctx: &RegistryContext,
    session_id: Option<&str>,
    call_meta: Option<&CallToolMeta>,
    tool_name: &str,
    call_params: Value,
    #[cfg_attr(not(feature = "mcp-2026-07-28"), allow(unused_variables))] tasks_negotiated: bool,
) -> Result<ToolCallReply, String> {
    let resolved_name = resolve_action_name(state, tool_name);
    // Prefer the DCC-scoped action the caller selected during discovery. A
    // standard MCP call carries no scope, so default to the configured host
    // DCC — the same scope `tools/list` renders. Without either, keep global
    // resolution. This keeps list → describe → call on the same entry.
    let dcc_scope = effective_call_scope(state, call_meta, Some(&call_params));
    // A scoped lookup already covers exact host, `any` and untyped entries.
    // Never fall back to the global name map for a scoped call: after a skill
    // is unloaded the global slot may hold a different host's same-name tool
    // that is no longer discoverable under this scope.
    let action_meta = match if let Some(ref scope) = dcc_scope {
        state.registry.get_action(&resolved_name, Some(scope))
    } else {
        state.registry.get_action(&resolved_name, None)
    } {
        Some(meta) => meta,
        None => {
            let envelope = ToolCallErrorEnvelope::new(
                "registry",
                "ACTION_NOT_FOUND",
                format!("Unknown tool: {tool_name}"),
            )
            .with_hint(
                "Use tools/list to see available tools, or load a skill first with load_skill."
                    .to_string(),
            );
            return Ok(ToolCallReply::Complete(CallToolResult::error(
                envelope.to_json().to_string(),
            )));
        }
    };

    if let Some(r) = capability_gate_result(state, &resolved_name, &action_meta) {
        return Ok(ToolCallReply::Complete(r));
    }
    if let Some(r) = readiness_gate_result(state, registry_ctx, tool_name) {
        return Ok(ToolCallReply::Complete(r));
    }

    // Both paths forward the resolved DCC scope so the dispatcher validates
    // and runs the same registration that discovery and `tools/list` selected.
    let dispatch_meta = with_dispatch_dcc_scope(call_meta, dcc_scope.as_deref());

    #[cfg(feature = "mcp-2026-07-28")]
    if tasks_negotiated
        && action_meta.execution.is_deferred()
        && action_meta.job_strategy != dcc_mcp_models::JobStrategy::Isolated
    {
        let task = crate::rmcp_tool_call_async::dispatch_mcp_task(
            state,
            resolved_name,
            call_params,
            dispatch_meta.clone(),
            action_meta,
        )
        .await;
        return Ok(ToolCallReply::Task(task));
    }

    if let Some(cfg) = async_dispatch_config(call_meta, &action_meta) {
        return Ok(ToolCallReply::Complete(
            dispatch_async_registry_tool(
                state,
                session_id,
                resolved_name,
                call_params,
                dispatch_meta,
                cfg,
            )
            .await,
        ));
    }

    let dispatch_out = execute_threaded_dispatch(
        state,
        &resolved_name,
        call_params.clone(),
        dispatch_meta,
        action_meta.thread_affinity,
        action_meta.enforce_thread_affinity,
        action_meta.timeout_hint_secs,
    )
    .await;

    Ok(ToolCallReply::Complete(project_registry_result(
        state,
        &resolved_name,
        &action_meta,
        dispatch_out,
    )))
}

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;
