// Wire 8: the server assets group (kind 4), the asset envelope and the play payload
// (protocol/01 § Group kinds, protocol/04 § Asset envelope and § Play payload). Wire 9 adds
// pictures: server icons (kind 1), profile pictures (kind 2, signed with an empty community), the
// picture meta, ops 4 and 5 and the kind-2 remove. Wire 10 adds custom emoji (kind 3, a named
// picture of the community's) and the call-state payload (04 § Call state payload, upload class 6).
// The asset edit (04 § Asset edit) is a sound's sealed name and icon, kept by the instance.
// This file is the reference encoder and checker;
// protocol/vectors/assets.json is generated from it.
import { be64, concat, hex, utf8 } from './bytes.ts';
import { decode, encode, type CborValue } from './cbor.ts';
import { keyFromSeed, sign, verify } from './ed25519.ts';
import { hkdfSha256 } from './hkdf.ts';
import { sha256 } from './hmac.ts';

/** The asset_id derivation's context string (04 § Asset envelope). */
export const ASSET_ID_CONTEXT = 'dilla asset id v1';
/** The record signature's context string (04 § Asset envelope). */
export const SIG_CONTEXT = 'dilla asset v1';
/** The MLS `authenticated_data` of every application message in a kind-4 group. */
export const AAD_ASSET_MLS = 'dilla asset v1';
/** The MLS `authenticated_data` of every play and stop in a call group. */
export const AAD_PLAY_MLS = 'dilla play v1';
/** The MLS `authenticated_data` of every call state in a call group (wire 10). */
export const AAD_CALL_STATE_MLS = 'dilla call state v1';
/** The AES-256-GCM aad of a sound blob (asset kind 0). */
export const AAD_SOUND = 'dilla sound v1';
/** The AES-256-GCM aad of a profile picture's blob (asset kind 2). */
export const AAD_AVATAR = 'dilla avatar v1';
/** The AES-256-GCM aad of a server icon's blob (asset kind 1). */
export const AAD_ICON = 'dilla icon v1';
/** The AES-256-GCM aad of a custom emoji's blob (asset kind 3, wire 10). */
export const AAD_EMOJI = 'dilla emoji v1';

/** 04 § Asset edit: the context of an edit's key, aad and signature, and its sizes. */
export const EDIT_CONTEXT = 'dilla asset edit v1';
export const EDIT_PLAINTEXT_LEN = 256;
export const EDIT_SEALED_LEN = 284;
export const GROUP_KIND_ASSETS = 4;
export const ASSET_KIND_SOUND = 0;
export const ASSET_KIND_ICON = 1;
export const ASSET_KIND_AVATAR = 2;
export const ASSET_KIND_EMOJI = 3;
/** A custom emoji, still or animated, is at most 128 x 128; its stored bytes at most 256 KiB. */
export const EMOJI_SIDE = 128;
export const MAX_EMOJI_STORED = 262_144;
/** An emoji is a PNG, or an animated GIF with a PNG still (ruling R5). */
export const EMOJI_MIMES = ['image/png', 'image/gif'] as const;
const TAG_LEN = 16;
export const MAX_RECORDS_REQUEST = 48;
export const STILL_SIDE = 256;
export const ANIMATED_SIDE = 128;
export const PICTURE_MIMES = ['image/png', 'image/jpeg', 'image/gif'] as const;
export const ENVELOPE_V = 1;
export const PLAY_V = 1;
/** The call-state payload's `v`, its kinds (a screen share's quality, a watched set, a line of the call's chat) and its limits (wire 10). */
export const CALL_STATE_V = 1;
export const CALL_STATE_SHARE_QUALITY = 1;
export const CALL_STATE_WATCHING = 2;
export const CALL_STATE_CHAT = 3;
export const MAX_CHAT_BYTES = 640;
export const MAX_WATCHED_STREAMS = 16;
export const MAX_SHARE_HEIGHT = 8640;
export const MAX_SHARE_FPS = 240;
export const UPLOAD_CLASS_CALL_STATE = 6;
export const MAX_RECORDS_PER_PART = 48;
export const MAX_PARTS = 64;
export const MAX_NAME_SCALARS = 24;
export const MAX_NAME_BYTES = 96;
export const MAX_ICON_BYTES = 32;
export const MAX_DURATION_MS = 10_000;

export const AssetOp = { Add: 0, Remove: 1, Snapshot: 2, SnapshotRequest: 3, RecordsRequest: 4, Records: 5 } as const;
export type AssetOp = (typeof AssetOp)[keyof typeof AssetOp];
export const PlayOp = { Play: 0, Stop: 1 } as const;
export type PlayOp = (typeof PlayOp)[keyof typeof PlayOp];

export type AssetCode = 'E_ASSET_STRUCTURE' | 'E_ASSET_META' | 'E_ASSET_KIND' | 'E_ASSET_SNAPSHOT' | 'E_ASSET_SIG' | 'E_BLOB_OPEN' | 'E_PLAY_STRUCTURE' | 'E_CALL_STATE_STRUCTURE';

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

/** A picture's meta: the main image's mime, size and part, and an animation's still part. */
export interface PictureMeta { mime: string; animated: boolean; w: number; h: number; main: [number, number]; still: [number, number] | null }
/** Kind 1: `[mime, animated(uint 0|1), w, h, [off, len], [off, len] | null]` (the subset has no boolean). */
export const pictureMeta = (m: PictureMeta): CborValue[] => [m.mime, m.animated ? 1 : 0, m.w, m.h, m.main, m.still];
/** Kind 2: the owner's user_id, then the picture meta's six elements in place. */
export const avatarMeta = (userId: Uint8Array, m: PictureMeta): CborValue[] => [userId, ...pictureMeta(m)];
/** Kind 3 (wire 10): the emoji's name, then the picture meta's six elements in place. */
export const emojiMeta = (name: string, m: PictureMeta): CborValue[] => [name, ...pictureMeta(m)];

