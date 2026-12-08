"""Release-index candidates reuse the publisher without granting install authority."""

from __future__ import annotations

import copy
import hashlib
import io
import json
from pathlib import Path
import threading
from types import SimpleNamespace
import zipfile

import pytest
from scripts.ci import prepare_install_catalog as publisher
from scripts.ci import prepare_release_candidates as candidates

NAME = "dcc-mcp-openusd"
VERSION = "0.11.0"
COMMIT = "b" * 40
WHEEL_URL = f"https://files.pythonhosted.org/packages/example/dcc_mcp_openusd-{VERSION}-py3-none-any.whl"
PYPI_URL = f"https://pypi.org/pypi/{NAME}/{VERSION}/json"
LATEST_URL = f"https://pypi.org/pypi/{NAME}/json"
REF_URL = f"https://api.github.com/repos/dcc-mcp/{NAME}/git/ref/tags/v{VERSION}"
LATEST_RELEASE_URL = f"https://api.github.com/repos/dcc-mcp/{NAME}/releases/latest"
RELEASE_URL = f"https://api.github.com/repos/dcc-mcp/{NAME}/releases/tags/v{VERSION}"
RUNBOOK_URL = f"https://raw.githubusercontent.com/dcc-mcp/{NAME}/{COMMIT}/install.md"


class Transport:
    def __init__(self, responses):
        self.responses = responses
        self.calls = []

    def fetch(self, url, limit, optional=False):
        self.calls.append(url)
        result = self.responses[url]
        if isinstance(result, Exception):
            raise result
        return result


def fixture(requirement="dcc-mcp-core>=0.20.36,<0.21.0", compatibility=False, extra=None, entry_points=None):
    """Build real wheel bytes with code which must never be executed."""
    stream = io.BytesIO()
    with zipfile.ZipFile(stream, "w") as archive:
        archive.writestr("dcc_mcp_openusd/__init__.py", "raise RuntimeError('must never import adapter')")
        requirements = [] if requirement is None else [requirement]
        if isinstance(requirement, list):
            requirements = requirement
        metadata = f"Metadata-Version: 2.1\nName: {NAME}\nVersion: {VERSION}\nRequires-Python: >=3.9\n"
        metadata += "".join("Requires-Dist: " + value + "\n" for value in requirements)
        metadata += 'Requires-Dist: usd-core<27,>=24.11; extra == "openusd"\n\n'
        archive.writestr(f"dcc_mcp_openusd-{VERSION}.dist-info/METADATA", metadata)
        archive.writestr(
            f"dcc_mcp_openusd-{VERSION}.dist-info/entry_points.txt",
            entry_points or "[console_scripts]\ndcc-mcp-openusd = dcc_mcp_openusd.cli:main\n",
        )
        if compatibility:
            archive.writestr("dcc_mcp_openusd/compat_matrix.json", '{"schema_version":1,"hosts":["1.0.x"]}')
        for path, content in (extra or {}).items():
            archive.writestr(path, content)
    data = stream.getvalue()
    digest = hashlib.sha256(data).hexdigest()
    index = {
        "schema_version": 1,
        "sources": [{"name": NAME, "repository": f"dcc-mcp/{NAME}", "pypi_project": NAME}],
    }
    catalog = {
        "version": "1",
        "entries": [
            {
                "name": NAME,
                "description": "OpenUSD adapter",
                "dcc": ["openusd"],
                "url": f"https://github.com/dcc-mcp/{NAME}",
                "version": "0.8.1",
                "min_core_version": "0.19.45",
                "install": {
                    "type": "pip",
                    "pip_package": NAME,
                    "url": "https://files.pythonhosted.org/packages/old/dcc_mcp_openusd-0.8.1-py3-none-any.whl",
                    "sha256": "a" * 64,
                    "instructions_url": f"https://raw.githubusercontent.com/dcc-mcp/{NAME}/main/README.md",
                },
            }
        ],
    }
    artifact = {
        "filename": WHEEL_URL.rsplit("/", 1)[-1],
        "url": WHEEL_URL,
        "digests": {"sha256": digest},
        "size": len(data),
        "packagetype": "bdist_wheel",
        "requires_python": ">=3.9",
        "yanked": False,
    }
    pypi = {
        "info": {"name": NAME, "version": VERSION, "requires_python": ">=3.9", "yanked": False},
        "urls": [artifact],
    }
    release = {
        "id": 12345,
        "tag_name": f"v{VERSION}",
        "draft": False,
        "prerelease": False,
        "published_at": "2026-10-01T00:00:00Z",
        "html_url": f"https://github.com/dcc-mcp/{NAME}/releases/tag/v{VERSION}",
    }
    transport = Transport(
        {
            LATEST_URL: json.dumps(pypi).encode(),
            PYPI_URL: json.dumps(pypi).encode(),
            WHEEL_URL: data,
            LATEST_RELEASE_URL: json.dumps(release).encode(),
            RELEASE_URL: json.dumps(release).encode(),
            REF_URL: json.dumps({"object": {"type": "commit", "sha": COMMIT}}).encode(),
            RUNBOOK_URL: b"# Install\n",
        }
    )
    return index, catalog, transport, pypi


def prepare(index, catalog, transport, selected=None):
    """Use a deterministic observation time and optional exact selection."""
    return candidates.prepare_candidates(index, catalog, selected or {}, 1234567, transport)


