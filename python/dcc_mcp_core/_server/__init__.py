"""Internal collaborator classes that decompose :class:`DccServerBase` (#486).

These helpers split the responsibilities of the historical 912-line god
object into focused units that can be tested independently. They are
underscore-prefixed because they are an implementation detail; the public
contract remains :class:`dcc_mcp_core.server_base.DccServerBase`.
"""

from __future__ import annotations

from dcc_mcp_core._lazy import lazy_dir
from dcc_mcp_core._lazy import resolve_lazy_symbol
from dcc_mcp_core._server.callable_dispatcher import AdaptivePumpPolicy
from dcc_mcp_core._server.callable_dispatcher import AdaptivePumpStats
from dcc_mcp_core._server.callable_dispatcher import Affinity
from dcc_mcp_core._server.callable_dispatcher import BaseDccCallableDispatcherFull
from dcc_mcp_core._server.callable_dispatcher import BaseDccPump
from dcc_mcp_core._server.callable_dispatcher import DrainStats
from dcc_mcp_core._server.callable_dispatcher import InProcessCallableDispatcher
from dcc_mcp_core._server.callable_dispatcher import JobEntry
from dcc_mcp_core._server.callable_dispatcher import JobOutcome
from dcc_mcp_core._server.callable_dispatcher import PendingEnvelope
from dcc_mcp_core._server.callable_dispatcher import PumpStats
from dcc_mcp_core._server.callable_dispatcher import current_callable_job
from dcc_mcp_core._server.config import CONTEXT_METADATA_ENV
from dcc_mcp_core._server.config import DiagnosticsState
from dcc_mcp_core._server.config import ExecutionBinding
from dcc_mcp_core._server.config import ObservabilityFlags
from dcc_mcp_core._server.config import build_mcp_http_config
from dcc_mcp_core._server.config import collect_context_metadata_from_env
from dcc_mcp_core._server.config import resolve_diagnostics_state
from dcc_mcp_core._server.config import resolve_execution_binding
from dcc_mcp_core._server.config import resolve_observability_flags
from dcc_mcp_core._server.execution_bridge import ExecutionBridgeBinder
from dcc_mcp_core._server.host_pump import HostPumpController
from dcc_mcp_core._server.host_pump import HostPumpSnapshot
from dcc_mcp_core._server.host_pump import HostPumpTimerAdapter
from dcc_mcp_core._server.host_pump import ManualHostTimerAdapter
from dcc_mcp_core._server.host_pump import QtHostTimerAdapter
from dcc_mcp_core._server.host_pump import ThreadedHostTimerAdapter
from dcc_mcp_core._server.host_ui_dispatcher import DEFAULT_UI_JOB_TIMEOUT_MS
from dcc_mcp_core._server.host_ui_dispatcher import DispatcherErrorCode
from dcc_mcp_core._server.host_ui_dispatcher import HostUiDispatcherBase
from dcc_mcp_core._server.host_ui_dispatcher import HostUiJobEntry
from dcc_mcp_core._server.host_ui_dispatcher import current_host_ui_job
from dcc_mcp_core._server.host_ui_dispatcher import host_ui_outcome
from dcc_mcp_core._server.host_ui_dispatcher import normalize_affinity
from dcc_mcp_core._server.inprocess_executor import BaseDccCallableDispatcher
from dcc_mcp_core._server.inprocess_executor import ContinuationOutcome
from dcc_mcp_core._server.inprocess_executor import DeferredToolResult
from dcc_mcp_core._server.inprocess_executor import HostExecutionBridge
from dcc_mcp_core._server.inprocess_executor import InProcessExecutionContext
from dcc_mcp_core._server.inprocess_executor import SplitPhaseOutcome
from dcc_mcp_core._server.inprocess_executor import build_inprocess_executor
from dcc_mcp_core._server.inprocess_executor import clear_script_package
from dcc_mcp_core._server.inprocess_executor import exception_to_error_envelope
from dcc_mcp_core._server.inprocess_executor import run_skill_script
from dcc_mcp_core._server.lifecycle import ServerLifecycleController
from dcc_mcp_core._server.lifecycle_controller import LifecycleController
from dcc_mcp_core._server.minimal_mode import MinimalModeConfig
from dcc_mcp_core._server.observability import FileLoggingManager
from dcc_mcp_core._server.observability import JobPersistenceManager
from dcc_mcp_core._server.observability import TelemetryManager
from dcc_mcp_core._server.observability_facade import ObservabilityFacade
from dcc_mcp_core._server.options import BridgeExecution
from dcc_mcp_core._server.options import DccServerOptions
from dcc_mcp_core._server.options import DiagnosticsOptions
from dcc_mcp_core._server.options import DispatcherExecution
from dcc_mcp_core._server.options import ExecutionMode
from dcc_mcp_core._server.options import ExecutionOptions
from dcc_mcp_core._server.options import GatewayOptions
from dcc_mcp_core._server.options import InlineExecution
from dcc_mcp_core._server.options import ObservabilityOptions
from dcc_mcp_core._server.options import StandaloneMainThreadExecution
from dcc_mcp_core._server.runtime import ServerRuntimeController
from dcc_mcp_core._server.skill_query import SkillQueryClient
from dcc_mcp_core._server.skill_query_mixin import SkillQueryMixin
from dcc_mcp_core._server.tools_list_policy import ENV_EXCLUDE_STUBS_FROM_TOOLS_LIST
from dcc_mcp_core._server.tools_list_policy import ToolsListStubPolicy
from dcc_mcp_core._server.tools_list_policy import apply_tools_list_stub_policy
from dcc_mcp_core._server.tools_list_policy import dcc_exclude_stubs_env_name
from dcc_mcp_core._server.tools_list_policy import env_truthy
from dcc_mcp_core._server.tools_list_policy import resolve_tools_list_stub_policy
from dcc_mcp_core._server.window_resolver import WindowResolver

