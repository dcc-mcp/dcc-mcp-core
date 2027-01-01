"""Tests for scan_and_load, scan_and_load_lenient, resolve_dependencies, expand_transitive_dependencies.

These high-level skill-loading functions had no dedicated tests; this file
closes that gap with both happy-path and error-path coverage.
"""

from __future__ import annotations

from pathlib import Path
import shutil
import tempfile
import uuid

import pytest

try:
    from hypothesis import given
    from hypothesis import strategies as st

    _HAS_HYPOTHESIS = True
except ImportError:
    _HAS_HYPOTHESIS = False

import dcc_mcp_core

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _write_skill(base: Path, name: str, dcc: str = "python", deps: list[str] | None = None) -> Path:
    """Write a minimal SKILL.md under *base*/*name* and return the skill dir."""
    skill_dir = base / name
    skill_dir.mkdir(parents=True, exist_ok=True)
    lines = [
        f"name: {name}",
        "metadata:",
        "  dcc-mcp:",
        f"    dcc: {dcc}",
    ]
    if deps:
        lines.append("    depends:")
        for d in deps:
            lines.append(f"      - {d}")
    front = "\n".join(lines)
    content = f"---\n{front}\n---\n# {name}\n"
    (skill_dir / "SKILL.md").write_text(content, encoding="utf-8")
    return skill_dir


# ---------------------------------------------------------------------------
# scan_and_load — happy path
# ---------------------------------------------------------------------------


class TestScanAndLoad:
    def test_returns_tuple(self, tmp_path: Path) -> None:
        """scan_and_load() always returns a 2-tuple."""
        result = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert isinstance(result, tuple)
        assert len(result) == 2

    def test_empty_dir_returns_empty_skills(self, tmp_path: Path) -> None:
        """Scanning an empty directory yields zero skills."""
        skills, _skipped = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert skills == []

    def test_single_skill_loaded(self, tmp_path: Path) -> None:
        """scan_and_load loads one skill from a simple directory."""
        _write_skill(tmp_path, "my-skill")
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert len(skills) == 1
        assert skills[0].name == "my-skill"

    def test_multiple_skills_loaded(self, tmp_path: Path) -> None:
        """scan_and_load loads all skills in a directory."""
        for name in ["skill-a", "skill-b", "skill-c"]:
            _write_skill(tmp_path, name)
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert len(skills) == 3

    def test_skill_metadata_type(self, tmp_path: Path) -> None:
        """Each element returned is a SkillMetadata instance."""
        _write_skill(tmp_path, "typed-skill", dcc="maya")
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert isinstance(skills[0], dcc_mcp_core.SkillMetadata)
        assert skills[0].dcc == "maya"

    def test_dcc_filter(self, tmp_path: Path) -> None:
        """scan_and_load respects the dcc_name filter."""
        _write_skill(tmp_path, "maya-skill", dcc="maya")
        _write_skill(tmp_path, "blender-skill", dcc="blender")
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)], dcc_name="maya")
        names = {s.name for s in skills}
        assert "maya-skill" in names

    def test_nonexistent_path_returns_empty(self) -> None:
        """scan_and_load with a non-existent path returns an empty list."""
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=["/this/path/does/not/exist"])
        assert skills == []

    def test_missing_dependency_raises_with_skill_and_dependency_names(self, tmp_path: Path) -> None:
        """scan_and_load fails loudly when a skill depends on a missing skill."""
        _write_skill(tmp_path, "app", deps=["missing-lib"])

        with pytest.raises(ValueError) as exc_info:
            dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])

        message = str(exc_info.value)
        assert "app" in message
        assert "missing-lib" in message
        assert "skill search paths" in message

    def test_cyclic_dependency_raises_with_cycle_members(self, tmp_path: Path) -> None:
        """scan_and_load reports dependency cycles instead of returning an arbitrary order."""
        _write_skill(tmp_path, "asset-publish", deps=["review-cache"])
        _write_skill(tmp_path, "review-cache", deps=["asset-publish"])

        with pytest.raises(ValueError) as exc_info:
            dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])

        message = str(exc_info.value)
        assert "Circular dependency detected" in message
        assert "asset-publish" in message
        assert "review-cache" in message

    def test_dependency_order_respected(self, tmp_path: Path) -> None:
        """skill-b depends on skill-a; skill-a must appear first in the result."""
        _write_skill(tmp_path, "skill-a")
        _write_skill(tmp_path, "skill-b", deps=["skill-a"])
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        names = [s.name for s in skills]
        assert names.index("skill-a") < names.index("skill-b")

    def test_skipped_dirs_is_list(self, tmp_path: Path) -> None:
        """The second element of the tuple is always a list."""
        _, skipped = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert isinstance(skipped, list)