@pytest.mark.parametrize("number", ["NaN", "Infinity", "-Infinity", "1e309", "-1e309"])
def test_packaged_compatibility_rejects_nonfinite_json(number):
    path = "dcc_mcp_openusd/compat_matrix.json"
    raw = '{"schema_version":1,"nested":{"value":' + number + "}}"
    index, catalog, transport, _ = fixture(extra={path: raw})
    index["sources"][0]["compatibility_path"] = path
    with pytest.raises(publisher.CatalogPreparationError, match="invalid packaged compatibility JSON"):
        prepare(index, catalog, transport, {NAME: VERSION})


@pytest.mark.parametrize("number", [0.0, 1e308, -1e308])
def test_packaged_compatibility_preserves_finite_json_numbers(number):
    path = "dcc_mcp_openusd/compat_matrix.json"
    document = {"schema_version": 1, "nested": {"value": number}}
    index, catalog, transport, _ = fixture(extra={path: json.dumps(document, allow_nan=False)})
    index["sources"][0]["compatibility_path"] = path
    report = prepare(index, catalog, transport, {NAME: VERSION})
    assert report["candidates"][0]["compatibility"]["packaged_compatibility"]["document"] == document
    assert json.loads(json.dumps(report, allow_nan=False)) == report


def test_latest_is_review_evidence_never_an_install_selection():
    index, catalog, transport, _ = fixture()
    original = copy.deepcopy(catalog)
    report = prepare(index, catalog, transport)
    item = report["candidates"][0]
    assert catalog == original
    assert report["authority"] == "candidate_only"
    assert report["observed_at"] == 1234567
    assert item["selection"] == "observed_stable_release"
    assert item["status"] == "review_required"
    assert item["source_commit"] == COMMIT
    assert item["github_release"]["tag"] == f"v{VERSION}"
    assert item["metadata_sha256"] == hashlib.sha256(transport.responses[PYPI_URL]).hexdigest()
    assert transport.calls.count(PYPI_URL) == 1
    assert item["artifact"]["sha256"] == hashlib.sha256(transport.responses[WHEEL_URL]).hexdigest()
    assert item["catalog_entry"]["install"]["instructions_url"] == RUNBOOK_URL
    assert item["compatibility"]["host_status"] == "not_checked"
    assert item["compatibility"]["native_extras_status"] == "not_checked"
    assert item["provenance"]["verification"] == "not_checked"
    assert "sop_version" not in item["catalog_entry"]["install"]
    with pytest.raises(publisher.CatalogPreparationError, match="explicit versions"):
        candidates.export_catalog(report)


def test_automatic_export_requires_verified_stable_release_and_preserves_unrelated_entries():
    index, catalog, transport, _ = fixture()
    index["sources"][0]["automatic"] = True
    unrelated = copy.deepcopy(catalog["entries"][0])
    unrelated.update({"name": "dcc-mcp-unrelated", "url": "https://github.com/dcc-mcp/dcc-mcp-unrelated"})
    unrelated.pop("install")
    catalog["entries"].append(unrelated)
    verified = []

    def verify(filename, repository):
        verified.append((filename, repository))

    report = candidates.prepare_candidates(
        index,
        catalog,
        {},
        1234567,
        transport,
        automatic_only=True,
        provenance_verifier=verify,
    )
    updated = candidates.export_automatic_catalog(report, catalog)

    assert verified == [(WHEEL_URL.rsplit("/", 1)[-1], f"dcc-mcp/{NAME}")]
    assert report["candidates"][0]["provenance"] == {
        "url": (f"https://pypi.org/integrity/{NAME}/{VERSION}/dcc_mcp_openusd-{VERSION}-py3-none-any.whl/provenance"),
        "verification": "verified",
        "repository": f"dcc-mcp/{NAME}",
    }
    assert updated["entries"][0]["version"] == VERSION
    assert updated["entries"][1] == unrelated


def test_automatic_only_can_emit_a_report_when_every_source_is_disabled():
    index, catalog, transport, _ = fixture()
    report = candidates.prepare_candidates(
        index,
        catalog,
        {},
        1234567,
        transport,
        automatic_only=True,
        allow_source_failures=True,
    )

    assert report["candidates"] == []
    assert report["blocked_sources"] == []
    assert report["automation_exclusions"] == [{"name": NAME, "reason": "automatic_pin_disabled"}]
    assert transport.calls == []


def test_main_fails_an_all_disabled_automatic_run_after_writing_receipt(tmp_path):
    index, catalog, _, _ = fixture()
    for source in index["sources"]:
        source["automatic"] = False
    index_path = tmp_path / "index.json"
    catalog_path = tmp_path / "catalog.yml"
    report_path = tmp_path / "report.json"
    index_path.write_text(json.dumps(index), encoding="utf-8")
    catalog_path.write_text(json.dumps(catalog), encoding="utf-8")

    status = candidates.main(
        [
            "--index",
            str(index_path),
            "--catalog",
            str(catalog_path),
            "--output",
            str(report_path),
            "--automatic-only",
            "--verify-provenance",
            "--now",
            "1234567",
        ]
    )

    assert status == 1
    report = json.loads(report_path.read_text(encoding="utf-8"))
    assert report["candidates"] == []
    assert report["blocked_sources"] == []
    assert report["automation_exclusions"] == [{"name": NAME, "reason": "automatic_pin_disabled"}]


