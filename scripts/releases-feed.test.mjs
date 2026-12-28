// Tests for scripts/releases-feed.mjs (releases channel plan, Task 13). Every key is a throwaway generated here; the
// GitHub API is a fake `gh`.
import assert from 'node:assert/strict';
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign } from 'node:crypto';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';

import { entries as fixtureEntries, NOW as FIXTURE_NOW } from '../internal/releasefeed/testdata/gen.mjs';
import { assetNames, build as buildDesktopFeed, parseTrust, verify as verifyDesktopFeed } from './desktop-gpui-feed.mjs';
import {
  CHANNEL, FEED_FILES, FEED_URL, MAX_BODY_BYTES, MAX_RELEASES, MAX_TITLE_BYTES, VALIDITY_MS, build, buildCommand, cutBody, entriesFrom,
  fetchCommand, fetchReleases, githubApi, kindOf, PROVENANCE, sourceOfTruth, verify, vetReleases,
} from './releases-feed.mjs';

const NOW = new Date('2026-12-06T12:00:00.000Z');

const temps = [];
after(async () => { for (const dir of temps) await rm(dir, { recursive: true, force: true }); });
async function tempDir() {
  const dir = await mkdtemp(join(tmpdir(), 'releases-feed-'));
  temps.push(dir);
  return dir;
}

function testKey() {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const pem = publicKey.export({ type: 'spki', format: 'pem' });
  return { privateKey, trust: parseTrust(JSON.stringify({ metadataKeys: [pem], channel: 'alpha' })) };
}

/** A GitHub REST release object. `minute` orders publication within the day. */
function release(tag, minute, { draft = false, name = `Dilla ${tag}`, body = `notes of ${tag}\n`, author = BOT } = {}) {
  const at = new Date(Date.UTC(2026, 11, 1, 0, minute)).toISOString().replace('.000Z', 'Z');
  return { tag_name: tag, name, body, draft, prerelease: true, published_at: draft ? null : at, created_at: at, author };
}
const BOT = { login: 'github-actions[bot]', type: 'Bot' };
const REPO = 'dilla-chat/dilla';
const shaOf = (tag) => createHash('sha1').update(tag).digest('hex');

/**
 * A fake GitHub API for vetting. Every release is vetted unless `over` says otherwise, per tag:
 * { author, offMain, noTag, run: 'none' | 'red' | 'running' (server: the run is in progress, its release job green) }.
 */
function fakeApi(releases, over = {}) {
  const calls = [];
  const api = async (path) => {
    calls.push(path);
    const page = /^\/repos\/dilla-chat\/dilla\/releases\?per_page=100&page=(\d+)$/.exec(path);
    if (page) return Number(page[1]) === 1 ? structuredClone(releases) : [];
    const tag = /\/commits\/refs\/tags\/(.+)$/.exec(path)?.[1];
    if (tag) {
      if (over[tag]?.noTag) throw new Error(`GitHub API GET ${path} failed (404)`);
      return { sha: shaOf(tag) };
    }
    const compare = /\/compare\/([a-f0-9]{40})\.\.\.main$/.exec(path);
    if (compare) {
      const t = releases.find((r) => shaOf(r.tag_name) === compare[1])?.tag_name;
      return { status: over[t]?.offMain ? 'diverged' : 'ahead' };
    }
    const runs = /\/actions\/workflows\/([\w.-]+)\/runs\?head_sha=([a-f0-9]{40})&per_page=100$/.exec(path);
    if (runs) {
      const t = releases.find((r) => shaOf(r.tag_name) === runs[2])?.tag_name;
      // The workflow that made the release: by default the one of its tag's format, or `over[tag].file`.
      const file = over[t]?.file ?? (t.startsWith('v') ? 'release.yml' : t.startsWith('server-v') ? 'server-release.yml' : t.startsWith('desktop-gpui-v') ? 'desktop-gpui-release.yml' : 'desktop-release.yml');
      const mode = over[t]?.run;
      if (over[t]?.missing?.includes(runs[1])) throw new Error(`GitHub API GET ${path} failed (404)`);
      if (runs[1] !== file || mode === 'none') return { workflow_runs: [] };
      const run = {
        id: 100 + releases.indexOf(releases.find((r) => r.tag_name === t)), run_number: 1, path: `.github/workflows/${file}`, head_sha: runs[2], head_branch: t,
        repository: { full_name: REPO }, head_repository: { full_name: REPO },
        status: mode === 'running' ? 'in_progress' : 'completed', conclusion: mode === 'running' ? null : mode === 'red' ? 'failure' : 'success',
      };
      return { workflow_runs: [run] };
    }
    const jobs = /\/actions\/runs\/(\d+)\/jobs\?filter=all&per_page=30&page=1$/.exec(path);
    if (jobs) {
      const t = releases[Number(jobs[1]) - 100].tag_name;
      const red = over[t]?.run === 'red';
      return { total_count: 3, jobs: [{ id: 1, name: 'tag', status: 'completed', conclusion: 'success' }, { id: 2, name: 'release', status: 'completed', conclusion: red ? 'failure' : 'success' }, { id: 3, name: 'releases-feed', status: 'in_progress', conclusion: null }] };
    }
    throw new Error(`GitHub API GET ${path} failed (404)`);
  };
  return { api, calls };
}

