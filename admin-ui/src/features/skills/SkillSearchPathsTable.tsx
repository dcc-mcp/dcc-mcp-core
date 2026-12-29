import { useId, useState } from 'react';
import { RiAddLine, RiArrowDownSLine, RiArrowRightSLine, RiDeleteBinLine } from '@remixicon/react';
import { type InterpolationValues, type MessageKey } from '../../i18n';
import { EmptyRow } from '../../admin-ui-core';
import { type SkillPathRow } from '../../admin-types';
import { Badge } from '../../components/ui/badge';
import { Button } from '../../components/ui/button';
import { Input } from '../../components/ui/input';

type Translator = (key: MessageKey, values?: InterpolationValues) => string;

export type SkillSearchPathsTableProps = {
  paths: SkillPathRow[];
  filtered: SkillPathRow[];
  input: string;
  busy: boolean;
  onInputChange: (next: string) => void;
  onAdd: () => void;
  onDelete: (id: number) => void;
  t: Translator;
};

/// Skill-search-path management section.
///
/// Keep the input available even when the directory list is collapsed.
export function SkillSearchPathsTable({
  paths,
  filtered,
  input,
  busy,
  onInputChange,
  onAdd,
  onDelete,
  t,
}: SkillSearchPathsTableProps) {
  const tableId = useId();
  const [expanded, setExpanded] = useState(true);
  const Chevron = expanded ? RiArrowDownSLine : RiArrowRightSLine;
  const canAdd = input.trim().length > 0 && !busy;

  return (
    <div className="skill-inventory-section">
      <form
        className="skill-path-add"
        onSubmit={(event) => {
          event.preventDefault();
          if (!canAdd) return;
          setExpanded(true);
          onAdd();
        }}
      >
        <h3>
          <Button
            type="button"
            variant="ghost"
            aria-controls={tableId}
            aria-expanded={expanded}
            onClick={() => setExpanded(!expanded)}
          >
            <Chevron data-icon="inline-start" aria-hidden="true" />
            {t('skillPaths.section.searchPaths')}
            <span className="muted">{filtered.length}</span>
          </Button>
        </h3>
        <Input
          type="text"
          placeholder={t('skillPaths.placeholder.addDirectoryPath')}
          value={input}
          onChange={(e) => onInputChange(e.target.value)}
          aria-label={t('skillPaths.input.newPath')}
        />
        <Button type="submit" variant="outline" disabled={!canAdd}>
          <RiAddLine data-icon="inline-start" aria-hidden="true" />
          {t('skillPaths.action.addPath')}
        </Button>
      </form>
      <div
        id={tableId}
        hidden={!expanded}
        className="skill-path-table-wrap"
        role="region"
        aria-label={t('skillPaths.section.searchPaths')}
        tabIndex={0}
      >
        <table className="record-table">
          <thead>
            <tr>
              <th>{t('skillPaths.table.source')}</th>
              <th>{t('skillPaths.table.pathAlias')}</th>
              <th>{t('skillPaths.table.status')}</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {paths.length === 0 ? (
              <EmptyRow columns={4}>{t('skillPaths.empty.paths')}</EmptyRow>
            ) : filtered.length === 0 ? (
              <EmptyRow columns={4}>{t('skillPaths.empty.pathsSearch')}</EmptyRow>
            ) : (
              filtered.map((row) => (
                <tr key={`${row.source}-${row.path_hash ?? row.path}-${row.id ?? 'x'}`}>
                  <td data-label={t('skillPaths.table.source')}>
                    <Badge variant="outline" className="source-pill" data-source={row.source} title={row.source}>
                      {row.source_label ?? row.source}
                    </Badge>
                  </td>
                  <td data-label={t('skillPaths.table.pathAlias')}>
                    <span className="mono-path">{row.display_path ?? row.path}</span>
                    {row.path_alias ? <div className="muted">{row.path_alias}</div> : null}
                  </td>
                  <td data-label={t('skillPaths.table.status')}>
                    <Badge
                      variant={
                        row.status === 'present'
                          ? 'default'
                          : row.status === 'missing'
                            ? 'outline'
                            : 'secondary'
                      }
                      className={row.status === 'missing' ? 'skill-adoption-badge warn' : undefined}
                    >
                      {row.status === 'present'
                        ? t('skillPaths.state.present')
                        : row.status === 'missing'
                          ? t('skillPaths.state.missing')
                          : row.status ?? t('common.status.unknown')}
                    </Badge>
                  </td>
                  <td>
                    {row.id != null ? (
                      <Button
                        type="button"
                        variant="ghost"
                        size="xs"
                        disabled={busy}
                        onClick={() => onDelete(row.id!)}
                      >
                        <RiDeleteBinLine data-icon="inline-start" aria-hidden="true" />
                        {t('action.remove')}
                      </Button>
                    ) : (
                      '—'
                    )}
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
}
