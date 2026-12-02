//! Focused tests for Admin `/api/workers` endpoint contracts.

#[cfg(all(test, feature = "admin"))]
mod admin_workers_tests {
    use std::time::Duration;

    use axum::http::StatusCode;
    use serde_json::Value;

    use super::super::tests::admin_tests::{body_json, make_gateway_state, make_service_entry};
    use crate::gateway::admin::application::router::build_admin_router;
    use crate::gateway::admin::state::AdminState;

    /// Assert a worker process metric honours its JSON contract.
    ///
    /// `cpu_percent` / `memory_bytes` are wired through the shared
    /// instance-context collector (`gateway/instance_context.rs::sample_metrics`),
    /// which samples the OS process table for `entry.pid`: a number when the PID
    /// exists on the runner, `null` when it does not. Asserting the shape keeps
    /// the projection contract independent of the runner's process table — the
    /// wired-up value is pinned deterministically by
    /// `test_admin_workers_reports_process_metrics_for_live_pid`.
    fn assert_process_metric_shape(value: &Value) {
        assert!(
            value.is_null() || value.is_number(),
            "process metric must be null or a number, got {value:?}"
        );
    }

    #[tokio::test]
    async fn test_admin_workers_reports_process_metrics_for_live_pid() {
        // Register an instance whose PID is guaranteed to exist in the process
        // table (this test process), so the wired-up process-metric path is
        // exercised deterministically instead of depending on which PIDs the
        // runner happens to have.
        let gs = make_gateway_state();
        let pid = std::process::id();
        {
            let reg = &gs.registry;
            reg.register(make_service_entry("houdini", "127.0.0.1", 18814, Some(pid)))
                .unwrap();
        }
        let state = AdminState::new(gs);
        let router = build_admin_router(state);
        let (status, body) = body_json(router, "/api/workers").await;
        assert_eq!(status, StatusCode::OK);
        let workers = body["workers"].as_array().unwrap();
        assert_eq!(workers.len(), 1, "expected 1 worker, got {workers:?}");
        let w = &workers[0];
        assert_eq!(w["pid"], pid);
        assert!(
            w["memory_bytes"].as_u64().is_some_and(|bytes| bytes > 0),
            "a live PID must report resident memory, got {:?}",
            w["memory_bytes"]
        );
        // CPU utilisation is a sampled delta; on some platforms the first
        // sample is not yet usable, so only the type is pinned here.
        assert_process_metric_shape(&w["cpu_percent"]);
    }

    #[tokio::test]
    async fn test_admin_workers_with_registered_instance() {
        let gs = make_gateway_state();
        // Inject one ServiceEntry into the registry.
        {
            let reg = &gs.registry;
            let mut entry = make_service_entry("maya", "127.0.0.1", 18813, Some(4242));
            entry
                .metadata
                .insert("host_rpc_uri".into(), "commandport://127.0.0.1:6000".into());
            entry
                .metadata
                .insert("host_rpc_scheme".into(), "commandport".into());
            entry
                .metadata
                .insert("dispatch_status".into(), "ready".into());
            entry
                .metadata
                .insert("dispatch_ready_at_unix".into(), "1780367000".into());
            entry
                .metadata
                .insert("mcp_url".into(), "http://127.0.0.1:18813/mcp".into());
            entry
                .metadata
                .insert("gateway_runtime_mode".into(), "daemon-backed".into());
            entry
                .metadata
                .insert("gateway_guardian_enabled".into(), "true".into());
            reg.register(entry).unwrap();
        }
        let state = AdminState::new(gs);
        let router = build_admin_router(state);
        let (status, body) = body_json(router, "/api/workers").await;
        assert_eq!(status, StatusCode::OK);
        let workers = body["workers"].as_array().unwrap();
        assert_eq!(workers.len(), 1, "expected 1 worker, got {workers:?}");
        let w = &workers[0];
        assert_eq!(w["dcc_type"], "maya");
        assert_eq!(w["pid"], 4242);
        assert_eq!(w["host"], "127.0.0.1");
        assert_eq!(w["port"], 18813);
        assert_eq!(w["mcp_url"], "http://127.0.0.1:18813/mcp");
        assert_eq!(w["adapter_version"], "0.3.0");
        assert_eq!(w["host_rpc_uri"], "commandport://127.0.0.1:6000");
        assert_eq!(w["host_rpc_scheme"], "commandport");
        assert_eq!(w["dispatch_status"], "ready");
        assert_eq!(w["dispatch_ready"], true);
        assert_eq!(w["dispatch_ready_at_unix"], "1780367000");
        assert_eq!(w["gateway_runtime_mode"], "daemon-backed");
        assert_eq!(w["gateway_guardian_enabled"], true);
        assert_eq!(w["gateway_recovery_driver"], "daemon_guardian");
        assert_eq!(w["registration_refresh_mode"], "file_registry_heartbeat");
        // CPU/memory are wired through the shared instance-context collector,
        // which samples the OS process table for `entry.pid`. Whether PID 4242
        // exists on the runner is not this test's subject, so assert the field
        // contract (number when sampled, null when the PID is absent); see
        // `assert_process_metric_shape` and
        // `test_admin_workers_reports_process_metrics_for_live_pid`.
        assert_process_metric_shape(&w["cpu_percent"]);
        assert_process_metric_shape(&w["memory_bytes"]);
        assert!(w["uptime_secs"].as_u64().is_some());
        // summary should reflect 1 live, 0 stale.
        assert_eq!(body["total"].as_u64(), Some(1));
        assert_eq!(body["summary"]["live"].as_u64(), Some(1));
        assert_eq!(body["summary"]["stale"].as_u64(), Some(0));
    }

