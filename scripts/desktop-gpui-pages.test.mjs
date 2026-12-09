// Tests for scripts/desktop-gpui-pages.mjs (GPUI release plan, Task 10). The live site is a fake fetch; every key is a
// throwaway generated here.
import assert from 'node:assert/strict';
import { generateKeyPairSync, sign } from 'node:crypto';
import { mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';

import { assetNames, build as buildFeed, parseTrust } from './desktop-gpui-feed.mjs';
import { BETA_FILES, BETA5_SPARKLE_KEY, SITE, build, checkBeta, gpuiFiles, verify } from './desktop-gpui-pages.mjs';
import { FEED_FILES as RELEASES_FILES, build as buildReleases, entriesFrom } from './releases-feed.mjs';

const NOW = Date.parse('2026-11-16T00:00:00.000Z');
const ZIP = 'https://github.com/dilla-chat/dilla/releases/download/desktop-v0.1.0-beta.5/dilla-0.1.0-beta.5-mac-arm64.zip';

const temps = [];
after(async () => { for (const dir of temps) await rm(dir, { recursive: true, force: true }); });
async function tempDir() {
  const dir = await mkdtemp(join(tmpdir(), 'gpui-pages-'));
  temps.push(dir);
  return dir;
}

const metadata = generateKeyPairSync('ed25519');
const sparkle = generateKeyPairSync('ed25519');
const sparkleKey = Buffer.from(sparkle.publicKey.export({ format: 'jwk' }).x, 'base64url').toString('base64');
const trust = parseTrust(JSON.stringify({ metadataKeys: [metadata.publicKey.export({ type: 'spki', format: 'pem' })], channel: 'alpha' }));

/** beta.5-shaped live files: a pretty-printed signed feed and a Sparkle-signed appcast. */
function betaFiles({ publishedAt = '2026-11-12T03:10:00.359Z', expiresAt = '2027-02-10T03:10:00.359Z', channel = 'beta', key = metadata.privateKey, appcastUrl = ZIP } = {}) {
  const sparkleSignature = Buffer.alloc(64, 7).toString('base64');
  const doc = {
    format: 1, version: '0.1.0-beta.5', channel, publishedAt, expiresAt,
    assets: [{ name: 'dilla-0.1.0-beta.5-mac-arm64.zip', size: 1234, sha512: Buffer.alloc(64, 1).toString('base64') }],
    artifacts: [{ platform: 'darwin', arch: 'arm64', url: ZIP, size: 1234, sha512: Buffer.alloc(64, 1).toString('base64'), sparkleSignature }],
  };
  const json = Buffer.from(JSON.stringify(doc, null, 2) + '\n');
  const sig = Buffer.from(sign(null, json, key).toString('base64') + '\n');
  const body = Buffer.from('<?xml version="1.0" encoding="utf-8"?>\n<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><title>Dilla desktop beta</title><item><title>Dilla 0.1.0-beta.5</title><sparkle:version>0.1.0b5</sparkle:version><sparkle:shortVersionString>0.1.0-beta.5</sparkle:shortVersionString>'
    + `<enclosure url="${appcastUrl}" sparkle:edSignature="${sparkleSignature}" length="1234" type="application/octet-stream" /></item></channel></rss>\n`);
  const appcast = Buffer.concat([body, Buffer.from(`<!-- sparkle-signatures:\nedSignature: ${sign(null, body, sparkle.privateKey).toString('base64')}\nlength: ${body.length}\n-->\n`)]);
  return new Map([[BETA_FILES[0], json], [BETA_FILES[1], sig], [BETA_FILES[2], appcast]]);
}

/** A fake live site serving `files` (path -> bytes, or a status number); records the requests. */
function fakeSite(files) {
  const requests = [];
  const fetchImpl = async (href, options) => {
    requests.push({ href, options });
    const url = new URL(href);
    assert.equal(url.origin + '/dilla/', SITE);
    assert.ok(url.searchParams.has('t'), 'every request busts the cache');
    const entry = files.get(url.pathname.slice('/dilla/'.length));
    if (typeof entry === 'number') return new Response('error', { status: entry });
    if (!entry) return new Response('not found', { status: 404 });
    return new Response(entry, { status: 200 });
  };
  return { fetchImpl, requests };
}

/** A signed GPUI feed. */
async function gpuiFeed({ version = '0.2.0-alpha.1', now = NOW, key = metadata.privateKey, pins = trust } = {}) {
  const assets = await tempDir();
  for (const name of assetNames(version)) await writeFile(join(assets, name), `asset ${name}\n`);
  return buildFeed(assets, version, 'alpha', { privateKey: key, trust: pins, now: new Date(now) });
}

/** A signed releases feed listing `tag`, signed at `now`. */
function releasesFeed({ tag = 'v0.1.0-gpui14', now = NOW } = {}) {
  const release = { tag_name: tag, name: tag, body: `notes of ${tag}\n`, draft: false, published_at: '2026-11-15T00:00:00Z' };
  return buildReleases(entriesFrom([release]), { privateKey: metadata.privateKey, trust, now: new Date(now) });
}

/** The signed directory of a run: the releases feed and, unless releases only, the GPUI feed. */
async function signedDir({ releasesOnly = false, releases = releasesFeed() } = {}) {
  const dir = await tempDir();
  await writeFile(join(dir, 'releases.json'), releases.json);
  await writeFile(join(dir, 'releases.json.sig'), releases.sig);
  if (releasesOnly) return { dir, releases };
  const { json, sig } = await gpuiFeed();
  await writeFile(join(dir, 'desktop-gpui-alpha.json'), json);
  await writeFile(join(dir, 'desktop-gpui-alpha.json.sig'), sig);
  return { dir, json, sig, releases };
}

const options = (fetchImpl) => ({ trust, fetchImpl, now: NOW, sparkleKey });

test('the beta file list is beta.5 pages-feed.mjs channelFiles("beta") and the Sparkle pin is beta.5\'s', () => {
  assert.deepEqual(BETA_FILES, ['beta/desktop-beta.json', 'beta/desktop-beta.json.sig', 'beta/appcast-arm64.xml']);
  assert.equal(Buffer.from(BETA5_SPARKLE_KEY, 'base64').length, 32);
  assert.deepEqual(gpuiFiles('alpha'), ['gpui-alpha/desktop-gpui-alpha.json', 'gpui-alpha/desktop-gpui-alpha.json.sig']);
  assert.deepEqual(RELEASES_FILES, ['releases/releases.json', 'releases/releases.json.sig']);
});

test('build copies the live beta files byte for byte and adds the signed GPUI and releases feeds', async () => {
  const beta = betaFiles();
  const { fetchImpl, requests } = fakeSite(beta);
  const signed = await signedDir();
  const site = join(await tempDir(), 'site');
  const result = await build(signed.dir, site, options(fetchImpl));
  assert.deepEqual(result.beta, { version: '0.1.0-beta.5', expiresAt: '2027-02-10T03:10:00.359Z', expired: false });
  assert.deepEqual(result.gpui, { channel: 'alpha', version: '0.2.0-alpha.1', carried: false, expired: false });
  assert.deepEqual(result.releases, { publishedAt: new Date(NOW).toISOString(), count: 1, live: false });
  assert.deepEqual(result.files.sort(), [...BETA_FILES, ...gpuiFiles('alpha'), ...RELEASES_FILES].sort());
  for (const [path, bytes] of beta) assert.ok((await readFile(join(site, path))).equals(bytes), path);
  assert.ok((await readFile(join(site, 'gpui-alpha/desktop-gpui-alpha.json'))).equals(signed.json));
  assert.ok((await readFile(join(site, 'gpui-alpha/desktop-gpui-alpha.json.sig'))).equals(signed.sig));
  assert.ok((await readFile(join(site, 'releases/releases.json'))).equals(signed.releases.json));
  assert.ok((await readFile(join(site, 'releases/releases.json.sig'))).equals(signed.releases.sig));
  assert.deepEqual((await readdir(site)).sort(), ['beta', 'gpui-alpha', 'releases']);
  // The three beta files and the live releases feed (none yet).
  assert.equal(requests.length, 5);
  for (const { options: init } of requests) {
    assert.equal(init.redirect, 'error');
    assert.equal(init.cache, 'no-store');
  }
});

async function refuses(files, pattern, { signed, releasesOnly = false } = {}) {
  const { fetchImpl } = fakeSite(files);
  const site = join(await tempDir(), 'site');
  await assert.rejects(build((signed ?? (await signedDir({ releasesOnly }))).dir, site, { ...options(fetchImpl), releasesOnly }), pattern);
  await assert.rejects(readdir(site), { code: 'ENOENT' }, 'nothing is written on refusal');
}

test('build refuses a tampered beta feed, signature or appcast', async () => {
  const flip = (path, edit) => { const files = betaFiles(); files.set(path, edit(Buffer.from(files.get(path)))); return files; };
  await refuses(flip(BETA_FILES[0], (b) => Buffer.from(b.toString().replace('0.1.0-beta.5', '0.1.0-beta.6'))), /signature does not verify/);
  await refuses(flip(BETA_FILES[0], (b) => Buffer.concat([b, Buffer.from(' ')])), /signature does not verify/);
  await refuses(flip(BETA_FILES[1], (b) => { b[3] = b[3] === 65 ? 66 : 65; return b; }), /signature does not verify|malformed/);
  await refuses(flip(BETA_FILES[1], () => Buffer.from('not a signature\n')), /malformed beta feed signature/);
  await refuses(flip(BETA_FILES[2], (b) => Buffer.from(b.toString().replace('length="1234"', 'length="1235"'))), /Sparkle signature/);
  await refuses(flip(BETA_FILES[2], (b) => Buffer.from(b.toString().replace(/<!-- sparkle-signatures:[\s\S]*$/, ''))), /not signed/);
});

test('build refuses a beta feed signed by another key or for another channel', async () => {
  await refuses(betaFiles({ key: generateKeyPairSync('ed25519').privateKey }), /signature does not verify/);
  await refuses(betaFiles({ channel: 'alpha' }), /not a beta release/);
  await refuses(betaFiles({ appcastUrl: 'https://example.invalid/evil.zip' }), /does not point at the signed feed's macOS update/);
  await refuses(betaFiles({ publishedAt: '2026-12-01T00:00:00.000Z', expiresAt: '2027-01-01T00:00:00.000Z' }), /dates are invalid/);
});

test('build reports an expired but authentic beta feed and keeps its bytes', async () => {
  const beta = betaFiles({ publishedAt: '2026-08-01T00:00:00.000Z', expiresAt: '2026-10-30T00:00:00.000Z' });
  const { fetchImpl } = fakeSite(beta);
  const site = join(await tempDir(), 'site');
  const result = await build((await signedDir()).dir, site, options(fetchImpl));
  assert.deepEqual(result.beta, { version: '0.1.0-beta.5', expiresAt: '2026-10-30T00:00:00.000Z', expired: true });
  for (const [path, bytes] of beta) assert.ok((await readFile(join(site, path))).equals(bytes), path);
});

test('build refuses a missing or unreadable live file', async () => {
  for (const path of BETA_FILES) {
    const files = betaFiles();
    files.delete(path);
    await refuses(files, new RegExp(`does not serve ${path}`));
  }
  const failing = betaFiles();
  failing.set(BETA_FILES[2], 503);
  await refuses(failing, /HTTP 503/);
});

test('build refuses when the fetch fails (a redirect is an error)', async () => {
  const site = join(await tempDir(), 'site');
  const fetchImpl = async () => { throw new TypeError('fetch failed: redirect mode is set to error'); };
  await assert.rejects(build((await signedDir()).dir, site, options(fetchImpl)), /cannot read beta\/desktop-beta.json from the live site: fetch failed/);
});

test('build refuses a missing or tampered signed GPUI feed and a non-empty site directory', async () => {
  const empty = await tempDir();
  await refuses(betaFiles(), /lacks desktop-gpui-alpha.json/, { signed: { dir: empty } });
  const signed = await signedDir();
  const json = await readFile(join(signed.dir, 'desktop-gpui-alpha.json'));
  await writeFile(join(signed.dir, 'desktop-gpui-alpha.json'), Buffer.from(json.toString().replace('0.2.0-alpha.1', '0.2.0-alpha.2')));
  await refuses(betaFiles(), /signature does not verify/, { signed });

  const site = await tempDir();
  await writeFile(join(site, 'stale'), 'x');
  const { fetchImpl } = fakeSite(betaFiles());
  await assert.rejects(build((await signedDir()).dir, site, options(fetchImpl)), /not empty/);
});

test('checkBeta needs every file and a pinned key', () => {
  const files = betaFiles();
  assert.throws(() => checkBeta(files, { keys: [], sparkleKey, now: NOW }), /no pinned metadata key/);
  files.delete(BETA_FILES[2]);
  assert.throws(() => checkBeta(files, { keys: trust.keys, sparkleKey, now: NOW }), /missing beta\/appcast-arm64.xml/);
});

test('verify passes once the live site serves the built site, and fails while it does not', async () => {
  const beta = betaFiles();
  const signed = await signedDir();
  const site = join(await tempDir(), 'site');
  await build(signed.dir, site, options(fakeSite(beta).fetchImpl));

  const live = new Map(beta);
  live.set('gpui-alpha/desktop-gpui-alpha.json', signed.json);
  live.set('gpui-alpha/desktop-gpui-alpha.json.sig', signed.sig);
  live.set(RELEASES_FILES[0], signed.releases.json);
  live.set(RELEASES_FILES[1], signed.releases.sig);
  let sleeps = 0;
  const report = await verify(signed.dir, { siteDir: site, trust, sparkleKey, now: NOW, fetchImpl: fakeSite(live).fetchImpl, sleep: async () => { sleeps++; } });
  assert.equal(report.version, '0.1.0-beta.5');
  assert.equal(sleeps, 0);

  // Not deployed yet (the GPUI feed is missing), then deployed: verify waits.
  let calls = 0;
  const pending = fakeSite(live).fetchImpl;
  const delayed = async (href, init) => (++calls <= 5 && href.includes('gpui-alpha') ? new Response('', { status: 404 }) : pending(href, init));
  await verify(signed.dir, { siteDir: site, trust, sparkleKey, now: NOW, fetchImpl: delayed, sleep: async () => { sleeps++; } });
  assert.equal(sleeps, 1);

  const stale = new Map(live);
  stale.set('gpui-alpha/desktop-gpui-alpha.json.sig', Buffer.from('stale\n'));
  await assert.rejects(verify(signed.dir, { siteDir: site, trust, sparkleKey, now: NOW, fetchImpl: fakeSite(stale).fetchImpl, attempts: 3, sleep: async () => {} }), /does not serve the built gpui-alpha\/desktop-gpui-alpha.json.sig/);

  const defaced = new Map(live);
  defaced.set(BETA_FILES[0], Buffer.concat([beta.get(BETA_FILES[0]), Buffer.from('\n')]));
  await assert.rejects(verify(signed.dir, { siteDir: site, trust, sparkleKey, now: NOW, fetchImpl: fakeSite(defaced).fetchImpl, attempts: 2, sleep: async () => {} }), /signature does not verify/);
});

/** The live site after a desktop release: beta, a GPUI feed and a releases feed, all signed. */
async function liveSite({ gpui, releases = releasesFeed({ now: NOW - 86400000 }) } = {}) {
  const live = betaFiles();
  const feed = gpui ?? (await gpuiFeed({ now: NOW - 86400000 }));
  live.set('gpui-alpha/desktop-gpui-alpha.json', feed.json);
  live.set('gpui-alpha/desktop-gpui-alpha.json.sig', feed.sig);
  live.set(RELEASES_FILES[0], releases.json);
  live.set(RELEASES_FILES[1], releases.sig);
  return live;
}

test('releases-only build keeps gpui-alpha and beta byte for byte', async () => {
  const live = await liveSite();
  const { fetchImpl } = fakeSite(live);
  const signed = await signedDir({ releasesOnly: true, releases: releasesFeed({ tag: 'v0.1.0-gpui15' }) });
  const site = join(await tempDir(), 'site');
  const result = await build(signed.dir, site, { ...options(fetchImpl), releasesOnly: true });
  assert.deepEqual(result.gpui, { channel: 'alpha', version: '0.2.0-alpha.1', carried: true, expired: false });
  assert.deepEqual(result.releases, { publishedAt: new Date(NOW).toISOString(), count: 1, live: false });
  assert.deepEqual(result.files.sort(), [...BETA_FILES, ...gpuiFiles('alpha'), ...RELEASES_FILES].sort());
  for (const path of [...BETA_FILES, ...gpuiFiles('alpha')]) assert.ok((await readFile(join(site, path))).equals(live.get(path)), path);
  assert.ok((await readFile(join(site, RELEASES_FILES[0]))).equals(signed.releases.json));
  assert.ok((await readFile(join(site, RELEASES_FILES[1]))).equals(signed.releases.sig));

  // The live site then serves exactly the built one.
  const after = new Map(live);
  after.set(RELEASES_FILES[0], signed.releases.json);
  after.set(RELEASES_FILES[1], signed.releases.sig);
  await verify(signed.dir, { siteDir: site, trust, sparkleKey, now: NOW, fetchImpl: fakeSite(after).fetchImpl, sleep: async () => {} });
  await assert.rejects(verify(signed.dir, { siteDir: site, trust, sparkleKey, now: NOW, fetchImpl: fakeSite(live).fetchImpl, attempts: 2, sleep: async () => {} }), /does not serve the built releases\/releases.json/);
});

test('refuses a live gpui-alpha that does not verify', async () => {
  const other = generateKeyPairSync('ed25519');
  const otherTrust = parseTrust(JSON.stringify({ metadataKeys: [other.publicKey.export({ type: 'spki', format: 'pem' })], channel: 'alpha' }));
  await refuses(await liveSite({ gpui: await gpuiFeed({ key: other.privateKey, pins: otherTrust }) }), /signature does not verify/, { releasesOnly: true });
  const tampered = await liveSite();
  tampered.set('gpui-alpha/desktop-gpui-alpha.json', Buffer.from(tampered.get('gpui-alpha/desktop-gpui-alpha.json').toString().replace('0.2.0-alpha.1', '0.2.0-alpha.2')));
  await refuses(tampered, /signature does not verify/, { releasesOnly: true });
  const missing = await liveSite();
  missing.delete('gpui-alpha/desktop-gpui-alpha.json.sig');
  await refuses(missing, /does not serve gpui-alpha\/desktop-gpui-alpha.json.sig/, { releasesOnly: true });
  const future = await liveSite({ gpui: await gpuiFeed({ now: NOW + 3600000 }) });
  await refuses(future, /expired or its dates are invalid/, { releasesOnly: true });
});

test('releases-only build reports an expired but authentic gpui-alpha and keeps its bytes', async () => {
  const old = await gpuiFeed({ now: NOW - 91 * 86400000 });
  const live = await liveSite({ gpui: old });
  const site = join(await tempDir(), 'site');
  const result = await build((await signedDir({ releasesOnly: true })).dir, site, { ...options(fakeSite(live).fetchImpl), releasesOnly: true });
  assert.deepEqual(result.gpui, { channel: 'alpha', version: '0.2.0-alpha.1', carried: true, expired: true });
  assert.ok((await readFile(join(site, 'gpui-alpha/desktop-gpui-alpha.json'))).equals(old.json));
});

test('build keeps the live releases feed when it was signed later, and ignores a live one that does not verify', async () => {
  const newer = releasesFeed({ tag: 'v0.1.0-gpui16', now: NOW + 60000 });
  const live = await liveSite({ releases: newer });
  const signed = await signedDir();
  const site = join(await tempDir(), 'site');
  const result = await build(signed.dir, site, { ...options(fakeSite(live).fetchImpl), now: NOW + 120000 });
  assert.deepEqual(result.releases, { publishedAt: new Date(NOW + 60000).toISOString(), count: 1, live: true });
  assert.ok((await readFile(join(site, RELEASES_FILES[0]))).equals(newer.json));
  assert.ok((await readFile(join(site, RELEASES_FILES[1]))).equals(newer.sig));

  const forged = await liveSite({ releases: newer });
  forged.set(RELEASES_FILES[1], Buffer.from(sign(null, newer.json, generateKeyPairSync('ed25519').privateKey).toString('base64') + '\n'));
  const site2 = join(await tempDir(), 'site');
  const result2 = await build(signed.dir, site2, { ...options(fakeSite(forged).fetchImpl), now: NOW + 120000 });
  assert.equal(result2.releases.live, false);
  assert.ok((await readFile(join(site2, RELEASES_FILES[0]))).equals(signed.releases.json));
});

test('build refuses a missing or tampered signed releases feed', async () => {
  const signed = await signedDir();
  await writeFile(join(signed.dir, 'releases.json'), Buffer.from((await readFile(join(signed.dir, 'releases.json'))).toString().replace('gpui14', 'gpui99')));
  await refuses(betaFiles(), /feed signature does not verify/, { signed });
  const only = await signedDir();
  await rm(join(only.dir, 'releases.json.sig'));
  await refuses(betaFiles(), /lacks releases.json/, { signed: only });
});

/**
 * The site as a releases-only run built and deployed it: the live gpui-alpha 0.2.0-alpha.1 kept, releases listing
 * v0.1.0-gpui15 (published 2026-11-15), signed at NOW. `check(truth)` verifies it against that API answer.
 */
async function deployedReleasesOnly() {
  const live = await liveSite();
  const signed = await signedDir({ releasesOnly: true, releases: releasesFeed({ tag: 'v0.1.0-gpui15' }) });
  const site = join(await tempDir(), 'site');
  await build(signed.dir, site, { ...options(fakeSite(live).fetchImpl), releasesOnly: true });
  const deployed = new Map(live);
  deployed.set(RELEASES_FILES[0], signed.releases.json);
  deployed.set(RELEASES_FILES[1], signed.releases.sig);
  const warnings = [];
  const check = (truth) => verify(signed.dir, { siteDir: site, trust, sparkleKey, now: NOW, fetchImpl: fakeSite(deployed).fetchImpl, sleep: async () => {}, truth: async () => truth, warn: (line) => warnings.push(line) });
  return { signed, site, deployed, check, warnings };
}

test('a_release_published_after_the_signed_list_warns_not_fails', async () => {
  const { check, warnings } = await deployedReleasesOnly();
  const AFTER = new Date(NOW + 60000).toISOString(); // published after this run signed its list (NOW)
  const OLD = '2026-11-15T00:00:00Z';
  // A server release landed mid-run: its own releases-only feed job follows and checks again.
  await check({ releaseTags: ['v0.1.0-gpui16', 'v0.1.0-gpui15'], desktopVersion: null, publishedAt: { 'v0.1.0-gpui16': AFTER, 'v0.1.0-gpui15': OLD } });
  // A desktop release landed mid-run: its own feed job deploys its gpui-alpha and checks again.
  await check({ releaseTags: ['desktop-gpui-v0.2.0-alpha.2', 'v0.1.0-gpui15'], desktopVersion: '0.2.0-alpha.2', desktopTag: 'desktop-gpui-v0.2.0-alpha.2', publishedAt: { 'desktop-gpui-v0.2.0-alpha.2': AFTER, 'v0.1.0-gpui15': OLD } });
  assert.deepEqual(warnings, [
    'v0.1.0-gpui16 was published after this run signed its releases list; the feed job queued after this one checks it',
    'desktop release 0.2.0-alpha.2 was published after this run signed its releases list; its own feed job deploys and checks it',
    'desktop-gpui-v0.2.0-alpha.2 was published after this run signed its releases list; the feed job queued after this one checks it',
  ]);
});

test('a stale older entry still fails the deploy check', async () => {
  const { check } = await deployedReleasesOnly();
  const AFTER = new Date(NOW + 60000).toISOString();
  const BEFORE = '2026-11-15T12:00:00Z'; // published before this run signed its list, yet missing from it
  await assert.rejects(check({ releaseTags: ['v0.1.0-gpui16', 'v0.1.0-gpui15'], desktopVersion: null, publishedAt: { 'v0.1.0-gpui16': BEFORE, 'v0.1.0-gpui15': '2026-11-15T00:00:00Z' } }), /missing v0\.1\.0-gpui16/);
  // A newer release does not excuse an older one missing.
  await assert.rejects(check({ releaseTags: ['v0.1.0-gpui17', 'v0.1.0-gpui16', 'v0.1.0-gpui15'], desktopVersion: null, publishedAt: { 'v0.1.0-gpui17': AFTER, 'v0.1.0-gpui16': BEFORE, 'v0.1.0-gpui15': '2026-11-15T00:00:00Z' } }), /missing v0\.1\.0-gpui16/);
  // A desktop release published before the list was signed, but not served: its feed was dropped.
  await assert.rejects(check({ releaseTags: ['v0.1.0-gpui15'], desktopVersion: '0.2.0-alpha.2', desktopTag: 'desktop-gpui-v0.2.0-alpha.2', publishedAt: { 'desktop-gpui-v0.2.0-alpha.2': BEFORE } }), /re-run the cancelled feed job/);
  // An entry the API no longer lists as vetted still fails.
  await assert.rejects(check({ releaseTags: [], desktopVersion: null, publishedAt: {} }), /not vetted or no longer newest: v0\.1\.0-gpui15/);
});

test('verify fails loudly when a cancelled deploy dropped a feed', async () => {
  const { signed, site, deployed, check } = await deployedReleasesOnly();

  // The API agrees: it passes.
  await check({ releaseTags: ['v0.1.0-gpui15'], desktopVersion: '0.2.0-alpha.1' });
  await check({ releaseTags: ['v0.1.0-gpui15'], desktopVersion: null });
  // A newer desktop release is published, but its feed job was cancelled: gpui-alpha is stale.
  await assert.rejects(check({ releaseTags: ['v0.1.0-gpui15'], desktopVersion: '0.2.0-alpha.2' }), /gpui-alpha serves 0\.2\.0-alpha\.1, but the newest vetted desktop release is 0\.2\.0-alpha\.2.*re-run the cancelled feed job/);
  // A server release is missing from the deployed list: a releases-only feed was cancelled.
  await assert.rejects(check({ releaseTags: ['v0.1.0-gpui16', 'v0.1.0-gpui15'], desktopVersion: '0.2.0-alpha.1' }), /releases\.json does not list the newest vetted releases \(missing v0\.1\.0-gpui16\).*re-sign the releases feed/);
  // A truth check that cannot reach the API fails too.
  await assert.rejects(verify(signed.dir, { siteDir: site, trust, sparkleKey, now: NOW, fetchImpl: fakeSite(deployed).fetchImpl, sleep: async () => {}, truth: async () => { throw new Error('GitHub API GET /repos failed (500)'); } }), /failed \(500\)/);
});
