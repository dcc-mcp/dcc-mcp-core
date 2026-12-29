import { ResolvedThemeContext } from '../../theme';
import { useContext } from 'react';
import type { ReactNode } from 'react';
import { resolveHostIcon } from '../../platform';
import type { InterpolationValues, MessageKey } from '../../i18n';
import type { SkillRow } from '../../admin-types';
import { isSkillLoaded, skillDccTypes, type SkillInventoryStatusFilter } from './skillInventoryFilters';

type Translator = (key: MessageKey, values?: InterpolationValues) => string;

export type SkillInventoryFiltersProps = {
  skills: SkillRow[];
  status: SkillInventoryStatusFilter;
  dccType: string;
  onStatusChange: (status: SkillInventoryStatusFilter) => void;
  onDccTypeChange: (dccType: string) => void;
  t: Translator;
};

const DCC_LABELS: Record<string, string> = {
  '3dsmax': '3ds Max',
  aftereffects: 'After Effects',
  autocad: 'AutoCAD',
  blender: 'Blender',
  c4d: 'Cinema 4D',
  capcut: 'CapCut',
  comfyui: 'ComfyUI',
  epic: 'Epic Games',
  freecad: 'FreeCAD',
  gimp: 'GIMP',
  houdini: 'Houdini',
  marmoset: 'Marmoset Toolbag',
  marvelousdesigner: 'Marvelous Designer',
  maya: 'Maya',
  mobu: 'MotionBuilder',
  nuke: 'Nuke',
  obs: 'OBS Studio',
  openscad: 'OpenSCAD',
  openusd: 'OpenUSD',
  powerpoint: 'PowerPoint',
  premiere: 'Premiere Pro',
  renderdoc: 'RenderDoc',
  roblox: 'Roblox Studio',
  shotgrid: 'ShotGrid',
  sketchup: 'SketchUp',
  speedtree: 'SpeedTree',
  substance3d_designer: 'Substance 3D Designer',
  substance3d_painter: 'Substance 3D Painter',
  touchdesigner: 'TouchDesigner',
  unity: 'Unity',
  unreal: 'Unreal Engine',
  wwise: 'Wwise',
  zbrush: 'ZBrush',
};

function dccLabel(dccType: string): string {
  return DCC_LABELS[dccType] ?? dccType
    .replace(/[_-]+/g, ' ')
    .replace(/\b\w/g, (letter) => letter.toUpperCase());
}

export function SkillInventoryFilters({
  skills,
  status,
  dccType,
  onStatusChange,
  onDccTypeChange,
  t,
}: SkillInventoryFiltersProps) {
  const theme = useContext(ResolvedThemeContext);
  const dccTypes = Array.from(new Set(skills.flatMap(skillDccTypes))).sort((left, right) => (
    dccLabel(left).localeCompare(dccLabel(right), undefined, { sensitivity: 'base', numeric: true })
  ));
  const loadedCount = skills.filter(isSkillLoaded).length;
  const unloadedCount = skills.length - loadedCount;

  return (
    <div className="skill-inventory-filters" aria-label={t('skillPaths.filters.label')}>
      <div className="skill-inventory-filter-row" role="group" aria-label={t('skillPaths.filters.statusLabel')}>
        <span className="skill-inventory-filter-label">{t('skillPaths.filters.statusLabel')}</span>
        <FilterButton active={status === 'all'} count={skills.length} onClick={() => onStatusChange('all')}>
          {t('skillPaths.filters.all')}
        </FilterButton>
        <FilterButton active={status === 'loaded'} count={loadedCount} onClick={() => onStatusChange('loaded')}>
          {t('skillPaths.filters.loaded')}
        </FilterButton>
        <FilterButton active={status === 'unloaded'} count={unloadedCount} onClick={() => onStatusChange('unloaded')}>
          {t('skillPaths.filters.unloaded')}
        </FilterButton>
      </div>
      {dccTypes.length > 0 ? (
        <div className="skill-inventory-filter-row skill-inventory-dcc-filters" role="group" aria-label={t('skillPaths.filters.dccLabel')}>
          <span className="skill-inventory-filter-label">{t('skillPaths.filters.dccLabel')}</span>
          <FilterButton active={dccType === 'all'} onClick={() => onDccTypeChange('all')}>
            {t('skillPaths.filters.allDcc')}
          </FilterButton>
          {dccTypes.map((type) => (
            <FilterButton
              key={type}
              active={dccType === type}
              icon={resolveHostIcon(type, theme)}
              onClick={() => onDccTypeChange(type)}
            >
              {dccLabel(type)}
            </FilterButton>
          ))}
        </div>
      ) : null}
    </div>
  );
}

function FilterButton({
  active,
  count,
  icon,
  onClick,
  children,
}: {
  active: boolean;
  count?: number;
  icon?: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      className={`skill-inventory-filter${active ? ' is-active' : ''}`}
      aria-pressed={active}
      onClick={onClick}
    >
      {icon ? <img src={icon} alt="" aria-hidden="true" /> : null}
      <span>{children}</span>
      {count != null ? <strong>{count}</strong> : null}
    </button>
  );
}

export default SkillInventoryFilters;

