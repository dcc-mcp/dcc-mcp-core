use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::post;
use axum::{Json, Router};
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};
use serde_json::{Value, json};

use super::*;
use crate::gateway::admin::trace::TraceContext;
use crate::gateway::aggregator::tests::helpers::make_gateway_state;
use crate::gateway::capability::SearchQuery;
use crate::gateway::capability::search_cache::{SearchCache, SearchCacheConfig};

async fn spawn_counting_dcc_backend(
    dcc: &'static str,
    action: &'static str,
    calls: Arc<AtomicUsize>,
) -> (u16, tokio::sync::oneshot::Sender<()>) {
    let app = Router::new().route(
        "/v1/search",
        post(move || {
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "total": 1,
                    "hits": [{
                        "skill": format!("{dcc}-pack"),
                        "action": action,
                        "summary": format!("{action} on {dcc}"),
                        "loaded": true,
                        "has_schema": false
                    }]
                }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await
            .ok();
    });
    (port, tx)
}

#[tokio::test]
async fn search_cache_hits_rebind_fresh_search_id_without_backend_calls() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let maya_calls = Arc::new(AtomicUsize::new(0));
    let ps_calls = Arc::new(AtomicUsize::new(0));
    let (maya_port, maya_stop) =
        spawn_counting_dcc_backend("maya", "create_sphere", maya_calls.clone()).await;
    let (ps_port, ps_stop) =
        spawn_counting_dcc_backend("photoshop", "apply_lut", ps_calls.clone()).await;

    for (dcc, port) in [("maya", maya_port), ("photoshop", ps_port)] {
        let mut entry = ServiceEntry::new(dcc, "127.0.0.1", port);
        entry.status = ServiceStatus::Available;
        reg.register(entry).unwrap();
    }
    let gs = make_gateway_state(reg).await;

    // 1. Cold MCP search hits photoshop backend once and seeds SearchCache.
    let query = SearchQuery {
        query: "apply lut".into(),
        dcc_type: Some("photoshop".into()),
        limit: Some(5),
        ..Default::default()
    };
    let mcp_cold_str = execute_mcp_search_flow(&gs, query.clone(), None, Some("sess-1"), None)
        .await
        .unwrap();
    let mcp_cold: Value = serde_json::from_str(&mcp_cold_str).unwrap();
    assert_eq!(ps_calls.load(Ordering::SeqCst), 1);
    assert_eq!(maya_calls.load(Ordering::SeqCst), 0);
    assert_eq!(mcp_cold["total"], 1);
    assert!(mcp_cold.get("search_cache_hit").is_none());
    let id1 = mcp_cold["search_id"].as_str().unwrap().to_string();

    // 2. Warm MCP hit must make 0 backend HTTP calls and bind a fresh search_id in top-level AND next_step.
    let mcp_warm_str = execute_mcp_search_flow(&gs, query.clone(), None, Some("sess-1"), None)
        .await
        .unwrap();
    let mcp_warm: Value = serde_json::from_str(&mcp_warm_str).unwrap();
    assert_eq!(ps_calls.load(Ordering::SeqCst), 1);
    assert_eq!(mcp_warm["search_cache_hit"], json!(true));
    let id2 = mcp_warm["search_id"].as_str().unwrap().to_string();
    assert_ne!(id1, id2);
    assert_eq!(
        mcp_warm["hits"][0]["next_step"]["arguments"]["meta"]["search_id"].as_str(),
        Some(id2.as_str())
    );
    assert_eq!(
        mcp_warm["hits"][0]["next_step"]["mcp"]["_meta"]["search_id"].as_str(),
        Some(id2.as_str())
    );

    // 3. Warm REST JSON hit must reuse SearchCache with 0 backend calls and rebind header + body.
    let mut json_headers = HeaderMap::new();
    json_headers.insert(header::ACCEPT, "application/json".parse().unwrap());
    let rest_body = json!({"query": "apply lut", "dcc_type": "photoshop", "limit": 5});
    let rest_json_resp = execute_rest_search_flow(
        &gs,
        &json_headers,
        &rest_body,
        query.clone(),
        TraceContext::from_headers(&json_headers),
        Some("sess-1".into()),
        None,
    )
    .await;
    assert_eq!(rest_json_resp.status(), StatusCode::OK);
    let hdr_id3 = rest_json_resp
        .headers()
        .get(crate::gateway::response_codec::HEADER_SEARCH_ID)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let json_bytes = axum::body::to_bytes(rest_json_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let rest_json: Value = serde_json::from_slice(&json_bytes).unwrap();
    assert_eq!(ps_calls.load(Ordering::SeqCst), 1);
    assert_eq!(rest_json["search_cache"], json!("hit"));
    assert_eq!(rest_json["search_id"].as_str(), Some(hdr_id3.as_str()));
    assert_ne!(hdr_id3, id2);

    // 4. Warm REST TOON hit must emit TOON body with fresh search_id and 0 backend calls.
    let mut toon_headers = HeaderMap::new();
    toon_headers.insert(header::ACCEPT, "application/toon".parse().unwrap());
    let rest_toon_resp = execute_rest_search_flow(
        &gs,
        &toon_headers,
        &rest_body,
        query,
        TraceContext::from_headers(&toon_headers),
        Some("sess-1".into()),
        None,
    )
    .await;
    assert_eq!(rest_toon_resp.status(), StatusCode::OK);
    let hdr_id4 = rest_toon_resp
        .headers()
        .get(crate::gateway::response_codec::HEADER_SEARCH_ID)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let toon_bytes = axum::body::to_bytes(rest_toon_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let toon_str = String::from_utf8(toon_bytes.to_vec()).unwrap();
    assert_eq!(ps_calls.load(Ordering::SeqCst), 1);
    assert_ne!(hdr_id4, hdr_id3);
    assert!(toon_str.contains(&hdr_id4));
    assert!(toon_str.contains("search_cache: hit"));

    // Telemetry must record all 4 distinct searches.
    let snap = gs.search_telemetry.snapshot(10);
    assert_eq!(snap.recent.len(), 4);

    let _ = maya_stop.send(());
    let _ = ps_stop.send(());
}

#[test]
fn search_cache_parking_lot_does_not_poison_after_panic() {
    let cache = Arc::new(SearchCache::new(SearchCacheConfig::default()));
    let query = SearchQuery {
        query: "sphere".into(),
        ..Default::default()
    };
    let key = SearchCacheKey::from_query(&query);
    cache.put(key.clone(), b"[]".to_vec(), "gen1".into());

    let c2 = cache.clone();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        c2.invalidate();
        panic!("simulated caller panic");
    }));

    // Cache remains completely usable without Mutex poisoning.
    cache.put(key.clone(), b"[1]".to_vec(), "gen2".into());
    assert_eq!(
        cache.get_with_index_gen(&key, Some("gen2")),
        Some(b"[1]".to_vec())
    );
}

