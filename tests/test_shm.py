"""Tests for dcc-mcp-shm Python bindings.

Covers PySharedBuffer, PyBufferPool, PySceneDataKind, PySharedSceneBuffer.
All tests use in-process memory-mapped files (temp files) — no GPU or DCC
environment required.
"""

# Import future modules
from __future__ import annotations

# Import built-in modules
import json

# Import third-party modules
import pytest

# Import local modules
import dcc_mcp_core

try:
    import hypothesis
    from hypothesis import strategies as st
except ImportError:
    hypothesis = None  # type: ignore[assignment]
    st = None  # type: ignore[assignment]

# ── PySharedBuffer ────────────────────────────────────────────────────────────


class TestPySharedBuffer:
    def test_create_returns_instance(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=1024)
        assert buf is not None

    def test_capacity_matches_request(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=4096)
        assert buf.capacity() == 4096

    def test_write_and_read_roundtrip(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=1024)
        payload = b"vertex data xyz"
        written = buf.write(payload)
        assert written == len(payload)
        data = buf.read()
        assert data == payload

    def test_data_len_after_write(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=1024)
        buf.write(b"hello")
        assert buf.data_len() == 5

    def test_data_len_initial_zero(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=512)
        assert buf.data_len() == 0

    def test_clear_resets_data_len(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=512)
        buf.write(b"abc")
        buf.clear()
        assert buf.data_len() == 0

    def test_id_is_nonempty_string(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=256)
        assert isinstance(buf.id, str)
        assert len(buf.id) > 0

    def test_name_is_nonempty_string(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=256)
        name = buf.name()
        assert isinstance(name, str)
        assert len(name) > 0

    def test_descriptor_json_is_valid(self) -> None:
        import json

        buf = dcc_mcp_core.PySharedBuffer.create(capacity=512)
        buf.write(b"data")
        desc = buf.descriptor_json()
        parsed = json.loads(desc)
        assert isinstance(parsed, dict)

    def test_repr_contains_capacity(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=2048)
        r = repr(buf)
        assert "2048" in r

    def test_overwrite_replaces_data(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=1024)
        buf.write(b"first write")
        buf.write(b"second")
        data = buf.read()
        assert data == b"second"

    def test_write_empty_bytes(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=256)
        written = buf.write(b"")
        assert written == 0

    def test_write_binary_data(self) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=4096)
        binary = bytes(range(256)) * 4
        buf.write(binary)
        assert buf.read() == binary

    def test_open_reads_written_data(self) -> None:
        """PySharedBuffer.open opens an existing buffer by name+id and reads data."""
        buf1 = dcc_mcp_core.PySharedBuffer.create(capacity=1024)
        payload = b"shared memory cross read"
        buf1.write(payload)
        buf2 = dcc_mcp_core.PySharedBuffer.open(buf1.name(), buf1.id)
        assert buf2.read() == payload

    def test_open_capacity_matches_original(self) -> None:
        """Opened buffer reports the same capacity as the creator."""
        buf1 = dcc_mcp_core.PySharedBuffer.create(capacity=2048)
        buf2 = dcc_mcp_core.PySharedBuffer.open(buf1.name(), buf1.id)
        assert buf2.capacity() == buf1.capacity()

    def test_open_data_len_matches_after_write(self) -> None:
        """Opened buffer sees the correct data_len written by creator."""
        buf1 = dcc_mcp_core.PySharedBuffer.create(capacity=512)
        buf1.write(b"hello")
        buf2 = dcc_mcp_core.PySharedBuffer.open(buf1.name(), buf1.id)
        assert buf2.data_len() == 5

    def test_open_empty_buffer(self) -> None:
        """Opening a buffer that has not been written yet returns empty bytes."""
        buf1 = dcc_mcp_core.PySharedBuffer.create(capacity=256)
        buf2 = dcc_mcp_core.PySharedBuffer.open(buf1.name(), buf1.id)
        assert buf2.data_len() == 0
        assert buf2.read() == b""

    def test_open_binary_payload(self) -> None:
        """Binary payload is preserved through open+read roundtrip."""
        buf1 = dcc_mcp_core.PySharedBuffer.create(capacity=4096)
        payload = bytes(range(256))
        buf1.write(payload)
        buf2 = dcc_mcp_core.PySharedBuffer.open(buf1.name(), buf1.id)
        assert buf2.read() == payload

    def test_descriptor_json_contains_id_field(self) -> None:
        """descriptor_json dict contains an 'id' key with the buffer id."""
        import json

        buf = dcc_mcp_core.PySharedBuffer.create(capacity=512)
        parsed = json.loads(buf.descriptor_json())
        assert "id" in parsed
        assert parsed["id"] == buf.id

    def test_descriptor_json_contains_name_field(self) -> None:
        """descriptor_json dict contains a 'name' key."""
        import json

        buf = dcc_mcp_core.PySharedBuffer.create(capacity=512)
        parsed = json.loads(buf.descriptor_json())
        assert "name" in parsed
        assert len(parsed["name"]) > 0

    def test_descriptor_json_contains_capacity_field(self) -> None:
        """descriptor_json dict contains a 'capacity' key matching the buffer capacity."""
        import json

        buf = dcc_mcp_core.PySharedBuffer.create(capacity=1024)
        parsed = json.loads(buf.descriptor_json())
        assert "capacity" in parsed
        assert parsed["capacity"] == 1024


