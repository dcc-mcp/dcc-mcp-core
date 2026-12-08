use super::*;
use serde_json::{Map, Value, json};

fn activate_skill_groups_inner(
    catalog: &SkillCatalog,
    skill_name: &str,
    metadata: &SkillMetadata,
) -> Vec<super::groups::GroupHookNotice> {
    let mut notices = Vec::new();
    for group in &metadata.groups {
        if !group.name.is_empty() {
            let (_, n) = catalog.activate_skill_group_inner(skill_name, &group.name);
            notices.extend(n);
        }
    }
    for tool in &metadata.tools {
        if !tool.group.is_empty() {
            let (_, n) = catalog.activate_skill_group_inner(skill_name, &tool.group);
            notices.extend(n);
        }
    }
    notices
}

struct UnloadOutcome {
    count: usize,
    metadata: Option<SkillMetadata>,
    action_names: Vec<String>,
    group_notices: Vec<super::groups::GroupHookNotice>,
}

enum LoadMetadataOutcome {
    Done(Vec<String>),
    Retry,
}

pub(super) struct RemoveOutcome {
    unload_outcome: Option<UnloadOutcome>,
    extra_group_notices: Vec<super::groups::GroupHookNotice>,
    removed: Option<(String, Arc<SkillEntry>)>,
}

impl SkillCatalog {
    fn emit_skill_event(
        &self,
        event_name: &str,
        skill_name: &str,
        metadata: Option<&SkillMetadata>,
        attributes: Value,
    ) {
        if !self.event_bus.has_subscribers(event_name) {
            return;
        }

        let (source, attributes) = skill_event_payload(skill_name, metadata, attributes);

        let _ = self
            .event_bus
            .emit(event_name, source, Value::Object(Map::new()), attributes);
    }

    fn emit_vetoable_skill_event(
        &self,
        event_name: &str,
        skill_name: &str,
        metadata: Option<&SkillMetadata>,
        attributes: Value,
    ) -> Result<(), EventVeto> {
        let (source, attributes) = skill_event_payload(skill_name, metadata, attributes);
        let event = self.event_bus.before_event(
            event_name,
            source,
            Value::Object(Map::new()),
            attributes,
        )?;
        self.event_bus.publish_event(&event);
        Ok(())
    }

    fn apply_skill_load_transform(
        &self,
        skill_name: &str,
        metadata: SkillMetadata,
        activate_groups: bool,
    ) -> Result<SkillMetadata, String> {
        let Some(transform) = self.load_transform.read().clone() else {
            return Ok(metadata);
        };

        let original_name = metadata.name.clone();
        let transformed = transform(metadata).map_err(|reason| {
            let err = format!("Skill '{skill_name}' load transform vetoed: {reason}");
            self.emit_skill_event(
                "skill.validation_failed",
                skill_name,
                None,
                json!({
                    "error_kind": "load_transform_vetoed",
                    "error_message": err,
                    "veto_reason": reason,
                    "activate_groups": activate_groups,
                }),
            );
            err
        })?;

        if transformed.name != original_name || transformed.name != skill_name {
            let err = format!(
                "Skill '{skill_name}' load transform changed the skill name to '{}'; renaming during load is not supported",
                transformed.name
            );
            self.emit_skill_event(
                "skill.validation_failed",
                skill_name,
                Some(&transformed),
                json!({
                    "error_kind": "load_transform_renamed_skill",
                    "error_message": err,
                    "original_name": original_name,
                    "transformed_name": transformed.name,
                    "activate_groups": activate_groups,
                }),
            );
            return Err(err);
        }

        self.emit_skill_event(
            "skill.load_transform_applied",
            skill_name,
            Some(&transformed),
            json!({
                "activate_groups": activate_groups,
            }),
        );
        Ok(transformed)
    }

    fn notify_after_load_hook(
        &self,
        skill_name: &str,
        metadata: &SkillMetadata,
        registered: &[String],
    ) {
        let Some(hook) = self.after_load_hook.read().clone() else {
            return;
        };

        if let Err(reason) = hook(metadata, registered) {
            let err = format!("Skill '{skill_name}' after-load hook failed: {reason}");
            self.emit_skill_event(
                "skill.after_load_failed",
                skill_name,
                Some(metadata),
                json!({
                    "error_kind": "after_load_hook_failed",
                    "error_message": err,
                    "registered_tools": registered,
                    "registered_tool_count": registered.len(),
                }),
            );
            tracing::warn!(
                skill_name = skill_name,
                error = %reason,
                "SkillCatalog after-load hook failed"
            );
        }
    }

    /// Fire the after-unload observer (#1405). Mirrors
    /// [`Self::notify_after_load_hook`] — observer errors are logged
    /// and emitted as lifecycle events, never roll back the unload.
    fn notify_after_unload_hook(&self, skill_name: &str, unregistered: &[String]) {
        let Some(hook) = self.after_unload_hook.read().clone() else {
            return;
        };
        if let Err(reason) = hook(skill_name, unregistered) {
            let err = format!("Skill '{skill_name}' after-unload hook failed: {reason}");
            self.emit_skill_event(
                "skill.after_unload_failed",
                skill_name,
                None,
                json!({
                    "error_kind": "after_unload_hook_failed",
                    "error_message": err,
                    "unregistered_tools": unregistered,
                    "unregistered_tool_count": unregistered.len(),
                }),
            );
            tracing::warn!(
                skill_name = skill_name,
                error = %reason,
                "SkillCatalog after-unload hook failed"
            );
        }
    }

