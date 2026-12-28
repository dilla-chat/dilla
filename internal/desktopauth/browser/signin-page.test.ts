// Unit tests of the desktop app's browser sign-in page (`npm run test:desktop-auth`, run by server.yml's server-scripts
// job beside check:desktop-auth). The passkey glue is tested from its source, webauthn.ts; the page's flow from
// ../browser.js, the built script dillad serves (`npm run check:desktop-auth` keeps it equal to its sources). The browser
// is a stub: no real ceremony runs here. Node runs this file by type stripping.
import { afterEach, describe, it, mock } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { PasskeyError, createPasskey, getPasskey, passkeysUsable, passkeyErrorKind } from './webauthn.ts';

// A go-webauthn options document: every binary member is base64url without padding, as the library marshals it.
const CHALLENGE = 'Zm9vYmFyLWNoYWxsZW5nZS1fLQ';
const USER_ID = 'AQIDBAUGBwgJCgsMDQ4PEA';
const CRED = '-_-_AAECAw';
const CREATE = JSON.stringify({ publicKey: {
  challenge: CHALLENGE, rp: { name: 'dilla.test', id: 'dilla.test' }, user: { id: USER_ID, name: 'ada', displayName: 'ada' },
  pubKeyCredParams: [{ type: 'public-key', alg: -7 }], timeout: 60000,
  excludeCredentials: [{ type: 'public-key', id: CRED, transports: ['internal'] }],
  authenticatorSelection: { residentKey: 'preferred', userVerification: 'preferred' }, attestation: 'none',
} });
const GET = JSON.stringify({ publicKey: {
  challenge: CHALLENGE, timeout: 60000, rpId: 'dilla.test', userVerification: 'preferred',
  allowCredentials: [{ type: 'public-key', id: CRED }],
} });

const bytes = (...n: number[]): ArrayBuffer => new Uint8Array(n).buffer;
const view = (b: BufferSource | null | undefined): number[] => {
  if (b === null || b === undefined) return [];
  return [...new Uint8Array(b instanceof ArrayBuffer ? b : b.buffer)];
};
const text = (b: BufferSource): string => new TextDecoder().decode(b);

const created = (extra: Record<string, unknown> = {}) => ({
  id: CRED, rawId: bytes(251, 255, 191, 0, 1, 2, 3), type: 'public-key', authenticatorAttachment: 'platform',
  response: { clientDataJSON: bytes(1, 2, 3), attestationObject: bytes(255, 254, 253, 252), getTransports: () => ['internal', 'hybrid'] },
  getClientExtensionResults: () => ({ credProps: { rk: true } }), ...extra });
const CREATED = { id: CRED, rawId: CRED, type: 'public-key', authenticatorAttachment: 'platform',
  response: { clientDataJSON: 'AQID', attestationObject: '__79_A', transports: ['internal', 'hybrid'] }, clientExtensionResults: {} };
const assertion = (userHandle: ArrayBuffer | null) => ({
  id: CRED, rawId: bytes(251, 255, 191, 0, 1, 2, 3), type: 'public-key', authenticatorAttachment: null,
  response: { clientDataJSON: bytes(1, 2, 3), authenticatorData: bytes(255, 0), signature: bytes(9, 8, 7), userHandle },
  getClientExtensionResults: () => ({}) });
const ASSERTED = { id: CRED, rawId: CRED, type: 'public-key', authenticatorAttachment: null,
  response: { clientDataJSON: 'AQID', authenticatorData: '_wA', signature: 'CQgH', userHandle: 'AQID' }, clientExtensionResults: {} };

type CreateCall = { publicKey: PublicKeyCredentialCreationOptions };
type GetCall = { publicKey: PublicKeyCredentialRequestOptions };
const creates = (answer: () => unknown) => mock.fn((_options: CreateCall) => Promise.resolve().then(answer));
const gets = (answer: () => unknown) => mock.fn((_options: GetCall) => Promise.resolve().then(answer));
const throws = (name: string) => (): never => { throw new DOMException('x', name); };

/** The options of the n-th call the browser was asked to make. */
function asked<T>(fn: { mock: { calls: { arguments: [{ publicKey: T }] }[] } }, n = 0): T {
  const call = fn.mock.calls[n];
  assert.ok(call, 'the browser was not asked');
  return call.arguments[0].publicKey;
}

function install(credentials: Record<string, unknown>): void {
  Object.defineProperty(navigator, 'credentials', { value: credentials, configurable: true });
}
afterEach(() => { Reflect.deleteProperty(navigator, 'credentials'); });

type Doc = { publicKey: Record<string, unknown> };
const edited = (json: string, change: (pk: Record<string, unknown>) => void): string => {
  const doc = JSON.parse(json) as Doc;
  change(doc.publicKey);
  return JSON.stringify(doc);
};

