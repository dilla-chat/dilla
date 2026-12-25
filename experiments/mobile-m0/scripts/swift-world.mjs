#!/usr/bin/env node
// Runs a command with three test hosts, each with an account to sign in to, so that the suites which sign in share no codes and
// no device limit: M0_SECRETS and M0_UNFINISHED_SECRETS name the secrets files of two of them, the same kind of file check-b.mjs
// gives a client under test, and M0_SYNC_SECRETS the third's. The third has a server with one channel and its desktop (m0-peer)
// still running: M0_SYNC_PEER is an address on loopback, and a JSON line posted there is an operation of the peer's.
// The hosts stop and the folders go when the command ends.
// Usage: swift-world.mjs <command> [arguments]
// Source env.sh first, and build the peer: m0cargo build -p m0-peer --release.
// Exit: the command's, 2 usage, 4 a host or an account failed.
import { spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { startHost } from './run-host.mjs';

const SETUP_MS = 300_000;
const [command, ...args] = process.argv.slice(2);
if (!command || !process.env.M0_OUT || !process.env.CARGO_TARGET_DIR) {
  console.error('usage: swift-world.mjs <command> [arguments], after env.sh');
  process.exit(2);
}

// The desktop beside a host. `setup` makes the accounts and writes phone.json beside the world file.
class Peer {
  constructor(world) {
    this.child = spawn(join(process.env.CARGO_TARGET_DIR, 'release/m0-peer'), ['--world', world], { stdio: ['pipe', 'pipe', 'inherit'] });
    this.waiting = new Map();
    this.asked = 0;
    const gone = () => {
      for (const answer of this.waiting.values()) answer({ ok: false, code: 'E_ENDED' });
    };
    this.child.once('error', gone);
    this.child.once('exit', gone);
    createInterface({ input: this.child.stdout }).on('line', line => {
      const answer = JSON.parse(line);
      this.waiting.get(answer.id)?.(answer);
    });
  }

  async ask(request, ms = 150_000) {
    const id = this.asked += 1;
    let late;
    const answer = await new Promise(done => {
      late = setTimeout(done, ms, { ok: false, code: 'E_TIMEOUT' });
      this.waiting.set(id, done);
      this.child.stdin.write(`${JSON.stringify({ ...request, id })}\n`);
    });
    clearTimeout(late);
    this.waiting.delete(id);
    return answer;
  }

  end() {
    this.child.kill('SIGKILL');
  }
}

const state = join(process.env.M0_OUT, 'state');
mkdirSync(state, { recursive: true, mode: 0o700 });
const abort = new AbortController();
let child;
for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP']) {
  process.on(signal, () => {
    abort.abort();
    child?.kill(signal);
  });
}
const ends = []; // what to undo, last first

async function makeWorld() {
  const dir = mkdtempSync(join(state, 'swift-'));
  ends.push(() => rmSync(dir, { recursive: true, force: true }));
  const host = await startHost({ port: 0, abort: abort.signal });
  ends.push(() => host.stop());
  const { public: address, control, invites } = host;
  const world = join(dir, 'world.json');
  writeFileSync(world, JSON.stringify({ public: address, control, invites }), { mode: 0o600 });
  const peer = new Peer(world);
  ends.push(() => peer.end());
  const { ok, code } = await peer.ask({ op: 'setup' }, SETUP_MS);
  if (!ok) throw new Error(`the peer: ${code}`);
  return { peer, secrets: join(dir, 'phone.json') };
}

let status = 4;
try {
  const [one, unfinished, talking] = [await makeWorld(), await makeWorld(), await makeWorld()];
  one.peer.end();
  unfinished.peer.end();
  const door = createServer((request, response) => {
    let line = '';
    request.on('data', piece => { line += piece; });
    request.on('end', async () => {
      const answer = await talking.peer.ask(JSON.parse(line));
      response.end(JSON.stringify(answer));
    });
  });
  await new Promise(done => door.listen(0, '127.0.0.1', done));
  ends.push(() => door.close());
  const env = {
    ...process.env, M0_SECRETS: one.secrets, M0_UNFINISHED_SECRETS: unfinished.secrets, M0_SYNC_SECRETS: talking.secrets,
    M0_SYNC_PEER: `http://127.0.0.1:${door.address().port}/`,
  };
  status = await new Promise((done, failed) => {
    child = spawn(command, args, { stdio: 'inherit', env });
    child.once('error', failed);
    child.once('exit', code => done(code ?? 1));
  });
} catch (e) {
  console.error(`swift-world: ${e.message}`);
} finally {
  for (const end of ends.reverse()) await end();
}
process.exit(status);
