import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  discover, expectedSeconds, moduleRoots, invocations, isTestName, listProblems, loadTimings, parseListJSON, partition, partitionProblems,
  goCode, goFunctions, plan, POSTGRES_ENV, ROOT, runAll, scanTests, SETS, testsReading,
} from './go-shard.mjs';

const SCRIPT = fileURLToPath(new URL('./go-shard.mjs', import.meta.url));

test('invocations bound package parallelism with -p unless the caller set it', () => {
  const shard = { whole: [{ pkg: './a', seconds: 3 }, { pkg: './b', seconds: 2 }], split: [{ pkg: './c', tests: ['TestX'], seconds: 4 }] };
  for (const c of invocations(shard, ['-race'], 2)) assert.ok(c.args.includes('-p=2'), c.args.join(' '));
  for (const c of invocations(shard, ['-race'])) assert.ok(!c.args.some((a) => a.startsWith('-p')), c.args.join(' '));
  for (const c of invocations(shard, ['-race', '-p=1'], 2)) assert.deepEqual(c.args.filter((a) => a.startsWith('-p')), ['-p=1']);
});
const TIMINGS = { defaults: { packageSeconds: 2, testSeconds: 1 }, splitAboveSeconds: 100, packages: {}, tests: {} };

/** n packages of a few tests each, plus one slow package of `big` tests. */
function fakeSet(big = 40) {
  const packages = [];
  for (let i = 0; i < 25; i++) packages.push({ pkg: `./p${i}`, importPath: `m/p${i}`, reads: null, tests: Array.from({ length: 3 }, (_, j) => `TestP${i}N${j}`) });
  packages.push({ pkg: './slow', importPath: 'm/slow', reads: null, tests: Array.from({ length: big }, (_, j) => `TestSlow${j}`) });
  return packages;
}

const timed = (extra = {}) => ({ ...TIMINGS, packages: { s: { './slow': 900, './p0': 60, './p1': 40, ...extra } } });

test('go test names: Test, Fuzz and Example functions, never TestMain, a lower-case suffix or a method', () => {
  for (const name of ['Test', 'TestX', 'Test_x', 'Test1', 'FuzzParse', 'Example', 'ExampleFoo_bar']) assert.ok(isTestName(name), name);
  for (const name of ['TestMain', 'Testing', 'Fuzzy', 'Examples', 'BenchmarkX', 'helper']) assert.ok(!isTestName(name), name);
  const source = [
    'package x',
    'func TestA(t *testing.T) {',
    '\tt.Run("sub", func(t *testing.T) {})',
    '}',
    'func (s *suite) TestMethod(t *testing.T) {}',
    'func TestMain(m *testing.M) {}',
    'func testHelper(t *testing.T) {}',
    'func BenchmarkB(b *testing.B) {}',
    'func FuzzC(f *testing.F) {}',
    'func ExampleD() {}',
    '// func TestCommented(t *testing.T) {}',
    'func TestE (t *testing.T) {}',
  ].join('\n');
  assert.deepEqual(scanTests(source), ['TestA', 'FuzzC', 'ExampleD', 'TestE']);
});

test('every test and package lands in exactly one shard, for any shard count', () => {
  const packages = fakeSet();
  for (const count of [1, 2, 3, 4, 6, 7]) {
    const shards = partition('s', packages, count, timed());
    assert.equal(shards.length, count);
    assert.deepEqual(partitionProblems(packages, shards), [], `count ${count}`);
    const seen = [];
    for (const s of shards) {
      for (const w of s.whole) seen.push(...packages.find((p) => p.pkg === w.pkg).tests.map((t) => `${w.pkg} ${t}`));
      for (const piece of s.split) seen.push(...piece.tests.map((t) => `${piece.pkg} ${t}`));
    }
    const all = packages.flatMap((p) => p.tests.map((t) => `${p.pkg} ${t}`));
    assert.equal(seen.length, all.length, 'no test runs twice');
    assert.deepEqual(new Set(seen), new Set(all), 'every test runs');
  }
});

test('only a package over the split threshold is split by test name; the rest run whole', () => {
  const shards = partition('s', fakeSet(), 3, timed());
  assert.ok(shards.every((s) => s.split.length === 1 && s.split[0].pkg === './slow'), 'the slow package has a piece in every shard');
  assert.ok(shards.every((s) => s.whole.every((w) => w.pkg !== './slow')));
  assert.deepEqual(partition('s', fakeSet(), 3, timed({ './slow': 90 })).flatMap((s) => s.split), [], 'under the threshold nothing is split');
});

