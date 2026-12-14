// Tests for scripts/desktop-gpui-feed.mjs (GPUI release plan, Task 9).
//
// The Go cross-test fixture in internal/desktopdownload/testdata/gpui-feed is signed by a THROWAWAY test key
// (throwaway-test-key.pem, never a release key). Ed25519 is deterministic, so the fixture is rebuilt here from fixed
// inputs and must match the committed bytes. Regenerate it with:
//   DILLA_WRITE_GPUI_FEED_FIXTURE=1 node --test scripts/desktop-gpui-feed.test.mjs
import assert from 'node:assert/strict';
import { createPrivateKey, createPublicKey, generateKeyPairSync, sign } from 'node:crypto';
import { mkdtemp, readdir, readFile, rm, writeFile, symlink } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { after, test } from 'node:test';

import {
  FROZEN_GPUI_VERSION, assetNames, build, buildCommand, canonical, checkChannel, checkResigned, feedName, feedUrl, loadTrust, parseTrust, privateKeyFrom,
  resign as resignFrozen, verify,
} from './desktop-gpui-feed.mjs';

const ROOT = new URL('..', import.meta.url).pathname;
const SCRIPT = join(ROOT, 'scripts/desktop-gpui-feed.mjs');
const FIXTURE = join(ROOT, 'internal/desktopdownload/testdata/gpui-feed');
const FIXTURE_VERSION = '0.2.0-alpha.1';
const FIXTURE_NOW = new Date('2026-11-16T00:00:00.000Z');
const KEYS_GO = join(ROOT, 'internal/desktopdownload/keys.go');

const temps = [];
after(async () => { for (const dir of temps) await rm(dir, { recursive: true, force: true }); });
async function tempDir() {
  const dir = await mkdtemp(join(tmpdir(), 'gpui-feed-'));
  temps.push(dir);
  return dir;
}

function testKey() {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const pem = publicKey.export({ type: 'spki', format: 'pem' });
  return { privateKey, trust: parseTrust(JSON.stringify({ metadataKeys: [pem], channel: 'alpha' })) };
}

async function assetsDir(version = FIXTURE_VERSION, extra = {}) {
  const dir = await tempDir();
  for (const name of assetNames(version)) await writeFile(join(dir, name), `fixture asset ${name}\n`);
  for (const [name, body] of Object.entries(extra)) await writeFile(join(dir, name), body);
  return dir;
}

// Re-signs an edited document with the same key, to test the checks after the signature.
function resign(doc, privateKey, text = JSON.stringify(doc) + '\n') {
  const json = Buffer.from(text);
  return { json, sig: Buffer.from(sign(null, json, privateKey).toString('base64') + '\n') };
}

test('release-trust.json pins exactly key A from keys.go and the alpha channel', async () => {
  const trust = await loadTrust();
  assert.equal(trust.channel, 'alpha');
  const goLiterals = [...(await readFile(KEYS_GO, 'utf8')).matchAll(/"(-----BEGIN PUBLIC KEY-----\\n[^"]+)"/g)]
    .map((m) => m[1].replaceAll('\\n', '\n'));
  assert.equal(goLiterals.length, 1);
  assert.deepEqual(trust.metadataKeys, goLiterals);
});

test('build writes the canonical format-1 document and a signature that verifies', async () => {
  const { privateKey, trust } = testKey();
  const dir = await assetsDir(FIXTURE_VERSION, { SHA256SUMS: 'not listed\n' });
  const { json, sig } = await build(dir, FIXTURE_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW });
  const doc = JSON.parse(json);
  assert.deepEqual(Object.keys(doc), ['format', 'channel', 'version', 'publishedAt', 'expiresAt', 'assets']);
  // Windows Store plan Task 6: the optional windowsStore key only ever follows assets, in the format-2 feed
  // (listed_release_keeps_the_setup_asset pins ['format', 'channel', 'version', 'tag', 'publishedAt', 'expiresAt', 'assets', 'windowsStore']).
  assert.equal(Object.keys(doc).at(-1), 'assets');
  assert.equal(doc.format, 1);
  assert.equal(doc.channel, 'alpha');
  assert.equal(doc.publishedAt, '2026-11-16T00:00:00.000Z');
  assert.equal(doc.expiresAt, '2027-02-14T00:00:00.000Z');
  assert.deepEqual(doc.assets.map((a) => a.name), assetNames(FIXTURE_VERSION));
  assert.ok(!doc.assets.some((a) => a.name === 'SHA256SUMS'));
  assert.equal(json.toString(), JSON.stringify(doc) + '\n');
  assert.match(sig.toString(), /^[A-Za-z0-9+/]{86}==\n$/);
  assert.equal(verify(json, sig, trust, { now: FIXTURE_NOW }).version, FIXTURE_VERSION);
});

test('build refuses the beta channel, a channel the trust does not pin, and a non-channel version', async () => {
  const { privateKey, trust } = testKey();
  const dir = await assetsDir();
  await assert.rejects(build(dir, '0.2.0-beta.1', 'beta', { privateKey, trust }), /never the beta channel/);
  const betaTrust = { ...trust, channel: 'beta' };
  await assert.rejects(build(dir, '0.2.0-beta.1', 'beta', { privateKey, trust: betaTrust }), /never the beta channel/);
  await assert.rejects(build(dir, '0.2.0-stable.1', 'stable', { privateKey, trust }), /not the pinned channel/);
  await assert.rejects(build(dir, '0.2.0-beta.1', 'alpha', { privateKey, trust }), /not a alpha release/);
  await assert.rejects(build(dir, '0.2.0', 'alpha', { privateKey, trust }), /not a alpha release/);
  assert.throws(() => parseTrust(JSON.stringify({ metadataKeys: trust.metadataKeys, channel: 'beta' })), /never the beta channel/);
});

