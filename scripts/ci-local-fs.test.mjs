import { afterEach, test } from 'node:test';
import assert from 'node:assert/strict';
import {
  existsSync, linkSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { capTarget, sweepTarget, targetCapBytes, runTargetCap } from './ci-local-fs.mjs';

// The sweep and the cap, driven against fake target/ trees in a temp directory. Never the real target/.

const KIB = 1024;
const GIB = 2 ** 30;
const H1 = '1111111111111111';
const H2 = '2222222222222222';
const H3 = '3333333333333333';

// Every temp directory a test makes goes when that test ends, whether it passed or failed.
const made = [];
function tmp(prefix = 'dilla-sweep-') {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  made.push(dir);
  return dir;
}
afterEach(() => {
  for (const dir of made.splice(0)) rmSync(dir, { recursive: true, force: true });
});

/** A temp repo root whose target/ holds files of `kib` KiB each, `age` seconds old (bigger is older). */
function tree(files, { cargoToml } = {}) {
  const root = tmp();
  if (cargoToml) writeFileSync(join(root, 'Cargo.toml'), cargoToml);
  return plant(root, files);
}
/** Writes `files` (rows of tree()) under `root`'s target/ and returns `root`. */
function plant(root, files) {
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
});

test('the_sweep_drops_superseded_test_binaries_and_their_d_files', () => {
  const root = tree([
    [`debug/deps/store-${H1}`, 200], [`debug/deps/store-${H1}.d`, 200],
    [`debug/deps/store-${H2}`, 100], [`debug/deps/store-${H2}.d`, 100],
  ]);
  sweepTarget({ root, busy: idle });
  assert.deepEqual(names(root, 'debug/deps'), [`store-${H2}`, `store-${H2}.d`]);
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
});

test('the_log_line_names_the_sweep_and_the_cap', () => {
  const root = tree([[`debug/deps/store-${H1}`, 200], [`debug/deps/store-${H1}.d`, 200], [`debug/deps/store-${H2}`, 100], [`debug/deps/store-${H2}.d`, 100], ['debug/incremental/a/x.bin', 10]]);
  const line = runTargetCap(root, { DILLA_TARGET_CAP_GB: '100' }, idle);
  assert.deepEqual(names(root, 'debug/deps'), [`store-${H2}`, `store-${H2}.d`]);
  assert.match(line, /^target sweep\+cap 100G \(logical bytes; btrfs zstd stores about a third\): \dG -> \dG \(swept 3 files and 0 unit directories, capped 0 files and 0 unit directories\)$/);
  assert.equal(runTargetCap(root, { DILLA_TARGET_CAP_GB: '0' }, idle), null);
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
});

test('a_pinned_stems_executable_and_d_file_survive_the_sweep', () => {
  const root = tree([
    [`debug/deps/ring-${H1}`, 300], [`debug/deps/ring-${H2}`, 100], [`debug/deps/ring-${H1}.d`, 300], [`debug/deps/ring-${H2}.d`, 100],
  ]);
  sweepTarget({ root, busy: idle });
  assert.equal(names(root, 'debug/deps').length, 4);
});

test('a_symlinked_target_or_debug_is_skipped', () => {
  const outside = tmp('dilla-sweep-out-');
  mkdirSync(join(outside, 'incremental'));
  const a = tmp();
  symlinkSync(outside, join(a, 'target'));
  assert.equal(sweepTarget({ root: a, busy: idle }).skipped, 'symlink');
  const b = tmp();
  mkdirSync(join(b, 'target'));
  symlinkSync(outside, join(b, 'target', 'debug'));
  assert.equal(sweepTarget({ root: b, busy: idle }).skipped, 'symlink');
  assert.equal(capTarget({ root: b, capBytes: 1, busy: idle }).skipped, 'symlink');
  assert.ok(existsSync(join(outside, 'incremental')));
});

test('a_hard_link_between_debug_bin_and_deps_is_counted_once_and_kept', () => {
  const root = tree([[`debug/deps/app-${H1}`, 10, 1024]]);
  linkSync(join(root, 'target/debug/deps', `app-${H1}`), join(root, 'target/debug/app'));
  const r = sweepTarget({ root, busy: idle });
  assert.ok(r.before >= 1024 * KIB && r.before < 1.5 * 1024 * KIB, `counted ${r.before}`);
  assert.equal(r.removed, 0);
  assert.ok(existsSync(join(root, 'target/debug/app')));
  assert.deepEqual(names(root, 'debug/deps'), [`app-${H1}`]);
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
});

// ---------------------------------------------------------------- cargo's per-package layout (since Rust 1.100)
//
// target/debug/build/<package>/<hash>/ is one build unit: fingerprint/ names its target, out/ holds what rustc wrote.

const H4 = '4444444444444444';
const H5 = '5555555555555555';
const H9 = '9999999999999999';
/** A 16-hex unit hash for the number `n`, for a package with many units. */
const hx = (n) => n.toString(16).padStart(16, '0');
const UNIT_KIND = /^(lib|bin|example|test-lib|test-bin|test-integration-test)-/;
const fingerprintOf = (id) => [id, `${id}.json`, `dep-${id}`, `output-${id}`, 'invoked.timestamp'];

/**
 * One unit directory `debug/build/<pkg>/<hash>/` as cargo 1.100 writes it, as rows for tree(). `id` is the name its
 * fingerprint files carry, `<kind>-<target name>`. `check` makes it the output of cargo check or clippy (an rmeta and a
 * .d, no rlib and no executable); `out` names the files of out/ itself.
 */
