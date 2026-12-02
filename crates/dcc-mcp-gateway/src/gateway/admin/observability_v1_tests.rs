//! Focused contract tests for `/v1/observability/*`, `/v1/events` SSE replay, and OpenAPI exposure.

#[cfg(all(test, feature = "admin"))]
mod tests {
    use std::time::Duration;

    use axum::body::to_bytes;
    use axum::http::{Request, StatusCode};
    use futures::StreamExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::super::application::router::build_v1_debug_router;
    use super::super::state::AdminState;
    use super::super::tests::admin_tests::{body_json, make_gateway_state, make_service_entry};
    use dcc_mcp_transport::discovery::types::ServiceStatus;

    #[tokio::test]
    async fn v1_observability_endpoints_return_expected_contracts() {
        let gs = make_gateway_state();
        let mut maya = make_service_entry("maya", "127.0.0.1", 19101, Some(1001));
        maya.status = ServiceStatus::Available;
        let mut houdini = make_service_entry("houdini", "127.0.0.1", 0, Some(1002));
        houdini.status = ServiceStatus::Booting;
        gs.registry.register(maya).unwrap();
        gs.registry.register(houdini).unwrap();

        let router = build_v1_debug_router(AdminState::new(gs));

        for uri in [
            "/v1/observability/nodes",
            "/v1/observability/nodes/transitions",
            "/v1/observability/health",
            "/v1/observability/reliability",
            "/v1/observability/analytics/overview?range=7d",
            "/v1/observability/analytics/timeseries?range=7d&granularity=day",
            "/v1/observability/analytics/heatmap?range=7d",
            "/v1/observability/workflows?limit=50",
            "/v1/observability/sessions",
            "/v1/observability/tools?refresh=false",
            "/v1/observability/skills?refresh=false",
        ] {
            let (status, _) = body_json(router.clone(), uri).await;
            assert_eq!(status, StatusCode::OK, "expected 200 OK from {uri}");
        }

        let (n_status, nodes) = body_json(router.clone(), "/v1/observability/nodes").await;
        assert_eq!(n_status, StatusCode::OK);
        assert_eq!(nodes["summary"]["total"], 2);
        assert_eq!(nodes["summary"]["ready"], 1);
        assert_eq!(nodes["summary"]["booting"], 1);

        let refresh_resp = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/observability/skills/refresh")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(refresh_resp.status(), StatusCode::OK);
        let bytes = to_bytes(refresh_resp.into_body(), 64 * 1024).await.unwrap();
        let refresh_json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(refresh_json["refreshed"], json!(true));
    }

    #[tokio::test]
    async fn v1_events_replays_node_transitions_from_last_event_id() {
        let gs = make_gateway_state();
        let mut maya = make_service_entry("maya", "127.0.0.1", 19111, Some(2001));
        maya.status = ServiceStatus::Available;
        let mut houdini = make_service_entry("houdini", "127.0.0.1", 19112, Some(2002));
        houdini.status = ServiceStatus::Available;
        gs.registry.register(maya).unwrap();
        gs.registry.register(houdini).unwrap();

        // Trigger initial reconcile so sequences 1 and 2 exist in the ring buffer.
        let emitted = gs.reconcile_node_state().await;
        assert_eq!(emitted.len(), 2);
        assert_eq!(emitted[0].seq, 1);
        assert_eq!(emitted[1].seq, 2);

        let router = build_v1_debug_router(AdminState::new(gs));
        let resp = router
            .oneshot(
                Request::builder()
                    .uri("/v1/events?topics=node.transition")
                    .header("Last-Event-ID", "1")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let mut stream = resp.into_body().into_data_stream();
        let chunk = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .expect("SSE replay chunk should arrive promptly")
            .expect("SSE stream yielded no item")
            .expect("SSE frame should be valid");
        let text = String::from_utf8_lossy(&chunk);
        assert!(
            text.contains("event: node.transition"),
            "expected node.transition event in {text}"
        );
        assert!(
            text.contains("id: 2"),
            "expected replay starting strictly after seq 1 in {text}"
        );
        assert!(
            text.contains("\"replayed\":true"),
            "expected replayed flag in {text}"
        );
    }

    #[tokio::test]
    async fn openapi_documents_v1_observability_and_events_paths() {
        use axum::response::IntoResponse;

        let mut gs = make_gateway_state();
        gs.debug_routes_enabled = true;
        let resp = crate::gateway::handlers::handle_v1_openapi(axum::extract::State(gs))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        for path in [
            "/v1/observability/nodes",
            "/v1/observability/nodes/transitions",
            "/v1/observability/analytics/overview",
            "/v1/observability/workflows",
            "/v1/events",
        ] {
            assert!(
                doc["paths"].get(path).is_some(),
                "OpenAPI missing {path}: {doc:#}"
            );
        }
        assert!(
            doc["tags"]
                .as_array()
                .is_some_and(|tags| tags.iter().any(|tag| tag["name"] == "observability"))
        );
    }
}
