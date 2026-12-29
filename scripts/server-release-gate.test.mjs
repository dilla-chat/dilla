import { test } from 'node:test';
import assert from 'node:assert/strict';
import { MAX_ATTEMPTS } from './ci-rerun-starved.mjs';
import { run, botJobState, BOT_JOBS, BOUND_MS, RERUN_BOUND_MS, SKIPPED_JOB } from './server-release-gate.mjs';
import { BOT_SHARDS } from './ci-areas.mjs';
import { ISSUE_TITLE, ISSUE_LABEL } from './ci-nightly-issue.mjs';

const SHA = 'a'.repeat(40), OTHER = 'b'.repeat(40), TWIN = 'c'.repeat(40);
const TREE = 'e'.repeat(40), OTHER_TREE = 'f'.repeat(40);
const TAG = 'desktop-gpui-v0.2.0-alpha.7';
const envFor = (over) => ({ GH_TOKEN: 't', GITHUB_REPOSITORY: 'o/r', ...over });
const desktopEnv = (over) => envFor({ RELEASE_TAG: TAG, ...over });
const serverRun = (over = {}) => ({
  id: 77, run_number: 5, name: 'server', path: '.github/workflows/server.yml', event: 'push', head_branch: 'main', head_sha: SHA,
  display_title: 'server', created_at: '2026-11-18T00:00:00Z',
  status: 'completed', conclusion: 'success', repository: { full_name: 'o/r' }, head_repository: { full_name: 'o/r' }, ...over,
});
// GitHub reports desktop-gpui.yml's run-name in `name`, so `name` equals the tiered `display_title` (the real shape).
const gpuiRun = (over = {}) => {
  const title = 'display_title' in over ? over.display_title : 'desktop-gpui [nightly]';
  return serverRun({ name: title, path: '.github/workflows/desktop-gpui.yml', display_title: title, event: 'schedule', ...over });
};
// Attempt-1 jobs of a run: one that really ran and failed, one green, one GitHub never gave a runner.
const realFailedJob = (id) => ({ id, name: 'build', status: 'completed', conclusion: 'failure', runner_name: 'runner-1', steps: [{ name: 'compile' }] });
const greenJob = (id) => ({ id, name: 'test', status: 'completed', conclusion: 'success', runner_name: 'runner-2', steps: [{ name: 'run' }] });
const starvedJob = (id, runner_name = null) => ({ id, name: 'gpui-mac-package', status: 'completed', conclusion: 'cancelled', runner_name, steps: [] });
const inProgress = (r) => ({ ...r, status: 'in_progress', conclusion: null });
const queued = serverRun({ status: 'queued', conclusion: null });

/**
 * A fake GitHub. `state.runs` are all runs of every workflow; a workflow listing answers like the API (by file, and the
 * query's event and head_sha), `state.trees` maps a commit to its tree, `state.jobs` a run id to its jobs (a name is a
 * green completed job; an object is the job as given), and a run without an entry has two green Bot jobs,
 * `state.issues` are the open issues. A dispatch is recorded and handed to `state.onDispatch`. `state.status` overrides
 * a path's answer with an HTTP status.
 */
function fakeGithub(over = {}) {
  const state = { runs: [], trees: { [SHA]: TREE, [OTHER]: OTHER_TREE, [TWIN]: TREE }, jobs: {}, attemptJobs: {}, issues: [], dispatches: [], reruns: [], seen: [], status: {}, onDispatch: () => {}, onRerun: () => {}, ...over };
  state.fetchImpl = async (url, init = {}) => {
    const key = `${url.pathname}${url.search}`;
    const method = init.method ?? 'GET';
    state.seen.push(`${method} ${key}`);
    if (Object.hasOwn(state.status, url.pathname)) return new Response('', { status: state.status[url.pathname] });
    const p = url.pathname, q = url.searchParams;
    let m;
    if (method === 'POST' && (m = /^\/repos\/o\/r\/actions\/workflows\/([\w.-]+)\/dispatches$/.exec(p))) {
      const body = JSON.parse(init.body);
      state.dispatches.push({ file: m[1], body });
      state.onDispatch(state, body);
      return new Response(null, { status: 204 });
    }
    if (method === 'POST' && (m = /^\/repos\/o\/r\/actions\/runs\/(\d+)\/rerun-failed-jobs$/.exec(p))) {
      state.reruns.push(m[1]);
      state.onRerun(state, m[1]);
      return state.emptyRerunBody ? new Response(null, { status: 201 }) : Response.json({}, { status: 201 });
    }
    if (method !== 'GET') return new Response('', { status: 405 });
    if ((m = /^\/repos\/o\/r\/actions\/runs\/(\d+)\/attempts\/(\d+)\/jobs$/.exec(p))) {
      const jobs = state.attemptJobs[`${m[1]}/${m[2]}`] ?? state.attemptJobs[m[1]] ?? [realFailedJob(1)];
      return Response.json({ total_count: jobs.length, jobs });
    }
    if ((m = /^\/repos\/o\/r\/actions\/workflows\/([\w.-]+)\/runs$/.exec(p))) {
      const runs = state.runs.filter((r) => r.path === `.github/workflows/${m[1]}`
        && (!q.get('event') || r.event === q.get('event')) && (!q.get('head_sha') || r.head_sha === q.get('head_sha')));
      return Response.json({ total_count: runs.length, workflow_runs: runs.map((r) => ({ ...r })) });
    }
    if ((m = /^\/repos\/o\/r\/actions\/runs\/(\d+)\/jobs$/.exec(p))) {
      const listed = state.jobs[m[1]] ?? ['same-tree: ran', 'build', ...BOT_JOBS];
      const jobs = listed.map((job, i) => (typeof job === 'string' ? { id: i + 1, name: job, status: 'completed', conclusion: 'success' } : { id: i + 1, ...job }));
      return Response.json({ total_count: jobs.length, jobs });
    }
    if ((m = /^\/repos\/o\/r\/actions\/runs\/(\d+)$/.exec(p))) {
      const found = state.runs.find((r) => String(r.id) === m[1]);
      return found ? Response.json({ ...found }) : new Response('', { status: 404 });
    }
    if ((m = /^\/repos\/o\/r\/git\/commits\/([a-f0-9]{40})$/.exec(p))) {
      return Object.hasOwn(state.trees, m[1]) ? Response.json({ sha: m[1], tree: { sha: state.trees[m[1]] } }) : new Response('', { status: 404 });
    }
    if (p === '/repos/o/r/issues') return Response.json(state.issues.filter((i) => i.labels.some((l) => l.name === q.get('labels'))));
    return new Response('', { status: 404 });
  };
  return state;
}

// A fake clock: sleeping advances it at once (and runs `onSleep`), so polls and the bound cost no real time.
const clocked = (gh, { onSleep = () => {}, lines = [] } = {}) => {
  const clock = { now: Date.parse('2026-11-18T12:00:00Z'), sleeps: [] };
  const options = {
    fetchImpl: gh.fetchImpl, now: () => clock.now, log: (l) => lines.push(l),
    sleep: async (ms) => { clock.sleeps.push(ms); clock.now += ms; onSleep(clock); },
  };
  return { clock, options, lines };
};
const desktop = (options) => ({ ...options, workflow: 'desktop-gpui' });
const iso = (ms) => new Date(ms).toISOString();

// ---------------------------------------------------------------- the server gate