    /// Load a skill by name — registers its tools into ToolRegistry and,
    /// if a dispatcher is attached, auto-registers script execution handlers.
    pub fn load_skill(&self, skill_name: &str) -> Result<Vec<String>, String> {
        self.load_skill_with_options(skill_name, true)
    }

    /// Load a skill, optionally activating every declared tool group.
    pub fn load_skill_with_options(
        &self,
        skill_name: &str,
        activate_groups: bool,
    ) -> Result<Vec<String>, String> {
        let mut visiting = Vec::new();
        self.load_skill_recursive(skill_name, activate_groups, None, &mut visiting)
    }

    /// Load a new skill with only one declared group (plus ungrouped tools)
    /// enabled before the registry and after-load observers can see it.
    pub fn load_skill_target_group(
        &self,
        skill_name: &str,
        target_group: &str,
    ) -> Result<Vec<String>, String> {
        let mut visiting = Vec::new();
        self.load_skill_recursive(skill_name, false, Some(target_group), &mut visiting)
    }

    /// Load a caller-supplied skill metadata object through the normal catalog path.
    ///
    /// This is the adapter-facing escape hatch for runtime metadata policy
    /// changes. Adapters can call [`get_skill`](Self::get_skill), modify the
    /// returned copy, then pass it here so registration, dispatcher wiring,
    /// group activation, dependency checks, and lifecycle events remain
    /// centralized in core.
    pub fn load_skill_object(&self, metadata: SkillMetadata) -> Result<Vec<String>, String> {
        let skill_name = metadata.name.clone();
        if skill_name.trim().is_empty() {
            return Err("Cannot load a skill object with an empty name".to_string());
        }

        let (scope, path_source) = self
            .entries
            .get(&skill_name)
            .map(|entry| (entry.scope, entry.path_source))
            .unwrap_or((SkillScope::Repo, Default::default()));

        let dcc = metadata.dcc.clone();
        // Build `new_entry` before acquiring `load_state_lock` so runtime
        // probes and token precomputation remain outside catalog locks.
        let new_entry = Arc::new(SkillEntry::new(
            metadata,
            SkillState::Discovered,
            Vec::new(),
            scope,
            path_source,
        ));

        // Phase 1: unload the previous generation and deliver its notifications
        // while the old entry is still installed, so an after-unload hook that
        // removes the entry invalidates the *old* definition rather than the
        // replacement. Notifications run outside `load_state_lock` to avoid
        // re-entrant deadlocks.
        let unload_outcome = {
            let _state_guard = self.load_state_lock.lock();
            if self.loaded.contains(skill_name.as_str()) {
                Some(self.unload_skill_locked(&skill_name)?)
            } else {
                None
            }
        };
        if let Some(outcome) = unload_outcome {
            let _ = self.finish_unload_notifications(&skill_name, outcome);
        }

        // Phase 2: install the replacement. Check for an intervening
        // replacement (e.g. a concurrent load or unload hook removing the old
        // entry) before inserting so we do not clobber a newer generation.
        {
            let _state_guard = self.load_state_lock.lock();
            if self.loaded.contains(skill_name.as_str()) {
                // A concurrent load installed the skill again; do not
                // clobber it with a stale replacement.
                return Ok(self
                    .entries
                    .get(&skill_name)
                    .map(|e| e.registered_tools.clone())
                    .unwrap_or_default());
            }
            self.skipped.remove(&skill_name);
            let old_dcc = self
                .entries
                .insert(skill_name.clone(), new_entry)
                .map(|old| old.metadata.dcc.clone());
            match old_dcc {
                Some(old) => self.shard_move(&skill_name, &old, &dcc),
                None => self.shard_insert(&skill_name, &dcc),
            }
        }
        self.refresh_dependency_states();
        self.bump_generation();
        self.load_skill(&skill_name)
    }

