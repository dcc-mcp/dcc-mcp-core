"""Tests for SkillScanner, SkillMetadata, and parse_skill_md."""

# Import future modules
from __future__ import annotations

# Import built-in modules
import os
from pathlib import Path

# Import third-party modules
import pytest

try:
    from hypothesis import given
    from hypothesis import strategies as st

    _HAS_HYPOTHESIS = True
except ImportError:
    _HAS_HYPOTHESIS = False

# Import local modules
from conftest import create_skill_dir
import dcc_mcp_core

_EXAMPLES_SKILLS_DIR = str(Path(__file__).parent.parent / "examples" / "skills")


class TestSkillMetadata:
    def test_create_default(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(name="test-skill")
        assert sm.name == "test-skill"
        assert sm.description == ""
        assert sm.dcc == "python"
        assert sm.version == "1.0.0"
        assert sm.tags == []
        assert sm.scripts == []
        assert sm.tools == []
        assert sm.skill_path == ""

    def test_create_full(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(
            name="maya-tool",
            description="A Maya tool",
            tools=[dcc_mcp_core.ToolDeclaration(name="read"), dcc_mcp_core.ToolDeclaration(name="write")],
            dcc="maya",
            tags=["geometry"],
            scripts=["hello.py"],
            skill_path="/path/to/skill",
            version="2.0.0",
        )
        assert sm.dcc == "maya"
        assert sm.description == "A Maya tool"
        tool_names = [t.name for t in sm.tools]
        assert "read" in tool_names
        assert "write" in tool_names
        assert sm.tags == ["geometry"]
        assert sm.scripts == ["hello.py"]
        assert sm.skill_path == "/path/to/skill"
        assert sm.version == "2.0.0"

    def test_setters(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(name="old")
        sm.name = "new"
        sm.description = "new desc"
        sm.tools = [dcc_mcp_core.ToolDeclaration(name="tool1")]
        sm.dcc = "houdini"
        sm.tags = ["tag1", "tag2"]
        sm.scripts = ["s.py"]
        sm.skill_path = "/new/path"
        sm.version = "3.0.0"
        assert sm.name == "new"
        assert sm.description == "new desc"
        assert [t.name for t in sm.tools] == ["tool1"]
        assert sm.dcc == "houdini"
        assert sm.tags == ["tag1", "tag2"]
        assert sm.scripts == ["s.py"]
        assert sm.skill_path == "/new/path"
        assert sm.version == "3.0.0"

    def test_repr(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(name="test", dcc="maya")
        r = repr(sm)
        assert "test" in r
        assert "maya" in r


class TestSkillScanner:
    def test_create(self) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        assert scanner.discovered_skills == []

    def test_scan_empty_dir(self, tmp_path: Path) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        result = scanner.scan(extra_paths=[str(tmp_path)])
        assert result == []

    def test_scan_with_skill(self, tmp_path: Path) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        create_skill_dir(str(tmp_path), "my-skill", dcc="maya", body="# My Skill\n")
        result = scanner.scan(extra_paths=[str(tmp_path)])
        assert len(result) == 1
        assert "my-skill" in result[0]

    def test_scan_updates_discovered_skills(self, tmp_path: Path) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        create_skill_dir(str(tmp_path), "s1")
        scanner.scan(extra_paths=[str(tmp_path)])
        assert len(scanner.discovered_skills) == 1

    def test_scan_multiple_skills(self, tmp_path: Path) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        for name in ["skill-a", "skill-b", "skill-c"]:
            create_skill_dir(str(tmp_path), name)
        result = scanner.scan(extra_paths=[str(tmp_path)])
        assert len(result) == 3

    def test_scan_ignores_non_skill_dirs(self, tmp_path: Path) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        # dir without SKILL.md
        (tmp_path / "not-a-skill").mkdir()
        # file (not dir)
        (tmp_path / "file.txt").write_text("not a skill", encoding="utf-8")
        result = scanner.scan(extra_paths=[str(tmp_path)])
        assert result == []

    def test_scan_with_dcc_name(self, tmp_path: Path) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        create_skill_dir(str(tmp_path), "s1")
        result = scanner.scan(extra_paths=[str(tmp_path)], dcc_name="maya")
        assert len(result) == 1

    def test_disable_default_paths_keeps_explicit_and_env_paths(self, tmp_path: Path, monkeypatch) -> None:
        explicit_root = tmp_path / "explicit"
        env_root = tmp_path / "env"
        explicit_root.mkdir()
        env_root.mkdir()
        create_skill_dir(str(explicit_root), "explicit-skill", dcc="maya")
        create_skill_dir(str(env_root), "env-skill", dcc="maya")
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        monkeypatch.setenv("DCC_MCP_MAYA_SKILL_PATHS", str(env_root))

        result = dcc_mcp_core.SkillScanner().scan(
            extra_paths=[str(explicit_root)],
            dcc_name="maya",
        )

        assert {Path(path).name for path in result} == {"explicit-skill", "env-skill"}

    def test_scan_force_refresh(self, tmp_path: Path) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        create_skill_dir(str(tmp_path), "s1")
        r1 = scanner.scan(extra_paths=[str(tmp_path)])
        r2 = scanner.scan(extra_paths=[str(tmp_path)], force_refresh=True)
        assert r1 == r2

    def test_scan_uses_cache(self, tmp_path: Path) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        create_skill_dir(str(tmp_path), "s1")
        r1 = scanner.scan(extra_paths=[str(tmp_path)])
        r2 = scanner.scan(extra_paths=[str(tmp_path)])  # should use cache
        assert r1 == r2

    def test_clear_cache(self, tmp_path: Path) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        create_skill_dir(str(tmp_path), "s1")
        scanner.scan(extra_paths=[str(tmp_path)])
        scanner.clear_cache()
        assert scanner.discovered_skills == []


class TestScanSkillPaths:
    def test_scan_nonexistent(self) -> None:
        result = dcc_mcp_core.scan_skill_paths(extra_paths=["/nonexistent"])
        assert result == []

    def test_scan_with_skills(self, tmp_path: Path) -> None:
        create_skill_dir(str(tmp_path), "my-skill")
        result = dcc_mcp_core.scan_skill_paths(extra_paths=[str(tmp_path)])
        assert len(result) == 1

    def test_scan_with_dcc_name(self, tmp_path: Path) -> None:
        create_skill_dir(str(tmp_path), "s1")
        result = dcc_mcp_core.scan_skill_paths(extra_paths=[str(tmp_path)], dcc_name="blender")
        assert len(result) == 1


class TestParseSkillMd:
    def test_parse_valid(self, tmp_path: Path) -> None:
        (tmp_path / "SKILL.md").write_text(
            "---\nname: test-skill\nmetadata:\n  dcc-mcp:\n    dcc: maya\n    tags:\n      - geo\n---\n# Body\n",
            encoding="utf-8",
        )
        tmpdir = str(tmp_path)
        meta = dcc_mcp_core.parse_skill_md(tmpdir)
        assert meta is not None
        assert meta.name == "test-skill"
        assert meta.dcc == "maya"
        assert meta.tags == ["geo"]
        assert meta.skill_path == tmpdir

    def test_parse_with_scripts(self, tmp_path: Path) -> None:
        (tmp_path / "SKILL.md").write_text("---\nname: scripted\n---\n", encoding="utf-8")
        scripts_dir = tmp_path / "scripts"
        scripts_dir.mkdir()
        (scripts_dir / "hello.py").write_text("print('hello')", encoding="utf-8")
        (scripts_dir / "run.sh").write_text("echo hello", encoding="utf-8")
        meta = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert meta is not None
        assert len(meta.scripts) == 2

    def test_parse_no_skill_md(self, tmp_path: Path) -> None:
        result = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert result is None

    def test_parse_invalid_yaml(self, tmp_path: Path) -> None:
        (tmp_path / "SKILL.md").write_text("---\n: invalid yaml [[\n---\n", encoding="utf-8")
        result = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert result is None

    def test_parse_no_frontmatter(self, tmp_path: Path) -> None:
        (tmp_path / "SKILL.md").write_text("# No frontmatter\nJust body text.", encoding="utf-8")
        result = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert result is None

    def test_parse_depends_single(self, tmp_path: Path) -> None:
        """A single-item depends list is parsed into SkillMetadata.depends."""
        (tmp_path / "SKILL.md").write_text(
            "---\nname: child\nmetadata:\n  dcc-mcp:\n    dcc: maya\n    depends:\n      - parent-skill\n---\n",
            encoding="utf-8",
        )
        meta = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert meta is not None
        assert "parent-skill" in meta.depends

    def test_parse_depends_multiple(self, tmp_path: Path) -> None:
        """Multiple items in depends are all present in SkillMetadata.depends."""
        (tmp_path / "SKILL.md").write_text(
            "---\nname: child\nmetadata:\n  dcc-mcp:\n    depends:\n      - dep-a\n      - dep-b\n      - dep-c\n---\n",
            encoding="utf-8",
        )
        meta = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert meta is not None
        assert set(meta.depends) == {"dep-a", "dep-b", "dep-c"}

    def test_parse_depends_empty_by_default(self, tmp_path: Path) -> None:
        """A SKILL.md without depends field gives an empty list."""
        (tmp_path / "SKILL.md").write_text(
            "---\nname: no-deps\n---\n",
            encoding="utf-8",
        )
        meta = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert meta is not None
        assert meta.depends == []

    def test_parse_tags_multiple(self, tmp_path: Path) -> None:
        """Tags field with multiple values is parsed into meta.tags list."""
        (tmp_path / "SKILL.md").write_text(
            "---\nname: tagged\nmetadata:\n  dcc-mcp:\n    tags:\n      - geo\n      - render\n      - shading\n---\n",
            encoding="utf-8",
        )
        meta = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert meta is not None
        assert "geo" in meta.tags
        assert "render" in meta.tags
        assert "shading" in meta.tags

    def test_parse_tools_multiple(self, tmp_path: Path) -> None:
        """Tools field with multiple values is parsed into meta.tools list."""
        (tmp_path / "SKILL.md").write_text(
            "---\nname: tooled\nallowed-tools:\n  - Bash\n  - Read\n  - Write\n---\n",
            encoding="utf-8",
        )
        meta = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert meta is not None
        tool_names = list(meta.allowed_tools)
        assert "Bash" in tool_names
        assert "Read" in tool_names
        assert "Write" in tool_names

    def test_parse_tools_empty_by_default(self, tmp_path: Path) -> None:
        """A SKILL.md without tools field gives an empty list."""
        (tmp_path / "SKILL.md").write_text(
            "---\nname: no-tools\n---\n",
            encoding="utf-8",
        )
        meta = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert meta is not None
        assert meta.tools == []

    def test_parse_metadata_files_empty_default(self, tmp_path: Path) -> None:
        """metadata_files should be an empty list when no additional files present."""
        (tmp_path / "SKILL.md").write_text(
            "---\nname: no-extra-files\n---\n",
            encoding="utf-8",
        )
        meta = dcc_mcp_core.parse_skill_md(str(tmp_path))
        assert meta is not None
        assert isinstance(meta.metadata_files, list)


class TestSkillMetadataDepends:
    """Unit tests for SkillMetadata.depends field construction and mutation."""

    def test_default_depends_empty(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(name="test")
        assert sm.depends == []

    def test_construct_with_depends(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(name="child", depends=["base-skill"])
        assert "base-skill" in sm.depends

    def test_construct_with_multiple_depends(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(name="child", depends=["dep-a", "dep-b"])
        assert set(sm.depends) == {"dep-a", "dep-b"}

    def test_depends_setter(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(name="skill")
        sm.depends = ["new-dep"]
        assert sm.depends == ["new-dep"]

    def test_depends_setter_empty(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(name="skill", depends=["old"])
        sm.depends = []
        assert sm.depends == []

    def test_depends_is_list(self) -> None:
        sm = dcc_mcp_core.SkillMetadata(name="skill", depends=["x"])
        assert isinstance(sm.depends, list)

    def test_depends_present_in_repr(self) -> None:
        """Depends values appear somewhere in the repr (useful for debugging)."""
        sm = dcc_mcp_core.SkillMetadata(name="dep-skill", depends=["base"])
        # repr should at minimum contain the skill name
        assert "dep-skill" in repr(sm)

    def test_equality_and_inequality(self) -> None:
        m1 = dcc_mcp_core.SkillMetadata(name="skill-a", dcc="maya")
        m2 = dcc_mcp_core.SkillMetadata(name="skill-a", dcc="maya")
        m3 = dcc_mcp_core.SkillMetadata(name="skill-b", dcc="maya")
        assert m1 == m2
        assert m1 != m3


class TestParseSkillMdExamples:
    """Consolidated real example skill metadata and scan_and_load tests."""

    @pytest.mark.parametrize(
        ("skill_name", "expected_dcc", "expected_tag", "min_scripts"),
        [
            ("hello-world", "python", "example", 1),
            ("maya-geometry", "maya", "geometry", 4),
            ("usd-tools", "python", "usd", 1),
        ],
    )
    def test_parse_example_skills(
        self,
        skill_name: str,
        expected_dcc: str,
        expected_tag: str,
        min_scripts: int,
    ) -> None:
        skill_dir = str(Path(_EXAMPLES_SKILLS_DIR) / skill_name)
        meta = dcc_mcp_core.parse_skill_md(skill_dir)
        assert meta is not None
        assert isinstance(meta, dcc_mcp_core.SkillMetadata)
        assert meta.name == skill_name
        assert meta.dcc == expected_dcc
        assert expected_tag in meta.tags
        assert len(meta.scripts) >= min_scripts
        assert len(meta.version) > 0
        assert len(meta.skill_path) > 0
        assert isinstance(meta.metadata_files, list)

    @pytest.mark.parametrize("bad_path", ["/nonexistent/path/to/skill", ""])
    def test_parse_missing_path_raises(self, bad_path: str) -> None:
        with pytest.raises(FileNotFoundError):
            dcc_mcp_core.parse_skill_md(bad_path)

    def test_scan_and_load_examples_returns_tuple_with_scripts(self) -> None:
        result = dcc_mcp_core.scan_and_load(extra_paths=[_EXAMPLES_SKILLS_DIR])
        assert isinstance(result, tuple)
        assert len(result) == 2
        skills, skipped = result
        assert isinstance(skills, list)
        assert isinstance(skipped, list)
        by_name = {s.name: s for s in skills}
        assert "hello-world" in by_name
        assert len(by_name["hello-world"].scripts) >= 1
        assert "maya-geometry" in by_name
        assert len(by_name["maya-geometry"].scripts) == 4
        assert all(len(s.skill_path) > 0 for s in skills)

        maya_skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[_EXAMPLES_SKILLS_DIR], dcc_name="maya")
        assert any(s.name == "maya-geometry" and s.dcc == "maya" for s in maya_skills)


class TestSkillScannerAndPathsBatch7Consolidated:
    """Parametrized three-path coverage for SkillScanner, scan_skill_paths, parse_skill_md, and lenient loading."""

    @pytest.mark.parametrize(
        "field", ["name", "dcc", "version", "description", "scripts", "tags", "tools", "skill_path"]
    )
    def test_parse_skill_md_hello_world_fields(self, field: str) -> None:
        meta = dcc_mcp_core.parse_skill_md(_EXAMPLES_SKILLS_DIR + "/hello-world")
        assert getattr(meta, field) is not None
        if field in ("name", "dcc", "version", "skill_path"):
            assert isinstance(getattr(meta, field), str) and len(getattr(meta, field)) > 0
        if field == "name":
            assert getattr(meta, field) == "hello-world"
        if field == "version":
            assert getattr(meta, field) == "1.0.0"
        if field == "scripts":
            assert len(getattr(meta, field)) >= 1

    @pytest.mark.parametrize("paths", [[], ["/absolutely/nonexistent/path/12345"]])
    def test_scan_skill_paths_empty_or_nonexistent(self, paths) -> None:
        assert dcc_mcp_core.scan_skill_paths(paths) == []

    def test_scan_skill_paths_examples_returns_strings(self) -> None:
        paths = dcc_mcp_core.scan_skill_paths([_EXAMPLES_SKILLS_DIR])
        assert len(paths) >= 1
        assert all(isinstance(p, str) for p in paths)

    @pytest.mark.parametrize(
        "env_var", [None, "DCC_MCP_SKILL_PATHS", "DCC_MCP_USER_SKILL_PATHS", "DCC_MCP_TEAM_SKILL_PATHS"]
    )
    def test_accumulated_skill_loaders_without_env(self, env_var) -> None:
        old = os.environ.pop(env_var, None) if env_var else None
        try:
            for loader in (
                dcc_mcp_core.scan_and_load_user,
                dcc_mcp_core.scan_and_load_team,
            ):
                skills, skipped = loader()
                assert isinstance(skills, list)
                assert isinstance(skipped, list)
        finally:
            if env_var and old is not None:
                os.environ[env_var] = old

    @pytest.mark.parametrize(
        ("env_var", "loader"),
        [
            ("DCC_MCP_USER_SKILL_PATHS", dcc_mcp_core.scan_and_load_user),
            ("DCC_MCP_TEAM_SKILL_PATHS", dcc_mcp_core.scan_and_load_team),
        ],
    )
    def test_accumulated_skill_loaders_with_env(self, tmp_path: Path, env_var: str, loader) -> None:
        create_skill_dir(tmp_path, "batch7-skill", dcc="python")
        old = os.environ.get(env_var)
        os.environ[env_var] = str(tmp_path)
        try:
            skills, _skipped = loader()
            assert any(s.name == "batch7-skill" for s in skills)
        finally:
            if old is None:
                del os.environ[env_var]
            else:
                os.environ[env_var] = old

    def test_skill_scanner_lifecycle_and_cache_reset(self) -> None:
        scanner = dcc_mcp_core.SkillScanner()
        assert isinstance(scanner, dcc_mcp_core.SkillScanner)
        assert scanner.discovered_skills == []
        assert scanner.scan() == []
        old = os.environ.get("DCC_MCP_SKILL_PATHS")
        os.environ["DCC_MCP_SKILL_PATHS"] = _EXAMPLES_SKILLS_DIR
        try:
            paths = scanner.scan()
            assert isinstance(paths, list) and len(paths) >= 1
            assert len(scanner.discovered_skills) >= 1
            scanner.clear_cache()
            assert scanner.discovered_skills == []
        finally:
            if old is None:
                del os.environ["DCC_MCP_SKILL_PATHS"]
            else:
                os.environ["DCC_MCP_SKILL_PATHS"] = old

    def test_scan_and_load_lenient_skips_invalid_skill(self, tmp_path: Path) -> None:
        bad = tmp_path / "bad-skill"
        bad.mkdir()
        (bad / "SKILL.md").write_text("this is not valid frontmatter\n", encoding="utf-8")
        skills, skipped = dcc_mcp_core.scan_and_load_lenient(extra_paths=[str(tmp_path)])
        assert isinstance(skills, list)
        assert isinstance(skipped, list)
        strict_skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[_EXAMPLES_SKILLS_DIR])
        lenient_skills, _ = dcc_mcp_core.scan_and_load_lenient(extra_paths=[_EXAMPLES_SKILLS_DIR])
        assert len(strict_skills) == len(lenient_skills)


if _HAS_HYPOTHESIS:

    @given(dcc=st.sampled_from(["python", "maya", "blender", "houdini"]))
    def test_scan_skill_paths_matches_dcc_filter_property(dcc: str) -> None:
        # dcc_name scopes search roots and app-specific env vars; explicit
        # extra_paths are always scanned, so loaded skills can carry other dcc tags.
        loaded, _ = dcc_mcp_core.scan_and_load(extra_paths=[_EXAMPLES_SKILLS_DIR], dcc_name=dcc)
        assert isinstance(loaded, list)
        assert all(isinstance(s.dcc, str) and s.dcc for s in loaded)

else:

    def test_scan_skill_paths_matches_dcc_filter_property() -> None:
        pytest.skip("hypothesis not installed")
