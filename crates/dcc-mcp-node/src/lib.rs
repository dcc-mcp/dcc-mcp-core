//! Node.js / Electron native bindings (`napi-rs`) for `dcc-mcp-core`.
//!
//! - [`core_bridge`] contains the pure-Rust runtime, control-plane, and
//!   in-process gateway adapters shared by Rust unit tests and the N-API addon.
//! - When compiled with `--features napi-addon`, [`addon`] exports `#[napi]`
//!   classes (`JsDccRuntime`, `JsDccControlPlane`, `JsGatewaySession`) that
//!   compile into a platform `.node` binary consumable by Node.js 18+ and
//!   Electron without spawning `dcc-mcp-cli` or `dcc-mcp-server` subprocesses.

pub mod core_bridge;

#[cfg(feature = "napi-addon")]
pub mod addon;

pub use core_bridge::{NodeControlPlaneBridge, NodeGatewaySessionBridge, NodeRuntimeBridge};