#: Resolved on first attribute access instead of at import time.
#:
#: ``skill_discovery`` pulls ``dcc_mcp_core.skills.builtin``, which imports
#: ``dcc_mcp_core.dcc_server``, which imports this package — importing it here
#: at module scope closes that cycle and makes any first import that reaches
#: ``_server`` raise ``ImportError: ... (most likely due to a circular
#: import)``. ``import dcc_mcp_core.dcc_server`` is the entry point that hit
#: it; ``dcc_mcp_core.skills.builtin`` is the other one. Deferring this single
#: re-export keeps every entry point importable. Consumers keep working
#: unchanged because ``from dcc_mcp_core._server import
#: SkillDiscoveryController`` resolves the name through ``__getattr__``.
_LAZY_EXPORTS: dict[str, str] = {
    "SkillDiscoveryController": "dcc_mcp_core._server.skill_discovery",
}


def __getattr__(name: str) -> object:
    return resolve_lazy_symbol(name, _LAZY_EXPORTS, module_name=__name__)


def __dir__() -> list[str]:
    return sorted({*globals(), *lazy_dir(_LAZY_EXPORTS)})


__all__ = [
    "CONTEXT_METADATA_ENV",
    "DEFAULT_UI_JOB_TIMEOUT_MS",
    "ENV_EXCLUDE_STUBS_FROM_TOOLS_LIST",
    "AdaptivePumpPolicy",
    "AdaptivePumpStats",
    "Affinity",
    "BaseDccCallableDispatcher",
    "BaseDccCallableDispatcherFull",
    "BaseDccPump",
    "BridgeExecution",
    "ContinuationOutcome",
    "DccServerOptions",
    "DeferredToolResult",
    "DiagnosticsOptions",
    "DiagnosticsState",
    "DispatcherErrorCode",
    "DispatcherExecution",
    "DrainStats",
    "ExecutionBinding",
    "ExecutionBridgeBinder",
    "ExecutionMode",
    "ExecutionOptions",
    "FileLoggingManager",
    "GatewayOptions",
    "HostExecutionBridge",
    "HostPumpController",
    "HostPumpSnapshot",
    "HostPumpTimerAdapter",
    "HostUiDispatcherBase",
    "HostUiJobEntry",
    "InProcessCallableDispatcher",
    "InProcessExecutionContext",
    "InlineExecution",
    "JobEntry",
    "JobOutcome",
    "JobPersistenceManager",
    "LifecycleController",
    "ManualHostTimerAdapter",
    "MinimalModeConfig",
    "ObservabilityFacade",
    "ObservabilityFlags",
    "ObservabilityOptions",
    "PendingEnvelope",
    "PumpStats",
    "QtHostTimerAdapter",
    "ServerLifecycleController",
    "ServerRuntimeController",
    "SkillDiscoveryController",
    "SkillQueryClient",
    "SkillQueryMixin",
    "SplitPhaseOutcome",
    "StandaloneMainThreadExecution",
    "TelemetryManager",
    "ThreadedHostTimerAdapter",
    "ToolsListStubPolicy",
    "WindowResolver",
    "apply_tools_list_stub_policy",
    "build_inprocess_executor",
    "build_mcp_http_config",
    "clear_script_package",
    "collect_context_metadata_from_env",
    "current_callable_job",
    "current_host_ui_job",
    "dcc_exclude_stubs_env_name",
    "env_truthy",
    "exception_to_error_envelope",
    "host_ui_outcome",
    "normalize_affinity",
    "resolve_diagnostics_state",
    "resolve_execution_binding",
    "resolve_observability_flags",
    "resolve_tools_list_stub_policy",
    "run_skill_script",
]
