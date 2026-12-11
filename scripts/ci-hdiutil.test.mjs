import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const script = join(dirname(fileURLToPath(import.meta.url)), 'ci-hdiutil.sh');
const EAGAIN = 'hdiutil: attach failed - Resource temporarily unavailable';

/**
 * A fake hdiutil on PATH that answers each call with the next of `answers` ([exit code, output]; past the end, success)
 * and records every call's arguments.
 */
function runner(answers) {
  const root = mkdtempSync(join(tmpdir(), 'dilla-hdiutil-test-'));
  answers.forEach(([code, out], n) => writeFileSync(join(root, `answer-${n}`), `${code}\n${out}\n`));
  writeFileSync(join(root, 'hdiutil'), `#!/usr/bin/env bash
echo "$*" >> "${root}/calls"
n=$(( $(wc -l < "${root}/calls") - 1 ))
f="${root}/answer-$n"
if [ -f "$f" ]; then code=$(head -n 1 "$f"); tail -n +2 "$f" >&2; exit "$code"; fi
echo "/dev/disk4s1  ${root}/mnt"
`);
  chmodSync(join(root, 'hdiutil'), 0o755);
  const run = (...args) => {
    const result = spawnSync('bash', [script, ...args], {
      encoding: 'utf8',
      env: { PATH: `${root}:${process.env.PATH}`, DILLA_HDIUTIL_WAIT: '0' },
    });
    const calls = existsSync(join(root, 'calls')) ? readFileSync(join(root, 'calls'), 'utf8').trim().split('\n') : [];
    return { ...result, calls };
  };
  return { run, dispose: () => rmSync(root, { recursive: true, force: true }) };
}

const ATTACH = 'attach -nobrowse -readonly -mountpoint /tmp/dmg /tmp/dilla.dmg';

test('an attach answered "Resource temporarily unavailable" is tried again until it mounts (run 48794135767)', () => {
  const r = runner([[1, EAGAIN], [1, EAGAIN]]);
  try {
    const result = r.run('attach', '/tmp/dmg', '/tmp/dilla.dmg');
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(result.calls, [ATTACH, ATTACH, ATTACH]);
    assert.match(result.stderr, /transient answer \(try 1 of 5\)/);
    assert.match(result.stdout, /\/dev\/disk4s1/);
  } finally { r.dispose(); }
});

test('an attach that stays unavailable fails after five tries with hdiutil\'s own code', () => {
  const r = runner(Array.from({ length: 6 }, () => [1, EAGAIN]));
  try {
    const result = r.run('attach', '/tmp/dmg', '/tmp/dilla.dmg');
    assert.equal(result.status, 1);
    assert.equal(result.calls.length, 5);
    assert.match(result.stderr, /Resource temporarily unavailable/);
  } finally { r.dispose(); }
});

test('any other attach failure is the answer at once (a broken image is never retried)', () => {
  const r = runner([[1, 'hdiutil: attach failed - image not recognized']]);
  try {
    const result = r.run('attach', '/tmp/dmg', '/tmp/dilla.dmg');
    assert.equal(result.status, 1);
    assert.deepEqual(result.calls, [ATTACH]);
    assert.match(result.stderr, /image not recognized/);
  } finally { r.dispose(); }
});

test('a busy detach is tried again, then forced once the tries are spent', () => {
  const busy = 'hdiutil: couldn\'t unmount "disk4" - Resource busy';
  const again = runner([[16, busy]]);
  try {
    const result = again.run('detach', '/tmp/dmg');
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(result.calls, ['detach /tmp/dmg', 'detach /tmp/dmg']);
  } finally { again.dispose(); }
  const forced = runner(Array.from({ length: 5 }, () => [16, busy]));
  try {
    const result = forced.run('detach', '/tmp/dmg');
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(result.calls, [...Array(5).fill('detach /tmp/dmg'), 'detach -force /tmp/dmg']);
  } finally { forced.dispose(); }
});

test('a wrong argument count is a usage error that never runs hdiutil', () => {
  const r = runner([]);
  try {
    for (const args of [[], ['attach', '/tmp/dmg'], ['detach'], ['mount', '/tmp/dmg']]) {
      const result = r.run(...args);
      assert.equal(result.status, 2, args.join(' '));
      assert.match(result.stderr, /usage:/);
    }
    assert.deepEqual(r.run('attach', '/tmp/dmg').calls, []);
  } finally { r.dispose(); }
});
