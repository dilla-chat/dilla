#!/usr/bin/env node
// Microsoft Store submission auth (Windows Store plan, Task 5): a Partner Center access token, federated first.
//
//   node scripts/msstore-auth.mjs check
//
// The job asks GitHub for an OIDC token with audience api://AzureADTokenExchange and exchanges it at the Entra v2.0
// token endpoint (client_credentials with a jwt-bearer client assertion; the Entra app `dilla-store-submission` holds
// the federated credential for this repository's desktop-release environment). Microsoft documents only a client
// secret for the Store submission API, so federation is unproven: when Entra refuses the client (invalid_client or an
// AADSTS code), and only then, the environment secret MS_STORE_CLIENT_SECRET is the fallback. A job without an OIDC
// token (no `id-token: write`, or GitHub refusing the request) takes the fallback too. The spec is silent on which path
// wins when both exist; federation does, so the secret is never sent while federation works.
//
// `check` is the read-only proof (store-auth-check.yml): one GET of the app, and it prints exactly
// `token: federated|secret` and `app: readable`, and exits 0. Anything short of that proof fails it (fix round 1,
// controller ruling): a skip storeToken returns (a var missing, federation refused or no OIDC token, and no fallback
// secret), `app: unlinked` and a thrown error are each one ::error line and exit 1. storeToken keeps its skip result for
// Task 6's submit job, where the release must still publish. Nothing it prints names a token, a tenant, client or product id, or a response body: messages
// name the check, never a value. Every credential is masked (`::add-mask::`, which the runner removes from the log)
// before anything else touches it. Task 6's store-submit job uses storeToken and the Store request helpers.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

export const AUDIENCE = 'api://AzureADTokenExchange';
export const SCOPE = 'https://manage.devcenter.microsoft.com/.default';
export const STORE_API = 'https://manage.devcenter.microsoft.com';
const TOKEN_HOST = 'https://login.microsoftonline.com';
const JWT_BEARER = 'urn:ietf:params:oauth:client-assertion-type:jwt-bearer';
/** The Store's product ids: 12 characters from [0-9A-Z] (the same rule the server applies to the Store link). */
const PRODUCT_ID = /^[0-9A-Z]{12}$/;
const IDENTITY_PATH = fileURLToPath(new URL('../clients/desktop/packaging/windows/store-identity.json', import.meta.url));
const TIMEOUT_MS = 30_000;
const TITLE = 'Store auth check';

const set = (value) => typeof value === 'string' && value.trim() !== '';
const defaultOut = (line) => process.stdout.write(`${line}\n`);
/** Masks a value in the job log. A value with a line break would split the command, so each line is masked. */
export function mask(value, out = defaultOut) {
  for (const part of String(value).split(/\r?\n/)) if (part.trim() !== '') out(`::add-mask::${part}`);
}

/**
 * One request. A network failure becomes `<what> (network error[ CODE])`: the error's own message can carry the URL.
 */
async function request(fetch, what, url, init) {
  try {
    return await fetch(url, { ...init, signal: AbortSignal.timeout(TIMEOUT_MS) });
  } catch (error) {
    const code = error?.name === 'TimeoutError' ? ' timeout' : typeof error?.cause?.code === 'string' && /^[A-Z_]+$/.test(error.cause.code) ? ` ${error.cause.code}` : '';
    throw new Error(`${what} (network error${code})`);
  }
}
async function jsonOf(response) {
  try { return JSON.parse(await response.text()); } catch { return null; }
}
/** Entra's error code and its AADSTS number, only in their fixed shapes (never free text from the body). */
function entraError(json) {
  const error = typeof json?.error === 'string' && /^[a-z_]{1,64}$/.test(json.error) ? json.error : undefined;
  let aadsts = typeof json?.error_description === 'string' ? json.error_description.match(/\bAADSTS\d{1,9}\b/)?.[0] : undefined;
  if (!aadsts && Array.isArray(json?.error_codes) && Number.isInteger(json.error_codes[0])) aadsts = `AADSTS${json.error_codes[0]}`;
  return { error, aadsts };
}

