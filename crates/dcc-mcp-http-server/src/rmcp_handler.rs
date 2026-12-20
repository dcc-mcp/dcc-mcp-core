//! rmcp [`ServerHandler`] adapter that bridges to our existing [`ServerState`].
//!
//! This module implements rmcp's `ServerHandler` trait by delegating each MCP
//! method to the appropriate existing subsystem (ToolRegistry, ToolDispatcher,
//! SkillCatalog, ResourceProvider, PromptProvider). It is the core adapter
//! enabling rmcp's transport to drive our DCC business logic without modifying
//! the business logic itself.
//!
//! # Gating
//!
//! This entire module is compiled only when the `rmcp-transport` feature is
//! enabled.

#![allow(deprecated)]

use std::borrow::Cow;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CompleteRequestMethod, CompleteRequestParams,
    CompleteResult, CustomRequest, CustomResult, ErrorCode, GetPromptRequestParams,
    GetPromptResponse, GetSkillRequestParams, Implementation, InitializeRequestParams,
    InitializeResult, ListPromptsResult as RmcpListPromptsResult,
    ListResourceTemplatesRequestMethod,
    ListResourceTemplatesResult as RmcpListResourceTemplatesResult, ListResourcesRequestMethod,
    ListResourcesResult as RmcpListResourcesResult, ListSkillsResult as RmcpListSkillsResult,
    ListToolsResult, LoggingLevel, MetaObject, PaginatedRequestParams, ProtocolVersion,
    ReadResourceDirectoryRequestMethod, ReadResourceDirectoryRequestParams,
    ReadResourceDirectoryResult as RmcpReadResourceDirectoryResult, ReadResourceRequestMethod,
    ReadResourceRequestParams, ReadResourceResponse, Reference, ServerConfig,
    SetLevelRequestParams, SubscribeRequestParams, Tool as RmcpTool, UnsubscribeRequestParams,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde_json::Value;
use tracing::{debug, warn};

#[cfg(feature = "mcp-2026-07-28")]
use crate::mcp_tool_list_builder::assemble_modern_tool_list_arc;
use crate::mcp_tool_list_builder::{assemble_full_tool_list_arc, slice_tools_slice};
use crate::rmcp_adapter;
use crate::rmcp_initialize::{build_initialize_result, build_initialize_result_from_value};
use crate::rmcp_providers::ProviderError;
pub use crate::rmcp_registry_context::RegistryContext;
use crate::rmcp_tool_call_dispatch::{ToolCallReply, call_meta_from_rmcp, dispatch_tool_call};
use crate::server_state::ServerState;
use crate::session::SessionLogLevel;
use dcc_mcp_jsonrpc::RESOURCE_NOT_ENABLED_ERROR;

/// Adapter that implements rmcp's [`ServerHandler`] trait by delegating to our
/// existing [`ServerState`].
///
/// Created per-session by the service factory closure passed to
/// `StreamableHttpService::new()`.
pub struct DccMcpHandler {
    state: ServerState,
    registry_context: Arc<RegistryContext>,
    stateful_sessions: bool,
}

impl DccMcpHandler {
    /// Create a new handler instance backed by the given server state and
    /// registry context (stateless by default; enable [`Self::with_stateful_sessions`]
    /// when `legacy_session_mode` is active).
    #[must_use]
    pub fn new(state: ServerState, registry_context: Arc<RegistryContext>) -> Self {
        Self {
            state,
            registry_context,
            stateful_sessions: false,
        }
    }

    /// Enable or disable per-`initialize` `McpSession` allocation (`R1-Low-2`).
    #[must_use]
    pub fn with_stateful_sessions(mut self, enabled: bool) -> Self {
        self.stateful_sessions = enabled;
        self
    }

    fn resources_provider(&self) -> Option<&dyn crate::rmcp_providers::ResourceProvider> {
        self.registry_context
            .resource_provider
            .as_deref()
            .filter(|_| self.state.features.enable_resources)
    }

    fn resources_provider_arc(&self) -> Option<Arc<dyn crate::rmcp_providers::ResourceProvider>> {
        self.registry_context
            .resource_provider
            .clone()
            .filter(|_| self.state.features.enable_resources)
    }

    fn prompts_provider(&self) -> Option<&dyn crate::rmcp_providers::PromptProvider> {
        self.registry_context
            .prompt_provider
            .as_deref()
            .filter(|_| self.state.features.enable_prompts)
    }

    fn prompts_provider_arc(&self) -> Option<Arc<dyn crate::rmcp_providers::PromptProvider>> {
        self.registry_context
            .prompt_provider
            .clone()
            .filter(|_| self.state.features.enable_prompts)
    }

    fn skills_provider(&self) -> Option<&dyn crate::rmcp_providers::SkillProvider> {
        self.registry_context.skill_provider.as_deref().filter(|_| {
            self.state.features.enable_skills_extension && self.state.features.enable_resources
        })
    }

    fn skills_provider_arc(&self) -> Option<Arc<dyn crate::rmcp_providers::SkillProvider>> {
        self.registry_context.skill_provider.clone().filter(|_| {
            self.state.features.enable_skills_extension && self.state.features.enable_resources
        })
    }

    fn completions_enabled(&self) -> bool {
        self.resources_provider().is_some()
            || self.prompts_provider().is_some()
            || self.skills_provider().is_some()
    }

