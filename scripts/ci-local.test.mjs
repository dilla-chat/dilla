import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { chmodSync, linkSync, copyFileSync, realpathSync, existsSync, utimesSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { areasFor } from './ci-areas.mjs';
import { parseYaml } from './ci-local-yaml.mjs';
import {
  EXTRA_JOBS, extraRuns, JOB_MAP, LOCAL_JOB_MAP, classifyStep, dependencyClosure, evalIf,
  expandJobs, inconclusiveMarkers, inconclusiveSection, listJobs, loadWorkflows, localMirrorProblems, loopbackNamespaceProblem, mergeWorkflows, mapService, netnsStepIndexes, nsHolderArgs, nsWrap, selectJobs, skipReason, substitute, USERNS_PROBE_ARGS,
} from './ci-local-plan.mjs';
import { Runner, changedOutputs, parseArgs, parseEnvFile, sarifBlocking } from './ci-local.mjs';
import { checkLocalMirror, DESKTOP_NODE_TESTS } from './check-ci-workflow.mjs';
import {
  SCRUBBED_ENV, targetCapBytes, buildCleanTree, busyPorts, capTarget, cargoBusy, goTmpDir, lockDir, lockDirPath, ownerAlive, processStart, recoverSnapshots, releaseLock, restoreSnapshot, scrubEnv, takeSnapshot, tryLock,
} from './ci-local-fs.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
// The CI workflows' texts, as localMirrorProblems takes them; a test edits one with `edit`.
const REAL = {
  server: readFileSync(join(ROOT, '.github', 'workflows', 'server.yml'), 'utf8'),
};
const PARSED = { server: parseYaml(REAL.server) };
const JOBS = mergeWorkflows(PARSED).jobs;
const edit = (workflow, from, to) => {
  assert.ok(REAL[workflow].includes(from), `fixture sanity: ${workflow} has ${from}`);
  return { ...REAL, [workflow]: REAL[workflow].replace(from, to) };
};
const EVERYTHING = { server: true, shared: true, desktop: true, 'server-contract': true, text: true, code: true };
const job = (id) => JOBS.find((j) => j.id === id);

// ---------------------------------------------------------------- parsing

test('the YAML subset: mappings, `- key:` items, block scalars, flow sequences, quotes and comments', () => {
  const doc = parseYaml([
    'a: 1 # trailing',
    'b:',
    '  - x',
    "  - 'it''s'",
    '  - k: v',
    '    run: |',
    '      echo one',
    '      # kept: a comment inside a block scalar is content',
    '',
    '      echo two',
    '    if: always()',
    'c: [one, "two", three]',
    'd: >-',
    '  --health-cmd "pg_isready"',
    '  --health-retries 10',
    'e: "a # not a comment"',
  ].join('\n'));
  assert.deepEqual(doc, {
    a: '1',
    b: ['x', "it's", { k: 'v', run: 'echo one\n# kept: a comment inside a block scalar is content\n\necho two\n', if: 'always()' }],
    c: ['one', 'two', 'three'],
    d: '--health-cmd "pg_isready" --health-retries 10',
    e: 'a # not a comment',
  });
});

test('the YAML subset refuses anchors, nested flow collections and duplicate keys instead of guessing', () => {
  assert.throws(() => parseYaml('a: &x 1\nb: *x\n'), /unsupported YAML construct/);
  assert.throws(() => parseYaml('a: {b: [1]}\n'), /nested flow collections/);
  assert.throws(() => parseYaml('a: {b: 1, b: 2}\n'), /duplicate key/);
  assert.throws(() => parseYaml('a: 1\na: 2\n'), /duplicate key/);
});

test('the YAML subset reads a one-line flow mapping of scalars, as a matrix include leg', () => {
  assert.deepEqual(parseYaml('include:\n  - { os: ubuntu-22.04, lane: namespace }\n  - { os: "a b", lane: managed } # c\n'), {
    include: [{ os: 'ubuntu-22.04', lane: 'namespace' }, { os: 'a b', lane: 'managed' }],
  });
});

test('the CI workflows parse exactly as js-yaml reads them (when js-yaml is installed)', async (t) => {
  let yaml;
  try {
    yaml = (await import('js-yaml')).default;
  } catch {
    t.skip('js-yaml is not installed');
    return;
  }
  const strings = (v) => (v === null ? null : Array.isArray(v) ? v.map(strings) : typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, strings(x)])) : String(v));
  for (const file of ['server.yml', 'server-release.yml']) {
    const text = readFileSync(join(ROOT, '.github', 'workflows', file), 'utf8');
    assert.deepEqual(parseYaml(text), strings(yaml.load(text)), file);
  }
});

// ---------------------------------------------------------------- the job graph

test('every job of each workflow is mapped in its JOB_MAP and every JOB_MAP entry is a job of its workflow', () => {
  assert.deepEqual(localMirrorProblems(REAL), []);
  assert.deepEqual(checkLocalMirror(ROOT), []);
  for (const workflow of ['server']) assert.deepEqual(new Set(Object.keys(PARSED[workflow].jobs)), new Set(Object.keys(JOB_MAP[workflow])), workflow);
  assert.deepEqual(new Set(JOBS.map((j) => j.name)), new Set(Object.keys(LOCAL_JOB_MAP)));
});

test('a job a workflow gains without a JOB_MAP entry fails the sync check, and so does a stale entry', () => {
  const added = edit('server', '\n  server-ok:\n', '\n  brand-new:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n  server-ok:\n');
  assert.ok(localMirrorProblems(added).some((p) => p.includes('server.yml: job "brand-new" is neither mapped nor skipped in JOB_MAP.server')));
  const removed = { ...REAL, server: REAL.server.replace(/\n {2}deny:\n[\s\S]*?(?=\n {2}go:\n)/, '') };
  assert.notEqual(removed.server, REAL.server);
  assert.ok(localMirrorProblems(removed).some((p) => p.includes('JOB_MAP.server maps "deny", which server.yml no longer has')));
  assert.ok(localMirrorProblems({ ...REAL, server: null }).includes('ci-local: server.yml is missing'));
});

test('server.yml is the only workflow ci-local mirrors, so no job is shared and none runs twice', () => {
  assert.deepEqual(Object.keys(JOB_MAP), ['server']);
  assert.deepEqual(JOBS.filter((j) => j.workflows.length >= 2).map((j) => j.id), []);
  for (const j of JOBS) assert.deepEqual(j.workflows, ['server'], j.id);
});

test('--list shows every workflow\'s jobs and what ci-local does with each', () => {
  const lines = listJobs(PARSED, 'x64');
  assert.equal(lines[0], 'server (.github/workflows/server.yml):', lines.join('\n'));
  assert.deepEqual(lines.slice(1).map((l) => l.trim().split(' ')[0]), Object.keys(PARSED.server.jobs));
  assert.ok(lines.includes('  go  (legs go-1, go-2, go-3, go-4)'), lines.join('\n'));
  assert.equal(parseArgs(['--list']).list, true);
  assert.deepEqual(loadWorkflows(ROOT).parsed, PARSED);
});

