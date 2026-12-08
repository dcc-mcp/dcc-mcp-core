//! MCP tool descriptors: registry actions, lazy-action meta-tools, and progressive stubs.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
use dcc_mcp_gateway_core::capability_naming::{
    decode_skill_tool_name, extract_bare_tool_name, skill_tool_name,
};
use dcc_mcp_jsonrpc::{McpTool, McpToolAnnotations};
use dcc_mcp_models::SkillScope;
use dcc_mcp_skills::SkillSummary;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaProjection {
    Full,
    ToolsListCompatible,
}

#[must_use]
pub fn build_lazy_action_tools() -> Vec<McpTool> {
    vec![
        McpTool {
            name: "list_actions".to_string(),
            description: "Returns every enabled action as a compact {id, summary, tags} record with no JSON schemas attached.\n\n\
                          When to use: The entry point of the lazy-actions fast-path (lazy_actions=true). Use it to enumerate candidates cheaply when the full tools/list would blow the token budget.\n\n\
                          How to use:\n\
                          - Filter with dcc and/or skill to narrow the list before fetching schemas.\n\
                          - Follow up with describe_action(id=...) for one action, then call_action(id=..., args=...) to invoke."
                .to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "dcc": {
                        "type": "string",
                        "description": "DCC filter (e.g. maya, blender)."
                    },
                    "skill": {
                        "type": "string",
                        "description": "Skill-name filter to limit results to one skill."
                    }
                }
            }),
            output_schema: None,
            annotations: Some(McpToolAnnotations {
                title: Some("List Actions".to_string()),
                read_only_hint: Some(true),
                destructive_hint: Some(false),
                idempotent_hint: Some(true),
                open_world_hint: Some(false),
                deferred_hint: Some(false),
            }),
            meta: None,
        },
        McpTool {
            name: "describe_action".to_string(),
            description: "Returns the full JSON input schema and metadata for a single action, identical to what tools/list would surface for it.\n\n\
                          When to use: Step 2 of the lazy-actions flow — after list_actions has narrowed the candidate, fetch the schema for exactly one action before calling it.\n\n\
                          How to use:\n\
                          - Pass id exactly as reported by list_actions; unknown ids return an error.\n\
                          - Follow up with call_action(id=..., args=...) using the returned schema."
                .to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "Action id as reported by list_actions."
                    }
                },
                "required": ["id"]
            }),
            output_schema: None,
            annotations: Some(McpToolAnnotations {
                title: Some("Describe Action".to_string()),
                read_only_hint: Some(true),
                destructive_hint: Some(false),
                idempotent_hint: Some(true),
                open_world_hint: Some(false),
                deferred_hint: Some(false),
            }),
            meta: None,
        },
        McpTool {
            name: "call_action".to_string(),
            description: "Generic dispatcher that invokes any action by id with the given arguments, using the same code path as a native tools/call.\n\n\
                          When to use: Step 3 of the lazy-actions flow, or whenever you want to avoid inflating tools/list with every action. Semantically identical to calling the action's native tool name directly.\n\n\
                          How to use:\n\
                          - Make sure args matches the schema from describe_action; invalid args are rejected.\n\
                          - Side effects are those of the underlying action — check its ToolAnnotations first."
                .to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                            "description": "Action id (e.g. create_sphere or maya_geometry__create_sphere)."
                    },
                    "args": {
                        "type": "object",
                        "description": "Arguments matching the action's input_schema."
                    }
                },
                "required": ["id"]
            }),
            output_schema: None,
            annotations: Some(McpToolAnnotations {
                title: Some("Call Action".to_string()),
                read_only_hint: Some(false),
                destructive_hint: Some(false),
                idempotent_hint: Some(false),
                open_world_hint: Some(true),
                deferred_hint: Some(false),
            }),
            meta: None,
        },
    ]
}