    /// Validate DCC parameters that SDK decoding can otherwise drop or treat
    /// as an unknown method. Unavailable providers still use SDK dispatch.
    #[cfg(feature = "mcp-2026-07-28")]
    #[must_use]
    pub fn modern_parameter_error(
        &self,
        request: &dcc_mcp_jsonrpc::JsonRpcRequest,
    ) -> Option<dcc_mcp_jsonrpc::JsonRpcResponse> {
        let id = request.id.as_ref()?;
        if let Some(error) = dcc_mcp_jsonrpc::modern_tool_call_parameter_error(request) {
            return Some(error);
        }
        let resources = self.resources_provider().is_some() || self.skills_provider().is_some();
        let prompts = self.prompts_provider().is_some();
        let skills = self.skills_provider().is_some();
        let params = request.params.as_ref();
        let field = |name| params.and_then(|params| params.get(name));
        let empty = |name| {
            field(name)
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
        };
        let invalid = match request.method.as_str() {
            "resources/read" if resources => empty("uri"),
            "skills/get" if skills => empty("uri"),
            "prompts/get" if prompts => {
                empty("name")
                    || field("arguments").is_some_and(|args| {
                        args.as_object()
                            .is_none_or(|args| args.values().any(|v| !v.is_string()))
                    })
            }
            "resources/list" if resources => invalid_pagination_shape(params),
            "resources/templates/list" if resources => invalid_pagination_shape(params),
            "prompts/list" if prompts => invalid_pagination_shape(params),
            "skills/list" if skills => invalid_pagination_shape(params),
            "resources/directory/read" if skills => {
                empty("uri") || invalid_pagination_shape(params)
            }
            "completion/complete" if self.completions_enabled() => {
                invalid_completion_params(params)
            }
            _ => false,
        };
        invalid.then(|| {
            dcc_mcp_jsonrpc::JsonRpcResponse::invalid_params(
                Some(id.clone()),
                "Invalid or missing provider parameters",
            )
        })
    }

    fn server_info(&self, meta: &mut Option<MetaObject>, context: &RequestContext<RoleServer>) {
        if is_modern(context) {
            meta.get_or_insert_default().entry(dcc_mcp_jsonrpc::SERVER_INFO_META_KEY)
                .or_insert_with(|| serde_json::json!({"name": self.state.server_name, "version": self.state.server_version}));
        }
    }

    fn merge_call_meta(
        primary: Option<dcc_mcp_jsonrpc::CallToolMeta>,
        fallback: Option<dcc_mcp_jsonrpc::CallToolMeta>,
    ) -> Option<dcc_mcp_jsonrpc::CallToolMeta> {
        match (primary, fallback) {
            (None, None) => None,
            (Some(p), None) => Some(p),
            (None, Some(f)) => Some(f),
            (Some(mut p), Some(f)) => {
                if p.progress_token.is_none() {
                    p.progress_token = f.progress_token;
                }
                match (&mut p.dcc, f.dcc) {
                    (None, fd) => p.dcc = fd,
                    (Some(pd), Some(fd)) => {
                        if !pd.r#async {
                            pd.r#async = fd.r#async;
                        }
                        if pd.parent_job_id.is_none() {
                            pd.parent_job_id = fd.parent_job_id;
                        }
                        if pd.scope.is_none() {
                            pd.scope = fd.scope;
                        }
                    }
                    _ => {}
                }
                Some(p)
            }
        }
    }
}

// The rmcp ServerHandler trait uses `impl Future<...>` return types, so clippy's
// `manual_async_fn` suggestion doesn't apply — we must match the trait signature.
#[allow(clippy::manual_async_fn)]
impl ServerHandler for DccMcpHandler {
    fn get_info(&self) -> ServerConfig {
        let mut capabilities = rmcp::model::ServerCapabilities::builder()
            .enable_tools()
            .build();
        capabilities
            .tools
            .as_mut()
            .expect("tools enabled")
            .list_changed = Some(false);
        if self.resources_provider().is_some() || self.skills_provider().is_some() {
            let mut capability = rmcp::model::ResourcesCapability::default();
            capability.list_changed = Some(false);
            capability.subscribe = Some(false);
            capabilities.resources = Some(capability);
        }
        if self.prompts_provider().is_some() {
            let mut capability = rmcp::model::PromptsCapability::default();
            capability.list_changed = Some(false);
            capabilities.prompts = Some(capability);
        }
        if self.completions_enabled() {
            capabilities.completions = Some(Default::default());
        }
        if self.skills_provider().is_some() {
            capabilities.extensions.get_or_insert_default().insert(
                rmcp::model::SKILLS_EXTENSION_ID.into(),
                serde_json::from_value(serde_json::json!({"directoryRead":true}))
                    .expect("extension settings"),
            );
        }
        #[cfg(feature = "mcp-2026-07-28")]
        capabilities
            .extensions
            .get_or_insert_default()
            .insert(rmcp::model::TASKS_EXTENSION_ID.into(), Default::default());
        let mut info = ServerConfig::new(capabilities);
        info.server_info = Implementation::new(
            self.state.server_name.clone(),
            self.state.server_version.clone(),
        );
        info.instructions = Some(
            "Use search_tools or search_skills for compact discovery, \
             get_skill_info for selected schemas, then load_skill only when needed. \
             tools/list is paginated; follow nextCursor if you list it. \
             When the Skills extension is declared, use skills/list and skills/get \
             for workflow instructions and resources/read for supporting files."
                .to_string(),
        );
        info
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(&[
            #[cfg(feature = "mcp-2026-07-28")]
            ProtocolVersion::V_2026_07_28,
            ProtocolVersion::V_2025_11_25,
            ProtocolVersion::V_2025_06_18,
            ProtocolVersion::V_2025_03_26,
        ])
    }

