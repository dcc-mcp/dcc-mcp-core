//! Thread-safe capability index store.
//!
//! The index is organised **by instance** so a single backend losing
//! its SSE heartbeat can be evicted in O(live actions) without
//! touching any other backend's records. Readers take a cheap
//! `parking_lot::RwLock` read guard on the whole map; writers lock the
//! whole map too but only for the O(n) bulk replace of a single
//! instance's slice.
//!
//! The external callers never hold a lock guard across an `.await`
//! point — every public method returns an owned snapshot or a closure
//! result so the lock never escapes the call stack.
//!
//! # Read-side wire types (issue #845)
//!
//! The lock-free state, [`InstanceFingerprint`], and [`IndexSnapshot`] live in
//! [`dcc_mcp_gateway_core::capability::index`] so external Rust
//! tooling can consume the snapshot shape without depending on this
//! crate's tokio / axum / parking_lot footprint. They are re-exported
//! below to keep the historical
//! `crate::gateway::capability::index::{InstanceFingerprint,
//! IndexSnapshot}` paths working unchanged.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use arc_swap::ArcSwap;
use dashmap::DashMap;
use parking_lot::RwLock;
use tokio::sync::{Mutex, watch};
use uuid::Uuid;

use super::record::CapabilityRecord;

use dcc_mcp_gateway_core::capability::index::CapabilityIndexState;
pub use dcc_mcp_gateway_core::capability::index::{
    IndexSnapshot, InstanceFingerprint, InstanceTombstone,
};

/// Immutable published snapshot + precomputed generation published atomically on write.
#[derive(Debug, Clone)]
pub struct PublishedIndex {
    pub snapshot: Arc<IndexSnapshot>,
    pub generation: String,
    pub revision: u64,
}

/// Coordinates single-flight coalescing for `refresh_all_live_backends*`.
pub(crate) struct InFlightFullRefresh {
    pub(crate) done_rx: watch::Receiver<bool>,
    pub(crate) trailing_rerun: AtomicBool,
}

/// The canonical gateway-scoped capability index.
///
/// One `CapabilityIndex` is owned by `GatewayState` and shared with
/// every REST / MCP handler through `Arc<CapabilityIndex>`. Refresh
/// loops write through the same handle.
pub struct CapabilityIndex {
    /// Per-instance records, keyed by the UUID that
    /// [`dcc_mcp_transport`] assigns to each `ServiceEntry`.
    inner: RwLock<CapabilityIndexState>,
    /// Lock-free published snapshot + precomputed generation string,
    /// swapped atomically whenever `inner` mutates.
    published: ArcSwap<PublishedIndex>,
    /// Process-unique identity plus a monotonic content revision.
    generation_seed: Uuid,
    revision: AtomicU64,
    /// Serialises backend refreshes and remembers the last completed live set.
    pub(crate) refresh_checkpoint: Mutex<Option<(Instant, Vec<Uuid>)>>,
    /// Single-flight coordinator for concurrent full-fleet refreshes.
    pub(crate) in_flight_full_refresh: parking_lot::Mutex<Option<Arc<InFlightFullRefresh>>>,
    /// Serialises refreshes of the same backend without coupling unrelated DCCs.
    refresh_gates: DashMap<Uuid, Arc<Mutex<()>>>,
    /// Last completed discovery refresh per backend.
    search_refresh_completed: RwLock<HashMap<Uuid, Instant>>,
    /// Cached backend `/v1/search` ETag per instance for `If-None-Match` / 304.
    instance_etags: RwLock<HashMap<Uuid, String>>,
    /// Timestamp (epoch ms) of the last completed admin capability/skill-path refresh.
    last_admin_refresh: RwLock<Option<u64>>,
}

impl CapabilityIndex {
    /// Create an empty index.
    pub fn new() -> Self {
        let generation_seed = Uuid::new_v4();
        let initial_generation = format!("{}:{:016x}", generation_seed.simple(), 0u64);
        let initial_published = Arc::new(PublishedIndex {
            snapshot: Arc::new(IndexSnapshot::default()),
            generation: initial_generation,
            revision: 0,
        });
        Self {
            inner: RwLock::new(CapabilityIndexState::default()),
            published: ArcSwap::new(initial_published),
            generation_seed,
            revision: AtomicU64::new(0),
            refresh_checkpoint: Mutex::new(None),
            in_flight_full_refresh: parking_lot::Mutex::new(None),
            refresh_gates: DashMap::new(),
            search_refresh_completed: RwLock::new(HashMap::new()),
            instance_etags: RwLock::new(HashMap::new()),
            last_admin_refresh: RwLock::new(None),
        }
    }

