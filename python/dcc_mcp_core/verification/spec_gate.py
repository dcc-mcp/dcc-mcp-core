"""Strict modeling-spec gate and free-form prompt converter (issue #2263).

Two deterministic functions cover the second long-horizon roadmap item:

* :func:`validate_spec_strict` blocks scene mutation while the written spec is
  too shallow to model against — missing named parts, proportions, or
  materials are *specification* defects, not scene defects.  It returns a
  three-state verdict (``pass`` / ``fail`` / ``unknown``) and never mutates the
  scene.  Existing :func:`validate_spec_document` remains the input-schema
  check; this function adds the quality floor on top of it.
* :func:`convert_freeform_prompt` upgrades a free-form ``model X`` prompt into
  a structured spec candidate, marking every field it cannot derive as
  ``unresolved`` so that the strict gate fails closed on the result.

No tool-call blocking is interposed in the dispatch path: callers choose to
invoke the gate before mutation.  Pure Python and Python 3.7 safe.
"""

from __future__ import annotations

from dataclasses import dataclass
from dataclasses import field
import re
from typing import Any
from typing import Dict
from typing import List
from typing import Mapping
from typing import Optional
from typing import Sequence
from typing import Tuple

from dcc_mcp_core.verification.scene_spec import _as_finite_float
from dcc_mcp_core.verification.scene_spec import validate_spec_document

__all__ = [
    "SPEC_GATE_SCHEMA_VERSION",
    "SpecGateResult",
    "convert_freeform_prompt",
    "validate_spec_strict",
]

SPEC_GATE_SCHEMA_VERSION = 1
_MIN_PART_COUNT = 2
_MIN_NAME_LENGTH = 2
_MIN_PROPORTION_FIELDS = 2

_MATERIAL_HINTS = ("metal", "camo", "steel", "aluminum", "wood", "plastic", "matte", "glossy", "pbr")
_PROPORTION_WORDS = ("length", "width", "height", "span", "radius", "diameter", "long", "wide", "tall")
_MEASURE_RE = re.compile(r"\b(?P<value>\d+(?:\.\d+)?)\s*(?P<unit>m|cm|mm|ft|in|units?)\b")
_PROPORTION_WORD_RE = re.compile(r"\b(?P<name>" + "|".join(_PROPORTION_WORDS) + r")\b")
_PART_STOP_WORDS = {
    "a",
    "an",
    "the",
    "and",
    "with",
    "long",
    "wide",
    "tall",
    "high",
    "material",
    "materials",
    "metal",
    "camo",
    "steel",
    "aluminum",
    "wood",
    "plastic",
    "matte",
    "glossy",
    "pbr",
}


def _check(name: str, passed: bool, message: str, *, state: str = "fail") -> Dict[str, Any]:
    return {"name": name, "state": state if not passed else "pass", "passed": passed, "message": message}


