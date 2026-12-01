"""Focused tests for reviewable automatic adapter catalog promotion."""

from __future__ import annotations

import copy
import hashlib

import pytest
from scripts.ci import prepare_install_catalog as publisher
from scripts.ci import update_adapter_catalog as updater

CATALOG = """# preserved catalog comment
version: "1"
entries:
  - name: "dcc-mcp-example"
    description: "Example adapter"
    dcc: ["example"]
    url: "https://github.com/dcc-mcp/dcc-mcp-example"
    version: "0.1.0"
    min_core_version: "0.20.1"
    maintainer: "dcc-mcp"
    install:
      type: pip
      pip_package: "dcc-mcp-example"
      url: "https://files.pythonhosted.org/packages/old/dcc_mcp_example-0.1.0-py3-none-any.whl"
      sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
      instructions_url: "https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-example/main/install.md"

  - name: "dcc-mcp-unrelated"
    description: "Preserve every byte"
    dcc: []
    url: "https://github.com/dcc-mcp/dcc-mcp-unrelated"
"""

MATRIX = """# Compatibility Matrix

| DCC | Repository | Adapter Version | Core Pin | DCC Min Version | Dispatcher Pattern | Last Verified |
|-----|-----------|----------------|----------|-----------------|-------------------|---------------|
| Example | [dcc-mcp-example](https://github.com/dcc-mcp/dcc-mcp-example) | 0.1.0 | >=0.20.1,<1.0.0 | 1+ | Host callback | 2026-10 |
"""


def _documents():
    before = publisher._load_document(CATALOG)
    after = copy.deepcopy(before)
    entry = after["entries"][0]
    entry.update({"version": "0.2.0", "min_core_version": "0.20.2", "core_requirement": ">=0.20.2,<0.21.0"})
    entry["install"].update(
        {
            "url": "https://files.pythonhosted.org/packages/new/dcc_mcp_example-0.2.0-py3-none-any.whl",
            "sha256": "b" * 64,
            "instructions_url": (
                "https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-example/" + "c" * 40 + "/install.md"
            ),
        }
    )
    return before, after


def test_catalog_patch_changes_only_reviewed_entry_fields_and_preserves_comments():
    before, after = _documents()
    patched = updater.patch_catalog_text(CATALOG, before, after, ["dcc-mcp-example"])

    assert publisher._load_document(patched) == after
    assert patched.startswith("# preserved catalog comment\n")
    assert 'description: "Preserve every byte"' in patched
    assert 'core_requirement: ">=0.20.2,<0.21.0"' in patched
    assert "0.2.0-py3-none-any.whl" in patched
    assert "dcc_mcp_example-0.1.0" not in patched


def test_catalog_patch_recomputes_entry_range_after_top_level_insertions():
    source = CATALOG.replace('    version: "0.1.0"\n', "").replace('    min_core_version: "0.20.1"\n', "")
    before = publisher._load_document(source)
    _, after = _documents()

    patched = updater.patch_catalog_text(source, before, after, ["dcc-mcp-example"])

    assert publisher._load_document(patched) == after
    assert patched.count('    version: "0.2.0"\n') == 1
    assert patched.count('    min_core_version: "0.20.2"\n') == 1
    assert patched.count('    core_requirement: ">=0.20.2,<0.21.0"\n') == 1


def test_matrix_patch_updates_pin_and_invalidates_old_smoke_date():
    before, after = _documents()
    patched = updater.patch_compatibility_matrix(
        MATRIX,
        before,
        after,
        ["dcc-mcp-example"],
        {"dcc-mcp-example": "dcc-mcp/dcc-mcp-example"},
    )

    assert "| 0.2.0 | >=0.20.2,<0.21.0 |" in patched
    assert patched.endswith("| — |\n")
    assert "2026-10" not in patched


def test_noop_patch_is_byte_identical():
    before = publisher._load_document(CATALOG)
    after = copy.deepcopy(before)
    assert updater.patch_catalog_text(CATALOG, before, after, ["dcc-mcp-example"]) == CATALOG
    assert (
        updater.patch_compatibility_matrix(
            MATRIX,
            before,
            after,
            ["dcc-mcp-example"],
            {"dcc-mcp-example": "dcc-mcp/dcc-mcp-example"},
        )
        == MATRIX
    )