    fn load_skill_recursive(
        &self,
        skill_name: &str,
        activate_groups: bool,
        target_group: Option<&str>,
        visiting: &mut Vec<String>,
    ) -> Result<Vec<String>, String> {
        loop {
            {
                let _state_guard = self.load_state_lock.lock();
                if self.loaded.contains(skill_name) {
                    let entry = self.entries.get(skill_name).map(|e| Arc::clone(e.value()));
                    if let Some(entry) = entry {
                        let notices = if activate_groups {
                            activate_skill_groups_inner(self, skill_name, &entry.metadata)
                        } else {
                            Vec::new()
                        };
                        let tools = entry.registered_tools.clone();
                        drop(_state_guard);
                        self.emit_group_hook_notices(notices);
                        return Ok(tools);
                    }
                    return Ok(Vec::new());
                }
            }

            if let Some(pos) = visiting.iter().position(|name| name == skill_name) {
                let mut cycle = visiting[pos..].to_vec();
                cycle.push(skill_name.to_string());
                let err = format!(
                    "Cannot load skill '{skill_name}' because its dependencies contain a cycle: {}",
                    cycle.join(" -> ")
                );
                self.emit_skill_event(
                    "skill.validation_failed",
                    skill_name,
                    None,
                    json!({
                        "error_kind": "dependency_cycle",
                        "error_message": err,
                        "cycle": cycle,
                    }),
                );
                return Err(err);
            }

            let expected_entry = match self.entries.get(skill_name) {
                Some(entry) => Arc::clone(entry.value()),
                None => {
                    let err = if let Some(diagnostic) = self.skipped_skill_diagnostic(skill_name) {
                        format!(
                            "Skill '{skill_name}' not found in catalog, but a matching skill directory was skipped because {} Suggested fix: {}",
                            diagnostic.message, diagnostic.suggested_fix
                        )
                    } else {
                        format!("Skill '{skill_name}' not found in catalog")
                    };
                    self.emit_skill_event(
                        "skill.validation_failed",
                        skill_name,
                        None,
                        json!({
                            "error_kind": "not_found",
                            "error_message": err,
                        }),
                    );
                    return Err(err);
                }
            };
            let metadata = expected_entry.metadata.clone();
            let metadata =
                self.apply_skill_load_transform(skill_name, metadata, activate_groups)?;

            let known_names: std::collections::HashSet<String> = self
                .entries
                .iter()
                .map(|entry| entry.key().clone())
                .collect();
            let missing: Vec<String> = metadata
                .depends
                .iter()
                .filter(|dep| !known_names.contains(dep.as_str()))
                .cloned()
                .collect();
            if !missing.is_empty() {
                let mut retry = false;
                {
                    let _state_guard = self.load_state_lock.lock();
                    if !self.loaded.contains(skill_name) {
                        if let Some(mut entry) = self.entries.get_mut(skill_name) {
                            if Arc::ptr_eq(entry.value(), &expected_entry) {
                                Arc::make_mut(entry.value_mut()).state = SkillState::PendingDeps {
                                    missing: missing.clone(),
                                };
                            } else {
                                retry = true;
                            }
                        } else {
                            retry = true;
                        }
                    }
                }
                if retry {
                    std::thread::yield_now();
                    continue;
                }
                let err = format!(
                    "Skill '{skill_name}' is pending dependencies: missing {}. \
                     Discover or install the dependency skill(s), then retry load_skill('{skill_name}').",
                    missing.join(", ")
                );
                self.emit_skill_event(
                    "skill.validation_failed",
                    skill_name,
                    Some(&metadata),
                    json!({
                        "error_kind": "missing_dependencies",
                        "error_message": err,
                        "missing_dependencies": missing,
                    }),
                );
                return Err(err);
            }

            visiting.push(skill_name.to_string());
            for dep in &metadata.depends {
                if !self.loaded.contains(dep.as_str())
                    && let Err(err) =
                        self.load_skill_recursive(dep, activate_groups, None, visiting)
                {
                    visiting.pop();
                    let err = format!(
                        "Failed to load dependency '{dep}' for skill '{skill_name}': {err}"
                    );
                    self.emit_skill_event(
                        "skill.validation_failed",
                        skill_name,
                        Some(&metadata),
                        json!({
                            "error_kind": "dependency_load_failed",
                            "error_message": err,
                            "dependency": dep,
                        }),
                    );
                    return Err(err);
                }
            }
            visiting.pop();

            {
                let _state_guard = self.load_state_lock.lock();
                if self.loaded.contains(skill_name) {
                    let entry = self.entries.get(skill_name).map(|e| Arc::clone(e.value()));
                    if let Some(entry) = entry {
                        let notices = if activate_groups {
                            activate_skill_groups_inner(self, skill_name, &entry.metadata)
                        } else {
                            Vec::new()
                        };
                        let tools = entry.registered_tools.clone();
                        drop(_state_guard);
                        self.emit_group_hook_notices(notices);
                        return Ok(tools);
                    }
                    return Ok(Vec::new());
                }
            }

            match self.load_skill_metadata(
                skill_name,
                &metadata,
                &expected_entry,
                activate_groups,
                target_group,
            )? {
                LoadMetadataOutcome::Done(registered) => return Ok(registered),
                LoadMetadataOutcome::Retry => {
                    std::thread::yield_now();
                    continue;
                }
            }
        }
    }

