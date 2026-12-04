//! Cached catalog snapshot and [`SkillCatalog`] adapter (`R1-P1-9`, `R1-P2-7`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use arc_swap::ArcSwap;
use serde_json::Value;

use dcc_mcp_gateway_search::SearchRecord;
use dcc_mcp_models::{
    CallExample, ExecutionMode, NextTools, SkillMetadata, SkillRuntimeSummary,
    SkillToolAnnotations, ThreadAffinity,
};
use dcc_mcp_skills::SkillCatalog;

use super::errors::{ServiceError, ServiceErrorKind};
use super::types::{ProgressiveNextStep, SkillGroupState, SkillListEntry, ToolSlug};
use crate::search_index::{
    merged_search_aliases, normalise_search_values, schema_search_tokens, search_metadata,
};

/// Anything that can enumerate discovered skills.
pub trait SkillCatalogSource: Send + Sync {
    /// Return every registered action, flattened with its owning
    /// skill metadata when available.
    fn list_actions(&self) -> Vec<CatalogAction>;
    /// `true` if the named skill is currently loaded.
    fn is_loaded(&self, skill_name: &str) -> bool;
    /// Optional monotonic version counter for external [`SkillCatalogSource`]
    /// implementations that do not provide [`Self::snapshot`].
    fn catalog_version(&self) -> Option<u64> {
        None
    }
    /// Optional pre-built immutable snapshot for zero-copy O(1) reads.
    fn snapshot(&self) -> Option<Arc<CatalogSnapshot>> {
        None
    }
    /// Optional fast-path snapshot for `/v1/call` and `/v1/context` that does
    /// not depend on unloaded skill group active flags.
    fn snapshot_for_call(&self) -> Option<Arc<CatalogSnapshot>> {
        self.snapshot()
    }
    /// Load one discovered skill and return the registered action names.
    fn load_skill(&self, skill_name: &str) -> Result<Vec<String>, ServiceError> {
        Err(ServiceError::new(
            ServiceErrorKind::BadRequest,
            format!("skill loading is not supported by this catalog source: {skill_name}"),
        ))
    }
    /// Unload one loaded skill and return the number of removed actions.
    fn unload_skill(&self, skill_name: &str) -> Result<usize, ServiceError> {
        Err(ServiceError::new(
            ServiceErrorKind::BadRequest,
            format!("skill unloading is not supported by this catalog source: {skill_name}"),
        ))
    }
}

/// Precomputed lowercased search and lookup fields attached to [`CatalogAction`]
/// inside a cached [`CatalogSnapshot`] (`R1-P2-7`).
#[derive(Debug, Clone, Default)]
pub(crate) struct PrecomputedActionSearch {
    pub(crate) slug_lower: String,
    pub(crate) bare_lower: String,
    pub(crate) dcc_lower: String,
    pub(crate) tags_lower: Vec<String>,
}

impl PrecomputedActionSearch {
    pub(crate) fn from_action(action: &CatalogAction) -> Self {
        let slug_lower = format!(
            "{}.{}.{}",
            action.dcc.to_ascii_lowercase(),
            action.skill_name.to_ascii_lowercase(),
            action.action_name.to_ascii_lowercase()
        );
        let bare_lower = action.action_name.to_ascii_lowercase();
        let dcc_lower = action.dcc.to_ascii_lowercase();
        let tags_lower: Vec<String> = action.tags.iter().map(|t| t.to_ascii_lowercase()).collect();

        Self {
            slug_lower,
            bare_lower,
            dcc_lower,
            tags_lower,
        }
    }
}

