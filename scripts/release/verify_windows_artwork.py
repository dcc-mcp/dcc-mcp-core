"""Read back all branded Windows icon frames from an EXE, ZIP or wheel (no signing or execution).

Each argument is a release file, optionally followed by !member selectors.
For example: server.whl!*.data/scripts/dcc-mcp-server.exe. Shell-quote selectors.
The exact ICO digest is pinned independently of the file packaged by Cargo.
"""

from __future__ import annotations

import argparse
import ctypes
from ctypes import wintypes
from fnmatch import fnmatchcase
from hashlib import sha256
from pathlib import Path
import shutil
import struct
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

ICON = Path(__file__).resolve().parents[2] / "crates/dcc-mcp-server/assets/server.ico"
# dcc-mcp/artwork@86cf44ff5d8b1232fc8c1ac8e6544beb2994dac4: exports/server/app.ico
EXPECTED_SHA256 = "3427cc70aa9d708da8b04273bbfe3b323e19cd970ce2adb65c94b44fc9ee0a32"


def _read_resource(api, module: int, kind: int, resource_id: int) -> bytes:
    info = api.FindResourceW(module, resource_id, kind)
    if not info:
        raise ctypes.WinError(ctypes.get_last_error())
    size = api.SizeofResource(module, info)
    handle = api.LoadResource(module, info)
    address = api.LockResource(handle) if handle else None
    if not size or not address:
        raise ValueError(f"Missing resource data for {kind}/{resource_id}")
    return ctypes.string_at(address, size)


def verify_exe(path: Path, ico: bytes) -> None:
    """Load as data, not executable code. Compare RT_GROUP_ICON and its RT_ICON payloads."""
    api = ctypes.WinDLL("kernel32", use_last_error=True)
    ptr = ctypes.c_void_p
    for name, argtypes, result in (
        ("LoadLibraryExW", [wintypes.LPCWSTR, ptr, wintypes.DWORD], ptr),
        ("FreeLibrary", [ptr], wintypes.BOOL),
        ("FindResourceW", [ptr, ptr, ptr], ptr),
        ("SizeofResource", [ptr, ptr], wintypes.DWORD),
        ("LoadResource", [ptr, ptr], ptr),
        ("LockResource", [ptr], ptr),
    ):
        fn = getattr(api, name)
        fn.argtypes, fn.restype = argtypes, result
    # LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE
    module = api.LoadLibraryExW(str(path.resolve(strict=True)), None, 0x22)
    if not module:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        group = _read_resource(api, module, 14, 1)  # winresource::set_icon uses group ID 1.
        count = struct.unpack_from("<H", ico, 4)[0]
        if group[:6] != ico[:6] or len(group) != 6 + 14 * count:
            raise ValueError("Embedded icon group does not match the pinned ICO")
        for i in range(count):
            src, dst = 6 + i * 16, 6 + i * 14
            length, offset = struct.unpack_from("<II", ico, src + 8)
            pe_length, pe_id = struct.unpack_from("<IH", group, dst + 8)
            if (
                group[dst : dst + 2] != ico[src : src + 2]
                or pe_length != length
                or _read_resource(api, module, 3, pe_id) != ico[offset : offset + length]
            ):
                raise ValueError(f"Embedded icon frame {i + 1} differs from {ICON.name}")
    finally:
        api.FreeLibrary(module)


def verify_artifact(spec: str, ico: bytes) -> None:
    """Stream each selected member to a controlled temporary path; never extract by its name."""
    filename, *selectors = spec.split("!")
    path = Path(filename)
    with TemporaryDirectory(prefix="dcc-artwork-") as tmp:
        for i, selector in enumerate(selectors):
            with ZipFile(path) as archive:
                matches = [m for m in archive.infolist() if not m.is_dir() and fnmatchcase(m.filename, selector)]
                if len(matches) != 1:
                    raise ValueError(f"Expected one member matching {selector!r}, got {len(matches)}")
                path = Path(tmp) / f"payload-{i}"
                with archive.open(matches[0]) as source, path.open("wb") as target:
                    shutil.copyfileobj(source, target)
        verify_exe(path, ico)
    print(f"Verified {ICON.name} in {spec}")


def main() -> None:
    """Verify the immutable artwork pin and each selected final payload."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("artifact", nargs="+")
    args = parser.parse_args()
    ico = ICON.read_bytes()
    if sha256(ico).hexdigest() != EXPECTED_SHA256:
        raise ValueError(f"{ICON} does not match the published artwork digest")
    for spec in args.artifact:
        try:
            verify_artifact(spec, ico)
        except (OSError, ValueError) as error:
            sys.exit(f"{spec}: {error}")


if __name__ == "__main__":
    main()
