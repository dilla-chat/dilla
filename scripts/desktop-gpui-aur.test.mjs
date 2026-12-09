import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';
import { aurRecipe, linuxPackageVersion, recipeArchive, verifyAurRecipe, writeAurRecipe } from './desktop-gpui-aur.mjs';

const dir = mkdtempSync(join(tmpdir(), 'dilla-gpui-aur-'));
after(() => rmSync(dir, { recursive: true, force: true }));
const V = '0.2.0-alpha.1';
const TAG = `desktop-gpui-v${V}`;
const SHA = 'a'.repeat(64);
let n = 0;
function tarball(bytes = 'release tarball bytes', version = V) {
  const d = join(dir, `t${n++}`);
  mkdirSync(d);
  const path = join(d, `dilla-${version}-linux-x64.tar.gz`);
  writeFileSync(path, bytes);
  return path;
}
const newDir = () => { const d = join(dir, `o${n++}`); mkdirSync(d); return d; };

test('release versions map to package versions that order above beta.5', () => {
  assert.deepEqual(linuxPackageVersion('0.2.0-alpha.1'), {
    deb: { version: '0.2.0~alpha.1', release: '1' },
    rpm: { version: '0.2.0', release: '0.alpha.1.1' },
    aur: { pkgver: '0.2.0alpha1', pkgrel: '1' },
  });
  assert.equal(linuxPackageVersion('1.10.3-alpha.12').aur.pkgver, '1.10.3alpha12');
  for (const bad of ['0.2.0', '0.2.0-beta.5', '0.2.0-alpha', '0.2.0-alpha.01', 'v0.2.0-alpha.1', '0.2.0-alpha.1\n', '0.2-alpha.1', 7]) {
    assert.throws(() => linuxPackageVersion(bad), /unsupported release version/, String(bad));
  }
});

// dpkg --compare-versions and rpmdev-vercmp are not on every machine; the smoke tests run the real tools. These are
// the orderings those tools apply, checked on the strings the mapping produces.
test('the deb version sorts above beta.5 by dpkg\'s tilde rule, the rpm release by its leading 0. part', () => {
  const v = linuxPackageVersion(V);
  assert.equal(`${v.deb.version}-${v.deb.release}`, '0.2.0~alpha.1-1');
  assert.equal(`${v.rpm.version}-${v.rpm.release}`, '0.2.0-0.alpha.1.1');
  // The upstream part 0.2.0 > 0.1.0 decides every format before the pre-release part is compared.
  assert.ok(v.deb.version.startsWith('0.2.0') && v.rpm.version === '0.2.0' && v.aur.pkgver.startsWith('0.2.0'));
});

