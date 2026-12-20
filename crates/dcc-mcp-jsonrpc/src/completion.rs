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
            if query.is_empty() {
                matched.push((true, lower, value));
            } else if lower.starts_with(&query) {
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
}