test('an unmapped action, sudo step, if: form, expression or service fails the sync check', () => {
  const cases = [
    ['      - run: npm run test:docs-check\n', '      - uses: actions/setup-python@0000000000000000000000000000000000000000\n      - run: npm run test:docs-check\n', 'actions/setup-python is unmapped'],
    ['      - run: npm run test:docs-check\n', '      - run: sudo apt-get install -y foo\n      - run: npm run test:docs-check\n', 'needs sudo'],
    ['      - run: npm run test:docs-check\n', "      - if: github.event_name == 'push'\n        run: npm run test:docs-check\n", 'unmapped if:'],
    ['      - run: npm run test:docs-check\n', '      - run: echo ${{ secrets.TOKEN }}\n', 'unmapped expression'],
    ['      - run: npm run test:docs-check\n', '      - run: npm run test:docs-check\n        shell: pwsh\n', 'step key "shell"'],
    ['    services:\n      postgres:\n', '    services:\n      redis:\n        image: redis\n      postgres:\n', 'service "redis" is unmapped'],
  ];
  for (const [from, to, want] of cases) {
    const problems = localMirrorProblems(edit('server', from, to));
    assert.ok(problems.some((p) => p.includes(want)), `${want}:\n${problems.join('\n')}`);
  }
});

test('a matrix job becomes one job per leg, and an arm64 leg is skipped with its reason on x64', () => {
  const matrix = expandJobs({ jobs: { native: { 'runs-on': '${{ matrix.os }}', strategy: { matrix: { include: [{ arch: 'amd64', os: 'ubuntu-latest' }, { arch: 'arm64', os: 'ubuntu-24.04-arm' }] } } } } });
  assert.deepEqual(matrix.map(j => j.id), ['native-amd64', 'native-arm64']);
  // Axes multiply into legs: the sharded Go jobs.
  const shards = expandJobs({ jobs: { go: { name: 'go-${{ matrix.shard }}', 'runs-on': 'ubuntu-24.04', strategy: { 'fail-fast': true, matrix: { shard: ['1', '2'] } } } } });
  assert.deepEqual(shards.map(j => [j.id, j.matrix.shard]), [['go-1', '1'], ['go-2', '2']]);
  assert.throws(() => expandJobs({ jobs: { go: { 'runs-on': 'x', strategy: { 'max-parallel': 1, matrix: { shard: ['1'] } } } } }), /strategy key "max-parallel" is unmapped/);
  assert.deepEqual(['go-1', 'go-2', 'go-3', 'go-4'].map((id) => job(id)?.matrix.shard), ['1', '2', '3', '4']);
  assert.match(skipReason(matrix[1], 'x64'), /native linux\/arm64 runner/);
  assert.match(skipReason(job('go-fts5-arm64'), 'x64'), /native linux\/arm64 runner/);
  assert.equal(skipReason(job('go-fts5-arm64'), 'arm64'), null);
});

test('the needs graph: a job brings what it needs, in dependency order, and a cycle or unknown need throws', () => {
  const order = dependencyClosure(JOBS, ['go-harness-1']);
  assert.deepEqual(order.slice(-1), ['go-harness-1']);
  assert.deepEqual(new Set(order), new Set(['changes', 'rust-native', 'rust-wasi', 'go-harness-1']));
  for (const id of order) for (const need of job(id).needs) assert.ok(order.indexOf(need) < order.indexOf(id), `${need} before ${id}`);
  const fake = [{ id: 'a', name: 'a', needs: ['b'] }, { id: 'b', name: 'b', needs: ['a'] }];
  assert.throws(() => dependencyClosure(fake, ['a']), /cycle/);
  assert.throws(() => dependencyClosure([{ id: 'a', name: 'a', needs: ['zz'] }], ['a']), /unknown job "zz"/);
});

test('--only picks those jobs and their needs; --no-deps leaves the needs out; an unknown name lists the jobs', () => {
  // A matrix job's name selects every shard; one leg can be named alone.
  assert.deepEqual(selectJobs(JOBS, { only: ['go'], outputs: EVERYTHING }), ['changes', 'rust-wasi', 'go-1', 'go-2', 'go-3', 'go-4']);
  assert.deepEqual(selectJobs(JOBS, { only: ['go'], outputs: EVERYTHING, deps: false }), ['go-1', 'go-2', 'go-3', 'go-4']);
  assert.deepEqual(selectJobs(JOBS, { only: ['go-api-2'], outputs: EVERYTHING, deps: false }), ['go-api-2']);
  assert.deepEqual(selectJobs(JOBS, { only: ['codeql'], outputs: EVERYTHING }), ['codeql']);
  // An ok job aggregates what ran; naming it does not pull in the whole workflow.
  assert.deepEqual(selectJobs(JOBS, { only: ['docs', 'server-ok'], outputs: EVERYTHING }), ['docs', 'server-ok']);
  assert.throws(() => selectJobs(JOBS, { only: ['nope'], outputs: EVERYTHING }), /unknown job "nope"; jobs:.*changes, docs/);
});

test('a full run covers every job of the workflows and the extra jobs', () => {
  const all = selectJobs(JOBS, { only: null, outputs: EVERYTHING });
  assert.deepEqual(new Set(all), new Set([...JOBS.map((j) => j.id), ...Object.keys(EXTRA_JOBS)]));
});

// ---------------------------------------------------------------- --changed

test('--changed runs what the ci-areas gates would: a docs-only diff runs only changes, docs and the aggregates', () => {
  const outputs = changedOutputs('base', ['docs/user/x.md', 'README.md']);
  assert.equal(outputs.code, false);
  assert.deepEqual(selectJobs(JOBS, { only: null, outputs }), ['changes', 'docs', 'ci-watchdog', 'server-work-complete', 'server-ok']);
});

test('--changed: a Go file runs the Go jobs and the release build, not the vectors or the Rust licence check', () => {
  const outputs = changedOutputs('base', ['internal/api/x.go']);
  const chosen = selectJobs(JOBS, { only: null, outputs });
  for (const id of ['go-1', 'go-checks', 'go-api-1', 'go-postgres-2', 'go-release', 'rust-wasi', 'rust-native', 'codeql']) assert.ok(chosen.includes(id), id);
  for (const id of ['vectors', 'deny']) assert.ok(!chosen.includes(id), id);
  // rust-native runs for its artifact; its lint and test steps are shared-gated.
  const fmt = job('rust-native').steps.find((s) => s.run === 'cargo fmt --all --check');
  assert.equal(evalIf(fmt.if, { outputs, steps: {} }), false);
});

test('a desktop-only diff runs desktop-gpui locally and a server-only diff does not', () => {
  const server = areasFor(['internal/store/x.go']);
  const desktop = areasFor(['clients/desktop/x.rs']);
  assert.equal(extraRuns('desktop-gpui', server), false);
  assert.equal(extraRuns('desktop-gpui', desktop), true);
  assert.equal(extraRuns('codeql', server), true);
  assert.ok(!selectJobs(JOBS, { only: null, outputs: server }).includes('desktop-gpui'));
  assert.ok(selectJobs(JOBS, { only: null, outputs: desktop }).includes('desktop-gpui'));
  // The extra's node tests are the workflow's, in the workflow's place.
  const script = EXTRA_JOBS['desktop-gpui'].script;
  assert.equal(script[script.indexOf('node --test scripts/gen-gpui-strings.test.mjs') + 1], DESKTOP_NODE_TESTS);
});

test('--changed fails safe: an unknown path or a ci change turns everything on', () => {
  assert.deepEqual(changedOutputs('base', ['no-rule-names-this']), EVERYTHING);
  assert.deepEqual(changedOutputs('base', ['scripts/ci-local.mjs']), EVERYTHING);
  assert.deepEqual(changedOutputs(undefined, ['internal/x.go']), EVERYTHING);
});

// ---------------------------------------------------------------- steps

