// Tests for scripts/msstore-submit.mjs (Windows Store plan, Task 6): the Partner Center submission, with an injected
// HTTP layer. Every mocked id, token and URL is "sensitive": none may reach the output outside an ::add-mask:: command.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { crc32 } from 'node:zlib';

import { STORE_API } from './msstore-auth.mjs';
import { readFileSync } from 'node:fs';
import { POLL_INTERVAL_MS, POLL_LIMIT, STORE_NOTES_LIMIT, WORST_CASE_MS, run, storeReleaseNotes, submit, zipOne } from './msstore-submit.mjs';

const SCRIPT = fileURLToPath(new URL('./msstore-submit.mjs', import.meta.url));
const TENANT = '0b1c2d3e-4f50-4617-8293-a4b5c6d7e8f9';
const CLIENT = '9f8e7d6c-5b4a-4392-8170-6e5d4c3b2a19';
const PRODUCT = '9MVL8G660SP7';
const SELLER = '12345678';
const OIDC_URL = 'https://pipelines.example.invalid/idtoken?api-version=2.0';
const OIDC_REQUEST_TOKEN = 'oidc-request-bearer-SENSITIVE';
const ASSERTION = 'eyJhbGciOi.github-oidc-assertion.SENSITIVE';
const ACCESS = 'eyJ0eXAi.store-access-token.SENSITIVE';
const SECRET = 'client-secret-value-SENSITIVE';
const SUBMISSION = '1152921504621243680';
const PENDING = '1152921504621243555';
const SAS = 'https://productingestionbin1.blob.core.windows.net/ingestion/abc?sv=2014-02-14&sr=b&sig=SENSITIVESIG&se=2026-12-15&sp=rwl';
const SENSITIVE = [TENANT, CLIENT, PRODUCT, SELLER, OIDC_REQUEST_TOKEN, ASSERTION, ACCESS, SECRET, SUBMISSION, PENDING, SAS, 'SENSITIVESIG', 'productingestionbin1'];
const IDENTITY = { productId: PRODUCT };
const VERSION = '0.2.0-alpha.40';
const MSIX_NAME = `dilla-${VERSION}-win-x64.msix`;
const MSIX_BYTES = Buffer.from('an msix package, already compressed\n');

const NOTES = `# dilla desktop ${VERSION}

Works with server v0.5.0 and newer (wire 10).

## What's new

- **History** arrives on a new device within minutes. See [the guide](https://example.invalid/guide).
- No wait after reconnecting.

## Calls

- Not for the Store listing.

Wire: 10
`;
const NOTES_TEXT = '\u2022 History arrives on a new device within minutes. See the guide.\n\u2022 No wait after reconnecting.';
const readNotes = async () => NOTES;

const temps = [];
after(() => { for (const dir of temps) rmSync(dir, { recursive: true, force: true }); });
function msixFile(name = MSIX_NAME, bytes = MSIX_BYTES) {
  const dir = mkdtempSync(join(tmpdir(), 'msstore-submit-'));
  temps.push(dir);
  const path = join(dir, name);
  writeFileSync(path, bytes);
  return path;
}

const envFor = (over = {}) => ({
  STORE_LISTED: 'true',
  VERSION,
  MS_STORE_TENANT_ID: TENANT,
  MS_STORE_CLIENT_ID: CLIENT,
  MS_STORE_PRODUCT_ID: PRODUCT,
  MS_STORE_SELLER_ID: SELLER,
  MS_STORE_CLIENT_SECRET: '',
  ACTIONS_ID_TOKEN_REQUEST_URL: OIDC_URL,
  ACTIONS_ID_TOKEN_REQUEST_TOKEN: OIDC_REQUEST_TOKEN,
  ...over,
});

const APP = `/v1.0/my/applications/${PRODUCT}`;
/** The cloned submission Partner Center answers the POST with: the last published one's listing and its package. */
const cloned = (over = {}) => ({
  id: SUBMISSION,
  applicationCategory: 'SocialNetworking',
  pricing: { trialPeriod: 'NoFreeTrial', priceId: 'Free' },
  listings: { 'en-us': { baseListing: { description: 'listing text kept as is', releaseNotes: 'First Microsoft Store release of Dilla (alpha 39).' } } },
  applicationPackages: [{ fileName: 'dilla-0.2.0-alpha.39-win-x64.msix', fileStatus: 'Uploaded', id: '1152921504620138797', version: '2.0.39.0', architecture: 'x64' }],
  fileUploadUrl: SAS,
  status: 'PendingCommit',
  statusDetails: { errors: [], warnings: [], certificationReports: [] },
  ...over,
});

/**
 * A mocked Partner Center (and Entra, GitHub OIDC, Azure blob). `api` maps "METHOD path" to a Response or a function;
 * unknown requests throw. Every call is recorded.
 */