# ── PyBufferPool ──────────────────────────────────────────────────────────────


class TestPyBufferPool:
    def test_create_pool(self) -> None:
        pool = dcc_mcp_core.PyBufferPool(capacity=4, buffer_size=1024)
        assert pool is not None

    def test_capacity(self) -> None:
        pool = dcc_mcp_core.PyBufferPool(capacity=3, buffer_size=512)
        assert pool.capacity() == 3

    def test_buffer_size(self) -> None:
        pool = dcc_mcp_core.PyBufferPool(capacity=2, buffer_size=2048)
        assert pool.buffer_size() == 2048

    def test_initial_available_equals_capacity(self) -> None:
        pool = dcc_mcp_core.PyBufferPool(capacity=4, buffer_size=256)
        assert pool.available() == 4

    def test_acquire_returns_buffer(self) -> None:
        pool = dcc_mcp_core.PyBufferPool(capacity=2, buffer_size=512)
        buf = pool.acquire()
        assert buf is not None

    def test_acquire_and_use_buffer(self) -> None:
        pool = dcc_mcp_core.PyBufferPool(capacity=2, buffer_size=1024)
        buf = pool.acquire()
        written = buf.write(b"scene snapshot")
        assert written == len(b"scene snapshot")
        assert buf.read() == b"scene snapshot"

    def test_pool_exhaustion_raises(self) -> None:
        pool = dcc_mcp_core.PyBufferPool(capacity=1, buffer_size=512)
        _buf1 = pool.acquire()
        with pytest.raises(RuntimeError):
            _buf2 = pool.acquire()

    def test_repr_contains_capacity(self) -> None:
        pool = dcc_mcp_core.PyBufferPool(capacity=5, buffer_size=256)
        r = repr(pool)
        assert "5" in r


# ── PySceneDataKind ───────────────────────────────────────────────────────────


class TestPySceneDataKind:
    def test_geometry_exists(self) -> None:
        assert dcc_mcp_core.PySceneDataKind.Geometry is not None

    def test_animation_cache_exists(self) -> None:
        assert dcc_mcp_core.PySceneDataKind.AnimationCache is not None

    def test_screenshot_exists(self) -> None:
        assert dcc_mcp_core.PySceneDataKind.Screenshot is not None

    def test_arbitrary_exists(self) -> None:
        assert dcc_mcp_core.PySceneDataKind.Arbitrary is not None

    def test_equality(self) -> None:
        assert dcc_mcp_core.PySceneDataKind.Geometry == dcc_mcp_core.PySceneDataKind.Geometry

    def test_inequality(self) -> None:
        assert dcc_mcp_core.PySceneDataKind.Geometry != dcc_mcp_core.PySceneDataKind.Screenshot