test('if: expressions of the forms the CI workflows use', () => {
  const ctx = { outputs: { ...EVERYTHING, desktop: false }, steps: { a: { 'cache-hit': 'true' } } };
  assert.equal(evalIf("needs.changes.outputs.desktop != 'false'", ctx), false);
  assert.equal(evalIf("needs.changes.outputs.server != 'false' || needs.changes.outputs.desktop != 'false'", ctx), true);
  assert.equal(evalIf("steps.a.outputs.cache-hit != 'true'", ctx), false);
  assert.equal(evalIf("steps.b.outputs.cache-hit != 'true'", ctx), true);
  assert.equal(evalIf(null, ctx), true);
  assert.equal(evalIf(null, { ...ctx, failed: true }), false);
  assert.equal(evalIf('failure()', { ...ctx, failed: true }), true);
  assert.equal(evalIf('failure()', ctx), false);
  assert.equal(evalIf("failure() && hashFiles('e2e/test-results/**') != ''", { ...ctx, failed: true }), true);
  assert.equal(evalIf("failure() && hashFiles('e2e/test-results/**') != ''", ctx), false);
  assert.equal(evalIf("needs.changes.outputs.server != 'false'", { ...ctx, failed: true }), false);
  assert.throws(() => evalIf("github.ref == 'refs/heads/main'", ctx), /unmapped if:/);
});

test('step mapping: GitHub-only steps become local equivalents, the rest runs as written', () => {
  const steps = (id) => job(id).steps.map((s) => classifyStep(s, job(id)));
  const harness = steps('go-harness-1');
  assert.deepEqual(harness[0], { kind: 'noop', reason: 'the working tree is the checkout' });
  assert.deepEqual(harness.filter((m) => m.kind === 'prereq').map((m) => m.tool), ['go']);
  assert.deepEqual(harness.filter((m) => m.kind === 'download').map((m) => [m.name, m.path]), [
    ['dilla-core-wasi', 'internal/mlswasi/testdata'], ['dilla-testkit', 'artifacts'],
  ]);
  // The step forms no server.yml job carries today: a playwright install, the apt cache, the clang step and a failure upload.
  const one = (step) => classifyStep(step, job('docs'));
  for (const run of ['npx playwright install --with-deps chromium', 'node node_modules/playwright/cli.js install --with-deps chromium']) {
    const pw = one({ run });
    assert.equal(pw.script, 'npx playwright install chromium');
    assert.equal(pw.memo, 'playwright install chromium');
  }
  for (const run of ['bash scripts/ci-apt-cache.sh prepare', 'bash scripts/ci-apt-cache.sh stash', 'echo "suffix=$(bash scripts/ci-apt-cache.sh key)" >> "$GITHUB_OUTPUT"']) {
    assert.match(one({ run }).reason, /apt cache/);
  }
  // The clang step (scripts/ci-llvm.sh) checks the local LLVM line its name gives instead of apt-installing it.
  const clang = one({ id: 'clang23', name: 'clang 23 for the wasm C build', run: 'bash scripts/ci-llvm.sh install' });
  assert.equal(clang.tool, 'llvm');
  assert.equal(clang.version, '23');
  assert.match(one({ if: 'failure()', uses: 'actions/upload-artifact@0000000000000000000000000000000000000000', with: { name: 'r', path: 'e2e/test-results' } }).reason, /failure upload/);
  // install-ci-tool runs as written (pinned, hash-checked downloads), once per run.
  assert.ok(steps('go-lint').some((m) => m.memo === 'bash scripts/install-ci-tool.sh golangci-lint'));
  // sudo prlimit becomes an unprivileged prlimit; the cargo test still runs.
  const prl = steps('rust-native').find((m) => m.kind === 'run' && /cargo test --workspace/.test(m.script));
  assert.doesNotMatch(prl.script, /sudo/);
  assert.match(prl.script, /^prlimit --pid "\$\$" --memlock=268435456:268435456 /);
  // Uploads keep their paths and the if-no-files-found rule.
  assert.deepEqual(steps('rust-wasi').find((m) => m.kind === 'upload'), { kind: 'upload', name: 'dilla-core-wasi', paths: ['target/wasm32-wasip1/release/dilla_core_wasi.wasm'], required: true });
});

test('the docs job runs test:ci-check on a clean tree, and a cleanTree entry that is no step fails the sync check', () => {
  assert.deepEqual(JOB_MAP.server.docs.cleanTree, ['npm run test:ci-check']);
  const gone = edit('server', '      - run: npm run test:ci-check\n', '');
  assert.ok(localMirrorProblems(gone).some((p) => p.includes('cleanTree names "npm run test:ci-check"')));
});

test('expressions in steps that run: workspace, runner.temp and matrix values, nothing else', () => {
  const ctx = { root: '/r', runnerTemp: '/t', jobName: 'j', matrix: { arch: 'amd64' } };
  assert.equal(substitute('${{ github.workspace }}/artifacts/dilla-testkit', ctx), '/r/artifacts/dilla-testkit');
  assert.equal(substitute('"$X" ${{ runner.temp }}/ucd ${{ matrix.arch }}', ctx), '"$X" /t/ucd amd64');
  assert.throws(() => substitute('${{ secrets.X }}', ctx), /unmapped expression/);
});

test('the postgres service: same image, env and initdb args, a readiness command, published on a port of its own', () => {
  const svc = mapService('postgres', job('go-postgres-1').services.postgres);
  assert.equal(svc.image, 'postgres:18.6-alpine3.24');
  assert.deepEqual(svc.env, { POSTGRES_PASSWORD: 'dilla', POSTGRES_USER: 'dilla', POSTGRES_DB: 'dilla', POSTGRES_INITDB_ARGS: '--locale-provider=builtin --builtin-locale=C.UTF-8' });
  assert.deepEqual(svc.ports, [{ host: 5432, container: 5432 }]);
  assert.equal(svc.health, 'pg_isready -U dilla');
  assert.deepEqual(svc.options, []);
  const pgEnv = job('go-postgres-1').steps.find((s) => s.env?.DILLA_TEST_PG).env.DILLA_TEST_PG;
  assert.match(pgEnv, /127\.0\.0\.1:5432/);
});

test('GITHUB_ENV and GITHUB_OUTPUT files, heredocs included', () => {
  assert.deepEqual(parseEnvFile('A=1\nB<<EOF\nx\ny\nEOF\nC=a=b\n'), { A: '1', B: 'x\ny', C: 'a=b' });
});

test('CodeQL: error-level results and security severity 7 or more would fail the check', () => {
  const sarif = { runs: [{ tool: { driver: { rules: [{ id: 'hi', properties: { 'security-severity': '7.5' } }, { id: 'lo', properties: { 'security-severity': '3.1' } }] } }, results: [
    { ruleId: 'hi', level: 'warning', message: { text: 'm' }, locations: [{ physicalLocation: { artifactLocation: { uri: 'a.go' }, region: { startLine: 3 } } }] },
    { ruleId: 'lo', level: 'note' },
    { ruleId: 'lo', level: 'error' },
  ] }] };
  const r = sarifBlocking(sarif);
  assert.equal(r.total, 3);
  assert.equal(r.blocking.length, 2);
  assert.match(r.blocking[0], /^hi \(warning, severity 7\.5\) a\.go:3: m$/);
});

// ---------------------------------------------------------------- the command line

test('the command line', () => {
  const d = parseArgs([]);
  assert.equal(d.only, null);
  assert.equal(d.keepGoing, false);
  const a = parseArgs(['--only', 'go,docs', '--keep-going', '--stress', '--jobs=4', '--no-deps']);
  assert.deepEqual([a.only, a.keepGoing, a.stress, a.jobs, a.deps], [['go', 'docs'], true, true, 4, false]);
  assert.equal(parseArgs(['--changed']).changed, true);
  assert.throws(() => parseArgs(['--jobs', '0']), /--jobs takes an integer from 1 to 1024/);
  assert.throws(() => parseArgs(['--base', '4']), /unknown option --base/);
  assert.throws(() => parseArgs(['--only', 'go', '--changed']), /do not combine/);
  assert.throws(() => parseArgs(['--no-deps']), /needs --only/);
  assert.throws(() => parseArgs(['--frobnicate']), /unknown option/);
});