function mockStore(api = {}, { token = () => Response.json({ access_token: ACCESS }), oidc = () => Response.json({ value: ASSERTION }), blob = () => new Response(null, { status: 201 }) } = {}) {
  const calls = [];
  const fetch = async (input, init = {}) => {
    const url = new URL(String(input));
    const call = { url, method: init.method ?? 'GET', headers: { ...init.headers }, body: init.body };
    calls.push(call);
    if (url.origin === new URL(OIDC_URL).origin) return oidc(call);
    if (url.origin === 'https://login.microsoftonline.com') return token(call);
    if (url.origin === new URL(SAS).origin) return blob(call);
    if (url.origin !== STORE_API) throw new Error(`unexpected request to ${url.origin}`);
    const key = `${call.method} ${url.pathname}`;
    const route = api[key];
    if (route === undefined) throw new Error(`unexpected Store request ${key}`);
    const response = typeof route === 'function' ? route(call, calls) : route;
    return response instanceof Response ? response : Response.json(response);
  };
  return { fetch, calls, store: () => calls.filter((c) => c.url.origin === STORE_API).map((c) => `${c.method} ${c.url.pathname}`) };
}

/** The happy path: no pending submission, a clone, a commit that leaves CommitStarted after two polls. */
function happyApi(over = {}) {
  let polls = 0;
  return {
    [`GET ${APP}`]: () => Response.json({ id: PRODUCT, lastPublishedApplicationSubmission: { id: '1152921504621240000' } }),
    [`POST ${APP}/submissions`]: () => Response.json(cloned(), { status: 201 }),
    [`PUT ${APP}/submissions/${SUBMISSION}`]: (call) => Response.json(JSON.parse(call.body)),
    [`POST ${APP}/submissions/${SUBMISSION}/commit`]: () => Response.json({ status: 'CommitStarted' }, { status: 202 }),
    [`GET ${APP}/submissions/${SUBMISSION}/status`]: () => Response.json({ status: ++polls < 3 ? 'CommitStarted' : 'PreProcessing', statusDetails: { errors: [], warnings: [] } }),
    ...over,
  };
}

/**
 * Runs `fn` with an injected sink and collects its lines. The script writes only through its sinks (out, err,
 * summary); the process streams are left alone, because the test runner reports through them. The CLI test below runs
 * the real process and checks its streams.
 */
async function capture(fn) {
  const chunks = [];
  const sink = (chunk) => { chunks.push(`${chunk}\n`); return true; };
  let result, error;
  try { result = await fn(sink); } catch (e) { error = e; }
  const lines = chunks.join('').split('\n').filter(Boolean);
  return { result, error, lines, visible: lines.filter((l) => !l.startsWith('::add-mask::')) };
}
const noSleep = () => { const slept = []; return { slept, sleep: async (ms) => { slept.push(ms); } }; };

/** run() as the CLI runs it: returns the exit code; summary lines are collected. */
async function runSubmit({ env = envFor(), msix = msixFile(), fetch, sleep = noSleep().sleep, identity = IDENTITY, pollLimit, notes = readNotes } = {}) {
  const summary = [];
  const got = await capture((sink) => run({ argv: ['--msix', msix], env, fetch, sleep, identity, readNotes: notes, out: sink, err: sink, summary: (l) => summary.push(l), ...(pollLimit ? { pollLimit } : {}) }));
  return { ...got, summary };
}
function assertNoLeak(visible, summary = []) {
  for (const line of [...visible, ...summary]) for (const value of SENSITIVE) assert.ok(!line.includes(value), `leaked a sensitive value in: ${line}`);
}

test('auth_skip_passes_through', async () => {
  const cases = [
    ['not listed', { env: envFor({ STORE_LISTED: 'false' }) }, /not listed yet/],
    ['listed unset', { env: envFor({ STORE_LISTED: '' }) }, /not listed yet/],
    ['no tenant', { env: envFor({ MS_STORE_TENANT_ID: '' }) }, /MS_STORE_TENANT_ID is not set/],
    ['no client', { env: envFor({ MS_STORE_CLIENT_ID: ' ' }) }, /MS_STORE_CLIENT_ID is not set/],
    ['no product', { env: envFor({ MS_STORE_PRODUCT_ID: '' }) }, /MS_STORE_PRODUCT_ID is not set/],
    ['no OIDC, no secret', { env: envFor({ ACTIONS_ID_TOKEN_REQUEST_URL: '', ACTIONS_ID_TOKEN_REQUEST_TOKEN: '' }) }, /no OIDC token .* and no fallback secret/],
    ['federation refused, no secret', { token: () => Response.json({ error: 'invalid_client', error_codes: [700213] }, { status: 400 }) }, /federated exchange refused and no fallback secret \(invalid_client, AADSTS700213\)/],
    ['unlinked', { api: { [`GET ${APP}`]: new Response('{}', { status: 403 }) } }, /link the Entra app in Partner Center/],
  ];
  for (const [what, { env, token, api = {} }, reason] of cases) {
    const { fetch, store } = mockStore(api, token ? { token } : {});
    const { result, visible, summary } = await runSubmit({ env, fetch });
    assert.equal(result, 0, what);
    const notice = visible.find((l) => l.startsWith('::notice title=Microsoft Store::Store submission skipped: '));
    assert.ok(notice && reason.test(notice), `${what}: ${visible.join(' | ')}`);
    assert.ok(summary.some((l) => reason.test(l)), `${what}: summary`);
    assert.ok(!store().some((r) => r.startsWith('POST') || r.startsWith('PUT') || r.startsWith('DELETE')), `${what}: no submission request`);
    assertNoLeak(visible, summary);
  }
  // Not listed: not one request, not even the token.
  const { fetch, calls } = mockStore({});
  await runSubmit({ env: envFor({ STORE_LISTED: 'false' }), fetch });
  assert.equal(calls.length, 0);
  // The function's own result names the skip.
  const direct = await capture((sink) => submit({ env: envFor({ STORE_LISTED: 'false' }), msix: msixFile(), fetch, sleep: noSleep().sleep, identity: IDENTITY, readNotes, out: sink }));
  assert.deepEqual(direct.result, { status: 'skipped', reason: 'not listed yet' });
});

