import { afterEach, test } from 'node:test';
import assert from 'node:assert/strict';
import {
  existsSync, linkSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, renameSync, rmSync, symlinkSync, utimesSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { capTarget, cargoBusy, psNames, sweepTarget, targetCapBytes, runTargetCap } from './ci-local-fs.mjs';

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

/**
 * A temp repo root whose target/ holds files of `kib` KiB each, `age` seconds old (bigger is older). Where a file's
 * text matters, the row carries the text in place of the size.
 */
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
    writeFileSync(p, typeof kib === 'string' ? kib : Buffer.alloc(kib * KIB, 1));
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
/** A busy() that answers false `n` times and true from then on: a cargo that starts while the sweep or the cap works. */
function startsAfter(n) {
  let asked = 0;
  const busy = () => asked++ >= n;
  busy.asked = () => asked;
  return busy;
}
/** The disk use of `root`'s target/ by a fresh walk: a cap of 0 measures and removes nothing. */
const measured = (root) => capTarget({ root, capBytes: 0, busy: idle }).after;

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
//
// fingerprint/<kind>-<target> is the unit's finished-build file. cargo 1.100.1 writes 16 hex characters to it when the
// build succeeded. A source change keeps the hash, so cargo rebuilds the unit in place: it empties that file first and
// writes it back only on success. A unit whose rebuild is running, or failed, therefore holds every name of a finished
// one. Seen in this repo's target/debug/build on 2026-12-24, and what `finished: false` below stands for:
//   a lib whose rebuild failed     the file 0 bytes beside its `.json`, `dep-`, `output-` and invoked.timestamp; out/
//                                  holds the .rmeta, the .d and an empty rmetaXXXXXX/, no .rlib;
//   a bin emptied with that lib    rustc never ran for it: out/ still holds the 2.4 GB executable of the last build;
//   a lib waiting for rustc        out/ still holds the .rlib, the .rmeta and the .d of the last build;
//   a lib with rustc running       out/ holds the `.rcgu.o` objects being written.

const H4 = '4444444444444444';
const H5 = '5555555555555555';
const H9 = '9999999999999999';
/** A 16-hex unit hash for the number `n`, for a package with many units. */
const hx = (n) => n.toString(16).padStart(16, '0');
const UNIT_KIND = /^(lib|bin|example|test-lib|test-bin|test-integration-test)-/;
const fingerprintOf = (id) => [id, `${id}.json`, `dep-${id}`, `output-${id}`, 'invoked.timestamp'];
/** What a finished-build file holds: 16 hex characters, these as cargo 1.100.1 wrote them for one unit. */
const PRINT = 'feb56aad12f41332';
/** The rows of a unit's fingerprint/: its finished-build file holding `print`, the rest 1 KiB each. */
const fingerprintRows = (dir, id, age, print = PRINT) => fingerprintOf(id).map((n) => [`${dir}/fingerprint/${n}`, age, n === id ? print : 1]);

/**
 * One unit directory `debug/build/<pkg>/<hash>/` as cargo 1.100 writes it, as rows for tree(). `id` is the name its
 * fingerprint files carry, `<kind>-<target name>`. `check` makes it the output of cargo check or clippy (an rmeta and a
 * .d, no rlib and no executable); `out` names the files of out/ itself. `finished: false` is the unit while cargo
 * rebuilds it in place and after that build failed: the finished-build file emptied, every other name as a finished
 * unit has it.
 */
function unit(pkg, hash, id, age, { kib = 4, check = false, out = null, finished = true } = {}) {
  const dir = `debug/build/${pkg}/${hash}`;
  const stem = id.replace(UNIT_KIND, '').replaceAll('-', '_');
  let files = out;
  if (files === null) {
    if (check) files = [`lib${stem}-${hash}.rmeta`, `${stem}-${hash}.d`];
    else if (id.startsWith('lib-')) files = [`lib${stem}-${hash}.rlib`, `lib${stem}-${hash}.rmeta`, `${stem}-${hash}.d`];
    else if (id.startsWith('test-')) files = [`${stem}-${hash}`, `${stem}-${hash}.d`];
    else files = [stem, `${stem}.d`]; // cargo writes a bin and an example without the hash
  }
  return [...fingerprintRows(dir, id, age, finished ? PRINT : ''), ...files.map((n) => [`${dir}/out/${n}`, age, kib])];
}

/** A build script's two units: the compiled script, and its run, whose out/ is the script's OUT_DIR holding `kib` KiB. */
function scriptUnits(pkg, compiled, run, age, kib = 4) {
  const c = `debug/build/${pkg}/${compiled}`;
  const r = `debug/build/${pkg}/${run}`;
  const id = 'build-script-build-script-build';
  return [
    ...fingerprintRows(c, id, age),
    [`${c}/out/build_script_build`, age], [`${c}/out/build_script_build.d`, age, 1],
    [`${r}/fingerprint/run-${id}`, age, PRINT], [`${r}/fingerprint/run-${id}.json`, age, 1],
    ...['invoked.timestamp', 'stdout', 'stderr', 'root-output'].map((n) => [`${r}/run/${n}`, age, 1]),
    [`${r}/out/native/libnative.a`, age, kib],
  ];
}
/** The unit directories a package still has. */
const unitsOf = (root, pkg) => names(root, `debug/build/${pkg}`);
const unitDir = (root, pkg, hash) => join(root, 'target/debug/build', pkg, hash);
const HOUR = 60 * 60 * 1000;
/** Makes `path` read as untouched for `hours`: itself and every file and directory in it were last modified then. */
function untouched(path, hours, now = Date.now()) {
  const t = new Date(now - hours * HOUR);
  const walk = (p) => {
    if (lstatSync(p).isDirectory()) for (const n of readdirSync(p)) walk(join(p, n));
    utimesSync(p, t, t);
  };
  walk(path);
}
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
  // A build script's unit whose run did not finish is unknown like any other unfinished unit: it stays, and it pins
  // nothing. The package's oldest library and its older test are swept as usual.
  writeFileSync(join(unitDir(root, 'dilla-big', hx(11)), 'fingerprint', 'run-build-script-build-script-build'), '');
  assert.equal(sweepTarget({ root, busy: idle }).units, 2);
  assert.deepEqual(unitsOf(root, 'dilla-big'), [10, 11, 13, 14, 15, 17].map(hx));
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
    'no finished-build file beside its .json': (u) => rmSync(fp(u, id)),
    'a first build that failed: invoked.timestamp and output- only': (u) => { for (const n of fingerprintOf(id).slice(0, 3)) rmSync(fp(u, n)); },
    // A rebuild under the same hash: the file is there, emptied, with every other name of a finished unit around it.
    'an emptied finished-build file (a rebuild in place, in flight or failed)': (u) => writeFileSync(fp(u, id), ''),
    'a finished-build file cut short': (u) => writeFileSync(fp(u, id), PRINT.slice(0, 15)),
    'a finished-build file of 16 characters that are no fingerprint': (u) => writeFileSync(fp(u, id), 'no fingerprint!!'),
    'a link to a finished-build file where the unit\'s own should be': (u) => { rmSync(fp(u, id)); symlinkSync(join(dirname(u), H2, 'fingerprint', id), fp(u, id)); },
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

test('a_unit_whose_build_did_not_finish_is_left_alone_and_supersedes_nothing', () => {
  // The edit and build loop: the source changed, the hash did not, and cargo rebuilds the unit in place. While that
  // build runs, and after it failed, the unit is unknown: it is not removed, and it is nobody's newer sibling.
  const unfinished = { finished: false };
  const root = tree([
    // A test under two hashes. The newer one is being rebuilt, the executable of its last build still in out/.
    ...unit('dilla-desktop', hx(1), 'test-integration-test-voice', 300), ...unit('dilla-desktop', hx(2), 'test-integration-test-voice', 100, unfinished),
    // clippy's check of the bin, then a build of the bin that failed to compile and left its .d alone: read by what
    // it holds, that is a newer check.
    ...unit('dilla-desktop', hx(3), 'bin-dilla-desktop', 300, { check: true }),
    ...unit('dilla-desktop', hx(4), 'bin-dilla-desktop', 100, { finished: false, out: ['dilla_desktop.d'] }),
    // The bin under a third hash, emptied before rustc ran: its old executable is older than a finished build of the bin.
    ...unit('dilla-desktop', hx(5), 'bin-dilla-desktop', 400, unfinished), ...unit('dilla-desktop', hx(6), 'bin-dilla-desktop', 200),
    // The control: a test whose two builds both finished.
    ...unit('dilla-desktop', hx(7), 'test-integration-test-slice', 300), ...unit('dilla-desktop', hx(8), 'test-integration-test-slice', 200),
  ]);
  const whole = () => [2, 4, 5].map((n) => allFiles(unitDir(root, 'dilla-desktop', hx(n))));
  const before = whole();
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [1, 2, 3, 4, 5, 6, 8].map(hx));
  assert.equal(r.units, 1, 'only the control lost a unit');
  // A cap of 1 byte takes every executable whose build finished, the newest too, and no unfinished one.
  const c = capTarget({ root, capBytes: 1, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [2, 4, 5].map(hx));
  assert.equal(c.cappedUnits, 4);
  assert.deepEqual(whole(), before, 'the unfinished units are whole');
  // An older finished build of the test turns up beside the unfinished one, and stays.
  plant(root, unit('dilla-desktop', hx(9), 'test-integration-test-voice', 500));
  assert.equal(sweepTarget({ root, busy: idle }).units, 0);
  // Once its build has finished, the unit is judged like any other: it supersedes the older build, and the cap takes it.
  writeFileSync(join(unitDir(root, 'dilla-desktop', hx(2)), 'fingerprint', 'test-integration-test-voice'), PRINT);
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [2, 4, 5].map(hx));
  capTarget({ root, capBytes: 1, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [4, 5].map(hx));
});

test('an_unfinished_unit_does_not_count_toward_the_kept_library_units', () => {
  const root = tree([
    // Three checks of a workspace library, all live, then a build of it that failed to compile. cargo removed the rlib
    // first, so what the failed build left holds what a check holds: read by that, it is a fourth and newest check.
    ...[400, 300, 200].flatMap((age, i) => unit('dilla-client', hx(i + 1), 'lib-dilla_client', age, { check: true })),
    ...unit('dilla-client', hx(4), 'lib-dilla_client', 100, { check: true, finished: false }),
    // Three builds, then a fourth hash emptied and waiting for rustc, the rlib of its last build still in out/.
    ...[450, 350, 250].flatMap((age, i) => unit('dilla-client', hx(i + 11), 'lib-dilla_client', age)),
    ...unit('dilla-client', hx(14), 'lib-dilla_client', 50, { finished: false }),
    // The control: four finished builds of another library.
    ...[400, 300, 200, 100].flatMap((age, i) => unit('dilla-core', hx(i + 1), 'lib-dilla_core', age)),
  ]);
  // As the failed build left it: rustc's temp directory beside the rmeta and the .d.
  mkdirSync(join(unitDir(root, 'dilla-client', hx(4)), 'out', 'rmeta31VpDc'));
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-client'), [1, 2, 3, 4, 11, 12, 13, 14].map(hx), 'three finished checks and three finished builds stay');
  assert.deepEqual(unitsOf(root, 'dilla-core'), [2, 3, 4].map(hx));
  assert.equal(r.units, 1);
  // When the fourth build has finished it counts, and the oldest build is the fourth newest.
  writeFileSync(join(unitDir(root, 'dilla-client', hx(14)), 'fingerprint', 'lib-dilla_client'), PRINT);
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-client'), [1, 2, 3, 4, 12, 13, 14].map(hx));
});

test('one_unreadable_unit_does_not_pin_its_package', () => {
  // A unit that cannot be read protects itself and nothing else. The 100 MB rule is about a build script's output, and
  // a unit that cannot be read is not known to be a build script's.
  const objects = `voice-${H9}.0iozlqirj3i7lkndk9lyh4igv.1mpso46.rcgu.o`;
  const root = tree([
    // The first build of a hash, killed after rustc wrote its objects (a command timeout, Ctrl-C) and never built
    // again because the features moved on: no finished-build pair, 101 MiB.
    [`debug/build/dilla-desktop/${H9}/fingerprint/invoked.timestamp`, 50, 1],
    [`debug/build/dilla-desktop/${H9}/out/${objects}`, 50, 101 * 1024],
    // The rest of its package: a test built twice and the library built four times.
    ...unit('dilla-desktop', hx(1), 'test-integration-test-slice', 300), ...unit('dilla-desktop', hx(2), 'test-integration-test-slice', 200),
    ...[400, 300, 200, 100].flatMap((age, i) => unit('dilla-desktop', hx(i + 11), 'lib-dilla_desktop', age)),
    // The control: another package.
    ...unit('dilla-client', hx(1), 'test-integration-test-voice', 300), ...unit('dilla-client', hx(2), 'test-integration-test-voice', 200),
  ]);
  const lost = unitDir(root, 'dilla-desktop', H9);
  const r = sweepTarget({ root, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [hx(2), hx(12), hx(13), hx(14), H9]);
  assert.deepEqual(unitsOf(root, 'dilla-client'), [hx(2)]);
  assert.equal(r.units, 3);
  assert.deepEqual(allFiles(lost), ['fingerprint/invoked.timestamp', `out/${objects}`]);
  // The same 101 MiB as a rebuild in place that failed: every name of a finished unit, the finished-build file
  // emptied, the executable of the last build still in out/. A newer build of the other test is there to supersede.
  renameSync(join(lost, 'out', objects), join(lost, 'out', `voice-${H9}`));
  plant(root, [
    ...unit('dilla-desktop', H9, 'test-integration-test-voice', 50, { finished: false, out: [`voice-${H9}.d`] }),
    ...unit('dilla-desktop', hx(3), 'test-integration-test-slice', 100),
  ]);
  const whole = allFiles(lost);
  assert.equal(whole.length, 7);
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [hx(3), hx(12), hx(13), hx(14), H9]);
  // The cap takes the package's finished tests as it takes any other's, and leaves the unit it cannot read.
  capTarget({ root, capBytes: 1, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [hx(12), hx(13), hx(14), H9]);
  assert.deepEqual(unitsOf(root, 'dilla-client'), []);
  assert.deepEqual(allFiles(lost), whole);
});

test('the_cap_takes_an_unfinished_executable_untouched_for_a_day', () => {
  // A failed compile leaves every unit cargo had planned to rebuild unfinished, each with the executable of its last
  // build, until that hash builds again. If it never does they are waste, and cargo rebuilds an unfinished unit
  // whatever it holds. So the cap takes one that is a test's, a bin's or an example's once nothing in it has changed
  // for 24 hours: before any finished executable, the one untouched the longest first. The sweep never takes one.
  const unfinished = { finished: false, kib: 64 };
  const make = () => {
    const root = tree([
      ...unit('serde', H1, 'lib-serde', 900, { kib: 64 }), // never taken: what keeps the tree over a cap of 1 byte
      ...unit('dilla-desktop', hx(1), 'test-integration-test-voice', 0, unfinished),
      ...unit('dilla-desktop', hx(2), 'bin-dilla-desktop', 0, unfinished),
      ...unit('dilla-media', hx(3), 'example-call-peer', 0, unfinished),
      // A finished test, older than all of them: the cap's as well, but only after what costs nothing to lose.
      ...unit('dilla-desktop', hx(4), 'test-integration-test-slice', 0, { kib: 64 }),
    ]);
    untouched(unitDir(root, 'dilla-desktop', hx(1)), 30);
    untouched(unitDir(root, 'dilla-desktop', hx(2)), 26);
    untouched(unitDir(root, 'dilla-media', hx(3)), 49);
    untouched(unitDir(root, 'dilla-desktop', hx(4)), 60);
    return root;
  };
  const left = (root) => [unitsOf(root, 'dilla-desktop'), unitsOf(root, 'dilla-media')];
  const one = make();
  assert.equal(sweepTarget({ root: one, busy: idle }).units, 0, 'the sweep takes no unfinished unit');
  assert.deepEqual(left(one), [[1, 2, 4].map(hx), [hx(3)]]);
  // 10 KiB over: the unfinished unit untouched the longest goes, and that is enough. The finished test stays.
  const a = capTarget({ root: one, capBytes: measured(one) - 10 * KIB, busy: idle });
  assert.deepEqual(left(one), [[1, 2, 4].map(hx), []]);
  assert.deepEqual([a.cappedUnits, a.capped, a.sweptUnits, a.overCap], [1, 0, 0, false]);
  assert.equal(a.after, measured(one));
  // A cap of 1 byte: the three unfinished ones, then the finished one. The library stays.
  const two = make();
  const b = capTarget({ root: two, capBytes: 1, busy: idle });
  assert.deepEqual(left(two), [[], []]);
  assert.deepEqual(unitsOf(two, 'serde'), [H1]);
  assert.deepEqual([b.cappedUnits, b.overCap, b.unfinishedLeft], [4, true, 0]);
  // Each is a batch of its own: a cargo that starts stops the cap between two of them.
  const three = make();
  const busy = startsAfter(3);
  const c = capTarget({ root: three, capBytes: 1, busy });
  assert.deepEqual(left(three), [[hx(2), hx(4)], []], 'the two untouched the longest went');
  assert.deepEqual([c.cappedUnits, c.stopped, busy.asked()], [2, true, 4]);
  // And only a unit that reads with certainty as an executable's, in a package that is not pinned.
  const id = 'test-integration-test-voice';
  const strict = tree([
    ...unit('serde', H1, 'lib-serde', 900),
    ...unit('livekit', hx(1), 'test-integration-test-room', 0, unfinished), // a workspace member under a pinned name
    ...unit('dilla-desktop', hx(2), id, 0, { finished: false, out: [`voice-${hx(2)}`, 'notes.txt'] }), // a name that is not the target's
    ...unit('dilla-desktop', hx(3), id, 0, { finished: false, out: [`voice-${hx(3)}`, `voice-${hx(3)}.pdb`] }), // an artifact the cap does not judge
    // The first build of a hash, which never finished: no `.json`, so nothing cargo wrote says what the unit is.
    [`debug/build/dilla-desktop/${hx(4)}/fingerprint/invoked.timestamp`, 0, 1], [`debug/build/dilla-desktop/${hx(4)}/fingerprint/output-${id}`, 0, 1],
    [`debug/build/dilla-desktop/${hx(4)}/out/voice-${hx(4)}.d`, 0],
    ...unit('dilla-desktop', hx(5), id, 0, unfinished), // the control
  ], { cargoToml: '[workspace]\nmembers = ["core/vendor/livekit"]\n' });
  mkdirSync(join(strict, 'core/vendor/livekit'), { recursive: true });
  writeFileSync(join(strict, 'core/vendor/livekit/Cargo.toml'), '[package]\nname = "livekit"\n');
  for (const [pkg, n] of [['livekit', 1], ['dilla-desktop', 2], ['dilla-desktop', 3], ['dilla-desktop', 4], ['dilla-desktop', 5]]) untouched(unitDir(strict, pkg, hx(n)), 72);
  const d = capTarget({ root: strict, capBytes: 1, busy: idle });
  assert.deepEqual(unitsOf(strict, 'dilla-desktop'), [2, 3, 4].map(hx));
  assert.deepEqual(unitsOf(strict, 'livekit'), [hx(1)]);
  assert.deepEqual([d.cappedUnits, d.unfinishedLeft], [1, 0]);
});

test('the_cap_leaves_an_unfinished_executable_touched_today', () => {
  // An unfinished unit that changed lately may be a build that is running, or one that failed a moment ago and is
  // built again next. "Nothing in it changed" is read from the newest of all its files and directories.
  const unfinished = { finished: false, kib: 64 };
  const now = Date.now();
  const make = () => {
    const root = tree([
      ...unit('serde', H1, 'lib-serde', 900, { kib: 64 }),
      ...unit('dilla-desktop', hx(1), 'test-integration-test-voice', 0, unfinished),
      ...unit('dilla-desktop', hx(2), 'test-integration-test-slice', 0, unfinished),
      ...unit('dilla-desktop', hx(3), 'bin-dilla-desktop', 0, unfinished),
      ...unit('dilla-desktop', hx(4), 'test-integration-test-quit', 0, { kib: 64 }), // the control: finished, so the cap takes it
    ]);
    const dir = (n) => unitDir(root, 'dilla-desktop', hx(n));
    // An hour short of a day.
    untouched(dir(1), 23, now);
    // Three days old but for one file: cargo wrote invoked.timestamp an hour ago.
    untouched(dir(2), 72, now);
    untouched(join(dir(2), 'fingerprint/invoked.timestamp'), 1, now);
    // Three days old, every file of it. out/ itself changed an hour ago, as when a name in it comes or goes.
    untouched(dir(3), 72, now);
    utimesSync(join(dir(3), 'out'), new Date(now - HOUR), new Date(now - HOUR));
    return root;
  };
  const root = make();
  const whole = () => [1, 2, 3].map((n) => allFiles(unitDir(root, 'dilla-desktop', hx(n))));
  const before = whole();
  const r = capTarget({ root, capBytes: 1, busy: idle, now });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [1, 2, 3].map(hx));
  assert.deepEqual(whole(), before);
  assert.deepEqual([r.cappedUnits, r.overCap, r.unfinishedLeft], [1, true, 3]);
  // A minute before the first one is a day old it still stays. A minute after, it goes, and only it.
  capTarget({ root, capBytes: 1, busy: idle, now: now + HOUR - 60 * 1000 });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [1, 2, 3].map(hx));
  const later = capTarget({ root, capBytes: 1, busy: idle, now: now + HOUR + 60 * 1000 });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [2, 3].map(hx));
  assert.deepEqual([later.cappedUnits, later.overCap, later.unfinishedLeft], [1, true, 2]);
  // The line says what is left, and why it was not taken.
  assert.match(
    runTargetCap(make(), { DILLA_TARGET_CAP_GB: '0.000001' }, idle),
    /capped 0 files and 1 unit directories\); still over the cap: no finished test, bin or example is left to take, 3 unfinished ones changed in the last 24 hours and wait, and the cap takes no library unit$/,
  );
  // One is "one" and "waits".
  const single = tree([...unit('serde', H1, 'lib-serde', 900, { kib: 64 }), ...unit('dilla-desktop', hx(1), 'bin-dilla-desktop', 0, unfinished)]);
  assert.match(runTargetCap(single, { DILLA_TARGET_CAP_GB: '0.000001' }, idle), / left to take, 1 unfinished one changed in the last 24 hours and waits, and the cap /);
  // A unit that cannot be read through when the cap comes to it counts as changed just now. Here its out/ stops
  // answering after the sweep's reading: from the second busy(), which is asked before the sweep's one removal.
  const odd = tree([
    ...unit('serde', H1, 'lib-serde', 900, { kib: 64 }),
    ...unit('dilla-desktop', hx(1), 'test-integration-test-voice', 0, unfinished),
    ...unit('dilla-desktop', hx(2), 'test-integration-test-slice', 300), ...unit('dilla-desktop', hx(3), 'test-integration-test-slice', 200),
  ]);
  untouched(unitDir(odd, 'dilla-desktop', hx(1)), 72);
  let asked = 0;
  const gone = join(unitDir(odd, 'dilla-desktop', hx(1)), 'out');
  const fs = {
    readFileSync, existsSync, rmSync, readdirSync,
    lstatSync: (p) => {
      if (asked >= 2 && p === gone) throw Object.assign(new Error('EACCES'), { code: 'EACCES' });
      return lstatSync(p);
    },
  };
  const o = capTarget({ root: odd, capBytes: 1, busy: () => { asked++; return false; }, fs });
  assert.deepEqual(unitsOf(odd, 'dilla-desktop'), [hx(1)]);
  assert.deepEqual([o.sweptUnits, o.cappedUnits, o.unfinishedLeft], [1, 1, 1]);
});

