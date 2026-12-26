#!/usr/bin/env node
// Which Windows setup a desktop release attaches (Windows Store plan, Task 6; spec "Bridge for installer copies").
//
// alpha.38 and older installer copies read the feed and look for exactly `dilla-<feed version>-win-x64-setup.exe`: without
// one they report "up to date" silently and are stranded. So the release always attaches a win-x64 setup, chosen here:
//   installer     `listed` is false: today's Inno Setup installer, built from source, self-updating as today
//   build-bridge  `listed` is true and no bridge is pinned yet: the switch release builds the installer from source one
//                 last time; its binary (listed: true) is the bridge, `Installed::MovedToStore` when run unpackaged
//   carry         `listed` is true and clients/desktop/packaging/windows/bridge.json pins a released bridge (tag and
//                 SHA-256): later releases download that exact file and attach it renamed to this release's name
//
//   node scripts/desktop-gpui-win-bridge.mjs mode --pin <bridge.json>
//       prints the mode; `listed` comes from store-identity.json (the gated commit's, in build-win)
//   node scripts/desktop-gpui-win-bridge.mjs check --pin <bridge.json>
//       desktop-release.yml's tag job, before anything is built: the pinned tag's release is published and holds exactly
//       one *-win-x64-setup.exe whose digest at GitHub is the pin's. Reads the API only, downloads nothing. With nothing
//       pinned it passes: that release builds its own bridge
//   node scripts/desktop-gpui-win-bridge.mjs carry --pin <bridge.json> --version <v> --out <dir>
//       `gh release download <pin.tag> -p '*-win-x64-setup.exe'` into a new empty directory; exactly one file of at most
//       200 MiB whose SHA-256 equals the pin, copied to <dir>/dilla-<v>-win-x64-setup.exe (never over an existing file)
//
// A pin never names a tag below the switch release, desktop-v0.2.0-alpha.43 (the first one built with `listed` true). An
// older setup updates itself: carried, it would be offered the same file at every check and never show the Store notice.
//
// `check` and `carry` call gh up to three times, a few seconds apart, when gh itself fails (a 5xx, a dropped connection):
// build-win runs once, so one blip there would cost a whole new sign run. What gh did deliver is judged once: a wrong
// digest, hash, size or number of files is refused at once and never fetched again.
//
// The downloaded file is untrusted until its size and hash are checked; nothing reaches --out before both pass. Errors
// name the check, never a path or a value.
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { copyFileSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { readIdentity } from './store-identity.mjs';

export const BRIDGE_PATH = fileURLToPath(new URL('../clients/desktop/packaging/windows/bridge.json', import.meta.url));
export const MAX_BRIDGE_BYTES = 200 * 1024 * 1024;
const NUM = '(0|[1-9]\\d*)';
const RELEASE = `${NUM}\\.${NUM}\\.${NUM}(-(alpha|beta|rc)\\.${NUM})?`;
/** A bridge is a released desktop-v tag (the new tag format; the switch release is one). */
const BRIDGE_TAG = new RegExp(`^desktop-v${RELEASE}$`);
const VERSION = new RegExp(`^${RELEASE}$`);
/** The switch release, 0.2.0-alpha.43, as `versionParts` gives it. */
const SWITCH_RELEASE = [0, 2, 0, 0, 43];
const STAGES = ['alpha', 'beta', 'rc'];
const SHA256 = /^[0-9a-f]{64}$/;

/** A bridge tag's version as numbers in release order: major, minor, patch, stage (a final release after rc), number. */
function versionParts(tag) {
  const [, major, minor, patch, , stage, number] = BRIDGE_TAG.exec(tag);
  return [Number(major), Number(minor), Number(patch), stage ? STAGES.indexOf(stage) : STAGES.length, Number(number ?? 0)];
}

function beforeSwitchRelease(tag) {
  const parts = versionParts(tag);
  const at = parts.findIndex((part, i) => part !== SWITCH_RELEASE[i]);
  return at >= 0 && parts[at] < SWITCH_RELEASE[at];
}

/** The pin, checked: `{tag: null, sha256: null}` (nothing pinned) or a bridge tag with its lower-case SHA-256. */
export function validatePin(pin) {
  if (pin === null || typeof pin !== 'object' || Array.isArray(pin)) throw new Error('the bridge pin is not an object');
  const keys = Object.keys(pin).sort().join();
  if (keys !== 'sha256,tag' && keys !== 'tag') throw new Error('the bridge pin must have exactly tag and sha256');
  if (pin.tag === null) {
    if (pin.sha256 !== undefined && pin.sha256 !== null) throw new Error('the bridge pin has a sha256 without a tag');
    return { tag: null, sha256: null };
  }
  if (typeof pin.tag !== 'string' || !BRIDGE_TAG.test(pin.tag)) throw new Error('the bridge pin tag is not a desktop-v release tag');
  if (beforeSwitchRelease(pin.tag)) throw new Error('the bridge pin tag is older than the switch release, whose setup is the first bridge');
  if (typeof pin.sha256 !== 'string' || !SHA256.test(pin.sha256)) throw new Error('the bridge pin sha256 is not 64 lower-case hex digits');
  return { tag: pin.tag, sha256: pin.sha256 };
}

export function readPin(path = BRIDGE_PATH) {
  let pin;
  try { pin = JSON.parse(readFileSync(path, 'utf8')); } catch { throw new Error('the bridge pin is missing or not JSON'); }
  return validatePin(pin);
}

/** "installer" | "build-bridge" | "carry". The pin is checked in either state, so a broken pin fails before the flip. */
export function bridgeMode({ listed, pin = { tag: null, sha256: null } }) {
  if (typeof listed !== 'boolean') throw new Error('listed must be a boolean');
  const checked = validatePin(pin);
  if (!listed) return 'installer';
  return checked.tag === null ? 'build-bridge' : 'carry';
}

/** Removes a file or folder, waiting a little for whoever holds it (a virus scanner on Windows); the error names no path. */
function remove(path) {
  try { rmSync(path, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); } catch { throw new Error('a file of the failed bridge download could not be removed'); }
}

/** The waits before gh's second and third call. */
const GH_WAITS_MS = [5_000, 15_000];

/** Runs gh until it exits 0, three times at most; `before` runs ahead of every call. Throws `failed(times, exit)`. */
async function gh(args, options, { wait, failed, before = () => {} }) {
  for (let attempt = 1; ; attempt++) {
    before();
    const run = spawnSync('gh', args, options);
    if (run.status === 0) return run;
    if (attempt > GH_WAITS_MS.length) throw new Error(failed(attempt, `exit ${run.status ?? run.signal ?? run.error?.code}`));
    process.stderr.write(`desktop-gpui-win-bridge: gh failed (attempt ${attempt} of ${GH_WAITS_MS.length + 1}); trying again\n`);
    await wait(GH_WAITS_MS[attempt - 1]);
  }
}

/** The tag's release from GitHub's API (gh reads GH_TOKEN; without GITHUB_REPOSITORY gh takes the checkout's repository). */
async function ghRelease(tag, wait) {
  const run = await gh(['api', `repos/${process.env.GITHUB_REPOSITORY || '{owner}/{repo}'}/releases/tags/${tag}`], { encoding: 'utf8', maxBuffer: 16 << 20, stdio: ['ignore', 'pipe', 'inherit'] }, {
    wait, failed: (times, exit) => `the pinned release could not be read, ${times} times (${exit})`,
  });
  try { return JSON.parse(run.stdout); } catch { throw new Error('the pinned release could not be read (not JSON)'); }
}

/** Compares the pin with the published release's setup, by the digest GitHub keeps for it. "none" (nothing pinned) | "match". */
export async function check({ pin, wait = delay, read = (tag) => ghRelease(tag, wait), maxBytes = MAX_BRIDGE_BYTES }) {
  const { tag, sha256 } = validatePin(pin);
  if (tag === null) return 'none';
  const release = await read(tag);
  if (release?.tag_name !== tag || release.draft !== false) throw new Error('the bridge pin does not name a published release');
  const setups = (Array.isArray(release.assets) ? release.assets : []).filter((asset) => String(asset?.name).endsWith('-win-x64-setup.exe'));
  if (setups.length !== 1) throw new Error(`the pinned release must hold exactly one *-win-x64-setup.exe (found ${setups.length})`);
  const [setup] = setups;
  if (setup.state !== 'uploaded' || !(setup.size >= 1 && setup.size <= maxBytes)) throw new Error('the pinned release\'s setup is not an uploaded file of a valid size');
  if (setup.digest !== `sha256:${sha256}`) throw new Error('the pinned release\'s setup digest does not match the pin');
  return 'match';
}

/**
 * `gh release download <tag> -p '*-win-x64-setup.exe'` into `dir` (gh reads GH_TOKEN; GITHUB_REPOSITORY names the repo).
 * `dir` is emptied before every call: gh refuses a file that is there, and a partial one must not be counted.
 */
async function ghDownload(tag, dir, wait) {
  const repo = process.env.GITHUB_REPOSITORY ? ['--repo', process.env.GITHUB_REPOSITORY] : [];
  await gh(['release', 'download', tag, '-p', '*-win-x64-setup.exe', '--dir', dir, ...repo], { stdio: ['ignore', 'ignore', 'inherit'] }, {
    wait,
    before: () => { for (const name of readdirSync(dir)) remove(join(dir, name)); },
    failed: (times, exit) => `gh release download of the pinned bridge failed ${times} times (${exit})`,
  });
}

/** Downloads the pinned bridge, checks it and attaches it as this release's setup. Returns the written path. */
export async function carry({ pin, version, out, wait = delay, download = (tag, dir) => ghDownload(tag, dir, wait), maxBytes = MAX_BRIDGE_BYTES }) {
  const { tag, sha256 } = validatePin(pin);
  if (tag === null) throw new Error('no bridge is pinned (bridge.json tag is null)');
  if (typeof version !== 'string' || !VERSION.test(version)) throw new Error('the release version is not a release version');
  const dir = mkdtempSync(join(tmpdir(), 'dilla-bridge-'));
  try {
    await download(tag, dir);
    const files = readdirSync(dir);
    if (files.length !== 1 || !files[0].endsWith('-win-x64-setup.exe')) throw new Error(`the pinned release must hold exactly one *-win-x64-setup.exe (found ${files.length} files)`);
    const file = join(dir, files[0]);
    const info = lstatSync(file);
    if (!info.isFile() || info.size < 1 || info.size > maxBytes) throw new Error('the downloaded bridge is not a regular file of a valid size');
    const bytes = readFileSync(file);
    if (bytes.length !== info.size) throw new Error('the downloaded bridge changed size while it was read');
    if (createHash('sha256').update(bytes).digest('hex') !== sha256) throw new Error('the downloaded bridge\'s SHA-256 does not match the pin');
    mkdirSync(out, { recursive: true });
    const target = join(resolve(out), `dilla-${version}-win-x64-setup.exe`);
    copyFileSync(file, target, 1 /* COPYFILE_EXCL: never over an existing file */);
    return target;
  } finally {
    // Best effort: a leftover in the temporary folder changes neither a checked setup nor the error on its way out.
    try { remove(dir); } catch { process.stderr.write('desktop-gpui-win-bridge: the temporary download folder could not be removed\n'); }
  }
}

function usage() {
  process.stderr.write('usage: desktop-gpui-win-bridge.mjs mode --pin BRIDGE_JSON | check --pin BRIDGE_JSON | carry --pin BRIDGE_JSON --version VERSION --out DIR\n');
  process.exit(2);
}

// Run directly, on every OS: a Windows path (D:\a\...) never equals `file://` + argv[1].
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const [command, ...args] = process.argv.slice(2);
  const flags = {};
  for (let i = 0; i < args.length; i += 2) {
    if (!['--pin', '--version', '--out'].includes(args[i]) || args[i + 1] === undefined || Object.hasOwn(flags, args[i])) usage();
    flags[args[i]] = args[i + 1];
  }
  const want = { mode: ['--pin'], check: ['--pin'], carry: ['--pin', '--version', '--out'] }[command];
  if (!want || Object.keys(flags).sort().join() !== [...want].sort().join()) usage();
  try {
    const pin = readPin(flags['--pin']);
    if (command === 'mode') {
      process.stdout.write(`${bridgeMode({ listed: readIdentity().listed, pin })}\n`);
    } else if (command === 'check') {
      const result = await check({ pin });
      process.stdout.write(result === 'none' ? 'no bridge is pinned: this release builds its own\n' : 'the pinned bridge installer matches its published release\n');
    } else {
      await carry({ pin, version: flags['--version'], out: flags['--out'] });
      process.stdout.write('carried the pinned bridge installer\n');
    }
  } catch (error) {
    process.stderr.write(`desktop-gpui-win-bridge: ${error.message}\n`);
    process.exit(1);
  }
}