test('the recipe is dilla-bin, provides and conflicts dilla, and pins the release tarball', () => {
  const { PKGBUILD, '.SRCINFO': srcinfo } = aurRecipe(V, SHA, TAG);
  for (const line of ['pkgname=dilla-bin', 'pkgver=0.2.0alpha1', 'pkgrel=1', "pkgdesc='Dilla desktop client'", "provides=('dilla')", "conflicts=('dilla')", "options=('!strip' '!debug')", `sha256sums=('${SHA}')`,
    "source=('dilla-0.2.0-alpha.1-linux-x64.tar.gz::https://github.com/dilla-chat/dilla/releases/download/desktop-gpui-v0.2.0-alpha.1/dilla-0.2.0-alpha.1-linux-x64.tar.gz')",
    "depends=('glibc' 'gcc-libs' 'libxcb' 'libxkbcommon' 'libxkbcommon-x11' 'alsa-lib' 'libpipewire' 'glib2' 'vulkan-icd-loader' 'wayland' 'libx11' 'libdrm' 'mesa' 'xdg-utils' 'hicolor-icon-theme')"]) {
    assert.ok(PKGBUILD.split('\n').includes(line), line);
  }
  assert.match(PKGBUILD, /'gnome-keyring: the Secret Service/);
  assert.match(PKGBUILD, /install -Dm755 dilla-desktop "\$pkgdir\/opt\/Dilla\/dilla-desktop"/);
  assert.match(PKGBUILD, /ln -s \/opt\/Dilla\/dilla-desktop "\$pkgdir\/usr\/bin\/dilla-desktop"/);
  assert.doesNotMatch(PKGBUILD, /chrome-sandbox|aur\.archlinux\.org|git push/);
  for (const line of ['pkgbase = dilla-bin', '\tpkgver = 0.2.0alpha1', '\tprovides = dilla', '\tconflicts = dilla', `\tsha256sums = ${SHA}`, 'pkgname = dilla-bin']) {
    assert.ok(srcinfo.split('\n').includes(line), line);
  }
  assert.throws(() => aurRecipe(V, 'A'.repeat(64), TAG), /invalid tarball SHA-256/);
});

test('the recipe installs the desktop entry, metainfo and icons under chat.dilla.Dilla, never dev.dilla.desktop', () => {
  const { PKGBUILD } = aurRecipe(V, SHA, TAG);
  assert.match(PKGBUILD, /install -Dm644 chat\.dilla\.Dilla\.desktop "\$pkgdir\/usr\/share\/applications\/chat\.dilla\.Dilla\.desktop"/);
  assert.match(PKGBUILD, /install -Dm644 chat\.dilla\.Dilla\.metainfo\.xml "\$pkgdir\/usr\/share\/metainfo\/chat\.dilla\.Dilla\.metainfo\.xml"/);
  assert.ok(!PKGBUILD.includes('dev.dilla.desktop'));
});

// KDE share picker plan, Task 3: KWin 6.0-6.7 offers its window list and screencast only to a client whose installed
// desktop entry names its binary in Exec= (the canonical path of Exec's first word against /proc/<pid>/exe) and lists
// them in X-KDE-Wayland-Interfaces. The recipe's package() runs here over a stand-in tarball directory.
test('the installed entry names /opt/Dilla/dilla-desktop and lists the KWin protocols', () => {
  const { PKGBUILD } = aurRecipe(V, SHA, TAG);
  const work = mkdtempSync(join(tmpdir(), 'dilla-aur-package-'));
  try {
    const src = join(work, 'src', `dilla-${V}`);
    const linux = join(dirname(fileURLToPath(import.meta.url)), '..', 'clients', 'desktop', 'packaging', 'linux');
    mkdirSync(join(src, 'icons', 'hicolor', '48x48', 'apps'), { recursive: true });
    mkdirSync(join(src, 'licenses'));
    writeFileSync(join(src, 'dilla-desktop'), '#!/bin/sh\n');
    copyFileSync(join(linux, 'chat.dilla.Dilla.desktop'), join(src, 'chat.dilla.Dilla.desktop'));
    copyFileSync(join(linux, 'chat.dilla.Dilla.metainfo.xml'), join(src, 'chat.dilla.Dilla.metainfo.xml'));
    writeFileSync(join(src, 'icons', 'hicolor', '48x48', 'apps', 'chat.dilla.Dilla.png'), 'png');
    writeFileSync(join(src, 'licenses', 'LICENSE'), 'licence');
    const pkgbuild = join(work, 'PKGBUILD');
    writeFileSync(pkgbuild, PKGBUILD);
    const r = spawnSync('bash', ['-ec', `srcdir="$1/src"; pkgdir="$1/pkg"; . "$1/PKGBUILD"; package`, 'bash', work], { encoding: 'utf8' });
    assert.equal(r.status, 0, r.stderr);
    const entry = readFileSync(join(work, 'pkg', 'usr', 'share', 'applications', 'chat.dilla.Dilla.desktop'), 'utf8').split('\n');
    assert.ok(entry.includes('Exec=/opt/Dilla/dilla-desktop %U'), entry.join('\n'));
    assert.ok(entry.includes('X-KDE-Wayland-Interfaces=org_kde_plasma_window_management,zkde_screencast_unstable_v1'), entry.join('\n'));
    assert.ok(entry.includes('MimeType=x-scheme-handler/dilla;'));
    assert.equal(entry.filter((l) => l.startsWith('Exec=')).length, 1);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
});

test('the recipe archive is reproducible and holds exactly .SRCINFO and PKGBUILD', () => {
  const files = aurRecipe(V, SHA, TAG);
  assert.deepEqual(recipeArchive(files), recipeArchive(files));
  const out = newDir();
  writeFileSync(join(out, 'r.tar.gz'), recipeArchive(files));
  const listed = spawnSync('tar', ['-tvzf', join(out, 'r.tar.gz')], { encoding: 'utf8' });
  assert.equal(listed.status, 0, listed.stderr);
  const lines = listed.stdout.trim().split('\n');
  assert.equal(lines.length, 2);
  assert.match(lines[0], /^-rw-r--r-- root\/root .* 1970-01-01 \S+ \.SRCINFO$/);
  assert.match(lines[1], /^-rw-r--r-- root\/root .* 1970-01-01 \S+ PKGBUILD$/);
  const extracted = newDir();
  assert.equal(spawnSync('tar', ['-xzf', join(out, 'r.tar.gz'), '-C', extracted]).status, 0);
  assert.equal(readFileSync(join(extracted, 'PKGBUILD'), 'utf8'), files.PKGBUILD);
});

test('writeAurRecipe pins the tarball it is given, and verify accepts only that tarball', async () => {
  const t = tarball();
  const out = newDir();
  const archive = await writeAurRecipe(V, t, out, TAG);
  assert.equal(archive, join(out, 'dilla-0.2.0-alpha.1-linux-x64.aur.tar.gz'));
  const sha = createHash('sha256').update(readFileSync(t)).digest('hex');
  const extracted = newDir();
  spawnSync('tar', ['-xzf', archive, '-C', extracted]);
  assert.match(readFileSync(join(extracted, 'PKGBUILD'), 'utf8'), new RegExp(`sha256sums=\\('${sha}'\\)`));
  await verifyAurRecipe(V, t, archive, TAG);
  await assert.rejects(verifyAurRecipe(V, tarball('another tarball'), archive, TAG), /does not pin/);
  await assert.rejects(writeAurRecipe(V, t, out, TAG), /EEXIST/, 'never overwrites');
  await assert.rejects(writeAurRecipe(V, tarball('x', '0.2.0-alpha.2'), newDir(), TAG), /does not match the version/);
});

test('verify refuses an extra member, a missing member and an oversized archive', async () => {
  const t = tarball();
  const sha = createHash('sha256').update(readFileSync(t)).digest('hex');
  const files = aurRecipe(V, sha, TAG);
  const cases = {
    extra: recipeArchive({ ...files, 'evil.install': 'rm -rf /' }),
    missing: recipeArchive({ PKGBUILD: files.PKGBUILD }),
    edited: recipeArchive({ ...files, PKGBUILD: files.PKGBUILD.replace('!strip', 'strip') }),
    oversized: gzipSync(Buffer.alloc(70000), { level: 0 }),
    garbage: Buffer.from('not gzip'),
  };
  for (const [name, bytes] of Object.entries(cases)) {
    const archive = join(newDir(), 'r.aur.tar.gz');
    writeFileSync(archive, bytes);
    await assert.rejects(verifyAurRecipe(V, t, archive, TAG), /AUR recipe/i, name);
  }
});

test('the CLI prints the package versions', () => {
  const r = spawnSync(process.execPath, [new URL('./desktop-gpui-aur.mjs', import.meta.url).pathname, 'versions', V], { encoding: 'utf8' });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout, 'DEB_VERSION=0.2.0~alpha.1\nDEB_RELEASE=1\nRPM_VERSION=0.2.0\nRPM_RELEASE=0.alpha.1.1\nAUR_PKGVER=0.2.0alpha1\n');
});

// The release split: the tarball is downloaded from the release's own tag, desktop-gpui-v (the old format) or desktop-v
// (0.2.0 on), which the caller names; the recipe never rebuilds it from a prefix.
test('the source URL is the release tag\'s, in either format, and a recipe pins its tag', async () => {
  const url = (tag) => `source=('dilla-0.2.0-alpha.29-linux-x64.tar.gz::https://github.com/dilla-chat/dilla/releases/download/${tag}/dilla-0.2.0-alpha.29-linux-x64.tar.gz')`;
  for (const tag of ['desktop-v0.2.0-alpha.29', 'desktop-gpui-v0.2.0-alpha.29']) {
    const { PKGBUILD, '.SRCINFO': srcinfo } = aurRecipe('0.2.0-alpha.29', SHA, tag);
    assert.ok(PKGBUILD.split('\n').includes(url(tag)), tag);
    assert.ok(srcinfo.includes(`\tsource = dilla-0.2.0-alpha.29-linux-x64.tar.gz::https://github.com/dilla-chat/dilla/releases/download/${tag}/`), tag);
  }
  for (const tag of ['desktop-v0.2.0-alpha.28', 'v0.2.0-alpha.29', 'server-v0.2.0-alpha.29', '', undefined]) {
    assert.throws(() => aurRecipe('0.2.0-alpha.29', SHA, tag), /the release tag does not name the version/, String(tag));
  }
  // desktop-v is a GPUI release only from 0.2.0 on (Electron's desktop-v0.1.0-beta.5 is none).
  assert.throws(() => aurRecipe('0.1.9-alpha.1', SHA, 'desktop-v0.1.9-alpha.1'), /the release tag does not name the version/);
  assert.ok(aurRecipe('0.1.9-alpha.1', SHA, 'desktop-gpui-v0.1.9-alpha.1').PKGBUILD.includes('/download/desktop-gpui-v0.1.9-alpha.1/'));
  // A recipe made for one tag does not verify as another's.
  const t = tarball('tagged tarball', '0.2.0-alpha.29');
  const archive = await writeAurRecipe('0.2.0-alpha.29', t, newDir(), 'desktop-v0.2.0-alpha.29');
  await verifyAurRecipe('0.2.0-alpha.29', t, archive, 'desktop-v0.2.0-alpha.29');
  await assert.rejects(verifyAurRecipe('0.2.0-alpha.29', t, archive, 'desktop-gpui-v0.2.0-alpha.29'), /does not pin/);
  // The CLI takes the tag as its last argument.
  const cli = new URL('./desktop-gpui-aur.mjs', import.meta.url).pathname;
  assert.equal(spawnSync(process.execPath, [cli, 'verify', '0.2.0-alpha.29', t, archive, 'desktop-v0.2.0-alpha.29'], { encoding: 'utf8' }).status, 0);
  assert.notEqual(spawnSync(process.execPath, [cli, 'verify', '0.2.0-alpha.29', t, archive], { encoding: 'utf8' }).status, 0);
});
