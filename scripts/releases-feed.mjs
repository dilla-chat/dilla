#!/usr/bin/env node
// The signed releases feed (releases channel plan, Task 13; spec docs/superpowers/specs/2026-12-06-releases-channel-design.md).
// dillad polls it (internal/releasefeed, Task 14) and the Bot posts dilla's release notes from it.
//
// The document is format 1 of its own channel, "releases":
//   { format: 1, channel: "releases", publishedAt, expiresAt (publishedAt + 90 days),
//     releases: [{ tag, kind, version, title, publishedAt, body }] }
// `releases` holds the newest 20 vetted releases of dilla-chat/dilla, newest first (by publishedAt, then tag). The tag
// rules are internal/releasefeed's exactly (release split, 2026-12-09), and version = the tag without its prefix:
//   - kind "server"  for a tag v<X.Y.Z>[-<pre>] below 0.2.0, or server-v<X.Y.Z>[-<pre>] from 0.2.0 on (ServerTag);
//   - kind "desktop" for a tag desktop-gpui-v<X.Y.Z>[-<pre>], or desktop-v<X.Y.Z>[-<pre>] from 0.2.0 on (so beta.5's
//     Electron desktop-v0.1.0-beta.5 is none);
//   - every other tag and every draft is skipped. dillad skips an entry no rule knows, so build refuses one: the signer
//     never lists a release a reader drops.
// Vetted (provenance, `vet`): a release is listed only when all of these hold, else it is skipped with a warning
// naming its tag:
//   - it was made by github-actions[bot] (a release workflow, never by hand);
//   - its tag's commit, resolved through the API, is on main (so the release workflow that ran was main's reviewed
//     file, whose tag job also refuses a commit off main);
//   - a release workflow of its kind (PROVENANCE: the file before the rename or after it) succeeded for that tag and
//     commit: the `release` job of release.yml or server-release.yml (server), or the whole desktop-gpui-release.yml or
//     desktop-release.yml run (desktop). A workflow file GitHub does not know (a 404) lists no run.
// Accepted trust assumption: anyone with write access can still edit a vetted release's notes after publication.
// `title` is the release's name (its tag when it has none or the name is over 4 KiB, which dillad and the Bot refuse) and `body` its notes exactly as GitHub holds them (the REST
// `body`, which is what `gh release view --json body` prints; none is ""). A body over 64 KiB of UTF-8 is cut at a
// character and ends in "\n\n…" (cutBody): Task 14's verifier refuses a longer one, because a post must fit the
// gateway's frame.
//
// Canonical bytes, signature and keys are desktop-gpui-feed.mjs's: `JSON.stringify(doc) + "\n"`, a detached Ed25519
// signature (base64 + "\n") in `<feed>.sig`, by DESKTOP_METADATA_KEY_A (key slot A), verified under the keys pinned in
// clients/desktop/release-trust.json. Domain separation: the channel is "releases", which no desktop feed carries
// (internal/desktopdownload.Verify reads only "beta" and "alpha"), and the fields differ, so a desktop feed never
// verifies as this one and this one never as a desktop feed.
//
// It is published at https://dilla-chat.github.io/dilla/releases/releases.json (+ .sig), a folder of its own on the
// Pages branch that only releases-feed.yml commits (scripts/pages-branch.mjs), so no other folder changes a byte.
//
// Usage (two steps, so the key and the network never meet):
//   GH_TOKEN=... GITHUB_REPOSITORY=owner/name releases-feed.mjs fetch <listFile>
//       keyless: reads the releases from the API (retried on a 5xx or a network error), vets them and writes the newest
//       20 vetted entries to <listFile>
//   DESKTOP_METADATA_KEY_A=... releases-feed.mjs build <listFile> <outDir>
//       no network: signs the entries of <listFile> and writes <outDir>/releases.json and .json.sig
//   releases-feed.mjs verify <json> <sig>
//       checks a feed under the pinned keys
// The key is never printed or written; nothing here prints the feed's address.
import { createPublicKey, KeyObject, sign, verify as ed25519Verify } from 'node:crypto';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { pathToFileURL } from 'node:url';
import { FEED_BASE, canonical, loadTrust, privateKeyFrom } from './desktop-gpui-feed.mjs';
import { isGreen, isOwnRun, request, runJobs } from './server-release-gate.mjs';

