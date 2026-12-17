import { encode, decode, type CborValue } from './cbor.ts';
import { hmacSha256 } from './hmac.ts';
import { concat, utf8, be64 } from './bytes.ts';

// A const object, not a TypeScript enum: Node's type stripping (used by `npm run vectors`) cannot execute enums.
export const EnvelopeType = { Message: 0, Edit: 1, Delete: 2, ReactionAdd: 3, ReactionRemove: 4, Pin: 5, Unpin: 6, History: 7, HistoryOptIn: 8, AvatarRecord: 9 } as const;
export type EnvelopeType = (typeof EnvelopeType)[keyof typeof EnvelopeType];
const ENVELOPE_TYPES = new Set<number>(Object.values(EnvelopeType));

export type Attachment = { blobId: Uint8Array; key: Uint8Array; nonce: Uint8Array; size: number; mime: string; w: number | null; h: number | null; thumb: Uint8Array | null; name: string };
export type Preview = { url: string; title: string; description: string; image: Uint8Array | null };
export type Envelope = {
  v: 1; msgId: Uint8Array; type: EnvelopeType; threadId: Uint8Array | null; replyTo: Uint8Array | null;
  body: string; attachments: Attachment[]; previews: Preview[]; kf: Uint8Array;
};

const FRANK_DOMAIN = utf8('dilla frank v1');
const TAG_DOMAIN = utf8('dilla frank tag v1');

function assertLen(b: Uint8Array, n: number, what: string) { if (b.length !== n) throw new Error(`${what}: expected ${n} bytes, got ${b.length}`); }

// Limits (04-envelope-and-franking.md, "Envelope").
const MAX_BODY_LONG = 4000; // type 1, and type 0 from anyone but a Bot (senderAllows), UTF-8 bytes
const MAX_BODY_BOT = 16000; // type 0 from a Bot: the envelope admits this much (04 § Envelope, the sender rule)
const MAX_BODY_SHORT = 32; // type 3/4, a Unicode emoji, UTF-8 bytes
export const MAX_BODY_REACTION_TOKEN = 68; // type 3/4 (wire 10): one custom token, `<:name:id>`
const MAX_BODY_NONE = 0; // type 2/5/6: a tombstone, pin or unpin carries no body at all
const MAX_BODY_HISTORY = 160; // type 7, ASCII: "v1 <request_id> <joiner_device> <group_id> <lo_seq> <hi_seq> <entries>"
const MAX_BODY_OPT_IN = 3; // type 8: "on" or "off"
const MAX_BODY_AVATAR = 1024; // type 9 (wire 9): an asset envelope op of kind 2, unpadded base64url
export const HISTORY_MIME = 'application/vnd.dilla.history';
const MAX_ATTACHMENTS = 10;
const MAX_PREVIEWS = 2;
const MAX_PREVIEW_IMAGE = 16384;
const MAX_THUMB = 8192;
const MAX_MIME = 255;
const MAX_NAME = 255; // attachment name, UTF-8 bytes
const MAX_URL = 2048;
const MAX_TITLE = 256;
const MAX_DESCRIPTION = 1024;

/**
 * 04 § Envelope, the sender rule: whether a sender of `kind` (0 a member, 1 a Bot, as the receiver
 * trusts it) may send a type-`type` body of `bodyLen` UTF-8 bytes. A type-0 body over 4 000 bytes
 * is the Bot's alone, up to 16 000; every other body is bounded by its type alone.
 */
export function senderAllows(type: EnvelopeType, bodyLen: number, kind: number): boolean {
  const limits: Record<number, number> = {
    [EnvelopeType.Message]: kind === 1 ? MAX_BODY_BOT : MAX_BODY_LONG,
    [EnvelopeType.Edit]: MAX_BODY_LONG,
    [EnvelopeType.Delete]: MAX_BODY_NONE,
    [EnvelopeType.ReactionAdd]: MAX_BODY_REACTION_TOKEN,
    [EnvelopeType.ReactionRemove]: MAX_BODY_REACTION_TOKEN,
    [EnvelopeType.Pin]: MAX_BODY_NONE,
    [EnvelopeType.Unpin]: MAX_BODY_NONE,
    [EnvelopeType.History]: MAX_BODY_HISTORY,
    [EnvelopeType.HistoryOptIn]: MAX_BODY_OPT_IN,
    [EnvelopeType.AvatarRecord]: MAX_BODY_AVATAR,
  };
  const limit = limits[type];
  return limit !== undefined && bodyLen <= limit;
}