    /// Install the permanent Gateway slice before any registry refresh runs.
    pub(crate) fn with_gateway_capabilities() -> Self {
        use crate::gateway::publications::{CAPABILITIES, OWNER};
        let index = Self::new();
        {
            let mut state = index.inner.write();
            state.upsert_instance(
                OWNER,
                CAPABILITIES.records.clone(),
                CAPABILITIES.fingerprint,
            );
            index.publish_locked(&state);
        }
        index
    }

    pub(crate) fn refresh_gate(&self, instance_id: Uuid) -> Arc<Mutex<()>> {
        self.refresh_gates
            .entry(instance_id)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Replace every record owned by `instance_id` with `records`,
    /// returning the previous fingerprint (if any) so refresh loops
    /// can log transitions.
    ///
    /// Passing an empty `records` slice **removes** the instance from
    /// the index — the caller is expected to use
    /// [`Self::remove_instance`] in that case for clarity, but we
    /// accept an empty slice defensively so a racy refresh cannot
    /// leave dangling rows.
    pub fn upsert_instance(
        &self,
        instance_id: Uuid,
        records: Vec<CapabilityRecord>,
        fingerprint: InstanceFingerprint,
    ) -> Option<InstanceFingerprint> {
        if instance_id == crate::gateway::publications::OWNER {
            return self.fingerprint_for(instance_id);
        }
        let is_empty = records.is_empty();
        let mut guard = self.inner.write();
        let (previous, changed) = guard.upsert_instance(instance_id, records, fingerprint);
        if changed {
            self.publish_locked(&guard);
        }
        drop(guard);
        if is_empty {
            self.instance_etags.write().remove(&instance_id);
        }
        previous
    }

    /// Drop every record belonging to `instance_id`. Returns `true`
    /// if the instance was present.
    pub fn remove_instance(&self, instance_id: Uuid) -> bool {
        if instance_id == crate::gateway::publications::OWNER {
            return false;
        }
        let mut guard = self.inner.write();
        let removed = guard.remove_instance(instance_id);
        if removed {
            self.publish_locked(&guard);
        }
        drop(guard);
        self.search_refresh_completed.write().remove(&instance_id);
        self.instance_etags.write().remove(&instance_id);
        removed
    }

    /// Drop one instance while retaining bounded lifecycle provenance.
    pub(crate) fn remove_instance_with_status(
        &self,
        instance_id: Uuid,
        previous_status: &str,
    ) -> bool {
        if instance_id == crate::gateway::publications::OWNER {
            return false;
        }
        let mut guard = self.inner.write();
        let (removed, changed) = guard.remove_instance_with_status(instance_id, previous_status);
        if changed {
            self.publish_locked(&guard);
        }
        drop(guard);
        self.search_refresh_completed.write().remove(&instance_id);
        self.instance_etags.write().remove(&instance_id);
        removed
    }

    pub(crate) fn etag_for(&self, instance_id: Uuid) -> Option<String> {
        self.instance_etags.read().get(&instance_id).cloned()
    }

    pub(crate) fn set_etag(&self, instance_id: Uuid, etag: Option<String>) {
        let mut guard = self.instance_etags.write();
        match etag {
            Some(tag) => {
                guard.insert(instance_id, tag);
            }
            None => {
                guard.remove(&instance_id);
            }
        }
    }

    /// Resolve the most recent lifecycle row by DCC and UUID/prefix.
    pub(crate) fn instance_tombstone(
        &self,
        dcc_type: &str,
        instance_hint: &str,
    ) -> Option<InstanceTombstone> {
        self.inner
            .read()
            .instance_tombstone(dcc_type, instance_hint)
    }

    /// Return indexed instance ids without cloning or sorting capability rows.
    pub(crate) fn instance_ids(&self) -> Vec<Uuid> {
        self.inner.read().instance_ids()
    }

    pub(crate) fn search_refresh_is_recent(
        &self,
        instance_id: Uuid,
        max_age: std::time::Duration,
    ) -> bool {
        self.search_refresh_completed
            .read()
            .get(&instance_id)
            .is_some_and(|completed_at| completed_at.elapsed() < max_age)
    }

    pub(crate) fn search_refresh_was_attempted(&self, instance_id: Uuid) -> bool {
        self.search_refresh_completed
            .read()
            .contains_key(&instance_id)
    }

    pub(crate) fn mark_search_refresh_completed(
        &self,
        instance_ids: impl IntoIterator<Item = Uuid>,
    ) {
        let completed_at = Instant::now();
        let mut guard = self.search_refresh_completed.write();
        for instance_id in instance_ids {
            guard.insert(instance_id, completed_at);
        }
    }

    #[cfg(test)]
    pub(crate) fn expire_search_refresh_for_test(&self, instance_id: Uuid) {
        self.search_refresh_completed.write().insert(
            instance_id,
            Instant::now() - std::time::Duration::from_secs(60),
        );
    }

    /// Lock-free snapshot read.
    ///
    /// Clones the outer `IndexSnapshot` handle (`Arc<[CapabilityRecord]>` +
    /// `Arc<SnapshotLookup>` + fingerprints map) from the currently published
    /// snapshot without locking or re-sorting.
    pub fn snapshot(&self) -> IndexSnapshot {
        self.published.load().snapshot.as_ref().clone()
    }

    /// Lock-free shared snapshot handle (zero `HashMap` or `Arc` deep-clone).
    #[must_use]
    pub fn snapshot_arc(&self) -> Arc<IndexSnapshot> {
        Arc::clone(&self.published.load().snapshot)
    }

    /// Return a coherent owned snapshot and its precomputed generation.
    pub fn snapshot_with_generation(&self) -> (IndexSnapshot, String) {
        let published = self.published.load();
        (
            published.snapshot.as_ref().clone(),
            published.generation.clone(),
        )
    }

    /// Return a coherent shared snapshot handle and its precomputed generation.
    #[must_use]
    pub fn snapshot_arc_with_generation(&self) -> (Arc<IndexSnapshot>, String) {
        let published = self.published.load();
        (
            Arc::clone(&published.snapshot),
            published.generation.clone(),
        )
    }

    /// Return the current opaque generation without locking or formatting.
    pub fn generation(&self) -> String {
        self.published.load().generation.clone()
    }

    /// Return the current monotonic index revision number.
    #[must_use]
    pub fn current_revision(&self) -> u64 {
        self.published.load().revision
    }

    /// Record that an admin-initiated or bootstrap capability refresh completed now.
    pub fn mark_admin_refreshed(&self) -> u64 {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        *self.last_admin_refresh.write() = Some(now_ms);
        now_ms
    }

    /// Epoch milliseconds of the last completed admin capability refresh, if any.
    #[must_use]
    pub fn last_admin_refresh_ms(&self) -> Option<u64> {
        *self.last_admin_refresh.read()
    }

    /// Whether an admin bootstrap or explicit refresh has already completed.
    #[must_use]
    pub fn has_admin_refreshed(&self) -> bool {
        self.last_admin_refresh.read().is_some()
    }

    fn publish_locked(&self, state: &CapabilityIndexState) {
        let rev = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
        let generation = self.generation_string(rev);
        let snapshot = Arc::new(state.snapshot());
        self.published.store(Arc::new(PublishedIndex {
            snapshot,
            generation,
            revision: rev,
        }));
    }

    fn generation_string(&self, revision: u64) -> String {
        format!("{}:{revision:016x}", self.generation_seed.simple())
    }

    /// Return the fingerprint previously stored for `instance_id`, if
    /// any. Used by the refresh loop to short-circuit when the
    /// backend reports an identical `tools/list` shape.
    pub fn fingerprint_for(&self, instance_id: Uuid) -> Option<InstanceFingerprint> {
        self.inner.read().fingerprint_for(instance_id)
    }

    /// Count live records across every instance; diagnostics-only.
    pub fn total_records(&self) -> usize {
        self.inner.read().total_records()
    }

    /// Count tracked instances; diagnostics-only.
    pub fn instance_count(&self) -> usize {
        self.inner.read().instance_count()
    }

    /// Replace the unloaded-skill records with `records`.
    ///
    /// Called by the gateway refresh loop (or a dedicated skill-
    /// watcher task) after scanning the [`SkillCatalog`] for
    /// discovered-but-not-loaded skills.
    ///
    /// The caller is responsible for converting [`SkillMetadata`] to
    /// [`CapabilityRecord`] (using [`CapabilityRecord::from_skill_tool`])
    /// to avoid a direct dependency from `dcc-mcp-gateway` on
    /// `dcc-mcp-models`.
    pub fn set_unloaded_records(&self, records: Vec<CapabilityRecord>) {
        let mut guard = self.inner.write();
        if guard.set_unloaded_records(records) {
            self.publish_locked(&guard);
        }
    }

    /// Number of unloaded skill records currently indexed; diagnostics-only.
    pub fn unloaded_count(&self) -> usize {
        self.inner.read().unloaded_count()
    }
}

impl Default for CapabilityIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for CapabilityIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapabilityIndex")
            .field("instances", &self.instance_count())
            .field("records", &self.total_records())
            .finish()
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use crate::gateway::capability::record::tool_slug;
    use crate::gateway::capability::search::{SearchQuery, search};

