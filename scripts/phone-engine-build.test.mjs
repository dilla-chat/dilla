import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';

// The helpers of the phone engine's builds (build-android.sh, build-ios.sh): the guard on the shipped build's features, the
// list a kept libwebrtc folder is compared with, and the helper that keeps or fetches that folder.
const here = dirname(fileURLToPath(import.meta.url));
const dir = mkdtempSync(join(tmpdir(), 'dilla-engine-build-'));
after(() => rmSync(dir, { recursive: true, force: true }));
const has = (tool) => spawnSync('sh', ['-c', `command -v ${tool}`]).status === 0;
const skip = has('cargo') ? false : 'needs cargo';

let n = 0;
const write = (path, body) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, body); };
/** A workspace of path crates shaped as the phones' one: phone-engine over dilla's crates, with their test features. */
function workspace() {
  const root = join(dir, `w${++n}`);
  const crate = (name, rest) => {
    write(join(root, name, 'Cargo.toml'), `[package]\nname = "${name}"\nversion = "0.0.0"\nedition = "2024"\n${rest}`);
    write(join(root, name, 'src', 'lib.rs'), '');
  };
  write(join(root, 'Cargo.toml'), '[workspace]\nresolver = "3"\nmembers = ["phone-engine", "dilla-client", "dilla-media", "dilla-call-session", "webrtc-sys"]\n');
  crate('dilla-client', '[features]\ntesting = []\ntesting-host = ["testing"]\n');
  crate('webrtc-sys', '[features]\ndilla-test-frames = []\n');
  crate('dilla-media', '[features]\ntesting = []\n[dependencies]\nwebrtc-sys = { path = "../webrtc-sys" }\n');
  crate('dilla-call-session', `[features]
sounds = ["dilla-client/testing"]
test-hooks = []
testing = ["dilla-media/testing"]
[dependencies]
dilla-client = { path = "../dilla-client" }
dilla-media = { path = "../dilla-media" }
`);
  // As in the real one: the tests turn the test host on through a dev-dependency, which no shipped build has.
  crate('phone-engine', `[features]
voice = ["dep:dilla-call-session", "dep:dilla-media", "dep:webrtc-sys"]
testing = ["dilla-call-session?/test-hooks", "dilla-call-session?/testing", "dilla-media?/testing", "webrtc-sys?/dilla-test-frames"]
factory-probe = ["voice"]
leak = ["voice", "dilla-call-session/sounds"]
host = ["dilla-client/testing-host"]
hooks = ["voice", "dilla-call-session/test-hooks"]
recording = ["voice", "dilla-media/testing"]
frames = ["voice", "webrtc-sys/dilla-test-frames"]
[dependencies]
dilla-client = { path = "../dilla-client" }
dilla-call-session = { path = "../dilla-call-session", optional = true }
dilla-media = { path = "../dilla-media", optional = true }
webrtc-sys = { path = "../webrtc-sys", optional = true }
[dev-dependencies]
dilla-client = { path = "../dilla-client", features = ["testing-host"] }
`);
  const lock = spawnSync('cargo', ['generate-lockfile', '--offline', '--manifest-path', join(root, 'Cargo.toml')], { encoding: 'utf8' });
  assert.equal(lock.status, 0, lock.stderr);
  return join(root, 'phone-engine', 'Cargo.toml');
}
const guard = (manifest, features, ...mode) => spawnSync('bash', [join(here, 'check-engine-features.sh'), manifest, features, 'aarch64-linux-android', ...mode], { encoding: 'utf8' });
/** The guard refuses the build, and names each of `found`. */
function refused(r, ...found) {
  assert.equal(r.status, 1, r.stderr);
  for (const f of found) assert.ok(r.stderr.includes(f), `${f} in ${r.stderr}`);
}

test('a shipped build without test features passes, though the dev-dependency has them', { skip }, () => {
  const r = guard(workspace(), 'voice');
  assert.equal(r.status, 0, r.stderr);
});

