//! Source-schema resolution in the same precedence order as stateless dispatch.

use std::collections::HashSet;

use dcc_mcp_jsonrpc::McpTool;

use crate::handlers::build_core_tools;
use crate::mcp_tool_catalog::{SchemaProjection, action_meta_to_mcp_tool, build_lazy_action_tools};
use crate::server_state::ServerState;

use super::helpers::{handle_stub_tool, resolve_action_name};

/// A stateless call has no session dynamic tools. Core/lazy tools and stubs
/// still take precedence over registry exact names and encoded/bare aliases.
pub(crate) fn stateless_wire_tool(
    state: &ServerState,
    name: &str,
    scope: Option<&str>,
) -> Option<(McpTool, SchemaProjection)> {
    if let Some(tool) = build_core_tools().iter().find(|tool| tool.name == name) {
        return Some((tool.clone(), SchemaProjection::Full));
    }
    if state.features.lazy_actions
        && let Some(tool) = build_lazy_action_tools()
            .into_iter()
            .find(|tool| tool.name == name)
    {
        return Some((tool, SchemaProjection::Full));
    }
    if handle_stub_tool(state, name).is_some() {
        return None;
    }
    let resolved = resolve_action_name(state, name);
    // Resolve with the same effective scope dispatch uses: the caller-selected
    // host, then the configured host default. A global lookup can keep a
    // foreign host's same-name entry and validate against the wrong schema.
    let meta = state.registry.get_action(&resolved, scope)?;
    if !meta.enabled {
        return None;
    }
    let mut tool = action_meta_to_mcp_tool(
        &meta,
        true,
        &HashSet::new(),
        state.declared_capabilities.as_ref(),
        SchemaProjection::Full,
    );
    // Wire aliases change the exposed name, never the winner's safety,
    // output-schema, description, or vendor-metadata contract.
    tool.name = name.to_string();
    Some((tool, SchemaProjection::ToolsListCompatible))
}

pub(crate) fn warn_invalid_parameter_schema(name: &str, reason: &'static str) {
    let safe_name = if dcc_mcp_naming::validate_tool_name(name).is_ok() {
        name
    } else {
        "<invalid-tool-name>"
    };
    tracing::warn!(
        tool_name = safe_name,
        reason,
        "invalid modern parameter header definition"
    );
}

#[cfg(all(test, feature = "mcp-2026-07-28"))]
mod tests {
    use std::sync::Arc;

    use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
    use dcc_mcp_jsonrpc::scan_mcp_param_headers;
    use dcc_mcp_skills::SkillCatalog;
    use serde_json::json;

    use super::*;

    /// A caller-selected scope must drive the same definition preflight uses
    /// for header validation as dispatch uses for execution. With different
    /// parameter schemas per host, falling back to the server default would
    /// reject an otherwise valid explicitly scoped call.
    #[test]
    fn stateless_wire_tool_uses_explicit_scope() {
        let registry = Arc::new(ToolRegistry::new());
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            description: "Maya variant".into(),
            dcc: "maya".into(),
            input_schema: json!({"type": "object", "properties": {
                "maya_only": {"type": "string", "x-mcp-header": "MayaOnly"}
            }}),
            enabled: true,
            ..Default::default()
        });
        // Blender registers last so the global name map keeps this entry.
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            description: "Blender variant".into(),
            dcc: "blender".into(),
            input_schema: json!({"type": "object", "properties": {
                "blender_only": {"type": "integer", "x-mcp-header": "BlenderOnly"}
            }}),
            enabled: true,
            ..Default::default()
        });
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        // Server default is Blender; the caller explicitly selects Maya.
        let state = ServerState::builder(registry, dispatcher, catalog)
            .with_host_dcc_type("blender")
            .build();

        let (maya, _) = stateless_wire_tool(&state, "shared_op", Some("maya"))
            .expect("explicitly scoped tool resolves");
        assert_eq!(maya.description, "Maya variant");
        let declarations = scan_mcp_param_headers(&maya.input_schema).expect("valid schema");
        assert_eq!(declarations[0].header_name, "MayaOnly");

        let (default, _) = stateless_wire_tool(&state, "shared_op", state.host_dcc_type.as_deref())
            .expect("default scoped tool resolves");
        assert_eq!(default.description, "Blender variant");
    }
}