    fn rec(dcc: &str, id: Uuid, tool: &str, loaded: bool) -> CapabilityRecord {
        CapabilityRecord::new(
            tool_slug(dcc, &id, tool),
            tool.to_string(),
            tool.to_string(),
            None,
            "summary",
            Vec::new(),
            dcc.to_string(),
            id,
            false, // has_schema
            loaded,
            None,
        )
    }

    #[test]
    fn empty_index_has_zero_records() {
        let idx = CapabilityIndex::new();
        assert!(idx.snapshot().is_empty());
        assert_eq!(idx.total_records(), 0);
        assert_eq!(idx.instance_count(), 0);
    }

    #[test]
    fn generation_changes_only_when_index_content_changes() {
        let idx = CapabilityIndex::new();
        let iid = Uuid::from_u128(1);
        let record = rec("maya", iid, "create_sphere", true);

        let initial = idx.generation();
        let (snapshot, snapshot_generation) = idx.snapshot_with_generation();
        assert!(snapshot.is_empty());
        assert_eq!(snapshot_generation, initial);

        idx.upsert_instance(iid, vec![record.clone()], InstanceFingerprint(1));
        let after_insert = idx.generation();
        assert_ne!(after_insert, initial);

        idx.upsert_instance(iid, vec![record], InstanceFingerprint(1));
        assert_eq!(idx.generation(), after_insert);

        assert!(!idx.remove_instance(Uuid::from_u128(2)));
        assert_eq!(idx.generation(), after_insert);

        assert!(idx.remove_instance(iid));
        let after_remove = idx.generation();
        assert_ne!(after_remove, after_insert);

        idx.set_unloaded_records(Vec::new());
        assert_eq!(idx.generation(), after_remove);
        let unloaded = CapabilityRecord::from_skill_tool(
            "maya-geometry",
            "create_cube",
            "Create a cube",
            "maya",
            None,
        );
        idx.set_unloaded_records(vec![unloaded.clone()]);
        let after_unloaded_insert = idx.generation();
        assert_ne!(after_unloaded_insert, after_remove);
        idx.set_unloaded_records(vec![unloaded]);
        assert_eq!(idx.generation(), after_unloaded_insert);
    }

