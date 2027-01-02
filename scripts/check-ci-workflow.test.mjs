import { after, test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { createRequire, isBuiltin } from 'node:module';
import { tmpdir } from 'node:os';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { basename, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
// Every fixture lives under one per-process root that is removed on exit, so test runs never pile up in the temp dir.
const TEST_ROOT = mkdtempSync(join(tmpdir(), 'dilla-ci-run-'));
process.on('exit', () => rmSync(TEST_ROOT, { recursive: true, force: true }));
import { areasFor, BOT_AREA, BOT_SHARDS, FORCES, gateExpression, gpuiLinuxShards, JOB_GATES, reachableOutputs, WORKFLOWS } from './ci-areas.mjs';
import { checkIosUploads, checkSizeBudgetOverride, checkAndroidReleaseWorkflow, ANDROID_CERT_SHA256, checkMobileWorkflow, audioFigureProblems, BOT_HELPER_BUILD, botShardProblems, GO_POSTGRES_DSN, desktopAutomationSuiteProblems, checkStoreAuthCheckWorkflow, checkStoreSubmitWorkflow, STORE_SUBMIT_HAND_ENV, checkStoreCredentialsReach, ID_TOKEN_JOBS, ID_TOKEN_REQUIRED_JOBS, GPUI_SIGN_ASK_FEED, GPUI_SIGN_WATCHDOG, GPUI_SIGN_STORE_SUBMIT_IF, GPUI_WIN_ATTEST_SUBJECTS, GPUI_WIN_SUBJECTS_RUN, STORE_SUBMIT_TIMEOUT_MINUTES, MS_STORE_SECRET, MS_STORE_VARS, STORE_OIDC_AUDIENCE, STORE_SECRET_STEPS, checkDeployKey, checkSecretsReach, DESKTOP_RELEASE_JOBS, DESKTOP_PUBLISH_JOBS, GITHUB_KNOWN_HOSTS, checkDesktopGpuiSignWorkflow, checkPagesPushes, RELEASE_WORKFLOW_FILES, checkReleasesFeedWorkflow, METADATA_KEY_HOLDERS, PAGES_CLONE, PAGES_GIT_ENV, PAGES_PUSH, PAGES_PUSHERS, RELEASES_FEED_STEPS, GPUI_SIGN_STEPS, GPUI_SIGN_JOBS, GPUI_SIGN_NEEDS, GPUI_SIGN_ENVIRONMENTS, GPUI_SIGN_FIRST_ATTEMPT_JOBS, GPUI_SIGN_RERUN_JOBS, GPUI_SIGN_PUBLISH_IF, GPUI_SIGN_PUBLISH_RECHECK, GPUI_SIGN_PUBLISH_RECHECK_ENV, GPUI_SIGN_GATE_OUTPUTS, GPUI_SIGN_PUBLISH_JOB_KEYS, GPUI_SIGN_PUBLISH_STEP_KEYS, GPUI_SIGN_RUNS_ON, SAME_TREE_IF, DESKTOP_NODE_TESTS, GPUI_LINUX_IF, GPUI_SHARDS, GPUI_WITH_BOT, gpuiRootIf, checkDesktopGpuiReleaseWorkflow, GPUI_RELEASE_STEPS, aptPackages, GPUI_APT_SCRIPT_LINES, GPUI_APT_STEP_RUN, GPUI_RENDER_FONTS, GPUI_RENDER_FONT_LEFT_OUT, GPUI_MAC_PACKAGE_RUNS, GPUI_WIN_MSIX_STEPS, HDIUTIL_HELPER_LINES, checkDesktopGpuiWorkflow, checkActionPins, unpinned, ARTIFACT_MAJORS, checkSccache, SCCACHE_ACTION, SCCACHE_START, GPUI_PINNED_STEPS, checkRerunStarvedWorkflow, assertGoShards,checkGoModuleDownloads, checkReleaseWorkflow, checkServerWorkflow, REQUIRED_JOBS, goShardCommand, goShardMatrix, jobSteps, NON_RACE_STEP, raceGatedTests, RELEASE_ASSETS, OK_NEEDS_RULE, OK_NEEDS_STEP, GPUI_SHARE_FPS_END, GPUI_SHARE_FPS_LINES, GPUI_SHARE_FPS_60, GPUI_SHARE_FPS_30, GPUI_SHARE_FPS_COMMENT, GPUI_NIGHTLY_REPORT_IF, GPUI_NIGHTLY_REPORT_STEP } from './check-ci-workflow.mjs';
import { SIGN_BUILD_JOBS, SIGN_CANCEL_STEP, SIGN_STARVED_MARKER, SIGN_WATCHDOG_JOB } from './ci-rerun-starved.mjs';
import { conclusionOf, PASSING_RESULTS, resultsOfNeeds } from './ci-nightly-issue.mjs';
import { POSTGRES_ENV, SETS as GO_SHARD_SETS } from './go-shard.mjs';

// A plain step of GOOD's server-scripts job, the anchor tests insert steps before.
const NPM_TEST = '      - run: npm run test:bot-ops-check\n';
const SCRIPT_PATH = fileURLToPath(new URL('./check-ci-workflow.mjs', import.meta.url));
const REPO_ROOT = join(dirname(SCRIPT_PATH), '..');
const REAL_SERVER = readFileSync(join(REPO_ROOT, '.github', 'workflows', 'server.yml'), 'utf8');
// The one CI workflow the checker holds to REQUIRED_JOBS (desktop-gpui.yml has checks of its own).
const REAL_CI = REAL_SERVER;
const checkWorkflow = (root) => checkServerWorkflow(root);
const fileOfJob = () => 'server.yml';

const REAL_RELEASE = readFileSync(join(REPO_ROOT, '.github', 'workflows', 'server-release.yml'), 'utf8');

// An action as the workflows write it today, read from them, so an update of an action needs no edit in this file.
const REAL_WORKFLOWS = [REAL_SERVER, ...readdirSync(join(REPO_ROOT, '.github', 'workflows')).map((file) => readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8'))].join('\n');
/** `actions/checkout@<40 hex> # v7`, as a workflow's `uses:` holds it. */
const use = (action) => {
  const found = new RegExp(`uses: (${action}@[0-9a-f]{40} # v[\\d.]+)$`, 'm').exec(REAL_WORKFLOWS);
  assert.ok(found, `no workflow uses ${action}`);
  return found[1];
};
/** The same without the version: `actions/checkout@<40 hex>`. */
const pin = (action) => use(action).split(' ')[0];

test('CI refuses installing a browser: no test launches one', () => {
  for (const run of ['npx playwright install --with-deps chromium', 'npx playwright@1.66.1 install firefox', 'node node_modules/playwright/cli.js install chromium']) {
    const changed = GOOD.replace(NPM_TEST, `      - run: ${run}\n${NPM_TEST}`);
    assert.notEqual(changed, GOOD);
    assert.ok(checkWorkflow(fixture(changed)).some(problem => problem.includes('a browser install')), run);
    // The desktop workflow, where the step was until 2026-12-25: folded over two lines, as it was written there.
    const desktop = gpuiProblems((text) => text.replace('      - name: A null sound card', `      - name: A browser\n        run: >-\n          node scripts/retry-on.mjs --attempts 4\n          -- ${run}\n      - name: A null sound card`));
    assert.ok(desktop.some(problem => problem.includes('a browser install')), `desktop-gpui.yml: ${run}`);
  }
});

test('CI rejects removing the whole-run watcher or its completion barrier', () => {
  for (const name of ['ci-watchdog', 'server-work-complete']) {
    const changed = REAL_CI.replace(new RegExp(`^  ${name}:\\n[\\s\\S]*?(?=^  [a-z][\\w-]*:|$(?![\\s\\S]))`, 'm'), '');
    assert.notEqual(changed, REAL_CI);
    const problems = checkWorkflow(fixture(changed));
    assert.ok(problems.some(problem => problem.includes(`missing job "${name}"`)), problems.join('\n'));
  }
});

test('CI rejects an unsafe, delayed or unbounded whole-run watcher', () => {
  for (const [before, after] of [
    ["github.event.pull_request.head.repo.full_name == github.repository)", 'true)'],
    ['timeout-minutes: 90', 'timeout-minutes: 360'],
    ['persist-credentials: false', 'persist-credentials: true'],
    ['actions: write', 'actions: read'],
    ['actions: write', 'actions: write\n      contents: write'],
    ['  ci-watchdog:\n', '  ci-watchdog:\n    name: renamed-watcher\n'],
    ['persist-credentials: false', 'persist-credentials: false\n          repository: untrusted/fork'],
    ['GH_TOKEN: ${{ github.token }}', 'GH_TOKEN: ${{ secrets.PUBLISH_TOKEN }}'],
    ['  ci-watchdog:\n', '  ci-watchdog:\n    needs: [changes]\n'],
    ['run: python3 scripts/ci-watchdog.py', 'run: echo done'],
    // The workflow's own barrier: without docs it would finish before the docs job.
    ['CI_COMPLETION_JOBS: changes docs server-work-complete', 'CI_COMPLETION_JOBS: changes server-work-complete'],
    ['          CI_COMPLETION_JOBS: changes docs server-work-complete\n', ''],
  ]) {
    const changed = REAL_CI.replace(before, after);
    assert.notEqual(changed, REAL_CI, before);
    assert.ok(checkWorkflow(fixture(changed)).some(problem => problem.includes('unsafe watchdog')), before);
  }
});

test('CI rejects a completion barrier that misses jobs or waits for the watcher', () => {
  for (const changed of [
    REAL_CI.replace(/(  server-work-complete:\n    needs: \[)changes, /, '$1'),
    REAL_CI.replace(/(  server-work-complete:\n    needs: \[)/, '$1ci-watchdog, '),
    REAL_CI.replace(/(  server-work-complete:\n    needs: \[[^\]]*\]\n)    if: always\(\)\n/, '$1'),
    // A job of another workflow is no job of this run: waiting for it never ends.
    REAL_CI.replace(/(  server-work-complete:\n    needs: \[)/, '$1gpui-linux, '),
  ]) {
    assert.notEqual(changed, REAL_CI);
    assert.ok(checkWorkflow(fixture(changed)).some(problem => problem.includes('completion barrier')));
  }
});

test('CI accepts a skipped watcher only for fork pull requests', () => {
  const step = "      - if: needs.ci-watchdog.result == 'skipped' && (github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository)\n        run: exit 1\n";
  const changed = REAL_CI.replace(step, '');
  assert.notEqual(changed, REAL_CI);
  assert.ok(checkServerWorkflow(fixture(changed)).some(problem => problem.includes('skipped watcher') && problem.startsWith('server.yml')));
});


test('compiled helper recovery tests receive the same-commit helper and cannot silently skip', () => {
  const native = REAL_CI.split('\n  rust-native:\n')[1].split('\n  rust-wasi:\n')[0];
  const unit = REAL_CI.split('\n  go:\n')[1].split('\n  go-native:\n')[0];
  const go = REAL_CI.split('\n  go-native:\n')[1]?.split('\n  go-ds:\n')[0] ?? '';
  assert.ok(go, 'native integrations need a separate bounded job instead of consuming the unit job budget');
  assert.match(go, /timeout-minutes: 15/);
  assert.match(unit, /timeout-minutes: 30/);
  assert.doesNotMatch(unit, /DILLA_BOT_HELPER_INTEGRATION/);
  assert.match(native, /cargo build -p dilla-bot-core --release --locked/);
  assert.match(native, /name: dilla-bot-core\n\s+path: target\/release\/dilla-bot-core/);
  assert.match(go, /needs:.*rust-native/);
  assert.match(go, /name: dilla-bot-core\n\s+path: target\/release/);
  const run = jobSteps(go).find(step => step.some(line => line.includes('go test -race ./internal/bot/native ./cmd/dillabot')));
  assert.ok(run, 'the native adapter and production dependency tests must run with the compiled helper');
  assert.ok(run.some(line => line.includes("DILLA_BOT_HELPER_INTEGRATION: '1'")));
  assert.ok(run.some(line => line.includes("DILLA_CONTROL_E2E: '1'")));
  assert.ok(run.some(line => line.includes('DILLA_BOT_HELPER_BIN: ${{ github.workspace }}/target/release/dilla-bot-core')));
  assert.ok(run.some(line => line.includes('./internal/bot/music/persistence')), 'encrypted queue upgrades must run against the compiled helper');
  const steps = jobSteps(go);
  const fixtureBuild = steps.findIndex(step => step.some(line => line.includes('cargo test -p dilla-core --test native_bot_group_peer_fixture --no-run --locked')));
  const integration = steps.findIndex(step => step.some(line => line.includes('go test -race ./internal/bot/native ./cmd/dillabot')));
  // No Go test of this job needs node_modules (the web client the control tests once bundled is gone).
  assert.equal(steps.findIndex(step => step.some(line => line.includes('run: npm ci'))), -1);
  const botRelease = REAL_RELEASE.split('\n  bot-release:\n')[1].split(/^  \S/m)[0];
  assert.doesNotMatch(botRelease, /DILLA_CONTROL_E2E|run: npm ci/);
  assert.ok(fixtureBuild >= 0 && fixtureBuild < integration, 'compile the Rust peer before the integration test starts its bounded readiness wait');
});

test('workflow steps execute only commit-pinned GitHub actions', () => {
  for (const workflow of [REAL_CI, REAL_RELEASE]) {
    for (const match of workflow.matchAll(/^\s*-?\s*uses:\s*(\S+)/gm)) {
      // The one other author is the Rust jobs' compiler cache, by commit (CI speed plan, Task 3); release.yml has none.
      assert.match(match[1], /^(?:actions\/[\w-]+(?:\/[\w-]+)?|mozilla-actions\/sccache-action)@[0-9a-f]{40}$/);
    }
  }
});

test('the release workflow builds no web client', () => {
  assert.doesNotMatch(REAL_RELEASE, /^  web-build:/m);
});

test('the CI checker rejects a third-party action even when pinned', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(
    use('actions/checkout'),
    'taiki-e/install-action@1168f6810a3cb30a3514bf5756a3b7f0422c6df8 # v2',
  )));
  assert.ok(problems.some((problem) => problem.includes('GitHub-owned action')), problems.join('\n'));
});

test('the CI checker rejects a movable GitHub action tag', () => {
  const problems = pinProblems({ 'server.yml': (t) => t.replace(use('actions/checkout'), 'actions/checkout@v7') });
  assertReported(problems, 'actions/checkout@v7 must be pinned to a full 40-digit commit');
});

/** The problems checkActionPins finds in the real workflows with `edits` ({ file: text => text }) applied. */
const pinProblems = (edits) => checkActionPins(workflowsRoot(edits));
/** Edits that write `to` for every real use of `action`, in every workflow that has one. */
const everyWorkflow = (action, to) => Object.fromEntries(readdirSync(join(REPO_ROOT, '.github', 'workflows'))
  .map((file) => [file, new RegExp(`${action}@[0-9a-f]{40} # v[\\d.]+$`, 'gm')])
  .filter(([file, re]) => re.test(readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8')))
  .map(([file, re]) => [file, (text) => text.replace(re, to)]));
/** Every check the command line runs, on the real tree with the workflows of `edits` changed: its exit code and its problems. */
function cliProblems(edits) {
  const run = spawnSync('node', [SCRIPT_PATH, releaseRoot(Object.fromEntries(Object.entries(edits).map(([file, edit]) => [`.github/workflows/${file}`, edit])))], { encoding: 'utf8' });
  return run.stderr.trim().split('\n').filter(Boolean);
}

test('an update of an action in all its places passes every check: no check holds a commit', () => {
  assert.deepEqual(checkActionPins(REPO_ROOT), []);
  // releaseRoot holds the workflows and not the rest of the tree, so compare with what the unedited workflows report there.
  const before = cliProblems({});
  const actions = [...new Set([...REAL_WORKFLOWS.matchAll(/uses: ([\w./-]+)@/g)].map((m) => m[1]))];
  assert.ok(actions.includes('actions/checkout') && actions.includes(SCCACHE_ACTION));
  // The whole version stays the same major for the artifact pair (ARTIFACT_MAJORS); every other action moves a major too.
  const edits = {};
  for (const action of actions) {
    const version = action in ARTIFACT_MAJORS ? `v${ARTIFACT_MAJORS[action]}.8.9` : 'v99.8.9';
    // One repository's actions (actions/cache and actions/cache/restore) move to one commit.
    const commit = createHash('sha1').update(action.split('/').slice(0, 2).join('/')).digest('hex');
    for (const [file, edit] of Object.entries(everyWorkflow(action, `${action}@${commit} # ${version}`))) {
      const first = edits[file] ?? ((text) => text);
      edits[file] = (text) => edit(first(text));
    }
  }
  assert.deepEqual(cliProblems(edits), before);
});

test('an update of an action in one of its places only is reported, with both files and what to do', () => {
  const other = `actions/setup-node@${'a'.repeat(40)} # v7`;
  const problems = pinProblems({ 'store-submit.yml': (t) => t.replace(use('actions/setup-node'), other) });
  assert.equal(problems.length, 1, problems.join('\n'));
  assert.match(problems[0], /^actions\/setup-node is pinned to 2 commits: /);
  assert.match(problems[0], new RegExp(`${'a'.repeat(40)} \\(store-submit\\.yml:\\d+\\)`));
  assert.match(problems[0], new RegExp(`${pin('actions/setup-node').split('@')[1]} \\([^)]*server\\.yml:\\d+`));
  assert.match(problems[0], /one action has one commit everywhere: write the newer commit and its version in every place, in the same change/);
  // One repository is one action: its sub-actions move together.
  assertReported(pinProblems({ 'desktop-gpui.yml': (t) => t.replace(pin('actions/cache/restore'), `actions/cache/restore@${'a'.repeat(40)}`) }), 'actions/cache is pinned to 2 commits');
});

test('a tag, a branch, a short commit or no version at all is reported, in every workflow', () => {
  for (const file of readdirSync(join(REPO_ROOT, '.github', 'workflows'))) {
    const text = readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8');
    if (!text.includes(use('actions/checkout'))) continue;
    for (const ref of ['v7', 'main', pin('actions/checkout').split('@')[1].slice(0, 12), `${'A'.repeat(40)}`, `${'a'.repeat(41)}`]) {
      assertReported(pinProblems({ [file]: (t) => t.replace(use('actions/checkout'), `actions/checkout@${ref} # v7`) }), `actions/checkout@${ref} must be pinned to a full 40-digit commit`, file);
    }
    for (const comment of ['', ' # 7', ' # latest', ' # v', ' # v7 or so', '  #v7']) {
      assertReported(pinProblems({ [file]: (t) => t.replace(use('actions/checkout'), `${pin('actions/checkout')}${comment}`) }), `actions/checkout must name its version behind the commit`, `${file}${comment}`);
    }
  }
});

test('the pin rule reads composite actions and .yaml files, exempts local actions, and reports a uses: it cannot read', () => {
  const composite = (uses) => `name: x\nruns:\n  using: composite\n  steps:\n    - uses: ${uses}\n`;
  const withFile = (path, text) => {
    const root = workflowsRoot();
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
    return checkActionPins(root);
  };
  assertReported(withFile('.github/actions/x/action.yml', composite('actions/checkout@v7')), 'actions/x/action.yml:5: actions/checkout@v7 must be pinned');
  assertReported(withFile('.github/workflows/x.yaml', 'jobs:\n  x:\n    uses: o/r/.github/workflows/w.yml@main\n'), 'x.yaml:3: o/r/.github/workflows/w.yml@main must be pinned');
  // A local action is a file of the same commit: there is nothing to pin.
  assert.deepEqual(withFile('.github/actions/x/action.yml', composite('./.github/actions/y')), []);
  // An action no other file uses is held to the same rule, whoever owns it.
  assertReported(withFile('.github/actions/x/action.yml', composite('docker://alpine:3')), 'docker://alpine:3 must be pinned');
  // Spellings the line reader does not see are refused, not skipped.
  for (const step of ['- { uses: actions/checkout@v7 }', '- "uses": actions/checkout@v7', '- uses : actions/checkout@v7', '- uses: >-\n        actions/checkout@v7']) {
    const problems = withFile('.github/workflows/x.yml', `jobs:\n  x:\n    steps:\n      ${step}\n`);
    assert.ok(problems.some((p) => p.startsWith('x.yml')), `${step}: ${problems.join('\n')}`);
  }
  assertReported(withFile('.github/workflows/x.yml', 'a: b: c\n'), 'x.yml: invalid YAML');
  // What the parser gives back more often than it is written: an aliased step.
  assertReported(withFile('.github/workflows/x.yml', `jobs:\n  x:\n    steps: &s\n      - uses: ${use('actions/checkout')}\n  y:\n    steps: *s\n`), 'x.yml: a "uses:" is repeated by a YAML alias');
});

test('the pin rule takes an action from the YAML, not from a text that only looks like one', () => {
  const block = (style, uses) => `jobs:\n  x:\n    steps:\n      - run: ${style}\n          cat > w.yml <<'E'\n          - uses: ${uses}\n          uses: ${uses}\n          E\n        env:\n          NOTE: "uses: ${uses}"\n      # - uses: ${uses}\n`;
  const x = (text) => {
    const root = workflowsRoot();
    writeFileSync(join(root, '.github', 'workflows', 'x.yml'), text);
    return checkActionPins(root);
  };
  for (const style of ['|', '|-', '>', '>-']) {
    for (const uses of ['actions/checkout@v7', `actions/checkout@${'a'.repeat(40)} # v7`]) assert.deepEqual(x(block(style, uses)), [], `${style} ${uses}`);
  }
  // The step behind such a text is read, on its own line.
  assertReported(x(`${block('|', 'actions/checkout@v6')}      - uses: actions/checkout@v7\n`), 'x.yml:12: actions/checkout@v7 must be pinned');
  // A text does not hide the same action written in a way the check cannot read.
  assertReported(x(`${block('|', 'actions/checkout@v7')}      - { uses: actions/checkout@v7 }\n`), 'x.yml:12: "uses: actions/checkout@v7" is written in a way this check cannot read');
});

test('unpinned takes out the commit and its version, and nothing else', () => {
  const sha = 'a'.repeat(40);
  assert.equal(unpinned(`- uses: actions/checkout@${sha} # v7.0.1\n  with:`), '- uses: actions/checkout@<commit>\n  with:');
  assert.equal(unpinned(JSON.stringify({ uses: `actions/checkout@${sha}`, run: 'x' })), '{"uses":"actions/checkout@<commit>","run":"x"}');
  for (const text of ['uses: actions/checkout@v7', `uses: actions/checkout@${'a'.repeat(39)}`, `uses: actions/checkout@${'a'.repeat(41)}`, `run: git checkout ${sha}`, `sha256: ${sha}`]) assert.equal(unpinned(text), text);
  assert.notEqual(unpinned(`uses: actions/checkout@${sha} # v7 || x`), 'uses: actions/checkout@<commit>');
});

test('a pinned step changed in any other way than its commit is still reported', () => {
  const node = `      - uses: ${use('actions/setup-node')}\n        with:\n          node-version-file: .nvmrc\n`;
  for (const [from, to] of [[use('actions/setup-node'), `actions/setup-go@${'a'.repeat(40)} # v7`], [use('actions/setup-node'), 'actions/setup-node@v7'], ['.nvmrc', '.nvmrc-x']]) {
    assertReported(gpuiProblems((t) => t.replaceAll(node, node.replace(from, to))), 'the node step must be exactly (job gpui)', to);
  }
  const checkout = `      - uses: ${use('actions/checkout')}\n        with:\n          fetch-depth: 0\n`;
  assertReported(gpuiProblems((t) => mustChange(t, checkout, checkout.replace('fetch-depth: 0', 'fetch-depth: 1'))), 'the changes job must be exactly');
  assertReported(gpuiProblems((t) => mustChange(t, checkout, checkout.replace('actions/checkout@', 'actions/checkout-x@'))), 'the changes job must be exactly');
  const watcher = /  ci-watchdog:\n[\s\S]*?(?=\n  [a-z-]+:\n)/.exec(REAL_CI)[0];
  assert.ok(watcher.includes(use('actions/checkout')));
  assertReported(checkWorkflow(fixture(GOOD.replace(watcher, watcher.replace(use('actions/checkout'), use('actions/setup-node'))))), 'unsafe watchdog');
  assertReported(gpuiSignProblems(inJob('starved-watchdog', pin('actions/checkout'), 'actions/checkout@v7')), 'job "starved-watchdog" must be exactly');
});

test('the CI checker rejects a flow-style action step', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(
    NPM_TEST,
    '      - { name: unsafe, uses: taiki-e/install-action@1168f6810a3cb30a3514bf5756a3b7f0422c6df8 }\n' + NPM_TEST,
  )));
  assert.ok(problems.some((problem) => problem.includes('flow-style action')), problems.join('\n'));
});

test('Rust CI and release setup use the pinned rustup toolchain without third-party helper actions', () => {
  const toolchain = readFileSync(join(REPO_ROOT, 'rust-toolchain.toml'), 'utf8');
  // A whole release, never a moving name like "stable"; any release, so a toolchain bump needs no edit here.
  assert.match(toolchain, /^channel = "\d+\.\d+\.\d+"$/m);
  for (const workflow of [REAL_CI, REAL_RELEASE]) {
    assert.doesNotMatch(workflow, /uses:\s*(?:dtolnay\/rust-toolchain|Swatinem\/rust-cache)@/);
    assert.match(workflow, /- run: rustup show active-toolchain/);
  }
});

// The go job's test step: a shard of every package but internal/ds and internal/api, which go-ds and go-api run.
const GO_TEST = goShardCommand('go');

const GOOD_BASE = `name: ci-fixture
on:
  push:
    branches: [main]
  pull_request:
permissions:
  contents: read
concurrency:
  group: \${{ github.workflow }}-\${{ github.event_name }}-\${{ github.ref }}
  cancel-in-progress: \${{ github.event_name != 'push' }}
env:
  CARGO_TERM_COLOR: always
jobs:
  server-scripts:
    runs-on: ubuntu-latest
    steps:
      - run: npm ci
      - run: npm run test:bot-ops-check
      - run: npm run check:bot-ops
      - run: npm run test:socket-routes-check
      - run: npm run check:socket-routes
      - run: npm run test:install
      - run: bash deploy/install_bot_test.sh
      - run: npm run check:desktop-auth
      - run: npm run test:desktop-auth
      - run: npm test -w @dilla/protocol-vectors
      - name: vectors are up to date
        run: |
          npm run vectors
          git diff --exit-code -- protocol/vectors
          test -z "$(git status --porcelain -- protocol/vectors)"
      - uses: ${use('actions/cache')}
        if: needs.changes.outputs.text != 'false'
        with:
          path: \${{ runner.temp }}/ucd
          key: ucd-\${{ hashFiles('scripts/gen-profile-text-tables.mjs') }}
      - name: profile-text tables are current
        if: needs.changes.outputs.text != 'false'
        run: node scripts/gen-profile-text-tables.mjs --download --check "$RUNNER_TEMP/ucd"
  rust-native:
    runs-on: ubuntu-latest
    steps:
      - if: needs.changes.outputs.shared != 'false'
        run: cargo fmt --all --check
      - if: needs.changes.outputs.shared != 'false'
        run: cargo clippy --workspace --exclude dilla-desktop --exclude dilla-media --exclude dilla-call-session --exclude dilla-desktop-ui --exclude dilla-parity --exclude dilla-client --all-targets --all-features --locked -- -D warnings
      - if: needs.changes.outputs.shared != 'false'
        run: |
          sudo prlimit --pid "$$" --memlock=268435456:268435456
          cargo test --workspace --exclude dilla-desktop --exclude dilla-media --exclude dilla-call-session --exclude dilla-desktop-ui --exclude dilla-parity --exclude dilla-client --all-features --locked
      - run: cargo build -p dilla-testkit --release --locked
      - run: bash scripts/check-glibc-max.sh 2.39 target/release/dilla-bot-core target/release/dilla-testkit
      - uses: ${use('actions/upload-artifact')}
        with:
          name: dilla-testkit
          path: target/release/dilla-testkit
          if-no-files-found: error
  rust-wasi:
    runs-on: ubuntu-latest
    steps:
      - run: cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked
      - uses: ${use('actions/upload-artifact')}
        with:
          name: dilla-core-wasi
          path: target/wasm32-wasip1/release/dilla_core_wasi.wasm
          if-no-files-found: error
  vectors:
    runs-on: ubuntu-latest
    steps:
      - run: npm run vectors
      - run: git diff --exit-code -- protocol/vectors
      - run: cargo run -p dilla-testkit --bin dilla-testkit --locked -- vectors
  deny:
    runs-on: ubuntu-latest
    steps:
      - run: bash scripts/install-ci-tool.sh cargo-deny
      - run: cargo deny --all-features check advisories bans licenses sources
  go:
    name: go-\${{ matrix.shard }}
    runs-on: ubuntu-latest
    timeout-minutes: 30
    needs: [rust-wasi]
${goShardMatrix('go')}    steps:
      - uses: ${use('actions/download-artifact')}
        with:
          name: dilla-core-wasi
          path: internal/mlswasi/testdata
      - run: ${GO_TEST}
        env:
          GORACE: halt_on_error=1

  go-checks:
    runs-on: ubuntu-latest
    timeout-minutes: 20
    needs: [rust-wasi]
    steps:
      - uses: ${use('actions/download-artifact')}
        with:
          name: dilla-core-wasi
          path: internal/mlswasi/testdata
      - run: go mod verify
      - run: roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && go vet $roots
      - run: CGO_ENABLED=0 go build -tags dillapins ./internal/deps
      - run: go test -race github.com/pion/turn/v5/internal/allocation -run '^TestAddPermissionPublishesInitializedTimer$' -count=20
      - run: go test -tags dilla_testhost ./cmd/dilla-testhost/...
      - run: ${NON_RACE_STEP}
      - run: CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' ./cmd/dillad
      - run: DILLA_TEST_DILLAD="$PWD/dillad" bash deploy/install_test.sh

  go-native:
    runs-on: ubuntu-latest
    timeout-minutes: 15
    needs: [rust-wasi, rust-native]
    steps:
      - run: cargo test -p dilla-core --test native_bot_group_peer_fixture --no-run --locked
      - run: go test -race ./internal/bot/native ./cmd/dillabot
        env:
          DILLA_BOT_HELPER_INTEGRATION: '1'
          DILLA_BOT_HELPER_BIN: \${{ github.workspace }}/target/release/dilla-bot-core

  go-ds:
    name: go-ds-\${{ matrix.shard }}
    runs-on: ubuntu-latest
    timeout-minutes: 50
    needs: [rust-wasi]
${goShardMatrix('go-ds')}    steps:
      - uses: ${use('actions/download-artifact')}
        with:
          name: dilla-core-wasi
          path: internal/mlswasi/testdata
      - run: ${goShardCommand('go-ds')}

  go-api:
    name: go-api-\${{ matrix.shard }}
    runs-on: ubuntu-latest
    timeout-minutes: 50
    needs: [rust-wasi]
${goShardMatrix('go-api')}    steps:
      - uses: ${use('actions/download-artifact')}
        with:
          name: dilla-core-wasi
          path: internal/mlswasi/testdata
      - run: ${goShardCommand('go-api')}

  go-harness:
    name: go-harness-\${{ matrix.shard }}
    runs-on: ubuntu-latest
    timeout-minutes: 35
    needs: [rust-wasi, rust-native]
${goShardMatrix('go-harness')}    steps:
      - uses: ${use('actions/download-artifact')}
        with:
          name: dilla-core-wasi
          path: internal/mlswasi/testdata
      - uses: ${use('actions/download-artifact')}
        with:
          name: dilla-testkit
          path: artifacts
      - run: ${goShardCommand('go-harness')}
        env:
          DILLA_TESTKIT: \${{ github.workspace }}/artifacts/dilla-testkit
          DILLA_TESTKIT_REQUIRED: '1'

  go-fts5-arm64:
    runs-on: ubuntu-24.04-arm
    steps:
      - run: go test ./internal/store/sqlite/...

  go-lint:
    runs-on: ubuntu-latest
    steps:
      - run: bash scripts/install-ci-tool.sh golangci-lint
      - run: roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && golangci-lint run $roots

  go-vuln:
    runs-on: ubuntu-latest
    steps:
      - run: roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && go run golang.org/x/vuln/cmd/govulncheck@v1.8.0 $roots
      - run: go run golang.org/x/vuln/cmd/govulncheck@v1.8.0 -scan package -tags dillapins ./internal/deps

  go-sqlc:
    runs-on: ubuntu-latest
    steps:
      - run: bash scripts/install-ci-tool.sh sqlc
      - run: sqlc diff
      - run: git diff --exit-code

  go-postgres:
    name: go-postgres-\${{ matrix.shard }}
    runs-on: ubuntu-latest
    needs: [rust-wasi]
${goShardMatrix('go-postgres')}    services:
      postgres:
        image: postgres:18.6-alpine3.24
        env:
          POSTGRES_INITDB_ARGS: --locale-provider=builtin --builtin-locale=C.UTF-8
    steps:
      - run: ${BOT_HELPER_BUILD}
      - run: ${goShardCommand('go-postgres')}
        env:
          DILLA_TEST_PG: postgres://dilla:dilla@127.0.0.1:5432/dilla?sslmode=disable

  go-release:
    runs-on: ubuntu-latest
    steps:
      - run: CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -o dist/dillad-linux-amd64 ./cmd/dillad
      - name: No dillad is a dilla_unsafe_test build
        run: |
          test "$(go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -c 'build[[:space:]]CGO_ENABLED=0')" -eq 2
          if go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -q dilla_unsafe_test; then echo "a dillad was built with the dilla_unsafe_test tag"; exit 1; fi
          if go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -q dilla_testhost; then echo "a dillad was built with the dilla_testhost tag"; exit 1; fi
      - uses: ${use('actions/upload-artifact')}
        with:
          name: dillad-binaries
          path: dist/
          if-no-files-found: error

`;

// The shape each CI workflow gives the change filter: a `changes` job, server's `docs` job that always runs, and every
// other job gated on `changes` as JOB_GATES[workflow] says (its own needs merged in).
const CHANGES_JOB = `  changes:
    runs-on: ubuntu-latest
    outputs:
      server: \${{ steps.areas.outputs.server }}
      shared: \${{ steps.areas.outputs.shared }}
      desktop: \${{ steps.areas.outputs.desktop }}
      mobile: \${{ steps.areas.outputs.mobile }}
      phone-engine: \${{ steps.areas.outputs.phone-engine }}
      server-contract: \${{ steps.areas.outputs.server-contract }}
      text: \${{ steps.areas.outputs.text }}
      lock: \${{ steps.areas.outputs.lock }}
      code: \${{ steps.areas.outputs.code }}
    steps:
      - uses: ${use('actions/checkout')}
        with:
          fetch-depth: 0
      - id: areas
        run: node scripts/ci-areas.mjs
        env:
          EVENT_NAME: \${{ github.event_name }}
          BASE_SHA: \${{ github.event.pull_request.base.sha }}
`;
const DOCS_JOB = `  docs:
    runs-on: ubuntu-latest
    steps:
      - run: npm run test:docs-check
      - run: npm run test:brief-check
      - run: npm run test:copy-check
      - run: npm run check:docs
      - run: npm run check:brief
      - run: npm run check:copy
      - run: npm run check:docs-shots
      - run: npm run check:private-refs
      - run: npm run check:ci
      - run: npm run test:ci-check
`;

const OK_JOB = (workflow, jobs) => `  ${WORKFLOWS[workflow].ok}:
    needs: [${jobs.join(', ')}]
    if: always()
    runs-on: ubuntu-latest
    steps:
      - name: ${OK_NEEDS_STEP.name}
        env:
          NEEDS: \${{ toJSON(needs) }}
        run: ${OK_NEEDS_STEP.run}
      - if: needs.ci-watchdog.result == 'skipped' && (github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository)
        run: exit 1
      - run: echo ok
`;

/**
 * GOOD_BASE's jobs as server.yml carries them (REQUIRED_JOBS.server), with its real watcher, the changes and docs jobs,
 * its gates, its barrier and its ok job.
 */
function withChanges(text) {
  const header = text.slice(0, text.indexOf('jobs:\n') + 'jobs:\n'.length);
  const blocks = new Map();
  let current = null;
  for (const line of text.slice(header.length).split('\n')) {
    const key = /^ {2}([A-Za-z0-9_-]+):\s*$/.exec(line);
    if (key) { current = key[1]; blocks.set(current, []); }
    if (current !== null) blocks.get(current).push(line);
  }
  const workflow = 'server';
  const own = REQUIRED_JOBS[workflow];
  const watcher = /^  ci-watchdog:\n[\s\S]*?(?=^  changes:)/m.exec(REAL_SERVER)[0];
  const out = [];
  for (const [name, lines] of blocks) {
    if (!own.includes(name)) continue;
    const body = [...lines];
    const needsAt = body.findIndex((line) => /^ {4}needs: \[.*\]$/.test(line));
    const needs = needsAt < 0 ? [] : /^ {4}needs: \[(.*)\]$/.exec(body[needsAt])[1].split(',').map((s) => s.trim());
    if (needsAt >= 0) body.splice(needsAt, 1);
    if (name in JOB_GATES[workflow]) body.splice(1, 0, `    needs: [${['changes', ...needs].join(', ')}]`, `    if: ${gateExpression(workflow, name)}`);
    else if (needs.length) body.splice(1, 0, `    needs: [${needs.join(', ')}]`);
    out.push(...body);
  }
  const jobs = ['ci-watchdog', 'changes', 'docs', ...[...blocks.keys()].filter((name) => own.includes(name))];
  const barrier = `  ${workflow}-work-complete:
    needs: [${jobs.filter(name => name !== 'ci-watchdog').join(', ')}]
    if: always()
    runs-on: ubuntu-latest
    timeout-minutes: 2
    steps:
      - run: echo "All CI work reached a terminal result"
`;
  const named = header.replace('name: ci-fixture', `name: ${WORKFLOWS[workflow].name}`);
  return `${named}${watcher}${CHANGES_JOB}${DOCS_JOB}${out.join('\n')}\n${barrier}${OK_JOB(workflow, [...jobs, `${workflow}-work-complete`])}`;
}

const GOOD = withChanges(GOOD_BASE);
// The race-gated Go tests of the repository (ruling I8), as GOOD's non-race step names them.
const GATED = [
  ['cmd/dilla-loadrig', 'TestALoopbackCellDecryptsEverything'],
  ['cmd/dilla-mediabot', 'TestTwoBotsDecryptEachOtherThroughTheSFU'],
  ['internal/media', 'TestGoPublisherToGoSubscriberDecryptsThroughTheSFU'],
  ['internal/sfu', 'TestTheSFUOfferCarriesOnlyTheDillaCodecs'],
  ['internal/sfu', 'TestPromotionAddsTheVideoSourcesAndDemotionRemovesThem'],
  ['internal/api', 'TestSocketRequestCostsNoMoreThanHTTP'],
];

function gatedTest(name) {
  return `package x\n\nimport "testing"\n\nfunc ${name}(t *testing.T) {\n\tif raceEnabled {\n\t\tt.Skip("upstream livekit-server data race in updateRidsFromSDP; runs in the non-race step")\n\t}\n}\n`;
}

// internal/api's tests with a Postgres leg, as go-postgres finds them: a helper that reads DILLA_TEST_PG and a test that
// calls it. Every fixture root has both, as the real package does.
const ENGINES_GO = 'package api_test\n\nfunc engines(t *testing.T) []string {\n\tif os.Getenv("DILLA_TEST_PG") == "" {\n\t\treturn []string{"sqlite"}\n\t}\n\treturn []string{"sqlite", "postgres"}\n}\n';
const ON_BOTH_GO = 'package api_test\n\nfunc TestOnBothEngines(t *testing.T) {\n\tfor range engines(t) {\n\t}\n}\n';

// A repository root holding server.yml (body) and, as Go test files, the race-gated tests in `gated` and internal/api's
// two-engine helper and test.
function fixture(body, gated = GATED) {
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-ci-'));
  mkdirSync(join(dir, '.github', 'workflows'), { recursive: true });
  writeFileSync(join(dir, '.github', 'workflows', 'server.yml'), body);
  // The CLI also checks server-release.yml.
  writeFileSync(join(dir, '.github', 'workflows', 'server-release.yml'), REAL_RELEASE);
  // ... and the other workflows the CLI checks.
  releaseRoots.push(dir);
  for (const file of RELEASE_FILES.filter(path => !path.startsWith('.github/') || /ci-rerun-starved\.yml$|store-auth-check\.yml$|store-submit\.yml$|desktop-gpui\.yml$|mobile\.yml$|android-release\.yml$|desktop-(?:release|sign)\.yml$|releases-feed\.yml$|github-known-hosts$/.test(path))) {
    mkdirSync(dirname(join(dir, file)), { recursive: true });
    writeFileSync(join(dir, file), readFileSync(join(REPO_ROOT, file), 'utf8'));
  }
  for (const [pkg, name] of gated) {
    mkdirSync(join(dir, pkg), { recursive: true });
    writeFileSync(join(dir, pkg, `${name}_test.go`), gatedTest(name));
  }
  mkdirSync(join(dir, 'internal', 'api'), { recursive: true });
  writeFileSync(join(dir, 'internal', 'api', 'engines_test.go'), ENGINES_GO);
  writeFileSync(join(dir, 'internal', 'api', 'on_both_test.go'), ON_BOTH_GO);
  return dir;
}

test('the real workflow passes every rule', () => {
  const root = join(dirname(fileURLToPath(import.meta.url)), '..');
  assert.deepEqual(checkWorkflow(root), []);
});

test('a well-formed workflow passes', () => {
  assert.deepEqual(checkWorkflow(fixture(GOOD)), []);
});

test('a missing job is reported by name', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(/  deny:[\s\S]*$/, '')));
  assert.ok(problems.some((p) => p.includes('deny')), problems.join('\n'));
});

test('|| true is reported with its line number', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('run: npm run test:bot-ops-check\n', 'run: npm run test:bot-ops-check || true\n')));
  assert.ok(problems.some((p) => /\|\| true/.test(p)), problems.join('\n'));
});

test('continue-on-error is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('  deny:\n', '  deny:\n    continue-on-error: true\n')));
  assert.ok(problems.some((p) => p.includes('continue-on-error')), problems.join('\n'));
});

test('if: always() is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(NPM_TEST, '      - if: always()\n        run: npm run test:bot-ops-check\n')));
  assert.ok(problems.some((p) => p.includes('always()')), problems.join('\n'));
});

// Fix round 1, finding 1 (important): the explicit-expression spelling `if: ${{ always() }}` is just
// as valid as `if: always()` and just as capable of making a job non-blocking, so the R22 gate must
// catch it too.
test('if: ${{ always() }} is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace(NPM_TEST, '      - if: ${{ always() }}\n        run: npm run test:bot-ops-check\n')),
  );
  assert.ok(problems.some((p) => p.includes('always()')), problems.join('\n'));
});

test('a job that lost a required step is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace("      - if: needs.changes.outputs.shared != 'false'\n        run: cargo fmt --all --check\n", '')));
  assert.ok(problems.some((p) => p.includes('cargo fmt')), problems.join('\n'));
});

test('a missing concurrency block is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(/concurrency:[\s\S]*?cancel-in-progress: .*\n/, '')));
  assert.ok(problems.some((p) => p.includes('concurrency')), problems.join('\n'));
});

test('commit-specific concurrency groups cannot leave obsolete pull-request runs alive', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('group: ${{ github.workflow }}-${{ github.event_name }}-${{ github.ref }}', 'group: ${{ github.workflow }}-${{ github.event_name }}-${{ github.ref }}-${{ github.sha }}')));
  assert.ok(problems.some((p) => p.includes('concurrency group')), problems.join('\n'));
});

// A release gate counts main's push runs (server: the whole run; desktop: its Bot jobs), so the next merge must not cancel
// one that has started. In one group with no cancelling, GitHub runs one at a time and keeps one more waiting.
test('a_push_to_main_never_cancels_the_main_run_a_release_gate_may_be_counting', () => {
  for (const [file, check] of [['server.yml', checkServerWorkflow], ['desktop-gpui.yml', checkDesktopGpuiWorkflow], ['mobile.yml', checkMobileWorkflow]]) {
    const real = readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8');
    assert.equal(yaml.load(real).concurrency['cancel-in-progress'], "${{ github.event_name != 'push' }}", file);
    for (const [what, to] of [
      ['every new run cancels', 'cancel-in-progress: true'], ['no run cancels, a superseded pull-request run included', 'cancel-in-progress: false'],
      ['the wrong way round', "cancel-in-progress: ${{ github.event_name == 'push' }}"], ['no setting', '# no cancel'],
    ]) {
      const root = workflowsRoot({ [file]: (text) => mustChange(text, "cancel-in-progress: ${{ github.event_name != 'push' }}", to) });
      assertReported(check(root), 'a push to main waits for the one before it', `${file}: ${what}`);
      rmSync(root, { recursive: true, force: true });
    }
  }
});

// The workflow-level rule is worth nothing if one job cancels by itself, or if a second key changes how runs wait.
test('no_job_of_the_ci_workflows_has_a_concurrency_group_of_its_own', () => {
  const block = "    concurrency: { group: 'x-${{ github.ref }}', cancel-in-progress: true }\n";
  for (const [file, check, jobs] of [
    ['server.yml', checkServerWorkflow, ['rust-native', 'go', 'server-ok']], ['desktop-gpui.yml', checkDesktopGpuiWorkflow, ['gpui-linux', 'gpui', 'desktop-gpui-ok']],
    ['mobile.yml', checkMobileWorkflow, ['changes', 'mobile-ok']],
  ]) {
    for (const job of jobs) {
      const root = workflowsRoot({ [file]: (text) => mustChange(text, `\n  ${job}:\n`, `\n  ${job}:\n${block}`) });
      assertReported(check(root), `job "${job}" has a concurrency block`, file);
    }
    const queued = workflowsRoot({ [file]: (text) => mustChange(text, '\nconcurrency:\n', '\nconcurrency:\n  queue: max\n') });
    assertReported(check(queued), 'the workflow-level concurrency block may hold only group and cancel-in-progress', file);
  }
});

test('a concurrency group without the event name lets a scheduled run and a push to main cancel each other', () => {
  const group = 'group: ${{ github.workflow }}-${{ github.event_name }}-${{ github.ref }}';
  const bare = 'group: ${{ github.workflow }}-${{ github.ref }}';
  const changed = GOOD.replace(group, bare);
  assert.notEqual(changed, GOOD);
  assert.ok(checkServerWorkflow(fixture(changed)).some((p) => p.startsWith('server.yml') && p.includes('concurrency group')));
});

test('server.yml runs on no schedule, and its watcher takes no schedule clause', () => {
  const clause = "github.event_name == 'schedule' || ";
  const schedule = "  schedule:\n    - cron: '17 2 * * *'\n";
  assert.ok(checkServerWorkflow(fixture(GOOD.replace('  pull_request:\n', '  pull_request:\n' + schedule))).some((p) => p.startsWith('server.yml') && p.includes('must trigger')));
  assert.ok(checkServerWorkflow(fixture(GOOD.replace("|| (github.event_name == 'pull_request' && github.event.pull_request.head.repo", "|| " + clause + "(github.event_name == 'pull_request' && github.event.pull_request.head.repo"))).some((p) => p.includes('unsafe watchdog')));
});

test('a workflow token without read-only permissions is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('permissions:\n  contents: read\n', '')));
  assert.ok(problems.some((p) => p.includes('permissions: contents: read')), problems.join('\n'));
});

test('a workflow-level RUSTFLAGS is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('  CARGO_TERM_COLOR: always\n', '  CARGO_TERM_COLOR: always\n  RUSTFLAGS: -D warnings\n')));
  assert.ok(problems.some((p) => p.includes('RUSTFLAGS')), problems.join('\n'));
});

test('a rust-wasi job that lost if-no-files-found is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('          if-no-files-found: error\n', '')));
  assert.ok(problems.some((p) => p.includes('if-no-files-found')), problems.join('\n'));
});

test('a rust-wasi job that lost the artifact path is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace('          path: target/wasm32-wasip1/release/dilla_core_wasi.wasm\n', '')),
  );
  assert.ok(problems.some((p) => p.includes('dilla_core_wasi.wasm')), problems.join('\n'));
});

test('a go job without needs: rust-wasi is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('    needs: [changes, rust-wasi]\n', '    needs: [changes, deny]\n')));
  assert.ok(problems.some((p) => p.includes('"go"') && p.includes('needs: rust-wasi')), problems.join('\n'));
});

test('a go-harness job without needs: rust-wasi is reported', () => {
  const problems = checkWorkflow(fixture(editJob('go-harness', b => b.replace('    needs: [changes, rust-wasi, rust-native]\n', '    needs: [changes, rust-native]\n'))));
  assert.ok(problems.some((p) => p.includes('"go-harness"') && p.includes('needs: rust-wasi')), problems.join('\n'));
});

// The edges are order-independent to GitHub, so the ordering rule must accept either order.
test('a go-harness job whose needs: lists the two edges in the other order passes', () => {
  assert.deepEqual(
    checkWorkflow(fixture(editJob('go-harness', b => b.replace('needs: [changes, rust-wasi, rust-native]', 'needs: [changes, rust-native, rust-wasi]')))),
    [],
  );
});

// The go job has no testkit binary: requiring one there would fail every run.
test('a go job that requires the testkit it does not download is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace(`      - run: ${GO_TEST}\n`,
      `      - run: ${GO_TEST}\n        env:\n          DILLA_TESTKIT_REQUIRED: '1'\n`)),
  );
  assert.ok(problems.some((p) => p.includes('go-harness\'s')), problems.join('\n'));
});

test('a workflow without the go-harness job is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(/  go-harness:[\s\S]*?\n\n/, '')));
  assert.ok(problems.some((p) => p.includes('missing job "go-harness"')), problems.join('\n'));
});

test('a go-harness job that lost its own timeout is reported', () => {
  const changed = GOOD.replace(/(  go-harness:\n(?:    (?:name|needs|if):.*\n)*    runs-on: ubuntu-latest\n)    timeout-minutes: 35\n/, '$1');
  assert.notEqual(changed, GOOD, 'fixture sanity');
  const problems = checkWorkflow(fixture(changed));
  assert.ok(problems.some((p) => p.includes('"go-harness"') && p.includes('timeout-minutes: 35')), problems.join('\n'));
});

test('a docs job that stopped running the checker\'s own tests is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('      - run: npm run test:ci-check\n', '')));
  assert.ok(problems.some((p) => p.includes('"docs"') && p.includes('test:ci-check')), problems.join('\n'));
});

test('a go-harness job without needs: rust-native is reported', () => {
  const problems = checkWorkflow(fixture(editJob('go-harness', b => b.replace('needs: [changes, rust-wasi, rust-native]', 'needs: [changes, rust-wasi]'))));
  assert.ok(problems.some((p) => p.includes('needs: rust-native')), problems.join('\n'));
});

test('a rust-native job that stopped building the testkit is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace('      - run: cargo build -p dilla-testkit --release --locked\n', '')),
  );
  assert.ok(problems.some((p) => p.includes('cargo build -p dilla-testkit')), problems.join('\n'));
});

test('a rust-native job that lost the testkit artifact name is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('          name: dilla-testkit\n          path: target', '          path: target')));
  assert.ok(problems.some((p) => p.includes('name: dilla-testkit')), problems.join('\n'));
});

test('a rust-native test step without the SQLCipher memory-lock allowance is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('          sudo prlimit --pid "$$" --memlock=268435456:268435456\n', '')));
  assert.ok(problems.some((p) => p.includes('sudo prlimit')), problems.join('\n'));
});

test('a go-harness job that stopped receiving DILLA_TESTKIT is reported', () => {
  const problems = checkWorkflow(
    fixture(
      GOOD.replace(
        "        env:\n          DILLA_TESTKIT: \${{ github.workspace }}/artifacts/dilla-testkit\n          DILLA_TESTKIT_REQUIRED: '1'\n",
        '',
      ),
    ),
  );
  assert.ok(problems.some((p) => p.endsWith('is missing: DILLA_TESTKIT')), problems.join('\n'));
});

// `DILLA_TESTKIT` is a prefix of `DILLA_TESTKIT_REQUIRED`, so the first check alone would pass a
// go-harness job that dropped the second: a missing binary would then skip every scenario test, job
// still green.
test('a go-harness job that stopped requiring the testkit is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace("          DILLA_TESTKIT_REQUIRED: '1'\n", '')));
  assert.ok(problems.some((p) => p.endsWith('is missing: DILLA_TESTKIT_REQUIRED')), problems.join('\n'));
});

// The wildcard is what picks up every new internal/... package without a workflow edit.
test('a go job whose test step is narrowed to a package list is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace(GO_TEST, 'go test -race -shuffle=on -timeout 15m ./internal/store/...')),
  );
  assert.ok(problems.some((p) => p.includes('"go"') && p.includes('exactly one step')), problems.join('\n'));
  assert.ok(problems.some((p) => p.includes('"go"') && p.includes('through scripts/go-shard.mjs only')), problems.join('\n'));
});

/** The go-shard set problems of the real workflow's jobs with one set replaced. */
function setProblems(set, value) {
  const jobs = {};
  const problems = [];
  assertGoShards(jobs, problems, { ...GO_SHARD_SETS, [set]: value });
  return problems;
}

// CI budget (fix wave): the go set leaves out internal/ds and internal/api and nothing else; go-ds and go-api run them.
test('a go set that leaves out more than internal/ds and internal/api is reported', () => {
  assert.deepEqual(setProblems('go', GO_SHARD_SETS.go), []);
  const problems = setProblems('go', { shards: 4, packages: [{ pattern: './...', exclude: ['./internal/ds', './internal/api', './internal/store'] }] });
  assert.ok(problems.some((p) => p.includes('the go set must be exactly')), problems.join('\n'));
});

test('a sharded set with no shard count, or a set too many or too few, is reported', () => {
  assert.ok(setProblems('go-ds', { packages: GO_SHARD_SETS['go-ds'].packages }).some((p) => p.includes('positive shard count')));
  assert.ok(setProblems('go-extra', { shards: 2, packages: [{ pattern: './cmd/...' }] }).some((p) => p.includes('must be exactly go, go-api')));
  const problems = [];
  const { 'go-harness': _dropped, ...rest } = GO_SHARD_SETS;
  assertGoShards({}, problems, rest);
  assert.ok(problems.some((p) => p.includes('the go-harness set must be exactly')), problems.join('\n'));
});

test('a sharded job whose matrix does not match its set\'s shard count is reported', () => {
  for (const set of Object.keys(GO_SHARD_SETS)) {
    const matrix = goShardMatrix(set);
    const shorter = matrix.replace(/, \d+\]/, ']');
    assert.notEqual(shorter, matrix, set);
    const problems = checkWorkflow(fixture(editJob(set, (b) => b.replace(matrix, shorter))));
    assert.ok(problems.some((p) => p.includes(`"${set}"`) && p.includes('fail-fast matrix')), problems.join('\n'));
    const loose = checkWorkflow(fixture(editJob(set, (b) => b.replace('fail-fast: true', 'fail-fast: false'))));
    assert.ok(loose.some((p) => p.includes(`"${set}"`) && p.includes('fail-fast matrix')), loose.join('\n'));
  }
});

test('a sharded job that runs another set, a fixed shard or a second go test is reported', () => {
  const problems = checkWorkflow(fixture(editJob('go-api', (b) => b.replace('run go-api ', 'run go-ds '))));
  assert.ok(problems.some((p) => p.includes('"go-api"') && p.includes('exactly one step')), problems.join('\n'));
  const fixed = checkWorkflow(fixture(editJob('go-ds', (b) => b.replace('run go-ds ${{ matrix.shard }}', 'run go-ds 1'))));
  assert.ok(fixed.some((p) => p.includes('"go-ds"') && p.includes('exactly one step')), fixed.join('\n'));
  const twice = checkWorkflow(fixture(editJob('go-harness', (b) => b.replace('    steps:\n', '    steps:\n      - run: go test -race ./internal/testkit/...\n'))));
  assert.ok(twice.some((p) => p.includes('"go-harness"') && p.includes('through scripts/go-shard.mjs only')), twice.join('\n'));
  const unnamed = checkWorkflow(fixture(editJob('go-postgres', (b) => b.replace('    name: go-postgres-${{ matrix.shard }}\n', ''))));
  assert.ok(unnamed.some((p) => p.includes('"go-postgres"') && p.includes('must be named')), unnamed.join('\n'));
  const skipped = checkWorkflow(fixture(editJob('go', (b) => b.replace(`      - run: ${GO_TEST}`, `      - if: matrix.shard != 4\n        run: ${GO_TEST}`))));
  assert.ok(skipped.some((p) => p.includes('"go"') && p.includes('must not be conditional')), skipped.join('\n'));
});

// web3.9: the AFK / channel-parent tests on Postgres.
// Desktop merge security review M2: the go:embed'ed desktop auth script must match its generator's output.
test('a server-scripts job that stopped checking the embedded desktop auth script, or running its tests, is reported', () => {
  for (const command of ['npm run check:desktop-auth', 'npm run test:desktop-auth']) {
    const problems = checkWorkflow(fixture(GOOD.replace(`      - run: ${command}\n`, '')));
    assert.ok(problems.some((p) => p.includes('"server-scripts"') && p.includes(command)), `${command}\n${problems.join('\n')}`);
  }
});

// The steps moved off the removed desktop-ci.yml's node job, each required where it now runs.
test('a server-scripts job that lost the protocol-vectors tests or the profile-text tables step is reported', () => {
  for (const [what, edit] of [
    ['npm test -w @dilla/protocol-vectors', (t) => t.replace('      - run: npm test -w @dilla/protocol-vectors\n', '')],
    // The old node job ran these through the root npm test; server-scripts is where they run now.
    ['npm run test:socket-routes-check', (t) => t.replace('      - run: npm run test:socket-routes-check\n', '')],
    ['npm run check:socket-routes', (t) => t.replace('      - run: npm run check:socket-routes\n', '')],
    ['vectors are up to date', (t) => t.replace('          git diff --exit-code -- protocol/vectors\n', '')],
    ['profile-text tables are current', (t) => t.replace(/      - name: profile-text tables are current\n(?:        .*\n){2}/, '')],
    ['profile-text tables are current', (t) => t.replace("name: profile-text tables are current\n        if: needs.changes.outputs.text != 'false'", 'name: profile-text tables are current\n        if: false')],
    ['actions/cache', (t) => t.replace("        if: needs.changes.outputs.text != 'false'\n        with:\n          path: ${{ runner.temp }}/ucd", '        with:\n          path: ${{ runner.temp }}/ucd')],
  ]) {
    const changed = edit(GOOD);
    assert.notEqual(changed, GOOD, what);
    const problems = checkWorkflow(fixture(changed));
    assert.ok(problems.some((p) => p.includes('"server-scripts"') && p.includes(what)), `${what}\n${problems.join('\n')}`);
  }
});

test('a go-postgres set that stopped running the api tests, or names them by a pattern again, is reported', () => {
  const packages = GO_SHARD_SETS['go-postgres'].packages;
  assert.equal(POSTGRES_ENV, 'DILLA_TEST_PG');
  // The api tests are the ones that read the variable: found in the source, not named by a list.
  assert.deepEqual(packages.find((p) => p.pattern === './internal/api/...'), { pattern: './internal/api/...', reads: POSTGRES_ENV });
  const shards = GO_SHARD_SETS['go-postgres'].shards;
  const gone = setProblems('go-postgres', { shards, packages: packages.filter((p) => p.pattern !== './internal/api/...') });
  assert.ok(gone.some((p) => p.includes('the go-postgres set must be exactly') && p.includes('./internal/api/...')), gone.join('\n'));
  for (const entry of [{ pattern: './internal/api/...', run: 'AFK|Marker' }, { pattern: './internal/api/...' }, { pattern: './internal/api/...', reads: 'DILLA_TEST_OTHER' }]) {
    const problems = setProblems('go-postgres', { shards, packages: packages.map((p) => (p.pattern === './internal/api/...' ? entry : p)) });
    assert.ok(problems.some((p) => p.includes('the go-postgres set must be exactly') && p.includes('"reads":"DILLA_TEST_PG"')), `${JSON.stringify(entry)}\n${problems.join('\n')}`);
  }
});

test('a go-postgres set that dropped internal/ds or internal/dillad, or would run one whole, is reported', () => {
  const { shards, packages } = GO_SHARD_SETS['go-postgres'];
  for (const pattern of ['./internal/ds/...', './internal/dillad/...']) {
    assert.deepEqual(packages.find((p) => p.pattern === pattern), { pattern, reads: POSTGRES_ENV });
    for (const edited of [packages.filter((p) => p.pattern !== pattern), packages.map((p) => (p.pattern === pattern ? { pattern } : p))]) {
      const problems = setProblems('go-postgres', { shards, packages: edited });
      assert.ok(problems.some((p) => p.includes('the go-postgres set must be exactly') && p.includes(`{"pattern":"${pattern}","reads":"DILLA_TEST_PG"}`)), problems.join('\n'));
    }
  }
});

test('the Postgres legs of internal/ds and internal/dillad are held to the same reading as those of internal/api', () => {
  for (const pkg of ['ds', 'dillad']) {
    const root = (body) => {
      const dir = fixture(GOOD);
      mkdirSync(join(dir, 'internal', pkg), { recursive: true });
      writeFileSync(join(dir, 'internal', pkg, 'x_test.go'), `package ${pkg}_test\n\n${body}`);
      return checkWorkflow(dir);
    };
    assert.deepEqual(root('func TestOnPostgres(t *testing.T) {\n\t_ = os.Getenv("DILLA_TEST_PG")\n}\n'), []);
    assertReported(root('const pgEnv = "DILLA_TEST_PG"\n\nfunc TestHeld(t *testing.T) {\n\t_ = os.Getenv(pgEnv)\n}\n'), `internal/${pkg}/x_test.go: DILLA_TEST_PG is named outside a function`);
    assertReported(root('func TestPlain(t *testing.T) {}\n'), `no test of internal/${pkg} reads DILLA_TEST_PG`);
  }
});

/** The fixture root with these files written into internal/api beside its own; a null body removes one of those. */
function withAPITests(files) {
  const dir = fixture(GOOD);
  for (const [name, body] of Object.entries(files)) {
    if (body === null) rmSync(join(dir, 'internal', 'api', name));
    else writeFileSync(join(dir, 'internal', 'api', name), body);
  }
  return dir;
}

test('api tests that read DILLA_TEST_PG through a helper of the package pass', () => {
  assert.deepEqual(checkWorkflow(fixture(GOOD)), []);
  assert.deepEqual(checkWorkflow(withAPITests({ 'plain_test.go': 'package api_test\n\nfunc TestPlain(t *testing.T) {}\n' })), []);
  // A comment or a message that names the variable is no reading of it, and no fault either.
  assert.deepEqual(checkWorkflow(withAPITests({ 'x_test.go': `package api_test\n\n// DILLA_TEST_PG adds Postgres.\nfunc TestLog(t *testing.T) {\n\tt.Log("DILLA_TEST_PG is unset")\n}\n` })), []);
});

// The CI-gaps review, Minor 8: each of these compiled, ran its Postgres leg nowhere, and passed the checker.
test('a reader of DILLA_TEST_PG named outside a function, or run by init or TestMain, is reported', () => {
  const USES = 'func TestHeld(t *testing.T) {\n\tfor range held(t) {\n\t}\n}\n';
  for (const [what, body] of [
    ['a package variable that holds it', `var held = engines\n\n${USES}`],
    ['one in a var block', `var (\n\tother = 1\n\theld  = engines\n)\n\n${USES}`],
    ['a table of engines', 'var tables = []func(*testing.T) []string{engines}\n\nfunc TestTable(t *testing.T) {\n\t_ = tables[0](t)\n}\n'],
    ['a function literal that calls it', `var held = func(t *testing.T) []string { return engines(t) }\n\n${USES}`],
  ]) assertReported(checkWorkflow(withAPITests({ 'held_test.go': `package api_test\n\n${body}` })), 'internal/api/held_test.go: engines, which reads DILLA_TEST_PG, is named outside a function', what);
  for (const [name, params] of [['init', ''], ['TestMain', 'm *testing.M']]) {
    assertReported(checkWorkflow(withAPITests({ 'held_test.go': `package api_test\n\nvar dsn string\n\nfunc ${name}(${params}) {\n\tdsn = os.Getenv("DILLA_TEST_PG")\n}\n\nfunc TestHeld(t *testing.T) {\n\t_ = dsn\n}\n` })), `internal/api: ${name} reads DILLA_TEST_PG`);
  }
  // A comment, a message or another name that holds the reader's is no use of it.
  assert.deepEqual(checkWorkflow(withAPITests({ 'fine_test.go': 'package api_test\n\n// engines is in engines_test.go.\nvar enginesTotal = "engines"\n\nfunc TestFine(t *testing.T) {}\n' })), []);
});

test('the go-postgres test step carries the variable in its env, and the Bot helper is built before it', () => {
  const steps = (change) => goPostgres((body) => mustChange(body, ...change));
  const goPostgres = (edit) => checkWorkflow(fixture(editJob('go-postgres', edit)));
  assert.deepEqual(checkWorkflow(fixture(GOOD)), []);
  const ENV = `        env:\n          DILLA_TEST_PG: ${GO_POSTGRES_DSN}\n`;
  const RUN = `      - run: ${goShardCommand('go-postgres')}\n`, BUILD = `      - run: ${BOT_HELPER_BUILD}\n`;
  const NO_ENV = 'test step must set env DILLA_TEST_PG', NO_BUILD = `must run \`${BOT_HELPER_BUILD}\` in an unconditional step before its tests`;
  // Minor 2: a comment that names the variable is not the variable.
  assertReported(steps([ENV, '        # DILLA_TEST_PG names the server\n']), NO_ENV);
  assertReported(steps(['DILLA_TEST_PG: postgres', 'DILLA_TEST_PGS: postgres']), NO_ENV);
  assertReported(steps([GO_POSTGRES_DSN, "''"]), NO_ENV);
  assertReported(steps([`${RUN}${ENV}`, `${RUN}      - run: echo\n${ENV}`]), NO_ENV);
  // Minor 1: the helper is built cold inside a test otherwise, under its five minutes.
  assertReported(steps([BUILD, '']), NO_BUILD);
  assertReported(steps([BUILD, `      # run: ${BOT_HELPER_BUILD}\n`]), NO_BUILD);
  assertReported(steps([BUILD, `${BUILD}        if: matrix.shard == 1\n`]), NO_BUILD);
  assertReported(steps([`${BUILD}${RUN}${ENV}`, `${RUN}${ENV}${BUILD}`]), NO_BUILD);
  // The build is the test's own command, so the test finds it done.
  const [, args] = /exec\.CommandContext\(buildCtx, ([^)]*)\)/.exec(readFileSync(join(REPO_ROOT, 'internal/api/bot_helper_test.go'), 'utf8'));
  assert.equal(JSON.parse(`[${args}]`).join(' '), BOT_HELPER_BUILD);
});

// Minor 4: the list reachableOutputs falls back to without git held no Bot path, so check:ci failed in a tree from `git archive`.
test('the checker passes where git is not available', () => {
  const result = spawnSync(process.execPath, [SCRIPT_PATH], { cwd: REPO_ROOT, encoding: 'utf8', env: { PATH: mkdtempSync(join(TEST_ROOT, 'no-git-')) } });
  assert.equal(result.status, 0, `stdout: ${result.stdout}\nstderr: ${result.stderr}`);
});

test('a package where no api test reads DILLA_TEST_PG any more is reported', () => {
  // The helper moved out of the package's test files: go-postgres would find no test, and every leg would run nowhere.
  const moved = { 'engines_test.go': null, 'on_both_test.go': 'package api_test\n\nfunc TestOnBothEngines(t *testing.T) {\n\tfor range storetest.Engines(t) {\n\t}\n}\n' };
  const problems = checkWorkflow(withAPITests(moved));
  assert.ok(problems.some((p) => p.includes('no test of internal/api reads DILLA_TEST_PG') && p.includes('every Postgres leg there would run nowhere')), problems.join('\n'));
  // A comment or a message that names it does not count as a reading.
  const onlyWords = checkWorkflow(withAPITests({ ...moved, 'x_test.go': 'package api_test\n\n// DILLA_TEST_PG\nfunc TestLog(t *testing.T) {\n\tt.Log("DILLA_TEST_PG is unset")\n}\n' }));
  assert.ok(onlyWords.some((p) => p.includes('no test of internal/api reads DILLA_TEST_PG')), onlyWords.join('\n'));
});

test('DILLA_TEST_PG held in a constant or a package variable is reported', () => {
  // A test that reads it through the constant is not found, while the tests that read the string still are: the leg
  // would drop out without a word.
  for (const held of ['const pgEnv = "DILLA_TEST_PG"\n', 'var pgEnv = "DILLA_TEST_PG"\n', 'const (\n\tpgEnv = "DILLA_TEST_PG"\n)\n']) {
    const problems = checkWorkflow(withAPITests({ 'held_test.go': `package api_test\n\n${held}\nfunc TestHeld(t *testing.T) {\n\t_ = os.Getenv(pgEnv)\n}\n` }));
    assert.ok(problems.some((p) => p.includes('internal/api/held_test.go: DILLA_TEST_PG is named outside a function')), `${held}\n${problems.join('\n')}`);
    assert.ok(!problems.some((p) => p.includes('engines_test.go') || p.includes('on_both_test.go')), problems.join('\n'));
  }
  // After a function written on one line too.
  const after = checkWorkflow(withAPITests({ 'engines_test.go': `${ENGINES_GO}\nfunc one() int { return 1 }\n\nvar pgEnv = "DILLA_TEST_PG"\n` }));
  assert.ok(after.some((p) => p.includes('internal/api/engines_test.go: DILLA_TEST_PG is named outside a function')), after.join('\n'));
});

test('a workflow without the go-ds job is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(/  go-ds:[\s\S]*?\n\n/, '')));
  assert.ok(problems.some((p) => p.includes('missing job "go-ds"')), problems.join('\n'));
});

test('a go-ds job that stopped running internal/ds is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace(`      - run: ${goShardCommand('go-ds')}\n`, '')),
  );
  assert.ok(problems.some((p) => p.includes('"go-ds"') && p.includes('run go-ds')), problems.join('\n'));
});

test('a go-ds job with a shorter test budget is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace(goShardCommand('go-ds'), goShardCommand('go-ds').replace('-timeout 40m', '-timeout 10m'))),
  );
  assert.ok(problems.some((p) => p.includes('"go-ds"') && p.includes('-timeout 40m')), problems.join('\n'));
});

test('a go-ds job with too little wall-clock margin is reported', () => {
  const start = GOOD.indexOf('  go-ds:\n');
  const body = GOOD.slice(start, GOOD.indexOf('\n\n', start));
  const problems = checkWorkflow(fixture(GOOD.replace(body, () => body.replace('timeout-minutes: 50', 'timeout-minutes: 25'))));
  assert.ok(problems.some((p) => p.includes('"go-ds"') && p.includes('timeout-minutes: 50')), problems.join('\n'));
});

test('a workflow without the go-api job is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(/  go-api:[\s\S]*?\n\n/, '')));
  assert.ok(problems.some((p) => p.includes('missing job "go-api"')), problems.join('\n'));
});

test('a go-api job that stopped running internal/api is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace(`      - run: ${goShardCommand('go-api')}\n`, '')),
  );
  assert.ok(problems.some((p) => p.includes('"go-api"') && p.includes('run go-api')), problems.join('\n'));
});

test('a go-api job with a shorter budget is reported', () => {
  const start = GOOD.indexOf('  go-api:\n');
  const body = GOOD.slice(start, GOOD.indexOf('\n\n', start));
  const problems = checkWorkflow(fixture(GOOD.replace(body, () => body.replace('timeout-minutes: 50', 'timeout-minutes: 20'))));
  assert.ok(problems.some((p) => p.includes('"go-api"') && p.includes('timeout-minutes: 50')), problems.join('\n'));
});

test('a go set that stopped leaving out internal/api is reported', () => {
  const problems = setProblems('go', { shards: 4, packages: [{ pattern: './...', exclude: ['./internal/ds'] }] });
  assert.ok(problems.some((p) => p.includes('the go set must be exactly')), problems.join('\n'));
});

test('a go-api job without needs: rust-wasi is reported', () => {
  const start = GOOD.indexOf('  go-api:\n');
  const body = GOOD.slice(start, GOOD.indexOf('\n\n', start));
  const problems = checkWorkflow(fixture(GOOD.replace(body, () => body.replace('    needs: [changes, rust-wasi]\n', ''))));
  assert.ok(problems.some((p) => p.includes('"go-api"') && p.includes('rust-wasi')), problems.join('\n'));
});

test('a go-ds job without needs: rust-wasi is reported', () => {
  const start = GOOD.indexOf('  go-ds:\n');
  const body = GOOD.slice(start, GOOD.indexOf('\n\n', start));
  const problems = checkWorkflow(fixture(GOOD.replace(body, () => body.replace('    needs: [changes, rust-wasi]\n', ''))));
  assert.ok(problems.some((p) => p.includes('"go-ds"') && p.includes('rust-wasi')), problems.join('\n'));
});

for (const [job, needle] of [
  ['go-harness', goShardCommand('go-harness')],
  ['go-harness', 'name: dilla-testkit'],
  ['go-lint', 'roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && golangci-lint run $roots'],
  ['go-checks', 'roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && go vet $roots'],
  ['go-checks', 'DILLA_TEST_DILLAD="$PWD/dillad" bash deploy/install_test.sh'],
  ['go-vuln', 'roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && go run golang.org/x/vuln/cmd/govulncheck@v1.8.0 $roots'],
  ['go-vuln', '-scan package -tags dillapins ./internal/deps'],
  ['go-sqlc', 'sqlc diff'],
  ['go-postgres', 'postgres:18.6-alpine3.24'],
  ['go-postgres', '--locale-provider=builtin --builtin-locale=C.UTF-8'],
  ['go-postgres', 'DILLA_TEST_PG'],
  // I7 (fix wave): internal/ops holds the only Postgres backup, restore and heal tests; a step that
  // drops it skips them in every job. The -timeout is explicit so a slow package fails by name.
  ['go-postgres', goShardCommand('go-postgres')],
  ['go-release', 'if-no-files-found: error'],
]) {
  test(`a ${job} job that lost "${needle}" is reported`, () => {
    const start = GOOD.indexOf(`  ${job}:\n`);
    const end = GOOD.indexOf('\n\n', start);
    const body = GOOD.slice(start, end === -1 ? undefined : end);
    assert.ok(body.includes(needle), 'fixture sanity: ' + needle);
    const gutted = body.split('\n').filter((l) => !l.includes(needle)).join('\n');
    const problems = checkWorkflow(fixture(GOOD.replace(body, () => gutted)));
    assert.ok(problems.some((p) => p.includes(`"${job}"`) && p.includes(needle)), problems.join('\n'));
  });
}

// gap-31 §4 item 2 / NV-14: upload-artifact v7 with download-artifact v8 is the pair that was tried.
test('another major of one artifact action is reported until ARTIFACT_MAJORS says the pair was looked at', () => {
  const download = Number(ARTIFACT_MAJORS['actions/download-artifact']);
  const problems = pinProblems(everyWorkflow('actions/download-artifact', `actions/download-artifact@${'d'.repeat(40)} # v${download + 1}.0.0`));
  assertReported(problems, `actions/download-artifact is at v${download + 1}`);
  assertReported(problems, 'ARTIFACT_MAJORS');
  // A minor or patch update of the same major is no new pair.
  assert.deepEqual(pinProblems(everyWorkflow('actions/download-artifact', `actions/download-artifact@${'d'.repeat(40)} # v${download}.9.1`)), []);
  // A job that downloads by a tag is reported by its own workflow's check too.
  assertReported(checkWorkflow(fixture(GOOD.replaceAll(use('actions/download-artifact'), 'actions/download-artifact@v4'))), 'job "go" is missing: actions/download-artifact@<commit>');
});

// Ruling L: the Go half of the tree is gated by this checker too, so a workflow that simply never
// declares the `go` job — the state this repository was in before Plan B task 8 — must be reported
// rather than silently accepted. Before this rule the checker passed such a workflow.
test('a workflow with no go job at all is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(/  go:[\s\S]*$/, '')));
  assert.ok(problems.some((p) => p.includes('missing job "go"')), problems.join('\n'));
  assert.ok(problems.some((p) => p.includes('missing job "go-fts5-arm64"')), problems.join('\n'));
  for (const job of ['go-lint', 'go-vuln', 'go-sqlc', 'go-postgres', 'go-release']) {
    assert.ok(problems.some((p) => p.includes(`missing job "${job}"`)), problems.join('\n'));
  }
});

// Ruling M: `internal/deps` is the only thing that compiles the pinned LiveKit/wazero/sqlite graph
// with the three pion `replace` directives, and it is behind the `dillapins` tag, so no other step
// in the workflow would notice the graph breaking.
test('a go job that lost the pinned-module-graph build is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace('      - run: CGO_ENABLED=0 go build -tags dillapins ./internal/deps\n', '')),
  );
  assert.ok(problems.some((p) => p.includes('dillapins')), problems.join('\n'));
});

test('a go job that stopped running the race-detector tests is reported', () => {
  const problems = checkWorkflow(
    fixture(GOOD.replace(`      - run: ${GO_TEST}\n`, '')),
  );
  assert.ok(problems.some((p) => p.includes('-race')), problems.join('\n'));
});

test('a go-fts5-arm64 job that stopped running on arm is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('    runs-on: ubuntu-24.04-arm\n', '    runs-on: ubuntu-latest\n')));
  assert.ok(problems.some((p) => p.includes('ubuntu-24.04-arm')), problems.join('\n'));
});

// The CLI entry point at the bottom of check-ci-workflow.mjs, not `checkWorkflow` itself: this must
// be run as a subprocess from a cwd that is NOT the fixture root and has no .github/workflows of its
// own, so a script that silently fell back to process.cwd() (ignoring argv[2]) cannot pass by
// accident — it would fail to find server.yml at all rather than happening to validate the right file.
function runCli(root, cwd) {
  return spawnSync(process.execPath, [SCRIPT_PATH, root], { cwd, encoding: 'utf8' });
}

const AUDIO_TESTS = 'clients/desktop/dilla-media/tests/audio.rs';
const APP_SUITES = 'clients/desktop/dilla-desktop/tests';
/** Writes dilla-desktop's test targets into a fixture root, empty: <name>.rs and <name>/main.rs, beside a helper directory that is none. */
function writeAppSuites(root) {
  mkdirSync(join(root, APP_SUITES, 'support'), { recursive: true });
  writeFileSync(join(root, APP_SUITES, 'support', 'mod.rs'), '');
  for (const e of readdirSync(join(REPO_ROOT, APP_SUITES), { withFileTypes: true })) {
    if (e.isFile() && e.name.endsWith('.rs')) writeFileSync(join(root, APP_SUITES, e.name), '');
    if (e.isDirectory() && existsSync(join(REPO_ROOT, APP_SUITES, e.name, 'main.rs'))) { mkdirSync(join(root, APP_SUITES, e.name)); writeFileSync(join(root, APP_SUITES, e.name, 'main.rs'), ''); }
  }
}

test('the CLI honours a root argument passed from a different cwd', () => {
  // The real workflows: the CLI also checks server-release.yml, whose actions must be theirs at the same versions.
  const root = fixture(REAL_CI);
  writeAppSuites(root);
  mkdirSync(join(root, dirname(AUDIO_TESTS)), { recursive: true });
  writeFileSync(join(root, AUDIO_TESTS), readFileSync(join(REPO_ROOT, AUDIO_TESTS)));
  const cwd = mkdtempSync(join(TEST_ROOT, 'dilla-ci-cwd-'));
  const result = runCli(root, cwd);
  assert.equal(result.status, 0, `stdout: ${result.stdout}\nstderr: ${result.stderr}`);
});

test('the CLI reports problems in a workflow at the given root, run from elsewhere', () => {
  const root = fixture(GOOD.replace(/  deny:[\s\S]*$/, ''));
  const cwd = mkdtempSync(join(TEST_ROOT, 'dilla-ci-cwd-'));
  const result = runCli(root, cwd);
  assert.equal(result.status, 1, `stdout: ${result.stdout}\nstderr: ${result.stderr}`);
  assert.match(result.stderr, /deny/);
});

// Jonas, 2026-10-21: the container image is dropped.
test('a workflow that builds or pushes a container image is reported', () => {
  for (const addition of [
    '      - run: docker login ghcr.io -u me\n',
    '      - uses: docker/setup-buildx-action@v4\n',
    '      - run: bash scripts/build-ci-image.sh\n',
  ]) {
    const problems = checkWorkflow(fixture(GOOD.replace('  server-ok:', () => `  image:\n    runs-on: ubuntu-latest\n    steps:\n${addition}  server-ok:`)));
    assert.ok(problems.some((p) => p.includes('container image was dropped')), `${addition}: ${problems.join('\n')}`);
  }
});

test('the real workflow has no image job', () => {
  assert.doesNotMatch(REAL_CI, /^ {2}image:/m);
});

// The rule that covers a job added tomorrow: no job is named in REQUIRED_STEPS, yet its upload-artifact
// step is still held to the fail-closed setting.
test('an upload-artifact step in any job without if-no-files-found: error is reported', () => {
  const extra = '\n  extra:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: ' + use('actions/upload-artifact') + '\n        with:\n          name: x\n          path: y\n      - run: echo after\n';
  const problems = checkWorkflow(fixture(GOOD + extra));
  assert.deepEqual(
    problems.map((p) => p.replace(/^server\.yml:\d+: /, '')).filter((p) => !p.includes('JOB_GATES') && !p.includes('"server-ok"') && !p.includes('completion barrier') && !p.includes('does not belong')),
    ['actions/upload-artifact without "if-no-files-found: error" — CI is fail-closed'],
  );
  // The same step with the setting is clean.
  assert.deepEqual(checkWorkflow(fixture(GOOD + extra.replace('          path: y\n', '          path: y\n          if-no-files-found: error\n'))).filter((p) => !p.includes('JOB_GATES') && !p.includes('"server-ok"') && !p.includes('completion barrier') && !p.includes('does not belong')), []);
});

test('the video publishing tests retain a non-race CI step', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(NON_RACE_STEP, 'go test ./cmd/dilla-mediabot')));
  assert.ok(problems.some((p) => p.includes('job "go-checks"') && p.includes(NON_RACE_STEP)), problems.join('\n'));
  assert.ok(problems.some((p) => p.includes('no non-race') && p.includes('6 race-gated')), problems.join('\n'));
});

// Ruling I8, the CI run on main after PR #7: TestALoopbackCellDecryptsEverything published VP8 under
// -race. The repository's gated tests are exactly the ones the non-race step names.
test('the repository gates exactly the tests the non-race step names', () => {
  const root = join(dirname(fileURLToPath(import.meta.url)), '..');
  const found = raceGatedTests(root).map((g) => [g.pkg.slice(2), g.name]);
  assert.deepEqual(found.toSorted(), GATED.toSorted());
});

test('a race-gated test the non-race step does not name is reported', () => {
  const extra = [...GATED, ['internal/store', 'TestANewVideoPublisher']];
  const problems = checkWorkflow(fixture(GOOD, extra));
  assert.ok(problems.some((p) => p.includes('does not name race-gated TestANewVideoPublisher')), problems.join('\n'));
  assert.ok(problems.some((p) => p.includes('does not run ./internal/store')), problems.join('\n'));
});

test('a non-race step that lost a gated package is reported', () => {
  const step = NON_RACE_STEP.replace(' ./cmd/dilla-loadrig', '');
  const problems = checkWorkflow(fixture(GOOD.replace(NON_RACE_STEP, step)));
  assert.ok(
    problems.some((p) => p.includes('does not run ./cmd/dilla-loadrig') && p.includes('TestALoopbackCellDecryptsEverything')),
    problems.join('\n'),
  );
});

test('a non-race step that lost a gated test name is reported', () => {
  const step = NON_RACE_STEP.replace('TestALoopbackCellDecryptsEverything|', '');
  const problems = checkWorkflow(fixture(GOOD.replace(NON_RACE_STEP, step)));
  assert.ok(problems.some((p) => p.includes('does not name race-gated TestALoopbackCellDecryptsEverything')), problems.join('\n'));
});

// A renamed or deleted test leaves an alternative that matches nothing, and go test passes that.
test('a non-race step naming a test that is not gated is reported', () => {
  const problems = checkWorkflow(fixture(GOOD, GATED.slice(1)));
  assert.ok(problems.some((p) => p.includes('names TestALoopbackCellDecryptsEverything, which is no race-gated test')), problems.join('\n'));
});

test('a non-race step that gained -race is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(NON_RACE_STEP, NON_RACE_STEP.replace('go test ', 'go test -race '))));
  assert.ok(problems.some((p) => p.includes('no non-race')), problems.join('\n'));
});

test('a raceEnabled gate outside a Test function is reported', () => {
  const root = fixture(GOOD);
  writeFileSync(join(root, 'internal', 'sfu', 'helper_test.go'), 'package x\n\nfunc helper() {\n\tif raceEnabled {\n\t\treturn\n\t}\n}\n');
  const problems = checkWorkflow(root);
  assert.ok(problems.some((p) => p.includes('internal/sfu/helper_test.go') && p.includes('outside a Test function')), problems.join('\n'));
});

test('race gates under node_modules and dot-directories are not the module\'s', () => {
  const root = fixture(GOOD);
  for (const dir of ['node_modules/x', '.claude/worktrees/other']) {
    mkdirSync(join(root, dir), { recursive: true });
    writeFileSync(join(root, dir, 'gate_test.go'), gatedTest('TestElsewhere'));
  }
  assert.deepEqual(checkWorkflow(root), []);
});

/** One job of GOOD (or of `base`), from its key line to the line before the next job key. */
function jobBody(job, base = GOOD) {
  const lines = base.split('\n');
  const from = lines.indexOf(`  ${job}:`);
  assert.ok(from !== -1, `fixture sanity: job ${job}`);
  let to = from + 1;
  while (to < lines.length && !/^ {2}[A-Za-z0-9_-]+:\s*$/.test(lines[to])) to++;
  return lines.slice(from, to).join('\n');
}

for (const [job, needle] of [
  ['server-scripts', 'npm run test:bot-ops-check'],
  ['server-scripts', 'npm run check:bot-ops'],
  ['server-scripts', 'npm run test:install'],
  ['server-scripts', 'bash deploy/install_bot_test.sh'],
]) {
  test(`a ${job} job that lost "${needle}" is reported (web-1)`, () => {
    const body = jobBody(job);
    assert.ok(body.includes(needle), 'fixture sanity: ' + needle);
    const gutted = body.split('\n').filter((l) => !l.includes(needle)).join('\n');
    const problems = checkWorkflow(fixture(GOOD.replace(body, () => gutted)));
    assert.ok(problems.some((p) => p.includes(`"${job}"`) && p.includes(needle)), problems.join('\n'));
  });
}

// release.yml publishes deploy/install.sh and deploy/install-bot.sh, so the server workflow (server-ok gates the release)
// runs their tests and the Bot operation drift guard.
const SERVER_SCRIPT_STEPS = ['npm run test:bot-ops-check', 'npm run check:bot-ops', 'npm run test:install', 'bash deploy/install_bot_test.sh'];
test('the server workflow runs the scripts release.yml ships, gated on any server or shared change', () => {
  const body = /^  server-scripts:\n[\s\S]*?(?=^  [a-z][\w-]*:)/m.exec(REAL_SERVER)?.[0] ?? '';
  assert.match(body, /^    needs: \[changes\]\n    if: needs\.changes\.outputs\.server != 'false' \|\| needs\.changes\.outputs\.shared != 'false'$/m);
  assert.match(REAL_SERVER, /^  server-ok:\n    needs: \[[^\]\n]*\bserver-scripts\b/m);
  for (const step of SERVER_SCRIPT_STEPS) {
    const problems = checkServerWorkflow(fixture(REAL_CI.replace(`      - run: ${step}\n`, '')));
    assert.ok(problems.some((p) => p.includes('job "server-scripts" is missing') && p.includes(step)), `${step}\n${problems.join('\n')}`);
  }
});

/** GOOD with one job's body passed through `edit`. */
function editJob(job, edit) {
  const body = jobBody(job, GOOD);
  const edited = edit(body);
  assert.notEqual(edited, body, `fixture sanity: the edit of ${job} changed nothing`);
  return GOOD.replace(body, edited);
}

test('a YAML anchor and alias that would reuse an env block is reported', () => {
  const anchored = GOOD.replace('env:\n  CARGO_TERM_COLOR: always\n', 'env: &shared\n  CARGO_TERM_COLOR: always\n').replace(
    '  deny:\n    runs-on: ubuntu-latest\n',
    '  deny:\n    runs-on: ubuntu-latest\n    env: *shared\n',
  );
  const problems = checkWorkflow(fixture(anchored));
  assert.ok(problems.some((p) => p.includes('YAML anchors, aliases and merge keys are not allowed')), problems.join('\n'));
});

// install-release (2026-10-14): the release workflow, checked against the real CI workflows it must match.
function releaseFixture(release) {
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-release-'));
  mkdirSync(join(dir, '.github', 'workflows'), { recursive: true });
  writeFileSync(join(dir, '.github', 'workflows', 'server.yml'), REAL_SERVER);
  writeFileSync(join(dir, '.github', 'workflows', 'server-release.yml'), release);
  // The attestation action is pinned as in desktop-release.yml.
  writeFileSync(join(dir, '.github', 'workflows', 'desktop-release.yml'), readFileSync(join(REPO_ROOT, '.github', 'workflows', 'desktop-release.yml')));
  return dir;
}

test('go-release must refuse a dilla_unsafe_test dillad in both workflows', () => {
  const step = 'if go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -q dilla_unsafe_test; then echo "a dillad was built with the dilla_unsafe_test tag"; exit 1; fi';
  assert.deepEqual(checkWorkflow(fixture(GOOD)), [], 'fixture sanity: GOOD passes');
  const problems = checkWorkflow(fixture(GOOD.replace(step, 'true')));
  assert.ok(problems.some((p) => p.includes('go-release') && p.includes('dilla_unsafe_test')), problems.join('\n'));
  assertReported(releaseProblems((t) => t.replace(step, 'true')), 'dilla_unsafe_test');
});

test('go-release must refuse a dilla_testhost dillad in both workflows', () => {
  const step = 'if go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -q dilla_testhost; then echo "a dillad was built with the dilla_testhost tag"; exit 1; fi';
  assert.deepEqual(checkWorkflow(fixture(GOOD)), [], 'fixture sanity: GOOD passes');
  const problems = checkWorkflow(fixture(GOOD.replace(step, 'true')));
  assert.ok(problems.some((p) => p.includes('go-release') && p.includes('dilla_testhost')), problems.join('\n'));
  assertReported(releaseProblems((t) => t.replace(step, 'true')), 'dilla_testhost');
});

test('bot-release must refuse a dilla_testhost dillabot', () => {
  const step = 'if go version -m dist/dillabot-linux-${{ matrix.arch }} | grep -q dilla_testhost; then echo "a dillabot was built with the dilla_testhost tag"; exit 1; fi';
  assertReported(releaseProblems((t) => t.replace(step, 'true')), 'dilla_testhost');
  // The build info must also be present, or an absent tag proves nothing.
  const info = "go version -m dist/dillabot-linux-${{ matrix.arch }} | grep -q 'build[[:space:]]CGO_ENABLED=0'";
  assertReported(releaseProblems((t) => t.replace(info, 'true')), 'CGO_ENABLED=0');
});

function releaseProblems(edit) {
  const edited = edit(REAL_RELEASE);
  assert.notEqual(edited, REAL_RELEASE, 'the edit changed nothing; the fixture drifted from server-release.yml');
  return checkReleaseWorkflow(releaseFixture(edited));
}

function assertReported(problems, needle, what = '') {
  assert.ok(problems.some((p) => p.includes(needle)), `${what && `${what}: `}want a problem naming ${needle}:\n${problems.join('\n')}`);
}

test('the real release workflow passes every rule', () => {
  assert.deepEqual(checkReleaseWorkflow(REPO_ROOT), []);
});

// Releases are immutable once published: release.yml creates the release published, in one step, after every asset and
// SHA256SUMS exist, and holds no environment or secret (a tag run's workflow file is the tag's own).
test('release.yml creates the release published, in one step, and never edits it afterwards', () => {
  assertReported(releaseProblems((t) => t.replace(' --verify-tag ', ' --verify-tag --draft ')), 'must not be a draft');
  assertReported(releaseProblems((t) => `${t}\n      - run: gh release edit "$TAG" --draft=false\n`), 'no step may change a release');
  assertReported(releaseProblems((t) => `${t}\n      - run: gh release upload "$TAG" extra.bin\n`), 'no step may change a release');
});

test('an environment, a secret, a status if: or a checkout ref in release.yml is reported', () => {
  assertReported(releaseProblems((t) => t.replace('  rust-wasi:\n    runs-on: ubuntu-latest\n', '  rust-wasi:\n    runs-on: ubuntu-latest\n    environment: production\n')), 'enters an environment');
  assertReported(releaseProblems((t) => t.replace('          GH_TOKEN: ${{ github.token }}\n          TAG: ${{ needs.tag.outputs.tag }}\n', '          GH_TOKEN: ${{ github.token }}\n          TAG: ${{ needs.tag.outputs.tag }}\n          K: ${{ secrets.SOME_KEY }}\n')), 'reads no secret');
  assertReported(releaseProblems((t) => t.replace('  release:\n    runs-on: ubuntu-latest\n', "  release:\n    if: ${{ !cancelled() }}\n    runs-on: ubuntu-latest\n")), 'status check');
  assertReported(releaseProblems((t) => t.replace('  release:\n    runs-on: ubuntu-latest\n', '  release:\n    if: success() || failure()\n    runs-on: ubuntu-latest\n')), 'status check');
  assertReported(releaseProblems((t) => t.replace('  rust-wasi:\n    runs-on: ubuntu-latest\n    needs: [tag]\n    steps:\n      - uses: ' + use('actions/checkout') + '\n', '  rust-wasi:\n    runs-on: ubuntu-latest\n    needs: [tag]\n    steps:\n      - uses: ' + use('actions/checkout') + '\n        with:\n          ref: main\n')), 'checks out ref main');
});

test('release.yml generates the byte-identity section and fails closed without it', () => {
  assert.deepEqual(checkReleaseWorkflow(REPO_ROOT), []);
  assertReported(releaseProblems((t) => t.replace('node scripts/server-release-notes.mjs section "${args[@]}"', 'true')), 'is missing: node scripts/server-release-notes.mjs section');
  assertReported(releaseProblems((t) => t.replace('gh release download "$PREV" --pattern SHA256SUMS', 'gh release download "$PREV" --pattern SHA256SUM')), 'is missing: gh release download "$PREV" --pattern SHA256SUMS');
  assertReported(releaseProblems((t) => t.replace('notes=(--notes-file "$RUNNER_TEMP/notes.md")', 'notes=(--notes-file "docs/x.md")')), 'is missing: notes=(--notes-file "$RUNNER_TEMP/notes.md")');
});

test('a release workflow without the release job is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/\n {2}release:\n[\s\S]*$/, '\n')), 'missing job "release"');
});

test('a release without the native Bot build is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/\n {2}bot-release:\n[\s\S]*?\n {2}go-release:/, '\n  go-release:')), 'bot-release');
});

test('a Bot release without a stamped and checked version is reported', () => {
  const unstamped = REAL_RELEASE.replace(' -X main.Version=${VERSION}', '');
  assertReported(releaseProblems(() => unstamped), 'Bot binary says its version');
});

test('a release checksum that omits Bot binaries is reported', () => {
  assertReported(
    releaseProblems((t) => t.replace(`sha256sum ${RELEASE_ASSETS.join(' ')} > SHA256SUMS`,
      'sha256sum dillad-linux-amd64 dillad-linux-arm64 dilla_core_wasi.wasm install.sh > SHA256SUMS')),
    '> SHA256SUMS',
  );
});

test('a release that no longer attaches install.sh is reported', () => {
  assertReported(releaseProblems((t) => t.replace('release/install.sh release/install-bot.sh release/SHA256SUMS', 'release/install-bot.sh release/SHA256SUMS')), 'release/install.sh');
});

test('a release that no longer attaches install-bot.sh is reported', () => {
  assertReported(releaseProblems((t) => t.replace('release/install-bot.sh release/SHA256SUMS', 'release/SHA256SUMS')), 'release/install-bot.sh');
});

test('SHA256SUMS that leaves an asset out is reported', () => {
  assertReported(
    releaseProblems((t) => t.replace(`sha256sum ${RELEASE_ASSETS.join(' ')} > SHA256SUMS`, 'sha256sum dillad-linux-amd64 dillad-linux-arm64 > SHA256SUMS')),
    '> SHA256SUMS',
  );
});

test('a release job without contents: write is reported', () => {
  assertReported(releaseProblems((t) => t.replace('    permissions:\n      contents: write\n', '')), 'contents: write');
});

test('contents: write on a build job is reported', () => {
  assertReported(releaseProblems((t) => t.replace('  rust-wasi:\n    runs-on: ubuntu-latest\n', '  rust-wasi:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: write\n')), 'only the release job writes');
});

test('a container image in the release workflow is reported', () => {
  assertReported(releaseProblems((t) => `${t}\n  image:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: docker/setup-buildx-action@f87e5991a6d7451dcb8d9637bfbc97413f497069 # v4.4.1\n`), 'container image');
});

test('a dispatch input expanded inside a script is reported', () => {
  assertReported(releaseProblems((t) => t.replace('tag="${INPUT_TAG:-$GITHUB_REF_NAME}"', 'tag="${{ inputs.tag }}"')), 'outside an env: key');
});

test('an action at a version the CI workflows do not use is reported', () => {
  assertReported(releaseProblems((t) => t.replace('  rust-wasi:\n    runs-on: ubuntu-latest\n    needs: [tag]\n    steps:\n      - uses: ' + use('actions/checkout'), '  rust-wasi:\n    runs-on: ubuntu-latest\n    needs: [tag]\n    steps:\n      - uses: actions/checkout@main')), 'actions/checkout@main');
});

test('a tag job that no longer checks the ref is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/ {10}test "\$GITHUB_REF" = .*\n/, '')), 'refs/tags/$tag');
});

test('a release Bot build that does not wait for the WASI core is reported', () => {
  assertReported(releaseProblems((t) => t.replace('needs: [tag, rust-wasi]', 'needs: [tag]')), '"rust-wasi" in its needs');
});

test('a release Bot build that omits the WASI core download is reported', () => {
  assertReported(releaseProblems((t) => t.replace('          path: internal/mlswasi/testdata\n', '')), 'path: internal/mlswasi/testdata');
});

test('|| true in the release workflow is reported', () => {
  assertReported(releaseProblems((t) => t.replace('sha256sum -c --strict SHA256SUMS', 'sha256sum -c --strict SHA256SUMS || true')), '|| true');
});

test('a release workflow that no longer runs on v* and server-v* tags is reported', () => {
  assertReported(releaseProblems((t) => t.replace("tags: ['v*', 'server-v*']", "tags: ['*']")), "tags 'v*' and 'server-v*'");
  assertReported(releaseProblems((t) => t.replace("tags: ['v*', 'server-v*']", "tags: ['v*']")), "tags 'v*' and 'server-v*'");
});

// The release split: server-v from 0.2.0 on (a release unless its version has a "-"), v below it, and the dry run.
test('the server tag job reads a server-v tag as a release, not a prerelease', () => {
  for (const line of [
    'server-v[0-9]*) version="${tag#server-v}" ;;',
    'case "$version" in',
    '*-*) prerelease=true ;;',
    'if [ "${BASH_REMATCH[1]}" = 0 ] && [ "${BASH_REMATCH[2]}" -lt 2 ]; then want="v$version"; else want="server-v$version"; fi',
    'test "$tag" = "$want"',
  ]) assert.ok(REAL_RELEASE.includes(line), line);
  // Reading the tag rather than the version marks server-v0.2.0 a prerelease (its prefix holds a "-").
  assertReported(releaseProblems((t) => t.replace('case "$version" in', 'case "$tag" in')), 'case "$version" in');
  assertReported(releaseProblems((t) => t.replace('server-v[0-9]*) version="${tag#server-v}" ;;', 'server-v[0-9]*) version="${tag#v}" ;;')), 'server-v[0-9]*)');
  // Either refusal dropped (server-v below 0.2.0, v at or above it) is reported.
  assertReported(releaseProblems((t) => t.replace('test "$tag" = "$want"', 'true')), 'test "$tag" = "$want"');
  assertReported(releaseProblems((t) => t.replace('-lt 2 ]; then want="v$version"', '-lt 9 ]; then want="v$version"')), 'want="server-v$version"');
  // The dry run is a draft, and only through its pinned flag.
  assertReported(releaseProblems((t) => t.replace('flags="--prerelease"', 'flags="--prerelease --draft"')), 'must not be a draft');
  assertReported(releaseProblems((t) => t.replace('      dry_run: ${{ steps.tag.outputs.dry_run }}\n', '')), 'must output dry_run');
});

for (const action of ['actions/cache', 'actions/cache/restore']) {
  test(`a release build that restores ${action} is rejected as a build cache`, () => {
    const problems = releaseProblems((t) => t.replace(
      '      - run: rustup show active-toolchain',
      `      - uses: ${use(action)}\n      - run: rustup show active-toolchain`,
    ));
    assertReported(problems, 'a build cache in the release workflow');
  });
}

test('a third-party action pinned by SHA is still rejected in release', () => {
  const problems = releaseProblems((t) => t.replace(
    '      - run: rustup show active-toolchain',
    '      - uses: taiki-e/install-action@1168f6810a3cb30a3514bf5756a3b7f0422c6df8 # v2\n      - run: rustup show active-toolchain',
  ));
  assertReported(problems, 'not a GitHub-owned action');
});

test('a movable GitHub action tag is rejected in release', () => {
  const problems = pinProblems({ 'server-release.yml': (t) => t.replace(use('actions/checkout'), 'actions/checkout@v7') });
  assertReported(problems, 'actions/checkout@v7 must be pinned to a full 40-digit commit');
});

test('a flow-style action step is rejected in release', () => {
  const problems = releaseProblems((t) => t.replace(
    '      - run: rustup show active-toolchain',
    '      - { uses: taiki-e/install-action@1168f6810a3cb30a3514bf5756a3b7f0422c6df8 }\n      - run: rustup show active-toolchain',
  ));
  assertReported(problems, 'flow-style action');
});

test('every release action is owned by GitHub and pinned to a commit', () => {
  const actions = REAL_RELEASE.split('\n').filter((line) => /uses:/.test(line));
  assert.ok(actions.length > 0);
  for (const line of actions) assert.match(line, /uses:\s*actions\/[\w-]+@[0-9a-f]{40} # \S+$/, line);
});

test('a release that attaches an unstamped install.sh is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/ {10}sed -i "s\/\^DILLA_RELEASE_TAG=.*\n/, '')), 'DILLA_RELEASE_TAG');
});

test('a release that does not check the stamp landed is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/ {10}test "\$\(grep -c "\^DILLA_RELEASE_TAG=.*\n/, '')), 'grep -c');
});

test('a release that does not refuse an existing release by name is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/ {10}if d=\$\(gh release view "\$TAG".*\n/, '')), 'gh release view');
});

test('a tag job that releases a commit off main is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/ {10}git merge-base --is-ancestor .*\n/, '')), 'origin/main');
});

test('a tag job without the server release gate step is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/ {6}- name: The tagged commit's tree has a green server run\n(?: {8,}.*\n)+/, '')), 'green server run');
  assertReported(releaseProblems((t) => t.replace('node scripts/server-release-gate.mjs "$TAG_SHA"', 'node scripts/server-release-gate.mjs "${{ github.sha }}"')), 'server-release-gate');
});

test('a tag job without actions: read, or another job with actions access, is reported', () => {
  assertReported(releaseProblems((t) => t.replace('      contents: read\n      actions: read\n', '      contents: read\n')), 'actions: read');
  assertReported(releaseProblems((t) => t.replace('  rust-wasi:\n    runs-on: ubuntu-latest\n', '  rust-wasi:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: read\n      actions: read\n')), 'only the tag job reads workflow runs');
});

// The release split: a server release starts no other workflow; the releases feed follows on its own.
test('server-release.yml must start no other workflow', () => {
  assert.doesNotMatch(REAL_RELEASE, /gh\s+workflow\s+run|\/dispatches\b|^ {2}releases-feed:/m);
  const run = '          gh release create "$TAG" --verify-tag';
  assert.ok(REAL_RELEASE.includes(run));
  assertReported(releaseProblems((t) => t.replace(run, `          gh workflow run releases-feed.yml --ref main\n${run}`)), 'server-release.yml must start no other workflow');
  assertReported(releaseProblems((t) => t.replace(run, `          gh api -X POST "repos/$GITHUB_REPOSITORY/actions/workflows/x.yml/dispatches" -f ref=main\n${run}`)), 'server-release.yml must start no other workflow');
  const job = '\n  releases-feed:\n    runs-on: ubuntu-latest\n    needs: [tag, release]\n    permissions:\n      actions: write\n    steps:\n      - env:\n          GH_TOKEN: ${{ github.token }}\n        run: gh workflow run desktop-sign.yml --ref main\n';
  const problems = releaseProblems((t) => `${t.trimEnd()}${job}`);
  assert.ok(problems.some((p) => p.includes('job "releases-feed" does not belong') || p.includes('must start no other workflow')), problems.join('\n'));
  assert.ok(problems.some((p) => p.includes('asks for actions access')), problems.join('\n'));
});

// The release split (Task 9 review minor): nothing in server-release.yml can start a workflow by other means either: no
// actions: write at the workflow or any job (nor write-all), and no action but the pinned checkout, artifact and setup ones,
// and in the release job the attestation's.
test('server-release.yml holds no actions: write and uses only the pinned checkout, artifact, setup and attestation actions', () => {
  assert.deepEqual(checkReleaseWorkflow(REPO_ROOT), []);
  assertReported(releaseProblems((t) => t.replace('permissions:\n  contents: read\nenv:', 'permissions:\n  contents: read\n  actions: write\nenv:')), 'server-release.yml: the workflow asks for actions: write');
  assertReported(releaseProblems((t) => t.replace('      contents: read\n      actions: read\n', '      contents: read\n      actions: write\n')), 'server-release.yml: job "tag" asks for actions: write');
  assertReported(releaseProblems((t) => t.replace('    permissions:\n      contents: read\n      actions: read\n', '    permissions: write-all\n')), 'server-release.yml: job "tag" asks for actions: write');
  assertReported(releaseProblems((t) => t.replace('permissions:\n  contents: read\nenv:', 'permissions: write-all\nenv:')), 'server-release.yml: the workflow asks for actions: write');
  const checkout = '      - uses: ' + use('actions/checkout') + '\n';
  assert.ok(REAL_RELEASE.includes(checkout));
  for (const action of ['actions/github-script@60a0d83039c74a4aee543508d2ffcb1c3799cdea', pin('actions/attest-build-provenance'), 'actions/cache-x@55cc8345863c7cc4c66a329aec7e433d2d1c52a9']) {
    assertReported(releaseProblems((t) => t.replace(checkout, `${checkout}      - uses: ${action}\n`)), `job "tag" uses ${action}; server-release.yml uses only`);
  }
  // A setup action, an artifact action or the checkout by tag rather than a commit is not the pinned one.
  assertReported(releaseProblems((t) => t.replace(checkout, `${checkout}      - uses: actions/setup-python@v6\n`)), 'job "tag" uses actions/setup-python@v6; server-release.yml uses only');
});

// Provenance: the release job attests every file it publishes, before it publishes them (a release is immutable), with the
// retry and the pin of desktop-release.yml. It alone may sign, and holds nothing else beside contents: write.
test('the server release attests every asset before it publishes them', () => {
  const release = (edit) => releaseProblems((t) => { const at = t.indexOf('\n  release:\n'); return t.slice(0, at) + edit(t.slice(at)); });
  const attests = 'job "release" attests exactly the 10 assets';
  assertReported(release((t) => t.replace('            release/install.sh\n', '')), attests);
  assertReported(release((t) => t.replace('            release/SHA256SUMS\n', '            release/SHA256SUMS\n            release/*\n')), attests);
  const [first, retry] = ["      - name: Build-provenance attestations over all assets\n", "      - name: Build-provenance attestations over all assets (retry)\n"].map((name) => REAL_RELEASE.indexOf(name));
  const create = REAL_RELEASE.indexOf('      - name: Create the GitHub release\n');
  assert.ok(first > 0 && retry > first && create > retry);
  assertReported(releaseProblems((t) => t.slice(0, retry) + t.slice(create)), attests);
  assertReported(releaseProblems((t) => t.slice(0, first) + t.slice(create)), attests);
  // After the release is published nothing may fail any more: the attestations stand between SHA256SUMS and the release.
  assertReported(releaseProblems((t) => `${t.slice(0, first)}${t.slice(create).trimEnd()}\n${t.slice(first, create)}`), 'attests the assets after "Assets and SHA256SUMS" and before "Create the GitHub release"');
  const failed = "        if: steps.attest.outcome == 'failure'\n";
  assertReported(release((t) => t.replace(`${failed}        uses: `, '        uses: ')), "the attestation retry runs only if: steps.attest.outcome == 'failure'");
  assertReported(release((t) => t.replace(`${failed}        run: sleep 120`, '        run: sleep 120')), 'the step after the first attestation waits');
  assertReported(release((t) => t.replace('        continue-on-error: true\n', '')), 'continue-on-error: true');
  assertReported(release((t) => t.replace('        id: attest\n', '        id: other\n')), 'forbidden "continue-on-error"');
  // The pin is desktop-release.yml's.
  assertReported(release((t) => t.replaceAll(pin('actions/attest-build-provenance'), 'actions/attest-build-provenance@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa')), 'is not the pin desktop-release.yml uses');
  // The permissions, exactly, and on this job alone.
  for (const line of ['      id-token: write\n', '      attestations: write\n']) {
    assertReported(release((t) => t.replace(line, '')), 'job "release" permissions must be exactly');
    assertReported(releaseProblems((t) => t.replace('  rust-wasi:\n    runs-on: ubuntu-latest\n', `  rust-wasi:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: read\n${line}`)), 'job "rust-wasi" asks for');
    assertReported(releaseProblems((t) => t.replace('permissions:\n  contents: read\nenv:', `permissions:\n  contents: read\n${line.slice(4)}env:`)), 'the workflow asks for');
  }
  assertReported(release((t) => t.replace('      attestations: write\n', '      attestations: write\n      packages: write\n')), 'job "release" permissions must be exactly');
});

test('a build cache in the release workflow is reported', () => {
  assertReported(releaseProblems((t) => t.replace('          cache: false\n', '          cache: npm\n')), 'build cache');
});

test('a release setup-go without cache: false is reported', () => {
  assertReported(releaseProblems((t) => t.replace('          cache: false\n', '')), 'setup-go caches by default');
});

// v0.1.0-web3.1: the release stamps its tag (without the leading v) into dillad at link time; the CI workflows' builds never do.
test('a release build without the version stamp is reported', () => {
  assertReported(releaseProblems((t) => t.replace(' -X main.Version=${VERSION}" -o dist/dillad-linux-arm64', '" -o dist/dillad-linux-arm64')),
    'go build without -X main.Version=${VERSION}');
});

test('an extra release go build without the version stamp is reported', () => {
  const extra = "      - name: linux/riscv64\n        run: CGO_ENABLED=0 GOOS=linux GOARCH=riscv64 go build -trimpath -ldflags='-s -w' -o dist/dillad-linux-riscv64 ./cmd/dillad\n";
  assertReported(releaseProblems((t) => t.replace('      - name: linux/arm64\n', `${extra}      - name: linux/arm64\n`)),
    'go build without -X main.Version=${VERSION}');
});

test('a release that does not check the stamped version is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/ {10}test "\$\(dist\/dillad-linux-amd64 version .*\n/, '')), 'dillad-linux-amd64 version');
});

test('a release build whose version does not come from the tag job is reported', () => {
  assertReported(releaseProblems((t) => t.replace(/( {6}- name: linux\/arm64\n {8}env:\n {10}VERSION: )\$\{\{ needs\.tag\.outputs\.version \}\}/, '$1${{ github.ref_name }}')),
    'uses the version without its own env VERSION: ${{ needs.tag.outputs.version }}');
});

test('a release whose tag job does not output the version is reported', () => {
  assertReported(releaseProblems((t) => t.replace('      version: ${{ steps.tag.outputs.version }}\n', '')), 'must output version');
  assertReported(releaseProblems((t) => t.replace('          echo "version=$version" >> "$GITHUB_OUTPUT"\n', '')), 'is missing: echo "version=$version"');
});

test('a CI build that stamps a version is reported', () => {
  const stamped = GOOD.replace("go build -trimpath -ldflags='-s -w' ./cmd/dillad", "go build -trimpath -ldflags='-s -w -X main.Version=1.2.3' ./cmd/dillad");
  assert.notEqual(stamped, GOOD);
  const problems = checkWorkflow(fixture(stamped));
  assert.ok(problems.some((p) => p.includes('main.Version')), problems.join('\n'));
});

// Task 3 m2: a quoted symbol after -X, and the -X= spelling, stamp a version all the same.
test('a CI build that stamps a quoted version is reported', () => {
  for (const flag of ["-X 'main.Version=1.2.3'", '-X "main.Version=1.2.3"', '-X=main.Version=1.2.3', "-X='main.Version=1.2.3'"]) {
    const stamped = GOOD.replace("go build -trimpath -ldflags='-s -w' ./cmd/dillad", `go build -trimpath -ldflags="-s -w ${flag}" ./cmd/dillad`);
    assert.notEqual(stamped, GOOD);
    const problems = checkWorkflow(fixture(stamped));
    assert.ok(problems.some((p) => p.includes('stamps main.Version')), `${flag}\n${problems.join('\n')}`);
  }
});

test('the CLI checks release.yml too', () => {
  const root = releaseFixture(REAL_RELEASE.replace('release/install.sh release/install-bot.sh release/SHA256SUMS', 'release/install-bot.sh release/SHA256SUMS'));
  const cwd = mkdtempSync(join(TEST_ROOT, 'dilla-ci-cwd-'));
  const result = runCli(root, cwd);
  assert.equal(result.status, 1, `stdout: ${result.stdout}\nstderr: ${result.stderr}`);
  assert.match(result.stderr, /release\.yml/);
});

test('a job that lost its change gate is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace("    if: needs.changes.outputs.server != 'false'\n    runs-on: ubuntu-latest\n    timeout-minutes: 20\n", '    runs-on: ubuntu-latest\n    timeout-minutes: 20\n')));
  assert.ok(problems.some((p) => p.includes('must carry the job-level if:')), problems.join('\n'));
});

test('a job that does not need changes is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace(/(  deny:\n)    needs: \[changes\]\n/, '$1')));
  assert.ok(problems.some((p) => p.includes('"deny" must list "changes"')), problems.join('\n'));
});

test('the docs job may not be gated: it is the one that runs for a docs-only change', () => {
  const problems = checkWorkflow(fixture(GOOD.replace('  docs:\n', "  docs:\n    needs: [changes]\n    if: needs.changes.outputs.code != 'false'\n")));
  assert.ok(problems.some((p) => p.includes('"docs" must run for every change')), problems.join('\n'));
});

test('a job added without a gate is reported', () => {
  const problems = checkWorkflow(fixture(`${GOOD}\n  extra:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n`));
  assert.ok(problems.some((p) => p.includes('"extra" has no gate')), problems.join('\n'));
});

test('a gate that can run while a needed job is skipped is reported', () => {
  // go-harness (server) needs rust-native (server or shared): fine. Narrow rust-native to shared in the workflow and a Go-only change would
  // skip go-harness's dependency: the gate no longer matches JOB_GATES, so it is reported.
  const problems = checkWorkflow(fixture(GOOD.replace(/(  rust-native:\n(?:    needs:.*\n)?)    if: .*\n/, "$1    if: needs.changes.outputs.shared != 'false'\n")));
  assert.ok(problems.some((p) => p.includes('"rust-native" must carry')), problems.join('\n'));
});

test('each real ok job needs every other job of its workflow', () => {
  for (const real of [REAL_SERVER]) {
    const ok = /^name: (\S+)$/m.exec(real)[1] + '-ok';
    const body = real.slice(real.indexOf(`\n  ${ok}:`));
    const needs = /needs: \[([^\]]*)\]/.exec(body)[1].split(',').map((s) => s.trim());
    const jobs = [...real.slice(real.indexOf('\njobs:')).matchAll(/^ {2}([A-Za-z0-9_-]+):\s*$/gm)].map((m) => m[1]).filter((job) => job !== ok);
    assert.deepEqual(needs.sort(), jobs.sort(), ok);
  }
});

test('each ok job lists every other job of its workflow', () => {
  for (const workflow of ['server']) {
    const { ok } = WORKFLOWS[workflow];
    const edit = (change) => change(GOOD);
    const forgot = edit((part) => part.replace(new RegExp(`(  ${ok}:\\n    needs: \\[[^\\]]*)changes, `), '$1'));
    assert.notEqual(forgot, GOOD);
    let problems = checkWorkflow(fixture(forgot));
    assert.ok(problems.some((p) => p.includes(`"${ok}"`) && p.includes('"changes"')), problems.join('\n'));
    // A job of another workflow is not one of this run's: GitHub would refuse the workflow.
    const foreign = 'gpui-linux';
    problems = checkWorkflow(fixture(edit((part) => part.replace(new RegExp(`(  ${ok}:\\n    needs: \\[)`), `$1${foreign}, `))));
    assert.ok(problems.some((p) => p.includes(`"${ok}" must list every other job of its workflow exactly once`)), problems.join('\n'));
  }
});

test('an ok job without the needs rule, or without always(), is reported', () => {
  let problems = checkWorkflow(fixture(mustChange(GOOD, `run: ${OK_NEEDS_STEP.run}`, 'run: true')));
  assert.ok(problems.some((p) => p.includes('"server-ok"') && p.includes('success or skipped')), problems.join('\n'));
  problems = checkWorkflow(fixture(mustChange(GOOD, `    if: always()\n    runs-on: ubuntu-latest\n    steps:\n      - name: ${OK_NEEDS_STEP.name}`, `    runs-on: ubuntu-latest\n    steps:\n      - name: ${OK_NEEDS_STEP.name}`)));
  assert.ok(problems.some((p) => p.includes('"server-ok"') && p.includes('always()')), problems.join('\n'));
});

test('server.yml must not contain desktop jobs', () => {
  assert.deepEqual(checkServerWorkflow(REPO_ROOT), []);
  for (const job of ['gpui-linux', 'ui', 'core-integration']) {
    const moved = GOOD.replace('  deny:\n', () => `  ${job}:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ${job}\n  deny:\n`);
    const problems = checkServerWorkflow(fixture(moved));
    assert.ok(problems.some((p) => p === `server.yml: job "${job}" does not belong to the server workflow (REQUIRED_JOBS.server)`), `${job}:\n${problems.join('\n')}`);
  }
});

test('the CI workflow filters no paths at the trigger', () => {
  for (const [file, check] of [['server.yml', checkServerWorkflow]]) {
    for (const [before, after] of [
      ['  push:\n    branches: [main]\n', "  push:\n    branches: [main]\n    paths: ['internal/**']\n"],
      ['  pull_request:\n', "  pull_request:\n    paths-ignore: ['docs/**']\n"],
      ['  pull_request:\n', '  pull_request:\n    branches: [main]\n'],
      ['  push:\n    branches: [main]\n', ''],
      ['name: server\n', 'name: renamed\n'],
    ]) {
      assert.ok(GOOD.includes(before), before);
      const changed = GOOD.replace(before, after);
      const problems = check(fixture(changed));
      assert.ok(problems.some((p) => p.startsWith(`${file}: `) && /no paths or other filter|must be named/.test(p)), `${file} ${before}:\n${problems.join('\n')}`);
    }
  }
});

test('if: always() stays forbidden in every job but the ok jobs and barriers, and in their steps', () => {
  let problems = checkWorkflow(fixture(GOOD.replace("  deny:\n    needs: [changes]\n    if: needs.changes.outputs.shared != 'false' || needs.changes.outputs.lock != 'false'\n", '  deny:\n    needs: [changes]\n    if: always()\n')));
  assert.ok(problems.some((p) => p.includes('if: always()') && p.includes('R22')), problems.join('\n'));
  problems = checkWorkflow(fixture(GOOD.replace('      - run: echo ok\n', '      - if: always()\n        run: echo ok\n')));
  assert.ok(problems.some((p) => p.includes('if: always()') && p.includes('R22')), problems.join('\n'));
});

test('a gate that tests == true instead of != false is reported', () => {
  const problems = checkWorkflow(fixture(GOOD.replace("needs.changes.outputs.server != 'false'", "needs.changes.outputs.server == 'true'")));
  assert.ok(problems.some((p) => p.includes('must carry the job-level if:')), problems.join('\n'));
});

test('the docs job must run the real checks, not only their unit tests', () => {
  for (const step of ['check:brief', 'check:copy', 'check:docs', 'check:docs-shots', 'check:private-refs', 'check:ci']) {
    const problems = checkWorkflow(fixture(GOOD.replace(`      - run: npm run ${step}\n`, '')));
    assert.ok(problems.some((p) => p.includes('"docs"') && p.includes(step)), `${step}: ${problems.join('\n')}`);
  }
});


// ---- Temporary repository roots holding the real workflow files ----
// Each test mutates the real committed files in a temporary copy.

const yaml = createRequire(import.meta.url)('js-yaml');
const RELEASE_FILES = [
  ...readdirSync(join(REPO_ROOT, '.github', 'workflows')).map(name => `.github/workflows/${name}`),
  'scripts/ci-apt-install.sh',
  'scripts/ci-hdiutil.sh',
  'scripts/msstore-auth.mjs',
  '.github/github-known-hosts',
];
/** A temporary root holding the real files with `changes` (path -> text => text) applied. */
const releaseRoots = [];
after(() => { for (const root of releaseRoots.splice(0)) rmSync(root, { recursive: true, force: true }); });
function releaseRoot(changes = {}) {
  const root = mkdtempSync(join(tmpdir(), 'dilla-workflows-ci-'));
  releaseRoots.push(root);
  for (const file of RELEASE_FILES) {
    const text = readFileSync(join(REPO_ROOT, file), 'utf8');
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), changes[file] ? changes[file](text) : text);
  }
  for (const [file, change] of Object.entries(changes)) if (!RELEASE_FILES.includes(file)) {
    mkdirSync(dirname(join(root, file)), { recursive: true }); writeFileSync(join(root, file), change(''));
  }
  return root;
}
/** A structural change: parse, mutate, dump. */
const edit = mutate => text => { const doc = yaml.load(text); mutate(doc); return yaml.dump(doc, { lineWidth: -1 }); };
const step = (doc, job, match) => doc.jobs[job].steps.find(item => (item.name ?? item.uses ?? item.run ?? '').includes(match));

// A failure-evidence upload of a step that wrote no files adds a second, misleading error ("No files were
// found with the provided path"); the guard makes the upload run only when its evidence exists.
test('a failure-evidence upload without a hashFiles guard is reported', () => {
  assert.deepEqual(checkWorkflow(REPO_ROOT), []);
  assert.equal([...REAL_SERVER.matchAll(/if: failure\(\)[^\n]*hashFiles\([^\n]*/g)].length, 0, 'server.yml uploads no failure evidence');
  // A failure-evidence upload added to a server job is held to the guard.
  const upload = (guard) => `      - uses: ${use('actions/upload-artifact')}\n        if: ${guard}\n        with:\n          name: evidence\n          path: target/evidence\n          if-no-files-found: error\n`;
  const guarded = GOOD.replace(NPM_TEST, () => NPM_TEST + upload("failure() && hashFiles('target/evidence/**') != ''"));
  assert.deepEqual(checkWorkflow(fixture(guarded)), []);
  const bare = GOOD.replace(NPM_TEST, () => NPM_TEST + upload('failure()'));
  assert.ok(checkWorkflow(fixture(bare)).some(p => p.includes('hashFiles') && p.includes('failure-evidence')));
});

test('every Go job downloads its modules through the retry wrapper, after its setup steps', () => {
  assert.deepEqual(checkWorkflow(REPO_ROOT), []);
  const step = '      - name: Download Go modules (retried only on known network errors)\n';
  const body = new RegExp('^  go-lint:\\n[\\s\\S]*?(?=^  [a-z][\\w-]*:|$(?![\\s\\S]))', 'm').exec(REAL_CI)[0], start = body.indexOf(step), end = body.indexOf('\n      - ', start + 1) + 1;
  assert.ok(start >= 0);
  const collect = (job) => { const found = []; checkGoModuleDownloads({ 'go-lint': job }, found, 'server.yml'); return found; };
  assert.deepEqual(collect(body), []);
  for (const changed of [
    body.slice(0, start) + body.slice(end),
    body.replace('go mod download', 'go mod download || true'),
    body.replace(step, step + '        continue-on-error: true\n'),
    body.slice(0, start) + body.slice(end) + body.slice(start, end),
    body.slice(0, end) + body.slice(start, end) + body.slice(end),
  ]) {
    assert.ok(collect(changed).some((p) => p.includes('go mod download')));
  }
});

test('every release Go job downloads its modules through the retry wrapper', () => {
  const step = /      - name: Download Go modules \(retried only on known network errors\)\n        run: [^\n]*\n/;
  assert.match(REAL_RELEASE, step);
  assertReported(releaseProblems((r) => r.replace(step, '')), 'must run exactly one retried "go mod download" step');
});

const RERUN = '.github/workflows/ci-rerun-starved.yml';
const rerunProblems = (change) => {
  const root = releaseRoot({ [RERUN]: change });
  const problems = checkRerunStarvedWorkflow(root);
  rmSync(root, { recursive: true, force: true });
  return problems;
};

test('the re-run-starved workflow as committed has no problems', () => {
  assert.deepEqual(checkRerunStarvedWorkflow(REPO_ROOT), []);
  assert.deepEqual(rerunProblems(edit(() => {})), [], 'a parse and re-dump is not a change');
  const cli = spawnSync(process.execPath, [SCRIPT_PATH, releaseRoot({ [RERUN]: (text) => text.replace('types: [completed]', 'types: [requested]') })], { encoding: 'utf8' });
  assert.notEqual(cli.status, 0, 'wired into the CLI');
  assert.match(cli.stderr, /ci-rerun-starved\.yml/);
});

test('the CI workflows are server, desktop-gpui and mobile only', () => {
  assert.deepEqual(Object.keys(WORKFLOWS), ['server', 'desktop-gpui', 'mobile']);
  assert.equal(existsSync(join(REPO_ROOT, '.github/workflows/desktop-ci.yml')), false);
  assert.deepEqual(checkRerunStarvedWorkflow(REPO_ROOT), []);
  assert.deepEqual(yaml.load(readFileSync(join(REPO_ROOT, RERUN), 'utf8')).on.workflow_run.workflows, ['server', 'desktop-gpui', 'mobile', 'desktop sign']);
});

// alpha.33 Task 2: a starved "desktop sign" run is dispatched afresh by the same workflow (its jobs refuse a re-run).
test('the re-run-starved workflow also watches desktop sign, by its own name, and passes the default branch', () => {
  assertReported(rerunProblems((t) => t.replace('workflows: [server, desktop-gpui, mobile, desktop sign]', 'workflows: [server, desktop-gpui, mobile]')), 'must trigger only on workflow_run of "server" and "desktop-gpui" and "mobile" and "desktop sign"');
  assertReported(rerunProblems((t) => t.replace('          DEFAULT_BRANCH: ${{ github.event.repository.default_branch }}\n', '')), 'DEFAULT_BRANCH');
  assertReported(rerunProblems((t) => t.replace('          DEFAULT_BRANCH: ${{ github.event.repository.default_branch }}\n', "          DEFAULT_BRANCH: ${{ github.event.workflow_run.head_branch }}\n")), 'DEFAULT_BRANCH');
  // Renaming the sign workflow cannot silently unhook it.
  const root = releaseRoot({ '.github/workflows/desktop-sign.yml': (text) => text.replace('name: desktop sign\n', 'name: renamed sign\n') });
  assert.ok(checkRerunStarvedWorkflow(root).some((problem) => problem.includes('"renamed sign"')), 'a renamed sign workflow');
  rmSync(root, { recursive: true, force: true });
});

test('renaming a CI workflow cannot silently unhook the re-run-starved workflow', () => {
  for (const [file, from] of [['.github/workflows/server.yml', 'name: server\n'], ['.github/workflows/desktop-gpui.yml', 'name: desktop-gpui\n'], ['.github/workflows/mobile.yml', 'name: mobile\n']]) {
    const root = releaseRoot({ [file]: (text) => text.replace(from, 'name: renamed\n') });
    assert.ok(checkRerunStarvedWorkflow(root).some((problem) => problem.includes('"renamed"')), file);
    rmSync(root, { recursive: true, force: true });
  }
});

test('the re-run-starved workflow is reported when it is missing', () => {
  const root = releaseRoot();
  rmSync(join(root, RERUN));
  assert.deepEqual(checkRerunStarvedWorkflow(root), ['ci-rerun-starved.yml: missing']);
  rmSync(root, { recursive: true, force: true });
});

test('each pinned property of the re-run-starved workflow is enforced', () => {
  const mutations = {
    'another trigger': [edit((doc) => { doc.on.pull_request = {}; }), 'must trigger only on workflow_run'],
    'the asked run no longer an input': [edit((doc) => { delete doc.on.workflow_dispatch; }), 'must trigger only on workflow_run'],
    'another input': [edit((doc) => { doc.on.workflow_dispatch.inputs.count = { type: 'string' }; }), 'must trigger only on workflow_run'],
    'a person may ask': [edit((doc) => { doc.jobs.rerun.if = doc.jobs.rerun.if.replace(" && github.actor == 'github-actions[bot]'", ''); }), 'must be exactly'],
    'asked on another branch': [edit((doc) => { doc.jobs.rerun.if = doc.jobs.rerun.if.replace(" && github.ref == 'refs/heads/main'", ''); }), 'must be exactly'],
    'ASKED_RUN_ID removed': [edit((doc) => { delete step(doc, 'rerun', 'node scripts').env.ASKED_RUN_ID; }), 'ASKED_RUN_ID'],
    'the input inline': [edit((doc) => { step(doc, 'rerun', 'node scripts').run = 'node scripts/ci-rerun-starved.mjs ${{ inputs.run_id }}'; }), 'interpolated inline'],
    'the event name from elsewhere': [edit((doc) => { step(doc, 'rerun', 'node scripts').env.GITHUB_EVENT_NAME = 'workflow_dispatch'; }), 'must pass exactly'],
    'another upstream workflow': [edit((doc) => { doc.on.workflow_run.workflows = ['desktop-release']; }), 'must trigger only on workflow_run'],
    'only one CI workflow': [edit((doc) => { doc.on.workflow_run.workflows = ['server']; }), 'must trigger only on workflow_run of "server" and "desktop-gpui"'],
    'the deleted desktop workflow': [edit((doc) => { doc.on.workflow_run.workflows = ['server', 'desktop', 'desktop-gpui']; }), 'must trigger only on workflow_run of "server" and "desktop-gpui"'],
    'the deleted ci workflow': [edit((doc) => { doc.on.workflow_run.workflows = ['ci']; }), 'must trigger only on workflow_run of "server" and "desktop-gpui"'],
    'wrong event type': [edit((doc) => { doc.on.workflow_run.types = ['requested']; }), 'must trigger only on workflow_run'],
    'extra permission': [edit((doc) => { doc.permissions.contents = 'write'; }), 'exactly actions: write'],
    'no workflow permissions': [edit((doc) => { delete doc.permissions; }), 'exactly actions: write'],
    'job write-all': [edit((doc) => { doc.jobs.rerun.permissions = 'write-all'; }), 'only actions: write and contents: read'],
    'attempt guard removed': [edit((doc) => { doc.jobs.rerun.if = "github.event.workflow_run.conclusion != 'success'"; }), 'run_attempt == 1'],
    'conclusion guard loosened': [edit((doc) => { doc.jobs.rerun.if = "github.event.workflow_run.run_attempt == 1 && github.event.workflow_run.conclusion != 'success'"; }), 'must be exactly'],
    'attempt 1 only again': [edit((doc) => { doc.jobs.rerun.if = `github.event.workflow_run.run_attempt == 1 && (${doc.jobs.rerun.if})`; }), 'must be exactly'],
    'a later attempt of a sign run let through': [edit((doc) => { doc.jobs.rerun.if = doc.jobs.rerun.if.replace("github.event.workflow_run.run_attempt == 1 || github.event.workflow.path != '.github/workflows/desktop-sign.yml'", 'true'); }), 'must be exactly'],
    'if with an or': [edit((doc) => { doc.jobs.rerun.if += ' || always()'; }), 'must be exactly'],
    'a cancelled CI run let through': [edit((doc) => { doc.jobs.rerun.if = doc.jobs.rerun.if.replace(" && github.event.workflow.path == '.github/workflows/desktop-sign.yml'", ''); }), 'must be exactly'],
    "the sign run known by its title": [edit((doc) => { doc.jobs.rerun.if = doc.jobs.rerun.if.replace("github.event.workflow.path == '.github/workflows/desktop-sign.yml'", "github.event.workflow_run.name == 'desktop sign'"); }), 'must be exactly'],
    'RUN_ID from elsewhere': [edit((doc) => { step(doc, 'rerun', 'node scripts').env.RUN_ID = '${{ github.run_id }}'; }), 'RUN_ID, RUN_ATTEMPT and RUN_CONCLUSION'],
    'RUN_ATTEMPT removed': [edit((doc) => { delete step(doc, 'rerun', 'node scripts').env.RUN_ATTEMPT; }), 'RUN_ID, RUN_ATTEMPT and RUN_CONCLUSION'],
    'RUN_CONCLUSION removed': [edit((doc) => { delete step(doc, 'rerun', 'node scripts').env.RUN_CONCLUSION; }), 'RUN_ID, RUN_ATTEMPT and RUN_CONCLUSION'],
    'checkout of the run head': [edit((doc) => { step(doc, 'rerun', 'actions/checkout').with.ref = '${{ github.event.workflow_run.head_sha }}'; }), 'default_branch'],
    'checkout without a ref': [edit((doc) => { delete step(doc, 'rerun', 'actions/checkout').with.ref; }), 'default_branch'],
    'run id interpolated inline': [edit((doc) => { step(doc, 'rerun', 'node scripts').run = 'node scripts/ci-rerun-starved.mjs ${{ github.event.workflow_run.id }}'; }), 'interpolated inline'],
    'a secret': [edit((doc) => { step(doc, 'rerun', 'node scripts').env.TOKEN = '${{ secrets.PAT }}'; }), 'no secrets'],
  };
  for (const [label, [change, needle]] of Object.entries(mutations)) {
    assert.ok(rerunProblems(change).some((problem) => problem.includes(needle)), `not reported: ${label}`);
  }
});

// Plan Review Focus 3: ci-watchdog fails open (an API error ends it with exit 0), so a green watcher says nothing about
// the work. Each ok job's own steps must still turn red on a need that ended neither success nor skipped. This runs the
// real ok job's steps against crafted `needs` results: the needs rule in bash and jq, the `if:` of the others with a small
// evaluator for the expression forms they use.
function evalExpression(source, ctx, raw = false) {
  const tokens = source.match(/'[^']*'|&&|\|\||==|!=|[(),]|[A-Za-z_][\w.*-]*/g);
  assert.equal(tokens.join(''), source.replace(/\s+/g, ''), `unparsed expression: ${source}`);
  let at = 0;
  const peek = () => tokens[at];
  const take = (want) => { const token = tokens[at++]; if (want !== undefined) assert.equal(token, want, source); return token; };
  const lookup = (path) => {
    const [head, ...rest] = path.split('.');
    if (head === 'needs' && rest[0] === '*') return Object.values(ctx.needs).map((need) => need[rest[1]]);
    return rest.reduce((value, key) => value?.[key], ctx[head]);
  };
  const primary = () => {
    const token = take();
    if (token === '(') { const value = or(); take(')'); return value; }
    if (token.startsWith("'")) return token.slice(1, -1);
    if (token === 'contains') { take('('); const list = or(); take(','); const item = or(); take(')'); return list.includes(item); }
    return lookup(token);
  };
  const comparison = () => {
    const left = primary();
    if (peek() === '==' || peek() === '!=') { const op = take(); const right = primary(); return op === '==' ? left === right : left !== right; }
    return left;
  };
  const and = () => { let value = comparison(); while (peek() === '&&') { take(); const right = comparison(); value = value && right; } return value; };
  const or = () => { let value = and(); while (peek() === '||') { take(); const right = and(); value = value || right; } return value; };
  const value = or();
  assert.equal(at, tokens.length, `trailing tokens in: ${source}`);
  return raw ? value : Boolean(value);
}

/**
 * Runs a step that reads the needs the way the runner runs it (no `shell:`, so `bash -e`), with the step's env: `needs`
 * fills `${{ toJSON(needs) }}`, as JSON or, when it is a string, as that text. The result depends on the script and
 * that text alone, so a repeat (the same needs for another event) is answered from the first run.
 */
const needsStepRuns = new Map();
function runNeedsStep(step, needs) {
  const text = typeof needs === 'string' ? needs : JSON.stringify(needs, null, 2);
  const env = { PATH: process.env.PATH };
  for (const [key, value] of Object.entries(step.env)) {
    assert.equal(value, '${{ toJSON(needs) }}', `an expression this test cannot fill: ${value}`);
    env[key] = text;
  }
  const id = JSON.stringify([step.run, Object.keys(env), text]);
  if (!needsStepRuns.has(id)) needsStepRuns.set(id, spawnSync('bash', ['--noprofile', '--norc', '-e', '-c', step.run], { encoding: 'utf8', env }));
  return needsStepRuns.get(id);
}

/**
 * Whether the ok job ends green: its steps run in order, and the first one that fails fails it: an `exit 1` whose `if`
 * holds, or the needs rule (the step with an env), which really runs in bash and jq.
 */
function okJobPasses(job, needs, github) {
  for (const step of job.steps) {
    if (step.if !== undefined && !evalExpression(String(step.if), { needs, github })) continue;
    if (/^\s*exit 1\s*$/.test(step.run)) return false;
    if (step.env !== undefined && runNeedsStep(step, needs).status !== 0) return false;
  }
  return true;
}

const SAME_REPO_PR = { event_name: 'pull_request', repository: 'o/r', event: { pull_request: { head: { repo: { full_name: 'o/r' } } } } };
const FORK_PR = { ...SAME_REPO_PR, event: { pull_request: { head: { repo: { full_name: 'fork/r' } } } } };
const MAIN_PUSH = { event_name: 'push', repository: 'o/r', event: {} };

for (const [workflow, text] of [['server', REAL_SERVER]]) {
  const ok = WORKFLOWS[workflow].ok;
  const job = yaml.load(text).jobs[ok];
  const results = (over = {}) => Object.fromEntries(job.needs.map((name) => [name, { result: over[name] ?? 'success' }]));

  test(`${ok} fails on a failed, cancelled or abandoned need even though ci-watchdog succeeded after failing open`, () => {
    assert.equal(job.if, 'always()');
    assert.ok(job.needs.includes('ci-watchdog'));
    for (const github of [SAME_REPO_PR, MAIN_PUSH]) {
      assert.equal(okJobPasses(job, results(), github), true, 'every need green');
      for (const need of job.needs.filter((name) => name !== 'ci-watchdog')) {
        for (const result of ['failure', 'cancelled', 'abandoned']) {
          assert.equal(okJobPasses(job, results({ [need]: result }), github), false, `${need} ${result} on ${github.event_name}`);
        }
        assert.equal(okJobPasses(job, results({ [need]: 'skipped' }), github), true, `${need} skipped by its area gate`);
      }
    }
  });

  test(`${ok} accepts a skipped ci-watchdog only on a fork pull request`, () => {
    assert.equal(okJobPasses(job, results({ 'ci-watchdog': 'skipped' }), FORK_PR), true);
    assert.equal(okJobPasses(job, results({ 'ci-watchdog': 'skipped' }), SAME_REPO_PR), false);
    assert.equal(okJobPasses(job, results({ 'ci-watchdog': 'skipped' }), MAIN_PUSH), false);
    assert.equal(okJobPasses(job, results({ 'ci-watchdog': 'failure' }), FORK_PR), false);
  });

  test(`${ok} without its needs rule would pass a failed need (the test can fail)`, () => {
    const gutted = { ...job, steps: job.steps.filter((step) => step.env === undefined) };
    assert.equal(gutted.steps.length, job.steps.length - 1);
    const need = job.needs.find((name) => name !== 'ci-watchdog' && name !== 'changes');
    assert.equal(okJobPasses(gutted, results({ [need]: 'failure' }), MAIN_PUSH), true);
  });
}

// mobile.yml (the phone screens plan, Tasks 1 and 2): the phones' own check. It has no watcher and no barrier; whatever a
// change touches, mobile-ok reports, and it is green when the phones' area is off.
const mobileProblems = (change) => checkMobileWorkflow(workflowsRoot({ 'mobile.yml': change }));

test('mobile.yml holds its change filter and its ok check, and the checker is wired to it', () => {
  assert.deepEqual(REQUIRED_JOBS.mobile, ['changes', 'design', 'android', 'engine', 'ios', 'mobile-ok']);
  assert.deepEqual(checkMobileWorkflow(REPO_ROOT), []);
  const cli = spawnSync(process.execPath, [SCRIPT_PATH, workflowsRoot({ 'mobile.yml': (text) => mustChange(text, 'name: mobile\n', 'name: phones\n') })], { encoding: 'utf8' });
  assert.notEqual(cli.status, 0);
  assert.match(cli.stderr, /^mobile\.yml: the workflow must be named "mobile"/m);
});

test('mobile-ok reports on every change, and passes when no phone job had to run', () => {
  const { jobs } = yaml.load(readFileSync(join(REPO_ROOT, '.github', 'workflows', 'mobile.yml'), 'utf8'));
  const ok = jobs['mobile-ok'];
  assert.equal(ok.if, 'always()');
  assert.deepEqual(ok.needs, ['changes', 'design', 'android', 'engine', 'ios']);
  const of = (changes, design, android, engine = android, ios = android) => ({ changes: { result: changes }, design: { result: design }, android: { result: android }, engine: { result: engine }, ios: { result: ios } });
  for (const github of [SAME_REPO_PR, FORK_PR, MAIN_PUSH]) {
    assert.equal(okJobPasses(ok, of('success', 'success', 'success'), github), true);
    assert.equal(okJobPasses(ok, of('success', 'skipped', 'skipped'), github), true, 'the phone jobs skipped by their area');
    for (const result of ['failure', 'cancelled', 'abandoned']) {
      assert.equal(okJobPasses(ok, of(result, 'skipped', 'skipped'), github), false, `changes ${result}`);
      assert.equal(okJobPasses(ok, of('success', result, 'success'), github), false, `changes green, design ${result}`);
      assert.equal(okJobPasses(ok, of('success', 'success', result), github), false, `changes green, android ${result}`);
      assert.equal(okJobPasses(ok, of('success', 'success', 'success', result), github), false, `changes green, engine ${result}`);
      assert.equal(okJobPasses(ok, of('success', 'success', 'success', 'success', result), github), false, `changes green, ios ${result}`);
    }
  }
  for (const [what, from, to, needle] of [
    ['a paths filter on pull requests', '  pull_request:\n', "  pull_request:\n    paths: ['clients/ios/**']\n", 'with no paths'],
    ['no pull request at all', '  pull_request:\n', '', 'with no paths'],
    ['a schedule', '  pull_request:\n', "  pull_request:\n  schedule:\n    - cron: '17 2 * * *'\n", 'with no paths'],
    ['an ok job that a failed need skips', '\n    if: always()\n', '\n', 'job "mobile-ok" must carry the job-level if: always()'],
    ['an ok job that needs nothing', '    needs: [changes, design, android, engine, ios]\n', '    needs: []\n', 'job "mobile-ok" must list every other job'],
    ['an ok job that leaves a phone job out', '    needs: [changes, design, android, engine, ios]\n', '    needs: [changes, design, android, engine]\n', 'job "mobile-ok" must list every other job'],
    ['a phone job without its gate', "    if: needs.changes.outputs.mobile != 'false'\n", '', 'job "design"'],
    ['the Android job without its gate', " if: needs.changes.outputs.mobile != 'false' || needs.changes.outputs.phone-engine != 'false'\n", '\n', 'job "android" must carry the job-level if: needs.changes.outputs.mobile != \'false\' || needs.changes.outputs.phone-engine != \'false\''],
    ['the Android job on another area', " if: needs.changes.outputs.mobile != 'false' || needs.changes.outputs.phone-engine != 'false'\n", " if: needs.changes.outputs.desktop != 'false'\n", 'job "android" must carry the job-level if:'],
    ['the Android job on the phones alone', " if: needs.changes.outputs.mobile != 'false' || needs.changes.outputs.phone-engine != 'false'\n", " if: needs.changes.outputs.mobile != 'false'\n", 'job "android" must carry the job-level if:'],
    ['the engine checks without their gate', "  engine:\n    needs: [changes]\n    if: needs.changes.outputs.mobile != 'false' || needs.changes.outputs.phone-engine != 'false'\n", '  engine:\n    needs: [changes]\n', 'job "engine" must carry the job-level if:'],
    ['the engine checks on the phones alone', "  engine:\n    needs: [changes]\n    if: needs.changes.outputs.mobile != 'false' || needs.changes.outputs.phone-engine != 'false'\n", "  engine:\n    needs: [changes]\n    if: needs.changes.outputs.mobile != 'false'\n", 'job "engine" must carry the job-level if:'],
    ['no format check', '        run: cargo fmt --check -p phone-engine -p phone-engine-bindgen\n', '        run: "true"\n', 'job "engine" is missing: working-directory: clients/phone-engine\n        run: cargo fmt --check -p phone-engine'],
    ['clippy that warns', 'cargo clippy --locked --workspace --all-targets -- -D warnings', 'cargo clippy --locked --workspace --all-targets', 'job "engine" is missing: working-directory: clients/phone-engine\n        run: cargo clippy'],
    ['no unit tests', '        run: cargo test --locked --workspace\n', '        run: "true"\n', 'job "engine" is missing: working-directory: clients/phone-engine\n        run: cargo test --locked --workspace'],
    ['the live tests left out', ' --test live -- --ignored --test-threads=2', ' --test live --test-threads=2', 'job "engine" is missing: working-directory: clients/phone-engine\n        run: cargo test --locked --test live -- --ignored'],
    ['the live tests in the root workspace', '      - name: Live tests against the test host\n        working-directory: clients/phone-engine\n', '      - name: Live tests against the test host\n', 'run: cargo test --locked --test live -- --ignored'],
    ['the phone patch check\'s test gone from the engine job', '      - run: node --test scripts/check-phone-engine-patches.test.mjs\n', '', 'job "engine" is missing: - run: node --test scripts/check-phone-engine-patches.test.mjs'],
    ['the LLVM repository without its signing key', 'deb [signed-by=/usr/share/keyrings/llvm-archive-keyring.gpg]', 'deb [trusted=yes]', 'job "engine" is missing: - name: Add the LLVM 21 apt repository'],
    ['the deny of the engine\'s lock gone', 'check advisories sources', 'check sources', 'job "engine" is missing: for target in'],
    ['the deny install gone', '      - run: bash scripts/install-ci-tool.sh cargo-deny\n', '', 'job "engine" is missing: - run: bash scripts/install-ci-tool.sh cargo-deny'],
    ['the phone patch check gone from the engine job', '      - run: npm run check:phone-engine-patches\n', '', 'job "engine" is missing: - run: npm run check:phone-engine-patches'],
    ['the one-call-driver test gone from the engine job', '      - run: node --test scripts/check-one-call-driver.test.mjs\n', '', 'job "engine" is missing: - run: node --test scripts/check-one-call-driver.test.mjs'],
    ['the one-call-driver check gone from the engine job', '      - run: npm run check:one-call-driver\n      - uses: actions/setup-go', '      - uses: actions/setup-go', 'job "engine" is missing: - run: npm run check:one-call-driver'],
    ['no test host', '          go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost\n', '', 'job "engine" is missing: go build -tags dilla_testhost'],
    ['an old WASI core', '          cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked\n', '', 'job "engine" is missing: cargo build -p dilla-core-wasi'],
    ['the test host not handed on', '            echo "DILLA_TESTHOST=$GITHUB_WORKSPACE/target/dilla-testhost"\n', '', 'job "engine" is missing: echo "DILLA_TESTHOST='],
    ['the engine\'s inputs missing from the filter', '      phone-engine: ${{ steps.areas.outputs.phone-engine }}\n', '', 'job "changes" is missing: phone-engine:'],
    ['no engine before Gradle', '      - run: bash clients/phone-engine/build-android.sh x86_64 arm64\n', '', 'job "android" is missing: - run: bash clients/phone-engine/build-android.sh x86_64 arm64'],
    ['the phones\' ABI, and its size budget, left out of pull requests', 'build-android.sh x86_64 arm64\n', 'build-android.sh x86_64\n', 'job "android" is missing: - run: bash clients/phone-engine/build-android.sh x86_64 arm64'],
    ['the APK check gone', '      - run: bash scripts/check-android-apk.sh clients/android/app/build/outputs/apk/release/app-release-unsigned.apk x86_64\n', '', 'job "android" is missing: - run: bash scripts/check-android-apk.sh'],
    ['no release APK built', ' :engine:assembleDebug :app:assembleRelease', ' :engine:assembleDebug', 'job "android" is missing: run: ./gradlew'],
    ['the library checks\' tests gone', '      - run: node --test scripts/check-engine-so.test.mjs scripts/check-android-apk.test.mjs scripts/phone-engine-build.test.mjs\n', '', 'job "android" is missing: - run: node --test scripts/check-engine-so.test.mjs'],
    ['the engine for both ABIs, without the Rust target of the phones', '      - run: rustup target add x86_64-linux-android aarch64-linux-android\n', '', 'job "android" is missing: - run: rustup target add x86_64-linux-android aarch64-linux-android'],
    ['no NDK', " 'ndk;28.2.13676358'", '', "job \"android\" is missing: 'ndk;28.2.13676358'"],
    ['Gradle without the verification metadata in force', ' --dependency-verification strict', ' --dependency-verification lenient', 'job "android" is missing: run: ./gradlew'],
    ['a module left untested', ' :gallery:testDebugUnitTest', '', 'job "android" is missing: run: ./gradlew'],
    ['a third-party Gradle action', '      - name: Unit tests of', '      - uses: gradle/actions/setup-gradle@0000000000000000000000000000000000000000 # v5\n      - name: Unit tests of', 'gradle/actions/setup-gradle@0000000000000000000000000000000000000000 is not a GitHub-owned action'],
    // The iOS job (C1): one Mac, a named Xcode, the engine with voice over the checked libwebrtc, XcodeGen by digest, both packages' tests, the app.
    ['the iOS job without its gate', "  ios:\n    needs: [changes]\n    if: needs.changes.outputs.mobile != 'false'\n", '  ios:\n    needs: [changes]\n', 'job "ios" must carry the job-level if:'],
    ['the iOS job on the engine\'s inputs too, a Mac for every dilla-client change', "  ios:\n    needs: [changes]\n    if: needs.changes.outputs.mobile != 'false'\n", "  ios:\n    needs: [changes]\n    if: needs.changes.outputs.mobile != 'false' || needs.changes.outputs.phone-engine != 'false'\n", 'job "ios" must carry the job-level if:'],
    ['the iOS job on the image\'s default Xcode', '      DEVELOPER_DIR: /Applications/Xcode_27.2.app/Contents/Developer\n', '', 'job "ios" is missing: DEVELOPER_DIR: /Applications/Xcode_27.2.app/Contents/Developer'],
    ['the iOS job on another image', '    runs-on: xcode-27\n', '    runs-on: macos-15\n', 'job "ios" is missing: runs-on: xcode-27'],
    ['the checked libwebrtc where the engine does not look', '      PHONE_ENGINE_LIBWEBRTC: ${{ github.workspace }}/target-phone/libwebrtc\n', '', 'job "ios" is missing: PHONE_ENGINE_LIBWEBRTC:'],
    ['no iOS engine', '      - run: bash clients/phone-engine/build-ios.sh --no-lto simulator\n', '', 'job "ios" is missing: - run: bash clients/phone-engine/build-ios.sh --no-lto simulator'],
    ['an XcodeGen of the image, unchecked', '      - run: sh clients/ios/scripts/fetch-xcodegen.sh "$RUNNER_TEMP/xcodegen" >> "$GITHUB_ENV"\n', '', 'job "ios" is missing: - run: sh clients/ios/scripts/fetch-xcodegen.sh'],
    ['the projects not generated', '      - run: sh clients/ios/scripts/generate.sh\n', '', 'job "ios" is missing: - run: sh clients/ios/scripts/generate.sh'],
    ['PhoneClient untested', '          swift test --package-path PhoneClient --scratch-path "$RUNNER_TEMP/swiftpm/pc"\n', '', 'job "ios" is missing: swift test --package-path PhoneClient'],
    ['ScreenModels untested', '          swift test --package-path ScreenModels --scratch-path "$RUNNER_TEMP/swiftpm/sm"\n', '', 'job "ios" is missing: swift test --package-path ScreenModels'],
    ['no app built', ' CODE_SIGNING_ALLOWED=NO build-for-testing\n', ' CODE_SIGNING_ALLOWED=NO -showBuildSettings\n', 'job "ios" is missing: run: xcodebuild -project App/Dilla.xcodeproj'],
    ['the voice factory untried in the app', ' -only-testing:WalkUITests/WalkUITests/testTheVoiceFactoryComesUpInTheAppAsLinked 2>&1', ' -only-testing:WalkUITests/WalkUITests/testConnectStandsAboveTheKeyboard 2>&1', 'job "ios" is missing: xcodebuild -project App/Dilla.xcodeproj -scheme Dilla -destination "id=$udid"'],
    ['the simulator tested cold', '          xcrun simctl bootstatus "$udid" -b\n', '', 'job "ios" is missing: xcrun simctl bootstatus "$udid" -b'],
    ['the simulator never booted first', '          xcrun simctl boot "$udid"\n', '', 'job "ios" is missing: xcrun simctl boot "$udid"'],
    ['the simulator left behind', "          trap 'xcrun simctl delete \"$udid\"' EXIT\n", '', 'job "ios" is missing: trap'],
    ['the smoke test unbounded', ' -test-timeouts-enabled YES -default-test-execution-time-allowance 120 -maximum-test-execution-time-allowance 300 test-without-building', ' test-without-building', 'job "ios" is missing: xcodebuild -project App/Dilla.xcodeproj -scheme Dilla -destination "id=$udid"'],
    ['a retry on any failure', "          grep -qE 'crashed while preparing|handleStalledWait' \"$RUNNER_TEMP/smoke.log\" || exit 1\n", '', "job \"ios\" is missing: grep -qE 'crashed while preparing"],
    ['a test that ran not counted', "          grep -qF \"Test Case '-[WalkUITests.WalkUITests testTheVoiceFactoryComesUpInTheAppAsLinked]' passed\" \"$RUNNER_TEMP/smoke.log\" && grep -qF 'Executed 1 test, with 0 failures' \"$RUNNER_TEMP/smoke.log\" && ! grep -qE 'Executed ([02-9]|[1-9][0-9]+) tests' \"$RUNNER_TEMP/smoke.log\" || { echo \"::error::the voice factory smoke test did not run as the one test\"; exit 1; }\n", '', 'job "ios" is missing: grep -qF'],
    ['any test count taken', "Executed ([02-9]|[1-9][0-9]+) tests", "Executed ([2-9]|[1-9][0-9]+) tests", 'job "ios" is missing: grep -qF'],
    ['the app as it ships unchecked', '        run: sh scripts/check-release.sh "$RUNNER_TEMP/release" simulator\n', '        run: echo skipped\n', 'job "ios" is missing: run: sh scripts/check-release.sh'],
    ['the stale check gone', '      - run: npm run check:phone-design\n', '', 'job "design" is missing: - run: npm run check:phone-design'],
    ['the source check gone', '      - run: node scripts/check-phone-sources.mjs\n', '', 'job "design" is missing: - run: node scripts/check-phone-sources.mjs'],
    ['one test file gone', ' scripts/check-phone-sources.test.mjs\n', '\n', 'job "design" is missing: - run: node --test'],
    ['the needs rule gone', NEW_OK_STEP, '', 'job "mobile-ok" must pass only when every needed job ended success or skipped'],
    ['an area missing from the filter', '      mobile: ${{ steps.areas.outputs.mobile }}\n', '', 'job "changes" is missing: mobile:'],
    ['no change filter', '\n  changes:\n', '\n  filter:\n', 'missing job "changes"'],
    ['a job of another workflow', '\n  mobile-ok:\n', '\n  go-lint:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n\n  mobile-ok:\n', 'job "go-lint" does not belong to the mobile workflow'],
    ['a token that can write', '  contents: read\n', '  contents: write\n', 'must be read-only'],
  ]) assertReported(mobileProblems((text) => mustChange(text, from, to)), needle, what);
  const byTag = workflowsRoot({ 'mobile.yml': (text) => mustChange(text, 'actions/setup-java@d1374f8ac74474200d16ef8ecee22c7ae7a51880 # v6.3.0', 'actions/setup-java@v6') });
  assertReported(checkActionPins(byTag), 'actions/setup-java@v6 must be pinned to a full 40-digit commit', 'a Java action by tag');
});

const GPUI = '.github/workflows/desktop-gpui.yml';
const gpuiProblems = (change) => {
  const root = releaseRoot({ [GPUI]: change });
  const problems = checkDesktopGpuiWorkflow(root);
  rmSync(root, { recursive: true, force: true });
  return problems;
};
const indent = (block) => block.split('\n').map((l) => `      ${l}`).join('\n');

// Nightly run 51562972317: a job that never got a runner reported `abandoned`, a word GitHub's documentation of
// `needs.<job>.result` does not list, and the ok jobs' two-word test (failure, cancelled) passed it: desktop-gpui-ok went
// green with no Mac leg. Both ok jobs now carry OK_NEEDS_STEP, conclusionOf's allowlist in jq.
const OLD_OK_STEP = "      - if: contains(needs.*.result, 'failure') || contains(needs.*.result, 'cancelled')\n        run: exit 1\n";
const NEW_OK_STEP = `      - name: ${OK_NEEDS_STEP.name}\n        env:\n          NEEDS: \${{ toJSON(needs) }}\n        run: ${OK_NEEDS_STEP.run}\n`;
const REAL_GPUI = readFileSync(join(REPO_ROOT, GPUI), 'utf8');
const OK_JOBS = [['server-ok', REAL_SERVER], ['desktop-gpui-ok', REAL_GPUI]].map(([name, text]) => ({ name, text, job: yaml.load(text).jobs[name] }));
/** An ok job's problems after `change` to its workflow: server-ok in the server fixture, desktop-gpui-ok in the real file. */
const okProblems = (name, change) => (name === 'server-ok' ? checkWorkflow(fixture(change(GOOD))) : gpuiProblems(change));

test('the_ok_jobs_pass_only_on_success_or_skipped', () => {
  assert.equal(spawnSync('jq', ['--version']).status, 0, 'jq is needed here: the ok jobs run their rule in jq, as on the runner image');
  // One rule, in the same words: the step the checker builds from conclusionOf's list, in both workflows.
  assert.deepEqual(PASSING_RESULTS, ['success', 'skipped']);
  assert.equal(OK_NEEDS_RULE, 'length == 1 and (.[0] | type == "object" and all(.[]; .result == "success" or .result == "skipped") and any(.[]; .result == "success"))');
  for (const { name, text, job } of OK_JOBS) {
    assert.deepEqual(job.steps[0], OK_NEEDS_STEP, `${name}: the first step is the needs rule`);
    assert.ok(text.includes(NEW_OK_STEP), `${name}: the same words`);
    assert.ok(!JSON.stringify(job).includes('needs.*.result'), `${name}: nothing left of the two-word test`);
    assert.ok(job.steps.every((step) => step.uses === undefined), `${name}: no checkout and no other action`);
  }
  // The checker accepts both as committed, and the fixture with the new step.
  assert.deepEqual(checkServerWorkflow(REPO_ROOT), []);
  assert.deepEqual(checkDesktopGpuiWorkflow(REPO_ROOT), []);
  assert.deepEqual(checkWorkflow(fixture(GOOD)).filter((p) => p.includes('"server-ok"')), []);
  for (const { name } of OK_JOBS) {
    // The old step alone, and the old step beside the new one.
    assertReported(okProblems(name, (text) => mustChange(text, NEW_OK_STEP, OLD_OK_STEP)), `job "${name}" uses the old two-word test`);
    assertReported(okProblems(name, (text) => mustChange(text, NEW_OK_STEP, NEW_OK_STEP + OLD_OK_STEP)), `job "${name}" uses the old two-word test`);
    for (const [what, from, to] of [
      ['a third passing word', ' or .result == "skipped")', ' or .result == "skipped" or .result == "abandoned")'],
      ['a denylist again', OK_NEEDS_RULE, 'all(.[]; .result != "failure" and .result != "cancelled")'],
      ['nothing succeeded', ' and any(.[]; .result == "success")', ''],
      ['jq without -e', "run: jq -es '", "run: jq -s '"],
      ['results that are not the needs', 'NEEDS: ${{ toJSON(needs) }}', "NEEDS: '{}'"],
      ['a condition on the step', `      - name: ${OK_NEEDS_STEP.name}\n`, `      - name: ${OK_NEEDS_STEP.name}\n        if: github.event_name == 'push'\n`],
      ['the step gone', NEW_OK_STEP, ''],
      ['a step after it', '      - run: echo ok\n', '      - run: exit 0\n      - run: echo ok\n'],
    ]) {
      const change = (text) => { const at = text.indexOf(`\n  ${name}:\n`); assert.ok(at >= 0, name); return text.slice(0, at) + mustChange(text.slice(at), from, to); };
      const problems = okProblems(name, change);
      assert.ok(problems.some((p) => p.includes(`job "${name}" must pass only when every needed job ended success or skipped`)), `${name}, ${what}:\n${problems.join('\n')}`);
    }
  }
  // The step itself, run as the runner runs it, agrees with conclusionOf on every table: one rule.
  const tables = [
    ['success'], ['success', 'skipped'], ['success', 'skipped', 'skipped'], ['skipped'], ['skipped', 'skipped'], [],
    ['success', 'failure'], ['success', 'cancelled'], ['success', 'abandoned'], ['success', ''], ['success', 'neutral'],
    ['success', 'timed_out'], ['success', 'Success'], ['success', ' success'], ['abandoned'], ['skipped', 'abandoned'],
    // The NEEDS_RESULTS lines the two attempts of run 51562972317 logged.
    'success success success abandoned success abandoned success success'.split(' '),
    'success success success abandoned success success success success'.split(' '),
  ];
  for (const { name, job } of OK_JOBS) {
    for (const results of tables) {
      const needs = Object.fromEntries(results.map((result, i) => [`job-${i}`, { result, outputs: {} }]));
      assert.equal(okJobPasses(job, needs, MAIN_PUSH) ? 'success' : 'failure', conclusionOf(results), `${name} on ${JSON.stringify(results)}`);
    }
    // Each real need in turn, abandoned: what a job that never got a runner reports.
    const results = (over = {}) => Object.fromEntries(job.needs.map((need) => [need, { result: over[need] ?? 'success', outputs: {} }]));
    assert.equal(okJobPasses(job, results(), MAIN_PUSH), true, `${name}: every need green`);
    for (const need of job.needs) {
      assert.equal(okJobPasses(job, results({ [need]: 'abandoned' }), MAIN_PUSH), false, `${name}: ${need} abandoned`);
    }
  }
  // Anything jq cannot read as the needs fails the step: an empty value, no JSON, a need without a result.
  for (const needs of ['', 'null', 'not json', '{"changes":{"result":"success"}', '{"changes":{}}', '{"changes":null}', '{"changes":"success"}', '{}']) {
    assert.notEqual(runNeedsStep(OK_NEEDS_STEP, needs).status, 0, `passed on ${JSON.stringify(needs)}`);
  }
  assert.equal(runNeedsStep(OK_NEEDS_STEP, '{"changes":{"result":"success"}}').status, 0);
});

// Task 1's review, Minor 1: jq read `$NEEDS` as a stream of JSON texts and `-e` judged the last output. An array of needs
// passed, and so did two objects with the good one last, though resultsOfNeeds calls both unreadable. `toJSON(needs)` is
// always one object; the rule now requires one, so the step and the script agree on every text
// `toJSON` can write. (jq also reads a byte-order mark, NaN, 01 and .5, which JSON.parse refuses and toJSON never writes.)
test('the_ok_rule_refuses_text_that_is_not_one_object', () => {
  assert.equal(spawnSync('jq', ['--version']).status, 0, 'jq is needed here: the ok jobs run their rule in jq, as on the runner image');
  const good = '{"changes":{"result":"success"}}';
  const bad = '{"gpui":{"result":"failure"}}';
  const notOneObject = [
    ['an array of needs', '[{"result":"success"}]'],
    ['an array holding the needs object', `[${good}]`],
    ['two objects, the good one last', `${bad}\n${good}`],
    ['two objects on one line, the good one last', `${bad} ${good}`],
    ['two good objects', `${good}\n${good}`],
    ['an object and then an array', `${good}\n[]`],
    ['null and then an object', `null\n${good}`],
    ['a string', '"success"'],
    ['a number', '1'],
    ['true', 'true'],
  ];
  // The step each workflow really carries, not only the checker's copy of it.
  for (const { name, job } of OK_JOBS) {
    for (const [what, text] of notOneObject) {
      assert.notEqual(runNeedsStep(job.steps[0], text).status, 0, `${name} passed on ${what}: ${JSON.stringify(text)}`);
      assert.equal(conclusionOf(resultsOfNeeds(text)), 'failure', `resultsOfNeeds reads ${what}`);
    }
    // One object passes as before, on one line and printed over several, as toJSON prints it.
    assert.equal(runNeedsStep(job.steps[0], good).status, 0, name);
    assert.equal(runNeedsStep(job.steps[0], { changes: { result: 'success', outputs: {} }, gpui: { result: 'skipped', outputs: {} } }).status, 0, name);
  }
  // One rule in two languages: the step and conclusionOf(resultsOfNeeds(text)) give the same verdict on every text
  // `toJSON` can write, and on these that it cannot.
  const texts = [
    ...notOneObject.map(([, text]) => text), good, bad, '', ' ', 'null', 'not json', '{}', '[]', '{"changes":{"result":"success"}',
    '{"changes":{}}', '{"changes":null}', '{"changes":"success"}', '{"changes":["success"]}', '{"changes":7}',
    '{"a":{"result":"success"},"b":{"result":"skipped"}}', '{"a":{"result":"skipped"}}', '{"a":{"result":"success"},"b":{"result":"abandoned"}}',
    '{"a":{"result":"success"},"b":{"result":""}}', '{"a":{"result":"success"},"b":{"result":null}}',
  ];
  for (const text of texts) {
    assert.equal(runNeedsStep(OK_NEEDS_STEP, text).status === 0 ? 'success' : 'failure', conclusionOf(resultsOfNeeds(text)), `the step and the script disagree on ${JSON.stringify(text)}`);
  }
  // The checker holds both ok jobs to the one-object form: a rule that reads the stream, or the last output, is refused.
  for (const { name } of OK_JOBS) {
    for (const [what, from, to] of [
      ['the stream read text by text', "run: jq -es '", "run: jq -e '"],
      ['any number of texts', 'length == 1 and ', ''],
      ['any JSON value', 'type == "object" and ', ''],
    ]) {
      const change = (text) => { const at = text.indexOf(`\n  ${name}:\n`); assert.ok(at >= 0, name); return text.slice(0, at) + mustChange(text.slice(at), from, to); };
      const problems = okProblems(name, change);
      assert.ok(problems.some((p) => p.includes(`job "${name}" must pass only when every needed job ended success or skipped`)), `${name}, ${what}:\n${problems.join('\n')}`);
    }
  }
});

// The share frame-rate budgets, run with a cargo that misses the ones it is told to.
const FPS_FLAGS = 'cargo test -p dilla-desktop --test share --locked -- --ignored --exact --test-threads=1';
const FPS_NAME_60 = 'a_60_fps_share_reaches_the_viewer_at_60_fps';
const FPS_NAME_30 = 'a_30_fps_share_reaches_the_viewer_at_30_fps';
const FPS_WARN_60 = /^::warning title=Share frame rate::the 60 fps share budget was missed/;
const FPS_WARN_30 = /^::warning title=Share frame rate::the 30 fps share budget was missed/;
const FPS_ERROR_30 = /^::error title=Share frame rate::the 30 fps share budget was missed in the nightly tier/;
const FPS_FAILS_NOW = /^the 30 fps share budget was missed in the nightly tier \(the error above\): the step fails now/;
const FPS_RULE = 'the 30 fps share frame-rate budget must fail its step in the nightly tier';
/** The cargo call a step line makes, without the word `cargo`, as the stub logs it; null for a line that makes none. */
const cargoCallOf = (line) => /^(?:if ! )?cargo (.*?)(?:; then| \|\| .*)?$/.exec(line.trim())?.[1] ?? null;
/**
 * Runs `script` as the runner runs a `shell: bash` step, in `tier`, with a cargo that logs its arguments, misses the
 * budgets it is told to (the calls that name one after `--exact`: the plain ignored run names both to `--skip` them)
 * and fails the call whose arguments hold `failing`. Returns the exit status, the cargo calls in order and the lines
 * printed.
 */
function runWithStubCargo(script, tier, { missed60 = false, missed30 = false, failing = '' } = {}) {
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-fps-'));
  writeFileSync(join(dir, 'cargo'), `#!/bin/sh\nprintf '%s\\n' "$*" >> "$CARGO_LOG"\ncase "$*" in\n  *--exact*${FPS_NAME_60}) exit "$EXIT_60" ;;\n  *--exact*${FPS_NAME_30}) exit "$EXIT_30" ;;\nesac\nif [ -n "$FAILING" ]; then case "$*" in *"$FAILING"*) exit 101 ;; esac; fi\nexit 0\n`, { mode: 0o755 });
  const log = join(dir, 'cargo.log');
  writeFileSync(log, '');
  const env = { PATH: `${dir}:${process.env.PATH}`, CARGO_LOG: log, EXIT_60: missed60 ? '101' : '0', EXIT_30: missed30 ? '101' : '0', FAILING: failing, TIER: tier, RUNNER_TEMP: dir };
  const result = spawnSync('bash', ['--noprofile', '--norc', '-eo', 'pipefail', '-c', script], { encoding: 'utf8', env });
  return { status: result.status, calls: readFileSync(log, 'utf8').split('\n').filter(Boolean), out: result.stdout.split('\n').filter(Boolean) };
}
const fpsShows = (out, patterns, what) => { assert.equal(out.length, patterns.length, `${what}: ${out.join(' | ')}`); patterns.forEach((re, i) => assert.match(out[i], re, what)); };

// The share frame-rate budgets ended in `|| echo "::warning …"`, so they gated nothing in any tier. Now the 30 fps budget
// can fail the nightly tier and the 60 fps budget cannot: its figure depends on the runner's CPU (it missed in 7 of the
// 8 nightly-tier runs of 20 to 24 December 2026, the 30 fps budget in none).
test('the_frame_rate_budgets_fail_the_nightly_tier', () => {
  const FLAGS = FPS_FLAGS;
  const NAME_60 = FPS_NAME_60;
  const NAME_30 = FPS_NAME_30;
  // The selection and the flags are the ones the single call had; each budget now has a call of its own.
  // The 60 fps call also prints the figures of a run that meets the budget (libtest shows a passing test's output only with
  // --show-output), so its trend can be read.
  assert.equal(GPUI_SHARE_FPS_60, `${FLAGS} --show-output ${NAME_60}`);
  assert.equal(GPUI_SHARE_FPS_30, `${FLAGS} ${NAME_30}`);
  for (const call of [GPUI_SHARE_FPS_60, GPUI_SHARE_FPS_30]) assert.equal(REAL_GPUI.split(call).length - 1, 1, `the workflow runs it once: ${call}`);
  assert.ok(!REAL_GPUI.includes(`${NAME_60} ${NAME_30}`), 'no call runs both budgets');
  // The workflow's own lines, and above them the reason the 60 fps budget only warns.
  const step = yaml.load(REAL_GPUI).jobs['gpui-linux'].steps.find((s) => s.name === 'Run the ignored tests (Linux, desktop)');
  assert.equal(step.shell, 'bash');
  const lines = step.run.split('\n');
  const at = lines.indexOf(GPUI_SHARE_FPS_LINES[0]);
  assert.deepEqual(lines.slice(at, at + GPUI_SHARE_FPS_LINES.length), GPUI_SHARE_FPS_LINES);
  assert.deepEqual(lines.slice(at - GPUI_SHARE_FPS_COMMENT.length, at), GPUI_SHARE_FPS_COMMENT);
  assert.match(GPUI_SHARE_FPS_COMMENT.join('\n'), /The 60 fps figure depends on the runner's CPU/);

  // Those lines and the step's last line, run as the runner runs a `shell: bash` step.
  const script = `${GPUI_SHARE_FPS_LINES.join('\n')}\necho the step went on\n${GPUI_SHARE_FPS_END}\n`;
  const run = (tier, missed60, missed30) => {
    const result = runWithStubCargo(script, tier, { missed60, missed30 });
    // Both budgets are measured every time, each once and alone, also on a night the 30 fps budget fails.
    assert.deepEqual(result.calls, [cargoCallOf(GPUI_SHARE_FPS_30), cargoCallOf(GPUI_SHARE_FPS_60)], `${tier}: each budget ran once, alone`);
    return result;
  };
  const WENT_ON = /^the step went on$/;
  for (const tier of ['nightly', 'pr', 'release']) {
    // Both met: silence. The 60 fps budget missed alone: a warning in every tier, the nightly included.
    const met = run(tier, false, false);
    assert.equal(met.status, 0, tier);
    fpsShows(met.out, [WENT_ON], `${tier}, both met`);
    const only60 = run(tier, true, false);
    assert.equal(only60.status, 0, `a missed 60 fps budget never fails the step (${tier})`);
    fpsShows(only60.out, [FPS_WARN_60, WENT_ON], `${tier}, 60 fps missed`);
  }
  // The 30 fps budget missed: the nightly tier fails, with or without a 60 fps miss beside it.
  const nightly30 = run('nightly', false, true);
  assert.equal(nightly30.status, 1, 'a missed 30 fps budget fails the step in the nightly tier');
  fpsShows(nightly30.out, [FPS_ERROR_30, WENT_ON, FPS_FAILS_NOW], 'nightly, 30 fps missed');
  const nightlyBoth = run('nightly', true, true);
  assert.equal(nightlyBoth.status, 1);
  fpsShows(nightlyBoth.out, [FPS_ERROR_30, FPS_WARN_60, WENT_ON, FPS_FAILS_NOW], 'nightly, both missed');
  for (const tier of ['pr', 'release']) {
    const only30 = run(tier, false, true);
    assert.equal(only30.status, 0, `a missed 30 fps budget is a warning in the ${tier} tier`);
    fpsShows(only30.out, [FPS_WARN_30, WENT_ON], `${tier}, 30 fps missed`);
    const both = run(tier, true, true);
    assert.equal(both.status, 0);
    fpsShows(both.out, [FPS_WARN_30, FPS_WARN_60, WENT_ON], `${tier}, both missed`);
  }

  // $TIER is `nightly` exactly where nightly-report's tier test holds (a job `if` cannot read env, so it repeats it).
  const reportTier = "github.event_name == 'schedule' || (github.event_name == 'workflow_dispatch' && inputs.tier == 'nightly')";
  assert.ok(GPUI_NIGHTLY_REPORT_IF.includes(`(${reportTier})`));
  assert.equal(yaml.load(REAL_GPUI).env.TIER, `\${{ ${TIER_EXPR} }}`);
  for (const [event_name, tier] of [['schedule', ''], ['workflow_dispatch', 'nightly'], ['workflow_dispatch', 'release'], ['pull_request', ''], ['push', '']]) {
    const ctx = { github: { event_name }, inputs: { tier } };
    assert.equal(evalExpression(TIER_EXPR, ctx, true) === 'nightly', evalExpression(reportTier, ctx), `${event_name} ${tier}`);
  }

  // The checker refuses every other shape: a 30 fps budget that can only warn in the nightly tier, and a 60 fps budget
  // that can fail a tier.
  const I = '          ';
  const block = GPUI_SHARE_FPS_LINES.map((line) => `${I}${line}\n`).join('');
  const block30 = GPUI_SHARE_FPS_LINES.slice(0, -1).map((line) => `${I}${line}\n`).join('');
  const line60 = `${I}${GPUI_SHARE_FPS_LINES.at(-1)}\n`;
  assert.equal(block, block30 + line60);
  const warning = (fps) => `echo "::warning title=Share frame rate::the ${fps} fps share budget was missed on this runner; the numbers are in the test output"`;
  // A call gated the way the 30 fps budget is: a miss recorded in the nightly tier, a warning in the others.
  const gated = (call, fps) => block30.replace(GPUI_SHARE_FPS_30, call).replaceAll('the 30 fps share budget', `the ${fps} fps share budget`);
  for (const [what, from, to] of [
    ['one call for both, a warning in every tier (as before 2026-12-24)', block, `${I}${FLAGS} ${NAME_60} ${NAME_30} || echo "::warning title=Share frame rate::a share frame-rate budget was missed on this runner; the numbers are in the test output"\n`],
    ['one call for both that fails the nightly tier, so the 60 fps budget gates', block, gated(`${FLAGS} ${NAME_60} ${NAME_30}`, 60)],
    ['the 60 fps budget gates the nightly tier too', line60, gated(GPUI_SHARE_FPS_60, 60).replace(`${I}missed_30_fps=\n`, '')],
    ['the two budgets swapped: 60 fps gates, 30 fps warns', block, gated(GPUI_SHARE_FPS_60, 60) + `${I}${GPUI_SHARE_FPS_30} || ${warning(30)}\n`],
    ['the 60 fps budget with no fallback: a miss fails every tier', line60, `${I}${GPUI_SHARE_FPS_60}\n`],
    ['the 30 fps budget only warns', block30, `${I}${GPUI_SHARE_FPS_30} || ${warning(30)}\n`],
    ['the 30 fps miss not recorded in the nightly tier', `${I}    missed_30_fps=1\n`, ''],
    ['the release tier in place of the nightly', '[ "$TIER" = nightly ]', '[ "$TIER" = release ]'],
    ['never', '[ "$TIER" = nightly ]', 'false'],
    ['the 60 fps budget not run', line60, ''],
    ['the 30 fps budget not run', block30, ''],
    ['a second, forgiving run of the 30 fps budget', block, `${block}${I}${GPUI_SHARE_FPS_30} || ${warning(30)}\n`],
  ]) {
    assert.notEqual(to, from, what);
    const problems = gpuiProblems((text) => mustChange(text, from, to));
    assert.ok(problems.some((p) => p.includes(FPS_RULE) && p.includes('the 60 fps budget must only warn in every tier')), `${what}:\n${problems.join('\n')}`);
  }
  assert.deepEqual(gpuiProblems((text) => text).filter((p) => p.includes('frame-rate')), []);
});

// Task 1's review, Minors 3 and 4. The nightly gates on the 30 fps budget because it held in eight runs, and in those
// runs it was measured before the 60 fps one: so it is measured first again. And a miss in the nightly tier ended the
// step there, so the four suites after it never ran on such a night: now the miss is recorded and the step fails at
// its last line.
test('the_30_fps_budget_runs_first_and_a_miss_fails_at_the_end_of_the_step', () => {
  const step = yaml.load(REAL_GPUI).jobs['gpui-linux'].steps.find((s) => s.name === 'Run the ignored tests (Linux, desktop)');
  assert.equal(step.shell, 'bash');
  const lines = step.run.trimEnd().split('\n');
  // Both calls keep their selection and flags; only their order changed.
  assert.equal(GPUI_SHARE_FPS_30, `${FPS_FLAGS} ${FPS_NAME_30}`);
  assert.equal(GPUI_SHARE_FPS_60, `${FPS_FLAGS} --show-output ${FPS_NAME_60}`);
  const at30 = lines.findIndex((line) => line.includes(GPUI_SHARE_FPS_30));
  const at60 = lines.findIndex((line) => line.includes(GPUI_SHARE_FPS_60));
  assert.ok(at30 >= 0 && at60 >= 0, 'the step runs both budgets');
  assert.ok(at30 < at60, 'the 30 fps budget is measured before the 60 fps one');
  assert.equal(lines.at(-1), GPUI_SHARE_FPS_END, 'the last line of the step fails it on a recorded miss');
  const following = lines.slice(at60 + 1, -1);
  assert.ok(following.length >= 4 && following.every((line) => line.startsWith('cargo test ')), `suites follow the budgets:\n${following.join('\n')}`);

  // The whole step, as the workflow carries it. Every cargo call of the step, in the step's order:
  const everyCall = lines.map(cargoCallOf).filter((call) => call !== null);
  const call30 = cargoCallOf(GPUI_SHARE_FPS_30);
  const call60 = cargoCallOf(GPUI_SHARE_FPS_60);
  assert.ok(everyCall.indexOf(call30) >= 0 && everyCall.indexOf(call30) < everyCall.indexOf(call60));
  const run = (tier, options) => runWithStubCargo(step.run, tier, options);
  for (const tier of ['nightly', 'pr', 'release']) {
    const met = run(tier);
    assert.equal(met.status, 0, tier);
    assert.deepEqual(met.calls, everyCall, `${tier}: every line ran once, the 30 fps budget before the 60 fps one`);
    assert.deepEqual(met.out, [], `${tier}, both met`);
    // The 60 fps budget never fails the step, in any tier.
    const only60 = run(tier, { missed60: true });
    assert.equal(only60.status, 0, `a missed 60 fps budget never fails the step (${tier})`);
    assert.deepEqual(only60.calls, everyCall, tier);
    fpsShows(only60.out, [FPS_WARN_60], `${tier}, 60 fps missed`);
  }
  // A miss in the nightly tier: the error is printed where it happens, every line after it still runs (the 60 fps
  // budget and the suites that follow), and the step fails at its last line.
  for (const missed60 of [false, true]) {
    const missed = run('nightly', { missed30: true, missed60 });
    assert.deepEqual(missed.calls, everyCall, 'the lines after a 30 fps miss ran');
    assert.deepEqual(missed.calls.slice(missed.calls.indexOf(call60) + 1), following.map(cargoCallOf), 'the suites after the budgets ran');
    assert.equal(missed.status, 1, 'and the step failed at its end');
    fpsShows(missed.out, missed60 ? [FPS_ERROR_30, FPS_WARN_60, FPS_FAILS_NOW] : [FPS_ERROR_30, FPS_FAILS_NOW], `nightly, 30 fps missed${missed60 ? ' with 60 fps' : ''}`);
  }
  // In the pr and release tiers a miss stays a warning, and nothing fails at the end.
  for (const tier of ['pr', 'release']) {
    const missed = run(tier, { missed30: true });
    assert.equal(missed.status, 0, tier);
    assert.deepEqual(missed.calls, everyCall, tier);
    fpsShows(missed.out, [FPS_WARN_30], `${tier}, 30 fps missed`);
  }
  // Carrying the miss to the end hides no other failure: a suite after the budgets that fails still ends the step
  // there, with its own status, on a night the budget was met and on one it was missed.
  const failing = cargoCallOf(following.at(-2));
  for (const missed30 of [false, true]) {
    const broke = run('nightly', { missed30, failing });
    assert.equal(broke.status, 101, `a failing suite fails the step (30 fps ${missed30 ? 'missed' : 'met'})`);
    assert.deepEqual(broke.calls, everyCall.slice(0, everyCall.indexOf(failing) + 1), 'the step stopped at the failing suite');
  }

  // The checker holds the step to that shape.
  const I = '          ';
  const block30 = GPUI_SHARE_FPS_LINES.slice(0, -1).map((line) => `${I}${line}\n`).join('');
  const line60 = `${I}${GPUI_SHARE_FPS_LINES.at(-1)}\n`;
  const end = `${I}${GPUI_SHARE_FPS_END}\n`;
  const suites = following.map((line) => `${I}${line}\n`).join('');
  assert.ok(REAL_GPUI.includes(block30 + line60 + suites + end), 'the budgets, the suites and the last line, in that order');
  for (const [what, from, to] of [
    ['the 60 fps budget measured first', block30 + line60, line60 + block30],
    ['a miss that ends the step at once', `${I}    missed_30_fps=1\n`, `${I}    exit 1\n`],
    ['a miss that is recorded and ends the step at once', `${I}    missed_30_fps=1\n`, `${I}    missed_30_fps=1; exit 1\n`],
    ['no last line that fails the step', end, ''],
    ['the failing line before the suites that follow', suites + end, end + suites],
    ['the record cleared before the last line', end, `${I}missed_30_fps=\n${end}`],
    ['a last line that cannot fail', end, end.replace('exit 1', 'exit 0')],
    ['a last line that reads another record', end, end.replace('"$missed_30_fps"', '"$missed_60_fps"')],
    ['the step left early, green, before the last line', end, `${I}exit 0\n${end}`],
  ]) {
    assert.notEqual(to, from, what);
    const problems = gpuiProblems((text) => mustChange(text, from, to));
    assert.ok(problems.some((p) => p.includes(FPS_RULE) && p.includes('at the end of the step') && p.includes('the 30 fps one first')), `${what}:\n${problems.join('\n')}`);
  }
  assert.deepEqual(gpuiProblems((text) => text).filter((p) => p.includes('frame-rate')), []);
});

test('the desktop-gpui workflow as committed has no problems', () => {
  assert.deepEqual(checkDesktopGpuiWorkflow(REPO_ROOT), []);
  const cli = spawnSync(process.execPath, [SCRIPT_PATH, releaseRoot({ [GPUI]: (text) => text.replace('go build -tags dilla_testhost -o "target/dilla-testhost$exe"', 'true') })], { encoding: 'utf8' });
  assert.notEqual(cli.status, 0, 'wired into the CLI');
  assert.match(cli.stderr, /desktop-gpui\.yml/);
});

test('the desktop-gpui token test, test-host build and --ignored runs are each pinned', () => {
  for (const [name, held] of Object.entries(GPUI_PINNED_STEPS)) {
    // The checker holds a step without its commit; the workflow has one.
    const step = held.replace(/([\w./-]+)@<commit>/g, (_, action) => use(action));
    const problems = gpuiProblems((text) => { assert.ok(text.includes(indent(step)), name); return text.replace(indent(step), ''); });
    assert.ok(problems.some((p) => p.includes(`the ${name} step`)), `${name}: ${problems.join('|')}`);
  }
  for (const dropped of ['cargo test -p dilla-client --test sync --locked -- --ignored', 'cargo test -p dilla-client --test gateway --locked -- --ignored',
    // A Go-only pull request runs only the client shard, so these two are named there (JS leftovers task 1).
    'cargo test -p dilla-client --lib --locked -- --exact sync::route::tests::route_table_covers_the_servers_ops | one_passed',
    'cargo test -p dilla-client --test gateway --locked -- --exact negotiation_preferences_are_the_servers | one_passed']) {
    assert.ok(gpuiProblems((text) => mustChange(text, `          ${dropped}\n`, '')).some((p) => p.includes('the ignored step')), dropped);
  }
});

test('the desktop-gpui macOS call tests are pinned: the app voice suite, the macOS guard, the BlackHole hash', () => {
  for (const [what, from, to] of [
    ['the dilla-desktop voice line', '          cargo test -p dilla-desktop --test voice --test ring --locked -- --ignored --skip parity_\n', ''],
    ['the two-client voice line', '          cargo test -p dilla-client --test voice --test ring --locked -- --ignored\n', ''],
    ['the macOS guard', "      - name: Run the call tests (macOS)\n        if: runner.os == 'macOS' && env.TIER != 'pr' && !cancelled()", '      - name: Run the call tests (macOS)\n        if: ${{ !cancelled() }}'],
    ['the tier guard', "      - name: Run the call tests (macOS)\n        if: runner.os == 'macOS' && env.TIER != 'pr' && !cancelled()", "      - name: Run the call tests (macOS)\n        if: runner.os == 'macOS' && !cancelled()"],
    // #178: blocking since a week green on macOS (32 of 32 runs from 2026-11-21); report-only again is reported.
    ['blocking', "      - name: Run the call tests (macOS)\n        if: runner.os == 'macOS' && env.TIER != 'pr' && !cancelled()\n", "      - name: Run the call tests (macOS)\n        if: runner.os == 'macOS' && env.TIER != 'pr' && !cancelled()\n        continue-on-error: true\n"],
    ['the BlackHole hash', 'BLACKHOLE_SHA256: 57b540f27a3e29c37e310e01bee0fdfab76733087e47f997ef9dccf851400dcf', 'BLACKHOLE_SHA256: 0000'],
  ]) {
    const problems = gpuiProblems((text) => { assert.ok(text.includes(from), what); return text.replace(from, to); });
    assert.ok(problems.some((p) => /the mac(Calls|Audio) step/.test(p)), `${what}: ${problems.join('|')}`);
  }
});

test('the gpui-linux shards install every font the golden screens are drawn with', () => {
  for (const font of GPUI_RENDER_FONTS) {
    const problems = gpuiProblems((text) => { assert.equal(text.split(` ${font}`).length, 2, font); return text.replace(` ${font}`, ''); });
    assert.ok(problems.some((p) => p.includes(`must install ${font}`)), font);
  }
  assert.ok(gpuiProblems((text) => mustChange(text, `          ${GPUI_RENDER_FONT_LEFT_OUT}\n`, '')).some((p) => p.includes('must leave out a recommended font')));
});

// The step's own shell (GitHub's `shell: bash`), with a cargo that prints what libtest prints.
test('the client shard fails when a test it names no longer runs', () => {
  const run = yaml.load(readFileSync(join(REPO_ROOT, GPUI), 'utf8')).jobs['gpui-linux'].steps.find((s) => s.name === 'Run the ignored tests (Linux, client)').run;
  const lines = run.split('\n');
  const script = lines.slice(0, lines.findLastIndex((l) => l.endsWith('| one_passed')) + 1).join('\n');
  const result = (passed, failed = 0) => `test result: ${failed ? 'FAILED' : 'ok'}. ${passed} passed; ${failed} failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.01s`;
  const go = (first, second, code = 0) => {
    const dir = mkdtempSync(join(tmpdir(), 'dilla-one-passed-'));
    try {
      const cargo = `cargo() { case "$*" in *"--exact sync::route::tests::"*) echo "${first}"; return ${code};; *) echo "${second}";; esac; }\n`;
      return spawnSync('bash', ['--noprofile', '--norc', '-eo', 'pipefail', '-c', cargo + script], { env: { ...process.env, RUNNER_TEMP: dir }, encoding: 'utf8' });
    } finally { rmSync(dir, { recursive: true, force: true }); }
  };
  assert.equal(go(result(1), result(1)).status, 0);
  for (const [what, r] of [['the first matches nothing', go(result(0), result(1))], ['the second matches nothing', go(result(1), result(0))], ['ten tests ran', go(result(10), result(1))]]) {
    assert.notEqual(r.status, 0, what);
    assert.match(r.stdout, /::error::the named test did not run/, what);
  }
  assert.notEqual(go(result(1), result(1), 101).status, 0, "cargo's own failure is kept");
});

test('desktop-gpui.yml installs no npm package', () => {
  for (const [what, from, to] of [
    ['an npm ci', '      - run: rustup show active-toolchain\n', '      - run: npm ci\n      - run: rustup show active-toolchain\n'],
    ['npx', '      - run: rustup show active-toolchain\n', '      - run: npx esbuild\n      - run: rustup show active-toolchain\n'],
    ['the npm cache', '          node-version-file: .nvmrc\n', '          node-version-file: .nvmrc\n          cache: npm\n'],
  ]) assert.ok(gpuiProblems((text) => mustChange(text, from, to)).some((p) => p.includes('must not install npm packages')), what);
});

/**
 * The calls nodeImports cannot follow, by file: a program or a module named at run time. `calls` is how many of them the file
 * has, `starts` the files of this repository they reach, which are walked too. A new one fails the test below, so a person
 * looks at what it starts and writes it here.
 */
const UNFOLLOWED = {
  // The command it retries is in the workflow's own text, which is walked.
  'scripts/retry-on.mjs': { calls: 1, starts: [] },
  // `go test` and test binaries.
  'scripts/go-shard.mjs': { calls: 1, starts: [] },
  // git and gh.
  'scripts/desktop-gpui-gate.mjs': { calls: 1, starts: [] },
  // One helper that runs bash with the packaging script, then ar and rpm on what it made.
  'scripts/desktop-gpui-package-format.mjs': { calls: 1, starts: ['scripts/desktop-gpui-package-linux.sh'] },
  // The string tables, imported by a path built at run time.
  'scripts/gen-gpui-strings.mjs': { calls: 5, starts: ['clients/desktop/strings/en.ts', 'clients/desktop/strings/settingsEditing.ts', 'clients/desktop/strings/desktopOverrides.ts'] },
  // The design tokens and icons, imported by a path built at run time.
  'scripts/gen-gpui-tokens.mjs': { calls: 2, starts: ['clients/desktop/design/tokens.ts', 'clients/desktop/design/icons.ts'] },
  // The phones' scripts, each run by its own test as a command.
  'scripts/gen-phone-design.test.mjs': { calls: 1, starts: ['scripts/gen-phone-design.mjs'] },
  'scripts/check-phone-sources.test.mjs': { calls: 4, starts: ['scripts/check-phone-sources.mjs'] },
  'scripts/phone-shots-list.test.mjs': { calls: 1, starts: ['scripts/phone-shots-list.mjs'] },
  // The engine library check, run by its test through bash on libraries it builds with cc and ar (no package imported).
  'scripts/check-engine-so.test.mjs': { calls: 2, starts: ['scripts/check-engine-so.sh'] },
  // The APK check, run by its test through bash on zips python3 writes, with stand-in tools (no package imported).
  'scripts/check-android-apk.test.mjs': { calls: 2, starts: ['scripts/check-android-apk.sh'] },
  // The engine build's two helpers, run by their test through bash on workspaces and folders it writes (no package imported).
  'scripts/phone-engine-build.test.mjs': { calls: 7, starts: ['scripts/check-engine-features.sh', 'scripts/tree-manifest.sh', 'scripts/lib/pinned-libwebrtc.sh'] },
};

/**
 * What the jobs without an npm install run, over every workflow: `ran` (workflow and job to the files reached), `packages`
 * (each import of an npm package) and `unfollowed` (file to its calls for UNFOLLOWED). From a job's run steps it follows npm
 * scripts, the files they name, the shell scripts' own files, and the static imports of each. `edits` replaces files' texts.
 */
function nodeImports(edits = {}) {
  const read = (file) => edits[file] ?? readFileSync(join(REPO_ROOT, file), 'utf8');
  const isFile = (file) => existsSync(join(REPO_ROOT, file)) && statSync(join(REPO_ROOT, file)).isFile();
  const uncommented = (text) => text.replace(/^\s*#.*$/gm, '');
  const VECTORS = 'packages/protocol-vectors';
  const scriptsOf = (dir) => JSON.parse(read(join(dir, 'package.json'))).scripts;
  const ran = {};
  const packages = new Set();
  const unfollowed = {};
  for (const workflow of readdirSync(join(REPO_ROOT, '.github/workflows'))) {
    for (const [name, job] of Object.entries(yaml.load(read(`.github/workflows/${workflow}`)).jobs)) {
      const steps = (job.steps ?? []).map((step) => uncommented(String(step.run ?? ''))).join('\n');
      if (/\bnpm\s+(?:ci|i|install)\b/.test(steps)) continue;
      const files = new Set();
      const add = (file) => { if (isFile(file)) files.add(file); };
      const npmSeen = new Set();
      const walkText = (text, dir = '') => {
        for (const [path] of text.matchAll(/(?:scripts|clients|internal|packages|deploy|src)\/[\w.*/-]+\.(?:[cm]?js|ts|sh|ps1)\b/g)) {
          const file = join(dir, path);
          if (!file.includes('*')) { add(file); continue; }
          const glob = new RegExp(`^${basename(file).replaceAll('.', '\\.').replaceAll('*', '.*')}$`);
          for (const f of readdirSync(join(REPO_ROOT, dirname(file)))) if (glob.test(f)) add(join(dirname(file), f));
        }
        for (const [call, script] of text.matchAll(/\bnpm\s+(?:run\s+(?:-\S+\s+)*)?([\w:-]+)[^\n;&|]*/g)) {
          const from = /\s(?:-w|--workspaces?)\b/.test(call) ? VECTORS : '';
          const command = scriptsOf(from)[script];
          if (command === undefined || npmSeen.has(`${from}:${script}`)) continue;
          npmSeen.add(`${from}:${script}`);
          walkText(command, from);
        }
      };
      walkText(steps);
      for (const file of files) { // a Set's loop also visits what is added on the way
        const source = read(file);
        if (/\.(?:sh|ps1)$/.test(file)) {
          walkText(uncommented(source));
          for (const [, sibling] of uncommented(source).matchAll(/[/\\]([\w-]+\.(?:sh|ps1|mjs))\b/g)) add(join(dirname(file), sibling));
          continue;
        }
        // child_process under a name of its own, and a createRequire result not called require…: their calls are not found below.
        let calls = [...source.matchAll(/^import\s([^;'"]*?)\bfrom\s+['"](?:node:)?child_process['"]/gm)].filter(([, names]) => !/^\s*\{[^}]*\}\s*$/.test(names) || /\sas\s/.test(names)).length
          + [...source.matchAll(/\b(?:import|require\w*)\(\s*['"`](?:node:)?child_process['"`]/g)].length
          + [...source.matchAll(/\b(\w+)\s*=\s*createRequire\([^)]*\)(?!\s*\()/g)].filter(([, name]) => !name.startsWith('require')).length;
        for (const [, , spec] of source.matchAll(/(?:^(?:import|export)\b[^;'"()]*?\bfrom\s+|^import\s+|\bimport\(\s*|\brequire\w*\(\s*|\bcreateRequire\([^)]*\)\(\s*)(['"`])([^'"`\n]+)\1/gm)) {
          if (isBuiltin(spec)) continue;
          if (!/^[./$]/.test(spec)) packages.add(`${file}: ${spec}`);
          else if (isFile(join(dirname(file), spec))) add(join(dirname(file), spec));
          else calls++; // built at run time, or not a file
        }
        calls += [...source.matchAll(/\bimport\(\s*(?!['"`])/g)].length;
        for (const [, args] of source.matchAll(/(?<!\.)\b(?:spawn|spawnSync|exec|execSync|execFile|execFileSync|fork)\(([^\n]*)/g)) {
          if (/^(?!['"`])|execPath|\.(?:[cm]?js|ts|sh|ps1)\b|['"`](?:node|bash|sh|pwsh|npm|npx)\b/.test(args)) calls++;
        }
        if (calls > 0) unfollowed[file] = calls;
        for (const start of UNFOLLOWED[file]?.starts ?? []) add(start);
      }
      if (files.size > 0) ran[`${workflow} ${name}`] = [...files];
    }
  }
  return { ran, packages: [...packages], unfollowed };
}

test('no job without an npm install runs a script that imports a package: it would fail first on the runner, or at a release', () => {
  const { ran, packages, unfollowed } = nodeImports();
  assert.deepEqual(packages, [], 'add an npm ci to the job, or do without the package');
  assert.deepEqual(unfollowed, Object.fromEntries(Object.entries(UNFOLLOWED).map(([file, { calls }]) => [file, calls])), 'a call this test cannot follow: check what it starts and update UNFOLLOWED');
  // The walk still reaches an npm script's file, one only a packaging script runs, and a TypeScript import.
  for (const [job, file] of [
    ['desktop-gpui.yml gpui', 'scripts/check-log-privacy.mjs'], ['desktop-gpui.yml gpui', 'clients/desktop/strings/roles.ts'],
    ['desktop-gpui.yml gpui', 'scripts/desktop-gpui-aur.mjs'], ['desktop-gpui.yml gpui-win-package', 'scripts/store-identity.mjs'],
    ['desktop-sign.yml build-mac', 'scripts/desktop-third-party.mjs'], ['server.yml vectors', 'packages/protocol-vectors/src/cbor.ts'],
  ]) assert.ok(ran[job]?.includes(file), `${job} reaches ${file}`);
});

test('a package import added to any script a job runs without an npm install is reported', () => {
  for (const file of [
    'scripts/go-shard.mjs', 'scripts/desktop-gpui-gate.mjs', 'scripts/desktop-gpui-release-notes.mjs', 'scripts/desktop-gpui-pages.mjs',
    'scripts/pages-branch.mjs', 'scripts/releases-feed.mjs', 'scripts/msstore-submit.mjs', 'scripts/server-release-notes.mjs',
    'scripts/check-release-notes.mjs', 'scripts/desktop-gpui-win-bridge.mjs', 'scripts/desktop-gpui-linux-deps.mjs', 'scripts/retry-on.mjs',
  ]) {
    const source = readFileSync(join(REPO_ROOT, file), 'utf8');
    assert.deepEqual(nodeImports({ [file]: `${source}\nimport yaml from 'js-yaml';\n` }).packages, [`${file}: js-yaml`], file);
  }
  const file = 'scripts/retry-on.mjs';
  const source = readFileSync(join(REPO_ROOT, file), 'utf8');
  for (const line of ["import 'js-yaml';", "const y = await import('js-yaml');", 'const y = await import(`js-yaml`);', "const y = createRequire(import.meta.url)('js-yaml');"]) {
    assert.deepEqual(nodeImports({ [file]: `${source}\n${line}\n` }).packages, [`${file}: js-yaml`], line);
  }
  for (const line of ['await import(name);', 'await import(`./${name}.mjs`);', "spawnSync(process.execPath, ['scripts/child.mjs']);", "spawnSync('node', [", 'fork(child);']) {
    assert.equal(nodeImports({ [file]: `${source}\n${line}\n` }).unfollowed[file], UNFOLLOWED[file].calls + 1, line);
  }
  // child_process under a name of its own, and a require under another: their calls are not read, so the name counts.
  for (const line of [
    "import cp from 'node:child_process';", "import * as cp from 'child_process';", "import cp, { spawn } from 'node:child_process';", "import { spawnSync as start } from 'node:child_process';", "import {\n  spawn,\n  fork as start,\n} from 'node:child_process';",
    "const cp = await import('node:child_process');", "const cp = require('child_process');", 'const load = createRequire(import.meta.url);',
  ]) assert.equal(nodeImports({ [file]: `${source}\n${line}\n` }).unfollowed[file], UNFOLLOWED[file].calls + 1, line);
  for (const line of ["import { spawnSync, execFileSync } from 'node:child_process';", 'const require2 = createRequire(import.meta.url);', 'const requireHere = createRequire(import.meta.url);']) {
    assert.equal(nodeImports({ [file]: `${source}\n${line}\n` }).unfollowed[file], UNFOLLOWED[file].calls, line);
  }
});

test('the Linux notification test keeps its private session bus and its Linux guard', () => {
  for (const [what, from, to] of [
    ['the private bus', 'run: dbus-run-session -- env DILLA_PRIVATE_BUS=1 cargo test -p gpui-pre-linux', 'run: cargo test -p gpui-pre-linux'],
    ['the opt-in', 'dbus-run-session -- env DILLA_PRIVATE_BUS=1 cargo', 'dbus-run-session -- cargo'],
    ['the Linux guard', "      - name: Linux notifications close and replace by tag (private session bus)\n        if: runner.os == 'Linux' && !cancelled()", '      - name: Linux notifications close and replace by tag (private session bus)\n        if: ${{ !cancelled() }}'],
  ]) {
    const problems = gpuiProblems((text) => { assert.ok(text.includes(from), what); return text.replace(from, to); });
    assert.ok(problems.some((p) => p.includes('the linuxNotifications step')), `${what}: ${problems.join('|')}`);
  }
});

test('the Linux global-menu test keeps its private session bus and its Linux guard', () => {
  for (const [what, from, to] of [
    ['the private bus', 'run: dbus-run-session -- env DILLA_PRIVATE_BUS=1 cargo test -p dilla-desktop', 'run: cargo test -p dilla-desktop'],
    ['the opt-in', 'dbus-run-session -- env DILLA_PRIVATE_BUS=1 cargo test -p dilla-desktop', 'dbus-run-session -- cargo test -p dilla-desktop'],
    ['the Linux guard', "      - name: Linux global menu over D-Bus (private session bus)\n        if: runner.os == 'Linux' && !cancelled()", '      - name: Linux global menu over D-Bus (private session bus)\n        if: ${{ !cancelled() }}'],
  ]) {
    const problems = gpuiProblems((text) => { assert.ok(text.includes(from), what); return text.replace(from, to); });
    assert.ok(problems.some((p) => p.includes('the linuxGlobalMenu step')), `${what}: ${problems.join('|')}`);
  }
});

// `cargo test` drops a passing test's output, so the audio callbacks' measured times were in no log.
test('the audio figures are printed on Linux, right after the plain tests and from their build', () => {
  const steps = yaml.load(REAL_GPUI).jobs.gpui.steps;
  const at = steps.findIndex((step) => step.name === "The audio callbacks' CPU figures (Linux)");
  assert.equal(steps[at].run, 'cargo test $GPUI_CRATES --lib --test audio --locked -- --show-output cpu_budget a_stalled_consumer || echo "::warning title=Audio callbacks::the repeat that prints the figures failed; the cargo test step before this one decides"');
  // The same package list as the step before: another selection has other features, and builds hundreds of crates again.
  assert.equal(steps[at - 1].run, 'cargo test $GPUI_CRATES --locked --no-fail-fast');
  for (const [what, from, to] of [
    ['the printed output', '-- --show-output cpu_budget', '-- cpu_budget'],
    ['one filter gone', 'cpu_budget a_stalled_consumer', 'cpu_budget'],
    ['one package alone', 'cargo test $GPUI_CRATES --lib --test audio', 'cargo test -p dilla-media --test audio'],
    // The step before is the gate: a second miss here would only double the exposure to a slow runner.
    ['a second hard gate', / \|\| echo "::warning title=Audio callbacks::[^\n]*/, ''],
    ['the Linux guard', "CPU figures (Linux)\n        if: runner.os == 'Linux' && !cancelled()", 'CPU figures (Linux)\n        if: ${{ !cancelled() }}'],
  ]) assertReported(gpuiProblems((text) => mustChange(text, from, to)), 'the audioFigures step must be exactly', what);
  // A filter that matches no test runs nothing and passes, so each must name a test that is there.
  assert.deepEqual(audioFigureProblems(REPO_ROOT), []);
  const root = mkdtempSync(join(TEST_ROOT, 'dilla-audio-'));
  assertReported(audioFigureProblems(root), 'cannot read');
  mkdirSync(join(root, dirname(AUDIO_TESTS)), { recursive: true });
  const source = readFileSync(join(REPO_ROOT, AUDIO_TESTS), 'utf8');
  writeFileSync(join(root, AUDIO_TESTS), source.replaceAll('cpu_budget', 'time_budget'));
  assertReported(audioFigureProblems(root), 'names "cpu_budget"');
  writeFileSync(join(root, AUDIO_TESTS), mustChange(source, '#[test]\nfn a_stalled_consumer', 'fn a_stalled_consumer'));
  assertReported(audioFigureProblems(root), 'names "a_stalled_consumer"');
});

// The deb and rpm are first built for real at a release tag, which cannot move: a pull request proves their format.
test('the_linux_job_proves_the_package_format', () => {
  const step = yaml.load(REAL_GPUI).jobs.gpui.steps.find((s) => String(s.run ?? '').includes('desktop-gpui-package-format.mjs'));
  assert.ok(step, 'the gpui job runs the format check');
  assert.equal(step.if, "runner.os == 'Linux' && !cancelled()", 'on Linux only, in every tier');
  const block = indent(GPUI_PINNED_STEPS.linuxPackageFormat);
  const install = '          bash scripts/install-ci-tool.sh nfpm\n';
  for (const [what, from, to] of [
    ['the step', `${block}\n`, ''],
    ['the pinned nfpm', install, ''],
    ['the check', ' node scripts/desktop-gpui-package-format.mjs', ' true'],
    ['a check that cannot fail', 'node scripts/desktop-gpui-package-format.mjs', 'node scripts/desktop-gpui-package-format.mjs || echo skipped'],
    ['the Linux guard', block, block.replace("runner.os == 'Linux' && ", '')],
    ['the pull-request tier', block, block.replace("runner.os == 'Linux'", "runner.os == 'Linux' && env.TIER != 'pr'")],
  ]) {
    const problems = gpuiProblems((text) => mustChange(text, from, to));
    assert.ok(problems.some((p) => p.includes('the linuxPackageFormat step')), `${what}: ${problems.join('|')}`);
  }
});

// Fix round 2 (F, the review's Minor 6). The step runs the script by its path. Started through a path with a link in
// it, the script compared that path with its own as text, found them different, did nothing and exited 0: a check
// that passes without running. GitHub's workspace has no link in it, but the check must not depend on that.
test('the package-format check runs when it is started through a link', { skip: process.platform !== 'linux' }, () => {
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-format-link-'));
  symlinkSync(join(REPO_ROOT, 'scripts'), join(dir, 'scripts'));
  // With an nfpm that does not exist the check cannot pass: by its own path and through the link it fails and says so.
  for (const script of [join(REPO_ROOT, 'scripts', 'desktop-gpui-package-format.mjs'), join(dir, 'scripts', 'desktop-gpui-package-format.mjs')]) {
    const run = spawnSync(process.execPath, [script], { encoding: 'utf8', env: { ...process.env, DILLA_NFPM: join(dir, 'no-such-nfpm'), TMPDIR: dir } });
    assert.equal(run.status, 1, `${script}: ${run.stdout}${run.stderr}`);
    assert.match(run.stderr, /^desktop-gpui-package-format: /m, script);
  }
});

test('the macOS parity and VideoToolbox steps cannot lose a line, their guard or their nightly gate (macOS CI plan)', () => {
  const edits = [
    ['    cargo test -p dilla-desktop --features automation --locked --test video_player_shot\n', '', 'macParity'],
    ["  if: runner.os == 'macOS' && env.TIER != 'pr' && !cancelled()\n  shell: bash\n  run: |\n    cargo test -p dilla-desktop --features automation", "  if: !cancelled()\n  shell: bash\n  run: |\n    cargo test -p dilla-desktop --features automation", 'macParity'],
    ["  if: runner.os == 'macOS' && env.TIER != 'pr' && !cancelled()\n  shell: bash\n  run: cargo test -p dilla-desktop --features webrtc-sys/dilla-video-toolbox", "  if: runner.os == 'macOS' && !cancelled()\n  shell: bash\n  run: cargo test -p dilla-desktop --features webrtc-sys/dilla-video-toolbox", 'macVideoToolbox'],
  ];
  for (const [from, to, name] of edits) {
    const problems = gpuiProblems((text) => { const f = indent(from); assert.ok(text.includes(f), from); return text.replace(f, indent(to)); });
    assert.ok(problems.some((p) => p.includes(`the ${name} step`)), `${from}: ${problems.join('|')}`);
  }
});

const TIER_EXPR = "github.event_name == 'schedule' && 'nightly' || github.event_name == 'workflow_dispatch' && inputs.tier || 'pr'";

test('desktop-gpui runs the Mac call and parity steps only outside the PR tier', () => {
  for (const step of ['Run the call tests (macOS)', 'Run the parity screens (macOS)']) {
    const re = new RegExp(`(- name: ${step.replace(/[()]/g, '\\$&')}\\n\\s+if: )runner\\.os == 'macOS' && env\\.TIER != 'pr' && !cancelled\\(\\)`);
    const problems = gpuiProblems((text) => { assert.ok(re.test(text), step); return text.replace(re, "$1runner.os == 'macOS' && !cancelled()"); });
    assert.ok(problems.length > 0, `${step}: a PR-tier run must be reported`);
  }
});

// Honest labels plan, Task 10. A pull request never listed the Bot shard, so a change to the Bot was first tested after
// it merged. Now the Bot's own area admits the shard to a pull request, and the checker holds gpuiLinuxShards to that:
// no other area, no forced area and no fail-safe answer admits it, and the area changes nothing else.
test('the_bot_shard_is_admitted_to_a_pull_request_only_by_the_bot_area', () => {
  assert.equal(BOT_AREA, 'bot');
  assert.deepEqual(botShardProblems(), []);
  // The real function over every set of outputs a diff of the tracked files can produce.
  const sets = reachableOutputs();
  assert.ok(sets.some((o) => o.bot === true && o.desktop === false) && sets.some((o) => o.bot === true && o.desktop === true), 'Bot changes with and without the desktop area are reachable');
  assert.ok(sets.some((o) => o.bot === false && o.desktop === true) && sets.some((o) => o.bot === false && o['server-contract'] === true && o.desktop === false));
  for (const outputs of sets) {
    const listed = gpuiLinuxShards('pull_request', outputs);
    for (const shard of BOT_SHARDS) assert.equal(listed.includes(shard), outputs.bot === true, JSON.stringify(outputs));
    assert.deepEqual(listed.filter((shard) => !BOT_SHARDS.includes(shard)), gpuiLinuxShards('pull_request', { ...outputs, bot: false }), JSON.stringify(outputs));
  }

  // The checker refuses every other condition for the shard. `real` is gpuiLinuxShards; each stand-in differs in one way.
  const real = gpuiLinuxShards;
  const withBot = (list) => (list.includes('bot') ? list : list.includes('client') ? ['client', ...BOT_SHARDS, ...list.slice(1)] : BOT_SHARDS);
  const ADMITS = 'a pull request must list the Bot shard exactly when the bot area is on';
  for (const [what, shards, needle] of [
    ['the tier gate gone: every pull request lists it', (event, o, opt) => real(event === 'pull_request' ? 'push' : event, o, opt), ADMITS],
    ['the desktop area admits it', (event, o, opt) => (event === 'pull_request' && o.desktop !== false ? withBot(real(event, o, opt)) : real(event, o, opt)), ADMITS],
    ['the server-contract area admits it', (event, o, opt) => (event === 'pull_request' && o['server-contract'] !== false ? withBot(real(event, o, opt)) : real(event, o, opt)), ADMITS],
    ['any code change admits it', (event, o, opt) => (event === 'pull_request' && o.code !== false ? withBot(real(event, o, opt)) : real(event, o, opt)), ADMITS],
    ['no pull request lists it, as before', (event, o, opt) => real(event, { ...o, bot: false }, opt), ADMITS],
    ['the Bot area also brings the desktop shards', (event, o, opt) => (event === 'pull_request' && o.bot === true ? ['client', ...BOT_SHARDS, 'desktop', 'media'] : real(event, o, opt)), 'change no other shard'],
    ['the Bot area replaces the other shards', (event, o, opt) => (event === 'pull_request' && o.bot === true ? BOT_SHARDS : real(event, o, opt)), 'change no other shard'],
    ['the area decides on a push too', (event, o, opt) => real(event, o, opt).filter((shard) => !BOT_SHARDS.includes(shard) || o.bot === true), 'outside a pull request the Bot shard must run whatever the bot area says'],
    ['one Bot shard again', (event, o, opt) => real(event, o, opt).filter((shard) => shard !== 'bot-app'), 'must list every Bot shard (bot, bot-app) or none'],
    ['the second Bot shard in a pull request only', (event, o, opt) => real(event, o, opt).filter((shard) => event === 'pull_request' || shard !== 'bot-app'), 'must list every Bot shard (bot, bot-app) or none'],
    ['the area overrides bot off', (event, o, opt) => (o.bot === true ? withBot(real(event, o, opt)) : real(event, o, opt)), 'a run with bot off'],
  ]) {
    assert.notDeepEqual(sets.map((o) => ['pull_request', 'push'].map((event) => [shards(event, o), shards(event, o, { bot: false })])), sets.map((o) => ['pull_request', 'push'].map((event) => [real(event, o), real(event, o, { bot: false })])), `${what}: the stand-in differs`);
    assertReported(botShardProblems({ shards }), needle);
  }
  // The area is turned on by the Bot's paths alone: never forced, never the fail-safe answer, and it gates no job.
  for (const area of ['ci', 'shared', 'desktop', 'server', 'server-contract']) {
    assertReported(botShardProblems({ forces: { ...FORCES, [area]: [...FORCES[area], 'bot'] } }), `FORCES.${area} must not force the bot area`);
  }
  assertReported(botShardProblems({ forces: { ...FORCES, bot: ['desktop'] } }), 'FORCES.bot must be empty');
  assertReported(botShardProblems({ failSafe: { ...areasFor(null), bot: true } }), 'the fail-safe answer must leave the bot area off');
  assertReported(botShardProblems({ sets: sets.filter((o) => o.bot !== true) }), 'no path turns the bot area on');
  for (const [workflow, job] of [['desktop-gpui', 'gpui-mac-package'], ['desktop-gpui', 'gpui-win-package'], ['desktop-gpui', 'gpui'], ['server', 'go']]) {
    const gates = { ...JOB_GATES, [workflow]: { ...JOB_GATES[workflow], [job]: [...JOB_GATES[workflow][job], 'bot'] } };
    assertReported(botShardProblems({ gates }), `JOB_GATES.${workflow}.${job} must not read the bot area`);
  }
  assert.equal(areasFor(null).bot, false);
  for (const [area, forced] of Object.entries(FORCES)) assert.ok(!forced.includes('bot'), area);
  for (const jobs of Object.values(JOB_GATES)) for (const [job, areas] of Object.entries(jobs)) assert.ok(!areas.includes('bot'), job);

  // The workflow takes its shards from the changes job and nowhere else, so that rule is the whole condition.
  const problems = gpuiProblems((text) => { assert.ok(text.includes(GPUI_SHARDS)); return text.replace(GPUI_SHARDS, '[client, bot, desktop, media]'); });
  assert.ok(problems.some((p) => p.includes('gpui-linux matrix')), problems.join('\n'));
  const inPr = gpuiProblems((text) => text.replace('|| needs.changes.outputs.linux_shards) }}', `|| '["client","bot","desktop","media"]') }}`));
  assert.ok(inPr.some((p) => p.includes('gpui-linux matrix')), inPr.join('\n'));
  // And the Bot step runs in the Bot shard only.
  const steps = yaml.load(REAL_GPUI).jobs['gpui-linux'].steps;
  assert.equal(steps.find((step) => step.name === 'Run the ignored tests (Linux, Bot)').if, "matrix.shard == 'bot' && !cancelled()");
});

test("desktop-gpui's VideoToolbox step runs in nightly and release", () => {
  const problems = gpuiProblems((text) => {
    assert.ok(text.includes('- name: Decode with VideoToolbox (macOS)'));
    return text.replace("runner.os == 'macOS' && env.TIER != 'pr' && !cancelled()\n        shell: bash\n        run: cargo test -p dilla-desktop --features webrtc-sys/dilla-video-toolbox", "runner.os == 'macOS' && github.event_name == 'schedule' && !cancelled()\n        shell: bash\n        run: cargo test -p dilla-desktop --features webrtc-sys/dilla-video-toolbox");
  });
  assert.ok(problems.some((p) => p.includes('the macVideoToolbox step')), problems.join('\n'));
});

test('desktop-gpui names its tier in run-name', () => {
  const runName = `run-name: desktop-gpui [\${{ ${TIER_EXPR} }}]`;
  assert.ok(gpuiProblems((text) => { assert.ok(text.includes(runName)); return text.replace(runName, 'run-name: desktop-gpui'); }).some((p) => p.includes('run-name')));
  const env = `  TIER: \${{ ${TIER_EXPR} }}`;
  assert.ok(gpuiProblems((text) => { assert.ok(text.includes(env)); return text.replace(env, "  TIER: pr"); }).some((p) => p.includes('TIER')));
  const group = `group: desktop-gpui-\${{ ${TIER_EXPR} }}-\${{ github.ref }}`;
  assert.ok(gpuiProblems((text) => { assert.ok(text.includes(group)); return text.replace(group, 'group: desktop-gpui-${{ github.ref }}'); }).some((p) => p.includes('concurrency')));
});

test('desktop-gpui nightly-report is pinned: main nightly tier, !cancelled(), needs every job, issues: write only', () => {
  const gone = gpuiProblems((text) => text.replace('  nightly-report:\n', '  nightly-reportx:\n'));
  assert.ok(gone.some((p) => p.includes('nightly-report')), gone.join('\n'));
  const tier = gpuiProblems((text) => text.replace("    if: \"!cancelled() && github.ref == 'refs/heads/main' && (github.event_name == 'schedule'", "    if: \"!cancelled() && (github.event_name == 'schedule'"));
  assert.ok(tier.some((p) => p.includes('nightly-report must run with')), tier.join('\n'));
  // A branch dispatch must not open or close the issue: the main ref is required.
  const noRef = gpuiProblems((text) => text.replace("github.ref == 'refs/heads/main' && (github.event_name == 'schedule'", "(github.event_name == 'schedule'"));
  assert.ok(noRef.some((p) => p.includes('nightly-report must run with')), noRef.join('\n'));
  // A cancelled nightly (manual cancel, superseded by cancel-in-progress) must not open it: always() is refused.
  const always = gpuiProblems((text) => text.replace("    if: \"!cancelled() && github.ref", "    if: \"always() && github.ref"));
  assert.ok(always.some((p) => p.includes('nightly-report must run with')), always.join('\n'));
  const pr = gpuiProblems((text) => text.replace("inputs.tier == 'nightly'))\"\n    runs-on", "inputs.tier == 'nightly') || true)\"\n    runs-on"));
  assert.ok(pr.some((p) => p.includes('nightly-report must run with')), pr.join('\n'));
  const needs = gpuiProblems((text) => text.replace('needs: [check-tree, same-tree, changes, gpui, gpui-linux, gpui-mac-package, gpui-win-package, desktop-gpui-ok]', 'needs: [check-tree, same-tree, gpui, gpui-linux]'));
  assert.ok(needs.some((p) => p.includes('must need every other job')), needs.join('\n'));
  const wide = gpuiProblems((text) => text.replace('      issues: write\n', '      issues: write\n      pull-requests: write\n'));
  assert.ok(wide.some((p) => p.includes('nothing broader')), wide.join('\n'));
  // It reads its own run's jobs, to tell a nightly that is only starved from one that failed; it can re-run nothing.
  const rerun = gpuiProblems(inJob('nightly-report', '      actions: read\n', '      actions: write\n'));
  assert.ok(rerun.some((p) => p.includes('nothing broader')), rerun.join('\n'));
  const blind = gpuiProblems(inJob('nightly-report', '      actions: read\n', ''));
  assert.ok(blind.some((p) => p.includes('nothing broader')), blind.join('\n'));
  const lone = gpuiProblems(inJob('nightly-report', '            scripts/ci-rerun-starved.mjs\n', ''));
  assert.ok(lone.some((p) => p.includes('nightly-report must check out exactly')), lone.join('\n'));
  const none = gpuiProblems((text) => text.replace('      issues: write\n', ''));
  assert.ok(none.some((p) => p.includes('nothing broader')), none.join('\n'));
  // The report reads the needs as the ok jobs do: the whole context, in one quoted argument. A list the shell splits
  // (the step's old form) loses an empty result before conclusionOf sees it.
  const report = yaml.load(REAL_GPUI).jobs['nightly-report'].steps.at(-1);
  assert.deepEqual(report, GPUI_NIGHTLY_REPORT_STEP);
  assert.equal(report.env.NEEDS, OK_NEEDS_STEP.env.NEEDS);
  const needsLine = '          NEEDS: ${{ toJSON(needs) }}\n';
  const runLine = '        run: node scripts/ci-nightly-issue.mjs --needs "$NEEDS" -- "$RUN_URL"\n';
  for (const [what, change] of [
    ['the old list of words', inJob('nightly-report', needsLine + '          RUN_URL', "          NEEDS_RESULTS: ${{ join(needs.*.result, ' ') }}\n          RUN_URL")],
    ['the old, unquoted command', inJob('nightly-report', runLine, '        run: node scripts/ci-nightly-issue.mjs --needs $NEEDS_RESULTS -- "$RUN_URL"\n')],
    ['the needs unquoted', inJob('nightly-report', '--needs "$NEEDS" --', '--needs $NEEDS --')],
    ['the results joined', inJob('nightly-report', needsLine, "          NEEDS: ${{ join(needs.*.result, ' ') }}\n")],
    ['a second call with a conclusion of its own', inJob('nightly-report', runLine, runLine + '      - run: node scripts/ci-nightly-issue.mjs success "$RUN_URL"\n')],
    ['the script not run', inJob('nightly-report', runLine, '        run: echo "$NEEDS" "$RUN_URL"\n')],
  ]) {
    const problems = gpuiProblems(change);
    assert.ok(problems.some((p) => p.includes('nightly-report must run scripts/ci-nightly-issue.mjs once, on the whole needs context')), `${what}:\n${problems.join('\n')}`);
  }
});

test('the main-push skip is pinned in desktop-gpui.yml: the check, the named job, the roots and every job behind them', () => {
  const at = (needle, problems) => assert.ok(problems.some((p) => p.includes(needle)), `${needle}: ${problems.join('\n')}`);
  assert.deepEqual(gpuiProblems((text) => text).filter((p) => /same-tree|check-tree/.test(p)), []);
  // The check: a push to main only, read-only, this workflow's file.
  at('check-tree must be exactly', gpuiProblems((text) => text.replace('          WORKFLOW_FILE: desktop-gpui.yml\n', '          WORKFLOW_FILE: server.yml\n')));
  at('check-tree must be exactly', gpuiProblems((text) => text.replace("      actions: read\n      contents: read\n    outputs:", "      actions: write\n      contents: read\n    outputs:")));
  at('check-tree must be exactly', gpuiProblems((text) => text.replace("      - id: tree\n        if: github.event_name == 'push' && github.ref == 'refs/heads/main'\n", '      - id: tree\n')));
  // The job name the release gates read, and its output.
  at('same-tree must be named', gpuiProblems((text) => text.replace("&& 'skipped' || 'ran' }}\"", "&& 'skip' || 'ran' }}\"")));
  at('same-tree must be named', gpuiProblems((text) => text.replace("    outputs:\n      skip: ${{ needs.check-tree.outputs.skip == 'true' && 'true' || 'false' }}\n", "    outputs:\n      skip: 'true'\n")));
  // A root that skips on a failed check (no !cancelled()), or that waits for nothing.
  at('job "gpui" must need only changes and same-tree', gpuiProblems(inJob('gpui', `    if: ${gpuiRootIf('gpui')}\n`, "    if: ${{ needs.same-tree.outputs.skip != 'true' && (needs.changes.outputs.desktop != 'false') }}\n")));
  at('job "gpui" must need only changes and same-tree', gpuiProblems(inJob('gpui', '    needs: [changes, same-tree]\n', '    needs: [same-tree]\n')));
  const loose = gpuiProblems(inJob('gpui-linux', `    needs: [changes, same-tree]\n`, ''));
  at('job "gpui-linux" must need only changes and same-tree', loose);
  at('job "gpui-linux" must depend on same-tree', loose);
  at('gpui-win-package is keyless', gpuiProblems(inJob('gpui-win-package', '    needs: [changes, same-tree]\n', '    needs: [changes, same-tree, gpui]\n')));
  // changes needs nothing, so a broken check cannot hide the areas; it is the one job besides the check that skips nothing.
  at('the changes job must be exactly', gpuiProblems(inJob('changes', '    runs-on: ubuntu-latest\n', '    needs: [same-tree]\n    runs-on: ubuntu-latest\n')));
});

test('server.yml has no main-push skip: every push to main runs every area (Jonas, 2026-11-18)', () => {
  assert.doesNotMatch(REAL_SERVER, /same-tree|check-tree|ci-same-tree/);
  const skip = "  check-tree:\n    runs-on: ubuntu-latest\n    steps:\n      - run: node scripts/ci-same-tree.mjs\n\n";
  const problems = checkServerWorkflow(fixture(REAL_CI.replace('  changes:\n', `${skip}  changes:\n`)));
  assert.ok(problems.some((p) => p.includes('job "check-tree" does not belong')), problems.join('\n'));
});

test('desktop-gpui schedules a nightly at 03:17 UTC (off the hour, which GitHub drops)', () => {
  const cron = "  schedule:\n    - cron: '17 3 * * *'\n";
  assert.ok(gpuiProblems((text) => { assert.ok(text.includes(cron)); return text.replace(cron, ''); }).some((p) => p.includes('schedule')));
  const dispatch = '  workflow_dispatch:\n    inputs:\n      tier:\n        type: choice\n        options: [nightly, release]\n        default: nightly\n';
  assert.ok(gpuiProblems((text) => { assert.ok(text.includes(dispatch)); return text.replace(dispatch, ''); }).some((p) => p.includes('workflow_dispatch')));
});

test('desktop-gpui takes the bot input and hands it to the changes job only for a release run', () => {
  assert.equal(GPUI_WITH_BOT, "${{ github.event_name != 'workflow_dispatch' || inputs.tier != 'release' || inputs.bot }}");
  assert.ok(!checkDesktopGpuiWorkflow(REPO_ROOT).some((p) => p.includes('WITH_BOT') || p.includes('bot input')));
  const withBot = `          WITH_BOT: ${GPUI_WITH_BOT}\n`;
  // Without the tier clause a nightly dispatched with bot off would drop the Bot shard.
  const noTier = gpuiProblems((text) => { assert.ok(text.includes(withBot)); return text.replace(withBot, "          WITH_BOT: ${{ github.event_name != 'workflow_dispatch' || inputs.bot }}\n"); });
  assert.ok(noTier.some((p) => p.includes('WITH_BOT')), noTier.join('\n'));
  const gone = gpuiProblems((text) => text.replace(withBot, ''));
  assert.ok(gone.some((p) => p.includes('WITH_BOT')), gone.join('\n'));
  const bot = "      bot:\n        type: boolean\n        default: true\n";
  const missing = gpuiProblems((text) => { assert.ok(text.includes(bot)); return text.replace(/      bot:\n        type: boolean\n        default: true\n        description: .*\n/, ''); });
  assert.ok(missing.some((p) => p.includes('bot input')), missing.join('\n'));
  const defaultOff = gpuiProblems((text) => text.replace(bot, "      bot:\n        type: boolean\n        default: false\n"));
  assert.ok(defaultOff.some((p) => p.includes('bot input')), defaultOff.join('\n'));
});

test('desktop-gpui.yml never sets DILLA_PARITY_MEASURE (it turns every parity check into a pass)', () => {
  const step = 'cargo test -p dilla-desktop --features automation --locked --no-fail-fast parity_';
  for (const edit of [`DILLA_PARITY_MEASURE=1 ${step}`, `export DILLA_PARITY_MEASURE=1; ${step}`]) {
    const problems = gpuiProblems((text) => { assert.ok(text.includes(step), step); return text.replace(step, edit); });
    assert.ok(problems.some((p) => p.includes('DILLA_PARITY_MEASURE')), `${edit}: ${problems.join('|')}`);
  }
  assert.ok(!checkDesktopGpuiWorkflow(REPO_ROOT).some((p) => p.includes('DILLA_PARITY_MEASURE')));
});

test('the desktop-gpui macOS package job is pinned: macos-15, no secrets, and every packaging and verification command', () => {
  for (const fragment of GPUI_MAC_PACKAGE_RUNS) {
    const problems = gpuiProblems((text) => { assert.ok(text.includes(fragment), fragment); return text.replace(fragment, 'true'); });
    assert.ok(problems.some((p) => p.includes('gpui-mac-package must run')), `${fragment}: ${problems.join('|')}`);
  }
  assert.ok(gpuiProblems((text) => text.replace('runs-on: macos-15\n    timeout-minutes: 120\n    env:\n', 'runs-on: macos-14\n    timeout-minutes: 120\n    env:\n')).some((p) => p.includes('must run on macos-15')));
  assert.ok(gpuiProblems((text) => text.replace(`    name: gpui-mac-package\n    needs: [changes, same-tree]\n    if: ${gpuiRootIf('gpui-mac-package')}`, '    name: gpui-mac-package\n    needs: [changes, same-tree]')).some((p) => p.includes('!cancelled()')));
  assert.ok(gpuiProblems((text) => text.replace('        run: cargo build -p dilla-desktop --release --locked', '        env:\n          CSC_LINK: ${{ secrets.CSC_LINK }}\n        run: cargo build -p dilla-desktop --release --locked')).some((p) => p.includes('no secrets')));
  assert.ok(gpuiProblems((text) => text.replace(/\n  gpui-mac-package:[\s\S]*$/, '\n')).some((p) => p.includes('job is missing')));
});

test('the desktop-gpui macOS UI check (Layer 3) fails the job, and its cleanup and shots run after a failure', () => {
  const ui = '        run: bash scripts/desktop-gpui-mac-ui.sh "$RUNNER_TEMP/zip-check/Dilla.app" "$RUNNER_TEMP/mac-ui"';
  assert.ok(gpuiProblems((text) => text.replace(ui, `        continue-on-error: true\n${ui}`)).some((p) => p.includes('macOS UI step must have no')));
  assert.ok(gpuiProblems((text) => text.replace(ui, `        if: false\n${ui}`)).some((p) => p.includes('desktop-gpui-mac-ui.sh')));
  assert.ok(gpuiProblems((text) => text.replace(ui, `        # ${ui.trim()}\n        run: true`)).some((p) => p.includes('gpui-mac-package must run `bash scripts/desktop-gpui-mac-ui.sh')));
  const limit = '        timeout-minutes: 30  # a hung helper must not hold a macOS slot until the job timeout\n';
  assert.ok(gpuiProblems((text) => { assert.ok(text.includes(limit)); return text.replace(limit, ''); }).some((p) => p.includes('timeout-minutes of 30 or less')));
  assert.ok(gpuiProblems((text) => text.replace(limit, '        timeout-minutes: 120\n')).some((p) => p.includes('timeout-minutes of 30 or less')));
  const stop = '      - name: Stop the packaged app\n        if: ${{ !cancelled() }}';
  assert.ok(gpuiProblems((text) => { assert.ok(text.includes(stop)); return text.replace(stop, '      - name: Stop the packaged app'); }).some((p) => p.includes('pkill -9') && p.includes('!cancelled()')));
  assert.ok(gpuiProblems((text) => text.replace(stop, '      - name: Stop the packaged app\n        if: always()')).some((p) => p.includes('pkill -9')));
  const upload = '      - name: Upload the macOS UI shots\n        if: ${{ !cancelled() }}';
  assert.ok(gpuiProblems((text) => { assert.ok(text.includes(upload)); return text.replace(upload, '      - name: Upload the macOS UI shots'); }).some((p) => p.includes('gpui-mac-ui')));
});

// desktop-sign.yml is main's workflow_run file, but build-mac checks out the gated tag: the mount helper comes from main
// (a sparse checkout under .ci-main), so a tag cut before the helper existed (alpha.31, cc7f67070) still signs.
test("the signed release mounts the DMG with main's helper, checked out beside the gated tree", () => {
  const helper = "      - name: The DMG mount helper, from main\n        uses: " + use('actions/checkout') + "\n        with:\n          ref: ${{ github.sha }}\n          path: .ci-main\n          sparse-checkout: scripts/ci-hdiutil.sh\n          sparse-checkout-cone-mode: false\n          persist-credentials: false\n";
  assert.ok(REAL_GPUI_SIGN.includes(helper), 'the helper checkout as committed');
  const want = 'must check out main\'s scripts/ci-hdiutil.sh (GPUI_SIGN_HELPER_CHECKOUT) once, before the step that mounts the DMG';
  // Gone; the tag's own copy used instead; moved after the mount.
  assertReported(gpuiSignProblems(inJob('build-mac', helper, '')), want);
  assertReported(gpuiSignProblems((t) => t.replaceAll('bash .ci-main/scripts/ci-hdiutil.sh', 'bash scripts/ci-hdiutil.sh')), 'job "build-mac" lost its pinned step: bash .ci-main/scripts/ci-hdiutil.sh attach');
  const digests = '      - name: Digests\n';
  assertReported(gpuiSignProblems((t) => mustChange(t.replace(helper, ''), digests, helper + digests)), want);
  // Twice; more than the one script; another path; cone mode.
  assertReported(gpuiSignProblems(inJob('build-mac', helper, helper + helper)), want);
  for (const [from, to] of [['sparse-checkout: scripts/ci-hdiutil.sh', 'sparse-checkout: scripts'], ['path: .ci-main', 'path: main'], ['sparse-checkout-cone-mode: false', 'sparse-checkout-cone-mode: true']]) {
    assertReported(gpuiSignProblems(inJob('build-mac', helper, helper.replace(from, to))), 'checks out main (ref: ${{ github.sha }}) other than exactly');
  }
  assertReported(gpuiSignProblems(inJob('build-mac', helper, helper.replace('persist-credentials: false', 'persist-credentials: true'))), 'keeps the checkout\'s credentials');
  // main's code only for the helper: the build checkout still takes the gated commit.
  assertReported(gpuiSignProblems(inJob('build-mac', '          ref: ${{ needs.gate.outputs.sha }}\n', '          ref: ${{ github.sha }}\n')), 'job "build-mac"');
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
});

// Run 48794135767 (the alpha.31 release gate): `hdiutil attach` answered "Resource temporarily unavailable" seconds after
// the DMG was made. Every mount and unmount goes through scripts/ci-hdiutil.sh, which retries it (ci-hdiutil.test.mjs).
test('the DMG is mounted and unmounted through the retrying helper, in the macOS package job and in the signed release', () => {
  const bareAttach = 'hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$RUNNER_TEMP/mac-dist/dilla-$VERSION-mac-arm64.dmg"';
  const viaHelper = 'bash scripts/ci-hdiutil.sh attach "$mount" "$RUNNER_TEMP/mac-dist/dilla-$VERSION-mac-arm64.dmg"';
  const bare = gpuiProblems((text) => { assert.ok(text.includes(viaHelper)); return text.replace(viaHelper, bareAttach); });
  assert.ok(bare.some((p) => p.includes('job "gpui-mac-package" runs `hdiutil attach') && p.includes('scripts/ci-hdiutil.sh')), bare.join('\n'));
  assert.ok(bare.some((p) => p.includes(`gpui-mac-package must run \`${viaHelper}\``)), bare.join('\n'));
  // A retry loop of its own around a bare attach is still a bare attach; a comment naming one is not.
  assert.ok(gpuiProblems((text) => text.replace(viaHelper, `for i in 1 2 3; do ${bareAttach} && break; sleep 3; done; ${viaHelper}`)).some((p) => p.includes('runs `for i in 1 2 3; do hdiutil attach')));
  assert.ok(!gpuiProblems((text) => text.replace(viaHelper, `${viaHelper}  # not a bare hdiutil attach`)).some((p) => p.includes('runs `')));
  const detach = gpuiProblems((text) => text.replace('bash scripts/ci-hdiutil.sh detach "$mount"', 'hdiutil detach "$mount"'));
  assert.ok(detach.some((p) => p.includes('runs `hdiutil detach "$mount"`')), detach.join('\n'));
  // A flag before the verb is still a bare call; `$#` on the same line does not hide one as a comment would.
  assert.ok(detach.length > 0 && gpuiProblems((text) => text.replace('bash scripts/ci-hdiutil.sh detach "$mount"', 'hdiutil -quiet detach "$mount"')).some((p) => p.includes('runs `hdiutil -quiet detach')));
  assert.ok(gpuiProblems((text) => text.replace('bash scripts/ci-hdiutil.sh detach "$mount"', 'echo "$#"; hdiutil detach "$mount"')).some((p) => p.includes('runs `echo "$#"; hdiutil detach')));
  // The signed release: both pins and the bare-call rule.
  assertReported(gpuiSignProblems(inJob('build-mac', 'bash .ci-main/scripts/ci-hdiutil.sh attach "$mount" "$dmg"', 'hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$dmg"')), 'job "build-mac" runs `hdiutil attach');
  assertReported(gpuiSignProblems(inJob('build-mac', 'bash .ci-main/scripts/ci-hdiutil.sh detach "$mount"', 'hdiutil detach "$mount"')), 'job "build-mac" runs `hdiutil detach');
  // The helper keeps its retry: each pinned line, and the file itself.
  for (const line of HDIUTIL_HELPER_LINES) {
    const problems = checkDesktopGpuiWorkflow(releaseRoot({ 'scripts/ci-hdiutil.sh': (text) => { assert.ok(text.includes(line), line); return text.replace(line, 'true'); } }));
    assert.ok(problems.some((p) => p.includes('scripts/ci-hdiutil.sh must keep this line') && p.includes(line)), `${line}: ${problems.join('|')}`);
  }
  const root = releaseRoot();
  rmSync(join(root, 'scripts', 'ci-hdiutil.sh'));
  assert.ok(checkDesktopGpuiWorkflow(root).includes('scripts/ci-hdiutil.sh: missing'));
});

test('the desktop-gpui workflow is reported when it is missing', () => {
  const root = releaseRoot();
  rmSync(join(root, GPUI));
  assert.deepEqual(checkDesktopGpuiWorkflow(root), ['desktop-gpui.yml: missing']);
  rmSync(root, { recursive: true, force: true });
});

// Small client wins, Task 3. One Bot shard took 57 to 80 minutes of its 90. The two that replace it split
// dilla-desktop's automation suites by name, so a suite named by neither would run with the interface nowhere.
test('the_two_bot_shards_split_every_automation_suite_of_the_app_between_them', () => {
  assert.deepEqual(desktopAutomationSuiteProblems(REPO_ROOT), []);
  const TESTS = APP_SUITES;
  const problems = (change, add = []) => {
    const root = releaseRoot(change ? { [GPUI]: change } : {});
    writeAppSuites(root);
    for (const file of add) { mkdirSync(dirname(join(root, TESTS, file)), { recursive: true }); writeFileSync(join(root, TESTS, file), ''); }
    const found = desktopAutomationSuiteProblems(root);
    rmSync(root, { recursive: true, force: true });
    return found;
  };
  assert.deepEqual(problems(null), []);
  // A new suite, as a file or as a directory, must be put in one of the two.
  assertReported(problems(null, ['brand_new.rs']), `${TESTS}/brand_new must be in exactly one Bot shard's`);
  assertReported(problems(null, ['brand_new/main.rs']), `${TESTS}/brand_new must be in exactly one Bot shard's`);
  const inStep = (from, to) => (text) => mustChange(text, from, to);
  assertReported(problems(inStep(' --test effects --test', ' --test')), `${TESTS}/effects must be in exactly one`);
  assertReported(problems(inStep(' --lib --bins --test', ' --lib --bins --test bot --test')), `${TESTS}/bot must be in exactly one Bot shard's`);
  assertReported(problems(inStep(' --lib --bins --test', ' --test')), "must run dilla-desktop's --lib tests");
  assertReported(problems(inStep('          cargo test -p dilla-desktop --features automation --doc --locked\n', '')), "must run dilla-desktop's --doc tests");
  assertReported(problems(inStep(' --lib --bins --test', ' --lib --bins --test gone_suite --test')), 'names --test gone_suite, which');
  assertReported(problems(inStep(' --features automation --doc --locked\n', ' --features automation --doc --locked\n          cargo test -p dilla-desktop --features automation --locked\n')), 'runs every automation suite');
  assertReported(problems(inStep(' --features automation --doc --locked\n', ' --features automation --doc --locked -- --skip slow\n')), 'filters its automation suites');
  // The old single shard: everything under `bot`, and no second step.
  assertReported(problems(inStep("if: matrix.shard == 'bot-app' && !cancelled()", "if: matrix.shard == 'bot' && !cancelled()")), 'the bot-app shard runs none');
  // A tests directory that is not there is no pass.
  const bare = releaseRoot();
  assertReported(desktopAutomationSuiteProblems(bare), 'cannot compare');
  rmSync(bare, { recursive: true, force: true });
  // And the exact steps: the second shard builds no server and no Bot, and every other shard does.
  for (const [from, to, name] of [
    ["      - name: Build the test host and the WASI core\n        if: matrix.shard != 'bot-app'\n", '      - name: Build the test host and the WASI core\n        if: matrix.shard == \'client\'\n', 'linuxBuild'],
    ["        if: matrix.shard != 'bot-app' && !cancelled()\n        shell: bash\n        run: |\n          go build", "        if: matrix.shard == 'bot-app' && !cancelled()\n        shell: bash\n        run: |\n          go build", 'bot'],
  ]) assertReported(gpuiProblems((text) => mustChange(text, from, to)), `the ${name} step must be exactly`);
});

test('every GPUI integration-test file with #[ignore]d tests has a --ignored run in desktop-gpui.yml', () => {
  const root = releaseRoot();
  const dir = join(root, 'clients/desktop/dilla-client/tests');
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, 'newarea.rs'), '#[test]\n#[ignore = "needs dillad"]\nfn t() {}\n');
  writeFileSync(join(dir, 'plain.rs'), '#[test]\nfn t() {}\n');
  const problems = checkDesktopGpuiWorkflow(root);
  assert.ok(problems.some((p) => p.includes('newarea.rs') && p.includes('--test newarea')), problems.join('\n'));
  assert.ok(!problems.some((p) => p.includes('plain.rs')), 'a file without ignored tests needs no run');
  const wf = join(root, GPUI);
  const listed = 'cargo test -p dilla-desktop --test slice --locked -- --ignored\n';
  writeFileSync(wf, readFileSync(wf, 'utf8').replace(listed, `${listed}          cargo test -p dilla-client --test newarea --locked -- --ignored\n`));
  assert.ok(!checkDesktopGpuiWorkflow(root).some((p) => p.includes('newarea.rs')), 'listing the file satisfies the guard');
  rmSync(root, { recursive: true, force: true });
});

// A directory holding a fake `objdump` that prints `output` and exits with `code`; `null` for no objdump at all.
function glibcToolDir(output, code) {
  const dir = mkdtempSync(join(tmpdir(), 'dilla-glibc-tool-'));
  if (output !== null) writeFileSync(join(dir, 'objdump'), `#!/bin/sh\nprintf '%s' '${output}'\nexit ${code}\n`, { mode: 0o755 });
  return dir;
}
const glibcScript = join(REPO_ROOT, 'scripts', 'check-glibc-max.sh');
const runGlibc = (args, dir) => spawnSync('/bin/bash', [glibcScript, ...args], { encoding: 'utf8', env: { ...process.env, PATH: dir === undefined ? process.env.PATH : `${dir}:${process.env.PATH}` } });

test('check-glibc-max.sh refuses a binary that needs a newer glibc than allowed', { skip: process.platform !== 'linux' }, () => {
  const dir = glibcToolDir('0000 g DF .text 0 GLIBC_2.39 memcpy\n0000 g DF .text 0 GLIBC_2.17 free\n', 0);
  const ok = runGlibc(['2.39', process.execPath], dir);
  assert.equal(ok.status, 0, ok.stderr);
  assert.match(ok.stdout, /needs GLIBC_2\.39/);
  const bad = runGlibc(['2.38', process.execPath], dir);
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /needs GLIBC_2\.39, newer than the allowed GLIBC_2\.38/);
  assert.equal(runGlibc(['2.39', '/nonexistent/binary'], dir).status, 2);
  rmSync(dir, { recursive: true, force: true });
});

test('check-glibc-max.sh cannot pass without measuring: no objdump, a failing objdump or no GLIBC versions all fail', { skip: process.platform !== 'linux' }, () => {
  const none = glibcToolDir(null, 0);
  // PATH holds only the empty directory: no objdump, no other tool.
  const missing = spawnSync('/bin/bash', [glibcScript, '2.39', process.execPath], { encoding: 'utf8', env: { PATH: none } });
  assert.equal(missing.status, 2, 'a missing objdump is a tooling error, not a pass');
  assert.match(missing.stderr, /objdump is not installed/);
  const failing = glibcToolDir('', 1);
  assert.equal(runGlibc(['2.39', process.execPath], failing).status, 2, 'an objdump failure is not swallowed');
  const static_ = glibcToolDir('0000 g DF .text 0 Base memcpy\n', 0);
  const noVersions = runGlibc(['2.39', process.execPath], static_);
  assert.equal(noVersions.status, 1, 'a binary with no GLIBC versions (static, musl) fails');
  assert.match(noVersions.stderr, /nothing was measured/);
  for (const d of [none, failing, static_]) rmSync(d, { recursive: true, force: true });
});

test('the GPUI ignored-coverage guard counts only live Linux run lines and sees every ignore spelling', () => {
  const root = releaseRoot();
  const tests = (dir, file, source) => { mkdirSync(join(root, 'clients/desktop', dir, 'tests', ...file.split('/').slice(0, -1)), { recursive: true }); writeFileSync(join(root, 'clients/desktop', dir, 'tests', file), source); };
  tests('dilla-client', 'cfg.rs', '#[test]\n#[cfg_attr(not(windows), ignore = "needs dillad")]\nfn t() {}\n');
  tests('dilla-client', 'inline.rs', '#[test] #[ignore = "x"] fn t() {}\n');
  tests('dilla-desktop', 'dirsuite/main.rs', '#[test]\n#[ignore]\nfn t() {}\n');
  tests('dilla-desktop-ui', 'ui.rs', '#[test]\n#[ignore]\nfn t() {}\n');
  const wf = join(root, GPUI);
  const original = readFileSync(wf, 'utf8');
  const missing = checkDesktopGpuiWorkflow(root).join('\n');
  for (const name of ['cfg.rs', 'inline.rs', 'dirsuite/main.rs', 'ui.rs']) assert.ok(missing.includes(name), `${name}: ${missing}`);
  const listed = 'cargo test -p dilla-desktop --test slice --locked -- --ignored\n';
  // A YAML comment line naming the suite does not count.
  writeFileSync(wf, original.replace(listed, `${listed}          # cargo test -p dilla-client --test cfg --locked -- --ignored\n`));
  assert.ok(checkDesktopGpuiWorkflow(root).some((p) => p.includes('cfg.rs')), 'a commented-out line must not count');
  // A live line does, and so does a run with no --test filter.
  writeFileSync(wf, original.replace(listed, `${listed}          cargo test -p dilla-client --test cfg --test inline --locked -- --ignored\n          cargo test -p dilla-desktop --test dirsuite --locked -- --ignored\n          cargo test -p dilla-desktop-ui --locked -- --ignored\n`));
  assert.deepEqual(checkDesktopGpuiWorkflow(root), []);
  // A disabled step does not count.
  writeFileSync(wf, readFileSync(wf, 'utf8').replace("name: Run the ignored tests (Linux, desktop)\n        if: matrix.shard == 'desktop' && !cancelled()", "name: Run the ignored tests (Linux, desktop)\n        if: matrix.shard == 'desktop' && false"));
  assert.ok(checkDesktopGpuiWorkflow(root).length > 0, 'a step guarded by false must not count');
  rmSync(root, { recursive: true, force: true });
});

test('parity tests parked until the shared-component pass need no --ignored run, but any other ignore in the file still does', () => {
  const root = releaseRoot();
  const dir = join(root, 'clients/desktop/dilla-desktop/tests');
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, 'parked.rs'), '#[test]\n#[ignore = "parity after T6c: chrome 0.25 % (voice row)"]\nfn parity_a() {}\n');
  assert.ok(!checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'a parked parity test alone needs no run line');
  writeFileSync(join(dir, 'parked.rs'), '#[test]\n#[ignore = "parity after T6c: chrome 0.25 %"]\nfn parity_a() {}\n#[test]\n#[ignore = "needs dillad"]\nfn live() {}\n');
  assert.ok(checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'another ignore in the same file still needs its run line');
  writeFileSync(join(dir, 'parked.rs'), '#[test]\n#[ignore = "parity later"]\nfn parity_a() {}\n');
  assert.ok(checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'only the exact R22 reason is exempt');
  // An off-Linux ignore owes no Linux --ignored run; a macro forwarding only R22 reasons is parked; any other forwarded reason is not.
  const macro = (why) => `macro_rules! p { ($($t:ident $(; $why:literal)?),*) => {$(#[test] $(#[ignore = $why])? #[cfg_attr(not(target_os = "linux"), ignore = "refs are Linux only")] fn $t() {})*}; }\np!(a; "${why}", b);\n`;
  writeFileSync(join(dir, 'parked.rs'), macro('parity after T6c: chrome 0.3 %'));
  assert.ok(!checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'off-Linux ignore and R22-only macro reasons need no run line');
  writeFileSync(join(dir, 'parked.rs'), macro('needs dillad'));
  assert.ok(checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'a macro forwarding another reason still needs its run line');
  // The Linux-only forwarding spelling (one ignore per OS, so clippy's duplicate-attribute lint holds off Linux) reads the same.
  const linuxOnly = (why) => `macro_rules! p { ($($t:ident $(; $why:literal)?),*) => {$(#[test] #[cfg_attr(not(target_os = "linux"), ignore = "refs are Linux only")] $(#[cfg_attr(target_os = "linux", ignore = $why)])? fn $t() {})*}; }\np!(a; "${why}", b);\n`;
  writeFileSync(join(dir, 'parked.rs'), linuxOnly('parity after T6c: chrome 0.3 %'));
  assert.ok(!checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'a Linux-only forwarded R22 reason needs no run line');
  writeFileSync(join(dir, 'parked.rs'), linuxOnly('needs dillad'));
  assert.ok(checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'a Linux-only forwarded other reason still needs its run line');
  // The Linux-and-macOS forwarding spelling (macOS CI plan, Task 3) reads the same.
  const linuxMac = (why) => `macro_rules! p { ($($t:ident $(; $why:literal)?),*) => {$(#[test] #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = "refs")] $(#[cfg_attr(any(target_os = "linux", target_os = "macos"), ignore = $why)])? fn $t() {})*}; }\np!(a; "${why}", b);\n`;
  writeFileSync(join(dir, 'parked.rs'), linuxMac('parity after T6c: chrome 0.3 %'));
  assert.ok(!checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'a Linux-and-macOS forwarded R22 reason needs no run line');
  writeFileSync(join(dir, 'parked.rs'), linuxMac('needs dillad'));
  assert.ok(checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'a Linux-and-macOS forwarded other reason still needs its run line');
  // A forwarding macro passed no reason at all (every parked test un-parked) ignores nothing on Linux.
  writeFileSync(join(dir, 'parked.rs'), linuxMac('x').replace('p!(a; "x", b);', 'p!(a, b);'));
  assert.ok(!checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'a forwarding macro passed no reason needs no run line');
  // The Linux-and-macOS spelling (macOS CI plan, Task 3) is off Linux too; an ignore off macOS alone is not.
  writeFileSync(join(dir, 'parked.rs'), '#[test]\n#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = "references are Linux and macOS only")]\nfn parity_a() {}\n');
  assert.ok(!checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'an ignore off Linux and macOS needs no Linux run line');
  writeFileSync(join(dir, 'parked.rs'), '#[test]\n#[cfg_attr(not(target_os = "macos"), ignore = "macOS only")]\nfn mac_only() {}\n');
  assert.ok(checkDesktopGpuiWorkflow(root).some((p) => p.includes('parked.rs')), 'an ignore off macOS alone is ignored on Linux and still needs its run line');
  rmSync(root, { recursive: true, force: true });
});

// desktop-release.yml (GPUI release plan, Milestone 1; renamed by the release split): the Linux alpha release, a tag run reading no secret.
const GPUI_RELEASE = '.github/workflows/desktop-release.yml';
const REAL_GPUI_RELEASE = readFileSync(join(REPO_ROOT, GPUI_RELEASE), 'utf8');
function gpuiReleaseProblems(edit) {
  const edited = edit(REAL_GPUI_RELEASE);
  assert.notEqual(edited, REAL_GPUI_RELEASE, 'the edit changed nothing; the fixture drifted from desktop-release.yml');
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-gpui-release-'));
  mkdirSync(join(dir, '.github', 'workflows'), { recursive: true });
  writeFileSync(join(dir, GPUI_RELEASE), edited);
  return checkDesktopGpuiReleaseWorkflow(dir);
}

test('the real GPUI release workflow passes every rule, and the CLI runs the check', () => {
  assert.deepEqual(checkDesktopGpuiReleaseWorkflow(REPO_ROOT), []);
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-gpui-release-missing-'));
  assert.deepEqual(checkDesktopGpuiReleaseWorkflow(dir), ['desktop-release.yml: missing']);
  assert.match(readFileSync(SCRIPT_PATH, 'utf8'), /\.\.\.checkDesktopGpuiReleaseWorkflow\(root\)/);
});

test('the GPUI release workflow reads no secret and enters no environment', () => {
  assertReported(gpuiReleaseProblems((t) => t.replace('GH_TOKEN: ${{ github.token }}\n          TAG: ${{ steps.tag.outputs.tag }}', 'GH_TOKEN: ${{ secrets.RELEASE_TOKEN }}\n          TAG: ${{ steps.tag.outputs.tag }}')), 'reads no secret');
  assertReported(gpuiReleaseProblems((t) => t.replace('  publish:\n    runs-on: ubuntu-24.04\n', '  publish:\n    runs-on: ubuntu-24.04\n    environment: desktop-release\n')), 'enters an environment');
});

test('the GPUI release build is clean: no cache, --locked, default features only', () => {
  assertReported(gpuiReleaseProblems((t) => t.replace('      - run: rustup show active-toolchain\n', '      - uses: ' + use('actions/cache/restore') + '\n        with:\n          path: target\n          key: k\n      - run: rustup show active-toolchain\n')), 'restores or saves a cache');
  assertReported(gpuiReleaseProblems((t) => t.replace('          node-version-file: .nvmrc\n      # LiveKit', '          node-version-file: .nvmrc\n          cache: npm\n      # LiveKit')), "turns on actions/setup-node's cache");
  assertReported(gpuiReleaseProblems((t) => t.replace('run: cargo build --release --locked -p dilla-desktop', 'run: cargo build --release -p dilla-desktop')), 'cargo build --release --locked -p dilla-desktop');
  assertReported(gpuiReleaseProblems((t) => t.replace('run: cargo build --release --locked -p dilla-desktop', 'run: cargo build --release --locked -p dilla-desktop --features automation')), 'default features only');
});

test("the GPUI release build installs every build package of desktop-gpui.yml's, less the test-only ones", () => {
  const ci = readFileSync(join(REPO_ROOT, '.github/workflows/desktop-gpui.yml'), 'utf8');
  const withCi = (release) => {
    const dir = mkdtempSync(join(TEST_ROOT, 'dilla-gpui-release-apt-'));
    mkdirSync(join(dir, '.github', 'workflows'), { recursive: true });
    writeFileSync(join(dir, GPUI_RELEASE), release);
    writeFileSync(join(dir, '.github/workflows/desktop-gpui.yml'), ci);
    return checkDesktopGpuiReleaseWorkflow(dir);
  };
  assert.deepEqual(withCi(REAL_GPUI_RELEASE), []);
  const dropped = REAL_GPUI_RELEASE.replace(' libpipewire-0.3-dev\n', '\n');
  assert.notEqual(dropped, REAL_GPUI_RELEASE);
  assertReported(withCi(dropped), 'does not install libpipewire-0.3-dev');
  assert.ok(aptPackages(ci).includes('ffmpeg') && !aptPackages(REAL_GPUI_RELEASE).includes('ffmpeg'), 'test-only packages stay out of the release');
});

test('every pinned step of the GPUI release workflow is enforced', () => {
  for (const [job, pins] of Object.entries(GPUI_RELEASE_STEPS)) {
    for (const pin of pins) {
      const needle = pin.replace(/^run: /, '');
      if (!REAL_GPUI_RELEASE.includes(needle)) assert.fail(`the pin is not in the workflow: ${pin}`);
      const problems = gpuiReleaseProblems((t) => t.split(needle).join('true'));
      assert.ok(problems.some((p) => p.includes(`job "${job}" lost its pinned step`) || p.includes(job)), `${job}: ${pin}\n${problems.join('\n')}`);
    }
  }
});

test('the GPUI release attests exactly the five assets', () => {
  assertReported(gpuiReleaseProblems((t) => t.replace('            dist/dilla-${{ needs.tag.outputs.version }}-linux-x64.rpm\n', '')), 'attests exactly the five assets');
  assertReported(gpuiReleaseProblems((t) => t.replace('            dist/dilla-${{ needs.tag.outputs.version }}-linux-x64.rpm\n', '            dist/dilla-${{ needs.tag.outputs.version }}-linux-x64.rpm\n            dist/*\n')), 'attests exactly the five assets');
});

test('the GPUI release retries the attestation once, and only after the first failed', () => {
  assertReported(gpuiReleaseProblems((t) => t.replace("        if: steps.attest.outcome == 'failure'\n        uses: actions/attest-build-provenance", '        uses: actions/attest-build-provenance')), "the attestation retry runs only if: steps.attest.outcome == 'failure'");
  assertReported(gpuiReleaseProblems((t) => t.replace("        if: steps.attest.outcome == 'failure'\n        uses: actions/attest-build-provenance", "        if: steps.attest.outcome == 'failure'\n        continue-on-error: true\n        uses: actions/attest-build-provenance")), 'has no continue-on-error');
  assertReported(gpuiReleaseProblems((t) => t.replace('        continue-on-error: true\n        uses: actions/attest-build-provenance', '        uses: actions/attest-build-provenance')), 'continue-on-error: true');
  const rpm = '            dist/dilla-${{ needs.tag.outputs.version }}-linux-x64.rpm\n';
  assertReported(gpuiReleaseProblems((t) => t.slice(0, t.lastIndexOf(rpm)) + t.slice(t.lastIndexOf(rpm) + rpm.length)), 'attests exactly the five assets');
});

test('the GPUI release publishes only after the smoke tests, from a checked draft', () => {
  assertReported(gpuiReleaseProblems((t) => t.replace('    needs: [tag, build-linux, smoke]\n', '    needs: [tag, build-linux]\n')), 'job "publish" must need exactly');
  assertReported(gpuiReleaseProblems((t) => t.replace("          - { check: arch-aur, image: 'archlinux:latest' }\n", '')), 'smoke runs exactly the checks');
  assertReported(gpuiReleaseProblems((t) => t.replace('--verify-tag --draft --prerelease', '--verify-tag --prerelease')), 'lost its pinned step');
  assertReported(gpuiReleaseProblems((t) => t.replace('"$base.deb" "$base.rpm" "$base.aur.tar.gz" dist/SHA256SUMS', '"$base.rpm" "$base.aur.tar.gz" dist/SHA256SUMS')), 'does not attach the .deb asset');
  assertReported(gpuiReleaseProblems((t) => t.replace("        if: matrix.check == 'ubuntu-upgrade'", "        if: always() && matrix.check == 'ubuntu-upgrade'")), 'forbidden "if: always()"');
  assertReported(gpuiReleaseProblems((t) => t.replace("  publish:\n    runs-on: ubuntu-24.04\n", "  publish:\n    if: success() || failure()\n    runs-on: ubuntu-24.04\n")), 'status check');
});

test('the GPUI release tag gate, permissions and triggers are enforced', () => {
  assertReported(gpuiReleaseProblems((t) => t.replace("tags: ['desktop-gpui-v*', 'desktop-v*']", "tags: ['desktop-v*']")), "tags 'desktop-gpui-v*' and 'desktop-v*' only");
  assertReported(gpuiReleaseProblems((t) => t.replace("tags: ['desktop-gpui-v*', 'desktop-v*']", "tags: ['desktop-gpui-v*']")), "tags 'desktop-gpui-v*' and 'desktop-v*' only");
  // The release split: the AUR recipe and its smoke check read the tag job's tag.
  assertReported(gpuiReleaseProblems((t) => t.replace('          DILLA_RELEASE_TAG: ${{ needs.tag.outputs.tag }}\n', '')), 'DILLA_RELEASE_TAG');
  assertReported(gpuiReleaseProblems(inJob('build-linux', '      TAG: ${{ needs.tag.outputs.tag }}\n', '      TAG: desktop-gpui-v${{ needs.tag.outputs.version }}\n')), 'build-linux must set env TAG');
  // The dry run only under the old prefix: a desktop-v tag cannot be deleted.
  assertReported(gpuiReleaseProblems((t) => t.replace('[ "$tag" != desktop-gpui-v0.0.0-alpha.0 ]', '[ "$tag" != desktop-v0.0.0-alpha.0 ]')), 'job "tag"');
  // The 0.2.0 floor compares strings, never -eq/-lt on unbounded digits (which bash refuses or wraps).
  const floor = 'if [ "${BASH_REMATCH[3]}" = 0 ] && [[ "${BASH_REMATCH[4]}" = [01] ]] && [ "$tag" != desktop-gpui-v0.0.0-alpha.0 ]; then';
  assert.ok(REAL_GPUI_RELEASE.includes(floor), floor);
  assert.doesNotMatch(REAL_GPUI_RELEASE, /BASH_REMATCH\[\d\]}" -(?:eq|lt|le|gt|ge|ne) /);
  assertReported(gpuiReleaseProblems((t) => t.replace(floor, 'if [ "${BASH_REMATCH[3]}" -eq 0 ] && [ "${BASH_REMATCH[4]}" -lt 2 ] && [ "$tag" != desktop-gpui-v0.0.0-alpha.0 ]; then')), 'job "tag"');
  assertReported(gpuiReleaseProblems((t) => t.replace('on:\n  push:\n', 'on:\n  pull_request:\n  push:\n')), 'runs only on a tag push');
  assertReported(gpuiReleaseProblems((t) => t.replace('    permissions:\n      contents: write\n', '    permissions:\n      contents: write\n      actions: write\n')), 'job "publish" permissions');
  assertReported(gpuiReleaseProblems((t) => t.replace('      id-token: write\n', '')), 'job "build-linux" permissions');
  // CI speed, Task 5: the tag job dispatches the release-tier desktop-gpui run and reads the ci-nightly issue, no more.
  assertReported(gpuiReleaseProblems((t) => t.replace('      contents: read\n      actions: write\n      issues: read\n', '      contents: read\n      actions: read\n      issues: read\n')), 'job "tag" permissions');
  assertReported(gpuiReleaseProblems((t) => t.replace('      contents: read\n      actions: write\n      issues: read\n', '      contents: read\n      actions: write\n')), 'job "tag" permissions');
  assertReported(gpuiReleaseProblems((t) => t.replace('      contents: read\n      actions: write\n      issues: read\n', '      contents: read\n      actions: write\n      issues: write\n')), 'job "tag" permissions');
  assertReported(gpuiReleaseProblems((t) => t.replace('          RELEASE_TAG: ${{ steps.tag.outputs.tag }}\n', '')), 'RELEASE_TAG');
  assertReported(gpuiReleaseProblems((t) => t.replace('          INPUT_TAG: ${{ inputs.tag }}\n', '').replace('tag="${INPUT_TAG:-$GITHUB_REF_NAME}"', 'tag="${{ inputs.tag }}"')), 'workflow_dispatch input is expanded outside an env');
  assertReported(pinProblems({ 'desktop-release.yml': (t) => t.replace(pin('actions/attest-build-provenance'), 'actions/attest-build-provenance@v4') }), 'desktop-release.yml');
  assertReported(gpuiReleaseProblems((t) => t.replace('          persist-credentials: false\n      - name: The checkout is the tagged commit', '          persist-credentials: false\n          ref: main\n      - name: The checkout is the tagged commit')), 'checks out ref main');
});

// The bridge pin (backlog R5): a wrong pin fails minutes after the tag push, not in build-win beside a Mac job.
test('the_release_tag_job_checks_the_bridge_pin_before_anything_is_built', () => {
  const { steps } = yaml.load(REAL_GPUI_RELEASE).jobs.tag;
  const name = 'The Windows bridge pin is a published setup';
  const at = steps.findIndex((s) => s.name === name);
  assert.deepEqual(steps[at], { name, env: { GH_TOKEN: '${{ github.token }}' }, run: 'node scripts/desktop-gpui-win-bridge.mjs check --pin clients/desktop/packaging/windows/bridge.json' });
  const from = REAL_GPUI_RELEASE.indexOf(`      - name: ${name}\n`);
  const body = REAL_GPUI_RELEASE.slice(from, REAL_GPUI_RELEASE.indexOf('      - name: ', from + 1));
  const moved = (before) => (t) => { const cut = t.replace(body, ''); assert.ok(cut.includes(before), before); return cut.replace(before, `${body}${before}`); };
  const pinned = 'the bridge pin check';
  // Gone, or only in another job, before its build or after it.
  assertReported(gpuiReleaseProblems((t) => t.replace(body, '')), pinned);
  assertReported(gpuiReleaseProblems(moved('      - name: Build the release binary\n')), pinned);
  assertReported(gpuiReleaseProblems(moved('      - name: The binary says the release\'s version and commit\n')), pinned);
  // After the gate, which may start a full desktop-gpui run and wait for it; before the tag is checked; twice.
  assertReported(gpuiReleaseProblems(moved("      - name: dilla-desktop's Cargo version is the tag's\n")), pinned);
  assertReported(gpuiReleaseProblems(moved('      - name: The release tag is the ref the workflow runs on, on a commit of main\n')), pinned);
  assertReported(gpuiReleaseProblems((t) => t.replace(body, `${body}${body}`)), pinned);
  // After a build step of the tag job's own.
  assertReported(gpuiReleaseProblems((t) => t.replace(body, `      - run: cargo build --release --locked -p dilla-desktop\n${body}`)), pinned);
  // Not the check: another command, a swallowed failure, a condition, another shell, folder or token.
  const run = 'run: node scripts/desktop-gpui-win-bridge.mjs check --pin clients/desktop/packaging/windows/bridge.json\n';
  for (const [what, to] of [
    ['mode', run.replace(' check ', ' mode ')], ['a swallowed failure', run.replace('\n', ' || true\n')],
    ['another pin', run.replace('windows/bridge.json', 'windows/other.json')], ['an if', `if: github.event_name == 'push'\n        ${run}`],
    ['a shell', `shell: bash\n        ${run}`], ['a folder', `working-directory: clients\n        ${run}`],
    ['continue-on-error', `continue-on-error: true\n        ${run}`],
  ]) assertReported(gpuiReleaseProblems((t) => t.replace(body, body.replace(run, to))), pinned, what);
  for (const [what, to] of [
    ['no token', ''], ['another variable', '          GH_TOKEN: ${{ github.token }}\n          GITHUB_REPOSITORY: o/r\n'], ['a secret', '          GH_TOKEN: ${{ secrets.RELEASE_TOKEN }}\n'],
  ]) assertReported(gpuiReleaseProblems((t) => t.replace(body, body.replace('          GH_TOKEN: ${{ github.token }}\n', to))), pinned, what);
});

test('the GPUI release leaves its release a draft for desktop-sign.yml (Task 14a)', () => {
  const publishStep = '      - name: Publish the release\n        env:\n          GH_TOKEN: ${{ github.token }}\n        run: gh release edit "$TAG" --draft=false\n';
  assertReported(gpuiReleaseProblems((t) => `${t}${publishStep}`), 'takes the release out of draft');
  assertReported(gpuiReleaseProblems((t) => t.replace('--verify-tag --draft --prerelease', '--verify-tag --draft=false --prerelease')), 'takes the release out of draft');
  assertReported(gpuiReleaseProblems((t) => `${t}      - run: gh api -X PATCH "repos/$GITHUB_REPOSITORY/releases/1" -F draft=false\n`), 'takes the release out of draft');
});

// desktop-sign.yml (GPUI release plan, Task 14a; renamed by the release split): main's workflow_run workflow, the only one holding release keys.
const GPUI_SIGN = '.github/workflows/desktop-sign.yml';
const REAL_GPUI_SIGN = readFileSync(join(REPO_ROOT, GPUI_SIGN), 'utf8');
function gpuiSignProblems(edit) {
  const edited = edit(REAL_GPUI_SIGN);
  assert.notEqual(edited, REAL_GPUI_SIGN, 'the edit changed nothing; the fixture drifted from desktop-sign.yml');
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-gpui-sign-'));
  mkdirSync(join(dir, '.github', 'workflows'), { recursive: true });
  writeFileSync(join(dir, GPUI_SIGN), edited);
  writeFileSync(join(dir, GPUI_RELEASE), REAL_GPUI_RELEASE);
  return checkDesktopGpuiSignWorkflow(dir);
}
/** Replaces `from` (which must exist) within the named job only. */
const inJob = (job, from, to) => (t) => {
  const start = t.indexOf(`\n  ${job}:\n`);
  const next = t.slice(start + 1).search(/\n {2}[a-z-]+:\n/);
  const end = next < 0 ? t.length : start + 1 + next;
  const body = t.slice(start, end);
  assert.ok(start >= 0 && body.includes(from), `${job}: ${from}`);
  return t.slice(0, start) + body.replace(from, to) + t.slice(end);
};

test('the Bot shard runs alone on a main push that same-tree skips', () => {
  const linux = yaml.load(readFileSync(join(REPO_ROOT, GPUI), 'utf8')).jobs['gpui-linux'];
  assert.equal(linux.strategy.matrix.shard, GPUI_SHARDS);
  assert.equal(linux.if, GPUI_LINUX_IF);
  assert.deepEqual(linux.needs, ['changes', 'same-tree']);
  assert.equal(linux.name, 'gpui-linux-x64-${{ matrix.shard }}', 'the release gate reads gpui-linux-x64-bot and gpui-linux-x64-bot-app (BOT_JOBS)');
  // The '["bot","bot-app"]' literal and the push clause are what keep the Bot shard on a covered main push (the alpha.24 failure mode).
  assert.equal(GPUI_SHARDS, `\${{ fromJSON(needs.same-tree.outputs.skip == 'true' && '["bot","bot-app"]' || needs.changes.outputs.linux_shards) }}`);
  assert.equal(GPUI_LINUX_IF, "${{ !cancelled() && needs.changes.outputs.linux_shards != '[]' && (needs.same-tree.outputs.skip != 'true' || github.event_name == 'push') }}");
  assertReported(gpuiProblems(inJob('gpui-linux', `'["bot","bot-app"]'`, `'[]'`)), 'the gpui-linux matrix must be');
  // One Bot shard on a covered push proves half of the suites.
  for (const one of [`'["bot"]'`, `'["bot-app"]'`]) assertReported(gpuiProblems(inJob('gpui-linux', `'["bot","bot-app"]'`, one)), 'the gpui-linux matrix must be');
  assertReported(gpuiProblems(inJob('gpui-linux', `'["bot","bot-app"]'`, `'["client","bot","desktop","media"]'`)), 'the gpui-linux matrix must be');
  assertReported(gpuiProblems(inJob('gpui-linux', " || github.event_name == 'push')", ')')), 'job "gpui-linux" must run with');
  assertReported(gpuiProblems(inJob('gpui-linux', "needs.changes.outputs.linux_shards != '[]' && ", '')), 'job "gpui-linux" must run with');
  // The plain same-tree gate would skip the Bot shard with the rest.
  assertReported(gpuiProblems(inJob('gpui-linux', `    if: ${GPUI_LINUX_IF}\n`, `    if: ${SAME_TREE_IF}\n`)), 'job "gpui-linux" must run with');
});

test('desktop-gpui triggers on every change and always reports desktop-gpui-ok', () => {
  assert.deepEqual(REQUIRED_JOBS['desktop-gpui'], ['check-tree', 'same-tree', 'changes', 'gpui', 'gpui-linux', 'gpui-mac-package', 'gpui-win-package', 'desktop-gpui-ok', 'nightly-report']);
  const ok = yaml.load(readFileSync(join(REPO_ROOT, GPUI), 'utf8')).jobs['desktop-gpui-ok'];
  assert.equal(ok.if, 'always()');
  assert.deepEqual(ok.needs, ['check-tree', 'same-tree', 'changes', 'gpui', 'gpui-linux', 'gpui-mac-package', 'gpui-win-package']);
  // A paths filter at either trigger leaves the required check unreported on a change it filters out.
  assertReported(gpuiProblems((text) => text.replace('  pull_request:\n', "  pull_request:\n    paths:\n      - 'clients/desktop/**'\n")), 'with no paths');
  assertReported(gpuiProblems((text) => text.replace('    branches: [main]\n', "    branches: [main]\n    paths-ignore:\n      - 'docs/**'\n")), 'with no paths');
  assertReported(gpuiProblems((text) => text.replace('  pull_request:\n', '')), 'with no paths');
  // The ok job: job-level if: always(), every job but nightly-report, and the needs rule.
  assertReported(gpuiProblems(inJob('desktop-gpui-ok', '    if: always()\n', '')), 'must carry the job-level if: always()');
  assertReported(gpuiProblems(inJob('desktop-gpui-ok', '    if: always()\n', "    if: ${{ !cancelled() }}\n")), 'must carry the job-level if: always()');
  assertReported(gpuiProblems(inJob('desktop-gpui-ok', ', gpui-win-package]', ']')), 'must list every other job but nightly-report');
  assertReported(gpuiProblems(inJob('desktop-gpui-ok', 'needs: [check-tree, ', 'needs: [')), 'must list every other job but nightly-report');
  assertReported(gpuiProblems(inJob('desktop-gpui-ok', NEW_OK_STEP, '')), 'must pass only when every needed job ended success or skipped');
  assertReported(gpuiProblems(inJob('desktop-gpui-ok', ' or .result == "skipped"', ' or .result == "skipped" or .result == "cancelled"')), 'must pass only when every needed job ended success or skipped');
  assertReported(gpuiProblems((text) => text.replace('\n  desktop-gpui-ok:\n', '\n  desktop-gpui-okx:\n')), 'missing job "desktop-gpui-ok"');
  // always() is the ok job's alone: elsewhere it is the fail-open escape hatch.
  assertReported(gpuiProblems(inJob('gpui-mac-package', `    if: ${gpuiRootIf('gpui-mac-package')}\n`, '    if: always()\n')), 'forbidden "if: always()"');
  assertReported(gpuiProblems(inJob('gpui', '    timeout-minutes: 120', '    continue-on-error: true\n    timeout-minutes: 120')), 'forbidden "continue-on-error"');
  // Exactly REQUIRED_JOBS['desktop-gpui']: a job outside it is reported.
  assertReported(gpuiProblems((text) => text.replace('\n  desktop-gpui-ok:\n', '\n  extra:\n    needs: [same-tree]\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n  desktop-gpui-ok:\n')), 'job "extra" does not belong');
});

test('only desktop-gpui narrows its main push, from the last green main push run (ruling T4-b)', () => {
  // desktop-gpui's changes job: the push-base lookup on a push to main, its output passed on, actions: read.
  assertReported(gpuiProblems(inJob('changes', '          PUSH_BASE_SHA: ${{ steps.base.outputs.base }}\n', '')), 'the changes job must be exactly');
  assertReported(gpuiProblems(inJob('changes', "        if: github.event_name == 'push' && github.ref == 'refs/heads/main'\n        run: node scripts/ci-push-base.mjs\n", '        run: node scripts/ci-push-base.mjs\n')), 'the changes job must be exactly');
  assertReported(gpuiProblems(inJob('changes', '      actions: read\n', '')), 'the changes job must be exactly');
  // server.yml's main push runs every area: the release gate counts it as a full run.
  const narrowed = checkServerWorkflow(fixture(REAL_CI.replace("          BASE_SHA: ${{ github.event.pull_request.base.sha }}\n", "          BASE_SHA: ${{ github.event.pull_request.base.sha }}\n          PUSH_BASE_SHA: ${{ steps.base.outputs.base }}\n")));
  assert.ok(narrowed.some((p) => p.includes('narrows its main push')), narrowed.join('\n'));
});

test('a desktop-gpui root runs only for its areas', () => {
  for (const root of ['gpui', 'gpui-mac-package', 'gpui-win-package']) {
    assert.equal(gpuiRootIf(root), "${{ !cancelled() && needs.same-tree.outputs.skip != 'true' && (needs.changes.outputs.desktop != 'false') }}", root);
    assert.equal(gpuiRootIf(root), `\${{ !cancelled() && needs.same-tree.outputs.skip != 'true' && (${gateExpression('desktop-gpui', root)}) }}`, root);
    // The plain same-tree gate alone would run the three OS builds for a server-only change.
    assertReported(gpuiProblems(inJob(root, `    if: ${gpuiRootIf(root)}\n`, `    if: ${SAME_TREE_IF}\n`)), `job "${root}" must need only changes and same-tree`);
  }
  assert.deepEqual(Object.keys(JOB_GATES['desktop-gpui']).sort(), ['gpui', 'gpui-mac-package', 'gpui-win-package']);
  // The strings and design tokens tests run in the gpui job, right after the strings freshness test.
  const gpui = yaml.load(readFileSync(join(REPO_ROOT, GPUI), 'utf8')).jobs.gpui.steps.map((step) => step.run);
  assert.equal(gpui.indexOf(`${DESKTOP_NODE_TESTS}`), gpui.indexOf('node --test scripts/gen-gpui-strings.test.mjs') + 1);
});

test('the real GPUI sign workflow passes every rule, and the CLI runs the check', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-gpui-sign-missing-'));
  assert.deepEqual(checkDesktopGpuiSignWorkflow(dir), ['desktop-sign.yml: missing']);
  assert.match(readFileSync(SCRIPT_PATH, 'utf8'), /\.\.\.checkDesktopGpuiSignWorkflow\(root\)/);
});

test('the GPUI sign workflow runs main\'s file on the release workflow\'s completion only, with no workflow token', () => {
  assertReported(gpuiSignProblems((t) => t.replace("workflows: ['desktop release']", "workflows: ['desktop gpui release']")), 'must run only on workflow_run');
  // The release split: the releases feed is signed in its own workflow; alpha.33 Task 2's dispatch takes tag and
  // release_run and nothing else.
  assertReported(gpuiSignProblems((t) => t.replace('  workflow_dispatch:\n    inputs:\n', "  workflow_dispatch:\n    inputs:\n      releases_only:\n        required: true\n        type: boolean\n        default: true\n")), 'must run only on workflow_run');
  assertReported(gpuiSignProblems(inJob('feed', '    env:\n      VERSION: ${{ needs.gate.outputs.version }}\n', '    env:\n      VERSION: ${{ needs.gate.outputs.version }}\n      ONLY: ${{ inputs.releases_only }}\n')), 'reads a dispatch input');
  assertReported(gpuiSignProblems((t) => t.replace('    types: [completed]\n', '    types: [completed]\n  push:\n')), 'must run only on workflow_run');
  assertReported(gpuiSignProblems((t) => t.replace('    types: [completed]\n', '    types: [completed]\n    branches: [main]\n')), 'must run only on workflow_run');
  assertReported(gpuiSignProblems((t) => t.replace('permissions: {}\n', 'permissions:\n  contents: read\n')), 'workflow permissions must be exactly {}');
  assertReported(gpuiSignProblems((t) => t.replace('permissions: {}\n', 'permissions: {}\nconcurrency: sign\n')), 'workflow concurrency group');
  assertReported(gpuiSignProblems((t) => t.replace("    if: github.event_name == 'workflow_dispatch' || github.event.workflow_run.conclusion == 'success'\n", '')), 'job "gate" must carry exactly if:');
  // CI speed, Task 5: the gate reads the open ci-nightly issue (issues: read) and never dispatches (no actions: write).
  assertReported(gpuiSignProblems((t) => t.replace('      actions: read\n      issues: read\n', '      actions: read\n')), 'job "gate" permissions must be exactly');
  assertReported(gpuiSignProblems((t) => t.replace('      actions: read\n      issues: read\n', '      actions: write\n      issues: read\n')), 'job "gate" permissions must be exactly');
  assertReported(gpuiSignProblems((t) => t.replace("inputs.tag || github.event.workflow_run.head_branch }}\n          HINT_RUN", "inputs.tag || github.event.workflow_run.head_sha }}\n          HINT_RUN")), "trusts the triggering run's");
});

// alpha.33 Task 2: a starved sign run is dispatched afresh (ci-rerun-starved), so desktop-sign.yml takes a dispatch with
// exactly two string inputs. They reach the gate as the same untrusted hints as the workflow_run's, and nowhere else.
const SIGN_HINT_TAG = "          HINT_TAG: ${{ github.event_name == 'workflow_dispatch' && inputs.tag || github.event.workflow_run.head_branch }}\n";
const SIGN_HINT_RUN = "          HINT_RUN: ${{ github.event_name == 'workflow_dispatch' && inputs.release_run || github.event.workflow_run.id }}\n";
const SIGN_RUN_NAME = "run-name: desktop sign ${{ github.event_name == 'workflow_dispatch' && inputs.tag || github.event.workflow_run.head_branch }}\n";
test('the GPUI sign workflow takes a dispatch with exactly a tag and a release run, read only as the gate\'s hints', () => {
  assert.ok(REAL_GPUI_SIGN.includes(SIGN_HINT_TAG) && REAL_GPUI_SIGN.includes(SIGN_HINT_RUN) && REAL_GPUI_SIGN.includes(SIGN_RUN_NAME));
  assert.deepEqual(yaml.load(REAL_GPUI_SIGN).on, {
    workflow_run: { workflows: ['desktop release'], types: ['completed'] },
    workflow_dispatch: { inputs: { tag: { type: 'string', required: true }, release_run: { type: 'string', required: true } } },
  });
  // The dispatch's shape is pinned: no third input, no optional one, no other trigger name.
  assertReported(gpuiSignProblems((t) => t.replace('      release_run:\n', '      ref:\n        type: string\n        required: true\n      release_run:\n')), 'must run only on workflow_run');
  assertReported(gpuiSignProblems((t) => t.replace(/(      tag:\n        type: string\n        required: )true/, '$1false')), 'must run only on workflow_run');
  assertReported(gpuiSignProblems((t) => t.replace('  workflow_dispatch:\n', '  workflow_dispatch_x:\n')), 'must run only on workflow_run');
  // inputs.tag reaching a run: line, or any env but the gate's two hints, is refused.
  assertReported(gpuiSignProblems(inJob('gate', '        run: node scripts/desktop-gpui-gate.mjs gate "$RUNNER_TEMP/draft"\n', '        run: node scripts/desktop-gpui-gate.mjs gate "$RUNNER_TEMP/draft" "${{ inputs.tag }}"\n')), 'reads a dispatch input');
  assertReported(gpuiSignProblems(inJob('build-mac', '      VERSION: ${{ needs.gate.outputs.version }}\n', '      VERSION: ${{ needs.gate.outputs.version }}\n      TAG: ${{ inputs.tag }}\n')), 'reads a dispatch input');
  assertReported(gpuiSignProblems(inJob('gate', SIGN_HINT_TAG, SIGN_HINT_TAG.replace("github.event_name == 'workflow_dispatch' && ", ''))), 'reads a dispatch input');
  assertReported(gpuiSignProblems(inJob('gate', SIGN_HINT_RUN, '          HINT_RUN: ${{ inputs.release_run }}\n')), 'reads a dispatch input');
  assertReported(gpuiSignProblems((t) => t.replace(SIGN_RUN_NAME, 'run-name: desktop sign ${{ inputs.tag }}\n')), 'run-name');
  assertReported(gpuiSignProblems((t) => t.replace(SIGN_RUN_NAME, '')), 'run-name');
  // The gate runs on a dispatch or a green release run only.
  assertReported(gpuiSignProblems((t) => t.replace("    if: github.event_name == 'workflow_dispatch' || github.event.workflow_run.conclusion == 'success'\n", "    if: github.event_name == 'workflow_dispatch' || true\n")), 'job "gate" must carry exactly if:');
  // A dispatched run is still a first attempt only, on every keyed job.
  for (const [name, shell] of [['build-mac', ''], ['build-win', '        shell: bash\n']]) {
    assertReported(gpuiSignProblems(inJob(name, `      - name: First attempt only\n${shell}        run: test "$GITHUB_RUN_ATTEMPT" = 1\n`, '')), `job "${name}" must start with the step`);
  }
});

const FEED_IF = "    if: needs.gate.outputs.dry_run == 'false'\n";
const METADATA_KEY = '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n';

test('the GPUI sign workflow attests both keyed builds twice, the second only after the first failed', () => {
  const step = (name) => new RegExp(`      - name: ${name}\\n[\\s\\S]*?(?=      - uses: actions/upload-artifact)`);
  // A: the macOS wait and retry are gone while the first step keeps continue-on-error.
  assertReported(gpuiSignProblems((t) => t.replace(/      - name: Wait before retrying the attestation\n        if: steps\.attest-mac[\s\S]*?(?=      - uses: actions\/upload-artifact)/, '')), 'build-mac attests exactly');
  // B: the Windows retry is fail-open.
  assertReported(gpuiSignProblems((t) => t.replace("        if: steps.attest-win.outcome == 'failure'\n        uses: actions/attest", "        if: steps.attest-win.outcome == 'failure'\n        id: attest-win-retry\n        continue-on-error: true\n        uses: actions/attest")), 'build-win: the attestation retry runs only if');
  assertReported(gpuiSignProblems((t) => t.replace("        if: steps.attest-win.outcome == 'failure'\n        uses: actions/attest", "        if: steps.attest-win.outcome == 'failure'\n        continue-on-error: true\n        uses: actions/attest")), 'build-win: the attestation retry runs only if');
  // C: the Windows retry runs on the wrong outcome; the wait on none.
  assertReported(gpuiSignProblems((t) => t.replace("(retry)\n        if: steps.attest-win.outcome == 'failure'", "(retry)\n        if: steps.attest-win.outcome == 'cancelled'")), 'build-win: the attestation retry runs only if');
  assertReported(gpuiSignProblems((t) => t.replace("        if: steps.attest-mac.outcome == 'failure'\n        run: sleep 120", '        run: sleep 120')), 'build-mac: the step after the first attestation waits');
  // D: the Windows attestation is gone; a macOS subject is dropped; the first step loses its escape hatch.
  assertReported(gpuiSignProblems((t) => t.replace(step('Build-provenance attestation over the setup and the MSIX'), '')), 'build-win attests exactly');
  assertReported(gpuiSignProblems((t) => t.replace(/ {12}\$\{\{ runner\.temp \}\}\/mac-dist\/dilla-\$\{\{ needs\.gate\.outputs\.version \}\}-mac-arm64\.zip\n/, '')), 'build-mac attests exactly');
  assertReported(gpuiSignProblems((t) => t.replace('        id: attest-mac\n        continue-on-error: true\n', '        id: attest-mac\n')), 'build-mac: the first attestation step has id: attest-mac and continue-on-error: true');
  // The escape hatch is the first attestation's alone: any other continue-on-error is still forbidden.
  assertReported(gpuiSignProblems((t) => t.replace('        id: attest-mac\n', '        id: other\n')), 'forbidden "continue-on-error"');
});

test('the GPUI sign workflow signs no releases feed and commits a desktop release\'s folders to gh-pages', () => {
  assert.ok(REAL_GPUI_SIGN.includes(FEED_IF), FEED_IF);
  // The release split: the releases feed is signed in its own workflow; a releases job here does not belong.
  assert.doesNotMatch(REAL_GPUI_SIGN, /releases-feed\.mjs|releases_only|^ {2}releases-/m);
  assertReported(gpuiSignProblems((t) => t.replace('  feed:\n', '  releases-sign:\n    needs: [gate, publish]\n    runs-on: ubuntu-24.04\n    steps:\n      - run: node scripts/releases-feed.mjs fetch x\n  feed:\n')), 'jobs must be exactly gate, build-mac, build-win, starved-watchdog, sign, attach, publish, store-submit, feed, ask-releases-feed');
  // The push is checked against the API's newest vetted desktop release, so a dropped feed fails loudly.
  assertReported(gpuiSignProblems(inJob('feed', '      - name: The live site serves the committed feeds and the newest vetted desktop release\n        env:\n          GH_TOKEN: ${{ github.token }}\n', '      - name: The live site serves the committed feeds and the newest vetted desktop release\n')), 'must have exactly env');
  // Task 9: no Pages artifact, no github-pages environment, no pages or id-token permission.
  assert.doesNotMatch(REAL_GPUI_SIGN, /deploy-pages|upload-pages-artifact|github-pages|pages: write/);
  assertReported(gpuiSignProblems(inJob('feed', '    environment: desktop-release\n', '    environment: github-pages\n')), 'job "feed" must run in environment: desktop-release');
  assertReported(gpuiSignProblems(inJob('feed', '    permissions:\n      contents: read\n', '    permissions:\n      contents: read\n      pages: write\n      id-token: write\n')), 'job "feed" permissions must be exactly');
  // The deploy key pushes gh-pages: feed never holds contents: write.
  assertReported(gpuiSignProblems(inJob('feed', '    permissions:\n      contents: read\n', '    permissions:\n      contents: write\n')), 'job "feed" permissions must be exactly');
  assertReported(gpuiSignProblems(inJob('feed', `      - name: Push gh-pages`, '      - uses: actions/deploy-pages@368f82528645a54fb793d4d04e342629a3f51346 # v5.0.1\n      - name: Push gh-pages')), 'deploys a Pages artifact');
  // gpui-alpha/ for every tag (final review I4): dropping its commit, or committing a desktop-v tag's without checking
  // it against the branch's frozen feed, is refused.
  assertReported(gpuiSignProblems(inJob('feed', '          node scripts/pages-branch.mjs commit "$RUNNER_TEMP/pages" gpui-alpha "$RUNNER_TEMP/folders/gpui-alpha" "gpui-alpha: $TAG"\n', '')), 'job "feed"');
  assertReported(gpuiSignProblems(inJob('feed', '            *) node scripts/desktop-gpui-feed.mjs check-resign "$RUNNER_TEMP/pages/gpui-alpha/', '            *) true "$RUNNER_TEMP/pages/gpui-alpha/')), 'job "feed" lost its pinned step');
  // The check runs between the clone and the commit: moved after the commit it compares the new document with itself.
  const resignStep = REAL_GPUI_SIGN.slice(REAL_GPUI_SIGN.indexOf('      - name: The re-signed gpui-alpha feed is the branch\'s'), REAL_GPUI_SIGN.indexOf('      - name: Commit desktop/ and gpui-alpha/\n'));
  const commitStep = REAL_GPUI_SIGN.slice(REAL_GPUI_SIGN.indexOf('      - name: Commit desktop/ and gpui-alpha/\n'), REAL_GPUI_SIGN.indexOf('      - name: Push gh-pages'));
  assert.ok(resignStep.includes('check-resign') && commitStep.includes('pages-branch.mjs commit'));
  assertReported(gpuiSignProblems((t) => t.replace(resignStep + commitStep, commitStep + resignStep)), 'job "feed" must check the re-signed gpui-alpha/ against the gh-pages checkout after the clone and before the commit');
  // The live check covers this job's folders, desktop/ and gpui-alpha/, for every tag.
  assertReported(gpuiSignProblems(inJob('feed', 'run: node scripts/desktop-gpui-pages.mjs verify "$RUNNER_TEMP/pages" desktop gpui-alpha\n', 'run: node scripts/desktop-gpui-pages.mjs verify "$RUNNER_TEMP/pages" desktop\n')), 'job "feed"');
  // And nothing reported on the real file.
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
});

test('the GPUI sign workflow signs the feed with the gated tag', () => {
  assertReported(gpuiSignProblems(inJob('sign', '      TAG: ${{ needs.gate.outputs.tag }}\n', '')), 'job "sign" must set env TAG');
  for (const name of ['attach', 'publish']) {
    assertReported(gpuiSignProblems(inJob(name, '      TAG: ${{ needs.gate.outputs.tag }}\n', '      TAG: desktop-gpui-v${{ needs.gate.outputs.version }}\n')), `job "${name}" must set env TAG`);
  }
  assertReported(gpuiSignProblems(inJob('sign', ' "$RUNNER_TEMP/signed" --tag "$TAG"', ' "$RUNNER_TEMP/signed"')), 'job "sign"');
  // A desktop-v tag re-signs the frozen format-1 feed (final review I4): the signing step is given its folder, and the
  // next step checks the re-sign changed only the dates.
  assertReported(gpuiSignProblems(inJob('sign', ' --tag "$TAG" --frozen "$RUNNER_TEMP/frozen"', ' --tag "$TAG"')), 'job "sign"');
  assertReported(gpuiSignProblems(inJob('sign', '*) node scripts/desktop-gpui-feed.mjs check-resign "$RUNNER_TEMP/frozen/', '*) true "$RUNNER_TEMP/frozen/')), 'job "sign"');
  // The frozen feed is fetched in its own step, with exactly the credential helper's env; the signing step never
  // gets the network.
  assertReported(gpuiSignProblems(inJob('sign', '      - name: Fetch the frozen gpui-alpha feed (a desktop-v tag)\n        env:\n', '      - name: Fetch the frozen gpui-alpha feed (a desktop-v tag)\n        env:\n          EXTRA: x\n')), 'must have exactly env');
  assertReported(gpuiSignProblems(inJob('sign', METADATA_KEY, `${METADATA_KEY}          GIT_CONFIG_COUNT: '1'\n`)), 'must have exactly env');
});

test('the metadata key is named only in sign', () => {
  // One signing step, in desktop-release; nowhere else.
  assertReported(gpuiSignProblems(inJob('feed', '      - name: Fetch the signed feed\n', `      - name: Fetch the signed feed\n        env:\n${METADATA_KEY}`)), 'names a secret it may not');
  for (const name of ['attach', 'publish']) {
    assertReported(gpuiSignProblems(inJob(name, '          GH_TOKEN: ${{ github.token }}\n          RELEASE_ID', `          GH_TOKEN: \${{ github.token }}\n${METADATA_KEY}          RELEASE_ID`)), 'names a secret it may not');
  }
  // The step keeps its name but loses the key: the key is named exactly once.
  assertReported(gpuiSignProblems(inJob('sign', METADATA_KEY, '')), 'DESKTOP_METADATA_KEY_A must be named exactly once, in sign');
  // The key and the network never meet: the signing step holds only the key.
  assertReported(gpuiSignProblems(inJob('sign', METADATA_KEY, `${METADATA_KEY}          GH_TOKEN: \${{ github.token }}\n`)), 'must have exactly env');
});

test('the GPUI sign workflow names each secret in its one signing step only, in desktop-release', () => {
  assertReported(gpuiSignProblems(inJob('build-win', '      VERSION: ${{ needs.gate.outputs.version }}\n', '      VERSION: ${{ needs.gate.outputs.version }}\n      CSC_LINK: ${{ secrets.CSC_LINK }}\n')), 'names a secret at job level');
  assertReported(gpuiSignProblems(inJob('build-mac', '      - name: The DMG and the app pass Gatekeeper and run\n', '      - name: The DMG and the app pass Gatekeeper and run\n        env:\n          CSC_LINK: ${{ secrets.CSC_LINK }}\n')), 'names a secret it may not');
  assertReported(gpuiSignProblems(inJob('sign', '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}', '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_B }}')), 'names a secret it may not');
  assertReported(gpuiSignProblems(inJob('sign', '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}', '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n          CSC_LINK: ${{ secrets.CSC_LINK }}')), 'names a secret it may not');
  for (const name of ['attach', 'publish']) {
    assertReported(gpuiSignProblems(inJob(name, '          GH_TOKEN: ${{ github.token }}\n          RELEASE_ID', '          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}\n          RELEASE_ID')), 'names a secret it may not');
  }
  assertReported(gpuiSignProblems(inJob('sign', '        run: node scripts/desktop-gpui-feed.mjs build', '        run: echo "${{ toJSON(secrets) }}" && node scripts/desktop-gpui-feed.mjs build')), 'toJSON(secrets)');
  assertReported(gpuiSignProblems(inJob('sign', '    environment: desktop-release\n', '')), 'job "sign" must run in environment: desktop-release');
  assertReported(gpuiSignProblems(inJob('build-mac', '    environment: desktop-release\n', '')), 'job "build-mac" must run in environment: desktop-release');
  assertReported(gpuiSignProblems(inJob('attach', '    runs-on: ubuntu-24.04\n', '    runs-on: ubuntu-24.04\n    environment: desktop-release\n')), 'job "attach" must enter no environment');
  assertReported(gpuiSignProblems(inJob('build-mac', '      - name: Package, sign and notarize Dilla.app and the DMG (the only step with the Apple secrets)\n', '      - name: Package and sign\n')), 'lost its signing step');
  assertReported(gpuiSignProblems(inJob('build-mac', '[ -z "$missing" ] || { echo', '[ -n "$missing" ] && { echo')), 'lost its pinned step');
});

test('the GPUI sign workflow runs once, builds the gated commit cleanly and checks main\'s code out elsewhere', () => {
  for (const name of ['sign', 'attach']) {
    assertReported(gpuiSignProblems(inJob(name, '      - name: First attempt only\n        run: test "$GITHUB_RUN_ATTEMPT" = 1\n', '')), `job "${name}" must start with the step`);
  }
  assertReported(gpuiSignProblems(inJob('build-mac', '          ref: ${{ needs.gate.outputs.sha }}\n', '          ref: ${{ github.event.workflow_run.head_branch }}\n')), 'job "build-mac" must check out ref');
  assertReported(gpuiSignProblems(inJob('sign', '      - uses: ' + use('actions/checkout') + '\n        with:\n', '      - uses: ' + use('actions/checkout') + '\n        with:\n          ref: ${{ needs.gate.outputs.sha }}\n')), "it runs main's code only");
  assertReported(gpuiSignProblems(inJob('build-win', 'run: cargo build --release --locked -p dilla-desktop', 'run: cargo build --release -p dilla-desktop')), 'build-win runs exactly one');
  assertReported(gpuiSignProblems(inJob('build-mac', '          DILLA_BUILD_SHA: ${{ needs.gate.outputs.sha }}\n', '')), 'build-mac runs exactly one');
  assertReported(gpuiSignProblems(inJob('build-mac', '      - run: rustup show active-toolchain\n', '      - uses: ' + use('actions/cache/restore') + '\n        with:\n          path: target\n          key: k\n      - run: rustup show active-toolchain\n')), 'restores or saves a cache');
  assertReported(gpuiSignProblems(inJob('build-win', '          package-manager-cache: false\n', '')), 'package-manager-cache: false');
  assertReported(gpuiSignProblems(inJob('sign', '          name: desktop-gpui-win-x64\n          path: assets\n          digest-mismatch: error\n', '          name: desktop-gpui-win-x64\n          path: assets\n')), 'without digest-mismatch: error');
  assertReported(gpuiSignProblems(inJob('gate', '    permissions:\n      contents: write\n', '    permissions:\n      contents: write\n      packages: write\n')), 'job "gate" permissions');
  assertReported(gpuiSignProblems(inJob('sign', '    permissions:\n      contents: read\n', '    permissions:\n      contents: write\n')), 'job "sign" permissions');
  assertReported(pinProblems({ 'desktop-sign.yml': inJob('build-mac', '      - uses: ' + use('actions/checkout'), '      - uses: actions/checkout@v7') }), 'actions/checkout@v7 must be pinned');
});

test('every pinned step of the GPUI sign workflow is enforced', () => {
  for (const [job, pins] of Object.entries(GPUI_SIGN_STEPS)) {
    for (const pin of pins) {
      const needle = pin.replace(/^run: /, '');
      if (!REAL_GPUI_SIGN.includes(needle)) assert.fail(`the pin is not in the workflow: ${pin}`);
      const problems = gpuiSignProblems((t) => t.split(needle).join('true'));
      assert.ok(problems.some((p) => p.includes(`job "${job}"`) || p.includes(job)), `${job}: ${pin}\n${problems.join('\n')}`);
    }
  }
});

// The Windows Store plan (Task 6): build-win packages the MSIX (a workflow artifact, never a release asset) and keeps a
// win-x64 setup chosen by the bridge mode; sign adds windowsStore only when listed; store-submit submits after publish.
test('build-win gates on the Store identity, keeps the MSIX as an artifact and picks the setup by the bridge mode', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  const buildWin = yaml.load(REAL_GPUI_SIGN).jobs['build-win'];
  const names = buildWin.steps.map((s) => s.name ?? s.uses ?? s.run);
  const at = (name) => names.indexOf(name);
  assert.ok(at('The binary says the release\'s version and commit') < at('Store gate'));
  assert.ok(at('Store gate') < at('Package the MSIX') && at('Package the MSIX') < at('Upload the MSIX') && at('Upload the MSIX') < at('Build the Windows setup (installer, or the bridge)'));
  // The order: Store gate, then the MSIX, then its upload, then the setup.
  const block = (name) => { const start = REAL_GPUI_SIGN.indexOf(`      - name: ${name}\n`); const end = REAL_GPUI_SIGN.indexOf('      - ', start + 10); return REAL_GPUI_SIGN.slice(start, end); };
  const gate = block('Store gate');
  const pkg = block('Package the MSIX');
  assertReported(gpuiSignProblems((t) => t.replace(gate + pkg, pkg + gate)), 'job "build-win" runs the Store gate, then "Package the MSIX", then "Upload the MSIX", then the setup');
  assertReported(gpuiSignProblems((t) => t.replace(gate, '')), 'job "build-win"');
  assertReported(gpuiSignProblems(inJob('build-win', 'run: node scripts/store-identity.mjs github-output', 'run: echo "listed=true" >> "$GITHUB_OUTPUT"')), 'job "build-win"');
  // The artifact: its name, 30 days, the MSIX's own folder.
  assertReported(gpuiSignProblems(inJob('build-win', '          name: desktop-gpui-win-msix\n', '          name: desktop-gpui-win-store\n')), 'job "build-win"');
  assertReported(gpuiSignProblems(inJob('build-win', '          retention-days: 30\n', '          retention-days: 3\n')), 'job "build-win" step "Upload the MSIX" must upload');
  assertReported(gpuiSignProblems(inJob('build-win', '-OutDir "$env:RUNNER_TEMP/msix"', '-OutDir "$env:RUNNER_TEMP/win-dist"')), 'job "build-win"');
  // The setup step branches on the mode: the installer script for installer and build-bridge, carry for carry.
  assertReported(gpuiSignProblems(inJob('build-win', 'mode="$(node scripts/desktop-gpui-win-bridge.mjs mode --pin clients/desktop/packaging/windows/bridge.json)"', 'mode=installer')), 'job "build-win"');
  assertReported(gpuiSignProblems(inJob('build-win', '            installer|build-bridge) pwsh', '            installer) pwsh')), 'job "build-win"');
  assertReported(gpuiSignProblems(inJob('build-win', '            carry) node scripts/desktop-gpui-win-bridge.mjs carry', '            carry) echo node scripts/desktop-gpui-win-bridge.mjs carry')), 'job "build-win"');
  assertReported(gpuiSignProblems(inJob('build-win', '          GH_TOKEN: ${{ github.token }}\n', '')), 'job "build-win" step');
  // The outputs listed and web_page (and the MSIX digest) are the Store gate's, exactly.
  assertReported(gpuiSignProblems(inJob('build-win', '      listed: ${{ steps.store.outputs.listed }}\n', '      listed: true\n')), 'job "build-win" outputs must be exactly');
  assertReported(gpuiSignProblems(inJob('build-win', '      web_page: ${{ steps.store.outputs.web_page }}\n', '')), 'job "build-win" outputs must be exactly');
  // Attested twice, both steps over the subjects step's list.
  assertReported(gpuiSignProblems((t) => t.replace('          subject-path: ${{ steps.subjects.outputs.paths }}\n', '          subject-path: ${{ runner.temp }}/win-dist/dilla-${{ needs.gate.outputs.version }}-win-x64-setup.exe\n')), 'build-win attests exactly the 1 asset (${{ steps.subjects.outputs.paths }})');
});

// Fix round 1, ruling I1: build-win attests on every run: the setup alone on the D9 dry run, the setup and the MSIX on a
// real run, one subject per line (F3).
test('build-win attests on every run: the setup on the dry run, the setup and the MSIX on a real run', () => {
  assert.equal(GPUI_WIN_ATTEST_SUBJECTS, '${{ steps.subjects.outputs.paths }}');
  const steps = yaml.load(REAL_GPUI_SIGN).jobs['build-win'].steps;
  const attest = steps.filter((s) => String(s.uses ?? '').startsWith('actions/attest-build-provenance@'));
  assert.equal(attest.length, 2);
  assert.ok(!Object.hasOwn(attest[0], 'if'), 'the first attestation has no dry_run-only if');
  for (const step of attest) assert.equal(step.with['subject-path'], GPUI_WIN_ATTEST_SUBJECTS);
  // The subjects script itself, both states (cygpath stubbed: the Windows runner's turns D:\a\_temp into D:/a/_temp).
  const subjects = steps.find((s) => s.id === 'subjects');
  assert.equal(subjects.run, GPUI_WIN_SUBJECTS_RUN);
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-subjects-'));
  writeFileSync(join(dir, 'cygpath'), '#!/bin/sh\n[ "$1" = -m ] && echo "D:/a/_temp"\n', { mode: 0o755 });
  const outputs = (dryRun) => {
    const out = join(dir, `out-${dryRun}`);
    writeFileSync(out, '');
    const run = spawnSync('/bin/bash', ['-e', '-c', subjects.run], { encoding: 'utf8', env: { PATH: `${dir}:${process.env.PATH}`, RUNNER_TEMP: 'D:\\a\\_temp', VERSION: '0.2.0-alpha.39', DRY_RUN: dryRun, GITHUB_OUTPUT: out } });
    return { status: run.status, text: readFileSync(out, 'utf8') };
  };
  assert.deepEqual(outputs('true'), { status: 0, text: 'paths<<DILLA_SUBJECTS\nD:/a/_temp/win-dist/dilla-0.2.0-alpha.39-win-x64-setup.exe\nDILLA_SUBJECTS\n' });
  assert.deepEqual(outputs('false'), { status: 0, text: 'paths<<DILLA_SUBJECTS\nD:/a/_temp/win-dist/dilla-0.2.0-alpha.39-win-x64-setup.exe\nD:/a/_temp/msix/dilla-0.2.0-alpha.39-win-x64.msix\nDILLA_SUBJECTS\n' });
  assert.equal(outputs('').status, 1);
  // A dry_run-only if on the attestation, the subjects step moved after it or edited, its env changed: each reported.
  assertReported(gpuiSignProblems(inJob('build-win', '      - name: Build-provenance attestation over the setup and the MSIX\n        id: attest-win\n', "      - name: Build-provenance attestation over the setup and the MSIX\n        if: needs.gate.outputs.dry_run == 'false'\n        id: attest-win\n")), 'the attestation runs on every run');
  assertReported(gpuiSignProblems(inJob('build-win', '              false) echo "$tmp/msix/dilla-$VERSION-win-x64.msix" ;;\n', '              false) ;;\n')), 'job "build-win" step `tmp=');
  assertReported(gpuiSignProblems(inJob('build-win', '              true) ;;\n', '              true) echo "$tmp/msix/dilla-$VERSION-win-x64.msix" ;;\n')), 'job "build-win" step `tmp=');
  assertReported(gpuiSignProblems(inJob('build-win', '          DRY_RUN: ${{ needs.gate.outputs.dry_run }}\n', "          DRY_RUN: 'false'\n")), 'job "build-win" step `tmp=');
  assertReported(gpuiSignProblems(inJob('build-win', '        id: subjects\n', '        id: paths\n')), 'computes the attestation subjects');
});

// Fix round 1, ruling I2: a failed store-submit never turns the run red, so releases-feed still signs.
test('a failed store-submit leaves the desktop sign run green, so releases-feed still signs', () => {
  const doc = yaml.load(REAL_GPUI_SIGN);
  assert.equal(doc.jobs['store-submit']['continue-on-error'], true);
  assert.equal(doc.jobs['store-submit']['timeout-minutes'], STORE_SUBMIT_TIMEOUT_MINUTES);
  // No job waits on store-submit, so its failure skips nothing.
  for (const [name, job] of Object.entries(doc.jobs)) assert.ok(![job.needs ?? []].flat().includes('store-submit'), name);
  // GitHub's rule: a run concludes failure only when a job without continue-on-error failed.
  const conclusion = (failed) => (failed.some((name) => doc.jobs[name]['continue-on-error'] !== true) ? 'failure' : 'success');
  const releasesIf = yaml.load(readFileSync(join(REPO_ROOT, '.github/workflows/releases-feed.yml'), 'utf8')).jobs.sign.if;
  const rerunIf = yaml.load(readFileSync(join(REPO_ROOT, '.github/workflows/ci-rerun-starved.yml'), 'utf8')).jobs;
  const ctx = (failed) => ({ github: { event_name: 'workflow_run', ref: 'refs/heads/main', event: { workflow_run: { conclusion: conclusion(failed), run_attempt: '1' } } } });
  assert.equal(evalExpression(releasesIf, ctx(['store-submit'])), true, 'releases-feed signs after a run where only store-submit failed');
  assert.equal(evalExpression(releasesIf, ctx(['attach'])), false, 'and not after a failed attach');
  assert.equal(evalExpression(releasesIf, ctx(['publish'])), false, 'nor after a failed publish (a rejected hold among them)');
  // (The small evaluator reads no number literals: the attempt is compared as a string.)
  for (const job of Object.values(rerunIf)) {
    if (typeof job.if !== 'string') continue;
    const expr = job.if.replaceAll('run_attempt == 1', "run_attempt == '1'");
    assert.equal(evalExpression(expr, ctx(['store-submit'])), false, 'ci-rerun-starved ignores a Store failure');
    assert.equal(evalExpression(expr, ctx(['publish'])), true, 'and still reacts to a failed publish');
  }
  // Removing it, or putting it on any other job or step, is reported.
  assertReported(gpuiSignProblems(inJob('store-submit', '    continue-on-error: true\n', '')), 'job "store-submit" must carry continue-on-error: true');
  assertReported(gpuiSignProblems(inJob('attach', '    timeout-minutes: 30\n', '    timeout-minutes: 30\n    continue-on-error: true\n')), 'forbidden "continue-on-error"');
  assertReported(gpuiSignProblems(inJob('publish', '    timeout-minutes: 15\n', '    timeout-minutes: 15\n    continue-on-error: true\n')), 'forbidden "continue-on-error"');
  assertReported(gpuiSignProblems(inJob('store-submit', '      - name: Submit to the Microsoft Store\n', '      - name: Submit to the Microsoft Store\n        continue-on-error: true\n')), 'forbidden "continue-on-error"');
  // The timeout stays above the script's worst case (msstore-submit.test.mjs checks the margin).
  assertReported(gpuiSignProblems(inJob('store-submit', '    timeout-minutes: 100\n', '    timeout-minutes: 45\n')), 'job "store-submit" must have timeout-minutes: 100');
});

// honest-labels Task 11: a build GitHub never gave a runner ends the sign run at once.
test('starved_watchdog_is_pinned_whole_and_nothing_waits_for_it', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  const jobs = yaml.load(REAL_GPUI_SIGN).jobs;
  const job = jobs['starved-watchdog'];
  assert.equal(unpinned(JSON.stringify(job)), JSON.stringify(GPUI_SIGN_WATCHDOG));
  assert.deepEqual(job.permissions, { actions: 'write', contents: 'read' });
  assert.ok(!('environment' in job) && !/secrets/.test(JSON.stringify(job)));
  for (const [name, other] of Object.entries(jobs)) assert.ok(![other.needs ?? []].flat().includes('starved-watchdog'), name);
  // The marker is an own step, and the cancel is last: nothing after it is sure to run.
  assert.deepEqual(job.steps.slice(-3).map((step) => step.name), [SIGN_STARVED_MARKER, 'Ask for the answer', SIGN_CANCEL_STEP]);
  // Only a run the automation dispatched asks (the end of any other raises a workflow_run by itself), and a refused ask
  // never keeps the run from being cancelled.
  const ask = job.steps.at(-2);
  assert.equal(ask.if, "steps.watch.outputs.starved == 'true' && github.event_name == 'workflow_dispatch' && github.actor == 'github-actions[bot]'");
  const dir = mkdtempSync(join(tmpdir(), 'dilla-ask-'));
  try {
    writeFileSync(join(dir, 'gh'), '#!/bin/sh\nprintf \'%s\\n\' "$@" > "$ARGS_FILE"\nexit 1\n', { mode: 0o755 });
    const ran = spawnSync('bash', ['--noprofile', '--norc', '-e', '-c', ask.run], { encoding: 'utf8', env: { PATH: `${dir}:${process.env.PATH}`, ARGS_FILE: join(dir, 'args'), GITHUB_REPOSITORY: 'o/r', GITHUB_RUN_ID: '42' } });
    assert.equal(ran.status, 0, ran.stderr);
    assert.match(ran.stdout, /^::warning/);
    assert.deepEqual(readFileSync(join(dir, 'args'), 'utf8').trim().split('\n'), ['api', '--silent', '-X', 'POST', 'repos/o/r/actions/workflows/ci-rerun-starved.yml/dispatches', '-f', 'ref=main', '-f', 'inputs[run_id]=42']);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  // ci-rerun-starved.mjs reads the jobs by name: they run under their own keys, with no display name over them.
  assert.deepEqual([SIGN_WATCHDOG_JOB, SIGN_BUILD_JOBS], ['starved-watchdog', ['build-mac', 'build-win']]);
  for (const name of [SIGN_WATCHDOG_JOB, ...SIGN_BUILD_JOBS]) assert.ok(jobs[name] && !('name' in jobs[name]), name);
  // The watch ends by itself before the job's timeout, with time for the checkout.
  const seconds = /^SIGN_WATCH_SECONDS = (\d+) \* 60$/m.exec(readFileSync(join(REPO_ROOT, 'scripts', 'ci-watchdog.py'), 'utf8'))?.[1];
  assert.ok(Number(seconds) > 15 && Number(seconds) <= job['timeout-minutes'] - 2, seconds);

  const whole = 'job "starved-watchdog" must be exactly';
  const watch = (from, to) => gpuiSignProblems(inJob('starved-watchdog', from, to));
  assertReported(watch('      actions: write\n', '      actions: write\n      id-token: write\n'), 'job "starved-watchdog" permissions must be exactly {"actions":"write","contents":"read"}');
  assertReported(watch('      contents: read\n', '      contents: write\n'), 'job "starved-watchdog" permissions must be exactly');
  assertReported(watch('    timeout-minutes: 25\n', '    timeout-minutes: 25\n    environment: desktop-release\n'), 'job "starved-watchdog" must enter no environment');
  assertReported(watch('GH_TOKEN: ${{ github.token }}', 'GH_TOKEN: ${{ secrets.CSC_LINK }}'), 'job "starved-watchdog" step "Wait until both builds have a runner" names a secret it may not');
  assertReported(watch('    needs: [gate]\n', '    needs: [gate, build-win]\n'), 'job "starved-watchdog" must need exactly gate');
  assertReported(watch('    if: github.run_attempt == 1\n', ''), 'job "starved-watchdog" must carry exactly if:');
  assertReported(watch('    runs-on: ubuntu-24.04\n', '    runs-on: macos-15\n'), 'job "starved-watchdog" must run on exactly runs-on: ubuntu-24.04');
  for (const [from, to] of [
    ['    continue-on-error: true\n', ''],
    ['    timeout-minutes: 25\n', '    timeout-minutes: 15\n'],
    ['          sparse-checkout: scripts/ci-watchdog.py\n', ''],
    ['          sparse-checkout: scripts/ci-watchdog.py\n', '          sparse-checkout: scripts\n'],
    [`      - name: ${SIGN_STARVED_MARKER}\n`, '      - name: A build job got no runner\n'],
    [`      - name: ${SIGN_STARVED_MARKER}\n        if: steps.watch.outputs.starved == 'true'\n`, `      - name: ${SIGN_STARVED_MARKER}\n`],
    ["      - name: Cancel this run\n        if: steps.watch.outputs.starved == 'true'\n", '      - name: Cancel this run\n        if: always()\n'],
    ['sign-cancel\n', 'sign-cancel || true\n'],
    [" && github.event_name == 'workflow_dispatch' && github.actor == 'github-actions[bot]'", ''],
    ['ci-rerun-starved.yml/dispatches', 'desktop-sign.yml/dispatches'],
    ['-f ref=main', '-f ref=other'],
    ['inputs[run_id]=$GITHUB_RUN_ID', 'inputs[run_id]=1'],
  ]) assertReported(watch(from, to), whole);
  // No job may wait for it.
  assertReported(gpuiSignProblems(inJob('publish', '    needs: [gate, attach]\n', '    needs: [gate, attach, starved-watchdog]\n')), 'job "publish" must need exactly gate, attach');
});

test('sign_and_attach_need_both_builds_so_the_watchdogs_cancel_never_meets_a_touched_draft', () => {
  assert.deepEqual([GPUI_SIGN_NEEDS.sign, GPUI_SIGN_NEEDS.attach].map((needs) => ['build-mac', 'build-win'].every((build) => needs.includes(build))), [true, true]);
  for (const [name, needs, less] of [
    ['sign', '[gate, build-mac, build-win]', ['[gate, build-win]', '[gate, build-mac]']],
    ['attach', '[gate, build-mac, build-win, sign]', ['[gate, build-win, sign]', '[gate, build-mac, sign]']],
  ]) for (const fewer of less) assertReported(gpuiSignProblems(inJob(name, `    needs: ${needs}\n`, `    needs: ${fewer}\n`)), `job "${name}" must need both build-mac and build-win: starved-watchdog cancels`);
});

// No workflow_run was seen to follow a run that a workflow's own token dispatched (desktop-sign.yml): after 51766438221 (alpha.48, dispatched by
// ci-rerun-starved) no releases feed followed. So that run asks for it itself.
test('a_sign_run_the_automation_dispatched_asks_for_the_releases_feed_itself', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  const jobs = yaml.load(REAL_GPUI_SIGN).jobs;
  const job = jobs['ask-releases-feed'];
  assert.deepEqual(job, GPUI_SIGN_ASK_FEED);
  assert.deepEqual([job.needs, job.permissions], [['feed'], { actions: 'write' }]);
  // Only for the automation's own dispatch: every other run is followed by workflow_run, and would get two.
  const asks = (event_name, actor) => evalExpression(job.if, { github: { event_name, actor } });
  assert.equal(asks('workflow_dispatch', 'github-actions[bot]'), true);
  assert.equal(asks('workflow_dispatch', 'a-person'), false);
  assert.equal(asks('workflow_run', 'a-person'), false);
  assert.equal(asks('workflow_run', 'github-actions[bot]'), false);
  // What it starts: a workflow of that file name, on a plain dispatch, admitted on main by its own sign job.
  const step = job.steps[0];
  const releases = yaml.load(readFileSync(join(REPO_ROOT, '.github/workflows/releases-feed.yml'), 'utf8'));
  assert.ok(step.run.includes('/actions/workflows/releases-feed.yml/dispatches" -f ref=main') && 'workflow_dispatch' in releases.on);
  assert.equal(evalExpression(releases.jobs.sign.if, { github: { event_name: 'workflow_dispatch', ref: 'refs/heads/main' } }), true);

  // The step itself, with a fake gh: one POST, and a refusal fails it with what a person does.
  const dir = mkdtempSync(join(TEST_ROOT, 'ask-feed-'));
  const play = (exit) => {
    writeFileSync(join(dir, 'gh'), `#!/bin/sh\necho "$*" >> "${dir}/calls"\nexit ${exit}\n`, { mode: 0o755 });
    writeFileSync(join(dir, 'calls'), '');
    const r = spawnSync('bash', ['--noprofile', '--norc', '-e', '-c', step.run], { encoding: 'utf8', env: { PATH: `${dir}:${process.env.PATH}`, GITHUB_REPOSITORY: 'o/r' } });
    return { status: r.status, out: r.stdout, calls: readFileSync(join(dir, 'calls'), 'utf8') };
  };
  assert.deepEqual(play(0), { status: 0, out: '', calls: 'api --silent -X POST repos/o/r/actions/workflows/releases-feed.yml/dispatches -f ref=main\n' });
  const refused = play(1);
  assert.equal(refused.status, 1);
  assert.match(refused.out, /^::error title=Releases feed::The release is public.*by hand on main/);

  const whole = 'job "ask-releases-feed" must be exactly';
  const ask = (from, to) => gpuiSignProblems(inJob('ask-releases-feed', from, to));
  assertReported(ask('    needs: [feed]\n', '    needs: [publish]\n'), 'job "ask-releases-feed" must need exactly feed');
  assertReported(ask("github.actor == 'github-actions[bot]'", 'true'), 'job "ask-releases-feed" must carry exactly if:');
  assertReported(ask('    if: ', '    if: always() && '), 'job "ask-releases-feed" must carry exactly if:');
  assertReported(ask('      actions: write\n', '      actions: write\n      contents: write\n'), 'job "ask-releases-feed" permissions must be exactly {"actions":"write"}');
  assertReported(ask('    timeout-minutes: 5\n', '    timeout-minutes: 5\n    environment: desktop-release\n'), 'job "ask-releases-feed" must enter no environment');
  assertReported(ask('    timeout-minutes: 5\n', '    timeout-minutes: 5\n    continue-on-error: true\n'), 'forbidden "continue-on-error"');
  assertReported(ask('    runs-on: ubuntu-24.04\n', '    runs-on: macos-15\n'), whole);
  assertReported(ask('releases-feed.yml/dispatches', 'desktop-sign.yml/dispatches'), whole);
  assertReported(ask('-f ref=main', '-f ref=other'), whole);
  assertReported(ask('exit 1;', 'exit 0;'), whole);
  // No other job of the workflow starts one.
  assertReported(gpuiSignProblems(inJob('store-submit', '      - name: Fetch the MSIX\n', '      - run: gh workflow run releases-feed.yml\n      - name: Fetch the MSIX\n')), 'job "store-submit" starts a workflow');
});

test('the re-run-starved workflow lets a cancelled desktop sign run through, and no other cancelled run', () => {
  const rule = yaml.load(readFileSync(join(REPO_ROOT, RERUN), 'utf8')).jobs.rerun.if.replaceAll('run_attempt == 1', "run_attempt == '1'");
  const passes = (conclusion, path, attempt = '1') => evalExpression(rule, { github: { event: { workflow: { path }, workflow_run: { conclusion, run_attempt: attempt } } } });
  const [sign, server, gpui] = ['desktop-sign', 'server', 'desktop-gpui'].map((name) => `.github/workflows/${name}.yml`);
  for (const path of [sign, server, gpui]) {
    assert.equal(passes('failure', path), true, path);
    assert.equal(passes('success', path), false, path);
  }
  // A CI run that starves again is answered again (the script holds the limits); a sign run on its first attempt only.
  for (const attempt of ['2', '11']) assert.deepEqual([sign, server, gpui].map((path) => passes('failure', path, attempt)), [false, true, true], attempt);
  assert.deepEqual([sign, server, gpui].map((path) => passes('cancelled', path)), [true, false, false]);
  assert.deepEqual([sign, server, gpui].map((path) => passes('cancelled', path, '2')), [false, false, false]);
});

test('the re-run-starved workflow is started by hand only by the automation, on main', () => {
  const rule = yaml.load(readFileSync(join(REPO_ROOT, RERUN), 'utf8')).jobs.rerun.if.replaceAll('run_attempt == 1', "run_attempt == '1'");
  const passes = (github) => evalExpression(rule, { github: { event_name: 'workflow_dispatch', ref: 'refs/heads/main', actor: 'github-actions[bot]', event: {}, ...github } });
  assert.equal(passes({}), true);
  assert.equal(passes({ actor: 'someone' }), false);
  assert.equal(passes({ ref: 'refs/heads/feature' }), false);
  assert.equal(passes({ event_name: 'workflow_run' }), false);
});

test('the MSIX is never a release asset, in SHA256SUMS or in the feed', () => {
  const only = 'the MSIX (.msix, desktop-gpui-win-msix) appears only in build-win and store-submit';
  assertReported(gpuiSignProblems(inJob('attach', 'gh release upload "$TAG" "$mac.dmg" "$mac.zip" "$win"', 'gh release upload "$TAG" "$mac.dmg" "$mac.zip" "$win" "dilla-$VERSION-win-x64.msix"')), only);
  assertReported(gpuiSignProblems(inJob('attach', '{ cat SHA256SUMS; sha256sum "$mac.dmg" "$mac.zip" "$win"; }', '{ cat SHA256SUMS; sha256sum "$mac.dmg" "$mac.zip" "$win" ../msix/*.msix; }')), only);
  assertReported(gpuiSignProblems(inJob('sign', '          name: desktop-gpui-win-x64\n', '          name: desktop-gpui-win-msix\n')), only);
  // SHA256SUMS keeps its 8 lines, one of them the Windows setup.
  assertReported(gpuiSignProblems(inJob('attach', 'test "$(wc -l < "$RUNNER_TEMP/sums/SHA256SUMS")" -eq 8', 'test "$(wc -l < "$RUNNER_TEMP/sums/SHA256SUMS")" -eq 9')), 'job "attach"');
});

test('sign adds the Store page to the feed only when the gated commit is listed', () => {
  const env = "          WINDOWS_STORE: ${{ needs.build-win.outputs.listed == 'true' && needs.build-win.outputs.web_page || '' }}\n";
  assert.ok(REAL_GPUI_SIGN.includes(env));
  assertReported(gpuiSignProblems(inJob('sign', env, '          WINDOWS_STORE: ${{ needs.build-win.outputs.web_page }}\n')), 'must have exactly env');
  assertReported(gpuiSignProblems(inJob('sign', ' ${WINDOWS_STORE:+--windows-store "$WINDOWS_STORE"}', '')), 'job "sign"');
  assertReported(gpuiSignProblems(inJob('sign', ' ${WINDOWS_STORE:+--windows-store "$WINDOWS_STORE"}', ' --windows-store "$WINDOWS_STORE"')), 'job "sign"');
});

test('store-submit runs after publish in desktop-release, needs id-token, and alone holds the Store names', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  const job = yaml.load(REAL_GPUI_SIGN).jobs['store-submit'];
  assert.deepEqual(job.needs, ['gate', 'build-win', 'publish']);
  assert.equal(job.environment, 'desktop-release');
  assert.deepEqual(job.permissions, { contents: 'read', actions: 'read', 'id-token': 'write' });
  assert.equal(job.if, GPUI_SIGN_STORE_SUBMIT_IF);
  assert.ok(DESKTOP_RELEASE_JOBS.includes('desktop-sign.yml:store-submit'));
  // needs, the desktop-v-only if (never the dry-run tag), the environment, the permissions.
  assertReported(gpuiSignProblems(inJob('store-submit', '    needs: [gate, build-win, publish]\n', '    needs: [gate, build-win]\n')), 'job "store-submit" must need exactly');
  assertReported(gpuiSignProblems(inJob('store-submit', "    if: startsWith(needs.gate.outputs.tag, 'desktop-v') && needs.gate.outputs.dry_run == 'false'\n", "    if: needs.gate.outputs.dry_run == 'false'\n")), 'job "store-submit" must carry exactly if:');
  assertReported(gpuiSignProblems(inJob('store-submit', "    if: startsWith(needs.gate.outputs.tag, 'desktop-v') && needs.gate.outputs.dry_run == 'false'\n", '')), 'job "store-submit" must carry exactly if:');
  assertReported(gpuiSignProblems(inJob('store-submit', '    environment: desktop-release\n', '')), 'job "store-submit" must run in environment: desktop-release');
  assertReported(gpuiSignProblems(inJob('store-submit', '      id-token: write\n', '')), 'job "store-submit" permissions must be exactly');
  assertReported(gpuiSignProblems(inJob('store-submit', '      actions: read\n', '')), 'job "store-submit" permissions must be exactly');
  // feed never waits for the submission.
  assertReported(gpuiSignProblems(inJob('feed', '    needs: [gate, publish]\n', '    needs: [gate, publish, store-submit]\n')), 'job "feed" must need exactly');
  // The Store names only in "Submit to the Microsoft Store": a var or the secret anywhere else, or the step renamed.
  const onlyNames = 'MS_STORE_* appears only in store-submit\'s step "Submit to the Microsoft Store"';
  assertReported(gpuiSignProblems(inJob('store-submit', '      - name: Fetch the MSIX\n', '      - name: Fetch the MSIX\n        env:\n          MS_STORE_TENANT_ID: ${{ vars.MS_STORE_TENANT_ID }}\n')), onlyNames);
  assertReported(gpuiSignProblems(inJob('build-win', '          GH_TOKEN: ${{ github.token }}\n', '          GH_TOKEN: ${{ github.token }}\n          MS_STORE_PRODUCT_ID: ${{ vars.MS_STORE_PRODUCT_ID }}\n')), onlyNames);
  assertReported(gpuiSignProblems(inJob('store-submit', '      - name: Fetch the MSIX\n', '      - name: Fetch the MSIX\n        env:\n          MS_STORE_CLIENT_SECRET: ${{ secrets.MS_STORE_CLIENT_SECRET }}\n')), 'names a secret it may not');
  assertReported(gpuiSignProblems(inJob('store-submit', '      - name: Submit to the Microsoft Store\n', '      - name: Submit to the Store\n')), 'job "store-submit" lost its signing step "Submit to the Microsoft Store"');
  assertReported(gpuiSignProblems(inJob('store-submit', '          MS_STORE_SELLER_ID: ${{ vars.MS_STORE_SELLER_ID }}\n', '')), 'job "store-submit" step `node scripts/msstore-submit.mjs');
  // "Store listed?" skips the rest with a notice when listed is false; every later step carries its if.
  assertReported(gpuiSignProblems(inJob('store-submit', 'echo "::notice title=Microsoft Store::Store submission skipped: not listed yet"', 'true')), 'job "store-submit"');
  assertReported(gpuiSignProblems(inJob('store-submit', "      - name: Submit to the Microsoft Store\n        if: steps.listed.outputs.submit == 'true'\n", '      - name: Submit to the Microsoft Store\n')), 'job "store-submit": every step after "Store listed?" must carry exactly if: steps.listed.outputs.submit');
  // main's code only, a credential-free sparse checkout; the downloaded MSIX checked against build-win's digest.
  assertReported(gpuiSignProblems(inJob('store-submit', '          persist-credentials: false\n          sparse-checkout: |\n', '          ref: ${{ needs.gate.outputs.sha }}\n          persist-credentials: false\n          sparse-checkout: |\n')), 'job "store-submit" checks out ref');
  assertReported(gpuiSignProblems(inJob('store-submit', '            scripts/msstore-submit.mjs\n', '            scripts/\n')), 'job "store-submit" must check out exactly');
  assertReported(gpuiSignProblems(inJob('store-submit', '| sha256sum --check --strict', '| cat')), 'job "store-submit"');
  assertReported(gpuiSignProblems(inJob('store-submit', '          name: desktop-gpui-win-msix\n          path: ${{ runner.temp }}/msix\n          digest-mismatch: error\n', '          name: desktop-gpui-win-msix\n          path: ${{ runner.temp }}/msix\n')), 'without digest-mismatch: error');
  // It may run on a later attempt (the_jobs_after_attach_may_run_on_a_later_attempt), so "Store listed?" comes first.
  assert.equal(job.steps[0].name, 'Store listed?');
  assertReported(gpuiSignProblems(inJob('store-submit', '      - name: Store listed?\n        id: listed\n', '      - name: Store listed?\n        id: listed\n        if: needs.build-win.outputs.listed != \'\'\n')), 'job "store-submit": its first step is "Store listed?" (id: listed), which always runs');
});

test('the GPUI sign workflow publishes last, never on the dry-run tag, and deploys the feed after it', () => {
  const PUBLISH_IF = "        if: needs.gate.outputs.dry_run == 'false' && steps.release.outputs.state == 'draft'\n        env:\n          GH_TOKEN: ${{ github.token }}\n        run: gh release edit";
  assertReported(gpuiSignProblems((t) => t.replace(PUBLISH_IF, PUBLISH_IF.replace(/^ {8}if: [^\n]*\n/, ''))), 'the D9 dry-run tag is never published');
  assertReported(gpuiSignProblems(inJob('feed', FEED_IF, '')), 'job "feed" must carry exactly if:');
  assertReported(gpuiSignProblems(inJob('feed', FEED_IF, "    if: ${{ !cancelled() && needs.gate.outputs.dry_run == 'false' }}\n")), 'job "feed" must carry exactly if:');
  assertReported(gpuiSignProblems(inJob('feed', '    needs: [gate, publish]\n', '    needs: [gate]\n')), 'job "feed" must need exactly');
  assertReported(gpuiSignProblems((t) => t.replace('    needs: [gate, build-mac, build-win, sign]\n', '    needs: [gate, build-mac, build-win]\n')), 'job "attach" must need exactly');
  assertReported(gpuiSignProblems(inJob('sign', '    runs-on: ubuntu-24.04\n', '    if: always()\n    runs-on: ubuntu-24.04\n')), 'forbidden "if: always()"');
  assertReported(gpuiSignProblems(inJob('feed', '      group: pages\n', '      group: feed\n')), 'concurrency group pages');
  // A second un-draft, in the job that attaches (before its re-download check), is refused.
  assertReported(gpuiSignProblems(inJob('attach', '          gh release upload "$TAG" "$RUNNER_TEMP/sums/SHA256SUMS" --clobber\n', '          gh release upload "$TAG" "$RUNNER_TEMP/sums/SHA256SUMS" --clobber\n          gh release edit "$TAG" --draft=false\n')), 'exactly one step');
  assertReported(gpuiSignProblems((t) => t.replace('  feed:\n', '  aur:\n    needs: [gate]\n    runs-on: ubuntu-24.04\n    steps:\n      - run: git push ssh://aur@aur.archlinux.org/dilla-bin.git\n  feed:\n')), 'release asset only (D4)');
});

// The release hold (backlog R4; docs/superpowers/specs/2026-12-24-release-hold-design.md). The old publish job is split
// at its last step. attach completes the draft and checks it. publish checks it again and takes it out of draft, in
// the environment desktop-publish, which holds no secret: with a required reviewer there, the job waits for the go.
const signJobs = () => yaml.load(REAL_GPUI_SIGN).jobs;
/** One named step of a job of the real sign workflow, as text: its `- name:` line and every deeper line under it. */
function signStepText(job, name) {
  const start = REAL_GPUI_SIGN.indexOf(`\n  ${job}:\n`);
  const next = REAL_GPUI_SIGN.slice(start + 1).search(/\n {2}[a-z-]+:\n/);
  const lines = REAL_GPUI_SIGN.slice(start, next < 0 ? undefined : start + 1 + next).split('\n');
  const from = lines.indexOf(`      - name: ${name}`);
  assert.ok(start >= 0 && from >= 0, `${job}: ${name}`);
  let to = from + 1;
  while (to < lines.length && /^ {8,}\S/.test(lines[to])) to++;
  return `${lines.slice(from, to).join('\n')}\n`;
}
const UNDRAFT_STEP = "      - name: Publish the release\n        if: needs.gate.outputs.dry_run == 'false' && steps.release.outputs.state == 'draft'\n        env:\n          GH_TOKEN: ${{ github.token }}\n        run: gh release edit \"$TAG\" --draft=false\n";
const RECHECK_STEP = 'The release is still the complete, signed one';
/** publish's re-check of a draft, after every file is checked and right before the state output (fix round 2, A). */
const NOT_OVERTAKEN_LINE = 'if [ "$state" = draft ]; then node "$GITHUB_WORKSPACE/scripts/desktop-gpui-gate.mjs" not-overtaken "$TAG"; fi';
/** And the next line: unless the gate said `hold=false`, the environment still has its reviewer (fix round 2, B). */
const HOLD_LINE = 'if [ "$state" = draft ] && [ "$HOLD" != false ]; then node "$GITHUB_WORKSPACE/scripts/desktop-gpui-gate.mjs" hold-is-on; fi';
const UNDRAFT_IF = "        if: needs.gate.outputs.dry_run == 'false' && steps.release.outputs.state == 'draft'\n";
const ATTACH_STEP = 'Attach the macOS and Windows assets and the full SHA256SUMS';
const REDOWNLOAD_STEP = "The draft's files are the signed ones";
const signReach = (edit) => checkSecretsReach(workflowsRoot({ 'desktop-sign.yml': edit }));

test('attach_completes_the_draft_and_publish_alone_takes_it_out_of_draft', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  assert.deepEqual(GPUI_SIGN_JOBS, ['gate', 'build-mac', 'build-win', 'starved-watchdog', 'sign', 'attach', 'publish', 'store-submit', 'feed', 'ask-releases-feed']);
  const { attach, publish } = signJobs();
  assert.deepEqual(attach.needs, ['gate', 'build-mac', 'build-win', 'sign']);
  assert.deepEqual(publish.needs, ['gate', 'attach']);
  assert.deepEqual([attach.environment, attach.permissions], [undefined, { contents: 'write' }]);
  const undrafts = (job) => job.steps.filter((s) => /draft[= ]+false|gh release edit/.test(String(s.run ?? ''))).map((s) => s.name);
  assert.deepEqual([undrafts(attach), undrafts(publish)], [[], ['Publish the release']]);
  assert.ok(REAL_GPUI_SIGN.includes(UNDRAFT_STEP), "the un-draft step, with the old publish job's command");
  // The un-draft sits in attach: moved there whole, added as a second one, or done through the API.
  const redownload = signStepText('attach', REDOWNLOAD_STEP);
  assertReported(gpuiSignProblems((t) => t.replace(UNDRAFT_STEP, '').replace(redownload, redownload + UNDRAFT_STEP)), 'job "attach" never takes the release out of draft');
  assertReported(gpuiSignProblems((t) => t.replace(redownload, redownload + UNDRAFT_STEP)), 'exactly one step');
  assertReported(gpuiSignProblems(inJob('attach', '          cmp SHA256SUMS "$RUNNER_TEMP/sums/SHA256SUMS"\n', '          cmp SHA256SUMS "$RUNNER_TEMP/sums/SHA256SUMS"\n          gh api -X PATCH "repos/$GITHUB_REPOSITORY/releases/1" -F draft=false\n')), 'job "attach" never takes the release out of draft');
  // attach loses its upload, or its re-download check, or checks before it uploads.
  const upload = signStepText('attach', ATTACH_STEP);
  assertReported(gpuiSignProblems(inJob('attach', '          gh release upload "$TAG" "$mac.dmg" "$mac.zip" "$win"\n', '')), 'job "attach" lost its pinned step');
  assertReported(gpuiSignProblems((t) => t.replace(upload, '')), 'job "attach" attaches the files, then re-downloads and checks them');
  assertReported(gpuiSignProblems((t) => t.replace(redownload, '')), 'job "attach" attaches the files, then re-downloads and checks them');
  assertReported(gpuiSignProblems((t) => t.replace(upload + redownload, redownload + upload)), 'job "attach" attaches the files, then re-downloads and checks them');
  // Its one output is the SHA-256 of the SHA256SUMS it uploaded, written by the step that uploaded it.
  assert.deepEqual(attach.outputs, { sums_sha256: '${{ steps.attach.outputs.sums_sha256 }}' });
  const attachStep = attach.steps.find((s) => s.id === 'attach');
  assert.equal(attachStep.name, ATTACH_STEP);
  assert.ok(attachStep.run.endsWith('gh release upload "$TAG" "$RUNNER_TEMP/sums/SHA256SUMS" --clobber\necho "sums_sha256=$(sha256sum "$RUNNER_TEMP/sums/SHA256SUMS" | cut -d\' \' -f1)" >> "$GITHUB_OUTPUT"\n'), attachStep.run);
  assertReported(gpuiSignProblems(inJob('attach', '      sums_sha256: ${{ steps.attach.outputs.sums_sha256 }}\n', '      sums_sha256: ${{ needs.gate.outputs.sums_sha256 }}\n')), 'job "attach" outputs must be exactly');
  assertReported(gpuiSignProblems(inJob('attach', '        id: attach\n', '')), 'job "attach": the step that uploads SHA256SUMS has id: attach');
  assertReported(gpuiSignProblems(inJob('attach', '          echo "sums_sha256=$(sha256sum "$RUNNER_TEMP/sums/SHA256SUMS" | cut -d\' \' -f1)" >> "$GITHUB_OUTPUT"\n', '')), 'job "attach" lost its pinned step');
  assertReported(gpuiSignProblems(inJob('attach', 'echo "sums_sha256=$(sha256sum "$RUNNER_TEMP/sums/SHA256SUMS"', 'echo "sums_sha256=$(sha256sum SHA256SUMS')), 'job "attach" lost its pinned step');
  // publish needs exactly gate and attach.
  for (const needs of ['[gate]', '[gate, sign]', '[gate, attach, sign]', '[attach]']) {
    assertReported(gpuiSignProblems(inJob('publish', '    needs: [gate, attach]\n', `    needs: ${needs}\n`)), 'job "publish" must need exactly gate, attach');
  }
});

test('publish_enters_desktop_publish_and_no_other_job_does', () => {
  assert.deepEqual(checkSecretsReach(REPO_ROOT), []);
  assert.equal(signJobs().publish.environment, 'desktop-publish');
  assert.equal(GPUI_SIGN_ENVIRONMENTS.publish, 'desktop-publish');
  assert.deepEqual(DESKTOP_PUBLISH_JOBS, ['desktop-sign.yml:publish']);
  // No release key reaches it: it is not one of the jobs that may enter desktop-release.
  assert.ok(!DESKTOP_RELEASE_JOBS.includes('desktop-sign.yml:publish'));
  // No environment, the keys' environment, another form or case of the name, or an expression.
  const environment = '    environment: desktop-publish\n';
  for (const other of ['', '    environment: desktop-release\n', '    environment:\n      name: desktop-publish\n', '    environment: Desktop-Publish\n', "    environment: ${{ needs.gate.outputs.dry_run == 'true' && 'dry-run' || 'desktop-publish' }}\n"]) {
    assertReported(gpuiSignProblems(inJob('publish', environment, other)), 'job "publish" must run in environment: desktop-publish');
  }
  assertReported(signReach(inJob('publish', environment, '    environment: desktop-release\n')), 'desktop-sign.yml: job "publish" enters environment: desktop-release');
  assertReported(signReach(inJob('publish', environment, '    environment: ${{ vars.PUBLISH_ENVIRONMENT }}\n')), 'desktop-sign.yml: job "publish" names its environment through an expression');
  // Any other job, in any workflow: as a string, as { name }, in another case.
  const reach = (edits) => checkSecretsReach(workflowsRoot(edits));
  const addJob = (job) => (t) => t.replace('\njobs:\n', `\njobs:\n${job}`);
  for (const env of [environment, '    environment:\n      name: desktop-publish\n', '    environment: Desktop-Publish\n']) {
    assertReported(reach({ 'server.yml': addJob(`  early:\n    runs-on: ubuntu-24.04\n${env}    steps:\n      - run: echo hi\n`) }), 'server.yml: job "early" enters environment: desktop-publish');
  }
  assertReported(reach({ 'releases-feed.yml': inFeedJob('pages', '    environment: desktop-release\n', environment) }), 'releases-feed.yml: job "pages" enters environment: desktop-publish');
  for (const [job, from] of [['attach', '    timeout-minutes: 30\n'], ['gate', '    timeout-minutes: 75\n']]) {
    assertReported(signReach(inJob(job, from, `${from}${environment}`)), `desktop-sign.yml: job "${job}" enters environment: desktop-publish`);
  }
  for (const job of ['feed', 'store-submit', 'sign', 'build-mac']) {
    assertReported(signReach(inJob(job, '    environment: desktop-release\n', environment)), `desktop-sign.yml: job "${job}" enters environment: desktop-publish`);
  }
  // The environment holds no secret, and its job names none: not in a step, not at job level.
  assertReported(signReach(inJob('publish', '          GH_TOKEN: ${{ github.token }}\n          RELEASE_ID', '          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}\n          RELEASE_ID')), 'desktop-sign.yml: job "publish" enters environment: desktop-publish and names a secret');
  assertReported(signReach(inJob('publish', '      VERSION: ${{ needs.gate.outputs.version }}\n', '      VERSION: ${{ needs.gate.outputs.version }}\n      KEY: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n')), 'desktop-sign.yml: job "publish" enters environment: desktop-publish and names a secret');
  assertReported(gpuiSignProblems(inJob('publish', '      VERSION: ${{ needs.gate.outputs.version }}\n', '      VERSION: ${{ needs.gate.outputs.version }}\n      KEY: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n')), 'job "publish" names a secret at job level');
});

test('publish_rechecks_the_draft_after_the_wait_and_publishes_last', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  const { publish } = signJobs();
  assert.deepEqual(publish.steps.map((s) => s.name ?? s.uses.split('@')[0]), ['actions/checkout', 'actions/setup-node', 'Fetch the signed feed', RECHECK_STEP, 'Publish the release']);
  assert.deepEqual(publish.permissions, { contents: 'write' });
  assert.deepEqual(publish.env, { TAG: '${{ needs.gate.outputs.tag }}', VERSION: '${{ needs.gate.outputs.version }}' });
  assertReported(gpuiSignProblems(inJob('publish', '      VERSION: ${{ needs.gate.outputs.version }}\n', "      VERSION: '0.0.0-alpha.0'\n")), 'job "publish" env must be exactly');
  assertReported(gpuiSignProblems(inJob('publish', '      VERSION: ${{ needs.gate.outputs.version }}\n', '      VERSION: ${{ needs.gate.outputs.version }}\n      GH_REPO: other/repo\n')), 'job "publish" env must be exactly');
  const [checkout, , fetch, recheck] = publish.steps;
  // main's code, as the rest of the run: no ref, no credentials kept. The signed feed is this run's own artifact.
  assert.deepEqual(checkout.with, { 'persist-credentials': false });
  assert.deepEqual(fetch.with, { name: 'desktop-gpui-signed-feed', path: 'signed', 'digest-mismatch': 'error' });
  // The re-check: the gated release id, nine files, still a draft or already public (it says which); SHA256SUMS is the
  // one attach uploaded; every file matches it and the signed feed. It runs on the dry-run tag too, so it carries no if.
  assert.deepEqual(recheck.env, { GH_TOKEN: '${{ github.token }}', RELEASE_ID: '${{ needs.gate.outputs.release_id }}', SUMS_SHA256: '${{ needs.attach.outputs.sums_sha256 }}', HOLD: '${{ needs.gate.outputs.hold }}' });
  assert.deepEqual([recheck.if, recheck.id], [undefined, 'release']);
  const lines = [
    `found="$(gh api "repos/$GITHUB_REPOSITORY/releases/$RELEASE_ID" --jq '[.tag_name, .draft, (.assets | length)] | @tsv')"`,
    'case "$found" in',
    `  "$(printf '%s\\ttrue\\t9' "$TAG")") state=draft ;;`,
    `  "$(printf '%s\\tfalse\\t9' "$TAG")") state=public; echo "already public: nothing to publish" ;;`,
    '  *) echo "the release is not $TAG with nine files"; exit 1 ;;',
    'esac',
    'gh release download "$TAG" --dir "$RUNNER_TEMP/check"',
    'cd "$RUNNER_TEMP/check"',
    'test "$(ls | wc -l)" -eq 9',
    `printf '%s  SHA256SUMS\\n' "$SUMS_SHA256" | sha256sum --check --strict`,
    'sha256sum --check --strict SHA256SUMS',
    'node "$GITHUB_WORKSPACE/scripts/desktop-gpui-gate.mjs" check-feed "$GITHUB_WORKSPACE/signed/desktop-alpha.json" "$GITHUB_WORKSPACE/signed/desktop-alpha.json.sig" "$VERSION" . --tag "$TAG"',
    // Fix round 2 (A): a draft is published only while no newer desktop release is public.
    NOT_OVERTAKEN_LINE,
    // Fix round 2 (B): and, unless the gate said there is no hold, only while the environment has its reviewer.
    HOLD_LINE,
    // The output comes last: it exists only when every check passed.
    'echo "state=$state" >> "$GITHUB_OUTPUT"',
  ];
  assert.equal(recheck.run, `${lines.join('\n')}\n`);
  for (const line of lines) assertReported(gpuiSignProblems(inJob('publish', `          ${line}\n`, '')), 'job "publish" step `found="$(gh api');
  assertReported(gpuiSignProblems(inJob('publish', "ttrue\\t9' \"$TAG\")", "ttrue\\t6' \"$TAG\")")), 'job "publish"');
  assertReported(gpuiSignProblems(inJob('publish', '*) echo "the release is not $TAG with nine files"; exit 1 ;;', '*) state=draft ;;')), 'job "publish"');
  assertReported(gpuiSignProblems(inJob('publish', `      - name: ${RECHECK_STEP}\n        id: release\n`, `      - name: ${RECHECK_STEP}\n`)), 'job "publish": the re-check has id: release');
  assertReported(gpuiSignProblems(inJob('publish', `      - name: ${RECHECK_STEP}\n        id: release\n`, `      - name: ${RECHECK_STEP}\n        id: draft\n`)), 'job "publish": the re-check has id: release');
  assertReported(gpuiSignProblems(inJob('publish', '          sha256sum --check --strict SHA256SUMS\n', '          sha256sum --check --strict SHA256SUMS || true\n')), '|| true');
  // The digest is attach's (the eight-line SHA256SUMS), never the gate's (the Linux-only one of the six-file draft).
  assertReported(gpuiSignProblems(inJob('publish', '          SUMS_SHA256: ${{ needs.attach.outputs.sums_sha256 }}\n', '          SUMS_SHA256: ${{ needs.gate.outputs.sums_sha256 }}\n')), 'must have exactly env');
  assertReported(gpuiSignProblems(inJob('publish', '          RELEASE_ID: ${{ needs.gate.outputs.release_id }}\n', "          RELEASE_ID: '1'\n")), 'must have exactly env');
  assertReported(gpuiSignProblems(inJob('publish', `      - name: ${RECHECK_STEP}\n`, `      - name: ${RECHECK_STEP}\n        if: needs.gate.outputs.dry_run == 'false'\n`)), 'job "publish": only its last step carries an if:');
  // The un-draft is the last step, after the re-check, with the dry-run if.
  const recheckText = signStepText('publish', RECHECK_STEP);
  assertReported(gpuiSignProblems((t) => t.replace(UNDRAFT_STEP, '').replace(recheckText, UNDRAFT_STEP + recheckText)), 'publish checks the draft again and only then, as its last step, publishes');
  assertReported(gpuiSignProblems((t) => t.replace(recheckText, '')), 'publish checks the draft again and only then, as its last step, publishes');
  assertReported(gpuiSignProblems((t) => t.replace(UNDRAFT_STEP, `${UNDRAFT_STEP}      - run: gh release upload "$TAG" late.bin\n`)), 'publish checks the draft again and only then, as its last step, publishes');
  assertReported(gpuiSignProblems((t) => t.replace(UNDRAFT_STEP, UNDRAFT_STEP.replace(UNDRAFT_IF, ''))), 'the D9 dry-run tag is never published');
  assertReported(gpuiSignProblems((t) => t.replace(UNDRAFT_STEP, UNDRAFT_STEP.replace("needs.gate.outputs.dry_run == 'false'", "needs.gate.outputs.dry_run != 'true'"))), 'the D9 dry-run tag is never published');
  assertReported(gpuiSignProblems((t) => t.replace(UNDRAFT_STEP, UNDRAFT_STEP.replace('--draft=false', '--draft=false --latest'))), 'job "publish"');
  // Nothing else runs after the go: a step slipped in before the re-check is refused.
  assertReported(gpuiSignProblems((t) => t.replace(recheckText, `      - run: gh release upload "$TAG" late.bin --clobber\n${recheckText}`)), 'job "publish" runs exactly');
  assertReported(gpuiSignProblems(inJob('publish', '          name: desktop-gpui-signed-feed\n          path: signed\n', '          name: desktop-gpui-linux-verified\n          path: signed\n')), 'job "publish" runs exactly');
  const checkoutText = '      - uses: ' + use('actions/checkout') + '\n        with:\n          persist-credentials: false\n';
  // The tag's own files never run after the go.
  assertReported(gpuiSignProblems(inJob('publish', checkoutText, checkoutText.replace('        with:\n', '        with:\n          ref: ${{ needs.gate.outputs.sha }}\n'))), "it runs main's code only");
});

// The security review of the rewrite: an expression, a secret or the triggering run that the readers above did not see.
test('the triggering run is refused outside an expression too, and so is the whole event', () => {
  const RERUN_IF = "    if: (github.event.workflow_run.conclusion == 'failure'";
  for (const member of ['head_sha', 'head_branch', 'head_repository', 'head_commit', 'pull_requests']) {
    for (const spelled of [`github.event.workflow_run.${member}`, `GITHUB.EVENT.WORKFLOW_RUN.${member.toUpperCase()}`, `github.event.workflow_run['${member}']`, `github['event']['workflow_run']['${member}']`]) {
      // A bare `if:` needs no ${{ }}, and a script line is not an expression at all.
      assertReported(rerunProblems((t) => mustChange(t, RERUN_IF, `${RERUN_IF} && ${spelled} != ''`)), "the triggering run's head is never used", spelled);
      assertReported(rerunProblems((t) => mustChange(t, '    steps:\n', `    steps:\n      - run: |\n          echo "${spelled}"\n`)), "the triggering run's head is never used", spelled);
      if (member !== 'head_branch') assertReported(gpuiSignProblems(inJob('gate', '    steps:\n', `    steps:\n      - name: Extra\n        if: ${spelled} != ''\n        run: 'true'\n`)), "trusts the triggering run's", spelled);
      assertReported(releasesFeedProblems((t) => mustChange(t, '    steps:\n', `    steps:\n      - name: Extra\n        if: ${spelled} != ''\n        run: 'true'\n`)), "trusts the triggering run's", spelled);
    }
  }
  // `event.*` is every value of the event, the triggering run among them.
  for (const whole of ['toJSON(github.event)', 'TOJSON( GitHub.Event )', "toJSON(github['event'])", 'toJSON(github)', 'toJSON(github.event.workflow_run)', 'join(github.event.*.head_sha)', "join(github['event'] [ * ].head_sha)", 'join(GITHUB.*.*.head_sha)']) {
    const step = `    steps:\n      - name: Extra\n        run: 'true'\n        env:\n          X: \${{ ${whole} }}\n`;
    assertReported(rerunProblems((t) => mustChange(t, '    steps:\n', step)), "the triggering run's head is never used", whole);
    assertReported(gpuiSignProblems(inJob('gate', '    steps:\n', step)), "trusts the triggering run's", whole);
    assertReported(releasesFeedProblems((t) => mustChange(t, '    steps:\n', step)), "trusts the triggering run's", whole);
  }
  // A comment may name it: the workflows say in words what they do not read.
  assert.deepEqual(rerunProblems((t) => `# never github.event.workflow_run.head_sha\n${t}`), []);
});

test('a dispatch input is refused in an expression that runs over a line break, and inside any script', () => {
  const release = (edit) => checkReleaseWorkflow(releaseRoot({ '.github/workflows/server-release.yml': edit }));
  const step = (body) => (t) => mustChange(t, '    steps:\n', `    steps:\n${body}`);
  const outside = 'a workflow_dispatch input is expanded outside an env: key', inside = 'expands a workflow_dispatch input inside a run: script';
  for (const [what, body, needle] of [
    ['a literal block', '      - run: |\n          echo "${{\n            inputs.tag }}"\n', outside],
    ['a folded block', '      - run: >-\n          echo "${{ github.event\n          .inputs.tag }}"\n', outside],
    ['an env value over two lines', "      - run: 'true'\n        env:\n          TAG: >-\n            ${{\n            inputs.tag }}\n", outside],
    ['a script line that looks like an env key', '      - run: |\n          cat <<END\n          TAG: ${{ inputs.tag }}\n          END\n', inside],
    ['a script line that starts with #', '      - run: |\n          # ${{ inputs.tag }}\n          true\n', inside],
    ['an escape in a quoted scalar', '      - run: "echo ${{ in\\u0070uts.tag }}"\n', inside],
  ]) {
    assertReported(gpuiReleaseProblems(step(body)), needle, what);
    assertReported(release(step(body)), needle, what);
  }
  // The line number is the expression's own.
  const text = step('      - run: |\n          echo "${{\n            inputs.tag }}"\n')(REAL_GPUI_RELEASE);
  const at = text.slice(0, text.indexOf('${{\n            inputs.tag')).split('\n').length;
  assertReported(gpuiReleaseProblems(() => text), `desktop-release.yml:${at}: ${outside}`);
});

test('a secret right after a line break of a block scalar is refused, and so is one written with an escape', () => {
  // As JSON the line break before `secrets` is the two characters \n, and `nsecrets` was no word that starts there.
  for (const [what, value] of [
    ['a literal block', '|\n            ${{\n            secrets.CSC_LINK }}\n'],
    ['a literal block, in capitals', "|\n            ${{ format('{0}',\n            SECRETS.CSC_LINK) }}\n"],
    ['a tab', '"${{\\tsecrets.CSC_LINK }}"\n'],
    ['an escape', '"${{ secret\\u0073.CSC_LINK }}"\n'],
  ]) {
    const FETCH = '      - name: Fetch the signed feed\n';
    const env = inJob('publish', FETCH, `${FETCH}        env:\n          CSC_LINK: ${value}`);
    assertReported(gpuiSignProblems(env), 'job "publish" step "Fetch the signed feed" names a secret it may not', what);
    assertReported(signReach(env), 'job "publish" enters environment: desktop-publish and names a secret', what);
    assertReported(gpuiSignProblems(inJob('publish', FETCH, `      - name: ${value}`)), 'names a secret outside its env', what);
    const jobEnv = '      VERSION: ${{ needs.gate.outputs.version }}\n';
    assertReported(gpuiSignProblems(inJob('publish', jobEnv, `${jobEnv}      X: ${value}`)), 'job "publish" names a secret at job level', what);
    const extra = (t) => mustChange(t, '    steps:\n', `    steps:\n      - name: ${value}        run: 'true'\n`);
    assertReported(gpuiReleaseProblems(extra), 'names secrets', what);
    assertReported(checkReleaseWorkflow(releaseRoot({ '.github/workflows/server-release.yml': extra })), 'names secrets', what);
    assertReported(releasesFeedProblems(extra), 'names a secret outside its env', what);
    for (const [job, needle] of [['gpui-mac-package', 'gpui-mac-package is a PR build: no secrets'], ['gpui-win-package', 'reads no secret']]) {
      const at = REAL_GPUI.indexOf(`\n  ${job}:\n`);
      const steps = REAL_GPUI.indexOf('    steps:\n', at);
      assertReported(gpuiProblems((t) => `${t.slice(0, steps)}    steps:\n      - name: ${value}        run: 'true'\n${t.slice(steps + '    steps:\n'.length)}`), needle, `${job}, ${what}`);
    }
  }
  // Every secret at once, from a script line that only looks like a YAML comment.
  assertReported(signReach(inJob('gate', '    steps:\n', '    steps:\n      - run: |\n          # ${{ toJSON(secrets) }}\n          true\n')), 'reads toJSON(secrets)');
});

// The re-review's Minor 4: GitHub looks up contexts, their members and secret names without regard to case, and a['b'] is
// a.b. Each spelling below was read by GitHub and not seen by the rule that refuses the plain one.
const SECRET_SPELLINGS = ['secrets.CSC_LINK', 'SECRETS.CSC_LINK', 'Secrets.csc_link', "SECRETS['CSC_LINK']", "secrets [ 'csc_link' ]", 'SECRETS . CSC_LINK', "format('}}{0}', SECRETS.CSC_LINK)"];
test('a secret is refused in every spelling GitHub reads', () => {
  const FETCH = '      - name: Fetch the signed feed\n';
  for (const secret of SECRET_SPELLINGS) {
    const value = `"\${{ ${secret} }}"`;
    const extraStep = (t) => mustChange(t, '    steps:\n', `    steps:\n      - name: Extra\n        run: 'true'\n        env:\n          X: ${value}\n`);
    // desktop-sign.yml: a step's env, a step's name (outside its env), and the job's env; and publish names none.
    const inEnv = inJob('publish', FETCH, `${FETCH}        env:\n          CSC_LINK: ${value}\n`);
    assertReported(gpuiSignProblems(inEnv), 'job "publish" step "Fetch the signed feed" names a secret it may not', secret);
    assertReported(signReach(inEnv), 'job "publish" enters environment: desktop-publish and names a secret', secret);
    assertReported(gpuiSignProblems(inJob('publish', FETCH, `      - name: ${value}\n`)), 'names a secret outside its env', secret);
    assertReported(gpuiSignProblems(inJob('publish', '      VERSION: ${{ needs.gate.outputs.version }}\n', `      VERSION: \${{ needs.gate.outputs.version }}\n      X: ${value}\n`)), 'job "publish" names a secret at job level', secret);
    // desktop-release.yml reads none, in an expression or outside one.
    assertReported(gpuiReleaseProblems(extraStep), 'names secrets', secret);
    // desktop-gpui.yml's package jobs, which run on pull requests, and server.yml's watcher.
    for (const [job, needle] of [['gpui-mac-package', 'gpui-mac-package is a PR build: no secrets'], ['gpui-win-package', 'reads no secret']]) {
      const root = mkdtempSync(join(TEST_ROOT, 'dilla-secret-'));
      mkdirSync(join(root, '.github', 'workflows'), { recursive: true });
      const edited = yaml.load(REAL_GPUI);
      edited.jobs[job].steps.push({ name: 'Extra', run: 'true', env: { X: `\${{ ${secret} }}` } });
      writeFileSync(join(root, GPUI), yaml.dump(edited));
      assertReported(checkDesktopGpuiWorkflow(root), needle, secret);
    }
    assertReported(checkServerWorkflow(fixture(REAL_CI.replace('          CI_COMPLETION_JOBS:', `          X: ${value}\n          CI_COMPLETION_JOBS:`))), 'unsafe watchdog', secret);
    // releases-feed.yml: only its two pinned steps, exactly as written.
    assertReported(releasesFeedProblems(extraStep), 'names a secret it may not', secret);
    // server-release.yml and the re-run workflow read none.
    assertReported(checkReleaseWorkflow(releaseRoot({ '.github/workflows/server-release.yml': extraStep })), 'names secrets', secret);
    assertReported(rerunProblems(extraStep), 'uses no secrets beyond GITHUB_TOKEN', secret);
  }
});

test('a secret read without its name is refused in every spelling, on one line or over two', () => {
  const reach = (expr) => signReach(inJob('gate', '    steps:\n', `    steps:\n      - name: Extra\n        run: 'true'\n        env:\n          X: >-\n            ${expr}\n`));
  for (const [expr, what] of [
    ['${{ TOJSON(SECRETS) }}', 'toJSON(secrets)'], ['${{ toJSON(\n              Secrets) }}', 'toJSON(secrets)'],
    ["${{ SECRETS['CSC_LINK'] }}", 'secrets[...]'], ["${{ Secrets [format('CSC_{0}', 'LINK')] }}", 'secrets[...]'], ["${{ secrets\n              ['CSC_LINK'] }}", 'secrets[...]'],
    ["${{ join(SECRETS.*, ' ') }}", 'secrets.*'], ["${{ join(Secrets . *, ' ') }}", 'secrets.*'],
  ]) assertReported(reach(expr), `reads ${what}`, expr);
  assertReported(gpuiSignProblems(inJob('gate', '    steps:\n', "    steps:\n      - name: Extra\n        run: 'true'\n        env:\n          X: ${{ tojson( SECRETS ) }}\n")), 'toJSON(secrets) exposes every secret');
});

test('a release script expands no expression, in a block either, and the whole event counts as a dispatch input', () => {
  const release = (edit) => checkReleaseWorkflow(releaseRoot({ '.github/workflows/server-release.yml': edit }));
  const step = (body) => (t) => mustChange(t, '    steps:\n', `    steps:\n${body}`);
  const block = (expr) => `      - run: |\n          true\n          echo "\${{ ${expr} }}"\n`;
  const inline = 'an expression is interpolated inline in a run command';
  const releases = [gpuiReleaseProblems, release];
  for (const expr of ['github.ref_name', 'toJSON(github.event)', 'steps.x.outputs.y']) {
    for (const problems of [...releases, releasesFeedProblems]) assertReported(problems(step(block(expr))), inline, expr);
    assertReported(gpuiSignProblems(inJob('gate', '    steps:\n', `    steps:\n${block(expr)}`)), inline, expr);
  }
  // A leg of server-release.yml's own matrix is a constant of the file. desktop-release.yml passes its own through env.
  assert.deepEqual(release(step(block('matrix.arch'))).filter((p) => p.includes(inline)), []);
  assertReported(gpuiReleaseProblems(step(block('matrix.arch'))), inline);
  assertReported(release(step(block('matrix.arch || github.ref_name'))), inline);
  for (const whole of ['toJSON(github.event)', 'toJSON(github)', 'join(github.event.*.tag)']) {
    const env = `      - run: 'true'\n        env:\n          X: \${{ ${whole} }}\n`;
    for (const problems of releases) assertReported(problems(step(env)), 'a workflow_dispatch input is expanded outside an env: key', whole);
  }
});

test('the release keys are found by name in every case', () => {
  const step = (value) => inJob('publish', '      - name: Fetch the signed feed\n', `      - name: Extra\n        run: 'true'\n        env:\n          X: \${{ ${value} }}\n      - name: Fetch the signed feed\n`);
  assertReported(gpuiSignProblems(step('secrets.desktop_metadata_key_a')), 'DESKTOP_METADATA_KEY_A must be named exactly once');
  assertReported(checkDeployKey(workflowsRoot({ 'desktop-sign.yml': step('secrets.gh_pages_deploy_key') })), 'names GH_PAGES_DEPLOY_KEY');
  const store = (value) => checkStoreCredentialsReach(workflowsRoot({ 'desktop-sign.yml': step(value) }));
  assertReported(store('secrets.ms_store_client_secret'), 'names MS_STORE_CLIENT_SECRET');
  assertReported(store('SECRETS.MS_STORE_TENANT_ID'), 'MS_STORE_TENANT_ID is read from secrets');
  assertReported(store('VARS.MS_STORE_OTHER'), 'vars.MS_STORE_OTHER is not a known Store name');
  assertReported(store("vars['MS_STORE_OTHER']"), 'vars.MS_STORE_OTHER is not a known Store name');
});

test('a dispatch input, the triggering run and the job token are found in every spelling', () => {
  for (const input of ['inputs.tag', 'INPUTS.tag', "inputs['tag']", 'github.event.inputs.tag', 'GitHub.Event.Inputs.tag', "github['event']['inputs']['tag']"]) {
    const line = `          echo "\${{ ${input} }}"\n`;
    assertReported(gpuiSignProblems(inJob('publish', '          case "$found" in\n', `${line}          case "$found" in\n`)), 'reads a dispatch input outside', input);
    assertReported(gpuiReleaseProblems((t) => `${t}${line}`), 'a workflow_dispatch input is expanded outside an env: key', input);
    assertReported(checkReleaseWorkflow(releaseRoot({ '.github/workflows/server-release.yml': (t) => `${t}${line}` })), 'a workflow_dispatch input is expanded outside an env: key', input);
    assertReported(releasesFeedProblems((t) => t.replace('    steps:\n', `    steps:\n      - name: "\${{ ${input} }}"\n        run: 'true'\n`)), 'reads a dispatch input', input);
  }
  // The MSIX steps of desktop-gpui.yml's Windows package job hold no token, var or Store name.
  for (const token of ['github.token', 'GitHub.Token', "github['token']", 'VARS.X', "vars['X']", 'SECRETS.GITHUB_TOKEN']) {
    const root = mkdtempSync(join(TEST_ROOT, 'dilla-token-'));
    mkdirSync(join(root, '.github', 'workflows'), { recursive: true });
    const edited = yaml.load(REAL_GPUI);
    edited.jobs['gpui-win-package'].steps.find((step) => step.name === 'Package the MSIX').env = { X: `\${{ ${token} }}` };
    writeFileSync(join(root, GPUI), yaml.dump(edited));
    assertReported(checkDesktopGpuiWorkflow(root), 'names no secret, var or token', token);
  }
  for (const head of ['github.event.workflow_run.head_sha', 'GITHUB.EVENT.WORKFLOW_RUN.HEAD_SHA', "github['event']['workflow_run']['head_sha']", "github.event.workflow_run [ 'Head_Sha' ]", 'toJSON(github.event.workflow_run)', 'github.event.workflow_run']) {
    const step = `    steps:\n      - name: "\${{ ${head} }}"\n        run: 'true'\n`;
    assertReported(gpuiSignProblems(inJob('gate', '    steps:\n', step)), "trusts the triggering run's", head);
    assertReported(releasesFeedProblems((t) => t.replace('    steps:\n', step)), "trusts the triggering run's", head);
    assertReported(rerunProblems((t) => t.replace('    steps:\n', step)), "the triggering run's head is never used", head);
  }
});

// Fix round 2 (A). The rule "one release at a time" lives in the gate, and a re-run of publish passes no gate. A held
// or failed run can sit for days while a newer release is tagged, signed and published; re-running the old run's
// publish then would publish the older release after the newer one. So publish asks the gate script's own check
// (desktop-gpui-gate.mjs not-overtaken, tested in desktop-gpui-gate.test.mjs) before it acts on a draft.
test('publish_refuses_a_draft_that_a_newer_release_has_overtaken', () => {
  const recheck = signJobs().publish.steps.find((s) => s.name === RECHECK_STEP);
  const lines = recheck.run.split('\n');
  // The two questions are the last thing before the state output, after the download and the file checks: a newer
  // release may go public while nine files are fetched. Only a draft is asked (a release that is already public is not
  // being published), and the output exists only when both passed.
  assert.deepEqual(lines.filter(Boolean).slice(-3), [NOT_OVERTAKEN_LINE, HOLD_LINE, 'echo "state=$state" >> "$GITHUB_OUTPUT"']);
  const early = (t) => inJob('publish', '          gh release download "$TAG" --dir "$RUNNER_TEMP/check"\n', `          ${NOT_OVERTAKEN_LINE}\n          gh release download "$TAG" --dir "$RUNNER_TEMP/check"\n`)(inJob('publish', `          ${NOT_OVERTAKEN_LINE}\n`, '')(t));
  assertReported(gpuiSignProblems(early), 'job "publish" step `found="$(gh api');
  assert.ok(GPUI_SIGN_PUBLISH_RECHECK.split('\n').includes(NOT_OVERTAKEN_LINE));
  // The command is one the gate script has, with exactly this many arguments (a usage error is no pass either).
  const script = readFileSync(join(REPO_ROOT, 'scripts/desktop-gpui-gate.mjs'), 'utf8');
  assert.match(script, /command === 'not-overtaken' && args\.length === 1/);
  const edited = (to) => gpuiSignProblems(inJob('publish', `          ${NOT_OVERTAKEN_LINE}\n`, to));
  const no = 'job "publish" step `found="$(gh api';
  // Gone, made harmless, asked of the wrong case, asked of another tag, or moved behind the output.
  assertReported(edited(''), no);
  assertReported(edited(`          ${NOT_OVERTAKEN_LINE.replace('; fi', ' || true; fi')}\n`), no);
  assertReported(edited(`          ${NOT_OVERTAKEN_LINE.replace('= draft', '= public')}\n`), no);
  assertReported(edited(`          ${NOT_OVERTAKEN_LINE.replace('"$TAG"', 'desktop-gpui-v0.0.0-alpha.0')}\n`), no);
  assertReported(edited(`          ${NOT_OVERTAKEN_LINE.replace('not-overtaken', 'check-feed')}\n`), no);
  const written = '          echo "state=$state" >> "$GITHUB_OUTPUT"\n';
  assertReported(gpuiSignProblems((t) => inJob('publish', written, `${written}          ${NOT_OVERTAKEN_LINE}\n`)(inJob('publish', `          ${NOT_OVERTAKEN_LINE}\n`, '')(t))), no);
});

// Fix round 2 (B). The gate reads the reviewer once, before the builds. publish asks again, inside the job, unless
// the gate's `hold` output is the word `false`: so a release that names its server release is never published while
// the environment has no reviewer, on the first attempt or on a re-run days later. A lost or empty output asks too.
// An unheld release has `hold=false` and is not asked: with no rule on the environment it goes out as it always did.
test('publish_asks_the_hold_again_unless_the_gate_said_false', () => {
  const { gate, publish } = signJobs();
  // The gate job hands the script's output on, with the others.
  assert.deepEqual(gate.outputs, GPUI_SIGN_GATE_OUTPUTS);
  assert.deepEqual(Object.keys(GPUI_SIGN_GATE_OUTPUTS), ['tag', 'version', 'sha', 'release_run', 'release_id', 'sums_sha256', 'dry_run', 'hold']);
  for (const [name, value] of Object.entries(GPUI_SIGN_GATE_OUTPUTS)) assert.equal(value, `\${{ steps.gate.outputs.${name} }}`);
  const outputs = 'job "gate" outputs must be exactly';
  const holdOutput = '      hold: ${{ steps.gate.outputs.hold }}\n';
  assertReported(gpuiSignProblems(inJob('gate', holdOutput, '')), outputs);
  assertReported(gpuiSignProblems(inJob('gate', holdOutput, "      hold: 'false'\n")), outputs);
  assertReported(gpuiSignProblems(inJob('gate', holdOutput, '      hold: ${{ steps.gate.outputs.dry_run }}\n')), outputs);
  assertReported(gpuiSignProblems(inJob('gate', holdOutput, `${holdOutput}      held: \${{ steps.gate.outputs.hold }}\n`)), outputs);
  // publish reads it in the re-check's env, from the gate and from nowhere else.
  const recheck = publish.steps.find((s) => s.name === RECHECK_STEP);
  assert.equal(recheck.env.HOLD, '${{ needs.gate.outputs.hold }}');
  assert.equal(GPUI_SIGN_PUBLISH_RECHECK_ENV.HOLD, '${{ needs.gate.outputs.hold }}');
  const holdEnv = '          HOLD: ${{ needs.gate.outputs.hold }}\n';
  assertReported(gpuiSignProblems(inJob('publish', holdEnv, '')), 'must have exactly env');
  assertReported(gpuiSignProblems(inJob('publish', holdEnv, "          HOLD: 'false'\n")), 'must have exactly env');
  assertReported(gpuiSignProblems(inJob('publish', holdEnv, '          HOLD: ${{ needs.gate.outputs.dry_run }}\n')), 'must have exactly env');
  // The line: after the newer-release check, before the output, and written so that only the word
  // `false` skips the question.
  const lines = recheck.run.split('\n');
  assert.equal(lines[lines.indexOf(NOT_OVERTAKEN_LINE) + 1], HOLD_LINE);
  assert.ok(GPUI_SIGN_PUBLISH_RECHECK.split('\n').includes(HOLD_LINE));
  assert.match(readFileSync(join(REPO_ROOT, 'scripts/desktop-gpui-gate.mjs'), 'utf8'), /command === 'hold-is-on' && args\.length === 0/);
  const edited = (to) => gpuiSignProblems(inJob('publish', `          ${HOLD_LINE}\n`, to));
  const no = 'job "publish" step `found="$(gh api';
  assertReported(edited(''), no);
  // Asked only for an explicit "true": a lost output would then publish without asking.
  assertReported(edited(`          ${HOLD_LINE.replace('"$HOLD" != false', '"$HOLD" = true')}\n`), no);
  assertReported(edited(`          ${HOLD_LINE.replace('; fi', ' || true; fi')}\n`), no);
  assertReported(edited(`          ${HOLD_LINE.replace('hold-is-on', 'hold-is-on || echo "no hold"')}\n`), no);
  assertReported(edited(`          ${HOLD_LINE.replace('= draft', '= public')}\n`), no);
});

// Fix round 1: publish may run again, so it must be safe to. The un-draft can take effect and still report a failure;
// then the release is public, feed never ran, and a second publish that insisted on a draft could never pass. So the
// re-check accepts the same release when it is already public, with every file still checked, and reports which it
// is; the un-draft runs only while it is still a draft.
test('a_second_publish_finds_the_release_public_and_does_nothing', () => {
  const [recheck, undraft] = signJobs().publish.steps.slice(-2);
  assert.deepEqual([recheck.name, recheck.id, undraft.run], [RECHECK_STEP, 'release', 'gh release edit "$TAG" --draft=false']);
  assert.equal(GPUI_SIGN_PUBLISH_IF, "needs.gate.outputs.dry_run == 'false' && steps.release.outputs.state == 'draft'");
  assert.equal(undraft.if, GPUI_SIGN_PUBLISH_IF);
  // The un-draft runs only for a real release that the re-check found still a draft. A missing output never un-drafts.
  const runs = (dryRun, state) => evalExpression(undraft.if, { needs: { gate: { outputs: { dry_run: dryRun } } }, steps: { release: { outputs: { state } } } });
  assert.deepEqual(
    [runs('false', 'draft'), runs('false', 'public'), runs('true', 'draft'), runs('true', 'public'), runs('false', undefined), runs('false', ''), runs(undefined, 'draft')],
    [true, false, false, false, false, false, false],
  );
  // The clause gone, or turned so that a missing output un-drafts, is refused.
  for (const other of ["needs.gate.outputs.dry_run == 'false'", "needs.gate.outputs.dry_run == 'false' && steps.release.outputs.state != 'public'", "steps.release.outputs.state == 'draft'", "needs.gate.outputs.dry_run == 'false' || steps.release.outputs.state == 'draft'"]) {
    assertReported(gpuiSignProblems((t) => t.replace(UNDRAFT_IF, `        if: ${other}\n`)), 'the D9 dry-run tag is never published');
  }
  // The output is not called draft: a line `draft=false` reads like an un-draft, and the checker counts those.
  assertReported(gpuiSignProblems(inJob('publish', 'echo "state=$state" >> "$GITHUB_OUTPUT"', 'echo "draft=false" >> "$GITHUB_OUTPUT"')), 'exactly one step');
  // Both outcomes are written by the re-check, each on its own branch; swapping them is refused.
  assertReported(gpuiSignProblems(inJob('publish', '") state=draft ;;', '") state=public ;;')), 'job "publish"');
  assertReported(gpuiSignProblems(inJob('publish', 'state=public; echo "already public: nothing to publish" ;;', 'state=draft ;;')), 'job "publish"');
});

// The two halves, run as the runner runs them, over a draft kept as a directory: what attach uploads and reports is
// what publish accepts, and publish refuses a draft that changed while it waited. Neither step names a shell, so the
// runner runs each as `bash -e {0}`, the script in a file: -e alone, no pipefail (that is `shell: bash`). Under -e a
// failing line ends the step. In a pipe only the last command's status counts: the two checks that are pipes end in
// the check itself, and a digest that attach's last line wrote empty is refused by publish ("no digest from attach").
test('the publish re-check passes the draft attach completed and refuses any change to it', { skip: process.platform !== 'linux' }, () => {
  const { attach, publish } = signJobs();
  const attachStep = attach.steps.find((s) => s.id === 'attach');
  const recheck = publish.steps.find((s) => s.name === RECHECK_STEP);
  const version = '0.2.0-alpha.48';
  const tag = `desktop-v${version}`;
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-hold-'));
  const [bin, assets, draft] = ['bin', 'assets', 'draft'].map((name) => { mkdirSync(join(dir, name)); return join(dir, name); });
  // gh: `release upload` copies into the draft, `release download` copies out of it, and `api` (asked for exactly
  // the gated release id) prints the tag, the draft flag and the asset count, as the steps' --jq does.
  writeFileSync(join(bin, 'gh'), [
    '#!/bin/sh', 'set -eu', 'case "$1 $2" in',
    '  "release upload") shift 3; for f in "$@"; do [ "$f" = --clobber ] || cp "$f" "$STUB_DRAFT/"; done ;;',
    '  "release download") mkdir -p "$5"; cp "$STUB_DRAFT"/* "$5/" ;;',
    '  "api repos/o/r/releases/99") printf \'%s\\t%s\\t%s\\n\' "$STUB_TAG" "$STUB_IS_DRAFT" "$(ls "$STUB_DRAFT" | wc -l)" ;;',
    '  *) echo "unexpected gh $*" >&2; exit 2 ;;', 'esac', '',
  ].join('\n'), { mode: 0o755 });
  // node: the gate script's stand-in (desktop-gpui-gate.test.mjs tests the real one). It records each call as one
  // line, the directory it ran in and its arguments, and exits as told for that command.
  writeFileSync(join(bin, 'node'), [
    '#!/bin/sh', '{ printf \'%s\' "$PWD"; printf \'\\t%s\' "$@"; echo; } >> "$STUB_NODE_LOG"', 'case "$2" in',
    '  check-feed) exit "$STUB_FEED_STATUS" ;;',
    '  not-overtaken) exit "$STUB_OVERTAKEN_STATUS" ;;',
    '  hold-is-on) exit "$STUB_HOLD_STATUS" ;;',
    '  *) echo "unexpected node $*" >&2; exit 64 ;;', 'esac', '',
  ].join('\n'), { mode: 0o755 });
  const linux = ['AppImage', 'tar.gz', 'deb', 'rpm', 'aur.tar.gz'].map((ext) => `dilla-${version}-linux-x64.${ext}`);
  const built = [`dilla-${version}-mac-arm64.dmg`, `dilla-${version}-mac-arm64.zip`, `dilla-${version}-win-x64-setup.exe`];
  for (const name of [...linux, ...built]) writeFileSync(join(assets, name), `bytes of ${name}`);
  const digest = (path) => createHash('sha256').update(readFileSync(path)).digest('hex');
  writeFileSync(join(assets, 'SHA256SUMS'), linux.map((name) => `${digest(join(assets, name))}  ${name}\n`).join(''));
  const gatedSums = digest(join(assets, 'SHA256SUMS'));
  for (const name of [...linux, 'SHA256SUMS']) writeFileSync(join(draft, name), readFileSync(join(assets, name)));
  // `bash -e {0}`: what the runner does with a step that has no shell: key (the checker refuses one on publish's steps).
  assert.deepEqual([attachStep.shell, recheck.shell, attach.defaults, publish.defaults], [undefined, undefined, undefined, undefined]);
  let scripts = 0;
  const bash = (script, cwd, env) => {
    const file = join(dir, `step-${++scripts}.sh`);
    writeFileSync(file, script);
    return spawnSync('/bin/bash', ['-e', file], { cwd, encoding: 'utf8', env: { PATH: `${bin}:${process.env.PATH}`, GITHUB_REPOSITORY: 'o/r', TAG: tag, VERSION: version, STUB_TAG: tag, STUB_IS_DRAFT: 'true', STUB_FEED_STATUS: '0', STUB_OVERTAKEN_STATUS: '0', STUB_HOLD_STATUS: '0', STUB_NODE_LOG: join(dir, 'node.log'), ...env } });
  };
  // attach's step: the draft holds nine files afterwards, and the output is the digest of the SHA256SUMS in it.
  const output = join(dir, 'output');
  writeFileSync(output, '');
  const attached = bash(attachStep.run, assets, { RUNNER_TEMP: join(dir, 'attach-temp'), GITHUB_OUTPUT: output, STUB_DRAFT: draft });
  assert.equal(attached.status, 0, attached.stderr);
  assert.deepEqual(readdirSync(draft).sort(), [...linux, ...built, 'SHA256SUMS'].sort());
  const sums = readFileSync(join(draft, 'SHA256SUMS'), 'utf8');
  assert.deepEqual(sums.trimEnd().split('\n').map((line) => line.slice(66)), [...linux, ...built]);
  const attachedSums = digest(join(draft, 'SHA256SUMS'));
  assert.equal(readFileSync(output, 'utf8'), `sums_sha256=${attachedSums}\n`);
  assert.notEqual(attachedSums, gatedSums);
  // publish's re-check over a copy of the draft, changed or not.
  let n = 0;
  const rechecked = (change = () => {}, env = {}) => {
    const copy = join(dir, `draft-${++n}`);
    mkdirSync(copy);
    for (const name of readdirSync(draft)) writeFileSync(join(copy, name), readFileSync(join(draft, name)));
    change(copy);
    for (const name of ['output', 'node']) writeFileSync(join(dir, `${name}-${n}`), '');
    // HOLD is the gate's output as an unheld release has it; the held cases below say otherwise.
    const run = bash(recheck.run, dir, { RUNNER_TEMP: join(dir, `temp-${n}`), GITHUB_WORKSPACE: '/w', RELEASE_ID: '99', SUMS_SHA256: attachedSums, HOLD: 'false', STUB_DRAFT: copy, GITHUB_OUTPUT: join(dir, `output-${n}`), STUB_NODE_LOG: join(dir, `node-${n}`), ...env });
    // What the step asked the gate script, in order: each call's directory and arguments.
    const asked = readFileSync(join(dir, `node-${n}`), 'utf8').split('\n').filter(Boolean).map((line) => line.split('\t'));
    return { status: run.status, stderr: run.stderr, stdout: run.stdout, output: readFileSync(join(dir, `output-${n}`), 'utf8'), asked, downloaded: existsSync(join(dir, `temp-${n}`, 'check')) };
  };
  const checkFeed = () => [join(dir, `temp-${n}`, 'check'), '/w/scripts/desktop-gpui-gate.mjs', 'check-feed', '/w/signed/desktop-alpha.json', '/w/signed/desktop-alpha.json.sig', version, '.', '--tag', tag];
  const notOvertaken = () => [join(dir, `temp-${n}`, 'check'), '/w/scripts/desktop-gpui-gate.mjs', 'not-overtaken', tag];
  const untouched = rechecked();
  assert.deepEqual([untouched.status, untouched.output], [0, 'state=draft\n'], untouched.stderr);
  // A draft: first the files against the signed feed, then whether a newer release is public.
  assert.deepEqual(untouched.asked, [checkFeed(), notOvertaken()]);
  const dmg = built[0];
  // Run again after the un-draft took effect (or after someone published the draft by hand): the same release, public,
  // every file still the signed one. The step passes and says so, and the un-draft's if then skips it.
  const again = rechecked(() => {}, { STUB_IS_DRAFT: 'false' });
  assert.deepEqual([again.status, again.output], [0, 'state=public\n'], again.stderr);
  assert.match(again.stdout, /already public: nothing to publish/);
  // Nothing is being published then, so "is a newer one public" is not asked: a second publish of a release that is
  // public must still pass, or feed, which needs this job, could never run.
  assert.deepEqual(again.asked, [checkFeed()]);
  assert.deepEqual(rechecked(() => {}, { STUB_IS_DRAFT: 'false', STUB_OVERTAKEN_STATUS: '1' }).status, 0);
  // Fix round 2 (A): a newer desktop release went public while this draft waited. The step fails there, the
  // hold is not asked, and no state is written, so the un-draft cannot run.
  const overtaken = rechecked(() => {}, { STUB_OVERTAKEN_STATUS: '1' });
  assert.deepEqual([overtaken.status, overtaken.output, overtaken.asked], [1, '', [checkFeed(), notOvertaken()]], overtaken.stderr);
  // Fix round 2 (B): the hold. An unheld release (the gate said hold=false, above) is not asked. A held one is asked,
  // after the newer-release check; and so is every answer but the word `false`: an output that
  // was lost, an empty one, another spelling.
  const holdIsOn = () => [join(dir, `temp-${n}`, 'check'), '/w/scripts/desktop-gpui-gate.mjs', 'hold-is-on'];
  const held = rechecked(() => {}, { HOLD: 'true' });
  assert.deepEqual([held.status, held.output], [0, 'state=draft\n'], held.stderr);
  assert.deepEqual(held.asked, [checkFeed(), notOvertaken(), holdIsOn()]);
  for (const hold of ['', undefined, 'False', 'FALSE', 'no', '0', ' false', 'false ', 'null']) {
    const lost = rechecked(() => {}, { HOLD: hold });
    assert.deepEqual([lost.status, lost.asked.map((call) => call[2])], [0, ['check-feed', 'not-overtaken', 'hold-is-on']], `HOLD=${JSON.stringify(hold)}`);
    // ... and with no reviewer there, the release is refused: no state, so no un-draft.
    const refusedHold = rechecked(() => {}, { HOLD: hold, STUB_HOLD_STATUS: '1' });
    assert.deepEqual([refusedHold.status, refusedHold.output, refusedHold.asked], [1, '', [checkFeed(), notOvertaken(), holdIsOn()]], `HOLD=${JSON.stringify(hold)}`);
  }
  const gone = rechecked(() => {}, { HOLD: 'true', STUB_HOLD_STATUS: '1' });
  assert.deepEqual([gone.status, gone.output, gone.asked], [1, '', [checkFeed(), notOvertaken(), holdIsOn()]], gone.stderr);
  // The unheld path does not depend on the environment at all: with hold=false a failing answer is never asked for.
  assert.deepEqual(rechecked(() => {}, { STUB_HOLD_STATUS: '1' }).asked, [checkFeed(), notOvertaken()]);
  // A held release that is already public is not asked either: nothing is being published.
  const heldPublic = rechecked(() => {}, { HOLD: 'true', STUB_IS_DRAFT: 'false', STUB_HOLD_STATUS: '1', STUB_OVERTAKEN_STATUS: '1' });
  assert.deepEqual([heldPublic.status, heldPublic.output, heldPublic.asked], [0, 'state=public\n', [checkFeed()]], heldPublic.stderr);
  const refused = {
    'public, and a file changed': [(copy) => writeFileSync(join(copy, dmg), 'other bytes'), { STUB_IS_DRAFT: 'false' }],
    'public, with a tenth file': [(copy) => writeFileSync(join(copy, 'extra.bin'), 'x'), { STUB_IS_DRAFT: 'false' }],
    'public, under another tag': [() => {}, { STUB_IS_DRAFT: 'false', STUB_TAG: 'desktop-v0.2.0-alpha.47' }],
    'neither a draft nor public': [() => {}, { STUB_IS_DRAFT: 'null' }],
    'another tag': [() => {}, { STUB_TAG: 'desktop-v0.2.0-alpha.47' }],
    'another release id': [() => {}, { RELEASE_ID: '98' }],
    'a tenth file': [(copy) => writeFileSync(join(copy, 'extra.bin'), 'x')],
    'a file swapped for another name': [(copy) => { rmSync(join(copy, dmg)); writeFileSync(join(copy, 'extra.bin'), 'x'); }],
    'a file changed': [(copy) => writeFileSync(join(copy, dmg), 'other bytes')],
    // A consistent swap, which SHA256SUMS alone would pass: only attach's digest of SHA256SUMS (and the feed) catch it.
    'a file and SHA256SUMS changed together': [(copy) => { writeFileSync(join(copy, dmg), 'other bytes'); writeFileSync(join(copy, 'SHA256SUMS'), sums.replace(digest(join(assets, dmg)), digest(join(copy, dmg)))); }],
    'the signed feed disagrees': [() => {}, { STUB_FEED_STATUS: '1' }],
    'a newer release is public': [() => {}, { STUB_OVERTAKEN_STATUS: '1' }],
    'the newer-release check cannot run': [() => {}, { STUB_OVERTAKEN_STATUS: '2' }],
    'held, and the reviewer is gone': [() => {}, { HOLD: 'true', STUB_HOLD_STATUS: '1' }],
    'held, and the hold check cannot run': [() => {}, { HOLD: 'true', STUB_HOLD_STATUS: '2' }],
    'no digest from attach': [() => {}, { SUMS_SHA256: '' }],
    "the gate's digest, of the six-file draft": [() => {}, { SUMS_SHA256: gatedSums }],
  };
  for (const [what, [change, env]] of Object.entries(refused)) {
    const run = rechecked(change, env);
    assert.notEqual(run.status, 0, what);
    assert.equal(run.output, '', `${what}: a refused release writes no state, so the un-draft could not run even by mistake`);
  }
});

// Fix round 1: the jobs after attach may be re-run. Before it, a publish that failed for a passing reason (the un-draft
// call, a hold rejected by mistake) left a complete, signed draft that could only be thrown away and signed again on a
// Mac runner. The attempt-1 guard exists because a partial re-run reuses the gate's outputs without re-running the gate.
// That matters for a job that builds, signs or writes the draft. It does not for the three after attach: publish checks
// the draft against the signed feed before it acts, feed commits the same signed files, store-submit sends the MSIX
// build-win attested. So "Re-run failed jobs" re-runs only that tail, and "Re-run all jobs" still stops at the gate.
const FIRST_ATTEMPT_STEP = '      - name: First attempt only\n        run: test "$GITHUB_RUN_ATTEMPT" = 1\n';
/** The four jobs that carry the guard, each with the shell line its guard has (Windows' default shell is not bash). */
const SIGNING_GUARDS = [['build-mac', ''], ['build-win', '        shell: bash\n'], ['sign', ''], ['attach', '']];

test('the_jobs_after_attach_may_run_on_a_later_attempt', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  assert.deepEqual(GPUI_SIGN_FIRST_ATTEMPT_JOBS, ['build-mac', 'build-win', 'sign', 'attach']);
  assert.deepEqual(GPUI_SIGN_RERUN_JOBS, ['publish', 'store-submit', 'feed', 'ask-releases-feed']);
  // Every job is one or the other, but starved-watchdog, which is skipped on a later attempt (its if:); the gate refuses
  // one in its script.
  assert.deepEqual(['gate', ...GPUI_SIGN_FIRST_ATTEMPT_JOBS, ...GPUI_SIGN_RERUN_JOBS], GPUI_SIGN_JOBS.filter((name) => name !== 'starved-watchdog'));
  assert.match(readFileSync(join(REPO_ROOT, 'scripts', 'desktop-gpui-gate.mjs'), 'utf8'), /if \(env\.GITHUB_RUN_ATTEMPT !== '1'\) throw new Error\(`the gate refuses a re-run/);
  const jobs = signJobs();
  for (const name of GPUI_SIGN_FIRST_ATTEMPT_JOBS) assert.equal(jobs[name].steps[0].run, 'test "$GITHUB_RUN_ATTEMPT" = 1', name);
  for (const name of GPUI_SIGN_RERUN_JOBS) assert.doesNotMatch(JSON.stringify(jobs[name]), /run_attempt/i, name);
  // A guard on a job after attach is refused, wherever it sits and however it is spelled.
  for (const name of GPUI_SIGN_RERUN_JOBS) {
    const no = `job "${name}" must not check the run attempt`;
    assertReported(gpuiSignProblems(inJob(name, '    steps:\n', `    steps:\n${FIRST_ATTEMPT_STEP}`)), no);
    assertReported(gpuiSignProblems(inJob(name, '    steps:\n', '    steps:\n      - run: \'[ "${GITHUB_RUN_ATTEMPT}" -eq 1 ]\'\n')), no);
    assertReported(gpuiSignProblems(inJob(name, '    steps:\n', '    outputs:\n      attempt: ${{ github.run_attempt }}\n    steps:\n')), no);
  }
  assertReported(gpuiSignProblems(inJob('publish', '    needs: [gate, attach]\n', '    needs: [gate, attach]\n    if: github.run_attempt == 1\n')), 'job "publish" must not check the run attempt');
  // A guard taken off a job that builds, signs or attaches is refused.
  for (const [name, shell] of SIGNING_GUARDS) {
    const step = `      - name: First attempt only\n${shell}        run: test "$GITHUB_RUN_ATTEMPT" = 1\n`;
    assertReported(gpuiSignProblems(inJob(name, step, '')), `job "${name}" must start with the step`);
    assertReported(gpuiSignProblems(inJob(name, step, step.replace('= 1', '-ge 1'))), `job "${name}" must start with the step`);
  }
});

// Fix round 2 (E). The pins said more than they held. The guard was pinned by its command only, so the same step
// with an `if:` that is false on a re-run, or with a shell that does not run the line, passed: a guard that never
// guards. And publish, "pinned whole", still accepted a Mac runner, a container, `defaults:`, and `shell: bash {0}`
// on the re-check, under which a failing line no longer ends the step and only the last line decides.
test('the_first_attempt_guard_cannot_be_skipped_or_run_by_another_shell', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  const jobs = signJobs();
  for (const [name, shell] of SIGNING_GUARDS) {
    // The guard as it stands: a name, the line, and on Windows the shell that runs it.
    assert.deepEqual(jobs[name].steps[0], { name: 'First attempt only', ...(shell ? { shell: 'bash' } : {}), run: 'test "$GITHUB_RUN_ATTEMPT" = 1' }, name);
    const step = `      - name: First attempt only\n${shell}        run: test "$GITHUB_RUN_ATTEMPT" = 1\n`;
    const no = `job "${name}": the first-attempt step may hold only`;
    // Anything that could skip it, pass it when it fails, or feed it another answer.
    for (const extra of ['        if: github.run_attempt == 1\n', '        if: false\n', "        if: needs.gate.outputs.dry_run == 'true'\n", '        if: always()\n', '        env:\n          GITHUB_RUN_ATTEMPT: 1\n', '        working-directory: /\n', '        timeout-minutes: 1\n', '        id: guard\n']) {
      assertReported(gpuiSignProblems(inJob(name, step, step + extra)), no);
    }
    // A shell that is not bash, or bash told not to run the script.
    for (const other of ['bash {0}', 'bash -c "exit 0" {0}', 'sh', 'pwsh', 'python']) {
      const with_ = `      - name: First attempt only\n        shell: ${other}\n        run: test "$GITHUB_RUN_ATTEMPT" = 1\n`;
      assertReported(gpuiSignProblems(inJob(name, step, with_)), no);
    }
  }
  // The shell can also be changed from above: no job here has defaults, and neither has the workflow.
  const defaults = (indent) => `${indent}defaults:\n${indent}  run:\n${indent}    shell: bash -c "exit 0" {0}\n`;
  for (const name of GPUI_SIGN_JOBS) assertReported(gpuiSignProblems(inJob(name, '    steps:\n', `${defaults('    ')}    steps:\n`)), `job "${name}" has defaults:`);
  assertReported(gpuiSignProblems((t) => t.replace('\npermissions: {}\n', `\npermissions: {}\n${defaults('')}`)), 'has workflow-level defaults:');
});

test('publish_is_pinned_whole_and_attach_and_publish_run_on_ubuntu', () => {
  const jobs = signJobs();
  // No Mac job after the split: the two jobs that came out of the old publish run on the pinned Linux image.
  assert.deepEqual(GPUI_SIGN_RUNS_ON, { 'starved-watchdog': 'ubuntu-24.04', attach: 'ubuntu-24.04', publish: 'ubuntu-24.04' });
  for (const name of Object.keys(GPUI_SIGN_RUNS_ON)) {
    assert.equal(jobs[name]['runs-on'], 'ubuntu-24.04', name);
    for (const other of ['macos-15', 'macos-latest', 'windows-latest', 'ubuntu-latest', '[ubuntu-24.04]', '[self-hosted, linux]', '${{ needs.gate.outputs.tag }}', '\n      group: larger']) {
      assertReported(gpuiSignProblems(inJob(name, '    runs-on: ubuntu-24.04\n', `    runs-on: ${other}\n`)), `job "${name}" must run on exactly runs-on: ubuntu-24.04`);
    }
  }
  // publish holds these job keys and no other, and its steps these.
  assert.deepEqual(GPUI_SIGN_PUBLISH_JOB_KEYS, ['needs', 'runs-on', 'timeout-minutes', 'environment', 'permissions', 'env', 'steps']);
  assert.deepEqual(GPUI_SIGN_PUBLISH_STEP_KEYS, ['name', 'id', 'if', 'uses', 'with', 'env', 'run']);
  assert.deepEqual(Object.keys(jobs.publish), GPUI_SIGN_PUBLISH_JOB_KEYS);
  for (const step of jobs.publish.steps) for (const key of Object.keys(step)) assert.ok(GPUI_SIGN_PUBLISH_STEP_KEYS.includes(key), key);
  const jobKey = 'job "publish" may hold only the keys';
  for (const extra of ['    container: ubuntu:24.04\n', '    strategy:\n      matrix:\n        go: [a, b]\n', '    defaults:\n      run:\n        shell: bash {0}\n', '    services:\n      db:\n        image: postgres\n', '    outputs:\n      state: ${{ steps.release.outputs.state }}\n', '    name: publish\n', '    uses: ./.github/workflows/other.yml\n']) {
    assertReported(gpuiSignProblems(inJob('publish', '    timeout-minutes: 15\n', `    timeout-minutes: 15\n${extra}`)), jobKey);
  }
  // A step key outside the list, on the re-check and on the un-draft. With `shell: bash {0}` a failing line of the
  // re-check no longer ends the step.
  const stepKey = 'job "publish": a step may hold only the keys';
  const recheckHead = `      - name: ${RECHECK_STEP}\n        id: release\n`;
  for (const extra of ['        shell: bash {0}\n', '        shell: bash\n', '        working-directory: /tmp\n', '        timeout-minutes: 1\n']) {
    assertReported(gpuiSignProblems(inJob('publish', recheckHead, recheckHead + extra)), stepKey);
    assertReported(gpuiSignProblems((t) => t.replace(UNDRAFT_STEP, UNDRAFT_STEP.replace('        env:\n', `${extra}        env:\n`))), stepKey);
  }
  const checkoutHead = '      - uses: ' + use('actions/checkout') + '\n';
  assertReported(gpuiSignProblems(inJob('publish', checkoutHead, `${checkoutHead}        timeout-minutes: 1\n`)), stepKey);
});

// publish had an allowed-keys list and an exact env; the other jobs that build, hold a key or write the draft had
// neither, so a container, or a BASH_ENV every bash step reads first, could be added to any of them.
test('the_jobs_that_build_sign_and_attach_hold_only_their_own_keys_and_env', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  assert.deepEqual(checkReleasesFeedWorkflow(REPO_ROOT), []);
  const extras = ['    container: ubuntu:24.04\n', '    strategy:\n      matrix:\n        go: [a, b]\n', '    services:\n      db:\n        image: postgres\n'];
  for (const name of ['gate', 'build-mac', 'build-win', 'sign', 'attach', 'store-submit', 'feed']) {
    for (const extra of extras) assertReported(gpuiSignProblems(inJob(name, '    steps:\n', `${extra}    steps:\n`)), `job "${name}" may hold only the keys`, extra);
    assertReported(gpuiSignProblems(inJob(name, '    steps:\n', "    steps:\n      - run: 'true'\n        shell: bash {0}\n")), `job "${name}": a step`);
    if (name !== 'build-win') assertReported(gpuiSignProblems(inJob(name, '    steps:\n', "    steps:\n      - run: 'true'\n        shell: bash\n")), `job "${name}": a step may hold only`);
    const env = `job "${name}" env must be exactly`;
    if (name === 'gate') { assertReported(gpuiSignProblems(inJob(name, '    steps:\n', '    env:\n      NODE_OPTIONS: --require=/tmp/x.js\n    steps:\n')), env); continue; }
    for (const [from, to] of [['    env:\n', '    env:\n      BASH_ENV: /tmp/x\n'], ['    env:\n', '    env:\n      NODE_OPTIONS: --require=/tmp/x.js\n'], ['      VERSION: ${{ needs.gate.outputs.version }}\n', "      VERSION: '1'\n"], ['      VERSION: ${{ needs.gate.outputs.version }}\n', '']]) {
      assertReported(gpuiSignProblems(inJob(name, from, to)), env, to);
    }
  }
  // The step with the Apple secrets holds those five and nothing beside them.
  assertReported(gpuiSignProblems(inJob('build-mac', '          CSC_LINK: ${{ secrets.CSC_LINK }}\n', '          CSC_LINK: ${{ secrets.CSC_LINK }}\n          BASH_ENV: /tmp/x\n')), 'must have exactly env');
  // releases-feed.yml's sign job holds the same metadata key, and its pages job the deploy key.
  for (const [at, name] of [['    environment: desktop-release\n', 'sign'], ['    needs: [sign]\n', 'pages']]) {
    for (const extra of [...extras, '    env:\n      BASH_ENV: /tmp/x\n', '    defaults:\n      run:\n        shell: bash {0}\n']) assertReported(releasesFeedProblems((t) => mustChange(t, at, at + extra)), `job "${name}" may hold only the keys`, extra);
  }
  assertReported(releasesFeedProblems((t) => mustChange(t, '    steps:\n', "    steps:\n      - run: 'true'\n        shell: bash {0}\n")), 'job "sign": a step may hold only');
});

// GitHub's rule for a re-run, as its documentation gives it ("Re-running workflows and jobs"): "Re-run failed jobs" runs,
// on a new attempt, every failed job and every job that needs one of them; a job that is not re-run keeps its result
// and its outputs. "Re-run all jobs" runs every job again. This test plays that rule over the real job graph.
test('a_rerun_of_failed_jobs_runs_only_the_tail_and_a_rerun_of_all_jobs_stops_at_the_gate', () => {
  const jobs = signJobs();
  const names = Object.keys(jobs).filter((name) => name !== 'starved-watchdog');
  const needs = (name) => [jobs[name].needs ?? []].flat();
  // A job runs only once all its needs succeeded (no job here carries a status check: the checker refuses one). The
  // gate, and every job whose first step is "First attempt only", fail on any attempt but the first.
  // (starved-watchdog's if: skips it on a later attempt, and no job needs it, so it is left out.)
  const guarded = (name) => name === 'gate' || jobs[name].steps[0].run === 'test "$GITHUB_RUN_ATTEMPT" = 1';
  const play = (attempt, before, rerun, failing = []) => {
    const result = { ...before };
    for (const name of names) {
      if (!rerun.includes(name)) continue;
      if (!needs(name).every((need) => result[need] === 'success')) result[name] = 'skipped';
      else result[name] = failing.includes(name) || (guarded(name) && attempt !== 1) ? 'failure' : 'success';
    }
    return result;
  };
  const failedAndTheirDependents = (result) => {
    const rerun = names.filter((name) => result[name] === 'failure');
    for (let grew = true; grew;) {
      grew = false;
      for (const name of names) if (!rerun.includes(name) && needs(name).some((need) => rerun.includes(need))) { rerun.push(name); grew = true; }
    }
    return names.filter((name) => rerun.includes(name));
  };
  const all = Object.fromEntries(names.map((name) => [name, 'success']));
  assert.deepEqual(play(1, {}, names), all);
  // A failure in a job after attach: re-running the failed jobs runs that job and the ones that need it, nothing
  // before it, and the run ends green.
  for (const [failing, tail] of [['publish', ['publish', 'store-submit', 'feed', 'ask-releases-feed']], ['feed', ['feed', 'ask-releases-feed']], ['store-submit', ['store-submit']], ['ask-releases-feed', ['ask-releases-feed']]]) {
    const first = play(1, {}, names, [failing]);
    assert.deepEqual(failedAndTheirDependents(first), tail, failing);
    assert.deepEqual(play(2, first, tail), all, failing);
    // And a third time, if the second failed too.
    assert.deepEqual(play(3, play(2, first, tail, [failing]), tail), all, failing);
  }
  // A failure in the gate or in a job that builds, signs or attaches: a re-run stops at that job's guard. Nothing after
  // it runs, and the release is not published.
  for (const failing of ['gate', 'build-mac', 'build-win', 'sign', 'attach']) {
    const first = play(1, {}, names, [failing]);
    const second = play(2, first, failedAndTheirDependents(first));
    assert.equal(second[failing], 'failure', failing);
    assert.equal(second.publish, 'skipped', failing);
    assert.deepEqual(names.filter((name) => second[name] === 'success' && first[name] !== 'success'), [], failing);
  }
  // "Re-run all jobs": the gate refuses, so every other job is skipped, whatever the first attempt did. The run is
  // then spent: the gate's success is gone, and no later re-run can reach publish (RELEASING.md says never to do it).
  for (const failing of [[], ['publish'], ['feed']]) {
    const first = play(1, {}, names, failing);
    const second = play(2, first, names);
    assert.deepEqual(second, { ...Object.fromEntries(names.map((name) => [name, 'skipped'])), gate: 'failure' });
    assert.equal(play(3, second, failedAndTheirDependents(second)).publish, 'skipped');
  }
  // The graph itself: every job after attach needs attach, directly or through publish, and no job before the wait
  // needs one of them. So a job after attach never runs unless attach succeeded in this run.
  const reaches = (name, target) => needs(name).includes(target) || needs(name).some((need) => reaches(need, target));
  for (const name of GPUI_SIGN_RERUN_JOBS) assert.ok(reaches(name, 'attach') && !guarded(name), name);
  for (const name of ['gate', ...GPUI_SIGN_FIRST_ATTEMPT_JOBS]) {
    assert.ok(guarded(name), name);
    for (const tail of GPUI_SIGN_RERUN_JOBS) assert.ok(!reaches(name, tail), `${name} needs ${tail}`);
  }
});

test('feed_and_store_submit_still_need_publish_and_carry_no_status_check', () => {
  const { feed, 'store-submit': store } = signJobs();
  assert.deepEqual([feed.needs, feed.if], [['gate', 'publish'], "needs.gate.outputs.dry_run == 'false'"]);
  assert.deepEqual([store.needs, store.if], [['gate', 'build-win', 'publish'], GPUI_SIGN_STORE_SUBMIT_IF]);
  assert.deepEqual([GPUI_SIGN_NEEDS.feed, GPUI_SIGN_NEEDS['store-submit']], [['gate', 'publish'], ['gate', 'build-win', 'publish']]);
  // "publish succeeded" is what means "public": neither job may wait for attach in its place, or beside it alone.
  for (const needs of ['[gate, attach]', '[gate]', '[gate, attach, publish]']) {
    assertReported(gpuiSignProblems(inJob('feed', '    needs: [gate, publish]\n', `    needs: ${needs}\n`)), 'job "feed" must need exactly gate, publish');
  }
  for (const needs of ['[gate, build-win, attach]', '[gate, build-win]', '[gate, build-win, attach, publish]']) {
    assertReported(gpuiSignProblems(inJob('store-submit', '    needs: [gate, build-win, publish]\n', `    needs: ${needs}\n`)), 'job "store-submit" must need exactly gate, build-win, publish');
  }
  // A status check would let either run after a publish that failed, was rejected or never ran. So would losing the if.
  const storeIf = `    if: ${GPUI_SIGN_STORE_SUBMIT_IF}\n`;
  assert.ok(REAL_GPUI_SIGN.includes(storeIf) && REAL_GPUI_SIGN.includes(FEED_IF));
  for (const check of ['!cancelled()', 'always()', '!failure()', 'success() || failure()']) {
    assertReported(gpuiSignProblems(inJob('feed', FEED_IF, `    if: \${{ ${check} && needs.gate.outputs.dry_run == 'false' }}\n`)), 'job "feed" must carry exactly if:');
    assertReported(gpuiSignProblems(inJob('store-submit', storeIf, `    if: \${{ ${check} && ${GPUI_SIGN_STORE_SUBMIT_IF} }}\n`)), 'job "store-submit" must carry exactly if:');
    assertReported(gpuiSignProblems(inJob('publish', '    needs: [gate, attach]\n', `    needs: [gate, attach]\n    if: \${{ ${check} }}\n`)), 'job "publish" must carry no job-level if:');
  }
  assertReported(gpuiSignProblems(inJob('feed', FEED_IF, '')), 'job "feed" must carry exactly if:');
  assertReported(gpuiSignProblems(inJob('store-submit', storeIf, '')), 'job "store-submit" must carry exactly if:');
});

test('feed_checks_the_release_is_public_before_it_pushes', () => {
  assert.deepEqual(checkDesktopGpuiSignWorkflow(REPO_ROOT), []);
  const { feed } = signJobs();
  const names = feed.steps.map((s) => s.name ?? s.uses.split('@')[0]);
  const at = (name) => { assert.ok(names.includes(name), name); return names.indexOf(name); };
  const PUBLIC = 'The release is public';
  const PUSH = 'Push gh-pages with the deploy key (a fast-forward, never --force)';
  assert.ok(at('Fetch the signed feed') < at(PUBLIC) && at(PUBLIC) < at('Check out gh-pages') && at('Check out gh-pages') < at(PUSH));
  const step = feed.steps[at(PUBLIC)];
  assert.equal(step.run, 'test "$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$TAG" --jq .draft)" = false');
  assert.deepEqual([step.env, step.if], [{ GH_TOKEN: '${{ github.token }}' }, undefined]);
  // Its token only reads, so a release still in draft is a 404 to it.
  assert.deepEqual(feed.permissions, { contents: 'read' });
  // The step is gone, comes after the push or the clone, is weakened, or is skipped.
  const text = signStepText('feed', PUBLIC);
  const push = signStepText('feed', PUSH);
  const clone = signStepText('feed', 'Check out gh-pages');
  const before = 'job "feed" must check that the release is public before it clones, commits or pushes gh-pages';
  assertReported(gpuiSignProblems((t) => t.replace(text, '')), before);
  assertReported(gpuiSignProblems((t) => t.replace(text, '').replace(push, push + text)), before);
  assertReported(gpuiSignProblems((t) => t.replace(text, '').replace(clone, clone + text)), before);
  assertReported(gpuiSignProblems(inJob('feed', '--jq .draft)" = false', '--jq .draft)" != true')), 'job "feed"');
  assertReported(gpuiSignProblems(inJob('feed', '--jq .draft)" = false\n', '--jq .draft)" = false || true\n')), '|| true');
  assertReported(gpuiSignProblems(inJob('feed', `      - name: ${PUBLIC}\n`, `      - name: ${PUBLIC}\n        if: needs.gate.outputs.dry_run == 'true'\n`)), before);
  assertReported(gpuiSignProblems(inJob('feed', `      - name: ${PUBLIC}\n        env:\n          GH_TOKEN: \${{ github.token }}\n`, `      - name: ${PUBLIC}\n`)), 'must have exactly env');
  // The script itself: only the API's `false` passes; `true`, a 404 body (what a read token gets for a draft) and nothing fail.
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-public-'));
  const status = (body, exit) => {
    writeFileSync(join(dir, 'gh'), `#!/bin/sh\n[ "$1 $2 $3 $4" = "api repos/o/r/releases/tags/desktop-v0.2.0-alpha.48 --jq .draft" ] || exit 2\nprintf '%s' '${body}'\nexit ${exit}\n`, { mode: 0o755 });
    return spawnSync('/bin/bash', ['--noprofile', '--norc', '-eo', 'pipefail', '-c', step.run], { encoding: 'utf8', env: { PATH: `${dir}:${process.env.PATH}`, GITHUB_REPOSITORY: 'o/r', TAG: 'desktop-v0.2.0-alpha.48' } }).status;
  };
  assert.equal(status('false\n', 0), 0);
  assert.equal(status('true\n', 0), 1);
  assert.equal(status('{"message":"Not Found","status":"404"}', 1), 1);
  assert.equal(status('', 0), 1);
});

test('the_signed_feed_outlives_a_hold', () => {
  const { gate, 'build-mac': mac, 'build-win': win, sign } = signJobs();
  const upload = sign.steps.at(-1);
  assert.ok(upload.uses.startsWith('actions/upload-artifact@'));
  // 30 days, like the MSIX: the only artifacts the jobs after the wait (publish, feed, store-submit) still read.
  assert.deepEqual(upload.with, { name: 'desktop-gpui-signed-feed', path: '${{ runner.temp }}/signed', 'if-no-files-found': 'error', 'retention-days': 30 });
  // The artifacts only the first half reads keep their three days.
  for (const job of [gate, mac, win]) assert.equal(job.steps.at(-1).with['retention-days'], 3);
  const text = '          name: desktop-gpui-signed-feed\n          path: ${{ runner.temp }}/signed\n          if-no-files-found: error\n          retention-days: 30\n';
  const exactly = 'job "sign" must upload the signed feed exactly as';
  for (const days of ['3', '29', '90']) assertReported(gpuiSignProblems(inJob('sign', text, text.replace('retention-days: 30', `retention-days: ${days}`))), exactly);
  assertReported(gpuiSignProblems(inJob('sign', text, text.replace('          retention-days: 30\n', ''))), exactly);
  assertReported(gpuiSignProblems(inJob('sign', text, text.replace('          if-no-files-found: error\n', ''))), exactly);
  assertReported(gpuiSignProblems(inJob('sign', text, text.replace('if-no-files-found: error', 'if-no-files-found: warn'))), exactly);
  assertReported(gpuiSignProblems(inJob('sign', text, text.replace('${{ runner.temp }}/signed', '${{ runner.temp }}/signed/desktop-alpha.json'))), exactly);
  assertReported(gpuiSignProblems(inJob('sign', text, '          name: desktop-gpui-signed-feed-2\n')), 'job "sign"');
});

// The release split (Task 9): Pages from the gh-pages branch, one folder per workflow, and a shared releases feed.
const RELEASES_FEED = '.github/workflows/releases-feed.yml';
const REAL_RELEASES_FEED = readFileSync(join(REPO_ROOT, RELEASES_FEED), 'utf8');
/** Every real workflow under a fresh root, with `edits` ({ file: text => text }) applied; each edit must change its file. */
function workflowsRoot(edits = {}) {
  const root = mkdtempSync(join(TEST_ROOT, 'dilla-pages-'));
  mkdirSync(join(root, '.github', 'workflows'), { recursive: true });
  for (const file of readdirSync(join(REPO_ROOT, '.github', 'workflows'))) {
    const text = readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8');
    const edited = edits[file] ? edits[file](text) : text;
    if (edits[file]) assert.notEqual(edited, text, `the edit of ${file} changed nothing`);
    writeFileSync(join(root, '.github', 'workflows', file), edited);
  }
  for (const file of Object.keys(edits)) if (!existsSync(join(REPO_ROOT, '.github', 'workflows', file))) writeFileSync(join(root, '.github', 'workflows', file), edits[file](''));
  writeFileSync(join(root, '.github', 'github-known-hosts'), readFileSync(join(REPO_ROOT, '.github', 'github-known-hosts'), 'utf8'));
  return root;
}
/** `text` with `env` added to the named step of one job; the step must have no env yet. */
const withStepEnv = (text, job, name, env) => {
  const from = text.indexOf(`\n  ${job}:\n`);
  const at = text.indexOf(`      - name: ${name}\n`, from);
  assert.ok(from >= 0 && at > from, `${job}: ${name}`);
  const end = at + `      - name: ${name}\n`.length;
  return `${text.slice(0, end)}        env:\n          ${env}\n${text.slice(end)}`;
};

// node, bash, cargo and gh all read variables before the pinned line runs, so an env on any step is one the list has.
test('no_step_of_a_job_that_builds_signs_or_publishes_takes_an_env_the_checker_does_not_list', () => {
  let tried = 0;
  for (const [file, check] of [['desktop-sign.yml', checkDesktopGpuiSignWorkflow], ['releases-feed.yml', checkReleasesFeedWorkflow]]) {
    const { jobs } = yaml.load(readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8'));
    for (const [job, { steps }] of Object.entries(jobs)) {
      for (const step of steps.filter((s) => s.name && s.env === undefined)) {
        const root = workflowsRoot({ [file]: (t) => withStepEnv(t, job, step.name, 'NODE_OPTIONS: --require=/tmp/x') });
        assertReported(check(root), `job "${job}"`, `${file}, ${job}: ${step.name}`);
        tried++;
      }
    }
  }
  assert.ok(tried > 25, `only ${tried} steps tried`);
  // A listed step's env is exact: one variable more, or one gone, is reported.
  const sign = (edit) => checkDesktopGpuiSignWorkflow(workflowsRoot({ 'desktop-sign.yml': edit }));
  const attach = '      - name: The draft is still the gated one\n        env:\n';
  assertReported(sign((t) => mustChange(t, attach, `${attach}          BASH_ENV: /tmp/x\n`)), 'step "The draft is still the gated one" must have exactly env');
  assertReported(sign((t) => mustChange(t, /          MSIX_SHA256: .*\n/, '')), 'step "The MSIX is the built one" must have exactly env');
});

test('releases-feed.yml takes no workflow-level defaults', () => {
  const problems = releasesFeedProblems((t) => mustChange(t, 'permissions: {}\n', "permissions: {}\ndefaults:\n  run:\n    shell: sh -c \"true\" {0}\n"));
  assertReported(problems, 'workflow-level defaults:');
});

const releasesFeedProblems = (edit) => checkReleasesFeedWorkflow(workflowsRoot({ 'releases-feed.yml': edit }));
const pagesProblems = (edits) => checkPagesPushes(workflowsRoot(edits));
/** Replaces `from` (which must exist) within the named job of releases-feed.yml only. */
const inFeedJob = (job, from, to) => (t) => {
  const start = t.indexOf(`\n  ${job}:\n`);
  const next = t.slice(start + 1).search(/\n {2}[a-z-]+:\n/);
  const end = next < 0 ? t.length : start + 1 + next;
  const body = t.slice(start, end);
  assert.ok(start >= 0 && body.includes(from), `${job}: ${from}`);
  return t.slice(0, start) + body.replace(from, to) + t.slice(end);
};

test('the real releases feed workflow and every gh-pages push pass, and the CLI runs both checks', () => {
  assert.deepEqual(checkReleasesFeedWorkflow(REPO_ROOT), []);
  assert.deepEqual(checkPagesPushes(REPO_ROOT), []);
  const source = readFileSync(SCRIPT_PATH, 'utf8');
  assert.match(source, /\.\.\.checkReleasesFeedWorkflow\(root\)/);
  assert.match(source, /\.\.\.checkPagesPushes\(root\)/);
  assert.deepEqual(checkReleasesFeedWorkflow(mkdtempSync(join(TEST_ROOT, 'dilla-feed-missing-'))), ['releases-feed.yml: missing']);
});

test('every job that pushes gh-pages is in the pages concurrency group', () => {
  assert.deepEqual(PAGES_PUSHERS, { 'desktop-sign.yml:feed': ['desktop', 'gpui-alpha'], 'releases-feed.yml:pages': ['releases'] });
  for (const [file, job] of [['desktop-sign.yml', 'feed'], ['releases-feed.yml', 'pages']]) {
    const text = readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8');
    const parsed = yaml.load(text).jobs[job];
    assert.deepEqual(parsed.concurrency, { group: 'pages', 'cancel-in-progress': false }, file);
    assert.deepEqual(parsed.permissions, { contents: 'read' }, file);
    // Only the deploy key updates gh-pages: a pushing job holding contents: write is reported.
    assertReported(pagesProblems({ [file]: inJob(job, '    permissions:\n      contents: read\n', '    permissions:\n      contents: write\n') }), `${file}: job "${job}" pushes gh-pages; its permissions must be exactly {"contents":"read"}`);
    assert.equal(parsed.environment, 'desktop-release', file);
    // Security review: no gh-pages push outside the key's protected environment, or in another one.
    assertReported(pagesProblems({ [file]: inJob(job, '    environment: desktop-release\n', '') }), `${file}: job "${job}" pushes gh-pages outside environment: desktop-release`);
    assertReported(pagesProblems({ [file]: inJob(job, '    environment: desktop-release\n', '    environment: github-pages\n') }), `${file}: job "${job}" pushes gh-pages outside environment: desktop-release`);
    const push = parsed.steps.find((s) => s.run === PAGES_PUSH);
    assert.deepEqual(push.env, { GH_PAGES_DEPLOY_KEY: '${{ secrets.GH_PAGES_DEPLOY_KEY }}' }, file);
    assert.equal(push.name, 'Push gh-pages with the deploy key (a fast-forward, never --force)', file);
    assert.ok(parsed.steps.some((s) => s.run === PAGES_CLONE), file);
    // Another group, none, or a cancelling one: reported.
    for (const to of ['      group: feed\n', '      group: pages-2\n']) {
      assertReported(pagesProblems({ [file]: inJob(job, '      group: pages\n', to) }), `${file}: job "${job}" pushes gh-pages outside the pages concurrency group`);
    }
    assertReported(pagesProblems({ [file]: inJob(job, '      cancel-in-progress: false\n', '      cancel-in-progress: true\n') }), `${file}: job "${job}" pushes gh-pages outside the pages concurrency group`);
    assertReported(pagesProblems({ [file]: inJob(job, '    concurrency:\n      group: pages\n      cancel-in-progress: false\n', '') }), `${file}: job "${job}" pushes gh-pages outside the pages concurrency group`);
    // Never --force, never a token in the push, always the clone's directory.
    const target = '          git push git@github.com:dilla-chat/dilla.git HEAD:gh-pages\n';
    for (const run of ['git push --force git@github.com:dilla-chat/dilla.git HEAD:gh-pages', 'git push git@github.com:dilla-chat/dilla.git +HEAD:gh-pages', 'git push -f git@github.com:dilla-chat/dilla.git HEAD:gh-pages', 'git push origin HEAD:gh-pages']) {
      assertReported(pagesProblems({ [file]: inJob(job, target, `          ${run}\n`) }), `${file}: job "${job}" must push once`);
    }
    // The old token push, or the token beside the key, is reported.
    assertReported(pagesProblems({ [file]: inJob(job, '          GH_PAGES_DEPLOY_KEY: ${{ secrets.GH_PAGES_DEPLOY_KEY }}\n', '          GH_PAGES_DEPLOY_KEY: ${{ secrets.GH_PAGES_DEPLOY_KEY }}\n          GH_TOKEN: ${{ github.token }}\n') }), `${file}: job "${job}" must push once`);
    // The key's file: umask 077 under $RUNNER_TEMP, removed when the step ends, pinned host keys.
    for (const line of ['          umask 077\n', '          trap \'rm -f "$key"\' EXIT INT TERM\n', '          set +x\n']) {
      assertReported(pagesProblems({ [file]: inJob(job, line, '') }), `${file}: job "${job}" must push once`);
    }
    assertReported(pagesProblems({ [file]: inJob(job, '          key="$RUNNER_TEMP/gh-pages-deploy-key"\n', '          key="$HOME/.ssh/id_ed25519"\n') }), `${file}: job "${job}" must push once`);
    assertReported(pagesProblems({ [file]: inJob(job, ' -o StrictHostKeyChecking=yes', ' -o StrictHostKeyChecking=no') }), 'switches off SSH host-key checking');
    assertReported(pagesProblems({ [file]: inJob(job, ' -o StrictHostKeyChecking=yes', ' -o StrictHostKeyChecking=accept-new') }), 'switches off SSH host-key checking');
    assertReported(pagesProblems({ [file]: inJob(job, '          umask 077\n', '          umask 077\n          ssh-keyscan github.com >> "$RUNNER_TEMP/hosts"\n') }), 'scans host keys at run time');
  }
  // A job in another workflow that pushes gh-pages, even in the group, owns no folder.
  const rogue = (t) => t.replace('\n  sign:\n', '\n  rogue:\n    runs-on: ubuntu-24.04\n    concurrency:\n      group: pages\n      cancel-in-progress: false\n    permissions:\n      contents: write\n    steps:\n      - run: git push origin HEAD:gh-pages\n  sign:\n');
  assertReported(pagesProblems({ 'desktop-sign.yml': rogue }), 'desktop-sign.yml: job "rogue" pushes or commits gh-pages, but no gh-pages folder is its');
  // No release workflow grants contents: write at workflow level (write-all included); its jobs ask for their own.
  assert.deepEqual(RELEASE_WORKFLOW_FILES, ['server-release.yml', 'desktop-release.yml', 'desktop-sign.yml', 'releases-feed.yml']);
  for (const [file, from] of [['server-release.yml', 'permissions:\n  contents: read\nenv:'], ['desktop-release.yml', 'permissions:\n  contents: read\nenv:'], ['desktop-sign.yml', 'permissions: {}\njobs:'], ['releases-feed.yml', 'permissions: {}\njobs:']]) {
    for (const to of ['permissions:\n  contents: write\n', 'permissions: write-all\n']) {
      assertReported(pagesProblems({ [file]: (t) => t.replace(from, `${to}${from.split('\n').at(-1)}`) }), `${file}: the workflow grants contents: write`);
    }
  }
  // A job that commits a folder it does not own.
  assertReported(pagesProblems({ 'releases-feed.yml': inFeedJob('pages', 'commit "$RUNNER_TEMP/pages" releases ', 'commit "$RUNNER_TEMP/pages" desktop ') }), 'releases-feed.yml: job "pages" commits desktop; it owns exactly releases');
  // The live check after the push.
  assertReported(pagesProblems({ 'releases-feed.yml': inFeedJob('pages', '        run: node scripts/desktop-gpui-pages.mjs verify "$RUNNER_TEMP/pages" releases --watch-desktop\n', '        run: echo skipped\n') }), 'then verify the live site');
  // Fix round 2: the releases job also checks the live desktop feed, which catches a cancelled desktop-sign feed job.
  assertReported(releasesFeedProblems(inFeedJob('pages', 'releases --watch-desktop\n', 'releases\n')), 'job "pages"');
  // No workflow deploys a Pages artifact any more.
  const deploy = (t) => t.replace('      - run: rustup show active-toolchain\n', '      - uses: actions/upload-pages-artifact@fc324d3547104276b827a68afc52ff2a11cc49c9 # v5.0.0\n      - run: rustup show active-toolchain\n');
  assertReported(pagesProblems({ 'desktop-release.yml': deploy }), 'desktop-release.yml: job');
});

test('releases-feed signs on either product\'s release and nothing else holds the key outside desktop-sign\'s sign job', () => {
  assert.deepEqual(METADATA_KEY_HOLDERS, ['desktop-sign.yml:sign', 'releases-feed.yml:sign']);
  const doc = yaml.load(REAL_RELEASES_FEED);
  assert.equal(doc.name, 'releases feed');
  assert.deepEqual(doc.on, { workflow_run: { workflows: ['server release', 'desktop sign'], types: ['completed'] }, workflow_dispatch: null });
  assert.equal(doc.jobs.sign.environment, 'desktop-release');
  // Either product, by name: dropping or renaming one is reported.
  assertReported(releasesFeedProblems((t) => t.replace("workflows: ['server release', 'desktop sign']", "workflows: ['desktop sign']")), 'must run only on workflow_run');
  assertReported(releasesFeedProblems((t) => t.replace("workflows: ['server release', 'desktop sign']", "workflows: ['server release']")), 'must run only on workflow_run');
  assertReported(checkReleasesFeedWorkflow(workflowsRoot({ 'server-release.yml': (t) => t.replace('name: server release\n', 'name: server publish\n') })), 'must run only on workflow_run of ["server publish","desktop sign"]');
  assertReported(releasesFeedProblems((t) => t.replace('  workflow_dispatch:\n', '  workflow_dispatch:\n    inputs:\n      x:\n        type: string\n')), 'plain workflow_dispatch');
  assertReported(releasesFeedProblems((t) => t.replace('  workflow_dispatch:\n', '  workflow_dispatch:\n  push:\n')), 'must run only on workflow_run');
  // Only a successful triggering run, or a dispatch of main's file on main.
  assertReported(releasesFeedProblems((t) => t.replace(" && github.event.workflow_run.conclusion == 'success'", '')), 'job "sign" must carry exactly if:');
  assertReported(releasesFeedProblems((t) => t.replace(" && github.ref == 'refs/heads/main'", '')), 'job "sign" must carry exactly if:');
  assertReported(releasesFeedProblems((t) => t.replace('          test "$GITHUB_WORKFLOW_REF" = "$GITHUB_REPOSITORY/.github/workflows/releases-feed.yml@refs/heads/main"\n', '')), 'job "sign" lost its pinned step');
  // The key: desktop-release, its one signing step, no network in that step.
  assertReported(releasesFeedProblems(inFeedJob('sign', '    environment: desktop-release\n', '')), 'job "sign" must run in environment: desktop-release');
  assertReported(releasesFeedProblems(inFeedJob('sign', '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n', '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n          GH_TOKEN: ${{ github.token }}\n')), 'must have exactly env');
  assertReported(releasesFeedProblems(inFeedJob('pages', '      - name: Commit releases/\n', '      - name: Commit releases/\n        env:\n          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n')), 'names a secret it may not');
  assertReported(releasesFeedProblems(inFeedJob('pages', '      - name: Commit releases/\n', '      - name: Commit releases/\n        env:\n          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n')), 'DESKTOP_METADATA_KEY_A must be named only in desktop-sign.yml:sign and releases-feed.yml:sign');
  assertReported(releasesFeedProblems(inFeedJob('sign', '    permissions:\n      contents: read\n', '    permissions:\n      contents: write\n')), 'job "sign" permissions must be exactly');
  assertReported(releasesFeedProblems(inFeedJob('pages', '    permissions:\n      contents: read\n', '    permissions:\n      contents: read\n      actions: write\n')), 'job "pages" permissions must be exactly');
  assertReported(releasesFeedProblems(inFeedJob('pages', '    permissions:\n      contents: read\n', '    permissions:\n      contents: write\n')), 'job "pages" permissions must be exactly');
  assertReported(releasesFeedProblems((t) => t.replace('permissions: {}\n', 'permissions:\n  contents: read\n')), 'workflow permissions must be exactly {}');
  assertReported(releasesFeedProblems(inFeedJob('pages', '    environment: desktop-release\n', '')), 'job "pages" must run in environment: desktop-release');
  // Nothing else holds the key: not the server release, not desktop-release.yml, not another desktop-sign job.
  const holder = (t) => `${t.trimEnd()}\n  keyholder:\n    runs-on: ubuntu-24.04\n    steps:\n      - env:\n          K: \${{ secrets.DESKTOP_METADATA_KEY_A }}\n        run: 'true'\n`;
  assertReported(checkReleasesFeedWorkflow(workflowsRoot({ 'server-release.yml': holder })), 'found in: desktop-sign.yml:sign, releases-feed.yml:sign, server-release.yml:keyholder');
  assertReported(checkReleasesFeedWorkflow(workflowsRoot({ 'desktop-sign.yml': holder })), 'desktop-sign.yml:keyholder');
  assertReported(checkReleasesFeedWorkflow(workflowsRoot({ 'desktop-release.yml': holder })), 'desktop-release.yml:keyholder');
  // A pinned step of either job dropped is reported.
  for (const [job, pins] of Object.entries(RELEASES_FEED_STEPS)) {
    for (const pin of pins) {
      const needle = pin.replace(/^run: /, '');
      assert.ok(REAL_RELEASES_FEED.includes(needle), `the pin is not in the workflow: ${pin}`);
      const problems = releasesFeedProblems((t) => t.split(needle).join('true'));
      assert.ok(problems.some((p) => p.includes(`job "${job}"`)), `${job}: ${pin}\n${problems.join('\n')}`);
    }
  }
});

test('the gpui-win-package job pins beta.5\'s installer, the uninstall GUID, the static CRT, the order and no secrets', () => {
  for (const [what, from, to, expect] of [
    ['sha', '0cf2c3ad5c94b9cd4aa21956e6d37209dafe06fa525fcd7866240379fadcf1bb', '0'.repeat(64), 'SHA-256'],
    ['guid', 'BETA5_UNINSTALL_GUID: f6db60e4-10df-5b69-9206-408d5f2cebe9', 'BETA5_UNINSTALL_GUID: 00000000-0000-5000-8000-000000000000', 'uninstall GUID'],
    ['crt', 'echo "RUSTFLAGS=-C target-feature=+crt-static" >> "$GITHUB_ENV"\n      # The release\'s', 'echo nothing\n      # The release\'s', 'pinned step'],
    ['build', 'cargo build -p dilla-desktop --release --locked', 'cargo build -p dilla-desktop --release', 'pinned step'],
    ['runner', 'runs-on: windows-latest\n    timeout-minutes: 120  # a cold release', 'runs-on: ubuntu-24.04\n    timeout-minutes: 120  # a cold release', 'windows-latest'],
    ['secret', "      CARGO_INCREMENTAL: '0'\n      BETA5_WIN_SHA256", "      CARGO_INCREMENTAL: '0'\n      X: ${{ secrets.X }}\n      BETA5_WIN_SHA256", 'no secret'],
    ['order', "'/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', \"/LOG=", "'/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', \"/LOGX=", 'in that order'],
  ]) {
    // Mutate inside the gpui-win-package job only: other jobs (gpui-mac-package) share some of these lines.
    const problems = gpuiProblems((text) => {
      const at = text.indexOf('  gpui-win-package:\n');
      assert.ok(at >= 0 && text.indexOf(from, at) >= 0, what);
      return text.slice(0, at) + text.slice(at).replace(from, to);
    });
    assert.ok(problems.some((p) => p.includes('gpui-win-package') && p.includes(expect)), `${what}: ${problems.join('|')}`);
  }
  assert.ok(gpuiProblems((text) => text.replace('  gpui-win-package:\n', '  gpui-win-package-x:\n')).some((p) => p.includes('job is missing')));
});

// Windows Store plan, Task 4: after the Inno smoke, the job packages the MSIX and smokes it (self-signed with a throwaway
// certificate, installed, run through its alias, launched, removed). Mutations stay inside gpui-win-package.
const inWinPackage = (from, to) => (text) => {
  const at = text.indexOf('  gpui-win-package:\n');
  assert.ok(at >= 0 && text.indexOf(from, at) >= 0, from);
  return text.slice(0, at) + text.slice(at).replace(from, to);
};
const MSIX_STEP_TEXT = (name, comment, timeout = '') => `      - name: ${name}\n        shell: ${GPUI_WIN_MSIX_STEPS[name].shell}${comment}\n${timeout}        run: '${GPUI_WIN_MSIX_STEPS[name].run}'\n`;  // quoted: a plain scalar cannot start with &
const MSIX_PACKAGE_STEP = MSIX_STEP_TEXT('Package the MSIX', '');
const MSIX_SMOKE_STEP = MSIX_STEP_TEXT('MSIX smoke', '  # Windows PowerShell 5.1: the Appx, PKI and StartLayout modules load natively', '        timeout-minutes: 15  # every wait in the script is bounded but the Appx cmdlets and Get-StartApps\n');

test('gpui_win_package_builds_and_smokes_the_msix', () => {
  const text = readFileSync(join(REPO_ROOT, GPUI), 'utf8');
  assert.ok(text.includes(MSIX_PACKAGE_STEP + MSIX_SMOKE_STEP), 'the two steps, adjacent, as pinned');
  assert.deepEqual(Object.keys(GPUI_WIN_MSIX_STEPS), ['Package the MSIX', 'MSIX smoke']);
  assert.equal(GPUI_WIN_MSIX_STEPS['Package the MSIX'].shell, 'pwsh');
  assert.equal(GPUI_WIN_MSIX_STEPS['MSIX smoke'].shell, 'powershell');
  assert.equal(GPUI_WIN_MSIX_STEPS['Package the MSIX'].run, '& scripts/desktop-gpui-package-msix.ps1 -Version $env:DILLA_VERSION -Binary target/release/dilla-desktop.exe -OutDir "$env:RUNNER_TEMP\\msix"');
  assert.equal(GPUI_WIN_MSIX_STEPS['MSIX smoke'].run, '& scripts/desktop-gpui-msix-smoke.ps1 -Msix "$env:RUNNER_TEMP\\msix\\dilla-$env:DILLA_VERSION-win-x64.msix" -Version $env:DILLA_VERSION');
  const reported = (change, expect, what) => {
    const problems = gpuiProblems(change);
    assert.ok(problems.some((p) => p.includes('gpui-win-package') && p.includes(expect)), `${what}: ${problems.join('|')}`);
  };
  // A step gone, renamed or running something else.
  reported(inWinPackage(MSIX_PACKAGE_STEP, ''), 'has no step "Package the MSIX"', 'package step removed');
  reported(inWinPackage(MSIX_SMOKE_STEP, ''), 'has no step "MSIX smoke"', 'smoke step removed');
  reported(inWinPackage('- name: MSIX smoke\n', '- name: MSIX check\n'), 'has no step "MSIX smoke"', 'smoke step renamed');
  reported(inWinPackage('desktop-gpui-package-msix.ps1 -Version', 'desktop-gpui-package-win.ps1 -Version'), 'step "Package the MSIX" must run', 'other script');
  reported(inWinPackage('desktop-gpui-msix-smoke.ps1 -Msix', 'desktop-gpui-msix-smoke.ps1 -Skip -Msix'), 'step "MSIX smoke" must run', 'smoke changed');
  reported(inWinPackage('        shell: powershell  # Windows PowerShell 5.1', '        shell: pwsh  # Windows PowerShell 5.1'), 'step "MSIX smoke" must run', 'smoke under pwsh');
  reported(inWinPackage(MSIX_SMOKE_STEP, `${MSIX_SMOKE_STEP}        continue-on-error: true\n`), 'step "MSIX smoke" must fail the job', 'continue-on-error');
  // The smoke's own bound (a hung Appx cmdlet), exactly 15 minutes; the package step has none of its own.
  assert.equal(GPUI_WIN_MSIX_STEPS['MSIX smoke'].timeoutMinutes, 15);
  reported(inWinPackage('        timeout-minutes: 15  # every wait', '        timeout-minutes: 120  # every wait'), 'step "MSIX smoke" must have timeout-minutes: 15', 'timeout raised');
  reported(inWinPackage('        timeout-minutes: 15  # every wait in the script is bounded but the Appx cmdlets and Get-StartApps\n', ''), 'step "MSIX smoke" must have timeout-minutes: 15', 'timeout removed');
  reported(inWinPackage(MSIX_PACKAGE_STEP, MSIX_PACKAGE_STEP.replace('        run:', '        timeout-minutes: 5\n        run:')), 'step "Package the MSIX" has no timeout-minutes', 'package timeout');
  reported(inWinPackage(MSIX_SMOKE_STEP, MSIX_SMOKE_STEP.replace('        shell:', '        if: false\n        shell:')), 'step "MSIX smoke" must fail the job', 'skipped by if');
  // The order: the Inno smoke (its uninstall) first, then the package, then the smoke.
  reported(inWinPackage(MSIX_PACKAGE_STEP + MSIX_SMOKE_STEP, MSIX_SMOKE_STEP + MSIX_PACKAGE_STEP), 'after the Inno smoke, package then smoke', 'smoke before package');
  const early = (t) => inWinPackage('      - name: Silent uninstall leaves no program files\n', `${MSIX_PACKAGE_STEP}${MSIX_SMOKE_STEP}      - name: Silent uninstall leaves no program files\n`)(inWinPackage(MSIX_PACKAGE_STEP + MSIX_SMOKE_STEP, '')(t));
  reported(early, 'after the Inno smoke, package then smoke', 'before the Inno uninstall');
  // The Inno smoke stays (the bridge still uses the installer).
  reported(inWinPackage("'/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', \"/LOG=", "'/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', \"/LOGX="), 'in that order', 'Inno order');
});

test('msix_smoke_names_no_secret', () => {
  for (const step of [MSIX_PACKAGE_STEP, MSIX_SMOKE_STEP]) {
    const name = step.match(/- name: (.+)\n/)[1];
    const withEnv = (env) => inWinPackage(step, step.replace('        shell:', `        env:\n          ${env}\n        shell:`));
    for (const env of ['X: ${{ secrets.X }}', 'MS_STORE_CLIENT_ID: ${{ vars.MS_STORE_CLIENT_ID }}', 'GH_TOKEN: ${{ github.token }}']) {
      const problems = gpuiProblems(withEnv(env));
      assert.ok(problems.some((p) => p.includes('gpui-win-package') && p.includes(`step "${name}" names no secret`)), `${name} ${env}: ${problems.join('|')}`);
    }
    // In the command itself, too.
    const problems = gpuiProblems(inWinPackage(step, step.replace(/'\n$/, " -Token ${{ secrets.T }}'\n")));
    assert.ok(problems.some((p) => p.includes(`step "${name}" names no secret`)), `${name} run: ${problems.join('|')}`);
  }
  // Keyless: no id-token (or any permission) on the job.
  const problems = gpuiProblems(inWinPackage('    runs-on: windows-latest\n', '    runs-on: windows-latest\n    permissions:\n      id-token: write\n'));
  assert.ok(problems.some((p) => p.includes('gpui-win-package') && p.includes('is keyless')), problems.join('|'));
});

// CI speed plan, Task 3: sccache on every Rust CI job, no target/ cache, and no sccache in a release build.
const SCCACHE_FILES = ['desktop-gpui.yml', 'server.yml', 'mobile.yml'];
const RELEASE_BUILD_FILES = ['desktop-release.yml', 'desktop-sign.yml', 'server-release.yml'];
/** The real workflows copied under a fresh root, `edits` ({ file: text => text }) applied. */
function sccacheRoot(edits = {}) {
  const root = mkdtempSync(join(TEST_ROOT, 'sccache-'));
  mkdirSync(join(root, '.github', 'workflows'), { recursive: true });
  for (const file of readdirSync(join(REPO_ROOT, '.github', 'workflows'))) {
    const text = readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8');
    writeFileSync(join(root, '.github', 'workflows', file), edits[file] ? edits[file](text) : text);
  }
  return root;
}
const sccacheProblems = (edits) => checkSccache(sccacheRoot(edits));
const mustChange = (text, from, to) => { const out = text.replace(from, to); assert.notEqual(out, text, `no "${from}" to edit`); return out; };

test('every Rust CI job uses sccache, and no release build does', () => {
  assert.deepEqual(checkSccache(REPO_ROOT), []);
  // The pin is the action, by full commit SHA, in each of the three CI workflows.
  for (const file of SCCACHE_FILES) assert.match(readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8'), /uses: mozilla-actions\/sccache-action@[0-9a-f]{40} # v\d+\.\d+\.\d+\n/, file);
  for (const file of RELEASE_BUILD_FILES) assert.doesNotMatch(readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8'), /sccache|RUSTC_WRAPPER/, file);
  // Removing the action from a job, or adding sccache to a release build, is reported.
  const action = /\n      - name: sccache\n(?:        if: [^\n]+\n)?        uses: mozilla-actions\/sccache-action@[^\n]+\n/;
  assert.ok(sccacheProblems({ 'server.yml': (t) => mustChange(t, action, '\n') }).some((p) => p.includes('server.yml') && p.includes('must run mozilla-actions/sccache-action')));
  assert.ok(sccacheProblems({ 'desktop-gpui.yml': (t) => mustChange(t, action, '\n') }).some((p) => p.includes('desktop-gpui.yml') && p.includes('must run mozilla-actions/sccache-action')));
  assert.ok(sccacheProblems({ 'mobile.yml': (t) => mustChange(t, action, '\n') }).some((p) => p.includes('mobile.yml') && p.includes('"android" must run mozilla-actions/sccache-action')));
  assert.ok(sccacheProblems({ 'mobile.yml': (t) => mustChange(t, '      RUSTC_WRAPPER: sccache\n', '') }).some((p) => p.includes('mobile.yml') && p.includes('"android" must set env RUSTC_WRAPPER')));
  const engineJob = (t) => t.slice(t.indexOf('\n  engine:\n'), t.indexOf('\n  ios:\n'));
  const inEngine = (from, to) => (t) => t.replace(engineJob(t), mustChange(engineJob(t), from, to));
  assert.ok(sccacheProblems({ 'mobile.yml': inEngine(action, '\n') }).some((p) => p.includes('mobile.yml') && p.includes('"engine" must run mozilla-actions/sccache-action')));
  assert.ok(sccacheProblems({ 'mobile.yml': inEngine('      RUSTC_WRAPPER: sccache\n', '') }).some((p) => p.includes('mobile.yml') && p.includes('"engine" must set env RUSTC_WRAPPER')));
  assert.ok(sccacheProblems({ 'mobile.yml': inEngine('        run: sccache --show-stats\n', '        run: echo done\n') }).some((p) => p.includes('"engine" must end with a step')));
  // The iOS job compiles the engine through build-ios.sh: a Rust job like the others, though no cargo stands in it.
  const iosJob = (t) => t.slice(t.indexOf('\n  ios:\n'), t.indexOf('\n  mobile-ok:\n'));
  const inIos = (from, to) => (t) => t.replace(iosJob(t), mustChange(iosJob(t), from, to));
  assert.ok(sccacheProblems({ 'mobile.yml': inIos(action, '\n') }).some((p) => p.includes('"ios" must run mozilla-actions/sccache-action')));
  assert.ok(sccacheProblems({ 'mobile.yml': inIos('      RUSTC_WRAPPER: sccache\n', '') }).some((p) => p.includes('"ios" must set env RUSTC_WRAPPER')));
  assert.ok(sccacheProblems({ 'mobile.yml': inIos('        run: sccache --show-stats\n', '        run: echo done\n') }).some((p) => p.includes('"ios" must end with a step')));
  // SwiftPM's build folders are cached under runner.temp, never in the workspace, where the engine's build folder lies.
  for (const path of ['clients/ios/.build', '${{ github.workspace }}/swiftpm', '${{ env.PHONE_ENGINE_OUT }}']) {
    const problems = sccacheProblems({ 'mobile.yml': inIos('          path: ${{ runner.temp }}/swiftpm\n', `          path: ${path}\n`) });
    assert.ok(problems.some((p) => p.startsWith('mobile.yml: job "ios"') && p.includes('the phone engine\'s build folder')), `${path}: ${problems.join('|')}`);
  }
  assert.ok(sccacheProblems({ 'server.yml': (t) => mustChange(t, 'run: sccache --show-stats', 'run: true') }).some((p) => p.includes('must end with a step `if: always()`')));
  for (const file of RELEASE_BUILD_FILES) {
    const problems = sccacheProblems({ [file]: (t) => `${t}\n# RUSTC_WRAPPER: sccache\n` });
    assert.ok(problems.some((p) => p.startsWith(`${file}: a release build starts clean`)), `${file}: ${problems.join('|')}`);
  }
});

test('no CI job caches target/', () => {
  for (const file of SCCACHE_FILES) assert.doesNotMatch(readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8'), /^ +(?:target|\*\*\/target)\/?$/m, file);
  const registry = '            ~/.cargo/git\n';
  for (const file of SCCACHE_FILES) {
    const problems = sccacheProblems({ [file]: (t) => mustChange(t, registry, `${registry}            target\n`) });
    assert.ok(problems.some((p) => p.startsWith(`${file}: job `) && p.includes('caches target/')), `${file}: ${problems.join('|')}`);
  }
  // The registry and git caches stay.
  for (const file of SCCACHE_FILES) assert.match(readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8'), /~\/\.cargo\/registry\n\s+~\/\.cargo\/git\n/, file);
  // The Windows "saved even when a leg fails" target/ save is gone.
  assert.doesNotMatch(readFileSync(join(REPO_ROOT, '.github', 'workflows', 'desktop-gpui.yml'), 'utf8'), /always\(\) && steps\.cache\.outputs\.cache-hit/);
});

test('no CI cache holds the phone engine\'s build folder', () => {
  const registry = '            ~/.cargo/git\n';
  for (const path of ['target-phone', 'target-phone/libwebrtc', '${{ github.workspace }}/target-phone', '${{ env.CARGO_TARGET_DIR }}/libwebrtc', '${{ env.PHONE_ENGINE_OUT }}', '${{ github.workspace }}', '.', '**']) {
    const problems = sccacheProblems({ 'mobile.yml': (t) => mustChange(t, registry, `${registry}            ${path}\n`) });
    assert.ok(problems.some((p) => p.startsWith('mobile.yml: job "android"') && p.includes('the phone engine\'s build folder')), `${path}: ${problems.join('|')}`);
  }
});

test('a CI cache path that could take in the phone engine\'s build folder or its libwebrtc is refused', () => {
  const registry = '            ~/.cargo/git\n';
  const add = (path) => sccacheProblems({ 'mobile.yml': (t) => mustChange(t, registry, `${registry}            ${path}\n`) });
  for (const path of [
    'target*', 'target-*', '*-phone', './target*', '${{ github.workspace }}/target*', '**/libwebrtc', '${{ github.workspace }}/**/libwebrtc',
    'target-phon?', 'target-[p]hone', '{target-phone,x}', '~/**', '~/work', '~/./work', '/home/runner/work', '~/.cargo/../work', '${{ matrix.dir }}', '${{ runner.temp }}/../work',
    'libwebrtc', '${{ runner.temp }}/libwebrtc',
    // The parent of build-android.sh's default CARGO_TARGET_DIR (~/.cache/dg/target-phone-app).
    '~/.cache', '~/.cache/', '~/.cache/dg', '~/.cache/dg/', '~/.cache/dg/target-phone-app',
  ]) {
    const problems = add(path);
    assert.ok(problems.some((p) => p.startsWith('mobile.yml: job "android"') && p.includes('the phone engine\'s build folder')), `${path}: ${problems.join('|')}`);
  }
  for (const path of ['~/.gradle/caches', '~/.cache/sccache', '${{ runner.temp }}/ucd']) assert.deepEqual(add(path), [], path);
});

test('no workflow sets ENGINE_SIZE_BUDGET: the size checks read the committed budget', () => {
  assert.deepEqual(checkSizeBudgetOverride(REPO_ROOT), []);
  for (const [file, from, to] of [
    ['mobile.yml', "      CARGO_INCREMENTAL: '0'\n", "      CARGO_INCREMENTAL: '0'\n      ENGINE_SIZE_BUDGET: /dev/null\n"],
    ['android-release.yml', '      - run: bash clients/phone-engine/build-android.sh arm64\n', '      - run: echo "ENGINE_SIZE_BUDGET=x" >> "$GITHUB_ENV"\n      - run: bash clients/phone-engine/build-android.sh arm64\n'],
    ['server.yml', 'jobs:\n', 'env:\n  ENGINE_SIZE_BUDGET: x\njobs:\n'],
  ]) {
    const problems = checkSizeBudgetOverride(sccacheRoot({ [file]: (t) => mustChange(t, from, to) }));
    assert.ok(problems.some((p) => p.startsWith(`${file}:`) && p.includes('ENGINE_SIZE_BUDGET')), `${file}: ${problems.join('|')}`);
  }
  const cli = spawnSync(process.execPath, [SCRIPT_PATH, workflowsRoot({ 'mobile.yml': (t) => mustChange(t, "      CARGO_INCREMENTAL: '0'\n", "      CARGO_INCREMENTAL: '0'\n      ENGINE_SIZE_BUDGET: x\n") })], { encoding: 'utf8' });
  assert.match(cli.stderr, /^mobile\.yml:\d+: sets ENGINE_SIZE_BUDGET/m);
});

test('no iPhone build reaches TestFlight without check-release.sh for a phone before it', () => {
  assert.deepEqual(checkIosUploads(REPO_ROOT), []);
  const job = (steps) => `name: testflight\non: workflow_dispatch\npermissions:\n  contents: read\njobs:\n  upload:\n    runs-on: xcode-27\n    steps:\n${steps}`;
  const archive = '      - run: xcodebuild -project clients/ios/App/Dilla.xcodeproj -scheme Dilla -configuration Release archive -archivePath "$RUNNER_TEMP/Dilla.xcarchive"\n';
  const check = '      - run: sh clients/ios/scripts/check-release.sh "$RUNNER_TEMP/release"\n';
  const upload = '      - run: xcrun altool --upload-app -f "$RUNNER_TEMP/Dilla.ipa" -t ios\n';
  const problemsOf = (steps) => checkIosUploads(workflowsRoot({ 'testflight.yml': () => job(steps) }));
  assert.deepEqual(problemsOf(archive + check + upload), [], 'checked, then uploaded');
  for (const [what, steps, needle] of [
    ['no check', archive + upload, 'without running clients/ios/scripts/check-release.sh'],
    ['the check after the upload', archive + upload + check, 'without running clients/ios/scripts/check-release.sh'],
    ['the simulator\'s check, not a phone\'s', archive + check.replace('"\n', '" simulator\n') + upload, 'without running clients/ios/scripts/check-release.sh'],
    ['the check allowed to fail', archive + check.replace('      - run:', '      - continue-on-error: true\n        run:') + upload, 'without running clients/ios/scripts/check-release.sh'],
    ['the check beside another command', archive + check.replace('"\n', '" || true\n') + upload, 'without running clients/ios/scripts/check-release.sh'],
    ['built again after the check', check + archive + upload, 'builds the iPhone app again'],
    ['an upload by an action', archive + '      - uses: apple-actions/upload-testflight-build@0000000000000000000000000000000000000000 # v3\n', 'without running clients/ios/scripts/check-release.sh'],
    ['an upload by fastlane', archive + '      - run: fastlane pilot upload --ipa Dilla.ipa\n', 'without running clients/ios/scripts/check-release.sh'],
    ['an engine without LTO uploaded', '      - run: bash clients/phone-engine/build-ios.sh --no-lto device\n' + archive + check + upload, 'builds the engine without LTO (--no-lto, CI\'s)'],
  ]) assertReported(problemsOf(steps), needle, what);
  const cli = spawnSync(process.execPath, [SCRIPT_PATH, workflowsRoot({ 'testflight.yml': () => job(archive + upload) })], { encoding: 'utf8' });
  assert.match(cli.stderr, /^testflight\.yml: job "upload" uploads the iPhone app/m);
});

test('sccache falls back on cache I/O errors', () => {
  for (const file of SCCACHE_FILES) {
    const text = readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8');
    assert.match(text, /SCCACHE_IGNORE_SERVER_IO_ERROR: '1'/, file);
    const problems = sccacheProblems({ [file]: (t) => t.replaceAll("SCCACHE_IGNORE_SERVER_IO_ERROR: '1'", 'SCCACHE_X: y') });
    assert.ok(problems.some((p) => p.startsWith(`${file}: Rust job`) && p.includes('SCCACHE_IGNORE_SERVER_IO_ERROR')), `${file}: ${problems.join('|')}`);
  }
});

// Run 48794135767: the apt step failed, both sccache steps were skipped, and a `!cancelled()` cargo step then died on
// "could not execute process `sccache ...`" (RUSTC_WRAPPER is job-level), hiding the real failure.
test('a Rust job whose cargo steps run after a failure installs and starts sccache after a failure too', () => {
  const action = '      - name: sccache\n        if: ${{ !cancelled() }}  # the !cancelled() cargo steps below run with RUSTC_WRAPPER=sccache\n';
  const start = `      - name: sccache server, with a local-only fallback\n        if: \${{ !cancelled() }}\n        shell: bash\n        run: ${SCCACHE_START}\n`;
  const gpui = readFileSync(join(REPO_ROOT, '.github', 'workflows', 'desktop-gpui.yml'), 'utf8');
  assert.equal(gpui.split(action).length - 1, 4, 'the four desktop-gpui Rust jobs');
  assert.equal(gpui.split(start).length - 1, 4, 'the four desktop-gpui Rust jobs');
  const noAction = sccacheProblems({ 'desktop-gpui.yml': (t) => mustChange(t, action, '      - name: sccache\n') });
  assert.ok(noAction.some((p) => p.includes('desktop-gpui.yml: Rust job "gpui"') && p.includes('mozilla-actions/sccache-action') && p.includes('if: ${{ !cancelled() }}')), noAction.join('\n'));
  const noStart = sccacheProblems({ 'desktop-gpui.yml': (t) => mustChange(t, start, start.replace('        if: ${{ !cancelled() }}\n', '')) });
  assert.ok(noStart.some((p) => p.includes(`\`${SCCACHE_START}\` step must run with`)), noStart.join('\n'));
  // No start step at all is reported too.
  const gone = sccacheProblems({ 'desktop-gpui.yml': (t) => mustChange(t, start, '') });
  assert.ok(gone.some((p) => p.includes(`\`${SCCACHE_START}\` step must run with`)), gone.join('\n'));
  // A narrower guard (the Linux leg only) is not enough either.
  const narrower = sccacheProblems({ 'desktop-gpui.yml': (t) => mustChange(t, start, start.replace('${{ !cancelled() }}', "runner.os == 'Linux' && !cancelled()")) });
  assert.ok(narrower.some((p) => p.includes(`\`${SCCACHE_START}\` step must run with`)), narrower.join('\n'));
  // server.yml's Rust jobs have no cargo step that runs after a failure, so their plain sccache steps pass.
  assert.ok(!sccacheProblems({}).some((p) => p.startsWith('server.yml')));
});

test('the sccache exemptions are narrow: another always() step, another commit and another action are still reported', () => {
  const stats = '      - name: sccache statistics\n        if: always()\n        run: sccache --show-stats\n';
  const real = (file) => readFileSync(join(REPO_ROOT, '.github', 'workflows', file), 'utf8');
  const problemsOf = (text) => checkServerWorkflow(fixture(text));
  // The statistics step passes the always() ban only as exactly that step; any other run under always() is an escape hatch.
  assert.ok(real('server.yml').includes(stats));
  assert.ok(!problemsOf(REAL_CI).some((p) => p.includes('if: always()')));
  assert.ok(problemsOf(REAL_CI.replace(stats, stats.replace('sccache --show-stats', 'sccache --show-stats && true'))).some((p) => p.includes('forbidden "if: always()"')));
  assert.ok(problemsOf(REAL_CI.replace(stats, '      - name: x\n        if: always()\n        run: echo done\n')).some((p) => p.includes('forbidden "if: always()"')));
  // The action is accepted by its whole name only, and one job cannot use another commit of it than the rest.
  for (const other of ['mozilla-actions/other', 'mozilla-actions/sccache-action-x', 'x/mozilla-actions/sccache-action']) {
    assert.ok(problemsOf(REAL_CI.replace(`${SCCACHE_ACTION}@`, `${other}@`)).some((p) => p.includes(`${other}@`) && p.includes('is not a GitHub-owned action')), other);
  }
  assertReported(pinProblems({ 'server.yml': (t) => t.replace(pin(SCCACHE_ACTION), `${SCCACHE_ACTION}@${'0'.repeat(40)}`) }), `${SCCACHE_ACTION} is pinned to 2 commits`);
});

test('desktop-gpui bounds and retries the Linux dependency install (ci-speed Task 7)', () => {
  assert.deepEqual(gpuiProblems((text) => text).filter((p) => /bounded, retried|ci-apt-install/.test(p)), []);
  const slow = gpuiProblems((text) => text.replaceAll('--attempts 5 --wait 10', '--attempts 6 --wait 60'));
  assert.ok(slow.some((p) => p.includes('a bounded, retried install')), slow.join('\n'));
  const noPattern = gpuiProblems((text) => text.replaceAll("|Unable to fetch'\n          -- bash scripts/ci-apt-install.sh", "'\n          -- bash scripts/ci-apt-install.sh"));
  assert.ok(noPattern.some((p) => p.includes('a bounded, retried install')), noPattern.join('\n'));
  // Run 48794135767: the image's packages.microsoft.com source is dropped before any update.
  const keepsMicrosoft = checkDesktopGpuiWorkflow(releaseRoot({ 'scripts/ci-apt-install.sh': (text) => mustChange(text, GPUI_APT_SCRIPT_LINES[0], 'true') }));
  assert.ok(keepsMicrosoft.some((p) => p.includes('scripts/ci-apt-install.sh must keep this line') && p.includes('ci-apt-sources.sh')), keepsMicrosoft.join('\n'));
  const noTimeout = checkDesktopGpuiWorkflow(releaseRoot({ 'scripts/ci-apt-install.sh': (text) => text.replace('timeout --kill-after=10 "$limit" "$@" || code=$?', '"$@" || code=$?') }));
  assert.ok(noTimeout.some((p) => p.includes('scripts/ci-apt-install.sh must keep this line')), noTimeout.join('\n'));
  // The bound is opt-in and download-only: no env, or a bounded real install, is reported.
  const noEnv = gpuiProblems((text) => text.replaceAll("          DILLA_APT_FETCH_TIMEOUT: '600'\n", '').replaceAll('        env:\n        run: >-', '        run: >-'));
  assert.ok(noEnv.some((p) => p.includes('must set env DILLA_APT_FETCH_TIMEOUT')), noEnv.join('\n'));
  const boundedInstall = checkDesktopGpuiWorkflow(releaseRoot({ 'scripts/ci-apt-install.sh': (text) => text.replace('\nsudo apt-get "${apt_opts[@]}" install -y "$@"\n', '\nbounded install 240 sudo apt-get "${apt_opts[@]}" install -y "$@"\n') }));
  assert.ok(boundedInstall.some((p) => p.includes('scripts/ci-apt-install.sh must keep this line')), boundedInstall.join('\n'));
  const releaseSets = checkDesktopGpuiWorkflow(releaseRoot({ '.github/workflows/desktop-release.yml': (text) => `${text}\n# DILLA_APT_FETCH_TIMEOUT\n` }));
  assert.ok(releaseSets.some((p) => p.includes('must not set DILLA_APT_FETCH_TIMEOUT')), releaseSets.join('\n'));
  assert.doesNotMatch(REAL_GPUI_RELEASE, /DILLA_APT_FETCH_TIMEOUT/);
  assert.doesNotMatch(readFileSync(join(REPO_ROOT, '.github', 'workflows', 'gpui-proofs.yml'), 'utf8'), /DILLA_APT_FETCH_TIMEOUT/);
});

/**
 * Runs scripts/ci-apt-install.sh with a fake `sudo` (logs each apt/dpkg call; the first `--download-only` call crawls) and a
 * logging `timeout` wrapper, optionally through retry-on.mjs with the workflow's own retry pattern.
 */
function runAptScript({ fetchTimeout, viaRetry }) {
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-apt-bound-'));
  const log = join(dir, 'calls.log');
  const state = join(dir, 'crawled');
  writeFileSync(join(dir, 'sudo'), `#!/usr/bin/env bash\necho "sudo $*" >> "${log}"\ncase "$*" in\n  *--download-only*) if [ ! -e "${state}" ]; then touch "${state}"; exec sleep 30; fi ;;\nesac\nexit 0\n`, { mode: 0o755 });
  writeFileSync(join(dir, 'timeout'), `#!/usr/bin/env bash\necho "timeout $*" >> "${log}"\nexec /usr/bin/timeout "$@"\n`, { mode: 0o755 });
  const script = join(REPO_ROOT, 'scripts', 'ci-apt-install.sh');
  const pattern = /--pattern '([^']+)'/.exec(GPUI_APT_STEP_RUN)[1];
  const argv = viaRetry ? [join(REPO_ROOT, 'scripts', 'retry-on.mjs'), '--attempts', '2', '--wait', '0', '--pattern', pattern, '--', 'bash', script, 'somepkg'] : null;
  // An empty sources directory: on a hosted runner the real one lists packages.microsoft.com, which ci-apt-sources.sh
  // would drop through this fake sudo (scripts/ci-apt-install.test.mjs covers the drop).
  mkdirSync(join(dir, 'sources.list.d'));
  const env = { ...process.env, PATH: `${dir}:${process.env.PATH}`, DILLA_APT_SOURCES_DIR: join(dir, 'sources.list.d') };
  delete env.DILLA_APT_FETCH_TIMEOUT;
  if (fetchTimeout) env.DILLA_APT_FETCH_TIMEOUT = fetchTimeout;
  const started = Date.now();
  const r = viaRetry ? spawnSync(process.execPath, argv, { env, encoding: 'utf8' }) : spawnSync('bash', [script, 'somepkg'], { env, encoding: 'utf8' });
  const calls = readFileSync(log, 'utf8').trim().split('\n');
  return { r, calls, ms: Date.now() - started };
}

test('ci-apt-install.sh bounds only the fetch: a crawling download times out, retry-on retries it, the install is never under timeout', () => {
  const { r, calls, ms } = runAptScript({ fetchTimeout: '1', viaRetry: true });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  assert.match(r.stderr + r.stdout, /Unable to fetch: apt-get download did not finish within 1 s/);
  assert.match(r.stderr + r.stdout, /retry-on: attempt 1 of 2 failed/);
  assert.ok(ms < 20000, 'the crawl was cut off at the limit');
  const downloads = calls.filter((c) => c.startsWith('sudo') && c.includes('--download-only'));
  assert.equal(downloads.length, 2, calls.join('\n'));
  // Only update and download run under timeout; the real install (no --download-only) never does, and runs once, last.
  const timed = calls.filter((c) => c.startsWith('timeout '));
  assert.ok(timed.every((c) => /\bupdate$|--download-only/.test(c)), timed.join('\n'));
  assert.equal(calls.filter((c) => c.startsWith('sudo') && / install -y somepkg$/.test(c)).length, 1, calls.join('\n'));
  assert.match(calls.at(-1), /^sudo .* install -y somepkg$/);
});

test('ci-apt-install.sh without DILLA_APT_FETCH_TIMEOUT runs the plain unbounded update and install (release installs)', () => {
  const { r, calls } = runAptScript({ fetchTimeout: undefined, viaRetry: false });
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(calls, ['sudo apt-get update', 'sudo apt-get install -y somepkg']);
});

// Jonas, 2026-12-09: gh-pages is locked to a write deploy key, held only by the two push steps.
test('only the gh-pages push steps name the deploy key, never beside the metadata key, and the host keys are pinned', () => {
  assert.deepEqual(checkDeployKey(REPO_ROOT), []);
  const KEY = '${{ secrets.GH_PAGES_DEPLOY_KEY }}';
  // Another step of a pushing job, another job, job level, workflow level, another workflow: each is reported.
  assertReported(pagesProblems({ 'desktop-sign.yml': inJob('feed', '      - name: Commit desktop/ and gpui-alpha/\n', `      - name: Commit desktop/ and gpui-alpha/\n        env:\n          GH_PAGES_DEPLOY_KEY: ${KEY}\n`) }), 'desktop-sign.yml: job "feed" step "Commit desktop/ and gpui-alpha/" names GH_PAGES_DEPLOY_KEY');
  assertReported(pagesProblems({ 'desktop-sign.yml': inJob('attach', '      - name: First attempt only\n', `      - name: First attempt only\n        env:\n          GH_PAGES_DEPLOY_KEY: ${KEY}\n`) }), 'desktop-sign.yml: job "attach" step "First attempt only" names GH_PAGES_DEPLOY_KEY');
  assertReported(pagesProblems({ 'desktop-sign.yml': inJob('publish', '      - name: Fetch the signed feed\n', `      - name: Fetch the signed feed\n        env:\n          GH_PAGES_DEPLOY_KEY: ${KEY}\n`) }), 'desktop-sign.yml: job "publish" step "Fetch the signed feed" names GH_PAGES_DEPLOY_KEY');
  assertReported(pagesProblems({ 'releases-feed.yml': inFeedJob('pages', '    environment: desktop-release\n', `    environment: desktop-release\n    env:\n      GH_PAGES_DEPLOY_KEY: ${KEY}\n`) }), 'releases-feed.yml: job "pages" names GH_PAGES_DEPLOY_KEY at job level');
  assertReported(pagesProblems({ 'releases-feed.yml': (t) => t.replace('permissions: {}\njobs:', `permissions: {}\nenv:\n  K: ${KEY}\njobs:`) }), 'releases-feed.yml: names GH_PAGES_DEPLOY_KEY at workflow level');
  assertReported(pagesProblems({ 'server-release.yml': (t) => t.replace('\njobs:\n', `\njobs:\n  leak:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: echo hi\n        env:\n          K: ${KEY}\n`) }), 'server-release.yml: job "leak" step "echo hi" names GH_PAGES_DEPLOY_KEY');
  // The push step outside desktop-release is reported here too.
  assertReported(pagesProblems({ 'releases-feed.yml': inFeedJob('pages', '    environment: desktop-release\n', '') }), 'releases-feed.yml: job "pages" step "Push gh-pages with the deploy key (a fast-forward, never --force)" names GH_PAGES_DEPLOY_KEY');
  // Never in the same step as the metadata key.
  assertReported(pagesProblems({ 'desktop-sign.yml': inJob('sign', '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n', `          DESKTOP_METADATA_KEY_A: \${{ secrets.DESKTOP_METADATA_KEY_A }}\n          GH_PAGES_DEPLOY_KEY: ${KEY}\n`) }), 'beside a DESKTOP_METADATA_KEY secret');
  assertReported(gpuiSignProblems(inJob('feed', '          GH_PAGES_DEPLOY_KEY: ${{ secrets.GH_PAGES_DEPLOY_KEY }}\n', '          GH_PAGES_DEPLOY_KEY: ${{ secrets.GH_PAGES_DEPLOY_KEY }}\n          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n')), 'names a secret it may not');
  assertReported(releasesFeedProblems(inFeedJob('pages', '          GH_PAGES_DEPLOY_KEY: ${{ secrets.GH_PAGES_DEPLOY_KEY }}\n', '          GH_PAGES_DEPLOY_KEY: ${{ secrets.GH_PAGES_DEPLOY_KEY }}\n          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n')), 'names a secret it may not');
  // The sign jobs' own checks refuse the deploy key in the signing step.
  assertReported(gpuiSignProblems(inJob('sign', '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n', '          DESKTOP_METADATA_KEY_A: ${{ secrets.DESKTOP_METADATA_KEY_A }}\n          GH_PAGES_DEPLOY_KEY: ${{ secrets.GH_PAGES_DEPLOY_KEY }}\n')), 'names a secret it may not');
  // Anywhere in any workflow: no host-key checks switched off, no run-time key scan.
  for (const run of ['ssh-keyscan github.com', 'ssh -o StrictHostKeyChecking=no git@github.com', 'ssh -o "StrictHostKeyChecking no" x']) {
    assertReported(pagesProblems({ 'server-release.yml': (t) => t.replace('\njobs:\n', `\njobs:\n  scan:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: ${run}\n`) }), 'server-release.yml:');
  }
  // The pinned known_hosts: github.com's published keys, nothing else.
  const root = workflowsRoot();
  writeFileSync(join(root, '.github', 'github-known-hosts'), 'github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA\n');
  assertReported(checkDeployKey(root), '.github/github-known-hosts: must hold exactly');
  rmSync(join(root, '.github', 'github-known-hosts'));
  assertReported(checkDeployKey(root), '.github/github-known-hosts: must hold exactly');
});

test('the pinned github.com host keys have GitHub\'s published SHA256 fingerprints', () => {
  // https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints
  const published = {
    'ssh-ed25519': 'SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU',
    'ecdsa-sha2-nistp256': 'SHA256:p2QAMXNIC1TJYWeIOttrVc98/R1BUFWu3/LiyKgUfQM',
    'ssh-rsa': 'SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s',
  };
  const lines = readFileSync(join(REPO_ROOT, '.github', 'github-known-hosts'), 'utf8').trimEnd().split('\n');
  assert.deepEqual(lines, GITHUB_KNOWN_HOSTS);
  const seen = {};
  for (const line of lines) {
    const [host, type, blob] = line.split(' ');
    assert.equal(host, 'github.com');
    seen[type] = 'SHA256:' + createHash('sha256').update(Buffer.from(blob, 'base64')).digest('base64').replace(/=+$/, '');
  }
  assert.deepEqual(seen, published);
});

// Security re-review of the deploy key: any job in desktop-release receives every secret of that environment.
test('only the listed jobs enter desktop-release, by a literal name, and no workflow reads secrets by expression', () => {
  assert.deepEqual(checkSecretsReach(REPO_ROOT), []);
  assert.deepEqual(DESKTOP_RELEASE_JOBS, ['desktop-sign.yml:build-mac', 'desktop-sign.yml:sign', 'desktop-sign.yml:feed', 'releases-feed.yml:sign', 'releases-feed.yml:pages', 'store-auth-check.yml:check', 'desktop-sign.yml:store-submit', 'store-submit.yml:submit']);
  const reach = (edits) => checkSecretsReach(workflowsRoot(edits));
  const addJob = (job) => (t) => t.replace('\njobs:\n', `\njobs:\n${job}`);
  // Another job entering desktop-release, as a string, as { name }, or in another case.
  for (const env of ['    environment: desktop-release\n', '    environment:\n      name: desktop-release\n', '    environment: Desktop-Release\n']) {
    assertReported(reach({ 'server.yml': addJob(`  leak:\n    runs-on: ubuntu-24.04\n${env}    steps:\n      - run: echo hi\n`) }), 'server.yml: job "leak" enters environment: desktop-release');
  }
  // A listed workflow's unlisted job, too.
  assertReported(reach({ 'desktop-sign.yml': inJob('attach', '    timeout-minutes: 30\n', '    timeout-minutes: 30\n    environment: desktop-release\n') }), 'desktop-sign.yml: job "attach" enters environment: desktop-release');
  assertReported(reach({ 'desktop-sign.yml': inJob('publish', '    environment: desktop-publish\n', '    environment: desktop-release\n') }), 'desktop-sign.yml: job "publish" enters environment: desktop-release');
  // An environment named by an expression, anywhere.
  for (const env of ['    environment: ${{ github.event.inputs.env }}\n', '    environment:\n      name: ${{ vars.ENV }}\n']) {
    assertReported(reach({ 'server.yml': addJob(`  leak:\n    runs-on: ubuntu-24.04\n${env}    steps:\n      - run: echo hi\n`) }), 'server.yml: job "leak" names its environment through an expression');
  }
  // Secrets read without naming them, in any workflow.
  for (const expr of ['${{ toJSON(secrets) }}', "${{ secrets[format('GH_{0}', 'PAGES_DEPLOY_KEY')] }}", '${{ toJson( secrets ) }}', "${{ join(secrets.*, ' ') }}"]) {
    assertReported(reach({ 'server.yml': addJob(`  leak:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: echo "$S"\n        env:\n          S: ${expr}\n`) }), 'server.yml:');
  }
  // pull_request_target in a workflow with a job in an environment; without one it is not this check's.
  assertReported(reach({ 'releases-feed.yml': (t) => t.replace('  workflow_dispatch:\n', '  workflow_dispatch:\n  pull_request_target:\n') }), 'releases-feed.yml: runs on pull_request_target');
  assert.deepEqual(reach({ 'server.yml': (t) => t.replace('  pull_request:\n', '  pull_request:\n  pull_request_target:\n') }).filter((p) => p.includes('pull_request_target')), []);
  // A reusable workflow from another repository is refused; a local one is not this check's concern.
  assertReported(reach({ 'server.yml': addJob('  remote:\n    uses: other/repo/.github/workflows/x.yml@ref\n    secrets: inherit\n') }), 'server.yml: job "remote" calls a reusable workflow that is not a local ./.github/workflows/ file');
  assert.deepEqual(reach({ 'server.yml': addJob('  local:\n    uses: ./.github/workflows/x.yml\n') }).filter((p) => p.includes('reusable workflow')), []);
  // The CLI runs it.
  assert.match(readFileSync(SCRIPT_PATH, 'utf8'), /\.\.\.checkSecretsReach\(root\)/);
});

// Windows Store plan, Task 5: the read-only Store auth proof and who can mint a Store credential (ruling F1).
test('store-auth-check.yml: a dispatch in desktop-release with contents: read and id-token: write, one pinned step', () => {
  assert.deepEqual(checkStoreAuthCheckWorkflow(REPO_ROOT), []);
  const auth = (edit) => checkStoreAuthCheckWorkflow(workflowsRoot({ 'store-auth-check.yml': edit }));
  const sub = (from, to) => (t) => t.replace(from, to);
  assertReported(auth(sub('on: workflow_dispatch\n', 'on:\n  workflow_dispatch:\n  push:\n')), 'must trigger only on workflow_dispatch');
  assertReported(auth(sub('on: workflow_dispatch\n', 'on:\n  workflow_dispatch:\n    inputs:\n      x:\n        type: string\n')), 'must trigger only on workflow_dispatch');
  assertReported(auth(sub('permissions: {}\n', 'permissions: write-all\n')), 'the workflow permissions must be exactly {}');
  assertReported(auth(sub('      contents: read\n      id-token: write\n', '      contents: write\n      id-token: write\n')), 'job "check" permissions must be exactly');
  assertReported(auth(sub('      id-token: write\n', '      id-token: write\n      actions: read\n')), 'job "check" permissions must be exactly');
  assertReported(auth(sub('    environment: desktop-release\n', '')), 'job "check" runs in environment: desktop-release');
  assertReported(auth(sub('    runs-on: ubuntu-latest\n', '    runs-on: windows-latest\n')), 'job "check" runs on ubuntu-latest');
  assertReported(auth(sub('    timeout-minutes: 5\n', '    timeout-minutes: 5\n    env:\n      X: y\n')), 'job "check" has no env');
  assertReported(auth(sub('          persist-credentials: false\n', '          persist-credentials: true\n')), 'the first step checks out only');
  assertReported(auth(sub('            scripts/msstore-auth.mjs\n', '            scripts/\n')), 'the first step checks out only');
  assertReported(auth(sub('          node-version: 24\n', '          node-version: 22\n')), 'the second step is actions/setup-node');
  assertReported(auth(sub('        run: node scripts/msstore-auth.mjs check\n', '        run: node scripts/msstore-auth.mjs check; env\n')), 'the third step, "Check Store auth"');
  assertReported(auth(sub('      - name: Check Store auth\n', '      - name: Check the Store\n')), 'the third step, "Check Store auth"');
  assertReported(auth(sub('          MS_STORE_CLIENT_SECRET: ${{ secrets.MS_STORE_CLIENT_SECRET }}\n', '')), 'the third step, "Check Store auth"');
  assertReported(auth(sub('          MS_STORE_CLIENT_SECRET: ${{ secrets.MS_STORE_CLIENT_SECRET }}\n', '          MS_STORE_CLIENT_SECRET: ${{ secrets.MS_STORE_CLIENT_SECRET }}\n          GH_TOKEN: ${{ github.token }}\n')), 'the third step, "Check Store auth"');
  assertReported(auth(sub('      - name: Check Store auth\n', '      - run: env\n      - name: Check Store auth\n')), 'exactly three steps');
  assertReported(auth(sub('jobs:\n', 'jobs:\n  other:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n')), 'must have exactly one job, check');
  assertReported(pinProblems({ 'store-auth-check.yml': sub(pin('actions/setup-node'), 'actions/setup-node@v7') }), 'actions/setup-node@v7 must be pinned');
  // It is one of the jobs that may enter desktop-release, and the CLI runs both checks.
  assert.ok(DESKTOP_RELEASE_JOBS.includes('store-auth-check.yml:check'));
  assert.match(readFileSync(SCRIPT_PATH, 'utf8'), /\.\.\.checkStoreAuthCheckWorkflow\(root\), \.\.\.checkStoreSubmitWorkflow\(root\), \.\.\.checkStoreCredentialsReach\(root\)/);
});

// The hand-run Store submission of a published desktop release (store-submit.yml).
test('store-submit.yml: a tag dispatch in desktop-release that submits the attested MSIX of the tag\'s desktop-sign run', () => {
  assert.deepEqual(checkStoreSubmitWorkflow(REPO_ROOT), []);
  const submit = (edit) => checkStoreSubmitWorkflow(workflowsRoot({ 'store-submit.yml': edit }));
  const sub = (from, to) => (t) => { assert.ok(t.includes(from), from); return t.replace(from, to); };
  // The trigger and its one input.
  assertReported(submit(sub('on:\n  workflow_dispatch:\n', 'on:\n  push:\n  workflow_dispatch:\n')), 'must trigger only on workflow_dispatch');
  assertReported(submit(sub('        required: true\n', '        required: false\n')), 'must trigger only on workflow_dispatch');
  assertReported(submit(sub('        required: true\n', '        required: true\n      dry:\n        type: boolean\n')), 'must trigger only on workflow_dispatch');
  assertReported(submit(sub("run-name: store submit ${{ inputs.tag }}\n", 'run-name: store submit\n')), 'run-name must be exactly');
  // The input never reaches a run command, nor another step's env.
  assertReported(submit(sub('          test "$GITHUB_REF" = refs/heads/main\n', '          test "$GITHUB_REF" = refs/heads/main\n          echo "${{ inputs.tag }}"\n')), 'interpolates an expression inline');
  assertReported(submit(sub('          RUN_ID: ${{ steps.run.outputs.run }}\n', '          RUN_ID: ${{ steps.run.outputs.run }}\n          T: ${{ inputs.tag }}\n')), 'inputs.tag appears exactly twice');
  assertReported(submit(sub("          re='^desktop-v", "          re='^desktop-(gpui-)?v")), 'the first step, "The tag"');
  // Workflow and job shape.
  assertReported(submit(sub('permissions: {}\n', 'permissions: write-all\n')), 'the workflow permissions must be exactly {}');
  assertReported(submit(sub('      attestations: read\n', '')), 'job "submit" permissions must be exactly');
  assertReported(submit(sub('      contents: read\n', '      contents: write\n')), 'job "submit" permissions must be exactly');
  assertReported(submit(sub('    environment: desktop-release\n', '')), 'job "submit" runs in environment: desktop-release');
  assertReported(submit(sub('    timeout-minutes: 100\n', '    timeout-minutes: 30\n')), 'timeout-minutes: 100');
  assertReported(submit(sub('    timeout-minutes: 100\n', '    timeout-minutes: 100\n    continue-on-error: true\n')), 'job "submit" has no continue-on-error');
  assertReported(submit(sub('jobs:\n', 'jobs:\n  other:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n')), 'must have exactly one job, submit');
  // The run, the artifact and its provenance.
  assertReported(submit(sub('select(.conclusion == "success" and ', 'select(')), '"The tag\'s desktop-sign run"');
  assertReported(submit(sub(' --json isDraft --jq .isDraft)" = false', ' --json isDraft --jq .isDraft)" = true')), '"The tag\'s desktop-sign run"');
  assertReported(submit(sub('          digest-mismatch: error\n', '')), '"Fetch the MSIX" downloads with exactly');
  assertReported(submit(sub('          run-id: ${{ steps.run.outputs.run }}\n', '          run-id: ${{ github.run_id }}\n')), '"Fetch the MSIX" downloads with exactly');
  assertReported(submit(sub(' --source-ref refs/heads/main', '')), '"The MSIX is the one that run built"');
  assertReported(submit(sub('/actions/runs/$RUN_ID/', '/actions/runs/')), '"The MSIX is the one that run built"');
  assertReported(submit(sub('      - name: The MSIX is the one that run built\n', '      - name: The MSIX\n')), 'has exactly the steps');
  // main's sparse checkout, and the one submission step.
  assertReported(submit(sub('            scripts/msstore-submit.mjs\n', '            scripts/\n')), 'it checks out exactly main\'s');
  assertReported(submit(sub("          STORE_LISTED: 'true'\n", '')), 'the last step, "Submit to the Microsoft Store"');
  assertReported(submit(sub('        run: node scripts/msstore-submit.mjs --msix', '        run: env; node scripts/msstore-submit.mjs --msix')), 'the last step, "Submit to the Microsoft Store"');
  assertReported(submit(sub('          GH_TOKEN: ${{ github.token }}\n          RUN_ID:', '          GH_TOKEN: ${{ github.token }}\n          MS_STORE_TENANT_ID: ${{ vars.MS_STORE_TENANT_ID }}\n          RUN_ID:')), 'MS_STORE_* appears only in');
  assertReported(pinProblems({ 'store-submit.yml': sub(pin('actions/download-artifact'), 'actions/download-artifact@v8') }), 'actions/download-artifact@v8 must be pinned');
  assert.deepEqual(STORE_SUBMIT_HAND_ENV, { STORE_LISTED: 'true', MS_STORE_TENANT_ID: '${{ vars.MS_STORE_TENANT_ID }}', MS_STORE_CLIENT_ID: '${{ vars.MS_STORE_CLIENT_ID }}', MS_STORE_PRODUCT_ID: '${{ vars.MS_STORE_PRODUCT_ID }}', MS_STORE_SELLER_ID: '${{ vars.MS_STORE_SELLER_ID }}', MS_STORE_CLIENT_SECRET: '${{ secrets.MS_STORE_CLIENT_SECRET }}' });
  // It may enter desktop-release, and the CLI runs the check.
  assert.ok(DESKTOP_RELEASE_JOBS.includes('store-submit.yml:submit'));
  assert.match(readFileSync(SCRIPT_PATH, 'utf8'), /\.\.\.checkStoreSubmitWorkflow\(root\)/);
});

test('Store credentials: id-token only in the listed jobs, the secret only in one step, the names and the audience pinned', () => {
  assert.deepEqual(checkStoreCredentialsReach(REPO_ROOT), []);
  assert.deepEqual(ID_TOKEN_JOBS, ['desktop-release.yml:build-linux', 'server-release.yml:release', 'desktop-sign.yml:build-mac', 'desktop-sign.yml:build-win', 'desktop-sign.yml:store-submit', 'store-auth-check.yml:check', 'store-submit.yml:submit']);
  assert.deepEqual(STORE_SECRET_STEPS, { 'store-auth-check.yml:check': 'Check Store auth', 'desktop-sign.yml:store-submit': 'Submit to the Microsoft Store', 'store-submit.yml:submit': 'Submit to the Microsoft Store' });
  // Task 5 carry: the two Store jobs REQUIRE id-token: write (ID_TOKEN_REQUIRED_JOBS), not merely may hold it.
  assert.deepEqual(ID_TOKEN_REQUIRED_JOBS, ['desktop-sign.yml:store-submit', 'store-auth-check.yml:check', 'store-submit.yml:submit']);
  assert.deepEqual(MS_STORE_VARS, ['MS_STORE_TENANT_ID', 'MS_STORE_CLIENT_ID', 'MS_STORE_PRODUCT_ID', 'MS_STORE_SELLER_ID']);
  assert.equal(MS_STORE_SECRET, 'MS_STORE_CLIENT_SECRET');
  assert.equal(STORE_OIDC_AUDIENCE, 'api://AzureADTokenExchange');
  const reach = (edits) => checkStoreCredentialsReach(workflowsRoot(edits));
  const addJob = (job) => (t) => t.replace('\njobs:\n', `\njobs:\n${job}`);
  // The attestation jobs keep their id-token (F1): the real tree passes, and removing them from the list is caught.
  assert.deepEqual(reach({}).filter((p) => p.includes('id-token')), []);
  // id-token: write anywhere else: another job, write-all, or the workflow level.
  assertReported(reach({ 'server.yml': addJob('  mint:\n    runs-on: ubuntu-24.04\n    permissions:\n      id-token: write\n    steps:\n      - run: echo hi\n') }), 'server.yml: job "mint" grants id-token: write');
  assertReported(reach({ 'server.yml': addJob('  mint:\n    runs-on: ubuntu-24.04\n    permissions: write-all\n    steps:\n      - run: echo hi\n') }), 'server.yml: job "mint" grants id-token: write');
  assertReported(reach({ 'desktop-sign.yml': inJob('publish', '      contents: write\n', '      contents: write\n      id-token: write\n') }), 'desktop-sign.yml: job "publish" grants id-token: write');
  assertReported(reach({ 'store-auth-check.yml': (t) => t.replace('permissions: {}\n', 'permissions:\n  id-token: write\n') }), 'store-auth-check.yml: the workflow grants id-token: write');
  // The secret in another step, another job, at job or workflow level.
  const secretEnv = '          MS_STORE_CLIENT_SECRET: ${{ secrets.MS_STORE_CLIENT_SECRET }}\n';
  assertReported(reach({ 'store-auth-check.yml': (t) => t.replace('          node-version: 24\n', `          node-version: 24\n        env:\n${secretEnv}`) }), 'step "actions/setup-node');
  assertReported(reach({ 'server.yml': addJob(`  leak:\n    runs-on: ubuntu-24.04\n    steps:\n      - name: Check Store auth\n        run: echo "$S"\n        env:\n${secretEnv}`) }), 'server.yml: job "leak" step "Check Store auth" names MS_STORE_CLIENT_SECRET');
  assertReported(reach({ 'server.yml': addJob(`  leak:\n    runs-on: ubuntu-24.04\n    env:\n      S: \${{ secrets.MS_STORE_CLIENT_SECRET }}\n    steps:\n      - run: echo hi\n`) }), 'server.yml: job "leak" names MS_STORE_CLIENT_SECRET outside a step');
  assertReported(reach({ 'store-auth-check.yml': (t) => t.replace('permissions: {}\n', 'permissions: {}\nenv:\n  S: ${{ secrets.MS_STORE_CLIENT_SECRET }}\n') }), 'store-auth-check.yml: names MS_STORE_CLIENT_SECRET at workflow level');
  // The names: a var read as a secret, the secret read as a var, an unknown name, a renamed env key.
  assertReported(reach({ 'store-auth-check.yml': (t) => t.replace('${{ vars.MS_STORE_TENANT_ID }}', '${{ secrets.MS_STORE_TENANT_ID }}') }), 'MS_STORE_TENANT_ID is read from secrets');
  assertReported(reach({ 'store-auth-check.yml': (t) => t.replace('${{ secrets.MS_STORE_CLIENT_SECRET }}', '${{ vars.MS_STORE_CLIENT_SECRET }}') }), 'MS_STORE_CLIENT_SECRET is read from vars');
  assertReported(reach({ 'store-auth-check.yml': (t) => t.replace('${{ vars.MS_STORE_PRODUCT_ID }}', '${{ vars.MS_STORE_APP_ID }}') }), 'vars.MS_STORE_APP_ID is not a known Store name');
  assertReported(reach({ 'store-auth-check.yml': (t) => t.replace('${{ vars.MS_STORE_PRODUCT_ID }}', '${{ vars.MS_STORE_CLIENT_ID }}') }), 'sets MS_STORE_PRODUCT_ID to something other than ${{ vars.MS_STORE_PRODUCT_ID }}');
  assertReported(reach({ 'store-auth-check.yml': (t) => t.replace('${{ vars.MS_STORE_TENANT_ID }}', "'0b1c2d3e-4f50-4617-8293-a4b5c6d7e8f9'") }), 'sets MS_STORE_TENANT_ID to something other than');
  // Each Store job must hold id-token: write (its OIDC token is what Entra exchanges first).
  assertReported(reach({ 'desktop-sign.yml': inJob('store-submit', '      id-token: write\n', '') }), 'desktop-sign.yml: job "store-submit" must grant id-token: write');
  assertReported(reach({ 'store-auth-check.yml': (t) => t.replace('      id-token: write\n', '') }), 'store-auth-check.yml: job "check" must grant id-token: write');
  assertReported(reach({ 'store-submit.yml': (t) => t.replace('      id-token: write\n', '') }), 'store-submit.yml: job "submit" must grant id-token: write');
  assertReported(reach({ 'store-submit.yml': (t) => t.replace('      - name: Fetch the MSIX\n', `      - name: Fetch the MSIX\n        env:\n${secretEnv}`) }), 'store-submit.yml: job "submit" step "Fetch the MSIX" names MS_STORE_CLIENT_SECRET');
  // store-submit's secret is named only in "Submit to the Microsoft Store".
  assertReported(reach({ 'desktop-sign.yml': inJob('store-submit', '      - name: Fetch the MSIX\n', `      - name: Fetch the MSIX\n        env:\n${secretEnv}`) }), 'desktop-sign.yml: job "store-submit" step "Fetch the MSIX" names MS_STORE_CLIENT_SECRET');
  // The audience the script requests.
  const root = workflowsRoot({});
  mkdirSync(join(root, 'scripts'), { recursive: true });
  assertReported(checkStoreCredentialsReach(root), 'scripts/msstore-auth.mjs: missing');
  writeFileSync(join(root, 'scripts', 'msstore-auth.mjs'), readFileSync(join(REPO_ROOT, 'scripts', 'msstore-auth.mjs'), 'utf8').replace("'api://AzureADTokenExchange'", "'api://other'"));
  assertReported(checkStoreCredentialsReach(root), 'must request the OIDC audience api://AzureADTokenExchange');
});

// android-release.yml: the Android pre-release. The real file passes; each weakening of the key's reach, the split of
// building from signing, the certificate checks or the build's inputs is reported.
const ANDROID = 'android-release.yml';
const androidProblems = (change, other = {}) => checkAndroidReleaseWorkflow(workflowsRoot({ [ANDROID]: change, ...other }));

test('the Android pre-release builds without the key, signs on a runner of its own, and publishes what verifies', () => {
  assert.deepEqual(checkAndroidReleaseWorkflow(REPO_ROOT), []);
  assert.equal(ANDROID_CERT_SHA256, 'E8:5F:D2:36:A2:3D:93:7F:77:48:16:46:7A:A3:D2:49:FE:18:CD:8B:3E:B0:C7:E5:B7:B8:D6:F7:92:D6:47:34'.replaceAll(':', '').toLowerCase());
  const { jobs } = yaml.load(readFileSync(join(REPO_ROOT, '.github', 'workflows', ANDROID), 'utf8'));
  assert.deepEqual(Object.keys(jobs), ['build', 'sign', 'rehearse', 'publish']);
  assert.equal(jobs.sign.environment, 'android-release');
  for (const name of ['build', 'rehearse', 'publish']) assert.equal(jobs[name].environment, undefined, name);
  for (const name of ['sign', 'publish']) assert.equal(jobs[name].env.ANDROID_CERT_SHA256, ANDROID_CERT_SHA256, name);
  const key = '          ANDROID_KEYSTORE_B64: ${{ secrets.ANDROID_KEYSTORE_B64 }}\n';
  const signJob = (text) => text.slice(text.indexOf('\n  sign:\n'), text.indexOf('\n  rehearse:\n'));
  const inSign = (from, to) => (text) => { const job = signJob(text); return text.replace(job, mustChange(job, from, to)); };
  const fetchUnsigned = '      - name: Fetch the unsigned APK\n';
  for (const [what, change, needle] of [
    ['no environment', inSign('    environment: android-release\n', ''), 'job "sign" must run in environment: android-release'],
    ['another environment', inSign('    environment: android-release\n', '    environment: desktop-release\n'), 'job "sign" must run in environment: android-release'],
    ['the key on a dispatch', inSign("    if: github.event_name == 'push'\n", ''), "job \"sign\" must have if: github.event_name == 'push'"],
    ['the build in the environment', (t) => mustChange(t, '  build:\n    runs-on: ubuntu-24.04\n', '  build:\n    runs-on: ubuntu-24.04\n    environment: android-release\n'), 'job "build" must enter no environment'],
    ['a checkout in sign', inSign(fetchUnsigned, `      - uses: ${use('actions/checkout')}\n${fetchUnsigned}`), 'job "sign" uses actions/checkout'],
    ['Gradle in sign', inSign(fetchUnsigned, `      - run: ./gradlew :app:assembleRelease\n${fetchUnsigned}`), 'runs a build tool or a script'],
    ['cargo in sign', inSign(fetchUnsigned, `      - run: cargo build -p phone-engine\n${fetchUnsigned}`), 'runs a build tool or a script'],
    ['the engine script in sign', inSign(fetchUnsigned, `      - run: bash clients/phone-engine/build-android.sh x86_64\n${fetchUnsigned}`), 'runs a build tool or a script'],
    ['a repository script in sign', inSign(fetchUnsigned, `      - run: node scripts/x.mjs\n${fetchUnsigned}`), 'runs a build tool or a script'],
    ['the hash unchecked', inSign('        run: echo "$UNSIGNED  $RUNNER_TEMP/unsigned/app-release-unsigned.apk" | sha256sum -c\n', '        run: "true"\n'), 'job "sign" is missing: run: echo "$UNSIGNED'],
    ['the tools from elsewhere', inSign('      BUILD_TOOLS: /usr/local/lib/android/sdk/build-tools/35.0.0\n', '      BUILD_TOOLS: ./tools\n'), 'job "sign" must call the SDK\'s tools at BUILD_TOOLS'],
    ['another certificate', inSign(`ANDROID_CERT_SHA256: ${ANDROID_CERT_SHA256}`, `ANDROID_CERT_SHA256: ${'0'.repeat(64)}`), 'job "sign" must pin ANDROID_CERT_SHA256'],
    ['no comparison with it', inSign('if [ "$got" != "$ANDROID_CERT_SHA256" ]; then', 'if false; then'), 'job "sign" is missing: if [ "$got" != "$ANDROID_CERT_SHA256" ]; then'],
    ['no verification', inSign('"$BUILD_TOOLS/apksigner" verify --verbose --print-certs --min-sdk-version 24 "$apk" > "$RUNNER_TEMP/verify.txt"', 'true'), 'job "sign" is missing: "$BUILD_TOOLS/apksigner" verify'],
    ['v2 not checked', inSign("grep -qx 'Verified using v2 scheme (APK Signature Scheme v2): true'", 'true'), 'Verified using v2 scheme'],
    ['a second signer allowed', inSign("grep -qx 'Number of signers: 1'", 'true'), 'job "sign" is missing: grep -qx \'Number of signers: 1\''],
    ['the keystore left behind', inSign(`trap 'rm -f "$ks"' EXIT`, 'true'), 'job "sign" is missing: trap'],
    ['v3 off', inSign('--v3-signing-enabled true --v4', '--v3-signing-enabled false --v4'), 'job "sign" is missing: --v1-signing-enabled false'],
    ['a sign job that writes', inSign('    permissions:\n      contents: read\n', '    permissions:\n      contents: write\n'), 'job "sign" must have permissions: contents: read'],
    ['lenient verification', (t) => mustChange(t, ' --dependency-verification strict ', ' --dependency-verification lenient '), 'job "build" is missing: run: ./gradlew'],
    ['the emulator\'s ABI released too', (t) => mustChange(t, 'build-android.sh arm64\n', 'build-android.sh arm64 x86_64\n'), 'job "build" is missing: - run: bash clients/phone-engine/build-android.sh arm64\n'],
    ['both ABIs in the APK', (t) => mustChange(t, ' -PdillaAbis=arm64-v8a :app:assembleRelease', ' :app:assembleRelease'), 'job "build" is missing: run: ./gradlew'],
    ['no APK check', (t) => mustChange(t, 'run: bash scripts/check-android-apk.sh clients/android/app/build/outputs/apk/release/app-release-unsigned.apk arm64-v8a', 'run: "true"'), 'job "build" is missing: run: bash scripts/check-android-apk.sh'],
    ['no debuggable check', (t) => mustChange(t, "if grep -q 'android:debuggable' <<<\"$manifest\"; then", 'if false; then'), 'android:debuggable'],
    ['a tag off main', (t) => mustChange(t, 'git merge-base --is-ancestor "$GITHUB_SHA" origin/main', 'true'), 'git merge-base'],
    ['a dry run with the real key', (t) => mustChange(t, "    if: github.event_name == 'workflow_dispatch'\n", "    if: github.event_name == 'workflow_dispatch'\n    environment: android-release\n"), 'job "rehearse" must enter no environment'],
    ['a dry run that keeps what it signed', (t) => mustChange(t, '          echo "the dry run signs and verifies; nothing signed is kept"\n', `          echo "the dry run signs and verifies; nothing signed is kept"\n      - uses: ${use('actions/upload-artifact')}\n        with:\n          name: rehearsed\n          path: \${{ runner.temp }}/signed.apk\n          if-no-files-found: error\n`), 'job "rehearse" uploads'],
    ['a dry run that compares with nothing', (t) => mustChange(t, 'if [ "$got" != "$want" ]; then', 'if false; then'), 'job "rehearse" is missing: if [ "$got" != "$want" ]; then'],
    ['a dry run that publishes', (t) => mustChange(t, "    needs: [build, sign]\n    if: github.event_name == 'push'\n", '    needs: [build, sign]\n'), "job \"publish\" must have if: github.event_name == 'push'"],
    ['a publish job in the environment', (t) => mustChange(t, '    needs: [build, sign]\n', '    needs: [build, sign]\n    environment: android-release\n'), 'job "publish" must enter no environment'],
    ['a publish that skips its check', (t) => mustChange(t, '      - name: The APK is signed by the release certificate, once more\n', '      - name: unchecked\n        if: false\n'), 'job "publish" step "unchecked" has an if:'],
    ['a publish that trusts the sums', (t) => mustChange(t, '          if [ "$got" != "$ANDROID_CERT_SHA256" ]; then echo "::error::the APK is not signed by the release certificate"; exit 1; fi\n      # One command', '      # One command'), 'job "publish" is missing: if [ "$got" != "$ANDROID_CERT_SHA256" ]; then'],
    ['a release that is the latest', (t) => mustChange(t, ' --latest=false', ''), 'job "publish" is missing: gh release create'],
    ['a cache', (t) => mustChange(t, '      - run: rustup target add', `      - uses: ${use('actions/cache')}\n        with:\n          path: ~/.gradle/caches\n          key: x\n      - run: rustup target add`), 'a build cache in the release workflow'],
    ['a third-party action', (t) => mustChange(t, '      - run: rustup target add', '      - uses: gradle/actions/setup-gradle@0000000000000000000000000000000000000000 # v5\n      - run: rustup target add'), 'is not a GitHub-owned action'],
    ['a pull request trigger', (t) => mustChange(t, '  workflow_dispatch:\n', '  pull_request:\n  workflow_dispatch:\n'), "must run on a push of tags 'android-v*'"],
    ['the key in another step', inSign('      - name: SHA256SUMS\n        env:\n', `      - name: SHA256SUMS\n        env:\n${key}`), 'step "SHA256SUMS" names the Android release key'],
    ['the key in the build', (t) => mustChange(t, '          CODE: ${{ steps.version.outputs.code }}\n', `          CODE: \${{ steps.version.outputs.code }}\n${key}`), 'job "build" names a secret'],
    ['the key in the publish job', (t) => mustChange(t, '          GH_TOKEN: ${{ github.token }}\n', `          GH_TOKEN: \${{ github.token }}\n${key}`), 'job "publish" names a secret'],
    ['the key at job level', inSign('      BUILD_TOOLS:', '      ANDROID_KEY_ALIAS: ${{ secrets.ANDROID_KEY_ALIAS }}\n      BUILD_TOOLS:'), 'job "sign" names the Android release key outside a step'],
  ]) assertReported(androidProblems(change), needle, what);
  // Another workflow never names the key.
  const elsewhere = { 'mobile.yml': (text) => mustChange(text, '        working-directory: clients/android\n', `        working-directory: clients/android\n        env:\n          ANDROID_KEYSTORE_PASSWORD: \${{ secrets.ANDROID_KEYSTORE_PASSWORD }}\n`) };
  assertReported(checkAndroidReleaseWorkflow(workflowsRoot(elsewhere)), 'mobile.yml: job "android" step', 'the key in the CI workflow');
  // Pinned like every action, and no sccache in a release build.
  assertReported(checkActionPins(workflowsRoot({ [ANDROID]: (text) => mustChange(text, 'actions/setup-java@d1374f8ac74474200d16ef8ecee22c7ae7a51880 # v6.3.0', 'actions/setup-java@v6') })), 'actions/setup-java@v6 must be pinned', 'an action by tag');
  assertReported(checkSccache(workflowsRoot({ [ANDROID]: (text) => mustChange(text, "      CARGO_INCREMENTAL: '0'\n", "      CARGO_INCREMENTAL: '0'\n      RUSTC_WRAPPER: sccache\n") })), 'android-release.yml: a release build starts clean', 'sccache');
});
