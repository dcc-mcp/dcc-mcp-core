use super::*;
use axum::http::HeaderMap;

fn generated_trace(req_id: &str) -> TraceContext {
    let mut headers = HeaderMap::new();
    headers.insert("x-request-id", req_id.parse().unwrap());
    TraceContext::from_headers(&headers)
}

#[test]
fn gateway_generated_trace_id_falls_back_to_session_correlation_for_reformulation() {
    let store = SearchTelemetryStore::with_correlation_capacity(32, 16);

    let first_trace = generated_trace("req-1");
    let second_trace = generated_trace("req-2");
    assert!(first_trace.trace_id_generated);
    assert!(second_trace.trace_id_generated);
    assert_ne!(first_trace.trace_id, second_trace.trace_id);

    // Search 1 with generated trace_id + shared session_id.
    store.record_search(SearchTelemetryInput {
        search_id: "s-1".into(),
        transport: "rest".into(),
        kind: "tool".into(),
        query: "poly sphere".into(),
        dcc_type: Some("maya".into()),
        dcc_types: vec![],
        instance_id: None,
        limit: Some(5),
        total: 0,
        ranker_version: RANKER_VERSION.into(),
        index_generation: "g1".into(),
        hits: vec![],
        trace_context: Some(first_trace),
        session_id: Some("agent-sess-42".into()),
        agent_context: None,
        tags_any: vec![],
    });

    // Search 2 with a different generated trace_id but the SAME session_id must correlate!
    store.record_search(SearchTelemetryInput {
        search_id: "s-2".into(),
        transport: "rest".into(),
        kind: "tool".into(),
        query: "create_sphere".into(),
        dcc_type: Some("maya".into()),
        dcc_types: vec![],
        instance_id: None,
        limit: Some(5),
        total: 1,
        ranker_version: RANKER_VERSION.into(),
        index_generation: "g1".into(),
        hits: vec![],
        trace_context: Some(second_trace),
        session_id: Some("agent-sess-42".into()),
        agent_context: None,
        tags_any: vec![],
    });

    let snap = store.snapshot(10);
    assert_eq!(snap.stats.query_reformulation_count, 1);
    assert_eq!(snap.recent[0].reformulation_of.as_deref(), Some("s-1"));
}

#[test]
fn last_by_correlation_is_strictly_bounded_by_lru_capacity() {
    let store = SearchTelemetryStore::with_correlation_capacity(64, 8);
    for i in 0..50usize {
        store.record_search(SearchTelemetryInput {
            search_id: format!("s-{i}"),
            transport: "mcp".into(),
            kind: "tool".into(),
            query: format!("query_{i}"),
            dcc_type: Some("photoshop".into()),
            dcc_types: vec![],
            instance_id: None,
            limit: Some(5),
            total: 1,
            ranker_version: RANKER_VERSION.into(),
            index_generation: "g1".into(),
            hits: vec![],
            trace_context: None,
            session_id: Some(format!("sess-{i}")),
            agent_context: None,
            tags_any: vec![],
        });
    }
    assert_eq!(store.correlation_len(), 8);
}
