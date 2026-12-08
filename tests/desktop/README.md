# Desktop read-only consumer validation

This directory contains the downstream validation for the shared
`MarketplaceDetailView` DTO. It does **not** vendor or copy the Desktop
repository. It records a minimal candidate consumer and a headless test that
drives the real Desktop marketplace view.

## Files

- `apply-candidate.mjs` with the `candidate/` fragments — minimal candidate
  consumer against the pinned Desktop source. The `detail` field is declared at
  the `MarketplaceSkillHit` level, matching the Core JSON shape, and
  `SkillMarketplaceView` renders candidate-scoped release notes in a dedicated
  element plus the immutable commit. Legacy entries keep their original
  behavior because both fields are optional.
- `marketplace-detail-read-path.test.mjs` — Node headless test. It renders the
  real `SkillMarketplaceView` with `react-test-renderer`, mocks only the Tauri
  `invoke` boundary, and feeds the view a `search_marketplace_skills` response
  in the Core CLI JSON shape built from `tests/fixtures/marketplace-detail-cli-json.json`.
  It keeps the ordinary catalog description independent from notes, mounts one
  view, and uses the existing refresh control to swap the same version from pin
  A to pin B. It then asserts the old notes disappear and the candidate commit
  is B.

## Running

The harness expects a Desktop checkout at the pinned commit plus `react`,
`react-test-renderer`, `typescript` and `esbuild` installed in that checkout.
Only the fragments, test and shared fixture come from this repository; no
external code is copied here.

```sh
DCC_MCP_DESKTOP_DIR=<Desktop checkout> node tests/desktop/apply-candidate.mjs
(cd <Desktop checkout> && node node_modules/typescript/bin/tsc --noEmit --pretty false)
DCC_MCP_DESKTOP_DIR=<Desktop checkout> \
DCC_MCP_SHARED_FIXTURE=<path to tests/fixtures/marketplace-detail-cli-json.json> \
  node --test tests/desktop/marketplace-detail-read-path.test.mjs
```

The candidate consumer is written against Desktop commit
`a3c805ac4a601290f7b4b139649f580af0e069ef`. The test covers the real Desktop
read path from the Tauri command through `SkillMarketplaceView` to the rendered
panel, including the in-view refresh action. It does not launch the Desktop
application or any GUI.
