"""Tests for the sidecar ``--metadata-file`` writer and launcher plumbing."""

from __future__ import annotations

import json
import os
from pathlib import Path

import pytest

from dcc_mcp_core.host import sidecar_metadata
import dcc_mcp_core.install_lifecycle as lifecycle

BRIDGE_URL = "http://127.0.0.1:27210/mcp"
CONTRACT_FIXTURE = (
    Path(__file__).resolve().parent.parent
    / "crates"
    / "dcc-mcp-sidecar"
    / "tests"
    / "fixtures"
    / "native_metadata_sample.json"
)


def test_writer_output_matches_the_fixture_the_sidecar_parser_accepts(tmp_path: Path) -> None:
    target = tmp_path / "native-mcp.json"
    sidecar_metadata.write_sidecar_metadata_file(
        target,
        {
            "native_mcp_bridge": "serving",
            "native_mcp_bridge_url": BRIDGE_URL,
            "native_mcp_bridge_tool_level": "read_write",
            "native_mcp_bridge_token_mode": "per_open",
            "native_mcp_bridge_probed_at_unix": 1764990000,
            "native_mcp_assistant": "",
        },
        seq=7,
        writer_pid=4242,
        probed_at_unix=1764990000,
    )
    assert json.loads(target.read_text(encoding="ascii")) == json.loads(CONTRACT_FIXTURE.read_text(encoding="utf-8"))


def test_writer_replaces_the_file_atomically_with_one_schema_1_sample(tmp_path: Path) -> None:
    target = tmp_path / "maya" / "native-mcp.json"

    first = sidecar_metadata.write_sidecar_metadata_file(
        target,
        {"native_mcp_bridge": "serving", "native_mcp_bridge_url": BRIDGE_URL},
        seq=1,
        probed_at_unix=1764990000,
    )
    second = sidecar_metadata.write_sidecar_metadata_file(
        target,
        {"native_mcp_bridge": "stopped", "native_mcp_bridge_url": ""},
        seq=2,
        probed_at_unix=1764990005,
    )

    on_disk = json.loads(target.read_text(encoding="ascii"))
    assert on_disk == second
    assert on_disk == {
        "schema": 1,
        "writer_pid": os.getpid(),
        "seq": 2,
        "probed_at_unix": 1764990005,
        "metadata": {"native_mcp_bridge": "stopped", "native_mcp_bridge_url": ""},
    }
    assert first["seq"] == 1
    assert sorted(path.name for path in target.parent.iterdir()) == ["native-mcp.json"]


def test_writer_coerces_values_and_accepts_an_explicit_writer(tmp_path: Path) -> None:
    sample = sidecar_metadata.write_sidecar_metadata_file(
        str(tmp_path / "houdini.json"),
        {"native_mcp_bridge_probed_at_unix": 1764990000},
        seq=0,
        writer_pid=4242,
    )
    assert sample["writer_pid"] == 4242
    assert sample["metadata"] == {"native_mcp_bridge_probed_at_unix": "1764990000"}
    assert isinstance(sample["probed_at_unix"], int)


@pytest.mark.parametrize(
    ("kwargs", "message"),
    [
        ({"seq": -1}, "seq"),
        ({"seq": True}, "seq"),
        ({"seq": 1, "writer_pid": 0}, "writer_pid"),
        ({"seq": 1, "probed_at_unix": -5}, "probed_at_unix"),
    ],
)
def test_invalid_envelopes_are_rejected_before_writing(tmp_path: Path, kwargs, message) -> None:
    target = tmp_path / "blender.json"
    with pytest.raises(ValueError, match=message):
        sidecar_metadata.write_sidecar_metadata_file(target, {"native_mcp_bridge": "serving"}, **kwargs)
    assert not target.exists()
    assert list(tmp_path.iterdir()) == []


