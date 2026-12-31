import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { AAD_ASSET_MLS, AAD_AVATAR, AAD_CALL_STATE_MLS, AAD_EMOJI, AAD_ICON, AAD_PLAY_MLS, AAD_SOUND, ASSET_ID_CONTEXT, AssetVectorError, SIG_CONTEXT, assetVectors, checkCallState, checkEnvelope, checkPlay, checkRecordAssetId, deriveAssetId, nameProblem,
  EDIT_CONTEXT, EDIT_SEALED_LEN, NAME_24_EMOJI, NAME_96_RAW_BYTES, NAME_97_RAW_BYTES, editSigningBytes, emojiProblem, openEdit, openPicture, openSound, pictureProblem } from './assets.ts';
import { decode, encode, type CborValue } from './cbor.ts';
import { keyFromSeed, verify } from './ed25519.ts';
import { sha256 } from './hmac.ts';
import { fromHex, hex, utf8 } from './bytes.ts';
import { VECTORS_DIR } from './generate.ts';

type Rec = { name: string; community_id: string; dsk_seed: string; dsk_pub: string; record_cbor: string; signing_bytes: string; sig: string };
type Env = { name: string; op: number; cbor: string; length: number };
type Play = { name: string; op: number; class: number; cbor: string };
type CallState = { name: string; class: number; cbor: string; kind: number; height?: number; fps?: number; streams?: string[]; line?: string; text?: string; seq: number };
type Reject = { name: string; target: 'envelope' | 'play' | 'call_state' | 'record'; community_id?: string; cbor: string; error: string };
type EditGiven = { name: string; community_id: string; asset_id: string; key: string; rev: number; editor_device: string; dsk_pub: string; sealed: string };
type Edit = EditGiven & { nonce: string; label: string; icon: string; dsk_seed: string; signing_bytes: string; sig: string };
const file = JSON.parse(readFileSync(join(VECTORS_DIR, 'assets.json'), 'utf8')) as {
  version: number; aad_asset_mls: string; aad_play_mls: string; aad_call_state_mls: string;
  binding_kind4: { community_id: string; target_id: string; kind: number; media_version: number; e2ee_version: number; cbor: string };
  records: Rec[]; envelopes: Env[]; plays: Play[]; call_states: CallState[];
  sound_blob: { aad: string; clip: string; key: string; nonce: string; stored: string; blob_id: string; size: number };
  picture_blobs: { name: string; aad: string; plain: string; key: string; nonce: string; stored: string; blob_id: string; size: number }[];
  asset_edits: Edit[];
  edit_rejects: (EditGiven & { error: string })[];
  rejects: Reject[];
};
const openGiven = (e: EditGiven) => openEdit(fromHex(e.key), { communityId: fromHex(e.community_id), assetId: fromHex(e.asset_id), rev: e.rev }, fromHex(e.editor_device), fromHex(e.dsk_pub), fromHex(e.sealed));

function codeOf(f: () => unknown): string {
  try { f(); return 'accepted'; } catch (e) { if (e instanceof AssetVectorError) return e.code; throw e; }
}
async function codeOfAsync(f: () => Promise<unknown>): Promise<string> {
  try { await f(); return 'accepted'; } catch (e) { if (e instanceof AssetVectorError) return e.code; throw e; }
}

