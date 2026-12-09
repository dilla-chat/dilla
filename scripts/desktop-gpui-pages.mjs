#!/usr/bin/env node
// The GitHub Pages site of the native Dilla desktop app's feeds (GPUI release plan, Task 10; Review Focus 5; reworked by
// the release split, Task 9).
//
// The site is the gh-pages branch, one folder per workflow (scripts/pages-branch.mjs): beta/ (beta.5's Electron feed,
// frozen), gpui-alpha/ (the format-1 feed, desktop-sign.yml: new for a desktop-gpui-v tag, the
// frozen bridge document re-signed for a desktop-v tag), desktop/ (the format-2 feed,
// desktop-sign.yml) and releases/ (releases-feed.yml). Each workflow commits only its own folder, so no job rebuilds
// another's files. This script holds the checks of the live files, which pages-branch.mjs seed reuses, and the two steps
// around a folder commit:
//   - releases-folder: the releases feed to commit, this run's or, when it verifies and was signed later, the one the
//     branch already holds. Feed jobs run one at a time but not in signing order, so the site never goes back to an
//     older list.
//   - verify: after the push, the live site serves the committed files of the caller's folders byte for byte and they
//     verify; then they match the API's newest vetted releases (checkTruth).
//
// The beta files are checked, never trusted:
//   - desktop-beta.json: the detached Ed25519 signature over the exact bytes under the metadata keys pinned in
//     clients/desktop/release-trust.json (beta.5 key slot A, D8), then the document the way
//     internal/desktopdownload.Verify reads it (format 1, channel "beta", a beta version, sane dates). A feed that is
//     authentic but past its expiresAt is reported and kept as it is (it is not an attack, and re-signing it is
//     beta.5's job, not ours).
//   - appcast-arm64.xml: its Sparkle signature block under beta.5's pinned Sparkle key, and its one enclosure must be
//     the signed feed's macOS arm64 artifact (url, length, Sparkle signature) and version.
// Anything else (a bad signature, a missing file, a redirect, a server error) refuses.
//
// Usage:
//   desktop-gpui-pages.mjs releases-folder <signedDir> <branchFolder> <outDir>
//       signedDir holds this run's releases.json and .sig; branchFolder is the branch's releases/ (it may not exist);
//       outDir (new or empty) receives the feed to commit
//   desktop-gpui-pages.mjs verify <pagesDir> <folder>... [--watch-desktop]
//       after the push: the live site serves pagesDir/<folder>/ byte for byte, its feeds verify, and they match the API;
//       --watch-desktop also checks the live desktop version it did not commit against the API (a dropped desktop feed)
import { createPublicKey, verify as ed25519Verify } from 'node:crypto';
import { pathToFileURL } from 'node:url';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { FROZEN_GPUI_VERSION, feedName, loadTrust, verify as verifyGpuiFeed } from './desktop-gpui-feed.mjs';
import { FEED_FILES as RELEASES_FILES, FEED_NAME as RELEASES_NAME, MAX_FEED_BYTES as MAX_RELEASES_BYTES, githubApi, sourceOfTruth, verify as verifyReleases } from './releases-feed.mjs';

export const SITE = 'https://dilla-chat.github.io/dilla/';

/**
 * The live beta.5 files: pages-feed.mjs `channelFiles('beta')` at tag desktop-v0.1.0-beta.5
 * (`desktop-${channel}.json`, `desktop-${channel}.json.sig`, `appcast-arm64.xml`).
 */
export const BETA_FILES = Object.freeze(['beta/desktop-beta.json', 'beta/desktop-beta.json.sig', 'beta/appcast-arm64.xml']);

/** beta.5's Sparkle public key (`sparklePublicKey` in packages/desktop/release-trust.json at desktop-v0.1.0-beta.5). */
export const BETA5_SPARKLE_KEY = 'WVmjsR8I0WySt+5FOQJboNvoc4evI+r8dW5qZq6d+EA=';

