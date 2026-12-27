"""Import-light sidecar dispatch readiness helpers."""

# ruff: noqa: UP006, UP045

from __future__ import annotations

import http.client
import re
import time
from typing import Any
from typing import Dict
from typing import Iterable
from typing import List
from typing import Optional
import urllib.error
import urllib.request
import uuid

ROLE_PER_DCC_SIDECAR = "per-dcc-sidecar"
DISPATCH_STATUS_BOOTING = "booting"
DISPATCH_STATUS_UNAVAILABLE = "unavailable"
DISPATCH_STATUS_AMBIGUOUS = "ambiguous"
RETRYABLE_HOST_RPC_SCHEMES = {"commandport", "qtserver", "ws", "wss"}
RETRYABLE_FAILURE_STAGES = {"host-rpc-connect"}


def sidecar_readiness_status(
    registry_dir: Optional[Any] = None,
    *,
    dcc_type: Optional[str] = None,
    instance_id: Optional[str] = None,
    host_rpc: Optional[str] = None,
    include_dead: bool = True,
    probe_tool: Optional[str] = None,
    probe_arguments: Optional[Dict[str, Any]] = None,
    probe_timeout_secs: float = 3.0,
) -> Dict[str, Any]:
    """Return a one-shot, import-light sidecar dispatch-readiness verdict."""
    state = _query_runtime_state(
        registry_dir,
        dcc_type=dcc_type,
        role=ROLE_PER_DCC_SIDECAR,
        include_dead=include_dead,
    )
    entries = _filter_sidecar_readiness_entries(
        state.get("entries", []),
        instance_id=instance_id,
        host_rpc=host_rpc,
    )
    selector = {
        "dcc_type": dcc_type,
        "instance_id": instance_id,
        "host_rpc": host_rpc,
    }

    if not entries:
        return {
            "success": False,
            "status": "missing",
            "ready": False,
            "selector": selector,
            "entries": [],
            "message": "No matching per-DCC sidecar is registered.",
            "recommended_next_action": "Launch the sidecar from the DCC startup hook, then check readiness again.",
        }

    ambiguity = _selector_ambiguity(entries, instance_id=instance_id, host_rpc=host_rpc)
    if ambiguity:
        return {
            "success": False,
            "status": DISPATCH_STATUS_AMBIGUOUS,
            "ready": False,
            "selector": selector,
            "entries": entries,
            "message": ambiguity["message"],
            "recommended_next_action": ambiguity["recommended_next_action"],
        }

    ready = [entry for entry in entries if entry.get("dispatch_ready") is True]
    if ready:
        probe = _maybe_probe_ready_entry(
            ready[0],
            probe_tool=probe_tool,
            probe_arguments=probe_arguments,
            probe_timeout_secs=probe_timeout_secs,
        )
        if probe and not probe.get("success"):
            return {
                "success": False,
                "status": probe.get("status", "probe_failed"),
                "ready": False,
                "selector": selector,
                "entry": ready[0],
                "entries": entries,
                "probe": probe,
                "message": "Sidecar dispatch metadata is ready, but the probe tool failed.",
                "recommended_next_action": (
                    "Fix the adapter dispatcher, loaded skills, or probe tool configuration, "
                    "then check readiness again."
                ),
            }
        return {
            "success": True,
            "status": "ready",
            "ready": True,
            "selector": selector,
            "entry": ready[0],
            "entries": entries,
            **({"probe": probe} if probe else {}),
            "message": "Sidecar dispatch is ready.",
            "recommended_next_action": "Use the shared gateway URL or the entry mcp_url for tool calls.",
        }

    unavailable = [entry for entry in entries if entry.get("dispatch_status") == DISPATCH_STATUS_UNAVAILABLE]
    if unavailable:
        entry = unavailable[0]
        return {
            "success": False,
            "status": "unavailable",
            "ready": False,
            "selector": selector,
            "entry": entry,
            "entries": entries,
            "failure_stage": entry.get("failure_stage"),
            "failure_reason": entry.get("failure_reason"),
            "message": "Sidecar registered, but host dispatch is unavailable.",
            "recommended_next_action": (
                "Fix the adapter host RPC bridge or dispatcher, restart the sidecar, then check readiness again."
            ),
        }

    alive = [entry for entry in entries if entry.get("runtime_alive") is not False]
    if alive:
        status = alive[0].get("dispatch_status") or DISPATCH_STATUS_BOOTING
        return {
            "success": False,
            "status": status,
            "ready": False,
            "selector": selector,
            "entry": alive[0],
            "entries": entries,
            "message": "Sidecar is registered but dispatch is not ready yet.",
            "recommended_next_action": (
                "Keep polling dispatch readiness or inspect failure metadata if it becomes unavailable."
            ),
        }

    return {
        "success": False,
        "status": "dead",
        "ready": False,
        "selector": selector,
        "entry": entries[0],
        "entries": entries,
        "message": "Matching sidecar rows are stale or their runtime process is not alive.",
        "recommended_next_action": "Restart the sidecar from the live DCC process.",
    }


