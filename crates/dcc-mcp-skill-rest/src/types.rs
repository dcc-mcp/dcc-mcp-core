//! Request, response, and provider DTOs/traits for the per-DCC REST skill API (#658).

use std::pin::Pin;

use futures::Stream;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use super::errors::{ServiceError, ServiceErrorKind};

// ── Requests / responses ─────────────────────────────────────────────

/// Payload for `POST /v1/search`. Every field is optional; an empty
/// request returns every action on the instance.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct SearchRequest {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub dcc_type: Option<String>,
    #[serde(default)]
    pub dcc_types: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// OR tag filter — rows carrying any of these tags pass the tag filter.
    /// `tags` is still AND. Empty = no extra filter.
    #[serde(default)]
    pub tags_any: Vec<String>,
    #[serde(default)]
    pub scope: Option<String>,
    /// Only include actions belonging to loaded skills. Defaults to
    /// `true` — agents almost always want callable results only.
    #[serde(default = "default_true")]
    pub loaded_only: bool,
    #[serde(default)]
    pub limit: Option<usize>,
}

impl Default for SearchRequest {
    /// `loaded_only = true` matches the serde default and the
    /// agent-friendly behaviour: don't surface skills that can't be
    /// invoked.
    fn default() -> Self {
        Self {
            query: None,
            dcc_type: None,
            dcc_types: Vec::new(),
            tags: Vec::new(),
            tags_any: Vec::new(),
            scope: None,
            loaded_only: true,
            limit: None,
        }
    }
}

pub(crate) fn default_true() -> bool {
    true
}

/// A single search hit — deliberately compact.
///
/// Notice the **absence** of `input_schema`. That is the whole point:
/// a token-thrifty index keeps `/v1/search` answers tiny so agents can
/// enumerate hundreds of hits per turn without blowing the context
/// budget.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct SkillListEntry {
    /// Stable tool slug: `<dcc>.<skill>.<action>`.
    pub slug: ToolSlug,
    /// Skill this action belongs to. Same as `slug.skill` but emitted
    /// separately so clients that group by skill don't need to parse
    /// the slug.
    pub skill: String,
    /// Action name inside the skill.
    pub action: String,
    /// Target DCC app (`"maya"`, `"blender"`, ...).
    pub dcc: String,
    /// One-line summary suitable for fuzzy matching.
    pub summary: String,
    /// `true` if the owning skill is currently loaded. Dispatching an
    /// unloaded slug returns `SkillNotLoaded`.
    pub loaded: bool,
    /// `true` when the action has a non-trivial `input_schema` (with
    /// `properties` or `required`). Agents should call `describe_tool`
    /// to fetch the full schema before invoking.
    #[serde(default)]
    pub has_schema: bool,
    /// Human-readable scope label (`"repo"`, `"user"`, ...).
    pub scope: String,
    /// MCP SkillToolAnnotations-style safety hints. Kept compact and omitted when
    /// the backend has no declared hints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub annotations: Option<Value>,
    /// Execution metadata used by gateway `describe_tool` / REST clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub metadata: Option<Value>,
    /// Progressive tool groups declared by the owning skill, when known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_groups: Vec<SkillGroupState>,
    /// Machine-executable remediation for progressive loading. Present
    /// when `loaded=false` so REST clients can load the owning skill
    /// without needing MCP tool metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<ProgressiveNextStep>,
}

/// One suggested follow-up operation for progressive loading.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct ProgressiveNextStep {
    pub action: String,
    #[schema(value_type = Object)]
    pub arguments: Value,
}

/// Bounded group metadata for progressive skill activation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct SkillGroupState {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    #[serde(default)]
    pub default_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

/// Stable tool slug format used across REST and MCP.
///
/// Format: `<dcc>.<skill>.<action>`. Empty components are forbidden
/// so the serialised form is never ambiguous to split.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash, ToSchema)]
#[serde(transparent)]
pub struct ToolSlug(pub String);

impl ToolSlug {
    pub fn build(dcc: &str, skill: &str, action: &str) -> Self {
        Self(format!("{dcc}.{skill}.{action}"))
    }

