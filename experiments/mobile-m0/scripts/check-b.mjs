#!/usr/bin/env node
// The hand-run check of spike (b), the same for every client. It starts the test host and the desktop peer itself, puts
// the client under test through the six steps of the go criterion, and prints how many it passed.
// Usage: check-b.mjs --client <peer|swift-linux|kotlin-jvm|android-emulator|manual> [--lan <ip>] [--offline-seconds 600]
//                    [--kill-at-random]
//   --lan             the host's public address, for a phone on the same Wi-Fi (run-host.mjs).
//   --offline-seconds how long step 4 lasts. Under 600 the run is for development only.
//   --kill-at-random  kills the client at a random moment of step 5, and starts it again.
// Source env.sh first, and build the peer: m0cargo build -p m0-peer --release.
// Exit: 0 six of six, 1 a step failed, 2 usage, 3 NOT THE CHECK (offline for under 600 s, whatever the steps did), 4 the
// host or the peer failed, which says nothing about the client: no number.
//
// The contract of a client under test. It is a program started with `--secrets <file> --data <dir>` at the end of its
// command line. The secrets file (mode 0600) holds server, username, password, recovery_key, totp_secret (base32, RFC 6238)
// and totp_last, the last 30-second counter whose code is spent. The program reads one JSON line at a time on stdin and
// answers each with one line on stdout, {"op", "ok": true, …} or {"op", "ok": false, "code": "E_…"}:
//   {"op":"sign_in"}     as a new device; answers when it is online and in the channel's group
//   {"op":"servers"}     "servers" and "channels": how many it lists
//   {"op":"send","n":1}  answers when the server has the messages
//   {"op":"offline"}     closes the connection; the program goes on running
//   {"op":"online"}      answers when connected; catching up may still go on
//   {"op":"ledger"}      "entries": [[seq, first 8 bytes of sha256(msg_id) in hexadecimal], …], every message it shows, in
//                        the order shown, the deleted ones too, without what it cannot read or has not sent yet
// Started again on the same data, it is still signed in: `ledger` answers what is stored, and `online` connects.
// No line carries text, names, ids or addresses. What the program writes to stderr goes to a file in the run's folder.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, openSync, closeSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';
import { parseArgs } from 'node:util';
import { startHost } from './run-host.mjs';

const STEPS = 6;
const CHECK_SECONDS = 600;
const AGREE_MS = 60_000; // from "online" to equal ledgers
const SETTLE_MS = 3_000; // a message applied twice may show late
const OP_MS = 150_000;
const SETUP_MS = 300_000;
// The peer's work while the client is offline, in this order, spread over the time. Tombstones keep their place in a
// ledger, so the 40 sends are 40 entries.
const WORK = [
  ...Array(15).fill({ op: 'send', n: 1 }), { op: 'edit', n: 1 }, { op: 'add_member' },
  ...Array(15).fill({ op: 'send', n: 1 }), { op: 'edit', n: 1 }, { op: 'remove_member' },
  ...Array(9).fill({ op: 'send', n: 1 }), { op: 'delete', n: 1 }, { op: 'send', n: 1 },
];
const SENT_BEFORE = 6;
const SENT = SENT_BEFORE + 40;

// The clients that exist: the program and its first arguments. Tasks 7 and 8 add theirs.
const programs = {
  peer: () => [peerBinary(), 'client'],
};
const names = ['peer', 'swift-linux', 'kotlin-jvm', 'android-emulator', 'manual'];

// A fault of the check's own side, never of the client.
class HarnessError extends Error {}

const say = text => console.log(text);
const show = code => (/^E_[A-Z0-9_]{1,46}$/.test(code) ? code : 'E_OTHER');
const peerBinary = () => join(process.env.CARGO_TARGET_DIR, 'release', 'm0-peer');

// A program that answers JSON lines. `ask` throws an Error whose message is a code.
class Lines {
  constructor([command, ...args], errors) {
    const log = openSync(errors, 'a', 0o600);
    this.child = spawn(command, args, { stdio: ['pipe', 'pipe', log] });
    closeSync(log);
    this.waiting = null;
    this.gone = new Promise(done => {
      this.child.once('close', done);
      this.child.once('error', done);
    });
    this.child.stdin.on('error', () => {});
    const answer = value => {
      this.waiting?.(value);
      this.waiting = null;
    };
    void this.gone.then(() => {
      this.dead = true;
      answer({ ok: false, code: 'E_ENDED' });
    });
    createInterface({ input: this.child.stdout }).on('line', line => {
      let value;
      try {
        value = JSON.parse(line);
      } catch {
        return; // a runtime's own chatter
      }
      if (value && typeof value.ok === 'boolean') answer(value);
    });
  }

