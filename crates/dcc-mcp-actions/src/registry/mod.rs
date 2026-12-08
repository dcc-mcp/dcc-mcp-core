//! ToolRegistry — thread-safe registry for DCC tools.

#[cfg(feature = "python-bindings")]
use pyo3::prelude::*;
#[cfg(feature = "stub-gen")]
use pyo3_stub_gen_derive::gen_stub_pyclass;

#[cfg(feature = "python-bindings")]
use dcc_mcp_pybridge::py_json::json_value_to_pyobject;

use dashmap::DashMap;
use dcc_mcp_models::registry::{Registry, SearchQuery};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dcc_mcp_naming::validate_tool_name;
#[cfg(feature = "python-bindings")]
use dcc_mcp_naming::{DEFAULT_DCC, DEFAULT_VERSION};

/// Default JSON schema for action input/output when none is provided.
///
/// Backed by a [`std::sync::LazyLock`] so the value is allocated at most once
/// per process. Callers that need ownership should `.clone()` the returned
/// reference.
#[cfg(feature = "python-bindings")]
fn default_schema() -> &'static serde_json::Value {
    use std::sync::LazyLock;
    static DEFAULT_SCHEMA: LazyLock<serde_json::Value> =
        LazyLock::new(|| serde_json::json!({"type": "object", "properties": {}}));
    &DEFAULT_SCHEMA
}

mod meta;
#[cfg(feature = "python-bindings")]
mod python;

pub use meta::ToolMeta;

pub(crate) const ANY_DCC: &str = "any";

/// A Skill with no declared DCC gets the serde default `python` scope. Such
/// tools are host-agnostic: embedded hosts such as Blender or Maya must still
/// discover and resolve them. Treat this default scope as universal in scoped
/// lookups; skills that explicitly declare `dcc: python` share the generic
/// Python bucket, which is deliberately visible to every host.
pub(crate) const DEFAULT_DCC_SCOPE: &str = dcc_mcp_naming::DEFAULT_DCC;

/// Universal buckets in precedence order (lowest first): empty/untyped,
/// default `python`, then `any`. A concrete host registration overrides all
/// of them. Listing and name lookup both use this order so `tools/list`,
/// describe and dispatch pick the same same-name variant.
const UNIVERSAL_SCOPES: [&str; 3] = ["", DEFAULT_DCC_SCOPE, ANY_DCC];

