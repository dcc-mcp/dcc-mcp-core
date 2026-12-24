"""Regression tests for deterministic review gating and advisory questions (#2263)."""

from __future__ import annotations

import pytest

from dcc_mcp_core import DISAGREEMENT_LEDGER_SCHEMA_VERSION
from dcc_mcp_core import REVIEW_VIEWS
from dcc_mcp_core import REVIEWER_ADVISORY
from dcc_mcp_core import DisagreementLedger
from dcc_mcp_core import DisagreementRecord
from dcc_mcp_core import build_review_questions
from dcc_mcp_core import classify_image_stats
from dcc_mcp_core import compute_image_stats
from dcc_mcp_core import digest_evidence
from dcc_mcp_core import evaluate_deterministic_gates
from dcc_mcp_core import review_capture
from dcc_mcp_core.verification.review import reference_similarity

SPEC = {"required_parts": ["body", "rotor_main", "tail_boom"], "checks": ["parts"]}


def _flags(**overrides):
    values = {
        "is_white": False,
        "is_near_black": False,
        "is_low_contrast": False,
        "is_uniform": False,
        "is_blank": False,
        "is_linear_candidate": False,
    }
    values.update(overrides)
    return values


def _checkerboard(value: int = 255) -> bytes:
    pixels = bytearray()
    for y in range(8):
        for x in range(8):
            level = value if (x + y) % 2 == 0 else 0
            pixels.extend((level, level, level))
    return bytes(pixels)


def test_hard_gate_failure_never_generates_questions() -> None:
    for flags in (
        _flags(is_blank=True, is_uniform=True),
        _flags(is_white=True),
        _flags(is_near_black=True),
        _flags(is_uniform=True),
    ):
        verdict = review_capture(flags=flags, spec=SPEC, spec_result={"status": "pass"})
        assert verdict.status == "hard_reject"
        assert verdict.authority == "deterministic_hard_gate"
        assert verdict.questions == ()
        assert verdict.to_dict()["questions"] == []

    scene_reject = review_capture(flags=_flags(), spec=SPEC, spec_result={"status": "fail"})
    unknown_reject = review_capture(flags=_flags(), spec=SPEC, spec_result={"status": "unknown"})
    assert scene_reject.status == "hard_reject" and scene_reject.questions == ()
    assert unknown_reject.status == "hard_reject" and unknown_reject.questions == ()


def test_soft_gates_generate_binary_questions_for_fixed_views() -> None:
    verdict = review_capture(
        flags=_flags(is_low_contrast=True),
        spec=SPEC,
        spec_result={"status": "pass"},
        similarity=0.6,
        views=("front", "three_quarter"),
    )
    assert verdict.status == "needs_review"
    assert verdict.authority == "advisory"
    assert len(verdict.questions) == 6
    assert {question.view for question in verdict.questions} == {"front", "three_quarter"}
    assert {question.signal for question in verdict.questions} == {
        "low_contrast",
        "low_similarity",
        "spec_parts",
    }
    assert all(question.question.endswith("?") for question in verdict.questions)
    assert all("body" in question.question or "view" in question.question for question in verdict.questions)
    assert (
        verdict.to_dict()
        == review_capture(
            flags=_flags(is_low_contrast=True),
            spec=SPEC,
            spec_result={"status": "pass"},
            similarity=0.6,
            views=("front", "three_quarter"),
        ).to_dict()
    )


def test_clean_capture_has_no_questions() -> None:
    verdict = review_capture(flags=_flags(), spec=SPEC, spec_result={"status": "pass"}, similarity=0.99)
    assert verdict.status == "accept"
    assert verdict.questions == ()


def test_real_image_stats_flags_flow_through_gates() -> None:
    blank = classify_image_stats(compute_image_stats(8, 8, bytes(8 * 8 * 3)))
    white = classify_image_stats(compute_image_stats(8, 8, bytes([255]) * (8 * 8 * 3)))
    checker = classify_image_stats(compute_image_stats(8, 8, _checkerboard()))
    assert review_capture(flags=blank, spec=SPEC).status == "hard_reject"
    assert review_capture(flags=white, spec=SPEC).status == "hard_reject"
    assert review_capture(flags=checker, spec=SPEC, spec_result={"status": "pass"}).status == "accept"
    assert review_capture(flags=checker.to_dict(), spec=SPEC, spec_result={"status": "pass"}).status == "accept"


