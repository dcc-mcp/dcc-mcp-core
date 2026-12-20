//! `gateway://catalog*` MCP resources — public DCC-MCP package catalog.
//!
//! Fetches from the official marketplace repository at
//! `https://raw.githubusercontent.com/dcc-mcp/marketplace/main/marketplace.json`
//! and falls back to a local `dcc-mcp-catalog.yml` when the network is
//! unavailable. Set `DCC_MCP_CATALOG_PATH` to override the local fallback.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::RwLock;

use super::util::{parse_query, split_uri};

/// Marketplace raw URL — canonical source of truth for the catalog.
pub const MARKETPLACE_CATALOG_URL: &str =
    "https://raw.githubusercontent.com/dcc-mcp/marketplace/main/marketplace.json";

/// Root URI for the catalog index.
pub const ROOT_URI: &str = "gateway://catalog";

/// URI prefix for single-entry reads (e.g. `gateway://catalog/dcc-mcp-maya-skills`).
pub const PREFIX: &str = "gateway://catalog/";

/// How long to cache the marketplace catalog in memory before re-fetching.
const CACHE_TTL: Duration = Duration::from_secs(300);

fn offline_mode() -> bool {
    std::env::var("DCC_MCP_MARKETPLACE_OFFLINE")
        .map(|v| matches!(v.as_str(), "1" | "true"))
        .unwrap_or(false)
}

/// Catalog entries plus the instant they were loaded.
struct CatalogSnapshot {
    entries: Vec<dcc_mcp_catalog::CatalogEntry>,
    fetched_at: Instant,
}

/// A cached catalog loader that fetches from the marketplace repo on first
/// access and refreshes after `CACHE_TTL`.
pub struct CatalogLoader {
    client: reqwest::Client,
    cache: RwLock<Option<CatalogSnapshot>>,
}

impl CatalogLoader {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()
                .expect("CatalogLoader reqwest::Client should build"),
            cache: RwLock::new(None),
        }
    }

    /// Return catalog entries, preferring a fresh fetch from the marketplace
    /// URL with local-file fallback.
    pub async fn load_entries(&self) -> Result<Vec<dcc_mcp_catalog::CatalogEntry>, String> {
        // Serve cached entries when within TTL.
        {
            let cache = self.cache.read().await;
            if let Some(ref snap) = *cache
                && snap.fetched_at.elapsed() < CACHE_TTL
            {
                return Ok(snap.entries.clone());
            }
        }

        // Try marketplace URL first (unless offline), then local file fallback.
        let entries = if offline_mode() {
            tracing::debug!("marketplace offline mode; loading from local file");
            load_from_local_file()?
        } else {
            match self.fetch_marketplace().await {
                Ok(entries) => {
                    tracing::info!(count = entries.len(), "catalog loaded from marketplace");
                    entries
                }
                Err(marketplace_err) => {
                    tracing::warn!(
                        error = %marketplace_err,
                        "marketplace catalog fetch failed, falling back to local file"
                    );
                    load_from_local_file()?
                }
            }
        };

        let mut cache = self.cache.write().await;
        *cache = Some(CatalogSnapshot {
            entries: entries.clone(),
            fetched_at: Instant::now(),
        });
        Ok(entries)
    }

    /// Clear the cached entries (useful for tests that swap catalog files).
    pub async fn clear_cache(&self) {
        let mut cache = self.cache.write().await;
        *cache = None;
    }

    async fn fetch_marketplace(&self) -> Result<Vec<dcc_mcp_catalog::CatalogEntry>, String> {
        let url = std::env::var("DCC_MCP_MARKETPLACE_CATALOG_URL")
            .unwrap_or_else(|_| MARKETPLACE_CATALOG_URL.to_string());
        if offline_mode() {
            return Err("marketplace offline (DCC_MCP_MARKETPLACE_OFFLINE=1)".into());
        }
        let text = self
            .client
            .get(&url)
            .header("User-Agent", "dcc-mcp-gateway catalog")
            .send()
            .await
            .map_err(|e| format!("marketplace fetch error: {e}"))?
            .error_for_status()
            .map_err(|e| format!("marketplace HTTP error: {e}"))?
            .text()
            .await
            .map_err(|e| format!("marketplace read error: {e}"))?;
        dcc_mcp_catalog::load_from_str(&text).map_err(|e| format!("marketplace parse error: {e}"))
    }
}