def test_failed_provenance_verification_blocks_automatic_export():
    index, catalog, transport, _ = fixture()
    index["sources"][0]["automatic"] = True

    def reject(filename, repository):
        raise publisher.CatalogPreparationError("publisher mismatch")

    report = candidates.prepare_candidates(
        index,
        catalog,
        {},
        1234567,
        transport,
        automatic_only=True,
        provenance_verifier=reject,
    )
    item = report["candidates"][0]
    assert item["blockers"] == ["provenance_verification_failed"]
    assert item["catalog_entry"] is None
    with pytest.raises(publisher.CatalogPreparationError, match="fully verified candidate"):
        candidates.export_automatic_catalog(report, catalog)


def test_source_failure_is_recorded_without_suppressing_an_eligible_candidate(monkeypatch):
    index, catalog, transport, _ = fixture()
    index["sources"][0]["automatic"] = True
    blocked_name = "dcc-mcp-freecad"
    blocked_entry = copy.deepcopy(catalog["entries"][0])
    blocked_entry.update(
        {
            "name": blocked_name,
            "url": f"https://github.com/dcc-mcp/{blocked_name}",
        }
    )
    blocked_entry["install"]["pip_package"] = blocked_name
    catalog["entries"].append(blocked_entry)
    index["sources"].append(
        {
            "name": blocked_name,
            "repository": f"dcc-mcp/{blocked_name}",
            "pypi_project": blocked_name,
            "automatic": True,
        }
    )
    original = candidates._candidate

    def candidate_with_one_unavailable_source(source, *args, **kwargs):
        if source["name"] == blocked_name:
            raise publisher.CatalogPreparationError("latest release unavailable")
        return original(source, *args, **kwargs)

    monkeypatch.setattr(candidates, "_candidate", candidate_with_one_unavailable_source)
    report = candidates.prepare_candidates(
        index,
        catalog,
        {},
        1234567,
        transport,
        automatic_only=True,
        provenance_verifier=lambda filename, repository: None,
        allow_source_failures=True,
    )

    assert report["blocked_sources"] == [{"name": blocked_name, "reason": "latest release unavailable"}]
    assert [item["name"] for item in report["candidates"]] == [NAME]
    updated = candidates.export_automatic_catalog(report, catalog)
    assert updated["entries"][0]["version"] == VERSION
    assert updated["entries"][1] == blocked_entry


def test_automatic_report_explains_entries_outside_pypi_wheel_scope():
    index, catalog, transport, _ = fixture()
    index["sources"][0]["automatic"] = True

    def entry(name, install=None):
        document = {
            "name": name,
            "description": "Adapter",
            "url": f"https://github.com/dcc-mcp/{name}",
            "version": "0.1.0",
            "min_core_version": "0.20.1",
        }
        if install is not None:
            document["install"] = install
        return document

    def pip_install(name):
        wheel_name = name.replace("dcc-mcp-", "", 1).replace("-", "_")
        return {
            "type": "pip",
            "pip_package": name,
            "url": f"https://files.pythonhosted.org/packages/old/dcc_mcp_{wheel_name}-0.1.0-py3-none-any.whl",
            "sha256": "a" * 64,
            "instructions_url": f"https://raw.githubusercontent.com/dcc-mcp/{name}/main/install.md",
        }

    catalog["entries"].extend(
        [
            entry("dcc-mcp-disabled", pip_install("dcc-mcp-disabled")),
            entry("dcc-mcp-unbound", pip_install("dcc-mcp-unbound")),
            entry("dcc-mcp-archive", {"type": "archive"}),
            entry("dcc-mcp-discovery"),
        ]
    )
    index["sources"].append(
        {
            "name": "dcc-mcp-disabled",
            "repository": "dcc-mcp/dcc-mcp-disabled",
            "pypi_project": "dcc-mcp-disabled",
            "automatic": False,
        }
    )

    report = candidates.prepare_candidates(
        index,
        catalog,
        {},
        1234567,
        transport,
        automatic_only=True,
        provenance_verifier=lambda filename, repository: None,
    )

    assert report["automation_exclusions"] == [
        {"name": "dcc-mcp-disabled", "reason": "automatic_pin_disabled"},
        {"name": "dcc-mcp-unbound", "reason": "release_source_binding_missing"},
        {"name": "dcc-mcp-archive", "reason": "non_pypi_install_type"},
        {"name": "dcc-mcp-discovery", "reason": "no_installable_artifact"},
    ]


def test_platform_or_cpython_abi_wheel_is_reported_as_outside_scope():
    index, catalog, transport, pypi = fixture()
    index["sources"][0]["automatic"] = True
    pypi["urls"][0]["filename"] = f"dcc_mcp_openusd-{VERSION}-cp312-cp312-win_amd64.whl"
    transport.responses[PYPI_URL] = json.dumps(pypi).encode()

    report = candidates.prepare_candidates(
        index,
        catalog,
        {},
        1234567,
        transport,
        automatic_only=True,
        provenance_verifier=lambda filename, repository: None,
        allow_source_failures=True,
    )

    assert report["candidates"] == []
    assert report["blocked_sources"] == [
        {
            "name": NAME,
            "reason": (
                "release requires exactly one py3-none-any universal wheel; "
                "source archives and platform- or CPython-ABI-specific artifacts are outside automatic catalog scope"
            ),
        }
    ]
    assert candidates.automatic_export_candidates(report, require_eligible=False) == []
    with pytest.raises(publisher.CatalogPreparationError, match="fully verified candidate"):
        candidates.export_automatic_catalog(report, catalog)


