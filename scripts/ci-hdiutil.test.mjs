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
      env: { PATH: `${root}:${process.env.PATH}`, DILLA_HDIUTIL_WAIT: '0', DILLA_HDIUTIL_CREATE_WAIT: '0' },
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
    for (const args of [[], ['attach', '/tmp/dmg'], ['detach'], ['create'], ['mount', '/tmp/dmg']]) {
      const result = r.run(...args);
      assert.equal(result.status, 2, args.join(' '));
      assert.match(result.stderr, /usage:/);
    }
    assert.deepEqual(r.run('attach', '/tmp/dmg').calls, []);
  } finally { r.dispose(); }
});

const CREATE = ['create', '-volname', 'Dilla', '-srcfolder', '/tmp/dmgroot', '-ov', '-format', 'ULFO'];
const BUSY = 'hdiutil: create failed - Resource busy';

/**
 * `body` with the path of an image in a directory of its own (the helper removes a partial image before each new try:
 * a shared path such as /tmp/dilla.dmg could be another run's), and a neighbour file that must survive; both go after.
 */
function withImage(body) {
  const dir = mkdtempSync(join(tmpdir(), 'dilla-hdiutil-dmg-'));
  const neighbour = join(dir, 'other.dmg');
  writeFileSync(neighbour, 'not ours');
  try {
    body(join(dir, 'dilla.dmg'));
    assert.ok(existsSync(neighbour), 'only the named image is ever removed');
  } finally { rmSync(dir, { recursive: true, force: true }); }
}

test('a create answered "Resource busy" is tried again, its partial image removed first (PR #342)', () => {
  const r = runner([[1, BUSY], [1, BUSY]]);
  try {
    withImage((dmg) => {
      writeFileSync(dmg, 'partial');
      const result = r.run(...CREATE, dmg);
      assert.equal(result.status, 0, result.stderr);
      assert.deepEqual(result.calls, Array(3).fill(`${CREATE.join(' ')} ${dmg}`));
      assert.match(result.stderr, /hdiutil create failed with a transient answer \(try 1 of 4\)/);
      assert.match(result.stderr, /\(try 2 of 4\)/);
      assert.ok(!existsSync(dmg), 'the partial image went before the next try');
    });
  } finally { r.dispose(); }
});

test('a create that stays busy fails after four tries; any other create failure is the answer at once', () => {
  const busy = runner(Array.from({ length: 5 }, () => [1, BUSY]));
  try {
    withImage((dmg) => {
      const result = busy.run(...CREATE, dmg);
      assert.equal(result.status, 1);
      assert.equal(result.calls.length, 4);
    });
  } finally { busy.dispose(); }
  // "Resource temporarily unavailable" is an attach's transient, not a create's: only "Resource busy" is tried again.
  for (const other of ['hdiutil: create failed - No space left on device', EAGAIN.replace('attach', 'create')]) {
    const r = runner([[1, other]]);
    try {
      withImage((dmg) => {
        const result = r.run(...CREATE, dmg);
        assert.equal(result.status, 1, other);
        assert.equal(result.calls.length, 1, other);
        assert.ok(result.stderr.includes(other.split(' - ')[1]), result.stderr);
      });
    } finally { r.dispose(); }
  }
});