/// Thread-safe Action registry.
///
/// Each registry instance is independent, eliminating cross-DCC pollution.
#[cfg_attr(feature = "stub-gen", gen_stub_pyclass)]
#[cfg_attr(
    feature = "python-bindings",
    pyclass(name = "ToolRegistry", from_py_object)
)]
#[derive(Debug, Clone)]
pub struct ToolRegistry {
    /// Main registry: action_name → Arc<ToolMeta>
    actions: Arc<DashMap<String, Arc<ToolMeta>>>,
    /// DCC-specific registry: dcc_name → { action_name → Arc<ToolMeta> }
    dcc_actions: Arc<DashMap<String, DashMap<String, Arc<ToolMeta>>>>,
    /// Skill-specific registry: skill_name → { action_name → Arc<ToolMeta> }
    skill_actions: Arc<DashMap<String, DashMap<String, Arc<ToolMeta>>>>,
    /// Serializes multi-map mutations so the global, DCC and skill indexes
    /// stay consistent when a single action name is touched concurrently.
    /// Reads remain lock-free; only writes take this guard.
    mutation: Arc<parking_lot::Mutex<()>>,
    /// Monotonic mutation counter for lock-free cache/index invalidation.
    generation: Arc<AtomicU64>,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self {
            actions: Arc::new(DashMap::new()),
            dcc_actions: Arc::new(DashMap::new()),
            skill_actions: Arc::new(DashMap::new()),
            mutation: Arc::new(parking_lot::Mutex::new(())),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Current monotonic mutation generation counter.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn bump_generation(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Return `true` if `name` is present in the global action registry.
    #[must_use]
    pub fn contains_action(&self, name: &str) -> bool {
        self.actions.contains_key(name)
    }

    /// Register an action with metadata.
    ///
    /// Invalid MCP tool names are rejected so `tools/list` never emits names
    /// that common clients refuse.
    pub fn register_action(&self, meta: ToolMeta) {
        if let Err(err) = validate_tool_name(&meta.name) {
            tracing::warn!(
                tool_name = %meta.name,
                error = %err,
                "refusing to register action with invalid MCP tool name"
            );
            return;
        }

        // Hold the mutation guard across the global, DCC and skill index
        // updates so two concurrent registrations of the same action name
        // cannot leave a stale ownership entry in a skill bucket.
        let _guard = self.mutation.lock();

        let name = meta.name.clone();
        let dcc = meta.dcc.clone();
        let new_skill = meta.skill_name.clone();
        let arc = Arc::new(meta);

        if let Some(prev) = self.actions.insert(name.clone(), Arc::clone(&arc))
            && prev.skill_name != new_skill
            && let Some(old_skill) = prev.skill_name.as_deref()
        {
            if let Some(skill_map) = self.skill_actions.get(old_skill) {
                skill_map.remove(&name);
            }
            self.skill_actions.remove_if(old_skill, |_, m| m.is_empty());
        }

        self.dcc_actions
            .entry(dcc)
            .or_default()
            .insert(name.clone(), Arc::clone(&arc));

        if let Some(skill) = new_skill {
            self.skill_actions
                .entry(skill)
                .or_default()
                .insert(name, arc);
        }

        self.bump_generation();
    }

    /// Get shared action metadata by name without cloning `ToolMeta`.
    ///
    /// A DCC-specific action wins, followed by `any` and the empty-DCC
    /// (untyped) bucket. Discovery, describe and dispatch all use this same
    /// precedence so a scoped lookup cannot silently fall back to a different
    /// host's same-name action.
    #[must_use]
    pub fn get_action_arc(&self, name: &str, dcc_name: Option<&str>) -> Option<Arc<ToolMeta>> {
        if let Some(dcc) = dcc_name {
            let exact = self
                .dcc_actions
                .get(dcc)
                .and_then(|dcc_map| dcc_map.get(name).map(|r| Arc::clone(r.value())));
            if exact.is_some() {
                return exact;
            }
            // Universal buckets are advertised to every host by
            // `list_actions_arc`; a scoped name lookup must use the same
            // precedence so list, describe and dispatch pick one variant.
            // Iterate from highest to lowest precedence, matching the
            // insert order in `list_actions_arc`.
            for bucket in UNIVERSAL_SCOPES.iter().rev() {
                if let Some(found) = self
                    .dcc_actions
                    .get(*bucket)
                    .and_then(|dcc_map| dcc_map.get(name).map(|r| Arc::clone(r.value())))
                {
                    return Some(found);
                }
            }
            return None;
        }
        self.actions.get(name).map(|r| Arc::clone(r.value()))
    }

    /// Get action metadata by name.
    ///
    /// A DCC-specific action wins over an action registered for `any`.
    #[must_use]
    pub fn get_action(&self, name: &str, dcc_name: Option<&str>) -> Option<ToolMeta> {
        self.get_action_arc(name, dcc_name)
            .map(|arc| (*arc).clone())
    }

    /// List all actions for a DCC, including actions registered for `any`.
    #[must_use]
    pub fn list_actions_for_dcc(&self, dcc_name: &str) -> Vec<String> {
        self.list_actions_arc(Some(dcc_name))
            .into_iter()
            .map(|meta| meta.name.clone())
            .collect()
    }

    /// List all registered DCC names.
    #[must_use]
    pub fn get_all_dccs(&self) -> Vec<String> {
        self.dcc_actions.iter().map(|r| r.key().clone()).collect()
    }

    /// Get all actions as shared `Arc<ToolMeta>` references without deep-cloning.
    ///
    /// A scoped lookup includes universal actions (`any`, untyped and the
    /// default `python` scope); DCC-specific metadata wins when both scopes
    /// contain the same action name.
    #[must_use]
    pub fn list_actions_arc(&self, dcc_name: Option<&str>) -> Vec<Arc<ToolMeta>> {
        if let Some(dcc) = dcc_name {
            let mut actions = HashMap::new();
            // Lowest precedence first: universal actions are visible on
            // every host, then `any`, then the exact DCC host overrides all.
            for bucket in UNIVERSAL_SCOPES {
                if let Some(dcc_map) = self.dcc_actions.get(bucket) {
                    actions.extend(
                        dcc_map
                            .iter()
                            .map(|entry| (entry.key().clone(), Arc::clone(entry.value()))),
                    );
                }
            }
            if dcc != ANY_DCC
                && let Some(dcc_map) = self.dcc_actions.get(dcc)
            {
                actions.extend(
                    dcc_map
                        .iter()
                        .map(|entry| (entry.key().clone(), Arc::clone(entry.value()))),
                );
            }
            return actions.into_values().collect();
        }
        self.actions.iter().map(|r| Arc::clone(r.value())).collect()
    }

    /// Get all actions as metadata list.
    ///
    /// A scoped lookup includes universal actions (`any`, untyped and the
    /// default `python` scope); DCC-specific metadata wins when both scopes
    /// contain the same action name.
    #[must_use]
    pub fn list_actions(&self, dcc_name: Option<&str>) -> Vec<ToolMeta> {
        self.list_actions_arc(dcc_name)
            .into_iter()
            .map(|arc| (*arc).clone())
            .collect()
    }

    /// Search actions by category, tags, and/or DCC name, returning shared handles.
    #[must_use]
    pub fn search_actions_arc(
        &self,
        category: Option<&str>,
        tags: &[&str],
        dcc_name: Option<&str>,
    ) -> Vec<Arc<ToolMeta>> {
        self.list_actions_arc(dcc_name)
            .into_iter()
            .filter(|meta| {
                if let Some(cat) = category
                    && !cat.is_empty()
                    && meta.category != cat
                {
                    return false;
                }
                if !tags.is_empty() {
                    for tag in tags {
                        if !meta.tags.iter().any(|t| t == tag) {
                            return false;
                        }
                    }
                }
                true
            })
            .collect()
    }

    /// Search actions by category, tags, and/or DCC name.
    ///
    /// All provided filters are AND-ed together:
    /// - `category`: exact match (empty string = no category filter)
    /// - `tags`: action must contain **all** listed tags (empty vec = no tag filter)
    /// - `dcc_name`: scoped to a specific DCC (None = all DCCs)
    ///
    /// Returns all matching `ToolMeta` entries.
    ///
    /// # Example
    ///
    /// ```rust
    /// use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
    ///
    /// let reg = ToolRegistry::new();
    /// reg.register_action(ToolMeta {
    ///     name: "create_sphere".into(),
    ///     category: "geometry".into(),
    ///     tags: vec!["create".into(), "mesh".into()],
    ///     dcc: "maya".into(),
    ///     ..Default::default()
    /// });
    ///
    /// // Find all geometry actions with the "create" tag in maya
    /// let results = reg.search_actions(Some("geometry"), &["create"], Some("maya"));
    /// assert_eq!(results.len(), 1);
    /// ```
    #[must_use]
    pub fn search_actions(
        &self,
        category: Option<&str>,
        tags: &[&str],
        dcc_name: Option<&str>,
    ) -> Vec<ToolMeta> {
        self.search_actions_arc(category, tags, dcc_name)
            .into_iter()
            .map(|arc| (*arc).clone())
            .collect()
    }

    /// Count actions matching the given search criteria.
    ///
    /// Convenience wrapper around [`search_actions_arc`](Self::search_actions_arc).
    #[must_use]
    pub fn count_actions(
        &self,
        category: Option<&str>,
        tags: &[&str],
        dcc_name: Option<&str>,
    ) -> usize {
        self.search_actions_arc(category, tags, dcc_name).len()
    }

    /// Get all unique categories registered in the registry.
    ///
    /// Optionally scoped to a specific DCC.
    #[must_use]
    pub fn get_categories(&self, dcc_name: Option<&str>) -> Vec<String> {
        let mut categories: Vec<String> = self
            .list_actions_arc(dcc_name)
            .into_iter()
            .filter(|m| !m.category.is_empty())
            .map(|m| m.category.clone())
            .collect();
        categories.sort();
        categories.dedup();
        categories
    }

    /// Get all unique tags registered in the registry.
    ///
    /// Optionally scoped to a specific DCC.
    #[must_use]
    pub fn get_tags(&self, dcc_name: Option<&str>) -> Vec<String> {
        let mut tags: Vec<String> = self
            .list_actions_arc(dcc_name)
            .into_iter()
            .flat_map(|m| m.tags.clone())
            .collect();
        tags.sort();
        tags.dedup();
        tags
    }

    /// Register multiple actions at once.
    ///
    /// Equivalent to calling [`register_action`](Self::register_action) for each entry,
    /// but avoids repeated lock overhead for large batches.
    pub fn register_batch(&self, metas: impl IntoIterator<Item = ToolMeta>) {
        for meta in metas {
            self.register_action(meta);
        }
    }

    /// Unregister an action by name, optionally scoped to a DCC.
    ///
    /// If `dcc_name` is `None`, removes the action from the global registry AND
    /// from every per-DCC map that contains it.
    ///
    /// If `dcc_name` is `Some`, removes only the per-DCC entry; the global entry
    /// is removed only when no per-DCC map references it any longer.
    ///
    /// Returns `true` if an entry was removed, `false` if the action was not found.
    pub fn unregister(&self, name: &str, dcc_name: Option<&str>) -> bool {
        let _guard = self.mutation.lock();
        self.unregister_inner(name, dcc_name)
    }

    /// Removal implementation; the caller holds the mutation guard so that
    /// selecting a replacement and publishing it stay in the same writer
    /// boundary as removing the current DCC registration.
    fn unregister_inner(&self, name: &str, dcc_name: Option<&str>) -> bool {
        let removed = if let Some(dcc) = dcc_name {
            // Remove from the targeted DCC map only.
            let removed_from_dcc = self
                .dcc_actions
                .get(dcc)
                .and_then(|dcc_map| dcc_map.remove(name).map(|(_, meta)| meta));
            if removed_from_dcc.is_some() {
                self.dcc_actions.remove_if(dcc, |_, m| m.is_empty());
            }
            let Some(removed_meta) = removed_from_dcc else {
                return false;
            };

            // Pick a deterministic surviving entry across remaining DCCs
            // (prefer `ANY_DCC`, else lexicographically smallest DCC key).
            let mut any_candidate: Option<Arc<ToolMeta>> = None;
            let mut best_dcc: Option<(String, Arc<ToolMeta>)> = None;
            for dcc_entry in self.dcc_actions.iter() {
                let dcc_key = dcc_entry.key();
                if let Some(meta_ref) = dcc_entry.value().get(name) {
                    if dcc_key == ANY_DCC {
                        any_candidate = Some(Arc::clone(meta_ref.value()));
                        break;
                    }
                    let candidate_arc = Arc::clone(meta_ref.value());
                    match &best_dcc {
                        Some((best_key, _)) if dcc_key >= best_key => {}
                        _ => best_dcc = Some((dcc_key.clone(), candidate_arc)),
                    }
                }
            }
            let replacement = any_candidate.or_else(|| best_dcc.map(|(_, arc)| arc));

            match replacement {
                None => {
                    let old_skill = self
                        .actions
                        .remove(name)
                        .and_then(|(_, old_meta)| old_meta.skill_name.clone());
                    if let Some(skill) = old_skill.as_deref() {
                        if let Some(skill_map) = self.skill_actions.get(skill) {
                            skill_map.remove(name);
                        }
                        self.skill_actions.remove_if(skill, |_, m| m.is_empty());
                    }
                    if let Some(rem_skill) = removed_meta.skill_name.as_deref()
                        && old_skill.as_deref() != Some(rem_skill)
                    {
                        if let Some(skill_map) = self.skill_actions.get(rem_skill) {
                            skill_map.remove(name);
                        }
                        self.skill_actions.remove_if(rem_skill, |_, m| m.is_empty());
                    }
                }
                Some(next_arc) => {
                    let replaced_old_skill =
                        if let Some(mut global_entry) = self.actions.get_mut(name) {
                            if global_entry.value().dcc == dcc {
                                let prev_skill = global_entry.value().skill_name.clone();
                                *global_entry.value_mut() = Arc::clone(&next_arc);
                                Some(prev_skill)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                    if let Some(old_skill_opt) = replaced_old_skill {
                        if let Some(old_skill) = old_skill_opt.as_deref()
                            && old_skill_opt != next_arc.skill_name
                        {
                            if let Some(skill_map) = self.skill_actions.get(old_skill) {
                                skill_map.remove(name);
                            }
                            self.skill_actions.remove_if(old_skill, |_, m| m.is_empty());
                        }
                        if let Some(next_skill) = next_arc.skill_name.as_deref() {
                            self.skill_actions
                                .entry(next_skill.to_string())
                                .or_default()
                                .insert(name.to_string(), Arc::clone(&next_arc));
                        }
                    }
                }
            }
            true
        } else {
            // Remove from global registry and ALL per-DCC maps.
            let removed_global = self.actions.remove(name);
            if let Some((_, old_meta)) = &removed_global
                && let Some(skill) = old_meta.skill_name.as_deref()
            {
                if let Some(skill_map) = self.skill_actions.get(skill) {
                    skill_map.remove(name);
                }
                self.skill_actions.remove_if(skill, |_, m| m.is_empty());
            }
            let mut removed_any_dcc = false;
            self.dcc_actions.retain(|_, dcc_map| {
                if dcc_map.remove(name).is_some() {
                    removed_any_dcc = true;
                }
                !dcc_map.is_empty()
            });
            removed_global.is_some() || removed_any_dcc
        };
        if removed {
            self.bump_generation();
        }
        removed
    }

    /// List all actions belonging to a specific skill as shared handles.
    #[must_use]
    pub fn list_actions_by_skill_arc(&self, skill_name: &str) -> Vec<Arc<ToolMeta>> {
        self.skill_actions
            .get(skill_name)
            .map(|skill_map| {
                skill_map
                    .iter()
                    .map(|entry| Arc::clone(entry.value()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// List all actions belonging to a specific skill.
    #[must_use]
    pub fn list_actions_by_skill(&self, skill_name: &str) -> Vec<ToolMeta> {
        self.list_actions_by_skill_arc(skill_name)
            .into_iter()
            .map(|arc| (*arc).clone())
            .collect()
    }

    /// Return `true` when the named action has at least one DCC-scoped or
    /// `any`-scoped registration. Empty-DCC (untyped) registrations do not
    /// count as scoped because they are the legacy global fallback.
    #[must_use]
    pub fn has_scoped_action(&self, name: &str) -> bool {
        self.dcc_actions
            .iter()
            .any(|entry| !entry.key().is_empty() && entry.value().contains_key(name))
    }

    /// DCC scopes for which the named skill currently owns an action
    /// registration. Empty-DCC (untyped) registrations are included as `""`.
    ///
    /// The per-DCC map is authoritative: a skill may own a non-global variant
    /// even when another skill owns the global slot for the same name.
    #[must_use]
    pub fn dccs_owned_by_skill(&self, name: &str, skill_name: &str) -> Vec<String> {
        self.dcc_actions
            .iter()
            .filter(|entry| {
                entry
                    .value()
                    .get(name)
                    .is_some_and(|meta| meta.value().skill_name.as_deref() == Some(skill_name))
            })
            .map(|entry| entry.key().clone())
            .collect()
    }

    /// Unregister all actions belonging to a specific skill.
    ///
    /// Returns the number of DCC-scoped registrations removed. Only the
    /// variants owned by this skill are removed; same-name variants owned by
    /// other skills survive, and the global slot is promoted to a surviving
    /// entry when the removed variant was the global owner. Stale skill-index
    /// entries (whose registration now belongs to another skill) are pruned.
    pub fn unregister_skill(&self, skill_name: &str) -> usize {
        let _guard = self.mutation.lock();
        let skill_names: Vec<String> = self
            .skill_actions
            .get(skill_name)
            .map(|skill_map| skill_map.iter().map(|entry| entry.key().clone()).collect())
            .unwrap_or_default();

        // Collect (name, dcc) pairs this skill actually owns by scanning the
        // per-DCC map directly — it stays authoritative even when the skill
        // index is stale.
        let mut owned: Vec<(String, String)> = Vec::new();
        for dcc_entry in self.dcc_actions.iter() {
            let dcc = dcc_entry.key();
            for entry in dcc_entry.value().iter() {
                if entry.value().skill_name.as_deref() == Some(skill_name) {
                    owned.push((entry.key().clone(), dcc.clone()));
                }
            }
        }
        // Names present only in the skill index (no owned DCC entry) are stale
        // and pruned at the end of this function.
        let mut count = 0;
        for (name, dcc) in owned {
            if self.unregister_inner(&name, Some(&dcc)) {
                count += 1;
            }
        }
        // Prune only stale index entries: names this skill no longer owns in
        // any DCC map. An entry still owned by this skill under another DCC
        // must stay, and an entry owned by another skill is never pruned here
        // (unregister_inner already moved it to the new owner).
        let mut pruned_stale = false;
        if let Some(skill_map) = self.skill_actions.get(skill_name) {
            for name in skill_names {
                let still_owned = !self.dccs_owned_by_skill(&name, skill_name).is_empty();
                if !still_owned {
                    pruned_stale |= skill_map.remove(&name).is_some();
                }
            }
        }
        self.skill_actions
            .remove_if(skill_name, |_, m| m.is_empty());
        if pruned_stale {
            self.bump_generation();
        }
        count
    }

    /// Clear all registered actions.
    pub fn reset(&self) {
        let _guard = self.mutation.lock();
        self.actions.clear();
        self.dcc_actions.clear();
        self.skill_actions.clear();
        self.bump_generation();
    }

    /// Get number of registered actions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.actions.len()
    }

    /// Returns `true` if no actions are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    // ── Group / enabled helpers (progressive tool exposure) ──────────────

    /// Set ``enabled`` flag for every action with the given ``group`` value.
    ///
    /// Returns the number of actions whose state changed.
    pub fn set_group_enabled(&self, group: &str, enabled: bool) -> usize {
        let _guard = self.mutation.lock();
        let mut changed = 0;
        // A DCC-scoped entry can change without any global entry changing;
        // track those separately so generation is bumped for any real change.
        let mut scoped_changed = false;
        let mut reused: HashMap<(String, String), Arc<ToolMeta>> = HashMap::new();
        for mut entry in self.actions.iter_mut() {
            if entry.value().group == group && entry.value().enabled != enabled {
                let mut updated = (**entry.value()).clone();
                updated.enabled = enabled;
                let key = (updated.name.clone(), updated.dcc.clone());
                let new_arc = Arc::new(updated);
                reused.insert(key, Arc::clone(&new_arc));
                *entry.value_mut() = new_arc;
                changed += 1;
            }
        }
        for dcc_map in self.dcc_actions.iter() {
            for mut entry in dcc_map.value().iter_mut() {
                if entry.value().group == group && entry.value().enabled != enabled {
                    let key = (entry.value().name.clone(), entry.value().dcc.clone());
                    let new_arc = if let Some(existing) = reused.get(&key) {
                        Arc::clone(existing)
                    } else {
                        let mut updated = (**entry.value()).clone();
                        updated.enabled = enabled;
                        let arc = Arc::new(updated);
                        reused.insert(key, Arc::clone(&arc));
                        arc
                    };
                    *entry.value_mut() = new_arc;
                    scoped_changed = true;
                }
            }
        }
        for skill_map in self.skill_actions.iter() {
            for mut entry in skill_map.value().iter_mut() {
                if entry.value().group == group && entry.value().enabled != enabled {
                    let key = (entry.value().name.clone(), entry.value().dcc.clone());
                    let new_arc = if let Some(existing) = reused.get(&key) {
                        Arc::clone(existing)
                    } else {
                        let mut updated = (**entry.value()).clone();
                        updated.enabled = enabled;
                        Arc::new(updated)
                    };
                    *entry.value_mut() = new_arc;
                    scoped_changed = true;
                }
            }
        }
        if changed > 0 || scoped_changed {
            self.bump_generation();
        }
        changed
    }

    /// Set ``enabled`` for one skill's actions in the named group.
    ///
    /// Group names are only required to be unique within a skill, so callers
    /// targeting a discovered skill must not use [`Self::set_group_enabled`].
    pub fn set_skill_group_enabled(&self, skill_name: &str, group: &str, enabled: bool) -> usize {
        let _guard = self.mutation.lock();
        let mut changed = 0;
        // DCC-scoped entries may change even when the global entry for the
        // skill is not the one in this group; track them for invalidation.
        let mut scoped_changed = false;
        let mut reused: HashMap<(String, String), Arc<ToolMeta>> = HashMap::new();
        if let Some(skill_map) = self.skill_actions.get(skill_name) {
            for mut entry in skill_map.iter_mut() {
                if entry.value().group == group && entry.value().enabled != enabled {
                    let mut updated = (**entry.value()).clone();
                    updated.enabled = enabled;
                    let key = (updated.name.clone(), updated.dcc.clone());
                    let new_arc = Arc::new(updated);
                    reused.insert(key, Arc::clone(&new_arc));
                    *entry.value_mut() = new_arc;
                    changed += 1;
                }
            }
        }
        for ((action_name, dcc), new_arc) in &reused {
            if let Some(mut global_entry) = self.actions.get_mut(action_name)
                && global_entry.value().skill_name.as_deref() == Some(skill_name)
                && global_entry.value().dcc == *dcc
                && global_entry.value().group == group
                && global_entry.value().enabled != enabled
            {
                *global_entry.value_mut() = Arc::clone(new_arc);
            }
        }
        for dcc_map in self.dcc_actions.iter() {
            for mut entry in dcc_map.value().iter_mut() {
                if entry.value().skill_name.as_deref() == Some(skill_name)
                    && entry.value().group == group
                    && entry.value().enabled != enabled
                {
                    let key = (entry.value().name.clone(), entry.value().dcc.clone());
                    let new_arc = if let Some(existing) = reused.get(&key) {
                        Arc::clone(existing)
                    } else {
                        let mut updated = (**entry.value()).clone();
                        updated.enabled = enabled;
                        Arc::new(updated)
                    };
                    *entry.value_mut() = new_arc;
                    scoped_changed = true;
                }
            }
        }
        if changed > 0 || scoped_changed {
            self.bump_generation();
        }
        changed
    }

    /// Enable or disable a single action by name.
    ///
    /// Returns ``true`` if the action existed.
    pub fn set_action_enabled(&self, name: &str, enabled: bool) -> bool {
        // Hold the guard across the global, DCC and skill updates so two
        // toggles for the same action cannot interleave and leave the
        // indexes disagreeing about the enabled state.
        let _guard = self.mutation.lock();
        let mut changed = false;
        let (global_dcc, skill_name, global_new_arc) = {
            let Some(mut entry) = self.actions.get_mut(name) else {
                return false;
            };
            let dcc = entry.value().dcc.clone();
            let sn = entry.value().skill_name.clone();
            let new_arc = if entry.value().enabled != enabled {
                let mut updated = (**entry.value()).clone();
                updated.enabled = enabled;
                let arc = Arc::new(updated);
                *entry.value_mut() = Arc::clone(&arc);
                changed = true;
                Some(arc)
            } else {
                None
            };
            (dcc, sn, new_arc)
        };
        let mut reused: HashMap<String, Arc<ToolMeta>> = HashMap::new();
        if let Some(ref arc) = global_new_arc {
            reused.insert(global_dcc, Arc::clone(arc));
        }
        for dcc_map in self.dcc_actions.iter() {
            if let Some(mut e) = dcc_map.value().get_mut(name)
                && e.value().enabled != enabled
            {
                let entry_dcc = e.value().dcc.clone();
                let new_arc = if let Some(existing) = reused.get(&entry_dcc) {
                    Arc::clone(existing)
                } else {
                    let mut updated = (**e.value()).clone();
                    updated.enabled = enabled;
                    let arc = Arc::new(updated);
                    reused.insert(entry_dcc, Arc::clone(&arc));
                    arc
                };
                *e.value_mut() = new_arc;
                changed = true;
            }
        }
        if let Some(skill) = skill_name.as_deref()
            && let Some(skill_map) = self.skill_actions.get(skill)
            && let Some(mut e) = skill_map.get_mut(name)
            && e.value().enabled != enabled
        {
            let entry_dcc = e.value().dcc.clone();
            let new_arc = if let Some(existing) = reused.get(&entry_dcc) {
                Arc::clone(existing)
            } else {
                let mut updated = (**e.value()).clone();
                updated.enabled = enabled;
                Arc::new(updated)
            };
            *e.value_mut() = new_arc;
            changed = true;
        }
        if changed {
            self.bump_generation();
        }
        true
    }

    /// List actions belonging to a specific group (all DCCs) as shared handles.
    #[must_use]
    pub fn list_actions_in_group_arc(&self, group: &str) -> Vec<Arc<ToolMeta>> {
        self.actions
            .iter()
            .filter(|e| e.value().group == group)
            .map(|e| Arc::clone(e.value()))
            .collect()
    }

    /// List actions belonging to a specific group (all DCCs).
    pub fn list_actions_in_group(&self, group: &str) -> Vec<ToolMeta> {
        self.list_actions_in_group_arc(group)
            .into_iter()
            .map(|arc| (*arc).clone())
            .collect()
    }

    /// List currently enabled actions as shared handles.
    #[must_use]
    pub fn list_actions_enabled_arc(&self, dcc_name: Option<&str>) -> Vec<Arc<ToolMeta>> {
        self.list_actions_arc(dcc_name)
            .into_iter()
            .filter(|m| m.enabled)
            .collect()
    }

    /// List currently enabled actions.
    pub fn list_actions_enabled(&self, dcc_name: Option<&str>) -> Vec<ToolMeta> {
        self.list_actions_enabled_arc(dcc_name)
            .into_iter()
            .map(|arc| (*arc).clone())
            .collect()
    }

    /// Enumerate distinct group names present in the registry.
    pub fn list_groups(&self) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for entry in self.actions.iter() {
            let g = &entry.value().group;
            if !g.is_empty() && !seen.contains(g) {
                seen.push(g.clone());
            }
        }
        seen
    }
}

// ── impl Registry<ToolMeta> ────────────────────────────────────────────────

/// Satisfy the shared [`Registry<ToolMeta>`] contract.
///
/// Delegates to the existing `register_action` / `get_action` / `list_actions`
/// / `unregister` methods so all per-DCC indexing is preserved byte-for-byte.
impl Registry<ToolMeta> for ToolRegistry {
    fn register(&self, entry: ToolMeta) {
        self.register_action(entry);
    }

    fn get(&self, key: &str) -> Option<ToolMeta> {
        self.get_action(key, None)
    }

    fn list(&self) -> Vec<ToolMeta> {
        self.list_actions(None)
    }

    fn remove(&self, key: &str) -> bool {
        self.unregister(key, None)
    }

    fn count(&self) -> usize {
        self.len()
    }

    fn search(&self, query: &SearchQuery) -> Vec<ToolMeta> {
        use dcc_mcp_models::RegistryEntry as _;
        let q = query.query.to_ascii_lowercase();
        let mut results: Vec<ToolMeta> = self
            .actions
            .iter()
            .filter(|e| {
                e.value()
                    .search_tags()
                    .iter()
                    .any(|tag| tag.to_ascii_lowercase().contains(&q))
            })
            .map(|e| (**e.value()).clone())
            .collect();
        if let Some(limit) = query.limit {
            results.truncate(limit);
        }
        results
    }
}

#[cfg(test)]
mod tests;