/// One flattened (action, skill) pair. Everything the service layer
/// needs to build search hits, describe responses and route call
/// requests.
#[derive(Debug, Clone)]
pub struct CatalogAction {
    pub action_name: String,
    pub skill_name: String,
    pub dcc: String,
    pub description: String,
    pub tags: Vec<String>,
    pub search_aliases: Vec<String>,
    pub search_tokens: Vec<String>,
    pub input_schema: Value,
    pub loaded: bool,
    pub scope: String,
    pub layer: Option<String>,
    pub path_source: String,
    pub annotations: SkillToolAnnotations,
    pub execution: ExecutionMode,
    pub timeout_hint_secs: Option<u32>,
    pub job_strategy: dcc_mcp_models::JobStrategy,
    pub thread_affinity: ThreadAffinity,
    pub enforce_thread_affinity: bool,
    pub available_groups: Vec<SkillGroupState>,
    pub runtime: Option<SkillRuntimeSummary>,
    /// Suggested follow-up tools (`on-success` / `on-failure`). Surfaced at
    /// describe-time so agents can pre-plan recovery steps (issue #1408).
    pub next_tools: NextTools,
    /// Ready-to-copy call examples from `tools.yaml`. Surfaced in
    /// `metadata.dcc.call_examples` at describe-time (PIP-577).
    pub call_examples: Option<Vec<CallExample>>,
    /// Precomputed lowercased fields for zero-alloc `/v1/search` and O(1) lookup.
    pub(crate) precomputed: PrecomputedActionSearch,
}

impl CatalogAction {
    pub(crate) fn ensure_precomputed(&mut self) {
        if self.precomputed.slug_lower.is_empty() {
            self.precomputed = PrecomputedActionSearch::from_action(self);
        }
    }
}

#[derive(Clone)]
struct SkillInfo {
    loaded: bool,
    scope: String,
    runtime: Option<SkillRuntimeSummary>,
    layer: Option<String>,
    path_source: String,
}

impl SearchRecord for CatalogAction {
    fn tool_slug(&self) -> &str {
        &self.action_name
    }
    fn backend_tool(&self) -> &str {
        &self.action_name
    }
    fn summary(&self) -> &str {
        &self.description
    }
    fn skill_name(&self) -> Option<&str> {
        Some(&self.skill_name)
    }
    fn tags(&self) -> &[String] {
        &self.tags
    }
    fn search_tokens(&self) -> &[String] {
        &self.search_tokens
    }
    fn search_aliases(&self) -> &[String] {
        &self.search_aliases
    }
    fn dcc_type(&self) -> &str {
        &self.dcc
    }
    fn instance_id(&self) -> uuid::Uuid {
        uuid::Uuid::nil()
    }
    fn loaded(&self) -> bool {
        self.loaded
    }
    fn rank_layer(&self) -> Option<&str> {
        self.layer.as_deref()
    }
    fn rank_path_source(&self) -> Option<&str> {
        Some(&self.path_source)
    }
    fn rank_scope(&self) -> u8 {
        match self.scope.as_str() {
            "admin" => 4,
            "system" => 3,
            "team" => 2,
            "user" => 1,
            _ => 0,
        }
    }
}

/// Immutable, pre-indexed snapshot of the catalog (`R1-P1-9`).
#[derive(Debug, Default)]
pub struct CatalogSnapshot {
    pub(crate) actions: Vec<CatalogAction>,
    pub(crate) entries: Vec<SkillListEntry>,
    pub(crate) by_slug: HashMap<String, usize>,
    pub(crate) ambiguous_slugs: HashMap<String, Vec<usize>>,
    pub(crate) by_bare_name: HashMap<String, Vec<usize>>,
    pub(crate) loaded_skill_count: usize,
    pub(crate) action_count: usize,
}

