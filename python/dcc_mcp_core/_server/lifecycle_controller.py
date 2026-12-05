"""Lifecycle controller for :class:`DccServerBase`.

Extracted from ``server_base.py`` (PIP-688) to own start/stop, gateway
failover election, gateway metadata management, gateway promotion, and
plugin manifest generation.

Coordinates the existing ``ServerLifecycleController`` (quit hooks) and
``ServerRuntimeController`` (gateway daemon/election).

``DccServerBase`` keeps thin public wrappers that delegate here.
"""

from __future__ import annotations

import atexit
import contextlib
import logging
import os
import socket
from typing import Any
import weakref

from dcc_mcp_core import _buddy
from dcc_mcp_core._server.lifecycle import ServerLifecycleController
from dcc_mcp_core._server.runtime import ServerRuntimeController
from dcc_mcp_core._server.runtime import _is_stop_in_progress
from dcc_mcp_core._server.runtime import _is_stopping
from dcc_mcp_core._server.runtime import _owner_lock
from dcc_mcp_core._server.runtime import _set_stop_in_progress
from dcc_mcp_core._server.runtime import _set_stopping
from dcc_mcp_core.plugin_manifest import build_plugin_manifest

logger = logging.getLogger(__name__)

_PKG_VERSION: str = "0.0.0-dev"
_REMOTE_LISTENER_PROBE_TIMEOUT_SECS = 0.25
_OWNED_DAEMON_START_REASONS = frozenset(
    {
        "spawned",
        "launch_in_progress",
        "version_takeover_spawned",
        "takeover_spawned_by_peer",
    }
)


