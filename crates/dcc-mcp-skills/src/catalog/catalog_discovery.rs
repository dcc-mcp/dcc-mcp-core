use super::*;
use crate::resolver::ResolveError;
use std::path::Path;

fn dependency_state_for(
    metadata: &SkillMetadata,
    names: &std::collections::HashSet<String>,
) -> SkillState {
    let missing: Vec<String> = metadata
        .depends
        .iter()
        .filter(|dep| !names.contains(dep.as_str()))
        .cloned()
        .collect();
    if missing.is_empty() {
        SkillState::Discovered
    } else {
        SkillState::PendingDeps { missing }
    }
}

impl SkillCatalog {
    // ── dcc_type shard helpers ──

    /// Insert a skill name into the per-dcc shard for its dcc type.
    pub(crate) fn shard_insert(&self, name: &str, dcc: &str) {
        let key = dcc.to_ascii_lowercase();
        self.dcc_shards
            .entry(key)
            .or_default()
            .insert(name.to_string());
    }

    /// Remove a skill name from the per-dcc shard for its dcc type.
    pub(crate) fn shard_remove(&self, name: &str, dcc: &str) {
        let key = dcc.to_ascii_lowercase();
        if let Some(shard) = self.dcc_shards.get(&key) {
            shard.remove(name);
        }
        self.dcc_shards.remove_if(&key, |_, shard| shard.is_empty());
    }

    /// Move a skill name from an old dcc shard to a new one (used on
    /// metadata update / rediscover).
    pub(crate) fn shard_move(&self, name: &str, old_dcc: &str, new_dcc: &str) {
        if old_dcc.eq_ignore_ascii_case(new_dcc) {
            return;
        }
        self.shard_remove(name, old_dcc);
        self.shard_insert(name, new_dcc);
    }

    /// Rebuild all dcc shards from the current entries. Used when
    /// initialising or repairing consistency.
    #[allow(dead_code)]
    pub(crate) fn shard_rebuild_all(&self) {
        let _state_guard = self.load_state_lock.lock();
        let pairs: Vec<(String, String)> = self
            .entries
            .iter()
            .map(|entry| {
                let e = entry.value();
                (e.metadata.name.clone(), e.metadata.dcc.clone())
            })
            .collect();
        self.dcc_shards.clear();
        for (name, dcc) in pairs {
            self.shard_insert(&name, &dcc);
        }
    }

    // ── dependency & runtime state ──

    pub(crate) fn refresh_dependency_states(&self) {
        let names: std::collections::HashSet<String> = self
            .entries
            .iter()
            .map(|entry| entry.key().clone())
            .collect();
        for mut entry in self.entries.iter_mut() {
            // Never overwrite `Loaded` (or `Error`) from a point-in-time
            // `loaded` snapshot; load/unload transitions own `SkillState::Loaded`.
            if matches!(entry.state, SkillState::Loaded | SkillState::Error(_)) {
                continue;
            }
            let new_state = dependency_state_for(&entry.metadata, &names);
            if entry.state != new_state {
                Arc::make_mut(entry.value_mut()).state = new_state;
            }
        }
    }

    /// Recompute optional runtime reports and summaries for all catalog entries.
    ///
    /// Snapshots metadata outside all `DashMap` guards, resolves runtime probes
    /// (attaching Python at most once per skill's runtime slice), and updates
    /// changed entries via copy-on-write (`Arc::make_mut`).
    pub fn refresh_runtime_states(&self) {
        let snapshot: Vec<(String, Vec<dcc_mcp_models::SkillRuntimeDescriptor>)> = self
            .entries
            .iter()
            .filter(|e| {
                !e.value().metadata.runtimes.is_empty() || !e.value().runtime_reports.is_empty()
            })
            .map(|e| (e.key().clone(), e.value().metadata.runtimes.clone()))
            .collect();
        let mut updates = Vec::with_capacity(snapshot.len());
        for (name, runtimes) in snapshot {
            let (reports, summary) = SkillEntry::compute_runtime_state(&runtimes);
            updates.push((name, reports, summary));
        }
        for (name, reports, summary) in updates {
            if let Some(mut entry) = self.entries.get_mut(&name)
                && (entry.runtime_reports != reports || entry.runtime_summary != summary)
            {
                let entry_mut = Arc::make_mut(entry.value_mut());
                entry_mut.runtime_reports = reports;
                entry_mut.runtime_summary = summary;
            }
        }
    }

