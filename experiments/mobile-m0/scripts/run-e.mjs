#!/usr/bin/env node
// Spike e: registers the push app on a phone, sends it pushes on a fixed schedule, and reads from its log when they came.
// Usage, on the evening of the measurement:
//   run-e.mjs --register                     starts over: a new log, a new push address, the first comparison of the clocks.
//                                            Refuses while the phone does not allow notifications and the microphone: the app asks
//                                            for both on its screen, so answer there and run this once more
//   run-e.mjs --plan 100x3h --show 5         run 1: e1 and e2. The phone may be unplugged; this computer must stay awake
//   run-e.mjs --plan 1x1m --call             run 2, from the same sleep: e3, one push of kind "call"
//   run-e.mjs --plan 100x3h --show 5 --urgency normal    another evening, only when e1 or e2 is NO-GO: the second try
//   run-e.mjs --read [--run <n>]             with the phone plugged in again: every run since --register, or one, as JSON.
//                                            Writes state/e-run<n>.e1.json and .e2.json, which record.mjs makes the rows of
// Options:
//   --plan <count>x<hours>h|<minutes>m, sent on a fixed schedule
//   --show <n>          so many pushes post a notification, none of them among the first ten of a longer plan
//   --call              the last push is of kind "call"
//   --urgency <word>    high (the default) or normal; a call is always sent as high
//   --serial <serial>   the device for adb, as `adb devices` lists it; or M0_SERIAL. One of the two is needed: no device is the default
// The phone's clock is compared with this computer's at each step where adb reaches it. A run gets e1 and e2 only when that
// was done before and after it and differs by a second at most, and when all it planned was sent.
// The push address and the signing key stay in $M0_OUT/state, readable by their owner only; neither is ever printed.
// Source env.sh first. Exit: 0 done, 1 it failed or the push service refused, 2 usage.
import { execFileSync } from 'node:child_process';
import { randomInt } from 'node:crypto';
import { chmodSync, existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { criteria } from './check-results.mjs';
export { NoAnswer };
import { NoAnswer, publicPoint, send, signingKey } from './web-push.mjs';

const APP = 'm0.spike.push';
const FILES = `/sdcard/Android/data/${APP}/files`;
const LATE_MS = 60_000;
const QUICK_MS = 5_000;
const ENDS = 20;
const CLOCK_MS = 1_000; // more than this between the clocks' two comparisons, or before its own sending, cannot be
const UNSENT = 0.05; // of a run's pushes; above it the run says more about the sender than about the phone
const RETRY_MS = 10_000;
const E2_LIMIT = criteria.find(c => c.id === 'e2').limit;
const E1_COUNT = criteria.find(c => c.id === 'e1').min_n;

// The same plan every time (mulberry32). One push in each equal part of the time, somewhere in it, so that the gaps differ.
export function schedule(plan, show = 0, call = false, urgency = 'high') {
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
    at: Math.floor((k + random()) * part), show: false,
    ...(call && k === n - 1 ? { kind: 'call', urgency: 'high' } : { kind: 'push', urgency }),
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
// that never came. That one is late, and endlessly so in a median. A run shorter than its plan answers null for both.
// A push with `accepted: false` never reached the push service and says nothing about the phone. With one such there is no e1,
// which the criterion wants of exactly 100; e2 stands while none of the first and last twenty is one; with more than 5 of 100
// such, both are null.
// e2 is also null when there is nothing to compare: the median of the first twenty never came, or they and the last twenty would
// overlap. It is Infinity, and NO-GO, when only that of the last never came. A result row needs a number then: e2AtLeast
// counts the lost ones as if they came when the log was read, and is null while that is too soon to be over the limit.
export function judge(pushes, readAt, planned = pushes.length) {
  const nothing = { e1: null, first: null, last: null, e2: null, e2AtLeast: null };
  const taken = pushes.filter(p => p.accepted !== false).length;
  if (!taken || pushes.length < planned || tooFew(pushes.length, taken)) return nothing;
  const sent = [...pushes].sort((a, b) => a.sentAt - b.sentAt || a.i - b.i);
  const took = sent.map(p => (p.arrivedAt === null ? Infinity : p.arrivedAt - p.sentAt));
  const e1 = taken === sent.length ? took.filter(ms => ms <= LATE_MS).length : null;
  if (sent.length < 2 * ENDS || !wholeEnds(sent)) return { ...nothing, e1 };
  const first = median(took.slice(0, ENDS));
  const last = median(took.slice(-ENDS));
  if (first === Infinity) return { ...nothing, e1, first, last };
  if (last === Infinity) {
    const atLeast = median(sent.slice(-ENDS).map(p => (p.arrivedAt ?? readAt) - p.sentAt)) / first;
    return { e1, first, last, e2: Infinity, e2AtLeast: atLeast > E2_LIMIT ? atLeast : null };
  }
  return { e1, first, last, e2: first < QUICK_MS && last < QUICK_MS ? 1 : last / first, e2AtLeast: null };
}

const wholeEnds = sent => [...sent.slice(0, ENDS), ...sent.slice(-ENDS)].every(p => p.accepted !== false);
const tooFew = (sent, accepted) => sent - accepted > sent * UNSENT;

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
        return { at: after, offset: Math.round(phone - (before + after) / 2), way: after - before };
      });
      return tries.sort((a, b) => a.way - b.way)[0];
    },
    read(name) { return adb('exec-out', `cat ${FILES}/${name} 2>/dev/null || true`); },
    // The app makes its log when it registers, so a missing one is a fault and not an evening without a push.
    log() { try { return adb('shell', `cat ${FILES}/arrivals.csv`); } catch { throw new Error("the phone's log cannot be read"); } },
    // What the app may not do and must: the phone's owner is asked for both at the registration.
    refusals() {
      const leave = adb('shell', `dumpsys package ${APP} | grep 'granted=' || true`);
      const shown = adb('shell', `dumpsys notification | grep 'AppSettings: ${APP} ' || true`);
      return [
        ...(/POST_NOTIFICATIONS: granted=false/.test(leave) || /importance=NONE/.test(shown) ? ['notifications are not allowed'] : []),
        ...(!/RECORD_AUDIO: granted=true/.test(leave) ? ['the microphone is not allowed']
          : /RECORD_AUDIO: .*ONE_TIME/.test(leave) ? ['the microphone is allowed for this one time only'] : []),
      ];
    },
    // What record.mjs wants to know of the device. The build is named by the installed APK's own digest, because the app says
    // nothing of ours to the push service, not even a commit.
    facts() {
      const props = ['ro.product.manufacturer', 'ro.product.model', 'ro.build.version.release', 'ro.build.version.sdk', 'ro.product.cpu.abi', 'ro.boot.qemu'];
      const said = adb('shell', [
        ...props.map(name => `echo "$(getprop ${name})"`),
        `sha256sum $(pm path ${APP} | sed s/package://) | cut -c1-64`,
        `dumpsys package ${APP} | grep -c 'Flags=.*DEBUGGABLE' || true`,
      ].join('; '));
      const [maker, name, release, api, abi, qemu, digest, debuggable] = said.split('\n').map(line => line.trim());
      return {
        device: qemu === '1' ? 'android-emulator' : 'android-phone', model: `${maker} ${name}`, simulator: qemu === '1',
        system: `Android ${release} (API ${api}), ${abi}`, build: debuggable === '0' ? 'release' : 'debug',
        app_build: `apk ${digest.slice(0, 12)}`,
      };
    },
    remove(name) { adb('shell', `rm -f ${FILES}/${name}`); },
  };
}

