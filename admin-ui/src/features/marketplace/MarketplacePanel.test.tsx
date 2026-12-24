import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createTranslator } from '../../i18n';
import type { InstalledMarketplacePackage, MarketplaceEntry } from '../../admin-types';
import { MarketplacePanel } from './MarketplacePanel';

const clients: QueryClient[] = [];

afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
  vi.unstubAllGlobals();
});

const sharedEntry: MarketplaceEntry = {
  name: 'dcc-asset-pexels-video',
  description: 'Shared video asset library',
  dcc: ['after-effects', 'maya'],
  tags: [],
  version: '1.0.0',
};

const singleDccEntry: MarketplaceEntry = {
  name: 'maya-modeling',
  description: 'Modeling tools for Maya',
  dcc: ['maya'],
  tags: [],
  version: '1.0.0',
};

function jsonResponse(payload: unknown): Response {
  return new Response(JSON.stringify(payload), {
    headers: { 'content-type': 'application/json' },
  });
}

function renderPanel(options: {
  entry: MarketplaceEntry;
  requestedDcc: string;
  installedDcc: string;
  installPayload?: {
    dcc?: string;
    name?: string;
    reload_required?: boolean;
  };
}) {
  const { entry, requestedDcc, installedDcc, installPayload = {} } = options;
  const installed: InstalledMarketplacePackage[] = [];
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? 'GET';
    if (url.endsWith('/marketplace/catalog')) {
      return jsonResponse({ entries: [entry] });
    }
    if (url.endsWith('/marketplace/installed')) {
      return jsonResponse({ packages: installed });
    }
    if (url.endsWith('/marketplace/sources')) {
      return jsonResponse({ sources: [] });
    }
    if (url.endsWith('/marketplace/outdated')) {
      return jsonResponse({ dcc: null, count: 0, packages: [] });
    }
    if (url.endsWith('/marketplace/install') && method === 'POST') {
      const body = JSON.parse(String(init?.body)) as { name: string; dcc: string };
      installed.length = 0;
      const resultDcc = installPayload.dcc ?? installedDcc;
      installed.push({
        name: body.name,
        dcc: resultDcc,
        path: `/packages/${body.name}`,
        source_name: 'builtin',
        source_url: 'https://example.com/catalog.json',
        install_type: 'git',
        installed_at_ms: Date.now(),
      });
      return jsonResponse({
        installed: true,
        name: installPayload.name ?? body.name,
        dcc: resultDcc,
        version: '1.0.0',
        path: `/packages/${body.name}`,
        skill_search_path: '/packages',
        install_type: 'git',
        reload_required: installPayload.reload_required ?? true,
      });
    }
    if (url.endsWith('/marketplace/uninstall') && method === 'POST') {
      const body = JSON.parse(String(init?.body)) as { name: string; dcc: string };
      for (let i = installed.length - 1; i >= 0; i -= 1) {
        if (installed[i].name === body.name
          && (installed[i].dcc === body.dcc || installed[i].dcc === 'any')) {
          installed.splice(i, 1);
        }
      }
      return jsonResponse({
        uninstalled: true,
        name: body.name,
        dcc: body.dcc,
        path: `/packages/${body.name}`,
        removed_state: true,
        removed_files: true,
        reload_required: true,
      });
    }
    throw new Error(`Unexpected request: ${method} ${url}`);
  });
  vi.stubGlobal('fetch', fetchMock);

  const onNavigateToSkills = vi.fn();
  const onError = vi.fn();
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  render(
    <QueryClientProvider client={client}>
      <MarketplacePanel
        active
        search=""
        updatedAt=""
        onUpdated={vi.fn()}
        onError={onError}
        onNavigateToSkills={onNavigateToSkills}
        t={createTranslator('en')}
      />
    </QueryClientProvider>,
  );

  return { fetchMock, onNavigateToSkills, onError, requestedDcc };
}

async function clickInstall(requestedDcc: string) {
  const installButton = await screen.findByRole('button', { name: `Install ${requestedDcc}` });
  fireEvent.click(installButton);
  return screen.findByRole('status');
}

describe('MarketplacePanel install notice', () => {
  it('shows install success and View in Skills for shared any installs', async () => {
    const { onNavigateToSkills, fetchMock } = renderPanel({
      entry: sharedEntry,
      requestedDcc: 'after-effects',
      installedDcc: 'any',
      installPayload: { dcc: 'any' },
    });

    const notice = await clickInstall('after-effects');
    expect(notice).toHaveTextContent('✓ dcc-asset-pexels-video installed for any');
    expect(notice).toHaveTextContent('Skill reload triggered');
    expect(notice).not.toHaveTextContent('uninstalled');

    const viewLink = within(notice).getByRole('button', { name: 'View in Skills →' });
    fireEvent.click(viewLink);
    expect(onNavigateToSkills).toHaveBeenCalledWith('dcc-asset-pexels-video');
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining('/marketplace/install'),
      expect.objectContaining({
        method: 'POST',
        body: JSON.stringify({ name: 'dcc-asset-pexels-video', dcc: 'after-effects', force: false }),
      }),
    );
  });

  it('shows install success and View in Skills for single-DCC installs', async () => {
    const { onNavigateToSkills } = renderPanel({
      entry: singleDccEntry,
      requestedDcc: 'maya',
      installedDcc: 'maya',
    });

    const notice = await clickInstall('maya');
    expect(notice).toHaveTextContent('✓ maya-modeling installed for maya');
    expect(notice).toHaveTextContent('Skill reload triggered');
    expect(notice).not.toHaveTextContent('uninstalled');

    fireEvent.click(within(notice).getByRole('button', { name: 'View in Skills →' }));
    expect(onNavigateToSkills).toHaveBeenCalledWith('maya-modeling');
  });

  it('hides View in Skills after a successful uninstall', async () => {
    const { onError, fetchMock } = renderPanel({
      entry: singleDccEntry,
      requestedDcc: 'maya',
      installedDcc: 'maya',
    });

    await clickInstall('maya');
    await waitFor(() => {
      expect(screen.getByTitle('Uninstall')).toBeInTheDocument();
    });
    expect(fetchMock.mock.calls.some(([url]) =>
      String(url).endsWith('/marketplace/installed'))).toBe(true);
    fireEvent.click(screen.getByTitle('Uninstall'));
    await waitFor(() => {
      expect(fetchMock.mock.calls.some(([url, init]) =>
        String(url).endsWith('/marketplace/uninstall') && init?.method === 'POST')).toBe(true);
    });

    await waitFor(() => {
      const currentNotice = screen.getByRole('status');
      expect(currentNotice).toHaveTextContent('✓ maya-modeling uninstalled from maya');
    });
    expect(onError).not.toHaveBeenCalled();
    expect(within(screen.getByRole('status')).queryByRole('button', { name: 'View in Skills →' })).toBeNull();
  });
});
