#!/usr/bin/env node
// The Kotlin client in our emulator, as a program check-b.mjs can talk to: it takes the check's JSON lines and has ClientActivity
// do what they say. An intent carries the operation's name and nothing else. The secrets, the question's id and count go into the
// app's private folder, over adb's own stream, and the answer comes back the same way.
// Before: build-android.sh x86_64, m0gradle :spike:assembleMeasure, an emulator that has booted.
// M0_SERIAL=emulator-<port> names it. It has no default: the app is removed there and installed anew, and another emulator may
// be somebody's.
// The first start installs the app anew and the later ones find it with its data. When stdin closes the app is removed.
// M0_TLS=1 puts TLS before the host (tls-front.mjs), and the app must be built with its certificate: -Pm0.tls.
// Usage: emulator-b.mjs --secrets <file> --data <dir>     (source env.sh first)
// Exit: 0 stdin closed, 1 a step failed, 2 usage.
import { execFile, spawn } from 'node:child_process';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';

const APP = 'chat.dilla.m0';
const PORT = 18443; // check-b.mjs's own
const TLS_PORT = 18444;

// What a program answers, or a throw that names `what` and no argument.
const run = (what, program, args, input) => new Promise((done, failed) => {
  const child = execFile(program, args, { maxBuffer: 1 << 26 }, (error, out) => (error ? failed(new Error(`${what} failed`)) : done(out.trim())));
  child.stdin.on('error', () => {});
  child.stdin.end(input ?? '');
});
const serial = () => {
  if (!/^emulator-\d+$/.test(process.env.M0_SERIAL ?? '')) throw new Error('M0_SERIAL names no emulator');
  return process.env.M0_SERIAL;
};
const adb = async (what, ...args) => run(what, 'adb', ['-s', serial(), ...args]);
const asApp = command => `run-as ${APP} sh -c '${command}'`;
const put = async (name, text) => run(`put ${name}`, 'adb', ['-s', serial(), 'shell', '-T', asApp(`umask 077; mkdir -p files; cat > files/${name}`)], text);

// SIGKILL to every process of the app.
export const killApp = () => adb('stop the app', 'shell', `am force-stop ${APP}`);
export const appLives = async () => (await adb('look for the app', 'shell', `pidof ${APP} || echo none`)) !== 'none';
export async function aboutEmulator() {
  const of = name => adb('getprop', 'shell', `getprop ${name}`);
  // What is installed says itself which commit it was built from, and as what. `measure` is release code that is debuggable.
  const installed = /versionName=([0-9a-f]+\+?)-(\w+)/.exec(await adb('look at the app', 'shell', `dumpsys package ${APP}`));
  if (!installed) throw new Error('the app names no build');
  const [, commit, type] = installed;
  return {
    model: `${await of('ro.product.manufacturer')} ${await of('ro.product.model')}`,
    system: `Android ${await of('ro.build.version.release')} (API ${await of('ro.build.version.sdk')}), ${await of('ro.product.cpu.abi')}`,
    simulator: true, build: type === 'measure' ? 'release' : 'debug', app_build: `${commit}, type ${type}`,
  };
}

export async function install(secrets) {
  await adb('uninstall', 'uninstall', APP).catch(() => {}); // It fails when there is none.
  await adb('install', 'install', join(process.env.M0_OUT, 'gradle/spike/outputs/apk/measure/spike-measure.apk'));
  const port = process.env.M0_TLS ? TLS_PORT : PORT;
  await adb('reverse', 'reverse', `tcp:${port}`, `tcp:${port}`);
  const given = JSON.parse(secrets);
  if (process.env.M0_TLS) given.server = `https://localhost:${TLS_PORT}`;
  await put('phone.json', JSON.stringify(given));
  // A dark or locked screen would stop the activity, and a stopped app gets less of the processor.
  await adb('wake', 'shell', 'input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard; svc power stayon true');
}

export async function remove() {
  await killApp();
  await adb('uninstall', 'uninstall', APP);
  await adb('reverse', 'reverse', '--remove', `tcp:${process.env.M0_TLS ? TLS_PORT : PORT}`);
}

// Has the app do `op`, and answers its JSON.
export async function ask({ id, op, n }, activity = 'ClientActivity') {
  if (!/^[a-z_]{1,20}$/.test(op)) return { id, op: 'unknown', ok: false, code: 'E_BAD_OP' };
  await put('asked.json', JSON.stringify({ id, n: n ?? 1 }));
  await adb('start the app', 'shell', `run-as ${APP} rm -f files/answer.json; am start -W -n ${APP}/.${activity} --es op ${op}`);
  for (;;) {
    const answer = await adb('read the answer', 'shell', asApp('cat files/answer.json 2>/dev/null || true'));
    if (answer) return JSON.parse(answer);
    if (!await appLives()) return { id, op, ok: false, code: 'E_ENDED' };
    await sleep(100);
  }
}

async function main([, secrets, , data]) {
  let front;
  if (process.env.M0_TLS) front = spawn(process.execPath, [fileURLToPath(new URL('./tls-front.mjs', import.meta.url)), String(TLS_PORT), String(PORT)], { stdio: ['ignore', 'ignore', 'inherit'] });
  const installed = join(data, 'installed');
  if (!existsSync(installed)) {
    await install(readFileSync(secrets, 'utf8'));
    writeFileSync(installed, '');
  }
  const shots = new Set();
  const shot = async name => {
    if (shots.has(name)) return;
    shots.add(name);
    await sleep(500); // The app writes its answer before it shows it.
    await run('shot.sh', fileURLToPath(new URL('./shot.sh', import.meta.url)), ['task-8', name]);
  };
  for await (const line of createInterface({ input: process.stdin })) {
    const answer = await ask(JSON.parse(line));
    if (answer.ok && answer.op === 'sign_in') await shot('first-sign-in');
    if (answer.entries?.length === 6) await shot('first-messages');
    console.log(JSON.stringify(answer));
  }
  await remove();
  front?.kill();
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  if (args.length !== 4 || args[0] !== '--secrets' || args[2] !== '--data' || !process.env.M0_OUT) {
    console.error('usage: emulator-b.mjs --secrets <file> --data <dir>   (source env.sh first)');
    process.exit(2);
  }
  await main(args).catch(e => {
    console.error(`emulator-b: ${e.message}`);
    process.exit(1);
  });
  process.exit(0);
}
