import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { safetyNumber, sas, recoveryKeyBase32, deriveRecoveryKeys, credentialIdentity, decimalDigits, sessionPreimage } from './identity.ts';
import { decode } from './cbor.ts';
import { hex, fromHex } from './bytes.ts';

describe('decimal digits', () => {
  it('renders a hash as a zero-padded 78-digit decimal string', () => {
    assert.strictEqual(decimalDigits(new Uint8Array(32)), '0'.repeat(78));
    assert.strictEqual(decimalDigits(fromHex('00'.repeat(31) + '01')), '0'.repeat(77) + '1');
    assert.strictEqual(decimalDigits(fromHex('ff'.repeat(32))), '115792089237316195423570985008687907853269984665640564039457584007913129639935');
  });
});

describe('safety number', () => {
  it('is 60 digits, symmetric, and depends on both keys', async () => {
    const a = fromHex('01'.repeat(32)), b = fromHex('02'.repeat(32));
    const ab = await safetyNumber(a, b), ba = await safetyNumber(b, a);
    assert.match(ab, /^\d{60}$/);
    assert.strictEqual(ab, ba);
    assert.notStrictEqual(await safetyNumber(a, fromHex('03'.repeat(32))), ab);
  });
});

describe('SAS', () => {
  it('is the first 30 digits of the padded decimal of the epoch authenticator', () => {
    const ea = fromHex('ff'.repeat(32));
    assert.strictEqual(sas(ea), '115792089237316195423570985008');
    assert.strictEqual(sas(new Uint8Array(32)), '0'.repeat(30));
  });
});

describe('recovery key', () => {
  it('encodes 256 bits as 52 Crockford base32 characters', () => {
    assert.strictEqual(recoveryKeyBase32(new Uint8Array(32)), '0'.repeat(52));
    const s = recoveryKeyBase32(fromHex('ff'.repeat(32)));
    assert.strictEqual(s.length, 52);
    assert.match(s, /^[0-9A-HJKMNP-TV-Z]{52}$/);
  });
  it('derives distinct header and archive keys with the documented labels', async () => {
    const rk = fromHex('0b'.repeat(32));
    const { header, archive } = await deriveRecoveryKeys(rk);
    assert.strictEqual(header.length, 32); assert.strictEqual(archive.length, 32);
    assert.notStrictEqual(hex(header), hex(archive));
  });
});

describe('session preimage', () => {
  it('is 81 bytes with every field at its documented offset', () => {
    const instanceId = fromHex('00112233445566778899aabbccddeeff');
    const deviceId = fromHex('0102030405060708090a0b0c0d0e0f10');
    const nonce = fromHex('ab'.repeat(32));
    const p = sessionPreimage(instanceId, deviceId, nonce, 0);
    assert.strictEqual(p.length, 81);
    assert.strictEqual(new TextDecoder().decode(p.subarray(0, 16)), 'dilla session v1');
    assert.strictEqual(hex(p.subarray(16, 32)), hex(instanceId));
    assert.strictEqual(hex(p.subarray(32, 48)), hex(deviceId));
    assert.strictEqual(hex(p.subarray(48, 80)), hex(nonce));
    assert.strictEqual(p[80], 0);
  });
  it('binds the purpose, so a renew signature is not an establish signature', () => {
    const a = sessionPreimage(fromHex('00'.repeat(16)), fromHex('11'.repeat(16)), fromHex('22'.repeat(32)), 0);
    const b = sessionPreimage(fromHex('00'.repeat(16)), fromHex('11'.repeat(16)), fromHex('22'.repeat(32)), 1);
    assert.notStrictEqual(hex(a), hex(b));
  });
  it('refuses a wrong-length field', () => {
    assert.throws(() => sessionPreimage(fromHex('00'.repeat(15)), fromHex('11'.repeat(16)), fromHex('22'.repeat(32)), 0));
    assert.throws(() => sessionPreimage(fromHex('00'.repeat(16)), fromHex('11'.repeat(15)), fromHex('22'.repeat(32)), 0));
    assert.throws(() => sessionPreimage(fromHex('00'.repeat(16)), fromHex('11'.repeat(16)), fromHex('22'.repeat(31)), 0));
  });
});

describe('credential identity', () => {
  it('is a 10-element fixed-position array', () => {
    const b = credentialIdentity({ umkPub: fromHex('a1'.repeat(32)), userId: fromHex('b1'.repeat(16)), deviceId: fromHex('c1'.repeat(16)), kind: 0, tier: 0, signerTier: 0, sskPub: fromHex('d1'.repeat(32)), sigUmkSsk: fromHex('e1'.repeat(64)), sigSskDev: fromHex('f1'.repeat(64)) });
    const arr = decode(b) as unknown[];
    assert.strictEqual(arr.length, 10);
    assert.strictEqual(arr[0], 1);
    assert.strictEqual(arr[4], 0);
    assert.strictEqual(hex(arr[7] as Uint8Array), 'd1'.repeat(32));
  });
});
