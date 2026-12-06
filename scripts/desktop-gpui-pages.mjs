#!/usr/bin/env node
// The GitHub Pages site of the native Dilla desktop app's feed (GPUI release plan, Task 10; Review Focus 5).
//
// A Pages deployment replaces the whole site, and the live `beta/` files still serve installed beta.5 Electron apps
// and today's `dillad --desktop-downloads`. So a GPUI deploy rebuilds the site from:
//   - the live `beta/` files, fetched from the site, checked under beta.5's pins and copied byte for byte;
//   - the signed GPUI feed from Task 9 (`desktop-gpui-feed.mjs build`) under `gpui-<channel>/`; in a releases-only
//     run (desktop-gpui-sign.yml dispatched by release.yml) the live `gpui-<channel>/` files instead, checked under the
//     pinned keys and copied byte for byte (an authentic but expired feed is reported and kept, as beta's is);
//   - the signed releases feed (releases channel plan, Task 13; `releases-feed.mjs build`) under `releases/`. Feed
//     deploys run one at a time but not in signing order, so when the live `releases/` feed verifies and was signed
//     later than this run's, the live one is kept: the site never goes back to an older list.
//
// What the live site serves (checked 2026-11-16): exactly beta/desktop-beta.json, beta/desktop-beta.json.sig and
// beta/appcast-arm64.xml. The site root, a landing page, `stable/` and a custom 404 do not exist (Pages build_type
// "workflow", custom_404 false). Every deployment so far came from beta.5's `desktop release` feed job, which built
// the site from pages-feed.mjs's `channelFiles('beta')` only (no stable release was ever published). No workflow on
// main deploys Pages, so nothing else owns any part of the site. A future landing page must be added to this build.
//
// The beta files are checked, never trusted:
//   - desktop-beta.json: the detached Ed25519 signature over the exact bytes under the metadata keys pinned in
//     clients/desktop/release-trust.json (beta.5 key slot A, D8), then the document the way
//     internal/desktopdownload.Verify reads it (format 1, channel "beta", a beta version, sane dates). A feed that is
//     authentic but past its expiresAt is reported and kept as it is (it is not an attack, and re-signing it is
//     beta.5's job, not ours).
//   - appcast-arm64.xml: its Sparkle signature block under beta.5's pinned Sparkle key, and its one enclosure must be
//     the signed feed's macOS arm64 artifact (url, length, Sparkle signature) and version.
// Anything else (a bad signature, a missing file, a redirect, a server error) refuses the build.
//
// Usage:
//   desktop-gpui-pages.mjs build <signedDir> <siteDir>
//       signedDir holds desktop-gpui-<channel>.json, releases.json and their .sig files; siteDir must be new or empty
//   desktop-gpui-pages.mjs build-releases <signedDir> <siteDir>
//       releases only: signedDir holds releases.json and .sig; gpui-<channel>/ is carried from the live site
//   desktop-gpui-pages.mjs verify <signedDir> [<siteDir>]
//       after the deploy: the live site serves the signed feeds, the live beta files still check out, and (given
//       siteDir) every built file is served byte for byte
import { createPublicKey, verify as ed25519Verify } from 'node:crypto';
import { pathToFileURL } from 'node:url';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { feedName, loadTrust, verify as verifyGpuiFeed } from './desktop-gpui-feed.mjs';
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
export function checkLiveGpui(files, pins, now) {
  const [jsonPath, sigPath] = gpuiFiles(pins.channel);
  const json = files.get(jsonPath);
  const sig = files.get(sigPath);
  if (!Buffer.isBuffer(json) || !Buffer.isBuffer(sig)) throw new Error(`missing ${jsonPath} or its signature`);
  try {
    return { version: verifyGpuiFeed(json, sig, pins, { channel: pins.channel, now: new Date(now) }).version, expired: false };
  } catch (error) {
    if (!/expired or its dates are invalid/.test(error.message)) throw error;
    // The signature verified (it is checked before the dates). Only a feed whose expiry has passed is kept: one
    // published in the future, or with dates a client refuses anyway, is refused.
    const { publishedAt, expiresAt } = JSON.parse(json.toString('utf8'));
    if (!(Date.parse(expiresAt) <= now)) throw error;
    const doc = verifyGpuiFeed(json, sig, pins, { channel: pins.channel, now: new Date(Date.parse(publishedAt)) });
    return { version: doc.version, expired: true };
  }
}