    fn discover(
        &self,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<rmcp::model::DiscoverResult, McpError>> + Send + '_ {
        std::future::ready(Ok(rmcp::model::DiscoverResult::from_server_info(
            self.supported_protocol_versions()
                .iter()
                .filter(|version| !version.has_initialize())
                .cloned()
                .collect(),
            self.get_info(),
        )))
    }

    fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<InitializeResult, McpError>> + Send + '_ {
        async move {
            if context.peer.peer_info().is_none() {
                context.peer.set_peer_info(request.clone());
            }
            let sid = if self.stateful_sessions {
                let sid = self.state.sessions.create();
                let _ = self.state.sessions.mark_initialized(&sid);
                Some(sid)
            } else {
                None
            };
            Ok(build_initialize_result(
                &self.state,
                sid.as_deref(),
                &request,
                false,
                self.completions_enabled(),
            ))
        }
    }

    fn on_custom_request(
        &self,
        request: CustomRequest,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CustomResult, McpError>> + Send + '_ {
        async move {
            if request.method == "initialize" && !is_modern(&_context) {
                let sid = if self.stateful_sessions {
                    let sid = self.state.sessions.create();
                    let _ = self.state.sessions.mark_initialized(&sid);
                    Some(sid)
                } else {
                    None
                };
                let result = build_initialize_result_from_value(
                    &self.state,
                    sid.as_deref(),
                    request.params.as_ref(),
                    false,
                    self.completions_enabled(),
                );
                let value = serde_json::to_value(result)
                    .map_err(|e| McpError::internal_error(e.to_string(), None))?;
                return Ok(CustomResult(value));
            }
            Err(McpError::new(
                ErrorCode::METHOD_NOT_FOUND,
                request.method,
                None,
            ))
        }
    }

    // ── Tools ───────────────────────────────────────────────────────────────

    fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, McpError>> + Send + '_ {
        async move {
            let full = if is_modern(&context) {
                #[cfg(feature = "mcp-2026-07-28")]
                {
                    assemble_modern_tool_list_arc(&self.state)
                }
                #[cfg(not(feature = "mcp-2026-07-28"))]
                {
                    unreachable!("unsupported protocol version")
                }
            } else {
                assemble_full_tool_list_arc(&self.state, true, None)
            };
            let cursor = request.as_ref().and_then(|p| p.cursor.as_deref());
            let (page, next_cursor) = slice_tools_slice(&full, cursor);
            let tools: Vec<RmcpTool> = page.iter().map(rmcp_adapter::tool_to_rmcp).collect();

            debug!(count = tools.len(), "rmcp: listed assembled tools");

            let mut result = ListToolsResult::with_all_items(tools);
            result.next_cursor = next_cursor;
            self.server_info(&mut result.meta, &context);
            Ok(result)
        }
    }

    fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CallToolResponse, McpError>> + Send + '_ {
        async move {
            let tool_name = request.name.as_ref();
            let mut arguments = request.arguments.map(Value::Object);

            debug!(tool = %tool_name, "rmcp: dispatching tool call");

            #[cfg(feature = "prometheus")]
            let prom_start = std::time::Instant::now();

            // Back-compat shim: some JSON-RPC clients still send `_meta`
            // nested under `arguments` instead of top-level rmcp `meta`.
            let modern = is_modern(&context);
            let legacy_meta = match arguments.as_mut().filter(|_| !modern) {
                Some(Value::Object(obj)) => obj
                    .remove("_meta")
                    .and_then(|v| serde_json::from_value(v).ok()),
                _ => None,
            };
            // rmcp moves wire `_meta` into RequestContext before invoking us.
            // Retain request.meta for direct typed calls, then the existing
            // arguments._meta fallback (including its null/OR semantics).
            let request_meta = Self::merge_call_meta(
                call_meta_from_rmcp(Some(&context.meta)),
                call_meta_from_rmcp(request.meta.as_ref()),
            );
            let call_meta = Self::merge_call_meta(request_meta, legacy_meta);
            #[cfg(feature = "mcp-2026-07-28")]
            let tasks = modern
                && context
                    .client_capabilities()
                    .and_then(|caps| caps.extensions)
                    .is_some_and(|extensions| {
                        extensions.contains_key(rmcp::model::TASKS_EXTENSION_ID)
                    });
            #[cfg(not(feature = "mcp-2026-07-28"))]
            let tasks = false;
            let dispatch_result = dispatch_tool_call(
                &self.state,
                &self.registry_context,
                None,
                tool_name,
                arguments,
                call_meta.as_ref(),
                tasks,
            )
            .await;

            #[cfg(feature = "prometheus")]
            if let Some(exporter) = self.state.prometheus.as_ref() {
                let status = match &dispatch_result {
                    Ok(ToolCallReply::Complete(result)) if result.is_error => "error",
                    #[cfg(feature = "mcp-2026-07-28")]
                    Ok(ToolCallReply::Task(Err(_))) => "error",
                    Ok(_) => "success",
                    Err(_) => "error",
                };
                exporter.record_tool_call(tool_name, status, prom_start.elapsed());
            }

            match dispatch_result {
                Ok(ToolCallReply::Complete(result)) => {
                    if !modern
                        && let Some(err) = rmcp_adapter::protocol_error_from_call_result(&result)
                    {
                        return Err(err);
                    }
                    let mut result = rmcp_adapter::call_result_to_rmcp(&result);
                    self.server_info(&mut result.meta, &context);
                    Ok(result.into())
                }
                #[cfg(feature = "mcp-2026-07-28")]
                Ok(ToolCallReply::Task(result)) => {
                    let mut result =
                        result.map_err(|message| McpError::internal_error(message, None))?;
                    self.server_info(&mut result.meta, &context);
                    Ok(result.into())
                }
                Err(msg) => Err(McpError::invalid_params(msg, None)),
            }
        }
    }

    // ── Skills extension ────────────────────────────────────────────────────

    fn list_skills(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<RmcpListSkillsResult, McpError>> + Send + '_ {
        async move {
            let Some(provider) = self.skills_provider_arc() else {
                return Err(McpError::method_not_found::<
                    rmcp::model::ListSkillsRequestMethod,
                >());
            };

            let catalog = self.state.catalog.clone();
            let mut result = tokio::task::spawn_blocking(move || provider.list_skills(&catalog))
                .await
                .map_err(|error| {
                    McpError::internal_error(format!("list_skills task failed: {error}"), None)
                })?;
            // Legacy `skills/list` returns the complete catalog in one response.
            // Only the modern protocol paginates, so clients following the old
            // contract do not silently lose skills past the first page.
            if is_modern(&context) {
                let offset = self.decode_request_cursor_from_option(
                    request.as_ref().and_then(|params| params.cursor.as_deref()),
                )?;
                if offset > result.skills.len() {
                    return Err(McpError::invalid_params(
                        "cursor is past the end of the skill listing",
                        None,
                    ));
                }
                let end = (offset + 32).min(result.skills.len());
                result.next_cursor =
                    (end < result.skills.len()).then(|| dcc_mcp_jsonrpc::encode_cursor(end));
                result.skills = result.skills[offset..end].to_vec();
            }

            let mut result = rmcp_adapter::list_skills_result_to_rmcp(&result)
                .map_err(|error| McpError::internal_error(error, None))?;
            self.server_info(&mut result.meta, &context);
            Ok(result)
        }
    }

    fn get_skill(
        &self,
        request: GetSkillRequestParams,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<rmcp::model::GetSkillResult, McpError>> + Send + '_ {
        async move {
            let Some(provider) = self.skills_provider_arc() else {
                return Err(McpError::method_not_found::<
                    rmcp::model::GetSkillRequestMethod,
                >());
            };
            let catalog = self.state.catalog.clone();
            let uri = request.uri;
            let mut result =
                tokio::task::spawn_blocking(move || provider.get_skill(&uri, &catalog))
                    .await
                    .map_err(|error| {
                        McpError::internal_error(format!("get_skill task failed: {error}"), None)
                    })?
                    .map_err(|error| provider_error_to_mcp(&error, is_modern(&context)))
                    .and_then(|result| {
                        rmcp_adapter::get_skill_result_to_rmcp(&result)
                            .map_err(|error| McpError::internal_error(error, None))
                    })?;
            self.server_info(&mut result.meta, &context);
            Ok(result)
        }
    }

    fn read_resource_directory(
        &self,
        request: ReadResourceDirectoryRequestParams,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<RmcpReadResourceDirectoryResult, McpError>> + Send + '_ {
        async move {
            let Some(provider) = self.skills_provider_arc() else {
                return Err(McpError::method_not_found::<
                    ReadResourceDirectoryRequestMethod,
                >());
            };

            let offset = self.decode_request_cursor_from_option(request.cursor.as_deref())?;
            let catalog = self.state.catalog.clone();
            let uri = request.uri;
            let mut result =
                tokio::task::spawn_blocking(move || provider.read_skill_directory(&uri, &catalog))
                    .await
                    .map_err(|error| {
                        McpError::internal_error(
                            format!("read_resource_directory task failed: {error}"),
                            None,
                        )
                    })?
                    .map_err(|error| provider_error_to_mcp(&error, is_modern(&context)))?;
            if offset > result.resources.len() {
                return Err(McpError::invalid_params(
                    "cursor is past the end of the directory listing",
                    None,
                ));
            }
            let end = (offset + 64).min(result.resources.len());
            result.next_cursor =
                (end < result.resources.len()).then(|| dcc_mcp_jsonrpc::encode_cursor(end));
            result.resources = result.resources[offset..end].to_vec();

            let mut result = rmcp_adapter::read_resource_directory_result_to_rmcp(&result);
            self.server_info(&mut result.meta, &context);
            Ok(result)
        }
    }

    // ── Resources ───────────────────────────────────────────────────────────

    fn list_resources(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<RmcpListResourcesResult, McpError>> + Send + '_ {
        async move {
            let resource_provider = self.resources_provider_arc();
            let skill_provider = self.skills_provider_arc();
            if resource_provider.is_none() && skill_provider.is_none() {
                return Err(McpError::method_not_found::<ListResourcesRequestMethod>());
            }
            let modern = is_modern(&context);
            let catalog = self.state.catalog.clone();
            let resources = tokio::task::spawn_blocking(move || {
                let mut resources = resource_provider
                    .as_ref()
                    .map(|provider| provider.list_resources(&catalog))
                    .unwrap_or_default();
                if modern && let Some(provider) = skill_provider.as_ref() {
                    resources.extend(provider.list_skill_resources(&catalog));
                }
                resources.sort_by(|a, b| a.uri.cmp(&b.uri));
                resources.dedup_by(|a, b| a.uri == b.uri);
                resources
            })
            .await
            .map_err(|error| {
                McpError::internal_error(format!("list_resources task failed: {error}"), None)
            })?;
            let rmcp_resources: Vec<_> = resources
                .iter()
                .map(rmcp_adapter::resource_to_rmcp)
                .collect();

            debug!(count = rmcp_resources.len(), "rmcp: listed resources");

            let (resources, cursor) = self.page(rmcp_resources, request, &context)?;
            let mut result = RmcpListResourcesResult::with_all_items(resources);
            result.next_cursor = cursor;
            self.server_info(&mut result.meta, &context);
            Ok(result)
        }
    }

    fn list_resource_templates(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<RmcpListResourceTemplatesResult, McpError>> + Send + '_ {
        async move {
            let resource_provider = self.resources_provider_arc();
            let skill_provider = self.skills_provider_arc();
            if resource_provider.is_none() && skill_provider.is_none() {
                return Err(McpError::method_not_found::<
                    ListResourceTemplatesRequestMethod,
                >());
            }
            let catalog = self.state.catalog.clone();
            let templates = tokio::task::spawn_blocking(move || {
                let mut templates = resource_provider
                    .as_ref()
                    .map(|provider| provider.list_templates(&catalog))
                    .unwrap_or_default();
                templates.sort_by(|a, b| a.uri_template.cmp(&b.uri_template));
                templates.dedup_by(|a, b| a.uri_template == b.uri_template);
                templates
            })
            .await
            .map_err(|error| {
                McpError::internal_error(
                    format!("list_resource_templates task failed: {error}"),
                    None,
                )
            })?;
            let rmcp_templates: Vec<_> = templates
                .iter()
                .map(rmcp_adapter::resource_template_to_rmcp)
                .collect();

            debug!(
                count = rmcp_templates.len(),
                "rmcp: listed resource templates"
            );

            let (resource_templates, cursor) = self.page(rmcp_templates, request, &context)?;
            let mut result = RmcpListResourceTemplatesResult::with_all_items(resource_templates);
            result.next_cursor = cursor;
            self.server_info(&mut result.meta, &context);
            Ok(result)
        }
    }

    fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ReadResourceResponse, McpError>> + Send + '_ {
        async move {
            let modern = is_modern(&context);
            let uri = request.uri;
            let catalog = self.state.catalog.clone();
            let result = if let Some(provider) = self.skills_provider_arc()
                && uri.starts_with("skill://")
            {
                tokio::task::spawn_blocking(move || provider.read_skill_resource(&uri, &catalog))
                    .await
                    .map_err(|error| {
                        McpError::internal_error(
                            format!("read_resource task failed: {error}"),
                            None,
                        )
                    })?
                    .map_err(|error| match error {
                        ProviderError::NotFound(_) => McpError::invalid_params(
                            "Skill file not found; use resources/directory/read for directories",
                            None,
                        ),
                        error => provider_error_to_mcp(&error, modern),
                    })
            } else if let Some(provider) = self.resources_provider_arc() {
                if modern && uri.trim().is_empty() {
                    return Err(McpError::invalid_params("Resource URI is empty", None));
                }
                let uri_for_log = uri.clone();
                tokio::task::spawn_blocking(move || provider.read_resource(&uri, &catalog))
                    .await
                    .map_err(|error| {
                        McpError::internal_error(
                            format!("read_resource task failed: {error}"),
                            None,
                        )
                    })?
                    .map_err(|e| {
                        warn!(uri = %uri_for_log, error = %e, "rmcp: resource read failed");
                        provider_error_to_mcp(&e, modern)
                    })
            } else if self.skills_provider().is_some() {
                return Err(McpError::invalid_params("Resource not found", None));
            } else {
                return Err(McpError::method_not_found::<ReadResourceRequestMethod>());
            }?;
            let mut result = rmcp_adapter::read_result_to_rmcp(&result);
            self.server_info(&mut result.meta, &context);
            Ok(result.into())
        }
    }

    fn subscribe(
        &self,
        _request: SubscribeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<(), McpError>> + Send + '_ {
        async {
            // Subscriptions require session-ID mapping not yet wired.
            // Accept silently for now.
            debug!("rmcp: resources/subscribe acknowledged (no-op)");
            Ok(())
        }
    }

    fn unsubscribe(
        &self,
        _request: UnsubscribeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<(), McpError>> + Send + '_ {
        async {
            debug!("rmcp: resources/unsubscribe acknowledged (no-op)");
            Ok(())
        }
    }

    // ── Prompts ─────────────────────────────────────────────────────────────

    fn list_prompts(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<RmcpListPromptsResult, McpError>> + Send + '_ {
        async move {
            let Some(provider) = self.prompts_provider_arc() else {
                if is_modern(&context) {
                    return Err(McpError::method_not_found::<
                        rmcp::model::ListPromptsRequestMethod,
                    >());
                }
                let mut result = RmcpListPromptsResult::with_all_items(vec![]);
                result.meta = prompt_diagnostics_meta(Some(serde_json::json!({
                    "enabled": false,
                    "prompt_count": 0,
                    "notes": ["No prompt provider is configured for this server."]
                })));
                return Ok(result);
            };

            let catalog = self.state.catalog.clone();
            let (mut prompts, diagnostics) = tokio::task::spawn_blocking(move || {
                let prompts = provider.list_prompts(&catalog);
                let diagnostics = if prompts.is_empty() {
                    provider.prompt_diagnostics(&catalog)
                } else {
                    None
                };
                (prompts, diagnostics)
            })
            .await
            .map_err(|error| {
                McpError::internal_error(format!("list_prompts task failed: {error}"), None)
            })?;
            if is_modern(&context) {
                prompts.sort_by(|a, b| a.name.cmp(&b.name));
            }
            let rmcp_prompts: Vec<_> = prompts.iter().map(rmcp_adapter::prompt_to_rmcp).collect();
            let meta = if rmcp_prompts.is_empty() {
                prompt_diagnostics_meta(diagnostics)
            } else {
                None
            };

            debug!(count = rmcp_prompts.len(), "rmcp: listed prompts");

            let (prompts, cursor) = self.page(rmcp_prompts, request, &context)?;
            let mut result = RmcpListPromptsResult::with_all_items(prompts);
            result.next_cursor = cursor;
            result.meta = meta;
            self.server_info(&mut result.meta, &context);
            Ok(result)
        }
    }

    fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<GetPromptResponse, McpError>> + Send + '_ {
        async move {
            let Some(provider) = self.prompts_provider_arc() else {
                return if is_modern(&context) {
                    Err(McpError::method_not_found::<
                        rmcp::model::GetPromptRequestMethod,
                    >())
                } else {
                    Err(McpError::invalid_params("Prompts not enabled", None))
                };
            };

            if is_modern(&context)
                && (request.name.trim().is_empty()
                    || request
                        .arguments
                        .as_ref()
                        .is_some_and(|args| args.values().any(|arg| !arg.is_string())))
            {
                return Err(McpError::invalid_params("Invalid prompt parameters", None));
            }

            // Convert rmcp arguments (JsonObject) to HashMap<String, String>
            let args: HashMap<String, String> = request
                .arguments
                .unwrap_or_default()
                .into_iter()
                .map(|(k, v)| {
                    let s = v
                        .as_str()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| v.to_string());
                    (k, s)
                })
                .collect();

            let catalog = self.state.catalog.clone();
            let name = request.name;
            let name_for_log = name.clone();
            match tokio::task::spawn_blocking(move || provider.get_prompt(&name, &args, &catalog))
                .await
                .map_err(|error| {
                    McpError::internal_error(format!("get_prompt task failed: {error}"), None)
                })? {
                Ok(result) => {
                    let mut result = rmcp_adapter::get_prompt_result_to_rmcp(&result);
                    self.server_info(&mut result.meta, &context);
                    Ok(result.into())
                }
                Err(e) => {
                    warn!(name = %name_for_log, error = %e, "rmcp: get_prompt failed");
                    Err(provider_error_to_mcp(&e, is_modern(&context)))
                }
            }
        }
    }

    // ── Completion ──────────────────────────────────────────────────────────

    fn complete(
        &self,
        request: CompleteRequestParams,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CompleteResult, McpError>> + Send + '_ {
        async move {
            if !self.completions_enabled() {
                return Err(McpError::method_not_found::<CompleteRequestMethod>());
            }
            let modern = is_modern(&context);
            let arg_name = request.argument.name;
            let arg_value = request.argument.value;
            if arg_name.trim().is_empty() {
                return Err(McpError::invalid_params(
                    "completion/complete requires a non-empty argument.name",
                    None,
                ));
            }
            let ctx_args = request.context.and_then(|c| c.arguments);
            let catalog = self.state.catalog.clone();

            let values = match request.r#ref {
                Reference::Prompt(prompt_ref) => {
                    if prompt_ref.name.trim().is_empty() {
                        return Err(McpError::invalid_params(
                            "completion/complete ref/prompt requires a non-empty name",
                            None,
                        ));
                    }
                    let Some(provider) = self.prompts_provider_arc() else {
                        return Err(McpError::invalid_params("Prompts not enabled", None));
                    };
                    let name = prompt_ref.name;
                    tokio::task::spawn_blocking(move || {
                        provider.complete_prompt_argument(
                            &name,
                            &arg_name,
                            &arg_value,
                            ctx_args.as_ref(),
                            &catalog,
                        )
                    })
                    .await
                    .map_err(|error| {
                        McpError::internal_error(
                            format!("completion/complete task failed: {error}"),
                            None,
                        )
                    })?
                    .map_err(|e| provider_error_to_mcp(&e, modern))?
                }
                Reference::Resource(resource_ref) => {
                    if resource_ref.uri.trim().is_empty() {
                        return Err(McpError::invalid_params(
                            "completion/complete ref/resource requires a non-empty uri",
                            None,
                        ));
                    }
                    if resource_ref.uri.starts_with("skill://") && self.skills_provider().is_some()
                    {
                        dcc_mcp_jsonrpc::CompletionValues::empty()
                    } else {
                        let Some(provider) = self.resources_provider_arc() else {
                            return Err(McpError::invalid_params("Resources not enabled", None));
                        };
                        let uri = resource_ref.uri;
                        tokio::task::spawn_blocking(move || {
                            provider.complete_resource_argument(
                                &uri,
                                &arg_name,
                                &arg_value,
                                ctx_args.as_ref(),
                                &catalog,
                            )
                        })
                        .await
                        .map_err(|error| {
                            McpError::internal_error(
                                format!("completion/complete task failed: {error}"),
                                None,
                            )
                        })?
                        .map_err(|e| provider_error_to_mcp(&e, modern))?
                    }
                }
                _ => {
                    return Err(McpError::invalid_params(
                        "Unsupported completion reference type",
                        None,
                    ));
                }
            };

            let mut result = CompleteResult::new(rmcp_adapter::completion_values_to_rmcp(&values));
            self.server_info(&mut result.meta, &context);
            Ok(result)
        }
    }

    #[cfg(feature = "mcp-2026-07-28")]
    async fn get_task(
        &self,
        request: rmcp::model::GetTaskParams,
        context: RequestContext<RoleServer>,
    ) -> Result<rmcp::model::GetTaskResult, McpError> {
        let mut result = crate::stateless::tasks::get(&self.state, request.task_id)?;
        self.server_info(&mut result.meta, &context);
        Ok(result)
    }

    #[cfg(feature = "mcp-2026-07-28")]
    async fn cancel_task(
        &self,
        request: rmcp::model::CancelTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), McpError> {
        crate::stateless::tasks::cancel(&self.state, &request.task_id)
    }

    #[cfg(feature = "mcp-2026-07-28")]
    async fn update_task(
        &self,
        request: rmcp::model::UpdateTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), McpError> {
        crate::stateless::tasks::update(&self.state, &request.task_id)
    }

    // ── Logging ─────────────────────────────────────────────────────────────

    fn set_level(
        &self,
        request: SetLevelRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<(), McpError>> + Send + '_ {
        async move {
            let level = logging_level_to_session(request.level);
            debug!(?level, "rmcp: set_level acknowledged");
            // Without per-session mapping we cannot route to a specific session.
            // Accept the request so clients don't error out.
            Ok(())
        }
    }
}

