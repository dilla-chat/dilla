#!/usr/bin/env node
// Runs a command with a test host and one account to sign in to: M0_SECRETS names the account's secrets file, the same one
// check-b.mjs gives a client under test. The host stops and the folder goes when the command ends.
// Usage: swift-world.mjs <command> [arguments]
// Source env.sh first, and build the peer: m0cargo build -p m0-peer --release.
// Exit: the command's, 2 usage, 4 the host or the account failed.
import { spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { startHost } from './run-host.mjs';

const SETUP_MS = 300_000;
const [command, ...args] = process.argv.slice(2);
if (!command || !process.env.M0_OUT || !process.env.CARGO_TARGET_DIR) {
  console.error('usage: swift-world.mjs <command> [arguments], after env.sh');
  process.exit(2);
}

// The peer makes the accounts, writes phone.json beside the world file, and is not needed after that.
function setUp(world) {
  const peer = spawn(join(process.env.CARGO_TARGET_DIR, 'release/m0-peer'), ['--world', world], { stdio: ['pipe', 'pipe', 'inherit'] });
  return new Promise((done, failed) => {
    const late = setTimeout(() => failed(new Error('the account took too long')), SETUP_MS);
    peer.once('error', failed);
    peer.once('exit', () => failed(new Error('the peer ended')));
    createInterface({ input: peer.stdout }).once('line', line => {
      clearTimeout(late);
      const { ok, code } = JSON.parse(line);
      if (ok) done();
      else failed(new Error(`the peer: ${code}`));
    });
    peer.stdin.write('{"id":1,"op":"setup"}\n');
  }).finally(() => peer.kill('SIGKILL'));
}

const state = join(process.env.M0_OUT, 'state');
mkdirSync(state, { recursive: true, mode: 0o700 });
const dir = mkdtempSync(join(state, 'swift-'));
const abort = new AbortController();
let child;
for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP']) {
  process.on(signal, () => {
    abort.abort();
    child?.kill(signal);
  });
}
let host;
let status = 4;
try {
  host = await startHost({ port: 0, abort: abort.signal });
  const { public: address, control, invites } = host;
  const world = join(dir, 'world.json');
  writeFileSync(world, JSON.stringify({ public: address, control, invites }), { mode: 0o600 });
  await setUp(world);
  status = await new Promise((done, failed) => {
    child = spawn(command, args, { stdio: 'inherit', env: { ...process.env, M0_SECRETS: join(dir, 'phone.json') } });
    child.once('error', failed);
    child.once('exit', code => done(code ?? 1));
  });
} catch (e) {
  console.error(`swift-world: ${e.message}`);
} finally {
  await host?.stop();
  rmSync(dir, { recursive: true, force: true });
}
process.exit(status);