/** The signed releases feed to deploy: this run's, or the live one when it verifies and was signed later. */
async function chooseReleases(built, pins, { fetchImpl, now }) {
  const ours = verifyReleases(built.json, built.sig, pins, { now: new Date(now) });
  const live = await fetchLive(RELEASES_FILES, { fetchImpl, now, optional: true });
  const [json, sig] = RELEASES_FILES.map((path) => live.get(path));
  if (json && sig) {
    let theirs = null;
    try {
      theirs = verifyReleases(json, sig, pins, { now: new Date(now) });
    } catch { /* an expired or broken live feed is replaced by this run's */ }
    if (theirs && Date.parse(theirs.publishedAt) > Date.parse(ours.publishedAt)) {
      return { json, sig, report: { publishedAt: theirs.publishedAt, count: theirs.releases.length, live: true } };
    }
  }
  return { json: built.json, sig: built.sig, report: { publishedAt: ours.publishedAt, count: ours.releases.length, live: false } };
}

/** The signed GPUI feed of `channel` in signedDir, or (channel null) the signed releases feed. */
async function readSigned(signedDir, channel) {
  const name = channel === null ? RELEASES_NAME : feedName(channel);
  const json = await readFile(join(signedDir, name)).catch(() => null);
  const sig = await readFile(join(signedDir, name + '.sig')).catch(() => null);
  if (!json || !sig) throw new Error(`the signed directory lacks ${name} or ${name}.sig`);
  return { json, sig };
}

/**
 * Builds the site in `outSite` (new or empty): the live beta files, checked and copied byte for byte; the signed GPUI
 * feed from `signedDir` (or, `releasesOnly`, the live one, checked and copied byte for byte); and the signed releases
 * feed from `signedDir` (or the live one when it was signed later), all checked under the same pins. Writes nothing
 * unless every check passes.
 * Returns `{ beta: { version, expiresAt, expired }, gpui: { channel, version, carried, expired },
 * releases: { publishedAt, count, live }, files }`.
 */
export async function build(signedDir, outSite, { trust, fetchImpl = fetch, now = Date.now(), sparkleKey = BETA5_SPARKLE_KEY, releasesOnly = false } = {}) {
  const pins = trust ?? (await loadTrust());
  const gpuiPaths = gpuiFiles(pins.channel);
  let gpuiBytes;
  let gpui;
  if (releasesOnly) {
    gpuiBytes = await fetchLive(gpuiPaths, { fetchImpl, now });
    gpui = { channel: pins.channel, ...checkLiveGpui(gpuiBytes, pins, now), carried: true };
  } else {
    const { json, sig } = await readSigned(signedDir, pins.channel);
    const doc = verifyGpuiFeed(json, sig, pins, { channel: pins.channel, now: new Date(now) });
    gpuiBytes = new Map([[gpuiPaths[0], json], [gpuiPaths[1], sig]]);
    gpui = { channel: pins.channel, version: doc.version, carried: false, expired: false };
  }
  const signedReleases = await readSigned(signedDir, null);
  const beta = await fetchLive(BETA_FILES, { fetchImpl, now });
  const report = checkBeta(beta, { keys: pins.keys, sparkleKey, now });
  const releases = await chooseReleases(signedReleases, pins, { fetchImpl, now });

  const site = new Map(beta);
  for (const [path, bytes] of gpuiBytes) site.set(path, bytes);
  site.set(RELEASES_FILES[0], releases.json);
  site.set(RELEASES_FILES[1], releases.sig);
  await mkdir(outSite, { recursive: true, mode: 0o755 });
  if ((await readdir(outSite)).length) throw new Error(`the site directory is not empty: ${outSite}`);
  for (const [path, bytes] of site) {
    await mkdir(dirname(join(outSite, path)), { recursive: true, mode: 0o755 });
    await writeFile(join(outSite, path), bytes, { flag: 'wx', mode: 0o644 });
  }
  for (const [path, bytes] of site) {
    if (!(await readFile(join(outSite, path))).equals(bytes)) throw new Error(`the built ${path} differs from its source`);
  }
  return { beta: report, gpui: { channel: gpui.channel, version: gpui.version, carried: gpui.carried, expired: gpui.expired }, releases: releases.report, files: [...site.keys()] };
}

