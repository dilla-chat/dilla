import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { appReadable, AUDIENCE, readIdentity, runCheck, SCOPE, STORE_API, storeGet, storeToken } from './msstore-auth.mjs';

const SCRIPT = fileURLToPath(new URL('./msstore-auth.mjs', import.meta.url));
const REPO_ROOT = join(dirname(SCRIPT), '..');

// Mocked values: none of them may ever reach stdout or stderr outside a `::add-mask::` command (which the runner
// swallows before the log is written).
const TENANT = '0b1c2d3e-4f50-4617-8293-a4b5c6d7e8f9';
const CLIENT = '9f8e7d6c-5b4a-4392-8170-6e5d4c3b2a19';
const PRODUCT = '9MVL8G660SP7';
const OIDC_URL = 'https://pipelines.example.invalid/idtoken?api-version=2.0';
const OIDC_REQUEST_TOKEN = 'oidc-request-bearer-SENSITIVE';
const ASSERTION = 'eyJhbGciOi.github-oidc-assertion.SENSITIVE';
const ACCESS = 'eyJ0eXAi.store-access-token.SENSITIVE';
const SECRET = 'client-secret-value-SENSITIVE';
const SENSITIVE = [TENANT, CLIENT, PRODUCT, OIDC_REQUEST_TOKEN, ASSERTION, ACCESS, SECRET];
const IDENTITY = { productId: PRODUCT };

const envFor = (over = {}) => ({
  MS_STORE_TENANT_ID: TENANT,
  MS_STORE_CLIENT_ID: CLIENT,
  MS_STORE_PRODUCT_ID: PRODUCT,
  MS_STORE_CLIENT_SECRET: '',
  ACTIONS_ID_TOKEN_REQUEST_URL: OIDC_URL,
  ACTIONS_ID_TOKEN_REQUEST_TOKEN: OIDC_REQUEST_TOKEN,
  ...over,
});

const refused = (code = 'AADSTS700213') => Response.json({ error: 'invalid_client', error_description: `${code}: No matching federated identity record found for presented assertion subject. Trace ID: x`, error_codes: [Number(code.slice(6))] }, { status: 400 });

/**
 * A mocked fetch: `routes` answers by kind ("oidc", "token", "api"); each call is recorded with its parsed form.
 */
function mockFetch(routes) {
  const calls = [];
  const fetch = async (input, init = {}) => {
    const url = new URL(String(input));
    const kind = url.origin === new URL(OIDC_URL).origin ? 'oidc' : url.origin === 'https://login.microsoftonline.com' ? 'token' : url.origin === STORE_API ? 'api' : 'other';
    const form = typeof init.body === 'string' ? Object.fromEntries(new URLSearchParams(init.body)) : undefined;
    const call = { kind, url, method: init.method ?? 'GET', headers: { ...init.headers }, form };
    calls.push(call);
    const route = routes[kind];
    if (!route) throw new Error(`unexpected ${kind} request`);
    return typeof route === 'function' ? route(call, calls) : route.clone();
  };
  return { fetch, calls };
}

const oidcOk = () => Response.json({ value: ASSERTION });
const tokenOk = () => Response.json({ token_type: 'Bearer', expires_in: 3599, access_token: ACCESS });

/** Runs the CLI's logic and captures every byte it writes, including anything that slips past the injected sinks. */
async function capture(fn) {
  const chunks = [];
  const orig = { out: process.stdout.write, err: process.stderr.write, log: console.log, error: console.error, warn: console.warn };
  const sink = (chunk) => { chunks.push(String(chunk)); return true; };
  process.stdout.write = sink; process.stderr.write = sink;
  console.log = (...a) => chunks.push(a.join(' ')); console.error = console.log; console.warn = console.log;
  let result, error;
  try { result = await fn(sink); } catch (e) { error = e; } finally {
    Object.assign(process.stdout, { write: orig.out }); Object.assign(process.stderr, { write: orig.err });
    Object.assign(console, { log: orig.log, error: orig.error, warn: orig.warn });
  }
  return { result, error, text: chunks.join(''), lines: chunks.join('').split('\n').filter(Boolean) };
}
const check = (env, fetch, identity = IDENTITY) => capture((sink) => runCheck({ env, fetch, identity, out: { stdout: sink, stderr: sink } }));
/** The visible lines: the runner removes `::add-mask::` commands from the log. */
const visible = (lines) => lines.filter((l) => !l.startsWith('::add-mask::'));