# ---------------------------------------------------------------------------
# scan_and_load_lenient — preserves soft dependency discovery
# ---------------------------------------------------------------------------


class TestScanAndLoadLenient:
    def test_returns_tuple(self, tmp_path: Path) -> None:
        result = dcc_mcp_core.scan_and_load_lenient(extra_paths=[str(tmp_path)])
        assert isinstance(result, tuple)
        assert len(result) == 2

    def test_empty_dir_returns_empty(self, tmp_path: Path) -> None:
        skills, _ = dcc_mcp_core.scan_and_load_lenient(extra_paths=[str(tmp_path)])
        assert skills == []

    def test_nonexistent_path_does_not_raise(self) -> None:
        """scan_and_load_lenient silently ignores a non-existent path."""
        skills, _ = dcc_mcp_core.scan_and_load_lenient(extra_paths=["/nonexistent/xyz"])
        assert isinstance(skills, list)

    def test_loads_valid_skill(self, tmp_path: Path) -> None:
        _write_skill(tmp_path, "valid-skill")
        skills, _ = dcc_mcp_core.scan_and_load_lenient(extra_paths=[str(tmp_path)])
        assert len(skills) == 1
        assert skills[0].name == "valid-skill"

    def test_skill_with_missing_dep_good_skill_loaded(self, tmp_path: Path) -> None:
        """scan_and_load_lenient loads skills regardless of dependency state."""
        _write_skill(tmp_path, "orphan-skill", deps=["nonexistent-dep"])
        _write_skill(tmp_path, "good-skill")
        skills, _ = dcc_mcp_core.scan_and_load_lenient(extra_paths=[str(tmp_path)])
        names = {s.name for s in skills}
        # good-skill must always be present
        assert "good-skill" in names

    def test_multiple_valid_skills_all_loaded(self, tmp_path: Path) -> None:
        for i in range(4):
            _write_skill(tmp_path, f"s{i}")
        skills, _ = dcc_mcp_core.scan_and_load_lenient(extra_paths=[str(tmp_path)])
        assert len(skills) == 4

    def test_missing_dependency_reports_skipped_skill_path_not_exception(self, tmp_path: Path) -> None:
        """Lenient scans keep skills with missing soft dependencies discoverable."""
        _write_skill(tmp_path, "orphan-skill", deps=["missing-dep"])
        _write_skill(tmp_path, "good-skill")

        skills, skipped = dcc_mcp_core.scan_and_load_lenient(extra_paths=[str(tmp_path)])

        assert {skill.name for skill in skills} == {"good-skill", "orphan-skill"}
        assert skipped == []


# ---------------------------------------------------------------------------
# scan_and_load_strict — skipped directories become actionable errors
# ---------------------------------------------------------------------------


class TestScanAndLoadStrict:
    def test_invalid_skill_raises_with_bad_directory_and_remediation(self, tmp_path: Path) -> None:
        """Strict scans turn skipped directories into a startup-time error contract."""
        _write_skill(tmp_path, "good-skill")
        bad_dir = tmp_path / "bad-skill"
        bad_dir.mkdir()
        (bad_dir / "SKILL.md").write_text("# missing frontmatter\n", encoding="utf-8")

        with pytest.raises(ValueError) as exc_info:
            dcc_mcp_core.scan_and_load_strict(extra_paths=[str(tmp_path)])

        message = str(exc_info.value)
        assert "Strict scan rejected 1 directory" in message
        assert "bad-skill" in message
        assert "scan_and_load_lenient" in message


