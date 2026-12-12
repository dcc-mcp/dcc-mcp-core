import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createTranslator } from '../i18n';
import { NAVIGATION } from '../navigation';
import light from '../assets/brand/dcc-mcp-wordmark-light.svg';
import dark from '../assets/brand/dcc-mcp-wordmark-dark.svg';
import { DashboardShell } from './DashboardShell';
import { PanelSearchBar } from './PanelSearchBar';

afterEach(() => {
  cleanup();
  localStorage.clear();
});

const props = {
  activePanel: 'discover' as const,
  discoverTab: 'skills',
  overviewTab: 'stats',
  tracesTab: 'traces',
  sessionsTab: 'sessions',
  reliabilityTab: 'status',
  statsRange: '24h',
  onNavigate: vi.fn(),
  preferences: <span>Preferences</span>,
  t: createTranslator('en'),
};

describe('DashboardShell', () => {
  it('names the family once and includes the two theme variants', () => {
    render(<DashboardShell {...props}>Content</DashboardShell>);
    const brand = screen.getByRole('img', { name: 'DCC-MCP' });
    expect(light).not.toEqual(dark);
    for (const [theme, src] of Object.entries({ light, dark })) {
      const image = brand.querySelector(`.brand-logo-image-${theme}`);
      expect(image).toHaveAttribute('alt', '');
      expect(image).toHaveAttribute('src', src);
    }
  });

  it('keeps every deep link in four named groups and locates the current page', () => {
    render(<DashboardShell {...props}><h1>Skill library</h1></DashboardShell>);
    const navigation = screen.getByRole('navigation');
    expect(navigation).toHaveAccessibleName('Extensions');
    expect(within(navigation).getByRole('link', { name: 'Skills' })).toHaveAttribute('aria-current', 'page');
    expect(within(navigation).getByRole('link', { name: 'Marketplace' })).toHaveAttribute('href', '/admin?panel=discover&discoverTab=marketplace');
    const links = ['Runtime', 'Extensions', 'Execution', 'Observability'].flatMap((group) => {
      fireEvent.click(screen.getByRole('button', { name: group }));
      expect(navigation).toHaveAccessibleName(group);
      return within(navigation).getAllByRole('link');
    });
    expect(links).toHaveLength(NAVIGATION.length);
    expect(new Set(links.map((link) => link.getAttribute('href'))).size).toBe(NAVIGATION.length);
    expect(within(navigation).getByRole('link', { name: 'Calls' })).toHaveAttribute('href', '/admin?panel=traces&tracesTab=calls');
    expect(screen.getByLabelText('Current page')).toHaveTextContent('ExtensionsSkills');
    expect(screen.getByRole('combobox', { name: 'Go to page' })).toHaveTextContent('Skills');
    expect(screen.getByRole('main')).toHaveAttribute('id', 'main-content');
    expect(screen.getByRole('link', { name: 'Skip to content' })).toHaveAttribute('href', '#main-content');
  });

  it('preserves modified-link clicks while routing ordinary clicks inside the app', () => {
    const onNavigate = vi.fn();
    render(<DashboardShell {...props} onNavigate={onNavigate}>Content</DashboardShell>);
    fireEvent.click(screen.getByRole('button', { name: 'Observability' }));
    const link = screen.getByRole('link', { name: 'Calls' });
    link.setAttribute('href', '#calls');
    fireEvent.click(link, { ctrlKey: true });
    fireEvent.click(link, { metaKey: true });
    expect(onNavigate).not.toHaveBeenCalled();
    fireEvent.click(link);
    expect(onNavigate).toHaveBeenCalledWith('traces', expect.objectContaining({ tracesTab: 'calls' }));
  });

  it('persists the collapsed navigation and expands the requested group from the rail', () => {
    const { unmount } = render(<DashboardShell {...props}>Content</DashboardShell>);
    const toggle = screen.getByRole('button', { name: 'Collapse sidebar' });
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('navigation')).not.toBeInTheDocument();
    unmount();
    render(<DashboardShell {...props}>Content</DashboardShell>);
    expect(screen.getByRole('button', { name: 'Expand sidebar' })).toBeVisible();

    fireEvent.click(screen.getByRole('button', { name: 'Observability' }));
    expect(screen.getByRole('button', { name: 'Collapse sidebar' })).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('navigation', { name: 'Observability' })).toBeVisible();
    expect(screen.getByLabelText('Current page')).toHaveTextContent('ExtensionsSkills');
  });

  it('shows the nested workspace without losing its parent navigation state', () => {
    render(<DashboardShell {...props} activePanel="sessions" sessionsTab="memory">Content</DashboardShell>);
    expect(screen.getByRole('link', { name: 'Sessions' })).toHaveAttribute('aria-current', 'page');
    expect(screen.getByLabelText('Current page')).toHaveTextContent('ExecutionSessionsContext');
  });

  it('routes the mobile page picker to the same sub-tab as its desktop link', () => {
    Element.prototype.scrollIntoView = vi.fn();
    const onNavigate = vi.fn();
    render(<DashboardShell {...props} onNavigate={onNavigate}>Content</DashboardShell>);
    fireEvent.keyDown(screen.getByRole('combobox', { name: 'Go to page' }), { key: 'ArrowDown' });
    const option = screen.getByRole('option', { name: /^Marketplace$/ });
    fireEvent.keyDown(option, { key: 'Enter' });
    expect(onNavigate).toHaveBeenCalledWith('discover', expect.objectContaining({ discoverTab: 'marketplace' }));
  });
});