  async ask(request, ms = OP_MS) {
    if (this.dead) throw new Error('E_ENDED');
    const timer = new AbortController();
    const reply = await Promise.race([
      new Promise(done => {
        this.waiting = done;
        this.child.stdin.write(`${JSON.stringify(request)}\n`);
      }),
      sleep(ms, { ok: false, code: 'E_NO_ANSWER' }, { signal: timer.signal }).catch(() => {}),
    ]);
    timer.abort();
    // A late answer would be taken for the next one's, so the program is done.
    if (reply.code === 'E_NO_ANSWER') this.child.kill('SIGKILL');
    if (reply.ok && reply.op !== request.op) throw new Error('E_WRONG_ANSWER');
    if (!reply.ok) throw new Error(show(reply.code));
    return reply;
  }

  async kill() {
    this.child.kill('SIGKILL');
    await this.gone;
  }

  async end() {
    this.child.stdin.end();
    await Promise.race([this.gone, sleep(5_000, null, { ref: false })]);
    await this.kill();
  }
}

// A client that is a program with the lines above.
class ProgramClient {
  constructor(command, dir) {
    this.command = [...command, '--secrets', join(dir, 'phone.json'), '--data', join(dir, 'client')];
    this.errors = join(dir, 'client.stderr');
    this.start();
  }

  start() {
    this.lines = new Lines(this.command, this.errors);
  }

  ask(request, ms) {
    return this.lines.ask(request, ms);
  }

  async restart() {
    await this.lines.kill();
    this.start();
  }

  end() {
    return this.lines.end();
  }
}

// A client in a person's hand. Each operation is a button; the ledger comes back as a file.
class ManualClient {
  constructor(dir) {
    this.file = join(dir, 'client-ledger.json');
    const run = `$M0_OUT/state/${basename(dir)}`;
    this.input = createInterface({ input: process.stdin });
    this.typed = this.input[Symbol.asyncIterator]();
    say(`Copy ${run}/phone.json into the app. A ledger goes to ${run}/client-ledger.json, as {"entries": […]} or the bare list.`);
    this.does = {
      sign_in: 'Sign in with the secrets file, and wait until the app says it is online',
      servers: 'Read the list. Type how many servers and how many channels it shows, for example: 1 1',
      send: n => `Press send ${n} times, and wait until every message is sent`,
      offline: 'Press offline',
      online: 'Press online',
      ledger: 'Press ledger, and copy the new file over',
    };
  }

  async prompt(text) {
    say(`>> ${text}. Then Enter; or type "failed".`);
    const { value, done } = await this.typed.next();
    if (done) throw new HarnessError('no more input');
    if (/^\s*failed/i.test(value)) throw new Error('E_PERSON_SAYS_FAILED');
    return value;
  }

  async ask({ op, n }) {
    const asked = Date.now();
    const text = this.does[op];
    const typed = await this.prompt(typeof text === 'function' ? text(n) : text);
    if (op === 'servers') {
      const [servers, channels] = typed.trim().split(/\s+/).map(Number);
      return { servers, channels };
    }
    if (op !== 'ledger') return {};
    // A ledger of an earlier step would hide what this one lost.
    while (!existsSync(this.file) || statSync(this.file).mtimeMs < asked) await this.prompt('There is no new ledger file yet: copy it again');
    try {
      const read = JSON.parse(readFileSync(this.file, 'utf8'));
      return { entries: Array.isArray(read) ? read : read.entries };
    } catch {
      throw new Error('E_BAD_LEDGER');
    }
  }

  async restart() {
    await this.prompt('Kill the app: swipe it away or stop its process. Start it again');
  }

  async end() {
    this.input.close();
  }
}

// Asks the peer. Its failures are the harness's.
async function peerDoes(peer, request, ms) {
  try {
    return await peer.ask(request, ms);
  } catch (e) {
    throw new HarnessError(`the peer: ${request.op}: ${e.message}`);
  }
}