impl Default for CatalogLoader {
    fn default() -> Self {
        Self::new()
    }
}

/// Thread-local default loader. Created lazily via `catalog_entries()`.
static LOADER: std::sync::LazyLock<CatalogLoader> = std::sync::LazyLock::new(CatalogLoader::new);

/// Convenience wrapper that always uses the default loader.
async fn catalog_entries() -> Result<Vec<dcc_mcp_catalog::CatalogEntry>, String> {
    LOADER.load_entries().await
}

/// Return known catalog entry names for `completion/complete`.
///
/// Fails soft (returns an empty list) when the marketplace is unreachable and
/// no local fallback file is present, so autocomplete never errors out.
pub(crate) async fn entry_names() -> Vec<String> {
    match catalog_entries().await {
        Ok(entries) => entries.into_iter().map(|entry| entry.name).collect(),
        Err(err) => {
            tracing::debug!(error = %err, "catalog unavailable for completion/complete");
            Vec::new()
        }
    }
}

#[cfg(test)]
pub(crate) async fn clear_cache_for_test() {
    LOADER.clear_cache().await;
}

/// Resource pointer emitted in `resources/list`.
pub fn pointer() -> Value {
    json!({
        "uri":         ROOT_URI,
        "name":        "Public DCC-MCP catalog",
        "description": "Searchable index of adapters, skill packs, and plugins from dcc-mcp/marketplace. Optional ?query=<keyword> filters by name / description / DCC / tags. Single entries: gateway://catalog/{name}.",
        "mimeType":    "application/json"
    })
}

/// Parsed form of a `gateway://catalog*` URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    /// Index, optionally filtered by keyword.
    List {
        query: String,
        /// Max entries to return (default: no limit — all matches).
        limit: Option<usize>,
        /// Zero-based offset into the result set (default: 0).
        offset: usize,
    },
    /// Single entry by exact name.
    Single { name: String },
}

/// Recognise a `gateway://catalog*` URI. Returns `None` when the URI does
/// not target this family.
pub fn parse(uri: &str) -> Option<Query> {
    if let Some(rest) = uri.strip_prefix(PREFIX) {
        let name = rest.split('?').next().unwrap_or(rest).trim();
        if name.is_empty() {
            // `gateway://catalog/` collapses to the list root.
            return Some(Query::List {
                query: String::new(),
                limit: None,
                offset: 0,
            });
        }
        return Some(Query::Single {
            name: name.to_string(),
        });
    }

    let (path, query) = split_uri(uri);
    if path != ROOT_URI {
        return None;
    }
    let m = query.map(parse_query).unwrap_or_default();
    let q = m.get("query").map(|s| s.to_string()).unwrap_or_default();
    let limit = m
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0);
    let offset = m
        .get("offset")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    Some(Query::List {
        query: q,
        limit,
        offset,
    })
}

/// Render the payload for a `gateway://catalog*` read.
pub async fn build_payload(query: &Query) -> Result<Value, String> {
    let entries = catalog_entries().await?;

    match query {
        Query::List {
            query,
            limit,
            offset,
        } => {
            let mut hits = dcc_mcp_catalog::search_hits(&entries, query);
            if query.trim().is_empty() {
                // Browse mode remains alphabetical; searches preserve relevance order.
                hits.sort_by(|a, b| entries[a.index].name.cmp(&entries[b.index].name));
            }
            let total = hits.len();
            let start = (*offset).min(total);
            let end = limit.map_or(total, |lim| total.min(start + lim));
            let page = &hits[start..end];
            let page_entries = dcc_mcp_catalog::materialise_page(&entries, page);
            Ok(json!({
                "total":   total,
                "query":   query,
                "limit":   limit,
                "offset":  offset,
                "source":  "marketplace",
                "entries": page_entries,
            }))
        }
        Query::Single { name } => match dcc_mcp_catalog::describe(&entries, name) {
            Some(entry) => serde_json::to_value(entry).map_err(|e| e.to_string()),
            None => Err(format!("catalog entry '{name}' not found")),
        },
    }
}

