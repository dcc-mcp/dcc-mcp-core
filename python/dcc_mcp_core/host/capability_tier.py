"""Tool-level capability tier declaration contract.

This module is a standalone, dependency-light contract that any DCC adapter
can import to declare what a tool can actually do on a given host version.
It is deliberately separate from host-level compatibility matrices: the host
matrix answers "is this host supported?", while a tool tier answers "can this
specific tool succeed on this host, and what does the caller do if not?".

Four tiers are defined by :class:`CapabilityTier`:

``verified``
    Validated against a real host version.
``partial``
    Usable with documented limitations; a replacement tool may be named.
``host_limited``
    Impossible on this host because of a host API gap. Calls that reach such a
    tool must return :func:`build_host_limited_error` rather than raising a bare
    ``NotImplementedError`` or faking success.
``untested``
    No test case or fixture backs the claim. This is the default whenever no
    rule matches, so an undeclared tool is never silently treated as verified.

Typical usage::

    from dcc_mcp_core.host.capability_tier import (
        CapabilityTier,
        HostContext,
        ToolCapabilityRegistry,
        ToolCapabilityRule,
    )

    registry = ToolCapabilityRegistry(
        [
            ToolCapabilityRule(
                tool="create_material",
                tier=CapabilityTier.PARTIAL,
                host="blender",
                host_version="4.*",
                limitation="Node trees are recreated from scratch.",
                alternative_tool="assign_material",
            )
        ]
    )
    assessment = registry.assess("create_material", HostContext("blender", "4.2", "windows"))
    if assessment.tier is CapabilityTier.HOST_LIMITED:
        return assessment.error_payload()  # stable error code + honest explanation
"""

from __future__ import annotations

from dataclasses import dataclass
from enum import Enum
from typing import Any
from typing import Iterable

__all__ = [
    "CAPABILITY_TIER_ERROR_CODE",
    "CapabilityAssessment",
    "CapabilityTier",
    "HostContext",
    "ToolCapabilityRegistry",
    "ToolCapabilityRule",
    "build_host_limited_error",
    "parse_capability_tier",
]

#: Stable error code returned for every ``host_limited`` capability error.
CAPABILITY_TIER_ERROR_CODE = "host_limited"


class CapabilityTier(str, Enum):
    """Closed vocabulary of tool-level capability tiers."""

    VERIFIED = "verified"
    PARTIAL = "partial"
    HOST_LIMITED = "host_limited"
    UNTESTED = "untested"

    @classmethod
    def parse(cls, value: str | CapabilityTier) -> CapabilityTier:
        """Normalise a tier value, rejecting anything outside the contract."""
        if isinstance(value, cls):
            return value
        if not isinstance(value, str):
            raise ValueError(f"unknown capability tier {value!r}")
        normalised = value.strip().lower().replace("-", "_")
        for tier in cls:
            if tier.value == normalised:
                return tier
        raise ValueError(f"unknown capability tier {value!r}")


parse_capability_tier = CapabilityTier.parse


@dataclass(frozen=True)
class HostContext:
    """Host identity in which a tool capability is assessed."""

    host: str
    version: str = ""
    platform: str = ""

    def __post_init__(self) -> None:
        object.__setattr__(self, "host", _validate_text(self.host, "HostContext.host"))
        if not self.host:
            raise ValueError("HostContext.host must be a non-empty string")
        object.__setattr__(self, "version", _validate_text(self.version, "HostContext.version"))
        object.__setattr__(self, "platform", _validate_text(self.platform, "HostContext.platform"))

    @property
    def normalized_host(self) -> str:
        """Case-insensitive host key used for rule matching."""
        return self.host.strip().lower()

    @property
    def normalized_version(self) -> str:
        return self.version.strip().lower()

    @property
    def normalized_platform(self) -> str:
        return self.platform.strip().lower()


def _validate_optional_text(value: str | None, field_name: str) -> str | None:
    if value is None:
        return None
    if not isinstance(value, str):
        raise TypeError(f"{field_name} must be a string or None")
    stripped = value.strip()
    return stripped or None


def _validate_text(value: str, field_name: str) -> str:
    if not isinstance(value, str):
        raise TypeError(f"{field_name} must be a string")
    return value.strip()