function resign(text, privateKey) {
  const json = Buffer.from(text);
  return { json, sig: Buffer.from(sign(null, json, privateKey).toString('base64') + '\n') };
}

test('the feed lives in its own folder of the Pages site', () => {
  assert.equal(CHANNEL, 'releases');
  assert.equal(MAX_RELEASES, 20);
  assert.equal(MAX_BODY_BYTES, 64 * 1024);
  assert.equal(VALIDITY_MS, 90 * 86400000);
  assert.deepEqual(FEED_FILES, ['releases/releases.json', 'releases/releases.json.sig']);
  assert.equal(FEED_URL, 'https://dilla-chat.github.io/dilla/releases/releases.json');
});

// internal/releasefeed's tag rules exactly (release split, Task 6): a server release is v<version> below 0.2.0 and
// server-v<version> from 0.2.0 on (ServerTag); a desktop release is desktop-gpui-v<version>, or desktop-v<version> from
// 0.2.0 on, so Electron's desktop-v0.1.0-beta.5 is none. build refuses what dillad would skip.
test('kinds: v* below 0.2.0 and server-v* from 0.2.0 are server releases, desktop-gpui-v* and desktop-v* from 0.2.0 desktop ones', () => {
  assert.deepEqual(kindOf('v0.1.0-gpui14'), { kind: 'server', version: '0.1.0-gpui14' });
  assert.deepEqual(kindOf('v0.1.9'), { kind: 'server', version: '0.1.9' });
  assert.deepEqual(kindOf('server-v0.2.0'), { kind: 'server', version: '0.2.0' });
  assert.deepEqual(kindOf('server-v0.2.0-rc.1'), { kind: 'server', version: '0.2.0-rc.1' });
  assert.deepEqual(kindOf('server-v1.2.3'), { kind: 'server', version: '1.2.3' });
  assert.deepEqual(kindOf('server-v0.10.0'), { kind: 'server', version: '0.10.0' });
  assert.deepEqual(kindOf('desktop-gpui-v0.2.0-alpha.13'), { kind: 'desktop', version: '0.2.0-alpha.13' });
  assert.deepEqual(kindOf('desktop-gpui-v0.1.0-alpha.1'), { kind: 'desktop', version: '0.1.0-alpha.1' });
  assert.deepEqual(kindOf('desktop-v0.2.0-alpha.29'), { kind: 'desktop', version: '0.2.0-alpha.29' });
  assert.deepEqual(kindOf('desktop-v1.0.0'), { kind: 'desktop', version: '1.0.0' });
  for (const tag of ['desktop-v0.1.0-beta.5', 'desktop-v0.1.9', 'v0.2.0', 'v1.2.3', 'v0.2.0-rc.1', 'server-v0.1.1', 'server-v0.0.0-dryrun.1', 'v1.2', 'vnext', 'v01.2.3', 'server-v01.2.3',
    'release-1', 'v0.1.3 ', 'desktop-gpui-v1', 'xv0.1.3', 'v0.1.3-', 'v0.1.3-a..b', 'server-v', 'desktop-v', '']) {
    assert.equal(kindOf(tag), null, tag);
  }
});

test('build refuses an entry dillad would skip, so the signer never lists a release a reader drops', () => {
  const { privateKey, trust } = testKey();
  for (const [tag, kind, version] of [['desktop-v0.1.0-beta.5', 'desktop', '0.1.0-beta.5'], ['v0.2.0', 'server', '0.2.0'], ['server-v0.1.1', 'server', '0.1.1'], ['nightly', 'tool', '1.0.0']]) {
    const entry = { tag, kind, version, title: tag, publishedAt: '2026-12-01T00:00:00Z', body: '' };
    assert.throws(() => build([entry], { privateKey, trust, now: NOW }), /feed entry 0: not a server or desktop release/, tag);
  }
  // The error names the entry by index, never by its tag.
  const entry = { tag: 'v0.2.0', kind: 'server', version: '0.2.0', title: 't', publishedAt: '2026-12-01T00:00:00Z', body: '' };
  assert.throws(() => build([entry], { privateKey, trust, now: NOW }), (error) => !error.message.includes('v0.2.0'));
});