def test_catalog_and_matrix_patches_preserve_crlf_for_untouched_and_inserted_lines():
    source = CATALOG.replace('    min_core_version: "0.20.1"\n', "")
    before = publisher._load_document(source)
    _, after = _documents()
    catalog_crlf = source.replace("\n", "\r\n")
    matrix_crlf = MATRIX.replace("\n", "\r\n")

    catalog_output = updater.patch_catalog_text(catalog_crlf, before, after, ["dcc-mcp-example"])
    matrix_output = updater.patch_compatibility_matrix(
        matrix_crlf,
        before,
        after,
        ["dcc-mcp-example"],
        {"dcc-mcp-example": "dcc-mcp/dcc-mcp-example"},
    )

    assert catalog_output.count('    min_core_version: "0.20.2"\r\n') == 1
    assert publisher._load_document(catalog_output) == after
    assert "\n" not in catalog_output.replace("\r\n", "")
    assert "\n" not in matrix_output.replace("\r\n", "")


def test_prepare_update_retains_previous_outputs_on_blocked_candidate(monkeypatch):
    before, _ = _documents()
    report = {
        "schema_version": 2,
        "authority": "candidate_only",
        "observed_at": 1,
        "index_sha256": hashlib.sha256(b"index").hexdigest(),
        "approved_catalog_sha256": hashlib.sha256(CATALOG.encode()).hexdigest(),
        "candidates": [
            {
                "name": "dcc-mcp-example",
                "status": "blocked",
                "blockers": ["provenance_verification_failed"],
                "catalog_entry": None,
                "provenance": {"verification": "not_checked"},
                "selection": "observed_stable_release",
                "repository": "dcc-mcp/dcc-mcp-example",
            }
        ],
    }
    monkeypatch.setattr(updater.candidates, "prepare_candidates", lambda *args, **kwargs: report)
    blocked_report, catalog_output, matrix_output = updater.prepare_update(
        {"schema_version": 1, "sources": []},
        CATALOG,
        MATRIX,
        "a" * 40,
        1,
        object(),
        lambda filename, repository: None,
    )

    assert blocked_report is report
    assert report["publisher_preflight"] == "not_run"
    assert report["publisher_preflight_reason"] == "no fully verified candidate was available"
    assert catalog_output is None
    assert matrix_output is None
    assert publisher._load_document(CATALOG) == before


def test_prepare_update_patches_verified_candidates_and_retains_blocked_pins(monkeypatch):
    _before, after = _documents()
    blocked = {
        "name": "dcc-mcp-blocked",
        "status": "blocked",
        "blockers": ["provenance_verification_failed"],
        "catalog_entry": None,
    }
    eligible = {
        "name": "dcc-mcp-example",
        "status": "review_required",
        "selection": "observed_stable_release",
        "blockers": [],
        "provenance": {"verification": "verified"},
        "repository": "dcc-mcp/dcc-mcp-example",
        "catalog_entry": after["entries"][0],
    }
    report = {
        "schema_version": 2,
        "authority": "candidate_only",
        "observed_at": 1,
        "index_sha256": hashlib.sha256(b"index").hexdigest(),
        "approved_catalog_sha256": hashlib.sha256(CATALOG.encode()).hexdigest(),
        "blocked_sources": [{"name": "dcc-mcp-unavailable", "reason": "release unavailable"}],
        "candidates": [eligible, blocked],
    }
    observed = {}

    def prepare_candidates(*args, **kwargs):
        observed.update(kwargs)
        return copy.deepcopy(report)

    def preflight(document, source_revision, now, transport, quarantine_invalid):
        assert quarantine_invalid is True
        return {"entries": copy.deepcopy(document["entries"])}

    monkeypatch.setattr(updater.candidates, "prepare_candidates", prepare_candidates)
    monkeypatch.setattr(updater.publisher, "prepare_catalog", preflight)
    result, catalog_output, matrix_output = updater.prepare_update(
        {"schema_version": 1, "sources": []},
        CATALOG,
        MATRIX,
        "a" * 40,
        1,
        object(),
        lambda filename, repository: None,
    )

    assert observed["allow_source_failures"] is True
    assert publisher._load_document(catalog_output) == after
    assert [item["name"] for item in updater.candidates.automatic_export_candidates(result)] == ["dcc-mcp-example"]
    assert "| 0.2.0 | >=0.20.2,<0.21.0 |" in matrix_output
    assert result["blocked_sources"] == report["blocked_sources"]
    assert result["publisher_preflight"] == "passed"