    fn load_skill_metadata(
        &self,
        skill_name: &str,
        metadata: &SkillMetadata,
        expected_entry: &Arc<SkillEntry>,
        activate_groups: bool,
        target_group: Option<&str>,
    ) -> Result<LoadMetadataOutcome, String> {
        // Pin one executor for the complete registration. A concurrent clear or
        // replacement must not make later tools silently fall back to subprocesses.
        let script_executor = self.script_executor.read().clone();
        let mut registered = Vec::new();
        let skill_base = metadata.name.replace('-', "_");
        let skill_path = std::path::Path::new(&metadata.skill_path);
        if let Err(veto) = self.emit_vetoable_skill_event(
            "skill.loading",
            skill_name,
            Some(metadata),
            json!({
                "activate_groups": activate_groups,
            }),
        ) {
            let err = format!(
                "Skill '{skill_name}' loading vetoed ({}): {}",
                veto.code, veto.reason
            );
            self.emit_skill_event(
                "skill.validation_failed",
                skill_name,
                Some(metadata),
                json!({
                    "error_kind": "event_vetoed",
                    "error_message": err,
                    "veto_code": veto.code,
                    "veto_reason": veto.reason,
                }),
            );
            return Err(err);
        }

        if script_executor.is_none()
            && let Some(tool_decl) = metadata.tools.iter().find(|tool| {
                if !(tool.requires_in_process || tool.thread_affinity.is_main()) {
                    return false;
                }
                let action_name = if tool.name.contains("__") {
                    tool.name.clone()
                } else {
                    format!("{}__{}", skill_base, tool.name.replace('-', "_"))
                };
                self.registry.get_action(&action_name, None).is_none()
                    && resolve_tool_script(tool, &metadata.scripts, skill_path).is_some()
            })
        {
            let action_name = if tool_decl.name.contains("__") {
                tool_decl.name.clone()
            } else {
                format!("{}__{}", skill_base, tool_decl.name.replace('-', "_"))
            };
            let err = if tool_decl.requires_in_process {
                format!(
                    "Tool '{}' requires a persistent in-process executor, but none is set. \
                     Ensure the DCC adapter calls set_in_process_executor() before loading this stateful skill.",
                    action_name
                )
            } else {
                format!(
                    "Tool '{}' requires thread_affinity='main', but no in-process executor is set. \
                     Ensure the DCC adapter calls set_in_process_executor() before loading skills.",
                    action_name
                )
            };
            self.emit_skill_event(
                "skill.validation_failed",
                skill_name,
                Some(metadata),
                json!({
                    "error_kind": "missing_in_process_executor",
                    "error_message": err,
                    "tool_name": action_name,
                }),
            );
            return Err(err);
        }

        if let Some(group) = target_group
            && !metadata.groups.iter().any(|item| item.name == group)
        {
            return Err(format!(
                "Tool group '{group}' was not found in skill '{skill_name}'"
            ));
        }

        struct PreparedTool {
            action_name: String,
            meta: ToolMeta,
            script_path: Option<String>,
            timeout_hint_secs: Option<u32>,
            thread_affinity: dcc_mcp_models::ThreadAffinity,
            enforce_thread_affinity: bool,
            execution: dcc_mcp_models::ExecutionMode,
            job_strategy: dcc_mcp_models::JobStrategy,
            check_existing: bool,
            use_timeout_executor: bool,
            requires_in_process: bool,
        }

        let mut prepared_tools = Vec::new();
        for tool_decl in &metadata.tools {
            let action_name = if tool_decl.name.contains("__") {
                tool_decl.name.clone()
            } else {
                format!("{}__{}", skill_base, tool_decl.name.replace('-', "_"))
            };

            let script_path = resolve_tool_script(tool_decl, &metadata.scripts, skill_path);
            // Prefer manifest schemas. Runtime Python introspection is opt-in
            // because importing arbitrary skill scripts during discovery can
            // spawn DCC host Python processes and run module-level side effects.
            let input_schema = if tool_decl.input_schema.is_null() {
                if let Some(ref script_path) = script_path {
                    crate::catalog::schema_gen::generate_input_schema_if_enabled(script_path, None)
                        .unwrap_or_else(|| serde_json::json!({"type": "object"}))
                } else {
                    serde_json::json!({"type": "object"})
                }
            } else {
                // Validate schema against Python signature if possible
                if let Some(ref script_path) = script_path {
                    crate::catalog::schema_gen::validate_schema_drift(
                        &action_name,
                        &tool_decl.input_schema,
                        Some(script_path.as_str()),
                    );
                }
                tool_decl.input_schema.clone()
            };

            let meta = ToolMeta {
                name: action_name.clone(),
                description: if tool_decl.description.is_empty() {
                    format!("[{}] {}", metadata.name, metadata.description)
                } else {
                    tool_decl.description.clone()
                },
                category: metadata.tags.first().cloned().unwrap_or_default(),
                tags: metadata.tags.clone(),
                search_aliases: merged_search_aliases(
                    &metadata.search_aliases,
                    &tool_decl.search_aliases,
                ),
                dcc: metadata.dcc.clone(),
                version: metadata.version.clone(),
                input_schema,
                output_schema: tool_decl.output_schema.clone(),
                source_file: script_path.clone(),
                skill_name: Some(skill_name.to_string()),
                group: tool_decl.group.clone(),
                enabled: target_group.map_or_else(
                    || activate_groups || group_default_active(&metadata.groups, &tool_decl.group),
                    |group| tool_decl.group.is_empty() || tool_decl.group == group,
                ),
                required_capabilities: tool_decl.required_capabilities.clone(),
                execution: tool_decl.execution,
                timeout_hint_secs: tool_decl.timeout_hint_secs,
                job_strategy: tool_decl.job_strategy,
                thread_affinity: tool_decl.thread_affinity,
                enforce_thread_affinity: tool_decl.enforce_thread_affinity,
                annotations: tool_decl.annotations.clone(),
                next_tools: helpers::sanitize_next_tools(
                    &tool_decl.next_tools,
                    skill_name,
                    &action_name,
                ),
            };

            prepared_tools.push(PreparedTool {
                action_name,
                meta,
                script_path,
                timeout_hint_secs: tool_decl.timeout_hint_secs,
                thread_affinity: tool_decl.thread_affinity,
                enforce_thread_affinity: tool_decl.enforce_thread_affinity,
                execution: tool_decl.execution,
                job_strategy: tool_decl.job_strategy,
                check_existing: true,
                use_timeout_executor: true,
                requires_in_process: tool_decl.requires_in_process,
            });
        }

        if metadata.tools.is_empty() {
            for script_path in &metadata.scripts {
                let stem = std::path::Path::new(script_path.as_str())
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("unknown");
                let action_name = format!("{}__{}", skill_base, stem.replace('-', "_"));

                let input_schema =
                    crate::catalog::schema_gen::generate_input_schema_if_enabled(script_path, None)
                        .unwrap_or_else(|| serde_json::json!({"type": "object"}));

                let meta = ToolMeta {
                    name: action_name.clone(),
                    description: format!("[{}] {}", metadata.name, metadata.description),
                    category: metadata.tags.first().cloned().unwrap_or_default(),
                    tags: metadata.tags.clone(),
                    search_aliases: metadata.search_aliases.clone(),
                    dcc: metadata.dcc.clone(),
                    version: metadata.version.clone(),
                    input_schema,
                    output_schema: serde_json::Value::Null,
                    source_file: Some(script_path.clone()),
                    skill_name: Some(skill_name.to_string()),
                    group: String::new(),
                    enabled: true,
                    required_capabilities: Vec::new(),
                    execution: dcc_mcp_models::ExecutionMode::Sync,
                    timeout_hint_secs: None,
                    job_strategy: dcc_mcp_models::JobStrategy::Monolithic,
                    thread_affinity: dcc_mcp_models::ThreadAffinity::Any,
                    enforce_thread_affinity: false,
                    annotations: dcc_mcp_models::SkillToolAnnotations::default(),
                    next_tools: dcc_mcp_models::NextTools::default(),
                };

                prepared_tools.push(PreparedTool {
                    action_name,
                    meta,
                    script_path: Some(script_path.clone()),
                    timeout_hint_secs: None,
                    thread_affinity: dcc_mcp_models::ThreadAffinity::Any,
                    enforce_thread_affinity: false,
                    execution: dcc_mcp_models::ExecutionMode::Sync,
                    job_strategy: dcc_mcp_models::JobStrategy::Monolithic,
                    check_existing: false,
                    use_timeout_executor: false,
                    requires_in_process: false,
                });
            }
        }

        // Precompute tokens and runtime reports outside any DashMap guard or lock.
        let field_tokens = crate::catalog::scoring::FieldTokens::from_metadata(metadata);
        let doc_len = field_tokens.doc_len();
        let ranking_tokens = SkillEntry::compute_ranking_tokens(metadata, &field_tokens);
        let (runtime_reports, runtime_summary) =
            SkillEntry::compute_runtime_state(&metadata.runtimes);

        let group_notices = {
            let _state_guard = self.load_state_lock.lock();
            if self.loaded.contains(skill_name) {
                let entry = self.entries.get(skill_name).map(|e| Arc::clone(e.value()));
                if let Some(entry) = entry {
                    let notices = if activate_groups {
                        activate_skill_groups_inner(self, skill_name, &entry.metadata)
                    } else {
                        Vec::new()
                    };
                    let tools = entry.registered_tools.clone();
                    drop(_state_guard);
                    self.emit_group_hook_notices(notices);
                    return Ok(LoadMetadataOutcome::Done(tools));
                }
                return Ok(LoadMetadataOutcome::Done(Vec::new()));
            }
            let Some(current_entry) = self.entries.get(skill_name).map(|e| Arc::clone(e.value()))
            else {
                return Err(format!("Skill '{skill_name}' not found in catalog"));
            };
            if !Arc::ptr_eq(&current_entry, expected_entry) {
                return Ok(LoadMetadataOutcome::Retry);
            }
            let prev_dcc = current_entry.metadata.dcc.clone();

            // Recheck the in-process requirement for the tools actually about
            // to be installed. The earlier preflight exemption (an existing
            // action) can disappear while schemas were prepared; installing a
            // subprocess handler for `requires_in_process` in that window
            // would silently lose access to the live DCC session.
            for tool in &prepared_tools {
                // Inline/builtin tools without a script never use a subprocess
                // handler, so they do not require an in-process executor.
                if tool.script_path.is_none() {
                    continue;
                }
                let preserved = tool.check_existing
                    && self.registry.get_action(&tool.action_name, None).is_some();
                if preserved {
                    continue;
                }
                if script_executor.is_none()
                    && (tool.thread_affinity.is_main() || tool.requires_in_process)
                {
                    return Err(format!(
                        "Tool '{}' requires a persistent in-process executor, but none is set. \
                         Ensure the DCC adapter calls set_in_process_executor() before loading this stateful skill.",
                        tool.action_name
                    ));
                }
            }

            let mut notices = Vec::new();
            if let Some(group) = target_group {
                let (_, n) = self.activate_skill_group_inner(skill_name, group);
                notices.extend(n);
            } else if activate_groups {
                notices.extend(activate_skill_groups_inner(self, skill_name, metadata));
            } else {
                for group in &metadata.groups {
                    if group.default_active {
                        let (_, n) = self.activate_skill_group_inner(skill_name, &group.name);
                        notices.extend(n);
                    }
                }
            }

            for tool in prepared_tools {
                // Guard: if a tool with the same name is already registered (e.g.
                // a builtin inline handler from register_diagnostic_mcp_tools),
                // skip the YAML-skill overwrite so the original entry — and its
                // handler binding — is preserved.  GH-1696
                if tool.check_existing
                    && self.registry.get_action(&tool.action_name, None).is_some()
                {
                    tracing::debug!(
                        tool = %tool.action_name,
                        skill = %skill_name,
                        "Skipping YAML-skill tool registration — already registered (likely builtin inline handler)"
                    );
                    registered.push(tool.action_name);
                    continue;
                }

                self.registry.register_action(tool.meta);

                if let (Some(dispatcher), Some(script_path)) = (&self.dispatcher, tool.script_path)
                {
                    let script_path_owned = script_path;
                    let action_name_clone = tool.action_name.clone();
                    let dcc_owned = metadata.dcc.clone();
                    if let Some(executor) = script_executor.clone() {
                        let context = execute::ScriptExecutionContext {
                            action_name: tool.action_name.clone(),
                            skill_name: Some(skill_name.to_string()),
                            thread_affinity: tool.thread_affinity,
                            enforce_thread_affinity: tool.enforce_thread_affinity,
                            execution: tool.execution,
                            timeout_hint_secs: tool.timeout_hint_secs,
                            job_strategy: tool.job_strategy,
                        };
                        dispatcher.register_handler_for_dcc(
                            &dcc_owned,
                            &action_name_clone,
                            move |params| {
                                executor(script_path_owned.clone(), params, context.clone())
                            },
                        );
                    } else if tool.use_timeout_executor {
                        let timeout_hint_secs = tool.timeout_hint_secs;
                        let scope = dcc_owned.clone();
                        dispatcher.register_handler_for_dcc(
                            &scope,
                            &action_name_clone,
                            move |params| {
                                execute_script_with_timeout(
                                    &script_path_owned,
                                    params,
                                    Some(dcc_owned.as_str()),
                                    timeout_hint_secs,
                                )
                            },
                        );
                    } else {
                        let scope = dcc_owned.clone();
                        dispatcher.register_handler_for_dcc(
                            &scope,
                            &action_name_clone,
                            move |params| {
                                execute_script(&script_path_owned, params, Some(dcc_owned.as_str()))
                            },
                        );
                    }
                }

                registered.push(tool.action_name);
            }

            if let Some(mut entry) = self.entries.get_mut(skill_name) {
                let entry_mut = Arc::make_mut(entry.value_mut());
                entry_mut.metadata = metadata.clone();
                entry_mut.field_tokens = field_tokens;
                entry_mut.doc_len = doc_len;
                entry_mut.ranking_tokens = ranking_tokens;
                entry_mut.runtime_reports = runtime_reports;
                entry_mut.runtime_summary = runtime_summary;
                entry_mut.state = SkillState::Loaded;
                entry_mut.registered_tools = registered.clone();
            }
            self.shard_move(skill_name, &prev_dcc, &metadata.dcc);
            self.loaded.insert(skill_name.to_string());
            self.bump_generation();
            notices
        };

        // Deliver this load's own notification batch before the group-activation
        // hooks, which may reentrantly unload the skill now that it is committed.
        // The group state itself was already activated inside the lock above;
        // only observer callback order changes here. This keeps the load's
        // `after_load` / `skill.loaded` notifications ahead of any nested
        // unload notification instead of letting the reentrant call overtake
        // them.
        self.notify_after_load_hook(skill_name, metadata, &registered);

        let handler_mode = match (&self.dispatcher, &script_executor) {
            (Some(_), Some(_)) => "in-process",
            (Some(_), None) => "subprocess",
            (None, _) => "none",
        };
        let registered_tool_count = registered.len();
        self.emit_skill_event(
            "skill.loaded",
            skill_name,
            Some(metadata),
            json!({
                "registered_tools": registered.clone(),
                "registered_tool_count": registered_tool_count,
                "handler_mode": handler_mode,
            }),
        );
        tracing::info!(
            "SkillCatalog: loaded skill '{}' ({} tools registered, handlers: {})",
            skill_name,
            registered.len(),
            handler_mode,
        );

        self.emit_group_hook_notices(group_notices);

        Ok(LoadMetadataOutcome::Done(registered))
    }

