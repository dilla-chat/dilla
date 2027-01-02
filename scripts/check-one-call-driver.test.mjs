import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkOneCallDriver, definitions, maskRust, bypasses } from './check-one-call-driver.mjs';

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '..');

/** A throwaway tree of `files` ({ path: text }), handed to `run` and removed after. */
function tree(files, run) {
  const root = mkdtempSync(join(tmpdir(), 'one-call-driver-'));
  try {
    for (const [path, text] of Object.entries(files)) {
      mkdirSync(dirname(join(root, path)), { recursive: true });
      writeFileSync(join(root, path), text);
    }
    return run(root);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

const DRIVER = 'clients/desktop/dilla-call-session/src/epochs.rs';
const ONE = {
  [DRIVER]: 'pub fn feed_epochs() {}\npub fn apply_epoch() {}\n',
  'clients/desktop/dilla-call-session/src/mic.rs': 'pub fn follow_mute<F>(f: F) {}\n',
};

test('the one copy passes', () => tree(ONE, (root) => assert.deepEqual(checkOneCallDriver(root), [])));

test('a second copy of any guarded function fails, wherever it is', () => {
  for (const [path, text] of [
    ['clients/desktop/dilla-desktop/src/screens/voice/session.rs', 'fn apply_epoch(e: Option<&E>) {}\n'],
    ['clients/phone-engine/src/voice.rs', 'pub(crate) fn follow_mute<F: FnMut((bool, bool))>(f: F) {}\n'],
    ['clients/phone-engine/src/voice.rs', 'async fn feed_epochs(link: &MediaLink) {}\n'],
    ['clients/desktop/dilla-desktop/tests/voice.rs', '#[test]\nfn t() {}\nfn apply_epoch() {}\n'],
    ['experiments/gpui-voice-proof/src/main.rs', 'pub unsafe fn feed_epochs() {}\n'],
  ]) {
    const problems = tree({ ...ONE, [path]: text }, checkOneCallDriver);
    assert.equal(problems.length, 1, `${path}: ${text}`);
    assert.match(problems[0], /is defined 2 times/);
    assert.ok(problems[0].includes(path), problems[0]);
  }
});

test('a name in a comment, a string or a longer name is no definition', () => {
  const src = [
    '// fn apply_epoch() {}', '/* fn follow_mute() { /* nested */ } */', 'const S: &str = "fn feed_epochs()";',
    'const R: &str = r#"fn apply_epoch() "quoted" "#;', 'fn apply_epoch_twice() {}', 'fn re_apply_epoch() {}', 'let c = \'"\'; fn x<\'a>(s: &\'a str) {}',
  ].join('\n');
  assert.deepEqual(definitions(src), []);
  assert.deepEqual(tree({ ...ONE, 'clients/x/src/lib.rs': src }, checkOneCallDriver), []);
});

test('the masker keeps every offset and newline', () => {
  const src = 'a // b\n"c\\"d" /* e\n f */ g \'h\' r##"i"##';
  const masked = maskRust(src);
  assert.equal(masked.length, src.length);
  assert.deepEqual([...masked].map((c, i) => (c === '\n') === (src[i] === '\n')), [...src].map(() => true));
  assert.ok(!/[bdefhi]/.test(masked), masked);
  assert.ok(masked.includes('a') && masked.includes('g'), masked);
});

test('a join or a media epoch outside dilla-client fails in shipping code', () => {
  for (const code of [
    'let j = dilla_client::calls::Calls::join(&calls, target);',
    'let j = Calls::<NoHttp>::join(&c, t);',
    'let j = client.calls().join(target);',
    'let j = client\n    .calls()\n    .join(target);',
    'let m = calls.media_epoch(&group);',
    'let m = dilla_client::calls::controller::media_epoch(core, &group);',
    'use dilla_client::calls::{CallTarget, Calls};',
    'fn handle(c: &dilla_client::calls::Calls) {}',
  ]) {
    const problems = tree({ ...ONE, 'clients/phone-engine/src/voice.rs': `fn f() {\n    ${code}\n}\n` }, checkOneCallDriver);
    assert.equal(problems.length, 1, code);
    // The line the bypass starts on: the statement's second line for the chained call.
    assert.match(problems[0], code.includes('\n') ? /^clients\/phone-engine\/src\/voice\.rs:3: / : /^clients\/phone-engine\/src\/voice\.rs:2: /, problems[0]);
  }
});

test('test code, dilla-client itself, the core below it and the testkit may reach the calls', () => {
  const call = 'fn f() { let m = calls.media_epoch(&g); let j = client.calls().join(t); }\n';
  assert.deepEqual(tree({
    ...ONE,
    'clients/desktop/dilla-client/src/features/voice.rs': call,
    'core/dilla-core/src/mls/group.rs': 'pub fn media_epoch(&self) {}\n',
    'testkit/src/client.rs': call,
    'clients/desktop/dilla-media/Cargo.toml': '[package]\n',
    'clients/desktop/dilla-media/tests/e2e_call.rs': `use dilla_client::calls::Calls;\n${call}`,
    'clients/desktop/dilla-media/tests/support/live.rs': call,
    'clients/desktop/dilla-media/examples/call-peer.rs': call,
    'clients/desktop/dilla-media/benches/b.rs': call,
    'clients/desktop/dilla-desktop/src/screens/effects/sim/mod.rs': '#[cfg(test)]\nmod tests;\n#[cfg(all(test, feature = "x"))]\npub(crate) mod more_tests;\n#[cfg(test)]\nmod fixtures;\n',
    'clients/desktop/dilla-desktop/src/screens/effects/sim/tests.rs': call,
    'clients/desktop/dilla-desktop/src/screens/effects/sim/more_tests.rs': call,
    'clients/desktop/dilla-desktop/src/screens/effects/sim/fixtures/mod.rs': 'mod deep;\n',
    'clients/desktop/dilla-desktop/src/screens/effects/sim/fixtures/deep.rs': call,
    'clients/desktop/dilla-desktop/src/a.rs': `#[cfg(test)]\nmod tests {\n    ${call}}\n\n#[test]\n${call}\n#[cfg(all(test, feature = "testing"))]\nmod more { ${call} }\n#[tokio::test(start_paused = true)]\nasync ${call}`,
  }, checkOneCallDriver), []);
});

// Opus review I2: ways past the first version of the check, each from the phone engine's sources.
test('a Calls handle however it is named or reached, in shipping code, is reported', () => {
  for (const code of [
    'let calls = client.calls();\n    calls.join(t);',
    'let calls = client.calls_with(http);',
    'use dilla_client::{calls::{Calls, CallTarget}, Client};',
    'use dilla_client::calls::*;\n    let c: Calls = make();',
    'use dilla_client::calls::*;',
    'use dilla_client::calls::Calls as Handle;',
    'fn hold(c: Calls) {}',
  ]) {
    const problems = tree({ ...ONE, 'clients/phone-engine/src/voice.rs': `fn f() {\n    ${code}\n}\n` }, checkOneCallDriver);
    // Reported where the handle is first reached (a glob and a later use of `Calls` are two findings).
    assert.ok(problems.length >= 1, code);
    assert.match(problems[0], /^clients\/phone-engine\/src\/voice\.rs:2: /, problems[0]);
  }
});

// R1 review M2: the handle reached by a path to the function, not by a method call.
test('a fully qualified call to Client::calls, in shipping code, is reported', () => {
  for (const code of [
    'let j = Client::calls(c).join(t);',
    'let j = Client::calls(&c)\n        .join(t);',
    'let j = <Client>::calls(&c).join(t);',
    'let j = <dilla_client::Client>::calls(&c).join(t);',
    'let j = <Client as Reach>::calls(&c).join(t);',
    'let j = dilla_client::Client::calls(&c).join(t);',
    'let reach = dilla_client::Client::calls;',
    'let all = clients.iter().map(Client::calls);',
    'let j = Client :: calls (&c).join(t);',
    'let j = Client::r#calls(&c).join(t);',
    'use dilla_client::Client as C;\n    let j = C::calls(&c).join(t);',
  ]) {
    const problems = tree({ ...ONE, 'clients/phone-engine/src/voice.rs': `fn f() {\n    ${code}\n}\n` }, checkOneCallDriver);
    assert.equal(problems.length, 1, code);
    assert.match(problems[0], /^clients\/phone-engine\/src\/voice\.rs:\d: a path to `Client::calls`/, problems[0]);
  }
});

test('a module named calls is no path to the function', () => {
  for (const code of [
    'use dilla_client::calls;',
    'pub(crate) use dilla_client::calls as media_calls;',
    'use dilla_client::calls::CallPhase;',
    'let p = dilla_client::calls::CallPhase::In;',
    'let p = dilla_client::calls\n        ::CallPhase::In;',
    'let n = sink.calls_made();',
  ]) assert.deepEqual(bypasses(`fn f() {\n    ${code}\n}\n`), [], code);
});

test('a file is test code by its place next to a Cargo.toml or by a cfg(test) mod declaration, not by its name', () => {
  const call = 'pub fn f() { let m = calls.media_epoch(&g); }\n';
  const engine = 'clients/phone-engine';
  for (const [what, files, file] of [
    ['a tests.rs its parent declares without cfg(test)', { [`${engine}/src/lib.rs`]: 'pub mod tests;\n', [`${engine}/src/tests.rs`]: call }, `${engine}/src/tests.rs`],
    ['a *_tests.rs nobody declares', { [`${engine}/src/voice_tests.rs`]: call }, `${engine}/src/voice_tests.rs`],
    ['a tests.rs under a module declared without cfg(test)', { [`${engine}/src/lib.rs`]: 'mod voice;\n', [`${engine}/src/voice.rs`]: '#[cfg(feature = "testing")]\nmod tests;\n', [`${engine}/src/voice/tests.rs`]: call }, `${engine}/src/voice/tests.rs`],
    ['a tests folder under src', { [`${engine}/src/lib.rs`]: 'pub mod tests;\n', [`${engine}/src/tests/mod.rs`]: 'pub mod x;\n', [`${engine}/src/tests/x.rs`]: call }, `${engine}/src/tests/x.rs`],
    ['an examples folder under src', { [`${engine}/Cargo.toml`]: '[package]\n', [`${engine}/src/examples/x.rs`]: call }, `${engine}/src/examples/x.rs`],
    ['a benches folder without a Cargo.toml beside it', { [`${engine}/src/benches/x.rs`]: call }, `${engine}/src/benches/x.rs`],
    ['a tests folder of a folder that is no crate', { [`${engine}/Cargo.toml`]: '[package]\n', [`${engine}/src/tests/x.rs`]: call }, `${engine}/src/tests/x.rs`],
    ['a cfg(test) mod of another name', { [`${engine}/src/lib.rs`]: '#[cfg(test)]\nmod other;\npub mod tests;\n', [`${engine}/src/tests.rs`]: call }, `${engine}/src/tests.rs`],
  ]) {
    const problems = tree({ ...ONE, ...files }, checkOneCallDriver);
    assert.deepEqual(problems.map((p) => p.split(':')[0]), [file], what);
  }
});

test('only the item after a test attribute is exempt, not the code after it', () => {
  const src = '#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n\nfn shipping() {\n    let m = calls.media_epoch(&g);\n}\n';
  assert.deepEqual(bypasses(src).map((b) => b.line), [7]);
  const item = '#[cfg(test)]\nuse dilla_client::calls::Calls;\nfn shipping() { client.calls().join(t); }\n';
  assert.deepEqual(bypasses(item).map((b) => b.line), [3]);
  // A feature that is not `test` is shipping code as far as this check goes.
  assert.deepEqual(bypasses('#[cfg(feature = "testing")]\nfn f() { calls.media_epoch(&g); }\n').map((b) => b.line), [2]);
});

// Security review of S1: an exempt item that `;` or its own block does not end (a field, a literal's field, a match arm) may
// not take the shipping code after it along.
const SHIPPING = '\nfn shipping() {\n    let m = calls.media_epoch(&g);\n}\n';
// The shipping call is the fixture's last.
const shippingLine = (src) => src.split('\n').findLastIndex((l) => l.includes('media_epoch')) + 1;

test('a test-only struct field, literal field or match arm ends at its comma or its closing bracket', () => {
  for (const [what, src] of [
    ['a struct field', 'struct S {\n    a: u8,\n    #[cfg(test)]\n    probe: u8,\n}\n'],
    ['the last struct field, without a comma', 'struct S {\n    a: u8,\n    #[cfg(test)]\n    probe: u8\n}\n'],
    ['a generic struct field', 'struct S {\n    #[cfg(test)]\n    probe: HashMap<u8, Vec<(u8, u16)>>,\n    b: u8,\n}\n'],
    ['a tuple struct field', 'struct T(u8, #[cfg(test)] u16);\n'],
    ['a struct literal field', 'fn make() -> S {\n    S {\n        a: 1,\n        #[cfg(test)]\n        probe: 2,\n    }\n}\n'],
    ['the last literal field', 'fn make() -> S {\n    S {\n        a: 1,\n        #[cfg(test)]\n        probe: Probe::new(1, 2)\n    }\n}\n'],
    ['a match arm', 'fn pick(x: u8) -> u8 {\n    match x {\n        #[cfg(test)]\n        0 => 1,\n        _ => 2,\n    }\n}\n'],
    ['a match arm with a guard that compares', 'fn pick(x: u8) -> u8 {\n    match x {\n        #[cfg(test)]\n        n if n < 3 => 1,\n    }\n}\n'],
    ['a match arm with a block', 'fn pick(x: u8) -> u8 {\n    match x {\n        #[cfg(test)]\n        0 => { 1 }\n        _ => 2,\n    }\n}\n'],
    ['an enum variant', 'enum E {\n    A,\n    #[cfg(test)]\n    B(u8, u8)\n}\n'],
    ['an array element', 'const A: [u8; 1] = [\n    #[cfg(test)]\n    1\n];\n'],
    // The `<` is a comparison: the next arm, whose block ships, is not the exempt arm's.
    ['a compared arm before a shipping arm with a block', 'fn pick(x: u8) -> u8 {\n    match x {\n        #[cfg(test)]\n        n if n < 3 => 1,\n        _ => { let m = calls.media_epoch(&g); 2 }\n    }\n}\n'],
  ]) {
    const full = `${src}${SHIPPING}`;
    const every = full.split('\n').flatMap((l, n) => (l.includes('media_epoch') ? [n + 1] : []));
    assert.deepEqual(bypasses(full).map((b) => b.line), every, what);
  }
});

test('a test-only item with a where clause or generics is exempt up to its own block, no further', () => {
  const fns = [
    '#[cfg(test)]\nfn t<T: Into<u8>, U>(t: T, u: U) -> u8\nwhere\n    T: Copy,\n    U: Clone,\n{\n    calls.media_epoch(&g);\n    1\n}\n',
    '#[test]\nfn t() {\n    calls.media_epoch(&g);\n}\n',
    '#[cfg(test)]\nimpl<A, B> Tr for S<A, B> where A: X, B: Y {\n    fn f() { calls.media_epoch(&g); }\n}\n',
    '#[cfg(test)]\nstruct P<A, B> where A: X, B: Y {\n    a: A,\n}\n',
  ];
  for (const f of fns) {
    const full = `${f}${SHIPPING}`;
    assert.deepEqual(bypasses(full).map((b) => b.line), [shippingLine(full)], f);
  }
  // A test function's body is exempt: only the shipping call is reported.
  assert.deepEqual(bypasses(fns[0]), []);
});

test('build output, dependencies and the vendored crates are not read', () => tree({
  ...ONE,
  'target/debug/build/x/out/a.rs': 'fn apply_epoch() {}\n',
  'clients/phone-engine/target/b.rs': 'fn apply_epoch() {}\n',
  'node_modules/x/c.rs': 'fn apply_epoch() {}\n',
  'core/vendor/livekit/src/d.rs': 'fn follow_mute() {}\nfn f() { client.calls().join(t); }\n',
  '.git/e.rs': 'fn feed_epochs() {}\n',
}, (root) => assert.deepEqual(checkOneCallDriver(root), [])));

test('a guarded function that is gone altogether fails too', () => {
  const problems = tree({ [DRIVER]: 'pub fn feed_epochs() {}\n' }, checkOneCallDriver);
  assert.deepEqual(problems.map((p) => p.split(':')[0]), ['apply_epoch', 'follow_mute']);
  for (const p of problems) assert.match(p, /is defined 0 times/);
});

test('the repository has one call driver', () => assert.deepEqual(checkOneCallDriver(REPO), []));
