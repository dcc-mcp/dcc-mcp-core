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

const skillCollator = new Intl.Collator('en', { sensitivity: 'base', numeric: true });

export function sortSkillInventorySkills(skills: SkillRow[]): SkillRow[] {
  return [...skills].sort((left, right) =>
    Number(isSkillLoaded(right)) - Number(isSkillLoaded(left)) ||
    skillCollator.compare(left.name, right.name) ||
    skillCollator.compare(left.dcc_type, right.dcc_type)
  );
}

export function filterAndSortSkillInventory(skills: SkillRow[], filters: SkillInventoryFilterState): SkillRow[] {
  return sortSkillInventorySkills(skills.filter((skill) => skillMatchesInventoryFilters(skill, filters)));
}