#[must_use]
pub fn action_meta_to_mcp_tool(
    meta: &ToolMeta,
    include_output_schema: bool,
    bare_eligible: &HashSet<(String, String)>,
    declared_capabilities: &[String],
    schema_projection: SchemaProjection,
) -> McpTool {
    let schema_is_incomplete = meta.input_schema.is_null();
    let input_schema = if schema_is_incomplete {
        json!({"type": "object"})
    } else if schema_projection == SchemaProjection::ToolsListCompatible {
        simplify_mcp_input_schema(&meta.input_schema)
    } else {
        meta.input_schema.clone()
    };

    let output_schema = if include_output_schema && !meta.output_schema.is_null() {
        Some(meta.output_schema.clone())
    } else {
        None
    };

    let mcp_name = meta
        .skill_name
        .as_deref()
        .map(|sn| {
            let key = (sn.to_string(), meta.name.clone());
            if bare_eligible.contains(&key) {
                extract_bare_tool_name(sn, &meta.name).to_string()
            } else {
                skill_tool_name(sn, &meta.name).unwrap_or_else(|| meta.name.clone())
            }
        })
        .unwrap_or_else(|| meta.name.clone());

    let declared = &meta.annotations;
    let annotations = if declared.is_spec_empty() {
        None
    } else {
        Some(McpToolAnnotations {
            title: declared.title.clone(),
            read_only_hint: declared.read_only_hint,
            destructive_hint: declared.destructive_hint,
            idempotent_hint: declared.idempotent_hint,
            open_world_hint: declared.open_world_hint,
            deferred_hint: None,
        })
    };

    McpTool {
        name: mcp_name,
        description: meta.description.clone(),
        input_schema,
        output_schema,
        annotations,
        meta: build_tool_meta(meta, declared_capabilities, schema_is_incomplete),
    }
}

/// Return a client-compatible projection of a tool input schema for MCP
/// ``tools/list``.
///
/// The registry keeps the original JSON Schema for server-side validation.
/// This projection strips JSON Schema composition/conditional keywords that
/// several MCP clients reject during tool registration, while preserving the
/// basic object/property/required shape that helps agents form calls.
/// Maximum JSON Schema recursion depth accepted by [`simplify_mcp_input_schema`].
///
/// Deeper subtrees (for example crafted PyO3 dicts or recursive `anyOf` chains)
/// are truncated safely to prevent stack overflow (`R2-Rob-36d`).
const MAX_SCHEMA_SIMPLIFY_DEPTH: usize = 64;

