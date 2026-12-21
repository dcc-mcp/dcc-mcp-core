//! MCP `completion/complete` utility types (2025-11-25 / 2026-07-28).
//!
//! Reference:
//! - 2026-07-28: <https://modelcontextprotocol.io/specification/2026-07-28/server/utilities/completion>
//! - 2025-11-25: <https://modelcontextprotocol.io/specification/2025-11-25/server/utilities/completion>

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// JSON-RPC method name for interactive argument autocompletion.
pub const COMPLETION_COMPLETE_METHOD: &str = "completion/complete";

/// Maximum number of completion values allowed in a single response per spec.
pub const MAX_COMPLETION_VALUES: usize = 100;

/// Target reference for a `completion/complete` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum CompletionRef {
    /// Reference a prompt by name.
    #[serde(rename = "ref/prompt")]
    Prompt {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// Reference a resource or resource template by URI.
    #[serde(rename = "ref/resource")]
    Resource { uri: String },
}

impl CompletionRef {
    /// Build a prompt completion reference without a title.
    #[must_use]
    pub fn prompt(name: impl Into<String>) -> Self {
        Self::Prompt {
            name: name.into(),
            title: None,
        }
    }

    /// Build a resource template completion reference.
    #[must_use]
    pub fn resource(uri: impl Into<String>) -> Self {
        Self::Resource { uri: uri.into() }
    }
}

/// Argument being completed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionArgument {
    pub name: String,
    pub value: String,
}

impl CompletionArgument {
    #[must_use]
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// Previously resolved arguments that may narrow completion suggestions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<BTreeMap<String, String>>,
}

/// Request parameters for `completion/complete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteParams {
    #[serde(rename = "ref")]
    pub r#ref: CompletionRef,
    pub argument: CompletionArgument,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<CompletionContext>,
}

/// Returned completion suggestions capped at [`MAX_COMPLETION_VALUES`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionValues {
    pub values: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_more: Option<bool>,
}

impl CompletionValues {
    /// Empty completion result with accurate `total: 0` and `hasMore: false`.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            values: Vec::new(),
            total: Some(0),
            has_more: Some(false),
        }
    }

    /// Cap an already-ordered candidate list at [`MAX_COMPLETION_VALUES`] and
    /// populate `total` and `hasMore` accurately.
    #[must_use]
    pub fn truncate(mut values: Vec<String>) -> Self {
        let total = values.len();
        let has_more = total > MAX_COMPLETION_VALUES;
        if has_more {
            values.truncate(MAX_COMPLETION_VALUES);
        }
        Self {
            values,
            total: u32::try_from(total).ok(),
            has_more: Some(has_more),
        }
    }

    /// Preserve upstream pagination metadata while enforcing
    /// [`MAX_COMPLETION_VALUES`] on `values`.
    ///
    /// When `total` is absent, falls back to the raw value count unless the
    /// upstream response already indicated `hasMore: true` (in which case
    /// `total` remains `None` to avoid fabricating an exact count).
    /// `hasMore` is `true` if either the upstream response reported `true` or
    /// this call had to truncate `values`.
    #[must_use]
    pub fn normalize_pagination(mut self) -> Self {
        let raw_len = self.values.len();
        let truncated = raw_len > MAX_COMPLETION_VALUES;
        if truncated {
            self.values.truncate(MAX_COMPLETION_VALUES);
        }
        let upstream_has_more = self.has_more.unwrap_or(false);
        let total = self.total.or_else(|| {
            if upstream_has_more {
                None
            } else {
                u32::try_from(raw_len).ok()
            }
        });
        Self {
            values: self.values,
            total,
            has_more: Some(upstream_has_more || truncated),
        }
    }

    /// Deduplicate, filter (case-insensitive prefix/substring), deterministically
    /// sort (prefix matches first, then lexicographical), and cap at
    /// [`MAX_COMPLETION_VALUES`].
    #[must_use]
    pub fn from_candidates<I, S>(candidates: I, partial: &str) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let query = partial.to_ascii_lowercase();
        let mut seen = BTreeSet::new();
        let mut matched: Vec<(bool, String, String)> = Vec::new();
        for item in candidates {
            let value = item.into();
            if !seen.insert(value.clone()) {
                continue;
            }
            let lower = value.to_ascii_lowercase();
            if query.is_empty() || lower.starts_with(&query) {
                matched.push((true, lower, value));
            } else if lower.contains(&query) {
                matched.push((false, lower, value));
            }
        }
        matched.sort_by(|a, b| {
            // Prefix matches first (true before false), then case-insensitive
            // order, then exact byte order for deterministic tie-breaking.
            b.0.cmp(&a.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        let ordered: Vec<String> = matched.into_iter().map(|(_, _, value)| value).collect();
        Self::truncate(ordered)
    }
}

/// Result payload for `completion/complete`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteResult {
    pub completion: CompletionValues,
}

