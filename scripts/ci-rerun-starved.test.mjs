import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { AGGREGATE_JOBS, draftIsComplete, JOB_PAGE_SIZES, JOB_RETRY_DELAYS, LIST_REREAD_MS, listJobs, MAX_AGE_MS, MAX_ATTEMPTS, MAX_SIGN_DISPATCHES, run, starvation, shouldRerun, SIGN_ATTACH_JOB, SIGN_CANCEL_STEP, SIGN_PATH, SIGN_STARVED_MARKER, SIGN_TITLE, SIGN_WATCHDOG_JOB, signRedispatchTag, signStarvedAndStopped, starvedJobs } from './ci-rerun-starved.mjs';

// Same shape as job() in ci-watchdog.test.py.
function job(name, { status = 'completed', conclusion = 'success', steps = [], runner_name = 'runner-1' } = {}) {
  return { id: 1, name, status, conclusion, runner_name, steps };
}
const starved = (name = 'desktop / macos') => job(name, { conclusion: 'cancelled', runner_name: null });
/** A job list as GitHub answers it: the page asked for, every job with an id of its own, and the count of them all. */
const listed = (url, jobs) => {
  const size = Number(url.searchParams.get('per_page'));
  const from = (Number(url.searchParams.get('page')) - 1) * size;
  return Response.json({ total_count: jobs.length, jobs: jobs.map((j, i) => ({ ...j, id: j.id === 1 ? 1000 + i : j.id })).slice(from, from + size) });
};
const envFor = (over) => ({ GH_TOKEN: 't', GITHUB_REPOSITORY: 'o/r', RUN_ID: '42', RUN_ATTEMPT: '1', RUN_CONCLUSION: 'failure', DEFAULT_BRANCH: 'main', ...over });
/** The run as GET /repos/{r}/actions/runs/{id} gives it: a CI run unless `over` says otherwise. */
const SHA = 'a'.repeat(40);
const ciRun = (id = 42, over = {}) => ({
  id, path: '.github/workflows/server.yml', event: 'push', display_title: 'server', repository: { full_name: 'o/r' },
  workflow_id: 5, run_attempt: 1, created_at: new Date(Date.now() - 3600000).toISOString(), head_branch: 'main', head_sha: SHA, head_repository: { full_name: 'o/r' }, ...over,
});
const isRunRead = (url) => /^\/repos\/o\/r\/actions\/runs\/\d+$/.test(url.pathname);
/** What the script reads to see whether a newer run or push replaced a CI run: by default nothing did. Null for any other call. */
const notReplaced = (url) => {
  if (url.pathname === '/repos/o/r/actions/workflows/5/runs') return Response.json({ workflow_runs: [] });
  if (url.pathname === '/repos/o/r/branches/main') return Response.json({ commit: { sha: SHA } });
  return null;
};

test('a cancelled job with no runner and no steps triggers one rerun', async () => {
  const jobs = [job('node'), starved()];
  assert.deepEqual(starvedJobs(jobs).map((j) => j.name), ['desktop / macos']);
  assert.equal(shouldRerun({ attempt: 1, conclusion: 'failure', jobs }), true);

  const calls = [];
  const fetchImpl = async (url, { method }) => {
    calls.push(`${method} ${url.pathname}${url.search}`);
    if (method === 'POST') return new Response(null, { status: 201 });
    return notReplaced(url) ?? (isRunRead(url) ? Response.json(ciRun()) : listed(url, jobs));
  };
  assert.equal(await run(envFor({}), { fetchImpl, log: () => {} }), true);
  assert.deepEqual(calls, ['GET /repos/o/r/actions/runs/42', 'GET /repos/o/r/actions/runs/42/attempts/1/jobs?per_page=30&page=1',
    'GET /repos/o/r/actions/workflows/5/runs?branch=main&per_page=100', 'GET /repos/o/r/branches/main', 'POST /repos/o/r/actions/runs/42/rerun-failed-jobs']);
});

/** A fake API for a CI run on attempt `attempt`: serves the run, that attempt's jobs, the workflow's runs and the branch. */
function ciWorld({ attempt = 1, run: over = {}, jobs = [job('node'), starved()], runs = [], branch = () => Response.json({ commit: { sha: SHA } }) } = {}) {
  const calls = [];
  const lines = [];
  const fetchImpl = async (url, { method }) => {
    calls.push(`${method} ${url.pathname}`);
    if (method === 'POST') return new Response(null, { status: 201 });
    if (isRunRead(url)) return Response.json(ciRun(42, { run_attempt: attempt, ...over }));
    if (url.pathname === `/repos/o/r/actions/runs/42/attempts/${attempt}/jobs`) return listed(url, typeof jobs === 'function' ? jobs() : jobs);
    if (url.pathname === '/repos/o/r/actions/workflows/5/runs') return typeof runs === 'function' ? runs() : Response.json({ workflow_runs: runs });
    if (/^\/repos\/[^/]+\/[^/]+\/branches\/[^/]+$/.test(url.pathname)) return branch();
    return new Response('', { status: 404 });
  };
  const go = (env = {}, options = {}) => run(envFor({ RUN_ATTEMPT: String(attempt), ...env }), { fetchImpl, sleep: async () => {}, log: (l) => lines.push(l), ...options });
  return { calls, lines, go, fetchImpl };
}
/** A job that GitHub's list still shows as running. */
const late = (name = 'go') => job(name, { status: 'in_progress', conclusion: null });
const RERUN_CALL = 'POST /repos/o/r/actions/runs/42/rerun-failed-jobs';
const written = (w) => w.calls.filter((c) => c.startsWith('POST'));

test('a_run_that_starves_again_is_rerun_until_the_attempt_limit', async () => {
  // Nightly 52301644812: gpui-mac-package got no runner in attempts 1 and 3 to 7, and only attempt 1 was answered.
  assert.equal(MAX_ATTEMPTS, 40);
  for (const attempt of [1, 2, 3, 12, MAX_ATTEMPTS - 1]) {
    const w = ciWorld({ attempt });
    assert.equal(await w.go(), true, `attempt ${attempt}`);
    assert.deepEqual(written(w), [RERUN_CALL], `attempt ${attempt}`);
    assert.ok(w.lines.some((l) => l.includes(`attempt ${attempt + 1} of at most ${MAX_ATTEMPTS}`)), w.lines.join('\n'));
  }
  for (const attempt of [MAX_ATTEMPTS, MAX_ATTEMPTS + 1]) {
    assert.equal(shouldRerun({ attempt, conclusion: 'failure', jobs: [starved()] }), false);
    const w = ciWorld({ attempt });
    assert.equal(await w.go(), false, `attempt ${attempt}`);
    assert.deepEqual(written(w), []);
    assert.match(w.lines.at(-1), /attempt 40 is the last one; a person re-runs it/);
  }
});

test('a_run_older_than_a_day_is_not_rerun', async () => {
  assert.equal(MAX_AGE_MS, 24 * 60 * 60 * 1000);
  const created = Date.parse('2026-12-28T13:09:05Z');
  const over = { created_at: '2026-12-28T13:09:05Z' };
  const inTime = ciWorld({ attempt: 3, run: over });
  assert.equal(await inTime.go({}, { now: () => created + MAX_AGE_MS }), true);
  const late = ciWorld({ attempt: 3, run: over });
  assert.equal(await late.go({}, { now: () => created + MAX_AGE_MS + 1 }), false);
  assert.deepEqual(written(late), []);
  assert.match(late.lines.at(-1), /it is more than 24 hours old; a person re-runs it/);
  for (const created_at of [undefined, 'yesterday']) {
    const w = ciWorld({ run: { created_at } });
    await assert.rejects(w.go(), /created_at/);
    assert.deepEqual(written(w), []);
  }
});

test('a_real_failure_on_a_later_attempt_stops_the_reruns', async () => {
  // Attempt N lists the jobs carried over from the attempts before it as well, so an old failure counts too.
  for (const bad of [job('go', { conclusion: 'failure' }), job('go', { conclusion: 'timed_out' }), job('go', { conclusion: 'cancelled' })]) {
    const w = ciWorld({ attempt: 4, jobs: [bad, starved()] });
    assert.equal(await w.go(), false, bad.conclusion);
    assert.deepEqual(written(w), []);
  }
});

test('an_attempt_that_is_no_longer_the_newest_is_left_alone', async () => {
  const w = ciWorld({ attempt: 3, run: { run_attempt: 4 } });
  assert.equal(await w.go(), false, 'a person re-ran it meanwhile');
  assert.deepEqual(w.calls, ['GET /repos/o/r/actions/runs/42']);
  assert.match(w.lines[0], /attempt 4 has begun/);
});

test('an invalid attempt is refused', async () => {
  for (const attempt of ['', '0', 'x', '1.5', undefined]) {
    await assert.rejects(run(envFor({ RUN_ATTEMPT: attempt }), { fetchImpl: async () => assert.fail('no call'), log: () => {} }), /RUN_ATTEMPT/, String(attempt));
  }
});

