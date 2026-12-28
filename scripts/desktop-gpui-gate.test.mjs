import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash, generateKeyPairSync } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ACTIVE_STATUSES, cargoVersion, checkFeed, linuxAssets, listReleases, parseSums, parseTag, PUBLISH_ENVIRONMENT, RELEASE_WORKFLOW, RELEASE_WORKFLOW_NAME, requireHoldIsOn, requireNotOvertaken, runGate, SIGN_WORKFLOW, TAG as TAG_PATTERN } from './desktop-gpui-gate.mjs';
import { assetNames, build } from './desktop-gpui-feed.mjs';

const REPO = 'o/r';
const SHA = 'a'.repeat(40);
const TAG = 'desktop-gpui-v0.2.0-alpha.3';
const VERSION = '0.2.0-alpha.3';
const RUN = '4242';
const hex = (bytes) => createHash('sha256').update(bytes).digest('hex');
const ENVIRONMENT = `/repos/${REPO}/environments/desktop-publish`;
/** The environment's branch list, as the gate asks for it. */
const BRANCHES = `${ENVIRONMENT}/deployment-branch-policies?per_page=100`;
/** A branch list with these entries: `name`, or `[name, type]`. */
const branchList = (...entries) => ({ total_count: entries.length, branch_policies: entries.map((entry, i) => ({ id: 60 + i, node_id: 'n', name: [entry].flat()[0], type: [entry].flat()[1] ?? 'branch' })) });
/** The script itself, for the tests that run it as a command. */
const SCRIPT = fileURLToPath(new URL('./desktop-gpui-gate.mjs', import.meta.url));

const SIGN_RUNS = `/repos/${REPO}/actions/workflows/desktop-sign.yml/runs`;
/** A consistent world: the draft's files, the API's view of them, git, gh and the attestations. */
function world(over = {}) {
  const version = over.version ?? VERSION;
  const tag = over.tag ?? `desktop-gpui-v${version}`;
  const files = Object.fromEntries(linuxAssets(version).map((name) => [name, Buffer.from(`bytes of ${name}`)]));
  files.SHA256SUMS = Buffer.from(linuxAssets(version).map((name) => `${hex(files[name])}  ${name}\n`).join(''));
  over.files?.(files);
  const assets = Object.entries(files).map(([name, bytes], i) => ({ id: i + 1, name, size: bytes.length, state: 'uploaded', digest: `sha256:${hex(bytes)}`, uploader: { login: 'github-actions[bot]' } }));
  over.assets?.(assets);
  const release = { id: 99, tag_name: tag, draft: true, prerelease: true, author: { login: 'github-actions[bot]', type: 'Bot' }, assets };
  over.release?.(release);
  const trigger = { id: Number(RUN), name: 'desktop release', path: '.github/workflows/desktop-release.yml', event: 'push', head_branch: tag, head_sha: SHA, status: 'completed', conclusion: 'success', repository: { full_name: REPO }, head_repository: { full_name: REPO } };
  over.trigger?.(trigger);
  const signRuns = { queued: [], in_progress: [{ id: 7 }] };
  over.signRuns?.(signRuns);
  const table = {
    [`/repos/${REPO}/commits/refs/tags/${tag}`]: { sha: over.tagSha ?? SHA },
    [`/repos/${REPO}/actions/runs/${RUN}`]: trigger,
    // The repository's releases: an old server release, whatever desktop releases `over.published` adds, and the draft.
    [`/repos/${REPO}/releases?per_page=100&page=1`]: over.releases ?? [{ id: 1, tag_name: 'v1.0.0', draft: false }, ...(over.published ?? []), release],
    [`/repos/${REPO}/releases?per_page=100&page=2`]: [],
  };
  // The gate asks by event; both answers are the whole list, so the gate's own look at each run is what tells.
  for (const event of ['workflow_run', 'workflow_dispatch']) {
    for (const status of ['queued', 'in_progress', 'waiting', 'requested', 'pending']) table[`${SIGN_RUNS}?status=${status}&event=${event}&per_page=100`] = { workflow_runs: signRuns[status] ?? [] };
    // The newest runs with no status filter (the run itself, unless `over` says otherwise).
    table[`${SIGN_RUNS}?event=${event}&per_page=100`] = { workflow_runs: over.recentRuns === undefined ? [{ id: 7, status: 'in_progress' }] : over.recentRuns };
  }
  // And once with no filter at all.
  table[`${SIGN_RUNS}?per_page=100`] = { workflow_runs: over.unfilteredRuns ?? over.recentRuns ?? [{ id: 7, status: 'in_progress' }] };
  // The release hold: the desktop-publish environment as the API gives it (none unless `over` has one: a 404), and
  // its branch list (main alone, as RELEASING.md's "Once" block leaves it, unless `over.branches` says otherwise;
  // null is a list that cannot be read).
  if (over.environment !== undefined) table[ENVIRONMENT] = over.environment;
  if (over.environment !== undefined && over.branches !== null) table[BRANCHES] = over.branches ?? branchList('main');
  const seen = [];
  const api = async (path) => {
    seen.push(path);
    if (!Object.hasOwn(table, path)) throw new Error(`GitHub API GET ${path} failed (404)`);
    return structuredClone(table[path]);
  };
  const cargo = `[package]\nname = "dilla-desktop"\nversion = "${over.cargoVersion ?? version}"\n\n[dependencies]\nversion = "nope"\n`;
  // The desktop notes at the gated commit (over.notes), or no notes file there (the default).
  const notesPath = `docs/releases/desktop/${version}.md`;
  const gitCalls = [];
  const git = (args) => {
    gitCalls.push(args.join(' '));
    if (args[0] === 'merge-base') { if (over.offMain) throw new Error('exit 1'); return ''; }
    if (args[0] === 'show' && args[1] === `${SHA}:clients/desktop/dilla-desktop/Cargo.toml`) return cargo;
    if (args.join(' ') === `ls-tree --name-only ${SHA} -- ${notesPath}`) return over.lsTree ?? (over.notes === undefined ? '' : `${notesPath}\n`);
    if (args[0] === 'show' && args[1] === `${SHA}:${notesPath}` && over.notes !== undefined) return over.notes;
    throw new Error(`unexpected git ${args.join(' ')}`);
  };
  const downloaded = over.downloaded ?? files;
  const subjects = linuxAssets(version).map((name) => ({ name, digest: { sha256: hex(files[name]) } }));
  over.subjects?.(subjects);
  const attestation = [{ verificationResult: { statement: { subject: subjects }, signature: { certificate: { runInvocationURI: `https://github.com/${REPO}/actions/runs/${over.attestRun ?? RUN}/attempts/1` } } } }];
  const ghCalls = [];
  const gh = (args) => {
    ghCalls.push(args);
    if (args[0] === 'release' && args[1] === 'download') {
      const dir = args[args.indexOf('--dir') + 1];
      for (const [name, bytes] of Object.entries(downloaded)) writeFileSync(join(dir, name), bytes);
      return '';
    }
    if (args[0] === 'attestation' && args[1] === 'verify') return JSON.stringify(attestation);
    throw new Error(`unexpected gh ${args.join(' ')}`);
  };
  const dir = mkdtempSync(join(tmpdir(), 'dilla-gpui-gate-'));
  const env = {
    GITHUB_REPOSITORY: REPO, GITHUB_EVENT_NAME: 'workflow_run', GITHUB_REF: 'refs/heads/main', GITHUB_WORKFLOW_REF: `${REPO}/.github/workflows/desktop-sign.yml@refs/heads/main`,
    GITHUB_RUN_ATTEMPT: '1', GITHUB_RUN_ID: '7', GITHUB_OUTPUT: join(dir, 'output'), GH_TOKEN: 't', HINT_TAG: tag, HINT_RUN: RUN, ...over.env,
  };
  const greenCalls = [];
  const greenRun = async (genv, sha, opts) => { greenCalls.push({ genv, sha, workflow: opts.workflow }); if (over.notGreen) throw new Error('There is no green desktop-gpui push run on main'); return {}; };
  const gate = () => runGate({ env, api, git, gh, greenRun, downloadDir: join(dir, 'draft'), log: () => {} });
  return { gate, env, dir, seen, ghCalls, greenCalls, gitCalls, notesPath, files };
}