def test_provenance_verifier_binds_exact_wheel_and_adapter_repository(monkeypatch):
    calls = []

    def run(command, **kwargs):
        calls.append((command, kwargs))
        return SimpleNamespace(returncode=0, stdout="", stderr="OK: wheel.whl\n")

    monkeypatch.setattr(candidates.subprocess, "run", run)
    candidates.verify_pypi_provenance("wheel.whl", f"dcc-mcp/{NAME}", executable="verifier")
    assert calls[0][0] == [
        "verifier",
        "verify",
        "pypi",
        "pypi:wheel.whl",
        "--repository",
        f"https://github.com/dcc-mcp/{NAME}",
    ]
    assert calls[0][1]["capture_output"] is True
    assert calls[0][1]["text"] is True


def test_provenance_verifier_rejects_success_exit_without_ok_binding(monkeypatch):
    monkeypatch.setattr(
        candidates.subprocess,
        "run",
        lambda *args, **kwargs: SimpleNamespace(returncode=0, stdout="warning\n", stderr=""),
    )
    with pytest.raises(publisher.CatalogPreparationError, match="provenance verification failed"):
        candidates.verify_pypi_provenance("wheel.whl", f"dcc-mcp/{NAME}")


@pytest.mark.parametrize(
    "mutation",
    ["draft", "prerelease", "tag", "published_at", "url", "id"],
)
def test_latest_selection_rejects_unpublished_or_mismatched_github_release(mutation):
    index, catalog, transport, _ = fixture()
    release = json.loads(transport.responses[LATEST_RELEASE_URL])
    if mutation == "draft":
        release["draft"] = True
    elif mutation == "prerelease":
        release["prerelease"] = True
    elif mutation == "tag":
        release["tag_name"] = "main"
    elif mutation == "published_at":
        release["published_at"] = "pending"
    elif mutation == "url":
        release["html_url"] = "https://example.com/release"
    else:
        release["id"] = True
    transport.responses[LATEST_RELEASE_URL] = json.dumps(release).encode()
    with pytest.raises(publisher.CatalogPreparationError):
        prepare(index, catalog, transport)


def test_github_release_url_accepts_repository_case_normalization():
    index, catalog, transport, _ = fixture()
    release = json.loads(transport.responses[LATEST_RELEASE_URL])
    release["html_url"] = f"https://github.com/dcc-mcp/{NAME.upper()}/releases/tag/v{VERSION}"
    transport.responses[LATEST_RELEASE_URL] = json.dumps(release).encode()

    report = prepare(index, catalog, transport)

    assert report["candidates"][0]["github_release"]["url"] == release["html_url"]


def test_explicit_selection_exports_legacy_catalog_and_reuses_existing_publisher():
    index, catalog, transport, _ = fixture()
    report = prepare(index, catalog, transport, {NAME: VERSION})
    exported = candidates.export_catalog(report)
    assert LATEST_URL not in transport.calls
    assert exported["version"] == "1"
    assert exported["entries"][0]["version"] == VERSION
    assert exported["entries"][0]["core_requirement"] == ">=0.20.36,<0.21.0"
    payload = publisher.prepare_catalog(exported, "a" * 40, 1234567, transport)
    assert payload["entries"] == exported["entries"]
    assert payload["schema_version"] == 1
    assert "authority" not in payload
    assert payload["expires_at"] == 1234567 + publisher.VALIDITY_SECONDS


def test_explicit_selection_does_not_compile_unselected_sources():
    index, catalog, transport, _ = fixture()
    second = "dcc-mcp-unselected"
    index["sources"].append({"name": second, "repository": f"dcc-mcp/{second}", "pypi_project": second})
    entry = copy.deepcopy(catalog["entries"][0])
    entry.update({"name": second, "url": f"https://github.com/dcc-mcp/{second}"})
    entry["install"].update({"pip_package": second})
    catalog["entries"].append(entry)

    report = prepare(index, catalog, transport, {NAME: VERSION})

    assert [item["name"] for item in report["candidates"]] == [NAME]
    assert all(second not in url for url in transport.calls)


def test_discovery_uses_bounded_concurrency_and_records_elapsed_deadline(monkeypatch):
    index, catalog, transport, _ = fixture()
    second = "dcc-mcp-slow"
    index["sources"].append({"name": second, "repository": f"dcc-mcp/{second}", "pypi_project": second})
    entry = copy.deepcopy(catalog["entries"][0])
    entry.update({"name": second, "url": f"https://github.com/dcc-mcp/{second}"})
    entry["install"].update({"pip_package": second})
    catalog["entries"].append(entry)
    release_slow = threading.Event()
    both_started = threading.Event()
    lock = threading.Lock()
    active = 0
    peak = 0

    def prepare_candidate(source, *args, **kwargs):
        nonlocal active, peak
        with lock:
            active += 1
            peak = max(peak, active)
            if active == 2:
                both_started.set()
        try:
            if source["name"] == second:
                release_slow.wait(timeout=1)
            else:
                both_started.wait(timeout=1)
            return {"name": source["name"]}
        finally:
            with lock:
                active -= 1

    monkeypatch.setattr(candidates, "_candidate", prepare_candidate)
    try:
        report = candidates.prepare_candidates(
            index,
            catalog,
            {},
            1234567,
            transport,
            allow_source_failures=True,
            max_workers=2,
            discovery_timeout_seconds=0.05,
        )
    finally:
        release_slow.set()

    assert peak == 2
    assert [item["name"] for item in report["candidates"]] == [NAME]
    assert report["blocked_sources"] == [
        {
            "name": second,
            "reason": "discovery deadline reached before source verification completed",
        }
    ]