test('theServerGateAcceptsOnlyFullMainOrDispatchRuns', async () => {
  // A push run on main (this commit, or another with the same tree) and a dispatch run are accepted.
  for (const run0 of [serverRun(), serverRun({ head_sha: TWIN }), serverRun({ event: 'workflow_dispatch', head_sha: TWIN })]) {
    const gh = fakeGithub({ runs: [run0] });
    const { options } = clocked(gh);
    const found = await run(envFor({}), SHA, options);
    assert.equal(found.id, 77, JSON.stringify(run0));
    assert.ok(gh.seen.every((s) => !s.startsWith('POST')), 'the server gate never dispatches');
  }
  // A green pull_request run on the tree, a push on another branch and a schedule run are not.
  for (const run0 of [serverRun({ head_sha: TWIN, event: 'pull_request', head_branch: 'feature' }), serverRun({ event: 'pull_request', head_branch: 'feature' }), serverRun({ head_branch: 'feature' }), serverRun({ event: 'schedule' })]) {
    const { options } = clocked(fakeGithub({ runs: [run0] }));
    await assert.rejects(() => run(envFor({}), SHA, options), /There is no green server run/, JSON.stringify(run0));
  }
  // Beside a green PR run, the main push is the one taken, even when the PR run is newer.
  const gh = fakeGithub({ runs: [serverRun({ id: 90, run_number: 9, event: 'pull_request', head_branch: 'feature' }), serverRun()] });
  assert.equal((await run(envFor({}), SHA, clocked(gh).options)).id, 77);
});

test('aGreenPrRunAloneIsNeverAcceptedTheGateWaitsForTheMainPush', async () => {
  // Only a green PR run on the tree: refused at once, never accepted.
  const lone = clocked(fakeGithub({ runs: [serverRun({ id: 90, event: 'pull_request', head_branch: 'feature' })] }));
  await assert.rejects(() => run(envFor({}), SHA, lone.options), /There is no green server run/);
  assert.deepEqual(lone.clock.sleeps, []);
  // A green PR run beside the main push still in progress: it waits for the push, and takes it once green.
  const pending = serverRun({ status: 'in_progress', conclusion: null });
  const gh = fakeGithub({ runs: [serverRun({ id: 90, run_number: 9, event: 'pull_request', head_branch: 'feature' }), pending] });
  const { options, clock } = clocked(gh, { onSleep: () => Object.assign(pending, { status: 'completed', conclusion: 'success' }) });
  assert.equal((await run(envFor({}), SHA, options)).id, 77);
  assert.deepEqual(clock.sleeps, [30000]);
  // A red PR run never refuses either: the main push decides.
  const red = clocked(fakeGithub({ runs: [serverRun({ id: 91, run_number: 9, event: 'pull_request', head_branch: 'feature', conclusion: 'failure' }), serverRun()] }));
  assert.equal((await run(envFor({}), SHA, red.options)).id, 77);
});

test('the server gate names the newest green run on the tree by run_number', async () => {
  const gh = fakeGithub({ runs: [serverRun({ id: 70, run_number: 4 }), serverRun(), serverRun({ id: 60, run_number: 3, head_sha: TWIN })] });
  const { options } = clocked(gh);
  assert.equal((await run(envFor({}), SHA, options)).id, 77);
});

test('the tree lookup is cached per commit within one gate run', async () => {
  const gh = fakeGithub({ runs: [serverRun({ id: 70, run_number: 4, head_sha: TWIN }), serverRun({ id: 71, run_number: 6, head_sha: TWIN, conclusion: null, status: 'queued' })] });
  const { options } = clocked(gh);
  await run(envFor({}), SHA, options);
  const lookups = gh.seen.filter((s) => s.includes('/git/commits/'));
  assert.deepEqual(lookups.toSorted(), [`GET /repos/o/r/git/commits/${SHA}`, `GET /repos/o/r/git/commits/${TWIN}`]);
});

test('aDifferentTreeNeverCounts', async () => {
  const gh = fakeGithub({ runs: [serverRun({ head_sha: OTHER })] });
  await assert.rejects(run(envFor({}), SHA, clocked(gh).options), /no green server run on the tree/);
  // Nor for desktop-gpui: a green nightly on another tree is not taken; the gate dispatches instead.
  const dgh = fakeGithub({ runs: [gpuiRun({ head_sha: OTHER })] });
  const { options } = clocked(dgh);
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)));
  assert.equal(dgh.dispatches.length, 1);
});

test('aSkippedRunNeverCounts', async () => {
  // A main push covered by a PR run concludes success with a job named `same-tree: skipped`; it proves nothing.
  const skipped = serverRun({ id: 90, run_number: 9 });
  const gh = fakeGithub({ runs: [skipped], jobs: { 90: [SKIPPED_JOB] } });
  await assert.rejects(run(envFor({}), SHA, clocked(gh).options), /no green server run on the tree/);
  assert.ok(gh.seen.includes('GET /repos/o/r/actions/runs/90/jobs?filter=all&per_page=30&page=1'), gh.seen.join('\n'));
  // Beside a real green run, the skipped one is passed over.
  const both = fakeGithub({ runs: [skipped, serverRun({ id: 80, run_number: 8 })], jobs: { 90: ['same-tree: skipped'] } });
  assert.equal((await run(envFor({}), SHA, clocked(both).options)).id, 80);
  // desktop-gpui: even a [nightly]-titled green run with the job never counts.
  const dgh = fakeGithub({ runs: [gpuiRun({ id: 91 })], jobs: { 91: ['build', SKIPPED_JOB] } });
  const { options } = clocked(dgh);
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)));
  assert.equal(dgh.dispatches.length, 1);
});

test('a skipped job on a later page of the jobs still counts', async () => {
  const names = [...Array.from({ length: 150 }, (_, i) => `job ${i}`), SKIPPED_JOB];
  const gh = fakeGithub({ runs: [serverRun()] });
  const base = gh.fetchImpl;
  gh.fetchImpl = async (url, init) => {
    if (url.pathname === '/repos/o/r/actions/runs/77/jobs') {
      const page = Number(url.searchParams.get('page'));
      const size = Number(url.searchParams.get('per_page'));
      gh.seen.push(`GET ${url.pathname}${url.search}`);
      return Response.json({ total_count: names.length, jobs: names.map((name, i) => ({ id: i + 1, name })).slice((page - 1) * size, page * size) });
    }
    return base(url, init);
  };
  await assert.rejects(run(envFor({}), SHA, clocked(gh).options), /no green server run on the tree/);
});

test('a run of 11 attempts whose long pages are a 502 is still judged by every job', async () => {
  // Run 52301644812 stopped alpha.50: GitHub could not make a page of 100 of its 165 jobs in 10 s, 8 times of 8.
  const listing = (names, total = names.length) => {
    const gh = fakeGithub({ runs: [serverRun()] });
    const base = gh.fetchImpl;
    gh.fetchImpl = async (url, init) => {
      if (url.pathname !== '/repos/o/r/actions/runs/77/jobs') return base(url, init);
      const size = Number(url.searchParams.get('per_page'));
      const page = Number(url.searchParams.get('page'));
      if (size > 10) return new Response('', { status: 502 });
      return Response.json({ total_count: total, jobs: names.map((name, i) => ({ id: i + 1, name })).slice((page - 1) * size, page * size) });
    };
    return run(envFor({}), SHA, clocked(gh).options);
  };
  const names = Array.from({ length: 165 }, (_, i) => `job ${i}`);
  assert.equal((await listing(names)).id, 77);
  await assert.rejects(listing([...names, SKIPPED_JOB]), /no green server run on the tree/);
  await assert.rejects(listing(names, 166), /cannot list every job of .*runs\/77\/jobs/);
});

test('a finished run whose job list is empty is refused by both gates, never green', async () => {
  const gh = fakeGithub({ runs: [serverRun()], jobs: { 77: [] } });
  await assert.rejects(run(envFor({}), SHA, clocked(gh).options), /cannot list every job/);
  // Not even with main's push proof beside it, and nothing is dispatched on a list that is nonsense.
  const dgh = fakeGithub({ runs: [gpuiRun({ id: 91 })], jobs: { 91: [] } });
  await assert.rejects(run(desktopEnv({}), SHA, desktop(clocked(dgh).options)), /cannot list every job/);
  assert.equal(dgh.dispatches.length, 0);
});

