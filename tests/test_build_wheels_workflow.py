"""Build-wheel workflow release publication tests."""

from __future__ import annotations

from fnmatch import fnmatch

from conftest import REPO_ROOT
from dcc_mcp_core import yaml_loads

BUILD_WHEELS_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "build-wheels.yml"
BUILD_JOB_IDS = {
    "linux",
    "windows",
    "py37-lite",
    "linux-py37",
    "windows-py37",
    "macos-py37",
    "macos",
}
# The macOS cp37 wheel stays a build-verification spike rather than a release
# artefact, so it trails both `publish-release.needs` and the published artifact
# list. It is withheld by scope, not because it is broken: the lane builds it,
# passes the native_py37 contract, and pip-installs it into python.org 3.7.9 on
# macOS 10.12+ (pip compares the wheel tag against the running OS version, not
# the interpreter's MACOSX_DEPLOYMENT_TARGET). Promoting it to a release
# artefact is a product decision, not a bug fix.
# The Windows signature verifier re-downloads the build artifacts and gates
# publication, so it is a publisher prerequisite too.
PUBLISH_JOB_IDS = (BUILD_JOB_IDS - {"macos-py37"}) | {"verify-signed-wheels"}
PUBLISH_ARTIFACT_NAMES = {
    "wheels-linux-x86_64",
    "wheels-windows-x64",
    "wheels-py37-lite",
    "wheels-linux-x86_64-py37",
    "wheels-windows-x64-py37",
    "wheels-macos-universal2",
}


def _jobs() -> dict:
    workflow = yaml_loads(BUILD_WHEELS_WORKFLOW.read_text(encoding="utf-8"))
    return workflow["jobs"]