test('the_cap_never_takes_an_unfinished_library', () => {
  // What is built from a library is rebuilt with it, and a build script runs again when the library is one of its
  // build-dependencies. Finished or not, a library's unit directory is never the cap's, nor is a build script's.
  const root = tree([
    ...unit('dilla-client', hx(1), 'lib-dilla_client', 0, { finished: false }), // waiting for rustc, the rlib of its last build still there
    ...unit('dilla-client', hx(2), 'lib-dilla_client', 0, { finished: false, check: true }), // a build that failed: the rmeta and the .d
    ...unit('serde', hx(3), 'lib-serde', 0, { finished: false }), // a dependency's
    ...unit('dilla-macros', hx(4), 'lib-dilla_macros', 0, { finished: false, out: [`libdilla_macros-${hx(4)}.so`, `dilla_macros-${hx(4)}.d`] }), // a proc-macro
    ...scriptUnits('dilla-desktop', hx(5), hx(6), 0), // a build script, compiled and run: both emptied below
    ...unit('dilla-desktop', hx(7), 'test-integration-test-voice', 0, { finished: false }), // the control: a test's
  ]);
  for (const [h, n] of [[hx(5), 'build-script-build-script-build'], [hx(6), 'run-build-script-build-script-build']]) {
    writeFileSync(join(unitDir(root, 'dilla-desktop', h), 'fingerprint', n), '');
  }
  const kept = [['dilla-client', hx(1)], ['dilla-client', hx(2)], ['serde', hx(3)], ['dilla-macros', hx(4)], ['dilla-desktop', hx(5)], ['dilla-desktop', hx(6)]];
  for (const [pkg, h] of [...kept, ['dilla-desktop', hx(7)]]) untouched(unitDir(root, pkg, h), 72);
  const whole = () => kept.map(([pkg, h]) => allFiles(unitDir(root, pkg, h)));
  const before = whole();
  assert.equal(sweepTarget({ root, busy: idle }).units, 0);
  const r = capTarget({ root, capBytes: 1, busy: idle });
  assert.deepEqual(unitsOf(root, 'dilla-desktop'), [hx(5), hx(6)], 'the unfinished test went');
  assert.deepEqual(whole(), before);
  assert.deepEqual([r.cappedUnits, r.overCap, r.unfinishedLeft], [1, true, 0]);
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
  assert.equal(r.after, measured(root), 'the size the cap kept track of is the size a fresh walk finds');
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
  // A cargo that is already building is seen before target/ is read: the skip costs no walk.
  let listed = 0;
  const counting = { lstatSync, readFileSync, existsSync, rmSync, readdirSync: (d) => { listed++; return readdirSync(d); } };
  assert.equal(capTarget({ root, capBytes: 1, busy, fs: counting }).skipped, 'busy');
  assert.equal(listed, 0);
  // The control: the same tree, once cargo is done.
  assert.equal(sweepTarget({ root, busy: idle }).units, 1);
  assert.deepEqual(unitsOf(root, 'dilla-core'), [H2]);
});

