//! Declarative, user-configurable policy engine shared across `dcc-mcp-core`,
//! `dcc-cua`, and `CueMesh`.
//!
//! Enforcement defaults to [`PolicyEnforcementMode::Enforce`] (enabled) and can be
//! overridden without code changes via a user-owned JSON policy file or the
//! `DCC_MCP_POLICY_ENFORCEMENT` / `CUEMESH_POLICY_ENFORCEMENT` environment variables.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const POLICY_SCHEMA_V1: &str = "dcc-mcp.policy.v1";
pub const ENV_DCC_MCP_POLICY_ENFORCEMENT: &str = "DCC_MCP_POLICY_ENFORCEMENT";
pub const ENV_CUEMESH_POLICY_ENFORCEMENT: &str = "CUEMESH_POLICY_ENFORCEMENT";

/// Global policy enforcement mode. Defaults to [`PolicyEnforcementMode::Enforce`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyEnforcementMode {
    #[default]
    Enforce,
    AuditOnly,
    Disabled,
}

impl PolicyEnforcementMode {
    /// Parse an enforcement mode from config or environment variable text.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "enforce" | "on" | "true" | "1" => Some(Self::Enforce),
            "audit_only" | "audit" | "permissive" => Some(Self::AuditOnly),
            "disabled" | "off" | "false" | "0" => Some(Self::Disabled),
            _ => None,
        }
    }
}

/// Decision returned by [`UserPolicyEngine::evaluate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyDecision {
    Allow,
    #[default]
    Ask,
    Deny,
}

/// Match predicates for one [`UserPolicyRule`]. Empty fields act as wildcards.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPolicyMatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_contains: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
}

/// A declarative allow/ask/deny rule editable by the user without code changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPolicyRule {
    pub id: String,
    #[serde(rename = "match")]
    pub matcher: UserPolicyMatch,
    pub decision: PolicyDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// User-owned policy configuration loaded from JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPolicyConfig {
    #[serde(default = "default_policy_schema")]
    pub schema: String,
    #[serde(default)]
    pub enforcement: PolicyEnforcementMode,
    #[serde(default)]
    pub default_decision: PolicyDecision,
    #[serde(default)]
    pub rules: Vec<UserPolicyRule>,
}

fn default_policy_schema() -> String {
    POLICY_SCHEMA_V1.to_owned()
}

impl Default for UserPolicyConfig {
    fn default() -> Self {
        Self {
            schema: POLICY_SCHEMA_V1.to_owned(),
            enforcement: PolicyEnforcementMode::Enforce,
            default_decision: PolicyDecision::Ask,
            rules: Vec::new(),
        }
    }
}

impl UserPolicyConfig {
    /// Apply `DCC_MCP_POLICY_ENFORCEMENT` or fallback `CUEMESH_POLICY_ENFORCEMENT` if set.
    #[must_use]
    pub fn with_env_override(mut self) -> Self {
        let env_val = std::env::var(ENV_DCC_MCP_POLICY_ENFORCEMENT)
            .ok()
            .or_else(|| std::env::var(ENV_CUEMESH_POLICY_ENFORCEMENT).ok());
        if let Some(mode) = env_val.as_deref().and_then(PolicyEnforcementMode::parse) {
            self.enforcement = mode;
        }
        self
    }

    /// Load a JSON policy file, returning [`UserPolicyConfig::default`] when absent.
    pub fn load_json_file(path: &Path) -> Result<Self, std::io::Error> {
        match std::fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err),
        }
    }
}

/// Request attributes evaluated against [`UserPolicyEngine`].
#[derive(Debug, Clone, Default)]
pub struct PolicyRequest {
    pub app: Option<String>,
    pub origin: Option<String>,
    pub title: Option<String>,
    pub category: String,
    pub action: String,
}

/// Structured evaluation outcome preserving effective decision, raw decision, and rule ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyEvaluation {
    pub decision: PolicyDecision,
    pub raw_decision: PolicyDecision,
    pub enforcement: PolicyEnforcementMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_rule_id: Option<String>,
}

/// Reusable policy evaluator for DCC tools, MCP servers, and CUA actions.
#[derive(Debug, Clone, Default)]
pub struct UserPolicyEngine {
    config: UserPolicyConfig,
}

impl UserPolicyEngine {
    #[must_use]
    pub fn new(config: UserPolicyConfig) -> Self {
        Self { config }
    }

    /// Load a user-owned JSON policy file and apply environment enforcement overrides.
    pub fn from_json_file(path: &Path) -> Result<Self, std::io::Error> {
        Ok(Self::new(
            UserPolicyConfig::load_json_file(path)?.with_env_override(),
        ))
    }

    #[must_use]
    pub fn config(&self) -> &UserPolicyConfig {
        &self.config
    }

    /// Evaluate `req` using the current wall-clock Unix timestamp.
    #[must_use]
    pub fn evaluate_now(&self, req: &PolicyRequest) -> PolicyEvaluation {
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.evaluate(req, now_unix)
    }