test('build refuses an unpinned signer, a missing, empty or symlinked asset', async () => {
  const { privateKey, trust } = testKey();
  const other = testKey();
  const dir = await assetsDir();
  await assert.rejects(build(dir, FIXTURE_VERSION, 'alpha', { privateKey: other.privateKey, trust }), /not a pinned metadata key/);
  const names = assetNames(FIXTURE_VERSION);
  const missing = await assetsDir();
  await rm(join(missing, names[5]));
  await assert.rejects(build(missing, FIXTURE_VERSION, 'alpha', { privateKey, trust }), /missing or not a regular file/);
  const empty = await assetsDir();
  await writeFile(join(empty, names[0]), '');
  await assert.rejects(build(empty, FIXTURE_VERSION, 'alpha', { privateKey, trust }), /empty/);
  const linked = await assetsDir();
  await rm(join(linked, names[7]));
  await symlink(join(linked, names[6]), join(linked, names[7]));
  await assert.rejects(build(linked, FIXTURE_VERSION, 'alpha', { privateKey, trust }), /not a regular file/);
});

test('verify checks the signature before parsing and refuses tampering and other keys', async () => {
  const { privateKey, trust } = testKey();
  const { json, sig } = await build(await assetsDir(), FIXTURE_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW });
  const opts = { now: FIXTURE_NOW };
  const tampered = Buffer.from(json.toString().replace('"size":', '"size": '));
  assert.throws(() => verify(tampered, sig, trust, opts), /does not verify/);
  assert.throws(() => verify(Buffer.from('not json\n'), sig, trust, opts), /does not verify/);
  assert.throws(() => verify(json, sig, testKey().trust, opts), /does not verify/);
  assert.throws(() => verify(json, Buffer.from('AAAA\n'), trust, opts), /malformed/);
  assert.throws(() => verify(json, Buffer.from(sig.toString() + '\n'), trust, opts), /malformed/);
  assert.equal(verify(json, Buffer.from(sig.toString().trimEnd()), trust, opts).version, FIXTURE_VERSION);
});

test('verify refuses a channel mismatch in both directions and never accepts beta', async () => {
  const { privateKey, trust } = testKey();
  const { json, sig } = await build(await assetsDir(), FIXTURE_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW });
  // An alpha feed is refused where another channel is expected, and beta is never an accepted expectation.
  assert.throws(() => verify(json, sig, trust, { channel: 'stable', now: FIXTURE_NOW }), /channel "alpha" is not stable/);
  assert.throws(() => verify(json, sig, trust, { channel: 'beta', now: FIXTURE_NOW }), /never the beta channel/);
  // A beta.5-shaped document signed by the same key is refused by the GPUI verifier.
  const doc = JSON.parse(json);
  const beta = resign({ ...doc, channel: 'beta', version: '0.1.0-beta.6' }, privateKey);
  assert.throws(() => verify(beta.json, beta.sig, trust, { now: FIXTURE_NOW }), /channel "beta" is not alpha/);
});

test('verify refuses a malformed document even when it is signed', async () => {
  const { privateKey, trust } = testKey();
  const { json } = await build(await assetsDir(), FIXTURE_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW });
  const doc = JSON.parse(json);
  const now = { now: FIXTURE_NOW };
  const cases = [
    [{ ...doc, format: 2 }, /format is not 1/],
    [{ ...doc, version: '0.2.0-beta.1' }, /not a alpha release/],
    [{ ...doc, extra: true }, /format-1 fields/],
    [{ format: 1, version: doc.version, channel: doc.channel, publishedAt: doc.publishedAt, expiresAt: doc.expiresAt, assets: doc.assets }, /format-1 fields/],
    [{ ...doc, expiresAt: '2026-11-15T00:00:00.000Z' }, /expired or its dates/],
    [{ ...doc, expiresAt: '2027-03-01T00:00:00.000Z' }, /expired or its dates/],
    [{ ...doc, publishedAt: '2026-11-17T00:00:00.000Z' }, /expired or its dates/],
    [{ ...doc, publishedAt: '2026-11-16T00:00:00+00:00' }, /UTC timestamp/],
    [{ ...doc, assets: doc.assets.slice(1) }, /exactly once/],
    [{ ...doc, assets: [doc.assets[1], doc.assets[0], ...doc.assets.slice(2)] }, /asset 0 is/],
    [{ ...doc, assets: doc.assets.map((a, i) => (i ? a : { ...a, size: 0 })) }, /size is invalid/],
    [{ ...doc, assets: doc.assets.map((a, i) => (i ? a : { ...a, sha512: 'x' })) }, /sha512 is invalid/],
    [{ ...doc, assets: doc.assets.map((a, i) => (i ? a : { ...a, url: 'https://evil' })) }, /name, size and sha512/],
  ];
  for (const [edited, error] of cases) {
    const signed = resign(edited, privateKey);
    assert.throws(() => verify(signed.json, signed.sig, trust, now), error, JSON.stringify(edited).slice(0, 80));
  }
  const pretty = resign(doc, privateKey, JSON.stringify(doc, null, 2) + '\n');
  assert.throws(() => verify(pretty.json, pretty.sig, trust, now), /not canonical/);
  // An expired feed is refused at a later time.
  const { json: ok, sig: okSig } = await build(await assetsDir(), FIXTURE_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW });
  assert.throws(() => verify(ok, okSig, trust, { now: new Date('2027-02-14T00:00:00.000Z') }), /expired/);
});

