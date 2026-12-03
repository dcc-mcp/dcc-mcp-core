"""Server construction helpers for :class:`dcc_mcp_core.server_base.DccServerBase`.

This module keeps environment probing and ``McpHttpConfig`` assembly out of the
public server facade. The facade still owns orchestration; these helpers own the
construction contract.
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from dataclasses import field
import os
from typing import TYPE_CHECKING
from typing import Any

from dcc_mcp_core._runtime.config_bridge import resolve_mcp_http_config_class
from dcc_mcp_core._server.options import DccServerOptions
from dcc_mcp_core._server.options import DiagnosticsOptions
from dcc_mcp_core._server.options import ExecutionMode
from dcc_mcp_core._server.options import ObservabilityOptions
from dcc_mcp_core._server.options import _BridgeExecution
from dcc_mcp_core._server.options import _DispatcherExecution
from dcc_mcp_core._server.options import _StandaloneMainThreadExecution
from dcc_mcp_core._server.tools_list_policy import apply_tools_list_stub_policy
from dcc_mcp_core.constants import ENV_ASSET
from dcc_mcp_core.constants import ENV_ASSET_TYPE
from dcc_mcp_core.constants import ENV_CONTEXT_BUNDLE
from dcc_mcp_core.constants import ENV_CONTEXT_KIND
from dcc_mcp_core.constants import ENV_DCC_SKILL_PATHS_TEMPLATE
from dcc_mcp_core.constants import ENV_DISABLE_FILE_LOGGING
from dcc_mcp_core.constants import ENV_DISABLE_JOB_PERSISTENCE
from dcc_mcp_core.constants import ENV_DISABLE_TELEMETRY
from dcc_mcp_core.constants import ENV_PACKAGE_PROVENANCE
from dcc_mcp_core.constants import ENV_PRODUCTION_DOMAIN
from dcc_mcp_core.constants import ENV_PROJECT
from dcc_mcp_core.constants import ENV_PROMPT_PATHS
from dcc_mcp_core.constants import ENV_RESOURCE_PATHS
from dcc_mcp_core.constants import ENV_SEQUENCE
from dcc_mcp_core.constants import ENV_SHOT
from dcc_mcp_core.constants import ENV_SKILL_PATHS
from dcc_mcp_core.constants import ENV_TASK
from dcc_mcp_core.constants import ENV_TOOLSET_PROFILE
from dcc_mcp_core.env import env_flag

try:
    from dcc_mcp_core._runtime.config_bridge import resolve_mcp_http_config_class
except ImportError:

    def resolve_mcp_http_config_class() -> type:
        from dcc_mcp_core._core import McpHttpConfig

        return McpHttpConfig


try:
    from dcc_mcp_core._core import McpHttpConfig
except ImportError:

    @dataclass
    class McpHttpConfig:
        """Pure-Python fallback for the core HTTP config."""

        port: int
        server_name: str = "dcc-mcp-server"
        server_version: str | None = None
        host: str = "127.0.0.1"
        endpoint_path: str = "/mcp"
        max_sessions: int = 100
        enable_cors: bool = False
        request_timeout_ms: int = 120_000
        gateway_port: int = 9765
        registry_dir: str | None = None
        dcc_version: str | None = None
        scene: str | None = None
        dcc_type: str = ""
        host_pid: int | None = None
        instance_metadata: dict[str, str] = field(default_factory=dict)
        standalone_main_thread_execution: bool = False
        bare_tool_names: bool = True
        sandbox_policy: Any = None
        exclude_skill_stubs_from_tools_list: bool = False
        exclude_group_stubs_from_tools_list: bool = False
        job_storage_path: str | None = None
        job_retention_hours: int | None = None
        job_ttl_secs: int | None = None
        job_max_terminal_jobs: int | None = None
        backend_timeout_ms: int = 120_000
        _job_recovery: str = field(default="drop", repr=False)

        @property
        def job_recovery(self) -> str:
            return self._job_recovery

        @job_recovery.setter
        def job_recovery(self, value: str) -> None:
            normalized = value.strip().lower()
            if normalized not in {"drop", "requeue"}:
                raise ValueError(f"Unsupported job_recovery value: {value!r}")
            self._job_recovery = normalized


if TYPE_CHECKING:
    from dcc_mcp_core._server.inprocess_executor import BaseDccCallableDispatcher
    from dcc_mcp_core._server.inprocess_executor import HostExecutionBridge


@dataclass(frozen=True)
class ObservabilityFlags:
    """Effective observability switches after runtime env overrides."""

    file_logging: bool
    job_persistence: bool
    telemetry: bool


@dataclass(frozen=True)
class DiagnosticsState:
    """Resolved DCC process/window state used by diagnostics."""

    dcc_pid: int
    window_title: str | None
    window_handle: int | None
    snapshot_provider: Any | None


@dataclass(frozen=True)
class ExecutionBinding:
    """Resolved host execution collaborators for one server instance."""

    bridge: HostExecutionBridge | None
    dispatcher: BaseDccCallableDispatcher | None
    standalone_main_thread: bool = False
    register_inprocess_executor: bool = False


CONTEXT_METADATA_ENV: dict[str, str] = {
    "context_bundle": ENV_CONTEXT_BUNDLE,
    "production_domain": ENV_PRODUCTION_DOMAIN,
    "context_kind": ENV_CONTEXT_KIND,
    "project": ENV_PROJECT,
    "sequence": ENV_SEQUENCE,
    "shot": ENV_SHOT,
    "asset": ENV_ASSET,
    "asset_type": ENV_ASSET_TYPE,
    "task": ENV_TASK,
    "toolset_profile": ENV_TOOLSET_PROFILE,
    "package_provenance": ENV_PACKAGE_PROVENANCE,
    "skill_paths": ENV_SKILL_PATHS,
    "resource_paths": ENV_RESOURCE_PATHS,
    "prompt_paths": ENV_PROMPT_PATHS,
}


def resolve_observability_flags(options: ObservabilityOptions) -> ObservabilityFlags:
    """Return effective observability flags after env-var overrides."""
    return ObservabilityFlags(
        file_logging=options.enable_file_logging and not env_flag(ENV_DISABLE_FILE_LOGGING, truthy=("1",)),
        job_persistence=options.enable_job_persistence and not env_flag(ENV_DISABLE_JOB_PERSISTENCE, truthy=("1",)),
        telemetry=options.enable_telemetry and not env_flag(ENV_DISABLE_TELEMETRY, truthy=("1",)),
    )


def resolve_diagnostics_state(options: DiagnosticsOptions) -> DiagnosticsState:
    """Return diagnostic process/window context with defaults resolved."""
    return DiagnosticsState(
        dcc_pid=options.dcc_pid if options.dcc_pid is not None else os.getpid(),
        window_title=options.window_title,
        window_handle=options.window_handle,
        snapshot_provider=options.snapshot_provider,
    )


def resolve_execution_binding(mode: ExecutionMode) -> ExecutionBinding:
    """Resolve the execution tagged union to concrete collaborators."""
    if isinstance(mode, _BridgeExecution):
        return ExecutionBinding(
            bridge=mode.bridge,
            dispatcher=mode.bridge.dispatcher,
            register_inprocess_executor=True,
        )
    if isinstance(mode, _DispatcherExecution):
        return ExecutionBinding(
            bridge=None,
            dispatcher=mode.dispatcher,
            register_inprocess_executor=True,
        )
    if isinstance(mode, _StandaloneMainThreadExecution):
        return ExecutionBinding(
            bridge=None,
            dispatcher=None,
            standalone_main_thread=True,
            register_inprocess_executor=True,
        )
    return ExecutionBinding(bridge=None, dispatcher=None)


def collect_context_metadata_from_env(dcc_name: str) -> dict[str, str]:
    """Collect Rez-resolved context metadata for gateway discovery."""
    metadata: dict[str, str] = {}
    for key, env_name in CONTEXT_METADATA_ENV.items():
        value = os.environ.get(env_name, "")
        if value:
            metadata[key] = value
    dcc_skill_paths = os.environ.get(ENV_DCC_SKILL_PATHS_TEMPLATE.format(dcc_name.upper()), "")
    if dcc_skill_paths:
        metadata["dcc_skill_paths"] = dcc_skill_paths
    return metadata


def build_mcp_http_config(
    options: DccServerOptions,
    *,
    package_version: str,
    version_provider: Callable[[], str],
) -> Any:
    """Build the ``McpHttpConfig`` for ``DccServerBase`` from resolved options."""
    McpHttpConfig = resolve_mcp_http_config_class()
    config = McpHttpConfig(
        port=options.port,
        server_name=options.server_name or f"{options.dcc_name}-mcp",
        server_version=options.server_version if options.server_version is not None else package_version,
    )

    gateway = options.gateway
    # Explicit port (including 0 to disable) overrides the Rust default.
    if gateway.port is not None:
        config.gateway_port = gateway.port
    # The adapter composition root is local-only unless explicitly opted in.
    # Do not inherit the legacy raw McpHttpConfig wildcard listener defaults.
    config.gateway_remote_host = gateway.remote_host if gateway.remote_host is not None else "127.0.0.1"
    config.gateway_remote_port = gateway.remote_port if gateway.remote_port is not None else 0
    if gateway.registry_dir:
        config.registry_dir = gateway.registry_dir

    resolved_dcc_version = gateway.dcc_version if gateway.dcc_version is not None else version_provider()
    if resolved_dcc_version:
        config.dcc_version = resolved_dcc_version
    if gateway.scene:
        config.scene = gateway.scene

    config.dcc_type = options.dcc_name
    # Adapter identity must be explicit, never inferred from MCP or Core versions.
    config.adapter_version = options.sidecar.adapter_version
    config.bare_tool_names = options.bare_tool_names
    if options.observability.job_retention_hours is not None:
        config.job_retention_hours = options.observability.job_retention_hours
    if options.observability.job_ttl_secs is not None:
        config.job_ttl_secs = options.observability.job_ttl_secs
    if options.observability.job_max_terminal_jobs is not None:
        config.job_max_terminal_jobs = options.observability.job_max_terminal_jobs
    # Only an explicitly supplied DCC PID creates a second lifetime. When the
    # adapter is embedded, the owner sentinel already follows the DCC process;
    # standalone/headless services intentionally remain unbound.
    config.host_pid = options.diagnostics.dcc_pid
    execution = resolve_execution_binding(options.execution.mode)
    instance_metadata = collect_context_metadata_from_env(options.dcc_name)
    # `config.server_version` is the identity an adapter advertises over MCP
    # (`serverInfo.version`) and may be overridden independently of the core
    # runtime. Registry consumers compare `dcc_mcp_server_version` against core
    # release metadata, so it always reports the resolved core runtime version.
    instance_metadata["dcc_mcp_server_version"] = str(package_version)
    # Runtime lifetime and execution/threading are separate contracts. Keep the
    # legacy inference only when an adapter has not declared its runtime shape.
    legacy_instance_type = "standalone" if execution.standalone_main_thread else "gui"
    instance_metadata["dcc_mcp_instance_type"] = options.instance_type or legacy_instance_type
    config.instance_metadata = instance_metadata
    config.standalone_main_thread_execution = execution.standalone_main_thread
    apply_tools_list_stub_policy(config, options.dcc_name)
    return config


__all__ = [
    "CONTEXT_METADATA_ENV",
    "DiagnosticsState",
    "ExecutionBinding",
    "ObservabilityFlags",
    "build_mcp_http_config",
    "collect_context_metadata_from_env",
    "resolve_diagnostics_state",
    "resolve_execution_binding",
    "resolve_observability_flags",
]