test('the_sweep_stops_when_cargo_starts_between_batches', () => {
  // The walks take tens of seconds on a big target/, so busy() is asked again immediately before every batch of
  // removals: incremental/ whole, the superseded files of deps/ together, then each superseded unit directory, oldest
  // first.
  const make = () => tree([
    ['debug/incremental/a/x.bin', 10, 64], ['debug/incremental/b/y.bin', 10, 64],
    // A test built four times, not in the order of the hashes: three superseded unit directories, and the third stays.
    ...[200, 400, 100, 300].flatMap((age, i) => unit('dilla-desktop', hx(i + 1), 'test-integration-test-voice', age, { kib: 64 })),
    // A superseded executable of the layout before 1.100 and its .d, younger than those.
    [`debug/deps/store-${H1}`, 60, 64], [`debug/deps/store-${H1}.d`, 50], [`debug/deps/store-${H2}`, 20, 64], [`debug/deps/store-${H2}.d`, 20],
  ]);
  const deps = [`store-${H1}`, `store-${H1}.d`, `store-${H2}`, `store-${H2}.d`];
  const oldestUnits = [2, 4, 1];
  // After `n` answers of "no cargo": the files removed (two of incremental/, then two of deps/) and the unit directories.
  // The executable of deps/ and its .d go in one batch: the sweep reads an executable's owner from its .d, so one
  // parted from it by a stop would never be swept again.
  const expected = [null, [0, 0], [2, 0], [4, 0], [4, 1], [4, 2], [4, 3]];
  for (let n = 1; n <= 6; n++) {
    const [files, units] = expected[n];
    const root = make();
    const full = measured(root);
    const busy = startsAfter(n);
    const r = sweepTarget({ root, busy });
    const what = `cargo starts after ${n} answers`;
    assert.equal(r.skipped, undefined, what);
    assert.deepEqual([r.removed, r.units], [files, units], what);
    assert.equal(r.stopped, n < 6, what);
    assert.equal(busy.asked(), Math.min(n + 1, 6), `${what}: asked once at the start and once before each batch`);
    assert.equal(names(root, 'debug').includes('incremental'), files === 0, what);
    assert.deepEqual(unitsOf(root, 'dilla-desktop'), [1, 2, 3, 4].filter((u) => !oldestUnits.slice(0, units).includes(u)).map(hx), what);
    assert.deepEqual(names(root, 'debug/deps'), deps.slice(Math.max(0, files - 2)), what);
    assert.equal(r.before, full, what);
    assert.equal(r.after, measured(root), `${what}: what went before the stop is counted`);
    // The next sweep, with no cargo running, takes what this one left.
    const rest = sweepTarget({ root, busy: idle });
    assert.deepEqual([r.removed + rest.removed, r.units + rest.units], [4, 3], what);
    assert.equal(rest.stopped, false, what);
  }
  assert.match(
    runTargetCap(make(), { DILLA_TARGET_CAP_GB: '100' }, startsAfter(4)),
    /: 0G -> 0G \(swept 4 files and 1 unit directories, capped 0 files and 0 unit directories\); stopped: cargo started$/,
  );
});