    /// Parse into `(dcc, skill, action)`. Returns `None` when the
    /// slug does not contain exactly three non-empty components.
    #[must_use]
    pub fn parts(&self) -> Option<(&str, &str, &str)> {
        let parts: Vec<&str> = self.0.splitn(3, '.').collect();
        if parts.len() != 3 || parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        Some((parts[0], parts[1], parts[2]))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Response body of `/v1/search`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SearchResponse {
    pub total: usize,
    pub hits: Vec<SkillListEntry>,
}

/// Payload for `POST /v1/load_skill`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct LoadSkillRequest {
    pub skill_name: String,
}

/// Payload for `POST /v1/unload_skill`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct UnloadSkillRequest {
    pub skill_name: String,
}

/// Response body for skill lifecycle operations.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SkillLifecycleResponse {
    pub skill_name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<usize>,
}

/// Payload for `POST /v1/describe`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct DescribeRequest {
    pub tool_slug: ToolSlug,
    /// Opt in to the full `input_schema`. Defaults to `true` because
    /// an agent that calls `describe` usually wants to then call the
    /// tool — but clients that just need meta can set `false` to save
    /// tokens.
    #[serde(default = "default_true")]
    pub include_schema: bool,
}

/// Response body of `/v1/describe`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DescribeResponse {
    pub entry: SkillListEntry,
    /// Full description text, not the compact summary.
    pub description: String,
    /// Input schema — omitted when `include_schema = false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub input_schema: Option<Value>,
    /// Skill annotations (tags, category, execution metadata...).
    #[schema(value_type = Object)]
    pub annotations: Value,
    /// Execution metadata and risk hints carried outside the MCP
    /// SkillToolAnnotations namespace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub metadata: Option<Value>,
}

/// Payload for `POST /v1/call`.
///
/// The `meta` field carries request-level context forwarded by the Gateway
/// from the MCP `_meta` block.  It is injected as `params["_meta"]` before
/// the tool handler runs (after schema validation, so `additionalProperties:
/// false` tools are safe).
///
/// ## `meta` keys (bounded passthrough)
///
/// | Key | Source | Purpose |
/// |-----|--------|---------|
/// | `agent_context` | Server-derived | Caller identity (actor, agent, session) |
/// | `credential_profile` | Client | Environment tier (`"prod"`/`"staging"`/`"dev"`) |
/// | `permission_hint` | Client | `"read-only"` or `"read-write"` |
/// | `project_scope` | Client | Project identifier for data isolation |
/// | `search_id` | Client/Gateway | Telemetry correlation id |
///
/// See `docs/guide/agents-reference.md#request-level-context-passthrough-_meta----pip-520`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CallRequest {
    pub tool_slug: ToolSlug,
    /// Action arguments. Accepts both `params` and `arguments` field
    /// names for compatibility with the gateway REST layer (#818 phase 2)
    /// which sends `arguments` to match the MCP `tools/call` convention.
    #[serde(default, alias = "arguments")]
    #[schema(value_type = Object)]
    pub params: Value,
    /// Optional request-level metadata forwarded from the gateway/client.
    /// Contains allowlisted fields such as `agent_context`,
    /// `credential_profile`, `permission_hint`, `project_scope`.
    #[serde(default)]
    #[schema(value_type = Object)]
    pub meta: Option<Value>,
}

/// Successful invocation outcome.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CallOutcome {
    pub slug: ToolSlug,
    #[schema(value_type = Object)]
    pub output: Value,
    pub validation_skipped: bool,
}

/// A background invocation accepted by the runtime job controller.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PendingCall {
    pub job_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_job_id: Option<String>,
}

impl PendingCall {
    #[must_use]
    pub fn new(job_id: impl Into<String>, parent_job_id: Option<String>) -> Self {
        Self {
            job_id: job_id.into(),
            status: "pending".to_string(),
            parent_job_id,
        }
    }
}

/// REST call disposition. Pending calls are acknowledged with HTTP 202;
/// completed calls preserve the historical HTTP 200 response.
#[derive(Debug, Clone)]
pub enum CallDispatchOutcome {
    Completed(CallOutcome),
    Pending(CallOutcome),
}

