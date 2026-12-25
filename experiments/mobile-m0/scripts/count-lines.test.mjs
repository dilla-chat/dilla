// Run: node --test count-lines.test.mjs
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { areaLines, project, range, thaws, withoutTests } from './count-lines.mjs';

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

test('an_area_measured_elsewhere_adds_nothing', () => {
  const calls = { ...area('calls', true, 0), counted: false };
  const lines = { sync: 1000, gateway: 100, search: 200, music: 0, calls: 50_000 };
  const { number, share } = project([...areas, calls], { desktop: lines }, spike);
  assert.equal(number, 860);
  assert.equal(share.desktop, 600 / 1300);
});

test('the_range_moves_every_share_by_a_tenth', () => {
  const lines = { desktop: { sync: 1000, gateway: 100, search: 0, music: 0 } };
  // sync 300/0.4 to 300/0.6, gateway 100/0.9 to 100/1: a share is never over 1.
  const { low, point, high } = range(areas, lines, spike);
  assert.deepEqual([low, point, high], [600, 700, 861]);
});

test('a_share_that_went_up_is_refused', () => {
  const list = covers => areas.map(a => (a.area === 'sync' ? { ...a, spike_covers: covers } : a));
  assert.deepEqual(thaws(areas, areas), []);
  assert.deepEqual(thaws(areas, list(0.4)), [{ area: 'sync', from: 0.5, to: 0.4 }]);
  assert.throws(() => thaws(areas, list(0.6)), /went up/);
});

test('nothing_but_a_share_may_change_in_the_frozen_list', () => {
  assert.throws(() => thaws(areas, areas.slice(1)), /frozen/);
  assert.throws(() => thaws(areas, [...areas, area('new', true, 0)]), /frozen/);
  assert.throws(() => thaws(areas, areas.map(a => ({ ...a, v1: false }))), /frozen/);
  assert.throws(() => thaws(areas, areas.map(a => ({ ...a, counted: false }))), /frozen/);
  assert.throws(() => thaws(areas, areas.map(a => ({ ...a, desktop_paths: ['x.rs'] }))), /frozen/);
});

test('a_marker_holds_until_the_next_and_none_is_counted_apart', () => {
  const source = '// area: sync\nlet a = 1\n\n  // area: none\nlet b = 2\n// area: gateway\nlet c = 3';
  assert.deepEqual(areaLines('A.swift', source), { sync: 3, none: 2, gateway: 2 });
  assert.throws(() => areaLines('A.swift', 'let a = 1\n// area: sync\n'), /does not start/);
});

test('a_test_module_is_left_out_of_rust', () => {
  const source = ['fn a() {}', '#[cfg(test)]', '#[allow(x)]', 'mod tests {', '    fn b() {}', '}', 'fn c() {}', '#[cfg(test)]', 'use d;'];
  assert.deepEqual(withoutTests(source), ['fn a() {}', 'fn c() {}', '#[cfg(test)]', 'use d;']);
  assert.throws(() => withoutTests(source.slice(0, 5)), /does not end/);
});