export const CHANNEL = 'releases';
export const FEED_NAME = 'releases.json';
/** The feed's paths on the Pages site. */
export const FEED_FILES = Object.freeze([`releases/${FEED_NAME}`, `releases/${FEED_NAME}.sig`]);
export const FEED_URL = `${FEED_BASE}/${FEED_FILES[0]}`;
export const MAX_RELEASES = 20;
export const MAX_BODY_BYTES = 64 * 1024;
export const MAX_TITLE_BYTES = 4 * 1024; // internal/releasefeed.MaxTitleBytes, the Bot's bound on a release title
export const MAX_FEED_BYTES = 4 << 20; // internal/releasefeed.MaxFeedBytes
export const VALIDITY_MS = 90 * 86400000;
const MAX_VALIDITY_MS = 93 * 86400000;
const CLOCK_SKEW_MS = 5 * 60000;
const MAX_SIGNATURE_BYTES = 128;
const MAX_PAGES = 20;
const CUT_MARK = '\n\n\u2026';

const SIGNATURE = /^[A-Za-z0-9+/]{86}==$/;
const UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d{1,9})?Z$/;
// X.Y.Z without leading zeros, then an optional prerelease of dot-separated [0-9A-Za-z-] identifiers.
const VERSION = '(?:0|[1-9]\\d*)\\.(?:0|[1-9]\\d*)\\.(?:0|[1-9]\\d*)(?:-[0-9A-Za-z-]+(?:\\.[0-9A-Za-z-]+)*)?';
// VERSION at 0.2.0 or later by its X.Y.Z (every prerelease of 0.2.0 too), and below it: together they split the
// versions exactly as internal/releasefeed ServerTag does.
const VERSION_02 = '(?:[1-9]\\d*\\.(?:0|[1-9]\\d*)|0\\.(?:[2-9]|[1-9]\\d+))\\.(?:0|[1-9]\\d*)(?:-[0-9A-Za-z-]+(?:\\.[0-9A-Za-z-]+)*)?';
const VERSION_BELOW_02 = '0\\.[01]\\.(?:0|[1-9]\\d*)(?:-[0-9A-Za-z-]+(?:\\.[0-9A-Za-z-]+)*)?';
/** Each kind's tag rules (internal/releasefeed tagPatterns); group 1 of a match is the version. */
const KINDS = Object.freeze({
  server: Object.freeze([new RegExp(`^v(${VERSION_BELOW_02})$`), new RegExp(`^server-v(${VERSION_02})$`)]),
  desktop: Object.freeze([new RegExp(`^desktop-gpui-v(${VERSION})$`), new RegExp(`^desktop-v(${VERSION_02})$`)]),
});
const DOC_KEYS = ['format', 'channel', 'publishedAt', 'expiresAt', 'releases'];
const ENTRY_KEYS = ['tag', 'kind', 'version', 'title', 'publishedAt', 'body'];

/** `{ kind, version }` of a release tag, or null for a tag the feed does not list. */
export function kindOf(tag) {
  if (typeof tag !== 'string') return null;
  for (const [kind, patterns] of Object.entries(KINDS)) {
    for (const pattern of patterns) {
      const match = pattern.exec(tag);
      if (match) return { kind, version: match[1] };
    }
  }
  return null;
}

/** A body of at most MAX_BODY_BYTES of UTF-8: as it is when it fits, else cut at a character and marked. */
export function cutBody(body) {
  const text = body.toWellFormed();
  if (Buffer.byteLength(text) <= MAX_BODY_BYTES) return text;
  const room = MAX_BODY_BYTES - Buffer.byteLength(CUT_MARK);
  let bytes = 0;
  let end = 0;
  for (const char of text) {
    const size = Buffer.byteLength(char);
    if (bytes + size > room) break;
    bytes += size;
    end += char.length;
  }
  return text.slice(0, end) + CUT_MARK;
}

