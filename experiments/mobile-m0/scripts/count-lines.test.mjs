// Run: node --test count-lines.test.mjs
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { project } from './count-lines.mjs';

const area = (name, v1, covers) => ({ area: name, v1, spike_covers: covers });
const areas = [area('sync', true, 0.5), area('gateway', true, 1), area('search', true, 0), area('music', false, 0)];
const spike = { sync: 300, gateway: 100 };

test('an_area_left_out_of_v1_adds_nothing', () => {
  const lines = { sync: 1000, gateway: 100, search: 200, music: 0 };
  // sync 300/0.5, gateway 100/1, and search 200 at the median of r = 0.6 and r = 1.
  assert.equal(project(areas, { desktop: lines }, spike).number, 600 + 100 + 160);
  assert.equal(project(areas, { desktop: { ...lines, music: 50_000 } }, spike).number, 600 + 100 + 160);
});

test('the_higher_projection_wins', () => {
  const small = { sync: 1000, gateway: 100, search: 200, music: 0 };
  const large = { sync: 1000, gateway: 100, search: 5000, music: 0 };
  for (const yardsticks of [{ desktop: small, browser: large }, { desktop: large, browser: small }]) {
    const { number, projections } = project(areas, yardsticks, spike);
    assert.deepEqual(Object.values(projections).sort((a, b) => a - b), [860, 4700]);
    assert.equal(number, 4700);
  }
});