    #[test]
    fn generation_is_unique_per_index_within_the_process() {
        let first = CapabilityIndex::new();
        let second = CapabilityIndex::new();

        assert_ne!(first.generation(), second.generation());
    }

    #[test]
    fn upsert_then_snapshot_contains_records() {
        let idx = CapabilityIndex::new();
        let iid = Uuid::from_u128(0xabcdef01_2345_6789_abcd_ef0123456789);
        idx.upsert_instance(
            iid,
            vec![
                rec("maya", iid, "create_sphere", true),
                rec("maya", iid, "open", true),
            ],
            InstanceFingerprint(42),
        );
        let snap = idx.snapshot();
        assert_eq!(snap.records.len(), 2);
        assert_eq!(snap.fingerprints.get(&iid), Some(&InstanceFingerprint(42)));
    }

    #[test]
    fn upsert_with_empty_records_removes_instance() {
        let idx = CapabilityIndex::new();
        let iid = Uuid::from_u128(1);
        idx.upsert_instance(
            iid,
            vec![rec("maya", iid, "t", true)],
            InstanceFingerprint(1),
        );
        assert_eq!(idx.instance_count(), 1);
        // An empty upsert must not leave a half-populated slice.
        let prev = idx.upsert_instance(iid, Vec::new(), InstanceFingerprint(0));
        assert_eq!(prev, Some(InstanceFingerprint(1)));
        assert_eq!(idx.instance_count(), 0);
    }