def test_prepare_update_writes_failed_receipt_for_inconsistent_candidate_evidence(monkeypatch):
    report = {
        "schema_version": 2,
        "authority": "candidate_only",
        "observed_at": 1,
        "index_sha256": hashlib.sha256(b"index").hexdigest(),
        "approved_catalog_sha256": hashlib.sha256(CATALOG.encode()).hexdigest(),
        "automation_exclusions": [],
        "candidates": [],
    }
    monkeypatch.setattr(updater.candidates, "prepare_candidates", lambda *args, **kwargs: report)

    def reject_inconsistent_evidence(*args, **kwargs):
        raise publisher.CatalogPreparationError("inconsistent evidence")

    monkeypatch.setattr(updater.candidates, "automatic_export_candidates", reject_inconsistent_evidence)

    result, catalog_output, matrix_output = updater.prepare_update(
        {"schema_version": 1, "sources": []},
        CATALOG,
        MATRIX,
        "a" * 40,
        1,
        object(),
        lambda filename, repository: None,
    )

    assert catalog_output is None
    assert matrix_output is None
    assert result["catalog_changed"] is False
    assert result["catalog_before_sha256"] == result["catalog_after_sha256"]
    assert result["publisher_preflight"] == "failed"
    assert result["publisher_preflight_reason"] == "inconsistent evidence"


def test_main_writes_blocked_receipt_without_promoting_outputs(monkeypatch, tmp_path):
    index = tmp_path / "index.json"
    catalog = tmp_path / "catalog.yml"
    matrix = tmp_path / "matrix.md"
    report_path = tmp_path / "report.json"
    catalog_output = tmp_path / "catalog-output.yml"
    matrix_output = tmp_path / "matrix-output.md"
    index.write_text('{"schema_version": 1, "sources": []}', encoding="utf-8")
    catalog.write_text(CATALOG, encoding="utf-8")
    matrix.write_text(MATRIX, encoding="utf-8")
    catalog_output.write_text("previous catalog\n", encoding="utf-8")
    matrix_output.write_text("previous matrix\n", encoding="utf-8")
    report = {"blocked_sources": [{"name": "dcc-mcp-example", "reason": "release unavailable"}]}
    observed = []

    monkeypatch.setattr(updater, "prepare_update", lambda *args, **kwargs: (report, None, None))
    monkeypatch.setattr(
        updater.publisher,
        "write_payload",
        lambda payload, path: observed.append((payload, path)),
    )
    monkeypatch.setattr(
        updater,
        "_write_text_atomic",
        lambda *args: pytest.fail("blocked refresh must not write promotion outputs"),
    )

    status = updater.main(
        [
            "--index",
            str(index),
            "--catalog",
            str(catalog),
            "--matrix",
            str(matrix),
            "--report-output",
            str(report_path),
            "--catalog-output",
            str(catalog_output),
            "--matrix-output",
            str(matrix_output),
            "--source-revision",
            "a" * 40,
            "--now",
            "1",
        ]
    )

    assert status == 1
    assert observed == [(report, report_path)]
    assert catalog_output.read_text(encoding="utf-8") == "previous catalog\n"
    assert matrix_output.read_text(encoding="utf-8") == "previous matrix\n"


def test_main_rejects_duplicate_or_input_output_paths_before_work(monkeypatch, tmp_path):
    path = tmp_path / "shared.json"
    monkeypatch.setattr(
        updater.publisher,
        "write_payload",
        lambda *args: pytest.fail("invalid output paths must be rejected before writing"),
    )

    status = updater.main(
        [
            "--report-output",
            str(path),
            "--catalog-output",
            str(path),
            "--matrix-output",
            str(tmp_path / "matrix.md"),
            "--source-revision",
            "a" * 40,
        ]
    )

    assert status == 1
    input_path = tmp_path / "input.yml"
    status = updater.main(
        [
            "--catalog",
            str(input_path),
            "--report-output",
            str(input_path),
            "--catalog-output",
            str(tmp_path / "catalog.yml"),
            "--matrix-output",
            str(tmp_path / "matrix.md"),
            "--source-revision",
            "a" * 40,
        ]
    )
    assert status == 1


