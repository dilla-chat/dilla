import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, linkSync, mkdirSync, mkdtempSync, readdirSync, rmSync, symlinkSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { capTarget, sweepTarget, targetCapBytes, runTargetCap } from './ci-local-fs.mjs';

// The sweep and the cap, driven against fake target/ trees in a temp directory. Never the real target/.

const KIB = 1024;
const GIB = 2 ** 30;
const H1 = '1111111111111111';
const H2 = '2222222222222222';
const H3 = '3333333333333333';

/** A temp repo root whose target/ holds files of `kib` KiB each, `age` seconds old (bigger is older). */
function tree(files, { cargoToml } = {}) {
  const root = mkdtempSync(join(tmpdir(), 'dilla-sweep-'));
  if (cargoToml) writeFileSync(join(root, 'Cargo.toml'), cargoToml);
  for (const [rel, age, kib = 4, crate = 'crates/a'] of files) {
    const p = join(root, 'target', rel);
    mkdirSync(dirname(p), { recursive: true });
    writeFileSync(p, Buffer.alloc(kib * KIB, 1));
    // A deps/<stem>-<hash>.d lists the test's root source first, as rustc writes it; its crate dir holds a Cargo.toml.
    const m = /deps\/(.*)-[0-9a-f]{16}\.d$/.exec(rel);
    if (m !== null) {
      mkdirSync(join(root, crate, 'tests'), { recursive: true });
      writeFileSync(join(root, crate, 'Cargo.toml'), '[package]\nname = "x"\n');
      writeFileSync(p, `${join(root, 'target/debug/deps', basename(p).replace(/\.d$/, ''))}: ${join(root, crate, 'tests', `${m[1]}.rs`)} ${join(root, crate, 'src/lib.rs')}\n`);
    }
    const t = new Date(Date.now() - age * 1000);
    utimesSync(p, t, t);
  }
  return root;
}
const names = (root, dir) => (existsSync(join(root, 'target', dir)) ? readdirSync(join(root, 'target', dir)).sort() : []);
const idle = () => false;

test('the_sweep_keeps_the_newest_of_each_stem', () => {
  const root = tree([
    [`debug/deps/dilla_ui-${H1}`, 300], [`debug/deps/dilla_ui-${H2}`, 200], [`debug/deps/dilla_ui-${H3}`, 100],
    [`debug/deps/other_test-${H1}`, 50],
    [`debug/deps/dilla_ui-${H1}.d`, 300], [`debug/deps/dilla_ui-${H2}.d`, 200], [`debug/deps/dilla_ui-${H3}.d`, 100], [`debug/deps/other_test-${H1}.d`, 50],
    ['debug/incremental/a/x.bin', 10],
  ]);
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(names(root, 'debug/deps'), [`dilla_ui-${H3}`, `dilla_ui-${H3}.d`, `other_test-${H1}`, `other_test-${H1}.d`]);
  assert.equal(names(root, 'debug').includes('incremental'), false);
  assert.ok(r.removed >= 3 && r.after < r.before);
  rmSync(root, { recursive: true, force: true });
});

test('the_sweep_drops_superseded_test_binaries_and_their_d_files', () => {
  const root = tree([
    [`debug/deps/store-${H1}`, 200], [`debug/deps/store-${H1}.d`, 200],
    [`debug/deps/store-${H2}`, 100], [`debug/deps/store-${H2}.d`, 100],
  ]);
  sweepTarget({ root, busy: idle });
  assert.deepEqual(names(root, 'debug/deps'), [`store-${H2}`, `store-${H2}.d`]);
  rmSync(root, { recursive: true, force: true });
});

