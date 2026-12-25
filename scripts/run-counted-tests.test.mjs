import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT = fileURLToPath(new URL('./run-counted-tests.mjs', import.meta.url));
const HEAD = "import { describe, it } from 'node:test';\n";
const TWO = `${HEAD}describe('suite', () => { it('one', () => {}); it('two', () => {}); });\n`;

/** Runs the script over the given file texts, as an npm script named `unit` would. */
function run(count, ...texts) {
  const dir = mkdtempSync(join(tmpdir(), 'dilla-counted-test-'));
  try {
    const files = texts.map((text, i) => { const f = join(dir, `f${i}.test.mjs`); if (text !== null) writeFileSync(f, text); return f; });
    return spawnSync(process.execPath, [SCRIPT, String(count), ...files], { encoding: 'utf8', env: { ...process.env, npm_lifecycle_event: 'unit' } });
  } finally { rmSync(dir, { recursive: true, force: true }); }
}

test('the exact number of passing tests is green, over one file or more', () => {
  assert.equal(run(2, TWO).status, 0);
  assert.equal(run(4, TWO, TWO).status, 0);
});

test('one more, one fewer, a skipped or a todo test: red, with both numbers and what to edit', () => {
  for (const [what, ran, text] of [
    ['one more', 3, `${TWO}it('three', () => {});\n`],
    ['one fewer', 1, TWO.replace(" it('two', () => {});", '')],
    ['a skipped test', 1, TWO.replace("it('two'", "it.skip('two'")],
    ['a todo test', 1, TWO.replace("it('two'", "it.todo('two'")],
  ]) {
    const r = run(2, text);
    assert.equal(r.status, 1, what);
    assert.ok(r.stderr.includes(`${ran} tests ran, 2 expected`) && r.stderr.includes('edit the count in the "unit" script of package.json'), `${what}: ${r.stderr}`);
  }
});

test('a file that ran no test is named, even when the total fits', () => {
  for (const [what, text] of [['emptied', ''], ['process.exit(0) at module scope', 'process.exit(0);\n'], ['all skipped', `${HEAD}it.skip('x', () => {});\n`]]) {
    const r = run(2, TWO, text);
    assert.equal(r.status, 1, what);
    assert.match(r.stderr, /f1\.test\.mjs ran no test/, what);
  }
});

test('process.exit(0) in a test: red', () => {
  const r = run(2, TWO.replace("it('one', () => {})", "it('one', () => { process.exit(0); })"));
  assert.equal(r.status, 1);
  assert.match(r.stderr, /tests ran, 2 expected: .*edit the count/);
});

test('a failing test, a rejection after its test and a missing file: red', () => {
  assert.equal(run(2, TWO.replace("it('one', () => {})", "it('one', () => { throw new Error('no'); })")).status, 1);
  assert.equal(run(2, TWO.replace("it('one', () => {})", "it('one', () => { setTimeout(() => Promise.reject(new Error('late')), 20); })")).status, 1);
});

test('a missing test file is named, with what to edit', () => {
  const r = run(2, TWO, null);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /f1\.test\.mjs does not exist: .*beside the count in the "unit" script of package\.json/);
});

/** Calls runCountedTests itself, in a process of its own, over one file and with other limits or another node. */
function runWith(options, text) {
  const dir = mkdtempSync(join(tmpdir(), 'dilla-counted-test-'));
  try {
    const file = join(dir, 'f.test.mjs');
    writeFileSync(file, text);
    const call = `import { runCountedTests } from ${JSON.stringify(new URL('./run-counted-tests.mjs', import.meta.url).href)};\nprocess.exit(runCountedTests({ count: 2, edit: 'the count', files: [${JSON.stringify(file)}], ...${JSON.stringify(options)} }) ? 0 : 1);`;
    return spawnSync(process.execPath, ['--input-type=module', '-e', call], { encoding: 'utf8', timeout: 60_000 });
  } finally { rmSync(dir, { recursive: true, force: true }); }
}

test('a hung test, a run past its limit and a node that does not start: red, and each says so', () => {
  // The limits are generous beside what they measure: node starts within them on a busy machine.
  const hung = runWith({ testTimeoutMs: 500 }, TWO.replace("it('one', () => {})", "it('one', () => new Promise((done) => { setTimeout(done, 2000); }))"));
  assert.equal(hung.status, 1);
  assert.match(hung.stdout, /timed out after 500ms/);
  // A synchronous loop: the per-test limit cannot interrupt it. It ends by itself, so nothing is left behind.
  const loop = runWith({ runTimeoutMs: 1000 }, `${HEAD}it('one', () => { const end = Date.now() + 5000; while (Date.now() < end); });\n`);
  assert.equal(loop.status, 1);
  assert.match(loop.stderr, /the test run did not finish within 1 seconds/);
  const none = runWith({ node: join(tmpdir(), 'no-such-node') }, TWO);
  assert.equal(none.status, 1);
  assert.match(none.stderr, /the test run could not be completed: .*ENOENT/);
});

test('no count, a count of nothing or no file is refused', () => {
  for (const args of [[], ['2'], ['0', 'x.test.mjs'], ['x.test.mjs']]) {
    const r = spawnSync(process.execPath, [SCRIPT, ...args], { encoding: 'utf8' });
    assert.equal(r.status, 2, args.join(' '));
    assert.match(r.stderr, /^usage:/);
  }
});

test('the sign-in page and the protocol vectors run through it', () => {
  const root = new URL('../', import.meta.url);
  assert.match(JSON.parse(readFileSync(new URL('package.json', root), 'utf8')).scripts['test:desktop-auth'], /^node scripts\/run-counted-tests\.mjs \d+ internal\/desktopauth\/browser\/signin-page\.test\.ts$/);
  assert.match(readFileSync(new URL('packages/protocol-vectors/src/run-tests.ts', root), 'utf8'), /process\.exit\(runCountedTests\(/);
});
