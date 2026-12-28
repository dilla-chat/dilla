import { realpathSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { MAX_AGE_MS, MAX_ATTEMPTS, starvation } from './ci-rerun-starved.mjs';

/**
 * desktop-gpui's nightly report: a red nightly opens (or comments on) one tracking issue, a green one comments and closes
 * it. A nightly that is red only because GitHub gave a job no runner is re-run by ci-rerun-starved.yml: its issue is
 * opened once, gets no comment while a re-run follows, and says when none follows any more. The release gate (CI speed plan, Task 5) refuses while an open issue with this title and label exists.
 *
 * Usage: GH_TOKEN=... GITHUB_REPOSITORY=owner/name node scripts/ci-nightly-issue.mjs <success|failure|cancelled> <run url>
 *        GH_TOKEN=... GITHUB_REPOSITORY=owner/name node scripts/ci-nightly-issue.mjs --needs <toJSON(needs)> -- <run url>
 */
export const ISSUE_TITLE = 'nightly desktop-gpui red';
export const ISSUE_LABEL = 'ci-nightly';
const API_ORIGIN = 'https://api.github.com';

/**
 * The two results a needed job may end with for a run to count as green. An allowlist: every other value is red, which
 * covers `failure` and `cancelled`, an empty value, a word GitHub adds later, and `abandoned`, the result a job that never
 * got a runner reports although the documentation of `needs.<job>.result` lists four words (nightly run 51562972317
 * counted as green on it). The ok jobs of both workflows carry the same rule (OK_NEEDS_STEP in
 * scripts/check-ci-workflow.mjs is built from this list).
 */
export const PASSING_RESULTS = ['success', 'skipped'];

/**
 * The workflow's conclusion from its jobs' `needs.*.result` values: a result outside PASSING_RESULTS is a failure, and so
 * is a run where nothing succeeded (all skipped, or no jobs): a nightly that proved nothing is not green.
 */
export const conclusionOf = (results) => (results.every((r) => PASSING_RESULTS.includes(r)) && results.includes('success') ? 'success' : 'failure');

/**
 * The results in `toJSON(needs)`, one per needed job, for conclusionOf: the text the ok jobs' jq rule reads. A need with
 * no `result` gives `undefined`, and text that is not a JSON object of needs gives one result, `unreadable`. Both are
 * outside PASSING_RESULTS: what cannot be read is not green.
 */
export function resultsOfNeeds(json) {
  let needs;
  try { needs = JSON.parse(json); } catch { return ['unreadable']; }
  if (needs === null || typeof needs !== 'object' || Array.isArray(needs)) return ['unreadable'];
  return Object.values(needs).map((need) => need?.result);
}

/** One GitHub API call. Redirects are refused and the token is never logged. A 4xx/5xx is an error unless its status is in `tolerate`. */
async function call({ token, fetchImpl, method = 'GET', path, body, tolerate = [] }) {
  const response = await fetchImpl(new URL(path, API_ORIGIN), {
    method,
    headers: { Authorization: `Bearer ${token}`, Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28', ...(body ? { 'Content-Type': 'application/json' } : {}) },
    body: body ? JSON.stringify(body) : undefined,
    redirect: 'error',
    signal: AbortSignal.timeout(30000),
  });
  if (!response.ok && !tolerate.includes(response.status)) throw new Error(`GitHub API ${method} ${path.split('?')[0]} failed (${response.status})`);
  return response.ok ? response.json() : null;
}

/** The job this script runs in (desktop-gpui.yml): still running, so it is left out when the attempt is judged. */
export const REPORT_JOB = 'nightly-report';

/**
 * Opens, comments on or closes the tracking issue for this nightly's conclusion; resolves to what it did. `starved` is
 * `starvation`'s answer: null for a real failure (or when it could not be told), else whether a re-run follows.
 */
export async function report({ conclusion, runUrl, token, repo, starved = null, fetchImpl = fetch }) {
  const api = (options) => call({ token, fetchImpl, ...options });
  const issues = await api({ path: `/repos/${repo}/issues?labels=${ISSUE_LABEL}&state=open&per_page=100` });
  const existing = issues.find((i) => i.title === ISSUE_TITLE && !i.pull_request);
  if (conclusion === 'success') {
    if (!existing) return 'none';
    await api({ method: 'POST', path: `/repos/${repo}/issues/${existing.number}/comments`, body: { body: `The nightly is green again: ${runUrl}` } });
    await api({ method: 'PATCH', path: `/repos/${repo}/issues/${existing.number}`, body: { state: 'closed', state_reason: 'completed' } });
    return 'closed';
  }
  const gaveUp = starved?.again === false ? `ci-rerun-starved has given up on ${runUrl}: ${starved.why}. Some of its jobs never got a runner and nothing else failed, so \`gh run rerun ${runUrl.split('/').at(-1)} --failed\` tries again.` : null;
  if (existing) {
    if (starved?.again) return 'quiet';
    await api({ method: 'POST', path: `/repos/${repo}/issues/${existing.number}/comments`, body: { body: gaveUp ?? `The nightly is still red: ${runUrl}` } });
    return 'commented';
  }
  const follows = starved?.again ? `Some of its jobs never got a runner and nothing else failed. ci-rerun-starved re-runs them by itself, up to attempt ${MAX_ATTEMPTS} and within ${MAX_AGE_MS / 3600000} hours of the run's creation; a comment here says when it gives up.` : null;
  const note = gaveUp || follows ? `${gaveUp ?? follows}\n\n` : '';
  // The first red nightly must not fail on a missing label; 422 is "already_exists".
  await api({ method: 'POST', path: `/repos/${repo}/labels`, body: { name: ISSUE_LABEL, color: 'b60205', description: 'desktop-gpui nightly failed' }, tolerate: [422] });
  await api({ method: 'POST', path: `/repos/${repo}/issues`, body: { title: ISSUE_TITLE, labels: [ISSUE_LABEL], body: `The desktop-gpui nightly is red: ${runUrl}\n\n${note}This issue closes itself when a nightly goes green. While it is open, the desktop-gpui release gate refuses.` } });
  return 'opened';
}

const isMain = (() => {
  try { return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url)); } catch { return false; }
})();