@dataclass(frozen=True)
class ToolCapabilityRule:
    """Declared capability of one tool for a host/version/platform scope.

    A ``host_version`` of ``""`` or ``"*"`` matches any host version. A pattern
    ending in ``*`` (for example ``"4.*"``) matches by prefix; otherwise the
    comparison is exact. The same semantics apply to ``platform``.
    """

    tool: str
    tier: CapabilityTier | str
    host: str = ""
    host_version: str = ""
    platform: str = ""
    limitation: str | None = None
    alternative_tool: str | None = None

    def __post_init__(self) -> None:
        object.__setattr__(self, "tool", _validate_text(self.tool, "ToolCapabilityRule.tool"))
        if not self.tool:
            raise ValueError("ToolCapabilityRule.tool must be a non-empty string")
        object.__setattr__(self, "tier", parse_capability_tier(self.tier))
        object.__setattr__(self, "host", _validate_text(self.host, "host").lower())
        object.__setattr__(self, "host_version", _validate_text(self.host_version, "host_version").lower())
        object.__setattr__(self, "platform", _validate_text(self.platform, "platform").lower())
        object.__setattr__(self, "limitation", _validate_optional_text(self.limitation, "limitation"))
        object.__setattr__(self, "alternative_tool", _validate_optional_text(self.alternative_tool, "alternative_tool"))
        if not self.limitation and self.tier in (CapabilityTier.PARTIAL, CapabilityTier.HOST_LIMITED):
            raise ValueError(f"{self.tier.value} rules must provide a limitation")
        if self.tier == CapabilityTier.HOST_LIMITED and self.host in ("", "*"):
            raise ValueError("host_limited rules must declare a specific host")

    def matches(self, tool: str, context: HostContext) -> bool:
        """Return ``True`` when this rule applies to the tool and host."""
        if self.tool != _validate_text(tool, "tool"):
            return False
        if self.host and self.host != context.normalized_host:
            return False
        if not _version_matches(self.host_version, context.normalized_version):
            return False
        return _version_matches(self.platform, context.normalized_platform)


def _version_matches(pattern: str, value: str) -> bool:
    """Match an exact version or a trailing-``*`` prefix pattern."""
    if not pattern or pattern == "*":
        return True
    if pattern.endswith("*"):
        return value.startswith(pattern[:-1])
    return value == pattern


@dataclass(frozen=True)
class CapabilityAssessment:
    """Resolved capability of a tool in a concrete host context."""

    tool: str
    host: str
    tier: CapabilityTier | str
    host_version: str = ""
    platform: str = ""
    limitation: str | None = None
    alternative_tool: str | None = None

    def __post_init__(self) -> None:
        object.__setattr__(self, "tool", _validate_text(self.tool, "CapabilityAssessment.tool"))
        if not self.tool:
            raise ValueError("CapabilityAssessment.tool must be a non-empty string")
        object.__setattr__(self, "host", _validate_text(self.host, "CapabilityAssessment.host"))
        if not self.host:
            raise ValueError("CapabilityAssessment.host must be a non-empty string")
        object.__setattr__(self, "tier", parse_capability_tier(self.tier))
        object.__setattr__(self, "host_version", _validate_text(self.host_version, "host_version"))
        object.__setattr__(self, "platform", _validate_text(self.platform, "platform"))
        object.__setattr__(self, "limitation", _validate_optional_text(self.limitation, "limitation"))
        object.__setattr__(self, "alternative_tool", _validate_optional_text(self.alternative_tool, "alternative_tool"))

    @property
    def is_unverified(self) -> bool:
        """``True`` unless the tier is ``verified``."""
        return self.tier is not CapabilityTier.VERIFIED

    def to_dict(self) -> dict[str, Any]:
        """Render a JSON-compatible machine-readable declaration."""
        payload: dict[str, Any] = {
            "tool": self.tool,
            "host": self.host,
            "host_version": self.host_version,
            "platform": self.platform,
            "tier": self.tier.value,
        }
        if self.limitation is not None:
            payload["limitation"] = self.limitation
        if self.alternative_tool is not None:
            payload["alternative_tool"] = self.alternative_tool
        return payload

    def error_payload(self, *, message: str | None = None) -> dict[str, Any]:
        """Return the honest capability error for a ``host_limited`` tool.

        This is the same payload as :func:`build_host_limited_error`, so callers
        holding an assessment do not need to pass the context again. Raises
        ``ValueError`` for any other tier so an unverified tool cannot be
        reported as host-limited.
        """
        if self.tier is not CapabilityTier.HOST_LIMITED:
            raise ValueError(f"error_payload is only valid for host_limited assessments, got {self.tier.value!r}")
        return build_host_limited_error(
            self.tool,
            self.host,
            limitation=self.limitation,
            alternative_tool=self.alternative_tool,
            host_version=self.host_version,
            platform=self.platform,
            message=message,
        )