test('builds the newest 20 releases, newest first, by kind', async () => {
  const { privateKey, trust } = testKey();
  const releases = [];
  for (let i = 0; i < 15; i++) releases.push(release(`v0.1.0-gpui${i}`, 2 * i));
  for (let i = 0; i < 15; i++) releases.push(release(`desktop-gpui-v0.2.0-alpha.${i}`, 2 * i + 1));
  const shuffled = [...releases.filter((_, i) => i % 2), ...releases.filter((_, i) => i % 2 === 0)];
  const { json, sig } = build(entriesFrom(shuffled), { privateKey, trust, now: NOW });
  const doc = verify(json, sig, trust, { now: NOW });
  assert.deepEqual(Object.keys(doc), ['format', 'channel', 'publishedAt', 'expiresAt', 'releases']);
  assert.equal(doc.format, 1);
  assert.equal(doc.channel, 'releases');
  assert.equal(doc.publishedAt, NOW.toISOString());
  assert.equal(Date.parse(doc.expiresAt) - Date.parse(doc.publishedAt), VALIDITY_MS);
  assert.equal(doc.releases.length, 20);
  // Minutes 29 down to 10: desktop at odd minutes, server at even ones.
  assert.deepEqual(doc.releases.map((r) => r.tag), Array.from({ length: 20 }, (_, i) => {
    const minute = 29 - i;
    return minute % 2 ? `desktop-gpui-v0.2.0-alpha.${(minute - 1) / 2}` : `v0.1.0-gpui${minute / 2}`;
  }));
  assert.deepEqual(doc.releases[0], {
    tag: 'desktop-gpui-v0.2.0-alpha.14', kind: 'desktop', version: '0.2.0-alpha.14', title: 'Dilla desktop-gpui-v0.2.0-alpha.14',
    publishedAt: '2026-12-01T00:29:00Z', body: 'notes of desktop-gpui-v0.2.0-alpha.14\n',
  });
  assert.deepEqual(doc.releases[1].kind, 'server');
  assert.ok(json.equals(Buffer.from(JSON.stringify(doc) + '\n')), 'the canonical bytes are JSON.stringify(doc) + "\\n"');
});

test('skips drafts and unknown tags', () => {
  const entries = entriesFrom([
    release('v0.1.0-gpui15', 5),
    release('v0.1.0-gpui16', 6, { draft: true }),
    { ...release('v0.1.0-gpui17', 7), published_at: null },
    release('desktop-v0.1.0-beta.5', 8),
    release('nightly', 9),
    release('desktop-gpui-v0.2.0-alpha.14', 4, { name: '' }),
  ]);
  assert.deepEqual(entries.map((e) => [e.tag, e.kind, e.title]), [
    ['v0.1.0-gpui15', 'server', 'Dilla v0.1.0-gpui15'],
    ['desktop-gpui-v0.2.0-alpha.14', 'desktop', 'desktop-gpui-v0.2.0-alpha.14'],
  ]);
  assert.throws(() => entriesFrom([release('v0.1.0-gpui15', 5), release('v0.1.0-gpui15', 6)]), /twice/);
  assert.throws(() => entriesFrom([{ ...release('v0.1.0-gpui15', 5), published_at: 'yesterday' }]), /publication time/);
});

test('a name over 4 KiB is listed under its tag, so the feed still signs and the Bot can post it', () => {
  assert.equal(MAX_TITLE_BYTES, 4 * 1024); // internal/releasefeed.MaxTitleBytes, the Bot's own bound
  const { privateKey, trust } = testKey();
  const entries = entriesFrom([
    release('v0.1.0', 1, { name: 'é'.repeat(MAX_TITLE_BYTES / 2) }),
    release('v0.1.1', 2, { name: 'é'.repeat(MAX_TITLE_BYTES / 2) + 'x' }),
  ]);
  assert.deepEqual(entries.map((e) => [e.tag, Buffer.byteLength(e.title)]), [['v0.1.1', 6], ['v0.1.0', MAX_TITLE_BYTES]]);
  assert.equal(verify(...Object.values(build(entries, { privateKey, trust, now: NOW })), trust, { now: NOW }).releases.length, 2);
});