test('the_sweep_drops_superseded_workspace_rlibs_but_not_dependency_rlibs', () => {
  const root = tree([
    [`debug/deps/libdilla_core-${H1}.rlib`, 200], [`debug/deps/libdilla_core-${H2}.rlib`, 100],
    [`debug/deps/libdilla_core-${H1}.rmeta`, 200], [`debug/deps/libdilla_core-${H2}.rmeta`, 100],
    [`debug/deps/libgpui_ext-${H1}.rlib`, 200], [`debug/deps/libgpui_ext-${H2}.rlib`, 100],
    [`debug/deps/libserde-${H1}.rlib`, 200], [`debug/deps/libserde-${H2}.rlib`, 100],
  ], { cargoToml: '[workspace]\nmembers = ["clients/gpui-ext"]\n' });
  mkdirSync(join(root, 'clients', 'gpui-ext'), { recursive: true });
  writeFileSync(join(root, 'clients', 'gpui-ext', 'Cargo.toml'), '[package]\nname = "gpui-ext"\n');
  sweepTarget({ root, busy: idle });
  assert.deepEqual(names(root, 'debug/deps'), [
    `libdilla_core-${H2}.rlib`, `libdilla_core-${H2}.rmeta`,
    `libgpui_ext-${H2}.rlib`,
    `libserde-${H1}.rlib`, `libserde-${H2}.rlib`,
  ].sort());
  rmSync(root, { recursive: true, force: true });
});

test('pinned_native_crates_survive_the_sweep_and_the_cap', () => {
  const pinned = [
    `libwebrtc_sys-${H1}.rlib`, `liblivekit_ffi-${H1}.rlib`, `liblibwebrtc-${H1}.rlib`, `libopus_sys-${H1}.rlib`,
    `libring-${H1}.rlib`, `libaws_lc_sys-${H1}.rlib`, `libopenssl_sys-${H1}.rlib`, `liblibyuv_sys-${H1}.rlib`,
    `libdeepfilter_rs-${H1}.rlib`, `libbigone-${H1}.rlib`,
  ];
  const newer = pinned.map((n) => n.replace(H1, H2));
  const root = tree([
    ...pinned.map((n) => [`debug/deps/${n}`, 500]), ...newer.map((n) => [`debug/deps/${n}`, 400]),
    [`debug/deps/dilla_x-${H1}`, 100],
  ]);
  // bigone is not on the list, but its build/ output is over 100 MB, so it is pinned too.
  const big = join(root, 'target', 'debug', 'build', `bigone-${H3}`, 'out', 'big.a');
  mkdirSync(dirname(big), { recursive: true });
  writeFileSync(big, Buffer.alloc(101 * 1024 * KIB, 1));
  sweepTarget({ root, busy: idle });
  assert.equal(names(root, 'debug/deps').length, pinned.length * 2 + 1, 'the sweep keeps every pinned artifact');
  // A cap of 1 byte drops every unpinned file and still leaves the pinned ones and build/.
  capTarget({ root, capBytes: 1, busy: idle });
  assert.deepEqual(names(root, 'debug/deps'), [...pinned, ...newer].sort());
  assert.ok(existsSync(big));
  rmSync(root, { recursive: true, force: true });
});

test('build_dirs_are_never_swept', () => {
  const root = tree([
    [`debug/build/dilla_core-${H1}/out/a`, 300], [`debug/build/dilla_core-${H2}/out/a`, 100],
    [`debug/build/dilla_core-${H1}/dilla_core-${H1}`, 300], [`debug/.fingerprint/x-${H1}/f`, 300],
    ['release/big.bin', 500], ['ci-local/job.log', 500],
  ]);
  sweepTarget({ root, busy: idle });
  capTarget({ root, capBytes: 1, busy: idle });
  assert.deepEqual(names(root, 'debug/build'), [`dilla_core-${H1}`, `dilla_core-${H2}`]);
  assert.deepEqual(names(root, 'debug/.fingerprint'), [`x-${H1}`]);
  assert.deepEqual(names(root, 'release'), ['big.bin']);
  assert.deepEqual(names(root, 'ci-local'), ['job.log']);
  rmSync(root, { recursive: true, force: true });
});

test('the_cap_defaults_to_120_gib', () => {
  const warnings = [];
  assert.equal(targetCapBytes({}, (m) => warnings.push(m)), 120 * GIB);
  assert.equal(targetCapBytes({ DILLA_TARGET_CAP_GB: '' }), 120 * GIB);
  assert.equal(targetCapBytes({ DILLA_TARGET_CAP_GB: 'lots' }, (m) => warnings.push(m)), 120 * GIB);
  assert.match(warnings[0], /using 120/);
  assert.equal(targetCapBytes({ DILLA_TARGET_CAP_GB: '0' }), 0);
  assert.equal(targetCapBytes({ DILLA_TARGET_CAP_GB: '50' }), 50 * GIB);
});

