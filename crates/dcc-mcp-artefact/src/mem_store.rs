//! In-memory artefact store for tests and transient runs.

use std::collections::HashMap;

use chrono::Utc;
use parking_lot::RwLock;

use crate::{
    ArtefactBody, ArtefactError, ArtefactFilter, ArtefactPutOptions, ArtefactResult, ArtefactStore,
    ArtefactStoreLimits, FileRef, apply_filter, hash_bytes_sha256, make_file_ref, make_uri_sha256,
    total_unique_body_bytes,
};

type InMemoryArtefactEntry = (Vec<FileRef>, Vec<u8>);
type InMemoryArtefactMap = HashMap<String, InMemoryArtefactEntry>;

/// Non-persistent store keyed in memory. Useful for tests and for transient
/// CI runs where the FS backend would be overkill.
#[derive(Default)]
pub struct InMemoryArtefactStore {
    inner: RwLock<InMemoryArtefactMap>,
    limits: ArtefactStoreLimits,
}

impl InMemoryArtefactStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_limits(limits: ArtefactStoreLimits) -> Self {
        Self {
            inner: RwLock::new(HashMap::new()),
            limits,
        }
    }

    fn cleanup_expired_locked(&self, map: &mut InMemoryArtefactMap) {
        let now = Utc::now();
        map.retain(|_, (refs, _)| {
            refs.retain(|fr| !fr.is_expired_at(now));
            !refs.is_empty()
        });
    }

    fn enforce_retention_locked(&self, map: &mut InMemoryArtefactMap) {
        self.cleanup_expired_locked(map);
        let mut refs: Vec<FileRef> = map
            .values()
            .flat_map(|(refs, _)| refs.iter().cloned())
            .collect();
        refs.sort_by_key(|fr| fr.created_at);
        let mut total_bytes = total_unique_body_bytes(&refs);
        while self
            .limits
            .max_entries
            .is_some_and(|max_entries| refs.len() > max_entries)
            || self
                .limits
                .max_total_bytes
                .is_some_and(|max_total_bytes| total_bytes > max_total_bytes)
        {
            let Some(fr) = refs.first().cloned() else {
                break;
            };
            let mut remove_body = false;
            if let Some((entry_refs, _)) = map.get_mut(&fr.uri) {
                if let Some(pos) = entry_refs.iter().position(|candidate| *candidate == fr) {
                    entry_refs.remove(pos);
                }
                if entry_refs.is_empty() {
                    remove_body = true;
                }
            }
            if remove_body {
                map.remove(&fr.uri);
            }
            refs.remove(0);
            total_bytes = total_unique_body_bytes(&refs);
        }
    }
}

impl ArtefactStore for InMemoryArtefactStore {
    fn put(&self, body: ArtefactBody) -> ArtefactResult<FileRef> {
        self.put_with_options(body, ArtefactPutOptions::default())
    }

    fn put_with_options(
        &self,
        body: ArtefactBody,
        options: ArtefactPutOptions,
    ) -> ArtefactResult<FileRef> {
        let bytes = body.into_bytes()?;
        let size = bytes.len() as u64;
        if self
            .limits
            .max_body_bytes
            .is_some_and(|max_body_bytes| size > max_body_bytes)
        {
            return Err(ArtefactError::LimitExceeded(format!(
                "{size} bytes exceeds max_body_bytes={}",
                self.limits.max_body_bytes.unwrap_or_default()
            )));
        }
        let hex = hash_bytes_sha256(&bytes);
        let uri = make_uri_sha256(&hex);
        {
            let mut map = self.inner.write();
            self.cleanup_expired_locked(&mut map);
            if let Some((refs, _)) = map.get(&uri)
                && !options.has_logical_metadata()
                && let Some(existing) = refs
                    .iter()
                    .find(|fr| {
                        fr.mime.is_none()
                            && fr.display_name.is_none()
                            && fr.producer_job_id.is_none()
                            && fr.tool_call_id.is_none()
                            && fr.session_id.is_none()
                            && fr.correlation_id.is_none()
                            && fr.expires_at.is_none()
                            && fr.metadata.is_null()
                    })
                    .or_else(|| refs.first())
            {
                return Ok(existing.clone());
            }
        }
        let fr = make_file_ref(
            uri.clone(),
            &hex,
            size,
            &options,
            self.limits.default_ttl_secs,
        );
        let mut map = self.inner.write();
        map.entry(uri)
            .and_modify(|(refs, _)| refs.push(fr.clone()))
            .or_insert_with(|| (vec![fr.clone()], bytes));
        self.enforce_retention_locked(&mut map);
        Ok(fr)
    }

    fn get(&self, uri: &str) -> ArtefactResult<Option<ArtefactBody>> {
        let mut map = self.inner.write();
        self.cleanup_expired_locked(&mut map);
        Ok(map
            .get(uri)
            .map(|(_, bytes)| ArtefactBody::Inline(bytes.clone())))
    }

    fn head(&self, uri: &str) -> ArtefactResult<Option<FileRef>> {
        let mut map = self.inner.write();
        self.cleanup_expired_locked(&mut map);
        Ok(map.get(uri).and_then(|(refs, _)| refs.first().cloned()))
    }

    fn delete(&self, uri: &str) -> ArtefactResult<()> {
        self.inner.write().remove(uri);
        Ok(())
    }

    fn list(&self, filter: ArtefactFilter) -> ArtefactResult<Vec<FileRef>> {
        let mut map = self.inner.write();
        self.cleanup_expired_locked(&mut map);
        Ok(map
            .values()
            .flat_map(|(refs, _)| refs.iter())
            .filter(|fr| apply_filter(fr, &filter))
            .cloned()
            .collect())
    }
}