describe('wire 8 assets (protocol/vectors/assets.json)', () => {
  it('names the frozen strings', () => {
    assert.deepStrictEqual([SIG_CONTEXT, AAD_ASSET_MLS, AAD_PLAY_MLS, AAD_SOUND, ASSET_ID_CONTEXT], ['dilla asset v1', 'dilla asset v1', 'dilla play v1', 'dilla sound v1', 'dilla asset id v1']);
    assert.strictEqual(file.aad_asset_mls, hex(utf8('dilla asset v1')));
    assert.strictEqual(file.aad_play_mls, hex(utf8('dilla play v1')));
    assert.strictEqual(AAD_CALL_STATE_MLS, 'dilla call state v1');
    assert.strictEqual(file.aad_call_state_mls, hex(utf8('dilla call state v1')));
    assert.strictEqual(file.sound_blob.aad, hex(utf8('dilla sound v1')));
  });

  it('binds a kind-4 group to its community', () => {
    const b = file.binding_kind4;
    assert.deepStrictEqual([b.kind, b.media_version, b.e2ee_version], [4, 0, 1]);
    assert.strictEqual(b.target_id, b.community_id);
    const arr = decode(fromHex(b.cbor)) as CborValue[];
    assert.strictEqual(arr.length, 8);
    assert.strictEqual(hex(arr[2] as Uint8Array), b.community_id);
    assert.strictEqual(hex(arr[3] as Uint8Array), b.target_id);
    assert.strictEqual(arr[4], 4);
  });

  it('a record signs the context, the community (empty for kind 2) and the first nine elements', async () => {
    assert.strictEqual(file.records.length, 7);
    assert.deepStrictEqual(file.records.map((r) => (decode(fromHex(r.record_cbor)) as CborValue[])[1]), [0, 0, 0, 1, 2, 3, 3]);
    assert.deepStrictEqual(file.records.map((r) => r.community_id.length), [32, 32, 32, 32, 0, 32, 32]);
    for (const r of file.records) {
      const rec = decode(fromHex(r.record_cbor)) as CborValue[];
      assert.strictEqual(rec.length, 10, r.name);
      const want = encode([SIG_CONTEXT, fromHex(r.community_id), ...rec.slice(0, 9)]);
      assert.strictEqual(r.signing_bytes, hex(want), r.name);
      assert.strictEqual(hex(rec[9] as Uint8Array), r.sig, r.name);
      const pub = (await keyFromSeed(fromHex(r.dsk_seed))).publicKey;
      assert.strictEqual(hex(pub), r.dsk_pub, r.name);
      assert.strictEqual(await verify(pub, want, fromHex(r.sig)), true, r.name);
      // Another community's context does not verify.
      assert.strictEqual(await verify(pub, encode([SIG_CONTEXT, new Uint8Array(16), ...rec.slice(0, 9)]), fromHex(r.sig)), false, r.name);
      assert.strictEqual(codeOf(() => checkEnvelope(encode([1, 0, rec]))), 'accepted', r.name);
      // asset_id is derived from the community and blob_id.
      assert.strictEqual(hex(rec[0] as Uint8Array), hex(await deriveAssetId(fromHex(r.community_id), rec[2] as Uint8Array)), r.name);
      assert.strictEqual(await codeOfAsync(() => checkRecordAssetId(fromHex(r.community_id), fromHex(r.record_cbor))), 'accepted', r.name);
      assert.strictEqual(await codeOfAsync(() => checkRecordAssetId(new Uint8Array(16), fromHex(r.record_cbor))), 'E_ASSET_STRUCTURE', r.name);
    }
  });

  it('carries one envelope per op, each accepted', () => {
    assert.deepStrictEqual(file.envelopes.map((e) => e.op), [0, 1, 2, 3, 1, 4, 5]);
    for (const e of file.envelopes) {
      assert.strictEqual(checkEnvelope(fromHex(e.cbor)).op, e.op, e.name);
      assert.strictEqual(fromHex(e.cbor).length, e.length, e.name);
    }
  });

  it('a snapshot of 48 records is one part under 16 KB', () => {
    const snap = file.envelopes.find((e) => e.op === 2)!;
    const body = (decode(fromHex(snap.cbor)) as CborValue[])[2] as CborValue[];
    assert.deepStrictEqual([body[1], body[2]], [0, 1]);
    assert.strictEqual((body[3] as CborValue[]).length, 48);
    assert.strictEqual(checkEnvelope(fromHex(snap.cbor)).records, 48);
    assert.ok(snap.length < 16 * 1024, `the snapshot is ${snap.length} bytes, not under 16384`);
  });

  it('carries a play and a stop with their classes', () => {
    assert.deepStrictEqual(file.plays.map((p) => [p.op, p.class]), [[0, 3], [1, 4]]);
    for (const p of file.plays) assert.strictEqual(checkPlay(fromHex(p.cbor)).op, p.op, p.name);
    const [play, stop] = file.plays.map((p) => decode(fromHex(p.cbor)) as CborValue[]);
    assert.strictEqual(hex(stop![2] as Uint8Array), hex(play![2] as Uint8Array));
    assert.strictEqual(stop![3], null);
  });

  it('carries a call state of class 6, a versioned array (wire 10)', () => {
    assert.deepStrictEqual(file.call_states.map((c) => [c.class, c.kind]), [[6, 1], [6, 2], [6, 3], [6, 3]]);
    for (const c of file.call_states) {
      const got = checkCallState(fromHex(c.cbor));
      const v = decode(fromHex(c.cbor)) as CborValue[];
      assert.strictEqual(got.kind, c.kind, c.name);
      if (got.kind === 1) {
        assert.deepStrictEqual([got.height, got.fps, got.seq], [c.height, c.fps, c.seq], c.name);
        assert.deepStrictEqual([v.length, v[0], v[1]], [6, 1, 1]);
      } else if (got.kind === 2) {
        assert.deepStrictEqual([got.streams.map(hex), got.seq], [c.streams, c.seq], c.name);
        assert.deepStrictEqual([v.length, v[0], v[1]], [4, 1, 2]);
      } else {
        assert.deepStrictEqual([hex(got.line), got.text, got.seq], [c.line, c.text, c.seq], c.name);
        assert.deepStrictEqual([v.length, v[0], v[1]], [5, 1, 3]);
      }
    }
  });

  it('refuses a bad watched set and a bad line (wire 10, call-state kinds 2 and 3)', () => {
    const names = file.rejects.filter((r) => r.target === 'call_state').map((r) => r.name);
    for (const n of ['a watched set of 17 streams', 'a watched set naming a stream twice', 'a watched set out of order', 'a watched set with a stream of 15 bytes', 'a watched set of five elements', 'a call state of seven elements', 'a call state of kind 3 in six elements', 'a call state of kind 4', 'a line with an empty text', 'a line of white space only', 'a line of invisible characters only', 'a line of 641 bytes', 'a line with a NUL', 'a line with an id of 15 bytes']) {
      assert.ok(names.includes(n), `no call_state reject named "${n}" among: ${names.join(', ')}`);
    }
  });

  it('the sound blob opens with aad "dilla sound v1" and blob_id is sha256(stored)', async () => {
    const s = file.sound_blob;
    assert.strictEqual(hex(await sha256(fromHex(s.stored))), s.blob_id);
    const clip = await openSound(fromHex(s.key), fromHex(s.nonce), fromHex(s.stored));
    assert.strictEqual(hex(clip), s.clip);
    assert.strictEqual(clip.length, s.size);
    assert.strictEqual(new TextDecoder().decode(clip.subarray(0, 4)), 'RIFF');
    // The record that names it carries its blob_id, key, nonce and size.
    const rec = decode(fromHex(file.records[0]!.record_cbor)) as CborValue[];
    assert.deepStrictEqual([hex(rec[2] as Uint8Array), hex(rec[3] as Uint8Array), hex(rec[4] as Uint8Array), rec[5]], [s.blob_id, s.key, s.nonce, s.size]);
  });

  it('a picture blob opens only under its own aad', async () => {
    assert.deepStrictEqual(file.picture_blobs.map((b) => b.aad), [hex(utf8(AAD_ICON)), hex(utf8(AAD_AVATAR)), hex(utf8(AAD_EMOJI))]);
    const [icon, avatar, emoji] = file.picture_blobs;
    for (const [b, aad, other] of [[icon!, AAD_ICON, AAD_AVATAR], [avatar!, AAD_AVATAR, AAD_ICON], [emoji!, AAD_EMOJI, AAD_ICON]] as const) {
      assert.strictEqual(hex(await sha256(fromHex(b.stored))), b.blob_id, b.name);
      const plain = await openPicture(aad, fromHex(b.key), fromHex(b.nonce), fromHex(b.stored));
      assert.deepStrictEqual([hex(plain), plain.length], [b.plain, b.size], b.name);
      await assert.rejects(openPicture(other, fromHex(b.key), fromHex(b.nonce), fromHex(b.stored)), undefined, b.name);
    }
    // The kind-1, kind-2 and animated kind-3 records name these blobs, and their parts lie inside them.
    for (const [i, b] of [[3, icon!], [4, avatar!], [6, emoji!]] as const) {
      const rec = decode(fromHex(file.records[i].record_cbor)) as CborValue[];
      assert.deepStrictEqual([hex(rec[2] as Uint8Array), hex(rec[3] as Uint8Array), hex(rec[4] as Uint8Array), rec[5]], [b.blob_id, b.key, b.nonce, b.size]);
    }
  });

  it('applies the picture meta limits', () => {
    const still = ['image/png', 0, 256, 256, [0, 64], null];
    const anim = ['image/gif', 1, 128, 128, [0, 64], [64, 32]];
    assert.deepStrictEqual([pictureProblem(still, 64), pictureProblem(anim, 96)], [null, null]);
    assert.notStrictEqual(pictureProblem(['image/png', 0, 257, 256, [0, 64], null], 64), null);
    assert.notStrictEqual(pictureProblem(['image/gif', 1, 129, 128, [0, 64], [64, 32]], 96), null);
    assert.notStrictEqual(pictureProblem(['image/gif', 1, 128, 128, [0, 64], null], 96), null);
    assert.notStrictEqual(pictureProblem(['image/gif', 0, 128, 128, [0, 64], null], 96), null);
    assert.notStrictEqual(pictureProblem(['image/gif', 1, 128, 128, [0, 64], [63, 33]], 96), null);
    assert.notStrictEqual(pictureProblem(anim, 95), null);
    assert.notStrictEqual(pictureProblem(['image/webp', 0, 256, 256, [0, 64], null], 64), null);
  });

  it('applies the emoji meta limits (wire 10)', () => {
    const still = ['party_blob', 'image/png', 0, 128, 128, [0, 64], null];
    const anim = ['Dance_2', 'image/gif', 1, 128, 96, [0, 64], [64, 32]];
    assert.deepStrictEqual([emojiProblem(still, 64), emojiProblem(anim, 96)], [null, null]);
    assert.strictEqual(emojiProblem(['ab', ...still.slice(1)], 64), null);
    assert.strictEqual(emojiProblem(['n'.repeat(32), ...still.slice(1)], 64), null);
    for (const name of ['a', 'n'.repeat(33), 'smile-1', 'p\u00e4rty', 'a b']) assert.notStrictEqual(emojiProblem([name, ...still.slice(1)], 64), null, name);
    // Sides 1 to 128 for stills and animations alike.
    assert.notStrictEqual(emojiProblem(['party', 'image/png', 0, 129, 128, [0, 64], null], 64), null);
    assert.notStrictEqual(emojiProblem(['party', 'image/gif', 1, 128, 129, [0, 64], [64, 32]], 96), null);
    // PNG or GIF only (ruling R5); a GIF is animated and carries a still.
    assert.notStrictEqual(emojiProblem(['party', 'image/jpeg', 0, 128, 128, [0, 64], null], 64), null);
    assert.notStrictEqual(emojiProblem(['party', 'image/gif', 1, 128, 128, [0, 64], null], 96), null);
    // The stored bytes, plaintext and tag, are at most 262 144.
    const big = ['party', 'image/png', 0, 128, 128, [0, 262_128], null];
    assert.deepStrictEqual([emojiProblem(big, 262_128), emojiProblem(big, 262_129)].map((p) => p === null), [true, false]);
  });

  it('applies the name byte limit to the raw string and the scalar limit after NFC (R11)', () => {
    assert.strictEqual(nameProblem(NAME_24_EMOJI), null);
    assert.strictEqual(utf8(NAME_24_EMOJI).length, 96);
    assert.strictEqual(nameProblem(NAME_96_RAW_BYTES), null);
    assert.deepStrictEqual([utf8(NAME_97_RAW_BYTES).length, [...NAME_97_RAW_BYTES.normalize('NFC')].length], [97, 24]);
    assert.strictEqual(nameProblem(NAME_97_RAW_BYTES), 'name over 96 bytes');
    assert.notStrictEqual(nameProblem('  '), null);
  });

  it('an asset edit opens in its place alone, signed by its device (04 § Asset edit)', async () => {
    assert.strictEqual(EDIT_CONTEXT, 'dilla asset edit v1');
    const record = decode(fromHex(file.records[0]!.record_cbor)) as CborValue[];
    assert.deepStrictEqual(file.asset_edits.map((e) => [e.label, e.rev]), [['Rimshot', 7], [NAME_24_EMOJI, 2 ** 40]]);
    for (const e of file.asset_edits) {
      // Sealed under the first record's key, whatever the length of the name.
      assert.deepStrictEqual([hex(record[0] as Uint8Array), hex(record[3] as Uint8Array)], [e.asset_id, e.key], e.name);
      assert.strictEqual(fromHex(e.sealed).length, EDIT_SEALED_LEN, e.name);
      assert.strictEqual(e.sealed.slice(0, 24), e.nonce, e.name);
      assert.deepStrictEqual(await openGiven(e), { name: e.label, icon: e.icon }, e.name);
      const place = { communityId: fromHex(e.community_id), assetId: fromHex(e.asset_id), rev: e.rev };
      const signed = editSigningBytes(place, e.label, e.icon, fromHex(e.editor_device));
      assert.strictEqual(hex(signed), e.signing_bytes, e.name);
      assert.deepStrictEqual(decode(signed), [EDIT_CONTEXT, place.communityId, place.assetId, e.rev, e.label, e.icon, fromHex(e.editor_device)], e.name);
      const pub = (await keyFromSeed(fromHex(e.dsk_seed))).publicKey;
      assert.strictEqual(hex(pub), e.dsk_pub, e.name);
      assert.strictEqual(await verify(pub, signed, fromHex(e.sig)), true, e.name);
      // Another place, another key: it does not open. Another device: the signature is not its own.
      const zero16 = '00'.repeat(16);
      for (const patch of [{ rev: e.rev + 1 }, { community_id: zero16 }, { asset_id: zero16 }, { key: '00'.repeat(32) }, { sealed: e.sealed.slice(2) }]) {
        assert.strictEqual(await codeOfAsync(() => openGiven({ ...e, ...patch })), 'E_BLOB_OPEN', `${e.name}: ${Object.keys(patch)[0]}`);
      }
      assert.strictEqual(await codeOfAsync(() => openGiven({ ...e, editor_device: zero16 })), 'E_ASSET_SIG', e.name);
    }
  });

  it('every edit reject is refused with its code', async () => {
    assert.deepStrictEqual(file.edit_rejects.map((r) => r.error), ['E_BLOB_OPEN', 'E_ASSET_STRUCTURE', 'E_ASSET_META', 'E_ASSET_SIG']);
    for (const r of file.edit_rejects) assert.strictEqual(await codeOfAsync(() => openGiven(r)), r.error, r.name);
  });

  it('every reject names its code', async () => {
    const codes = new Set(['E_ASSET_STRUCTURE', 'E_ASSET_META', 'E_ASSET_KIND', 'E_ASSET_SNAPSHOT', 'E_PLAY_STRUCTURE', 'E_CALL_STATE_STRUCTURE']);
    for (const code of codes) assert.strictEqual(file.rejects.some((r) => r.error === code), true, code);
    for (const r of file.rejects) {
      assert.strictEqual(codes.has(r.error), true, r.name);
      const got = r.target === 'record'
        ? await codeOfAsync(() => checkRecordAssetId(fromHex(r.community_id!), fromHex(r.cbor)))
        : codeOf(() => r.target === 'envelope' ? checkEnvelope(fromHex(r.cbor)) : r.target === 'play' ? checkPlay(fromHex(r.cbor)) : checkCallState(fromHex(r.cbor)));
      assert.strictEqual(got, r.error, r.name);
      // A record reject decodes as an add: only the receiver's asset_id check refuses it.
      if (r.target === 'record') assert.strictEqual(codeOf(() => checkEnvelope(encode([1, 0, decode(fromHex(r.cbor))]))), 'accepted', r.name);
      assert.strictEqual(r.target === 'play', r.error === 'E_PLAY_STRUCTURE', r.name);
      assert.strictEqual(r.target === 'call_state', r.error === 'E_CALL_STATE_STRUCTURE', r.name);
    }
  });

  it('is deterministic', async () => {
    const j = (o: unknown) => JSON.stringify(o, (_, v) => v instanceof Uint8Array ? hex(v) : v);
    assert.strictEqual(j(await assetVectors()), j(await assetVectors()));
  });
});
