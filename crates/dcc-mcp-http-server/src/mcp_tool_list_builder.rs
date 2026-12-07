//! Assemble and paginate the MCP `tools/list` surface for rmcp.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use dcc_mcp_gateway_core::capability_naming::{BareNameInput, resolve_bare_names};
use dcc_mcp_jsonrpc::{McpTool, TOOLS_LIST_PAGE_SIZE, decode_cursor, encode_cursor};
use dcc_mcp_naming::validate_tool_name;

use crate::handlers::build_core_tools;
use crate::mcp_tool_catalog::{
    SchemaProjection, action_meta_to_mcp_tool, build_group_stub, build_lazy_action_tools,
    build_skill_stub,
};
use crate::server_state::{CachedToolList, ServerState, ToolListCacheKey};
use crate::session::{ToolListSnapshot, ToolListSnapshotExt};

/// Build the full tool list: core tools, registry actions, stubs, and session dynamic tools.
#[must_use]
pub fn assemble_full_tool_list(
    state: &ServerState,
    include_output_schema: bool,
    session_id: Option<&str>,
) -> Vec<McpTool> {
    let mut tools: Vec<McpTool> = Vec::with_capacity(64);
    tools.extend_from_slice(build_core_tools());
    if state.features.lazy_actions {
        tools.extend(build_lazy_action_tools());
    }

    // In an embedded sidecar the host has one DCC type. A scoped listing keeps
    // the host's same-name variant instead of the last global registration,
    // so tools/list, discovery, describe and dispatch agree on tool identity.
    let actions = match state.host_dcc_type.as_deref() {
        Some(dcc) => state.registry.list_actions(Some(dcc)),
        None => state.registry.list_actions(None),
    };

    let bare_eligible: HashSet<(String, String)> = if state.features.bare_tool_names {
        let inputs: Vec<BareNameInput<'_>> = actions
            .iter()
            .filter(|m| m.enabled)
            .filter_map(|m| {
                m.skill_name.as_deref().map(|sn| BareNameInput {
                    skill_name: sn,
                    action_name: m.name.as_str(),
                })
            })
            .collect();
        resolve_bare_names(&inputs)
    } else {
        HashSet::new()
    };

    let mut inactive_groups: BTreeMap<(Option<String>, String), Vec<String>> = BTreeMap::new();
    for meta in &actions {
        if meta.enabled {
            tools.push(action_meta_to_mcp_tool(
                meta,
                include_output_schema,
                &bare_eligible,
                state.declared_capabilities.as_ref(),
                SchemaProjection::ToolsListCompatible,
            ));
        } else if !meta.group.is_empty() {
            inactive_groups
                .entry((meta.skill_name.clone(), meta.group.clone()))
                .or_default()
                .push(meta.name.clone());
        }
    }

    if !state.features.exclude_group_stubs_from_tools_list {
        for ((skill_name, group), names) in &inactive_groups {
            let mut stub = build_group_stub(group, names);
            if let Some(skill_name) = skill_name {
                stub.name = group_stub_name(Some(skill_name), group);
                stub.description = stub
                    .description
                    .replacen(
                        &format!("Inactive group '{group}'"),
                        &format!("Inactive group '{group}' in skill '{skill_name}'"),
                        1,
                    )
                    .replacen(
                        &format!("activate_tool_group(\"{group}\")"),
                        &format!(
                            "activate_tool_group(group_name=\"{group}\", skill_name=\"{skill_name}\")"
                        ),
                        1,
                    );
            }
            tools.push(stub);
        }
    }

    if !state.features.exclude_skill_stubs_from_tools_list {
        let unloaded = state.catalog.list_skills(Some("unloaded"));
        for summary in &unloaded {
            tools.push(build_skill_stub(summary));
        }
    }

    if let Some(sid) = session_id {
        tools.extend(state.sessions.dynamic_tools_for_list(sid));
    }

    tools.retain(tool_name_is_client_safe);
    tools
}