test('keeps each body byte for byte', () => {
  const { privateKey, trust } = testKey();
  const bodies = [
    '## What changed\r\n\r\n* **Bold** `code` <b>html</b> — emoji \u{1F389}\r\n| a | b |\n|---|---|\n',
    '',
    '   trailing spaces   \n\n\n',
    '"quotes" \\ backslash \u0000 nul   separator',
    'x'.repeat(MAX_BODY_BYTES),
  ];
  const releases = bodies.map((body, i) => release(`v0.1.${i}`, i, { body }));
  releases.push({ ...release('v0.1.9', 9), body: null });
  const doc = verify(...Object.values(build(entriesFrom(releases), { privateKey, trust, now: NOW })), trust, { now: NOW });
  const byTag = Object.fromEntries(doc.releases.map((r) => [r.tag, r.body]));
  bodies.forEach((body, i) => assert.equal(byTag[`v0.1.${i}`], body));
  assert.equal(byTag['v0.1.9'], '');
});

test('a body over 64 KiB is cut at a character, the same way every time', () => {
  const long = 'a'.repeat(MAX_BODY_BYTES - 5) + '\u{1F389}'.repeat(10);
  const cut = cutBody(long);
  assert.ok(Buffer.byteLength(cut) <= MAX_BODY_BYTES);
  assert.ok(cut.endsWith('\n\n…'));
  assert.ok(cut.isWellFormed());
  assert.ok(long.startsWith(cut.slice(0, -3)));
  assert.equal(cutBody(long), cut);
  assert.equal(cutBody('short'), 'short');
  const { privateKey, trust } = testKey();
  const doc = verify(...Object.values(build(entriesFrom([release("v0.1.0", 1, { body: long })]), { privateKey, trust, now: NOW })), trust, { now: NOW });
  assert.equal(doc.releases[0].body, cut);
});

test('verify refuses an unsigned, tampered, expired or non-releases document', () => {
  const { privateKey, trust } = testKey();
  const { json, sig } = build(entriesFrom([release("v0.1.0-gpui14", 1)]), { privateKey, trust, now: NOW });
  const text = json.toString();
  assert.equal(verify(json, sig, trust, { now: NOW }).releases.length, 1);

  // Unsigned or badly signed.
  assert.throws(() => verify(json, Buffer.from(''), trust, { now: NOW }), /malformed feed signature/);
  assert.throws(() => verify(json, Buffer.from('not a signature\n'), trust, { now: NOW }), /malformed feed signature/);
  assert.throws(() => verify(json, Buffer.from(sign(null, json, generateKeyPairSync('ed25519').privateKey).toString('base64') + '\n'), trust, { now: NOW }), /does not verify/);
  // Tampered.
  assert.throws(() => verify(Buffer.from(text.replace('notes of', 'NOTES OF')), sig, trust, { now: NOW }), /does not verify/);
  assert.throws(() => verify(Buffer.concat([json, Buffer.from(' ')]), sig, trust, { now: NOW }), /does not verify/);
  // Expired, or not yet published.
  assert.throws(() => verify(json, sig, trust, { now: new Date(NOW.getTime() + VALIDITY_MS) }), /expired/);
  assert.throws(() => verify(json, sig, trust, { now: new Date(NOW.getTime() - 10 * 60000) }), /expired or its dates are invalid/);

  // Signed, but not a releases document.
  const doc = JSON.parse(text);
  const signed = (edit) => { const d = structuredClone(doc); edit(d); return resign(JSON.stringify(d) + '\n', privateKey); };
  const refuses = (edit, pattern) => { const r = signed(edit); assert.throws(() => verify(r.json, r.sig, trust, { now: NOW }), pattern); };
  refuses((d) => { d.channel = 'alpha'; }, /channel "alpha" is not releases/);
  refuses((d) => { d.channel = 'beta'; }, /channel "beta" is not releases/);
  refuses((d) => { d.format = 2; }, /format is not 1/);
  refuses((d) => { d.version = '0.1.0'; }, /fields/);
  refuses((d) => { d.expiresAt = new Date(NOW.getTime() + 94 * 86400000).toISOString(); }, /dates are invalid/);
  refuses((d) => { d.releases[0].kind = 'desktop'; }, /feed entry 0: not a server or desktop release/);
  refuses((d) => { d.releases[0].version = '0.1.0-gpui15'; }, /version/);
  refuses((d) => { d.releases[0].body = 'x'.repeat(MAX_BODY_BYTES + 1); }, /body .* over 64 KiB/);
  refuses((d) => { d.releases[0].title = 't'.repeat(MAX_TITLE_BYTES + 1); }, /title/);
  refuses((d) => { d.releases[0].extra = true; }, /entry .* fields/);
  refuses((d) => { d.releases[0].publishedAt = 'now'; }, /UTC/);
  refuses((d) => { d.releases = Array.from({ length: 21 }, (_, i) => ({ ...d.releases[0], tag: `v0.1.${i}`, version: `0.1.${i}` })); }, /more than 20/);
  refuses((d) => { d.releases.push({ ...d.releases[0] }); }, /twice/);
  refuses((d) => { d.releases.push({ ...d.releases[0], tag: 'v0.0.1', version: '0.0.1', publishedAt: '2026-12-02T00:00:00Z' }); }, /newest first/);
  // Not canonical: the same document pretty-printed.
  const pretty = resign(JSON.stringify(doc, null, 2) + '\n', privateKey);
  assert.throws(() => verify(pretty.json, pretty.sig, trust, { now: NOW }), /not canonical/);
  // No pins.
  assert.throws(() => verify(json, sig, { keys: [] }, { now: NOW }), /no pinned metadata key/);
});

