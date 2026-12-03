use super::*;
use dcc_mcp_gateway_search::{
    CuaRuntimeProbe, SearchFallback, SearchQuery as RankingQuery, SearchRecord, rank_all,
    resolve_fallback_among,
};

#[derive(Clone)]
struct SkillSearchRecord<'a> {
    index: usize,
    metadata: &'a SkillMetadata,
    scope: SkillScope,
    path_source: scoring::SkillPathSource,
    search_tokens: &'a [String],
}

impl SearchRecord for SkillSearchRecord<'_> {
    fn tool_slug(&self) -> &str {
        &self.metadata.name
    }

    fn backend_tool(&self) -> &str {
        &self.metadata.name
    }

    fn summary(&self) -> &str {
        &self.metadata.description
    }

    fn skill_name(&self) -> Option<&str> {
        Some(&self.metadata.name)
    }

    fn tags(&self) -> &[String] {
        &self.metadata.tags
    }

    fn search_tokens(&self) -> &[String] {
        self.search_tokens
    }

    fn search_aliases(&self) -> &[String] {
        &self.metadata.search_aliases
    }

    fn dcc_type(&self) -> &str {
        &self.metadata.dcc
    }

    fn instance_id(&self) -> uuid::Uuid {
        uuid::Uuid::nil()
    }

    fn loaded(&self) -> bool {
        true
    }

    fn rank_layer(&self) -> Option<&str> {
        self.metadata.layer.as_deref()
    }

    fn rank_path_source(&self) -> Option<&str> {
        Some(self.path_source.label())
    }

    fn rank_scope(&self) -> u8 {
        self.scope as u8
    }

    fn executable_interface_count(&self) -> Option<usize> {
        // `tools.yaml` entries / tool declarations are the only things a caller
        // can invoke. A skill with none of them matches text but cannot act,
        // which is exactly the case the `dcc-cua` fallback exists for.
        Some(self.metadata.tools.len())
    }
}

#[path = "catalog_discovery.rs"]
mod discovery_impl;
#[path = "catalog_loading.rs"]
mod loading_impl;

impl SkillCatalog {
    /// Unified skill discovery (issue #340).
    ///
    /// Behaviour:
    /// - `query` / `tags` / `dcc` are AND-ed through the shared fuzzy scorer that
    ///   tokenises name, tags, search_hint, description, sibling `tools.yaml`
    ///   entries (tool names + descriptions) and `dcc`.
    ///   See [`scoring`] for weights, tie-breaks and the exact-name fast path.
    /// - `scope` restricts the result to one [`SkillScope`] level. The filter
    ///   is applied post-ranking so high-scoring skills from other scopes
    ///   don't shuffle the order.
    /// - Empty `query` with no other filters returns the whole catalog
    ///   sorted by scope precedence (Admin > System > User > Repo) then
    ///   alphabetical name — the "discovery mode" entry point for agents.
    /// - `limit` caps the number of summaries returned; `None` means no cap.
    pub fn search_skills(
        &self,
        query: Option<&str>,
        tags: &[&str],
        dcc: Option<&str>,
        scope: Option<SkillScope>,
        limit: Option<usize>,
    ) -> Vec<SkillSummary> {
        self.search_skills_inner(query, tags, dcc, scope, limit, None)
            .hits
    }

    /// [`Self::search_skills`] plus the explicit `dcc-cua` routing contract
    /// (PIP-3702).
    ///
    /// Identical ranking to [`Self::search_skills`]; the only difference is
    /// that the response carries `fallback` advice when the catalog cannot
    /// serve the request — no candidate, only lexical near-misses, or a
    /// top hit that declares no callable tool. The criteria and thresholds
    /// live in `dcc-mcp-gateway-search`'s `policy` module.
    ///
    /// `probe` is consulted only when the criteria fire. Pass
    /// [`dcc_mcp_gateway_search::StaticCuaProbe::ready`] when the caller has
    /// already established runtime availability, or
    /// [`dcc_mcp_gateway_search::CliCuaProbe`] to check the official component
    /// contract.
    #[must_use]
    pub fn search_skills_with_fallback(
        &self,
        query: Option<&str>,
        tags: &[&str],
        dcc: Option<&str>,
        scope: Option<SkillScope>,
        limit: Option<usize>,
        probe: &dyn CuaRuntimeProbe,
    ) -> SkillSearchResult {
        self.search_skills_inner(query, tags, dcc, scope, limit, Some(probe))
    }

