//! Tool discovery MCP handlers (search_tools, lazy list_actions).

use serde_json::{Value, json};

use dcc_mcp_jsonrpc::CallToolResult;

use crate::mcp_tool_list_builder::group_stub_name;
use crate::server_state::ServerState;

pub(in crate::rmcp_tool_call_dispatch) fn is_progressive_stub(name: &str) -> bool {
    crate::mcp_tool_catalog::is_progressive_tool_stub(name)
}

pub(in crate::rmcp_tool_call_dispatch) fn schema_property_names(schema: &Value) -> Vec<String> {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|props| props.keys().cloned().collect())
        .unwrap_or_default()
}

fn schema_has_constraints(schema: &Value) -> bool {
    let Some(object) = schema.as_object() else {
        return !schema.is_null();
    };
    object.iter().any(|(key, value)| match key.as_str() {
        "type" => value.as_str() != Some("object"),
        "properties" => value
            .as_object()
            .is_none_or(|properties| !properties.is_empty()),
        "required" => value.as_array().is_none_or(|required| !required.is_empty()),
        "additionalProperties" => value != &Value::Bool(false),
        "title" | "description" | "$schema" => false,
        _ => true,
    })
}

/// Check whether `haystack` matches a natural-language `query`.
///
/// For single-word queries this is a simple substring check (preserving
/// the pre-1667 behaviour).  For multi-word phrases each word (≥2 chars)
/// must appear as a substring somewhere in the haystack, so "create sphere"
/// matches a tool whose name is "create_sphere".
fn matches_phrase(haystack: &str, query: &str, query_words: &[&str]) -> bool {
    if query_words.len() >= 2 {
        query_words.iter().all(|w| haystack.contains(w))
    } else {
        haystack.contains(query)
    }
}

pub(in crate::rmcp_tool_call_dispatch) async fn handle_search_tools(
    state: &ServerState,
    arguments: &Value,
) -> CallToolResult {
    let state = state.clone();
    let arguments = arguments.clone();
    tokio::task::spawn_blocking(move || handle_search_tools_sync(&state, &arguments))
        .await
        .unwrap_or_else(|e| CallToolResult::error(format!("search_tools task failed: {e}")))
}

