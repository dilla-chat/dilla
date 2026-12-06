// Tests for scripts/releases-feed.mjs (releases channel plan, Task 13). Every key is a throwaway generated here; the
// GitHub API is a fake `gh`.
import assert from 'node:assert/strict';
import { generateKeyPairSync, sign } from 'node:crypto';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';

import { assetNames, build as buildDesktopFeed, parseTrust, verify as verifyDesktopFeed } from './desktop-gpui-feed.mjs';
import {
  CHANNEL, FEED_FILES, FEED_URL, MAX_BODY_BYTES, MAX_RELEASES, VALIDITY_MS, build, buildCommand, cutBody, entriesFrom,
  fetchReleases, kindOf, verify,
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
function release(tag, minute, { draft = false, name = `Dilla ${tag}`, body = `notes of ${tag}\n` } = {}) {
  const at = new Date(Date.UTC(2026, 11, 1, 0, minute)).toISOString().replace('.000Z', 'Z');
  return { tag_name: tag, name, body, draft, prerelease: true, published_at: draft ? null : at, created_at: at };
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

test('kinds: v* is a server release, desktop-gpui-v* a desktop release, anything else is no release', () => {
  assert.deepEqual(kindOf('v0.1.0-gpui14'), { kind: 'server', version: '0.1.0-gpui14' });
  assert.deepEqual(kindOf('v1.2.3'), { kind: 'server', version: '1.2.3' });
  assert.deepEqual(kindOf('desktop-gpui-v0.2.0-alpha.13'), { kind: 'desktop', version: '0.2.0-alpha.13' });
  for (const tag of ['desktop-v0.1.0-beta.5', 'v1.2', 'vnext', 'v01.2.3', 'release-1', 'v1.2.3 ', 'desktop-gpui-v1', 'xv1.2.3', 'v1.2.3-', 'v1.2.3-a..b', '']) {
    assert.equal(kindOf(tag), null, tag);
  }
});

test('builds the newest 20 releases, newest first, by kind', async () => {
  const { privateKey, trust } = testKey();
  const releases = [];
  for (let i = 0; i < 15; i++) releases.push(release(`v0.1.0-gpui${i}`, 2 * i));
  for (let i = 0; i < 15; i++) releases.push(release(`desktop-gpui-v0.2.0-alpha.${i}`, 2 * i + 1));
  const shuffled = [...releases.filter((_, i) => i % 2), ...releases.filter((_, i) => i % 2 === 0)];
  const { json, sig } = build(shuffled, { privateKey, trust, now: NOW });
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
  releases.push({ ...release('v0.2.0', 9), body: null });
  const doc = verify(...Object.values(build(releases, { privateKey, trust, now: NOW })), trust, { now: NOW });
  const byTag = Object.fromEntries(doc.releases.map((r) => [r.tag, r.body]));
  bodies.forEach((body, i) => assert.equal(byTag[`v0.1.${i}`], body));
  assert.equal(byTag['v0.2.0'], '');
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
  const doc = verify(...Object.values(build([release('v0.1.0', 1, { body: long })], { privateKey, trust, now: NOW })), trust, { now: NOW });
  assert.equal(doc.releases[0].body, cut);
});

test('verify refuses an unsigned, tampered, expired or non-releases document', () => {
  const { privateKey, trust } = testKey();
  const { json, sig } = build([release('v0.1.0-gpui14', 1)], { privateKey, trust, now: NOW });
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
  refuses((d) => { d.releases[0].kind = 'desktop'; }, /tag .* is not a desktop release/);
  refuses((d) => { d.releases[0].version = '0.1.0-gpui15'; }, /version/);
  refuses((d) => { d.releases[0].body = 'x'.repeat(MAX_BODY_BYTES + 1); }, /body .* over 64 KiB/);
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

  const releases = build([release('v0.1.0-gpui14', 1)], { privateKey, trust, now: NOW });
  assert.throws(() => verifyDesktopFeed(releases.json, releases.sig, trust, { now: NOW }), /fields|not alpha/);
  assert.throws(() => verifyDesktopFeed(releases.json, releases.sig, trust, { channel: 'releases', now: NOW }), /fields/);
});

test('build refuses a signer the trust file does not pin', () => {
  const { trust } = testKey();
  assert.throws(() => build([release('v0.1.0', 1)], { privateKey: generateKeyPairSync('ed25519').privateKey, trust, now: NOW }), /not a pinned metadata key/);
  assert.throws(() => build([release('v0.1.0', 1)], { privateKey: 'key', trust, now: NOW }), /not an Ed25519 private key/);
  const { privateKey, trust: own } = testKey();
  assert.throws(() => build([], { privateKey, trust: own, now: NOW }), /no release/);
});

test('fetchReleases reads every page of the repository\'s releases through gh api', async () => {
  const calls = [];
  const pages = [Array.from({ length: 100 }, (_, i) => release(`v0.0.${i}`, i)), [release('v0.1.0', 200)]];
  const gh = async (args) => { calls.push(args); const page = Number(/[?&]page=(\d+)/.exec(args.at(-1))[1]); return JSON.stringify(pages[page - 1] ?? []); };
  const releases = await fetchReleases({ repo: 'dilla-chat/dilla', gh });
  assert.equal(releases.length, 101);
  assert.deepEqual(calls, [
    ['api', '-H', 'Accept: application/vnd.github+json', 'repos/dilla-chat/dilla/releases?per_page=100&page=1'],
    ['api', '-H', 'Accept: application/vnd.github+json', 'repos/dilla-chat/dilla/releases?per_page=100&page=2'],
  ]);
  await assert.rejects(fetchReleases({ repo: 'not a repo', gh }), /owner\/name/);
  await assert.rejects(fetchReleases({ repo: 'a/b', gh: async () => '{"message":"Not Found"}' }), /not a list/);
});

test('buildCommand signs with DESKTOP_METADATA_KEY_A and never prints it', async () => {
  const { privateKey, trust } = testKey();
  const der = privateKey.export({ type: 'pkcs8', format: 'der' }).toString('base64');
  const out = join(await tempDir(), 'out');
  const gh = async () => JSON.stringify([release('v0.1.0-gpui14', 1), release('desktop-gpui-v0.2.0-alpha.14', 2)]);
  const result = await buildCommand(out, { env: { DESKTOP_METADATA_KEY_A: der, GITHUB_REPOSITORY: 'dilla-chat/dilla' }, trust, now: NOW, gh });
  assert.deepEqual(result, { file: join(out, 'releases.json'), count: 2, newest: 'desktop-gpui-v0.2.0-alpha.14' });
  const doc = verify(await readFile(join(out, 'releases.json')), await readFile(join(out, 'releases.json.sig')), trust, { now: NOW });
  assert.equal(doc.releases.length, 2);
  await assert.rejects(buildCommand(out, { env: { DESKTOP_METADATA_KEY_A: der, GITHUB_REPOSITORY: 'dilla-chat/dilla' }, trust, now: NOW, gh }), /EEXIST/);
  await assert.rejects(buildCommand(join(out, 'x'), { env: { GITHUB_REPOSITORY: 'dilla-chat/dilla' }, trust, now: NOW, gh }), /DESKTOP_METADATA_KEY_A is not set/);
  const bad = 'A'.repeat(64);
  await assert.rejects(buildCommand(join(out, 'y'), { env: { DESKTOP_METADATA_KEY_A: bad, GITHUB_REPOSITORY: 'dilla-chat/dilla' }, trust, now: NOW, gh }), (error) => !error.message.includes(bad));
});