    /// Create a new, empty catalog backed by the given registry.
    pub fn new(registry: Arc<ToolRegistry>) -> Self {
        Self {
            entries: DashMap::new(),
            skipped: DashMap::new(),
            loaded: DashSet::new(),
            registry,
            dispatcher: None,
            event_bus: EventBus::new(),
            script_executor: RwLock::new(None),
            load_transform: RwLock::new(None),
            after_load_hook: RwLock::new(None),
            after_unload_hook: RwLock::new(None),
            after_group_change_hook: RwLock::new(None),
            after_scoped_group_change_hook: RwLock::new(None),
            active_groups: DashSet::new(),
            dcc_shards: DashMap::new(),
            generation: std::sync::atomic::AtomicU64::new(0),
            load_state_lock: Mutex::new(()),
        }
    }

    /// Create a catalog with an attached dispatcher for Skills-First execution.
    pub fn new_with_dispatcher(
        registry: Arc<ToolRegistry>,
        dispatcher: Arc<ToolDispatcher>,
    ) -> Self {
        let event_bus = dispatcher.event_bus();
        Self {
            entries: DashMap::new(),
            skipped: DashMap::new(),
            loaded: DashSet::new(),
            registry,
            dispatcher: Some(dispatcher),
            event_bus,
            script_executor: RwLock::new(None),
            load_transform: RwLock::new(None),
            after_load_hook: RwLock::new(None),
            after_unload_hook: RwLock::new(None),
            after_group_change_hook: RwLock::new(None),
            after_scoped_group_change_hook: RwLock::new(None),
            active_groups: DashSet::new(),
            dcc_shards: DashMap::new(),
            generation: std::sync::atomic::AtomicU64::new(0),
            load_state_lock: Mutex::new(()),
        }
    }

    /// Monotonic mutation generation counter for cache invalidation.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn bump_generation(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Attach a dispatcher after construction (builder-style).
    pub fn with_dispatcher(mut self, dispatcher: Arc<ToolDispatcher>) -> Self {
        self.event_bus = dispatcher.event_bus();
        self.dispatcher = Some(dispatcher);
        self
    }

    /// Attach a lifecycle event bus after construction (builder-style).
    pub fn with_event_bus(mut self, event_bus: EventBus) -> Self {
        self.event_bus = event_bus;
        self
    }

    /// Register an **in-process** script executor (builder-style).
    pub fn with_in_process_executor<F>(self, executor: F) -> Self
    where
        F: Fn(
                String,
                serde_json::Value,
                crate::catalog::execute::ScriptExecutionContext,
            ) -> Result<serde_json::Value, String>
            + Send
            + Sync
            + 'static,
    {
        *self.script_executor.write() = Some(Arc::new(executor));
        self
    }

    /// Replace the in-process executor after construction.
    ///
    /// Unlike the builder-style [`with_in_process_executor`](Self::with_in_process_executor),
    /// this method works on a shared `Arc<SkillCatalog>` (issue #464) — DCC
    /// adapters can call it between construction and the first `load_skill()`.
    pub fn set_in_process_executor<F>(&self, executor: F)
    where
        F: Fn(
                String,
                serde_json::Value,
                crate::catalog::execute::ScriptExecutionContext,
            ) -> Result<serde_json::Value, String>
            + Send
            + Sync
            + 'static,
    {
        *self.script_executor.write() = Some(Arc::new(executor));
    }

