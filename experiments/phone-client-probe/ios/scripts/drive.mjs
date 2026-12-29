#!/usr/bin/env node
// Rehearses rows 1, 3, 5 and 7 of iphone-test.md on a simulator. No number of a simulator is a verdict.
// Usage: drive.mjs <simulator's id> <folder of the built apps> <work folder> <messages a channel> <row>[x<times>] …
//   Row 5 waits a minute each time. `quick5` waits 5 s and is only for trying the driver.
// Environment: M0 (experiments/mobile-m0 of M0's branch, for run-host.mjs), BIN (probe-seed and probe-writer), and what
// run-host.mjs needs. The work folder is new, or one of an earlier run: then its server and accounts are used again.
// Writes <work folder>/numbers.json: numbers and codes only.
import { execFileSync, spawn } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const [device, apps, workArg, each, ...rows] = process.argv.slice(2);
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
  return { next, ask: async line => { child.stdin.write(`${line}\n`); return next(); } };
}
const end = () => children.forEach(c => c.kill('SIGTERM'));
process.on('exit', end); // also after an error: a server left behind would keep the port

mkdirSync(work, { recursive: true, mode: 0o700 });
const host = program(process.execPath, [join(process.env.M0, 'scripts/run-host.mjs'), '--port', String(HOST_PORT), '--data', join(process.env.M0_OUT, 'state', basename(work))]);
const { control, invites } = JSON.parse(await host.next());
const relay = program(process.execPath, [join(here, 'relay.mjs'), '127.0.0.1', String(PORT), String(HOST_PORT)]);
await relay.next();

simctl('install', device, join(apps, 'Probe.app'));
simctl('install', device, join(apps, 'Stand.app'));
const group = simctl('get_app_container', device, APP, GROUP);
const at = name => join(group, name);

const seeded = join(work, 'seeded');
if (!existsSync(seeded)) {
  const began = Date.now(), making = join(work, `making-${began}`);
  execFileSync(join(process.env.BIN, 'probe-seed'), [`http://127.0.0.1:${PORT}`, control, invites[0], invites[1], making, each], { stdio: 'inherit' });
  // The author goes past the relay, so that it counts the phone alone.
  const list = join(making, 'author/instances.json');
  writeFileSync(list, readFileSync(list, 'utf8').replace(`:${PORT}`, `:${HOST_PORT}`));
  renameSync(making, seeded);
  try { simctl('terminate', device, APP); } catch { /* it did not run */ }
  for (const name of ['reader', 'keys.txt', 'send', 'result.jsonl', 'store.lock']) rmSync(at(name), { recursive: true, force: true });
  cpSync(join(seeded, 'reader'), at('reader'), { recursive: true });
  cpSync(join(seeded, 'keys.txt'), at('keys.txt'));
  console.log(`seeded in ${Math.round((Date.now() - began) / 1000)} s`);
}
const writer = program(join(process.env.BIN, 'probe-writer'), [seeded, join(work, 'ledger')]);
if (await writer.next() !== 'ready') throw new Error('the writer did not start');
let round = existsSync(join(work, 'ledger')) ? Math.max(0, ...readFileSync(join(work, 'ledger'), 'utf8').split('\n').filter(Boolean).map(l => Number(l.split(' ')[0]))) : 0;
const write = async (rounds = 1) => { for (let i = 0; i < rounds; i++) await writer.ask(++round); };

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
  // Two in five are left in the middle: half of those in a catch-up of 200 messages, half while the phone sends.
  async 3(i) {
    const how = ['quiet', 'catching up', 'quiet', 'sending', 'quiet'][i % 5], after = 50 + (i * 137) % 900;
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
  for (const name of rows) {
    const [, which, times] = /^(\w+?)(?:x(\d+))?$/.exec(name), done = numbers[which] = [];
    for (let i = 0; i < Number(times ?? 1); i++) {
      try { done.push(await row[which](i)); } catch (e) { bad++; done.push({ error: e.message }); console.log(`row ${which}, ${i + 1}: ${e.message}`); await dead(); sends(false); mark(); }
      writeFileSync(join(work, 'numbers.json'), JSON.stringify(numbers, null, 1));
    }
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
