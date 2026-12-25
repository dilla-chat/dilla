import { test } from 'node:test';
import assert from 'node:assert/strict';
import { record } from './record.mjs';

const measurement = m => ({
  id: 'a1', device: 'iphone', model: 'iPhone18,1', system: 'iOS 27.2.1', simulator: false,
  build: 'release', app_build: 'abc1234', measured: 640, unit: 'ms', n: 20, ...m,
});

test('a simulator is refused', () => {
  assert.match(record(measurement({})).row, /^\| a1 \| iphone \| release \| 640 ms \| 20 \| GO \|$/);
  assert.throws(() => record(measurement({ simulator: true })), /simulator/);
  assert.throws(() => record(measurement({ simulator: undefined })), /simulator/);
});
test('a debug build is refused where release is needed', () => {
  assert.throws(() => record(measurement({ build: 'debug' })), /release/);
  assert.match(record(measurement({ id: 'a3', build: 'debug', measured: 1, unit: 'count', n: 1 })).row, /\| debug \| 1 count \| 1 \| GO \|$/);
});
test('a missing number gives the NOT MEASURED row', () => {
  assert.equal(record(measurement({ id: 'c1', measured: null, unit: 'min', n: 0 })).row, '| c1 | – | – | – min | 0 | NOT MEASURED |');
});
test('an emulator counts only where the criterion names it', () => {
  const run = { id: 'a4', device: 'android-emulator', simulator: true, measured: 1, unit: 'count', n: 1 };
  assert.match(record(measurement(run)).row, /\| GO \|$/);
  assert.throws(() => record(measurement({ ...run, id: 'a1', unit: 'ms' })), /simulator/);
});
test('a negative number is refused', () => {
  assert.throws(() => record(measurement({ id: 'f2', measured: -3, unit: 's' })), /negative/);
});
test('a row that hangs on another criterion says so', () => {
  assert.match(record(measurement({ id: 'c2', measured: 0, unit: 'count', n: 1 })).note, /c1/);
});
