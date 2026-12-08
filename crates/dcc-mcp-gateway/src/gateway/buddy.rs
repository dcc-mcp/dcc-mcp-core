//! Optional zero-cost-when-absent `dcc-buddy` IPC hooks for `dcc-mcp-gateway`.
//!
//! When `dcc-buddy-daemon` is absent or `DCC_BUDDY_DISABLE=1` is set, every
//! helper checks `BuddyClient::is_connected()` (`Ordering::Relaxed`) first and
//! returns immediately without allocating `String` or `TargetRef` payloads.

use dcc_buddy_client::BuddyClient;
use dcc_buddy_protocol::{BuddyEvent, BuddyRole, BuddyStatus, OravPhase, TargetRef};
use dcc_mcp_transport::discovery::types::ServiceEntry;

const GATEWAY_SESSION_ID: &str = "gateway";

#[inline(always)]
fn resolve_session(session_id: Option<&str>) -> &str {
    session_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(GATEWAY_SESSION_ID)
}

fn target_for_dcc(dcc_type: Option<&str>) -> Option<TargetRef> {
    dcc_type
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|app| TargetRef {
            app: Some(app.to_owned()),
            ..Default::default()
        })
}

fn target_for_entry(entry: &ServiceEntry) -> TargetRef {
    TargetRef {
        pid: entry.host_pid.or(entry.pid),
        app: Some(entry.dcc_type.clone()),
        label: entry.display_name.clone(),
        ..Default::default()
    }
}

/// Emit `SessionStart` for the gateway lead session when connected.
#[inline]
pub(crate) fn emit_gateway_session_start(buddy: &BuddyClient) {
    if !buddy.is_connected() {
        return;
    }
    buddy.session_start(
        GATEWAY_SESSION_ID,
        BuddyRole::Lead,
        None,
        "Voxy",
        None,
        None,
    );
}

