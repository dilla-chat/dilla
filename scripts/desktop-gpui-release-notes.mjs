#!/usr/bin/env node
// The release notes of a desktop release (GPUI release plan, Task 6): the alpha banner first, then how to install
// each asset, how to check them, and the pull requests merged since the previous desktop release. Desktop releases
// are tagged desktop-v<version>, or desktop-gpui-v<version> in the old format (release split); the previous one is the
// highest version at or above 0.2.0 among both, below this one and an ancestor of its commit.
//
// Notes written by hand for the release (docs/releases/desktop/<version>.md) come first when given; the generated text
// follows them.
//
// Usage: desktop-gpui-release-notes.mjs <version> <commit> [curated notes file]   (in a full clone: it reads the tags and the log)
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { linuxPackageVersion } from './desktop-gpui-aur.mjs';

export const REPO = 'dilla-chat/dilla';
/** The desktop release tag formats: the old desktop-gpui-v and, from 0.2.0 on, desktop-v. */
export const TAG_PREFIXES = Object.freeze(['desktop-gpui-v', 'desktop-v']);
// Task 7's banner (owner-approved wording): first in every alpha's notes.
export const BANNER = '**Alpha of the new native Dilla desktop app.** Installing the deb, rpm or AUR package replaces Dilla beta. '
  + 'Your old app data stays on disk but is not used. Dilla signs in as a new device, so keep another signed-in device at hand '
  + 'to link it. It does not update itself yet; download new alphas from this page.';

/** The five Linux assets with the command that installs each; every asset of the release has a row. */
export function installRows(version) {
  linuxPackageVersion(version);
  const f = (ext) => `dilla-${version}-linux-x64.${ext}`;
  return [
    ['Ubuntu 24.04+, Debian 13', f('deb'), `sudo apt install ./${f('deb')}`],
    ['Fedora 40+', f('rpm'), `sudo dnf install ./${f('rpm')}`],
    ['Arch (AUR recipe, built locally)', f('aur.tar.gz'), `mkdir dilla-bin && tar -xzf ${f('aur.tar.gz')} -C dilla-bin && cd dilla-bin && makepkg -si`],
    ['Any distribution (AppImage)', f('AppImage'), `chmod +x ${f('AppImage')} && ./${f('AppImage')}`],
    ['Any distribution (archive)', f('tar.gz'), `tar -xzf ${f('tar.gz')} && ./dilla-${version}/dilla-desktop`],
  ];
}

