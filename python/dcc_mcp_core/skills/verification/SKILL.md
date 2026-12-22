---
name: verification
description: >-
  Cross-DCC verification toolset - deterministic capture review views, in-band
  image statistics, strict spec and scene-vs-spec gating, deterministic review
  gates with advisory visual check questions, and reference-vs-render comparison
  sheets. Pure Python, read-only, DCC-agnostic. Use to close the quality loop
  without shipping pixels to a model: flag white/near-black/gamma-broken frames
  from stats alone, block shallow specs before scene mutation, and catch
  missing-UV/missing-part exports before export.
  Not for scoring or aesthetic review - this toolset packages evidence and
  computes no scores.
license: MIT
compatibility: Uses ffmpeg/ffprobe on PATH (or via vx) only for non-PPM image decode and comparison-sheet compositing.
metadata:
  dcc-mcp:
    dcc: python
    recall-context:
      app_type: python
      domain: verification
      workflow_stage: verification
      task_category: verify
    version: "0.1.0"
    layer: infrastructure
    search-hint: "verification, capture, image stats, luma, histogram, comparison sheet, scene spec, strict spec gate, review views, visual check questions, uv coverage, blank frame"
    tags: "verification, capture, image-stats, comparison-sheet, scene-spec, strict-spec-gate, review-gate, uv, dcc-agnostic"
    tools: tools.yaml
---

# Verification

A cross-DCC, read-only verification toolset (`affinity: any`) that closes the
capture-and-look quality loop with deterministic, machine-checkable signals.
Inspired by img2threejs's "deterministic-first, model-last" review design, it
computes evidence in-band — statistics, hashes, and verdicts — and never ships
pixels to a model unless a caller explicitly asks for `image`/`both` payloads.

The six tools map to the deterministic capture and gating contract:

- `capture_review_views` — emits a front / side / top / three-quarter
  viewport plan. When capture metadata is supplied, it checks the requested
  views, resolution, target, and supplied hidden, blocked, or blank flags.
  It does not capture or inspect image pixels. With no captures it returns
  only the plan; otherwise inspect `context.passed` and `context.failures`.
  The result envelope can have `success=true` even when `context.passed=false`.
- `image_stats` — mean luma, stddev, histogram, uniformity, and bad-frame flags
  (white playblast, near-black render, missing display transform).
- `validate_scene_vs_spec` — hierarchy names, material bindings, per-mesh UV
  coverage, part existence, non-manifold, and Euler checks, before export. It
  accepts a strict `model-spec@2` document and returns `pass`, `fail`, or
  `unknown`.
- `validate_spec_strict` — quality gate for a written spec before scene
  mutation: named parts, positive numeric proportions, and material bindings
  for every part. Callers invoke it before modeling; it does not intercept
  tool dispatch.
- `review_capture` — deterministic hard/soft gates first. Blank, white,
  near-black, uniform frames and failed or unknown scene-vs-spec verdicts
  hard-reject with zero questions. Soft near-threshold signals generate binary
  yes/no check questions anchored to the spec and fixed camera views. The
  questions are advisory only: this tool makes no model or network call, and
  rig/constraint/simulation/animation correctness still requires programmatic
  state export and assertions, not screenshots.
- `make_comparison_sheet` — reference + renders side-by-side into one image;
  packages evidence and computes no scores.

Pixel-level metrics (pHash / dHash / aHash, silhouette IoU, SSIM, CIEDE2000,
Sobel edge maps) live in `dcc_mcp_core.verification` as deterministic library
functions, not skill tools, so callers gate on them directly.

Adapters may provide a `dcc-mcp/model-state@1` payload to validate the geometry
evidence before any check runs. Partial exports and explicitly unavailable
checks produce `unknown`, so missing evidence is not treated as a pass.

## Safety Contract

Every tool is read-only and side-effect free except `make_comparison_sheet`,
which writes exactly one output image at the requested path. Tools never mutate
the input captures and never launch a DCC. PPM/PGM inputs decode through the
standard library; other formats (PNG/JPEG/EXR) decode through `ffmpeg` on
`PATH` (or `vx ffmpeg`) and fail loudly when the decoder is unavailable.
