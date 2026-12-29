#!/usr/bin/env node
// Rehearses rows 1, 3, 5, 7 and 8 of iphone-test.md on a simulator. No number of a simulator is a verdict.
// Usage: drive.mjs <simulator's id> <folder of the built apps> <work folder> <row>[x<times>] …
//   changes    row 3 with member changes in the channel of 200: `m0-peer rounds`, so before every other row, once in a world.
//              x14 are 10 that count: every fourth is a direct message, and the first has only half of the changes.
//   3x40       row 3's other leavings, 30 of them quiet
//   ledger     row 8, after the others, with the control "loss"
//   starts     where the time of a cold start goes, the probe and the empty app in turn
//   Row 5 waits a minute each time. `quick5` waits 5 s and is only for trying the driver.
// Environment: M0 (experiments/mobile-m0 of M0's branch, for run-host.mjs), PEER (its m0-peer), BIN (probe-writer and probe-ledger),
// and what run-host.mjs needs. The work folder is new, or one of an earlier run: then its server and accounts are used again.
// Writes <work folder>/numbers.json: numbers and codes only.
import { execFileSync, spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const [device, apps, workArg, ...rows] = process.argv.slice(2);
if (!rows.length) { console.error('usage: see the top of this file'); process.exit(2); }
const work = resolve(workArg), here = dirname(fileURLToPath(import.meta.url));
const APP = 'chat.dilla.m0', STAND = 'chat.dilla.m0.stand', GROUP = 'group.chat.dilla.m0';
const PORT = 18443, HOST_PORT = 18444;
const simctl = (...args) => execFileSync('xcrun', ['simctl', ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();

// A program that answers lines. `next` waits for the line that a command brings.
const children = [];
function program(command, args) {
  const child = spawn(command, args, { stdio: ['pipe', 'pipe', 'inherit'] });
  children.push(child);
  const lines = [], waiting = [];
  let gone = null;
  createInterface({ input: child.stdout }).on('line', line => (waiting.shift()?.done ?? (l => lines.push(l)))(line));
  child.on('exit', code => { gone = new Error(`${basename(command)} ended (${code})`); waiting.splice(0).forEach(w => w.failed(gone)); });
  const next = () => new Promise((done, failed) => lines.length ? done(lines.shift()) : gone ? failed(gone) : waiting.push({ done, failed }));
  const done = () => new Promise(ended => gone ? ended() : child.on('exit', () => ended()));
  return { next, done, stop: () => { child.stdin.end(); return done(); }, ask: async line => { child.stdin.write(`${line}\n`); return next(); } };
}
const end = () => children.forEach(c => c.kill('SIGTERM'));
process.on('exit', end); // also after an error: a server left behind would keep the port

mkdirSync(work, { recursive: true, mode: 0o700 });
const host = program(process.execPath, [join(process.env.M0, 'scripts/run-host.mjs'), '--port', String(HOST_PORT), '--data', join(process.env.M0_OUT, 'state', basename(work))]);
const line = await host.next();
const relay = program(process.execPath, [join(here, 'relay.mjs'), '127.0.0.1', String(PORT), String(HOST_PORT)]);
await relay.next();

simctl('install', device, join(apps, 'Probe.app'));
simctl('install', device, join(apps, 'Stand.app'));
const group = simctl('get_app_container', device, APP, GROUP);
const at = name => join(group, name);

// The world: the phone is people/p000, whose store the app gets with the relay's address. The original is not opened again.
const world = join(process.env.M0_OUT, 'state', `${basename(work)}-world`), file = join(world, 'world.json');
if (!existsSync(join(world, 'people.json'))) {
  const began = Date.now();
  mkdirSync(world, { recursive: true, mode: 0o700 });
  writeFileSync(file, line, { mode: 0o600 });
  execFileSync(process.env.PEER, ['seed-host', '--world', file, '--out', join(world, 'small'), '--phone'], { stdio: ['ignore', 'ignore', 'inherit'] });
  try { simctl('terminate', device, APP); } catch { /* it did not run */ }
  for (const name of ['reader', 'keys.txt', 'send', 'ledger', 'ledger.txt', 'result.jsonl', 'store.lock']) rmSync(at(name), { recursive: true, force: true });
  cpSync(join(world, 'people/p000'), at('reader'), { recursive: true });
  const list = at('reader/instances.json');
  writeFileSync(list, readFileSync(list, 'utf8').replaceAll(`:${HOST_PORT}`, `:${PORT}`));
  cpSync(join(world, 'phone-keys.txt'), at('keys.txt'));
  console.log(`seeded in ${Math.round((Date.now() - began) / 1000)} s`);
}
const people = JSON.parse(readFileSync(join(world, 'people.json'), 'utf8'));
const keysOf = who => Object.entries(people[who].keys).map(([name, bytes]) => `${name} ${Buffer.from(bytes).toString('hex')}\n`).join('');

// The desktop writes with this engine, which brings its store up to date: `rounds` cannot start it after that.
const written = join(work, 'ledger'), desktopKeys = join(work, 'desktop-keys.txt');
let round = existsSync(written) ? Math.max(0, ...readFileSync(written, 'utf8').split('\n').filter(Boolean).map(l => Number(l.split(' ')[0]))) : 0;
let writer = null;
async function write(rounds = 1) {
  if (!writer) {
    if (!existsSync(desktopKeys)) writeFileSync(desktopKeys, keysOf('desktop'), { mode: 0o600 });
    writer = program(join(process.env.BIN, 'probe-writer'), [join(world, 'people', people.desktop.root), desktopKeys, written]);
    if (await writer.next() !== 'ready') throw new Error('the writer did not start');
  }
  for (let i = 0; i < rounds; i++) await writer.ask(++round);
}

// What the app wrote down, from the line `from` on.
const events = () => existsSync(at('result.jsonl')) ? readFileSync(at('result.jsonl'), 'utf8').split('\n').slice(0, -1).map(l => JSON.parse(l)) : [];
let from = 0;
const mark = () => { from = events().length; };
const now = () => events().slice(from);
async function until(what, test, ms = 30_000) {
  const stop = Date.now() + ms;
  for (;;) {
    const all = now(), found = all.find(test), failed = all.find(e => e.what === 'failed' || e.what === 'out of time');
    if (found) return found;
    if (failed) throw new Error(`${what}: ${failed.what} ${failed.code ?? ''}`);
    if (Date.now() > stop) throw new Error(`${what}: not within ${ms / 1000} s; seen: ${[...new Set(all.map(e => e.what))].join(', ')}; last state ${JSON.stringify(all.findLast(e => e.what === 'state') ?? null)}`);
    await sleep(25);
  }
}
const is = what => e => e.what === what;
const upToDate = e => e.what === 'state' && e.connection === 2 && e.groups >= 50 && e.least >= round && e.own <= 1;
const front = () => simctl('launch', device, APP), away = () => simctl('launch', device, STAND);
const kill = pid => { try { process.kill(pid, 'SIGKILL'); } catch { /* gone */ } };
const sends = on => on ? writeFileSync(at('send'), '') : rmSync(at('send'), { force: true });

async function leave() {
  away();
  const left = await until('left', is('left')), quiet = await until('quiet', is('quiet'));
  const leaving = now().findLast(is('leaving')), net = JSON.parse(await relay.ask('count'));
  return {
    left_ms: left.ms, stop: left.stop, lock_free: left.lock_free, dtablesize: leaving.dtablesize, cpu_ms_in_2_s: quiet.cpu_ms, client_threads_before: leaving.client_threads,
    client_threads_after: quiet.client_threads, connections_open: net.open, closed_after_ms: net.lastClosed - leaving.at,
  };
}
async function arrive() {
  const page = await until('page', is('page')), names = await until('names', is('names')), all = await until('all names', is('all names'));
  const whole = await until('up to date', upToDate);
  // What passes before the app's own code runs is the system's.
  const before = now().find(is('coming')).ms, started = now().find(is('started')).ms;
  return {
    before_code_ms: before, started_ms: started, first_name_ms: names.ms, all_names_ms: all.ms, page_known_ms: page.known_ms, page_ms: page.ms,
    up_to_date_ms: whole.ms, up_to_date_own_ms: whole.ms - before, footprint_mb: page.footprint_mb,
  };
}
async function dead() {
  const pid = now().findLast(e => e.pid)?.pid;
  if (pid) kill(pid);
  await sleep(300);
}

const row = {
  // Cold, from the start of the process.
  async 1() { mark(); front(); const r = await arrive(); await leave(); await dead(); return r; },
  // One in four is left in the middle: half of those in a catch-up of 120 messages, half while the phone sends.
  async 3(i) {
    const how = ['quiet', 'quiet', 'quiet', 'catching up', 'quiet', 'quiet', 'quiet', 'sending'][i % 8], after = 50 + (i * 137) % 900;
    if (how === 'catching up') await write(4);
    sends(how === 'sending');
    mark(); front();
    await (how === 'quiet' ? until('up to date', upToDate) : until('started', is('started')));
    if (how !== 'quiet') await sleep(after);
    const there = now().some(upToDate), r = await leave();
    if (how === 'sending') await write();
    sends(false);
    return { how, ...how === 'catching up' ? { was_up_to_date: there } : {}, ...r };
  },
  async ledger() { return ledger(); },
  async 5() { return back(60_000); },
  async quick5() { return back(5_000); },
  // Half of them in a catch-up or while the phone sends.
  async 7(i) {
    const how = ['quiet', 'catching up', 'quiet', 'sending'][i % 4];
    if (how === 'catching up') await write(4);
    sends(how === 'sending');
    mark(); front();
    await (how === 'quiet' ? until('up to date', upToDate) : until('started', is('started')));
    if (how !== 'quiet') await sleep(50 + (i * 137) % 900);
    const there = now().some(upToDate);
    await dead();
    sends(false);
    await write();
    mark(); front();
    const r = await arrive();
    await dead();
    mark();
    return { how, ...how === 'catching up' ? { was_up_to_date: there } : {}, ...r };
  },
};
// Row 3 while member changes wait. `rounds` makes them while the app is away and then starts pushed.mjs, which asks here.
async function changes(n) {
  if (existsSync(desktopKeys)) throw new Error('the desktop was started with the newer engine already');
  const folder = mkdtempSync(join(tmpdir(), 'probe-')), path = join(folder, 's'), done = [];
  const server = createServer(async socket => {
    const i = done.length, after = 50 + (i * 137) % 900;
    try {
      mark(); front();
      await until('started', is('started'));
      await sleep(after);
      done.push({ how: 'member changes', left_after_ms: after, ...await leave() });
    } catch (e) { done.push({ how: 'member changes', error: e.message }); await dead(); }
    socket.end(JSON.stringify({ outcome: done.at(-1).error ? 'E_OTHER' : 'left' }));
  }).listen(path);
  const child = spawn(process.env.PEER, ['rounds', '--world', file, '--phone', world, '--n', String(n), '--membership', '10', '--', process.execPath, join(here, 'pushed.mjs'), path], { stdio: ['ignore', 'pipe', 'inherit'] });
  children.push(child);
  createInterface({ input: child.stdout }).on('line', l => {
    const { round: at, changes, epochs, kind } = JSON.parse(l);
    // Only the numbers. Direct messages and the first round do not count as leavings under changes.
    if (at !== undefined && done[at]) Object.assign(done[at], { changes: changes ?? 0, epochs: epochs ?? 0, counts: kind === 'channel' && changes === 10 });
  });
  const code = await new Promise(ended => child.on('close', ended));
  server.close();
  rmSync(folder, { recursive: true, force: true });
  if (code !== 0) done.push({ error: `rounds ended (${code})` });
  return done;
}

// Row 8. The desktop's store is the truth for the channels, the friend's for their direct messages with the phone.
async function ledger() {
  await write();
  mark(); front();
  await until('up to date', upToDate, 60_000);
  writeFileSync(at('ledger'), '');
  await leave();
  rmSync(at('ledger'));
  const phone = readFileSync(at('ledger.txt'), 'utf8').split('\n').filter(Boolean);
  await sleep(3000); // the desktop takes in what the phone sent last
  await writer.stop();
  writer = null;
  const read = (who, keys) => {
    const copy = join(work, `copy-${who}`);
    rmSync(copy, { recursive: true, force: true });
    cpSync(join(world, 'people', people[who].root), copy, { recursive: true });
    const out = execFileSync(join(process.env.BIN, 'probe-ledger'), [copy], { input: keys, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['pipe', 'pipe', 'inherit'] });
    rmSync(copy, { recursive: true, force: true });
    return out.split('\n').filter(Boolean);
  };
  const groupOf = l => l.split(' ', 1)[0], held = new Set(phone.map(groupOf));
  const both = [...read('desktop', readFileSync(desktopKeys, 'utf8')), ...read('friend', keysOf('friend'))];
  // The big channel is in both.
  const truth = [...new Set(both)].filter(l => held.has(groupOf(l)));
  const covered = new Set(truth.map(groupOf));
  const compare = lines => {
    const mine = lines.filter(l => covered.has(groupOf(l))), there = new Set(mine), known = new Set(truth);
    const places = mine.map(l => l.split(' ', 2).join(' '));
    return { missing: truth.filter(l => !there.has(l)).length, double: places.length - new Set(places).size, unknown: mine.filter(l => !known.has(l)).length };
  };
  const one = phone.findIndex(l => covered.has(groupOf(l)));
  const lost = compare(phone.toSpliced(one, 1)), twice = compare([...phone, phone[one]]), as = compare(phone);
  return {
    groups: held.size, compared_groups: covered.size, messages: truth.length, phone_lines: phone.length, ...as,
    control_loss_seen: lost.missing === as.missing + 1, control_double_seen: twice.double === as.double + 1,
  };
}

// Interface tests leave this on in a simulator, and every start of any app then takes about 1.3 s more.
function refuseAutomation() {
  let on = '';
  try { on = simctl('spawn', device, 'defaults', 'read', 'com.apple.Accessibility', 'AutomationEnabled'); } catch { /* never set: off */ }
  if (String(on).trim() === '1') throw new Error('automation is on in this simulator: use one that has run no interface test, or erase it');
}

// One cold start of an app, step by step. `simctl` is what the driver itself takes until the process is there: no person waits for it.
async function start(app) {
  const file = join(simctl('get_app_container', device, app, 'data'), 'Documents/marks.jsonl');
  try { simctl('terminate', device, app); } catch { /* it did not run */ }
  rmSync(file, { force: true });
  await sleep(1500);
  const asked = Date.now(), last = app === APP ? 'started' : 'page';
  simctl('launch', device, app);
  let m = {};
  for (const end = Date.now() + 20_000; !(m[last] && m.page);) {
    if (Date.now() > end) throw new Error('no marks');
    await sleep(20);
    if (existsSync(file)) m = JSON.parse(readFileSync(file, 'utf8'));
  }
  return {
    app: app === APP ? 'probe' : 'empty', simctl: m.process - asked, libraries: m.loaded - m.process, to_main: m.main - m.loaded, uikit: m.launched - m.main,
    ...app === APP ? { to_work: m.work - m.launched, lock_and_keys: m.keys - m.work, client: m.started - m.keys } : {}, page_after_launch: m.page - m.launched,
    process_to_launched: m.launched - m.process, process_to_page: m.page - m.process,
  };
}
async function starts(times) {
  const done = [];
  for (const app of [STAND, APP]) await start(app); // the first after installing is not like the others
  for (let i = 0; i < times; i++) for (const app of [STAND, APP]) done.push(await start(app));
  for (const app of ['empty', 'probe']) {
    const mine = done.filter(d => d.app === app);
    for (const key of Object.keys(mine[0]).slice(1)) {
      const all = mine.map(d => d[key]).sort((a, b) => a - b);
      console.log(`${app} ${key.padEnd(20)} median ${all[all.length >> 1].toFixed(1).padStart(8)}  least ${all[0].toFixed(1).padStart(8)}  worst ${all.at(-1).toFixed(1).padStart(8)}`);
    }
  }
  return done;
}

async function back(ms) {
  if (!now().some(is('page'))) { mark(); front(); await arrive(); }
  if (!now().some(is('quiet'))) await leave();
  const wait = sleep(ms), lines = events().length;
  await write();
  await wait;
  const woke = events().length !== lines;
  mark(); front();
  const r = { woke_itself: woke, same_process: null, ...await arrive() };
  r.same_process = !now().find(is('coming')).cold;
  await leave();
  return r;
}

const numbers = {};
let bad = 0;
try {
  refuseAutomation();
  for (const name of rows) {
    const [, which, times] = /^(\w+?)(?:x(\d+))?$/.exec(name), done = numbers[which] = which === 'changes' ? await changes(Number(times ?? 14)) : which === 'starts' ? await starts(Number(times ?? 10)) : [];
    for (let i = 0; !['changes', 'starts'].includes(which) && i < Number(times ?? 1); i++) {
      try { done.push(await row[which](i)); } catch (e) { bad++; done.push({ error: e.message }); console.log(`row ${which}, ${i + 1}: ${e.message}`); await dead(); sends(false); mark(); }
      writeFileSync(join(work, 'numbers.json'), JSON.stringify(numbers, null, 1));
    }
    writeFileSync(join(work, 'numbers.json'), JSON.stringify(numbers, null, 1));
    if (which === 'changes') bad += done.filter(d => d.error).length;
    const good = done.filter(d => !d.error), keys = new Set(good.flatMap(Object.keys));
    console.log(`row ${which}: ${good.length} of ${done.length}`);
    for (const key of keys) {
      const all = good.map(d => d[key]).filter(v => v !== undefined);
      if (all.every(v => typeof v === 'number')) { all.sort((a, b) => a - b); console.log(`  ${key.padEnd(22)} median ${all[all.length >> 1].toFixed(1).padStart(9)}  worst ${all.at(-1).toFixed(1).padStart(9)}`); }
      else console.log(`  ${key.padEnd(22)} ${Object.entries(Object.groupBy(all, String)).map(([v, l]) => `${v} ${l.length}`).join(', ')}`);
    }
  }
} finally { end(); }
process.exit(bad ? 1 : 0);