test('missing_var_skips_with_notice (storeToken), and fails the check', async () => {
  for (const name of ['MS_STORE_TENANT_ID', 'MS_STORE_CLIENT_ID', 'MS_STORE_PRODUCT_ID']) {
    const { fetch, calls } = mockFetch({});
    const { result, lines } = await check(envFor({ [name]: '' }), fetch);
    assert.equal(result, 1, name);
    assert.equal(calls.length, 0, `${name}: no request`);
    assert.deepEqual(visible(lines).length, 1, name);
    assert.equal(visible(lines)[0], `::error title=Store auth check::auth not proven: ${name} is not set`);
  }
  // storeToken alone refuses too, without a request.
  const { fetch, calls } = mockFetch({});
  assert.deepEqual(await storeToken({ env: envFor({ MS_STORE_TENANT_ID: '' }), fetch, out: () => {} }), { skip: 'MS_STORE_TENANT_ID is not set' });
  assert.equal(calls.length, 0);
});

test('federated_exchange_shape', async () => {
  const { fetch, calls } = mockFetch({ oidc: oidcOk, token: tokenOk });
  const masked = [];
  const got = await storeToken({ env: envFor({ MS_STORE_CLIENT_SECRET: SECRET }), fetch, out: (l) => masked.push(l) });
  assert.deepEqual(got, { token: ACCESS, via: 'federated' });
  assert.equal(calls.length, 2);
  const [oidc, token] = calls;
  assert.equal(oidc.method, 'GET');
  assert.equal(oidc.url.searchParams.get('audience'), AUDIENCE);
  assert.equal(AUDIENCE, 'api://AzureADTokenExchange');
  assert.equal(oidc.url.searchParams.get('api-version'), '2.0', 'the request URL keeps its own query');
  assert.equal(oidc.headers.Authorization, `bearer ${OIDC_REQUEST_TOKEN}`);
  assert.equal(token.method, 'POST');
  assert.equal(token.url.href, `https://login.microsoftonline.com/${TENANT}/oauth2/v2.0/token`);
  assert.equal(token.headers['Content-Type'], 'application/x-www-form-urlencoded');
  assert.deepEqual(token.form, {
    client_id: CLIENT,
    scope: 'https://manage.devcenter.microsoft.com/.default',
    grant_type: 'client_credentials',
    client_assertion_type: 'urn:ietf:params:oauth:client-assertion-type:jwt-bearer',
    client_assertion: ASSERTION,
  });
  assert.equal(SCOPE, 'https://manage.devcenter.microsoft.com/.default');
  assert.ok(!('client_secret' in token.form), 'no client_secret on the federated path, even with a secret set');
  // Both credentials are masked, the access token before it is returned.
  assert.ok(masked.includes(`::add-mask::${ASSERTION}`));
  assert.ok(masked.includes(`::add-mask::${ACCESS}`));
});

test('refused_federation_falls_back_to_secret', async () => {
  for (const reply of [() => refused('AADSTS700213'), () => refused('AADSTS70021'), () => Response.json({ error: 'invalid_client' }, { status: 401 })]) {
    const { fetch, calls } = mockFetch({ oidc: oidcOk, token: (_call, all) => (all.filter((c) => c.kind === 'token').length === 1 ? reply() : tokenOk()) });
    const masked = [];
    const got = await storeToken({ env: envFor({ MS_STORE_CLIENT_SECRET: SECRET }), fetch, out: (l) => masked.push(l) });
    assert.deepEqual(got, { token: ACCESS, via: 'secret' });
    const posts = calls.filter((c) => c.kind === 'token');
    assert.equal(posts.length, 2);
    assert.deepEqual(posts[1].form, { client_id: CLIENT, scope: SCOPE, grant_type: 'client_credentials', client_secret: SECRET });
    assert.equal(posts[1].url.href, `https://login.microsoftonline.com/${TENANT}/oauth2/v2.0/token`);
    assert.ok(masked.includes(`::add-mask::${ACCESS}`));
  }
});

