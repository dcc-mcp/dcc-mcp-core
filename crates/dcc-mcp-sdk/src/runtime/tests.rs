use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rstest::rstest;
use serde_json::json;

use super::{EmbeddedDccConfig, EmbeddedDccRuntime, ToolRegistrationSpec};
use crate::control_plane::{DccControlPlane, Endpoint, GatewayTarget, SearchRequest};

#[rstest]
#[case("Unreal", "unreal", "unreal_level__spawn_actor")]
#[case("Maya", "maya", "maya_scene__create_locator")]
#[case("zbrush-studio", "zbrush-studio", "zbrush_mesh__decimate")]
fn registers_and_dispatches_multi_dcc_tools(
    #[case] raw_dcc: &str,
    #[case] normalized_dcc: &str,
    #[case] tool_name: &str,
) {
    let runtime = EmbeddedDccRuntime::new(EmbeddedDccConfig::new(raw_dcc)).unwrap();
    assert_eq!(runtime.dcc_type(), normalized_dcc);

    runtime
        .register_tool(
            ToolRegistrationSpec::new(tool_name, "Test worker-safe tool"),
            |params| Ok(json!({ "ok": true, "echo": params })),
        )
        .unwrap();

    let result = runtime
        .dispatch_inline(tool_name, json!({"target": "hero"}))
        .unwrap();
    assert_eq!(result.output["ok"], true);
    assert_eq!(result.output["echo"]["target"], "hero");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn main_thread_tool_executes_exclusively_on_pumped_host_thread() {
    let reg_dir = tempfile::tempdir().unwrap();
    let config = EmbeddedDccConfig::new("unreal")
        .with_registry_dir(reg_dir.path())
        .with_scene("/Game/Maps/MainLevel.umap")
        .with_dcc_version("5.5.1")
        .with_display_name("UE5-MainEditor");

    let runtime = Arc::new(EmbeddedDccRuntime::new(config).unwrap());
    let (host_tid_tx, host_tid_rx) = std::sync::mpsc::channel();
    let pump_runtime = runtime.clone();
    let stop = Arc::new(AtomicUsize::new(0));
    let stop_flag = stop.clone();

    // Simulate Unreal Engine's GameThread ticker on a dedicated OS thread.
    let game_thread = std::thread::spawn(move || {
        let my_tid = std::thread::current().id();
        host_tid_tx.send(my_tid).unwrap();
        while stop_flag.load(Ordering::Acquire) == 0 {
            let _ = pump_runtime.pump_main_thread(8);
            std::thread::sleep(Duration::from_millis(5));
        }
    });

    let game_thread_id = host_tid_rx.recv().unwrap();
    runtime
        .register_tool(
            ToolRegistrationSpec::new("unreal_actor__spawn", "Spawn an actor on Unreal GameThread")
                .main_thread()
                .with_input_schema(json!({
                    "type": "object",
                    "required": ["actor_class"],
                    "properties": {
                        "actor_class": { "type": "string" }
                    }
                })),
            move |params| {
                let observed = std::thread::current().id();
                Ok(json!({
                    "ran_on_game_thread": observed == game_thread_id,
                    "actor_class": params["actor_class"],
                }))
            },
        )
        .unwrap();

    // Direct worker-thread dispatch MUST be rejected by enforce_thread_affinity!
    let violation =
        runtime.dispatch_inline("unreal_actor__spawn", json!({"actor_class": "PointLight"}));
    assert!(
        violation.is_err(),
        "worker-thread call must fail enforce_thread_affinity"
    );

    let started = runtime.start().await.unwrap();

    // Control plane discovers and calls the embedded runtime via FileRegistry with ZERO subprocesses!
    let cp = DccControlPlane::new(
        GatewayTarget::Local,
        Endpoint::new(started.base_url()),
        reg_dir.path().to_path_buf(),
    );
    let instances = cp.list_instances().await.unwrap();
    assert_eq!(instances["total"], 1);
    assert_eq!(instances["instances"][0]["dcc_type"], "unreal");

    let search = cp
        .search(SearchRequest {
            query: Some("spawn".into()),
            dcc_type: Some("unreal".into()),
            instance_id: None,
            limit: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(search["total"], 1);
    let slug = search["hits"][0]["slug"].as_str().unwrap().to_string();

    let call = cp
        .call(
            slug,
            None,
            None,
            json!({"actor_class": "DirectionalLight"}),
            None,
        )
        .await
        .unwrap();
    assert_eq!(call["success"], true);
    let text = call["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["ran_on_game_thread"], true);
    assert_eq!(parsed["actor_class"], "DirectionalLight");

    started.shutdown().await;
    stop.store(1, Ordering::Release);
    game_thread.join().unwrap();

    // After shutdown, FileRegistry row is immediately deregistered.
    let after = cp.list_instances().await.unwrap();
    assert_eq!(after["total"], 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runtime_restarts_after_shutdown_and_wait_ready_polls_delayed_registration() {
    use crate::control_plane::WaitReadyRequest;
    use std::time::Duration;

    let reg_dir = tempfile::tempdir().unwrap();
    let runtime = Arc::new(
        EmbeddedDccRuntime::new(
            EmbeddedDccConfig::new("maya")
                .with_registry_dir(reg_dir.path())
                .with_scene("shot_restart.ma"),
        )
        .unwrap(),
    );

    runtime
        .register_tool(
            ToolRegistrationSpec::new("maya_scene__inspect", "Inspect scene on main thread")
                .main_thread(),
            |_params| Ok(json!({ "inspected": true })),
        )
        .unwrap();

    // Start #1 -> shutdown -> Start #2 must rebuild an active main-thread queue.
    let first = runtime.start().await.unwrap();
    first.shutdown().await;

    let cp = DccControlPlane::new(
        GatewayTarget::Local,
        Endpoint::new("http://127.0.0.1:9765"),
        reg_dir.path().to_path_buf(),
    );

    // Spawn delayed Start #2 AFTER `wait_ready` begins polling an empty FileRegistry.
    let rt_delayed = runtime.clone();
    let delayed_task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(180)).await;
        rt_delayed.start().await.unwrap()
    });

    let ready = cp
        .wait_ready(WaitReadyRequest {
            dcc_type: Some("maya".into()),
            instance_id: None,
            timeout: Duration::from_secs(5),
            interval: Duration::from_millis(100),
            required: vec!["process".into(), "dispatcher".into()],
        })
        .await
        .unwrap();
    assert_eq!(ready["ready"], true, "unexpected wait_ready: {ready}");

    let second = delayed_task.await.unwrap();
    let rt_pump = runtime.clone();
    let pump_handle = std::thread::spawn(move || {
        for _ in 0..80 {
            if rt_pump.pump_main_thread(8).jobs_executed > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });

    let res = runtime
        .dispatch_async("maya_scene__inspect", json!({}))
        .await
        .unwrap();
    assert_eq!(res.output["inspected"], true);
    pump_handle.join().unwrap();
    second.shutdown().await;
}

/// The SDK registers metadata under the runtime's DCC scope; its handler must
/// be scoped the same way. Otherwise a scoped call can fall through to the
/// last globally registered same-name handler from a different host.
#[test]
fn register_tool_scopes_handler_to_its_dcc() {
    let runtime = EmbeddedDccRuntime::new(EmbeddedDccConfig::new("maya")).unwrap();
    runtime
        .register_tool(
            ToolRegistrationSpec::new("shared_op", "Maya shared op"),
            |_| Ok(json!({"handler": "maya"})),
        )
        .unwrap();

    // The SDK must install a handler bound to the runtime's DCC scope, not a
    // name-only global handler shared with other hosts.
    assert!(
        runtime
            .tool_dispatcher()
            .has_handler_for_dcc("maya", "shared_op"),
        "SDK tool handler was not registered under the runtime DCC scope"
    );

    // Simulate another host registering its own scoped handler later (a
    // name-only registration would correctly replace all scoped bindings).
    // A Maya-scoped call must still run Maya's own handler.
    runtime
        .tool_dispatcher()
        .register_handler_for_dcc("blender", "shared_op", |_| {
            Ok(json!({"handler": "blender"}))
        });
    let result = runtime
        .tool_dispatcher()
        .dispatch(
            "shared_op",
            json!({}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap();
    assert_eq!(result.output["handler"], "maya");
}
