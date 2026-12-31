import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { MarketplaceCard } from './MarketplaceCard';
import type { InstalledMarketplacePackage, MarketplaceEntry } from '../../admin-types';
import type { InterpolationValues, MessageKey } from '../../i18n';
import { resolveHostIcon } from '../../platform';

afterEach(cleanup);

const t = (key: MessageKey, values?: InterpolationValues) => {
  const template = key === 'marketplace.card.installedShared'
    ? 'Installed (shared)'
    : key === 'marketplace.card.uninstallShared'
      ? 'Uninstall shared install ({dcc})'
      : key === 'marketplace.tab.installed'
        ? 'Installed'
        : key;
  return template.replace(/\{(\w+)\}/g, (_, name: string) => String(values?.[name] ?? ''));
};

function entry(dcc: string[]): MarketplaceEntry {
  return {
    name: 'dcc-asset-pexels-video',
    description: 'Shared media assets',
    dcc,
    tags: [],
    url: 'https://example.com/package',
  };
}

function installed(dcc: string): InstalledMarketplacePackage {
  return {
    name: 'dcc-asset-pexels-video',
    dcc,
    version: '0.1.0',
    path: `marketplace/${dcc}/dcc-asset-pexels-video`,
    source_name: 'builtin',
    source_url: 'https://example.com/catalog.json',
    install_type: 'git',
    installed_at_ms: 1,
  };
}

it('prefers publisher artwork and restores host marks on a failed cover or icon', () => {
  const { container } = render(
    <MarketplaceCard
      entry={{ ...entry(['Unity']), icon: '/icon.png', showcase: '/showcase.png' }}
      installedDccs={new Map()}
      installingKey={null}
      onInstall={vi.fn()}
      onUninstall={vi.fn()}
      onOpenDetail={vi.fn()}
      t={t}
    />,
  );
  const cover = container.querySelector('.marketplace-card-showcase')!;
  const icon = container.querySelector('.marketplace-card-icon')!;
  expect(cover.getAttribute('src')).toBe('/showcase.png');
  expect(icon.getAttribute('src')).toBe('/icon.png');
  fireEvent.error(cover);
  const mediaIcon = container.querySelector('.marketplace-card-media-icon')!;
  expect(mediaIcon.getAttribute('src')).toBe('/icon.png');
  fireEvent.error(mediaIcon);
  fireEvent.error(icon);
  expect(mediaIcon.getAttribute('src')).toBe(resolveHostIcon('unity', 'dark'));
  expect(icon.getAttribute('src')).toBe(resolveHostIcon('unity', 'light'));
});

it('shows a shared badge and covers every declared host without redundant Install buttons', () => {
  const onInstall = vi.fn();
  const onUninstall = vi.fn();
  const onUpdate = vi.fn();
  const shared = installed('any');

  render(
    <MarketplaceCard
      entry={entry(['after-effects', 'premiere'])}
      installedDccs={new Map([['any', shared]])}
      installingKey={null}
      onInstall={onInstall}
      onUninstall={onUninstall}
      onUpdate={onUpdate}
      onOpenDetail={vi.fn()}
      isOutdated
      t={t}
    />,
  );

  expect(screen.getByText('Installed (shared)')).toBeTruthy();
  expect(screen.queryByText('Installed 1/2')).toBeNull();
  expect(screen.queryByText('marketplace.card.installDcc')).toBeNull();
  expect(screen.getAllByTitle('Uninstall shared install (after-effects)')).toHaveLength(1);
  expect(screen.getAllByTitle('Uninstall shared install (premiere)')).toHaveLength(1);
  expect(screen.getAllByText('marketplace.card.update')).toHaveLength(1);

  fireEvent.click(screen.getByTitle('Uninstall shared install (premiere)'));
  expect(onUninstall).toHaveBeenCalledWith(shared);
  expect(onInstall).not.toHaveBeenCalled();

  fireEvent.click(screen.getAllByText('marketplace.card.update')[0]);
  expect(onUpdate).toHaveBeenCalledWith('dcc-asset-pexels-video', 'any');
});

