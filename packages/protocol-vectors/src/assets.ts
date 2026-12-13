// Wire 8: the server assets group (kind 4), the asset envelope and the play payload
// (protocol/01 § Group kinds, protocol/04 § Asset envelope and § Play payload). This file is the
// reference encoder and checker; protocol/vectors/assets.json is generated from it.
import { concat, hex, utf8 } from './bytes.ts';
import { decode, encode, type CborValue } from './cbor.ts';
import { keyFromSeed, sign } from './ed25519.ts';
import { sha256 } from './hmac.ts';

/** The asset_id derivation's context string (04 § Asset envelope). */
export const ASSET_ID_CONTEXT = 'dilla asset id v1';
/** The record signature's context string (04 § Asset envelope). */
export const SIG_CONTEXT = 'dilla asset v1';
/** The MLS `authenticated_data` of every application message in a kind-4 group. */
export const AAD_ASSET_MLS = 'dilla asset v1';
/** The MLS `authenticated_data` of every play and stop in a call group. */
export const AAD_PLAY_MLS = 'dilla play v1';
/** The AES-256-GCM aad of a sound blob (asset kind 0). */
export const AAD_SOUND = 'dilla sound v1';

export const GROUP_KIND_ASSETS = 4;
export const ASSET_KIND_SOUND = 0;
export const ENVELOPE_V = 1;
export const PLAY_V = 1;
export const MAX_RECORDS_PER_PART = 48;
export const MAX_PARTS = 64;
export const MAX_NAME_SCALARS = 24;
export const MAX_NAME_BYTES = 96;
export const MAX_ICON_BYTES = 32;
export const MAX_DURATION_MS = 10_000;

export const AssetOp = { Add: 0, Remove: 1, Snapshot: 2, SnapshotRequest: 3 } as const;
export type AssetOp = (typeof AssetOp)[keyof typeof AssetOp];
export const PlayOp = { Play: 0, Stop: 1 } as const;
export type PlayOp = (typeof PlayOp)[keyof typeof PlayOp];

export type AssetCode = 'E_ASSET_STRUCTURE' | 'E_ASSET_META' | 'E_ASSET_KIND' | 'E_ASSET_SNAPSHOT' | 'E_PLAY_STRUCTURE';

export class AssetVectorError extends Error {
  readonly code: AssetCode;
  constructor(code: AssetCode, detail?: string) {
    super(detail ? `${code}: ${detail}` : code);
    this.name = 'AssetVectorError'; this.code = code;
  }
}

export interface SoundMeta { name: string; icon: string; durationMs: number; format: number }
export interface AssetRecord {
  assetId: Uint8Array; kind: number; blobId: Uint8Array; key: Uint8Array; nonce: Uint8Array; size: number;
  meta: CborValue[]; uploaderDevice: Uint8Array; createdMs: number; sig: Uint8Array;
}

export const soundMeta = (m: SoundMeta): CborValue[] => [m.name, m.icon, m.durationMs, m.format];

/** The record's first nine elements, in order. */
function unsigned(r: Omit<AssetRecord, 'sig'>): CborValue[] {
  return [r.assetId, r.kind, r.blobId, r.key, r.nonce, r.size, r.meta, r.uploaderDevice, r.createdMs];
}

/**
 * What `sig` signs: the deterministic CBOR of the eleven-element array
 * `["dilla asset v1", community_id, asset_id, kind, blob_id, key, nonce, size, meta, uploader_device, created_ms]`,
 * the context, the community, then the record's first nine elements in place (not nested).
 */
export function signingBytes(communityId: Uint8Array, r: Omit<AssetRecord, 'sig'>): Uint8Array {
  return encode([SIG_CONTEXT, communityId, ...unsigned(r)]);
}

export async function signRecord(dskSeed: Uint8Array, communityId: Uint8Array, r: Omit<AssetRecord, 'sig'>): Promise<AssetRecord> {
  const key = await keyFromSeed(dskSeed);
  return { ...r, sig: await sign(key.privateKey, signingBytes(communityId, r)) };
}

