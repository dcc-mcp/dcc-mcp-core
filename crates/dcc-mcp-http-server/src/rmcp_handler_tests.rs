//! Non-blocking regression tests for `DccMcpHandler` (`R2-P0-7`).

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use dcc_mcp_actions::{ToolDispatcher, ToolRegistry};
use dcc_mcp_jsonrpc::{McpResource, ReadResourceResult, ResourceContents};
use dcc_mcp_skill_rest::StaticReadiness;
use dcc_mcp_skills::SkillCatalog;

use super::*;
use crate::rmcp_providers::{ProviderError, ResourceProvider};

struct BlockingResourceProvider {
    entered: mpsc::SyncSender<&'static str>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl ResourceProvider for BlockingResourceProvider {
    fn list_resources(&self, _catalog: &Arc<SkillCatalog>) -> Vec<McpResource> {
        let _ = self.entered.send("list");
        let _ = self.release.lock().unwrap().recv();
        vec![
            McpResource {
                uri: "maya://scene/rig".to_string(),
                name: "Maya Rig".to_string(),
                description: None,
                mime_type: Some("application/json".to_string()),
            },
            McpResource {
                uri: "photoshop://document/layers".to_string(),
                name: "Photoshop Layers".to_string(),
                description: None,
                mime_type: Some("application/json".to_string()),
            },
        ]
    }

    fn read_resource(
        &self,
        uri: &str,
        _catalog: &Arc<SkillCatalog>,
    ) -> Result<ReadResourceResult, ProviderError> {
        let _ = self.entered.send("read");
        let _ = self.release.lock().unwrap().recv();
        Ok(ReadResourceResult {
            contents: vec![ResourceContents {
                uri: uri.to_string(),
                mime_type: Some("application/json".to_string()),
                text: Some("{\"ok\":true}".to_string()),
                blob: None,
            }],
        })
    }
}

#[tokio::test(flavor = "current_thread")]
async fn current_thread_list_and_read_resources_do_not_stall_concurrent_tasks() {
    let registry = Arc::new(ToolRegistry::new());
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
        Arc::clone(&registry),
        Arc::clone(&dispatcher),
    ));
    let state = ServerState::builder(registry, dispatcher, catalog).build();

    let (entered_tx, entered_rx) = mpsc::sync_channel(4);
    let (release_tx, release_rx) = mpsc::sync_channel(4);
    let provider = Arc::new(BlockingResourceProvider {
        entered: entered_tx,
        release: Mutex::new(release_rx),
    });
    let ctx = Arc::new(RegistryContext {
        resource_provider: Some(provider),
        skill_provider: None,
        prompt_provider: None,
        readiness: Arc::new(StaticReadiness::fully_ready()),
        on_skill_catalog_mutated: Arc::new(|| {}),
    });
    let handler = Arc::new(DccMcpHandler::new(state, ctx));

    // 1. list_resources must not block a concurrent async task on current_thread.
    let list_handler = Arc::clone(&handler);
    let list_task = tokio::spawn(async move { list_handler.list_resources_inner().await });
    let kind = tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(2)))
        .await
        .unwrap()
        .expect("list_resources did not enter provider");
    assert_eq!(kind, "list");

    tokio::time::timeout(
        Duration::from_millis(100),
        tokio::time::sleep(Duration::from_millis(5)),
    )
    .await
    .expect("current_thread runtime stalled during list_resources");

    release_tx.send(()).unwrap();
    let listed = tokio::time::timeout(Duration::from_secs(2), list_task)
        .await
        .expect("list_resources did not finish")
        .unwrap()
        .unwrap();
    assert_eq!(listed.resources.len(), 2);

    // 2. read_resource must also run off the current_thread reactor.
    let (entered_tx2, entered_rx2) = mpsc::sync_channel(2);
    let (release_tx2, release_rx2) = mpsc::sync_channel(2);
    let provider2 = Arc::new(BlockingResourceProvider {
        entered: entered_tx2,
        release: Mutex::new(release_rx2),
    });
    let registry2 = Arc::new(ToolRegistry::new());
    let dispatcher2 = Arc::new(ToolDispatcher::new((*registry2).clone()));
    let catalog2 = Arc::new(SkillCatalog::new_with_dispatcher(
        Arc::clone(&registry2),
        Arc::clone(&dispatcher2),
    ));
    let handler2 = Arc::new(DccMcpHandler::new(
        ServerState::builder(registry2, dispatcher2, catalog2).build(),
        Arc::new(RegistryContext {
            resource_provider: Some(provider2),
            skill_provider: None,
            prompt_provider: None,
            readiness: Arc::new(StaticReadiness::fully_ready()),
            on_skill_catalog_mutated: Arc::new(|| {}),
        }),
    ));
    let read_task = tokio::spawn(async move {
        handler2
            .read_resource_inner("photoshop://document/layers".into())
            .await
    });
    let kind2 =
        tokio::task::spawn_blocking(move || entered_rx2.recv_timeout(Duration::from_secs(2)))
            .await
            .unwrap()
            .expect("read_resource did not enter provider");
    assert_eq!(kind2, "read");

    tokio::time::timeout(
        Duration::from_millis(100),
        tokio::time::sleep(Duration::from_millis(5)),
    )
    .await
    .expect("current_thread runtime stalled during read_resource");

    release_tx2.send(()).unwrap();
    let read = tokio::time::timeout(Duration::from_secs(2), read_task)
        .await
        .expect("read_resource did not finish")
        .unwrap()
        .unwrap();
    let debug_repr = format!("{read:?}");
    assert!(
        debug_repr.contains("photoshop://document/layers"),
        "{debug_repr}"
    );
}