    #[test]
    fn remove_instance_only_drops_its_own_records() {
        let idx = CapabilityIndex::new();
        let a = Uuid::from_u128(0xaaaa_aaaa_0000_0000_0000_0000_0000_0001);
        let b = Uuid::from_u128(0xbbbb_bbbb_0000_0000_0000_0000_0000_0001);
        idx.upsert_instance(a, vec![rec("maya", a, "t1", true)], InstanceFingerprint(1));
        idx.upsert_instance(
            b,
            vec![rec("blender", b, "t2", true)],
            InstanceFingerprint(2),
        );
        assert!(idx.remove_instance(a));
        let snap = idx.snapshot();
        assert_eq!(snap.records.len(), 1);
        assert_eq!(snap.records[0].dcc_type, "blender");
    }

    #[test]
    fn removed_houdini_instance_keeps_exit_provenance_until_it_returns() {
        let idx = CapabilityIndex::new();
        let iid = Uuid::from_u128(0x04fc_cb17_62e2_4e7d_88f0_0000_0000_5ad0);
        idx.upsert_instance(
            iid,
            vec![rec("houdini", iid, "get_render_job", true)],
            InstanceFingerprint(1),
        );

        assert!(idx.remove_instance_with_status(iid, "exited"));
        assert_eq!(
            idx.instance_tombstone("houdini", "04fccb17"),
            Some(InstanceTombstone {
                instance_id: iid,
                dcc_type: "houdini".to_string(),
                previous_status: "exited".to_string(),
            })
        );
        assert!(!idx.remove_instance_with_status(iid, "host-died"));
        assert_eq!(
            idx.instance_tombstone("houdini", "04fccb17")
                .map(|row| row.previous_status),
            Some("host-died".to_string()),
            "later lifecycle evidence must replace a stale tombstone"
        );

        idx.upsert_instance(
            iid,
            vec![rec("houdini", iid, "get_render_job", true)],
            InstanceFingerprint(2),
        );
        assert!(
            idx.instance_tombstone("houdini", "04fccb17").is_none(),
            "re-registering the same worker clears its exit tombstone"
        );
    }

    #[test]
    fn tombstone_prefix_must_be_unique_across_same_dcc_instances() {
        let idx = CapabilityIndex::new();
        let a = Uuid::parse_str("abcd0000000000000000000000000001").unwrap();
        let b = Uuid::parse_str("abcd0000000000000000000000000002").unwrap();
        for id in [a, b] {
            idx.upsert_instance(
                id,
                vec![rec("maya", id, "jobs_get_status", true)],
                InstanceFingerprint(1),
            );
            assert!(idx.remove_instance_with_status(id, "host-died"));
        }

        assert!(idx.instance_tombstone("maya", "abcd").is_none());
        assert_eq!(
            idx.instance_tombstone("maya", &a.to_string())
                .map(|row| row.instance_id),
            Some(a)
        );
    }

    #[test]
    fn snapshot_order_is_stable_across_instance_merges() {
        // The REST/MCP wrappers show `records` to the user, so the
        // order must not depend on map iteration quirks.
        let idx = CapabilityIndex::new();
        let a = Uuid::from_u128(0x1111_1111_0000_0000_0000_0000_0000_0001);
        let b = Uuid::from_u128(0x2222_2222_0000_0000_0000_0000_0000_0001);
        idx.upsert_instance(
            a,
            vec![
                rec("blender", a, "z_action", true),
                rec("blender", a, "a_action", true),
            ],
            InstanceFingerprint(1),
        );
        idx.upsert_instance(
            b,
            vec![rec("maya", b, "m_action", true)],
            InstanceFingerprint(1),
        );
        let s1 = idx.snapshot();
        let s2 = idx.snapshot();
        let names: Vec<&str> = s1.records.iter().map(|r| r.tool_slug.as_str()).collect();
        let names2: Vec<&str> = s2.records.iter().map(|r| r.tool_slug.as_str()).collect();
        assert_eq!(names, names2, "snapshot order must be deterministic");
    }

