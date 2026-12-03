//! Skill lifecycle and group MCP tool handlers.

use serde_json::{Value, json};

use crate::mcp_tool_catalog::parse_scope_label;
use crate::rmcp_registry_context::RegistryContext;
use crate::server_state::ServerState;
use dcc_mcp_jsonrpc::CallToolResult;
use dcc_mcp_skills::PathCuaProbe;

use super::super::helpers::notify_tools_changed;
use crate::mcp_tool_list_builder::group_stub_name;
async fn run_skill_blocking<F>(f: F) -> CallToolResult
where
    F: FnOnce() -> CallToolResult + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| CallToolResult::error(format!("skill handler task failed: {e}")))
}

pub(in crate::rmcp_tool_call_dispatch) fn handle_list_roots(
    state: &ServerState,
    session_id: Option<&str>,
) -> CallToolResult {
    let Some(session) = session_id else {
        return CallToolResult::error("list_roots requires Mcp-Session-Id header");
    };
    let roots = state.sessions.get_client_roots(session);
    let payload = json!({
        "supports_roots": state.sessions.supports_roots(session),
        "count": roots.len(),
        "roots": roots,
    });
    CallToolResult::text(serde_json::to_string_pretty(&payload).unwrap_or_default())
}

pub(in crate::rmcp_tool_call_dispatch) async fn handle_list_skills(
    state: &ServerState,
    arguments: &Value,
) -> CallToolResult {
    let state = state.clone();
    let arguments = arguments.clone();
    run_skill_blocking(move || handle_list_skills_sync(&state, &arguments)).await
}