def build_host_limited_error(
    tool: str,
    host: str,
    *,
    limitation: str | None = None,
    alternative_tool: str | None = None,
    host_version: str = "",
    platform: str = "",
    message: str | None = None,
) -> dict[str, Any]:
    """Build the canonical error payload for a host-limited tool.

    The payload always carries ``success=False``, a stable ``error`` code,
    a non-empty ``limitation`` explanation and context describing the tool and
    host. It never raises ``NotImplementedError`` and never reports success.
    """
    tool = _validate_text(tool, "tool")
    if not tool:
        raise ValueError("tool must be a non-empty string")
    host = _validate_text(host, "host")
    if not host:
        raise ValueError("host must be a non-empty string")
    host_version = _validate_text(host_version, "host_version")
    platform = _validate_text(platform, "platform")
    explanation = _validate_optional_text(limitation, "limitation")
    alternative = _validate_optional_text(alternative_tool, "alternative_tool")
    text = _validate_optional_text(message, "message")
    if not explanation:
        explanation = "This tool is not available on this host because of host API limitations."

    payload: dict[str, Any] = {
        "success": False,
        "error": CAPABILITY_TIER_ERROR_CODE,
        "message": text or f"{tool} is host_limited on {host}: {explanation}",
        "context": {
            "capability_tier": CapabilityTier.HOST_LIMITED.value,
            "tool": tool,
            "host": host,
            "host_version": host_version,
            "platform": platform,
            "limitation": explanation,
        },
    }
    if alternative:
        payload["context"]["alternative_tool"] = alternative
        payload["prompt"] = f"Try `{alternative}` instead."
    else:
        payload["prompt"] = f"Remove the {tool} call on {host} or pick another tool supported by this host version."
    return payload


class ToolCapabilityRegistry:
    """In-memory registry of tool capability declarations.

    Rules are evaluated in registration order; the first matching rule wins.
    Tools with no matching rule resolve deterministically to ``untested``.
    """

    def __init__(self, rules: Iterable[ToolCapabilityRule] = ()) -> None:
        self._rules: list[ToolCapabilityRule] = []
        for rule in rules:
            self.register(rule)

    def register(self, rule: ToolCapabilityRule) -> ToolCapabilityRule:
        """Add a rule, validating its contract before insertion."""
        if not isinstance(rule, ToolCapabilityRule):
            raise TypeError("rule must be a ToolCapabilityRule")
        self._rules.append(rule)
        return rule

    def assess(self, tool: str, context: HostContext) -> CapabilityAssessment:
        """Resolve the tier for ``tool`` in ``context``, defaulting to ``untested``."""
        tool = _validate_text(tool, "tool")
        if not tool:
            raise ValueError("tool must be a non-empty string")
        if not isinstance(context, HostContext):
            raise TypeError("context must be a HostContext")
        for rule in self._rules:
            if rule.matches(tool, context):
                return CapabilityAssessment(
                    tool=tool,
                    host=context.host,
                    host_version=context.version,
                    platform=context.platform,
                    tier=rule.tier,
                    limitation=rule.limitation,
                    alternative_tool=rule.alternative_tool,
                )
        return CapabilityAssessment(
            tool=tool,
            host=context.host,
            host_version=context.version,
            platform=context.platform,
            tier=CapabilityTier.UNTESTED,
        )

    def grade(
        self,
        tool: str,
        host: str,
        version: str = "",
        platform: str = "",
    ) -> CapabilityAssessment:
        """Build a host context and resolve the tier for ``tool``."""
        return self.assess(tool, HostContext(host=host, version=version, platform=platform))

    def declarations(self, context: HostContext) -> dict[str, Any]:
        """Return a JSON-compatible host/tool capability declaration snapshot."""
        if not isinstance(context, HostContext):
            raise TypeError("context must be a HostContext")
        tools = sorted({rule.tool for rule in self._rules if rule.matches(rule.tool, context)})
        assessments = {tool: self.assess(tool, context).to_dict() for tool in tools}
        return {
            "host": context.host,
            "host_version": context.version,
            "platform": context.platform,
            "tools": assessments,
        }

    def __len__(self) -> int:
        return len(self._rules)
