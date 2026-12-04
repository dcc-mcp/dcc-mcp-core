"""Runtime collaborator for :class:`dcc_mcp_core.server_base.DccServerBase`."""

from __future__ import annotations

import contextlib
import logging
import os
import threading
import time
from typing import Any

from dcc_mcp_core._server.gateway_guardian import GatewayDaemonGuardian
from dcc_mcp_core._server.gateway_guardian import ensure_gateway_daemon
from dcc_mcp_core.constants import ENV_GUARDIAN_WATCHDOG_INTERVAL
from dcc_mcp_core.constants import ENV_STRICT_GATEWAY
from dcc_mcp_core.gateway_election import DccGatewayElection

logger = logging.getLogger(__name__)

_RETRY_COUNT = 2
_RETRY_INTERVAL_SECS = 2.0

_WATCHDOG_INTERVAL_ENV = ENV_GUARDIAN_WATCHDOG_INTERVAL
_LIFECYCLE_LOCK_INIT = threading.Lock()


def _owner_lock(owner: Any) -> threading.RLock:
    """Return the per-owner lifecycle RLock stored directly in ``owner.__dict__``."""
    try:
        owner_dict = owner.__dict__
    except AttributeError:
        with _LIFECYCLE_LOCK_INIT:
            lock = getattr(owner, "_lifecycle_lock", None)
            if lock is None:
                lock = threading.RLock()
                with contextlib.suppress(Exception):
                    owner._lifecycle_lock = lock
            return lock
    lock = owner_dict.get("_lifecycle_lock")
    if lock is not None:
        return lock
    with _LIFECYCLE_LOCK_INIT:
        lock = owner_dict.get("_lifecycle_lock")
        if lock is None:
            lock = threading.RLock()
            owner_dict["_lifecycle_lock"] = lock
        return lock


def _is_stopping(owner: Any) -> bool:
    """Read ``_stopping`` from ``owner.__dict__`` safely (works with MagicMock)."""
    try:
        owner_dict = owner.__dict__
    except AttributeError:
        return bool(getattr(owner, "_stopping", False))
    return bool(owner_dict.get("_stopping", False))


def _set_stopping(owner: Any, value: bool) -> None:
    """Write ``_stopping`` to ``owner.__dict__`` safely."""
    try:
        owner.__dict__["_stopping"] = bool(value)
    except AttributeError:
        with contextlib.suppress(Exception):
            owner._stopping = bool(value)


def _is_stop_in_progress(owner: Any) -> bool:
    """Read the ``_stop_in_progress`` teardown guard from ``owner.__dict__``."""
    try:
        return bool(owner.__dict__.get("_stop_in_progress", False))
    except AttributeError:
        return bool(getattr(owner, "_stop_in_progress", False))


def _set_stop_in_progress(owner: Any, value: bool) -> None:
    """Write the ``_stop_in_progress`` teardown guard to ``owner.__dict__``."""
    try:
        owner.__dict__["_stop_in_progress"] = bool(value)
    except AttributeError:
        with contextlib.suppress(Exception):
            owner._stop_in_progress = bool(value)


def _resolve_watchdog_interval() -> float:
    """Resolve watchdog interval from env var, floor 0.1 s."""
    try:
        raw = os.environ.get(_WATCHDOG_INTERVAL_ENV, "")
        if raw:
            return max(float(raw), 0.1)
    except ValueError:
        pass
    return 15.0  # align with gateway sentinel cleanup interval


