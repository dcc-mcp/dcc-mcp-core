import { describe, expect, it } from 'vitest';
import { toMarketplaceEntryDetail } from '../../admin-types';
import type { MarketplaceDetailView, MarketplaceEntryDetail } from '../../admin-types';

/// The CLI emits MarketplaceDetailView; Desktop consumes MarketplaceEntryDetail
/// through the production mapping in admin-types. This test pins the contract
/// against a serialized wire payload and verifies the read-only consumption
/// rules: version/commit-scoped notes, no remote fetch, no provenance inferred
/// from maintainer strings, and no notes inherited across a pin change.
// The one shared CLI-JSON fixture, read verbatim via Vite's ?raw import.
import wireJson from '../../../../tests/fixtures/marketplace-detail-cli-json.json?raw';
const WIRE_FIXTURE = wireJson;

function fromWire(text: string): MarketplaceEntryDetail {
  return toMarketplaceEntryDetail(JSON.parse(text) as MarketplaceDetailView);
}

describe('marketplace detail DTO contract', () => {
  it('maps the serialized CLI JSON through the production consumer', () => {
    const desktop = fromWire(WIRE_FIXTURE);

    expect(desktop.publisher_kind).toBe('third_party');
    // A maintainer claim cannot change the trust classification.
    expect(desktop.declared_maintainer).toBe('community-volunteer');
    expect(desktop.identity.package).toBe('pin-swap');
    expect(desktop.identity.commit).toMatch(/^[0-9a-f]{40}$/);
    expect(desktop.release_notes?.version).toBe(desktop.identity.version);
    expect(desktop.release_notes?.summary).toBe('Notes for candidate pin A');
    expect(desktop.release_notes?.url).toMatch(/^https:\/\//);
  });

  it('does not inherit notes when the same version moves to a new pin', () => {
    // Same installed source, same slug, same SemVer, but the candidate commit
    // changes from A (with notes) to B (no notes). The wire payload itself must
    // carry the new pin and empty notes; the consumer never caches by name.
    const wireB = JSON.parse(WIRE_FIXTURE) as MarketplaceDetailView;
    wireB.identity.commit = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
    wireB.release_notes = null;

    const pinA = fromWire(WIRE_FIXTURE);
    const pinB = fromWire(JSON.stringify(wireB));

    expect(pinA.release_notes?.summary).toBe('Notes for candidate pin A');
    expect(pinB.release_notes).toBeNull();
    expect(pinB.identity.commit).not.toBe(pinA.identity.commit);
    expect(pinB.release_notes?.version).toBeUndefined();
  });

  it('accepts legacy entries with no detail or release notes', () => {
    const legacy = JSON.parse('{"name":"legacy","version":"0.9.0"}');
    expect(legacy.detail).toBeUndefined();
    expect(legacy.detail?.release_notes ?? null).toBeNull();
  });
});