/** A release's title: its name, or its tag when it has none or the name is over MAX_TITLE_BYTES of UTF-8. */
function titleOf(name, tag) {
  const text = name ? name.toWellFormed() : '';
  return text && Buffer.byteLength(text) <= MAX_TITLE_BYTES ? text : tag;
}

const byNewest = (a, b) => Date.parse(b.publishedAt) - Date.parse(a.publishedAt) || (a.tag < b.tag ? 1 : a.tag > b.tag ? -1 : 0);

/**
 * The candidate entries of GitHub REST release objects, newest first: every published server and desktop release, as
 * `{ entry, release }`. Not vetted: `vetReleases` decides which are listed.
 */
export function candidatesFrom(releases) {
  if (!Array.isArray(releases)) throw new Error('the release list is not a list');
  const candidates = [];
  const seen = new Set();
  for (const release of releases) {
    if (!release || typeof release !== 'object') throw new Error('a release is not an object');
    if (release.draft !== false) continue;
    if (release.published_at === null) continue;
    const kind = kindOf(release.tag_name);
    if (!kind) continue;
    const tag = release.tag_name;
    if (typeof release.published_at !== 'string' || !UTC.test(release.published_at) || !Number.isFinite(Date.parse(release.published_at))) {
      throw new Error(`release ${tag} has no valid publication time`);
    }
    if (seen.has(tag)) throw new Error(`release ${tag} is listed twice`);
    seen.add(tag);
    if (release.body !== null && release.body !== undefined && typeof release.body !== 'string') throw new Error(`release ${tag} has a body that is not text`);
    if (release.name !== null && release.name !== undefined && typeof release.name !== 'string') throw new Error(`release ${tag} has a name that is not text`);
    const entry = {
      tag,
      kind: kind.kind,
      version: kind.version,
      title: titleOf(release.name, tag),
      publishedAt: release.published_at,
      body: cutBody(release.body ?? ''),
    };
    candidates.push({ entry, release });
  }
  return candidates.sort((a, b) => byNewest(a.entry, b.entry));
}

/** The newest 20 candidate entries, unvetted (tests and tooling; the CLI signs only `vetReleases`' output). */
export const entriesFrom = (releases) => candidatesFrom(releases).slice(0, MAX_RELEASES).map(({ entry }) => entry);

export const RELEASE_AUTHOR = 'github-actions[bot]';
/**
 * kind -> the workflows, any of which must have succeeded for the tag and its commit, each with its job that must have
 * (null: the run). The release split renamed both; a release made before the rename still vets by its old file.
 */
export const PROVENANCE = Object.freeze({
  server: Object.freeze([Object.freeze({ file: 'release.yml', job: 'release' }), Object.freeze({ file: 'server-release.yml', job: 'release' })]),
  desktop: Object.freeze([Object.freeze({ file: 'desktop-gpui-release.yml', job: null }), Object.freeze({ file: 'desktop-release.yml', job: null })]),
});
const COMMIT = /^[a-f0-9]{40}$/;

/**
 * Why a candidate may not be listed, or null when it may. `api(path)` GETs the GitHub API and returns parsed JSON; a
 * failure other than a missing tag throws, so a flaky API never shortens the list silently.
 */
