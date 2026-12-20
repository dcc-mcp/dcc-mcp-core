//! Trait abstractions for resource and prompt access in the rmcp handler.
//!
//! These traits break the circular dependency between `dcc-mcp-http` (which owns
//! `ResourceRegistry` / `PromptRegistry`) and `dcc-mcp-http-server` (which
//! implements `ServerHandler`). The HTTP crate implements these traits and
//! passes trait-object pointers into the handler factory.
//!
//! # Gating
//!
//! This entire module is compiled only when the `rmcp-transport` feature is
//! enabled.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use dcc_mcp_jsonrpc::{
    CompletionValues, GetPromptResult, GetSkillResult, ListSkillsResult, McpPrompt, McpResource,
    McpResourceTemplate,
    ReadResourceDirectoryResult, ReadResourceResult,
};
use dcc_mcp_skills::SkillCatalog;
use serde_json::Value;

// ── Error type ──────────────────────────────────────────────────────────────

/// Error variants returned by provider operations.
///
/// This deliberately mirrors the union of `ResourceError` and `PromptError`
/// from `dcc-mcp-http` without requiring a direct dependency on that crate.
#[derive(Debug, Clone)]
pub enum ProviderError {
    /// The requested resource or prompt was not found.
    NotFound(String),
    /// The feature is disabled (e.g. resources turned off in config).
    NotEnabled(String),
    /// A required argument was not provided (prompts only).
    MissingArg(String),
    /// An internal / IO / parse error occurred.
    Internal(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg) => write!(f, "not found: {msg}"),
            Self::NotEnabled(msg) => write!(f, "not enabled: {msg}"),
            Self::MissingArg(msg) => write!(f, "missing required argument: {msg}"),
            Self::Internal(msg) => write!(f, "internal error: {msg}"),
        }
    }
}

impl std::error::Error for ProviderError {}

// ── Provider traits ─────────────────────────────────────────────────────────

/// Provides resource listing and reading for the rmcp handler.
///
/// Implemented by `dcc-mcp-http`'s `ResourceRegistryProvider` which wraps
/// the actual `ResourceRegistry`.
pub trait ResourceProvider: Send + Sync {
    /// List all resources, refreshing skill-declared resources first.
    fn list_resources(&self, catalog: &Arc<SkillCatalog>) -> Vec<McpResource>;

    /// List parameterized RFC 6570 URI templates.
    ///
    /// Defaults to empty so existing custom `ResourceProvider`
    /// implementations remain source-compatible.
    fn list_templates(&self, _catalog: &Arc<SkillCatalog>) -> Vec<McpResourceTemplate> {
        Vec::new()
    }

    /// Read a single resource by URI.
    fn read_resource(
        &self,
        uri: &str,
        catalog: &Arc<SkillCatalog>,
    ) -> Result<ReadResourceResult, ProviderError>;

    /// Complete a resource template variable value.
    ///
    /// Defaults to an empty completion list so existing custom providers
    /// remain source-compatible.
    fn complete_resource_argument(
        &self,
        _uri: &str,
        _argument_name: &str,
        _argument_value: &str,
        _context: Option<&HashMap<String, String>>,
        _catalog: &Arc<SkillCatalog>,
    ) -> Result<CompletionValues, ProviderError> {
        Ok(CompletionValues::empty())
    }
}

/// Provides the MCP Skills extension independently from the generic Resources
/// registry. The extension reads the same discovered catalog as the existing
/// skill-management tools, but does not load skills or register their tools.
pub trait SkillProvider: Send + Sync {
    /// Enumerate publishable skills with complete file manifests.
    fn list_skills(&self, catalog: &Arc<SkillCatalog>) -> ListSkillsResult;

    /// Resolve one skill by its `SKILL.md` resource URI.
    fn get_skill(
        &self,
        uri: &str,
        catalog: &Arc<SkillCatalog>,
    ) -> Result<GetSkillResult, ProviderError>;

    /// Add the skill entry-point resources to `resources/list`.
    fn list_skill_resources(&self, catalog: &Arc<SkillCatalog>) -> Vec<McpResource>;

    /// Read one `skill://` file resource.
    fn read_skill_resource(
        &self,
        uri: &str,
        catalog: &Arc<SkillCatalog>,
    ) -> Result<ReadResourceResult, ProviderError>;

    /// List direct children of one skill directory.
    fn read_skill_directory(
        &self,
        uri: &str,
        catalog: &Arc<SkillCatalog>,
    ) -> Result<ReadResourceDirectoryResult, ProviderError>;
}

/// Provides prompt listing and rendering for the rmcp handler.
///
/// Implemented by `dcc-mcp-http`'s `PromptRegistryProvider` which wraps
/// the actual `PromptRegistry`.
pub trait PromptProvider: Send + Sync {
    /// List all registered prompts.
    fn list_prompts(&self, catalog: &Arc<SkillCatalog>) -> Vec<McpPrompt>;

    /// Optional diagnostics for empty or surprising prompt lists.
    fn prompt_diagnostics(&self, catalog: &Arc<SkillCatalog>) -> Option<Value> {
        let _ = catalog;
        None
    }

    /// Look up and render a prompt by name with the given arguments.
    fn get_prompt(
        &self,
        name: &str,
        args: &HashMap<String, String>,
        catalog: &Arc<SkillCatalog>,
    ) -> Result<GetPromptResult, ProviderError>;

    /// Complete a prompt argument value.
    ///
    /// Defaults to an empty completion list so existing custom providers
    /// remain source-compatible.
    fn complete_prompt_argument(
        &self,
        _name: &str,
        _argument_name: &str,
        _argument_value: &str,
        _context: Option<&HashMap<String, String>>,
        _catalog: &Arc<SkillCatalog>,
    ) -> Result<CompletionValues, ProviderError> {
        Ok(CompletionValues::empty())
    }
}