test('a_run_a_newer_run_replaced_is_not_rerun', async () => {
  const NIGHTLY = 'desktop-gpui [nightly]';
  const nightly = { event: 'schedule', display_title: NIGHTLY };
  for (const [what, over, newer] of [
    ['a newer push to main', {}, ciRun(43)],
    ['a newer push to the pull request', { event: 'pull_request', head_branch: 'fix/x' }, ciRun(43, { event: 'pull_request', head_branch: 'fix/x' })],
    ['a nightly started by hand after the scheduled one', nightly, ciRun(43, { ...nightly, event: 'workflow_dispatch' })],
  ]) {
    const w = ciWorld({ attempt: 2, run: over, runs: [newer, ciRun(42, over)] });
    assert.equal(await w.go(), false, what);
    assert.deepEqual(written(w), [], what);
    assert.match(w.lines.at(-1), /run 43 is newer/, what);
  }
  for (const [what, over, others] of [
    ['only itself and older runs', {}, [ciRun(42), ciRun(41)]],
    ['a release run beside a nightly', nightly, [ciRun(43, { event: 'workflow_dispatch', display_title: 'desktop-gpui [release]' })]],
    ['a push beside a nightly', nightly, [ciRun(43)]],
    ["a fork's branch of the same name", {}, [ciRun(43, { head_repository: { full_name: 'fork/r' } })]],
    ['a pull request from a branch of that name', {}, [ciRun(43, { event: 'pull_request' })]],
  ]) {
    const w = ciWorld({ attempt: 2, run: over, runs: others });
    assert.equal(await w.go(), true, what);
    assert.deepEqual(written(w), [RERUN_CALL], what);
  }
});

test('a_run_whose_branch_moved_on_or_is_gone_is_not_rerun', async () => {
  // A newer push whose run is not listed yet, and a merged pull request, whose branch is deleted.
  for (const [what, branch, message] of [
    ['a newer commit', () => Response.json({ commit: { sha: 'b'.repeat(40) } }), /branch has a newer commit/],
    ['a deleted branch', () => new Response('', { status: 404 }), /branch is gone/],
  ]) {
    for (const event of ['push', 'pull_request']) {
      const w = ciWorld({ run: { event, head_branch: 'fix/x' }, branch });
      assert.equal(await w.go(), false, what);
      assert.deepEqual(written(w), [], what);
      assert.match(w.lines.at(-1), message);
      assert.ok(w.calls.includes('GET /repos/o/r/branches/fix%2Fx'), w.calls.join('\n'));
    }
    // A nightly proves main as it was that night: a later commit does not replace it, only a later nightly does.
    const night = ciWorld({ run: { event: 'schedule', display_title: 'desktop-gpui [nightly]' }, branch });
    assert.equal(await night.go(), true, what);
    assert.ok(!night.calls.some((c) => c.includes('/branches/')));
  }
  // A fork's branch is asked for in the fork; a deleted fork has none.
  const fork = ciWorld({ run: { event: 'pull_request', head_repository: { full_name: 'fork/r' } } });
  assert.equal(await fork.go(), true);
  assert.ok(fork.calls.includes('GET /repos/fork/r/branches/main'));
  const gone = ciWorld({ run: { event: 'pull_request', head_repository: null } });
  assert.equal(await gone.go(), false);
  assert.deepEqual(written(gone), []);
});

test('when_it_cannot_tell_whether_a_run_was_replaced_nothing_is_rerun_and_the_job_fails', async () => {
  for (const [what, world, message] of [
    ['the list is refused', { runs: () => new Response('', { status: 403 }) }, /failed \(403\)/],
    ['the list is malformed', { runs: () => Response.json({ message: 'x' }) }, /list of newer runs/],
    ['the branch is down', { branch: () => new Response('', { status: 502 }) }, /failed \(502\)/],
    ['the branch is malformed', { branch: () => Response.json({}) }, /branch/],
    ['the workflow is not a number', { run: { workflow_id: '5/x' } }, /workflow/],
  ]) {
    const w = ciWorld(world);
    await assert.rejects(w.go(), message, what);
    assert.deepEqual(written(w), [], what);
  }
});

// The nightly's report asks the same question while its own run still runs (scripts/ci-nightly-issue.mjs).
test('starvation_says_what_the_tool_will_do_with_the_attempt_that_is_ending', async () => {
  const self = job('nightly-report', { status: 'in_progress', conclusion: null });
  const aggregate = job('desktop-gpui-ok', { conclusion: 'failure' });
  const ask = async (world) => {
    const w = ciWorld({ run: { event: 'schedule', display_title: 'desktop-gpui [nightly]' }, jobs: [job('gpui'), starved(), aggregate, self], ...world });
    const answer = await starvation({ token: 't', repository: 'o/r', runId: '42', attempt: world.attempt ?? 1, self: 'nightly-report', fetchImpl: w.fetchImpl, sleep: async () => {} });
    assert.deepEqual(written(w), [], 'it only reads');
    return answer;
  };
  assert.deepEqual(await ask({}), { again: true });
  assert.deepEqual(await ask({ attempt: 2, run: { event: 'pull_request', head_repository: { full_name: 'fork/r' } } }), { again: false, why: 'attempt 2 is the last one' });
  assert.deepEqual(await ask({ attempt: MAX_ATTEMPTS - 1 }), { again: true });
  assert.deepEqual(await ask({ attempt: MAX_ATTEMPTS }), { again: false, why: 'attempt 40 is the last one' });
  assert.deepEqual(await ask({ run: { event: 'schedule', display_title: 'desktop-gpui [nightly]', created_at: new Date(Date.now() - MAX_AGE_MS - 1000).toISOString() } }), { again: false, why: 'it is more than 24 hours old' });
  const nightly = { event: 'schedule', display_title: 'desktop-gpui [nightly]' };
  assert.deepEqual(await ask({ runs: [ciRun(43, nightly)] }), { again: false, why: 'run 43 is newer' });
  // Not starvation alone: a real failure, or nothing starved.
  for (const jobs of [[starved(), job('go', { conclusion: 'failure' }), self], [job('go', { conclusion: 'failure' }), self]]) {
    assert.equal(await ask({ jobs }), null);
  }
  await assert.rejects(ask({ runs: () => new Response('', { status: 403 }) }), /403/);
  // A job that has not ended: read again, and unclear when that stays so.
  await assert.rejects(ask({ jobs: [starved(), late(), self] }), /unclear/);
  let reads = 0;
  assert.deepEqual(await ask({ jobs: () => [starved(), ++reads < 3 ? late() : job('go'), self] }), { again: true });
});

test('a_later_attempt_of_a_sign_run_is_never_answered', async () => {
  for (const attempt of [2, 5]) {
    const w = ciWorld({ attempt, run: { path: SIGN_PATH, event: 'workflow_run', display_title: 'desktop sign desktop-v0.2.0-alpha.33' }, jobs: [job('gate'), starved('build-mac')] });
    assert.equal(await w.go(), false);
    assert.deepEqual(w.calls, ['GET /repos/o/r/actions/runs/42']);
  }
});

test('a cancelled job that ran steps does not count', () => {
  const ran = job('node', { conclusion: 'cancelled', steps: [{ name: 'Set up job', status: 'completed', conclusion: 'success' }] });
  const onRunner = job('go', { conclusion: 'cancelled' });
  assert.deepEqual(starvedJobs([ran, onRunner]), []);
  assert.equal(shouldRerun({ attempt: 1, conclusion: 'failure', jobs: [ran, onRunner] }), false);
});

test('a green run does nothing', async () => {
  assert.equal(shouldRerun({ attempt: 1, conclusion: 'success', jobs: [starved()] }), false);
  const fetchImpl = async () => assert.fail('a green run must not call the API');
  assert.equal(await run(envFor({ RUN_CONCLUSION: 'success' }), { fetchImpl, log: () => {} }), false);
});

test('a failed job beside a starved one does not rerun: a real failure gets no free second try', () => {
  const jobs = [job('go', { conclusion: 'failure' }), starved()];
  assert.equal(shouldRerun({ attempt: 1, conclusion: 'failure', jobs }), false);
});

test('a cancelled run with a starved job does not rerun', async () => {
  assert.equal(shouldRerun({ attempt: 1, conclusion: 'cancelled', jobs: [starved()] }), false);
  // Only the run itself is read (is it a desktop sign run?), and nothing is written. The workflow's if: already skips it.
  for (const path of ['.github/workflows/server.yml', '.github/workflows/desktop-gpui.yml']) {
    const calls = [];
    const fetchImpl = async (url, { method }) => { calls.push(`${method} ${url.pathname}`); return Response.json(ciRun(42, { path, display_title: 'desktop sign desktop-v0.2.0-alpha.33', event: 'workflow_run' })); };
    assert.equal(await run(envFor({ RUN_CONCLUSION: 'cancelled' }), { fetchImpl, log: () => {} }), false);
    assert.deepEqual(calls, ['GET /repos/o/r/actions/runs/42'], path);
  }
});

test('a starved job plus a failed aggregate reruns', () => {
  for (const name of ['server-ok', 'desktop-gpui-ok', 'mobile-ok', 'ci-watchdog']) {
    assert.equal(shouldRerun({ attempt: 1, conclusion: 'failure', jobs: [starved(), job(name, { conclusion: 'failure' })] }), true, name);
  }
});

test('a starved job plus a cancelled job that started does not rerun', () => {
  const onRunner = job('go', { conclusion: 'cancelled' });
  const withSteps = job('node', { conclusion: 'cancelled', runner_name: null, steps: [{ name: 'Set up job' }] });
  assert.equal(shouldRerun({ attempt: 1, conclusion: 'failure', jobs: [starved(), onRunner] }), false);
  assert.equal(shouldRerun({ attempt: 1, conclusion: 'failure', jobs: [starved(), withSteps] }), false);
});

test('a timed_out job blocks the rerun', () => {
  assert.equal(shouldRerun({ attempt: 1, conclusion: 'failure', jobs: [starved(), job('go', { conclusion: 'timed_out' })] }), false);
});