async function refuses(over, pattern) {
  const w = world(over);
  try { await assert.rejects(w.gate(), pattern); } finally { rmSync(w.dir, { recursive: true, force: true }); }
}

test('the gate passes a consistent draft and writes its outputs', async () => {
  const w = world();
  const out = await w.gate();
  assert.deepEqual(out, { tag: TAG, version: VERSION, sha: SHA, release_run: RUN, release_id: '99', sums_sha256: hex(w.files.SHA256SUMS), dry_run: 'false', hold: 'false' });
  assert.equal(readFileSync(w.env.GITHUB_OUTPUT, 'utf8'), Object.entries(out).map(([k, v]) => `${k}=${v}\n`).join(''));
  assert.deepEqual(w.greenCalls, [{ genv: { GH_TOKEN: 't', GITHUB_REPOSITORY: REPO }, sha: SHA, workflow: 'desktop-gpui' }]);
  // One attestation check per Linux asset, pinned to the release workflow, the tag, the commit and hosted runners.
  const verifies = w.ghCalls.filter((a) => a[1] === 'verify');
  assert.equal(verifies.length, 5);
  for (const args of verifies) {
    for (const [flag, value] of [['--repo', REPO], ['--signer-workflow', `${REPO}/.github/workflows/desktop-release.yml`], ['--source-ref', `refs/tags/${TAG}`], ['--source-digest', SHA], ['--format', 'json']]) {
      assert.equal(args[args.indexOf(flag) + 1], value, flag);
    }
    assert.ok(args.includes('--deny-self-hosted-runners'));
  }
  rmSync(w.dir, { recursive: true, force: true });
});

test('the dry-run tag (D9) passes with dry_run=true', async () => {
  const w = world({ version: '0.0.0-alpha.0' });
  assert.equal((await w.gate()).dry_run, 'true');
  rmSync(w.dir, { recursive: true, force: true });
});