test('the server gate refuses a tree without a green server run', async () => {
  await assert.rejects(run(envFor({}), SHA, clocked(fakeGithub()).options), /no green server run on the tree/);
  for (const bad of [{ conclusion: 'failure' }, { conclusion: 'cancelled' }]) {
    await assert.rejects(run(envFor({}), SHA, clocked(fakeGithub({ runs: [serverRun(bad)] })).options), /no green server run on the tree/, JSON.stringify(bad));
  }
});

test('a green desktop run does not satisfy the server gate', async () => {
  const desktopRun = serverRun({ id: 88, run_number: 9, name: 'desktop', path: '.github/workflows/desktop-gpui.yml' });
  // Listed under the server workflow's listing (whatever the API returned) a run of another path is still not a server run.
  await assert.rejects(run(envFor({}), SHA, clocked(fakeGithub({ runs: [desktopRun] })).options), /no green server run/);
  const gh = fakeGithub({ runs: [serverRun({ path: '.github/workflows/desktop-ci.yml', name: 'desktop' })] });
  await assert.rejects(run(envFor({}), SHA, clocked(gh).options));
  assert.ok(gh.seen.every((key) => !key.includes('desktop-ci.yml')), gh.seen.join('\n'));
});

test('a run of another workflow path or a fork head repository is refused', async () => {
  for (const bad of [{ path: '.github/workflows/other.yml' }, { head_repository: { full_name: 'fork/r' } }, { repository: { full_name: 'fork/r' } }, { head_repository: null }]) {
    const gh = fakeGithub({ runs: [serverRun(bad)] });
    // The fake lists by path; a run under another path is returned under server.yml's listing to prove the gate re-checks.
    const base = gh.fetchImpl;
    gh.fetchImpl = async (url, init) => (url.pathname.endsWith('/server.yml/runs') ? Response.json({ workflow_runs: gh.runs }) : base(url, init));
    await assert.rejects(run(envFor({}), SHA, clocked(gh).options), /no green server run/, JSON.stringify(bad));
  }
});

test('the SHA and the environment are validated before any request', async () => {
  const fetchImpl = async () => assert.fail('must not call the API');
  const opts = { fetchImpl, sleep: async () => {}, log: () => {} };
  await assert.rejects(run(envFor({}), 'not-a-sha', opts), /sha/i);
  await assert.rejects(run(envFor({}), SHA.toUpperCase(), opts), /sha/i);
  await assert.rejects(run(envFor({ GH_TOKEN: '' }), SHA, opts), /GH_TOKEN/);
  await assert.rejects(run(envFor({ GITHUB_REPOSITORY: 'no-slash' }), SHA, opts), /GITHUB_REPOSITORY/);
  await assert.rejects(run(desktopEnv({ RELEASE_TAG: 'a tag; rm -rf' }), SHA, { ...opts, workflow: 'desktop-gpui' }), /RELEASE_TAG/);
});

test('a 5xx on a GET is retried, a 4xx is not, and redirects are refused', async () => {
  const gh = fakeGithub({ runs: [serverRun()] });
  let calls = 0;
  const redirects = [];
  const flaky = async (url, init) => {
    calls++; redirects.push(init.redirect);
    return calls === 1 ? new Response('', { status: 502 }) : gh.fetchImpl(url, init);
  };
  assert.equal((await run(envFor({}), SHA, { ...clocked(gh).options, fetchImpl: flaky })).id, 77);
  assert.ok(redirects.every((r) => r === 'error'));
  calls = 0;
  await assert.rejects(run(envFor({}), SHA, { ...clocked(gh).options, fetchImpl: async () => { calls++; return new Response('', { status: 403 }); } }), /403/);
  assert.equal(calls, 1);
});

test('the token never reaches the log or an error', async () => {
  const lines = [];
  await assert.rejects(
    run(envFor({ GH_TOKEN: 'secret-token' }), SHA, { fetchImpl: async () => new Response('', { status: 403 }), sleep: async () => {}, log: (l) => lines.push(l) }),
    (e) => !e.message.includes('secret-token'),
  );
  assert.ok(lines.every((l) => !l.includes('secret-token')));
});

test('an in-flight server run that later succeeds is waited for, polling every 30 s', async () => {
  const gh = fakeGithub({ runs: [queued] });
  let polls = 0;
  const { clock, options, lines } = clocked(gh, { onSleep: () => {
    polls++;
    gh.runs = [polls < 3 ? inProgress(serverRun()) : serverRun()];
  } });
  const found = await run(envFor({}), SHA, options);
  assert.equal(found.id, 77);
  assert.deepEqual(clock.sleeps, [30000, 30000, 30000]);
  assert.ok(lines.some((l) => /in_progress/.test(l) && /waiting/.test(l)), lines.join('\n'));
});

test('an in-flight server run that later fails is refused at once when it completes', async () => {
  const gh = fakeGithub({ runs: [inProgress(serverRun())] });
  const { clock, options } = clocked(gh, { onSleep: () => { gh.runs = [serverRun({ conclusion: 'failure' })]; } });
  await assert.rejects(run(envFor({}), SHA, options), /concluded failure/);
  assert.deepEqual(clock.sleeps, [30000]);
});

