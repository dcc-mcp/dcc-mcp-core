import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { normalizeSkillRow } from '../../admin-types';
import { createTranslator, SUPPORTED_LOCALES } from '../../i18n';
import { SkillDetailPanel } from './SkillDetailPanel';
import { SkillsPanel } from './SkillsPanel';

const rows = [
  { name: 'maya-history', dcc_type: 'maya', loaded: false, adoption: { used: true, call_count: 2 } },
  { name: 'blender-ready', dcc_type: 'blender', loaded: true, adoption: { used: false, call_count: 0 } },
];

function mockInventory() {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input);
    return new Response(JSON.stringify(path.endsWith('/skills') ? { skills: rows } : { paths: [] }), {
      status: 200,
      headers: { 'Content-Type': 'application/json' },
    });
  }));
}

const callbacks = { onUpdated: vi.fn(), onError: vi.fn() };

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe.each(SUPPORTED_LOCALES)('skill loading and call history in %s', (locale) => {
  const t = createTranslator(locale);

  it.each([
    ['skillPaths.state.unloaded', 'maya-history'],
    ['skillPaths.state.loaded', 'blender-ready'],
    ['skillPaths.state.used', 'maya-history'],
    ['skillPaths.state.notUsed', 'blender-ready'],
  ] as const)('finds rows using visible %s text', async (key, name) => {
    mockInventory();
    render(<SkillsPanel active search={t(key)} updatedAt="" t={t} {...callbacks} />);
    expect(await screen.findByText(name, { selector: '.skill-inventory-title' })).toBeVisible();
    const excluded = name === 'maya-history' ? 'blender-ready' : 'maya-history';
    expect(screen.queryByText(excluded, { selector: '.skill-inventory-title' })).not.toBeInTheDocument();
  });

  it('labels detail loading state separately from call history', () => {
    const { container } = render(
      <SkillDetailPanel skill={normalizeSkillRow(rows[0])} detail={null} busy={false}
        onReload={vi.fn()} onClose={vi.fn()} t={t} />,
    );
    const state = container.querySelector('.skill-detail-summary-grid > span')!;
    expect(state.querySelector('strong')).toHaveTextContent(t('skillPaths.detail.loadingState'));
    expect(state).toHaveTextContent(t('skillPaths.state.unloaded'));
    expect(state).not.toHaveTextContent(t('skillPaths.table.state'));
  });
});

it('recomputes localized state search when the language changes', async () => {
  mockInventory();
  const en = createTranslator('en');
  const zh = createTranslator('zh-CN');
  const query = zh('skillPaths.state.used');
  const { rerender } = render(<SkillsPanel active search={query} updatedAt="" t={en} {...callbacks} />);
  expect(await screen.findByText(en('skillPaths.empty.skillsSearch'))).toBeVisible();
  rerender(<SkillsPanel active search={query} updatedAt="" t={zh} {...callbacks} />);
  expect(await screen.findByText('maya-history', { selector: '.skill-inventory-title' })).toBeVisible();
});

it('filters the inventory by load state and DCC type', async () => {
  mockInventory();
  const t = createTranslator('en');
  render(<SkillsPanel active search="" updatedAt="" t={t} {...callbacks} />);

  expect(await screen.findByText('maya-history', { selector: '.skill-inventory-title' })).toBeVisible();
  expect(screen.getByText('blender-ready', { selector: '.skill-inventory-title' })).toBeVisible();

  fireEvent.click(screen.getByRole('button', { name: /Not loaded/ }));
  expect(screen.getByText('maya-history', { selector: '.skill-inventory-title' })).toBeVisible();
  expect(screen.queryByText('blender-ready', { selector: '.skill-inventory-title' })).not.toBeInTheDocument();

  fireEvent.click(within(screen.getByRole('group', { name: 'Load state' })).getByRole('button', { name: /All/ }));
  fireEvent.click(screen.getByRole('button', { name: 'Maya' }));
  expect(screen.getByText('maya-history', { selector: '.skill-inventory-title' })).toBeVisible();
  expect(screen.queryByText('blender-ready', { selector: '.skill-inventory-title' })).not.toBeInTheDocument();
});

it('refreshes the displayed live state when reloading an open detail', async () => {
  const t = createTranslator('en');
  let loaded = true;
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input);
    const data = path.endsWith('/skills')
      ? { skills: [{ name: 'shared', dcc_type: 'maya', loaded }] }
      : { paths: [], instances: [] };
    return new Response(JSON.stringify(data));
  }));
  render(<SkillsPanel active search="" updatedAt="" t={t} {...callbacks} />);
  fireEvent.click(await screen.findByRole('button', { name: 'Open shared detail' }));
  const dialog = await screen.findByRole('dialog');
  const reload = within(dialog).getByRole('button', { name: t('action.reload') });
  await waitFor(() => expect(reload).toBeEnabled());
  loaded = false;
  fireEvent.click(reload);
  await waitFor(() => expect(dialog.querySelector('.skill-detail-summary-grid')).toHaveTextContent(t('skillPaths.state.unloaded')));
});