@pytest.mark.parametrize(
    ("requirement", "code"),
    [
        ("dcc-mcp-core>=0.19.45,<1.0.0", "core_upper_bound_too_wide"),
        ("dcc-mcp-core>=0.20.36", "core_missing_upper_bound"),
        (None, "core_requirement_missing_ambiguous_or_conditional"),
        (
            ["dcc-mcp-core>=0.20.0,<0.21.0", "dcc_mcp_core>=0.20.2,<0.21.0"],
            "core_requirement_missing_ambiguous_or_conditional",
        ),
        ('dcc-mcp-core>=0.20.0,<0.21.0; python_version > "3.8"', "core_requirement_missing_ambiguous_or_conditional"),
    ],
)
def test_invalid_core_claim_blocks_export_without_inventing_bounds(requirement, code):
    index, catalog, transport, _ = fixture(requirement)
    report = prepare(index, catalog, transport, {NAME: VERSION})
    item = report["candidates"][0]
    assert item["status"] == "blocked"
    assert code in item["blockers"]
    assert item["catalog_entry"] is None
    with pytest.raises(publisher.CatalogPreparationError, match="promotion blockers"):
        candidates.export_catalog(report)


@pytest.mark.parametrize("field", ["repository", "pypi_project", "name", "url"])
def test_index_cannot_rebind_an_existing_entry_or_supply_an_arbitrary_url(field):
    index, catalog, transport, _ = fixture()
    index["sources"][0][field] = "attacker/other"
    with pytest.raises(publisher.CatalogPreparationError):
        prepare(index, catalog, transport)
    assert not transport.calls


def test_duplicate_sources_and_unknown_selection_fail_before_network():
    index, catalog, transport, _ = fixture()
    index["sources"].append(copy.deepcopy(index["sources"][0]))
    with pytest.raises(publisher.CatalogPreparationError, match="uniquely bind"):
        prepare(index, catalog, transport)
    index["sources"].pop()
    with pytest.raises(publisher.CatalogPreparationError, match="belong to"):
        prepare(index, catalog, transport, {"dcc-mcp-unknown": VERSION})
    assert not transport.calls


@pytest.mark.parametrize("version", ["latest", "main", "0.11", "0.11.0rc1", "v0.11.0", "0.11.0/../json"])
def test_floating_or_unsupported_versions_are_rejected(version):
    index, catalog, transport, _ = fixture()
    with pytest.raises(publisher.CatalogPreparationError, match="exact stable"):
        prepare(index, catalog, transport, {NAME: version})
    assert not transport.calls


@pytest.mark.parametrize(
    "mutation", ["yanked", "digest", "identity", "requires_python", "size", "missing", "duplicate"]
)
def test_publisher_artifact_validation_is_not_bypassed(mutation):
    index, catalog, transport, pypi = fixture()
    artifact = pypi["urls"][0]
    if mutation == "yanked":
        artifact["yanked"] = True
    elif mutation == "digest":
        artifact["digests"]["sha256"] = "0" * 64
    elif mutation == "identity":
        pypi["info"]["name"] = "unrelated"
    elif mutation == "requires_python":
        artifact["requires_python"] = ">=3.7"
    elif mutation == "size":
        artifact["size"] += 1
    elif mutation == "missing":
        pypi["urls"] = []
    else:
        pypi["urls"].append(copy.deepcopy(artifact))
    transport.responses[PYPI_URL] = json.dumps(pypi).encode()
    with pytest.raises(publisher.CatalogPreparationError):
        prepare(index, catalog, transport, {NAME: VERSION})


def test_packaged_host_matrix_is_digest_bound_but_not_live_compatibility():
    index, catalog, transport, _ = fixture(compatibility=True)
    index["sources"][0]["compatibility_path"] = "dcc_mcp_openusd/compat_matrix.json"
    evidence = prepare(index, catalog, transport)["candidates"][0]["compatibility"]
    assert evidence["packaged_compatibility"]["document"]["hosts"] == ["1.0.x"]
    assert len(evidence["packaged_compatibility"]["sha256"]) == 64
    assert evidence["host_status"] == "not_checked"


@pytest.mark.parametrize("path", ["../compat.json", "/tmp/compat.json", "dcc_mcp_openusd/../compat.json"])
def test_compatibility_path_cannot_escape_verified_archive(path):
    index, catalog, transport, _ = fixture()
    index["sources"][0]["compatibility_path"] = path
    with pytest.raises(publisher.CatalogPreparationError, match="relative JSON"):
        prepare(index, catalog, transport)
    assert not transport.calls


def test_missing_indexed_compatibility_fails_closed():
    index, catalog, transport, _ = fixture()
    index["sources"][0]["compatibility_path"] = "dcc_mcp_openusd/compat_matrix.json"
    with pytest.raises(publisher.CatalogPreparationError, match="missing"):
        prepare(index, catalog, transport)


