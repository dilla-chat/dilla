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
//   node scripts/desktop-gpui-win-bridge.mjs carry --pin <bridge.json> --version <v> --out <dir>
//       `gh release download <pin.tag> -p '*-win-x64-setup.exe'` into a new empty directory; exactly one file of at most
//       200 MiB whose SHA-256 equals the pin, copied to <dir>/dilla-<v>-win-x64-setup.exe (never over an existing file)
//
// The downloaded file is untrusted until its size and hash are checked; nothing reaches --out before both pass. Errors
// name the check, never a path or a value.
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { copyFileSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { readIdentity } from './store-identity.mjs';

export const BRIDGE_PATH = fileURLToPath(new URL('../clients/desktop/packaging/windows/bridge.json', import.meta.url));
export const MAX_BRIDGE_BYTES = 200 * 1024 * 1024;
const NUM = '(0|[1-9]\\d*)';
const RELEASE = `${NUM}\\.${NUM}\\.${NUM}(-(alpha|beta|rc)\\.${NUM})?`;
/** A bridge is a released desktop-v tag (the new tag format; the switch release is one). */
const BRIDGE_TAG = new RegExp(`^desktop-v${RELEASE}$`);
const VERSION = new RegExp(`^${RELEASE}$`);
const SHA256 = /^[0-9a-f]{64}$/;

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

/** `gh release download <tag> -p '*-win-x64-setup.exe'` into `dir` (gh reads GH_TOKEN; GITHUB_REPOSITORY names the repo). */
function ghDownload(tag, dir) {
  const repo = process.env.GITHUB_REPOSITORY ? ['--repo', process.env.GITHUB_REPOSITORY] : [];
  const run = spawnSync('gh', ['release', 'download', tag, '-p', '*-win-x64-setup.exe', '--dir', dir, ...repo], { stdio: ['ignore', 'ignore', 'inherit'] });
  if (run.status !== 0) throw new Error(`gh release download of the pinned bridge failed (exit ${run.status ?? run.signal})`);
}

/** Downloads the pinned bridge, checks it and attaches it as this release's setup. Returns the written path. */
export async function carry({ pin, version, out, download = ghDownload, maxBytes = MAX_BRIDGE_BYTES }) {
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
    rmSync(dir, { recursive: true, force: true });
  }
}

function usage() {
  process.stderr.write('usage: desktop-gpui-win-bridge.mjs mode --pin BRIDGE_JSON | carry --pin BRIDGE_JSON --version VERSION --out DIR\n');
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
  const want = { mode: ['--pin'], carry: ['--pin', '--version', '--out'] }[command];
  if (!want || Object.keys(flags).sort().join() !== [...want].sort().join()) usage();
  try {
    const pin = readPin(flags['--pin']);
    if (command === 'mode') {
      process.stdout.write(`${bridgeMode({ listed: readIdentity().listed, pin })}\n`);
    } else {
      await carry({ pin, version: flags['--version'], out: flags['--out'] });
      process.stdout.write('carried the pinned bridge installer\n');
    }
  } catch (error) {
    process.stderr.write(`desktop-gpui-win-bridge: ${error.message}\n`);
    process.exit(1);
  }
}
