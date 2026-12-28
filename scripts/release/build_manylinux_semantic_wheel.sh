#!/usr/bin/env bash
# Build the `dcc-mcp-core-semantic` companion wheel inside the pyo3/maturin
# docker image. Two build modes:
#
#   abi3  → single wheel for CPython 3.8-3.13 (features without `abi3-py38`
#           omitted; this script forces it back on so the abi3 ABI tag is
#           emitted regardless of the host interpreter).
#   py37  → cp37-cp37m wheel for embedded DCC hosts (Maya 2022, 3ds Max 2022)
#           that still ship Python 3.7. Built with `-i python3.7`.
#
# NOTE on manylinux tag: fastembed-rs pulls `ort` (ONNX Runtime), which
# requires glibc >= 2.27. That rules out manylinux2014 (CentOS 7, glibc 2.17)
# used by `pkg/dcc-mcp-server-bin/`; semantic wheels MUST target
# manylinux_2_28 (CentOS 8 / RHEL 8). The pyke.io CDN ships matching
# prebuilt ORT binaries for this baseline.
#
# The wheel build runs under an isolated CARGO_TARGET_DIR so it never
# collides with the host's `target/` directory (host build scripts may
# have been compiled against a newer glibc and would fail to execute
# inside the container).
set -euo pipefail

mode="${1:-abi3}"

case "$mode" in
  abi3)
    builder_image="ghcr.io/pyo3/maturin:v1.13.3"
    maturin_args=(--features python-bindings,ext-module,abi3-py38)
    ;;
  py37)
    # Use the self-maintained manylinux_2_28 + CPython 3.7.9 + pinned Rust 1.95.0 /
    # maturin 1.15.0 builder image for Python 3.7 cp37-cp37m wheels.
    builder_image="ghcr.io/vx-org/python-3.7-builder:3.7.9@sha256:b8325b83fc249488bc005c4934e45ff76b7b1a01f50070eae4e89d13974d2f35"
    maturin_args=(--features python-bindings,ext-module -i python3.7)
    ;;
  *)
    echo "::error::unknown mode '$mode' (expected abi3|py37)" >&2
    exit 1
    ;;
esac

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

maturin_args_str="${maturin_args[*]}"
# The `ghcr.io/pyo3/maturin` image declares `maturin` as its ENTRYPOINT, so
# any trailing argv is forwarded to `maturin` (running `... sh -c "..."`
# therefore fails with `unrecognized subcommand 'sh'`). Override the
# entrypoint to `/bin/sh` so both `ghcr.io/pyo3/maturin` (abi3) and
# `ghcr.io/vx-org/python-3.7-builder` (py37) execute `-c "..."` directly.
#
# `dcc-mcp-semantic`'s fastembed dep is pinned to **rustls**
# (`hf-hub-rustls-tls`, `ort-download-binaries-rustls-tls`) so the wheel
# build is OpenSSL-free.
docker run --rm \
  --entrypoint /bin/sh \
  -v "$PWD:/io" \
  -e CARGO_TARGET_DIR=/io/target-manylinux-semantic \
  -w /io/pkg/dcc-mcp-core-semantic \
  "$builder_image" \
  -c "maturin build --release --manylinux 2_28 --out wheels ${maturin_args_str}"

if command -v sudo >/dev/null 2>&1; then
  sudo chown -R "$(id -u):$(id -g)" pkg/dcc-mcp-core-semantic/wheels
fi