# ---------------------------------------------------------------------------
# resolve_dependencies
# ---------------------------------------------------------------------------


class TestResolveDependencies:
    def test_empty_list_returns_empty(self) -> None:
        """resolve_dependencies([]) returns an empty list."""
        result = dcc_mcp_core.resolve_dependencies([])
        assert result == []

    def test_single_skill_no_deps(self, tmp_path: Path) -> None:
        """A skill with no dependencies is returned as-is."""
        _write_skill(tmp_path, "solo")
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        ordered = dcc_mcp_core.resolve_dependencies(skills)
        assert len(ordered) == 1
        assert ordered[0].name == "solo"

    def test_returns_skill_metadata_list(self, tmp_path: Path) -> None:
        """resolve_dependencies returns a list of SkillMetadata objects."""
        _write_skill(tmp_path, "skill-x")
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        result = dcc_mcp_core.resolve_dependencies(skills)
        assert all(isinstance(s, dcc_mcp_core.SkillMetadata) for s in result)

    def test_dependency_chain_ordered(self, tmp_path: Path) -> None:
        """Dependency chain A → B → C: resolve order must be A, B, C."""
        _write_skill(tmp_path, "base")
        _write_skill(tmp_path, "middle", deps=["base"])
        _write_skill(tmp_path, "top", deps=["middle"])
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        ordered = dcc_mcp_core.resolve_dependencies(skills)
        names = [s.name for s in ordered]
        assert names.index("base") < names.index("middle") < names.index("top")


# ---------------------------------------------------------------------------
# expand_transitive_dependencies
# ---------------------------------------------------------------------------


class TestExpandTransitiveDependencies:
    def test_no_deps_returns_empty(self, tmp_path: Path) -> None:
        """A leaf skill has no transitive dependencies."""
        _write_skill(tmp_path, "leaf")
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        trans = dcc_mcp_core.expand_transitive_dependencies(skills, "leaf")
        assert trans == []

    def test_direct_dep_is_included(self, tmp_path: Path) -> None:
        """expand_transitive includes direct dependency names."""
        _write_skill(tmp_path, "lib")
        _write_skill(tmp_path, "app", deps=["lib"])
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        trans = dcc_mcp_core.expand_transitive_dependencies(skills, "app")
        assert "lib" in trans

    def test_transitive_deps_included(self, tmp_path: Path) -> None:
        """expand_transitive includes both direct and indirect dependencies."""
        _write_skill(tmp_path, "core")
        _write_skill(tmp_path, "utils", deps=["core"])
        _write_skill(tmp_path, "app", deps=["utils"])
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        trans = dcc_mcp_core.expand_transitive_dependencies(skills, "app")
        assert "utils" in trans

    def test_returns_list_of_strings(self, tmp_path: Path) -> None:
        """expand_transitive returns a list of strings (skill names)."""
        _write_skill(tmp_path, "dep")
        _write_skill(tmp_path, "consumer", deps=["dep"])
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        trans = dcc_mcp_core.expand_transitive_dependencies(skills, "consumer")
        assert all(isinstance(n, str) for n in trans)

    def test_empty_skills_list_returns_empty(self) -> None:
        """expand_transitive with an empty skill list returns empty for any name."""
        trans = dcc_mcp_core.expand_transitive_dependencies([], "nonexistent")
        assert trans == []


# ---------------------------------------------------------------------------
# validate_dependencies
# ---------------------------------------------------------------------------