test('the gate runs only as main\'s first workflow_run attempt, alone', async () => {
  await refuses({ env: { GITHUB_RUN_ATTEMPT: '2' } }, /refuses a re-run/);
  for (const event of ['push', 'pull_request', 'pull_request_target', 'schedule', 'repository_dispatch', '']) {
    await refuses({ env: { GITHUB_EVENT_NAME: event } }, /only as main's workflow_run or workflow_dispatch/, event);
  }
  await refuses({ env: { GITHUB_REF: 'refs/tags/desktop-gpui-v0.2.0-alpha.3' } }, /only as main's workflow_run or workflow_dispatch/);
  await refuses({ env: { GITHUB_WORKFLOW_REF: `${REPO}/.github/workflows/other.yml@refs/heads/main` } }, /only as main's workflow_run or workflow_dispatch/);
  await refuses({ signRuns: (r) => { r.queued = [{ id: 8 }]; } }, /another desktop-sign run is queued(?![^]*\b8\b)/);
  await refuses({ signRuns: (r) => { r.queued = [{ id: 8, event: 'workflow_run' }]; } }, /another desktop-sign run is queued(?![^]*\b8\b)/);
});

// A starved sign run is dispatched afresh (alpha.33 Task 2): the dispatch passes the same gate, the tag and the release
// run id still untrusted hints, on main and on its first attempt only.
const dispatched = (env = {}) => ({ env: { GITHUB_EVENT_NAME: 'workflow_dispatch', ...env } });

test('a_dispatched_sign_run_on_main_passes_the_gate', async () => {
  const w = world(dispatched());
  const out = await w.gate();
  assert.deepEqual(out, { tag: TAG, version: VERSION, sha: SHA, release_run: RUN, release_id: '99', sums_sha256: hex(w.files.SHA256SUMS), dry_run: 'false', hold: 'false' });
  assert.ok(w.seen.includes(`/repos/${REPO}/actions/runs/${RUN}`), 'the release run is re-read from the API');
  rmSync(w.dir, { recursive: true, force: true });
});

test('a_dispatched_sign_run_from_a_branch_is_refused', async () => {
  await refuses(dispatched({ GITHUB_REF: 'refs/heads/x' }), /only as main's workflow_run or workflow_dispatch/);
  await refuses(dispatched({ GITHUB_REF: 'refs/heads/x', GITHUB_WORKFLOW_REF: `${REPO}/.github/workflows/desktop-sign.yml@refs/heads/x` }), /only as main's workflow_run or workflow_dispatch/);
});

test('a_dispatched_sign_run_refuses_attempt_2', async () => {
  await refuses(dispatched({ GITHUB_RUN_ATTEMPT: '2' }), /refuses a re-run/);
});

test('a dispatched sign run still re-derives the tag and the release run', async () => {
  await refuses(dispatched({ HINT_TAG: 'v1.2.3' }), /not for a desktop release tag/);
  await refuses(dispatched({ HINT_RUN: '12; rm' }), /invalid triggering run id/);
  await refuses({ ...dispatched(), trigger: (t) => { t.conclusion = 'failure'; } }, /is not a green/);
  await refuses({ ...dispatched(), assets: (a) => { a.push({ ...a[0], id: 51, name: `dilla-${VERSION}-mac-arm64.dmg` }); } }, /must hold exactly/);
  await refuses({ ...dispatched(), signRuns: (r) => { r.queued = [{ id: 8 }]; } }, /another desktop-sign run is queued/);
});

// The release split moved the releases-only re-sign out of desktop-sign.yml, so any other active run of it blocks, a
// dispatch on main included (alpha.33 Task 2's fresh dispatch of a starved run among them).
test('every other active desktop-sign run blocks a desktop release', async () => {
  await refuses({ signRuns: (r) => { r.queued = [{ id: 9, event: 'workflow_dispatch', head_branch: 'main' }]; } }, /another desktop-sign run is queued(?![^]*\b9\b)/);
  await refuses({ signRuns: (r) => { r.in_progress.push({ id: 10, event: 'workflow_dispatch', head_branch: 'main' }); } }, /another desktop-sign run is in_progress(?![^]*\b10\b)/);
  await refuses({ signRuns: (r) => { r.queued = [{ id: 11, event: 'workflow_dispatch', head_branch: 'feature' }]; } }, /another desktop-sign run is queued(?![^]*\b11\b)/);
});

// The release hold (backlog R4; docs/superpowers/specs/2026-12-24-release-hold-design.md). A release whose desktop
// notes name a server release (`Server: <version>`) must wait for the owner's go: desktop-sign.yml's publish job enters
// the environment desktop-publish, and waits only while that environment has a required reviewer. GitHub creates a
// missing environment with no rules, so the gate checks, before anything is built, and refuses what it cannot establish.
const NOTES = '# dilla desktop\n\nA new wire.\n\nWire: 11\n';
const HELD_NOTES = '# dilla desktop\n\nA new wire.\n\nServer: 0.6.0\nWire: 11\n';
const reviewer = (type = 'User', id = 583231) => ({ type, reviewer: { login: 'the-owner', id } });
const heldBy = (...reviewers) => ({ id: 1, name: 'desktop-publish', protection_rules: [{ id: 2, type: 'branch_policy' }, { id: 3, type: 'required_reviewers', prevent_self_review: false, reviewers }], deployment_branch_policy: { protected_branches: false, custom_branch_policies: true } });
const NO_RULES = { id: 1, name: 'desktop-publish', protection_rules: [{ id: 2, type: 'branch_policy' }], deployment_branch_policy: { protected_branches: false, custom_branch_policies: true } };
/** Environments that hold a release: a required reviewer who is a person or a team. */
const HELD = [heldBy(reviewer()), heldBy(reviewer('Team', 9)), heldBy(reviewer(), reviewer('User', 2))];
/** Environments that do not: no rule, a rule without reviewers, or only a wait timer. The release would go public by itself. */
const UNHELD = [
  NO_RULES,
  { ...NO_RULES, protection_rules: [] },
  heldBy(),
  { ...NO_RULES, protection_rules: [{ id: 4, type: 'wait_timer', wait_timer: 30 }] },
  { ...NO_RULES, protection_rules: [{ id: 3, type: 'required_reviewers', reviewers: null }] },
  { ...NO_RULES, protection_rules: [{ id: 3, type: 'required_reviewers' }] },
  // Reviewers the gate cannot recognise count as none.
  heldBy({}), heldBy(null), heldBy({ type: 'User' }), heldBy({ type: 'User', reviewer: {} }), heldBy({ type: 'App', reviewer: { id: 5 } }), heldBy({ type: 'User', reviewer: { id: '5' } }),
  // Reviewers on a rule of another type are not a required-reviewers rule.
  { ...NO_RULES, protection_rules: [{ id: 3, type: 'branch_policy', reviewers: [reviewer()] }] },
];
/** Answers that are not the desktop-publish environment with its rules. */
const NOT_AN_ENVIRONMENT = [{}, null, [], 'desktop-publish', { name: 'desktop-publish' }, { name: 'desktop-publish', protection_rules: {} }, { ...heldBy(reviewer()), name: 'desktop-release' }];

test('a_release_that_names_a_server_release_needs_a_reviewer_on_desktop_publish', async () => {
  assert.equal(PUBLISH_ENVIRONMENT, 'desktop-publish');
  // The environment the gate reads is the one the workflow's publish job enters, and no other job does.
  const workflow = readFileSync(new URL('../.github/workflows/desktop-sign.yml', import.meta.url), 'utf8');
  assert.deepEqual(workflow.match(/^ {4}environment: desktop-publish$/gm), ['    environment: desktop-publish']);
  assert.match(workflow, /\n {2}publish:\n {4}needs: \[gate, attach\]\n {4}runs-on: ubuntu-24\.04\n {4}timeout-minutes: 15\n {4}environment: desktop-publish\n/);
  // With the line and a reviewer (a person or a team), the gate passes, reads the environment once and says so (hold).
  for (const environment of HELD) {
    const w = world({ notes: HELD_NOTES, environment });
    const out = await w.gate();
    assert.deepEqual(Object.keys(out), ['tag', 'version', 'sha', 'release_run', 'release_id', 'sums_sha256', 'dry_run', 'hold']);
    assert.equal(out.hold, 'true');
    assert.equal(w.seen.filter((path) => path === ENVIRONMENT).length, 1);
    assert.ok(w.gitCalls.includes(`show ${SHA}:${w.notesPath}`), 'the notes are read at the gated commit');
    rmSync(w.dir, { recursive: true, force: true });
  }
  const named = /docs\/releases\/desktop\/0\.2\.0-alpha\.3\.md names a server release \(a "Server:" line\), so this release must wait for the owner's go, but /;
  const how = /RELEASING\.md, "Release the server and the desktop together"/;
  for (const environment of UNHELD) {
    await refuses({ notes: HELD_NOTES, environment }, (error) => named.test(error.message) && /the desktop-publish environment has no required reviewer/.test(error.message) && how.test(error.message));
  }
  // The environment does not exist (GitHub would create it bare at the publish job), or its answer is not an environment.
  await refuses({ notes: HELD_NOTES }, (error) => named.test(error.message) && /the desktop-publish environment cannot be read \(GitHub API GET [^)]*failed \(404\)\)/.test(error.message) && how.test(error.message));
  for (const environment of NOT_AN_ENVIRONMENT) {
    await refuses({ notes: HELD_NOTES, environment }, (error) => named.test(error.message) && /the desktop-publish environment's protection rules cannot be read/.test(error.message) && how.test(error.message));
  }
  // Any line starting with Server: declares the hold, a malformed one too: the gate never guesses it away.
  for (const line of ['Server: 0.6.0', 'Server:0.6.0', 'Server: to be decided', 'Server:', 'Server: 0.6.0\r']) {
    await refuses({ notes: `# notes\n\n${line}\nWire: 11\n`, environment: NO_RULES }, named);
  }
  // It refuses before anything else is spent: no green-run wait, no download, and nothing was written.
  const w = world({ notes: HELD_NOTES, environment: NO_RULES });
  await assert.rejects(w.gate(), named);
  assert.deepEqual([w.greenCalls, w.ghCalls], [[], []]);
  assert.throws(() => readFileSync(w.env.GITHUB_OUTPUT), /ENOENT/);
  rmSync(w.dir, { recursive: true, force: true });
  // Who the reviewers are is nobody's business in a log: a refusal names no login and no id.
  await refuses({ notes: HELD_NOTES, environment: heldBy({ type: 'App', reviewer: { login: 'the-owner', id: 583231 } }) }, (error) => !/the-owner|583231/.test(error.message));
  // The dry-run tag and a dispatched run are held the same way.
  await refuses({ version: '0.0.0-alpha.0', notes: HELD_NOTES, environment: NO_RULES }, /docs\/releases\/desktop\/0\.0\.0-alpha\.0\.md names a server release/);
  await refuses({ ...dispatched(), notes: HELD_NOTES, environment: NO_RULES }, named);
});

test('a_release_without_a_server_line_never_reads_the_environment', async () => {
  // Notes without the line: the gate reads them at the gated commit and asks the API nothing new, whatever the
  // environment looks like (here it does not even exist).
  for (const notes of [NOTES, '', 'The Server: 0.6.0 release\n server: x\nserver: 0.6.0\n- Server: 0.6.0\nWire: 11\n']) {
    const w = world({ notes });
    const out = await w.gate();
    assert.equal(out.dry_run, 'false');
    assert.deepEqual(w.gitCalls.filter((call) => call.includes(w.notesPath)), [`ls-tree --name-only ${SHA} -- ${w.notesPath}`, `show ${SHA}:${w.notesPath}`]);
    assert.deepEqual(w.seen.filter((path) => path.includes('/environments')), []);
    rmSync(w.dir, { recursive: true, force: true });
  }
  // The default gate reads the four API paths it read before the hold existed, and no other.
  const w = world({ notes: NOTES });
  await w.gate();
  assert.deepEqual(w.seen.map((path) => path.replace(/\?.*$/, '')).filter((path, i, all) => all.indexOf(path) === i), [
    `/repos/${REPO}/actions/workflows/desktop-sign.yml/runs`, `/repos/${REPO}/commits/refs/tags/${TAG}`, `/repos/${REPO}/actions/runs/${RUN}`, `/repos/${REPO}/releases`,
  ]);
  rmSync(w.dir, { recursive: true, force: true });
});

test('a_tag_without_notes_is_not_held', async () => {
  // The dry-run tag needs no notes file, and old tags have theirs elsewhere: no file at the gated commit, no hold.
  for (const over of [{ version: '0.0.0-alpha.0' }, {}, { version: '0.2.0-alpha.29', tag: 'desktop-v0.2.0-alpha.29' }]) {
    const w = world(over);
    await w.gate();
    assert.deepEqual(w.gitCalls.filter((call) => call.includes(w.notesPath)), [`ls-tree --name-only ${SHA} -- ${w.notesPath}`], 'the gate asks whether the file exists, and reads nothing');
    assert.deepEqual(w.seen.filter((path) => path.includes('/environments')), []);
    rmSync(w.dir, { recursive: true, force: true });
  }
  // Only "no such file" means no hold. An answer the gate cannot read, or notes it cannot show, refuse.
  await refuses({ lsTree: 'docs/releases/desktop/other.md\n' }, /cannot tell whether docs\/releases\/desktop\/0\.2\.0-alpha\.3\.md exists/);
  await refuses({ lsTree: `docs/releases/desktop/${VERSION}.md\n` }, /unexpected git show/);
});

// Fix round 2 (C). A reviewer is not the whole switch. RELEASING.md's steps PUT `custom_branch_policies: true`; when
// the block that adds `main` to the environment's branch list was never run, the list is empty and GitHub lets no
// branch deploy. The reviewer read-back passes, the gate saw a reviewer and passed, the release was built and
// notarized, and then the environment refused publish. So for a declared hold the gate also reads the branch list,
// before any Mac job: the environment has no branch policy at all, or `main` is in its list. What it cannot tell
// refuses.
test('a_held_release_needs_main_in_the_branch_list_of_desktop_publish', async () => {
  const named = /docs\/releases\/desktop\/0\.2\.0-alpha\.3\.md names a server release \(a "Server:" line\), so this release must wait for the owner's go, but /;
  const how = /Nothing was built and the draft is untouched: let main deploy to desktop-publish \(RELEASING\.md, "Once: create the environment"\), then dispatch desktop sign again \(RELEASING\.md, "Release the server and the desktop together"\)/;
  const refusal = (why) => (error) => named.test(error.message) && why.test(error.message) && how.test(error.message) && !/switch the hold on/.test(error.message);
  const held = heldBy(reviewer());
  const passes = async (over) => {
    const w = world({ notes: HELD_NOTES, ...over });
    try { assert.equal((await w.gate()).hold, 'true'); return w.seen.filter((path) => path.includes('/environments')); } finally { rmSync(w.dir, { recursive: true, force: true }); }
  };
  // main is in the list (alone, or beside others): one read of the environment, then one of its list.
  assert.deepEqual(await passes({ environment: held }), [ENVIRONMENT, BRANCHES]);
  assert.deepEqual(await passes({ environment: held, branches: branchList('release/*', 'main') }), [ENVIRONMENT, BRANCHES]);
  // No branch policy at all (GitHub's answer is null): every branch may deploy, and there is no list to read.
  assert.deepEqual(await passes({ environment: { ...held, deployment_branch_policy: null }, branches: null }), [ENVIRONMENT]);
  // A custom list without main: empty (the "Once" block was never run), other names, a pattern that is not the name
  // itself, or `main` as a tag pattern.
  const notListed = refusal(/the desktop-publish environment does not let main deploy \(main is not in its branch list\), so it would refuse publish after the builds/);
  const untyped = { total_count: 1, branch_policies: [{ id: 60, name: 'main' }] };
  for (const branches of [branchList(), branchList('release'), branchList('mai*'), branchList('*'), branchList('Main'), branchList('main '), branchList(['main', 'tag']), untyped]) {
    await refuses({ notes: HELD_NOTES, environment: held, branches }, notListed);
  }
  // A list the gate cannot read, or an answer that is no list.
  await refuses({ notes: HELD_NOTES, environment: held, branches: null }, refusal(/the desktop-publish environment's branch list cannot be read \(GitHub API GET [^)]*failed \(404\)\)/));
  for (const branches of [{}, [], 'main', { branch_policies: null }, { branch_policies: { name: 'main', type: 'branch' } }, { total_count: 1 }]) {
    await refuses({ notes: HELD_NOTES, environment: held, branches }, refusal(/the desktop-publish environment's branch list cannot be read/));
  }
  for (const entry of [null, 'main', ['main']]) await refuses({ notes: HELD_NOTES, environment: held, branches: { total_count: 1, branch_policies: [entry] } }, notListed);
  // Protected branches only: whether main is one is not in this answer, so the gate cannot tell.
  await refuses({ notes: HELD_NOTES, environment: { ...held, deployment_branch_policy: { protected_branches: true, custom_branch_policies: false } } }, refusal(/the desktop-publish environment admits protected branches only, and the gate cannot tell whether main is one/));
  // A policy the gate cannot read: the key missing, or a shape GitHub does not document.
  const { deployment_branch_policy: _policy, ...noKey } = held;
  for (const environment of [noKey, ...[undefined, {}, [], 'main', true, { protected_branches: false, custom_branch_policies: false }, { protected_branches: true, custom_branch_policies: true }, { custom_branch_policies: true }, { protected_branches: 'false', custom_branch_policies: 'true' }].map((policy) => ({ ...held, deployment_branch_policy: policy }))]) {
    await refuses({ notes: HELD_NOTES, environment }, refusal(/the desktop-publish environment's branch policy cannot be read/));
  }
  // It refuses before anything is spent: no green-run wait, no download, no output.
  const w = world({ notes: HELD_NOTES, environment: held, branches: branchList() });
  await assert.rejects(w.gate(), notListed);
  assert.deepEqual([w.greenCalls, w.ghCalls], [[], []]);
  assert.throws(() => readFileSync(w.env.GITHUB_OUTPUT), /ENOENT/);
  rmSync(w.dir, { recursive: true, force: true });
  // No reviewer is reported first, and then the list is not read at all.
  const unheld = world({ notes: HELD_NOTES, environment: NO_RULES, branches: branchList() });
  await assert.rejects(unheld.gate(), /has no required reviewer/);
  assert.deepEqual(unheld.seen.filter((path) => path.includes('/environments')), [ENVIRONMENT]);
  rmSync(unheld.dir, { recursive: true, force: true });
  // A release without the line reads neither (a_release_without_a_server_line_never_reads_the_environment), and
  // publish's own question reads the environment only: the job is inside the environment by then, so the branch
  // list has let it in (publish_asks_again_whether_a_declared_hold_still_has_its_reviewer).
});

// Fix round 2 (B). The gate reads the reviewer once, before the builds. publish may run hours later, or days later on
// a re-run, and nothing then knew whether the hold was still there: a reviewer taken off meanwhile (step 7 of another
// release's checklist) let a release that names its server out by itself. So the gate hands on whether a hold was
// declared, and publish asks the environment again unless that answer is an explicit "false".
test('the_gate_hands_on_whether_a_hold_was_declared', async () => {
  const hold = async (over) => {
    const w = world(over);
    try {
      const out = await w.gate();
      assert.match(readFileSync(w.env.GITHUB_OUTPUT, 'utf8'), new RegExp(`^hold=${out.hold}$`, 'm'));
      return out.hold;
    } finally { rmSync(w.dir, { recursive: true, force: true }); }
  };
  // Declared and on: true. Notes without the line, no notes file at the commit, and the dry-run tag: false.
  assert.equal(await hold({ notes: HELD_NOTES, environment: heldBy(reviewer()) }), 'true');
  assert.equal(await hold({ ...dispatched(), notes: HELD_NOTES, environment: heldBy(reviewer('Team', 9)) }), 'true');
  assert.equal(await hold({ notes: NOTES }), 'false');
  assert.equal(await hold({}), 'false');
  assert.equal(await hold({ version: '0.0.0-alpha.0' }), 'false');
  // The workflow's gate job hands on exactly what the script writes, each output under its own name. A `hold` the
  // job did not hand on would reach publish empty, and publish would then ask for a reviewer on every release.
  const w = world();
  const written = Object.keys(await w.gate());
  rmSync(w.dir, { recursive: true, force: true });
  const workflow = readFileSync(new URL('../.github/workflows/desktop-sign.yml', import.meta.url), 'utf8');
  const handed = /\n {2}gate:\n[^]*?\n {4}outputs:\n((?: {6}\S.*\n)+) {4}steps:\n/.exec(workflow)[1].trimEnd().split('\n').map((line) => line.trim());
  assert.deepEqual(handed, written.map((name) => `${name}: \${{ steps.gate.outputs.${name} }}`));
});

test('publish_asks_again_whether_a_declared_hold_still_has_its_reviewer', async () => {
  const environmentApi = (environment) => {
    const seen = [];
    const api = async (path) => {
      seen.push(path);
      if (path !== ENVIRONMENT || environment === undefined) throw new Error(`GitHub API GET ${path} failed (404)`);
      return structuredClone(environment);
    };
    return Object.assign(api, { seen });
  };
  // The reviewer is still there: publish may go on. One read, of the environment and nothing else.
  for (const environment of HELD) {
    const api = environmentApi(environment);
    await requireHoldIsOn({ api, repo: REPO });
    assert.deepEqual(api.seen, [ENVIRONMENT]);
  }
  // Taken off, never set, unreadable, or not an environment: publish refuses, and says what to do with a draft that
  // is complete (nothing is built again).
  const publish = (why) => (error) => error.message.startsWith('this release is published only on the owner\'s go (its notes name a server release, or the gate\'s answer was lost), but ')
    && why.test(error.message) && /Nothing was published and the draft is complete/.test(error.message) && /RELEASING\.md, "Re-run the jobs after attach"/.test(error.message)
    && !/Nothing was built|dispatch desktop sign again/.test(error.message);
  for (const environment of UNHELD) await assert.rejects(requireHoldIsOn({ api: environmentApi(environment), repo: REPO }), publish(/the desktop-publish environment has no required reviewer, so publish would not wait/));
  await assert.rejects(requireHoldIsOn({ api: environmentApi(undefined), repo: REPO }), publish(/the desktop-publish environment cannot be read \(GitHub API GET [^)]*failed \(404\)\)/));
  for (const environment of NOT_AN_ENVIRONMENT) await assert.rejects(requireHoldIsOn({ api: environmentApi(environment), repo: REPO }), publish(/the desktop-publish environment's protection rules cannot be read/));
  // Who the reviewers are stays out of the log here too.
  await assert.rejects(requireHoldIsOn({ api: environmentApi(heldBy({ type: 'App', reviewer: { login: 'the-owner', id: 583231 } })), repo: REPO }), (error) => !/the-owner|583231/.test(error.message));
  // The command line publish runs: `desktop-gpui-gate.mjs hold-is-on`, with no argument. With no network it can
  // only refuse, and it must: no token, no repository, or an argument too many.
  const run = (args, env = {}) => spawnSync(process.execPath, [SCRIPT, ...args], { encoding: 'utf8', env: { PATH: process.env.PATH, GITHUB_REPOSITORY: REPO, GH_TOKEN: 't', ...env } });
  for (const env of [{ GH_TOKEN: '' }, { GITHUB_REPOSITORY: '' }]) {
    const refused = run(['hold-is-on'], env);
    assert.equal(refused.status, 1, JSON.stringify(env));
    assert.match(refused.stderr, /^desktop-gpui-gate: (GH_TOKEN is required|GITHUB_REPOSITORY must be owner\/name)/);
  }
  assert.equal(run(['hold-is-on', 'false']).status, 2);
  assert.equal(run(['hold-is-on', '--help']).status, 2);
});

// A held run waits in publish with the status `waiting`. No other sign run may pass its gate meanwhile: a newer
// release would overtake the held one and the feed would later move backwards.
test('a_run_waiting_for_its_go_blocks_every_other_sign_run', async () => {
  assert.ok(ACTIVE_STATUSES.includes('waiting'));
  await refuses({ signRuns: (r) => { r.waiting = [{ id: 12, event: 'workflow_run', status: 'waiting' }]; } }, /another desktop-sign run is waiting; one release at a time(?![^]*\b12\b)/);
  await refuses({ ...dispatched(), signRuns: (r) => { r.waiting = [{ id: 12, event: 'workflow_run', status: 'waiting' }]; } }, /another desktop-sign run is waiting/);
  // It blocks before anything is read about the new release.
  const w = world({ signRuns: (r) => { r.waiting = [{ id: 12 }]; } });
  await assert.rejects(w.gate(), /another desktop-sign run is waiting/);
  assert.deepEqual([w.gitCalls, w.ghCalls, w.seen.filter((path) => !path.includes('/runs?status='))], [[], [], []]);
  rmSync(w.dir, { recursive: true, force: true });
  // The run's own entry never blocks it.
  const own = world({ signRuns: (r) => { r.waiting = [{ id: 7 }]; } });
  await own.gate();
  rmSync(own.dir, { recursive: true, force: true });
});

// GitHub's event filter could lag or miss a run: the gate does not rest on it alone.
test('a_run_that_only_the_unfiltered_list_shows_blocks_too', async () => {
  const own = { id: 7, status: 'in_progress' };
  for (const run0 of [{ event: 'workflow_run', head_repository: { full_name: REPO } }, {}]) {
    await refuses({ unfilteredRuns: [own, { id: 15, status: 'waiting', ...run0 }] }, /another desktop-sign run is waiting; one release at a time/);
  }
  await refuses({ unfilteredRuns: 'none' }, /malformed workflow run list/);
  const w = world({ unfilteredRuns: [own, { id: 15, status: 'waiting', event: 'pull_request', head_repository: { full_name: 'fork/r' } }, { id: 5, status: 'completed' }] });
  await w.gate();
  rmSync(w.dir, { recursive: true, force: true });
});

// A pull request may give desktop-sign.yml another trigger and any run-name; GitHub lists its run under the same file.
test('a_forks_run_never_blocks_a_release_and_an_unclear_one_does', async () => {
  const fork = { head_repository: { full_name: 'fork/r' } };
  for (const foreign of [{ event: 'pull_request', ...fork }, { event: 'pull_request', head_repository: null }, { event: 'pull_request' }, { event: 'workflow_dispatch', ...fork }]) {
    for (const over of [{ signRuns: (r) => { r.queued = [{ id: 13, ...foreign }]; } }, { recentRuns: [{ id: 13, status: 'in_progress', ...foreign }] }]) {
      const w = world(over);
      await w.gate();
      rmSync(w.dir, { recursive: true, force: true });
    }
  }
  // Beside a foreign one, ours is still found; and whatever does not say that it is foreign blocks.
  const ours = { event: 'workflow_run', head_repository: { full_name: REPO } };
  for (const run0 of [ours, {}, { event: 'workflow_dispatch', head_repository: null }, { event: null, head_repository: {} }]) {
    await refuses({ signRuns: (r) => { r.queued = [{ id: 13, event: 'pull_request', ...fork }, { id: 14, ...run0 }]; } }, /another desktop-sign run is queued/);
    await refuses({ recentRuns: [{ id: 13, status: 'queued', event: 'pull_request', ...fork }, { id: 14, status: 'waiting', ...run0 }] }, /another desktop-sign run is waiting/);
  }
  await refuses({ recentRuns: [null] }, /another desktop-sign run is not completed/);
});

// Not confirmed by a real run: that a run waiting for a reviewer lists under status=waiting. A held release must
// block every other one whatever GitHub calls its state, so the gate also reads the newest runs with no status filter.
test('a run that has not completed blocks whatever its status is called', async () => {
  const done = [{ id: 5, status: 'completed', conclusion: 'success' }, { id: 4, status: 'completed', conclusion: 'failure' }];
  await refuses({ recentRuns: [{ id: 7, status: 'in_progress' }, { id: 12, status: 'awaiting_review' }, ...done] }, /another desktop-sign run is awaiting_review; one release at a time(?![^]*\b12\b)/);
  await refuses({ recentRuns: [{ id: 12, status: 'waiting' }, { id: 7, status: 'in_progress' }] }, /another desktop-sign run is waiting; one release at a time/);
  // A status that is not a plain word is never echoed (a line starting with :: is a workflow command), and a missing one blocks too.
  for (const status of ['::error::x', 'two words', '', null, undefined, 7]) {
    await refuses({ recentRuns: [{ id: 12, status }, ...done] }, /another desktop-sign run is not completed; one release at a time/);
  }
  await refuses({ ...dispatched(), recentRuns: [{ id: 12, status: 'awaiting_review' }] }, /another desktop-sign run is awaiting_review/);
  // Completed runs and the run itself never block.
  const w = world({ recentRuns: [{ id: 7, status: 'in_progress' }, ...done] });
  await w.gate();
  for (const event of ['workflow_run', 'workflow_dispatch']) assert.ok(w.seen.includes(`${SIGN_RUNS}?event=${event}&per_page=100`), event);
  // Every list but one is asked for by event: enough runs of pull requests would push one of ours off a page.
  assert.deepEqual(w.seen.filter((path) => path.startsWith(SIGN_RUNS) && !/[?&]event=workflow_(run|dispatch)&/.test(path)), [`${SIGN_RUNS}?per_page=100`]);
  rmSync(w.dir, { recursive: true, force: true });
  // A list the gate cannot read refuses.
  for (const recentRuns of [null, {}, 'none']) await refuses({ recentRuns }, /malformed workflow run list/);
  // It blocks before anything about the new release is read.
  const blocked = world({ recentRuns: [{ id: 12, status: 'awaiting_review' }] });
  await assert.rejects(blocked.gate(), /one release at a time/);
  assert.deepEqual([blocked.gitCalls, blocked.ghCalls, blocked.seen.filter((path) => !path.includes('/runs?'))], [[], [], []]);
  rmSync(blocked.dir, { recursive: true, force: true });
});

// Fix round 2 (A). The rule "one release at a time" lives in the gate, and a re-run of publish passes no gate. So an
// old run's publish, re-run after a newer release went public, would publish the old release late: no feed could name
// it (the site never goes back), and the releases feed would list it as the newest. "desktop release" run by hand from
// an old, unreleased tag had the same hole at the gate. One check closes both: no desktop release with a higher
// version is public. Versions are compared as versions (compareVersions, the order the notes check and the release
// notes use), never by publication time, by the order of the list or as text.
const publicRelease = (tag, more = {}) => ({ id: 500, tag_name: tag, draft: false, prerelease: true, published_at: '2026-12-25T00:00:00Z', ...more });
/** An API that serves the release list in pages of 100, and nothing else. */
function releasesApi(releases) {
  const seen = [];
  const api = async (path) => {
    seen.push(path);
    const page = /^\/repos\/o\/r\/releases\?per_page=100&page=([1-9]\d*)$/.exec(path)?.[1];
    if (page === undefined || !Array.isArray(releases)) throw new Error(`GitHub API GET ${path.split('?')[0]} failed (404)`);
    return structuredClone(releases.slice((page - 1) * 100, page * 100));
  };
  return Object.assign(api, { seen });
}

test('an_older_release_is_never_published_after_a_newer_one', async () => {
  const tag = 'desktop-v0.2.0-alpha.49';
  // The list always holds this release itself, as a draft (publish has just read it): `check` adds it.
  const ownDraft = (own) => ({ id: 99, tag_name: own, draft: true, prerelease: true, published_at: null });
  const check = (releases, own = tag) => requireNotOvertaken({ api: releasesApi(Array.isArray(releases) ? [...releases, ownDraft(own)] : releases), repo: REPO, tag: own });
  // The whole first sentence of the refusal, from its first character: it names the newer release and this one.
  const overtakenBy = (other) => (error) => error.message.startsWith(`${other} is already public and is newer than ${tag}: an older desktop release is never published after a newer one`);
  // Nothing newer is public: older desktop releases, server releases and Electron's old tag whatever their numbers,
  // this release itself (a draft, or already public), and no other release at all.
  await check([publicRelease('desktop-v0.2.0-alpha.48'), publicRelease('desktop-gpui-v0.2.0-alpha.28'), publicRelease('server-v9.9.9', { prerelease: false }), publicRelease('v9.9.9'), publicRelease('desktop-v0.1.0-beta.5')]);
  await requireNotOvertaken({ api: releasesApi([publicRelease(tag)]), repo: REPO, tag });
  await check([]);
  // A higher version that is still a draft does not count: nobody was told about it.
  await check([{ id: 7, tag_name: 'desktop-v0.2.0-alpha.50', draft: true, prerelease: true, published_at: null }]);
  // A higher version that is public refuses, and the refusal names it and says what to do.
  await assert.rejects(check([publicRelease('desktop-v0.2.0-alpha.48'), publicRelease('desktop-v0.2.0-alpha.50')]), (error) => overtakenBy('desktop-v0.2.0-alpha.50')(error) && /Delete this release's draft/.test(error.message) && /RELEASING\.md, "When a desktop run fails"/.test(error.message));
  // By version, not as text and not by date: alpha.100 is above alpha.49, a later minor line is above it, and a
  // release in the old tag format counts like any other. A newer release that was published EARLIER still counts,
  // and an older one that was published later does not.
  for (const other of ['desktop-v0.2.0-alpha.100', 'desktop-v0.3.0-alpha.1', 'desktop-v1.0.0-alpha.0', 'desktop-gpui-v0.2.0-alpha.50']) await assert.rejects(check([publicRelease(other)]), overtakenBy(other), other);
  await assert.rejects(check([publicRelease('desktop-v0.2.0-alpha.50', { published_at: '2020-01-01T00:00:00Z' })]), overtakenBy('desktop-v0.2.0-alpha.50'));
  await check([publicRelease('desktop-v0.2.0-alpha.9', { published_at: '2030-01-01T00:00:00Z' }), publicRelease('desktop-v0.2.0-alpha.5')]);
  await assert.rejects(check([publicRelease('desktop-v0.2.0-alpha.9')], 'desktop-v0.2.0-alpha.10').then(() => check([publicRelease('desktop-v0.2.0-alpha.10')], 'desktop-v0.2.0-alpha.9')), /desktop-v0\.2\.0-alpha\.10 is already public and is newer than desktop-v0\.2\.0-alpha\.9/);
  // Of several newer ones the newest is named, wherever it stands in the list.
  await assert.rejects(check([publicRelease('desktop-v0.2.0-alpha.51'), publicRelease('desktop-v0.2.0-alpha.52'), publicRelease('desktop-v0.2.0-alpha.50')]), overtakenBy('desktop-v0.2.0-alpha.52'));
  // Every page is read: the newer release may be the 101st entry.
  const filler = Array.from({ length: 100 }, (_, i) => publicRelease(`server-v0.0.${i}`, { id: 1000 + i }));
  const paged = releasesApi([...filler, publicRelease('desktop-v0.2.0-alpha.50')]);
  await assert.rejects(requireNotOvertaken({ api: paged, repo: REPO, tag }), overtakenBy('desktop-v0.2.0-alpha.50'));
  assert.deepEqual(paged.seen, [`/repos/${REPO}/releases?per_page=100&page=1`, `/repos/${REPO}/releases?per_page=100&page=2`, `/repos/${REPO}/releases?per_page=100&page=3`]);
  assert.equal((await listReleases(releasesApi(filler), REPO)).length, 100);
  // The dry-run tag is never published and is below every release: it is not asked, and nothing is read.
  const dry = releasesApi([publicRelease('desktop-v0.2.0-alpha.50')]);
  await requireNotOvertaken({ api: dry, repo: REPO, tag: 'desktop-gpui-v0.0.0-alpha.0' });
  assert.deepEqual(dry.seen, []);
  // What cannot be established refuses: a list that cannot be read or is no list, an entry that is no release, a
  // desktop release that does not say whether it is a draft, and a tag that is no desktop release tag.
  await assert.rejects(check(null), /failed \(404\)/);
  for (const answer of [{}, 'none', { releases: [] }]) await assert.rejects(requireNotOvertaken({ api: async () => answer, repo: REPO, tag }), /malformed release list/);
  for (const entry of [null, 'desktop-v0.2.0-alpha.50', {}, { tag_name: 50 }, []]) await assert.rejects(check([publicRelease('desktop-v0.2.0-alpha.48'), entry]), /malformed release list/, JSON.stringify(entry));
  for (const draft of [undefined, null, 'false', 0]) await assert.rejects(check([{ id: 1, tag_name: 'desktop-v0.2.0-alpha.50', draft }]), /cannot tell whether desktop-v0\.2\.0-alpha\.50 is public/, String(draft));
  for (const own of ['v1.2.3', 'server-v0.6.0', 'desktop-v0.1.0-beta.5', '', undefined, null, 49]) await assert.rejects(requireNotOvertaken({ api: releasesApi([]), repo: REPO, tag: own }), /is not a desktop release tag/, String(own));
});

// The re-review's Important 1: a list that cannot be right passed. `200 []`, and a first page cut short before the newer
// release, both read as "nothing newer is public", and the old release went out for good.
test('a release list that is not the whole list refuses, and only an empty page ends it', async () => {
  const tag = 'desktop-v0.2.0-alpha.49';
  const own = { id: 99, tag_name: tag, draft: true, prerelease: true, published_at: null };
  const newer = publicRelease('desktop-v0.2.0-alpha.50');
  /** Answers page by page, in order, and empty pages after the last. An Error is an API failure. */
  const pages = (...answers) => {
    const seen = [];
    const api = async (path) => {
      seen.push(path);
      const answer = answers[Number(/&page=(\d+)$/.exec(path)[1]) - 1];
      if (answer instanceof Error) throw answer;
      return answer === undefined ? [] : answer;
    };
    return { seen, ask: () => requireNotOvertaken({ api, repo: REPO, tag }), list: () => listReleases(api, REPO) };
  };
  const incomplete = /does not hold desktop-v0\.2\.0-alpha\.49 itself/;
  await assert.rejects(pages([]).ask(), incomplete);
  await assert.rejects(pages([publicRelease('desktop-v0.2.0-alpha.48')]).ask(), incomplete, 'a list without this release, such as one without drafts');
  await assert.rejects(pages([own], [newer]).ask(), /desktop-v0\.2\.0-alpha\.50 is already public and is newer/, 'a short first page');
  await assert.rejects(pages([publicRelease('desktop-v0.2.0-alpha.48')], [newer]).ask(), /desktop-v0\.2\.0-alpha\.50 is already public and is newer/, 'the newer release is what the refusal names');
  // A later page that fails, or is no list of releases, refuses, though this release was on the first.
  await assert.rejects(pages([own], new Error('GitHub API GET failed (502)')).ask(), /failed \(502\)/);
  for (const answer of [null, {}, 'none', { releases: [] }]) await assert.rejects(pages([own], answer).ask(), /malformed release list/, JSON.stringify(answer));
  await assert.rejects(pages([own], [null]).ask(), /malformed release list/);
  // The ordinary case: this release and older ones, on one page or on two, closed by an empty page.
  for (const answers of [[[own, publicRelease('desktop-v0.2.0-alpha.48')]], [[publicRelease('desktop-v0.2.0-alpha.48')], [own]]]) {
    const ordinary = pages(...answers);
    await ordinary.ask();
    assert.equal(ordinary.seen.length, answers.length + 1);
  }
  // A list that never ends refuses.
  await assert.rejects(pages(...Array.from({ length: 60 }, () => [own])).list(), /too many releases/);
  // The gate hands its own list over and demands exactly one release of the tag itself (step 6): no second rule here.
  await requireNotOvertaken({ api: async () => { throw new Error('asked'); }, repo: REPO, tag, releases: [publicRelease('desktop-v0.2.0-alpha.48')] });
});

test('the_gate_refuses_a_release_that_a_newer_one_has_overtaken', async () => {
  const version = '0.2.0-alpha.49';
  const tag = `desktop-v${version}`;
  // "desktop release" run by hand from an old tag that was never released, after a newer release went public.
  const w = world({ version, tag, published: [publicRelease('desktop-v0.2.0-alpha.48'), publicRelease('desktop-v0.2.0-alpha.50')] });
  await assert.rejects(w.gate(), (error) => error.message.startsWith('desktop-v0.2.0-alpha.50 is already public and is newer than desktop-v0.2.0-alpha.49: '));
  // Nothing was downloaded and no output was written, so no Mac job starts.
  assert.deepEqual(w.ghCalls, []);
  assert.throws(() => readFileSync(w.env.GITHUB_OUTPUT), /ENOENT/);
  rmSync(w.dir, { recursive: true, force: true });
  await refuses({ ...dispatched(), version, tag, published: [publicRelease('desktop-gpui-v0.2.0-alpha.50')] }, /desktop-gpui-v0\.2\.0-alpha\.50 is already public and is newer than/);
  // Older public releases and a newer draft do not stop it; the gate reads the list once for both checks.
  const ok = world({ version, tag, published: [publicRelease('desktop-v0.2.0-alpha.48'), { id: 7, tag_name: 'desktop-v0.2.0-alpha.50', draft: true, prerelease: true }] });
  assert.equal((await ok.gate()).tag, tag);
  assert.deepEqual(ok.seen.filter((path) => path.includes('/releases?')), [1, 2].map((page) => `/repos/${REPO}/releases?per_page=100&page=${page}`), 'one read of the list: its page, and the empty one that ends it');
  rmSync(ok.dir, { recursive: true, force: true });
  // The dry-run tag is below every release, and passes.
  const dry = world({ version: '0.0.0-alpha.0', published: [publicRelease('desktop-v0.2.0-alpha.50')] });
  assert.equal((await dry.gate()).dry_run, 'true');
  rmSync(dry.dir, { recursive: true, force: true });
  // A release list the gate cannot read as releases refuses.
  await refuses({ version, tag, releases: [null] }, /malformed release list/);
  await refuses({ version, tag, releases: [{ id: 1, tag_name: 'desktop-v0.2.0-alpha.50' }] }, /cannot tell whether desktop-v0\.2\.0-alpha\.50 is public/);
});

// publish runs the check as `desktop-gpui-gate.mjs not-overtaken "$TAG"` (desktop-sign.yml). A script that did nothing
// would let everything through, so the command line is tried too: with no network it can only pass for the dry-run tag.
test('the not-overtaken command refuses what it cannot check, also when started through a link', () => {
  const run = (args, env = {}, script = SCRIPT) => spawnSync(process.execPath, [script, ...args], { encoding: 'utf8', env: { PATH: process.env.PATH, GITHUB_REPOSITORY: REPO, GH_TOKEN: 't', ...env } });
  const dry = run(['not-overtaken', 'desktop-gpui-v0.0.0-alpha.0']);
  assert.deepEqual([dry.status, dry.stderr], [0, '']);
  assert.match(dry.stdout, /the dry-run tag is never published/);
  const bad = run(['not-overtaken', 'v1.2.3']);
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /^desktop-gpui-gate: "v1\.2\.3" is not a desktop release tag/);
  // No token, or no repository: refused before anything is asked.
  for (const env of [{ GH_TOKEN: '' }, { GITHUB_REPOSITORY: '' }, { GITHUB_REPOSITORY: 'not a repo' }]) {
    const r = run(['not-overtaken', 'desktop-v0.2.0-alpha.49'], env);
    assert.equal(r.status, 1, JSON.stringify(env));
    assert.match(r.stderr, /GH_TOKEN is required|GITHUB_REPOSITORY must be owner\/name/);
  }
  // A wrong number of arguments is a usage error, never a pass.
  for (const args of [['not-overtaken'], ['not-overtaken', 'desktop-v0.2.0-alpha.49', 'more'], ['overtaken'], []]) assert.equal(run(args).status, 2, args.join(' '));
  // Started through a path with a link in it, the script still runs (it once compared its own path as text, found
  // them different, did nothing and exited 0: a check that passes without running).
  const dir = mkdtempSync(join(tmpdir(), 'dilla-gpui-gate-link-'));
  try {
    symlinkSync(dirname(SCRIPT), join(dir, 'scripts'));
    const linked = join(dir, 'scripts', 'desktop-gpui-gate.mjs');
    assert.equal(run(['not-overtaken', 'v1.2.3'], {}, linked).status, 1);
    assert.equal(run([], {}, linked).status, 2);
    assert.match(run(['not-overtaken', 'desktop-gpui-v0.0.0-alpha.0'], {}, linked).stdout, /the dry-run tag is never published/);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('the workflows are the renamed desktop-release.yml and desktop-sign.yml', () => {
  assert.equal(SIGN_WORKFLOW, '.github/workflows/desktop-sign.yml');
  assert.equal(RELEASE_WORKFLOW, '.github/workflows/desktop-release.yml');
  assert.equal(RELEASE_WORKFLOW_NAME, 'desktop release');
});

// Both tag formats (release split): desktop-gpui-v (the old one, still the bridge's) and desktop-v, each from 0.2.0 on;
// the dry-run version 0.0.0-alpha.0 only under desktop-gpui-v, since a desktop-v* tag cannot be deleted (ruleset).
test('the gate\'s TAG reads both tag formats from 0.2.0 on, and the dry run only as desktop-gpui-v', () => {
  for (const [tag, version] of [['desktop-gpui-v0.2.0-alpha.28', '0.2.0-alpha.28'], ['desktop-v0.2.0-alpha.29', '0.2.0-alpha.29'], ['desktop-gpui-v0.0.0-alpha.0', '0.0.0-alpha.0'], ['desktop-v1.0.0-alpha.1', '1.0.0-alpha.1'], ['desktop-v0.10.0-alpha.0', '0.10.0-alpha.0']]) {
    assert.ok(TAG_PATTERN.test(tag), tag);
    assert.deepEqual(parseTag(tag), { tag, version }, tag);
  }
  for (const tag of ['desktop-v0.1.0-alpha.3', 'desktop-v0.0.0-alpha.0', 'desktop-v0.2.0-beta.1', 'desktop-gpui-v0.1.0-alpha.3', 'desktop-gpui-v0.0.0-alpha.1', 'desktop-gpui-v0.2.0-beta.1',
    'desktop-v0.1.0-beta.5', 'desktop-v0.2.0-alpha.01', 'desktop-v00.2.0-alpha.1', 'desktop-v0.2.0', 'server-v0.2.0', 'v0.2.0-alpha.1', 'desktop-v0.2.0-alpha.1\n', '']) {
    assert.ok(!TAG_PATTERN.test(tag), tag);
    assert.equal(parseTag(tag), null, tag);
  }
});

test('the gate passes a desktop-v release and hands its own tag on', async () => {
  const tag = 'desktop-v0.2.0-alpha.29';
  const w = world({ version: '0.2.0-alpha.29', tag });
  const out = await w.gate();
  assert.equal(out.tag, tag);
  assert.equal(out.version, '0.2.0-alpha.29');
  assert.equal(out.dry_run, 'false');
  for (const args of w.ghCalls.filter((a) => a[1] === 'verify')) assert.equal(args[args.indexOf('--source-ref') + 1], `refs/tags/${tag}`);
  assert.deepEqual(w.ghCalls.find((a) => a[0] === 'release').slice(0, 3), ['release', 'download', tag]);
  rmSync(w.dir, { recursive: true, force: true });
  // The version is the tag's, and must be the Cargo version.
  await refuses({ version: '0.2.0-alpha.29', tag, cargoVersion: '0.2.0-alpha.28' }, /dilla-desktop is 0\.2\.0-alpha\.28/);
});

test('the tag hint must be a GPUI alpha tag that resolves to the triggering run\'s commit', async () => {
  for (const tag of ['desktop-v0.1.0-beta.6', 'v1.2.3', 'desktop-gpui-v0.2.0-beta.1', 'desktop-gpui-v0.2.0-alpha.01', 'desktop-gpui-v0.2.0-alpha.1\n', 'desktop-v0.1.0-alpha.3', 'desktop-v0.0.0-alpha.0', 'desktop-v0.2.0-beta.1']) {
    await refuses({ env: { HINT_TAG: tag } }, /not for a desktop release tag/, tag);
  }
  await refuses({ tagSha: 'b'.repeat(40) }, /is not a green .* run of/);
  await refuses({ env: { HINT_RUN: '12; rm' } }, /invalid triggering run id/);
});

test('the triggering run must be this repository\'s green desktop-release.yml run of the tag', async () => {
  for (const [field, value] of [['path', '.github/workflows/release.yml'], ['name', 'release'], ['path', '.github/workflows/desktop-gpui-release.yml'], ['name', 'desktop gpui release'], ['event', 'pull_request'], ['head_branch', 'main'], ['conclusion', 'failure'], ['status', 'in_progress'], ['head_repository', { full_name: 'fork/r' }]]) {
    // Never the run's id (privacy: no ids in a log line).
    await refuses({ trigger: (t) => { t[field] = value; } }, new RegExp(`^(?![^]*\\b${RUN}\\b)[^]*is not a green`), field);
  }
  const w = world({ trigger: (t) => { t.event = 'workflow_dispatch'; } });
  await w.gate();
  rmSync(w.dir, { recursive: true, force: true });
});

test('the commit must be on main, carry the tag\'s Cargo version and have a green desktop-gpui push run', async () => {
  await refuses({ offMain: true }, /not on main/);
  await refuses({ cargoVersion: '0.2.0-alpha.2' }, /dilla-desktop is 0\.2\.0-alpha\.2/);
  await refuses({ notGreen: true }, /no green desktop-gpui push run/);
});

test('the release must be one draft prerelease by github-actions[bot] with exactly the Linux files', async () => {
  await refuses({ release: (r) => { r.draft = false; } }, /must be a draft prerelease/);
  await refuses({ release: (r) => { r.prerelease = false; } }, /must be a draft prerelease/);
  await refuses({ release: (r) => { r.author = { login: 'someone', type: 'User' }; } }, /was made by "someone"/);
  await refuses({ releases: [] }, /exactly one release/);
  await refuses({ assets: (a) => { a.push({ ...a[0], id: 50, name: 'extra.bin' }); } }, /must hold exactly/);
  await refuses({ assets: (a) => { a.pop(); } }, /must hold exactly/);
  await refuses({ assets: (a) => { a[1].uploader = { login: 'someone' }; } }, /was not uploaded by github-actions\[bot\]/);
  await refuses({ assets: (a) => { a[0].digest = null; } }, /has no SHA-256 digest/);
});

test('the downloaded files must match the API digests, SHA256SUMS and the attestation subjects exactly', async () => {
  const deb = `dilla-${VERSION}-linux-x64.deb`;
  await refuses({ downloaded: (() => { const w = world(); const f = { ...w.files, [deb]: Buffer.from('swapped') }; rmSync(w.dir, { recursive: true, force: true }); return f; })() }, /differs from the draft's recorded digest/);
  // A SHA256SUMS that disagrees with its asset (consistent with the API, so only the sums check catches it).
  await refuses({ files: (f) => { f.SHA256SUMS = Buffer.from(String(f.SHA256SUMS).replace(/^[a-f0-9]{64}/, '0'.repeat(64))); } }, /does not match SHA256SUMS/);
  await refuses({ files: (f) => { f.SHA256SUMS = Buffer.from(String(f.SHA256SUMS).split('\n').slice(1).join('\n')); } }, /exactly the five Linux assets/);
  await refuses({ subjects: (s) => { s.pop(); } }, /no attestation from the triggering run/);
  await refuses({ subjects: (s) => { s.push({ name: 'other.bin', digest: { sha256: '0'.repeat(64) } }); } }, /no attestation from the triggering run/);
  await refuses({ subjects: (s) => { s[0].digest.sha256 = '0'.repeat(64); } }, /no attestation from the triggering run/);
  await refuses({ attestRun: '1' }, /^(?![^]*\b4242\b)[^]*no attestation from the triggering run/);
});

test('cargoVersion reads the [package] version only, and parseSums is strict', () => {
  assert.equal(cargoVersion('[package]\nname = "x"\nversion = "1.2.3-alpha.4"\n[dependencies]\n'), '1.2.3-alpha.4');
  assert.throws(() => cargoVersion('[dependencies]\nversion = "1.0.0"\n'), /no \[package\] version/);
  assert.deepEqual([...parseSums(`${'a'.repeat(64)}  x.deb\n`)], [['x.deb', 'a'.repeat(64)]]);
  assert.throws(() => parseSums(`${'a'.repeat(64)} x.deb\n`), /malformed/);
  assert.throws(() => parseSums(`${'a'.repeat(64)}  x.deb\n${'b'.repeat(64)}  x.deb\n`), /repeated/);
});

test('checkFeed accepts the signed feed over the release files and refuses any difference', async () => {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const trust = { channel: 'alpha', keys: [publicKey] };
  const dir = mkdtempSync(join(tmpdir(), 'dilla-gpui-feed-check-'));
  for (const name of assetNames(VERSION)) writeFileSync(join(dir, name), `bytes of ${name}`);
  const { json, sig } = await build(dir, VERSION, 'alpha', { privateKey, trust });
  assert.equal(checkFeed(json, sig, VERSION, dir, trust).version, VERSION);
  assert.throws(() => checkFeed(json, sig, '0.2.0-alpha.4', dir, trust), /the feed is for 0\.2\.0-alpha\.3/);
  writeFileSync(join(dir, `dilla-${VERSION}-win-x64-setup.exe`), 'other bytes');
  assert.throws(() => checkFeed(json, sig, VERSION, dir, trust), /win-x64-setup\.exe differs from the signed feed/);
  const other = generateKeyPairSync('ed25519').publicKey;
  assert.throws(() => checkFeed(json, sig, VERSION, dir, { channel: 'alpha', keys: [other] }), /does not verify/);
  rmSync(dir, { recursive: true, force: true });
});

// desktop-sign.yml signs with --tag (release split, Task 7), so the format-2 feed, which names its tag, is always there:
// check-feed --tag checks that one, and its tag must be the release's.
test('checkFeed with a tag checks the format-2 feed, and its tag must be the release\'s', async () => {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const trust = { channel: 'alpha', keys: [publicKey] };
  const dir = mkdtempSync(join(tmpdir(), 'dilla-gpui-feed-check-'));
  const version = '0.2.0-alpha.29';
  for (const name of assetNames(version)) writeFileSync(join(dir, name), `bytes of ${name}`);
  const tag = `desktop-v${version}`;
  const { json, sig } = await build(dir, version, 'alpha', { privateKey, trust, format: 2, tag });
  assert.equal(checkFeed(json, sig, version, dir, trust, { tag }).tag, tag);
  assert.throws(() => checkFeed(json, sig, version, dir, trust, { tag: `desktop-gpui-v${version}` }), /the feed names another tag than the release's/);
  assert.throws(() => checkFeed(json, sig, version, dir, trust), /format-1 fields/);
  const one = await build(dir, version, 'alpha', { privateKey, trust });
  assert.throws(() => checkFeed(one.json, one.sig, version, dir, trust, { tag }), /format-2 fields/);
  rmSync(dir, { recursive: true, force: true });
});
