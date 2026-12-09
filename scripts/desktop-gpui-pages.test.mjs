// Tests for scripts/desktop-gpui-pages.mjs (GPUI release plan, Task 10; release split, Task 9). The live site is a fake
// fetch; every key is a throwaway generated in pages-test-fixtures.mjs.
import assert from 'node:assert/strict';
import { generateKeyPairSync, sign } from 'node:crypto';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { after, test } from 'node:test';

import { parseTrust } from './desktop-gpui-feed.mjs';
import { BETA_FILES, BETA5_SPARKLE_KEY, PAGES_FOLDERS, checkBeta, checkLiveGpui, checkTruth, fetchLive, gpuiFiles, releasesFolder, verify } from './desktop-gpui-pages.mjs';
import * as pages from './desktop-gpui-pages.mjs';
import { NOW, betaFiles, cleanTemps, fakeSite, gpuiFeed, releasesFeed, sparkleKey, tempDir, trust } from './pages-test-fixtures.mjs';
import { FEED_FILES as RELEASES_FILES } from './releases-feed.mjs';

after(cleanTemps);

const DESKTOP_FILES = ['desktop/desktop-alpha.json', 'desktop/desktop-alpha.json.sig'];

test('the beta file list is beta.5 pages-feed.mjs channelFiles("beta") and the Sparkle pin is beta.5\'s', () => {
  assert.deepEqual(BETA_FILES, ['beta/desktop-beta.json', 'beta/desktop-beta.json.sig', 'beta/appcast-arm64.xml']);
  assert.equal(Buffer.from(BETA5_SPARKLE_KEY, 'base64').length, 32);
  assert.deepEqual(gpuiFiles('alpha'), ['gpui-alpha/desktop-gpui-alpha.json', 'gpui-alpha/desktop-gpui-alpha.json.sig']);
  assert.deepEqual(RELEASES_FILES, ['releases/releases.json', 'releases/releases.json.sig']);
  assert.deepEqual(Object.keys(PAGES_FOLDERS), ['gpui-alpha', 'desktop', 'releases']);
  assert.deepEqual(PAGES_FOLDERS.desktop.files('alpha'), DESKTOP_FILES);
});

// The release split: Pages is the gh-pages branch, one folder per workflow, so no whole-site build is left.
test('the whole-site builds are gone', () => {
  assert.equal(pages.build, undefined);
  assert.equal(pages.buildReleases, undefined);
});

test('checkBeta passes beta.5\'s files and refuses a tampered feed, signature or appcast', () => {
  const opts = { keys: trust.keys, sparkleKey, now: NOW };
  assert.deepEqual(checkBeta(betaFiles(), opts), { version: '0.1.0-beta.5', expiresAt: '2027-02-10T03:10:00.359Z', expired: false });
  const flip = (path, edit) => { const files = betaFiles(); files.set(path, edit(Buffer.from(files.get(path)))); return files; };
  assert.throws(() => checkBeta(flip(BETA_FILES[0], (b) => Buffer.from(b.toString().replace('0.1.0-beta.5', '0.1.0-beta.6'))), opts), /signature does not verify/);
  assert.throws(() => checkBeta(flip(BETA_FILES[0], (b) => Buffer.concat([b, Buffer.from(' ')])), opts), /signature does not verify/);
  assert.throws(() => checkBeta(flip(BETA_FILES[1], (b) => { b[3] = b[3] === 65 ? 66 : 65; return b; }), opts), /signature does not verify|malformed/);
  assert.throws(() => checkBeta(flip(BETA_FILES[1], () => Buffer.from('not a signature\n')), opts), /malformed beta feed signature/);
  assert.throws(() => checkBeta(flip(BETA_FILES[2], (b) => Buffer.from(b.toString().replace('length="1234"', 'length="1235"'))), opts), /Sparkle signature/);
  assert.throws(() => checkBeta(flip(BETA_FILES[2], (b) => Buffer.from(b.toString().replace(/<!-- sparkle-signatures:[\s\S]*$/, ''))), opts), /not signed/);
});