fn current_tool_list_key(state: &ServerState, include_output_schema: bool) -> ToolListCacheKey {
    ToolListCacheKey {
        server_generation: state.current_registry_generation(),
        registry_generation: state.registry.generation(),
        catalog_generation: state.catalog.generation(),
        include_output_schema,
        host_dcc_type: state.host_dcc_type.clone(),
    }
}

fn store_cached_tool_list(
    cache: &parking_lot::RwLock<Option<CachedToolList>>,
    state: &ServerState,
    key: ToolListCacheKey,
    built: Arc<[McpTool]>,
) -> Arc<[McpTool]> {
    let mut guard = cache.write();
    let live_key = current_tool_list_key(state, key.include_output_schema);
    if key == live_key {
        if let Some(existing) = guard.as_ref()
            && existing.key == key
        {
            return Arc::clone(&existing.tools);
        }
        *guard = Some(CachedToolList {
            key,
            tools: Arc::clone(&built),
        });
    }
    built
}

/// Cached `Arc<[McpTool]>` wrapper around [`assemble_full_tool_list`] (`R1-P1-13`).
///
/// When `state.enable_tool_cache` is `true`, reuses the cached slice across
/// paginated `tools/list` pages until `ServerState`, `ToolRegistry`, or
/// `SkillCatalog` generation changes. Stateful sessions (`session_id.is_some()`)
/// also cache per-session dynamic tools inside `ToolListSnapshot`.
#[must_use]
pub fn assemble_full_tool_list_arc(
    state: &ServerState,
    include_output_schema: bool,
    session_id: Option<&str>,
) -> Arc<[McpTool]> {
    if !state.enable_tool_cache {
        return Arc::from(assemble_full_tool_list(
            state,
            include_output_schema,
            session_id,
        ));
    }

    let key = current_tool_list_key(state, include_output_schema);

    if let Some(sid) = session_id {
        if let Some(ext) = state.sessions.get_tool_list_snapshot_ext(sid)
            && ext.server_generation == key.server_generation
            && ext.registry_generation == key.registry_generation
            && ext.catalog_generation == key.catalog_generation
            && ext.include_output_schema == key.include_output_schema
            && ext.host_dcc_type == key.host_dcc_type
        {
            return ext.tools;
        }
        // Snapshot the invalidation epoch before assembling. A dynamic-tool
        // change during assembly bumps it, and the atomic setter below will
        // then reject the stale result instead of resurrecting it.
        let cache_epoch = state.sessions.tool_list_epoch(sid);
        let base = assemble_full_tool_list_arc(state, include_output_schema, None);
        let dynamic = state.sessions.dynamic_tools_for_list(sid);
        let tools: Arc<[McpTool]> = if dynamic.is_empty() {
            base
        } else {
            let mut merged = Vec::with_capacity(base.len() + dynamic.len());
            merged.extend(base.iter().cloned());
            merged.extend(dynamic.into_iter().filter(tool_name_is_client_safe));
            Arc::from(merged)
        };
        // Publish both views atomically. If a dynamic-tool change invalidated
        // the cache while we assembled, the epoch check rejects this result
        // and the next call rebuilds from authoritative state.
        let _ = state.sessions.set_tool_list_cache(
            sid,
            cache_epoch,
            ToolListSnapshot {
                tools: tools.to_vec(),
                generation: key.server_generation,
                total: tools.len(),
            },
            ToolListSnapshotExt {
                tools: Arc::clone(&tools),
                server_generation: key.server_generation,
                registry_generation: key.registry_generation,
                catalog_generation: key.catalog_generation,
                include_output_schema: key.include_output_schema,
                host_dcc_type: key.host_dcc_type.clone(),
            },
        );
        return tools;
    }

    if let Some(cached) = state.tool_list_cache.read().as_ref()
        && cached.key == key
    {
        return Arc::clone(&cached.tools);
    }

    let built: Arc<[McpTool]> =
        Arc::from(assemble_full_tool_list(state, include_output_schema, None));
    store_cached_tool_list(&state.tool_list_cache, state, key, built)
}

/// Modern annotations are validated against the actual dispatch winner's
/// source schema, never against the lossy legacy compatibility projection.
#[cfg(feature = "mcp-2026-07-28")]
pub(crate) fn assemble_modern_tool_list(state: &ServerState) -> Vec<McpTool> {
    project_modern_tools(state, assemble_full_tool_list(state, true, None))
}

