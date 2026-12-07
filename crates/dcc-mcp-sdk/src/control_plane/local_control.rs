//! Local `FileRegistry` + direct MCP control path.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use dcc_mcp_client::{McpClientError, McpHttpClient};
use dcc_mcp_transport::discovery::types::ServiceEntry;
use serde_json::{Value, json};
use thiserror::Error;

use crate::control_plane::http::HttpGateway;
use crate::control_plane::local_instance;
use crate::control_plane::types::{
    ReloadSkillsRequest, SearchRequest, StopInstanceRequest, WaitReadyRequest,
};

const DEFAULT_REQUIRED_READINESS_FIELDS: &[&str] =
    &["process", "dcc", "skill_catalog", "dispatcher"];

#[derive(Debug, Error)]
enum DirectDiscoveryError {
    #[error("searching local {dcc_type} instance {instance_short} failed: {detail}")]
    ToolCallError {
        dcc_type: String,
        instance_short: String,
        detail: String,
    },
}

pub(crate) fn is_direct_discovery_unsupported(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        if cause.is::<DirectDiscoveryError>() {
            return true;
        }
        matches!(
            cause.downcast_ref::<McpClientError>(),
            Some(McpClientError::JsonRpc { code: -32601, .. })
        )
    })
}

pub async fn search_local(registry_dir: PathBuf, request: SearchRequest) -> anyhow::Result<Value> {
    let entries = local_instance::select_routable_entries(
        &registry_dir,
        request.dcc_type.as_deref(),
        request.instance_id.as_deref(),
    )?;
    let mut hits = Vec::new();
    let limit = request.limit.unwrap_or(25).clamp(1, 100);
    let query = request
        .query
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    for entry in &entries {
        let payload = if let Some(query) = query.as_deref() {
            search_entry_with_query(entry, query, limit).await?
        } else {
            let discovery_url = local_instance::discovery_mcp_url(entry);
            let tools = list_mcp_tools(&discovery_url).await.with_context(|| {
                format!(
                    "listing local {} instance {} tools",
                    entry.dcc_type,
                    local_instance::instance_short(entry)
                )
            })?;
            json!({ "tools": tools })
        };
        // The query path already filters inside `search_entry_with_query`;
        // the no-query `tools/list` path is filtered here.
        let payload = filter_incompatible_tool_hits(payload, &entry.dcc_type);
        extend_tool_hits(&mut hits, entry, &payload);
        extend_skill_hits(&mut hits, entry, &payload);
        if hits.len() >= limit {
            hits.truncate(limit);
            break;
        }
    }

    Ok(json!({
        "total": hits.len(),
        "hits": hits,
        "source": "local_mcp",
        "registry_dir": registry_dir,
        "query": request.query,
    }))
}

const CORE_META_TOOLS: &[&str] = &[
    "list_roots",
    "list_skills",
    "get_skill_info",
    "load_skill",
    "unload_skill",
    "search_skills",
    "search_tools",
    "activate_tool_group",
    "deactivate_tool_group",
    "list_tool_groups",
    "register_tool",
    "deregister_tool",
    "list_dynamic_tools",
];

async fn search_entry_with_query(
    entry: &ServiceEntry,
    query: &str,
    limit: usize,
) -> anyhow::Result<Value> {
    let discovery_url = local_instance::discovery_mcp_url(entry);
    // Pass `dcc` so the server filters unloaded `skill_candidates` before
    // applying `limit` truncation. If an older server drops untyped/cross-DCC
    // loaded tools because of `dcc`, the `tools/list` fallback below still
    // recovers them.
    let search_call = mcp_call_tool(
        &discovery_url,
        "search_tools",
        json!({
            "query": query,
            "dcc": entry.dcc_type,
            "limit": limit,
        }),
        None,
    )
    .await;

    match search_call {
        Ok(search_result) => {
            let is_error = search_result
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut payload = call_result_payload(&search_result).unwrap_or(search_result.clone());
            // Filter before counting, merging, or stamping the primary hits
            // with this instance's identity. A foreign-DCC result must not
            // satisfy the limit or suppress a compatible `tools/list` hit.
            payload = filter_incompatible_tool_hits(payload, &entry.dcc_type);
            let existing_len = payload
                .get("tools")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            if !is_error && existing_len >= limit {
                return Ok(payload);
            }
            if let Ok(tools) = list_mcp_tools(&discovery_url).await {
                let matched = filter_mcp_tools_by_query(tools, query, limit, &entry.dcc_type);
                if is_error {
                    return Ok(json!({ "tools": matched }));
                }
                if !matched.is_empty() {
                    if let Some(obj) = payload.as_object_mut() {
                        let mut merged = obj
                            .get("tools")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let mut seen: std::collections::HashSet<String> = merged
                            .iter()
                            .filter_map(|t| {
                                t.get("name").and_then(Value::as_str).map(str::to_string)
                            })
                            .collect();
                        for tool in matched {
                            if merged.len() >= limit {
                                break;
                            }
                            if let Some(name) = tool.get("name").and_then(Value::as_str)
                                && seen.insert(name.to_string())
                            {
                                merged.push(tool);
                            }
                        }
                        obj.insert("tools".to_string(), Value::Array(merged));
                        return Ok(payload);
                    }
                    return Ok(json!({ "tools": matched }));
                }
            }
            if !is_error && existing_len > 0 {
                return Ok(payload);
            }
            if is_error {
                return Err(DirectDiscoveryError::ToolCallError {
                    dcc_type: entry.dcc_type.clone(),
                    instance_short: local_instance::instance_short(entry),
                    detail: call_result_error_message(&search_result),
                }
                .into());
            }
            Ok(payload)
        }
        Err(err) => {
            if is_method_not_found_mcp_error(&err)
                && let Ok(tools) = list_mcp_tools(&discovery_url).await
            {
                let matched = filter_mcp_tools_by_query(tools, query, limit, &entry.dcc_type);
                return Ok(json!({ "tools": matched }));
            }
            Err(err).with_context(|| {
                format!(
                    "searching local {} instance {}",
                    entry.dcc_type,
                    local_instance::instance_short(entry)
                )
            })
        }
    }
}