#[test]
fn search_cache_key_prevents_delimiter_and_comma_collisions() {
    let q_injected_dt = SearchQuery {
        query: "sphere|dt=maya".into(),
        dcc_type: None,
        ..Default::default()
    };
    let q_structured_dt = SearchQuery {
        query: "sphere".into(),
        dcc_type: Some("maya".into()),
        ..Default::default()
    };
    assert_ne!(
        SearchCacheKey::from_query(&q_injected_dt),
        SearchCacheKey::from_query(&q_structured_dt),
        "query containing |dt= must not collide with dcc_type"
    );

    let q_injected_lo = SearchQuery {
        query: "sphere|lo=true".into(),
        loaded_only: None,
        ..Default::default()
    };
    let q_structured_lo = SearchQuery {
        query: "sphere".into(),
        loaded_only: Some(true),
        ..Default::default()
    };
    assert_ne!(
        SearchCacheKey::from_query(&q_injected_lo),
        SearchCacheKey::from_query(&q_structured_lo),
    );

    let q_tags_single = SearchQuery {
        query: "sphere".into(),
        tags: vec!["a,b".into()],
        ..Default::default()
    };
    let q_tags_split = SearchQuery {
        query: "sphere".into(),
        tags: vec!["a".into(), "b".into()],
        ..Default::default()
    };
    assert_ne!(
        SearchCacheKey::from_query(&q_tags_single),
        SearchCacheKey::from_query(&q_tags_split),
        "tags=[\"a,b\"] must not collide with tags=[\"a\", \"b\"]"
    );

    let q_tags_any_single = SearchQuery {
        query: "sphere".into(),
        tags_any: vec!["a,b".into()],
        ..Default::default()
    };
    let q_tags_any_split = SearchQuery {
        query: "sphere".into(),
        tags_any: vec!["a".into(), "b".into()],
        ..Default::default()
    };
    assert_ne!(
        SearchCacheKey::from_query(&q_tags_any_single),
        SearchCacheKey::from_query(&q_tags_any_split),
    );

    let q_excl_single = SearchQuery {
        query: "sphere".into(),
        exclude_tags: vec!["a,b".into()],
        ..Default::default()
    };
    let q_excl_split = SearchQuery {
        query: "sphere".into(),
        exclude_tags: vec!["a".into(), "b".into()],
        ..Default::default()
    };
    assert_ne!(
        SearchCacheKey::from_query(&q_excl_single),
        SearchCacheKey::from_query(&q_excl_split),
    );

    let q_dts_single = SearchQuery {
        query: "sphere".into(),
        dcc_types: vec!["maya,blender".into()],
        ..Default::default()
    };
    let q_dts_split = SearchQuery {
        query: "sphere".into(),
        dcc_types: vec!["maya".into(), "blender".into()],
        ..Default::default()
    };
    assert_ne!(
        SearchCacheKey::from_query(&q_dts_single),
        SearchCacheKey::from_query(&q_dts_split),
    );

    let q_oq_single = SearchQuery {
        query: "sphere".into(),
        or_queries: vec!["a,b".into()],
        ..Default::default()
    };
    let q_oq_split = SearchQuery {
        query: "sphere".into(),
        or_queries: vec!["a".into(), "b".into()],
        ..Default::default()
    };
    assert_ne!(
        SearchCacheKey::from_query(&q_oq_single),
        SearchCacheKey::from_query(&q_oq_split),
    );

    let q_sh_injected = SearchQuery {
        query: "foo".into(),
        scene_hint: Some("s|ms=10".into()),
        min_score: None,
        ..Default::default()
    };
    let q_sh_split = SearchQuery {
        query: "foo".into(),
        scene_hint: Some("s".into()),
        min_score: Some(10),
        ..Default::default()
    };
    assert_ne!(
        SearchCacheKey::from_query(&q_sh_injected),
        SearchCacheKey::from_query(&q_sh_split),
    );
}

