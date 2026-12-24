"""Deterministic, payload-bounded verification toolset (issue #2261).

Pure-Python, standard-library-only contract that turns captures and scene
state into machine-checkable signals — image statistics, deterministic pixel
metrics, and scene-vs-spec validation — without shipping pixels to a model.

The released-product production acceptance matrix lives here too:
:mod:`dcc_mcp_core.verification.acceptance` owns the shared, versioned record
and its fail-closed evaluator, and
:mod:`dcc_mcp_core.verification.acceptance_fixtures` supplies editor-free
engine fixtures for probing it.

The behavior verification contract (core#2269) is layered on top:

* :mod:`dcc_mcp_core.verification.schemas` — versioned state-export schemas
  (``dcc-mcp/anim-curves@1``, ``dcc-mcp/rig-state@1``, ``dcc-mcp/sim-status@1``,
  ``dcc-mcp/graph-state@1``, ``dcc-mcp/model-state@1``), a dependency-free
  structural validator, and animation-curve sampling helpers.
* :mod:`dcc_mcp_core.verification.assertions` — the dual-layer assertion
  library (exact structural counts, tolerance-band numerics, existence and
  resolution checks) with both fail-fast helpers and a collecting
  :class:`BehaviorVerifier` that reports a pass rate.
* :mod:`dcc_mcp_core.verification.lint` — the declaration-lint pairing rule
  that flags write verbs without a paired read-only state export.

Everything here is import-safe on Python 3.7 (Maya 2022 / Blender 2.83) and
ships in both the native and ``py37-lite`` wheels.
"""

from __future__ import annotations