# ── PySharedSceneBuffer ───────────────────────────────────────────────────────


class TestPySharedSceneBuffer:
    def test_write_and_read_roundtrip(self) -> None:
        data = b"geometry data " * 100
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(data=data)
        recovered = ssb.read()
        assert recovered == data

    def test_total_bytes(self) -> None:
        data = b"x" * 256
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(data=data)
        assert ssb.total_bytes == 256

    def test_id_is_nonempty(self) -> None:
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(data=b"test")
        assert len(ssb.id) > 0

    def test_is_inline_small_data(self) -> None:
        # Small payloads should be stored inline (not chunked).
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(data=b"small")
        assert ssb.is_inline is True
        assert ssb.is_chunked is False

    def test_with_compression(self) -> None:
        # Compressible data should round-trip correctly.
        data = b"A" * 4096
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(data=data, use_compression=True)
        recovered = ssb.read()
        assert recovered == data

    def test_with_kind_geometry(self) -> None:
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(
            data=b"vertices",
            kind=dcc_mcp_core.PySceneDataKind.Geometry,
        )
        assert ssb.total_bytes == len(b"vertices")

    def test_with_source_dcc(self) -> None:
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(
            data=b"frame data",
            kind=dcc_mcp_core.PySceneDataKind.Screenshot,
            source_dcc="Maya",
        )
        assert ssb.total_bytes == len(b"frame data")

    def test_descriptor_json_is_valid(self) -> None:
        import json

        ssb = dcc_mcp_core.PySharedSceneBuffer.write(data=b"payload")
        desc = ssb.descriptor_json()
        parsed = json.loads(desc)
        assert isinstance(parsed, dict)

    def test_repr_contains_id(self) -> None:
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(data=b"repr_test")
        r = repr(ssb)
        assert "PySharedSceneBuffer" in r

    def test_empty_data(self) -> None:
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(data=b"")
        recovered = ssb.read()
        assert recovered == b""

    def test_large_data_chunked(self) -> None:
        # Data larger than the chunk threshold should be stored as chunks.
        # The threshold is implementation-defined; use 512 KiB to be safe.
        data = b"B" * (512 * 1024)
        ssb = dcc_mcp_core.PySharedSceneBuffer.write(data=data)
        recovered = ssb.read()
        assert recovered == data
        assert ssb.total_bytes == len(data)


# ── Consolidated PySharedSceneBuffer metadata, compression, error paths ──────


