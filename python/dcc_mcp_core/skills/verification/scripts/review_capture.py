"""verification__review_capture entry point (issue #2263)."""

from __future__ import annotations

from typing import Any
from typing import Dict

from _common import existing_file
from _common import load_json_object
from _common import read_image_rgb
from _common import read_params
from _common import run_tool
from _common import success

from dcc_mcp_core.verification import classify_image_stats
from dcc_mcp_core.verification import compute_image_stats
from dcc_mcp_core.verification import review_capture as _review
from dcc_mcp_core.verification import validate_scene_vs_spec as _validate_scene


def review_capture(
    input_path: Any = None,
    spec: Any = None,
    spec_path: Any = None,
    scene: Any = None,
    scene_path: Any = None,
    similarity: Any = None,
    similarity_threshold: Any = None,
    views: Any = None,
) -> Dict[str, Any]:
    """Run deterministic hard/soft gates and emit advisory visual check questions.

    Hard-gate failures never produce questions; no model or network is invoked.
    """
    if spec_path and spec is None:
        spec = load_json_object(existing_file("spec_path", spec_path))
    if scene_path and scene is None:
        scene = load_json_object(existing_file("scene_path", scene_path))
    if input_path is not None:
        rgb = read_image_rgb(existing_file("input_path", input_path))
        width, height, pixels = rgb
        flags = classify_image_stats(compute_image_stats(width, height, pixels))
    else:
        flags = None
    if flags is None:
        raise ValueError("input_path is required for deterministic image gating")
    if spec is None:
        raise ValueError("spec (or spec_path) is required with a required_parts list")
    if "parts" in spec:
        raise ValueError("spec.parts is not supported; declare parts in spec.required_parts")
    if "required_parts" not in spec:
        raise ValueError("spec.required_parts is required for deterministic scene and visual gating")

    spec_result = None
    if scene is not None:
        spec_result = _validate_scene(scene, spec).to_dict()
    kwargs: Dict[str, Any] = {"flags": flags, "spec": spec, "spec_result": spec_result}
    if similarity is not None:
        kwargs["similarity"] = float(similarity)
    if similarity_threshold is not None:
        kwargs["similarity_threshold"] = float(similarity_threshold)
    if views is not None:
        kwargs["views"] = views
    result = _review(**kwargs)
    payload = result.to_dict()
    if result.status == "hard_reject":
        message = "Deterministic hard gate rejected the capture; no visual review questions were generated."
    elif result.status == "needs_review":
        message = f"Soft gate triggered {len(result.questions)} advisory visual check question(s)."
    else:
        message = "Deterministic gates passed; no visual review needed."
    return success(message, result=payload)


def main(**params: Any) -> Dict[str, Any]:
    """Run the review_capture tool."""
    return run_tool(review_capture, params)


if "__mcp_params__" in globals():
    __mcp_result__ = main(**globals()["__mcp_params__"])

if __name__ == "__main__":
    from _common import emit

    emit(main(**read_params()))