    fn search_skills_inner(
        &self,
        query: Option<&str>,
        tags: &[&str],
        dcc: Option<&str>,
        scope: Option<SkillScope>,
        limit: Option<usize>,
        probe: Option<&dyn CuaRuntimeProbe>,
    ) -> SkillSearchResult {
        // ── 0. dcc shard fast-path (PIP-2470) ──
        //
        // Snapshot matching names from `dcc_shards`, drop the shard guard, and
        // then fetch only those keys from `self.entries` (O(|shard|)) so no two
        // DashMap guards are ever held simultaneously.
        let dcc_key = dcc
            .filter(|d| !d.is_empty())
            .map(|d| d.to_ascii_lowercase());

        let q_trim = query.map(str::trim).unwrap_or("");
        let candidates: Vec<Arc<SkillEntry>> = match &dcc_key {
            Some(key) => {
                let shard_names: Vec<String> = match self.dcc_shards.get(key) {
                    Some(shard) => shard.iter().map(|n| n.key().clone()).collect(),
                    // No skills exist for this DCC at all. That is the outcome of
                    // the caller's own filter, not an unanswered request, so the
                    // fallback stays silent.
                    None => return SkillSearchResult::default(),
                };
                if shard_names.is_empty() {
                    return SkillSearchResult::default();
                }
                shard_names
                    .iter()
                    .filter_map(|name| {
                        self.entries
                            .get(name)
                            .map(|e| Arc::clone(e.value()))
                            .filter(|entry| entry.metadata.dcc.eq_ignore_ascii_case(key))
                    })
                    .collect()
            }
            None => self.entries.iter().map(|e| Arc::clone(e.value())).collect(),
        };

        // ── 1. No query → filter, sort, limit, then project summaries ──
        if q_trim.is_empty() {
            let mut matching: Vec<Arc<SkillEntry>> = candidates
                .into_iter()
                .filter(|entry| {
                    !tags.iter().any(|tag| {
                        !entry
                            .metadata
                            .tags
                            .iter()
                            .any(|value| value.eq_ignore_ascii_case(tag))
                    })
                })
                .filter(|entry| scope.is_none_or(|value| value == entry.scope))
                .collect();
            matching.sort_by(|a, b| {
                b.scope
                    .cmp(&a.scope)
                    .then_with(|| a.metadata.name.cmp(&b.metadata.name))
            });
            // Discovery mode: an empty query is a browse request, never an
            // unanswered one, so no fallback advice is attached.
            return SkillSearchResult::from_hits(
                matching
                    .into_iter()
                    .take(limit.unwrap_or(usize::MAX))
                    .map(|entry| helpers::skill_entry_to_summary(&entry))
                    .collect(),
            );
        }

        // ── 2. Pre-filter by tags ──
        // Fuzzy matching cannot safely use the exact-token inverted index:
        // pruning first would discard the typo/prefix candidates that the
        // shared scorer is specifically responsible for recalling.
        let prefiltered: Vec<Arc<SkillEntry>> = candidates
            .into_iter()
            .filter(|entry| {
                !tags.iter().any(|tag| {
                    !entry
                        .metadata
                        .tags
                        .iter()
                        .any(|value| value.eq_ignore_ascii_case(tag))
                })
            })
            .collect();

        // ── 3. Shared scoring (with central rank policy, #1398/#2184) ──
        //
        // When the caller filters by a known layer name through `tags`,
        // they have explicitly asked to browse that layer — bypass the
        // policy so the raw scorer order is honoured inside the filtered
        // slice. Otherwise apply the penalty so infrastructure / example
        // skills behave as the documented "fallback" tier.
        let layer_filter_explicit = tags.iter().any(|t| {
            let l = t.to_ascii_lowercase();
            matches!(
                l.as_str(),
                scoring::LAYER_DOMAIN
                    | scoring::LAYER_THIN_HARNESS
                    | scoring::LAYER_INFRASTRUCTURE
                    | scoring::LAYER_EXAMPLE
            )
        });

        let records: Vec<SkillSearchRecord<'_>> = prefiltered
            .iter()
            .enumerate()
            .map(|(index, entry)| SkillSearchRecord {
                index,
                metadata: &entry.metadata,
                scope: entry.scope,
                path_source: entry.path_source,
                search_tokens: &entry.ranking_tokens,
            })
            .collect();
        let ranked_hits = rank_all(
            &records,
            &RankingQuery {
                query: q_trim.to_string(),
                tags: if layer_filter_explicit {
                    tags.iter().map(|tag| (*tag).to_string()).collect()
                } else {
                    Vec::new()
                },
                ..RankingQuery::default()
            },
        );
        // ── 3b. Explicit dcc-cua fallback (PIP-3702) ──
        //
        // Judged on the *ranked* hits, before the limit, so a page-size
        // narrowing can never manufacture a fallback. The criteria themselves
        // live in `dcc-mcp-gateway-search::policy`.
        let fallback: Option<SearchFallback> = probe.and_then(|probe| {
            // Judge the SAME rows the caller is about to receive.
            //
            // `scope` is applied in step 4, after ranking, so `ranked_hits` is
            // still unfiltered here. Judging it directly would let an
            // out-of-scope row become the top-1 the route is classified on:
            // a `scope=` response could then carry in-scope hits that have
            // perfectly good tools alongside
            // `fallback.reason = "no_executable_interface"`, whose message
            // flatly says the closest match declares no callable tool. A
            // contradiction is worse than no explanation, which is the whole
            // point of the reason code.
            let in_scope: Vec<&dcc_mcp_gateway_search::SearchHit<SkillSearchRecord<'_>>> =
                match scope {
                    None => ranked_hits.iter().collect(),
                    Some(scope_filter) => {
                        let label = scope_filter.label();
                        ranked_hits
                            .iter()
                            .filter(|hit| {
                                prefiltered[hit.record.index]
                                    .scope
                                    .label()
                                    .eq_ignore_ascii_case(label)
                            })
                            .collect()
                    }
                };
            // Candidates that survive every narrowing the caller asked for.
            // Zero means the shard/tag/dcc/scope filters excluded everything,
            // or the catalog is empty — a discovery or configuration problem,
            // not a routing decision.
            let candidates = match scope {
                None => prefiltered.len(),
                Some(scope_filter) => {
                    let label = scope_filter.label();
                    prefiltered
                        .iter()
                        .filter(|entry| entry.scope.label().eq_ignore_ascii_case(label))
                        .count()
                }
            };
            resolve_fallback_among(&in_scope, q_trim, candidates, probe)
        });

        // ── 4. Scope filter (post-ranking) + Limit + Summary projection ──
        let hits: Vec<SkillSummary> = ranked_hits
            .into_iter()
            .filter(|hit| {
                scope.is_none_or(|scope_filter| {
                    prefiltered[hit.record.index]
                        .scope
                        .label()
                        .eq_ignore_ascii_case(scope_filter.label())
                })
            })
            .take(limit.unwrap_or(usize::MAX))
            .map(|hit| helpers::skill_entry_to_summary(&prefiltered[hit.record.index]))
            .collect();
        SkillSearchResult { hits, fallback }
    }

