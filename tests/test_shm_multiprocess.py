"""True multi-process seqlock and thread-concurrency tests for PySharedBuffer and PySharedSceneBuffer.

Writers publish a distinct READY frame (gen 0) before numbered frames and a
DONE marker at the end. Readers require frames from every expected writer and
a minimum number of verified frames, so counting the parent's seed frame can
no longer make a test pass without observing real writer output.
"""

from __future__ import annotations

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import zlib

from dcc_mcp_core import PySceneDataKind
from dcc_mcp_core import PySharedBuffer
from dcc_mcp_core import PySharedSceneBuffer

_WRITER_CODE = """
import os, struct, zlib
from dcc_mcp_core import PySharedBuffer

name = os.environ["SHM_NAME"]
buf_id = os.environ["SHM_ID"]
writer_id = int(os.environ.get("SHM_WRITER_ID", "1"))
iters = int(os.environ["SHM_ITERS"])
send_done = os.environ.get("SHM_SEND_DONE", "0") == "1"

def frame(wid, g, sz):
    pat = (g * 31 ^ wid) & 0xFF
    payload = bytes(((pat + (i & 0x1F)) & 0xFF) for i in range(sz))
    body = struct.pack("<IQI", wid, g, sz) + payload
    return body + struct.pack("<I", zlib.crc32(body) & 0xFFFFFFFF)

buf = PySharedBuffer.open(name, buf_id)
ready_dir = os.environ.get("SHM_READY_DIR")
if ready_dir:
    with open(os.path.join(ready_dir, "writer-%d.ready" % writer_id), "wb") as fh:
        fh.write(b"1")
sizes = [17, 512, 4096, 32768, 65000]
for g in range(1, iters + 1):
    buf.write(frame(writer_id, g, sizes[g % len(sizes)]))

if send_done:
    buf.write(b"__PY_SHM_DONE__")
"""

_READER_CODE = """
import os, struct, time, zlib
from dcc_mcp_core import PySharedBuffer

name = os.environ["SHM_NAME"]
buf_id = os.environ["SHM_ID"]
check_monotonic = os.environ.get("SHM_MONOTONIC", "1") == "1"
min_reads = int(os.environ.get("SHM_MIN_READS", "5"))
expected_writers = {int(w) for w in os.environ.get("SHM_EXPECTED_WRITERS", "1").split(",")}

buf = PySharedBuffer.open(name, buf_id)
ack_dir = os.environ.get("SHM_ACK_DIR")
reader_id = os.environ.get("SHM_READER_ID", "0")

def write_ack():
    if ack_dir:
        with open(os.path.join(ack_dir, "reader-%s.ack" % reader_id), "wb") as fh:
            fh.write(b"1")

deadline = time.monotonic() + 30.0
last_gen = 0
verified = 0
seen_writers = set()
seen_frames = set()

while time.monotonic() < deadline:
    raw = buf.read()
    satisfied = verified >= min_reads and expected_writers <= seen_writers
    if raw == b"__PY_SHM_DONE__":
        # DONE is not proof that frames were observed; a late reader could
        # otherwise exit with verified=0 after a fast writer finished. Only
        # acknowledge and exit once real frames have been verified.
        if satisfied:
            write_ack()
            break
        time.sleep(0.001)
        continue
    if not raw:
        time.sleep(0.001)
        continue
    assert len(raw) >= 20, f"frame too short: {len(raw)}"
    writer_id, gen_num, sz = struct.unpack("<IQI", raw[:16])
    expected_total = 16 + sz + 4
    assert len(raw) == expected_total, f"torn length: {len(raw)} != {expected_total}"
    expected_crc = zlib.crc32(raw[:16 + sz]) & 0xFFFFFFFF
    (actual_crc,) = struct.unpack("<I", raw[16 + sz:expected_total])
    assert actual_crc == expected_crc, f"torn crc for writer={writer_id} gen={gen_num}"
    pat = (gen_num * 31 ^ writer_id) & 0xFF
    expected_payload = bytes(((pat + (i & 0x1F)) & 0xFF) for i in range(sz))
    assert raw[16:16 + sz] == expected_payload, f"torn payload at gen={gen_num}"
    if check_monotonic:
        assert gen_num >= last_gen, f"non-monotonic gen: {gen_num} < {last_gen}"
        last_gen = gen_num
    if gen_num == 0:
        continue  # seed/READY frame; only numbered frames count
    frame_key = (writer_id, gen_num)
    if frame_key in seen_frames:
        continue  # re-reading a stable frame must not inflate the count
    seen_frames.add(frame_key)
    seen_writers.add(writer_id)
    verified += 1
    if verified >= min_reads and expected_writers <= seen_writers:
        write_ack()
        break

assert verified >= min_reads, f"only verified {verified} frames (< {min_reads})"
assert expected_writers <= seen_writers, f"never saw frames from {expected_writers - seen_writers}"
"""