// ---------------------------------------------------------------- review round 1 (F1-F9)

test('F5: a workflow-level key ci-local does not read (defaults:, …) fails the sync check', () => {
  const problems = localMirrorProblems(edit('server', '\njobs:\n', '\ndefaults:\n  run:\n    shell: pwsh\njobs:\n'));
  assert.ok(problems.some((p) => p.includes('server.yml: workflow-level key "defaults" is unmapped')), problems.join('\n'));
});

test('F1: a caller\'s database, test-switch and tool-override variables never reach a job', () => {
  const env = scrubEnv({
    PATH: '/bin', HOME: '/h', XDG_RUNTIME_DIR: '/run/user/1', PULSE_SERVER: 'unix:/p', GOPATH: '/g', GOFLAGS: '-mod=mod',
    DILLA_TEST_PG: 'postgres://prod', PGHOST: 'db', PGPASSWORD: 'x', PGDATABASE: 'd', DATABASE_URL: 'postgres://x', DILLA_METRICS_TOKEN: 't',
    DILLA_TESTKIT: '/x', DILLA_E2E_PORT: '1', DILLA_MUSIC_PORT: '2', GO: '/x/go', NPM: '/x/npm', CARGO: '/x/cargo', WASM_PACK: '/x/wp', CARGO_TARGET_DIR: '/elsewhere',
  });
  assert.deepEqual(Object.keys(env).sort(), ['GOFLAGS', 'GOPATH', 'HOME', 'PATH', 'PULSE_SERVER', 'XDG_RUNTIME_DIR']);
});

test('F1: every database or credential variable the Go code and the e2e helpers read is scrubbed', () => {
  const names = new Set();
  const walk = (dir, exts) => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      if (['node_modules', 'target', 'dist', 'testdata'].includes(e.name)) continue;
      const p = join(dir, e.name);
      if (e.isDirectory()) walk(p, exts);
      else if (exts.some((x) => e.name.endsWith(x))) {
        const text = readFileSync(p, 'utf8');
        for (const m of text.matchAll(/os\.(?:Getenv|LookupEnv)\("([A-Z0-9_]+)"\)|process\.env\.([A-Z0-9_]+)/g)) names.add(m[1] ?? m[2]);
      }
    }
  };
  walk(join(ROOT, 'internal'), ['.go']);
  walk(join(ROOT, 'cmd'), ['.go']);
  walk(join(ROOT, 'e2e'), ['.ts', '.mjs']);
  const sensitive = [...names].filter((n) => /PG|DATABASE|TOKEN|SECRET|PASSWORD|DSN/.test(n));
  assert.ok(sensitive.includes('DILLA_TEST_PG'));
  for (const n of sensitive) assert.match(n, SCRUBBED_ENV, `${n} is read by the tests but would pass through to a job`);
  // go-postgres still gets its DSN, from server.yml's step env (pointed at the throwaway container).
  assert.ok(job('go-postgres-1').steps.some((st) => /127\.0\.0\.1:5432/.test(st.env?.DILLA_TEST_PG ?? '')));
});

const scratch = () => mkdtempSync(join(tmpdir(), 'ci-local-test-'));
const tree = (dir) => (existsSync(dir) ? readdirSync(dir).sort().map((f) => `${f}=${readFileSync(join(dir, f), 'utf8')}`) : null);

test('F2/F7: a snapshot is restored whole, and swapped in by rename', () => {
  const root = scratch();
  const snaps = join(root, 'snaps');
  mkdirSync(join(root, 'internal/web/dist'), { recursive: true });
  writeFileSync(join(root, 'internal/web/dist/index.html'), 'placeholder');
  writeFileSync(join(root, 'internal/web/dist/dilla-manifest.json'), '{}');
  takeSnapshot(root, snaps, 'internal/web/dist');
  rmSync(join(root, 'internal/web/dist'), { recursive: true });
  mkdirSync(join(root, 'internal/web/dist'));
  writeFileSync(join(root, 'internal/web/dist/index.html'), 'the real client');
  writeFileSync(join(root, 'internal/web/dist/app.js'), 'js');
  assert.equal(restoreSnapshot(root, snaps, 'internal/web/dist'), true);
  assert.deepEqual(tree(join(root, 'internal/web/dist')), ['dilla-manifest.json={}', 'index.html=placeholder']);
  assert.deepEqual(readdirSync(join(root, 'internal/web')), ['dist'], 'no restore siblings are left');
  assert.deepEqual(readdirSync(snaps), [], 'the marker and the copy are gone');
  assert.equal(restoreSnapshot(root, snaps, 'internal/web/dist'), false, 'nothing pending: nothing restored');
  rmSync(root, { recursive: true, force: true });
});

test('F2: a snapshot a killed run left pending is restored at the next start, before a new snapshot is taken', () => {
  const root = scratch();
  const snaps = join(root, 'snaps');
  mkdirSync(join(root, 'd'));
  writeFileSync(join(root, 'd/index.html'), 'placeholder');
  takeSnapshot(root, snaps, 'd');
  // The run dies mid go-release: the real client is in the tree, plus a half-done restore copy beside it.
  writeFileSync(join(root, 'd/index.html'), 'the real client');
  mkdirSync(join(root, '.d.ci-local-restore-123-abcd'));
  // A naive next run would snapshot "the real client" as the original; takeSnapshot recovers first.
  takeSnapshot(root, snaps, 'd');
  assert.deepEqual(tree(join(root, 'd')), ['index.html=placeholder']);
  assert.deepEqual(readdirSync(root).sort(), ['d', 'snaps']);
  writeFileSync(join(root, 'd/index.html'), 'the real client again');
  assert.deepEqual(recoverSnapshots(root, snaps), ['d']);
  assert.deepEqual(tree(join(root, 'd')), ['index.html=placeholder']);
  assert.deepEqual(recoverSnapshots(root, snaps), []);
  rmSync(root, { recursive: true, force: true });
});

test('F2: a snapshot of a path that did not exist restores to no path; a run that died between the renames heals', () => {
  const root = scratch();
  const snaps = join(root, 'snaps');
  takeSnapshot(root, snaps, 'gone');
  mkdirSync(join(root, 'gone'));
  assert.deepEqual(recoverSnapshots(root, snaps), ['gone']);
  assert.equal(existsSync(join(root, 'gone')), false);
  mkdirSync(join(root, 'd'));
  writeFileSync(join(root, 'd/x'), 'orig');
  takeSnapshot(root, snaps, 'd');
  // Died after moving the target aside and before moving the restored copy in: the target is missing.
  mkdirSync(join(root, '.d.ci-local-old-1-ff'));
  rmSync(join(root, 'd'), { recursive: true });
  assert.deepEqual(recoverSnapshots(root, snaps), ['d']);
  assert.deepEqual(tree(join(root, 'd')), ['x=orig']);
  assert.deepEqual(readdirSync(root).sort(), ['d', 'snaps']);
  rmSync(root, { recursive: true, force: true });
});

/** A pid that existed and is gone now. */
function deadPid() {
  const r = spawnSync(process.execPath, ['-e', 'console.log(process.pid)'], { encoding: 'utf8' });
  return Number(r.stdout.trim());
}

