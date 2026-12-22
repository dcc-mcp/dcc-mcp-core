"""verification__validate_spec_strict entry point (issue #2263)."""

from __future__ import annotations

from typing import Any
from typing import Dict

from _common import existing_file
from _common import load_json_object
from _common import read_params
from _common import success

from dcc_mcp_core.verification import validate_spec_strict as _validate


def validate_spec_strict(spec: Any = None, spec_path: Any = None) -> Dict[str, Any]:
    """Block shallow modeling specs before any scene mutation tool runs."""
    if spec_path and spec is None:
        spec = load_json_object(existing_file("spec_path", spec_path))
    result = _validate(spec)
    payload = result.to_dict()
    if result.status == "pass":
        message = "Spec satisfies the strict quality gate."
    elif result.status == "unknown":
        message = "Spec is malformed and cannot be validated."
    else:
        message = f"Spec is too shallow: {len(result.failures)} quality gate failure(s)."
    return success(message, result=payload)


def main(**params: Any) -> Dict[str, Any]:
    """Run the validate_spec_strict tool."""
    try:
        return validate_spec_strict(**params)
    except (ValueError, TypeError) as exc:
        return {
            "success": False,
            "message": str(exc),
            "prompt": "Provide a structured model-spec@1 document with parts, proportions, and materials.",
            "error": "invalid_input",
            "context": {},
        }


if "__mcp_params__" in globals():
    __mcp_result__ = main(**globals()["__mcp_params__"])

if __name__ == "__main__":
    from _common import emit

    emit(main(**read_params()))