export const recordValue = (r: AssetRecord): CborValue[] => [...unsigned(r), r.sig];

/** `asset_id` = the first 16 bytes of SHA-256("dilla asset id v1" || community_id || blob_id). */
export async function deriveAssetId(communityId: Uint8Array, blobId: Uint8Array): Promise<Uint8Array> {
  return (await sha256(concat(utf8(ASSET_ID_CONTEXT), communityId, blobId))).subarray(0, 16);
}

export function encodeEnvelope(op: number, body: CborValue): Uint8Array { return encode([ENVELOPE_V, op, body]); }
export const addBody = (r: AssetRecord): CborValue => recordValue(r);
export const removeBody = (assetId: Uint8Array, kind: number): CborValue => [assetId, kind];
export const snapshotBody = (epoch: number, part: number, parts: number, records: AssetRecord[]): CborValue =>
  [epoch, part, parts, records.map(recordValue)];
export const requestBody = (forDevice: Uint8Array): CborValue => [forDevice];

export function encodePlay(op: number, playId: Uint8Array, assetId: Uint8Array | null, sentMs: number): Uint8Array {
  return encode([PLAY_V, op, playId, assetId, sentMs]);
}

/** A dilla_binding (01 § dilla_binding): `[v, instance_id, community_id, target_id, kind, policy_version, e2ee_version, media_version]`. */
export function encodeBinding(b: { instanceId: Uint8Array; communityId: Uint8Array | null; targetId: Uint8Array; kind: number; policyVersion: number; e2eeVersion: number; mediaVersion: number }): Uint8Array {
  return encode([1, b.instanceId, b.communityId, b.targetId, b.kind, b.policyVersion, b.e2eeVersion, b.mediaVersion]);
}

/** A canonical clip (04 § Asset envelope, format 0): WAV, PCM 16-bit little-endian, mono, 48 kHz. */
export function canonicalWav(samples: Int16Array): Uint8Array {
  const data = samples.length * 2;
  const out = new Uint8Array(44 + data);
  const v = new DataView(out.buffer);
  out.set(utf8('RIFF'), 0); v.setUint32(4, 36 + data, true); out.set(utf8('WAVE'), 8);
  out.set(utf8('fmt '), 12); v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
  v.setUint32(24, 48_000, true); v.setUint32(28, 96_000, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true);
  out.set(utf8('data'), 36); v.setUint32(40, data, true);
  for (let i = 0; i < samples.length; i++) v.setInt16(44 + 2 * i, samples[i]!, true);
  return out;
}

export async function sealSound(key: Uint8Array, nonce: Uint8Array, clip: Uint8Array): Promise<Uint8Array> {
  const k = await crypto.subtle.importKey('raw', key, { name: 'AES-GCM' }, false, ['encrypt']);
  return new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: utf8(AAD_SOUND), tagLength: 128 }, k, clip));
}

export async function openSound(key: Uint8Array, nonce: Uint8Array, stored: Uint8Array): Promise<Uint8Array> {
  const k = await crypto.subtle.importKey('raw', key, { name: 'AES-GCM' }, false, ['decrypt']);
  return new Uint8Array(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: nonce, additionalData: utf8(AAD_SOUND), tagLength: 128 }, k, stored));
}

// ---------------------------------------------------------------------------------------------
// The reference checker. It applies 04's decode rules in the order 04 names: structure (the whole
// envelope, every record's shape included), then the snapshot bounds, then the asset kind, then
// the kind's meta limits. Signatures and the reference list are receiver rules, not decode rules.

const isUint = (v: CborValue): boolean => typeof v === 'number' || typeof v === 'bigint';
const isBstr = (v: CborValue, n: number): boolean => v instanceof Uint8Array && v.length === n;

function strictDecode(bytes: Uint8Array, code: AssetCode): CborValue {
  let v: CborValue;
  try { v = decode(bytes); } catch (e) { throw new AssetVectorError(code, (e as Error).message); }
  // Deterministic CBOR: the bytes must be the one encoding of the value they decode to.
  if (hex(encode(v)) !== hex(bytes)) throw new AssetVectorError(code, 'not deterministic CBOR');
  return v;
}