impl CallDispatchOutcome {
    #[must_use]
    pub fn into_parts(self) -> (CallOutcome, bool) {
        match self {
            Self::Completed(outcome) => (outcome, false),
            Self::Pending(outcome) => (outcome, true),
        }
    }
}

/// Snapshot returned by `/v1/context`.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
pub struct ContextSnapshot {
    pub scene: Option<String>,
    pub version: Option<String>,
    pub dcc: Option<String>,
    pub display_name: Option<String>,
    pub documents: Vec<String>,
    /// Number of loaded skills.
    pub loaded_skill_count: usize,
    /// Number of registered actions.
    pub action_count: usize,
}

// ── Resource & prompt providers (#818 phase 1) ───────────────────────

/// One MCP resource entry as returned by `GET /v1/resources`.
///
/// Mirrors the spec `ResourceDefinition` shape so a gateway can pass
/// the payload straight through without re-mapping fields.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ResourceListEntry {
    pub uri: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "mimeType", default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

/// One content blob as returned by `GET /v1/resources/{uri}`.
///
/// Either `text` or `blob` (base64) is set, not both.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ResourceContent {
    pub uri: String,
    #[serde(rename = "mimeType", default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Base64-encoded binary content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
}

/// `GET /v1/resources/{uri}` response envelope.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ResourceReadResponse {
    pub contents: Vec<ResourceContent>,
}

/// One prompt definition as returned by `GET /v1/prompts`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PromptListEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<PromptArgumentSpec>,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub meta: Option<Value>,
}

/// One declared argument on a prompt.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PromptArgumentSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub required: bool,
}

/// One rendered message returned by `GET /v1/prompts/{name}`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PromptMessage {
    pub role: String,
    pub content: PromptContent,
}

/// Body of a single prompt message.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PromptContent {
    Text { text: String },
}

/// `GET /v1/prompts/{name}` response envelope.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PromptGetResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub messages: Vec<PromptMessage>,
}

/// Anything that can list and read MCP-style resources.
///
/// Implementations live in the embedder (`dcc-mcp-http` wraps its
/// `ResourceRegistry` to satisfy this trait). Keeping the trait here
/// is a DIP boundary: the REST layer depends on the abstraction, not
/// on the concrete `dcc-mcp-http::resources::*` types.
pub trait ResourceProvider: Send + Sync {
    /// List every available resource.
    fn list(&self) -> Vec<ResourceListEntry>;
    /// Read one resource by URI.
    fn read(&self, uri: &str) -> Result<ResourceReadResponse, ServiceError>;
    /// Subscribe to resource update events on `uri`.
    ///
    /// The default implementation returns an immediately-terminating empty
    /// stream — embedders that do not implement push can leave this as-is.
    fn subscribe(&self, uri: &str) -> Result<ResourceEventStream, ServiceError> {
        let _ = uri;
        // Return an empty stream that ends immediately.
        let stream = futures::stream::empty();
        Ok(Box::pin(stream))
    }
}

/// Anything that can list MCP-style prompts and render one with
/// supplied arguments.
pub trait PromptProvider: Send + Sync {
    fn list(&self) -> Vec<PromptListEntry>;
    fn get(&self, name: &str, arguments: &Value) -> Result<PromptGetResponse, ServiceError>;
    fn diagnostics(&self) -> Option<Value> {
        None
    }
}

/// Default `ResourceProvider` returning an empty list — used when the
/// embedder has not wired anything in yet so the endpoint stays valid
/// with `200 OK` + `{ "resources": [] }` instead of 500-ing.
#[derive(Debug, Default, Clone, Copy)]
pub struct EmptyResourceProvider;

impl ResourceProvider for EmptyResourceProvider {
    fn list(&self) -> Vec<ResourceListEntry> {
        Vec::new()
    }
    fn read(&self, uri: &str) -> Result<ResourceReadResponse, ServiceError> {
        Err(ServiceError::new(
            ServiceErrorKind::NotFound,
            format!("resource not found: {uri}"),
        ))
    }
}

