"""Sidecar-backed skill server facade for py37-lite ``DccServerBase``."""

from __future__ import annotations

from contextlib import suppress
import logging
import os
from pathlib import Path
import subprocess
import threading
from typing import Any
from typing import Callable

from dcc_mcp_core._install_lifecycle_sidecar import build_sidecar_command
from dcc_mcp_core._install_lifecycle_sidecar import launch_sidecar
from dcc_mcp_core._runtime.mcp_http_config import McpHttpConfig
from dcc_mcp_core._runtime.pure_skill_catalog import PurePythonSkillCatalog
from dcc_mcp_core._runtime.skill_paths import get_app_skill_paths_from_env
from dcc_mcp_core._runtime.skill_paths import get_local_skills_dir
from dcc_mcp_core._runtime.skill_paths import get_marketplace_skill_paths
from dcc_mcp_core._runtime.skill_paths import get_skill_paths_from_env
from dcc_mcp_core._runtime.skill_paths import skill_env_slug
from dcc_mcp_core._runtime.tool_registry_py import PurePythonToolRegistry
from dcc_mcp_core.constants import ENV_DISABLE_ACCUMULATED_SKILLS
from dcc_mcp_core.constants import ENV_DISABLE_DEFAULT_SKILL_PATHS
from dcc_mcp_core.constants import ENV_GATEWAY_REMOTE_HOST
from dcc_mcp_core.constants import ENV_GATEWAY_REMOTE_PORT
from dcc_mcp_core.constants import ENV_JOB_RETENTION_HOURS
from dcc_mcp_core.constants import ENV_JOB_STORAGE_PATH
from dcc_mcp_core.constants import ENV_SKILL_PATHS
from dcc_mcp_core.constants import ENV_TEAM_DCC_SKILL_PATHS_TEMPLATE
from dcc_mcp_core.constants import ENV_TEAM_SKILL_PATHS
from dcc_mcp_core.constants import ENV_USER_DCC_SKILL_PATHS_TEMPLATE
from dcc_mcp_core.constants import ENV_USER_SKILL_PATHS
from dcc_mcp_core.env import env_flag

logger = logging.getLogger(__name__)
_DEFAULT_SHUTDOWN_TIMEOUT_SECS = 5.0


class SidecarServerHandle:
    """Handle returned by :meth:`SidecarBackedSkillServer.start`."""

    def __init__(self, *, port: int, mcp_url: str, shutdown: Callable[[], None]) -> None:
        self._port = int(port)
        self._mcp_url = str(mcp_url)
        self._shutdown = shutdown
        self.is_gateway = False

    @property
    def port(self) -> int:
        return self._port

    def mcp_url(self) -> str:
        return self._mcp_url

    def shutdown(self) -> None:
        self._shutdown()

    def update_gateway_metadata(self, **metadata: Any) -> bool:
        logger.debug("sidecar handle ignores update_gateway_metadata: %s", metadata)
        return False