def _make_frame(writer_id: int, gen_num: int, sz: int) -> bytes:
    import struct

    pat = (gen_num * 31 ^ writer_id) & 0xFF
    payload = bytes(((pat + (i & 0x1F)) & 0xFF) for i in range(sz))
    body = struct.pack("<IQI", writer_id, gen_num, sz) + payload
    crc = zlib.crc32(body) & 0xFFFFFFFF
    return body + struct.pack("<I", crc)


def _spawn(env: dict[str, str], code: str) -> subprocess.Popen[bytes]:
    return subprocess.Popen(
        [sys.executable, "-c", code],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )


def _finish(procs: list[tuple[str, subprocess.Popen[bytes]]]) -> None:
    """Bounded wait with guaranteed kill/reap on timeout."""
    try:
        for label, proc in procs:
            try:
                out, err = proc.communicate(timeout=30)
            except subprocess.TimeoutExpired:
                proc.kill()
                out, err = proc.communicate()
                raise AssertionError(f"{label} timed out and was killed: {err!r}") from None
            assert proc.returncode == 0, f"{label} failed: stdout={out!r} stderr={err!r}"
    finally:
        for _, proc in procs:
            if proc.poll() is None:
                proc.kill()
                proc.communicate()


def _wait_writer_ready(ready_dir: str, expected_writers: set[int], timeout: float = 30.0) -> None:
    """Wait for per-writer READY files; these cannot be overwritten by frames."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if all((Path(ready_dir) / f"writer-{wid}.ready").exists() for wid in expected_writers):
            return
        time.sleep(0.002)
    raise AssertionError(f"writers {expected_writers} never created READY markers")


def _wait_reader_ack(ack_dir: str, expected_readers: int, timeout: float = 30.0) -> None:
    """Wait until every reader has verified frames before publishing DONE."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if all((Path(ack_dir) / f"reader-{idx}.ack").exists() for idx in range(expected_readers)):
            return
        time.sleep(0.002)
    raise AssertionError(f"readers 0..{expected_readers} never acknowledged verified frames")


def test_multiprocess_single_writer_two_readers_zero_torn_reads() -> None:
    buf = PySharedBuffer.create(capacity=64 * 1024)

    with tempfile.TemporaryDirectory(prefix="dcc-mcp-shm-ready-") as ready_dir, tempfile.TemporaryDirectory(
        prefix="dcc-mcp-shm-ack-"
    ) as ack_dir:
        base_env = os.environ.copy()
        base_env["SHM_NAME"] = buf.name()
        base_env["SHM_ID"] = buf.id
        base_env["SHM_READY_DIR"] = ready_dir
        base_env["SHM_ACK_DIR"] = ack_dir

        readers = []
        for idx in range(2):
            r_env = base_env.copy()
            r_env["SHM_MONOTONIC"] = "1"
            r_env["SHM_MIN_READS"] = "5"
            r_env["SHM_EXPECTED_WRITERS"] = "1"
            r_env["SHM_READER_ID"] = str(idx)
            readers.append(("reader", _spawn(r_env, _READER_CODE)))

        w_env = base_env.copy()
        w_env["SHM_WRITER_ID"] = "1"
        w_env["SHM_ITERS"] = "300"
        w_env["SHM_SEND_DONE"] = "0"
        writer = _spawn(w_env, _WRITER_CODE)

        _wait_writer_ready(ready_dir, {1})
        _wait_reader_ack(ack_dir, 2)
        buf.write(b"__PY_SHM_DONE__")

        _finish([("writer", writer), *readers])