describe('createPasskey', () => {
  it('decodes the options by hand, forces user verification and serialises the response in base64url', async () => {
    const create = creates(created);
    install({ create });
    const out: unknown = JSON.parse(await createPasskey(CREATE));
    const pk = asked(create);
    assert.equal(text(pk.challenge), 'foobar-challenge-_-');
    assert.deepEqual(view(pk.user.id), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    assert.deepEqual(view(pk.excludeCredentials?.[0]?.id), [251, 255, 191, 0, 1, 2, 3]);
    assert.equal(pk.rp.id, 'dilla.test');
    assert.equal(pk.authenticatorSelection?.userVerification, 'required');
    assert.equal(pk.authenticatorSelection?.residentKey, 'preferred');
    assert.deepEqual(out, CREATED);
  });
  it('forces required even when the document says discouraged or omits the selection', async () => {
    const create = creates(created);
    install({ create });
    await createPasskey(edited(CREATE, pk => { delete pk.authenticatorSelection; }));
    assert.equal(asked(create).authenticatorSelection?.userVerification, 'required');
    await createPasskey(edited(CREATE, pk => { pk.authenticatorSelection = { userVerification: 'discouraged' }; }));
    assert.equal(asked(create, 1).authenticatorSelection?.userVerification, 'required');
  });
  it('leaves rp.id to the document: it never fills one from the page', async () => {
    const create = creates(created);
    install({ create });
    await createPasskey(edited(CREATE, pk => { pk.rp = { name: 'dilla.test' }; }));
    assert.equal(asked(create).rp.id, undefined);
  });
  it('never makes a challenge of its own: a document without one is refused before the browser is asked', async () => {
    const create = creates(created), get = gets(() => assertion(null));
    install({ create, get });
    await assert.rejects(createPasskey(edited(CREATE, pk => { delete pk.challenge; })), { name: 'PasskeyError', kind: 'other' });
    await assert.rejects(getPasskey(edited(GET, pk => { delete pk.challenge; })), { name: 'PasskeyError', kind: 'other' });
    assert.equal(create.mock.callCount() + get.mock.callCount(), 0);
  });
  for (const [what, challenge] of [['standard alphabet', 'ab+/ab+/ab+/ab+/ab+/ab'], ['length mod 4 is 1', 'AAAAAAAAAAAAAAAAAAAAA'], ['empty', ''],
    ['too short', 'Zm9vYg'], ['over-padded', 'Zm9vYmFyLWNoYWxsZW5nZS1fLQ==='], ['wrong padding', 'Zm9vYmFyLWNoYWxsZW5nZS1fLQ=']] as const) {
    it(`refuses a challenge that is ${what} before the browser is asked`, async () => {
      const create = creates(created), get = gets(() => assertion(null));
      install({ create, get });
      await assert.rejects(createPasskey(edited(CREATE, pk => { pk.challenge = challenge; })), { name: 'PasskeyError', kind: 'other' });
      await assert.rejects(getPasskey(edited(GET, pk => { pk.challenge = challenge; })), { name: 'PasskeyError', kind: 'other' });
      assert.equal(create.mock.callCount() + get.mock.callCount(), 0);
    });
  }
  it('encodes a buffer longer than one chunk without losing a byte', async () => {
    const long = new Uint8Array(0x8000 * 2 + 5).map((_, i) => i % 251);
    install({ create: creates(() => created({ rawId: long.buffer })) });
    const out = JSON.parse(await createPasskey(CREATE)) as { rawId: string };
    const back = Uint8Array.from(atob(out.rawId.replace(/-/g, '+').replace(/_/g, '/')), c => c.charCodeAt(0));
    assert.deepEqual(back, long);
  });
  for (const doc of ['not json', '{}', '{"publicKey":null}', '{"publicKey":{"challenge":"!!"}}']) {
    it(`refuses the malformed document ${doc}`, async () => {
      const create = creates(created);
      install({ create });
      await assert.rejects(createPasskey(doc), PasskeyError);
      assert.equal(create.mock.callCount(), 0);
    });
  }
  it('maps what the browser throws and refuses a null or foreign credential', async () => {
    for (const [name, kind] of [['NotAllowedError', 'cancelled'], ['AbortError', 'cancelled'], ['SecurityError', 'wrongAddress'],
      ['InvalidStateError', 'exists'], ['NotSupportedError', 'other']] as const) {
      install({ create: creates(throws(name)) });
      await assert.rejects(createPasskey(CREATE), { name: 'PasskeyError', kind });
    }
    install({ create: creates(() => null) });
    await assert.rejects(createPasskey(CREATE), { name: 'PasskeyError', kind: 'other' });
    install({ create: creates(() => created({ response: { clientDataJSON: bytes(1) } })) });
    await assert.rejects(createPasskey(CREATE), { name: 'PasskeyError', kind: 'other' });
  });
  it('is other without navigator.credentials', async () => {
    await assert.rejects(createPasskey(CREATE), { name: 'PasskeyError', kind: 'other' });
  });
});

describe('getPasskey', () => {
  it('keeps the document rpId and challenge, requires user verification and serialises the assertion', async () => {
    const get = gets(() => assertion(bytes(1, 2, 3)));
    install({ get });
    const out: unknown = JSON.parse(await getPasskey(GET));
    const pk = asked(get);
    assert.equal(pk.rpId, 'dilla.test');
    assert.equal(pk.userVerification, 'required');
    assert.equal(text(pk.challenge), 'foobar-challenge-_-');
    assert.deepEqual(view(pk.allowCredentials?.[0]?.id), [251, 255, 191, 0, 1, 2, 3]);
    assert.deepEqual(out, ASSERTED);
  });
  it('sends a null userHandle as null, and an absent allowCredentials as absent', async () => {
    const get = gets(() => assertion(null));
    install({ get });
    const out = JSON.parse(await getPasskey(edited(GET, pk => { delete pk.allowCredentials; }))) as { response: { userHandle: unknown } };
    assert.equal(out.response.userHandle, null);
    assert.equal(asked(get).allowCredentials, undefined);
  });
  it('maps what the browser throws', async () => {
    for (const [name, kind] of [['NotAllowedError', 'cancelled'], ['SecurityError', 'wrongAddress'], ['InvalidStateError', 'other']] as const) {
      install({ get: gets(throws(name)) });
      await assert.rejects(getPasskey(GET), { name: 'PasskeyError', kind });
    }
  });
});

describe('passkeyErrorKind', () => {
  for (const [name, kind] of [['NotAllowedError', 'cancelled'], ['AbortError', 'cancelled'], ['SecurityError', 'wrongAddress'],
    ['InvalidStateError', 'exists'], ['ConstraintError', 'other'], ['UnknownError', 'other']] as const) {
    it(`${name} is ${kind}`, () => { assert.equal(passkeyErrorKind(new DOMException('x', name)), kind); });
  }
  it('is other for anything that is not a DOMException', () => {
    assert.equal(passkeyErrorKind(new Error('NotAllowedError')), 'other');
    assert.equal(passkeyErrorKind('NotAllowedError'), 'other');
  });
});

describe('passkeysUsable', () => {
  const page = (value: object) => { Object.defineProperty(globalThis, 'window', { value, configurable: true }); };
  afterEach(() => { Reflect.deleteProperty(globalThis, 'window'); });
  it('needs the instance, the API and a secure context together', () => {
    page({ isSecureContext: true });
    assert.equal(passkeysUsable({ passkeys: true }), false);
    page({ isSecureContext: true, PublicKeyCredential: class {} });
    assert.equal(passkeysUsable({ passkeys: true }), true);
    assert.equal(passkeysUsable({ passkeys: false }), false);
    assert.equal(passkeysUsable(null), false);
    page({ isSecureContext: false, PublicKeyCredential: class {} });
    assert.equal(passkeysUsable({ passkeys: true }), false);
  });
});

describe('the served page script', () => {
  const SCRIPT = readFileSync(new URL('../browser.js', import.meta.url), 'utf8');
  const ID = 'A'.repeat(43);
  const PAGE = `/team/desktop-auth/${ID}`;
  const RETURN = 'Return to your Dilla desktop app.';
  const EXPIRED = 'This request expired. Start again in Dilla.';

  /** Runs the script on a stub page and presses Continue. A route without an answer is a 403. */
  async function press(answers: Record<string, unknown>, credentials: Record<string, unknown> = {}, search = '') {
    const button: { hidden: boolean; disabled: boolean; onclick?: () => Promise<void> } = { hidden: false, disabled: false };
    const status = { textContent: '' };
    const requests: { url: string; init: RequestInit | undefined }[] = [];
    const visited: string[] = [];
    const fetch = (url: string, init?: RequestInit) => {
      requests.push({ url, init });
      return Promise.resolve(url in answers ? Response.json(answers[url]) : new Response('', { status: 403 }));
    };
    new Function('document', 'location', 'fetch', 'navigator', SCRIPT)(
      { querySelector: (s: string) => (s === '#continue' ? button : s === '#status' ? status : null) },
      { pathname: `${PAGE}/`, search, assign: (url: string) => { visited.push(url); } }, fetch, { credentials });
    const loaded = { hidden: button.hidden, status: status.textContent };
    assert.ok(button.onclick, 'the script did not wire the button');
    await button.onclick();
    return { button, status, requests, visited, loaded };
  }
  const finish = (r: Awaited<ReturnType<typeof press>>) => {
    assert.deepEqual(r.requests.map(x => x.url), [`${PAGE}/options`, `${PAGE}/finish`]);
    const init = r.requests[1]?.init;
    assert.equal(init?.method, 'POST');
    assert.deepEqual(init.headers, { 'Content-Type': 'application/json' });
    return JSON.parse(String(init.body)) as Record<string, string>;
  };

  it('signs in: asks with the document\'s challenge and rpId and user verification, and posts the assertion', async () => {
    const get = gets(() => assertion(bytes(1, 2, 3)));
    const r = await press({ [`${PAGE}/options`]: { kind: 'get', options: GET }, [`${PAGE}/finish`]: {} }, { get });
    const pk = asked(get);
    assert.deepEqual([text(pk.challenge), pk.rpId, pk.userVerification], ['foobar-challenge-_-', 'dilla.test', 'required']);
    assert.deepEqual(finish(r), { response: JSON.stringify(ASSERTED) });
    assert.deepEqual([r.status.textContent, r.button.hidden], [RETURN, true]);
  });
  it('adds a passkey: asks with the document\'s challenge and rp and user verification, and posts the credential', async () => {
    const create = creates(created);
    const r = await press({ [`${PAGE}/options`]: { kind: 'create', options: CREATE }, [`${PAGE}/finish`]: {} }, { create });
    const pk = asked(create);
    assert.deepEqual([text(pk.challenge), pk.rp.id, pk.authenticatorSelection?.userVerification], ['foobar-challenge-_-', 'dilla.test', 'required']);
    assert.deepEqual(finish(r), { response: JSON.stringify(CREATED) });
    assert.deepEqual([r.status.textContent, r.button.hidden], [RETURN, true]);
  });
  it('posts an error and no response when the ceremony is cancelled', async () => {
    const r = await press({ [`${PAGE}/options`]: { kind: 'get', options: GET }, [`${PAGE}/finish`]: {} }, { get: gets(throws('NotAllowedError')) });
    assert.deepEqual(finish(r), { error: 'passkey:cancelled' });
  });
  it('posts the kind of the failure, and never the browser\'s own words', async () => {
    for (const [name, kind] of [['NotAllowedError', 'cancelled'], ['SecurityError', 'wrongAddress'], ['InvalidStateError', 'exists'],
      ['ConstraintError', 'other']] as const) {
      const r = await press({ [`${PAGE}/options`]: { kind: 'create', options: CREATE }, [`${PAGE}/finish`]: {} }, { create: creates(throws(name)) });
      assert.deepEqual(finish(r), { error: `passkey:${kind}` });
      assert.deepEqual([r.status.textContent, r.button.hidden], [RETURN, true]);
    }
  });
  it('posts an error without asking the browser when the challenge is missing or the kind is unknown', async () => {
    for (const request of [{ kind: 'get', options: edited(GET, pk => { delete pk.challenge; }) }, { kind: 'other', options: GET }]) {
      const get = gets(() => assertion(null)), create = creates(created);
      const r = await press({ [`${PAGE}/options`]: request, [`${PAGE}/finish`]: {} }, { get, create });
      assert.deepEqual(finish(r), { error: 'passkey:other' });
      assert.equal(get.mock.callCount() + create.mock.callCount(), 0);
    }
  });
  it('OIDC: posts for a ticket and goes to the start address below the base path, with the ticket encoded', async () => {
    const r = await press({ [`${PAGE}/options`]: { kind: 'oidc', options: '' }, [`${PAGE}/oidc`]: { ticket: 'a&b=c/+' } });
    assert.deepEqual(r.requests.map(x => [x.init?.method ?? 'GET', x.url]), [['GET', `${PAGE}/options`], ['POST', `${PAGE}/oidc`]]);
    assert.deepEqual(r.visited, [`/team/v1/auth/oidc/start?desktop_request=${ID}&desktop_ticket=a%26b%3Dc%2F%2B`]);
  });
  it('says the request expired when the instance refuses the options, the ticket or the result', async () => {
    const get = gets(() => assertion(null));
    for (const answers of [{}, { [`${PAGE}/options`]: { kind: 'oidc', options: '' } }, { [`${PAGE}/options`]: { kind: 'get', options: GET } }]) {
      const r = await press(answers, { get });
      assert.deepEqual([r.status.textContent, r.button.hidden, r.visited], [EXPIRED, false, []]);
    }
    assert.equal(get.mock.callCount(), 1);
  });
  it('after an OIDC return (?done=1) shows only the way back to the app', async () => {
    const r = await press({}, {}, '?done=1');
    assert.deepEqual(r.loaded, { hidden: true, status: RETURN });
  });
});