def test_policy_and_downgrade_are_not_overridden_by_new_release_metadata():
    index, catalog, transport, _ = fixture()
    catalog["entries"][0]["version"] = "0.12.0"
    catalog["entries"][0]["policy"] = {"installation": "not_available", "reason": "Known host regression"}
    item = prepare(index, catalog, transport)["candidates"][0]
    assert set(item["blockers"]) == {
        "candidate_older_than_approved",
        "installation_policy_not_available",
        "curated_policy_requires_review",
    }
    assert item["catalog_entry"] is None


def test_network_failure_is_not_reported_as_latest_or_a_successful_observation():
    index, catalog, transport, _ = fixture()
    transport.responses[LATEST_RELEASE_URL] = publisher.CatalogPreparationError("HTTP verification failed")
    with pytest.raises(publisher.CatalogPreparationError, match="invalid remote JSON metadata"):
        prepare(index, catalog, transport)


def test_cli_failure_preserves_previous_output_and_inputs(tmp_path, monkeypatch):
    index, catalog, transport, _ = fixture("dcc-mcp-core>=0.20.36,<1.0.0")
    monkeypatch.setattr(publisher, "HttpTransport", lambda token: transport)
    index_path, catalog_path = tmp_path / "index.json", tmp_path / "catalog.json"
    report_path, export_path = tmp_path / "report.json", tmp_path / "export.json"
    index_path.write_text(json.dumps(index), encoding="utf-8")
    catalog_path.write_text(json.dumps(catalog), encoding="utf-8")
    report_path.write_text("old report", encoding="utf-8")
    export_path.write_text("old export", encoding="utf-8")
    args = ["--index", str(index_path), "--catalog", str(catalog_path), "--output", str(report_path)]
    assert candidates.main([*args, "--select", f"{NAME}=={VERSION}", "--catalog-output", str(export_path)]) == 1
    assert report_path.read_text(encoding="utf-8") == "old report"
    assert export_path.read_text(encoding="utf-8") == "old export"
    assert candidates.main([*args, "--output", str(catalog_path)]) == 1
    assert json.loads(catalog_path.read_text(encoding="utf-8")) == catalog


def test_automatic_cli_requires_provenance_before_network_or_output(tmp_path, monkeypatch):
    index, catalog, _, _ = fixture()
    index_path = tmp_path / "index.json"
    catalog_path = tmp_path / "catalog.json"
    report_path = tmp_path / "report.json"
    index_path.write_text(json.dumps(index), encoding="utf-8")
    catalog_path.write_text(json.dumps(catalog), encoding="utf-8")
    monkeypatch.setattr(
        publisher,
        "HttpTransport",
        lambda token: pytest.fail("incompatible automatic options must fail before network access"),
    )

    status = candidates.main(
        [
            "--index",
            str(index_path),
            "--catalog",
            str(catalog_path),
            "--output",
            str(report_path),
            "--automatic-only",
        ]
    )

    assert status == 1
    assert not report_path.exists()


def test_existing_legacy_curated_catalog_still_prepares_without_index():
    _, catalog, transport, _ = fixture()
    entry = catalog["entries"][0]
    entry["version"] = VERSION
    entry["install"]["url"] = WHEEL_URL
    entry["install"]["sha256"] = hashlib.sha256(transport.responses[WHEEL_URL]).hexdigest()
    payload = publisher.prepare_catalog(catalog, "a" * 40, 1234567, transport)
    assert "core_requirement" not in payload["entries"][0]
    assert payload["entries"][0]["min_core_version"] == "0.19.45"
    assert LATEST_URL not in transport.calls


def test_repository_index_is_only_bindings_without_release_pins():
    root = Path(__file__).resolve().parents[1]
    index = json.loads((root / "compatibility/adapter-release-index.json").read_text(encoding="utf-8"))
    catalog = publisher._load_document((root / "dcc-mcp-catalog.yml").read_text(encoding="utf-8"))
    installable = {entry["name"] for entry in catalog["entries"] if entry.get("install", {}).get("type") == "pip"}
    assert {source["name"] for source in index["sources"]} == installable
    assert all(source.get("automatic") is True for source in index["sources"])
    assert all("version" not in source and "sha256" not in source for source in index["sources"])
    assert next(source for source in index["sources"] if source["name"] == "dcc-mcp-houdini")["automatic"] is True


def test_same_approved_version_cannot_replace_digest_or_move_pinned_commit():
    index, catalog, transport, _ = fixture()
    entry = catalog["entries"][0]
    entry["version"] = VERSION
    entry["install"]["instructions_url"] = RUNBOOK_URL.replace(COMMIT, "c" * 40)
    item = prepare(index, catalog, transport, {NAME: VERSION})["candidates"][0]
    assert set(item["blockers"]) == {
        "artifact_changed_for_approved_version",
        "release_commit_changed_for_approved_version",
    }
    assert item["catalog_entry"] is None


def test_same_version_keeps_schema_digest_and_does_not_invent_a_release_declaration():
    index, catalog, transport, _ = fixture()
    entry = catalog["entries"][0]
    entry["version"] = VERSION
    entry["install"]["url"] = WHEEL_URL
    entry["install"]["sha256"] = hashlib.sha256(transport.responses[WHEEL_URL]).hexdigest()
    entry["install"]["sop_schema_digest"] = "c" * 64
    item = prepare(index, catalog, transport)["candidates"][0]
    assert item["catalog_entry"]["install"]["sop_schema_digest"] == "c" * 64
    assert "sop_version" not in item["catalog_entry"]["install"]


