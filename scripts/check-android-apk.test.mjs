import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'check-android-apk.sh');
const dir = mkdtempSync(join(tmpdir(), 'dilla-android-apk-'));
after(() => rmSync(dir, { recursive: true, force: true }));
const has = (tool) => spawnSync('sh', ['-c', `command -v ${tool}`]).status === 0;
const skip = has('python3') && has('zipinfo') ? false : 'needs python3 and zipinfo';

const KEPT = ['Llivekit/org/webrtc/PeerConnectionFactory;', 'Llivekit/org/jni_zero/JniZero;', 'Lchat/dilla/engine/UniffiLib;', 'Lchat/dilla/engine/NativeInit;'];
let n = 0;
/** An APK-shaped zip: `entries` as [name, stored]. */
function apk(entries) {
  const path = join(dir, `a${++n}.apk`);
  const py = 'import sys, zipfile\nz = zipfile.ZipFile(sys.argv[1], "w")\nfor e in sys.argv[2:]:\n    name, stored = e.rsplit(":", 1)\n    z.writestr(name, b"x" * 4096, zipfile.ZIP_STORED if stored == "1" else zipfile.ZIP_DEFLATED)\nz.close()\n';
  const r = spawnSync('python3', ['-I', '-c', py, path, ...entries.map(([name, stored = true]) => `${name}:${stored ? 1 : 0}`)], { encoding: 'utf8' });
  assert.equal(r.status, 0, r.stderr);
  return path;
}
/** A stand-in tool: prints `out`, exits `code`. */
function tool(name, out, code = 0) {
  const path = join(dir, `${name}${++n}`);
  writeFileSync(path, `#!/bin/sh\ncat <<'END'\n${out}\nEND\nexit ${code}\n`);
  chmodSync(path, 0o755);
  return path;
}
const dex = (classes) => tool('dexdump', classes.map((c) => `  Class descriptor  : '${c}'`).join('\n'));
const run = (args, { classes = KEPT, aligned = true } = {}) => spawnSync('bash', [script, ...args], {
  encoding: 'utf8', env: { ...process.env, DEXDUMP: dex(classes), ZIPALIGN: tool('zipalign', '', aligned ? 0 : 1) },
});
const arm64 = [['classes.dex'], ['lib/arm64-v8a/libphone_engine.so'], ['lib/arm64-v8a/libjnidispatch.so']];

test('an arm64-only APK with its classes kept passes', { skip }, () => {
  const r = run([apk(arm64), 'arm64-v8a']);
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /passes \(lib\/: arm64-v8a\)/);
});

test('a folder of another ABI fails, even with JNA\'s library alone in it', { skip }, () => {
  const r = run([apk([...arm64, ['lib/x86_64/libjnidispatch.so']]), 'arm64-v8a']);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /lib\/ holds ABI folders \[arm64-v8a x86_64\], not \[arm64-v8a\]/);
});

test('an ABI without the engine fails', { skip }, () => {
  const r = run([apk([...arm64, ['lib/x86_64/libjnidispatch.so']]), 'arm64-v8a', 'x86_64']);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /has no lib\/x86_64\/libphone_engine\.so/);
});

test('a compressed native library fails, and so does one zipalign finds unaligned', { skip }, () => {
  assert.match(run([apk([['classes.dex'], ['lib/arm64-v8a/libphone_engine.so', false]]), 'arm64-v8a']).stderr, /libphone_engine\.so is compressed \(defN\)/);
  assert.match(run([apk(arm64), 'arm64-v8a'], { aligned: false }).stderr, /not 16 KB aligned/);
});

for (const gone of KEPT) {
  test(`R8 renaming or removing ${gone} fails`, { skip }, () => {
    const r = run([apk(arm64), 'arm64-v8a'], { classes: [...KEPT.filter((c) => c !== gone), 'La/a;'] });
    assert.equal(r.status, 1);
    assert.match(r.stderr, new RegExp(`R8 removed or renamed ${gone.replace(/[/$;]/g, '\\$&')}`));
  });
}

test('bad usage, a missing APK, or a dexdump that reads nothing is a tool error (exit 2)', { skip }, () => {
  assert.equal(run([]).status, 2);
  assert.equal(run([join(dir, 'absent.apk'), 'arm64-v8a']).status, 2);
  assert.equal(run([apk(arm64), 'arm64-v8a'], { classes: [] }).status, 2);
});