test('privateKeyFrom reads beta.5\'s base64 PKCS8 DER and a PKCS8 PEM, and never echoes the value', () => {
  const { privateKey } = generateKeyPairSync('ed25519');
  const der = privateKey.export({ type: 'pkcs8', format: 'der' }).toString('base64');
  const pem = privateKey.export({ type: 'pkcs8', format: 'pem' });
  const raw = (k) => createPublicKey(k).export({ type: 'spki', format: 'der' }).toString('hex');
  assert.equal(raw(privateKeyFrom(der)), raw(privateKey));
  assert.equal(raw(privateKeyFrom(pem)), raw(privateKey));
  assert.throws(() => privateKeyFrom(undefined), /not set/);
  const secretish = 'A'.repeat(63) + '!';
  assert.throws(() => privateKeyFrom(secretish), (e) => !e.message.includes(secretish));
  const rsa = generateKeyPairSync('rsa', { modulusLength: 1024 }).privateKey.export({ type: 'pkcs8', format: 'pem' });
  assert.throws(() => privateKeyFrom(rsa), /not an Ed25519 key/);
});

test('the CLI builds from DESKTOP_METADATA_KEY_A and verifies against release-trust.json pins', async () => {
  const { privateKey, trust } = testKey();
  const out = await tempDir();
  const env = { DESKTOP_METADATA_KEY_A: privateKey.export({ type: 'pkcs8', format: 'der' }).toString('base64') };
  // Always a list of the written feeds, even for the one format-1 feed.
  const [file, ...rest] = await buildCommand(await assetsDir(), FIXTURE_VERSION, out, { env, trust, now: FIXTURE_NOW });
  assert.equal(file, join(out, 'desktop-gpui-alpha.json'));
  assert.deepEqual(rest, []);
  verify(await readFile(file), await readFile(file + '.sig'), trust, { now: FIXTURE_NOW });
  // Never overwrites an existing feed.
  await assert.rejects(buildCommand(await assetsDir(), FIXTURE_VERSION, out, { env, trust, now: FIXTURE_NOW }), /EEXIST/);
  // The real CLI with a key the real trust does not pin refuses to sign.
  const cli = spawnSync(process.execPath, [SCRIPT, 'build', await assetsDir(), FIXTURE_VERSION, await tempDir()], { env: { ...process.env, ...env }, encoding: 'utf8' });
  assert.equal(cli.status, 1);
  assert.match(cli.stderr, /not a pinned metadata key/);
  assert.ok(!cli.stderr.includes(env.DESKTOP_METADATA_KEY_A));
  // The real CLI's verify uses the real pins, which the throwaway fixture key is not.
  const verifyCli = spawnSync(process.execPath, [SCRIPT, 'verify', file, file + '.sig'], { encoding: 'utf8' });
  assert.equal(verifyCli.status, 1);
  assert.match(verifyCli.stderr, /does not verify under the pinned keys/);
  const usage = spawnSync(process.execPath, [SCRIPT, 'sign'], { encoding: 'utf8' });
  assert.equal(usage.status, 2);
});

test('the feed lives at gpui-alpha/desktop-gpui-alpha.json', () => {
  assert.equal(feedName('alpha'), 'desktop-gpui-alpha.json');
  assert.equal(feedUrl('alpha'), 'https://dilla-chat.github.io/dilla/gpui-alpha/desktop-gpui-alpha.json');
  assert.throws(() => feedUrl('beta'), /never the beta channel/);
  assert.throws(() => checkChannel('Alpha'), /invalid feed channel/);
});

test('the Go cross-test fixture is this script\'s output under the throwaway test key', async () => {
  const privateKey = createPrivateKey(await readFile(join(FIXTURE, 'throwaway-test-key.pem')));
  const pub = await readFile(join(FIXTURE, 'throwaway-test-key.pub.pem'), 'utf8');
  assert.equal(createPublicKey(privateKey).export({ type: 'spki', format: 'pem' }), pub);
  const trust = parseTrust(JSON.stringify({ metadataKeys: [pub], channel: 'alpha' }));
  // Never the release key.
  assert.ok(!(await loadTrust()).metadataKeys.includes(pub));
  const { json, sig } = await build(await assetsDir(), FIXTURE_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW });
  const jsonPath = join(FIXTURE, feedName('alpha'));
  if (process.env.DILLA_WRITE_GPUI_FEED_FIXTURE === '1') {
    await writeFile(jsonPath, json);
    await writeFile(jsonPath + '.sig', sig);
  }
  assert.deepEqual(await readFile(jsonPath), json);
  assert.deepEqual(await readFile(jsonPath + '.sig'), sig);
  assert.deepEqual(canonical(JSON.parse(json)), json);
});

