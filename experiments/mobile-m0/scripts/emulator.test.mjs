// Which emulator the scripts go to, and emulator.sh with stubs for adb, avdmanager and the emulator, in a home of their own: nothing real is started or asked.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const scripts = dirname(fileURLToPath(import.meta.url));

// A port nobody has: 5582 may be a real emulator's while the tests run.
const freePort = () => new Promise(done => {
  const server = createServer().listen(0, '127.0.0.1', () => {
    const { port } = server.address();
    server.close(() => done(port));
  });
});

// Runs `emulator.sh start` with `keygen` as the body of `adb keygen <file>`. The stub emulator says that it was started,
// then runs `emulator`; adb says that Android has booted if `booted`.
async function start(t, keygen, emulator = 'exit 0', booted = true) {
  const dir = mkdtempSync(join(tmpdir(), 'm0-emulator-'));
  t.after(() => rmSync(dir, { recursive: true }));
  const program = (path, body) => {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), `#!/bin/bash\n${body}\n`);
    chmodSync(join(dir, path), 0o755);
  };
  const text = readFileSync(join(scripts, 'emulator.sh'), 'utf8');
  assert.match(text, /^port=5582$/m);
  program('emulator.sh', text.replace(/^port=5582$/m, `port=${await freePort()}`));
  writeFileSync(join(dir, 'env.sh'), `export ANDROID_HOME='${dir}/sdk' ANDROID_USER_HOME='${dir}/user' ANDROID_AVD_HOME='${dir}/avd'
export PATH='${dir}/bin':"$PATH"\n`);
  program('bin/adb', `if [ "$1" = keygen ]; then key=$2; ${keygen}; elif [ "$3" = shell ]; then echo ${booted ? 1 : ''}; fi`);
  program('sdk/emulator/emulator', `touch '${dir}/started'; ${emulator}`);
  mkdirSync(join(dir, 'avd/m0.avd'), { recursive: true });
  mkdirSync(join(dir, 'home/.android'), { recursive: true });
  for (const name of ['adbkey', 'adbkey.pub']) writeFileSync(join(dir, 'home/.android', name), `the owner's ${name}`);
  const { status, stderr } = spawnSync(join(dir, 'emulator.sh'), ['start'], { env: { ...process.env, HOME: join(dir, 'home') }, encoding: 'utf8', timeout: 20_000 });
  return { status, stderr, started: existsSync(join(dir, 'started')) };
}

// Somebody's own emulator may be running. adb is a stub that says it was asked.
test('no script picks a device by itself', t => {
  const dir = mkdtempSync(join(tmpdir(), 'm0-serial-'));
  t.after(() => rmSync(dir, { recursive: true }));
  writeFileSync(join(dir, 'adb'), `#!/bin/bash\ntouch '${dir}/asked'\n`, { mode: 0o755 });
  const env = { ...process.env, PATH: `${dir}:${process.env.PATH}`, M0_OUT: dir, CARGO_TARGET_DIR: dir };
  delete env.M0_SERIAL;
  for (const [script, ...args] of [
    ['emulator-a.mjs'], ['run-e.mjs', '--read'], ['shot.sh', 'task', 'name'], ['check-b.mjs', '--client', 'android-emulator'],
  ]) {
    const done = spawnSync(script.endsWith('.sh') ? 'bash' : process.execPath, [join(scripts, script), ...args], { env, encoding: 'utf8', timeout: 20_000 });
    assert.match(done.stderr, /M0_SERIAL/, script);
    assert.equal(done.status, 2, script);
  }
  assert.equal(existsSync(join(dir, 'asked')), false);
});

const OWN = 'echo own >"$key"; echo own-public >"$key.pub"';
for (const [name, keygen] of [
  ['fails', 'exit 1'],
  ['makes nothing', 'true'],
  ['makes an empty key', ': >"$key"; echo own-public >"$key.pub"'],
  ['makes an empty public key', 'echo own >"$key"; : >"$key.pub"'],
  ['copies the key in ~/.android', 'cp "$HOME/.android/adbkey" "$key"; echo own-public >"$key.pub"'],
]) {
  test(`no emulator starts when keygen ${name}`, async t => {
    const { status, started } = await start(t, keygen);
    assert.equal(started, false);
    assert.equal(status, 1);
  });
}

test('with a key of its own the emulator starts', async t => {
  const { status, stderr, started } = await start(t, OWN, 'sleep 3');
  assert.equal(started, true);
  assert.equal(status, 0, stderr);
});

test('an emulator that ends at once is an error', async t => {
  const { status, stderr } = await start(t, OWN, 'exit 0', false);
  assert.equal(status, 1);
  assert.match(stderr, /ended while starting/);
});