function unit(pkg, hash, id, age, { kib = 4, check = false, out = null } = {}) {
  const dir = `debug/build/${pkg}/${hash}`;
  const stem = id.replace(UNIT_KIND, '').replaceAll('-', '_');
  let files = out;
  if (files === null) {
    if (check) files = [`lib${stem}-${hash}.rmeta`, `${stem}-${hash}.d`];
    else if (id.startsWith('lib-')) files = [`lib${stem}-${hash}.rlib`, `lib${stem}-${hash}.rmeta`, `${stem}-${hash}.d`];
    else if (id.startsWith('test-')) files = [`${stem}-${hash}`, `${stem}-${hash}.d`];
    else files = [stem, `${stem}.d`]; // cargo writes a bin and an example without the hash
  }
  return [...fingerprintOf(id).map((n) => [`${dir}/fingerprint/${n}`, age, 1]), ...files.map((n) => [`${dir}/out/${n}`, age, kib])];
}

/** A build script's two units: the compiled script, and its run, whose out/ is the script's OUT_DIR holding `kib` KiB. */
function scriptUnits(pkg, compiled, run, age, kib = 4) {
  const c = `debug/build/${pkg}/${compiled}`;
  const r = `debug/build/${pkg}/${run}`;
  const id = 'build-script-build-script-build';
  return [
    ...fingerprintOf(id).map((n) => [`${c}/fingerprint/${n}`, age, 1]),
    [`${c}/out/build_script_build`, age], [`${c}/out/build_script_build.d`, age, 1],
    ...[`run-${id}`, `run-${id}.json`].map((n) => [`${r}/fingerprint/${n}`, age, 1]),
    ...['invoked.timestamp', 'stdout', 'stderr', 'root-output'].map((n) => [`${r}/run/${n}`, age, 1]),
    [`${r}/out/native/libnative.a`, age, kib],
  ];
}
/** The unit directories a package still has. */
const unitsOf = (root, pkg) => names(root, `debug/build/${pkg}`);
const unitDir = (root, pkg, hash) => join(root, 'target/debug/build', pkg, hash);
/** Every file under `dir`, relative, sorted: what must be untouched when a link pointed there. */
function allFiles(dir, rel = '') {
  const out = [];
  for (const n of readdirSync(join(dir, rel)).sort()) {
    if (lstatSync(join(dir, rel, n)).isDirectory()) out.push(...allFiles(dir, join(rel, n)));
    else out.push(join(rel, n));
  }
  return out;
}

test('a_superseded_unit_directory_is_swept_and_the_newest_stays', () => {
  // One row per kind of executable, each built three times: the two older hashes go, whole. A workspace library keeps
  // more than its newest (the_three_newest_library_units_of_a_stem_stay).
  const kinds = [
    ['dilla-desktop', 'bin-dilla-desktop'], ['dilla-desktop', 'test-lib-dilla_desktop'], ['dilla-desktop', 'test-bin-dilla-desktop'],
    ['dilla-desktop', 'test-integration-test-voice'], ['dilla-media', 'example-call-peer'],
  ];
  const rows = [];
  kinds.forEach(([pkg, id], k) => {
    rows.push(...unit(pkg, hx(k * 3 + 1), id, 300), ...unit(pkg, hx(k * 3 + 2), id, 200), ...unit(pkg, hx(k * 3 + 3), id, 100));
  });
  const root = tree(rows);
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [3, 6, 9, 12].map(hx));
  assert.deepEqual(unitsOf(root, 'dilla-media'), [hx(15)]);
  // The newest is whole: its fingerprint and what rustc wrote.
  assert.deepEqual(names(root, `debug/build/dilla-desktop/${hx(12)}/out`), [`voice-${hx(12)}`, `voice-${hx(12)}.d`]);
  assert.deepEqual(names(root, `debug/build/dilla-desktop/${hx(12)}/fingerprint`), fingerprintOf('test-integration-test-voice').sort());
  assert.deepEqual(names(root, `debug/build/dilla-media/${hx(15)}/out`), ['call_peer', 'call_peer.d']);
  assert.equal(r.units, 10);
  assert.equal(r.removed, 0, 'only unit directories went, no single file');
  assert.ok(r.after < r.before);
});

test('the_three_newest_library_units_of_a_stem_stay', () => {
  // Agents build several feature sets of one workspace library side by side, each under its own hash, and the sweep
  // runs after each of them. The three newest builds stay, and the three newest checks, counted apart.
  const root = tree([
    ...[500, 400, 300, 200, 100].flatMap((age, i) => unit('dilla-client', hx(i + 1), 'lib-dilla_client', age)),
    ...[450, 350, 250, 150].flatMap((age, i) => unit('dilla-client', hx(i + 11), 'lib-dilla_client', age, { check: true })),
    // Three builds and one check: nothing to take.
    ...[300, 200, 100].flatMap((age, i) => unit('dilla-media', hx(i + 1), 'lib-dilla_media', age)),
    ...unit('dilla-media', hx(11), 'lib-dilla_media', 400, { check: true }),
    // deps/, the layout before Rust 1.100, keeps one as it always did.
    [`debug/deps/libdilla_core-${H1}.rlib`, 300], [`debug/deps/libdilla_core-${H2}.rlib`, 200], [`debug/deps/libdilla_core-${H3}.rlib`, 100],
  ]);
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-client'), [3, 4, 5, 12, 13, 14].map(hx));
  assert.deepEqual(unitsOf(root, 'dilla-media'), [1, 2, 3, 11].map(hx));
  assert.deepEqual(names(root, 'debug/deps'), [`libdilla_core-${H3}.rlib`]);
  assert.equal(r.units, 3);
  assert.equal(r.removed, 2);
  // A fourth build of dilla-media pushes out its oldest, and only that.
  plant(root, unit('dilla-media', hx(4), 'lib-dilla_media', 10));
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-media'), [2, 3, 4, 11].map(hx));
  assert.deepEqual(unitsOf(root, 'dilla-client'), [3, 4, 5, 12, 13, 14].map(hx));
});

