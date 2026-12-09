import { execFileSync } from 'node:child_process';
import { appendFileSync, realpathSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';
import { GATED_WORKFLOWS, isGreen, isOwnRun, request } from './server-release-gate.mjs';

/**
 * The diff base of a push to main in desktop-gpui.yml (release split, ruling T4-b): the newest main commit whose own
 * desktop-gpui push run concluded success, and which is an ancestor of the pushed commit. The changes job diffs from
 * it (PUSH_BASE_SHA in scripts/ci-areas.mjs), so a server-only or docs-only merge after a green desktop state runs no
 * gpui, macOS or Windows job, while a desktop change whose own main run failed or was cancelled is still inside the
 * diff of the next push and gets tested. A push run that same-tree covered counts as green: its pull_request run ran
 * every desktop job green (scripts/ci-same-tree.mjs, COVERING_JOBS).
 *
 * Fail closed: no green run among the newest MAX_RUNS, an API error, a malformed answer and a commit the checkout does
 * not have all give no base, and the push turns every area on. The log carries counts and short reasons only.
 *
 * Usage (in the changes job): GH_TOKEN=... WORKFLOW_FILE=desktop-gpui.yml node scripts/ci-push-base.mjs
 *   reads GITHUB_REPOSITORY, GITHUB_SHA, GITHUB_EVENT_NAME, GITHUB_REF and appends `base=<sha>` (or `base=`) to GITHUB_OUTPUT.
 */
const COMMIT = /^[a-f0-9]{40}$/;
const BASE = 'main';
/** The newest push runs looked at before giving up (every area on). */
export const MAX_RUNS = 50;

/**
 * The base commit, or null for "every area". `isAncestor(commit)` is true or false, and throws when the commit is not
 * in the checkout (an unreachable base fails closed rather than being skipped for an older one).
 */
export async function findPushBase({ sha, workflowFile, token, repo, isAncestor, fetchImpl = fetch, sleep = (ms) => delay(ms), log = (line) => console.log(line) }) {
  try {
    const gated = Object.values(GATED_WORKFLOWS).find((w) => w.file === workflowFile);
    if (!gated) throw new Error('unknown workflow file');
    if (!token) throw new Error('GH_TOKEN is required');
    if (!/^[\w.-]+\/[\w.-]+$/.test(repo ?? '')) throw new Error('the repository must be owner/name');
    if (typeof sha !== 'string' || !COMMIT.test(sha)) throw new Error('the pushed sha must be 40 lowercase hex characters');
    const listing = await request({ token, fetchImpl, sleep, log, path: `/repos/${repo}/actions/workflows/${gated.file}/runs?branch=${BASE}&event=push&status=completed&per_page=${MAX_RUNS}` });
    if (!Array.isArray(listing?.workflow_runs)) throw new Error('GitHub returned a malformed run list');
    const green = listing.workflow_runs
      .filter((r) => isOwnRun(r, repo, gated) && r.event === 'push' && r.head_branch === BASE && isGreen(r) && r.head_sha !== sha)
      .sort((a, b) => b.run_number - a.run_number || b.id - a.id)
      .slice(0, MAX_RUNS);
    for (const [i, r] of green.entries()) {
      if (isAncestor(r.head_sha)) {
        log(`push-base: the newest green main push run that HEAD contains is ${i + 1} of ${green.length}; the areas come from its diff`);
        return r.head_sha;
      }
    }
    log(`push-base: none of ${green.length} green main push runs is on HEAD's history; every area runs`);
    return null;
  } catch (error) {
    // A short reason only: GitHub's status, or this script's own message, never a path or a URL.
    const status = /failed \((\d{3})\)/.exec(String(error?.message))?.[1];
    const own = /^(unknown workflow file|GH_TOKEN is required|the repository must be owner\/name|the pushed sha must be 40 lowercase hex characters|GitHub returned a malformed run list|the base commit is not in the checkout)$/.test(String(error?.message));
    log(`push-base: ${status ? `GitHub answered ${status}` : own ? error.message : `the lookup failed (${error?.name ?? 'Error'})`}; every area runs`);
    return null;
  }
}

/** `git merge-base --is-ancestor`: 0 is yes, 1 is no, anything else (a commit the checkout lacks) throws. */
export function gitIsAncestor(commit, head = 'HEAD', cwd = undefined) {
  try {
    execFileSync('git', ['merge-base', '--is-ancestor', commit, head], { cwd, stdio: 'ignore' });
    return true;
  } catch (error) {
    if (error?.status === 1) return false;
    throw new Error('the base commit is not in the checkout');
  }
}

/** The step's entry point: on a push to main, looks the base up; always appends `base=` to GITHUB_OUTPUT. */
export async function main(env, { fetchImpl = fetch, sleep, log = (line) => console.log(line), isAncestor = gitIsAncestor } = {}) {
  let base = null;
  if (env.GITHUB_EVENT_NAME === 'push' && env.GITHUB_REF === `refs/heads/${BASE}`) {
    base = await findPushBase({ sha: env.GITHUB_SHA, workflowFile: env.WORKFLOW_FILE, token: env.GH_TOKEN, repo: env.GITHUB_REPOSITORY, isAncestor, fetchImpl, ...(sleep ? { sleep } : {}), log });
  } else {
    log('push-base: not a push to main; every area runs');
  }
  if (!env.GITHUB_OUTPUT) throw new Error('GITHUB_OUTPUT is required');
  appendFileSync(env.GITHUB_OUTPUT, `base=${base ?? ''}\n`);
  return base;
}

function isMain() {
  try { return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url)); } catch { return false; }
}
if (isMain()) await main(process.env);