/** The GitHub OIDC token for the Entra audience, or undefined when the job has none (or GitHub refuses one). */
async function githubAssertion(env, fetch, out) {
  if (!set(env.ACTIONS_ID_TOKEN_REQUEST_URL) || !set(env.ACTIONS_ID_TOKEN_REQUEST_TOKEN)) return undefined;
  let url;
  try { url = new URL(env.ACTIONS_ID_TOKEN_REQUEST_URL); } catch { throw new Error('OIDC token request URL is invalid'); }
  url.searchParams.set('audience', AUDIENCE);
  const response = await request(fetch, 'OIDC token request failed', url, { method: 'GET', headers: { Authorization: `bearer ${env.ACTIONS_ID_TOKEN_REQUEST_TOKEN}`, Accept: 'application/json' } });
  if (response.status >= 500) throw new Error(`OIDC token request failed (status ${response.status})`);
  if (!response.ok) return undefined;
  const value = (await jsonOf(response))?.value;
  if (!set(value)) throw new Error('OIDC token request answered without a token');
  mask(value, out);
  return value;
}

/** One client_credentials POST: `{token}`, or `{refused, detail}` when Entra refuses the client. */
async function exchange(env, fetch, out, credential, what) {
  const url = `${TOKEN_HOST}/${encodeURIComponent(env.MS_STORE_TENANT_ID.trim())}/oauth2/v2.0/token`;
  const body = new URLSearchParams({ client_id: env.MS_STORE_CLIENT_ID.trim(), scope: SCOPE, grant_type: 'client_credentials', ...credential }).toString();
  const response = await request(fetch, `${what} failed`, url, { method: 'POST', headers: { 'Content-Type': 'application/x-www-form-urlencoded', Accept: 'application/json' }, body });
  if (response.status >= 500) throw new Error(`${what} failed (status ${response.status})`);
  const json = await jsonOf(response);
  if (response.ok) {
    const token = json?.access_token;
    if (!set(token)) throw new Error(`${what} answered without an access token`);
    mask(token, out);
    return { token };
  }
  const { error, aadsts } = entraError(json);
  const detail = [error, aadsts].filter(Boolean).join(', ');
  const refused = (response.status === 400 || response.status === 401) && (error === 'invalid_client' || aadsts !== undefined);
  return { refused, status: response.status, detail };
}

/**
 * A Partner Center access token: `{token, via: "federated"|"secret"}`, or `{skip, detail?}` when the job cannot get
 * one and should step aside (a var is missing; federation refused or unavailable with no fallback secret). Network
 * errors, 5xx answers and broken requests throw. `out` receives the `::add-mask::` commands.
 */
export async function storeToken({ env, fetch, out = defaultOut }) {
  for (const name of ['MS_STORE_TENANT_ID', 'MS_STORE_CLIENT_ID']) if (!set(env[name])) return { skip: `${name} is not set` };
  const secret = set(env.MS_STORE_CLIENT_SECRET) ? env.MS_STORE_CLIENT_SECRET : undefined;
  if (secret) mask(secret, out);
  let refusal;
  const assertion = await githubAssertion(env, fetch, out);
  if (assertion) {
    const got = await exchange(env, fetch, out, { client_assertion_type: JWT_BEARER, client_assertion: assertion }, 'token endpoint');
    if (got.token) return { token: got.token, via: 'federated' };
    if (!got.refused) throw new Error(`token endpoint rejected the request (status ${got.status}${got.detail ? `, ${got.detail}` : ''})`);
    refusal = got.detail;
  }
  if (!secret) {
    const skip = assertion ? 'federated exchange refused and no fallback secret' : 'no OIDC token (id-token: write) and no fallback secret';
    return refusal ? { skip, detail: refusal } : { skip };
  }
  const got = await exchange(env, fetch, out, { client_secret: secret }, 'fallback secret token endpoint');
  if (got.token) return { token: got.token, via: 'secret' };
  throw new Error(`fallback secret refused by the token endpoint (status ${got.status}${got.detail ? `, ${got.detail}` : ''})`);
}