/// Fallback: load catalog from the local `.yml` file.
fn load_from_local_file() -> Result<Vec<dcc_mcp_catalog::CatalogEntry>, String> {
    let path = catalog_yml_path();
    dcc_mcp_catalog::load_from_file(&path).map_err(|e| {
        format!(
            "local catalog load error ({path}): {e}",
            path = path.display()
        )
    })
}

/// Resolve the path to `dcc-mcp-catalog.yml`.
///
/// Priority:
/// 1. `DCC_MCP_CATALOG_PATH` env var (absolute path override)
/// 2. Adjacent to the running executable (`exe_dir/dcc-mcp-catalog.yml`)
/// 3. Current working directory
fn catalog_yml_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("DCC_MCP_CATALOG_PATH") {
        return std::path::PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        let candidate = exe
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .join("dcc-mcp-catalog.yml");
        if candidate.exists() {
            return candidate;
        }
    }
    std::path::PathBuf::from("dcc-mcp-catalog.yml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_root_no_query() {
        assert_eq!(
            parse("gateway://catalog"),
            Some(Query::List {
                query: String::new(),
                limit: None,
                offset: 0,
            })
        );
    }

    #[test]
    fn parse_root_with_query() {
        assert_eq!(
            parse("gateway://catalog?query=maya"),
            Some(Query::List {
                query: "maya".to_string(),
                limit: None,
                offset: 0,
            })
        );
    }

    #[test]
    fn parse_root_with_pagination() {
        assert_eq!(
            parse("gateway://catalog?query=maya&limit=10&offset=20"),
            Some(Query::List {
                query: "maya".to_string(),
                limit: Some(10),
                offset: 20,
            })
        );
    }

    #[test]
    fn parse_root_limit_zero_is_none() {
        // limit=0 is treated as no-limit (None).
        assert_eq!(
            parse("gateway://catalog?query=maya&limit=0"),
            Some(Query::List {
                query: "maya".to_string(),
                limit: None,
                offset: 0,
            })
        );
    }

    #[test]
    fn parse_single_by_name() {
        assert_eq!(
            parse("gateway://catalog/dcc-mcp-maya-skills"),
            Some(Query::Single {
                name: "dcc-mcp-maya-skills".to_string()
            })
        );
    }

    #[test]
    fn parse_single_strips_query_string() {
        assert_eq!(
            parse("gateway://catalog/abc?fresh=1"),
            Some(Query::Single {
                name: "abc".to_string()
            })
        );
    }

    #[test]
    fn parse_returns_none_for_unrelated_uris() {
        assert_eq!(parse("gateway://instances"), None);
        assert_eq!(parse("gateway://diagnostics/process"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn pointer_carries_uri_name_and_mime() {
        let p = pointer();
        assert_eq!(p["uri"], ROOT_URI);
        assert_eq!(p["mimeType"], "application/json");
    }

    // ── build_payload end-to-end (YAML → JSON) ───────────────────────────

    use dcc_mcp_test_utils::EnvVarsGuard;
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn write_catalog_yaml(content: &str) -> NamedTempFile {
        let mut f = NamedTempFile::new().unwrap();
        f.write_all(content.as_bytes()).unwrap();
        f
    }

    async fn build_payload_with_catalog(content: &str, query: &Query) -> Result<Value, String> {
        let file = write_catalog_yaml(content);
        let catalog_path = file
            .path()
            .to_str()
            .expect("temporary path should be UTF-8");
        let _env = EnvVarsGuard::set(&[
            ("DCC_MCP_MARKETPLACE_OFFLINE", Some("1")),
            ("DCC_MCP_CATALOG_PATH", Some(catalog_path)),
        ]);
        LOADER.clear_cache().await;
        build_payload(query).await
    }

    const TWO_ENTRY_YAML: &str = r#"
version: "1"
entries:
  - name: maya-skills
    description: Maya skill pack
    dcc: [maya]
    url: https://example.com/maya
    tags: [skills]
  - name: blender-skills
    description: Blender skill pack
    dcc: [blender]
    url: https://example.com/blender
    tags: [skills]
"#;

    const ONE_ENTRY_YAML: &str = r#"
version: "1"
entries:
  - name: maya-skills
    description: Maya skill pack
    dcc: [maya]
    url: https://example.com/maya
    tags: [skills]
"#;

    #[tokio::test]
    async fn build_payload_list_empty_query_returns_all() {
        let v = build_payload_with_catalog(
            TWO_ENTRY_YAML,
            &Query::List {
                query: String::new(),
                limit: None,
                offset: 0,
            },
        )
        .await
        .expect("build_payload should succeed");

        assert_eq!(v["total"], 2);
    }

    #[tokio::test]
    async fn build_payload_list_keyword_filters_results() {
        let v = build_payload_with_catalog(
            TWO_ENTRY_YAML,
            &Query::List {
                query: "maya".to_string(),
                limit: None,
                offset: 0,
            },
        )
        .await
        .expect("build_payload should succeed");

        assert_eq!(v["total"], 1);
        assert_eq!(v["entries"][0]["name"], "maya-skills");
    }

    #[tokio::test]
    async fn build_payload_list_paginated_limit() {
        let v = build_payload_with_catalog(
            TWO_ENTRY_YAML,
            &Query::List {
                query: String::new(),
                limit: Some(1),
                offset: 0,
            },
        )
        .await
        .expect("build_payload should succeed");

        assert_eq!(v["total"], 2, "total should reflect full result count");
        assert_eq!(v["entries"].as_array().unwrap().len(), 1);
        assert_eq!(v["entries"][0]["name"], "blender-skills");
    }

    #[tokio::test]
    async fn build_payload_list_paginated_offset() {
        let v = build_payload_with_catalog(
            TWO_ENTRY_YAML,
            &Query::List {
                query: String::new(),
                limit: None,
                offset: 1,
            },
        )
        .await
        .expect("build_payload should succeed");

        assert_eq!(v["total"], 2);
        assert_eq!(v["entries"].as_array().unwrap().len(), 1);
        assert_eq!(v["entries"][0]["name"], "maya-skills");
    }

    #[tokio::test]
    async fn build_payload_single_existing_entry_returns_data() {
        let v = build_payload_with_catalog(
            ONE_ENTRY_YAML,
            &Query::Single {
                name: "maya-skills".to_string(),
            },
        )
        .await
        .expect("describe should succeed");

        assert_eq!(v["name"], "maya-skills");
        assert_eq!(v["dcc"][0], "maya");
    }

    #[tokio::test]
    async fn build_payload_single_missing_entry_errors() {
        let err = build_payload_with_catalog(
            ONE_ENTRY_YAML,
            &Query::Single {
                name: "does-not-exist".to_string(),
            },
        )
        .await
        .expect_err("missing entry should return Err");

        assert!(err.contains("not found"));
    }

    #[test]
    fn parse_decodes_percent_encoded_query() {
        let parsed = parse("gateway://catalog?query=maya%20rigging");
        assert_eq!(
            parsed,
            Some(Query::List {
                query: "maya rigging".to_string(),
                limit: None,
                offset: 0,
            })
        );
    }

    #[test]
    fn concurrent_catalog_fixtures_do_not_share_cached_entries() {
        let fixtures = [(ONE_ENTRY_YAML, 1), (TWO_ENTRY_YAML, 2)];
        let workers = fixtures.map(|(fixture, expected_total)| {
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("test runtime should build");

                for _ in 0..16 {
                    let payload = runtime
                        .block_on(build_payload_with_catalog(
                            fixture,
                            &Query::List {
                                query: String::new(),
                                limit: None,
                                offset: 0,
                            },
                        ))
                        .expect("fixture payload should load");
                    assert_eq!(payload["total"], expected_total);
                }
            })
        });

        for worker in workers {
            worker.join().expect("fixture worker should not panic");
        }
    }
}