def wait_for_sidecar_ready(
    registry_dir: Optional[Any] = None,
    *,
    dcc_type: Optional[str] = None,
    instance_id: Optional[str] = None,
    host_rpc: Optional[str] = None,
    timeout_secs: float = 10.0,
    poll_interval_secs: float = 0.25,
    probe_tool: Optional[str] = None,
    probe_arguments: Optional[Dict[str, Any]] = None,
    probe_timeout_secs: float = 3.0,
) -> Dict[str, Any]:
    """Poll sidecar readiness without importing native core code."""
    timeout = max(0.0, float(timeout_secs))
    poll_interval = max(0.05, float(poll_interval_secs))
    started = time.monotonic()
    deadline = started + timeout
    last = sidecar_readiness_status(
        registry_dir,
        dcc_type=dcc_type,
        instance_id=instance_id,
        host_rpc=host_rpc,
        include_dead=True,
        probe_tool=probe_tool,
        probe_arguments=probe_arguments,
        probe_timeout_secs=probe_timeout_secs,
    )

    while True:
        status = last.get("status")
        if (
            last.get("success")
            or status == DISPATCH_STATUS_AMBIGUOUS
            or (status == DISPATCH_STATUS_UNAVAILABLE and not _is_retryable_unavailable(last))
        ):
            last["elapsed_secs"] = round(time.monotonic() - started, 3)
            return last
        if time.monotonic() >= deadline:
            return {
                **last,
                "success": False,
                "ready": False,
                "status": "timeout",
                "last_status": status,
                "elapsed_secs": round(time.monotonic() - started, 3),
                "message": "Timed out waiting for sidecar dispatch readiness.",
                "recommended_next_action": (
                    "Check the sidecar registry row, host RPC endpoint, and adapter dispatcher logs."
                ),
            }
        time.sleep(poll_interval)
        last = sidecar_readiness_status(
            registry_dir,
            dcc_type=dcc_type,
            instance_id=instance_id,
            host_rpc=host_rpc,
            include_dead=True,
            probe_tool=probe_tool,
            probe_arguments=probe_arguments,
            probe_timeout_secs=probe_timeout_secs,
        )