// Format 2 (release split, Task 7): the document carries its own release tag, so a desktop-v<version> release is
// downloaded from its own tag. The tag must name the version, so a signed typo never points at another release.
const NEW_VERSION = '0.2.0-alpha.29';

test('build writes a format-2 document with its tag after the version', async () => {
  const { privateKey, trust } = testKey();
  for (const tag of [`desktop-v${NEW_VERSION}`, `desktop-gpui-v${NEW_VERSION}`]) {
    const { json, sig } = await build(await assetsDir(NEW_VERSION), NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag });
    const doc = JSON.parse(json);
    assert.deepEqual(Object.keys(doc), ['format', 'channel', 'version', 'tag', 'publishedAt', 'expiresAt', 'assets']);
    assert.equal(doc.format, 2);
    assert.equal(doc.tag, tag);
    assert.equal(verify(json, sig, trust, { now: FIXTURE_NOW, format: 2 }).tag, tag);
    // Domain separation: the format-1 reader refuses it.
    assert.throws(() => verify(json, sig, trust, { now: FIXTURE_NOW }), /format-1 fields/);
  }
  // And the format-2 reader refuses a format-1 document.
  const one = await build(await assetsDir(NEW_VERSION), NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW });
  assert.throws(() => verify(one.json, one.sig, trust, { now: FIXTURE_NOW, format: 2 }), /format-2 fields/);
  // A format-2 document labelled format 1 (and the reverse) is refused too.
  const two = await build(await assetsDir(NEW_VERSION), NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag: `desktop-v${NEW_VERSION}` });
  const relabelled = resign({ ...JSON.parse(two.json), format: 1 }, privateKey);
  assert.throws(() => verify(relabelled.json, relabelled.sig, trust, { now: FIXTURE_NOW, format: 2 }), /format is not 2/);
  assert.throws(() => verify(relabelled.json, relabelled.sig, trust, { now: FIXTURE_NOW }), /format-1 fields/);
  assert.throws(() => verify(two.json, two.sig, trust, { now: FIXTURE_NOW, format: 3 }), /format/);
});

test('build refuses a tag that is not the version\'s', async () => {
  const { privateKey, trust } = testKey();
  const dir = await assetsDir(NEW_VERSION);
  for (const tag of [undefined, '', 'desktop-v0.2.0-alpha.30', 'desktop-v0.1.0-beta.5', `v${NEW_VERSION}`, `server-v${NEW_VERSION}`, `desktop-gpui-v${NEW_VERSION}/../x`, `desktop-v${NEW_VERSION} `]) {
    await assert.rejects(build(dir, NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag }), /tag/, String(tag));
  }
  // desktop-v is a GPUI tag only from 0.2.0 on (releasefeed's rule); desktop-gpui-v is one for any version.
  const old = '0.1.0-alpha.3';
  const oldDir = await assetsDir(old);
  await assert.rejects(build(oldDir, old, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag: `desktop-v${old}` }), /tag/);
  await build(oldDir, old, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag: `desktop-gpui-v${old}` });
  // A format-1 build takes no tag, and there is no format 3.
  await assert.rejects(build(dir, NEW_VERSION, 'alpha', { privateKey, trust, format: 1, tag: `desktop-v${NEW_VERSION}` }), /tag/);
  await assert.rejects(build(dir, NEW_VERSION, 'alpha', { privateKey, trust, format: 3, tag: `desktop-v${NEW_VERSION}` }), /format/);
  // A signed format-2 document whose tag does not name its version is refused by verify too.
  const { json } = await build(dir, NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag: `desktop-v${NEW_VERSION}` });
  const doc = JSON.parse(json);
  for (const tag of ['desktop-v0.2.0-alpha.30', 'desktop-v0.1.0-beta.5', `v${NEW_VERSION}`, 7, null]) {
    const signed = resign({ ...doc, tag }, privateKey);
    assert.throws(() => verify(signed.json, signed.sig, trust, { now: FIXTURE_NOW, format: 2 }), /tag/, String(tag));
  }
  const missing = { ...doc };
  delete missing.tag;
  const signed = resign(missing, privateKey);
  assert.throws(() => verify(signed.json, signed.sig, trust, { now: FIXTURE_NOW, format: 2 }), /format-2 fields/);
});