export async function vet({ entry, release }, { repo, api, sleep }) {
  if (release.author?.login !== RELEASE_AUTHOR || release.author?.type !== 'Bot') return `not made by ${RELEASE_AUTHOR}`;
  let commit;
  try {
    commit = await api(`/repos/${repo}/commits/refs/tags/${entry.tag}`);
  } catch (error) {
    if (/failed \((404|422)\)/.test(error.message)) return 'its tag does not resolve to a commit';
    throw error;
  }
  const sha = commit?.sha;
  if (typeof sha !== 'string' || !COMMIT.test(sha)) return 'its tag does not resolve to a commit';
  // base...head = the tag's commit...main: "ahead" or "identical" means main contains the commit.
  const compare = await api(`/repos/${repo}/compare/${sha}...main`);
  if (compare?.status !== 'ahead' && compare?.status !== 'identical') return 'its commit is not on main';
  const provenance = PROVENANCE[entry.kind];
  for (const { file, job } of provenance) {
    let listing;
    try {
      listing = await api(`/repos/${repo}/actions/workflows/${file}/runs?head_sha=${sha}&per_page=100`);
    } catch (error) {
      // A workflow file GitHub does not know has made no release; any other failure is never a skip.
      if (/failed \(404\)/.test(error.message)) continue;
      throw error;
    }
    const runs = listing?.workflow_runs;
    if (!Array.isArray(runs)) throw new Error('malformed workflow run list');
    for (const run of runs.filter((r) => isOwnRun(r, repo, { file }) && r.head_sha === sha && r.head_branch === entry.tag)) {
      if (job === null) {
        if (isGreen(run)) return null;
        continue;
      }
      // Of every attempt: while the run is run again, its last attempt has no green release job yet, but the release is there.
      // The run made a release, so an empty list is an error whatever the run's status, and the feed is not built.
      const jobs = await runJobs(api, repo, run, { mayBeEmpty: false, ...(sleep ? { sleep } : {}) });
      if (jobs.some((j) => j?.name === job && j.status === 'completed' && j.conclusion === 'success')) return null;
    }
  }
  const { job } = provenance[0];
  return `no green ${provenance.map((p) => p.file).join(' or ')} ${job ? `${job} job` : 'run'} for the tag and its commit`;
}

/** The newest 20 vetted entries, newest first. `warn` gets one line per skipped candidate, naming only its tag. */
export async function vetReleases(releases, { repo, api, warn = () => {}, sleep }) {
  const accepted = [];
  for (const candidate of candidatesFrom(releases)) {
    if (accepted.length === MAX_RELEASES) break;
    const reason = await vet(candidate, { repo, api, sleep });
    if (reason) warn(`skipping ${candidate.entry.tag}: ${reason}`);
    else accepted.push(candidate.entry);
  }
  return accepted;
}

function checkSigner(privateKey, trust) {
  if (!(privateKey instanceof KeyObject) || privateKey.type !== 'private' || privateKey.asymmetricKeyType !== 'ed25519') throw new Error('the signer is not an Ed25519 private key');
  if (!trust || !Array.isArray(trust.keys) || trust.keys.length === 0) throw new Error('no pinned metadata key');
  const spki = createPublicKey(privateKey).export({ type: 'spki', format: 'der' });
  if (!trust.keys.some((key) => key.export({ type: 'spki', format: 'der' }).equals(spki))) throw new Error('the signer is not a pinned metadata key');
}

/**
 * Builds and signs the feed over feed entries (`vetReleases`' output). `privateKey` is an Ed25519 private KeyObject
 * whose public key `trust` pins. Returns `{ json, sig }` as Buffers, after verifying them as dillad would, which also
 * refuses malformed, unordered or too many entries.
 */
export function build(entries, { privateKey, trust, now = new Date() }) {
  checkSigner(privateKey, trust);
  if (!Array.isArray(entries) || entries.length === 0) throw new Error('no release to list (no vetted server or desktop release)');
  const doc = {
    format: 1,
    channel: CHANNEL,
    publishedAt: now.toISOString(),
    expiresAt: new Date(now.getTime() + VALIDITY_MS).toISOString(),
    releases: entries,
  };
  const json = canonical(doc);
  const sig = Buffer.from(sign(null, json, privateKey).toString('base64') + '\n');
  verify(json, sig, trust, { now });
  return { json, sig };
}

const validDate = (text) => typeof text === 'string' && UTC.test(text) && Number.isFinite(Date.parse(text));

/**
 * Verifies a releases feed the way dillad must: the detached signature over the exact bytes under a pinned key,
 * before any parsing; then the canonical format-1 document of channel "releases", its dates, and every entry.
 * Returns the document.
 */
