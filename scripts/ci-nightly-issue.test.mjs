import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { conclusionOf, main, report, resultsOfNeeds, ISSUE_TITLE, ISSUE_LABEL, PASSING_RESULTS, UsageError } from './ci-nightly-issue.mjs';

const yaml = createRequire(import.meta.url)('js-yaml');

const RUN = 'https://github.com/o/r/actions/runs/42';
const json = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

/** A fake GitHub: `issues` is what the list call returns; every call is recorded. */
function fake({ issues = [], labelStatus = 201 } = {}) {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    const u = new URL(url);
    const method = init.method ?? 'GET';
    const body = init.body ? JSON.parse(init.body) : undefined;
    calls.push({ method, path: u.pathname, query: u.searchParams, body, auth: init.headers?.Authorization });
    if (method === 'GET' && u.pathname === '/repos/o/r/issues') return json(issues);
    if (method === 'POST' && u.pathname === '/repos/o/r/labels') return json({}, labelStatus);
    return json({}, 201);
  };
  return { calls, fetchImpl };
}
const run = (conclusion, f) => report({ conclusion, runUrl: RUN, token: 't0k', repo: 'o/r', fetchImpl: f.fetchImpl });
const open = [{ number: 7, title: ISSUE_TITLE }];

test('aRedNightlyOpensTheIssue', async () => {
  const f = fake();
  assert.equal(await run('failure', f), 'opened');
  const list = f.calls[0];
  assert.equal(list.method, 'GET');
  assert.equal(list.query.get('labels'), ISSUE_LABEL);
  assert.equal(list.query.get('state'), 'open');
  assert.equal(list.auth, 'Bearer t0k');
  const label = f.calls.find((c) => c.path === '/repos/o/r/labels');
  assert.equal(label.method, 'POST');
  assert.equal(label.body.name, 'ci-nightly');
  const create = f.calls.find((c) => c.path === '/repos/o/r/issues' && c.method === 'POST');
  assert.equal(create.body.title, 'nightly desktop-gpui red');
  assert.deepEqual(create.body.labels, ['ci-nightly']);
  assert.ok(create.body.body.includes(RUN));
  assert.ok(f.calls.indexOf(label) < f.calls.indexOf(create), 'label first');
});

test('aRedNightlyToleratesAnExistingLabel', async () => {
  const f = fake({ labelStatus: 422 });
  assert.equal(await run('cancelled', f), 'opened');
});

test('aSecondRedNightlyComments', async () => {
  const f = fake({ issues: [{ number: 3, title: 'other' }, ...open] });
  assert.equal(await run('failure', f), 'commented');
  assert.equal(f.calls.length, 2);
  assert.equal(f.calls[1].method, 'POST');
  assert.equal(f.calls[1].path, '/repos/o/r/issues/7/comments');
  assert.ok(f.calls[1].body.body.includes(RUN));
});

test('aGreenNightlyClosesIt', async () => {
  const f = fake({ issues: open });
  assert.equal(await run('success', f), 'closed');
  assert.equal(f.calls[1].path, '/repos/o/r/issues/7/comments');
  assert.ok(f.calls[1].body.body.includes(RUN));
  assert.equal(f.calls[2].method, 'PATCH');
  assert.equal(f.calls[2].path, '/repos/o/r/issues/7');
  assert.deepEqual(f.calls[2].body, { state: 'closed', state_reason: 'completed' });
});

test('aGreenNightlyWithNoIssueDoesNothing', async () => {
  const f = fake();
  assert.equal(await run('success', f), 'none');
  assert.equal(f.calls.length, 1);
  assert.equal(f.calls[0].method, 'GET');
});

test('pull requests in the issue list are ignored', async () => {
  const f = fake({ issues: [{ number: 9, title: ISSUE_TITLE, pull_request: {} }] });
  assert.equal(await run('success', f), 'none');
});

test('an API failure is an error', async () => {
  await assert.rejects(report({ conclusion: 'failure', runUrl: RUN, token: 't', repo: 'o/r', fetchImpl: async () => json({}, 403) }), /403/);
});

test('conclusionOf: any failure or cancelled is failure, a skipped job beside a success is fine, nothing but skipped is not green', () => {
  assert.equal(conclusionOf(['success', 'skipped', 'success']), 'success');
  assert.equal(conclusionOf(['success', 'failure']), 'failure');
  assert.equal(conclusionOf(['cancelled', 'success']), 'failure');
  assert.equal(conclusionOf(['skipped']), 'failure');
  assert.equal(conclusionOf(['skipped', 'skipped']), 'failure');
  assert.equal(conclusionOf([]), 'failure');
});

// Nightly run 51562972317: a job that never got a runner reported the result `abandoned`, a word GitHub's documentation
// of `needs.<job>.result` does not list (success, failure, cancelled, skipped). Both attempts' report steps logged these
// NEEDS_RESULTS, the run counted as green and no issue was opened.
test('an_abandoned_job_makes_the_nightly_red', () => {
  assert.equal(conclusionOf(['success', 'abandoned', 'success']), 'failure');
  assert.equal(conclusionOf('success success success abandoned success abandoned success success'.split(' ')), 'failure', 'attempt 1 of the run');
  assert.equal(conclusionOf('success success success abandoned success success success success'.split(' ')), 'failure', 'attempt 2 of the run');
  assert.equal(conclusionOf(['abandoned']), 'failure');
});

