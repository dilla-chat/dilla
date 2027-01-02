import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'check-engine-so.sh');
const dir = mkdtempSync(join(tmpdir(), 'dilla-engine-so-'));
after(() => rmSync(dir, { recursive: true, force: true }));

// The LLVM tools the check uses: the NDK's (the android job), else the host's.
const ndkBin = process.env.ANDROID_HOME && join(process.env.ANDROID_HOME, 'ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin');
const onPath = (tool) => spawnSync('sh', ['-c', `command -v ${tool}`]).status === 0;
const llvm = ndkBin && existsSync(join(ndkBin, 'llvm-nm')) ? ndkBin : null;
const tools = (llvm || (onPath('llvm-nm') && onPath('llvm-readelf'))) && onPath('cc') && onPath('ar');
const skip = tools ? false : 'needs cc, ar and llvm-nm/llvm-readelf (the NDK under ANDROID_HOME, or on PATH)';

const JNI = ['Java_livekit_org_webrtc_PeerConnectionFactory_nativeInitializeAndroidGlobals', 'Java_livekit_org_webrtc_SoftwareVideoEncoderFactory_nativeCreateFactory'];
const ENGINE = ['JNI_OnLoad', 'Java_chat_dilla_engine_NativeInit_initAndroid', 'ffi_phone_engine_uniffi_contract_version', 'uniffi_phone_engine_fn_func_canonical_address'];
const source = (symbols) => symbols.map((s) => `__attribute__((visibility("default"))) int ${s}(void) { return 1; }`).join('\n') + '\n';
function cc(args) {
  const r = spawnSync('cc', args, { encoding: 'utf8' });
  assert.equal(r.status, 0, r.stderr);
}
let n = 0;
/** A shared library exporting `symbols`, its LOAD segments aligned to `page`. */
function library(symbols, page = 16384) {
  const c = join(dir, `lib${++n}.c`);
  writeFileSync(c, source(symbols));
  const so = join(dir, `lib${n}.so`);
  cc(['-shared', '-fPIC', `-Wl,-z,max-page-size=${page}`, '-Wl,-z,separate-code', '-o', so, c]);
  return so;
}
/** A static archive defining `symbols`, as libwebrtc.a defines its JNI natives. */
function archive(symbols) {
  const c = join(dir, `a${++n}.c`);
  writeFileSync(c, source([...symbols, 'webrtc_internal_helper']));
  const o = join(dir, `a${n}.o`);
  cc(['-c', '-fPIC', '-o', o, c]);
  const a = join(dir, `a${n}.a`);
  assert.equal(spawnSync('ar', ['rcs', a, o]).status, 0);
  return a;
}
// A budget nothing here reaches, for the tests that are about something else.
const ROOMY = join(dir, 'roomy.json');
writeFileSync(ROOMY, JSON.stringify({ android: { 'arm64-v8a': { stripped: 1e9 }, x86_64: { stripped: 1e9 } } }));
const run = (args, env = {}) => spawnSync('bash', [script, ...args], {
  encoding: 'utf8',
  env: { ...process.env, ...(llvm ? { LLVM_BIN: llvm } : { LLVM_BIN: '', ANDROID_HOME: '' }), ENGINE_SIZE_BUDGET: ROOMY, ...env },
});

test('a library exporting every JNI native of libwebrtc.a, the engine entry points and UniFFI passes', { skip }, () => {
  const r = run([library([...JNI, ...ENGINE]), archive(JNI)]);
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /2 Java_livekit_org_webrtc_\* exported of 2/);
  assert.match(r.stdout, /passes/);
});

test('a version on the exported names (build-android.sh\'s version script) is not part of the name', { skip }, () => {
  const c = join(dir, 'versioned.c');
  writeFileSync(c, source([...JNI, ...ENGINE]));
  const map = join(dir, 'versioned.map');
  writeFileSync(map, `JNI_WEBRTC {\n\tglobal: ${JNI.join('; ')}; \n};\n`);
  const so = join(dir, 'versioned.so');
  cc(['-shared', '-fPIC', '-Wl,-z,max-page-size=16384', `-Wl,--version-script=${map}`, '-o', so, c]);
  const r = run([so, archive(JNI)]);
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /2 Java_livekit_org_webrtc_\* exported of 2/);
});

test('the count comes from libwebrtc.a: one native short fails', { skip }, () => {
  const r = run([library([JNI[0], ...ENGINE]), archive(JNI)]);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /exports 1 of libwebrtc\.a's 2 Java_livekit_org_webrtc_\*/);
});

for (const missing of ENGINE) {
  test(`a library without ${missing} fails`, { skip }, () => {
    const r = run([library([...JNI, ...ENGINE.filter((s) => s !== missing)]), archive(JNI)]);
    assert.equal(r.status, 1);
    assert.match(r.stderr, missing.startsWith('uniffi_') ? /exports no UniFFI function/ : new RegExp(`does not export ${missing}`));
  });
}

test('the testing probe fails a shipped library, and is what --probe asks for', { skip }, () => {
  const a = archive(JNI);
  const probed = library([...JNI, ...ENGINE, 'uniffi_phone_engine_fn_func_voice_factory_probe']);
  assert.match(run([probed, a]).stderr, /carries the testing probe/);
  assert.equal(run([probed, a]).status, 1);
  assert.equal(run([probed, a, '--probe']).status, 0);
  const plain = library([...JNI, ...ENGINE]);
  assert.equal(run([plain, a, '--probe']).status, 1);
});