export function verify(json, sig, trust, { now = new Date() } = {}) {
  if (!trust || !Array.isArray(trust.keys) || trust.keys.length === 0) throw new Error('no pinned metadata key');
  const bytes = Buffer.isBuffer(json) ? json : Buffer.from(json);
  const sigBytes = Buffer.isBuffer(sig) ? sig : Buffer.from(sig);
  if (bytes.length === 0 || bytes.length > MAX_FEED_BYTES) throw new Error('feed size out of bounds');
  if (sigBytes.length > MAX_SIGNATURE_BYTES) throw new Error('malformed feed signature');
  const sigText = sigBytes.toString('latin1').replace(/\n$/, '');
  if (!SIGNATURE.test(sigText)) throw new Error('malformed feed signature');
  const raw = Buffer.from(sigText, 'base64');
  if (!trust.keys.some((key) => ed25519Verify(null, bytes, key, raw))) throw new Error('feed signature does not verify under the pinned keys');

  const doc = JSON.parse(bytes.toString('utf8'));
  if (!doc || typeof doc !== 'object' || Array.isArray(doc) || Object.keys(doc).join() !== DOC_KEYS.join()) throw new Error('feed document does not have the releases format-1 fields');
  if (!canonical(doc).equals(bytes)) throw new Error('feed document is not canonical');
  if (doc.format !== 1) throw new Error('feed format is not 1');
  if (doc.channel !== CHANNEL) throw new Error(`feed channel ${JSON.stringify(doc.channel)} is not ${CHANNEL}`);
  if (!validDate(doc.publishedAt) || !validDate(doc.expiresAt)) throw new Error('feed date is not a UTC timestamp');
  const published = Date.parse(doc.publishedAt);
  const expires = Date.parse(doc.expiresAt);
  const at = now.getTime();
  if (published > at + CLOCK_SKEW_MS || expires <= at || expires <= published || expires - published > MAX_VALIDITY_MS) {
    throw new Error('feed is expired or its dates are invalid');
  }
  if (!Array.isArray(doc.releases)) throw new Error('feed releases are not a list');
  if (doc.releases.length > MAX_RELEASES) throw new Error(`feed lists more than ${MAX_RELEASES} releases`);
  const tags = new Set();
  doc.releases.forEach((entry, i) => {
    if (!entry || typeof entry !== 'object' || Array.isArray(entry) || Object.keys(entry).join() !== ENTRY_KEYS.join()) throw new Error(`feed entry ${i} does not have the entry fields`);
    // Refused, never skipped: dillad skips an entry whose kind or tag no rule knows, so the signer never lists one.
    const kind = kindOf(entry.tag);
    if (!kind || kind.kind !== entry.kind) throw new Error(`feed entry ${i}: not a server or desktop release (its tag matches no rule of its kind)`);
    if (entry.version !== kind.version) throw new Error(`feed entry ${i}: version is not its tag's`);
    if (tags.has(entry.tag)) throw new Error(`feed entry ${i} lists a tag twice`);
    tags.add(entry.tag);
    if (typeof entry.title !== 'string' || entry.title.length === 0 || !entry.title.isWellFormed() || Buffer.byteLength(entry.title) > MAX_TITLE_BYTES) throw new Error(`feed entry ${i}: invalid title`);
    if (!validDate(entry.publishedAt)) throw new Error(`feed entry ${i}: publishedAt is not a UTC timestamp`);
    if (typeof entry.body !== 'string' || !entry.body.isWellFormed()) throw new Error(`feed entry ${i}: invalid body`);
    if (Buffer.byteLength(entry.body) > MAX_BODY_BYTES) throw new Error(`feed entry ${i}: body is over 64 KiB`);
    if (i > 0 && byNewest(doc.releases[i - 1], entry) > 0) throw new Error('feed releases are not newest first');
  });
  return doc;
}

const REPO = /^[\w.-]+\/[\w.-]+$/;

/**
 * A GitHub API reader for GH_TOKEN: server-release-gate.mjs's `request`, which retries a GET on a 5xx or a network
 * error, refuses redirects and never logs the token. Paths start with /repos/.
 */
export function githubApi({ token, fetchImpl = fetch, sleep = delay, log = (line) => console.log(line) } = {}) {
  if (!token) throw new Error('GH_TOKEN is required');
  return (path, extra) => request({ token, fetchImpl, sleep, log, path, ...extra });
}

