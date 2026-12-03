//! Data types for the skill catalog: state, entries, summary, and detail.

use dcc_mcp_models::{
    RegistryEntry, SkillGroup, SkillMetadata, SkillRuntimeReport, SkillRuntimeSummary, SkillScope,
    ToolDeclaration,
};
#[cfg(feature = "stub-gen")]
use pyo3_stub_gen_derive::{gen_stub_pyclass, gen_stub_pymethods};
use serde::Serializer;

// RTK-inspired: compact serialization for tool_names
fn serialize_tool_names<S>(tool_names: &[String], serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let compact = tool_names.join(",");
    serializer.serialize_str(&compact)
}

// ── Skill state ──

/// Load state of a skill in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillState {
    /// Skill discovered but not loaded (tools not registered).
    Discovered,
    /// Skill is discoverable, but one or more declared dependencies
    /// are not present in the catalog yet.
    PendingDeps { missing: Vec<String> },
    /// Skill loaded — tools registered in ToolRegistry.
    Loaded,
    /// Skill failed to load.
    Error(String),
}

impl SkillState {
    pub fn status(&self) -> &'static str {
        match self {
            SkillState::Discovered => "discovered",
            SkillState::PendingDeps { .. } => "pending_deps",
            SkillState::Loaded => "loaded",
            SkillState::Error(_) => "error",
        }
    }

    pub fn missing_dependencies(&self) -> Vec<String> {
        match self {
            SkillState::PendingDeps { missing } => missing.clone(),
            _ => Vec::new(),
        }
    }
}

impl std::fmt::Display for SkillState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SkillState::Discovered => write!(f, "discovered"),
            SkillState::PendingDeps { .. } => write!(f, "pending_deps"),
            SkillState::Loaded => write!(f, "loaded"),
            SkillState::Error(e) => write!(f, "error: {e}"),
        }
    }
}

// ── Skill entry ──

/// A skill entry in the catalog, tracking its metadata and load state.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SkillEntry {
    /// Parsed skill metadata from SKILL.md.
    pub metadata: SkillMetadata,
    /// Current load state.
    pub state: SkillState,
    /// Names of tools registered from this skill (populated on load).
    pub registered_tools: Vec<String>,
    /// Trust level / origin of this skill.
    ///
    /// Set at discovery time based on which search path the skill was found in.
    /// Defaults to `SkillScope::Repo` when not explicitly assigned.
    pub scope: SkillScope,
    /// Where on disk this skill was discovered from. Used as a rank signal
    /// by `search_skills` (issue #1403) so user-managed locations outrank
    /// bundled starter material. Defaults to
    /// [`SkillPathSource::Unknown`](crate::catalog::scoring::SkillPathSource::Unknown)
    /// for backward compatibility when persisted state lacks the field.
    #[serde(default)]
    pub path_source: crate::catalog::scoring::SkillPathSource,
    /// Pre-computed tokenised fields used by candidate selection and ranking.
    /// Computed once at discovery/load time, reused on every search.
    #[serde(default)]
    pub field_tokens: crate::catalog::scoring::FieldTokens,
    /// Pre-computed document length (total token count across all fields).
    #[serde(default)]
    pub doc_len: usize,
    /// Pre-computed flattened ranking tokens passed to `dcc-mcp-gateway-search`.
    /// Computed once at discovery/load time, avoiding per-search clones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranking_tokens: Vec<String>,
    /// Pre-computed optional runtime reports derived outside catalog locks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_reports: Vec<SkillRuntimeReport>,
    /// Pre-computed compact runtime summary derived from `runtime_reports`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_summary: Option<SkillRuntimeSummary>,
}

// ── Summary / Detail types ──