// Since the registration: { registration, runs: [{ run, plan, planned, urgency }], clocks: [{ at, offset, way }],
// pushes: [{ i, run, sentAt, kind, show, status, tries }] }. `registration` is a random number that goes with every push and into
// the phone's log, because the indexes start at 0 each time and a push may come an hour late.
function readSends() {
  if (!existsSync(state('e-sends.json'))) return { runs: [], pushes: [], clocks: [] };
  return JSON.parse(readFileSync(state('e-sends.json'), 'utf8'));
}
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
  phone.adb('shell', `am start -n ${APP}/.RegisterActivity --es vapid ${publicPoint(signingKey())}`);
  for (const end = Date.now() + 60_000; Date.now() < end; await wait(1000)) {
    if (takeAddress(phone)) {
      const refusals = phone.refusals();
      if (refusals.length) throw new Error(`not ready: ${refusals.join(', and ')}. Allow it on the phone, then run --register again`);
      writeSends({ registration: randomInt(1, 2 ** 31), runs: [], pushes: [], clocks: [phone.clock()] });
      return console.log('registered');
    }
    const said = phone.read('registration.txt').trim();
    if (said) throw new Error(`not registered: ${said}`);
  }
  throw new Error('not registered: no answer within 60 s');
}

async function sendPlan(phone, pushes, plan, urgency) {
  const sends = readSends();
  if (phone.reachable()) {
    takeAddress(phone); // the service may have given a new one
    sends.clocks.push(phone.clock());
  }
  if (!sends.registration || !existsSync(state('e-address.json'))) throw new Error('not registered yet');
  const address = parseAddress(readFileSync(state('e-address.json'), 'utf8'));
  const run = sends.runs.length + 1;
  sends.runs.push({ run, plan, planned: pushes.length, urgency });
  console.error(`run ${run}`);
  const start = Date.now();
  for (const [k, { at, kind, show, urgency: how }] of pushes.entries()) {
    await wait(start + at - Date.now());
    const i = sends.pushes.length;
    const push = { i, run, kind, show };
    sends.pushes.push(push);
    const body = bodyOf(sends.registration, { i, kind, show });
    const until = start + (pushes[k + 1]?.at ?? at + 60_000);
    try {
      await attempt(push, () => send({ ...address, urgency: how, body }), until);
    } finally {
      writeSends(sends);
    }
    console.log(`${new Date().toISOString()} push ${i} ${kind}${show ? ' to show' : ''}: ${push.status ?? 'no answer'}`);
    if (GONE.includes(push.status)) throw new Error(`the push address is gone: ${push.status}`);
    if (ours(push.status)) throw new Error(`the push service refused: ${push.status}`);
  }
}