test('an old-format tag writes both feeds, a new-format tag the format-2 feed and the frozen format-1 one re-signed', async () => {
  const { privateKey, trust } = testKey();
  const env = { DESKTOP_METADATA_KEY_A: privateKey.export({ type: 'pkcs8', format: 'der' }).toString('base64') };
  const listing = async (dir) => (await readdir(dir)).sort();

  const both = await tempDir();
  const written = await buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, both, { env, trust, now: FIXTURE_NOW, tag: `desktop-gpui-v${NEW_VERSION}` });
  assert.deepEqual(written, [join(both, 'desktop-alpha.json'), join(both, 'desktop-gpui-alpha.json')]);
  assert.deepEqual(await listing(both), ['desktop-alpha.json', 'desktop-alpha.json.sig', 'desktop-gpui-alpha.json', 'desktop-gpui-alpha.json.sig']);
  verify(await readFile(join(both, 'desktop-gpui-alpha.json')), await readFile(join(both, 'desktop-gpui-alpha.json.sig')), trust, { now: FIXTURE_NOW });
  assert.equal(verify(await readFile(join(both, 'desktop-alpha.json')), await readFile(join(both, 'desktop-alpha.json.sig')), trust, { now: FIXTURE_NOW, format: 2 }).tag, `desktop-gpui-v${NEW_VERSION}`);

  // A desktop-v tag re-signs the frozen format-1 feed it is given (here NEW_VERSION's, so frozenVersion names it).
  const later = new Date(FIXTURE_NOW.getTime() + 86400000);
  const only = await tempDir();
  await buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, only, { env, trust, now: later, tag: `desktop-v${NEW_VERSION}`, frozenDir: both, frozenVersion: NEW_VERSION });
  assert.deepEqual(await listing(only), ['desktop-alpha.json', 'desktop-alpha.json.sig', 'desktop-gpui-alpha.json', 'desktop-gpui-alpha.json.sig']);
  assert.equal(verify(await readFile(join(only, 'desktop-alpha.json')), await readFile(join(only, 'desktop-alpha.json.sig')), trust, { now: later, format: 2 }).tag, `desktop-v${NEW_VERSION}`);
  const redone = checkResigned(await readFile(join(both, 'desktop-gpui-alpha.json')), await readFile(join(both, 'desktop-gpui-alpha.json.sig')), await readFile(join(only, 'desktop-gpui-alpha.json')), await readFile(join(only, 'desktop-gpui-alpha.json.sig')), trust, { now: later, frozenVersion: NEW_VERSION });
  assert.equal(redone.publishedAt, later.toISOString());
  // Without the frozen folder a desktop-v tag writes nothing; a desktop-gpui-v tag refuses one; an untagged build too.
  const none1 = await tempDir();
  await assert.rejects(buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, none1, { env, trust, now: later, tag: `desktop-v${NEW_VERSION}` }), /re-signs the frozen format-1 feed/);
  await assert.rejects(buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, none1, { env, trust, now: later, tag: `desktop-v${NEW_VERSION}`, frozenDir: await tempDir(), frozenVersion: NEW_VERSION }), /frozen format-1 feed or its signature is missing/);
  await assert.rejects(buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, none1, { env, trust, now: later, tag: `desktop-gpui-v${NEW_VERSION}`, frozenDir: both }), /re-signs no frozen one/);
  await assert.rejects(buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, none1, { env, trust, now: later, frozenDir: both }), /only a tagged build/);
  // The default frozen version is the bridge's, so NEW_VERSION's feed is refused.
  await assert.rejects(buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, none1, { env, trust, now: later, tag: `desktop-v${NEW_VERSION}`, frozenDir: both }), /not the last desktop-gpui-v release 0\.2\.0-alpha\.28/);
  assert.deepEqual(await listing(none1), []);
  // A desktop-gpui-v tag with a --frozen folder that does not exist builds as before (the sign job fetches none).
  const absent = await tempDir();
  await buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, absent, { env, trust, now: FIXTURE_NOW, tag: `desktop-gpui-v${NEW_VERSION}`, frozenDir: join(absent, 'no-such-folder') });
  assert.deepEqual(await listing(absent), ['desktop-alpha.json', 'desktop-alpha.json.sig', 'desktop-gpui-alpha.json', 'desktop-gpui-alpha.json.sig']);

  // Without a given clock, both feeds of one tag carry the same timestamps.
  const clock = await tempDir();
  await buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, clock, { env, trust, tag: `desktop-gpui-v${NEW_VERSION}` });
  const dates = async (name) => { const { publishedAt, expiresAt } = JSON.parse(await readFile(join(clock, name), 'utf8')); return { publishedAt, expiresAt }; };
  assert.deepEqual(await dates('desktop-alpha.json'), await dates('desktop-gpui-alpha.json'));

  // A tag that does not name the version writes nothing.
  const none = await tempDir();
  await assert.rejects(buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, none, { env, trust, now: FIXTURE_NOW, tag: 'desktop-gpui-v0.2.0-alpha.30' }), /tag/);
  await assert.rejects(buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, none, { env, trust, now: later, tag: 'desktop-v0.2.0-alpha.30', frozenDir: both, frozenVersion: NEW_VERSION }), /tag/);
  assert.deepEqual(await listing(none), []);

  // The real CLI takes --tag and --frozen (and refuses the unpinned throwaway key before writing).
  for (const extra of [[], ['--frozen', both]]) {
    const tag = extra.length ? `desktop-v${NEW_VERSION}` : `desktop-gpui-v${NEW_VERSION}`;
    const cli = spawnSync(process.execPath, [SCRIPT, 'build', await assetsDir(NEW_VERSION), NEW_VERSION, await tempDir(), '--tag', tag, ...extra], { env: { ...process.env, ...env }, encoding: 'utf8' });
    assert.equal(cli.status, 1);
    assert.match(cli.stderr, /not a pinned metadata key/);
  }
  for (const bad of [['--tags', 'x'], ['--tag', 'x', '--froze', 'y'], ['--frozen', 'y']]) {
    const badFlag = spawnSync(process.execPath, [SCRIPT, 'build', 'a', 'b', 'c', ...bad], { encoding: 'utf8' });
    assert.equal(badFlag.status, 2, bad.join(' '));
  }
});

