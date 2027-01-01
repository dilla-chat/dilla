import assert from 'node:assert/strict';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { checkPhoneEnginePatches, PINNED, read } from './check-phone-engine-patches.mjs';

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