/** The record's first nine elements, in order. */
function unsigned(r: Omit<AssetRecord, 'sig'>): CborValue[] {
  return [r.assetId, r.kind, r.blobId, r.key, r.nonce, r.size, r.meta, r.uploaderDevice, r.createdMs];
}

/**
 * What `sig` signs (`communityId` is the empty bstr for a profile picture, kind 2): the deterministic CBOR of the eleven-element array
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

/** `asset_id` = the first 16 bytes of SHA-256("dilla asset id v1" || community_id || blob_id); a profile picture's community is empty. */
export async function deriveAssetId(communityId: Uint8Array, blobId: Uint8Array): Promise<Uint8Array> {
  return (await sha256(concat(utf8(ASSET_ID_CONTEXT), communityId, blobId))).subarray(0, 16);
}

export function encodeEnvelope(op: number, body: CborValue): Uint8Array { return encode([ENVELOPE_V, op, body]); }
export const addBody = (r: AssetRecord): CborValue => recordValue(r);
/** `[asset_id, kind]`, and `[asset_id, 2, user_id]` for a profile picture. */
export const removeBody = (assetId: Uint8Array, kind: number, userId?: Uint8Array): CborValue => userId ? [assetId, kind, userId] : [assetId, kind];
export const recordsRequestBody = (kind: number, users: Uint8Array[]): CborValue => [kind, users];
export const recordsBody = (records: AssetRecord[]): CborValue => records.map(recordValue);
export const snapshotBody = (epoch: number, part: number, parts: number, records: AssetRecord[]): CborValue =>
  [epoch, part, parts, records.map(recordValue)];
export const requestBody = (forDevice: Uint8Array): CborValue => [forDevice];

export function encodePlay(op: number, playId: Uint8Array, assetId: Uint8Array | null, sentMs: number): Uint8Array {
  return encode([PLAY_V, op, playId, assetId, sentMs]);
}

/** `[v, kind, stream, height, fps, seq]` (04 § Call state payload). */
export function encodeCallState(kind: number, stream: Uint8Array, height: number, fps: number, seq: number, v = CALL_STATE_V): Uint8Array {
  return encode([v, kind, stream, height, fps, seq]);
}

/** Kind 2, `[v, 2, streams, seq]`: the screen streams a device watches (04 § Call state payload). */
export function encodeWatching(streams: Uint8Array[], seq: number, kind = CALL_STATE_WATCHING): Uint8Array {
  return encode([CALL_STATE_V, kind, streams, seq]);
}

/** Kind 3, `[v, 3, line, text, seq]`: a line of the call's chat (04 § Call state payload). */
export function encodeChatLine(line: Uint8Array, text: string, seq: number, kind = CALL_STATE_CHAT): Uint8Array {
  return encode([CALL_STATE_V, kind, line, text, seq]);
}

/** A line's text: 1 to 640 bytes of UTF-8, something in it to see, no control character but the line feed. */
export function chatTextOk(text: string): boolean {
  return utf8(text).length <= MAX_CHAT_BYTES && !/^[\p{White_Space}\p{Default_Ignorable_Code_Point}\u2800\ufff9-\ufffb]*$/u.test(text) && !/[^\P{Cc}\n]/u.test(text);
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

/** A picture blob: AES-256-GCM under `aad` ("dilla avatar v1", "dilla icon v1" or "dilla emoji v1") over its parts back to back. */
export async function sealPicture(aad: string, key: Uint8Array, nonce: Uint8Array, plain: Uint8Array): Promise<Uint8Array> {
  const k = await crypto.subtle.importKey('raw', key, { name: 'AES-GCM' }, false, ['encrypt']);
  return new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: utf8(aad), tagLength: 128 }, k, plain));
}

export async function openPicture(aad: string, key: Uint8Array, nonce: Uint8Array, stored: Uint8Array): Promise<Uint8Array> {
  const k = await crypto.subtle.importKey('raw', key, { name: 'AES-GCM' }, false, ['decrypt']);
  return new Uint8Array(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: nonce, additionalData: utf8(aad), tagLength: 128 }, k, stored));
}

// ---------------------------------------------------------------------------------------------
// The reference checker. It applies 04's decode rules in the order 04 names: structure (the whole
// envelope, every record's shape included), then the snapshot bounds, then the asset kind (every
// record's), then the kind's meta limits. Signatures and the reference list are receiver rules, not decode rules.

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
  const m = meta as CborValue[];
  if (kind === ASSET_KIND_SOUND) {
    if (m.length !== 4 || typeof m[0] !== 'string' || typeof m[1] !== 'string' || !isUint(m[2]!) || !isUint(m[3]!)) {
      throw new AssetVectorError(s, 'sound meta is [name, icon, duration_ms, format]');
    }
  }
  if (kind === ASSET_KIND_ICON && !(m.length === 6 && isPictureShape(m))) throw new AssetVectorError(s, 'icon meta is [mime, animated, w, h, part, part | null]');
  if (kind === ASSET_KIND_AVATAR && !(m.length === 7 && isBstr(m[0]!, 16) && isPictureShape(m.slice(1)))) {
    throw new AssetVectorError(s, 'avatar meta is [user_id, mime, animated, w, h, part, part | null]');
  }
  if (kind === ASSET_KIND_EMOJI && !(m.length === 7 && typeof m[0] === 'string' && isPictureShape(m.slice(1)))) {
    throw new AssetVectorError(s, 'emoji meta is [name, mime, animated, w, h, part, part | null]');
  }
  return r as CborValue[];
}

const isPart = (v: CborValue): boolean => Array.isArray(v) && v.length === 2 && isUint(v[0]!) && isUint(v[1]!);
function isPictureShape(m: CborValue[]): boolean {
  return typeof m[0] === 'string' && isUint(m[1]!) && isUint(m[2]!) && isUint(m[3]!) && isPart(m[4]!) && (m[5] === null || isPart(m[5]!));
}

/** The picture meta rule of 04 § Asset envelope: `m` is the six picture elements, `size` the record's plaintext size.
 * `side` overrides the side limit of stills and animations alike (a custom emoji's 128). */