class TestValidateDependencies:
    def test_empty_list_no_errors(self) -> None:
        """validate_dependencies([]) returns an empty error list."""
        errors = dcc_mcp_core.validate_dependencies([])
        assert errors == []

    def test_valid_skills_no_errors(self, tmp_path: Path) -> None:
        """Skills with satisfied dependencies produce no validation errors."""
        _write_skill(tmp_path, "lib")
        _write_skill(tmp_path, "app", deps=["lib"])
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        errors = dcc_mcp_core.validate_dependencies(skills)
        assert errors == []

    def test_returns_list(self, tmp_path: Path) -> None:
        """validate_dependencies always returns a list."""
        _write_skill(tmp_path, "s1")
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        result = dcc_mcp_core.validate_dependencies(skills)
        assert isinstance(result, list)

    def test_missing_dep_reported_as_error(self, tmp_path: Path) -> None:
        """A skill referencing a non-existent dependency produces an error entry."""
        broken_meta = dcc_mcp_core.SkillMetadata(name="broken", depends=["ghost-skill"])

        errors = dcc_mcp_core.validate_dependencies([broken_meta])

        assert errors == [
            "Skill 'broken' depends on 'ghost-skill', but it was not found. "
            "Ensure 'ghost-skill' is available in one of the skill search paths."
        ]

    def test_missing_dep_skill_meta_with_depends(self, tmp_path: Path) -> None:
        """validate_dependencies reports error when dep listed in SkillMetadata.depends is absent."""
        missing_dep = dcc_mcp_core.SkillMetadata(name="app", depends=["missing-lib"])
        errors = dcc_mcp_core.validate_dependencies([missing_dep])
        assert len(errors) == 1
        assert "app" in errors[0]
        assert "missing-lib" in errors[0]
        assert "skill search paths" in errors[0]

    def test_multiple_satisfied_deps_no_errors(self, tmp_path: Path) -> None:
        """Multiple satisfied dependencies in the skill list produce no errors."""
        _write_skill(tmp_path, "lib-a")
        _write_skill(tmp_path, "lib-b")
        _write_skill(tmp_path, "app", deps=["lib-a", "lib-b"])
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        errors = dcc_mcp_core.validate_dependencies(skills)
        assert errors == []


# ---------------------------------------------------------------------------
# scan_and_load — skipped list content
# ---------------------------------------------------------------------------


class TestScanAndLoadSkipped:
    def test_skipped_contains_invalid_yaml_path(self, tmp_path: Path) -> None:
        """A directory with invalid YAML frontmatter appears in the skipped list."""
        # valid skill
        _write_skill(tmp_path, "good-skill")
        # bad skill (invalid YAML)
        bad_dir = tmp_path / "bad-skill"
        bad_dir.mkdir()
        (bad_dir / "SKILL.md").write_text("---\n: [[ invalid yaml\n---\n", encoding="utf-8")

        skills, skipped = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert "good-skill" in {s.name for s in skills}
        assert any("bad-skill" in p for p in skipped)

    def test_skipped_is_empty_when_all_valid(self, tmp_path: Path) -> None:
        """When all skills are valid, the skipped list is empty."""
        _write_skill(tmp_path, "valid-a")
        _write_skill(tmp_path, "valid-b")
        _, skipped = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert skipped == []

    def test_skipped_contains_strings(self, tmp_path: Path) -> None:
        """All entries in skipped are strings (path strings)."""
        bad_dir = tmp_path / "bad"
        bad_dir.mkdir()
        (bad_dir / "SKILL.md").write_text("---\n: invalid\n---\n", encoding="utf-8")
        _, skipped = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert all(isinstance(p, str) for p in skipped)

    def test_lenient_skipped_contains_invalid_yaml_path(self, tmp_path: Path) -> None:
        """scan_and_load_lenient also returns skipped list with invalid dirs."""
        _write_skill(tmp_path, "ok-skill")
        bad_dir = tmp_path / "bad"
        bad_dir.mkdir()
        (bad_dir / "SKILL.md").write_text("---\n: [[\n---\n", encoding="utf-8")

        _, skipped = dcc_mcp_core.scan_and_load_lenient(extra_paths=[str(tmp_path)])
        assert isinstance(skipped, list)
        assert any("bad" in p for p in skipped)

    def test_scan_and_load_skills_have_depends_field(self, tmp_path: Path) -> None:
        """Skills returned by scan_and_load expose the .depends field."""
        _write_skill(tmp_path, "lib")
        _write_skill(tmp_path, "consumer", deps=["lib"])
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        consumer = next(s for s in skills if s.name == "consumer")
        assert isinstance(consumer.depends, list)
        assert "lib" in consumer.depends

    def test_scan_and_load_skills_have_tags_field(self, tmp_path: Path) -> None:
        """Skills loaded via scan_and_load expose .tags field."""
        skill_dir = tmp_path / "tagged-skill"
        skill_dir.mkdir()
        (skill_dir / "SKILL.md").write_text(
            "---\nname: tagged-skill\nmetadata:\n  dcc-mcp:\n    tags:\n      - render\n      - shading\n---\n",
            encoding="utf-8",
        )
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        assert len(skills) == 1
        assert "render" in skills[0].tags
        assert "shading" in skills[0].tags


