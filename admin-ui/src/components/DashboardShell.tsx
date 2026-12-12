import buddyMark from '../assets/brand/dcc-buddy.svg';
import { useEffect, useState, type ReactNode } from 'react';
import { RiArrowRightSLine, RiBookOpenLine, RiLayoutLeftLine } from '@remixicon/react';
import type { Panel, Translator } from '../admin-types';
import { NavIcon } from '../admin-ui-core';
import type { MessageKey } from '../i18n';
import { hrefForAdmin, NAVIGATION, projectDocsHref, type AdminLinkExtra } from '../navigation';
import { BrandLogo } from './BrandLogo';
import { Button } from './ui/button';
import { Select, SelectContent, SelectGroup, SelectItem, SelectLabel, SelectTrigger, SelectValue } from './ui/select';

type DashboardShellProps = {
  activePanel: Panel;
  discoverTab: string;
  overviewTab: string;
  tracesTab: string;
  sessionsTab: string;
  reliabilityTab: string;
  statsRange: string;
  onNavigate: (panel: Panel, extra?: AdminLinkExtra) => void;
  preferences: ReactNode;
  children: ReactNode;
  t: Translator;
};

const NAVIGATION_GROUPS = [
  { key: 'navigation.group.connectOperate', icon: 'instances' },
  { key: 'navigation.group.discoverExtend', icon: 'marketplace' },
  { key: 'navigation.group.workflows', icon: 'workflows' },
  { key: 'navigation.group.observe', icon: 'stats' },
] as const satisfies readonly { key: MessageKey; icon: Panel }[];

const SIDEBAR_STORAGE_KEY = 'dcc-mcp-admin-sidebar-collapsed';
const SIDEBAR_PAGES_ID = 'admin-sidebar-pages';

function readSidebarCollapsed(): boolean {
  try {
    return window.localStorage.getItem(SIDEBAR_STORAGE_KEY) === 'true';
  } catch {
    return false;
  }
}

