import { skillStateLabel } from './skill-load-state';
import { useEffect, useMemo, useState } from 'react';
import { RiRefreshLine } from '@remixicon/react';
import { type InterpolationValues, type MessageKey } from '../../i18n';
import { haystack, matchesListFilter, PanelHeader, StatusLine } from '../../admin-ui-core';
import { Badge } from '../../components/ui/badge';
import { Button } from '../../components/ui/button';
import { DetailDialog } from '../../components/ui/detail-dialog';
import { type SkillPathRow, type SkillRow } from '../../admin-types';
import { SkillDetailPanel } from './SkillDetailPanel';
import { SkillInventoryList } from './SkillInventoryList';
import SkillInventoryFilters from './InventoryFilters';
import { SkillSearchPathsTable } from './SkillSearchPathsTable';
import { SkillsSummaryGrid } from './SkillsSummaryGrid';
import { useSkillDetail } from './hooks/useSkillDetail';
import { useSkillPaths } from './hooks/useSkillPaths';
import { useSkillsInventory } from './hooks/useSkillsInventory';
import { filterAndSortSkillInventory, type SkillInventoryStatusFilter } from './skillInventoryFilters';

type Translator = (key: MessageKey, values?: InterpolationValues) => string;
type SkillInsight = { tone: 'ok' | 'warn' | 'err' | 'muted'; label: string; value: number | string; detail: string };

function joinNames(names: string[], fallback: string) {
  return names.length > 0 ? names.slice(0, 3).join(', ') : fallback;
}

function buildSkillInsights(skills: SkillRow[], paths: SkillPathRow[], totals: { missing_paths: number }, t: Translator): SkillInsight[] {
  const failures = skills.filter((skill) => skill.adoption.failure_count > 0 || skill.adoption.load_error_count > 0);
  const missingPaths = paths.filter((path) => path.status === 'missing' || path.exists === false);
  const lowAdoption = skills.filter((skill) => skill.adoption.low_adoption);
  const unused = skills.filter(
    (skill) => (skill.loaded || skill.load_state === 'partial') && !skill.adoption.used && !skill.adoption.low_adoption,
  );
  const insights: SkillInsight[] = [];

  if (failures.length > 0) {
    insights.push({
      tone: 'err',
      label: t('skillPaths.insight.failures'),
      value: failures.length,
      detail: joinNames(failures.map((skill) => skill.name), t('common.status.unknown')),
    });
  }
  if (totals.missing_paths > 0 || missingPaths.length > 0) {
    insights.push({
      tone: 'warn',
      label: t('skillPaths.insight.missingPaths'),
      value: totals.missing_paths || missingPaths.length,
      detail: joinNames(
        missingPaths.map((path) => path.display_path ?? path.path_alias ?? path.source_label ?? path.source),
        t('skillPaths.insight.missingPathsUnknown'),
      ),
    });
  }
  if (lowAdoption.length > 0) {
    insights.push({
      tone: 'warn',
      label: t('skillPaths.insight.lowAdoption'),
      value: lowAdoption.length,
      detail: joinNames(lowAdoption.map((skill) => skill.name), t('common.status.unknown')),
    });
  }
  if (insights.length === 0 && unused.length > 0) {
    insights.push({
      tone: 'muted',
      label: t('skillPaths.insight.unused'),
      value: unused.length,
      detail: joinNames(unused.map((skill) => skill.name), t('common.status.unknown')),
    });
  }
  if (insights.length === 0) {
    insights.push({
      tone: 'ok',
      label: t('skillPaths.insight.ready'),
      value: 0,
      detail: t('skillPaths.insight.readyDetail'),
    });
  }
  return insights.slice(0, 3);
}

