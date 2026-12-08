import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

// Apply the minimal candidate Desktop consumer to a pinned Desktop checkout.
// The fragments live in this repository; the Desktop sources are never copied.
const desktop = process.env.DCC_MCP_DESKTOP_DIR;
const here = path.dirname(fileURLToPath(import.meta.url));
if (!desktop) throw new Error('DCC_MCP_DESKTOP_DIR is required');

function insertAfter(file, anchor, fragmentFile) {
  const target = path.join(desktop, file);
  let source = readFileSync(target, 'utf8');
  if (source.includes('detail?:') && source.includes('candidate-commit')) return;
  const eol = source.includes('\r\n') ? '\r\n' : '\n';
  const fragment = readFileSync(path.join(here, 'candidate', fragmentFile), 'utf8').trimEnd().replace(/\n/g, eol);
  assert.ok(source.includes(anchor), `anchor missing in ${file}`);
  source = source.replace(anchor, `${anchor}${eol}${fragment}`);
  writeFileSync(target, source);
}

// Core serializes `detail` at the hit level (MarketplaceHit.detail), next to
// `source` and `entry`; the type must match that exact shape.
insertAfter(
  'src/types/marketplace.ts',
  '  source: { name: string; url: string };',
  'marketplace-types.ts.fragment',
);
insertAfter(
  'src/windows/main/SkillMarketplaceView.tsx',
  '        {active.entry.description && <p className="text-xs leading-relaxed text-[#d2d3d4]">{active.entry.description}</p>}',
  'marketplace-view.fragment',
);
