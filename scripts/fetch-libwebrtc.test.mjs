import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const script = join(root, 'scripts', 'fetch-libwebrtc.sh');
const source = readFileSync(script, 'utf8');
const dir = mkdtempSync(join(tmpdir(), 'dilla-libwebrtc-'));
after(() => rmSync(dir, { recursive: true, force: true }));

const TARGETS = {
  'x86_64-unknown-linux-gnu': 'linux-x64-release',
  'aarch64-apple-darwin': 'mac-arm64-release',
  'x86_64-pc-windows-msvc': 'win-x64-release',
  'aarch64-linux-android': 'android-arm64-release',
  'x86_64-linux-android': 'android-x64-release',
  'aarch64-apple-ios': 'ios-device-arm64-release',
  'aarch64-apple-ios-sim': 'ios-simulator-arm64-release',
};

const run = (...args) => spawnSync('bash', [script, ...args], { encoding: 'utf8' });

test('a target with no pin is refused before any download', () => {
  const result = run('riscv64gc-unknown-linux-gnu', dir);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /no pinned libwebrtc/);
});

test('a changed archive is refused before it is unpacked', () => {
  const archive = join(dir, 'wrong.zip');
  writeFileSync(archive, 'not the reviewed archive');
  for (const target of Object.keys(TARGETS)) {
    const result = run(target, join(dir, 'out'), '--archive', archive);
    assert.equal(result.status, 1, target);
    assert.match(result.stderr, /SHA-256 mismatch/, target);
  }
});

test('--pin names the digest and tag a target is held to, and fetches nothing', () => {
  for (const [target, triple] of Object.entries(TARGETS)) {
    const pin = new RegExp(`^    triple=${triple}\n    sha256=([0-9a-f]{64})$`, 'm').exec(source)[1];
    const result = run('--pin', target);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout, `archive ${pin} webrtc-a545de4\n`, target);
  }
  assert.equal(run('--pin', 'riscv64gc-unknown-linux-gnu').status, 1);
  assert.equal(run('--pin').status, 1);
});

test('bad usage is refused', () => {
  assert.equal(run().status, 1);
  assert.equal(run('x86_64-unknown-linux-gnu', dir, '--other', 'x').status, 1);
});

test('every release target names its own archive', () => {
  for (const [target, triple] of Object.entries(TARGETS)) {
    assert.match(source, new RegExp(`^  ${target}\\)\n    triple=${triple}\n    sha256=[0-9a-f]{64}\n`, 'm'), target);
  }
});

test('each release target has its own 64-hex pin', () => {
  const pins = [...source.matchAll(/^\s+sha256=([0-9a-f]+)$/gm)].map((m) => m[1]);
  assert.equal(pins.length, Object.keys(TARGETS).length);
  assert.equal(new Set(pins).size, pins.length);
  for (const pin of pins) assert.match(pin, /^[0-9a-f]{64}$/);
});

// alpha.26's Windows sign build failed on a runner image whose Git Bash has no unzip: the script must fall back to 7-Zip.
test('the archive unpacks with 7-Zip where unzip is missing, with Windows paths for 7z.exe', () => {
  assert.match(source, /if command -v unzip [^\n]*\n\s+unzip -q /);
  assert.match(source, /elif command -v 7z [^]*cygpath -w [^]*7z x -bd -y -o"\$zout" "\$zin"/);
  assert.match(source, /neither unzip nor 7z is installed/);
});

// The pins name the archive webrtc-sys-build fetches. A Cargo.lock bump of it may change WEBRTC_TAG (and so the
// archive): this fails until the script's tag and digests are re-reviewed.
test('the pinned webrtc-sys-build version is the one Cargo.lock resolves', () => {
  const lock = readFileSync(join(root, 'Cargo.lock'), 'utf8');
  const locked = /\[\[package\]\]\nname = "webrtc-sys-build"\nversion = "([^"]+)"/.exec(lock)?.[1];
  const pinned = /^WEBRTC_SYS_BUILD_VERSION=(\S+)$/m.exec(source)?.[1];
  assert.ok(locked, 'webrtc-sys-build is in Cargo.lock');
  assert.equal(pinned, locked);
  assert.match(source, /^WEBRTC_TAG=webrtc-a545de4$/m);
});
