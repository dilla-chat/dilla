import { setTimeout as delay } from 'node:timers/promises';
import { realpathSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { ISSUE_TITLE, ISSUE_LABEL } from './ci-nightly-issue.mjs';
import { shouldRerun, starvedJobs } from './ci-rerun-starved.mjs';

/**
 * The release gates (CI speed plan, Task 5). Everything is re-derived from the API, never from the tag's name. A run
 * counts for a tag when its head commit's tree (`GET /repos/{r}/git/commits/{sha}` → `.tree.sha`) equals the tag
 * commit's tree, and never when one of its jobs is named `same-tree: skipped` (a desktop-gpui main push that a PR run covered).
 *
 * server-release.yml (`server`): a green `server.yml` run on the tag's tree from a push to main, never a
 * pull_request run (Jonas, 2026-11-18: a PR run may skip areas; the main push runs every one). Runs of other events are
 * ignored: they neither count, nor are waited for, nor refuse. While there is none but such a run
 * is queued or in progress, it polls every 30 s for up to 150 min. It refuses at once when the tree has no run at all,
 * or one concluded anything but success; and when the bound expires. A push to main never cancels a run that has started,
 * but one that still waits its turn is replaced by a later push and ends cancelled. So does one its
 * ci-watchdog stopped after a failed job, or a person: the refusal names all three.
 *
 * desktop-release.yml (`--workflow=desktop-gpui`):
 *   1. it refuses while an open issue labelled `ci-nightly` (the red nightly's, `nightly desktop-gpui red`) exists;
 *   2. it passes on the newest green `desktop-gpui.yml` run titled exactly `desktop-gpui [nightly]` or
 *      `desktop-gpui [release]` (a schedule or workflow_dispatch run) on the tag's tree that also proves the Bot suites;
 *      a `[pr]` run never counts, nor does a push run on its own;
 *   3. while such a run is queued or in progress it waits for it; otherwise it dispatches desktop-gpui.yml on the tag
 *      (RELEASE_TAG) with tier=release and follows that one run until it is green (pass) or anything else (refuse,
 *      `cancelled` included), all within 150 min. The issue is checked again before it passes.
 *      One exception: when an attempt of the dispatched run failed only because a job never got a runner (GitHub's macOS
 *      capacity; scripts/ci-rerun-starved.mjs decides, a real failure never counts), the gate re-runs the failed jobs
 *      (POST .../rerun-failed-jobs, never retried), keeps following the same run and has RERUN_BOUND_MS more, once. It
 *      does so again after every attempt that only starved, up to MAX_ATTEMPTS, but its bound comes first: GitHub ends a
 *      hosted job after 6 hours, room for some 20 starved attempts.
 *      (The dispatch uses GITHUB_TOKEN, so GitHub raises no workflow_run event and ci-rerun-starved.yml never sees it.)
 *   4. the Bot suites (the two BOT_JOBS shards, botJobState): a tier run proves them with both jobs green in the run
 *      itself, or through main's push proof, the best botJobState over the own push runs on main on the tag's tree (the
 *      `same-tree: skipped` marker does not void this proof: such a push still runs the Bot shards). One job alone
 *      proves nothing, and two runs never add up: one run must have both green. Every main push runs those shards, so
 *      the dispatch passes bot=false while the push proof is green or running, and the release run skips them
 *      (desktop-gpui.yml's WITH_BOT). A green tier run without Bot jobs waits while the push proof is running, and does
 *      not count when it is red or missing; a dispatched run green without them follows the push proof the same way, and
 *      refuses when it is not green, pointing at a hand-run desktop-release.yml (whose dispatch then runs the shards).
 * Without RELEASE_TAG (desktop-sign.yml's gate, which may not dispatch) step 3 refuses instead of dispatching; it counts
 * runs and waits exactly as above.
 * A main push run that waits its turn (concurrency) or was replaced while waiting has no Bot jobs, so the release run runs them.
 * A green server run never satisfies the desktop-gpui gate, nor a desktop-gpui run the server gate.
 *
 * Usage: GH_TOKEN=... GITHUB_REPOSITORY=owner/name [RELEASE_TAG=...] node scripts/server-release-gate.mjs [--workflow=desktop-gpui] <tag commit sha>
 */
const API_ORIGIN = 'https://api.github.com';
const RETRY_DELAYS = [1000, 3000];
const COMMIT = /^[a-f0-9]{40}$/;
const TAG_NAME = /^[\w][\w.+-]*$/;
/** The workflows a release may gate on: a label for messages and the workflow file that identifies its runs. */
export const GATED_WORKFLOWS = {
  server: { name: 'server', file: 'server.yml' },
  'desktop-gpui': { name: 'desktop-gpui', file: 'desktop-gpui.yml' },
};
/** The run titles (desktop-gpui.yml's run-name) a desktop-gpui release accepts, and the events that produce them. */
export const ACCEPTED_TITLES = { 'desktop-gpui [nightly]': ['schedule', 'workflow_dispatch'], 'desktop-gpui [release]': ['workflow_dispatch'] };
export const RELEASE_TITLE = 'desktop-gpui [release]';
/** The job a main push covered by a PR run carries (Task 6); such a run proves nothing. */
export const SKIPPED_JOB = 'same-tree: skipped';
/**
 * desktop-gpui.yml's two Linux Bot shard jobs (BOT_SHARDS in scripts/ci-areas.mjs; written out, because the check-tree
 * job checks this file out without that one): a release run proves the Bot suites with both, or main's push run does.
 */
export const BOT_JOBS = ['gpui-linux-x64-bot', 'gpui-linux-x64-bot-app'];
const BOT_NAMES = BOT_JOBS.join(' and ');
const POLL_MS = 30 * 1000;
export const BOUND_MS = 150 * 60 * 1000;
/**
 * What the first re-run of a starved dispatched run adds to the bound, for that and all further ones. The sum stays under the
 * 360 minutes GitHub gives a hosted job (desktop-release.yml's `tag` job sets no timeout of its own), so the gate refuses in
 * its own words.
 */
export const RERUN_BOUND_MS = 190 * 60 * 1000;
/** How long a dispatched run may take to show up in the listing before the gate gives up on it. */
const APPEAR_MS = 10 * 60 * 1000;
/** GitHub's clock and the runner's may differ: a dispatched run created this much before the dispatch still counts. */
const CLOCK_SKEW_MS = 60 * 1000;
const MAX_JOB_PAGES = 20;

/** One GitHub API request. A GET is retried on a 5xx or a network error; a 4xx is not, nor a POST. Redirects are refused and the token is never logged. */
export async function request({ token, fetchImpl, sleep, log, path, method = 'GET', body }) {
  const attempts = method === 'GET' ? RETRY_DELAYS.length + 1 : 1;
  for (let attempt = 1; ; attempt++) {
    const last = attempt >= attempts;
    // The log names the path (no query) and the status or error class only.
    const retry = async (reason) => { log(`GitHub API ${method} ${path.split('?')[0]} ${reason}; retrying (attempt ${attempt + 1} of ${attempts})`); await sleep(RETRY_DELAYS[attempt - 1]); };
    let response;
    try {
      response = await fetchImpl(new URL(path, API_ORIGIN), {
        method,
        headers: { Authorization: `Bearer ${token}`, Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28', ...(body ? { 'Content-Type': 'application/json' } : {}) },
        body: body ? JSON.stringify(body) : undefined,
        redirect: 'error',
        signal: AbortSignal.timeout(30000),
      });
    } catch (error) {
      if (last) throw error;
      await retry(`network error (${error?.name ?? 'Error'})`);
      continue;
    }
    if (response.status >= 500 && response.status <= 599 && !last) { await response.body?.cancel(); await retry(`failed (${response.status})`); continue; }
    if (!response.ok) throw new Error(`GitHub API ${method} ${path.split('?')[0]} failed (${response.status})`);
    // A write's answer is never parsed: any 2xx (204, or 201 with an empty body or none) is success.
    if (response.status === 204 || method !== 'GET') { await response.body?.cancel(); return null; }
    return response.json();
  }
}

/**
 * A run of the gated workflow in this repository (not a fork's), whatever its event, branch, commit or status. GitHub
 * reports a workflow's `run-name` in the run's `name`, so the workflow file's path identifies it, never `name`.
 */
export const isOwnRun = (r, repository, { file }) => r && r.path === `.github/workflows/${file}`
  && r.repository?.full_name === repository && r.head_repository?.full_name === repository
  && typeof r.head_sha === 'string' && COMMIT.test(r.head_sha)
  && Number.isSafeInteger(r.id) && r.id > 0 && Number.isSafeInteger(r.run_number);

/** A server run the server gate may take: a push to main (every area on); never a pull_request run. The workflow_dispatch branch is dormant: server.yml has no dispatch trigger. */
export const isFullServerRun = (r) => (r.event === 'push' && r.head_branch === 'main') || r.event === 'workflow_dispatch';

/** A desktop-gpui run of the nightly or release tier: its title is exactly the tier's and its event can produce it. */
const isTierRun = (r) => Object.hasOwn(ACCEPTED_TITLES, r.display_title ?? '') && ACCEPTED_TITLES[r.display_title].includes(r.event);

export const isGreen = (r) => r.status === 'completed' && r.conclusion === 'success';
const newestFirst = (a, b) => b.run_number - a.run_number || b.id - a.id;
const duration = (ms) => (ms % 60000 === 0 ? `${ms / 60000} min` : `${ms / 1000} s`);
const runsOf = (result) => (Array.isArray(result?.workflow_runs) ? result.workflow_runs : []);

/** Every job of run `r` (every attempt, every page), as GitHub lists them; `api(path)` is a bound `request`. Throws when the list is incomplete. */
export async function runJobs(api, repository, r) {
  const all = [];
  for (let page = 1; ; page++) {
    const result = await api(`/repos/${repository}/actions/runs/${r.id}/jobs?filter=all&per_page=100&page=${page}`);
    const jobs = Array.isArray(result?.jobs) ? result.jobs : null;
    if (!jobs || !Number.isSafeInteger(result.total_count)) throw new Error(`GitHub returned a malformed job list for run ${r.id}`);
    all.push(...jobs);
    if (all.length >= result.total_count) break;
    if (!jobs.length || page >= MAX_JOB_PAGES) throw new Error(`cannot list every job of run ${r.id}`);
  }
  return all;
}

/**
 * The state of the BOT_JOBS among `jobs` (every attempt). Of one job: 'success' when any attempt completed green, else
 * 'pending' while one has not completed, else 'failed'. Of the run: 'success' when both jobs are green, 'failed' when
 * either is red, else 'pending', and null when it has neither. When only one is listed, the other has not come yet while
 * the run (`runStatus`) is in progress, 'pending'; once it has completed, half the suites prove nothing, 'failed'.
 */
export function botJobState(jobs, runStatus = 'completed') {
  const states = BOT_JOBS.map((name) => {
    const own = jobs.filter((j) => j?.name === name);
    if (own.some((j) => j.status === 'completed' && j.conclusion === 'success')) return 'success';
    if (own.some((j) => j.status !== 'completed')) return 'pending';
    return own.length ? 'failed' : null;
  });
  if (states.every((state) => state === null)) return null;
  if (states.includes('failed') || (states.includes(null) && runStatus === 'completed')) return 'failed';
  return states.every((state) => state === 'success') ? 'success' : 'pending';
}
/** botJobState's order, best first; the push proof is the best state over main's push runs on the tree. */
const BOT_RANK = ['success', 'pending', 'failed', null];

export async function run(env, sha, { fetchImpl = fetch, sleep = (ms) => delay(ms), log = (line) => console.log(line), now = () => Date.now(), pollMs = POLL_MS, boundMs = BOUND_MS, workflow = 'server' } = {}) {
  if (!Object.hasOwn(GATED_WORKFLOWS, workflow)) throw new Error(`Unknown gated workflow: ${workflow}`);
  const gated = GATED_WORKFLOWS[workflow];
  const label = gated.name;
  const { GH_TOKEN: token, GITHUB_REPOSITORY: repository, RELEASE_TAG: tag } = env;
  if (!token) throw new Error('GH_TOKEN is required');
  if (!/^[\w.-]+\/[\w.-]+$/.test(repository ?? '')) throw new Error('GITHUB_REPOSITORY must be owner/name');
  if (typeof sha !== 'string' || !COMMIT.test(sha)) throw new Error('The tag commit sha must be 40 lowercase hex characters');
  if (tag !== undefined && tag !== '' && (typeof tag !== 'string' || !TAG_NAME.test(tag) || tag.includes('..'))) throw new Error('RELEASE_TAG must be a plain tag name');

  const api = (path, extra = {}) => request({ token, fetchImpl, sleep, log, path, ...extra });
  const trees = new Map();
  const treeOf = async (commit) => {
    if (!trees.has(commit)) {
      const tree = (await api(`/repos/${repository}/git/commits/${commit}`))?.tree?.sha;
      if (typeof tree !== 'string' || !COMMIT.test(tree)) throw new Error(`GitHub returned no tree for commit ${commit}`);
      trees.set(commit, tree);
    }
    return trees.get(commit);
  };
  /** Every job of a run (every attempt, every page); cached per attempt once the run has completed, never while it runs. */
  const jobCache = new Map();
  const jobsOf = async (r) => {
    const key = `${r.id}:${r.run_attempt}`;
    if (jobCache.has(key)) return jobCache.get(key);
    const jobs = await runJobs(api, repository, r);
    if (r.status === 'completed') jobCache.set(key, jobs);
    return jobs;
  };
  /** Whether any job of the run is the skipped marker. */
  const isSkipped = async (r) => (await jobsOf(r)).some((j) => j?.name === SKIPPED_JOB);
  /** The newest green run among `runs` without the skipped job, or null. */
  const firstCounting = async (runs) => {
    for (const r of runs.filter(isGreen).sort(newestFirst)) {
      if (await isSkipped(r)) { log(`${label} run ${r.id} (#${r.run_number}) is green but has a "${SKIPPED_JOB}" job; it does not count`); continue; }
      return r;
    }
    return null;
  };
  const tagTree = await treeOf(sha);
  /** The own runs from `listings` (deduplicated) whose head commit has the tag's tree. */
  const onTree = async (listings, keep = () => true) => {
    const byId = new Map();
    for (const path of listings) for (const r of runsOf(await api(path))) if (isOwnRun(r, repository, gated) && keep(r)) byId.set(r.id, r);
    const out = [];
    for (const r of byId.values()) if (r.head_sha === sha || await treeOf(r.head_sha) === tagTree) out.push(r);
    return out;
  };
  const what = workflow === 'server' ? 'server run' : `${label} [nightly] or [release] run`;
  const refuse = (why) => new Error(`There is no green ${what} on the tree of ${sha} (${tagTree})${why}; the ${label} release needs one`);
  const started = now();
  let bound = boundMs; // the first re-run of a starved dispatched run raises it, once
  const waitOr = async (pending) => {
    const waited = now() - started;
    if (waited + pollMs > bound) throw refuse(`: ${label} run ${pending.id} (#${pending.run_number}) is still ${String(pending.status)} after ${duration(bound)}`);
    log(`${label} run ${pending.id} (#${pending.run_number}) is ${String(pending.status)} on the tree of ${sha}; waiting ${duration(pollMs)} (${duration(waited)} of ${duration(bound)} so far)`);
    await sleep(pollMs);
  };

  if (workflow === 'server') {
    const listings = [`/repos/${repository}/actions/workflows/${gated.file}/runs?head_sha=${sha}&per_page=100`, `/repos/${repository}/actions/workflows/${gated.file}/runs?per_page=100`];
    for (;;) {
      const runs = await onTree(listings, isFullServerRun);
      const green = await firstCounting(runs);
      if (green) {
        log(`${label} run ${green.id} (#${green.run_number}, ${green.event} on ${green.head_sha}) is green on the tree of ${sha}`);
        return green;
      }
      const red = runs.find((r) => r.status === 'completed' && r.conclusion !== 'success');
      if (red) throw refuse(`: ${label} run ${red.id} (#${red.run_number}) concluded ${String(red.conclusion)}${red.conclusion === 'cancelled' ? ' (a later push to main replaced it while it waited, its ci-watchdog stopped it after a failed job, or a person cancelled it): see which, then docs/dev/testing.md, "When the gate refuses"' : ''}`);
      const pending = runs.find((r) => r.status !== 'completed');
      if (!pending) throw refuse('');
      await waitOr(pending);
    }
  }

  // desktop-gpui: the nightly issue, then a nightly/release run on the tree, else a dispatched release run.
  const pushListing = [`/repos/${repository}/actions/workflows/${gated.file}/runs?event=push&branch=main&per_page=100`];
  /** Main's push proof of the Bot suites: the best botJobState over the own main push runs on the tree, and its run. */
  const pushProof = async () => {
    let best = { state: null, run: null };
    for (const r of (await onTree(pushListing, (x) => x.event === 'push' && x.head_branch === 'main')).sort(newestFirst)) {
      const state = botJobState(await jobsOf(r), r.status);
      if (BOT_RANK.indexOf(state) < BOT_RANK.indexOf(best.state)) best = { state, run: r };
    }
    return best;
  };
  const proofLine = (proof) => (proof.run ? `main's push run ${proof.run.id} (#${proof.run.run_number}) has ${{ success: 'green', pending: 'running', failed: 'red or missing' }[proof.state]} ${BOT_NAMES} jobs` : `main has no push run on the tree with the ${BOT_NAMES} jobs`);
  const NO_PUSH_BOT = `: main's push run on this tree does not have both ${BOT_NAMES} jobs green; run desktop-release.yml by hand from the tag to dispatch a release run with the Bot shards`;
  const issueCheck = async () => {
    const issues = await api(`/repos/${repository}/issues?labels=${ISSUE_LABEL}&state=open&per_page=100`);
    if (!Array.isArray(issues)) throw new Error('GitHub returned a malformed issue list');
    // The nightly's own issue first; any other open issue with the label blocks just the same.
    const real = issues.filter((i) => i && !i.pull_request);
    const open = real.find((i) => i.title === ISSUE_TITLE) ?? real[0];
    if (open) throw new Error(`The ${label} release is refused while issue #${open.number} "${String(open.title)}" (label ${ISSUE_LABEL}) is open; a green nightly closes it`);
  };
  await issueCheck();
  const pass = async (r) => {
    await issueCheck();
    log(`${label} run ${r.id} (#${r.run_number}, "${r.display_title}" on ${r.head_sha}) is green on the tree of ${sha}`);
    return r;
  };
  const tierListings = ['schedule', 'workflow_dispatch'].map((event) => `/repos/${repository}/actions/workflows/${gated.file}/runs?event=${event}&per_page=100`);
  let discounted = ''; // why the last green tier run did not count for want of the Bot suites, for the refusal
  for (;;) {
    const runs = await onTree(tierListings, isTierRun);
    let proof; // main's push proof, read once per poll and only when a green run needs it
    let waitOn = null; // main's push run whose Bot jobs are still running, which a green run without them waits for
    discounted = '';
    for (const r of runs.filter(isGreen).sort(newestFirst)) {
      if (await isSkipped(r)) { log(`${label} run ${r.id} (#${r.run_number}) is green but has a "${SKIPPED_JOB}" job; it does not count`); continue; }
      const own = botJobState(await jobsOf(r), r.status);
      if (own === 'success') return pass(r);
      proof ??= await pushProof();
      if (proof.state === 'success') {
        log(`${label} run ${r.id} (#${r.run_number}) does not have both ${BOT_NAMES} jobs green itself; ${proofLine(proof)}, which counts for it`);
        return pass(r);
      }
      if (own === null && proof.state === 'pending') { waitOn ??= proof.run; continue; }
      log(`${label} run ${r.id} (#${r.run_number}) is green but does not have both ${BOT_NAMES} jobs green and ${proofLine(proof)}; it does not count`);
      discounted ||= `: ${label} run ${r.id} (#${r.run_number}) does not have both ${BOT_NAMES} jobs green and ${proofLine(proof)},`;
    }
    const pending = runs.filter((r) => r.status !== 'completed').sort(newestFirst)[0] ?? waitOn;
    if (!pending) break;
    if (pending === waitOn) log(`${label} run ${pending.id} (#${pending.run_number}) is main's push run on the tree and its ${BOT_NAMES} jobs are not both done; a green tier run without them waits for it`);
    await waitOr(pending);
  }

  if (!tag) throw refuse(`${discounted} and no RELEASE_TAG to dispatch a release-tier run on`);
  // The nightly may have gone red while the gate waited: do not spend a ~2 h Mac run on a tree that is refused anyway.
  await issueCheck();
  const dispatchedListing = `/repos/${repository}/actions/workflows/${gated.file}/runs?event=workflow_dispatch&head_sha=${sha}&per_page=100`;
  const before = new Set(runsOf(await api(dispatchedListing)).map((r) => r?.id));
  // Main's push run already runs the Bot shards: while its Bot jobs are green or running, the release run leaves them out.
  const dispatchProof = await pushProof();
  const bot = dispatchProof.state === 'success' || dispatchProof.state === 'pending' ? 'false' : 'true';
  const dispatchedAt = now();
  log(`no green ${what} on the tree of ${sha}; ${proofLine(dispatchProof)}; dispatching ${gated.file} on ${tag} with tier=release bot=${bot}`);
  await api(`/repos/${repository}/actions/workflows/${gated.file}/dispatches`, { method: 'POST', body: { ref: tag, inputs: { tier: 'release', bot } } });
  // The dispatch answers without a run id: the new run is the newest release-tier dispatch run of this commit and tag
  // that the listing did not hold before the dispatch, created no earlier than it.
  const isOurs = (r) => isOwnRun(r, repository, gated) && !before.has(r.id) && r.event === 'workflow_dispatch' && r.display_title === RELEASE_TITLE
    && r.head_sha === sha && r.head_branch === tag && Date.parse(r.created_at) >= dispatchedAt - CLOCK_SKEW_MS;
  let ours;
  for (;;) {
    ours = runsOf(await api(dispatchedListing)).filter(isOurs).sort(newestFirst)[0];
    if (ours) break;
    const waited = now() - dispatchedAt;
    if (waited + pollMs > Math.min(APPEAR_MS, boundMs - (dispatchedAt - started))) throw refuse(`: the dispatched ${RELEASE_TITLE} run on ${tag} did not appear within ${duration(waited)}`);
    log(`waiting ${duration(pollMs)} for the dispatched ${RELEASE_TITLE} run on ${tag} to appear`);
    await sleep(pollMs);
  }
  log(`following ${label} run ${ours.id} (#${ours.run_number}), dispatched on ${tag}`);
  /** Every job of one attempt of the run, paged like ci-rerun-starved does. */
  const attemptJobs = async (id, attempt) => {
    const jobs = [];
    for (let page = 1; ; page++) {
      const result = await api(`/repos/${repository}/actions/runs/${id}/attempts/${attempt}/jobs?per_page=100&page=${page}`);
      if (!Array.isArray(result?.jobs)) throw new Error(`GitHub returned a malformed job list for run ${id}`);
      jobs.push(...result.jobs);
      if (result.jobs.length < 100) return jobs;
      if (page >= MAX_JOB_PAGES) throw new Error(`cannot list every job of run ${id}`);
    }
  };
  let reran = 0; // the newest attempt this gate has re-run
  for (;;) {
    const r = await api(`/repos/${repository}/actions/runs/${ours.id}`);
    if (!r || r.id !== ours.id || !isOwnRun(r, repository, gated) || r.head_sha !== sha || r.display_title !== RELEASE_TITLE || r.event !== 'workflow_dispatch') {
      throw refuse(`: run ${ours.id} no longer looks like the dispatched ${RELEASE_TITLE} run`);
    }
    // Right after a re-run the run may still read as the completed attempt before it: keep waiting for the next one.
    if (r.status === 'completed' && !(r.run_attempt <= reran)) {
      if (r.conclusion === 'failure') {
        const jobs = await attemptJobs(r.id, r.run_attempt);
        // A job not final yet may still fail for real or recover: judge only once every job of the attempt has completed.
        if (jobs.some((j) => j?.status !== 'completed')) { await waitOr(r); continue; }
        if (shouldRerun({ attempt: r.run_attempt, conclusion: r.conclusion, jobs })) {
          // Job ids, never names (a fork controls names).
          log(`${label} run ${r.id}: ${starvedJobs(jobs).length} job(s) never got a runner (ids ${starvedJobs(jobs).map((j) => Number(j.id)).join(', ')}); re-running the failed jobs as attempt ${r.run_attempt + 1}`);
          if (!reran) bound += RERUN_BOUND_MS;
          reran = r.run_attempt;
          try {
            await api(`/repos/${repository}/actions/runs/${r.id}/rerun-failed-jobs`, { method: 'POST' });
          } catch (error) {
            throw refuse(`: the dispatched ${label} run ${r.id} could not be re-run after a starved job (${error.message})`);
          }
          await sleep(pollMs);
          continue;
        }
      }
      if (r.conclusion !== 'success') throw refuse(`: the dispatched ${label} run ${r.id} (#${r.run_number}) concluded ${String(r.conclusion)}`);
      if (await isSkipped(r)) throw refuse(`: the dispatched ${label} run ${r.id} has a "${SKIPPED_JOB}" job`);
      if (botJobState(await jobsOf(r), r.status) === 'success') return pass(r);
      // Green without both Bot jobs green itself (dispatched with bot off): main's push run must prove the Bot suites.
      const proof = await pushProof();
      if (proof.state === 'success') {
        log(`${label} run ${r.id} (#${r.run_number}) does not have both ${BOT_NAMES} jobs green itself; ${proofLine(proof)}, which counts for it`);
        return pass(r);
      }
      if (proof.state !== 'pending') { log(`${label} run ${r.id} (#${r.run_number}) is green but ${proofLine(proof)}; it does not count`); throw refuse(NO_PUSH_BOT); }
      log(`${label} run ${r.id} (#${r.run_number}) is green without the ${BOT_NAMES} jobs; waiting for main's push run ${proof.run.id} (#${proof.run.run_number}), whose Bot jobs are still running`);
      await waitOr(proof.run);
      continue;
    }
    await waitOr(r);
  }
}

function isMain() {
  try { return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url)); } catch { return false; }
}
if (isMain()) {
  const args = process.argv.slice(2);
  const flag = args.length === 2 ? /^--workflow=(.+)$/.exec(args[0]) : null;
  if (args.length !== 1 && !flag) throw new Error('Usage: server-release-gate.mjs [--workflow=desktop-gpui] TAG_SHA');
  await run(process.env, args.at(-1), { workflow: flag ? flag[1] : 'server' });
}
