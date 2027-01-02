import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'check-android-apk.sh');
const dir = mkdtempSync(join(tmpdir(), 'dilla-android-apk-'));
after(() => rmSync(dir, { recursive: true, force: true }));
const has = (tool) => spawnSync('sh', ['-c', `command -v ${tool}`]).status === 0;
const skip = has('python3') && has('zipinfo') ? false : 'needs python3 and zipinfo';

const KEPT = ['Llivekit/org/webrtc/PeerConnectionFactory;', 'Llivekit/org/jni_zero/JniZero;', 'Lchat/dilla/engine/UniffiLib;', 'Lchat/dilla/engine/NativeInit;', 'Lcom/sun/jna/Native;'];
// The methods native code and JNA bind by name: [class, method].
const NATIVES = [['Lchat/dilla/engine/NativeInit;', 'initAndroid'], ['Lchat/dilla/engine/UniffiLib;', 'uniffi_phone_engine_fn_func_canonical_address']];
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
// dexdump's layout: each class names its descriptor, then its fields and methods, each with a name line. Every class
// also has a field named like a method, which is no method.
const dex = (classes, natives) => tool('dexdump', classes.map((c, i) => [
  `Class #${i}            -`, `  Class descriptor  : '${c}'`, '  Static fields     -',
  `    #0              : (in ${c})`, "      name          : 'uniffi_phone_engine_fn_field'", "      name          : 'initAndroid'",
  '  Instance fields   -', '  Direct methods    -',
  ...natives.filter(([of]) => of === c).flatMap(([, method], m) => [`    #${m}              : (in ${c})`, `      name          : '${method}'`, "      type          : '()V'"]),
  '  Virtual methods   -', '  source_file_idx   : 1',
].join('\n')).join('\n'));
/** A PHONE_ENGINE_OUT whose generated Kotlin declares these functions in UniffiLib, as UniFFI writes them. */
function glue(functions) {
  const out = join(dir, `out${++n}`);
  mkdirSync(join(out, 'kotlin', 'chat', 'dilla', 'engine'), { recursive: true });
  writeFileSync(join(out, 'kotlin', 'chat', 'dilla', 'engine', 'phone_engine.kt'), [
    'internal object IntegrityCheckingUniffiLib {', '    external fun uniffi_phone_engine_checksum_func_canonical_address(', '    ): Short', '}',
    'internal object UniffiLib {', ...functions.map((f) => `    external fun ${f}(uniffi_out_err: Pointer,\n    ): Long`), '}',
  ].join('\n'));
  return out;
}
const GLUE = glue(NATIVES.filter(([of]) => of.endsWith('UniffiLib;')).map(([, method]) => method));
/** A size budget for the arm64 release APK. */
function budget(json) {
  const path = join(dir, `budget${++n}.json`);
  writeFileSync(path, typeof json === 'string' ? json : JSON.stringify(json));
  return path;
}
const apkBudget = (bytes) => budget({ android: { 'arm64-v8a': { apk: bytes } } });
/** An LLVM_BIN whose llvm-nm lists these exported names for any library. */
function nm(symbols, code = 0) {
  const bin = join(dir, `llvm${++n}`);
  mkdirSync(bin);
  writeFileSync(join(bin, 'llvm-nm'), `#!/bin/sh\ncat <<'END'\n${symbols.join('\n')}\nEND\nexit ${code}\n`);
  chmodSync(join(bin, 'llvm-nm'), 0o755);
  return bin;
}
const SHIPPED = ['JNI_OnLoad', 'uniffi_phone_engine_fn_func_canonical_address'];
const run = (args, { classes = KEPT, natives = NATIVES, aligned = true, sizes = apkBudget(1e9), kotlin = GLUE, llvm = nm(SHIPPED) } = {}) => spawnSync('bash', [script, ...args], {
  encoding: 'utf8', env: { ...process.env, LLVM_BIN: llvm, DEXDUMP: dex(classes, natives), ZIPALIGN: tool('zipalign', '', aligned ? 0 : 1), ENGINE_SIZE_BUDGET: sizes, PHONE_ENGINE_OUT: kotlin },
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

for (const [of, method] of NATIVES) {
  test(`R8 renaming or removing the method ${method} fails, though a field bears the name`, { skip }, () => {
    const r = run([apk(arm64), 'arm64-v8a'], { natives: NATIVES.filter(([, m]) => m !== method) });
    assert.equal(r.status, 1);
    assert.match(r.stderr, new RegExp(`R8 removed or renamed .*${of.replace(/[/$;]/g, '\\$&')}.*${method === 'initAndroid' ? 'initAndroid' : 'uniffi_phone_engine_fn_'}`));
  });
}

test('an ABI without JNA\'s libjnidispatch.so fails', { skip }, () => {
  const r = run([apk(arm64.filter(([name]) => !name.includes('jnidispatch'))), 'arm64-v8a']);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /has no lib\/arm64-v8a\/libjnidispatch\.so/);
});

test('the arm64 release APK over its size budget fails', { skip }, () => {
  const over = run([apk(arm64), 'arm64-v8a'], { sizes: apkBudget(1000) });
  assert.equal(over.status, 1);
  assert.match(over.stderr, /over the budget of 1000/);
});

test('the arm64 release APK with no usable budget fails', { skip }, () => {
  for (const [what, sizes] of [
    ['missing', join(dir, 'absent.json')], ['empty', budget('')], ['no apk entry', budget({ android: {} })],
    ['malformed', budget('{')], ['a string', apkBudget('1000000000')], ['zero', apkBudget(0)],
  ]) {
    const r = run([apk(arm64), 'arm64-v8a'], { sizes });
    assert.notEqual(r.status, 0, `${what}: ${r.stdout}`);
    assert.doesNotMatch(r.stdout, /passes/, what);
  }
});

test('a budget bash cannot compare, or a file of two JSON documents, never passes', { skip }, () => {
  const doc = (value) => `{"android":{"arm64-v8a":{"apk":${value}}}}`;
  for (const [what, body] of [
    ['1000.0', doc('1000.0')], ['1e3', doc('1e3')], ['1e30', doc('1e30')], ['5.6e7', doc('5.6e7')],
    ['two documents', `${doc(1)}\n${doc('1000000000')}\n`], ['two documents, the first roomy', `${doc('1000000000')}\n${doc(1)}\n`],
  ]) {
    const r = run([apk(arm64), 'arm64-v8a'], { sizes: budget(body) });
    assert.notEqual(r.status, 0, `${what}: ${r.stdout}${r.stderr}`);
    assert.doesNotMatch(r.stdout, /passes/, what);
  }
});

test('every UniFFI function of the generated Kotlin must be in the APK, not one of them', { skip }, () => {
  const two = glue(['uniffi_phone_engine_fn_func_canonical_address', 'uniffi_phone_engine_fn_method_phoneclient_sign_out']);
  const r = run([apk(arm64), 'arm64-v8a'], { kotlin: two });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /R8 removed or renamed 1 of the 2 .*uniffi_phone_engine_fn_method_phoneclient_sign_out/);
});