it('keeps per-host status and install/uninstall actions for host-specific installs', () => {
  const onInstall = vi.fn();
  const onUninstall = vi.fn();
  const onUpdate = vi.fn();
  const maya = installed('maya');

  render(
    <MarketplaceCard
      entry={entry(['maya', 'blender'])}
      installedDccs={new Map([['maya', maya]])}
      installingKey={null}
      onInstall={onInstall}
      onUninstall={onUninstall}
      onUpdate={onUpdate}
      onOpenDetail={vi.fn()}
      isOutdated
      t={t}
    />,
  );

  expect(screen.getByText('Installed 1/2')).toBeTruthy();
  expect(screen.queryByText('Installed (shared)')).toBeNull();
  fireEvent.click(screen.getByTitle('marketplace.card.uninstall'));
  expect(onUninstall).toHaveBeenCalledWith(maya);

  fireEvent.click(screen.getByText('marketplace.card.installDcc'));
  expect(onInstall).toHaveBeenCalledWith(expect.objectContaining({ name: 'dcc-asset-pexels-video' }), 'blender');

  fireEvent.click(screen.getByText('marketplace.card.update'));
  expect(onUpdate).toHaveBeenCalledWith('dcc-asset-pexels-video', 'maya');
});

it('disables shared chip actions while uninstalling with the shared key', () => {
  const shared = installed('any');
  render(
    <MarketplaceCard
      entry={entry(['after-effects', 'premiere'])}
      installedDccs={new Map([['any', shared]])}
      installingKey="dcc-asset-pexels-video:any"
      onInstall={vi.fn()}
      onUninstall={vi.fn()}
      onOpenDetail={vi.fn()}
      t={t}
    />,
  );

  expect(screen.queryByText('marketplace.card.updating')).toBeNull();
  expect(screen.getByTitle('Uninstall shared install (after-effects)').hasAttribute('disabled')).toBe(true);
  expect(screen.getByTitle('Uninstall shared install (premiere)').hasAttribute('disabled')).toBe(true);
});

it('prefers host-specific records when a shared any record also exists', () => {
  const onUninstall = vi.fn();
  const onUpdate = vi.fn();
  const maya = installed('maya');
  const shared = installed('any');

  render(
    <MarketplaceCard
      entry={entry(['maya', 'blender'])}
      installedDccs={new Map([['any', shared], ['maya', maya]])}
      installingKey={null}
      onInstall={vi.fn()}
      onUninstall={onUninstall}
      onUpdate={onUpdate}
      onOpenDetail={vi.fn()}
      isOutdated
      t={t}
    />,
  );

  expect(screen.getByText('Installed (shared)')).toBeTruthy();
  expect(screen.getByTitle('marketplace.card.uninstall')).toBeTruthy();
  expect(screen.getByTitle('Uninstall shared install (blender)')).toBeTruthy();

  fireEvent.click(screen.getByTitle('marketplace.card.uninstall'));
  expect(onUninstall).toHaveBeenCalledWith(maya);

  fireEvent.click(screen.getAllByText('marketplace.card.update')[0]);
  expect(onUpdate).toHaveBeenCalledWith('dcc-asset-pexels-video', 'maya');

  fireEvent.click(screen.getAllByText('marketplace.card.update')[1]);
  expect(onUpdate).toHaveBeenCalledWith('dcc-asset-pexels-video', 'any');

  fireEvent.click(screen.getByTitle('Uninstall shared install (blender)'));
  expect(onUninstall).toHaveBeenCalledWith(shared);
});

it('matches lowercased host records when the catalog declares mixed-case hosts', () => {
  const onUninstall = vi.fn();
  const onUpdate = vi.fn();
  const maya = installed('maya');
  const shared = installed('any');

  render(
    <MarketplaceCard
      entry={entry(['Maya', 'Blender'])}
      installedDccs={new Map([['any', shared], ['maya', maya]])}
      installingKey={null}
      onInstall={vi.fn()}
      onUninstall={onUninstall}
      onUpdate={onUpdate}
      onOpenDetail={vi.fn()}
      isOutdated
      t={t}
    />,
  );

  expect(screen.getByTitle('marketplace.card.uninstall')).toBeTruthy();
  expect(screen.getByTitle('Uninstall shared install (Blender)')).toBeTruthy();

  fireEvent.click(screen.getByTitle('marketplace.card.uninstall'));
  expect(onUninstall).toHaveBeenCalledWith(maya);

  fireEvent.click(screen.getAllByText('marketplace.card.update')[0]);
  expect(onUpdate).toHaveBeenCalledWith('dcc-asset-pexels-video', 'maya');

  fireEvent.click(screen.getAllByText('marketplace.card.update')[1]);
  expect(onUpdate).toHaveBeenCalledWith('dcc-asset-pexels-video', 'any');
});

