import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { notesProblems, serverLines, wireVersions } from './check-release-notes.mjs';

/** A tree with the two wire constants and the given notes files ({ 'server/0.2.0.md': 'Wire: 7' }). */
function tree({ go = 7, rust = 7, notes = {} } = {}) {
  const root = mkdtempSync(join(tmpdir(), 'dilla-notes-'));
  const put = (file, text) => { mkdirSync(dirname(join(root, file)), { recursive: true }); writeFileSync(join(root, file), text); };
  put('internal/auth/session.go', `package auth\n\n// WireVersion is the one.\nconst WireVersion = ${go}\n`);
  put('core/dilla-core/src/lib.rs', `pub const WIRE_VERSION: u64 = ${rust};\n`);
  for (const [name, text] of Object.entries(notes)) put(`docs/releases/${name}`, text);
  return root;
}
const withTree = (spec, fn) => { const root = tree(spec); try { return fn(root); } finally { rmSync(root, { recursive: true, force: true }); } };

test('the wire versions are read from the Go and the Rust source', () => {
  withTree({ go: 7, rust: 8 }, (root) => assert.deepEqual(wireVersions(root), { go: 7, rust: 8 }));
});

test('the newest notes of each product must state the current wire', () => {
  const notes = { 'server/0.1.0-gpui17.md': '# a\nWire: 6\n', 'server/0.2.0.md': '# b\nWire: 7\n', 'desktop/0.2.0-alpha.28.md': 'Wire: 6\n' };
  withTree({ notes }, (root) => {
    const problems = notesProblems(root);
    assert.equal(problems.length, 1, problems.join('\n'));
    assert.match(problems[0], /docs\/releases\/desktop\/0\.2\.0-alpha\.28\.md: the newest desktop notes say Wire: 6, but the code speaks wire 7/);
  });
  // Wire: 6 in the older server file is not reported; in the newest it is.
  withTree({ notes: { 'server/0.1.0-gpui17.md': 'Wire: 6\n', 'server/0.2.0.md': 'Wire: 6\n' } }, (root) => {
    const problems = notesProblems(root);
    assert.equal(problems.length, 1);
    assert.match(problems[0], /server\/0\.2\.0\.md: the newest server notes say Wire: 6/);
  });
});

