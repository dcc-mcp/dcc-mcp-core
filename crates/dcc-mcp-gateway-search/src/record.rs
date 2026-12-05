//! Minimal record surface consumed by ranking — implement for your index row type.

use uuid::Uuid;

/// Precomputed lowercased strings and tokens for fast zero-allocation search scoring.
#[derive(Debug, Clone)]
pub struct PrecomputedSearchFields {
    /// Lowercased `backend_tool`.
    pub backend_tool_lower: String,
    /// Camel/snake/punct-split lowercased tokens of `backend_tool`.
    pub backend_tool_tokens: Vec<String>,
    /// Lowercased `summary`.
    pub summary_lower: String,
    /// Camel/snake/punct-split lowercased tokens of `summary`.
    pub summary_tokens: Vec<String>,
    /// Lowercased `skill_name`, if present.
    pub skill_name_lower: Option<String>,
    /// Lowercased `tags`.
    pub tags_lower: Vec<String>,
    /// Lowercased joined alias tokens (`search_aliases` + `alias:` search tokens).
    pub alias_tokens_joined_lower: String,
    /// Split lowercased tokens of joined alias tokens.
    pub alias_tokens_split: Vec<String>,
    /// Lowercased joined schema tokens (`schema:` / `required:` search tokens).
    pub schema_tokens_joined_lower: String,
    /// Split lowercased tokens of joined schema tokens.
    pub schema_tokens_split: Vec<String>,
    /// Lowercased joined generic search tokens.
    pub generic_tokens_joined_lower: String,
    /// Split lowercased tokens of joined generic search tokens.
    pub generic_tokens_split: Vec<String>,
    /// Pre-joined lowercased multi-word haystack for relaxed matching.
    pub haystack_lower: String,
    /// Alphanumeric-split lowercased tokens of `haystack_lower`.
    pub haystack_tokens: Vec<String>,
    /// Precomputed `is_meta_tool(backend_tool)`.
    pub is_meta_tool: bool,
    /// Precomputed `tool_role == Some("escape_hatch")`.
    pub is_escape_hatch: bool,
}

impl PrecomputedSearchFields {
    /// Precompute normalized search fields for `record`.
    #[must_use]
    pub fn from_record<R: SearchRecord + ?Sized>(record: &R) -> Self {
        let backend_tool_lower = record.backend_tool().to_ascii_lowercase();
        let backend_tool_tokens = tokenize_search_terms(record.backend_tool());
        let summary_lower = record.summary().to_ascii_lowercase();
        let summary_tokens = tokenize_search_terms(record.summary());
        let skill_name_lower = record.skill_name().map(str::to_ascii_lowercase);
        let tags_lower: Vec<String> = record
            .tags()
            .iter()
            .map(|t| t.to_ascii_lowercase())
            .collect();

        let mut alias_tokens = record.search_aliases().join(" ");
        let prefixed_aliases = join_stripped_tokens(
            record
                .search_tokens()
                .iter()
                .filter(|t| t.starts_with("alias:")),
        );
        if !prefixed_aliases.is_empty() {
            if !alias_tokens.is_empty() {
                alias_tokens.push(' ');
            }
            alias_tokens.push_str(&prefixed_aliases);
        }
        let alias_tokens_joined_lower = alias_tokens.to_ascii_lowercase();
        let alias_tokens_split = tokenize_search_terms(&alias_tokens);

        let schema_tokens = join_stripped_tokens(
            record
                .search_tokens()
                .iter()
                .filter(|t| t.starts_with("schema:") || t.starts_with("required:")),
        );
        let schema_tokens_joined_lower = schema_tokens.to_ascii_lowercase();
        let schema_tokens_split = tokenize_search_terms(&schema_tokens);

        let generic_tokens = join_stripped_tokens(record.search_tokens().iter().filter(|t| {
            !t.starts_with("alias:") && !t.starts_with("schema:") && !t.starts_with("required:")
        }));
        let generic_tokens_joined_lower = generic_tokens.to_ascii_lowercase();
        let generic_tokens_split = tokenize_search_terms(&generic_tokens);

        let mut haystack_lower = String::with_capacity(
            backend_tool_lower.len() + summary_lower.len() + tags_lower.len() * 8 + 32,
        );
        haystack_lower.push_str(&backend_tool_lower);
        haystack_lower.push(' ');
        haystack_lower.push_str(&summary_lower);
        if let Some(s) = &skill_name_lower {
            haystack_lower.push(' ');
            haystack_lower.push_str(s);
        }
        for t in &tags_lower {
            haystack_lower.push(' ');
            haystack_lower.push_str(t);
        }
        for t in record.search_tokens() {
            haystack_lower.push(' ');
            haystack_lower.push_str(&strip_token_prefix(t).to_ascii_lowercase());
        }
        for alias in record.search_aliases() {
            haystack_lower.push(' ');
            haystack_lower.push_str(&alias.to_ascii_lowercase());
        }
        let haystack_tokens: Vec<String> = haystack_lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        let is_meta_tool = is_meta_tool_lower(&backend_tool_lower);
        let is_escape_hatch = record
            .tool_role()
            .is_some_and(|role| role == "escape_hatch");

        Self {
            backend_tool_lower,
            backend_tool_tokens,
            summary_lower,
            summary_tokens,
            skill_name_lower,
            tags_lower,
            alias_tokens_joined_lower,
            alias_tokens_split,
            schema_tokens_joined_lower,
            schema_tokens_split,
            generic_tokens_joined_lower,
            generic_tokens_split,
            haystack_lower,
            haystack_tokens,
            is_meta_tool,
            is_escape_hatch,
        }
    }
}