    /// Evaluate `req` at an explicit Unix timestamp (seconds).
    #[must_use]
    pub fn evaluate(&self, req: &PolicyRequest, now_unix: u64) -> PolicyEvaluation {
        if self.config.enforcement == PolicyEnforcementMode::Disabled {
            return PolicyEvaluation {
                decision: PolicyDecision::Allow,
                raw_decision: PolicyDecision::Allow,
                enforcement: PolicyEnforcementMode::Disabled,
                matched_rule_id: None,
            };
        }

        let mut matched_rule_id = None;
        let mut raw_decision = self.config.default_decision;

        for rule in &self.config.rules {
            if let Some(exp) = rule.expires_at_unix
                && exp < now_unix
            {
                continue;
            }
            if Self::matches(&rule.matcher, req) {
                matched_rule_id = Some(rule.id.clone());
                raw_decision = rule.decision;
                break;
            }
        }

        let decision = match self.config.enforcement {
            PolicyEnforcementMode::Enforce => raw_decision,
            PolicyEnforcementMode::AuditOnly | PolicyEnforcementMode::Disabled => {
                PolicyDecision::Allow
            }
        };

        PolicyEvaluation {
            decision,
            raw_decision,
            enforcement: self.config.enforcement,
            matched_rule_id,
        }
    }

    fn matches(m: &UserPolicyMatch, req: &PolicyRequest) -> bool {
        if let Some(app) = &m.app {
            match &req.app {
                Some(req_app) if req_app.eq_ignore_ascii_case(app) => {}
                _ => return false,
            }
        }
        if let Some(origin) = &m.origin {
            match &req.origin {
                Some(req_origin)
                    if req_origin.eq_ignore_ascii_case(origin)
                        || req_origin
                            .to_ascii_lowercase()
                            .starts_with(&origin.to_ascii_lowercase()) => {}
                _ => return false,
            }
        }
        if let Some(needle) = &m.title_contains {
            match &req.title {
                Some(title)
                    if title
                        .to_ascii_lowercase()
                        .contains(&needle.to_ascii_lowercase()) => {}
                _ => return false,
            }
        }
        if !m.categories.is_empty()
            && !m
                .categories
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&req.category))
        {
            return false;
        }
        if !m.actions.is_empty()
            && !m
                .actions
                .iter()
                .any(|a| a.eq_ignore_ascii_case(&req.action))
        {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_enforces_ask_and_allows_matching_unexpired_rule() {
        let now = 1_765_000_000;
        let engine = UserPolicyEngine::new(UserPolicyConfig {
            rules: vec![
                UserPolicyRule {
                    id: "expired".to_owned(),
                    matcher: UserPolicyMatch {
                        app: Some("maya".to_owned()),
                        ..Default::default()
                    },
                    decision: PolicyDecision::Allow,
                    expires_at_unix: Some(now - 60),
                    note: None,
                },
                UserPolicyRule {
                    id: "allow-maya-scene".to_owned(),
                    matcher: UserPolicyMatch {
                        app: Some("maya".to_owned()),
                        categories: vec!["dcc_write".to_owned()],
                        actions: vec!["create_sphere".to_owned()],
                        ..Default::default()
                    },
                    decision: PolicyDecision::Allow,
                    expires_at_unix: Some(now + 3600),
                    note: None,
                },
            ],
            ..Default::default()
        });

        let allowed = engine.evaluate(
            &PolicyRequest {
                app: Some("maya".to_owned()),
                category: "dcc_write".to_owned(),
                action: "create_sphere".to_owned(),
                ..Default::default()
            },
            now,
        );
        assert_eq!(allowed.decision, PolicyDecision::Allow);
        assert_eq!(allowed.matched_rule_id.as_deref(), Some("allow-maya-scene"));

        let ask = engine.evaluate(
            &PolicyRequest {
                app: Some("blender".to_owned()),
                category: "dcc_write".to_owned(),
                action: "delete_all".to_owned(),
                ..Default::default()
            },
            now,
        );
        assert_eq!(ask.decision, PolicyDecision::Ask);
    }

    #[test]
    fn audit_only_and_disabled_modes_override_deny() {
        let req = PolicyRequest {
            app: Some("houdini".to_owned()),
            category: "destructive_write".to_owned(),
            action: "clear_hip".to_owned(),
            ..Default::default()
        };

        let audit = UserPolicyEngine::new(UserPolicyConfig {
            enforcement: PolicyEnforcementMode::AuditOnly,
            default_decision: PolicyDecision::Deny,
            ..Default::default()
        })
        .evaluate(&req, 100);
        assert_eq!(audit.decision, PolicyDecision::Allow);
        assert_eq!(audit.raw_decision, PolicyDecision::Deny);

        let disabled = UserPolicyEngine::new(UserPolicyConfig {
            enforcement: PolicyEnforcementMode::Disabled,
            default_decision: PolicyDecision::Deny,
            ..Default::default()
        })
        .evaluate(&req, 100);
        assert_eq!(disabled.decision, PolicyDecision::Allow);
        assert_eq!(
            PolicyEnforcementMode::parse("off"),
            Some(PolicyEnforcementMode::Disabled)
        );
    }
}