it('matches legacy uppercase host records without regressing to Install buttons', () => {
  const onInstall = vi.fn();
  const onUninstall = vi.fn();
  const onUpdate = vi.fn();
  const maya = installed('Maya');

  render(
    <MarketplaceCard
      entry={entry(['Maya', 'Blender'])}
      installedDccs={new Map([['Maya', maya]])}
      installingKey={null}
      onInstall={onInstall}
      onUninstall={onUninstall}
      onUpdate={onUpdate}
      onOpenDetail={vi.fn()}
      isOutdated
      t={t}
    />,
  );

  expect(screen.getByText('Installed 1/2')).toBeTruthy();
  expect(screen.queryByText('Installed (shared)')).toBeNull();
  fireEvent.click(screen.getByTitle('marketplace.card.uninstall'));
  expect(onUninstall).toHaveBeenCalledWith(maya);
  expect(onUninstall.mock.calls[0][0].dcc).toBe('Maya');

  fireEvent.click(screen.getByText('marketplace.card.installDcc'));
  expect(onInstall).toHaveBeenCalledWith(expect.objectContaining({ name: 'dcc-asset-pexels-video' }), 'Blender');

  fireEvent.click(screen.getByText('marketplace.card.update'));
  expect(onUpdate).toHaveBeenCalledWith('dcc-asset-pexels-video', 'Maya');
});

it('prefers a legacy uppercase host record over the shared any record', () => {
  const onUninstall = vi.fn();
  const onUpdate = vi.fn();
  const maya = installed('Maya');
  const shared = installed('any');

  render(
    <MarketplaceCard
      entry={entry(['Maya', 'Blender'])}
      installedDccs={new Map([['any', shared], ['Maya', maya]])}
      installingKey={null}
      onInstall={vi.fn()}
      onUninstall={onUninstall}
      onUpdate={onUpdate}
      onOpenDetail={vi.fn()}
      isOutdated
      t={t}
    />,
  );

  expect(screen.getByText('Installed (shared)')).toBeTruthy();
  expect(screen.getByTitle('marketplace.card.uninstall')).toBeTruthy();
  expect(screen.getByTitle('Uninstall shared install (Blender)')).toBeTruthy();

  fireEvent.click(screen.getByTitle('marketplace.card.uninstall'));
  expect(onUninstall).toHaveBeenCalledWith(maya);

  fireEvent.click(screen.getAllByText('marketplace.card.update')[0]);
  expect(onUpdate).toHaveBeenCalledWith('dcc-asset-pexels-video', 'Maya');

  fireEvent.click(screen.getAllByText('marketplace.card.update')[1]);
  expect(onUpdate).toHaveBeenCalledWith('dcc-asset-pexels-video', 'any');
});

it('prefers an exact-cased host record when both casings exist', () => {
  const onUninstall = vi.fn();
  const upper = installed('Maya');
  const lower = installed('maya');

  render(
    <MarketplaceCard
      entry={entry(['Maya'])}
      installedDccs={new Map([['maya', lower], ['Maya', upper]])}
      installingKey={null}
      onInstall={vi.fn()}
      onUninstall={onUninstall}
      onOpenDetail={vi.fn()}
      t={t}
    />,
  );

  fireEvent.click(screen.getByTitle('marketplace.card.uninstall'));
  expect(onUninstall).toHaveBeenCalledWith(upper);
});

it('shows the shared badge and monogram for an entry with no declared hosts', () => {
  const { container } = render(
    <MarketplaceCard
      entry={entry([])}
      installedDccs={new Map([['any', installed('any')]])}
      installingKey={null}
      onInstall={vi.fn()}
      onUninstall={vi.fn()}
      onOpenDetail={vi.fn()}
      t={t}
    />,
  );

  expect(screen.getByText('Installed (shared)')).toBeTruthy();
  expect(container.querySelector('.marketplace-card-icon-fallback')?.textContent).toBe('D');
});

it('shows Installing... on host buttons while a shared install is pending', () => {
  render(
    <MarketplaceCard
      entry={entry(['after-effects', 'premiere'])}
      installedDccs={new Map()}
      installingKey="dcc-asset-pexels-video:after-effects"
      onInstall={vi.fn()}
      onUninstall={vi.fn()}
      onOpenDetail={vi.fn()}
      t={t}
    />,
  );

  expect(screen.getAllByText('marketplace.card.installing')).toHaveLength(2);
  expect(screen.queryByText('marketplace.card.installDcc')).toBeNull();
});
