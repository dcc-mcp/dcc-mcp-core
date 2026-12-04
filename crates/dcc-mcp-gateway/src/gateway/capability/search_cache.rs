//! LRU cache for hot gateway search queries (PIP-2471).
//!
//! Agents often repeat discovery loops with the same query/filters;
//! this cache avoids redundant scoring at scale.
//!
//! ## Cache key
//!
//! The canonical key is a normalised concatenation of the search
//! parameters that affect ranking:
//! `(query, mode, dcc_type, dcc_types, instance_id, offset, limit,
//!   loaded_only, tags, tags_any, exclude_tags,
//!   scene_hint, min_score, skill_hint, or_queries)`
//!
//! ## Invalidation
//!
//! The cache is invalidated whenever the capability index changes:
//! on any instance join, leave, or capability fingerprint change.
//! Callers MUST call [`invalidate`] after any index mutation.

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use lru::LruCache;
use parking_lot::Mutex;

/// Configuration for the search result cache.
#[derive(Debug, Clone)]
pub struct SearchCacheConfig {
    /// Maximum number of cached entries.
    pub capacity: NonZeroUsize,
    /// Entries older than this are evicted on access.
    pub ttl: std::time::Duration,
}

impl Default for SearchCacheConfig {
    fn default() -> Self {
        Self {
            // 256 is generous enough to absorb repeated agent loops
            // without holding stale data for long.
            capacity: NonZeroUsize::new(256).expect("256 > 0"),
            // 60s matches the typical agent loop cadence — longer
            // TTLs risk serving stale results after a backend refresh.
            ttl: std::time::Duration::from_secs(60),
        }
    }
}

/// Slot marker inside a pre-split cached response template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TemplateSlot {
    Search,
    Request,
    Trace,
}

/// Pre-split response template where dynamic per-request IDs are spliced only
/// at exact structural slot positions, leaving arbitrary tool metadata untouched.
#[derive(Debug, Clone)]
pub(crate) struct CompiledTemplate {
    segments: Arc<[Box<str>]>,
    slots: Arc<[TemplateSlot]>,
}

impl CompiledTemplate {
    pub(crate) fn compile(
        template: &str,
        search_marker: &str,
        request_marker: Option<&str>,
        trace_marker: Option<&str>,
    ) -> Self {
        let mut segments = Vec::new();
        let mut slots = Vec::new();
        let mut pos = 0usize;

        while pos <= template.len() {
            let rest = &template[pos..];
            let mut next: Option<(usize, usize, TemplateSlot)> = None;

            if let Some(idx) = rest.find(search_marker) {
                next = Some((idx, search_marker.len(), TemplateSlot::Search));
            }
            if let Some(marker) = request_marker
                && let Some(idx) = rest.find(marker)
                && next.is_none_or(|(best_idx, _, _)| idx < best_idx)
            {
                next = Some((idx, marker.len(), TemplateSlot::Request));
            }
            if let Some(marker) = trace_marker
                && let Some(idx) = rest.find(marker)
                && next.is_none_or(|(best_idx, _, _)| idx < best_idx)
            {
                next = Some((idx, marker.len(), TemplateSlot::Trace));
            }

            let Some((rel_idx, marker_len, slot)) = next else {
                segments.push(rest.to_owned().into_boxed_str());
                break;
            };
            segments.push(rest[..rel_idx].to_owned().into_boxed_str());
            slots.push(slot);
            pos += rel_idx + marker_len;
        }

        Self {
            segments: Arc::from(segments),
            slots: Arc::from(slots),
        }
    }

    pub(crate) fn render(
        &self,
        search_id: &str,
        request_id: Option<&str>,
        trace_id: Option<&str>,
    ) -> String {
        let seg_len: usize = self.segments.iter().map(|s| s.len()).sum();
        let slot_len: usize = self
            .slots
            .iter()
            .map(|slot| match slot {
                TemplateSlot::Search => search_id.len(),
                TemplateSlot::Request => request_id.map_or(0, str::len),
                TemplateSlot::Trace => trace_id.map_or(0, str::len),
            })
            .sum();
        let mut out = String::with_capacity(seg_len + slot_len);
        for (idx, seg) in self.segments.iter().enumerate() {
            out.push_str(seg);
            if let Some(slot) = self.slots.get(idx) {
                let replacement = match slot {
                    TemplateSlot::Search => search_id,
                    TemplateSlot::Request => request_id.unwrap_or_default(),
                    TemplateSlot::Trace => trace_id.unwrap_or_default(),
                };
                out.push_str(replacement);
            }
        }
        out
    }
}