const MAX_FILE = 1 << 20;
const CLOCK_SKEW_MS = 5 * 60000;
const MAX_VALIDITY_MS = 93 * 86400000;
const SIGNATURE = /^[A-Za-z0-9+/]{86}==$/;
const BETA_VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)-beta\.(0|[1-9]\d*)$/;
const UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d{1,9})?Z$/;
const ESCAPED = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&apos;' };
const xml = (value) => String(value).replace(/[&<>"']/g, (c) => ESCAPED[c]);

/** The site paths of the signed GPUI feed of `channel`. */
export const gpuiFiles = (channel) => [`gpui-${channel}/${feedName(channel)}`, `gpui-${channel}/${feedName(channel)}.sig`];

/**
 * Reads site files from the live site: 200 only, no redirects, no cache, at most 1 MiB each (4 MiB for the releases
 * feed). `optional`: a 404 maps the path to null instead of failing.
 */
export async function fetchLive(paths, { fetchImpl = fetch, now = Date.now(), optional = false } = {}) {
  const files = new Map();
  for (const path of paths) {
    const url = new URL(path, SITE);
    url.searchParams.set('t', String(now));
    let response;
    try {
      response = await fetchImpl(url.href, { redirect: 'error', cache: 'no-store', signal: AbortSignal.timeout(30000) });
    } catch (error) {
      throw new Error(`cannot read ${path} from the live site: ${error.message}`);
    }
    if (response.status === 404 && optional) {
      files.set(path, null);
      continue;
    }
    if (response.status === 404) throw new Error(`the live site does not serve ${path}`);
    if (response.status !== 200) throw new Error(`cannot read ${path} from the live site (HTTP ${response.status})`);
    const bytes = Buffer.from(await response.arrayBuffer());
    const limit = RELEASES_FILES.includes(path) ? MAX_RELEASES_BYTES : MAX_FILE;
    if (bytes.length === 0 || bytes.length > limit) throw new Error(`the live ${path} is empty or too large`);
    files.set(path, bytes);
  }
  return files;
}

function ed25519Key(base64) {
  const raw = Buffer.from(base64, 'base64');
  if (raw.length !== 32) throw new Error('the pinned Sparkle key is not an Ed25519 key');
  return createPublicKey({ key: { kty: 'OKP', crv: 'Ed25519', x: raw.toString('base64url') }, format: 'jwk' });
}

/** beta.5's signed feed document, checked as desktopdownload.Verify does except that expiry is reported. */
function checkBetaFeed(json, sig, keys, now) {
  if (json.length === 0 || json.length > MAX_FILE) throw new Error('beta feed size out of bounds');
  const sigText = sig.toString('latin1').replace(/\n$/, '');
  if (!SIGNATURE.test(sigText)) throw new Error('malformed beta feed signature');
  const raw = Buffer.from(sigText, 'base64');
  if (!keys.some((key) => ed25519Verify(null, json, key, raw))) throw new Error('the beta feed signature does not verify under the pinned metadata keys');
  const doc = JSON.parse(json.toString('utf8'));
  if (!doc || typeof doc !== 'object' || doc.format !== 1 || doc.channel !== 'beta' || typeof doc.version !== 'string' || !BETA_VERSION.test(doc.version)) {
    throw new Error('the beta feed\'s format, channel or version is not a beta release');
  }
  if (!UTC.test(doc.publishedAt) || !UTC.test(doc.expiresAt)) throw new Error('a beta feed date is not a UTC timestamp');
  const published = Date.parse(doc.publishedAt);
  const expires = Date.parse(doc.expiresAt);
  if (!Number.isFinite(published) || !Number.isFinite(expires) || published > now + CLOCK_SKEW_MS || expires <= published || expires - published > MAX_VALIDITY_MS) {
    throw new Error('the beta feed\'s dates are invalid');
  }
  return { doc, expired: expires <= now };
}

/** beta.5's Sparkle appcast: signed under the pinned Sparkle key and pointing at the signed feed's macOS update. */
function checkAppcast(feed, doc, sparkleKey) {
  const marker = Buffer.from('<!-- sparkle-signatures:\n');
  const boundary = feed.lastIndexOf(marker);
  if (boundary < 0) throw new Error('the beta appcast is not signed');
  const block = /^<!-- sparkle-signatures:\nedSignature: ([A-Za-z0-9+/]{86}==)\nlength: (\d+)\n-->\n$/.exec(feed.subarray(boundary).toString('utf8'));
  const body = feed.subarray(0, boundary);
  if (!block || Number(block[2]) !== boundary || !ed25519Verify(null, body, ed25519Key(sparkleKey), Buffer.from(block[1], 'base64'))) {
    throw new Error('the beta appcast\'s Sparkle signature does not verify under the pinned key');
  }
  const darwin = Array.isArray(doc.artifacts) ? doc.artifacts.filter((a) => a && a.platform === 'darwin' && a.arch === 'arm64') : [];
  if (darwin.length !== 1) throw new Error('the beta feed has no single macOS arm64 update');
  const [artifact] = darwin;
  const text = body.toString('utf8');
  const enclosures = text.match(/<enclosure /g) ?? [];
  const expected = `<enclosure url="${xml(artifact.url)}" sparkle:edSignature="${xml(artifact.sparkleSignature)}" length="${artifact.size}" type="application/octet-stream" />`;
  if (enclosures.length !== 1 || !text.includes(expected) || !text.includes(`<sparkle:shortVersionString>${xml(doc.version)}</sparkle:shortVersionString>`)) {
    throw new Error('the beta appcast does not point at the signed feed\'s macOS update');
  }
}

/**
 * Checks the beta files (a Map of BETA_FILES to bytes). `keys` are the pinned metadata public KeyObjects.
 * Returns `{ version, expiresAt, expired }`; throws on anything but an authentic feed.
 */
export function checkBeta(files, { keys, sparkleKey = BETA5_SPARKLE_KEY, now = Date.now() }) {
  if (!Array.isArray(keys) || keys.length === 0) throw new Error('no pinned metadata key');
  const [json, sig, appcast] = BETA_FILES.map((path) => {
    const bytes = files.get(path);
    if (!Buffer.isBuffer(bytes)) throw new Error(`missing ${path}`);
    return bytes;
  });
  const { doc, expired } = checkBetaFeed(json, sig, keys, now);
  checkAppcast(appcast, doc, sparkleKey);
  return { version: doc.version, expiresAt: doc.expiresAt, expired };
}

/**
 * The live GPUI feed (a Map holding gpuiFiles(channel)), checked under the pinned keys as a client would, except that
 * an authentic feed past its expiresAt is reported (the next desktop release re-signs it, not this build).
 * Returns `{ version, expired }`.
 */
export const checkLiveGpui = (files, pins, now) => checkLiveFeed(files, gpuiFiles(pins.channel), pins, now, 1);

/** checkLiveGpui for a feed of either format at `paths` ([json, sig]). */
function checkLiveFeed(files, [jsonPath, sigPath], pins, now, format) {
  const json = files.get(jsonPath);
  const sig = files.get(sigPath);
  if (!Buffer.isBuffer(json) || !Buffer.isBuffer(sig)) throw new Error(`missing ${jsonPath} or its signature`);
  try {
    return { version: verifyGpuiFeed(json, sig, pins, { channel: pins.channel, now: new Date(now), format }).version, expired: false };
  } catch (error) {
    if (!/expired or its dates are invalid/.test(error.message)) throw error;
    // The signature verified (it is checked before the dates). Only a feed whose expiry has passed is kept: one
    // published in the future, or with dates a client refuses anyway, is refused.
    const { publishedAt, expiresAt } = JSON.parse(json.toString('utf8'));
    if (!(Date.parse(expiresAt) <= now)) throw error;
    const doc = verifyGpuiFeed(json, sig, pins, { channel: pins.channel, now: new Date(Date.parse(publishedAt)), format });
    return { version: doc.version, expired: true };
  }
}

/**
 * The desktop version the live site serves, for a job that does not commit it (releases-feed.yml's pages job): the
 * format-2 desktop/ feed, or, before the first desktop/ commit (the bridge, desktop-gpui-v0.2.0-alpha.28), the format-1
 * gpui-alpha/ feed. Checked under the pinned keys; an authentic but expired feed counts (the next desktop release
 * re-signs it). Returns `{ folder, version }`.
 */
export async function liveDesktopVersion(pins, { fetchImpl = fetch, now = Date.now() } = {}) {
  const desktop = PAGES_FOLDERS.desktop.files(pins.channel);
  const live = await fetchLive(desktop, { fetchImpl, now: Date.now(), optional: true });
  const [json, sig] = desktop.map((path) => live.get(path));
  if (json && sig) return { folder: 'desktop', version: checkLiveFeed(live, desktop, pins, now, 2).version };
  if (json || sig) throw new Error('the live desktop/ serves its feed without its signature, or the other way round');
  const gpui = await fetchLive(gpuiFiles(pins.channel), { fetchImpl, now: Date.now() });
  return { folder: 'gpui-alpha', version: checkLiveGpui(gpui, pins, now).version };
}

/**
 * The folders whose committed files verify checks, and how: each folder's file names (under the pinned channel) and the
 * check of its live bytes, which returns the version it serves (gpui-alpha, desktop) or the releases list (releases).
 * beta/ is nobody's, so no workflow verifies it after a commit (the seed checked it once).
 */
export const PAGES_FOLDERS = Object.freeze({
  'gpui-alpha': {
    files: (channel) => gpuiFiles(channel),
    check: (live, pins, now) => ({ version: checkLiveGpui(live, pins, now).version }),
  },
  desktop: {
    files: (channel) => [`desktop/${feedName(channel, 2)}`, `desktop/${feedName(channel, 2)}.sig`],
    check: (live, pins, now) => {
      const [json, sig] = PAGES_FOLDERS.desktop.files(pins.channel).map((path) => live.get(path));
      return { version: verifyGpuiFeed(json, sig, pins, { channel: pins.channel, now: new Date(now), format: 2 }).version };
    },
  },
  releases: {
    files: () => [...RELEASES_FILES],
    check: (live, pins, now) => {
      const doc = verifyReleases(live.get(RELEASES_FILES[0]), live.get(RELEASES_FILES[1]), pins, { now: new Date(now) });
      return { releaseTags: doc.releases.map((entry) => entry.tag), signedAt: doc.publishedAt };
    },
  },
});

/** A file's bytes, or null when it does not exist. */
const readOptional = (path) => readFile(path).catch((error) => { if (error.code === 'ENOENT') return null; throw new Error(`cannot read a releases feed file (${error.code})`); });

/**
 * The releases feed to commit, written to `outDir` (new or empty): this run's (`signedDir`, which must verify), or the
 * one the branch already holds (`branchFolder`, the checked-out releases/) when that verifies and was signed later, so
 * the site never goes back to an older list. A branch feed that is missing, expired or broken is replaced.
 * Returns `{ publishedAt, count, kept }`.
 */
export async function releasesFolder(signedDir, branchFolder, outDir, { trust, now = Date.now() } = {}) {
  const pins = trust ?? (await loadTrust());
  const names = [RELEASES_NAME, `${RELEASES_NAME}.sig`];
  const [json, sig] = await Promise.all(names.map((name) => readOptional(join(signedDir, name))));
  if (!json || !sig) throw new Error(`the signed directory lacks ${RELEASES_NAME} or its signature`);
  const ours = verifyReleases(json, sig, pins, { now: new Date(now) });
  let chosen = { json, sig, publishedAt: ours.publishedAt, count: ours.releases.length, kept: false };
  const [theirJson, theirSig] = await Promise.all(names.map((name) => readOptional(join(branchFolder, name))));
  if (theirJson && theirSig) {
    let theirs = null;
    try {
      theirs = verifyReleases(theirJson, theirSig, pins, { now: new Date(now) });
    } catch { /* an expired or broken branch feed is replaced by this run's */ }
    if (theirs && Date.parse(theirs.publishedAt) > Date.parse(ours.publishedAt)) {
      chosen = { json: theirJson, sig: theirSig, publishedAt: theirs.publishedAt, count: theirs.releases.length, kept: true };
    }
  }
  await mkdir(outDir, { recursive: true, mode: 0o755 });
  if ((await readdir(outDir)).length) throw new Error('the releases folder build directory is not empty');
  await writeFile(join(outDir, names[0]), chosen.json, { flag: 'wx', mode: 0o644 });
  await writeFile(join(outDir, names[1]), chosen.sig, { flag: 'wx', mode: 0o644 });
  return { publishedAt: chosen.publishedAt, count: chosen.count, kept: chosen.kept };
}

/**
 * After a push to gh-pages: the live site serves exactly the committed files of `folders` (read from `pagesDir`, the
 * branch checkout) byte for byte, and each folder's feeds verify. Pages builds the branch and its CDN takes a moment,
 * so it retries. Only the caller's folders are compared byte for byte.
 *
 * `watchDesktop` (releases-feed.yml's pages job) also reads the live desktop version it does not commit
 * (liveDesktopVersion), so that truth checks it too.
 *
 * Then, given `truth` (async () => releases-feed.mjs sourceOfTruth's answer, from the API now), what they serve must
 * match it (checkTruth). Jobs that push the branch share one concurrency group, where a newly queued job cancels the
 * pending one, so a feed can be dropped:
 *   - a short releases list (a releases-feed run's pages job was cancelled): the next releases-feed run's own check;
 *   - a stale desktop/ (a desktop release's feed job was cancelled, say by a releases-feed pages job queued after a
 *     server release; that desktop-sign run then ends cancelled and starts no releases-feed run of its own): the next
 *     releases-feed run's watchDesktop check fails when the newest desktop release was published before its list was
 *     signed, and warns when after.
 * Either fails here, naming the recovery (RELEASING.md), instead of passing silently.
 * Returns `{ versions: { folder: version }, releaseTags, signedAt }` for what the live site serves.
 */
export async function verify(pagesDir, folders, { trust, fetchImpl = fetch, attempts = 20, sleep = () => delay(15000), now, truth, watchDesktop = false, warn = (line) => console.log(`::warning::${line}`) } = {}) {
  const pins = trust ?? (await loadTrust());
  if (!Array.isArray(folders) || folders.length === 0) throw new Error('verify needs at least one folder');
  const expected = new Map();
  for (const folder of folders) {
    if (!Object.hasOwn(PAGES_FOLDERS, folder)) throw new Error(`no workflow commits the folder ${JSON.stringify(folder)}`);
    const files = PAGES_FOLDERS[folder].files(pins.channel);
    const present = (await readdir(join(pagesDir, folder)).catch(() => [])).map((name) => `${folder}/${name}`).sort();
    if (JSON.stringify(present) !== JSON.stringify([...files].sort())) throw new Error(`the committed ${folder}/ does not hold exactly ${files.join(', ')}`);
    for (const path of files) expected.set(path, await readFile(join(pagesDir, path)));
  }
  let served;
  for (let attempt = 1; ; attempt++) {
    let problem;
    try {
      const at = now ?? Date.now();
      const live = await fetchLive([...expected.keys()], { fetchImpl, now: Date.now() + attempt });
      const stale = [...expected].filter(([path, bytes]) => !live.get(path).equals(bytes)).map(([path]) => path);
      if (stale.length === 0) {
        served = { versions: {} };
        for (const folder of folders) {
          const { version, ...rest } = PAGES_FOLDERS[folder].check(live, pins, at);
          if (version !== undefined) served.versions[folder] = version;
          Object.assign(served, rest);
        }
        break;
      }
      problem = `the live site does not serve the committed ${stale.join(', ')}`;
    } catch (error) {
      problem = error.message;
    }
    if (attempt >= attempts) throw new Error(`GitHub Pages does not serve the committed files: ${problem}`);
    await sleep();
  }
  if (watchDesktop) {
    const { folder, version } = await liveDesktopVersion(pins, { fetchImpl, now: now ?? Date.now() });
    served.versions[folder] = version;
  }
  if (truth) checkTruth(served, await truth(), warn);
  return served;
}

/**
 * What the site serves against the API. Each desktop folder in `versions` (desktop/, gpui-alpha/) must serve the newest
 * vetted desktop version, except that once the newest is a desktop-v release gpui-alpha/ must serve the frozen
 * FROZEN_GPUI_VERSION, beside a desktop/ feed; given `releaseTags`, the releases list must hold the newest vetted releases. `truth.publishedAt`
 * maps a tag to its publication time; releases published after `signedAt` (the served list's publishedAt) only warn,
 * and the served list may then end in as many older entries as such releases pushed out. Every other mismatch fails.
 */
export function checkTruth({ versions = {}, releaseTags, signedAt }, { releaseTags: want, desktopVersion, desktopTag, publishedAt = {} }, warn = () => {}) {
  const signed = Date.parse(signedAt);
  const after = (tag) => typeof tag === 'string' && Date.parse(publishedAt[tag]) > signed;
  for (const [folder, version] of Object.entries(versions)) {
    // After the bridge the format-1 gpui-alpha/ is frozen: every desktop-v release re-signs FROZEN_GPUI_VERSION's
    // document, so it serves that, never the newest release, and desktop/ must be served beside it.
    if (folder === 'gpui-alpha' && typeof desktopTag === 'string' && desktopTag.startsWith('desktop-v')) {
      if (version !== FROZEN_GPUI_VERSION) throw new Error(`gpui-alpha/ serves ${version}, but after the bridge it is the frozen ${FROZEN_GPUI_VERSION}, re-signed by every desktop release`);
      if (!Object.hasOwn(versions, 'desktop')) throw new Error(`the site serves no desktop/ feed, but the newest vetted desktop release is ${desktopVersion}: re-run the cancelled feed job of that release's desktop-sign run (RELEASING.md)`);
      continue;
    }
    if (desktopVersion === null || version === desktopVersion) continue;
    if (!after(desktopTag)) {
      throw new Error(`${folder}/ serves ${version}, but the newest vetted desktop release is ${desktopVersion}: its feed was not committed; re-run the cancelled feed job of that release's desktop-sign run (RELEASING.md)`);
    }
    warn(`desktop release ${desktopVersion} was published after this run signed its releases list; its own feed job commits and checks it`);
  }
  if (releaseTags === undefined) return;
  const newer = want.filter(after);
  const expected = want.filter((tag) => !after(tag));
  const pushedOut = releaseTags.length - expected.length;
  if (JSON.stringify(releaseTags.slice(0, expected.length)) !== JSON.stringify(expected) || pushedOut < 0 || pushedOut > newer.length) {
    const missing = expected.filter((tag) => !releaseTags.includes(tag));
    const extra = releaseTags.filter((tag) => !want.includes(tag));
    const diff = [missing.length ? `missing ${missing.join(', ')}` : '', extra.length ? `not vetted or no longer newest: ${extra.join(', ')}` : ''].filter(Boolean).join('; ') || 'order differs';
    throw new Error(`releases.json does not list the newest vetted releases (${diff}): re-run the releases feed workflow (RELEASING.md)`);
  }
  for (const tag of newer) warn(`${tag} was published after this run signed its releases list; the releases-feed run queued after this one checks it`);
}

// Run directly, on every OS: a Windows path (D:\a\...) or one with a space never equals `file://` + argv[1].
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const [command, ...args] = process.argv.slice(2);
  try {
    if (command === 'releases-folder' && args.length === 3) {
      const result = await releasesFolder(resolve(args[0]), resolve(args[1]), resolve(args[2]));
      console.log(`releases signed ${result.publishedAt} (${result.count} releases${result.kept ? ', the branch\'s, signed later than this run\'s' : ''})`);
    } else if (command === 'verify' && args.filter((a) => a !== '--watch-desktop').length >= 2) {
      // The push is checked against the API (GH_TOKEN, GITHUB_REPOSITORY): a dropped feed fails here.
      const api = githubApi({ token: process.env.GH_TOKEN });
      const truth = () => sourceOfTruth({ repo: process.env.GITHUB_REPOSITORY, api, warn: (line) => console.log(`::warning::${line}`) });
      const watchDesktop = args.includes('--watch-desktop');
      const [pagesDir, ...folders] = args.filter((a) => a !== '--watch-desktop');
      const served = await verify(resolve(pagesDir), folders, { truth, watchDesktop });
      const parts = [...Object.entries(served.versions).map(([folder, version]) => `${folder}/ ${version}`), ...(served.releaseTags ? [`releases/ ${served.releaseTags.length} releases`] : [])];
      console.log(`GitHub Pages serves the committed ${parts.join(', ')}`);
    } else {
      console.error('usage: desktop-gpui-pages.mjs releases-folder SIGNED_DIR BRANCH_FOLDER OUT_DIR | verify PAGES_DIR FOLDER... [--watch-desktop]');
      process.exit(2);
    }
  } catch (error) {
    console.error(`desktop-gpui-pages: ${error.message}`);
    process.exit(1);
  }
}