/// Lightweight summary of a skill for search/list results.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "stub-gen", gen_stub_pyclass)]
#[cfg_attr(
    feature = "python-bindings",
    pyo3::pyclass(name = "SkillSummary", get_all, from_py_object)
)]
pub struct SkillSummary {
    pub name: String,
    pub description: String,
    /// Short hint used for keyword search (from SKILL.md `search-hint` field).
    /// Falls back to description if not set in SKILL.md.
    pub search_hint: String,
    pub tags: Vec<String>,
    pub dcc: String,
    pub version: String,
    pub tool_count: usize,
    /// RTK-inspired: compact comma-separated format when serialized to reduce token consumption.
    #[serde(serialize_with = "serialize_tool_names")]
    pub tool_names: Vec<String>,
    pub loaded: bool,
    /// Machine-readable load status: `"discovered"`, `"pending_deps"`,
    /// `"loaded"`, or `"error"`.
    #[serde(default)]
    pub status: String,
    /// Declared dependencies not currently present in the catalog.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_dependencies: Vec<String>,
    /// Trust level / origin scope of this skill (e.g. `"repo"`, `"user"`, `"system"`).
    pub scope: String,
    /// Discovery path source used by the shared ranking policy.
    #[serde(default)]
    pub path_source: String,
    /// `true` when this skill declares `allow_implicit_invocation: false`.
    pub implicit_invocation: bool,
    /// Architectural layer from `metadata.dcc-mcp.layer`
    /// (`"infrastructure"` / `"domain"` / `"example"`).
    /// `None` when the skill does not declare one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    /// Pipeline stage from `metadata.dcc-mcp.stage`. Free-form, owned by
    /// each DCC adapter's vocabulary. `None` when the skill does not
    /// declare one.
    ///
    /// Surfacing this on the summary lets adapters compute "skills in
    /// stage X" queries (and minimal-mode presets) directly from
    /// `list_skills()` / `search_skills()` without having to round-trip
    /// through `get_skill_info()` or maintain an out-of-band hard-coded
    /// shadow table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// Aggregated optional runtime state from `metadata.dcc-mcp.runtimes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<SkillRuntimeSummary>,
}

/// Skill discovery result with the explicit `dcc-cua` routing advice attached
/// (PIP-3702).
///
/// Returned by `SkillCatalog::search_skills_with_fallback`. `hits` is exactly
/// what [`SkillCatalog::search_skills`] would return, so a caller that ignores
/// `fallback` keeps the previous behaviour unchanged.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SkillSearchResult {
    pub hits: Vec<SkillSummary>,
    /// `Some` only when the result set cannot serve the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<dcc_mcp_gateway_search::SearchFallback>,
}

impl SkillSearchResult {
    /// Wrap plain hits with no fallback advice.
    #[must_use]
    pub fn from_hits(hits: Vec<SkillSummary>) -> Self {
        Self {
            hits,
            fallback: None,
        }
    }
}

/// Detailed information about a skill.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SkillDetail {
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search_aliases: Vec<String>,
    pub dcc: String,
    pub version: String,
    pub depends: Vec<String>,
    pub skill_path: String,
    /// Absolute path to the skill's `SKILL.md` file when the catalog can
    /// resolve it from `skill_path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_md_path: Option<String>,
    /// Raw `SKILL.md` markdown content for developer review surfaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
    pub scripts: Vec<String>,
    pub tools: Vec<ToolDeclaration>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<SkillGroup>,
    pub state: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_dependencies: Vec<String>,
    pub registered_tools: Vec<String>,
    /// Trust level / origin scope of this skill.
    pub scope: String,
    /// Whether this skill may be invoked implicitly (without explicit `load_skill`).
    pub implicit_invocation: bool,
    /// Number of declared external dependencies (MCP servers, env vars, binaries).
    pub dependency_count: usize,
    /// Resolved optional runtime state. These reports are derived only from
    /// declarative metadata plus safe env/PATH/module-spec probes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtimes: Vec<SkillRuntimeReport>,
    /// Compact aggregate for discovery/detail consumers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<SkillRuntimeSummary>,
}