test('F3: a lock is exclusive while its holder lives, and only its holder releases it', () => {
  const dir = scratch();
  const a = tryLock(dir, 'block-1', { job: 'a' });
  assert.ok(a !== null);
  assert.equal(tryLock(dir, 'block-1', { job: 'b' }), null, 'held by a live process');
  releaseLock({ path: a.path, token: 'not-ours' });
  assert.ok(existsSync(a.path), 'a stranger\'s release leaves the lock');
  releaseLock(a);
  const b = tryLock(dir, 'block-1', { job: 'b' });
  assert.ok(b !== null, 'free again after the holder released it');
  assert.deepEqual(readdirSync(dir), ['block-1.lock'], 'no temporary or stale files are left');
  rmSync(dir, { recursive: true, force: true });
});

test('F3: a dead holder\'s lock is taken over, and so is a lock whose pid now belongs to a later process', () => {
  const dir = scratch();
  const pid = deadPid();
  assert.equal(ownerAlive({ pid, start: '1' }), false);
  assert.ok(tryLock(dir, 'x', {}, { pid, start: '1' }) !== null);
  assert.ok(tryLock(dir, 'x') !== null, 'the dead holder\'s lock is taken over');
  // Pid reuse: the lock names this process's pid with another start time, so it is someone who died long ago.
  const dir2 = scratch();
  assert.ok(tryLock(dir2, 'y', {}, { pid: process.pid, start: '1' }) !== null);
  assert.equal(ownerAlive({ pid: process.pid, start: '1' }), existsSync('/proc/self/stat') ? false : true);
  assert.equal(ownerAlive({ pid: process.pid, start: processStart(process.pid) }), true);
  if (existsSync('/proc/self/stat')) assert.ok(tryLock(dir2, 'y') !== null, 'a reused pid does not keep a dead lock alive');
  for (const d of [dir, dir2]) {
    assert.ok(readdirSync(d).every((f) => f.endsWith('.lock')), readdirSync(d).join(', '));
    rmSync(d, { recursive: true, force: true });
  }
});

test('F3: two runs racing for one stale lock: exactly one wins', async () => {
  const dir = scratch();
  const pid = deadPid();
  assert.ok(tryLock(dir, 'z', {}, { pid, start: '1' }) !== null);
  const script = `import { tryLock } from ${JSON.stringify(join(ROOT, 'scripts', 'ci-local-fs.mjs'))};
    const l = tryLock(${JSON.stringify(dir)}, 'z');
    console.log(l === null ? 'lost' : 'won');
    setTimeout(() => {}, 1500);`;
  const { spawn } = await import('node:child_process');
  const run = () => new Promise((done) => {
    const c = spawn(process.execPath, ['--input-type=module', '-e', script], { stdio: ['ignore', 'pipe', 'inherit'] });
    let out = '';
    c.stdout.on('data', (d) => { out += d; });
    c.on('exit', () => done(out.trim()));
  });
  const results = await Promise.all(Array.from({ length: 6 }, run));
  assert.equal(results.filter((r) => r === 'won').length, 1, results.join(' '));
  rmSync(dir, { recursive: true, force: true });
});

test('F3b: breaking a stale lock never removes a live one that replaced it', async () => {
  // The interleaving behind F3's "lost lost won lost won lost" under a loaded ci:local, forced: run C judges the stale
  // lock dead, then run A breaks it and takes the lock (live), and while C acts a fourth run D claims any moment the name
  // is empty. A's lock must survive, and C must lose. (fs is patched through syncBuiltinESMExports, so the named
  // imports in ci-local-fs.mjs see the wrappers.)
  const fs = (await import('node:module')).createRequire(import.meta.url)('node:fs');
  const { syncBuiltinESMExports } = await import('node:module');
  const dir = scratch();
  const path = join(dir, 'z.lock');
  const me = { pid: process.pid, start: processStart(process.pid) };
  writeFileSync(path, JSON.stringify({ pid: deadPid(), start: '1', token: 'S' }));
  const live = (token) => JSON.stringify({ ...me, token });
  const orig = { linkSync: fs.linkSync, renameSync: fs.renameSync };
  let swapped = false;
  const swapInA = () => {
    if (swapped) return;
    swapped = true;
    fs.unlinkSync(path);
    writeFileSync(path, live('A'));
  };
  const dClaims = () => { if (!fs.existsSync(path)) writeFileSync(path, live('D'), { flag: 'wx' }); };
  fs.renameSync = (from, to) => { if (from === path) swapInA(); orig.renameSync(from, to); dClaims(); };
  fs.linkSync = (from, to) => { if (to === `${path}.break`) swapInA(); dClaims(); return orig.linkSync(from, to); };
  syncBuiltinESMExports();
  let got;
  try {
    got = tryLock(dir, 'z');
  } finally {
    Object.assign(fs, orig);
    syncBuiltinESMExports();
  }
  assert.ok(swapped, 'the test never reached the break');
  assert.equal(got, null, 'C took a lock a live run holds');
  assert.equal(JSON.parse(readFileSync(path, 'utf8')).token, 'A', "the live run's lock was removed or replaced");
  rmSync(dir, { recursive: true, force: true });
});

test('F4: the port probe reports a port something already binds, and a free one as free', async () => {
  const srv = createServer();
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  const { port } = srv.address();
  assert.deepEqual(await busyPorts(port, port), [`${port}/tcp`]);
  await new Promise((r) => srv.close(r));
  assert.deepEqual(await busyPorts(port, port), []);
});

test('F8: the clean tree holds the listed files, not local build output, with a git index and node_modules linked', () => {
  const root = scratch();
  mkdirSync(join(root, 'scripts'));
  writeFileSync(join(root, 'scripts/a.mjs'), 'a');
  mkdirSync(join(root, 'build/dist'), { recursive: true });
  writeFileSync(join(root, 'build/dist/index.html'), 'built');
  mkdirSync(join(root, 'node_modules'));
  const dir = join(root, 'clean');
  buildCleanTree(root, dir, ['scripts/a.mjs', 'deleted-but-tracked.txt']);
  assert.equal(readFileSync(join(dir, 'scripts/a.mjs'), 'utf8'), 'a');
  assert.equal(existsSync(join(dir, 'build')), false, 'build output stays out');
  assert.ok(lstatSync(join(dir, 'node_modules')).isSymbolicLink());
  const ls = spawnSync('git', ['ls-files'], { cwd: dir, encoding: 'utf8' });
  assert.deepEqual(ls.stdout.trim().split('\n'), ['scripts/a.mjs']);
  // Like a runner's checkout: a HEAD commit and a clean status.
  assert.equal(spawnSync('git', ['rev-parse', '--verify', 'HEAD'], { cwd: dir }).status, 0);
  assert.equal(spawnSync('git', ['status', '--porcelain'], { cwd: dir, encoding: 'utf8' }).stdout, '');
  // Rebuilding unlinks node_modules, never follows it.
  writeFileSync(join(root, 'node_modules/keep'), 'k');
  buildCleanTree(root, dir, ['scripts/a.mjs']);
  assert.equal(readFileSync(join(root, 'node_modules/keep'), 'utf8'), 'k');
  rmSync(root, { recursive: true, force: true });
});

test('lock directory: per user, in the session runtime dir when there is one', () => {
  assert.equal(lockDirPath({ env: { XDG_RUNTIME_DIR: '/run/user/1000' }, tmp: '/tmp', uid: 1000 }), '/run/user/1000/dilla-ci-local-locks');
  assert.equal(lockDirPath({ env: {}, tmp: '/tmp', uid: 1000 }), '/tmp/dilla-ci-local-locks-1000');
});

