import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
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

// A result file of a spike: the numberless row for each criterion, or the one given for its id.
const own = spike => criteria.filter(c => c.spike === spike);
const fileOf = (spike, rows = {}) => [
  `Limits this plan set itself: ${own(spike).filter(c => c.reading).map(c => c.id).join(', ') || 'none'}.`, '',
  ...own(spike).map(c => rows[c.id] ?? `| ${c.id} | – | – | – ${c.unit} | 0 | NOT MEASURED |`),
].join('\n');
const good = (id, measured, n) => {
  const c = criteria.find(x => x.id === id);
  return `| ${id} | ${c.device} | release | ${measured} ${c.unit} | ${n ?? c.min_n} | GO |`;
};

test('a negative number is refused', () => {
  assert.throws(() => verdict(open, row({ measured: -1 })), /negative/);
  assert.throws(() => checkFile('f', fileOf('f', { f2: good('f2', -3) })), /f2/);
});
test('k of exactly n is refused with more tries', () => {
  for (const [id, measured] of [['e1', 95], ['f1', 20]]) {
    const c = criteria.find(x => x.id === id);
    const tries = n => ({ id, device: c.device, build: 'release', measured, unit: 'count', n });
    assert.equal(verdict(c, tries(c.min_n)), 'GO');
    assert.equal(verdict(c, { ...tries(c.min_n - 1), measured: measured - 1 }), 'NOT MEASURED');
    assert.throws(() => verdict(c, tries(c.min_n + 1)), /exactly/);
  }
});
test('a call that stopped early is not clean', () => {
  for (const [length, clean] of [['c1', ['c2', 'c6', 'c7']], ['c8', ['c9', 'c13', 'c14']]]) {
    const rows = Object.fromEntries(clean.map(id => [id, good(id, 0)]));
    const short = good(length, 1).replace('GO', 'NO-GO');
    assert.throws(() => checkFile('c', fileOf('c', { ...rows, [length]: short })), new RegExp(clean.map(id => `${id}: .*${length}`).join('[^]*')));
    assert.throws(() => checkFile('c', fileOf('c', rows)), new RegExp(length));
    assert.doesNotThrow(() => checkFile('c', fileOf('c', { ...rows, [length]: good(length, 30) })));
    const bad = good(clean[0], 3).replace('GO', 'NO-GO');
    assert.doesNotThrow(() => checkFile('c', fileOf('c', { [length]: short, [clean[0]]: bad })));
  }
});
test('a wrong verdict, a second row and a missing row are refused', () => {
  assert.throws(() => checkFile('a', fileOf('a', { a1: good('a1', 1000) })), /a1: the verdict is NO-GO/);
  assert.throws(() => checkFile('a', `${fileOf('a')}\n${good('a1', 5)}`), /a1: more than one row/);
  assert.throws(() => checkFile('a', fileOf('a', { a1: '' })), /a1: no row/);
});
test('a verdict in a line that is no result row is refused', () => {
  for (const line of [good('a1', 5).replace('a1', '**a1**'), good('a1', 5).replace('a1', 'A1'), good('a1', 5).slice(2)]) {
    assert.throws(() => checkFile('a', `${fileOf('a')}\n\n${line}`), /not a result row/, line);
  }
  assert.throws(() => checkFile('a', fileOf('a', { a1: good('a1', 5).replace('GO', '**GO**') })), /a1: the verdict is GO/);
  assert.throws(() => checkFile('a', `<!--\n${fileOf('a')}\n-->`), /a1: no row/);
});
test('a decorated row, or one with a note after it, is refused', () => {
  const c7 = '| c7 | iphone | release | 900 MB | 1 | GO |';
  const lines = [
    ...['_GO_', '__GO__', '<b>GO</b>', 'GO (once)'].map(v => c7.replace('c7', '**c7**').replace('GO', v)),
    c7.replace('c7', 'C7') + ' seen |', c7 + ' seen |', c7.replace('c7', '`c7`').replace('GO', 'fine'), c7.replace('c7', 'memory'),
  ];
  for (const line of lines) assert.throws(() => checkFile('c', `${fileOf('c')}\n\n${line}`), /not a result row/, line);
  assert.doesNotThrow(() => checkFile('c', `${fileOf('c')}\n\n| Tool | Version |\n|---|---|\n| Go | Go 1.26 |\n| H264 | on |`));
});
test('only a comment a reader does not see hides a row', () => {
  const row = '| **c7** | iphone | release | 900 MB | 1 | GO |';
  const shown = [`The marker \`<!--\`.\n\n${row}\n\n\`-->\``, `\`\`\`html\n<!--\n\`\`\`\n\n${row}\n\n-->`, `A \`\` <!-- \` \`\`\n${row}\n-->`,
    `\`\`\`sh\n# Not the verdict\n\`\`\`\n${row}`];
  for (const text of shown) assert.throws(() => checkFile('c', `${fileOf('c')}\n\n${text}`), /not a result row/, text);
  assert.throws(() => checkFile('c', `${fileOf('c')}\n\n<!-- open\n${row}`), /comment/);
  assert.doesNotThrow(() => checkFile('c', `${fileOf('c')}\n\nA \`word\`. <!-- ${row}\n${row} -->\n`));
});
test('more passes than tries are refused', () => {
  assert.throws(() => checkFile('f', fileOf('f', { f1: good('f1', 21) })), /f1: 21 of 20/);
  assert.throws(() => checkFile('e', fileOf('e', { e1: good('e1', 150) })), /e1: 150 of 100/);
});
test('a number that is no measurement stands only under "Not the verdict"', () => {
  const emulator = '| a1 | android-emulator | release | 90 ms | 20 | NOT MEASURED |';
  assert.throws(() => checkFile('a', fileOf('a', { a1: emulator })), /Not the verdict/);
  assert.doesNotThrow(() => checkFile('a', `${fileOf('a')}\n\n## Not the verdict\n\n${emulator}\n`));
  assert.throws(() => checkFile('a', `${fileOf('a')}\n\n## Not the verdict\n\n## More\n\n${emulator}\n`), /a1/);
});
test('the command answers with its exit code', () => {
  const run = (...args) => spawnSync(process.execPath, [fileURLToPath(new URL('./check-results.mjs', import.meta.url)), ...args]).status;
  assert.equal(run(), 2);
  assert.equal(run('/nowhere/a.md'), 2);
  assert.equal(run(fileURLToPath(new URL('../criteria.json', import.meta.url))), 1);
});
