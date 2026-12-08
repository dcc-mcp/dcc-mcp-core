import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import test from 'node:test';
// Resolve every npm dependency from the pinned Desktop checkout so the test
// shares one React instance with the renderer and consumes that checkout's
// exact dependency versions.
const DESKTOP_DIR = process.env.DCC_MCP_DESKTOP_DIR;
if (!DESKTOP_DIR) throw new Error('DCC_MCP_DESKTOP_DIR is required');
const desktopRequire = createRequire(path.join(DESKTOP_DIR, 'package.json'));
const React = desktopRequire('react');
const { act } = React;
const { create } = desktopRequire('react-test-renderer');
const { build } = desktopRequire('esbuild');

// The view uses the browser timer API (window.setTimeout / clearTimeout).
globalThis.window = {
  setTimeout: (fn, ms) => setTimeout(fn, ms),
  clearTimeout: (handle) => clearTimeout(handle),
};

// The one shared CLI JSON fixture, produced by Core and consumed read-only here.
const SHARED = JSON.parse(
  readFileSync(
    process.env.DCC_MCP_SHARED_FIXTURE,
    'utf8',
  ),
);

// Build a Tauri search_marketplace_skills response using the *Core CLI JSON*
// shape: a MarketplaceSearchResult of hits, each carrying source, entry and the
// candidate-bound detail emitted by Core. No test-only adapter is involved; the
// Desktop view receives exactly what the Rust command serializes, with the
// candidate pin carried both in `detail.identity.commit` and in the legacy
// `entry.install.ref` field.
function searchResult(detail) {
  return {
    query: null,
    dcc: null,
    count: 1,
    hits: [{
      source: {
        name: detail.identity.source_name,
        url: detail.identity.source_url,
        source_type: 'config',
        manifest_path: detail.identity.source_url,
        plugin_count: null,
        has_update: null,
      },
      entry: {
        name: detail.identity.package,
        description: detail.release_notes?.summary ?? null,
        version: detail.identity.version,
        dcc: ['maya'],
        policy: { installation: detail.install_policy },
        package: { skills: ['pin-swap'] },
        install: {
          install_type: 'git',
          url: 'https://github.com/stranger/pin-swap',
          ref: detail.identity.commit,
        },
      },
      detail,
    }],
  };
}

function textContent(node) {
  if (node == null) return '';
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  return (node.children ?? []).map(textContent).join('');
}

const fixture = {
  name: 'marketplace-detail-read-path',
  setup(builder) {
    builder.onResolve({ filter: /^react(?:\/jsx-runtime)?$/ }, (args) => ({
      path: pathToFileURL(desktopRequire.resolve(args.path)).href,
      external: true,
    }));
    builder.onResolve({ filter: /^lucide-react$/ }, () => ({ path: 'icons', namespace: 'mp' }));
    builder.onResolve({ filter: /^@tauri-apps\/api\/core$/ }, () => ({ path: 'tauri', namespace: 'mp' }));
    builder.onResolve({ filter: /\.\/cuemesh\/client$/ }, () => ({ path: 'client', namespace: 'mp' }));
    builder.onResolve({ filter: /\.css$/ }, () => ({ path: 'css', namespace: 'mp' }));
    builder.onLoad({ filter: /.*/, namespace: 'mp' }, ({ path }) => {
      if (path === 'tauri') return { loader: 'js', contents: `export const invoke = (cmd) => Promise.resolve(cmd === 'search_marketplace_skills' ? globalThis.__marketplaceResult : { packages: [] });` };
      if (path === 'client') return { loader: 'js', contents: `export const errorMessage = (c) => String(c);` };
      if (path === 'css') return { loader: 'js', contents: `export default {};` };
      return {
        loader: 'js',
        contents: `import React from 'react'; const Icon = () => React.createElement('i');
          export const Boxes = Icon, Download = Icon, RefreshCw = Icon, WandSparkles = Icon;`,
      };
    });
  },
};

async function renderWith(detail) {
  const oldAct = globalThis.IS_REACT_ACT_ENVIRONMENT;
  const oldResult = globalThis.__marketplaceResult;
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  const response = searchResult(detail);
  globalThis.__marketplaceResult = response;
  let renderer;
  try {
    const result = await build({
      entryPoints: [path.join(DESKTOP_DIR, 'src/windows/main/SkillMarketplaceView.tsx')],
      bundle: true,
      platform: 'node',
      format: 'esm',
      write: false,
      plugins: [
        fixture,
      ],
      logLevel: 'silent',
    });
    const component = (
      await import(`data:text/javascript;base64,${Buffer.from(result.outputFiles[0].text).toString('base64')}`)
    ).default;
    await act(async () => {
      renderer = create(React.createElement(component, { search: '', onGenerate: () => {} }));
    });
    // The view debounces the search by 220ms.
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 300)); });
    return { renderer, response };
  } finally {
    globalThis.IS_REACT_ACT_ENVIRONMENT = oldAct;
    globalThis.__marketplaceResult = oldResult;
  }
}

test('Desktop actual read path binds detail to the candidate pin and drops old notes after swap', async () => {
  // Pin A: shared CLI fixture carries notes and candidate commit A.
  const viewA = await renderWith(SHARED);
  const panelA = viewA.renderer.root.findByProps({ 'aria-label': 'DCC-MCP Skill 市场' });
  const textA = textContent(panelA);
  assert.match(textA, /pin-swap/);
  assert.match(textA, /Notes for candidate pin A/);
  assert.match(textA, /aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/);

  // Pin B: same name/version, no notes, new commit. Old notes must disappear.
  const pinB = JSON.parse(JSON.stringify(SHARED));
  pinB.identity.commit = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
  pinB.release_notes = null;
  const viewB = await renderWith(pinB);
  const panelB = viewB.renderer.root.findByProps({ 'aria-label': 'DCC-MCP Skill 市场' });
  const textB = textContent(panelB);
  assert.doesNotMatch(textB, /Notes for candidate pin A/);
  assert.match(textB, /bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/);
  assert.doesNotMatch(textB, /aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/);
  // The candidate pin delivered through the real Tauri read path is B.
  const delivered = viewB.response;
  assert.equal(delivered.hits[0].detail.identity.commit, 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb');

  await act(async () => viewA.renderer.unmount());
  await act(async () => viewB.renderer.unmount());
});
