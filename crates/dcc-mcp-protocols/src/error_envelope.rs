//! Structured error envelope for MCP `tools/call` failures.
//!
//! When a `tools/call` request fails, the server returns a
//! [`CallToolResult`](crate::types::CallToolResult) with `is_error: true`.
//! The `text` payload inside the result is the JSON-serialised form of
//! [`ToolCallErrorEnvelope`] so that both agents and humans can programmatically
//! identify *which layer* failed and what to do next.
//!
//! # Layers
//!
//! | Layer        | Meaning                                           |
//! |--------------|---------------------------------------------------|
//! | `gateway`    | MCP gateway routing (skill/group stubs, dispatch) |
//! | `registry`   | Tool lookup in the [`ToolRegistry`]              |
//! | `instance`   | Tool execution / handler invocation                |
//! | `subprocess` | Subprocess or bridge communication failure         |
//! | `dcc`        | DCC application returned an error                  |
//!
//! # Error codes
//!
//! Codes are UPPER_SNAKE_CASE strings (not integers) for readability.
//! Common codes: `SKILL_NOT_LOADED`, `GROUP_NOT_ACTIVATED`,
//! `ACTION_NOT_FOUND`, `NO_HANDLER`, `EXECUTION_FAILED`, `TIMEOUT`,
//! `PROCESS_NOT_READY`, `DCC_CMD_FAILED`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Structured error envelope returned inside MCP `tools/call` error responses.
///
/// Serialised as JSON into the `text` field of a `CallToolResult` so that
/// downstream consumers (agents, UIs, log aggregators) can parse it without
/// regex.
///
/// ```json
/// {
///   "layer": "gateway",
///   "code": "SKILL_NOT_LOADED",
///   "message": "Skill 'scene-tools' is not loaded.",
///   "hint": "Call load_skill with skill_name=\"scene-tools\" to register its tools.",
///   "trace_id": "a1b2c3d4-e5f6-7890-abcd-ef1234567890"
/// }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolCallErrorEnvelope {
    /// Which architectural layer produced the error.
    ///
    /// One of: `"gateway"`, `"registry"`, `"instance"`, `"subprocess"`, `"dcc"`.
    pub layer: String,

    /// Machine-readable error code (UPPER_SNAKE_CASE).
    ///
    /// Examples: `"SKILL_NOT_LOADED"`, `"ACTION_NOT_FOUND"`, `"EXECUTION_FAILED"`.
    pub code: String,

    /// Short, human-readable error description.
    pub message: String,

    /// Actionable next step the caller can take to resolve the error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,

    /// Optional machine-readable details for advanced diagnostics.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,

    /// Unique identifier for correlating this error with server-side logs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,

    /// Per-request correlation identifier echoed from the caller or generated
    /// at the request boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,

    /// Optional MCP or host session identifier associated with the failed call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,

    /// Optional asynchronous job identifier associated with the failed call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
}

/// Resolve a correlation `request_id` by preserving a caller-provided non-empty
/// value (trimmed of surrounding HTTP/transport whitespace) or generating a
/// fresh UUID v4 when absent or blank.
#[must_use]
pub fn resolve_request_id(provided: Option<&str>) -> String {
    provided
        .and_then(normalize_correlation_id)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
}

fn normalize_correlation_id(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Compatibility name for the MCP `tools/call` wire envelope.
///
/// This is not the cross-crate domain error enum owned by
/// `dcc-mcp-models`. New code should use [`ToolCallErrorEnvelope`] so the
/// wire projection cannot be confused with `dcc_mcp_models::DccMcpError`.
#[deprecated(
    since = "0.20.9",
    note = "use ToolCallErrorEnvelope; dcc_mcp_models::DccMcpError is the domain error"
)]
pub type DccMcpError = ToolCallErrorEnvelope;