test('refused_federation_without_secret_skips', async () => {
  for (const secret of ['', undefined, '   ']) {
    const { fetch, calls } = mockFetch({ oidc: oidcOk, token: () => refused() });
    const got = await storeToken({ env: envFor({ MS_STORE_CLIENT_SECRET: secret }), fetch, out: () => {} });
    assert.deepEqual(got, { skip: 'federated exchange refused and no fallback secret', detail: 'invalid_client, AADSTS700213' });
    assert.equal(calls.filter((c) => c.kind === 'token').length, 1);
  }
  const { fetch } = mockFetch({ oidc: oidcOk, token: () => refused() });
  const { result, lines } = await check(envFor(), fetch);
  assert.equal(result, 1, 'the proof fails when federation is refused and no secret exists');
  assert.deepEqual(visible(lines), ['::error title=Store auth check::auth not proven: federated exchange refused and no fallback secret (invalid_client, AADSTS700213)']);
});

test('no OIDC token in the job: the secret is the fallback, else a skip', async () => {
  const noOidc = { ACTIONS_ID_TOKEN_REQUEST_URL: '', ACTIONS_ID_TOKEN_REQUEST_TOKEN: '' };
  let m = mockFetch({ token: tokenOk });
  assert.deepEqual(await storeToken({ env: envFor({ ...noOidc, MS_STORE_CLIENT_SECRET: SECRET }), fetch: m.fetch, out: () => {} }), { token: ACCESS, via: 'secret' });
  assert.deepEqual(m.calls.map((c) => c.kind), ['token']);
  m = mockFetch({});
  assert.deepEqual(await storeToken({ env: envFor(noOidc), fetch: m.fetch, out: () => {} }), { skip: 'no OIDC token (id-token: write) and no fallback secret' });
  assert.equal(m.calls.length, 0);
  // GitHub refusing the OIDC request (4xx) counts as unavailable too.
  m = mockFetch({ oidc: () => new Response('denied', { status: 403 }), token: tokenOk });
  assert.deepEqual(await storeToken({ env: envFor({ MS_STORE_CLIENT_SECRET: SECRET }), fetch: m.fetch, out: () => {} }), { token: ACCESS, via: 'secret' });
  // The check fails on that skip.
  m = mockFetch({});
  const { result, lines } = await check(envFor(noOidc), m.fetch);
  assert.equal(result, 1);
  assert.deepEqual(visible(lines), ['::error title=Store auth check::auth not proven: no OIDC token (id-token: write) and no fallback secret']);
});

test('network errors and 5xx answers throw named failures without a value', async () => {
  const cases = [
    [{ oidc: () => new Response('x', { status: 503 }) }, /^OIDC token request failed \(status 503\)$/],
    [{ oidc: () => { throw new TypeError(`fetch failed ${OIDC_URL}`); } }, /^OIDC token request failed \(network error\)$/],
    [{ oidc: oidcOk, token: () => new Response(`upstream ${TENANT}`, { status: 502 }) }, /^token endpoint failed \(status 502\)$/],
    [{ oidc: oidcOk, token: () => { throw Object.assign(new TypeError('fetch failed'), { cause: { code: 'ENOTFOUND' } }); } }, /^token endpoint failed \(network error ENOTFOUND\)$/],
    // A 4xx that is not a refusal of the client is a broken request, not a fallback case.
    [{ oidc: oidcOk, token: () => Response.json({ error: 'invalid_request' }, { status: 400 }) }, /^token endpoint rejected the request \(status 400, invalid_request\)$/],
    // A 200 without an access token.
    [{ oidc: oidcOk, token: () => Response.json({ nope: CLIENT }) }, /^token endpoint answered without an access token$/],
    [{ oidc: () => Response.json({ nope: 1 }) }, /^OIDC token request answered without a token$/],
    [{ oidc: () => { throw new DOMException('The operation was aborted due to timeout', 'TimeoutError'); } }, /^OIDC token request failed \(network error timeout\)$/],
  ];
  for (const [routes, message] of cases) {
    const { fetch } = mockFetch(routes);
    await assert.rejects(storeToken({ env: envFor(), fetch, out: () => {} }), (e) => { assert.match(e.message, message); for (const s of SENSITIVE) assert.ok(!e.message.includes(s)); return true; });
  }
  // A refused secret is a broken fallback: loud, not a skip.
  const { fetch } = mockFetch({ oidc: oidcOk, token: () => refused('AADSTS7000215') });
  await assert.rejects(storeToken({ env: envFor({ MS_STORE_CLIENT_SECRET: SECRET }), fetch, out: () => {} }), /^Error: fallback secret refused by the token endpoint \(status 400, invalid_client, AADSTS7000215\)$/);
});