fn handle_list_skills_sync(state: &ServerState, arguments: &Value) -> CallToolResult {
    let status = arguments.get("status").and_then(Value::as_str);
    let include_skipped = arguments
        .get("include_skipped")
        .or_else(|| arguments.get("include_skipped_diagnostics"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || status == Some("skipped");
    if status == Some("skipped") {
        let skipped = state.catalog.skipped_skill_diagnostics(None, None);
        let payload = build_list_skipped_skills_response(skipped, arguments);
        let text = serde_json::to_string_pretty(&payload).unwrap_or_default();
        return CallToolResult::text(text);
    }

    let results = state.catalog.list_skills(status);
    let mut payload =
        dcc_mcp_skills::catalog::list_projection::build_list_skills_response(results, arguments);
    let skipped_count = state.catalog.skipped_count();
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("skipped_count".to_string(), json!(skipped_count));
        if include_skipped {
            let skipped = state.catalog.skipped_skill_diagnostics(None, None);
            obj.insert("skipped".to_string(), json!(skipped));
        }
    }
    let text = serde_json::to_string_pretty(&payload).unwrap_or_default();
    CallToolResult::text(text)
}

fn parse_list_offset(arguments: &Value) -> usize {
    arguments.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize
}

fn parse_list_limit(arguments: &Value) -> Option<usize> {
    arguments.get("limit").and_then(Value::as_u64).map(|n| {
        let n = n as usize;
        if n == 0 {
            0
        } else {
            n.min(dcc_mcp_skills::catalog::list_projection::MAX_LIST_SKILLS_LIMIT)
        }
    })
}

fn build_list_skipped_skills_response(
    mut skipped: Vec<dcc_mcp_skills::SkippedSkillDiagnostic>,
    arguments: &Value,
) -> Value {
    skipped.sort_by(|a, b| a.skill_name.cmp(&b.skill_name));
    let total = skipped.len();
    let offset = parse_list_offset(arguments).min(total);
    let limit = parse_list_limit(arguments);
    let end = match limit {
        Some(limit) => (offset + limit).min(total),
        None => total,
    };
    let page = skipped[offset..end].to_vec();
    let truncated = limit.is_some() && end < total;
    let response_limit = limit.unwrap_or(page.len());

    json!({
        "skills": [],
        "total": total,
        "limit": response_limit,
        "offset": offset,
        "truncated": truncated,
        "skipped_count": total,
        "skipped": page,
    })
}

pub(in crate::rmcp_tool_call_dispatch) async fn handle_get_skill_info(
    state: &ServerState,
    arguments: &Value,
) -> CallToolResult {
    let state = state.clone();
    let arguments = arguments.clone();
    run_skill_blocking(move || handle_get_skill_info_sync(&state, &arguments)).await
}

fn handle_get_skill_info_sync(state: &ServerState, arguments: &Value) -> CallToolResult {
    let skill_name = arguments
        .get("skill_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if skill_name.is_empty() {
        return CallToolResult::error("Missing required parameter: skill_name");
    }
    if let Some(diagnostic) = state.catalog.skipped_skill_diagnostic(skill_name) {
        let payload = json!({
            "error": "skill_skipped",
            "message": format!(
                "Skill '{skill_name}' was skipped during discovery: {}",
                diagnostic.message
            ),
            "skipped": diagnostic,
        });
        return CallToolResult::error(serde_json::to_string_pretty(&payload).unwrap_or_default());
    }

    match state.catalog.get_skill_info(skill_name) {
        Some(info) => {
            let text = serde_json::to_string_pretty(&info).unwrap_or_default();
            CallToolResult::text(text)
        }
        None => CallToolResult::error(format!("Skill '{skill_name}' not found")),
    }
}

pub(in crate::rmcp_tool_call_dispatch) async fn handle_load_skill(
    state: &ServerState,
    ctx: &RegistryContext,
    arguments: &Value,
    session_id: Option<&str>,
) -> CallToolResult {
    let state = state.clone();
    let ctx = ctx.clone();
    let arguments = arguments.clone();
    let session_id = session_id.map(str::to_owned);
    run_skill_blocking(move || {
        handle_load_skill_sync(&state, &ctx, &arguments, session_id.as_deref())
    })
    .await
}

fn handle_load_skill_sync(
    state: &ServerState,
    ctx: &RegistryContext,
    arguments: &Value,
    session_id: Option<&str>,
) -> CallToolResult {
    let skill_name = arguments
        .get("skill_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let skill_names: Vec<String> = arguments
        .get("skill_names")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    if skill_name.is_empty() && skill_names.is_empty() {
        return CallToolResult::error("Missing required parameter: skill_name or skill_names");
    }

    let tool_group = arguments
        .get("tool_group")
        .or_else(|| arguments.get("group"))
        .or_else(|| arguments.get("group_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|group| !group.is_empty());
    let strict_tool_group = arguments
        .get("strict_tool_group")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if strict_tool_group && tool_group.is_none() {
        return CallToolResult::error("strict_tool_group requires tool_group");
    }
    let activate_groups = !strict_tool_group
        && arguments
            .get("activate_groups")
            .and_then(Value::as_bool)
            .unwrap_or(tool_group.is_none());

    let mut requested: Vec<String> = Vec::new();
    if !skill_name.is_empty() {
        requested.push(skill_name.to_string());
    }
    for name in &skill_names {
        if !requested.contains(name) {
            requested.push(name.clone());
        }
    }
    if let Some(group) = tool_group {
        if requested.len() != 1 {
            return CallToolResult::error(
                "tool_group requires exactly one skill_name; skill_names batching is not supported",
            );
        }
        let group_exists = state
            .catalog
            .get_skill_info_with_options(&requested[0], false)
            .is_some_and(|detail| detail.groups.iter().any(|item| item.name == group));
        if !group_exists {
            return CallToolResult::error(format!(
                "Tool group '{group}' was not found in skill '{}'",
                requested[0]
            ));
        }
    }

    let mut all_registered_tools: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut newly_loaded: Vec<String> = Vec::new();
    let mut already_loaded: Vec<String> = Vec::new();

    for name in &requested {
        let was_loaded = state.catalog.is_loaded(name);
        let loaded = if strict_tool_group && !was_loaded {
            state
                .catalog
                .load_skill_target_group(name, tool_group.expect("strict group was validated"))
        } else {
            state.catalog.load_skill_with_options(name, activate_groups)
        };
        match loaded {
            Ok(tools) => {
                all_registered_tools.extend(tools);
                if was_loaded {
                    already_loaded.push(name.clone());
                } else {
                    newly_loaded.push(name.clone());
                }
            }
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    let activated_target_count = if errors.is_empty() {
        tool_group
            .map(|group| state.catalog.activate_skill_group(&requested[0], group))
            .unwrap_or(0)
    } else {
        0
    };
    if tool_group.is_some() && errors.is_empty() {
        all_registered_tools = state
            .catalog
            .registry()
            .list_actions_by_skill(&requested[0])
            .into_iter()
            .filter(|meta| meta.enabled)
            .map(|meta| meta.name)
            .collect();
    }

    if !newly_loaded.is_empty() || activated_target_count > 0 {
        state.bump_registry_generation();
        if let Some(sid) = session_id {
            let added = all_registered_tools.clone();
            let mut removed: Vec<String> = newly_loaded
                .iter()
                .map(|n| format!("__skill__{n}"))
                .collect();
            if let Some(group) = tool_group {
                removed.push(group_stub_name(Some(&requested[0]), group));
            }
            notify_tools_changed(&state.sessions, sid, &added, &removed);
        }
        (ctx.on_skill_catalog_mutated)();
    }

    let mut tool_schemas: Vec<Value> = Vec::new();
    for name in newly_loaded.iter().chain(already_loaded.iter()) {
        for meta in state.catalog.registry().list_actions_by_skill(name) {
            if tool_group.is_some() && !meta.enabled {
                continue;
            }
            tool_schemas.push(json!({
                "name":          meta.name,
                "description":   meta.description,
                "inputSchema":   meta.input_schema,
                "outputSchema":  meta.output_schema,
                "skill_name":    meta.skill_name,
                "annotations":   meta.annotations,
                "metadata": {
                    "dcc": {
                        "affinity": meta.thread_affinity,
                        "execution": meta.execution,
                        "timeoutHintSecs": meta.timeout_hint_secs,
                        "jobStrategy": meta.job_strategy,
                        "enforceThreadAffinity": meta.enforce_thread_affinity,
                    }
                },
            }));
        }
    }

    let loaded_ok = !all_registered_tools.is_empty();
    let partial = loaded_ok && !errors.is_empty();
    let available_groups = group_state_payloads(&state.catalog, &requested);
    let activated_groups: Vec<String> = available_groups
        .iter()
        .filter(|group| {
            group
                .get("active")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .filter_map(|group| {
            group
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect();

    let mut body = json!({
        "loaded":           loaded_ok,
        "partial":          partial,
        "registered_tools": all_registered_tools,
        "tool_count":       all_registered_tools.len(),
        "newly_loaded":     newly_loaded,
        "already_loaded":   already_loaded,
        "available_groups":  available_groups,
        "activated_groups":  activated_groups,
        "tools":            tool_schemas,
    });
    if !errors.is_empty()
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("errors".to_string(), json!(errors));
    }

    let text = serde_json::to_string_pretty(&body).unwrap_or_default();
    if loaded_ok {
        CallToolResult::text(text)
    } else {
        CallToolResult::error(text)
    }
}

fn group_state_payloads(
    catalog: &dcc_mcp_skills::SkillCatalog,
    skill_names: &[String],
) -> Vec<Value> {
    let active_by_skill_group: std::collections::HashMap<(String, String), bool> = catalog
        .list_groups()
        .into_iter()
        .map(|(skill, group, active)| ((skill, group), active))
        .collect();
    let mut groups = Vec::new();
    for skill_name in skill_names {
        let Some(detail) = catalog.get_skill_info_with_options(skill_name, false) else {
            continue;
        };
        for group in detail.groups {
            if group.name.is_empty() {
                continue;
            }
            let active = active_by_skill_group
                .get(&(detail.name.clone(), group.name.clone()))
                .copied()
                .unwrap_or(false);
            groups.push(json!({
                "name": group.name,
                "description": group.description,
                "tools": group.tools,
                "default_active": group.default_active,
                "active": active,
            }));
        }
    }
    groups
}

fn group_stub_names(state: &ServerState, skill_name: Option<&str>, group: &str) -> Vec<String> {
    if let Some(skill_name) = skill_name {
        return vec![group_stub_name(Some(skill_name), group)];
    }
    let owners: std::collections::BTreeSet<_> = state
        .registry
        .list_actions_in_group(group)
        .into_iter()
        .map(|meta| meta.skill_name)
        .collect();
    if owners.is_empty() {
        return vec![group_stub_name(None, group)];
    }
    owners
        .iter()
        .map(|owner| group_stub_name(owner.as_deref(), group))
        .collect()
}

pub(in crate::rmcp_tool_call_dispatch) async fn handle_unload_skill(
    state: &ServerState,
    ctx: &RegistryContext,
    arguments: &Value,
    session_id: Option<&str>,
) -> CallToolResult {
    let state = state.clone();
    let ctx = ctx.clone();
    let arguments = arguments.clone();
    let session_id = session_id.map(str::to_owned);
    run_skill_blocking(move || {
        handle_unload_skill_sync(&state, &ctx, &arguments, session_id.as_deref())
    })
    .await
}

fn handle_unload_skill_sync(
    state: &ServerState,
    ctx: &RegistryContext,
    arguments: &Value,
    session_id: Option<&str>,
) -> CallToolResult {
    let skill_name = arguments
        .get("skill_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if skill_name.is_empty() {
        return CallToolResult::error("Missing required parameter: skill_name");
    }

    match state.catalog.unload_skill(skill_name) {
        Ok(count) => {
            state.bump_registry_generation();
            if let Some(sid) = session_id {
                let removed: Vec<String> = state
                    .registry
                    .list_actions_by_skill(skill_name)
                    .iter()
                    .map(|m| m.name.clone())
                    .collect();
                let added = vec![format!("__skill__{skill_name}")];
                notify_tools_changed(&state.sessions, sid, &added, &removed);
            }
            (ctx.on_skill_catalog_mutated)();
            let text = serde_json::to_string_pretty(&json!({
                "unloaded": true,
                "tools_removed": count
            }))
            .unwrap_or_default();
            CallToolResult::text(text)
        }
        Err(e) => CallToolResult::error(e),
    }
}

pub(in crate::rmcp_tool_call_dispatch) async fn handle_search_skills(
    state: &ServerState,
    arguments: &Value,
) -> CallToolResult {
    let state = state.clone();
    let arguments = arguments.clone();
    run_skill_blocking(move || handle_search_skills_sync(&state, &arguments)).await
}

fn handle_search_skills_sync(state: &ServerState, arguments: &Value) -> CallToolResult {
    const DEFAULT_LIMIT: usize = 20;
    const MAX_LIMIT: usize = 100;

    let query = arguments
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let tags_owned: Vec<String> = arguments
        .get("tags")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let tags: Vec<&str> = tags_owned.iter().map(String::as_str).collect();

    let dcc_filter = arguments.get("dcc").and_then(Value::as_str);

    let scope_filter = match arguments.get("scope").and_then(Value::as_str) {
        None => None,
        Some(s) => match parse_scope_label(s) {
            Ok(sc) => Some(sc),
            Err(msg) => return CallToolResult::error(msg),
        },
    };

    let limit = arguments
        .get("limit")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(DEFAULT_LIMIT)
        .clamp(1, MAX_LIMIT);

    let query_opt = if query.is_empty() { None } else { Some(query) };
    let scope_label = scope_filter.map(|scope| scope.label());
    // PIP-3702: use the fallback-aware variant so an unanswerable request gets
    // an explicit route instead of an empty array with no next step.
    //
    // `PathCuaProbe` resolves the binary on PATH and spawns nothing: this is a
    // per-request handler and must not pay for subprocess liveness checks. Real
    // liveness stays the caller's job, per the official component contract.
    let page = state.catalog.search_skills_with_fallback(
        query_opt,
        &tags,
        dcc_filter,
        scope_filter,
        Some(limit),
        &PathCuaProbe::new(),
    );
    let matches = page.hits;
    let remaining = limit.saturating_sub(matches.len());
    let skipped_matches: Vec<_> = state
        .catalog
        .skipped_skill_diagnostics(query_opt, None)
        .into_iter()
        .filter(|diagnostic| {
            skipped_diagnostic_matches_filters(diagnostic, &tags, dcc_filter, scope_label)
        })
        .take(remaining)
        .collect();

    if matches.is_empty() && skipped_matches.is_empty() {
        // PIP-3702: an empty retrieval now carries the CUA route. Prefer it over
        // the bare "no skills found" string, which left the agent with no next
        // step. Never suggest a generic computer-use provider.
        if let Some(fallback) = page.fallback {
            let result = json!({
                "total": 0,
                "skill_total": 0,
                "skipped_count": 0,
                "query": query,
                "skills": [],
                "skipped": [],
                "fallback": fallback,
            });
            return CallToolResult::text(serde_json::to_string(&result).unwrap_or_default());
        }

        let text = if query.is_empty()
            && tags.is_empty()
            && dcc_filter.is_none()
            && scope_filter.is_none()
        {
            "No skills discovered. Drop SKILL.md files into the scan paths and rescan.".to_string()
        } else if query.is_empty() {
            "No skills match the given filters.".to_string()
        } else {
            format!("No skills found matching '{query}'.")
        };
        return CallToolResult::text(text);
    }

    let compact_skills: Vec<Value> = matches
        .iter()
        .map(|s| {
            let mut item = json!({
                "name": s.name,
                "description": s.description,
                "tools": s.tool_count,
                "loaded": s.loaded,
                "dcc": s.dcc,
                "scope": s.scope,
                "tags": s.tags,
                "search_hint": s.search_hint,
            });
            if let Some(runtime) = &s.runtime
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert("runtime".to_string(), json!(runtime));
                obj.insert("runtime_state".to_string(), json!(runtime.state));
            }
            item
        })
        .collect();

    let mut result = json!({
        "total": matches.len() + skipped_matches.len(),
        "skill_total": matches.len(),
        "skipped_count": skipped_matches.len(),
        "query": query,
        "skills": compact_skills,
        "skipped": skipped_matches
    });

    // PIP-3702: when no retrieved skill can do the job, return an explicit route
    // to the project-owned `dcc-cua` skill with a reason code instead of an
    // empty result array with no next step.
    if let Some(fallback) = page.fallback
        && let Some(obj) = result.as_object_mut()
    {
        obj.insert("fallback".to_string(), json!(fallback));
    }

    CallToolResult::text(serde_json::to_string(&result).unwrap_or_default())
}

fn skipped_diagnostic_matches_filters(
    diagnostic: &dcc_mcp_skills::SkippedSkillDiagnostic,
    tags: &[&str],
    dcc_filter: Option<&str>,
    scope_label: Option<&str>,
) -> bool {
    if let Some(dcc) = dcc_filter
        && !dcc.is_empty()
        && !diagnostic
            .dcc
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(dcc))
    {
        return false;
    }

    if !tags.is_empty()
        && !tags.iter().all(|tag| {
            diagnostic
                .tags
                .iter()
                .any(|value| value.eq_ignore_ascii_case(tag))
        })
    {
        return false;
    }

    if let Some(scope) = scope_label
        && !diagnostic
            .scope
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(scope))
    {
        return false;
    }

    true
}

pub(in crate::rmcp_tool_call_dispatch) async fn handle_activate_tool_group(
    state: &ServerState,
    arguments: &Value,
    session_id: Option<&str>,
) -> CallToolResult {
    let state = state.clone();
    let arguments = arguments.clone();
    let session_id = session_id.map(str::to_owned);
    run_skill_blocking(move || {
        handle_activate_tool_group_sync(&state, &arguments, session_id.as_deref())
    })
    .await
}

fn handle_activate_tool_group_sync(
    state: &ServerState,
    arguments: &Value,
    session_id: Option<&str>,
) -> CallToolResult {
    let group = arguments
        .get("group")
        .or_else(|| arguments.get("group_name"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if group.is_empty() {
        return CallToolResult::error("Missing required parameter: group or group_name");
    }
    let skill_name = arguments
        .get("skill_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let changed = skill_name.map_or_else(
        || state.catalog.activate_group(group),
        |skill| state.catalog.activate_skill_group(skill, group),
    );
    state.bump_registry_generation();
    if let Some(sid) = session_id {
        let added: Vec<String> = skill_name
            .map(|skill| state.registry.list_actions_by_skill(skill))
            .unwrap_or_else(|| state.registry.list_actions_in_group(group))
            .into_iter()
            .filter(|meta| meta.group == group)
            .map(|m| m.name.clone())
            .collect();
        let removed = group_stub_names(state, skill_name, group);
        notify_tools_changed(&state.sessions, sid, &added, &removed);
    }
    CallToolResult::text(
        json!({
            "success": true,
            "group": group,
            "changed": changed,
            "active_groups": state.catalog.active_groups(),
        })
        .to_string(),
    )
}

pub(in crate::rmcp_tool_call_dispatch) async fn handle_deactivate_tool_group(
    state: &ServerState,
    arguments: &Value,
    session_id: Option<&str>,
) -> CallToolResult {
    let state = state.clone();
    let arguments = arguments.clone();
    let session_id = session_id.map(str::to_owned);
    run_skill_blocking(move || {
        handle_deactivate_tool_group_sync(&state, &arguments, session_id.as_deref())
    })
    .await
}

fn handle_deactivate_tool_group_sync(
    state: &ServerState,
    arguments: &Value,
    session_id: Option<&str>,
) -> CallToolResult {
    let group = arguments
        .get("group")
        .or_else(|| arguments.get("group_name"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if group.is_empty() {
        return CallToolResult::error("Missing required parameter: group or group_name");
    }
    let skill_name = arguments
        .get("skill_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let changed = skill_name.map_or_else(
        || state.catalog.deactivate_group(group),
        |skill| state.catalog.deactivate_skill_group(skill, group),
    );
    state.bump_registry_generation();
    if let Some(sid) = session_id {
        let removed: Vec<String> = skill_name
            .map(|skill| state.registry.list_actions_by_skill(skill))
            .unwrap_or_else(|| state.registry.list_actions_in_group(group))
            .into_iter()
            .filter(|meta| meta.group == group)
            .map(|m| m.name.clone())
            .collect();
        let added = group_stub_names(state, skill_name, group);
        notify_tools_changed(&state.sessions, sid, &added, &removed);
    }
    CallToolResult::text(
        json!({
            "success": true,
            "group": group,
            "changed": changed,
            "active_groups": state.catalog.active_groups(),
        })
        .to_string(),
    )
}
