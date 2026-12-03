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
            // Clean up empty shards to avoid unbounded growth.
            if shard.is_empty() {
                drop(shard);
                self.dcc_shards.remove(&key);
            }
        }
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
        self.dcc_shards.clear();
        for entry in self.entries.iter() {
            let e = entry.value();
            self.shard_insert(&e.metadata.name, &e.metadata.dcc);
        }
    }

    // ── dependency state ──

    pub(crate) fn refresh_dependency_states(&self) {
        let names: std::collections::HashSet<String> = self
            .entries
            .iter()
            .map(|entry| entry.key().clone())
            .collect();
        for mut entry in self.entries.iter_mut() {
            if self.loaded.contains(entry.key()) {
                entry.state = SkillState::Loaded;
                continue;
            }
            if matches!(entry.state, SkillState::Error(_)) {
                continue;
            }
            entry.state = dependency_state_for(&entry.metadata, &names);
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

        let mut new_count = 0;
        for (skill, path_source) in result.skills {
            let name = skill.name.clone();
            let dcc = skill.dcc.clone();
            self.skipped.remove(&name);
            if !self.entries.contains_key(&name) {
                self.entries.insert(
                    name.clone(),
                    SkillEntry::new(
                        skill,
                        SkillState::Discovered,
                        Vec::new(),
                        SkillScope::Repo,
                        path_source,
                    ),
                );
                self.shard_insert(&name, &dcc);
                new_count += 1;
            }
        }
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
        self.skipped.clear();
        let mut added = 0usize;
        let mut updated = 0usize;
        let mut loaded_to_reload = Vec::new();

        for (skill, path_source) in result.skills {
            let name = skill.name.clone();
            let dcc = skill.dcc.clone();
            self.skipped.remove(&name);
            seen.insert(name.clone());
            if let Some(mut entry) = self.entries.get_mut(&name) {
                let old_dcc = entry.metadata.dcc.clone();
                let metadata_changed = entry.metadata != skill;
                let source_changed = entry.path_source != path_source;
                if metadata_changed || source_changed {
                    let was_loaded = entry.state == SkillState::Loaded;
                    entry.metadata = skill;
                    entry.path_source = path_source;
                    entry.refresh_tokens();
                    if !was_loaded {
                        entry.state = SkillState::Discovered;
                    } else if metadata_changed {
                        loaded_to_reload.push(name.clone());
                    }
                    updated += 1;
                }
                // Update shard if dcc changed.
                self.shard_move(&name, &old_dcc, &dcc);
            } else {
                self.entries.insert(
                    name.clone(),
                    SkillEntry::new(
                        skill,
                        SkillState::Discovered,
                        Vec::new(),
                        SkillScope::Repo,
                        path_source,
                    ),
                );
                self.shard_insert(&name, &dcc);
                added += 1;
            }
        }

        let existing: Vec<String> = self
            .entries
            .iter()
            .map(|entry| entry.key().clone())
            .collect();
        let mut removed = 0usize;
        for name in existing {
            if !seen.contains(&name) && self.remove_skill(&name) {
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
        self.skipped.remove(&name);
        if let Some(mut entry) = self.entries.get_mut(&name) {
            if entry.state != SkillState::Loaded {
                let old_dcc = entry.metadata.dcc.clone();
                entry.metadata = metadata;
                entry.refresh_tokens();
                entry.state = SkillState::Discovered;
                // Update shard if dcc changed.
                self.shard_move(&name, &old_dcc, &dcc);
            }
        } else {
            self.entries.insert(
                name.clone(),
                SkillEntry::new(
                    metadata,
                    SkillState::Discovered,
                    Vec::new(),
                    SkillScope::Repo,
                    Default::default(),
                ),
            );
            self.shard_insert(&name, &dcc);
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

            for skill in result.skills {
                let name = skill.name.clone();
                let dcc = skill.dcc.clone();
                self.skipped.remove(&name);
                if !self.entries.contains_key(&name) {
                    self.entries.insert(
                        name.clone(),
                        SkillEntry::new(
                            skill,
                            SkillState::Discovered,
                            Vec::new(),
                            *scope,
                            Default::default(),
                        ),
                    );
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
