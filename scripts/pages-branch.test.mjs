// Tests for scripts/pages-branch.mjs (release split, Task 9): the gh-pages branch, one folder per workflow. A throwaway
// git repository stands in for the branch, and a fake fetch for the live site.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { after, test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { BETA_FILES, gpuiFiles } from './desktop-gpui-pages.mjs';
import { OWNED_FOLDERS, SEED_FILES, commitFolder, seed } from './pages-branch.mjs';
import { NOW, betaFiles, cleanTemps, fakeSite, gpuiFeed, releasesFeed, sparkleKey, tempDir, trust } from './pages-test-fixtures.mjs';
import { FEED_FILES as RELEASES_FILES } from './releases-feed.mjs';

const SCRIPT = fileURLToPath(new URL('./pages-branch.mjs', import.meta.url));
after(cleanTemps);

const git = (dir, ...args) => execFileSync('git', ['-C', dir, ...args], { encoding: 'utf8' });

/** A repository standing in for gh-pages: beta/x, gpui-alpha/y, releases/z and .nojekyll, one commit. */
async function pagesRepo() {
  const dir = await tempDir();
  git(dir, 'init', '-q', '-b', 'gh-pages');
  for (const [path, text] of [['beta/x', 'beta\n'], ['gpui-alpha/y', 'gpui\n'], ['releases/z', 'releases\n'], ['.nojekyll', '']]) {
    await mkdir(join(dir, path, '..'), { recursive: true });
    await writeFile(join(dir, path), text);
  }
  git(dir, 'add', '-A');
  git(dir, '-c', 'user.name=t', '-c', 'user.email=t@example.invalid', '-c', 'commit.gpgsign=false', 'commit', '-q', '-m', 'seed');
  return dir;
}

/** A directory holding `files` (name -> text). */
async function folderOf(files) {
  const dir = await tempDir();
  for (const [name, text] of Object.entries(files)) await writeFile(join(dir, name), text);
  return dir;
}

const commits = (dir) => Number(git(dir, 'rev-list', '--count', 'HEAD').trim());

test('the folders and the seed files', () => {
  assert.deepEqual(OWNED_FOLDERS, ['gpui-alpha', 'desktop', 'releases']);
  assert.deepEqual(SEED_FILES, [...BETA_FILES, ...gpuiFiles('alpha'), 'releases/releases.json', 'releases/releases.json.sig']);
  assert.equal(SEED_FILES.length, 7);
});

test('commitFolder leaves every other path byte for byte', async () => {
  const repo = await pagesRepo();
  const before = git(repo, 'ls-tree', '-r', 'HEAD');
  const result = commitFolder({ repoDir: repo, folder: 'desktop', fromDir: await folderOf({ 'desktop-alpha.json': '{}\n', 'desktop-alpha.json.sig': 'sig\n' }), message: 'desktop: a release' });
  assert.deepEqual(result, { changed: true });
  assert.deepEqual(git(repo, 'diff', '--name-only', 'HEAD~1').trim().split('\n'), ['desktop/desktop-alpha.json', 'desktop/desktop-alpha.json.sig']);
  // Every path but desktop/ is the same blob as before.
  const after = git(repo, 'ls-tree', '-r', 'HEAD').split('\n').filter((line) => !line.includes('\tdesktop/'));
  assert.deepEqual(after, before.split('\n'));
  assert.equal(git(repo, 'log', '-1', '--format=%s%n%an').trim(), 'desktop: a release\ngithub-actions[bot]');
  assert.equal(git(repo, 'status', '--porcelain'), '');
});

test('commitFolder refuses a folder no workflow owns', async () => {
  const repo = await pagesRepo();
  const from = await folderOf({ a: 'a\n' });
  for (const folder of ['beta', '.', '', '..', 'desktop/', 'desktop/x', '../desktop', '.git']) {
    assert.throws(() => commitFolder({ repoDir: repo, folder, fromDir: from, message: 'm' }), /no workflow owns/, folder);
  }
  assert.equal(commits(repo), 1);
  assert.equal(await readFile(join(repo, 'beta/x'), 'utf8'), 'beta\n');
});

test('commitFolder removes a file the new build no longer has', async () => {
  const repo = await pagesRepo();
  commitFolder({ repoDir: repo, folder: 'gpui-alpha', fromDir: await folderOf({ 'desktop-gpui-alpha.json': '{}\n' }), message: 'gpui-alpha: a release' });
  assert.deepEqual(await readdir(join(repo, 'gpui-alpha')), ['desktop-gpui-alpha.json']);
  assert.deepEqual(git(repo, 'diff', '--name-status', 'HEAD~1').trim().split('\n').sort(), ['A\tgpui-alpha/desktop-gpui-alpha.json', 'D\tgpui-alpha/y']);
});

test('an unchanged folder makes no commit', async () => {
  const repo = await pagesRepo();
  assert.deepEqual(commitFolder({ repoDir: repo, folder: 'releases', fromDir: await folderOf({ z: 'releases\n' }), message: 'releases: same' }), { changed: false });
  assert.equal(commits(repo), 1);
});

