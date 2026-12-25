import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { verdict, checkFile } from './check-results.mjs';

const criteria = JSON.parse(readFileSync(new URL('../criteria.json', import.meta.url)));
const open = { id: 'a1', op: '<', limit: 1000, unit: 'ms', device: 'iphone', build: 'release', min_n: 20 };
const row = r => ({ id: 'a1', device: 'iphone', build: 'release', measured: 640, unit: 'ms', n: 20, ...r });

test('a number under the limit on the named device is GO', () => assert.equal(verdict(open, row({})), 'GO'));
test('the limit itself is not under the limit', () => assert.equal(verdict(open, row({ measured: 1000 })), 'NO-GO'));
test('an emulator never stands in for the iPhone', () => assert.equal(verdict(open, row({ device: 'android-emulator' })), 'NOT MEASURED'));
test('a debug build is no measurement', () => assert.equal(verdict(open, row({ build: 'debug' })), 'NOT MEASURED'));
test('too few runs are no measurement', () => assert.equal(verdict(open, row({ n: 19 })), 'NOT MEASURED'));
test('a missing number is no measurement', () => assert.equal(verdict(open, row({ measured: null })), 'NOT MEASURED'));
test('another unit is refused', () => assert.throws(() => verdict(open, row({ unit: 's' }))));
test('two quick medians, written as 1, are GO', () => {
  const e2 = criteria.find(c => c.id === 'e2');
  assert.equal(verdict(e2, { id: 'e2', device: 'android-phone', build: 'release', measured: 1, unit: 'ratio', n: 40 }), 'GO');
});
test('a file that hides the limits of the plan is refused', () => {
  const rows = criteria.filter(c => c.spike === 'e').map(c => `| ${c.id} | – | – | – ${c.unit} | 0 | NOT MEASURED |`).join('\n');
  assert.throws(() => checkFile('e', rows), /Limits this plan set itself/);
  assert.doesNotThrow(() => checkFile('e', `Limits this plan set itself: e2.\n\n${rows}`));
});
test('a limit of the plan has a reading', () => assert.ok(criteria.every(c => c.limit_from === 'spec' || c.reading)));
test('every spike has criteria and no id is used twice', () => {
  assert.deepEqual([...new Set(criteria.map(x => x.spike))].sort(), ['a', 'b', 'c', 'd', 'e', 'f']);
  assert.equal(new Set(criteria.map(x => x.id)).size, criteria.length);
});
