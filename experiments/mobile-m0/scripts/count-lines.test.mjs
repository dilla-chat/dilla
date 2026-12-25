// Run: node --test count-lines.test.mjs
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { areaLines, digest, freeze, project, ranges, summary, thawed, withoutTests } from './count-lines.mjs';
import { record } from './record.mjs';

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

test('the_range_moves_one_share_at_a_time', () => {
  const lines = { desktop: { sync: 1000, gateway: 100, search: 0, music: 0 } };
  // sync 300/0.4 to 300/0.6, gateway 100/0.9 to 100/1: a share is never over 1.
  const { single, together } = ranges(areas, lines, spike);
  assert.deepEqual(single, { low: 600, point: 700, high: 850, worst: 'sync' });
  assert.deepEqual(together, { low: 600, high: 861 });
});

test('only_a_share_of_a_tenth_or_less_is_halved', () => {
  // One area of 1,000 lines, 60 written: the high end is 60 / the lower share.
  const high = covers => ranges([area('sync', true, covers)], { desktop: { sync: 1000 } }, { sync: 60 }).single.high;
  assert.deepEqual([0.2, 0.15, 0.1, 0.06].map(high), [600, 1200, 1200, 2000]);
});

const app = { device: 'linux', model: 'm', system: 's', simulator: false, build: 'release', app_build: 'a' };
const two = [area('sync', true, 0.5), area('gateway', true, 0.5)];
const twoLines = { desktop: { sync: 30_000, gateway: 30_000 } };

test('over_the_limit_only_with_all_shares_at_once_is_go', () => {
  // As set 30,000. One share down: 7,500/0.4 + 15,000 = 33,750. Both: 37,500.
  const { text, measurement } = summary('swift', two, twoLines, { sync: 7500, gateway: 7500 });
  assert.match(record({ ...app, ...measurement }).row, /^\| b4 .* 33750 lines \| 1 \| GO \|$/);
  assert.match(text, /33750/);
  assert.match(text, /compounded worst case.*37500/);
});

test('over_the_limit_with_the_worst_single_share_is_no_go', () => {
  // As set 32,000. One share down: 8,000/0.4 + 16,000 = 36,000.
  const { measurement } = summary('kotlin', two, twoLines, { sync: 8000, gateway: 8000 });
  assert.match(record({ ...app, ...measurement }).row, /^\| b5 .* 36000 lines \| 1 \| NO-GO \|$/);
});

const frozen = { areas, sha256: digest(areas) };
const edit = (name, change) => areas.map(a => (a.area === name ? { ...a, ...change } : a));
const entry = change => ({ date: '2026-12-25', area: 'sync', reason: 'why', ...change });

test('a_share_that_went_up_is_refused', () => {
  assert.throws(() => thawed(frozen, { areas: edit('sync', { spike_covers: 0.6 }), changes: [] }), /no entry/);
  const up = entry({ field: 'spike_covers', from: 0.5, to: 0.6 });
  assert.throws(() => thawed(frozen, { areas: edit('sync', { spike_covers: 0.6 }), changes: [up] }), /went up/);
});

test('a_change_needs_an_entry_with_a_date_and_a_reason', () => {
  const down = entry({ field: 'spike_covers', from: 0.5, to: 0.4 });
  const now = edit('sync', { spike_covers: 0.4 });
  assert.doesNotThrow(() => thawed(frozen, { areas, changes: [] }));
  assert.doesNotThrow(() => thawed(frozen, { areas: now, changes: [down] }));
  assert.doesNotThrow(() => thawed(frozen, { areas: edit('sync', { counted: false }), changes: [entry({ field: 'counted', from: true, to: false })] }));
  assert.throws(() => thawed(frozen, { areas: now, changes: [] }), /no entry/);
  assert.throws(() => thawed(frozen, { areas: now, changes: [{ ...down, reason: '' }] }), /reason/);
  assert.throws(() => thawed(frozen, { areas: now, changes: [{ ...down, date: undefined }] }), /date/);
  assert.throws(() => thawed(frozen, { areas: now, changes: [{ ...down, from: 0.6 }] }), /does not fit/);
  assert.throws(() => thawed(frozen, { areas, changes: [down] }), /no entry/);
  for (const change of [{ v1: false }, { counted: false }, { desktop_paths: ['x.rs'] }]) {
    assert.throws(() => thawed(frozen, { areas: edit('sync', change), changes: [] }), /no entry/);
  }
  assert.throws(() => thawed(frozen, { areas: areas.slice(1), changes: [] }), /no entry/);
  assert.throws(() => thawed(frozen, { areas: [...areas, area('new', true, 0)], changes: [] }), /no entry/);
});

test('a_share_is_not_set_to_0_while_the_client_has_lines_there', () => {
  const list = { areas: edit('sync', { spike_covers: 0 }), changes: [entry({ field: 'spike_covers', from: 0.5, to: 0 })] };
  assert.doesNotThrow(() => thawed(frozen, list, { gateway: 100 }));
  assert.throws(() => thawed(frozen, list, { sync: 1, gateway: 100 }), /has 1 lines/);
});

test('the_frozen_hash_is_printed', () => {
  const out = execFileSync(process.execPath, [fileURLToPath(new URL('count-lines.mjs', import.meta.url))], { encoding: 'utf8' });
  assert.ok(out.includes(freeze().sha256));
});

test('an_edited_frozen_copy_is_refused', () => {
  const raised = edit('sync', { spike_covers: 0.9 });
  assert.throws(() => thawed({ ...frozen, areas: raised }, { areas: raised, changes: [] }), /SHA-256/);
});

test('the_list_in_the_tree_fits_its_freeze', () => {
  const now = JSON.parse(readFileSync(new URL('../v1-areas.json', import.meta.url), 'utf8'));
  assert.doesNotThrow(() => thawed(freeze(), now));
  for (const a of now.areas) if (a.counted === false) assert.ok(a.why_not, a.area);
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