export function DashboardShell({
  activePanel, discoverTab, overviewTab, tracesTab, sessionsTab, reliabilityTab,
  statsRange, onNavigate, preferences, children, t,
}: DashboardShellProps) {
  const entries = NAVIGATION.map((entry) => ({
    ...entry,
    extra: {
      discoverTab: entry.discoverTab,
      overviewTab: entry.overviewTab,
      tracesTab: entry.tracesTab,
      sessionsTab: entry.sessionsTab,
      reliabilityTab: entry.reliabilityTab,
      range: entry.panel === 'overview' ? statsRange : undefined,
    },
  }));
  const current = entries.find((entry) => entry.panel === activePanel
    && (!entry.discoverTab || entry.discoverTab === discoverTab)
    && (!entry.overviewTab || entry.overviewTab === overviewTab)
    && (!entry.tracesTab || entry.tracesTab === tracesTab));
  const currentGroup = current?.groupKey ?? NAVIGATION_GROUPS[0].key;
  const [openGroup, setOpenGroup] = useState(currentGroup);
  const [collapsed, setCollapsed] = useState(readSidebarCollapsed);
  useEffect(() => setOpenGroup(currentGroup), [currentGroup]);

  function changeSidebarCollapsed(next: boolean) {
    setCollapsed(next);
    try {
      window.localStorage.setItem(SIDEBAR_STORAGE_KEY, String(next));
    } catch {
      // The in-memory preference also works in embedded views without storage.
    }
  }

  const toggleLabel = t(collapsed ? 'chrome.expandSidebar' : 'chrome.collapseSidebar');
  const subpage = activePanel === 'sessions' && sessionsTab === 'memory'
    ? t('navigation.sessionsTab.memory')
    : activePanel === 'reliability' && reliabilityTab === 'policy'
      ? t('navigation.reliabilityTab.policy')
      : activePanel === 'overview' ? t(overviewTab === 'traffic' ? 'navigation.overviewTab.traffic' : 'navigation.overviewTab.stats') : null;

  return (
    <div className="app-shell">
      <a className="skip-to-content" href="#main-content">{t('chrome.skipToContent')}</a>
      <aside className="side-rail">
        <div className="sidebar-rail" role="group" aria-label={t('common.aria.adminNavigation')}>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="sidebar-rail-button sidebar-toggle"
            aria-label={toggleLabel}
            title={toggleLabel}
            aria-controls={SIDEBAR_PAGES_ID}
            aria-expanded={!collapsed}
            onClick={() => changeSidebarCollapsed(!collapsed)}
          >
            <RiLayoutLeftLine aria-hidden="true" />
          </Button>
          {NAVIGATION_GROUPS.map(({ key, icon }) => (
            <Button
              key={key}
              type="button"
              variant="ghost"
              size="icon"
              className="sidebar-rail-button"
              aria-label={t(key)}
              title={t(key)}
              aria-controls={SIDEBAR_PAGES_ID}
              aria-pressed={openGroup === key}
              onClick={() => {
                setOpenGroup(key);
                if (collapsed) changeSidebarCollapsed(false);
              }}
            >
              <NavIcon panel={icon} />
            </Button>
          ))}
        </div>
        <div className="sidebar-pages" id={SIDEBAR_PAGES_ID} hidden={collapsed}>
          <div className="brand-lockup">
            <span className="buddy-identity"><img src={buddyMark} width="28" height="28" alt="" />DCC Buddy</span>
            <p className="brand-tag">{t('chrome.app.subtitle')}</p>
          </div>
          <nav className="nav-links" aria-labelledby="admin-sidebar-group">
            <h2 className="nav-section-title" id="admin-sidebar-group">{t(openGroup)}</h2>
            {entries.filter((entry) => entry.groupKey === openGroup).map((entry) => (
              <a
                key={entry.id}
                href={hrefForAdmin(entry.panel, entry.extra)}
                className={entry.id === current?.id ? 'nav-link active' : 'nav-link'}
                aria-current={entry.id === current?.id ? 'page' : undefined}
                onClick={(event) => {
                  if (event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
                  event.preventDefault();
                  onNavigate(entry.panel, entry.extra);
                }}
              >
                <NavIcon panel={entry.icon} />
                <span>{t(entry.labelKey)}</span>
              </a>
            ))}
          </nav>
          <BrandLogo />
        </div>
      </aside>
      <div className="workspace">
        <header className="workspace-bar">
          <div className="workspace-location" role="group" aria-label={t('chrome.currentPage')}>
            {current && <>
              <span className="workspace-group">{t(current.groupKey)}</span>
              <RiArrowRightSLine aria-hidden="true" />
              <h1 className="workspace-page">{t(current.labelKey)}</h1>
              {subpage && <><RiArrowRightSLine aria-hidden="true" /><span>{subpage}</span></>}
            </>}
          </div>
          <span className="mobile-brand">DCC Buddy</span>
          <div className="workspace-preferences">
            <Button asChild variant="ghost" size="icon" className="docs-link">
              <a href={projectDocsHref()} target="_blank" rel="noopener noreferrer" aria-label={t('navigation.docs.title')} title={t('navigation.docs.title')}>
                <RiBookOpenLine aria-hidden="true" />
              </a>
            </Button>
            {preferences}
          </div>
          <div className="mobile-navigation">
            <Select value={current?.id} onValueChange={(id) => {
              const entry = entries.find((item) => item.id === id);
              if (entry) onNavigate(entry.panel, entry.extra);
            }}>
              <SelectTrigger className="admin-select-trigger mobile-navigation-trigger" aria-label={t('chrome.navigate')}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent className="admin-select-content mobile-navigation-content" position="popper" align="start">
                {NAVIGATION_GROUPS.map(({ key: group }) => (
                  <SelectGroup key={group}>
                    <SelectLabel>{t(group)}</SelectLabel>
                    {entries.filter((entry) => entry.groupKey === group).map((entry) => (
                      <SelectItem key={entry.id} value={entry.id}>{t(entry.labelKey)}</SelectItem>
                    ))}
                  </SelectGroup>
                ))}
              </SelectContent>
            </Select>
          </div>
        </header>
        <main className="main-stage" id="main-content" tabIndex={-1}>{children}</main>
      </div>
    </div>
  );
}
