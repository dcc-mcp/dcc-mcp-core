//! Concrete implementations of the rmcp provider traits for the HTTP layer.
//!
//! These bridge the `ResourceRegistry` and `PromptRegistry` owned by
//! [`crate::handler::AppState`] into the trait-object interface expected by
//! [`dcc_mcp_http_server::rmcp_handler::DccMcpHandler`].

use std::collections::HashMap;
use std::sync::Arc;

use dcc_mcp_http_server::rmcp_providers::{PromptProvider, ProviderError, ResourceProvider};
use dcc_mcp_jsonrpc::{
    CompletionValues, GetPromptResult, McpPrompt, McpResource, McpResourceTemplate,
    ReadResourceResult,
};
use dcc_mcp_skills::SkillCatalog;

use crate::prompts::{PromptError, PromptRegistry};
use crate::resources::{ResourceError, ResourceRegistry};

// ── ResourceProvider ────────────────────────────────────────────────────────

/// Wraps [`ResourceRegistry`] to implement [`ResourceProvider`].
pub struct ResourceRegistryProvider {
    pub registry: ResourceRegistry,
}

impl ResourceProvider for ResourceRegistryProvider {
    fn list_resources(&self, catalog: &Arc<SkillCatalog>) -> Vec<McpResource> {
        self.registry.sync_skill_resources(|visit| {
            catalog.for_each_loaded_metadata(|md| visit(md));
        });
        self.registry.list()
    }

    fn list_templates(&self, catalog: &Arc<SkillCatalog>) -> Vec<McpResourceTemplate> {
        self.registry.sync_skill_resources(|visit| {
            catalog.for_each_loaded_metadata(|md| visit(md));
        });
        self.registry.list_templates()
    }

    fn read_resource(
        &self,
        uri: &str,
        catalog: &Arc<SkillCatalog>,
    ) -> Result<ReadResourceResult, ProviderError> {
        self.registry.sync_skill_resources(|visit| {
            catalog.for_each_loaded_metadata(|md| visit(md));
        });
        self.registry.read(uri).map_err(|e| match e {
            ResourceError::NotFound(m) => ProviderError::NotFound(m),
            ResourceError::NotEnabled(m) => ProviderError::NotEnabled(m),
            ResourceError::Read(m) => ProviderError::Internal(m),
        })
    }

    fn complete_resource_argument(
        &self,
        uri: &str,
        argument_name: &str,
        argument_value: &str,
        _context: Option<&HashMap<String, String>>,
        catalog: &Arc<SkillCatalog>,
    ) -> Result<CompletionValues, ProviderError> {
        self.registry.sync_skill_resources(|visit| {
            catalog.for_each_loaded_metadata(|md| visit(md));
        });
        self.registry
            .complete_argument(uri, argument_name, argument_value)
            .map_err(|e| match e {
                ResourceError::NotFound(m) => ProviderError::NotFound(m),
                ResourceError::NotEnabled(m) => ProviderError::NotEnabled(m),
                ResourceError::Read(m) => ProviderError::Internal(m),
            })
    }
}

// ── PromptProvider ──────────────────────────────────────────────────────────

/// Wraps [`PromptRegistry`] to implement [`PromptProvider`].
pub struct PromptRegistryProvider {
    pub registry: PromptRegistry,
}

impl PromptProvider for PromptRegistryProvider {
    fn list_prompts(&self, catalog: &Arc<SkillCatalog>) -> Vec<McpPrompt> {
        self.registry.list(|visit| {
            catalog.for_each_loaded_metadata(|md| visit(md));
        })
    }

    fn prompt_diagnostics(&self, catalog: &Arc<SkillCatalog>) -> Option<serde_json::Value> {
        serde_json::to_value(self.registry.diagnostics(|visit| {
            catalog.for_each_loaded_metadata(|md| visit(md));
        }))
        .ok()
    }

    fn get_prompt(
        &self,
        name: &str,
        args: &HashMap<String, String>,
        catalog: &Arc<SkillCatalog>,
    ) -> Result<GetPromptResult, ProviderError> {
        self.registry
            .get(name, args, |visit| {
                catalog.for_each_loaded_metadata(|md| visit(md));
            })
            .map_err(|e| match e {
                PromptError::NotFound(m) => ProviderError::NotFound(m),
                PromptError::MissingArg(m) => ProviderError::MissingArg(m),
                PromptError::Load(m) => ProviderError::Internal(m),
            })
    }

