#!/usr/bin/env node
// The "which files changed" section of a server release's notes, generated from the previous and the current
// SHA256SUMS so nobody states it by hand (v0.1.0-gpui7 got it wrong), plus a lint that notes written by hand for a
// later tag never state it.
//
// Usage: server-release-notes.mjs check
//        server-release-notes.mjs previous --tag T            (gh release list JSON on stdin; prints the tag or "none")
//        server-release-notes.mjs section --tag T --previous P|none --previous-sums F --sums F [--notes F] --out F
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
/** Where hand-written server notes live: the old folder (tags below 0.2.0) and, from server-v0.2.0 on, docs/releases/server. */
export const RELEASES = ['docs/deploy/releases', 'docs/releases/server'];

/** `<64 hex>  <name>` lines to name -> hash. Any other line is an error. */
export function parseSums(text) {
  const sums = new Map();
  for (const line of text.split('\n')) {
    if (line === '') continue;
    const m = /^([0-9a-f]{64}) {2}(\S+)$/.exec(line);
    if (!m) throw new Error(`not a SHA256SUMS line: ${JSON.stringify(line.slice(0, 80))}`);
    sums.set(m[2], m[1]);
  }
  return sums;
}

/** The `.prev` file the installer leaves beside each binary it replaces; the installers have none. */
export const ROLLBACK = {
  'dillad-linux-amd64': 'dillad.prev',
  'dillad-linux-arm64': 'dillad.prev',
  'dillabot-linux-amd64': 'dillabot.prev',
  'dillabot-linux-arm64': 'dillabot.prev',
  'dilla-bot-core-linux-amd64': 'dilla-bot-core.prev',
  'dilla-bot-core-linux-arm64': 'dilla-bot-core.prev',
  'dilla_core_wasi.wasm': 'dilla_core_wasi.wasm.prev',
};

/** Rows follow `current`'s order, then the assets only the previous release had. */
export function compareSums(previous, current) {
  const rows = [];
  for (const [asset, hash] of current) {
    if (!previous.has(asset)) rows.push({ asset, status: 'new' });
    else rows.push({ asset, status: previous.get(asset) === hash ? 'byte-identical' : 'changed' });
  }
  for (const asset of previous.keys()) if (!current.has(asset)) rows.push({ asset, status: 'removed' });
  return rows;
}

function meaning({ asset, status }) {
  if (status === 'removed') return 'not in this release';
  if (status === 'new') return 'nothing to roll back to';
  const prev = ROLLBACK[asset];
  if (!prev) return 'no rollback file';
  return status === 'changed' ? `\`${prev}\` is a real rollback` : `\`${prev}\` is a no-op`;
}

export function byteIdentitySection(previousTag, rows) {
  const heading = previousTag === null ? '## Files in this first release' : `## Files changed since ${previousTag}`;
  const body = previousTag === null ? rows.map(({ asset }) => ({ asset, status: 'new' })) : rows;
  return [
    heading,
    '',
    '| File | Status | Rollback |',
    '|---|---|---|',
    ...body.map((r) => `| \`${r.asset}\` | ${r.status} | ${meaning(r)} |`),
    '',
  ].join('\n');
}

/**
 * The newest published server release (v<digit>... below 0.2.0, server-v<digit>... from 0.2.0 on: release split) by
 * publishedAt, never a draft and never `tag` itself.
 */
export function previousServerRelease(releases, tag) {
  const cands = releases.filter((r) => !r.isDraft && /^(v|server-v)\d/.test(r.tagName) && r.tagName !== tag);
  cands.sort((a, b) => Date.parse(b.publishedAt) - Date.parse(a.publishedAt));
  return cands.length ? cands[0].tagName : null;
}