test('the partition balances on the timing table and is deterministic', () => {
  const a = partition('s', fakeSet(), 3, timed());
  const b = partition('s', [...fakeSet()].reverse(), 3, timed());
  assert.deepEqual(a, b, 'input order does not change the shards');
  const loads = a.map((s) => s.seconds);
  assert.ok(Math.max(...loads) - Math.min(...loads) <= 60, `balanced: ${loads}`);
  // A test with its own timing weighs what the table says; the package's other tests share the rest.
  const heavy = partition('s', fakeSet(), 3, { ...timed(), tests: { s: { './slow TestSlow7': 600 } } });
  const holder = heavy.find((s) => s.split.some((piece) => piece.tests.includes('TestSlow7')));
  assert.ok(holder.split.find((piece) => piece.pkg === './slow').tests.length < 5, 'the heavy test\'s shard takes few other slow tests');
  assert.deepEqual(partitionProblems(fakeSet(), heavy), []);
});

test('a package or test without a timing gets the default', () => {
  const packages = [{ pkg: './a', importPath: 'm/a', reads: null, tests: ['TestA'] }, { pkg: './b', importPath: 'm/b', reads: null, tests: ['TestB'] }];
  const shards = partition('none', packages, 2, TIMINGS);
  assert.deepEqual(shards.map((s) => s.seconds), [2, 2]);
});

test('the union check names a missing, duplicated, doubly-run or foreign test', () => {
  const packages = fakeSet();
  const good = partition('s', packages, 3, timed());
  const clone = () => structuredClone(good);
  let shards = clone();
  shards[0].split[0].tests.pop();
  assert.ok(partitionProblems(packages, shards).some((p) => p.includes('is in no shard')));
  shards = clone();
  shards[1].split[0].tests.push(shards[0].split[0].tests[0]);
  assert.ok(partitionProblems(packages, shards).some((p) => p.includes('is in shards 1, 2')));
  shards = clone();
  shards[2].whole.push({ pkg: './slow', seconds: 1 });
  assert.ok(partitionProblems(packages, shards).some((p) => p.includes('whole in shard 3 and split')));
  shards = clone();
  shards[0].whole = shards[0].whole.filter((w) => w.pkg !== shards[0].whole[0].pkg);
  assert.ok(partitionProblems(packages, shards).some((p) => p.endsWith('is in no shard')));
  shards = clone();
  shards[0].split[0].tests.push('TestNotThere');
  shards[1].whole.push({ pkg: './elsewhere', seconds: 1 });
  const problems = partitionProblems(packages, shards);
  assert.ok(problems.some((p) => p.includes('TestNotThere')) && problems.some((p) => p.includes('./elsewhere')), problems.join('\n'));
});

test('a shard runs whole packages together and each split piece by an anchored name list', () => {
  const shard = {
    shard: 1, seconds: 0,
    whole: [{ pkg: './a', seconds: 5 }, { pkg: './b', seconds: 5 }],
    split: [{ pkg: './slow', tests: ['TestA', 'TestB'], seconds: 50 }, { pkg: './api', tests: ['TestOnBothEngines'], seconds: 3 }],
  };
  assert.deepEqual(invocations(shard, ['-race', '-timeout', '20m']), [
    { seconds: 50, args: ['test', '-race', '-timeout', '20m', '-run', '^(TestA|TestB)$', './slow'] },
    { seconds: 10, args: ['test', '-race', '-timeout', '20m', './a', './b'] },
    { seconds: 3, args: ['test', '-race', '-timeout', '20m', '-run', '^(TestOnBothEngines)$', './api'] },
  ]);
  assert.deepEqual(invocations({ whole: [], split: shard.split }, []).map((c) => c.args.at(-1)), ['./slow', './api'], 'a shard with no whole package runs no bare go test');
  // The pattern has no `/`, so go test runs every subtest of a selected test with its parent.
  const re = new RegExp('^(TestA|TestB)$');
  assert.ok(re.test('TestA') && !re.test('TestAB') && !re.test('XTestA'));
});

test('go test -list output is checked against the assignment in both directions', () => {
  const lines = [
    { Action: 'start', Package: 'm/slow' },
    { Action: 'output', Package: 'm/slow', Output: 'TestA\n' },
    { Action: 'output', Package: 'm/slow', Output: 'TestNew\n' },
    { Action: 'output', Package: 'm/slow', Output: 'BenchmarkX\n' },
    { Action: 'output', Package: 'm/slow', Output: 'ok  \tm/slow\t0.01s\n' },
    { Action: 'output', Package: 'm/api', Output: 'TestAFKOne\n' },
    { Action: 'output', Package: 'm/api', Output: 'TestOther\n' },
  ].map((e) => JSON.stringify(e)).join('\n');
  const listed = parseListJSON(`${lines}\nnot json\n`);
  assert.deepEqual(listed, { 'm/slow': ['TestA', 'TestNew'], 'm/api': ['TestAFKOne', 'TestOther'] });
  const packages = [
    { pkg: './slow', importPath: 'm/slow', reads: null, tests: ['TestA', 'TestGone', 'ExampleNoOutput'] },
    // Only some of this package's tests are the set's (the ones that read a variable): the binary lists the others too.
    { pkg: './api', importPath: 'm/api', reads: 'DILLA_TEST_PG', tests: ['TestAFKOne', 'TestRenamedSinceTheScan'] },
  ];
  assert.deepEqual(listProblems(packages, listed), [
    'TestNew (./slow) is listed by go test but assigned to no shard',
    'TestGone (./slow) is assigned but go test does not list it',
    'TestRenamedSinceTheScan (./api) is assigned but go test does not list it',
  ]);
});

