import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import * as yaml from 'js-yaml';

// rust-toolchain-bump.yml runs as GITHUB_TOKEN. That may create no branch ("branches: only people create and update",
// RELEASING.md) and open no pull request (a repository setting), so its old form failed on the first new Rust release
// (runs 51780054547 to 52306713978, 1.101.0). It keeps one issue instead. The step runs here as the runner runs it.
const workflow = yaml.load(readFileSync(fileURLToPath(new URL('../.github/workflows/rust-toolchain-bump.yml', import.meta.url)), 'utf8'));
const step = workflow.jobs.bump.steps.at(-1);

/** Runs the step with `stable` as Rust's newest release, `channel` as ours and `issues` as the open ones; returns its gh calls. */
function bump({ stable = '1.101.0', channel = '1.100.1', issues = [], manifest, ghFails = false } = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'dilla-toolchain-'));
  try {
    writeFileSync(join(dir, 'rust-toolchain.toml'), `[toolchain]\nchannel = "${channel}"\nprofile = "minimal"\n`);
    writeFileSync(join(dir, 'manifest'), manifest ?? `manifest-version = "2"\n[pkg.cargo]\nversion = "0.9.9 (x)"\n[pkg.rust]\nversion = "${stable} (4fe83d837 2026-12-22)"\n`);
    writeFileSync(join(dir, 'issues'), JSON.stringify(issues));
    writeFileSync(join(dir, 'curl'), '#!/bin/bash\nwhile [ $# -gt 0 ]; do if [ "$1" = -o ]; then cp "$FAKE/manifest" "$2"; fi; shift; done\n', { mode: 0o755 });
    writeFileSync(join(dir, 'gh'), `#!/bin/bash\nprintf '%s\\0' "$@" >> "$FAKE/calls"; printf '\\n' >> "$FAKE/calls"\n${ghFails ? 'echo "gh: Forbidden (HTTP 403)" >&2; exit 1' : 'if [ "$1" = api ]; then cat "$FAKE/issues"; fi'}\n`, { mode: 0o755 });
    writeFileSync(join(dir, 'calls'), '');
    const ran = spawnSync('bash', ['--noprofile', '--norc', '-e', '-c', step.run], { cwd: dir, encoding: 'utf8', timeout: 20000, env: { PATH: `${dir}:${process.env.PATH}`, FAKE: dir, RUNNER_TEMP: dir, GH_TOKEN: 't', GITHUB_REPOSITORY: 'o/r' } });
    const calls = readFileSync(join(dir, 'calls'), 'utf8').split('\0\n').filter(Boolean).map((line) => line.split('\0'));
    return { ...ran, calls, writes: calls.filter((c) => c[0] !== 'api') };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
const issue = (over = {}) => ({ number: 7, title: 'deps: Rust toolchain 1.101.0', user: { login: 'github-actions[bot]' }, ...over });

test('a_new_rust_release_opens_one_issue_that_says_what_to_change', () => {
  const r = bump();
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.writes.length, 1);
  const [args] = r.writes;
  assert.deepEqual(args.slice(0, 6), ['issue', 'create', '--title', 'deps: Rust toolchain 1.101.0', '--label', 'dependencies']);
  const body = args[args.indexOf('--body') + 1];
  assert.match(body, /1\.101\.0/);
  assert.match(body, /1\.100\.1/);
  assert.match(body, /rust-toolchain\.toml/);
  assert.match(body, /CONTRIBUTING\.md/);
});

test('an_open_issue_is_kept_or_moved_to_the_newer_release', () => {
  assert.deepEqual(bump({ issues: [issue()] }).writes, []);
  const moved = bump({ stable: '1.101.1', issues: [issue()] });
  assert.equal(moved.status, 0, moved.stderr);
  assert.equal(moved.writes.length, 1);
  assert.deepEqual(moved.writes[0].slice(0, 5), ['issue', 'edit', '7', '--title', 'deps: Rust toolchain 1.101.1']);
});

test('only_the_workflows_own_issue_counts', () => {
  // Somebody else's issue or a pull request with the title neither hides the news nor is edited or closed.
  const others = [issue({ user: { login: 'someone' } }), issue({ pull_request: {} }), issue({ title: 'deps: something else' })];
  assert.deepEqual(bump({ issues: others }).writes.map((c) => c.slice(0, 2)), [['issue', 'create']]);
  assert.deepEqual(bump({ channel: '1.101.0', issues: others }).writes, []);
});

test('once_the_channel_is_current_the_issue_is_closed', () => {
  assert.deepEqual(bump({ channel: '1.101.0' }).writes, []);
  const r = bump({ channel: '1.101.0', issues: [issue()] });
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(r.writes.map((c) => c.slice(0, 3)), [['issue', 'close', '7']]);
  // A channel ahead of stable is not a reason to go back.
  assert.deepEqual(bump({ channel: '1.102.0' }).writes, []);
});

test('what_cannot_be_read_fails_and_writes_nothing', () => {
  for (const options of [{ manifest: 'gone' }, { stable: 'nightly' }, { channel: 'stable' }, { ghFails: true }]) {
    const r = bump(options);
    assert.notEqual(r.status, 0, JSON.stringify(options));
    assert.deepEqual(r.writes, [], JSON.stringify(options));
  }
});

test('it_can_write_issues_only_and_checks_out_main_without_credentials', () => {
  assert.deepEqual(workflow.permissions, { contents: 'read', issues: 'write' });
  const { bump: job } = workflow.jobs;
  assert.deepEqual(Object.keys(workflow.jobs), ['bump']);
  assert.equal(job.permissions, undefined);
  assert.equal(job.if, "github.ref == 'refs/heads/main'");
  assert.deepEqual(job.steps[0].with, { ref: 'main', 'persist-credentials': false });
  assert.deepEqual(step.env, { GH_TOKEN: '${{ github.token }}' });
  assert.doesNotMatch(step.run, /\$\{\{|git\/refs|contents\/|gh pr /);
});
