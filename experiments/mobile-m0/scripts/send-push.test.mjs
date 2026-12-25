import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fork, spawnSync } from 'node:child_process';
import { createPublicKey, generateKeyPairSync, verify } from 'node:crypto';
import { createServer } from 'node:http2';
import { connect } from 'node:net';
import { networkInterfaces } from 'node:os';
import { fileURLToPath } from 'node:url';

const SENDER = new URL('./send-push.mjs', import.meta.url);
// Made here and good for nothing: no test sets the variables of Apple's key, reads a key file or talks to Apple.
const madeUp = () => ({ key: generateKeyPairSync('ec', { namedCurve: 'P-256' }).privateKey, keyId: 'KEYIDKEYID', teamId: 'TEAMIDTEAM' });
const PHONE = 'ab'.repeat(32);
const RECORD = { kind: 'mention', channel: 'a-channel', server: null, sender: 'a-sender', position: 7 };

const post = (url, body, headers = {}) => fetch(url, {
  method: 'POST', headers: { 'content-type': 'application/json', ...headers }, body: typeof body === 'string' ? body : JSON.stringify(body),
});

// What the first test starts as a process of its own, to see all that the sender prints: a stand-in for Apple, the sender,
// and some pushes. The findings go back over the channel of `fork`.
async function pushes() {
  const { serve } = await import(SENDER);
  const got = [];
  const apple = createServer((request, response) => {
    let body = '';
    request.on('data', part => { body += part; });
    request.on('end', () => {
      got.push({ headers: { ...request.headers }, body });
      const status = got.length === 1 ? 200 : 410;
      response.writeHead(status);
      response.end(status === 200 ? '' : '{"reason":"Unregistered"}');
    });
  });
  await new Promise(done => { apple.listen(0, '127.0.0.1', done); });
  const secret = madeUp();
  const sender = await serve({ ...secret, port: 0, apple: `http://127.0.0.1:${apple.address().port}` });
  const answers = [];
  const push = async body => {
    const answer = await post(sender.url, body);
    answers.push([answer.status, await answer.json()]);
  };
  await push({ kind: 'alert', token: PHONE, record: RECORD });
  await push({ kind: 'voip', token: PHONE, record: RECORD });
  await push({ kind: 'other', token: PHONE, record: RECORD });
  await push({ kind: 'alert', token: `${PHONE}/../x`, record: RECORD });
  await push({ kind: 'alert', token: PHONE, record: { long: 'x'.repeat(5000) } });
  await push('not json');
  await new Promise(done => { apple.close(done); });
  await push({ kind: 'alert', token: PHONE, record: RECORD }); // Nobody answers.
  await sender.stop();
  process.send({ got, answers, key: createPublicKey(secret.key).export({ format: 'jwk' }) }, () => process.disconnect());
}

if (process.argv[2] === 'pushes') {
  await pushes();
} else {
  test('the_token_is_signed_and_nothing_secret_is_printed', async () => {
    const child = fork(fileURLToPath(import.meta.url), ['pushes'], { silent: true, execArgv: [] });
    let printed = '';
    let found;
    for (const out of [child.stdout, child.stderr]) out.on('data', part => { printed += part; });
    child.on('message', message => { found = message; });
    const code = await new Promise(done => { child.on('close', done); });
    assert.equal(code, 0, printed);
    assert.equal(printed, '');

    const input = [400, { error: 'E_INPUT' }];
    assert.deepEqual(found.answers, [
      [200, { status: 200 }], [200, { status: 410 }], input, input, input, input, [502, { error: 'E_NO_ANSWER' }],
    ]);
    assert.equal(found.got.length, 2, 'only what was in order reached Apple');
    const key = createPublicKey({ format: 'jwk', key: found.key });
    for (const [i, kind] of ['alert', 'voip'].entries()) {
      const { headers, body } = found.got[i];
      assert.equal(headers[':method'], 'POST');
      assert.equal(headers[':path'], `/3/device/${PHONE}`);
      assert.equal(headers['apns-push-type'], kind);
      assert.equal(headers['apns-topic'], kind === 'voip' ? 'chat.dilla.m0.voip' : 'chat.dilla.m0');
      assert.equal(headers['apns-priority'], '10');
      const [head, claims, signature] = /^bearer ([\w-]+)\.([\w-]+)\.([\w-]+)$/.exec(headers.authorization).slice(1);
      const said = [head, claims].map(part => JSON.parse(Buffer.from(part, 'base64url')));
      assert.deepEqual(said[0], { alg: 'ES256', kid: 'KEYIDKEYID' });
      assert.deepEqual(Object.keys(said[1]).sort(), ['iat', 'iss']);
      assert.equal(said[1].iss, 'TEAMIDTEAM');
      assert.ok(Math.abs(said[1].iat - Date.now() / 1000) < 60);
      assert.ok(verify('sha256', `${head}.${claims}`, { key, dsaEncoding: 'ieee-p1363' }, Buffer.from(signature, 'base64url')));
      const { aps, record } = JSON.parse(body);
      assert.deepEqual(record, RECORD);
      // Without mutable-content iOS never starts the extension, and without a text it shows nothing.
      assert.deepEqual(aps, kind === 'voip' ? {} : { alert: { title: 'Dilla', body: 'New activity' }, 'mutable-content': 1 });
    }
    // Apple refuses a sender that makes a new token for each push.
    assert.equal(found.got[0].headers.authorization, found.got[1].headers.authorization);
  });

  test('the_sender_listens_on_loopback_only', async () => {
    const { serve } = await import(SENDER);
    const sender = await serve({ ...madeUp(), port: 0, apple: 'http://127.0.0.1:1' });
    try {
      const { hostname, port } = new URL(sender.url);
      assert.equal(hostname, '127.0.0.1');
      const others = Object.values(networkInterfaces()).flat().filter(a => a.family === 'IPv4' && !a.internal);
      for (const { address } of others) {
        const reached = await new Promise(done => {
          const socket = connect({ host: address, port, timeout: 2000 });
          for (const [event, answer] of [['connect', true], ['error', false], ['timeout', false]]) {
            socket.once(event, () => { socket.destroy(); done(answer); });
          }
        });
        assert.equal(reached, false, 'an address of the network reaches the sender');
      }
      // A web page in a browser on this computer reaches loopback too. It cannot send this type without asking first.
      const push = { kind: 'alert', token: PHONE, record: RECORD };
      assert.equal((await post(sender.url, push, { 'content-type': 'text/plain' })).status, 400);
      assert.equal((await fetch(sender.url, { method: 'OPTIONS' })).status, 400);
    } finally {
      await sender.stop();
    }
    // Started without the variables it says which are missing, and starts nothing.
    const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('M0_APNS_')));
    const alone = spawnSync(process.execPath, [fileURLToPath(SENDER), '--serve', '--port', '0'], { env, encoding: 'utf8', timeout: 20_000 });
    assert.equal(alone.status, 2);
    assert.equal(alone.stdout, '');
    assert.match(alone.stderr, /M0_APNS_KEY, M0_APNS_KEY_ID, M0_APNS_TEAM_ID/);
  });
}