    #[test]
    fn fingerprint_for_returns_last_upsert() {
        let idx = CapabilityIndex::new();
        let iid = Uuid::from_u128(7);
        assert_eq!(idx.fingerprint_for(iid), None);
        idx.upsert_instance(
            iid,
            vec![rec("python", iid, "foo", true)],
            InstanceFingerprint(9),
        );
        assert_eq!(idx.fingerprint_for(iid), Some(InstanceFingerprint(9)));
        idx.upsert_instance(
            iid,
            vec![rec("python", iid, "bar", true)],
            InstanceFingerprint(10),
        );
        assert_eq!(idx.fingerprint_for(iid), Some(InstanceFingerprint(10)));
    }

    #[test]
    fn find_by_slug_matches_exactly() {
        let idx = CapabilityIndex::new();
        let iid = Uuid::from_u128(1);
        let records = vec![
            rec("maya", iid, "create_sphere", true),
            rec("maya", iid, "open", true),
        ];
        idx.upsert_instance(iid, records, InstanceFingerprint(1));
        let snap = idx.snapshot();
        let expected_slug = tool_slug("maya", &iid, "create_sphere");
        assert!(snap.find_by_slug(&expected_slug).is_some());
        assert!(snap.find_by_slug("maya.abcdef01.not_there").is_none());
    }

    // ========================================================================
    // Unloaded skill records (issue #677)
    // ========================================================================

    #[test]
    fn unloaded_records_appear_in_snapshot() {
        let idx = CapabilityIndex::new();
        // No loaded instances yet.
        assert!(idx.snapshot().is_empty());
        assert_eq!(idx.unloaded_count(), 0);

        // Add unloaded skill records.
        let unloaded = vec![
            CapabilityRecord::from_skill_tool(
                "maya-geometry",
                "create_sphere",
                "Create a sphere in Maya",
                "maya",
                None,
            ),
            CapabilityRecord::from_skill_tool(
                "maya-geometry",
                "create_cube",
                "Create a cube in Maya",
                "maya",
                None,
            ),
        ];
        idx.set_unloaded_records(unloaded);
        assert_eq!(idx.unloaded_count(), 2);

        // Snapshot must include unloaded records.
        let snap = idx.snapshot();
        assert_eq!(snap.records.len(), 2);
        // Unloaded records have loaded=false.
        assert!(!snap.records[0].loaded);
        assert_eq!(snap.records[0].skill_name.as_deref(), Some("maya-geometry"));
    }

    #[test]
    fn snapshot_merges_loaded_and_unloaded() {
        let idx = CapabilityIndex::new();
        let iid = Uuid::from_u128(1);
        // Add a loaded instance.
        idx.upsert_instance(
            iid,
            vec![rec("maya", iid, "export_fbx", true)],
            InstanceFingerprint(1),
        );
        // Add unloaded skill records.
        let unloaded = vec![CapabilityRecord::from_skill_tool(
            "maya-animation",
            "set_keyframe",
            "Set a keyframe",
            "maya",
            None,
        )];
        idx.set_unloaded_records(unloaded);

        let snap = idx.snapshot();
        assert_eq!(snap.records.len(), 2);
        // Verify both loaded and unloaded are present.
        let loaded: Vec<&CapabilityRecord> = snap.records.iter().filter(|r| r.loaded).collect();
        let unloaded: Vec<&CapabilityRecord> = snap.records.iter().filter(|r| !r.loaded).collect();
        assert_eq!(loaded.len(), 1);
        assert_eq!(unloaded.len(), 1);
    }

    #[test]
    fn search_finds_unloaded_skills() {
        let idx = CapabilityIndex::new();
        // Only unloaded records.
        let unloaded = vec![
            CapabilityRecord::from_skill_tool(
                "maya-geometry",
                "create_sphere",
                "Create a sphere",
                "maya",
                None,
            ),
            CapabilityRecord::from_skill_tool(
                "blender-geometry",
                "create_cube",
                "Create a cube",
                "blender",
                None,
            ),
        ];
        idx.set_unloaded_records(unloaded);

        // Search should find unloaded skills.
        let snap = idx.snapshot();
        let hits = search(
            &snap,
            &SearchQuery {
                query: "create".into(),
                ..Default::default()
            },
        );
        assert_eq!(hits.len(), 2);

        // Filter by dcc_type should work for unloaded too.
        let hits = search(
            &snap,
            &SearchQuery {
                query: "create".into(),
                dcc_type: Some("maya".into()),
                ..Default::default()
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].record.dcc_type, "maya");
    }