export type SkillsPanelProps = {
  active: boolean;
  search: string;
  updatedAt: string;
  error?: string;
  onUpdated: (text: string) => void;
  onError: (error: unknown) => void;
  t: Translator;
  /// Exposed so the parent search bar can show "skills X / paths Y".
  /// The orchestrator computes filtered counts and reports them back
  /// through the supplied callback after every recompute.
  onCountsChange?: (counts: { skills: number; paths: number }) => void;
  /// Skill name to highlight (deep link from marketplace install).
  highlightSkillName?: string | null;
  /// Called after the highlight has been consumed (scrolled into view).
  onHighlightConsumed?: () => void;
};

/// Top-level orchestrator for the `/admin#skill-paths` panel.
///
/// Owns the three feature hooks (inventory, paths, detail), reacts to
/// `active` to refresh on first show, and composes the marketplace
/// inventory list with the search-paths management section. All visual
/// pieces (`SkillInventoryList`, `SkillsSummaryGrid`, `SkillSearchPathsTable`,
/// `SkillDetailPanel`) are kept dumb — they receive plain props.
export function SkillsPanel({
  active,
  search,
  updatedAt,
  error,
  onUpdated,
  onError,
  onCountsChange,
  highlightSkillName,
  onHighlightConsumed,
  t,
}: SkillsPanelProps) {
  const inventory = useSkillsInventory({
    onUpdated: (loaded, actions) =>
      onUpdated(
        t('common.updated.skillInventory', {
          loaded,
          actions,
          time: new Date().toLocaleTimeString(),
        }),
      ),
    onError,
  });
  const pathStore = useSkillPaths({
    onUpdated: (count) =>
      onUpdated(t('common.updated.paths', { count, time: new Date().toLocaleTimeString() })),
    onError,
    onMutated: async () => {
      await Promise.allSettled([inventory.refresh(), pathStore.refresh()]);
    },
  });
  const detailStore = useSkillDetail({
    onUpdated: (name) =>
      onUpdated(
        t('common.updated.skillDetail', { name, time: new Date().toLocaleTimeString() }),
      ),
    onError,
  });
  const [statusFilter, setStatusFilter] = useState<SkillInventoryStatusFilter>('all');
  const [dccFilter, setDccFilter] = useState('all');

  // Refresh on panel show so navigation away/back surfaces fresh data.
  useEffect(() => {
    if (!active) return;
    void Promise.allSettled([inventory.refresh(), pathStore.refresh()]);
    // intentionally exclude refresh callbacks: re-running them only
    // when `active` flips matches the prior fetchSkillInventory()
    // call site that triggered on activePanel transition.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);

  /// Deep-link highlight: scroll to the skill card and flash it.
  useEffect(() => {
    if (!active || !highlightSkillName || inventory.skills.length === 0) return;
    const timer = setTimeout(() => {
      const el = document.querySelector(
        `.skill-inventory-row[data-skill-name="${CSS.escape(highlightSkillName)}"]`,
      );
      if (el) {
        el.scrollIntoView({ behavior: 'smooth', block: 'center' });
        el.classList.add('skill-inventory-highlight');
        setTimeout(() => el.classList.remove('skill-inventory-highlight'), 2000);
      }
      onHighlightConsumed?.();
    }, 300);
    return () => clearTimeout(timer);
  }, [active, highlightSkillName, inventory.skills.length, onHighlightConsumed]);

  const selectedSkill = inventory.skills.find((skill) => skill.name === detailStore.selected?.name);
  const searchedSkills = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return inventory.skills;
    return inventory.skills.filter((skill) =>
      matchesListFilter(
        q,
        haystack(
          skill.name,
          skill.dcc_type,
          skill.dcc_types.join(' '),
          skill.load_state,
          t(skillStateLabel[skill.load_state]),
          skill.summary ?? '',
          skill.instances.join(' '),
          skill.tools.join(' '),
          skill.adoption.low_adoption ? 'low adoption' : '',
          skill.adoption.searched ? 'searched' : '',
          skill.adoption.used ? 'used' : '',
          t(skill.adoption.used ? 'skillPaths.state.used' : 'skillPaths.state.notUsed'),
        ),
      ),
    );
  }, [inventory.skills, search, t]);

  const filteredSkills = useMemo(
    () => filterAndSortSkillInventory(searchedSkills, { status: statusFilter, dccType: dccFilter }),
    [dccFilter, searchedSkills, statusFilter],
  );

  const filteredPaths = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return pathStore.paths;
    return pathStore.paths.filter((r) =>
      matchesListFilter(
        q,
        haystack(
          r.display_path ?? r.path,
          r.path_alias ?? '',
          r.path_hash ?? '',
          r.status ?? '',
          r.source,
          r.id != null ? String(r.id) : '',
        ),
      ),
    );
  }, [pathStore.paths, search]);

  useEffect(() => {
    onCountsChange?.({ skills: filteredSkills.length, paths: filteredPaths.length });
  }, [filteredPaths.length, filteredSkills.length, onCountsChange]);

  const skillInsights = useMemo(
    () => buildSkillInsights(inventory.skills, pathStore.paths, inventory.totals, t),
    [inventory.skills, inventory.totals, pathStore.paths, t],
  );

  if (!active) return null;


  return (
    <section className="panel active skill-paths-panel" data-panel="skill-paths">
      <PanelHeader
        title={t('skillPaths.title')}
        action={
          <Button
            type="button"
            size="sm"
            disabled={pathStore.busy}
            onClick={() => void Promise.allSettled([inventory.refresh(), pathStore.refresh()])}
          >
            <RiRefreshLine data-icon="inline-start" aria-hidden="true" />
            {t('action.refresh')}
          </Button>
        }
      />
      <StatusLine text={updatedAt} error={error} />
      <p className="skill-panel-description">{t('skillPaths.description')}</p>
      <SkillsSummaryGrid totals={inventory.totals} pathCount={pathStore.paths.length} t={t} />
      <div className="skill-insight-strip" aria-label={t('skillPaths.insight.title')}>
        {skillInsights.map((insight) => (
          <div className={`skill-insight-card ${insight.tone}`} key={insight.label}>
            <Badge
              variant={insight.tone === 'err' ? 'destructive' : insight.tone === 'ok' ? 'default' : 'outline'}
              className="skill-insight-label"
            >
              {insight.label}
            </Badge>
            <strong>{insight.value}</strong>
            <small title={insight.detail}>{insight.detail}</small>
          </div>
        ))}
      </div>
      <div className="skill-inventory-section">
        <h3 className="section-kicker">{t('skillPaths.section.loadedSkills')}</h3>
        <SkillInventoryFilters
          skills={searchedSkills}
          status={statusFilter}
          dccType={dccFilter}
          onStatusChange={setStatusFilter}
          onDccTypeChange={setDccFilter}
          t={t}
        />
        {inventory.skills.length === 0 ? (
          <p className="empty">{t('skillPaths.empty.skills')}</p>
        ) : filteredSkills.length === 0 ? (
          <p className="empty">{t('skillPaths.empty.skillsSearch')}</p>
        ) : (
          <SkillInventoryList
            skills={filteredSkills}
            selected={detailStore.selected}
            onOpen={(skill) => void detailStore.open(skill)}
            t={t}
          />
        )}
        <DetailDialog
          open={selectedSkill !== undefined}
          title={detailStore.selected?.name ?? t('skillPaths.title')}
          className="skill-detail-modal"
          onClose={detailStore.close}
        >
          {selectedSkill ? (
            <SkillDetailPanel
              skill={selectedSkill}
              detail={detailStore.detail}
              busy={detailStore.busy}
              onReload={() => {
                void inventory.refresh();
                detailStore.reload();
              }}
              onClose={detailStore.close}
              t={t}
            />
          ) : null}
        </DetailDialog>
      </div>
      <SkillSearchPathsTable
        paths={pathStore.paths}
        filtered={filteredPaths}
        input={pathStore.input}
        busy={pathStore.busy}
        onInputChange={pathStore.setInput}
        onAdd={() => void pathStore.addPath()}
        onDelete={(id) => void pathStore.deletePath(id)}
        t={t}
      />
    </section>
  );
}