/** One Partner Center request under /v1.0/my/: `{status, json}` (json is null when the body is not JSON). */
export async function storeRequest(token, method, path, fetch, body) {
  if (typeof path !== 'string' || !path.startsWith('/v1.0/my/')) throw new Error('Store API: path must start with /v1.0/my/');
  const init = { method, headers: { Authorization: `Bearer ${token}`, Accept: 'application/json' } };
  if (body !== undefined) { init.headers['Content-Type'] = 'application/json'; init.body = JSON.stringify(body); }
  const response = await request(fetch, `Store API: ${method} failed`, `${STORE_API}${path}`, init);
  return { status: response.status, json: await jsonOf(response) };
}
export const storeGet = (token, path, fetch) => storeRequest(token, 'GET', path, fetch);

/** Whether the token can read the app: "readable", or "unlinked" on 401/403 (the Entra app is not in Partner Center). */
export async function appReadable(token, productId, fetch) {
  if (typeof productId !== 'string' || !PRODUCT_ID.test(productId)) throw new Error('MS_STORE_PRODUCT_ID is not a Store product id');
  const { status } = await storeGet(token, `/v1.0/my/applications/${productId}`, fetch);
  if (status === 200) return 'readable';
  if (status === 401 || status === 403) return 'unlinked';
  if (status === 404) throw new Error('Store API: application not found (status 404)');
  throw new Error(`Store API: GET application failed (status ${status})`);
}

/** The committed Store identity. Its errors name neither the runner path nor the file's content. */
export function readIdentity(path = IDENTITY_PATH) {
  try { return JSON.parse(readFileSync(path, 'utf8')); } catch { throw new Error('store-identity.json is missing or invalid'); }
}

/** The `check` command. Returns the exit code; never throws. */
export async function runCheck({ env, fetch, identity, out = { stdout: (s) => process.stdout.write(s), stderr: (s) => process.stderr.write(s) } }) {
  const stdout = (text) => out.stdout(`${text}\n`);
  const stderr = (text) => out.stderr(`${text}\n`);
  try {
    for (const name of ['MS_STORE_TENANT_ID', 'MS_STORE_CLIENT_ID', 'MS_STORE_PRODUCT_ID']) {
      if (!set(env[name])) throw new Error(`auth not proven: ${name} is not set`);
    }
    mask(env.MS_STORE_TENANT_ID.trim(), stdout);
    mask(env.MS_STORE_CLIENT_ID.trim(), stdout);
    const productId = env.MS_STORE_PRODUCT_ID.trim();
    if (productId !== (identity ?? readIdentity()).productId) throw new Error('MS_STORE_PRODUCT_ID does not match store-identity.json productId');
    const got = await storeToken({ env, fetch, out: stdout });
    if (got.skip) throw new Error(`auth not proven: ${got.skip}${got.detail ? ` (${got.detail})` : ''}`);
    stdout(`token: ${got.via}`);
    const app = await appReadable(got.token, productId, fetch);
    stdout(`app: ${app}`);
    if (app !== 'readable') throw new Error('auth not proven: the Store API refused the app (401/403); link the Entra app in Partner Center');
    return 0;
  } catch (error) {
    stderr(`::error title=${TITLE}::${error instanceof Error ? error.message : 'failed'}`);
    return 1;
  }
}

if (import.meta.url === `file://${process.argv[1]}`) {
  if (process.argv[2] !== 'check' || process.argv.length !== 3) {
    process.stderr.write('usage: node scripts/msstore-auth.mjs check\n');
    process.exit(1);
  }
  process.exitCode = await runCheck({ env: process.env, fetch: globalThis.fetch });
}