    /// Replace the in-process executor with a pre-boxed `Arc<ScriptExecutorFn>`.
    ///
    /// Useful when the executor is already in `Arc` form (e.g. from PyO3 bindings).
    pub fn set_in_process_executor_arc(&self, executor: Arc<ScriptExecutorFn>) {
        *self.script_executor.write() = Some(executor);
    }

    /// Remove the in-process executor, reverting to subprocess execution.
    pub fn clear_in_process_executor(&self) {
        *self.script_executor.write() = None;
    }

    /// Register an adapter-owned skill metadata transform.
    ///
    /// The transform runs for every skill load path before tools are
    /// registered. Returning `Err` vetoes the load with a structured
    /// validation event. The returned metadata must keep the original skill
    /// name so catalog keys, dependency tracking, and tool names remain stable.
    pub fn set_skill_load_transform<F>(&self, transform: F)
    where
        F: Fn(SkillMetadata) -> Result<SkillMetadata, String> + Send + Sync + 'static,
    {
        *self.load_transform.write() = Some(Arc::new(transform));
    }

    /// Register a pre-boxed skill-load transform.
    pub fn set_skill_load_transform_arc(&self, transform: Arc<SkillLoadTransformFn>) {
        *self.load_transform.write() = Some(transform);
    }

    /// Remove the adapter-owned skill metadata transform.
    pub fn clear_skill_load_transform(&self) {
        *self.load_transform.write() = None;
    }

    /// Register an observer that runs after a skill's tools are registered.
    ///
    /// Observer errors are emitted as lifecycle events and logged, but they do
    /// not roll back the load. Use the transform hook when an adapter needs to
    /// veto a load before registration.
    pub fn set_after_load_hook<F>(&self, hook: F)
    where
        F: Fn(&SkillMetadata, &[String]) -> Result<(), String> + Send + Sync + 'static,
    {
        *self.after_load_hook.write() = Some(Arc::new(hook));
    }

    /// Register a pre-boxed after-load observer.
    pub fn set_after_load_hook_arc(&self, hook: Arc<AfterSkillLoadFn>) {
        *self.after_load_hook.write() = Some(hook);
    }

    /// Remove the after-load observer.
    pub fn clear_after_load_hook(&self) {
        *self.after_load_hook.write() = None;
    }

    /// Register an observer that runs after a skill is unloaded (#1405).
    ///
    /// Symmetric to [`Self::set_after_load_hook`] — the catalog calls the
    /// hook with the unloaded skill name and the list of tool names that
    /// were removed from the registry. Used by the persistence layer to
    /// evict the row from the on-disk store.
    pub fn set_after_unload_hook<F>(&self, hook: F)
    where
        F: Fn(&str, &[String]) -> Result<(), String> + Send + Sync + 'static,
    {
        *self.after_unload_hook.write() = Some(Arc::new(hook));
    }

    /// Remove the after-unload observer.
    pub fn clear_after_unload_hook(&self) {
        *self.after_unload_hook.write() = None;
    }

    /// Register an observer that runs after [`Self::activate_group`] /
    /// [`Self::deactivate_group`] (#1405). The first argument is always the
    /// declared group name, including for skill-scoped operations.
    pub fn set_after_group_change_hook<F>(&self, hook: F)
    where
        F: Fn(&str, bool) -> Result<(), String> + Send + Sync + 'static,
    {
        *self.after_group_change_hook.write() = Some(Arc::new(hook));
    }

    /// Remove the after-group-change observer.
    pub fn clear_after_group_change_hook(&self) {
        *self.after_group_change_hook.write() = None;
    }

    /// Register a persistence observer that receives exact active-group keys.
    ///
    /// Unlike [`Self::set_after_group_change_hook`], scoped activations use
    /// `"<skill>:<group>"` so persisted state can restore one skill without
    /// enabling a sibling skill that declares the same group name.
    pub fn set_after_scoped_group_change_hook<F>(&self, hook: F)
    where
        F: Fn(&str, bool) -> Result<(), String> + Send + Sync + 'static,
    {
        *self.after_scoped_group_change_hook.write() = Some(Arc::new(hook));
    }