test('a_busy_cargo_skips_the_sweep', () => {
  const root = tree([[`debug/deps/store-${H1}`, 200], [`debug/deps/store-${H2}`, 100], ['debug/incremental/a/x.bin', 10]]);
  const r = sweepTarget({ root, busy: () => true });
  assert.equal(r.skipped, 'busy');
  assert.equal(r.removed, 0);
  assert.deepEqual(names(root, 'debug/deps'), [`store-${H1}`, `store-${H2}`]);
  assert.ok(names(root, 'debug').includes('incremental'));
  // capTarget sweeps first, so a busy cargo stops it too, even under the cap.
  const c = capTarget({ root, capBytes: 100 * GIB, busy: () => true });
  assert.equal(c.skipped, 'busy');
  assert.deepEqual(names(root, 'debug/deps'), [`store-${H1}`, `store-${H2}`]);
  rmSync(root, { recursive: true, force: true });
});

test('the_log_line_names_the_sweep_and_the_cap', () => {
  const root = tree([[`debug/deps/store-${H1}`, 200], [`debug/deps/store-${H1}.d`, 200], [`debug/deps/store-${H2}`, 100], [`debug/deps/store-${H2}.d`, 100], ['debug/incremental/a/x.bin', 10]]);
  const line = runTargetCap(root, { DILLA_TARGET_CAP_GB: '100' }, idle);
  assert.deepEqual(names(root, 'debug/deps'), [`store-${H2}`, `store-${H2}.d`]);
  assert.match(line, /^target sweep\+cap 100G \(logical bytes; btrfs zstd stores about a third\): \dG -> \dG \(swept 3 files, capped 0 files\)$/);
  assert.equal(runTargetCap(root, { DILLA_TARGET_CAP_GB: '0' }, idle), null);
  rmSync(root, { recursive: true, force: true });
});

test('the_cap_first_pass_keeps_two_live_hashes_of_a_dependency', () => {
  const root = tree([
    [`debug/deps/libserde-${H1}.rlib`, 300], [`debug/deps/libserde-${H2}.rlib`, 100],
    [`debug/deps/libserde-${H1}.rmeta`, 300], [`debug/deps/libserde-${H2}.rmeta`, 100],
    ['debug/deps/plain_file', 500, 64],
  ]);
  // Over the cap by a little: the first pass must not take the older serde hash; the oldest-first fallback takes plain_file.
  capTarget({ root, capBytes: 40 * KIB, busy: idle });
  assert.equal(existsSync(join(root, 'target/debug/deps/plain_file')), false);
  assert.deepEqual(names(root, 'debug/deps'), [`libserde-${H1}.rlib`, `libserde-${H1}.rmeta`, `libserde-${H2}.rlib`, `libserde-${H2}.rmeta`].sort());
  rmSync(root, { recursive: true, force: true });
});

test('a_check_rmeta_and_a_build_rlib_of_a_workspace_crate_both_survive', () => {
  const root = tree([
    [`debug/deps/libdilla_x-${H1}.rmeta`, 300], [`debug/deps/libdilla_x-${H1}.d`, 300], // cargo check, earlier
    [`debug/deps/libdilla_x-${H2}.rlib`, 100], [`debug/deps/libdilla_x-${H2}.rmeta`, 100], [`debug/deps/libdilla_x-${H2}.d`, 100], // build
  ]);
  sweepTarget({ root, busy: idle });
  assert.equal(names(root, 'debug/deps').length, 5);
  // A second, newer check hash does supersede the older check hash.
  const p = (e) => join(root, 'target/debug/deps', `libdilla_x-${H3}.${e}`);
  writeFileSync(p('rmeta'), 'c');
  writeFileSync(p('d'), 'c');
  sweepTarget({ root, busy: idle });
  assert.deepEqual(names(root, 'debug/deps'), [`libdilla_x-${H2}.d`, `libdilla_x-${H2}.rlib`, `libdilla_x-${H2}.rmeta`, `libdilla_x-${H3}.d`, `libdilla_x-${H3}.rmeta`].sort());
  rmSync(root, { recursive: true, force: true });
});

