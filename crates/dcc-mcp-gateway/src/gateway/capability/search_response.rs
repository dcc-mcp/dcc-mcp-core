//! Cache-aware gateway search execution and response materialization.
//!
//! Centralizes the MCP (`tool_search_tools`) and REST (`handle_v1_search`)
//! search paths so both:
//! 1. Probe [`SearchCache`] using the lock-free `CapabilityIndex::generation()`
//!    **before** contacting `FileRegistry` or backend instances.
//! 2. Trigger stale-while-revalidate background refreshes when the index's
//!    search refresh timestamp has aged past [`SEARCH_REFRESH_WINDOW`], without
//!    blocking cache-hit latency.
//! 3. Materialize cached search hits from pre-split JSON / TOON
//!    [`CompiledTemplate`] segments, splicing dynamic `search_id`,
//!    `request_id`, and `trace_id` values only at exact structural slots.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};

use crate::gateway::admin::trace::{AgentContext, TraceContext};
use crate::gateway::agent_telemetry::AgentWorkflowEvent;
use crate::gateway::capability::search_cache::{
    CachedSearchPayload, CompiledTemplate, SearchCacheKey,
};
use crate::gateway::capability::{RANKER_VERSION, SearchHit, SearchQuery};
use crate::gateway::capability_refresh::{
    SEARCH_REFRESH_WINDOW, SearchRefreshMode, reconcile_search_instances, refresh_search_instances,
};
use crate::gateway::capability_service::{
    SearchResponseContext, apply_search_mode_downgrade, search_hit_to_value_with_context,
    search_service_hits_for_policy_with_generation,
};
use crate::gateway::handlers::rest_support::{RestResponseMetadata, search_response_with_metadata};
use crate::gateway::response_codec::{
    EncodedResponse, ResponseFormat, TokenAccounting, attach_accounting_headers,
    compact_search_payload, encoded_response, estimate_tokens, negotiate_response_format,
};
use crate::gateway::search_telemetry::{
    SearchTelemetryHit, SearchTelemetryInput, SearchTelemetryStore,
};
use crate::gateway::state::GatewayState;

/// Canonical UUID length (`xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`) used by
/// `SearchTelemetryStore::new_search_id()` and template placeholders.
const UUID_STR_LEN: usize = 36;
const TRACE_ID_STR_LEN: usize = 32;
const HYBRID_DOWNGRADE_NOTE: &str =
    "mode=hybrid has no production semantic backend; fell back to mode=fuzzy";

/// Compact hit summaries forwarded to search telemetry.
pub(crate) fn search_hits_for_telemetry(hits: &[SearchHit]) -> Vec<SearchTelemetryHit> {
    hits.iter()
        .map(|hit| SearchTelemetryHit {
            tool_slug: hit.record.tool_slug.clone(),
            skill_name: hit.record.skill_name.clone(),
            dcc_type: hit.record.dcc_type.clone(),
            rank: hit.rank,
            score: hit.score,
            match_reasons: hit.match_reasons.clone(),
            loaded: hit.record.loaded,
        })
        .collect()
}

fn has_cold_instance(gs: &GatewayState, instances: &[dcc_mcp_transport::ServiceEntry]) -> bool {
    instances.iter().any(|entry| {
        gs.capability_index
            .fingerprint_for(entry.instance_id)
            .is_none()
            && !gs
                .capability_index
                .search_refresh_was_attempted(entry.instance_id)
    })
}

fn spawn_background_refresh_if_stale(
    gs: &GatewayState,
    instances: Vec<dcc_mcp_transport::ServiceEntry>,
) {
    if instances.iter().any(|entry| {
        !gs.capability_index
            .search_refresh_is_recent(entry.instance_id, SEARCH_REFRESH_WINDOW)
    }) {
        let state_bg = gs.clone();
        tokio::spawn(async move {
            refresh_search_instances(&state_bg, instances, SearchRefreshMode::Stale).await;
        });
    }
}

fn is_hybrid_downgraded(semantic: &Value) -> bool {
    semantic.get("note").and_then(Value::as_str) == Some(HYBRID_DOWNGRADE_NOTE)
}

