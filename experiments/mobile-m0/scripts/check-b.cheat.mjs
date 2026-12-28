#!/usr/bin/env node
// Clients that are wrong on purpose: the control runs of check-b.mjs (check-b.test.mjs). Each one is a true client, m0-peer
// as `--client peer` runs it, behind a relay that cheats in one way. The check runs one with `--client cheat:<way>`, which
// never gives a measurement.
// Usage: check-b.cheat.mjs <way> --secrets <file> --data <dir>
import { spawn } from 'node:child_process';
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { connect, createServer } from 'node:net';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

export const ways = {
  drops: 'shows one message less',
  doubles: 'shows one message twice',
  swaps: 'shows two messages in the wrong order',
  invents: 'shows a message nobody sent',
  'double-sends': 'sends a message again under a new id',
  forgets: 'loses a message while it is offline',
  silent: 'never answers a ledger',
  'dies-online': 'ends when it is told to go online',
  'ignores-offline': 'stays connected, and shows what comes in',
  withholds: 'stays connected, and hides what comes in until it is told to go online',
  late: 'shows what it caught up only after 63 s',
  'ignores-edits': 'shows an edited message as it was',
  'ignores-deletes': 'shows a deleted message as it was',
  'loses-removed': 'loses a message it had shown, once a moderator has removed it',
  'host-deletes': 'is a true one, and the server deletes a message that nobody deleted',
  refetches: 'connects by itself when it is started again, before it answers a ledger',
  survives: 'goes on running, connected, when the program is killed, as behind `podman run` or adb',
  'survives-holding': 'the same, and holds the killed program\'s output open',
};

// `elsewhere` is a true client that no signal to the program reaches, like one in a container. With the `kill` and `alive`
// its kind declares in check-b.mjs, the check must pass it.
const survivorOf = dir => Number(readFileSync(join(dir, 'data', 'cheat.pid'), 'utf8'));
export async function killElsewhere(dir) {
  process.kill(survivorOf(dir), 'SIGTERM');
}
export async function aliveElsewhere(dir) {
  try {
    return process.kill(survivorOf(dir), 0);
  } catch {
    return false;
  }
}
// Commands of the check's own that do not work: they say nothing about the client.
export const brokenKills = {
  'kill-hangs': () => new Promise(() => {}),
  'kill-fails': async () => { throw new Error('no such command'); },
};

// What the server does by itself while the client is away, after everything else: the peer deletes the last message it sent, and keeps
// that to itself. The client is a true one.
export const hostsOwn = { 'cheat:host-deletes': [{ op: 'delete', which: 'newest', untold: true }] };

const [way, ...rest] = process.argv.slice(2);
const data = rest[3];
const LATE_MS = 63_000;
const IDLE_MS = 45_000; // a survivor ends this long after its last visitor
const lines = stream => createInterface({ input: stream });
const start = output => spawn(join(process.env.CARGO_TARGET_DIR, 'release', 'm0-peer'), ['client', ...rest], { stdio: ['pipe', 'pipe', output] });

// The survivor: the true client, behind a port on this computer.
function survivor(portFile) {
  const client = start('ignore');
  writeFileSync(join(data, 'cheat.pid'), String(process.pid));
  // The next start finds no survivor. The client goes first, so that the survivor's end proves the client's.
  process.on('SIGTERM', () => {
    client.once('exit', () => {
      rmSync(portFile, { force: true });
      process.exit();
    });
    client.kill('SIGKILL');
  });
  let visitor = null;
  let idle;
  const wait = () => {
    clearTimeout(idle);
    idle = setTimeout(() => {
      client.kill('SIGKILL');
      process.exit();
    }, IDLE_MS);
  };
  lines(client.stdout).on('line', line => visitor?.write(`${line}\n`));
  createServer(socket => {
    visitor = socket;
    clearTimeout(idle);
    lines(socket).on('line', line => client.stdin.write(`${line}\n`));
    socket.on('error', () => {});
    socket.on('close', wait);
  }).listen(0, '127.0.0.1', function listening() {
    writeFileSync(portFile, String(this.address().port));
  });
  wait();
}