test('a desktop feed never verifies as the releases feed, nor the releases feed as a desktop feed', async () => {
  const { privateKey, trust } = testKey();
  const assets = await tempDir();
  for (const name of assetNames('0.2.0-alpha.1')) await writeFile(join(assets, name), `asset ${name}\n`);
  const desktop = await buildDesktopFeed(assets, '0.2.0-alpha.1', 'alpha', { privateKey, trust, now: NOW });
  assert.throws(() => verify(desktop.json, desktop.sig, trust, { now: NOW }), /fields|not releases/);

  const releases = build(entriesFrom([release("v0.1.0-gpui14", 1)]), { privateKey, trust, now: NOW });
  assert.throws(() => verifyDesktopFeed(releases.json, releases.sig, trust, { now: NOW }), /fields|not alpha/);
  assert.throws(() => verifyDesktopFeed(releases.json, releases.sig, trust, { channel: 'releases', now: NOW }), /fields/);
});

test('build refuses a signer the trust file does not pin', () => {
  const { trust } = testKey();
  assert.throws(() => build(entriesFrom([release("v0.1.0", 1)]), { privateKey: generateKeyPairSync('ed25519').privateKey, trust, now: NOW }), /not a pinned metadata key/);
  assert.throws(() => build(entriesFrom([release("v0.1.0", 1)]), { privateKey: 'key', trust, now: NOW }), /not an Ed25519 private key/);
  const { privateKey, trust: own } = testKey();
  assert.throws(() => build([], { privateKey, trust: own, now: NOW }), /no release/);
  // build signs entries, never raw releases: a list that is not the feed's entries is refused.
  assert.throws(() => build([release('v0.1.0', 1)], { privateKey, trust: own, now: NOW }), /entry fields/);
  assert.throws(() => build([...entriesFrom([release('v0.1.0', 1), release('server-v0.2.0', 2)])].reverse(), { privateKey, trust: own, now: NOW }), /newest first/);
});

test('signs only releases made by the release workflows from main', async () => {
  const releases = [
    release('v0.1.0-gpui15', 20, { body: 'server notes\n' }),
    release('desktop-gpui-v0.2.0-alpha.14', 19),
    release('v0.1.0-gpui14', 18),
    release('v0.1.0-hand', 17, { author: { login: 'jonas', type: 'User' } }),
    release('v0.1.0-botlike', 16, { author: { login: 'github-actions[bot]', type: 'User' } }),
    release('v0.1.0-offmain', 15),
    release('desktop-gpui-v0.2.0-alpha.13', 14),
    release('v0.1.0-norun', 13),
    release('v0.1.0-red', 12),
    release('desktop-gpui-v0.2.0-alpha.12', 11),
    release('v0.1.0-notag', 10),
  ];
  const over = {
    'v0.1.0-gpui15': { run: 'running' }, // release.yml still finishing: its release job is green
    'v0.1.0-offmain': { offMain: true },
    'desktop-gpui-v0.2.0-alpha.13': { offMain: true },
    'v0.1.0-norun': { run: 'none' },
    'v0.1.0-red': { run: 'red' },
    'desktop-gpui-v0.2.0-alpha.12': { run: 'running' }, // a desktop run must be green as a whole
    'v0.1.0-notag': { noTag: true },
  };
  const { api } = fakeApi(releases, over);
  const warnings = [];
  const entries = await vetReleases(releases, { repo: REPO, api, warn: (line) => warnings.push(line) });
  assert.deepEqual(entries.map((e) => e.tag), ['v0.1.0-gpui15', 'desktop-gpui-v0.2.0-alpha.14', 'v0.1.0-gpui14']);
  assert.equal(entries[0].body, 'server notes\n');
  assert.deepEqual(warnings, [
    'skipping v0.1.0-hand: not made by github-actions[bot]',
    'skipping v0.1.0-botlike: not made by github-actions[bot]',
    'skipping v0.1.0-offmain: its commit is not on main',
    'skipping desktop-gpui-v0.2.0-alpha.13: its commit is not on main',
    'skipping v0.1.0-norun: no green release.yml or server-release.yml release job for the tag and its commit',
    'skipping v0.1.0-red: no green release.yml or server-release.yml release job for the tag and its commit',
    'skipping desktop-gpui-v0.2.0-alpha.12: no green desktop-gpui-release.yml or desktop-release.yml run for the tag and its commit',
    'skipping v0.1.0-notag: its tag does not resolve to a commit',
  ]);
  // An API failure is never a skip: the list is not shortened silently.
  const broken = async (path) => { if (path.includes('/compare/')) throw new Error('GitHub API GET /compare failed (500)'); return api(path); };
  await assert.rejects(vetReleases(releases, { repo: REPO, api: broken }), /failed \(500\)/);
});