function assertLimit(cond: boolean, what: string) { if (!cond) throw new Error(`envelope: limit exceeded: ${what}`); }

// A type-7 body: single spaces, three ids of 32 lowercase hex digits, three canonical decimal u64
// numbers with lo_seq <= hi_seq and entries >= 1.
const HEX32 = /^[0-9a-f]{32}$/;
const DEC = /^(0|[1-9][0-9]*)$/;
const U64_MAX = 2n ** 64n - 1n;
export function isHistoryBody(body: string): boolean {
  const t = body.split(' ');
  if (t.length !== 7 || t[0] !== 'v1') return false;
  if (!t.slice(1, 4).every(x => HEX32.test(x))) return false;
  const nums = t.slice(4);
  if (!nums.every(x => DEC.test(x))) return false;
  const [lo, hi, entries] = nums.map(x => BigInt(x)) as [bigint, bigint, bigint];
  return lo <= U64_MAX && hi <= U64_MAX && entries <= U64_MAX && lo <= hi && entries >= 1n;
}

// Wire 10 (04 § Custom emoji): a custom emoji token, matched literally: `<:`, a name of 2 to 32 of
// [A-Za-z0-9_], `:`, the 32 lower-case hex digits of its asset_id and `>`. Any other spelling is text.
const EMOJI_TOKEN = /^<:[A-Za-z0-9_]{2,32}:[0-9a-f]{32}>$/;
export function isEmojiToken(s: string): boolean {
  return EMOJI_TOKEN.test(s);
}

/**
 * A reaction body (type 3/4), in the core's order (`reaction_body_ok`): over 68 bytes is a limit; a
 * body starting `<:` that is no token is a shape; any other body over 32 bytes is a limit; an empty
 * body is a shape. `null` when the body is a reaction's.
 */
export function reactionBodyProblem(body: string): 'limit' | 'shape' | null {
  const len = utf8(body).length;
  if (len > MAX_BODY_REACTION_TOKEN) return 'limit';
  const token = isEmojiToken(body);
  if (body.startsWith('<:') && !token) return 'shape';
  if (len > MAX_BODY_SHORT && !token) return 'limit';
  if (len === 0) return 'shape';
  return null;
}

// A type-9 body: non-empty unpadded base64url (RFC 4648 § 5) whose unused bits are zero, so it is
// the one encoding of the bytes it carries.
const B64URL = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';
export function isAvatarBody(body: string): boolean {
  if (body.length === 0 || body.length % 4 === 1 || !/^[A-Za-z0-9_-]+$/.test(body)) return false;
  const last = B64URL.indexOf(body[body.length - 1]!);
  if (body.length % 4 === 2) return (last & 0x0f) === 0;
  if (body.length % 4 === 3) return (last & 0x03) === 0;
  return true;
}

/** The unpadded base64url of `bytes`: a type-9 body. */
export function base64url(bytes: Uint8Array): string {
  let out = '';
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i]! << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
    const chars = Math.min(4, Math.ceil(((bytes.length - i) * 8) / 6));
    for (let k = 0; k < chars; k++) out += B64URL[(n >> (18 - 6 * k)) & 0x3f];
  }
  return out;
}

function toArray(e: Envelope, kf: Uint8Array): CborValue {
  assertLen(e.msgId, 16, 'msg_id');
  if (e.threadId) assertLen(e.threadId, 16, 'thread_id');
  if (e.replyTo) assertLen(e.replyTo, 16, 'reply_to');
  return [
    e.v, e.msgId, e.type, e.threadId, e.replyTo, e.body,
    e.attachments.map(a => { assertLen(a.blobId, 32, 'blob_id'); assertLen(a.key, 32, 'key'); assertLen(a.nonce, 12, 'nonce');
      return [a.blobId, a.key, a.nonce, a.size, a.mime, a.w, a.h, a.thumb, a.name]; }),
    e.previews.map(p => [p.url, p.title, p.description, p.image]),
    kf,
  ];
}