class TestPySharedSceneBufferConsolidated:
    """Kind/source metadata, LZ4 compression invariants, and corruption handling."""

    @pytest.mark.parametrize(
        ("kind_attr", "expected_kind"),
        [
            ("Geometry", "geometry"),
            ("Screenshot", "screenshot"),
            ("AnimationCache", "animation_cache"),
            ("Arbitrary", "arbitrary"),
        ],
    )
    def test_kind_descriptor_mapping_and_roundtrip(self, kind_attr: str, expected_kind: str) -> None:
        kind = getattr(dcc_mcp_core.PySceneDataKind, kind_attr)
        payload = b"scene payload"
        buf = dcc_mcp_core.PySharedSceneBuffer.write(payload, kind=kind)
        dj = json.loads(buf.descriptor_json())
        assert dj["meta"]["kind"] == expected_kind
        assert dj["meta"]["id"] == buf.id
        assert dj["meta"]["total_bytes"] == len(payload)
        assert "created_at" in dj["meta"]
        assert "id" in dj["storage"]
        assert "name" in dj["storage"]
        assert "capacity" in dj["storage"]
        assert buf.read() == payload

    def test_default_kind_and_source_dcc(self) -> None:
        buf = dcc_mcp_core.PySharedSceneBuffer.write(b"default")
        dj = json.loads(buf.descriptor_json())
        assert dj["meta"]["kind"] == "arbitrary"
        assert dj["meta"]["source_dcc"] is None

    @pytest.mark.parametrize("source_dcc", ["maya", "blender", "houdini"])
    def test_source_dcc_preserved_in_descriptor(self, source_dcc: str) -> None:
        buf = dcc_mcp_core.PySharedSceneBuffer.write(b"data", source_dcc=source_dcc)
        dj = json.loads(buf.descriptor_json())
        assert dj["meta"]["source_dcc"] == source_dcc
        assert buf.read() == b"data"

    def test_unique_ids_and_unicode_roundtrip(self) -> None:
        payload = "こんにちは".encode()
        b1 = dcc_mcp_core.PySharedSceneBuffer.write(payload, use_compression=False)
        b2 = dcc_mcp_core.PySharedSceneBuffer.write(payload, use_compression=True)
        assert b1.id != b2.id
        assert b1.read() == payload
        assert b2.read() == payload

    def test_compressed_flag_and_descriptor_consistency(self) -> None:
        compressible = bytes(range(32)) * 32
        buf_comp = dcc_mcp_core.PySharedSceneBuffer.write(compressible, source_dcc="Maya", use_compression=True)
        assert buf_comp.compressed is True
        assert json.loads(buf_comp.descriptor_json())["meta"]["compressed"] is True

        buf_empty = dcc_mcp_core.PySharedSceneBuffer.write(b"", use_compression=True)
        assert buf_empty.compressed is False
        assert json.loads(buf_empty.descriptor_json())["meta"]["compressed"] is False

        buf_uncomp = dcc_mcp_core.PySharedSceneBuffer.write(compressible, use_compression=False)
        assert buf_uncomp.compressed is False
        assert json.loads(buf_uncomp.descriptor_json())["meta"]["compressed"] is False

    def test_uncompressed_precompressed_lz4_returned_verbatim(self) -> None:
        from dcc_mcp_core import _core

        precompressed = _core.lz4_compress(b"A" * 1024)
        buf = dcc_mcp_core.PySharedSceneBuffer.write(precompressed, use_compression=False)
        assert buf.compressed is False
        assert buf.read() == precompressed

    def test_corrupt_and_oversized_lz4_in_backing_buffer_raises(self) -> None:
        from dcc_mcp_core import _core

        payload = bytes(range(32)) * 32
        buf = dcc_mcp_core.PySharedSceneBuffer.write(payload, use_compression=True)
        assert buf.compressed is True

        dj = json.loads(buf.descriptor_json())
        backing = dcc_mcp_core.PySharedBuffer.open(dj["storage"]["name"], dj["storage"]["id"])

        backing.write(b"not-valid-lz4")
        with pytest.raises(RuntimeError):
            buf.read()

        bomb = _core.lz4_compress(b"\x00" * (buf.total_bytes + 4096))
        assert len(bomb) <= dj["storage"]["capacity"]
        backing.write(bomb)
        with pytest.raises(RuntimeError):
            buf.read()


