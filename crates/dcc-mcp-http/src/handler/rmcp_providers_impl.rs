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