// Three things end main's run as cancelled: a later push while it waits its turn, its ci-watchdog after a failed job (run
// 51756321181 ended so), and a person. The refusal names all three and leaves the way on to the document.
test('a_cancelled_server_run_is_refused_with_the_way_on', async () => {
  const refused = (conclusion) => run(envFor({}), SHA, clocked(fakeGithub({ runs: [serverRun({ conclusion })] })).options);
  await assert.rejects(refused('cancelled'), (error) => {
    assert.match(error.message, /run \d+ \(#\d+\) concluded cancelled \(a later push to main replaced it while it waited, its ci-watchdog stopped it after a failed job, or a person cancelled it\): see which, then docs\/dev\/testing\.md, "When the gate refuses"/);
    assert.doesNotMatch(error.message, /re-?run|move|delete/i);
    return true;
  });
  await assert.rejects(refused('failure'), (error) => !/watchdog/.test(error.message));
});

test('a completed non-green server run on the tree is refused at once, even beside an in-flight one', async () => {
  for (const conclusion of ['failure', 'cancelled', 'timed_out']) {
    const gh = fakeGithub({ runs: [inProgress(serverRun()), serverRun({ id: 70, run_number: 4, conclusion, head_sha: TWIN })] });
    const { clock, options } = clocked(gh);
    await assert.rejects(run(envFor({}), SHA, options), new RegExp(`concluded ${conclusion}`), conclusion);
    assert.deepEqual(clock.sleeps, [], conclusion);
  }
});

test('theWaitIsBoundedAt150Minutes', async () => {
  assert.equal(BOUND_MS, 150 * 60 * 1000);
  const gh = fakeGithub({ runs: [inProgress(serverRun())] });
  const { clock, options } = clocked(gh);
  const started = clock.now;
  await assert.rejects(run(envFor({}), SHA, options), /still in_progress after 150 min/);
  assert.ok(clock.now - started <= BOUND_MS, `waited ${clock.now - started} ms`);
  assert.equal(clock.sleeps.length, 300);
  assert.ok(clock.sleeps.every((ms) => ms === 30000));
  // The desktop gate's dispatched run is held to the same bound.
  const dgh = fakeGithub();
  const d = clocked(dgh);
  dgh.onDispatch = (s) => s.runs.push(inProgress(releaseRun(d.clock)));
  const dstart = d.clock.now;
  await assert.rejects(run(desktopEnv({}), SHA, desktop(d.options)), /still in_progress after 150 min/);
  assert.ok(d.clock.now - dstart <= BOUND_MS);
});

test('the poll interval and the bound are injectable', async () => {
  const gh = fakeGithub({ runs: [inProgress(serverRun())] });
  const { clock, options } = clocked(gh);
  await assert.rejects(run(envFor({}), SHA, { ...options, pollMs: 1000, boundMs: 5000 }), /still in_progress after/);
  assert.deepEqual(clock.sleeps, [1000, 1000, 1000, 1000, 1000]);
});

test('no server run at all on the tree is refused at once, without waiting', async () => {
  const { clock, options } = clocked(fakeGithub());
  await assert.rejects(run(envFor({}), SHA, options), /no green server run on the tree/);
  assert.deepEqual(clock.sleeps, []);
});

test('an in-flight run that is not a server run on the tree is not waited for', async () => {
  for (const bad of [{ head_sha: OTHER }, { path: '.github/workflows/desktop-gpui.yml' }, { head_repository: { full_name: 'fork/r' } }]) {
    const gh = fakeGithub({ runs: [inProgress(serverRun(bad))] });
    const { clock, options } = clocked(gh);
    await assert.rejects(run(envFor({}), SHA, options), /no green server run on the tree/, JSON.stringify(bad));
    assert.deepEqual(clock.sleeps, [], JSON.stringify(bad));
  }
});

test('an unknown gated workflow is refused before any request', async () => {
  const gh = fakeGithub();
  await assert.rejects(run(envFor({}), SHA, { ...clocked(gh).options, workflow: 'other' }), /Unknown gated workflow/);
  assert.deepEqual(gh.seen, []);
});

// ---------------------------------------------------------------- the desktop-gpui gate

// A dispatched release run, as GitHub creates it: workflow_dispatch on the tag, titled [release], created now.
const releaseRun = (clock, over = {}) => gpuiRun({ id: 500, run_number: 50, run_attempt: 1, event: 'workflow_dispatch', head_branch: TAG, display_title: 'desktop-gpui [release]', created_at: iso(clock.now), ...over });

test('theGateAcceptsANightlyRunOnTheSameTree', async () => {
  // Last night's schedule run on main, at another commit with the same tree.
  const gh = fakeGithub({ runs: [gpuiRun({ head_sha: TWIN })] });
  const { options } = clocked(gh);
  const found = await run(desktopEnv({}), SHA, desktop(options));
  assert.equal(found.id, 77);
  assert.deepEqual(gh.dispatches, []);
  // A manual nightly or an earlier release run on the tree counts too.
  for (const over of [{ event: 'workflow_dispatch' }, { event: 'workflow_dispatch', display_title: 'desktop-gpui [release]', head_branch: TAG }]) {
    const g = fakeGithub({ runs: [gpuiRun(over)] });
    assert.equal((await run(desktopEnv({}), SHA, desktop(clocked(g).options))).id, 77, JSON.stringify(over));
    assert.deepEqual(g.dispatches, []);
  }
});

test('a_real_shaped_tier_run_is_accepted', async () => {
  // GitHub sends run 45343271392 with name == display_title == 'desktop-gpui [nightly]'.
  const real = gpuiRun({ head_sha: TWIN });
  assert.equal(real.name, 'desktop-gpui [nightly]');
  const gh = fakeGithub({ runs: [real] });
  assert.equal((await run(desktopEnv({}), SHA, desktop(clocked(gh).options))).id, 77);
  assert.deepEqual(gh.dispatches, []);
  // A dispatched run named 'desktop-gpui [release]' is the one the gate follows.
  const g = fakeGithub();
  const c = clocked(g);
  g.onDispatch = (s) => s.runs.push(releaseRun(c.clock));
  assert.equal(releaseRun(c.clock).name, 'desktop-gpui [release]');
  assert.equal((await run(desktopEnv({}), SHA, desktop(c.options))).id, 500);
  assert.equal(g.dispatches.length, 1);
});

test('a forged tier title on another workflow path or a fork is refused', async () => {
  for (const bad of [{ path: '.github/workflows/other.yml' }, { head_repository: { full_name: 'fork/r' } }, { repository: { full_name: 'fork/r' } }]) {
    const g = fakeGithub({ runs: [gpuiRun({ head_sha: TWIN, ...bad })] });
    const base = g.fetchImpl;
    g.fetchImpl = async (url, init) => (url.pathname.endsWith('/desktop-gpui.yml/runs') ? Response.json({ workflow_runs: g.runs }) : base(url, init));
    const c = clocked(g);
    g.onDispatch = (s) => s.runs.push(releaseRun(c.clock));
    assert.equal((await run(desktopEnv({}), SHA, desktop(c.options))).id, 500, JSON.stringify(bad));
    assert.equal(g.dispatches.length, 1, JSON.stringify(bad));
  }
});

test('theGateNeverAcceptsAPrTierRun', async () => {
  // A green [pr] run on exactly the tagged commit (a main push) is not enough: the gate dispatches a release-tier run.
  const gh = fakeGithub({ runs: [gpuiRun({ display_title: 'desktop-gpui [pr]', event: 'push' }), gpuiRun({ id: 78, run_number: 6, display_title: 'desktop-gpui [pr]', event: 'pull_request', head_sha: TWIN })] });
  const { clock, options } = clocked(gh);
  gh.onDispatch = (s) => s.runs.push(releaseRun(clock));
  const found = await run(desktopEnv({}), SHA, desktop(options));
  assert.equal(found.id, 500);
  assert.equal(gh.dispatches.length, 1);
  // A [pr] or untitled run that a forged title cannot pass for nightly: the title must be exactly the tier's.
  for (const display_title of ['desktop-gpui [pr]', 'desktop-gpui [skipped]', 'my [nightly]', 'desktop-gpui [nightly] ', undefined]) {
    const g = fakeGithub({ runs: [gpuiRun({ display_title })] });
    const c = clocked(g);
    g.onDispatch = (s) => s.runs.push(releaseRun(c.clock));
    assert.equal((await run(desktopEnv({}), SHA, desktop(c.options))).id, 500, String(display_title));
    assert.equal(g.dispatches.length, 1, String(display_title));
  }
  // A [nightly] title on a push or pull_request event is not a nightly.
  const forged = fakeGithub({ runs: [gpuiRun({ event: 'push' }), gpuiRun({ id: 79, run_number: 7, event: 'pull_request' })] });
  const f = clocked(forged);
  forged.onDispatch = (s) => s.runs.push(releaseRun(f.clock));
  assert.equal((await run(desktopEnv({}), SHA, desktop(f.options))).id, 500);
});

test('anOpenNightlyIssueBlocksTheGate', async () => {
  const issue = { number: 3, title: ISSUE_TITLE, labels: [{ name: ISSUE_LABEL }] };
  const gh = fakeGithub({ runs: [gpuiRun()], issues: [issue] });
  await assert.rejects(run(desktopEnv({}), SHA, desktop(clocked(gh).options)), /issue #3 "nightly desktop-gpui red" \(label ci-nightly\) is open/);
  assert.deepEqual(gh.dispatches, []);
  assert.ok(gh.seen.includes(`GET /repos/o/r/issues?labels=${ISSUE_LABEL}&state=open&per_page=100`), gh.seen.join('\n'));
  // A pull request carrying the label is not the issue.
  const pr = fakeGithub({ runs: [gpuiRun()], issues: [{ ...issue, pull_request: {} }] });
  assert.equal((await run(desktopEnv({}), SHA, desktop(clocked(pr).options))).id, 77);
  // An issue that opens while the gate waits for its release run still blocks it.
  const late = fakeGithub();
  const c = clocked(late, { onSleep: () => {
    const r = late.runs.find((x) => x.id === 500);
    if (r) { Object.assign(r, { status: 'completed', conclusion: 'success' }); late.issues = [issue]; }
  } });
  late.onDispatch = (s) => s.runs.push(inProgress(releaseRun(c.clock)));
  await assert.rejects(run(desktopEnv({}), SHA, desktop(c.options)), /nightly desktop-gpui red/);
  // The issues listing failing is a refusal, never a pass.
  const broken = fakeGithub({ runs: [gpuiRun()], status: { '/repos/o/r/issues': 403 } });
  await assert.rejects(run(desktopEnv({}), SHA, desktop(clocked(broken).options)), /403/);
});

test('aNightlyThatTurnsRedWhileWaitingIsNotFollowedByADispatch', async () => {
  // A nightly run in progress when the gate starts fails while the gate waits and opens the issue: with no green run
  // left the gate would dispatch a ~2 h release run, so it checks the issue once more right before dispatching.
  const issue = { number: 3, title: ISSUE_TITLE, labels: [{ name: ISSUE_LABEL }] };
  const gh = fakeGithub({ runs: [inProgress(gpuiRun())] });
  const { options } = clocked(gh, { onSleep: () => { Object.assign(gh.runs[0], { status: 'completed', conclusion: 'failure' }); gh.issues = [issue]; } });
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)), /issue #3 "nightly desktop-gpui red" \(label ci-nightly\) is open/);
  assert.deepEqual(gh.dispatches, []);
});

test('theGateDispatchesAReleaseRunAndWaitsForIt', async () => {
  // An older release dispatch run on the same commit (red, from an hour ago) first shows up in the listing only after
  // the dispatch, while the new run has not appeared yet: its creation time rules it out.
  const gh = fakeGithub();
  let polls = 0;
  const { clock, options } = clocked(gh, { onSleep: () => {
    polls++;
    const r = gh.runs.find((x) => x.id === 500);
    if (polls === 2) gh.runs.push(inProgress(releaseRun(clock)));
    if (r && polls === 5) Object.assign(r, { status: 'completed', conclusion: 'success' });
  } });
  gh.onDispatch = (s) => s.runs.push(releaseRun(clock, { id: 400, run_number: 40, conclusion: 'failure', created_at: iso(clock.now - 3600000) }));
  // GitHub creates the run a little after the 204; the gate polls the listing until it appears.
  const found = await run(desktopEnv({}), SHA, desktop(options));
  assert.equal(found.id, 500);
  assert.deepEqual(gh.dispatches, [{ file: 'desktop-gpui.yml', body: { ref: TAG, inputs: { tier: 'release', bot: 'true' } } }]);
  assert.ok(gh.seen.includes('GET /repos/o/r/actions/runs/500'), 'polls the run it dispatched');
  assert.ok(!gh.seen.includes('GET /repos/o/r/actions/runs/400'), 'never polls the older run');
});

test('an older dispatch run that is green is not mistaken for the new one', async () => {
  // A green [release] run on the commit that cannot pass (it carries the skipped job) must not be picked up as the
  // dispatched run either: the gate follows only a run that was not listed before its dispatch. It was created a second
  // before the dispatch (within the clock-skew allowance), and the new run appears only after the first poll.
  const gh = fakeGithub({ jobs: { 400: [SKIPPED_JOB] } });
  const { clock, options } = clocked(gh, { onSleep: () => { if (!gh.runs.some((r) => r.id === 500)) gh.runs.push(inProgress(releaseRun(clock))); } });
  gh.runs.push(releaseRun(clock, { id: 400, run_number: 40, created_at: iso(clock.now - 1000) }));
  await assert.rejects(run(desktopEnv({}), SHA, desktop({ ...options, boundMs: 120000 })), /run 500 .*still in_progress/);
  assert.ok(!gh.seen.includes('GET /repos/o/r/actions/runs/400'));
  assert.ok(gh.seen.includes('GET /repos/o/r/actions/runs/500'));
});

test('aRedDispatchedRunRefuses', async () => {
  for (const conclusion of ['failure', 'cancelled', 'timed_out']) {
    const gh = fakeGithub();
    const { clock, options } = clocked(gh);
    gh.onDispatch = (s) => s.runs.push(releaseRun(clock, { conclusion }));
    await assert.rejects(run(desktopEnv({}), SHA, desktop(options)), new RegExp(`run 500 .*concluded ${conclusion}`), conclusion);
    assert.equal(gh.dispatches.length, 1, conclusion);
  }
  // A dispatched run that goes green but carries the skipped job refuses too.
  const gh = fakeGithub({ jobs: { 500: [SKIPPED_JOB] } });
  const { clock, options } = clocked(gh);
  gh.onDispatch = (s) => s.runs.push(releaseRun(clock));
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)), /same-tree: skipped/);
});

