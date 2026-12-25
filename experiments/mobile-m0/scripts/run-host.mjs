#!/usr/bin/env node
// Starts the test host (cmd/dilla-testhost) and keeps its clock on wall time: the host's own clock stands still, so
// without this no session and no ring ever expires. Prints one JSON line {"public","control","invites"} when it is up.
// SIGTERM, SIGINT or SIGHUP stops both, and the host also ends when this runner is killed.
// Usage: run-host.mjs [--lan <ip>] [--port 18443] [--sfu] [--tls <cert> <key>] [--data <dir>]
//   --lan   the public listener's address (default 127.0.0.1). The control listener always stays on 127.0.0.1.
//   --port  the public listener's port; 0 lets the host pick.
//   --sfu   LiveKit inside the host, on ports it picks.
//   --tls   a second public listener over TLS, on a port the host picks; with --sfu, calls reach LiveKit through it.
//           Its address goes to stderr: "tls wss://…".
//   --data  the instance's folder under $M0_OUT/state, kept afterwards (default: a new one, removed at the end).
// Source env.sh first. Exit: 0 stopped by a signal, 1 the host or its clock failed, 2 usage.
import { spawn } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, isIP } from 'node:net';
import { join, resolve, sep } from 'node:path';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

const START_MS = 60_000;
const STOP_MS = 15_000;
// The host answers a clock step only after the work its last requests left behind, which takes long while people sign up
// in parallel: a step may take a minute, and the clock is lost after several such.
const CLOCK_STEP_MS = 60_000;
const CLOCK_LOST_MS = 150_000;

function fromEnv(name) {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set: source scripts/env.sh first`);
  return value;
}

// The call flags of clients/desktop/dilla-client/src/testing/host/music.rs, `sfu_args`. The one-page web root is what
// makes the host name its own listener as the LiveKit address; the manifest is what dillad checks the page against.
function sfuArgs(data) {
  const web = join(data, 'web');
  mkdirSync(web, { recursive: true });
  writeFileSync(join(web, 'index.html'), '<!doctype html>');
  writeFileSync(join(web, 'dilla-manifest.json'),
    '{"v":1,"files":[{"path":"index.html","sha256":"fe26c59e91ac8de694b2531dc3bdc1b7faf471d3d7e4e00870af60f5f22897cb","size":15}]}');
  return ['-web-root', web, '-sfu', '-sfu-any-port', '-sfu-departure-timeout', '90'];
}

// Moves the host's clock to the wall clock and then on with it. A lead someone gave the clock on purpose is kept.
// After a step without an answer the host's clock is read again, because the step may have been made (that costs a lead
// the lost seconds). `lost` is called once when the clock could not be moved for CLOCK_LOST_MS: a host whose clock stands
// still must not go on unnoticed. Answers a function that stops following.
export async function followWallClock(control, lost) {
  const url = `${control}/debug/clock`;
  const wall = () => Math.floor(Date.now() / 1000);
  const request = async init => {
    const answer = await fetch(url, { ...init, signal: AbortSignal.timeout(CLOCK_STEP_MS) });
    if (!answer.ok) throw new Error(`the host's clock answered ${answer.status}`);
    return answer;
  };
  // Without "sweep": false every step forces a full sweep, which slows seeding.
  const advance = seconds => request({
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ seconds, sweep: false }),
  });

  let through; // the wall second the host's clock was last moved to
  const align = async () => {
    const { now } = await (await request()).json();
    const to = wall();
    if (to > now) await advance(to - now);
    through = to;
  };
  await align();
  let failingSince = null; // on the clock that stands still while the computer sleeps
  let stopped = false;
  let timer;
  const tick = async () => {
    const seconds = wall() - through;
    try {
      if (failingSince !== null) {
        await align();
      } else if (seconds > 0) {
        await advance(seconds);
        through += seconds;
      }
      failingSince = null;
    } catch {
      failingSince ??= performance.now();
      if (!stopped && performance.now() - failingSince > CLOCK_LOST_MS) {
        stopped = true;
        lost();
      }
    }
    if (!stopped) timer = setTimeout(tick, 250);
  };
  timer = setTimeout(tick, 250);
  return () => { stopped = true; clearTimeout(timer); };
}