test('lock directory: created 0700 and used as is; a later call accepts it unchanged', () => {
  const root = scratch();
  const dir = join(root, 'locks');
  assert.equal(lockDir(dir), dir);
  assert.equal(statSync(dir).mode & 0o777, 0o700);
  assert.equal(lockDir(dir), dir);
  assert.equal(statSync(dir).mode & 0o777, 0o700);
  rmSync(root, { recursive: true, force: true });
});

test('lock directory: a symlink, a group- or world-writable directory, a foreign owner and a file are refused, never chmodded', () => {
  const root = scratch();
  const target = join(root, 'elsewhere');
  mkdirSync(target, { mode: 0o700 });
  const link = join(root, 'link');
  symlinkSync(target, link);
  assert.throws(() => lockDir(link), /is a symlink/);
  const open = join(root, 'open');
  mkdirSync(open);
  chmodSync(open, 0o777);
  assert.throws(() => lockDir(open), /writable by group or others \(mode 777\)/);
  assert.equal(statSync(open).mode & 0o777, 0o777, 'refused, not chmodded');
  const foreign = join(root, 'foreign');
  mkdirSync(foreign, { mode: 0o700 });
  const asOther = (p) => ({ ...lstatSync(p), isSymbolicLink: () => false, isDirectory: () => true, uid: process.getuid() + 1, mode: lstatSync(p).mode });
  assert.throws(() => lockDir(foreign, { stat: asOther }), /is owned by uid \d+, not \d+/);
  const file = join(root, 'file');
  writeFileSync(file, '');
  assert.throws(() => lockDir(file), /is not a directory/);
  rmSync(root, { recursive: true, force: true });
});

test('the go jobs that walk ./... run on a clean tree, so the walk never enters the Rust target/ of the worktree', () => {
  assert.deepEqual(JOB_MAP.server['go-checks'].cleanTree, ['roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && go vet $roots']);
  assert.deepEqual(JOB_MAP.server['go-lint'].cleanTree, ['roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && golangci-lint run $roots']);
  assert.deepEqual(JOB_MAP.server['go-vuln'].cleanTree, ['roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && go run golang.org/x/vuln/cmd/govulncheck@v1.8.0 $roots']);
});

// Final-review fix wave (Minor 5): a roots walk that fails or prints nothing fails its step. A bare `$(...)` argument
// would leave the tool checking only `.`, and bash -e does not stop on a failed substitution inside an argument.
test('the roots walk fails its step loudly when go-shard fails or prints nothing', () => {
  const roots = ['go-checks', 'go-lint', 'go-vuln'].map((job) => JOB_MAP.server[job].cleanTree[0]);
  for (const [stub, why] of [['exit 3', 'go-shard failed'], ['true', 'go-shard printed nothing']]) {
    for (const step of roots) {
      const script = `node() { ${stub}; }\ngo() { echo ran; }\ngolangci-lint() { echo ran; }\n${step}\n`;
      const r = spawnSync('bash', ['-eo', 'pipefail', '-c', script], { encoding: 'utf8' });
      assert.notEqual(r.status, 0, `${why}: ${step} succeeded`);
      assert.doesNotMatch(r.stdout, /ran/, `${why}: ${step} still ran its tool`);
    }
  }
});

test('inconclusive_markers_are_read_one_per_line', () => {
  const text = 'INCONCLUSIVE a: host stalled: x\nnoise\nINCONCLUSIVE a: host stalled: x\nINCONCLUSIVE TestB: host stalled: y\n';
  assert.deepEqual(inconclusiveMarkers(text), [{ test: 'a', evidence: 'host stalled: x' }, { test: 'TestB', evidence: 'host stalled: y' }]);
  assert.deepEqual(inconclusiveMarkers('xINCONCLUSIVE a: b'), []);
});

test('the_summary_lists_inconclusive_tests', () => {
  assert.deepEqual(
    inconclusiveSection([['desktop-gpui', [{ test: 'a', evidence: 'host stalled: x' }]], ['go-1', []]]),
    ['inconclusive (passed locally, fails on GitHub):', '  desktop-gpui  a: host stalled: x'],
  );
  assert.deepEqual(inconclusiveSection([['desktop-gpui', []], ['go-1', []]]), []);
});

test('inconclusive_markers_ignore_a_trailing_carriage_return', () => {
  assert.deepEqual(inconclusiveMarkers('INCONCLUSIVE a: b\r\nINCONCLUSIVE a: b\n'), [{ test: 'a', evidence: 'b' }]);
});

test('an_extra_job_gets_the_marker_file_and_never_github_actions', () => {
  const saved = process.env.GITHUB_ACTIONS;
  process.env.GITHUB_ACTIONS = 'true';
  try {
    const env = new Runner({}, [], [], {}, {}).extraEnv('x');
    assert.ok(!('GITHUB_ACTIONS' in env), 'GITHUB_ACTIONS reached an extra job');
    assert.equal(env.DILLA_INCONCLUSIVE_FILE, join(ROOT, 'target', 'ci-local', 'inconclusive', 'x.txt'));
  } finally {
    if (saved === undefined) delete process.env.GITHUB_ACTIONS; else process.env.GITHUB_ACTIONS = saved;
  }
});

test('a_job_that_returns_early_never_reports_an_earlier_runs_markers', async () => {
  const dir = join(ROOT, 'target', 'ci-local', 'inconclusive');
  mkdirSync(dir, { recursive: true });
  const stale = join(dir, 'changes.txt');
  writeFileSync(stale, 'INCONCLUSIVE old: from an earlier run\n');
  const runner = new Runner({}, [{ id: 'changes', name: 'changes', workflows: ['server'], matrix: {} }], ['changes'], {}, {});
  runner.state.get('changes').started = Date.now();
  await runner.runJob('changes'); // the `areas` job returns before it starts anything
  runner.finish('changes', 'pass');
  assert.deepEqual(runner.state.get('changes').inconclusive, []);
});

test('ci_local_never_tells_a_test_it_runs_on_github', () => {
  const env = scrubEnv({ GITHUB_ACTIONS: 'true', HOME: '/h' });
  assert.deepEqual(Object.keys(env), ['HOME']);
  // A workflow job's environment: CI=true is set, GITHUB_ACTIONS is not.
  const saved = process.env.GITHUB_ACTIONS;
  process.env.GITHUB_ACTIONS = 'true';
  try {
    const jobEnv = new Runner({}, [], [], {}, {}).baseEnv({ name: 'go', env: {}, matrix: {} });
    assert.ok(!('GITHUB_ACTIONS' in jobEnv), 'GITHUB_ACTIONS reached a workflow job');
    assert.equal(jobEnv.CI, 'true');
  } finally {
    if (saved === undefined) delete process.env.GITHUB_ACTIONS; else process.env.GITHUB_ACTIONS = saved;
  }
});

test('go_temp_files_go_to_a_short_disk_backed_directory', () => {
  assert.equal(goTmpDir({ env: {}, uid: 1000, exists: () => true }), '/var/tmp/dci-1000');
  assert.equal(goTmpDir({ env: { GOTMPDIR: '/x/y' }, uid: 1000, exists: () => true }), '/x/y');
  assert.equal(goTmpDir({ env: {}, uid: 1000, exists: () => false }), null);
  assert.ok(Buffer.byteLength(goTmpDir({ env: {}, uid: 1000, exists: () => true })) <= 20, 'too long for a socket path');
  assert.equal(scrubEnv({ GOTMPDIR: '/x' }).GOTMPDIR, '/x', 'scrubEnv removed GOTMPDIR');
  const jobEnv = new Runner({}, [], [], {}, {}).baseEnv({ name: 'go', env: {}, matrix: {} });
  assert.ok(jobEnv.GOTMPDIR, 'a Go job got no GOTMPDIR');
  assert.ok(existsSync(jobEnv.GOTMPDIR), 'GOTMPDIR was not created');
});