test('submits_and_commits', async () => {
  const { fetch, calls, store } = mockStore(happyApi());
  const { slept, sleep } = noSleep();
  const msix = msixFile();
  const got = await capture((sink) => submit({ env: envFor(), msix, fetch, sleep, identity: IDENTITY, readNotes, out: sink }));
  assert.equal(got.error, undefined, got.error?.stack);
  assert.deepEqual(got.result, { status: 'submitted', reason: 'PreProcessing' });
  assert.deepEqual(store(), [
    `GET ${APP}`, // appReadable
    `GET ${APP}`,
    `POST ${APP}/submissions`,
    `PUT ${APP}/submissions/${SUBMISSION}`,
    `POST ${APP}/submissions/${SUBMISSION}/commit`,
    `GET ${APP}/submissions/${SUBMISSION}/status`,
    `GET ${APP}/submissions/${SUBMISSION}/status`,
    `GET ${APP}/submissions/${SUBMISSION}/status`,
  ]);
  // Bearer token from storeToken (the federated one) on every Store request.
  for (const call of calls.filter((c) => c.url.origin === STORE_API)) assert.equal(call.headers.Authorization, `Bearer ${ACCESS}`);
  // The update keeps the clone (listing, pricing) and replaces only the packages and the release notes.
  const put = calls.find((c) => c.method === 'PUT' && c.url.origin === STORE_API);
  const body = JSON.parse(put.body);
  const { applicationPackages, listings, ...rest } = body;
  const { applicationPackages: _old, listings: oldListings, ...clonedRest } = cloned();
  assert.deepEqual(rest, clonedRest);
  assert.deepEqual(listings, { 'en-us': { baseListing: { ...oldListings['en-us'].baseListing, releaseNotes: NOTES_TEXT } } });
  assert.deepEqual(applicationPackages, [
    { ...cloned().applicationPackages[0], fileStatus: 'PendingDelete' },
    { fileName: MSIX_NAME, fileStatus: 'PendingUpload' },
  ]);
  // The zip with that one file goes to the SAS URL as a block blob, after the PUT and before the commit.
  const blob = calls.find((c) => c.url.origin === new URL(SAS).origin);
  assert.equal(blob.method, 'PUT');
  assert.equal(blob.url.href, SAS);
  assert.equal(blob.headers['x-ms-blob-type'], 'BlockBlob');
  assert.ok(!('Authorization' in blob.headers), 'the Store token never goes to the blob');
  assert.deepEqual(Buffer.from(blob.body), zipOne(MSIX_NAME, MSIX_BYTES));
  const order = calls.map((c) => (c.url.origin === STORE_API ? `${c.method} ${c.url.pathname.split('/').at(-1)}` : c.url.origin === new URL(SAS).origin ? 'blob' : 'auth'));
  assert.ok(order.indexOf(`PUT ${SUBMISSION}`) < order.indexOf('blob') && order.indexOf('blob') < order.indexOf('POST commit'), order.join(','));
  // Polled until it left CommitStarted, with the interval between polls.
  assert.deepEqual(slept, [POLL_INTERVAL_MS, POLL_INTERVAL_MS, POLL_INTERVAL_MS]);
  const notice = got.visible.find((l) => l.startsWith('::notice title=Microsoft Store::'));
  assert.match(notice, /submitted .*2\.0\.40\.0.*PreProcessing/);
  assertNoLeak(got.visible);
  // Every sensitive value it learnt was masked before anything else touched it.
  for (const value of [TENANT, CLIENT, PRODUCT, ACCESS, SUBMISSION, SAS]) assert.ok(got.lines.includes(`::add-mask::${value}`), `masked ${value}`);
});

test('the seller id is a summary line only, never a blocker', async () => {
  const { fetch } = mockStore(happyApi());
  const { result, summary, visible } = await runSubmit({ env: envFor({ MS_STORE_SELLER_ID: '' }), fetch });
  assert.equal(result, 0);
  assert.ok(summary.some((l) => /MS_STORE_SELLER_ID is not set/.test(l)));
  assert.ok(summary.some((l) => /submitted/.test(l)));
  assert.ok(!visible.some((l) => /SELLER/.test(l) && l.startsWith('::warning')));
  const withSeller = await runSubmit({ fetch: mockStore(happyApi()).fetch });
  assert.ok(!withSeller.summary.some((l) => /MS_STORE_SELLER_ID/.test(l)));
});

test('pending_certification_skips_with_warning', async () => {
  for (const status of ['Certification', 'PreProcessing', 'CommitStarted', 'Publishing']) {
    const { fetch, store } = mockStore({
      [`GET ${APP}`]: () => Response.json({ id: PRODUCT, pendingApplicationSubmission: { id: PENDING, resourceLocation: `applications/${PRODUCT}/submissions/${PENDING}` } }),
      [`GET ${APP}/submissions/${PENDING}`]: () => Response.json({ id: PENDING, status }),
    });
    const { result, visible, summary } = await runSubmit({ fetch });
    assert.equal(result, 0, status);
    assert.ok(visible.some((l) => l.startsWith('::warning title=Microsoft Store::Store submission skipped: a previous submission is still in progress') && l.includes(status)), visible.join(' | '));
    assert.ok(summary.some((l) => /still in progress/.test(l)));
    assert.ok(!store().some((r) => !r.startsWith('GET')), `${status}: no POST, PUT or DELETE`);
    assertNoLeak(visible, summary);
  }
});

