#!/usr/bin/env node
// The hand-run check of spike (b), the same for every client. It starts the test host and the desktop peer itself, puts
// the client under test through the six steps of the go criterion, and counts how many it passed.
// Usage: check-b.mjs --client <peer|swift-linux|kotlin-jvm|android-emulator|manual> [--lan <ip>] [--port 18443]
//                    [--offline-seconds 600] [--kill-at-random]
//   --lan             the host's public address, for a phone on the same Wi-Fi (run-host.mjs).
//   --port            the host's public port; 0 lets it pick.
//   --offline-seconds how long step 4 lasts. Under 600 the run is for development only, and gives no number.
//   --kill-at-random  kills the client at a random moment of step 5, and starts it again. Not for `manual`.
// `--client cheat:<way>` runs one of the wrong clients of check-b.cheat.mjs, for check-b.test.mjs.
// Source env.sh first, and build the peer: m0cargo build -p m0-peer --release.
// Exit: 0 six of six, 1 a step failed, 2 usage, 3 NOT THE CHECK (offline for under 600 s, whatever the steps did), 4 the
// host, the peer or the check itself failed, which says nothing about the client: no number.
// Every run that ends otherwise than with 2 or 4 writes a measurement for record.mjs, named in its last lines. It carries the
// seconds the client really was offline, and record.mjs refuses it when they are too few.
//
// ## The contract of a client under test
//
// It is a program started with `--secrets <file> --data <dir>` at the end of its command line. The secrets file (mode
// 0600) holds server, username, password, recovery_key, totp_secret (base32, RFC 6238) and totp_last, the last 30-second
// counter whose code is spent. The program reads one JSON line at a time on stdin and answers each with one line on
// stdout, {"id", "op", "ok": true, …} or {"id", "op", "ok": false, "code": "E_…"}, with the question's id:
//   {"id":1,"op":"sign_in"}     as a new device; answers when it is online and in the channel's group
//   {"id":2,"op":"servers"}     "servers" and "channels": how many it lists
//   {"id":3,"op":"send","n":1}  answers when the server has the messages
//   {"id":4,"op":"offline"}     closes the connection; the program goes on running. The check asks the server for the
//                               whole time whether the device is connected
//   {"id":5,"op":"online"}      answers when connected; catching up may still go on
//   {"id":6,"op":"ledger"}      "entries": [[seq, hash, state], …], every message it shows, in the order shown. The state
//                               is "live", "edited" or "deleted". The hash is the first 8 bytes of a SHA-256 in
//                               hexadecimal: of the message's id, or for "edited" of the text shown now, in UTF-8. Deleted
//                               messages are in it, and what the client cannot read or has not sent yet is not
// Started again on the same data it is still signed in, but it **connects only at `online`**: until then `ledger` answers
// what the store holds. It ends when its stdin closes.
// No line carries text, names, ids or addresses. What the program writes to stderr goes to a file in the run's folder.
//
// A client that is not one process of this computer (podman, adb) brings its own `kill` and `alive` in `programs`, and is
// refused at the start without them: it might end tidily when its stdin closes, and pass as killed.
//
// What the look at the server's presence cannot see: messages fetched over HTTP without a gateway connection, an account the
// client has set invisible, and connections shorter than the time between two looks (about 1.1 s). A client that does one of
// these must also hide what it fetched to pass, because its ledger must be the one from before.
//
// An app in a person's hand (`manual`) has the operations as buttons. "Ledger" writes a file with "entries", "servers" and
// "channels", three times of the phone's clock in Unix milliseconds, "started_at" (the process), "online_at" (the **first**
// press of online or sign in since the last offline, sign-in or start; a press while already online leaves it. It is kept in
// the store, because it is asked for after a kill too) and "ledger_at", and "app": {"model",
// "system", "build": "debug"|"release", "app_build", "simulator"}.
import { execFile, execFileSync, spawn } from 'node:child_process';
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { release, type } from 'node:os';
import { basename, join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { aliveElsewhere, brokenKills, hostsOwn, killElsewhere } from './check-b.cheat.mjs';
import { aboutEmulator, appLives, killApp } from './emulator-b.mjs';
import { startHost } from './run-host.mjs';

const STEPS = 6;
const CHECK_SECONDS = 600;
const AGREE_MS = 60_000; // from "online" to equal ledgers
const SETTLE_MS = 3_000; // a message applied twice may show late
const OP_MS = 150_000;
const SETUP_MS = 300_000;
const KILL_MS = 15_000;
const PERSON_MS = 30 * 60_000;
const SKEW_MS = 5_000; // between the phone's clock and this one
// The server is asked every second, and an answer takes a little: a sighting is up to this much late.
const LOOK_MS = 2_000;
// A look that fails says nothing about the client, so few may: one in 50, and never 10 s without an answer. In 600 s that is
// at most 11 looks.
const FAILED_LOOKS = 1 / 50;
const GAP_MS = 10_000;
// The peer's work while the client is offline, in this order, spread over the time. An edited or deleted message keeps its
// place in a ledger, so the 40 sends are 40 entries. "newest" is a message sent while the client is offline: it meets the
// message and its change in one catch-up. The one deleted then may be left out: from server 0.6.0 on its author has the server's
// copy thrown away at once, so the client cannot know more than its place. "oldest" is one it has shown before. A moderator
// removes one of the client's own, which it has shown too: only the group's feed of removals tells it.
const send = { op: 'send', n: 1 };
// It comes first: once every device has acknowledged a message, the server's next sweep (one a minute) deletes it, and a server
// before 0.6.0 then refuses the removal. A sweep in the second before it ended such a run with E_REMOVAL_REJECTED and no number.
const WORK = [
  { op: 'remove', which: 'oldest' },
  ...Array(15).fill(send), { op: 'edit', which: 'oldest' }, { op: 'add_member' },
  ...Array(15).fill(send), { op: 'edit', which: 'newest' }, { op: 'remove_member' },
  ...Array(9).fill(send), { op: 'delete', which: 'newest' }, send,
];
// The one message that was sent and deleted while the client was away. It can learn the place of it and not the id (from server 0.6.0
// on), so its ledger may lack it. The peer knows which one by what it did itself, and `gone` counts it if it is missing.
const MAY_MISS = 1;
const SENT_BEFORE = 6;
const SENT = SENT_BEFORE + 40;

const m0 = fileURLToPath(new URL('..', import.meta.url));
const peerBinary = () => join(process.env.CARGO_TARGET_DIR, 'release', 'm0-peer');

// Each start has a container of its own: podman may still be deleting the last one.
let containers = 0;
const container = dir => `m0-swift-${basename(dir)}-${containers}`;
const podman = (...args) => new Promise(done => {
  execFile('podman', args, (error, stdout) => done({ code: error ? error.code ?? 1 : 0, stdout }));
});
// Whether the container runs. One that ended may exist for long after: podman takes its time to delete it.
export async function runs(name) {
  const { code, stdout } = await podman('ps', '--quiet', '--filter', `name=^${name}$`, '--filter', 'status=running');
  if (code) throw new HarnessError('podman does not answer');
  return stdout.trim() !== '';
}

// The clients that exist. `command(dir)`, asked for at each start, is the program and its first arguments; `dir` is the
// client's folder, where it may keep a container's id. `kill(dir)` ends the client itself and `alive(dir)` tells whether it
// still runs, both async; left out, with `local: true`, they mean the program's process group, which behind podman or adb is
// not the client. `measures` is what record.mjs needs: the criterion, the device, and `about(computer)` for the rest, from
// what thisComputer said at the start of the run: somebody may commit during it.
const programs = {
  peer: { command: () => [peerBinary(), 'client'], local: true },
  // Built before: swift.sh build -c release --product m0-client.
  'swift-linux': {
    command: dir => {
      containers += 1;
      return ['nice', '-n', '19', join(m0, 'scripts/swift.sh'), 'client', container(dir)];
    },
    kill: async dir => {
      const { code } = await podman('kill', container(dir));
      if (code && await runs(container(dir))) throw new Error('podman kill');
    },
    alive: dir => runs(container(dir)),
    measures: { id: 'b3', device: 'linux', about: computer => computer },
  },
  // Built before: m0gradle :client:installDist. No criterion asks for its number.
  'kotlin-jvm': { command: () => ['nice', '-n', '19', join(process.env.M0_OUT, 'gradle/client/install/client/bin/client')], local: true },
  // Built before: build-android.sh x86_64, m0gradle :spike:assembleMeasure. M0_SERIAL names the emulator.
  'android-emulator': {
    command: () => [process.execPath, join(m0, 'scripts/emulator-b.mjs')],
    kill: killApp,
    alive: appLives,
    measures: { id: 'b2', device: 'android-emulator', about: aboutEmulator },
  },
};
const names = ['peer', 'swift-linux', 'kotlin-jvm', 'android-emulator', 'manual'];

function programOf(name) {
  const way = /^cheat:([a-z-]+)$/.exec(name)?.[1];
  if (!way) return programs[name];
  const cheat = { command: () => [process.execPath, join(m0, 'scripts/check-b.cheat.mjs'), way] };
  if (way === 'undeclared') return cheat;
  if (way === 'without-alive') return { ...cheat, kill: killElsewhere };
  if (brokenKills[way]) return { ...cheat, kill: brokenKills[way], alive: aliveElsewhere };
  return way === 'elsewhere' ? { ...cheat, kill: killElsewhere, alive: aliveElsewhere } : { ...cheat, local: true };
}

// What a client under test on this computer runs on.
export const thisComputer = build => ({
  model: `${type()} ${process.arch}`, system: `${type()} ${release()}`, simulator: false, build,
  app_build: execFileSync('git', ['-C', m0, 'rev-parse', '--short', 'HEAD'], { encoding: 'utf8' }).trim(),
});

// Until `performance.now()` is `at`. A timer may fire a little early, and 599.9996 s are not 600.
export async function sleepUntil(at) {
  for (let left; (left = at - performance.now()) > 0;) await sleep(Math.ceil(left));
}

// The client did wrong: a step fails.
export class Failed extends Error {}
// The check's own side did: there is no number.
class HarnessError extends Error {}

const say = text => console.log(text);
const show = code => (/^E_[A-Z0-9_]{1,46}$/.test(code) ? code : 'E_OTHER');

// `promise`, or a Failed with `code` after `ms`.
async function within(promise, ms, code) {
  const timer = new AbortController();
  const late = sleep(ms, null, { signal: timer.signal }).then(() => { throw new Failed(code); });
  late.catch(() => {});
  try {
    return await Promise.race([promise, late]);
  } finally {
    timer.abort();
  }
}

// A program that answers JSON lines, in a process group of its own.
class Lines {
  constructor([command, ...args], errors) {
    const log = openSync(errors, 'a', 0o600);
    this.child = spawn(command, args, { stdio: ['pipe', 'pipe', log], detached: true });
    closeSync(log);
    this.waiting = new Map();
    this.asked = 0;
    // The exit, not the end of its output: something it started may hold that open.
    this.gone = new Promise(done => {
      this.child.once('exit', done);
      this.child.once('error', () => {
        this.neverRan = true;
        done();
      });
    });
    this.child.stdin.on('error', () => {});
    void this.gone.then(() => {
      this.dead = true;
      for (const answer of this.waiting.values()) answer({ ok: false, code: 'E_ENDED' });
    });
    createInterface({ input: this.child.stdout }).on('line', line => {
      let value;
      try {
        value = JSON.parse(line);
      } catch {
        return; // a runtime's own chatter
      }
      const answer = this.waiting.get(value?.id);
      if (answer && typeof value.ok === 'boolean') answer(value);
    });
  }

  async ask(request, ms = OP_MS) {
    if (this.neverRan) throw new HarnessError('the program cannot be started');
    if (this.dead) throw new Failed('E_ENDED');
    const id = this.asked += 1;
    try {
      const reply = await within(new Promise(done => {
        this.waiting.set(id, done);
        this.child.stdin.write(`${JSON.stringify({ id, ...request })}\n`);
      }), ms, 'E_NO_ANSWER');
      if (this.neverRan) throw new HarnessError('the program cannot be started');
      if (!reply.ok) throw new Failed(show(reply.code));
      return reply;
    } finally {
      this.waiting.delete(id);
    }
  }

  // Ends the program and shows that it is gone. A client elsewhere than in this process group is ended by its own `kill`.
  async kill({ kill, alive } = {}, dir) {
    const { pid } = this.child;
    if (!pid) return;
    const group = signal => {
      try {
        return process.kill(-pid, signal);
      } catch {
        return false;
      }
    };
    if (kill) {
      try {
        await within(kill(dir), KILL_MS, 'E_NOT_KILLED');
      } catch {
        // The command is the check's: that it hangs or fails says nothing about the client.
        throw new HarnessError("the client's kill command failed or hung");
      }
    }
    group('SIGKILL');
    const end = performance.now() + KILL_MS;
    while (group(0) || (alive && await within(alive(dir), KILL_MS, 'E_NOT_KILLED'))) {
      if (performance.now() > end) throw new Failed('E_NOT_KILLED');
      await sleep(50);
    }
    this.child.stdout.destroy();
  }

  async end(program, dir) {
    this.child.stdin.end();
    await Promise.race([this.gone, sleep(5_000)]);
    await this.kill(program, dir);
  }
}

// A client that is a program with the lines above.
class ProgramClient {
  constructor(program, dir) {
    this.program = program;
    this.dir = dir;
    this.errors = join(dir, 'client.stderr');
    this.about = program.measures?.about;
    this.start();
  }

  start() {
    const { program, dir } = this;
    this.lines = new Lines([...program.command(dir), '--secrets', join(dir, 'phone.json'), '--data', join(dir, 'data')], this.errors);
  }

  ask(request, ms) {
    return this.lines.ask(request, ms);
  }

  async ledger({ ms = OP_MS } = {}) {
    return (await this.ask({ op: 'ledger' }, ms)).entries;
  }

  kill() {
    return this.lines.kill(this.program, this.dir);
  }

  end() {
    return this.lines.end(this.program, this.dir);
  }
}

// Throws a HarnessError when a watch's looks prove nothing.
function enoughLooks({ samples, failed, gap_ms: gap }) {
  const looks = samples + failed;
  if (!samples) throw new HarnessError('no look at the server was answered');
  if (failed > Math.ceil(looks * FAILED_LOOKS)) throw new HarnessError(`${failed} of ${looks} looks failed`);
  if (gap > GAP_MS) throw new HarnessError(`${Math.round(gap / 1000)} s without a look at the server`);
}

// Judges a watch that should have seen nobody: a text, or a throw.
export function looked(watch) {
  const { samples, seen, failed } = watch;
  if (seen) throw new Failed(`the server saw the client connected in ${seen} of ${samples + failed} looks`);
  enoughLooks(watch);
  return `the server saw the client in none of ${samples} looks, ${failed} more failed`;
}

// Judges a ledger file an app wrote. `asked`, `onlineAsked` and `startAsked` are when the check asked for the ledger, for
// online and for a new start (null: it did not), `lastAt` the "ledger_at" before this one, `seenAt` when the server first saw
// the phone after "online" (null: not yet), all in Unix milliseconds. An honest press comes before the sighting.
// Answers why the file is not the one asked for, or null. Throws Failed when it is, and the client was too slow.
export function staleness(file, { asked, onlineAsked, startAsked, lastAt, inTime, seenAt, now }) {
  const { started_at: started, online_at: online, ledger_at: at } = file;
  if (![started, online, at].every(Number.isFinite)) return 'it has no times';
  if (at > now + SKEW_MS) return "the phone's clock is ahead";
  if (at < asked - SKEW_MS || at <= lastAt) return 'it is an old one';
  if (startAsked !== null && started < startAsked - SKEW_MS) return 'the app was not started again';
  if (started > at || online > at) return 'its times contradict each other';
  if (inTime) {
    if (online < onlineAsked - SKEW_MS) return '"online" was not pressed again';
    if (seenAt === null) return 'the server has not seen the phone connected';
    if (online - seenAt > LOOK_MS) {
      throw new Failed(`"online_at" is ${((online - seenAt) / 1000).toFixed(1)} s later than the server first saw the phone: it is not the first press, or the phone's clock is ahead`);
    }
    const start = seenAt - online > LOOK_MS ? online : Math.max(online, seenAt);
    if (at - start > AGREE_MS) throw new Failed(`the ledger was made ${Math.round((at - start) / 1000)} s after "online"`);
  }
  return null;
}

// A client in a person's hand. What the person types says only that the next question may come: every step rests on what
// the server sees, or on a file the app wrote.
class ManualClient {
  constructor(dir) {
    this.file = join(dir, 'client-ledger.json');
    const run = `$M0_OUT/state/${basename(dir)}`;
    this.input = createInterface({ input: process.stdin });
    this.typed = this.input[Symbol.asyncIterator]();
    this.onlineAsked = 0;
    this.startAsked = null;
    this.lastAt = 0;
    say(`Copy ${run}/phone.json into the app. A ledger goes to ${run}/client-ledger.json.`);
    this.does = {
      sign_in: 'Sign in with the secrets file, and wait until the app says it is online',
      send: n => `Press send ${n} times, and wait until every message is sent`,
      offline: 'Press offline',
    };
  }

  async prompt(text) {
    say(`>> ${text}. Then Enter; or type "failed".`);
    const { value, done } = await within(this.typed.next(), PERSON_MS, 'E_NO_ANSWER');
    if (done) throw new HarnessError('no more input');
    if (/^\s*failed/i.test(value)) throw new Failed('E_PERSON_SAYS_FAILED');
  }

  async ask({ op, n }) {
    if (op === 'online') {
      this.onlineAsked = Date.now();
      return this.prompt(`Press online. The ledger is wanted within ${AGREE_MS / 1000} s of it, as soon as the app has caught up`);
    }
    if (op === 'servers') {
      await this.ledger();
      return this.handed;
    }
    const text = this.does[op];
    return this.prompt(typeof text === 'function' ? text(n) : text);
  }

  async ledger({ inTime = false, sighted } = {}) {
    const asked = Date.now();
    let why = 'there is no file';
    for (let tries = 0; tries < 3; tries += 1) {
      await this.prompt(tries ? `That is not the ledger asked for: ${why}. Press ledger, and copy the new file over` : 'Press ledger, and copy the new file over');
      let file;
      try {
        file = JSON.parse(readFileSync(this.file, 'utf8'));
      } catch {
        continue;
      }
      const { onlineAsked, startAsked, lastAt } = this;
      why = staleness(file, { asked, onlineAsked, startAsked, lastAt, inTime, seenAt: inTime ? await sighted() : null, now: Date.now() });
      if (why) continue;
      this.lastAt = file.ledger_at;
      this.handed = file;
      return file.entries;
    }
    throw new Failed(`no ledger: ${why}`);
  }

  about = () => this.handed?.app;

  async kill() {
    this.startAsked = Date.now();
    await this.prompt('Kill the app: swipe it away or stop its process. Do not start it again yet');
  }

  start() {
    say('   Now start the app again. Do not press online before you are asked.');
  }

  async end() {
    this.input.close();
  }
}

// Asks the peer. Its failures are the harness's, except the codes in `clients`, which say what the client did wrong.
async function peerDoes(peer, request, { ms, clients = {} } = {}) {
  try {
    return await peer.ask(request, ms);
  } catch (e) {
    if (!(e instanceof Failed)) throw e;
    if (clients[e.message]) throw new Failed(clients[e.message]);
    throw new HarnessError(`the peer: ${request.op}: ${e.message}`);
  }
}

const count = v => `sent ${v.sent}, missing ${v.missing - v.gone}, gone ${v.gone}, doubled ${v.doubled}, out of order ${v.out_of_order}, stale ${v.stale}, unknown ${v.unknown}`;

// When the watch first saw the phone, or null. A fast app hands its ledger over before the next look, so this waits for one: the
// ledger's own time is written by then.
async function sighted(peer) {
  const end = performance.now() + GAP_MS;
  for (;;) {
    const { at } = await peerDoes(peer, { op: 'sighted' });
    if (at !== null || performance.now() > end) return at;
    await sleep(200);
  }
}

// Compares the two ledgers until they agree or `ms` have passed. For a person's client the times in its file count
// (`inTime`), because a person needs longer than the client.
async function agree(peer, client, sent, ms, inTime = false) {
  const end = performance.now() + ms;
  const person = client instanceof ManualClient;
  for (;;) {
    const entries = await client.ledger({ ms: Math.max(1_000, end - performance.now()), inTime, sighted: () => sighted(peer) });
    const v = await peerDoes(peer, { op: 'compare', shown: entries ?? null }, { clients: { E_BAD_LEDGER: 'E_BAD_LEDGER' } });
    // More can only be the client's: the peer's own messages are counted. Fewer would make the comparison easier.
    if (v.sent > sent) {
      const more = v.sent - sent;
      throw new Failed(`the desktop holds ${more} message${more > 1 ? 's' : ''} more than were sent`);
    }
    if (v.sent !== sent) throw new HarnessError(`the peer's ledger holds ${v.sent} entries, not ${sent}`);
    const late = performance.now() > end;
    if (v.clean && v.gone <= MAY_MISS && (person || !late)) return { entries, text: count(v) };
    if (late) throw new Failed(`the ledgers differ: ${count(v)}`);
    await sleep(500);
  }
}

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// The six steps. Each answers a short text of counts, or throws. `run.offlineSeconds` becomes the seconds really waited.
function steps(peer, client, { name, offlineSeconds, killAtRandom }, run) {
  const work = [...WORK, ...(hostsOwn[name] ?? [])];
  const person = client instanceof ManualClient;
  const present = () => peerDoes(peer, { op: 'present' }, { clients: { E_ABSENT: 'the server does not see the client connected' } });
  // From here to `watched` the server is asked every second whether the client is connected.
  const watch = () => peerDoes(peer, { op: 'watch' }, { clients: { E_PRESENT: 'the server still sees the client connected' } });
  const watched = async () => looked(await peerDoes(peer, { op: 'watched' }));
  // For a person's client the server's first sighting is looked for too, from before the question until the ledgers agree.
  const online = async judge => {
    if (person) await watch();
    await client.ask({ op: 'online' });
    const agreed = await judge();
    if (person) enoughLooks(await peerDoes(peer, { op: 'watched' }));
    return agreed;
  };
  let last; // the client's ledger, as the step before left it
  return [
    ['sign in as a new device', async () => {
      await client.ask({ op: 'sign_in' });
      await present();
      return 'signed in, and connected as the server sees it';
    }],
    ['the one server and its channel', async () => {
      const { servers, channels } = await client.ask({ op: 'servers' });
      if (servers !== 1 || channels !== 1) throw new Failed(`servers ${Number(servers)}, channels ${Number(channels)}`);
      return 'servers 1, channels 1';
    }],
    ['three messages each way', async () => {
      await peerDoes(peer, { op: 'send', n: 3 });
      await agree(peer, client, 3, AGREE_MS);
      await client.ask({ op: 'send', n: 3 });
      await peerDoes(peer, { op: 'wait', n: 3 }, { clients: { E_TIMEOUT: "the desktop does not show the client's messages" } });
      const agreed = await agree(peer, client, SENT_BEFORE, AGREE_MS);
      last = agreed.entries;
      return agreed.text;
    }],
    [`offline for ${offlineSeconds} s`, async () => {
      await present();
      await client.ask({ op: 'offline' });
      await watch();
      const began = performance.now();
      const until = seconds => sleepUntil(began + seconds * 1000);
      for (const [i, task] of work.entries()) {
        await until((i / work.length) * offlineSeconds);
        await peerDoes(peer, task);
      }
      await until(offlineSeconds);
      // Before the client is judged: what fails from here on fails after a full run.
      run.offlineSeconds = Math.floor((performance.now() - began) / 1000);
      const held = await client.ledger();
      const looks = await watched();
      if (!same(held, last)) throw new Failed('the client does not show the messages from before, and only those');
      return `${last.length} messages as before, and ${looks}`;
    }],
    [`online, the ledgers agree within ${AGREE_MS / 1000} s`, async () => {
      const began = performance.now();
      if (killAtRandom) {
        // From 1 ms to 2 s, as often under 45 ms as over: a fast client catches up in a fraction of a second.
        const after = Math.round(2_000 ** Math.random());
        const cut = client.ask({ op: 'online' }).catch(() => {});
        await sleep(after);
        await client.kill();
        await cut;
        client.start();
        const held = await client.ledger();
        say(`   killed ${after} ms after "online"; the store then held ${held?.length} of ${SENT}`);
      }
      let agreed = await online(() => agree(peer, client, SENT, began + AGREE_MS - performance.now(), true));
      const seconds = ((performance.now() - began) / 1000).toFixed(1);
      if (!person) {
        await sleep(SETTLE_MS);
        agreed = await agree(peer, client, SENT, SETTLE_MS);
      }
      last = agreed.entries;
      return person ? agreed.text : `${agreed.text}, within ${seconds} s`;
    }],
    ['killed and started again: the same ledger, then one more', async () => {
      await client.kill();
      await watch();
      // A client that has lost its last writes, or fetches them again before it answers, shows it here.
      await peerDoes(peer, { op: 'send', n: 1 });
      client.start();
      if (!same(await client.ledger(), last)) throw new Failed('the store holds another ledger than before the kill');
      await watched();
      let agreed = await online(() => agree(peer, client, SENT + 1, AGREE_MS, true));
      if (!person) {
        await sleep(SETTLE_MS);
        agreed = await agree(peer, client, SENT + 1, SETTLE_MS);
      }
      return `${last.length} from the store; ${agreed.text}`;
    }],
  ];
}

function options() {
  const { values } = parseArgs({
    options: {
      client: { type: 'string' }, lan: { type: 'string' }, port: { type: 'string' },
      'offline-seconds': { type: 'string', default: String(CHECK_SECONDS) }, 'kill-at-random': { type: 'boolean', default: false },
    },
  });
  const name = values.client ?? '';
  const given = { name, lan: values.lan, killAtRandom: values['kill-at-random'] };
  if (!names.includes(name) && !name.startsWith('cheat:')) throw new Error(`--client is one of ${names.join(', ')}`);
  if (name !== 'manual' && !programOf(name)) throw new Error(`the client ${name} is not built yet`);
  const program = programOf(name);
  if (name === 'android-emulator' && !process.env.M0_SERIAL) throw new Error('M0_SERIAL names the emulator: emulator-<port>');
  if (program && !program.local && !(program.kill && program.alive)) {
    throw new Error(`the client ${name} runs elsewhere and needs both \`kill\` and \`alive\` (or \`local: true\`)`);
  }
  if (name === 'manual' && given.killAtRandom) throw new Error('--kill-at-random is not for a person');
  for (const key of ['port', 'offline-seconds']) {
    if (values[key] !== undefined && !/^\d+$/.test(values[key])) throw new Error(`--${key} needs a number`);
  }
  if (!process.env.M0_OUT || !process.env.CARGO_TARGET_DIR) throw new Error('source scripts/env.sh first');
  if (!existsSync(peerBinary())) throw new Error('there is no m0-peer: m0cargo build -p m0-peer --release');
  return { ...given, port: values.port && Number(values.port), offlineSeconds: Number(values['offline-seconds']) };
}

async function main(given) {
  const state = join(process.env.M0_OUT, 'state');
  mkdirSync(state, { recursive: true, mode: 0o700 });
  // Two folders: the client is told of its own only.
  const dir = mkdtempSync(join(state, 'check-b-'));
  const mine = mkdtempSync(join(state, 'check-b-client-'));
  const abort = new AbortController();
  for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP']) process.once(signal, () => abort.abort());
  let host;
  let peer;
  let client;
  const computer = thisComputer('release');
  let passed = 0;
  let status = 0;
  const run = { offlineSeconds: 0 };
  const stopped = new Promise((_, failed) => abort.signal.addEventListener('abort', () => failed(new HarnessError('stopped')), { once: true }));
  stopped.catch(() => {});
  const lost = () => new Promise((_, failed) => host.ended.then(e => failed(new HarnessError(`the host: ${e?.message ?? 'ended'}`))));

  const start = async () => {
    try {
      host = await startHost({ lan: given.lan, port: given.port, abort: abort.signal });
    } catch (e) {
      throw new HarnessError(`the host: ${e.message}`);
    }
    const { public: address, control, invites } = host;
    writeFileSync(join(dir, 'world.json'), JSON.stringify({ public: address, control, invites }), { mode: 0o600 });
    mkdirSync(join(mine, 'data'), { mode: 0o700 });
    peer = new Lines([peerBinary(), '--world', join(dir, 'world.json')], join(dir, 'peer.stderr'));
    await peerDoes(peer, { op: 'setup' }, { ms: SETUP_MS });
    renameSync(join(dir, 'phone.json'), join(mine, 'phone.json'));
  };
  const check = async () => {
    client = given.name === 'manual' ? new ManualClient(mine) : new ProgramClient(programOf(given.name), mine);
    for (const [i, [what, step]] of steps(peer, client, given, run).entries()) {
      const began = performance.now();
      try {
        const text = await step();
        passed += 1;
        say(`${i + 1} passed  ${what}: ${text} (${((performance.now() - began) / 1000).toFixed(1)} s)`);
      } catch (e) {
        if (!(e instanceof Failed)) throw e;
        say(`${i + 1} FAILED  ${what}: ${e.message}`);
        return;
      }
    }
  };

  const short = given.offlineSeconds < CHECK_SECONDS;
  try {
    await Promise.race([(async () => {
      await start();
      await Promise.race([check(), lost()]);
    })(), stopped]);
    const full = run.offlineSeconds >= CHECK_SECONDS;
    say(`${passed} of ${STEPS} steps passed${full ? `: the number is ${STEPS - passed}` : ''}`);
    if (!full && !short) say(`no number: the client failed after ${run.offlineSeconds} of ${CHECK_SECONDS} s offline`);
    status = passed < STEPS ? 1 : 0;
    const measures = given.name === 'manual' ? { id: 'b1', device: 'iphone' } : programOf(given.name).measures ?? {};
    const file = `${dir}.measurement.json`;
    writeFileSync(file, `${JSON.stringify({
      id: measures.id ?? null, device: measures.device ?? null, app_build: computer.app_build, ...await client.about?.(computer), measured: STEPS - passed, unit: 'count', n: 1,
      offline_seconds: run.offlineSeconds, planned_offline_seconds: given.offlineSeconds, client: given.name, kill_at_random: given.killAtRandom,
    })}\n`, { mode: 0o600 });
    say(`for record.mjs: $M0_OUT/state/${basename(file)}`);
  } catch (e) {
    // An error nobody foresaw may name a path: its text stays in the run's folder.
    if (!(e instanceof HarnessError)) writeFileSync(join(dir, 'check.stderr'), String(e?.stack), { mode: 0o600 });
    say(`no number: ${e instanceof HarnessError ? e.message : 'a fault in the check itself, see check.stderr'}`);
    status = 4;
  } finally {
    const programs = [[client, 'the client'], [peer, 'the peer']];
    for (const [it, what] of programs) await it?.end().catch(e => say(`${what} may still run: ${e.message}`));
    await host?.stop();
    if (status) {
      say(`the run's folders are kept: $M0_OUT/state/${basename(dir)} and ${basename(mine)}`);
    } else {
      rmSync(dir, { recursive: true, force: true });
      rmSync(mine, { recursive: true, force: true });
    }
  }
  if (status !== 4 && short) {
    say(`NOT THE CHECK: offline for ${given.offlineSeconds} s, not ${CHECK_SECONDS}: no number`);
    status = 3;
  }
  return status;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  let given;
  try {
    given = options();
  } catch (e) {
    console.error(`check-b: ${e.message}`);
    process.exit(2);
  }
  process.exit(await main(given));
}