function checkRecordShape(r: CborValue): CborValue[] {
  const s = 'E_ASSET_STRUCTURE';
  if (!Array.isArray(r) || r.length !== 10) throw new AssetVectorError(s, 'a record is ten elements');
  const [assetId, kind, blobId, key, nonce, size, meta, dev, created, sig] = r as CborValue[];
  if (!isBstr(assetId!, 16) || !isUint(kind!) || !isBstr(blobId!, 32) || !isBstr(key!, 32) || !isBstr(nonce!, 12)
    || !isUint(size!) || !Array.isArray(meta) || !isBstr(dev!, 16) || !isUint(created!) || !isBstr(sig!, 64)) {
    throw new AssetVectorError(s, 'a record element has the wrong type or length');
  }
  if (kind === ASSET_KIND_SOUND) {
    const m = meta as CborValue[];
    if (m.length !== 4 || typeof m[0] !== 'string' || typeof m[1] !== 'string' || !isUint(m[2]!) || !isUint(m[3]!)) {
      throw new AssetVectorError(s, 'sound meta is [name, icon, duration_ms, format]');
    }
  }
  return r as CborValue[];
}

/** The name rule of 04 § Asset envelope (R11): the byte limit on the raw tstr, the scalar limit after NFC and trimming. */
export function nameProblem(name: string): string | null {
  if (utf8(name).length > MAX_NAME_BYTES) return 'name over 96 bytes';
  if (/\p{Cc}/u.test(name)) return 'name holds a control character';
  const scalars = [...name.normalize('NFC').trim()].length;
  if (scalars < 1 || scalars > MAX_NAME_SCALARS) return `name of ${scalars} scalar values`;
  return null;
}

function checkRecordValues(r: CborValue[]): void {
  if (r[1] !== ASSET_KIND_SOUND) throw new AssetVectorError('E_ASSET_KIND', `asset kind ${String(r[1])}`);
  const [name, icon, duration, format] = r[6] as [string, string, number, number];
  const problem = nameProblem(name)
    ?? (utf8(icon).length > MAX_ICON_BYTES ? 'icon over 32 bytes' : null)
    ?? (duration < 1 || duration > MAX_DURATION_MS ? `duration_ms ${duration}` : null)
    ?? (format !== 0 ? `format ${format}` : null);
  if (problem) throw new AssetVectorError('E_ASSET_META', problem);
}

/** Decodes and checks an asset envelope; throws AssetVectorError with 04's code. */
export function checkEnvelope(bytes: Uint8Array): { op: AssetOp; records: number } {
  const s = 'E_ASSET_STRUCTURE';
  const v = strictDecode(bytes, s);
  if (!Array.isArray(v) || v.length !== 3) throw new AssetVectorError(s, 'an envelope is [v, op, body]');
  const [ver, op, body] = v as [CborValue, CborValue, CborValue];
  if (ver !== ENVELOPE_V) throw new AssetVectorError(s, `v ${String(ver)}`);
  let records: CborValue[][] = [];
  switch (op) {
    case AssetOp.Add: records = [checkRecordShape(body)]; break;
    case AssetOp.Remove:
      if (!Array.isArray(body) || body.length !== 2 || !isBstr(body[0]!, 16) || !isUint(body[1]!)) throw new AssetVectorError(s, 'remove is [asset_id, kind]');
      if (body[1] !== ASSET_KIND_SOUND) throw new AssetVectorError('E_ASSET_KIND', `asset kind ${String(body[1])}`);
      return { op: AssetOp.Remove, records: 0 };
    case AssetOp.Snapshot: {
      if (!Array.isArray(body) || body.length !== 4 || !isUint(body[0]!) || !isUint(body[1]!) || !isUint(body[2]!) || !Array.isArray(body[3])) {
        throw new AssetVectorError(s, 'snapshot is [epoch, part, parts, [asset, …]]');
      }
      records = (body[3] as CborValue[]).map(checkRecordShape);
      const [, part, parts] = body as [number, number, number];
      if (parts > MAX_PARTS) throw new AssetVectorError('E_ASSET_SNAPSHOT', `parts ${parts}`);
      if (part >= parts) throw new AssetVectorError('E_ASSET_SNAPSHOT', `part ${part} of ${parts}`);
      if (records.length > MAX_RECORDS_PER_PART) throw new AssetVectorError('E_ASSET_SNAPSHOT', `${records.length} records`);
      break;
    }
    case AssetOp.SnapshotRequest:
      if (!Array.isArray(body) || body.length !== 1 || !isBstr(body[0]!, 16)) throw new AssetVectorError(s, 'request is [for_device]');
      return { op: AssetOp.SnapshotRequest, records: 0 };
    default: throw new AssetVectorError(s, `op ${String(op)}`);
  }
  for (const r of records) checkRecordValues(r);
  return { op: op as AssetOp, records: records.length };
}

