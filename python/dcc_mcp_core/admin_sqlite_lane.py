"""Read-only helpers for the gateway admin SQLite lane (issue #1400).

Mirrors the Rust path-resolution and `skill_paths_custom` query so that
Python-side adapters (Maya, 3ds Max, Blender, Houdini, …) can pick up
admin-UI-added skill discovery roots **without** spawning a gateway
process or going through any HTTP API.

Why a thin Python module instead of a PyO3 binding?

* The SQLite file is plain WAL-mode `sqlite3` — Python's stdlib speaks
  it natively. Adding a PyO3 wrapper just to read one column is more
  build/cargo lock churn than it's worth for a read path.
* Keeping the resolver here in Python lets adapter code call it from
  pre-startup hooks (e.g. bootstrap scripts) that don't yet hold a
  `DccServerBase` reference.

Resolution order (matches `crates/dcc-mcp-db/src/application/gateway_admin.rs`):

  1. ``explicit`` argument
  2. ``DCC_MCP_GATEWAY_ADMIN_DB`` env var
  3. ``<registry_dir or DCC_MCP_REGISTRY_DIR or temp>/gateway_admin.sqlite``
"""

from __future__ import annotations

from collections import OrderedDict
import contextlib
import logging
import os
from pathlib import Path
import sqlite3
import tempfile
import threading
from typing import Callable
from typing import Sequence

from dcc_mcp_core.constants import ENV_GATEWAY_ADMIN_DB
from dcc_mcp_core.constants import ENV_REGISTRY_DIR

logger = logging.getLogger(__name__)

# Mirror of the Rust constants in `crates/dcc-mcp-db/src/domain/env.rs`.
# Keep both lists in sync if either side changes.
GATEWAY_ADMIN_SQLITE_FILENAME = "gateway_admin.sqlite"


def resolve_admin_db_path(
    explicit: str | os.PathLike[str] | None = None,
    registry_dir: str | os.PathLike[str] | None = None,
) -> Path:
    """Resolve the admin SQLite path using the same rules as the Rust gateway.

    Always returns a :class:`~pathlib.Path` — the file may or may not exist
    on disk. Callers should test ``.exists()`` before opening when the gateway
    might not have run on this machine yet.
    """
    if explicit is not None:
        return Path(explicit)
    env_db = os.environ.get(ENV_GATEWAY_ADMIN_DB)
    if env_db:
        return Path(env_db)
    base: Path
    if registry_dir is not None:
        base = Path(registry_dir)
    else:
        env_reg = os.environ.get(ENV_REGISTRY_DIR)
        base = Path(env_reg) if env_reg else Path(tempfile.gettempdir()) / "dcc-mcp-registry"
    return base / GATEWAY_ADMIN_SQLITE_FILENAME


def read_custom_skill_paths(
    db_path: str | os.PathLike[str] | None = None,
    *,
    registry_dir: str | os.PathLike[str] | None = None,
    require_exists: bool = True,
) -> list[str]:
    """Return all admin-UI-added skill discovery roots, in insertion order.

    Args:
        db_path: Explicit SQLite path. ``None`` resolves via
            :func:`resolve_admin_db_path`.
        registry_dir: Forwarded to :func:`resolve_admin_db_path` when
            ``db_path`` is ``None``.
        require_exists: When ``True`` (default), each returned path is
            filtered through :py:meth:`Path.is_dir` so callers don't try
            to scan a directory that was removed off-disk after being
            persisted. Set to ``False`` to get the raw rows for
            diagnostics.

    Returns:
        List of absolute path strings. Empty when the SQLite file does
        not exist, lacks the table, or yields no rows — callers can
        treat the return value as a best-effort additive set.

    """
    resolved = resolve_admin_db_path(db_path, registry_dir)
    if not resolved.exists():
        return []
    # Open read-only (URI form) so we never race the gateway writer.
    uri = f"file:{resolved.as_posix()}?mode=ro"
    rows: list[str] = []
    try:
        with contextlib.closing(sqlite3.connect(uri, uri=True, timeout=0.5)) as conn:
            cur = conn.execute("SELECT path FROM skill_paths_custom ORDER BY id ASC")
            rows = [str(row[0]) for row in cur.fetchall()]
    except sqlite3.Error as exc:
        # Common during a fresh install: the gateway has never run, so
        # the file exists (empty) but the table doesn't. Treat as empty.
        logger.debug("[admin_sqlite_lane] read failed: %s", exc)
        return []
    if not require_exists:
        return rows
    return [p for p in rows if Path(p).is_dir()]