test('an_executable_keeps_only_its_newest_unit', () => {
  // Nothing is built from a test, a bin or an example, so an older hash costs one link to get back: only the newest
  // build stays, and the newest check beside it.
  const kinds = [
    ['dilla-desktop', 'test-integration-test-voice'], ['dilla-desktop', 'test-lib-dilla_desktop'], ['dilla-desktop', 'test-bin-dilla-desktop'],
    ['dilla-desktop', 'bin-dilla-desktop'], ['dilla-desktop', 'example-demo'],
  ];
  const rows = [];
  kinds.forEach(([pkg, id], k) => {
    for (let i = 1; i <= 4; i++) rows.push(...unit(pkg, hx(k * 10 + i), id, 500 - i * 100), ...unit(pkg, hx(k * 10 + 4 + i), id, 550 - i * 100, { check: true }));
  });
  const root = tree(rows);
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [0, 10, 20, 30, 40].flatMap((k) => [hx(k + 4), hx(k + 8)]));
  assert.equal(r.units, 30);
});

test('a_unit_directory_is_as_new_as_its_newest_file_and_a_tie_keeps_both', () => {
  const root = tree([
    ...unit('dilla-core', H1, 'test-integration-test-sync', 300), ...unit('dilla-core', H2, 'test-integration-test-sync', 200),
    ...unit('dilla-core', H3, 'test-integration-test-store', 300), ...unit('dilla-core', H4, 'test-integration-test-store', 300),
    [`debug/deps/flow-${H1}`, 300], [`debug/deps/flow-${H1}.d`, 300], [`debug/deps/flow-${H2}`, 300], [`debug/deps/flow-${H2}.d`, 300],
  ]);
  // H1 was rebuilt in place after H2 was built: its executable is now the newest file of the two units.
  const soon = new Date(Date.now() - 100 * 1000);
  utimesSync(join(unitDir(root, 'dilla-core', H1), 'out', `sync-${H1}`), soon, soon);
  // Neither store unit, and neither flow executable of deps/, is newer than the other: to the millisecond the same age.
  const same = new Date(Date.now() - 300 * 1000);
  for (const h of [H3, H4]) for (const f of allFiles(unitDir(root, 'dilla-core', h))) utimesSync(join(unitDir(root, 'dilla-core', h), f), same, same);
  for (const h of [H1, H2]) for (const e of ['', '.d']) utimesSync(join(root, 'target/debug/deps', `flow-${h}${e}`), same, same);
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-core'), [H1, H3, H4]);
  assert.deepEqual(names(root, 'debug/deps'), [`flow-${H1}`, `flow-${H1}.d`, `flow-${H2}`, `flow-${H2}.d`]);
  assert.equal(r.units, 1);
});

test('units_of_one_package_with_different_stems_do_not_supersede_each_other', () => {
  const root = tree([
    // One package's lib, its unit tests, its bin and two integration tests: five units, five stems, built at different times.
    ...unit('dilla-desktop', hx(1), 'lib-dilla_desktop', 500),
    ...unit('dilla-desktop', hx(2), 'test-lib-dilla_desktop', 400),
    ...unit('dilla-desktop', hx(3), 'bin-dilla-desktop', 300),
    ...unit('dilla-desktop', hx(4), 'test-integration-test-voice', 200),
    ...unit('dilla-desktop', hx(5), 'test-integration-test-slice', 100),
    // The same test name in another package belongs to that package.
    ...unit('dilla-client', hx(6), 'test-integration-test-voice', 50),
    // The control: one stem built twice.
    ...unit('dilla-client', hx(7), 'test-integration-test-sync', 40), ...unit('dilla-client', hx(8), 'test-integration-test-sync', 30),
  ]);
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [1, 2, 3, 4, 5].map(hx));
  assert.deepEqual(unitsOf(root, 'dilla-client'), [hx(6), hx(8)]);
  assert.equal(r.units, 1);
});

test('a_check_unit_and_a_build_unit_do_not_supersede_each_other', () => {
  const root = tree([
    ...unit('dilla-x', hx(1), 'lib-dilla_x', 400, { check: true }), // cargo check, earlier
    ...unit('dilla-x', hx(2), 'lib-dilla_x', 300), // cargo build
    ...unit('dilla-x', hx(3), 'test-integration-test-flow', 300, { check: true }), // cargo clippy --all-targets
    ...unit('dilla-x', hx(4), 'test-integration-test-flow', 400), // cargo test, earlier
  ]);
  assert.equal(sweepTarget({ root, busy: idle }).units, 0);
  assert.deepEqual(unitsOf(root, 'dilla-x'), [1, 2, 3, 4].map(hx));
  // A newer check of the test supersedes the older check, and not the build.
  plant(root, unit('dilla-x', hx(5), 'test-integration-test-flow', 50, { check: true }));
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-x'), [1, 2, 4, 5].map(hx));
  // Three newer checks of the library push out the first check; its one build is not counted among them.
  plant(root, [6, 7, 8].flatMap((n) => unit('dilla-x', hx(n), 'lib-dilla_x', 50 - n, { check: true })));
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-x'), [2, 4, 5, 6, 7, 8].map(hx));
});

