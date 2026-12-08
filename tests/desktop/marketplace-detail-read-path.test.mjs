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
  readFileSync(process.env.DCC_MCP_SHARED_FIXTURE, 'utf8'),
);
const ORDINARY_DESCRIPTION = 'An ordinary catalog description, independent of notes.';

// The Tauri response has the exact shape Core serializes: MarketplaceHit.detail
// at hit level, with the ordinary entry.description kept independent from the
// candidate-scoped release notes.
function hit(detail, description) {
  return {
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
      description,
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
  };
}

function searchResult(detail, description = ORDINARY_DESCRIPTION) {
  return { query: null, dcc: null, count: 1, hits: [hit(detail, description)] };
}

function nodesOfType(node, predicate, found = []) {
  if (node == null) return found;
  if (typeof node !== 'string' && typeof node !== 'number') {
    if (predicate(node)) found.push(node);
    for (const child of node.children ?? []) nodesOfType(child, predicate, found);
  }
  return found;
}

function textContent(node) {
  if (node == null) return '';
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  return (node.children ?? []).map(textContent).join('');
}

function detailText(renderer, label) {
  const nodes = nodesOfType(renderer.root, (node) => node.props?.['aria-label'] === label);
  return nodes.map(textContent).join('');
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

async function loadComponent() {
  const result = await build({
    entryPoints: [path.join(DESKTOP_DIR, 'src/windows/main/SkillMarketplaceView.tsx')],
    bundle: true,
    platform: 'node',
    format: 'esm',
    write: false,
    plugins: [fixture],
    logLevel: 'silent',
  });
  return (
    await import(`data:text/javascript;base64,${Buffer.from(result.outputFiles[0].text).toString('base64')}`)
  ).default;
}

async function settle() {
  // The view debounces search by 220ms; await the refresh and the React commit.
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 300)); });
}

test('Desktop refresh drops old notes and binds the candidate pin from the shared CLI JSON', async () => {
  const Component = await loadComponent();
  const oldAct = globalThis.IS_REACT_ACT_ENVIRONMENT;
  const oldResult = globalThis.__marketplaceResult;
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  const responses = [];
  let renderer;
  try {
    globalThis.__marketplaceResult = searchResult(SHARED);
    await act(async () => {
      renderer = create(React.createElement(Component, { search: '', onGenerate: () => {} }));
    });
    await settle();
    responses.push(globalThis.__marketplaceResult);

    // Pin A: the candidate-bound notes are rendered in their own element, and
    // the ordinary description stays independent of them.
    assert.equal(detailText(renderer, 'candidate-release-notes'), 'Notes for candidate pin A');
    assert.equal(detailText(renderer, 'candidate-commit'), SHARED.identity.commit);
    const panelA = textContent(renderer.root.findByProps({ 'aria-label': 'DCC-MCP Skill 市场' }));
    assert.match(panelA, /An ordinary catalog description, independent of notes\./);

    // Same mounted view, same version, same catalog description. Only the
    // candidate pin changes from A to B with no notes.
    const pinB = JSON.parse(JSON.stringify(SHARED));
    pinB.identity.commit = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
    pinB.release_notes = null;

    const refresh = renderer.root.findByProps({ 'aria-label': '刷新 Skill 市场' });
    globalThis.__marketplaceResult = searchResult(pinB);
    await act(async () => { refresh.props.onClick(); });
    await settle();
    responses.push(globalThis.__marketplaceResult);

    assert.equal(detailText(renderer, 'candidate-release-notes'), '');
    assert.equal(detailText(renderer, 'candidate-commit'), pinB.identity.commit);
    assert.doesNotMatch(textContent(renderer.root.findByProps({ 'aria-label': 'DCC-MCP Skill 市场' })), /Notes for candidate pin A/);
    assert.equal(responses.length, 2);
    assert.equal(responses[0].hits[0].entry.description, ORDINARY_DESCRIPTION);
    assert.equal(responses[1].hits[0].entry.description, ORDINARY_DESCRIPTION);
    assert.equal(responses[0].hits[0].detail.identity.commit, SHARED.identity.commit);
    assert.equal(responses[1].hits[0].detail.identity.commit, pinB.identity.commit);
    assert.equal(responses[1].hits[0].entry.install.ref, pinB.identity.commit);
  } finally {
    if (renderer) await act(async () => renderer.unmount());
    globalThis.IS_REACT_ACT_ENVIRONMENT = oldAct;
    globalThis.__marketplaceResult = oldResult;
  }
});