test('a_pinned_stems_executable_and_d_file_survive_the_sweep', () => {
  const root = tree([
    [`debug/deps/ring-${H1}`, 300], [`debug/deps/ring-${H2}`, 100], [`debug/deps/ring-${H1}.d`, 300], [`debug/deps/ring-${H2}.d`, 100],
  ]);
  sweepTarget({ root, busy: idle });
  assert.equal(names(root, 'debug/deps').length, 4);
  rmSync(root, { recursive: true, force: true });
});

test('a_symlinked_target_or_debug_is_skipped', () => {
  const outside = mkdtempSync(join(tmpdir(), 'dilla-sweep-out-'));
  mkdirSync(join(outside, 'incremental'));
  const a = mkdtempSync(join(tmpdir(), 'dilla-sweep-'));
  symlinkSync(outside, join(a, 'target'));
  assert.equal(sweepTarget({ root: a, busy: idle }).skipped, 'symlink');
  const b = mkdtempSync(join(tmpdir(), 'dilla-sweep-'));
  mkdirSync(join(b, 'target'));
  symlinkSync(outside, join(b, 'target', 'debug'));
  assert.equal(sweepTarget({ root: b, busy: idle }).skipped, 'symlink');
  assert.equal(capTarget({ root: b, capBytes: 1, busy: idle }).skipped, 'symlink');
  assert.ok(existsSync(join(outside, 'incremental')));
  for (const d of [a, b, outside]) rmSync(d, { recursive: true, force: true });
});

test('a_hard_link_between_debug_bin_and_deps_is_counted_once_and_kept', () => {
  const root = tree([[`debug/deps/app-${H1}`, 10, 1024]]);
  linkSync(join(root, 'target/debug/deps', `app-${H1}`), join(root, 'target/debug/app'));
  const r = sweepTarget({ root, busy: idle });
  assert.ok(r.before >= 1024 * KIB && r.before < 1.5 * 1024 * KIB, `counted ${r.before}`);
  assert.equal(r.removed, 0);
  assert.ok(existsSync(join(root, 'target/debug/app')));
  assert.deepEqual(names(root, 'debug/deps'), [`app-${H1}`]);
  rmSync(root, { recursive: true, force: true });
});

test('same_named_tests_of_two_crates_are_told_apart_and_each_keeps_its_newest', () => {
  const root = tree([
    [`debug/deps/voice-${H1}`, 400], [`debug/deps/voice-${H1}.d`, 400, 4, 'clients/client'],
    [`debug/deps/voice-${H2}`, 300], [`debug/deps/voice-${H2}.d`, 300, 4, 'clients/client'],
    [`debug/deps/voice-${H3}`, 200], [`debug/deps/voice-${H3}.d`, 200, 4, 'clients/desktop'],
  ]);
  // clients/client has two builds (H1 older, H2 newer); clients/desktop has one (H3), which is older than H2 yet live.
  utimesSync(join(root, 'target/debug/deps', `voice-${H3}`), new Date(Date.now() - 100 * 1000), new Date(Date.now() - 100 * 1000));
  sweepTarget({ root, busy: idle });
  assert.deepEqual(names(root, 'debug/deps'), [`voice-${H2}`, `voice-${H2}.d`, `voice-${H3}`, `voice-${H3}.d`].sort());
  rmSync(root, { recursive: true, force: true });
});

test('an_executable_without_a_d_file_survives_the_sweep', () => {
  const root = tree([
    [`debug/deps/solo-${H1}`, 400], [`debug/deps/solo-${H2}`, 100],
    [`debug/deps/odd-${H1}`, 400], [`debug/deps/odd-${H1}.d`, 400], [`debug/deps/odd-${H2}`, 100], [`debug/deps/odd-${H2}.d`, 100],
  ]);
  // odd's .d cannot be parsed: no owner, so nothing of it is swept either.
  for (const h of [H1, H2]) writeFileSync(join(root, 'target/debug/deps', `odd-${h}.d`), 'garbage');
  sweepTarget({ root, busy: idle });
  assert.equal(names(root, 'debug/deps').length, 6);
  rmSync(root, { recursive: true, force: true });
});