pub(crate) fn strip_token_prefix(token: &str) -> &str {
    token
        .strip_prefix("alias:")
        .or_else(|| token.strip_prefix("schema:"))
        .or_else(|| token.strip_prefix("required:"))
        .unwrap_or(token)
}

pub(crate) fn join_stripped_tokens<'a>(tokens: impl Iterator<Item = &'a String>) -> String {
    let mut out = String::new();
    for token in tokens {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(strip_token_prefix(token));
    }
    out
}

pub(crate) fn tokenize_search_terms(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;

    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            if prev_lower && ch.is_ascii_uppercase() && !current.is_empty() {
                tokens.push(current.to_ascii_lowercase());
                current.clear();
            }
            current.push(ch);
            prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        } else {
            if !current.is_empty() {
                tokens.push(current.to_ascii_lowercase());
                current.clear();
            }
            prev_lower = false;
        }
    }

    if !current.is_empty() {
        tokens.push(current.to_ascii_lowercase());
    }

    tokens
}

pub(crate) fn is_meta_tool_lower(lower: &str) -> bool {
    if lower == "project_resume" || lower == "project_checkpoint" {
        return true;
    }
    if lower.starts_with("recipes__") {
        return true;
    }
    if lower.starts_with("diagnostics__") {
        return true;
    }
    if lower == "dcc_capability_manifest" {
        return true;
    }
    false
}

/// Fields required to score and filter a capability row.
///
/// Implement this on your gateway index record type (for example
/// `dcc_mcp_gateway_core::capability::CapabilityRecord`) in the crate that
/// owns that type.
pub trait SearchRecord {
    /// Client-visible slug (tie-breaker ordering).
    fn tool_slug(&self) -> &str;
    /// Backend `tools/call` name.
    fn backend_tool(&self) -> &str;
    /// One-line description.
    fn summary(&self) -> &str;
    /// Owning skill, if any.
    fn skill_name(&self) -> Option<&str>;
    /// Free-form tags.
    fn tags(&self) -> &[String];
    /// Bounded internal search-only tokens, such as aliases or schema terms.
    fn search_tokens(&self) -> &[String] {
        &[]
    }
    /// Search aliases kept separate from schema/generic tokens.
    fn search_aliases(&self) -> &[String] {
        &[]
    }
    /// DCC bucket (`maya`, `blender`, …).
    fn dcc_type(&self) -> &str;
    /// Owning instance id.
    fn instance_id(&self) -> Uuid;
    /// Whether the skill is loaded on the backend.
    fn loaded(&self) -> bool;
    /// Registered instance this record is linked to without being owned by
    /// it (for example a vendor-native MCP tool federated next to the
    /// adapter instance that reported the same bridge). Instance filters
    /// match either the owning or the linked instance.
    ///
    /// Defaults to `None` so existing implementations stay valid.
    fn linked_instance_id(&self) -> Option<Uuid> {
        None
    }
    /// Tool semantic role label propagated from `ToolDeclaration::tool_role`
    /// (issues #1335, #1325).  Returning `Some("escape_hatch")` lets the
    /// ranker demote generic-scripting fallbacks below typed alternatives.
    ///
    /// Defaults to `None` so existing implementations stay valid.
    fn tool_role(&self) -> Option<&str> {
        None
    }
    /// Coarse risk label (`low`, `medium`, `high`, `host_script_execution`)
    /// propagated from `ToolDeclaration::risk`.
    ///
    /// Defaults to `None` so existing implementations stay valid.
    fn risk(&self) -> Option<&str> {
        None
    }
    /// Architectural skill layer used by the shared rank policy.
    fn rank_layer(&self) -> Option<&str> {
        None
    }
    /// Discovery path source used by the shared rank policy.
    fn rank_path_source(&self) -> Option<&str> {
        None
    }
    /// Stable scope precedence used after score ties.
    fn rank_scope(&self) -> u8 {
        0
    }
    /// Number of executable interfaces this row exposes — the entries a
    /// caller can actually invoke (`tools.yaml` rows / tool declarations).
    ///
    /// `Some(0)` means the row is documentation-only: it can match text but
    /// there is nothing to call. `None` means this row type does not model
    /// tool counts.
    ///
    /// The [`crate::policy::FallbackTrigger::NoExecutableInterface`] trigger
    /// only fires on `Some(0)`. `None` is treated as *having* an interface,
    /// because absence of evidence is not evidence of absence and guessing
    /// otherwise would fire the fallback on every row type that simply does
    /// not track tools.
    fn executable_interface_count(&self) -> Option<usize> {
        None
    }
    /// Optional precomputed normalized search fields.
    ///
    /// Implementers that cache [`PrecomputedSearchFields`] on index construction
    /// allow the search ranker and filter pass to avoid per-query string
    /// lowercasing and tokenization.
    fn precomputed(&self) -> Option<&PrecomputedSearchFields> {
        None
    }
}