    fn complete_prompt_argument(
        &self,
        name: &str,
        argument_name: &str,
        argument_value: &str,
        _context: Option<&HashMap<String, String>>,
        catalog: &Arc<SkillCatalog>,
    ) -> Result<CompletionValues, ProviderError> {
        let prompts = self.registry.list(|visit| {
            catalog.for_each_loaded_metadata(|md| visit(md));
        });
        let Some(prompt) = prompts.into_iter().find(|p| p.name == name) else {
            return Err(ProviderError::NotFound(format!("prompt not found: {name}")));
        };
        if !prompt.arguments.iter().any(|a| a.name == argument_name) {
            return Err(ProviderError::NotFound(format!(
                "prompt '{name}' has no argument '{argument_name}'"
            )));
        }
        let key = argument_name.to_ascii_lowercase();
        let candidates: Vec<String> = match key.as_str() {
            "skill" | "skill_name" | "skills" => catalog
                .list_skills(None)
                .into_iter()
                .map(|s| s.name)
                .collect(),
            "tool" | "tool_name" | "action" | "action_name" => catalog
                .registry()
                .list_actions(None)
                .into_iter()
                .map(|a| a.name)
                .collect(),
            _ => Vec::new(),
        };
        Ok(CompletionValues::from_candidates(
            candidates,
            argument_value,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
    use dcc_mcp_models::SkillMetadata;

    fn make_catalog() -> Arc<SkillCatalog> {
        let registry = Arc::new(ToolRegistry::new());
        registry.register_action(ToolMeta {
            name: "maya__create_sphere".into(),
            description: "Create a sphere".into(),
            ..Default::default()
        });
        registry.register_action(ToolMeta {
            name: "blender__add_cube".into(),
            description: "Add a cube".into(),
            ..Default::default()
        });
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        Arc::new(SkillCatalog::new_with_dispatcher(registry, dispatcher))
    }

    #[test]
    fn prompt_registry_provider_completes_skill_and_tool_arguments() {
        let tmp = tempfile::tempdir().unwrap();
        let prompts_dir = tmp.path().join("prompts");
        std::fs::create_dir_all(&prompts_dir).unwrap();
        std::fs::write(
            prompts_dir.join("review.yaml"),
            r#"
prompts:
  - name: inspect_target
    description: Inspect a skill or tool
    arguments:
      - name: skill
        required: true
      - name: tool
        required: false
      - name: note
        required: false
    template: "Inspect {{skill}} / {{tool}} ({{note}})"
"#,
        )
        .unwrap();

        let catalog = make_catalog();
        let md = SkillMetadata {
            name: "maya-rigging".into(),
            skill_path: tmp.path().to_string_lossy().into_owned(),
            prompts_file: Some("prompts/review.yaml".into()),
            ..Default::default()
        };
        let other_md = SkillMetadata {
            name: "blender-lighting".into(),
            skill_path: tmp.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        catalog.load_skill_object(md).unwrap();
        catalog.load_skill_object(other_md).unwrap();

        let provider = PromptRegistryProvider {
            registry: PromptRegistry::new(true),
        };

        let skill_vals = provider
            .complete_prompt_argument("inspect_target", "skill", "ma", None, &catalog)
            .unwrap();
        assert_eq!(skill_vals.values, vec!["maya-rigging"]);
        assert_eq!(skill_vals.total, Some(1));
        assert_eq!(skill_vals.has_more, Some(false));

        let tool_vals = provider
            .complete_prompt_argument("inspect_target", "tool", "maya", None, &catalog)
            .unwrap();
        assert_eq!(tool_vals.values, vec!["maya__create_sphere"]);

        let note_vals = provider
            .complete_prompt_argument("inspect_target", "note", "hi", None, &catalog)
            .unwrap();
        assert!(note_vals.values.is_empty());
        assert_eq!(note_vals.total, Some(0));

        assert!(matches!(
            provider.complete_prompt_argument("missing.prompt", "skill", "", None, &catalog),
            Err(ProviderError::NotFound(_))
        ));
        assert!(matches!(
            provider.complete_prompt_argument("inspect_target", "unknown_arg", "", None, &catalog),
            Err(ProviderError::NotFound(_))
        ));
    }

    #[test]
    fn resource_registry_provider_completes_registered_output_and_rejects_unknown_uri() {
        let catalog = make_catalog();
        let resources = ResourceRegistry::new(true, false);
        resources.register_output_buffer(crate::output::OutputBuffer::new("maya-live-1"));
        resources.register_output_buffer(crate::output::OutputBuffer::new("blender-live-2"));
        let provider = ResourceRegistryProvider {
            registry: resources,
        };

        let values = provider
            .complete_resource_argument(
                "output://instance/{instance_id}",
                "instance_id",
                "ma",
                None,
                &catalog,
            )
            .unwrap();
        assert_eq!(values.values, vec!["maya-live-1"]);
        assert_eq!(values.total, Some(1));
        assert_eq!(values.has_more, Some(false));

        assert!(matches!(
            provider.complete_resource_argument(
                "skill://nonexistent/SKILL.md",
                "uri",
                "",
                None,
                &catalog
            ),
            Err(ProviderError::NotFound(_))
        ));
    }
}