test('checkBeta refuses a beta feed signed by another key or for another channel, and reports an expired one', () => {
  const opts = { keys: trust.keys, sparkleKey, now: NOW };
  assert.throws(() => checkBeta(betaFiles({ key: generateKeyPairSync('ed25519').privateKey }), opts), /signature does not verify/);
  assert.throws(() => checkBeta(betaFiles({ channel: 'alpha' }), opts), /not a beta release/);
  assert.throws(() => checkBeta(betaFiles({ appcastUrl: 'https://example.invalid/evil.zip' }), opts), /does not point at the signed feed's macOS update/);
  assert.throws(() => checkBeta(betaFiles({ publishedAt: '2026-12-01T00:00:00.000Z', expiresAt: '2027-01-01T00:00:00.000Z' }), opts), /dates are invalid/);
  assert.deepEqual(checkBeta(betaFiles({ publishedAt: '2026-08-01T00:00:00.000Z', expiresAt: '2026-10-30T00:00:00.000Z' }), opts), { version: '0.1.0-beta.5', expiresAt: '2026-10-30T00:00:00.000Z', expired: true });
});

test('checkBeta needs every file and a pinned key', () => {
  const files = betaFiles();
  assert.throws(() => checkBeta(files, { keys: [], sparkleKey, now: NOW }), /no pinned metadata key/);
  files.delete(BETA_FILES[2]);
  assert.throws(() => checkBeta(files, { keys: trust.keys, sparkleKey, now: NOW }), /missing beta\/appcast-arm64.xml/);
});

test('fetchLive reads with no redirect and no cache, and refuses a missing, failing or unreachable file', async () => {
  const { fetchImpl, requests } = fakeSite(betaFiles());
  const files = await fetchLive(BETA_FILES, { fetchImpl, now: NOW });
  assert.deepEqual([...files.keys()], BETA_FILES);
  for (const { options } of requests) {
    assert.equal(options.redirect, 'error');
    assert.equal(options.cache, 'no-store');
  }
  for (const path of BETA_FILES) {
    const missing = betaFiles();
    missing.delete(path);
    await assert.rejects(fetchLive(BETA_FILES, { fetchImpl: fakeSite(missing).fetchImpl }), new RegExp(`does not serve ${path}`));
  }
  const failing = betaFiles();
  failing.set(BETA_FILES[2], 503);
  await assert.rejects(fetchLive(BETA_FILES, { fetchImpl: fakeSite(failing).fetchImpl }), /HTTP 503/);
  const throwing = async () => { throw new TypeError('fetch failed: redirect mode is set to error'); };
  await assert.rejects(fetchLive(BETA_FILES, { fetchImpl: throwing }), /cannot read beta\/desktop-beta.json from the live site: fetch failed/);
});

test('checkLiveGpui verifies a live gpui-alpha, reports an expired but authentic one and refuses a forged or future one', async () => {
  const at = (feed) => new Map([[gpuiFiles('alpha')[0], feed.json], [gpuiFiles('alpha')[1], feed.sig]]);
  assert.deepEqual(checkLiveGpui(at(await gpuiFeed({ now: NOW - 86400000 })), trust, NOW), { version: '0.2.0-alpha.1', expired: false });
  assert.deepEqual(checkLiveGpui(at(await gpuiFeed({ now: NOW - 91 * 86400000 })), trust, NOW), { version: '0.2.0-alpha.1', expired: true });
  const other = generateKeyPairSync('ed25519');
  const otherTrust = parseTrust(JSON.stringify({ metadataKeys: [other.publicKey.export({ type: 'spki', format: 'pem' })], channel: 'alpha' }));
  const forged = at(await gpuiFeed({ key: other.privateKey, pins: otherTrust }));
  assert.throws(() => checkLiveGpui(forged, trust, NOW), /signature does not verify/);
  const future = at(await gpuiFeed({ now: NOW + 3600000 }));
  assert.throws(() => checkLiveGpui(future, trust, NOW), /expired or its dates are invalid/);
});

/** A signed directory holding a releases feed. */
async function signedReleases(feed = releasesFeed()) {
  const dir = await tempDir();
  await writeFile(join(dir, 'releases.json'), feed.json);
  await writeFile(join(dir, 'releases.json.sig'), feed.sig);
  return dir;
}

test('releasesFolder commits this run\'s feed, or the branch\'s when it verifies and was signed later', async () => {
  const ours = releasesFeed({ tag: 'v0.1.0-gpui15' });
  const signed = await signedReleases(ours);
  // No releases/ on the branch yet, or an older one: this run's.
  for (const branch of [join(await tempDir(), 'releases'), await signedReleases(releasesFeed({ now: NOW - 60000 }))]) {
    const out = join(await tempDir(), 'out');
    assert.deepEqual(await releasesFolder(signed, branch, out, { trust, now: NOW }), { publishedAt: new Date(NOW).toISOString(), count: 1, kept: false });
    assert.ok((await readFile(join(out, 'releases.json'))).equals(ours.json));
    assert.ok((await readFile(join(out, 'releases.json.sig'))).equals(ours.sig));
    assert.deepEqual((await readdir(out)).sort(), ['releases.json', 'releases.json.sig']);
  }
  // The branch's, signed later.
  const newer = releasesFeed({ tag: 'v0.1.0-gpui16', now: NOW + 60000 });
  const out = join(await tempDir(), 'out');
  assert.deepEqual(await releasesFolder(signed, await signedReleases(newer), out, { trust, now: NOW + 120000 }), { publishedAt: new Date(NOW + 60000).toISOString(), count: 1, kept: true });
  assert.ok((await readFile(join(out, 'releases.json'))).equals(newer.json));
  // A later branch feed that does not verify is replaced.
  const forged = await signedReleases({ json: newer.json, sig: Buffer.from(sign(null, newer.json, generateKeyPairSync('ed25519').privateKey).toString('base64') + '\n') });
  const out2 = join(await tempDir(), 'out');
  assert.equal((await releasesFolder(signed, forged, out2, { trust, now: NOW + 120000 })).kept, false);
  assert.ok((await readFile(join(out2, 'releases.json'))).equals(ours.json));
});

test('releasesFolder refuses a missing or tampered signed feed and a non-empty output', async () => {
  const tampered = await signedReleases();
  await writeFile(join(tampered, 'releases.json'), Buffer.from((await readFile(join(tampered, 'releases.json'))).toString().replace('gpui14', 'gpui99')));
  await assert.rejects(releasesFolder(tampered, join(await tempDir(), 'none'), join(await tempDir(), 'out'), { trust, now: NOW }), /feed signature does not verify/);
  await assert.rejects(releasesFolder(await tempDir(), join(await tempDir(), 'none'), join(await tempDir(), 'out'), { trust, now: NOW }), /lacks releases.json/);
  const busy = await tempDir();
  await writeFile(join(busy, 'stale'), 'x');
  await assert.rejects(releasesFolder(await signedReleases(), join(await tempDir(), 'none'), busy, { trust, now: NOW }), /not empty/);
});

/** A gh-pages checkout holding `files` (path -> bytes). */
async function pagesDir(files) {
  const dir = await tempDir();
  for (const [path, bytes] of files) {
    await mkdir(join(dir, path, '..'), { recursive: true });
    await writeFile(join(dir, path), bytes);
  }
  return dir;
}

/** The files of a desktop release's commit: desktop/ (format 2) and, for a desktop-gpui-v tag, gpui-alpha/ (format 1). */
async function desktopCommit({ version = '0.2.0-alpha.28', gpui = true } = {}) {
  const tag = gpui ? `desktop-gpui-v${version}` : `desktop-v${version}`;
  const two = await gpuiFeed({ version, format: 2, tag });
  const files = new Map([[DESKTOP_FILES[0], two.json], [DESKTOP_FILES[1], two.sig]]);
  if (gpui) {
    const one = await gpuiFeed({ version });
    files.set(gpuiFiles('alpha')[0], one.json).set(gpuiFiles('alpha')[1], one.sig);
  }
  return files;
}

const quiet = { trust, now: NOW, sleep: async () => {} };

test('verify checks only the caller\'s folders, byte for byte, and waits for the push to be served', async () => {
  const files = await desktopCommit({ version: '0.2.0-alpha.29', gpui: false });
  const dir = await pagesDir(files);
  const { fetchImpl, requests } = fakeSite(files);
  assert.deepEqual(await verify(dir, ['desktop'], { ...quiet, fetchImpl }), { versions: { desktop: '0.2.0-alpha.29' } });
  // Only desktop/ is read from the live site: not beta/, gpui-alpha/ or releases/.
  assert.deepEqual([...new Set(requests.map(({ href }) => new URL(href).pathname))].sort(), DESKTOP_FILES.map((path) => `/dilla/${path}`).sort());

  // Not served yet, then served: verify waits.
  let calls = 0;
  let sleeps = 0;
  const delayed = async (href, init) => (++calls <= 1 ? new Response('', { status: 404 }) : fetchImpl(href, init));
  await verify(dir, ['desktop'], { ...quiet, fetchImpl: delayed, sleep: async () => { sleeps++; } });
  assert.equal(sleeps, 1);

  // A stale file fails once the attempts run out.
  const stale = new Map(files).set(DESKTOP_FILES[1], Buffer.from('stale\n'));
  await assert.rejects(verify(dir, ['desktop'], { ...quiet, fetchImpl: fakeSite(stale).fetchImpl, attempts: 3 }), /does not serve the committed desktop\/desktop-alpha.json.sig/);
});

test('verify checks desktop/ and gpui-alpha/ for a desktop-gpui-v release, and releases/ alone for the releases feed', async () => {
  const files = await desktopCommit();
  assert.deepEqual(await verify(await pagesDir(files), ['desktop', 'gpui-alpha'], { ...quiet, fetchImpl: fakeSite(files).fetchImpl }), { versions: { desktop: '0.2.0-alpha.28', 'gpui-alpha': '0.2.0-alpha.28' } });

  const feed = releasesFeed();
  const releases = new Map([[RELEASES_FILES[0], feed.json], [RELEASES_FILES[1], feed.sig]]);
  assert.deepEqual(await verify(await pagesDir(releases), ['releases'], { ...quiet, fetchImpl: fakeSite(releases).fetchImpl }), { versions: {}, releaseTags: ['v0.1.0-gpui14'], signedAt: new Date(NOW).toISOString() });
});

test('verify refuses an unknown or incomplete folder and a served feed that does not verify', async () => {
  const files = await desktopCommit({ gpui: false });
  const dir = await pagesDir(files);
  for (const folder of ['beta', '.', '../desktop']) await assert.rejects(verify(dir, [folder], { ...quiet, fetchImpl: fakeSite(files).fetchImpl }), /no workflow commits the folder/);
  await assert.rejects(verify(dir, [], quiet), /at least one folder/);
  await assert.rejects(verify(dir, ['gpui-alpha'], { ...quiet, fetchImpl: fakeSite(files).fetchImpl }), /committed gpui-alpha\/ does not hold exactly/);
  const extra = await pagesDir(new Map(files).set('desktop/stray', Buffer.from('x')));
  await assert.rejects(verify(extra, ['desktop'], { ...quiet, fetchImpl: fakeSite(files).fetchImpl }), /committed desktop\/ does not hold exactly/);
  // Committed and served alike, but signed by a key the pins do not hold.
  const other = generateKeyPairSync('ed25519');
  const otherTrust = parseTrust(JSON.stringify({ metadataKeys: [other.publicKey.export({ type: 'spki', format: 'pem' })], channel: 'alpha' }));
  const forged = await gpuiFeed({ version: '0.2.0-alpha.29', format: 2, tag: 'desktop-v0.2.0-alpha.29', key: other.privateKey, pins: otherTrust });
  const bad = new Map([[DESKTOP_FILES[0], forged.json], [DESKTOP_FILES[1], forged.sig]]);
  await assert.rejects(verify(await pagesDir(bad), ['desktop'], { ...quiet, fetchImpl: fakeSite(bad).fetchImpl, attempts: 2 }), /signature does not verify/);
});

/** The releases feed a releases-feed run committed: v0.1.0-gpui15 (published 2026-11-15), signed at NOW. */
async function committedReleases() {
  const feed = releasesFeed({ tag: 'v0.1.0-gpui15' });
  const files = new Map([[RELEASES_FILES[0], feed.json], [RELEASES_FILES[1], feed.sig]]);
  const dir = await pagesDir(files);
  const warnings = [];
  const check = (truth) => verify(dir, ['releases'], { ...quiet, fetchImpl: fakeSite(files).fetchImpl, truth: async () => truth, warn: (line) => warnings.push(line) });
  return { check, warnings };
}

test('a_release_published_after_the_signed_list_warns_not_fails', async () => {
  const { check, warnings } = await committedReleases();
  const AFTER = new Date(NOW + 60000).toISOString(); // published after this run signed its list (NOW)
  const OLD = '2026-11-15T00:00:00Z';
  // A server release landed mid-run: its own releases-feed run follows and checks again.
  await check({ releaseTags: ['v0.1.0-gpui16', 'v0.1.0-gpui15'], desktopVersion: null, publishedAt: { 'v0.1.0-gpui16': AFTER, 'v0.1.0-gpui15': OLD } });
  // The releases job checks the releases list only: a newer desktop release is desktop-sign's to check.
  await check({ releaseTags: ['desktop-v0.2.0-alpha.29', 'v0.1.0-gpui15'], desktopVersion: '0.2.0-alpha.29', desktopTag: 'desktop-v0.2.0-alpha.29', publishedAt: { 'desktop-v0.2.0-alpha.29': AFTER, 'v0.1.0-gpui15': OLD } });
  assert.deepEqual(warnings, [
    'v0.1.0-gpui16 was published after this run signed its releases list; the releases-feed run queued after this one checks it',
    'desktop-v0.2.0-alpha.29 was published after this run signed its releases list; the releases-feed run queued after this one checks it',
  ]);
});

test('a stale older entry still fails the releases check', async () => {
  const { check } = await committedReleases();
  const AFTER = new Date(NOW + 60000).toISOString();
  const BEFORE = '2026-11-15T12:00:00Z'; // published before this run signed its list, yet missing from it
  await assert.rejects(check({ releaseTags: ['v0.1.0-gpui16', 'v0.1.0-gpui15'], desktopVersion: null, publishedAt: { 'v0.1.0-gpui16': BEFORE, 'v0.1.0-gpui15': '2026-11-15T00:00:00Z' } }), /missing v0\.1\.0-gpui16.*re-run the releases feed workflow/);
  // A newer release does not excuse an older one missing.
  await assert.rejects(check({ releaseTags: ['v0.1.0-gpui17', 'v0.1.0-gpui16', 'v0.1.0-gpui15'], desktopVersion: null, publishedAt: { 'v0.1.0-gpui17': AFTER, 'v0.1.0-gpui16': BEFORE, 'v0.1.0-gpui15': '2026-11-15T00:00:00Z' } }), /missing v0\.1\.0-gpui16/);
  // An entry the API no longer lists as vetted still fails.
  await assert.rejects(check({ releaseTags: [], desktopVersion: null, publishedAt: {} }), /not vetted or no longer newest: v0\.1\.0-gpui15/);
});

test('verify fails loudly when a cancelled feed job dropped a desktop feed', async () => {
  const files = await desktopCommit({ version: '0.2.0-alpha.29', gpui: false });
  const dir = await pagesDir(files);
  const check = (truth) => verify(dir, ['desktop'], { ...quiet, fetchImpl: fakeSite(files).fetchImpl, truth: async () => truth });
  // The API agrees, or lists no desktop release: it passes.
  await check({ releaseTags: ['desktop-v0.2.0-alpha.29'], desktopVersion: '0.2.0-alpha.29', desktopTag: 'desktop-v0.2.0-alpha.29' });
  await check({ releaseTags: [], desktopVersion: null, desktopTag: null });
  // A newer desktop release is published, but its feed job was cancelled: desktop/ is stale.
  await assert.rejects(check({ releaseTags: ['desktop-v0.2.0-alpha.30'], desktopVersion: '0.2.0-alpha.30', desktopTag: 'desktop-v0.2.0-alpha.30', publishedAt: { 'desktop-v0.2.0-alpha.30': '2026-11-15T00:00:00Z' } }), /desktop\/ serves 0\.2\.0-alpha\.29, but the newest vetted desktop release is 0\.2\.0-alpha\.30.*re-run the cancelled feed job/);
  // A truth check that cannot reach the API fails too.
  await assert.rejects(verify(dir, ['desktop'], { ...quiet, fetchImpl: fakeSite(files).fetchImpl, truth: async () => { throw new Error('GitHub API GET /repos failed (500)'); } }), /failed \(500\)/);
});

// Fix round 2: a desktop-sign feed job cancelled in the pages group (its run then ends cancelled and starts no
// releases-feed run) leaves desktop/ stale; the next releases-feed pages job's --watch-desktop check catches it.
test('the releases job also checks the live desktop feed it does not commit: stale fails, published after warns', async () => {
  const feed = releasesFeed({ tag: 'v0.1.0-gpui15' }); // signed at NOW
  const releases = new Map([[RELEASES_FILES[0], feed.json], [RELEASES_FILES[1], feed.sig]]);
  const dir = await pagesDir(releases);
  const live = new Map([...releases, ...(await desktopCommit({ version: '0.2.0-alpha.29', gpui: false }))]);
  const warnings = [];
  const check = (truth, site = live) => verify(dir, ['releases'], { ...quiet, watchDesktop: true, fetchImpl: fakeSite(site).fetchImpl, truth: async () => truth, warn: (line) => warnings.push(line) });
  const BEFORE = '2026-11-15T12:00:00Z';
  const AFTER = new Date(NOW + 60000).toISOString();
  const truth = (desktop, at) => ({ releaseTags: [`desktop-v${desktop}`, 'v0.1.0-gpui15'].slice(desktop === '0.2.0-alpha.29' ? 1 : 0), desktopVersion: desktop, desktopTag: `desktop-v${desktop}`, publishedAt: { [`desktop-v${desktop}`]: at, 'v0.1.0-gpui15': '2026-11-15T00:00:00Z' } });

  // The live desktop/ is the newest desktop release: it passes, and reports the version.
  const ok = await check({ ...truth('0.2.0-alpha.29', BEFORE), releaseTags: ['v0.1.0-gpui15'] });
  assert.deepEqual(ok.versions, { desktop: '0.2.0-alpha.29' });
  // A newer desktop release published before this run signed its list, but desktop/ still serves the older one: a
  // cancelled feed job. It fails loudly, naming the recovery.
  await assert.rejects(check(truth('0.2.0-alpha.30', BEFORE)), /desktop\/ serves 0\.2\.0-alpha\.29, but the newest vetted desktop release is 0\.2\.0-alpha\.30.*re-run the cancelled feed job/);
  // Published after the list was signed: its own feed job is still on its way, so it only warns.
  await check(truth('0.2.0-alpha.30', AFTER));
  assert.ok(warnings.some((w) => w.startsWith('desktop release 0.2.0-alpha.30 was published after this run signed')), warnings.join('\n'));
  // Without --watch-desktop the stale desktop/ is not this job's to see.
  await verify(dir, ['releases'], { ...quiet, fetchImpl: fakeSite(live).fetchImpl, truth: async () => ({ ...truth('0.2.0-alpha.30', BEFORE), releaseTags: ['v0.1.0-gpui15'] }), warn: () => {} });

  // Before the first desktop/ commit (the bridge), gpui-alpha/ stands in; an expired but authentic one counts.
  const bridge = new Map(releases);
  const old = await gpuiFeed({ version: '0.2.0-alpha.27', now: NOW - 91 * 86400000 });
  bridge.set(gpuiFiles('alpha')[0], old.json).set(gpuiFiles('alpha')[1], old.sig);
  const before = await check({ releaseTags: ['v0.1.0-gpui15'], desktopVersion: '0.2.0-alpha.27', desktopTag: 'desktop-gpui-v0.2.0-alpha.27', publishedAt: {} }, bridge);
  assert.deepEqual(before.versions, { 'gpui-alpha': '0.2.0-alpha.27' });
  await assert.rejects(check({ releaseTags: ['v0.1.0-gpui15'], desktopVersion: '0.2.0-alpha.28', desktopTag: 'desktop-gpui-v0.2.0-alpha.28', publishedAt: { 'desktop-gpui-v0.2.0-alpha.28': BEFORE } }, bridge), /gpui-alpha\/ serves 0\.2\.0-alpha\.27/);

  // A desktop/ feed without its signature, or one the pins do not hold, is refused.
  const half = new Map(live);
  half.delete(DESKTOP_FILES[1]);
  await assert.rejects(check(truth('0.2.0-alpha.29', BEFORE), half), /without its signature/);
  const other = generateKeyPairSync('ed25519');
  const otherTrust = parseTrust(JSON.stringify({ metadataKeys: [other.publicKey.export({ type: 'spki', format: 'pem' })], channel: 'alpha' }));
  const forged = await gpuiFeed({ version: '0.2.0-alpha.29', format: 2, tag: 'desktop-v0.2.0-alpha.29', key: other.privateKey, pins: otherTrust });
  await assert.rejects(check(truth('0.2.0-alpha.29', BEFORE), new Map(live).set(DESKTOP_FILES[0], forged.json).set(DESKTOP_FILES[1], forged.sig)), /signature does not verify/);
});

test('checkTruth checks gpui-alpha against the newest desktop release too', () => {
  const truth = { releaseTags: [], desktopVersion: '0.2.0-alpha.28', desktopTag: 'desktop-gpui-v0.2.0-alpha.28', publishedAt: {} };
  checkTruth({ versions: { desktop: '0.2.0-alpha.28', 'gpui-alpha': '0.2.0-alpha.28' } }, truth);
  assert.throws(() => checkTruth({ versions: { desktop: '0.2.0-alpha.28', 'gpui-alpha': '0.2.0-alpha.27' } }, truth), /gpui-alpha\/ serves 0\.2\.0-alpha\.27/);
  // No releases list given: the releases rule is not checked.
  checkTruth({ versions: {} }, { releaseTags: ['v0.1.0-gpui15'], desktopVersion: null, publishedAt: {} });
});

test('checkTruth wants the frozen gpui-alpha beside desktop/ once the newest desktop release is a desktop-v one', () => {
  const truth = { releaseTags: [], desktopVersion: '0.2.0-alpha.29', desktopTag: 'desktop-v0.2.0-alpha.29', publishedAt: {} };
  // A desktop-v run's feed job: desktop/ is the new release, gpui-alpha/ the re-signed bridge document.
  checkTruth({ versions: { desktop: '0.2.0-alpha.29', 'gpui-alpha': '0.2.0-alpha.28' } }, truth);
  // gpui-alpha/ never names a desktop-v release, nor an older one than the bridge.
  assert.throws(() => checkTruth({ versions: { desktop: '0.2.0-alpha.29', 'gpui-alpha': '0.2.0-alpha.29' } }, truth), /gpui-alpha\/ serves 0\.2\.0-alpha\.29, but after the bridge it is the frozen 0\.2\.0-alpha\.28/);
  assert.throws(() => checkTruth({ versions: { desktop: '0.2.0-alpha.29', 'gpui-alpha': '0.2.0-alpha.27' } }, truth), /frozen 0\.2\.0-alpha\.28/);
  // --watch-desktop falls back to gpui-alpha/ only when desktop/ is missing: after the bridge that fails.
  assert.throws(() => checkTruth({ versions: { 'gpui-alpha': '0.2.0-alpha.28' } }, truth), /serves no desktop\/ feed.*re-run the cancelled feed job/);
  // desktop/ itself is still checked against the newest release.
  assert.throws(() => checkTruth({ versions: { desktop: '0.2.0-alpha.28', 'gpui-alpha': '0.2.0-alpha.28' } }, truth), /desktop\/ serves 0\.2\.0-alpha\.28/);
});
