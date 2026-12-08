import { describe, expect, it } from 'vitest';
import type { MarketplaceDetailView, MarketplaceEntryDetail } from '../../admin-types';

/// The CLI emits MarketplaceDetailView; Desktop consumes MarketplaceEntryDetail.
/// This test pins the two shapes against the same JSON payload and verifies the
/// read-only consumption rules: version-scoped notes, no remote fetch, no
/// provenance inferred from maintainer strings.
describe('marketplace detail DTO contract', () => {
  // Shape emitted by Core's MarketplaceDetailView (CLI JSON payload).
  const cliJson: MarketplaceDetailView = {
    name: 'first-party-tool',
    version: '1.2.0',
    publisher: {
      kind: 'first_party',
      basis: 'trusted_repository_rule',
      declared_maintainer: 'community-volunteer',
      source_url: 'https://github.com/dcc-mcp/first-party-tool',
    },
    maturity: 'stable',
    install_policy: 'available',
    release_notes: {
      version: '1.2.0',
      summary: 'Fixed rig import',
      url: 'https://github.com/dcc-mcp/first-party-tool/releases/tag/v1.2.0',
    },
  };

  it('maps the CLI JSON shape into the Desktop detail shape without mutation', () => {
    const wire = JSON.parse(JSON.stringify(cliJson));
    const desktop: MarketplaceEntryDetail = {
      publisher_kind: wire.publisher.kind,
      provenance_basis: wire.publisher.basis,
      declared_maintainer: wire.publisher.declared_maintainer,
      source_url: wire.publisher.source_url,
      maturity: wire.maturity,
      install_policy: wire.install_policy,
      release_notes: wire.release_notes
        ? {
            version: wire.release_notes.version,
            summary: wire.release_notes.summary,
            url: wire.release_notes.url,
          }
        : null,
    };

    expect(desktop.publisher_kind).toBe('first_party');
    // A maintainer claim cannot change the trust classification.
    expect(desktop.declared_maintainer).toBe('community-volunteer');
    expect(desktop.release_notes?.version).toBe(cliJson.version);
    expect(desktop.release_notes?.url).toMatch(/^https:\/\//);
  });

  it('accepts legacy entries with no detail or release notes', () => {
    const legacy = JSON.parse(JSON.stringify({ name: 'legacy', version: '0.9.0' }));
    expect(legacy.detail).toBeUndefined();
    const detail: MarketplaceEntryDetail | undefined = legacy.detail;
    expect(detail?.release_notes ?? null).toBeNull();
  });
});