impl CatalogSnapshot {
    #[must_use]
    pub fn from_actions(mut actions: Vec<CatalogAction>) -> Self {
        for action in &mut actions {
            action.ensure_precomputed();
        }
        actions.sort_by(|a, b| {
            ToolSlug::build(&a.dcc, &a.skill_name, &a.action_name)
                .0
                .cmp(&ToolSlug::build(&b.dcc, &b.skill_name, &b.action_name).0)
        });

        let mut entries = Vec::with_capacity(actions.len());
        let mut by_slug: HashMap<String, usize> = HashMap::with_capacity(actions.len());
        let mut ambiguous_slugs: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_bare_name: HashMap<String, Vec<usize>> = HashMap::with_capacity(actions.len());
        let mut loaded_skills: HashSet<&str> = HashSet::new();

        for (idx, action) in actions.iter().enumerate() {
            entries.push(action_to_entry_ref(action));
            if action.loaded {
                loaded_skills.insert(action.skill_name.as_str());
            }

            let slug_key = action.precomputed.slug_lower.clone();
            if let Some(ambiguous) = ambiguous_slugs.get_mut(&slug_key) {
                ambiguous.push(idx);
            } else if let Some(prev_idx) = by_slug.insert(slug_key.clone(), idx) {
                by_slug.remove(&slug_key);
                ambiguous_slugs.insert(slug_key, vec![prev_idx, idx]);
            }

            by_bare_name
                .entry(action.precomputed.bare_lower.clone())
                .or_default()
                .push(idx);
        }

        let loaded_skill_count = loaded_skills.len();
        let action_count = actions.len();

        Self {
            actions,
            entries,
            by_slug,
            ambiguous_slugs,
            by_bare_name,
            loaded_skill_count,
            action_count,
        }
    }