test('a_dependency_keeps_every_hash_of_its_lib_unit_and_a_workspace_crate_keeps_three', () => {
  const four = (pkg, id) => [H1, H2, H3, H4].flatMap((h, i) => unit(pkg, h, id, 400 - i * 100));
  const root = tree([
    ...four('serde', 'lib-serde'), // one dependency, four feature sets: all live
    ...four('dilla-core', 'lib-dilla_core'),
    // Workspace members that are not named dilla-*: one by its lib's name, one whose lib is named apart from its package.
    ...four('gpui-ext', 'lib-gpui_ext'),
    ...four('emoji-data', 'lib-emoji'),
  ], { cargoToml: '[workspace]\nmembers = ["clients/gpui-ext", "clients/emoji-data"]\n' });
  for (const m of ['gpui-ext', 'emoji-data']) {
    mkdirSync(join(root, 'clients', m), { recursive: true });
    writeFileSync(join(root, 'clients', m, 'Cargo.toml'), `[package]\nname = "${m}"\n`);
  }
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(unitsOf(root, 'serde'), [H1, H2, H3, H4]);
  for (const pkg of ['dilla-core', 'gpui-ext', 'emoji-data']) assert.deepEqual(unitsOf(root, pkg), [H2, H3, H4], pkg);
  assert.equal(r.units, 3);
});

test('a_proc_macro_unit_is_never_superseded', () => {
  // A proc-macro's unit holds a .so, which the sweep never judged in deps/ either; the control is an rlib unit beside it.
  const so = (h) => ({ out: [`libdilla_macros-${h}.so`, `dilla_macros-${h}.d`] });
  const root = tree([
    ...[1, 2, 3, 4, 5].flatMap((n) => unit('dilla-macros', hx(n), 'lib-dilla_macros', 600 - n * 100, so(hx(n)))),
    ...[1, 2, 3, 4].flatMap((n) => unit('dilla-core', hx(n), 'lib-dilla_core', 600 - n * 100)),
  ]);
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-macros'), [1, 2, 3, 4, 5].map(hx));
  assert.deepEqual(unitsOf(root, 'dilla-core'), [2, 3, 4].map(hx));
});

test('the_cap_takes_executables_and_no_unit_directory_another_unit_is_built_from', () => {
  // cargo rebuilds everything built from a library that was rebuilt, and runs the build script again when the library is
  // a build-dependency (seen with cargo 1.100.1): removing a dependency's lib unit would cost the native rebuilds the
  // pinned set prevents. Nothing is built from a test, a bin or an example.
  const so = { out: [`libdilla_macros-${H1}.so`, `dilla_macros-${H1}.d`] };
  const root = tree([
    // The libraries are the oldest here, so oldest first would take them first.
    ...unit('serde', H1, 'lib-serde', 900), ...unit('serde', H2, 'lib-serde', 800), // a dependency, two feature sets
    ...unit('dilla-core', H1, 'lib-dilla_core', 700), // a workspace library
    ...unit('dilla-core', H2, 'lib-dilla_core', 650, { check: true }), // and its check
    ...unit('dilla-macros', H1, 'lib-dilla_macros', 600, so), // a proc-macro
    ...unit('dilla-core', hx(3), 'test-lib-dilla_core', 400), ...unit('dilla-core', hx(4), 'test-integration-test-sync', 300),
    ...unit('dilla-core', hx(5), 'test-bin-dilla-core', 250), ...unit('dilla-core', hx(6), 'bin-dilla-core', 200),
    ...unit('dilla-core', hx(7), 'example-demo', 100), ...unit('dilla-core', hx(8), 'test-integration-test-store', 50, { check: true }),
  ]);
  const r = capTarget({ root, capBytes: 1, busy: idle });
  assert.deepEqual(unitsOf(root, 'serde'), [H1, H2]);
  assert.deepEqual(unitsOf(root, 'dilla-core'), [H1, H2]);
  assert.deepEqual(unitsOf(root, 'dilla-macros'), [H1]);
  assert.equal(r.cappedUnits, 6);
  assert.equal(r.sweptUnits, 0);
  assert.ok(r.after > 1 && r.after < r.before);
  assert.equal(r.overCap, true, 'what is left is over the cap, and the result says so');
});

test('a_pinned_stem_keeps_its_unit_directories', () => {
  const pinned = ['webrtc-sys', 'livekit-ffi', 'libwebrtc', 'opus-sys', 'ring', 'aws-lc-sys', 'openssl-sys', 'libyuv-sys', 'deepfilter-rs'];
  // A library built four times, from the hash `from` on, and a test built twice after it: unpinned, the sweep takes the
  // oldest library and the older test.
  const built = (pkg, from) => [
    ...[0, 1, 2, 3].flatMap((i) => unit(pkg, hx(from + i), `lib-${pkg.replaceAll('-', '_')}`, 500 - i * 100)),
    ...unit(pkg, hx(from + 4), 'test-integration-test-smoke', 500), ...unit(pkg, hx(from + 5), 'test-integration-test-smoke', 400),
  ];
  const root = tree([
    ...pinned.flatMap((pkg) => built(pkg, 1)),
    // A workspace member under a pinned name (the vendored livekit): the rule would take two of its units, the pin keeps them.
    ...built('livekit', 1),
    // A crate whose build script's output is over 100 MB is pinned too, with every unit of its package.
    ...scriptUnits('dilla-big', hx(10), hx(11), 600, 101 * 1024), ...built('dilla-big', 12),
    // The control: the same shapes with a small build script.
    ...scriptUnits('dilla-small', hx(10), hx(11), 600), ...built('dilla-small', 12),
  ], { cargoToml: '[workspace]\nmembers = ["core/vendor/livekit"]\n' });
  mkdirSync(join(root, 'core/vendor/livekit'), { recursive: true });
  writeFileSync(join(root, 'core/vendor/livekit/Cargo.toml'), '[package]\nname = "livekit"\n');
  const kept = () => {
    for (const pkg of [...pinned, 'livekit']) assert.deepEqual(unitsOf(root, pkg), [1, 2, 3, 4, 5, 6].map(hx), pkg);
    assert.deepEqual(unitsOf(root, 'dilla-big'), [10, 11, 12, 13, 14, 15, 16, 17].map(hx));
  };
  const r = sweepTarget({ root, busy: idle });
  kept();
  assert.deepEqual(unitsOf(root, 'dilla-small'), [10, 11, 13, 14, 15, 17].map(hx));
  assert.equal(r.units, 2);
  // A cap of 1 byte takes every unpinned executable, and still no pinned one.
  capTarget({ root, capBytes: 1, busy: idle });
  kept();
  assert.deepEqual(unitsOf(root, 'dilla-small'), [10, 11, 13, 14, 15].map(hx));
});