test('no features at all (build-ios.sh with PHONE_ENGINE_FEATURES empty) passes', { skip }, () => {
  const r = guard(workspace(), '');
  assert.equal(r.status, 0, r.stderr);
});

test('a shipped build refuses every test feature, through whatever turns it on', { skip }, () => {
  const manifest = workspace();
  for (const [features, ...found] of [
    ['leak', 'dilla-client feature "testing"'],
    ['voice,host', 'dilla-client feature "testing-host"'],
    ['voice,testing', 'phone-engine feature "testing"', 'dilla-call-session feature "testing"', 'dilla-call-session feature "test-hooks"', 'dilla-media feature "testing"', 'webrtc-sys feature "dilla-test-frames"'],
    ['voice,factory-probe', 'phone-engine feature "factory-probe"'],
    ['hooks', 'dilla-call-session feature "test-hooks"'],
    ['recording', 'dilla-media feature "testing"'],
    ['frames', 'webrtc-sys feature "dilla-test-frames"'],
  ]) refused(guard(manifest, features), ...found);
});

test('--probe lets the factory probe through, and nothing else', { skip }, () => {
  const manifest = workspace();
  const r = guard(manifest, 'voice,factory-probe', '--probe');
  assert.equal(r.status, 0, r.stderr);
  refused(guard(manifest, 'voice,factory-probe,testing', '--probe'), 'phone-engine feature "testing"', 'dilla-media feature "testing"');
  refused(guard(manifest, 'voice,factory-probe,hooks', '--probe'), 'dilla-call-session feature "test-hooks"');
  refused(guard(manifest, 'voice,factory-probe,host', '--probe'), 'dilla-client feature "testing-host"');
});

test("--walk lets the engine's testing through, not dilla-client's and not the probe", { skip }, () => {
  const manifest = workspace();
  const r = guard(manifest, 'voice,testing', '--walk');
  assert.equal(r.status, 0, r.stderr);
  refused(guard(manifest, 'voice,testing,host', '--walk'), 'dilla-client feature "testing-host"');
  refused(guard(manifest, 'voice,testing,leak', '--walk'), 'dilla-client feature "testing"');
  refused(guard(manifest, 'voice,testing,factory-probe', '--walk'), 'phone-engine feature "factory-probe"');
});

// CI sets CARGO_TERM_COLOR=always, and cargo then colours the " (*)" after the features of a package it already printed.
test('every mode reads feature names as they are, on a package cargo tree printed before and with colour forced', { skip }, () => {
  const manifest = workspace();
  const colored = (features, ...mode) => spawnSync('bash', [join(here, 'check-engine-features.sh'), manifest, features, 'aarch64-linux-android', ...mode],
    { encoding: 'utf8', env: { ...process.env, CARGO_TERM_COLOR: 'always' } });
  for (const [features, ...mode] of [['voice'], ['voice,factory-probe', '--probe'], ['voice,testing', '--walk']]) {
    const r = colored(features, ...mode);
    assert.equal(r.status, 0, `${features}: ${r.stderr}`);
  }
  const r = colored('voice,testing');
  refused(r, 'dilla-media feature "testing"');
  assert.doesNotMatch(r.stderr, /\(\*\)|\u001b/, 'no annotation in a feature name');
});

