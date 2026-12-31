"""Property-based and table-driven pilot tests for MCP naming validators.

Demonstrates the ``hypothesis`` + ``pytest.mark.parametrize`` three-path
convention (positive, negative/boundary, and exception verification).
Table-driven tests always run (including Python 3.7); property-based tests
skip cleanly when ``hypothesis`` is not installed.
"""

from __future__ import annotations

import re

import pytest

from dcc_mcp_core import ACTION_ID_RE
from dcc_mcp_core import MAX_TOOL_NAME_LEN
from dcc_mcp_core import TOOL_NAME_RE
from dcc_mcp_core import validate_action_id
from dcc_mcp_core import validate_tool_name

_TOOL_NAME_RX = re.compile(TOOL_NAME_RE)
_ACTION_ID_RX = re.compile(ACTION_ID_RE)

_VALID_TOOL_CHARS = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-"
_VALID_SEGMENT_FIRST = "abcdefghijklmnopqrstuvwxyz"
_VALID_SEGMENT_REST = "abcdefghijklmnopqrstuvwxyz0123456789_"


@pytest.mark.parametrize(
    "value,expected_error",
    [
        ("", "empty"),
        ("a" * (MAX_TOOL_NAME_LEN + 1), "max"),
        ("bad/name", "'/'"),
        ("ns:tool", "':'"),
        ("t\u00f4ol", "non-ASCII"),
    ],
)
def test_tool_name_rejects_boundary_and_invalid_inputs(value: str, expected_error: str) -> None:
    with pytest.raises(ValueError, match=expected_error):
        validate_tool_name(value)


@pytest.mark.parametrize(
    "value,expected_error",
    [
        ("", "empty"),
        (".leading", "empty"),
        ("trailing.", "empty"),
        ("double..dot", "empty"),
        ("Scene.get", "lowercase|start"),
        ("scene.1bad", "lowercase|start"),
        ("scene-bad", "'-'"),
        ("scene.f\u00fc", "non-ASCII"),
    ],
)
def test_action_id_rejects_boundary_and_invalid_inputs(value: str, expected_error: str) -> None:
    with pytest.raises(ValueError, match=expected_error):
        validate_action_id(value)


try:
    import hypothesis
    from hypothesis import strategies as st
except ImportError:
    hypothesis = None  # type: ignore[assignment]
    st = None  # type: ignore[assignment]

if hypothesis is not None and st is not None:
    _tool_names = st.text(alphabet=_VALID_TOOL_CHARS, min_size=1, max_size=MAX_TOOL_NAME_LEN)
    _action_segment = st.builds(
        lambda first, rest: first + rest,
        st.sampled_from(_VALID_SEGMENT_FIRST),
        st.text(alphabet=_VALID_SEGMENT_REST, min_size=0, max_size=12),
    )
    _action_ids = st.lists(_action_segment, min_size=1, max_size=5).map(".".join)

    @hypothesis.given(name=_tool_names)
    @hypothesis.settings(max_examples=100, deadline=None)
    def test_valid_generated_tool_names_match_validator_and_regex(name: str) -> None:
        validate_tool_name(name)
        assert _TOOL_NAME_RX.fullmatch(name) is not None

    @hypothesis.given(
        name=st.text(alphabet=_VALID_TOOL_CHARS, min_size=MAX_TOOL_NAME_LEN + 1, max_size=MAX_TOOL_NAME_LEN + 16)
    )
    @hypothesis.settings(max_examples=50, deadline=None)
    def test_overlong_generated_tool_names_raise_value_error(name: str) -> None:
        assert _TOOL_NAME_RX.fullmatch(name) is None
        with pytest.raises(ValueError, match="max"):
            validate_tool_name(name)

    @hypothesis.given(action_id=_action_ids)
    @hypothesis.settings(max_examples=100, deadline=None)
    def test_valid_generated_action_ids_match_validator_and_regex(action_id: str) -> None:
        validate_action_id(action_id)
        assert _ACTION_ID_RX.fullmatch(action_id) is not None
else:

    @pytest.mark.skip(reason="hypothesis is not installed (Python 3.7 lane)")
    def test_naming_property_based_checks() -> None:
        """Placeholder visible in pytest output when hypothesis is unavailable."""
