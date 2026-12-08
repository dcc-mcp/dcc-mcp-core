"""Normalization for the existing registered instance UUID; never allocate one here."""

from __future__ import annotations

from uuid import UUID


def normalize_instance_id(value: object) -> str | None:
    """Canonical UUID text shared by sidecar registration and embedded readers."""
    if value in (None, ""):
        return None
    text = str(value).strip()
    if not text:
        return None
    try:
        return str(UUID(text))
    except (TypeError, ValueError):
        return None
