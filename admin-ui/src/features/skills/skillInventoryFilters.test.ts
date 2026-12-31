import { describe, expect, it } from 'vitest';
import { normalizeSkillRow } from '../../admin-types';
import {
  filterAndSortSkillInventory,
  isSkillLoaded,
  skillDccTypes,
  skillMatchesInventoryFilters,
  type SkillInventoryStatusFilter,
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

  it('sorts names naturally within the same two groups as the load filters', () => {
    const rows = [
      normalizeSkillRow({ name: 'Tool10', load_state: 'loaded' }),
      normalizeSkillRow({ name: 'A10', load_state: 'unloaded' }),
      normalizeSkillRow({ name: 'tool2', load_state: 'partial' }),
      normalizeSkillRow({ name: 'a2', load_state: 'catalog_only' }),
      normalizeSkillRow({ name: 'zebra', load_state: 'loaded' }),
      normalizeSkillRow({ name: 'A1', load_state: 'unknown' }),
    ];
    const names = (status: SkillInventoryStatusFilter) =>
      filterAndSortSkillInventory(rows, { status, dccType: 'all' }).map((skill) => skill.name);

    const loaded = ['tool2', 'Tool10', 'zebra'];
    const unloaded = ['A1', 'a2', 'A10'];
    expect(names('all')).toEqual([...loaded, ...unloaded]);
    expect(names('loaded')).toEqual(loaded);
    expect(names('unloaded')).toEqual(unloaded);
  });

  it('breaks ties by DCC and keeps equivalent names in their original order', () => {
    const rows = [
      normalizeSkillRow({ name: 'shared', dcc_type: 'maya', loaded: true }),
      normalizeSkillRow({ name: 'SHARED', dcc_type: 'blender', loaded: true }),
      normalizeSkillRow({ name: 'Shared', dcc_type: 'blender', loaded: true }),
    ];
    expect(filterAndSortSkillInventory(rows, { status: 'all', dccType: 'all' }))
      .toEqual([rows[1], rows[2], rows[0]]);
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