describe('PanelSearchBar', () => {
  it('keeps search and latency filtering accessible inside the revised toolbar', () => {
    const onChange = vi.fn();
    const onToggleLatency = vi.fn();
    render(<PanelSearchBar panel="traces" placeholder="Search traces" ariaLabel="Filter current panel" value="" onChange={onChange}
      showLatencyFilter slowOnly slowLabel="Slow only" allLabel="All latency" onToggleLatency={onToggleLatency} meta="2 / 8" />);
    fireEvent.change(screen.getByRole('searchbox', { name: 'Filter current panel' }), { target: { value: 'maya' } });
    expect(onChange).toHaveBeenCalledWith('maya');
    fireEvent.click(screen.getByRole('button', { name: 'All latency', pressed: true }));
    expect(onToggleLatency).toHaveBeenCalledOnce();
    expect(screen.getByText('2 / 8')).toHaveAttribute('aria-live', 'polite');
  });
});

it.each(['light', 'dark'])('keeps %s text and semantic inks above AA contrast', (theme) => {
  const styles = readFileSync(resolve(import.meta.dirname, '../styles.css'), 'utf8');
  const tokens = readFileSync(resolve(import.meta.dirname, '../styles/studio.css'), 'utf8');
  const [light, dark] = tokens.split(':root.dark');
  const palette = theme === 'dark' ? dark : light;
  const luminance = (token: string) => {
    const name = styles.match(new RegExp(`--${token}: var\\((--dcc-[a-z-]+)\\);`))?.[1];
    expect(name, `Missing Studio binding for ${token}`).toBeDefined();
    const hex = palette.match(new RegExp(`${name}: #([0-9a-f]{6});`, 'i'))?.[1];
    expect(hex, `Missing color ${name}`).toBeDefined();
    const rgb = [0, 2, 4].map((index) => parseInt(hex!.slice(index, index + 2), 16) / 255);
    return rgb.reduce((sum, channel, index) =>
      sum + (channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4) * [0.2126, 0.7152, 0.0722][index], 0);
  };
  const check = (ink: string, surface: string) => {
    const a = luminance(ink);
    const b = luminance(surface);
    const contrast = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    expect(contrast, `${ink} on ${surface}`).toBeGreaterThanOrEqual(4.5);
  };
  for (const surface of ['background', 'card', 'muted']) {
    for (const ink of ['foreground', 'text-secondary', 'muted-foreground', 'primary', 'ok', 'warn', 'err', 'info', 'destructive']) {
      check(ink, surface);
    }
  }
  check('primary-foreground', 'primary');
});
