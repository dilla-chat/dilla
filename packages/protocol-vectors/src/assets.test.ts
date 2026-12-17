import { describe, expect, it } from 'vitest';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { AAD_ASSET_MLS, AAD_AVATAR, AAD_CALL_STATE_MLS, AAD_EMOJI, AAD_ICON, AAD_PLAY_MLS, AAD_SOUND, ASSET_ID_CONTEXT, AssetVectorError, SIG_CONTEXT, assetVectors, checkCallState, checkEnvelope, checkPlay, checkRecordAssetId, deriveAssetId, nameProblem,
  NAME_24_EMOJI, NAME_96_RAW_BYTES, NAME_97_RAW_BYTES, emojiProblem, openPicture, openSound, pictureProblem } from './assets.ts';
import { decode, encode, type CborValue } from './cbor.ts';
import { keyFromSeed, verify } from './ed25519.ts';
import { sha256 } from './hmac.ts';
import { fromHex, hex, utf8 } from './bytes.ts';
import { VECTORS_DIR } from './generate.ts';

type Rec = { name: string; community_id: string; dsk_seed: string; dsk_pub: string; record_cbor: string; signing_bytes: string; sig: string };
type Env = { name: string; op: number; cbor: string; length: number };
type Play = { name: string; op: number; class: number; cbor: string };
type CallState = { name: string; class: number; cbor: string; kind: number; height?: number; fps?: number; streams?: string[]; seq: number };
type Reject = { name: string; target: 'envelope' | 'play' | 'call_state' | 'record'; community_id?: string; cbor: string; error: string };
const file = JSON.parse(readFileSync(join(VECTORS_DIR, 'assets.json'), 'utf8')) as {
  version: number; aad_asset_mls: string; aad_play_mls: string; aad_call_state_mls: string;
  binding_kind4: { community_id: string; target_id: string; kind: number; media_version: number; e2ee_version: number; cbor: string };
  records: Rec[]; envelopes: Env[]; plays: Play[]; call_states: CallState[];
  sound_blob: { aad: string; clip: string; key: string; nonce: string; stored: string; blob_id: string; size: number };
  picture_blobs: { name: string; aad: string; plain: string; key: string; nonce: string; stored: string; blob_id: string; size: number }[];
  rejects: Reject[];
};

function codeOf(f: () => unknown): string {
  try { f(); return 'accepted'; } catch (e) { if (e instanceof AssetVectorError) return e.code; throw e; }
}
async function codeOfAsync(f: () => Promise<unknown>): Promise<string> {
  try { await f(); return 'accepted'; } catch (e) { if (e instanceof AssetVectorError) return e.code; throw e; }
}

