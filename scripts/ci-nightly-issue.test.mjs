import assert from 'node:assert/strict';
import test from 'node:test';
import { conclusionOf, report, ISSUE_TITLE, ISSUE_LABEL, PASSING_RESULTS } from './ci-nightly-issue.mjs';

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