impl CompleteResult {
    #[must_use]
    pub fn new(completion: CompletionValues) -> Self {
        Self { completion }
    }
}

/// Validate the JSON-RPC parameter shape for `completion/complete`.
///
/// Rejects missing/non-object params, unsupported `ref.type`, empty
/// `ref.name`/`ref.uri`, non-string `ref.title`, empty `argument.name`,
/// non-string `argument.value`, and malformed `context.arguments`.
pub fn validate_complete_params(params: Option<&serde_json::Value>) -> Result<(), &'static str> {
    use serde_json::Value;

    let obj = params
        .and_then(Value::as_object)
        .ok_or("completion/complete params must be an object")?;
    let ref_obj = obj
        .get("ref")
        .and_then(Value::as_object)
        .ok_or("completion/complete requires a 'ref' object")?;
    match ref_obj.get("type").and_then(Value::as_str) {
        Some("ref/prompt") => {
            if ref_obj
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
            {
                return Err("completion/complete ref/prompt requires a non-empty 'name'");
            }
            if ref_obj.get("title").is_some_and(|v| !v.is_string()) {
                return Err("completion/complete ref.title must be a string");
            }
        }
        Some("ref/resource") => {
            if ref_obj
                .get("uri")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
            {
                return Err("completion/complete ref/resource requires a non-empty 'uri'");
            }
        }
        _ => return Err("completion/complete ref.type must be 'ref/prompt' or 'ref/resource'"),
    }
    let arg_obj = obj
        .get("argument")
        .and_then(Value::as_object)
        .ok_or("completion/complete requires an 'argument' object")?;
    if arg_obj
        .get("name")
        .and_then(Value::as_str)
        .is_none_or(|s| s.trim().is_empty())
    {
        return Err("completion/complete requires a non-empty 'argument.name'");
    }
    if !arg_obj.get("value").is_some_and(Value::is_string) {
        return Err("completion/complete requires a string 'argument.value'");
    }
    if let Some(ctx) = obj.get("context") {
        let ctx_obj = ctx
            .as_object()
            .ok_or("completion/complete context must be an object")?;
        if let Some(args) = ctx_obj.get("arguments")
            && !args
                .as_object()
                .is_some_and(|m| m.values().all(Value::is_string))
        {
            return Err("completion/complete context.arguments must map strings to strings");
        }
    }
    Ok(())
}