#[tokio::test]
async fn legacy_initialize_advertises_completions_only_when_enabled() {
    use rmcp::model::{
        ClientCapabilities, Implementation, InitializeRequestParams, NumberOrString,
    };
    use rmcp::service::{RequestContext, serve_directly};

    struct DummyPeer;
    impl ServerHandler for DummyPeer {}

    let make = |with_provider: bool, enable_resources: bool, enable_prompts: bool| {
        let registry = Arc::new(ToolRegistry::new());
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(registry, dispatcher, catalog)
            .with_features(dcc_mcp_http_types::config::FeatureFlags {
                enable_resources,
                enable_prompts,
                enable_skills_extension: false,
                ..Default::default()
            })
            .build();
        let (tx, _rx) = mpsc::sync_channel(1);
        let (_rtx, rrx) = mpsc::sync_channel(1);
        let provider = with_provider.then(|| {
            Arc::new(BlockingResourceProvider {
                entered: tx,
                release: Mutex::new(rrx),
            }) as Arc<dyn ResourceProvider>
        });
        DccMcpHandler::new(
            state,
            Arc::new(RegistryContext {
                resource_provider: provider,
                skill_provider: None,
                prompt_provider: None,
                readiness: Arc::new(StaticReadiness::fully_ready()),
                on_skill_catalog_mutated: Arc::new(|| {}),
            }),
        )
    };

    let (stream, _remote) = tokio::io::duplex(1024);
    let peer_svc = serve_directly(DummyPeer, stream, None);
    let peer = peer_svc.peer().clone();
    let params = InitializeRequestParams::new(
        ClientCapabilities::default(),
        Implementation::new("probe", "1.0"),
    );

    let enabled = make(true, true, false)
        .initialize(
            params.clone(),
            RequestContext::new(NumberOrString::Number(1), peer.clone()),
        )
        .await
        .unwrap();
    assert!(enabled.capabilities.completions.is_some());

    let no_provider = make(false, true, true)
        .initialize(
            params.clone(),
            RequestContext::new(NumberOrString::Number(2), peer.clone()),
        )
        .await
        .unwrap();
    assert!(no_provider.capabilities.completions.is_none());

    let disabled = make(true, false, false)
        .initialize(params, RequestContext::new(NumberOrString::Number(3), peer))
        .await
        .unwrap();
    assert!(disabled.capabilities.completions.is_none());

    peer_svc.cancel().await.unwrap();
}

#[tokio::test]
async fn skill_provider_alone_does_not_advertise_completions() {
    use rmcp::model::{
        ClientCapabilities, Implementation, InitializeRequestParams, NumberOrString,
    };
    use rmcp::service::{RequestContext, serve_directly};

    struct DummyPeer;
    impl ServerHandler for DummyPeer {}

    let registry = Arc::new(ToolRegistry::new());
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
        Arc::clone(&registry),
        Arc::clone(&dispatcher),
    ));
    let state = ServerState::builder(registry, dispatcher, catalog)
        .with_features(dcc_mcp_http_types::config::FeatureFlags {
            enable_resources: true,
            enable_prompts: false,
            enable_skills_extension: true,
            ..Default::default()
        })
        .build();
    let handler = DccMcpHandler::new(
        state,
        Arc::new(RegistryContext {
            resource_provider: None,
            skill_provider: Some(Arc::new(
                crate::skill_catalog_provider::SkillCatalogProvider,
            )),
            prompt_provider: None,
            readiness: Arc::new(StaticReadiness::fully_ready()),
            on_skill_catalog_mutated: Arc::new(|| {}),
        }),
    );

    assert!(handler.get_info().capabilities.completions.is_none());

    let (stream, _remote) = tokio::io::duplex(1024);
    let peer_svc = serve_directly(DummyPeer, stream, None);
    let peer = peer_svc.peer().clone();
    let params = InitializeRequestParams::new(
        ClientCapabilities::default(),
        Implementation::new("probe", "1.0"),
    );
    let init = handler
        .initialize(params, RequestContext::new(NumberOrString::Number(1), peer))
        .await
        .unwrap();
    assert!(init.capabilities.completions.is_none());

    peer_svc.cancel().await.unwrap();
}