/**
 * After the deploy: the live site serves the signed feeds, the live beta files still check out, and, given `siteDir`,
 * every built file is served byte for byte. Without `siteDir`, the GPUI and releases feeds in `signedDir` must be
 * served byte for byte. Pages and its CDN take a moment, so it retries.
 *
 * Then, given `truth` (async () => releases-feed.mjs sourceOfTruth's `{ releaseTags, desktopVersion }`, from the API
 * now), the deployed site must match it. Feed deploys share one concurrency group, where a newly queued job cancels
 * the pending one, so a run's deploy can lack a feed another run signed: a stale gpui-alpha (a desktop release's feed
 * job was cancelled) or a short releases list (a releases-only feed job was cancelled). That fails here, naming the
 * recovery (clients/desktop/RELEASING.md), instead of passing silently.
 *
 * A release published after the deployed list was signed (its publishedAt) is not a failure but a warning: a release
 * that lands mid-run has its own feed job queued after this one, and a feed job that cancels that one runs this same
 * check. Every other mismatch fails.
 */
export async function verify(signedDir, { siteDir, trust, fetchImpl = fetch, attempts = 20, sleep = () => delay(15000), sparkleKey = BETA5_SPARKLE_KEY, now, truth, warn = (line) => console.log(`::warning::${line}`) } = {}) {
  const served = await verifyServed(signedDir, { siteDir, trust, fetchImpl, attempts, sleep, sparkleKey, now });
  if (truth) checkTruth(served, await truth(), warn);
  return served.report;
}

/**
 * The deployed site against the API: the newest vetted desktop version in gpui-alpha, the newest vetted releases listed.
 * `truth.publishedAt` maps a tag to its publication time; releases published after `signedAt` (the deployed list's
 * publishedAt) only warn. The deployed list may then end in as many older entries as such releases pushed out.
 */
export function checkTruth({ gpuiVersion, releaseTags, signedAt }, { releaseTags: want, desktopVersion, desktopTag, publishedAt = {} }, warn = () => {}) {
  const signed = Date.parse(signedAt);
  const after = (tag) => typeof tag === 'string' && Date.parse(publishedAt[tag]) > signed;
  if (desktopVersion !== null && gpuiVersion !== desktopVersion) {
    if (!after(desktopTag)) {
      throw new Error(`gpui-alpha serves ${gpuiVersion}, but the newest vetted desktop release is ${desktopVersion}: its feed was not deployed; re-run the cancelled feed job of that release's desktop-gpui-sign run (clients/desktop/RELEASING.md)`);
    }
    warn(`desktop release ${desktopVersion} was published after this run signed its releases list; its own feed job deploys and checks it`);
  }
  const newer = want.filter(after);
  const expected = want.filter((tag) => !after(tag));
  const pushedOut = releaseTags.length - expected.length;
  if (JSON.stringify(releaseTags.slice(0, expected.length)) !== JSON.stringify(expected) || pushedOut < 0 || pushedOut > newer.length) {
    const missing = expected.filter((tag) => !releaseTags.includes(tag));
    const extra = releaseTags.filter((tag) => !want.includes(tag));
    const diff = [missing.length ? `missing ${missing.join(', ')}` : '', extra.length ? `not vetted or no longer newest: ${extra.join(', ')}` : ''].filter(Boolean).join('; ') || 'order differs';
    throw new Error(`releases.json does not list the newest vetted releases (${diff}): dispatch desktop-gpui-sign.yml on main with releases_only=true (clients/desktop/RELEASING.md)`);
  }
  for (const tag of newer) warn(`${tag} was published after this run signed its releases list; the feed job queued after this one checks it`);
}

