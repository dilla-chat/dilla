#!/usr/bin/env node
// Every release-notes file of a product, docs/releases/server/<version>.md and docs/releases/desktop/<version>.md
// (<version> is the tag without its prefix), states the wire version it shipped on one line: `Wire: <N>`. The newest
// file of each product must state the wire the code speaks now, so a wire bump cannot ship with notes that say
// otherwise. Older files keep the wire they shipped. Notes for old tags stay in docs/deploy/releases, unchecked.
//
// The release hold (backlog R4): a desktop release that goes out together with a server release says so on one line
// of its notes, `Server: <version>`, the version of a server release whose notes file exists. The newest desktop notes
// must hold the line when their wire differs from the previous desktop notes': a wire change never ships without its
// server release. For a release whose notes hold the line, the desktop gate (scripts/desktop-gpui-gate.mjs) refuses to
// sign unless the publish job waits for a reviewer. Server notes never hold the line.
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

/**
 * The lines of a notes file that start with `Server:`. One of them, in desktop notes, declares that the release ships
 * with a server release and must be held for it. The desktop gate asks only whether there is any, so a malformed line
 * still holds the release.
 */
export const serverLines = (text) => String(text).split('\n').filter((line) => /^Server:/.test(line));

/** What is wrong with the `Server:` lines of one notes file (`path`, of `product`), one message per problem. */
function serverLineProblems(root, product, path, lines) {
  if (lines.length === 0) return [];
  if (product !== 'desktop') return [`${path}: ${product} notes never hold a line starting with Server: (the desktop notes of the release that ships with this one name it)`];
  if (lines.length !== 1) return [`${path}: needs at most one line that reads "Server: <version>" (found ${lines.length} starting with Server:)`];
  const version = /^Server: (\S+)$/.exec(lines[0])?.[1];
  try { compareVersions(version ?? '', '0.0.0'); } catch { return [`${path}: the line starting with Server: must read "Server: <version>", the version of a server release (for example "Server: 0.6.0")`]; }
  const notes = `docs/releases/server/${version}.md`;
  return existsSync(join(root, notes)) ? [] : [`${path}: names server ${version}, but ${notes} does not exist`];
}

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
      const text = readFileSync(join(dir, name), 'utf8');
      const server = serverLines(text);
      problems.push(...serverLineProblems(root, product, path, server));
      const lines = text.split('\n').filter((l) => /^Wire:/.test(l));
      const m = lines.length === 1 ? /^Wire: (\d+)$/.exec(lines[0]) : null;
      if (!m) { problems.push(`${path}: needs exactly one line that reads "Wire: <number>" (found ${lines.length} starting with Wire:)`); continue; }
      files.push({ version, path, wire: Number(m[1]), namesServer: server.length > 0 });
    }
    files.sort((a, b) => compareVersions(b.version, a.version));
    const [newest, previous] = files;
    if (newest && newest.wire !== wire.go) problems.push(`${newest.path}: the newest ${product} notes say Wire: ${newest.wire}, but the code speaks wire ${wire.go}`);
    // A wire change ships with its server release: the newest desktop notes then name it, and the gate holds the release.
    if (product === 'desktop' && newest && previous && newest.wire !== previous.wire && !newest.namesServer) {
      problems.push(`${newest.path}: the wire changes from ${previous.wire} to ${newest.wire}, so these notes need one line "Server: <version>" naming the server release that ships with it (RELEASING.md, "Release the server and the desktop together")`);
    }
  }
  return problems;
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const problems = notesProblems(ROOT);
  if (problems.length) { console.error(problems.join('\n')); process.exit(1); }
}