export function encodeEnvelope(e: Envelope): Uint8Array {
  assertLen(e.kf, 32, 'k_f');
  return encode(toArray(e, e.kf));
}

export function decodeEnvelope(bytes: Uint8Array): Envelope {
  const a = decode(bytes);
  if (!Array.isArray(a) || a.length !== 9) throw new Error('envelope: expected a 9-element array');
  const [v, msgId, type, threadId, replyTo, body, attachments, previews, kf] = a as [number, Uint8Array, number, Uint8Array | null, Uint8Array | null, string, CborValue[], CborValue[], Uint8Array];
  if (v !== 1) throw new Error(`envelope: unsupported version ${v}`);
  if (!ENVELOPE_TYPES.has(type)) throw new Error(`envelope: unknown type ${type}`);
  assertLen(msgId, 16, 'msg_id'); assertLen(kf, 32, 'k_f');

  const bodyLen = utf8(body).length;
  if (type === EnvelopeType.Message) assertLimit(bodyLen <= MAX_BODY_BOT, 'body over 16000 bytes for type 0');
  if (type === EnvelopeType.Edit) assertLimit(bodyLen <= MAX_BODY_LONG, 'body over 4000 bytes for type 1');
  if (type === EnvelopeType.ReactionAdd || type === EnvelopeType.ReactionRemove) assertLimit(bodyLen <= MAX_BODY_REACTION_TOKEN, 'body over 68 bytes for type 3/4');
  // A delete, pin or unpin is contentless: any body there is unrenderable by a conforming client
  // and is a covert channel, so the limit is 0 and the envelope is rejected rather than trimmed.
  if (type === EnvelopeType.Delete || type === EnvelopeType.Pin || type === EnvelopeType.Unpin) assertLimit(bodyLen <= MAX_BODY_NONE, 'body on type 2/5/6');
  if (type === EnvelopeType.History) assertLimit(bodyLen <= MAX_BODY_HISTORY, 'body over 160 bytes for type 7');
  if (type === EnvelopeType.HistoryOptIn) assertLimit(bodyLen <= MAX_BODY_OPT_IN, 'body over 3 bytes for type 8');
  if (type === EnvelopeType.AvatarRecord) assertLimit(bodyLen <= MAX_BODY_AVATAR, 'body over 1024 bytes for type 9');
  assertLimit(attachments.length <= MAX_ATTACHMENTS, 'more than 10 attachments');
  assertLimit(previews.length <= MAX_PREVIEWS, 'more than 2 previews');

  const decodedAttachments = attachments.map(x => {
    if (!Array.isArray(x) || x.length !== 9) throw new Error('envelope: shape: an attachment is not a 9-element array');
    const [blobId, key, nonce, size, mime, w, h, thumb, name] = x as [Uint8Array, Uint8Array, Uint8Array, number, string, number | null, number | null, Uint8Array | null, string];
    assertLimit(utf8(mime).length <= MAX_MIME, 'mime over 255 bytes');
    if (thumb) assertLimit(thumb.length <= MAX_THUMB, 'thumb over 8192 bytes');
    assertLimit(utf8(name).length <= MAX_NAME, 'attachment name over 255 bytes');
    return { blobId, key, nonce, size, mime, w, h, thumb, name };
  });
  const decodedPreviews = previews.map(x => {
    const [url, title, description, image] = x as [string, string, string, Uint8Array | null];
    assertLimit(utf8(url).length <= MAX_URL, 'preview url over 2048 bytes');
    assertLimit(utf8(title).length <= MAX_TITLE, 'preview title over 256 bytes');
    assertLimit(utf8(description).length <= MAX_DESCRIPTION, 'preview description over 1024 bytes');
    if (image) assertLimit(image.length <= MAX_PREVIEW_IMAGE, 'preview image over 16384 bytes');
    return { url, title, description, image };
  });
  // Wire 10: a reaction body is a Unicode emoji of 1 to 32 bytes or one custom token of at most 68.
  // Which limit applies depends on its form, so this rule runs after every other limit and before
  // the type's shape.
  if (type === EnvelopeType.ReactionAdd || type === EnvelopeType.ReactionRemove) {
    const problem = reactionBodyProblem(body);
    assertLimit(problem !== 'limit', 'a reaction body over 32 bytes that is not one custom token');
    if (problem === 'shape') throw new Error('envelope: shape: a reaction body is an emoji or one custom token');
  }
  if (type >= EnvelopeType.Edit && type <= EnvelopeType.Unpin) {
    if (replyTo === null) throw new Error(`envelope: shape: type ${type} names its target in reply_to`);
    if (decodedAttachments.length > 0 || decodedPreviews.length > 0) throw new Error(`envelope: shape: type ${type} carries no attachments or previews`);
  }
  // Part C wave 4: a history envelope (7) names no message and carries 1..10 history parts; an
  // opt-in (8) names nothing, carries nothing and says "on" or "off".
  if (type === EnvelopeType.History) {
    if (replyTo !== null || threadId !== null) throw new Error('envelope: shape: type 7 names no message');
    if (decodedPreviews.length > 0) throw new Error('envelope: shape: type 7 carries no previews');
    if (decodedAttachments.length === 0) throw new Error('envelope: shape: type 7 carries at least one part');
    if (!decodedAttachments.every(a => a.mime === HISTORY_MIME && a.name === '' && a.w === null && a.h === null && a.thumb === null)) throw new Error('envelope: shape: a type 7 part is a history part');
    if (!isHistoryBody(body)) throw new Error('envelope: shape: type 7 body');
  }
  if (type === EnvelopeType.HistoryOptIn) {
    if (replyTo !== null || threadId !== null) throw new Error('envelope: shape: type 8 names nothing');
    if (decodedAttachments.length > 0 || decodedPreviews.length > 0) throw new Error('envelope: shape: type 8 carries no attachments or previews');
    if (body !== 'on' && body !== 'off') throw new Error('envelope: shape: type 8 body is on or off');
  }
  // Wire 9: an avatar record (9) names nothing, carries nothing, and its body is base64url.
  if (type === EnvelopeType.AvatarRecord) {
    if (replyTo !== null || threadId !== null) throw new Error('envelope: shape: type 9 names nothing');
    if (decodedAttachments.length > 0 || decodedPreviews.length > 0) throw new Error('envelope: shape: type 9 carries no attachments or previews');
    if (!isAvatarBody(body)) throw new Error('envelope: shape: type 9 body is unpadded base64url');
  }
  return {
    v: 1, msgId, type: type as EnvelopeType, threadId, replyTo, body,
    attachments: decodedAttachments,
    previews: decodedPreviews,
    kf,
  };
}

/** C = HMAC-SHA256(K_f, "dilla frank v1" || CBOR(envelope with k_f = empty bstr)) */
export async function frankingCommitment(e: Envelope): Promise<Uint8Array> {
  const blanked = encode(toArray(e, new Uint8Array(0)));
  return hmacSha256(e.kf, concat(FRANK_DOMAIN, blanked));
}

/** T = HMAC-SHA256(K_frank, "dilla frank tag v1" || group_id || epoch(8) || seq(8) || uploader_device || C || recv_ts(8)) */
export async function frankingTag(instanceKey: Uint8Array, groupId: Uint8Array, epoch: number, seq: number, uploaderDevice: Uint8Array, commitment: Uint8Array, recvTs: number): Promise<Uint8Array> {
  assertLen(groupId, 16, 'group_id'); assertLen(uploaderDevice, 16, 'uploader_device'); assertLen(commitment, 32, 'commitment');
  return hmacSha256(instanceKey, concat(TAG_DOMAIN, groupId, be64(epoch), be64(seq), uploaderDevice, commitment, be64(recvTs)));
}