    #[tokio::test]
    async fn test_admin_workers_keeps_booting_failure_rows_visible() {
        use dcc_mcp_transport::discovery::types::ServiceStatus;

        let gs = make_gateway_state();
        {
            let reg = &gs.registry;
            let mut booting = make_service_entry("3dsmax", "127.0.0.1", 0, Some(4244));
            booting.status = ServiceStatus::Booting;
            booting
                .metadata
                .insert("failure_reason".into(), "host-rpc connect failed".into());
            booting
                .metadata
                .insert("failure_stage".into(), "host-rpc-connect".into());
            booting
                .metadata
                .insert("host_rpc_uri".into(), "commandport://127.0.0.1:6000".into());
            booting
                .metadata
                .insert("host_rpc_scheme".into(), "commandport".into());
            booting
                .metadata
                .insert("dispatch_status".into(), "unavailable".into());
            reg.register(booting).unwrap();
        }
        let state = AdminState::new(gs);
        let router = build_admin_router(state);
        let (status, body) = body_json(router, "/api/workers").await;
        assert_eq!(status, StatusCode::OK);
        let workers = body["workers"].as_array().unwrap();
        assert_eq!(workers.len(), 1, "expected booting worker row");
        assert_eq!(workers[0]["status"], "booting");
        assert_eq!(workers[0]["port"], 0);
        assert_eq!(workers[0]["failure_reason"], "host-rpc connect failed");
        assert_eq!(workers[0]["failure_stage"], "host-rpc-connect");
        assert_eq!(workers[0]["host_rpc_scheme"], "commandport");
        assert_eq!(workers[0]["dispatch_status"], "unavailable");
        assert_eq!(workers[0]["dispatch_ready"], false);
        assert_eq!(body["summary"]["unhealthy"].as_u64(), Some(1));
    }

    #[tokio::test]
    async fn test_admin_workers_hides_stale_registry_rows() {
        let gs = make_gateway_state();
        {
            let reg = &gs.registry;
            reg.register(make_service_entry("maya", "127.0.0.1", 18813, Some(4242)))
                .unwrap();

            let mut stale = make_service_entry("maya", "127.0.0.1", 18814, Some(4243));
            stale.last_heartbeat = std::time::SystemTime::now() - Duration::from_secs(120);
            reg.register(stale).unwrap();
        }

        let state = AdminState::new(gs);
        let router = build_admin_router(state);
        let (status, body) = body_json(router, "/api/workers").await;

        assert_eq!(status, StatusCode::OK);
        let workers = body["workers"].as_array().unwrap();
        assert_eq!(
            workers.len(),
            1,
            "expected only live workers, got {workers:?}"
        );
        assert_eq!(workers[0]["port"], 18813);
        assert_eq!(body["total"].as_u64(), Some(1));
        assert_eq!(body["summary"]["live"].as_u64(), Some(1));
        assert_eq!(body["summary"]["stale"].as_u64(), Some(0));
    }
}
