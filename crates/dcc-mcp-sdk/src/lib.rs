//! Unified pure-Rust SDK for `dcc-mcp-core`.
//!
//! `dcc-mcp-sdk` provides a single, `pyo3`-free and `clap`-free Rust entry point
//! for building:
//!
//! - **Desktop control planes** such as `dcc-mcp-desktop` (Tauri v2), avoiding
//!   per-command `dcc-mcp-cli` or `dcc-mcp-gateway` child processes.
//! - **In-process DCC plugins and engine hosts** (Unreal Engine, Maya C++,
//!   3ds Max, Houdini HDK, ZBrush, custom studio tools) with deterministic
//!   main-thread callback pumping via [`runtime::EmbeddedDccRuntime`].
//! - **Multi-language native bindings** (`dcc-mcp-ffi` C ABI and `dcc-mcp-node`
//!   Node-API addon) sharing identical routing, registry, and safety semantics.

pub use dcc_mcp_actions as actions;
pub use dcc_mcp_artefact as artefact;
pub use dcc_mcp_capture as capture;
pub use dcc_mcp_gateway_ensure as gateway_ensure;
pub use dcc_mcp_host as host;
pub use dcc_mcp_models as models;
pub use dcc_mcp_naming as naming;
pub use dcc_mcp_paths as paths;
pub use dcc_mcp_process as process;
pub use dcc_mcp_protocols as protocols;
pub use dcc_mcp_sandbox as sandbox;
pub use dcc_mcp_shm as shm;
pub use dcc_mcp_skills as skills;
pub use dcc_mcp_telemetry as telemetry;
pub use dcc_mcp_transport as transport;
pub use dcc_mcp_usd as usd;

#[cfg(feature = "runtime")]
pub use dcc_mcp_http as http;

#[cfg(feature = "marketplace")]
pub use dcc_mcp_catalog as catalog;
#[cfg(feature = "marketplace")]
pub use dcc_mcp_marketplace as marketplace;

#[cfg(feature = "control-plane")]
pub use dcc_mcp_client as mcp_client;
#[cfg(feature = "control-plane")]
pub mod control_plane;

#[cfg(feature = "runtime")]
pub mod runtime;

#[cfg(feature = "gateway-inproc")]
pub mod gateway_host;