/** Every release of `repo` (owner/name), page by page. */
export async function fetchReleases({ repo, api }) {
  if (typeof repo !== 'string' || !REPO.test(repo)) throw new Error('GITHUB_REPOSITORY must be owner/name');
  const releases = [];
  for (let page = 1; ; page++) {
    if (page > MAX_PAGES) throw new Error(`more than ${MAX_PAGES} pages of releases`);
    const list = await api(`/repos/${repo}/releases?per_page=100&page=${page}`);
    if (!Array.isArray(list)) throw new Error('the release list is not a list');
    releases.push(...list);
    if (list.length < 100) return releases;
  }
}

/**
 * What the live site must serve, from the API now: the tags of the newest 20 vetted releases and the newest vetted
 * desktop version and tag (null when none of the 20 is a desktop release), and each tag's publishedAt. desktop-gpui-pages.mjs verify checks a
 * Pages commit against it, so a feed a cancelled job dropped fails loudly.
 */
export async function sourceOfTruth({ repo, api, warn }) {
  const entries = await vetReleases(await fetchReleases({ repo, api }), { repo, api, warn });
  const desktop = entries.find((e) => e.kind === 'desktop');
  return {
    releaseTags: entries.map((e) => e.tag),
    desktopVersion: desktop?.version ?? null,
    desktopTag: desktop?.tag ?? null,
    publishedAt: Object.fromEntries(entries.map((e) => [e.tag, e.publishedAt])),
  };
}

/** CLI fetch (keyless): the newest 20 vetted entries, written to `listFile` as JSON. Needs no key and never reads one. */
export async function fetchCommand(listFile, { env = process.env, api, warn = (line) => console.log(`::warning::${line}`) } = {}) {
  const repo = env.GITHUB_REPOSITORY;
  const reader = api ?? githubApi({ token: env.GH_TOKEN });
  const entries = await vetReleases(await fetchReleases({ repo, api: reader }), { repo, api: reader, warn });
  if (entries.length === 0) throw new Error('no vetted release to list');
  await mkdir(dirname(resolve(listFile)), { recursive: true });
  await writeFile(listFile, JSON.stringify(entries) + '\n', { flag: 'wx' });
  return { count: entries.length, newest: entries[0].tag };
}

/** CLI build (no network): signs the entries in `listFile` with DESKTOP_METADATA_KEY_A under the pinned trust. */
export async function buildCommand(listFile, outDir, { env = process.env, trust, now } = {}) {
  const pins = trust ?? (await loadTrust());
  const privateKey = privateKeyFrom(env.DESKTOP_METADATA_KEY_A);
  const entries = JSON.parse(await readFile(listFile, 'utf8'));
  const { json, sig } = build(entries, { privateKey, trust: pins, now });
  await mkdir(outDir, { recursive: true });
  const file = join(resolve(outDir), FEED_NAME);
  await writeFile(file, json, { flag: 'wx' });
  await writeFile(file + '.sig', sig, { flag: 'wx' });
  const doc = JSON.parse(json.toString('utf8'));
  return { file, count: doc.releases.length, newest: doc.releases[0].tag };
}

// Run directly, on every OS: a Windows path (D:\a\...) or one with a space never equals `file://` + argv[1].
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const [command, ...args] = process.argv.slice(2);
  try {
    if (command === 'fetch' && args.length === 1) {
      const { count, newest } = await fetchCommand(args[0]);
      console.log(`vetted ${count} releases, newest ${newest}`);
    } else if (command === 'build' && args.length === 2) {
      const { count, newest } = await buildCommand(args[0], args[1]);
      console.log(`signed ${FEED_NAME} (+ .sig): ${count} releases, newest ${newest}`);
    } else if (command === 'verify' && args.length === 2) {
      const doc = verify(await readFile(args[0]), await readFile(args[1]), await loadTrust());
      console.log(`the releases feed verifies under the pinned key: ${doc.releases.length} releases, newest ${doc.releases[0]?.tag ?? 'none'} (expires ${doc.expiresAt})`);
    } else {
      console.error('usage: releases-feed.mjs fetch LIST_FILE | build LIST_FILE OUT_DIR | verify FEED_JSON FEED_SIG');
      process.exit(2);
    }
  } catch (error) {
    console.error(`releases-feed: ${error.message}`);
    process.exit(1);
  }
}