test('commitFolder refuses a staged path outside its folder and an empty or nested build', async () => {
  const repo = await pagesRepo();
  await writeFile(join(repo, 'beta/x'), 'defaced\n');
  git(repo, 'add', 'beta/x');
  const one = await folderOf({ a: 'a\n' });
  assert.throws(() => commitFolder({ repoDir: repo, folder: 'desktop', fromDir: one, message: 'm' }), /staged outside desktop\//);
  assert.equal(commits(repo), 1);

  const clean = await pagesRepo();
  const empty = await folderOf({});
  assert.throws(() => commitFolder({ repoDir: clean, folder: 'desktop', fromDir: empty, message: 'm' }), /no files/);
  const nested = await folderOf({ a: 'a\n' });
  await mkdir(join(nested, 'sub'));
  assert.throws(() => commitFolder({ repoDir: clean, folder: 'desktop', fromDir: nested, message: 'm' }), /only plain files/);
  assert.throws(() => commitFolder({ repoDir: join(clean, 'beta'), folder: 'desktop', fromDir: one, message: 'm' }), /not the top of a git repository/);
  assert.equal(commits(clean), 1);
});

/** The seven live files, all signed under the fixture pins. */
async function liveFiles() {
  const live = betaFiles();
  const gpui = await gpuiFeed({ now: NOW - 86400000 });
  const releases = releasesFeed({ now: NOW - 86400000 });
  live.set(gpuiFiles('alpha')[0], gpui.json).set(gpuiFiles('alpha')[1], gpui.sig);
  live.set(RELEASES_FILES[0], releases.json).set(RELEASES_FILES[1], releases.sig);
  return live;
}

test('seed writes the seven live files and .nojekyll, and refuses a bad beta signature', async () => {
  const live = await liveFiles();
  const out = join(await tempDir(), 'site');
  const written = await seed(out, { fetchImpl: fakeSite(live).fetchImpl, trust, now: NOW, sparkleKey });
  assert.deepEqual(written, [...SEED_FILES, '.nojekyll']);
  for (const path of SEED_FILES) assert.ok((await readFile(join(out, path))).equals(live.get(path)), path);
  assert.equal((await readFile(join(out, '.nojekyll'))).length, 0);
  assert.deepEqual((await readdir(out)).sort(), ['.nojekyll', 'beta', 'gpui-alpha', 'releases']);

  // A beta signature that does not verify writes nothing.
  const bad = new Map(live);
  bad.set(BETA_FILES[0], Buffer.from(live.get(BETA_FILES[0]).toString().replace('0.1.0-beta.5', '0.1.0-beta.6')));
  const refused = join(await tempDir(), 'site');
  await assert.rejects(seed(refused, { fetchImpl: fakeSite(bad).fetchImpl, trust, now: NOW, sparkleKey }), /signature does not verify/);
  await assert.rejects(readdir(refused), { code: 'ENOENT' });
});

test('seed refuses a releases or gpui-alpha feed that does not verify, a missing file and a non-empty directory', async () => {
  const live = await liveFiles();
  for (const path of [gpuiFiles('alpha')[1], RELEASES_FILES[1]]) {
    const bad = new Map(live);
    bad.set(path, live.get(BETA_FILES[1]));
    await assert.rejects(seed(join(await tempDir(), 'site'), { fetchImpl: fakeSite(bad).fetchImpl, trust, now: NOW, sparkleKey }), /does not verify/, path);
    const missing = new Map(live);
    missing.delete(path);
    await assert.rejects(seed(join(await tempDir(), 'site'), { fetchImpl: fakeSite(missing).fetchImpl, trust, now: NOW, sparkleKey }), /does not serve/, path);
  }
  const busy = await tempDir();
  await writeFile(join(busy, 'stale'), 'x');
  await assert.rejects(seed(busy, { fetchImpl: fakeSite(live).fetchImpl, trust, now: NOW, sparkleKey }), /not empty/);
});

test('the CLI refuses unknown commands and a folder no workflow owns, naming no path', async () => {
  const usage = spawnSync(process.execPath, [SCRIPT, 'deploy'], { encoding: 'utf8' });
  assert.equal(usage.status, 2);
  const repo = await pagesRepo();
  const from = await folderOf({ a: 'a\n' });
  const refused = spawnSync(process.execPath, [SCRIPT, 'commit', repo, 'beta', from, 'm'], { encoding: 'utf8' });
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /no workflow owns/);
  assert.ok(!refused.stderr.includes(repo) && !refused.stderr.includes(from), refused.stderr);
  const done = spawnSync(process.execPath, [SCRIPT, 'commit', repo, 'desktop', from, 'desktop: x'], { encoding: 'utf8' });
  assert.equal(done.status, 0, done.stderr);
  assert.equal(done.stdout, 'committed desktop/\n');
  const same = spawnSync(process.execPath, [SCRIPT, 'commit', repo, 'desktop', from, 'desktop: x'], { encoding: 'utf8' });
  assert.equal(same.stdout, 'desktop/ is unchanged; nothing to commit\n');
});
