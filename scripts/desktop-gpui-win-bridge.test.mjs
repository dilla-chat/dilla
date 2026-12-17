// Tests for scripts/desktop-gpui-win-bridge.mjs (Windows Store plan, Task 6): which Windows setup a release attaches,
// and the carried bridge installer's checks.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { BRIDGE_PATH, MAX_BRIDGE_BYTES, bridgeMode, carry, readPin, validatePin } from './desktop-gpui-win-bridge.mjs';

const SCRIPT = fileURLToPath(new URL('./desktop-gpui-win-bridge.mjs', import.meta.url));
const TAG = 'desktop-v0.2.0-alpha.40';
const BYTES = Buffer.from('the bridge installer bytes\n');
const SHA = createHash('sha256').update(BYTES).digest('hex');
const PIN = { tag: TAG, sha256: SHA };
const VERSION = '0.2.0-alpha.41';

const temps = [];
after(() => { for (const dir of temps) rmSync(dir, { recursive: true, force: true }); });
const tempDir = () => { const dir = mkdtempSync(join(tmpdir(), 'win-bridge-')); temps.push(dir); return dir; };

/** A stubbed `gh release download`: writes `files` into the directory it is given and records the call. */
function stubDownload(files) {
  const calls = [];
  const download = async (tag, dir) => {
    calls.push({ tag, dir, before: readdirSync(dir) });
    for (const [name, body] of Object.entries(files)) writeFileSync(join(dir, name), body);
  };
  return { download, calls };
}

test('the committed pin is the empty one: no bridge has been released yet', () => {
  assert.equal(readFileSync(BRIDGE_PATH, 'utf8'), '{"tag":null,"sha256":null}\n');
  assert.deepEqual(readPin(), { tag: null, sha256: null });
});

test('bridge_mode_follows_listed_and_the_pin', () => {
  assert.equal(bridgeMode({ listed: false }), 'installer');
  assert.equal(bridgeMode({ listed: false, pin: { tag: null, sha256: null } }), 'installer');
  // A pin does not matter while the app is not listed: the installer stays as it is today.
  assert.equal(bridgeMode({ listed: false, pin: PIN }), 'installer');
  assert.equal(bridgeMode({ listed: true, pin: { tag: null } }), 'build-bridge');
  assert.equal(bridgeMode({ listed: true, pin: { tag: null, sha256: null } }), 'build-bridge');
  assert.equal(bridgeMode({ listed: true, pin: PIN }), 'carry');
});

test('a malformed pin throws, in either state', () => {
  for (const pin of [
    { tag: TAG, sha256: 'abc' },
    { tag: TAG, sha256: SHA.toUpperCase() },
    { tag: TAG, sha256: null },
    { tag: TAG },
    { tag: null, sha256: SHA },
    { tag: 'v0.2.0-alpha.40', sha256: SHA },
    { tag: 'desktop-gpui-v0.2.0-alpha.28', sha256: SHA },
    { tag: `${TAG} `, sha256: SHA },
    { tag: TAG, sha256: SHA, extra: 1 },
    [],
    'x',
  ]) {
    assert.throws(() => validatePin(pin), /bridge pin/, JSON.stringify(pin));
    for (const listed of [true, false]) assert.throws(() => bridgeMode({ listed, pin }), /bridge pin/, JSON.stringify(pin));
  }
  assert.throws(() => bridgeMode({ listed: 'true', pin: PIN }), /listed/);
});

test('carry downloads the pinned tag into a new empty directory and attaches it renamed', async () => {
  const out = tempDir();
  const { download, calls } = stubDownload({ 'dilla-0.2.0-alpha.40-win-x64-setup.exe': BYTES });
  await carry({ pin: PIN, version: VERSION, out, download });
  assert.deepEqual(readdirSync(out), [`dilla-${VERSION}-win-x64-setup.exe`]);
  assert.deepEqual(readFileSync(join(out, `dilla-${VERSION}-win-x64-setup.exe`)), BYTES);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].tag, TAG);
  assert.deepEqual(calls[0].before, [], 'the download directory is new and empty');
  assert.notEqual(calls[0].dir, out);
});