// The release split renamed release.yml to server-release.yml and desktop-gpui-release.yml to desktop-release.yml: a
// release either made is vetted, whatever its tag's format, so the releases published before the rename still list.
test('vet accepts a release made by either the old or the renamed workflow', async () => {
  assert.deepEqual(PROVENANCE, {
    server: [{ file: 'release.yml', job: 'release' }, { file: 'server-release.yml', job: 'release' }],
    desktop: [{ file: 'desktop-gpui-release.yml', job: null }, { file: 'desktop-release.yml', job: null }],
  });
  const releases = [
    release('desktop-v0.2.0-alpha.29', 9),
    release('server-v0.2.0', 8),
    release('desktop-gpui-v0.2.0-alpha.28', 7, { body: 'bridge\n' }),
    release('v0.1.0-gpui17', 6),
    release('server-v0.2.1', 5),
    release('desktop-gpui-v0.2.0-alpha.27', 4),
    release('v0.1.0-gpui16', 3),
    release('desktop-v0.2.0-alpha.30', 2),
  ];
  const over = {
    'desktop-gpui-v0.2.0-alpha.28': { file: 'desktop-release.yml' }, // the bridge, tagged in the old format, built by the renamed file
    'v0.1.0-gpui17': { file: 'server-release.yml' },
    'server-v0.2.1': { run: 'red' }, // its server-release.yml release job failed
    'desktop-gpui-v0.2.0-alpha.27': { missing: ['desktop-release.yml'] }, // a workflow file GitHub does not know lists no run
    'v0.1.0-gpui16': { missing: ['server-release.yml'] },
    'desktop-v0.2.0-alpha.30': { file: 'desktop-gpui-sign.yml' }, // only a workflow of PROVENANCE makes a release
  };
  const { api } = fakeApi(releases, over);
  const warnings = [];
  const entries = await vetReleases(releases, { repo: REPO, api, warn: (line) => warnings.push(line) });
  assert.deepEqual(entries.map((e) => [e.tag, e.kind, e.version]), [
    ['desktop-v0.2.0-alpha.29', 'desktop', '0.2.0-alpha.29'],
    ['server-v0.2.0', 'server', '0.2.0'],
    ['desktop-gpui-v0.2.0-alpha.28', 'desktop', '0.2.0-alpha.28'],
    ['v0.1.0-gpui17', 'server', '0.1.0-gpui17'],
    ['desktop-gpui-v0.2.0-alpha.27', 'desktop', '0.2.0-alpha.27'],
    ['v0.1.0-gpui16', 'server', '0.1.0-gpui16'],
  ]);
  assert.deepEqual(warnings, [
    'skipping server-v0.2.1: no green release.yml or server-release.yml release job for the tag and its commit',
    'skipping desktop-v0.2.0-alpha.30: no green desktop-gpui-release.yml or desktop-release.yml run for the tag and its commit',
  ]);
  // Any other failure of a run listing is never a skip.
  const broken = async (path) => { if (path.includes('/workflows/desktop-release.yml/')) throw new Error(`GitHub API GET ${path} failed (500)`); return api(path); };
  await assert.rejects(vetReleases(releases, { repo: REPO, api: broken }), /failed \(500\)/);
});

test('a release never leaves the feed because its run has no jobs in the answer', async () => {
  const releases = [release('v0.1.0-gpui15', 2), release('v0.1.0-gpui14', 1)];
  const { api } = fakeApi(releases);
  const empty = async (path) => (/\/runs\/100\/jobs\?/.test(path) ? { total_count: 0, jobs: [] } : api(path));
  await assert.rejects(vetReleases(releases, { repo: REPO, api: empty, sleep: async () => {} }), /cannot list every job/);
  // Also while the run still goes on: a release it made proves that it has jobs.
  const running = fakeApi(releases, { 'v0.1.0-gpui15': { run: 'running' } }).api;
  const both = async (path) => (/\/runs\/100\/jobs\?/.test(path) ? { total_count: 0, jobs: [] } : running(path));
  await assert.rejects(vetReleases(releases, { repo: REPO, api: both, sleep: async () => {} }), /cannot list every job/);
});