    /// Remove the scoped persistence observer.
    pub fn clear_after_scoped_group_change_hook(&self) {
        *self.after_scoped_group_change_hook.write() = None;
    }

    /// Discover skills from the standard scan paths.
    pub fn discover(&self, extra_paths: Option<&[String]>, dcc_name: Option<&str>) -> usize {
        let result = match loader::scan_and_load_lenient_with_sources(extra_paths, dcc_name) {
            Ok(result) => result,
            Err(err) => {
                tracing::error!("SkillCatalog: discovery failed: {err}");
                return 0;
            }
        };

        // Precompute SkillEntry (runtime probes & tokens) outside `load_state_lock`.
        let mut seen_names = Vec::with_capacity(result.skills.len());
        let mut prepared = Vec::with_capacity(result.skills.len());
        for (skill, path_source) in result.skills {
            let name = skill.name.clone();
            seen_names.push(name.clone());
            if self.entries.contains_key(&name) {
                continue;
            }
            let dcc = skill.dcc.clone();
            let entry = Arc::new(SkillEntry::new(
                skill,
                SkillState::Discovered,
                Vec::new(),
                SkillScope::Repo,
                path_source,
            ));
            prepared.push((name, dcc, entry));
        }

        let new_count = {
            let _state_guard = self.load_state_lock.lock();
            for name in &seen_names {
                self.skipped.remove(name);
            }
            let mut new_count = 0;
            for (name, dcc, entry) in prepared {
                let inserted = {
                    match self.entries.entry(name.clone()) {
                        dashmap::mapref::entry::Entry::Vacant(vac) => {
                            vac.insert(entry);
                            true
                        }
                        dashmap::mapref::entry::Entry::Occupied(_) => false,
                    }
                };
                if inserted {
                    self.shard_insert(&name, &dcc);
                    new_count += 1;
                }
            }
            new_count
        };
        self.refresh_dependency_states();
        if new_count > 0 {
            self.bump_generation();
        }

        if !result.skipped.is_empty() {
            self.record_skipped_diagnostics(&result.skipped, SkillScope::Repo);
            tracing::warn!(
                count = result.skipped.len(),
                skipped = ?result.skipped,
                "SkillCatalog: skipped invalid or non-compliant skill directories during discovery"
            );
        }

        tracing::info!(
            "SkillCatalog: discovered {} new skill(s), total {}",
            new_count,
            self.entries.len()
        );
        new_count
    }