def test_multiprocess_two_writers_two_readers_contention() -> None:
    buf = PySharedBuffer.create(capacity=64 * 1024)

    with tempfile.TemporaryDirectory(prefix="dcc-mcp-shm-ready-") as ready_dir, tempfile.TemporaryDirectory(
        prefix="dcc-mcp-shm-ack-"
    ) as ack_dir:
        base_env = os.environ.copy()
        base_env["SHM_NAME"] = buf.name()
        base_env["SHM_ID"] = buf.id
        base_env["SHM_READY_DIR"] = ready_dir
        base_env["SHM_ACK_DIR"] = ack_dir

        readers = []
        for idx in range(2):
            r_env = base_env.copy()
            r_env["SHM_MONOTONIC"] = "0"
            r_env["SHM_MIN_READS"] = "5"
            r_env["SHM_EXPECTED_WRITERS"] = "1,2"
            r_env["SHM_READER_ID"] = str(idx)
            readers.append(("reader", _spawn(r_env, _READER_CODE)))

        writers = []
        for wid in (1, 2):
            w_env = base_env.copy()
            w_env["SHM_WRITER_ID"] = str(wid)
            w_env["SHM_ITERS"] = "200"
            w_env["SHM_SEND_DONE"] = "0"
            writers.append((f"writer {wid}", _spawn(w_env, _WRITER_CODE)))

        _wait_writer_ready(ready_dir, {1, 2})

        _finish(writers)

        _wait_reader_ack(ack_dir, 2)
        buf.write(b"__PY_SHM_DONE__")

        _finish(readers)


def test_python_threads_concurrent_shared_and_scene_buffers() -> None:
    buf = PySharedBuffer.create(capacity=8192)
    errors: list[BaseException] = []

    def writer_fn(wid: int) -> None:
        try:
            for g in range(1, 150):
                buf.write(_make_frame(wid, g, 64 + (g % 200)))
        except BaseException as exc:
            errors.append(exc)

    def reader_fn() -> None:
        import struct

        try:
            for _ in range(200):
                raw = buf.read()
                if not raw:
                    continue
                wid, gen_num, sz = struct.unpack("<IQI", raw[:16])
                assert len(raw) == 16 + sz + 4
                expected_crc = zlib.crc32(raw[: 16 + sz]) & 0xFFFFFFFF
                (actual_crc,) = struct.unpack("<I", raw[16 + sz : 16 + sz + 4])
                assert actual_crc == expected_crc, f"crc mismatch wid={wid} gen={gen_num}"
        except BaseException as exc:
            errors.append(exc)

    def scene_fn() -> None:
        try:
            payload = b"Blender mesh cache " * 100
            for _ in range(20):
                ssb = PySharedSceneBuffer.write(
                    payload,
                    kind=PySceneDataKind.Geometry,
                    source_dcc="Blender",
                    use_compression=True,
                )
                assert ssb.compressed is True
                assert ssb.read() == payload
        except BaseException as exc:
            errors.append(exc)

    threads = [
        threading.Thread(target=writer_fn, args=(1,), daemon=True),
        threading.Thread(target=writer_fn, args=(2,), daemon=True),
        threading.Thread(target=reader_fn, daemon=True),
        threading.Thread(target=reader_fn, daemon=True),
        threading.Thread(target=scene_fn, daemon=True),
    ]
    for t in threads:
        t.start()
    for t in threads:
        t.join(timeout=30)
        assert not t.is_alive(), f"thread {t.name} still alive after 30s"

    assert not errors, f"concurrent thread errors: {errors}"
