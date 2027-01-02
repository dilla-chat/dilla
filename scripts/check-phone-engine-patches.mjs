#!/usr/bin/env node
/**
 * The phones build LiveKit from the same patched sources and the same libwebrtc as the desktop (phone voice plan,
 * section 5). clients/phone-engine is a workspace of its own with its own lock, so the root's `[patch.crates-io]` does not
 * reach it: without it a phone links upstream's webrtc-sys, which has no dilla-sframe hook, and a fresh resolve takes
 * webrtc-sys-build 0.3.22, which downloads another libwebrtc than the vendored glue was written for. Fails unless
 *   - the phone's patches are the root's (the gpui-pre* ones apart: the phones draw no GPUI), entry for entry: the same
 *     folder, or the same git and rev, and everything else written in the entry;
 *   - both locks hold exactly one of each PINNED crate at its version, the patched ones from a folder (no `source`),
 *     webrtc-sys-build from crates.io's own index, none left as an unused patch;
 *   - every crate of the phone's lock is in the root's at the same version, the PHONE_ONLY ones apart: a bump in the
 *     root (Dependabot's) cannot leave the phones behind;
 *   - no .cargo/config of the repository patches or replaces a source (it would override all of the above);
 *   - the vendored webrtc-sys asks for exactly that webrtc-sys-build;
 *   - scripts/fetch-libwebrtc.sh pins the archive of that version.
 * `node scripts/check-phone-engine-patches.mjs [root]`: exit 1 on a finding.
 */
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, posix } from 'node:path';
import { fileURLToPath } from 'node:url';

/** The versions both locks resolve. `registry`: from crates.io; the others are patched and come from core/vendor. */
export const PINNED = {
  'webrtc-sys-build': { version: '0.3.21', registry: true },
  'webrtc-sys': { version: '0.3.54' },
  libwebrtc: { version: '0.4.1' },
  livekit: { version: '0.11.0' },
  cpal: { version: '0.18.2' },
};
/** Crates the root has at no version: the phones' bindings (UniFFI) and what only its generator takes. */
export const PHONE_ONLY = new Set([
  'askama', 'askama_derive', 'askama_macros', 'askama_parser', 'basic-toml', 'camino', 'cargo-platform', 'cargo_metadata',
  'fs-err', 'goblin', 'phone-engine', 'phone-engine-bindgen', 'plain', 'scroll', 'scroll_derive', 'smawk', 'textwrap',
  'uniffi', 'uniffi_bindgen', 'uniffi_core', 'uniffi_internal_macros', 'uniffi_macros', 'uniffi_meta', 'uniffi_parse_rs',
  'uniffi_pipeline', 'uniffi_udl', 'weedle2',
]);
const CRATES_IO = ['registry+https://github.com/rust-lang/crates.io-index', 'sparse+https://index.crates.io/'];
/** Where Cargo reads a configuration from, for a build in the root or in the phones' workspace. */
export const CARGO_CONFIGS = ['.cargo', 'clients/.cargo', 'clients/phone-engine/.cargo'].flatMap((dir) => [`${dir}/config`, `${dir}/config.toml`]);
/** The root's patches the phones do not take. */
const DESKTOP_ONLY = /^gpui-pre/;

export const FILES = {
  rootManifest: 'Cargo.toml',
  phoneManifest: 'clients/phone-engine/Cargo.toml',
  rootLock: 'Cargo.lock',
  phoneLock: 'clients/phone-engine/Cargo.lock',
  vendorManifest: 'core/vendor/webrtc-sys/Cargo.toml',
  fetchScript: 'scripts/fetch-libwebrtc.sh',
};

/**
 * The `[patch.crates-io]` table of a manifest in `folder` (repository-relative), as name -> its entry with the keys sorted
 * and a `path` made repository-relative. Only one-line inline tables are read; anything else is a problem, never skipped.
 */
