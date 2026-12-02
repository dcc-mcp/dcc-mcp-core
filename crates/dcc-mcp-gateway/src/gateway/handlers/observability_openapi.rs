//! OpenAPI documentation helper for `/v1/observability/*` and `/v1/events`.

use serde_json::{Value, json};

#[cfg(feature = "admin")]
pub(crate) fn add_gateway_observability_openapi_paths(doc: &mut Value) {
    if let Some(tags) = doc.get_mut("tags").and_then(Value::as_array_mut)
        && !tags
            .iter()
            .any(|tag| tag.get("name").and_then(Value::as_str) == Some("observability"))
    {
        tags.push(json!({
            "name": "observability",
            "description": "Versioned /v1 observability, SSOT node lifecycle, pre-aggregated analytics, and SSE event replay APIs for external clients.",
        }));
    }

    let Some(paths) = doc.get_mut("paths").and_then(Value::as_object_mut) else {
        return;
    };

    for (path, summary, description, params) in [
        (
            "/v1/observability/nodes",
            "Unified SSOT node lifecycle snapshot",
            "Reconciles discovery registries, readiness diagnostics, circuits, and capability counts into a revisioned node state snapshot.",
            vec![],
        ),
        (
            "/v1/observability/nodes/transitions",
            "Node lifecycle transition history",
            "Returns recent node lifecycle transition events for incremental cursors via `since_seq` and `limit`.",
            vec![
                query_param(
                    "since_seq",
                    json!({"type": "integer", "minimum": 0}),
                    "Return transitions strictly after this sequence number.",
                ),
                query_param(
                    "limit",
                    json!({"type": "integer", "minimum": 1, "maximum": 256}),
                    "Maximum transition records to return.",
                ),
            ],
        ),
        (
            "/v1/observability/health",
            "Gateway health & resource metrics",
            "Returns gateway readiness, runtime process metrics, SQLite queue metrics, and backend counts.",
            vec![],
        ),
        (
            "/v1/observability/reliability",
            "Gateway reliability & 24h session stability",
            "Returns 24h session stability counters, real capability funnel metrics, and SQLite persistence health.",
            vec![],
        ),
        (
            "/v1/observability/analytics/overview",
            "Analytics overview (rollup-accelerated)",
            "Returns KPI metrics, top tools, and daily series backed by pre-aggregated SQLite rollups with raw audit fallback.",
            vec![query_param(
                "range",
                json!({"type": "string", "enum": ["7d", "30d", "90d", "180d", "365d"]}),
                "Analytics aggregation window.",
            )],
        ),
        (
            "/v1/observability/analytics/timeseries",
            "Analytics timeseries (rollup-accelerated)",
            "Returns hourly or daily timeseries metrics backed by pre-aggregated SQLite rollups.",
            vec![
                query_param(
                    "range",
                    json!({"type": "string", "enum": ["7d", "30d", "90d", "180d", "365d"]}),
                    "Analytics aggregation window.",
                ),
                query_param(
                    "granularity",
                    json!({"type": "string", "enum": ["day", "hour"]}),
                    "Bucket granularity.",
                ),
            ],
        ),
        (
            "/v1/observability/analytics/heatmap",
            "Analytics weekday-by-hour heatmap",
            "Returns activity & token heatmap buckets aggregated by weekday and UTC hour.",
            vec![query_param(
                "range",
                json!({"type": "string", "enum": ["7d", "30d", "90d", "180d", "365d"]}),
                "Analytics aggregation window.",
            )],
        ),
        (
            "/v1/observability/workflows",
            "Agent workflow projections with DAG",
            "Returns structured workflows including step dependency DAG (`dag.nodes`, `dag.edges`, `critical_path_ms`).",
            vec![query_param(
                "limit",
                json!({"type": "integer", "minimum": 1, "maximum": 1000}),
                "Maximum workflows to return.",
            )],
        ),
        (
            "/v1/observability/sessions",
            "Session inventory",
            "Lists persisted DCC/agent sessions with summary counters.",
            vec![query_param(
                "limit",
                json!({"type": "integer", "minimum": 1, "maximum": 1000}),
                "Maximum sessions to return.",
            )],
        ),
        (
            "/v1/observability/sessions/{session_id}",
            "Session detail & timeline",
            "Returns detail metadata, traces, tool calls, and lifecycle events for one session.",
            vec![json!({
                "name": "session_id",
                "in": "path",
                "required": true,
                "schema": {"type": "string"}
            })],
        ),
        (
            "/v1/observability/tools",
            "Indexed tool capabilities (read-only)",
            "Returns indexed capabilities without refreshing backends unless `refresh=true` is passed.",
            vec![query_param(
                "refresh",
                json!({"type": "boolean"}),
                "Optional override to force backend refresh.",
            )],
        ),
        (
            "/v1/observability/skills",
            "Indexed skill inventory & adoption (read-only)",
            "Returns indexed skills and adoption telemetry without reloading disk paths unless `refresh=true` is passed.",
            vec![query_param(
                "refresh",
                json!({"type": "boolean"}),
                "Optional override to force skill-path reload and backend refresh.",
            )],
        ),
    ] {
        paths.insert(
            path.to_string(),
            json!({
                "get": {
                    "tags": ["observability"],
                    "summary": summary,
                    "description": description,
                    "parameters": params,
                    "responses": {
                        "200": {
                            "description": "Observability JSON payload",
                            "content": {
                                "application/json": {
                                    "schema": {"type": "object", "additionalProperties": true}
                                }
                            }
                        }
                    }
                }
            }),
        );
    }

    for (path, summary, description) in [
        (
            "/v1/observability/tools/refresh",
            "Explicitly refresh backend tool capabilities",
            "Forces a capability refresh across live DCC backends and updates `index_revision`.",
        ),
        (
            "/v1/observability/skills/refresh",
            "Explicitly reload skill paths and backend skills",
            "Triggers disk skill-path reload followed by backend capability refresh.",
        ),
    ] {
        paths.insert(
            path.to_string(),
            json!({
                "post": {
                    "tags": ["observability"],
                    "summary": summary,
                    "description": description,
                    "responses": {
                        "200": {
                            "description": "Refresh completed",
                            "content": {
                                "application/json": {
                                    "schema": {"type": "object", "additionalProperties": true}
                                }
                            }
                        }
                    }
                }
            }),
        );
    }

    paths.insert(
        "/v1/events".to_string(),
        json!({
            "get": {
                "tags": ["observability"],
                "summary": "Real-time gateway SSE stream with Last-Event-ID replay",
                "description": "Streams real-time gateway events (`node.transition`, contention, notifications) with optional `topics` filter and `since_seq` / `Last-Event-ID` replay.",
                "parameters": [
                    query_param("topics", json!({"type": "string"}), "Comma-separated event topics to subscribe to."),
                    query_param("since_seq", json!({"type": "integer", "minimum": 0}), "Replay node transition events strictly after this sequence id."),
                    {
                        "name": "Last-Event-ID",
                        "in": "header",
                        "required": false,
                        "description": "Standard SSE resume cursor replaying missed events strictly after this id.",
                        "schema": {"type": "string"}
                    }
                ],
                "responses": {
                    "200": {
                        "description": "Server-Sent Events stream",
                        "content": {
                            "text/event-stream": {
                                "schema": {"type": "string"}
                            }
                        }
                    }
                }
            }
        }),
    );
}

#[cfg(feature = "admin")]
fn query_param(name: &str, schema: Value, description: &str) -> Value {
    json!({
        "name": name,
        "in": "query",
        "required": false,
        "description": description,
        "schema": schema
    })
}
