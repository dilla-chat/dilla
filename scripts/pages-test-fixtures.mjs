// Test fixtures shared by desktop-gpui-pages.test.mjs and pages-branch.test.mjs: a fake live Pages site and signed
// beta.5, GPUI (format 1 and 2) and releases feeds. Every key is a throwaway generated here. Not a test file itself.
import assert from 'node:assert/strict';
import { generateKeyPairSync, sign } from 'node:crypto';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { assetNames, build as buildFeed, parseTrust } from './desktop-gpui-feed.mjs';
import { BETA_FILES, SITE } from './desktop-gpui-pages.mjs';
import { build as buildReleases, entriesFrom } from './releases-feed.mjs';

export const NOW = Date.parse('2026-11-16T00:00:00.000Z');
const ZIP = 'https://github.com/dilla-chat/dilla/releases/download/desktop-v0.1.0-beta.5/dilla-0.1.0-beta.5-mac-arm64.zip';

const temps = [];
/** A new temporary directory, removed by `cleanTemps`. */
export async function tempDir() {
  const dir = await mkdtemp(join(tmpdir(), 'pages-fixture-'));
  temps.push(dir);
  return dir;
}
export async function cleanTemps() {
  for (const dir of temps.splice(0)) await rm(dir, { recursive: true, force: true });
}

export const metadata = generateKeyPairSync('ed25519');
const sparkle = generateKeyPairSync('ed25519');
export const sparkleKey = Buffer.from(sparkle.publicKey.export({ format: 'jwk' }).x, 'base64url').toString('base64');
export const trust = parseTrust(JSON.stringify({ metadataKeys: [metadata.publicKey.export({ type: 'spki', format: 'pem' })], channel: 'alpha' }));

/** beta.5-shaped live files: a pretty-printed signed feed and a Sparkle-signed appcast. */
export function betaFiles({ publishedAt = '2026-11-12T03:10:00.359Z', expiresAt = '2027-02-10T03:10:00.359Z', channel = 'beta', key = metadata.privateKey, appcastUrl = ZIP } = {}) {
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
export function fakeSite(files) {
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

/** A signed GPUI feed: format 1 (gpui-alpha/), or format 2 (desktop/) with `tag`. */
export async function gpuiFeed({ version = '0.2.0-alpha.1', now = NOW, key = metadata.privateKey, pins = trust, format = 1, tag } = {}) {
  const assets = await tempDir();
  for (const name of assetNames(version)) await writeFile(join(assets, name), `asset ${name}\n`);
  const options = { privateKey: key, trust: pins, now: new Date(now), format, ...(format === 2 ? { tag: tag ?? `desktop-gpui-v${version}` } : {}) };
  return buildFeed(assets, version, 'alpha', options);
}

/** A signed releases feed listing `tag`, signed at `now`. */
export function releasesFeed({ tag = 'v0.1.0-gpui14', now = NOW } = {}) {
  const release = { tag_name: tag, name: tag, body: `notes of ${tag}\n`, draft: false, published_at: '2026-11-15T00:00:00Z' };
  return buildReleases(entriesFrom([release]), { privateKey: metadata.privateKey, trust, now: new Date(now) });
}