test('predicate parity with NEVER_STARTED in ci-watchdog.py', () => {
  // A failed job with no runner and no steps is not never-started.
  assert.deepEqual(starvedJobs([job('x', { conclusion: 'failure', runner_name: null })]), []);
  // An empty runner name with steps undefined is never-started.
  const bare = { id: 1, name: 'x', status: 'completed', conclusion: 'cancelled', runner_name: '' };
  assert.deepEqual(starvedJobs([bare]), [bare]);
  assert.deepEqual(starvedJobs([{ ...bare, status: 'in_progress' }]), []);
});

test('a raw job name never reaches the log', async () => {
  const lines = [];
  const jobs = [{ ...starved('::add-mask::x'), id: 9 }];
  const fetchImpl = async (url, { method }) => (method === 'POST' ? new Response(null, { status: 201 }) : notReplaced(url) ?? (isRunRead(url) ? Response.json(ciRun()) : listed(url, jobs)));
  assert.equal(await run(envFor({}), { fetchImpl, log: (l) => lines.push(l) }), true);
  assert.ok(lines.some((l) => l.includes('9')));
  assert.ok(lines.every((l) => !l.includes('::add-mask::') && !l.includes('add-mask')));
});

test('an invalid conclusion is refused', async () => {
  await assert.rejects(run(envFor({ RUN_CONCLUSION: '::x' }), { fetchImpl: async () => assert.fail('no call'), log: () => {} }), /RUN_CONCLUSION/);
});

test('a failed job alone does not trigger a rerun', () => {
  assert.equal(shouldRerun({ attempt: 1, conclusion: 'failure', jobs: [job('go', { conclusion: 'failure' })] }), false);
});

test('jobs are paged and a 5xx on the listing is retried', async () => {
  const jobs = [...Array.from({ length: 40 }, (_, i) => job(`j${i}`)), starved()];
  const seen = [];
  let failedOnce = false;
  const fetchImpl = async (url, { method }) => {
    seen.push(`${method} ${url.search}`);
    if (method === 'POST') return new Response(null, { status: 201 });
    if (isRunRead(url)) return Response.json(ciRun(7));
    if (notReplaced(url)) return notReplaced(url);
    if (!failedOnce) { failedOnce = true; return new Response('', { status: 502 }); }
    return listed(url, jobs);
  };
  assert.equal(await run(envFor({ RUN_ID: '7' }), { fetchImpl, sleep: async () => {}, log: () => {} }), true);
  assert.equal(seen.filter((s) => s.startsWith('POST')).length, 1);
  assert.deepEqual(seen.filter((s) => s.includes('&page=')), ['30&page=1', '10&page=1', '10&page=2', '10&page=3', '10&page=4', '10&page=5'].map((s) => `GET ?per_page=${s}`));
});

/** listJobs over `answer(size, page)`, which gives a body or throws; records the pages asked for and the waits. */
function listing(answer, options = {}) {
  const asked = [];
  const waits = [];
  const lines = [];
  const api = async (path, extra) => {
    assert.deepEqual(extra, { delays: [] }, 'one try per call: listJobs does the retrying');
    const query = new URL(path, 'https://x').searchParams;
    asked.push(`${query.get('per_page')}/${query.get('page')}`);
    return answer(Number(query.get('per_page')), Number(query.get('page')), asked.length);
  };
  const go = () => listJobs({ api, path: '/repos/o/r/actions/runs/9/jobs?filter=all', sleep: async (ms) => { waits.push(ms); }, log: (l) => lines.push(l), ...options });
  return { asked, waits, lines, go };
}
const failedWith = (status) => Object.assign(new Error(`GitHub API GET /x failed (${status})`), { status });
const numbered = (n) => Array.from({ length: n }, (_, i) => ({ id: i + 1, name: `j${i}` }));
const pageOf = (jobs, size, page, total_count = jobs.length) => ({ total_count, jobs: jobs.slice((page - 1) * size, page * size) });

test('a run of 40 attempts of 15 jobs is listed whole, 30 a page', async () => {
  const jobs = numbered(600);
  const l = listing((size, page) => pageOf(jobs, size, page));
  assert.deepEqual(await l.go(), jobs);
  assert.equal(l.asked.length, 20);
  assert.deepEqual(l.waits, []);
});

test('a job page that fails is asked for again smaller, and the list goes on where it was', async () => {
  // Run 52301644812 (alpha.50): 165 jobs, and every page above a size GitHub could make in 10 s was a 502.
  const jobs = numbered(165);
  for (const error of [failedWith(502), new TypeError('fetch failed: secret-token')]) {
    const l = listing((size, page) => { if (size > 10 && page > 2) throw error; return pageOf(jobs, size, page); });
    assert.deepEqual(await l.go(), jobs);
    assert.deepEqual(l.asked.slice(0, 5), ['30/1', '30/2', '30/3', '10/7', '10/8']);
    assert.deepEqual(l.waits, [JOB_RETRY_DELAYS[0]]);
    assert.equal(l.lines.length, 1);
    assert.doesNotMatch(l.lines[0], /secret-token|filter=/);
  }
});

test('a job list that stays down is given up after longer waits; a 4xx at once', async () => {
  const down = listing(() => { throw failedWith(502); });
  await assert.rejects(down.go(), /failed \(502\)/);
  assert.deepEqual(down.asked, ['30/1', '10/1', '5/1', '5/1', '5/1']);
  assert.deepEqual(down.waits, JOB_RETRY_DELAYS);
  assert.ok(down.waits.reduce((a, b) => a + b) >= 100000 && down.waits.every((ms, i) => i === 0 || ms > down.waits[i - 1]));
  const denied = listing(() => { throw failedWith(403); });
  await assert.rejects(denied.go(), /403/);
  assert.equal(denied.asked.length, 1);
  // The tries are for the whole list, not for each page.
  const flapping = listing((size, page, n) => { if (n % 2) throw failedWith(502); return pageOf(numbered(165), size, page); });
  await assert.rejects(flapping.go(), /failed \(502\)/);
  assert.equal(flapping.waits.length, JOB_RETRY_DELAYS.length);
});

test('an incomplete job list is refused, never returned', async () => {
  const jobs = numbered(45);
  for (const [name, answer] of [
    ['a page short', (size, page) => pageOf(jobs.slice(0, 40), size, page, 45)],
    ['an empty page', (size, page) => (page === 1 ? pageOf(jobs, size, 1) : { total_count: 45, jobs: [] })],
    ['a job twice in place of another', (size, page) => pageOf([...jobs.slice(0, 44), jobs[0]], size, page)],
    ['more jobs than the count', (size, page) => pageOf(jobs, size, page, 44)],
    ['a job without an id', (size, page) => pageOf([...jobs.slice(0, 44), { name: 'x' }], size, page)],
    ['more jobs than any run has', (size, page) => pageOf(numbered(2001), size, page)],
  ]) await assert.rejects(listing(answer).go(), /cannot list every job/, name);
  for (const body of [null, {}, { jobs: [] }, { total_count: 1 }, { total_count: '1', jobs: [{ id: 1 }] }, { total_count: -1, jobs: [] }]) {
    await assert.rejects(listing(() => body).go(), /malformed job list/, JSON.stringify(body));
  }
});

test('a list that moved while it was read is read again from the top', async () => {
  const before = numbered(45);
  const after = [{ id: 99, name: 'new' }, ...before];
  const l = listing((size, page, n) => pageOf(n === 1 ? before : after, size, page));
  assert.deepEqual(await l.go(), after);
  assert.deepEqual(l.asked, ['30/1', '30/2', '30/1', '30/2']);
  // GitHub's count and its rows may disagree for some seconds after a run ends: not three reads in one second.
  assert.deepEqual(l.waits, [LIST_REREAD_MS]);
  assert.ok(LIST_REREAD_MS >= 5000 && LIST_REREAD_MS <= 10000);
  const never = listing((size, page) => pageOf(before, size, page, 46));
  await assert.rejects(never.go(), /cannot list every job/);
  assert.deepEqual(never.waits, [LIST_REREAD_MS, LIST_REREAD_MS]);
});

test('an empty job list is refused unless the caller says the run may have no jobs yet', async () => {
  const none = () => ({ total_count: 0, jobs: [] });
  await assert.rejects(listing(none).go(), /cannot list every job/);
  assert.deepEqual(await listing(none, { mayBeEmpty: true }).go(), []);
  const late = listing((size, page, n) => (n === 1 ? none() : pageOf(numbered(2), size, page)));
  assert.equal((await late.go()).length, 2);
  // The restart tool may meet a run that has only just been queued: nothing starved in it, nothing is done.
  const w = ciWorld({ jobs: [] });
  assert.equal(await w.go(), false);
  assert.ok(!w.calls.some((c) => c.startsWith('POST')));
});

// The watchdog looks at a running run every few seconds and must see it in one answer: a server run has 33 jobs, so 30 would
// split it over two pages that may not fit together. It reads the last attempt only, so its list does not grow with the
// attempts, and 50 jobs still take GitHub less than its 10 s. After a failed page both go on with the same sizes.
test('ci-watchdog.py, which cannot import listJobs, starts at 50 a page and then asks for the same sizes', () => {
  const python = readFileSync(new URL('./ci-watchdog.py', import.meta.url), 'utf8');
  assert.deepEqual(/^JOB_PAGE_SIZES = \((.+)\)$/m.exec(python)?.[1].split(', ').map(Number), [50, ...JOB_PAGE_SIZES.slice(1)]);
  for (const sizes of [JOB_PAGE_SIZES, [50, ...JOB_PAGE_SIZES.slice(1)]]) assert.ok(sizes.every((n, i) => i === 0 || sizes[i - 1] % n === 0));
});

