import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { SCOPE, checkLogPrivacy, findLeaks, loadAllowlist, maskComments } from './check-log-privacy.mjs';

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

test('flags an error behind a field path or a compound name', () => {
  for (const src of [
    'log::warn!("x {}", self.err);', 'log::warn!("x {:?}", &self.last_error);', 'log::warn!("x {}", last_err);',
    'log::warn!("x {}", state.call.error.to_string());', 'log::warn!("x {last_error}");', 'tracing::warn!(error = %self.last_error, "x");',
  ]) assert.equal(leaks(src).length, 1, src);
  for (const src of [
    'log::warn!("x {}", self.err.code());', 'log::warn!("x {}", self.errors);', 'log::warn!("x {}", terror);',
    'log::warn!("x {}", self.error_count);', 'log::warn!("x {}", self.value);', 'log::warn!("x {is_error} {}", self.has_err);', 'log::warn!("x {last_error}", last_error = self.last_error.code());',
  ]) assert.equal(leaks(src).length, 0, src);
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

test('the phone engine and the one call driver are in scope: an id or a name logged there fails', () => {
  const root = mkdtempSync(join(tmpdir(), 'logpriv-'));
  try {
    const files = {
      'clients/phone-engine/src/voice.rs': 'fn a(channel_id: &str) { log::info!("voice: joining {channel_id}"); }\n',
      'clients/desktop/dilla-call-session/src/session.rs': 'fn b(p: &P) { log::warn!("speaking: {}", p.name); }\n',
      'clients/phone-engine/bindgen/src/main.rs': 'fn c(device_id: u8) { log::debug!("{}", device_id); }\n',
      // The engine's tests and examples are not shipped code: out of scope, as the desktop's.
      'clients/phone-engine/tests/voice_live.rs': 'fn d(id: u8) { log::info!("{id}"); }\n',
    };
    for (const [path, body] of Object.entries(files)) {
      mkdirSync(join(root, path, '..'), { recursive: true });
      writeFileSync(join(root, path), body);
    }
    const problems = checkLogPrivacy(root, []);
    assert.equal(problems.length, 3, problems.join('\n'));
    assert.match(problems.join('\n'), /clients\/phone-engine\/src\/voice\.rs:1: .*channel_id/);
    assert.match(problems.join('\n'), /clients\/desktop\/dilla-call-session\/src\/session\.rs:1: .*name/);
    assert.match(problems.join('\n'), /clients\/phone-engine\/bindgen\/src\/main\.rs:1/);
    assert.deepEqual(SCOPE, [['clients', 'desktop'], ['clients', 'phone-engine']]);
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

test('a named argument bound to .code() is safe; its leaking twin is not', () => {
  assert.equal(leaks('log::warn!("x {e}", e = x.code());').length, 0);
  assert.equal(leaks('log::warn!("x {e:?}", e = x.code());').length, 0);
  assert.equal(leaks('log::warn!("x {e}", e = err);').length, 1);
  assert.equal(leaks('log::warn!("x {e}", e = x.to_string());').length, 1);
  // Only the bound name is excused: another named error placeholder still leaks.
  assert.equal(leaks('log::warn!("x {e} {err}", e = x.code());').length, 1);
  assert.equal(leaks('log::warn!("x {e}", e = x.code(), err = err);').length, 1);
  assert.equal(leaks('log::warn!("x {path}", path = x.code());').length, 0);
  assert.equal(leaks('log::warn!("x {path}", path = p);').length, 1);
});

test('a macro name inside a comment is not a call', () => {
  assert.equal(leaks('// log::warn!("{e}")\nfn a() {}').length, 0);
  assert.equal(leaks('/* log::warn!("{e}") */ fn a() {}').length, 0);
  assert.equal(leaks('/* a /* log::warn!("{e}") */ b */ fn a() {}').length, 0);
  // The real twin on the next line is still found, on the right line.
  const got = leaks('// log::warn!("{e}")\nlog::warn!("{e}");');
  assert.equal(got.length, 1);
  assert.equal(got[0].line, 2);
  // A `//` inside a string is not a comment.
  assert.equal(leaks('log::warn!("http://x {e}");').length, 1);
});

test('maskComments blanks comments, keeps strings and newlines', () => {
  const src = 'a // x\n"//y" /* z\nw */ \'/\' b';
  const out = maskComments(src);
  assert.equal(out.length, src.length);
  assert.equal(out.split('\n').length, src.split('\n').length);
  assert.ok(out.includes('"//y"'));
  assert.ok(!out.includes('x\n'));
  assert.ok(!out.includes('z'));
});

test('a char literal holding a bracket does not skew the call or the test mask', () => {
  assert.equal(leaks('log::warn!("{}", c == \'(\' );').length, 0);
  assert.equal(leaks('log::warn!("{}", c == \'(\' ); log::warn!("{e}");').length, 1);
  assert.equal(leaks('log::warn!("{} {}", c == \')\', e);').length, 1);
  assert.equal(leaks('log::warn!("{} {}", \'(\', e.code());').length, 0);
  assert.equal(leaks('log::warn!("{}", \'\\\'\' == c);').length, 0);
  assert.equal(leaks('log::warn!("{}", \'\\u{1F600}\');').length, 0);
  assert.equal(leaks('fn f<\'a>(x: &\'a str) { log::warn!("{e}"); }').length, 1);
  const src = '#[cfg(test)]\nmod tests {\n    fn t() { let c = \'}\'; log::warn!("{e}"); }\n}\nfn b() {\n    log::warn!("y: {e}");\n}\n';
  const got = leaks(src);
  assert.equal(got.length, 1);
  assert.equal(got[0].line, 6);
});

test('loadAllowlist throws on a line without path:, keeps a needle containing " #"', () => {
  const dir = mkdtempSync(join(tmpdir(), 'allow-'));
  try {
    const bad = join(dir, 'bad.allow');
    writeFileSync(bad, '# header\n\nsrc/a.rs:ok needle\nno colon here\n');
    assert.throws(() => loadAllowlist(bad), /line 4/);
    const good = join(dir, 'good.allow');
    writeFileSync(good, '# header\nsrc/a.rs: x {:#?} #tag y # a reason\nsrc/b.rs:foo::bar\n');
    assert.deepEqual(loadAllowlist(good), [
      { path: 'src/a.rs', needle: 'x {:#?} #tag y' },
      { path: 'src/b.rs', needle: 'foo::bar' },
    ]);
    assert.deepEqual(loadAllowlist(join(dir, 'missing.allow')), []);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('ruling: _name and {file_name} stay flagged', () => {
  assert.equal(leaks('log::warn!("saved {file_name}");').length, 1);
  assert.equal(leaks('log::warn!("saved {}", file_name);').length, 1);
  assert.equal(leaks('log::warn!("saved {n}", n = file_name);').length, 1);
});

test('a code call buried in a wrapper or tuple does not excuse the error beside it', () => {
  for (const src of [
    'log::warn!("{e:?}", e = (err.code(), err));',
    'log::warn!("{e}", e = describe(err.code(), &err));',
    'log::warn!("{e}", e = err.code().map(|_| err.to_string()));',
    'log::warn!("{path}", path = (p.kind(), p));',
    'log::warn!("{room_id}", room_id = (e.code(), room.id));',
    'log::warn!("{err:#?}", err = err.kind_of(err.kind()));',
    'log::warn!("{:?}", (err.code(), err));',
  ]) assert.equal(leaks(src).length, 1, src);
  for (const src of [
    'log::warn!("{}", e.code());',
    'log::warn!("{e}", e = err.code().to_owned());',
    'log::warn!("{}", err.code().as_str());',
    'log::warn!("{}", room_code(&r));',
  ]) assert.equal(leaks(src).length, 0, src);
});

test('byte and C raw strings are raw strings', () => {
  assert.equal(leaks('let a = br"\\"; log::warn!("{}//", path);').length, 1);
  assert.equal(leaks('let a = cr#"\\"#; log::warn!("{}//", path);').length, 1);
  assert.equal(leaks('let a = br"x"; log::warn!("{}", e.code());').length, 0);
});

test('a non-BMP char literal is one char', () => {
  assert.equal(leaks("log::warn!(\"{} {}\", '😀', e);").length, 1);
  assert.equal(leaks("log::warn!(\"{} {}\", '(', e.code());").length, 0);
  assert.equal(leaks("log::warn!(\"{}\", c == '😀');").length, 0);
});