    pub(crate) fn resolve_slug_index(&self, slug: &ToolSlug) -> Result<usize, ServiceError> {
        if slug.parts().is_some() {
            let key = slug.0.to_ascii_lowercase();
            if let Some(indices) = self.ambiguous_slugs.get(&key) {
                return Err(ServiceError::new(
                    ServiceErrorKind::Ambiguous,
                    format!("slug '{}' matches {} actions", slug.0, indices.len()),
                )
                .with_candidates(
                    indices
                        .iter()
                        .map(|&idx| self.entries[idx].slug.0.clone())
                        .collect(),
                ));
            }
            if let Some(&idx) = self.by_slug.get(&key) {
                return Ok(idx);
            }
            return Err(ServiceError::new(
                ServiceErrorKind::UnknownSlug,
                format!("no action registered for slug '{}'", slug.0),
            )
            .with_hint("call /v1/search to list available tools"));
        }

        let key = slug.0.to_ascii_lowercase();
        match self.by_bare_name.get(&key) {
            Some(indices) if indices.len() == 1 => Ok(indices[0]),
            None => Err(ServiceError::new(
                ServiceErrorKind::BadRequest,
                format!(
                    "invalid tool slug '{}' — expected '<dcc>.<skill>.<action>' or bare action name",
                    slug.0
                ),
            )),
            Some(indices) => Err(ServiceError::new(
                ServiceErrorKind::Ambiguous,
                format!(
                    "bare action name '{}' is ambiguous across {} registered actions; \
                     use the full '<dcc>.<skill>.<action>' slug",
                    slug.0,
                    indices.len()
                ),
            )
            .with_candidates(
                indices
                    .iter()
                    .map(|&idx| self.entries[idx].slug.0.clone())
                    .collect(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CatalogCacheKey {
    registry_generation: u64,
    catalog_len: usize,
    loaded_count: usize,
    local_generation: u64,
    groups_hash: u64,
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn hash_str(s: &str, seed: u64) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64 ^ seed;
    for &b in s.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    splitmix64(h)
}

fn compute_groups_hash(catalog: &SkillCatalog) -> u64 {
    let mut acc: u64 = 0;
    for (skill, group, active) in catalog.list_groups() {
        let h_skill = hash_str(&skill, 0x1111_2222_3333_4444);
        let h_group = hash_str(&group, 0x5555_6666_7777_8888);
        let active_mix = if active {
            0x9e37_79b9_7f4a_7c15_u64
        } else {
            0x517c_c1b7_2722_0a95_u64
        };
        let item = splitmix64(h_skill ^ h_group.rotate_left(17) ^ active_mix);
        acc = acc.wrapping_add(item);
    }
    acc
}

struct CachedCatalogSnapshot {
    initialized: bool,
    key: CatalogCacheKey,
    snapshot: Arc<CatalogSnapshot>,
}

/// Wraps [`SkillCatalog`] with an `ArcSwap`-cached [`CatalogSnapshot`]. Thread-safe clone.
#[derive(Clone)]
pub struct CatalogSource {
    catalog: Arc<SkillCatalog>,
    /// Per-process set of `(skill, tool)` pairs for which
    /// `generate_input_schema` already emitted a fallback warning.
    /// Prevents the same warning from repeating on every request.
    schema_warned: Arc<parking_lot::Mutex<HashSet<(String, String)>>>,
    cache: Arc<ArcSwap<CachedCatalogSnapshot>>,
    rebuild_lock: Arc<parking_lot::Mutex<()>>,
    local_generation: Arc<AtomicU64>,
}

impl CatalogSource {
    pub fn new(catalog: Arc<SkillCatalog>) -> Self {
        Self::with_generation(catalog, Arc::new(AtomicU64::new(0)))
    }

    /// Construct a [`CatalogSource`] sharing an external generation counter so
    /// server-level operations (`rediscover`, MCP hooks) can invalidate it in O(1).
    pub fn with_generation(catalog: Arc<SkillCatalog>, local_generation: Arc<AtomicU64>) -> Self {
        let initial = CachedCatalogSnapshot {
            initialized: false,
            key: CatalogCacheKey {
                registry_generation: 0,
                catalog_len: 0,
                loaded_count: 0,
                local_generation: 0,
                groups_hash: 0,
            },
            snapshot: Arc::new(CatalogSnapshot::default()),
        };
        Self {
            catalog,
            schema_warned: Arc::new(parking_lot::Mutex::new(HashSet::new())),
            cache: Arc::new(ArcSwap::from_pointee(initial)),
            rebuild_lock: Arc::new(parking_lot::Mutex::new(())),
            local_generation,
        }
    }

    /// Return the shared local generation counter backing this [`CatalogSource`].
    #[must_use]
    pub fn generation_counter(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.local_generation)
    }

    /// Force the next snapshot read to rebuild.
    ///
    /// Call `invalidate()` if an unloaded skill's metadata is updated in place
    /// via `SkillCatalog::rediscover()` without changing `catalog.len()`,
    /// `loaded_count()`, or `ToolRegistry`.
    pub fn invalidate(&self) {
        self.local_generation.fetch_add(1, Ordering::AcqRel);
    }

    fn cache_key(&self) -> CatalogCacheKey {
        CatalogCacheKey {
            registry_generation: self.catalog.registry().generation(),
            catalog_len: self.catalog.len(),
            loaded_count: self.catalog.loaded_count(),
            local_generation: self.local_generation.load(Ordering::Acquire),
            groups_hash: compute_groups_hash(&self.catalog),
        }
    }

    /// O(1) cache-hit fast path for callers (`/v1/call`, `/v1/context`) that do
    /// not inspect unloaded skill `available_groups` state. Falls back to
    /// [`Self::snapshot`] on any cache miss.
    pub fn snapshot_fast(&self) -> Arc<CatalogSnapshot> {
        let reg_gen = self.catalog.registry().generation();
        let cat_len = self.catalog.len();
        let loaded = self.catalog.loaded_count();
        let local_gen = self.local_generation.load(Ordering::Acquire);
        let cached = self.cache.load();
        if cached.initialized
            && cached.key.registry_generation == reg_gen
            && cached.key.catalog_len == cat_len
            && cached.key.loaded_count == loaded
            && cached.key.local_generation == local_gen
        {
            return Arc::clone(&cached.snapshot);
        }
        self.snapshot()
    }

    /// Return a cached immutable [`CatalogSnapshot`], rebuilding only when the
    /// underlying catalog or tool registry generation changes.
    pub fn snapshot(&self) -> Arc<CatalogSnapshot> {
        let key = self.cache_key();
        let cached = self.cache.load();
        if cached.initialized && cached.key == key {
            return Arc::clone(&cached.snapshot);
        }

        let _guard = self.rebuild_lock.lock();
        let key_before = self.cache_key();
        let cached = self.cache.load();
        if cached.initialized && cached.key == key_before {
            return Arc::clone(&cached.snapshot);
        }

        let rebuilt = Arc::new(self.build_snapshot());
        self.cache.store(Arc::new(CachedCatalogSnapshot {
            initialized: true,
            key: key_before,
            snapshot: Arc::clone(&rebuilt),
        }));
        rebuilt
    }

    fn build_snapshot(&self) -> CatalogSnapshot {
        let mut out: Vec<CatalogAction> = Vec::new();
        let registry = self.catalog.registry();
        let mut seen: HashSet<String> = HashSet::new();

        // Single-pass summary + in-memory SkillMetadata reads (zero disk SKILL.md I/O
        // and zero redundant runtime probing).
        let summaries = self.catalog.list_skills(None);
        let mut skill_info: HashMap<String, SkillInfo> = HashMap::with_capacity(summaries.len());
        let mut skill_meta_by_name: HashMap<String, SkillMetadata> =
            HashMap::with_capacity(summaries.len());
        for s in &summaries {
            skill_info.insert(
                s.name.clone(),
                SkillInfo {
                    loaded: s.loaded,
                    scope: s.scope.clone(),
                    runtime: s.runtime.clone(),
                    layer: s.layer.clone(),
                    path_source: s.path_source.clone(),
                },
            );
            if let Some(meta) = self.catalog.get_skill(&s.name) {
                skill_meta_by_name.insert(s.name.clone(), meta);
            }
        }

        let mut active_groups: HashMap<(String, String), bool> = HashMap::new();
        for (skill, group, active) in self.catalog.list_groups() {
            active_groups.insert((skill, group), active);
        }

        let mut groups_by_skill: HashMap<String, Vec<SkillGroupState>> =
            HashMap::with_capacity(skill_meta_by_name.len());
        for (skill_name, meta) in &skill_meta_by_name {
            let groups = meta
                .groups
                .iter()
                .filter(|group| !group.name.is_empty())
                .map(|group| SkillGroupState {
                    name: group.name.clone(),
                    description: group.description.clone(),
                    tools: group.tools.clone(),
                    default_active: group.default_active,
                    active: active_groups
                        .get(&(meta.name.clone(), group.name.clone()))
                        .copied(),
                })
                .collect::<Vec<_>>();
            if !groups.is_empty() {
                groups_by_skill.insert(skill_name.clone(), groups);
            }
        }

        for meta in registry.list_actions_arc(None) {
            let skill_name = meta
                .skill_name
                .clone()
                .unwrap_or_else(|| "core".to_string());
            let info = meta
                .skill_name
                .as_ref()
                .and_then(|name| skill_info.get(name).cloned())
                .unwrap_or_else(|| SkillInfo {
                    loaded: true,
                    scope: "core".to_string(),
                    runtime: None,
                    layer: None,
                    path_source: "unknown".to_string(),
                });
            seen.insert(meta.name.clone());
            let search_tokens = schema_search_tokens(&meta.input_schema);
            let call_examples = skill_meta_by_name.get(&skill_name).and_then(|sm| {
                sm.tools
                    .iter()
                    .find(|t| catalog_action_name(&sm.name, t) == meta.name)
                    .and_then(|t| t.call_examples.clone())
            });
            let mut action = CatalogAction {
                action_name: meta.name.clone(),
                skill_name: skill_name.clone(),
                dcc: meta.dcc.clone(),
                description: meta.description.clone(),
                tags: meta.tags.clone(),
                search_aliases: normalise_search_values(meta.search_aliases.clone(), 24),
                search_tokens,
                input_schema: meta.input_schema.clone(),
                loaded: info.loaded,
                scope: info.scope,
                layer: info.layer,
                path_source: info.path_source,
                annotations: meta.annotations.clone(),
                execution: meta.execution,
                timeout_hint_secs: meta.timeout_hint_secs,
                job_strategy: meta.job_strategy,
                thread_affinity: meta.thread_affinity,
                enforce_thread_affinity: meta.enforce_thread_affinity,
                available_groups: groups_by_skill
                    .get(&skill_name)
                    .cloned()
                    .unwrap_or_default(),
                runtime: info.runtime,
                next_tools: meta.next_tools.clone(),
                call_examples,
                precomputed: PrecomputedActionSearch::default(),
            };
            action.ensure_precomputed();
            out.push(action);
        }

        // Discovered-but-unloaded skills: expose tools.yaml declarations.
        for summary in summaries {
            if summary.loaded || self.catalog.is_loaded(&summary.name) {
                continue;
            }
            let Some(skill_meta) = skill_meta_by_name.get(&summary.name) else {
                continue;
            };
            for tool_decl in &skill_meta.tools {
                let action_name = catalog_action_name(&skill_meta.name, tool_decl);
                if !seen.insert(action_name.clone()) {
                    continue;
                }
                let description = if tool_decl.description.is_empty() {
                    format!("[{}] {}", skill_meta.name, skill_meta.description)
                } else {
                    tool_decl.description.clone()
                };
                let input_schema = if tool_decl.input_schema.is_null() {
                    let skill_path = std::path::Path::new(&skill_meta.skill_path);
                    let script_path = dcc_mcp_skills::catalog::resolve_tool_script(
                        tool_decl,
                        &skill_meta.scripts,
                        skill_path,
                    );
                    if let Some(ref sp) = script_path {
                        dcc_mcp_skills::catalog::schema_gen::generate_input_schema_if_enabled(
                            sp, None,
                        )
                        .unwrap_or_else(|| {
                            if dcc_mcp_skills::catalog::schema_gen::schema_introspection_enabled() {
                                let key = (skill_meta.name.clone(), tool_decl.name.clone());
                                let mut warned = self.schema_warned.lock();
                                if warned.insert(key) {
                                    tracing::warn!(
                                        "Schema generation failed for '{}.{}', using fallback",
                                        skill_meta.name,
                                        tool_decl.name
                                    );
                                }
                            }
                            serde_json::json!({"type": "object"})
                        })
                    } else {
                        serde_json::json!({"type": "object"})
                    }
                } else {
                    tool_decl.input_schema.clone()
                };
                let search_aliases =
                    merged_search_aliases(&skill_meta.search_aliases, &tool_decl.search_aliases);
                let search_tokens = schema_search_tokens(&input_schema);
                let mut action = CatalogAction {
                    action_name,
                    skill_name: skill_meta.name.clone(),
                    dcc: skill_meta.dcc.clone(),
                    description,
                    tags: skill_meta.tags.clone(),
                    search_aliases,
                    search_tokens,
                    input_schema,
                    loaded: false,
                    scope: summary.scope.clone(),
                    layer: summary.layer.clone(),
                    path_source: summary.path_source.clone(),
                    annotations: tool_decl.annotations.clone(),
                    execution: tool_decl.execution,
                    timeout_hint_secs: tool_decl.timeout_hint_secs,
                    job_strategy: tool_decl.job_strategy,
                    thread_affinity: tool_decl.thread_affinity,
                    enforce_thread_affinity: tool_decl.enforce_thread_affinity,
                    available_groups: groups_by_skill
                        .get(&skill_meta.name)
                        .cloned()
                        .unwrap_or_default(),
                    runtime: summary.runtime.clone(),
                    next_tools: tool_decl.next_tools.clone(),
                    call_examples: tool_decl.call_examples.clone(),
                    precomputed: PrecomputedActionSearch::default(),
                };
                action.ensure_precomputed();
                out.push(action);
            }
        }
        CatalogSnapshot::from_actions(out)
    }
}

/// Build the dispatcher action name for a skill tool declaration.
///
/// Mirrors [`SkillCatalog::load_skill`] naming so `/v1/search` and
/// `/v1/describe` stay aligned with the name used after `load_skill`.
fn catalog_action_name(skill_name: &str, tool_decl: &dcc_mcp_models::ToolDeclaration) -> String {
    if tool_decl.name.contains("__") {
        return tool_decl.name.clone();
    }
    let skill_base = skill_name.replace('-', "_");
    format!("{}__{}", skill_base, tool_decl.name.replace('-', "_"))
}

impl SkillCatalogSource for CatalogSource {
    fn list_actions(&self) -> Vec<CatalogAction> {
        self.snapshot().actions.clone()
    }

    fn snapshot(&self) -> Option<Arc<CatalogSnapshot>> {
        Some(CatalogSource::snapshot(self))
    }

    fn snapshot_for_call(&self) -> Option<Arc<CatalogSnapshot>> {
        Some(CatalogSource::snapshot_fast(self))
    }

    fn is_loaded(&self, skill_name: &str) -> bool {
        self.catalog.is_loaded(skill_name)
    }

    fn load_skill(&self, skill_name: &str) -> Result<Vec<String>, ServiceError> {
        let res = self.catalog.load_skill(skill_name).map_err(|message| {
            ServiceError::new(ServiceErrorKind::NotFound, message)
                .with_hint("call /v1/search with loaded_only=false to discover loadable skills")
        });
        if res.is_ok() {
            self.invalidate();
        }
        res
    }

    fn unload_skill(&self, skill_name: &str) -> Result<usize, ServiceError> {
        let res = self.catalog.unload_skill(skill_name).map_err(|message| {
            ServiceError::new(ServiceErrorKind::NotFound, message)
                .with_hint("call /v1/skills to list currently loaded skills")
        });
        if res.is_ok() {
            self.invalidate();
        }
        res
    }
}

pub(crate) fn action_to_entry_ref(a: &CatalogAction) -> SkillListEntry {
    let summary = truncate(&a.description, 180);
    let next_step = if a.loaded {
        None
    } else {
        Some(ProgressiveNextStep {
            action: "load_skill".to_string(),
            arguments: serde_json::json!({
                "skill_name": a.skill_name.clone(),
                "dcc": a.dcc.clone(),
            }),
        })
    };
    let has_schema = a
        .input_schema
        .as_object()
        .map(|obj| {
            let props_ok = obj
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|p| !p.is_empty());
            let required_ok = obj
                .get("required")
                .and_then(Value::as_array)
                .is_some_and(|r| !r.is_empty());
            props_ok || required_ok
        })
        .unwrap_or(false);
    let annotations = safety_annotations(&a.annotations);
    let metadata = search_metadata(a);
    SkillListEntry {
        slug: ToolSlug::build(&a.dcc, &a.skill_name, &a.action_name),
        skill: a.skill_name.clone(),
        action: a.action_name.clone(),
        dcc: a.dcc.clone(),
        summary,
        loaded: a.loaded,
        has_schema,
        scope: a.scope.clone(),
        annotations,
        metadata,
        available_groups: a.available_groups.clone(),
        next_step,
    }
}

pub(crate) fn safety_annotations(annotations: &SkillToolAnnotations) -> Option<Value> {
    let mut out = serde_json::Map::new();
    if let Some(title) = &annotations.title {
        out.insert("title".to_string(), Value::String(title.clone()));
    }
    if let Some(read_only) = annotations.read_only_hint {
        out.insert("readOnlyHint".to_string(), Value::Bool(read_only));
    }
    if let Some(destructive) = annotations.destructive_hint {
        out.insert("destructiveHint".to_string(), Value::Bool(destructive));
    }
    if let Some(idempotent) = annotations.idempotent_hint {
        out.insert("idempotentHint".to_string(), Value::Bool(idempotent));
    }
    if let Some(open_world) = annotations.open_world_hint {
        out.insert("openWorldHint".to_string(), Value::Bool(open_world));
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    s.chars().take(n).collect::<String>() + "…"
}
