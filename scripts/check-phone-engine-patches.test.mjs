import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { checkPhoneEnginePatches, FILES, PINNED, read } from './check-phone-engine-patches.mjs';

const texts = read(join(dirname(fileURLToPath(import.meta.url)), '..'));

const edit = (key, from, to) => {
  assert.match(texts[key], from, `${key} no longer holds ${from}`);
  return checkPhoneEnginePatches({ ...texts, [key]: texts[key].replace(from, to) });
};
const found = (problems, pattern) => assert.ok(problems.some((p) => pattern.test(p)), `${pattern} not in:\n${problems.join('\n')}`);

test('the repository passes', () => {
  assert.deepEqual(checkPhoneEnginePatches(texts), []);
});

// The phone manifest as it was before it took the media patches, and its lock without the media crates.
test('a phone manifest without the media patches fails', () => {
  const problems = checkPhoneEnginePatches({
    ...texts,
    phoneManifest: texts.phoneManifest.replace(/^(webrtc-sys|libwebrtc|livekit|cpal) = \{.*\n/gm, ''),
    phoneLock: texts.phoneLock.replace(/\[\[package\]\]\nname = "(webrtc-sys-build|webrtc-sys|libwebrtc|livekit|cpal)"[^]*?\n\n/g, ''),
  });
  for (const name of ['webrtc-sys', 'libwebrtc', 'livekit', 'cpal']) found(problems, new RegExp(`patch of ${name} is missing`));
  for (const name of Object.keys(PINNED)) found(problems, new RegExp(`phone-engine/Cargo.lock: ${name} must resolve`));
});

test('a lock on webrtc-sys-build 0.3.22 fails, in either workspace', () => {
  const from = /name = "webrtc-sys-build"\nversion = "0\.3\.21"/;
  for (const key of ['rootLock', 'phoneLock']) {
    found(edit(key, from, 'name = "webrtc-sys-build"\nversion = "0.3.22"'), /webrtc-sys-build must resolve to 0\.3\.21 alone, found 0\.3\.22/);
  }
});

test('webrtc-sys-build from any other registry fails', () => {
  const source = /(name = "webrtc-sys-build"\nversion = "0\.3\.21"\nsource = )"[^"]*"/;
  for (const other of ['registry+https://example.com/index', 'registry+https://github.com/rust-lang/crates.io-index-fork', 'git+https://github.com/livekit/rust-sdks']) {
    for (const key of ['rootLock', 'phoneLock']) found(edit(key, source, `$1"${other}"`), /webrtc-sys-build must come from crates\.io/);
  }
  assert.deepEqual(edit('phoneLock', source, '$1"sparse+https://index.crates.io/"'), []);
});

// Dependabot bumps the root's lock only.
test('a root bump the phone lock did not follow fails', () => {
  found(edit('rootLock', /name = "zbus"\nversion = "5\.19\.3"/, 'name = "zbus"\nversion = "5.19.4"'), /zbus 5\.19\.3 is not in the root's lock/);
  found(edit('phoneLock', /$/, '\n[[package]]\nname = "not-in-root"\nversion = "1.0.0"\n'), /not-in-root 1\.0\.0 is not in the root's lock/);
  found(edit('rootLock', /$/, '\n[[package]]\nname = "uniffi"\nversion = "0.99.0"\n'), /uniffi 0\.33\.0 is not in the root's lock/);
});

test('a dotted patch key outside a table fails', () => {
  for (const line of ['patch.crates-io.serde = { path = "x" }', 'patch = { crates-io = { serde = { path = "x" } } }', '"patch".crates-io.serde.path = "x"', 'replace."serde:1.0.0" = { path = "x" }']) {
    found(checkPhoneEnginePatches({ ...texts, phoneManifest: `${line}\n${texts.phoneManifest}` }), /only \[patch\.crates-io\] may patch/);
  }
  found(edit('phoneManifest', /\[patch\.crates-io\]\n/, '["patch".crates-io.serde]\npath = "x"\n$&'), /only \[patch\.crates-io\] may patch/);
});

test('a Cargo configuration that patches or replaces a source fails', () => {
  for (const file of ['.cargo/config.toml', 'clients/phone-engine/.cargo/config']) {
    for (const text of ['[patch.crates-io]\n', '[source.crates-io]\nreplace-with = "x"\n', 'source.crates-io.replace-with = "x"\n', 'patch.crates-io.serde.path = "x"\n', 'paths = ["x"]\n']) {
      found(checkPhoneEnginePatches({ ...texts, cargoConfigs: { [file]: `# a comment\n${text}` } }), /may not patch or replace a source/);
    }
  }
});

test('the Cargo configurations of both workspaces are read', () => {
  const dir = mkdtempSync(join(tmpdir(), 'dilla-phone-patches-'));
  try {
    for (const file of [...Object.values(FILES), '.cargo/config.toml', 'clients/phone-engine/.cargo/config']) {
      mkdirSync(dirname(join(dir, file)), { recursive: true });
      writeFileSync(join(dir, file), file);
    }
    assert.deepEqual(Object.keys(read(dir).cargoConfigs), ['.cargo/config.toml', 'clients/phone-engine/.cargo/config']);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a patched crate from the registry, a second version and an unused patch each fail', () => {
  found(
    edit('phoneLock', /name = "livekit"\nversion = "0\.11\.0"\n/, '$&source = "registry+https://github.com/rust-lang/crates.io-index"\n'),
    /livekit must come from core\/vendor/,
  );
  found(edit('phoneLock', /$/, '\n[[package]]\nname = "cpal"\nversion = "0.18.1"\n'), /cpal must resolve to 0\.18\.2 alone/);
  found(edit('phoneLock', /$/, '\n[[patch.unused]]\nname = "libwebrtc"\nversion = "0.4.1"\n'), /patch of libwebrtc is unused/);
});

test('a patch that differs, one the root lacks, and one the root gains each fail', () => {
  found(edit('phoneManifest', /path = "\.\.\/\.\.\/core\/vendor\/cpal"/, 'path = "../../core/vendor/cpal-2"'), /patch of cpal differs/);
  found(edit('phoneManifest', /(openmls = \{.*rev = ")e0/, '$1f0'), /patch of openmls differs/);
  found(edit('phoneManifest', /\[patch\.crates-io\]\n/, '$&serde = { path = "x" }\n'), /patches serde, which the root does not/);
  found(edit('rootManifest', /\[patch\.crates-io\]\n/, '$&serde = { path = "x" }\n'), /the root's patch of serde is missing/);
});

test('a patch the check cannot read, or in another table, fails', () => {
  found(edit('phoneManifest', /\[patch\.crates-io\]\n/, '[patch.crates-io.serde]\npath = "x"\n$&'), /only \[patch\.crates-io\] may patch/);
  found(edit('phoneManifest', /\[patch\.crates-io\]\n/, '$&serde.path = "x"\n'), /cannot read/);
});

test('a loose webrtc-sys-build requirement and another fetch pin fail', () => {
  found(edit('vendorManifest', /version = "=0\.3\.21"/, 'version = "0.3.21"'), /must be pinned "=0\.3\.21"/);
  found(edit('fetchScript', /^WEBRTC_SYS_BUILD_VERSION=0\.3\.21$/m, 'WEBRTC_SYS_BUILD_VERSION=0.3.22'), /WEBRTC_SYS_BUILD_VERSION must be 0\.3\.21/);
});
