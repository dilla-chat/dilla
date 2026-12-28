#!/usr/bin/env node
// The gate of desktop-sign.yml (GPUI release plan, Task 14a; Review Focus 3 and 4).
//
// desktop-sign.yml is a workflow_run workflow: GitHub always runs main's copy, so only main's code is ever near
// the desktop-release environment's keys. The run that triggered it (desktop-release.yml, a tag run) is an
// untrusted hint: its head_branch names a tag and its id names a run, nothing more. A sign run starved of a runner is
// dispatched afresh on main (ci-rerun-starved.mjs, alpha.33 Task 2); its tag and release_run inputs are the same
// untrusted hints. This gate re-derives everything from the API and git, and refuses unless all of it holds:
//   1. it runs as main's desktop-sign.yml, a workflow_run or a workflow_dispatch, on its first attempt (a partial
//      re-run would reuse this gate's outputs without re-running it), and no other desktop-sign run is queued, in
//      progress or waiting for its reviewer (a held release): none of the newest runs but this one is unfinished
//      (a fork's pull request run listed under the same file is none of ours);
//   2. the hint is a desktop release tag (TAG: desktop-v<X.Y.Z>-alpha.<N>, or desktop-gpui-v<X.Y.Z>-alpha.<N> in the
//      old format, at 0.2.0 or later; the D9 dry run only as desktop-gpui-v0.0.0-alpha.0); the API resolves it to its
//      commit;
//   3. the triggering run is desktop-release.yml of this repository, for exactly that tag and commit, and green;
//   4. the commit is an ancestor of origin/main, and dilla-desktop's Cargo version there is the tag's;
//   4b. (the release hold, backlog R4) when the desktop notes at that commit name a server release, on a line starting
//      with `Server:`, the environment desktop-publish has a required reviewer, so the publish job will wait for the
//      owner's go, and it lets main deploy (no branch policy, or `main` in its branch list), so it will not refuse
//      the publish job after the builds. Notes without the line, or no notes file at the commit, ask nothing of the
//      environment;
//   5. the commit's tree has a green nightly or release desktop-gpui run and no ci-nightly issue is open
//      (scripts/server-release-gate.mjs --workflow=desktop-gpui; without RELEASE_TAG it never dispatches);
//   6. no desktop release with a higher version is public (requireNotOvertaken: an old tag released late would be
//      published after a newer release), and the tag's release is a draft prerelease made by github-actions[bot],
//      holding exactly the five Linux assets and SHA256SUMS, each uploaded by github-actions[bot];
//   7. the downloaded files' SHA-256 equal the API's asset digests and SHA256SUMS, and each Linux asset verifies under
//      `gh attestation verify` (signed by desktop-release.yml at that tag and commit, in the triggering run, on a
//      GitHub-hosted runner) with an attestation whose subjects are exactly the five assets and their digests.
// Outputs (GITHUB_OUTPUT): tag, version, sha, release_run, release_id, sums_sha256, dry_run, and hold: whether 4b found
// a declared hold (`true` or `false`). The verified files stay in the download directory for the workflow to pass on
// as an artifact.
//
// The jobs after attach (publish, store-submit, feed) may run on a later attempt of the same run, and then read these
// outputs again while this gate has not re-run. That is why publish does not rest on them: before it acts it checks the
// release against the signed feed and the SHA256SUMS attach uploaded (desktop-sign.yml), and asks again what only the
// gate asked before (fix round 2): `not-overtaken`, and `hold-is-on`.
//
// `check-feed` is the cross-check of the sign, attach and publish jobs: a signed feed verifies under the pinned key,
// names the release's version (with --tag: it is the format-2 feed, and names the release's tag too), and lists exactly
// the files in a directory by size and sha512.
//
// `not-overtaken` is step 6's first half by itself, for publish: a re-run of publish passes no gate, so before it
// publishes it asks again whether a newer desktop release went public meanwhile (fix round 2, A). One function
// (requireNotOvertaken) serves the gate and the command.
//
// `hold-is-on` is 4b's second half by itself, for publish (fix round 2, B): the environment still has its required
// reviewer. The gate read it once, before the builds; publish runs later, and on a re-run much later. The workflow
// asks unless the gate's `hold` output is the word `false`, so an output that was lost asks too.
//
// Usage:
//   GH_TOKEN=... HINT_TAG=... HINT_RUN=... desktop-gpui-gate.mjs gate <download-dir>
//   desktop-gpui-gate.mjs check-feed <feed.json> <feed.json.sig> <version> <assets-dir> [--tag <tag>]
//   GH_TOKEN=... GITHUB_REPOSITORY=... desktop-gpui-gate.mjs not-overtaken <tag>
//   GH_TOKEN=... GITHUB_REPOSITORY=... desktop-gpui-gate.mjs hold-is-on
import { createHash } from 'node:crypto';
import { pathToFileURL } from 'node:url';
import { execFileSync } from 'node:child_process';
import { appendFileSync, readdirSync, readFileSync, mkdirSync, lstatSync, realpathSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { run as greenRunGate } from './server-release-gate.mjs';
import { assetNames, loadTrust, verify as verifyFeed } from './desktop-gpui-feed.mjs';
import { serverLines } from './check-release-notes.mjs';
import { compareVersions } from './desktop-gpui-release-notes.mjs';

export const SIGN_WORKFLOW = '.github/workflows/desktop-sign.yml';
export const RELEASE_WORKFLOW = '.github/workflows/desktop-release.yml';
export const RELEASE_WORKFLOW_NAME = 'desktop release';
/** D9: the throwaway dry-run tag's version. Everything runs except taking the release out of draft and the feed. */
export const DRY_RUN_VERSION = '0.0.0-alpha.0';
/**
 * A desktop release tag (release split): desktop-v<X.Y.Z>-alpha.<N> or the old desktop-gpui-v<X.Y.Z>-alpha.<N>, at
 * 0.2.0 or later by X.Y.Z (major above 0, or major 0 and minor 2 or more; so Electron's desktop-v0.1.0-beta.5 never
 * is one), or the D9 dry run desktop-gpui-v0.0.0-alpha.0, only in the old format: a desktop-v* tag cannot be deleted.
 * The version is group 1 (the dry run) or group 2.
 *
 * Alpha tags only. Widen this BEFORE the first desktop release without `-alpha.N`: requireNotOvertaken skips a tag it
 * does not know, so an old alpha could be published after a stable release.
 */
export const TAG = /^(?:desktop-gpui-v(0\.0\.0-alpha\.0)|(?:desktop-gpui-v|desktop-v)((?:[1-9]\d*\.(?:0|[1-9]\d*)|0\.(?:[2-9]|[1-9]\d+))\.(?:0|[1-9]\d*)-alpha\.(?:0|[1-9]\d*)))$/;
/** `{ tag, version }` of a desktop release tag (TAG), or null. */
export function parseTag(text) {
  const match = typeof text === 'string' ? TAG.exec(text) : null;
  return match ? { tag: match[0], version: match[1] ?? match[2] } : null;
}
export const LINUX_SUFFIXES = Object.freeze(['linux-x64.AppImage', 'linux-x64.tar.gz', 'linux-x64.deb', 'linux-x64.rpm', 'linux-x64.aur.tar.gz']);
export const BOT = 'github-actions[bot]';
/** A run is active while it is `waiting` too: a held release waits in publish, and no other release may overtake it. */
export const ACTIVE_STATUSES = Object.freeze(['queued', 'in_progress', 'waiting', 'requested', 'pending']);
/** What starts desktop-sign.yml. A pull request can give its own copy another trigger, and GitHub lists that run under this file. */
const SIGN_EVENTS = Object.freeze(['workflow_run', 'workflow_dispatch']);
/** Whether a listed run says itself that it is not one of ours: another event, or a fork's. One that does not say blocks. */
const isForeignRun = (run, repo) => (typeof run?.event === 'string' && !SIGN_EVENTS.includes(run.event))
  || (typeof run?.head_repository?.full_name === 'string' && run.head_repository.full_name !== repo);
/** The environment desktop-sign.yml's publish job enters. A required reviewer on it holds a release back. */
export const PUBLISH_ENVIRONMENT = 'desktop-publish';
export const linuxAssets = (version) => LINUX_SUFFIXES.map((suffix) => `dilla-${version}-${suffix}`);

const API_ORIGIN = 'https://api.github.com';
const RETRY_DELAYS = [1000, 3000];
const COMMIT = /^[a-f0-9]{40}$/;
const RUN_ID = /^[1-9]\d{0,19}$/;
const SHA256 = /^[a-f0-9]{64}$/;

/** A GitHub API GET returning JSON. A 5xx or network error is retried; a 4xx is not; redirects are refused. */
export function githubApi({ token, fetchImpl = fetch, sleep = (ms) => delay(ms), log = (line) => console.log(line) }) {
  return async (path) => {
    const attempts = RETRY_DELAYS.length + 1;
    for (let attempt = 1; ; attempt++) {
      const last = attempt >= attempts;
      let response;
      try {
        response = await fetchImpl(new URL(path, API_ORIGIN), {
          method: 'GET',
          headers: { Authorization: `Bearer ${token}`, Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28' },
          redirect: 'error',
          signal: AbortSignal.timeout(30000),
        });
      } catch (error) {
        if (last) throw error;
        log(`GitHub API GET ${path.split('?')[0]} network error (${error?.name ?? 'Error'}); retrying`);
        await sleep(RETRY_DELAYS[attempt - 1]);
        continue;
      }
      if (response.status >= 500 && !last) {
        await response.body?.cancel();
        log(`GitHub API GET ${path.split('?')[0]} failed (${response.status}); retrying`);
        await sleep(RETRY_DELAYS[attempt - 1]);
        continue;
      }
      if (!response.ok) throw new Error(`GitHub API GET ${path.split('?')[0]} failed (${response.status})`);
      return response.json();
    }
  };
}

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');

/** dilla-desktop's `[package]` version from its Cargo.toml text. */
export function cargoVersion(text) {
  const pkg = /^\[package\]\s*$([\s\S]*?)(?=^\[|(?![\s\S]))/m.exec(String(text));
  const version = pkg && /^version\s*=\s*"([^"\n]+)"\s*$/m.exec(pkg[1]);
  if (!version) throw new Error('dilla-desktop\'s Cargo.toml has no [package] version');
  return version[1];
}

/** SHA256SUMS text -> Map(name -> hex). Exactly `<64 hex>  <name>` lines, each name once. */
export function parseSums(text) {
  const sums = new Map();
  const lines = String(text).split('\n');
  if (lines.at(-1) === '') lines.pop();
  for (const line of lines) {
    const m = /^([a-f0-9]{64}) {2}([A-Za-z0-9._-]+)$/.exec(line);
    if (!m || sums.has(m[2])) throw new Error(`SHA256SUMS has a malformed or repeated line: ${JSON.stringify(line)}`);
    sums.set(m[2], m[1]);
  }
  return sums;
}

/**
 * The declared hold (backlog R4). The desktop notes of a release that ships with a server release hold a line
 * `Server: <version>` (scripts/check-release-notes.mjs demands it when the wire changes). Such a release must not go
 * public by itself: its publish job has to wait for a reviewer on PUBLISH_ENVIRONMENT. GitHub creates a missing
 * environment with no rules, and a job whose environment has no reviewer starts at once, so a forgotten switch would
 * publish silently. This refuses instead, before anything is built, unless the API shows a required-reviewers rule with
 * at least one reviewer (reviewedEnvironment). Whatever it cannot establish is a refusal.
 *
 * The same environment must let main deploy (fix round 2, C; requireMainMayDeploy): the documented steps set a custom
 * branch list, and with `main` missing from it the environment refuses the publish job, after the Mac build.
 *
 * The notes are read at the gated commit, as data. No notes file there (the dry-run tag, an old tag) declares nothing,
 * and notes without the line never reach the API. Returns whether a hold is declared; the gate hands that on as its
 * `hold` output.
 */
export async function requireDeclaredHold({ api, git, repo, sha, version }) {
  const path = `docs/releases/desktop/${version}.md`;
  const listed = git(['ls-tree', '--name-only', sha, '--', path]).trim();
  if (listed === '') return false;
  if (listed !== path) throw new Error(`cannot tell whether ${path} exists at ${sha}`);
  if (serverLines(git(['show', `${sha}:${path}`])).length === 0) return false;
  const refuse = (why, fix = 'switch the hold on') => new Error(`${path} names a server release (a "Server:" line), so this release must wait for the owner's go, but ${why}. Nothing was built and the draft is untouched: ${fix}, then dispatch desktop sign again (RELEASING.md, "Release the server and the desktop together")`);
  const environment = await reviewedEnvironment({ api, repo, refuse });
  await requireMainMayDeploy({ api, repo, environment, refuse: (why) => refuse(why, `let main deploy to ${PUBLISH_ENVIRONMENT} (RELEASING.md, "Once: create the environment")`) });
  return true;
}

/**
 * PUBLISH_ENVIRONMENT lets main deploy (fix round 2, C). A sign run is main's, so its publish job enters the
 * environment only when the environment admits the branch main. GitHub's answers:
 *   - `deployment_branch_policy: null`: no branch policy, every branch may deploy. Nothing more is read.
 *   - `{ protected_branches: false, custom_branch_policies: true }`: only the names in the environment's branch list.
 *     The list is read, and must hold the branch `main` by that name (a pattern that would match it is not looked
 *     at, and a tag pattern called main is not the branch). An empty list lets nothing deploy.
 *   - `{ protected_branches: true, custom_branch_policies: false }`: protected branches only. Whether main is
 *     protected is not in the answer, so this is a refusal: the environment is set up with a list (RELEASING.md).
 * Anything else, a missing key and a list that cannot be read among it, is a refusal.
 */
async function requireMainMayDeploy({ api, repo, environment, refuse }) {
  const policy = Object.hasOwn(environment, 'deployment_branch_policy') ? environment.deployment_branch_policy : undefined;
  if (policy === null) return;
  const [isProtected, custom] = [policy?.protected_branches, policy?.custom_branch_policies];
  if (policy === undefined || typeof policy !== 'object' || typeof isProtected !== 'boolean' || typeof custom !== 'boolean' || isProtected === custom) throw refuse(`the ${PUBLISH_ENVIRONMENT} environment's branch policy cannot be read`);
  if (isProtected) throw refuse(`the ${PUBLISH_ENVIRONMENT} environment admits protected branches only, and the gate cannot tell whether main is one`);
  let list;
  try { list = await api(`/repos/${repo}/environments/${PUBLISH_ENVIRONMENT}/deployment-branch-policies?per_page=100`); } catch (error) { throw refuse(`the ${PUBLISH_ENVIRONMENT} environment's branch list cannot be read (${error?.message ?? 'no answer'})`); }
  if (!Array.isArray(list?.branch_policies)) throw refuse(`the ${PUBLISH_ENVIRONMENT} environment's branch list cannot be read`);
  if (!list.branch_policies.some((entry) => entry?.name === 'main' && entry.type === 'branch')) throw refuse(`the ${PUBLISH_ENVIRONMENT} environment does not let main deploy (main is not in its branch list), so it would refuse publish after the builds`);
}

/**
 * PUBLISH_ENVIRONMENT as the API gives it, when it has a required-reviewers rule with at least one reviewer; else
 * `refuse(why)` is thrown. An environment that cannot be read, or an answer that is not that environment with its
 * rules, is a refusal too.
 */
async function reviewedEnvironment({ api, repo, refuse }) {
  let environment;
  try { environment = await api(`/repos/${repo}/environments/${PUBLISH_ENVIRONMENT}`); } catch (error) { throw refuse(`the ${PUBLISH_ENVIRONMENT} environment cannot be read (${error?.message ?? 'no answer'})`); }
  if (environment?.name !== PUBLISH_ENVIRONMENT || !Array.isArray(environment.protection_rules)) throw refuse(`the ${PUBLISH_ENVIRONMENT} environment's protection rules cannot be read`);
  // A reviewer is a user or a team with an id. Who it is stays out of the log.
  const reviewers = environment.protection_rules
    .filter((rule) => rule?.type === 'required_reviewers' && Array.isArray(rule.reviewers))
    .flatMap((rule) => rule.reviewers)
    .filter((entry) => ['User', 'Team'].includes(entry?.type) && Number.isSafeInteger(entry.reviewer?.id) && entry.reviewer.id > 0);
  if (reviewers.length === 0) throw refuse(`the ${PUBLISH_ENVIRONMENT} environment has no required reviewer, so publish would not wait`);
  return environment;
}

/**
 * The hold is still on (fix round 2, B): publish's own question, asked inside the publish job, after the wait. The
 * gate asked it before the builds, and a reviewer taken off since then (another release's checklist, a mistake) would
 * let a held release out: at once on the first attempt, or on a re-run days later, which passes no gate. The workflow
 * runs this unless the gate said `hold=false`. It reads the environment only: the notes were the gate's to read.
 *
 * A refusal leaves a complete, signed draft. Nothing has to be built again: the hold is switched on and the failed
 * jobs are re-run, and the run then waits for its approval.
 */
export async function requireHoldIsOn({ api, repo }) {
  const refuse = (why) => new Error(`this release is published only on the owner's go (its notes name a server release, or the gate's answer was lost), but ${why}. Nothing was published and the draft is complete: switch the hold on and read it back, then re-run the failed jobs and approve (RELEASING.md, "Re-run the jobs after attach")`);
  await reviewedEnvironment({ api, repo, refuse });
}

/**
 * Every release of the repository, page by page. Only an empty page ends the list: a page with fewer entries than asked
 * for may be cut short, and the release that matters may be on the next one. Drafts are in the list only for a token
 * that can write.
 */
export async function listReleases(api, repo) {
  const releases = [];
  for (let page = 1; ; page++) {
    const list = await api(`/repos/${repo}/releases?per_page=100&page=${page}`);
    if (!Array.isArray(list)) throw new Error('malformed release list');
    if (list.length === 0) break;
    releases.push(...list);
    if (page >= 50) throw new Error('too many releases to list');
  }
  return releases;
}

/**
 * An older desktop release is never published after a newer one (fix round 2, A). Refuses when any release that is
 * not a draft carries a desktop release tag (parseTag, either format) with a higher version than `tag`'s. Versions are
 * compared as versions (compareVersions: alpha.10 is above alpha.9, 0.3.0-alpha.1 is above 0.2.0-alpha.50), never by
 * publication time: a release published late is exactly the case to refuse. A newer draft does not count, and neither
 * does this release itself.
 *
 * The gate runs it (step 6) and so does publish, which a re-run reaches without passing the gate. The dry-run tag is
 * never published and is below every release, so it is not asked and nothing is read. `releases` is the list when the
 * caller has read it already; otherwise it is read here. Whatever cannot be established is a refusal.
 *
 * A list read here must hold `tag`'s own release: publish has just read it by its id, as a draft, so a list without it
 * (an empty one, or one read with a token that sees no drafts) is not the whole list, and says nothing about a newer
 * release. The gate demands exactly one release of the tag itself, right after this check.
 */
export async function requireNotOvertaken({ api, repo, tag, releases }) {
  const own = parseTag(tag);
  if (!own) throw new Error(`${JSON.stringify(tag ?? null)} is not a desktop release tag`);
  if (own.version === DRY_RUN_VERSION) return;
  let newest = null;
  const list = releases ?? await listReleases(api, repo);
  for (const entry of list) {
    if (entry === null || typeof entry !== 'object' || typeof entry.tag_name !== 'string') throw new Error('malformed release list');
    const other = parseTag(entry.tag_name);
    if (!other) continue;
    if (typeof entry.draft !== 'boolean') throw new Error(`cannot tell whether ${other.tag} is public`);
    if (entry.draft || compareVersions(other.version, own.version) <= 0) continue;
    if (!newest || compareVersions(other.version, newest.version) > 0) newest = other;
  }
  if (newest) throw new Error(`${newest.tag} is already public and is newer than ${own.tag}: an older desktop release is never published after a newer one (no feed could name it, and the releases feed would list it as the newest). Delete this release's draft and leave its tag (RELEASING.md, "When a desktop run fails")`);
  if (releases === undefined && !list.some((entry) => entry.tag_name === own.tag)) throw new Error(`the release list GitHub answered does not hold ${own.tag} itself, so it cannot show whether a newer desktop release is public. Nothing was published and the draft is as it was: re-run the failed jobs (RELEASING.md, "Re-run the jobs after attach")`);
}

/** The subjects of one verified attestation as "name sha256" lines, sorted. */
const subjectSet = (result) => (result?.verificationResult?.statement?.subject ?? [])
  .map((s) => `${s?.name} ${s?.digest?.sha256}`).sort().join('\n');

/**
 * The gate. `api(path)` reads the GitHub API, `git(args)` runs git in the main checkout (throws on a non-zero exit),
 * `gh(args)` runs the GitHub CLI and returns its stdout. Returns the outputs after writing them to GITHUB_OUTPUT.
 */
export async function runGate({ env, api, git, gh, downloadDir, greenRun = greenRunGate, greenRunOptions = {}, log = (line) => console.log(line) }) {
  // 1. main's workflow_run (or the dispatch that replaces a starved one), first attempt, alone.
  const repo = env.GITHUB_REPOSITORY ?? '';
  if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) throw new Error('GITHUB_REPOSITORY must be owner/name');
  if (!['workflow_run', 'workflow_dispatch'].includes(env.GITHUB_EVENT_NAME) || env.GITHUB_REF !== 'refs/heads/main' || env.GITHUB_WORKFLOW_REF !== `${repo}/${SIGN_WORKFLOW}@refs/heads/main`) {
    throw new Error(`the gate runs only as main's workflow_run or workflow_dispatch of ${SIGN_WORKFLOW}`);
  }
  if (env.GITHUB_RUN_ATTEMPT !== '1') throw new Error(`the gate refuses a re-run (attempt ${JSON.stringify(env.GITHUB_RUN_ATTEMPT ?? null)}): a keyed run runs once; see RELEASING.md for recovery`);
  if (!RUN_ID.test(env.GITHUB_RUN_ID ?? '')) throw new Error('invalid GITHUB_RUN_ID');
  if (!env.GITHUB_OUTPUT) throw new Error('GITHUB_OUTPUT is not set');
  if (!env.GH_TOKEN) throw new Error('GH_TOKEN is required');
  // Asked by event, so that no number of pull request runs pushes one of ours off a page (isForeignRun).
  const others = async (query) => {
    const found = [];
    for (const event of SIGN_EVENTS) {
      const result = await api(`/repos/${repo}/actions/workflows/${SIGN_WORKFLOW.split('/').pop()}/runs?${query}event=${event}&per_page=100`);
      if (!Array.isArray(result?.workflow_runs)) throw new Error('malformed workflow run list');
      found.push(...result.workflow_runs.filter((r) => String(r?.id) !== env.GITHUB_RUN_ID && !isForeignRun(r, repo)));
    }
    return found;
  };
  for (const status of ACTIVE_STATUSES) {
    if ((await others(`status=${status}&`)).length > 0) throw new Error(`another desktop-sign run is ${status}; one release at a time`);
  }
  // A held release waits in publish, and no other release may pass it. That a run waiting for a reviewer lists under
  // `waiting` is not confirmed by a real run, so the guard does not rest on the status names alone: among the newest
  // runs, read with no status filter, any other run that has not completed blocks too.
  const unfinished = (await others('')).find((r) => r?.status !== 'completed');
  if (unfinished !== undefined) throw new Error(`another desktop-sign run is ${typeof unfinished?.status === 'string' && /^[a-z_]+$/.test(unfinished.status) ? unfinished.status : 'not completed'}; one release at a time`);

  // 2. The tag hint is a name to look up; its commit comes from the API.
  const hint = parseTag(env.HINT_TAG ?? '');
  if (!hint) throw new Error(`the triggering run is not for a desktop release tag (desktop-v or desktop-gpui-v<X.Y.Z>-alpha.<N>, 0.2.0 or later): ${JSON.stringify(env.HINT_TAG ?? null)}`);
  if (!RUN_ID.test(env.HINT_RUN ?? '')) throw new Error('invalid triggering run id');
  const { tag, version } = hint;
  const commit = await api(`/repos/${repo}/commits/refs/tags/${tag}`);
  const sha = commit?.sha;
  if (typeof sha !== 'string' || !COMMIT.test(sha)) throw new Error(`cannot resolve ${tag} to a commit`);

  // 3. The triggering run.
  const trigger = await api(`/repos/${repo}/actions/runs/${env.HINT_RUN}`);
  if (!trigger || String(trigger.id) !== env.HINT_RUN || trigger.name !== RELEASE_WORKFLOW_NAME || trigger.path !== RELEASE_WORKFLOW
    || !['push', 'workflow_dispatch'].includes(trigger.event) || trigger.head_branch !== tag || trigger.head_sha !== sha
    || trigger.status !== 'completed' || trigger.conclusion !== 'success'
    || trigger.repository?.full_name !== repo || trigger.head_repository?.full_name !== repo) {
    throw new Error(`the triggering run is not a green ${RELEASE_WORKFLOW} run of ${tag} at ${sha} in ${repo}`);
  }

  // 4. On main, and the version is the tagged Cargo version (read as data, never run).
  try { git(['merge-base', '--is-ancestor', sha, 'origin/main']); } catch { throw new Error(`${tag} points at ${sha}, which is not on main`); }
  const cargo = cargoVersion(git(['show', `${sha}:clients/desktop/dilla-desktop/Cargo.toml`]));
  if (cargo !== version) throw new Error(`dilla-desktop is ${cargo} at ${sha}, the tag says ${version}`);

  // 4b. A release whose notes name a server release waits for the owner's go: a reviewer must hold its publish job.
  const hold = await requireDeclaredHold({ api, git, repo, sha, version });
  if (hold) log(`${tag} names a server release: ${PUBLISH_ENVIRONMENT} has a required reviewer and lets main deploy, so publish will wait for the go`);

  // 5. A green nightly or release desktop-gpui run on this commit's tree, and no open ci-nightly issue.
  await greenRun({ GH_TOKEN: env.GH_TOKEN, GITHUB_REPOSITORY: repo }, sha, { workflow: 'desktop-gpui', log, ...greenRunOptions });

  // 6. No newer desktop release is public, and the draft release. One read of the list serves both.
  const listed = await listReleases(api, repo);
  await requireNotOvertaken({ api, repo, tag, releases: listed });
  const releases = listed.filter((r) => r.tag_name === tag);
  if (releases.length !== 1) throw new Error(`expected exactly one release of ${tag}, found ${releases.length}`);
  const [release] = releases;
  if (release.draft !== true || release.prerelease !== true) throw new Error(`the release of ${tag} must be a draft prerelease (draft=${release.draft}, prerelease=${release.prerelease}); a published release is immutable`);
  if (release.author?.login !== BOT || release.author?.type !== 'Bot') throw new Error(`the draft of ${tag} was made by ${JSON.stringify(release.author?.login ?? null)}, not ${BOT}`);
  if (!Number.isSafeInteger(release.id) || release.id < 1) throw new Error('invalid release id');
  const linux = linuxAssets(version);
  const expected = [...linux, 'SHA256SUMS'].sort();
  const assets = Array.isArray(release.assets) ? release.assets : [];
  const names = assets.map((a) => a?.name).sort();
  if (JSON.stringify(names) !== JSON.stringify(expected)) throw new Error(`the draft must hold exactly ${expected.join(', ')}; it holds ${names.join(', ') || 'nothing'}`);
  const apiDigest = new Map();
  for (const asset of assets) {
    if (asset.state !== 'uploaded' || asset.uploader?.login !== BOT) throw new Error(`draft asset ${asset.name} was not uploaded by ${BOT}`);
    const digest = /^sha256:([a-f0-9]{64})$/.exec(asset.digest ?? '')?.[1];
    if (!digest) throw new Error(`draft asset ${asset.name} has no SHA-256 digest`);
    apiDigest.set(asset.name, { digest, size: asset.size });
  }

  // 7. The files: digests, SHA256SUMS, attestations.
  mkdirSync(downloadDir, { recursive: true });
  if (readdirSync(downloadDir).length) throw new Error(`${downloadDir} is not empty`);
  gh(['release', 'download', tag, '--repo', repo, '--dir', downloadDir]);
  const files = readdirSync(downloadDir).sort();
  if (JSON.stringify(files) !== JSON.stringify(expected)) throw new Error(`downloaded ${files.join(', ')}, expected ${expected.join(', ')}`);
  const local = new Map();
  for (const name of files) {
    const path = join(downloadDir, name);
    if (!lstatSync(path).isFile()) throw new Error(`${name} is not a regular file`);
    const bytes = readFileSync(path);
    const want = apiDigest.get(name);
    local.set(name, sha256(bytes));
    if (local.get(name) !== want.digest || bytes.length !== want.size) throw new Error(`${name} differs from the draft's recorded digest or size`);
  }
  const sums = parseSums(readFileSync(join(downloadDir, 'SHA256SUMS'), 'utf8'));
  if (JSON.stringify([...sums.keys()].sort()) !== JSON.stringify([...linux].sort())) throw new Error('SHA256SUMS must list exactly the five Linux assets');
  for (const name of linux) if (sums.get(name) !== local.get(name)) throw new Error(`${name} does not match SHA256SUMS`);
  const subjects = linux.map((name) => `${name} ${local.get(name)}`).sort().join('\n');
  const runPrefix = `https://github.com/${repo}/actions/runs/${env.HINT_RUN}/`;
  for (const name of linux) {
    const out = gh(['attestation', 'verify', join(downloadDir, name), '--repo', repo, '--signer-workflow', `${repo}/${RELEASE_WORKFLOW}`,
      '--source-ref', `refs/tags/${tag}`, '--source-digest', sha, '--deny-self-hosted-runners', '--format', 'json']);
    let results;
    try { results = JSON.parse(out); } catch { throw new Error(`gh attestation verify printed no JSON for ${name}`); }
    const match = Array.isArray(results) && results.some((r) => subjectSet(r) === subjects
      && String(r?.verificationResult?.signature?.certificate?.runInvocationURI ?? '').startsWith(runPrefix));
    if (!match) throw new Error(`${name}: no attestation from the triggering run whose subjects are exactly the five Linux assets of the draft`);
  }

  const outputs = { tag, version, sha, release_run: env.HINT_RUN, release_id: String(release.id), sums_sha256: local.get('SHA256SUMS'), dry_run: String(version === DRY_RUN_VERSION), hold: String(hold === true) };
  for (const [key, value] of Object.entries(outputs)) {
    if (/[\r\n]/.test(value)) throw new Error(`output ${key} has a line break`);
  }
  appendFileSync(env.GITHUB_OUTPUT, Object.entries(outputs).map(([k, v]) => `${k}=${v}\n`).join(''));
  log(`gate passed: ${tag} at ${sha}, release run ${env.HINT_RUN}, draft ${release.id}${outputs.dry_run === 'true' ? ' (dry run: no publish, no feed)' : ''}`);
  return outputs;
}