test('stale_pending_commit_is_deleted_first', async () => {
  const { fetch, store } = mockStore(happyApi({
    [`GET ${APP}`]: () => Response.json({ id: PRODUCT, pendingApplicationSubmission: { id: PENDING } }),
    [`GET ${APP}/submissions/${PENDING}`]: () => Response.json({ id: PENDING, status: 'PendingCommit' }),
    [`DELETE ${APP}/submissions/${PENDING}`]: () => new Response(null, { status: 204 }),
  }));
  const { result, visible } = await runSubmit({ fetch });
  assert.equal(result, 0, visible.join(' | '));
  const requests = store();
  assert.ok(requests.indexOf(`DELETE ${APP}/submissions/${PENDING}`) >= 0);
  assert.ok(requests.indexOf(`DELETE ${APP}/submissions/${PENDING}`) < requests.indexOf(`POST ${APP}/submissions`));
  assert.ok(requests.includes(`POST ${APP}/submissions/${SUBMISSION}/commit`));
  assertNoLeak(visible);
  // A refused DELETE fails the job and submits nothing.
  const refused = mockStore(happyApi({
    [`GET ${APP}`]: () => Response.json({ id: PRODUCT, pendingApplicationSubmission: { id: PENDING } }),
    [`GET ${APP}/submissions/${PENDING}`]: () => Response.json({ id: PENDING, status: 'PendingCommit' }),
    [`DELETE ${APP}/submissions/${PENDING}`]: () => Response.json({ code: 'InvalidState' }, { status: 409 }),
  }));
  const failed = await runSubmit({ fetch: refused.fetch });
  assert.equal(failed.result, 1);
  assert.ok(!refused.store().includes(`POST ${APP}/submissions`));
  assert.ok(failed.visible.some((l) => /^::error title=Microsoft Store::.*delete the stale submission.*409.*InvalidState/.test(l)), failed.visible.join(' | '));
});

test('commit_failed_exits_1_with_status_details_but_no_ids', async () => {
  const { fetch } = mockStore(happyApi({
    [`GET ${APP}/submissions/${SUBMISSION}/status`]: () => Response.json({
      status: 'CommitFailed',
      statusDetails: { errors: [{ code: 'InvalidParameterValue', details: `package ${SUBMISSION} at ${SAS} is bad` }, { code: 'PackageValidationFailed', details: 'x' }], warnings: [] },
    }),
  }));
  const { result, visible, summary } = await runSubmit({ fetch });
  assert.equal(result, 1);
  const error = visible.find((l) => l.startsWith('::error title=Microsoft Store::'));
  assert.match(error, /commit failed/);
  assert.match(error, /CommitFailed/);
  assert.match(error, /InvalidParameterValue/);
  assert.match(error, /PackageValidationFailed/);
  assertNoLeak(visible, summary);
  // A commit that never leaves CommitStarted within the poll limit is a red job, not an endless one.
  const stuck = mockStore(happyApi({ [`GET ${APP}/submissions/${SUBMISSION}/status`]: () => Response.json({ status: 'CommitStarted' }) }));
  const { slept, sleep } = noSleep();
  const timedOut = await runSubmit({ fetch: stuck.fetch, sleep, pollLimit: 4 });
  assert.equal(timedOut.result, 1);
  assert.equal(slept.length, 4);
  assert.ok(timedOut.visible.some((l) => /^::error title=Microsoft Store::.*did not finish committing within 2 minutes \(last status CommitStarted\)/.test(l)), timedOut.visible.join(' | '));
  assert.ok(POLL_LIMIT * POLL_INTERVAL_MS <= 40 * 60_000, 'the default polling fits the job timeout');
  // A refused commit, an upload the blob refuses, a refused update: each a red job naming the check.
  for (const [over, blob, needle] of [
    [{ [`POST ${APP}/submissions/${SUBMISSION}/commit`]: () => Response.json({ code: 'InvalidState' }, { status: 409 }) }, undefined, /commit the submission.*409/],
    [{ [`POST ${APP}/submissions/${SUBMISSION}/commit`]: () => Response.json({ status: 'CommitFailed' }) }, undefined, /commit the submission.*CommitFailed/],
    [{}, () => new Response('<Error>AuthenticationFailed</Error>', { status: 403 }), /package upload failed \(status 403\)/],
    [{ [`PUT ${APP}/submissions/${SUBMISSION}`]: () => Response.json({ code: 'InvalidParameterValue', message: `bad ${SUBMISSION}` }, { status: 400 }) }, undefined, /update the submission.*400.*InvalidParameterValue/],
  ]) {
    const mock = mockStore(happyApi(over), blob ? { blob } : {});
    const out = await runSubmit({ fetch: mock.fetch });
    assert.equal(out.result, 1, String(needle));
    assert.ok(out.visible.some((l) => l.startsWith('::error title=Microsoft Store::') && needle.test(l)), `${needle}: ${out.visible.join(' | ')}`);
    assertNoLeak(out.visible, out.summary);
  }
});