test('no script lists the jobs of a run but listJobs and the watchdog', () => {
  const dir = fileURLToPath(new URL('.', import.meta.url));
  const own = readdirSync(dir).filter((f) => /\.(mjs|py|sh)$/.test(f) && !/\.test\./.test(f))
    .filter((f) => /\/jobs\?[^'"`]*per_page=/.test(readFileSync(join(dir, f), 'utf8')));
  assert.deepEqual(own, ['ci-watchdog.py']);
});

test('the token never reaches the log or an error', async () => {
  const lines = [];
  const fetchImpl = async () => new Response('', { status: 403 });
  await assert.rejects(
    run(envFor({ GH_TOKEN: 'secret-token', RUN_CONCLUSION: 'failure' }), { fetchImpl, log: (l) => lines.push(l) }),
    (e) => !e.message.includes('secret-token'),
  );
  assert.ok(lines.every((l) => !l.includes('secret-token')));
});

test('the script runs from a checkout whose path a file:// URL has to percent-encode', () => {
  const dir = join(mkdtempSync(join(tmpdir(), 'rerun-starved-')), 'a dir with spaces');
  mkdirSync(dir);
  copyFileSync(fileURLToPath(new URL('./ci-rerun-starved.mjs', import.meta.url)), join(dir, 'ci-rerun-starved.mjs'));
  try {
    const r = spawnSync(process.execPath, ['ci-rerun-starved.mjs'], { cwd: dir, env: { ...process.env, GH_TOKEN: '' }, encoding: 'utf8' });
    assert.notEqual(r.status, 0, 'the script did not run');
    assert.match(r.stderr, /GH_TOKEN is required/);
  } finally {
    rmSync(dirname(dir), { recursive: true, force: true });
  }
});

test('the aggregate jobs are the server, desktop-gpui and mobile ok checks and the watchdog', () => {
  assert.deepEqual(AGGREGATE_JOBS, ['server-ok', 'desktop-gpui-ok', 'mobile-ok', 'ci-watchdog']);
});

// A starved "desktop sign" run (alpha.33 Task 2). Its jobs refuse a re-run ("First attempt only"), so instead of
// rerun-failed-jobs the script dispatches one fresh sign run on the default branch for the same tag and release run.
const SIGN_TAG = 'desktop-v0.2.0-alpha.33';
const signRun = (over = {}) => ciRun(42, { path: '.github/workflows/desktop-sign.yml', event: 'workflow_run', display_title: `desktop sign ${SIGN_TAG}`, ...over });
const signJobs = () => [
  job('gate'), job('build-win'), starved('build-mac'),
  job('sign', { conclusion: 'skipped', runner_name: null }), job('attach', { conclusion: 'skipped', runner_name: null }), job('publish', { conclusion: 'skipped', runner_name: null }),
  job('store-submit', { conclusion: 'skipped', runner_name: null }), job('feed', { conclusion: 'skipped', runner_name: null }),
];
/** GitHub's list of sign runs. It always holds the run that is being answered. */
const signList = (runs, total_count = runs.length) => ({ total_count, workflow_runs: runs });
/** A green desktop release run of the tag that started an hour ago. */
const greenRelease = (over = {}) => ({ id: 900, path: '.github/workflows/desktop-release.yml', event: 'push', head_repository: { full_name: 'o/r' }, head_branch: SIGN_TAG, conclusion: 'success', run_started_at: new Date(Date.now() - 3600000).toISOString(), ...over });
/** A fake API for a sign run: records every call (and each POST's body) and serves the run, its jobs and the release runs. */
function signWorld({ run: theRun = signRun(), jobs = signJobs(), releaseRuns, signRuns = [signRun({ status: 'completed' })] } = {}) {
  const calls = [];
  const bodies = [];
  const fetchImpl = async (url, { method, body }) => {
    calls.push(`${method} ${url.pathname}${url.search}`);
    if (method === 'POST') { bodies.push(body === undefined ? undefined : JSON.parse(body)); return new Response(null, { status: 204 }); }
    if (isRunRead(url)) return Response.json(typeof theRun === 'function' ? theRun() : theRun);
    if (notReplaced(url)) return notReplaced(url);
    if (url.pathname.endsWith('/jobs')) return listed(url, typeof jobs === 'function' ? jobs() : jobs);
    if (url.pathname === '/repos/o/r/actions/workflows/desktop-release.yml/runs') {
      return Response.json({ workflow_runs: (releaseRuns ?? [greenRelease(), greenRelease({ id: 800 })]).filter((r) => r.event === url.searchParams.get('event')) });
    }
    if (url.pathname === '/repos/o/r/actions/workflows/desktop-sign.yml/runs') return typeof signRuns === 'function' ? signRuns(url) : Response.json(signList(signRuns));
    return new Response('', { status: 404 });
  };
  return { calls, bodies, fetchImpl };
}

test('signRedispatchTag reads the tag of a workflow_run sign run only', () => {
  assert.equal(SIGN_PATH, '.github/workflows/desktop-sign.yml');
  assert.equal(signRedispatchTag(signRun()), SIGN_TAG);
  assert.equal(signRedispatchTag(signRun({ display_title: 'desktop sign desktop-gpui-v0.2.0-alpha.28' })), 'desktop-gpui-v0.2.0-alpha.28');
  assert.equal(signRedispatchTag(signRun({ event: 'workflow_dispatch' })), null);
  assert.equal(signRedispatchTag(signRun({ path: '.github/workflows/server.yml' })), null);
  for (const title of ['desktop sign ', 'desktop sign main', 'desktop sign server-v0.2.2', `desktop sign ${SIGN_TAG}\n`, `desktop sign ${SIGN_TAG} x`, SIGN_TAG, undefined]) {
    assert.equal(signRedispatchTag(signRun({ display_title: title })), null, String(title));
    assert.ok(!SIGN_TITLE.test(String(title)) || title === undefined, String(title));
  }
});

test('a_sign_run_starved_on_build_mac_is_dispatched_afresh_never_rerun', async () => {
  const w = signWorld();
  const lines = [];
  assert.equal(await run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: (l) => lines.push(l) }), true);
  assert.deepEqual(w.calls, [
    'GET /repos/o/r/actions/runs/42',
    'GET /repos/o/r/actions/runs/42/attempts/1/jobs?per_page=30&page=1',
    `GET /repos/o/r/actions/workflows/desktop-release.yml/runs?branch=${SIGN_TAG}&event=push&status=success&per_page=10`,
    `GET /repos/o/r/actions/workflows/desktop-release.yml/runs?branch=${SIGN_TAG}&event=workflow_dispatch&status=success&per_page=10`,
    'GET /repos/o/r/actions/workflows/desktop-sign.yml/runs?per_page=100&page=1',
    'GET /repos/o/r/actions/workflows/desktop-sign.yml/runs?per_page=100&page=1',
    'POST /repos/o/r/actions/workflows/desktop-sign.yml/dispatches',
  ]);
  assert.deepEqual(w.bodies, [{ ref: 'main', inputs: { tag: SIGN_TAG, release_run: '900' } }]);
  assert.ok(!w.calls.some((c) => c.includes('rerun-failed-jobs')));
  assert.ok(lines.includes(`run 42: 1 job(s) never got a runner; dispatching desktop sign afresh for ${SIGN_TAG} (release run 900), number 1 of at most 20`), lines.join('\n'));
  assert.ok(lines.every((l) => !l.includes('build-mac')));
});

test('the release run is the newest green desktop release run of exactly that tag', async () => {
  const w = signWorld({ releaseRuns: [greenRelease({ id: 990, head_branch: 'desktop-v0.2.0-alpha.330' }), greenRelease({ id: 950 }), greenRelease({ id: 960 })] });
  assert.equal(await run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), true);
  assert.deepEqual(w.bodies, [{ ref: 'main', inputs: { tag: SIGN_TAG, release_run: '960' } }]);
  const none = signWorld({ releaseRuns: [{ id: 990, head_branch: 'main' }] });
  await assert.rejects(run(envFor({}), { fetchImpl: none.fetchImpl, sleep: async () => {}, log: () => {} }), /no green desktop release run/);
  assert.ok(!none.calls.some((c) => c.startsWith('POST')));
});

test('a_sign_run_with_a_real_failure_is_not_dispatched', async () => {
  const jobs = signJobs().map((j) => (j.name === 'build-win' ? job('build-win', { conclusion: 'failure' }) : j));
  const w = signWorld({ jobs });
  assert.equal(await run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), false);
  assert.ok(!w.calls.some((c) => c.startsWith('POST')));
});

test('a_dispatched_sign_run_that_starves_is_not_dispatched_again', async () => {
  const w = signWorld({ run: signRun({ event: 'workflow_dispatch' }) });
  assert.equal(await run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), false);
  assert.ok(!w.calls.some((c) => c.startsWith('POST')), w.calls.join('\n'));
});

test('a_sign_run_titled_without_a_desktop_tag_is_left_alone', async () => {
  for (const title of ['desktop sign main', 'desktop sign ', 'desktop sign server-v0.2.2']) {
    const w = signWorld({ run: signRun({ display_title: title }) });
    assert.equal(await run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), false, title);
    assert.ok(!w.calls.some((c) => c.startsWith('POST')), title);
  }
});

