//! Install candidate resolvers for [`super::MarketplaceService`].
//!
//! Both resolvers keep the canonical source-trust preference used by
//! search/inspect. A trusted catalog hit cannot be superseded by any later
//! source, so once one is found there is no reason to read further sources:
//! an unrelated source failure must not break an otherwise valid install.
//! Explicit source selection still resolves only the requested sources.

use dcc_mcp_catalog::{self, CatalogTarget};

use crate::error::MarketplaceError;
use crate::provenance::{detail_view_unchecked_notes, is_trusted_catalog_source};
use crate::types::{
    MarketplaceHit, entry_dcc_ids, entry_targets, entry_targets_dcc, is_shared_dcc_request,
};

use super::MarketplaceService;

impl MarketplaceService {
    pub(super) async fn resolve_install_hit(
        &self,
        name: &str,
        dcc: Option<&str>,
        explicit_sources: Vec<String>,
        _skip_validation: bool,
    ) -> Result<MarketplaceHit, MarketplaceError> {
        let sources = self.sources_for_query(explicit_sources).await?;
        let mut dcc_mismatch: Option<MarketplaceError> = None;
        let mut collected: Vec<MarketplaceHit> = Vec::new();
        for source in sources {
            let entries = self
                .load_source_entries_for_operation(&source, name)
                .await?;
            if let Some(entry) = dcc_mcp_catalog::describe(&entries, name) {
                // `any`/`all` request the host-agnostic shared landing spot.
                if let Some(dcc) = dcc
                    && !is_shared_dcc_request(dcc)
                    && !entry_targets_dcc(&entry, dcc)
                {
                    if dcc_mismatch.is_none() {
                        dcc_mismatch = Some(MarketplaceError::DccMismatch {
                            name: entry.name.clone(),
                            dcc: dcc.to_string(),
                            supported: entry_dcc_ids(&entry),
                        });
                    }
                    continue;
                }
                let trusted = is_trusted_catalog_source(&source.url);
                collected.push(MarketplaceHit {
                    detail: Some(detail_view_unchecked_notes(
                        &entry,
                        &source.name,
                        &source.url,
                    )),
                    source,
                    entry,
                });
                if trusted {
                    break;
                }
            }
        }
        let mut matches = crate::provenance::dedupe_by_trusted_source(collected);
        matches.drain(..).next().ok_or_else(|| {
            dcc_mismatch.unwrap_or_else(|| MarketplaceError::NotFound(name.to_string()))
        })
    }

    pub(super) async fn resolve_install_hit_for_target(
        &self,
        name: &str,
        target: &CatalogTarget,
        explicit_sources: Vec<String>,
        _skip_validation: bool,
    ) -> Result<MarketplaceHit, MarketplaceError> {
        let sources = self.sources_for_query(explicit_sources).await?;
        let mut collected: Vec<MarketplaceHit> = Vec::new();
        for source in sources {
            let entries = self
                .load_source_entries_for_operation(&source, name)
                .await?;
            if let Some(entry) = dcc_mcp_catalog::describe(&entries, name)
                && entry_targets(&entry)
                    .iter()
                    .any(|candidate| candidate == target)
            {
                let trusted = is_trusted_catalog_source(&source.url);
                collected.push(MarketplaceHit {
                    detail: Some(detail_view_unchecked_notes(
                        &entry,
                        &source.name,
                        &source.url,
                    )),
                    source,
                    entry,
                });
                if trusted {
                    break;
                }
            }
        }
        let mut matches = crate::provenance::dedupe_by_trusted_source(collected);
        matches
            .drain(..)
            .next()
            .ok_or_else(|| MarketplaceError::NotFound(name.to_string()))
    }
}