test('a release job green in an earlier attempt keeps its release in the feed while the run is run again', async () => {
  const releases = [release('v0.1.0-gpui15', 1)];
  const { api } = fakeApi(releases, { 'v0.1.0-gpui15': { run: 'running' } });
  const rerun = async (path) => (/\/jobs\?filter=all/.test(path) ? { total_count: 2, jobs: [
    { id: 1, name: 'release', status: 'completed', conclusion: 'success' }, { id: 2, name: 'release', status: 'queued', conclusion: null }] } : api(path));
  assert.equal((await vetReleases(releases, { repo: REPO, api: rerun })).length, 1);
});

test('vetting stops at the newest 20 vetted releases', async () => {
  const releases = Array.from({ length: 30 }, (_, i) => release(`v0.1.${i}`, i));
  const { api, calls } = fakeApi(releases);
  const entries = await vetReleases(releases, { repo: REPO, api });
  assert.equal(entries.length, 20);
  assert.equal(entries[0].tag, 'v0.1.29');
  assert.ok(!calls.some((path) => path.endsWith('/refs/tags/v0.1.9')), 'the 21st release is never looked up');
});

test('fetchReleases reads every page of the repository\'s releases', async () => {
  const pages = [Array.from({ length: 100 }, (_, i) => release(`v0.0.${i}`, i)), [release('v0.1.0', 200)]];
  const calls = [];
  const api = async (path) => { calls.push(path); return structuredClone(pages[Number(/page=(\d+)$/.exec(path)[1]) - 1] ?? []); };
  assert.equal((await fetchReleases({ repo: REPO, api })).length, 101);
  assert.deepEqual(calls, ['/repos/dilla-chat/dilla/releases?per_page=100&page=1', '/repos/dilla-chat/dilla/releases?per_page=100&page=2']);
  await assert.rejects(fetchReleases({ repo: 'not a repo', api }), /owner\/name/);
  await assert.rejects(fetchReleases({ repo: 'a/b', api: async () => ({ message: 'Not Found' }) }), /not a list/);
});

test('the API reader retries a transient failure and never logs the token', async () => {
  const lines = [];
  let calls = 0;
  const fetchImpl = async (url, init) => {
    calls++;
    assert.equal(init.headers.Authorization, 'Bearer secret-token');
    assert.equal(init.redirect, 'error');
    if (calls < 3) return new Response('busy', { status: 502 });
    return new Response(JSON.stringify([]), { status: 200 });
  };
  const api = githubApi({ token: 'secret-token', fetchImpl, sleep: async () => {}, log: (line) => lines.push(line) });
  assert.deepEqual(await api('/repos/dilla-chat/dilla/releases?per_page=100&page=1'), []);
  assert.equal(calls, 3);
  assert.ok(lines.length === 2 && lines.every((line) => !line.includes('secret-token')));
  const notFound = githubApi({ token: 't', fetchImpl: async () => new Response('', { status: 404 }), sleep: async () => {}, log: () => {} });
  await assert.rejects(notFound('/repos/a/b/commits/refs/tags/v1.0.0'), /failed \(404\)/);
  assert.throws(() => githubApi({}), /GH_TOKEN is required/);
});