def filter_new_paths(known: Sequence[str], rows: Sequence[str]) -> list[str]:
    """Return ``rows`` minus anything already in ``known`` (preserving order).

    Convenience helper for callers that merge admin SQLite paths into a
    larger discovery path list and want to dedupe cheaply.
    """
    seen = set(known)
    out: list[str] = []
    for p in rows:
        if p not in seen:
            seen.add(p)
            out.append(p)
    return out


# ── skill_loaded_state mirror (#1405) ─────────────────────────────────────

_LOADED_STATE_DDL = """
CREATE TABLE IF NOT EXISTS skill_loaded_state (
  dcc_type TEXT NOT NULL,
  skill_name TEXT NOT NULL,
  skill_version TEXT,
  skill_path TEXT,
  loaded_at_ms INTEGER NOT NULL,
  PRIMARY KEY (dcc_type, skill_name)
);
CREATE TABLE IF NOT EXISTS skill_active_groups (
  dcc_type TEXT NOT NULL,
  group_name TEXT NOT NULL,
  activated_at_ms INTEGER NOT NULL,
  PRIMARY KEY (dcc_type, group_name)
);
CREATE INDEX IF NOT EXISTS idx_skill_loaded_state_dcc ON skill_loaded_state(dcc_type);
CREATE INDEX IF NOT EXISTS idx_skill_active_groups_dcc ON skill_active_groups(dcc_type);
"""


_MAX_DDL_CACHE_ENTRIES = 256
_DDL_CACHE_LOCK = threading.Lock()
_DDL_INITIALIZED: OrderedDict[str, tuple[int, int]] = OrderedDict()


def _is_memory_db(db_path: Path) -> bool:
    raw = str(db_path)
    return raw == ":memory:" or raw.startswith("file::memory:")


def _ddl_cache_key(db_path: Path) -> str:
    return os.path.normcase(str(db_path.resolve()))


def _path_needs_ddl(db_path: Path, cache_key: str) -> bool:
    with _DDL_CACHE_LOCK:
        cached = _DDL_INITIALIZED.get(cache_key)
        if cached is None:
            return True
        try:
            st = db_path.stat()
        except OSError:
            _DDL_INITIALIZED.pop(cache_key, None)
            return True
        if st.st_size == 0:
            _DDL_INITIALIZED.pop(cache_key, None)
            return True
        identity = (int(st.st_dev), int(st.st_ino))
        if identity[1] != 0 and identity != cached:
            _DDL_INITIALIZED.pop(cache_key, None)
            return True
        _DDL_INITIALIZED.move_to_end(cache_key)
        return False


def _record_ddl_initialized(db_path: Path, cache_key: str) -> None:
    try:
        st = db_path.stat()
    except OSError:
        return
    if st.st_size == 0:
        return
    identity = (int(st.st_dev), int(st.st_ino))
    with _DDL_CACHE_LOCK:
        _DDL_INITIALIZED[cache_key] = identity
        _DDL_INITIALIZED.move_to_end(cache_key)
        while len(_DDL_INITIALIZED) > _MAX_DDL_CACHE_ENTRIES:
            _DDL_INITIALIZED.popitem(last=False)


def _invalidate_ddl_cache(cache_key: str) -> None:
    with _DDL_CACHE_LOCK:
        _DDL_INITIALIZED.pop(cache_key, None)


def _reset_ddl_cache_for_tests() -> None:
    """Clear the per-path DDL initialization cache (for unit tests)."""
    with _DDL_CACHE_LOCK:
        _DDL_INITIALIZED.clear()


def _open_rw(db_path: Path, *, force_ddl: bool = False) -> sqlite3.Connection | None:
    """Open the admin sqlite read/write; create the directory if needed.

    Returns ``None`` on failure (e.g. read-only filesystem). The mirror
    layer is best-effort; failures here must not break the catalog hooks.
    """
    is_memory = _is_memory_db(db_path)
    if not is_memory:
        try:
            db_path.parent.mkdir(parents=True, exist_ok=True)
        except OSError as exc:
            logger.debug("[admin_sqlite_lane] mkdir failed: %s", exc)
            return None
    cache_key = "" if is_memory else _ddl_cache_key(db_path)
    needs_ddl = is_memory or force_ddl or _path_needs_ddl(db_path, cache_key)
    conn: sqlite3.Connection | None = None
    try:
        conn = sqlite3.connect(str(db_path), timeout=0.5)
        if needs_ddl:
            conn.executescript(_LOADED_STATE_DDL)
            if not is_memory:
                _record_ddl_initialized(db_path, cache_key)
        return conn
    except sqlite3.Error as exc:
        logger.debug("[admin_sqlite_lane] open rw failed: %s", exc)
        if conn is not None:
            with contextlib.suppress(sqlite3.Error):
                conn.close()
        if cache_key:
            _invalidate_ddl_cache(cache_key)
        return None


