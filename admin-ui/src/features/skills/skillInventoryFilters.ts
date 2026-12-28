import type { SkillRow } from '../../admin-types';

export type SkillInventoryStatusFilter = 'all' | 'loaded' | 'unloaded';

export type SkillInventoryFilterState = {
  status: SkillInventoryStatusFilter;
  dccType: string;
};

export function skillDccTypes(skill: SkillRow): string[] {
  return Array.from(new Set([
    ...skill.dcc_types,
    ...skill.catalog_dcc_types,
    skill.dcc_type,
  ].map((value) => value.trim()).filter(Boolean)));
}

export function isSkillLoaded(skill: SkillRow): boolean {
  return skill.load_state === 'loaded' || skill.load_state === 'partial';
}

export function skillMatchesInventoryFilters(skill: SkillRow, filters: SkillInventoryFilterState): boolean {
  if (filters.status === 'loaded' && !isSkillLoaded(skill)) return false;
  if (filters.status === 'unloaded' && isSkillLoaded(skill)) return false;
  if (filters.dccType !== 'all' && !skillDccTypes(skill).includes(filters.dccType)) return false;
  return true;
}

function loadRank(skill: SkillRow): number {
  if (skill.load_state === 'loaded') return 0;
  if (skill.load_state === 'partial') return 1;
  if (skill.load_state === 'unloaded' || skill.load_state === 'catalog_only') return 2;
  return 3;
}

export function sortSkillInventorySkills(skills: SkillRow[]): SkillRow[] {
  return [...skills].sort((left, right) => {
    const rank = loadRank(left) - loadRank(right);
    if (rank !== 0) return rank;

    const name = left.name.localeCompare(right.name, undefined, { sensitivity: 'base', numeric: true });
    if (name !== 0) return name;

    return left.dcc_type.localeCompare(right.dcc_type, undefined, { sensitivity: 'base', numeric: true });
  });
}

export function filterAndSortSkillInventory(skills: SkillRow[], filters: SkillInventoryFilterState): SkillRow[] {
  return sortSkillInventorySkills(skills.filter((skill) => skillMatchesInventoryFilters(skill, filters)));
}