impl ToolCallErrorEnvelope {
    /// Create a new error envelope with an auto-generated `trace_id` (UUID v4).
    pub fn new(
        layer: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            layer: layer.into(),
            code: code.into(),
            message: message.into(),
            hint: None,
            details: None,
            trace_id: Some(uuid::Uuid::new_v4().to_string()),
            request_id: None,
            session_id: None,
            job_id: None,
        }
    }

    /// Attach an actionable hint.
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Attach structured details for downstream tooling and diagnostics.
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    /// Attach a trace ID for log correlation.
    pub fn with_trace_id(mut self, trace_id: impl Into<String>) -> Self {
        self.trace_id = Some(trace_id.into());
        self
    }

    /// Attach a caller-supplied or gateway-assigned `request_id`.
    /// Empty or whitespace-only values are ignored.
    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        let value = request_id.into();
        if let Some(normalized) = normalize_correlation_id(&value) {
            self.request_id = Some(normalized);
        }
        self
    }

    /// Ensure `request_id` is populated, preserving an existing non-empty
    /// value verbatim and generating a UUID v4 otherwise.
    #[must_use]
    pub fn ensure_request_id(mut self) -> Self {
        let resolved = resolve_request_id(self.request_id.as_deref());
        self.request_id = Some(resolved);
        self
    }

    /// Attach an optional `session_id` for cross-layer log correlation.
    /// Empty or whitespace-only values are ignored.
    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        let value = session_id.into();
        if let Some(normalized) = normalize_correlation_id(&value) {
            self.session_id = Some(normalized);
        }
        self
    }

    /// Attach an optional `job_id` for async-job log correlation.
    /// Empty or whitespace-only values are ignored.
    pub fn with_job_id(mut self, job_id: impl Into<String>) -> Self {
        let value = job_id.into();
        if let Some(normalized) = normalize_correlation_id(&value) {
            self.job_id = Some(normalized);
        }
        self
    }

    /// Serialise to a JSON string suitable for embedding in a `CallToolResult`
    /// text content block.
    ///
    /// Falls back to a plain-text representation if serialisation fails
    /// (should never happen for this struct).
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| {
            format!(
                "[{layer}/{code}] {message}",
                layer = self.layer,
                code = self.code,
                message = self.message,
            )
        })
    }

    /// Serialise to a pretty-printed JSON string.
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| self.to_json())
    }
}

impl std::fmt::Display for ToolCallErrorEnvelope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "[{layer}/{code}] {message}",
            layer = self.layer,
            code = self.code,
            message = self.message
        )?;
        if let Some(hint) = &self.hint {
            write!(f, " — hint: {hint}")?;
        }
        Ok(())
    }
}

/// Well-known layer names for [`ToolCallErrorEnvelope::layer`].
pub mod layers {
    /// MCP gateway routing (skill/group stubs, core tool dispatch).
    pub const GATEWAY: &str = "gateway";
    /// Tool lookup in the action registry.
    pub const REGISTRY: &str = "registry";
    /// Tool execution / handler invocation.
    pub const INSTANCE: &str = "instance";
    /// Subprocess or bridge communication failure.
    pub const SUBPROCESS: &str = "subprocess";
    /// DCC application returned an error.
    pub const DCC: &str = "dcc";
}