/// Set `_meta.dcc.scope` on a `tools/call` meta object without dropping any
/// caller-provided fields (progress token, async opt-in, parent job id).
fn with_dcc_scope(mut meta: Value, dcc_type: &str) -> Value {
    if !meta.is_object() {
        meta = json!({});
    }
    {
        let dcc = meta
            .as_object_mut()
            .expect("meta is an object")
            .entry("dcc")
            .or_insert_with(|| json!({}));
        if !dcc.is_object() {
            *dcc = json!({});
        }
        dcc.as_object_mut()
            .expect("dcc meta is an object")
            .insert("scope".to_string(), Value::String(dcc_type.to_string()));
    }
    meta
}

fn is_method_not_found_mcp_error(err: &anyhow::Error) -> bool {
    err.downcast_ref::<McpClientError>()
        .is_some_and(|mcp_err| matches!(mcp_err, McpClientError::JsonRpc { code: -32601, .. }))
}

/// Return whether a listed tool is usable on `dcc_type`.
///
/// A DCC scope of `""`, `"any"`, or a missing scope means the tool is
/// universal and stays discoverable on every host. A scope naming another
/// host is filtered out so a sidecar cannot report another host's tool as a
/// hit on the selected instance. `tools/list` entries carry the scope in
/// `_meta.dcc.scope` (or its `scopeType` alias); primary `search_tools` hits
/// carry it in their top-level `dcc` field. Both spellings are read so the
/// same predicate classifies every discovery path.
fn tool_matches_dcc_scope(tool: &Value, dcc_type: &str) -> bool {
    tool_dcc_scope(tool)
        .map(|scope| {
            scope.is_empty()
                || scope.eq_ignore_ascii_case("any")
                || scope.eq_ignore_ascii_case(dcc_type)
        })
        .unwrap_or(true)
}

/// Extract a tool's DCC scope from either discovery shape. An absent scope
/// is reported as `None` so callers can keep untyped entries distinguishable
/// from explicitly universal (`any`) ones.
fn tool_dcc_scope(tool: &Value) -> Option<String> {
    tool.pointer("/_meta/dcc/scope")
        .or_else(|| tool.pointer("/_meta/dcc/scopeType"))
        .or_else(|| tool.get("dcc"))
        .and_then(Value::as_str)
        .map(|scope| scope.trim().to_string())
}

/// Drop tool hits that are explicitly scoped to a different DCC before they
/// are counted, merged into a `search_tools` response, or stamped with the
/// selected instance's identity.
fn filter_incompatible_tool_hits(mut payload: Value, dcc_type: &str) -> Value {
    if let Some(tools) = payload.get_mut("tools").and_then(Value::as_array_mut) {
        tools.retain(|tool| tool_matches_dcc_scope(tool, dcc_type));
    }
    payload
}

fn filter_mcp_tools_by_query(
    tools: Vec<Value>,
    query: &str,
    limit: usize,
    dcc_type: &str,
) -> Vec<Value> {
    let q_lower = query.trim().to_ascii_lowercase();
    if q_lower.is_empty() {
        return Vec::new();
    }
    let q_norm = q_lower.replace(['-', '_'], " ");
    let words: Vec<&str> = q_norm
        .split_whitespace()
        .filter(|word| word.len() >= 2)
        .collect();

    let matched: Vec<Value> = tools
        .into_iter()
        .filter(|tool| {
            let Some(name) = tool.get("name").and_then(Value::as_str) else {
                return false;
            };
            if CORE_META_TOOLS.contains(&name)
                || name.starts_with("__skill__")
                || name.starts_with("__group__")
            {
                return false;
            }
            if !tool_matches_dcc_scope(tool, dcc_type) {
                return false;
            }
            let description = tool
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let skill_name = tool
                .pointer("/_meta/dcc/skill_name")
                .or_else(|| tool.pointer("/_meta/skill_name"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let prop_names = tool
                .pointer("/inputSchema/properties")
                .and_then(Value::as_object)
                .map(|props| props.keys().cloned().collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            let haystack_raw =
                format!("{name} {description} {skill_name} {prop_names}").to_ascii_lowercase();
            let haystack_norm = haystack_raw.replace(['-', '_'], " ");
            if words.len() >= 2 {
                words
                    .iter()
                    .all(|word| haystack_raw.contains(word) || haystack_norm.contains(word))
            } else {
                haystack_raw.contains(&q_lower) || haystack_norm.contains(q_norm.trim())
            }
        })
        .collect();

    // One logical tool can appear more than once in `tools/list`: an
    // instance-scoped variant and a universal (`any`/untyped) variant share a
    // name. Collapse them to one row per name *before* truncating, otherwise
    // duplicate names fill the early slots and hide a later compatible tool.
    // Keep the variant a scoped call actually dispatches — exact host, then
    // `any`, then untyped — matching `describe_local`'s precedence. The
    // BTreeMap also gives deterministic name ordering for the final result.
    let mut by_name: BTreeMap<String, (u8, Value)> = BTreeMap::new();
    for tool in matched {
        let Some(name) = tool.get("name").and_then(Value::as_str) else {
            continue;
        };
        let scope = tool_dcc_scope(&tool).unwrap_or_default();
        let rank = if scope.eq_ignore_ascii_case(dcc_type) {
            0
        } else if scope.eq_ignore_ascii_case("any") {
            1
        } else {
            2
        };
        match by_name.entry(name.to_string()) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert((rank, tool));
            }
            std::collections::btree_map::Entry::Occupied(mut slot) if rank < slot.get().0 => {
                slot.insert((rank, tool));
            }
            _ => {}
        }
    }

    by_name
        .into_values()
        .map(|(_, tool)| tool)
        .take(limit)
        .collect()
}

pub async fn describe_local(registry_dir: PathBuf, tool_slug: String) -> anyhow::Result<Value> {
    let route = resolve_tool_route(&registry_dir, &tool_slug, None, None)?;
    let tools = list_mcp_tools(&local_instance::discovery_mcp_url(&route.entry)).await?;
    // Same-name tools from several hosts appear once each in `tools/list`.
    // Select the variant with the same precedence a scoped call uses in the
    // registry: exact host, then universal (`any`), then untyped. Never fall
    // back to a name-only match scoped to another host: that would describe a
    // schema with a dispatch record for this instance while the call runs a
    // different tool. When no compatible definition exists, report not found.
    let named = |tool: &Value| {
        tool.get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name == route.backend_tool)
    };
    let scope_of = |tool: &Value| tool_dcc_scope(tool).unwrap_or_default();
    let dcc = &route.entry.dcc_type;
    let tool = tools
        .iter()
        .find(|tool| named(tool) && scope_of(tool).eq_ignore_ascii_case(dcc))
        .or_else(|| {
            tools
                .iter()
                .find(|tool| named(tool) && scope_of(tool).eq_ignore_ascii_case("any"))
        })
        .or_else(|| {
            tools
                .iter()
                .find(|tool| named(tool) && scope_of(tool).is_empty())
        });
    let Some(tool) = tool.cloned() else {
        anyhow::bail!(
            "tool '{}' was not found on local {} instance {}",
            route.backend_tool,
            route.entry.dcc_type,
            local_instance::instance_short(&route.entry)
        );
    };

    Ok(json!({
        "record": route.record(),
        "tool": tool,
        "instance": local_instance::instance_summary(&route.entry),
        "source": "local_mcp",
    }))
}

