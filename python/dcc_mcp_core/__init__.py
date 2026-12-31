"""dcc-mcp-core: Foundational library for the DCC Model Context Protocol (MCP) ecosystem.

This package is powered by a Rust core via PyO3. The native extension module
``dcc_mcp_core._core`` is compiled by maturin and provides most public APIs.

The pure-Python ``dcc_mcp_core.skill`` sub-module provides lightweight helpers
for skill script authors — no compiled extension required::

    from dcc_mcp_core.skill import skill_entry, skill_success, skill_error

Public symbols are lazily imported from their source modules on first access so
that ``import dcc_mcp_core`` does not eagerly load the PyO3 extension from an
adapter install root. This keeps installer/uninstaller scripts free to inspect
and remove bundled native artifacts before opting into Rust-backed APIs.
"""

from __future__ import annotations

from dcc_mcp_core._exports import _LAZY
from dcc_mcp_core._exports import _OPTIONAL
from dcc_mcp_core._exports import PUBLIC_EXPORTS as __all__
from dcc_mcp_core._lazy import resolve_lazy_symbol
from dcc_mcp_core._windows_dll_search import prepare_embedded_python_dll_search

prepare_embedded_python_dll_search()


def _package_author(default: str) -> str:
    """Return package metadata without importing the native extension."""
    import sys

    core = sys.modules.get(f"{__name__}._core")
    if core is not None:
        return str(getattr(core, "__author__", default))

    try:
        from importlib import metadata as importlib_metadata
    except ImportError:
        try:
            import importlib_metadata  # type: ignore[import-not-found]
        except ImportError:
            return default

    try:
        meta = importlib_metadata.metadata("dcc-mcp-core")
        author = meta.get("Author") or default
        email = meta.get("Author-email")
        return f"{author} <{email}>" if email else author
    except importlib_metadata.PackageNotFoundError:
        return default


def __getattr__(name: str) -> object:
    """Lazily import public symbols on first access.

    This keeps ``import dcc_mcp_core`` import-light: the PyO3 extension is only
    loaded when a Rust-backed symbol or the ``_core`` submodule is requested.
    """
    if name == "_core":
        from dcc_mcp_core.deployment.native_core import _load_native_core

        mod = _load_native_core()
        globals()[name] = mod
        return mod

    if name == "__version__":
        import sys

        core = sys.modules.get(f"{__name__}._core")
        if core is not None:
            value = str(getattr(core, "__version__", "0.0.0-dev"))
        else:
            from dcc_mcp_core._version_util import package_version

            value = package_version(fallback="0.0.0-dev")
        globals()[name] = value
        return value

    if name == "__author__":
        value = _package_author("unknown")
        globals()[name] = value
        return value

    return resolve_lazy_symbol(name, _LAZY, module_name=__name__, optional=_OPTIONAL)


def __dir__() -> list[str]:
    """List public exports so interactive discovery finds the lazy API.

    ``__all__`` is resolved lazily on first attribute access, so ``dir()`` would
    otherwise report only the handful of names bound at import time and hide the
    launch API from resolvers, IDEs and package consumers.
    """
    return sorted(set(__all__) | set(globals()))
