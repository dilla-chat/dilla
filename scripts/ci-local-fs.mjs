import { spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import {
  copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, readlinkSync, realpathSync, renameSync, rmSync, symlinkSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { createSocket } from 'node:dgram';
import * as nodeFs from 'node:fs';
import { basename, dirname, isAbsolute, join, relative } from 'node:path';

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

/** Whether `p` is a directory itself, not a link to one; a missing path is not. */
function isDir(p, fs) {
  try { return fs.lstatSync(p).isDirectory(); } catch { return false; }
}

/** The names in the directory `d`; none when it is missing, unreadable, or a link. */
function namesIn(d, fs) {
  if (!isDir(d, fs)) return [];
  try { return fs.readdirSync(d); } catch { return []; }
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
 * What the sweep and the cap never remove, so that neither causes a native rebuild: the artifacts of the expensive native
 * crates (rlib, rmeta, so, a, and anything else hashed in deps/; every unit directory of their packages), plus those of
 * any crate whose build script's output is over 100 MB. Names are compared with hyphens as underscores, with and without
 * the `lib` prefix of a library file.
 */
const PINNED_NATIVE = /^(?:(?:webrtc_sys|libwebrtc|ring)(?:_|$)|(?:livekit|opus|aws_lc|openssl|libyuv|deepfilter))/;
const BIG_BUILD_BYTES = 100 * 1024 * 1024;

const underscored = (name) => name.replaceAll('-', '_');

/**
 * The names (underscored) of the crates whose build script's output is over 100 MB. Before Rust 1.100 that output is a
 * target/debug/build/<crate>-<hash> dir. Since 1.100 it is a unit directory of build/<package>/ that reads as a build
 * script's: the compiled script, or its run, whose out/ is the script's OUT_DIR. A unit that cannot be read counts for
 * nothing here, however big: it is not known to be a build script's, and one such unit must not pin its package.
 */
function bigBuildCrates(debug, units, fs) {
  const big = new Set();
  const build = join(debug, 'build');
  let dirs = [];
  try { dirs = fs.readdirSync(build); } catch { /* no build/: only the units, of which there are none either */ }
  for (const d of dirs) {
    const m = /^(.*)-[0-9a-f]{16}$/.exec(d);
    if (m === null) continue;
    if (uniqueSize(filesUnder(join(build, d), fs)) > BIG_BUILD_BYTES) big.add(underscored(m[1]));
  }
  for (const u of units) {
    if (u.role === 'script' && uniqueSize(u.files) > BIG_BUILD_BYTES) big.add(underscored(u.pkg));
  }
  return big;
}

/** Whether the stem of a deps file or a unit (`libring`, `webrtc-sys`, ...), or a package's name, belongs to the pinned set. */
function stemPinned(stem, big) {
  const raw = underscored(stem);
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
      if (name) names.add(underscored(name));
    } catch { /* a member without a manifest */ }
  }
  return names;
}

// ---- what the sweep and the cap judge
//
// An output is one thing a build left that goes or stays as a whole: a hashed file of target/debug/deps (the layout before
// Rust 1.100), or a unit directory of target/debug/build/<package>/ (the layout since). Both are judged by one rule,
// superseded(), on the same fields:
//   path, files, mtimeMs   where it is, the files it holds (see filesUnder), and its age: the mtime of its newest file;
//   unit                   whether it is a unit directory, which is removed whole;
//   names                  what the workspace and the pinned set are asked about: its stem, and a unit's package as well
//                          (a workspace package's unit is pinned by its package alone, see judgeDebug);
//   stem, part, owner      its class: what was built (`voice`, `libdilla_core`), which of that stem's outputs it is (a deps
//                          file's extension, a unit's kind), and whose it is (the crate's dir, a unit's package dir);
//   full                   whether a build made it (an rlib or an executable) or a check or clippy did (an rmeta only);
//   role                   'exec', 'lib' or 'other': see superseded(); the cap's fallback takes only an 'exec' unit.

const HASHED = /^(.*)-([0-9a-f]{16})(\..*)?$/;

/** The files of target/debug/deps named `<stem>-<16 hex><ext>`, as outputs; the rest are not hashed outputs. */
function depsOutputs(debug, fs) {
  const deps = join(debug, 'deps');
  const hashed = [];
  for (const f of filesUnder(deps, fs)) {
    const m = HASHED.exec(basename(f.path));
    if (m !== null) hashed.push({ f, stem: m[1], hash: m[2], ext: m[3] ?? '' });
  }
  const isExec = (ext) => ext === '' || ext === '.exe';
  const execStems = new Set(hashed.filter((h) => isExec(h.ext)).map((h) => h.stem));
  const full = new Set(hashed.filter((h) => isExec(h.ext) || h.ext === '.rlib').map((h) => `${h.stem}\0${h.hash}`));
  // Test executables are named after the test file, so two crates can share a stem. The owning crate is read from the
  // executable's own .d (its first rule lists the test's root source); without a readable one the executable has no owner.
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
  return hashed.map((h) => {
    // An executable and its .d go together; an rlib, an rmeta and a library's .d are the library's; a .so or .a is neither.
    const exec = isExec(h.ext) || (h.ext === '.d' && execStems.has(h.stem));
    const role = exec ? 'exec' : ['.rlib', '.rmeta', '.d'].includes(h.ext) ? 'lib' : 'other';
    return {
      path: h.f.path, files: [h.f], mtimeMs: h.f.mtimeMs, unit: false, names: [h.stem],
      stem: h.stem, part: h.ext, owner: exec ? ownerOf(h) : '', full: full.has(`${h.stem}\0${h.hash}`), role,
    };
  });
}

/**
 * The kinds of unit, by the prefix of the name its fingerprint files carry (`<kind>-<target name>`). No prefix starts
 * another, so a name reads one way. `bare` kinds have their executable written without the unit's hash.
 */
const UNIT_KINDS = [
  { prefix: 'lib-', role: 'lib' },
  { prefix: 'bin-', role: 'exec', bare: true },
  { prefix: 'example-', role: 'exec', bare: true },
  { prefix: 'test-lib-', role: 'exec' },
  { prefix: 'test-bin-', role: 'exec' },
  { prefix: 'test-integration-test-', role: 'exec' },
  { prefix: 'build-script-', role: 'script' },
  { prefix: 'run-build-script-', role: 'script' },
];
const UNIT_HASH = /^[0-9a-f]{16}$/;
/** The directory rustc keeps its metadata in while it runs, left in out/ when it is killed. */
const RUSTC_TEMP = /^rmeta[0-9A-Za-z]{6}$/;
/** What a unit's artifact may end in for the sweep to judge the unit; `.rcgu.o` objects are left by a killed rustc. */
const judgedExt = (ext, role) => ext === '.d' || ext === '.rmeta' || ext.endsWith('.rcgu.o')
  || (role === 'lib' ? ext === '.rlib' : ext === '' || ext === '.exe');

/** What cargo writes to a unit's finished-build file, fingerprint/<kind>-<target>, when the build succeeded. */
const FINISHED_PRINT = /^[0-9a-f]{16}$/;

/**
 * Whether the finished-build file at `path` shows a finished build: a file of its own holding the 16 hex characters.
 * That it is there says nothing. A source change keeps the unit's hash, so cargo (1.100.1) rebuilds the unit in place:
 * it empties this file when the rebuild starts and writes it back only when the build succeeded. While that build
 * runs, and after it failed, the unit holds every name of a finished one and whatever the last build left in out/.
 */
function buildFinished(path, fs) {
  try {
    const st = fs.lstatSync(path);
    return st.isFile() && st.size === 16 && FINISHED_PRINT.test(fs.readFileSync(path, 'utf8'));
  } catch {
    return false;
  }
}

/**
 * Reads one unit directory, `build/<package>/<hash>/`, as cargo writes it since Rust 1.100:
 *
 *   fingerprint/  <kind>-<target>                         16 hex characters once the unit's build finished
 *                 <kind>-<target>.json                    written with it, and left there by a rebuild in place
 *                 dep-<kind>-<target>, output-<kind>-<target>, invoked.timestamp
 *   out/          <stem>-<hash>, <stem>-<hash>.d          a test's executable (a bin's and an example's: <stem>, <stem>.d)
 *                 lib<stem>-<hash>.rlib, lib<stem>-<hash>.rmeta, <stem>-<hash>.d    a library; a check writes no rlib
 *   run/          only in the unit that ran a build script; its out/ is then the script's OUT_DIR
 *
 * The stem is the target's name with hyphens as underscores, and one package has many units: its lib, each bin, each
 * integration test, its build script. So the unit says itself what it is, and it is believed only when all of it agrees:
 * fingerprint/ holds the files of exactly one target of a known kind, and its finished-build file shows a finished
 * build (see buildFinished); the unit holds nothing but fingerprint/ and out/; and every name in out/ is that target's
 * stem under this unit's hash, at least one.
 * Anything else is unknown and has `role` null: a build in flight, a failed or interrupted one, a link, a layout this
 * code does not know. An unknown unit protects itself and nothing more. It is never removed, by the sweep or by the
 * cap; it is no output, so it supersedes nothing and is not one of the kept units of its stem; and it does not pin its
 * package (see bigBuildCrates). A build script's unit has role 'script' and is never removed either.
 */
function readUnit(dir, pkg, hash, fs) {
  const files = filesUnder(dir, fs);
  const unit = { path: dir, files, mtimeMs: files.reduce((t, f) => Math.max(t, f.mtimeMs), 0), unit: true, pkg, role: null };
  const prints = namesIn(join(dir, 'fingerprint'), fs);
  const finished = prints.filter((n) => n.endsWith('.json'));
  if (finished.length !== 1) return unit;
  const id = finished[0].slice(0, -'.json'.length);
  const own = new Set([id, `${id}.json`, `dep-${id}`, `output-${id}`, 'invoked.timestamp']);
  if (prints.some((n) => !own.has(n)) || !buildFinished(join(dir, 'fingerprint', id), fs)) return unit;
  const kind = UNIT_KINDS.find((k) => id.startsWith(k.prefix) && id.length > k.prefix.length);
  if (kind === undefined) return unit;
  if (kind.role === 'script') return { ...unit, role: 'script' };
  if (namesIn(dir, fs).sort().join('/') !== 'fingerprint/out') return unit;
  const stem = underscored(id.slice(kind.prefix.length));
  const exts = [];
  for (const n of namesIn(join(dir, 'out'), fs)) {
    if (RUSTC_TEMP.test(n)) continue;
    const m = HASHED.exec(n);
    if (m !== null) {
      if (m[2] !== hash || (m[1] !== stem && m[1] !== `lib${stem}`)) return unit;
      exts.push(m[3] ?? '');
    } else {
      const dot = n.indexOf('.');
      if (!kind.bare || (dot < 0 ? n : n.slice(0, dot)) !== stem) return unit;
      exts.push(dot < 0 ? '' : n.slice(dot));
    }
  }
  if (exts.length === 0) return unit;
  return {
    ...unit, names: [stem, underscored(pkg)],
    stem, part: kind.prefix.slice(0, -1), owner: dirname(dir), full: exts.some((e) => e === '' || e === '.exe' || e === '.rlib'),
    // A unit holding anything the sweep does not judge in deps/ either (a proc-macro's .so, a cdylib, a staticlib) is
    // 'other': neither swept nor capped.
    role: exts.every((e) => judgedExt(e, kind.role)) ? kind.role : 'other',
  };
}

/**
 * Every unit directory of target/debug/build, read (see readUnit): build/<package>/<16-hex hash>/. No link is followed:
 * a build/, a package directory or a unit directory that is one is not listed, so no path here leaves target/. The
 * build/<crate>-<hash> dirs of the layout before Rust 1.100 hold no directory named by a hash, so none of theirs is listed.
 */
function unitsUnder(debug, fs) {
  const units = [];
  const build = join(debug, 'build');
  for (const pkg of namesIn(build, fs)) {
    for (const hash of namesIn(join(build, pkg), fs)) {
      const dir = join(build, pkg, hash);
      if (UNIT_HASH.test(hash) && isDir(dir, fs)) units.push(readUnit(dir, pkg, hash, fs));
    }
  }
  return units;
}

/**
 * How many unit directories of one workspace library stay, builds and checks counted apart. Agents build several
 * feature sets in one tree, each under its own hash, and with one kept they would rebuild each other's libraries.
 */
const LIB_UNITS_KEPT = 3;

/**
 * The outputs a newer build made useless: the one rule, for a file of deps/ and a unit directory alike.
 * - Nothing pinned (see `pinned` in judgeDebug).
 * - An executable (a test, a bin, an example; in deps/ its `.d` with it) when its owner is known.
 * - A library (rlib, rmeta, `.d`; a lib unit) only of a workspace crate: one dependency built with two feature sets or
 *   profiles has two live hashes.
 * - Nothing else.
 * Within a class (stem, part, owner, and built or checked) the newest stays, and the LIB_UNITS_KEPT newest of a
 * library's unit directories; what has that many newer siblings goes. So a check and a build never supersede each
 * other, nor do a package's lib and its tests, nor two of one age.
 */
function superseded(outputs, pinned, isWorkspace) {
  const sweepable = outputs.filter((o) => {
    if (pinned(o)) return false;
    if (o.role === 'exec') return o.owner !== null;
    if (o.role === 'lib') return o.names.some(isWorkspace);
    return false;
  });
  const classOf = (o) => `${o.stem}\0${o.part}\0${o.owner}\0${o.full ? 'full' : 'light'}`;
  const ages = new Map();
  for (const o of sweepable) ages.set(classOf(o), [...(ages.get(classOf(o)) ?? []), o.mtimeMs]);
  const kept = (o) => (o.unit && o.role === 'lib' ? LIB_UNITS_KEPT : 1);
  return sweepable.filter((o) => ages.get(classOf(o)).filter((m) => m > o.mtimeMs).length >= kept(o));
}

/**
 * Reads target/debug once for the sweep and the cap: `outputs` (the hashed files of deps/ and the unit directories that
 * can be read and are not a build script's), `pinned` (whether an output, or a loose file by its `names`, is in the
 * pinned set), and `stale` (the outputs a newer build made useless, see superseded()).
 */
function judgeDebug(root, debug, fs) {
  const units = unitsUnder(debug, fs);
  const big = bigBuildCrates(debug, units, fs);
  const workspace = workspaceCrates(root, fs);
  const isWorkspace = (stem) => {
    const bare = stem.startsWith('lib') ? stem.slice(3) : stem;
    return bare.startsWith('dilla_') || workspace.has(bare) || workspace.has(stem);
  };
  // A pin is about a dependency's expensive build. A unit of a workspace package is pinned by its package alone (the
  // vendored livekit, a crate with a big build script), never by a stem that reads like a pinned crate: dilla-client's
  // test `ring` is not the ring crate. A file of deps/ has no package to ask, so its stem still decides.
  const pinned = (o) => {
    const names = o.unit && isWorkspace(underscored(o.pkg)) ? [o.pkg] : o.names;
    return names.some((n) => stemPinned(n, big));
  };
  const outputs = [...depsOutputs(debug, fs), ...units.filter((u) => u.role !== null && u.role !== 'script')];
  return { outputs, pinned, stale: superseded(outputs, pinned, isWorkspace) };
}

/**
 * Removes one output: a file, or a directory whole (`unit`; rmSync follows no link). Every path here was built from
 * names read under target/debug, so none leaves `target`; one that would is refused, and the sweep stops there.
 */
function removeOutput(o, target, fs) {
  const rel = relative(target, o.path);
  if (rel === '' || rel.startsWith('..') || isAbsolute(rel)) {
    throw Object.assign(new Error('target sweep: a path outside target/'), { code: 'EOUTSIDE' });
  }
  fs.rmSync(o.path, o.unit ? { recursive: true, force: true } : { force: true });
}

const oldestFirst = (a, b) => a.mtimeMs - b.mtimeMs;

/**
 * The removals of one run: the sweep's, then the cap's. `take(batch)` removes the outputs of `batch`, all of them or,
 * when a cargo has started, none. busy() is asked again immediately before every batch, because reading target/ and
 * removing from it each take tens of seconds on a big tree, and what the cap takes first is the oldest: exactly the
 * outputs a cargo that just started found fresh and counts on. Once the answer is yes, nothing more goes (`stopped`)
 * and nobody is asked again. A batch is what goes together: one unit directory, one file, or the few that must not be
 * parted (see sweep).
 * `freed` is the disk use that went, by the files each taken output listed. Removing a link frees its blocks only
 * when it was the inode's last, so the links every inode still has are counted down across the whole run.
 */
function removals(target, busy, fs) {
  const links = new Map();
  const run = {
    freed: 0,
    stopped: false,
    take(batch) {
      if (run.stopped || busy()) {
        run.stopped = true;
        return false;
      }
      for (const o of batch) {
        removeOutput(o, target, fs);
        for (const f of o.files) {
          const left = (links.get(f.key) ?? f.nlink) - 1;
          links.set(f.key, left);
          if (left <= 0) run.freed += f.blocks;
        }
      }
      return true;
    },
  };
  return run;
}

/**
 * The sweep (see sweepTarget). Beside its `result` it hands on `run` (see removals) and `judged` (see judgeDebug), so
 * that the cap goes on from what the sweep read and counted: target/ is walked once for both.
 */
function sweep({ root, busy, fs }) {
  const target = join(root, 'target');
  const debug = join(target, 'debug');
  const none = { before: 0, after: 0, removed: 0, units: 0, stopped: false };
  if (isLink(target, fs) || isLink(debug, fs)) return { result: { ...none, skipped: 'symlink' } };
  // Asked before anything is read: while a cargo is building, the answer costs a look at /proc and no walk of target/.
  if (busy()) return { result: { ...none, skipped: 'busy' } };
  const before = uniqueSize(filesUnder(target, fs));
  const judged = judgeDebug(root, debug, fs);
  const run = removals(target, busy, fs);
  let removed = 0;
  let units = 0;
  const incremental = join(debug, 'incremental');
  if (isDir(incremental, fs)) {
    // Removed whole, like a unit directory, and counted by its files.
    const files = filesUnder(incremental, fs);
    if (run.take([{ path: incremental, files, unit: true }])) removed += files.length;
  }
  // The superseded files of deps/ are one batch: an executable there has its owner from its `.d`, and one parted from
  // it by a stop would be nobody's and never swept again. Then the unit directories, each its own batch, oldest first.
  const files = judged.stale.filter((o) => !o.unit);
  const dirs = judged.stale.filter((o) => o.unit).sort(oldestFirst);
  for (const batch of [files, ...dirs.map((o) => [o])]) {
    if (batch.length === 0) continue;
    if (!run.take(batch)) break;
    if (batch === files) removed += files.length; else units++;
  }
  return { result: { before, after: before - run.freed, removed, units, stopped: run.stopped }, run, judged };
}

/**
 * Removes the build output a newer build made useless, and nothing else: target/debug/incremental; in target/debug/deps
 * (the layout before Rust 1.100) an older hash of the same stem when a newer one exists, for test and bin executables,
 * their `.d` files and the rlib/rmeta of workspace crates; and in target/debug/build/<package>/ (the layout since) an
 * older unit directory of the same stem, whole, by the same rule (see superseded()). The newest of any stem stays; so
 * does everything pinned (see PINNED_NATIVE), every build script's dir and unit directory, every unit directory that
 * cannot be read with certainty or whose build did not finish (see readUnit), .fingerprint/, target/release and
 * target/ci-local. Sizes are logical bytes (st_blocks), not what btrfs-zstd stores on disk.
 * busy() is asked before anything is read, and again before every batch of removals (see removals): a cargo that is
 * running makes the sweep change nothing (`skipped: 'busy'`), and one that starts meanwhile stops it there (`stopped`).
 * Returns { before, after, removed, units, stopped }: the sizes, the files removed one by one, the unit directories
 * removed, and whether a cargo stopped it. `after` is `before` less what the removed output held: target/ is not walked
 * a second time. A skipped sweep read nothing, and its sizes are 0.
 */
export function sweepTarget({ root, busy, fs = nodeFs }) {
  return sweep({ root, busy, fs }).result;
}

/**
 * Sweeps (see sweepTarget), then brings `<root>/target` under `capBytes`, stopping as soon as it is: after what a newer
 * build made useless go the files of target/debug/deps and target/debug/examples and the unit directories of
 * executables (tests, bins, examples) in target/debug/build/<package>/, oldest first, a unit directory whole. The
 * pinned set, a library's unit directory that no newer build superseded, a build script's dirs and unit directories, a
 * unit directory that cannot be read or whose build did not finish, target/ci-local and target/release are never
 * touched, so the result can stay over the cap. A cap of 0 turns the whole thing off, the sweep included. As in the
 * sweep, a running cargo makes it change nothing, and one that starts meanwhile stops it there: every file and every
 * unit directory the cap takes is a batch of its own.
 * Returns the sizes and the counts: `swept` and `capped` files (`removed` is both), `sweptUnits` and `cappedUnits` unit
 * directories (`units` is both); `stopped`, true when a cargo stopped the sweep or the cap; and `overCap`, true when
 * everything the cap may take is gone and the size is still over.
 */
export function capTarget({ root, capBytes, busy, fs = nodeFs }) {
  const target = join(root, 'target');
  const nothing = { removed: 0, swept: 0, capped: 0, units: 0, sweptUnits: 0, cappedUnits: 0, overCap: false, stopped: false };
  if (capBytes <= 0) {
    const size = isLink(target, fs) || isLink(join(target, 'debug'), fs) ? 0 : uniqueSize(filesUnder(target, fs));
    return { before: size, after: size, ...nothing };
  }
  const { result: swept, run, judged } = sweep({ root, busy, fs });
  if (swept.skipped) return { ...nothing, ...swept };
  const size = () => swept.before - run.freed;
  let capped = 0;
  let cappedUnits = 0;
  if (!run.stopped && size() > capBytes) {
    // The sweep took all that is superseded, and that was not enough. The fallback: any file of deps/ and examples/,
    // hashed or not, and the unit directory of any executable. Nothing is built from a test, a bin or an example, so
    // removing one costs its own rebuild and no more. A library's unit directory stays: cargo rebuilds everything built
    // from a library that was rebuilt, and when that library is a build-dependency it runs the build script again,
    // which is the native rebuild the pinned set is there to prevent.
    const debug = join(target, 'debug');
    const loose = [...filesUnder(join(debug, 'deps'), fs), ...filesUnder(join(debug, 'examples'), fs)].map((f) => {
      const m = HASHED.exec(basename(f.path));
      return { path: f.path, files: [f], mtimeMs: f.mtimeMs, unit: false, names: m === null ? [] : [m[1]] };
    });
    const executables = judged.outputs.filter((o) => o.unit && o.role === 'exec');
    for (const o of [...loose, ...executables].filter((o) => !judged.pinned(o) && fs.existsSync(o.path)).sort(oldestFirst)) {
      if (size() <= capBytes || !run.take([o])) break;
      if (o.unit) cappedUnits++; else capped++;
    }
  }
  return {
    before: swept.before, after: size(), removed: swept.removed + capped, swept: swept.removed, capped,
    units: swept.units + cappedUnits, sweptUnits: swept.units, cappedUnits,
    // A cap that a cargo stopped has not run out of things to take.
    overCap: !run.stopped && size() > capBytes, stopped: run.stopped,
  };
}

const gib = (n) => `${Math.round(n / GIB)}G`;

/** Runs the sweep and the cap for `root` with the env's setting and returns the one log line, or null when the cap is off. */
export function runTargetCap(root, env = process.env, busy = () => cargoBusy(root)) {
  const capBytes = targetCapBytes(env);
  if (capBytes === 0) return null;
  const r = capTarget({ root, capBytes, busy });
  if (r.skipped === 'symlink') return 'target sweep+cap: skipped, target/debug is a symlink';
  if (r.skipped === 'busy') return 'target sweep+cap: skipped, cargo is running';
  const line = `target sweep+cap ${gib(capBytes)} (logical bytes; btrfs zstd stores about a third): ${gib(r.before)} -> ${gib(r.after)} (swept ${r.swept} files and ${r.sweptUnits} unit directories, capped ${r.capped} files and ${r.cappedUnits} unit directories)`;
  // The counts are what went before a cargo started; the rest waits for the next run.
  if (r.stopped) return `${line}; stopped: cargo started`;
  // Without this the sizes alone read as a cap that did not run.
  return r.overCap ? `${line}; still over the cap: no test, bin or example is left to take, and the cap takes no library unit` : line;
}
