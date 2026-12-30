import { setTimeout as delay } from 'node:timers/promises';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

/**
 * Re-runs the jobs of a CI run that GitHub never gave a runner, again and again within two limits. Such a job waits
 * about 15 minutes for a runner until GitHub gives up and reports it cancelled, with no runner and no steps: a capacity
 * problem, not a defect in the change. The same predicate is NEVER_STARTED in scripts/ci-watchdog.py (Python cannot be
 * imported here).
 *
 * The end of a re-run this script started starts it again. GitHub raises no event for what GITHUB_TOKEN does, but it goes
 * by who created the run, not by who re-ran it: when the token re-ran a run that a person, Dependabot or the schedule
 * had created, its end was always followed (35 re-runs, 2026-11-23 to 2026-12-28, each one attempt 2); the end of a run
 * that the token itself had created was not. So the [release] runs the release gate dispatches are never seen here
 * (server-release-gate.mjs re-runs those itself), and a "desktop sign" run this script dispatched has to ask (`endOfAsked`).
 */
export function neverStarted(job) {
  return job.status === 'completed' && job.conclusion === 'cancelled' && !job.runner_name && !(job.steps?.length > 0);
}

export function starvedJobs(jobs) {
  return jobs.filter(neverStarted);
}

/** Aggregate jobs fail because a starved job did, so they say nothing about whether the change is broken. */
export const AGGREGATE_JOBS = ['server-ok', 'desktop-gpui-ok', 'mobile-ok', 'ci-watchdog'];

/** The conclusions that are no failure (ci-watchdog.py's failure_state has the same three). */
const GOOD = ['success', 'skipped', 'neutral'];

/** A job that really failed: every job but an aggregate and one that never got a runner whose conclusion is not a known good word. */
const realFailure = (job) => !AGGREGATE_JOBS.includes(job.name) && !neverStarted(job) && !GOOD.includes(job.conclusion);

/**
 * The limits, whichever comes first. An attempt that starves takes about 16 minutes, so 40 of them take some 10 hours.
 * GitHub itself allows 50 re-runs. The age counts from the run's creation, which a re-run does not change. A run of a
 * fork's pull request gets one re-run: its author decides what its jobs look like, and the runners are ours.
 */
export const MAX_ATTEMPTS = 40;
const MAX_FORK_ATTEMPTS = 2;
const isOurs = (run, repository) => run?.head_repository?.full_name === repository;
const attemptLimit = (run, repository) => (isOurs(run, repository) ? MAX_ATTEMPTS : MAX_FORK_ATTEMPTS);
export const MAX_AGE_MS = 24 * 60 * 60 * 1000;

/** Jobs that never got a runner are all that is wrong. */
const starvedAlone = (jobs) => starvedJobs(jobs).length > 0 && !jobs.some(realFailure);

/**
 * rerun-failed-jobs re-runs every failed job too, so a real failure must never get a free second try: only a
 * failed run whose sole damage is jobs that never got a runner is re-run. A cancelled run (watchdog after a real
 * failure, fail-fast siblings, supersede, user cancel) also leaves never-started jobs behind and is never re-run.
 * (One cancelled run is answered, with a fresh dispatch: signStarvedAndStopped.)
 */
export function shouldRerun({ attempt, conclusion, jobs }) {
  return attempt >= 1 && attempt < MAX_ATTEMPTS && conclusion === 'failure' && starvedAlone(jobs);
}

/**
 * A "desktop sign" run (desktop-sign.yml) is never re-run by this script. Its gate and the jobs that build, sign and
 * attach refuse a second attempt ("First attempt only"), since a partial re-run would reuse the gate's outputs without
 * re-running it. A sign run starved of a runner is dispatched afresh instead: one that the release started, by its
 * workflow_run, or one that this script dispatched, when its own watchdog asks (`endOfAsked`); a person's dispatch is
 * left to that person (RELEASING.md). Its title, `desktop sign <tag>`, must name a desktop release tag, which gets at
 * most MAX_SIGN_DISPATCHES fresh runs, within MAX_AGE_MS of its green release run's start. The tag and the release run are hints the new run's gate
 * re-derives from the API (scripts/desktop-gpui-gate.mjs).
 *
 * And never once the run's attach job succeeded (the release hold, backlog R4). The draft then holds all nine files,
 * and the gate accepts only the six of the Linux draft, so a fresh run would only be refused. That covers every job
 * after attach that never started: a publish the reviewer rejected (it may look exactly like a starved job), a
 * publish or a feed that got no runner. Those jobs may run on a later attempt of the same run, but only a person
 * re-runs them (RELEASING.md): re-running a rejected publish from here would ask for the go a second time, or publish
 * at once if the hold had been switched off meanwhile.
 */