def probe_sidecar_tool(
    mcp_url: str,
    tool_name: str,
    arguments: Optional[Dict[str, Any]] = None,
    *,
    timeout_secs: float = 3.0,
) -> Dict[str, Any]:
    """Call one sidecar ``tools/call`` probe without importing native core."""
    url = str(mcp_url or "").strip()
    name = str(tool_name or "").strip()
    if not url:
        return _probe_result(False, "probe_missing_url", "Sidecar entry has no mcp_url.", tool_name=name)
    if not name:
        return _probe_result(False, "probe_missing_tool", "No probe tool name was provided.", mcp_url=url)
    request_id = "sidecar-ready-probe-" + uuid.uuid4().hex
    payload = {
        "jsonrpc": "2.0",
        "id": request_id,
        "method": "tools/call",
        "params": {
            "name": name,
            "arguments": arguments or {},
        },
    }
    body = _json_dumps(payload).encode("utf-8")
    request = urllib.request.Request(
        url,
        data=body,
        headers={
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        },
        method="POST",
    )

    timeout = max(0.1, float(timeout_secs))
    deadline = time.monotonic() + timeout
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            status_code = int(getattr(response, "status", 200))
            headers = getattr(response, "headers", None)
            content_type = str(headers.get("Content-Type", "") if headers is not None else "")
            media_type = content_type.split(";", 1)[0].strip().lower()
            if media_type == "text/event-stream":
                parsed = _read_sse_probe_response(response, request_id, deadline)
            else:
                response_body = response.read().decode("utf-8", errors="replace")
                parsed = _parse_probe_response(response_body, content_type, request_id)
    except urllib.error.HTTPError as exc:
        try:
            response_body = exc.read().decode("utf-8", errors="replace")
            parsed = _json_loads(response_body)
        except (OSError, ValueError, http.client.HTTPException):
            parsed = None
        return _probe_result(
            False,
            "probe_http_error",
            "Probe tool returned an HTTP error.",
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            http_status=exc.code,
            response=parsed,
        )
    except (OSError, ValueError, http.client.HTTPException) as exc:
        return _probe_result(
            False,
            "probe_unreachable",
            "Probe tool could not reach the sidecar MCP URL.",
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            error=str(exc),
        )
    if not isinstance(parsed, dict) or parsed.get("jsonrpc") != "2.0" or parsed.get("id") != request_id:
        return _probe_result(
            False,
            "probe_bad_response",
            "Probe tool returned a malformed or mismatched JSON-RPC response.",
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            http_status=status_code,
            response=parsed,
        )
    if "result" in parsed and "error" in parsed:
        return _probe_result(
            False,
            "probe_bad_response",
            "Probe tool returned a JSON-RPC response with both result and error.",
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            http_status=status_code,
            response=parsed,
        )
    if parsed.get("error"):
        error = parsed.get("error") if isinstance(parsed.get("error"), dict) else {"message": parsed.get("error")}
        return _probe_result(
            False,
            "probe_failed",
            str(error.get("message") or "Probe tool returned a JSON-RPC error."),
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            http_status=status_code,
            error=error,
        )
    if "result" not in parsed:
        return _probe_result(
            False,
            "probe_bad_response",
            "Probe tool returned a JSON-RPC response without a result.",
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            http_status=status_code,
            response=parsed,
        )
    result = parsed.get("result")
    if not isinstance(result, dict):
        return _probe_result(
            False,
            "probe_bad_response",
            "Probe tool returned a non-object JSON-RPC result.",
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            http_status=status_code,
            response=parsed,
        )
    if result.get("success") is False:
        return _probe_result(
            False,
            "probe_failed",
            str(result.get("message") or result.get("error") or "Probe tool returned success=false."),
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            http_status=status_code,
            result=result,
        )
    if isinstance(result, dict) and result.get("isError") is True:
        return _probe_result(
            False,
            "probe_failed",
            str(result.get("message") or result.get("error") or "Probe tool returned isError=true."),
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            http_status=status_code,
            result=result,
        )
    structured = result.get("structuredContent") if isinstance(result, dict) else None
    if isinstance(structured, dict) and structured.get("success") is False:
        return _probe_result(
            False,
            "probe_failed",
            str(
                structured.get("message")
                or structured.get("error")
                or "Probe tool returned structuredContent.success=false."
            ),
            mcp_url=url,
            tool_name=name,
            request_id=request_id,
            http_status=status_code,
            result=result,
        )
    return _probe_result(
        True,
        "probe_ok",
        "Probe tool succeeded.",
        mcp_url=url,
        tool_name=name,
        request_id=request_id,
        http_status=status_code,
        result=result,
    )


def _is_retryable_unavailable(result: Dict[str, Any]) -> bool:
    entry = result.get("entry") if isinstance(result.get("entry"), dict) else {}
    failure_stage = result.get("failure_stage") or entry.get("failure_stage")
    if failure_stage not in RETRYABLE_FAILURE_STAGES:
        return False
    scheme = entry.get("host_rpc_scheme") or _uri_scheme(entry.get("host_rpc_uri"))
    if not scheme:
        selector = result.get("selector") if isinstance(result.get("selector"), dict) else {}
        scheme = _uri_scheme(selector.get("host_rpc"))
    return str(scheme).lower() in RETRYABLE_HOST_RPC_SCHEMES


def _uri_scheme(value: Any) -> Optional[str]:
    text = str(value or "").strip()
    if "://" not in text:
        return None
    return text.split("://", 1)[0].lower()


def _maybe_probe_ready_entry(
    entry: Dict[str, Any],
    *,
    probe_tool: Optional[str],
    probe_arguments: Optional[Dict[str, Any]],
    probe_timeout_secs: float,
) -> Optional[Dict[str, Any]]:
    if not probe_tool:
        return None
    return probe_sidecar_tool(
        str(entry.get("mcp_url") or ""),
        probe_tool,
        probe_arguments,
        timeout_secs=probe_timeout_secs,
    )