    /// Load multiple skills at once.
    pub fn load_skills(
        &self,
        skill_names: &[String],
    ) -> std::collections::HashMap<String, Result<Vec<String>, String>> {
        let mut results = std::collections::HashMap::new();
        for name in skill_names {
            results.insert(name.clone(), self.load_skill(name));
        }
        results
    }

    fn unload_skill_locked(&self, skill_name: &str) -> Result<UnloadOutcome, String> {
        if !self.loaded.contains(skill_name) {
            return Err(format!("Skill '{skill_name}' is not loaded"));
        }
        let (metadata, action_names) = self
            .entries
            .get(skill_name)
            .map(|entry| (Some(entry.metadata.clone()), entry.registered_tools.clone()))
            .unwrap_or((None, Vec::new()));

        // Snapshot the DCC scopes this skill owns before unregistering. A
        // same-name action may be registered by several skills for different
        // hosts; the global entry can belong to another skill, so it is not
        // an ownership signal. An action whose registry entry belongs to
        // another owner (for example an inline builtin diagnostic handler
        // registered by register_diagnostic_mcp_tools, GH-1696) was merely
        // borrowed on load — the registration guard skipped installing a
        // handler — so removing it here would leave the action visible in
        // tools/list but not callable, and reload would not restore it.
        let owned_scopes: Vec<(String, Vec<String>)> = action_names
            .iter()
            .map(|name| {
                (
                    name.clone(),
                    self.registry.dccs_owned_by_skill(name, skill_name),
                )
            })
            .collect();

        let scoped_prefix = format!("{skill_name}:");
        let scoped_groups: Vec<_> = self
            .active_groups
            .iter()
            .filter_map(|key| key.strip_prefix(&scoped_prefix).map(str::to_string))
            .collect();
        let mut group_notices = Vec::new();
        for group_name in scoped_groups {
            let (_, notices) = self.deactivate_skill_group_inner(skill_name, &group_name);
            group_notices.extend(notices);
        }

        let count = self.registry.unregister_skill(skill_name);

        if let Some(dispatcher) = &self.dispatcher {
            for (name, dccs) in &owned_scopes {
                if dccs.is_empty() {
                    continue;
                }
                for dcc in dccs {
                    // Remove every owned scope binding, including the empty
                    // (untyped) key. A stale untyped scoped handler would keep
                    // executing after unload when the tool name is later
                    // re-registered. The global handlers map is separate and
                    // is handled below only when no scoped entry survives.
                    dispatcher.remove_handler_for_dcc(dcc, name);
                }
                // Drop the global fallback only when no scoped entry survives.
                // Otherwise it must stay paired with the surviving host's
                // metadata so an unscoped list/call keeps agreeing.
                if !self.registry.has_scoped_action(name) {
                    dispatcher.remove_handler(name);
                }
                // A host adapter may replace this action's handler under its
                // own DCC scope, which the skill never owned and the owned
                // scopes above do not include. Once the registration is gone
                // that override is orphaned and would run stale code after a
                // reload. Clear only bindings with no surviving registration
                // so other hosts' valid scoped handlers stay intact.
                dispatcher.remove_orphaned_scoped_handlers_for(name);
            }
        }

        self.loaded.remove(skill_name);
        self.bump_generation();

        if let Some(mut entry) = self.entries.get_mut(skill_name) {
            let entry_mut = Arc::make_mut(entry.value_mut());
            entry_mut.state = SkillState::Discovered;
            entry_mut.registered_tools.clear();
        }

        Ok(UnloadOutcome {
            count,
            metadata,
            action_names,
            group_notices,
        })
    }