impl DccMcpHandler {
    #[cfg(test)]
    pub(crate) async fn list_resources_inner(&self) -> Result<RmcpListResourcesResult, McpError> {
        if self.registry_context.resource_provider.is_none()
            && self.registry_context.skill_provider.is_none()
        {
            return Err(McpError::method_not_found::<ListResourcesRequestMethod>());
        }
        let resource_provider = self.registry_context.resource_provider.clone();
        let skill_provider = self.registry_context.skill_provider.clone();
        let catalog = self.state.catalog.clone();
        let resources = tokio::task::spawn_blocking(move || {
            let mut resources = resource_provider
                .as_ref()
                .map(|provider| provider.list_resources(&catalog))
                .unwrap_or_default();
            if let Some(provider) = skill_provider.as_ref() {
                resources.extend(provider.list_skill_resources(&catalog));
            }
            resources.sort_by(|a, b| a.uri.cmp(&b.uri));
            resources.dedup_by(|a, b| a.uri == b.uri);
            resources
        })
        .await
        .map_err(|error| {
            McpError::internal_error(format!("list_resources task failed: {error}"), None)
        })?;
        let rmcp_resources: Vec<_> = resources
            .iter()
            .map(rmcp_adapter::resource_to_rmcp)
            .collect();

        debug!(count = rmcp_resources.len(), "rmcp: listed resources");

        Ok(RmcpListResourcesResult::with_all_items(rmcp_resources))
    }