def test_question_generation_rejects_shallow_specs_and_behaviour_claims() -> None:
    with pytest.raises(ValueError, match="required_parts"):
        build_review_questions({"required_parts": []}, signals=("low_contrast",))
    with pytest.raises(ValueError, match="required_parts"):
        build_review_questions({"parts": ["body"]}, signals=("low_contrast",))
    with pytest.raises(ValueError, match="hard-gate"):
        build_review_questions(SPEC, signals=("is_blank",))
    with pytest.raises(ValueError, match="duplicate"):
        build_review_questions(SPEC, views=("front", "front"), signals=("low_contrast",))
    for keyword in ("rig", "constraint", "simulation", "animation"):
        with pytest.raises(ValueError, match="behaviour claims"):
            build_review_questions(
                {"required_parts": ["body", f"{keyword}_part"], "checks": ["parts"]},
                signals=("low_contrast",),
            )
        with pytest.raises(ValueError, match="behaviour claims"):
            build_review_questions(
                dict(SPEC, notes=f"verify the {keyword} visually"),
                signals=("low_contrast",),
            )
    assert len(build_review_questions(SPEC, signals=("low_contrast",))) == len(REVIEW_VIEWS) * 2


def test_right_side_part_names_are_not_behaviour_claims() -> None:
    spec = {"required_parts": ["body", "right_wing", "left_wing"], "checks": ["parts"]}
    assert len(build_review_questions(spec, signals=("low_contrast",))) == len(REVIEW_VIEWS) * 2
    with pytest.raises(ValueError, match="behaviour claims"):
        build_review_questions(dict(spec, required_parts=["body", "rig_part"]), signals=("low_contrast",))
    with pytest.raises(ValueError, match="behaviour claims"):
        build_review_questions(dict(spec, notes="verify the rigging"), signals=("low_contrast",))


def test_review_capture_validates_spec_even_on_clean_pass() -> None:
    checker = classify_image_stats(compute_image_stats(8, 8, _checkerboard()))
    with pytest.raises(ValueError, match="required_parts"):
        review_capture(flags=checker, spec={"checks": ["parts"], "required_parts": []}, spec_result={"status": "pass"})


def test_gate_validation_rejects_invalid_thresholds() -> None:
    with pytest.raises(ValueError, match="similarity"):
        evaluate_deterministic_gates(_flags(), similarity=1.5)
    with pytest.raises(ValueError, match=r"spec_result\.status"):
        evaluate_deterministic_gates(_flags(), spec_result={"status": "maybe"})


def test_disagreement_ledger_is_falsifiable_and_advisory_only() -> None:
    ledger = DisagreementLedger()
    evidence = {"case_id": "core-scene-spec", "view": "front", "stats": {"mean_luma": 0.4}}
    ledger = ledger.record(
        case_id="core-scene-spec",
        deterministic_verdict="fail",
        advisory_verdict="pass",
        reviewer="vlm-advisor",
        evidence=evidence,
        reason="silhouette plausible",
    )
    assert len(ledger.records) == 1
    assert ledger.records[0].evidence_digest == digest_evidence(evidence)
    assert ledger.to_dict()["authority"] == REVIEWER_ADVISORY
    assert ledger.to_dict()["schema_version"] == DISAGREEMENT_LEDGER_SCHEMA_VERSION
    assert ledger.dumps() == ledger.dumps()

    no_change = ledger.record(
        case_id="core-scene-spec",
        deterministic_verdict="pass",
        advisory_verdict="pass",
        reviewer="vlm-advisor",
        evidence=evidence,
    )
    assert no_change == ledger
    duplicate = ledger.record(
        case_id="core-scene-spec",
        deterministic_verdict="fail",
        advisory_verdict="pass",
        reviewer="vlm-advisor",
        evidence=evidence,
    )
    assert duplicate == ledger

    with pytest.raises(ValueError, match="hard-gate"):
        ledger.record(
            case_id="defect-blank-capture",
            deterministic_verdict="fail",
            advisory_verdict="pass",
            reviewer="vlm-advisor",
            evidence=evidence,
            hard_reject=True,
        )

    with pytest.raises(ValueError, match="hex digest"):
        DisagreementRecord("case", "fail", "pass", "reviewer", "z" * 64)


def test_reference_similarity_stays_within_unit_range() -> None:
    first = [0.0] * 32 + [255.0] * 32
    second = [255.0] * 32 + [0.0] * 32
    similarity = reference_similarity(first, second, 8, 8)
    assert 0.0 <= similarity <= 1.0
    verdict = evaluate_deterministic_gates(flags=_flags(), similarity=similarity)
    assert verdict.status == "needs_review"