// The host's three lines: `public …`, `control …` and DILLA_TESTKIT_INVITE=…. The rest of its output is read and dropped.
function addresses(child) {
  return new Promise((done, failed) => {
    const found = {};
    const timer = setTimeout(() => failed(new Error('dilla-testhost did not start in time')), START_MS);
    const end = f => value => { clearTimeout(timer); f(value); };
    child.once('error', end(failed));
    child.once('exit', code => end(failed)(new Error(`dilla-testhost exited while starting (${code})`)));
    createInterface({ input: child.stdout }).on('line', line => {
      const [, key, url] = /^(public|control|rtc-tls)\s+(\S+)/.exec(line) ?? [];
      if (key) found[key] = url;
      const codes = /DILLA_TESTKIT_INVITE=(\S+)/.exec(line)?.[1];
      if (codes) found.invites = codes.split(',');
      if (found.public && found.control && found.invites) end(done)(found);
    });
  });
}

// Refuses a port something else listens on: a host left behind would answer in this one's place.
function portIsFree(host, port) {
  return new Promise((done, failed) => {
    const probe = createServer();
    probe.once('error', e => failed(e.code !== 'EADDRINUSE' ? e
      : new Error(`port ${port} on ${host} is taken, perhaps by a test host left behind: \`lsof -iTCP:${port} -sTCP:LISTEN\` names it`)));
    probe.listen(port, host, () => probe.close(done));
  });
}

// A data folder is one host's at a time: two on one database would lose and double messages. Its host.pid says whose.
function claim(dir) {
  const file = join(dir, 'host.pid');
  if (existsSync(file)) {
    const pid = Number(readFileSync(file, 'utf8'));
    let runs = pid > 0;
    try {
      if (runs) process.kill(pid, 0);
    } catch {
      runs = false;
    }
    if (runs) throw new Error(`${dir} is in use by process ${pid}; if that is no test host, delete its host.pid`);
  }
  return pid => writeFileSync(file, `${pid}\n`);
}

// Ends the host when this process is gone, however it went: the pipe to this small shell closes with it. The shell has a
// session of its own, so what ends the runner's does not end it. `temporary` is a folder to remove afterwards, or ''.
function guard(pid, temporary) {
  // The command line names the host's own data folder, so it tells the host from a process that got its number later.
  const script = `is=$(ps -o args= -p "$1"); same() { [ -n "$is" ] && [ "$(ps -o args= -p "$1")" = "$is" ]; }
    read -r _; same "$1" && kill -TERM "$1"; i=0
    while same "$1" && [ $i -lt ${STOP_MS / 1000} ]; do sleep 1; i=$((i + 1)); done
    same "$1" && kill -KILL "$1"; [ -z "$2" ] || rm -rf -- "$2"`;
  const shell = spawn('/bin/sh', ['-c', script, 'm0-guard', String(pid), temporary], { detached: true, stdio: ['pipe', 'ignore', 'ignore'] });
  shell.on('error', () => {});
  shell.stdin.on('error', () => {});
  shell.unref();
  shell.stdin.unref();
  return () => shell.kill('SIGKILL');
}

