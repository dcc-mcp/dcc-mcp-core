"""Tests for dcc-mcp-capture Python bindings.

Covers Capturer (mock backend) and CaptureFrame attributes.
All tests use the mock backend and require no GPU, display, or DCC.
"""

# Import future modules
from __future__ import annotations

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

# ── Capturer construction ─────────────────────────────────────────────────────


class TestCapturerConstruction:
    def test_new_mock_returns_instance(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock()
        assert capturer is not None

    def test_new_mock_custom_resolution(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=640, height=480)
        assert capturer is not None

    def test_new_auto_returns_instance(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_auto()
        assert capturer is not None

    def test_backend_name_mock_contains_mock(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock()
        name = capturer.backend_name()
        assert "Mock" in name or "mock" in name

    def test_backend_name_nonempty(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_auto()
        assert len(capturer.backend_name()) > 0

    def test_repr_contains_capturer(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock()
        r = repr(capturer)
        assert "Capturer" in r


# ── Capture PNG ───────────────────────────────────────────────────────────────


class TestCapturePng:
    def test_capture_png_default(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=320, height=240)
        frame = capturer.capture()
        assert frame is not None

    def test_capture_png_format(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=100, height=100)
        frame = capturer.capture(format="png")
        assert frame.format == "png"

    def test_capture_png_mime_type(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=50, height=50)
        frame = capturer.capture(format="png")
        assert frame.mime_type == "image/png"

    def test_capture_png_starts_with_magic_bytes(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=64, height=64)
        frame = capturer.capture(format="png")
        assert frame.data[:4] == b"\x89PNG"

    def test_capture_png_dimensions_match(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=200, height=150)
        frame = capturer.capture(format="png")
        assert frame.width == 200
        assert frame.height == 150

    def test_capture_png_byte_len_positive(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=32, height=32)
        frame = capturer.capture(format="png")
        assert frame.byte_len() > 0

    def test_capture_png_data_length_matches_byte_len(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=32, height=32)
        frame = capturer.capture(format="png")
        assert len(frame.data) == frame.byte_len()


# ── Capture JPEG ──────────────────────────────────────────────────────────────


class TestCaptureJpeg:
    def test_capture_jpeg_format(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=100, height=100)
        frame = capturer.capture(format="jpeg")
        assert frame.format == "jpeg"

    def test_capture_jpeg_mime_type(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=64, height=64)
        frame = capturer.capture(format="jpeg")
        assert frame.mime_type == "image/jpeg"

    def test_capture_jpeg_starts_with_ff_d8(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=64, height=64)
        frame = capturer.capture(format="jpeg")
        assert frame.data[:2] == b"\xff\xd8"

    def test_capture_jpeg_custom_quality(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=64, height=64)
        frame = capturer.capture(format="jpeg", jpeg_quality=50)
        assert frame.format == "jpeg"
        assert frame.byte_len() > 0

    def test_capture_jpg_alias(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=32, height=32)
        frame = capturer.capture(format="jpg")
        assert frame.format == "jpeg"


# ── Capture raw_bgra ──────────────────────────────────────────────────────────


class TestCaptureRawBgra:
    def test_capture_raw_format(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=16, height=16)
        frame = capturer.capture(format="raw_bgra")
        assert frame.format == "raw_bgra"

    def test_capture_raw_byte_len_equals_width_x_height_x_4(self) -> None:
        w, h = 16, 16
        capturer = dcc_mcp_core.Capturer.new_mock(width=w, height=h)
        frame = capturer.capture(format="raw_bgra")
        assert frame.byte_len() == w * h * 4

    def test_capture_raw_alias(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=8, height=8)
        frame = capturer.capture(format="raw")
        assert frame.format == "raw_bgra"


# ── Scale ─────────────────────────────────────────────────────────────────────


class TestCaptureScale:
    def test_scale_half_reduces_dimensions(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=200, height=100)
        frame = capturer.capture(format="raw_bgra", scale=0.5)
        assert frame.width == 100
        assert frame.height == 50

    def test_scale_native_preserves_dimensions(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=100, height=80)
        frame = capturer.capture(format="raw_bgra", scale=1.0)
        assert frame.width == 100
        assert frame.height == 80


# ── CaptureFrame attributes ───────────────────────────────────────────────────


class TestCaptureFrameAttributes:
    def _frame(self) -> dcc_mcp_core.CaptureFrame:
        capturer = dcc_mcp_core.Capturer.new_mock(width=32, height=32)
        return capturer.capture()

    def test_timestamp_ms_positive(self) -> None:
        frame = self._frame()
        assert frame.timestamp_ms > 0

    def test_dpi_scale_positive(self) -> None:
        frame = self._frame()
        assert frame.dpi_scale > 0.0

    def test_repr_contains_dimensions(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=10, height=10)
        frame = capturer.capture()
        r = repr(frame)
        assert "10" in r


# ── Capturer stats ────────────────────────────────────────────────────────────


class TestCapturerStats:
    def test_stats_initial_zeros(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock()
        count, total_bytes, errors = capturer.stats()
        assert count == 0
        assert total_bytes == 0
        assert errors == 0

    def test_stats_accumulate_after_captures(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=32, height=32)
        for _ in range(5):
            capturer.capture(format="png")
        count, total_bytes, errors = capturer.stats()
        assert count == 5
        assert total_bytes > 0
        assert errors == 0

    def test_stats_no_errors_with_mock(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=16, height=16)
        capturer.capture()
        _, _, errors = capturer.stats()
        assert errors == 0

    def test_multiple_formats_accumulate_in_stats(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=32, height=32)
        capturer.capture(format="png")
        capturer.capture(format="jpeg")
        capturer.capture(format="raw_bgra")
        count, _, _ = capturer.stats()
        assert count == 3


# ── CaptureResult wrapper ─────────────────────────────────────────────────────


class TestCaptureResult:
    """CaptureResult is the inner result type; exercise via capture()."""

    def test_capture_returns_frame_not_none(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=64, height=64)
        frame = capturer.capture()
        assert frame is not None


# ── TestCapturerEdgeCases ─────────────────────────────────────────────────────


class TestCapturerEdgeCases:
    """Edge cases: minimal resolution, scale factor, multi-capture, invalid format."""

    def test_new_mock_minimal_resolution(self) -> None:
        """Capturer.new_mock(1, 1) should work without errors."""
        capturer = dcc_mcp_core.Capturer.new_mock(width=1, height=1)
        frame = capturer.capture(format="raw_bgra")
        assert frame.width == 1
        assert frame.height == 1
        assert frame.byte_len() == 4  # 1 * 1 * 4 bytes for BGRA

    def test_scale_quarter_reduces_to_quarter_dimensions(self) -> None:
        """scale=0.25 reduces width/height to 1/4 of the original."""
        capturer = dcc_mcp_core.Capturer.new_mock(width=400, height=200)
        frame = capturer.capture(format="raw_bgra", scale=0.25)
        assert frame.width == 100
        assert frame.height == 50

    def test_multiple_captures_accumulate_stats(self) -> None:
        """Successive capture() calls accumulate the stats counter."""
        capturer = dcc_mcp_core.Capturer.new_mock(width=32, height=32)
        for _ in range(5):
            capturer.capture(format="raw_bgra")
        count, total_bytes, errors = capturer.stats()
        assert count == 5
        assert errors == 0
        assert total_bytes > 0

    def test_capture_invalid_format_falls_back_to_png(self) -> None:
        """Requesting an unsupported format silently falls back to PNG.

        The mock backend does not validate the format string; unknown values
        are treated as PNG (the default).
        """
        capturer = dcc_mcp_core.Capturer.new_mock(width=64, height=64)
        frame = capturer.capture(format="bmp")
        # Falls back to PNG
        assert frame.format == "png"
        assert frame.byte_len() > 0

    def test_frame_data_bytes_type(self) -> None:
        """CaptureFrame.data is always of type bytes."""
        capturer = dcc_mcp_core.Capturer.new_mock(width=64, height=64)
        frame = capturer.capture(format="png")
        assert isinstance(frame.data, bytes)

    def test_different_resolutions_scale_correctly(self) -> None:
        """Raw BGRA bytes for 8x4 capture = 8 * 4 * 4 = 128 bytes."""
        capturer = dcc_mcp_core.Capturer.new_mock(width=8, height=4)
        frame = capturer.capture(format="raw_bgra")
        assert frame.byte_len() == 8 * 4 * 4

    def test_repr_format(self) -> None:
        """Capturer repr should contain some identifier."""
        capturer = dcc_mcp_core.Capturer.new_mock()
        r = repr(capturer)
        assert len(r) > 0


# ── CaptureTarget / CaptureBackendKind variants ───────────────────────────────


class TestCaptureTargetVariants:
    """All CaptureTarget factory constructors must be exhaustively callable."""

    def test_primary_display(self) -> None:
        t = dcc_mcp_core.CaptureTarget.primary_display()
        assert "primary_display" in repr(t)

    def test_monitor_index(self) -> None:
        t = dcc_mcp_core.CaptureTarget.monitor_index(1)
        assert "monitor_index(1)" in repr(t)

    def test_process_id(self) -> None:
        t = dcc_mcp_core.CaptureTarget.process_id(1234)
        assert "1234" in repr(t)

    def test_window_title(self) -> None:
        t = dcc_mcp_core.CaptureTarget.window_title("Adobe Photoshop")
        assert "Photoshop" in repr(t)

    def test_window_handle(self) -> None:
        t = dcc_mcp_core.CaptureTarget.window_handle(0xDEADBEEF)
        r = repr(t)
        assert "deadbeef" in r.lower() or "window_handle" in r


class TestCaptureBackendKindVariants:
    """Every backend kind must be accessible as a class attribute."""

    @pytest.mark.parametrize(
        "attr",
        [
            "DxgiDesktopDuplication",
            "WindowsGraphicsCapture",
            "ScreenCaptureKit",
            "X11Xshm",
            "PipeWire",
            "Mock",
        ],
    )
    def test_variant_accessible(self, attr: str) -> None:
        kind = getattr(dcc_mcp_core.CaptureBackendKind, attr)
        assert kind is not None
        assert isinstance(kind.name, str)
        assert attr in repr(kind) or kind.name != ""

    def test_equality(self) -> None:
        a = dcc_mcp_core.CaptureBackendKind.WindowsGraphicsCapture
        b = dcc_mcp_core.CaptureBackendKind.WindowsGraphicsCapture
        assert a == b

    def test_inequality(self) -> None:
        assert dcc_mcp_core.CaptureBackendKind.Mock != dcc_mcp_core.CaptureBackendKind.WindowsGraphicsCapture


# ── Consolidated Capturer stats & isolation ───────────────────────────────────


class TestCapturerStatsConsolidated:
    """Stats tuple contract, monotonicity, and per-instance isolation."""

    def test_stats_tuple_and_byte_monotonicity(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=64, height=48)
        initial = capturer.stats()
        assert len(initial) == 3
        assert initial == (0, 0, 0)

        f1 = capturer.capture()
        c1, b1, e1 = capturer.stats()
        f2 = capturer.capture()
        c2, b2, e2 = capturer.stats()

        assert f1 is not None and f2 is not None
        assert (c1, e1) == (1, 0)
        assert (c2, e2) == (2, 0)
        assert b1 > 0
        assert b2 >= b1

    def test_stats_per_instance_independent(self) -> None:
        c1 = dcc_mcp_core.Capturer.new_mock(width=16, height=16)
        c2 = dcc_mcp_core.Capturer.new_mock(width=16, height=16)
        for _ in range(3):
            c1.capture()
        assert c1.stats()[0] == 3
        assert c2.stats() == (0, 0, 0)


class TestCapturerBatch7Consolidated:
    """Parametrized three-path coverage for mock Capturer and CaptureFrame."""

    @pytest.mark.parametrize(
        ("fmt", "mime_type"),
        [("png", "image/png"), ("jpeg", "image/jpeg"), ("raw_bgra", "application/octet-stream")],
    )
    def test_capture_formats_and_mime_types(self, fmt: str, mime_type: str) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=64, height=48)
        assert capturer.backend_name() == "Mock"
        frame = capturer.capture(format=fmt)
        assert isinstance(frame, dcc_mcp_core.CaptureFrame)
        assert frame.format == fmt
        assert frame.mime_type == mime_type
        assert isinstance(frame.data, bytes) and len(frame.data) > 0
        assert frame.byte_len() == len(frame.data)
        assert frame.timestamp_ms > 0
        assert frame.dpi_scale >= 1.0
        assert str(frame.width) in repr(frame) and "CaptureFrame" in repr(frame)

    @pytest.mark.parametrize("scale", [0.5, 1.0])
    def test_capture_scale_contract(self, scale: float) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=80, height=40)
        full = capturer.capture()
        scaled = capturer.capture(scale=scale)
        assert scaled.width == int(full.width * scale)
        assert scaled.height == int(full.height * scale)

    def test_multiple_captures_and_extra_params(self) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=32, height=32)
        png = capturer.capture(format="png", timeout_ms=1000)
        jpeg = capturer.capture(format="jpeg", jpeg_quality=90)
        assert png.format == "png"
        assert jpeg.format == "jpeg"
        stats = capturer.stats()
        assert isinstance(stats, tuple) and len(stats) == 3
        assert stats[0] == 2 and stats[2] == 0

    @pytest.mark.parametrize("scale", [0.0, -1.0])
    def test_capture_non_positive_scale_clamps_dimensions(self, scale: float) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=16, height=16)
        frame = capturer.capture(scale=scale)
        assert (frame.width, frame.height) == (1, 1)
        assert capturer.stats() == (1, len(frame.data), 0)


class TestCapturerBatch9Consolidated:
    """Default mock resolution, PNG magic header, and auto backend metadata."""

    def test_default_mock_frame_and_png_signature(self) -> None:
        cap = dcc_mcp_core.Capturer.new_mock()
        assert cap.stats() == (0, 0, 0)
        frame = cap.capture()
        assert (frame.width, frame.height) == (1920, 1080)
        assert frame.data[:4] == b"\x89PNG"
        assert cap.stats() == (1, frame.byte_len(), 0)

    def test_new_auto_repr_and_backend_name(self) -> None:
        cap = dcc_mcp_core.Capturer.new_auto()
        assert isinstance(cap, dcc_mcp_core.Capturer)
        assert "Capturer(" in repr(cap)
        name = cap.backend_name()
        assert isinstance(name, str) and len(name) > 0


if hypothesis is not None and st is not None:

    @hypothesis.given(
        width=st.integers(min_value=1, max_value=128),
        height=st.integers(min_value=1, max_value=128),
    )
    @hypothesis.settings(max_examples=20, deadline=None)
    def test_capturer_mock_raw_bgra_size_property(width: int, height: int) -> None:
        capturer = dcc_mcp_core.Capturer.new_mock(width=width, height=height)
        frame = capturer.capture(format="raw_bgra")
        assert frame.width == width
        assert frame.height == height
        assert frame.byte_len() == width * height * 4
        count, total_bytes, errors = capturer.stats()
        assert count == 1
        assert total_bytes == frame.byte_len()
        assert errors == 0
else:

    @pytest.mark.skip(reason="hypothesis is not installed (Python 3.7 lane)")
    def test_capturer_property_based_checks() -> None:
        """Placeholder visible in pytest output when hypothesis is unavailable."""