    /// List all skills with their load status.
    pub fn list_skills(&self, status: Option<&str>) -> Vec<SkillSummary> {
        let snapshot: Vec<Arc<SkillEntry>> = self
            .entries
            .iter()
            .filter(|entry| {
                let state = &entry.value().state;
                match status {
                    Some("loaded") => state == &SkillState::Loaded,
                    Some("unloaded") => !matches!(state, SkillState::Loaded | SkillState::Error(_)),
                    Some("discovered") => state == &SkillState::Discovered,
                    Some("pending_deps") => matches!(state, SkillState::PendingDeps { .. }),
                    Some("error") => matches!(state, SkillState::Error(_)),
                    _ => true, // "all" or None
                }
            })
            .map(|entry| Arc::clone(entry.value()))
            .collect();
        snapshot
            .iter()
            .map(|entry| helpers::skill_entry_to_summary(entry))
            .collect()
    }

    /// Return safe diagnostics for skill directories that were scanned but
    /// rejected by the loader.
    pub fn skipped_skill_diagnostics(
        &self,
        query: Option<&str>,
        limit: Option<usize>,
    ) -> Vec<SkippedSkillDiagnostic> {
        let mut diagnostics: Vec<SkippedSkillDiagnostic> = self
            .skipped
            .iter()
            .filter(|entry| entry.value().matches_query(query))
            .map(|entry| entry.value().clone())
            .collect();
        diagnostics.sort_by(|a, b| a.skill_name.cmp(&b.skill_name));
        if let Some(limit) = limit {
            diagnostics.truncate(limit);
        }
        diagnostics
    }

    /// Return a skipped diagnostic for an exact skill name or directory name.
    pub fn skipped_skill_diagnostic(&self, skill_name: &str) -> Option<SkippedSkillDiagnostic> {
        if let Some(entry) = self.skipped.get(skill_name) {
            return Some(entry.value().clone());
        }
        let wanted = skill_name.trim();
        self.skipped
            .iter()
            .find(|entry| entry.directory_name.eq_ignore_ascii_case(wanted))
            .map(|entry| entry.value().clone())
    }