test('no generated Kotlin to list the functions from is a tool error (exit 2)', { skip }, () => {
  for (const kotlin of [join(dir, 'absent'), glue([])]) assert.equal(run([apk(arm64), 'arm64-v8a'], { kotlin }).status, 2);
});

test('the x86_64 APK (the CI build, not released) has no APK budget', { skip }, () => {
  const x86 = [['classes.dex'], ['lib/x86_64/libphone_engine.so'], ['lib/x86_64/libjnidispatch.so']];
  const r = run([apk(x86), 'x86_64'], { sizes: join(dir, 'absent.json') });
  assert.equal(r.status, 0, r.stderr);
});

test('bad usage, a missing APK, or a dexdump that reads nothing is a tool error (exit 2)', { skip }, () => {
  assert.equal(run([]).status, 2);
  assert.equal(run([join(dir, 'absent.apk'), 'arm64-v8a']).status, 2);
  assert.equal(run([apk(arm64), 'arm64-v8a'], { classes: [] }).status, 2);
});

for (const [what, symbol, said] of [
  ['a build with test hooks', 'dilla_testing_build_dilla_media@@JNI_WEBRTC', /is a build with test hooks: it exports dilla_testing_build_dilla_media/],
  ['the testing probe', 'voice_factory_probe', /carries the testing probe/],
  ['the iPhone\'s test-host hook', 'phone_engine_voice_factory_check', /exports phone_engine_voice_factory_check/],
]) {
  test(`an engine in the APK that is ${what} fails`, { skip }, () => {
    const r = run([apk(arm64), 'arm64-v8a'], { llvm: nm([...SHIPPED, symbol]) });
    assert.equal(r.status, 1, r.stdout);
    assert.match(r.stderr, said);
  });
}

test('an engine whose names cannot be read is a tooling error', { skip }, () => {
  assert.equal(run([apk(arm64), 'arm64-v8a'], { llvm: nm([], 1) }).status, 2);
});