def test_shared_build_wheel_action_stages_all_package_notices() -> None:
    action = yaml_loads((REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8"))
    steps = action["runs"]["steps"]
    generate_index = next(
        index for index, step in enumerate(steps) if step.get("name") == "Generate third-party license texts"
    )
    stage_index = next(index for index, step in enumerate(steps) if step.get("name") == "Stage package legal notices")
    assert generate_index < stage_index
    assert steps[stage_index]["run"] == "python scripts/release/stage_package_notices.py"


def test_py37_lite_build_generates_and_stages_package_notices() -> None:
    job = _jobs()["py37-lite"]
    assert job["runs-on"] == "ubuntu-latest"
    assert job["container"]["image"] == "ghcr.io/vx-org/python-3.7-builder:3.7.9"
    assert job["container"]["credentials"] == {
        "username": "${{ github.actor }}",
        "password": "${{ secrets.RELEASE_TOKEN || github.token }}",
    }
    steps = job["steps"]
    assert all(not str(step.get("uses", "")).startswith("actions/setup-python") for step in steps)
    setup_index = next(
        index for index, step in enumerate(steps) if step.get("name") == "Verify Python 3.7 builder toolchain"
    )
    generate_index = next(
        index for index, step in enumerate(steps) if step.get("name") == "Generate third-party license texts"
    )
    stage_index = next(index for index, step in enumerate(steps) if step.get("name") == "Stage package legal notices")
    build_index = next(index for index, step in enumerate(steps) if "build_py37_pure_wheel.py" in step.get("run", ""))
    assert setup_index < generate_index < stage_index < build_index


def test_manual_backfill_reuses_verified_github_release_assets() -> None:
    workflow = yaml_loads(BUILD_WHEELS_WORKFLOW.read_text(encoding="utf-8"))
    reuse_input = workflow["on"]["workflow_call"]["inputs"]["reuse-release-assets"]
    assert reuse_input == {
        "description": "Reuse immutable dcc-mcp-core distributions from an existing GitHub Release",
        "required": False,
        "type": "boolean",
        "default": False,
    }

    jobs = workflow["jobs"]
    reuse = jobs["reuse-release-assets"]
    assert reuse["if"] == "needs.classify-release-assets.outputs.mode == 'reuse'"
    assert reuse["permissions"] == {"contents": "read"}
    commands = "\n".join(step.get("run", "") for step in reuse["steps"])
    assert "gh release download" in commands
    assert "dcc_mcp_core-${RELEASE_VERSION}-*" in commands
    assert "dcc_mcp_core-${RELEASE_VERSION}.tar.gz" in commands
    assert "check_release_distribution_set.py" in commands
    checkout = next(step for step in reuse["steps"] if step.get("uses") == "actions/checkout@v6")
    assert checkout["with"]["ref"] == "${{ github.workflow_sha }}"
    assert "compatibility" in checkout["with"]["sparse-checkout"]
    assert "scripts/ci" in checkout["with"]["sparse-checkout"]
    upload = next(step for step in reuse["steps"] if step.get("uses") == "actions/upload-artifact@v7")
    assert upload["with"] == {
        "name": "wheels-release-backfill",
        "path": "dist/",
        "retention-days": 30,
    }


def test_manual_backfill_rebuilds_from_tag_when_release_has_no_core_assets() -> None:
    jobs = _jobs()
    classifier = jobs["classify-release-assets"]
    assert classifier["if"] == "inputs.reuse-release-assets == true"
    assert classifier["permissions"] == {"contents": "read"}
    assert classifier["outputs"] == {"mode": "${{ steps.classify.outputs.mode }}"}
    classifier_commands = "\n".join(step.get("run", "") for step in classifier["steps"])
    assert "gh release view" in classifier_commands
    assert "--classify-assets" in classifier_commands
    assert 'if [ "$CHECKOUT_REF" != "$RELEASE_TAG" ]' in classifier_commands
    release_read = next(
        step for step in classifier["steps"] if step.get("name") == "Read dcc-mcp-core GitHub Release assets"
    )
    assert release_read["env"]["CHECKOUT_REF"] == "${{ inputs.checkout-ref }}"
    classifier_checkout = next(step for step in classifier["steps"] if step.get("uses") == "actions/checkout@v6")
    assert classifier_checkout["with"]["ref"] == "${{ github.workflow_sha }}"

    build_condition = (
        "always() && (inputs.reuse-release-assets != true || needs.classify-release-assets.outputs.mode == 'rebuild')"
    )
    for job_id in BUILD_JOB_IDS:
        assert jobs[job_id]["needs"] == ["classify-release-assets"]
        assert jobs[job_id]["if"] == build_condition

    reuse = jobs["reuse-release-assets"]
    assert reuse["needs"] == ["classify-release-assets"]
    assert reuse["if"] == "needs.classify-release-assets.outputs.mode == 'reuse'"


def test_release_wheels_are_uploaded_once_after_every_build() -> None:
    jobs = _jobs()

    for job_id in BUILD_JOB_IDS:
        steps = jobs[job_id]["steps"]
        assert all(step.get("uses") != "softprops/action-gh-release@v3" for step in steps)

    publish = jobs["publish-release"]
    assert set(publish["needs"]) == PUBLISH_JOB_IDS
    assert publish["if"] == "inputs['release-tag-name'] != ''"
    assert publish["permissions"] == {"actions": "read", "contents": "write"}

    # The macOS cp37 wheel is a build-verification spike, not a release
    # artefact, so `publish-release` downloads each published wheel by name
    # instead of globbing `wheels-*`. The spike is uploaded as
    # `spike-wheels-macos-x86_64-py37`, deliberately outside the `wheels-*`
    # namespace, so publication globs cannot sweep it into the distribution
    # set even if this allowlist is ever relaxed.
    downloads = [step for step in publish["steps"] if step.get("uses") == "actions/download-artifact@v8"]
    assert downloads
    downloaded_names = set()
    for step in downloads:
        with_ = step["with"]
        assert "pattern" not in with_
        assert with_["path"] == "dist"
        assert with_["merge-multiple"] is True
        downloaded_names.add(with_["name"])
    assert downloaded_names == PUBLISH_ARTIFACT_NAMES

    validate_index = next(
        index
        for index, step in enumerate(publish["steps"])
        if "check_release_distribution_set.py" in step.get("run", "")
    )
    upload_index = next(
        index for index, step in enumerate(publish["steps"]) if step.get("uses") == "softprops/action-gh-release@v3"
    )
    assert validate_index < upload_index
    validation = publish["steps"][validate_index]
    assert "--dist-dir dist" in validation["run"]
    assert "--version" in validation["run"]

    upload = publish["steps"][upload_index]
    assert upload["uses"] == "softprops/action-gh-release@v3"
    # The default GITHUB_TOKEN is refused on the release-update call that
    # precedes every asset upload, so release.yml passes the
    # release PAT through the reusable-workflow secret.
    assert upload["with"] == {
        "token": "${{ secrets.RELEASE_TOKEN || github.token }}",
        "tag_name": "${{ inputs['release-tag-name'] }}",
        "files": "dist/*",
        # Replacing a same-named asset is opt-in: the caller decides, because
        # only the asset backfill may overwrite an existing release.
        "overwrite_files": "${{ inputs.overwrite-release-assets }}",
        "fail_on_unmatched_files": True,
    }


def test_verification_spike_producer_stays_outside_publication_globs() -> None:
    jobs = _jobs()
    build = next(step for step in jobs["macos-py37"]["steps"] if step.get("uses") == "./.github/actions/build-wheel")
    artifact_name = build["with"]["artifact-name"]
    assert artifact_name not in PUBLISH_ARTIFACT_NAMES

    release = yaml_loads((REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8"))
    for job_id in ("publish-core-pypi", "publish-github-release-assets"):
        download = next(
            step
            for step in release["jobs"][job_id]["steps"]
            if step.get("name") == "Download dcc-mcp-core wheel artefacts"
        )
        assert not fnmatch(artifact_name, download["with"]["pattern"]), job_id


def test_callable_workflow_declares_the_release_token_secret() -> None:
    """Reusable workflows do not inherit secrets, so it must be declared."""
    workflow = yaml_loads(BUILD_WHEELS_WORKFLOW.read_text(encoding="utf-8"))
    secrets = workflow["on"]["workflow_call"]["secrets"]
    assert secrets["RELEASE_TOKEN"]["required"] is False


def test_asset_overwrite_is_opt_in_on_every_trigger() -> None:
    """Both triggers default the overwrite input to false.

    `workflow_dispatch` matters as much as `workflow_call`: a manual run of the
    reusable workflow must not be able to clobber a published release by
    omission.
    """
    workflow = yaml_loads(BUILD_WHEELS_WORKFLOW.read_text(encoding="utf-8"))
    for trigger in ("workflow_dispatch", "workflow_call"):
        overwrite = workflow["on"][trigger]["inputs"]["overwrite-release-assets"]
        assert overwrite["type"] == "boolean"
        assert overwrite["default"] is False
        assert overwrite["required"] is False


def test_python37_runtime_smokes_share_version_and_ref_bound_dependency_preparation() -> None:
    smoke_steps = {
        "py37-lite": "Test py37-lite wheel",
        "linux-py37": "Test native Python 3.7 wheel with workflow smoke",
        "windows-py37": "Test native Python 3.7 wheel with workflow smoke",
        "macos-py37": "Test native Python 3.7 wheel with workflow smoke",
    }

    for job_id, smoke_step_name in smoke_steps.items():
        steps = _jobs()[job_id]["steps"]
        smoke_index = next(index for index, step in enumerate(steps) if step.get("name") == smoke_step_name)
        smoke = steps[smoke_index]
        assert "python37_wheel_smoke.py" in smoke["run"]
        assert '--checkout-ref "$CHECKOUT_REF"' in smoke["run"]
        assert smoke["env"]["CHECKOUT_REF"] == "${{ inputs.checkout-ref || github.ref }}"
        assert "--profile " + ("lite_py37" if job_id == "py37-lite" else "native_py37") in smoke["run"]
        assert "if [[ -f" not in smoke["run"]
        assert all("test_issue_2388_zero_typing_extensions.py" not in step.get("run", "") for step in steps)


def test_py37_contract_check_keeps_macos_target_gate_off_linux_and_windows() -> None:
    """The macOS cp37 target gate must stay scoped to macOS.

    Linux and Windows pass their own `target` values (`x86_64`,
    `x86_64-pc-windows-msvc`), so
    reusing the Apple triple check for them rejects every non-macOS cp37 lane
    before the wheel contract ever runs.
    """
    action = yaml_loads((REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8"))
    contract = next(
        step for step in action["runs"]["steps"] if step.get("name") == "Check Python compatibility wheel contract"
    )
    run = contract["run"]

    # The Apple-triple guard is the only thing that may reference the triple.
    assert "x86_64-apple-darwin" in run
    # Linux and Windows fall through without touching `inputs.target`.
    linux_windows_branch = "Linux|Windows) ;;"
    assert linux_windows_branch in run
    # The macOS target check must sit inside the macOS arm of the *py37* case,
    # never in an unguarded or Windows-reachable position. Scope the search to
    # the py37 block: the abi3 block above also has a macOS arm.
    py37_block = run.split('profile="native_py37"')[1]
    macos_arm = py37_block.split("macOS)")[1].split(";;")[0]
    assert "x86_64-apple-darwin" in macos_arm
    # The py37 case must not assign a platform on Linux/Windows at all.
    assert 'platform="linux-x86_64"' not in py37_block
    assert 'platform="windows-x86_64"' not in py37_block


def test_py37_wheel_test_selects_the_native_interpreter() -> None:
    """Each Python 3.7 lane creates its venv from its own native interpreter.

    Windows uses the absolute PYTHON37_EXE exported by setup-windows-python37
    (and its original python.exe name, since python3.7.exe breaks CPython 3.7's
    venv sys._base_executable lookup on Windows). macOS py37 runs natively on
    the Intel hosted pool; other lanes keep python3.7.
    """
    action = yaml_loads((REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8"))
    test_wheel = next(step for step in action["runs"]["steps"] if step.get("name") == "Test wheel")
    run = test_wheel["run"]
    windows_guard = 'if [[ "${{ inputs.python-version }}" == "3.7" && "${{ runner.os }}" == "Windows" ]]; then'
    native_guard = 'elif [[ "${{ inputs.python-version }}" == "3.7" ]]; then'
    assert windows_guard in run
    assert native_guard in run
    assert "arch -x86_64" not in run
    windows_branch = run.split(windows_guard, 1)[1].split("elif", 1)[0]
    assert '"$PYTHON37_EXE" -m venv test-env' in windows_branch
    native_branch, default_branch = run.split(native_guard, 1)[1].split("fi", 1)[0].split("else", 1)
    assert native_branch.strip() == "python3.7 -m venv test-env"
    assert default_branch.strip() == "python -m venv test-env"
    assert run.index(windows_guard) < run.index(native_guard) < run.index("source test-env/")


def test_macos_py37_wheel_test_uses_native_intel_venv() -> None:
    """The macOS cp37 venv must be created and exercised natively on Intel.

    The runner is macos-15-intel and the contracted cp37 wheel is x86_64, so
    `python3.7 -m venv test-env` and the pinned venv interpreter bind to the
    same ABI without Rosetta translation.
    """
    action = yaml_loads((REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8"))
    test_wheel = next(step for step in action["runs"]["steps"] if step.get("name") == "Test wheel")
    run = test_wheel["run"]
    guard = 'elif [[ "${{ inputs.python-version }}" == "3.7" && "${{ runner.os }}" == "macOS" ]]; then'
    assert guard in run
    assert "python3.7 -m venv test-env" in run
    macos_branch = run.split(guard, 1)[1].split("if [[", 1)[0]
    assert 'venv_python="test-env/bin/python"' in macos_branch
    assert 'platform.machine() == "x86_64", platform.machine()' in macos_branch
    assert "arch -x86_64" not in run
    for command in (
        '"$venv_python" -m pip install --upgrade',
        '"$venv_python" -m pip install --force-reinstall dist/*.whl',
        '"$venv_python" -m pip check',
        '"$venv_python" scripts/ci/smoke_python37_runtime.py',
    ):
        assert command in run, command


def test_setup_macos_python37_action_is_valid_yaml_and_asserts_native_abi() -> None:
    """The composite action must parse and assert the native Intel CPython 3.7 ABI."""
    action = yaml_loads(
        (REPO_ROOT / ".github" / "actions" / "setup-macos-python37" / "action.yml").read_text(encoding="utf-8")
    )
    steps = action["runs"]["steps"]
    assert [step["name"] for step in steps] == [
        "Require an Intel macOS runner",
        "Install Python 3.7.9 (x86_64)",
        "Verify native x86_64 CPython 3.7 ABI",
    ]
    verify = steps[-1]["run"]
    assert "sys.version_info[:2] == (3, 7)" in verify
    assert 'platform.machine() == "x86_64"' in verify
    assert 'sysconfig.get_platform().endswith("-x86_64")' in verify


def test_abi3_backfill_uses_workflow_smoke_without_changing_tag_source() -> None:
    for job_id in ("linux", "windows", "macos"):
        steps = _jobs()[job_id]["steps"]
        assert steps[0]["with"]["ref"] == "${{ inputs.checkout-ref || github.ref }}"
        build_index = next(i for i, step in enumerate(steps) if step.get("uses") == "./.github/actions/build-wheel")
        assert steps[build_index]["with"]["test-wheel"] == "false"
        tooling_index = next(
            i for i, step in enumerate(steps) if step.get("name") == "Checkout workflow compatibility tooling"
        )
        tooling = steps[tooling_index]["with"]
        assert tooling["ref"] == "${{ github.workflow_sha }}"
        assert "tests/test_imports.py" in tooling["sparse-checkout"]
        smoke_index = next(
            i for i, step in enumerate(steps) if step.get("name") == "Test wheel with workflow import smoke"
        )
        # On Windows the workflow tooling is checked out before the build so
        # the action can use the workflow-owned signing script; on other
        # platforms it remains between build and smoke. Either way both must
        # precede the smoke test.
        assert max(build_index, tooling_index) < smoke_index
        smoke = steps[smoke_index]["run"]
        assert "python -m venv test-env" in smoke
        assert "python -m pip install --force-reinstall dist/*.whl" in smoke
        assert "python -m pip check" in smoke
        assert "python .workflow-tools/tests/test_imports.py" in smoke
        assert "test-env/Scripts/activate" in smoke
        assert "test-env/bin/activate" in smoke


def test_native_py37_backfill_uses_workflow_owned_clean_venv() -> None:
    """An old tag must not supply the venv implementation for its own backfill."""
    for job_id, interpreter in (
        ("linux-py37", "test-env/bin/python"),
        ("windows-py37", "test-env/Scripts/python.exe"),
    ):
        steps = _jobs()[job_id]["steps"]
        assert steps[0]["with"]["ref"] == "${{ inputs.checkout-ref || github.ref }}"
        build_index = next(i for i, step in enumerate(steps) if step.get("uses") == "./.github/actions/build-wheel")
        assert steps[build_index]["with"]["test-wheel"] == "false"
        tooling_index = next(
            i for i, step in enumerate(steps) if step.get("name") == "Checkout workflow compatibility tooling"
        )
        tooling = steps[tooling_index]["with"]
        assert tooling["ref"] == "${{ github.workflow_sha }}"
        assert tooling["path"] == ".workflow-tools"
        assert tooling["persist-credentials"] is False
        assert "compatibility" in tooling["sparse-checkout"]
        assert "scripts/ci" in tooling["sparse-checkout"]
        smoke_index = next(
            i for i, step in enumerate(steps) if step.get("name") == "Test native Python 3.7 wheel with workflow smoke"
        )
        # Windows checks out workflow tooling before the build so the action
        # can use the workflow-owned signing script; Linux keeps it after.
        assert max(build_index, tooling_index) < smoke_index
        smoke = steps[smoke_index]
        assert "if" not in smoke
        run = smoke["run"]
        venv_creator = '"$PYTHON37_EXE" -m venv test-env' if job_id == "windows-py37" else "python -m venv test-env"
        assert venv_creator in run
        assert "--system-site-packages" not in run
        assert "python3.7 -m venv" not in run
        assert "source " not in run
        assert "sys.version_info[:2] == (3, 7)" in run
        assert "sys.prefix != sys.base_prefix" in run
        assert interpreter + " -m pip --version" in run
        assert interpreter + " .workflow-tools/scripts/ci/python37_wheel_smoke.py" in run
        assert interpreter + " -m pip check" in run
        assert run.index(venv_creator) < run.index("python37_wheel_smoke.py") < run.index(" -m pip check")


def test_native_py37_ci_exercises_the_real_action_venv() -> None:
    """Keep Windows and macOS venv/ensurepip regressions on the native CI path."""
    ci = yaml_loads((REPO_ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8"))
    job = ci["jobs"]["python37-native"]
    # Without a job-level bound a lost macOS runner inherits GitHub's 360 min
    # default and ends as "abandoned", turning the aggregate gate red with no
    # usable log. Keep the bounded failure in place.
    assert job.get("timeout-minutes") == 60
    build = next(step for step in job["steps"] if step.get("uses") == "./.github/actions/build-wheel")
    assert build["with"]["python-version"] == "3.7"
    assert build["with"]["test-wheel"] == (
        "${{ (matrix.platform == 'windows-x86_64' || matrix.platform == 'macos-x86_64') && 'true' || 'false' }}"
    )
    action = yaml_loads((REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8"))
    test_wheel = next(step for step in action["runs"]["steps"] if step.get("name") == "Test wheel")
    assert test_wheel["if"] == "inputs.test-wheel == 'true'"
    assert "python -m venv test-env" in test_wheel["run"]
    assert "pip install --force-reinstall dist/*.whl" in test_wheel["run"]
    install = next(step for step in job["steps"] if step.get("name") == "Install native wheel")
    for os_name, interpreter in (
        ("Windows", "test-env/Scripts/python.exe"),
        ("macOS", "test-env/bin/python"),
    ):
        verify = next(
            step for step in job["steps"] if step.get("name") == "Verify " + os_name + " Python 3.7 clean venv"
        )
        assert job["steps"].index(build) < job["steps"].index(verify) < job["steps"].index(install)
        assert verify["if"] == "runner.os == '" + os_name + "'"
        assert verify["shell"] == "bash"
        assert "continue-on-error" not in verify
        run = verify["run"]
        assert interpreter + " -c" in run
        assert "sys.prefix != sys.base_prefix" in run
        assert "sys.version_info[:2] == (3, 7)" in run
        assert interpreter + " -m pip check" in run
        assert interpreter + " -I scripts/ci/smoke_python37_runtime.py --profile native_py37" in run


def test_native_py37_backfill_resolves_declared_dependencies_after_isolated_smoke() -> None:
    """A no-deps runtime smoke cannot satisfy a declared-dependency check."""
    for job_id, interpreter in (
        ("linux-py37", "test-env/bin/python"),
        ("windows-py37", "test-env/Scripts/python.exe"),
    ):
        smoke = next(
            step
            for step in _jobs()[job_id]["steps"]
            if step.get("name") == "Test native Python 3.7 wheel with workflow smoke"
        )
        run = smoke["run"]
        install = interpreter + " -m pip install --force-reinstall dist/*.whl"
        check = interpreter + " -m pip check"
        assert install in run.splitlines()
        assert check in run.splitlines()
        assert run.index("python37_wheel_smoke.py") < run.index(install) < run.index(check)
        assert "--no-deps" not in run
        assert "--ignore-requires-python" not in run


def test_shared_build_wheel_venv_upgrades_pip_before_installing() -> None:
    """Fresh py37 venvs need their own Python 3.7-compatible pip upgrade.

    The venv does not inherit the setup interpreter's upgraded pip; CPython
    3.7.9 seeds pip 20.1.1 through ensurepip.
    """
    action = yaml_loads((REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8"))
    test_wheel = next(step for step in action["runs"]["steps"] if step.get("name") == "Test wheel")
    run = test_wheel["run"]
    # The ceiling keeps Python 3.7 installable: pip 24.1+ drops py37.
    assert 'python -m pip install --upgrade "pip<24.1" wheel' in run
    # `pip install --upgrade pip` replaces the running pip.exe and dies with
    # WinError 5 on Windows; upgrading through `python -m pip` avoids that.
    assert "pip install --upgrade pip" not in run
    install = "pip install --force-reinstall dist/*.whl"
    assert run.index("--upgrade") < run.index(install)


def test_macos_py37_smoke_upgrades_pip_before_installing() -> None:
    """The macOS smoke must use the native interpreter, not runner Python."""
    smoke = next(
        step
        for step in _jobs()["macos-py37"]["steps"]
        if step.get("name") == "Test native Python 3.7 wheel with workflow smoke"
    )
    run = smoke["run"]
    assert 'python3.7 -m pip install --upgrade "pip<24.1" wheel' in run
    assert run.index("--upgrade") < run.index("python37_wheel_smoke.py")
    assert "python3.7 -m pip --version" in run
    assert "python3.7 .workflow-tools/scripts/ci/python37_wheel_smoke.py" in run
    assert "python -m pip" not in run
    assert "python .workflow-tools/" not in run


def test_linux_py37_docker_run_authenticates_to_ghcr() -> None:
    """Raw docker run pulls of python-3.7-builder must log in to ghcr.io first."""
    action = yaml_loads((REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8"))
    inputs = action["inputs"]
    assert inputs["ghcr-username"]["required"] is False
    assert inputs["ghcr-token"]["required"] is False

    steps = action["runs"]["steps"]
    login_index = next(
        index for index, step in enumerate(steps) if step.get("name") == "Log in to GHCR for Python 3.7 builder image"
    )
    check_index = next(
        index for index, step in enumerate(steps) if step.get("name") == "Check Python compatibility wheel contract"
    )
    assert login_index < check_index
    login_step = steps[login_index]
    assert login_step["if"] == "runner.os == 'Linux' && inputs.python-version == '3.7'"
    assert login_step["env"] == {
        "GHCR_USERNAME": "${{ inputs.ghcr-username || github.actor }}",
        "GHCR_TOKEN": "${{ inputs.ghcr-token || github.token }}",
    }
    assert "docker login ghcr.io" in login_step["run"]
    assert "--password-stdin" in login_step["run"]

    ci_workflow = yaml_loads((REPO_ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8"))
    ci_native = ci_workflow["jobs"]["python37-native"]
    ci_build = next(step for step in ci_native["steps"] if step.get("uses") == "./.github/actions/build-wheel")
    assert ci_build["with"]["ghcr-username"] == "${{ github.actor }}"
    assert ci_build["with"]["ghcr-token"] == "${{ secrets.PERSONAL_ACCESS_TOKEN || github.token }}"
    ci_start = next(
        step for step in ci_native["steps"] if step.get("name") == "Start Linux Python 3.7 builder container"
    )
    assert ci_start["env"] == {
        "GHCR_USERNAME": "${{ github.actor }}",
        "GHCR_TOKEN": "${{ secrets.PERSONAL_ACCESS_TOKEN || github.token }}",
    }
    assert ci_start["run"].index("docker login ghcr.io") < ci_start["run"].index("docker run -d")

    bw_native = _jobs()["linux-py37"]
    assert bw_native["permissions"]["packages"] == "read"
    bw_build = next(step for step in bw_native["steps"] if step.get("uses") == "./.github/actions/build-wheel")
    assert bw_build["with"]["ghcr-username"] == "${{ github.actor }}"
    assert bw_build["with"]["ghcr-token"] == "${{ secrets.RELEASE_TOKEN || github.token }}"


def test_macos_py37_backfill_restores_only_workflow_owned_actions_before_build() -> None:
    job = _jobs()["macos-py37"]
    assert job["runs-on"] == "macos-15-intel"
    assert job["continue-on-error"] is True
    steps = job["steps"]
    assert steps[0]["with"]["ref"] == "${{ inputs.checkout-ref || github.ref }}"
    tooling = next(step for step in steps if step.get("name") == "Checkout workflow compatibility tooling")
    restore = next(step for step in steps if step.get("name") == "Restore current build action for backfills")
    build = next(step for step in steps if step.get("uses") == "./.github/actions/build-wheel")
    assert steps.index(tooling) < steps.index(restore) < steps.index(build)
    assert tooling["with"]["ref"] == "${{ github.workflow_sha }}"
    assert tooling["with"]["path"] == ".workflow-tools"
    assert tooling["with"]["persist-credentials"] is False
    assert set(tooling["with"]["sparse-checkout"].splitlines()) == {
        "compatibility",
        "scripts/ci",
        ".github/actions/build-wheel",
        ".github/actions/setup-macos-python37",
    }
    assert restore["run"].splitlines() == [
        "set -euo pipefail",
        "rm -rf .github/actions/build-wheel .github/actions/setup-macos-python37",
        "mkdir -p .github/actions",
        "cp -R .workflow-tools/.github/actions/build-wheel .github/actions/build-wheel",
        "cp -R .workflow-tools/.github/actions/setup-macos-python37 .github/actions/setup-macos-python37",
    ]
    assert build["with"]["target"] == "x86_64-apple-darwin"
    assert build["with"]["artifact-name"] == "spike-wheels-macos-x86_64-py37"


def test_macos_py37_setup_refuses_non_intel_before_installing() -> None:
    action = yaml_loads(
        (REPO_ROOT / ".github" / "actions" / "setup-macos-python37" / "action.yml").read_text(encoding="utf-8")
    )
    guard, install, verify = action["runs"]["steps"]
    assert guard["name"] == "Require an Intel macOS runner"
    assert 'machine="$(uname -m)"' in guard["run"]
    assert 'if [[ "$machine" != "x86_64" ]]; then' in guard["run"]
    assert "exit 1" in guard["run"]
    assert "sudo installer" in install["run"]
    assert 'platform.machine() == "x86_64"' in verify["run"]
    assert not any("softwareupdate --install-rosetta" in step["run"] for step in action["runs"]["steps"])


def test_py37_lite_notices_use_the_actual_package_checkout() -> None:
    """A container without usable git metadata must not produce an unknown revision."""
    steps = _jobs()["py37-lite"]["steps"]
    checkout = next(step for step in steps if step.get("uses") == "actions/checkout@v6")
    generate = next(step for step in steps if step.get("name") == "Generate third-party license texts")
    assert checkout["with"]["ref"] == "${{ inputs.checkout-ref || github.ref }}"
    assert checkout["id"] == "package_source"
    assert generate["env"]["DCC_MCP_SOURCE_REVISION"] == "${{ steps.package_source.outputs.commit }}"
    assert generate["shell"] == "bash"
    assert "^[a-f0-9]{40}$" in generate["run"]
    assert generate["run"].index("exit 1") < generate["run"].index("generate_third_party_licenses.py")
