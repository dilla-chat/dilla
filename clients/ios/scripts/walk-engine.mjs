#!/usr/bin/env node
// The app's walk on the real engine, against the phones' walk host (clients/phone-engine/WALK.md), on the simulator.
// This computer talks to the host's control listener; the simulator reaches only its public address. What a person types goes to a
// file of mode 600 in a folder of mode 700, which the test is pointed at (TEST_RUNNER_WALK_SECRETS) and which is removed at the end.
// The authenticator code is fetched last, after the build, just before the test types it. A device that joins later holds nothing from
// before it, so the other side writes first once the test says the phone is added (a file beside the secrets), and answers once the
// phone's message has reached it.
// Usage: walk-engine.mjs <walk-host binary> <simulator name> <derived data folder> [voice]
//   DILLA_TESTHOST and DILLA_CORE_WASI as WALK.md says; PHONE_ENGINE_OUT as for generate.sh. Run from clients/ios.
//   The walk host needs call-peer beside it (or DILLA_CALL_PEER): build both in one step, as WALK.md does,
//   `cargo build --features voice --example walk-host --example call-peer` in clients/phone-engine.
//   voice: the lounge walk instead (join, bob speaking, his level, mute and unmute, leave). Its engine is a test build with the silent
//   audio host (build-ios.sh with PHONE_ENGINE_FEATURES=voice,testing, into a PHONE_ENGINE_OUT of its own), checked here; the project
//   is generated for it, and generated again for PHONE_ENGINE_SHIPPED_OUT (the engine it was on before) when the walk ends.
// Exit: the test's, 2 usage or a missing part, 1 the host did not start.
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';

const [hostBinary, simulator, derived, mode] = process.argv.slice(2);
if (!hostBinary || !simulator || !derived || (mode !== undefined && mode !== 'voice')) {
  console.error('usage: walk-engine.mjs <walk-host binary> <simulator name> <derived data folder> [voice]');
  process.exit(2);
}
const voice = mode === 'voice';
const peer = process.env.DILLA_CALL_PEER ?? join(dirname(hostBinary), 'call-peer');
if (!existsSync(peer)) {
  console.error(`walk-engine: no call-peer at ${peer}: build it with the walk host (cargo build --features voice --example walk-host --example call-peer)`);
  process.exit(2);
}
// The lounge walk's engine: a test build, with the silent audio host (clients/phone-engine/src/silent_audio.rs).
const regenerate = (out) => spawnSync('sh', ['scripts/generate.sh'], { stdio: 'inherit', env: { ...process.env, PHONE_ENGINE_OUT: out } }).status === 0;
if (voice) {
  const lib = join(process.env.PHONE_ENGINE_OUT ?? '', 'slices', 'aarch64-apple-ios-sim', 'libphone_engine.a');
  // By what nm lists: it exits non-zero on members of the archive with no symbols of their own.
  const nm = spawnSync('nm', ['-g', lib], { encoding: 'utf8', maxBuffer: 1 << 30 });
  if (!nm.stdout?.includes('dilla_testing_build_silent_audio')) {
    console.error(`walk-engine: the voice walk needs PHONE_ENGINE_OUT to be a test build with the silent audio host; ${lib} is not one`);
    process.exit(2);
  }
  if (!process.env.PHONE_ENGINE_SHIPPED_OUT) {
    console.error('walk-engine: the voice walk needs PHONE_ENGINE_SHIPPED_OUT, the engine to generate the project for again afterwards');
    process.exit(2);
  }
  if (!regenerate(process.env.PHONE_ENGINE_OUT)) process.exit(2);
  process.on('exit', () => regenerate(process.env.PHONE_ENGINE_SHIPPED_OUT));
}

const host = spawn(hostBinary, [], { stdio: ['pipe', 'pipe', 'inherit'] });
const stopHost = () => host.exitCode === null && host.kill('SIGTERM');
process.on('exit', stopHost);
const first = await new Promise((resolve) => {
  createInterface({ input: host.stdout }).once('line', resolve);
  host.once('exit', () => resolve(null));
});
if (!first) {
  console.error('walk-engine: the walk host did not start');
  process.exit(1);
}
const { control } = JSON.parse(first);

async function ask(path, body) {
  const answer = await fetch(control + path, body ? { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) } : {});
  if (!answer.ok) throw new Error(`walk-engine: ${path} answered ${answer.status}`);
  return answer.json();
}

function run(args, env = process.env) {
  return new Promise((resolve) => spawn('xcodebuild', args, { stdio: 'inherit', env }).once('exit', (code) => resolve(code ?? 1)));
}

const project = ['-project', 'App/Dilla.xcodeproj', '-scheme', 'Dilla', '-destination', `platform=iOS Simulator,name=${simulator}`, '-derivedDataPath', derived,
  'CODE_SIGN_IDENTITY=-', 'CODE_SIGNING_REQUIRED=NO'];
const only = `-only-testing:WalkUITests/WalkUITests/${voice ? 'testOnTheEngineALoungeCallIsJoinedMutedAndLeft' : 'testOnTheEngineAPhoneIsAddedToAnAccountOnATestHost'}`;
const folder = mkdtempSync(join(tmpdir(), 'dilla-walk-'));
const file = join(folder, 'walk.json');
let code = 1;
try {
  if ((code = await run([...project, 'build-for-testing'])) !== 0) process.exit(code);
  const ada = await ask('/ada');
  const ids = await ask('/ids');
  const { code: totp } = await ask('/code');
  writeFileSync(file, JSON.stringify({ ...ada, code: totp, serverName: ids.serverName, channelName: ids.channelName, peerName: ids.peerName, voiceName: ids.voiceName }), { mode: 0o600 });

  // The other side writes once the phone is added, in the channel and the DM, and answers once in each, when the phone's message has
  // reached it.
  let wrote = false;
  const answered = { channel: false, dm: false };
  const answering = setInterval(async () => {
    if (!wrote && existsSync(file + '.added')) {
      wrote = true;
      await ask('/send', { where: 'channel', text: 'who is in tonight' });
      await ask('/send', { where: 'dm', text: 'a word to you' });
    }
    if (!wrote || (answered.channel && answered.dm)) return;
    const { messages } = await ask('/received').catch(() => ({ messages: [] }));
    for (const [where, heard, answer] of [['channel', 'count me in', 'see you there'], ['dm', 'on my way', 'got it']]) {
      if (answered[where] || !messages.some((m) => m.where === where && m.text === heard)) continue;
      answered[where] = true;
      await ask('/send', { where, text: answer });
    }
  }, 500);
  code = await run([...project, 'test-without-building', only], { ...process.env, TEST_RUNNER_WALK_SECRETS: file });
  clearInterval(answering);
} finally {
  rmSync(folder, { recursive: true, force: true });
  stopHost();
}
process.exit(code);