    /// Re-scan the current search roots and make the catalog match disk.
    ///
    /// Unlike [`discover`](Self::discover), this removes catalog entries that
    /// are no longer present in the scan result. It is intended for explicit
    /// refresh flows such as the Admin skill-path panel.
    ///
    /// Returns the number of catalog entries that were added, updated, or
    /// removed.
    ///
    /// # Errors
    ///
    /// Returns [`ResolveError`] when the scan fails hard — a circular skill
    /// dependency is the canonical case. The lenient scan tolerates *missing*
    /// dependencies, so those are still reported as `Ok`. On error the catalog
    /// is left exactly as it was: callers must not record the requested roots
    /// as the saved configuration, because the catalog would then describe the
    /// previous roots while the saved options describe the failed ones.
    pub fn rediscover(
        &self,
        extra_paths: Option<&[String]>,
        dcc_name: Option<&str>,
    ) -> Result<usize, ResolveError> {
        let result =
            loader::scan_and_load_lenient_with_sources(extra_paths, dcc_name).map_err(|err| {
                tracing::error!("SkillCatalog: rediscovery failed: {err}");
                err
            })?;

        let mut seen = std::collections::HashSet::new();
        let mut prepared = Vec::with_capacity(result.skills.len());
        let mut unchanged = Vec::new();
        for (skill, path_source) in result.skills {
            let name = skill.name.clone();
            seen.insert(name.clone());
            let existing = self.entries.get(&name).map(|e| Arc::clone(e.value()));
            let needs_build = match existing {
                Some(prev) => {
                    prev.metadata != skill
                        || prev.path_source != path_source
                        || !skill.runtimes.is_empty()
                }
                None => true,
            };
            if needs_build {
                let dcc = skill.dcc.clone();
                let entry = Arc::new(SkillEntry::new(
                    skill,
                    SkillState::Discovered,
                    Vec::new(),
                    SkillScope::Repo,
                    path_source,
                ));
                prepared.push((name, dcc, entry));
            } else {
                unchanged.push((name, skill, path_source));
            }
        }

        let mut added = 0usize;
        let mut updated = 0usize;
        let mut loaded_to_reload = Vec::new();
        let mut missing_unchanged = Vec::new();

        let remove_outcomes = {
            let _state_guard = self.load_state_lock.lock();
            self.skipped.clear();

            for (name, _, _) in &unchanged {
                if !self.entries.contains_key(name) {
                    missing_unchanged.push(name.clone());
                }
            }

            for (name, dcc, new_entry) in prepared {
                let shard_action: Option<Option<String>> = {
                    match self.entries.entry(name.clone()) {
                        dashmap::mapref::entry::Entry::Vacant(vac) => {
                            vac.insert(new_entry);
                            Some(None)
                        }
                        dashmap::mapref::entry::Entry::Occupied(mut occ) => {
                            let was_loaded = occ.get().state == SkillState::Loaded;
                            let prev_meta_changed = occ.get().metadata != new_entry.metadata;
                            let prev_source_changed =
                                occ.get().path_source != new_entry.path_source;
                            let runtime_changed = occ.get().runtime_reports
                                != new_entry.runtime_reports
                                || occ.get().runtime_summary != new_entry.runtime_summary;
                            if prev_meta_changed || prev_source_changed || runtime_changed {
                                let old_dcc = occ.get().metadata.dcc.clone();
                                let entry_mut = Arc::make_mut(occ.get_mut());
                                if prev_meta_changed || prev_source_changed {
                                    entry_mut.metadata = new_entry.metadata.clone();
                                    entry_mut.path_source = new_entry.path_source;
                                    entry_mut.field_tokens = new_entry.field_tokens.clone();
                                    entry_mut.doc_len = new_entry.doc_len;
                                    entry_mut.ranking_tokens = new_entry.ranking_tokens.clone();
                                    if !was_loaded {
                                        entry_mut.state = SkillState::Discovered;
                                    } else if prev_meta_changed {
                                        loaded_to_reload.push(name.clone());
                                    }
                                    updated += 1;
                                }
                                entry_mut.runtime_reports = new_entry.runtime_reports.clone();
                                entry_mut.runtime_summary = new_entry.runtime_summary.clone();
                                Some(Some(old_dcc))
                            } else {
                                None
                            }
                        }
                    }
                };
                match shard_action {
                    Some(None) => {
                        self.shard_insert(&name, &dcc);
                        added += 1;
                    }
                    Some(Some(old_dcc)) => {
                        self.shard_move(&name, &old_dcc, &dcc);
                    }
                    None => {}
                }
            }

            let existing: Vec<String> = self
                .entries
                .iter()
                .map(|entry| entry.key().clone())
                .collect();
            let mut remove_outcomes = Vec::new();
            for name in existing {
                if !seen.contains(&name) {
                    remove_outcomes.push((name.clone(), self.remove_skill_locked(&name)));
                }
            }
            remove_outcomes
        };

        // If a concurrent `clear()` or `remove_skill()` dropped an unchanged
        // entry between our pre-scan read and `load_state_lock`, build and
        // insert it now outside then inside `load_state_lock`.
        if !missing_unchanged.is_empty() {
            let missing_set: std::collections::HashSet<String> =
                missing_unchanged.into_iter().collect();
            let fallback_entries: Vec<_> = unchanged
                .into_iter()
                .filter(|(name, _, _)| missing_set.contains(name))
                .map(|(name, skill, path_source)| {
                    let dcc = skill.dcc.clone();
                    let entry = Arc::new(SkillEntry::new(
                        skill,
                        SkillState::Discovered,
                        Vec::new(),
                        SkillScope::Repo,
                        path_source,
                    ));
                    (name, dcc, entry)
                })
                .collect();
            if !fallback_entries.is_empty() {
                let _state_guard = self.load_state_lock.lock();
                for (name, dcc, entry) in fallback_entries {
                    let inserted = match self.entries.entry(name.clone()) {
                        dashmap::mapref::entry::Entry::Vacant(vac) => {
                            vac.insert(entry);
                            true
                        }
                        dashmap::mapref::entry::Entry::Occupied(_) => false,
                    };
                    if inserted {
                        self.shard_insert(&name, &dcc);
                        added += 1;
                    }
                }
            }
        }

        let mut removed = 0usize;
        for (name, outcome) in remove_outcomes {
            if self.finish_remove_notifications(&name, outcome) {
                removed += 1;
            }
        }
        self.refresh_dependency_states();

        for name in loaded_to_reload {
            if let Err(err) = self.unload_skill(&name) {
                tracing::warn!(skill = %name, error = %err, "SkillCatalog: failed to unload changed skill during rediscovery");
                continue;
            }
            if let Err(err) = self.load_skill(&name) {
                tracing::warn!(skill = %name, error = %err, "SkillCatalog: failed to reload changed skill during rediscovery");
            }
        }

        if !result.skipped.is_empty() {
            self.record_skipped_diagnostics(&result.skipped, SkillScope::Repo);
            tracing::warn!(
                count = result.skipped.len(),
                skipped = ?result.skipped,
                "SkillCatalog: skipped invalid or non-compliant skill directories during rediscovery"
            );
        }

        tracing::info!(
            "SkillCatalog: rediscovered skills (added {}, updated {}, removed {}, total {})",
            added,
            updated,
            removed,
            self.entries.len()
        );
        if added + updated + removed > 0 {
            self.bump_generation();
        }
        Ok(added + updated + removed)
    }