// An allowlist: a result this script has never seen is red, and so is an empty one.
test('an_unknown_result_makes_the_nightly_red', () => {
  assert.equal(conclusionOf(['success', 'neutral']), 'failure');
  assert.equal(conclusionOf(['success', '']), 'failure');
  for (const result of ['timed_out', 'action_required', 'Success', 'SKIPPED', ' success', 'success ', undefined, null]) {
    assert.equal(conclusionOf(['success', result]), 'failure', JSON.stringify(result));
  }
  assert.deepEqual(PASSING_RESULTS, ['success', 'skipped'], 'the two results a needed job may end with');
});

test('a_run_of_skipped_and_successful_jobs_is_green', () => {
  assert.equal(conclusionOf(['success', 'skipped', 'skipped']), 'success');
  assert.equal(conclusionOf(['skipped', 'success']), 'success');
  assert.equal(conclusionOf(['success']), 'success');
  // A run where nothing succeeded proved nothing.
  assert.equal(conclusionOf(['skipped', 'skipped', 'skipped']), 'failure');
});

const ENV = { GH_TOKEN: 't0k', GITHUB_REPOSITORY: 'o/r' };
/** `toJSON(needs)` for jobs that ended with these results. */
const needsJson = (results) => JSON.stringify(Object.fromEntries(results.map((result, i) => [`job-${i}`, { result, outputs: {} }])), null, 2);
/** What the nightly does for these needs, from the command line: 'none' is a green run with no issue, 'opened' a red one. */
const fromCommandLine = (needs) => main(['--needs', needs, '--', RUN], ENV, fake().fetchImpl);