def _probe_result(success: bool, status: str, message: str, **extra: Any) -> Dict[str, Any]:
    result = {
        "success": success,
        "status": status,
        "message": message,
    }
    result.update({key: value for key, value in extra.items() if value is not None})
    return result


def _json_dumps(value: Any) -> str:
    import json

    return json.dumps(value, sort_keys=True)


def _json_loads(value: str) -> Any:
    import json

    try:
        return json.loads(value)
    except ValueError:
        return value


def _split_sse_lines(response_body: str) -> List[str]:
    return re.split(r"\r\n|\r|\n", response_body)


def _set_response_timeout(response: Any, timeout: float) -> None:
    fp = getattr(response, "fp", None)
    raw = getattr(fp, "raw", None)
    sock = getattr(raw, "_sock", None)
    if sock is not None and hasattr(sock, "settimeout"):
        sock.settimeout(max(0.01, timeout))


class _DeadlineResponseFP:
    """Wrap an HTTPResponse fp so framing and payload reads honor an absolute deadline."""

    def __init__(self, fp: Any, deadline: float) -> None:
        self._fp = fp
        self._deadline = deadline
        self._buf = bytearray()
        raw = getattr(fp, "raw", None)
        sock = getattr(raw, "_sock", None)
        self._sock = sock if sock is not None and hasattr(sock, "settimeout") else None

    def _update_timeout(self) -> None:
        remaining = self._deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("Probe SSE response timed out.")
        if self._sock is not None:
            self._sock.settimeout(max(0.01, remaining))

    def _fill(self) -> bytes:
        self._update_timeout()
        chunk = self._fp.read1(_SSE_READ_CHUNK_BYTES)
        if chunk:
            self._buf.extend(chunk)
        return chunk

    def readline(self, limit: int = -1) -> bytes:
        while True:
            nl = self._buf.find(b"\n")
            if nl != -1:
                end = nl + 1
                if limit is not None and limit >= 0 and end > limit:
                    end = limit
                out = bytes(self._buf[:end])
                del self._buf[:end]
                return out
            if limit is not None and limit >= 0 and len(self._buf) >= limit:
                out = bytes(self._buf[:limit])
                del self._buf[:limit]
                return out
            if not self._fill():
                out = bytes(self._buf)
                self._buf.clear()
                return out

    def read1(self, amt: int = -1) -> bytes:
        if self._buf:
            if amt is None or amt < 0 or amt >= len(self._buf):
                out = bytes(self._buf)
                self._buf.clear()
                return out
            out = bytes(self._buf[:amt])
            del self._buf[:amt]
            return out
        self._update_timeout()
        return self._fp.read1(amt)

    def read(self, amt: int = -1) -> bytes:
        if amt == 0:
            return b""
        if amt is None or amt < 0:
            while self._fill():
                pass
            out = bytes(self._buf)
            self._buf.clear()
            return out
        while len(self._buf) < amt:
            if not self._fill():
                break
        out = bytes(self._buf[:amt])
        del self._buf[:amt]
        return out

    def __getattr__(self, name: str) -> Any:
        return getattr(self._fp, name)


def _strip_single_line_ending(text: str) -> str:
    if text.endswith("\r\n"):
        return text[:-2]
    if text.endswith("\n") or text.endswith("\r"):
        return text[:-1]
    return text


_SSE_READ_CHUNK_BYTES = 4096
_MAX_SSE_LINE_BYTES = 1024 * 1024


def _read_sse_chunk(response: Any) -> Any:
    read1 = getattr(response, "read1", None)
    if callable(read1):
        return read1(_SSE_READ_CHUNK_BYTES)
    return response.readline(_MAX_SSE_LINE_BYTES)


def _process_sse_line(
    line: str,
    data_lines: List[str],
    request_id: str,
    fallback: Any,
) -> tuple:
    if line == "":
        if data_lines:
            parsed = _json_loads("\n".join(data_lines))
            data_lines.clear()
            if isinstance(parsed, dict) and parsed.get("id") == request_id:
                return parsed, fallback, True
            if fallback is None:
                fallback = parsed
        return None, fallback, False
    if line.startswith(":"):
        return None, fallback, False
    if line.startswith("data:"):
        value = line[5:]
        if value.startswith(" "):
            value = value[1:]
        data_lines.append(value)
    return None, fallback, False


