#!/usr/bin/env node
// Sends test pushes to the owner's iPhone through Apple's development service. The owner starts it, in a terminal of their
// own, and leaves it open: it alone knows where Apple's key is, and the scripts that need a push ask it over loopback.
// Usage: send-push.mjs --serve [--port 18555]
//   M0_APNS_KEY      the path of the key file (.p8)
//   M0_APNS_KEY_ID   the key's id
//   M0_APNS_TEAM_ID  the team's id
// The owner sets these three in that terminal. No script and no agent sets them, or starts this.
// A push: POST http://127.0.0.1:<port>/ as application/json, {"kind":"alert"|"voip","token":<hex>,"record":{…}}. The answer:
//   200 {"status":<Apple's status>}   200 there is accepted; anything else was refused by Apple
//   400 {"error":"E_INPUT"}           not such a push, or too long; nothing was sent
//   502 {"error":"E_NO_ANSWER"}       Apple did not answer; the push may have gone out all the same
// The record goes in clear, as "record" beside "aps": test data only.
// It prints nothing while it runs, not even that it is up: tokens, key, ids and Apple's answers are nobody's to read.
// Exit: 0 stopped by a signal, 1 the port is taken, 2 usage or no usable key.
import { createPrivateKey, sign } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { connect, constants } from 'node:http2';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

const APPLE = 'https://api.sandbox.push.apple.com'; // Development builds only.
const APP = 'chat.dilla.m0';
const VARIABLES = ['M0_APNS_KEY', 'M0_APNS_KEY_ID', 'M0_APNS_TEAM_ID'];
// Apple refuses a token older than an hour, and one that is renewed more often than every 20 minutes.
const TOKEN_SECONDS = 40 * 60;
const ANSWER_MS = 30_000;
const REQUEST_BYTES = 16_384;

const now = () => Math.floor(Date.now() / 1000);
const json = value => Buffer.from(JSON.stringify(value)).toString('base64url');

// Each kind: the topic, the most bytes Apple takes, how long Apple keeps it for a phone it cannot reach, and `aps`.
const KINDS = {
  alert: { topic: APP, most: 4096, seconds: 3600, aps: { alert: { title: 'Dilla', body: 'New activity' }, 'mutable-content': 1 } },
  voip: { topic: `${APP}.voip`, most: 5120, seconds: 30, aps: {} }, // A ring lasts 30 s.
};

// Answers a function that gives the token of the moment.
function signer({ key, keyId, teamId }) {
  let token;
  let made = -Infinity;
  return () => {
    if (now() - made >= TOKEN_SECONDS) {
      made = now();
      const text = `${json({ alg: 'ES256', kid: keyId })}.${json({ iss: teamId, iat: made })}`;
      token = `${text}.${sign('sha256', Buffer.from(text), { key, dsaEncoding: 'ieee-p1363' }).toString('base64url')}`;
    }
    return token;
  };
}

// What to send for a request's text, or null when it is no push. A device token is only ever hex, so it cannot leave its
// place in the path.
function pushOf(text) {
  let asked;
  try {
    asked = JSON.parse(text);
  } catch {
    return null;
  }
  const kind = Object.hasOwn(KINDS, asked?.kind) ? KINDS[asked.kind] : null;
  if (!kind || typeof asked.token !== 'string' || !/^[0-9a-f]{64,200}$/i.test(asked.token)) return null;
  if (typeof asked.record !== 'object' || asked.record === null || Array.isArray(asked.record)) return null;
  const body = Buffer.from(JSON.stringify({ aps: kind.aps, record: asked.record }));
  if (body.length > kind.most) return null;
  return {
    headers: {
      ':method': 'POST', ':path': `/3/device/${asked.token}`, 'apns-push-type': asked.kind, 'apns-topic': kind.topic,
      'apns-priority': '10', 'apns-expiration': String(now() + kind.seconds),
    },
    body,
  };
}

// Answers Apple's status, or null when none came. A connection for each push: they are 15 s apart, and one kept open would
// die unnoticed while the computer sleeps. Never sent twice, because the first may have arrived.
function send(apple, authorization, { headers, body }) {
  return new Promise(done => {
    const session = connect(apple);
    const end = status => {
      clearTimeout(timer);
      session.destroy();
      done(status);
    };
    const timer = setTimeout(end, ANSWER_MS, null);
    session.on('error', () => end(null));
    session.on('close', () => end(null));
    const request = session.request({ ...headers, authorization });
    request.on('error', () => end(null));
    request.on('response', answer => end(answer[constants.HTTP2_HEADER_STATUS]));
    request.end(body);
  });
}

// The request's text, or null when it is too long.
async function textOf(request) {
  const parts = [];
  let length = 0;
  for await (const part of request) {
    length += part.length;
    if (length <= REQUEST_BYTES) parts.push(part);
  }
  return length <= REQUEST_BYTES ? Buffer.concat(parts).toString() : null;
}

// Starts the sender with a key object. `apple` is for the test. Answers { url, stop() }.
export async function serve({ key, keyId, teamId, port, apple = APPLE }) {
  const token = signer({ key, keyId, teamId });
  const server = createServer(async (request, response) => {
    const answer = (code, value) => {
      response.writeHead(code, { 'content-type': 'application/json' });
      response.end(JSON.stringify(value));
    };
    try {
      const text = await textOf(request);
      // A web page may post to loopback, but not as this type without a question first, which is refused here.
      const asked = request.method === 'POST' && request.headers['content-type'] === 'application/json';
      const push = asked && text !== null ? pushOf(text) : null;
      if (!push) return answer(400, { error: 'E_INPUT' });
      const status = await send(apple, `bearer ${token()}`, push);
      return status === null ? answer(502, { error: 'E_NO_ANSWER' }) : answer(200, { status });
    } catch {
      return response.destroy(); // Whatever went wrong, its text may name a phone.
    }
  });
  await new Promise((done, failed) => {
    server.once('error', failed);
    server.listen(port, '127.0.0.1', done);
  });
  const stop = () => new Promise(done => {
    server.close(done);
    server.closeAllConnections();
  });
  return { url: `http://127.0.0.1:${server.address().port}/`, stop };
}

async function main() {
  const refuse = text => {
    console.error(`send-push: ${text}`);
    process.exit(2);
  };
  let values;
  try {
    ({ values } = parseArgs({ options: { serve: { type: 'boolean' }, port: { type: 'string', default: '18555' } } }));
  } catch {
    values = {};
  }
  if (!values.serve || !/^\d{1,5}$/.test(values.port) || Number(values.port) > 65535) refuse('usage: send-push.mjs --serve [--port 18555]');
  const [file, keyId, teamId] = VARIABLES.map(name => process.env[name]);
  if (!file || !keyId || !teamId) refuse(`the owner sets ${VARIABLES.join(', ')} in this terminal first`);
  let key;
  try {
    key = createPrivateKey(readFileSync(file));
  } catch {
    // Without the reason: it names the path.
  }
  if (key?.asymmetricKeyDetails?.namedCurve !== 'prime256v1') refuse('M0_APNS_KEY names no key that Apple gives for pushes');
  let sender;
  try {
    sender = await serve({ key, keyId, teamId, port: Number(values.port) });
  } catch (e) {
    console.error(`send-push: cannot listen on port ${values.port}: ${e.code}`);
    process.exit(1);
  }
  for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP']) process.on(signal, () => void sender.stop().then(() => process.exit(0)));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
