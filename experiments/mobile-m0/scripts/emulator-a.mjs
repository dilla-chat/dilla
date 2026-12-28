#!/usr/bin/env node
// Spike a on the emulator: installs the app, puts the seeded store into its private folder, has it open the store in 20
// processes, read the pages and make a group, and fetches what it wrote. The emulator's timings are no phone's:
// record.mjs refuses them for a1 and a2, and the row it prints is a4's.
// Before: build-android.sh x86_64, m0gradle :spike:assembleMeasure, the store in $M0_OUT/state/seed-a, and an emulator that has booted.
// M0_SERIAL=emulator-<port> names it. It has no default: the app is removed there and installed anew.
// Writes $M0_OUT/state/a-android-emulator.json, and each of its measurements beside it (….a1.json, ….a4.json).
// The emulator is left running, the app with the store and its key is removed.
// Usage: M0_SERIAL=emulator-<port> emulator-a.mjs     (source env.sh first)
// Exit: 0 done, 1 a step failed, 2 usage.
import { spawnSync } from 'node:child_process';
import { closeSync, existsSync, openSync, readFileSync, writeFileSync } from 'node:fs';
import { loadavg } from 'node:os';
import { fileURLToPath } from 'node:url';

const { M0_OUT, M0_SERIAL } = process.env;
if (!M0_OUT || !/^emulator-\d+$/.test(M0_SERIAL ?? '') || process.argv.length !== 2) {
  console.error('usage: M0_SERIAL=emulator-<port> emulator-a.mjs   (source env.sh first)');
  process.exit(2);
}
const APP = 'chat.dilla.m0';
const OPENS = 20;
const PAGES = 249; // 200 of the big channel, and one of each other group
const apk = `${M0_OUT}/gradle/spike/outputs/apk/measure/spike-measure.apk`;
const seed = `${M0_OUT}/state/seed-a`;
const json = `${M0_OUT}/state/a-android-emulator.json`;
const script = name => fileURLToPath(new URL(name, import.meta.url));

function fail(text) {
  console.error(`emulator-a: ${text}`);
  process.exit(1);
}

// Runs a program and answers its output; a failure ends the script with `what`, never with the command's own arguments.
function run(what, program, args, options = {}) {
  const done = spawnSync(program, args, { encoding: 'utf8', maxBuffer: 1 << 26, stdio: ['ignore', 'pipe', 'pipe'], ...options });
  if (done.status !== 0) fail(`${what}: exit ${done.status ?? done.signal} ${done.stderr ?? ''}`.trim());
  return done.stdout.trim();
}
const adb = (what, ...args) => run(what, 'adb', ['-s', M0_SERIAL, ...args]);
const shell = (what, command) => adb(what, 'shell', command);
const asApp = command => `run-as ${APP} sh -c '${command}'`;
const sleep = ms => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
const load = () => loadavg()[0].toFixed(2);
const guestLoad = () => Number(shell('load', 'cat /proc/loadavg').split(' ')[0]);

// The file goes in over adb's own stream: nothing of it lies outside the app's folder, whose files only the app reads.
function putStore(name) {
  const file = openSync(`${seed}/${name}`);
  run(`put ${name}`, 'adb', ['-s', M0_SERIAL, 'shell', '-T', asApp(`umask 077; mkdir -p files/store; cat > files/store/${name}`)],
    { stdio: [file, 'pipe', 'pipe'] });
  closeSync(file);
  const here = run('sha256sum', 'sha256sum', [`${seed}/${name}`]).split(' ')[0];
  if (shell('sha256sum', asApp(`sha256sum files/store/${name}`)).split(' ')[0] !== here) fail(`${name} did not arrive whole`);
}

// Null until the app wrote its first result.
function result() {
  const text = shell('read the result', asApp('cat files/measure.json 2>/dev/null || true'));
  return text ? JSON.parse(text) : null;
}

let starts = 0;
function start(what, seconds) {
  shell('stop the app', `am force-stop ${APP}`);
  shell('start the app', `am start -W -n ${APP}/.MeasureActivity --es run ${what}`);
  starts += 1;
  for (const end = Date.now() + seconds * 1000; Date.now() < end; sleep(200)) {
    const r = result();
    if (r?.error) fail(`${what}: ${r.error}`);
    if (r?.starts === starts) return r;
  }
  return fail(`${what}: no answer after ${seconds} s`);
}

function line(name, times) {
  const sorted = [...times].sort((a, b) => a - b);
  const rank = percent => sorted[Math.ceil((sorted.length * percent) / 100) - 1].toFixed(2);
  console.log(`${name}: n ${times.length}, maximum ${rank(100)}, median ${rank(50)}, 95th percentile ${rank(95)}`);
}

for (const needed of [apk, `${seed}/store.db`, `${seed}/store.json`]) if (!existsSync(needed)) fail(`missing: ${needed}`);
if (shell('getprop', 'getprop sys.boot_completed') !== '1') fail(`${M0_SERIAL} has not booted`);
spawnSync('adb', ['-s', M0_SERIAL, 'uninstall', APP]); // Fails when it is not installed.
adb('install', 'install', apk);
for (const name of ['store.db', 'store.json']) putStore(name);
// A dark or locked screen would stop the activity, and a stopped app gets less of the processor.
shell('wake', 'input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard; svc power stayon true');
// Android goes on working for minutes after its first boot.
for (const end = Date.now() + 300_000; guestLoad() > 1 && Date.now() < end;) sleep(5000);

const before = { host: load(), guest: guestLoad() };
for (let i = 0; i < OPENS; i++) start('open', 60);
start('pages', 300);
const after = { host: load(), guest: guestLoad() };
const report = start('selftest', 60);
sleep(1000); // The app writes its result before it shows it.
const shot = run('shot.sh', script('./shot.sh'), ['task-4', 'selftest']);
shell('stop the app', `am force-stop ${APP}`);
adb('uninstall', 'uninstall', APP);

if (report.device !== 'android-emulator' || report.simulator !== true) fail('the app did not see that this is an emulator');
if (new Set(report.open_pids).size !== OPENS) fail('the opens were not 20 processes');
if (report.pages !== PAGES) fail(`${report.pages} pages, not ${PAGES}`);
report.load = { before, after };
writeFileSync(json, `${JSON.stringify(report, null, 2)}\n`);
const path = id => json.replace(/\.json$/, `.${id}.json`);
for (const one of report.measurements) writeFileSync(path(one.id), `${JSON.stringify(one, null, 2)}\n`);

console.log(`${report.model}, ${report.system}, build ${report.app_build}`);
console.log(`load average, host / emulator: before ${before.host} / ${before.guest}, after ${after.host} / ${after.guest}`);
line('open_ms', report.open_ms);
line('page_ms', report.page_ms);
console.log(`open_again_ms: ${report.open_again_ms.toFixed(2)}, rss_mb: ${report.rss_mb.toFixed(1)}`);
const { created, joined, read_back: readBack } = report.selftest;
console.log(`created ${created}, joined ${joined}, read_back ${readBack}`);
console.log(shot);
if (created !== 1 || joined !== 1 || readBack !== 2) fail('the group round is not 1, 1, 2');
console.log(run('record.mjs', process.execPath, [script('./record.mjs'), path('a4')]));
