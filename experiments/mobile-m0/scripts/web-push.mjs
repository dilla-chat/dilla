// Web Push as our own server would send it: the body encrypted for one phone (RFC 8291 over RFC 8188), the request signed
// with our own key (RFC 8292), straight to the push service. Node's crypto and nothing else.
// Never prints anything: the address of a phone, its keys and the signature are secrets, and `send` answers a status alone.
import {
  createCipheriv, createECDH, createPrivateKey, createPublicKey, generateKeyPairSync, hkdfSync, randomBytes, sign,
} from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const RECORD = 4096;
// The service of the spike. An address that names another host is not one the phone got from it.
const SERVICE = 'https://fcm.googleapis.com';
// The contact RFC 8292 wants. `.invalid` belongs to nobody.
const CONTACT = 'mailto:push@example.invalid';

const bytes = text => Buffer.from(text, 'base64url');
const json = value => Buffer.from(JSON.stringify(value)).toString('base64url');
const hkdf = (secret, salt, info, length) => Buffer.from(hkdfSync('sha256', secret, salt, info, length));

// The body for a phone with these keys. `fixed` holds a sender key and a salt for the published example; a real push has
// new ones each time.
export function encrypt(plain, p256dh, auth, fixed = {}) {
  const sender = fixed.sender ?? createECDH('prime256v1');
  if (!fixed.sender) sender.generateKeys();
  const salt = fixed.salt ?? randomBytes(16);
  const phone = bytes(p256dh);
  const own = sender.getPublicKey();
  const secret = hkdf(sender.computeSecret(phone), bytes(auth), Buffer.concat([Buffer.from('WebPush: info\0'), phone, own]), 32);
  const key = hkdf(secret, salt, 'Content-Encoding: aes128gcm\0', 16);
  const nonce = hkdf(secret, salt, 'Content-Encoding: nonce\0', 12);
  const text = Buffer.concat([Buffer.from(plain), Buffer.from([2])]); // 2 ends the last record, and there is only one
  if (text.length + 16 > RECORD) throw new Error('the push is too long for one record');
  const size = Buffer.alloc(5);
  size.writeUInt32BE(RECORD);
  size[4] = own.length;
  const cipher = createCipheriv('aes-128-gcm', key, nonce);
  return Buffer.concat([salt, size, own, cipher.update(text), cipher.final(), cipher.getAuthTag()]);
}

// The public half as push services and phones want it: the uncompressed point, base64url.
export function publicPoint(key) {
  const { x, y } = createPublicKey(key).export({ format: 'jwk' });
  return Buffer.concat([Buffer.from([4]), bytes(x), bytes(y)]).toString('base64url');
}

// The Authorization header. The token names the service's origin and never the address, and holds for 12 hours.
export function vapid(endpoint, key) {
  const claims = { aud: new URL(endpoint).origin, exp: Math.floor(Date.now() / 1000) + 12 * 3600, sub: CONTACT };
  const text = `${json({ typ: 'JWT', alg: 'ES256' })}.${json(claims)}`;
  const signature = sign('sha256', Buffer.from(text), { key, dsaEncoding: 'ieee-p1363' }).toString('base64url');
  return `vapid t=${text}.${signature}, k=${publicPoint(key)}`;
}

// The spike's throwaway signing key, made at the first use. Only its owner can read the file.
export function signingKey() {
  if (!process.env.M0_OUT) throw new Error('M0_OUT is not set: source scripts/env.sh first');
  const file = join(process.env.M0_OUT, 'state', 'e-vapid.pem');
  try {
    return createPrivateKey(readFileSync(file));
  } catch (e) {
    if (e.code !== 'ENOENT') throw e;
  }
  const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' });
  writeFileSync(file, privateKey.export({ type: 'pkcs8', format: 'pem' }), { mode: 0o600, flag: 'wx' });
  return privateKey;
}

/** The service did not answer: no fault of the request. */
export class NoAnswer extends Error {}

// Answers the service's status: 201 is accepted. Throws NoAnswer when there was none, and another error when the request
// could not be made; neither text holds the address.
export async function send({ endpoint, p256dh, auth, body, urgency = 'high', ttl = 3600 }) {
  if (new URL(endpoint).origin !== SERVICE) throw new Error('the address is not of the push service this spike uses');
  const request = {
    method: 'POST',
    headers: {
      authorization: vapid(endpoint, signingKey()), 'content-encoding': 'aes128gcm', 'content-type': 'application/octet-stream',
      ttl: String(ttl), urgency,
    },
    body: encrypt(body, p256dh, auth),
    redirect: 'manual',
    signal: AbortSignal.timeout(30_000),
  };
  let answer;
  try {
    answer = await fetch(endpoint, request);
  } catch (e) {
    throw new NoAnswer(`no answer from the push service: ${e.cause?.code ?? e.name}`);
  }
  await answer.body?.cancel();
  return answer.status;
}
