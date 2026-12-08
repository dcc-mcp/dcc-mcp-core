"""Skill-query delegation methods for :class:`DccServerBase` (#3081).

This mixin keeps the skill catalog/search wrappers together in one cohesive
module. It delegates storage to the instance-owned ``SkillQueryClient`` and
emits lifecycle events for buddy observers, without adding responsibilities to
the already-large ``server_base`` module.
"""

from __future__ import annotations

from typing import Any
from typing import Callable


class SkillQueryMixin:
    """Skill catalog/search API backed by ``self._skill_client``.

    Hosts must supply ``_skill_client`` and ``dispatch_lifecycle_event``; the
    mixin intentionally owns no state of its own.
    """

    @property
    def registry(self) -> Any | None:
        return self._skill_client.registry

    def list_actions(self, dcc_name: str | None = None) -> list[Any]:
        return self._skill_client.list_actions(dcc_name)

    def list_skills(self) -> list[Any]:
        return self._skill_client.list_skills()

    def search_skills(
        self,
        query: str | None = None,
        tags: list[str] | None = None,
        dcc: str | None = None,
        scope: str | None = None,
        limit: int | None = None,
        *,
        session_id: str | None = None,
    ) -> list[Any]:
        """Search for skills by query, tags, DCC, scope, and/or limit."""
        initial_tags = list(tags) if tags is not None else None
        before = self.dispatch_lifecycle_event(
            "before_search",
            {
                "query": query,
                "tags": initial_tags,
                "dcc": dcc,
                "scope": scope,
                "limit": limit,
            },
            session_id=session_id,
        )
        effective_tags = before.get("tags", tags)
        if effective_tags is not None and not isinstance(effective_tags, list):
            effective_tags = list(effective_tags)
        results, search_ok = self._skill_client.search_skills_with_status(
            query=before.get("query", query),
            tags=effective_tags,
            dcc=before.get("dcc", dcc),
            scope=before.get("scope", scope),
            limit=before.get("limit", limit),
        )
        self.dispatch_lifecycle_event(
            "after_search",
            {
                **before,
                "result_count": len(results),
                "zero_results": len(results) == 0,
                "ok": search_ok,
            },
            session_id=session_id,
        )
        return results

    def load_skill(self, name: str) -> bool:
        loaded, call_ok = self._skill_client.load_skill_with_status(name)
        if not call_ok:
            # A dedicated terminal event closes the buddy operation without
            # notifying success-only AFTER_SKILL_LOAD observers (e.g. memory).
            self.dispatch_lifecycle_event("skill_load_failed", {"skill_name": name})
        return loaded

    def get_skill(self, name: str) -> Any | None:
        return self._skill_client.get_skill(name)

    def load_skill_object(self, skill: Any) -> bool:
        loaded, call_ok = self._skill_client.load_skill_object_with_status(skill)
        if not call_ok:
            self.dispatch_lifecycle_event(
                "skill_load_failed",
                {"skill_name": getattr(skill, "name", None)},
            )
        return loaded

    def set_skill_load_transform(self, transform: Callable[[Any], Any] | None) -> bool:
        return self._skill_client.set_skill_load_transform(transform)

    def clear_skill_load_transform(self) -> bool:
        return self._skill_client.clear_skill_load_transform()

    def set_after_load_skill_hook(self, hook: Callable[[Any, list[str]], Any] | None) -> bool:
        return self._skill_client.set_after_load_skill_hook(hook)

    def clear_after_load_skill_hook(self) -> bool:
        return self._skill_client.clear_after_load_skill_hook()

    def set_after_unload_skill_hook(self, hook: Callable[[str, list[str]], Any] | None) -> bool:
        return self._skill_client.set_after_unload_skill_hook(hook)

    def clear_after_unload_skill_hook(self) -> bool:
        return self._skill_client.clear_after_unload_skill_hook()

    def set_after_group_change_hook(self, hook: Callable[[str, bool], Any] | None) -> bool:
        return self._skill_client.set_after_group_change_hook(hook)

    def clear_after_group_change_hook(self) -> bool:
        return self._skill_client.clear_after_group_change_hook()


__all__ = ["SkillQueryMixin"]