test('a dispatched run that never appears is refused within the bound', async () => {
  const gh = fakeGithub();
  const { clock, options } = clocked(gh);
  const started = clock.now;
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)), /did not appear/);
  assert.ok(clock.now - started <= BOUND_MS);
  assert.equal(gh.dispatches.length, 1);
});

test('a failed dispatch refuses and is not retried', async () => {
  const gh = fakeGithub({ status: { '/repos/o/r/actions/workflows/desktop-gpui.yml/dispatches': 422 } });
  await assert.rejects(run(desktopEnv({}), SHA, desktop(clocked(gh).options)), /422/);
  assert.equal(gh.seen.filter((s) => s.startsWith('POST')).length, 1);
});

test('without a release tag the desktop gate refuses instead of dispatching', async () => {
  const gh = fakeGithub();
  await assert.rejects(run(envFor({}), SHA, desktop(clocked(gh).options)), /no green desktop-gpui \[nightly\] or \[release\] run on the tree/);
  assert.ok(gh.seen.every((s) => !s.startsWith('POST')));
});

test('an in-progress nightly or release run on the tree is waited for, not dispatched over', async () => {
  const gh = fakeGithub({ runs: [inProgress(gpuiRun({ head_sha: TWIN }))] });
  let polls = 0;
  const { options } = clocked(gh, { onSleep: () => { if (++polls === 3) Object.assign(gh.runs[0], { status: 'completed', conclusion: 'success' }); } });
  assert.equal((await run(desktopEnv({}), SHA, desktop(options))).id, 77);
  assert.deepEqual(gh.dispatches, []);
  // If it goes red, the gate dispatches its own release run.
  const red = fakeGithub({ runs: [inProgress(gpuiRun())] });
  const c = clocked(red, { onSleep: () => { const r = red.runs.find((x) => x.id === 77); if (r.status !== 'completed') Object.assign(r, { status: 'completed', conclusion: 'failure' }); } });
  red.onDispatch = (s) => s.runs.push(releaseRun(c.clock));
  assert.equal((await run(desktopEnv({}), SHA, desktop(c.options))).id, 500);
  assert.equal(red.dispatches.length, 1);
});

test('a green server run does not satisfy the desktop-gpui gate, nor a desktop-gpui run the server gate', async () => {
  const gh = fakeGithub({ runs: [serverRun({ display_title: 'desktop-gpui [nightly]', event: 'schedule' })] });
  const { clock, options } = clocked(gh);
  gh.onDispatch = (s) => s.runs.push(releaseRun(clock));
  assert.equal((await run(desktopEnv({}), SHA, desktop(options))).id, 500);
  assert.equal(gh.dispatches.length, 1);
  await assert.rejects(run(envFor({}), SHA, clocked(fakeGithub({ runs: [gpuiRun()] })).options), /no green server run/);
});

// ---------------------------------------------------------------- a starved dispatched run is re-run while the bound lasts
const redOnlyStarved = (gh, clock) => {
  gh.attemptJobs[500] = [greenJob(11), starvedJob(12, '')];
  gh.onDispatch = (s) => s.runs.push(releaseRun(clock, { conclusion: 'failure' }));
};

test('a_dispatched_run_red_only_from_a_starved_job_is_rerun_once_and_its_green_attempt_passes', async () => {
  const gh = fakeGithub();
  const lines = [];
  const { clock, options } = clocked(gh, { lines, onSleep: () => {
    const r = gh.runs.find((x) => x.id === 500);
    if (r?.run_attempt === 2 && r.status === 'in_progress') Object.assign(r, { status: 'completed', conclusion: 'success' });
  } });
  redOnlyStarved(gh, clock);
  gh.onRerun = (s) => Object.assign(s.runs.find((x) => x.id === 500), { run_attempt: 2, status: 'in_progress', conclusion: null });
  const found = await run(desktopEnv({}), SHA, desktop(options));
  assert.equal(found.id, 500);
  assert.equal(found.run_attempt, 2);
  assert.deepEqual(gh.reruns, ['500']);
  assert.deepEqual(gh.seen.filter((s) => s.startsWith('POST') && s.includes('rerun')), ['POST /repos/o/r/actions/runs/500/rerun-failed-jobs']);
  assert.ok(gh.seen.includes('GET /repos/o/r/actions/runs/500/attempts/1/jobs?per_page=30&page=1'));
  const log = lines.join('\n');
  assert.match(log, /ids 12/);
  assert.ok(!log.includes('gpui-mac-package'), 'no job name in the log');
});