// The frozen format-1 feed (release split, final review I4): every desktop-v release re-signs the bridge's document.
async function frozenFeed({ privateKey, trust, version = FROZEN_GPUI_VERSION, now = FIXTURE_NOW } = {}) {
  return build(await assetsDir(version), version, 'alpha', { privateKey, trust, now });
}

test('resign keeps the frozen document and refreshes only its dates', async () => {
  const { privateKey, trust } = testKey();
  const old = await frozenFeed({ privateKey, trust });
  // 120 days on: the frozen feed has expired, which is why it is re-signed; an authentic expired one counts.
  const now = new Date(FIXTURE_NOW.getTime() + 120 * 86400000);
  assert.throws(() => verify(old.json, old.sig, trust, { now }), /expired/);
  const { json, sig } = resignFrozen(old.json, old.sig, { privateKey, trust, now });
  const before = JSON.parse(old.json);
  const after = verify(json, sig, trust, { now });
  assert.deepEqual({ ...after, publishedAt: undefined, expiresAt: undefined }, { ...before, publishedAt: undefined, expiresAt: undefined });
  assert.equal(after.version, '0.2.0-alpha.28');
  assert.equal(after.publishedAt, now.toISOString());
  assert.equal(Date.parse(after.expiresAt) - Date.parse(after.publishedAt), 90 * 86400000);
  assert.deepEqual(Object.keys(after), ['format', 'channel', 'version', 'publishedAt', 'expiresAt', 'assets']);
  assert.deepEqual(json, canonical(after));
  assert.equal(checkResigned(old.json, old.sig, json, sig, trust, { now }).expiresAt, after.expiresAt);
  // Re-signing a re-signed feed works the same.
  const again = new Date(now.getTime() + 86400000);
  assert.equal(verify(resignFrozen(json, sig, { privateKey, trust, now: again }).json, resignFrozen(json, sig, { privateKey, trust, now: again }).sig, trust, { now: again }).publishedAt, again.toISOString());
});

test('resign refuses a bad signature, a missing or malformed frozen feed, another version and an unpinned signer', async () => {
  const { privateKey, trust } = testKey();
  const other = testKey();
  const old = await frozenFeed({ privateKey, trust });
  const now = new Date(FIXTURE_NOW.getTime() + 86400000);
  // Signed by a key the trust does not pin, or tampered with after signing.
  const forged = await frozenFeed(other);
  assert.throws(() => resignFrozen(forged.json, forged.sig, { privateKey, trust, now }), /does not verify under the pinned keys/);
  const tampered = Buffer.from(old.json.toString().replace('"size":', '"size":1'));
  assert.throws(() => resignFrozen(tampered, old.sig, { privateKey, trust, now }), /does not verify under the pinned keys/);
  // Missing (no document or no signature) or malformed.
  assert.throws(() => resignFrozen(null, old.sig, { privateKey, trust, now }), /frozen format-1 feed or its signature is missing/);
  assert.throws(() => resignFrozen(old.json, null, { privateKey, trust, now }), /frozen format-1 feed or its signature is missing/);
  assert.throws(() => resignFrozen(old.json, Buffer.from('not a signature\n'), { privateKey, trust, now }), /malformed feed signature/);
  const extra = resign({ ...JSON.parse(old.json), note: 'x' }, privateKey);
  assert.throws(() => resignFrozen(extra.json, extra.sig, { privateKey, trust, now }), /format-1 fields/);
  // A format-2 document is not the frozen feed.
  const two = await build(await assetsDir(FROZEN_GPUI_VERSION), FROZEN_GPUI_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag: `desktop-gpui-v${FROZEN_GPUI_VERSION}` });
  assert.throws(() => resignFrozen(two.json, two.sig, { privateKey, trust, now }), /format-1 fields/);
  // Another version: an older release's feed (a rolled-back branch) is never re-signed.
  const older = await frozenFeed({ privateKey, trust, version: '0.2.0-alpha.27' });
  assert.throws(() => resignFrozen(older.json, older.sig, { privateKey, trust, now }), /names 0\.2\.0-alpha\.27, not the last desktop-gpui-v release 0\.2\.0-alpha\.28/);
  // Dated in the future, or signed by an unpinned key.
  assert.throws(() => resignFrozen(old.json, old.sig, { privateKey, trust, now: new Date(FIXTURE_NOW.getTime() - 86400000) }), /expired or its dates are invalid/);
  assert.throws(() => resignFrozen(old.json, old.sig, { privateKey: other.privateKey, trust, now }), /not a pinned metadata key/);
});