    fn finish_unload_notifications(&self, skill_name: &str, outcome: UnloadOutcome) -> usize {
        self.emit_group_hook_notices(outcome.group_notices);
        self.emit_skill_event(
            "skill.unloaded",
            skill_name,
            outcome.metadata.as_ref(),
            json!({
                "registered_tools": outcome.action_names,
                "removed_tool_count": outcome.count,
            }),
        );
        self.notify_after_unload_hook(skill_name, &outcome.action_names);
        tracing::info!(
            "SkillCatalog: unloaded skill '{}' ({} tools removed)",
            skill_name,
            outcome.count
        );
        outcome.count
    }

    /// Unload a skill — removes its tools from ToolRegistry and dispatcher.
    pub fn unload_skill(&self, skill_name: &str) -> Result<usize, String> {
        let outcome = {
            let _state_guard = self.load_state_lock.lock();
            self.unload_skill_locked(skill_name)?
        };
        Ok(self.finish_unload_notifications(skill_name, outcome))
    }

    pub(super) fn remove_skill_locked(&self, skill_name: &str) -> RemoveOutcome {
        let unload_outcome = if self.loaded.contains(skill_name) {
            self.unload_skill_locked(skill_name).ok()
        } else {
            None
        };
        let scoped_prefix = format!("{skill_name}:");
        let leftover_keys: Vec<String> = self
            .active_groups
            .iter()
            .filter(|key| key.starts_with(&scoped_prefix))
            .map(|key| key.key().clone())
            .collect();
        let mut extra_group_notices = Vec::new();
        for key in leftover_keys {
            if self.active_groups.remove(&key).is_some() {
                extra_group_notices.push(super::groups::GroupHookNotice::Scoped(key, false));
            }
        }
        self.skipped.remove(skill_name);
        let removed = self.entries.remove(skill_name);
        if let Some((_, ref entry)) = removed {
            self.shard_remove(skill_name, &entry.metadata.dcc);
        }
        RemoveOutcome {
            unload_outcome,
            extra_group_notices,
            removed,
        }
    }

