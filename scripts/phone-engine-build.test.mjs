import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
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

test('build-android.sh runs the guard before it compiles, and keeps libwebrtc by the list', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-android.sh'), 'utf8');
  const at = script.indexOf('check-engine-features.sh" "$here/Cargo.toml" "$features" "$target"');
  assert.ok(at > 0 && at < script.indexOf('nice -n 19 cargo'), 'the guard, before the first compile');
  // The probe's mode only where the probe was asked for.
  assert.match(script, /check_probe=\(\)\nif \[ "\$\{PHONE_ENGINE_PROBE:-\}" = 1 \]; then features=voice,factory-probe; check_probe=\(--probe\); fi/);
  assert.equal(script.match(/tree-manifest\.sh" "\$webrtc"/g)?.length, 2, 'the list written and compared');
});

test('build-ios.sh runs the guard for every target before it compiles', () => {
  const script = readFileSync(join(here, '..', 'clients', 'phone-engine', 'build-ios.sh'), 'utf8');
  const loop = script.indexOf('for target in "${targets[@]}"; do\n');
  const at = script.indexOf('check-engine-features.sh" "$here/Cargo.toml" "$wanted" "$target"');
  assert.ok(loop > 0 && at > loop && at < script.indexOf('nice -n 19 cargo'), 'the guard, in the targets\' loop and before the first compile');
  assert.match(script, /check_walk=\(\)\n\[ "\$\{PHONE_ENGINE_WALK:-\}" != 1 \] \|\| check_walk=\(--walk\)/);
});