test('a mode the guard does not know is a usage error, never a pass', { skip }, () => {
  const manifest = workspace();
  assert.equal(guard(manifest, 'voice', '--release').status, 2);
  assert.equal(guard(manifest, 'voice', '').status, 2);
  assert.equal(guard(manifest, 'voice', '--probe', '--walk').status, 2);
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

test('a file that cannot be hashed fails the list, never an empty digest', () => {
  const folder = join(dir, `unhashed-${++n}`), bin = join(dir, `bin-${++n}`);
  write(join(folder, 'webrtc.ninja'), 'x');
  for (const tool of ['sha256sum', 'shasum']) {
    write(join(bin, tool), '#!/bin/sh\nexit 1\n');
    chmodSync(join(bin, tool), 0o755);
  }
  const r = spawnSync('bash', [join(here, 'tree-manifest.sh'), folder], { encoding: 'utf8', env: { ...process.env, PATH: `${bin}:${process.env.PATH}` } });
  assert.notEqual(r.status, 0, r.stdout);
});

test('build-android.sh runs the guard before it compiles, and keeps libwebrtc by the shared helper', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-android.sh'), 'utf8');
  const at = script.indexOf('check-engine-features.sh" "$here/Cargo.toml" "$features" "$target"');
  assert.ok(at > 0 && at < script.indexOf('nice -n 19 cargo'), 'the guard, before the first compile');
  // The probe's mode only where the probe was asked for.
  assert.match(script, /check_probe=\(\)\nif \[ "\$\{PHONE_ENGINE_PROBE:-\}" = 1 \]; then features=voice,factory-probe; check_probe=\(--probe\); fi/);
  assert.match(script, /webrtc=\$\(bash "\$here\/\.\.\/\.\.\/scripts\/lib\/pinned-libwebrtc\.sh" "\$target" "\$webrtc_root" "\$archive"\)$/m, 'through the helper');
  assert.doesNotMatch(script, /tree-manifest\.sh" |fetch-libwebrtc\.sh" /, 'no copy of the helper\'s logic');
  // macOS's bash 3.2 under set -u fails on an empty array's "${a[@]}".
  assert.doesNotMatch(script, /(?<!\+)"\$\{check_probe\[@\]\}"/);
});

// scripts/lib/pinned-libwebrtc.sh, both phones' way to the reviewed libwebrtc, with a stand-in for fetch-libwebrtc.sh that
// counts its fetches and names the pin it is given: fetched and listed once, kept while the pin and the list hold, fetched
// anew when either does not.
const pinned = (root, fetcher, name = 'ios-simulator-arm64-release', target = 'aarch64-apple-ios-sim') =>
  spawnSync('bash', [join(here, 'lib', 'pinned-libwebrtc.sh'), target, root, name, fetcher], { encoding: 'utf8' });
function fakeFetcher(how = 'good', release = 'ios-simulator-arm64-release') {
  const path = join(dir, `fetch-${++n}.sh`), count = `${path}.runs`, pin = `${path}.pin`;
  writeFileSync(count, '');
  writeFileSync(pin, `archive ${'a'.repeat(64)} webrtc-old\n`);
  write(path, `#!/usr/bin/env bash
set -euo pipefail
[ "$1" != --pin ] || { cat "${pin}"; exit 0; }
echo run >> "${count}"
[ "${how}" != fails ] || { echo 'fetch-libwebrtc: SHA-256 mismatch' >&2; exit 1; }
name=${how === 'elsewhere' ? 'other-release' : release}
mkdir -p "$2/$name/lib" "$2/$name/include" && echo reviewed > "$2/$name/lib/libwebrtc.a" && echo x > "$2/$name/webrtc.ninja"
echo "LK_CUSTOM_WEBRTC=$(cd "$2" && pwd -P)/$name"
`);
  return {
    path,
    runs: () => readFileSync(count, 'utf8').split('\n').filter(Boolean).length,
    bump: () => writeFileSync(pin, `archive ${'b'.repeat(64)} webrtc-new\n`),
  };
}

for (const [phone, target, release] of [
  ['iPhone', 'aarch64-apple-ios-sim', 'ios-simulator-arm64-release'],
  ['Android', 'x86_64-linux-android', 'android-x64-release'],
]) {
  test(`${phone}: a kept libwebrtc of another pin is fetched again, though its list holds`, () => {
    const root = join(dir, `webrtc-${++n}`), fetch = fakeFetcher('good', release);
    const run = () => {
      const r = pinned(root, fetch.path, release, target);
      assert.equal(r.status, 0, r.stderr);
    };
    run();
    assert.match(readFileSync(join(root, `${release}.sha256`), 'utf8'), /^archive a{64} webrtc-old\n/);
    run();
    assert.equal(fetch.runs(), 1, 'kept');
    fetch.bump();
    run();
    assert.equal(fetch.runs(), 2, 'the pin moved: fetched anew');
    assert.match(readFileSync(join(root, `${release}.sha256`), 'utf8'), /^archive b{64} webrtc-new\n/);
    run();
    assert.equal(fetch.runs(), 2, 'kept again');
  });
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

test('build-ios.sh --no-lto (CI\'s) compiles the engine once, and reads the glue from that library; without it, LTO', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-ios.sh'), 'utf8');
  assert.match(script, /^    --no-lto\) profile=phone ;;$/m, 'the flag');
  assert.match(script, /^profile=phone-lto$/m, 'LTO unless asked');
  assert.match(script, /cargo rustc --manifest-path "\$here\/Cargo\.toml" \\\n    --locked --profile "\$profile" --lib --target "\$target" --crate-type staticlib/, 'the slice by the profile');
  assert.match(script, /cp "\$CARGO_TARGET_DIR\/\$target\/\$profile\/libphone_engine\.a"/);
  assert.match(script, /if \[ "\$profile" = phone-lto \]; then\n[^]*?cargo build [^]*?--profile phone --lib[^]*?\nfi\n/, 'the glue\'s own build only under LTO');
  assert.match(script, /built=\$CARGO_TARGET_DIR\/\$\{targets\[0\]\}\/phone\/libphone_engine\.a/, 'a phone build either way');
});