test('a_ci_run_is_still_rerun_as_before', async () => {
  for (const path of ['.github/workflows/server.yml', '.github/workflows/desktop-gpui.yml']) {
    const w = signWorld({ run: ciRun(42, { path, display_title: `desktop sign ${SIGN_TAG}`, event: 'workflow_run' }), jobs: [job('node'), starved()] });
    assert.equal(await run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), true, path);
    assert.deepEqual(w.calls.filter((c) => c.startsWith('POST')), ['POST /repos/o/r/actions/runs/42/rerun-failed-jobs'], path);
    assert.deepEqual(w.bodies, [undefined], path);
  }
});

test('a run of another repository is refused before anything is read or written', async () => {
  const w = signWorld({ run: signRun({ repository: { full_name: 'fork/r' } }) });
  await assert.rejects(run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), /not a run of this repository/);
  assert.deepEqual(w.calls, ['GET /repos/o/r/actions/runs/42']);
  const mismatch = signWorld({ run: signRun({ id: 43 }) });
  await assert.rejects(run(envFor({}), { fetchImpl: mismatch.fetchImpl, sleep: async () => {}, log: () => {} }), /not a run of this repository/);
});

test('a sign dispatch needs a valid default branch', async () => {
  for (const branch of [undefined, '', 'main;x', '-x']) {
    const w = signWorld();
    await assert.rejects(run(envFor({ DEFAULT_BRANCH: branch }), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), /DEFAULT_BRANCH/, String(branch));
    assert.ok(!w.calls.some((c) => c.startsWith('POST')));
  }
});

// The release hold (backlog R4). Once attach succeeded the draft is complete: nine files, where the sign gate accepts
// only the six of the Linux draft. A fresh sign run would be refused at its gate, so none is dispatched, whatever the
// later job that never started looks like.
const heldJobs = (later) => [job('gate'), job('build-mac'), job('build-win'), job('sign'), job('attach'), ...later];
const skipped = (name) => job(name, { conclusion: 'skipped', runner_name: null });

test('a_sign_run_whose_draft_is_complete_is_not_dispatched_again', async () => {
  assert.equal(SIGN_ATTACH_JOB, 'attach');
  // The job the script reads by name is the workflow's own: its key, with no display name over it.
  const workflow = readFileSync(new URL('../.github/workflows/desktop-sign.yml', import.meta.url), 'utf8');
  const attach = /\n {2}attach:\n([\s\S]*?)\n {2}[a-z-]+:\n/.exec(workflow)?.[1] ?? '';
  assert.ok(attach.includes('gh release upload "$TAG"') && !/^ {4}name:/m.test(attach), 'attach is the job that uploads, under its own key');
  // A publish that never started: a reviewer rejected the held release, or no runner came. Either way it shows as
  // cancelled with no runner and no steps, which is what a starved job looks like.
  const cases = {
    'publish rejected or starved': heldJobs([starved('publish'), skipped('store-submit'), skipped('feed')]),
    'feed starved after the release went public': heldJobs([job('publish'), job('store-submit'), starved('feed')]),
    'store-submit starved': heldJobs([job('publish'), starved('store-submit'), job('feed')]),
  };
  for (const [what, jobs] of Object.entries(cases)) {
    assert.equal(shouldRerun({ attempt: 1, conclusion: 'failure', jobs }), true, `${what}: it looks starved`);
    const w = signWorld({ jobs });
    const lines = [];
    assert.equal(await run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: (l) => lines.push(l) }), false, what);
    assert.deepEqual(w.calls, ['GET /repos/o/r/actions/runs/42', 'GET /repos/o/r/actions/runs/42/attempts/1/jobs?per_page=30&page=1'], `${what}: nothing is looked up or written`);
    assert.ok(lines.includes('run 42: attach succeeded, so the draft is complete and the gate would refuse a fresh desktop sign run; nothing dispatched, and nothing re-run from here: a person re-runs the failed jobs (RELEASING.md)'), lines.join('\n'));
    assert.ok(!w.calls.some((c) => c.includes('rerun-failed-jobs')), `${what}: the script never re-runs the jobs after attach`);
  }
  // A rejected job reported as a failure is a real failure, and was never dispatched: the answer is the same.
  const failed = signWorld({ jobs: heldJobs([job('publish', { conclusion: 'failure', runner_name: null }), skipped('store-submit'), skipped('feed')]) });
  assert.equal(await run(envFor({}), { fetchImpl: failed.fetchImpl, sleep: async () => {}, log: () => {} }), false);
  assert.ok(!failed.calls.some((c) => c.startsWith('POST')));
  // Only a succeeded attach means a complete draft. Before it, a starved job is still dispatched afresh.
  const before = {
    'attach starved': [job('gate'), job('build-mac'), job('build-win'), job('sign'), starved('attach'), skipped('publish'), skipped('feed')],
    'attach skipped behind a starved build': [job('gate'), job('build-win'), starved('build-mac'), skipped('sign'), skipped('attach'), skipped('publish'), skipped('feed')],
    'no attach job at all': signJobs().filter((j) => j.name !== 'attach'),
    'a job only named like it': [job('gate'), job('pre-attach'), job('attach (retry)'), starved('build-mac'), skipped('attach')],
  };
  assert.equal(draftIsComplete([job('gate'), starved('build-mac'), job('attach', { status: 'in_progress', conclusion: 'success' })]), false, 'attach still running');
  for (const [what, jobs] of Object.entries(before)) {
    assert.equal(draftIsComplete(jobs), false, what);
    const w = signWorld({ jobs });
    assert.equal(await run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), true, what);
    assert.deepEqual(w.bodies, [{ ref: 'main', inputs: { tag: SIGN_TAG, release_run: '900' } }], what);
  }
  // A CI run with a job called attach is not a sign run: it is re-run as before.
  const ci = signWorld({ run: ciRun(42), jobs: [job('attach'), starved()] });
  assert.equal(await run(envFor({}), { fetchImpl: ci.fetchImpl, sleep: async () => {}, log: () => {} }), true);
  assert.deepEqual(ci.calls.filter((c) => c.startsWith('POST')), ['POST /repos/o/r/actions/runs/42/rerun-failed-jobs']);
});

// A sign run its own watchdog ended (honest-labels Task 11). starved-watchdog (desktop-sign.yml) sees that build-mac or
// build-win never got a runner, runs the marker step, and cancels the run instead of letting it wait for the other build.
// The marker is what tells that cancel from a person's. The shapes are run 51763116945's (the starved build) and run
// 51756321181's (a run cancelled by its own job: the watcher's job is cancelled, its steps keep their success).
const step = (name, conclusion = 'success') => ({ name, status: 'completed', conclusion });
const watchdogJob = (over = {}, marker = step(SIGN_STARVED_MARKER)) => job(SIGN_WATCHDOG_JOB, {
  conclusion: 'cancelled', steps: [step('Set up job'), step('Watch'), ...(marker ? [marker] : []), step('Cancel this run')], ...over,
});
/** GitHub refused the watchdog's cancel, so the run went on. */
const refusedCancel = () => watchdogJob({ conclusion: 'failure', steps: [step('Set up job'), step(SIGN_STARVED_MARKER), step(SIGN_CANCEL_STEP, 'failure')] });
const stoppedWin = () => job('build-win', { conclusion: 'cancelled', steps: [step('Set up job'), step('Build the release binary', 'cancelled'), step('Digests', 'skipped')] });
const stoppedJobs = ({ watchdog = watchdogJob(), win = stoppedWin(), mac = starved('build-mac') } = {}) => [
  job('gate'), mac, win, ...(watchdog ? [watchdog] : []), ...['sign', 'attach', 'publish', 'store-submit', 'feed'].map(skipped),
];
const cancelled = envFor({ RUN_CONCLUSION: 'cancelled' });
const posts = (w) => w.calls.filter((c) => c.startsWith('POST'));

test('a_sign_run_its_watchdog_ended_is_dispatched_afresh_once', async () => {
  for (const [what, jobs] of Object.entries({
    'build-mac starved': stoppedJobs(),
    'build-win starved': stoppedJobs({ mac: job('build-mac', { conclusion: 'cancelled' }), win: starved('build-win') }),
    'both starved': stoppedJobs({ win: starved('build-win') }),
    'the other build had finished': stoppedJobs({ win: job('build-win') }),
    'the watchdog finished before the cancel reached it': stoppedJobs({ watchdog: watchdogJob({ conclusion: 'success' }) }),
  })) {
    assert.equal(signStarvedAndStopped(jobs), true, what);
    const w = signWorld({ jobs });
    const lines = [];
    assert.equal(await run(cancelled, { fetchImpl: w.fetchImpl, sleep: async () => {}, log: (l) => lines.push(l) }), true, what);
    assert.deepEqual(posts(w), ['POST /repos/o/r/actions/workflows/desktop-sign.yml/dispatches'], what);
    assert.deepEqual(w.bodies, [{ ref: 'main', inputs: { tag: SIGN_TAG, release_run: '900' } }], what);
    assert.ok(lines.every((l) => !/build-mac|build-win|starved-watchdog/.test(l)), lines.join('\n'));
  }
  // The dry-run tag behaves the same, so the path can be rehearsed.
  const tag = 'desktop-gpui-v0.0.0-alpha.0';
  const dry = signWorld({ run: signRun({ display_title: `desktop sign ${tag}` }), jobs: stoppedJobs(), releaseRuns: [greenRelease({ id: 901, head_branch: tag })] });
  assert.equal(await run(cancelled, { fetchImpl: dry.fetchImpl, sleep: async () => {}, log: () => {} }), true);
  assert.deepEqual(dry.bodies, [{ ref: 'main', inputs: { tag, release_run: '901' } }]);
});