test('unlinked_app_skips_with_notice (appReadable), and fails the check', async () => {
  for (const status of [401, 403]) {
    const { fetch, calls } = mockFetch({ api: () => Response.json({ code: 'Unauthorized', id: PRODUCT }, { status }) });
    assert.equal(await appReadable(ACCESS, PRODUCT, fetch), 'unlinked');
    assert.equal(calls[0].url.href, `https://manage.devcenter.microsoft.com/v1.0/my/applications/${PRODUCT}`);
    assert.equal(calls[0].method, 'GET');
    assert.equal(calls[0].headers.Authorization, `Bearer ${ACCESS}`);
  }
  let m = mockFetch({ api: () => Response.json({ id: PRODUCT, primaryName: 'Dilla' }) });
  assert.equal(await appReadable(ACCESS, PRODUCT, m.fetch), 'readable');
  for (const [status, message] of [[404, /^Store API: application not found \(status 404\)$/], [500, /^Store API: GET application failed \(status 500\)$/], [429, /^Store API: GET application failed \(status 429\)$/]]) {
    m = mockFetch({ api: () => Response.json({ id: PRODUCT }, { status }) });
    await assert.rejects(appReadable(ACCESS, PRODUCT, m.fetch), (e) => { assert.match(e.message, message); assert.ok(!e.message.includes(PRODUCT)); return true; });
  }
  // storeGet: only paths under /v1.0/my/, and the JSON body (or null) comes back with the status.
  m = mockFetch({ api: () => new Response('not json', { status: 200 }) });
  assert.deepEqual(await storeGet(ACCESS, `/v1.0/my/applications/${PRODUCT}`, m.fetch), { status: 200, json: null });
  await assert.rejects(storeGet(ACCESS, 'https://evil.example/v1.0/my/x', m.fetch), /^Error: Store API: path must start with \/v1\.0\/my\/$/);
  await assert.rejects(appReadable(ACCESS, '../applications', m.fetch), /^Error: MS_STORE_PRODUCT_ID is not a Store product id$/);
  // The CLI prints the outcome and exits 0.
  m = mockFetch({ oidc: oidcOk, token: tokenOk, api: () => Response.json({}, { status: 403 }) });
  const { result, lines } = await check(envFor(), m.fetch);
  assert.equal(result, 1, 'an unlinked app is not a proof');
  assert.deepEqual(visible(lines), ['token: federated', 'app: unlinked', '::error title=Store auth check::auth not proven: the Store API refused the app (401/403); link the Entra app in Partner Center']);
});

test('the happy path prints exactly the two lines, masks first', async () => {
  const { fetch } = mockFetch({ oidc: oidcOk, token: tokenOk, api: () => Response.json({ id: PRODUCT }) });
  const { result, lines } = await check(envFor(), fetch);
  assert.equal(result, 0);
  assert.deepEqual(visible(lines), ['token: federated', 'app: readable']);
  // Every mask command precedes the first visible line.
  const first = lines.findIndex((l) => !l.startsWith('::add-mask::'));
  assert.ok(lines.slice(first).every((l) => !l.startsWith('::add-mask::')));
  for (const v of [TENANT, CLIENT, ASSERTION, ACCESS]) assert.ok(lines.includes(`::add-mask::${v}`), 'masked');
});

