#!/usr/bin/env node
// Rebuilds the releasefeed cross-test fixture (releases channel plan, Task 14): releases.json and releases.json.sig,
// signed by scripts/releases-feed.mjs's own `build` under the THROWAWAY test key in this folder (a copy of
// internal/desktopdownload/testdata/gpui-feed's), never a release key. Ed25519 is deterministic and `now` is fixed, so
// a rerun writes the same bytes:
//
//   node internal/releasefeed/testdata/gen.mjs
//
// The entries exercise what the Go verifier must accept exactly as the signer writes it: both kinds in both tag
// formats (release split: server-v and desktop-v from 0.2.0 on, v and desktop-gpui-v before), a prerelease version, a title equal to its tag, an empty body, a body cut at 64 KiB (cutBody), JSON escapes JSON.stringify writes
// (quote, backslash, \n, \t, \u0001), characters it does not escape (<, >, &, U+2028, non-BMP), and two entries
// published in the same second, ordered by tag.
import { createPrivateKey, createPublicKey } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { build, cutBody } from '../../../scripts/releases-feed.mjs';

const here = dirname(fileURLToPath(import.meta.url));
export const NOW = new Date('2026-12-06T12:00:00.000Z');

export function entries() {
  return [
    {
      tag: 'desktop-v0.2.0-alpha.29',
      kind: 'desktop',
      version: '0.2.0-alpha.29',
      title: 'Desktop 0.2.0-alpha.29',
      publishedAt: '2026-12-06T11:30:00Z',
      body: 'The first desktop-v tag.\n',
    },
    {
      tag: 'server-v0.2.0',
      kind: 'server',
      version: '0.2.0',
      title: 'server-v0.2.0',
      publishedAt: '2026-12-06T11:00:00Z',
      body: 'The first server-v tag.\n',
    },
    {
      tag: 'desktop-gpui-v0.2.0-alpha.14',
      kind: 'desktop',
      version: '0.2.0-alpha.14',
      title: 'Desktop 0.2.0-alpha.14 — "quotes" & <tags>',
      publishedAt: '2026-12-06T10:00:00Z',
      body: '## What’s new\n\n- a \\ backslash, a\ttab, a \u0001 control\n- <b>not html</b> & more line separator\n- \u{1F680} launch\n',
    },
    {
      tag: 'v0.1.0-gpui15',
      kind: 'server',
      version: '0.1.0-gpui15',
      title: 'v0.1.0-gpui15',
      publishedAt: '2026-12-05T21:49:41Z',
      body: cutBody('åäö €'.repeat(20000)),
    },
    {
      tag: 'v0.1.0-gpui14',
      kind: 'server',
      version: '0.1.0-gpui14',
      title: 'v0.1.0-gpui14',
      publishedAt: '2026-12-04T08:00:00Z',
      body: '',
    },
    {
      tag: 'desktop-gpui-v0.2.0-alpha.13',
      kind: 'desktop',
      version: '0.2.0-alpha.13',
      title: 'Desktop 0.2.0-alpha.13',
      publishedAt: '2026-12-04T08:00:00Z',
      body: 'Fixes.',
    },
  ];
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const privateKey = createPrivateKey(await readFile(join(here, 'throwaway-test-key.pem')));
  const trust = { keys: [createPublicKey(await readFile(join(here, 'throwaway-test-key.pub.pem')))] };
  const { json, sig } = build(entries(), { privateKey, trust, now: NOW });
  await writeFile(join(here, 'releases.json'), json);
  await writeFile(join(here, 'releases.json.sig'), sig);
  console.log(`wrote releases.json (${json.length} bytes) and releases.json.sig`);
}