def _read_sse_probe_response(response: Any, request_id: str, deadline: float) -> Any:
    import codecs

    data_lines = []  # type: List[str]
    fallback = None  # type: Any
    decoder = codecs.getincrementaldecoder("utf-8")("replace")
    buffer = ""
    saw_first_char = False
    skip_next_lf = False
    orig_fp = getattr(response, "fp", None)
    wrapped_reader = None
    if orig_fp is not None and callable(getattr(orig_fp, "read1", None)):
        wrapped_reader = _DeadlineResponseFP(orig_fp, deadline)
        response.fp = wrapped_reader
    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("Probe SSE response timed out.")
            if wrapped_reader is None:
                _set_response_timeout(response, remaining)
            raw_chunk = _read_sse_chunk(response)
            if time.monotonic() > deadline:
                raise TimeoutError("Probe SSE response timed out.")
            if not raw_chunk:
                buffer += decoder.decode(b"", final=True)
                break
            text = decoder.decode(raw_chunk) if isinstance(raw_chunk, bytes) else str(raw_chunk)
            if not saw_first_char and text:
                saw_first_char = True
                if text.startswith("\ufeff"):
                    text = text[1:]
            if skip_next_lf and text:
                skip_next_lf = False
                if text.startswith("\n"):
                    text = text[1:]
                    if not text:
                        continue
            buffer += text
            parts = _split_sse_lines(buffer)
            if any(len(part) > _MAX_SSE_LINE_BYTES for part in parts):
                raise ValueError("Probe SSE line exceeded maximum allowed length.")
            if buffer.endswith("\r"):
                skip_next_lf = True
                buffer = ""
            else:
                buffer = parts[-1]
            complete_lines = parts[:-1]
            for line in complete_lines:
                matched, fallback, found = _process_sse_line(line, data_lines, request_id, fallback)
                if found:
                    return matched
    finally:
        if wrapped_reader is not None and getattr(response, "fp", None) is wrapped_reader:
            response.fp = orig_fp

    if buffer:
        for line in _split_sse_lines(_strip_single_line_ending(buffer)):
            matched, fallback, found = _process_sse_line(line, data_lines, request_id, fallback)
            if found:
                return matched
    if data_lines:
        parsed = _json_loads("\n".join(data_lines))
        if isinstance(parsed, dict) and parsed.get("id") == request_id:
            return parsed
        if fallback is None:
            fallback = parsed
    return fallback


def _parse_probe_response(response_body: str, _content_type: str, _request_id: str) -> Any:
    return _json_loads(response_body)


def _query_runtime_state(*args: Any, **kwargs: Any) -> Dict[str, Any]:
    from ._install_lifecycle_runtime import query_runtime_state

    return query_runtime_state(*args, **kwargs)


def _filter_sidecar_readiness_entries(
    entries: Iterable[Dict[str, Any]],
    *,
    instance_id: Optional[str],
    host_rpc: Optional[str],
) -> List[Dict[str, Any]]:
    result = []
    instance_selector = str(instance_id).strip() if instance_id else None
    host_rpc_selector = str(host_rpc).strip() if host_rpc else None
    for entry in entries:
        if instance_selector and not _instance_id_matches(entry.get("instance_id"), instance_selector):
            continue
        if host_rpc_selector and entry.get("host_rpc_uri") != host_rpc_selector:
            continue
        result.append(entry)
    return result


def _selector_ambiguity(
    entries: List[Dict[str, Any]],
    *,
    instance_id: Optional[str],
    host_rpc: Optional[str],
) -> Optional[Dict[str, str]]:
    if len(entries) <= 1:
        return None
    instance_selector = str(instance_id).strip() if instance_id else None
    host_rpc_selector = str(host_rpc).strip() if host_rpc else None
    if not instance_selector and not host_rpc_selector:
        return None
    live_entries = [entry for entry in entries if entry.get("runtime_alive") is not False]
    if len(live_entries) <= 1:
        return None
    labels = []
    if instance_selector:
        labels.append("instance_id")
    if host_rpc_selector:
        labels.append("host_rpc")
    selector_name = " and ".join(labels)
    return {
        "message": (
            f"Multiple live per-DCC sidecars match the {selector_name} readiness selector; "
            "a direct-use readiness proof requires one matching sidecar."
        ),
        "recommended_next_action": (
            "Pass the full unique instance_id from build_sidecar_command().readiness_selector "
            "or make the host_rpc URI unique for this DCC instance, then check readiness again."
        ),
    }


def _instance_id_matches(value: Any, selector: str) -> bool:
    if value in (None, ""):
        return False
    text = str(value)
    return text == selector or text.startswith(selector)
