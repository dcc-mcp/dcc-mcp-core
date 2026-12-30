"""Import-light skill path helpers used when ``_core`` is unavailable."""

from __future__ import annotations

import logging
import os
from pathlib import Path

from dcc_mcp_core._runtime.core_availability import is_core_extension_available
from dcc_mcp_core.constants import ENV_DCC_SKILL_PATHS_TEMPLATE
from dcc_mcp_core.constants import ENV_MARKETPLACE_INSTALL_ROOT
from dcc_mcp_core.constants import ENV_SKILL_PATHS

logger = logging.getLogger(__name__)


def skill_env_slug(dcc_name: str) -> str:
    """Match the Rust env-key normalization for known and custom DCC names."""
    return str(dcc_name or "").upper().replace("-", "_")


def get_skill_paths_from_env() -> list[str]:
    if is_core_extension_available():
        from dcc_mcp_core._core import get_skill_paths_from_env as _impl

        return list(_impl())
    raw = os.environ.get(ENV_SKILL_PATHS, "")
    if not raw.strip():
        return []
    return [part.strip() for part in raw.split(os.pathsep) if part.strip()]


def get_app_skill_paths_from_env(dcc_name: str) -> list[str]:
    if is_core_extension_available():
        from dcc_mcp_core._core import get_app_skill_paths_from_env as _impl

        return list(_impl(dcc_name))
    env_name = ENV_DCC_SKILL_PATHS_TEMPLATE.format(skill_env_slug(dcc_name))
    raw = os.environ.get(env_name, "")
    if not raw.strip():
        return []
    return [part.strip() for part in raw.split(os.pathsep) if part.strip()]


def get_local_skills_dir(dcc_name: str) -> str:
    if is_core_extension_available():
        from dcc_mcp_core._core import get_local_skills_dir as _impl

        return str(_impl(dcc_name))
    slug = str(dcc_name or "dcc").strip().lower() or "dcc"
    return str(Path.home() / ".dcc-mcp" / slug / "skills")


def get_skills_dir(dcc_name: str | None = None) -> str | None:
    if is_core_extension_available():
        from dcc_mcp_core._core import get_skills_dir as _impl

        try:
            return _impl() if dcc_name is None else _impl(dcc_name)
        except OSError as exc:
            # Platform known-folder lookup is optional for skill discovery.
            # Callers can still use explicit or bundled roots when a host runs
            # with an incomplete profile or isolated HOME/USERPROFILE.
            logger.warning(
                "Platform default skill directory unavailable; explicit skill paths remain usable: %s (%s)",
                exc,
                type(exc).__name__,
            )
            return None
    default = Path.home() / ".dcc-mcp" / "skills"
    if dcc_name:
        return str(default / dcc_name.lower())
    return str(default)


def get_marketplace_skill_paths(dcc_name: str | None) -> list[str]:
    """Return shared and host-specific marketplace roots in priority order."""
    raw_root = os.environ.get(ENV_MARKETPLACE_INSTALL_ROOT, "").strip()
    root = Path(raw_root) if raw_root else Path.home() / ".dcc-mcp" / "marketplace"
    paths = [root / "any", root / "all"]
    slug = str(dcc_name or "").strip().lower()
    if slug:
        paths.append(root / slug)

    seen: set[str] = set()
    result: list[str] = []
    for path in paths:
        path_string = str(path)
        if path.is_dir() and path_string not in seen:
            seen.add(path_string)
            result.append(path_string)
    return result
