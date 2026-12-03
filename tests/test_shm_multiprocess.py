"""True multi-process seqlock and thread-concurrency tests for PySharedBuffer and PySharedSceneBuffer."""

from __future__ import annotations

import os
import subprocess
import sys
import threading
import zlib

from dcc_mcp_core import PySceneDataKind
from dcc_mcp_core import PySharedBuffer
from dcc_mcp_core import PySharedSceneBuffer

_WRITER_CODE = """
import os, struct, sys, zlib
from dcc_mcp_core import PySharedBuffer

name = os.environ["SHM_NAME"]
buf_id = os.environ["SHM_ID"]
writer_id = int(os.environ.get("SHM_WRITER_ID", "1"))
iters = int(os.environ["SHM_ITERS"])
send_done = os.environ.get("SHM_SEND_DONE", "0") == "1"

buf = PySharedBuffer.open(name, buf_id)
sizes = [17, 512, 4096, 32768, 65000]
for g in range(1, iters + 1):
    sz = sizes[g % len(sizes)]
    pat = (g * 31 ^ writer_id) & 0xFF
    payload = bytes(((pat + (i & 0x1F)) & 0xFF) for i in range(sz))
    header = struct.pack("<IQI", writer_id, g, sz)
    body = header + payload
    crc = zlib.crc32(body) & 0xFFFFFFFF
    buf.write(body + struct.pack("<I", crc))

if send_done:
    buf.write(b"__PY_SHM_DONE__")
"""

_READER_CODE = """
import os, struct, sys, time, zlib
from dcc_mcp_core import PySharedBuffer

name = os.environ["SHM_NAME"]
buf_id = os.environ["SHM_ID"]
check_monotonic = os.environ.get("SHM_MONOTONIC", "1") == "1"
min_reads = int(os.environ.get("SHM_MIN_READS", "5"))

buf = PySharedBuffer.open(name, buf_id)
deadline = time.monotonic() + 15.0
last_gen = 0
verified = 0

while time.monotonic() < deadline:
    raw = buf.read()
    if raw == b"__PY_SHM_DONE__":
        break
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
    verified += 1

assert verified >= min_reads, f"only verified {verified} frames (< {min_reads})"
"""


def _make_frame(writer_id: int, gen_num: int, sz: int) -> bytes:
    import struct

    pat = (gen_num * 31 ^ writer_id) & 0xFF
    payload = bytes(((pat + (i & 0x1F)) & 0xFF) for i in range(sz))
    header = struct.pack("<IQI", writer_id, gen_num, sz)
    body = header + payload
    crc = zlib.crc32(body) & 0xFFFFFFFF
    return body + struct.pack("<I", crc)


def test_multiprocess_single_writer_two_readers_zero_torn_reads() -> None:
    buf = PySharedBuffer.create(capacity=64 * 1024)
    buf.write(_make_frame(1, 0, 17))

    base_env = os.environ.copy()
    base_env["SHM_NAME"] = buf.name()
    base_env["SHM_ID"] = buf.id

    readers = []
    for _ in range(2):
        r_env = base_env.copy()
        r_env["SHM_MONOTONIC"] = "1"
        r_env["SHM_MIN_READS"] = "5"
        readers.append(
            subprocess.Popen(
                [sys.executable, "-c", _READER_CODE],
                env=r_env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
        )

    w_env = base_env.copy()
    w_env["SHM_WRITER_ID"] = "1"
    w_env["SHM_ITERS"] = "300"
    w_env["SHM_SEND_DONE"] = "1"
    writer = subprocess.Popen(
        [sys.executable, "-c", _WRITER_CODE],
        env=w_env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )

    w_out, w_err = writer.communicate(timeout=30)
    assert writer.returncode == 0, f"writer failed: stdout={w_out} stderr={w_err}"

    for idx, proc in enumerate(readers):
        r_out, r_err = proc.communicate(timeout=30)
        assert proc.returncode == 0, f"reader {idx} failed: stdout={r_out} stderr={r_err}"


def test_multiprocess_two_writers_two_readers_contention() -> None:
    buf = PySharedBuffer.create(capacity=64 * 1024)
    buf.write(_make_frame(1, 0, 32))

    base_env = os.environ.copy()
    base_env["SHM_NAME"] = buf.name()
    base_env["SHM_ID"] = buf.id

    readers = []
    for _ in range(2):
        r_env = base_env.copy()
        r_env["SHM_MONOTONIC"] = "0"
        r_env["SHM_MIN_READS"] = "5"
        readers.append(
            subprocess.Popen(
                [sys.executable, "-c", _READER_CODE],
                env=r_env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
        )

    writers = []
    for wid in (1, 2):
        w_env = base_env.copy()
        w_env["SHM_WRITER_ID"] = str(wid)
        w_env["SHM_ITERS"] = "200"
        w_env["SHM_SEND_DONE"] = "0"
        writers.append(
            subprocess.Popen(
                [sys.executable, "-c", _WRITER_CODE],
                env=w_env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
        )

    for idx, proc in enumerate(writers):
        w_out, w_err = proc.communicate(timeout=30)
        assert proc.returncode == 0, f"writer {idx} failed: stdout={w_out} stderr={w_err}"

    buf.write(b"__PY_SHM_DONE__")

    for idx, proc in enumerate(readers):
        r_out, r_err = proc.communicate(timeout=30)
        assert proc.returncode == 0, f"reader {idx} failed: stdout={r_out} stderr={r_err}"


def test_python_threads_concurrent_shared_and_scene_buffers() -> None:
    buf = PySharedBuffer.create(capacity=8192)
    buf.write(_make_frame(1, 0, 64))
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
        threading.Thread(target=writer_fn, args=(1,)),
        threading.Thread(target=writer_fn, args=(2,)),
        threading.Thread(target=reader_fn),
        threading.Thread(target=reader_fn),
        threading.Thread(target=scene_fn),
    ]
    for t in threads:
        t.start()
    for t in threads:
        t.join(timeout=30)
        assert not t.is_alive()

    assert not errors, f"concurrent thread errors: {errors}"