test('product_id_must_match_identity', async () => {
  const { fetch, calls } = mockFetch({});
  const { result, lines } = await check(envFor({ MS_STORE_PRODUCT_ID: '9ZZZZZZZZZZZ' }), fetch);
  assert.equal(result, 1);
  assert.equal(calls.length, 0, 'no request before the identity check');
  assert.deepEqual(visible(lines), ['::error title=Store auth check::MS_STORE_PRODUCT_ID does not match store-identity.json productId']);
  // The committed identity is what the CLI compares against.
  const { fetch: f2 } = mockFetch({});
  assert.equal((await check(envFor({ MS_STORE_PRODUCT_ID: '9ZZZZZZZZZZZ' }), f2, undefined)).result, 1);
  // A missing or broken identity file names neither its path nor its content.
  assert.throws(() => readIdentity('/nonexistent/store-identity.json'), (e) => e.message === 'store-identity.json is missing or invalid');
});

test('output_names_no_secret', async () => {
  const scenarios = [
    [envFor(), { oidc: oidcOk, token: tokenOk, api: () => Response.json({ id: PRODUCT }) }],
    [envFor(), { oidc: oidcOk, token: tokenOk, api: () => Response.json({ id: PRODUCT }, { status: 403 }) }],
    [envFor(), { oidc: oidcOk, token: tokenOk, api: () => Response.json({ id: PRODUCT, tenant: TENANT }, { status: 404 }) }],
    [envFor(), { oidc: oidcOk, token: tokenOk, api: () => Response.json({ id: PRODUCT }, { status: 500 }) }],
    [envFor({ MS_STORE_CLIENT_SECRET: SECRET }), { oidc: oidcOk, token: (_c, all) => (all.filter((c) => c.kind === 'token').length === 1 ? refused() : tokenOk()), api: () => Response.json({}) }],
    [envFor({ MS_STORE_CLIENT_SECRET: SECRET }), { oidc: oidcOk, token: () => refused('AADSTS7000215') }],
    [envFor(), { oidc: oidcOk, token: () => refused() }],
    [envFor(), { oidc: oidcOk, token: () => new Response(`${TENANT} ${CLIENT} ${ASSERTION}`, { status: 500 }) }],
    [envFor(), { oidc: () => { throw new TypeError(`connect ${OIDC_URL} ${OIDC_REQUEST_TOKEN}`); } }],
    [envFor(), { oidc: oidcOk, token: () => Response.json({ error: 'invalid_request', error_description: `${CLIENT} ${TENANT}` }, { status: 400 }) }],
    [envFor({ MS_STORE_TENANT_ID: '' }), {}],
    [envFor({ MS_STORE_PRODUCT_ID: '9ZZZZZZZZZZZ' }), {}],
  ];
  for (const [i, [env, routes]] of scenarios.entries()) {
    const { fetch } = mockFetch(routes);
    const { error, lines } = await check(env, fetch);
    assert.equal(error, undefined, `scenario ${i} never throws out of runCheck`);
    for (const line of visible(lines)) for (const s of SENSITIVE) assert.ok(!line.includes(s), `scenario ${i}: a visible line names a value: ${line.replace(s, '<value>')}`);
  }
});

test('the CLI: check without env fails as not proven, anything else exits 1', () => {
  const env = { PATH: process.env.PATH };
  let r = spawnSync(process.execPath, [SCRIPT, 'check'], { env, encoding: 'utf8', cwd: REPO_ROOT });
  assert.equal(r.status, 1, r.stderr);
  assert.equal(r.stdout, '');
  assert.equal(r.stderr, '::error title=Store auth check::auth not proven: MS_STORE_TENANT_ID is not set\n');
  r = spawnSync(process.execPath, [SCRIPT], { env, encoding: 'utf8' });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /usage: node scripts\/msstore-auth\.mjs check/);
  // The committed identity is read: a product id that is not it fails before any request.
  r = spawnSync(process.execPath, [SCRIPT, 'check'], { env: { ...env, MS_STORE_TENANT_ID: TENANT, MS_STORE_CLIENT_ID: CLIENT, MS_STORE_PRODUCT_ID: '9ZZZZZZZZZZZ' }, encoding: 'utf8' });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /^::error title=Store auth check::MS_STORE_PRODUCT_ID does not match store-identity\.json productId\n$/);
});