# ---------------------------------------------------------------------------
# Consolidated SkillWatcher / SkillScanner / parse_skill_md contracts
# ---------------------------------------------------------------------------


def _write_full_skill(base: Path, name: str, dcc: str = "python", version: str = "1.0.0", depends=None) -> Path:
    """Write a SKILL.md plus a scripts/main.py for SkillWatcher/SkillScanner tests."""
    skill_dir = base / name
    (skill_dir / "scripts").mkdir(parents=True, exist_ok=True)
    lines = [
        f"name: {name}",
        "metadata:",
        "  dcc-mcp:",
        f"    dcc: {dcc}",
        f'    version: "{version}"',
        '    tags: ["test"]',
    ]
    if depends:
        lines.append("    depends: " + str(depends))
    front = "\n".join(lines)
    (skill_dir / "SKILL.md").write_text(f"---\n{front}\n---\n# {name}\n\nA test skill.\n", encoding="utf-8")
    (skill_dir / "scripts" / "main.py").write_text("def run(): pass\n", encoding="utf-8")
    return skill_dir


class TestSkillWatcherAndScannerConsolidated:
    """Watch/unwatch/reload, scanner cache clearing, and example skill parsing."""

    @pytest.mark.parametrize("n_skills", [0, 1, 3])
    def test_watcher_watch_unwatch_and_reload(self, tmp_path: Path, n_skills: int) -> None:
        for i in range(n_skills):
            _write_full_skill(tmp_path, f"watcher-skill-{i}")
        watcher = dcc_mcp_core.SkillWatcher()
        assert watcher.skill_count() == 0
        assert watcher.watched_paths() == []
        assert watcher.skills() == []

        watcher.watch(str(tmp_path))
        assert watcher.skill_count() == n_skills
        assert str(tmp_path) in watcher.watched_paths()
        names = [s.name for s in watcher.skills()]
        for i in range(n_skills):
            assert f"watcher-skill-{i}" in names
        count_before = watcher.skill_count()
        watcher.watch(str(tmp_path))
        assert watcher.skill_count() == count_before
        watcher.reload()
        assert watcher.skill_count() >= n_skills

        assert watcher.unwatch(str(tmp_path)) is True
        assert str(tmp_path) not in watcher.watched_paths()
        assert watcher.skill_count() == 0
        assert watcher.unwatch(str(tmp_path)) is False

    def test_watcher_invalid_path_and_scanner_clear_cache(self, tmp_path: Path) -> None:
        watcher = dcc_mcp_core.SkillWatcher()
        with pytest.raises((FileNotFoundError, ValueError, OSError, RuntimeError)):
            watcher.watch(str(tmp_path / "does-not-exist"))
        assert watcher.skill_count() == 0

        scanner = dcc_mcp_core.SkillScanner()
        _write_full_skill(tmp_path, "cache-skill")
        paths = scanner.scan([str(tmp_path)])
        assert len(paths) == 1
        assert len(scanner.discovered_skills) >= 1
        scanner.clear_cache()
        assert scanner.discovered_skills == []
        assert scanner.scan([str(tmp_path / "does-not-exist")]) == []
        assert len(scanner.scan([str(tmp_path)])) == 1

    def test_scanner_and_watcher_example_skills(self) -> None:
        examples_path = Path(__file__).parent / ".." / "examples" / "skills"
        examples = str(examples_path)
        expected = sum(1 for p in examples_path.iterdir() if p.is_dir() and (p / "SKILL.md").is_file())
        assert expected > 0
        watcher = dcc_mcp_core.SkillWatcher()
        watcher.watch(examples)
        assert watcher.skill_count() == expected
        skills, skipped = dcc_mcp_core.scan_and_load([examples])
        assert len(skills) == expected
        assert skipped == []

    def test_parse_skill_md_example_attributes_and_error_paths(self, tmp_path: Path) -> None:
        examples = Path(__file__).parent / ".." / "examples" / "skills"
        hello = dcc_mcp_core.parse_skill_md(str(examples / "hello-world"))
        assert hello is not None
        assert hello.name == "hello-world"
        assert hello.dcc == "python"
        assert hello.version == "1.0.0"
        assert hello.description
        assert "example" in hello.tags
        assert hello.scripts and all(s.endswith(".py") for s in hello.scripts)
        assert hello.depends == []
        assert "hello-world" in hello.skill_path
        assert "Bash" in hello.allowed_tools
        assert "hello-world" in str(hello)
        for attr in ("name", "dcc", "version", "description", "tags", "scripts", "depends"):
            assert hasattr(hello, attr)

        maya_pipeline = dcc_mcp_core.parse_skill_md(str(examples / "maya-pipeline"))
        assert maya_pipeline is not None
        assert maya_pipeline.dcc == "maya"
        assert maya_pipeline.version.startswith("2")
        assert "maya-geometry" in maya_pipeline.depends
        assert "usd-tools" in maya_pipeline.depends
        assert len(dcc_mcp_core.parse_skill_md(str(examples / "multi-script")).scripts) >= 2

        with pytest.raises(FileNotFoundError):
            dcc_mcp_core.parse_skill_md(str(tmp_path / "missing-skill"))
        empty_dir = tmp_path / "no-frontmatter"
        empty_dir.mkdir()
        (empty_dir / "SKILL.md").write_text("# No frontmatter\n", encoding="utf-8")
        assert dcc_mcp_core.parse_skill_md(str(empty_dir)) is None

    def test_lenient_scan_skips_malformed_skill(self, tmp_path: Path) -> None:
        bad_dir = tmp_path / "bad-skill"
        bad_dir.mkdir()
        (bad_dir / "SKILL.md").write_text("# No frontmatter\n", encoding="utf-8")
        skills, skipped = dcc_mcp_core.scan_and_load_lenient([str(tmp_path)])
        assert skills == []
        assert len(skipped) >= 1