test('a_dispatched_run_with_a_real_failure_is_refused_without_a_rerun', async () => {
  const gh = fakeGithub();
  const { clock, options } = clocked(gh);
  redOnlyStarved(gh, clock);
  gh.attemptJobs[500].push(realFailedJob(13));
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)), /run 500 .*concluded failure/);
  assert.deepEqual(gh.reruns, []);
  assert.ok(gh.seen.every((s) => !s.includes('rerun')));
});

test('a_run_that_starves_again_is_rerun_until_an_attempt_is_green', async () => {
  const gh = fakeGithub();
  const { clock, options } = clocked(gh);
  redOnlyStarved(gh, clock);
  gh.onRerun = (s) => {
    const attempt = s.reruns.length + 1;
    Object.assign(s.runs.find((x) => x.id === 500), { run_attempt: attempt, status: 'completed', conclusion: attempt === 5 ? 'success' : 'failure' });
  };
  assert.equal((await run(desktopEnv({}), SHA, desktop(options))).run_attempt, 5);
  assert.equal(gh.reruns.length, 4);
  // Each attempt is judged by its own jobs.
  for (const attempt of [1, 2, 3, 4]) assert.ok(gh.seen.includes(`GET /repos/o/r/actions/runs/500/attempts/${attempt}/jobs?per_page=30&page=1`), `attempt ${attempt}`);
});

test('the_gate_stops_rerunning_at_the_attempt_limit_and_at_its_bound', async () => {
  // Answers at once, so only the attempt limit can end it.
  const quick = fakeGithub();
  const q = clocked(quick);
  redOnlyStarved(quick, q.clock);
  quick.onRerun = (s) => Object.assign(s.runs.find((x) => x.id === 500), { run_attempt: s.reruns.length + 1 });
  await assert.rejects(run(desktopEnv({}), SHA, desktop(q.options)), /run 500 .*concluded failure/);
  assert.equal(quick.reruns.length, MAX_ATTEMPTS - 1);
  // Sixteen minutes an attempt, as GitHub takes: the bound ends it, once extended and no further.
  const slow = fakeGithub();
  let until = 0;
  const c = clocked(slow, { onSleep: (clock) => {
    const r = slow.runs.find((x) => x.id === 500);
    if (r?.status === 'in_progress' && clock.now >= until) Object.assign(r, { status: 'completed', conclusion: 'failure' });
  } });
  redOnlyStarved(slow, c.clock);
  slow.onRerun = (s) => { until = c.clock.now + 16 * 60000; Object.assign(s.runs.find((x) => x.id === 500), { run_attempt: s.reruns.length + 1, status: 'in_progress', conclusion: null }); };
  const started = c.clock.now;
  await assert.rejects(run(desktopEnv({}), SHA, desktop(c.options)), /run 500 .*(still in_progress after 340 min|concluded failure)/);
  assert.ok(c.clock.now - started <= BOUND_MS + RERUN_BOUND_MS);
  assert.ok(slow.reruns.length >= 19 && slow.reruns.length < MAX_ATTEMPTS, String(slow.reruns.length));
});

test('a_rerun_attempt_with_a_real_failure_is_refused_without_a_second_rerun', async () => {
  const gh = fakeGithub();
  const { clock, options } = clocked(gh);
  redOnlyStarved(gh, clock);
  gh.attemptJobs['500/2'] = [realFailedJob(11), starvedJob(12, '')];
  gh.onRerun = (s) => Object.assign(s.runs.find((x) => x.id === 500), { run_attempt: 2, status: 'completed', conclusion: 'failure' });
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)), /run 500 .*concluded failure/);
  assert.equal(gh.seen.filter((s) => s.startsWith('POST') && s.includes('rerun')).length, 1);
});

test('a_refused_rerun_post_refuses_the_release', async () => {
  const gh = fakeGithub({ status: { '/repos/o/r/actions/runs/500/rerun-failed-jobs': 403 } });
  const { clock, options } = clocked(gh);
  redOnlyStarved(gh, clock);
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)), /re-run.*403|403.*re-run/);
  assert.equal(gh.seen.filter((s) => s.startsWith('POST') && s.includes('rerun')).length, 1, 'the write is never retried');
});

test('the_rerun_extends_the_bound_by_RERUN_BOUND_MS', async () => {
  // GitHub ends a hosted job after 360 minutes, and the gate must refuse in its own words before that.
  assert.equal(BOUND_MS + RERUN_BOUND_MS, 340 * 60 * 1000);
  const gh = fakeGithub();
  const { clock, options } = clocked(gh);
  redOnlyStarved(gh, clock);
  gh.onRerun = (s) => Object.assign(s.runs.find((x) => x.id === 500), { run_attempt: 2, status: 'in_progress', conclusion: null });
  const started = clock.now;
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)), /run 500 .*still in_progress after 340 min/);
  const waited = clock.now - started;
  assert.ok(waited > BOUND_MS, `kept waiting past BOUND_MS (${waited} ms)`);
  assert.ok(waited <= BOUND_MS + RERUN_BOUND_MS, `ended within the extended bound (${waited} ms)`);
  assert.equal(gh.reruns.length, 1);
});

test('a_stale_read_of_attempt_1_after_the_rerun_keeps_waiting_for_attempt_2', async () => {
  const gh = fakeGithub();
  let polls = 0;
  const { clock, options } = clocked(gh, { onSleep: () => {
    const r = gh.runs.find((x) => x.id === 500);
    if (gh.reruns.length && ++polls === 3) Object.assign(r, { run_attempt: 2, status: 'completed', conclusion: 'success' });
  } });
  redOnlyStarved(gh, clock);
  const found = await run(desktopEnv({}), SHA, desktop(options)); // the run still reads as attempt 1 failure for two polls
  assert.equal(found.run_attempt, 2);
  assert.equal(gh.reruns.length, 1);
});

test('a_job_of_attempt_1_that_is_not_final_is_waited_for_and_never_rerun_meanwhile', async () => {
  const gh = fakeGithub();
  const { clock, options } = clocked(gh, { onSleep: () => {
    if (gh.attemptJobs[500].some((j) => j.status !== 'completed') && clock.sleeps.length >= 2) gh.attemptJobs[500][0] = greenJob(11);
    const r = gh.runs.find((x) => x.id === 500);
    if (r.run_attempt === 2) Object.assign(r, { status: 'completed', conclusion: 'success' });
  } });
  redOnlyStarved(gh, clock);
  gh.attemptJobs[500][0] = { ...greenJob(11), status: 'in_progress', conclusion: null };
  gh.onRerun = (s) => {
    assert.ok(s.attemptJobs[500].every((j) => j.status === 'completed'), 'no POST while a job is non-final');
    Object.assign(s.runs.find((x) => x.id === 500), { run_attempt: 2, status: 'in_progress', conclusion: null });
  };
  assert.equal((await run(desktopEnv({}), SHA, desktop(options))).run_attempt, 2);
  assert.equal(gh.reruns.length, 1);
  // A job that never becomes final refuses at the bound, without a POST.
  const stuck = fakeGithub();
  const c = clocked(stuck);
  redOnlyStarved(stuck, c.clock);
  stuck.attemptJobs[500][0] = { ...greenJob(11), status: 'in_progress', conclusion: null };
  await assert.rejects(run(desktopEnv({}), SHA, desktop(c.options)), /run 500 .*still/);
  assert.deepEqual(stuck.reruns, []);
});