    #[cfg(test)]
    pub(crate) async fn read_resource_inner(
        &self,
        uri: String,
    ) -> Result<ReadResourceResponse, McpError> {
        if uri.starts_with("skill://") {
            let Some(provider) = self.registry_context.skill_provider.clone() else {
                return Err(McpError::method_not_found::<ReadResourceRequestMethod>());
            };
            let catalog = self.state.catalog.clone();
            return tokio::task::spawn_blocking(move || {
                provider.read_skill_resource(&uri, &catalog)
            })
            .await
            .map_err(|error| {
                McpError::internal_error(format!("read_resource task failed: {error}"), None)
            })?
            .map(|result| rmcp_adapter::read_result_to_rmcp(&result).into())
            .map_err(|error| provider_error_to_mcp(&error, false));
        }
        let Some(provider) = self.registry_context.resource_provider.clone() else {
            return Err(McpError::method_not_found::<ReadResourceRequestMethod>());
        };

        let catalog = self.state.catalog.clone();
        let uri_for_log = uri.clone();
        match tokio::task::spawn_blocking(move || provider.read_resource(&uri, &catalog))
            .await
            .map_err(|error| {
                McpError::internal_error(format!("read_resource task failed: {error}"), None)
            })? {
            Ok(result) => Ok(rmcp_adapter::read_result_to_rmcp(&result).into()),
            Err(e) => {
                warn!(uri = %uri_for_log, error = %e, "rmcp: resource read failed");
                Err(provider_error_to_mcp(&e, false))
            }
        }
    }