class LifecycleController:
    """Owns start/stop/gateway lifecycle for one ``DccServerBase`` instance.

    This is the *high-level* lifecycle orchestrator — distinct from
    ``ServerLifecycleController`` which only manages quit hooks.
    """

    def __init__(self, owner: Any) -> None:
        self._owner = owner
        # Ensure the low-level collaborator is wired onto the owner.
        owner_dict = owner.__dict__
        if "_lifecycle" not in owner_dict:
            owner._lifecycle = ServerLifecycleController(owner)
        if "_runtime" not in owner_dict:
            owner._runtime = ServerRuntimeController(owner)

    @staticmethod
    def _stop_from_atexit(ref: weakref.ReferenceType[Any]) -> None:
        server = ref()
        if server is not None:
            server.stop()

    @staticmethod
    def _start_superseded(owner: Any, generation: int) -> bool:
        """Return True if a ``stop()`` ran since this ``start()`` began.

        ``stop()`` bumps ``_start_generation`` and sets ``_stopping``. A
        concurrent late ``start()`` can legitimately clear ``_stopping`` for
        the *next* run, so checking the flag alone is not enough — the
        generation number keeps an in-flight start from committing a handle
        after it was superseded. Must be called while holding ``_owner_lock``.
        """
        return _is_stopping(owner) or int(owner.__dict__.get("_start_generation", 0)) != generation

    def _lifecycle_ctrl(self) -> ServerLifecycleController:
        owner_dict = self._owner.__dict__
        if "_lifecycle" not in owner_dict:
            owner_dict["_lifecycle"] = ServerLifecycleController(self._owner)
        return owner_dict["_lifecycle"]

    def _runtime_ctrl(self) -> ServerRuntimeController:
        owner_dict = self._owner.__dict__
        if "_runtime" not in owner_dict:
            owner_dict["_runtime"] = ServerRuntimeController(self._owner)
        return owner_dict["_runtime"]

    # -- quit hooks (delegate to ServerLifecycleController) -------------------

    def register_quit_hook(self, callback) -> Any:
        return self._lifecycle_ctrl().register_quit_hook(callback)

    def unregister_quit_hook(self, callback) -> bool:
        return self._lifecycle_ctrl().unregister_quit_hook(callback)

    def _run_quit_hooks(self) -> None:
        self._lifecycle_ctrl().run_quit_hooks(dcc_name=self._owner._dcc_name)

    # -- start / stop ---------------------------------------------------------

    def start(self, *, install_atexit_hook: bool = True) -> Any:
        """Start the MCP HTTP server."""
        owner = self._owner
        lock = _owner_lock(owner)
        with lock:
            # A stop() is still unwinding (joining threads, running quit hooks).
            # A late start() must neither clear its fail-closed _stopping flag
            # nor resurrect the server handle during that teardown window.
            if _is_stop_in_progress(owner):
                logger.debug("[%s] start() ignored: stop still in progress", owner._dcc_name)
                return None
            if owner._handle is not None:
                logger.warning(
                    "[%s] Server already running on port %d",
                    owner._dcc_name,
                    owner._handle.port,
                )
                return owner._handle
            _set_stopping(owner, False)
            # Snapshot the generation so a stop() that supersedes this start()
            # can be detected before we commit the server handle.
            start_generation = int(owner.__dict__.get("_start_generation", 0))
        # Handle this call commits (may stay None if another start already
        # committed a handle before we reach the commit block).
        committed_handle = None

        host_error_capture = getattr(owner, "_host_error_capture", None)
        if host_error_capture is not None:
            host_error_capture.install()

        try:
            with lock:
                if self._start_superseded(owner, start_generation):
                    return None
                owner._get_execution().prepare_start()
                self._lifecycle_ctrl().prepare_start(
                    install_atexit_hook=install_atexit_hook,
                    stop_from_atexit=LifecycleController._stop_from_atexit,
                    atexit_register=atexit.register,
                )

                # Initialise in-process metrics just before start.
                owner._init_telemetry()

            runtime = self._runtime_ctrl()
            runtime.ensure_gateway_daemon_if_needed()

            with lock:
                if self._start_superseded(owner, start_generation):
                    return None
                if owner._handle is not None:
                    return owner._handle
                owner._stage_gateway_runtime_metadata()
                committed_handle = owner._server.start()
                owner._handle = committed_handle
        except Exception as exc:
            if host_error_capture is not None:
                # A primary startup exception is already active. Auxiliary
                # observation and cleanup must not replace it, even when a
                # user-defined hook raises a BaseException subclass.
                with contextlib.suppress(BaseException):
                    host_error_capture.report_exception(
                        type(exc),
                        exc,
                        exc.__traceback__,
                        source="dcc_server.start",
                        phase="startup",
                    )
                with contextlib.suppress(BaseException):
                    host_error_capture.close()
            raise
        with lock:
            if self._start_superseded(owner, start_generation):
                # Only tear down the handle this start() committed. A stop()
                # after commit may have cleared it and a later start() may
                # have committed a new one; an unscoped shutdown would close
                # and clear that newer handle (and its owner reference).
                if owner._handle is committed_handle:
                    owner._handle = None
                    with contextlib.suppress(BaseException):
                        committed_handle.shutdown()
                return None
            handle = owner._handle
        server_version = getattr(owner._config, "server_version", _PKG_VERSION)
        logger.info(
            "[%s] MCP server v%s started at %s",
            owner._dcc_name,
            server_version,
            handle.mcp_url(),
        )
        runtime.start_gateway_guardian_if_needed()
        runtime.start_gateway_election_if_needed()

        # A stop() may have superseded this start() after the commit block
        # released the lock. Never publish a lead session for a server that is
        # already being torn down, and never overwrite a newer session ID.
        with lock:
            if self._start_superseded(owner, start_generation) or owner._handle is not handle:
                return None
            self._emit_buddy_session_start(handle)

        return handle

    def _emit_buddy_session_start(self, handle: Any) -> None:
        owner = self._owner
        with contextlib.suppress(Exception):
            dcc_name = str(getattr(owner, "_dcc_name", "dcc") or "dcc")
            dcc_pid = getattr(owner, "_dcc_pid", None) or os.getpid()
            instance_id = getattr(handle, "instance_id", None)
            session_id = f"{dcc_name}-{instance_id}" if instance_id else f"{dcc_name}-{dcc_pid}"
            owner._buddy_session_id = session_id
            target: dict[str, Any] = {"pid": int(dcc_pid), "app": dcc_name}
            hwnd = getattr(owner, "_dcc_window_handle", None)
            if hwnd is not None:
                target["hwnd"] = int(hwnd)
            _buddy.session_start(
                session_id,
                role="lead",
                label=dcc_name,
                dcc_type=dcc_name,
                target=target,
            )

    def _emit_buddy_session_end(self) -> None:
        owner = self._owner
        with contextlib.suppress(BaseException):
            session_id = owner.__dict__.pop("_buddy_session_id", None)
            if session_id:
                _buddy.session_end(str(session_id))

    def stop(self) -> None:
        """Gracefully stop the server, background threads, and quit hooks."""
        owner = self._owner
        lock = _owner_lock(owner)
        with lock:
            if _is_stopping(owner):
                return
            # Mark teardown active and poison the current generation first.
            # A late start() will now refuse to clear _stopping or rebuild the
            # handle, and any in-flight start() will see the bumped generation
            # and bail out before committing a handle.
            _set_stop_in_progress(owner, True)
            owner.__dict__["_start_generation"] = int(owner.__dict__.get("_start_generation", 0)) + 1
            _set_stopping(owner, True)

        # The whole teardown runs under this outer try/finally so the
        # stop-in-progress guard is released even if admission shutdown,
        # signal_shutdown, an election/guardian join, or a quit hook raises.
        # Otherwise start() would be blocked forever after a failed stop.
        try:
            with lock:
                bridge = getattr(owner, "_execution_bridge", None)
                close_admission = getattr(bridge, "close_script_admission", None)
                if callable(close_admission):
                    close_admission()
                # Advance the Rust split-phase lifecycle at the same admission
                # boundary.  This invalidates already-taken continuations before
                # transport teardown or quit hooks can race with durable commits.
                handle = getattr(owner, "_handle", None)
                signal_shutdown = getattr(handle, "signal_shutdown", None)
                if callable(signal_shutdown):
                    signal_shutdown()
                runtime = self._runtime_ctrl()
                watchdog_stop = getattr(runtime, "_guardian_watchdog_stop", None)
                if watchdog_stop is not None:
                    watchdog_stop.set()
                election = getattr(owner, "_gateway_election", None)
                election_stop = getattr(election, "_stop_event", None)
                if election_stop is not None:
                    election_stop.set()

            # Release lock before joining guardian/election threads and shutting
            # down the server handle so concurrent election promotions cannot
            # deadlock.
            try:
                runtime.stop_gateway_guardian()
                runtime.stop_gateway_election()
                if owner._hot_reloader is not None:
                    with contextlib.suppress(Exception):
                        owner._hot_reloader.disable()
                runtime.shutdown_server_handle()
            finally:
                self._emit_buddy_session_end()
                self._run_quit_hooks()
        finally:
            # Even if an auxiliary cleanup raises, the guard must be released
            # or every later start() is blocked forever. Use a nested finally
            # so the release cannot be skipped by whatever happens above.
            try:
                host_error_capture = getattr(owner, "_host_error_capture", None)
                if host_error_capture is not None:
                    # Auxiliary cleanup must never mask the primary teardown
                    # outcome — align with the startup path which suppresses
                    # BaseException (SystemExit/KeyboardInterrupt included).
                    with contextlib.suppress(BaseException):
                        host_error_capture.close()
            finally:
                # Teardown is complete (or failed). Either way the guard must
                # be released so a subsequent start() can run; _stopping + the
                # bumped generation keep fail-closed semantics during teardown.
                _set_stop_in_progress(owner, False)

    # -- gateway runtime metadata ---------------------------------------------

    def _gateway_runtime_metadata(self) -> dict[str, str]:
        owner = self._owner
        guardian_running = getattr(owner, "_gateway_guardian", None) is not None
        runtime_mode = str(getattr(owner, "_gateway_runtime_mode", "unknown") or "unknown")
        gateway_recovery_driver = "none"
        if guardian_running:
            gateway_recovery_driver = "daemon_guardian"
        elif runtime_mode == "embedded-fallback":
            gateway_recovery_driver = "embedded_election"

        daemon_status = dict(getattr(owner, "_gateway_daemon_status", {}) or {})
        metadata = {
            "gateway_runtime_mode": runtime_mode,
            "gateway_guardian_enabled": str(bool(guardian_running)).lower(),
            "gateway_recovery_driver": gateway_recovery_driver,
            "registration_refresh_mode": "file_registry_heartbeat",
        }

        # Surface daemon failure reason in embedded-fallback mode so the
        # registry makes the degraded state visible to operators.
        if runtime_mode == "embedded-fallback":
            metadata["gateway_daemon_status"] = daemon_status.get("reason", "unknown")
            if daemon_status.get("error"):
                metadata["gateway_daemon_error"] = str(daemon_status["error"])

        return metadata

    def _stage_gateway_runtime_metadata(self) -> None:
        owner = self._owner
        metadata = getattr(owner._config, "instance_metadata", None)
        if isinstance(metadata, dict):
            updated = dict(metadata)
            updated.update(self._gateway_runtime_metadata())
            try:
                owner._config.instance_metadata = updated
            except Exception as exc:
                logger.debug("[%s] config.instance_metadata update failed: %s", owner._dcc_name, exc)
                metadata.update(updated)

    def _publish_gateway_runtime_metadata(self) -> None:
        owner = self._owner
        self._stage_gateway_runtime_metadata()
        handle = owner._handle
        if handle is None:
            return
        update = getattr(handle, "update_gateway_metadata", None)
        if update is None:
            return
        try:
            update(self._gateway_runtime_metadata())
        except Exception as exc:
            logger.debug("[%s] handle.update_gateway_metadata failed: %s", owner._dcc_name, exc)

    # -- gateway promotion ----------------------------------------------------

    def _upgrade_to_gateway(self) -> bool:
        """Promote this instance to the active gateway by re-running bind."""
        owner = self._owner
        with _owner_lock(owner):
            if _is_stopping(owner):
                return False
            if owner.is_gateway:
                return True

            gateway_port = getattr(owner._config, "gateway_port", 0)
            if not gateway_port or gateway_port <= 0:
                logger.debug(
                    "[%s] Cannot promote to gateway: gateway_port is not configured",
                    owner._dcc_name,
                )
                return False

            old_handle = owner._handle
            if old_handle is not None:
                with contextlib.suppress(Exception):
                    old_handle.shutdown()
                owner._handle = None

            try:
                owner._handle = owner._server.start()
            except Exception as exc:
                logger.error("[%s] Gateway promotion restart failed: %s", owner._dcc_name, exc)
                owner._handle = None
                return False

            promoted = bool(getattr(owner._handle, "is_gateway", False))
            if promoted:
                logger.info("[%s] Gateway promotion succeeded (re-bound on %d)", owner._dcc_name, gateway_port)
            else:
                logger.info(
                    "[%s] Gateway promotion attempted but another instance won the bind; running as plain instance",
                    owner._dcc_name,
                )
            return promoted

    # -- gateway metadata update ----------------------------------------------

    def update_gateway_metadata(
        self,
        scene: str | None = None,
        version: str | None = None,
        documents: list[str] | None = None,
        display_name: str | None = None,
    ) -> bool:
        """Update instance metadata in the gateway registry."""
        owner = self._owner
        if not owner.is_running:
            logger.warning("[%s] Cannot update metadata: server is not running", owner._dcc_name)
            return False

        gateway_port = getattr(owner._config, "gateway_port", 0)
        if gateway_port <= 0:
            logger.debug("[%s] Gateway not configured; metadata update skipped", owner._dcc_name)
            return False

        try:
            if scene is not None:
                owner._config.scene = scene
            if version is not None:
                owner._config.dcc_version = version
            if owner._handle is not None:
                try:
                    owner._handle.update_scene(scene, version, documents, display_name)
                except Exception as exc_inner:
                    logger.debug("[%s] handle.update_scene failed: %s", owner._dcc_name, exc_inner)
            return True
        except Exception as exc:
            logger.error("[%s] Failed to update gateway metadata: %s", owner._dcc_name, exc)
            return False

    # -- gateway election status ----------------------------------------------

    def get_gateway_election_status(self) -> dict:
        """Return gateway election thread status."""
        owner = self._owner
        gateway_port = int(getattr(owner._config, "gateway_port", 0) or 0)
        is_gateway = bool(getattr(owner, "is_gateway", False))
        gateway_metadata = self._gateway_runtime_metadata()
        if owner._gateway_election is None:
            return {
                "enabled": bool(owner._enable_gateway_failover),
                "running": False,
                "consecutive_failures": 0,
                "gateway_host": None,
                "gateway_port": gateway_port,
                "is_gateway": is_gateway,
                "gateway_runtime_mode": getattr(owner, "_gateway_runtime_mode", "unknown"),
                "gateway_recovery_driver": gateway_metadata["gateway_recovery_driver"],
                "registration_refresh_mode": gateway_metadata["registration_refresh_mode"],
                "gateway_daemon_status": dict(getattr(owner, "_gateway_daemon_status", {}) or {}),
                "remote_listener": self._remote_listener_policy_status(),
            }
        status = owner._gateway_election.get_status()
        status["enabled"] = bool(owner._enable_gateway_failover)
        status.setdefault("gateway_port", gateway_port)
        status["is_gateway"] = is_gateway
        status["gateway_runtime_mode"] = getattr(owner, "_gateway_runtime_mode", "unknown")
        status["gateway_recovery_driver"] = gateway_metadata["gateway_recovery_driver"]
        status["registration_refresh_mode"] = gateway_metadata["registration_refresh_mode"]
        status["gateway_daemon_status"] = dict(getattr(owner, "_gateway_daemon_status", {}) or {})
        status["remote_listener"] = self._remote_listener_policy_status()
        return status

    def _remote_listener_policy_status(self) -> dict[str, Any]:
        """Report resolved policy and a best-effort observed listener state."""
        owner = self._owner
        config = owner._config
        host = getattr(config, "gateway_remote_host", None)
        port = getattr(config, "gateway_remote_port", None)
        status = {
            "configured_host": host,
            "configured_port": port,
            "configured_enabled": port > 0 if port is not None else None,
            "scope": "adapter_started_gateways",
            "effective_state": "unverified",
        }
        if port is None:
            return status
        if port <= 0:
            status["effective_state"] = "disabled"
            return status

        # A non-winning adapter cannot prove the state of a shared gateway.
        # For daemon-backed mode, only a daemon this startup spawned or took
        # over was configured with this adapter's policy; reusing a healthy
        # shared daemon proves no such ownership.
        runtime_mode = str(getattr(owner, "_gateway_runtime_mode", "") or "")
        owns_gateway = bool(getattr(owner, "is_gateway", False))
        if runtime_mode == "daemon-backed":
            daemon_status = getattr(owner, "_gateway_daemon_status", {}) or {}
            owns_gateway = str(daemon_status.get("reason", "") or "") in _OWNED_DAEMON_START_REASONS
        if not owns_gateway:
            return status

        probe_host = host or "127.0.0.1"
        if probe_host in {"0.0.0.0", "::", ""}:
            probe_host = "127.0.0.1"
        try:
            with socket.create_connection(
                (probe_host, int(port)),
                timeout=_REMOTE_LISTENER_PROBE_TIMEOUT_SECS,
            ):
                pass
        except (OSError, ValueError):
            status["effective_state"] = "unavailable"
        else:
            status["effective_state"] = "listening"
        return status

    # -- plugin manifest ------------------------------------------------------

    def plugin_manifest(
        self,
        *,
        version: str | None = None,
        extra_mcp_servers: list[dict] | None = None,
    ) -> dict:
        """Generate a Claude Code plugin manifest for this server."""
        owner = self._owner
        if not owner.is_running:
            raise RuntimeError(
                f"{owner._dcc_name}: Cannot generate plugin manifest — server is not running. "
                "Call server.start() first."
            )

        global _PKG_VERSION
        return build_plugin_manifest(
            dcc_name=owner._dcc_name,
            mcp_url=owner.mcp_url,
            skill_paths=owner.collect_skill_search_paths(),
            version=version or _PKG_VERSION,
            extra_mcp_servers=extra_mcp_servers,
        )