def test_verified_refresh_preserves_curated_install_sop_metadata():
    """A refreshed pin must not drop the install-contract fields it inherited."""
    index, catalog, transport, _ = fixture()
    index["sources"][0]["automatic"] = True
    entry = catalog["entries"][0]
    entry["install"]["sop_version"] = 1
    entry["install"]["sop_schema_digest"] = "c" * 64

    report = candidates.prepare_candidates(
        index, catalog, {}, 1234567, transport, automatic_only=True, provenance_verifier=lambda *args: None
    )
    item = report["candidates"][0]
    assert item["blockers"] == []
    assert item["catalog_entry"]["install"]["sop_version"] == 1
    assert item["catalog_entry"]["install"]["sop_schema_digest"] == "c" * 64

    updated = candidates.export_automatic_catalog(report, catalog)
    assert updated["entries"][0]["install"]["sop_version"] == 1
    assert updated["entries"][0]["install"]["sop_schema_digest"] == "c" * 64


@pytest.mark.parametrize("version", [True, "1", 1.0, 2])
def test_index_version_is_strict_integer_one(version):
    index, catalog, transport, _ = fixture()
    index["schema_version"] = version
    with pytest.raises(publisher.CatalogPreparationError, match="schema"):
        prepare(index, catalog, transport)
    assert not transport.calls


@pytest.mark.parametrize("field,value", [("install", []), ("policy", []), ("description", None)])
def test_malformed_approved_entry_fails_before_network(field, value):
    index, catalog, transport, _ = fixture()
    catalog["entries"][0][field] = value
    with pytest.raises(publisher.CatalogPreparationError, match="metadata or policy"):
        prepare(index, catalog, transport)
    assert not transport.calls


def test_reports_conform_to_closed_schema_and_never_claim_install_authority():
    jsonschema = pytest.importorskip("jsonschema")
    schema_path = Path(__file__).resolve().parents[1] / "contracts/adapter-release-candidate-v2.schema.json"
    schema = json.loads(schema_path.read_text(encoding="utf-8"))
    validator = jsonschema.Draft202012Validator(schema)
    validator.check_schema(schema)
    for requirement in ("dcc-mcp-core>=0.20.36,<0.21.0", "dcc-mcp-core>=0.20.36,<1.0.0"):
        index, catalog, transport, _ = fixture(requirement, compatibility=True)
        index["sources"][0]["compatibility_path"] = "dcc_mcp_openusd/compat_matrix.json"
        report = prepare(index, catalog, transport)
        assert report["schema_version"] == 2
        validator.validate(report)
        invalid = copy.deepcopy(report)
        invalid["authority"] = "official_verified"
        assert list(validator.iter_errors(invalid))
        invalid = copy.deepcopy(report)
        invalid["latest_checked"] = True
        assert list(validator.iter_errors(invalid))
        invalid = copy.deepcopy(report)
        invalid["candidates"][0]["compatibility"]["host_status"] = "available"
        assert list(validator.iter_errors(invalid))
        invalid = copy.deepcopy(report)
        invalid["candidates"][0]["compatibility"]["core_bounds"]["install_authorized"] = True
        assert list(validator.iter_errors(invalid))
        for field in ("metadata_sha256", "github_release"):
            invalid = copy.deepcopy(report)
            invalid["candidates"][0].pop(field)
            assert list(validator.iter_errors(invalid))
        invalid = copy.deepcopy(report)
        invalid["candidates"][0]["compatibility"].pop("wheel_metadata_sha256")
        assert list(validator.iter_errors(invalid))

    report["blocked_sources"] = [{"name": NAME, "reason": "latest release unavailable"}]
    validator.validate(report)
    blocked_only = copy.deepcopy(report)
    blocked_only["candidates"] = []
    validator.validate(blocked_only)
    invalid = copy.deepcopy(report)
    invalid["blocked_sources"][0]["authorized"] = True
    assert list(validator.iter_errors(invalid))


@pytest.mark.parametrize(
    "requirement",
    [
        "dcc-mcp-core @ https://example.com/a>=0.20.0,<0.21.0",
        "dcc-mcp-core@https://example.com/a>=0.20.0,<0.21.0",
        "DCC.__MCP_-CORE@https://example.com/core.whl",
        "dcc-mcp-core nonsense>=0.20.0,<0.21.0",
        "dcc-mcp-core (>=0.20.0,<0.21.0",
        "dcc-mcp-core >=0.20.0,,<0.21.0",
        "dcc-mcp-core >=0.20.0,<0.21.0,",
        "dcc-mcp-core~=0.20",
        "dcc-mcp-core==0.20.*",
        "dcc-mcp-core>=0.20.0rc1,<0.21.0",
    ],
)
def test_policy_parser_does_not_replace_requirement_syntax_validation(requirement):
    index, catalog, transport, _ = fixture(requirement)
    item = prepare(index, catalog, transport, {NAME: VERSION})["candidates"][0]
    assert item["blockers"] == ["core_requirement_invalid_syntax"]
    assert item["catalog_entry"] is None