#[must_use]
pub fn simplify_mcp_input_schema(schema: &Value) -> Value {
    let simplified = simplify_schema_value(schema, true, 0);
    let Some(obj) = simplified.as_object() else {
        return json!({"type": "object", "properties": {}});
    };

    let mut out = obj.clone();
    match out.get("type").and_then(Value::as_str) {
        Some("object") => {}
        _ => {
            out.insert("type".to_string(), Value::String("object".to_string()));
        }
    }
    out.entry("properties".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    Value::Object(out)
}

fn simplify_schema_value(schema: &Value, root: bool, depth: usize) -> Value {
    if depth >= MAX_SCHEMA_SIMPLIFY_DEPTH {
        tracing::warn!(
            depth,
            max_depth = MAX_SCHEMA_SIMPLIFY_DEPTH,
            "simplify_schema_value reached maximum recursion depth; truncating subtree"
        );
        return match schema {
            Value::Object(_) => Value::Object(Map::new()),
            Value::Array(_) => Value::Array(Vec::new()),
            _ => schema.clone(),
        };
    }

    match schema {
        Value::Object(original) => {
            if let Some(nullable) = simplify_nullable_union(original) {
                return simplify_schema_value(&nullable, root, depth + 1);
            }

            let mut out = Map::new();
            for (key, value) in original {
                if is_complex_schema_keyword(key) {
                    continue;
                }
                if root && key == "enum" {
                    continue;
                }
                if key == "type"
                    && let Some(types) = value.as_array()
                {
                    let non_null: Vec<&Value> = types
                        .iter()
                        .filter(|item| item.as_str() != Some("null"))
                        .collect();
                    if non_null.len() == 1 {
                        out.insert(key.clone(), non_null[0].clone());
                    }
                    continue;
                }
                out.insert(key.clone(), simplify_schema_value(value, false, depth + 1));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| simplify_schema_value(item, false, depth + 1))
                .collect(),
        ),
        _ => schema.clone(),
    }
}

fn simplify_nullable_union(schema: &Map<String, Value>) -> Option<Value> {
    let alternatives = schema
        .get("anyOf")
        .or_else(|| schema.get("oneOf"))
        .and_then(Value::as_array)?;
    let non_null: Vec<&Value> = alternatives
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) != Some("null"))
        .collect();
    if non_null.len() == 1 && non_null.len() + 1 == alternatives.len() {
        let mut merged = schema.clone();
        merged.remove("anyOf");
        merged.remove("oneOf");
        if let Some(alt) = non_null[0].as_object() {
            for (key, value) in alt {
                merged.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        return Some(Value::Object(merged));
    }
    None
}

fn is_complex_schema_keyword(key: &str) -> bool {
    matches!(
        key,
        "anyOf"
            | "oneOf"
            | "allOf"
            | "not"
            | "if"
            | "then"
            | "else"
            | "dependentSchemas"
            | "dependentRequired"
    )
}

#[must_use]
pub fn build_tool_meta(
    meta: &ToolMeta,
    declared_capabilities: &[String],
    schema_is_incomplete: bool,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let deferred = meta
        .annotations
        .deferred_hint
        .unwrap_or_else(|| meta.execution.is_deferred());

    let has_timeout = meta.timeout_hint_secs.is_some();
    let has_job_strategy = !matches!(meta.job_strategy, dcc_mcp_models::JobStrategy::Monolithic);
    let missing = missing_capabilities(&meta.required_capabilities, declared_capabilities);
    let has_required_caps = !meta.required_capabilities.is_empty();
    let has_search_aliases = !meta.search_aliases.is_empty();
    // DCC scope is always emitted so clients can tell a tool bound to one host
    // from a tool available on every host. Discovery and execution must agree
    // on the same scoped action when several hosts register the same name.
    let dcc_scope = meta.dcc.trim();
    if !has_timeout
        && !deferred
        && !has_required_caps
        && !schema_is_incomplete
        && !has_search_aliases
        && !has_job_strategy
        && dcc_scope.is_empty()
    {
        return None;
    }

    let mut dcc_meta = serde_json::Map::new();
    if !dcc_scope.is_empty() {
        dcc_meta.insert("scope".to_string(), serde_json::json!(dcc_scope));
    }
    if let Some(t) = meta.timeout_hint_secs {
        dcc_meta.insert("timeoutHintSecs".to_string(), serde_json::json!(t));
    }
    if has_job_strategy {
        dcc_meta.insert(
            "jobStrategy".to_string(),
            serde_json::json!(meta.job_strategy.as_str()),
        );
    }
    if deferred {
        dcc_meta.insert("deferred_hint".to_string(), serde_json::json!(true));
    }
    if has_required_caps {
        dcc_meta.insert(
            "required_capabilities".to_string(),
            serde_json::json!(meta.required_capabilities),
        );
        if !missing.is_empty() {
            dcc_meta.insert(
                "missing_capabilities".to_string(),
                serde_json::json!(missing),
            );
        }
    }
    if has_search_aliases {
        dcc_meta.insert(
            "searchAliases".to_string(),
            serde_json::json!(meta.search_aliases),
        );
    }
    if schema_is_incomplete {
        dcc_meta.insert("incompleteSchema".to_string(), serde_json::json!(true));
        dcc_meta.insert(
            "schemaHint".to_string(),
            serde_json::json!(
                "Tool author did not declare an input schema; arguments are unvalidated. \
                 Inspect the source script or skill docs before calling."
            ),
        );
    }
    let mut out = serde_json::Map::new();
    out.insert("dcc".to_string(), serde_json::Value::Object(dcc_meta));
    Some(out)
}

pub(crate) fn missing_capabilities(required: &[String], declared: &[String]) -> Vec<String> {
    if required.is_empty() {
        return Vec::new();
    }
    let set: HashSet<&str> = declared.iter().map(String::as_str).collect();
    required
        .iter()
        .filter(|c| !c.is_empty() && !set.contains(c.as_str()))
        .cloned()
        .collect()
}

/// Whether *name* is a progressive-loading stub surfaced in ``tools/list``.
#[must_use]
pub fn is_progressive_tool_stub(name: &str) -> bool {
    name.starts_with("__skill__")
        || name.starts_with("__group__")
        || name.contains("__skill__")
        || name.contains("__group__")
}

#[must_use]
pub fn build_skill_stub(summary: &SkillSummary) -> McpTool {
    let has_explicit_hint =
        !summary.search_hint.is_empty() && summary.search_hint != summary.description;

    let description = if has_explicit_hint {
        const MAX_HINT_LEN: usize = 160;
        let hint = if summary.search_hint.len() > MAX_HINT_LEN {
            format!("{}…", &summary.search_hint[..MAX_HINT_LEN])
        } else {
            summary.search_hint.clone()
        };
        format!(
            "[{}] {} tools • keywords: {} • Call load_skill(\"{}\")",
            summary.dcc, summary.tool_count, hint, summary.name
        )
    } else {
        const PREVIEW_LIMIT: usize = 5;
        let preview = if summary.tool_names.is_empty() {
            String::new()
        } else if summary.tool_names.len() <= PREVIEW_LIMIT {
            format!(" ({})", summary.tool_names.join(", "))
        } else {
            format!(
                " ({}, …+{} more)",
                summary.tool_names[..PREVIEW_LIMIT].join(", "),
                summary.tool_names.len() - PREVIEW_LIMIT
            )
        };

        format!(
            "[{}] {} tools{} • Call load_skill(\"{}\")",
            summary.dcc, summary.tool_count, preview, summary.name
        )
    };

    McpTool {
        name: format!("__skill__{}", summary.name),
        description,
        input_schema: json!({"type": "object", "properties": {}}),
        output_schema: None,
        annotations: None,
        meta: None,
    }
}

pub fn parse_scope_label(s: &str) -> Result<SkillScope, String> {
    match s.to_ascii_lowercase().as_str() {
        "repo" => Ok(SkillScope::Repo),
        "user" => Ok(SkillScope::User),
        "team" => Ok(SkillScope::Team),
        "system" => Ok(SkillScope::System),
        "admin" => Ok(SkillScope::Admin),
        other => Err(format!(
            "Invalid scope {other:?}: expected 'repo' | 'user' | 'team' | 'system' | 'admin'"
        )),
    }
}

/// Look up an action by an id compatible with `list_actions` / bare names.
///
/// When a DCC scope is provided, the scoped variant wins so describe/dispatch
/// resolve the same action that discovery returned for that host.
#[must_use]
pub fn resolve_action_by_id(
    registry: &ToolRegistry,
    id: &str,
    dcc_scope: Option<&str>,
) -> Option<ToolMeta> {
    // A scoped lookup already covers exact host, `any` and untyped entries.
    // It must NOT fall back to the global name map: after a skill is unloaded
    // that slot can hold a different host's surviving same-name tool that is
    // no longer discoverable under this scope.
    if let Some(scope) = dcc_scope {
        if let Some(m) = registry.get_action(id, Some(scope)) {
            return Some(m);
        }
    } else if let Some(m) = registry.get_action(id, None) {
        return Some(m);
    }
    if let Some((skill_part, bare_tool)) = decode_skill_tool_name(id) {
        // The public alias uses hyphens while action names use underscores.
        // Try the canonical internal name first so the scoped lookup can find
        // the host variant; then fall back to scanning the skill bucket while
        // still honoring the requested DCC scope.
        let canonical = format!("{}__{}", skill_part.replace('-', "_"), bare_tool);
        if dcc_scope.is_some()
            && let Some(m) = registry.get_action(&canonical, dcc_scope)
        {
            return Some(m);
        }
        return registry
            .list_actions_by_skill(skill_part)
            .into_iter()
            .find(|m| {
                extract_bare_tool_name(skill_part, &m.name) == bare_tool
                    && dcc_scope.is_none_or(|scope| {
                        // Universal actions are discoverable on every host, so
                        // empty, "any" and the default "python" scope must
                        // stay resolvable under a host scope. A Skill with no
                        // declared DCC gets the default scope, and its tools
                        // must remain usable when the sidecar sets a DCC type.
                        m.dcc.is_empty()
                            || m.dcc.eq_ignore_ascii_case(dcc_mcp_naming::DEFAULT_DCC)
                            || m.dcc.eq_ignore_ascii_case("any")
                            || m.dcc.eq_ignore_ascii_case(scope)
                    })
            });
    }
    None
}

#[must_use]
pub fn build_group_stub(group: &str, tool_names: &[String]) -> McpTool {
    const PREVIEW_LIMIT: usize = 5;
    let preview = if tool_names.len() <= PREVIEW_LIMIT {
        format!(" [{}]", tool_names.join(", "))
    } else {
        format!(
            " [{}, … +{} more]",
            tool_names[..PREVIEW_LIMIT].join(", "),
            tool_names.len() - PREVIEW_LIMIT
        )
    };
    let description = format!(
        "Inactive group '{group}' • {} tools{preview} • Call activate_tool_group(\"{group}\")",
        tool_names.len(),
    );
    McpTool {
        name: format!("__group__{group}"),
        description,
        input_schema: json!({"type": "object", "properties": {}}),
        output_schema: None,
        annotations: None,
        meta: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcc_mcp_models::SkillToolAnnotations;

    #[test]
    fn simplify_mcp_input_schema_removes_composition_but_keeps_shape() {
        let schema = json!({
            "type": "object",
            "oneOf": [
                {"required": ["spec"]},
                {"required": ["skill", "name"]}
            ],
            "properties": {
                "spec": {
                    "description": "Inline spec.",
                    "oneOf": [
                        {"type": "string"},
                        {"type": "object"}
                    ]
                },
                "label": {
                    "anyOf": [
                        {"type": "string"},
                        {"type": "null"}
                    ]
                },
                "count": {
                    "type": ["integer", "null"],
                    "minimum": 1
                }
            },
            "required": ["spec"]
        });

        let simplified = simplify_mcp_input_schema(&schema);
        assert_eq!(simplified["type"], "object");
        assert_eq!(simplified["required"], json!(["spec"]));
        assert!(simplified.get("oneOf").is_none());
        assert!(simplified["properties"]["spec"].get("oneOf").is_none());
        assert_eq!(
            simplified["properties"]["spec"]["description"],
            "Inline spec."
        );
        assert_eq!(simplified["properties"]["label"]["type"], "string");
        assert_eq!(simplified["properties"]["count"]["type"], "integer");
        assert_eq!(simplified["properties"]["count"]["minimum"], 1);
    }

    #[test]
    fn action_meta_to_mcp_tool_projects_schema_by_requested_mode() {
        let mut meta = ToolMeta {
            name: "workflows_run".to_string(),
            description: "Run workflow".to_string(),
            category: "workflow".to_string(),
            dcc: "core".to_string(),
            version: "1.0.0".to_string(),
            input_schema: json!({
                "type": "object",
                "anyOf": [
                    {"required": ["tool_slug"]},
                    {"required": ["calls"]}
                ],
                "properties": {
                    "tool_slug": {"type": "string"},
                    "calls": {"type": "array", "maxItems": 25}
                }
            }),
            annotations: SkillToolAnnotations {
                destructive_hint: Some(true),
                ..Default::default()
            },
            ..Default::default()
        };
        let original = meta.input_schema.clone();

        let described =
            action_meta_to_mcp_tool(&meta, true, &HashSet::new(), &[], SchemaProjection::Full);
        assert_eq!(described.input_schema, original);

        let listed = action_meta_to_mcp_tool(
            &meta,
            false,
            &HashSet::new(),
            &[],
            SchemaProjection::ToolsListCompatible,
        );
        assert_eq!(listed.input_schema["type"], "object");
        assert!(listed.input_schema.get("anyOf").is_none());
        assert_eq!(listed.input_schema["properties"]["calls"]["maxItems"], 25);
        assert_eq!(meta.input_schema, original);

        meta.input_schema = Value::String("not an object".to_string());
        let tool = action_meta_to_mcp_tool(
            &meta,
            false,
            &HashSet::new(),
            &[],
            SchemaProjection::ToolsListCompatible,
        );
        assert_eq!(
            tool.input_schema,
            json!({"type": "object", "properties": {}})
        );
    }

    #[test]
    fn simplify_mcp_input_schema_bounds_deeply_nested_schemas_without_overflow() {
        // 200-level nested properties chain
        let mut nested_props = json!({"type": "string"});
        for _ in 0..200 {
            nested_props = json!({
                "type": "object",
                "properties": {
                    "inner": nested_props
                }
            });
        }
        let simplified = simplify_mcp_input_schema(&nested_props);
        assert_eq!(simplified["type"], "object");

        // Verify truncation happened at MAX_SCHEMA_SIMPLIFY_DEPTH rather than
        // preserving all 200 levels.
        let mut cursor = &simplified;
        let mut depth = 0usize;
        while let Some(next) = cursor.get("properties").and_then(|p| p.get("inner")) {
            cursor = next;
            depth += 1;
        }
        assert!(
            depth <= MAX_SCHEMA_SIMPLIFY_DEPTH,
            "expected truncation at <= {MAX_SCHEMA_SIMPLIFY_DEPTH}, saw depth {depth}"
        );

        // 200-level nested nullable anyOf chain (exercises simplify_nullable_union loop)
        let mut nested_union = json!({"type": "integer"});
        for _ in 0..200 {
            nested_union = json!({
                "anyOf": [
                    nested_union,
                    {"type": "null"}
                ]
            });
        }
        let union_simplified = simplify_mcp_input_schema(&json!({
            "type": "object",
            "properties": {
                "chain": nested_union
            }
        }));
        assert_eq!(union_simplified["type"], "object");
    }
    #[test]
    fn resolve_action_by_id_honors_scope_for_hyphenated_alias() {
        use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
        let registry = ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "shared_scene__inspect".into(),
            description: "Maya inspect".into(),
            dcc: "maya".into(),
            skill_name: Some("shared-scene".into()),
            ..Default::default()
        });
        registry.register_action(ToolMeta {
            name: "shared_scene__inspect".into(),
            description: "Blender inspect".into(),
            dcc: "blender".into(),
            skill_name: Some("shared-scene".into()),
            ..Default::default()
        });

        // Public alias uses a hyphen; the scoped lookup must normalize to the
        // underscore action name and pick the requested host variant.
        let maya = resolve_action_by_id(&registry, "shared-scene__inspect", Some("maya"))
            .expect("maya alias resolves");
        assert_eq!(maya.description, "Maya inspect");

        let blender = resolve_action_by_id(&registry, "shared-scene__inspect", Some("blender"))
            .expect("blender alias resolves");
        assert_eq!(blender.description, "Blender inspect");
    }

    /// A Skill with no declared DCC registers an untyped action. It must stay
    /// resolvable when the sidecar sets a host DCC type, otherwise describe
    /// and tools/call fail for otherwise discoverable untyped tools.
    #[test]
    fn resolve_action_by_id_keeps_untyped_skill_tool_under_host_scope() {
        use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
        let registry = ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "dcc_skills_preflight__list_scene_objects".into(),
            description: "Read objects".into(),
            dcc: "".into(),
            skill_name: Some("dcc-skills-preflight".into()),
            ..Default::default()
        });

        let resolved = resolve_action_by_id(
            &registry,
            "dcc-skills-preflight__list_scene_objects",
            Some("blender"),
        )
        .expect("untyped skill tool resolves under a host scope");
        assert_eq!(resolved.description, "Read objects");
    }
}
