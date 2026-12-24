import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { checkLogPrivacy, findLeaks } from './check-log-privacy.mjs';

const leaks = (src) => findLeaks(src, 'x.rs');

test('flags a bare {e}', () => {
  assert.equal(leaks('log::warn!("x: {e}");').length, 1);
  assert.equal(leaks('tracing::error!("x: {err:?}");').length, 1);
  assert.equal(leaks('log::warn!("x: {error:#}");').length, 1);
});

test('flags a positional to_string and a bare error argument', () => {
  assert.equal(leaks('log::warn!("x: {}", e.to_string());').length, 1);
  assert.equal(leaks('log::warn!("x: {:?}", err);').length, 1);
  assert.equal(leaks('log::warn!("x: {}", &why);').length, 1);
});

test('flags a size', () => {
  assert.equal(leaks('log::info!("a {w}x{h} frame");').length, 1);
  assert.equal(leaks('log::info!("a frame {}", frame.width);').length, 1);
  assert.equal(leaks('log::info!("rate {}", cfg.fps);').length, 1);
});

test('flags a name or title', () => {
  assert.equal(leaks('log::info!("on {}", dev.name());').length, 1);
  assert.equal(leaks('log::info!("on {}", win.title);').length, 1);
});

test('flags a path, URL, identity or id', () => {
  assert.equal(leaks('log::warn!("at {path}");').length, 1);
  assert.equal(leaks('log::warn!("at {}", p.display());').length, 1);
  assert.equal(leaks('log::warn!("at {}", file_path);').length, 1);
  assert.equal(leaks('log::warn!("from {url}");').length, 1);
  assert.equal(leaks('log::warn!("from {}", token.url);').length, 1);
  assert.equal(leaks('log::warn!("who {}", p.identity());').length, 1);
  assert.equal(leaks('log::warn!("who {identity:?}");').length, 1);
  assert.equal(leaks('log::warn!("room {id:?}");').length, 1);
  assert.equal(leaks('log::warn!("room {channel_id}");').length, 1);
  assert.equal(leaks('log::warn!("room {}", room.id);').length, 1);
  assert.equal(leaks('log::warn!("room {:?}", self.room_id);').length, 1);
});

test('does not flag id inside unrelated words', () => {
  assert.equal(leaks('log::warn!("x {valid} {paid} {identify}", valid, paid, identify);').length, 0);
  assert.equal(leaks('log::warn!("x {}", provider);').length, 0);
  assert.equal(leaks('log::warn!("x {}", e.kind());').length, 0);
  assert.equal(leaks('log::warn!("x {}", cfg.hid);').length, 0);
});

test('flags across lines', () => {
  const src = 'log::warn!(\n    "failed: {err:?}",\n);\n';
  const got = leaks(src);
  assert.equal(got.length, 1);
  assert.equal(got[0].line, 1);
  assert.equal(got[0].file, 'x.rs');
});

// `.kind()` is allowed only for std::io::ErrorKind.
test('allows a code, an io kind, and the room/open/api helpers', () => {
  assert.equal(leaks('log::warn!("x ({})", e.code());').length, 0);
  assert.equal(leaks('log::warn!("x ({:?})", e.kind());').length, 0);
  assert.equal(leaks('log::warn!("x ({})", room_code(&e));').length, 0);
  assert.equal(leaks('log::warn!("x ({})", open_code(&e));').length, 0);
  assert.equal(leaks('log::warn!("x ({})", api_code(&e));').length, 0);
});

test('does not read plain words in the message text or other macros', () => {
  assert.equal(leaks('log::info!("frame width unknown, fps off");').length, 0);
  assert.equal(leaks('println!("x: {e}");').length, 0);
  assert.equal(leaks('log::info!("n = {}", items.len());').length, 0);
});

test('ignores test modules', () => {
  const src = 'fn a() {}\n#[cfg(test)]\nmod tests {\n    fn t() { log::warn!("x: {e}"); }\n}\n';
  assert.equal(leaks(src).length, 0);
});

test('a leak before the test module still counts, with its line', () => {
  const src = 'fn a() {\n    log::warn!("x: {e}");\n}\n#[cfg(test)]\nmod tests {}\n';
  const got = leaks(src);
  assert.equal(got.length, 1);
  assert.equal(got[0].line, 2);
});

test('the walker skips tests/, vendor/ and target/, and honours the allowlist', () => {
  const root = mkdtempSync(join(tmpdir(), 'logpriv-'));
  try {
    const bad = 'fn a() { log::warn!("x: {e}"); }\n';
    for (const d of ['crate/src', 'crate/tests', 'crate/vendor/src', 'crate/target/src']) {
      mkdirSync(join(root, 'clients/desktop', d), { recursive: true });
      writeFileSync(join(root, 'clients/desktop', d, 'a.rs'), bad);
    }
    const problems = checkLogPrivacy(root, []);
    assert.equal(problems.length, 1);
    assert.match(problems[0], /clients\/desktop\/crate\/src\/a\.rs:1/);
    assert.deepEqual(checkLogPrivacy(root, [{ path: 'clients/desktop/crate/src/a.rs', needle: '{e}' }]), []);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('flags tracing fields, a target: prefix and a nested format!', () => {
  assert.equal(leaks('tracing::warn!(error = %e, "x");').length, 1);
  assert.equal(leaks('tracing::warn!(?e, "x");').length, 1);
  assert.equal(leaks('log::warn!(target: "x", "{e}");').length, 1);
  assert.equal(leaks('log::warn!(target: "x", "ok {}", e.code());').length, 0);
  assert.equal(leaks('tracing::warn!(error = %e.code(), "x");').length, 0);
  assert.equal(leaks('log::warn!("x {}", format!("{e}"));').length, 1);
});

test('checks the arguments of a nested format! and format_args!', () => {
  assert.equal(leaks('log::warn!("{}", format!("{}", e.to_string()));').length, 1);
  assert.equal(leaks('log::warn!("{}", format_args!("{:?}", err));').length, 1);
  assert.equal(leaks('log::warn!("{}", format!("{}", dev.name()));').length, 1);
  assert.equal(leaks('log::warn!("{}", format!("{}", p.display()));').length, 1);
  assert.equal(leaks('log::warn!("{}", format!("x {}", format!("{}", e)));').length, 1);
  assert.equal(leaks('log::warn!("{}", format!("code {}", e.code()));').length, 0);
});

test('flags compound size and name fields', () => {
  assert.equal(leaks('log::info!("a {}", self.frame_width);').length, 1);
  assert.equal(leaks('log::info!("a {}", dev.device_name);').length, 1);
  assert.equal(leaks('log::info!("a {}", dev.name);').length, 1);
  assert.equal(leaks('log::info!("a {frame_height}");').length, 1);
});

test('production code after a mid-file test module is still scanned', () => {
  const src = 'fn a() {}\n#[cfg(test)]\n#[allow(dead_code)]\nmod tests {\n    fn t() { log::warn!("{e}"); if x { } }\n}\nfn b() {\n    log::warn!("y: {e}");\n}\n';
  const got = leaks(src);
  assert.equal(got.length, 1);
  assert.equal(got[0].line, 8);
});
