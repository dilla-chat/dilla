// Tests for scripts/desktop-gpui-win-bridge.mjs (Windows Store plan, Task 6): which Windows setup a release attaches,
// the pin's check against its published release, and the carried bridge installer's checks.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { BRIDGE_PATH, MAX_BRIDGE_BYTES, bridgeMode, carry, check, readPin, validatePin } from './desktop-gpui-win-bridge.mjs';
import { readIdentity } from './store-identity.mjs';

const SCRIPT = fileURLToPath(new URL('./desktop-gpui-win-bridge.mjs', import.meta.url));
// The switch release: the oldest tag a pin may name.
const TAG = 'desktop-v0.2.0-alpha.43';
const BYTES = Buffer.from('the bridge installer bytes\n');
const SHA = createHash('sha256').update(BYTES).digest('hex');
const PIN = { tag: TAG, sha256: SHA };
const VERSION = '0.2.0-alpha.44';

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

// The reviewed pin. To pin another release, change bridge.json and this test together (RELEASING.md, Microsoft Store).
test('the_committed_pin_is_a_published_bridge', () => {
  const pin = { tag: 'desktop-v0.2.0-alpha.48', sha256: '86b6dcb6a16419410f04abd7283733bd0232d7b6cbf8114c0d65e4bddf0c085f' };
  assert.equal(readFileSync(BRIDGE_PATH, 'utf8'), `${JSON.stringify(pin)}\n`);
  assert.deepEqual(readPin(), pin);
  // With the committed store-identity.json (listed: true), the next release carries it.
  assert.equal(bridgeMode({ listed: readIdentity().listed, pin: readPin() }), 'carry');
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
    { tag: 'v0.2.0-alpha.43', sha256: SHA },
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

// alpha.41 and older were built with listed: false: carried, such a setup would update an old copy to a self-updating old
// build, which is offered the same file again at every check and never shows the Store notice.
test('a_pin_below_the_switch_release_is_refused', () => {
  for (const version of ['0.2.0-alpha.42', '0.2.0-alpha.41', '0.2.0-alpha.9', '0.1.0-beta.5', '0.1.0', '0.1.99-rc.300', '0.0.0-alpha.0']) {
    const pin = { tag: `desktop-v${version}`, sha256: SHA };
    assert.throws(() => validatePin(pin), /bridge pin tag is older than the switch release/, version);
    assert.throws(() => bridgeMode({ listed: true, pin }), /switch release/, version);
  }
  for (const version of ['0.2.0-alpha.43', '0.2.0-alpha.48', '0.2.0-alpha.100', '0.2.0-beta.1', '0.2.0-rc.1', '0.2.0', '0.2.1-alpha.1', '0.10.0-alpha.1', '1.0.0-alpha.0', '1.0.0']) {
    const pin = { tag: `desktop-v${version}`, sha256: SHA };
    assert.deepEqual(validatePin(pin), pin, version);
  }
});

const SETUP = { name: 'dilla-0.2.0-alpha.43-win-x64-setup.exe', state: 'uploaded', size: BYTES.length, digest: `sha256:${SHA}` };
const SUMS = { name: 'SHA256SUMS', state: 'uploaded', size: 800, digest: `sha256:${'0'.repeat(64)}` };
/** The pinned tag's release as GitHub's API gives it. */
const release = (over = {}) => ({ tag_name: TAG, draft: false, assets: [SUMS, SETUP], ...over });

test('check_compares_the_pin_with_the_release_asset_digest', async () => {
  const asked = [];
  const read = (answer) => async (tag) => { asked.push(tag); return answer; };
  assert.equal(await check({ pin: PIN, read: read(release()) }), 'match');
  assert.deepEqual(asked, [TAG], 'one read, of the pinned tag');
  const setup = (over) => release({ assets: [SUMS, { ...SETUP, ...over }] });
  for (const [what, answer, error] of [
    ['another digest', setup({ digest: `sha256:${'0'.repeat(64)}` }), /digest does not match the pin/],
    ['no digest', setup({ digest: null }), /digest does not match the pin/],
    ['a digest of another kind', setup({ digest: `sha512:${SHA}` }), /digest does not match the pin/],
    ['a draft', release({ draft: true }), /does not name a published release/],
    ['no draft field', release({ draft: undefined }), /does not name a published release/],
    ['another tag', release({ tag_name: 'desktop-v0.2.0-alpha.44' }), /does not name a published release/],
    ['not a release', null, /does not name a published release/],
    ['no assets', release({ assets: undefined }), /exactly one/],
    ['no setup', release({ assets: [SUMS] }), /exactly one/],
    ['two setups', release({ assets: [SETUP, { ...SETUP, name: 'b-win-x64-setup.exe' }] }), /exactly one/],
    ['an unfinished upload', setup({ state: 'starter' }), /valid size/],
    ['an empty setup', setup({ size: 0 }), /valid size/],
    ['a setup carry would refuse', setup({ size: MAX_BRIDGE_BYTES + 1 }), /valid size/],
  ]) await assert.rejects(check({ pin: PIN, read: read(answer) }), error, what);
  await assert.rejects(check({ pin: PIN, read: async () => { throw new Error('the pinned release could not be read'); } }), /could not be read/);
  await assert.rejects(check({ pin: { ...PIN, tag: 'desktop-v0.2.0-alpha.41' }, read: read(release()) }), /switch release/);
});

test('check passes without a read when nothing is pinned: that release builds its own bridge', async () => {
  assert.equal(await check({ pin: { tag: null, sha256: null }, read: () => assert.fail('nothing to read') }), 'none');
});

test('the check command asks GitHub for the pinned release only, and its errors name no value', { skip: process.platform === 'win32' }, () => {
  const dir = tempDir();
  const pinFile = join(dir, 'bridge.json');
  writeFileSync(pinFile, JSON.stringify(PIN));
  // A stand-in gh: it writes its arguments down and prints the answer, or fails.
  writeFileSync(join(dir, 'gh'), '#!/bin/sh\necho "$@" >> "$GH_CALLS"\n[ -f "$GH_ANSWER" ] || exit 1\ncat "$GH_ANSWER"\n', { mode: 0o755 });
  const answer = join(dir, 'answer.json');
  const calls = join(dir, 'calls');
  const run = () => spawnSync(process.execPath, [SCRIPT, 'check', '--pin', pinFile], { encoding: 'utf8', env: { ...process.env, PATH: `${dir}:${process.env.PATH}`, GITHUB_REPOSITORY: 'o/r', GH_ANSWER: answer, GH_CALLS: calls } });
  writeFileSync(answer, JSON.stringify(release()));
  const good = run();
  assert.equal(good.status, 0, good.stderr);
  assert.equal(good.stdout, 'the pinned bridge installer matches its published release\n');
  assert.equal(readFileSync(calls, 'utf8'), `api repos/o/r/releases/tags/${TAG}\n`);
  const refused = () => {
    const bad = run();
    assert.equal(bad.status, 1);
    assert.equal(bad.stdout, '');
    for (const value of [dir, SHA, TAG]) assert.ok(!bad.stderr.includes(value), `the error names a path or a value: ${bad.stderr}`);
    return bad.stderr;
  };
  writeFileSync(answer, JSON.stringify(release({ assets: [{ ...SETUP, digest: `sha256:${'0'.repeat(64)}` }] })));
  assert.match(refused(), /digest does not match the pin/);
  writeFileSync(answer, 'not JSON');
  assert.match(refused(), /could not be read/);
  // Nothing pinned: no call.
  rmSync(calls);
  writeFileSync(pinFile, JSON.stringify({ tag: null, sha256: null }));
  const none = run();
  assert.equal(none.status, 0, none.stderr);
  assert.match(none.stdout, /no bridge is pinned/);
  assert.throws(() => readFileSync(calls), /ENOENT/);
});

/**
 * Puts a stand-in `gh` first on PATH while `body` runs. Each call appends a line to `calls` and runs `script`, a shell
 * script in which $n is the number of the call and $dir the --dir of a download.
 */
async function withGh(script, body) {
  const bin = tempDir();
  const calls = join(bin, 'calls');
  writeFileSync(join(bin, 'gh'), `#!/bin/sh\necho "$1" >> '${calls}'\nn=$(wc -l < '${calls}')\ndir=\nwhile [ $# -gt 0 ]; do [ "$1" = --dir ] && dir=$2; shift; done\n${script}\n`, { mode: 0o755 });
  const { PATH } = process.env;
  process.env.PATH = `${bin}:${PATH}`;
  const waits = [];
  try { await body({ waits, wait: async (ms) => { waits.push(ms); }, count: () => (existsSync(calls) ? readFileSync(calls, 'utf8').trim().split('\n').length : 0) }); } finally { process.env.PATH = PATH; }
}
const POSIX = { skip: process.platform === 'win32' };
const PUT = (name, body) => `printf '%s' '${body}' > "$dir/${name}"`;

// build-win runs once: one dropped connection must not cost a new sign run with its Mac job and notarization.
test('carry_downloads_again_after_a_gh_failure_into_an_emptied_directory', POSIX, async () => {
  const out = tempDir();
  // The failed calls leave a partial file under another name, which "exactly one file" would refuse if it stayed.
  const script = `if [ "$n" -lt 3 ]; then ${PUT('partial-$n-win-x64-setup.exe', 'half')}; exit 1; fi\n[ -z "$(ls -A "$dir")" ] || exit 9\n${PUT('dilla-0.2.0-alpha.43-win-x64-setup.exe', BYTES.toString())}`;
  await withGh(script, async ({ waits, wait, count }) => {
    await carry({ pin: PIN, version: VERSION, out, wait });
    assert.equal(count(), 3);
    assert.equal(waits.length, 2);
    assert.ok(waits.every((ms) => ms > 0 && ms <= 30_000), String(waits));
  });
  assert.deepEqual(readdirSync(out), [`dilla-${VERSION}-win-x64-setup.exe`]);
  assert.deepEqual(readFileSync(join(out, `dilla-${VERSION}-win-x64-setup.exe`)), BYTES);
});

test('carry_gives_up_after_three_gh_failures', POSIX, async () => {
  const out = tempDir();
  await withGh('exit 4', async ({ wait, count }) => {
    await assert.rejects(carry({ pin: PIN, version: VERSION, out, wait }), { message: 'gh release download of the pinned bridge failed 3 times (exit 4)' });
    assert.equal(count(), 3);
  });
  assert.deepEqual(readdirSync(out), []);
});

test('carry_never_downloads_again_after_a_refused_file', POSIX, async () => {
  const name = 'a-win-x64-setup.exe';
  for (const [what, script, error] of [
    ['a wrong hash', PUT(name, 'other bytes'), /SHA-256 does not match the pin/],
    ['an empty file', PUT(name, ''), /valid size/],
    ['no file', 'true', /exactly one/],
    ['two files', `${PUT(name, 'x')}; ${PUT(`b${name}`, 'x')}`, /exactly one/],
  ]) await withGh(script, async ({ waits, wait, count }) => {
    const out = tempDir();
    await assert.rejects(carry({ pin: PIN, version: VERSION, out, wait }), error, what);
    assert.equal(count(), 1, what);
    assert.deepEqual([waits, readdirSync(out)], [[], []], what);
  });
});

// On Windows a virus scanner can hold the partial file. Here a folder that cannot be emptied stands in for it.
test('a_download_directory_that_cannot_be_emptied_is_named_without_its_path', { skip: process.platform === 'win32' || process.getuid() === 0 }, async () => {
  const temp = tempDir();
  const { TMPDIR } = process.env;
  process.env.TMPDIR = temp;
  try {
    await withGh('mkdir "$dir/held"; echo x > "$dir/held/x"; chmod 500 "$dir/held"; exit 1', async ({ wait, count }) => {
      await assert.rejects(carry({ pin: PIN, version: VERSION, out: tempDir(), wait }), { message: 'a file of the failed bridge download could not be removed' });
      assert.equal(count(), 1);
    });
    // After a good download the leftover does not matter: the setup is checked and copied.
    const out = tempDir();
    await withGh(`${PUT('a-win-x64-setup.exe', BYTES.toString())}; chmod 500 "$dir"`, ({ wait }) => carry({ pin: PIN, version: VERSION, out, wait }));
    assert.deepEqual(readdirSync(out), [`dilla-${VERSION}-win-x64-setup.exe`]);
  } finally {
    if (TMPDIR === undefined) delete process.env.TMPDIR; else process.env.TMPDIR = TMPDIR;
    for (const name of readdirSync(temp)) for (const p of [join(temp, name), join(temp, name, 'held')]) if (existsSync(p)) chmodSync(p, 0o700);
  }
});

test('check_reads_again_after_a_gh_failure_and_never_after_an_answer', POSIX, async () => {
  const say = (value) => `printf '%s' '${JSON.stringify(value)}'`;
  await withGh(`[ "$n" -lt 3 ] && exit 1\n${say(release())}`, async ({ waits, wait, count }) => {
    assert.equal(await check({ pin: PIN, wait }), 'match');
    assert.deepEqual([count(), waits.length], [3, 2]);
  });
  await withGh('exit 1', async ({ wait, count }) => {
    await assert.rejects(check({ pin: PIN, wait }), { message: 'the pinned release could not be read, 3 times (exit 1)' });
    assert.equal(count(), 3);
  });
  for (const [answer, error] of [
    [say(release({ assets: [{ ...SETUP, digest: `sha256:${'0'.repeat(64)}` }] })), /digest does not match the pin/], ['echo not JSON', /not JSON/],
  ]) await withGh(answer, async ({ wait, count }) => {
    await assert.rejects(check({ pin: PIN, wait }), error);
    assert.equal(count(), 1);
  });
});

test('carry downloads the pinned tag into a new empty directory and attaches it renamed', async () => {
  const out = tempDir();
  const { download, calls } = stubDownload({ 'dilla-0.2.0-alpha.43-win-x64-setup.exe': BYTES });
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
  const { download } = stubDownload({ 'dilla-0.2.0-alpha.43-win-x64-setup.exe': Buffer.from('other bytes\n') });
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
  await assert.rejects(carry({ pin: PIN, version: '0.2.0-alpha.44/../x', out: tempDir(), download: stubDownload({}).download }), /version/);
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
  // store-identity.json is committed with listed: true (from alpha.43), so the pin decides: a pinned bridge is carried.
  const mode = spawnSync(process.execPath, [SCRIPT, 'mode', '--pin', pinFile], { encoding: 'utf8' });
  assert.equal(mode.status, 0, mode.stderr);
  assert.equal(mode.stdout, 'carry\n');
  writeFileSync(pinFile, JSON.stringify({ tag: TAG, sha256: 'nope' }));
  const bad = spawnSync(process.execPath, [SCRIPT, 'mode', '--pin', pinFile], { encoding: 'utf8' });
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /bridge pin/);
  assert.ok(!bad.stderr.includes(dir), 'the error names no path');
  for (const args of [[], ['mode'], ['check'], ['check', '--pin', pinFile, '--version', VERSION], ['carry', '--pin', pinFile], ['carry', '--pin', pinFile, '--version', VERSION], ['mode', '--pins', pinFile]]) {
    assert.equal(spawnSync(process.execPath, [SCRIPT, ...args], { encoding: 'utf8' }).status, 2, args.join(' '));
  }
});