test('checkResigned refuses a re-signed feed that changes more than its dates or goes back in time', async () => {
  const { privateKey, trust } = testKey();
  const old = await frozenFeed({ privateKey, trust });
  const now = new Date(FIXTURE_NOW.getTime() + 86400000);
  const good = resignFrozen(old.json, old.sig, { privateKey, trust, now });
  checkResigned(old.json, old.sig, good.json, good.sig, trust, { now });
  // Same bytes (a re-run of the feed job finds its own re-sign on the branch).
  checkResigned(good.json, good.sig, good.json, good.sig, trust, { now });
  const doc = JSON.parse(good.json);
  const changed = resign({ ...doc, assets: doc.assets.map((a, i) => (i ? a : { ...a, size: a.size + 1 })) }, privateKey);
  assert.throws(() => checkResigned(old.json, old.sig, changed.json, changed.sig, trust, { now }), /changes more than its dates/);
  const back = resign({ ...JSON.parse(old.json), publishedAt: new Date(FIXTURE_NOW.getTime() - 60000).toISOString() }, privateKey);
  assert.throws(() => checkResigned(old.json, old.sig, back.json, back.sig, trust, { now }), /dated before the frozen one/);
  assert.throws(() => checkResigned(old.json, old.sig, null, good.sig, trust, { now }), /re-signed format-1 feed or its signature is missing/);
  // The real CLI checks under the real pins, which the throwaway key is not; it names no path.
  const dir = await tempDir();
  for (const [name, bytes] of Object.entries({ 'old.json': old.json, 'old.sig': old.sig, 'new.json': good.json, 'new.sig': good.sig })) await writeFile(join(dir, name), bytes);
  const cli = spawnSync(process.execPath, [SCRIPT, 'check-resign', ...['old.json', 'old.sig', 'new.json', 'new.sig'].map((n) => join(dir, n))], { encoding: 'utf8' });
  assert.equal(cli.status, 1);
  assert.match(cli.stderr, /does not verify under the pinned keys/);
  assert.ok(!cli.stderr.includes(dir));
  const missing = spawnSync(process.execPath, [SCRIPT, 'check-resign', join(dir, 'nope.json'), join(dir, 'nope.sig'), join(dir, 'new.json'), join(dir, 'new.sig')], { encoding: 'utf8' });
  assert.equal(missing.status, 1);
  assert.match(missing.stderr, /frozen format-1 feed or its signature is missing/);
  assert.ok(!missing.stderr.includes(dir));
});

test('the format-2 feed lives at desktop/desktop-alpha.json', () => {
  assert.equal(feedName('alpha', 2), 'desktop-alpha.json');
  assert.equal(feedUrl('alpha', 2), 'https://dilla-chat.github.io/dilla/desktop/desktop-alpha.json');
  assert.equal(feedName('alpha', 1), 'desktop-gpui-alpha.json');
  assert.equal(feedUrl('alpha', 1), 'https://dilla-chat.github.io/dilla/gpui-alpha/desktop-gpui-alpha.json');
  assert.throws(() => feedName('alpha', 3), /format/);
  assert.throws(() => feedUrl('beta', 2), /never the beta channel/);
});

test('the Go format-2 cross-test fixture is this script\'s output under the throwaway test key', async () => {
  const privateKey = createPrivateKey(await readFile(join(FIXTURE, 'throwaway-test-key.pem')));
  const pub = await readFile(join(FIXTURE, 'throwaway-test-key.pub.pem'), 'utf8');
  const trust = parseTrust(JSON.stringify({ metadataKeys: [pub], channel: 'alpha' }));
  const tag = `desktop-v${FIXTURE_VERSION}`;
  const { json, sig } = await build(await assetsDir(), FIXTURE_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag });
  const jsonPath = join(FIXTURE, feedName('alpha', 2));
  if (process.env.DILLA_WRITE_GPUI_FEED_FIXTURE === '1') {
    await writeFile(jsonPath, json);
    await writeFile(jsonPath + '.sig', sig);
  }
  assert.deepEqual(await readFile(jsonPath), json);
  assert.deepEqual(await readFile(jsonPath + '.sig'), sig);
  assert.equal(JSON.parse(json).tag, tag);
});

// The Windows Store plan (Task 6): the optional `windowsStore` field, the Store page, after `assets`, only in the
// format-2 feed and only once the app is listed (the sign job passes --windows-store only then). The server (Task 7)
// accepts only https://apps.microsoft.com/detail/ plus 12 characters of [0-9A-Z]; build and verify hold the same shape.
const STORE_PAGE = 'https://apps.microsoft.com/detail/9MVL8G660SP7';
const FOREIGN_STORE_PAGES = [
  'http://apps.microsoft.com/detail/9MVL8G660SP7',
  'https://apps.microsoft.com.evil.example/detail/9MVL8G660SP7',
  'https://evil.example/detail/9MVL8G660SP7',
  'https://apps.microsoft.com/detail/9MVL8G660SP',
  'https://apps.microsoft.com/detail/9MVL8G660SP7A',
  'https://apps.microsoft.com/detail/9mvl8g660sp7',
  'https://apps.microsoft.com/detail/9MVL8G660SP7?x=1',
  'https://apps.microsoft.com/detail/9MVL8G660SP7/',
  'https://apps.microsoft.com/detail/9MVL8G660SP7\n',
  'ms-windows-store://pdp/?productid=9MVL8G660SP7',
  '',
];