def test_prepare_update_writes_receipt_when_preflight_changes_instructions_pin(monkeypatch):
    _before, after = _documents()
    eligible = {
        "name": "dcc-mcp-example",
        "status": "review_required",
        "selection": "observed_stable_release",
        "blockers": [],
        "provenance": {"verification": "verified"},
        "repository": "dcc-mcp/dcc-mcp-example",
        "catalog_entry": after["entries"][0],
    }
    report = {
        "schema_version": 2,
        "authority": "candidate_only",
        "observed_at": 1,
        "index_sha256": hashlib.sha256(b"index").hexdigest(),
        "approved_catalog_sha256": hashlib.sha256(CATALOG.encode()).hexdigest(),
        "candidates": [eligible],
    }

    def preflight(document, source_revision, now, transport, quarantine_invalid):
        prepared = {"entries": copy.deepcopy(document["entries"])}
        prepared["entries"][0]["install"]["instructions_url"] = (
            "https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-example/" + "d" * 40 + "/install.md"
        )
        return prepared

    monkeypatch.setattr(updater.candidates, "prepare_candidates", lambda *args, **kwargs: report)
    monkeypatch.setattr(updater.publisher, "prepare_catalog", preflight)

    result, catalog_output, matrix_output = updater.prepare_update(
        {"schema_version": 1, "sources": []},
        CATALOG,
        MATRIX,
        "a" * 40,
        1,
        object(),
        lambda filename, repository: None,
    )

    assert catalog_output is None
    assert matrix_output is None
    assert result["publisher_preflight"] == "failed"
    assert "changed the verified instructions pin" in result["publisher_preflight_reason"]


def test_main_reads_utf8_bytes_without_newline_translation(monkeypatch, tmp_path):
    index = tmp_path / "index.json"
    catalog = tmp_path / "catalog.yml"
    matrix = tmp_path / "matrix.md"
    report_path = tmp_path / "report.json"
    catalog_output = tmp_path / "catalog-output.yml"
    matrix_output = tmp_path / "matrix-output.md"
    catalog_bytes = CATALOG.replace("\n", "\r\n").encode("utf-8")
    matrix_bytes = MATRIX.replace("\n", "\r\n").encode("utf-8")
    index.write_text('{"schema_version":1,"sources":[]}', encoding="utf-8")
    catalog.write_bytes(catalog_bytes)
    matrix.write_bytes(matrix_bytes)
    captured = {}

    def prepare(index_document, catalog_text, matrix_text, *args, **kwargs):
        captured.update(
            {
                "index": index_document,
                "catalog": catalog_text,
                "matrix": matrix_text,
                "max_workers": kwargs["max_workers"],
                "discovery_timeout_seconds": kwargs["discovery_timeout_seconds"],
            }
        )
        return (
            {
                "catalog_changed": False,
                "automation_exclusions": [],
                "candidates": [
                    {
                        "status": "review_required",
                        "selection": "observed_stable_release",
                        "catalog_entry": {},
                        "provenance": {"verification": "verified"},
                        "blockers": [],
                    }
                ],
            },
            catalog_text,
            matrix_text,
        )

    monkeypatch.setattr(updater, "prepare_update", prepare)
    monkeypatch.setattr(updater.publisher, "write_payload", lambda payload, path: path.write_text("receipt"))

    status = updater.main(
        [
            "--index",
            str(index),
            "--catalog",
            str(catalog),
            "--matrix",
            str(matrix),
            "--report-output",
            str(report_path),
            "--catalog-output",
            str(catalog_output),
            "--matrix-output",
            str(matrix_output),
            "--source-revision",
            "a" * 40,
            "--now",
            "1",
        ]
    )

    assert status == 0
    assert captured["catalog"].encode("utf-8") == catalog_bytes
    assert captured["matrix"].encode("utf-8") == matrix_bytes
    assert captured["max_workers"] == 6
    assert captured["discovery_timeout_seconds"] == 1200