test('the iPhone\'s test-host hook fails an Android library, with --probe too', { skip }, () => {
  const a = archive(JNI);
  const hooked = library([...JNI, ...ENGINE, 'phone_engine_voice_factory_check']);
  for (const extra of [[], ['--probe']]) {
    const r = run([hooked, a, ...extra]);
    assert.equal(r.status, 1);
    assert.match(r.stderr, /exports phone_engine_voice_factory_check/);
  }
});

for (const marker of ['dilla_testing_build_phone_engine', 'dilla_testing_build_media', 'dilla_testing_build_call_session_hooks', 'dilla_testing_build_call_session']) {
  test(`a build with test hooks (${marker}) fails, with --probe too`, { skip }, () => {
    const a = archive(JNI);
    const hooked = library([...JNI, ...ENGINE, 'uniffi_phone_engine_fn_func_voice_factory_probe', marker]);
    for (const extra of [[], ['--probe']]) {
      const r = run([hooked, a, ...extra]);
      assert.equal(r.status, 1);
      assert.match(r.stderr, new RegExp(`a build with test hooks: it exports ${marker}`));
    }
  });
}

test('LOAD segments aligned under 16 KB fail', { skip }, () => {
  const r = run([library([...JNI, ...ENGINE], 4096), archive(JNI)]);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /aligned to 0x1000, under 16 KB/);
});

test('size-budget.json: over its ABI budget fails, within passes, no entry for the ABI fails', { skip }, () => {
  const so = library([...JNI, ...ENGINE]);
  const a = archive(JNI);
  const budget = (json) => { const p = join(dir, `budget${++n}.json`); writeFileSync(p, JSON.stringify(json)); return p; };
  const abi = process.arch === 'arm64' ? 'arm64-v8a' : 'x86_64';
  assert.match(run([so, a], { ENGINE_SIZE_BUDGET: budget({ android: { [abi]: { stripped: 1 } } }) }).stderr, /over the budget of 1/);
  assert.equal(run([so, a], { ENGINE_SIZE_BUDGET: budget({ android: { [abi]: { stripped: 1e9 } } }) }).status, 0);
  assert.match(run([so, a], { ENGINE_SIZE_BUDGET: budget({ android: {} }) }).stderr, /has no android\["/);
});

test('size-budget.json missing, empty, malformed or not a whole number of bytes fails', { skip }, () => {
  const so = library([...JNI, ...ENGINE]);
  const a = archive(JNI);
  const abi = process.arch === 'arm64' ? 'arm64-v8a' : 'x86_64';
  const text = (body) => { const p = join(dir, `bad${++n}.json`); writeFileSync(p, body); return p; };
  const at = (value) => text(JSON.stringify({ android: { [abi]: { stripped: value } } }));
  for (const [what, file] of [
    ['missing', join(dir, 'absent.json')], ['empty', text('')], ['{}', text('{}')], ['malformed', text('{"android":')],
    ['a string', at('1000000000')], ['zero', at(0)], ['negative', at(-1)], ['a fraction', at(1e9 + 0.5)], ['null', at(null)],
  ]) {
    const r = run([so, a], { ENGINE_SIZE_BUDGET: file });
    assert.notEqual(r.status, 0, `${what}: ${r.stdout}`);
    assert.doesNotMatch(r.stdout, /passes/, what);
  }
});

test('a budget bash cannot compare, or a file of two JSON documents, never passes', { skip }, () => {
  const so = library([...JNI, ...ENGINE]);
  const a = archive(JNI);
  const abi = process.arch === 'arm64' ? 'arm64-v8a' : 'x86_64';
  const doc = (value) => `{"android":{"${abi}":{"stripped":${value}}}}`;
  // Written as text: JSON.stringify writes none of these spellings.
  for (const [what, body] of [
    ['1000.0', doc('1000.0')], ['1e3', doc('1e3')], ['1e30', doc('1e30')], ['5.6e7', doc('5.6e7')],
    ['two documents', `${doc(1)}\n${doc('1000000000')}\n`], ['two documents, the first roomy', `${doc('1000000000')}\n${doc(1)}\n`],
  ]) {
    const file = join(dir, `odd${++n}.json`);
    writeFileSync(file, body);
    const r = run([so, a], { ENGINE_SIZE_BUDGET: file });
    assert.notEqual(r.status, 0, `${what}: ${r.stdout}${r.stderr}`);
    assert.doesNotMatch(r.stdout, /passes/, what);
  }
});

test('the committed size-budget.json holds a budget for both ABIs and the release APK', () => {
  const b = JSON.parse(readFileSync(join(dirname(script), '..', 'clients/phone-engine/size-budget.json'), 'utf8'));
  for (const [abi, key] of [['arm64-v8a', 'stripped'], ['x86_64', 'stripped'], ['arm64-v8a', 'apk']]) {
    const budget = b.android[abi][key];
    const measured = b.android[abi][`${key}_measured`];
    assert.ok(Number.isInteger(budget) && budget % 500000 === 0, `${abi}.${key}`);
    // The measured size and some 5 % of headroom, rounded up to half a megabyte.
    assert.equal(budget, Math.ceil((measured * 1.05) / 500000) * 500000, `${abi}.${key}`);
    assert.ok(b.android[abi][`${key}_source`], `${abi}.${key}_source`);
  }
  for (const key of ['download', 'installed']) {
    const v = b.ios.voice_increase[key];
    assert.equal(v.budget, Math.ceil((v.measured * 1.05) / 500000) * 500000, `ios ${key}`);
  }
  assert.ok(b.ios.source && b.ios.enforced === false);
});

test('bad usage or a missing file is a tool error (exit 2)', () => {
  assert.equal(run([]).status, 2);
  assert.equal(run([join(dir, 'absent.so'), join(dir, 'absent.a')]).status, 2);
  assert.equal(run(['a', 'b', '--nope']).status, 2);
});
