//! `resources/list`, `resources/templates/list`, `resources/read`,
//! `resources/subscribe` message types.

use serde::{Deserialize, Serialize};

/// Single entry returned by `resources/list`.
///
/// Per MCP 2025-03-26, a resource is identified by an opaque URI and
/// carries display metadata. Actual payload is fetched on demand via
/// `resources/read`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpResource {
    pub uri: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

/// Result payload for `resources/list`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListResourcesResult {
    pub resources: Vec<McpResource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// Single RFC 6570 URI template returned by `resources/templates/list`.
///
/// Describes a parameterized resource URI pattern that clients can expand
/// and pass to `resources/read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpResourceTemplate {
    pub uri_template: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

/// Result payload for `resources/templates/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListResourceTemplatesResult {
    pub resource_templates: Vec<McpResourceTemplate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// Request params for `resources/read`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadResourceParams {
    pub uri: String,
}

/// A single blob returned inside a `ReadResourceResult`.
///
/// Exactly one of `text` or `blob` (base64-encoded bytes) is set.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceContents {
    pub uri: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
}

/// Result payload for `resources/read`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReadResourceResult {
    pub contents: Vec<ResourceContents>,
}

/// Request params for `resources/subscribe` / `resources/unsubscribe`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeResourceParams {
    pub uri: String,
}

/// Issue #350 — MCP error code for resources that are recognized by
/// URI scheme but whose backing store is not enabled (e.g. `artefact://`
/// before issue #349 wires up the artefact store).
pub const RESOURCE_NOT_ENABLED_ERROR: i64 = -32002;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resource_template_uses_camel_case_wire_keys() {
        let template = McpResourceTemplate {
            uri_template: "audit://recent{?limit}".to_string(),
            name: "Recent Audit Entries".to_string(),
            description: Some("Tail of the sandbox AuditLog.".to_string()),
            mime_type: Some("application/json".to_string()),
        };

        let value = serde_json::to_value(&template).expect("serialize template");
        assert_eq!(
            value,
            json!({
                "uriTemplate": "audit://recent{?limit}",
                "name": "Recent Audit Entries",
                "description": "Tail of the sandbox AuditLog.",
                "mimeType": "application/json"
            })
        );

        let decoded: McpResourceTemplate =
            serde_json::from_value(value).expect("deserialize template");
        assert_eq!(decoded, template);
    }

    #[test]
    fn list_resource_templates_result_round_trips_and_omits_none() {
        let empty = ListResourceTemplatesResult::default();
        assert_eq!(
            serde_json::to_value(&empty).expect("serialize empty"),
            json!({"resourceTemplates": []})
        );

        let page = ListResourceTemplatesResult {
            resource_templates: vec![McpResourceTemplate {
                uri_template: "artefact://sha256/{sha256}".to_string(),
                name: "Artefact by SHA-256".to_string(),
                description: None,
                mime_type: None,
            }],
            next_cursor: Some("10".to_string()),
        };

        let value = serde_json::to_value(&page).expect("serialize page");
        assert_eq!(
            value,
            json!({
                "resourceTemplates": [{
                    "uriTemplate": "artefact://sha256/{sha256}",
                    "name": "Artefact by SHA-256"
                }],
                "nextCursor": "10"
            })
        );

        let decoded: ListResourceTemplatesResult =
            serde_json::from_value(value).expect("deserialize page");
        assert_eq!(decoded, page);
    }
}