describe('wire 8 assets (protocol/vectors/assets.json)', () => {
  it('names the frozen strings', () => {
    expect([SIG_CONTEXT, AAD_ASSET_MLS, AAD_PLAY_MLS, AAD_SOUND, ASSET_ID_CONTEXT]).toEqual(['dilla asset v1', 'dilla asset v1', 'dilla play v1', 'dilla sound v1', 'dilla asset id v1']);
    expect(file.aad_asset_mls).toBe(hex(utf8('dilla asset v1')));
    expect(file.aad_play_mls).toBe(hex(utf8('dilla play v1')));
    expect(AAD_CALL_STATE_MLS).toBe('dilla call state v1');
    expect(file.aad_call_state_mls).toBe(hex(utf8('dilla call state v1')));
    expect(file.sound_blob.aad).toBe(hex(utf8('dilla sound v1')));
  });

  it('binds a kind-4 group to its community', () => {
    const b = file.binding_kind4;
    expect([b.kind, b.media_version, b.e2ee_version]).toEqual([4, 0, 1]);
    expect(b.target_id).toBe(b.community_id);
    const arr = decode(fromHex(b.cbor)) as CborValue[];
    expect(arr.length).toBe(8);
    expect(hex(arr[2] as Uint8Array)).toBe(b.community_id);
    expect(hex(arr[3] as Uint8Array)).toBe(b.target_id);
    expect(arr[4]).toBe(4);
  });

  it('a record signs the context, the community (empty for kind 2) and the first nine elements', async () => {
    expect(file.records.length).toBe(7);
    expect(file.records.map((r) => (decode(fromHex(r.record_cbor)) as CborValue[])[1])).toEqual([0, 0, 0, 1, 2, 3, 3]);
    expect(file.records.map((r) => r.community_id.length)).toEqual([32, 32, 32, 32, 0, 32, 32]);
    for (const r of file.records) {
      const rec = decode(fromHex(r.record_cbor)) as CborValue[];
      expect(rec.length, r.name).toBe(10);
      const want = encode([SIG_CONTEXT, fromHex(r.community_id), ...rec.slice(0, 9)]);
      expect(r.signing_bytes, r.name).toBe(hex(want));
      expect(hex(rec[9] as Uint8Array), r.name).toBe(r.sig);
      const pub = (await keyFromSeed(fromHex(r.dsk_seed))).publicKey;
      expect(hex(pub), r.name).toBe(r.dsk_pub);
      expect(await verify(pub, want, fromHex(r.sig)), r.name).toBe(true);
      // Another community's context does not verify.
      expect(await verify(pub, encode([SIG_CONTEXT, new Uint8Array(16), ...rec.slice(0, 9)]), fromHex(r.sig)), r.name).toBe(false);
      expect(codeOf(() => checkEnvelope(encode([1, 0, rec]))), r.name).toBe('accepted');
      // asset_id is derived from the community and blob_id.
      expect(hex(rec[0] as Uint8Array), r.name).toBe(hex(await deriveAssetId(fromHex(r.community_id), rec[2] as Uint8Array)));
      expect(await codeOfAsync(() => checkRecordAssetId(fromHex(r.community_id), fromHex(r.record_cbor))), r.name).toBe('accepted');
      expect(await codeOfAsync(() => checkRecordAssetId(new Uint8Array(16), fromHex(r.record_cbor))), r.name).toBe('E_ASSET_STRUCTURE');
    }
  });

  it('carries one envelope per op, each accepted', () => {
    expect(file.envelopes.map((e) => e.op)).toEqual([0, 1, 2, 3, 1, 4, 5]);
    for (const e of file.envelopes) {
      expect(checkEnvelope(fromHex(e.cbor)).op, e.name).toBe(e.op);
      expect(fromHex(e.cbor).length, e.name).toBe(e.length);
    }
  });

  it('a snapshot of 48 records is one part under 16 KB', () => {
    const snap = file.envelopes.find((e) => e.op === 2)!;
    const body = (decode(fromHex(snap.cbor)) as CborValue[])[2] as CborValue[];
    expect([body[1], body[2]]).toEqual([0, 1]);
    expect((body[3] as CborValue[]).length).toBe(48);
    expect(checkEnvelope(fromHex(snap.cbor)).records).toBe(48);
    expect(snap.length).toBeLessThan(16 * 1024);
  });

  it('carries a play and a stop with their classes', () => {
    expect(file.plays.map((p) => [p.op, p.class])).toEqual([[0, 3], [1, 4]]);
    for (const p of file.plays) expect(checkPlay(fromHex(p.cbor)).op, p.name).toBe(p.op);
    const [play, stop] = file.plays.map((p) => decode(fromHex(p.cbor)) as CborValue[]);
    expect(hex(stop![2] as Uint8Array)).toBe(hex(play![2] as Uint8Array));
    expect(stop![3]).toBe(null);
  });

  it('carries a call state of class 6, a versioned array (wire 10)', () => {
    expect(file.call_states.map((c) => [c.class, c.kind])).toEqual([[6, 1], [6, 2]]);
    for (const c of file.call_states) {
      const got = checkCallState(fromHex(c.cbor));
      const v = decode(fromHex(c.cbor)) as CborValue[];
      expect(got.kind, c.name).toBe(c.kind);
      if (got.kind === 1) {
        expect([got.height, got.fps, got.seq], c.name).toEqual([c.height, c.fps, c.seq]);
        expect([v.length, v[0], v[1]]).toEqual([6, 1, 1]);
      } else {
        expect([got.streams.map(hex), got.seq], c.name).toEqual([c.streams, c.seq]);
        expect([v.length, v[0], v[1]]).toEqual([4, 1, 2]);
      }
    }
  });

  it('refuses a bad watched set (wire 10, call-state kind 2)', () => {
    const names = file.rejects.filter((r) => r.target === 'call_state').map((r) => r.name);
    for (const n of ['a watched set of 17 streams', 'a watched set naming a stream twice', 'a watched set out of order', 'a watched set with a stream of 15 bytes', 'a watched set of five elements', 'a call state of seven elements', 'a call state of kind 3']) {
      expect(names).toContain(n);
    }
  });

  it('the sound blob opens with aad "dilla sound v1" and blob_id is sha256(stored)', async () => {
    const s = file.sound_blob;
    expect(hex(await sha256(fromHex(s.stored)))).toBe(s.blob_id);
    const clip = await openSound(fromHex(s.key), fromHex(s.nonce), fromHex(s.stored));
    expect(hex(clip)).toBe(s.clip);
    expect(clip.length).toBe(s.size);
    expect(new TextDecoder().decode(clip.subarray(0, 4))).toBe('RIFF');
    // The record that names it carries its blob_id, key, nonce and size.
    const rec = decode(fromHex(file.records[0]!.record_cbor)) as CborValue[];
    expect([hex(rec[2] as Uint8Array), hex(rec[3] as Uint8Array), hex(rec[4] as Uint8Array), rec[5]]).toEqual([s.blob_id, s.key, s.nonce, s.size]);
  });

  it('a picture blob opens only under its own aad', async () => {
    expect(file.picture_blobs.map((b) => b.aad)).toEqual([hex(utf8(AAD_ICON)), hex(utf8(AAD_AVATAR)), hex(utf8(AAD_EMOJI))]);
    const [icon, avatar, emoji] = file.picture_blobs;
    for (const [b, aad, other] of [[icon!, AAD_ICON, AAD_AVATAR], [avatar!, AAD_AVATAR, AAD_ICON], [emoji!, AAD_EMOJI, AAD_ICON]] as const) {
      expect(hex(await sha256(fromHex(b.stored))), b.name).toBe(b.blob_id);
      const plain = await openPicture(aad, fromHex(b.key), fromHex(b.nonce), fromHex(b.stored));
      expect([hex(plain), plain.length], b.name).toEqual([b.plain, b.size]);
      await expect(openPicture(other, fromHex(b.key), fromHex(b.nonce), fromHex(b.stored)), b.name).rejects.toThrow();
    }
    // The kind-1, kind-2 and animated kind-3 records name these blobs, and their parts lie inside them.
    for (const [i, b] of [[3, icon!], [4, avatar!], [6, emoji!]] as const) {
      const rec = decode(fromHex(file.records[i].record_cbor)) as CborValue[];
      expect([hex(rec[2] as Uint8Array), hex(rec[3] as Uint8Array), hex(rec[4] as Uint8Array), rec[5]]).toEqual([b.blob_id, b.key, b.nonce, b.size]);
    }
  });

  it('applies the picture meta limits', () => {
    const still = ['image/png', 0, 256, 256, [0, 64], null];
    const anim = ['image/gif', 1, 128, 128, [0, 64], [64, 32]];
    expect([pictureProblem(still, 64), pictureProblem(anim, 96)]).toEqual([null, null]);
    expect(pictureProblem(['image/png', 0, 257, 256, [0, 64], null], 64)).not.toBe(null);
    expect(pictureProblem(['image/gif', 1, 129, 128, [0, 64], [64, 32]], 96)).not.toBe(null);
    expect(pictureProblem(['image/gif', 1, 128, 128, [0, 64], null], 96)).not.toBe(null);
    expect(pictureProblem(['image/gif', 0, 128, 128, [0, 64], null], 96)).not.toBe(null);
    expect(pictureProblem(['image/gif', 1, 128, 128, [0, 64], [63, 33]], 96)).not.toBe(null);
    expect(pictureProblem(anim, 95)).not.toBe(null);
    expect(pictureProblem(['image/webp', 0, 256, 256, [0, 64], null], 64)).not.toBe(null);
  });

  it('applies the emoji meta limits (wire 10)', () => {
    const still = ['party_blob', 'image/png', 0, 128, 128, [0, 64], null];
    const anim = ['Dance_2', 'image/gif', 1, 128, 96, [0, 64], [64, 32]];
    expect([emojiProblem(still, 64), emojiProblem(anim, 96)]).toEqual([null, null]);
    expect(emojiProblem(['ab', ...still.slice(1)], 64)).toBe(null);
    expect(emojiProblem(['n'.repeat(32), ...still.slice(1)], 64)).toBe(null);
    for (const name of ['a', 'n'.repeat(33), 'smile-1', 'p\u00e4rty', 'a b']) expect(emojiProblem([name, ...still.slice(1)], 64), name).not.toBe(null);
    // Sides 1 to 128 for stills and animations alike.
    expect(emojiProblem(['party', 'image/png', 0, 129, 128, [0, 64], null], 64)).not.toBe(null);
    expect(emojiProblem(['party', 'image/gif', 1, 128, 129, [0, 64], [64, 32]], 96)).not.toBe(null);
    // PNG or GIF only (ruling R5); a GIF is animated and carries a still.
    expect(emojiProblem(['party', 'image/jpeg', 0, 128, 128, [0, 64], null], 64)).not.toBe(null);
    expect(emojiProblem(['party', 'image/gif', 1, 128, 128, [0, 64], null], 96)).not.toBe(null);
    // The stored bytes, plaintext and tag, are at most 262 144.
    const big = ['party', 'image/png', 0, 128, 128, [0, 262_128], null];
    expect([emojiProblem(big, 262_128), emojiProblem(big, 262_129)].map((p) => p === null)).toEqual([true, false]);
  });

  it('applies the name byte limit to the raw string and the scalar limit after NFC (R11)', () => {
    expect(nameProblem(NAME_24_EMOJI)).toBe(null);
    expect(utf8(NAME_24_EMOJI).length).toBe(96);
    expect(nameProblem(NAME_96_RAW_BYTES)).toBe(null);
    expect([utf8(NAME_97_RAW_BYTES).length, [...NAME_97_RAW_BYTES.normalize('NFC')].length]).toEqual([97, 24]);
    expect(nameProblem(NAME_97_RAW_BYTES)).toBe('name over 96 bytes');
    expect(nameProblem('  ')).not.toBe(null);
  });

  it('every reject names its code', async () => {
    const codes = new Set(['E_ASSET_STRUCTURE', 'E_ASSET_META', 'E_ASSET_KIND', 'E_ASSET_SNAPSHOT', 'E_PLAY_STRUCTURE', 'E_CALL_STATE_STRUCTURE']);
    for (const code of codes) expect(file.rejects.some((r) => r.error === code), code).toBe(true);
    for (const r of file.rejects) {
      expect(codes.has(r.error), r.name).toBe(true);
      const got = r.target === 'record'
        ? await codeOfAsync(() => checkRecordAssetId(fromHex(r.community_id!), fromHex(r.cbor)))
        : codeOf(() => r.target === 'envelope' ? checkEnvelope(fromHex(r.cbor)) : r.target === 'play' ? checkPlay(fromHex(r.cbor)) : checkCallState(fromHex(r.cbor)));
      expect(got, r.name).toBe(r.error);
      // A record reject decodes as an add: only the receiver's asset_id check refuses it.
      if (r.target === 'record') expect(codeOf(() => checkEnvelope(encode([1, 0, decode(fromHex(r.cbor))]))), r.name).toBe('accepted');
      expect(r.target === 'play', r.name).toBe(r.error === 'E_PLAY_STRUCTURE');
      expect(r.target === 'call_state', r.name).toBe(r.error === 'E_CALL_STATE_STRUCTURE');
    }
  });

  it('is deterministic', async () => {
    const j = (o: unknown) => JSON.stringify(o, (_, v) => v instanceof Uint8Array ? hex(v) : v);
    expect(j(await assetVectors())).toBe(j(await assetVectors()));
  });
});