test('the_cap_stops_when_cargo_starts_between_batches', () => {
  // The cap removes for longer than the sweep, and oldest first is exactly what a cargo that just started counts on:
  // a unit it finds fresh is one that was not rebuilt lately.
  const make = () => tree([
    ...unit('serde', H1, 'lib-serde', 900, { kib: 64 }), // never taken: what is left over the cap at the end
    // One superseded unit for the sweep, then the cap's own, oldest first: store, sync, libold, the bin, demo.
    ...unit('dilla-core', hx(1), 'test-integration-test-sync', 800, { kib: 64 }), ...unit('dilla-core', hx(2), 'test-integration-test-sync', 400, { kib: 64 }),
    ...unit('dilla-core', hx(3), 'test-integration-test-store', 500, { kib: 64 }),
    [`debug/deps/libold-${H4}.rlib`, 300, 64],
    ...unit('dilla-media', hx(4), 'bin-dilla-media', 200, { kib: 64 }),
    ['debug/examples/demo', 100, 64],
  ]);
  const order = (root) => [
    unitDir(root, 'dilla-core', hx(1)), unitDir(root, 'dilla-core', hx(3)), unitDir(root, 'dilla-core', hx(2)),
    join(root, 'target/debug/deps', `libold-${H4}.rlib`), unitDir(root, 'dilla-media', hx(4)), join(root, 'target/debug/examples/demo'),
  ];
  // After `n` answers of "no cargo": the unit directories swept, the unit directories capped, the files capped.
  const expected = [null, [0, 0, 0], [1, 0, 0], [1, 1, 0], [1, 2, 0], [1, 2, 1], [1, 3, 1], [1, 3, 2]];
  for (let n = 1; n <= 7; n++) {
    const [sweptUnits, cappedUnits, capped] = expected[n];
    const root = make();
    const full = measured(root);
    const busy = startsAfter(n);
    const r = capTarget({ root, capBytes: 1, busy });
    const what = `cargo starts after ${n} answers`;
    assert.equal(r.skipped, undefined, what);
    assert.deepEqual([r.sweptUnits, r.cappedUnits, r.capped, r.swept], [sweptUnits, cappedUnits, capped, 0], what);
    assert.equal(r.stopped, n < 7, what);
    assert.equal(busy.asked(), Math.min(n + 1, 7), `${what}: asked once at the start and once before each batch`);
    assert.deepEqual([r.units, r.removed], [sweptUnits + cappedUnits, capped], what);
    const gone = sweptUnits + cappedUnits + capped;
    assert.deepEqual(order(root).map((p) => existsSync(p)), order(root).map((_, i) => i >= gone), `${what}: the oldest ${gone} went, the rest stay`);
    assert.deepEqual(unitsOf(root, 'serde'), [H1], what);
    assert.equal(r.before, full, what);
    assert.equal(r.after, measured(root), `${what}: what went before the stop is counted`);
    // A cap that stopped has not run out of things to take, so it does not say so.
    assert.equal(r.overCap, n === 7, what);
  }
  const line = runTargetCap(make(), { DILLA_TARGET_CAP_GB: '0.000001' }, startsAfter(4));
  assert.match(line, /: 0G -> 0G \(swept 0 files and 1 unit directories, capped 0 files and 2 unit directories\); stopped: cargo started$/);
  // Under the cap after the sweep there is nothing to remove, so nothing more to ask.
  const busy = startsAfter(2);
  const under = capTarget({ root: make(), capBytes: 100 * GIB, busy });
  assert.deepEqual([under.sweptUnits, under.cappedUnits, under.stopped, busy.asked()], [1, 0, false, 2]);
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
    // The cap takes any file of deps/ and examples/, and the sweep removes incremental/ whole.
    'deps/, examples/ and incremental/ are links': (root, there) => {
      plant(root, [...unit('dilla-core', H3, id, 100), ...unit('dilla-core', H4, id, 50)]);
      const to = { deps: join(there, 'dilla-core', H1, 'out'), examples: join(there, 'dilla-core', H2, 'out'), incremental: join(there, 'dilla-core', H2, 'fingerprint') };
      return Object.entries(to).map(([d, dir]) => link(dir, join(root, 'target/debug', d)));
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
    // Nothing but the links is left: allFiles lists a link as a file.
    assert.equal(allFiles(join(root, 'target/debug')).length, links.length, what);
  }
});

