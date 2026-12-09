#!/usr/bin/env node
// GitHub Pages from the gh-pages branch, one folder per workflow (release split, Task 9).
//
// Pages used to deploy a whole-site artifact, so every deploy rebuilt every file. Now the site is the gh-pages branch,
// and each workflow commits only its own folder:
//
//   beta/        nobody: beta.5's Electron feed, frozen byte for byte since the seed
//   gpui-alpha/  desktop-sign.yml, every desktop release: frozen after the bridge (desktop-gpui-v0.2.0-alpha.28), whose
//                document each desktop-v release re-signs with fresh dates so it never expires
//   desktop/     desktop-sign.yml (the format-2 feed)
//   releases/    releases-feed.yml
//
// The branch is seeded once with the live site byte for byte (seed), plus an empty .nojekyll so a branch build serves
// the files as they are instead of running Jekyll over them. Every job that pushes the branch holds the `pages`
// concurrency group and pushes without --force, so a push never overwrites another's commit.
//
// Usage:
//   pages-branch.mjs seed <outDir>
//       fetches SEED_FILES from the live site, checks them and writes them plus .nojekyll; outDir must be new or empty
//   pages-branch.mjs commit <repoDir> <folder> <fromDir> <message>
//       replaces repoDir/<folder>/ with exactly the files of fromDir and commits it, when anything changed
//
// Output names folders and counts, never a path or a URL.
import { execFileSync } from 'node:child_process';
import { lstatSync, readdirSync, copyFileSync, mkdirSync, rmSync } from 'node:fs';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { loadTrust } from './desktop-gpui-feed.mjs';
import { BETA_FILES, BETA5_SPARKLE_KEY, checkBeta, checkLiveGpui, fetchLive, gpuiFiles } from './desktop-gpui-pages.mjs';
import { FEED_FILES as RELEASES_FILES, verify as verifyReleases } from './releases-feed.mjs';

/** The folders a workflow may commit. beta/ is nobody's: it stays as the seed wrote it. */
export const OWNED_FOLDERS = Object.freeze(['gpui-alpha', 'desktop', 'releases']);

/** What the live site serves before the switch (checked 2026-12-09), and so what the branch is seeded with. */
export const SEED_FILES = Object.freeze([...BETA_FILES, ...gpuiFiles('alpha'), ...RELEASES_FILES]);

/** The commit identity of a workflow's commit: the Actions bot, as every release asset's author. */
const IDENTITY = ['-c', 'user.name=github-actions[bot]', '-c', 'user.email=41898282+github-actions[bot]@users.noreply.github.com', '-c', 'commit.gpgsign=false'];

/**
 * Seeds the branch: fetches SEED_FILES from the live site (200 only, no redirect, no cache), checks them as the old
 * whole-site build did (beta under beta.5's pins, gpui-alpha and releases under the pinned metadata keys, an authentic
 * but expired beta or gpui-alpha feed kept), and writes them byte for byte plus an empty .nojekyll. Writes nothing
 * unless every check passes. Returns the paths written, relative to outDir.
 */
export async function seed(outDir, { fetchImpl = fetch, trust, now = Date.now(), sparkleKey = BETA5_SPARKLE_KEY } = {}) {
  const pins = trust ?? (await loadTrust());
  const files = await fetchLive(SEED_FILES, { fetchImpl, now });
  checkBeta(files, { keys: pins.keys, sparkleKey, now });
  checkLiveGpui(files, pins, now);
  verifyReleases(files.get(RELEASES_FILES[0]), files.get(RELEASES_FILES[1]), pins, { now: new Date(now) });

  await mkdir(outDir, { recursive: true, mode: 0o755 });
  if ((await readdir(outDir)).length) throw new Error('the seed directory is not empty');
  const site = new Map(files).set('.nojekyll', Buffer.alloc(0));
  for (const [path, bytes] of site) {
    await mkdir(dirname(join(outDir, path)), { recursive: true, mode: 0o755 });
    await writeFile(join(outDir, path), bytes, { flag: 'wx', mode: 0o644 });
  }
  for (const [path, bytes] of site) {
    if (!(await readFile(join(outDir, path))).equals(bytes)) throw new Error(`the seeded ${path} differs from the live one`);
  }
  return [...site.keys()];
}

/**
 * Replaces `repoDir/<folder>/` with exactly the plain files of `fromDir` and commits that folder alone. Refuses a
 * folder outside OWNED_FOLDERS, a repoDir that is not a repository's top, a fromDir with no file or anything but plain
 * files, and (before committing) any staged path outside `<folder>/`. An unchanged folder commits nothing.
 * `git(file, args, options)` is execFileSync's shape. Returns `{ changed }`.
 */
export function commitFolder({ repoDir, folder, fromDir, message, git = execFileSync }) {
  if (!OWNED_FOLDERS.includes(folder)) throw new Error(`no workflow owns the folder ${JSON.stringify(folder)}; only ${OWNED_FOLDERS.join(', ')}`);
  if (typeof message !== 'string' || message.trim() === '') throw new Error('a commit needs a message');
  const repo = resolve(repoDir);
  const run = (...args) => git('git', ['-C', repo, ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
  let top;
  try { top = run('rev-parse', '--show-toplevel').trim(); } catch { top = null; }
  if (top === null || resolve(top) !== repo) throw new Error('the pages directory is not the top of a git repository');

  let names;
  try { names = readdirSync(fromDir); } catch { throw new Error(`the build of ${folder}/ is not a readable directory`); }
  if (names.length === 0) throw new Error(`the build of ${folder}/ has no files`);
  for (const name of names) {
    if (!lstatSync(join(fromDir, name)).isFile()) throw new Error(`the build of ${folder}/ holds only plain files`);
  }
  const target = join(repo, folder);
  rmSync(target, { recursive: true, force: true });
  mkdirSync(target, { mode: 0o755 });
  for (const name of names) copyFileSync(join(fromDir, name), join(target, name));

  run('add', '--all', '--', folder);
  const staged = run('diff', '--cached', '--name-only', '-z').split('\0').filter(Boolean);
  const outside = staged.filter((path) => !path.startsWith(`${folder}/`));
  if (outside.length) throw new Error(`${outside.length} path(s) staged outside ${folder}/; a workflow commits its own folder only`);
  if (staged.length === 0) return { changed: false };
  run(...IDENTITY, 'commit', '--quiet', '--no-verify', '-m', message);
  return { changed: true };
}

// Run directly, on every OS: a Windows path (D:\a\...) or one with a space never equals `file://` + argv[1].
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const [command, ...args] = process.argv.slice(2);
  try {
    if (command === 'seed' && args.length === 1) {
      const written = await seed(resolve(args[0]));
      console.log(`seeded ${written.length} files: ${written.join(', ')}`);
    } else if (command === 'commit' && args.length === 4) {
      const [repoDir, folder, fromDir, message] = args;
      const { changed } = commitFolder({ repoDir, folder, fromDir: resolve(fromDir), message });
      console.log(changed ? `committed ${folder}/` : `${folder}/ is unchanged; nothing to commit`);
    } else {
      console.error('usage: pages-branch.mjs seed OUT_DIR | commit REPO_DIR FOLDER FROM_DIR MESSAGE');
      process.exit(2);
    }
  } catch (error) {
    console.error(`pages-branch: ${error.message}`);
    process.exit(1);
  }
}