// Starts the host. Options: lan, port, sfu, tls [cert, key], data, as the flags above, and `abort`, an AbortSignal that
// stops it, also while it starts. Answers { public, control,
// invites, tls, ended, stop() }: `tls` is the TLS listener's address or null, `ended` resolves when the host is gone,
// with null after stop() and otherwise with an Error.
export async function startHost({ lan = '127.0.0.1', port = 18443, sfu = false, tls = null, data = null, abort = null } = {}) {
  if (!isIP(lan) || lan === '0.0.0.0' || lan === '::') throw new Error('--lan needs the one address the phone reaches');
  const [bin, core, out] = ['DILLA_TESTHOST', 'DILLA_CORE_WASI', 'M0_OUT'].map(fromEnv);
  for (const file of [bin, core]) if (!existsSync(file)) throw new Error(`${file} is missing: build it as the README says`);
  const at = p => (isIP(lan) === 6 ? `[${lan}]:${p}` : `${lan}:${p}`);
  const state = join(out, 'state');
  mkdirSync(state, { recursive: true, mode: 0o700 });
  if (data && !resolve(data).startsWith(resolve(state) + sep)) throw new Error('--data needs a folder under $M0_OUT/state');
  if (port) await portIsFree(lan, port);
  const dir = data ? resolve(data) : mkdtempSync(join(state, 'host-'));
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  chmodSync(dir, 0o700);
  const claimed = claim(dir);

  const args = ['-listen', at(port), '-control', '127.0.0.1:0', '-log-level', 'warn', '-production-acl',
    '-core', core, '-data-dir', dir];
  if (sfu) args.push(...sfuArgs(dir));
  if (tls) args.push('-rtc-tls-listen', at(0), '-rtc-tls-cert', resolve(tls[0]), '-rtc-tls-key', resolve(tls[1]));
  const child = spawn(bin, args, { stdio: ['ignore', 'pipe', 'inherit'] });
  let unguard = () => {};
  if (child.pid) {
    unguard = guard(child.pid, data ? '' : dir);
    claimed(child.pid);
  }

  let unfollow = () => {};
  let fault = null;
  let stopping = false;
  const ended = new Promise(done => {
    const gone = code => {
      unfollow();
      unguard();
      rmSync(data ? join(dir, 'host.pid') : dir, { recursive: true, force: true });
      done(fault ?? (stopping ? null : new Error(`dilla-testhost exited (${code})`)));
    };
    child.once('exit', gone);
    child.once('error', gone);
  });
  const stop = async () => {
    stopping = true;
    unfollow();
    child.kill('SIGTERM');
    const kill = setTimeout(() => child.kill('SIGKILL'), STOP_MS);
    await ended;
    clearTimeout(kill);
  };
  if (abort?.aborted) void stop();
  abort?.addEventListener('abort', () => void stop(), { once: true });

  try {
    const found = await addresses(child);
    unfollow = await followWallClock(found.control, () => {
      fault = new Error("the host's clock could not be moved any more");
      void stop();
    });
    if (stopping) unfollow(); // stopped meanwhile
    return { public: found.public, control: found.control, invites: found.invites, tls: found['rtc-tls'] ?? null, ended, stop };
  } catch (e) {
    await stop();
    throw e;
  }
}

function options(argv) {
  // --tls takes two values, which parseArgs does not know: the key is the argument after the certificate.
  const args = [...argv];
  const i = args.indexOf('--tls');
  const tls = i < 0 ? null : args.splice(i, 3).slice(1);
  if (tls && (tls.length !== 2 || tls.some(f => f.startsWith('--')))) throw new Error('--tls needs <cert> <key>');
  const { values } = parseArgs({
    args,
    options: { lan: { type: 'string' }, port: { type: 'string' }, sfu: { type: 'boolean' }, data: { type: 'string' } },
  });
  if (values.port !== undefined && !(/^\d+$/.test(values.port) && Number(values.port) < 65536)) throw new Error('--port needs a port');
  return { ...values, port: values.port === undefined ? undefined : Number(values.port), tls };
}

async function main() {
  let given;
  try {
    given = options(process.argv.slice(2));
  } catch (e) {
    console.error(`run-host: ${e.message}`);
    process.exit(2);
  }
  const abort = new AbortController();
  for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP']) process.on(signal, () => abort.abort());
  let host;
  try {
    host = await startHost({ ...given, abort: abort.signal });
  } catch (e) {
    if (abort.signal.aborted) return;
    throw e;
  }
  if (host.tls) console.error(`tls ${host.tls}`);
  console.log(JSON.stringify({ public: host.public, control: host.control, invites: host.invites }));
  const fault = await host.ended;
  if (fault) throw fault;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().then(() => process.exit(0), e => {
    console.error(`run-host: ${e.message}`);
    process.exit(1);
  });
}