const count = v => `sent ${v.sent}, missing ${v.missing}, doubled ${v.doubled}, out of order ${v.out_of_order}, unknown ${v.unknown}`;

// Compares the two ledgers until they agree or `ms` have passed. A person's ledger is one file: it is read once.
async function agree(peer, client, sent, ms) {
  const end = performance.now() + ms;
  for (;;) {
    const { entries } = await client.ask({ op: 'ledger' }, Math.max(1_000, end - performance.now()));
    let v;
    try {
      v = await peer.ask({ op: 'compare', shown: entries });
    } catch (e) {
      if (e.message === 'E_BAD_LEDGER') throw e;
      throw new HarnessError(`the peer: compare: ${e.message}`);
    }
    // Fewer sent than the script says would make the comparison easier than the check.
    if (v.sent !== sent) throw new HarnessError(`the peer's ledger holds ${v.sent} entries, not ${sent}`);
    const late = performance.now() > end && !(client instanceof ManualClient);
    if (v.clean && !late) return { entries, text: count(v) };
    if (late || client instanceof ManualClient) throw new Error(`the ledgers differ: ${count(v)}`);
    await sleep(500);
  }
}

// The six steps. Each answers a short text of counts, or throws.
function steps(peer, client, { offlineSeconds, killAtRandom }) {
  let last; // the client's ledger at the end of step 5
  return [
    ['sign in as a new device', async () => {
      await client.ask({ op: 'sign_in' });
      return 'signed in';
    }],
    ['the one server and its channel', async () => {
      const { servers, channels } = await client.ask({ op: 'servers' });
      if (servers !== 1 || channels !== 1) throw new Error(`servers ${Number(servers)}, channels ${Number(channels)}`);
      return 'servers 1, channels 1';
    }],
    ['three messages each way', async () => {
      await peerDoes(peer, { op: 'send', n: 3 });
      await agree(peer, client, 3, AGREE_MS);
      await client.ask({ op: 'send', n: 3 });
      try {
        await peer.ask({ op: 'wait', n: 3 });
      } catch (e) {
        if (e.message === 'E_TIMEOUT') throw new Error("the desktop does not show the client's messages");
        throw new HarnessError(`the peer: wait: ${e.message}`);
      }
      return (await agree(peer, client, SENT_BEFORE, AGREE_MS)).text;
    }],
    [`offline for ${offlineSeconds} s`, async () => {
      await client.ask({ op: 'offline' });
      const began = performance.now();
      for (const [i, work] of WORK.entries()) {
        await sleep(Math.max(0, began + (i / WORK.length) * offlineSeconds * 1000 - performance.now()));
        await peerDoes(peer, work);
      }
      await sleep(Math.max(0, began + offlineSeconds * 1000 - performance.now()));
      // A client that never went offline would pass step 5 without catching up.
      const { entries } = await client.ask({ op: 'ledger' });
      if (entries?.length !== SENT_BEFORE) throw new Error(`the client shows ${entries?.length} messages, not the ${SENT_BEFORE} from before`);
      return `the client shows ${entries.length} messages`;
    }],
    [`online, the ledgers agree within ${AGREE_MS / 1000} s`, async () => {
      const began = performance.now();
      if (killAtRandom) {
        // From 1 ms to 2 s, as often under 45 ms as over: a fast client catches up in a fraction of a second.
        const after = Math.round(2_000 ** Math.random());
        const cut = client.ask({ op: 'online' }).catch(() => {});
        await sleep(after);
        await client.restart();
        await cut;
        say(`   killed ${after} ms after "online"`);
      }
      await client.ask({ op: 'online' });
      if (client instanceof ManualClient) {
        say(`   the app has ${AGREE_MS / 1000} s to catch up; the next question comes then`);
        await sleep(AGREE_MS);
      }
      let agreed = await agree(peer, client, SENT, began + AGREE_MS - performance.now());
      const seconds = ((performance.now() - began) / 1000).toFixed(1);
      if (!(client instanceof ManualClient)) {
        await sleep(SETTLE_MS);
        agreed = await agree(peer, client, SENT, SETTLE_MS);
      }
      last = agreed.entries;
      return `${agreed.text}, within ${seconds} s`;
    }],
    ['killed and started again: the same ledger', async () => {
      await client.restart();
      const same = async () => {
        const { entries } = await client.ask({ op: 'ledger' });
        if (JSON.stringify(entries) !== JSON.stringify(last)) throw new Error('the ledger is another one');
      };
      await same(); // what the store holds
      await client.ask({ op: 'online' });
      await sleep(SETTLE_MS);
      await same();
      return `${last.length} entries, before and after going online`;
    }],
  ];
}