export const SIGN_PATH = '.github/workflows/desktop-sign.yml';
export const SIGN_TITLE = /^desktop sign ((?:desktop-v|desktop-gpui-v)\d+\.\d+\.\d+-alpha\.\d+)$/;
const RELEASE_RUNS = 'actions/workflows/desktop-release.yml/runs';
const RELEASE_PATH = '.github/workflows/desktop-release.yml';
const RELEASE_EVENTS = ['push', 'workflow_dispatch'];
/** desktop-sign.yml's job that completes the draft; it has no display name, so the API reports it under its key. */
export const SIGN_ATTACH_JOB = 'attach';

/** Whether a sign run's attach job succeeded: the draft is complete, and a fresh sign run would be refused. */
export function draftIsComplete(jobs) {
  return jobs.some((job) => job?.name === SIGN_ATTACH_JOB && job.status === 'completed' && job.conclusion === 'success');
}

/**
 * desktop-sign.yml's starved-watchdog job (scripts/ci-watchdog.py, `sign-watch`). When a build never got a runner it runs
 * the marker step, then cancels its own run, so the run need not wait for the other build. A job cannot cancel its run
 * and be sure to finish, so the marker is a step that has already succeeded: GitHub keeps the conclusion of a completed
 * step when its run is cancelled (run 51756321181, cancelled by its own ci-watchdog).
 */
export const SIGN_WATCHDOG_JOB = 'starved-watchdog';
export const SIGN_STARVED_MARKER = 'A build job never got a runner';
export const SIGN_CANCEL_STEP = 'Cancel this run';
export const SIGN_BUILD_JOBS = ['build-mac', 'build-win'];

/**
 * Whether a cancelled sign run was ended by its watchdog and nothing in it really failed. A run a person cancelled has
 * no succeeded marker step, and is never dispatched afresh: cancelling a release must stop it. The watchdog's own cancel
 * must have gone through too (its step succeeded). If GitHub refused it, the run went on and a later cancel was a person's;
 * if the step never ran to its end, a person's cancel came first. Jobs cancelled after they
 * started are the watchdog's doing here, so they do not count as failures, but one with a failed step does.
 */
export function signStarvedAndStopped(jobs) {
  const ended = (item, ...conclusions) => item?.status === 'completed' && conclusions.includes(item.conclusion);
  const watchdogStep = (name, conclusion) => jobs.some((job) => job?.name === SIGN_WATCHDOG_JOB && job.steps?.some((step) => step?.name === name && ended(step, conclusion)));
  const marked = watchdogStep(SIGN_STARVED_MARKER, 'success') && watchdogStep(SIGN_CANCEL_STEP, 'success');
  const failed = jobs.some((job) => job?.name !== SIGN_WATCHDOG_JOB && [job, ...(job?.steps ?? [])].some((item) => item?.status === 'completed' && !ended(item, ...GOOD, 'cancelled')));
  return marked && !failed && jobs.some((job) => SIGN_BUILD_JOBS.includes(job?.name) && neverStarted(job));
}

/** Fresh sign runs for one tag. A starved one takes some 16 minutes, so 20 of them take about 6 hours. */
export const MAX_SIGN_DISPATCHES = 20;
/** The shortest and the longest pause before the second look at the list (dispatchSign). */
const SECOND_LOOK_MS = [5 * 1000, 65 * 1000];

/** Whether this script dispatched the run: GITHUB_TOKEN acts as this account, and no person can. */
const byThisScript = (run) => run?.event === 'workflow_dispatch' && run.actor?.login === 'github-actions[bot]';

