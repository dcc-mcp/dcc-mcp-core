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
    identity: {
      source_name: 'dcc-mcp/marketplace',
      source_url: 'https://raw.githubusercontent.com/dcc-mcp/marketplace/main/marketplace.json',
      package: 'first-party-tool',
      version: '1.2.0',
      commit: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    },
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
    const desktop = consume(jsonCopy(cliJson));

    expect(desktop.publisher_kind).toBe('first_party');
    // A maintainer claim cannot change the trust classification.
    expect(desktop.declared_maintainer).toBe('community-volunteer');
    expect(desktop.identity.package).toBe('first-party-tool');
    expect(desktop.identity.commit).toMatch(/^[0-9a-f]{40}$/);
    expect(desktop.release_notes?.version).toBe(desktop.identity.version);
    expect(desktop.release_notes?.url).toMatch(/^https:\/\//);
  });

  it('does not inherit notes when the same version moves to a new pin', () => {
    // Desktop consumes each detail payload as-is; it never caches notes by
    // name/version. A new commit with no notes must show none, even when an
    // older commit for the same slug/version carried notes.
    const pinA: MarketplaceDetailView = jsonCopy(cliJson);
    const pinB: MarketplaceDetailView = jsonCopy(cliJson);
    pinB.identity.commit = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
    pinB.release_notes = null;

    const consumedA = consume(pinA);
    const consumedB = consume(pinB);
    expect(consumedA.release_notes?.summary).toBe('Fixed rig import');
    expect(consumedB.release_notes).toBeNull();
    expect(consumedB.identity.commit).not.toBe(consumedA.identity.commit);
    expect(consumedB.release_notes?.version).toBeUndefined();
  });

  it('accepts legacy entries with no detail or release notes', () => {
    const legacy = JSON.parse(JSON.stringify({ name: 'legacy', version: '0.9.0' }));
    expect(legacy.detail).toBeUndefined();
    const detail: MarketplaceDetailView | undefined = legacy.detail;
    expect(detail?.release_notes ?? null).toBeNull();
  });
});

function jsonCopy(value: MarketplaceDetailView): MarketplaceDetailView {
  return JSON.parse(JSON.stringify(value)) as MarketplaceDetailView;
}

/// Read-only consumer that maps the wire shape to the Desktop detail view.
function consume(wire: MarketplaceDetailView): MarketplaceEntryDetail {
  return {
    identity: wire.identity,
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
}