from dcc_mcp_core.verification.acceptance import EVIDENCE_SOURCES
from dcc_mcp_core.verification.acceptance import LEVELS
from dcc_mcp_core.verification.acceptance import PRODUCTION_ACCEPTANCE_V1_SCHEMA_VERSION
from dcc_mcp_core.verification.acceptance import STATUSES
from dcc_mcp_core.verification.acceptance import TRANSITION_CHAIN
from dcc_mcp_core.verification.acceptance import AcceptanceEvaluation
from dcc_mcp_core.verification.acceptance import AcceptanceFinding
from dcc_mcp_core.verification.acceptance import AcceptanceValidationError
from dcc_mcp_core.verification.acceptance import build_report
from dcc_mcp_core.verification.acceptance import dumps_report
from dcc_mcp_core.verification.acceptance import evaluate_acceptance
from dcc_mcp_core.verification.acceptance import evaluate_many
from dcc_mcp_core.verification.acceptance import make_level
from dcc_mcp_core.verification.acceptance import normalize_digest
from dcc_mcp_core.verification.acceptance import production_acceptance_v1_json_schema
from dcc_mcp_core.verification.acceptance import recompute_sha256
from dcc_mcp_core.verification.acceptance import record_from_catalog_entry
from dcc_mcp_core.verification.acceptance import sanitize_evidence_link
from dcc_mcp_core.verification.acceptance import validate_acceptance_schema
from dcc_mcp_core.verification.acceptance import verify_release_sha256
from dcc_mcp_core.verification.acceptance_fixtures import MAX_GODOT_CONFIG_VERSION
from dcc_mcp_core.verification.acceptance_fixtures import MIN_GODOT_CONFIG_VERSION
from dcc_mcp_core.verification.acceptance_fixtures import MIN_TUANJIE_EDITOR_MAJOR
from dcc_mcp_core.verification.acceptance_fixtures import MIN_UNITY_EDITOR_MAJOR
from dcc_mcp_core.verification.acceptance_fixtures import MIN_UNREAL_ENGINE_MAJOR
from dcc_mcp_core.verification.acceptance_fixtures import godot_project
from dcc_mcp_core.verification.acceptance_fixtures import godot_version_probe
from dcc_mcp_core.verification.acceptance_fixtures import unity_project_version
from dcc_mcp_core.verification.acceptance_fixtures import unreal_project
from dcc_mcp_core.verification.assertions import AssertionFailure
from dcc_mcp_core.verification.assertions import BehaviorReport
from dcc_mcp_core.verification.assertions import BehaviorVerifier
from dcc_mcp_core.verification.assertions import Check
from dcc_mcp_core.verification.assertions import assert_exact
from dcc_mcp_core.verification.assertions import assert_exists
from dcc_mcp_core.verification.assertions import assert_in_band
from dcc_mcp_core.verification.assertions import assert_resolution
from dcc_mcp_core.verification.assertions import assert_state_schema
from dcc_mcp_core.verification.assertions import assert_within
from dcc_mcp_core.verification.benchmark import DEFAULT_PIPELINE_STAGES
from dcc_mcp_core.verification.benchmark import PIPELINE_BASELINE_ID
from dcc_mcp_core.verification.benchmark import PIPELINE_BENCHMARK_SCHEMA_VERSION
from dcc_mcp_core.verification.benchmark import STAGE_DEGRADED
from dcc_mcp_core.verification.benchmark import STAGE_FAILED
from dcc_mcp_core.verification.benchmark import STAGE_PASS
from dcc_mcp_core.verification.benchmark import STAGE_SKIPPED
from dcc_mcp_core.verification.benchmark import STAGE_STATUSES
from dcc_mcp_core.verification.benchmark import PipelineBenchmarkReport
from dcc_mcp_core.verification.benchmark import PipelineStage
from dcc_mcp_core.verification.benchmark import StageObservation
from dcc_mcp_core.verification.benchmark import StageResult
from dcc_mcp_core.verification.benchmark import run_pipeline_benchmark
from dcc_mcp_core.verification.disagreement import DISAGREEMENT_LEDGER_SCHEMA_VERSION
from dcc_mcp_core.verification.disagreement import REVIEWER_ADVISORY
from dcc_mcp_core.verification.disagreement import DisagreementLedger
from dcc_mcp_core.verification.disagreement import DisagreementRecord
from dcc_mcp_core.verification.disagreement import digest_evidence
from dcc_mcp_core.verification.evalset import EVAL_SET_SCHEMA_VERSION
from dcc_mcp_core.verification.evalset import VERDICT_FAIL
from dcc_mcp_core.verification.evalset import VERDICT_INCONCLUSIVE
from dcc_mcp_core.verification.evalset import VERDICT_PASS
from dcc_mcp_core.verification.evalset import VERDICTS
from dcc_mcp_core.verification.evalset import EvalCase
from dcc_mcp_core.verification.evalset import EvalReport
from dcc_mcp_core.verification.evalset import EvalRun
from dcc_mcp_core.verification.evalset import eval_report_json_schema
from dcc_mcp_core.verification.evalset import eval_set_json_schema
from dcc_mcp_core.verification.evalset import run_eval_set
from dcc_mcp_core.verification.image_stats import ImageStats
from dcc_mcp_core.verification.image_stats import ImageStatsFlags
from dcc_mcp_core.verification.image_stats import ImageStatsThresholds
from dcc_mcp_core.verification.image_stats import classify_image_stats
from dcc_mcp_core.verification.image_stats import compute_image_stats
from dcc_mcp_core.verification.image_stats import decode_ppm
from dcc_mcp_core.verification.lint import DeclarationFinding
from dcc_mcp_core.verification.lint import find_unpaired_write_verbs
from dcc_mcp_core.verification.lint import lint_tool_table
from dcc_mcp_core.verification.pixel_metrics import ahash_64
from dcc_mcp_core.verification.pixel_metrics import delta_e_2000
from dcc_mcp_core.verification.pixel_metrics import dhash_64
from dcc_mcp_core.verification.pixel_metrics import edge_density
from dcc_mcp_core.verification.pixel_metrics import hamming_distance
from dcc_mcp_core.verification.pixel_metrics import phash_64
from dcc_mcp_core.verification.pixel_metrics import silhouette_iou
from dcc_mcp_core.verification.pixel_metrics import sobel_edges
from dcc_mcp_core.verification.pixel_metrics import ssim
from dcc_mcp_core.verification.review import DEFAULT_SIMILARITY_THRESHOLD
from dcc_mcp_core.verification.review import REVIEW_VIEWS
from dcc_mcp_core.verification.review import ReviewQuestion
from dcc_mcp_core.verification.review import ReviewVerdict
from dcc_mcp_core.verification.review import build_review_questions
from dcc_mcp_core.verification.review import evaluate_deterministic_gates
from dcc_mcp_core.verification.review import review_capture
from dcc_mcp_core.verification.review import validate_review_spec
from dcc_mcp_core.verification.scene_spec import SceneSpecFailure
from dcc_mcp_core.verification.scene_spec import SceneSpecResult
from dcc_mcp_core.verification.scene_spec import validate_scene_vs_spec
from dcc_mcp_core.verification.scene_spec import validate_spec_document
from dcc_mcp_core.verification.schemas import SCHEMA_ANIM_CURVES
from dcc_mcp_core.verification.schemas import SCHEMA_GRAPH_STATE
from dcc_mcp_core.verification.schemas import SCHEMA_MODEL_STATE
from dcc_mcp_core.verification.schemas import SCHEMA_RIG_STATE
from dcc_mcp_core.verification.schemas import SCHEMA_SIM_STATUS
from dcc_mcp_core.verification.schemas import SCHEMA_VERSIONS
from dcc_mcp_core.verification.schemas import SchemaValidationError
from dcc_mcp_core.verification.schemas import sample_curve
from dcc_mcp_core.verification.schemas import schema_document
from dcc_mcp_core.verification.schemas import schema_names
from dcc_mcp_core.verification.schemas import validate_state_export
from dcc_mcp_core.verification.schemas import value_at
from dcc_mcp_core.verification.spec_gate import SPEC_GATE_SCHEMA_VERSION
from dcc_mcp_core.verification.spec_gate import SpecGateResult
from dcc_mcp_core.verification.spec_gate import convert_freeform_prompt
from dcc_mcp_core.verification.spec_gate import validate_spec_strict