impl SkillEntry {
    /// Compute flattened ranking tokens from metadata and field tokens.
    pub fn compute_ranking_tokens(
        metadata: &SkillMetadata,
        fields: &crate::catalog::scoring::FieldTokens,
    ) -> Vec<String> {
        fields
            .hint
            .iter()
            .chain(&fields.tool_names)
            .chain(&fields.tool_aliases)
            .chain(&fields.tool_descriptions)
            .cloned()
            .chain(std::iter::once(metadata.dcc.clone()))
            .collect()
    }

    /// Resolve optional runtime reports and compact summary outside any catalog lock.
    pub fn compute_runtime_state(
        runtimes: &[dcc_mcp_models::SkillRuntimeDescriptor],
    ) -> (Vec<SkillRuntimeReport>, Option<SkillRuntimeSummary>) {
        if runtimes.is_empty() {
            return (Vec::new(), None);
        }
        let reports = dcc_mcp_models::resolve_runtime_reports(runtimes);
        let summary =
            (!reports.is_empty()).then(|| dcc_mcp_models::summarize_runtime_reports(&reports));
        (reports, summary)
    }

    /// Create a new [`SkillEntry`] with pre-computed `field_tokens`,
    /// `doc_len`, `ranking_tokens`, and runtime state derived from metadata.
    ///
    /// Must be called **outside** any `DashMap` / `RwLock` guard because
    /// runtime probing may briefly attach to Python or scan `PATH`.
    pub fn new(
        metadata: SkillMetadata,
        state: SkillState,
        registered_tools: Vec<String>,
        scope: SkillScope,
        path_source: crate::catalog::scoring::SkillPathSource,
    ) -> Self {
        let field_tokens = crate::catalog::scoring::FieldTokens::from_metadata(&metadata);
        let doc_len = field_tokens.doc_len();
        let ranking_tokens = Self::compute_ranking_tokens(&metadata, &field_tokens);
        let (runtime_reports, runtime_summary) = Self::compute_runtime_state(&metadata.runtimes);
        Self {
            metadata,
            state,
            registered_tools,
            scope,
            path_source,
            field_tokens,
            doc_len,
            ranking_tokens,
            runtime_reports,
            runtime_summary,
        }
    }

    /// Re-compute `field_tokens`, `doc_len`, and `ranking_tokens` from the
    /// current `metadata`. Call after any mutation that changes the skill's
    /// searchable text (description, tags, tools, search_aliases, etc.).
    pub fn refresh_tokens(&mut self) {
        self.field_tokens = crate::catalog::scoring::FieldTokens::from_metadata(&self.metadata);
        self.doc_len = self.field_tokens.doc_len();
        self.ranking_tokens = Self::compute_ranking_tokens(&self.metadata, &self.field_tokens);
    }
}

// ── RegistryEntry impl ───────────────────────────────────────────────────────

impl RegistryEntry for SkillEntry {
    /// The stable lookup key is the skill's unique name.
    fn key(&self) -> String {
        self.metadata.name.clone()
    }

    /// Search tokens: name, description, DCC name, and declared tags.
    fn search_tags(&self) -> Vec<String> {
        let mut tags = vec![
            self.metadata.name.clone(),
            self.metadata.description.clone(),
            self.metadata.dcc.clone(),
            self.metadata.search_hint.clone(),
        ];
        tags.extend(self.metadata.tags.iter().cloned());
        tags.extend(self.metadata.search_aliases.iter().cloned());
        tags.retain(|t| !t.is_empty());
        tags
    }
}

// ── Python bindings for summary ──

#[cfg(feature = "python-bindings")]
#[cfg_attr(feature = "stub-gen", gen_stub_pymethods)]
#[pyo3::pymethods]
impl SkillSummary {
    fn __repr__(&self) -> String {
        format!("SkillSummary(name={:?}, loaded={})", self.name, self.loaded)
    }
}
