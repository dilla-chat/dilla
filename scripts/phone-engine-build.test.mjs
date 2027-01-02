import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';

// The two helpers of clients/phone-engine/build-android.sh: the guard on the shipped build's features, and the list a
// kept libwebrtc folder is compared with.
const here = dirname(fileURLToPath(import.meta.url));
const dir = mkdtempSync(join(tmpdir(), 'dilla-engine-build-'));
after(() => rmSync(dir, { recursive: true, force: true }));
const has = (tool) => spawnSync('sh', ['-c', `command -v ${tool}`]).status === 0;
const skip = has('cargo') ? false : 'needs cargo';

let n = 0;
const write = (path, body) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, body); };
/** A workspace of path crates shaped as the phones' one: phone-engine over dilla-client and a driver crate. */
function workspace() {
  const root = join(dir, `w${++n}`);
  const crate = (name, rest) => {
    write(join(root, name, 'Cargo.toml'), `[package]\nname = "${name}"\nversion = "0.0.0"\nedition = "2024"\n${rest}`);
    write(join(root, name, 'src', 'lib.rs'), '');
  };
  write(join(root, 'Cargo.toml'), '[workspace]\nresolver = "3"\nmembers = ["phone-engine", "dilla-client", "driver"]\n');
  crate('dilla-client', '[features]\ntesting = []\ntesting-host = ["testing"]\n');
  crate('driver', '[features]\nsounds = ["dilla-client/testing"]\n[dependencies]\ndilla-client = { path = "../dilla-client" }\n');
  // As in the real one: the tests turn the test host on through a dev-dependency, which no shipped build has.
  crate('phone-engine', `[features]
voice = ["dep:driver"]
leak = ["voice", "driver/sounds"]
host = ["dilla-client/testing-host"]
[dependencies]
dilla-client = { path = "../dilla-client" }
driver = { path = "../driver", optional = true }
[dev-dependencies]
dilla-client = { path = "../dilla-client", features = ["testing-host"] }
`);
  const lock = spawnSync('cargo', ['generate-lockfile', '--offline', '--manifest-path', join(root, 'Cargo.toml')], { encoding: 'utf8' });
  assert.equal(lock.status, 0, lock.stderr);
  return join(root, 'phone-engine', 'Cargo.toml');
}
const guard = (manifest, features) => spawnSync('bash', [join(here, 'check-engine-features.sh'), manifest, features, 'aarch64-linux-android'], { encoding: 'utf8' });

test('a shipped build without dilla-client\'s test features passes, though the dev-dependency has them', { skip }, () => {
  const r = guard(workspace(), 'voice');
  assert.equal(r.status, 0, r.stderr);
});

test('no features at all (build-ios.sh with PHONE_ENGINE_FEATURES empty) passes', { skip }, () => {
  const r = guard(workspace(), '');
  assert.equal(r.status, 0, r.stderr);
});

test('a feature that turns on dilla-client/testing through another crate fails', { skip }, () => {
  const r = guard(workspace(), 'leak');
  assert.equal(r.status, 1);
  assert.match(r.stderr, /dilla-client feature "testing"/);
});

test('a feature that turns on dilla-client/testing-host fails', { skip }, () => {
  const r = guard(workspace(), 'voice,host');
  assert.equal(r.status, 1);
  assert.match(r.stderr, /dilla-client feature "testing-host"/);
});

test('a graph the guard cannot read is a tool error, never a pass', { skip }, () => {
  assert.equal(guard(workspace(), 'no-such-feature').status, 2);
  assert.equal(guard(join(dir, 'absent', 'Cargo.toml'), 'voice').status, 2);
});

const manifest = (folder) => {
  const r = spawnSync('bash', [join(here, 'tree-manifest.sh'), folder], { encoding: 'utf8' });
  assert.equal(r.status, 0, r.stderr);
  return r.stdout;
};

test('the list of a folder changes with a file changed, added or gone, an added symlink and an added empty folder', () => {
  const folder = join(dir, 'kept');
  write(join(folder, 'lib', 'libwebrtc.a'), 'reviewed');
  write(join(folder, 'webrtc.ninja'), 'x');
  const before = manifest(folder);
  assert.equal(manifest(folder), before);
  const changes = (what, make, undo) => {
    make();
    assert.notEqual(manifest(folder), before, what);
    undo();
    assert.equal(manifest(folder), before, `${what}, undone`);
  };
  const added = join(folder, 'added');
  const rm = () => rmSync(added, { recursive: true, force: true });
  changes('a changed file', () => write(join(folder, 'webrtc.ninja'), 'y'), () => write(join(folder, 'webrtc.ninja'), 'x'));
  changes('an added file', () => write(added, ''), rm);
  changes('an added symlink', () => symlinkSync('/etc/hostname', added), rm);
  changes('an added empty folder', () => mkdirSync(added), rm);
  symlinkSync('lib', added);
  const linked = manifest(folder);
  rm();
  symlinkSync('webrtc.ninja', added);
  assert.notEqual(manifest(folder), linked, 'a symlink pointed elsewhere');
  rm();
  assert.notEqual(spawnSync('bash', [join(here, 'tree-manifest.sh'), join(dir, 'absent')]).status, 0);
});