    pub(super) fn finish_remove_notifications(
        &self,
        skill_name: &str,
        outcome: RemoveOutcome,
    ) -> bool {
        if let Some(unload_outcome) = outcome.unload_outcome {
            let _ = self.finish_unload_notifications(skill_name, unload_outcome);
        }
        self.emit_group_hook_notices(outcome.extra_group_notices);
        outcome.removed.is_some()
    }

    /// Remove a skill from the catalog entirely.
    pub fn remove_skill(&self, skill_name: &str) -> bool {
        let outcome = {
            let _state_guard = self.load_state_lock.lock();
            self.remove_skill_locked(skill_name)
        };
        let removed = self.finish_remove_notifications(skill_name, outcome);
        if removed {
            self.refresh_dependency_states();
            self.bump_generation();
        }
        removed
    }

    /// Clear all skills from the catalog.
    pub fn clear(&self) {
        let (unload_outcomes, extra_group_notices) = {
            let _state_guard = self.load_state_lock.lock();
            let loaded_names: Vec<String> = self
                .loaded
                .iter()
                .map(|entry| entry.key().clone())
                .collect();
            let mut unload_outcomes = Vec::with_capacity(loaded_names.len());
            for name in loaded_names {
                if let Ok(outcome) = self.unload_skill_locked(&name) {
                    unload_outcomes.push((name, outcome));
                }
            }
            // Clear any remaining active group keys (e.g. legacy bare group
            // keys) under `load_state_lock`, emitting notices after drop.
            let remaining_groups: Vec<String> = self
                .active_groups
                .iter()
                .map(|key| key.key().clone())
                .collect();
            let mut extra_group_notices = Vec::new();
            for key in remaining_groups {
                if self.active_groups.remove(&key).is_some() {
                    if let Some((_, group_name)) = key.rsplit_once(':') {
                        extra_group_notices.push(super::groups::GroupHookNotice::Public(
                            group_name.to_string(),
                            false,
                        ));
                    } else {
                        extra_group_notices
                            .push(super::groups::GroupHookNotice::Public(key.clone(), false));
                    }
                    extra_group_notices.push(super::groups::GroupHookNotice::Scoped(key, false));
                }
            }
            self.loaded.clear();
            self.entries.clear();
            self.skipped.clear();
            self.dcc_shards.clear();
            (unload_outcomes, extra_group_notices)
        };

        for (name, outcome) in unload_outcomes {
            let _ = self.finish_unload_notifications(&name, outcome);
        }
        self.bump_generation();
        self.emit_group_hook_notices(extra_group_notices);
    }