test('nothing_outside_target_is_removed_even_when_a_listing_lies', () => {
  // A file system whose listing of build/ names `../../../outside` as a package: the "units" that leads to stand in
  // <root>/outside, beside target/ and not under it. They read as whole units, so only the check at the removal itself
  // can keep them. (Not `../../..`: that is the repo root, which holds target/, and the walk of target/ would go round.)
  const id = 'test-integration-test-sync';
  const out = '../../../outside';
  const lying = (root) => {
    const build = join(root, 'target/debug/build');
    return { lstatSync, readFileSync, existsSync, rmSync, readdirSync: (d) => (d === build ? [out, 'dilla-core'] : readdirSync(d)) };
  };
  // Two of one stem outside: the sweep would take the older.
  const one = tree([...unit('dilla-core', H1, id, 300), ...unit(out, H2, id, 200), ...unit(out, H3, id, 100)]);
  assert.ok(existsSync(join(one, 'outside', H2, 'out', `sync-${H2}`)), 'the fixture stands beside target/');
  assert.throws(() => sweepTarget({ root: one, busy: idle, fs: lying(one) }), { code: 'EOUTSIDE' });
  assert.throws(() => capTarget({ root: one, capBytes: 1, busy: idle, fs: lying(one) }), { code: 'EOUTSIDE' });
  // One outside: nothing for the sweep, and the cap's fallback would take it.
  const two = tree([...unit('dilla-core', H1, id, 300), ...unit(out, H2, id, 200)]);
  assert.equal(sweepTarget({ root: two, busy: idle, fs: lying(two) }).units, 0);
  assert.throws(() => capTarget({ root: two, capBytes: 1, busy: idle, fs: lying(two) }), { code: 'EOUTSIDE' });
  for (const [root, hashes] of [[one, [H2, H3]], [two, [H2]]]) {
    for (const h of hashes) assert.equal(allFiles(join(root, 'outside', h)).length, 7, `${h} is whole`);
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

// ---------------------------------------------------------------- the busy check where there is no /proc
//
// On Linux the check reads /proc, which says whose a cargo is (its cwd, its arguments). macOS has no /proc. An answer
// of "no cargo" there would let the sweep and the cap delete units under a running build, so the check asks the
// process table instead, and a read that fails counts as busy.

/** A /proc as the busy check reads it: a directory a process, holding comm, cmdline and the cwd link. */
function fakeProc(dir, processes) {
  for (const [pid, { comm, cwd, args = [comm] }] of Object.entries(processes)) {
    mkdirSync(join(dir, String(pid)), { recursive: true });
    writeFileSync(join(dir, String(pid), 'comm'), `${comm}\n`);
    writeFileSync(join(dir, String(pid), 'cmdline'), `${args.join('\0')}\0`);
    symlinkSync(cwd, join(dir, String(pid), 'cwd'));
  }
  return dir;
}
/** A process table that lists `names` and counts how often it was read. */
function table(names) {
  const read = () => { read.asked++; return names; };
  read.asked = 0;
  return read;
}

test('without_proc_the_busy_check_asks_the_process_table', () => {
  const root = realpathSync(tmp());
  const elsewhere = realpathSync(tmp());
  // With a /proc the check reads whose cargo it is there, and the process table is not asked.
  const proc = fakeProc(join(tmp(), 'proc'), { [process.pid]: { comm: 'node', cwd: root }, 4242: { comm: 'cargo', cwd: elsewhere, args: ['cargo', 'test'] } });
  let ps = table(['cargo', 'rustc']);
  assert.equal(cargoBusy(root, { procDir: proc, processNames: ps }), false, 'the only cargo builds elsewhere');
  fakeProc(proc, { 4243: { comm: 'rustc', cwd: join(root, 'clients') } });
  assert.equal(cargoBusy(root, { procDir: proc, processNames: ps }), true);
  assert.equal(ps.asked, 0);
  // Without one (macOS), or with one that does not list this very process (a /proc nobody mounted), the process table
  // is asked. It has names and no cwd, so a cargo or a rustc anywhere on the machine counts. macOS prints the path of
  // each executable, Linux its name.
  const others = [
    '/sbin/launchd', '-zsh', '/Applications/Some App.app/Contents/MacOS/Some App', '/Users/b/.cargo/bin/cargo-nextest',
    '/Users/b/.cargo/bin/rust-analyzer', '/opt/cargo/bin/node', 'rustcx', 'mycargo',
  ];
  const toolchain = '/Users/b/.rustup/toolchains/1.100.1-aarch64-apple-darwin/bin';
  const empty = join(tmp(), 'proc');
  mkdirSync(empty);
  for (const procDir of [join(root, 'no-proc'), empty]) {
    for (const name of ['cargo', 'rustc', `${toolchain}/cargo`, `${toolchain}/rustc`]) {
      ps = table([...others, name]);
      assert.equal(cargoBusy(root, { procDir, processNames: ps }), true, name);
      assert.equal(ps.asked, 1, name);
    }
    ps = table(others);
    assert.equal(cargoBusy(root, { procDir, processNames: ps }), false, 'no cargo and no rustc among them');
    assert.equal(ps.asked, 1);
  }
  // The cap, with that check: a cargo on the machine skips it.
  const t = tree([...unit('dilla-core', H1, 'test-integration-test-sync', 200), ...unit('dilla-core', H2, 'test-integration-test-sync', 100)]);
  const busy = () => cargoBusy(t, { procDir: join(t, 'no-proc'), processNames: table([`${toolchain}/rustc`]) });
  assert.equal(capTarget({ root: t, capBytes: 1, busy }).skipped, 'busy');
  assert.deepEqual(unitsOf(t, 'dilla-core'), [H1, H2]);
});

test('a_failed_process_read_counts_as_busy', () => {
  // Not knowing is not "no cargo". Busy costs a skipped sweep; the other answer costs units deleted under a build.
  const root = tree([...unit('dilla-core', H1, 'test-integration-test-sync', 200), ...unit('dilla-core', H2, 'test-integration-test-sync', 100)]);
  const noProc = join(root, 'no-proc');
  assert.equal(cargoBusy(root, { procDir: noProc, processNames: () => { throw new Error('ps: command not found'); } }), 'unknown');
  // The platform read itself is `ps -A -o comm=`. It fails when ps cannot be run, when ps fails, when it was killed,
  // and when it lists nothing at all (it would at least list itself).
  const ps = (result) => (cmd, args) => {
    assert.deepEqual([cmd, args], ['ps', ['-A', '-o', 'comm=']]);
    return result;
  };
  const failures = [
    { error: new Error('spawn ps ENOENT'), status: null, stdout: '' },
    { status: 1, stdout: 'cargo\n', stderr: 'ps: illegal option' },
    { status: null, signal: 'SIGTERM', stdout: '' },
    { status: 0, stdout: '\n' },
  ];
  for (const failed of failures) {
    assert.throws(() => psNames(ps(failed)));
    assert.equal(cargoBusy(root, { procDir: noProc, processNames: () => psNames(ps(failed)) }), 'unknown');
  }
  // When it works: one name a line.
  const listed = { status: 0, stdout: '/sbin/launchd\n/Applications/Some App.app/Contents/MacOS/Some App\n-zsh\n' };
  assert.deepEqual(psNames(ps(listed)), ['/sbin/launchd', '/Applications/Some App.app/Contents/MacOS/Some App', '-zsh']);
  assert.equal(cargoBusy(root, { procDir: noProc, processNames: () => psNames(ps(listed)) }), false);
  // The sweep and the cap do nothing then.
  const busy = () => cargoBusy(root, { procDir: noProc, processNames: () => psNames(ps(failures[0])) });
  assert.equal(sweepTarget({ root, busy }).skipped, 'busy');
  assert.equal(capTarget({ root, capBytes: 1, busy }).skipped, 'busy');
  assert.deepEqual(unitsOf(root, 'dilla-core'), [H1, H2]);
});

test('the_skip_line_says_when_it_cannot_tell_whether_cargo_is_running', () => {
  const root = tree([...unit('dilla-core', H1, 'test-integration-test-sync', 200), ...unit('dilla-core', H2, 'test-integration-test-sync', 100)]);
  const line = (processNames) => runTargetCap(
    root, { DILLA_TARGET_CAP_GB: '0.000001' }, () => cargoBusy(root, { procDir: join(root, 'no-proc'), processNames }),
  );
  const unknown = line(() => { throw new Error('ps: command not found'); });
  assert.equal(unknown, 'target sweep+cap: skipped, cargo is running or it is not: cannot tell, the process table could not be read');
  // The text by which ci-local.mjs keeps a skipped sweep owed (Runner.afterJob).
  assert.ok(unknown.includes('skipped, cargo is running'));
  assert.equal(line(table(['cargo'])), 'target sweep+cap: skipped, cargo is running');
  assert.deepEqual(unitsOf(root, 'dilla-core'), [H1, H2]);
});