test('responses_are_shape_checked', async () => {
  const cases = [
    [{ [`POST ${APP}/submissions`]: () => new Response('<html>not json</html>', { status: 201 }) }, /create the submission.*JSON/],
    [{ [`POST ${APP}/submissions`]: () => Response.json(cloned({ fileUploadUrl: undefined }), { status: 201 }) }, /fileUploadUrl/],
    [{ [`POST ${APP}/submissions`]: () => Response.json(cloned({ fileUploadUrl: 'http://productingestionbin1.blob.core.windows.net/x?sig=SENSITIVESIG' }), { status: 201 }) }, /fileUploadUrl/],
    [{ [`POST ${APP}/submissions`]: () => Response.json(cloned({ fileUploadUrl: 'https://evil.example/x?sig=SENSITIVESIG' }), { status: 201 }) }, /fileUploadUrl/],
    [{ [`POST ${APP}/submissions`]: () => Response.json(cloned({ id: '../../x' }), { status: 201 }) }, /submission id/],
    [{ [`POST ${APP}/submissions`]: () => Response.json(cloned({ applicationPackages: 'x' }), { status: 201 }) }, /applicationPackages/],
    [{ [`POST ${APP}/submissions`]: () => Response.json([], { status: 201 }) }, /create the submission.*JSON/],
    [{ [`GET ${APP}`]: () => new Response('nope', { status: 200 }) }, /read the application.*JSON/],
    [{ [`GET ${APP}`]: () => Response.json({ pendingApplicationSubmission: { id: 7 } }) }, /submission id/],
    [{ [`GET ${APP}/submissions/${SUBMISSION}/status`]: () => Response.json({ status: 'Commit Started; rm -rf' }) }, /status/],
    [{ [`GET ${APP}/submissions/${SUBMISSION}/status`]: () => new Response('x') }, /submission status.*JSON/],
  ];
  for (const [over, needle] of cases) {
    const mock = mockStore(happyApi(over));
    const out = await runSubmit({ fetch: mock.fetch });
    assert.equal(out.result, 1, String(needle));
    assert.ok(out.visible.some((l) => l.startsWith('::error title=Microsoft Store::') && needle.test(l)), `${needle}: ${out.visible.join(' | ')}`);
    assertNoLeak(out.visible, out.summary);
  }
});