test('listed_release_keeps_the_setup_asset', async () => {
  const { privateKey, trust } = testKey();
  const tag = `desktop-v${NEW_VERSION}`;
  const { json, sig } = await build(await assetsDir(NEW_VERSION), NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag, windowsStore: STORE_PAGE });
  const doc = JSON.parse(json);
  // windowsStore comes after assets, so every earlier byte is the unlisted document's.
  assert.deepEqual(Object.keys(doc), ['format', 'channel', 'version', 'tag', 'publishedAt', 'expiresAt', 'assets', 'windowsStore']);
  assert.equal(doc.windowsStore, STORE_PAGE);
  // The bridge for installer copies: the win setup asset stays in the listed feed.
  assert.ok(doc.assets.some((a) => a.name === `dilla-${NEW_VERSION}-win-x64-setup.exe`));
  assert.deepEqual(doc.assets.map((a) => a.name), assetNames(NEW_VERSION));
  assert.equal(verify(json, sig, trust, { now: FIXTURE_NOW, format: 2 }).windowsStore, STORE_PAGE);
  // Unlisted (the field absent): the document is exactly today's.
  const plain = await build(await assetsDir(NEW_VERSION), NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag });
  assert.ok(!('windowsStore' in JSON.parse(plain.json)));
  assert.equal(json.toString(), plain.json.toString().replace(/}\n$/, `,"windowsStore":"${STORE_PAGE}"}\n`));
  // Never in the format-1 feed, and never a foreign link.
  await assert.rejects(build(await assetsDir(NEW_VERSION), NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, windowsStore: STORE_PAGE }), /format-1 feed carries no windowsStore/);
  for (const bad of [...FOREIGN_STORE_PAGES, 7, null]) {
    await assert.rejects(build(await assetsDir(NEW_VERSION), NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag, windowsStore: bad }), /windowsStore is not a Microsoft Store page/, String(bad));
  }
});

test('verify_refuses_a_foreign_store_url', async () => {
  const { privateKey, trust } = testKey();
  const { json } = await build(await assetsDir(NEW_VERSION), NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW, format: 2, tag: `desktop-v${NEW_VERSION}` });
  const doc = JSON.parse(json);
  for (const bad of [...FOREIGN_STORE_PAGES, 7, null, ['x']]) {
    const signed = resign({ ...doc, windowsStore: bad }, privateKey);
    assert.throws(() => verify(signed.json, signed.sig, trust, { now: FIXTURE_NOW, format: 2 }), (error) => /windowsStore is not a Microsoft Store page/.test(error.message) && !error.message.includes('evil'), String(bad));
  }
  // The field is accepted only after assets, and only in format 2.
  const { assets, ...head } = doc;
  const early = resign({ ...head, windowsStore: STORE_PAGE, assets }, privateKey);
  assert.throws(() => verify(early.json, early.sig, trust, { now: FIXTURE_NOW, format: 2 }), /format-2 fields/);
  const one = await build(await assetsDir(NEW_VERSION), NEW_VERSION, 'alpha', { privateKey, trust, now: FIXTURE_NOW });
  const oneStore = resign({ ...JSON.parse(one.json), windowsStore: STORE_PAGE }, privateKey);
  assert.throws(() => verify(oneStore.json, oneStore.sig, trust, { now: FIXTURE_NOW }), /format-1 fields/);
});

test('the CLI takes --windows-store with --tag only, and buildCommand writes it into the format-2 feed alone', async () => {
  const { privateKey, trust } = testKey();
  const env = { DESKTOP_METADATA_KEY_A: privateKey.export({ type: 'pkcs8', format: 'der' }).toString('base64') };
  const out = await tempDir();
  await buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, out, { env, trust, now: FIXTURE_NOW, tag: `desktop-gpui-v${NEW_VERSION}`, windowsStore: STORE_PAGE });
  assert.equal(JSON.parse(await readFile(join(out, 'desktop-alpha.json'), 'utf8')).windowsStore, STORE_PAGE);
  assert.ok(!('windowsStore' in JSON.parse(await readFile(join(out, 'desktop-gpui-alpha.json'), 'utf8'))), 'the format-1 feed never carries it');
  const none = await tempDir();
  await assert.rejects(buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, none, { env, trust, now: FIXTURE_NOW, windowsStore: STORE_PAGE }), /only a tagged build/);
  await assert.rejects(buildCommand(await assetsDir(NEW_VERSION), NEW_VERSION, none, { env, trust, now: FIXTURE_NOW, tag: `desktop-gpui-v${NEW_VERSION}`, windowsStore: 'https://evil.example/detail/9MVL8G660SP7' }), /windowsStore/);
  assert.deepEqual(await readdir(none), []);
  // The real CLI parses the flag after --tag and after --frozen (and stops at the unpinned throwaway key, before writing).
  for (const extra of [['--windows-store', STORE_PAGE], ['--frozen', out, '--windows-store', STORE_PAGE]]) {
    const tag = extra[0] === '--frozen' ? `desktop-v${NEW_VERSION}` : `desktop-gpui-v${NEW_VERSION}`;
    const cli = spawnSync(process.execPath, [SCRIPT, 'build', await assetsDir(NEW_VERSION), NEW_VERSION, await tempDir(), '--tag', tag, ...extra], { env: { ...process.env, ...env }, encoding: 'utf8' });
    assert.equal(cli.status, 1, cli.stderr);
    assert.match(cli.stderr, /not a pinned metadata key/);
  }
  for (const bad of [['--windows-store', STORE_PAGE], ['--tag', 'x', '--windows-store'], ['--tag', 'x', '--windows-store', STORE_PAGE, '--windows-store', STORE_PAGE], ['--tag', 'x', '--windows-stor', STORE_PAGE]]) {
    assert.equal(spawnSync(process.execPath, [SCRIPT, 'build', 'a', 'b', 'c', ...bad], { encoding: 'utf8' }).status, 2, bad.join(' '));
  }
});
