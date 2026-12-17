import { spawnSync } from 'node:child_process';
import { constants } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runTargetCap } from './ci-local-fs.mjs';

// `npm run cargo -- <args>`: runs `cargo <args>` as it is (same environment, inherited stdio, same exit code), then sweeps
// the build output a newer build superseded and applies the target/ cap, and prints the one log line. The sweep never
// touches the native crates (webrtc-sys, livekit, ring, ...), so it never causes a rebuild of them.

/**
 * Runs cargo, then the sweep and cap, and returns the exit code to pass on. `spawn`, `log` and `busy` are the seams the
 * tests use.
 */
export function runCargo({ args, root, env = process.env, spawn = spawnSync, log = console.log, busy, logErr = console.error }) {
  const r = spawn('cargo', args, { cwd: root, env, stdio: 'inherit' });
  let code;
  if (r.error) {
    logErr(`npm run cargo: could not run cargo: ${r.error.message}`);
    code = 127;
  } else if (r.status !== null && r.status !== undefined) code = r.status;
  else code = 128 + (constants.signals[r.signal] ?? 0);
  try {
    const line = runTargetCap(root, env, busy);
    if (line !== null) log(line);
  } catch (e) {
    log(`target sweep+cap: failed (${e.code ?? 'error'})`);
  }
  return code;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = join(dirname(fileURLToPath(import.meta.url)), '..');
  process.exit(runCargo({ args: process.argv.slice(2), root }));
}
