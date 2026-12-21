//! dcc-mcp-protocols: MCP protocol type definitions and DCC adapter traits.

pub mod adapters;
pub mod batch_dispatch;
pub mod bridge;
pub mod capacity_contract;
pub mod error_envelope;
pub mod python;

#[cfg(test)]
pub mod mock;
mod types;

pub use adapters::{
    BoundingBox, CaptureResult, DccAdapter, DccCapabilities, DccConnection, DccError, DccErrorCode,
    DccFileIO, DccHierarchy, DccInfo, DccRenderCapture, DccResult, DccSceneInfo, DccSceneManager,
    DccSceneQuery, DccScriptEngine, DccSelection, DccSnapshot, DccTransform, FrameRange,
    ObjectTransform, RenderOutput, SceneInfo, SceneNode, SceneObject, SceneStatistics,
    ScriptLanguage, ScriptResult,
};
pub use bridge::error_codes as bridge_error_codes;
pub use bridge::{
    BRIDGE_PROTOCOL_VERSION, BridgeBatchRequest, BridgeBatchResponse, BridgeCancel,
    BridgeDisconnect, BridgeEvent, BridgeHeartbeat, BridgeHello, BridgeHelloAck, BridgeMessage,
    BridgeParseError, BridgeReady, BridgeRequest, BridgeResponse, RequestId, RpcError,
};
#[allow(deprecated)]
pub use error_envelope::{DccMcpError, ToolCallErrorEnvelope, resolve_request_id};
pub use types::{
    DEFAULT_MIME_TYPE, PromptArgument, PromptDefinition, ResourceAnnotations, ResourceDefinition,
    ResourceTemplateDefinition, ToolAnnotations, ToolDefinition,
};

#[cfg(feature = "python-bindings")]
pub use python::{
    PyBoundingBox, PyCaptureResult, PyDccCapabilities, PyDccError, PyDccErrorCode, PyDccInfo,
    PyFrameRange, PyObjectTransform, PyRenderOutput, PySceneInfo, PySceneNode, PySceneObject,
    PySceneStatistics, PyScriptLanguage, PyScriptResult,
};