test('the package is this release\'s MSIX at a Store version above every package the Store has', async () => {
  // Another file name, an empty file, a version the Store mapping refuses: refused before any request.
  for (const [opts, needle] of [
    [{ msix: msixFile('dilla-0.2.0-alpha.39-win-x64.msix') }, /not this release's package/],
    [{ msix: msixFile(MSIX_NAME, Buffer.alloc(0)) }, /size/],
    [{ env: envFor({ VERSION: '0.0.0-alpha.0' }), msix: msixFile('dilla-0.0.0-alpha.0-win-x64.msix') }, /Store version/],
    [{ env: envFor({ MS_STORE_PRODUCT_ID: '9ZZZZZZZZZZZ' }) }, /does not match store-identity\.json/],
  ]) {
    const mock = mockStore(happyApi());
    const out = await runSubmit({ fetch: mock.fetch, ...opts });
    assert.equal(out.result, 1, String(needle));
    assert.ok(out.visible.some((l) => l.startsWith('::error title=Microsoft Store::') && needle.test(l)), `${needle}: ${out.visible.join(' | ')}`);
    assert.deepEqual(mock.store().filter((r) => !r.startsWith('GET')), []);
  }
  // The Store already holds this Store version (or a higher one): the update is never sent.
  for (const version of ['2.0.40.0', '2.0.41.0', '3.0.0.0']) {
    const mock = mockStore(happyApi({ [`POST ${APP}/submissions`]: () => Response.json(cloned({ applicationPackages: [{ fileName: 'x.msix', fileStatus: 'Uploaded', version }] }), { status: 201 }) }));
    const out = await runSubmit({ fetch: mock.fetch });
    assert.equal(out.result, 1, version);
    assert.ok(out.visible.some((l) => /already has a package at or above 2\.0\.40\.0/.test(l)), out.visible.join(' | '));
    assert.ok(!mock.store().some((r) => r.startsWith('PUT')));
    // The refused draft is deleted, so it never blocks the next release as a pending submission.
    assert.equal(mock.store().at(-1), `DELETE ${APP}/submissions/${SUBMISSION}`);
    assertNoLeak(out.visible, out.summary);
  }
});

test('a submission that fails before its commit deletes its draft, and a refused delete keeps the first error', async () => {
  const update400 = { [`PUT ${APP}/submissions/${SUBMISSION}`]: () => Response.json({ code: 'InvalidParameterValue' }, { status: 400 }) };
  for (const [over, blob, needle] of [
    [update400, undefined, /update the submission.*400/],
    [{}, () => new Response(null, { status: 403 }), /package upload failed \(status 403\)/],
  ]) {
    const mock = mockStore(happyApi({ ...over, [`DELETE ${APP}/submissions/${SUBMISSION}`]: () => new Response(null, { status: 204 }) }), blob ? { blob } : {});
    const out = await runSubmit({ fetch: mock.fetch });
    assert.equal(out.result, 1, String(needle));
    assert.ok(out.visible.some((l) => l.startsWith('::error title=Microsoft Store::') && needle.test(l)), `${needle}: ${out.visible.join(' | ')}`);
    assert.equal(mock.store().at(-1), `DELETE ${APP}/submissions/${SUBMISSION}`);
    assert.ok(!mock.store().includes(`POST ${APP}/submissions/${SUBMISSION}/commit`));
    assertNoLeak(out.visible, out.summary);
  }
  // The delete itself refused (409) or unreachable: the job still names the first failure.
  for (const del of [() => Response.json({ code: 'InvalidState' }, { status: 409 }), () => { throw new Error('network'); }]) {
    const mock = mockStore(happyApi({ ...update400, [`DELETE ${APP}/submissions/${SUBMISSION}`]: del }));
    const out = await runSubmit({ fetch: mock.fetch });
    assert.equal(out.result, 1);
    assert.ok(out.visible.some((l) => l.startsWith('::error title=Microsoft Store::') && /update the submission.*400/.test(l)), out.visible.join(' | '));
    assertNoLeak(out.visible, out.summary);
  }
  // A failed commit leaves the submission alone: it may already be committing.
  const commit409 = mockStore(happyApi({ [`POST ${APP}/submissions/${SUBMISSION}/commit`]: () => Response.json({ code: 'InvalidState' }, { status: 409 }) }));
  assert.equal((await runSubmit({ fetch: commit409.fetch })).result, 1);
  assert.ok(!commit409.store().includes(`DELETE ${APP}/submissions/${SUBMISSION}`));
});

test('zipOne writes a valid stored zip of the one file', () => {
  const zip = zipOne(MSIX_NAME, MSIX_BYTES);
  assert.equal(zip.readUInt32LE(0), 0x04034b50);
  assert.equal(zip.readUInt16LE(8), 0, 'stored, the MSIX is already compressed');
  assert.equal(zip.readUInt32LE(14), crc32(MSIX_BYTES));
  assert.equal(zip.readUInt32LE(18), MSIX_BYTES.length);
  assert.equal(zip.toString('latin1', 30, 30 + MSIX_NAME.length), MSIX_NAME);
  assert.deepEqual(zip.subarray(30 + MSIX_NAME.length, 30 + MSIX_NAME.length + MSIX_BYTES.length), MSIX_BYTES);
  assert.equal(zip.readUInt32LE(zip.length - 22), 0x06054b50);
  // unzip agrees, when it is installed.
  const dir = mkdtempSync(join(tmpdir(), 'msstore-zip-'));
  temps.push(dir);
  writeFileSync(join(dir, 'p.zip'), zip);
  const listing = spawnSync('unzip', ['-l', join(dir, 'p.zip')], { encoding: 'utf8' });
  if (!listing.error) {
    assert.equal(listing.status, 0, listing.stderr);
    assert.match(listing.stdout, new RegExp(MSIX_NAME.replaceAll('.', '\\.')));
    const tested = spawnSync('unzip', ['-t', join(dir, 'p.zip')], { encoding: 'utf8' });
    assert.equal(tested.status, 0, tested.stdout);
  }
});

test('the CLI exits 0 on a skip, 1 on a failure, 2 on bad usage, and names no value', () => {
  const env = { PATH: process.env.PATH, STORE_LISTED: 'false', VERSION };
  const skipped = spawnSync(process.execPath, [SCRIPT, '--msix', msixFile()], { env, encoding: 'utf8' });
  assert.equal(skipped.status, 0, skipped.stderr);
  assert.match(skipped.stdout, /::notice title=Microsoft Store::Store submission skipped: not listed yet/);
  const failed = spawnSync(process.execPath, [SCRIPT, '--msix', msixFile()], { env: { ...env, STORE_LISTED: 'true', MS_STORE_PRODUCT_ID: '9ZZZZZZZZZZZ' }, encoding: 'utf8' });
  assert.equal(failed.status, 1);
  assert.match(failed.stderr, /::error title=Microsoft Store::MS_STORE_PRODUCT_ID does not match/);
  assert.ok(!failed.stderr.includes('9ZZZZZZZZZZZ') && !failed.stdout.replace(/^::add-mask::.*$/gm, '').includes('9ZZZZZZZZZZZ'));
  for (const args of [[], ['--msix'], ['--msi', 'x'], ['--msix', 'a', '--msix', 'b']]) {
    assert.equal(spawnSync(process.execPath, [SCRIPT, ...args], { env, encoding: 'utf8' }).status, 2, args.join(' '));
  }
});

test('after the commit, PendingCommit and None keep polling; only past-commit statuses count as submitted', async () => {
  // PendingCommit and None (Microsoft's documented statuses for a not-yet-committed submission) poll on to the bound.
  for (const status of ['PendingCommit', 'None']) {
    const mock = mockStore(happyApi({ [`GET ${APP}/submissions/${SUBMISSION}/status`]: () => Response.json({ status }) }));
    const { slept, sleep } = noSleep();
    const out = await runSubmit({ fetch: mock.fetch, sleep, pollLimit: 3 });
    assert.equal(out.result, 1, status);
    assert.equal(slept.length, 3, status);
    assert.ok(out.visible.some((l) => new RegExp(`did not finish committing .*last status ${status}`).test(l)), out.visible.join(' | '));
    assert.ok(!out.visible.some((l) => /submitted the MSIX/.test(l)));
  }
  // They are not terminal: a later past-commit status still submits.
  let polls = 0;
  const later = mockStore(happyApi({ [`GET ${APP}/submissions/${SUBMISSION}/status`]: () => Response.json({ status: ['None', 'PendingCommit', 'CommitStarted', 'Certification'][polls++] }) }));
  const ok = await runSubmit({ fetch: later.fetch });
  assert.equal(ok.result, 0, ok.visible.join(' | '));
  assert.equal(polls, 4);
  // Every past-commit status submits; every failed status and an unknown one fail.
  for (const status of ['PreProcessing', 'Certification', 'PendingPublication', 'Publishing', 'Published', 'Release']) {
    const got = await capture((sink) => submit({ env: envFor(), msix: msixFile(), fetch: mockStore(happyApi({ [`GET ${APP}/submissions/${SUBMISSION}/status`]: () => Response.json({ status }) })).fetch, sleep: noSleep().sleep, identity: IDENTITY, readNotes, out: sink }));
    assert.deepEqual(got.result, { status: 'submitted', reason: status }, status);
  }
  for (const [status, needle] of [['CommitFailed', /commit failed/], ['PreProcessingFailed', /commit failed/], ['CertificationFailed', /commit failed/], ['Canceled', /commit failed/], ['SomethingNew', /unknown status SomethingNew/]]) {
    const out = await runSubmit({ fetch: mockStore(happyApi({ [`GET ${APP}/submissions/${SUBMISSION}/status`]: () => Response.json({ status }) })).fetch });
    assert.equal(out.result, 1, status);
    assert.ok(out.visible.some((l) => l.startsWith('::error title=Microsoft Store::') && needle.test(l)), `${status}: ${out.visible.join(' | ')}`);
  }
});

test('store-submit\'s job timeout exceeds the script\'s worst case with margin', () => {
  const workflow = readFileSync(new URL('../.github/workflows/desktop-sign.yml', import.meta.url), 'utf8');
  const job = workflow.slice(workflow.indexOf('\n  store-submit:\n'), workflow.indexOf('\n  feed:\n'));
  const minutes = Number(/\n {4}timeout-minutes: (\d+)\n/.exec(job)?.[1]);
  assert.ok(Number.isInteger(minutes), 'store-submit has a timeout-minutes');
  // Upload (20 min) plus every poll's sleep and request (60 x 1 min) plus the requests around them.
  assert.equal(WORST_CASE_MS, 86 * 60_000);
  assert.ok(minutes * 60_000 >= WORST_CASE_MS + 10 * 60_000, `timeout-minutes ${minutes} leaves under 10 minutes of margin over ${WORST_CASE_MS / 60_000}`);
});

const section = (body) => `# t\n\nWorks with server v0.5.0.\n\n## What's new\n\n${body}`;

test('the Store release notes are the What\'s new section as plain text', () => {
  assert.equal(storeReleaseNotes(NOTES), NOTES_TEXT);
  const markdown = [
    '\uFEFF# dilla desktop 1.0.0',
    '',
    'Works with server v0.5.0 (wire 10).',
    '',
    '## What\'s new  ',
    '<!-- internal: never in the listing -->',
    'A **bold** and __strong__ *start*, _too_: [a link](https://x.invalid/a_(b)), [ref][1], ![alt](y.png),',
    '<https://dilla.invalid>, `**literal**`, `<#id>`, snake_case_name, 2 * 3 * 4 and a \\*star\\*<br>.',
    '',
    '* one ~~gone~~',
    '  that wraps',
    '1. two',
    '   - nested',
    'Wire: 10',
    'Server: 1.0.0',
    '## Next',
    'not this',
  ].join('\r\n');
  assert.equal(storeReleaseNotes(markdown), [
    'A bold and strong start, too: a link, ref, alt, https://dilla.invalid, **literal**, <#id>, snake_case_name, 2 * 3 * 4 and a *star*.',
    '\u2022 one gone that wraps',
    '\u2022 two',
    '\u2022 nested',
  ].join('\n'));
  // The section may be the last thing in the file.
  assert.equal(storeReleaseNotes(section('Faster.')), 'Faster.');
});

test('long release notes are cut at a sentence or item end within the Store limit', () => {
  assert.equal(STORE_NOTES_LIMIT, 1500);
  const sentence = `${'x'.repeat(98)}. `; // 100 characters each
  const cut = storeReleaseNotes(section(sentence.repeat(20)));
  assert.equal(cut, sentence.repeat(15).trimEnd());
  assert.ok(cut.length <= STORE_NOTES_LIMIT);
  const exact = `${'y'.repeat(1499)}.`;
  assert.equal(storeReleaseNotes(section(`${exact} And more.`)), exact);
  // Items without a full stop end at their line.
  const items = storeReleaseNotes(section(`- ${'z'.repeat(97)}\n`.repeat(20)));
  assert.equal(items, Array(15).fill(`\u2022 ${'z'.repeat(97)}`).join('\n'));
  // A version number's dots are no sentence end; no end within the limit is an error, never a cut word.
  assert.throws(() => storeReleaseNotes(section(`${'v0.5.0 '.repeat(300)}.`)), /no sentence ends within 1500 characters/);
});

test('notes without a What\'s new section are refused', () => {
  for (const markdown of ['', '# t\n\nOnly the compatibility line.\n\nWire: 10\n', '# t\n\n## Whats new\n\nx\n', '# t\n\n### What\'s new\n\nx\n', '<!--\n## What\'s new\n\nhidden\n-->\n']) {
    assert.throws(() => storeReleaseNotes(markdown), /no "## What's new" section/, JSON.stringify(markdown));
  }
  for (const body of ['', '\n## Calls\n\n- a\n', 'Wire: 10\n', '<!-- hidden -->\n', '- \n']) {
    assert.throws(() => storeReleaseNotes(section(body)), /section is empty/, JSON.stringify(body));
  }
  // Only paragraphs and lists: anything else is refused, never dropped in silence.
  for (const body of ['Text.\n\n| a |\n', '```\ncode\n```\n', '> quoted\n', 'Text.\n\n### More\n\n- a\n']) {
    assert.throws(() => storeReleaseNotes(section(body)), /only paragraphs and lists/, JSON.stringify(body));
  }
});

test('a What\'s new heading inside a fenced example is not the section', () => {
  const example = (fence) => `# t\n\nThe notes look like this:\n\n${fence}markdown\n## What's new\n\n- Only an example.\n${fence}\n\n`;
  for (const fence of ['```', '~~~', '````']) {
    // A sample before the real section: the real one is the listing's.
    assert.equal(storeReleaseNotes(`${example(fence)}## What's new\n\n- The real one.\n\nWire: 10\n`), '\u2022 The real one.', fence);
    // A sample and no real section: there is none.
    assert.throws(() => storeReleaseNotes(`${example(fence)}Wire: 10\n`), /no "## What's new" section/, fence);
  }
  // A fence is closed only by one of its kind and at least its length; one never closed runs to the end.
  for (const markdown of ['````\n```\n## What\'s new\n\nx\n````\n', '~~~\n```\n## What\'s new\n\nx\n~~~\n', '```\n## What\'s new\n\nx\n']) {
    assert.throws(() => storeReleaseNotes(markdown), /no "## What's new" section/, JSON.stringify(markdown));
  }
});

test('missing or empty release notes fail before any request', async () => {
  for (const [notes, needle] of [
    [async () => { throw Object.assign(new Error('/secret/path'), { code: 'ENOENT' }); }, /release notes \(docs\/releases\/desktop\/<version>\.md\) cannot be read/],
    [async () => '# title only\n', /no "## What's new" section/],
    [async () => '## What\'s new\n', /section is empty/],
  ]) {
    const mock = mockStore(happyApi());
    const out = await runSubmit({ fetch: mock.fetch, notes });
    assert.equal(out.result, 1, String(needle));
    assert.ok(out.visible.some((l) => l.startsWith('::error title=Microsoft Store::') && needle.test(l)), `${needle}: ${out.visible.join(' | ')}`);
    assert.equal(mock.calls.length, 0);
  }
  // By default the notes are this version's file in the repo; a version without one fails.
  const version = '0.9.9-alpha.1';
  const mock = mockStore(happyApi());
  const got = await capture((sink) => submit({ env: envFor({ VERSION: version }), msix: msixFile(`dilla-${version}-win-x64.msix`), fetch: mock.fetch, sleep: noSleep().sleep, identity: IDENTITY, out: sink }));
  assert.match(got.error?.message ?? '', /cannot be read/);
  assert.equal(mock.calls.length, 0);
});

test('every listing language gets the release notes', async () => {
  const listings = {
    'en-us': { baseListing: { title: 'Dilla', releaseNotes: 'old' }, platformOverrides: { Windows80: { releaseNotes: 'old' }, Unknown: { description: 'kept' } } },
    'sv-se': { baseListing: { title: 'Dilla' } },
  };
  const mock = mockStore(happyApi({ [`POST ${APP}/submissions`]: () => Response.json(cloned({ listings }), { status: 201 }) }));
  const out = await runSubmit({ fetch: mock.fetch });
  assert.equal(out.result, 0, out.visible.join(' | '));
  const body = JSON.parse(mock.calls.find((c) => c.method === 'PUT' && c.url.origin === STORE_API).body);
  assert.deepEqual(body.listings, {
    'en-us': { baseListing: { title: 'Dilla', releaseNotes: NOTES_TEXT }, platformOverrides: { Windows80: { releaseNotes: NOTES_TEXT }, Unknown: { description: 'kept' } } },
    'sv-se': { baseListing: { title: 'Dilla', releaseNotes: NOTES_TEXT } },
  });
  // A submission without a listing to write into is refused and its draft deleted: never committed with stale text.
  for (const bad of [undefined, {}, [], { 'en-us': {} }, { 'en-us': { baseListing: 'x' } }]) {
    const refused = mockStore(happyApi({ [`POST ${APP}/submissions`]: () => Response.json(cloned({ listings: bad }), { status: 201 }) }));
    const failed = await runSubmit({ fetch: refused.fetch });
    assert.equal(failed.result, 1, JSON.stringify(bad));
    assert.ok(failed.visible.some((l) => l.startsWith('::error title=Microsoft Store::') && /listings/.test(l)), failed.visible.join(' | '));
    assert.equal(refused.store().at(-1), `DELETE ${APP}/submissions/${SUBMISSION}`);
    assert.ok(!refused.store().some((r) => r.startsWith('PUT')));
  }
});