test('bot_test_hosts_keep_their_data_on_disk_not_in_the_tmp_ram_disk', () => {
  // A full /tmp tmpfs failed five Bot tests with SQLite "disk I/O error" (alpha.32 ci:local).
  const saved = process.env.DILLA_E2E_HOST_DATA_ROOT;
  try {
    delete process.env.DILLA_E2E_HOST_DATA_ROOT;
    const jobEnv = new Runner({}, [], [], {}, {}).baseEnv({ name: 'desktop', env: {}, matrix: {} });
    assert.equal(jobEnv.DILLA_E2E_HOST_DATA_ROOT, `${jobEnv.GOTMPDIR}/dw`);
    assert.ok(!jobEnv.DILLA_E2E_HOST_DATA_ROOT.startsWith('/tmp/'), 'the Bot root is still on /tmp');
    assert.ok(Buffer.byteLength(jobEnv.DILLA_E2E_HOST_DATA_ROOT) <= 30, 'too long for the Bot socket path');
    process.env.DILLA_E2E_HOST_DATA_ROOT = '/x/dw';
    const scrubbed = new Runner({}, [], [], {}, {}).baseEnv({ name: 'desktop', env: {}, matrix: {} });
    assert.equal(scrubbed.DILLA_E2E_HOST_DATA_ROOT, `${jobEnv.GOTMPDIR}/dw`, "the caller's DILLA_ value reached the job");
  } finally {
    if (saved === undefined) delete process.env.DILLA_E2E_HOST_DATA_ROOT; else process.env.DILLA_E2E_HOST_DATA_ROOT = saved;
  }
});

// ---------------------------------------------------------------- the loopback-only namespace

test('a_job_with_netnsFrom_runs_from_that_step_to_its_end_in_the_loopback_namespace', () => {
  // No server.yml job uses the namespace today (the browser-media suite left with the web client); the machinery stays
  // for the next suite that must not reach the network.
  const j = { name: 'x', steps: [{ run: 'go mod download' }, { run: 'sh scripts/ci-audio-server.sh' }, { run: 'npm test' }] };
  const inside = [...netnsStepIndexes(j, { netnsFrom: 'sh scripts/ci-audio-server.sh' })].map((n) => j.steps[n].run);
  assert.deepEqual(inside, ['sh scripts/ci-audio-server.sh', 'npm test']);
  assert.equal(netnsStepIndexes(j, {}).size, 0);
});

test('ns_wrap_enters_the_holder_s_namespaces', () => {
  assert.deepEqual(nsWrap('bash', ['-eo', 'pipefail', 'f.sh'], 42), ['nsenter', ['--target', '42', '--user', '--net', '--preserve-credentials', '--', 'bash', '-eo', 'pipefail', 'f.sh']]);
});

test('a_missing_user_namespace_names_the_sysctls', () => {
  assert.deepEqual(USERNS_PROBE_ARGS, ['--user', '--map-root-user', '--net', '--', 'true']);
  const m = loopbackNamespaceProblem({ status: 1, stderr: 'unshare: Operation not permitted' });
  for (const s of ['kernel.unprivileged_userns_clone', 'user.max_user_namespaces', 'kernel.apparmor_restrict_unprivileged_userns', 'unshare: Operation not permitted']) assert.ok(m.includes(s), s);
  assert.ok(!m.includes('modprobe'));
  // The user namespace works but the setup inside it fails (no dummy module, which a non-init user namespace cannot
  // autoload, or no iproute2): the message names those, not the sysctls.
  const ok = { status: 0, stderr: '' };
  const d = loopbackNamespaceProblem(ok, { status: 2, stderr: 'RTNETLINK answers: Operation not supported' });
  for (const s of ['modprobe dummy', 'iproute2', 'RTNETLINK answers: Operation not supported']) assert.ok(d.includes(s), s);
  assert.ok(!d.includes('sysctl'));
  assert.equal(loopbackNamespaceProblem(ok, ok), null);
});

test('the_namespace_start_step_must_exist', () => {
  const docs = JOB_MAP.server.docs;
  docs.netnsFrom = 'sh scripts/ci-audio-server.sh';
  try {
    const problems = localMirrorProblems(REAL);
    assert.ok(problems.some((p) => p.includes('docs') && p.includes('netnsFrom')), problems.join('\n'));
  } finally {
    delete docs.netnsFrom;
  }
});

test('the_namespace_holder_brings_up_loopback_and_a_dummy_without_a_host_route', () => {
  assert.deepEqual(nsHolderArgs(), ['--user', '--map-root-user', '--net', '--', 'sh', '-c',
    'ip link set lo up && ip link add d0 type dummy && ip addr add 10.77.0.2/24 dev d0 && ip link set d0 up && ip route add default via 10.77.0.1 dev d0 onlink && echo ready && exec sleep infinity']);
  assert.ok(!nsHolderArgs(true)[6].includes('ready'));
});

// ---------------------------------------------------------------- the target/ cap

// A temp repo root whose target/ holds files of 64 KiB each, with mtimes `age` seconds old (bigger is older).
function capFixture(files) {
  const root = mkdtempSync(join(tmpdir(), 'dilla-cap-'));
  for (const [rel, age] of files) {
    const p = join(root, 'target', rel);
    mkdirSync(dirname(p), { recursive: true });
    writeFileSync(p, Buffer.alloc(64 * 1024, 1));
    const t = new Date(Date.now() - age * 1000);
    utimesSync(p, t, t);
  }
  return root;
}
const left = (root, dir) => (existsSync(join(root, 'target', dir)) ? readdirSync(join(root, 'target', dir)).sort() : []);
const KIB = 1024;
const H1 = '1111111111111111';
const H2 = '2222222222222222';
const H3 = '3333333333333333';

test('the cap removes incremental, then superseded binaries, then the oldest deps', () => {
  const root = capFixture([
    ['debug/incremental/a/x.bin', 50], ['debug/incremental/b/y.bin', 50],
    [`debug/deps/app-${H1}`, 40], [`debug/deps/app-${H2}`, 10], [`debug/deps/lib-${H3}.rlib`, 30], ['debug/deps/other', 20],
  ]);
  // Incremental alone is not enough: the superseded app binary goes next, then the oldest of what is left.
  const r = capTarget({ root, capBytes: 100 * KIB, busy: () => false });
  assert.equal(r.skipped, undefined);
  assert.equal(left(root, 'debug').includes('incremental'), false);
  assert.deepEqual(left(root, 'debug/deps'), [`app-${H2}`]);
  assert.ok(r.before > r.after && r.after <= 100 * KIB && r.removed >= 4);
  rmSync(root, { recursive: true, force: true });
});

test('the cap stops as soon as the target is under it', () => {
  const root = capFixture([
    ['debug/incremental/a/x.bin', 50],
    [`debug/deps/app-${H1}`, 40], [`debug/deps/app-${H2}`, 10], ['debug/deps/other', 20],
  ]);
  // 256 KiB held, 192 KiB allowed: dropping incremental is enough, so the superseded binary stays.
  const r = capTarget({ root, capBytes: 192 * KIB, busy: () => false });
  assert.equal(r.removed, 1);
  assert.deepEqual(left(root, 'debug/deps'), [`app-${H1}`, `app-${H2}`, 'other'].sort());
  rmSync(root, { recursive: true, force: true });
});