/** Pull-request subjects (`Title (#123)`) from the commit subjects, newest first, deduplicated. */
export function pullRequests(subjects) {
  const seen = new Set();
  return subjects.map((s) => s.trim()).filter((s) => /\(#\d+\)$/.test(s) && !seen.has(s) && seen.add(s));
}

/** The curated notes without their own level-1 title line (and the blank lines after it): the release title says it. */
export function withoutTitle(curated) {
  return curated.replace(/^# [^\n]*(\n|$)\n*/, '');
}

export function releaseNotes(version, { subjects = [], previousTag = null, curated = '' } = {}) {
  const rows = installRows(version);
  const prs = pullRequests(subjects);
  const hand = withoutTitle(curated).replace(/\n+$/, '');
  return [
    ...(hand ? [hand, ''] : []),
    BANNER,
    '',
    '## Install',
    '',
    '| System | File | Install |',
    '|---|---|---|',
    ...rows.map(([system, file, command]) => `| ${system} | \`${file}\` | \`${command}\` |`),
    '',
    'The AUR recipe is a release asset only: it is not published to the AUR. The packages need glibc 2.39 or newer, Vulkan '
      + 'or OpenGL ES 3, PipeWire or PulseAudio for calls, and a running Secret Service (GNOME Keyring, KWallet or KeePassXC): '
      + 'without one, Dilla cannot store its database key and cannot sign in. See [the desktop guide]'
      + `(https://github.com/${REPO}/blob/main/docs/user/desktop.md).`,
    '',
    '## Check the download',
    '',
    '```sh',
    'sha256sum --check --ignore-missing SHA256SUMS',
    `gh attestation verify dilla-${version}-linux-x64.AppImage --repo ${REPO}`,
    '```',
    '',
    `## Changes${previousTag ? ` since ${previousTag}` : ''}`,
    '',
    ...(prs.length ? prs.map((p) => `- ${p}`) : ['- The first native desktop alpha.']),
    '',
  ].join('\n');
}

const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/;

/** Semantic-version order of two versions (negative, 0, positive); a version that does not parse throws. */
export function compareVersions(a, b) {
  const [pa, pb] = [a, b].map((v) => {
    const m = SEMVER.exec(v);
    if (!m) throw new Error(`not a version: ${v}`);
    return { core: m.slice(1, 4).map(BigInt), pre: m[4] === undefined ? [] : m[4].split('.') };
  });
  for (let i = 0; i < 3; i++) if (pa.core[i] !== pb.core[i]) return pa.core[i] < pb.core[i] ? -1 : 1;
  // A release orders above its prereleases; identifiers compare numerically when both are numbers, else as ASCII.
  if (!pa.pre.length || !pb.pre.length) return pb.pre.length - pa.pre.length;
  for (let i = 0; i < Math.min(pa.pre.length, pb.pre.length); i++) {
    const [x, y] = [pa.pre[i], pb.pre[i]];
    if (x === y) continue;
    const [nx, ny] = [/^\d+$/.test(x), /^\d+$/.test(y)];
    if (nx && ny) return BigInt(x) < BigInt(y) ? -1 : 1;
    if (nx !== ny) return nx ? -1 : 1;
    return x < y ? -1 : 1;
  }
  return pa.pre.length - pb.pre.length;
}

/** The version of a desktop release tag at or above 0.2.0 (either format), or null. */
function desktopVersionOf(tag) {
  const prefix = TAG_PREFIXES.find((p) => tag.startsWith(p));
  const version = prefix === undefined ? '' : tag.slice(prefix.length);
  return SEMVER.test(version) && compareVersions(version, '0.2.0-0') >= 0 ? version : null;
}

/**
 * The previous desktop release tag of `version`: among `tags`, the highest version at or above 0.2.0 that is below
 * `version` and whose tag `isAncestor` accepts, compared as versions (never as tag strings); null when there is none.
 */
export function previousDesktopTag(tags, version, isAncestor) {
  const candidates = tags.map((tag) => ({ tag, version: desktopVersionOf(tag) }))
    .filter((c) => c.version !== null && compareVersions(c.version, version) < 0)
    .sort((a, b) => compareVersions(b.version, a.version));
  return candidates.find((c) => isAncestor(c.tag))?.tag ?? null;
}

/** previousDesktopTag over this clone's tags, with git deciding ancestry. */
function previousTag(version, commit) {
  const tags = execFileSync('git', ['tag', '--list', ...TAG_PREFIXES.map((p) => `${p}*`)], { encoding: 'utf8' }).split('\n').filter(Boolean);
  return previousDesktopTag(tags, version, (t) => {
    try { execFileSync('git', ['merge-base', '--is-ancestor', t, commit]); return true; } catch { return false; }
  });
}

// Run directly, on every OS: a Windows path (D:\a\...) or one with a space never equals `file://` + argv[1].
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const [version, commit, curatedFile] = process.argv.slice(2);
  if (!version || !/^[0-9a-f]{40}$/.test(commit ?? '')) {
    console.error('usage: desktop-gpui-release-notes.mjs <version> <commit sha> [curated notes file]');
    process.exit(1);
  }
  const prev = previousTag(version, commit);
  const range = prev ? `${prev}..${commit}` : commit;
  // Without a previous alpha, only this commit's subject: the whole history is not this release's change list.
  const subjects = execFileSync('git', ['log', '--format=%s', ...(prev ? [] : ['-1']), range], { encoding: 'utf8' }).split('\n');
  process.stdout.write(releaseNotes(version, { subjects, previousTag: prev, curated: curatedFile ? readFileSync(curatedFile, 'utf8') : '' }));
}
