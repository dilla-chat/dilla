import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { findPushBase, gitIsAncestor, main, MAX_RUNS } from './ci-push-base.mjs';

const TEST_ROOT = mkdtempSync(join(tmpdir(), 'dilla-push-base-'));
process.on('exit', () => rmSync(TEST_ROOT, { recursive: true, force: true }));
const AREAS_CLI = fileURLToPath(new URL('./ci-areas.mjs', import.meta.url));

const PUSH = 'a'.repeat(40), GREEN = 'b'.repeat(40), OLDER = 'c'.repeat(40), FOREIGN = 'd'.repeat(40);
const OWN = { full_name: 'o/r' };
const pushRun = (over = {}) => ({
  id: 20, run_number: 9, name: 'desktop-gpui [pr]', path: '.github/workflows/desktop-gpui.yml', event: 'push', head_branch: 'main',
  head_sha: GREEN, status: 'completed', conclusion: 'success', repository: OWN, head_repository: OWN, ...over,
});

/** A fake GitHub serving one run listing; `status` answers with an HTTP status instead, `throws` makes fetch throw. */
function fakeGithub({ runs = [pushRun()], status = null, throws = false } = {}) {
  const seen = [];
  const fetchImpl = async (url) => {
    seen.push(`${url.pathname}${url.search}`);
    if (throws) throw new TypeError('fetch failed');
    if (status) return new Response('', { status });
    if (url.pathname === '/repos/o/r/actions/workflows/desktop-gpui.yml/runs') return Response.json({ total_count: runs.length, workflow_runs: runs });
    return new Response('', { status: 404 });
  };
  return { fetchImpl, seen };
}
const find = (gh, over = {}) => findPushBase({ sha: PUSH, workflowFile: 'desktop-gpui.yml', token: 't', repo: 'o/r', isAncestor: () => true, fetchImpl: gh.fetchImpl, sleep: async () => {}, log: () => {}, ...over });

test('a green main push run on HEAD\'s history is the base', async () => {
  const gh = fakeGithub();
  assert.equal(await find(gh), GREEN);
  assert.deepEqual(gh.seen, [`/repos/o/r/actions/workflows/desktop-gpui.yml/runs?branch=main&event=push&status=completed&per_page=${MAX_RUNS}`]);
  // The newest green one wins; a newer red or cancelled run is passed over (its commit stays inside the diff).
  const runs = [pushRun({ id: 21, run_number: 8, head_sha: OLDER }), pushRun(), pushRun({ id: 22, run_number: 10, head_sha: FOREIGN, conclusion: 'cancelled' }), pushRun({ id: 23, run_number: 11, head_sha: FOREIGN, conclusion: 'failure' })];
  assert.equal(await find(fakeGithub({ runs })), GREEN);
  // A green run that is not on HEAD's history (a rewritten main) is passed over for an older one that is.
  assert.equal(await find(fakeGithub({ runs: [pushRun({ id: 21, run_number: 8, head_sha: OLDER }), pushRun()] }), { isAncestor: (c) => c === OLDER }), OLDER);
});

test('no green main push run means every area', async () => {
  assert.equal(await find(fakeGithub({ runs: [] })), null);
  for (const over of [{ conclusion: 'failure' }, { conclusion: 'cancelled' }, { status: 'in_progress', conclusion: null }, { event: 'pull_request' }, { event: 'schedule' }, { head_branch: 'feature' }, { path: '.github/workflows/server.yml' }, { head_repository: { full_name: 'x/r' } }, { head_sha: PUSH }]) {
    assert.equal(await find(fakeGithub({ runs: [pushRun(over)] })), null, JSON.stringify(over));
  }
  assert.equal(await find(fakeGithub(), { isAncestor: () => false }), null);
});

test('an API error or a bad answer means every area, and the log names no path, URL or token', async () => {
  const lines = [];
  for (const gh of [fakeGithub({ throws: true }), fakeGithub({ status: 500 }), fakeGithub({ status: 403 })]) assert.equal(await find(gh, { log: (l) => lines.push(l) }), null);
  const malformed = { fetchImpl: async () => Response.json({ nope: true }) };
  assert.equal(await find(malformed, { log: (l) => lines.push(l) }), null);
  assert.equal(await find(fakeGithub(), { token: '', log: (l) => lines.push(l) }), null);
  assert.equal(await find(fakeGithub(), { workflowFile: 'other.yml', log: (l) => lines.push(l) }), null);
  const failures = lines.filter((l) => l.startsWith('push-base:'));
  assert.ok(failures.length >= 6 && failures.every((l) => /every area runs$/.test(l)), failures.join('\n'));
  assert.ok(failures.every((l) => !/\/repos\/|https?:|Bearer/.test(l)), failures.join('\n'));
});

test('an unreachable base commit means every area, not an older base', async () => {
  const unreachable = () => { throw new Error('the base commit is not in the checkout'); };
  assert.equal(await find(fakeGithub({ runs: [pushRun(), pushRun({ id: 21, run_number: 8, head_sha: OLDER })] }), { isAncestor: unreachable }), null);
});

