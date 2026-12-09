"""Contract for the pure instance-reuse decision rule shared by CLI and adapters."""

from __future__ import annotations

from dcc_mcp_core._runtime.instance_reuse import AMBIGUOUS
from dcc_mcp_core._runtime.instance_reuse import ATTACH
from dcc_mcp_core._runtime.instance_reuse import BLOCKED
from dcc_mcp_core._runtime.instance_reuse import CODE_RELOAD
from dcc_mcp_core._runtime.instance_reuse import LAUNCH
from dcc_mcp_core._runtime.instance_reuse import NEW_SCENE
from dcc_mcp_core._runtime.instance_reuse import PENDING_REGISTRATION
from dcc_mcp_core._runtime.instance_reuse import PINNED_UNAVAILABLE
from dcc_mcp_core._runtime.instance_reuse import RESTART
from dcc_mcp_core._runtime.instance_reuse import SAVE_FIRST
from dcc_mcp_core._runtime.instance_reuse import SCENE_PRESERVED
from dcc_mcp_core._runtime.instance_reuse import ObservedInstance
from dcc_mcp_core._runtime.instance_reuse import ObservedProcess
from dcc_mcp_core._runtime.instance_reuse import decide_instance_reuse

A = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
B = "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff"


def _instance(instance_id=A, dcc_type="maya", pid=4101, routable=True, dirty=False):
    return ObservedInstance(
        instance_id=instance_id,
        dcc_type=dcc_type,
        pid=pid,
        routable=routable,
        scene_dirty=dirty,
    )


def test_one_routable_instance_stays_on_same_process_and_id():
    decision = decide_instance_reuse([_instance()], "maya")
    assert decision.action == NEW_SCENE
    assert decision.instance_id == A
    assert decision.pid == 4101
    assert decision.reason == "scene_clean"


def test_attach_action_keeps_existing_scene_when_no_replacement_is_requested():
    decision = decide_instance_reuse([_instance()], "maya", replace_scene=False)
    assert decision.action == ATTACH
    assert (decision.instance_id, decision.pid) == (A, 4101)


def test_pinned_instance_is_used_even_when_other_instances_exist():
    decision = decide_instance_reuse(
        [_instance(A, pid=4101), _instance(B, pid=4202)],
        "maya",
        pinned_instance_id=B,
    )
    assert decision.action == NEW_SCENE
    assert decision.instance_id == B
    assert decision.pid == 4202


def test_pinned_instance_unavailable_is_blocked_never_launches_replacement():
    decision = decide_instance_reuse(
        [_instance(A, pid=4101)],
        "maya",
        pinned_instance_id=B,
    )
    assert decision.action == BLOCKED
    assert decision.reason == PINNED_UNAVAILABLE
    assert decision.instance_id is None
    assert decision.pid == 0


def test_pinned_instance_not_routable_is_blocked():
    decision = decide_instance_reuse(
        [_instance(A, routable=False)],
        "maya",
        pinned_instance_id=A,
    )
    assert decision.action == BLOCKED
    assert decision.reason == PINNED_UNAVAILABLE


def test_zero_instances_requests_authorized_launch():
    decision = decide_instance_reuse([], "maya")
    assert decision.action == LAUNCH
    assert decision.instance_id is None
    assert decision.pid == 0
    assert decision.reason == "zero_instances"


def test_ambiguous_instances_refuse_to_choose():
    decision = decide_instance_reuse([_instance(A), _instance(B)], "maya")
    assert decision.action == BLOCKED
    assert decision.reason == AMBIGUOUS
    assert decision.instance_id is None


def test_dirty_scene_is_saved_first_and_never_discarded():
    decision = decide_instance_reuse([_instance(dirty=True)], "maya")
    assert decision.action == SAVE_FIRST
    assert decision.instance_id == A
    assert decision.pid == 4101
    assert "dirty" in decision.reason


def test_explicit_force_allows_discarding_dirty_scene():
    decision = decide_instance_reuse([_instance(dirty=True)], "maya", force_discard_dirty=True)
    assert decision.action == NEW_SCENE
    assert decision.instance_id == A


def test_code_reload_is_the_only_restart_reason():
    decision = decide_instance_reuse([_instance()], "maya", code_reload_required=True)
    assert decision.action == RESTART
    assert decision.instance_id == A
    assert decision.reason == CODE_RELOAD


def test_code_reload_with_no_instance_launches_instead_of_restarting():
    decision = decide_instance_reuse([], "maya", code_reload_required=True)
    assert decision.action == LAUNCH
    assert decision.reason == "zero_instances"


# -- NACK P1 regressions ------------------------------------------------------


def test_preserve_scene_wins_over_force_discard_on_dirty_scene():
    """Review finding: dirty + replace_scene=False + force must still attach."""
    decision = decide_instance_reuse(
        [_instance(dirty=True)],
        "maya",
        replace_scene=False,
        force_discard_dirty=True,
    )
    assert decision.action == ATTACH
    assert decision.reason == SCENE_PRESERVED
    assert decision.instance_id == A
    assert decision.pid == 4101


def test_dirty_scene_blocks_restart_until_saved_or_forced():
    """Review finding: code reload must not silently discard unsaved work."""
    decision = decide_instance_reuse(
        [_instance(dirty=True)],
        "maya",
        code_reload_required=True,
    )
    assert decision.action == SAVE_FIRST
    assert decision.instance_id == A
    assert decision.reason == "scene_dirty"


def test_explicit_force_allows_restart_on_dirty_scene():
    decision = decide_instance_reuse(
        [_instance(dirty=True)],
        "maya",
        code_reload_required=True,
        force_discard_dirty=True,
    )
    assert decision.action == RESTART
    assert decision.reason == CODE_RELOAD


def test_unroutable_same_dcc_instance_blocks_as_pending_registration():
    """Review finding: a known-but-unroutable host is not a launch signal."""
    decision = decide_instance_reuse(
        [_instance(A, pid=4101, routable=False)],
        "maya",
    )
    assert decision.action == BLOCKED
    assert decision.reason == PENDING_REGISTRATION
    assert decision.instance_id is None
    assert decision.pid == 0


def test_local_process_without_registration_blocks_as_pending():
    """Review finding: local Maya that has not registered is not zero instances."""
    decision = decide_instance_reuse(
        [],
        "maya",
        local_processes=(ObservedProcess(dcc_type="maya", pid=4101),),
    )
    assert decision.action == BLOCKED
    assert decision.reason == PENDING_REGISTRATION
    assert decision.instance_id is None
    assert decision.pid == 0


def test_pending_process_of_other_dcc_type_does_not_block():
    decision = decide_instance_reuse(
        [],
        "maya",
        local_processes=(ObservedProcess(dcc_type="blender", pid=4101),),
    )
    assert decision.action == LAUNCH
    assert decision.reason == "zero_instances"


def test_other_dcc_and_malformed_observations_are_ignored():
    observations = [
        _instance(B, dcc_type="blender"),
        _instance("not-a-uuid"),
    ]
    assert decide_instance_reuse(observations, "maya").action == LAUNCH


def test_decision_is_pure_and_does_not_mutate_observations():
    observations = [_instance(A), _instance(B, pid=4202)]
    snapshot = tuple(observations)
    first = decide_instance_reuse(observations, "maya", pinned_instance_id=B)
    second = decide_instance_reuse(observations, "maya", pinned_instance_id=B)
    assert first == second
    assert tuple(observations) == snapshot
