#!/usr/bin/env node
// Spike e: registers the push app on a phone, sends it pushes on a fixed schedule, and reads from its log when they came.
// Usage: run-e.mjs --register                                    starts over: a new log, and the phone's push address
//        run-e.mjs --plan <count>x<hours>h|<minutes>m [--show <n>] [--call]   sends; may run with the phone unplugged
//        run-e.mjs --read                                        the last plan's arrivals, e1 and e2 as JSON
//   --show   so many pushes post a notification, none of them among the first ten of a longer plan.
//   --call   the last push is of kind "call".
//   --serial <serial>   the device for adb (default emulator-5582).
// The phone's clock is compared with this computer's at each step where adb reaches it: before and after a run.
// The push address and the signing key stay in $M0_OUT/state, readable by their owner only; neither is ever printed.
// Source env.sh first. Exit: 0 done, 1 it failed or the push service refused, 2 usage.
import { execFileSync } from 'node:child_process';
import { chmodSync, existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { publicPoint, send, signingKey } from './web-push.mjs';

const APP = 'm0.spike.push';
const FILES = `/sdcard/Android/data/${APP}/files`;
const LATE_MS = 60_000;
const QUICK_MS = 5_000;
const ENDS = 20;

// The same plan every time (mulberry32). One push in each equal part of the time, somewhere in it, so that the gaps differ.
export function schedule(plan, show = 0, call = false) {
  const [, count, time, unit] = /^(\d+)x(\d+)([hm])$/.exec(plan) ?? [];
  const n = Number(count);
  const part = Math.floor(Number(time) * (unit === 'h' ? 3_600_000 : 60_000) / n);
  if (!(n > 0) || !(part > 0)) throw new Error(`${plan}: not a plan like 100x3h`);
  let state = 20261225;
  const random = () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const pushes = Array.from({ length: n }, (_, k) => ({
    at: Math.floor((k + random()) * part), kind: call && k === n - 1 ? 'call' : 'push', show: false,
  }));
  const free = pushes.filter((p, k) => p.kind === 'push' && (n <= 10 || k >= 10));
  if (show > free.length) throw new Error(`only ${free.length} pushes of this plan may show`);
  for (let k = 0; k < show; k++) free.splice(Math.floor(random() * free.length), 1)[0].show = true;
  return pushes;
}

export function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const half = sorted.length >> 1;
  return sorted.length % 2 ? sorted[half] : (sorted[half - 1] + sorted[half]) / 2;
}

// What the criteria ask of a run: pushes { i, sentAt, arrivedAt }, all in ms of this computer's clock, arrivedAt null for one
// that never came. That one is late, and in a median it counts with the time from its sending to the reading of the log.
// e2 is null when the first and the last twenty would overlap.
export function judge(pushes, readAt) {
  const sent = [...pushes].sort((a, b) => a.sentAt - b.sentAt || a.i - b.i);
  const took = sent.map(p => (p.arrivedAt ?? readAt) - p.sentAt);
  const e1 = sent.filter((p, k) => p.arrivedAt !== null && took[k] <= LATE_MS).length;
  if (sent.length < 2 * ENDS) return { e1, first: null, last: null, e2: null };
  const first = median(took.slice(0, ENDS));
  const last = median(took.slice(-ENDS));
  return { e1, first, last, e2: first < QUICK_MS && last < QUICK_MS ? 1 : last / first };
}

const state = name => {
  if (!process.env.M0_OUT) throw new Error('M0_OUT is not set: source scripts/env.sh first');
  return join(process.env.M0_OUT, 'state', name);
};
const wait = ms => new Promise(done => setTimeout(done, ms));

function device(serial) {
  // What adb says on stderr is dropped, and an error of it is told without its output.
  const adb = (...args) => {
    try {
      return execFileSync('adb', ['-s', serial, ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], timeout: 20_000 });
    } catch {
      throw new Error(`adb ${args[0]} failed on ${serial}`);
    }
  };
  return {
    adb,
    reachable() { try { return adb('get-state').trim() === 'device'; } catch { return false; } },
    // The phone's clock minus this computer's, in ms: the reading with the shortest way there and back, of five.
    clock() {
      const tries = Array.from({ length: 5 }, () => {
        const before = Date.now();
        const phone = Number(adb('shell', 'date +%s%3N'));
        const after = Date.now();
        if (!Number.isFinite(phone)) throw new Error('the phone does not tell its time in ms');
        return { offset: Math.round(phone - (before + after) / 2), way: after - before };
      });
      return tries.sort((a, b) => a.way - b.way)[0];
    },
    read(name) { return adb('exec-out', `cat ${FILES}/${name} 2>/dev/null || true`); },
    remove(name) { adb('shell', `rm -f ${FILES}/${name}`); },
  };
}

// The sends so far: { pushes: [{ i, run, sentAt, kind, show, status }], clocks: [{ run, offset, way }] }.
const readSends = () => (existsSync(state('e-sends.json')) ? JSON.parse(readFileSync(state('e-sends.json'), 'utf8')) : { pushes: [], clocks: [] });
const writeSends = sends => writeFileSync(state('e-sends.json'), JSON.stringify(sends), { mode: 0o600 });

