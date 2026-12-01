# Adapter release automation

Status: **scheduled, review-only catalog maintenance**. The scheduled workflow
opens or refreshes one pull request when an allowlisted adapter has a newer
verified release. It never merges, signs, publishes or installs that release.
The existing install-catalog publisher remains the signer, and the CLI remains
the owner of feed verification and offline fallback.

## Existing ownership and the missing link

Adapter repositories already own package version, wheel metadata, Python and Core
dependencies, entrypoints, and release-specific installation instructions. PyPI
serves their versioned release metadata and content-addressed wheel URLs. Some
adapters also package host compatibility matrices. These are useful existing
release manifests; a second per-repository hand-maintained hash file would add
maintenance.

Core's [verified installation catalog](verified-install-catalog.md) remains the
only official aggregate writer and signer. Its preparation stage already checks
PyPI identity, yanking, artifact digest/size, wheel metadata, archive safety and
release-commit instructions. The CLI already verifies the fixed feed's Sigstore
identity, expiry and rollback history, atomically preserves the verified envelope,
and keeps the selected artifact fixed through planning and execution.

The missing link was **discovery and promotion**, not a second installer. The new
[release index](../../compatibility/adapter-release-index.json) covers every
installable `pip` entry in the approved catalog and stores only stable bindings
between that entry, its official repository and its PyPI project. No version,
asset URL or hash is copied into this index when an adapter publishes a new
release. Discovery-only connectors without an installable package are excluded.

## Run the candidate compiler

From a Core checkout, with Python and PyYAML available:

```sh
python scripts/ci/prepare_release_candidates.py --output candidates.json
```

JSON catalog input requires no third-party Python modules; the existing YAML
loader uses PyYAML. The compiler uses the publisher's bounded HTTP transport,
official-host redirect restrictions and GitHub credential scoping. It never
imports an adapter or starts a host, daemon, gateway or installer. Output paths
are explicit and atomically replaced after successful validation. It does not
write any runtime cache or edit its catalog/index inputs.

The report follows
[`adapter-release-candidate-v2.schema.json`](../../contracts/adapter-release-candidate-v2.schema.json).
Its `authority` is always `candidate_only`. Each candidate records:

- Observation time, approved catalog/index digests and per-entry baseline digest
- Whether the version was explicitly selected or merely observed as latest
- Exact wheel version, URL, SHA-256, byte count and `py3-none-any` package tag
- Release tag resolved to a full source commit and commit-pinned instructions
- Released wheel `Requires-Python`, all `Requires-Dist`, entrypoints and any
  indexed compatibility JSON, bound to the verified archive bytes
- Existing Core-bound policy evaluation, promotion blockers and a field diff
- A PyPI provenance reference, plus the repository-bound verifier outcome used
  by the automatic promotion path

The provenance URL alone is only a reference. The automatic workflow invokes
the pinned `pypi-attestations` verifier and records `verified` only after the
wheel's PEP 740 publisher identity matches the adapter repository. The existing
Core signer remains the official CLI trust authority.

## Automatic catalog refresh

[`.github/workflows/update-adapter-catalog.yml`](../../.github/workflows/update-adapter-catalog.yml)
runs daily and can be dispatched manually. For each installable source with
`"automatic": true`, it uses at most six concurrent discovery workers and a
20-minute elapsed-wall deadline. Work which has not completed at the deadline is
recorded in `blocked_sources` rather than extending the run without a bound. It:

1. Reads GitHub's latest published, non-draft, non-prerelease release and requires
   a stable `vMAJOR.MINOR.PATCH` tag resolving to one full commit.
2. Requires the identical version on PyPI with exactly one unyanked universal
   wheel, a matching SHA-256 and byte count, and a digest of the exact PyPI JSON
   response used for the decision.
3. Inspects the downloaded wheel without importing it. The receipt records the
   wheel metadata digest, Python requirement, entrypoint, single bounded Core
   requirement and optional packaged compatibility document.
4. Runs `pypi-attestations verify pypi` with the adapter repository as the
   expected publisher, so a valid attestation from another repository does not
   count.