test('discovery keeps test packages, applies the exclusions, takes only the tests that read the variable, and refuses an overlap', () => {
  const rows = {
    './...': [
      { importPath: 'm', dir: ROOT, files: [] },
      { importPath: 'm/internal/ds', dir: `${ROOT}/internal/ds`, files: ['a_test.go'] },
      { importPath: 'm/internal/x', dir: `${ROOT}/internal/x`, files: ['a_test.go'] },
      { importPath: 'm/internal/x/sub', dir: `${ROOT}/internal/x/sub`, files: [] },
    ],
    './internal/api/...': [{ importPath: 'm/internal/api', dir: `${ROOT}/internal/api`, files: ['a_test.go', 'b_test.go'] }],
    './internal/store/...': [{ importPath: 'm/internal/store', dir: `${ROOT}/internal/store`, files: ['a_test.go'] }],
    './internal/ops/...': [{ importPath: 'm/internal/ops', dir: `${ROOT}/internal/ops`, files: ['a_test.go'] }],
    './internal/ds/...': [{ importPath: 'm/internal/ds', dir: `${ROOT}/internal/ds`, files: ['a_test.go', 'b_test.go'] }],
    './internal/dillad/...': [{ importPath: 'm/internal/dillad', dir: `${ROOT}/internal/dillad`, files: ['a_test.go', 'b_test.go'] }, { importPath: 'm/internal/dillad/dilladtest', dir: `${ROOT}/internal/dillad/dilladtest`, files: ['a_test.go'] }],
    './internal/auth/...': [{ importPath: 'm/internal/auth', dir: `${ROOT}/internal/auth`, files: ['a_test.go', 'b_test.go'] }],
    './cmd/dillad/...': [{ importPath: 'm/cmd/dillad', dir: `${ROOT}/cmd/dillad`, files: ['a_test.go', 'b_test.go'] }],
  };
  const ENGINES = 'func engines(t *testing.T) []string {\n\tif os.Getenv("DILLA_TEST_PG") == "" {\n\t\treturn []string{"sqlite"}\n\t}\n\treturn []string{"sqlite", "postgres"}\n}\n';
  const read = (file) => (file.endsWith('b_test.go')
    ? `${ENGINES}func TestOnBothEngines(t *testing.T) {\n\tfor range engines(t) {\n\t}\n}\nfunc TestPostgresOnly(t *testing.T) {\n\tif os.Getenv("DILLA_TEST_PG") == "" {\n\t\tt.Skip()\n\t}\n}\n`
    : 'func TestA(t *testing.T) {}\nfunc TestUnrelated(t *testing.T) {}\n');
  const list = (pattern) => rows[pattern === './internal/...' ? './...' : pattern];
  const readdir = fakeReaddir({ internal: { 'x.go': 1 } });
  assert.deepEqual(discover('go', { list, read, readdir, root: '/r' }).map((p) => p.pkg), ['./internal/x']);
  const pg = discover('go-postgres', { list, read, readdir, root: '/r' });
  assert.deepEqual(pg.map((p) => [p.pkg, p.reads, p.tests]), [
    // cmd/dillad and internal/auth the same way as internal/api below.
    ['./cmd/dillad', POSTGRES_ENV, ['TestOnBothEngines', 'TestPostgresOnly']],
    // a_test.go's two tests are the package's too, and go-api's alone: they read no DILLA_TEST_PG.
    ['./internal/api', POSTGRES_ENV, ['TestOnBothEngines', 'TestPostgresOnly']],
    ['./internal/auth', POSTGRES_ENV, ['TestOnBothEngines', 'TestPostgresOnly']],
    // internal/dillad and internal/ds the same way: their other tests are the go and go-ds jobs' alone, and a
    // package under the pattern with no such test (dilladtest here) is left out.
    ['./internal/dillad', POSTGRES_ENV, ['TestOnBothEngines', 'TestPostgresOnly']],
    ['./internal/ds', POSTGRES_ENV, ['TestOnBothEngines', 'TestPostgresOnly']],
    ['./internal/ops', null, ['TestA', 'TestUnrelated']],
    ['./internal/store', null, ['TestA', 'TestUnrelated']],
  ]);
  // Such a package runs by test name in every shard count, never whole, however short it is.
  for (const count of [1, 2, 3]) {
    const shards = partition('go-postgres', pg, count, TIMINGS);
    assert.deepEqual(partitionProblems(pg, shards), []);
    assert.ok(shards.every((s) => s.whole.every((w) => w.pkg !== './internal/api')), `whole in a shard of ${count}`);
    assert.deepEqual(shards.flatMap((s) => s.split.filter((piece) => piece.pkg === './internal/api').flatMap((piece) => piece.tests)).sort(), ['TestOnBothEngines', 'TestPostgresOnly']);
  }
  // A package of the pattern with no such test is left out, and a set that finds none at all fails: it never
  // quietly runs nothing.
  const noLegs = (file) => (file.endsWith('b_test.go') ? 'func TestB(t *testing.T) {}\n' : read(file));
  const two = { ...rows, './internal/api/...': [...rows['./internal/api/...'], { importPath: 'm/internal/api/sub', dir: `${ROOT}/internal/api/sub`, files: ['a_test.go'] }] };
  assert.deepEqual(discover('go-postgres', { list: (pattern) => two[pattern], read, readdir, root: '/r' }).map((p) => p.pkg), ['./cmd/dillad', './internal/api', './internal/auth', './internal/dillad', './internal/ds', './internal/ops', './internal/store']);
  assert.throws(() => discover('go-postgres', { list, read: noLegs, readdir, root: '/r' }), /go-postgres: no test of \.\/internal\/api\/\.\.\. reads DILLA_TEST_PG/);
  // Each such entry by itself: internal/ds or internal/dillad with no test left that reads the variable fails too.
  for (const pkg of ['ds', 'dillad']) {
    const gone = (file) => (file.includes(`/internal/${pkg}/`) ? noLegs(file) : read(file));
    assert.throws(() => discover('go-postgres', { list, read: gone, readdir, root: '/r' }), new RegExp(`go-postgres: no test of \\./internal/${pkg}/\\.\\.\\. reads DILLA_TEST_PG`));
  }
  assert.throws(() => discover('go-postgres', { list: () => rows['./internal/store/...'], read }), /matched by two package entries/);
  assert.throws(() => discover('nope', { list, read }), /unknown set/);
});

