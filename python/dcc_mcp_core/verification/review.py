"""Deterministic hard/soft gates and VLM question generation (issue #2263).

Visual question-based review (CADCodeVerify-style) is deliberately split into
a deterministic part and an advisory part:

* Hard gates run first on scalar image statistics and the scene-vs-spec
  verdict.  A hard-gate failure returns ``hard_reject`` and produces **no**
  questions, so a model is never consulted for a frame that is already known
  to be blank, near-black, uniform, or missing required geometry.
* Soft near-threshold signals (low contrast or low similarity to a reference)
  generate binary yes/no check questions for fixed camera views.  Those
  questions are *instructions for an external reviewer*, not verdicts: this
  module performs no model call, no network access, and no scene mutation.

Behaviour (rigs, constraints, simulation, animation) cannot be verified from
screenshots.  Programmatic state export and assertions remain the authority
for that defect class; a question about behaviour is refused here.

Pure Python, standard-library only, and import-safe on Python 3.7 so it ships
in the ``py37-lite`` wheel.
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

from dcc_mcp_core.verification.image_stats import ImageStatsFlags
from dcc_mcp_core.verification.image_stats import classify_image_stats
from dcc_mcp_core.verification.pixel_metrics import ssim

__all__ = [
    "DEFAULT_SIMILARITY_THRESHOLD",
    "REVIEW_VIEWS",
    "ReviewQuestion",
    "ReviewVerdict",
    "build_review_questions",
    "evaluate_deterministic_gates",
    "review_capture",
    "validate_review_spec",
]

REVIEW_VIEWS: Tuple[str, ...] = ("front", "side", "top", "three_quarter")
DEFAULT_SIMILARITY_THRESHOLD = 0.95
_MIN_VIEW_QUESTION_LENGTH = 12
_BEHAVIOUR_KEYWORDS: Tuple[str, ...] = ("rig", "constraint", "simulation", "animation", "animate", "simulate")

_SOFT_QUESTION_TEMPLATES: Dict[str, str] = {
    "low_contrast": "Does this {view} view show distinguishable silhouette and surface detail instead of a flat frame?",
    "low_similarity": "Does this {view} view match the reference silhouette, proportions, and major parts?",
}


def _check(name: str, passed: bool, expected: Any = None, actual: Any = None) -> Dict[str, Any]:
    return {"name": name, "passed": passed, "expected": expected, "actual": actual}


@dataclass(frozen=True)
class ReviewQuestion:
    """One binary yes/no visual check for a fixed camera angle."""

    view: str
    question: str
    signal: str

    def to_dict(self) -> Dict[str, Any]:
        return {"view": self.view, "question": self.question, "signal": self.signal}


@dataclass(frozen=True)
class ReviewVerdict:
    """Result of deterministic gating plus any advisory review questions."""

    status: str
    flags: ImageStatsFlags
    checks: Tuple[Mapping[str, Any], ...] = field(default_factory=tuple)
    questions: Tuple[ReviewQuestion, ...] = field(default_factory=tuple)
    spec_passed: Optional[bool] = None
    similarity: Optional[float] = None

    def __post_init__(self) -> None:
        if self.status not in ("hard_reject", "needs_review", "accept"):
            raise ValueError("review status must be hard_reject, needs_review, or accept")

    @property
    def authority(self) -> str:
        """Deterministic gates are authoritative; questions are advisory only."""
        return "deterministic_hard_gate" if self.status == "hard_reject" else "advisory"

    def to_dict(self) -> Dict[str, Any]:
        return {
            "status": self.status,
            "authority": self.authority,
            "flags": self.flags.to_dict(),
            "checks": [dict(check) for check in self.checks],
            "questions": [question.to_dict() for question in self.questions],
            "spec_passed": self.spec_passed,
            "similarity": self.similarity,
        }


def _as_flags(flags: Any) -> ImageStatsFlags:
    """Accept an ``ImageStatsFlags`` instance or a mapping from ``to_dict``."""
    if isinstance(flags, ImageStatsFlags):
        return flags
    if isinstance(flags, Mapping):
        names = (
            "is_white",
            "is_near_black",
            "is_low_contrast",
            "is_uniform",
            "is_blank",
            "is_linear_candidate",
        )
        if all(isinstance(flags.get(name), bool) for name in names):
            return ImageStatsFlags(**{name: bool(flags[name]) for name in names})
    raise TypeError("flags must be ImageStatsFlags or its to_dict() mapping")


def _view_list(views: Optional[Sequence[str]]) -> Tuple[str, ...]:
    if views is None:
        return REVIEW_VIEWS
    selected = tuple(views)
    if not selected:
        raise ValueError("views must contain at least one fixed camera angle")
    if any(not isinstance(view, str) or not view.strip() for view in selected):
        raise ValueError("views must contain non-empty camera angle names")
    if len(selected) != len(set(selected)):
        raise ValueError("views must not contain duplicates")
    return selected


def _validate_binary_question(question: str) -> str:
    if not isinstance(question, str) or len(question.strip()) < _MIN_VIEW_QUESTION_LENGTH:
        raise ValueError("each check question must be a descriptive string")
    if "?" not in question:
        raise ValueError("each check question must be answerable yes/no with a question mark")
    return question.strip()


def validate_review_spec(spec: Any) -> Tuple[str, ...]:
    """Validate the structural contract shared by every review entry point.

    ``spec`` must be a mapping with a non-empty ``required_parts`` list of named
    parts; free-form prompts (or a legacy ``parts`` list) are refused so a vague
    spec cannot produce unfalsifiable checks.  Behaviour keywords (rig,
    constraint, simulation, animation) are refused because screenshot review
    cannot verify behaviour.
    """
    if not isinstance(spec, Mapping):
        raise TypeError("spec must be a mapping with a required_parts list")
    if "parts" in spec:
        raise ValueError("spec.parts is not supported; declare parts in spec.required_parts")
    parts = spec.get("required_parts")
    if not isinstance(parts, Sequence) or isinstance(parts, (str, bytes)) or not parts:
        raise ValueError("spec.required_parts must be a non-empty list of named parts")
    if any(not isinstance(part, str) or not part.strip() for part in parts):
        raise ValueError("spec.required_parts must contain non-empty part names")

    def _flatten(value: Any) -> List[str]:
        if isinstance(value, Mapping):
            return [part for key in value for part in ([str(key)] if isinstance(key, str) else [])] + [
                part for item in value.values() for part in _flatten(item)
            ]
        if isinstance(value, (list, tuple)):
            return [part for item in value for part in _flatten(item)]
        return [str(value)] if isinstance(value, str) else []

    spec_text = " ".join(_flatten(spec)).lower()
    for keyword in _BEHAVIOUR_KEYWORDS:
        # Allow ordinary directional names such as "right_wing"; reject the
        # behaviour term as a standalone word or with an underscore/inflection.
        pattern = r"(?<![a-z0-9])" + re.escape(keyword) + r"(?:[_-]\w*|(?:s|ed|ing|ging|ger)?\b)"
        if re.search(pattern, spec_text):
            raise ValueError(f"behaviour claims such as {keyword!r} cannot be verified by screenshot review")
    return tuple(parts)


def build_review_questions(
    spec: Any,
    *,
    views: Optional[Sequence[str]] = None,
    signals: Sequence[str] = (),
) -> Tuple[ReviewQuestion, ...]:
    """Generate binary yes/no visual check questions from a modeling spec.

    ``spec`` is validated by :func:`validate_review_spec` before questions are
    generated.  ``signals`` names the soft deterministic triggers that admitted
    the review (for example ``low_contrast`` or ``low_similarity``).  Each
    signal must have a template; hard-gate signals are rejected here.
    """
    parts = validate_review_spec(spec)
    selected_views = _view_list(views)
    signal_list = tuple(signals)
    if not signal_list:
        raise ValueError("at least one soft signal is required to justify visual review")
    unknown = sorted(set(signal_list).difference(_SOFT_QUESTION_TEMPLATES))
    if unknown:
        raise ValueError(f"unsupported or hard-gate review signals: {', '.join(unknown)}")

    questions: List[ReviewQuestion] = []
    for view in selected_views:
        for signal in signal_list:
            template = _SOFT_QUESTION_TEMPLATES[signal]
            questions.append(ReviewQuestion(view, _validate_binary_question(template.format(view=view)), signal))
    part_list = ", ".join(parts)
    for view in selected_views:
        prompt = (
            f"In the {view} view, are all spec parts visible and plausibly proportioned "
            f"({part_list}) with no missing or detached part?"
        )
        questions.append(ReviewQuestion(view, _validate_binary_question(prompt), "spec_parts"))
    return tuple(questions)


def evaluate_deterministic_gates(
    flags: Any,
    *,
    spec_result: Any = None,
    similarity: Optional[float] = None,
    similarity_threshold: float = DEFAULT_SIMILARITY_THRESHOLD,
) -> ReviewVerdict:
    """Classify deterministic evidence before any visual question is asked.

    ``spec_result`` is an optional result mapping from
    :func:`validate_scene_vs_spec` (``{"status": "pass"|"fail"|"unknown"}``).
    ``unknown`` spec evidence is a hard reject: an unverifiable scene cannot
    be rescued by a screenshot.
    """
    parsed_flags = _as_flags(flags)
    if isinstance(similarity_threshold, bool) or not isinstance(similarity_threshold, (int, float)):
        raise ValueError("similarity_threshold must be a number")
    if not 0.0 <= float(similarity_threshold) <= 1.0:
        raise ValueError("similarity_threshold must be between 0 and 1")
    if similarity is not None and (
        isinstance(similarity, bool) or not isinstance(similarity, (int, float)) or not 0.0 <= float(similarity) <= 1.0
    ):
        raise ValueError("similarity must be a number between 0 and 1")

    spec_passed: Optional[bool] = None
    if spec_result is not None:
        if not isinstance(spec_result, Mapping):
            raise TypeError("spec_result must be a mapping")
        status = spec_result.get("status")
        if status not in ("pass", "fail", "unknown"):
            raise ValueError("spec_result.status must be pass, fail, or unknown")
        spec_passed = status == "pass"

    checks = [
        _check("not_blank", not parsed_flags.is_blank, False, parsed_flags.is_blank),
        _check("not_white", not parsed_flags.is_white, False, parsed_flags.is_white),
        _check("not_near_black", not parsed_flags.is_near_black, False, parsed_flags.is_near_black),
        _check("not_uniform", not parsed_flags.is_uniform, False, parsed_flags.is_uniform),
    ]
    if spec_passed is not None:
        checks.append(_check("scene_spec", spec_passed, True, spec_passed))

    soft_signals = []
    if parsed_flags.is_low_contrast:
        soft_signals.append("low_contrast")
    if similarity is not None:
        similarity_passed = float(similarity) >= float(similarity_threshold)
        checks.append(
            _check(
                "reference_similarity",
                similarity_passed,
                f">={similarity_threshold}",
                round(float(similarity), 6),
            )
        )
        if not similarity_passed:
            soft_signals.append("low_similarity")

    hard_check_names = {"not_blank", "not_white", "not_near_black", "not_uniform", "scene_spec"}
    hard_failed = any(not check["passed"] for check in checks if check["name"] in hard_check_names)
    status = "hard_reject" if hard_failed else ("needs_review" if soft_signals else "accept")
    return ReviewVerdict(
        status=status,
        flags=parsed_flags,
        checks=tuple(checks),
        spec_passed=spec_passed,
        similarity=round(float(similarity), 6) if similarity is not None else None,
    )


def review_capture(
    *,
    flags: Any,
    spec: Any,
    spec_result: Any = None,
    similarity: Optional[float] = None,
    similarity_threshold: float = DEFAULT_SIMILARITY_THRESHOLD,
    views: Optional[Sequence[str]] = None,
) -> ReviewVerdict:
    """Run deterministic gates first, then generate advisory questions if soft-gated.

    Hard-gate failures and clean passes produce no questions.  Soft
    near-threshold failures produce binary yes/no questions anchored to the
    spec and to fixed camera views; their verdict remains advisory.
    """
    validate_review_spec(spec)
    verdict = evaluate_deterministic_gates(
        flags,
        spec_result=spec_result,
        similarity=similarity,
        similarity_threshold=similarity_threshold,
    )
    if verdict.status != "needs_review":
        return verdict
    signals: List[str] = []
    if verdict.flags.is_low_contrast:
        signals.append("low_contrast")
    if similarity is not None and float(similarity) < float(similarity_threshold):
        signals.append("low_similarity")
    questions = build_review_questions(spec, views=views, signals=tuple(signals))
    return ReviewVerdict(
        status=verdict.status,
        flags=verdict.flags,
        checks=verdict.checks,
        questions=questions,
        spec_passed=verdict.spec_passed,
        similarity=verdict.similarity,
    )


def reference_similarity(first: Sequence[float], second: Sequence[float], width: int, height: int) -> float:
    """Compute deterministic SSIM in ``[0, 1]`` for the soft similarity gate."""
    return max(0.0, min(1.0, float(ssim(first, second, width, height))))


def classify_flags(stats: Any, *, thresholds: Any = None) -> ImageStatsFlags:
    """Classify computed image statistics into bad-frame flags."""
    return classify_image_stats(stats, thresholds=thresholds)