/** The same for the count: what does not clearly say otherwise counts, so an answer with gaps never raises the limit. */
const maybeByThisScript = (run) => byThisScript({ event: run.event ?? 'workflow_dispatch', actor: { login: run.actor?.login ?? 'github-actions[bot]' } });

/** What starts desktop-sign.yml. A pull request can give its own copy another trigger, and GitHub lists that run under this file. */
export const SIGN_EVENTS = Object.freeze(['workflow_run', 'workflow_dispatch']);
/**
 * Whether a listed desktop sign run says itself that it is not one of ours: another event, or a fork's. One that does not
 * say blocks. The one rule, for this script and for the sign gate (scripts/desktop-gpui-gate.mjs).
 */
export const isForeignSignRun = (run, repository) => (typeof run?.event === 'string' && !SIGN_EVENTS.includes(run.event))
  || (typeof run?.head_repository?.full_name === 'string' && run.head_repository.full_name !== repository);

/**
 * The tag to dispatch a starved sign run afresh for, or null when the run is not one to dispatch. `asked`: the run's
 * watchdog asked, so it must be one this script dispatched. Otherwise a workflow_run brought it, and it must not be: each
 * run is answered on one way only.
 */
export function signRedispatchTag(run, { asked = false } = {}) {
  if (run?.path !== SIGN_PATH || !(asked ? byThisScript(run) : run.event === 'workflow_run') || typeof run.display_title !== 'string') return null;
  return SIGN_TITLE.exec(run.display_title)?.[1] ?? null;
}

const API_ORIGIN = 'https://api.github.com';
const RETRY_DELAYS = [1000, 3000];
const PAGE_SIZE = 100;

/** One GitHub API call. GETs retry a 5xx or a network error; a write is never retried. A 404 is null when `absent`. The token is never logged. */
async function call({ token, fetchImpl, sleep, path, method = 'GET', body, absent = false, delays = RETRY_DELAYS }) {
  const attempts = method === 'GET' ? delays.length + 1 : 1;
  for (let attempt = 1; ; attempt++) {
    let response;
    try {
      response = await fetchImpl(new URL(path, API_ORIGIN), {
        method,
        headers: {
          Authorization: `Bearer ${token}`, Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28',
          ...(body === undefined ? {} : { 'Content-Type': 'application/json' }),
        },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
        redirect: 'error',
        signal: AbortSignal.timeout(30000),
      });
    } catch (error) {
      if (attempt >= attempts) throw error;
      await sleep(delays[attempt - 1]);
      continue;
    }
    if (response.status >= 500 && attempt < attempts) {
      await response.body?.cancel();
      await sleep(delays[attempt - 1]);
      continue;
    }
    if (response.status === 404 && absent) return null;
    if (!response.ok) throw Object.assign(new Error(`GitHub API ${method} ${path.split('?')[0]} failed (${response.status})`), { status: response.status });
    return method === 'GET' ? response.json() : null;
  }
}

/**
 * Every desktop sign run of the tag, from GitHub's own list and nowhere else: nothing a caller passes on can change it.
 * What it does not show would raise no limit, so a list that is not whole throws, and nothing is dispatched: it must be
 * readable, end within SIGN_RUN_PAGES, hold as many runs as GitHub says there are, and hold the run being answered.
 * Left out is a run that says itself that it is foreign (isForeignSignRun) or for another tag. One that does not say is
 * in the way, as it is at the gate.
 */