// JSON.parse quotes what it cannot read, and this must not be quoted.
function parseAddress(text) {
  try { return JSON.parse(text); } catch { throw new Error('the push address cannot be read'); }
}

// Takes the address the app wrote off the phone. Answers whether there was one.
function takeAddress(phone) {
  const text = phone.read('address.json');
  if (!text.trim()) return false;
  const { endpoint, p256dh, auth } = parseAddress(text);
  writeFileSync(state('e-address.json'), JSON.stringify({ endpoint, p256dh, auth }), { mode: 0o600 });
  chmodSync(state('e-address.json'), 0o600);
  phone.remove('address.json');
  return true;
}

async function register(phone) {
  for (const name of ['e-sends.json', 'e-address.json']) rmSync(state(name), { force: true });
  for (const name of ['arrivals.csv', 'address.json', 'registration.txt']) phone.remove(name);
  phone.adb('shell', `am start -n ${APP}/chat.dilla.m0.push.RegisterActivity --es vapid ${publicPoint(signingKey())}`);
  for (const end = Date.now() + 60_000; Date.now() < end; await wait(1000)) {
    if (takeAddress(phone)) return console.log('registered');
    const said = phone.read('registration.txt').trim();
    if (said) throw new Error(`not registered: ${said}`);
  }
  throw new Error('not registered: no answer within 60 s');
}

async function sendPlan(phone, pushes) {
  const sends = readSends();
  const run = 1 + Math.max(0, ...sends.pushes.map(p => p.run));
  if (phone.reachable()) {
    takeAddress(phone); // the service may have given a new one
    sends.clocks.push({ run, ...phone.clock() });
  } else {
    console.error('adb does not reach the phone: its clock is not compared before this run');
  }
  const address = parseAddress(readFileSync(state('e-address.json'), 'utf8'));
  const start = Date.now();
  for (const { at, kind, show } of pushes) {
    await wait(start + at - Date.now());
    const i = sends.pushes.length;
    const push = { i, run, sentAt: Date.now(), kind, show, status: null };
    sends.pushes.push(push);
    try {
      push.status = await send({ ...address, body: JSON.stringify({ i, kind, show }) });
    } catch (e) {
      console.error(e.message);
    }
    writeSends(sends);
    console.log(`${new Date().toISOString()} push ${i} ${kind}${show ? ' to show' : ''}: ${push.status ?? 'no answer'}`);
    // Too many at once and a fault of the service pass; any other refusal stays one.
    if (push.status >= 300 && push.status < 500 && push.status !== 429) throw new Error(`the push service refused: ${push.status}`);
  }
}

function readRun(phone) {
  const sends = readSends();
  const run = Math.max(...sends.pushes.map(p => p.run));
  sends.clocks.push({ run, ...phone.clock() });
  writeSends(sends);
  const readAt = Date.now();
  const clocks = sends.clocks.filter(c => c.run === run).map(c => c.offset);
  const offset = (clocks[0] + clocks.at(-1)) / 2;
  const lines = phone.read('arrivals.csv').split('\n').filter(Boolean).map(line => {
    const [i, at, idle, bucket, what] = line.split(',');
    return { i: Number(i), at: Number(at), idle: idle === 'true', bucket, what };
  });
  const pushes = sends.pushes.filter(p => p.run === run).map(p => {
    const came = lines.find(l => l.i === p.i && l.what === p.kind);
    return { ...p, arrivedAt: came ? came.at - offset : null, idle: came?.idle, bucket: came?.bucket };
  });
  const came = pushes.filter(p => p.arrivedAt !== null);
  const took = came.map(p => p.arrivedAt - p.sentAt);
  const tally = values => values.reduce((all, v) => ({ ...all, [v]: (all[v] ?? 0) + 1 }), {});
  console.log(JSON.stringify({
    sent: pushes.length, statuses: tally(pushes.map(p => p.status)), arrived: came.length, in_deep_sleep: came.filter(p => p.idle).length,
    buckets: tally(came.map(p => p.bucket)), clock_offsets_ms: clocks,
    took_ms: came.length ? { fastest: Math.min(...took), median: median(took), slowest: Math.max(...took) } : null,
    calls: lines.filter(l => l.what.startsWith('call-') && pushes.some(p => p.i === l.i)).map(l => l.what),
    ...judge(pushes, readAt),
  }, null, 2));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  let options;
  let pushes;
  try {
    options = parseArgs({ options: {
      register: { type: 'boolean' }, plan: { type: 'string' }, read: { type: 'boolean' },
      show: { type: 'string', default: '0' }, call: { type: 'boolean' }, serial: { type: 'string', default: 'emulator-5582' },
    } }).values;
    if ([options.register, options.plan, options.read].filter(Boolean).length !== 1) throw new Error('one of --register, --plan, --read');
    if (!/^\d+$/.test(options.show)) throw new Error('--show takes a count');
    if (options.plan) pushes = schedule(options.plan, Number(options.show), options.call);
  } catch (e) {
    console.error(`run-e: ${e.message}`);
    process.exit(2);
  }
  try {
    const phone = device(options.serial);
    if (options.register) await register(phone);
    else if (options.plan) await sendPlan(phone, pushes);
    else readRun(phone);
  } catch (e) {
    console.error(`run-e: ${e.message}`);
    process.exit(1);
  }
}