def test_empty_core_range_is_not_exportable():
    index, catalog, transport, _ = fixture("dcc-mcp-core>0.20.0,<=0.20.0")
    item = prepare(index, catalog, transport, {NAME: VERSION})["candidates"][0]
    assert item["blockers"] == ["core_empty_range"]
    assert item["catalog_entry"] is None


def test_valid_parenthesized_requirement_preserves_existing_bound_policy():
    index, catalog, transport, _ = fixture("dcc-mcp-core (>=0.20.36, <0.21.0)")
    item = prepare(index, catalog, transport, {NAME: VERSION})["candidates"][0]
    assert not item["blockers"]
    assert item["catalog_entry"]["core_requirement"] == ">=0.20.36,<0.21.0"


def test_entrypoint_metadata_preserves_case_and_rejects_default_inheritance():
    index, catalog, transport, _ = fixture(entry_points="[console_scripts]\nMixedCase = dcc_mcp_openusd.cli:main\n")
    item = prepare(index, catalog, transport)["candidates"][0]
    assert "MixedCase" in item["compatibility"]["entry_points"]["console_scripts"]
    index, catalog, transport, _ = fixture(entry_points="[DEFAULT]\nphantom = bad\n[console_scripts]\nReal = good\n")
    with pytest.raises(publisher.CatalogPreparationError, match="DEFAULT"):
        prepare(index, catalog, transport)


@pytest.mark.parametrize("field", ["url", "pip_package"])
def test_nonstring_source_binding_fails_cleanly(field):
    index, catalog, transport, _ = fixture()
    target = catalog["entries"][0] if field == "url" else catalog["entries"][0]["install"]
    target[field] = None
    with pytest.raises(publisher.CatalogPreparationError):
        prepare(index, catalog, transport)
    assert not transport.calls


def test_recorded_public_pilot_preserves_blockers_without_becoming_offline_authority():
    jsonschema = pytest.importorskip("jsonschema")
    root = Path(__file__).resolve().parents[1]
    report = json.loads(
        (root / "tests/fixtures/release-index/public-observation-2026-10-13.json").read_text(encoding="utf-8")
    )
    schema = json.loads((root / "contracts/adapter-release-candidate-v1.schema.json").read_text(encoding="utf-8"))
    jsonschema.Draft202012Validator(schema).validate(report)
    assert {item["name"] for item in report["candidates"]} == {"dcc-mcp-freecad", "dcc-mcp-openusd"}
    for item in report["candidates"]:
        assert item["blockers"] == ["core_upper_bound_too_wide"]
        assert item["catalog_entry"] is None
        assert item["provenance"]["verification"] == "not_checked"
    with pytest.raises(publisher.CatalogPreparationError):
        candidates.export_catalog(report)


def test_unchanged_core_requirement_is_not_reported_as_a_change():
    index, catalog, transport, _ = fixture()
    catalog["entries"][0]["core_requirement"] = ">=0.20.36,<0.21.0"
    item = prepare(index, catalog, transport)["candidates"][0]
    assert item["catalog_entry"]["core_requirement"] == catalog["entries"][0]["core_requirement"]
    assert "core_requirement" not in item["changes"]
    assert item["compatibility"]["core_bounds"]["ok"] is True


@pytest.mark.parametrize("name", ["dcc--mcp--core", "DCC.__MCP_-CORE", "dcc_mcp_core", "DCC.MCP.CORE"])
def test_equivalent_core_distribution_names_preserve_declared_bounds(name):
    declaration = name + ">=0.20.36,<0.21.0"
    index, catalog, transport, _ = fixture(declaration)
    report = prepare(index, catalog, transport, {NAME: VERSION})
    item = report["candidates"][0]
    assert item["blockers"] == []
    assert item["compatibility"]["core_bounds"]["declaration"] == declaration
    assert candidates.export_catalog(report)["entries"][0]["core_requirement"] == ">=0.20.36,<0.21.0"


@pytest.mark.parametrize(
    "other",
    [
        "dcc--mcp--core>=0.21.0,<0.22.0",
        "DCC.__MCP_-CORE>=0.21.0,<0.22.0",
        "dcc-mcp-core@https://example.com/core.whl",
        "dcc--mcp--core[extra]>=0.20.36,<0.21.0",
        'dcc--mcp--core>=0.21.0,<0.22.0; python_version >= "3.9"',
    ],
)
def test_equivalent_or_direct_core_requirements_cannot_hide_duplicate_declarations(other):
    index, catalog, transport, _ = fixture(["dcc-mcp-core>=0.20.36,<0.21.0", other])
    report = prepare(index, catalog, transport, {NAME: VERSION})
    item = report["candidates"][0]
    assert item["blockers"] == ["core_requirement_missing_ambiguous_or_conditional"]
    assert item["catalog_entry"] is None
    with pytest.raises(publisher.CatalogPreparationError, match="promotion blockers"):
        candidates.export_catalog(report)


@pytest.mark.parametrize("name", ["dcc-mcp-core-extra", "dcc-mcp-core2", "dcc-mcp-core.tools"])
def test_distinct_core_prefixed_distributions_do_not_create_false_duplicates(name):
    index, catalog, transport, _ = fixture(["dcc-mcp-core>=0.20.36,<0.21.0", name + ">=1.0.0"])
    report = prepare(index, catalog, transport, {NAME: VERSION})
    assert report["candidates"][0]["blockers"] == []
    assert candidates.export_catalog(report)["entries"][0]["core_requirement"] == ">=0.20.36,<0.21.0"