/// Default `PromptProvider` returning an empty list — symmetrical to
/// [`EmptyResourceProvider`].
#[derive(Debug, Default, Clone, Copy)]
pub struct EmptyPromptProvider;

impl PromptProvider for EmptyPromptProvider {
    fn list(&self) -> Vec<PromptListEntry> {
        Vec::new()
    }
    fn get(&self, name: &str, _arguments: &Value) -> Result<PromptGetResponse, ServiceError> {
        Err(ServiceError::new(
            ServiceErrorKind::NotFound,
            format!("prompt not found: {name}"),
        ))
    }
    fn diagnostics(&self) -> Option<Value> {
        Some(serde_json::json!({
            "enabled": false,
            "prompt_count": 0,
            "notes": ["No prompt provider is configured for this REST service."]
        }))
    }
}

// ── Job lifecycle & SSE streaming (#818 phase 1b) ─────────────────────

/// One event emitted on the `GET /v1/jobs/{id}/events` SSE stream.
///
/// Serialised as `{ "type": "...", ... }` (kebab-case discriminant).
/// Clients should ignore unknown types for forward compatibility.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum JobEvent {
    /// Incremental progress update (before the result is available).
    Progress {
        /// Completion ratio `[0.0, 1.0]`. `None` when the total is
        /// unknown.
        #[serde(skip_serializing_if = "Option::is_none")]
        progress: Option<f64>,
        /// Current step out of `total` steps, when known.
        #[serde(skip_serializing_if = "Option::is_none")]
        total: Option<f64>,
        /// Human-readable status message.
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// Partial output available before the tool has finished.
    Partial {
        /// Any JSON value — tool-specific payload.
        content: Value,
    },
    /// Tool finished successfully.
    Done { result: CallOutcome },
    /// Tool finished with an error.
    Error { error: ServiceError },
}

/// Pinned, Send + Sync stream of `JobEvent`s for axum's `Sse::new`.
///
/// `Infallible` error type follows the axum SSE convention: the
/// stream itself never errors — any failure is modelled as a
/// `JobEvent::Error` value.
pub type EventStream =
    Pin<Box<dyn Stream<Item = Result<JobEvent, std::convert::Infallible>> + Send + Sync + 'static>>;

/// Anything that can track and surface running job events.
///
/// Default: [`EmptyJobController`].
pub trait JobController: Send + Sync {
    /// Subscribe to events for `job_id`. Returns a stream that yields
    /// events until the job is done (terminal `Done` or `Error`) or the
    /// subscription is dropped.
    ///
    /// Returns `Err(NotFound)` when the job id is not known.
    fn subscribe(&self, job_id: &str) -> Result<EventStream, ServiceError>;

    /// Cancel a running job. Returns `Ok(())` if the signal was sent,
    /// `Err(NotFound)` if the job does not exist.
    fn cancel(&self, job_id: &str) -> Result<(), ServiceError>;
}

/// Always returns `NotFound`. Suitable for embedders that do not yet
/// expose async jobs through the REST surface.
#[derive(Debug, Default, Clone, Copy)]
pub struct EmptyJobController;

impl JobController for EmptyJobController {
    fn subscribe(&self, job_id: &str) -> Result<EventStream, ServiceError> {
        Err(ServiceError::new(
            ServiceErrorKind::NotFound,
            format!("job not found: {job_id}"),
        ))
    }
    fn cancel(&self, job_id: &str) -> Result<(), ServiceError> {
        Err(ServiceError::new(
            ServiceErrorKind::NotFound,
            format!("job not found: {job_id}"),
        ))
    }
}

// ── Resource event stream (#818 phase 1b) ────────────────────────────

/// One event emitted on the `GET /v1/resources/{uri}/events` SSE stream.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ResourceEvent {
    /// The resource content has been updated. Clients should re-read.
    Updated { uri: String },
    /// The resource has been removed from the server.
    Removed { uri: String },
}

/// Pinned stream for resource events.
pub type ResourceEventStream = Pin<
    Box<dyn Stream<Item = Result<ResourceEvent, std::convert::Infallible>> + Send + Sync + 'static>,
>;