test('a_workspace_test_named_like_a_pinned_crate_is_swept', () => {
  // dilla-client's tests/ring.rs is the speaking ring, not the ring crate. A pin is about a dependency's expensive
  // build, and the unit's package directory tells the two apart.
  const twice = (pkg, id) => [...unit(pkg, hx(1), id, 300), ...unit(pkg, hx(2), id, 200)];
  const root = tree([
    ...twice('dilla-client', 'test-integration-test-ring'),
    ...twice('dilla-desktop', 'test-integration-test-opus_codec'),
    ...twice('gpui-ext', 'test-integration-test-livekit_room'), // a workspace member not named dilla-*
    // Still pinned: a workspace member under a pinned name (the vendored livekit), and a dependency's unit by its stem.
    ...twice('livekit', 'test-integration-test-room'),
    ...twice('some-dep', 'test-integration-test-ring'),
    // deps/, the layout before Rust 1.100, has no package to ask: a `ring-<hash>` there stays pinned by its name.
    [`debug/deps/ring-${H1}`, 300], [`debug/deps/ring-${H1}.d`, 300], [`debug/deps/ring-${H2}`, 200], [`debug/deps/ring-${H2}.d`, 200],
  ], { cargoToml: '[workspace]\nmembers = ["clients/gpui-ext", "core/vendor/livekit"]\n' });
  for (const [dir, name] of [['clients/gpui-ext', 'gpui-ext'], ['core/vendor/livekit', 'livekit']]) {
    mkdirSync(join(root, dir), { recursive: true });
    writeFileSync(join(root, dir, 'Cargo.toml'), `[package]\nname = "${name}"\n`);
  }
  const pinnedStill = () => {
    for (const pkg of ['livekit', 'some-dep']) assert.deepEqual(unitsOf(root, pkg), [hx(1), hx(2)], pkg);
    assert.equal(names(root, 'debug/deps').length, 4);
  };
  const r = sweepTarget({ root, busy: idle });
  for (const pkg of ['dilla-client', 'dilla-desktop', 'gpui-ext']) assert.deepEqual(unitsOf(root, pkg), [hx(2)], pkg);
  pinnedStill();
  assert.equal(r.units, 3);
  // And the cap takes the newest of them like any other test.
  capTarget({ root, capBytes: 1, busy: idle });
  for (const pkg of ['dilla-client', 'dilla-desktop', 'gpui-ext']) assert.deepEqual(unitsOf(root, pkg), [], pkg);
  pinnedStill();
});

test('a_build_scripts_unit_directories_are_never_swept_or_capped', () => {
  const root = tree([
    ...scriptUnits('dilla-desktop', hx(1), hx(2), 400), ...scriptUnits('dilla-desktop', hx(3), hx(4), 300),
    ...scriptUnits('serde', hx(1), hx(2), 400), ...scriptUnits('serde', hx(3), hx(4), 300),
    // The control: the same package's library, and a test of it built twice.
    ...unit('dilla-desktop', hx(5), 'lib-dilla_desktop', 200),
    ...unit('dilla-desktop', hx(6), 'test-integration-test-voice', 200), ...unit('dilla-desktop', hx(7), 'test-integration-test-voice', 100),
  ]);
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [1, 2, 3, 4, 5, 7].map(hx));
  capTarget({ root, capBytes: 1, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [1, 2, 3, 4, 5].map(hx), 'the test went, the scripts and the library stay');
  assert.deepEqual(unitsOf(root, 'serde'), [1, 2, 3, 4].map(hx));
  assert.ok(existsSync(join(unitDir(root, 'serde', hx(4)), 'out/native/libnative.a')));
});