def _run_mirror_write(
    resolved: Path,
    fn: Callable[[sqlite3.Connection], None],
    op_name: str,
) -> bool:
    for attempt in range(2):
        conn = _open_rw(resolved, force_ddl=attempt > 0)
        if conn is None:
            return False
        try:
            with contextlib.closing(conn), conn:
                fn(conn)
            return True
        except sqlite3.OperationalError as exc:
            if attempt == 0 and "no such table" in str(exc).lower() and not _is_memory_db(resolved):
                _invalidate_ddl_cache(_ddl_cache_key(resolved))
                continue
            logger.debug("[admin_sqlite_lane] %s failed: %s", op_name, exc)
            return False
        except sqlite3.Error as exc:
            logger.debug("[admin_sqlite_lane] %s failed: %s", op_name, exc)
            return False
    return False


def mirror_loaded_skill(
    dcc_type: str,
    skill_name: str,
    *,
    skill_version: str | None,
    skill_path: str | None,
    loaded_at_ms: int,
    db_path: str | os.PathLike[str] | None = None,
    registry_dir: str | os.PathLike[str] | None = None,
) -> bool:
    """Mirror a `load_skill` into ``skill_loaded_state``. Best-effort."""
    resolved = resolve_admin_db_path(db_path, registry_dir)

    def _write(conn: sqlite3.Connection) -> None:
        conn.execute(
            "INSERT OR REPLACE INTO skill_loaded_state "
            "(dcc_type, skill_name, skill_version, skill_path, loaded_at_ms) "
            "VALUES (?, ?, ?, ?, ?)",
            (dcc_type, skill_name, skill_version, skill_path, int(loaded_at_ms)),
        )

    return _run_mirror_write(resolved, _write, "mirror_loaded_skill")


def mirror_unloaded_skill(
    dcc_type: str,
    skill_name: str,
    *,
    db_path: str | os.PathLike[str] | None = None,
    registry_dir: str | os.PathLike[str] | None = None,
) -> bool:
    """Mirror an ``unload_skill`` by deleting the row. Best-effort."""
    resolved = resolve_admin_db_path(db_path, registry_dir)

    def _write(conn: sqlite3.Connection) -> None:
        conn.execute(
            "DELETE FROM skill_loaded_state WHERE dcc_type = ? AND skill_name = ?",
            (dcc_type, skill_name),
        )

    return _run_mirror_write(resolved, _write, "mirror_unloaded_skill")


def mirror_active_group(
    dcc_type: str,
    group_name: str,
    *,
    activated: bool,
    activated_at_ms: int,
    db_path: str | os.PathLike[str] | None = None,
    registry_dir: str | os.PathLike[str] | None = None,
) -> bool:
    """Mirror an active-group change into ``skill_active_groups``."""
    resolved = resolve_admin_db_path(db_path, registry_dir)

    def _write(conn: sqlite3.Connection) -> None:
        if activated:
            conn.execute(
                "INSERT OR REPLACE INTO skill_active_groups (dcc_type, group_name, activated_at_ms) VALUES (?, ?, ?)",
                (dcc_type, group_name, int(activated_at_ms)),
            )
        else:
            conn.execute(
                "DELETE FROM skill_active_groups WHERE dcc_type = ? AND group_name = ?",
                (dcc_type, group_name),
            )

    return _run_mirror_write(resolved, _write, "mirror_active_group")


__all__ = [
    "ENV_GATEWAY_ADMIN_DB",
    "ENV_REGISTRY_DIR",
    "GATEWAY_ADMIN_SQLITE_FILENAME",
    "filter_new_paths",
    "mirror_active_group",
    "mirror_loaded_skill",
    "mirror_unloaded_skill",
    "read_custom_skill_paths",
    "resolve_admin_db_path",
]
