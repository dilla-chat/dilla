import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { notesProblems, wireVersions } from './check-release-notes.mjs';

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
  withTree({ notes: { 'desktop/0.2.0-alpha.9.md': 'Wire: 6\n', 'desktop/0.2.0-alpha.10.md': 'Wire: 7\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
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