test('build-android.sh runs the guard before it compiles, and keeps libwebrtc by the list', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-android.sh'), 'utf8');
  const at = script.indexOf('check-engine-features.sh" "$here/Cargo.toml" "$features" "$target"');
  assert.ok(at > 0 && at < script.indexOf('nice -n 19 cargo'), 'the guard, before the first compile');
  assert.equal(script.match(/tree-manifest\.sh" "\$webrtc"/g)?.length, 2, 'the list written and compared');
});

// scripts/lib/pinned-libwebrtc.sh, build-ios.sh's way to the reviewed libwebrtc, with a stand-in for fetch-libwebrtc.sh that
// counts its runs: fetched and listed once, kept while the list holds, fetched anew when it does not.
const pinned = (root, fetcher, name = 'ios-simulator-arm64-release') =>
  spawnSync('bash', [join(here, 'lib', 'pinned-libwebrtc.sh'), 'aarch64-apple-ios-sim', root, name, fetcher], { encoding: 'utf8' });
function fakeFetcher(how = 'good') {
  const path = join(dir, `fetch-${++n}.sh`), count = `${path}.runs`;
  writeFileSync(count, '');
  write(path, `#!/usr/bin/env bash
set -euo pipefail
echo run >> "${count}"
[ "${how}" != fails ] || { echo 'fetch-libwebrtc: SHA-256 mismatch' >&2; exit 1; }
name=${how === 'elsewhere' ? 'other-release' : 'ios-simulator-arm64-release'}
mkdir -p "$2/$name/lib" "$2/$name/include" && echo reviewed > "$2/$name/lib/libwebrtc.a" && echo x > "$2/$name/webrtc.ninja"
echo "LK_CUSTOM_WEBRTC=$(cd "$2" && pwd -P)/$name"
`);
  return { path, runs: () => readFileSync(count, 'utf8').split('\n').filter(Boolean).length };
}

test('the pinned libwebrtc is fetched once, kept while its list holds, and fetched anew when it changed', () => {
  const root = join(dir, `webrtc-${++n}`), fetch = fakeFetcher();
  const first = pinned(root, fetch.path);
  assert.equal(first.status, 0, first.stderr);
  const folder = join(root, 'ios-simulator-arm64-release');
  assert.equal(first.stdout.trim().replace(/^.*\//, ''), 'ios-simulator-arm64-release');
  assert.equal(fetch.runs(), 1, 'fetched');
  assert.equal(pinned(root, fetch.path).status, 0);
  assert.equal(fetch.runs(), 1, 'kept');
  write(join(folder, 'lib', 'libwebrtc.a'), 'not reviewed');
  const changed = pinned(root, fetch.path);
  assert.equal(changed.status, 0, changed.stderr);
  assert.equal(fetch.runs(), 2, 'a changed file: fetched anew');
  assert.equal(readFileSync(join(folder, 'lib', 'libwebrtc.a'), 'utf8'), 'reviewed\n');
  rmSync(`${folder}.sha256`);
  assert.equal(pinned(root, fetch.path).status, 0);
  assert.equal(fetch.runs(), 3, 'a folder without its list (fetched by hand, or by CI before): fetched anew');
});

test('a failed fetch, or one that unpacks elsewhere, builds nothing on an unchecked libwebrtc', () => {
  for (const how of ['fails', 'elsewhere']) {
    const root = join(dir, `webrtc-${++n}`), fetch = fakeFetcher(how);
    const out = pinned(root, fetch.path);
    assert.notEqual(out.status, 0, how);
    assert.equal(out.stdout, '', `${how}: no folder named`);
    assert.equal(existsSync(join(root, 'ios-simulator-arm64-release.sha256')), false, `${how}: no list kept`);
  }
});

test('build-ios.sh links the pinned libwebrtc for every target with voice, and never lets webrtc-sys fetch its own', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-ios.sh'), 'utf8');
  assert.doesNotMatch(script, /\$\{webrtc:\+/, 'no build goes on without LK_CUSTOM_WEBRTC');
  assert.equal(script.match(/env IPHONEOS_DEPLOYMENT_TARGET=18\.0 LK_CUSTOM_WEBRTC="\$webrtc" nice -n 19 cargo/g)?.length, 2, 'both compiles');
  assert.match(script, /pinned-libwebrtc\.sh" "\$1" "\$webrtc_root" "\$name"$/m, 'through the helper');
  assert.match(script, /\*,voice,\*\)/, 'with voice');
  assert.match(script, /webrtc_root=\$\{PHONE_ENGINE_LIBWEBRTC:-\$CARGO_TARGET_DIR\/libwebrtc\}/);
});

test('build-ios.sh runs the guard for every target before it compiles', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-ios.sh'), 'utf8');
  const loop = script.indexOf('for target in "${targets[@]}"; do\n');
  const at = script.indexOf('check-engine-features.sh" "$here/Cargo.toml" "$wanted" "$target"');
  assert.ok(loop > 0 && at > loop && at < script.indexOf('nice -n 19 cargo'), 'the guard, in the targets\' loop and before the first compile');
});
