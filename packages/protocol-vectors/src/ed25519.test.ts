import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { keyFromSeed, sign, verify } from './ed25519.ts';
import { sskMessage, dskMessage } from './identity.ts';
import { fromHex, hex } from './bytes.ts';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { VECTORS_DIR } from './generate.ts';

describe('Ed25519 through WebCrypto', () => {
  it('derives the same key pair from the same seed every time', async () => {
    const a = await keyFromSeed(new Uint8Array(32).fill(0x41));
    const b = await keyFromSeed(new Uint8Array(32).fill(0x41));
    assert.strictEqual(hex(a.publicKey), hex(b.publicKey));
    assert.strictEqual(a.publicKey.length, 32);

    const c = await keyFromSeed(new Uint8Array(32).fill(0x42));
    assert.notStrictEqual(hex(c.publicKey), hex(a.publicKey));
  });

  it('produces 64-byte signatures that verify and that reject a flipped bit', async () => {
    const key = await keyFromSeed(new Uint8Array(32).fill(0x41));
    const message = new TextEncoder().encode('dilla');
    const sig = await sign(key.privateKey, message);
    assert.strictEqual(sig.length, 64);
    assert.strictEqual(await verify(key.publicKey, message, sig), true);

    const bad = Uint8Array.from(sig);
    bad[0] ^= 0x01;
    assert.strictEqual(await verify(key.publicKey, message, bad), false);
    assert.strictEqual(await verify(key.publicKey, new TextEncoder().encode('dillb'), sig), false);
  });

  it('rejects a seed that is not 32 bytes', async () => {
    await assert.rejects(keyFromSeed(new Uint8Array(31)));
  });
});

describe('committed identity vectors', () => {
  const doc = JSON.parse(readFileSync(join(VECTORS_DIR, 'identity.json'), 'utf8'));

  it('carries real signatures, not filler bytes', () => {
    const f = doc.credential_identity.fields;
    assert.notStrictEqual(f.sig_umk_ssk, '17'.repeat(64));
    assert.notStrictEqual(f.sig_ssk_dev, '28'.repeat(64));
    assert.strictEqual(f.sig_umk_ssk.length, 128);
    assert.strictEqual(f.sig_ssk_dev.length, 128);
  });

  it('carries the private material a verifier needs to reproduce both signatures', () => {
    assert.strictEqual(doc.credential_identity.umk_priv.length, 64);
    assert.strictEqual(doc.credential_identity.ssk_priv.length, 64);
    assert.strictEqual(doc.credential_identity.dsk_pub.length, 64);
  });

  it('verifies sig_umk_ssk against umk_pub over "dilla ssk v1" || ssk_pub', async () => {
    const f = doc.credential_identity.fields;
    assert.strictEqual(await verify(
        fromHex(f.umk_pub),
        sskMessage(fromHex(f.ssk_pub)),
        fromHex(f.sig_umk_ssk),
      ), true);
  });

  it('verifies sig_ssk_dev against ssk_pub over the dsk message', async () => {
    const f = doc.credential_identity.fields;
    assert.strictEqual(await verify(
        fromHex(f.ssk_pub),
        dskMessage(
          fromHex(f.device_id),
          fromHex(doc.credential_identity.dsk_pub),
          f.kind,
          f.tier,
          f.signer_tier,
        ),
        fromHex(f.sig_ssk_dev),
      ), true);
  });

  it('reproduces both signatures from the recorded private keys', async () => {
    const f = doc.credential_identity.fields;
    const umk = await keyFromSeed(fromHex(doc.credential_identity.umk_priv));
    const ssk = await keyFromSeed(fromHex(doc.credential_identity.ssk_priv));
    assert.strictEqual(hex(umk.publicKey), f.umk_pub);
    assert.strictEqual(hex(ssk.publicKey), f.ssk_pub);
    assert.strictEqual(hex(await sign(umk.privateKey, sskMessage(fromHex(f.ssk_pub)))), f.sig_umk_ssk);
    assert.strictEqual(hex(
        await sign(
          ssk.privateKey,
          dskMessage(
            fromHex(f.device_id),
            fromHex(doc.credential_identity.dsk_pub),
            f.kind,
            f.tier,
            f.signer_tier,
          ),
        ),
      ), f.sig_ssk_dev);
  });
});