/// Preserve the `-32602 Invalid params` contract for `completion/complete`
/// before SDK deserialization falls back to `CustomRequest` (`-32601`).
pub fn modern_completion_parameter_error(
    request: &crate::JsonRpcRequest,
) -> Option<crate::JsonRpcResponse> {
    if request.method != COMPLETION_COMPLETE_METHOD || request.id.is_none() {
        return None;
    }
    validate_complete_params(request.params.as_ref())
        .err()
        .map(|message| crate::JsonRpcResponse::invalid_params(request.id.clone(), message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn prompt_ref_round_trips_with_optional_title_and_context() {
        let mut args = BTreeMap::new();
        args.insert("dcc".to_string(), "maya".to_string());
        let params = CompleteParams {
            r#ref: CompletionRef::Prompt {
                name: "review_scene".to_string(),
                title: Some("Review Scene".to_string()),
            },
            argument: CompletionArgument::new("skill", "ma"),
            context: Some(CompletionContext {
                arguments: Some(args),
            }),
        };

        let wire = serde_json::to_value(&params).unwrap();
        assert_eq!(
            wire,
            json!({
                "ref": {"type": "ref/prompt", "name": "review_scene", "title": "Review Scene"},
                "argument": {"name": "skill", "value": "ma"},
                "context": {"arguments": {"dcc": "maya"}}
            })
        );
        let decoded: CompleteParams = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded, params);
    }

    #[test]
    fn prompt_ref_omits_absent_title_and_context() {
        let params = CompleteParams {
            r#ref: CompletionRef::prompt("bake_rig"),
            argument: CompletionArgument::new("format", ""),
            context: None,
        };
        let wire = serde_json::to_value(&params).unwrap();
        assert_eq!(
            wire,
            json!({
                "ref": {"type": "ref/prompt", "name": "bake_rig"},
                "argument": {"name": "format", "value": ""}
            })
        );
        let decoded: CompleteParams = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded, params);
    }

    #[test]
    fn resource_ref_round_trips() {
        let params = CompleteParams {
            r#ref: CompletionRef::resource("gateway://instances/{instance_id}"),
            argument: CompletionArgument::new("instance_id", "abc"),
            context: None,
        };
        let wire = serde_json::to_value(&params).unwrap();
        assert_eq!(
            wire,
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://instances/{instance_id}"},
                "argument": {"name": "instance_id", "value": "abc"}
            })
        );
        let decoded: CompleteParams = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded, params);
    }

    #[test]
    fn unknown_ref_type_is_rejected() {
        let invalid = json!({
            "ref": {"type": "ref/tool", "name": "sphere"},
            "argument": {"name": "radius", "value": "1"}
        });
        assert!(serde_json::from_value::<CompleteParams>(invalid).is_err());
    }

    #[test]
    fn from_candidates_filters_sorts_prefix_first_and_dedups() {
        let result = CompletionValues::from_candidates(
            [
                "super-maya",
                "Maya-Rig",
                "blender-core",
                "maya-anim",
                "maya-anim",
                "houdini-maya",
            ],
            "MA",
        );
        assert_eq!(
            result.values,
            vec!["maya-anim", "Maya-Rig", "houdini-maya", "super-maya"]
        );
        assert_eq!(result.total, Some(4));
        assert_eq!(result.has_more, Some(false));
    }

    #[test]
    fn truncation_enforces_exact_100_item_contract() {
        let exact: Vec<String> = (0..100).map(|i| format!("item-{i:03}")).collect();
        let exact_result = CompletionValues::from_candidates(exact, "item-");
        assert_eq!(exact_result.values.len(), 100);
        assert_eq!(exact_result.total, Some(100));
        assert_eq!(exact_result.has_more, Some(false));

        let over: Vec<String> = (0..135).rev().map(|i| format!("item-{i:03}")).collect();
        let over_result = CompletionValues::from_candidates(over, "item-");
        assert_eq!(over_result.values.len(), 100);
        assert_eq!(over_result.values[0], "item-000");
        assert_eq!(over_result.values[99], "item-099");
        assert_eq!(over_result.total, Some(135));
        assert_eq!(over_result.has_more, Some(true));
    }

    #[test]
    fn complete_result_serializes_in_camel_case() {
        let result = CompleteResult::new(CompletionValues {
            values: vec!["maya".to_string()],
            total: Some(105),
            has_more: Some(true),
        });
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            json!({
                "completion": {
                    "values": ["maya"],
                    "total": 105,
                    "hasMore": true
                }
            })
        );
    }

    #[test]
    fn completions_capability_serializes_as_empty_object() {
        let caps = crate::ServerCapabilities {
            completions: Some(crate::CompletionsCapability {}),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(caps).unwrap(),
            json!({ "completions": {} })
        );
        assert_eq!(
            serde_json::to_value(crate::ServerCapabilities::default()).unwrap(),
            json!({})
        );
    }

    #[test]
    fn normalize_pagination_preserves_upstream_total_and_has_more() {
        let hundred: Vec<String> = (0..100).map(|i| format!("v-{i:03}")).collect();
        let with_total = CompletionValues {
            values: hundred.clone(),
            total: Some(135),
            has_more: Some(true),
        }
        .normalize_pagination();
        assert_eq!(with_total.values.len(), 100);
        assert_eq!(with_total.total, Some(135));
        assert_eq!(with_total.has_more, Some(true));

        let without_total = CompletionValues {
            values: hundred,
            total: None,
            has_more: Some(true),
        }
        .normalize_pagination();
        assert_eq!(without_total.values.len(), 100);
        assert_eq!(without_total.total, None);
        assert_eq!(without_total.has_more, Some(true));

        let over: Vec<String> = (0..105).map(|i| format!("v-{i:03}")).collect();
        let truncated = CompletionValues {
            values: over.clone(),
            total: None,
            has_more: Some(false),
        }
        .normalize_pagination();
        assert_eq!(truncated.values.len(), 100);
        assert_eq!(truncated.total, Some(105));
        assert_eq!(truncated.has_more, Some(true));

        let truncated_unknown_total = CompletionValues {
            values: over,
            total: None,
            has_more: Some(true),
        }
        .normalize_pagination();
        assert_eq!(truncated_unknown_total.values.len(), 100);
        assert_eq!(truncated_unknown_total.total, None);
        assert_eq!(truncated_unknown_total.has_more, Some(true));

        let small = CompletionValues {
            values: vec!["a".into(), "b".into()],
            total: None,
            has_more: None,
        }
        .normalize_pagination();
        assert_eq!(small.total, Some(2));
        assert_eq!(small.has_more, Some(false));
    }

    #[test]
    fn validate_complete_params_rejects_malformed_shapes_including_title() {
        assert!(
            validate_complete_params(Some(&json!({
                "ref": {"type": "ref/prompt", "name": "review", "title": "Review"},
                "argument": {"name": "skill", "value": "ma"},
                "context": {"arguments": {"dcc": "maya"}}
            })))
            .is_ok()
        );
        for invalid in [
            None,
            Some(json!({})),
            Some(
                json!({"ref": {"type": "ref/tool", "name": "x"}, "argument": {"name": "a", "value": ""}}),
            ),
            Some(
                json!({"ref": {"type": "ref/prompt", "name": "  "}, "argument": {"name": "a", "value": ""}}),
            ),
            Some(
                json!({"ref": {"type": "ref/prompt", "name": "p", "title": 123}, "argument": {"name": "a", "value": ""}}),
            ),
            Some(
                json!({"ref": {"type": "ref/prompt", "name": "p", "title": null}, "argument": {"name": "a", "value": ""}}),
            ),
            Some(
                json!({"ref": {"type": "ref/resource", "uri": ""}, "argument": {"name": "a", "value": ""}}),
            ),
            Some(json!({"ref": {"type": "ref/prompt", "name": "p"}})),
            Some(
                json!({"ref": {"type": "ref/prompt", "name": "p"}, "argument": {"name": "a", "value": 42}}),
            ),
            Some(
                json!({"ref": {"type": "ref/prompt", "name": "p"}, "argument": {"name": "a", "value": ""}, "context": "bad"}),
            ),
            Some(
                json!({"ref": {"type": "ref/prompt", "name": "p"}, "argument": {"name": "a", "value": ""}, "context": {"arguments": {"k": 1}}}),
            ),
        ] {
            assert!(
                validate_complete_params(invalid.as_ref()).is_err(),
                "expected invalid: {invalid:?}"
            );
        }

        let req = crate::JsonRpcRequest {
            jsonrpc: "2.0".into(),
            id: Some(json!(7)),
            method: COMPLETION_COMPLETE_METHOD.into(),
            params: Some(json!({"ref": {"type": "ref/prompt", "name": "p", "title": 123}})),
        };
        let err = modern_completion_parameter_error(&req).expect("expected -32602");
        assert_eq!(err.error.unwrap().code, crate::error_codes::INVALID_PARAMS);
    }
}