def test_launcher_passes_the_metadata_file_only_when_requested(tmp_path: Path) -> None:
    metadata_file = tmp_path / "native-mcp.json"
    with_file = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="qtserver://127.0.0.1:7001",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        metadata_file=metadata_file,
    )
    assert with_file["success"] is True
    command = with_file["command"]
    flag_index = command.index(sidecar_metadata.SIDECAR_METADATA_FLAG)
    assert Path(command[flag_index + 1]) == metadata_file.resolve()
    assert Path(with_file["metadata_file"]) == metadata_file.resolve()

    without = lifecycle.build_sidecar_command(
        dcc_type="photoshop",
        host_rpc="ws://127.0.0.1:9000",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
    )
    assert sidecar_metadata.SIDECAR_METADATA_FLAG not in without["command"]
    assert without["metadata_file"] is None


def test_samples_are_cumulative_so_a_skipped_replacement_loses_nothing(tmp_path: Path) -> None:
    target = tmp_path / "native-mcp.json"
    write = sidecar_metadata.write_sidecar_metadata_file
    write(target, {"native_mcp_bridge": "serving", "native_mcp_bridge_url": BRIDGE_URL}, seq=1)
    # seq 2 clears the URL; seq 3 replaces the file before the sidecar read seq 2.
    write(target, {"native_mcp_bridge_url": ""}, seq=2)
    latest = write(target, {"native_mcp_bridge": "stopped"}, seq=3)

    assert latest["metadata"] == {"native_mcp_bridge": "stopped", "native_mcp_bridge_url": ""}
    assert json.loads(target.read_text(encoding="ascii")) == latest


def test_a_different_writer_starts_from_an_empty_sample(tmp_path: Path) -> None:
    target = tmp_path / "native-mcp.json"
    sidecar_metadata.write_sidecar_metadata_file(
        target, {"native_mcp_bridge": "serving", "native_mcp_assistant": "enabled"}, seq=9, writer_pid=111
    )
    fresh = sidecar_metadata.write_sidecar_metadata_file(
        target, {"native_mcp_bridge": "stopped"}, seq=1, writer_pid=222
    )
    assert fresh["metadata"] == {"native_mcp_bridge": "stopped"}


def test_a_corrupt_previous_file_is_replaced_instead_of_merged(tmp_path: Path) -> None:
    target = tmp_path / "native-mcp.json"
    target.write_text("{ truncated", encoding="ascii")
    sample = sidecar_metadata.write_sidecar_metadata_file(target, {"native_mcp_bridge": "serving"}, seq=1)
    assert sample["metadata"] == {"native_mcp_bridge": "serving"}


def test_writer_and_launcher_resolve_home_relative_paths_identically(tmp_path: Path, monkeypatch) -> None:
    home = tmp_path / "home"
    home.mkdir()
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("USERPROFILE", str(home))
    workdir = tmp_path / "cwd"
    workdir.mkdir()
    monkeypatch.chdir(workdir)

    sidecar_metadata.write_sidecar_metadata_file("~/dcc/native-mcp.json", {"native_mcp_bridge": "serving"}, seq=1)
    contract = lifecycle.build_sidecar_command(
        dcc_type="houdini",
        host_rpc="qtserver://127.0.0.1:7002",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        metadata_file="~/dcc/native-mcp.json",
    )

    watched = Path(contract["metadata_file"])
    assert watched.is_file()
    assert watched == (home / "dcc" / "native-mcp.json").resolve()
    assert not (workdir / "~").exists()


def test_writer_updates_the_symlink_target_the_launcher_watches(tmp_path: Path) -> None:
    real = tmp_path / "real.json"
    link = tmp_path / "link.json"
    sidecar_metadata.write_sidecar_metadata_file(real, {"native_mcp_bridge": "serving"}, seq=1)
    try:
        link.symlink_to(real)
    except (OSError, NotImplementedError):
        pytest.skip("symlinks are not available on this host")

    sidecar_metadata.write_sidecar_metadata_file(link, {"native_mcp_bridge": "stopped"}, seq=2)

    assert link.is_symlink()
    assert json.loads(real.read_text(encoding="ascii"))["metadata"]["native_mcp_bridge"] == "stopped"