export const bodyOf = (registration, { i, kind, show }) => JSON.stringify({ r: registration, i, kind, show });

const GONE = [404, 410];
const accepted = status => status >= 200 && status < 300;
// Whether the next push would be refused as well: a wrong request, or an address that is gone. Too many at once, a fault of the
// service and no answer pass.
const ours = status => status >= 300 && status < 500 && status !== 429;

// Sends one push, again after a pause while the service did not take it and the next one is not due. `push` gets the time of the
// last try, its status (null for no answer) and the count of tries.
export async function attempt(push, post, until, pause = RETRY_MS) {
  for (push.tries = 1; ; push.tries++) {
    push.sentAt = Date.now();
    push.status = null;
    try {
      push.status = await post();
    } catch (e) {
      if (!(e instanceof NoAnswer)) throw e;
      console.error(e.message);
    }
    if (accepted(push.status) || ours(push.status) || Date.now() + pause >= until) return;
    await wait(pause);
  }
}

// The difference of the clocks during a run: the mean of the last comparison before it and the first after it.
function clockDuring(clocks, pushes) {
  const before = clocks.filter(c => c.at <= pushes[0].sentAt).at(-1);
  const after = clocks.find(c => c.at >= pushes.at(-1).sentAt);
  return { before: before?.offset ?? null, after: after?.offset ?? null, compared: Boolean(before && after),
    offset: ((before ?? after).offset + (after ?? before).offset) / 2 };
}

const tally = values => values.reduce((all, v) => ({ ...all, [v]: (all[v] ?? 0) + 1 }), {});
const words = ms => (ms === Infinity ? 'never came' : ms);

function report({ run, plan, planned, urgency }, sends, lines, readAt) {
  const own = sends.pushes.filter(p => p.run === run);
  if (!own.length) return { run, plan, planned, urgency, sent: 0, e1: null, e2: null, why: 'nothing was sent' };
  const { before, after, compared, offset } = clockDuring(sends.clocks, own);
  const steady = compared && Math.abs(after - before) <= CLOCK_MS;
  const mine = lines.filter(l => l.r === sends.registration);
  const early = (l, p) => l.at - offset < p.sentAt - CLOCK_MS;
  const of = p => mine.filter(l => l.i === p.i && l.what === p.kind);
  const pushes = own.map(p => {
    const came = of(p).find(l => !early(l, p));
    return {
      ...p, accepted: accepted(p.status), arrivedAt: came ? came.at - offset : null, idle: came?.idle, bucket: came?.bucket,
    };
  });
  const taken = pushes.filter(p => p.accepted).length;
  const came = pushes.filter(p => p.accepted && p.arrivedAt !== null);
  const took = came.map(p => p.arrivedAt - p.sentAt);
  const { e1, first, last, e2, e2AtLeast } = compared && steady ? judge(pushes, readAt, planned) : { e1: null, e2: null };
  return {
    run, plan, planned, urgency, sent: own.length, statuses: tally(own.map(p => p.status ?? 'no answer')),
    accepted: taken, not_accepted: own.length - taken, arrived: came.length,
    in_deep_sleep: came.filter(p => p.idle).length, buckets: tally(came.map(p => p.bucket)),
    lines_before_their_sending: own.reduce((n, p) => n + of(p).filter(l => early(l, p)).length, 0),
    lines_of_another_registration: lines.length - mine.length,
    clock_offsets_ms: [before, after],
    took_ms: came.length ? { fastest: Math.min(...took), median: median(took), slowest: Math.max(...took) } : null,
    what_android_said: mine.filter(l => /^(call|microphone)-/.test(l.what) && own.some(p => p.i === l.i)).map(l => l.what),
    e1: taken < planned ? `no verdict, ${taken} of ${planned} accepted; the criterion wants ${E1_COUNT}` : e1,
    median_first_20_ms: words(first), median_last_20_ms: words(last),
    e2: e2 === Infinity ? 'NO-GO: the median of the last 20 never came' : e2,
    measured: { e1: e1 ?? null, e2: (e2 === Infinity ? e2AtLeast : e2) ?? null },
    ...(e2 === Infinity && { e2_at_least: e2AtLeast ?? 'read the log again later' }),
    why: !compared ? 'no verdict: the clocks were not compared before and after the run'
      : !steady ? 'no verdict: a clock moved by more than a second during the run'
      : own.length < planned ? `no verdict: the run stopped after ${own.length} of ${planned}`
      : tooFew(own.length, taken) ? `no verdict: the sender could not send ${own.length - taken} of ${own.length}`
      : !wholeEnds(pushes) ? 'no verdict for e2: the service did not take all of the first and last 20' : undefined,
  };
}