    /// Add a single skill to the catalog (e.g. from SkillWatcher).
    pub fn add_skill(&self, metadata: SkillMetadata) {
        let name = metadata.name.clone();
        let dcc = metadata.dcc.clone();
        if self
            .entries
            .get(&name)
            .is_some_and(|e| e.state == SkillState::Loaded)
        {
            self.skipped.remove(&name);
            self.refresh_dependency_states();
            return;
        }
        let new_entry = Arc::new(SkillEntry::new(
            metadata,
            SkillState::Discovered,
            Vec::new(),
            SkillScope::Repo,
            Default::default(),
        ));
        {
            let _state_guard = self.load_state_lock.lock();
            self.skipped.remove(&name);
            let shard_action: Option<Option<String>> = {
                match self.entries.entry(name.clone()) {
                    dashmap::mapref::entry::Entry::Occupied(mut occ) => {
                        if occ.get().state != SkillState::Loaded {
                            let old_dcc = occ.get().metadata.dcc.clone();
                            *occ.get_mut() = new_entry;
                            Some(Some(old_dcc))
                        } else {
                            None
                        }
                    }
                    dashmap::mapref::entry::Entry::Vacant(vac) => {
                        vac.insert(new_entry);
                        Some(None)
                    }
                }
            };
            match shard_action {
                Some(Some(old_dcc)) => self.shard_move(&name, &old_dcc, &dcc),
                Some(None) => self.shard_insert(&name, &dcc),
                None => {}
            }
        }
        self.refresh_dependency_states();
        self.bump_generation();
    }