    fn page<T>(
        &self,
        mut items: Vec<T>,
        request: Option<PaginatedRequestParams>,
        context: &RequestContext<RoleServer>,
    ) -> Result<(Vec<T>, Option<String>), McpError> {
        if !is_modern(context) {
            return Ok((items, None));
        }
        let offset = self.decode_request_cursor_from_option(
            request.as_ref().and_then(|params| params.cursor.as_deref()),
        )?;
        if offset > items.len() {
            return Err(McpError::invalid_params(
                "cursor is past the end of the listing",
                None,
            ));
        }
        let end = (offset + 64).min(items.len());
        let cursor = (end < items.len()).then(|| dcc_mcp_jsonrpc::encode_cursor(end));
        items.truncate(end);
        items.drain(..offset);
        Ok((items, cursor))
    }

    fn decode_request_cursor_from_option(&self, cursor: Option<&str>) -> Result<usize, McpError> {
        let Some(cursor) = cursor else {
            return Ok(0);
        };
        if cursor.len() > 40 || !cursor.is_ascii() {
            return Err(McpError::invalid_params("cursor is not valid", None));
        }
        dcc_mcp_jsonrpc::decode_cursor(cursor)
            .ok_or_else(|| McpError::invalid_params("cursor is not valid", None))
    }
}