/**
 * The signed feed verifies, names `version`, and lists exactly the release's files in `dir` by size and sha512. With
 * `tag` it must be the format-2 feed and name that tag; without, the format-1 feed.
 */
export function checkFeed(json, sig, version, dir, trust, { now, tag } = {}) {
  const doc = verifyFeed(json, sig, trust, { ...(now ? { now } : {}), format: tag === undefined ? 1 : 2 });
  if (doc.version !== version) throw new Error(`the feed is for ${doc.version}, the release is ${version}`);
  if (tag !== undefined && doc.tag !== tag) throw new Error('the feed names another tag than the release\'s');
  const names = assetNames(version);
  for (const [i, asset] of doc.assets.entries()) {
    if (asset.name !== names[i]) throw new Error(`feed asset ${i} is ${asset.name}, expected ${names[i]}`);
    const bytes = readFileSync(join(dir, asset.name));
    if (bytes.length !== asset.size || createHash('sha512').update(bytes).digest('base64') !== asset.sha512) throw new Error(`${asset.name} differs from the signed feed`);
  }
  return doc;
}

// Run directly, on every OS: a Windows path (D:\a\...) or one with a space never equals `file://` + argv[1]. The
// path is compared as given and with its links resolved: node loads the main script by its real path, so a path with a
// link in it never equals import.meta.url as text, and a script that then did nothing would exit 0. For a check that
// publish relies on (`not-overtaken`), doing nothing is a pass.
const startedAs = process.argv[1] ? [resolve(process.argv[1]), realpathSync(process.argv[1])] : [];
if (startedAs.some((path) => pathToFileURL(path).href === import.meta.url)) {
  const [command, ...args] = process.argv.slice(2);
  /** The API for a command that asks GitHub: the repository and the token from the environment, or a refusal. */
  const fromEnv = () => {
    const repo = process.env.GITHUB_REPOSITORY ?? '';
    if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) throw new Error('GITHUB_REPOSITORY must be owner/name');
    if (!process.env.GH_TOKEN) throw new Error('GH_TOKEN is required');
    return { repo, api: githubApi({ token: process.env.GH_TOKEN }) };
  };
  try {
    if (command === 'gate' && args.length === 1) {
      const root = resolve(new URL('..', import.meta.url).pathname);
      const run = (bin) => (argv) => execFileSync(bin, argv, { cwd: root, encoding: 'utf8', maxBuffer: 64 << 20, stdio: ['ignore', 'pipe', 'inherit'] });
      await runGate({ env: process.env, api: githubApi({ token: process.env.GH_TOKEN }), git: run('git'), gh: run('gh'), downloadDir: resolve(args[0]) });
    } else if (command === 'check-feed' && (args.length === 4 || (args.length === 6 && args[4] === '--tag'))) {
      const doc = checkFeed(readFileSync(args[0]), readFileSync(args[1]), args[2], args[3], await loadTrust(), args.length === 6 ? { tag: args[5] } : {});
      console.log(`the ${doc.channel} feed for ${doc.version} verifies and matches the ${doc.assets.length} files in ${args[3]}`);
    } else if (command === 'not-overtaken' && args.length === 1) {
      await requireNotOvertaken({ ...fromEnv(), tag: args[0] });
      console.log(parseTag(args[0]).version === DRY_RUN_VERSION ? 'the dry-run tag is never published: not asked' : `no newer desktop release than ${args[0]} is public`);
    } else if (command === 'hold-is-on' && args.length === 0) {
      await requireHoldIsOn(fromEnv());
      console.log(`${PUBLISH_ENVIRONMENT} still has a required reviewer: the hold is on`);
    } else {
      console.error('usage: desktop-gpui-gate.mjs gate DOWNLOAD_DIR | check-feed FEED_JSON FEED_SIG VERSION ASSETS_DIR [--tag TAG] | not-overtaken TAG | hold-is-on');
      process.exit(2);
    }
  } catch (error) {
    console.error(`desktop-gpui-gate: ${error.message}`);
    process.exit(1);
  }
}
