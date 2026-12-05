"""Read adapter-published vendor-native MCP bridge metadata.

Adapters (Maya 2027 first) publish the state of the host application's own MCP
server on their registry rows with generic ``native_mcp_*`` keys. Those keys
never contain a token — the only way to obtain one is the user copying the
application's client configuration — so this module only *reports* what the
adapter observed. It never synthesises a callable upstream.

Why Python: bootstrap hooks and adapter code need this before a gateway exists,
and the payload is a plain string map already present in the registry row.

Python 3.7 compatible (py37-lite wheel).
"""

from __future__ import annotations

from typing import Any
from typing import Dict
from typing import Iterable
from typing import Mapping
from typing import Optional

BRIDGE_STATE = "native_mcp_bridge"
BRIDGE_URL = "native_mcp_bridge_url"
BRIDGE_TOOL_LEVEL = "native_mcp_bridge_tool_level"
BRIDGE_TOKEN_MODE = "native_mcp_bridge_token_mode"
BRIDGE_PROBED_AT = "native_mcp_bridge_probed_at_unix"
ASSISTANT_STATE = "native_mcp_assistant"

KNOWN_BRIDGE_STATES = frozenset(
    ("serving", "stopped", "forced_off", "unsupported", "unknown")
)
KNOWN_TOOL_LEVELS = frozenset(("read_only", "read_write"))
KNOWN_TOKEN_MODES = frozenset(("per_open", "persistent"))
KNOWN_ASSISTANT_STATES = frozenset(("enabled", "disabled", "unsupported"))


def _clean(value: Any) -> Optional[str]:
    if value is None:
        return None
    text = str(value).strip()
    return text or None


def native_mcp_bridge_status(
    metadata: Optional[Mapping[str, Any]],
) -> Optional[Dict[str, Any]]:
    """Return a normalised view of the bridge metadata, or ``None``.

    ``None`` means the row does not describe a vendor MCP bridge at all —
    useful to tell "adapter is old" from "adapter probed and the bridge is
    stopped".

    Args:
        metadata: A registry row's ``metadata`` string map.

    Returns:
        ``{"state", "url", "serving", "tool_level", "token_mode",
        "probed_at_unix", "assistant"}`` with unknown/unset values preserved
        as-is rather than silently coerced.
    """
    if not metadata:
        return None
    state = _clean(metadata.get(BRIDGE_STATE))
    if state is None:
        return None
    probed = _clean(metadata.get(BRIDGE_PROBED_AT))
    return {
        "state": state,
        "url": _clean(metadata.get(BRIDGE_URL)),
        "serving": state == "serving"
        and _clean(metadata.get(BRIDGE_URL)) is not None,
        "tool_level": _clean(metadata.get(BRIDGE_TOOL_LEVEL)),
        "token_mode": _clean(metadata.get(BRIDGE_TOKEN_MODE)),
        "probed_at_unix": int(probed) if probed is not None and probed.isdigit() else None,
        "assistant": _clean(metadata.get(ASSISTANT_STATE)),
    }


def native_mcp_bridge_needs_config(
    metadata: Optional[Mapping[str, Any]],
    configured_urls: Iterable[str] = (),
) -> bool:
    """Whether this row advertises a serving bridge with no matching upstream.

    Args:
        metadata: A registry row's ``metadata`` string map.
        configured_urls: URLs already registered as federated upstreams.

    Returns:
        ``True`` only for ``state == "serving"`` with a non-empty URL that is
        not already configured. Adapters use this to point the user at the
        "copy config and import" step instead of guessing a token.
    """
    status = native_mcp_bridge_status(metadata)
    if not status or not status["serving"]:
        return False
    target = str(status["url"]).rstrip("/").lower()
    normalised = {str(url).strip().rstrip("/").lower() for url in configured_urls}
    return target not in normalised