class ServerRuntimeController:
    """Owns start/stop helpers that are not part of the public interface."""

    _WATCHDOG_INTERVAL_SECS: float = _resolve_watchdog_interval()

    def __init__(self, owner: Any) -> None:
        self._owner = owner
        self._guardian_watchdog_stop = threading.Event()
        self._guardian_watchdog_thread: threading.Thread | None = None

    def ensure_gateway_daemon_if_needed(self) -> bool:
        """Ensure a machine-wide gateway daemon is healthy on ``gateway_port``.

        Returns:
            ``True`` if the daemon is healthy (either pre-existing or freshly
            spawned).  ``False`` when the adapter falls back to
            ``embedded-fallback`` mode.

        Raises:
            RuntimeError: When ``DCC_MCP_STRICT_GATEWAY=1`` (or
                ``_strict_gateway`` is set on the owner) and every
                ``ensure_gateway_daemon()`` attempt (initial + 2 retries) fails.

        """
        owner = self._owner
        gateway_port = int(getattr(owner._config, "gateway_port", 0) or 0)
        if gateway_port <= 0:
            owner._gateway_runtime_mode = "not_configured"
            return False
        if not bool(getattr(owner, "_enable_gateway_failover", False)):
            owner._gateway_runtime_mode = "failover_disabled_by_adapter"
            return False

        dcc_name = str(getattr(owner, "_dcc_name", "dcc"))
        registry_dir = getattr(owner._config, "registry_dir", None)

        # Attempt 1: initial try
        result = ensure_gateway_daemon(
            gateway_host="127.0.0.1",
            gateway_port=gateway_port,
            registry_dir=registry_dir,
            dcc_type=dcc_name,
            gateway_remote_host=getattr(owner._config, "gateway_remote_host", "127.0.0.1"),
            gateway_remote_port=getattr(owner._config, "gateway_remote_port", 0),
        )
        owner._gateway_daemon_status = dict(result)
        if result.get("ok"):
            owner._gateway_runtime_mode = "daemon-backed"
            return True

        last_result = result

        # Attempts 2..(_RETRY_COUNT+1): retry with backoff
        for attempt in range(1, _RETRY_COUNT + 1):
            if _is_stopping(owner):
                return False
            logger.warning(
                "[%s] Gateway daemon ensure failed (%s), retry %d/%d in %ss",
                dcc_name,
                last_result.get("reason", "unknown"),
                attempt,
                _RETRY_COUNT,
                _RETRY_INTERVAL_SECS,
            )
            time.sleep(_RETRY_INTERVAL_SECS)
            if _is_stopping(owner):
                return False
            retry_result = ensure_gateway_daemon(
                gateway_host="127.0.0.1",
                gateway_port=gateway_port,
                registry_dir=registry_dir,
                dcc_type=dcc_name,
                gateway_remote_host=getattr(owner._config, "gateway_remote_host", "127.0.0.1"),
                gateway_remote_port=getattr(owner._config, "gateway_remote_port", 0),
            )
            owner._gateway_daemon_status = dict(retry_result)
            if retry_result.get("ok"):
                owner._gateway_runtime_mode = "daemon-backed"
                logger.info(
                    "[%s] Gateway daemon recovered on retry %d/%d",
                    dcc_name,
                    attempt,
                    _RETRY_COUNT,
                )
                return True
            last_result = retry_result

        # All attempts exhausted — decide: strict vs fallback
        strict = bool(getattr(owner, "_strict_gateway", False)) or (
            os.environ.get(ENV_STRICT_GATEWAY, "").strip().lower() in {"1", "true", "yes", "on"}
        )
        if strict:
            raise RuntimeError(
                f"[{dcc_name}] Gateway daemon ensure failed after "
                f"1 + {_RETRY_COUNT} attempts "
                f"(reason: {last_result.get('reason', 'unknown')}). "
                f"Strict gateway mode is enabled (DCC_MCP_STRICT_GATEWAY=1); "
                f"refusing to fall back to embedded election."
            )

        # Fallback to embedded election with enriched metadata
        owner._gateway_runtime_mode = "embedded-fallback"
        owner._gateway_daemon_status = dict(last_result)
        logger.warning(
            "[%s] Gateway daemon ensure failed after 1 + %d attempts "
            "(reason: %s, error: %s). Falling back to embedded election "
            "(gateway_runtime_mode=embedded-fallback).",
            dcc_name,
            _RETRY_COUNT,
            last_result.get("reason", "unknown"),
            last_result.get("error", "(none)"),
        )
        return False

    def start_gateway_guardian_if_needed(self) -> None:
        owner = self._owner
        with _owner_lock(owner):
            if _is_stopping(owner):
                return
            gateway_port = int(getattr(owner._config, "gateway_port", 0) or 0)
            if gateway_port <= 0:
                return
            if not bool(getattr(owner, "_enable_gateway_failover", False)):
                return
            if getattr(owner, "_gateway_runtime_mode", "") != "daemon-backed":
                return

            existing = getattr(owner, "_gateway_guardian", None)
            if existing is not None:
                if existing.status().get("guardian_running", False):
                    return  # Already healthy
                logger.warning(
                    "[%s] Gateway guardian thread is dead, replacing...",
                    owner._dcc_name,
                )
                owner._gateway_guardian = None

            def _record_status(status: dict[str, Any]) -> None:
                owner._gateway_daemon_status = dict(status)

            guardian = GatewayDaemonGuardian(
                gateway_host="127.0.0.1",
                gateway_port=gateway_port,
                registry_dir=getattr(owner._config, "registry_dir", None),
                dcc_type=str(getattr(owner, "_dcc_name", "dcc")),
                gateway_remote_host=getattr(owner._config, "gateway_remote_host", "127.0.0.1"),
                gateway_remote_port=getattr(owner._config, "gateway_remote_port", 0),
                status_callback=_record_status,
            )
            if guardian.start():
                owner._gateway_guardian = guardian
                owner._gateway_daemon_status = guardian.status()
                owner._publish_gateway_runtime_metadata()
                logger.info("[%s] Gateway daemon guardian enabled", owner._dcc_name)
                self._start_guardian_watchdog()

    def start_gateway_election_if_needed(self) -> None:
        owner = self._owner
        with _owner_lock(owner):
            if _is_stopping(owner):
                return
            gateway_port = getattr(owner._config, "gateway_port", 0)
            if not (owner._enable_gateway_failover and gateway_port and gateway_port > 0):
                return
            if getattr(owner, "_gateway_runtime_mode", "") == "daemon-backed":
                return
            if owner._gateway_election is not None:
                return
            election = None
            try:
                election = DccGatewayElection(
                    dcc_name=owner._dcc_name,
                    server=owner,
                    gateway_port=gateway_port,
                )
                election.start()
                owner._gateway_election = election
                logger.info("[%s] Gateway failover election enabled", owner._dcc_name)
            except Exception as exc:
                owner._gateway_election = None
                logger.warning("[%s] Failed to start gateway election: %s", owner._dcc_name, exc)

    def stop_gateway_election(self) -> None:
        owner = self._owner
        if owner._gateway_election is None:
            return
        try:
            owner._gateway_election.stop()
        except Exception as exc:
            logger.warning("[%s] Error stopping gateway election: %s", owner._dcc_name, exc)
        finally:
            owner._gateway_election = None

    def stop_gateway_guardian(self) -> None:
        self._stop_guardian_watchdog()
        owner = self._owner
        guardian = getattr(owner, "_gateway_guardian", None)
        if guardian is None:
            return
        try:
            guardian.stop()
        except Exception as exc:
            logger.warning("[%s] Error stopping gateway guardian: %s", owner._dcc_name, exc)
        finally:
            owner._gateway_guardian = None
            owner._publish_gateway_runtime_metadata()

    def _guardian_watchdog_loop(self) -> None:
        """Periodically check guardian liveness and restart if crashed.

        When a dead guardian is detected the watchdog restarts it and then
        immediately probes once more to confirm recovery instead of waiting
        for the next full interval cycle.
        """
        while not self._guardian_watchdog_stop.wait(self._WATCHDOG_INTERVAL_SECS):
            try:
                owner = self._owner
                if _is_stopping(owner):
                    break
                with _owner_lock(owner):
                    if _is_stopping(owner):
                        break
                    guardian = getattr(owner, "_gateway_guardian", None)
                    if guardian is None:
                        continue
                    status = guardian.status()
                    if not status.get("guardian_running", False):
                        logger.warning(
                            "[%s] Guardian watchdog detected dead guardian, restarting...",
                            owner._dcc_name,
                        )
                        self.start_gateway_guardian_if_needed()
                        # Immediate retry: probe the new guardian once to confirm
                        # it is alive instead of waiting for the next cycle.
                        new_guardian = getattr(owner, "_gateway_guardian", None)
                    else:
                        new_guardian = None
                if new_guardian is not None and not _is_stopping(owner):
                    new_guardian.probe_once()
            except Exception:
                logger.exception("[%s] Guardian watchdog check failed", owner._dcc_name)

    def _start_guardian_watchdog(self) -> None:
        if self._guardian_watchdog_thread is not None and self._guardian_watchdog_thread.is_alive():
            return
        self._guardian_watchdog_stop.clear()
        self._guardian_watchdog_thread = threading.Thread(
            target=self._guardian_watchdog_loop,
            name=f"dcc-mcp-guardian-watchdog-{self._owner._dcc_name}",
            daemon=True,
        )
        self._guardian_watchdog_thread.start()

    def _stop_guardian_watchdog(self) -> None:
        self._guardian_watchdog_stop.set()
        thread = self._guardian_watchdog_thread
        if thread is not None:
            thread.join(timeout=1.0)
            if not thread.is_alive():
                self._guardian_watchdog_thread = None

    def shutdown_server_handle(self) -> None:
        owner = self._owner
        if owner._handle is None:
            return
        try:
            owner._handle.shutdown()
        except Exception as exc:
            logger.warning("[%s] Error stopping server: %s", owner._dcc_name, exc)
        finally:
            owner._handle = None
        logger.info("[%s] MCP server stopped", owner._dcc_name)