5. Pins `install.md` from the resolved release commit. When that canonical file
   is absent, the existing reviewed catalog path is pinned instead, including a
   reviewed fallback such as `README.md`. Reviewers inspect `instructions_url`
   in the receipt rather than assuming every repository uses `install.md`.
6. Replaces only the selected catalog entry fields, sets a newly changed matrix
   row's `Last Verified` cell to `—`, and regenerates the coverage map.
7. Runs the existing `prepare_install_catalog.py` publisher preflight against the
   complete updated catalog before a pull request is created. A rejected
   preflight writes `publisher_preflight: failed` and its reason into the
   candidate receipt, leaves promotion outputs unchanged, and closes any stale
   automatic catalog PR after that receipt validates.

The workflow uses the repository automation token so its pull request runs
normal pull-request CI. Commit author and committer are both
`loonghao <hal.long@outlook.com>`. There is no auto-merge. After human review and
merge to `main`, the existing `publish-install-catalog.yml` independently
revalidates, attests and atomically publishes the signed `install-catalog`
branch. A source-level network or release error is recorded in
`blocked_sources` and leaves that adapter's reviewed pin unchanged while fully
verified sources remain eligible. A discovery deadline blocks only unfinished
sources, so a completed verified source can still produce catalog output. If no
eligible source remains, the receipt records `publisher_preflight: not_run` and
no promotion output is written. Inconsistent candidate evidence or a rejected
publisher preflight records `publisher_preflight: failed`, writes no promotion
output, and closes an existing automatic catalog PR when its prior output is no
longer publishable.

This automatic path has one explicit artifact scope: a PyPI release with exactly
one `py3-none-any` wheel. It does not install or import adapter code. A release
which publishes only platform-specific or CPython-ABI wheels is reported as a
blocked source and cannot alter the catalog through this path. Catalog entries
without an installable artifact, entries using another install type, and pip
entries missing from the reviewed source index are listed in
`automation_exclusions` with their reason. Those artifact classes retain their
separate manual or future owner-specific promotion policy instead of being
forced through the universal-wheel verifier.

| Exclusion reason | Meaning |
| --- | --- |
| `no_installable_artifact` | The catalog entry intentionally has no install mapping. |
| `non_pypi_install_type` | The entry uses a non-PyPI artifact or installer policy. |
| `release_source_binding_missing` | A pip entry has no reviewed repository/PyPI source binding. |
| `automatic_pin_disabled` | The binding exists but automatic promotion is not enabled. |

A pip source which publishes only source archives, platform-specific wheels, or
Python-ABI-specific wheels is recorded in `blocked_sources` with a reason that
states the universal-wheel requirement. Its reviewed pin remains unchanged.

The fixed signed feed remains the only official aggregate consumed by the CLI.
`dcc-mcp.github.io` may mirror those exact verified bytes in the future, but the
existing GitHub raw source identity, signature, expiry and rollback verification
and the bundled offline catalog remain in place.

Universal wheel tags describe the adapter package, not the external host or
optional native libraries. `host_status` and `native_extras_status` remain
`not_checked`. A FreeCAD compatibility matrix is a released declaration, not a
probe of an installed FreeCAD. OpenUSD's `usd-core` extra still needs compatible
native wheels before native USD capabilities can be claimed.

## Explicit selection and review

To investigate a particular release, avoid a floating latest selection:

```sh
python scripts/ci/prepare_release_candidates.py \
  --select dcc-mcp-openusd==0.11.0 \
  --select dcc-mcp-freecad==0.9.1 \
  --output candidates.json
```

For **unblocked** explicit selections only, `--catalog-output selected.json`
exports the existing `{ "version": "1", "entries": [...] }` catalog shape. The
export contains only indexed entries, not a replacement for the full ecosystem
catalog. This operator-supplied unsigned file is not the signed official feed.
Existing CLI `--catalog` commands must label it as explicit provenance. Never
install merely because the file exists or a report says `review_required`.