test('a_sign_run_a_person_cancelled_is_never_dispatched_afresh', async () => {
  // A person's cancel leaves the same unplaced build behind. What it cannot leave is a succeeded marker step.
  for (const [what, jobs] of Object.entries({
    'no watchdog job': stoppedJobs({ watchdog: null }),
    'the watchdog never reached the marker': stoppedJobs({ watchdog: watchdogJob({}, null) }),
    'the marker was skipped': stoppedJobs({ watchdog: watchdogJob({}, step(SIGN_STARVED_MARKER, 'skipped')) }),
    'the marker was cancelled': stoppedJobs({ watchdog: watchdogJob({}, step(SIGN_STARVED_MARKER, 'cancelled')) }),
    "the watchdog's cancel had been refused, and a person cancelled later": stoppedJobs({ watchdog: refusedCancel() }),
    'the marker had not ended': stoppedJobs({ watchdog: watchdogJob({}, { name: SIGN_STARVED_MARKER, status: 'in_progress', conclusion: null }) }),
    'a step of that name in another job': [...stoppedJobs({ watchdog: null }), job('other', { steps: [step(SIGN_STARVED_MARKER)] })],
    'the marker, but every build had a runner': stoppedJobs({ mac: job('build-mac', { conclusion: 'cancelled' }) }),
  })) {
    assert.equal(signStarvedAndStopped(jobs), false, what);
    const w = signWorld({ jobs });
    assert.equal(await run(cancelled, { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), false, what);
    assert.deepEqual(w.calls, ['GET /repos/o/r/actions/runs/42', 'GET /repos/o/r/actions/runs/42/attempts/1/jobs?per_page=30&page=1'], what);
  }
});

test('a_real_failure_before_the_watchdogs_stop_is_not_dispatched_afresh', async () => {
  for (const [what, win] of Object.entries({
    'the job failed': job('build-win', { conclusion: 'failure' }),
    'the job timed out': job('build-win', { conclusion: 'timed_out' }),
    'a step had failed when the cancel came': job('build-win', { conclusion: 'cancelled', steps: [step('Build the release binary', 'failure')] }),
  })) {
    const jobs = stoppedJobs({ win });
    assert.equal(signStarvedAndStopped(jobs), false, what);
    const w = signWorld({ jobs });
    assert.equal(await run(cancelled, { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), false, what);
    assert.deepEqual(posts(w), [], what);
  }
});

test('a_cancelled_sign_run_keeps_the_other_rules', async () => {
  // The end of a dispatched run is not answered here (its watchdog asks for that itself), and a complete draft needs no fresh run.
  const dispatched = signWorld({ run: signRun({ event: 'workflow_dispatch' }), jobs: stoppedJobs() });
  assert.equal(await run(cancelled, { fetchImpl: dispatched.fetchImpl, sleep: async () => {}, log: () => {} }), false);
  assert.deepEqual(posts(dispatched), []);
  const complete = signWorld({ jobs: stoppedJobs().map((j) => (j.name === 'attach' ? job('attach') : j)) });
  assert.equal(await run(cancelled, { fetchImpl: complete.fetchImpl, sleep: async () => {}, log: () => {} }), false);
  assert.deepEqual(posts(complete), []);
  await assert.doesNotReject(run(envFor({ RUN_CONCLUSION: 'cancelled', RUN_ATTEMPT: '2' }), { fetchImpl: async () => assert.fail('attempt 2 must not call the API'), log: () => {} }));
});

test('the_watchdog_itself_never_decides_a_failed_sign_run', async () => {
  // It broke, or never got a runner: the starved build is still dispatched afresh when the run ends by itself.
  for (const watchdog of [job(SIGN_WATCHDOG_JOB, { conclusion: 'failure' }), job(SIGN_WATCHDOG_JOB, { conclusion: 'cancelled' }), starved(SIGN_WATCHDOG_JOB), watchdogJob({ conclusion: 'success' }), refusedCancel()]) {
    const w = signWorld({ jobs: [...signJobs(), watchdog] });
    assert.equal(await run(envFor({}), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), true, watchdog.conclusion);
    assert.equal(posts(w).length, 1);
  }
  // Starved alone it is no reason to sign again.
  const alone = signWorld({ jobs: [job('gate'), job('build-mac'), job('build-win'), job('sign'), job('attach', { conclusion: 'failure' }), starved(SIGN_WATCHDOG_JOB)] });
  assert.equal(await run(envFor({}), { fetchImpl: alone.fetchImpl, sleep: async () => {}, log: () => {} }), false);
  assert.deepEqual(posts(alone), []);
  const only = signWorld({ jobs: [job('gate'), job('build-mac'), job('build-win'), starved(SIGN_WATCHDOG_JOB)] });
  assert.equal(await run(envFor({}), { fetchImpl: only.fetchImpl, sleep: async () => {}, log: () => {} }), false);
  assert.deepEqual(posts(only), []);
  // On a CI run a job of that name gets no pardon.
  const ci = signWorld({ run: ciRun(42), jobs: [starved(), job(SIGN_WATCHDOG_JOB, { conclusion: 'failure' })] });
  assert.equal(await run(envFor({}), { fetchImpl: ci.fetchImpl, sleep: async () => {}, log: () => {} }), false);
});

test('no_second_sign_run_is_dispatched_while_one_for_the_tag_is_in_flight', async () => {
  const other = (over) => signRun({ id: 50, status: 'in_progress', event: 'workflow_dispatch', ...over });
  const paths = [['failure', signJobs()], ['cancelled', stoppedJobs()]];
  for (const [conclusion, jobs] of paths) {
    for (const status of ['queued', 'in_progress', 'waiting', 'pending', 'requested']) {
      const w = signWorld({ jobs, signRuns: [other({ status }), signRun({ status: 'completed' })] });
      const lines = [];
      assert.equal(await run(envFor({ RUN_CONCLUSION: conclusion }), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: (l) => lines.push(l) }), false, status);
      assert.deepEqual(posts(w), [], status);
      assert.equal(lines.length, 1);
      assert.match(lines[0], /another desktop sign run for desktop-v0\.2\.0-alpha\.33 is queued or in progress; nothing dispatched/);
    }
    // An older one counts too: the fresh run's gate would refuse beside it, and it may still publish the draft.
    const older = signWorld({ jobs, signRuns: [signRun({ status: 'completed' }), other({ id: 41 })] });
    assert.equal(await run(envFor({ RUN_CONCLUSION: conclusion }), { fetchImpl: older.fetchImpl, sleep: async () => {}, log: () => {} }), false, 'an older run of the tag');
    assert.deepEqual(posts(older), []);
    for (const [what, signRuns] of Object.entries({
      'a completed run of the tag': [signRun({ status: 'completed' }), other({ id: 41, status: 'completed' })],
      'the starved run itself, not yet shown as completed': [signRun({ status: 'in_progress' })],
      'a run of another tag': [signRun({ status: 'completed' }), other({ display_title: 'desktop sign desktop-v0.2.0-alpha.330' })],
    })) {
      const w = signWorld({ jobs, signRuns });
      assert.equal(await run(envFor({ RUN_CONCLUSION: conclusion }), { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), true, what);
      assert.equal(posts(w).length, 1, what);
    }
  }
});

test('an_unreadable_list_of_sign_runs_dispatches_nothing_and_fails_the_job', async () => {
  // A wrong second sign run is worse than a late one: a person looks.
  for (const [what, signRuns, message] of [
    ['refused', () => new Response('', { status: 403 }), /failed \(403\)/],
    ['down', () => new Response('', { status: 502 }), /failed \(502\)/],
    ['malformed', () => Response.json({ message: 'x' }), /list of desktop sign runs/],
  ]) {
    const w = signWorld({ jobs: stoppedJobs(), signRuns });
    await assert.rejects(run(cancelled, { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), message, what);
    assert.deepEqual(posts(w), [], what);
  }
  for (const bad of [null, {}, { id: 'x', status: 'queued', display_title: `desktop sign ${SIGN_TAG}` }]) {
    const w = signWorld({ jobs: stoppedJobs(), signRuns: [signRun({ status: 'completed' }), bad] });
    await assert.rejects(run(cancelled, { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), /list of desktop sign runs/);
    assert.deepEqual(posts(w), []);
  }
});

// ---------------------------------------------------------------- a sign run this tool dispatched starves too
// No workflow_run follows it, so its own starved-watchdog starts ci-rerun-starved.yml with its run id, just before it
// cancels the run. The id is a hint: everything is read from the API, and the count comes from GitHub's list of runs.
const BOT_ACTOR = { login: 'github-actions[bot]' };
const botRun = (over = {}) => signRun({ event: 'workflow_dispatch', actor: BOT_ACTOR, run_attempt: 1, status: 'completed', conclusion: 'cancelled', ...over });
const asked = (over = {}) => ({ GH_TOKEN: 't', GITHUB_REPOSITORY: 'o/r', GITHUB_EVENT_NAME: 'workflow_dispatch', ASKED_RUN_ID: '42', RUN_ID: '', RUN_ATTEMPT: '', RUN_CONCLUSION: '', DEFAULT_BRANCH: 'main', ...over });
const askedWorld = (over = {}) => signWorld({ run: botRun(), jobs: stoppedJobs(), signRuns: [botRun()], ...over });
/** Runs it on a clock that sleeping moves. */
const answer = async (w, env = asked(), random = () => 0.5) => {
  const clock = { now: Date.now(), slept: 0 };
  const lines = [];
  const done = await run(env, { fetchImpl: w.fetchImpl, sleep: async () => {}, log: (l) => lines.push(l), random, now: () => clock.now, sleep: async (ms) => { clock.now += ms; clock.slept += ms; } });
  return { done, clock, text: lines.join('\n') };
};
const FRESH = [{ ref: 'main', inputs: { tag: SIGN_TAG, release_run: '900' } }];

test('a_sign_run_the_tool_dispatched_is_answered_when_its_watchdog_asks', async () => {
  const w = askedWorld();
  const { done, text } = await answer(w);
  assert.equal(done, true);
  assert.deepEqual(w.bodies, FRESH);
  assert.deepEqual(posts(w), ['POST /repos/o/r/actions/workflows/desktop-sign.yml/dispatches']);
  assert.match(text, /number 2 of at most 20/);
});

test('the_answer_waits_until_the_run_that_asked_has_ended', async () => {
  let reads = 0;
  const w = askedWorld({ run: () => (++reads < 6 ? botRun({ status: 'in_progress', conclusion: null }) : botRun()) });
  const { done, clock } = await answer(w);
  assert.equal(done, true);
  assert.ok(clock.slept > 0);
  const last = w.calls.lastIndexOf('GET /repos/o/r/actions/runs/42');
  assert.ok(w.calls.slice(0, last).every((c) => c === 'GET /repos/o/r/actions/runs/42'), 'nothing else is read, or written, before the end');
  // A run that never ends (GitHub refused the cancel): nothing is dispatched, and the red job makes a person look.
  const stuck = askedWorld({ run: botRun({ status: 'in_progress', conclusion: null }) });
  await assert.rejects(answer(stuck), /run 42 .*still in_progress.*nothing dispatched/);
  assert.deepEqual(posts(stuck), []);
});

test('only_a_first_attempt_sign_run_that_the_tool_dispatched_may_ask', async () => {
  for (const [what, theRun] of [
    ['a person dispatched it', botRun({ actor: { login: 'someone' } })],
    ['no actor', botRun({ actor: null })],
    ['its end raises a workflow_run by itself', botRun({ event: 'workflow_run' })],
    ['a later attempt', botRun({ run_attempt: 2 })],
    ['a CI run', botRun({ path: '.github/workflows/server.yml' })],
    ['a title without a tag', botRun({ display_title: 'desktop sign main' })],
    ['a green run', botRun({ conclusion: 'success' })],
  ]) {
    const w = askedWorld({ run: theRun });
    assert.equal((await answer(w)).done, false, what);
    assert.deepEqual(posts(w), [], what);
  }
  await assert.rejects(answer(askedWorld({ run: botRun({ repository: { full_name: 'x/y' } }) })), /not a run of this repository/);
  for (const id of ['', '../7', '0', undefined]) await assert.rejects(answer(askedWorld(), asked({ ASKED_RUN_ID: id })), /ASKED_RUN_ID must be a run number/, String(id));
  // The end of such a run, should GitHub ever raise one, is not a second answer.
  const w = askedWorld();
  assert.equal(await run(cancelled, { fetchImpl: w.fetchImpl, sleep: async () => {}, log: () => {} }), false);
  assert.deepEqual(posts(w), []);
});

test('an_asked_answer_keeps_every_rule_of_the_first', async () => {
  for (const [what, jobs] of [
    ['no marker: a person cancelled it', stoppedJobs({ watchdog: watchdogJob({ steps: [step('Set up job')] }) })],
    ['the cancel was refused', stoppedJobs({ watchdog: refusedCancel() })],
    ['a real failure', stoppedJobs({ win: job('build-win', { conclusion: 'failure', steps: [step('Build the release binary', 'failure')] }) })],
    ['no build starved', stoppedJobs({ mac: job('build-mac') })],
    ['attach succeeded', stoppedJobs().map((j) => (j.name === 'attach' ? job('attach') : j))],
  ]) {
    const w = askedWorld({ jobs });
    assert.equal((await answer(w)).done, false, what);
    assert.deepEqual(posts(w), [], what);
  }
  for (const status of ['queued', 'in_progress', 'waiting', 'pending', 'requested']) {
    const w = askedWorld({ signRuns: [botRun(), botRun({ id: 7, status })] });
    assert.equal((await answer(w)).done, false, status);
    assert.deepEqual(posts(w), [], status);
  }
  const none = askedWorld({ releaseRuns: [] });
  await assert.rejects(answer(none), /no green desktop release run/);
  assert.deepEqual(posts(none), []);
});

test('a_run_that_a_newer_sign_run_of_the_tag_followed_is_not_answered_again', async () => {
  const w = askedWorld({ signRuns: [botRun({ id: 43 }), botRun()] });
  assert.equal((await answer(w)).done, false);
  assert.deepEqual(posts(w), []);
  const otherTag = askedWorld({ signRuns: [botRun({ id: 43, display_title: 'desktop sign desktop-v0.2.0-alpha.34' }), botRun()] });
  assert.equal((await answer(otherTag)).done, true);
});

test('a_tag_gets_at_most_twenty_fresh_sign_runs_counted_from_githubs_list', async () => {
  assert.equal(MAX_SIGN_DISPATCHES, 20);
  const older = (n, over = {}) => Array.from({ length: n }, (_, i) => botRun({ id: 41 - i, ...over }));
  const last = askedWorld({ signRuns: [botRun(), ...older(18)] }); // 19 so far
  assert.match((await answer(last)).text, /number 20 of at most 20/);
  assert.equal(posts(last).length, 1);
  const spent = askedWorld({ signRuns: [botRun(), ...older(19)] });
  const { done, text } = await answer(spent);
  assert.equal(done, false);
  assert.match(text, /20 fresh desktop sign runs.*a person dispatches/);
  assert.deepEqual(posts(spent), []);
  // The first answer, of a run the release started, counts by the same list.
  const first = signWorld({ signRuns: [signRun({ status: 'completed' }), ...older(20)] });
  assert.equal(await run(envFor({}), { fetchImpl: first.fetchImpl, sleep: async () => {}, log: () => {} }), false);
  assert.deepEqual(posts(first), []);
  // Not counted: a person's runs, the release's own, another tag's.
  const others = [...older(25, { actor: { login: 'someone' } }), ...older(25, { event: 'workflow_run' }), ...older(25, { display_title: 'desktop sign desktop-v0.2.0-alpha.32' })].map((r, i) => ({ ...r, id: 1000000 + i }));
  const free = askedWorld({ run: botRun({ id: 2000000 }), signRuns: [botRun({ id: 2000000 }), ...others] });
  assert.match((await answer(free, asked({ ASKED_RUN_ID: '2000000' }))).text, /number 2 of at most 20/);
});

test('the_count_reads_every_page_and_an_unreadable_one_dispatches_nothing', async () => {
  const paged = (pages) => (url) => {
    const page = url.searchParams.get('page');
    const answerOf = pages[Number(page) - 1];
    return answerOf instanceof Response ? answerOf : Response.json(signList(answerOf ?? [], pages.flatMap((p) => (Array.isArray(p) ? p : [])).length));
  };
  const filler = Array.from({ length: 99 }, (_, i) => botRun({ id: 5000 + i, display_title: 'desktop sign desktop-v0.2.0-alpha.32' }));
  const w = askedWorld({ signRuns: paged([[botRun(), ...filler], Array.from({ length: 19 }, (_, i) => botRun({ id: 41 - i }))]) });
  const { done, text } = await answer(w);
  assert.equal(done, false, text);
  assert.match(text, /20 fresh desktop sign runs/);
  for (const bad of [new Response('', { status: 403 }), new Response('{}', { status: 200 }), Response.json(signList([{ id: 'x', status: 'completed' }], 101))]) {
    const broken = askedWorld({ signRuns: paged([[botRun(), ...filler], bad]) });
    await assert.rejects(answer(broken), /403|malformed/);
    assert.deepEqual(posts(broken), []);
  }
  // A list with no end is not a count.
  const endless = askedWorld({ signRuns: () => Response.json(signList([botRun(), ...filler])) });
  await assert.rejects(answer(endless), /too long to count/);
  assert.deepEqual(posts(endless), []);
});

test('no_fresh_sign_run_a_day_after_the_green_release_run', async () => {
  const at = (ms) => [greenRelease({ run_started_at: new Date(Date.now() - ms).toISOString() })];
  for (const world of [(releaseRuns) => [askedWorld({ releaseRuns }), asked()], (releaseRuns) => [signWorld({ releaseRuns }), envFor({})]]) {
    const [young, env] = world(at(MAX_AGE_MS - 60000));
    assert.equal((await answer(young, env)).done, true);
    const [old] = world(at(MAX_AGE_MS + 1000));
    const { done, text } = await answer(old, env);
    assert.equal(done, false);
    assert.match(text, /more than 24 hours old/);
    assert.deepEqual(posts(old), []);
    const [bad] = world([greenRelease({ run_started_at: undefined })]);
    await assert.rejects(answer(bad, env), /malformed/);
    assert.deepEqual(posts(bad), []);
  }
});

// ---------------------------------------------------------------- review 1
test('a_list_of_sign_runs_that_is_not_whole_dispatches_nothing', async () => {
  // I1: a cut list counts too few runs, and hides one that is unfinished or newer.
  const whole = [botRun(), botRun({ id: 41 })];
  for (const [what, list, message] of [
    ['empty', signList([]), /does not hold the run/],
    ['without the run that is answered', signList([botRun({ id: 41 })]), /does not hold the run/],
    ['cut short', signList(whole, 60), /2 of 60/],
    ['more than it says', signList(whole, 1), /2 of 1/],
    ['no total', { workflow_runs: whole }, /malformed/],
    ['a total that is no count', signList(whole, '2'), /malformed/],
  ]) {
    for (const [env, over] of [[asked(), { run: botRun() }], [cancelled, {}]]) {
      const w = signWorld({ jobs: stoppedJobs(), signRuns: () => Response.json(list), ...over });
      await assert.rejects(answer(w, env), (error) => message.test(error.message) && /nothing dispatched/.test(error.message), what);
      assert.deepEqual(posts(w), [], what);
    }
  }
});

test('a_forks_runs_are_never_taken_for_ours', async () => {
  // I2: a pull request may give any workflow file another trigger and any run-name.
  const fork = { head_repository: { full_name: 'fork/r' } };
  const foreign = [
    botRun({ id: 43, event: 'pull_request', ...fork }), botRun({ id: 44, ...fork }),
    botRun({ id: 45, event: 'pull_request', head_repository: null }), botRun({ id: 46, event: 'pull_request' }),
  ];
  for (const status of ['completed', 'in_progress']) for (const run0 of foreign) {
    const w = askedWorld({ signRuns: [{ ...run0, status }, botRun()] });
    assert.equal((await answer(w)).done, true, `${run0.id} ${status}`);
  }
  // Nor its green "release" run, whichever way it differs from ours; the real one is taken, or none.
  for (const over of [fork, { head_repository: null }, { path: '.github/workflows/server.yml' }, { event: 'pull_request' }, { head_branch: 'x' }]) {
    // This API ignores the event filter, so the script's own look is what tells.
    const real = askedWorld();
    const listing = (runs) => async (url, init) => (url.pathname.endsWith('desktop-release.yml/runs') ? Response.json({ workflow_runs: runs }) : real.fetchImpl(url, init));
    assert.equal((await answer({ fetchImpl: listing([greenRelease({ id: 990, ...over }), greenRelease()]) })).done, true);
    assert.deepEqual(real.bodies, FRESH, JSON.stringify(over));
    await assert.rejects(answer({ fetchImpl: listing([greenRelease({ id: 990, ...over })]) }), /no green desktop release run/, JSON.stringify(over));
  }
  const byHand = askedWorld({ releaseRuns: [greenRelease({ event: 'workflow_dispatch' })] });
  assert.equal((await answer(byHand)).done, true, 'a release run started by hand from the tag');
});

test('only_known_good_words_are_no_failure', () => {
  const judge = (conclusion, over = {}) => shouldRerun({ attempt: 1, conclusion: 'failure', jobs: [starved(), job('go', { conclusion, ...over })] });
  for (const word of ['success', 'skipped', 'neutral']) assert.equal(judge(word), true, word);
  for (const word of ['failure', 'timed_out', 'cancelled', 'startup_failure', 'stale', 'action_required', 'a_new_word', '', null]) assert.equal(judge(word), false, String(word));
  assert.equal(judge(null, { status: 'in_progress' }), false, 'a job that has not ended');
  // The same for a sign run that its watchdog ended, but there a build cancelled at work is the watchdog's doing.
  for (const word of ['startup_failure', 'a_new_word', null]) assert.equal(signStarvedAndStopped(stoppedJobs({ win: job('build-win', { conclusion: word }) })), false, String(word));
});

test('a_forks_pull_request_gets_one_restart', async () => {
  const fork = { event: 'pull_request', head_repository: { full_name: 'fork/r' } };
  const first = ciWorld({ run: fork });
  assert.equal(await first.go(), true);
  assert.match(first.lines.join('\n'), /attempt 2 of at most 2/);
  const second = ciWorld({ run: fork, attempt: 2 });
  assert.equal(await second.go(), false);
  assert.deepEqual(written(second), []);
  assert.match(second.lines.join('\n'), /attempt 2 is the last one/);
  const own = ciWorld({ run: { event: 'pull_request' }, attempt: 2 });
  assert.equal(await own.go(), true);
});

test('a_second_look_after_a_random_pause_comes_before_the_dispatch', async () => {
  const sleeps = [];
  for (const random of [0, 0.5, 0.999]) sleeps.push((await answer(askedWorld(), asked(), () => random)).clock.slept);
  assert.ok(sleeps[0] >= 5000 && sleeps[2] <= 65000 && sleeps[0] < sleeps[1] && sleeps[1] < sleeps[2], sleeps.join());
  // Another run started during the pause, unfinished or already ended.
  for (const status of ['queued', 'completed']) for (const [env, first] of [[asked(), botRun()], [cancelled, signRun({ status: 'completed' })]]) {
    let looks = 0;
    const w = signWorld({ run: first, jobs: stoppedJobs(), signRuns: () => Response.json(signList(++looks === 1 ? [first] : [botRun({ id: 43, status, actor: { login: 'someone' } }), first])) });
    assert.equal((await answer(w, env)).done, false, status);
    assert.equal(looks, 2);
    assert.deepEqual(posts(w), [], status);
  }
});

test('a_cancel_that_the_watchdog_did_not_ask_for_is_a_persons', async () => {
  // M5: the marker is there, but the run was cancelled before the watchdog's own cancel had gone through.
  for (const [what, steps] of [
    ['its step was skipped', [step(SIGN_STARVED_MARKER), step(SIGN_CANCEL_STEP, 'skipped')]],
    ['its step was cancelled', [step(SIGN_STARVED_MARKER), step(SIGN_CANCEL_STEP, 'cancelled')]],
    ['its step is missing', [step(SIGN_STARVED_MARKER)]],
    ['its step had not ended', [step(SIGN_STARVED_MARKER), { name: SIGN_CANCEL_STEP, status: 'in_progress', conclusion: null }]],
  ]) {
    const w = askedWorld({ jobs: stoppedJobs({ watchdog: watchdogJob({ steps }) }) });
    assert.equal((await answer(w)).done, false, what);
    assert.deepEqual(posts(w), [], what);
  }
});

// ---------------------------------------------------------------- review 2
test('a_job_that_still_looks_unfinished_is_read_again_before_it_is_judged', async () => {
  // N2: this starts seconds after the run's end, and the list of jobs may lag.
  for (const [what, ended, expected] of [['green', job('go'), true], ['a real failure', job('go', { conclusion: 'failure' }), false]]) {
    let reads = 0;
    const slept = [];
    const w = ciWorld({ jobs: () => [starved(), ++reads < 4 ? late() : ended] });
    assert.equal(await w.go({}, { sleep: async (ms) => { slept.push(ms); } }), expected, what);
    assert.equal(reads, 4, what);
    assert.ok(slept.length === 3 && slept.every((ms) => ms >= 5000), slept.join());
    assert.equal(written(w).length, expected ? 1 : 0, what);
  }
  // It stays so: unclear, said aloud (the job is red), and not called a failure. Nothing is written, and it ends.
  let slept = 0;
  const w = ciWorld({ jobs: [starved(), late('::error::x')] });
  await assert.rejects(w.go({}, { sleep: async (ms) => { slept += ms; } }), (error) => /run 42: 1 job\(s\) still look unfinished.*unclear.*nothing re-run or dispatched/.test(error.message) && !error.message.includes('::'));
  assert.deepEqual(written(w), []);
  assert.ok(slept > 0 && slept <= 2 * 60000, String(slept));
  assert.ok(!w.lines.join('\n').includes('really failed'));
  // A sign run the same.
  let reads = 0;
  const sign = askedWorld({ jobs: () => (++reads < 3 ? stoppedJobs({ win: late('build-win') }) : stoppedJobs()) });
  assert.equal((await answer(sign)).done, true);
  const stuck = askedWorld({ jobs: stoppedJobs({ win: late('build-win') }) });
  await assert.rejects(answer(stuck), /unclear/);
  assert.deepEqual(posts(stuck), []);
});

test('an_unclear_sign_run_counts_as_it_does_at_the_gate', async () => {
  // N3: only a run that itself says it is foreign is left out.
  const unclear = [
    { event: 'workflow_run', head_repository: null }, { event: null }, { event: undefined, head_repository: undefined }, { head_repository: {} },
    { display_title: null }, { path: undefined },
  ];
  for (const over of unclear) {
    const older = askedWorld({ signRuns: [botRun(), botRun({ id: 7, status: 'waiting', ...over })] });
    assert.equal((await answer(older)).done, false, `unfinished ${JSON.stringify(over)}`);
    const newer = askedWorld({ signRuns: [botRun({ id: 43, ...over }), botRun()] });
    assert.equal((await answer(newer)).done, false, `newer ${JSON.stringify(over)}`);
    assert.deepEqual([posts(older), posts(newer)], [[], []]);
  }
  // And towards the limit, unless it clearly is a person's or the release's own.
  const full = (over) => askedWorld({ signRuns: [botRun(), ...Array.from({ length: 19 }, (_, i) => botRun({ id: 41 - i, ...over }))] });
  for (const over of [{ head_repository: null }, { event: null }, { actor: null }, { actor: {} }]) assert.equal((await answer(full(over))).done, false, JSON.stringify(over));
  for (const over of [{ actor: { login: 'someone' }, head_repository: null }, { event: 'workflow_run', actor: null }]) assert.equal((await answer(full(over))).done, true, JSON.stringify(over));
});