class TestPySharedBufferAndPoolBatch9Consolidated:
    """Consolidated SHM buffer, pool, scene-buffer size/kind, and error-path checks."""

    @pytest.mark.parametrize("capacity", [64, 256, 1024, 4096])
    def test_buffer_create_open_overwrite_clear_and_descriptor(self, capacity: int) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=capacity)
        assert isinstance(buf, dcc_mcp_core.PySharedBuffer)
        assert buf.capacity() == capacity
        assert f"capacity={capacity}" in repr(buf)
        assert buf.data_len() == 0
        assert isinstance(buf.id, str) and len(buf.id) > 0
        assert isinstance(buf.name(), str) and len(buf.name()) > 0

        desc = json.loads(buf.descriptor_json())
        assert desc["capacity"] == capacity
        assert desc["id"] == buf.id
        assert "name" in desc

        buf2 = dcc_mcp_core.PySharedBuffer.open(name=buf.name(), id=buf.id)
        assert buf2.id == buf.id
        assert buf.id in repr(buf2)
        assert buf2.capacity() == capacity

        assert buf.write(b"v1") == 2
        assert buf.data_len() == 2
        assert buf2.read() == b"v1"
        buf.write(b"second")
        assert buf2.read() == b"second"
        assert buf.write(b"") == 0
        assert buf.data_len() == 0
        buf.write(bytes(range(min(capacity, 256))))
        buf.clear()
        assert buf.data_len() == 0
        assert buf.read() == b""

    def test_buffer_pool_lifecycle_exhaustion_and_isolation(self) -> None:
        pool = dcc_mcp_core.PyBufferPool(capacity=2, buffer_size=512)
        other = dcc_mcp_core.PyBufferPool(capacity=4, buffer_size=128)
        assert "capacity=2" in repr(pool) and "available=2" in repr(pool) and "buffer_size=512" in repr(pool)
        assert pool.capacity() == 2 and other.capacity() == 4
        assert pool.buffer_size() == 512 and other.buffer_size() == 128
        assert pool.available() == 2

        b1 = pool.acquire()
        assert isinstance(b1, dcc_mcp_core.PySharedBuffer)
        assert b1.id.startswith("p") and "-" in b1.id
        assert b1.capacity() == 512
        b1.write(b"pool data")
        assert b1.read() == b"pool data"

        b2 = pool.acquire()
        assert pool.available() == 0
        with pytest.raises(RuntimeError):
            pool.acquire()

        del b1, b2
        assert pool.available() == 2

    def test_scene_buffer_repr_none_source_and_large_uncompressed(self) -> None:
        small = dcc_mcp_core.PySharedSceneBuffer.write(b"small", dcc_mcp_core.PySceneDataKind.Geometry, None, False)
        assert "inline=true" in repr(small)
        assert small.is_inline is True and small.is_chunked is False
        assert small.read() == b"small"

        assert "Geometry" in repr(dcc_mcp_core.PySceneDataKind.Geometry)
        assert "AnimationCache" in repr(dcc_mcp_core.PySceneDataKind.AnimationCache)

        large = b"x" * (1024 * 1024)
        big_buf = dcc_mcp_core.PySharedSceneBuffer.write(
            large, dcc_mcp_core.PySceneDataKind.AnimationCache, "maya", False
        )
        assert big_buf.total_bytes == 1024 * 1024
        assert big_buf.read() == large

        buf_maya = dcc_mcp_core.PySharedSceneBuffer.write(b"same", dcc_mcp_core.PySceneDataKind.Geometry, "maya", False)
        buf_blender = dcc_mcp_core.PySharedSceneBuffer.write(
            b"same", dcc_mcp_core.PySceneDataKind.Geometry, "blender", False
        )
        assert buf_maya.id != buf_blender.id
        assert buf_maya.read() == buf_blender.read()


if hypothesis is not None and st is not None:

    @hypothesis.given(
        payload=st.binary(min_size=0, max_size=4096),
        use_compression=st.booleans(),
    )
    @hypothesis.settings(max_examples=30, deadline=None)
    def test_shared_scene_buffer_roundtrip_property(payload: bytes, use_compression: bool) -> None:
        buf = dcc_mcp_core.PySharedSceneBuffer.write(payload, use_compression=use_compression)
        assert buf.total_bytes == len(payload)
        assert buf.read() == payload

    @hypothesis.given(payload=st.binary(min_size=0, max_size=512))
    @hypothesis.settings(max_examples=25, deadline=None)
    def test_shared_buffer_open_clear_roundtrip_property(payload: bytes) -> None:
        buf = dcc_mcp_core.PySharedBuffer.create(capacity=512)
        reader = dcc_mcp_core.PySharedBuffer.open(name=buf.name(), id=buf.id)
        written = buf.write(payload)
        assert written == len(payload)
        assert buf.data_len() == len(payload)
        assert reader.read() == payload
        buf.clear()
        assert buf.data_len() == 0
        assert reader.read() == b""
else:

    @pytest.mark.skip(reason="hypothesis is not installed (Python 3.7 lane)")
    def test_shm_property_based_checks() -> None:
        """Placeholder visible in pytest output when hypothesis is unavailable."""