/** A command line this script cannot act on; the process exits 2 on it. */
export class UsageError extends Error {}
const USAGE = 'usage: GH_TOKEN=... GITHUB_REPOSITORY=owner/name node scripts/ci-nightly-issue.mjs <success|failure|cancelled> <run url>\n       GH_TOKEN=... GITHUB_REPOSITORY=owner/name node scripts/ci-nightly-issue.mjs --needs <toJSON(needs)> -- <run url>';

/**
 * The command line (`args` after the script's name, `env` for the token and the repository): resolves to what `report`
 * did. `--needs` takes the whole needs context as one argument, exactly `--needs <json> -- <run url>`. It used to take
 * the results as words, which the workflow's shell split: an empty result was gone before conclusionOf saw it. A list
 * of words is a usage error now.
 */
export async function main(args, env, fetchImpl = fetch) {
  let conclusion;
  let runUrl;
  let starved = null;
  if (args[0] === '--needs') {
    if (args.length !== 4 || args[2] !== '--') throw new UsageError(USAGE);
    conclusion = conclusionOf(resultsOfNeeds(args[1]));
    runUrl = args[3];
  } else [conclusion, runUrl] = args;
  const { GH_TOKEN: token, GITHUB_REPOSITORY: repo } = env;
  if (!['success', 'failure', 'cancelled'].includes(conclusion) || !runUrl || !token || !repo) throw new UsageError(USAGE);
  // Only the workflow's own form asks: it runs inside the run it reports. An answer that cannot be read is told as a failure.
  if (args[0] === '--needs' && conclusion === 'failure' && /^[1-9]\d*$/.test(env.GITHUB_RUN_ID ?? '') && /^[1-9]\d*$/.test(env.GITHUB_RUN_ATTEMPT ?? '')) {
    try {
      starved = await starvation({ token, repository: repo, runId: env.GITHUB_RUN_ID, attempt: Number(env.GITHUB_RUN_ATTEMPT), self: REPORT_JOB, fetchImpl });
    } catch (error) { console.error(`cannot tell whether the run is only starved (${error.message}); reported as a failure`); }
  }
  return report({ conclusion, runUrl, token, repo, starved, fetchImpl });
}

if (isMain) {
  try {
    console.log(await main(process.argv.slice(2), process.env));
  } catch (error) {
    console.error(error.message);
    process.exit(error instanceof UsageError ? 2 : 1);
  }
}