/// Pre-serialized search response payload stored in the cache so hits can
/// rebind `search_id` and emit telemetry without `Vec<SearchHit>` serde
/// deserialization or per-hit `Value` rebuilding.
#[derive(Debug, Clone)]
pub struct CachedSearchPayload {
    /// Pre-split `Vec<Value>` hits JSON template with exact `search_id` slots.
    pub(crate) hits_template: CompiledTemplate,
    /// Pre-split TOON response body template with exact ID slots.
    pub(crate) rest_toon_template: Option<CompiledTemplate>,
    /// Byte length of the equivalent JSON body template for `TokenAccounting`.
    pub rest_json_template_bytes: usize,
    /// Whether `rest_toon_template` was encoded with `mode=hybrid` downgrade note.
    pub hybrid_downgraded: bool,
    /// Total hits in the cached page.
    pub total: usize,
    /// Index generation at insertion time.
    pub index_generation: String,
    /// Compact telemetry hit summaries for `SearchTelemetryStore`.
    pub telemetry_hits: Arc<Vec<crate::gateway::search_telemetry::SearchTelemetryHit>>,
}

/// A cached search result entry.
#[derive(Debug, Clone)]
pub struct CachedSearchResult {
    /// Serialized JSON bytes (`Vec<SearchHit>`) for legacy `get`/`put` callers.
    pub body: Vec<u8>,
    /// Optional pre-serialized response payload for zero-serde cache hits.
    pub payload: Option<CachedSearchPayload>,
    /// When this entry was inserted.
    pub inserted_at: Instant,
    /// Index generation at insertion time (for cross-check).
    pub index_generation: String,
}

/// A deterministic, collision-free cache key built from normalised search parameters.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SearchCacheKey {
    query: String,
    dcc_type: Option<String>,
    dcc_types: Vec<String>,
    instance_id: Option<uuid::Uuid>,
    offset: Option<u32>,
    limit: Option<u32>,
    loaded_only: Option<bool>,
    tags: Vec<String>,
    tags_any: Vec<String>,
    exclude_tags: Vec<String>,
    scene_hint: Option<String>,
    min_score: Option<u32>,
    skill_hint: Option<String>,
    or_queries: Vec<String>,
    mode: u8,
}

fn sorted_strings(values: &[String]) -> Vec<String> {
    let mut out = values.to_vec();
    out.sort();
    out
}

impl SearchCacheKey {
    /// Build a collision-free canonical cache key from the fields that affect search ranking.
    pub fn from_query(query: &crate::gateway::capability::SearchQuery) -> Self {
        let mode = match query.mode {
            crate::gateway::capability::SearchMode::Fuzzy => 0,
            crate::gateway::capability::SearchMode::Exact => 1,
            crate::gateway::capability::SearchMode::Hybrid => 2,
        };
        Self {
            query: query.query.clone(),
            dcc_type: query.dcc_type.clone(),
            dcc_types: sorted_strings(&query.dcc_types),
            instance_id: query.instance_id,
            offset: query.offset,
            limit: query.limit,
            loaded_only: query.loaded_only,
            tags: sorted_strings(&query.tags),
            tags_any: sorted_strings(&query.tags_any),
            exclude_tags: sorted_strings(&query.exclude_tags),
            scene_hint: query.scene_hint.clone(),
            min_score: query.min_score,
            skill_hint: query.skill_hint.clone(),
            or_queries: sorted_strings(&query.or_queries),
            mode,
        }
    }
}

/// Thread-safe LRU cache for search results.
///
/// Wrapped in `Arc<...>` using `parking_lot::Mutex` (never poisons on panic)
/// and an atomic generation counter so it can be shared across handlers and
/// invalidated from the refresh path.
pub struct SearchCache {
    cache: Mutex<LruCache<SearchCacheKey, CachedSearchResult>>,
    ttl: std::time::Duration,
    /// Monotonically increasing generation counter bumped on every invalidation.
    generation: AtomicU64,
}

impl SearchCache {
    /// Create a new cache with the given config.
    pub fn new(config: SearchCacheConfig) -> Self {
        Self {
            cache: Mutex::new(LruCache::new(config.capacity)),
            ttl: config.ttl,
            generation: AtomicU64::new(0),
        }
    }

    /// Look up a cached result.
    ///
    /// Returns `None` if the key is missing or the entry is expired.
    pub fn get(&self, key: &SearchCacheKey) -> Option<Vec<u8>> {
        self.get_with_index_gen(key, None)
    }

    /// Look up a cached result with index-generation validation.
    ///
    /// When `current_index_gen` is `Some(...)` and differs from the
    /// stored `index_generation`, the entry is treated as a miss
    /// and evicted — this handles index-change invalidation.
    pub fn get_with_index_gen(
        &self,
        key: &SearchCacheKey,
        current_index_gen: Option<&str>,
    ) -> Option<Vec<u8>> {
        let mut cache = self.cache.lock();
        let entry = cache.get(key)?;
        if entry.inserted_at.elapsed() >= self.ttl {
            cache.pop(key);
            return None;
        }
        if let Some(current_gen) = current_index_gen
            && entry.index_generation != current_gen
        {
            cache.pop(key);
            return None;
        }
        Some(entry.body.clone())
    }

