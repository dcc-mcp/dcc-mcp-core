//! Pure-Rust client and local/remote control-plane operations.
//!
//! Shared by `dcc-mcp-cli`, `dcc-mcp-desktop` (Tauri), `dcc-mcp-ffi`, and
//! `dcc-mcp-node` so local `FileRegistry` discovery, direct MCP calls, gateway
//! REST calls, and gateway profiles never drift across surfaces.

pub mod client;
pub mod http;
pub mod instance_selection;
pub mod local_control;
pub mod local_instance;
pub mod local_registry;
pub mod profile;
pub mod router;
pub mod types;

pub use client::{ClientError, DccMcpClient};
pub use http::{HttpError, HttpGateway};
pub use instance_selection::{InstanceSelectionError, select_instances, select_one_instance};
pub use local_registry::list_local_instances;
pub use profile::{
    GatewayProfile, GatewayProfileStore, GatewayTarget, LOCAL_PROFILE_NAME, default_profile_path,
    list_profiles, register_profile, set_current_profile,
};
pub use router::DccControlPlane;
pub use types::{
    BatchCallItem, BatchCallRequest, CallRequest, DescribeRequest, DirectCallRequest, Endpoint,
    LoadSkillRequest, ReloadSkillsRequest, SearchRequest, StopInstanceRequest, WaitReadyRequest,
};