/// Emit `Status(Search)` + `Orav(Observe)` at the start of `/v1/search`.
#[inline]
pub(crate) fn emit_search_begin(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    query: Option<&str>,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::search_started(session_id, query, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    let detail = query.map(str::trim).filter(|s| !s.is_empty());
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status: BuddyStatus::Search,
        detail: detail.map(str::to_owned),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session: session.to_owned(),
        phase: OravPhase::Observe,
        ok: None,
        detail: detail.map(str::to_owned),
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Done|Failed)` + `Orav(Observe, ok)` when `/v1/search` finishes.
#[inline]
pub(crate) fn emit_search_end(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    ok: bool,
    detail: Option<&str>,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::search_finished(session_id, ok, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    let status = if ok {
        BuddyStatus::Done
    } else {
        BuddyStatus::Failed
    };
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status,
        detail: detail.map(str::to_owned),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session: session.to_owned(),
        phase: OravPhase::Observe,
        ok: Some(ok),
        detail: detail.map(str::to_owned),
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Busy)` + `Orav(Act)` when `/v1/call` or `/v1/call_batch` begins.
#[inline]
pub(crate) fn emit_call_begin(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    detail: &str,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::tool_dispatched(session_id, detail, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status: BuddyStatus::Busy,
        detail: Some(detail.to_owned()),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session: session.to_owned(),
        phase: OravPhase::Act,
        ok: None,
        detail: Some(detail.to_owned()),
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Done|Failed)` + `Orav(Verify, ok)` when `/v1/call` or `/v1/call_batch` ends.
#[inline]
pub(crate) fn emit_call_end(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    detail: &str,
    ok: bool,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::tool_finished(session_id, detail, ok, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    let status = if ok {
        BuddyStatus::Done
    } else {
        BuddyStatus::Failed
    };
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status,
        detail: Some(detail.to_owned()),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session: session.to_owned(),
        phase: OravPhase::Verify,
        ok: Some(ok),
        detail: Some(detail.to_owned()),
        target: target_for_dcc(dcc_type),
    });
}

/// Emit terminal failure events without any detail, for operations that were
/// rejected before policy-processed arguments were available.
#[inline]
pub(crate) fn emit_failed_without_detail(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    search: bool,
) {
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id).to_owned();
    let phase = if search {
        OravPhase::Observe
    } else {
        OravPhase::Verify
    };
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.clone(),
        status: BuddyStatus::Failed,
        detail: None,
        progress: None,
        target: None,
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session,
        phase,
        ok: Some(false),
        detail: None,
        target: None,
    });
}

/// Emit `Status(Connecting)` when a skill starts loading. The companion shows voxels
/// assembling into its body. `detail` carries only the skill name; display text is
/// localized by the companion / agent, never hard-coded here.
#[inline]
pub(crate) fn emit_skill_load_begin(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    skill: Option<&str>,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::skill_loading(session_id, skill, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status: BuddyStatus::Connecting,
        detail: skill
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Busy|Failed)` once a skill has loaded (Busy: ready to act, not "done").
#[inline]
pub(crate) fn emit_skill_load_end(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    skill: Option<&str>,
    ok: bool,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::skill_loaded(session_id, skill, ok, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status: if ok {
            BuddyStatus::Busy
        } else {
            BuddyStatus::Failed
        },
        detail: skill
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Connecting|Idle)` from the instance probe loop in `tasks/health.rs`.
#[inline]
pub(crate) fn emit_instance_probe_status(
    buddy: &BuddyClient,
    session: &str,
    status: BuddyStatus,
    detail: Option<&str>,
    entry: &ServiceEntry,
) {
    if !buddy.is_connected() {
        return;
    }
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status,
        detail: detail.map(str::to_owned),
        progress: None,
        target: Some(target_for_entry(entry)),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use axum::Json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::response::IntoResponse;
    use dcc_buddy_client::BuddyTransport;
    use dcc_buddy_protocol::BuddyCommand;
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use dcc_mcp_transport::discovery::types::ServiceStatus;
    use serde_json::{Value, json};
    use tempfile::tempdir;
    use tower::ServiceExt;

    use crate::gateway::GatewayState;
    use crate::gateway::capability::{CapabilityRecord, InstanceFingerprint, tool_slug};

    fn make_test_gateway_state(buddy: BuddyClient) -> (tempfile::TempDir, GatewayState) {
        let dir = tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let (yield_tx, _) = tokio::sync::watch::channel(false);
        let (events_tx, _) = tokio::sync::broadcast::channel::<String>(8);
        let state = GatewayState {
            instance_resolver: Arc::new(crate::gateway::instance_resolver::InstanceResolver::new()),
            ingress: Arc::new(crate::gateway::http_limits::GatewayIngressState::from_env()),
            resilience: Arc::new(Default::default()),
            registry,
            registry_cache: Arc::new(Default::default()),
            http_instance_registry: Arc::new(parking_lot::RwLock::new(
                crate::gateway::http_registration::HttpInstanceRegistry::default(),
            )),
            mdns_instance_registry: Arc::new(parking_lot::RwLock::new(
                crate::gateway::mdns_registration::MdnsInstanceRegistry::default(),
            )),
            relay_instance_registry: Arc::new(parking_lot::RwLock::new(
                crate::gateway::relay_registration::RelayInstanceRegistry::default(),
            )),
            stale_timeout: Duration::from_secs(30),
            backend_timeout: Duration::from_secs(10),
            async_dispatch_timeout: Duration::from_secs(60),
            wait_terminal_timeout: Duration::from_secs(600),
            server_name: "test".into(),
            server_version: "0.22.2".into(),
            own_host: "127.0.0.1".into(),
            own_port: 9765,
            http_client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
            yield_tx: Arc::new(yield_tx),
            events_tx: Arc::new(events_tx),
            protocol_version: Arc::new(tokio::sync::RwLock::new(None)),
            resource_subscriptions: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
            client_attribution: Arc::new(
                crate::gateway::caller_attribution::ClientAttributionStore::default(),
            ),
            pending_calls: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
            subscriber: crate::gateway::sse_subscriber::SubscriberManager::default(),
            allow_unknown_tools: false,
            policy: Arc::new(crate::gateway::GatewayPolicy::default()),
            adapter_version: None,
            adapter_dcc: None,
            capability_index: Arc::new(crate::gateway::capability::CapabilityIndex::new()),
            search_cache: Arc::new(crate::gateway::capability::search_cache::SearchCache::new(
                Default::default(),
            )),
            event_log: Arc::new(crate::gateway::event_log::EventLog::new()),
            middleware_chain: Arc::new(crate::gateway::middleware::MiddlewareChain::new()),
            instance_diagnostics: Arc::new(
                crate::gateway::instance_diagnostics::InstanceDiagnosticsStore::new(),
            ),
            traffic_capture: Arc::new(crate::gateway::traffic::TrafficCapture::disabled()),
            search_telemetry: Arc::new(
                crate::gateway::search_telemetry::SearchTelemetryStore::new(),
            ),
            debug_routes_enabled: false,
            auth: Arc::new(crate::gateway::security::GatewayAuth::disabled()),
            update_manifest_url: None,
            gateway_persist: false,
            gateway_idle_timeout_secs: 30,
            semantic_search_enabled: false,
            #[cfg(feature = "prometheus")]
            gateway_metrics: Arc::new(crate::gateway::event_log::GatewayMetrics::new()),
            #[cfg(feature = "admin-persist-sqlite")]
            admin_sqlite_lane: None,
            buddy,
            upstreams: std::sync::Arc::new(crate::gateway::upstream::UpstreamHandle::empty()),
        };
        (dir, state)
    }

    struct RecordingTransport {
        frames: Arc<Mutex<Vec<String>>>,
    }

    impl BuddyTransport for RecordingTransport {
        fn write_frame(&mut self, jsonl: &str) -> std::io::Result<()> {
            self.frames.lock().unwrap().push(jsonl.to_string());
            Ok(())
        }

        fn read_line_timeout(&mut self, _timeout: Duration) -> std::io::Result<Option<String>> {
            Ok(None)
        }
    }

    fn connected_test_client() -> (BuddyClient, Arc<Mutex<Vec<String>>>) {
        let frames = Arc::new(Mutex::new(Vec::new()));
        let client = BuddyClient::from_transports(
            "mock://gateway-test",
            Box::new(RecordingTransport {
                frames: Arc::clone(&frames),
            }),
            Box::new(RecordingTransport {
                frames: Arc::new(Mutex::new(Vec::new())),
            }),
        );
        (client, frames)
    }

    async fn collect_events(frames: &Arc<Mutex<Vec<String>>>, min_count: usize) -> Vec<BuddyEvent> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let count = frames.lock().unwrap().len();
            if count >= min_count || Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let captured = frames.lock().unwrap().clone();
        captured
            .iter()
            .filter_map(|line| match BuddyCommand::from_jsonl(line).ok()? {
                BuddyCommand::Emit { event, .. } => Some(event),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn noop_client_is_headless_safe() {
        let client = BuddyClient::noop();
        assert!(!client.is_connected());
        emit_gateway_session_start(&client);
        emit_search_begin(&client, Some("s1"), Some("cube"), Some("maya"));
        emit_search_end(&client, Some("s1"), true, Some("cube"), Some("maya"));
        emit_call_begin(&client, Some("s1"), "maya.abcd.cube", Some("maya"));
        emit_call_end(&client, Some("s1"), "maya.abcd.cube", true, Some("maya"));
        let entry = ServiceEntry::new("maya", "127.0.0.1", 8000);
        emit_instance_probe_status(&client, "maya:1", BuddyStatus::Connecting, None, &entry);
        emit_skill_load_begin(&client, Some("s1"), Some("maya-rigging"), Some("maya"));
        emit_skill_load_end(
            &client,
            Some("s1"),
            Some("maya-rigging"),
            true,
            Some("maya"),
        );
    }

    #[tokio::test]
    async fn skill_load_emits_connecting_then_busy_or_failed() {
        let (client, frames) = connected_test_client();
        emit_skill_load_begin(&client, Some("agent-1"), Some("maya-rigging"), Some("maya"));
        emit_skill_load_end(
            &client,
            Some("agent-1"),
            Some("maya-rigging"),
            true,
            Some("maya"),
        );
        emit_skill_load_end(&client, Some("agent-1"), None, false, None);
        let events = collect_events(&frames, 3).await;
        assert_eq!(events.len(), 3, "expected 3 events, got {events:?}");
        assert!(matches!(
            &events[0],
            BuddyEvent::Status { session, status: BuddyStatus::Connecting, detail: Some(d), .. }
                if session == "agent-1" && d.contains("maya-rigging")
        ));
        assert!(matches!(
            &events[1],
            BuddyEvent::Status {
                status: BuddyStatus::Busy,
                ..
            }
        ));
        assert!(matches!(
            &events[2],
            BuddyEvent::Status {
                status: BuddyStatus::Failed,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn rest_v1_search_emits_search_and_orav_observe() {
        let (client, frames) = connected_test_client();
        let (_dir, gs) = make_test_gateway_state(client);
        let app = crate::gateway::router::build_gateway_router(gs);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/search")
                    .header("content-type", "application/json")
                    .header("x-session-id", "agent-search-1")
                    .body(Body::from(
                        json!({"query": "bevel", "dcc_type": "maya"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let events = collect_events(&frames, 4).await;
        assert_eq!(events.len(), 4, "expected 4 events, got {events:?}");
        assert!(matches!(
            &events[0],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Search,
                detail: Some(d),
                ..
            } if session == "agent-search-1" && d == "bevel"
        ));
        assert!(matches!(
            &events[1],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Observe,
                ok: None,
                ..
            } if session == "agent-search-1"
        ));
        assert!(matches!(
            &events[2],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Done,
                ..
            } if session == "agent-search-1"
        ));
        assert!(matches!(
            &events[3],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Observe,
                ok: Some(true),
                ..
            } if session == "agent-search-1"
        ));
    }

    struct RejectBefore;

    impl crate::gateway::middleware::BeforeCallMiddleware for RejectBefore {
        fn before_call<'a>(
            &'a self,
            _ctx: &'a mut crate::gateway::middleware::CallContext,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<(), crate::gateway::middleware::MiddlewareError>,
                    > + Send
                    + 'a,
            >,
        > {
            Box::pin(async {
                Err(
                    crate::gateway::middleware::MiddlewareError::PolicyViolation(
                        "denied".to_string(),
                    ),
                )
            })
        }
    }

    #[tokio::test]
    async fn mcp_rejected_call_emits_failure_without_unredacted_detail() {
        let (client, frames) = connected_test_client();
        let (_dir, mut gs) = make_test_gateway_state(client);
        gs.middleware_chain = Arc::new(
            crate::gateway::middleware::MiddlewareChain::new().with_before(Arc::new(RejectBefore)),
        );
        let app = crate::gateway::router::build_gateway_router(gs);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("mcp-session-id", "agent-reject-1")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/call",
                            "params": {
                                "name": "call",
                                "arguments": {
                                    "tool_slug": "maya.abcdef00.poly_cube",
                                    "arguments": {"secret": "raw-value"}
                                }
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let events = collect_events(&frames, 2).await;
        assert_eq!(events.len(), 2, "expected 2 events, got {events:?}");
        assert!(matches!(
            &events[0],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Failed,
                detail,
                ..
            } if session == "agent-reject-1" && detail.is_none()
        ));
        assert!(matches!(
            &events[1],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Verify,
                ok: Some(false),
                detail,
                ..
            } if session == "agent-reject-1" && detail.is_none()
        ));
    }

    #[tokio::test]
    async fn mcp_invalid_arguments_emit_failure() {
        let (client, frames) = connected_test_client();
        let (_dir, gs) = make_test_gateway_state(client);
        let app = crate::gateway::router::build_gateway_router(gs);

        // `arguments` is a JSON string, which cannot be coerced to an object.
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("mcp-session-id", "agent-badargs-1")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/call",
                            "params": {
                                "name": "search",
                                "arguments": "not-an-object"
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let events = collect_events(&frames, 2).await;
        assert_eq!(events.len(), 2, "expected 2 events, got {events:?}");
        assert!(matches!(
            &events[0],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Failed,
                ..
            } if session == "agent-badargs-1"
        ));
        assert!(matches!(
            &events[1],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Observe,
                ok: Some(false),
                ..
            } if session == "agent-badargs-1"
        ));
    }

    #[tokio::test]
    async fn stateless_mcp_array_arguments_emit_failure_without_detail() {
        let (client, frames) = connected_test_client();
        let (_dir, gs) = make_test_gateway_state(client);
        let app = crate::gateway::router::build_gateway_router(gs);
        // Stateless rejection must close the buddy operation without leaking raw args.
        let body = json!({
            "jsonrpc": "2.0", "id": "s1", "method": "tools/call",
            "params": {"name": "call",
                "arguments": ["raw-secret", {"tool_slug": "maya.cube.poly_cube"}],
                "_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                          "io.modelcontextprotocol/clientCapabilities": {}}}
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("host", "127.0.0.1")
                    .header("mcp-protocol-version", "2026-07-28")
                    .header("mcp-method", "tools/call")
                    .header("mcp-name", "call")
                    .header("mcp-session-id", "stateless-badargs")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let events = collect_events(&frames, 2).await;
        assert_eq!(events.len(), 2, "got {events:?}");
        assert!(matches!(&events[0], BuddyEvent::Status {
            status: BuddyStatus::Failed, detail: None, session, ..
        } if session == "stateless-badargs"));
        assert!(matches!(&events[1], BuddyEvent::Orav {
            phase: OravPhase::Verify, ok: Some(false), detail: None, session, ..
        } if session == "stateless-badargs"));
        assert!(!frames.lock().unwrap().join("\n").contains("raw-secret"));
    }

    #[tokio::test]
    async fn stateless_mcp_rejection_preserves_agent_context_session() {
        let (client, frames) = connected_test_client();
        let (_dir, gs) = make_test_gateway_state(client);
        let app = crate::gateway::router::build_gateway_router(gs);
        // No session header: a caller that only supplies its session in
        // `_meta.agentContext` must keep ownership of the terminal failure
        // events instead of having them grouped under the shared session.
        let body = json!({
            "jsonrpc": "2.0", "id": "s1", "method": "tools/call",
            "params": {"name": "call",
                "arguments": ["raw-secret", {"tool_slug": "maya.cube.poly_cube"}],
                "_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                          "io.modelcontextprotocol/clientCapabilities": {},
                          "agentContext": {"sessionId": "stateless-badargs"}}}
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("host", "127.0.0.1")
                    .header("mcp-protocol-version", "2026-07-28")
                    .header("mcp-method", "tools/call")
                    .header("mcp-name", "call")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let events = collect_events(&frames, 2).await;
        assert_eq!(events.len(), 2, "got {events:?}");
        assert!(matches!(&events[0], BuddyEvent::Status {
            status: BuddyStatus::Failed, detail: None, session, ..
        } if session == "stateless-badargs"));
        assert!(matches!(&events[1], BuddyEvent::Orav {
            phase: OravPhase::Verify, ok: Some(false), detail: None, session, ..
        } if session == "stateless-badargs"));
        assert!(!frames.lock().unwrap().join("\n").contains("raw-secret"));
    }

    #[tokio::test]
    async fn mcp_call_tool_with_calls_array_is_single_dispatch() {
        let backend_app = axum::Router::new()
            .route(
                "/v1/call",
                axum::routing::post(|headers: axum::http::HeaderMap| async move {
                    let req_id = headers
                        .get("x-request-id")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let mut resp = Json(json!({
                        "success": true,
                        "request_id": req_id,
                        "result": {"created": "pCube1"}
                    }))
                    .into_response();
                    if let Ok(val) = axum::http::HeaderValue::from_str(&req_id) {
                        resp.headers_mut().insert("x-request-id", val);
                    }
                    resp
                }),
            )
            .route(
                "/mcp",
                axum::routing::post(|Json(body): Json<Value>| async move {
                    let id = body.get("id").cloned().unwrap_or(Value::Null);
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{"type": "text", "text": "{\"success\":true}"}],
                            "isError": false
                        }
                    }))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, backend_app).await.ok() });

        let (client, frames) = connected_test_client();
        let (_dir, gs) = make_test_gateway_state(client);
        let entry = ServiceEntry::new("maya", "127.0.0.1", port);
        let slug = tool_slug("maya", &entry.instance_id, "poly_cube");
        gs.registry.register(entry.clone()).unwrap();
        gs.capability_index.upsert_instance(
            entry.instance_id,
            vec![CapabilityRecord::new(
                slug.clone(),
                "poly_cube".into(),
                "poly_cube".into(),
                Some("modeling".into()),
                "Create cube",
                vec!["geo".into()],
                "maya".into(),
                entry.instance_id,
                true,
                true,
                None,
            )],
            InstanceFingerprint(1),
        );
        let app = crate::gateway::router::build_gateway_router(gs);

        // `call_tool` with both a valid tool_slug and a `calls` array still
        // dispatches a single call (see tool_call_tool in tools/mod.rs).
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("mcp-session-id", "agent-single-1")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/call",
                            "params": {
                                "name": "call_tool",
                                "arguments": {
                                    "tool_slug": slug,
                                    "calls": [],
                                    "arguments": {}
                                }
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let events = collect_events(&frames, 4).await;
        assert_eq!(events.len(), 4, "expected 4 events, got {events:?}");
        assert!(matches!(
            &events[0],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Busy,
                detail: Some(d),
                ..
            } if session == "agent-single-1" && d.contains("poly_cube")
        ));
        assert!(matches!(
            &events[2],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Done,
                ..
            } if session == "agent-single-1"
        ));
    }

    #[tokio::test]
    async fn mcp_search_without_session_header_uses_agent_context_session() {
        let (client, frames) = connected_test_client();
        let (_dir, gs) = make_test_gateway_state(client);
        let app = crate::gateway::router::build_gateway_router(gs);

        // No `mcp-session-id` header: the invented `gw-*` correlation id must
        // not become the buddy session; the caller's AgentContext session wins.
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/call",
                            "params": {
                                "name": "search",
                                "arguments": {"query": "bevel", "dcc_type": "maya"},
                                "_meta": {"agentContext": {"sessionId": "caller-session-1"}}
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let events = collect_events(&frames, 4).await;
        assert_eq!(events.len(), 4, "expected 4 events, got {events:?}");
        for event in &events {
            match event {
                BuddyEvent::Status { session, .. } | BuddyEvent::Orav { session, .. } => {
                    assert_eq!(session, "caller-session-1", "unexpected event: {event:?}");
                }
                other => panic!("unexpected event type: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn mcp_search_buddy_detail_uses_redacted_args() {
        let (client, frames) = connected_test_client();
        let (_dir, mut gs) = make_test_gateway_state(client);
        gs.middleware_chain = std::sync::Arc::new(
            crate::gateway::middleware::MiddlewareChain::new().with_before(std::sync::Arc::new(
                crate::gateway::middleware::RedactionMiddleware::new(vec!["query"]),
            )),
        );
        let app = crate::gateway::router::build_gateway_router(gs);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("mcp-session-id", "agent-redacted-1")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/call",
                            "params": {
                                "name": "search",
                                "arguments": {"query": "secret-keyword", "dcc_type": "maya"}
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let events = collect_events(&frames, 4).await;
        assert_eq!(events.len(), 4, "expected 4 events, got {events:?}");
        for event in &events {
            match event {
                BuddyEvent::Status {
                    session, detail, ..
                }
                | BuddyEvent::Orav {
                    session, detail, ..
                } => {
                    assert_eq!(session, "agent-redacted-1");
                    assert_eq!(
                        detail.as_deref(),
                        Some("[REDACTED]"),
                        "raw query leaked: {event:?}"
                    );
                }
                other => panic!("unexpected event type: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn mcp_tools_call_search_emits_same_events_as_rest() {
        let (client, frames) = connected_test_client();
        let (_dir, gs) = make_test_gateway_state(client);
        let app = crate::gateway::router::build_gateway_router(gs);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("mcp-session-id", "agent-mcp-search-1")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/call",
                            "params": {
                                "name": "search",
                                "arguments": {"query": "bevel", "dcc_type": "maya"}
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let events = collect_events(&frames, 4).await;
        assert_eq!(events.len(), 4, "expected 4 events, got {events:?}");
        assert!(matches!(
            &events[0],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Search,
                detail: Some(d),
                ..
            } if session == "agent-mcp-search-1" && d == "bevel"
        ));
        assert!(matches!(
            &events[1],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Observe,
                ok: None,
                ..
            } if session == "agent-mcp-search-1"
        ));
        assert!(matches!(
            &events[2],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Done,
                ..
            } if session == "agent-mcp-search-1"
        ));
        assert!(matches!(
            &events[3],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Observe,
                ok: Some(true),
                ..
            } if session == "agent-mcp-search-1"
        ));
    }

    #[tokio::test]
    async fn mcp_tools_call_call_emits_busy_act_then_done() {
        let backend_app = axum::Router::new()
            .route(
                "/v1/call",
                axum::routing::post(|headers: axum::http::HeaderMap| async move {
                    let req_id = headers
                        .get("x-request-id")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let mut resp = Json(json!({
                        "success": true,
                        "request_id": req_id,
                        "result": {"created": "pCube1"}
                    }))
                    .into_response();
                    if let Ok(val) = axum::http::HeaderValue::from_str(&req_id) {
                        resp.headers_mut().insert("x-request-id", val);
                    }
                    resp
                }),
            )
            .route(
                "/mcp",
                axum::routing::post(|Json(body): Json<Value>| async move {
                    let id = body.get("id").cloned().unwrap_or(Value::Null);
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{"type": "text", "text": "{\"success\":true}"}],
                            "isError": false
                        }
                    }))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, backend_app).await.ok() });

        let (client, frames) = connected_test_client();
        let (_dir, gs) = make_test_gateway_state(client);

        let entry = ServiceEntry::new("maya", "127.0.0.1", port);
        let slug = tool_slug("maya", &entry.instance_id, "poly_cube");
        gs.registry.register(entry.clone()).unwrap();
        gs.capability_index.upsert_instance(
            entry.instance_id,
            vec![CapabilityRecord::new(
                slug.clone(),
                "poly_cube".into(),
                "poly_cube".into(),
                Some("modeling".into()),
                "Create cube",
                vec!["geo".into()],
                "maya".into(),
                entry.instance_id,
                true,
                true,
                None,
            )],
            InstanceFingerprint(1),
        );

        let app = crate::gateway::router::build_gateway_router(gs);
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("mcp-session-id", "agent-mcp-call-1")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 2,
                            "method": "tools/call",
                            "params": {
                                "name": "call",
                                "arguments": {"tool_slug": slug, "arguments": {}}
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let events = collect_events(&frames, 4).await;
        assert_eq!(events.len(), 4, "expected 4 events, got {events:?}");
        assert!(matches!(
            &events[0],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Busy,
                ..
            } if session == "agent-mcp-call-1"
        ));
        assert!(matches!(
            &events[1],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Act,
                ok: None,
                ..
            } if session == "agent-mcp-call-1"
        ));
        assert!(matches!(
            &events[2],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Done,
                ..
            } if session == "agent-mcp-call-1"
        ));
        assert!(matches!(
            &events[3],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Verify,
                ok: Some(true),
                ..
            } if session == "agent-mcp-call-1"
        ));
    }

    #[tokio::test]
    async fn emit_search_end_failed_emits_failed_status_before_orav_observe() {
        let (client, frames) = connected_test_client();
        emit_search_end(
            &client,
            Some("agent-search-err"),
            false,
            Some("no match"),
            Some("maya"),
        );

        let events = collect_events(&frames, 2).await;
        assert_eq!(events.len(), 2, "expected 2 events, got {events:?}");
        assert!(matches!(
            &events[0],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Failed,
                detail: Some(d),
                ..
            } if session == "agent-search-err" && d == "no match"
        ));
        assert!(matches!(
            &events[1],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Observe,
                ok: Some(false),
                ..
            } if session == "agent-search-err"
        ));
    }

    #[tokio::test]
    async fn rest_v1_call_emits_busy_act_then_done_and_failed() {
        let backend_app = axum::Router::new()
            .route(
                "/v1/call",
                axum::routing::post(|headers: axum::http::HeaderMap| async move {
                    let req_id = headers
                        .get("x-request-id")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let mut resp = Json(json!({
                        "success": true,
                        "request_id": req_id,
                        "result": {"created": "pCube1"}
                    }))
                    .into_response();
                    if let Ok(val) = axum::http::HeaderValue::from_str(&req_id) {
                        resp.headers_mut().insert("x-request-id", val);
                    }
                    resp
                }),
            )
            .route(
                "/mcp",
                axum::routing::post(|Json(body): Json<Value>| async move {
                    let id = body.get("id").cloned().unwrap_or(Value::Null);
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{"type": "text", "text": "{\"success\":true}"}],
                            "isError": false
                        }
                    }))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, backend_app).await.ok() });

        let (client, frames) = connected_test_client();
        let (_dir, gs) = make_test_gateway_state(client);

        let entry = ServiceEntry::new("maya", "127.0.0.1", port);
        let slug = tool_slug("maya", &entry.instance_id, "poly_cube");
        gs.registry.register(entry.clone()).unwrap();
        gs.capability_index.upsert_instance(
            entry.instance_id,
            vec![CapabilityRecord::new(
                slug.clone(),
                "poly_cube".into(),
                "poly_cube".into(),
                Some("modeling".into()),
                "Create cube",
                vec!["geo".into()],
                "maya".into(),
                entry.instance_id,
                true,
                true,
                None,
            )],
            InstanceFingerprint(1),
        );

        let app = crate::gateway::router::build_gateway_router(gs.clone());
        let ok_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/call")
                    .header("content-type", "application/json")
                    .header("x-session-id", "agent-call-1")
                    .body(Body::from(
                        json!({"tool_slug": slug, "arguments": {}}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let ok_status = ok_resp.status();
        let ok_body = axum::body::to_bytes(ok_resp.into_body(), 1024 * 64)
            .await
            .unwrap();
        assert_eq!(
            ok_status,
            StatusCode::OK,
            "unexpected /v1/call response: {}",
            String::from_utf8_lossy(&ok_body)
        );

        let events = collect_events(&frames, 4).await;
        assert_eq!(events.len(), 4, "expected 4 call events, got {events:?}");
        assert!(matches!(
            &events[0],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Busy,
                ..
            } if session == "agent-call-1"
        ));
        assert!(matches!(
            &events[1],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Act,
                ok: None,
                ..
            } if session == "agent-call-1"
        ));
        assert!(matches!(
            &events[2],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Done,
                ..
            } if session == "agent-call-1"
        ));
        assert!(matches!(
            &events[3],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Verify,
                ok: Some(true),
                ..
            } if session == "agent-call-1"
        ));

        // Now test a failing call (unknown slug) and a batch call
        frames.lock().unwrap().clear();
        let err_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/call")
                    .header("content-type", "application/json")
                    .header("x-session-id", "agent-call-err")
                    .body(Body::from(
                        json!({"tool_slug": "maya.00000000.missing_tool", "arguments": {}})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(err_resp.status(), StatusCode::OK);

        let err_events = collect_events(&frames, 4).await;
        assert_eq!(err_events.len(), 4);
        assert!(matches!(
            &err_events[2],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Failed,
                ..
            } if session == "agent-call-err"
        ));
        assert!(matches!(
            &err_events[3],
            BuddyEvent::Orav {
                session,
                phase: OravPhase::Verify,
                ok: Some(false),
                ..
            } if session == "agent-call-err"
        ));

        // Batch call
        frames.lock().unwrap().clear();
        let batch_resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/call_batch")
                    .header("content-type", "application/json")
                    .header("x-session-id", "agent-batch-1")
                    .body(Body::from(
                        json!({
                            "calls": [{"tool_slug": slug, "arguments": {}}]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(batch_resp.status(), StatusCode::OK);
        let batch_events = collect_events(&frames, 4).await;
        assert_eq!(batch_events.len(), 4);
        assert!(matches!(
            &batch_events[0],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Busy,
                detail: Some(d),
                ..
            } if session == "agent-batch-1" && d == "call_batch"
        ));
        assert!(matches!(
            &batch_events[2],
            BuddyEvent::Status {
                session,
                status: BuddyStatus::Done,
                ..
            } if session == "agent-batch-1"
        ));
    }

    #[tokio::test]
    async fn health_probe_emits_connecting_and_done_on_recovery() {
        let dead_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);

        let dir = tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let mut entry = ServiceEntry::new("blender", "127.0.0.1", dead_port);
        entry.status = ServiceStatus::Available;
        let key = entry.key();
        registry.register(entry).unwrap();

        let (client, frames) = connected_test_client();
        let cfg = crate::gateway::tasks::health::HealthCheckConfig {
            own_host: "127.0.0.1".into(),
            own_port: 9765,
            health_check_interval_secs: 30,
            health_check_failures: 1,
            buddy: client,
            #[cfg(feature = "prometheus")]
            metrics: Arc::new(crate::gateway::event_log::GatewayMetrics::new()),
        };
        let http_client = reqwest::Client::new();
        let event_log = crate::gateway::event_log::EventLog::new();
        let diagnostics = crate::gateway::instance_diagnostics::InstanceDiagnosticsStore::new();
        let mut failure_counts = HashMap::new();
        let mut port_zero_seen = HashSet::new();

        crate::gateway::tasks::health::run_health_check_tick(
            &registry,
            &http_client,
            &event_log,
            &diagnostics,
            &cfg,
            1,
            &mut failure_counts,
            &mut port_zero_seen,
        )
        .await;

        let events = collect_events(&frames, 1).await;
        assert_eq!(events.len(), 1);
        assert!(matches!(
            &events[0],
            BuddyEvent::Status {
                status: BuddyStatus::Connecting,
                detail: Some(d),
                ..
            } if d == "unreachable"
        ));

        // Now bring up a live readiness endpoint and update the registry entry.
        let ready_app = axum::Router::new().route(
            "/v1/readyz",
            axum::routing::get(|| async {
                Json(json!({
                    "process": true,
                    "dcc": true,
                    "skill_catalog": true,
                    "dispatcher": true,
                    "host_execution_bridge": true,
                    "main_thread_executor": true,
                }))
            }),
        );
        let live_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let live_port = live_listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(live_listener, ready_app).await.ok() });

        let mut recovered = registry.get(&key).unwrap();
        recovered.port = live_port;
        registry.register(recovered).unwrap();

        frames.lock().unwrap().clear();
        crate::gateway::tasks::health::run_health_check_tick(
            &registry,
            &http_client,
            &event_log,
            &diagnostics,
            &cfg,
            1,
            &mut failure_counts,
            &mut port_zero_seen,
        )
        .await;

        let recovery_events = collect_events(&frames, 1).await;
        assert_eq!(recovery_events.len(), 1);
        assert!(matches!(
            &recovery_events[0],
            BuddyEvent::Status {
                status: BuddyStatus::Done,
                detail: Some(d),
                ..
            } if d == "available"
        ));
    }
}