    /// Look up a pre-serialized cached payload with index-generation validation.
    pub fn get_payload_with_index_gen(
        &self,
        key: &SearchCacheKey,
        current_index_gen: Option<&str>,
    ) -> Option<CachedSearchPayload> {
        let mut cache = self.cache.lock();
        let entry = cache.get(key)?;
        if entry.inserted_at.elapsed() >= self.ttl {
            cache.pop(key);
            return None;
        }
        if let Some(current_gen) = current_index_gen
            && entry.index_generation != current_gen
        {
            cache.pop(key);
            return None;
        }
        entry.payload.clone()
    }

    /// Store a search result.
    pub fn put(&self, key: SearchCacheKey, body: Vec<u8>, index_generation: String) {
        let mut cache = self.cache.lock();
        cache.put(
            key,
            CachedSearchResult {
                body,
                payload: None,
                inserted_at: Instant::now(),
                index_generation,
            },
        );
    }

    /// Store a pre-serialized search response payload.
    pub fn put_payload(&self, key: SearchCacheKey, payload: CachedSearchPayload) {
        let index_generation = payload.index_generation.clone();
        let mut cache = self.cache.lock();
        cache.put(
            key,
            CachedSearchResult {
                body: Vec::new(),
                payload: Some(payload),
                inserted_at: Instant::now(),
                index_generation,
            },
        );
    }

    /// Invalidate the entire cache.
    ///
    /// Bumps the generation counter so that concurrent `get` calls
    /// with an old generation see a miss. Returns the new generation.
    pub fn invalidate(&self) -> u64 {
        let mut cache = self.cache.lock();
        cache.clear();
        self.generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1)
    }

    /// Return the current generation counter.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Return the number of cached entries.
    pub fn len(&self) -> usize {
        self.cache.lock().len()
    }

    /// Return true if the cache is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl std::fmt::Debug for SearchCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let len = self.len();
        let generation = self.generation();
        f.debug_struct("SearchCache")
            .field("len", &len)
            .field("generation", &generation)
            .field("ttl", &self.ttl)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_query(text: &str) -> crate::gateway::capability::SearchQuery {
        crate::gateway::capability::SearchQuery {
            query: text.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn cache_hit_and_miss() {
        let cache = SearchCache::new(SearchCacheConfig::default());

        let key = SearchCacheKey::from_query(&make_query("sphere"));
        assert!(cache.get(&key).is_none());

        cache.put(key.clone(), b"cached".to_vec(), "gen1".into());
        assert_eq!(cache.get(&key), Some(b"cached".to_vec()));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn cache_invalidation() {
        let cache = SearchCache::new(SearchCacheConfig::default());

        let key = SearchCacheKey::from_query(&make_query("sphere"));
        cache.put(key.clone(), b"cached".to_vec(), "gen1".into());

        let new_gen = cache.invalidate();
        assert_ne!(new_gen, 0);
        assert!(cache.is_empty());
        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn ttl_expiry() {
        let config = SearchCacheConfig {
            ttl: std::time::Duration::from_millis(1),
            ..Default::default()
        };
        let cache = SearchCache::new(config);

        let key = SearchCacheKey::from_query(&make_query("sphere"));
        cache.put(key.clone(), b"cached".to_vec(), "gen1".into());

        std::thread::sleep(std::time::Duration::from_millis(10));
        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn deterministic_keys() {
        let q1 = make_query("sphere");
        let q2 = make_query("sphere");
        assert_eq!(
            SearchCacheKey::from_query(&q1),
            SearchCacheKey::from_query(&q2),
        );
    }

    #[test]
    fn different_queries_different_keys() {
        let k1 = SearchCacheKey::from_query(&make_query("sphere"));
        let k2 = SearchCacheKey::from_query(&make_query("cube"));
        assert_ne!(k1, k2);
    }

    #[test]
    fn filters_produce_different_keys() {
        let mut q1 = make_query("sphere");
        q1.dcc_type = Some("maya".into());
        let q2 = make_query("sphere");

        assert_ne!(
            SearchCacheKey::from_query(&q1),
            SearchCacheKey::from_query(&q2),
        );
    }

    #[test]
    fn multi_value_fields_are_sorted() {
        let mut q1 = make_query("render");
        q1.tags = vec!["geo".into(), "anim".into()];
        let mut q2 = make_query("render");
        q2.tags = vec!["anim".into(), "geo".into()];

        assert_eq!(
            SearchCacheKey::from_query(&q1),
            SearchCacheKey::from_query(&q2),
        );
    }
}