fn handle_search_tools_sync(state: &ServerState, arguments: &Value) -> CallToolResult {
    let query_raw = arguments
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if query_raw.is_empty() {
        return CallToolResult::error("Missing required parameter: query");
    }
    let query = query_raw.to_lowercase();

    let dcc = arguments.get("dcc").and_then(Value::as_str);
    let include_disabled = arguments
        .get("include_disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_stubs = arguments
        .get("include_stubs")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_unloaded_skills = arguments
        .get("include_unloaded_skills")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let limit = arguments
        .get("limit")
        .and_then(Value::as_u64)
        .map(|n| n.clamp(1, 100) as usize)
        .unwrap_or(25);

    let query_words: Vec<&str> = if query.contains(' ') {
        query.split_whitespace().filter(|w| w.len() >= 2).collect()
    } else {
        Vec::new()
    };
    let loaded_skill_search: std::collections::HashMap<_, _> = state
        .catalog
        .list_skills(Some("loaded"))
        .into_iter()
        .map(|summary| {
            (
                summary.name,
                format!(
                    "{} {} {} {}",
                    summary.description,
                    summary.search_hint,
                    summary.tags.join(" "),
                    summary.tool_names.join(" ")
                )
                .to_lowercase(),
            )
        })
        .collect();

    let actions = if let Some(filter) = dcc {
        let mut by_name = std::collections::HashMap::new();
        for meta in state.registry.list_actions(Some("")) {
            if meta.dcc.is_empty() || meta.dcc.eq_ignore_ascii_case("any") {
                by_name.insert(meta.name.clone(), meta);
            }
        }
        for meta in state.registry.list_actions(Some(filter)) {
            by_name.insert(meta.name.clone(), meta);
        }
        let mut list: Vec<_> = by_name.into_values().collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    } else {
        state.registry.list_actions(None)
    };

    let mut tool_hits: Vec<Value> = Vec::new();
    for meta in actions {
        if !include_disabled && !meta.enabled {
            continue;
        }
        if !include_stubs && is_progressive_stub(&meta.name) {
            continue;
        }
        let schema_props = schema_property_names(&meta.input_schema);
        let has_schema = schema_has_constraints(&meta.input_schema);
        let skill_search = meta
            .skill_name
            .as_ref()
            .and_then(|name| loaded_skill_search.get(name))
            .map(String::as_str)
            .unwrap_or_default();
        let haystack = format!(
            "{} {} {} {} {} {}",
            meta.name,
            meta.description,
            meta.category,
            meta.tags.join(" "),
            schema_props.join(" "),
            skill_search,
        )
        .to_lowercase();
        if !matches_phrase(&haystack, &query, &query_words) {
            continue;
        }
        let mut hit = json!({
            "kind": "tool",
            "name": meta.name,
            "description": meta.description,
            "category": meta.category,
            "group": meta.group,
            "enabled": meta.enabled,
            "has_schema": has_schema,
            "dcc": meta.dcc,
        });
        if let Some(skill) = &meta.skill_name {
            hit["skill_name"] = Value::String(skill.clone());
        }
        let annotations = serde_json::to_value(&meta.annotations).unwrap_or(Value::Null);
        if annotations
            .as_object()
            .is_some_and(|value| !value.is_empty())
        {
            hit["annotations"] = annotations;
        }
        hit["metadata"] = json!({
            "dcc": {
                "affinity": &meta.thread_affinity,
                "execution": &meta.execution,
                "timeoutHintSecs": meta.timeout_hint_secs,
                "jobStrategy": &meta.job_strategy,
                "enforceThreadAffinity": meta.enforce_thread_affinity,
            }
        });
        tool_hits.push(hit);
    }

    if include_stubs {
        for summary in state.catalog.list_skills(Some("unloaded")) {
            if let Some(filter) = dcc
                && !summary.dcc.is_empty()
                && !summary.dcc.eq_ignore_ascii_case("any")
                && !summary.dcc.eq_ignore_ascii_case(filter)
            {
                continue;
            }
            let haystack = format!(
                "{} {} {} {} {}",
                summary.name,
                summary.description,
                summary.search_hint,
                summary.tags.join(" "),
                summary.tool_names.join(" ")
            )
            .to_lowercase();
            if !matches_phrase(&haystack, &query, &query_words) {
                continue;
            }
            tool_hits.push(json!({
                "kind": "tool",
                "name": format!("__skill__{}", summary.name),
                "description": format!(
                    "[stub] unloaded skill `{}` — call load_skill(\"{}\") to expose its {} tool(s)",
                    summary.name, summary.name, summary.tool_count,
                ),
                "category": "stub",
                "group": "",
                "enabled": false,
                "dcc": summary.dcc,
                "skill_name": summary.name,
            }));
        }

        let mut seen_groups: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        for (skill, group, active) in state.catalog.list_groups() {
            if active {
                continue;
            }
            if !seen_groups.insert((skill.clone(), group.clone())) {
                continue;
            }
            let stub_name = group_stub_name(Some(&skill), &group);
            let haystack = format!("{stub_name} {group} {skill}").to_lowercase();
            if !matches_phrase(&haystack, &query, &query_words) {
                continue;
            }
            tool_hits.push(json!({
                "kind": "tool",
                "name": stub_name,
                "description": format!(
                    "[stub] inactive tool group `{group}` in skill `{skill}` — call activate_tool_group(group_name=\"{group}\", skill_name=\"{skill}\") to expose its members",
                ),
                "category": "stub",
                "group": group,
                "enabled": false,
                "dcc": "",
                "skill_name": skill,
            }));
        }
    }

    // Callable tools are ranked ahead of `skill_candidate` rows, and both
    // groups share one page budget: a caller that does not paginate must still
    // see at least one directly-callable tool whenever the query matches any.
    tool_hits.sort_by(|left, right| {
        left.get("name")
            .and_then(Value::as_str)
            .cmp(&right.get("name").and_then(Value::as_str))
    });
    let total_tool_matches = tool_hits.len();

    let mut skill_candidates: Vec<Value> = Vec::new();
    if include_unloaded_skills {
        let candidates = state
            .catalog
            .search_skills(Some(query_raw), &[], dcc, None, None);
        for summary in candidates {
            if summary.loaded {
                continue;
            }
            let detail = state
                .catalog
                .get_skill_info_with_options(&summary.name, false);
            let matching_tools = detail
                .as_ref()
                .map(|d| {
                    d.tools
                        .iter()
                        .filter(|t| {
                            let tool_haystack = format!(
                                "{} {}",
                                t.name.to_lowercase(),
                                t.description.to_lowercase()
                            );
                            matches_phrase(&tool_haystack, &query, &query_words)
                        })
                        .map(|t| t.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let tool_group = detail.as_ref().and_then(|detail| {
                let target = matching_tools.first()?;
                detail
                    .tools
                    .iter()
                    .find(|tool| tool.name == *target && !tool.group.is_empty())
                    .map(|tool| tool.group.clone())
            });
            let mut load_arguments = json!({"skill_name": summary.name});
            if let Some(group) = &tool_group {
                load_arguments["tool_group"] = json!(group);
            }
            skill_candidates.push(json!({
                "kind": "skill_candidate",
                "skill_name": summary.name,
                "description": summary.description,
                "tags": summary.tags,
                "dcc": summary.dcc,
                "scope": summary.scope,
                "tool_count": summary.tool_count,
                "matching_tools": matching_tools,
                "tool_group": tool_group,
                "requires_load_skill": true,
                "load_hint": {
                    "tool": "load_skill",
                    "arguments": load_arguments,
                },
            }));
        }
    }

    skill_candidates.sort_by(|left, right| {
        left.get("skill_name")
            .and_then(Value::as_str)
            .cmp(&right.get("skill_name").and_then(Value::as_str))
    });
    let total_skill_matches = skill_candidates.len();

    // One shared page budget. Callable `tools` claim it first; unloaded
    // `skill_candidate` rows only fill whatever room is left. A tool that
    // overflows the budget is dropped rather than demoted into the candidate
    // list, so the two groups keep their wire identity.
    let tool_kept = tool_hits.len().min(limit);
    tool_hits.truncate(tool_kept);
    skill_candidates.truncate(limit.saturating_sub(tool_kept));

    let returned = tool_hits.len() + skill_candidates.len();
    let total_matches = total_tool_matches + total_skill_matches;
    let result = json!({
        "total": returned,
        "total_matches": total_matches,
        "returned": returned,
        "truncated": returned < total_matches,
        "query": query,
        "tools": tool_hits,
        "skill_candidates": skill_candidates,
    });
    CallToolResult::text(serde_json::to_string(&result).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use dcc_mcp_actions::ToolDispatcher;
    use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
    use dcc_mcp_jsonrpc::ToolContent;
    use dcc_mcp_skills::SkillCatalog;

    fn result_text_json(result: &CallToolResult) -> Value {
        let Some(ToolContent::Text { text }) = result.content.first() else {
            panic!("expected text content, got {result:?}");
        };
        serde_json::from_str(text).expect("handler text should be JSON")
    }

    #[tokio::test]
    async fn search_tools_is_stable_and_reports_truncation() {
        let registry = Arc::new(ToolRegistry::new());
        for name in ["unreal_zeta", "unreal_alpha", "unreal_middle"] {
            registry.register_action(ToolMeta {
                name: name.to_string(),
                description: "Unreal deterministic discovery".to_string(),
                dcc: "unreal".to_string(),
                ..Default::default()
            });
        }
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(registry, dispatcher, catalog).build();
        let arguments = json!({
            "query": "unreal",
            "dcc": "unreal",
            "limit": 2,
            "include_unloaded_skills": false,
        });

        let first = result_text_json(&handle_search_tools(&state, &arguments).await);
        let second = result_text_json(&handle_search_tools(&state, &arguments).await);

        assert_eq!(first["tools"], second["tools"]);
        assert_eq!(
            first["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["unreal_alpha", "unreal_middle"]
        );
        assert_eq!(first["total_matches"], 3);
        assert_eq!(first["returned"], 2);
        assert_eq!(first["truncated"], true);
    }

    #[tokio::test]
    async fn search_tools_filters_unloaded_candidates_before_limit_while_keeping_untyped_loaded_tools()
     {
        use dcc_mcp_models::{SkillMetadata, ToolDeclaration};

        let registry = Arc::new(ToolRegistry::new());
        registry.register_action(ToolMeta {
            name: "shared_asset__publish".to_string(),
            description: "Publish shared asset across hosts".to_string(),
            dcc: String::new(),
            ..Default::default()
        });
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        catalog.add_skill(SkillMetadata {
            name: "blender-render".to_string(),
            description: "Blender Cycles render".to_string(),
            dcc: "blender".to_string(),
            tools: vec![ToolDeclaration {
                name: "render_cycles".to_string(),
                description: "Render with Cycles".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        });
        catalog.add_skill(SkillMetadata {
            name: "maya-render".to_string(),
            description: "Maya Arnold render".to_string(),
            dcc: "maya".to_string(),
            tools: vec![ToolDeclaration {
                name: "render_arnold".to_string(),
                description: "Render with Arnold".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        });

        let state = ServerState::builder(registry, dispatcher, catalog).build();

        // 1. With limit=1 and dcc="maya", blender-render (alphabetically earlier)
        // must be filtered out BEFORE truncation so maya-render is returned.
        let candidate_res = result_text_json(
            &handle_search_tools(
                &state,
                &json!({
                    "query": "render",
                    "dcc": "maya",
                    "limit": 1,
                    "include_unloaded_skills": true,
                }),
            )
            .await,
        );
        let candidates = candidate_res["skill_candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["skill_name"], "maya-render");

        // 2. With dcc="maya", untyped loaded tools (dcc="") must still be returned.
        let tool_res = result_text_json(
            &handle_search_tools(
                &state,
                &json!({
                    "query": "publish",
                    "dcc": "maya",
                    "limit": 5,
                }),
            )
            .await,
        );
        let tools = tool_res["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "shared_asset__publish");
    }

    #[test]
    fn matches_phrase_single_word_substring() {
        assert!(matches_phrase("create_sphere", "sphere", &[]));
        assert!(matches_phrase("create_sphere", "create", &[]));
        assert!(!matches_phrase("create_sphere", "cube", &[]));
    }

    #[test]
    fn matches_phrase_multiword_underscore_tool_name() {
        let words: Vec<&str> = vec!["create", "sphere"];
        // "create sphere" should match a tool whose name is "create_sphere"
        assert!(matches_phrase(
            "create_sphere create a sphere",
            "create sphere",
            &words
        ));
    }

    #[test]
    fn matches_phrase_multiword_rig_framework() {
        let words: Vec<&str> = vec!["rig", "framework"];
        assert!(matches_phrase(
            "detect_rig_frameworks detect rig frameworks",
            "rig framework",
            &words,
        ));
    }

    #[test]
    fn matches_phrase_multiword_no_match() {
        let words: Vec<&str> = vec!["create", "sphere"];
        assert!(!matches_phrase(
            "export_fbx export to fbx",
            "create sphere",
            &words
        ));
    }

    #[test]
    fn matches_phrase_multiword_partial_match_is_not_enough() {
        let words: Vec<&str> = vec!["create", "cube"];
        // "create" matches but "cube" does not
        assert!(!matches_phrase(
            "create_sphere create a sphere",
            "create cube",
            &words
        ));
    }

    #[test]
    fn matches_phrase_query_words_empty_falls_back_to_full_phrase() {
        // When query_words is empty (single-word query or no multi-word
        // processing), the function falls back to full-phrase substring match.
        assert!(matches_phrase("create_sphere sphere", "sphere", &[]));
        assert!(!matches_phrase("create_sphere", "xylophone", &[]));
    }

    #[test]
    fn matches_phrase_short_words_filtered_falls_back_to_full() {
        // When only one word passes the length filter, query_words has
        // fewer than 2 entries so matches_phrase falls back to full-phrase
        // substring. "a sphere" is not a substring of "create_sphere".
        let words: Vec<&str> = vec!["sphere"]; // "a" filtered out
        assert!(!matches_phrase("create_sphere", "a sphere", &words));
    }

    #[test]
    fn matches_phrase_two_short_words_falls_back_to_full() {
        // Both words are < 2 chars → query_words is empty → full-phrase
        // substring check.
        let words: Vec<&str> = Vec::new();
        assert!(matches_phrase("at on", "at on", &words));
        assert!(!matches_phrase("create_sphere", "at on", &words));
    }

    #[test]
    fn schema_constraints_include_non_property_json_schema_keywords() {
        assert!(!schema_has_constraints(&json!({"type": "object"})));
        assert!(!schema_has_constraints(&json!({
            "type": "object",
            "properties": {},
            "required": []
        })));
        for schema in [
            json!({"type": "object", "oneOf": []}),
            json!({"type": "object", "anyOf": []}),
            json!({"type": "object", "allOf": []}),
            json!({"type": "object", "$ref": "#/$defs/input"}),
            json!({"type": "object", "patternProperties": {}}),
            json!({"type": "object", "dependentRequired": {}}),
            json!({"type": "object", "if": {}, "then": {}}),
        ] {
            assert!(schema_has_constraints(&schema), "schema: {schema}");
        }
    }

    #[test]
    fn closed_empty_object_has_no_call_arguments() {
        assert!(!schema_has_constraints(&json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })));
    }

    #[tokio::test]
    async fn search_tools_preserves_dcc_tool_when_same_name_registered_later_for_other_dcc() {
        let registry = Arc::new(ToolRegistry::new());
        registry.register_action(ToolMeta {
            name: "shared_op".to_string(),
            dcc: "maya".to_string(),
            description: "Maya shared op".to_string(),
            ..Default::default()
        });
        registry.register_action(ToolMeta {
            name: "shared_op".to_string(),
            dcc: "blender".to_string(),
            description: "Blender shared op".to_string(),
            ..Default::default()
        });
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(registry, dispatcher, catalog).build();

        let result = handle_search_tools(
            &state,
            &json!({ "query": "shared_op", "dcc": "maya", "limit": 5 }),
        )
        .await;
        let payload = result_text_json(&result);
        let tools = payload["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "shared_op");
        assert_eq!(tools[0]["dcc"], "maya");
        assert_eq!(tools[0]["description"], "Maya shared op");
    }
}