const SIGN_RUN_PAGES = 30;
async function signRunsOfTag({ api, repository, tag, runId }) {
  const refuse = (why) => new Error(`run ${runId}: the list of desktop sign runs ${why}; nothing dispatched (RELEASING.md)`);
  const found = new Map(); // by id: a run that starts meanwhile moves the others to the next page
  for (let page = 1; page <= SIGN_RUN_PAGES; page++) {
    const body = await call({ ...api, path: `/repos/${repository}/actions/workflows/desktop-sign.yml/runs?per_page=${PAGE_SIZE}&page=${page}` });
    const runs = body?.workflow_runs;
    if (!Number.isSafeInteger(body?.total_count) || !Array.isArray(runs) || !runs.every((r) => Number.isSafeInteger(r?.id) && typeof r.status === 'string')) throw refuse('is malformed');
    for (const r of runs) found.set(r.id, r);
    if (runs.length === PAGE_SIZE) continue;
    if (found.size !== body.total_count) throw refuse(`is not whole (${found.size} of ${body.total_count})`);
    if (!found.has(Number(runId))) throw refuse('does not hold the run itself');
    return [...found.values()].filter((r) => !isForeignSignRun(r, repository) && (typeof r.display_title !== 'string' || SIGN_TITLE.exec(r.display_title)?.[1] === tag));
  }
  throw refuse('is too long to count');
}

/**
 * A sign run that this script dispatched raises no workflow_run at its end, so its starved-watchdog job starts
 * ci-rerun-starved.yml with the run's id, right before it cancels the run. The id is a hint like every other: this reads
 * the run, waits until it has ended, and returns it for the same rules as any starved sign run, or null when it is not
 * such a run on its first attempt. One that does not end (GitHub refused the cancel) throws, so that a person looks.
 */
const ASKED_POLL_MS = 10 * 1000;
const ASKED_WAIT_MS = 10 * 60 * 1000;
async function endOfAsked({ api, repository, runId, sleep, now, log }) {
  const deadline = now() + ASKED_WAIT_MS;
  for (;;) {
    const theRun = await call({ ...api, path: `/repos/${repository}/actions/runs/${runId}` });
    requireOwnRun(theRun, { repository, runId });
    if (!signRedispatchTag(theRun, { asked: true }) || theRun.run_attempt !== 1) { log(`run ${runId} is not the first attempt of a desktop sign run that ci-rerun-starved dispatched; nothing dispatched`); return null; }
    if (theRun.status === 'completed') return theRun;
    if (now() >= deadline) throw new Error(`run ${runId} asked for a fresh one, but it is still ${/^[a-z_]+$/.exec(theRun.status)?.[0] ?? 'unfinished'} after ${ASKED_WAIT_MS / 60000} minutes; nothing dispatched (RELEASING.md)`);
    await sleep(ASKED_POLL_MS);
  }
}

function requireOwnRun(theRun, { repository, runId }) {
  if (String(theRun?.id) !== runId || theRun?.repository?.full_name !== repository) throw new Error(`run ${runId} is not a run of this repository`);
}

/**
 * What a CI run stands for, so that a newer run of the same lane replaces it (the workflows' concurrency groups draw the
 * same line). A nightly or a release run is known by its title (`desktop-gpui [nightly]`), scheduled or started by hand;
 * a push or a pull request by its event.
 */
const byTitle = (run) => run.event === 'schedule' || run.event === 'workflow_dispatch';
const laneOf = (run) => JSON.stringify([run.head_repository?.full_name, run.head_branch, byTitle(run) ? run.display_title : run.event]);

/**
 * Why a CI run is no longer worth a runner, or null: a newer run of its lane exists, or, for a push or a pull request,
 * its branch has a newer commit or is gone (a merged pull request). A Mac is scarce, and a re-run joins the concurrency
 * group as its newest run, so it could throw out the newer commit's waiting run. An answer that cannot be read throws:
 * nothing is re-run then, and the failed job makes a person look. The run's head is only compared, never run.
 */