    /// Replay a persisted set of loaded skills + active groups (#1405).
    ///
    /// Walks `state.skills` in order and attempts to re-load each one
    /// using `load_skill_with_options(name, false)`, then clears each
    /// skill's default-active groups before replaying the explicit
    /// `state.active_groups` set.
    ///
    /// The `policy` argument decides how to treat a record whose on-disk
    /// version differs from the one that was persisted:
    ///
    /// * [`crate::catalog::LoadReplayPolicy::SkipOnDrift`] (default) — the
    ///   record is added to [`ReplayReport::skipped_drift`] with a warning.
    /// * [`crate::catalog::LoadReplayPolicy::RequireExactVersion`] — same
    ///   as above. Embedders who want a fatal startup can inspect the
    ///   returned report and refuse to serve traffic.
    /// * [`crate::catalog::LoadReplayPolicy::IgnoreVersion`] — drift is
    ///   ignored and the on-disk version is loaded.
    ///
    /// During the catalog calls, the existing after-load /
    /// after-group-change hooks **fire as usual**. Hosts that want to
    /// avoid an immediate re-persistence round-trip should temporarily
    /// clear those hooks (or use a guard) before calling this method.
    pub fn replay_loaded(
        &self,
        state: &super::persistence::PersistedCatalogState,
        policy: super::persistence::LoadReplayPolicy,
    ) -> super::persistence::ReplayReport {
        use super::persistence::{DriftRecord, FailedRecord, LoadReplayPolicy, ReplayReport};

        let mut report = ReplayReport::default();
        for record in &state.skills {
            let Some(entry) = self.entries.get(&record.name).map(|e| e.value().clone()) else {
                tracing::warn!(
                    skill = %record.name,
                    "SkillCatalog::replay_loaded: skipping — skill not found in catalog"
                );
                report.missing.push(record.name.clone());
                continue;
            };

            let current_version = entry.metadata.version.clone();
            let drift_detected = match (&record.version, policy) {
                (Some(persisted), LoadReplayPolicy::SkipOnDrift)
                | (Some(persisted), LoadReplayPolicy::RequireExactVersion) => {
                    persisted.as_str() != current_version.as_str()
                }
                _ => false,
            };

            if drift_detected {
                tracing::warn!(
                    skill = %record.name,
                    persisted = ?record.version,
                    current = %current_version,
                    "SkillCatalog::replay_loaded: skipping — persisted version differs"
                );
                report.skipped_drift.push(DriftRecord {
                    name: record.name.clone(),
                    persisted_version: record.version.clone(),
                    current_version,
                });
                continue;
            }

            match self.load_skill_with_options(&record.name, false) {
                Ok(_) => {
                    for group in &entry.metadata.groups {
                        self.deactivate_skill_group(&record.name, &group.name);
                    }
                    report.loaded.push(record.name.clone());
                }
                Err(err) => {
                    tracing::warn!(
                        skill = %record.name,
                        error = %err,
                        "SkillCatalog::replay_loaded: load_skill returned an error"
                    );
                    report.failed.push(FailedRecord {
                        name: record.name.clone(),
                        error: err,
                    });
                }
            }
        }

        // Replay scoped keys only for skills that were restored successfully.
        // Bare names remain supported for legacy catalog-wide snapshots.
        for group in &state.active_groups {
            if let Some((skill, name)) = group.split_once(':') {
                let (activated, notices) = {
                    let _state_guard = self.load_state_lock.lock();
                    if !self.loaded.contains(skill) || !self.has_skill_group(skill, name) {
                        (false, Vec::new())
                    } else {
                        let (_, notices) = self.activate_skill_group_inner(skill, name);
                        (true, notices)
                    }
                };
                if !activated {
                    continue;
                }
                self.emit_group_hook_notices(notices);
            } else {
                self.activate_group(group);
            }
            report.activated_groups.push(group.clone());
        }

        tracing::info!(
            loaded = report.loaded.len(),
            missing = report.missing.len(),
            skipped_drift = report.skipped_drift.len(),
            failed = report.failed.len(),
            activated_groups = report.activated_groups.len(),
            "SkillCatalog::replay_loaded: complete"
        );
        report
    }
}

fn merged_search_aliases(skill_aliases: &[String], tool_aliases: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(skill_aliases.len() + tool_aliases.len());
    let mut seen = std::collections::HashSet::new();
    for alias in skill_aliases.iter().chain(tool_aliases.iter()) {
        let trimmed = alias.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(trimmed.to_string());
        }
    }
    out.truncate(24);
    out
}

fn skill_event_payload(
    skill_name: &str,
    metadata: Option<&SkillMetadata>,
    attributes: Value,
) -> (Value, Value) {
    let mut source = Map::new();
    let mut attrs = attributes.as_object().cloned().unwrap_or_default();
    attrs.insert("skill_name".to_string(), json!(skill_name));

    if let Some(metadata) = metadata {
        if !metadata.dcc.is_empty() {
            source.insert("dcc_type".to_string(), json!(metadata.dcc));
            attrs.insert("dcc_type".to_string(), json!(metadata.dcc));
        }
        if !metadata.version.is_empty() {
            attrs.insert("version".to_string(), json!(metadata.version));
        }
        if !metadata.skill_path.is_empty() {
            attrs.insert("skill_path".to_string(), json!(metadata.skill_path));
        }
        attrs.insert(
            "declared_tool_count".to_string(),
            json!(metadata.tools.len()),
        );
    }

    (Value::Object(source), Value::Object(attrs))
}
