import { describe, expect, it } from 'vitest';
import { normalizeSkillRow } from '../../admin-types';
import {
  filterAndSortSkillInventory,
  isSkillLoaded,
  skillDccTypes,
  skillMatchesInventoryFilters,
} from './skillInventoryFilters';

const skills = [
  normalizeSkillRow({ name: 'zeta', dcc_type: 'maya', load_state: 'unloaded' }),
  normalizeSkillRow({ name: 'alpha', dcc_type: '3dsmax', load_state: 'loaded' }),
  normalizeSkillRow({ name: 'beta', dcc_types: ['maya', 'blender'], load_state: 'partial' }),
  normalizeSkillRow({ name: 'gamma', dcc_type: 'blender', load_state: 'catalog_only' }),
];

describe('skill inventory filters', () => {
  it('treats loaded and partial skills as active', () => {
    expect(isSkillLoaded(skills[1])).toBe(true);
    expect(isSkillLoaded(skills[2])).toBe(true);
    expect(isSkillLoaded(skills[0])).toBe(false);
  });

  it('sorts all skills with active entries first and then alphabetically', () => {
    expect(filterAndSortSkillInventory(skills, { status: 'all', dccType: 'all' }).map((skill) => skill.name))
      .toEqual(['alpha', 'beta', 'gamma', 'zeta']);
  });

  it('filters by load state and any DCC scope', () => {
    expect(filterAndSortSkillInventory(skills, { status: 'loaded', dccType: 'maya' }).map((skill) => skill.name))
      .toEqual(['beta']);
    expect(filterAndSortSkillInventory(skills, { status: 'unloaded', dccType: 'blender' }).map((skill) => skill.name))
      .toEqual(['gamma']);
  });

  it('deduplicates DCC scope values for shared skills', () => {
    expect(skillDccTypes(skills[2])).toEqual(['maya', 'blender']);
    expect(skillMatchesInventoryFilters(skills[2], { status: 'all', dccType: 'blender' })).toBe(true);
  });
});

