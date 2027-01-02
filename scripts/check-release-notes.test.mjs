import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { ASKED_ABOVE, STORE_SECTION_ABOVE, notesProblems, serverLines, wireVersions } from './check-release-notes.mjs';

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
// What desktop notes above alpha.54 hold besides, for the Store listing.
const NEW = '## What\'s new\n\nFaster.\n\n';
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
  // "Previous" is the next lower version, not the previous name: alpha.100 follows alpha.99.
  withTree({ ...WIRE_11, notes: { ...SERVER_NOTES, 'desktop/0.2.0-alpha.99.md': `${NEW}Wire: 10\n`, 'desktop/0.2.0-alpha.100.md': `${NEW}Wire: 11\n` } }, (root) => {
    const problems = notesProblems(root);
    assert.equal(problems.length, 1, problems.join('\n'));
    assert.match(problems[0], /desktop\/0\.2\.0-alpha\.100\.md: the wire changes from 10 to 11/);
  });
  // The same wire as the previous notes asks for no line, and may still carry one (a release held for another reason).
  const sameWire = { ...SERVER_NOTES, 'desktop/0.2.0-alpha.49.md': 'Server: 0.6.0\nWire: 11\n' };
  withTree({ ...WIRE_11, notes: { ...sameWire, 'desktop/0.2.0-alpha.50.md': 'Wire: 11\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  withTree({ ...WIRE_11, notes: { ...sameWire, 'desktop/0.2.0-alpha.50.md': 'Server: 0.6.0\nWire: 11\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  // A wire change that shipped before the rule existed stays as it shipped: alpha.43 after alpha.41, without the line.
  withTree({ go: 10, rust: 10, notes: { 'desktop/0.2.0-alpha.41.md': 'Wire: 9\n', 'desktop/0.2.0-alpha.43.md': 'Wire: 10\n', 'desktop/0.2.0-alpha.44.md': 'Wire: 10\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  // The first desktop notes have no previous ones, and the server's own wire changes never ask for the line.
  withTree({ ...WIRE_11, notes: { 'desktop/0.2.0-alpha.49.md': 'Wire: 11\n' } }, (root) => assert.deepEqual(notesProblems(root), []));
  withTree({ ...WIRE_11, notes: SERVER_NOTES }, (root) => assert.deepEqual(notesProblems(root), []));
});

// Fix round 2 (D). The rule asked only the newest desktop notes. With two unreleased files at once, the one that
// changes the wire was then not the newest, and nothing asked it for the line: the gate asked nothing of the
// environment, and the desktop could go public on a new wire with no server release. Now every desktop notes file
// above the last release that was public when the rule was written (ASKED_ABOVE) is asked when its wire differs from
// the file before it.
test('every_desktop_notes_file_above_alpha_47_that_changes_the_wire_is_asked', () => {
  assert.equal(ASKED_ABOVE, '0.2.0-alpha.47');
  // The desktop notes given, beside server notes whose newest file states the wire the code speaks.
  const problemsOf = (desktop, wire = 11, server = SERVER_NOTES) => withTree({ go: wire, rust: wire, notes: { ...server, ...Object.fromEntries(Object.entries(desktop).map(([version, text]) => [`desktop/${version}.md`, text])) } }, notesProblems);
  const WIRE_10_SERVER = { 'server/0.5.3.md': 'Wire: 10\n' };
  const asks = (version, from, to) => new RegExp(`^docs/releases/desktop/${version.replaceAll('.', '\\.')}\\.md: the wire changes from ${from} to ${to}, so these notes need one line "Server: <version>"`);
  const one = (desktop, pattern, wire, server) => {
    const problems = problemsOf(desktop, wire, server);
    assert.equal(problems.length, 1, problems.join('\n'));
    assert.match(problems[0], pattern);
  };
  // The release being cut changes the wire and is not the newest file: a later alpha's notes exist already ...
  one({ '0.2.0-alpha.48': 'Wire: 10\n', '0.2.0-alpha.49': 'Wire: 11\n', '0.2.0-alpha.50': 'Wire: 11\n' }, asks('0.2.0-alpha.49', 10, 11));
  // ... or the first file of the next version line does.
  one({ '0.2.0-alpha.48': 'Wire: 10\n', '0.2.0-alpha.49': 'Wire: 11\n', '0.3.0-alpha.1': `${NEW}Wire: 11\n` }, asks('0.2.0-alpha.49', 10, 11));
  // With the line on the file that changes the wire, both pass.
  for (const last of ['0.2.0-alpha.50', '0.3.0-alpha.1']) assert.deepEqual(problemsOf({ '0.2.0-alpha.48': 'Wire: 10\n', '0.2.0-alpha.49': 'Server: 0.6.0\nWire: 11\n', [last]: `${NEW}Wire: 11\n` }), []);
  // The line on a later file does not answer for the one that changed the wire.
  one({ '0.2.0-alpha.48': 'Wire: 10\n', '0.2.0-alpha.49': 'Wire: 11\n', '0.2.0-alpha.50': 'Server: 0.6.0\nWire: 11\n' }, asks('0.2.0-alpha.49', 10, 11));
  // Every change is asked, each against the file before it.
  const two = problemsOf({ '0.2.0-alpha.48': 'Wire: 10\n', '0.2.0-alpha.49': 'Wire: 11\n', '0.2.0-alpha.50': 'Wire: 12\n' }, 12, { ...SERVER_NOTES, 'server/0.7.0.md': 'Wire: 12\n' });
  assert.equal(two.length, 2, two.join('\n'));
  assert.match(two.join('\n'), asks('0.2.0-alpha.50', 11, 12));
  assert.match(two.join('\n'), new RegExp(asks('0.2.0-alpha.49', 10, 11).source, 'm'));
  // "The file before it" may be alpha.47 itself or older: the first release after it is asked against it.
  one({ '0.2.0-alpha.47': 'Wire: 10\n', '0.2.0-alpha.48': 'Wire: 11\n' }, asks('0.2.0-alpha.48', 10, 11));
  one({ '0.2.0-alpha.41': 'Wire: 9\n', '0.2.0-alpha.43': 'Wire: 10\n', '0.2.0-alpha.48': 'Wire: 11\n' }, asks('0.2.0-alpha.48', 10, 11));
  // A wire that goes back is a change too.
  one({ '0.2.0-alpha.48': 'Server: 0.6.0\nWire: 11\n', '0.2.0-alpha.49': 'Wire: 10\n' }, asks('0.2.0-alpha.49', 11, 10), 10, { ...SERVER_NOTES, 'server/0.6.1.md': 'Wire: 10\n' });
  // alpha.47 and everything below it shipped before the rule and is not asked, the newest file among them too.
  assert.deepEqual(problemsOf({ '0.2.0-alpha.46': 'Wire: 9\n', '0.2.0-alpha.47': 'Wire: 10\n' }, 10, WIRE_10_SERVER), []);
  assert.deepEqual(problemsOf({ '0.2.0-alpha.41': 'Wire: 9\n', '0.2.0-alpha.43': 'Wire: 10\n', '0.2.0-alpha.47': 'Wire: 10\n', '0.2.0-alpha.48': 'Wire: 10\n' }, 10, WIRE_10_SERVER), []);
  // What the check cannot see: alpha.49 named its server release, was tagged and then given up, and alpha.50 replaces
  // it with the same wire and no line. alpha.50 does not differ from the file before it, so it is not asked. The
  // check does not know which release went public. RELEASING.md closes this one: the notes file of a release that
  // was given up is renamed for the next alpha, with its Server: line, and never kept beside a new file.
  assert.deepEqual(problemsOf({ '0.2.0-alpha.48': 'Wire: 10\n', '0.2.0-alpha.49': 'Server: 0.6.0\nWire: 11\n', '0.2.0-alpha.50': 'Wire: 11\n' }), []);
});

// Fix round 2 (D, the review's Minor 4). The line may not name just any server release that has notes: `Server: 0.5.3`
// on the desktop notes that move to wire 11 passed, though 0.5.3 speaks wire 10 and is long out. A desktop release
// ships with a server release that speaks its wire, so the named server notes must state the same Wire.
test('the_named_server_release_speaks_the_same_wire', () => {
  const problemsOf = (desktop, server = SERVER_NOTES) => withTree({ ...WIRE_11, notes: { ...server, ...Object.fromEntries(Object.entries(desktop).map(([version, text]) => [`desktop/${version}.md`, text])) } }, notesProblems);
  const other = /^docs\/releases\/desktop\/0\.2\.0-alpha\.49\.md: names server 0\.5\.3, whose notes say Wire: 10, but these notes say Wire: 11: a desktop release ships with a server release that speaks the same wire$/;
  // The file that changes the wire names a server release on the old wire.
  let problems = problemsOf({ '0.2.0-alpha.48': 'Wire: 10\n', '0.2.0-alpha.49': 'Server: 0.5.3\nWire: 11\n' });
  assert.equal(problems.length, 1, problems.join('\n'));
  assert.match(problems[0], other);
  assert.deepEqual(problemsOf({ '0.2.0-alpha.48': 'Wire: 10\n', '0.2.0-alpha.49': 'Server: 0.6.0\nWire: 11\n' }), []);
  // A release held for another reason, on the same wire as the one before it, is checked the same way.
  problems = problemsOf({ '0.2.0-alpha.48': 'Server: 0.6.0\nWire: 11\n', '0.2.0-alpha.49': 'Server: 0.5.3\nWire: 11\n' });
  assert.equal(problems.length, 1, problems.join('\n'));
  assert.match(problems[0], other);
  // Named server notes whose own Wire line is broken are reported once, as that file's problem.
  problems = problemsOf({ '0.2.0-alpha.48': 'Wire: 10\n', '0.2.0-alpha.49': 'Server: 0.6.0\nWire: 11\n' }, { 'server/0.5.3.md': 'Wire: 10\n', 'server/0.6.0.md': 'Wire: eleven\n', 'server/0.6.1.md': 'Wire: 11\n' });
  assert.equal(problems.length, 1, problems.join('\n'));
  assert.match(problems[0], /^docs\/releases\/server\/0\.6\.0\.md: needs exactly one line that reads "Wire: <number>"/);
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

// The Microsoft Store listing's "What's new in this version" is the notes' `## What's new` section (msstore-submit.mjs).
test('desktop notes above alpha.54 need a What\'s new section the Store can take', () => {
  assert.equal(STORE_SECTION_ABOVE, '0.2.0-alpha.54');
  const check = (notes) => withTree({ notes }, notesProblems);
  // The files up to alpha.54 shipped without one, and server notes never need it.
  assert.deepEqual(check({ 'desktop/0.2.0-alpha.53.md': 'Wire: 7\n', 'desktop/0.2.0-alpha.54.md': 'Wire: 7\n', 'server/0.9.0.md': 'Wire: 7\n' }), []);
  assert.deepEqual(check({ 'desktop/0.2.0-alpha.55.md': '# a\n\n## What\'s new\n\n- Faster.\n\nWire: 7\n' }), []);
  // A fenced sample of the section before the real one is not the section (the parser is the submission's).
  const sample = '# a\n\n```markdown\n## What\'s new\n\n- An example.\n```\n\n';
  assert.deepEqual(check({ 'desktop/0.2.0-alpha.55.md': `${sample}## What's new\n\n- Faster.\n\nWire: 7\n` }), []);
  for (const [text, needle] of [
    ['# a\n\nWire: 7\n', /no "## What's new" section/],
    ['# a\n\n## What\'s new\n\nWire: 7\n', /section is empty/],
    [`${sample}Wire: 7\n`, /no "## What's new" section/],
  ]) {
    // Every file above alpha.54 is asked, not only the newest.
    const problems = check({ 'desktop/0.2.0-alpha.55.md': text, 'desktop/0.2.0-alpha.100.md': '## What\'s new\n\nFaster.\n\nWire: 7\n' });
    assert.equal(problems.length, 1, problems.join('\n'));
    assert.match(problems[0], /^docs\/releases\/desktop\/0\.2\.0-alpha\.55\.md: /);
    assert.match(problems[0], needle);
  }
});