function read(phone, wanted) {
  const sends = readSends();
  const runs = sends.runs.filter(r => wanted === undefined || r.run === wanted);
  if (!runs.length) throw new Error(sends.runs.length ? `there is no run ${wanted}` : 'nothing was sent since the registration');
  sends.clocks.push(phone.clock());
  const readAt = Date.now();
  const lines = phone.log().split('\n').filter(Boolean).map(line => {
    const [r, i, at, idle, bucket, what] = line.split(',');
    return { r: Number(r), i: Number(i), at: Number(at), idle: idle === 'true', bucket, what };
  });
  writeSends(sends);
  const said = phone.read('registration.txt').trim();
  if (phone.read('address.json').trim()) console.error('the phone was given a new push address since the last step');
  if (said) console.error(`the app was told since the registration: ${said}`);
  const facts = phone.facts();
  const reports = runs.map(r => report(r, sends, lines, readAt)).map(({ measured, ...shown }) => {
    for (const [id, number] of Object.entries(measured ?? { e1: null, e2: null })) {
      const { unit } = criteria.find(c => c.id === id);
      const one = { id, unit, ...facts, measured: number, n: shown.accepted ?? 0 };
      writeFileSync(state(`e-run${shown.run}.${id}.json`), `${JSON.stringify(one, null, 2)}\n`, { mode: 0o600 });
    }
    return shown;
  });
  console.log(JSON.stringify(reports, null, 2));
}

// A system error's own text holds the full path of the file.
const told = e => (e.syscall ? `${e.code} at ${e.syscall}` : e.message);

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  let options;
  let pushes;
  try {
    options = parseArgs({ options: {
      register: { type: 'boolean' }, plan: { type: 'string' }, read: { type: 'boolean' },
      show: { type: 'string', default: '0' }, call: { type: 'boolean' }, run: { type: 'string' },
      urgency: { type: 'string', default: 'high' }, serial: { type: 'string', default: process.env.M0_SERIAL },
    } }).values;
    if ([options.register, options.plan, options.read].filter(Boolean).length !== 1) throw new Error('one of --register, --plan, --read');
    if (!/^[^\s-]\S*$/.test(options.serial ?? '')) throw new Error('--serial or M0_SERIAL names the device');
    if (!/^\d+$/.test(options.show)) throw new Error('--show takes a count');
    if (!['high', 'normal'].includes(options.urgency)) throw new Error('--urgency is high or normal');
    if (options.run !== undefined && !(options.read && /^\d+$/.test(options.run))) throw new Error('--run takes a number, with --read');
    if (options.plan) pushes = schedule(options.plan, Number(options.show), options.call, options.urgency);
  } catch (e) {
    console.error(`run-e: ${e.message}`);
    process.exit(2);
  }
  try {
    const phone = device(options.serial);
    if (options.register) await register(phone);
    else if (options.plan) await sendPlan(phone, pushes, options.plan, options.urgency);
    else read(phone, options.run && Number(options.run));
  } catch (e) {
    console.error(`run-e: ${told(e)}`);
    process.exit(1);
  }
}