/** A receiver rule needing the community: a record whose asset_id is not derived from its
 * community and blob_id is refused as malformed (E_ASSET_STRUCTURE). The record must decode first. */
export async function checkRecordAssetId(communityId: Uint8Array, recordBytes: Uint8Array): Promise<void> {
  const r = checkRecordShape(strictDecode(recordBytes, 'E_ASSET_STRUCTURE'));
  checkRecordValues(r);
  const want = await deriveAssetId(communityId, r[2] as Uint8Array);
  if (hex(want) !== hex(r[0] as Uint8Array)) throw new AssetVectorError('E_ASSET_STRUCTURE', 'asset_id is not derived from community_id and blob_id');
}

/** Decodes and checks a play payload; throws AssetVectorError('E_PLAY_STRUCTURE'). */
export function checkPlay(bytes: Uint8Array): { op: PlayOp } {
  const s = 'E_PLAY_STRUCTURE';
  const v = strictDecode(bytes, s);
  if (!Array.isArray(v) || v.length !== 5) throw new AssetVectorError(s, 'a play is [v, op, play_id, asset_id, sent_ms]');
  const [ver, op, playId, assetId, sentMs] = v as CborValue[];
  if (ver !== PLAY_V) throw new AssetVectorError(s, `v ${String(ver)}`);
  if (!isBstr(playId!, 16) || !isUint(sentMs!)) throw new AssetVectorError(s, 'play_id or sent_ms');
  if (op === PlayOp.Play && isBstr(assetId!, 16)) return { op: PlayOp.Play };
  if (op === PlayOp.Stop && assetId === null) return { op: PlayOp.Stop };
  throw new AssetVectorError(s, `op ${String(op)} with this asset_id`);
}

// ---------------------------------------------------------------------------------------------
// The vectors.

const fill = (n: number, b: number) => new Uint8Array(n).fill(b);
/** A 16-byte id whose bytes count up from `b`, so 48 of them are all distinct. */
const seqId = (n: number, b: number) => Uint8Array.from({ length: n }, (_, i) => (b + i) & 0xff);

const INSTANCE_ID = fill(16, 0x81);
const COMMUNITY_ID = fill(16, 0x82);
const DSK_SEED_A = fill(32, 0x83);
const DSK_SEED_B = fill(32, 0x84);

/** 24 scalar values after NFC but 97 raw bytes: 8 decomposed Hangul syllables (3 jamo of 3 bytes each), 3 four-byte emoji, 13 ASCII letters. */
export const NAME_97_RAW_BYTES = '각'.repeat(8) + '\u{1f50a}'.repeat(3) + 'abcdefghijklm';
/** The same shape one ASCII letter shorter: 23 scalar values after NFC, 96 raw bytes, accepted. */
export const NAME_96_RAW_BYTES = '각'.repeat(8) + '\u{1f50a}'.repeat(3) + 'abcdefghijkl';
/** 24 four-byte emoji: 24 scalar values and 96 bytes, accepted. */
export const NAME_24_EMOJI = '\u{1f389}'.repeat(24);