test('the_rerun_post_succeeds_on_an_empty_201_body', async () => {
  const gh = fakeGithub({ emptyRerunBody: true });
  const { clock, options } = clocked(gh, { onSleep: () => {
    const r = gh.runs.find((x) => x.id === 500);
    if (r.run_attempt === 2) Object.assign(r, { status: 'completed', conclusion: 'success' });
  } });
  redOnlyStarved(gh, clock);
  gh.onRerun = (s) => Object.assign(s.runs.find((x) => x.id === 500), { run_attempt: 2, status: 'in_progress', conclusion: null });
  assert.equal((await run(desktopEnv({}), SHA, desktop(options))).run_attempt, 2);
});

// ---------------------------------------------------------------- the Bot shards: a release run reuses main's push one
// Both Bot jobs in one state, and the two in states of their own.
const botJobs = (status, conclusion) => BOT_JOBS.map((name) => ({ name, status, conclusion }));
const twoBotJobs = (first, second) => [first, second].flatMap((state, i) => (state === null ? [] : [{ name: BOT_JOBS[i], ...state }]));
const OK = { status: 'completed', conclusion: 'success' }, RED = { status: 'completed', conclusion: 'failure' }, RUNNING = { status: 'in_progress', conclusion: null };
const NO_BOT = ['same-tree: ran', 'build', 'gpui-linux-x64-client'];
// main's push run on the tree (another commit, same tree); its jobs are given per test.
const pushRun = (over = {}) => gpuiRun({ id: 300, run_number: 30, display_title: 'desktop-gpui [pr]', event: 'push', head_branch: 'main', head_sha: TWIN, ...over });
// The run is in progress while a Bot job is (a completed run's jobs are final, and the gate caches them).
const pushWith = (jobs) => ({ runs: [jobs.every((job) => job.status === 'completed') ? pushRun() : inProgress(pushRun())], jobs: { 300: ['same-tree: ran', ...jobs] } });
// An earlier [release] run on the tag's tree, dispatched with bot off: green, without a Bot job.
const botlessRelease = (over = {}) => gpuiRun({ id: 200, run_number: 20, event: 'workflow_dispatch', head_branch: TAG, display_title: 'desktop-gpui [release]', ...over });

test('botJobState reads every attempt of both Bot jobs', () => {
  assert.deepEqual(BOT_JOBS, BOT_SHARDS.map((shard) => `gpui-linux-x64-${shard}`), 'the shards gpuiLinuxShards lists, by the name GitHub gives each job');
  assert.equal(BOT_JOBS.length, 2);
  assert.equal(botJobState([]), null);
  assert.equal(botJobState([{ name: 'gpui-linux-x64-client', ...OK }]), null);
  assert.equal(botJobState([...twoBotJobs(RED, OK), ...twoBotJobs(OK, null)]), 'success', 'a re-run that repaired the red one');
  assert.equal(botJobState([...twoBotJobs(RED, OK), ...twoBotJobs(RUNNING, null)]), 'pending');
  assert.equal(botJobState([...botJobs('completed', 'failure'), ...botJobs('completed', 'cancelled')]), 'failed');
  assert.equal(botJobState(botJobs('queued', null)), 'pending');
  // One green job is half of the suites: whatever the other is, and whichever of the two it is, the run proves nothing.
  for (const [other, state] of [[RED, 'failed'], [{ status: 'completed', conclusion: 'cancelled' }, 'failed'], [{ status: 'completed', conclusion: 'skipped' }, 'failed'], [null, 'failed'], [RUNNING, 'pending']]) {
    assert.equal(botJobState(twoBotJobs(OK, other)), state, JSON.stringify(other));
    assert.equal(botJobState(twoBotJobs(other, OK)), state, JSON.stringify(other));
  }
  assert.equal(botJobState(twoBotJobs(RED, RUNNING)), 'failed', 'a red one is not waited out');
  // GitHub may list one matrix job before the other: while the run is in progress an absent one has not come yet.
  for (const jobs of [twoBotJobs(OK, null), twoBotJobs(null, OK), twoBotJobs(RUNNING, null)]) assert.equal(botJobState(jobs, 'in_progress'), 'pending');
  assert.equal(botJobState(twoBotJobs(RED, null), 'in_progress'), 'failed', 'a red one is not waited out for the other');
  assert.equal(botJobState(twoBotJobs(OK, null), 'completed'), 'failed');
  assert.equal(botJobState([], 'in_progress'), null, 'neither listed: the run may have no Bot shard at all');
});

test('a_tree_where_only_one_of_the_two_bot_jobs_is_green_is_refused', async () => {
  for (const other of [RED, null]) {
    for (const jobs of [twoBotJobs(OK, other), twoBotJobs(other, OK)]) {
      // In the tier run itself, and in main's push run beside a tier run without them.
      const own = fakeGithub({ runs: [botlessRelease()], jobs: { 200: [...NO_BOT, ...jobs] } });
      await assert.rejects(run(envFor({}), SHA, desktop(clocked(own).options)), /does not have both gpui-linux-x64-bot and gpui-linux-x64-bot-app jobs green/, JSON.stringify(jobs));
      const push = fakeGithub({ runs: [botlessRelease(), pushRun()], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...jobs] } });
      await assert.rejects(run(envFor({}), SHA, desktop(clocked(push).options)), /does not have both gpui-linux-x64-bot and gpui-linux-x64-bot-app jobs green/, JSON.stringify(jobs));
      // With a tag the gate asks for both shards again.
      const tagged = fakeGithub({ runs: [botlessRelease(), pushRun()], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...jobs] } });
      const c = clocked(tagged);
      tagged.onDispatch = (s) => s.runs.push(releaseRun(c.clock));
      assert.equal((await run(desktopEnv({}), SHA, desktop(c.options))).id, 500);
      assert.deepEqual(tagged.dispatches.map((d) => d.body.inputs), [{ tier: 'release', bot: 'true' }], JSON.stringify(jobs));
    }
  }
  // Two runs never add up: one push run with the first green, another on the same tree with the second.
  const halves = fakeGithub({ runs: [botlessRelease(), pushRun(), pushRun({ id: 301, run_number: 31 })], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...twoBotJobs(OK, RED)], 301: ['same-tree: ran', ...twoBotJobs(RED, OK)] } });
  await assert.rejects(run(envFor({}), SHA, desktop(clocked(halves).options)), /does not have both/);
});

test('a_release_run_without_bot_waits_until_both_push_bot_jobs_are_done', async () => {
  const gh = fakeGithub({ runs: [botlessRelease(), inProgress(pushRun())], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...twoBotJobs(OK, RUNNING)] } });
  const { options, clock } = clocked(gh, { onSleep: () => { gh.jobs[300] = ['same-tree: ran', ...botJobs('completed', 'success')]; } });
  assert.equal((await run(desktopEnv({}), SHA, desktop(options))).id, 200);
  assert.deepEqual(clock.sleeps, [30000]);
  assert.deepEqual(gh.dispatches, []);
  // The second one is not listed yet: without a tag (the sign gate) that used to refuse at once.
  const listed = fakeGithub({ runs: [botlessRelease(), inProgress(pushRun())], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...twoBotJobs(OK, null)] } });
  const c = clocked(listed, { onSleep: () => { listed.runs.find((r) => r.id === 300).status = 'completed'; listed.runs.find((r) => r.id === 300).conclusion = 'success'; listed.jobs[300] = ['same-tree: ran', ...botJobs('completed', 'success')]; } });
  assert.equal((await run(envFor({}), SHA, desktop(c.options))).id, 200);
  assert.deepEqual(c.clock.sleeps, [30000]);
});