/// Well-known error codes for [`ToolCallErrorEnvelope::code`].
pub mod codes {
    pub const SKILL_NOT_LOADED: &str = "SKILL_NOT_LOADED";
    pub const GROUP_NOT_ACTIVATED: &str = "GROUP_NOT_ACTIVATED";
    pub const ACTION_NOT_FOUND: &str = "ACTION_NOT_FOUND";
    pub const NO_HANDLER: &str = "NO_HANDLER";
    pub const EXECUTION_FAILED: &str = "EXECUTION_FAILED";
    pub const TIMEOUT: &str = "TIMEOUT";
    pub const PROCESS_NOT_READY: &str = "PROCESS_NOT_READY";
    pub const DCC_CMD_FAILED: &str = "DCC_CMD_FAILED";
    pub const REQUEST_CANCELLED: &str = "REQUEST_CANCELLED";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_serialize_roundtrip() {
        let err =
            ToolCallErrorEnvelope::new("gateway", "SKILL_NOT_LOADED", "Skill 'x' is not loaded.")
                .with_hint("Call load_skill(\"x\")");

        // trace_id is auto-generated by new()
        assert!(err.trace_id.is_some());

        let json = err.to_json();
        let parsed: ToolCallErrorEnvelope = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, err);
    }

    #[test]
    fn test_error_optional_fields_omitted() {
        // Build without hint and without trace_id to test omission
        let err = ToolCallErrorEnvelope {
            layer: "registry".to_string(),
            code: "ACTION_NOT_FOUND".to_string(),
            message: "Unknown tool: foo".to_string(),
            hint: None,
            details: None,
            trace_id: None,
            request_id: None,
            session_id: None,
            job_id: None,
        };
        let json = err.to_json();
        assert!(!json.contains("hint"));
        assert!(!json.contains("details"));
        assert!(!json.contains("trace_id"));
        assert!(!json.contains("request_id"));
        assert!(!json.contains("session_id"));
        assert!(!json.contains("job_id"));
    }

    #[test]
    fn test_resolve_request_id_preserves_or_generates() {
        assert_eq!(resolve_request_id(Some("req-maya-42")), "req-maya-42");
        assert_eq!(
            resolve_request_id(Some("  req-houdini-7  ")),
            "req-houdini-7"
        );

        let generated_from_none = resolve_request_id(None);
        let generated_from_blank = resolve_request_id(Some("   "));
        assert_eq!(generated_from_none.len(), 36);
        assert_eq!(generated_from_blank.len(), 36);
        assert_ne!(generated_from_none, generated_from_blank);
    }

    #[test]
    fn test_correlation_fields_roundtrip_and_ensure_request_id() {
        let err = ToolCallErrorEnvelope::new("instance", "EXECUTION_FAILED", "Cook failed")
            .with_request_id("req-42")
            .with_session_id("sess-houdini-1")
            .with_job_id("job-99")
            .ensure_request_id();
        assert_eq!(err.request_id.as_deref(), Some("req-42"));
        assert_eq!(err.session_id.as_deref(), Some("sess-houdini-1"));
        assert_eq!(err.job_id.as_deref(), Some("job-99"));

        let json = err.to_json();
        let parsed: ToolCallErrorEnvelope = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, err);

        // Blank correlation values are ignored; ensure_request_id generates one.
        let generated = ToolCallErrorEnvelope::new("gateway", "TIMEOUT", "Timed out")
            .with_request_id("   ")
            .with_session_id("")
            .with_job_id("  ")
            .ensure_request_id();
        assert!(
            generated
                .request_id
                .as_deref()
                .is_some_and(|v| v.len() == 36)
        );
        assert!(generated.session_id.is_none());
        assert!(generated.job_id.is_none());
    }

    #[test]
    fn test_legacy_json_without_correlation_fields_deserializes() {
        let legacy = r#"{"layer":"registry","code":"ACTION_NOT_FOUND","message":"Unknown tool"}"#;
        let parsed: ToolCallErrorEnvelope = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.layer, "registry");
        assert_eq!(parsed.code, "ACTION_NOT_FOUND");
        assert_eq!(parsed.request_id, None);
        assert_eq!(parsed.session_id, None);
        assert_eq!(parsed.job_id, None);
        assert_eq!(parsed.trace_id, None);
    }

    #[test]
    fn test_new_auto_generates_trace_id() {
        let err = ToolCallErrorEnvelope::new("gateway", "SKILL_NOT_LOADED", "Not loaded");
        assert!(err.trace_id.is_some());
        // Verify it looks like a UUID (36 chars with hyphens)
        let tid = err.trace_id.as_ref().unwrap();
        assert_eq!(tid.len(), 36);
        assert_eq!(tid.chars().filter(|c| *c == '-').count(), 4);
    }

    #[test]
    fn test_trace_ids_are_unique() {
        let e1 = ToolCallErrorEnvelope::new("gateway", "A", "a");
        let e2 = ToolCallErrorEnvelope::new("gateway", "A", "a");
        assert_ne!(e1.trace_id, e2.trace_id);
    }

    #[test]
    fn test_display_with_hint() {
        let err = ToolCallErrorEnvelope::new("gateway", "SKILL_NOT_LOADED", "Not loaded")
            .with_hint("Call load_skill");
        let s = format!("{err}");
        assert!(s.contains("[gateway/SKILL_NOT_LOADED]"));
        assert!(s.contains("hint: Call load_skill"));
    }

    #[test]
    fn test_display_without_hint() {
        let err = ToolCallErrorEnvelope::new("instance", "EXECUTION_FAILED", "Handler panicked");
        let s = format!("{err}");
        assert!(s.contains("[instance/EXECUTION_FAILED]"));
        assert!(!s.contains("hint"));
    }

    #[test]
    fn test_layer_and_code_constants() {
        assert_eq!(layers::GATEWAY, "gateway");
        assert_eq!(layers::REGISTRY, "registry");
        assert_eq!(layers::INSTANCE, "instance");
        assert_eq!(codes::SKILL_NOT_LOADED, "SKILL_NOT_LOADED");
        assert_eq!(codes::ACTION_NOT_FOUND, "ACTION_NOT_FOUND");
    }

    #[test]
    fn test_pretty_json() {
        let err = ToolCallErrorEnvelope::new("dcc", "DCC_CMD_FAILED", "Command failed")
            .with_trace_id("trace-1");
        let pretty = err.to_json_pretty();
        assert!(pretty.contains('\n'));
        assert!(pretty.contains("DCC_CMD_FAILED"));
    }
}
