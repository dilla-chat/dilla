import { spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import {
  copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, readlinkSync, realpathSync, renameSync, rmSync, symlinkSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { createSocket } from 'node:dgram';
import * as nodeFs from 'node:fs';
import { basename, dirname, join } from 'node:path';

/**
 * The side-effecting helpers of scripts/ci-local.mjs, each taking its directories as arguments so the tests drive them
 * in a temporary directory: the job environment, the go-release snapshot, the clean tree and the
 * port probe.
 */

// ---------------------------------------------------------------- the job environment

/**
 * Variables a caller's shell may carry that change what a test touches or where a build goes. CI sets none of them
 * unless the workflow says so, so every job starts without them and gets only what the workflow sets:
 * - DILLA_*: the test switches (DILLA_TEST_PG points the store and API tests at a server they CREATE/DROP databases on,
 *   DILLA_TESTKIT, DILLA_METRICS_TOKEN, the e2e port pins, …);
 * - PG* and DATABASE_URL: libpq and driver defaults;
 * - GO, NPM, CARGO, WASM_PACK, CARGO_TARGET_DIR: the e2e helpers' tool overrides and cargo's output directory;
 * - GITHUB_ACTIONS: plumbing for a future calibrated stall rule, under which a test would fail on GitHub where ci-local
 *   lists it as inconclusive; no test writes markers or reads it yet.
 */
export const SCRUBBED_ENV = /^(DILLA_[A-Z0-9_]*|PG[A-Z0-9_]*|DATABASE_URL|GO|NPM|CARGO|WASM_PACK|CARGO_TARGET_DIR|GITHUB_ACTIONS)$/;

/** The caller's environment without SCRUBBED_ENV. */
export function scrubEnv(env) {
  const out = {};
  for (const [k, v] of Object.entries(env)) if (!SCRUBBED_ENV.test(k)) out[k] = v;
  return out;
}

/**
 * Where Go puts its temp files: the caller's GOTMPDIR, else a short directory under /var/tmp (disk-backed; /tmp may be a
 * small RAM disk that parallel -race links fill). Short, because a test's Unix socket path is limited to 108 bytes.
 * Null leaves Go's default.
 */
export function goTmpDir({ env, uid, exists }) {
  if (env.GOTMPDIR) return env.GOTMPDIR;
  return exists('/var/tmp') ? `/var/tmp/dci-${uid}` : null;
}

// ---------------------------------------------------------------- the go-release snapshot

const marker = (snapDir, p) => join(snapDir, `${p.replaceAll('/', '__')}.pending.json`);
const copyOf = (snapDir, p) => join(snapDir, p.replaceAll('/', '__'));

/**
 * Copies `<root>/<p>` aside before a job that rewrites it. The pending marker is written only once the copy is complete,
 * so a marker always names a whole snapshot; a marker left by a run that died is restored first (recoverSnapshots).
 */
export function takeSnapshot(root, snapDir, p) {
  recoverSnapshots(root, snapDir);
  mkdirSync(snapDir, { recursive: true });
  const from = join(root, p);
  const to = copyOf(snapDir, p);
  rmSync(to, { recursive: true, force: true });
  const existed = existsSync(from);
  if (existed) cpSync(from, to, { recursive: true, verbatimSymlinks: true });
  const m = marker(snapDir, p);
  writeFileSync(`${m}.tmp`, JSON.stringify({ path: p, existed }));
  renameSync(`${m}.tmp`, m);
}

/**
 * Puts `<root>/<p>` back as the snapshot holds it: copied beside it, then swapped in by rename, so a failed copy leaves
 * the tree as it was and the marker in place for the next run.
 */
export function restoreSnapshot(root, snapDir, p) {
  const m = marker(snapDir, p);
  if (!existsSync(m)) return false;
  const { existed } = JSON.parse(readFileSync(m, 'utf8'));
  const target = join(root, p);
  const tag = `${process.pid}-${randomBytes(4).toString('hex')}`;
  const incoming = join(dirname(target), `.${basename(target)}.ci-local-restore-${tag}`);
  const outgoing = join(dirname(target), `.${basename(target)}.ci-local-old-${tag}`);
  if (existed) cpSync(copyOf(snapDir, p), incoming, { recursive: true, verbatimSymlinks: true });
  if (existsSync(target)) renameSync(target, outgoing);
  if (existed) renameSync(incoming, target);
  rmSync(outgoing, { recursive: true, force: true });
  rmSync(m, { force: true });
  rmSync(copyOf(snapDir, p), { recursive: true, force: true });
  return true;
}

/** Restores every snapshot a run left pending (it died during go-release) and removes half-done restore copies. */
export function recoverSnapshots(root, snapDir) {
  const restored = [];
  if (!existsSync(snapDir)) return restored;
  for (const f of readdirSync(snapDir)) {
    if (!f.endsWith('.pending.json')) continue;
    const { path } = JSON.parse(readFileSync(join(snapDir, f), 'utf8'));
    for (const sib of existsSync(dirname(join(root, path))) ? readdirSync(dirname(join(root, path))) : []) {
      // Half-done restore copies: the snapshot, which the marker vouches for, is restored whole below instead.
      if (sib.startsWith(`.${basename(path)}.ci-local-restore-`) || sib.startsWith(`.${basename(path)}.ci-local-old-`)) {
        rmSync(join(dirname(join(root, path)), sib), { recursive: true, force: true });
      }
    }
    if (restoreSnapshot(root, snapDir, path)) restored.push(path);
  }
  return restored;
}

// ---------------------------------------------------------------- the clean tree

/**
 * A copy of `files` (paths relative to `root`) in `dir`, a git index over them, and `root`'s node_modules linked in:
 * what a runner's checkout plus npm ci holds, without local build output.
 */
export function buildCleanTree(root, dir, files) {
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  for (const f of files) {
    const from = join(root, f);
    let st;
    try { st = lstatSync(from); } catch { continue; }
    mkdirSync(dirname(join(dir, f)), { recursive: true });
    if (st.isSymbolicLink()) symlinkSync(readlinkSync(from), join(dir, f));
    else if (st.isFile()) copyFileSync(from, join(dir, f));
  }
  if (existsSync(join(root, 'node_modules'))) symlinkSync(join(root, 'node_modules'), join(dir, 'node_modules'));
  const git = (a) => {
    const r = spawnSync('git', a, { cwd: dir, encoding: 'utf8' });
    if (r.status !== 0) throw new Error(`git ${a.join(' ')} in the clean tree failed: ${r.stderr}`);
  };
  git(['init', '-q']);
  // The node_modules link is a file to git (`/node_modules/` ignores only a directory): keep it out of the index.
  writeFileSync(join(dir, '.git', 'info', 'exclude'), '/node_modules\n', { flag: 'a' });
  git(['add', '-A']);
  // HEAD must name this copy's own files, not the source repository's commit: the checkout a runner builds is one commit
  // of exactly these files, and the tests that read `git rev-parse HEAD` compare against it.
  git(['-c', 'user.name=ci-local', '-c', 'user.email=ci-local@localhost', '-c', 'commit.gpgsign=false', 'commit', '-q', '--allow-empty', '--no-verify', '-m', 'ci-local clean tree']);
  return dir;
}

// ---------------------------------------------------------------- ports

function probe(kind, port) {
  return new Promise((done) => {
    if (kind === 'tcp') {
      const srv = createServer();
      srv.once('error', () => done(false));
      srv.listen({ port, host: '127.0.0.1', exclusive: true }, () => srv.close(() => done(true)));
    } else {
      const sock = createSocket('udp4');
      sock.once('error', () => { sock.close(); done(false); });
      sock.bind({ port, address: '127.0.0.1', exclusive: true }, () => sock.close(() => done(true)));
    }
  });
}

/** The ports of [from, to] (TCP, and UDP where `udp`) that something on this machine already binds. */
export async function busyPorts(from, to, { udp = false } = {}) {
  const busy = [];
  for (let port = from; port <= to; port += 64) {
    const batch = [];
    for (let p = port; p <= Math.min(to, port + 63); p++) {
      batch.push(probe('tcp', p).then((ok) => (ok ? null : `${p}/tcp`)));
      if (udp) batch.push(probe('udp', p).then((ok) => (ok ? null : `${p}/udp`)));
    }
    busy.push(...(await Promise.all(batch)).filter(Boolean));
  }
  return busy;
}

// ---------------------------------------------------------------- the target/ cap

const GIB = 2 ** 30;

/** The cap in bytes from DILLA_TARGET_CAP_GB (default 120 GiB); 0 means no cap. */
export function targetCapBytes(env = process.env, warn = console.warn) {
  const raw = env.DILLA_TARGET_CAP_GB;
  if (raw === undefined || raw === '') return 120 * GIB;
  const gb = Number(raw);
  if (Number.isFinite(gb) && gb >= 0) return gb * GIB;
  warn('target cap: DILLA_TARGET_CAP_GB is not a number of GiB (0 or more); using 120');
  return 120 * GIB;
}

/**
 * Whether a process named cargo or rustc runs with its cwd, or an argument, under `root`. The match is on the process
 * name (/proc/<pid>/comm), so this node process and the shell that started it never count. Unreadable processes are
 * ignored; without /proc (not Linux) the answer is false.
 */
export function cargoBusy(root) {
  let pids;
  try {
    pids = readdirSync('/proc').filter((d) => /^\d+$/.test(d));
  } catch {
    return false;
  }
  // /proc reports real paths, so compare against the real root without a trailing slash.
  let base;
  try { base = realpathSync(root); } catch { base = root; }
  base = base.replace(/\/+$/, '');
  const under = (p) => p === base || p.startsWith(`${base}/`);
  for (const pid of pids) {
    try {
      const comm = readFileSync(`/proc/${pid}/comm`, 'utf8').trim();
      if (comm !== 'cargo' && comm !== 'rustc') continue;
      if (under(readlinkSync(`/proc/${pid}/cwd`))) return true;
      if (readFileSync(`/proc/${pid}/cmdline`, 'utf8').split('\0').some(under)) return true;
    } catch { /* gone, or not ours to read */ }
  }
  return false;
}

/** Whether `p` is a symlink; a missing path is not. */
function isLink(p, fs) {
  try { return fs.lstatSync(p).isSymbolicLink(); } catch { return false; }
}

/**
 * Every file under `dir` as { path, blocks, mtimeMs, key, nlink }, where blocks is the disk use in bytes (st_blocks * 512)
 * and key names the inode (dev:ino): the links of one inode share a key, so a caller counts it once.
 */
function filesUnder(dir, fs) {
  const out = [];
  if (isLink(dir, fs)) return out;
  const walk = (d) => {
    let names;
    try { names = fs.readdirSync(d); } catch { return; }
    for (const n of names) {
      const path = join(d, n);
      let st;
      try { st = fs.lstatSync(path); } catch { continue; }
      if (st.isDirectory()) walk(path);
      else out.push({ path, blocks: st.blocks * 512, mtimeMs: st.mtimeMs, key: `${st.dev}:${st.ino}`, nlink: st.nlink });
    }
  };
  walk(dir);
  return out;
}

/**
 * What the sweep and the cap never remove, so that neither causes a native rebuild: the artifacts of the expensive native
 * crates (rlib, rmeta, so, a, and anything else hashed in deps/), plus those of any crate whose build/ output is over
 * 100 MB. Names are compared with hyphens as underscores, with and without the `lib` prefix of a library file.
 */
const PINNED_NATIVE = /^(?:(?:webrtc_sys|libwebrtc|ring)(?:_|$)|(?:livekit|opus|aws_lc|openssl|libyuv|deepfilter))/;
const BIG_BUILD_BYTES = 100 * 1024 * 1024;

/** The names (underscored) of the crates whose target/debug/build/<crate>-<hash> output is over 100 MB. */
function bigBuildCrates(debug, fs) {
  const big = new Set();
  const build = join(debug, 'build');
  let dirs;
  try { dirs = fs.readdirSync(build); } catch { return big; }
  for (const d of dirs) {
    const m = /^(.*)-[0-9a-f]{16}$/.exec(d);
    if (m === null) continue;
    if (uniqueSize(filesUnder(join(build, d), fs)) > BIG_BUILD_BYTES) big.add(m[1].replaceAll('-', '_'));
  }
  return big;
}

/** Whether the deps stem (`libring`, `webrtc-sys`, ...) belongs to the pinned set. */
function stemPinned(stem, big) {
  const raw = stem.replaceAll('-', '_');
  const bare = raw.startsWith('lib') ? raw.slice(3) : raw;
  return PINNED_NATIVE.test(raw) || PINNED_NATIVE.test(bare) || big.has(raw) || big.has(bare);
}

/** The workspace crates' names (underscored): dilla-* by convention, plus every `[workspace] members` package name. */
function workspaceCrates(root, fs) {
  const names = new Set();
  let members = [];
  try {
    const toml = fs.readFileSync(join(root, 'Cargo.toml'), 'utf8');
    const list = /members\s*=\s*\[([^\]]*)\]/.exec(toml);
    members = list === null ? [] : [...list[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  } catch { /* no Cargo.toml: only the dilla- convention */ }
  for (const m of members) {
    try {
      const toml = fs.readFileSync(join(root, m, 'Cargo.toml'), 'utf8');
      const name = /\[package\][^[]*?\bname\s*=\s*"([^"]+)"/.exec(toml)?.[1];
      if (name) names.add(name.replaceAll('-', '_'));
    } catch { /* a member without a manifest */ }
  }
  return names;
}

const HASHED = /^(.*)-([0-9a-f]{16})(\..*)?$/;

/** Every file of `dir`'s deps as { f, stem, ext } for the `<stem>-<16 hex><ext>` ones; the rest are not hashed outputs. */
function hashedDeps(deps) {
  const out = [];
  for (const f of deps) {
    const m = HASHED.exec(basename(f.path));
    if (m !== null) out.push({ f, stem: m[1], hash: m[2], ext: m[3] ?? '' });
  }
  return out;
}

function uniqueSize(files) {
  const seen = new Set();
  let total = 0;
  for (const f of files) {
    if (seen.has(f.key)) continue;
    seen.add(f.key);
    total += f.blocks;
  }
  return total;
}

/**
 * The files of target/debug/deps that a newer build made useless: pinned stems never; executables; `.d` files of workspace
 * crates and of executables; rlib/rmeta of workspace crates. A dependency's rlib/rmeta is never here: one dependency
 * built with two feature sets or profiles has two live hashes. Within a (stem, extension, flavour) class the newest file
 * stays. The flavour of an rmeta or .d is "full" when an rlib or executable of the same hash exists (a build) and "light"
 * when none does (a cargo check or clippy), so a check output and a build output never supersede each other.
 */
function supersededDeps(root, debug, fs) {
  const deps = join(debug, 'deps');
  if (isLink(deps, fs)) return [];
  const hashed = hashedDeps(filesUnder(deps, fs));
  const big = bigBuildCrates(debug, fs);
  const workspace = workspaceCrates(root, fs);
  const isWorkspace = (stem) => {
    const bare = stem.startsWith('lib') ? stem.slice(3) : stem;
    return bare.startsWith('dilla_') || workspace.has(bare) || workspace.has(stem);
  };
  const isExec = (ext) => ext === '' || ext === '.exe';
  const execStems = new Set(hashed.filter((h) => isExec(h.ext)).map((h) => h.stem));
  const full = new Set(hashed.filter((h) => isExec(h.ext) || h.ext === '.rlib').map((h) => `${h.stem}\0${h.hash}`));
  // Test executables are named after the test file, so two crates can share a stem. The owning crate is read from the
  // executable's own .d (its first rule lists the test's root source); without a readable one the executable is never swept.
  const ownerOf = (h) => {
    try {
      const d = fs.readFileSync(join(deps, `${h.stem}-${h.hash}.d`), 'utf8');
      const first = /^[^\n]*?:\s+(\S+)/.exec(d)?.[1];
      if (first === undefined || !first.startsWith('/')) return null;
      for (let dir = dirname(first); dir !== dirname(dir); dir = dirname(dir)) {
        if (fs.existsSync(join(dir, 'Cargo.toml'))) return dir;
      }
    } catch { /* no .d: no owner */ }
    return null;
  };
  const owner = new Map();
  const execLike = (h) => isExec(h.ext) || (h.ext === '.d' && execStems.has(h.stem));
  for (const h of hashed) if (execLike(h)) owner.set(h, ownerOf(h));
  const sweepable = hashed.filter((h) => {
    const { stem, ext } = h;
    if (stemPinned(stem, big)) return false;
    if (execLike(h)) return owner.get(h) !== null;
    if (ext === '.rlib' || ext === '.rmeta') return isWorkspace(stem);
    if (ext === '.d') return isWorkspace(stem);
    return false;
  });
  const classOf = (h) => `${h.stem}\0${h.ext}\0${owner.get(h) ?? ''}\0${full.has(`${h.stem}\0${h.hash}`) ? 'full' : 'light'}`;
  const newest = new Map();
  for (const h of sweepable) {
    const k = classOf(h);
    const best = newest.get(k);
    if (best === undefined || h.f.mtimeMs > best.f.mtimeMs) newest.set(k, h);
  }
  return sweepable.filter((h) => newest.get(classOf(h)) !== h).map((h) => h.f);
}

/**
 * Removes the build output a newer build made useless, and nothing else: target/debug/incremental, and in target/debug/deps
 * an older hash of the same stem when a newer one exists, for test and bin executables, their `.d` files and the
 * rlib/rmeta of workspace crates. The newest of any stem stays; so does everything pinned (see PINNED_NATIVE), every
 * build/ and .fingerprint/ dir, target/release and target/ci-local. A running cargo (busy()) makes it change nothing.
 * Sizes are logical bytes (st_blocks), not what btrfs-zstd stores on disk.
 */
export function sweepTarget({ root, busy, fs = nodeFs }) {
  const target = join(root, 'target');
  const debug = join(target, 'debug');
  if (isLink(target, fs) || isLink(debug, fs)) return { before: 0, after: 0, removed: 0, skipped: 'symlink' };
  const sizeOf = () => uniqueSize(filesUnder(target, fs));
  const before = sizeOf();
  if (busy()) return { before, after: before, removed: 0, skipped: 'busy' };
  let removed = 0;
  const incremental = join(debug, 'incremental');
  if (!isLink(incremental, fs)) {
    removed += filesUnder(incremental, fs).length;
    fs.rmSync(incremental, { recursive: true, force: true });
  }
  for (const f of supersededDeps(root, debug, fs)) {
    fs.rmSync(f.path, { force: true });
    removed++;
  }
  return { before, after: sizeOf(), removed };
}

/**
 * Sweeps (see sweepTarget), then brings `<root>/target` under `capBytes`, stopping as soon as it is: files of
 * target/debug/deps whose newer hash exists, then files of target/debug/deps and target/debug/examples, oldest first.
 * The pinned set, target/ci-local, target/release and build/ are never touched. A cap of 0 turns the whole thing off,
 * the sweep included. A running cargo (busy()) makes it change nothing.
 */
export function capTarget({ root, capBytes, busy, fs = nodeFs }) {
  const target = join(root, 'target');
  const sizeOf = () => uniqueSize(filesUnder(target, fs));
  if (capBytes <= 0) {
    const size = isLink(target, fs) || isLink(join(target, 'debug'), fs) ? 0 : sizeOf();
    return { before: size, after: size, removed: 0, swept: 0, capped: 0 };
  }
  const swept = sweepTarget({ root, busy, fs });
  if (swept.skipped) return { ...swept, swept: 0, capped: 0 };
  const sizeAfterSweep = swept.after;
  const done = (after, capped) => ({ before: swept.before, after, removed: swept.removed + capped, swept: swept.removed, capped });
  if (sizeAfterSweep <= capBytes) return done(sizeAfterSweep, 0);
  let size = sizeAfterSweep;
  let capped = 0;
  // Links each inode still has: removing a link frees the blocks only when it was the last one.
  const links = new Map();
  const drop = (f) => {
    fs.rmSync(f.path, { force: true });
    const left = (links.get(f.key) ?? f.nlink) - 1;
    links.set(f.key, left);
    if (left <= 0) size -= f.blocks;
    capped++;
  };
  const debug = join(target, 'debug');
  const big = bigBuildCrates(debug, fs);
  const unpinned = (f) => {
    const m = HASHED.exec(basename(f.path));
    return m === null || !stemPinned(m[1], big);
  };
  const deps = filesUnder(join(debug, 'deps'), fs).filter(unpinned);
  // The first pass takes only what the sweep would: superseded workspace output. Dependency artifacts wait for the fallback.
  const stale = supersededDeps(root, debug, fs);
  stale.sort((a, b) => a.mtimeMs - b.mtimeMs);
  for (const f of stale) {
    if (size <= capBytes) break;
    drop(f);
  }
  if (size > capBytes) {
    const left = [...deps, ...filesUnder(join(debug, 'examples'), fs).filter(unpinned)].filter((f) => fs.existsSync(f.path));
    left.sort((a, b) => a.mtimeMs - b.mtimeMs);
    for (const f of left) {
      if (size <= capBytes) break;
      drop(f);
    }
  }
  return done(sizeOf(), capped);
}

const gib = (n) => `${Math.round(n / GIB)}G`;

/** Runs the sweep and the cap for `root` with the env's setting and returns the one log line, or null when the cap is off. */
export function runTargetCap(root, env = process.env, busy = () => cargoBusy(root)) {
  const capBytes = targetCapBytes(env);
  if (capBytes === 0) return null;
  const r = capTarget({ root, capBytes, busy });
  if (r.skipped === 'symlink') return 'target sweep+cap: skipped, target/debug is a symlink';
  if (r.skipped === 'busy') return 'target sweep+cap: skipped, cargo is running';
  return `target sweep+cap ${gib(capBytes)} (logical bytes; btrfs zstd stores about a third): ${gib(r.before)} -> ${gib(r.after)} (swept ${r.swept} files, capped ${r.capped} files)`;
}