__all__ = [
    "DEFAULT_PIPELINE_STAGES",
    "DEFAULT_SIMILARITY_THRESHOLD",
    "DISAGREEMENT_LEDGER_SCHEMA_VERSION",
    "EVAL_SET_SCHEMA_VERSION",
    "EVIDENCE_SOURCES",
    "LEVELS",
    "MAX_GODOT_CONFIG_VERSION",
    "MIN_GODOT_CONFIG_VERSION",
    "MIN_TUANJIE_EDITOR_MAJOR",
    "MIN_UNITY_EDITOR_MAJOR",
    "MIN_UNREAL_ENGINE_MAJOR",
    "PIPELINE_BASELINE_ID",
    "PIPELINE_BENCHMARK_SCHEMA_VERSION",
    "PRODUCTION_ACCEPTANCE_V1_SCHEMA_VERSION",
    "REVIEWER_ADVISORY",
    "REVIEW_VIEWS",
    "SCHEMA_ANIM_CURVES",
    "SCHEMA_GRAPH_STATE",
    "SCHEMA_MODEL_STATE",
    "SCHEMA_RIG_STATE",
    "SCHEMA_SIM_STATUS",
    "SCHEMA_VERSIONS",
    "SPEC_GATE_SCHEMA_VERSION",
    "STAGE_DEGRADED",
    "STAGE_FAILED",
    "STAGE_PASS",
    "STAGE_SKIPPED",
    "STAGE_STATUSES",
    "STATUSES",
    "TRANSITION_CHAIN",
    "VERDICTS",
    "VERDICT_FAIL",
    "VERDICT_INCONCLUSIVE",
    "VERDICT_PASS",
    "AcceptanceEvaluation",
    "AcceptanceFinding",
    "AcceptanceValidationError",
    "AssertionFailure",
    "BehaviorReport",
    "BehaviorVerifier",
    "Check",
    "DeclarationFinding",
    "DisagreementLedger",
    "DisagreementRecord",
    "EvalCase",
    "EvalReport",
    "EvalRun",
    "ImageStats",
    "ImageStatsFlags",
    "ImageStatsThresholds",
    "PipelineBenchmarkReport",
    "PipelineStage",
    "ReviewQuestion",
    "ReviewVerdict",
    "SceneSpecFailure",
    "SceneSpecResult",
    "SchemaValidationError",
    "SpecGateResult",
    "StageObservation",
    "StageResult",
    "ahash_64",
    "assert_exact",
    "assert_exists",
    "assert_in_band",
    "assert_resolution",
    "assert_state_schema",
    "assert_within",
    "build_report",
    "build_review_questions",
    "classify_image_stats",
    "compute_image_stats",
    "convert_freeform_prompt",
    "decode_ppm",
    "delta_e_2000",
    "dhash_64",
    "digest_evidence",
    "dumps_report",
    "edge_density",
    "eval_report_json_schema",
    "eval_set_json_schema",
    "evaluate_acceptance",
    "evaluate_deterministic_gates",
    "evaluate_many",
    "find_unpaired_write_verbs",
    "godot_project",
    "godot_version_probe",
    "hamming_distance",
    "lint_tool_table",
    "make_level",
    "normalize_digest",
    "phash_64",
    "production_acceptance_v1_json_schema",
    "recompute_sha256",
    "record_from_catalog_entry",
    "review_capture",
    "run_eval_set",
    "run_pipeline_benchmark",
    "sample_curve",
    "sanitize_evidence_link",
    "schema_document",
    "schema_names",
    "silhouette_iou",
    "sobel_edges",
    "ssim",
    "unity_project_version",
    "unreal_project",
    "validate_acceptance_schema",
    "validate_review_spec",
    "validate_scene_vs_spec",
    "validate_spec_document",
    "validate_spec_strict",
    "validate_state_export",
    "value_at",
    "verify_release_sha256",
]
