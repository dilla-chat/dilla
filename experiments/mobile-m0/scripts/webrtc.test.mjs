// fetch-webrtc.sh, and the refusal in m0calls and m0cargo (env.sh). Nothing is downloaded and no real cargo runs.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const scripts = fileURLToPath(new URL('.', import.meta.url));
const root = fileURLToPath(new URL('../../..', import.meta.url)).replace(/\/$/, '');

// A folder with stand-ins on the PATH: `cargo` notes that it ran, `curl` writes four bytes to the file after -o.
function setUp(t) {
  const dir = mkdtempSync(join(tmpdir(), 'm0-webrtc-test-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, 'bin');
  mkdirSync(bin);
  const tool = (name, body) => {
    writeFileSync(join(bin, name), `#!/bin/sh\n${body}\n`);
    chmodSync(join(bin, name), 0o755);
  };
  tool('cargo', `echo "$@" >> '${dir}/cargo-ran'`);
  tool('curl', 'while [ "$1" != -o ]; do shift; done; echo bad > "$2"');
  return { dir, bin };
}

function library(dir, { origin } = {}) {
  mkdirSync(join(dir, 'lib'), { recursive: true });
  mkdirSync(join(dir, 'include'), { recursive: true });
  writeFileSync(join(dir, 'lib/libwebrtc.a'), '');
  writeFileSync(join(dir, 'webrtc.ninja'), '');
  if (origin !== undefined) writeFileSync(join(dir, 'ORIGIN'), origin);
  return dir;
}

const shells = ['bash', 'zsh'].filter(s => spawnSync(s, ['-c', ':']).status === 0);

for (const shell of shells) {
  const run = ({ dir, bin }, set, command) => {
    rmSync(join(dir, 'cargo-ran'), { force: true });
    const r = spawnSync(shell, ['-c', `. "$1/env.sh"; PATH="$2:$PATH"; ${set}; ${command}`, shell, scripts, bin, dir],
      { encoding: 'utf8', env: { ...process.env, ROOT: root } });
    return { status: r.status, stderr: r.stderr, cargo: existsSync(join(dir, 'cargo-ran')) };
  };

  test(`${shell}: without a library of known origin no cargo starts`, t => {
    const s = setUp(t);
    library(join(s.dir, 'bare'));
    library(join(s.dir, 'odd'), { origin: 'origin: found somewhere\n' });
    mkdirSync(join(s.dir, 'empty'));
    const refused = [
      ['unset LK_CUSTOM_WEBRTC', /not set/],
      ['export LK_CUSTOM_WEBRTC=', /not set/],
      ['export LK_CUSTOM_WEBRTC=webrtc/linux-x64-release', /no absolute path/],
      ['export LK_CUSTOM_WEBRTC="$3/missing"', /no WebRTC library/],
      ['export LK_CUSTOM_WEBRTC="$3/empty"', /no WebRTC library/],
      ['export LK_CUSTOM_WEBRTC="$3/bare"', /no record/],
      ['export LK_CUSTOM_WEBRTC="$3/odd"', /no record/],
    ];
    for (const command of ['m0calls build -p m0-peer', 'm0cargo build -p m0-calls-ffi', 'm0cargo test -p m0-peer --features calls']) {
      for (const [set, why] of refused) {
        const r = run(s, set, command);
        assert.notEqual(r.status, 0, `${set}; ${command}`);
        assert.match(r.stderr, why);
        assert.equal(r.cargo, false, `${set}; ${command}: cargo started`);
      }
    }
  });

  test(`${shell}: with one, and for a crate that needs none, cargo starts`, t => {
    const s = setUp(t);
    library(join(s.dir, 'fetched'), { origin: 'origin: fetched\n' });
    library(join(s.dir, 'copied'), { origin: 'origin: copied, unchecked\n' });
    for (const [set, command] of [
      ['export LK_CUSTOM_WEBRTC="$3/fetched"', 'm0calls build -p m0-calls-ffi'],
      ['export LK_CUSTOM_WEBRTC="$3/copied"', 'm0calls build -p m0-calls-ffi'],
      ['unset LK_CUSTOM_WEBRTC', 'm0cargo build -p m0-core-ffi'],
    ]) {
      const r = run(s, set, command);
      assert.equal(r.status, 0, r.stderr);
      assert.equal(r.cargo, true, `${set}; ${command}`);
    }
  });
}

function fetch({ dir, bin }, ...args) {
  return spawnSync(join(scripts, 'fetch-webrtc.sh'), args,
    { encoding: 'utf8', env: { ...process.env, M0_OUT: dir, PATH: `${bin}:${process.env.PATH}` } });
}

test('a wrong digest leaves nothing behind', t => {
  const s = setUp(t);
  const r = fetch(s, 'ios-arm64');
  assert.equal(r.status, 1);
  assert.match(r.stderr, /SHA-256 mismatch/);
  assert.deepEqual(readdirSync(join(s.dir, 'webrtc')), []);
});

test('a copy is recorded as unchecked, and an existing folder stays as it is', t => {
  const s = setUp(t);
  const from = library(join(s.dir, 'from'));
  const first = fetch(s, 'linux-x64', '--copy', from);
  assert.equal(first.status, 0, first.stderr);
  const origin = join(s.dir, 'webrtc/linux-x64-release/ORIGIN');
  const record = readFileSync(origin, 'utf8');
  assert.match(record, /^name: linux-x64$/m);
  assert.match(record, /^tag: webrtc-/m);
  assert.match(record, /^sha256: none checked/m);
  assert.match(record, /^origin: copied, unchecked$/m);
  assert.match(record, /^date: \d{4}-\d\d-\d\d$/m);
  assert.equal(existsSync(join(from, 'ORIGIN')), false, 'the source is only read');

  const second = fetch(s, 'linux-x64', '--copy', from);
  assert.equal(second.status, 1);
  assert.match(second.stderr, /already exists/);
  assert.equal(readFileSync(origin, 'utf8'), record);
  assert.deepEqual(readdirSync(join(s.dir, 'webrtc')), ['linux-x64-release']);
});

test('a second run is refused and touches nothing; the next one clears what a killed run left', t => {
  const s = setUp(t);
  const out = join(s.dir, 'webrtc');
  mkdirSync(join(out, '.fetch-lock'), { recursive: true });
  mkdirSync(join(out, '.fetch.Ab12Cd'));
  mkdirSync(join(out, '.fetch.not-ours'));
  const locked = fetch(s, 'android-x64');
  assert.equal(locked.status, 1);
  assert.match(locked.stderr, /another run/);
  assert.deepEqual(readdirSync(out).sort(), ['.fetch-lock', '.fetch.Ab12Cd', '.fetch.not-ours']);

  rmSync(join(out, '.fetch-lock'), { recursive: true });
  assert.equal(fetch(s, 'android-x64').status, 1); // the stand-in curl's digest
  assert.deepEqual(readdirSync(out), ['.fetch.not-ours']);
});