export function pictureProblem(m: CborValue[], size: number, side?: number): string | null {
  const [mime, animated, w, h, main, still] = m as [string, number, number, number, [number, number], [number, number] | null];
  if (!(PICTURE_MIMES as readonly string[]).includes(mime)) return `mime ${mime}`;
  if (animated !== 0 && animated !== 1) return `animated ${animated}`;
  if ((animated === 1) !== (mime === 'image/gif')) return 'only a GIF is animated';
  if ((still !== null) !== (animated === 1)) return 'a still part exactly when animated';
  const max = side ?? (animated === 1 ? ANIMATED_SIDE : STILL_SIDE);
  if (w < 1 || w > max || h < 1 || h > max) return `${w} x ${h}`;
  const parts = still ? [main, still] : [main];
  for (const [off, len] of parts) {
    if (off > 0xffff_ffff || len > 0xffff_ffff) return 'a part over u32';
    if (len === 0 || off + len > size) return 'a part outside the plaintext';
  }
  if (still && !(still[0] + still[1] <= main[0] || main[0] + main[1] <= still[0])) return 'overlapping parts';
  return null;
}

/** The emoji meta rule of 04 § Asset envelope (wire 10): `m` is the seven emoji elements. The name is 2 to 32 of
 * [A-Za-z0-9_]; the picture is a PNG or a GIF, at most 128 x 128, and its stored bytes at most 262 144. */
export function emojiProblem(m: CborValue[], size: number): string | null {
  const name = m[0] as string;
  if (!/^[A-Za-z0-9_]{2,32}$/.test(name)) return 'emoji name';
  if (!(EMOJI_MIMES as readonly string[]).includes(m[1] as string)) return `emoji mime ${String(m[1])}`;
  if (size + TAG_LEN > MAX_EMOJI_STORED) return `an emoji of ${size} bytes`;
  return pictureProblem(m.slice(1), size, EMOJI_SIDE);
}

/** The name rule of 04 § Asset envelope (R11): the byte limit on the raw tstr, the scalar limit after NFC and trimming. */
export function nameProblem(name: string): string | null {
  if (utf8(name).length > MAX_NAME_BYTES) return 'name over 96 bytes';
  if (/\p{Cc}/u.test(name)) return 'name holds a control character';
  const scalars = [...name.normalize('NFC').trim()].length;
  if (scalars < 1 || scalars > MAX_NAME_SCALARS) return `name of ${scalars} scalar values`;
  return null;
}

/** What an asset edit is bound to beside its editor. */
export interface EditPlace { communityId: Uint8Array; assetId: Uint8Array; rev: number }

export function editSigningBytes(p: EditPlace, name: string, icon: string, editorDevice: Uint8Array): Uint8Array {
  return encode([EDIT_CONTEXT, p.communityId, p.assetId, p.rev, name, icon, editorDevice]);
}

const editAad = (p: EditPlace): Uint8Array => concat(utf8(EDIT_CONTEXT), p.communityId, p.assetId, be64(p.rev));

async function editKey(recordKey: Uint8Array, assetId: Uint8Array, use: 'encrypt' | 'decrypt'): Promise<CryptoKey> {
  const k = await hkdfSha256(new Uint8Array(0), recordKey, concat(utf8(EDIT_CONTEXT), assetId), 32);
  return crypto.subtle.importKey('raw', k, { name: 'AES-GCM' }, false, [use]);
}

/** `nonce || AES-256-GCM(k, nonce, aad, plain)` for a plaintext of 256 bytes. */
export async function sealEditPlaintext(recordKey: Uint8Array, nonce: Uint8Array, p: EditPlace, plain: Uint8Array): Promise<Uint8Array> {
  const k = await editKey(recordKey, p.assetId, 'encrypt');
  return concat(nonce, new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: editAad(p), tagLength: 128 }, k, plain)));
}

/** The deterministic CBOR of `[name, icon, sig]`, padded with zeros to 256 bytes. */
export function editPlaintext(name: string, icon: string, sig: Uint8Array): Uint8Array {
  const plain = new Uint8Array(EDIT_PLAINTEXT_LEN);
  plain.set(encode([name, icon, sig]));
  return plain;
}

/** Rules 3 to 6 of 04 § Asset edit, "Taking an edit", in its order. The list's own check of the device is not here. */
export async function openEdit(recordKey: Uint8Array, p: EditPlace, editorDevice: Uint8Array, dskPub: Uint8Array, sealed: Uint8Array): Promise<{ name: string; icon: string }> {
  if (sealed.length !== EDIT_SEALED_LEN) throw new AssetVectorError('E_BLOB_OPEN', `sealed of ${sealed.length} bytes`);
  let plain: Uint8Array;
  try {
    const k = await editKey(recordKey, p.assetId, 'decrypt');
    plain = new Uint8Array(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: sealed.subarray(0, 12), additionalData: editAad(p), tagLength: 128 }, k, sealed.subarray(12)));
  } catch { throw new AssetVectorError('E_BLOB_OPEN', 'the edit does not open in its place'); }
  const content = editContent(plain);
  if (!content) throw new AssetVectorError('E_ASSET_STRUCTURE', 'not [name, icon, sig] and zeros');
  const { name, icon, sig } = content;
  const problem = nameProblem(name) ?? (utf8(icon).length > MAX_ICON_BYTES ? 'icon over 32 bytes' : null);
  if (problem) throw new AssetVectorError('E_ASSET_META', problem);
  if (!await verify(dskPub, editSigningBytes(p, name, icon, editorDevice), sig)) throw new AssetVectorError('E_ASSET_SIG', 'the signature does not verify');
  return { name, icon };
}

/** `[name, icon, sig]` at the start of `plain` with only zeros after it, or null. An item's length is in its bytes, so at most one prefix decodes. */
function editContent(plain: Uint8Array): { name: string; icon: string; sig: Uint8Array } | null {
  for (let n = 1; n <= plain.length; n++) {
    let v: CborValue;
    try { v = strictDecode(plain.subarray(0, n), 'E_ASSET_STRUCTURE'); } catch { continue; }
    if (!Array.isArray(v) || v.length !== 3) return null;
    const [name, icon, sig] = v;
    if (typeof name !== 'string' || typeof icon !== 'string' || !(sig instanceof Uint8Array) || sig.length !== 64) return null;
    return plain.subarray(n).every((b) => b === 0) ? { name, icon, sig } : null;
  }
  return null;
}