// ── Helpers ─────────────────────────────────────────────────────────────────

fn is_modern(context: &RequestContext<RoleServer>) -> bool {
    cfg!(feature = "mcp-2026-07-28")
        && context
            .meta
            .protocol_version()
            .is_some_and(|version| !version.has_initialize())
}

/// Map rmcp [`LoggingLevel`] to our [`SessionLogLevel`].
fn logging_level_to_session(level: LoggingLevel) -> SessionLogLevel {
    match level {
        LoggingLevel::Debug => SessionLogLevel::Debug,
        LoggingLevel::Info | LoggingLevel::Notice => SessionLogLevel::Info,
        LoggingLevel::Warning => SessionLogLevel::Warning,
        LoggingLevel::Error
        | LoggingLevel::Critical
        | LoggingLevel::Alert
        | LoggingLevel::Emergency => SessionLogLevel::Error,
    }
}

#[cfg(feature = "mcp-2026-07-28")]
fn invalid_pagination_shape(params: Option<&Value>) -> bool {
    params.is_some_and(|params| {
        !params.is_object()
            || params
                .get("cursor")
                .is_some_and(|cursor| !cursor.is_string())
    })
}

#[cfg(feature = "mcp-2026-07-28")]
fn invalid_completion_params(params: Option<&Value>) -> bool {
    let Some(obj) = params.and_then(Value::as_object) else {
        return true;
    };
    let Some(ref_obj) = obj.get("ref").and_then(Value::as_object) else {
        return true;
    };
    let valid_ref = match ref_obj.get("type").and_then(Value::as_str) {
        Some("ref/prompt") => ref_obj
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty()),
        Some("ref/resource") => ref_obj
            .get("uri")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty()),
        _ => false,
    };
    if !valid_ref {
        return true;
    }
    let Some(arg_obj) = obj.get("argument").and_then(Value::as_object) else {
        return true;
    };
    let valid_arg = arg_obj
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
        && arg_obj.get("value").is_some_and(Value::is_string);
    if !valid_arg {
        return true;
    }
    if let Some(ctx) = obj.get("context") {
        let Some(ctx_obj) = ctx.as_object() else {
            return true;
        };
        if let Some(args) = ctx_obj.get("arguments") {
            let valid_args = args
                .as_object()
                .is_some_and(|m| m.values().all(Value::is_string));
            if !valid_args {
                return true;
            }
        }
    }
    false
}