export async function replacedBy({ api, repository, theRun }) {
  const { id, workflow_id: workflow, head_branch: branch, head_sha: sha } = theRun;
  if (!Number.isSafeInteger(workflow)) throw new Error(`run ${id}: its workflow id is malformed; nothing re-run`);
  const head = theRun.head_repository?.full_name;
  if (!head || !branch) return 'its branch is gone';
  if (!/^[\w.-]+\/[\w.-]+$/.test(head)) throw new Error(`run ${id}: its head repository is malformed; nothing re-run`);
  const name = encodeURIComponent(branch);
  const runs = (await call({ ...api, path: `/repos/${repository}/actions/workflows/${workflow}/runs?branch=${name}&per_page=${PAGE_SIZE}` }))?.workflow_runs;
  if (!Array.isArray(runs) || !runs.every((r) => Number.isSafeInteger(r?.id))) throw new Error(`run ${id}: the list of newer runs is malformed; nothing re-run`);
  const newer = runs.find((r) => r.id > id && laneOf(r) === laneOf(theRun));
  if (newer) return `run ${newer.id} is newer`;
  if (byTitle(theRun)) return null;
  const tip = await call({ ...api, path: `/repos/${head}/branches/${name}`, absent: true });
  if (tip === null) return 'its branch is gone';
  if (typeof tip?.commit?.sha !== 'string') throw new Error(`run ${id}: the answer about its branch is malformed; nothing re-run`);
  return tip.commit.sha === sha ? null : 'its branch has a newer commit';
}

/**
 * Why a CI run that only starved is not re-run after this attempt, or null when it is. The one decision, for the re-run
 * itself and for the nightly report that says whether one follows (`starvation`).
 */
async function whyNoRerun({ api, repository, theRun, attempt, now }) {
  const limit = attemptLimit(theRun, repository);
  if (attempt >= limit) return `attempt ${limit} is the last one`;
  const created = Date.parse(theRun.created_at);
  if (!Number.isFinite(created)) throw new Error(`run ${theRun.id}: its created_at is malformed; nothing re-run`);
  if (now() - created > MAX_AGE_MS) return `it is more than ${MAX_AGE_MS / 3600000} hours old`;
  return replacedBy({ api, repository, theRun });
}

/**
 * How many jobs a page of a job list asks for: GitHub makes the page in about 0.15 s a job and answers 502 after 10 s, so
 * 100 jobs of a run of many attempts never came (run 52301644812, alpha.50). A page that fails is asked for again at the
 * next size. Each size divides the one before it, so the list goes on where it was. ci-watchdog.py starts at 50 instead.
 */
export const JOB_PAGE_SIZES = [30, 10, 5];
/** The waits after a failed page, over the whole list: together below what the jobs that read a list may last. */
export const JOB_RETRY_DELAYS = [5000, 15000, 30000, 60000];
/** More jobs than a run can have here (MAX_ATTEMPTS attempts of about 15). */
const MAX_JOBS = 2000;
/** How often a list is read from the top when it moved while its pages were read. */
const LIST_READS = 3;
/** The wait before it is read again: GitHub's count and its rows may disagree for some seconds after a run ends. */
export const LIST_REREAD_MS = 8000;

/**
 * Every job `path` lists (`.../jobs`, with or without a query), or an error: the one place that lists the jobs of a run.
 * A list counts only when it holds exactly `total_count` different jobs, by id; one that does not is read again from the
 * top, after a pause, and then refused. So is an empty list: a run that has ended, or made a release, has jobs, and no rule
 * may be read off a list without any. Only a caller that may meet a run just queued says `mayBeEmpty`. `api(path, { delays: [] })` is one GET, without retries of its own, whose error has the HTTP
 * `status` if there was one. A 5xx or a network error is tried again, smaller and later; a 4xx is not.
 */
