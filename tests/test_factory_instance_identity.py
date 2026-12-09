"""Contract for a host UI reading its own adapter's process-local identity."""

from __future__ import annotations

from threading import Event
from threading import Lock
from threading import RLock
from threading import Thread
from types import SimpleNamespace
from uuid import UUID

import pytest

from dcc_mcp_core import factory

A = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
B = "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff"


@pytest.mark.parametrize("raw", [A.upper(), "{" + A + "}", UUID(A)])
def test_canonical_snapshot_of_active_owner(raw):
    server = SimpleNamespace(is_running=True, instance_id=raw)
    assert factory.snapshot_instance_id(lambda: server, lock=Lock()) == A


@pytest.mark.parametrize(
    "server",
    [None, SimpleNamespace(is_running=True), SimpleNamespace(is_running=False, instance_id=A)]
    + [SimpleNamespace(is_running=True, instance_id=x) for x in (None, "", "unknown", "aaaa", 123)],
)
def test_unavailable_does_not_generate_an_identity(server):
    assert factory.snapshot_instance_id(lambda: server, lock=Lock()) is None


def test_each_snapshot_uses_only_its_supplied_owner():
    holder_a = [SimpleNamespace(is_running=True, instance_id=A)]
    holder_b = [SimpleNamespace(is_running=True, instance_id=B)]
    lock_a, lock_b = Lock(), Lock()

    def read(holder, lock):
        return factory.snapshot_instance_id(lambda: factory.get_server_instance(holder), lock=lock)

    assert read(holder_a, lock_a) == A
    assert read(holder_b, lock_b) == B
    with lock_a:
        holder_a[0] = None
    assert read(holder_a, lock_a) is None
    assert read(holder_b, lock_b) == B


def test_busy_lifecycle_never_reads_or_waits_for_owner():
    lock = RLock()
    result = []
    done = Event()

    def read():
        result.append(factory.snapshot_instance_id(lambda: pytest.fail("owner is busy"), lock=lock))
        done.set()

    with lock:
        worker = Thread(target=read)
        worker.start()
        completed_while_locked = done.wait(2)
    worker.join(2)
    assert completed_while_locked and result == [None]


def test_read_error_is_not_a_missing_id_and_guard_is_released():
    lock = Lock()

    def broken():
        raise RuntimeError("owner read failed")

    with pytest.raises(RuntimeError, match="owner read failed"):
        factory.snapshot_instance_id(broken, lock=lock)
    assert lock.acquire(False)
    lock.release()