export function notesBody(repoNotes, section) {
  // The release is titled with its tag, so the notes file's own level-1 title line would show the title twice.
  const notes = (repoNotes ?? '').replace(/^# [^\n]*(\n|$)\n*/, '');
  return `${notes}${notes ? '\n\n' : ''}${section}`;
}

/** The notes files at d143083a3 (v0.1.0-gpui7 and older): history, never linted. */
export const HISTORIC_NOTES = [
  'desktop-v0.1.0-beta.5.md',
  'v0.1.0-bot1.3.md',
  'v0.1.0-bot1.md',
  'v0.1.0-bot2.1.md',
  'v0.1.0-bot2.2.md',
  'v0.1.0-bot2.3.md',
  'v0.1.0-bot2.4.md',
  'v0.1.0-bot2.md',
  'v0.1.0-gpui4.md',
  'v0.1.0-gpui5.md',
  'v0.1.0-gpui6.md',
  'v0.1.0-gpui7.md',
  'v0.1.0-mobile1.md',
  'v0.1.0-mobile2.md',
  'v0.1.0-mobile3.md',
  'v0.1.0-noise-beta.1.md',
  'v0.1.0-noise-beta.2.md',
  'v0.1.0-noise-beta.3.md',
  'v0.1.0-noise-beta.4.md',
  'v0.1.0-noise-beta.5.md',
  'v0.1.0-realtime1.md',
  'v0.1.0-signal1.1.md',
  'v0.1.0-signal1.2.md',
  'v0.1.0-signal1.3.md',
  'v0.1.0-signal1.4.1.md',
  'v0.1.0-signal1.4.md',
  'v0.1.0-signal1.5.md',
  'v0.1.0-signal1.md',
  'v0.1.0-signal2.1.md',
  'v0.1.0-signal2.md',
  'v0.1.0-signal3.md',
  'v0.1.0-web3.10.1.md',
  'v0.1.0-web3.10.md',
  'v0.1.0-web3.11.md',
  'v0.1.0-web3.12.1.md',
  'v0.1.0-web3.12.2.md',
  'v0.1.0-web3.12.3.md',
  'v0.1.0-web3.12.4.md',
  'v0.1.0-web3.12.md',
  'v0.1.0-web3.7.1.md',
  'v0.1.0-web3.7.2.md',
  'v0.1.0-web3.7.md',
  'v0.1.0-web3.8.md',
  'v0.1.0-web3.9.1.md',
  'v0.1.0-web3.9.2.md',
  'v0.1.0-web3.9.md',
];

/** Each hand-written notes file after gpui7 that talks about byte identity, with its first line number. */
export function byteIdentityProblems(root) {
  const problems = [];
  for (const rel of RELEASES) {
    if (!existsSync(join(root, rel))) continue;
    for (const name of readdirSync(join(root, rel)).filter((n) => n.endsWith('.md')).sort()) {
      if (rel === RELEASES[0] && HISTORIC_NOTES.includes(name)) continue;
      const lines = readFileSync(join(root, rel, name), 'utf8').split('\n');
      const at = lines.findIndex((l) => /byte[- ]identical/i.test(l));
      if (at >= 0) problems.push(`${rel}/${name}:${at + 1}: notes state byte identity by hand; the release workflow generates it from SHA256SUMS`);
    }
  }
  return problems;
}

function flags(argv) {
  const out = {};
  for (let i = 0; i < argv.length; i += 2) {
    if (!argv[i].startsWith('--') || argv[i + 1] === undefined) throw new Error(`bad argument: ${argv[i]}`);
    out[argv[i].slice(2)] = argv[i + 1];
  }
  return out;
}

function main(argv) {
  const [cmd, ...rest] = argv;
  if (cmd === 'check') {
    const problems = byteIdentityProblems(ROOT);
    if (problems.length) { console.error(problems.join('\n')); process.exit(1); }
    return;
  }
  const f = flags(rest);
  if (cmd === 'previous') {
    if (!f.tag) throw new Error('previous needs --tag');
    const limit = Number(f.limit);
    if (!Number.isInteger(limit) || limit < 1) throw new Error('previous needs --limit, the --limit the release list was fetched with');
    const releases = JSON.parse(readFileSync(0, 'utf8'));
    const prev = previousServerRelease(releases, f.tag);
    // A full list that holds no server release may have cut the previous one off: "none" would be a false first release.
    if (prev === null && releases.length >= limit) throw new Error(`the release list reached its limit of ${limit} without a server release; raise the limit`);
    process.stdout.write(`${prev ?? 'none'}\n`);
    return;
  }
  if (cmd === 'section') {
    for (const k of ['tag', 'previous', 'sums', 'out']) if (!f[k]) throw new Error(`section needs --${k}`);
    const prevTag = f.previous === 'none' ? null : f.previous;
    if (prevTag !== null && !f['previous-sums']) throw new Error('section needs --previous-sums');
    const current = parseSums(readFileSync(f.sums, 'utf8'));
    // A previous release whose SHA256SUMS cannot be read fails here: never a release without the section.
    const rows = prevTag === null
      ? [...current.keys()].map((asset) => ({ asset, status: 'new' }))
      : compareSums(parseSums(readFileSync(f['previous-sums'], 'utf8')), current);
    const repoNotes = f.notes ? readFileSync(f.notes, 'utf8').replace(/\n+$/, '') : '';
    writeFileSync(f.out, notesBody(repoNotes, byteIdentitySection(prevTag, rows)));
    return;
  }
  throw new Error('usage: server-release-notes.mjs check | previous --tag T | section --tag T --previous P|none --previous-sums F --sums F [--notes F] --out F');
}

// Run directly, on every OS (see desktop-gpui-release-notes.mjs).
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  try { main(process.argv.slice(2)); } catch (e) { console.error(`server-release-notes: ${e.message}`); process.exit(1); }
}