class SidecarBackedSkillServer:
    """Launch ``dcc-mcp-server sidecar`` instead of embedding ``McpHttpServer``."""

    backend = "sidecar"

    def __init__(
        self,
        dcc_name: str,
        config: McpHttpConfig | None,
        *,
        host_rpc: str,
        watch_pid: int | None = None,
        adapter_version: str | None = None,
        display_name: str | None = None,
        wait_ready_timeout_secs: float = 15.0,
        server_bin: str | None = None,
        extra_args: tuple | None = None,
        gateway_managed_by_adapter: bool = False,
    ) -> None:
        self._dcc_name = str(dcc_name or "dcc")
        self._config = config
        self._host_rpc = str(host_rpc or "").strip()
        self._watch_pid = watch_pid
        self._adapter_version = adapter_version
        self._display_name = display_name or self._dcc_name
        self._wait_ready_timeout_secs = float(wait_ready_timeout_secs)
        self._server_bin = str(server_bin).strip() if server_bin else None
        self._extra_args = tuple(str(arg) for arg in (extra_args or ()))
        self._gateway_managed_by_adapter = gateway_managed_by_adapter
        self._accumulated = True
        self._registry = PurePythonToolRegistry()
        self._catalog = PurePythonSkillCatalog(self._dcc_name)
        self._pending_skill_paths: list[str] = []
        self._lock = threading.RLock()
        self._handle: SidecarServerHandle | None = None
        self._launch_result: dict[str, Any] = {}

    @property
    def registry(self) -> PurePythonToolRegistry:
        return self._registry

    def discover(self, extra_paths: list[str] | None = None, *, accumulated: bool | None = None) -> int:
        paths = [str(path).strip() for path in (extra_paths or []) if str(path).strip()]
        self._pending_skill_paths = list(dict.fromkeys(paths))
        if accumulated is not None:
            self._accumulated = bool(accumulated)
        discovered = self._catalog.discover(self._skill_search_paths())
        logger.info(
            "[%s] lite metadata catalog discovered %d skill(s) from %d path(s)",
            self._dcc_name,
            discovered,
            len(self._pending_skill_paths),
        )
        return discovered

    def _skill_search_paths(self) -> list[tuple[str, str]]:
        paths = [(path, "repo") for path in self._pending_skill_paths]
        paths.extend((path, "repo") for path in get_app_skill_paths_from_env(self._dcc_name))
        paths.extend((path, "repo") for path in get_skill_paths_from_env())
        if self._accumulated and not env_flag(ENV_DISABLE_ACCUMULATED_SKILLS):
            paths.extend(_accumulated_skill_paths(self._dcc_name))
        if not env_flag(ENV_DISABLE_DEFAULT_SKILL_PATHS):
            local = Path(get_local_skills_dir(self._dcc_name))
            with suppress(OSError):
                local.mkdir(parents=True, exist_ok=True)
            paths.append((str(local), "repo"))
            paths.extend((path, "repo") for path in get_marketplace_skill_paths(self._dcc_name))
        return list(dict.fromkeys((path, scope) for path, scope in paths if str(path).strip()))

    def _launch_environment(self) -> dict[str, str]:
        """Build sidecar-only overrides without mutating the DCC process."""
        overrides: dict[str, str] = {}
        # Preserve the resolved adapter policy across the Python/Rust process
        # boundary. Never fall back to a conflicting inherited LAN setting.
        remote_host = getattr(self._config, "gateway_remote_host", None)
        remote_port = getattr(self._config, "gateway_remote_port", None)
        if remote_host is not None:
            overrides[ENV_GATEWAY_REMOTE_HOST] = str(remote_host)
        if remote_port is not None:
            overrides[ENV_GATEWAY_REMOTE_PORT] = str(remote_port)
        paths = list(self._pending_skill_paths)
        existing = os.environ.get(ENV_SKILL_PATHS, "")
        if existing:
            paths.extend(part.strip() for part in existing.split(os.pathsep) if part.strip())
        if paths:
            overrides[ENV_SKILL_PATHS] = os.pathsep.join(dict.fromkeys(paths))
        if not self._accumulated:
            overrides[ENV_DISABLE_ACCUMULATED_SKILLS] = "1"
        storage_path = getattr(self._config, "job_storage_path", None)
        if storage_path:
            overrides[ENV_JOB_STORAGE_PATH] = str(storage_path)
        retention_hours = getattr(self._config, "job_retention_hours", None)
        if retention_hours is not None:
            overrides[ENV_JOB_RETENTION_HOURS] = str(int(retention_hours))
        return overrides

    def start(self) -> SidecarServerHandle:
        with self._lock:
            if self._handle is not None:
                return self._handle
            if not self._host_rpc:
                raise RuntimeError(
                    "host_rpc is required for py37-lite sidecar mode; "
                    "set DccServerOptions.sidecar.host_rpc or DCC_MCP_HOST_RPC"
                )

            configured_gateway_port = getattr(self._config, "gateway_port", None)
            gateway_port = int(configured_gateway_port) if configured_gateway_port is not None else None
            registry_dir = getattr(self._config, "registry_dir", None)
            launch_env = self._launch_environment()
            command = build_sidecar_command(
                dcc_type=self._dcc_name,
                host_rpc=self._host_rpc,
                watch_pid=self._watch_pid,
                registry_dir=registry_dir,
                display_name=self._display_name,
                adapter_version=self._adapter_version,
                gateway_port=gateway_port,
                gateway_remote_host=getattr(self._config, "gateway_remote_host", None),
                gateway_remote_port=getattr(self._config, "gateway_remote_port", None),
                # DccServerBase owns daemon ensure/guardian. The sidecar keeps
                # its embedded election so a failed daemon can still recover.
                no_ensure_gateway=self._gateway_managed_by_adapter,
                legacy_gateway_election=self._gateway_managed_by_adapter,
                require_dispatch_capable=True,
                env=launch_env or None,
            )
            if not command.get("success"):
                raise RuntimeError(command.get("message") or "failed to build sidecar launch command")

            launch = launch_sidecar(
                dcc_type=self._dcc_name,
                host_rpc=self._host_rpc,
                watch_pid=self._watch_pid,
                registry_dir=registry_dir,
                display_name=self._display_name,
                adapter_version=self._adapter_version,
                gateway_port=gateway_port,
                gateway_remote_host=getattr(self._config, "gateway_remote_host", None),
                gateway_remote_port=getattr(self._config, "gateway_remote_port", None),
                # DccServerBase owns daemon ensure/guardian. The sidecar keeps
                # its embedded election so a failed daemon can still recover.
                no_ensure_gateway=self._gateway_managed_by_adapter,
                legacy_gateway_election=self._gateway_managed_by_adapter,
                wait_ready_timeout_secs=self._wait_ready_timeout_secs,
                require_dispatch_capable=True,
                server_bin=self._server_bin,
                extra_args=self._extra_args or None,
                env=launch_env or None,
                return_process=True,
            )
            self._launch_result = dict(launch)
            proc = launch.get("process")
            if not launch.get("success"):
                _terminate_sidecar_process(
                    proc,
                    timeout=_DEFAULT_SHUTDOWN_TIMEOUT_SECS,
                    dcc_name=self._dcc_name,
                )
                raise RuntimeError(launch.get("message") or "sidecar launch failed")

            mcp_url = _resolve_mcp_url(launch)
            port = _port_from_url(mcp_url)
            closed = False
            handle: SidecarServerHandle

            def _shutdown() -> None:
                nonlocal closed
                with self._lock:
                    if closed:
                        return
                    closed = True
                    if self._handle is handle:
                        self._handle = None
                _terminate_sidecar_process(
                    proc,
                    timeout=_DEFAULT_SHUTDOWN_TIMEOUT_SECS,
                    dcc_name=self._dcc_name,
                )

            handle = SidecarServerHandle(port=port, mcp_url=mcp_url, shutdown=_shutdown)
            self._handle = handle
            return handle

    # Metadata discovery is local; activation remains unsupported because the
    # Rust sidecar intentionally exposes dispatch-only tools/call.

    def list_skills(self) -> list[Any]:
        return self._catalog.list_skills()

    def search_skills(self, **kwargs: Any) -> list[Any]:
        return self._catalog.search_skills(**kwargs)

    def load_skill(self, name: str) -> None:
        raise RuntimeError(_activation_error(name))

    def get_skill(self, name: str) -> Any:
        return self._catalog.get_skill(name)

    def load_skill_object(self, skill: Any) -> None:
        raise RuntimeError(_activation_error(getattr(skill, "name", "<object>")))

    def unload_skill(self, name: str) -> None:
        raise RuntimeError(_activation_error(name))

    def is_loaded(self, name: str) -> bool:
        return False

    def get_skill_info(self, name: str) -> Any:
        return self._catalog.get_skill(name)

    def set_in_process_executor(self, executor: Any) -> None:
        logger.debug("[%s] set_in_process_executor stored for host-rpc dispatch", self._dcc_name)

    def attach_dispatcher(self, dispatcher: Any) -> None:
        logger.debug("[%s] attach_dispatcher ignored in sidecar mode", self._dcc_name)

    def resources(self) -> Any:
        return None

    def set_readiness_probe(self, probe: Any) -> bool:
        return False


