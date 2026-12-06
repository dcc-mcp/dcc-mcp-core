//! Federated external MCP upstreams.
//!
//! DCC applications increasingly ship their own MCP server (Maya 2027, and
//! vendor bridges in other hosts). Those servers expose tools the adapter
//! never sees, and they keep growing without a DCC-MCP release. This module
//! lets an operator register such a server once; the gateway then federates
//! its `tools/list` into the ordinary capability index so `search`, `describe`
//! and `call` work unchanged.
//!
//! # Layering
//!
//! * [`config`] — on-disk `upstreams.json`: schema, atomic writes, file
//!   permission hardening, and secret redaction.
//! * [`import`] — tolerant parsing of MCP client config snippets
//!   (`mcpServers` / `servers`) into upstream entries.
//! * [`federation`] — MCP handshake, TTL cache, namespacing, capability
//!   records, and `tools/call` routing.
//! * [`registry`] — process-wide handle used by `GatewayState`.
//! * [`handlers`] — `/v1/upstreams*` REST surface.
//!
//! Federation deliberately reuses the existing capability index rather than
//! adding a parallel tool table: an upstream is one more index slice keyed by
//! a deterministic instance UUID, so search ranking, policy filters, and the
//! REST/MCP wrappers apply without special cases.

pub(crate) mod config;
pub(crate) mod federation;
pub(crate) mod import;
pub(crate) mod registry;
#[allow(clippy::result_large_err)]
// ServiceError carries disambiguation candidates, like `capability_service`.
pub(crate) mod service;

#[cfg(test)]
pub(crate) mod mock_bridge;

pub use config::{
    DEFAULT_UPSTREAM_TOOL_TTL_SECS, UpstreamConfigFile, UpstreamEntry, UpstreamProbeOutcome,
    default_upstreams_path, redact_headers, resolve_upstreams_path,
};
pub use federation::{
    UpstreamCallError, UpstreamSnapshot, UpstreamTool, call_upstream_tool, describe_upstream_tool,
    upstream_instance_id,
};
pub use import::{ImportedUpstream, UpstreamImportError, import_mcp_client_config};
pub use registry::{
    NativeLink, UpstreamError, UpstreamHandle, linked_instance_for, resolve_native_link,
};

#[cfg(test)]
#[path = "upstream_store_tests.rs"]
mod store_tests;

#[cfg(test)]
#[path = "upstream_federation_tests.rs"]
mod federation_tests;

#[cfg(test)]
#[path = "upstream_gateway_route_tests.rs"]
mod gateway_route_tests;

#[cfg(test)]
#[path = "upstream_review_tests.rs"]
mod review_tests;

#[cfg(test)]
#[path = "upstream_hardening_tests.rs"]
mod hardening_tests;