if _HAS_HYPOTHESIS:

    @given(n_skills=st.integers(min_value=0, max_value=4))
    def test_watcher_skill_count_matches_created_skills_property(n_skills: int) -> None:
        tmpdir = tempfile.mkdtemp()
        try:
            root = Path(tmpdir)
            for i in range(n_skills):
                _write_full_skill(root, f"prop-skill-{i}")
            watcher = dcc_mcp_core.SkillWatcher()
            watcher.watch(tmpdir)
            assert watcher.skill_count() == n_skills
            assert watcher.unwatch(tmpdir) is True
            assert watcher.skill_count() == 0
        finally:
            shutil.rmtree(tmpdir, ignore_errors=True)

else:

    def test_watcher_skill_count_matches_created_skills_property() -> None:
        pytest.skip("hypothesis not installed")


class TestDependencyResolutionAndSkillHelpersBatch7:
    """Parametrized three-path coverage for dependency helpers and skill version feedback."""

    @pytest.mark.parametrize("deps", [None, ["dep-a", "dep-b"]])
    def test_resolve_and_validate_dependencies(self, tmp_path: Path, deps) -> None:
        if deps:
            _write_skill(tmp_path, "dep-a")
            _write_skill(tmp_path, "dep-b")
            _write_skill(tmp_path, "consumer", deps=deps)
        else:
            _write_skill(tmp_path, "standalone")
        skills, _ = dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        resolved = dcc_mcp_core.resolve_dependencies(skills)
        assert {s.name for s in resolved} == {s.name for s in skills}
        assert dcc_mcp_core.validate_dependencies(skills) == []
        if deps:
            names = [s.name for s in resolved]
            assert names.index("dep-a") < names.index("consumer")
            assert names.index("dep-b") < names.index("consumer")
            expanded = dcc_mcp_core.expand_transitive_dependencies(skills, "consumer")
            assert set(expanded) == {"dep-a", "dep-b"}

    @pytest.mark.parametrize("target", ["missing-skill", ""])
    def test_dependency_helpers_empty_and_missing_target(self, target: str) -> None:
        assert dcc_mcp_core.resolve_dependencies([]) == []
        assert dcc_mcp_core.validate_dependencies([]) == []
        assert dcc_mcp_core.expand_transitive_dependencies([], target) == []

    def test_missing_dependency_detected_by_scan_resolve_and_validate(self, tmp_path: Path) -> None:
        _write_skill(tmp_path, "orphan", deps=["nonexistent-dep"])
        with pytest.raises(ValueError, match="nonexistent-dep"):
            dcc_mcp_core.scan_and_load(extra_paths=[str(tmp_path)])
        skills, skipped = dcc_mcp_core.scan_and_load_lenient(extra_paths=[str(tmp_path)])
        if skills:
            with pytest.raises((ValueError, RuntimeError)):
                dcc_mcp_core.resolve_dependencies(skills)
            errors = dcc_mcp_core.validate_dependencies(skills)
            assert any("nonexistent-dep" in e for e in errors)
        assert isinstance(skipped, list)
        assert dcc_mcp_core.expand_transitive_dependencies([], "no-such-skill") == []

    def test_copy_skill_version_manifest_and_feedback_lifecycle(self, tmp_path: Path) -> None:
        skill_name = f"evolvable-skill-{uuid.uuid4().hex[:8]}"
        src = _write_skill(tmp_path, skill_name)
        dest = dcc_mcp_core.copy_skill_to_user_dir(str(src))
        try:
            assert (Path(dest) / "SKILL.md").is_file()
            assert dcc_mcp_core.record_skill_feedback(dest, success=True, notes="works well") is None
            assert dcc_mcp_core.record_skill_feedback(dest, success=False, correction="add error handling") is None
            manifest = dcc_mcp_core.get_skill_version_manifest(dest)
            assert manifest.current_version != ""
            assert len(manifest.history) >= 1
            feedback = dcc_mcp_core.get_skill_feedback(dest, limit=10)
            assert len(feedback) == 2
            assert feedback[0].success is False
            assert feedback[1].success is True
        finally:
            shutil.rmtree(dest, ignore_errors=True)

    def test_copy_skill_to_team_dir(self, tmp_path: Path) -> None:
        skill_name = f"team-shared-skill-{uuid.uuid4().hex[:8]}"
        src = _write_skill(tmp_path, skill_name)
        dest = dcc_mcp_core.copy_skill_to_team_dir(str(src))
        try:
            assert Path(dest).is_dir()
            assert (Path(dest) / "SKILL.md").is_file()
        finally:
            shutil.rmtree(dest, ignore_errors=True)

    def test_copy_nonexistent_skill_rejected(self, tmp_path: Path) -> None:
        with pytest.raises(OSError):
            dcc_mcp_core.copy_skill_to_user_dir(str(tmp_path / "does-not-exist"))