    /// Number of skipped skill diagnostics currently retained by the catalog.
    #[must_use]
    pub fn skipped_count(&self) -> usize {
        self.skipped.len()
    }

    /// Get detailed information about a specific skill, optionally reading `SKILL.md`.
    pub fn get_skill_info_with_options(
        &self,
        skill_name: &str,
        include_markdown: bool,
    ) -> Option<SkillDetail> {
        let entry = self
            .entries
            .get(skill_name)
            .map(|e| Arc::clone(e.value()))?;
        let skill_md_path = (!entry.metadata.skill_path.is_empty()).then(|| {
            std::path::Path::new(&entry.metadata.skill_path)
                .join(crate::constants::SKILL_METADATA_FILE)
        });
        let markdown = if include_markdown {
            skill_md_path
                .as_ref()
                .and_then(|path| std::fs::read_to_string(path).ok())
        } else {
            None
        };
        Some(SkillDetail {
            name: entry.metadata.name.clone(),
            description: entry.metadata.description.clone(),
            tags: entry.metadata.tags.clone(),
            search_aliases: entry.metadata.search_aliases.clone(),
            dcc: entry.metadata.dcc.clone(),
            version: entry.metadata.version.clone(),
            depends: entry.metadata.depends.clone(),
            skill_path: entry.metadata.skill_path.clone(),
            skill_md_path: skill_md_path.map(|path| path.to_string_lossy().to_string()),
            markdown,
            scripts: entry.metadata.scripts.clone(),
            tools: entry.metadata.tools.clone(),
            groups: entry.metadata.groups.clone(),
            state: entry.state.to_string(),
            missing_dependencies: entry.state.missing_dependencies(),
            registered_tools: entry.registered_tools.clone(),
            scope: entry.scope.label().to_string(),
            implicit_invocation: entry
                .metadata
                .policy
                .as_ref()
                .map(|p| p.is_implicit_invocation_allowed())
                .unwrap_or(true),
            dependency_count: entry
                .metadata
                .external_deps
                .as_ref()
                .map(|d| d.tools.len())
                .unwrap_or(0),
            runtimes: entry.runtime_reports.clone(),
            runtime: entry.runtime_summary.clone(),
        })
    }

    /// Get detailed information about a specific skill.
    pub fn get_skill_info(&self, skill_name: &str) -> Option<SkillDetail> {
        self.get_skill_info_with_options(skill_name, true)
    }

    /// Get a mutable-by-copy skill metadata object for adapter-side policy changes.
    ///
    /// The returned [`SkillMetadata`] is detached from the catalog. Mutating it
    /// does not affect discovery state or registered tools until the caller
    /// passes it back through [`load_skill_object`](Self::load_skill_object).
    pub fn get_skill(&self, skill_name: &str) -> Option<SkillMetadata> {
        self.entries
            .get(skill_name)
            .map(|entry| entry.metadata.clone())
    }

    /// Get the number of skills in the catalog.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns true if the catalog is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Get the number of loaded skills.
    #[must_use]
    pub fn loaded_count(&self) -> usize {
        self.loaded.len()
    }

    /// Check whether a specific skill is loaded.
    #[must_use]
    pub fn is_loaded(&self, skill_name: &str) -> bool {
        self.loaded.contains(skill_name)
    }

    /// Run a closure against every loaded skill's [`SkillMetadata`].
    ///
    /// Used by the MCP prompts primitive (issues #351, #355) to walk the
    /// currently-loaded skills and lazily parse their sibling
    /// `prompts.yaml` files on `prompts/list`. Snapshots loaded `Arc<SkillEntry>`
    /// references and drops all `DashMap` guards before invoking `f`, so `f`
    /// may safely perform disk I/O or call back into the catalog.
    pub fn for_each_loaded_metadata<F: FnMut(&dcc_mcp_models::SkillMetadata)>(&self, mut f: F) {
        let loaded_entries: Vec<Arc<SkillEntry>> = self
            .entries
            .iter()
            .filter(|entry| entry.value().state == SkillState::Loaded)
            .map(|entry| Arc::clone(entry.value()))
            .collect();
        for entry in loaded_entries {
            f(&entry.metadata);
        }
    }

    /// Get a reference to the underlying ToolRegistry.
    pub fn registry(&self) -> &Arc<ToolRegistry> {
        &self.registry
    }

    /// Get a reference to the attached dispatcher, if any.
    pub fn dispatcher(&self) -> Option<&Arc<ToolDispatcher>> {
        self.dispatcher.as_ref()
    }

    /// Return the in-process lifecycle event bus.
    #[must_use]
    pub fn event_bus(&self) -> EventBus {
        self.event_bus.clone()
    }
}