#[tokio::test]
async fn tool_search_tools_delimiter_injection_does_not_pollute_cache() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let app = Router::new().route(
        "/v1/search",
        post(|| async {
            Json(json!({
                "total": 1,
                "hits": [{
                    "skill": "maya-geo",
                    "action": "create_sphere",
                    "summary": "Create polygon sphere",
                    "annotations": {"readOnlyHint": true, "idempotentHint": true},
                    "loaded": true,
                    "has_schema": false
                }]
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await
            .ok();
    });
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", port);
    entry.status = ServiceStatus::Available;
    reg.register(entry).unwrap();
    let gs = make_gateway_state(reg).await;

    // 1. Seed cache with query="sphere", dcc_type="maya".
    let cold_str = crate::gateway::tools::tool_search_tools(
        &gs,
        &json!({"query": "sphere", "dcc_type": "maya"}),
        None,
        Some("sess-inj"),
        None,
    )
    .await
    .unwrap();
    let cold: Value = serde_json::from_str(&cold_str).unwrap();
    assert_eq!(cold["total"], 1);
    assert!(cold.get("search_cache_hit").is_none());

    // 2. Query with embedded "|dt=maya" must NOT hit Maya cache entry!
    let injected_str = crate::gateway::tools::tool_search_tools(
        &gs,
        &json!({"query": "sphere|dt=maya"}),
        None,
        Some("sess-inj"),
        None,
    )
    .await
    .unwrap();
    let injected: Value = serde_json::from_str(&injected_str).unwrap();
    assert!(injected.get("search_cache_hit").is_none());
    assert_eq!(injected["total"], 0);

    // 3. Seed cache with tags=["read-only", "idempotent"], then verify tags=["read-only,idempotent"] does NOT hit it.
    let tags_split_str = crate::gateway::tools::tool_search_tools(
        &gs,
        &json!({"query": "sphere", "tags": ["read-only", "idempotent"]}),
        None,
        Some("sess-inj"),
        None,
    )
    .await
    .unwrap();
    let tags_split: Value = serde_json::from_str(&tags_split_str).unwrap();
    assert_eq!(tags_split["total"], 1);

    let tags_comma_str = crate::gateway::tools::tool_search_tools(
        &gs,
        &json!({"query": "sphere", "tags": ["read-only,idempotent"]}),
        None,
        Some("sess-inj"),
        None,
    )
    .await
    .unwrap();
    let tags_comma: Value = serde_json::from_str(&tags_comma_str).unwrap();
    assert!(tags_comma.get("search_cache_hit").is_none());
    assert_eq!(tags_comma["total"], 0);

    let _ = stop.send(());
}

#[tokio::test]
async fn search_cache_preserves_literal_sentinel_strings_in_summary_across_json_and_toon() {
    const LITERAL_SUMMARY: &str = "Create sphere 00000000-0000-4000-8000-dccsearchid0 \
        00000000-0000-4000-8000-dccreqid0000 000000000000000000000000dcctrace";

    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let app = Router::new().route(
        "/v1/search",
        post(|| async {
            Json(json!({
                "total": 1,
                "hits": [{
                    "skill": "maya-geo",
                    "action": "create_sphere",
                    "summary": LITERAL_SUMMARY,
                    "loaded": true,
                    "has_schema": false
                }]
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await
            .ok();
    });
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", port);
    entry.status = ServiceStatus::Available;
    reg.register(entry).unwrap();
    let gs = make_gateway_state(reg).await;

    let query = SearchQuery {
        query: "sphere".into(),
        dcc_type: Some("maya".into()),
        limit: Some(5),
        ..Default::default()
    };

    // 1. Cold MCP miss
    let cold_str = execute_mcp_search_flow(&gs, query.clone(), None, Some("sess-sentinel"), None)
        .await
        .unwrap();
    let cold: Value = serde_json::from_str(&cold_str).unwrap();
    let cold_id = cold["search_id"].as_str().unwrap().to_string();
    assert_eq!(cold["hits"][0]["summary"].as_str(), Some(LITERAL_SUMMARY));

    // 2. Warm MCP hit -> search_id rebound, summary preserved verbatim
    let warm_str = execute_mcp_search_flow(&gs, query.clone(), None, Some("sess-sentinel"), None)
        .await
        .unwrap();
    let warm: Value = serde_json::from_str(&warm_str).unwrap();
    assert_eq!(warm["search_cache_hit"], json!(true));
    let warm_id = warm["search_id"].as_str().unwrap().to_string();
    assert_ne!(warm_id, cold_id);
    assert_eq!(warm["hits"][0]["summary"].as_str(), Some(LITERAL_SUMMARY));
    assert_eq!(
        warm["hits"][0]["next_step"]["arguments"]["meta"]["search_id"].as_str(),
        Some(warm_id.as_str())
    );

    // 3. Warm REST JSON hit -> summary preserved verbatim
    let mut json_headers = HeaderMap::new();
    json_headers.insert(header::ACCEPT, "application/json".parse().unwrap());
    let rest_body = json!({"query": "sphere", "dcc_type": "maya", "limit": 5});
    let rest_json_resp = execute_rest_search_flow(
        &gs,
        &json_headers,
        &rest_body,
        query.clone(),
        TraceContext::from_headers(&json_headers),
        Some("sess-sentinel".into()),
        None,
    )
    .await;
    assert_eq!(rest_json_resp.status(), StatusCode::OK);
    let json_bytes = axum::body::to_bytes(rest_json_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let rest_json: Value = serde_json::from_slice(&json_bytes).unwrap();
    assert_eq!(rest_json["search_cache"], json!("hit"));
    assert_eq!(
        rest_json["hits"][0]["summary"].as_str(),
        Some(LITERAL_SUMMARY)
    );

    // 4. Warm REST TOON hit -> summary preserved verbatim AND search_id rebound
    let mut toon_headers = HeaderMap::new();
    toon_headers.insert(header::ACCEPT, "application/toon".parse().unwrap());
    let rest_toon_resp = execute_rest_search_flow(
        &gs,
        &toon_headers,
        &rest_body,
        query,
        TraceContext::from_headers(&toon_headers),
        Some("sess-sentinel".into()),
        None,
    )
    .await;
    assert_eq!(rest_toon_resp.status(), StatusCode::OK);
    let toon_id = rest_toon_resp
        .headers()
        .get(crate::gateway::response_codec::HEADER_SEARCH_ID)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let toon_bytes = axum::body::to_bytes(rest_toon_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let toon_str = String::from_utf8(toon_bytes.to_vec()).unwrap();
    assert!(toon_str.contains("search_cache: hit"));
    assert!(toon_str.contains(&toon_id));
    assert!(
        toon_str.contains(LITERAL_SUMMARY),
        "TOON cached output corrupted literal sentinel string in summary: {toon_str}"
    );

    let _ = stop.send(());
}