test('a_release_run_without_bot_counts_when_the_push_bot_job_is_green', async () => {
  const gh = fakeGithub({ runs: [botlessRelease(), pushRun()], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...botJobs('completed', 'success')] } });
  const { options, lines } = clocked(gh);
  assert.equal((await run(desktopEnv({}), SHA, desktop(options))).id, 200);
  assert.deepEqual(gh.dispatches, []);
  assert.ok(gh.seen.includes('GET /repos/o/r/actions/workflows/desktop-gpui.yml/runs?event=push&branch=main&per_page=100'), gh.seen.join('\n'));
  assert.ok(lines.some((l) => l.includes('run 300') && BOT_JOBS.every((job) => l.includes(job))), lines.join('\n'));
  // A push run on another branch, or on another tree, proves nothing.
  for (const over of [{ head_branch: 'feature' }, { head_sha: OTHER }]) {
    const g = fakeGithub({ runs: [botlessRelease(), pushRun(over)], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...botJobs('completed', 'success')] } });
    await assert.rejects(run(envFor({}), SHA, desktop(clocked(g).options)), /does not have both gpui-linux-x64-bot and gpui-linux-x64-bot-app jobs green/, JSON.stringify(over));
  }
});

test('a_release_run_without_bot_is_refused_when_the_push_bot_job_failed', async () => {
  const gh = fakeGithub({ runs: [botlessRelease(), pushRun()], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...botJobs('completed', 'failure')] } });
  const { options, clock, lines } = clocked(gh);
  await assert.rejects(run(envFor({}), SHA, desktop(options)), (e) => BOT_JOBS.every((job) => e.message.includes(job)) && /no green desktop-gpui/.test(e.message));
  assert.deepEqual(clock.sleeps, []);
  assert.ok(gh.seen.every((s) => !s.startsWith('POST')));
  assert.ok(lines.some((l) => l.includes('run 200') && l.includes('does not count')), lines.join('\n'));
});

test('a_release_run_without_bot_never_counts_without_a_push_bot_job', async () => {
  // No push run at all, then a push run that listed no Bot job: neither proves the Bot suites.
  for (const extra of [[], [pushRun()]]) {
    const gh = fakeGithub({ runs: [botlessRelease(), ...extra], jobs: { 200: NO_BOT, 300: ['same-tree: ran', 'build'] } });
    await assert.rejects(run(envFor({}), SHA, desktop(clocked(gh).options)), /does not have both gpui-linux-x64-bot and gpui-linux-x64-bot-app jobs green/);
    assert.deepEqual(gh.dispatches, []);
    const tagged = fakeGithub({ runs: [botlessRelease(), ...extra], jobs: { 200: NO_BOT, 300: ['same-tree: ran', 'build'] } });
    const c = clocked(tagged);
    tagged.onDispatch = (s) => s.runs.push(releaseRun(c.clock));
    assert.equal((await run(desktopEnv({}), SHA, desktop(c.options))).id, 500);
    assert.deepEqual(tagged.dispatches.map((d) => d.body.inputs), [{ tier: 'release', bot: 'true' }]);
  }
});

test('a_release_run_without_bot_waits_for_a_running_push_bot_job', async () => {
  const gh = fakeGithub({ runs: [botlessRelease(), inProgress(pushRun())], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...botJobs('in_progress', null)] } });
  const { options, clock } = clocked(gh, { onSleep: () => { gh.jobs[300] = ['same-tree: ran', ...botJobs('completed', 'success')]; } });
  assert.equal((await run(desktopEnv({}), SHA, desktop(options))).id, 200);
  assert.deepEqual(clock.sleeps, [30000]);
  assert.deepEqual(gh.dispatches, []);
  // One that goes red refuses (no tag) without counting the release run.
  const red = fakeGithub({ runs: [botlessRelease(), inProgress(pushRun())], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...botJobs('in_progress', null)] } });
  const r = clocked(red, { onSleep: () => { red.jobs[300] = ['same-tree: ran', ...botJobs('completed', 'failure')]; } });
  await assert.rejects(run(envFor({}), SHA, desktop(r.options)), /does not have both gpui-linux-x64-bot and gpui-linux-x64-bot-app jobs green/);
  assert.deepEqual(r.clock.sleeps, [30000]);
  // One that never finishes is bounded like any wait.
  const stuck = fakeGithub({ runs: [botlessRelease(), inProgress(pushRun())], jobs: { 200: NO_BOT, 300: ['same-tree: ran', ...botJobs('in_progress', null)] } });
  await assert.rejects(run(envFor({}), SHA, desktop(clocked(stuck).options)), /still in_progress after 150 min/);
});

test('the_dispatch_turns_bot_off_only_while_the_push_bot_job_is_green_or_running', async () => {
  const cases = [[botJobs('completed', 'success'), 'false'], [botJobs('in_progress', null), 'false'], [botJobs('completed', 'failure'), 'true'], [null, 'true']];
  for (const [job, bot] of cases) {
    // No tier run on the tree: the gate dispatches. The dispatched run carries both Bot jobs exactly when it was asked to,
    // and running push Bot jobs go green on the next poll.
    const gh = fakeGithub(job ? pushWith(job) : {});
    const { clock, options } = clocked(gh, { onSleep: () => { if (gh.jobs[300]?.[1]?.status === 'in_progress') gh.jobs[300] = ['same-tree: ran', ...botJobs('completed', 'success')]; } });
    gh.onDispatch = (st, body) => { st.runs.push(releaseRun(clock)); if (body.inputs.bot === 'false') st.jobs[500] = NO_BOT; };
    assert.equal((await run(desktopEnv({}), SHA, desktop(options))).id, 500, JSON.stringify(job));
    assert.deepEqual(gh.dispatches.map((d) => d.body), [{ ref: TAG, inputs: { tier: 'release', bot } }], JSON.stringify(job));
  }
  // A dispatched run without the Bot shard whose push Bot job then fails is refused, with the way out.
  const gh = fakeGithub(pushWith(botJobs('in_progress', null)));
  const { clock, options } = clocked(gh, { onSleep: () => { gh.jobs[300] = ['same-tree: ran', ...botJobs('completed', 'failure')]; } });
  gh.onDispatch = (st) => { st.runs.push(releaseRun(clock)); st.jobs[500] = NO_BOT; };
  await assert.rejects(run(desktopEnv({}), SHA, desktop(options)), (e) => e.message.includes(`: main's push run on this tree does not have both ${BOT_JOBS.join(' and ')} jobs green; run desktop-release.yml by hand from the tag to dispatch a release run with the Bot shards`));
});

// A push to main waits while the one before it runs. Such a run has no jobs and a third push replaces it, so the gate must
// not count on its Bot jobs.
test('a_push_run_that_waits_its_turn_leaves_the_bot_shards_to_the_release_run', async () => {
  const gh = fakeGithub({ runs: [pushRun({ status: 'pending', conclusion: null })], jobs: { 300: [] } });
  const { clock, options } = clocked(gh);
  gh.onDispatch = (st) => { st.runs = [pushRun({ conclusion: 'cancelled' }), releaseRun(clock)]; };
  assert.equal((await run(desktopEnv({}), SHA, desktop(options))).id, 500);
  assert.deepEqual(gh.dispatches.map((d) => d.body.inputs), [{ tier: 'release', bot: 'true' }]);
});

test('a_push_run_alone_never_passes_the_desktop_gate', async () => {
  const gh = fakeGithub(pushWith(botJobs('completed', 'success')));
  const { clock, options } = clocked(gh);
  gh.onDispatch = (st) => { st.runs.push(releaseRun(clock)); st.jobs[500] = NO_BOT; };
  const found = await run(desktopEnv({}), SHA, desktop(options));
  assert.equal(found.id, 500);
  assert.equal(gh.dispatches.length, 1);
  // Without a tag it refuses: a push run is never a tier run.
  await assert.rejects(run(envFor({}), SHA, desktop(clocked(fakeGithub(pushWith(botJobs('completed', 'success')))).options)), /no RELEASE_TAG/);
});

test('a_same_tree_skipped_push_run_still_proves_its_bot_job', async () => {
  // A main push same-tree covered runs the Bot shards alone; the marker voids a run counted whole, not this proof.
  const gh = fakeGithub({ runs: [botlessRelease(), pushRun()], jobs: { 200: NO_BOT, 300: [SKIPPED_JOB, ...botJobs('completed', 'success')] } });
  assert.equal((await run(envFor({}), SHA, desktop(clocked(gh).options))).id, 200);
});
