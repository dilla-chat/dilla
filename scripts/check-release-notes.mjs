#!/usr/bin/env node
// Every release-notes file of a product, docs/releases/server/<version>.md and docs/releases/desktop/<version>.md
// (<version> is the tag without its prefix), states the wire version it shipped on one line: `Wire: <N>`. The newest
// file of each product must state the wire the code speaks now, so a wire bump cannot ship with notes that say
// otherwise. Older files keep the wire they shipped. Notes for old tags stay in docs/deploy/releases, unchecked.
//
// Usage: check-release-notes.mjs   (from anywhere; it checks this repository)
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { compareVersions } from './desktop-gpui-release-notes.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
export const PRODUCTS = Object.freeze(['server', 'desktop']);
const GO_FILE = 'internal/auth/session.go';
const RUST_FILE = 'core/dilla-core/src/lib.rs';

/** The wire version in the Go server and in the Rust core. Throws when either line is missing. */
export function wireVersions(root) {
  const find = (file, re) => {
    const m = re.exec(readFileSync(join(root, file), 'utf8'));
    if (!m) throw new Error(`${file}: no wire version found`);
    return Number(m[1]);
  };
  return {
    go: find(GO_FILE, /^const WireVersion = (\d+)\s*$/m),
    rust: find(RUST_FILE, /^pub const WIRE_VERSION: u64 = (\d+);/m),
  };
}

/** What is wrong with the notes under `root`, one message per problem; an empty list is a pass. */
export function notesProblems(root) {
  const problems = [];
  let wire;
  try { wire = wireVersions(root); } catch (e) { return [e.message]; }
  if (wire.go !== wire.rust) problems.push(`the wire versions differ: ${GO_FILE} says ${wire.go}, ${RUST_FILE} says ${wire.rust}`);
  for (const product of PRODUCTS) {
    const dir = join(root, 'docs/releases', product);
    if (!existsSync(dir)) continue;
    const files = [];
    for (const name of readdirSync(dir).filter((n) => n.endsWith('.md'))) {
      const version = name.slice(0, -3);
      const path = `docs/releases/${product}/${name}`;
      try { compareVersions(version, '0.0.0'); } catch { problems.push(`${path}: the file name is not a version`); continue; }
      const lines = readFileSync(join(dir, name), 'utf8').split('\n').filter((l) => /^Wire:/.test(l));
      const m = lines.length === 1 ? /^Wire: (\d+)$/.exec(lines[0]) : null;
      if (!m) { problems.push(`${path}: needs exactly one line that reads "Wire: <number>" (found ${lines.length} starting with Wire:)`); continue; }
      files.push({ version, path, wire: Number(m[1]) });
    }
    files.sort((a, b) => compareVersions(b.version, a.version));
    const newest = files[0];
    if (newest && newest.wire !== wire.go) problems.push(`${newest.path}: the newest ${product} notes say Wire: ${newest.wire}, but the code speaks wire ${wire.go}`);
  }
  return problems;
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const problems = notesProblems(ROOT);
  if (problems.length) { console.error(problems.join('\n')); process.exit(1); }
}