// The report step passed `join(needs.*.result, ' ')` unquoted, so the shell dropped an empty result before conclusionOf
// saw it: `success  success` arrived as two results and counted as green. It now passes the whole needs context, as the
// ok jobs read it, in one argument.
test('an_empty_result_on_the_command_line_makes_the_nightly_red', async () => {
  assert.equal(await fromCommandLine(needsJson(['success', 'skipped', 'success'])), 'none', 'the control: a green run');
  assert.equal(await fromCommandLine(needsJson(['success', '', 'success'])), 'opened');
  assert.equal(await fromCommandLine(needsJson(['success', 'abandoned'])), 'opened');
  assert.deepEqual(resultsOfNeeds(needsJson(['success', '', 'skipped'])), ['success', '', 'skipped']);
  // A need with no result, and text that is not the needs: what cannot be read is not green.
  for (const needs of ['', 'null', 'not json', '[]', '"success"', '{"changes":{"result":"success"}', '{"changes":{}}', '{"changes":null}', '{"changes":"success"}', '{}', '[{"result":"success"}]']) {
    assert.equal(conclusionOf(resultsOfNeeds(needs)), 'failure', JSON.stringify(needs));
    assert.equal(await fromCommandLine(needs), 'opened', JSON.stringify(needs));
  }
  // A list of words is no way in any more, and neither is a needs context with no run to link.
  await assert.rejects(main(['--needs', 'success', 'success', '--', RUN], ENV, fake().fetchImpl), UsageError);
  await assert.rejects(main(['--needs', needsJson(['success'])], ENV, fake().fetchImpl), UsageError);
  // The form that names the conclusion is as it was.
  assert.equal(await main(['failure', RUN], ENV, fake().fetchImpl), 'opened');
  assert.equal(await main(['success', RUN], ENV, fake().fetchImpl), 'none');
  await assert.rejects(main(['success', RUN], {}, fake().fetchImpl), UsageError);

  // The workflow's own step, run as the runner runs it (no `shell:`, so `bash -e`) with a `node` that records its
  // arguments: the needs arrive whole, the empty result with them, and the nightly is red.
  const workflow = fileURLToPath(new URL('../.github/workflows/desktop-gpui.yml', import.meta.url));
  const step = yaml.load(readFileSync(workflow, 'utf8')).jobs['nightly-report'].steps.at(-1);
  assert.equal(step.shell, undefined);
  assert.deepEqual(Object.keys(step.env), ['GH_TOKEN', 'NEEDS', 'RUN_URL']);
  assert.equal(step.env.NEEDS, '${{ toJSON(needs) }}');
  const dir = mkdtempSync(join(tmpdir(), 'dilla-nightly-'));
  try {
    writeFileSync(join(dir, 'node'), '#!/bin/sh\nprintf \'%s\\0\' "$@" > "$ARGS_FILE"\n', { mode: 0o755 });
    const needs = needsJson(['success', '', 'success']);
    const ran = spawnSync('bash', ['--noprofile', '--norc', '-e', '-c', step.run], { encoding: 'utf8', env: { PATH: `${dir}:${process.env.PATH}`, ARGS_FILE: join(dir, 'args'), GH_TOKEN: ENV.GH_TOKEN, NEEDS: needs, RUN_URL: RUN } });
    assert.equal(ran.status, 0, ran.stderr);
    const args = readFileSync(join(dir, 'args'), 'utf8').split('\0').slice(0, -1);
    assert.deepEqual(args, ['scripts/ci-nightly-issue.mjs', '--needs', needs, '--', RUN]);
    assert.equal(await main(args.slice(1), ENV, fake().fetchImpl), 'opened');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

// A nightly that is red only because GitHub gave a job no runner: ci-rerun-starved.yml re-runs it by itself, so its issue
// is opened once and then left alone until that has given up.
/** GitHub for a starved nightly: the issue calls of `fake`, and the reads that decide whether a re-run follows. */
function starvedNightly({ issues = [], attempt = 1, jobs, api = 200 } = {}) {
  const f = fake({ issues });
  const nightly = {
    id: 42, workflow_id: 5, run_attempt: attempt, event: 'schedule', display_title: 'desktop-gpui [nightly]', head_branch: 'main', head_sha: 'a'.repeat(40),
    created_at: new Date(Date.now() - 3600000).toISOString(), repository: { full_name: 'o/r' }, head_repository: { full_name: 'o/r' },
  };
  const ended = (name, conclusion, runner_name = 'r') => ({ id: 1, name, status: 'completed', conclusion, runner_name, steps: [] });
  const list = jobs ?? [ended('gpui', 'success'), ended('gpui-mac-package', 'cancelled', null), ended('desktop-gpui-ok', 'failure')];
  const fetchImpl = async (url, init) => {
    const p = new URL(url).pathname;
    if (!p.startsWith('/repos/o/r/actions/')) return f.fetchImpl(url, init);
    assert.equal(init.method, 'GET');
    if (api !== 200) return json({}, api);
    if (p === '/repos/o/r/actions/runs/42') return json(nightly);
    if (p === `/repos/o/r/actions/runs/42/attempts/${attempt}/jobs`) return json({ jobs: [...list, { id: 2, name: 'nightly-report', status: 'in_progress', conclusion: null, runner_name: 'r', steps: [] }] });
    if (p === '/repos/o/r/actions/workflows/5/runs') return json({ workflow_runs: [nightly] });
    return json({}, 404);
  };
  const env = { ...ENV, GITHUB_RUN_ID: '42', GITHUB_RUN_ATTEMPT: String(attempt) };
  return { calls: f.calls, go: (results = ['success', 'abandoned', 'failure']) => main(['--needs', needsJson(results), '--', RUN], env, fetchImpl) };
}
const writes = (f) => f.calls.filter((c) => c.method !== 'GET');

test('a_starved_nightly_opens_the_issue_once_and_then_adds_nothing_while_it_is_rerun', async () => {
  const first = starvedNightly();
  assert.equal(await first.go(), 'opened');
  const body = writes(first).at(-1).body.body;
  assert.ok(body.includes(RUN));
  assert.match(body, /up to attempt 40 and within 24 hours/);
  assert.match(body, /closes itself when a nightly goes green/);
  for (const attempt of [2, 12, 39]) {
    const f = starvedNightly({ issues: open, attempt });
    assert.equal(await f.go(), 'quiet', `attempt ${attempt}`);
    assert.deepEqual(writes(f), []);
  }
});

test('the_issue_says_when_the_reruns_have_ended', async () => {
  const f = starvedNightly({ issues: open, attempt: 40 });
  assert.equal(await f.go(), 'commented');
  assert.equal(writes(f).length, 1);
  assert.equal(writes(f)[0].path, '/repos/o/r/issues/7/comments');
  assert.match(writes(f)[0].body.body, /has given up on .*runs\/42: attempt 40 is the last one\. .*gh run rerun 42 --failed/);
  // With no issue open (somebody closed it) the new one says so too.
  const alone = starvedNightly({ attempt: 40 });
  assert.equal(await alone.go(), 'opened');
  assert.match(writes(alone).at(-1).body.body, /has given up/);
});

test('a_real_failure_and_an_answer_that_cannot_be_read_are_told_as_before', async () => {
  const failed = { id: 1, name: 'gpui', status: 'completed', conclusion: 'failure', runner_name: 'r', steps: [] };
  const unplaced = { ...failed, name: 'gpui-mac-package', conclusion: 'cancelled', runner_name: null };
  for (const options of [{ jobs: [failed] }, { jobs: [failed, unplaced] }, { api: 403 }]) {
    const f = starvedNightly({ issues: open, attempt: 3, ...options });
    assert.equal(await f.go(), 'commented', JSON.stringify(options));
    assert.equal(writes(f)[0].body.body, `The nightly is still red: ${RUN}`);
  }
  // A green one asks nothing about runners.
  const green = starvedNightly({ issues: open, attempt: 3, api: 403 });
  assert.equal(await green.go(['success', 'skipped']), 'closed');
});