fn is_toon_unquoted_id(id: &str) -> bool {
    !id.is_empty()
        && !matches!(id, "true" | "false" | "null")
        && id.bytes().any(|b| b.is_ascii_alphabetic() || b == b'-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn pick_unique_uuid_marker(avoid: &[&str]) -> String {
    loop {
        let candidate = uuid::Uuid::new_v4().to_string();
        if !avoid.iter().any(|s| s.contains(&candidate)) {
            return candidate;
        }
    }
}

fn pick_unique_trace_marker(avoid: &[&str]) -> String {
    loop {
        let hex = uuid::Uuid::new_v4().simple().to_string();
        let candidate = format!("t{}", &hex[1..]);
        if !avoid.iter().any(|s| s.contains(&candidate)) {
            return candidate;
        }
    }
}

fn build_cached_payload(
    hits: &[SearchHit],
    index_generation: &str,
    semantic: &Value,
    telemetry_hits: Arc<Vec<SearchTelemetryHit>>,
) -> (Vec<Value>, CachedSearchPayload, String) {
    let static_hits: Vec<Value> = hits
        .iter()
        .cloned()
        .map(|hit| search_hit_to_value_with_context(hit, None))
        .collect();
    let static_hits_json = serde_json::to_string(&static_hits).unwrap_or_else(|_| "[]".to_string());
    let semantic_json = serde_json::to_string(semantic).unwrap_or_default();
    let avoid = [
        static_hits_json.as_str(),
        semantic_json.as_str(),
        index_generation,
    ];
    let search_marker = pick_unique_uuid_marker(&avoid);
    let avoid_req = [
        static_hits_json.as_str(),
        semantic_json.as_str(),
        index_generation,
        search_marker.as_str(),
    ];
    let request_marker = pick_unique_uuid_marker(&avoid_req);
    let avoid_trace = [
        static_hits_json.as_str(),
        semantic_json.as_str(),
        index_generation,
        search_marker.as_str(),
        request_marker.as_str(),
    ];
    let trace_marker = pick_unique_trace_marker(&avoid_trace);

    let template_ctx =
        SearchResponseContext::new(search_marker.clone(), index_generation.to_string());
    let template_values: Vec<Value> = hits
        .iter()
        .cloned()
        .map(|hit| search_hit_to_value_with_context(hit, Some(&template_ctx)))
        .collect();
    let hits_json_raw =
        serde_json::to_string(&template_values).unwrap_or_else(|_| "[]".to_string());
    let hits_template = CompiledTemplate::compile(&hits_json_raw, &search_marker, None, None);
    let total = template_values.len();
    let hybrid_downgraded = is_hybrid_downgraded(semantic);

    let mut legacy_tpl = json!({
        "total": total,
        "hits": &template_values,
        "semantic": semantic,
        "request_id": &request_marker,
        "trace_id": &trace_marker,
        "index_generation": index_generation,
        "search_id": &search_marker,
        "ranker_version": RANKER_VERSION,
        "search_cache": "hit",
    });
    let rest_json_template_bytes = serde_json::to_vec(&legacy_tpl)
        .map(|bytes| bytes.len())
        .unwrap_or(0);
    // Keep clippy happy even if legacy_tpl was only inspected above.
    let _ = &mut legacy_tpl;

    let mut compact_tpl = compact_search_payload(total, &template_values);
    if let Some(obj) = compact_tpl.as_object_mut() {
        obj.insert("semantic".to_string(), semantic.clone());
        obj.insert("request_id".to_string(), json!(&request_marker));
        obj.insert("trace_id".to_string(), json!(&trace_marker));
        obj.insert("index_generation".to_string(), json!(index_generation));
        obj.insert("search_id".to_string(), json!(&search_marker));
        obj.insert("ranker_version".to_string(), json!(RANKER_VERSION));
        obj.insert("search_cache".to_string(), json!("hit"));
    }
    let rest_toon_template = toon_format::encode_default(&compact_tpl).ok().map(|raw| {
        CompiledTemplate::compile(
            &raw,
            &search_marker,
            Some(&request_marker),
            Some(&trace_marker),
        )
    });

    let payload = CachedSearchPayload {
        hits_template,
        rest_toon_template,
        rest_json_template_bytes,
        hybrid_downgraded,
        total,
        index_generation: index_generation.to_string(),
        telemetry_hits,
    };
    (template_values, payload, search_marker)
}

fn rebind_value_search_id(hits: &mut [Value], marker: &str, search_id: &str) {
    for hit in hits {
        let Some(next_step) = hit.get_mut("next_step") else {
            continue;
        };
        if let Some(id_slot) = next_step
            .pointer_mut("/arguments/meta/search_id")
            .filter(|v| v.as_str() == Some(marker))
        {
            *id_slot = Value::String(search_id.to_string());
        }
        if let Some(id_slot) = next_step
            .pointer_mut("/mcp/_meta/search_id")
            .filter(|v| v.as_str() == Some(marker))
        {
            *id_slot = Value::String(search_id.to_string());
        }
        if let Some(id_slot) = next_step
            .pointer_mut("/mcp/arguments/meta/search_id")
            .filter(|v| v.as_str() == Some(marker))
        {
            *id_slot = Value::String(search_id.to_string());
        }
        if let Some(id_slot) = next_step
            .pointer_mut("/rest/body/meta/search_id")
            .filter(|v| v.as_str() == Some(marker))
        {
            *id_slot = Value::String(search_id.to_string());
        }
    }
}

fn format_mcp_cached_response(
    search_id: &str,
    index_generation: &str,
    total: usize,
    rebound_hits_json: &str,
    semantic: &Value,
) -> String {
    let search_id_json = serde_json::to_string(search_id).unwrap_or_else(|_| "\"\"".to_string());
    let ranker_json =
        serde_json::to_string(RANKER_VERSION).unwrap_or_else(|_| "\"r3\"".to_string());
    let gen_json = serde_json::to_string(index_generation).unwrap_or_else(|_| "\"\"".to_string());
    let semantic_json =
        serde_json::to_string_pretty(semantic).unwrap_or_else(|_| "null".to_string());
    format!(
        "{{\n  \"search_id\": {search_id_json},\n  \"ranker_version\": {ranker_json},\n  \"index_generation\": {gen_json},\n  \"total\": {total},\n  \"hits\": {rebound_hits_json},\n  \"semantic\": {semantic_json},\n  \"search_cache_hit\": true\n}}"
    )
}

fn format_rest_cached_json(
    payload: &CachedSearchPayload,
    rebound_hits_json: &str,
    semantic: &Value,
    metadata: &RestResponseMetadata,
    search_id: &str,
) -> Vec<u8> {
    let semantic_json = serde_json::to_string(semantic).unwrap_or_else(|_| "null".to_string());
    let req_json =
        serde_json::to_string(&metadata.request_id).unwrap_or_else(|_| "\"\"".to_string());
    let trace_json =
        serde_json::to_string(&metadata.trace_id).unwrap_or_else(|_| "\"\"".to_string());
    let gen_json =
        serde_json::to_string(&payload.index_generation).unwrap_or_else(|_| "\"\"".to_string());
    let search_id_json = serde_json::to_string(search_id).unwrap_or_else(|_| "\"\"".to_string());
    let ranker_json =
        serde_json::to_string(RANKER_VERSION).unwrap_or_else(|_| "\"r3\"".to_string());
    format!(
        "{{\"total\":{},\"hits\":{rebound_hits_json},\"semantic\":{semantic_json},\"request_id\":{req_json},\"trace_id\":{trace_json},\"index_generation\":{gen_json},\"search_id\":{search_id_json},\"ranker_version\":{ranker_json},\"search_cache\":\"hit\"}}",
        payload.total
    )
    .into_bytes()
}

fn adjusted_json_bytes_for_toon(template_bytes: usize, request_id: &str, trace_id: &str) -> usize {
    let delta = (request_id.len() as isize - UUID_STR_LEN as isize)
        + (trace_id.len() as isize - TRACE_ID_STR_LEN as isize);
    (template_bytes as isize + delta).max(0) as usize
}

/// Execute the MCP `search` / `search_tools` flow with cache-before-refresh
/// and zero-deserialization cache-hit materialization.
pub(crate) async fn execute_mcp_search_flow(
    gs: &GatewayState,
    query: SearchQuery,
    trace_context: Option<&TraceContext>,
    session_id: Option<&str>,
    agent_context: Option<&AgentContext>,
) -> Result<String, String> {
    let (query, semantic) = apply_search_mode_downgrade(query, gs.semantic_search_enabled);
    let cache_key = SearchCacheKey::from_query(&query);
    let instances = reconcile_search_instances(gs, &query).await;
    let cold_pending = has_cold_instance(gs, &instances);
    let index_gen = gs.capability_index.generation();

    let (response_text, index_generation, total, telemetry_hits, search_id) = if !cold_pending
        && let Some(payload) = gs
            .search_cache
            .get_payload_with_index_gen(&cache_key, Some(&index_gen))
            .filter(|p| p.total > 0)
    {
        spawn_background_refresh_if_stale(gs, instances);
        let search_id = SearchTelemetryStore::new_search_id();
        let rebound_hits = payload.hits_template.render(&search_id, None, None);
        let text = format_mcp_cached_response(
            &search_id,
            &payload.index_generation,
            payload.total,
            &rebound_hits,
            &semantic,
        );
        (
            text,
            payload.index_generation,
            payload.total,
            payload.telemetry_hits.as_ref().clone(),
            search_id,
        )
    } else {
        if cold_pending {
            refresh_search_instances(gs, instances, SearchRefreshMode::Cold).await;
        } else if !instances.is_empty() {
            spawn_background_refresh_if_stale(gs, instances);
        }
        let (hits, index_generation) = search_service_hits_for_policy_with_generation(
            &gs.capability_index,
            &query,
            &gs.policy,
        );
        let search_id = SearchTelemetryStore::new_search_id();
        let telemetry_hits = search_hits_for_telemetry(&hits);
        let total = hits.len();
        let telemetry_arc = Arc::new(telemetry_hits.clone());
        let (mut values, payload, search_marker) =
            build_cached_payload(&hits, &index_generation, &semantic, telemetry_arc);
        if total > 0 {
            gs.search_cache.put_payload(cache_key, payload);
        }
        rebind_value_search_id(&mut values, &search_marker, &search_id);
        let response = json!({
            "search_id": search_id,
            "ranker_version": RANKER_VERSION,
            "index_generation": index_generation,
            "total": total,
            "hits": values,
            "semantic": semantic,
        });
        let text = serde_json::to_string_pretty(&response).map_err(|e| e.to_string())?;
        (text, index_generation, total, telemetry_hits, search_id)
    };

    gs.search_telemetry.record_search(SearchTelemetryInput {
        search_id,
        transport: "mcp".to_string(),
        kind: "tool".to_string(),
        query: query.query.clone(),
        dcc_type: query.dcc_type.clone(),
        dcc_types: query.dcc_types.clone(),
        instance_id: query.instance_id.map(|id| id.to_string()),
        limit: query.limit,
        total,
        ranker_version: RANKER_VERSION.to_string(),
        index_generation,
        hits: telemetry_hits,
        trace_context: trace_context.cloned(),
        session_id: session_id
            .map(str::to_string)
            .or_else(|| agent_context.and_then(|ctx| ctx.session_id.clone())),
        agent_context: agent_context.cloned(),
        tags_any: query.tags_any.clone(),
    });

    Ok(response_text)
}

/// Execute the REST `POST /v1/search` flow with cache-before-refresh and
/// template-based JSON / TOON cache-hit encoding.
pub(crate) async fn execute_rest_search_flow(
    gs: &GatewayState,
    headers: &HeaderMap,
    body: &Value,
    query: SearchQuery,
    trace_context: TraceContext,
    session_id: Option<String>,
    agent_context: Option<AgentContext>,
) -> Response {
    let (query, semantic) = apply_search_mode_downgrade(query, gs.semantic_search_enabled);
    let cache_key = SearchCacheKey::from_query(&query);
    let instances = reconcile_search_instances(gs, &query).await;
    let cold_pending = has_cold_instance(gs, &instances);
    let index_gen = gs.capability_index.generation();

    let (search_id, index_generation, total, telemetry_hits, cached_payload, miss_hits_values) =
        if !cold_pending
            && let Some(payload) = gs
                .search_cache
                .get_payload_with_index_gen(&cache_key, Some(&index_gen))
                .filter(|p| p.total > 0)
        {
            spawn_background_refresh_if_stale(gs, instances);
            let search_id = SearchTelemetryStore::new_search_id();
            (
                search_id,
                payload.index_generation.clone(),
                payload.total,
                payload.telemetry_hits.as_ref().clone(),
                Some(payload),
                None,
            )
        } else {
            if cold_pending {
                refresh_search_instances(gs, instances, SearchRefreshMode::Cold).await;
            } else if !instances.is_empty() {
                spawn_background_refresh_if_stale(gs, instances);
            }
            let (hits, index_generation) = search_service_hits_for_policy_with_generation(
                &gs.capability_index,
                &query,
                &gs.policy,
            );
            let search_id = SearchTelemetryStore::new_search_id();
            let telemetry_hits = search_hits_for_telemetry(&hits);
            let total = hits.len();
            let telemetry_arc = Arc::new(telemetry_hits.clone());
            let (mut values, payload, search_marker) =
                build_cached_payload(&hits, &index_generation, &semantic, telemetry_arc);
            if total > 0 {
                gs.search_cache.put_payload(cache_key, payload);
            }
            rebind_value_search_id(&mut values, &search_marker, &search_id);
            (
                search_id,
                index_generation,
                total,
                telemetry_hits,
                None,
                Some(values),
            )
        };

    let query_dcc_type = query.dcc_type.clone();
    let query_instance_id = query.instance_id.as_ref().map(ToString::to_string);
    gs.search_telemetry.record_search(SearchTelemetryInput {
        search_id: search_id.clone(),
        transport: "rest".to_string(),
        kind: "tool".to_string(),
        query: query.query.clone(),
        dcc_type: query_dcc_type.clone(),
        dcc_types: query.dcc_types.clone(),
        instance_id: query_instance_id.clone(),
        limit: query.limit,
        total,
        ranker_version: RANKER_VERSION.to_string(),
        index_generation: index_generation.clone(),
        hits: telemetry_hits,
        trace_context: Some(trace_context.clone()),
        session_id: session_id.clone(),
        agent_context: agent_context.clone(),
        tags_any: query.tags_any.clone(),
    });
    AgentWorkflowEvent::new("gateway.search", "rest")
        .with_trace_context(Some(&trace_context))
        .with_agent_context(agent_context.as_ref())
        .with_session_id(session_id.as_deref())
        .with_route(
            None,
            None,
            query_dcc_type.as_deref(),
            query_instance_id.as_deref(),
        )
        .with_search_id(Some(&search_id))
        .with_ranker_version(Some(RANKER_VERSION))
        .with_search_result(&json!({"total": total}))
        .with_outcome(true, None)
        .emit();

    let metadata = RestResponseMetadata::from_trace_context(&trace_context)
        .with_index_generation(index_generation)
        .with_search(search_id.clone(), RANKER_VERSION.to_string())
        .with_search_cache_hit(cached_payload.is_some());

    crate::gateway::buddy::emit_search_end(
        &gs.buddy,
        session_id.as_deref(),
        true,
        Some(query.query.as_str()),
        query_dcc_type.as_deref(),
    );

    if let Some(payload) = cached_payload {
        let format = negotiate_response_format(headers, body);
        match format {
            ResponseFormat::Json => {
                let rebound_hits = payload.hits_template.render(&search_id, None, None);
                let json_bytes = format_rest_cached_json(
                    &payload,
                    &rebound_hits,
                    &semantic,
                    &metadata,
                    &search_id,
                );
                let tokens = estimate_tokens(&json_bytes);
                let mut resp = encoded_response(
                    StatusCode::OK,
                    EncodedResponse {
                        format: ResponseFormat::Json,
                        accounting: TokenAccounting {
                            original_bytes: json_bytes.len(),
                            returned_bytes: json_bytes.len(),
                            original_tokens: tokens,
                            returned_tokens: tokens,
                            saved_tokens: 0,
                        },
                        body: json_bytes,
                    },
                );
                metadata.attach_headers(resp.headers_mut());
                return resp;
            }
            ResponseFormat::Toon => {
                if let Some(toon_tpl) = payload.rest_toon_template.as_ref()
                    && payload.hybrid_downgraded == is_hybrid_downgraded(&semantic)
                    && is_toon_unquoted_id(&metadata.request_id)
                    && is_toon_unquoted_id(&metadata.trace_id)
                    && search_id.len() == UUID_STR_LEN
                    && payload.rest_json_template_bytes > 0
                {
                    let toon_body = toon_tpl
                        .render(
                            &search_id,
                            Some(&metadata.request_id),
                            Some(&metadata.trace_id),
                        )
                        .into_bytes();
                    let original_bytes = adjusted_json_bytes_for_toon(
                        payload.rest_json_template_bytes,
                        &metadata.request_id,
                        &metadata.trace_id,
                    );
                    let original_tokens = if original_bytes == 0 {
                        0
                    } else {
                        original_bytes.div_ceil(4)
                    };
                    let returned_tokens = estimate_tokens(&toon_body);
                    let accounting = TokenAccounting {
                        original_bytes,
                        returned_bytes: toon_body.len(),
                        original_tokens,
                        returned_tokens,
                        saved_tokens: original_tokens.saturating_sub(returned_tokens),
                    };
                    let mut resp = Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, ResponseFormat::Toon.content_type())
                        .body(Body::from(toon_body))
                        .unwrap_or_else(|_| Response::new(Body::empty()));
                    attach_accounting_headers(resp.headers_mut(), ResponseFormat::Toon, accounting);
                    metadata.attach_headers(resp.headers_mut());
                    return resp;
                }
                let rebound_hits = payload.hits_template.render(&search_id, None, None);
                let hits_values: Vec<Value> =
                    serde_json::from_str(&rebound_hits).unwrap_or_default();
                return search_response_with_metadata(
                    headers,
                    body,
                    hits_values,
                    &metadata,
                    Some(semantic),
                );
            }
        }
    }

    search_response_with_metadata(
        headers,
        body,
        miss_hits_values.unwrap_or_default(),
        &metadata,
        Some(semantic),
    )
}

#[cfg(test)]
#[path = "search_cache_scaling_tests.rs"]
mod scaling_tests;