export function patches(manifest, folder, problems, label) {
  const found = new Map();
  let inside = false;
  let top = true;
  for (const raw of manifest.split('\n')) {
    const line = raw.trim();
    if (line.startsWith('[')) {
      top = false;
      inside = line === '[patch.crates-io]';
      if (!inside && /^\[+\s*["']?(patch|replace)["']?\s*[.\]]/.test(line)) problems.push(`${label}: only [patch.crates-io] may patch, not ${line}`);
      continue;
    }
    // Before the first table, `patch.crates-io.x = …` or `patch = {…}` patches too.
    if (top && /^["']?(patch|replace)["']?\s*[.=]/.test(line)) problems.push(`${label}: only [patch.crates-io] may patch, not ${line}`);
    if (!inside || line === '' || line.startsWith('#')) continue;
    const entry = /^([A-Za-z0-9_-]+)\s*=\s*\{(.*)\}$/.exec(line);
    if (!entry) {
      problems.push(`${label}: a patch this check cannot read: ${line}`);
      continue;
    }
    const keys = [...entry[2].matchAll(/([A-Za-z0-9_-]+)\s*=\s*("[^"]*"|\[[^\]]*\]|[A-Za-z0-9_.]+)/g)]
      .map(([, key, value]) => [key, key === 'path' ? posix.normalize(posix.join(folder, value.slice(1, -1))) : value])
      .sort(([a], [b]) => a.localeCompare(b));
    found.set(entry[1], JSON.stringify(keys));
  }
  return found;
}

/** Every `[[package]]` of a lock as { name, version, source }, and the names under `[[patch.unused]]`. */
export function lockPackages(lock) {
  const packages = [];
  const unused = [];
  for (const block of lock.split(/\n(?=\[)/)) {
    const field = (key) => new RegExp(`^${key} = "([^"]*)"`, 'm').exec(block)?.[1];
    if (block.startsWith('[[package]]')) packages.push({ name: field('name'), version: field('version'), source: field('source') });
    else if (block.startsWith('[[patch.unused]]')) unused.push(field('name'));
  }
  return { packages, unused };
}

export function checkPhoneEnginePatches(texts) {
  const problems = [];

  const root = patches(texts.rootManifest, '', problems, FILES.rootManifest);
  const phone = patches(texts.phoneManifest, 'clients/phone-engine', problems, FILES.phoneManifest);
  for (const name of Object.keys(PINNED)) {
    if (!PINNED[name].registry && !root.has(name)) problems.push(`${FILES.rootManifest}: ${name} is not patched`);
  }
  for (const [name, entry] of root) {
    if (DESKTOP_ONLY.test(name)) continue;
    if (!phone.has(name)) problems.push(`${FILES.phoneManifest}: the root's patch of ${name} is missing`);
    else if (phone.get(name) !== entry) problems.push(`${FILES.phoneManifest}: the patch of ${name} differs from the root's`);
  }
  for (const name of phone.keys()) {
    if (!root.has(name)) problems.push(`${FILES.phoneManifest}: patches ${name}, which the root does not`);
  }

  for (const key of ['rootLock', 'phoneLock']) {
    const { packages, unused } = lockPackages(texts[key]);
    for (const [name, want] of Object.entries(PINNED)) {
      const got = packages.filter((p) => p.name === name);
      if (got.length !== 1 || got[0].version !== want.version) {
        const seen = got.map((p) => p.version).join(', ') || 'none';
        problems.push(`${FILES[key]}: ${name} must resolve to ${want.version} alone, found ${seen}`);
        continue;
      }
      if (want.registry ? !CRATES_IO.includes(got[0].source) : got[0].source !== undefined) {
        problems.push(`${FILES[key]}: ${name} must come from ${want.registry ? 'crates.io' : 'core/vendor, not ' + got[0].source}`);
      }
    }
    for (const name of unused.filter((n) => n in PINNED)) problems.push(`${FILES[key]}: the patch of ${name} is unused`);
  }

  const rootPackages = lockPackages(texts.rootLock).packages;
  const rootVersions = new Set(rootPackages.map((p) => `${p.name} ${p.version}`));
  const rootNames = new Set(rootPackages.map((p) => p.name));
  for (const { name, version } of lockPackages(texts.phoneLock).packages) {
    if (rootVersions.has(`${name} ${version}`) || (PHONE_ONLY.has(name) && !rootNames.has(name))) continue;
    problems.push(`${FILES.phoneLock}: ${name} ${version} is not in the root's lock (cargo update -p ${name}@${version} --precise <the root's>)`);
  }

  for (const [file, text] of Object.entries(texts.cargoConfigs)) {
    for (const line of text.split('\n')) {
      if (/^\s*(\[+\s*)?["']?(patch|source|paths)["']?\s*[.\]=]/.test(line)) {
        problems.push(`${file}: a Cargo configuration may not patch or replace a source: ${line.trim()}`);
      }
    }
  }

  const build = PINNED['webrtc-sys-build'].version;
  const table = /^\[build-dependencies\.webrtc-sys-build\]\n((?:(?!\[).*\n)*)/m.exec(texts.vendorManifest)?.[1] ?? '';
  if (!new RegExp(`^version = "=${build.replaceAll('.', '\\.')}"$`, 'm').test(table)) {
    problems.push(`${FILES.vendorManifest}: webrtc-sys-build must be pinned "=${build}"`);
  }
  if (/^WEBRTC_SYS_BUILD_VERSION=(\S+)$/m.exec(texts.fetchScript)?.[1] !== build) {
    problems.push(`${FILES.fetchScript}: WEBRTC_SYS_BUILD_VERSION must be ${build}`);
  }
  return problems;
}

export function read(root) {
  const text = (file) => readFileSync(join(root, file), 'utf8').replaceAll('\r\n', '\n');
  const texts = Object.fromEntries(Object.entries(FILES).map(([key, file]) => [key, text(file)]));
  texts.cargoConfigs = Object.fromEntries(CARGO_CONFIGS.filter((file) => existsSync(join(root, file))).map((file) => [file, text(file)]));
  return texts;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = process.argv[2] ?? join(dirname(fileURLToPath(import.meta.url)), '..');
  const problems = checkPhoneEnginePatches(read(root));
  for (const problem of problems) console.error(problem);
  if (problems.length > 0) process.exit(1);
  console.log('phone-engine patches and libwebrtc pin: as the root');
}
