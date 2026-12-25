import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createECDH, createPublicKey, generateKeyPairSync, verify } from 'node:crypto';
import { encrypt, vapid } from './web-push.mjs';

test('the_rfc_8291_example_encrypts_to_the_published_bytes', () => {
  // RFC 8291, section 5 and appendix A. Published values: no key of ours.
  const sender = createECDH('prime256v1');
  sender.setPrivateKey(Buffer.from('yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw', 'base64url'));
  const body = encrypt(
    'When I grow up, I want to be a watermelon',
    'BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4',
    'BTBZMqHH6r4Tts7J_aSIgg',
    { sender, salt: Buffer.from('DGv6ra1nlYgDCS1FRnbzlw', 'base64url') },
  );
  assert.equal(body.toString('base64url'),
    'DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN');
});

test('the_vapid_token_names_only_the_push_origin', () => {
  const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' });
  const header = vapid('https://push.example.net/send/the-address-of-one-phone?x=1', privateKey);
  const [, token, k] = /^vapid t=([\w.-]+), k=([\w-]+)$/.exec(header);
  const [head, claims, signature] = token.split('.');
  const said = JSON.parse(Buffer.from(claims, 'base64url'));
  assert.deepEqual(Object.keys(said).sort(), ['aud', 'exp', 'sub']);
  assert.equal(said.aud, 'https://push.example.net');
  assert.equal(said.sub, 'mailto:push@example.invalid');
  const ahead = said.exp - Date.now() / 1000;
  assert.ok(ahead > 0 && ahead <= 24 * 3600, 'RFC 8292 allows at most 24 hours');
  assert.deepEqual(JSON.parse(Buffer.from(head, 'base64url')), { typ: 'JWT', alg: 'ES256' });
  // The service checks the signature with the key in the header, so the test does too.
  const point = Buffer.from(k, 'base64url');
  assert.equal(point.length, 65);
  const key = createPublicKey({ format: 'jwk', key: {
    kty: 'EC', crv: 'P-256', x: point.subarray(1, 33).toString('base64url'), y: point.subarray(33).toString('base64url'),
  } });
  assert.ok(verify('sha256', `${head}.${claims}`, { key, dsaEncoding: 'ieee-p1363' }, Buffer.from(signature, 'base64url')));
});