def _terminate_sidecar_process(proc: Any, *, timeout: float, dcc_name: str) -> None:
    if proc is None:
        return
    try:
        poll = getattr(proc, "poll", None)
        if callable(poll):
            rc = poll()
            if isinstance(rc, int):
                wait = getattr(proc, "wait", None)
                if callable(wait):
                    wait(timeout=0)
                return
        proc.terminate()
        wait = getattr(proc, "wait", None)
        if callable(wait):
            try:
                wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                kill = getattr(proc, "kill", None)
                if callable(kill):
                    kill()
                    wait(timeout=timeout)
    except Exception as exc:
        logger.debug("[%s] sidecar terminate failed: %s", dcc_name, exc)


def _resolve_mcp_url(launch: dict[str, Any]) -> str:
    readiness = launch.get("readiness") or {}
    for key in ("mcp_url", "discovery_mcp_url", "endpoint"):
        value = readiness.get(key) or launch.get(key)
        if isinstance(value, str) and value.strip():
            return value.strip()
    metadata = readiness.get("metadata") or launch.get("metadata") or {}
    if isinstance(metadata, dict):
        value = metadata.get("mcp_url")
        if isinstance(value, str) and value.strip():
            return value.strip()
    return "http://127.0.0.1:0/mcp"


def _accumulated_skill_paths(dcc_name: str) -> list[tuple[str, str]]:
    app = skill_env_slug(dcc_name or "dcc")
    names = (
        (ENV_USER_DCC_SKILL_PATHS_TEMPLATE.format(app), "user"),
        (ENV_USER_SKILL_PATHS, "user"),
        (ENV_TEAM_DCC_SKILL_PATHS_TEMPLATE.format(app), "team"),
        (ENV_TEAM_SKILL_PATHS, "team"),
    )
    paths: list[tuple[str, str]] = []
    for name, scope in names:
        paths.extend((part.strip(), scope) for part in os.environ.get(name, "").split(os.pathsep) if part.strip())
    return paths


def _activation_error(name: Any) -> str:
    return (
        f"py37-lite discovered skill metadata for {str(name)!r}, but skill activation is unavailable: "
        "dcc-mcp-server sidecar is dispatch-only; install a native Python 3.7 wheel "
        "for load_skill and declarative skill execution"
    )


def _port_from_url(url: str) -> int:
    try:
        from urllib.parse import urlsplit

        split = urlsplit(url)
        if split.port is not None:
            return int(split.port)
    except Exception:
        pass
    return 0
