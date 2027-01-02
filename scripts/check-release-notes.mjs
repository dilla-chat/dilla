#!/usr/bin/env node
// Every release-notes file of a product, docs/releases/server/<version>.md and docs/releases/desktop/<version>.md
// (<version> is the tag without its prefix), states the wire version it shipped on one line: `Wire: <N>`. The newest
// file of each product must state the wire the code speaks now, so a wire bump cannot ship with notes that say
// otherwise. Older files keep the wire they shipped. Notes for old tags stay in docs/deploy/releases, unchecked.
//
// The release hold (backlog R4): a desktop release that goes out together with a server release says so on one line
// of its notes, `Server: <version>`, the version of a server release whose notes file exists and states the same
// wire. Desktop notes must hold the line when their wire differs from the desktop notes before them (the next lower
// version): a wire change never ships without its server release. Every desktop file above ASKED_ABOVE is asked, not
// only the newest, because two unreleased files can exist at once and the one that changes the wire is then not the
// newest. For a release whose notes hold the line, the desktop gate (scripts/desktop-gpui-gate.mjs) refuses to sign
// unless the publish job waits for a reviewer. Server notes never hold the line.
//
// Desktop notes above STORE_SECTION_ABOVE also need a `## What's new` section: it is the Microsoft Store listing's text,
// read by the same function the submission uses (scripts/msstore-submit.mjs storeReleaseNotes).
//
// What this check cannot know is which release went public. A release that named its server release and was then
// given up leaves its notes file behind; the next alpha's file, with the same wire, differs from nothing and is not
// asked. So that file is renamed for the next alpha, with its line, and never kept beside a new one (RELEASING.md).
//
// Usage: check-release-notes.mjs   (from anywhere; it checks this repository)
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { compareVersions } from './desktop-gpui-release-notes.mjs';
import { storeReleaseNotes } from './msstore-submit.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
export const PRODUCTS = Object.freeze(['server', 'desktop']);
/**
 * The newest desktop release that was public when the rule "a wire change names its server release" was written
 * (2026-12-24). Its notes and all older ones shipped as they are and are not asked for the line; alpha.43 changed the
 * wire without one. Every desktop notes file above it is asked.
 */
export const ASKED_ABOVE = '0.2.0-alpha.47';
/** The newest desktop release whose notes were written without a `## What's new` section; every file above it needs one. */
export const STORE_SECTION_ABOVE = '0.2.0-alpha.54';
const GO_FILE = 'internal/auth/session.go';
const RUST_FILE = 'core/dilla-core/src/lib.rs';

/**
 * The lines of a notes file that start with `Server:`. One of them, in desktop notes, declares that the release ships
 * with a server release and must be held for it. The desktop gate asks only whether there is any, so a malformed line
 * still holds the release.
 */
export const serverLines = (text) => String(text).split('\n').filter((line) => /^Server:/.test(line));

/**
 * The `Server:` lines of one notes file (`path`, of `product`): `problems`, one message per problem, and `names`, the
 * server version a well-formed line names when that release has notes.
 */
function serverLine(root, product, path, lines) {
  const wrong = (problem) => ({ problems: [problem] });
  if (lines.length === 0) return { problems: [] };
  if (product !== 'desktop') return wrong(`${path}: ${product} notes never hold a line starting with Server: (the desktop notes of the release that ships with this one name it)`);
  if (lines.length !== 1) return wrong(`${path}: needs at most one line that reads "Server: <version>" (found ${lines.length} starting with Server:)`);
  const version = /^Server: (\S+)$/.exec(lines[0])?.[1];
  try { compareVersions(version ?? '', '0.0.0'); } catch { return wrong(`${path}: the line starting with Server: must read "Server: <version>", the version of a server release (for example "Server: 0.6.0")`); }
  const notes = `docs/releases/server/${version}.md`;
  return existsSync(join(root, notes)) ? { problems: [], names: version } : wrong(`${path}: names server ${version}, but ${notes} does not exist`);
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
  // The wire each server notes file states, by version. The server is the first product, so the desktop's lines can ask.
  const serverWire = new Map();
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
      const named = serverLine(root, product, path, server);
      problems.push(...named.problems);
      if (product === 'desktop' && compareVersions(version, STORE_SECTION_ABOVE) > 0) {
        try { storeReleaseNotes(text); } catch (e) { problems.push(`${path}: ${e.message} (RELEASING.md, "The notes and their Wire line")`); }
      }
      const lines = text.split('\n').filter((l) => /^Wire:/.test(l));
      const m = lines.length === 1 ? /^Wire: (\d+)$/.exec(lines[0]) : null;
      if (!m) { problems.push(`${path}: needs exactly one line that reads "Wire: <number>" (found ${lines.length} starting with Wire:)`); continue; }
      const file = { version, path, wire: Number(m[1]), namesServer: server.length > 0 };
      if (product === 'server') serverWire.set(version, file.wire);
      // The named server release speaks the same wire (server notes with a broken Wire line are reported as theirs).
      const theirs = named.names === undefined ? undefined : serverWire.get(named.names);
      if (theirs !== undefined && theirs !== file.wire) problems.push(`${path}: names server ${named.names}, whose notes say Wire: ${theirs}, but these notes say Wire: ${file.wire}: a desktop release ships with a server release that speaks the same wire`);
      files.push(file);
    }
    files.sort((a, b) => compareVersions(b.version, a.version));
    const [newest] = files;
    if (newest && newest.wire !== wire.go) problems.push(`${newest.path}: the newest ${product} notes say Wire: ${newest.wire}, but the code speaks wire ${wire.go}`);
    if (product !== 'desktop') continue;
    // A wire change ships with its server release: the desktop notes that change the wire name it, and the gate then
    // holds the release. Every file above ASKED_ABOVE is asked, each against the file before it (the next lower
    // version, which may be ASKED_ABOVE itself or older).
    files.forEach((file, i) => {
      const previous = files[i + 1];
      if (!previous || compareVersions(file.version, ASKED_ABOVE) <= 0 || file.wire === previous.wire || file.namesServer) return;
      problems.push(`${file.path}: the wire changes from ${previous.wire} to ${file.wire}, so these notes need one line "Server: <version>" naming the server release that ships with it (RELEASING.md, "Release the server and the desktop together")`);
    });
  }
  return problems;
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const problems = notesProblems(ROOT);
  if (problems.length) { console.error(problems.join('\n')); process.exit(1); }
}