const knownKind = (k: CborValue): boolean => k === ASSET_KIND_SOUND || k === ASSET_KIND_ICON || k === ASSET_KIND_AVATAR || k === ASSET_KIND_EMOJI;

function checkRecordKind(r: CborValue[]): void {
  if (!knownKind(r[1]!)) throw new AssetVectorError('E_ASSET_KIND', `asset kind ${String(r[1])}`);
}

function checkRecordValues(r: CborValue[]): void {
  checkRecordKind(r);
  if (r[1] === ASSET_KIND_EMOJI) {
    const problem = emojiProblem(r[6] as CborValue[], r[5] as number);
    if (problem) throw new AssetVectorError('E_ASSET_META', problem);
    return;
  }
  if (r[1] !== ASSET_KIND_SOUND) {
    const m = r[6] as CborValue[];
    const problem = pictureProblem(r[1] === ASSET_KIND_AVATAR ? m.slice(1) : m, r[5] as number);
    if (problem) throw new AssetVectorError('E_ASSET_META', problem);
    return;
  }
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
      if (!Array.isArray(body) || (body.length !== 2 && body.length !== 3) || !isBstr(body[0]!, 16) || !isUint(body[1]!)) throw new AssetVectorError(s, 'remove is [asset_id, kind] or [asset_id, 2, user_id]');
      if ((body.length === 3) !== (body[1] === ASSET_KIND_AVATAR)) throw new AssetVectorError(s, 'a remove names a user_id exactly for kind 2');
      if (body.length === 3 && !isBstr(body[2]!, 16)) throw new AssetVectorError(s, 'user_id of 16 bytes');
      if (!knownKind(body[1]!)) throw new AssetVectorError('E_ASSET_KIND', `asset kind ${String(body[1])}`);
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
      records.forEach(checkRecordKind);
      // A snapshot carries sounds and the icon; profile pictures come by op 4 and 5.
      if (records.some((r) => r[1] === ASSET_KIND_AVATAR)) throw new AssetVectorError('E_ASSET_KIND', 'a profile picture in a snapshot');
      break;
    }
    case AssetOp.RecordsRequest: {
      if (!Array.isArray(body) || body.length !== 2 || !isUint(body[0]!) || !Array.isArray(body[1])) throw new AssetVectorError(s, 'records request is [kind, [user_id, …]]');
      const users = body[1] as CborValue[];
      if (users.length < 1 || users.length > MAX_RECORDS_REQUEST) throw new AssetVectorError(s, `${users.length} users`);
      if (!users.every((u) => isBstr(u, 16))) throw new AssetVectorError(s, 'user_id of 16 bytes');
      if (new Set(users.map((u) => hex(u as Uint8Array))).size !== users.length) throw new AssetVectorError(s, 'a user named twice');
      if (body[0] !== ASSET_KIND_AVATAR) throw new AssetVectorError('E_ASSET_KIND', `asset kind ${String(body[0])}`);
      return { op: AssetOp.RecordsRequest, records: 0 };
    }
    case AssetOp.Records: {
      if (!Array.isArray(body)) throw new AssetVectorError(s, 'records is [asset, …]');
      records = (body as CborValue[]).map(checkRecordShape);
      if (records.length < 1 || records.length > MAX_RECORDS_REQUEST) throw new AssetVectorError(s, `${records.length} records`);
      records.forEach(checkRecordKind);
      if (records.some((r) => r[1] !== ASSET_KIND_AVATAR)) throw new AssetVectorError('E_ASSET_KIND', 'op 5 carries profile pictures only');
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

/** A checked call state: kind 1, a share's quality, kind 2, a watched set, or kind 3, a line of the call's chat. */
export type CheckedCallState =
  | { kind: 1; stream: Uint8Array; height: number; fps: number; seq: number }
  | { kind: 2; streams: Uint8Array[]; seq: number }
  | { kind: 3; line: Uint8Array; text: string; seq: number };

/** Bytewise order: negative, zero or positive as `a` sorts before, with or after `b`. */
function compareBytes(a: Uint8Array, b: Uint8Array): number {
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i]! - b[i]!;
  return a.length - b.length;
}

