import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { byteIdentityProblems, byteIdentitySection, compareSums, notesBody, parseSums, previousServerRelease, ROLLBACK } from './server-release-notes.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const DATA = join(ROOT, 'scripts', 'testdata', 'server-release-notes');
const SCRIPT = join(ROOT, 'scripts', 'server-release-notes.mjs');
const prevSums = () => parseSums(readFileSync(join(DATA, 'previous.SHA256SUMS'), 'utf8'));
const curSums = () => parseSums(readFileSync(join(DATA, 'current.SHA256SUMS'), 'utf8'));
const rowOf = (asset) => compareSums(prevSums(), curSums()).find((r) => r.asset === asset);
const H = 'a'.repeat(64);

test('parses SHA256SUMS lines and refuses a malformed one', () => {
  assert.deepEqual([...parseSums(`${H}  dillad-linux-amd64\n`)], [['dillad-linux-amd64', H]]);
  assert.throws(() => parseSums(`${H} dillad-linux-amd64\n`), /not a SHA256SUMS line/);
  assert.throws(() => parseSums('abc  dillad\n'), /not a SHA256SUMS line/);
  assert.throws(() => parseSums(`${H}  a\nrubbish\n`), /not a SHA256SUMS line/);
});

test('an identical hash is byte-identical and its .prev is a no-op', () => {
  assert.equal(rowOf('dilla_core_wasi.wasm').status, 'byte-identical');
  const section = byteIdentitySection('v0.1.0-gpui7', compareSums(prevSums(), curSums()));
  assert.match(section, /\| `dilla_core_wasi\.wasm` \| byte-identical \| `dilla_core_wasi\.wasm\.prev` is a no-op \|/);
});

