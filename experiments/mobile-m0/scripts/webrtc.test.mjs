// fetch-webrtc.sh, the refusal in m0calls and m0cargo (env.sh), and JNI_OnLoad in the built Android libraries. Nothing is
// downloaded or built: `cargo` is a stand-in, but for one test that asks the real one for the dependency tree.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import {
  chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync,
} from 'node:fs';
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

function library(dir, origin) {
  mkdirSync(join(dir, 'lib'), { recursive: true });
  mkdirSync(join(dir, 'include'), { recursive: true });
  writeFileSync(join(dir, 'lib/libwebrtc.a'), '');
  writeFileSync(join(dir, 'webrtc.ninja'), '');
  if (origin !== undefined) writeFileSync(join(dir, 'ORIGIN'), origin);
  return dir;
}

function fetch({ dir, bin }, ...args) {
  return spawnSync(join(scripts, 'fetch-webrtc.sh'), args,
    { encoding: 'utf8', env: { ...process.env, M0_OUT: dir, PATH: `${bin}:${process.env.PATH}` } });
}

// The two records fetch-webrtc.sh writes. The pins come from its own output: they stand nowhere else.
function records(s) {
  const r = fetch(s, 'linux-x64', '--copy', library(join(s.dir, 'from')));
  assert.equal(r.status, 0, r.stderr);
  const copied = readFileSync(join(s.dir, 'webrtc/linux-x64-release/ORIGIN'), 'utf8');
  const fetched = copied.replace(/none checked; the archive's is ([0-9a-f]{64})/, '$1, 4 bytes').replace(/^origin: .*$/m, 'origin: fetched');
  assert.notEqual(copied, fetched);
  return { copied, fetched };
}

const shells = ['bash', 'zsh'].filter(s => spawnSync(s, ['-c', ':']).status === 0);
const NO_LIBRARY = 'export LK_CUSTOM_WEBRTC="$3/missing/linux-x64-release"';

function run(shell, { dir, bin }, set, command) {
  rmSync(join(dir, 'cargo-ran'), { force: true });
  const r = spawnSync(shell, ['-c', `. "$1/env.sh"; PATH="$2:$PATH"; ${set}; ${command}`, shell, scripts, bin, dir],
    { encoding: 'utf8', env: { ...process.env, M0_OUT: dir } });
  return { status: r.status, stderr: r.stderr, cargo: existsSync(join(dir, 'cargo-ran')) };
}

for (const shell of shells) {
  test(`${shell}: without a library whose record matches the pins no cargo starts`, t => {
    const s = setUp(t);
    const { fetched } = records(s);
    const wrong = {
      bare: undefined,
      odd: 'origin: fetched\n',
      tag: fetched.replace(/^tag: .*$/m, 'tag: webrtc-0000000'),
      archive: fetched.replace(/^archive: .*$/m, 'archive: webrtc-linux-arm64-release.zip'),
      digest: fetched.replace(/^sha256: [0-9a-f]{4}/m, 'sha256: 0000'),
      claim: fetched.replace(/^origin: .*$/m, 'origin: copied, unchecked'),
    };
    const refused = [
      ['unset LK_CUSTOM_WEBRTC', /not set/],
      ['export LK_CUSTOM_WEBRTC=', /not set/],
      ['export LK_CUSTOM_WEBRTC=webrtc/linux-x64-release', /no absolute path/],
      [NO_LIBRARY, /no WebRTC library/],
    ];
    for (const [name, origin] of Object.entries(wrong)) {
      library(join(s.dir, name, 'linux-x64-release'), origin);
      refused.push([`export LK_CUSTOM_WEBRTC="$3/${name}/linux-x64-release"`, /record/]);
    }
    library(join(s.dir, 'other/android-arm64-release'), fetched);
    refused.push(['export LK_CUSTOM_WEBRTC="$3/other/android-arm64-release"', /record/]);
    for (const [set, why] of refused) {
      const r = run(shell, s, set, 'm0calls build -p m0-peer');
      assert.notEqual(r.status, 0, set);
      assert.match(r.stderr, why, set);
      assert.equal(r.cargo, false, `${set}: cargo started`);
    }
  });

  test(`${shell}: m0cargo without a library refuses all it does not know to be free of the engine`, t => {
    const s = setUp(t);
    for (const command of [
      'build', 'test', 'test --workspace', 'test --all', 'clippy --all-targets', 'build --all-features',
      'build -p m0-calls-ffi', 'build --package m0-calls-ffi', 'build --package=m0-calls-ffi', 'build -pm0-calls-ffi',
      'build -p dilla-media', 'build -p new-crate', "build -p 'm0-*'", 'build -p',
      'build -p m0-seed -p m0-calls-ffi', 'build -p m0-seed -qp m0-calls-ffi',
      'test -p m0-seed --workspace', 'test -p m0-seed --all', 'build -p m0-peer --all-features',
      'build -p m0-peer --features calls', 'build -p m0-peer --features=calls', 'build -p m0-peer -F calls',
      'build -p m0-peer -Fcalls', 'build -p m0-peer --features selftest,calls', "build -p m0-peer --features 'selftest calls'",
      'build -p m0-peer --features m0-peer/calls', 'build -p m0-seed --config x', 'test -- -p m0-seed', 'odd -p m0-seed',
    ]) {
      const r = run(shell, s, NO_LIBRARY, `m0cargo ${command}`);
      assert.notEqual(r.status, 0, command);
      assert.equal(r.cargo, false, `${command}: cargo started`);
      assert.match(r.stderr, /no WebRTC library/, command);
    }
  });

  test(`${shell}: m0cargo starts cargo without a library for the crates that need none`, t => {
    const s = setUp(t);
    for (const command of [
      'build -p m0-seed', 'build -p m0-core-ffi', 'test -p m0-peer --test ledger', 'build -p m0-peer --release',
      'test -p m0-core-ffi --features panic-test', 'test -p m0-core-ffi --features selftest,panic-test --all-targets',
      'check -p m0-core-ffi -p uniffi-bindgen -p m0-seed -p m0-peer -p m0-rounds', 'build --package=m0-seed -vv -j4',
      'run -p m0-seed --release -- measure --all-features -p m0-calls-ffi', 'metadata', 'tree --workspace', '--version',
    ]) {
      const r = run(shell, s, NO_LIBRARY, `m0cargo ${command}`);
      assert.equal(r.status, 0, `${command}: ${r.stderr}`);
      assert.equal(r.cargo, true, command);
    }
  });

  test(`${shell}: with a library whose record matches, cargo starts`, t => {
    const s = setUp(t);
    const { copied, fetched } = records(s);
    library(join(s.dir, 'fetched/linux-x64-release'), fetched);
    library(join(s.dir, 'copied/linux-x64-release'), copied);
    for (const kind of ['fetched', 'copied']) {
      for (const command of ['m0calls build -p m0-calls-ffi', 'm0cargo build --workspace']) {
        const r = run(shell, s, `export LK_CUSTOM_WEBRTC="$3/${kind}/linux-x64-release"`, command);
        assert.equal(r.status, 0, r.stderr);
        assert.equal(r.cargo, true, command);
      }
    }
  });
}

test('no crate or feature on the lists of env.sh reaches the engine', () => {
  const env = readFileSync(join(scripts, 'env.sh'), 'utf8');
  const list = name => new RegExp(`^${name}='(.*)'$`, 'm').exec(env)[1].split(' ');
  const manifest = join(scripts, '../Cargo.toml');
  const tree = (...args) => {
    const r = spawnSync('cargo', ['tree', '--manifest-path', manifest, '--locked', '--offline', '--target', 'all',
      '-e', 'normal,build,dev', '--prefix', 'none', ...args], { encoding: 'utf8', cwd: root });
    assert.equal(r.status, 0, r.stderr);
    return /^(webrtc-sys|webrtc-sys-build|libwebrtc|livekit|dilla-media) /m.test(r.stdout);
  };
  const features = list('m0_free_features');
  for (const crate of list('m0_free_crates')) {
    const own = /^\[features\]\n((?:(?!\[[a-z]).*\n)*)/m.exec(readFileSync(join(scripts, '../crates', crate, 'Cargo.toml'), 'utf8'))?.[1] ?? '';
    const on = features.filter(f => new RegExp(`^${f} =`, 'm').test(own));
    assert.equal(tree('-p', crate, ...on.flatMap(f => ['--features', f])), false, crate);
  }
  assert.equal(tree('-p', 'm0-calls-ffi'), true, 'the control: this one reaches it');
  assert.equal(tree('-p', 'm0-peer', '--features', 'calls'), true, 'and this one, with calls');
});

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

test('a copy of a linked folder is a folder of its own', t => {
  const s = setUp(t);
  const from = library(join(s.dir, 'from'));
  symlinkSync(from, join(s.dir, 'link'));
  const r = fetch(s, 'linux-x64', '--copy', join(s.dir, 'link'));
  assert.equal(r.status, 0, r.stderr);
  assert.equal(existsSync(join(from, 'ORIGIN')), false, 'the source is only read');
  rmSync(from, { recursive: true });
  assert.ok(existsSync(join(s.dir, 'webrtc/linux-x64-release/lib/libwebrtc.a')));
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

// JNI_OnLoad replaces the one in LiveKit's library, so it has to take that one's steps. Arm64 calls them directly, x86_64
// through a table whose relocations hold their addresses.
for (const cpu of ['aarch64', 'x86_64']) {
  test(`${cpu}: the built library's JNI_OnLoad starts SSL and registers Android's certificate check`, t => {
    const { M0_OUT, ANDROID_HOME } = process.env;
    const so = `${M0_OUT}/cargo/${cpu}-linux-android/release/libm0_calls_ffi.so`;
    const source = join(scripts, '../crates/m0-calls-ffi/src/android.rs');
    if (!M0_OUT || !ANDROID_HOME) return t.skip('source env.sh first');
    if (!existsSync(so)) return t.skip(`not built: ${so}`);
    if (statSync(so).mtimeMs < statSync(source).mtimeMs) return t.skip(`older than android.rs, build it again: ${so}`);
    const host = process.platform === 'darwin' ? 'darwin' : 'linux';
    const llvm = (tool, ...args) => {
      const r = spawnSync(`${ANDROID_HOME}/ndk/28.2.13676358/toolchains/llvm/prebuilt/${host}-x86_64/bin/llvm-${tool}`, [...args, so],
        { encoding: 'utf8', maxBuffer: 2 ** 30 });
      assert.equal(r.status, 0, r.stderr);
      return r.stdout;
    };
    const symbols = new Map([...llvm('nm').matchAll(/^([0-9a-f]+) \w (\S+)$/gm)].map(m => [m[2], BigInt(`0x${m[1]}`)]));
    const table = new Map([...llvm('readelf', '-rW').matchAll(/^([0-9a-f]+) .*_RELATIVE +([0-9a-f]+)$/gm)]
      .map(m => [BigInt(`0x${m[1]}`), BigInt(`0x${m[2]}`)]));
    const code = llvm('objdump', '-d', '--no-show-raw-insn', '--disassemble-symbols=JNI_OnLoad');
    const called = new Set([...code.matchAll(/\b(?:bl|callq?)\s.*?(0x[0-9a-f]+)(?: <|$)/gm)]
      .flatMap(m => { const at = BigInt(m[1]); return [at, table.get(at)]; }));
    const calls = name => symbols.has(name) && called.has(symbols.get(name));
    assert.ok(calls('_ZN6webrtc13InitializeSSLEv'), 'InitializeSSL');
    assert.ok([...symbols.keys()].some(n => n.startsWith('_ZN6webrtc37SetPlatformCertificateVerifierFactoryE') && calls(n)),
      'SetPlatformCertificateVerifierFactory');
    assert.ok(symbols.has('_ZN6webrtc11InitAndroidEP7_JavaVM') && !calls('_ZN6webrtc11InitAndroidEP7_JavaVM'),
      'the control: in the library, but called by initialize_android only');
  });
}