test('build-ios.sh decides voice once, by the tree, for libwebrtc and the app\'s link alike', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-ios.sh'), 'utf8');
  // factory-probe alone turns voice on: a test of the feature list's words would give its link none of libwebrtc's needs.
  assert.doesNotMatch(script, /,voice,/, 'no decision by the words of PHONE_ENGINE_FEATURES');
  assert.equal(script.match(/grep -q '\^webrtc-sys ' <<<"\$tree"/g)?.length, 1, 'one test, by cargo tree');
  assert.match(script, /if \[ "\$with_voice" = 1 \]; then\n    links='\.linkedLibrary\("c\+\+"\)/, 'the link by it');
  assert.match(script, /\[ "\$with_voice" = 1 \] \|\| \{ echo \/nonexistent-no-voice; return 0; \}/, 'libwebrtc by it');
});

test('build-ios.sh links the pinned libwebrtc for every target with voice, and never lets webrtc-sys fetch its own', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-ios.sh'), 'utf8');
  assert.doesNotMatch(script, /\$\{webrtc:\+/, 'no build goes on without LK_CUSTOM_WEBRTC');
  assert.equal(script.match(/env IPHONEOS_DEPLOYMENT_TARGET=18\.0 LK_CUSTOM_WEBRTC="\$webrtc" nice -n 19 cargo/g)?.length, 2, 'both compiles');
  assert.match(script, /pinned-libwebrtc\.sh" "\$1" "\$webrtc_root" "\$name"$/m, 'through the helper');
  // Voice by what the features resolve to, not by their names: any feature that turns voice on links libwebrtc.
  assert.match(script, /cargo tree [^]*?grep -q '\^webrtc-sys '[^]*?webrtc_of\(\) \{\n[^}]*nonexistent-no-voice/);
  assert.doesNotMatch(script, /\*,voice,\*/);
  assert.match(script, /webrtc_root=\$\{PHONE_ENGINE_LIBWEBRTC:-\$CARGO_TARGET_DIR\/libwebrtc\}/);
});

test('build-ios.sh runs the guard for every target before it compiles', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-ios.sh'), 'utf8');
  const loop = script.indexOf('for target in "${targets[@]}"; do\n');
  const at = script.indexOf('check-engine-features.sh" "$here/Cargo.toml" "$wanted" "$target"');
  assert.ok(loop > 0 && at > loop && at < script.indexOf('nice -n 19 cargo'), 'the guard, in the targets\' loop and before the first compile');
  assert.match(script, /check_walk=\(\)\n\[ "\$\{PHONE_ENGINE_WALK:-\}" != 1 \] \|\| check_walk=\(--walk\)/);
});