/// Convert a [`ProviderError`] to an rmcp [`McpError`].
fn provider_error_to_mcp(e: &ProviderError, modern: bool) -> McpError {
    if modern {
        return match e {
            ProviderError::NotFound(_) => {
                McpError::invalid_params("Resource, skill or prompt not found", None)
            }
            ProviderError::NotEnabled(_) => {
                McpError::invalid_params("Requested provider resource is not enabled", None)
            }
            ProviderError::MissingArg(_) => {
                McpError::invalid_params("Invalid or missing provider parameters", None)
            }
            ProviderError::Internal(_) => {
                McpError::internal_error("Provider operation failed", None)
            }
        };
    }
    match e {
        ProviderError::NotFound(msg) => McpError::invalid_params(msg.clone(), None),
        ProviderError::NotEnabled(msg) => McpError::new(
            ErrorCode(RESOURCE_NOT_ENABLED_ERROR as i32),
            msg.clone(),
            None,
        ),
        ProviderError::MissingArg(msg) => {
            McpError::invalid_params(format!("missing required argument: {msg}"), None)
        }
        ProviderError::Internal(msg) => McpError::internal_error(msg.clone(), None),
    }
}

fn prompt_diagnostics_meta(diagnostics: Option<Value>) -> Option<MetaObject> {
    let Some(Value::Object(diagnostics)) = diagnostics else {
        return None;
    };
    let mut meta = MetaObject::new();
    meta.insert(
        "dcc.prompt_diagnostics".to_string(),
        Value::Object(diagnostics),
    );
    Some(meta)
}

#[cfg(test)]
#[path = "rmcp_handler/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "rmcp_handler_tests.rs"]
mod rmcp_handler_tests;