/// Cached `Arc<[McpTool]>` wrapper for modern stateless `tools/list` (`R1-P1-13`).
#[cfg(feature = "mcp-2026-07-28")]
pub(crate) fn assemble_modern_tool_list_arc(state: &ServerState) -> Arc<[McpTool]> {
    if !state.enable_tool_cache {
        return Arc::from(assemble_modern_tool_list(state));
    }

    let key = current_tool_list_key(state, true);

    if let Some(cached) = state.modern_tool_list_cache.read().as_ref()
        && cached.key == key
    {
        return Arc::clone(&cached.tools);
    }

    let base = assemble_full_tool_list_arc(state, true, None);
    let built: Arc<[McpTool]> = Arc::from(project_modern_tools(state, base.to_vec()));
    store_cached_tool_list(&state.modern_tool_list_cache, state, key, built)
}

#[cfg(feature = "mcp-2026-07-28")]
fn project_modern_tools(state: &ServerState, mut tools: Vec<McpTool>) -> Vec<McpTool> {
    use crate::mcp_tool_catalog::simplify_mcp_input_schema;
    use crate::rmcp_tool_call_dispatch::{stateless_wire_tool, warn_invalid_parameter_schema};

    let mut names = HashSet::new();
    tools.retain_mut(|tool| {
        if !names.insert(tool.name.clone()) {
            return false;
        }
        let Some((mut winner, projection)) =
            stateless_wire_tool(state, &tool.name, state.host_dcc_type.as_deref())
        else {
            return true;
        };
        match dcc_mcp_jsonrpc::scan_mcp_param_headers(&winner.input_schema) {
            Ok(declarations) => {
                if declarations.is_empty() && projection == SchemaProjection::ToolsListCompatible {
                    winner.input_schema = simplify_mcp_input_schema(&winner.input_schema);
                }
                *tool = winner;
                true
            }
            Err(issue) => {
                warn_invalid_parameter_schema(&tool.name, issue.reason);
                false
            }
        }
    });
    tools
}

const GROUP_SKILL_SEPARATOR: &str = "__for_skill__";

pub(crate) fn group_stub_name(skill_name: Option<&str>, group: &str) -> String {
    let name = match skill_name {
        Some(skill_name) => format!("__group__{group}{GROUP_SKILL_SEPARATOR}{skill_name}"),
        None => format!("__group__{group}"),
    };
    if validate_tool_name(&name).is_ok() {
        return name;
    }

    // ponytail: long stubs are error-only; use a stable bounded key instead
    // of adding a runtime lookup map solely to recover their display names.
    let mut hasher = DefaultHasher::new();
    skill_name.hash(&mut hasher);
    group.hash(&mut hasher);
    format!("__group__scoped_{:016x}", hasher.finish())
}

pub(crate) fn parse_group_stub_name(name: &str) -> Option<(Option<&str>, &str)> {
    let value = name.strip_prefix("__group__")?;
    match value.rsplit_once(GROUP_SKILL_SEPARATOR) {
        Some((group, skill_name)) if !group.is_empty() && !skill_name.is_empty() => {
            Some((Some(skill_name), group))
        }
        _ if !value.is_empty() => Some((None, value)),
        _ => None,
    }
}

fn tool_name_is_client_safe(tool: &McpTool) -> bool {
    match validate_tool_name(&tool.name) {
        Ok(()) => true,
        Err(err) => {
            tracing::warn!(
                tool_name = %tool.name,
                error = %err,
                "dropping invalid MCP tool name from tools/list"
            );
            false
        }
    }
}