test('fetch needs no key and build needs no network: the key and the API never meet', async () => {
  const releases = [release('v0.1.0-gpui14', 1), release('desktop-gpui-v0.2.0-alpha.14', 2), release('v0.1.0-hand', 3, { author: { login: 'x', type: 'User' } })];
  const dir = await tempDir();
  const list = join(dir, 'list', 'releases-list.json');
  const warnings = [];
  const fetched = await fetchCommand(list, { env: { GITHUB_REPOSITORY: REPO }, api: fakeApi(releases).api, warn: (line) => warnings.push(line) });
  assert.deepEqual(fetched, { count: 2, newest: 'desktop-gpui-v0.2.0-alpha.14' });
  assert.deepEqual(warnings, ['skipping v0.1.0-hand: not made by github-actions[bot]']);
  assert.deepEqual(JSON.parse(await readFile(list, 'utf8')).map((e) => e.tag), ['desktop-gpui-v0.2.0-alpha.14', 'v0.1.0-gpui14']);
  await assert.rejects(fetchCommand(list, { env: { GITHUB_REPOSITORY: REPO }, api: fakeApi(releases).api, warn: () => {} }), /EEXIST/);
  await assert.rejects(fetchCommand(join(dir, 'none.json'), { env: { GITHUB_REPOSITORY: REPO }, api: fakeApi([releases[2]]).api, warn: () => {} }), /no vetted release/);
  await assert.rejects(fetchCommand(join(dir, 'x.json'), { env: { GITHUB_REPOSITORY: REPO } }), /GH_TOKEN is required/);

  const { privateKey, trust } = testKey();
  const der = privateKey.export({ type: 'pkcs8', format: 'der' }).toString('base64');
  const out = join(dir, 'out');
  // Only the key in the environment: no token, no repository, no network.
  const result = await buildCommand(list, out, { env: { DESKTOP_METADATA_KEY_A: der }, trust, now: NOW });
  assert.deepEqual(result, { file: join(out, 'releases.json'), count: 2, newest: 'desktop-gpui-v0.2.0-alpha.14' });
  const doc = verify(await readFile(join(out, 'releases.json')), await readFile(join(out, 'releases.json.sig')), trust, { now: NOW });
  assert.deepEqual(doc.releases.map((e) => e.tag), ['desktop-gpui-v0.2.0-alpha.14', 'v0.1.0-gpui14']);
  await assert.rejects(buildCommand(list, out, { env: { DESKTOP_METADATA_KEY_A: der }, trust, now: NOW }), /EEXIST/);
  await assert.rejects(buildCommand(list, join(out, 'x'), { env: {}, trust, now: NOW }), /DESKTOP_METADATA_KEY_A is not set/);
  const bad = 'A'.repeat(64);
  await assert.rejects(buildCommand(list, join(out, 'y'), { env: { DESKTOP_METADATA_KEY_A: bad }, trust, now: NOW }), (error) => !error.message.includes(bad));
  // A tampered list is refused before anything is written.
  const tampered = join(dir, 'tampered.json');
  await writeFile(tampered, JSON.stringify([{ tag: 'v9.9.9', kind: 'desktop', version: '9.9.9', title: 't', publishedAt: '2026-12-01T00:00:00Z', body: '' }]));
  await assert.rejects(buildCommand(tampered, join(out, 'z'), { env: { DESKTOP_METADATA_KEY_A: der }, trust, now: NOW }), /not a server or desktop release/);
});

test('the source of truth is the newest 20 vetted tags and the newest vetted desktop version', async () => {
  const releases = [release('v0.1.0-gpui15', 5), release('desktop-gpui-v0.2.0-alpha.15', 4, { author: { login: 'x', type: 'User' } }), release('desktop-gpui-v0.2.0-alpha.14', 3), release('v0.1.0-gpui14', 2)];
  assert.deepEqual(await sourceOfTruth({ repo: REPO, api: fakeApi(releases).api }), {
    releaseTags: ['v0.1.0-gpui15', 'desktop-gpui-v0.2.0-alpha.14', 'v0.1.0-gpui14'], desktopVersion: '0.2.0-alpha.14', desktopTag: 'desktop-gpui-v0.2.0-alpha.14',
    publishedAt: { 'v0.1.0-gpui15': '2026-12-01T00:05:00Z', 'desktop-gpui-v0.2.0-alpha.14': '2026-12-01T00:03:00Z', 'v0.1.0-gpui14': '2026-12-01T00:02:00Z' },
  });
  assert.deepEqual(await sourceOfTruth({ repo: REPO, api: fakeApi([release('v0.1.0', 1)]).api }), { releaseTags: ['v0.1.0'], desktopVersion: null, desktopTag: null, publishedAt: { 'v0.1.0': '2026-12-01T00:01:00Z' } });
});

// The Go verifier's fixture (internal/releasefeed/testdata) is what this signer writes today, byte for byte. A signer
// change that alters the canonical form fails here, not in production, where every dillad would refuse the feed and no
// release would post. Rebuild the fixture with `node internal/releasefeed/testdata/gen.mjs` when the change is meant.
test('the Go fixture is byte for byte what the signer writes today', async () => {
  const dir = new URL('../internal/releasefeed/testdata/', import.meta.url);
  const privateKey = createPrivateKey(await readFile(new URL('throwaway-test-key.pem', dir)));
  const trust = { keys: [createPublicKey(await readFile(new URL('throwaway-test-key.pub.pem', dir)))] };
  const { json, sig } = build(fixtureEntries(), { privateKey, trust, now: FIXTURE_NOW });
  assert.ok(json.equals(await readFile(new URL('releases.json', dir))), 'releases.json differs from the signer\'s output: rerun gen.mjs');
  assert.ok(sig.equals(await readFile(new URL('releases.json.sig', dir))), 'releases.json.sig differs from the signer\'s output: rerun gen.mjs');
});