@dataclass(frozen=True)
class SpecGateResult:
    """Typed verdict of the strict quality gate on a modeling spec."""

    status: str
    checks: Tuple[Mapping[str, Any], ...] = field(default_factory=tuple)
    failures: Tuple[str, ...] = field(default_factory=tuple)
    warnings: Tuple[str, ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        if self.status not in ("pass", "fail", "unknown"):
            raise ValueError("spec gate status must be pass, fail, or unknown")
        object.__setattr__(self, "passed", self.status == "pass")

    def to_dict(self) -> Dict[str, Any]:
        return {
            "schema_version": SPEC_GATE_SCHEMA_VERSION,
            "status": self.status,
            "passed": self.passed,
            "checks": [dict(check) for check in self.checks],
            "failures": list(self.failures),
            "warnings": list(self.warnings),
        }


def _validate_proportions(proportions: Any) -> Tuple[List[Dict[str, Any]], List[str]]:
    errors: List[str] = []
    if proportions is None:
        return [], ["spec.proportions is required for strict quality"]
    if not isinstance(proportions, Mapping):
        return [], ["spec.proportions must be a mapping of named numeric measures"]
    entries: List[Dict[str, Any]] = []
    for name, value in sorted(proportions.items()):
        if not isinstance(name, str) or not name.strip():
            errors.append("spec.proportions contains a blank measure name")
            continue
        number = _as_finite_float(value)
        if number is None:
            errors.append(f"spec.proportions.{name} must be a finite number")
            continue
        if number <= 0:
            errors.append(f"spec.proportions.{name} must be positive")
            continue
        entries.append({"name": name, "value": number})
    if len(entries) < _MIN_PROPORTION_FIELDS:
        errors.append(f"spec.proportions must declare at least {_MIN_PROPORTION_FIELDS} positive measures")
    return entries, errors


def _validate_materials(spec: Mapping[str, Any], parts: Sequence[str]) -> Tuple[List[str], List[str], List[str]]:
    errors: List[str] = []
    warnings: List[str] = []
    materials = spec.get("materials")
    if materials is None:
        return [], ["spec.materials is required for strict quality"], warnings
    if not isinstance(materials, Mapping):
        return [], ["spec.materials must map part names to material names"], warnings
    names: List[str] = []
    for part in parts:
        assigned = materials.get(part)
        if not isinstance(assigned, str) or not assigned.strip():
            errors.append(f"spec.materials.{part} must name a material")
        else:
            names.append(assigned)
    unknown_parts = sorted(set(materials).difference(parts))
    if unknown_parts:
        warnings.append("spec.materials assigns materials to undeclared parts: " + ", ".join(unknown_parts))
    return names, errors, warnings


def validate_spec_strict(spec: Any) -> SpecGateResult:
    """Validate a strict ``model-spec@2`` quality floor before scene mutation.

    The gate requires schema-valid input plus named parts (at least two),
    positive numeric proportions (at least two measures), and a material
    assignment for every declared part.  An unknown or malformed spec fails
    closed with status ``unknown`` rather than ``pass``.
    """
    checks: List[Dict[str, Any]] = []
    failures: List[str] = []
    warnings: List[str] = []

    try:
        validate_spec_document(spec)
    except (TypeError, ValueError) as exc:
        return SpecGateResult(
            status="unknown",
            checks=(_check("spec_schema", False, str(exc)),),
            failures=(str(exc),),
        )
    checks.append(_check("spec_schema", True, "model-spec@2 document is valid"))
    assert isinstance(spec, Mapping)

    parts = spec.get("required_parts")
    if not isinstance(parts, list) or len(parts) < _MIN_PART_COUNT:
        failures.append(f"spec.required_parts must declare at least {_MIN_PART_COUNT} named parts")
    elif any(not isinstance(part, str) or len(part.strip()) < _MIN_NAME_LENGTH for part in parts):
        failures.append("spec.required_parts must use descriptive part names")
    elif len(set(parts)) != len(parts):
        failures.append("spec.required_parts must not contain duplicate names")
    parts_errors = [failure for failure in failures if "required_parts" in failure]
    checks.append(
        _check(
            "parts_detail",
            not parts_errors,
            f"at least {_MIN_PART_COUNT} named parts are required",
        )
    )

    _, proportion_errors = _validate_proportions(spec.get("proportions"))
    failures.extend(proportion_errors)
    checks.append(_check("proportions", not proportion_errors, "at least two positive numeric measures are required"))

    material_names, material_errors, material_warnings = _validate_materials(spec, parts or [])
    failures.extend(material_errors)
    warnings.extend(material_warnings)
    checks.append(
        _check(
            "materials",
            not material_errors,
            "every declared part must name a material",
        )
    )
    if material_names and len(set(material_names)) == 1:
        warnings.append("spec.materials assigns the same material to every part")

    status = "pass" if not failures else "fail"
    return SpecGateResult(status=status, checks=tuple(checks), failures=tuple(failures), warnings=tuple(warnings))


def _trim_alnum(token: str) -> str:
    """Trim leading/trailing non-alphanumeric characters in linear time."""
    start = 0
    end = len(token)
    while start < end and not token[start].isalnum():
        start += 1
    while end > start and not token[end - 1].isalnum():
        end -= 1
    return token[start:end]


def _extract_parts(prompt: str) -> List[str]:
    """Extract plausible part names from an explicit ``with <a>, <b>`` clause."""
    match = re.search(r"\b(?:with|having|composed of|consisting of)\s+([^.;]+)", prompt, re.IGNORECASE)
    if not match:
        return []
    clause = re.sub(r"\b\d+(?:\.\d+)?\s*(?:m|cm|mm|ft|in|units?)\b", " ", match.group(1), flags=re.IGNORECASE)
    tokens = re.split(r",|\band\b|&", clause, flags=re.IGNORECASE)
    parts: List[str] = []
    for token in tokens:
        cleaned = _trim_alnum(token.strip().lower())
        cleaned = re.sub(r"\s+", "_", cleaned)
        words = [word for word in cleaned.split("_") if word not in _PART_STOP_WORDS]
        cleaned = "_".join(words)
        if cleaned and len(cleaned) >= _MIN_NAME_LENGTH and cleaned not in parts:
            parts.append(cleaned)
    return parts[:8]


def convert_freeform_prompt(prompt: Any) -> Dict[str, Any]:
    """Convert a free-form modeling prompt into a structured spec candidate.

    The output always carries ``unresolved`` fields for every value that could
    not be derived deterministically from the prompt.  Passing this candidate
    to :func:`validate_spec_strict` must fail closed until a human or model
    resolves those fields.  ``spec.parts`` (not ``required_parts``) is used for
    the candidate's part list so the strict gate cannot mistake a prompt
    fragment for a verified spec.
    """
    if not isinstance(prompt, str) or len(prompt.strip()) < _MIN_NAME_LENGTH:
        raise ValueError("prompt must be a non-empty descriptive string")
    text = prompt.strip()
    head = text.split(".", 1)[0]
    head = re.split(r"\b(?:with|having|composed of|consisting of)\b", head, maxsplit=1, flags=re.IGNORECASE)[0]
    subject_match = re.search(
        r"\b(?:model|build|create|make)\s+(?:(?:a|an|the)\s+)?([A-Za-z0-9][A-Za-z0-9 _-]{1,60})",
        head,
        re.IGNORECASE,
    )
    subject = re.sub(r"[^A-Za-z0-9 _-]", "", subject_match.group(1)).strip().lower() if subject_match else ""
    parts = _extract_parts(text)
    proportions: Dict[str, Optional[float]] = {}
    for measure_index, match in enumerate(_MEASURE_RE.finditer(text), start=1):
        proportions[f"measure_{measure_index}_{match.group('unit').lower()}"] = float(match.group("value"))
    for match in _PROPORTION_WORD_RE.finditer(text):
        proportions.setdefault(match.group("name").lower(), None)
    materials = {hint: hint for hint in _MATERIAL_HINTS if re.search(r"\b" + hint + r"\b", text, re.IGNORECASE)}
    unresolved = ["proportions", "materials", "checks"]
    if not parts:
        unresolved.insert(0, "parts")
    return {
        "prompt": text,
        "subject": subject,
        "parts": parts,
        "proportions": proportions,
        "materials": materials,
        "unresolved": unresolved,
        "strict_gate_passed": False,
    }
