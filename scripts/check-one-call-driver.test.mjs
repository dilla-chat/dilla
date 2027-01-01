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
    'clients/desktop/dilla-media/tests/e2e_call.rs': `use dilla_client::calls::Calls;\n${call}`,
    'clients/desktop/dilla-media/examples/call-peer.rs': call,
    'clients/desktop/dilla-desktop/src/screens/effects/sim/tests.rs': call,
    'clients/desktop/dilla-desktop/src/a.rs': `#[cfg(test)]\nmod tests {\n    ${call}}\n\n#[test]\n${call}\n#[cfg(all(test, feature = "testing"))]\nmod more { ${call} }\n#[tokio::test(start_paused = true)]\nasync ${call}`,
  }, checkOneCallDriver), []);
});

test('only the item after a test attribute is exempt, not the code after it', () => {
  const src = '#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n\nfn shipping() {\n    let m = calls.media_epoch(&g);\n}\n';
  assert.deepEqual(bypasses(src).map((b) => b.line), [7]);
  const item = '#[cfg(test)]\nuse dilla_client::calls::Calls;\nfn shipping() { client.calls().join(t); }\n';
  assert.deepEqual(bypasses(item).map((b) => b.line), [3]);
  // A feature that is not `test` is shipping code as far as this check goes.
  assert.deepEqual(bypasses('#[cfg(feature = "testing")]\nfn f() { calls.media_epoch(&g); }\n').map((b) => b.line), [2]);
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
