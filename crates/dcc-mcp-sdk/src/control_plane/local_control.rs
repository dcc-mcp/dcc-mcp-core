//! Local `FileRegistry` + direct MCP control path.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use dcc_mcp_client::{McpClientError, McpHttpClient};
use dcc_mcp_naming::DEFAULT_DCC;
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

/// Upper bound on the optional `tools/list` enrichment of an otherwise usable
/// `search_tools` result. Primary hits already satisfy the query, so a slow
/// sidecar must never stall the whole search behind the client's default
/// per-request timeout (30 seconds), repeated once per instance.
const ENRICHMENT_TIMEOUT: Duration = Duration::from_secs(2);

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
            // When the primary search is unusable (zero hits or isError), a
            // `tools/list` reply is the required recovery, not optional
            // enrichment: give it the full client timeout. The short budget
            // applies only when primary hits already satisfy the query and we
            // are merely topping them up to `limit`.
            let recovery = is_error || existing_len == 0;
            let listed = if recovery {
                list_mcp_tools(&discovery_url).await
            } else {
                list_mcp_tools_bounded(&discovery_url).await
            };
            if let Ok(tools) = listed {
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
/// A DCC scope of `""`, `"any"`, the default `python` scope, or a missing
/// scope means the tool is universal and stays discoverable on every host.
/// A Skill with no declared DCC gets the default scope, so CLI discovery
/// must not filter it as foreign on a Blender or Maya instance. A scope
/// naming another host is filtered out so a sidecar cannot report another
/// host's tool as a hit on the selected instance. `tools/list` entries carry
/// the scope in `_meta.dcc.scope` (or its `scopeType` alias); primary
/// `search_tools` hits carry it in their top-level `dcc` field.
fn tool_matches_dcc_scope(tool: &Value, dcc_type: &str) -> bool {
    tool_dcc_scope(tool)
        .map(|scope| scope_is_universal(&scope) || scope.eq_ignore_ascii_case(dcc_type))
        .unwrap_or(true)
}

/// Whether a declared DCC scope is universal (visible on every host).
fn scope_is_universal(scope: &str) -> bool {
    scope.is_empty() || scope.eq_ignore_ascii_case("any") || scope.eq_ignore_ascii_case(DEFAULT_DCC)
}

/// Precedence for same-name variants during discovery: exact host, then
/// `any`, then the default `python` scope, then the empty/untyped scope.
/// This mirrors the registry's scoped view so the variant listed by search
/// is the one describe and dispatch resolve.
fn scope_rank(scope: &str, dcc_type: &str) -> u8 {
    if scope.eq_ignore_ascii_case(dcc_type) {
        0
    } else if scope.eq_ignore_ascii_case("any") {
        1
    } else if scope.eq_ignore_ascii_case(DEFAULT_DCC) {
        2
    } else if scope.is_empty() {
        3
    } else {
        4
    }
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

    // One logical tool can appear more than once in `tools/list`: an
    // instance-scoped variant and a universal (`any`/untyped) variant share a
    // name. Collapse them to one row per name *before* matching the query and
    // before truncating. Keep the variant a scoped call actually dispatches —
    // exact host, then `any`, then untyped — matching `describe_local`'s
    // precedence. Otherwise a query that only matches the universal variant's
    // description would return that description while describe/call select the
    // host variant. The BTreeMap also gives deterministic name ordering.
    let mut by_name: BTreeMap<String, (u8, Value)> = BTreeMap::new();
    for tool in tools {
        let Some(name) = tool.get("name").and_then(Value::as_str) else {
            continue;
        };
        if CORE_META_TOOLS.contains(&name)
            || name.starts_with("__skill__")
            || name.starts_with("__group__")
        {
            continue;
        }
        if !tool_matches_dcc_scope(&tool, dcc_type) {
            continue;
        }
        let scope = tool_dcc_scope(&tool).unwrap_or_default();
        let rank = scope_rank(&scope, dcc_type);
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

    // Match the query only after picking the callable variant, so the
    // description returned by search is the one describe/call actually use.
    by_name
        .into_values()
        .filter(|(_, tool)| {
            let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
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
        .map(|(_, tool)| tool)
        .take(limit)
        .collect()
}

pub async fn describe_local(registry_dir: PathBuf, tool_slug: String) -> anyhow::Result<Value> {
    let route = resolve_tool_route(&registry_dir, &tool_slug, None, None)?;
    let tools = list_mcp_tools(&local_instance::discovery_mcp_url(&route.entry)).await?;
    // Same-name tools from several hosts appear once each in `tools/list`.
    // Select the variant with the same precedence a scoped call uses in the
    // registry: exact host, then `any`, then default `python`, then untyped.
    // Never fall back to a name-only match scoped to another host: that would
    // describe a schema with a dispatch record for this instance while the
    // call runs a different tool. When no compatible definition exists,
    // report not found.
    let dcc = &route.entry.dcc_type;
    let tool = tools
        .iter()
        .filter(|tool| {
            tool.get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| name == route.backend_tool)
        })
        .filter(|tool| tool_matches_dcc_scope(tool, dcc))
        .min_by_key(|tool| scope_rank(&tool_dcc_scope(tool).unwrap_or_default(), dcc));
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
    // Route only exact skill-discovery read tools to the discovery endpoint;
    // keep skill loading, info, host actions, and mutations on dispatch.
    let target_url = match route.backend_tool.as_str() {
        "list_skills" | "search_skills" => local_instance::discovery_mcp_url(&route.entry),
        _ => local_instance::mcp_url(&route.entry),
    };
    let result = mcp_call_tool(&target_url, &route.backend_tool, arguments.clone(), meta)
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

/// `tools/list` as an optional enrichment of primary search results.
///
/// Unlike the primary call, this is best-effort: cap both the per-request
/// timeout and the total time so a slow or unresponsive discovery endpoint
/// cannot block usable hits for `ENRICHMENT_TIMEOUT`, repeated per instance.
async fn list_mcp_tools_bounded(mcp_url: &str) -> anyhow::Result<Vec<Value>> {
    match tokio::time::timeout(ENRICHMENT_TIMEOUT, list_mcp_tools(mcp_url)).await {
        Ok(result) => result,
        Err(elapsed) => Err(elapsed.into()),
    }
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
#[path = "local_control_tests.rs"]
mod tests;