    /// Discover skills from paths grouped by [`SkillScope`].
    pub fn discover_scoped(
        &self,
        scoped_paths: &[(SkillScope, Vec<String>)],
        dcc_name: Option<&str>,
    ) -> usize {
        let mut total_new = 0;
        for (scope, paths) in scoped_paths {
            let result =
                match crate::loader::scan_and_load_lenient(Some(paths.as_slice()), dcc_name) {
                    Ok(result) => result,
                    Err(err) => {
                        tracing::error!(
                            "SkillCatalog::discover_scoped: scan failed for scope={scope}: {err}"
                        );
                        continue;
                    }
                };

            if !result.skipped.is_empty() {
                self.record_skipped_diagnostics(&result.skipped, *scope);
                tracing::warn!(
                    scope = %scope,
                    count = result.skipped.len(),
                    skipped = ?result.skipped,
                    "SkillCatalog::discover_scoped: skipped invalid or non-compliant skill directories during discovery"
                );
            }

            let mut seen_names = Vec::with_capacity(result.skills.len());
            let mut prepared = Vec::with_capacity(result.skills.len());
            for skill in result.skills {
                let name = skill.name.clone();
                seen_names.push(name.clone());
                if self.entries.contains_key(&name) {
                    continue;
                }
                let dcc = skill.dcc.clone();
                let entry = Arc::new(SkillEntry::new(
                    skill,
                    SkillState::Discovered,
                    Vec::new(),
                    *scope,
                    Default::default(),
                ));
                prepared.push((name, dcc, entry));
            }

            let _state_guard = self.load_state_lock.lock();
            for name in &seen_names {
                self.skipped.remove(name);
            }
            for (name, dcc, entry) in prepared {
                let inserted = {
                    match self.entries.entry(name.clone()) {
                        dashmap::mapref::entry::Entry::Vacant(vac) => {
                            vac.insert(entry);
                            true
                        }
                        dashmap::mapref::entry::Entry::Occupied(_) => false,
                    }
                };
                if inserted {
                    self.shard_insert(&name, &dcc);
                    total_new += 1;
                }
            }
        }
        self.refresh_dependency_states();
        if total_new > 0 {
            self.bump_generation();
        }
        tracing::info!(
            "SkillCatalog::discover_scoped: {} new skill(s) across {} scope(s)",
            total_new,
            scoped_paths.len()
        );
        total_new
    }

    fn record_skipped_diagnostics(&self, skipped_dirs: &[String], scope: SkillScope) {
        for dir in skipped_dirs {
            let diagnostic =
                loader::diagnose_skipped_skill_dir(Path::new(dir)).with_scope(scope.label());
            tracing::warn!(
                skill_name = %diagnostic.skill_name,
                reason_code = %diagnostic.reason_code,
                suggested_fix = %diagnostic.suggested_fix,
                "SkillCatalog: skipped skill diagnostic: {}",
                diagnostic.message,
            );
            self.skipped
                .insert(diagnostic.skill_name.clone(), diagnostic);
        }
    }

    /// Discover user-level and team-level accumulated skills from environment variables.
    pub fn discover_user_and_team(&self, dcc_name: Option<&str>) -> usize {
        use crate::paths::{
            get_app_team_skill_paths_from_env, get_app_user_skill_paths_from_env,
            get_team_skill_paths_from_env, get_user_skill_paths_from_env,
        };

        let mut scoped_paths: Vec<(SkillScope, Vec<String>)> = Vec::new();

        let user_paths = if let Some(dcc) = dcc_name {
            get_app_user_skill_paths_from_env(dcc)
        } else {
            get_user_skill_paths_from_env()
        };
        if !user_paths.is_empty() {
            scoped_paths.push((SkillScope::User, user_paths));
        }

        let team_paths = if let Some(dcc) = dcc_name {
            get_app_team_skill_paths_from_env(dcc)
        } else {
            get_team_skill_paths_from_env()
        };
        if !team_paths.is_empty() {
            scoped_paths.push((SkillScope::Team, team_paths));
        }

        if scoped_paths.is_empty() {
            return 0;
        }

        self.discover_scoped(&scoped_paths, dcc_name)
    }
}