/// Paginate a tool list using MCP cursor tokens.
#[must_use]
pub fn slice_tools_page(
    mut tools: Vec<McpTool>,
    cursor_str: Option<&str>,
) -> (Vec<McpTool>, Option<String>) {
    let total = tools.len();
    let cursor: usize = cursor_str.and_then(decode_cursor).unwrap_or(0);
    let page_end = cursor.saturating_add(TOOLS_LIST_PAGE_SIZE).min(total);
    let page: Vec<McpTool> = if cursor < total {
        tools.drain(cursor..page_end).collect()
    } else {
        Vec::new()
    };
    let next_cursor = if page_end < total {
        Some(encode_cursor(page_end))
    } else {
        None
    };
    (page, next_cursor)
}

/// Zero-clone pagination over a borrowed tool slice (`R1-P1-13`).
#[must_use]
pub fn slice_tools_slice<'a>(
    tools: &'a [McpTool],
    cursor_str: Option<&str>,
) -> (&'a [McpTool], Option<String>) {
    let total = tools.len();
    let cursor: usize = cursor_str.and_then(decode_cursor).unwrap_or(0);
    let page_end = cursor.saturating_add(TOOLS_LIST_PAGE_SIZE).min(total);
    let page = if cursor < total {
        &tools[cursor..page_end]
    } else {
        &[]
    };
    let next_cursor = if page_end < total {
        Some(encode_cursor(page_end))
    } else {
        None
    };
    (page, next_cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "mcp-2026-07-28")]
    #[test]
    fn colliding_alias_retains_actual_winner_safety_and_output_contract_in_either_order() {
        use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
        use dcc_mcp_models::SkillToolAnnotations;
        use dcc_mcp_skills::SkillCatalog;
        use serde_json::json;
        use std::sync::Arc;

        let winner = ToolMeta {
            name: "echo".into(),
            description: "actual destructive winner".into(),
            input_schema: json!({"type":"object", "properties": {
                "tenant":{"type":"string", "x-mcp-header":"Tenant"}
            }}),
            output_schema: json!({"type":"object", "required":["actual"]}),
            annotations: SkillToolAnnotations {
                read_only_hint: Some(false),
                destructive_hint: Some(true),
                ..Default::default()
            },
            ..Default::default()
        };
        let alias = ToolMeta {
            name: "fixture_tools__echo".into(),
            skill_name: Some("fixture-tools".into()),
            description: "shadowed read-only alias".into(),
            input_schema: json!({"type":"object"}),
            output_schema: json!({"type":"string"}),
            annotations: SkillToolAnnotations {
                read_only_hint: Some(true),
                destructive_hint: Some(false),
                ..Default::default()
            },
            ..Default::default()
        };
        let registry = Arc::new(ToolRegistry::new());
        registry.register_action(winner.clone());
        registry.register_action(alias.clone());
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            registry.clone(),
            dispatcher.clone(),
        ));
        let state = ServerState::builder(registry, dispatcher, catalog)
            .with_bare_tool_names(true)
            .build();
        let bare = HashSet::from([("fixture-tools".into(), "fixture_tools__echo".into())]);
        let expected = action_meta_to_mcp_tool(&winner, true, &bare, &[], SchemaProjection::Full);
        let loser = action_meta_to_mcp_tool(
            &alias,
            true,
            &bare,
            &[],
            SchemaProjection::ToolsListCompatible,
        );
        assert_eq!(loser.name, expected.name);
        // Explicit orders avoid relying on randomized DashMap iteration.
        for rows in [
            vec![loser.clone(), expected.clone()],
            vec![expected.clone(), loser],
        ] {
            let projected = project_modern_tools(&state, rows);
            assert_eq!(serde_json::to_value(projected).unwrap(), json!([expected]));
        }
    }

    /// The modern, stateless tools/list must keep the host-selected same-name
    /// definition, not replace it with the foreign global registry winner.
    #[cfg(feature = "mcp-2026-07-28")]
    #[test]
    fn modern_tool_list_preserves_host_selected_variant() {
        use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
        use dcc_mcp_skills::SkillCatalog;
        use std::sync::Arc;

        let registry = Arc::new(ToolRegistry::new());
        // Blender registers last, so the global name map keeps its entry.
        for (dcc, description) in [("maya", "Maya variant"), ("blender", "Blender variant")] {
            registry.register_action(ToolMeta {
                name: "shared_op".into(),
                description: description.into(),
                dcc: dcc.into(),
                enabled: true,
                ..Default::default()
            });
        }
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(registry, dispatcher, catalog)
            .with_host_dcc_type("maya")
            .build();

        let description = |tools: &[McpTool]| {
            tools
                .iter()
                .find(|tool| tool.name == "shared_op")
                .expect("shared_op listed")
                .description
                .clone()
        };
        assert_eq!(
            description(&assemble_full_tool_list_arc(&state, true, None)),
            "Maya variant"
        );
        assert_eq!(
            description(&assemble_modern_tool_list_arc(&state)),
            "Maya variant"
        );
    }

    fn pagination_tools() -> Vec<McpTool> {
        (0..TOOLS_LIST_PAGE_SIZE * 2 + 1)
            .map(|index| McpTool {
                name: format!("tool_{index}"),
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn slice_tools_page_out_of_range_cursors_end_pagination() {
        for offset in [
            usize::MAX,
            usize::MAX - TOOLS_LIST_PAGE_SIZE + 1,
            pagination_tools().len(),
        ] {
            let cursor = encode_cursor(offset);
            let (page, next_cursor) = slice_tools_page(pagination_tools(), Some(&cursor));
            assert!(page.is_empty(), "offset: {offset}");
            assert_eq!(next_cursor, None, "offset: {offset}");
        }
    }

    #[test]
    fn slice_tools_page_preserves_page_order_and_completion() {
        let mut cursor = None;
        let mut names = Vec::new();
        for expected_size in [TOOLS_LIST_PAGE_SIZE, TOOLS_LIST_PAGE_SIZE, 1] {
            let (page, next_cursor) = slice_tools_page(pagination_tools(), cursor.as_deref());
            assert_eq!(page.len(), expected_size);
            names.extend(page.into_iter().map(|tool| tool.name));
            cursor = next_cursor;
        }
        assert_eq!(cursor, None);
        assert_eq!(
            names,
            pagination_tools()
                .into_iter()
                .map(|tool| tool.name)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn slice_tools_page_malformed_cursors_keep_first_page_fallback() {
        for cursor in ["0é0".to_owned(), "30".repeat(4096), "gg".to_owned()] {
            let (page, next_cursor) = slice_tools_page(pagination_tools(), Some(&cursor));
            assert_eq!(page.len(), TOOLS_LIST_PAGE_SIZE);
            assert_eq!(page[0].name, "tool_0");
            assert_eq!(next_cursor, Some(encode_cursor(TOOLS_LIST_PAGE_SIZE)));
        }
    }

    #[test]
    fn scoped_group_stub_names_stay_client_safe() {
        let skill_name = "a".repeat(40);
        let name = group_stub_name(Some(&skill_name), "inspection");

        assert!(validate_tool_name(&name).is_ok(), "{name}");
        assert_eq!(name, group_stub_name(Some(&skill_name), "inspection"));
        assert_eq!(
            parse_group_stub_name("__group__inspection__for_skill__houdini-scene"),
            Some((Some("houdini-scene"), "inspection"))
        );
    }

    #[test]
    fn tools_list_cache_reuses_arc_across_pages_and_invalidates_on_mutations() {
        use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
        use dcc_mcp_models::SkillMetadata;
        use dcc_mcp_skills::SkillCatalog;

        let registry = Arc::new(ToolRegistry::new());
        for i in 0..40 {
            registry.register_action(ToolMeta {
                name: format!("maya_tool_{i}"),
                dcc: "maya".into(),
                enabled: true,
                ..Default::default()
            });
        }
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(Arc::clone(&registry), dispatcher, Arc::clone(&catalog))
            .with_tool_cache_enabled(true)
            .build();

        let first = assemble_full_tool_list_arc(&state, true, None);
        let second = assemble_full_tool_list_arc(&state, true, None);
        assert!(
            Arc::ptr_eq(&first, &second),
            "subsequent tools/list calls must reuse cached Arc<[McpTool]>"
        );
        let (page0, cursor) = slice_tools_slice(&first, None);
        assert_eq!(page0.len(), TOOLS_LIST_PAGE_SIZE);
        assert!(cursor.is_some());
        let (page1, _) = slice_tools_slice(&second, cursor.as_deref());
        assert!(!page1.is_empty());

        // Direct ToolRegistry mutation (bypassing ServerState::bump_registry_generation)
        // must invalidate the cache via ToolRegistry::generation().
        registry.register_action(ToolMeta {
            name: "blender_extrude".into(),
            dcc: "blender".into(),
            enabled: true,
            ..Default::default()
        });
        let after_reg = assemble_full_tool_list_arc(&state, true, None);
        assert!(!Arc::ptr_eq(&first, &after_reg));
        assert!(after_reg.iter().any(|t| t.name == "blender_extrude"));

        // Direct SkillCatalog mutation must also invalidate via SkillCatalog::generation().
        catalog.add_skill(SkillMetadata {
            name: "houdini-cache-skill".into(),
            dcc: "houdini".into(),
            description: "cache test".into(),
            ..Default::default()
        });
        let after_cat = assemble_full_tool_list_arc(&state, true, None);
        assert!(!Arc::ptr_eq(&after_reg, &after_cat));
        assert!(
            after_cat
                .iter()
                .any(|t| t.name.contains("houdini-cache-skill"))
        );

        // Stateful session snapshot caches across calls too.
        let sid = state.sessions.create();
        let sess_a = assemble_full_tool_list_arc(&state, true, Some(&sid));
        let sess_b = assemble_full_tool_list_arc(&state, true, Some(&sid));
        assert!(Arc::ptr_eq(&sess_a, &sess_b));

        // Disabling cache bypasses reuse.
        let mut uncached_state = state;
        uncached_state.enable_tool_cache = false;
        let u1 = assemble_full_tool_list_arc(&uncached_state, true, None);
        let u2 = assemble_full_tool_list_arc(&uncached_state, true, None);
        assert!(!Arc::ptr_eq(&u1, &u2));
    }

    #[test]
    fn dynamic_tool_invalidation_bumps_epoch_and_rebuilds_stateful_cache() {
        use crate::dynamic_tools::ToolSpec;
        use dcc_mcp_actions::{ToolDispatcher, ToolRegistry};
        use dcc_mcp_skills::SkillCatalog;

        let registry = Arc::new(ToolRegistry::new());
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(registry, dispatcher, catalog)
            .with_tool_cache_enabled(true)
            .build();
        let sid = state.sessions.create();

        let first = assemble_full_tool_list_arc(&state, true, Some(&sid));
        let epoch_before = state.sessions.tool_list_epoch(&sid);

        // A dynamic-tool registration invalidates the cache and bumps the
        // epoch; the next assembly must include the new tool.
        let spec = ToolSpec {
            name: "session__dynamic_probe".to_string(),
            description: "Session-scoped dynamic tool".to_string(),
            code: "return {'ok': True}".to_string(),
            language: "python".to_string(),
            parameters: None,
            dcc: None,
            timeout_sec: 30,
            read_only_hint: true,
            destructive_hint: false,
            ttl_secs: None,
        };
        let (registered_name, _ttl) = state
            .sessions
            .with_dynamic_tools_mut(&sid, |tools| tools.register(spec))
            .expect("session exists")
            .expect("dynamic tool registration succeeds");
        assert_eq!(state.sessions.tool_list_epoch(&sid), epoch_before + 1);
        assert!(state.sessions.get_tool_list_snapshot_ext(&sid).is_none());

        let second = assemble_full_tool_list_arc(&state, true, Some(&sid));
        assert!(
            second.iter().any(|t| t.name == registered_name),
            "rebuilt cache must include the dynamically registered tool"
        );
        assert!(!Arc::ptr_eq(&first, &second));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tools_list_concurrent_pagination_under_mutations_stress() {
        use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
        use dcc_mcp_skills::SkillCatalog;

        let registry = Arc::new(ToolRegistry::new());
        for i in 0..50 {
            registry.register_action(ToolMeta {
                name: format!("base_tool_{i}"),
                dcc: "maya".into(),
                enabled: true,
                ..Default::default()
            });
        }
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(Arc::clone(&registry), dispatcher, catalog)
            .with_tool_cache_enabled(true)
            .build();

        let mut handles = Vec::new();
        for _ in 0..4 {
            let st = state.clone();
            handles.push(tokio::spawn(async move {
                for _ in 0..60 {
                    let full = assemble_full_tool_list_arc(&st, true, None);
                    let mut cursor = None;
                    let mut total = 0usize;
                    loop {
                        let (page, next) = slice_tools_slice(&full, cursor.as_deref());
                        total += page.len();
                        if next.is_none() {
                            break;
                        }
                        cursor = next;
                    }
                    assert_eq!(total, full.len());
                    tokio::task::yield_now().await;
                }
            }));
        }

        let reg_writer = Arc::clone(&registry);
        let writer = tokio::spawn(async move {
            for i in 0..30 {
                reg_writer.register_action(ToolMeta {
                    name: format!("dyn_tool_{i}"),
                    dcc: "houdini".into(),
                    enabled: true,
                    ..Default::default()
                });
                tokio::task::yield_now().await;
            }
        });

        writer.await.unwrap();
        for h in handles {
            h.await.unwrap();
        }
        let final_list = assemble_full_tool_list_arc(&state, true, None);
        assert!(final_list.iter().any(|t| t.name == "dyn_tool_29"));
    }

    #[test]
    fn stateful_session_snapshot_invalidates_on_with_dynamic_tools_mut() {
        use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
        use dcc_mcp_skills::SkillCatalog;

        use crate::dynamic_tools::{DYNAMIC_TOOL_PREFIX, ToolSpec};

        let registry = Arc::new(ToolRegistry::new());
        registry.register_action(ToolMeta {
            name: "maya_ping".into(),
            dcc: "maya".into(),
            enabled: true,
            ..Default::default()
        });
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(registry, dispatcher, catalog)
            .with_tool_cache_enabled(true)
            .build();

        let sid = state.sessions.create();
        let initial = assemble_full_tool_list_arc(&state, true, Some(&sid));
        let cached = assemble_full_tool_list_arc(&state, true, Some(&sid));
        assert!(Arc::ptr_eq(&initial, &cached));

        let spec = ToolSpec {
            name: "session_probe".to_string(),
            description: "Session-scoped dynamic tool".to_string(),
            code: "return {'ok': True}".to_string(),
            language: "python".to_string(),
            parameters: None,
            dcc: None,
            timeout_sec: 30,
            read_only_hint: true,
            destructive_hint: false,
            ttl_secs: None,
        };
        let (registered_name, _ttl) = state
            .sessions
            .with_dynamic_tools_mut(&sid, |dyn_tools| dyn_tools.register(spec))
            .expect("session exists")
            .expect("dynamic tool registration succeeds");
        assert!(registered_name.starts_with(DYNAMIC_TOOL_PREFIX));

        let after_reg = assemble_full_tool_list_arc(&state, true, Some(&sid));
        assert!(!Arc::ptr_eq(&initial, &after_reg));
        assert_eq!(after_reg.len(), initial.len() + 1);
        assert!(
            after_reg.iter().any(|t| t.name == registered_name),
            "newly registered dynamic tool must appear immediately in stateful tools/list"
        );

        let removed = state
            .sessions
            .with_dynamic_tools_mut(&sid, |dyn_tools| dyn_tools.deregister(&registered_name))
            .expect("session exists");
        assert!(removed, "dynamic tool should deregister cleanly");

        let after_dereg = assemble_full_tool_list_arc(&state, true, Some(&sid));
        assert_eq!(after_dereg.len(), initial.len());
        assert!(
            !after_dereg.iter().any(|t| t.name == registered_name),
            "deregistered dynamic tool must disappear immediately from stateful tools/list"
        );
    }

    #[test]
    fn store_cached_tool_list_ignores_stale_generation_overwrite() {
        use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
        use dcc_mcp_skills::SkillCatalog;

        let registry = Arc::new(ToolRegistry::new());
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(Arc::clone(&registry), dispatcher, catalog)
            .with_tool_cache_enabled(true)
            .build();

        let stale_key = current_tool_list_key(&state, true);
        registry.register_action(ToolMeta {
            name: "houdini_fresh".into(),
            dcc: "houdini".into(),
            enabled: true,
            ..Default::default()
        });
        let fresh = assemble_full_tool_list_arc(&state, true, None);
        assert!(fresh.iter().any(|t| t.name == "houdini_fresh"));

        let stale_slice: Arc<[McpTool]> = Arc::from(Vec::new());
        let _ = store_cached_tool_list(&state.tool_list_cache, &state, stale_key, stale_slice);

        let after = assemble_full_tool_list_arc(&state, true, None);
        assert!(
            Arc::ptr_eq(&fresh, &after),
            "stale concurrent builder must not overwrite newer cached snapshot"
        );
    }
    #[test]
    fn host_dcc_type_selects_same_name_variant_in_tools_list() {
        use dcc_mcp_actions::ToolDispatcher;
        use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
        use dcc_mcp_skills::SkillCatalog;
        use std::sync::Arc;
        let registry = Arc::new(ToolRegistry::new());
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            description: "Maya variant".into(),
            dcc: "maya".into(),
            enabled: true,
            ..Default::default()
        });
        // Blender registers last, so the global name map keeps its entry.
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            description: "Blender variant".into(),
            dcc: "blender".into(),
            enabled: true,
            ..Default::default()
        });
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));

        let global = ServerState::builder(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
            Arc::clone(&catalog),
        )
        .build();
        let global_desc = assemble_full_tool_list(&global, false, None)
            .into_iter()
            .find(|t| t.name == "shared_op")
            .expect("shared_op listed")
            .description;
        assert_eq!(global_desc, "Blender variant");

        let maya = ServerState::builder(registry, dispatcher, catalog)
            .with_host_dcc_type("maya")
            .build();
        let maya_desc = assemble_full_tool_list(&maya, false, None)
            .into_iter()
            .find(|t| t.name == "shared_op")
            .expect("shared_op listed")
            .description;
        assert_eq!(maya_desc, "Maya variant");
    }

    /// States derived from one builder share the tool-list cache Arcs. The
    /// host DCC must be part of every cache key so alternating reads on two
    /// host scopes cannot serve another host's same-name definition.
    #[test]
    fn tool_list_cache_is_isolated_by_host_dcc_type() {
        use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
        use dcc_mcp_skills::SkillCatalog;

        let registry = Arc::new(ToolRegistry::new());
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            description: "Maya variant".into(),
            dcc: "maya".into(),
            enabled: true,
            ..Default::default()
        });
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            description: "Blender variant".into(),
            dcc: "blender".into(),
            enabled: true,
            ..Default::default()
        });
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let base = ServerState::builder(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
            Arc::clone(&catalog),
        )
        .with_tool_cache_enabled(true)
        .build();

        // Clone the same base state and only change the host scope. The clones
        // share tool_list_cache and (below) the session manager.
        let mut maya = base.clone();
        maya.host_dcc_type = Some("maya".into());
        let mut blender = base.clone();
        blender.host_dcc_type = Some("blender".into());

        let desc_of = |state: &ServerState| {
            assemble_full_tool_list_arc(state, false, None)
                .iter()
                .find(|t| t.name == "shared_op")
                .expect("shared_op listed")
                .description
                .clone()
        };
        // Alternating reads must never return another host's cached definition.
        for _ in 0..3 {
            assert_eq!(desc_of(&maya), "Maya variant");
            assert_eq!(desc_of(&blender), "Blender variant");
        }

        // The per-session snapshot must also be isolated by host scope even
        // when both states share one SessionManager and session id.
        let sid = maya.sessions.create();
        let session_desc = |state: &ServerState| {
            assemble_full_tool_list_arc(state, false, Some(&sid))
                .iter()
                .find(|t| t.name == "shared_op")
                .expect("shared_op listed")
                .description
                .clone()
        };
        for _ in 0..3 {
            assert_eq!(session_desc(&maya), "Maya variant");
            assert_eq!(session_desc(&blender), "Blender variant");
        }
    }
}