function options() {
  const { values } = parseArgs({
    options: {
      client: { type: 'string' }, lan: { type: 'string' }, 'offline-seconds': { type: 'string', default: String(CHECK_SECONDS) },
      'kill-at-random': { type: 'boolean', default: false },
    },
  });
  if (!names.includes(values.client)) throw new Error(`--client is one of ${names.join(', ')}`);
  if (values.client !== 'manual' && !programs[values.client]) throw new Error(`the client ${values.client} is not built yet`);
  if (!/^\d+$/.test(values['offline-seconds'])) throw new Error('--offline-seconds needs a number');
  if (!process.env.M0_OUT || !process.env.CARGO_TARGET_DIR) throw new Error('source scripts/env.sh first');
  if (!existsSync(peerBinary())) throw new Error('there is no m0-peer: m0cargo build -p m0-peer --release');
  return { name: values.client, lan: values.lan, offlineSeconds: Number(values['offline-seconds']), killAtRandom: values['kill-at-random'] };
}

async function main(given) {
  const state = join(process.env.M0_OUT, 'state');
  mkdirSync(state, { recursive: true, mode: 0o700 });
  const dir = mkdtempSync(join(state, 'check-b-'));
  const abort = new AbortController();
  for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP']) process.once(signal, () => abort.abort());
  let host;
  let peer;
  let client;
  let passed = 0;
  let status = 0;
  const stopped = new Promise((_, failed) => abort.signal.addEventListener('abort', () => failed(new HarnessError('stopped')), { once: true }));
  stopped.catch(() => {});
  const lost = () => new Promise((_, failed) => host.ended.then(e => failed(new HarnessError(`the host: ${e?.message ?? 'ended'}`))));
  const run = async () => {
    await start();
    await Promise.race([check(), lost()]);
  };
  const start = async () => {
    try {
      host = await startHost({ lan: given.lan, abort: abort.signal });
    } catch (e) {
      throw new HarnessError(`the host: ${e.message}`);
    }
    const { public: address, control, invites } = host;
    writeFileSync(join(dir, 'world.json'), JSON.stringify({ public: address, control, invites }), { mode: 0o600 });
    mkdirSync(join(dir, 'client'), { mode: 0o700 });
    peer = new Lines([peerBinary(), '--world', join(dir, 'world.json')], join(dir, 'peer.stderr'));
    await peerDoes(peer, { op: 'setup' }, SETUP_MS);
  };
  const check = async () => {
    client = given.name === 'manual' ? new ManualClient(dir) : new ProgramClient(programs[given.name](), dir);
    for (const [i, [what, step]] of steps(peer, client, given).entries()) {
      const began = performance.now();
      try {
        const text = await step();
        passed += 1;
        say(`${i + 1} passed  ${what}: ${text} (${((performance.now() - began) / 1000).toFixed(1)} s)`);
      } catch (e) {
        if (e instanceof HarnessError) throw e;
        say(`${i + 1} FAILED  ${what}: ${e.message}`);
        return;
      }
    }
  };
  try {
    await Promise.race([run(), stopped]);
    say(`${passed} of ${STEPS} steps passed: the number is ${STEPS - passed}`);
    if (passed < STEPS) status = 1;
  } catch (e) {
    if (!(e instanceof HarnessError)) throw e;
    say(`no number: ${e.message}`);
    status = 4;
  } finally {
    await client?.end();
    await peer?.end();
    await host?.stop();
    if (status) say(`the run's folder is kept: $M0_OUT/state/${basename(dir)}`);
    else rmSync(dir, { recursive: true, force: true });
  }
  if (status !== 4 && given.offlineSeconds < CHECK_SECONDS) {
    say(`NOT THE CHECK: offline for ${given.offlineSeconds} s, not ${CHECK_SECONDS}`);
    status = 3;
  }
  return status;
}

let given;
try {
  given = options();
} catch (e) {
  console.error(`check-b: ${e.message}`);
  process.exit(2);
}
process.exit(await main(given));