/** `go list` rows read from the tree, so the real sets can be planned where there is no Go toolchain: one row for each directory under the pattern that holds a test file. */
function listFromTree(pattern) {
  const rows = [];
  const walk = (dir) => {
    const entries = readdirSync(dir, { withFileTypes: true });
    const files = entries.filter((e) => e.isFile() && e.name.endsWith('_test.go')).map((e) => e.name).sort();
    if (files.length > 0) rows.push({ importPath: `github.com/dilla-chat/dilla/${relative(ROOT, dir).split('\\').join('/')}`, dir, files });
    for (const e of entries) if (e.isDirectory() && e.name !== 'testdata' && !e.name.startsWith('.') && !e.name.startsWith('_')) walk(join(dir, e.name));
  };
  walk(join(ROOT, pattern.replace(/^\.\//, '').replace(/\/\.\.\.$/, '')));
  return rows;
}

/**
 * The tests of some Go test files that read `env`, themselves or through functions of those files: this test's own
 * reading of the source, line by line, apart from go-shard's scan (testsReading). A function runs from its `func` line
 * to the first line that is only `}`, or is that one line when it ends in `}`. On each line a comment and the text of a string are dropped, but for the
 * variable's own name. A function reaches the variable when it names it as a string, or names a function that reaches
 * it (a method after a dot).
 */
function legsByHand(sources, env) {
  const funcs = [];
  const codeOf = (raw) => (/^\s*\/\//.test(raw) ? '' : raw.replace(/\/\*.*?\*\/|`[^`]*`|"(?:\\.|[^"\\])*"/g, (found) => (found === `"${env}"` ? found : found.startsWith('/*') ? '' : '""')).replace(/\s\/\/.*$/, ''));
  for (const source of sources) {
    let current = null;
    for (const raw of source.split('\n')) {
      const line = codeOf(raw);
      const start = /^func (\([^)]*\) )?(\w+)[([]/.exec(line);
      if (start) { current = { name: start[2], method: start[1] !== undefined, body: `${line.slice(start[0].length)}\n` }; funcs.push(current); } else if (current) current.body += `${line}\n`;
      if (line === '}' || (start && /\}\s*$/.test(line))) current = null;
    }
  }
  const reaching = new Set(funcs.filter((f) => f.body.includes(`"${env}"`)));
  for (let grew = true; grew;) {
    grew = false;
    for (const f of funcs) {
      if (reaching.has(f)) continue;
      if ([...reaching].some((g) => new RegExp(g.method ? `\\.${g.name}\\b` : `(?<![\\w.])${g.name}\\b`).test(f.body))) { reaching.add(f); grew = true; }
    }
  }
  return [...new Set([...reaching].filter((f) => !f.method && isTestName(f.name)).map((f) => f.name))].sort();
}

/** What go-postgres runs of `pkg` (./internal/x): { name: [shards] } over the package's tests, each -run applied to each name as go test applies it. */
function postgresRunOf(pkg, all) {
  const { shards } = plan('go-postgres', { list: listFromTree, timings: loadTimings() });
  const ran = new Map();
  let calls = 0;
  for (const shard of shards) {
    for (const { args } of invocations(shard, ['-race'])) {
      if (!args.includes(pkg)) continue;
      calls++;
      const at = args.indexOf('-run');
      assert.ok(at >= 0, `shard ${shard.shard} runs ${pkg} whole: the tests with no Postgres leg are another job's`);
      assert.deepEqual(args.slice(at + 2), [pkg], 'the names are of this package alone');
      const run = new RegExp(args[at + 1]);
      for (const name of all) if (run.test(name)) ran.set(name, [...(ran.get(name) ?? []), shard.shard]);
    }
  }
  assert.ok(calls > 0, `go-postgres runs ${pkg}`);
  return ran;
}

/** The test files of one package directory, read. */
function testSources(dir) {
  return readdirSync(dir).filter((f) => f.endsWith('_test.go')).sort().map((f) => readFileSync(join(dir, f), 'utf8'));
}

/** go-postgres runs exactly the tests of `pkg` that have a Postgres leg, each in one shard. Returns their names. */
function runsEveryPostgresLegOf(pkg) {
  const sources = testSources(join(ROOT, pkg));
  const all = [...new Set(sources.flatMap(scanTests))];
  // The tests with a Postgres leg, listed from the source by this test's own reading.
  const legs = legsByHand(sources, 'DILLA_TEST_PG');
  assert.ok(legs.length > 0 && legs.length < all.length, `${pkg}: ${legs.length} of ${all.length} tests have a Postgres leg`);
  const ran = postgresRunOf(pkg, all);
  const missed = legs.filter((name) => !ran.has(name));
  assert.deepEqual(missed, [], `${pkg}: ${missed.length} of ${legs.length} tests with a Postgres leg are not run by go-postgres, so that leg runs nowhere`);
  const extra = [...ran.keys()].filter((name) => !legs.includes(name)).sort();
  assert.deepEqual(extra, [], `${pkg}: go-postgres runs ${extra.length} tests that have no Postgres leg (another job runs them already)`);
  for (const [name, where] of ran) assert.equal(where.length, 1, `${name} runs in shards ${where.join(', ')}`);
  return legs;
}

// Honest labels plan, Task 10. go-api runs internal/api with no DILLA_TEST_PG, so a test's Postgres leg runs only where
// go-postgres names the test. It named them with one -run pattern of name fragments (AFK, Marker, BotResync, ...): a list
// someone had to extend for each new test, and nobody did for about a hundred of them, whose Postgres legs ran nowhere.
// A test has a Postgres leg when it reads DILLA_TEST_PG, itself or through the package's test helpers (policyEngines and
// the like), and that is how go-postgres finds them now: from the source, so a new test needs no list.
test('every_api_test_with_a_postgres_leg_matches_the_postgres_run', () => {
  runsEveryPostgresLegOf('./internal/api');
});

// Task 10's follow-up. The scan that found internal/api's legs also found nine tests in internal/ds and internal/dillad
// that read DILLA_TEST_PG. go-postgres covered internal/store, internal/ops and internal/api only, and the jobs that
// run those two packages (go-ds and go) set no DILLA_TEST_PG: the nine ran on SQLite alone, and their Postgres legs
// ran in no job. go-postgres takes them the way it takes internal/api's.
test('every_ds_and_dillad_test_with_a_postgres_leg_runs_in_the_postgres_job', () => {
  const ds = runsEveryPostgresLegOf('./internal/ds');
  const dillad = runsEveryPostgresLegOf('./internal/dillad');
  // The nine of 2026-12-25 are among them, by name. (More may join: a new test needs no list.)
  for (const name of ['TestABotSendRacingAChannelDeleteLeavesNoFingerprint', 'TestManagedBotKeyPackageReceiptSurvivesConsumptionAndGenerationChange', 'TestManagedBotSendAcceptReplayOnPostgres', 'TestManagedBotSendReceiptQueryOnPostgres', 'TestPostgresDeviceQuarantineSerializesWithManagedPublication']) assert.ok(ds.includes(name), name);
  for (const name of ['TestAPrunedPostStillHoldsSlowMode', 'TestConcurrentPostsInSlowModeAdmitOne', 'TestOnlyAPostSetsTheSlowModeMark', 'TestTheCompositionRootWiresThePostPolicy']) assert.ok(dillad.includes(name), name);
});

// And no package is left the way those two were: every test file in the module that reads the variable belongs to a
// package go-postgres takes, whole or by its Postgres legs. This test's own walk and reading, apart from the checker's.
test('no_test_outside_the_postgres_set_reads_the_postgres_variable', () => {
  const taken = SETS['go-postgres'].packages.map((entry) => entry.pattern.replace(/^\.\//, '').replace(/\/\.\.\.$/, ''));
  const reading = [];
  const walk = (rel) => {
    const entries = readdirSync(join(ROOT, rel), { withFileTypes: true });
    if (entries.some((e) => e.isFile() && e.name.endsWith('_test.go')) && legsByHand(testSources(join(ROOT, rel)), 'DILLA_TEST_PG').length > 0) reading.push(rel);
    for (const e of entries) if (e.isDirectory() && !e.name.startsWith('.') && !['node_modules', 'target', 'dist', 'testdata', 'vendor'].includes(e.name)) walk(`${rel}/${e.name}`);
  };
  for (const top of ['cmd', 'internal']) walk(top);
  assert.ok(reading.includes('internal/api') && reading.includes('internal/ds') && reading.includes('internal/dillad') && reading.includes('internal/store'), reading.join(', '));
  const outside = reading.filter((rel) => !taken.some((dir) => rel === dir || rel.startsWith(`${dir}/`)));
  assert.deepEqual(outside, [], `tests in ${outside.join(', ')} read DILLA_TEST_PG, but go-postgres takes none of those packages: their Postgres legs run in no job`);
});

test('a test whose name is not ASCII is a test, and its Postgres leg is found', () => {
  const source = 'func engines(t *testing.T) []string {\n\t_ = os.Getenv("DILLA_TEST_PG")\n\treturn nil\n}\n\nfunc TestÅngström(t *testing.T) {\n\tengines(t)\n}\n\nfunc Testånger(t *testing.T) {\n\tengines(t)\n}\n\nfunc TestÖvrigt(t *testing.T) {\n\tåengines(t)\n}\n';
  assert.deepEqual(scanTests(source), ['TestÅngström', 'TestÖvrigt'], 'a lower-case letter after Test is no test, as in go test');
  assert.deepEqual(testsReading([source], POSTGRES_ENV), ['TestÅngström']);
  assert.deepEqual(parseListJSON('{"Action":"output","Package":"m/x","Output":"TestÅngström\\n"}\n'), { 'm/x': ['TestÅngström'] });
});

test('a_test_reads_a_variable_itself_or_through_any_chain_of_helpers', () => {
  const ENV = 'DILLA_TEST_PG';
  const helpers = [
    'package api_test',
    '',
    '// engines is SQLite, and Postgres when DILLA_TEST_PG names a server.',
    'func engines(t *testing.T) []string {',
    '\tif dsn := os.Getenv("DILLA_TEST_PG"); dsn != "" {',
    '\t\treturn []string{"sqlite", "postgres"}',
    '\t}',
    '\treturn []string{"sqlite"}',
    '}',
    '',
    '// onEach calls engines.',
    'func onEach(t *testing.T, run func(string)) {',
    '\tfor _, engine := range engines(t) {',
    '\t\trun(engine)',
    '\t}',
    '}',
    '',
    'func oneLine(t *testing.T) []string { return engines(t) }',
    '',
    'type fixture struct{}',
    '',
    '// repo is a method that reads the variable.',
    'func (f *fixture) repo() string {',
    '\treturn os.Getenv("DILLA_TEST_PG")',
    '}',
    '',
    'func unrelated(t *testing.T) string { return "engines(t) " + `onEach(t, nil)` }',
  ].join('\n');
  const tests = [
    'package api_test',
    '',
    'func TestDirect(t *testing.T) {',
    '\tif os.Getenv("DILLA_TEST_PG") == "" {',
    '\t\tt.Skip("DILLA_TEST_PG unset")',
    '\t}',
    '}',
    'func TestThroughAHelper(t *testing.T) {',
    '\tfor range engines(t) {',
    '\t}',
    '}',
    'func TestThroughTwoHelpers(t *testing.T) {',
    '\tonEach(t, func(string) {})',
    '}',
    'func TestThroughAOneLineHelper(t *testing.T) {',
    '\t_ = oneLine(t)',
    '}',
    'func TestHelperAsAValue(t *testing.T) {',
    '\tsource := engines',
    '\t_ = source',
    '}',
    'func TestThroughAMethod(t *testing.T) {',
    '\tf := &fixture{}',
    '\t_ = f.repo()',
    '}',
    'func TestAfterAURL(t *testing.T) {',
    '\tu := "postgres://dilla@127.0.0.1/x"; _ = u; _ = engines(t)',
    '}',
    'func FuzzOnBothEngines(f *testing.F) {',
    '\tonEach(nil, nil)',
    '}',
    '// The rest read nothing: a name in a comment, in a message or inside another name is no use of it.',
    'func TestOnlyAComment(t *testing.T) {',
    '\t// engines(t) would add Postgres; DILLA_TEST_PG is not read here.',
    '\t/* onEach(t, nil) */',
    '}',
    'func TestOnlyAMessage(t *testing.T) {',
    '\tt.Log("engines(t) reads DILLA_TEST_PG", `onEach(t, nil)`, unrelated(t))',
    '}',
    'func TestALongerName(t *testing.T) {',
    '\t_ = enginesOf(t)',
    '\t_ = myengines',
    '}',
    'func TestAnotherPackagesFunction(t *testing.T) {',
    '\t_ = storetest.engines(t)',
    '\t_ = repo()',
    '}',
    'func TestPlain(t *testing.T) {}',
    'func (f *fixture) TestMethod(t *testing.T) {',
    '\t_ = engines(t)',
    '}',
    'func TestMain(m *testing.M) {',
    '\t_ = engines(nil)',
    '}',
  ].join('\n');
  const reading = ['FuzzOnBothEngines', 'TestAfterAURL', 'TestDirect', 'TestHelperAsAValue', 'TestThroughAHelper', 'TestThroughAMethod', 'TestThroughAOneLineHelper', 'TestThroughTwoHelpers'];
  // Helpers and tests in two files of the package, in either order.
  assert.deepEqual(testsReading([helpers, tests], ENV), reading);
  assert.deepEqual(testsReading([tests, helpers], ENV), reading);
  // Without the helpers' file only the test that reads it itself is left, and another variable is another question.
  assert.deepEqual(testsReading([tests], ENV), ['TestDirect']);
  assert.deepEqual(testsReading([helpers, tests], 'DILLA_TEST_OTHER'), []);
  assert.deepEqual(testsReading([], ENV), []);
  // The line-by-line reading the real-tree test uses agrees on this fixture.
  assert.deepEqual(legsByHand([helpers, tests], ENV), reading);

  // goCode leaves code alone and drops what is not code; only the variable's own name survives as a string.
  assert.equal(goCode('a := "x//y" // c\nb := `r"aw` /* d\n e */ + "DILLA_TEST_PG" + \'"\' + "\\"q"', ENV), 'a := ""  \nb := ""   + "DILLA_TEST_PG" + \' \' + ""');
  // goFunctions: a function ends at the first line that is only `}`; a one-line function ends where the next begins.
  const funcs = goFunctions(goCode(helpers, ENV));
  assert.deepEqual(funcs.map((f) => [f.name, f.method]), [['engines', false], ['onEach', false], ['oneLine', false], ['repo', true], ['unrelated', false]]);
  assert.ok(funcs[0].code.startsWith('func engines(') && funcs[0].code.endsWith('\n}') && !funcs[0].code.includes('onEach'));
  assert.equal(funcs[2].code, 'func oneLine(t *testing.T) []string { return engines(t) }', 'a function on one line is that line');
  // A name held outside a function is in no function's code: the checker counts on that to refuse it.
  const held = goCode('const pgEnv = "DILLA_TEST_PG"\n\nfunc one() string { return "x" }\n\nvar other = "DILLA_TEST_PG"\n\nfunc TestHeld(t *testing.T) {\n\t_ = os.Getenv(pgEnv)\n}\n', ENV);
  assert.ok(goFunctions(held).every((f) => !f.code.includes('"DILLA_TEST_PG"')));
  assert.deepEqual(testsReading(['const pgEnv = "DILLA_TEST_PG"\n\nfunc TestHeld(t *testing.T) {\n\t_ = os.Getenv(pgEnv)\n}\n'], ENV), [], 'which is why such a file is refused');
});

test('the sets keep the module covered: go is ./... minus exactly internal/ds and internal/api', () => {
  assert.deepEqual(SETS.go.packages, [{ pattern: './...', exclude: ['./internal/ds', './internal/api'] }]);
  assert.deepEqual(SETS['go-api'].packages, [{ pattern: './internal/api/...' }]);
  assert.deepEqual(SETS['go-ds'].packages, [{ pattern: './internal/ds/...' }]);
  assert.deepEqual(SETS['go-harness'].packages, [{ pattern: './internal/testkit/...' }]);
  // go-postgres: two packages whole, and of five more the tests that read DILLA_TEST_PG.
  assert.deepEqual(SETS['go-postgres'].packages, [
    { pattern: './internal/store/...' }, { pattern: './internal/ops/...' },
    { pattern: './internal/api/...', reads: POSTGRES_ENV }, { pattern: './internal/ds/...', reads: POSTGRES_ENV }, { pattern: './internal/dillad/...', reads: POSTGRES_ENV },
    { pattern: './internal/auth/...', reads: POSTGRES_ENV }, { pattern: './cmd/dillad/...', reads: POSTGRES_ENV },
  ]);
});

test('the committed timing table is well formed and names only sets that exist', () => {
  const timings = loadTimings();
  assert.ok(timings.defaults.packageSeconds > 0 && timings.defaults.testSeconds > 0 && timings.splitAboveSeconds > 0);
  for (const set of [...Object.keys(timings.packages), ...Object.keys(timings.tests), ...Object.keys(timings.parallelism)]) assert.ok(set in SETS, set);
  for (const table of Object.values(timings.packages)) {
    for (const [pkg, seconds] of Object.entries(table)) assert.ok(/^\.\/[\w./-]+$/.test(pkg) && seconds > 0, pkg);
  }
  const shard = partition('go', fakeSet(), 2, { ...timings, splitAboveSeconds: 100 })[0];
  assert.ok(expectedSeconds('go', shard, timings) < shard.seconds, 'the go set runs packages side by side');
});

test('the CLI refuses an unknown set, a shard out of range and a caller-chosen -run', () => {
  for (const args of [['run', 'nope', '1'], ['run', 'go', '0'], ['run', 'go', String(SETS.go.shards + 1)], ['run', 'go', '1', '--', '-run', 'X'], ['bogus']]) {
    const result = spawnSync(process.execPath, [SCRIPT, ...args], { encoding: 'utf8' });
    assert.equal(result.status, 1, args.join(' '));
    assert.match(result.stderr, /go-shard: /);
  }
});

test('a shard runs its commands side by side and fails when any one fails', async () => {
  const sleep = (ms, code) => ({ seconds: ms / 1000, args: ['-e', `setTimeout(() => process.exit(${code}), ${ms})`] });
  const started = Date.now();
  assert.equal(await runAll([sleep(400, 0), sleep(400, 0), sleep(400, 0)], 3, process.execPath), 0);
  assert.ok(Date.now() - started < 1100, 'three 400 ms commands at once take well under 1.2 s');
  assert.equal(await runAll([sleep(10, 0), sleep(10, 3), sleep(10, 0)], 2, process.execPath), 1);
  assert.equal(await runAll([], 4, process.execPath), 0);
});

/** A readdir over a nested object: an object value is a directory, anything else a file. */
function fakeReaddir(tree) {
  const at = (dir) => dir.split('/').filter((s) => s !== '' && s !== '.').reduce((node, part) => node?.[part], tree);
  return (dir) => {
    const node = at(dir.replace(/^\/r\/?/, ''));
    if (node === undefined || typeof node !== 'object') throw new Error(`ENOENT ${dir}`);
    return Object.entries(node).map(([name, v]) => ({ name, isDirectory: () => typeof v === 'object', isFile: () => typeof v !== 'object' }));
  };
}

test('the_go_walk_never_names_target', () => {
  const tree = {
    'main.go': 1,
    cmd: { dilla: { 'main.go': 1 } },
    internal: { x: { 'x.go': 1 } },
    target: { debug: { deps: { 'x.go': 1 } } },
    node_modules: { pkg: { 'x.go': 1 } },
    '.claude': { 'x.go': 1 },
    _scratch: { 'x.go': 1 },
    docs: { 'readme.md': 1 },
    third_party: { 'pion-turn': { 'go.mod': 1, 'x.go': 1 } },
  };
  const readdir = fakeReaddir(tree);
  assert.deepEqual(moduleRoots('/r', { readdir }), ['.', './cmd/...', './internal/...']);
  const asked = [];
  const list = (pattern) => { asked.push(pattern); return []; };
  discover('go', { list, readdir, root: '/r' });
  assert.deepEqual(asked, ['.', './cmd/...', './internal/...']);
  delete tree['main.go'];
  assert.deepEqual(moduleRoots('/r', { readdir }), ['./cmd/...', './internal/...']);
});

test('the roots command prints the module roots on one line, for go vet and the lint lanes', () => {
  const result = spawnSync(process.execPath, [SCRIPT, 'roots'], { encoding: 'utf8' });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, `${moduleRoots(ROOT).join(' ')}\n`);
});

test('the real repo: the Go roots include cmd and internal and never match target or node_modules', () => {
  const roots = moduleRoots(ROOT);
  assert.ok(roots.includes('./cmd/...') && roots.includes('./internal/...'), roots.join(' '));
  assert.ok(!roots.some((r) => /(^|\/)(target|node_modules)(\/|$)/.test(r)), roots.join(" "));
});