/** Decodes and checks a call-state payload, dispatching on its kind; throws AssetVectorError('E_CALL_STATE_STRUCTURE'). */
export function checkCallState(bytes: Uint8Array): CheckedCallState {
  const s = 'E_CALL_STATE_STRUCTURE';
  const v = strictDecode(bytes, s);
  if (!Array.isArray(v)) throw new AssetVectorError(s, 'a call state is an array');
  if (v[0] !== CALL_STATE_V) throw new AssetVectorError(s, `v ${String(v[0])}`);
  if (v[1] === CALL_STATE_WATCHING) {
    if (v.length !== 4) throw new AssetVectorError(s, 'a watched set is [v, 2, streams, seq]');
    const [, , streams, seq] = v as CborValue[];
    if (!Array.isArray(streams) || streams.length > MAX_WATCHED_STREAMS) throw new AssetVectorError(s, `at most ${MAX_WATCHED_STREAMS} streams`);
    if (!streams.every((x) => isBstr(x, 16))) throw new AssetVectorError(s, 'each stream is 16 bytes');
    const keys = streams as Uint8Array[];
    if (!keys.every((k, i) => i === 0 || compareBytes(keys[i - 1]!, k) < 0)) throw new AssetVectorError(s, 'streams strictly ascending');
    if (!isUint(seq!)) throw new AssetVectorError(s, 'seq');
    return { kind: 2, streams: keys, seq: Number(seq) };
  }
  if (v[1] === CALL_STATE_CHAT) {
    if (v.length !== 5) throw new AssetVectorError(s, 'a line is [v, 3, line, text, seq]');
    const [, , line, text, seq] = v as CborValue[];
    if (!isBstr(line!, 16)) throw new AssetVectorError(s, 'line is 16 bytes');
    if (typeof text !== 'string' || !chatTextOk(text)) throw new AssetVectorError(s, 'text');
    if (!isUint(seq!)) throw new AssetVectorError(s, 'seq');
    return { kind: 3, line: line as Uint8Array, text, seq: Number(seq) };
  }
  if (v.length !== 6) throw new AssetVectorError(s, 'a call state is [v, kind, stream, height, fps, seq]');
  const [, kind, stream, height, fps, seq] = v as CborValue[];
  if (kind !== CALL_STATE_SHARE_QUALITY) throw new AssetVectorError(s, `kind ${String(kind)}`);
  if (!isBstr(stream!, 16)) throw new AssetVectorError(s, 'stream is 16 bytes');
  const inRange = (x: CborValue, max: number) => isUint(x) && Number(x) >= 1 && Number(x) <= max;
  if (!inRange(height!, MAX_SHARE_HEIGHT)) throw new AssetVectorError(s, 'height');
  if (!inRange(fps!, MAX_SHARE_FPS)) throw new AssetVectorError(s, 'fps');
  if (!isUint(seq!)) throw new AssetVectorError(s, 'seq');
  return { kind: 1, stream: stream as Uint8Array, height: Number(height), fps: Number(fps), seq: Number(seq) };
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
/** A profile picture (kind 2) is signed, and its asset_id derived, under the empty community. */
const USER_SCOPE = new Uint8Array(0);
const USER_ID = fill(16, 0x8b);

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

  // Wire 9: a picture blob under each aad. The plaintexts stand in for images (the vectors never
  // decode one): the icon's single PNG part, and the avatar's animated GIF part, then its still.
  const pictureBlob = async (name: string, aad: string, plain: Uint8Array, b: number) => {
    const key = fill(32, b);
    const nonce = fill(12, b + 1);
    const sealed = await sealPicture(aad, key, nonce, plain);
    return { name, aad: utf8(aad), plain, key, nonce, stored: sealed, blob_id: await sha256(sealed), size: plain.length };
  };
  const iconBlob = await pictureBlob('a server icon, one 64-byte PNG part', AAD_ICON, concat(new Uint8Array([0x89, 0x50, 0x4e, 0x47]), seqId(60, 0x10)), 0xa0);
  const avatarBlob = await pictureBlob('a profile picture, a 64-byte GIF part then a 32-byte PNG still', AAD_AVATAR,
    concat(utf8('GIF89a'), seqId(58, 0x20), new Uint8Array([0x89, 0x50, 0x4e, 0x47]), seqId(28, 0x30)), 0xa2);
  // Wire 10: a custom emoji's blob, an animated GIF part then its PNG still, under "dilla emoji v1".
  const emojiBlob = await pictureBlob('a custom emoji, a 64-byte GIF part then a 32-byte PNG still', AAD_EMOJI,
    concat(utf8('GIF89a'), seqId(58, 0x50), new Uint8Array([0x89, 0x50, 0x4e, 0x47]), seqId(28, 0x60)), 0xa4);
  const picture_blobs = [iconBlob, avatarBlob, emojiBlob];

  const devA = (await keyFromSeed(DSK_SEED_A));
  const devB = (await keyFromSeed(DSK_SEED_B));
  const deviceA = fill(16, 0x87);
  const deviceB = fill(16, 0x88);
  const base = async (i: number, meta: SoundMeta, dev: Uint8Array): Promise<Omit<AssetRecord, 'sig'>> => ({
    assetId: await deriveAssetId(COMMUNITY_ID, seqId(32, 0x40 + i)), kind: ASSET_KIND_SOUND, blobId: seqId(32, 0x40 + i), key: seqId(32, 0x90 + i),
    nonce: seqId(12, 0xc0 + i), size: 960_044, meta: soundMeta(meta), uploaderDevice: dev, createdMs: 1_765_620_000_000 + i,
  });

  const iconMeta: PictureMeta = { mime: 'image/png', animated: false, w: 256, h: 256, main: [0, 64], still: null };
  const avatarPicture: PictureMeta = { mime: 'image/gif', animated: true, w: 128, h: 128, main: [0, 64], still: [64, 32] };
  const emojiStill: PictureMeta = { mime: 'image/png', animated: false, w: 128, h: 128, main: [0, 1_000], still: null };
  const emojiAnimated: PictureMeta = { mime: 'image/gif', animated: true, w: 128, h: 96, main: [0, 64], still: [64, 32] };
  const emojiStillBlob = seqId(32, 0x70);
  const recordInputs: Array<{ name: string; seed: Uint8Array; community?: Uint8Array; rec: Omit<AssetRecord, 'sig'> }> = [
    { name: 'a sound named Tada, the sound blob below', seed: DSK_SEED_A, rec: {
      assetId: await deriveAssetId(COMMUNITY_ID, blobId), kind: ASSET_KIND_SOUND, blobId, key: blobKey, nonce: blobNonce, size: clip.length,
      meta: soundMeta({ name: 'Tada', icon: 'party-popper', durationMs: 10, format: 0 }), uploaderDevice: deviceA, createdMs: 1_765_620_000_000 } },
    { name: 'a name of 24 four-byte emoji (96 bytes)', seed: DSK_SEED_B, rec: await base(1, { name: NAME_24_EMOJI, icon: 'megaphone', durationMs: 10_000, format: 0 }, deviceB) },
    { name: 'a decomposed name of 96 raw bytes (23 scalar values after NFC)', seed: DSK_SEED_A, rec: await base(2, { name: NAME_96_RAW_BYTES, icon: 'an-icon-name-of-exactly-32-bytes', durationMs: 1, format: 0 }, deviceA) },
    { name: 'a server icon (kind 1), the icon picture blob', seed: DSK_SEED_A, rec: {
      assetId: await deriveAssetId(COMMUNITY_ID, iconBlob.blob_id), kind: ASSET_KIND_ICON, blobId: iconBlob.blob_id, key: iconBlob.key, nonce: iconBlob.nonce, size: iconBlob.size,
      meta: pictureMeta(iconMeta), uploaderDevice: deviceA, createdMs: 1_765_620_000_100 } },
    { name: 'a profile picture (kind 2, the empty community), the avatar picture blob', seed: DSK_SEED_B, community: USER_SCOPE, rec: {
      assetId: await deriveAssetId(USER_SCOPE, avatarBlob.blob_id), kind: ASSET_KIND_AVATAR, blobId: avatarBlob.blob_id, key: avatarBlob.key, nonce: avatarBlob.nonce, size: avatarBlob.size,
      meta: avatarMeta(USER_ID, avatarPicture), uploaderDevice: deviceB, createdMs: 1_765_620_000_200 } },
    // Wire 10: custom emoji (kind 3), community-authored like kinds 0 and 1.
    { name: 'a still custom emoji (kind 3) named party_blob', seed: DSK_SEED_A, rec: {
      assetId: await deriveAssetId(COMMUNITY_ID, emojiStillBlob), kind: ASSET_KIND_EMOJI, blobId: emojiStillBlob, key: seqId(32, 0x74), nonce: seqId(12, 0x78), size: 1_000,
      meta: emojiMeta('party_blob', emojiStill), uploaderDevice: deviceA, createdMs: 1_765_620_000_300 } },
    { name: 'an animated custom emoji (kind 3) with a still part, the emoji picture blob', seed: DSK_SEED_B, rec: {
      assetId: await deriveAssetId(COMMUNITY_ID, emojiBlob.blob_id), kind: ASSET_KIND_EMOJI, blobId: emojiBlob.blob_id, key: emojiBlob.key, nonce: emojiBlob.nonce, size: emojiBlob.size,
      meta: emojiMeta('Dance_2', emojiAnimated), uploaderDevice: deviceB, createdMs: 1_765_620_000_400 } },
  ];
  const records = [];
  const signed: AssetRecord[] = [];
  for (const { name, seed, community = COMMUNITY_ID, rec } of recordInputs) {
    const r = await signRecord(seed, community, rec);
    signed.push(r);
    records.push({ name, community_id: community, dsk_seed: seed, dsk_pub: seed === DSK_SEED_A ? devA.publicKey : devB.publicKey,
      record_cbor: encode(recordValue(r)), signing_bytes: signingBytes(community, rec), sig: r.sig });
  }
  const avatar = signed[4]!;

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
    ['remove of a profile picture, naming its owner', AssetOp.Remove, removeBody(avatar.assetId, ASSET_KIND_AVATAR, USER_ID)],
    ['records request for three users', AssetOp.RecordsRequest, recordsRequestBody(ASSET_KIND_AVATAR, [USER_ID, fill(16, 0x8c), fill(16, 0x8d)])],
    ['records carrying one profile picture', AssetOp.Records, recordsBody([avatar])],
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
  const withoutSig = (r: AssetRecord): Omit<AssetRecord, 'sig'> => { const { sig: _sig, ...rest } = r; return rest; };
  const withRecord = async (patch: Partial<Omit<AssetRecord, 'sig'>>) => {
    const { sig: _sig, ...rest } = good;
    return signRecord(DSK_SEED_A, COMMUNITY_ID, { ...rest, ...patch });
  };
  const goodAdd = encodeEnvelope(AssetOp.Add, addBody(good));
  // `v` = 1 written as 0x18 0x01: a valid CBOR uint, but not the shortest form.
  const nonMinimal = concat(new Uint8Array([0x83, 0x18, 0x01]), goodAdd.subarray(2));
  const env = (name: string, cbor: Uint8Array, error: AssetCode) => ({ name, target: 'envelope', cbor, error });
  const play = (name: string, cbor: Uint8Array) => ({ name, target: 'play', cbor, error: 'E_PLAY_STRUCTURE' as AssetCode });
  const callState = (name: string, cbor: Uint8Array) => ({ name, target: 'call_state', cbor, error: 'E_CALL_STATE_STRUCTURE' as AssetCode });
  const STREAM = fill(16, 0x8c);
  const SENT = 1_765_620_003_000;
  const WATCHED_A = fill(16, 0x8c);
  const WATCHED_B = fill(16, 0x8d);
  const LINE = fill(16, 0x8e);
  const FULL_LINE = 'å'.repeat(MAX_CHAT_BYTES / 2);
  // A receiver rule: the record decodes, but its asset_id is not derived from community_id and blob_id
  // (here another blob's id, as a member claiming someone else's asset_id would sign it).
  const claimed = await withRecord({ assetId: await deriveAssetId(COMMUNITY_ID, seqId(32, 0x41)) });
  const record = (name: string, cbor: Uint8Array) => ({ name, target: 'record', community_id: COMMUNITY_ID, cbor, error: 'E_ASSET_STRUCTURE' as AssetCode });
  const rejects = [
    env('envelope v 2', encode([2, AssetOp.Add, addBody(good)]), 'E_ASSET_STRUCTURE'),
    env('unknown op 6', encode([1, 6, requestBody(deviceB)]), 'E_ASSET_STRUCTURE'),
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
    env('a record of asset kind 4', encodeEnvelope(AssetOp.Add, addBody(await withRecord({ kind: 4 }))), 'E_ASSET_KIND'),
    env('a records request of 49 users', encodeEnvelope(AssetOp.RecordsRequest, recordsRequestBody(ASSET_KIND_AVATAR, Array.from({ length: 49 }, (_, i) => seqId(16, i)))), 'E_ASSET_STRUCTURE'),
    env('a records request naming a user twice', encodeEnvelope(AssetOp.RecordsRequest, recordsRequestBody(ASSET_KIND_AVATAR, [USER_ID, USER_ID])), 'E_ASSET_STRUCTURE'),
    env('a records request of kind 0', encodeEnvelope(AssetOp.RecordsRequest, recordsRequestBody(ASSET_KIND_SOUND, [USER_ID])), 'E_ASSET_KIND'),
    env('a records answer carrying a sound', encodeEnvelope(AssetOp.Records, recordsBody([good])), 'E_ASSET_KIND'),
    env('a profile-picture remove without a user', encodeEnvelope(AssetOp.Remove, removeBody(avatar.assetId, ASSET_KIND_AVATAR)), 'E_ASSET_STRUCTURE'),
    env('a sound remove naming a user', encodeEnvelope(AssetOp.Remove, removeBody(good.assetId, ASSET_KIND_SOUND, USER_ID)), 'E_ASSET_STRUCTURE'),
    env('a snapshot carrying a profile picture', encodeEnvelope(AssetOp.Snapshot, snapshotBody(7, 0, 1, [good, avatar])), 'E_ASSET_KIND'),
    env('an animated picture of 129 x 128', encodeEnvelope(AssetOp.Add, addBody(await signRecord(DSK_SEED_B, USER_SCOPE, { ...withoutSig(avatar), meta: avatarMeta(USER_ID, { ...avatarPicture, w: 129 }) }))), 'E_ASSET_META'),
    env('a GIF that says it is not animated', encodeEnvelope(AssetOp.Add, addBody(await signRecord(DSK_SEED_A, COMMUNITY_ID, { ...withoutSig(signed[3]!), meta: pictureMeta({ ...iconMeta, mime: 'image/gif' }) }))), 'E_ASSET_META'),
    // Wire 10: the emoji meta's limits.
    env('an emoji named a', encodeEnvelope(AssetOp.Add, addBody(await signRecord(DSK_SEED_A, COMMUNITY_ID, { ...withoutSig(signed[5]!), meta: emojiMeta('a', emojiStill) }))), 'E_ASSET_META'),
    env('an emoji of 129 x 128', encodeEnvelope(AssetOp.Add, addBody(await signRecord(DSK_SEED_A, COMMUNITY_ID, { ...withoutSig(signed[5]!), meta: emojiMeta('party_blob', { ...emojiStill, w: 129 }) }))), 'E_ASSET_META'),
    env('a JPEG emoji', encodeEnvelope(AssetOp.Add, addBody(await signRecord(DSK_SEED_A, COMMUNITY_ID, { ...withoutSig(signed[5]!), meta: emojiMeta('party_blob', { ...emojiStill, mime: 'image/jpeg' }) }))), 'E_ASSET_META'),
    env('a snapshot part of 49 records', encodeEnvelope(AssetOp.Snapshot, snapshotBody(7, 0, 1, [...full, good])), 'E_ASSET_SNAPSHOT'),
    env('a snapshot of 65 parts', encodeEnvelope(AssetOp.Snapshot, snapshotBody(7, 0, 65, [good])), 'E_ASSET_SNAPSHOT'),
    env('a snapshot part 1 of 1', encodeEnvelope(AssetOp.Snapshot, snapshotBody(7, 1, 1, [good])), 'E_ASSET_SNAPSHOT'),
    play('a play with a null asset_id', encodePlay(PlayOp.Play, fill(16, 0x8a), null, 1_765_620_001_234)),
    play('a stop with an asset_id', encodePlay(PlayOp.Stop, fill(16, 0x8a), good.assetId, 1_765_620_002_000)),
    play('a play of v 2', encode([2, PlayOp.Play, fill(16, 0x8a), good.assetId, 1_765_620_001_234])),
    // Wire 10: the call-state payload's shape and limits.
    callState('a call state of v 2', encodeCallState(1, STREAM, 1080, 60, SENT, 2)),
    callState('a call state of kind 2 in six elements', encodeCallState(2, STREAM, 1080, 60, SENT)),
    callState('a call state of kind 3 in six elements', encodeCallState(3, STREAM, 1080, 60, SENT)),
    callState('a call state with a stream of 15 bytes', encodeCallState(1, fill(15, 0x8c), 1080, 60, SENT)),
    callState('a call state 8641 high', encodeCallState(1, STREAM, 8641, 60, SENT)),
    callState('a call state at 241 fps', encodeCallState(1, STREAM, 1080, 241, SENT)),
    callState('a call state 0 high', encodeCallState(1, STREAM, 0, 60, SENT)),
    callState('a call state of seven elements', encode([CALL_STATE_V, CALL_STATE_SHARE_QUALITY, STREAM, 1080, 60, SENT, 0])),
    callState('a watched set of 17 streams', encodeWatching(Array.from({ length: 17 }, (_, i) => fill(16, i)), SENT)),
    callState('a watched set naming a stream twice', encodeWatching([STREAM, STREAM], SENT)),
    callState('a watched set out of order', encodeWatching([WATCHED_B, WATCHED_A], SENT)),
    callState('a watched set with a stream of 15 bytes', encodeWatching([fill(15, 0x8c)], SENT)),
    callState('a watched set of five elements', encode([CALL_STATE_V, CALL_STATE_WATCHING, [WATCHED_A], SENT, 0])),
    callState('a call state of kind 4', encodeChatLine(LINE, 'supper is ready', SENT, 4)),
    callState('a line with an empty text', encodeChatLine(LINE, '', SENT)),
    callState('a line of white space only', encodeChatLine(LINE, ' \n\u2003', SENT)),
    callState('a line of invisible characters only', encodeChatLine(LINE, ' \u200b\u2800', SENT)),
    callState('a line of 641 bytes', encodeChatLine(LINE, 'a'.repeat(641), SENT)),
    callState('a line with a NUL', encodeChatLine(LINE, 'a\0b', SENT)),
    callState('a line with an id of 15 bytes', encodeChatLine(fill(15, 0x8e), 'supper is ready', SENT)),
    record('an asset_id not derived from its community and blob_id', encode(recordValue(claimed))),
  ];

  // 04 § Asset edit: edits of the first record, whose key seals them.
  const edit = async (name: string, e: { rev: number; label: string; icon: string; device: Uint8Array; seed: Uint8Array; nonce: number }) => {
    const place: EditPlace = { communityId: COMMUNITY_ID, assetId: good.assetId, rev: e.rev };
    const dsk = await keyFromSeed(e.seed);
    const signing_bytes = editSigningBytes(place, e.label, e.icon, e.device);
    const sig = await sign(dsk.privateKey, signing_bytes);
    const nonce = fill(12, e.nonce);
    const sealed = await sealEditPlaintext(good.key, nonce, place, editPlaintext(e.label, e.icon, sig));
    return { name, community_id: COMMUNITY_ID, asset_id: good.assetId, key: good.key, nonce, rev: e.rev, label: e.label, icon: e.icon,
      editor_device: e.device, dsk_seed: e.seed, dsk_pub: dsk.publicKey, signing_bytes, sig, sealed };
  };
  const rimshot = { rev: 7, label: 'Rimshot', icon: 'drum', device: deviceB, seed: DSK_SEED_B, nonce: 0xb0 };
  const asset_edits = [
    await edit('the sound Tada renamed Rimshot by another device', rimshot),
    await edit('an edit at the limits: 24 four-byte emoji, a 32-byte icon, rev 2^40', { rev: 2 ** 40, label: NAME_24_EMOJI, icon: 'an-icon-name-of-exactly-32-bytes', device: deviceA, seed: DSK_SEED_A, nonce: 0xb1 }),
  ];
  type Edit = (typeof asset_edits)[number];
  // What a receiver holds and is given, and the first rule that refuses it.
  const editReject = (name: string, e: Edit, error: AssetCode) =>
    ({ name, community_id: e.community_id, asset_id: e.asset_id, key: e.key, rev: e.rev, editor_device: e.editor_device, dsk_pub: e.dsk_pub, sealed: e.sealed, error });
  const renamed = asset_edits[0]!;
  const dirtyPlain = editPlaintext(renamed.label, renamed.icon, renamed.sig);
  dirtyPlain[EDIT_PLAINTEXT_LEN - 1] = 1;
  const dirty = await sealEditPlaintext(good.key, renamed.nonce, { communityId: COMMUNITY_ID, assetId: good.assetId, rev: renamed.rev }, dirtyPlain);
  const edit_rejects = [
    editReject('an edit listed under another rev', { ...renamed, rev: 8 }, 'E_BLOB_OPEN'),
    editReject('an edit whose padding is not zero', { ...renamed, sealed: dirty }, 'E_ASSET_STRUCTURE'),
    editReject('an edit to a name of 25 characters', await edit('', { ...rimshot, label: 'a'.repeat(25) }), 'E_ASSET_META'),
    editReject('an edit another device signed', { ...renamed, dsk_pub: devA.publicKey }, 'E_ASSET_SIG'),
  ];

  return {
    version: 1,
    description: 'wire 8 server assets, wire 9 pictures and wire 10 custom emoji (01 § Group kinds, 04 § Asset envelope, § Asset edit, § Play payload, § Call state payload). A kind-3 record (a custom emoji) is community-authored, its meta [name, mime, animated, w, h, main, still], its blob sealed under "dilla emoji v1". A kind-2 record (a profile picture) has the empty community_id: its signing_bytes carry the empty bstr and its asset_id is SHA-256("dilla asset id v1" || blob_id)[0..16]. picture_blobs: stored = AES-256-GCM(key, nonce, aad, plain) with its tag, aad "dilla icon v1", "dilla avatar v1" or "dilla emoji v1", blob_id = SHA-256(stored). binding_kind4 = the dilla_binding of a kind-4 group (target_id = community_id, media_version 0). records: sig = Ed25519(dsk, signing_bytes), signing_bytes = CBOR(["dilla asset v1", community_id, the record\'s first nine elements in place]); asset_id = the first 16 bytes of SHA-256("dilla asset id v1" || community_id || blob_id). envelopes and plays = unpadded deterministic CBOR (padding is MLS\'s); MLS authenticated_data is "dilla asset v1" in a kind-4 group, "dilla play v1" for a play or stop and "dilla call state v1" for a call state (wire 10, class 6: kind 1 [v, 1, stream, height, fps, seq], kind 2 [v, 2, streams, seq] with at most 16 streams strictly ascending, kind 3 [v, 3, line, text, seq] with a text of 1 to 640 bytes, not only white space and invisible characters, and with no control character but the line feed). sound_blob: stored = AES-256-GCM(key, nonce, aad "dilla sound v1", clip) with its tag, blob_id = SHA-256(stored), clip = canonical WAV (PCM 16-bit LE, mono, 48 kHz). rejects = inputs a decoder refuses with the named code; target names the decoder (record: the receiver\'s asset_id check under community_id).',
    aad_asset_mls: utf8(AAD_ASSET_MLS),
    aad_play_mls: utf8(AAD_PLAY_MLS),
    aad_call_state_mls: utf8(AAD_CALL_STATE_MLS),
    binding_kind4,
    records,
    envelopes,
    plays,
    call_states: [
      { name: 'a 1080p60 screen share', class: UPLOAD_CLASS_CALL_STATE, cbor: encodeCallState(CALL_STATE_SHARE_QUALITY, STREAM, 1080, 60, SENT), kind: CALL_STATE_SHARE_QUALITY, height: 1080, fps: 60, seq: SENT },
      { name: 'a device watching two screen shares', class: UPLOAD_CLASS_CALL_STATE, cbor: encodeWatching([WATCHED_A, WATCHED_B], SENT + 1), kind: CALL_STATE_WATCHING, streams: [WATCHED_A, WATCHED_B], seq: SENT + 1 },
      { name: 'a line of the call\'s chat', class: UPLOAD_CLASS_CALL_STATE, cbor: encodeChatLine(LINE, 'supper is ready\nin five minutes', SENT + 2), kind: CALL_STATE_CHAT, line: LINE, text: 'supper is ready\nin five minutes', seq: SENT + 2 },
      { name: 'a line of 640 bytes', class: UPLOAD_CLASS_CALL_STATE, cbor: encodeChatLine(LINE, FULL_LINE, SENT + 3), kind: CALL_STATE_CHAT, line: LINE, text: FULL_LINE, seq: SENT + 3 },
    ],
    sound_blob,
    picture_blobs,
    asset_edits,
    edit_rejects,
    rejects,
  };
}