/** A small repository: base (green on main), then the given commits, each { file, run }. */
function history() {
  const dir = mkdtempSync(join(TEST_ROOT, 'repo-'));
  const git = (...args) => execFileSync('git', ['-c', 'user.email=a@b.c', '-c', 'user.name=t', '-c', 'commit.gpgsign=false', ...args], { cwd: dir, encoding: 'utf8' }).trim();
  git('init', '-q');
  const commit = (file, text) => {
    mkdirSync(join(dir, file, '..'), { recursive: true });
    writeFileSync(join(dir, file), text);
    git('add', '.');
    git('commit', '-q', '-m', file);
    return git('rev-parse', 'HEAD');
  };
  return { dir, git, commit };
}
const areasCli = (dir, env) => {
  const out = join(mkdtempSync(join(TEST_ROOT, 'out-')), 'github-output');
  writeFileSync(out, '');
  const result = spawnSync('node', [AREAS_CLI], { cwd: dir, env: { ...process.env, GITHUB_OUTPUT: out, EVENT_NAME: 'push', BASE_SHA: '', ...env }, encoding: 'utf8' });
  assert.equal(result.status, 0, result.stderr);
  return Object.fromEntries(readFileSync(out, 'utf8').trim().split('\n').map((l) => [l.slice(0, l.indexOf('=')), l.slice(l.indexOf('=') + 1)]));
};

test('a server-only push after a green desktop state runs the client and Bot shards, no desktop build', async () => {
  const { dir, commit } = history();
  const green = commit('clients/desktop/a.rs', 'a\n');
  const serverOnly = commit('internal/store/x.go', 'package store\n');
  const base = await find(fakeGithub({ runs: [pushRun({ head_sha: green })] }), { isAncestor: (c) => gitIsAncestor(c, 'HEAD', dir) });
  assert.equal(base, green);
  const outputs = areasCli(dir, { PUSH_BASE_SHA: base });
  assert.equal(outputs.desktop, 'false');
  assert.equal(outputs['server-contract'], 'true');
  assert.equal(outputs.linux_shards, '["client","bot","bot-app"]');
  // A docs-only push after a green server-only one runs the Bot shards alone.
  commit('docs/a.md', 'x\n');
  const docs = areasCli(dir, { PUSH_BASE_SHA: serverOnly });
  assert.equal(docs.desktop, 'false');
  assert.equal(docs.linux_shards, '["bot","bot-app"]');
});

test('a cancelled desktop push followed by a server-only push turns the desktop on', async () => {
  const { dir, commit } = history();
  const green = commit('internal/a.go', 'package a\n');
  const cancelled = commit('clients/desktop/a.rs', 'a\n');
  commit('internal/store/x.go', 'package store\n');
  const runs = [pushRun({ head_sha: green }), pushRun({ id: 21, run_number: 10, head_sha: cancelled, conclusion: 'cancelled' })];
  const base = await find(fakeGithub({ runs }), { isAncestor: (c) => gitIsAncestor(c, 'HEAD', dir) });
  assert.equal(base, green);
  const outputs = areasCli(dir, { PUSH_BASE_SHA: base });
  assert.equal(outputs.desktop, 'true');
  assert.equal(outputs.linux_shards, '["client","bot","bot-app","desktop","media"]');
});

test('the areas CLI fails closed on a push: no base, or a base the checkout lacks, turns every area on', () => {
  const { dir, commit } = history();
  commit('internal/a.go', 'package a\n');
  for (const env of [{ PUSH_BASE_SHA: '' }, { PUSH_BASE_SHA: 'e'.repeat(40) }]) {
    const outputs = areasCli(dir, env);
    assert.equal(outputs.desktop, 'true', JSON.stringify(env));
    assert.equal(outputs.linux_shards, '["client","bot","bot-app","desktop","media"]', JSON.stringify(env));
  }
  // The real ancestry check throws on a commit the checkout lacks.
  assert.throws(() => gitIsAncestor('e'.repeat(40), 'HEAD', dir), /not in the checkout/);
  // PUSH_BASE_SHA narrows a push only: a pull_request without a base, and the schedule, stay everything.
  assert.equal(areasCli(dir, { EVENT_NAME: 'schedule', PUSH_BASE_SHA: commit('internal/b.go', 'package a\n') }).desktop, 'true');
});

test('only a push to main asks the API, and the step always writes base=', async () => {
  const dir = mkdtempSync(join(TEST_ROOT, 'out-'));
  const base = { GH_TOKEN: 't', GITHUB_REPOSITORY: 'o/r', GITHUB_SHA: PUSH, WORKFLOW_FILE: 'desktop-gpui.yml' };
  for (const [event, ref] of [['pull_request', 'refs/pull/7/merge'], ['schedule', 'refs/heads/main'], ['workflow_dispatch', 'refs/heads/main'], ['push', 'refs/heads/feature']]) {
    const gh = fakeGithub();
    const out = join(dir, `${event}-${ref.replaceAll('/', '_')}`);
    assert.equal(await main({ ...base, GITHUB_EVENT_NAME: event, GITHUB_REF: ref, GITHUB_OUTPUT: out }, { fetchImpl: gh.fetchImpl, log: () => {}, isAncestor: () => true }), null);
    assert.equal(gh.seen.length, 0, `${event} ${ref}`);
    assert.equal(readFileSync(out, 'utf8'), 'base=\n');
  }
  const out = join(dir, 'push-main');
  assert.equal(await main({ ...base, GITHUB_EVENT_NAME: 'push', GITHUB_REF: 'refs/heads/main', GITHUB_OUTPUT: out }, { fetchImpl: fakeGithub().fetchImpl, sleep: async () => {}, log: () => {}, isAncestor: () => true }), GREEN);
  assert.equal(readFileSync(out, 'utf8'), `base=${GREEN}\n`);
});