async function verifyServed(signedDir, { siteDir, trust, fetchImpl, attempts, sleep, sparkleKey, now }) {
  const pins = trust ?? (await loadTrust());
  const [jsonPath, sigPath] = gpuiFiles(pins.channel);
  const expected = new Map();
  if (siteDir) {
    for (const path of [...BETA_FILES, jsonPath, sigPath, ...RELEASES_FILES]) expected.set(path, await readFile(join(siteDir, path)));
  } else {
    const gpui = await readSigned(signedDir, pins.channel);
    const releases = await readSigned(signedDir, null);
    expected.set(jsonPath, gpui.json).set(sigPath, gpui.sig).set(RELEASES_FILES[0], releases.json).set(RELEASES_FILES[1], releases.sig);
  }
  for (let attempt = 1; ; attempt++) {
    let problem;
    try {
      const at = now ?? Date.now();
      const live = await fetchLive([...BETA_FILES, jsonPath, sigPath, ...RELEASES_FILES], { fetchImpl, now: Date.now() + attempt });
      const report = checkBeta(live, { keys: pins.keys, sparkleKey, now: at });
      const stale = [...expected].filter(([path, bytes]) => !live.get(path).equals(bytes)).map(([path]) => path);
      if (stale.length === 0) {
        const { version: gpuiVersion } = checkLiveGpui(live, pins, at);
        const releases = verifyReleases(live.get(RELEASES_FILES[0]), live.get(RELEASES_FILES[1]), pins, { now: new Date(at) });
        return { report, gpuiVersion, releaseTags: releases.releases.map((entry) => entry.tag), signedAt: releases.publishedAt };
      }
      problem = `the live site does not serve the built ${stale.join(', ')}`;
    } catch (error) {
      problem = error.message;
    }
    if (attempt >= attempts) throw new Error(`GitHub Pages does not serve the built site: ${problem}`);
    await sleep();
  }
}

const describeBeta = (beta) => `beta ${beta.version} (${beta.expired ? `EXPIRED at ${beta.expiresAt}, kept as it is` : `expires ${beta.expiresAt}`})`;

// Run directly, on every OS: a Windows path (D:\a\...) or one with a space never equals `file://` + argv[1].
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const [command, ...args] = process.argv.slice(2);
  try {
    if ((command === 'build' || command === 'build-releases') && args.length === 2) {
      const result = await build(resolve(args[0]), resolve(args[1]), { releasesOnly: command === 'build-releases' });
      if (result.beta.expired) console.log(`::warning::the live beta.5 feed expired at ${result.beta.expiresAt}; it is kept byte for byte`);
      if (result.gpui.expired) console.log(`::warning::the live gpui-${result.gpui.channel} feed has expired; it is kept byte for byte`);
      const gpui = `gpui-${result.gpui.channel} ${result.gpui.version}${result.gpui.carried ? ' (kept from the live site)' : ''}`;
      const releases = `releases signed ${result.releases.publishedAt} (${result.releases.count} releases${result.releases.live ? ', the live feed, signed later than this run\'s' : ''})`;
      console.log(`built the Pages site: ${describeBeta(result.beta)}, ${gpui}, ${releases}`);
      for (const file of result.files) console.log(`  ${file}`);
    } else if (command === 'verify' && (args.length === 1 || args.length === 2)) {
      // The deploy is checked against the API (GH_TOKEN, GITHUB_REPOSITORY): a dropped feed fails here.
      const api = githubApi({ token: process.env.GH_TOKEN });
      const truth = () => sourceOfTruth({ repo: process.env.GITHUB_REPOSITORY, api, warn: (line) => console.log(`::warning::${line}`) });
      const beta = await verify(resolve(args[0]), { siteDir: args[1] && resolve(args[1]), truth });
      console.log(`GitHub Pages serves the built site; ${describeBeta(beta)}`);
    } else {
      console.error('usage: desktop-gpui-pages.mjs build|build-releases SIGNED_DIR SITE_DIR | verify SIGNED_DIR [SITE_DIR]');
      process.exit(2);
    }
  } catch (error) {
    console.error(`desktop-gpui-pages: ${error.message}`);
    process.exit(1);
  }
}