export async function listJobs({ api, path, sleep = (ms) => delay(ms), log = () => {}, mayBeEmpty = false }) {
  const plain = path.split('?')[0];
  let size = 0; // an index into JOB_PAGE_SIZES
  let failures = 0;
  const pageAfter = async (read) => {
    for (;;) {
      const perPage = JOB_PAGE_SIZES[size];
      try {
        return await api(`${path}${path.includes('?') ? '&' : '?'}per_page=${perPage}&page=${read / perPage + 1}`, { delays: [] });
      } catch (error) {
        if ((error?.status !== undefined && error.status < 500) || failures >= JOB_RETRY_DELAYS.length) throw error;
        const wait = JOB_RETRY_DELAYS[failures++];
        size = Math.min(size + 1, JOB_PAGE_SIZES.length - 1);
        log(`GitHub API GET ${plain} ${error?.status ? `failed (${error.status})` : `network error (${error?.name ?? 'Error'})`}; trying again in ${wait / 1000} s, ${JOB_PAGE_SIZES[size]} jobs a page (attempt ${failures + 1} of ${JOB_RETRY_DELAYS.length + 1})`);
        await sleep(wait);
      }
    }
  };
  for (let read = 1; read <= LIST_READS; read++) {
    if (read > 1) await sleep(LIST_REREAD_MS);
    const jobs = [];
    for (;;) {
      const body = await pageAfter(jobs.length);
      const total = body?.total_count;
      if (!Array.isArray(body?.jobs) || !Number.isSafeInteger(total) || total < 0) throw new Error(`GitHub returned a malformed job list for ${plain}`);
      if (total > MAX_JOBS) throw new Error(`cannot list every job of ${plain}: it has ${total}`);
      jobs.push(...body.jobs);
      if (jobs.length < total && body.jobs.length === JOB_PAGE_SIZES[size]) continue;
      const ids = new Set(jobs.map((job) => job?.id).filter(Number.isSafeInteger));
      if (jobs.length === total && ids.size === total && (total > 0 || mayBeEmpty)) return jobs;
      break;
    }
  }
  throw new Error(`cannot list every job of ${plain}: ${LIST_READS} reads gave no jobs, or not as many different ones as GitHub counts`);
}

/** Every job of one attempt, the jobs carried over from earlier attempts included; none for a run that has just been queued. */
const jobsOfAttempt = ({ api, repository, runId, attempt }) => listJobs({
  api: (path, extra) => call({ ...api, path, ...extra }), path: `/repos/${repository}/actions/runs/${runId}/attempts/${attempt}/jobs`, sleep: api.sleep, log: api.log, mayBeEmpty: true,
});

/**
 * The same, once every job in it (but `self`, by its name) has ended. GitHub's list may lag behind the end of the run by some
 * seconds, and a job it still shows as running is neither good nor a failure: this reads again a few times, then throws,
 * so that nothing is done and a person looks.
 */
const UNFINISHED_POLL_MS = 15 * 1000;
const UNFINISHED_READS = 5;
async function endedJobsOfAttempt({ api, repository, runId, attempt, self }) {
  for (let read = 1; ; read++) {
    const jobs = (await jobsOfAttempt({ api, repository, runId, attempt })).filter((job) => self === undefined || job?.name !== self);
    const unfinished = jobs.filter((job) => job?.status !== 'completed');
    if (unfinished.length === 0) return jobs;
    if (read >= UNFINISHED_READS) throw new Error(`run ${runId}: ${unfinished.length} job(s) still look unfinished after ${read} reads (ids ${unfinished.map((job) => Number(job?.id)).join(', ')}), so it is unclear whether the run only starved; nothing re-run or dispatched, a person looks (RELEASING.md)`);
    await api.sleep(UNFINISHED_POLL_MS);
  }
}

/**
 * For a job of a CI run that is about to end red (`self`, by its name): null when starved jobs are not all that is wrong
 * with this attempt, else whether this script will re-run it (`again`) or `why` it will not. Only reads.
 */
export async function starvation({ token, repository, runId, attempt, self, fetchImpl = fetch, sleep = (ms) => delay(ms), now = Date.now }) {
  const api = { token, fetchImpl, sleep };
  const theRun = await call({ ...api, path: `/repos/${repository}/actions/runs/${runId}` });
  const jobs = await endedJobsOfAttempt({ api, repository, runId, attempt, self });
  if (!starvedAlone(jobs)) return null;
  const why = await whyNoRerun({ api, repository, theRun, attempt, now });
  return why ? { again: false, why } : { again: true };
}