async function toSurvivor() {
  const file = join(data, 'cheat.port');
  if (!existsSync(file)) {
    const output = way === 'survives-holding' ? 'inherit' : 'ignore';
    spawn(process.execPath, [fileURLToPath(import.meta.url), 'survivor', ...rest], { detached: true, stdio: ['ignore', output, 'ignore'] }).unref();
  }
  while (!existsSync(file) || !readFileSync(file, 'utf8')) await new Promise(done => setTimeout(done, 50));
  const socket = connect(Number(readFileSync(file, 'utf8')), '127.0.0.1');
  process.stdin.pipe(socket);
  socket.pipe(process.stdout);
}

function relay() {
  const again = existsSync(join(data, 'keys.json'));
  const client = start('inherit');
  const known = new Map(); // seq → the entry as it was first shown
  let frozen = null; // the ledger that is shown instead
  let asked = 0;
  const waiting = new Map();
  const ask = request => new Promise(done => {
    const id = `cheat-${asked += 1}`;
    waiting.set(id, done);
    client.stdin.write(`${JSON.stringify({ ...request, id })}\n`);
  });
  const answer = value => console.log(JSON.stringify(value));

  const tamper = entries => {
    const many = entries.length > 40;
    if (way === 'drops' && many) entries.splice(20, 1);
    if (way === 'doubles' && many) entries.push(entries[20]);
    if (way === 'swaps' && many) [entries[20], entries[21]] = [entries[21], entries[20]];
    if (way === 'invents' && many) entries.push([entries.at(-1)[0] + 1, '0011223344556677', 'live']);
    if (way === 'loses-removed') entries = entries.filter(e => e[2] !== 'deleted' || !known.has(e[0]));
    const ignored = { 'ignores-edits': 'edited', 'ignores-deletes': 'deleted' }[way];
    const shown = entries.map(e => (ignored && e[2] === ignored ? known.get(e[0]) ?? [e[0], ignored === 'deleted' ? e[1] : '0'.repeat(16), 'live'] : e));
    for (const e of shown) if (!known.has(e[0])) known.set(e[0], e);
    return shown;
  };

  lines(client.stdout).on('line', line => {
    const value = JSON.parse(line);
    if (waiting.has(value.id)) {
      waiting.get(value.id)(value);
      waiting.delete(value.id);
      return;
    }
    if (value.op === 'ledger' && value.ok) {
      if (way === 'silent') return;
      value.entries = frozen ?? tamper(value.entries);
    }
    if (way === 'dies-online' && value.op === 'online') process.exit(1);
    answer(value);
  });
  // One question after the other, as the check asks them.
  let before = Promise.resolve();
  let first = true;
  lines(process.stdin).on('line', line => {
    before = before.then(async () => {
      const { id, op } = JSON.parse(line);
      const hides = way === 'withholds' || way === 'ignores-offline';
      if (op === 'offline' && (way === 'withholds' || way === 'late')) frozen = (await ask({ op: 'ledger' })).entries;
      if (op === 'online' && way === 'withholds') frozen = null;
      if (op === 'online' && way === 'late') setTimeout(() => { frozen = null; }, LATE_MS);
      if (way === 'refetches' && again && first) await ask({ op: 'online' });
      first = false;
      if (op === 'send' && way === 'double-sends') await ask({ op: 'send', n: 1 });
      if (op === 'offline' && way === 'forgets') frozen = (await ask({ op: 'ledger' })).entries.slice(1);
      if (hides && (op === 'offline' || op === 'online')) answer({ id, op, ok: true });
      else client.stdin.write(`${line}\n`);
    });
  }).on('close', () => client.stdin.end());
  client.on('exit', () => process.exit());
}

if (process.argv[1] !== fileURLToPath(import.meta.url)) { /* imported for `ways` */ }
else if (way === 'survivor') survivor(join(data, 'cheat.port'));
else if (way === 'elsewhere' || way.startsWith('survives')) await toSurvivor();
else relay();