pub async fn load_skill_local(registry_dir: PathBuf, body: Value) -> anyhow::Result<Value> {
    let (dcc_type, instance_id, backend_body) = split_load_skill_request(body)?;
    let entry = local_instance::select_one_routable_entry(
        &registry_dir,
        dcc_type.as_deref(),
        instance_id.as_deref(),
    )?;
    let result = mcp_call_tool(
        &local_instance::mcp_url(&entry),
        "load_skill",
        backend_body,
        None,
    )
    .await
    .with_context(|| {
        format!(
            "loading skill on local {} instance {}",
            entry.dcc_type,
            local_instance::instance_short(&entry)
        )
    })?;
    let mut payload = call_result_payload(&result).unwrap_or(result);
    attach_local_context(&mut payload, &entry, None, "local_mcp");
    Ok(payload)
}

fn split_load_skill_request(
    body: Value,
) -> anyhow::Result<(Option<String>, Option<String>, Value)> {
    let Value::Object(mut object) = body else {
        anyhow::bail!("load-skill local request body must be a JSON object");
    };

    let dcc_type = object
        .get("dcc_type")
        .or_else(|| object.get("dcc"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let instance_id = object
        .get("instance_id")
        .and_then(Value::as_str)
        .map(str::to_string);

    object.remove("dcc_type");
    object.remove("dcc");
    object.remove("instance_id");

    Ok((dcc_type, instance_id, Value::Object(object)))
}

pub async fn call_local(
    registry_dir: PathBuf,
    tool_slug: String,
    dcc_type: Option<String>,
    instance_id: Option<String>,
    arguments: Value,
    meta: Option<Value>,
) -> anyhow::Result<Value> {
    let route = resolve_tool_route(
        &registry_dir,
        &tool_slug,
        dcc_type.as_deref(),
        instance_id.as_deref(),
    )?;
    // Echo the selected host as the DCC resolution scope so the server picks
    // the same scoped action that `search_tools` returned. Without it, a
    // same-name tool registered later under another DCC would win at call time.
    let meta = Some(with_dcc_scope(
        meta.unwrap_or_else(|| json!({})),
        &route.entry.dcc_type,
    ));
    let result = mcp_call_tool(
        &local_instance::mcp_url(&route.entry),
        &route.backend_tool,
        arguments.clone(),
        meta,
    )
    .await
    .with_context(|| format!("calling local tool {}", route.tool_slug))?;

    Ok(json!({
        "success": !result.get("isError").and_then(Value::as_bool).unwrap_or(false),
        "tool_slug": route.tool_slug,
        "backend_tool": route.backend_tool,
        "dcc_type": route.entry.dcc_type,
        "instance_id": route.entry.instance_id.to_string(),
        "instance_short": local_instance::instance_short(&route.entry),
        "arguments": arguments,
        "result": result,
        "source": "local_mcp",
    }))
}

pub async fn wait_ready_local(
    registry_dir: PathBuf,
    request: WaitReadyRequest,
) -> anyhow::Result<Value> {
    let required = normalize_required_fields(request.required);
    let poll_interval = request.interval.max(Duration::from_millis(100));
    let gateway = HttpGateway::with_timeout(poll_interval.max(Duration::from_secs(1)));
    let started = tokio::time::Instant::now();
    let mut attempts = 0_u64;
    let mut last = json!({
        "ready": false,
        "required": required,
        "instance": null,
        "readiness": null,
        "missing": required,
        "source": "local_mcp",
    });

    loop {
        attempts += 1;
        let matches = local_instance::select_entries(
            &registry_dir,
            request.dcc_type.as_deref(),
            request.instance_id.as_deref(),
        )?;
        match matches.as_slice() {
            [] => {
                last = json!({
                    "ready": false,
                    "required": required,
                    "attempts": attempts,
                    "elapsed_ms": started.elapsed().as_millis() as u64,
                    "instance": null,
                    "readiness": null,
                    "missing": required,
                    "error": "no live local DCC instance matched the request",
                    "source": "local_mcp",
                });
            }
            [entry] => {
                let readyz_url = local_instance::readyz_url(entry);
                match gateway.get_json(&readyz_url).await {
                    Ok(value) => {
                        let readiness = normalize_readiness_report(&value).unwrap_or(value);
                        let missing = missing_required_fields(Some(&readiness), &required);
                        let ready = missing.is_empty();
                        last = json!({
                            "ready": ready,
                            "required": required,
                            "attempts": attempts,
                            "elapsed_ms": started.elapsed().as_millis() as u64,
                            "instance": local_instance::instance_summary(entry),
                            "readiness": readiness,
                            "readiness_source": "direct",
                            "missing": missing,
                            "source": "local_mcp",
                        });
                        if ready {
                            return Ok(last);
                        }
                    }
                    Err(err) => {
                        last = json!({
                            "ready": false,
                            "required": required,
                            "attempts": attempts,
                            "elapsed_ms": started.elapsed().as_millis() as u64,
                            "instance": local_instance::instance_summary(entry),
                            "readiness": null,
                            "missing": required,
                            "error": err.to_string(),
                            "source": "local_mcp",
                        });
                    }
                }
            }
            many => {
                anyhow::bail!(
                    "local instance selection is ambiguous; provide --dcc-type and --instance-id. candidates: {}",
                    many.iter()
                        .map(|entry| format!(
                            "{}:{}",
                            entry.dcc_type,
                            local_instance::instance_short(entry)
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }

        if started.elapsed() >= request.timeout {
            return Ok(last);
        }
        tokio::time::sleep(poll_interval).await;
    }
}

pub async fn reload_skills_local(
    registry_dir: PathBuf,
    request: ReloadSkillsRequest,
) -> anyhow::Result<Value> {
    let entries = local_instance::select_routable_entries(
        &registry_dir,
        request.dcc_type.as_deref(),
        request.instance_id.as_deref(),
    )?;
    if entries.is_empty() {
        anyhow::bail!("no live local DCC instance matched the request");
    }

    let mut results = Vec::new();
    for entry in entries {
        let result = mcp_call_tool(
            &local_instance::mcp_url(&entry),
            "dcc_admin__reload_skills",
            json!({}),
            None,
        )
        .await
        .with_context(|| {
            format!(
                "reloading skills on local {} instance {}",
                entry.dcc_type,
                local_instance::instance_short(&entry)
            )
        })?;
        let mut payload = call_result_payload(&result).unwrap_or(result);
        attach_local_context(
            &mut payload,
            &entry,
            Some("dcc_admin__reload_skills"),
            "local_mcp",
        );
        results.push(payload);
    }

    Ok(json!({
        "ok": true,
        "reloaded": true,
        "count": results.len(),
        "results": results,
        "source": "local_mcp",
        "registry_dir": registry_dir,
    }))
}

pub async fn stop_instance_local(
    registry_dir: PathBuf,
    request: StopInstanceRequest,
) -> anyhow::Result<Value> {
    let entry = local_instance::select_one_entry(
        &registry_dir,
        Some(&request.dcc_type),
        Some(&request.instance_id),
    )?;
    guard_metadata(
        &entry,
        "owner",
        request.expected_owner.as_deref(),
        &[
            "owner",
            "test_owner",
            "dcc_mcp_owner",
            "dcc_mcp_test_owner",
            "dcc_mcp.owner",
        ],
    )?;
    guard_metadata(
        &entry,
        "session",
        request.expected_session.as_deref(),
        &[
            "session",
            "test_session",
            "dcc_mcp_session",
            "dcc_mcp_test_session",
            "dcc_mcp.session",
        ],
    )?;

    let Some(stop_url) = metadata_value(
        &entry,
        &[
            "safe_stop_url",
            "dcc_mcp_safe_stop_url",
            "dcc_mcp.safe_stop_url",
            "stop_url",
        ],
    ) else {
        anyhow::bail!("instance does not advertise safe_stop_url metadata; refusing to stop it");
    };
    let method = metadata_value(
        &entry,
        &[
            "safe_stop_method",
            "dcc_mcp_safe_stop_method",
            "dcc_mcp.safe_stop_method",
        ],
    )
    .unwrap_or("POST");
    if !method.eq_ignore_ascii_case("POST") {
        anyhow::bail!("unsupported safe_stop_method '{method}'; only POST is supported");
    }

    let gateway = HttpGateway::default();
    let response = gateway
        .post_json(
            stop_url,
            &json!({
                "instance_id": entry.instance_id.to_string(),
                "dcc_type": entry.dcc_type,
                "owner": metadata_value(&entry, &["owner", "test_owner", "dcc_mcp_owner", "dcc_mcp_test_owner", "dcc_mcp.owner"]),
                "session": metadata_value(&entry, &["session", "test_session", "dcc_mcp_session", "dcc_mcp_test_session", "dcc_mcp.session"]),
            }),
        )
        .await
        .with_context(|| format!("posting safe-stop request to {stop_url}"))?;

    Ok(json!({
        "ok": true,
        "stopping": true,
        "instance_id": entry.instance_id.to_string(),
        "dcc_type": entry.dcc_type,
        "safe_stop_url": stop_url,
        "response": response,
        "source": "local_mcp",
    }))
}

#[derive(Debug)]
struct ToolRoute {
    entry: ServiceEntry,
    backend_tool: String,
    tool_slug: String,
}

impl ToolRoute {
    fn record(&self) -> Value {
        json!({
            "tool_slug": self.tool_slug,
            "backend_tool": self.backend_tool,
            "dcc": self.entry.dcc_type,
            "dcc_type": self.entry.dcc_type,
            "instance_id": self.entry.instance_id.to_string(),
            "instance_short": local_instance::instance_short(&self.entry),
            "mcp_url": local_instance::mcp_url(&self.entry),
            "source": "local_mcp",
        })
    }
}

fn resolve_tool_route(
    registry_dir: &Path,
    tool_slug: &str,
    dcc_type: Option<&str>,
    instance_id: Option<&str>,
) -> anyhow::Result<ToolRoute> {
    let parsed = parse_local_tool_slug(tool_slug);
    let dcc = dcc_type.or(parsed.dcc_type.as_deref());
    let instance = instance_id.or(parsed.instance_hint.as_deref());
    let entry = local_instance::select_one_routable_entry(registry_dir, dcc, instance)?;
    let backend_tool = parsed.backend_tool;
    Ok(ToolRoute {
        tool_slug: local_instance::local_tool_slug(&entry, &backend_tool),
        entry,
        backend_tool,
    })
}

struct ParsedToolSlug {
    dcc_type: Option<String>,
    instance_hint: Option<String>,
    backend_tool: String,
}

fn parse_local_tool_slug(tool_slug: &str) -> ParsedToolSlug {
    let mut parts = tool_slug.splitn(3, '.');
    let first = parts.next().unwrap_or_default();
    let second = parts.next();
    let third = parts.next();
    match (second, third) {
        (Some(instance), Some(tool)) => ParsedToolSlug {
            dcc_type: Some(first.to_string()),
            instance_hint: Some(instance.to_string()),
            backend_tool: tool.to_string(),
        },
        _ => ParsedToolSlug {
            dcc_type: None,
            instance_hint: None,
            backend_tool: tool_slug.to_string(),
        },
    }
}

async fn list_mcp_tools(mcp_url: &str) -> anyhow::Result<Vec<Value>> {
    let mut client =
        McpHttpClient::new(mcp_url)?.with_client_info("dcc-mcp-sdk", env!("CARGO_PKG_VERSION"));
    let tools = client.tools_list_all().await?;
    tools
        .into_iter()
        .map(|tool| serde_json::to_value(tool).map_err(Into::into))
        .collect()
}

async fn mcp_call_tool(
    mcp_url: &str,
    name: &str,
    arguments: Value,
    meta: Option<Value>,
) -> anyhow::Result<Value> {
    let mut client =
        McpHttpClient::new(mcp_url)?.with_client_info("dcc-mcp-sdk", env!("CARGO_PKG_VERSION"));
    let result = client.tools_call(name, arguments, meta).await?;
    Ok(serde_json::to_value(result)?)
}

fn call_result_payload(result: &Value) -> Option<Value> {
    if let Some(value) = result.get("structuredContent") {
        return Some(value.clone());
    }
    result
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|content| content.get("text").and_then(Value::as_str))
        .find_map(|text| serde_json::from_str::<Value>(text).ok())
}

fn call_result_error_message(result: &Value) -> String {
    if let Some(payload) = call_result_payload(result)
        && let Some(msg) = payload
            .get("message")
            .or_else(|| payload.get("error"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|msg| !msg.is_empty())
    {
        return msg.to_string();
    }
    if let Some(text) = result
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|content| content.get("text").and_then(Value::as_str))
        .map(str::trim)
        .find(|text| !text.is_empty())
    {
        return text.to_string();
    }
    "tool call returned isError=true".to_string()
}

fn extend_tool_hits(hits: &mut Vec<Value>, entry: &ServiceEntry, payload: &Value) {
    for tool in payload
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = tool.get("name").and_then(Value::as_str) else {
            continue;
        };
        hits.push(json!({
            "kind": "tool",
            "slug": local_instance::local_tool_slug(entry, name),
            "backend_tool": name,
            "instance_id": entry.instance_id.to_string(),
            "instance_short": local_instance::instance_short(entry),
            "dcc": entry.dcc_type,
            "dcc_type": entry.dcc_type,
            "summary": tool.get("description").cloned().unwrap_or(Value::Null),
            "loaded": true,
            "scope": "local",
            "source": "local_mcp",
            "mcp_url": local_instance::mcp_url(entry),
        }));
    }
}

fn extend_skill_hits(hits: &mut Vec<Value>, entry: &ServiceEntry, payload: &Value) {
    for skill in payload
        .get("skill_candidates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let skill_dcc = skill
            .get("dcc")
            .or_else(|| skill.get("dcc_type"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if !skill_dcc.is_empty()
            && !skill_dcc.eq_ignore_ascii_case("any")
            && !skill_dcc.eq_ignore_ascii_case(&entry.dcc_type)
        {
            continue;
        }
        let skill_name = skill
            .get("skill_name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let target_tool = skill
            .get("matching_tools")
            .and_then(Value::as_array)
            .and_then(|tools| tools.iter().filter_map(Value::as_str).next());
        hits.push(json!({
            "kind": "skill_candidate",
            "skill_name": skill_name,
            "slug": target_tool.map(|tool| local_instance::local_tool_slug(entry, tool)),
            "target_tool_slug": target_tool.map(|tool| local_instance::local_tool_slug(entry, tool)),
            "matching_tools": skill.get("matching_tools").cloned().unwrap_or_else(|| json!([])),
            "requires_load_skill": true,
            "load_hint": {
                "tool": "load_skill",
                "arguments": { "skill_name": skill_name },
            },
            "instance_id": entry.instance_id.to_string(),
            "instance_short": local_instance::instance_short(entry),
            "dcc": entry.dcc_type,
            "dcc_type": entry.dcc_type,
            "summary": skill.get("description").cloned().unwrap_or(Value::Null),
            "loaded": false,
            "scope": "local",
            "source": "local_mcp",
            "mcp_url": local_instance::mcp_url(entry),
        }));
    }
}

fn attach_local_context(
    payload: &mut Value,
    entry: &ServiceEntry,
    backend_tool: Option<&str>,
    source: &str,
) {
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("source".to_string(), Value::String(source.to_string()));
        obj.insert(
            "dcc_type".to_string(),
            Value::String(entry.dcc_type.clone()),
        );
        obj.insert("dcc".to_string(), Value::String(entry.dcc_type.clone()));
        obj.insert(
            "instance_id".to_string(),
            Value::String(entry.instance_id.to_string()),
        );
        obj.insert(
            "instance_short".to_string(),
            Value::String(local_instance::instance_short(entry)),
        );
        obj.insert(
            "mcp_url".to_string(),
            Value::String(local_instance::mcp_url(entry)),
        );
        if let Some(tool) = backend_tool {
            obj.insert("backend_tool".to_string(), Value::String(tool.to_string()));
            obj.insert(
                "tool_slug".to_string(),
                Value::String(local_instance::local_tool_slug(entry, tool)),
            );
        }
    }
}

fn normalize_required_fields(fields: Vec<String>) -> Vec<String> {
    let mut normalized: Vec<String> = fields
        .into_iter()
        .map(|field| field.trim().to_ascii_lowercase().replace('-', "_"))
        .filter(|field| !field.is_empty())
        .collect();
    if normalized.is_empty() {
        normalized = DEFAULT_REQUIRED_READINESS_FIELDS
            .iter()
            .map(|field| (*field).to_string())
            .collect();
    }
    normalized.sort();
    normalized.dedup();
    normalized
}

fn normalize_readiness_report(value: &Value) -> Option<Value> {
    if let Some(readiness) = value.get("readiness")
        && readiness.is_object()
    {
        return Some(readiness.clone());
    }
    if value.is_object() {
        return Some(value.clone());
    }
    None
}

fn missing_required_fields(readiness: Option<&Value>, required: &[String]) -> Vec<String> {
    required
        .iter()
        .filter(|field| {
            readiness
                .and_then(|report| report.get(field.as_str()))
                .and_then(Value::as_bool)
                != Some(true)
        })
        .cloned()
        .collect()
}

fn guard_metadata(
    entry: &ServiceEntry,
    label: &str,
    expected: Option<&str>,
    keys: &[&str],
) -> anyhow::Result<()> {
    let Some(expected) = expected.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(());
    };
    let actual = metadata_value(entry, keys);
    if Some(expected) != actual {
        anyhow::bail!("expected {label}='{expected}' but instance metadata has {actual:?}");
    }
    Ok(())
}

fn metadata_value<'a>(entry: &'a ServiceEntry, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| entry.metadata.get(*key).map(String::as_str))
        .find(|value| !value.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_tool_slug_round_trips() {
        let entry = ServiceEntry::new("maya", "127.0.0.1", 18080);
        let slug = local_instance::local_tool_slug(&entry, "maya_scene__get_session_info");
        let parsed = parse_local_tool_slug(&slug);

        assert_eq!(parsed.dcc_type.as_deref(), Some("maya"));
        assert_eq!(
            parsed.instance_hint.as_deref(),
            Some(local_instance::instance_short(&entry).as_str())
        );
        assert_eq!(parsed.backend_tool, "maya_scene__get_session_info");
    }

    #[test]
    fn filter_incompatible_tool_hits_keeps_compatible_and_drops_foreign_dcc() {
        let payload = json!({
            "tools": [
                {"name": "maya_op", "dcc": "maya"},
                {"name": "blender_op", "dcc": "blender"},
                {"name": "from_scope", "_meta": {"dcc": {"scope": "Blender"}}},
                {"name": "from_scope_alias", "_meta": {"dcc": {"scopeType": "blender"}}},
                {"name": "universal", "dcc": "any"},
                {"name": "untyped"}
            ]
        });

        let filtered = filter_incompatible_tool_hits(payload, "maya");
        let names: Vec<&str> = filtered["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(names, vec!["maya_op", "universal", "untyped"]);
    }

    #[test]
    fn load_skill_request_strips_local_routing_fields() {
        let (dcc_type, instance_id, backend_body) = split_load_skill_request(json!({
            "skill_name": "workflow",
            "dcc_type": "unreal",
            "dcc": "unreal-legacy",
            "instance_id": "abc12345",
            "activate_groups": false
        }))
        .unwrap();

        assert_eq!(dcc_type.as_deref(), Some("unreal"));
        assert_eq!(instance_id.as_deref(), Some("abc12345"));
        assert_eq!(
            backend_body,
            json!({
                "skill_name": "workflow",
                "activate_groups": false
            })
        );
    }

    #[tokio::test]
    async fn local_search_does_not_count_primary_hits_from_another_dcc() {
        use axum::Json;
        use axum::Router;
        use axum::http::{HeaderMap, StatusCode, header};
        use axum::response::{IntoResponse, Response};
        use axum::routing::post;
        use dcc_mcp_transport::discovery::file_registry::FileRegistry;
        use tempfile::TempDir;

        async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
            let accept = headers
                .get(header::ACCEPT)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
                return StatusCode::NOT_ACCEPTABLE.into_response();
            }
            let method = body["method"].as_str().unwrap_or_default();
            let id = body["id"].clone();
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "maya-primary", "version": "0.1.0"}
                    }
                }))
                .into_response(),
                "notifications/initialized" => {
                    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
                }
                "tools/list" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"tools": [
                        {"name": "maya_scene__info", "description": "Maya scene", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}}
                    ]}
                }))
                .into_response(),
                "tools/call" => {
                    // Primary response returns only a Blender hit; with limit=1
                    // it must not satisfy the limit for this Maya instance.
                    let payload = json!({
                        "tools": [{"kind": "tool", "name": "blender_scene__info", "dcc": "blender"}],
                        "skill_candidates": []
                    });
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": false,
                            "content": [{"type": "text", "text": payload.to_string()}]
                        }
                    }))
                    .into_response()
                }
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
                .await
                .unwrap()
        });

        let reg_dir = TempDir::new().unwrap();
        let fr = FileRegistry::new(reg_dir.path()).unwrap();
        let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
        entry
            .metadata
            .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
        fr.register(entry).unwrap();

        let result = search_local(
            reg_dir.path().to_path_buf(),
            SearchRequest {
                query: Some("scene".to_string()),
                dcc_type: Some("maya".to_string()),
                instance_id: None,
                limit: Some(1),
            },
        )
        .await
        .expect("search succeeds");
        let names: Vec<&str> = result["hits"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|h| h.get("backend_tool").and_then(Value::as_str))
            .collect();
        // The Blender primary hit is filtered before the limit check, so the
        // compatible tools/list fallback is recovered instead.
        assert_eq!(names, vec!["maya_scene__info"]);
        srv.abort();
    }

    #[tokio::test]
    async fn local_search_fallback_deduplicates_same_name_before_truncating() {
        use axum::Json;
        use axum::Router;
        use axum::http::{HeaderMap, StatusCode, header};
        use axum::response::{IntoResponse, Response};
        use axum::routing::post;
        use dcc_mcp_transport::discovery::file_registry::FileRegistry;
        use tempfile::TempDir;

        async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
            let accept = headers
                .get(header::ACCEPT)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
                return StatusCode::NOT_ACCEPTABLE.into_response();
            }
            let method = body["method"].as_str().unwrap_or_default();
            let id = body["id"].clone();
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "fallback-maya", "version": "0.1.0"}
                    }
                }))
                .into_response(),
                "notifications/initialized" => {
                    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
                }
                "tools/list" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "tools": [
                            {"name": "aaa_shared_scene", "description": "Inspect scene (Maya)", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}},
                            {"name": "aaa_shared_scene", "description": "Inspect scene (universal)", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "any"}}},
                            {"name": "zzz_distinct_scene", "description": "Another scene tool", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}}
                        ]
                    }
                }))
                .into_response(),
                "tools/call" => {
                    // Force the tools/list fallback: no primary hits.
                    let payload = json!({"tools": [], "skill_candidates": []});
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": true,
                            "content": [{"type": "text", "text": payload.to_string()}]
                        }
                    }))
                    .into_response()
                }
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
                .await
                .unwrap()
        });

        let reg_dir = TempDir::new().unwrap();
        let fr = FileRegistry::new(reg_dir.path()).unwrap();
        let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
        entry
            .metadata
            .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
        fr.register(entry).unwrap();

        let result = search_local(
            reg_dir.path().to_path_buf(),
            SearchRequest {
                query: Some("scene".to_string()),
                dcc_type: Some("maya".to_string()),
                instance_id: None,
                limit: Some(2),
            },
        )
        .await
        .expect("fallback search succeeds");

        let hits = result["hits"].as_array().expect("hits");
        let names: Vec<&str> = hits
            .iter()
            .filter_map(|h| h.get("backend_tool").and_then(Value::as_str))
            .collect();
        // The two `aaa_shared_scene` variants must collapse to one row before
        // truncation, leaving a slot for the later, distinct Maya tool. The
        // surviving variant must be the instance-scoped one the call dispatches.
        assert_eq!(names, vec!["aaa_shared_scene", "zzz_distinct_scene"]);
        let shared = &hits[0];
        assert_eq!(shared["dcc"], "maya");
        assert_eq!(result["total"], 2);
        srv.abort();
    }

    #[tokio::test]
    async fn local_search_merges_tools_list_without_cross_dcc_tools_on_partial_hits() {
        use axum::Json;
        use axum::Router;
        use axum::http::{HeaderMap, StatusCode, header};
        use axum::response::{IntoResponse, Response};
        use axum::routing::post;
        use dcc_mcp_transport::discovery::file_registry::FileRegistry;
        use tempfile::TempDir;

        async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
            let accept = headers
                .get(header::ACCEPT)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
                return StatusCode::NOT_ACCEPTABLE.into_response();
            }
            let method = body["method"].as_str().unwrap_or_default();
            let id = body["id"].clone();
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "legacy-maya", "version": "0.1.0"}
                    }
                }))
                .into_response(),
                "notifications/initialized" => {
                    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
                }
                "tools/list" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "tools": [
                            {"name": "maya_scene__get_scene_info", "description": "Maya scene info", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}},
                            {"name": "blender_scene__render_preview", "description": "Blender-only scene tool", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "blender"}}},
                            {"name": "shared_scene__inspect", "description": "Untyped loaded scene inspect", "inputSchema": {"type": "object"}}
                        ]
                    }
                }))
                .into_response(),
                "tools/call" => {
                    // Legacy server returns only the Maya-typed hit and drops the untyped loaded tool.
                    let payload = json!({
                        "total": 1,
                        "tools": [{
                            "kind": "tool",
                            "name": "maya_scene__get_scene_info",
                            "description": "Maya scene info",
                            "dcc": "maya"
                        }],
                        "skill_candidates": []
                    });
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": false,
                            "content": [{"type": "text", "text": payload.to_string()}]
                        }
                    }))
                    .into_response()
                }
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
                .await
                .unwrap()
        });

        let reg_dir = TempDir::new().unwrap();
        let fr = FileRegistry::new(reg_dir.path()).unwrap();
        let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
        entry
            .metadata
            .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
        fr.register(entry).unwrap();

        let result = search_local(
            reg_dir.path().to_path_buf(),
            SearchRequest {
                query: Some("scene".to_string()),
                dcc_type: Some("maya".to_string()),
                instance_id: None,
                limit: Some(10),
            },
        )
        .await
        .expect("partial-hit merge succeeds");
        let hits = result["hits"].as_array().expect("hits");
        let names: Vec<&str> = hits
            .iter()
            .filter_map(|h| h.get("backend_tool").and_then(Value::as_str))
            .collect();
        // The Blender-only tool is present in tools/list and matches "scene",
        // but must not be merged into a Maya instance's hits. The universal
        // (no scope) tool is still recovered.
        assert_eq!(
            names,
            vec!["maya_scene__get_scene_info", "shared_scene__inspect"]
        );
        srv.abort();
    }

    #[tokio::test]
    async fn describe_local_prefers_the_instance_dcc_scope_for_same_name_tool() {
        use axum::Json;
        use axum::Router;
        use axum::http::{HeaderMap, StatusCode, header};
        use axum::response::{IntoResponse, Response};
        use axum::routing::post;
        use dcc_mcp_transport::discovery::file_registry::FileRegistry;
        use tempfile::TempDir;

        async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
            let accept = headers
                .get(header::ACCEPT)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
                return StatusCode::NOT_ACCEPTABLE.into_response();
            }
            let method = body["method"].as_str().unwrap_or_default();
            let id = body["id"].clone();
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "scoped-maya", "version": "0.1.0"}
                    }
                }))
                .into_response(),
                "notifications/initialized" => {
                    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
                }
                "tools/list" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "tools": [
                            {"name": "shared_op", "description": "Blender variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "blender"}}},
                            {"name": "shared_op", "description": "Maya variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}}
                        ]
                    }
                }))
                .into_response(),
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
                .await
                .unwrap()
        });

        let reg_dir = TempDir::new().unwrap();
        let fr = FileRegistry::new(reg_dir.path()).unwrap();
        let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
        entry
            .metadata
            .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
        fr.register(entry).unwrap();

        let described = describe_local(reg_dir.path().to_path_buf(), "shared_op".to_string())
            .await
            .expect("describe succeeds");
        assert_eq!(described["tool"]["description"], "Maya variant");
        srv.abort();
    }

    /// Spin up a minimal MCP discovery endpoint that lists `tools` unchanged,
    /// register it as a Maya instance, and return the describe target.
    async fn describe_against_tools(
        tools: Value,
    ) -> (anyhow::Result<Value>, tokio::task::JoinHandle<()>) {
        use axum::Json;
        use axum::Router;
        use axum::extract::State;
        use axum::http::{HeaderMap, StatusCode, header};
        use axum::response::{IntoResponse, Response};
        use axum::routing::post;
        use dcc_mcp_transport::discovery::file_registry::FileRegistry;
        use tempfile::TempDir;

        async fn mcp_handler(
            State(tools): State<Value>,
            headers: HeaderMap,
            Json(body): Json<Value>,
        ) -> Response {
            let accept = headers
                .get(header::ACCEPT)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
                return StatusCode::NOT_ACCEPTABLE.into_response();
            }
            let method = body["method"].as_str().unwrap_or_default();
            let id = body["id"].clone();
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "scoped-maya", "version": "0.1.0"}
                    }
                }))
                .into_response(),
                "notifications/initialized" => {
                    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
                }
                "tools/list" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"tools": tools}
                }))
                .into_response(),
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/mcp", post(mcp_handler))
            .with_state(tools);
        let srv = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let reg_dir = TempDir::new().unwrap();
        let reg_path = reg_dir.path().to_path_buf();
        let fr = FileRegistry::new(&reg_path).unwrap();
        let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
        entry
            .metadata
            .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
        fr.register(entry).unwrap();

        // Keep TempDir alive for the duration of the describe call.
        let result = describe_local(reg_path, "shared_op".to_string()).await;
        drop(reg_dir);
        (result, srv)
    }

    #[tokio::test]
    async fn describe_returns_not_found_when_only_incompatible_dcc_definition_exists() {
        let (result, srv) = describe_against_tools(json!([
            {"name": "shared_op", "description": "Blender variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "blender"}}}
        ]))
        .await;

        assert!(
            result.is_err(),
            "incompatible-only tool must not be described"
        );
        let err = result.unwrap_err().to_string();
        assert!(err.contains("was not found"), "unexpected error: {err}");
        srv.abort();
    }

    #[tokio::test]
    async fn describe_prefers_any_over_untyped_and_reads_scope_type_alias() {
        let (result, srv) = describe_against_tools(json!([
            {"name": "shared_op", "description": "Untyped variant", "inputSchema": {"type": "object"}},
            {"name": "shared_op", "description": "Blender alias variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scopeType": "blender"}}},
            {"name": "shared_op", "description": "Any variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "any"}}}
        ]))
        .await;

        let described = result.expect("describe succeeds");
        // Registry precedence for a scoped call: exact host, then `any`, then
        // untyped. The Blender-only alias variant must not be treated as
        // universal, and `any` must win over the untyped entry.
        assert_eq!(described["tool"]["description"], "Any variant");
        srv.abort();
    }
}