    #[test]
    fn loaded_only_filter_excludes_unloaded() {
        let idx = CapabilityIndex::new();
        let iid = Uuid::from_u128(1);
        // Add both loaded and unloaded.
        idx.upsert_instance(
            iid,
            vec![rec("maya", iid, "export_fbx", true)],
            InstanceFingerprint(1),
        );
        let unloaded = vec![CapabilityRecord::from_skill_tool(
            "maya-geometry",
            "create_sphere",
            "Create a sphere",
            "maya",
            None,
        )];
        idx.set_unloaded_records(unloaded);

        let snap = idx.snapshot();
        // `loaded_only: Some(true)` must exclude unloaded records.
        // Both records are maya DCC, so the filter is the only thing
        // distinguishing them.
        let hits = search(
            &snap,
            &SearchQuery {
                query: String::new(), // empty query = browse all records
                dcc_type: Some("maya".into()),
                loaded_only: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(hits.len(), 1);
        assert!(hits[0].record.loaded);

        // Without loaded_only, both are visible.
        let hits_all = search(
            &snap,
            &SearchQuery {
                query: String::new(),
                dcc_type: Some("maya".into()),
                ..Default::default()
            },
        );
        assert_eq!(hits_all.len(), 2);
    }

    // ── Property-based tests (#846) ────────────────────────────────────────
    //
    // These verify the registry-style "laws" called out in #846 for the
    // CapabilityIndex, which is the gateway-side analogue of a Registry
    // trait:
    //
    //   * upsert(id, recs) then fingerprint_for(id) returns Some(fp)
    //   * remove(id) then fingerprint_for(id) returns None
    //   * snapshot order is independent of upsert order
    //   * total_records == sum of per-instance record counts
    //
    // Adding these property tests stakes a flag for the wider trait-law
    // work; per-trait property tests for ValidationStrategy / DccAdapter
    // depend on the trait splits in #843 and follow in later PRs.

    use proptest::prelude::*;

    /// Generate a `Uuid` from arbitrary bytes — a uniform sample of the
    /// id space lets proptest cover the BTreeMap ordering without
    /// special-casing low ids.
    fn arb_uuid() -> impl Strategy<Value = Uuid> {
        any::<u128>().prop_map(Uuid::from_u128)
    }

    /// Generate a `(dcc_type, tool_name)` pair using the same restricted
    /// alphabet the `tool_slug` helper expects.
    fn arb_tool() -> impl Strategy<Value = (String, String)> {
        ("[a-z]{1,8}", "[a-z_][a-z0-9_]{0,15}").prop_map(|(d, t)| (d, t))
    }

    /// Build a deterministic vector of records for one instance.
    fn arb_records(iid: Uuid) -> impl Strategy<Value = Vec<CapabilityRecord>> {
        proptest::collection::vec(arb_tool(), 1..6).prop_map(move |tools| {
            tools
                .into_iter()
                .map(|(dcc, tool)| rec(&dcc, iid, &tool, true))
                .collect()
        })
    }

    proptest! {
        /// Registry law: `upsert(id, recs)` followed by
        /// `fingerprint_for(id)` returns `Some(fp)`. Empty `recs`
        /// is the documented "remove" path and is excluded by
        /// generating non-empty vectors.
        #[test]
        fn prop_upsert_then_fingerprint_for_returns_some(
            iid in arb_uuid(),
            fp in any::<u64>(),
        ) {
            let idx = CapabilityIndex::new();
            let recs = vec![rec("maya", iid, "t", true)];
            let prev = idx.upsert_instance(iid, recs, InstanceFingerprint(fp));
            prop_assert_eq!(prev, None);
            prop_assert_eq!(idx.fingerprint_for(iid), Some(InstanceFingerprint(fp)));
        }

        /// Registry law: `remove(id)` followed by `fingerprint_for(id)`
        /// returns `None`. Removing an absent id is a no-op (returns false).
        #[test]
        fn prop_remove_then_fingerprint_for_returns_none(
            iid in arb_uuid(),
            fp in any::<u64>(),
        ) {
            let idx = CapabilityIndex::new();
            idx.upsert_instance(
                iid,
                vec![rec("maya", iid, "t", true)],
                InstanceFingerprint(fp),
            );
            prop_assert!(idx.remove_instance(iid));
            prop_assert_eq!(idx.fingerprint_for(iid), None);
            // Removing a second time is a no-op.
            prop_assert!(!idx.remove_instance(iid));
        }

        /// Registry law: `upsert(id, recs)` then `find_by_slug(slug)`
        /// resolves every slug carried by `recs`.
        #[test]
        fn prop_upsert_then_find_by_slug_resolves_every_record(
            iid in arb_uuid(),
            recs in arb_uuid().prop_flat_map(arb_records),
            fp in any::<u64>(),
        ) {
            let idx = CapabilityIndex::new();
            // Re-key the records so they share `iid` (the strategy
            // returned them keyed to its own internal uuid).
            let recs: Vec<CapabilityRecord> = recs
                .into_iter()
                .map(|r| {
                    let mut r2 = r.clone();
                    r2.instance_id = iid;
                    r2.tool_slug = tool_slug(&r2.dcc_type, &iid, &r2.backend_tool);
                    r2
                })
                .collect();
            let slugs: Vec<String> = recs.iter().map(|r| r.tool_slug.clone()).collect();
            idx.upsert_instance(iid, recs, InstanceFingerprint(fp));
            let snap = idx.snapshot();
            for slug in &slugs {
                prop_assert!(
                    snap.find_by_slug(slug).is_some(),
                    "slug {} must resolve after upsert",
                    slug,
                );
            }
        }

        /// Snapshot order is a pure function of the slugs in the index —
        /// independent of upsert order. Re-inserting the same instances
        /// in reversed order must yield the same snapshot record sequence.
        #[test]
        fn prop_snapshot_order_is_independent_of_upsert_order(
            ids in proptest::collection::vec(arb_uuid(), 1..5),
        ) {
            // Ensure unique ids — duplicates would shadow the second
            // upsert and skew the comparison.
            let mut uniq = ids.clone();
            uniq.sort();
            uniq.dedup();
            prop_assume!(uniq.len() == ids.len());

            let payloads: Vec<Vec<CapabilityRecord>> = ids
                .iter()
                .enumerate()
                .map(|(n, id)| vec![rec("maya", *id, &format!("t{n}"), true)])
                .collect();

            let idx_a = CapabilityIndex::new();
            for (id, recs) in ids.iter().zip(payloads.iter()) {
                idx_a.upsert_instance(*id, recs.clone(), InstanceFingerprint(0));
            }
            let snap_a = idx_a.snapshot();

            let idx_b = CapabilityIndex::new();
            for (id, recs) in ids.iter().rev().zip(payloads.iter().rev()) {
                idx_b.upsert_instance(*id, recs.clone(), InstanceFingerprint(0));
            }
            let snap_b = idx_b.snapshot();

            let names_a: Vec<&str> = snap_a.records.iter().map(|r| r.tool_slug.as_str()).collect();
            let names_b: Vec<&str> = snap_b.records.iter().map(|r| r.tool_slug.as_str()).collect();
            prop_assert_eq!(names_a, names_b);
        }

        /// Accounting law: `total_records` equals the sum of per-instance
        /// record counts after a sequence of upserts.
        #[test]
        fn prop_total_records_matches_sum_of_upsert_sizes(
            sizes in proptest::collection::vec(1usize..6, 1..5),
        ) {
            let idx = CapabilityIndex::new();
            let mut expected = 0;
            for (n, k) in sizes.iter().enumerate() {
                let id = Uuid::from_u128(0xa000_0000_0000_0000_0000_0000_0000_0000 + n as u128);
                let recs: Vec<CapabilityRecord> = (0..*k)
                    .map(|j| rec("maya", id, &format!("t{n}_{j}"), true))
                    .collect();
                expected += k;
                idx.upsert_instance(id, recs, InstanceFingerprint(0));
            }
            prop_assert_eq!(idx.total_records(), expected);
            prop_assert_eq!(idx.instance_count(), sizes.len());
        }
    }
}