test('the newest file is the highest version, not the last name', () => {
  // Server notes: a desktop wire change also needs its Server line (a_desktop_release_that_changes_the_wire_names_its_server_release).
  withTree({ notes: { 'server/0.2.9.md': 'Wire: 6\n', 'server/0.2.10.md': 'Wire: 7\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  withTree({ notes: { 'server/0.2.0.md': 'Wire: 7\n', 'desktop/0.2.0-alpha.9.md': 'Wire: 6\n', 'desktop/0.2.0-alpha.10.md': 'Server: 0.2.0\nWire: 7\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
});

test('a notes file without exactly one Wire line is reported', () => {
  const notes = { 'server/0.2.0.md': 'nothing\n', 'server/0.2.1.md': 'Wire: 7\nWire: 7\n', 'desktop/0.2.0-alpha.29.md': 'Wire: seven\n', 'desktop/0.2.0-alpha.28.md': 'Wire: 7 \n' };
  withTree({ notes }, (root) => {
    const problems = notesProblems(root);
    assert.equal(problems.length, 4, problems.join('\n'));
    for (const p of problems) assert.match(p, /needs exactly one line that reads "Wire: <number>"/);
  });
});

test('the Go and Rust wire versions must agree', () => {
  withTree({ go: 7, rust: 8, notes: { 'server/0.2.0.md': 'Wire: 7\n' } }, (root) => {
    const problems = notesProblems(root);
    assert.ok(problems.some((p) => /the wire versions differ: internal\/auth\/session\.go says 7, core\/dilla-core\/src\/lib\.rs says 8/.test(p)), problems.join('\n'));
  });
});

test('a product with no notes yet passes, and the real repository passes', () => {
  withTree({}, (root) => assert.deepEqual(notesProblems(root), []));
  assert.deepEqual(notesProblems(new URL('..', import.meta.url).pathname), []);
});

// The release hold (backlog R4): a desktop release that ships with a server release says so in its notes, on one line
// `Server: <version>`. The desktop gate then refuses to sign it unless a reviewer holds its publish job back.
const WIRE_11 = { go: 11, rust: 11 };
const SERVER_NOTES = { 'server/0.5.3.md': 'Wire: 10\n', 'server/0.6.0.md': 'Wire: 11\n' };

test('a_desktop_release_that_changes_the_wire_names_its_server_release', () => {
  // The wire changes from the previous desktop notes to the newest: the newest must name its server release.
  withTree({ ...WIRE_11, notes: { ...SERVER_NOTES, 'desktop/0.2.0-alpha.48.md': 'Wire: 10\n', 'desktop/0.2.0-alpha.49.md': '# alpha.49\n\nWire: 11\n' } }, (root) => {
    const problems = notesProblems(root);
    assert.equal(problems.length, 1, problems.join('\n'));
    assert.match(problems[0], /^docs\/releases\/desktop\/0\.2\.0-alpha\.49\.md: the wire changes from 10 to 11, so these notes need one line "Server: <version>"/);
    assert.match(problems[0], /RELEASING\.md/);
  });
  // With the line it passes.
  withTree({ ...WIRE_11, notes: { ...SERVER_NOTES, 'desktop/0.2.0-alpha.48.md': 'Wire: 10\n', 'desktop/0.2.0-alpha.49.md': '# alpha.49\n\nServer: 0.6.0\nWire: 11\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  // "Previous" is the next lower version, not the previous name: alpha.10 follows alpha.9.
  withTree({ ...WIRE_11, notes: { ...SERVER_NOTES, 'desktop/0.2.0-alpha.9.md': 'Wire: 10\n', 'desktop/0.2.0-alpha.10.md': 'Wire: 11\n' } }, (root) => {
    const problems = notesProblems(root);
    assert.equal(problems.length, 1, problems.join('\n'));
    assert.match(problems[0], /desktop\/0\.2\.0-alpha\.10\.md: the wire changes from 10 to 11/);
  });
  // The same wire as the previous notes asks for no line, and may still carry one (a release held for another reason).
  const sameWire = { ...SERVER_NOTES, 'desktop/0.2.0-alpha.49.md': 'Server: 0.6.0\nWire: 11\n' };
  withTree({ ...WIRE_11, notes: { ...sameWire, 'desktop/0.2.0-alpha.50.md': 'Wire: 11\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  withTree({ ...WIRE_11, notes: { ...sameWire, 'desktop/0.2.0-alpha.50.md': 'Server: 0.6.0\nWire: 11\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  // Only the newest notes are asked: an older wire change that shipped without the line stays as it shipped.
  withTree({ go: 10, rust: 10, notes: { 'desktop/0.2.0-alpha.41.md': 'Wire: 9\n', 'desktop/0.2.0-alpha.43.md': 'Wire: 10\n', 'desktop/0.2.0-alpha.44.md': 'Wire: 10\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  // The first desktop notes have no previous ones, and the server's own wire changes never ask for the line.
  withTree({ ...WIRE_11, notes: { 'desktop/0.2.0-alpha.49.md': 'Wire: 11\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  withTree({ ...WIRE_11, notes: SERVER_NOTES }, (root) => assert.deepEqual(notesProblems(root), []));
});

test('the_server_line_is_one_line_naming_a_server_release_with_notes', () => {
  const tree = (desktop, more = {}) => ({ ...WIRE_11, notes: { ...SERVER_NOTES, 'desktop/0.2.0-alpha.48.md': 'Wire: 10\n', 'desktop/0.2.0-alpha.49.md': `${desktop}Wire: 11\n`, ...more } });
  const only = (spec, pattern) => withTree(spec, (root) => {
    const problems = notesProblems(root);
    assert.equal(problems.length, 1, problems.join('\n'));
    assert.match(problems[0], pattern);
  });
  withTree(tree('Server: 0.6.0\n'), (root) => assert.deepEqual(notesProblems(root), []));
  assert.deepEqual(serverLines('# x\nServer: 0.6.0\n\nserver: no\n Server: no\nThe Server: no\nServer:also\nWire: 11\n'), ['Server: 0.6.0', 'Server:also']);
  // Two lines.
  only(tree('Server: 0.6.0\nServer: 0.6.0\n'), /desktop\/0\.2\.0-alpha\.49\.md: needs at most one line that reads "Server: <version>" \(found 2 starting with Server:\)/);
  // A line that is not exactly `Server: <version>`: a tag, a partial version, trailing text or spaces, no space, nothing.
  for (const line of ['Server: v0.6.0', 'Server: server-v0.6.0', 'Server: 0.6', 'Server: 0.6.0 ', 'Server: 0.6.0 or newer', 'Server:0.6.0', 'Server:  0.6.0', 'Server: ', 'Server:', 'Server: ../server/0.6.0']) {
    only(tree(`${line}\n`), /desktop\/0\.2\.0-alpha\.49\.md: the line starting with Server: must read "Server: <version>", the version of a server release/);
  }
  // A version with no server notes.
  only(tree('Server: 0.7.0\n'), /desktop\/0\.2\.0-alpha\.49\.md: names server 0\.7\.0, but docs\/releases\/server\/0\.7\.0\.md does not exist/);
  // An old desktop file is checked too, not only the newest.
  only(tree('Server: 0.6.0\n', { 'desktop/0.2.0-alpha.47.md': 'Server: 9.9.9\nWire: 10\n' }), /desktop\/0\.2\.0-alpha\.47\.md: names server 9\.9\.9/);
  // The line with a broken Wire line beside it: both are reported.
  withTree(tree('Server: 0.7.0\nWire: 11\n'), (root) => {
    const problems = notesProblems(root).filter((p) => p.includes('alpha.49'));
    assert.equal(problems.length, 2, problems.join('\n'));
  });
  // Server notes never hold it.
  only({ ...WIRE_11, notes: { 'server/0.5.3.md': 'Wire: 10\n', 'server/0.6.0.md': 'Server: 0.6.0\nWire: 11\n' } }, /docs\/releases\/server\/0\.6\.0\.md: server notes never hold a line starting with Server:/);
});