test('a_unit_directory_whose_stem_cannot_be_read_stays', () => {
  const id = 'test-integration-test-voice';
  const fp = (u, n = '') => join(u, 'fingerprint', n);
  const out = (u, n = '') => join(u, 'out', n);
  const cases = {
    'an empty fingerprint/': (u) => { rmSync(fp(u), { recursive: true }); mkdirSync(fp(u)); },
    'no fingerprint/': (u) => rmSync(fp(u), { recursive: true }),
    'a fingerprint/ that names two targets': (u) => { for (const n of ['lib-other', 'lib-other.json']) writeFileSync(fp(u, n), 'x'); },
    'a fingerprint/ of a kind the sweep does not know': (u) => {
      for (const n of fingerprintOf(id).slice(0, 4)) renameSync(fp(u, n), fp(u, n.replace(id, 'doc-voice')));
    },
    'a file in fingerprint/ that is not the target\'s': (u) => writeFileSync(fp(u, 'stray'), 'x'),
    'no finished-build file in fingerprint/ (a build in flight, failed or interrupted)': (u) => rmSync(fp(u, id)),
    'an artifact of another hash in out/': (u) => writeFileSync(out(u, `voice-${H9}`), 'x'),
    'an artifact of another stem in out/': (u, h) => writeFileSync(out(u, `slice-${h}`), 'x'),
    'a name in out/ that is no artifact of the target': (u) => writeFileSync(out(u, 'notes.txt'), 'x'),
    'a test executable without its hash': (u, h) => renameSync(out(u, `voice-${h}`), out(u, 'voice')),
    'an empty out/': (u) => { rmSync(out(u), { recursive: true }); mkdirSync(out(u)); },
    'no out/': (u) => rmSync(out(u), { recursive: true }),
    'a directory beside fingerprint/ and out/': (u) => { mkdirSync(join(u, 'run')); writeFileSync(join(u, 'run', 'stdout'), 'x'); },
    'a file where out/ should be': (u) => { rmSync(out(u), { recursive: true }); writeFileSync(out(u), 'x'); },
  };
  for (const [what, spoil] of Object.entries(cases)) {
    const root = tree([
      // voice, built three times: the oldest and the newest unit are spoiled below, the middle one is whole.
      ...unit('dilla-desktop', H1, id, 300), ...unit('dilla-desktop', H2, id, 200), ...unit('dilla-desktop', H3, id, 100),
      // The control: a whole stem built twice.
      ...unit('dilla-desktop', H4, 'test-integration-test-slice', 300), ...unit('dilla-desktop', H5, 'test-integration-test-slice', 200),
    ]);
    for (const h of [H1, H3]) spoil(unitDir(root, 'dilla-desktop', h), h);
    const before = [H1, H3].map((h) => allFiles(unitDir(root, 'dilla-desktop', h)));
    const r = sweepTarget({ root, busy: idle });
    // The spoiled oldest is not judged, and the spoiled newest supersedes nothing: the whole middle one stays as well.
    assert.deepEqual(unitsOf(root, 'dilla-desktop'), [H1, H2, H3, H5], what);
    assert.equal(r.units, 1, what);
    // The cap's fallback takes what it can read and leaves the rest whole, however far over the cap.
    capTarget({ root, capBytes: 1, busy: idle });
    assert.deepEqual(unitsOf(root, 'dilla-desktop'), [H1, H3], what);
    assert.deepEqual([H1, H3].map((h) => allFiles(unitDir(root, 'dilla-desktop', h))), before, what);
  }
  // A directory of a package that is not named by a 16-hex hash is no unit at all.
  const root = tree([...unit('dilla-desktop', 'scratch', id, 300), ...unit('dilla-desktop', `${H1}0`, id, 300), ...unit('dilla-desktop', H2, id, 100)]);
  sweepTarget({ root, busy: idle });
  capTarget({ root, capBytes: 1, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [`${H1}0`, 'scratch']);
});

test('what_an_interrupted_rustc_left_in_out_does_not_hide_the_stem', () => {
  // As in the real tree: an rmetaXXXXXX temp directory and the unit's own .rcgu.o objects beside a finished build. The
  // library was built three more times since, so this oldest build is the one to go.
  const root = tree([
    ...[1, 2, 3, 4].flatMap((n) => unit('dilla-client', hx(n), 'lib-dilla_client', 500 - n * 100)),
    [`debug/build/dilla-client/${hx(1)}/out/rmetaIvvWs6/full.rmeta`, 400],
    [`debug/build/dilla-client/${hx(1)}/out/dilla_client-${hx(1)}.0iozlqirj3i7lkndk9lyh4igv.1mpso46.rcgu.o`, 400],
  ]);
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-client'), [2, 3, 4].map(hx));
});

test('the_cap_removes_the_oldest_unit_directories_first_until_under_the_cap', () => {
  // Three tests, each built once, so the sweep keeps them: only the cap's fallback takes them, oldest first across both
  // layouts. The library is older than all of them and stays (see the_cap_takes_executables_...).
  const make = () => tree([
    ...unit('serde', H1, 'lib-serde', 500, { kib: 64 }),
    ...unit('dilla-core', H1, 'test-integration-test-sync', 400, { kib: 64 }),
    [`debug/deps/libold-${H4}.rlib`, 300, 64],
    ...unit('dilla-core', H2, 'test-integration-test-store', 200, { kib: 64 }),
    ...unit('dilla-media', H3, 'test-integration-test-call', 100, { kib: 64 }),
  ]);
  const left = (root) => [existsSync(unitDir(root, 'dilla-core', H1)), existsSync(join(root, 'target/debug/deps', `libold-${H4}.rlib`)),
    existsSync(unitDir(root, 'dilla-core', H2)), existsSync(unitDir(root, 'dilla-media', H3))].map(Number);
  const sizeOf = (root) => capTarget({ root, capBytes: 100 * GIB, busy: idle }).after;
  // A test's unit here is its two 64 KiB artifacts and five small fingerprint files: between 128 and 160 KiB.
  // 10 KiB over: the oldest unit goes, whole, and that is enough.
  const one = make();
  const full = sizeOf(one);
  assert.deepEqual(left(one), [1, 1, 1, 1], 'under the cap nothing goes');
  const a = capTarget({ root: one, capBytes: full - 10 * KIB, busy: idle });
  assert.deepEqual(left(one), [0, 1, 1, 1]);
  assert.deepEqual(unitsOf(one, 'dilla-core'), [H2], 'the unit directory went whole');
  assert.equal(a.cappedUnits, 1);
  assert.equal(a.capped, 0);
  assert.equal(a.units, 1);
  assert.equal(a.overCap, false);
  assert.ok(a.after <= full - 10 * KIB && a.after > 0);
  assert.ok(a.before - a.after >= 128 * KIB && a.before - a.after < 160 * KIB, `a unit is ${a.before - a.after} bytes`);
  // 160 KiB over: the oldest unit is not enough, so the next oldest goes, which is a 64 KiB file of deps/, and no more.
  const two = make();
  const b = capTarget({ root: two, capBytes: sizeOf(two) - 160 * KIB, busy: idle });
  assert.deepEqual(left(two), [0, 0, 1, 1]);
  assert.equal(b.cappedUnits, 1);
  assert.equal(b.capped, 1);
  // A cap of 1 byte takes them all, and leaves the library.
  const three = make();
  const c = capTarget({ root: three, capBytes: 1, busy: idle });
  assert.deepEqual(left(three), [0, 0, 0, 0]);
  assert.equal(c.cappedUnits, 3);
  assert.deepEqual(unitsOf(three, 'serde'), [H1]);
  assert.equal(c.overCap, true, 'the library is over a cap of 1 byte');
});

test('a_unit_executable_linked_into_target_debug_frees_nothing_until_its_last_link_goes', () => {
  const root = tree([
    ...unit('dilla-bot-core', H1, 'bin-dilla-bot-core', 300, { kib: 1024 }),
    ...unit('dilla-core', H2, 'test-integration-test-sync', 100, { kib: 64 }),
  ]);
  // cargo links target/debug/<bin> to the unit's executable.
  linkSync(join(unitDir(root, 'dilla-bot-core', H1), 'out/dilla_bot_core'), join(root, 'target/debug/dilla-bot-core'));
  // The bin's unit is the oldest and goes first. That frees its .d only: the executable's blocks stay with
  // target/debug/dilla-bot-core, so the size is still over the cap and the test goes too.
  const r = capTarget({ root, capBytes: 1100 * KIB, busy: idle });
  assert.ok(r.before >= 2 * 1024 * KIB && r.before < 3 * 1024 * KIB, `the linked executable counts once: ${r.before}`);
  assert.deepEqual(unitsOf(root, 'dilla-bot-core'), []);
  assert.deepEqual(unitsOf(root, 'dilla-core'), []);
  assert.ok(existsSync(join(root, 'target/debug/dilla-bot-core')));
  assert.ok(r.after >= 1024 * KIB && r.after <= 1100 * KIB, `what is left is the linked executable: ${r.after}`);
});

test('the_old_deps_layout_is_still_swept', () => {
  // Both layouts in one target/, as after the Rust 1.100 upgrade: one pass judges each by the one rule.
  const root = tree([
    [`debug/deps/store-${H1}`, 400], [`debug/deps/store-${H1}.d`, 400], [`debug/deps/store-${H2}`, 300], [`debug/deps/store-${H2}.d`, 300],
    [`debug/deps/libdilla_core-${H1}.rlib`, 400], [`debug/deps/libdilla_core-${H2}.rlib`, 300],
    [`debug/deps/libserde-${H1}.rlib`, 400], [`debug/deps/libserde-${H2}.rlib`, 300],
    ...unit('dilla-core', H3, 'test-integration-test-store', 200), ...unit('dilla-core', H4, 'test-integration-test-store', 100),
    [`debug/build/dilla_core-${H5}/out/a`, 400], // a build script's dir of the layout before 1.100: never swept
    ['debug/incremental/a/x.bin', 10],
  ]);
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(names(root, 'debug/deps'), [`libdilla_core-${H2}.rlib`, `libserde-${H1}.rlib`, `libserde-${H2}.rlib`, `store-${H2}`, `store-${H2}.d`]);
  assert.deepEqual(unitsOf(root, 'dilla-core'), [H4]);
  assert.deepEqual(names(root, 'debug/build'), ['dilla-core', `dilla_core-${H5}`]);
  assert.equal(names(root, 'debug').includes('incremental'), false);
  assert.equal(r.removed, 4, 'three files of deps/ and one of incremental/');
  assert.equal(r.units, 1);
});

test('a_busy_cargo_skips_the_new_layout_too', () => {
  const root = tree([
    ...unit('dilla-core', H1, 'test-integration-test-sync', 200), ...unit('dilla-core', H2, 'test-integration-test-sync', 100),
    ...unit('serde', H3, 'lib-serde', 300),
  ]);
  const busy = () => true;
  const r = sweepTarget({ root, busy });
  assert.equal(r.skipped, 'busy');
  assert.equal(r.units, 0);
  assert.equal(r.after, r.before);
  const c = capTarget({ root, capBytes: 1, busy });
  assert.equal(c.skipped, 'busy');
  assert.equal(c.units, 0);
  assert.equal(runTargetCap(root, { DILLA_TARGET_CAP_GB: '100' }, busy), 'target sweep+cap: skipped, cargo is running');
  assert.deepEqual(unitsOf(root, 'dilla-core'), [H1, H2]);
  assert.deepEqual(unitsOf(root, 'serde'), [H3]);
  // The control: the same tree, once cargo is done.
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-core'), [H2]);
});

test('a_symlink_in_the_new_layout_is_never_followed', () => {
  // What each link points at: a build/ outside any target/ whose older unit the sweep would take and whose every unit the cap would.
  const id = 'test-integration-test-sync';
  const elsewhere = () => join(tree([...unit('dilla-core', H1, id, 300), ...unit('dilla-core', H2, id, 200)]), 'target/debug/build');
  const link = (to, at) => { symlinkSync(to, at); return at; };
  // Each case plants its links in `root` and returns them.
  const cases = {
    'build/ is a link': (root, there) => {
      mkdirSync(join(root, 'target/debug'), { recursive: true });
      return [link(there, join(root, 'target/debug/build'))];
    },
    'a package directory is a link': (root, there) => {
      plant(root, [...unit('dilla-media', H1, id, 300), ...unit('dilla-media', H2, id, 200)]);
      return [link(join(there, 'dilla-core'), join(root, 'target/debug/build/dilla-core'))];
    },
    'a unit directory is a link': (root, there) => {
      plant(root, [...unit('dilla-core', H3, id, 100), ...unit('dilla-core', H4, id, 50)]);
      return [H1, H2].map((h) => link(join(there, 'dilla-core', h), unitDir(root, 'dilla-core', h)));
    },
    'out/ and fingerprint/ of a unit are links': (root, there) => {
      plant(root, [...unit('dilla-core', H3, id, 100), ...unit('dilla-core', H4, id, 50)]);
      mkdirSync(unitDir(root, 'dilla-core', H1));
      return ['out', 'fingerprint'].map((d) => link(join(there, 'dilla-core', H1, d), join(unitDir(root, 'dilla-core', H1), d)));
    },
  };
  for (const [what, plantLinks] of Object.entries(cases)) {
    const there = elsewhere();
    const before = allFiles(there);
    assert.equal(before.length, 14, what);
    const root = tmp();
    const links = plantLinks(root, there);
    const intact = () => {
      assert.deepEqual(allFiles(there), before, what);
      for (const l of links) assert.ok(lstatSync(l).isSymbolicLink(), `${what}: ${l}`);
    };
    // Where real units stand beside the links, the older real one goes: the sweep did run.
    assert.equal(sweepTarget({ root, busy: idle }).units, what === 'build/ is a link' ? 0 : 1, what);
    intact();
    // The cap takes every real unit, and still follows no link.
    capTarget({ root, capBytes: 1, busy: idle });
    intact();
    if (what !== 'build/ is a link') assert.equal(allFiles(join(root, 'target/debug/build')).length, links.length, what);
  }
});

test('nothing_outside_target_is_removed_even_when_a_listing_lies', () => {
  // A file system whose listing of build/ names `../../..` as a package: the "units" that leads to stand in the repo
  // root, outside target/. They read as whole units, so only the check at the removal itself can keep them.
  const id = 'test-integration-test-sync';
  const lying = (root) => {
    const build = join(root, 'target/debug/build');
    return { lstatSync, readFileSync, existsSync, rmSync, readdirSync: (d) => (d === build ? ['../../..', 'dilla-core'] : readdirSync(d)) };
  };
  // Two of one stem outside: the sweep would take the older.
  const one = tree([...unit('dilla-core', H1, id, 300), ...unit('../../..', H2, id, 200), ...unit('../../..', H3, id, 100)]);
  assert.ok(existsSync(join(one, H2, 'out', `sync-${H2}`)), 'the fixture stands in the repo root');
  assert.throws(() => sweepTarget({ root: one, busy: idle, fs: lying(one) }), { code: 'EOUTSIDE' });
  assert.throws(() => capTarget({ root: one, capBytes: 1, busy: idle, fs: lying(one) }), { code: 'EOUTSIDE' });
  // One outside: nothing for the sweep, and the cap's fallback would take it.
  const two = tree([...unit('dilla-core', H1, id, 300), ...unit('../../..', H2, id, 200)]);
  assert.equal(sweepTarget({ root: two, busy: idle, fs: lying(two) }).units, 0);
  assert.throws(() => capTarget({ root: two, capBytes: 1, busy: idle, fs: lying(two) }), { code: 'EOUTSIDE' });
  for (const [root, hashes] of [[one, [H2, H3]], [two, [H2]]]) {
    for (const h of hashes) assert.equal(allFiles(join(root, h)).length, 7, `${h} is whole`);
  }
});

test('the_log_line_counts_unit_directories_beside_files', () => {
  const root = tree([
    [`debug/deps/store-${H1}`, 400], [`debug/deps/store-${H2}`, 300], [`debug/deps/store-${H1}.d`, 400], [`debug/deps/store-${H2}.d`, 300],
    ...unit('dilla-core', H1, 'test-integration-test-sync', 200), ...unit('dilla-core', H2, 'test-integration-test-sync', 100),
    ...unit('dilla-media', H1, 'test-integration-test-call', 500, { kib: 64 }), ...unit('dilla-bot-core', H1, 'test-integration-test-ops', 450, { kib: 64 }),
    ...unit('serde', H1, 'lib-serde', 600, { kib: 64 }),
  ]);
  const line = runTargetCap(root, { DILLA_TARGET_CAP_GB: '100' }, idle);
  assert.match(line, /^target sweep\+cap 100G \(logical bytes; btrfs zstd stores about a third\): 0G -> 0G \(swept 2 files and 1 unit directories, capped 0 files and 0 unit directories\)$/);
  // A cap of 0.000001 GiB (about 1 KiB) is under any file that is left: the fallback takes the files of deps/ and every test's unit.
  const capped = runTargetCap(root, { DILLA_TARGET_CAP_GB: '0.000001' }, idle);
  // What is left is serde's library unit, which the cap never takes: the line says the target is still over, and why.
  assert.match(capped, /: 0G -> 0G \(swept 0 files and 0 unit directories, capped 2 files and 3 unit directories\); still over the cap: no test, bin or example is left to take, and the cap takes no library unit$/);
  assert.deepEqual(unitsOf(root, 'serde'), [H1]);
  // Under the cap the line ends at the counts.
  assert.match(runTargetCap(root, { DILLA_TARGET_CAP_GB: '100' }, idle), /capped 0 files and 0 unit directories\)$/);
});