test('carry_refuses_a_wrong_hash', async () => {
  const out = tempDir();
  const { download } = stubDownload({ 'dilla-0.2.0-alpha.40-win-x64-setup.exe': Buffer.from('other bytes\n') });
  await assert.rejects(carry({ pin: PIN, version: VERSION, out, download }), /SHA-256 does not match the pin/);
  assert.deepEqual(readdirSync(out), [], 'nothing is written to --out');
});

test('carry refuses no file, two files, an empty or oversized file, a bad version and an occupied target', async () => {
  const cases = [
    [{}, /exactly one/],
    [{ 'a-win-x64-setup.exe': BYTES, 'b-win-x64-setup.exe': BYTES }, /exactly one/],
    [{ 'a-win-x64-setup.exe': Buffer.alloc(0) }, /size/],
  ];
  for (const [files, error] of cases) {
    const out = tempDir();
    await assert.rejects(carry({ pin: PIN, version: VERSION, out, download: stubDownload(files).download }), error);
    assert.deepEqual(readdirSync(out), []);
  }
  // Oversized: the size is checked before the file is read.
  const big = tempDir();
  await assert.rejects(carry({ pin: PIN, version: VERSION, out: big, maxBytes: BYTES.length - 1, download: stubDownload({ 'a-win-x64-setup.exe': BYTES }).download }), /size/);
  assert.deepEqual(readdirSync(big), []);
  assert.equal(MAX_BRIDGE_BYTES, 200 * 1024 * 1024);
  // A version that is not a release, or no pin.
  await assert.rejects(carry({ pin: PIN, version: '0.2.0-alpha.41/../x', out: tempDir(), download: stubDownload({}).download }), /version/);
  await assert.rejects(carry({ pin: { tag: null, sha256: null }, version: VERSION, out: tempDir(), download: stubDownload({}).download }), /no bridge is pinned/);
  // The target already exists: never overwritten.
  const busy = tempDir();
  writeFileSync(join(busy, `dilla-${VERSION}-win-x64-setup.exe`), 'old');
  await assert.rejects(carry({ pin: PIN, version: VERSION, out: busy, download: stubDownload({ 'a-win-x64-setup.exe': BYTES }).download }), /EEXIST/);
  assert.equal(readFileSync(join(busy, `dilla-${VERSION}-win-x64-setup.exe`), 'utf8'), 'old');
});

test('the CLI prints the mode from store-identity.json and the pin, and refuses bad usage', () => {
  const dir = tempDir();
  const pinFile = join(dir, 'bridge.json');
  writeFileSync(pinFile, JSON.stringify(PIN));
  // store-identity.json is committed with listed: true (from alpha.42), so the pin decides: a pinned bridge is carried.
  const mode = spawnSync(process.execPath, [SCRIPT, 'mode', '--pin', pinFile], { encoding: 'utf8' });
  assert.equal(mode.status, 0, mode.stderr);
  assert.equal(mode.stdout, 'carry\n');
  writeFileSync(pinFile, JSON.stringify({ tag: TAG, sha256: 'nope' }));
  const bad = spawnSync(process.execPath, [SCRIPT, 'mode', '--pin', pinFile], { encoding: 'utf8' });
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /bridge pin/);
  assert.ok(!bad.stderr.includes(dir), 'the error names no path');
  for (const args of [[], ['mode'], ['carry', '--pin', pinFile], ['carry', '--pin', pinFile, '--version', VERSION], ['mode', '--pins', pinFile]]) {
    assert.equal(spawnSync(process.execPath, [SCRIPT, ...args], { encoding: 'utf8' }).status, 2, args.join(' '));
  }
});