test('a changed hash is changed and its .prev is a real rollback', () => {
  assert.equal(rowOf('dillad-linux-amd64').status, 'changed');
  const section = byteIdentitySection('v0.1.0-gpui7', compareSums(prevSums(), curSums()));
  assert.match(section, /\| `dillad-linux-amd64` \| changed \| `dillad\.prev` is a real rollback \|/);
  assert.match(section, /^## Files changed since v0\.1\.0-gpui7\n/);
});

test('an asset only in this release is new; one only in the previous is removed', () => {
  assert.equal(rowOf('dilla-extra-helper').status, 'new');
  assert.equal(rowOf('legacy-helper').status, 'removed');
  const rows = compareSums(prevSums(), curSums());
  assert.equal(rows.at(-1).asset, 'legacy-helper', 'removed rows come last');
  assert.deepEqual(rows.slice(0, 3).map((r) => r.asset), ['dillad-linux-amd64', 'dillad-linux-arm64', 'dillabot-linux-amd64'], "current's order");
  const section = byteIdentitySection('v0.1.0-gpui7', rows);
  assert.match(section, /\| `dilla-extra-helper` \| new \| nothing to roll back to \|/);
});

test('installers have no rollback file', () => {
  assert.equal(ROLLBACK['install.sh'], undefined);
  assert.equal(rowOf('install.sh').status, 'byte-identical');
  assert.equal(rowOf('install-bot.sh').status, 'changed');
  const section = byteIdentitySection('v0.1.0-gpui7', compareSums(prevSums(), curSums()));
  assert.match(section, /\| `install\.sh` \| byte-identical \| no rollback file \|/);
  assert.match(section, /\| `install-bot\.sh` \| changed \| no rollback file \|/);
});

test('the previous release is the newest published server release of any series', () => {
  const releases = [
    { tagName: 'v0.1.0-gpui8', isDraft: true, publishedAt: '2026-12-09T00:00:00Z' },
    { tagName: 'desktop-gpui-v0.2.0-alpha.7', isDraft: false, publishedAt: '2026-12-08T00:00:00Z' },
    { tagName: 'v0.1.0-gpui9', isDraft: false, publishedAt: '2026-12-10T00:00:00Z' },
    { tagName: 'v0.1.0-gpui7', isDraft: false, publishedAt: '2026-12-01T00:00:00Z' },
    { tagName: 'v0.1.0-bot2.3', isDraft: false, publishedAt: '2026-11-20T00:00:00Z' },
    { tagName: 'desktop-v0.1.0-beta.5', isDraft: false, publishedAt: '2026-12-07T00:00:00Z' },
  ];
  assert.equal(previousServerRelease(releases, 'v0.1.0-gpui9'), 'v0.1.0-gpui7');
  assert.equal(previousServerRelease([releases[0], releases[1]], 'v0.1.0-gpui9'), null);
});

// The release split: server releases are tagged server-v from 0.2.0 on, and the series goes on across the change.
test('the previous release spans both server tag formats', () => {
  const releases = [
    { tagName: 'v0.1.0-gpui16', isDraft: false, publishedAt: '2026-12-07T00:00:00Z' },
    { tagName: 'v0.1.0-gpui17', isDraft: false, publishedAt: '2026-12-10T00:00:00Z' },
    { tagName: 'desktop-v0.2.0-alpha.29', isDraft: false, publishedAt: '2026-12-11T00:00:00Z' },
    { tagName: 'server-v0.2.0', isDraft: false, publishedAt: '2026-12-12T00:00:00Z' },
    { tagName: 'v0.0.0-dryrun.1', isDraft: true, publishedAt: null },
    { tagName: 'server-v0.2.1', isDraft: false, publishedAt: '2026-12-14T00:00:00Z' },
  ];
  assert.equal(previousServerRelease(releases.slice(0, 4), 'server-v0.2.0'), 'v0.1.0-gpui17');
  assert.equal(previousServerRelease(releases, 'server-v0.2.1'), 'server-v0.2.0');
  assert.equal(previousServerRelease(releases, 'server-v0.2.2'), 'server-v0.2.1');
  assert.equal(previousServerRelease([{ tagName: 'serverv0.2.0', isDraft: false, publishedAt: '2026-12-12T00:00:00Z' }], 'server-v0.2.1'), null);
});

test('with no previous release every asset is new', () => {
  const section = byteIdentitySection(null, [{ asset: 'dillad-linux-amd64', status: 'changed' }, { asset: 'install.sh', status: 'changed' }]);
  assert.match(section, /^## Files in this first release\n/);
  assert.match(section, /\| `dillad-linux-amd64` \| new \| nothing to roll back to \|/);
  assert.match(section, /\| `install\.sh` \| new \| nothing to roll back to \|/);
  assert.doesNotMatch(section, /changed \|/);
});

test('the section follows the repository notes', () => {
  const section = byteIdentitySection(null, [{ asset: 'install.sh', status: 'new' }]);
  assert.equal(notesBody('Notes.', section), `Notes.\n\n${section}`);
  assert.equal(notesBody('', section), section);
  assert.equal(notesBody(undefined, section), section);
});

test('the notes file\'s own level-1 title is dropped: the release title already says it', () => {
  const section = byteIdentitySection(null, [{ asset: 'install.sh', status: 'new' }]);
  assert.equal(notesBody('# dilla server-v9.9.9\n\nNotes.\n\n# Kept', section), `Notes.\n\n# Kept\n\n${section}`);
  assert.equal(notesBody('Notes.', section), `Notes.\n\n${section}`);
  assert.equal(notesBody('# dilla server-v9.9.9', section), section);
});

function root(files) {
  const dir = mkdtempSync(join(tmpdir(), 'srn-'));
  mkdirSync(join(dir, 'docs', 'deploy', 'releases'), { recursive: true });
  for (const [name, text] of Object.entries(files)) writeFileSync(join(dir, 'docs', 'deploy', 'releases', name), text);
  return dir;
}

test('a notes file after gpui7 that says byte-identical fails', () => {
  const problems = byteIdentityProblems(root({ 'v0.1.0-gpui8.md': 'Fixes.\n\nThe core is Byte Identical to the last.\n', 'v0.1.0-gpui9.md': 'The wasm is byte-identical.\n' }));
  assert.equal(problems.length, 2);
  assert.match(problems[0], /v0\.1\.0-gpui8\.md:3:/);
  assert.match(problems[1], /v0\.1\.0-gpui9\.md:1:/);
});

test('a server notes file under docs/releases/server that says byte-identical fails', () => {
  const dir = mkdtempSync(join(tmpdir(), 'srn-'));
  mkdirSync(join(dir, 'docs', 'releases', 'server'), { recursive: true });
  writeFileSync(join(dir, 'docs', 'releases', 'server', '0.2.0.md'), 'Wire: 7\n\nThe core is byte-identical.\n');
  const problems = byteIdentityProblems(dir);
  assert.equal(problems.length, 1);
  assert.match(problems[0], /docs\/releases\/server\/0\.2\.0\.md:3:/);
});

test('gpui7 and older notes are history', () => {
  assert.deepEqual(byteIdentityProblems(root({ 'v0.1.0-gpui7.md': 'The core is byte-identical.\n', 'v0.1.0-gpui8.md': 'Fixes.\n' })), []);
});

test('the real tree passes', () => {
  assert.deepEqual(byteIdentityProblems(ROOT), []);
});

function section(args) {
  return spawnSync(process.execPath, [SCRIPT, 'section', ...args], { encoding: 'utf8' });
}

test('a previous release without SHA256SUMS fails closed', () => {
  const out = join(mkdtempSync(join(tmpdir(), 'srn-')), 'notes.md');
  const base = ['--tag', 'v0.1.0-gpui8', '--previous', 'v0.1.0-gpui7', '--sums', join(DATA, 'current.SHA256SUMS'), '--out', out];
  const missing = section([...base, '--previous-sums', join(DATA, 'absent.SHA256SUMS')]);
  assert.notEqual(missing.status, 0);
  assert.throws(() => readFileSync(out), /ENOENT/, 'no notes are written');
  assert.notEqual(section(base).status, 0, 'a previous tag without --previous-sums');
  const ok = section([...base, '--previous-sums', join(DATA, 'previous.SHA256SUMS')]);
  assert.equal(ok.status, 0, ok.stderr);
  assert.match(readFileSync(out, 'utf8'), /^## Files changed since v0\.1\.0-gpui7\n/);
});

test('the previous subcommand reads gh release list JSON', () => {
  const input = JSON.stringify([{ tagName: 'v0.1.0-gpui7', isDraft: false, publishedAt: '2026-12-01T00:00:00Z' }]);
  const run = (tag) => spawnSync(process.execPath, [SCRIPT, 'previous', '--tag', tag, '--limit', '100'], { input, encoding: 'utf8' });
  assert.equal(run('v0.1.0-gpui8').stdout, 'v0.1.0-gpui7\n');
  assert.equal(run('v0.1.0-gpui7').stdout, 'none\n');
});

test('previous fails closed when the list hit its limit without finding a server release', () => {
  const desktop = (i) => ({ tagName: `desktop-gpui-v0.2.0-alpha.${i}`, isDraft: false, publishedAt: '2026-12-01T00:00:00Z' });
  const full = JSON.stringify([0, 1, 2].map(desktop));
  const run = (input, limit) => spawnSync(process.execPath, [SCRIPT, 'previous', '--tag', 'v0.1.0-gpui8', '--limit', limit], { input, encoding: 'utf8' });
  const hit = run(full, '3');
  assert.notEqual(hit.status, 0);
  assert.match(hit.stderr, /limit/);
  assert.equal(hit.stdout, '');
  assert.equal(run(full, '4').stdout, 'none\n', 'a list under its limit is a real first release');
  const found = JSON.stringify([...JSON.parse(full), { tagName: 'v0.1.0-gpui7', isDraft: false, publishedAt: '2026-12-01T00:00:00Z' }]);
  assert.equal(run(found, '4').stdout, 'v0.1.0-gpui7\n', 'a candidate found at the limit is fine');
});