test('the cap never touches ci-local or release', () => {
  const root = capFixture([
    ['ci-local/job.log', 99], ['release/big.bin', 99], ['debug/build/x/out', 99], [`debug/deps/app-${H1}`, 5],
  ]);
  capTarget({ root, capBytes: 1, busy: () => false });
  assert.deepEqual(left(root, 'ci-local'), ['job.log']);
  assert.deepEqual(left(root, 'release'), ['big.bin']);
  assert.deepEqual(left(root, 'debug/build'), ['x']);
  assert.deepEqual(left(root, 'debug/deps'), []);
  rmSync(root, { recursive: true, force: true });
});

test('a busy cargo skips the cap', () => {
  const root = capFixture([['debug/incremental/a/x.bin', 5], [`debug/deps/app-${H1}`, 5]]);
  const r = capTarget({ root, capBytes: 1, busy: () => true });
  assert.equal(r.skipped, 'busy');
  assert.equal(r.removed, 0);
  assert.deepEqual(left(root, 'debug/deps'), [`app-${H1}`]);
  assert.equal(cargoBusy(root), false);
  rmSync(root, { recursive: true, force: true });
});

test('a cap of 0 changes nothing', () => {
  const root = capFixture([['debug/incremental/a/x.bin', 5], [`debug/deps/app-${H1}`, 5]]);
  const r = capTarget({ root, capBytes: 0, busy: () => false });
  assert.equal(r.removed, 0);
  assert.equal(r.before, r.after);
  assert.deepEqual(left(root, 'debug'), ['deps', 'incremental']);
  rmSync(root, { recursive: true, force: true });
});

test('cargoBusy sees a cargo under the root, under any spelling of it, and not one elsewhere', async () => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'dilla-busy-')));
  const other = realpathSync(mkdtempSync(join(tmpdir(), 'dilla-busy-other-')));
  const link = `${root}-link`;
  symlinkSync(root, link);
  symlinkSync('/bin/sh', join(root, 'cargo'));
  mkdirSync(join(root, 'sub'));
  const child = spawn(join(root, 'cargo'), ['-c', 'read line'], { cwd: join(root, 'sub'), stdio: ['pipe', 'ignore', 'ignore'] });
  try {
    // Wait until the child is a running `cargo` with its cwd in sub: poll every 20 ms, for at most 5 s.
    const ready = () => {
      try {
        const stat = readFileSync(`/proc/${child.pid}/stat`, 'utf8');
        return child.exitCode === null && stat.slice(stat.lastIndexOf(')') + 2, stat.lastIndexOf(')') + 3) !== 'Z'
          && readFileSync(`/proc/${child.pid}/comm`, 'utf8').trim() === 'cargo'
          && realpathSync(`/proc/${child.pid}/cwd`) === join(root, 'sub');
      } catch { return false; }
    };
    for (let waited = 0; !ready(); waited += 20) {
      assert.ok(waited < 5000, 'the child never became a running cargo with its cwd in sub within 5 s');
      await new Promise((r) => setTimeout(r, 20));
    }
    assert.equal(child.exitCode, null, 'the fake cargo exited before the check');
    assert.equal(cargoBusy(root), true);
    assert.equal(cargoBusy(`${root}/`), true);
    assert.equal(cargoBusy(link), true);
    assert.equal(cargoBusy(other), false);
  } finally {
    child.kill();
    rmSync(link, { force: true });
    rmSync(root, { recursive: true, force: true });
    rmSync(other, { recursive: true, force: true });
  }
});

test('the cap follows no symlink', () => {
  const root = capFixture([[`debug/deps/app-${H1}`, 5], ['debug/incremental/a/x.bin', 5]]);
  const outside = mkdtempSync(join(tmpdir(), 'dilla-outside-'));
  writeFileSync(join(outside, 'keep'), Buffer.alloc(64 * 1024, 1));
  rmSync(join(root, 'target', 'debug', 'deps'), { recursive: true });
  symlinkSync(outside, join(root, 'target', 'debug', 'deps'));
  capTarget({ root, capBytes: 1, busy: () => false });
  assert.deepEqual(readdirSync(outside), ['keep']);
  // A symlinked target/debug changes nothing and says so.
  const root2 = capFixture([['ci-local/x', 5]]);
  symlinkSync(outside, join(root2, 'target', 'debug'));
  const r = capTarget({ root: root2, capBytes: 1, busy: () => false });
  assert.equal(r.skipped, 'symlink');
  assert.deepEqual(readdirSync(outside), ['keep']);
  for (const d of [root, root2, outside]) rmSync(d, { recursive: true, force: true });
});

test('a hard-linked file counts once', () => {
  const root = mkdtempSync(join(tmpdir(), 'dilla-cap-'));
  const deps = join(root, 'target', 'debug', 'deps');
  mkdirSync(deps, { recursive: true });
  writeFileSync(join(deps, `app-${H1}`), Buffer.alloc(1024 * 1024, 1));
  linkSync(join(deps, `app-${H1}`), join(root, 'target', 'debug', 'app'));
  const r = capTarget({ root, capBytes: 10 * 1024 * KIB, busy: () => false });
  assert.ok(r.before >= 1024 * KIB && r.before < 1.5 * 1024 * KIB, `counted ${r.before}`);
  rmSync(root, { recursive: true, force: true });
});

test('deleting one link of a shared file frees nothing until the last link goes', () => {
  const old = new Date(Date.now() - 1000 * 1000);
  const roots = [];
  const make = () => {
    const root = mkdtempSync(join(tmpdir(), 'dilla-cap-'));
    roots.push(root);
    const deps = join(root, 'target', 'debug', 'deps');
    mkdirSync(deps, { recursive: true });
    return { root, deps };
  };
  // 1 MiB shared by a and b, plus c of 64 KiB: the cap of 100 KiB is met only once both links of the shared file go.
  const one = make();
  writeFileSync(join(one.deps, 'a'), Buffer.alloc(1024 * 1024, 1));
  linkSync(join(one.deps, 'a'), join(one.deps, 'b'));
  writeFileSync(join(one.deps, 'c'), Buffer.alloc(64 * KIB, 1));
  utimesSync(join(one.deps, 'a'), old, old);
  const r = capTarget({ root: one.root, capBytes: 100 * KIB, busy: () => false });
  assert.deepEqual(readdirSync(one.deps), ['c']);
  assert.ok(r.after <= 100 * KIB && r.after > 0);
  // Removing the first link frees nothing, so the second must go too although the cap is far above the file's size.
  const two = make();
  writeFileSync(join(two.deps, 'a'), Buffer.alloc(1024 * 1024, 1));
  linkSync(join(two.deps, 'a'), join(two.deps, 'b'));
  utimesSync(join(two.deps, 'a'), old, old);
  capTarget({ root: two.root, capBytes: 512 * KIB, busy: () => false });
  assert.deepEqual(readdirSync(two.deps), []);
  for (const d of roots) rmSync(d, { recursive: true, force: true });
});

test('an invalid cap warns and uses 200', () => {
  const warnings = [];
  const warn = (m) => warnings.push(m);
  assert.equal(targetCapBytes({ DILLA_TARGET_CAP_GB: 'lots' }, warn), 200 * 2 ** 30);
  assert.equal(targetCapBytes({ DILLA_TARGET_CAP_GB: '-3' }, warn), 200 * 2 ** 30);
  assert.equal(warnings.length, 2);
  assert.equal(targetCapBytes({}, warn), 200 * 2 ** 30);
  assert.equal(targetCapBytes({ DILLA_TARGET_CAP_GB: '0' }, warn), 0);
  assert.equal(warnings.length, 2);
});