export async function run(env, { fetchImpl = fetch, sleep = (ms) => delay(ms), log = (line) => console.log(line), now = Date.now, random = Math.random } = {}) {
  const { GH_TOKEN: token, GITHUB_REPOSITORY: repository } = env;
  const asked = env.GITHUB_EVENT_NAME === 'workflow_dispatch';
  if (!token) throw new Error('GH_TOKEN is required');
  if (!/^[\w.-]+\/[\w.-]+$/.test(repository ?? '')) throw new Error('GITHUB_REPOSITORY must be owner/name');
  const api = { token, fetchImpl, sleep };
  const runId = asked ? env.ASKED_RUN_ID : env.RUN_ID;
  if (!/^[1-9]\d*$/.test(runId ?? '')) throw new Error(`${asked ? 'ASKED_RUN_ID' : 'RUN_ID'} must be a run number`);
  // Of a run that asks, only its id is taken: how it ended comes from the API.
  const ended = asked ? await endOfAsked({ api, repository, runId, sleep, now, log }) : null;
  if (asked && !ended) return false;
  const attemptText = asked ? String(ended.run_attempt) : env.RUN_ATTEMPT;
  const conclusion = asked ? ended.conclusion : env.RUN_CONCLUSION;
  if (!/^[1-9]\d*$/.test(attemptText ?? '')) throw new Error('RUN_ATTEMPT must be an attempt number');
  const attempt = Number(attemptText);
  if (!/^[a-z_]+$/.test(conclusion ?? '')) throw new Error('RUN_CONCLUSION must be a run conclusion');
  if (conclusion !== 'failure' && conclusion !== 'cancelled') { log(`run ${runId} concluded ${conclusion}; only a failed run is re-run`); return false; }

  // Only a sign run's cancel is ever answered, and a sign run on its first attempt only.
  if (conclusion === 'cancelled' && attempt !== 1) { log(`run ${runId} attempt ${attempt} was cancelled; nothing to do`); return false; }

  const base = `/repos/${repository}/actions/runs/${runId}`;
  const theRun = ended ?? await call({ ...api, path: base });
  requireOwnRun(theRun, { repository, runId });
  const isSign = theRun.path === SIGN_PATH;
  const stopped = conclusion === 'cancelled';
  if (stopped && !isSign) { log(`run ${runId} was cancelled; only a failed run is re-run`); return false; }
  if (isSign && attempt !== 1) { log(`run ${runId} attempt ${attempt}: a desktop sign run is answered on attempt 1 only (RELEASING.md)`); return false; }
  if (theRun.run_attempt > attempt) { log(`run ${runId} attempt ${attempt}: attempt ${Number(theRun.run_attempt)} has begun; nothing to do`); return false; }
  const jobs = await endedJobsOfAttempt({ api, repository, runId, attempt });
  // The sign run's watchdog says nothing about the release, whether it broke or never got a runner itself.
  const judged = isSign ? jobs.filter((job) => job?.name !== SIGN_WATCHDOG_JOB) : jobs;
  const starved = starvedJobs(judged);
  if (stopped && !signStarvedAndStopped(jobs)) { log(`run ${runId} was cancelled, and not by its own watchdog over a starved build alone; nothing dispatched`); return false; }
  if (!stopped && !starvedAlone(judged)) { log(`run ${runId}: no starved job, or a job really failed; nothing to do`); return false; }
  if (isSign && draftIsComplete(jobs)) { log(`run ${runId}: attach succeeded, so the draft is complete and the gate would refuse a fresh desktop sign run; nothing dispatched, and nothing re-run from here: a person re-runs the failed jobs (RELEASING.md)`); return false; }
  if (isSign) return dispatchSign({ api, env, repository, runId, theRun, asked, starved, sleep, now, random, log });
  const why = await whyNoRerun({ api, repository, theRun, attempt, now });
  if (why) { log(`run ${runId}: ${starved.length} job(s) never got a runner, but ${why}; a person re-runs it if it is still wanted`); return false; }
  // Job ids, never names: a fork controls names, and a line starting with :: is a workflow command.
  log(`run ${runId}: ${starved.length} job(s) never got a runner (ids ${starved.map((job) => Number(job.id)).join(', ')}); re-running the failed jobs as attempt ${attempt + 1} of at most ${attemptLimit(theRun, repository)}`);
  await call({ ...api, path: `${base}/rerun-failed-jobs`, method: 'POST' });
  return true;
}