The export gate refuses observed-latest selections, downgrades, prohibited
installation policy, policy reasons needing review, missing/ambiguous/conditional
Core requirements, or bounds rejected by the existing one-minor-line policy.
Core dependency identity follows PyPA name normalization, so equivalent spelling
variants cannot hide duplicate declarations or direct-reference requirements.
For automatic promotion, Core requirement clauses must use complete three-component
versions; abbreviated compatible-release specifiers, wildcards, prereleases,
direct URLs and malformed requirement syntax are blocked rather than interpreted
by a permissive policy parser. It does not invent tighter compatibility bounds.
Old catalog entries carrying
only `min_core_version` continue through the existing publisher unchanged;
this opt-in gate does not retroactively invalidate that legacy path.

On October 13, 2026, the published OpenUSD 0.11.0 and FreeCAD 0.9.1 wheels both
used a `<1.0.0` Core ceiling. That is wider than the current Core compatibility
contract. The gate therefore discovers their exact release evidence but blocks
catalog export. Adapter owners must publish accurate tested bounds before these
candidates can be promoted through this gate. Green upstream CI does not remove
that contract mismatch. The [recorded public observation](../../tests/fixtures/release-index/public-observation-2026-10-13.json)
contains the actual hashes, source commits and declared compatibility evidence;
it is a historical regression fixture, not a live status or offline trust cache.

After review, the selected values can be proposed in the curated catalog. The
existing `prepare_install_catalog.py` revalidates all release evidence before the
existing protected workflow signs and publishes the aggregate. Review the final
source commit and artifact digest against the candidate receipt: a GitHub tag can
move, and a rerun is a new observation, not permission to substitute bytes.

An explicit selection fails the invocation on a network, identity, hash or
archive check. The scheduled automatic path records that source in
`blocked_sources` and retains its previous pin. Neither path turns an unavailable
upstream into "latest". Previous candidate reports are historical observations;
they are not verified offline installation receipts and must not be used to
bypass expiry or revocation checks.

## Follow-on consumer/cache contract

The following is **design scope**, not implemented runtime behavior:

1. Keep [the existing catalog module](https://github.com/dcc-mcp/dcc-mcp-cli/blob/main/crates/dcc-mcp-cli/src/application/install/catalog.rs) as the single CLI owner of fixed-feed retrieval,
   verification, atomic persistence and rollback checks. The release index is a
   publisher-side input; clients should fetch one aggregated signed snapshot,
   not fan out to every adapter repository on every invocation.
2. Add an internal cache-observation record bound to the envelope digest and
   fixed source identity. Record ETag, last successful check, last attempt and
   next retry separately from the signed payload's issue/expiry times.
3. Use conditional GET against the existing transport. A `304` can establish a
   current online check only when the exact retained envelope is reverified and
   unexpired. An ETag by itself is never authenticity or rollback evidence.
4. TTL/backoff governs opportunistic background discovery. TTL cache hits and
   offline reads remain `latest_checked: false`; failed/disabled checks are
   unknown. Explicit online installation retains its fresh-verification gate.
   Failures back off; concurrent refreshes and notices deduplicate. Active jobs
   are never interrupted or upgraded by discovery.
5. Preserve atomic replacement, authenticated rollback history and fail-closed
   integrity errors. Recheck state under the existing cache lock before commit.
   A future `304` test must cover cache replacement by another process, missing
   cache bytes, expiry, source mismatch and digest mismatch.
6. Version public response schemas before exposing checked-at/age/backoff fields.
   Existing discovery-v1 and install-SOP-v2 provenance definitions are closed
   schemas and must not gain undeclared fields. Old CLIs continue consuming the
   existing signed schema-v1 aggregate, independent of how it was prepared.
7. Reuse the catalog model and attestation engine already shared with Marketplace.
   Keep adapter software/platform/install semantics distinct from Skill package
   dependency/interface semantics. A future shared transport/cache abstraction
   must be extracted from a proven owner rather than introducing a third HTTP,
   cache or signing-policy stack. Marketplace behavior stays unchanged here.

A future per-repository CI exporter can serialize the same evidence after the
existing package release job, using its existing trust identity. Its descriptor
must pin the release commit, exact artifact digest and compatibility declarations;
mutable `latest` pointers are discovery hints only. Central automatic promotion
requires a separately reviewed allowlist and compatibility policy in the existing
sole publisher. Studio config precedence, batch deployment/version locks and Rez
integration remain separate design work.