export async function assetVectors() {
  // The sound blob: a 10 ms canonical clip (480 samples of a ramp), sealed under its record's key.
  const samples = Int16Array.from({ length: 480 }, (_, i) => ((i * 137) % 65536) - 32768);
  const clip = canonicalWav(samples);
  const blobKey = fill(32, 0x85);
  const blobNonce = fill(12, 0x86);
  const stored = await sealSound(blobKey, blobNonce, clip);
  const blobId = await sha256(stored);
  const sound_blob = { aad: utf8(AAD_SOUND), clip, key: blobKey, nonce: blobNonce, stored, blob_id: blobId, size: clip.length };

  const devA = (await keyFromSeed(DSK_SEED_A));
  const devB = (await keyFromSeed(DSK_SEED_B));
  const deviceA = fill(16, 0x87);
  const deviceB = fill(16, 0x88);
  const base = async (i: number, meta: SoundMeta, dev: Uint8Array): Promise<Omit<AssetRecord, 'sig'>> => ({
    assetId: await deriveAssetId(COMMUNITY_ID, seqId(32, 0x40 + i)), kind: ASSET_KIND_SOUND, blobId: seqId(32, 0x40 + i), key: seqId(32, 0x90 + i),
    nonce: seqId(12, 0xc0 + i), size: 960_044, meta: soundMeta(meta), uploaderDevice: dev, createdMs: 1_765_620_000_000 + i,
  });

  const recordInputs: Array<{ name: string; seed: Uint8Array; rec: Omit<AssetRecord, 'sig'> }> = [
    { name: 'a sound named Tada, the sound blob below', seed: DSK_SEED_A, rec: {
      assetId: await deriveAssetId(COMMUNITY_ID, blobId), kind: ASSET_KIND_SOUND, blobId, key: blobKey, nonce: blobNonce, size: clip.length,
      meta: soundMeta({ name: 'Tada', icon: 'party-popper', durationMs: 10, format: 0 }), uploaderDevice: deviceA, createdMs: 1_765_620_000_000 } },
    { name: 'a name of 24 four-byte emoji (96 bytes)', seed: DSK_SEED_B, rec: await base(1, { name: NAME_24_EMOJI, icon: 'megaphone', durationMs: 10_000, format: 0 }, deviceB) },
    { name: 'a decomposed name of 96 raw bytes (23 scalar values after NFC)', seed: DSK_SEED_A, rec: await base(2, { name: NAME_96_RAW_BYTES, icon: 'an-icon-name-of-exactly-32-bytes', durationMs: 1, format: 0 }, deviceA) },
  ];
  const records = [];
  const signed: AssetRecord[] = [];
  for (const { name, seed, rec } of recordInputs) {
    const r = await signRecord(seed, COMMUNITY_ID, rec);
    signed.push(r);
    records.push({ name, community_id: COMMUNITY_ID, dsk_seed: seed, dsk_pub: seed === DSK_SEED_A ? devA.publicKey : devB.publicKey,
      record_cbor: encode(recordValue(r)), signing_bytes: signingBytes(COMMUNITY_ID, rec), sig: r.sig });
  }

  // 48 distinct records, the most a snapshot part may carry.
  const full: AssetRecord[] = [];
  for (let i = 0; i < MAX_RECORDS_PER_PART; i++) {
    full.push(await signRecord(DSK_SEED_A, COMMUNITY_ID, await base(0x40 + i, { name: `Sound ${i + 1}`, icon: 'volume-2', durationMs: 2_500 + i, format: 0 }, deviceA)));
  }
  const envelopeCases: Array<[string, AssetOp, CborValue]> = [
    ['add', AssetOp.Add, addBody(signed[0]!)],
    ['remove', AssetOp.Remove, removeBody(signed[0]!.assetId, ASSET_KIND_SOUND)],
    ['a full snapshot part of 48 records', AssetOp.Snapshot, snapshotBody(7, 0, 1, full)],
    ['snapshot request', AssetOp.SnapshotRequest, requestBody(deviceB)],
  ];
  const envelopes = envelopeCases.map(([name, op, body]) => {
    const cbor = encodeEnvelope(op, body);
    return { name, op, cbor, length: cbor.length };
  });

  const plays = [
    { name: 'play', op: PlayOp.Play, class: 3, cbor: encodePlay(PlayOp.Play, fill(16, 0x8a), signed[0]!.assetId, 1_765_620_001_234) },
    { name: 'stop', op: PlayOp.Stop, class: 4, cbor: encodePlay(PlayOp.Stop, fill(16, 0x8a), null, 1_765_620_002_000) },
  ];

  const bindingFields = { instanceId: INSTANCE_ID, communityId: COMMUNITY_ID, targetId: COMMUNITY_ID, kind: GROUP_KIND_ASSETS, policyVersion: 3, e2eeVersion: 1, mediaVersion: 0 };
  const binding_kind4 = {
    v: 1, instance_id: INSTANCE_ID, community_id: COMMUNITY_ID, target_id: COMMUNITY_ID, kind: GROUP_KIND_ASSETS,
    policy_version: 3, e2ee_version: 1, media_version: 0, cbor: encodeBinding(bindingFields),
  };

  // Rejects: well-formed inputs (signed where they carry a record) that break exactly one rule.
  const good = signed[0]!;
  const withMeta = async (patch: Partial<SoundMeta>) => {
    const m: SoundMeta = { name: 'Tada', icon: 'party-popper', durationMs: 10, format: 0, ...patch };
    const { sig: _sig, ...rest } = good;
    return encodeEnvelope(AssetOp.Add, addBody(await signRecord(DSK_SEED_A, COMMUNITY_ID, { ...rest, meta: soundMeta(m) })));
  };
  const withRecord = async (patch: Partial<Omit<AssetRecord, 'sig'>>) => {
    const { sig: _sig, ...rest } = good;
    return signRecord(DSK_SEED_A, COMMUNITY_ID, { ...rest, ...patch });
  };
  const goodAdd = encodeEnvelope(AssetOp.Add, addBody(good));
  // `v` = 1 written as 0x18 0x01: a valid CBOR uint, but not the shortest form.
  const nonMinimal = concat(new Uint8Array([0x83, 0x18, 0x01]), goodAdd.subarray(2));
  const env = (name: string, cbor: Uint8Array, error: AssetCode) => ({ name, target: 'envelope', cbor, error });
  const play = (name: string, cbor: Uint8Array) => ({ name, target: 'play', cbor, error: 'E_PLAY_STRUCTURE' as AssetCode });
  // A receiver rule: the record decodes, but its asset_id is not derived from community_id and blob_id
  // (here another blob's id, as a member claiming someone else's asset_id would sign it).
  const claimed = await withRecord({ assetId: await deriveAssetId(COMMUNITY_ID, seqId(32, 0x41)) });
  const record = (name: string, cbor: Uint8Array) => ({ name, target: 'record', community_id: COMMUNITY_ID, cbor, error: 'E_ASSET_STRUCTURE' as AssetCode });
  const rejects = [
    env('envelope v 2', encode([2, AssetOp.Add, addBody(good)]), 'E_ASSET_STRUCTURE'),
    env('unknown op 4', encode([1, 4, requestBody(deviceB)]), 'E_ASSET_STRUCTURE'),
    env('asset_id of 15 bytes', encodeEnvelope(AssetOp.Add, addBody(await withRecord({ assetId: fill(15, 0x89) }))), 'E_ASSET_STRUCTURE'),
    env('blob_id of 31 bytes', encodeEnvelope(AssetOp.Add, addBody(await withRecord({ blobId: blobId.subarray(0, 31) }))), 'E_ASSET_STRUCTURE'),
    env('sig of 63 bytes', encodeEnvelope(AssetOp.Add, [...recordValue(good).slice(0, 9), good.sig.subarray(0, 63)]), 'E_ASSET_STRUCTURE'),
    env('an envelope of four elements', encode([1, AssetOp.Add, addBody(good), null]), 'E_ASSET_STRUCTURE'),
    env('a record of eleven elements', encodeEnvelope(AssetOp.Add, [...recordValue(good), 0]), 'E_ASSET_STRUCTURE'),
    env('a snapshot request of two elements', encodeEnvelope(AssetOp.SnapshotRequest, [deviceB, 0]), 'E_ASSET_STRUCTURE'),
    env('not deterministic CBOR: v in two bytes', nonMinimal, 'E_ASSET_STRUCTURE'),
    env('an empty name', await withMeta({ name: '' }), 'E_ASSET_META'),
    env('a name of 25 scalar values', await withMeta({ name: 'a'.repeat(25) }), 'E_ASSET_META'),
    env('a name of 24 scalar values after NFC but 97 raw bytes', await withMeta({ name: NAME_97_RAW_BYTES }), 'E_ASSET_META'),
    env('a name holding a control character', await withMeta({ name: 'Ta\u0007da' }), 'E_ASSET_META'),
    env('an icon of 33 bytes', await withMeta({ icon: 'i'.repeat(33) }), 'E_ASSET_META'),
    env('duration_ms 0', await withMeta({ durationMs: 0 }), 'E_ASSET_META'),
    env('duration_ms 10001', await withMeta({ durationMs: 10_001 }), 'E_ASSET_META'),
    env('format 1', await withMeta({ format: 1 }), 'E_ASSET_META'),
    env('a record of asset kind 1', encodeEnvelope(AssetOp.Add, addBody(await withRecord({ kind: 1 }))), 'E_ASSET_KIND'),
    env('a snapshot part of 49 records', encodeEnvelope(AssetOp.Snapshot, snapshotBody(7, 0, 1, [...full, good])), 'E_ASSET_SNAPSHOT'),
    env('a snapshot of 65 parts', encodeEnvelope(AssetOp.Snapshot, snapshotBody(7, 0, 65, [good])), 'E_ASSET_SNAPSHOT'),
    env('a snapshot part 1 of 1', encodeEnvelope(AssetOp.Snapshot, snapshotBody(7, 1, 1, [good])), 'E_ASSET_SNAPSHOT'),
    play('a play with a null asset_id', encodePlay(PlayOp.Play, fill(16, 0x8a), null, 1_765_620_001_234)),
    play('a stop with an asset_id', encodePlay(PlayOp.Stop, fill(16, 0x8a), good.assetId, 1_765_620_002_000)),
    play('a play of v 2', encode([2, PlayOp.Play, fill(16, 0x8a), good.assetId, 1_765_620_001_234])),
    record('an asset_id not derived from its community and blob_id', encode(recordValue(claimed))),
  ];

  return {
    version: 1,
    description: 'wire 8 server assets (01 § Group kinds, 04 § Asset envelope, § Play payload). binding_kind4 = the dilla_binding of a kind-4 group (target_id = community_id, media_version 0). records: sig = Ed25519(dsk, signing_bytes), signing_bytes = CBOR(["dilla asset v1", community_id, the record\'s first nine elements in place]); asset_id = the first 16 bytes of SHA-256("dilla asset id v1" || community_id || blob_id). envelopes and plays = unpadded deterministic CBOR (padding is MLS\'s); MLS authenticated_data is "dilla asset v1" in a kind-4 group and "dilla play v1" for a play or stop. sound_blob: stored = AES-256-GCM(key, nonce, aad "dilla sound v1", clip) with its tag, blob_id = SHA-256(stored), clip = canonical WAV (PCM 16-bit LE, mono, 48 kHz). rejects = inputs a decoder refuses with the named code; target names the decoder (record: the receiver\'s asset_id check under community_id).',
    aad_asset_mls: utf8(AAD_ASSET_MLS),
    aad_play_mls: utf8(AAD_PLAY_MLS),
    binding_kind4,
    records,
    envelopes,
    plays,
    sound_blob,
    rejects,
  };
}