/** One fresh "desktop sign" run on the default branch for the starved run's tag and its newest green release run. */
async function dispatchSign({ api, env, repository, runId, theRun, asked, starved, sleep, now, random, log }) {
  const tag = signRedispatchTag(theRun, { asked });
  if (!tag) { log(`run ${runId}: a desktop sign run that was dispatched (the automation's own asks for itself), or is not for a desktop release tag; not dispatched again (RELEASING.md)`); return false; }
  const branch = env.DEFAULT_BRANCH ?? '';
  if (!/^[A-Za-z0-9][\w./-]*$/.test(branch)) throw new Error('DEFAULT_BRANCH must be a branch name');
  // By event, so that no number of pull request runs on a branch named like the tag pushes the real one off the page.
  const releases = [];
  for (const event of RELEASE_EVENTS) {
    const body = await call({ ...api, path: `/repos/${repository}/${RELEASE_RUNS}?branch=${encodeURIComponent(tag)}&event=${event}&status=success&per_page=10` });
    if (Array.isArray(body?.workflow_runs)) releases.push(...body.workflow_runs);
  }
  const green = releases
    .filter((r) => isOurs(r, repository) && r.path === RELEASE_PATH && RELEASE_EVENTS.includes(r.event) && r.head_branch === tag && Number.isSafeInteger(r.id) && r.id > 0)
    .sort((a, b) => b.id - a.id)[0];
  if (!green) throw new Error(`run ${runId}: no green desktop release run of ${tag}; dispatch desktop sign by hand (RELEASING.md)`);
  // The start of its newest attempt: a release run that a person re-ran the next day counts from then.
  const started = Date.parse(green.run_started_at);
  if (!Number.isFinite(started)) throw new Error(`run ${runId}: run_started_at of release run ${green.id} is malformed; nothing dispatched (RELEASING.md)`);
  if (now() - started > MAX_AGE_MS) { log(`run ${runId}: the green desktop release run ${green.id} is more than ${MAX_AGE_MS / 3600000} hours old; a person dispatches desktop sign (RELEASING.md)`); return false; }
  // Two answers within the same seconds would not see each other, and both fresh runs would fail at their gates. So this
  // looks, waits a random time, and looks again: a run that started meanwhile, ended or not, is the one that counts.
  let seen = null;
  let fresh;
  for (const pause of [SECOND_LOOK_MS[0] + Math.floor(random() * (SECOND_LOOK_MS[1] - SECOND_LOOK_MS[0])), 0]) {
    const ofTag = await signRunsOfTag({ api, repository, tag, runId });
    if (seen && ofTag.some((r) => !seen.has(r.id))) { log(`run ${runId}: another desktop sign run for ${tag} has just started; nothing dispatched`); return false; }
    seen = new Set(ofTag.map((r) => r.id));
    // The gate would refuse a fresh run beside an unfinished one: a person's, or an older one that still builds or is held.
    if (ofTag.some((r) => r.id !== theRun.id && r.status !== 'completed')) { log(`run ${runId}: another desktop sign run for ${tag} is queued or in progress; nothing dispatched`); return false; }
    // Asked twice for one run (a person re-ran the workflow that answered): the run after it is the one that counts.
    if (asked && ofTag.some((r) => r.id > theRun.id)) { log(`run ${runId}: a newer desktop sign run for ${tag} followed it; nothing dispatched`); return false; }
    fresh = ofTag.filter(maybeByThisScript).length;
    if (fresh >= MAX_SIGN_DISPATCHES) { log(`run ${runId}: ${tag} has had ${fresh} fresh desktop sign runs, and the limit is ${MAX_SIGN_DISPATCHES}; a person dispatches the next (RELEASING.md)`); return false; }
    if (pause) await sleep(pause);
  }
  log(`run ${runId}: ${starved.length} job(s) never got a runner; dispatching desktop sign afresh for ${tag} (release run ${green.id}), number ${fresh + 1} of at most ${MAX_SIGN_DISPATCHES}`);
  await call({ ...api, path: `/repos/${repository}/actions/workflows/desktop-sign.yml/dispatches`, method: 'POST', body: { ref: branch, inputs: { tag, release_run: String(green.id) } } });
  return true;
}

// A URL, not a hand-built file:// string, so a path with characters a URL encodes still runs the script.
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  await run(process.env);
}
