import { describe, it, expect } from 'vitest';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { encodeEnvelope, decodeEnvelope, frankingCommitment, frankingTag, senderAllows, EnvelopeType, HISTORY_MIME, base64url, isAvatarBody, isEmojiToken, reactionBodyProblem, MAX_BODY_REACTION_TOKEN, type Envelope } from './envelope.ts';
import { encode, decode, type CborValue } from './cbor.ts';
import { hex, fromHex } from './bytes.ts';
import { VECTORS_DIR } from './generate.ts';

const id = (n: number) => new Uint8Array(16).fill(n);
const sample: Envelope = {
  v: 1, msgId: id(1), type: EnvelopeType.Message, threadId: null, replyTo: id(2),
  body: 'On my way. Grab the wolf capes from the chest by the portal.',
  attachments: [{ blobId: new Uint8Array(32).fill(3), key: new Uint8Array(32).fill(4), nonce: new Uint8Array(12).fill(5), size: 2100000, mime: 'image/jpeg', w: 1600, h: 900, thumb: null, name: 'wolf-capes.jpg' }],
  previews: [],
  kf: new Uint8Array(32).fill(6),
};

/** Encodes a raw 9-element array as CBOR, bypassing envelope field validation, for malformed-input tests. */
function encodeRaw(elements: CborValue[]): Uint8Array {
  return encode(elements);
}

describe('envelope', () => {
  it('encodes as a fixed-position 9-element array', () => {
    const bytes = encodeEnvelope(sample);
    const arr = decode(bytes) as unknown[];
    expect(arr.length).toBe(9);
    expect(arr[0]).toBe(1);
    expect(hex(arr[1] as Uint8Array)).toBe(hex(id(1)));
    expect(arr[2]).toBe(0);
    expect(arr[3]).toBeNull();
    const atts = arr[6] as unknown[][];
    expect(atts[0]).toHaveLength(9);
    expect(atts[0]?.[8]).toBe('wolf-capes.jpg');
  });
  it('round-trips', () => {
    expect(decodeEnvelope(encodeEnvelope(sample))).toEqual(sample);
  });
  it('rejects the wrong element count', () => {
    expect(() => decodeEnvelope(fromHex('8801' + '50' + '00'.repeat(16)))).toThrow();
  });
  it('rejects an unknown type', () => {
    const raw = [1, id(1), 99, null, null, '', [], [], new Uint8Array(32)];
    expect(() => decodeEnvelope(encodeRaw(raw))).toThrow();
  });
  it('rejects a msg_id of the wrong length', () => {
    const raw = [1, new Uint8Array(15), 0, null, null, '', [], [], new Uint8Array(32)];
    expect(() => decodeEnvelope(encodeRaw(raw))).toThrow();
  });
  it('rejects a k_f of the wrong length', () => {
    const raw = [1, id(1), 0, null, null, '', [], [], new Uint8Array(31)];
    expect(() => decodeEnvelope(encodeRaw(raw))).toThrow();
  });
  it('rejects non-minimal CBOR', () => {
    // A minimal 9-element envelope array, but `v` is encoded as the 1-byte-follows form (0x18 0x01)
    // instead of the minimal single-byte form (0x01).
    const nonMinimal = fromHex('89' + '1801' + '50' + '01'.repeat(16) + '00' + 'f6' + 'f6' + '60' + '80' + '80' + '5820' + '00'.repeat(32));
    expect(() => decodeEnvelope(nonMinimal)).toThrow();
  });
  it('rejects trailing bytes', () => {
    const bytes = encodeEnvelope(sample);
    const withTrailer = new Uint8Array(bytes.length + 1);
    withTrailer.set(bytes);
    withTrailer[bytes.length] = 0x00;
    expect(() => decodeEnvelope(withTrailer)).toThrow();
  });
  // 04 § Envelope: a type 0 holds up to the Bot's 16 000 bytes (who may send more than 4 000 is
  // the sender rule, `senderAllows`); an edit stays at 4 000.
  it('takes a type-0 body of 16000 bytes and rejects one of 16001', () => {
    const atLimit: Envelope = { ...sample, body: 'a'.repeat(16000) };
    expect(decodeEnvelope(encodeEnvelope(atLimit)).body).toHaveLength(16000);
    const long: Envelope = { ...sample, body: 'a'.repeat(16001) };
    expect(() => decodeEnvelope(encodeEnvelope(long))).toThrow('limit exceeded');
  });
  it('rejects an edit body over 4000 bytes', () => {
    const edit: Envelope = { ...sample, type: EnvelopeType.Edit, attachments: [], body: 'a'.repeat(4001) };
    expect(() => decodeEnvelope(encodeEnvelope(edit))).toThrow('limit exceeded');
  });
  it('rejects a body over the 32-byte limit for type 3/4', () => {
    const reaction: Envelope = { ...sample, type: EnvelopeType.ReactionAdd, body: 'a'.repeat(33), attachments: [] };
    expect(() => decodeEnvelope(encodeEnvelope(reaction))).toThrow();
  });
  it('rejects any body on a tombstone, pin or unpin (type 2/5/6)', () => {
    // 04-envelope-and-franking.md: `body` is empty for type 2/5/6, limit 0. A body there means
    // nothing to a client and would be a covert channel inside an otherwise contentless envelope.
    for (const type of [EnvelopeType.Delete, EnvelopeType.Pin, EnvelopeType.Unpin] as const) {
      const tombstone: Envelope = { ...sample, type, body: 'x', attachments: [], previews: [] };
      expect(() => decodeEnvelope(encodeEnvelope(tombstone))).toThrow();
      // and the empty body those types do carry still decodes
      expect(() => decodeEnvelope(encodeEnvelope({ ...tombstone, body: '' }))).not.toThrow();
    }
  });
  it('rejects more than 10 attachments', () => {
    const a = sample.attachments[0];
    const many: Envelope = { ...sample, attachments: Array.from({ length: 11 }, () => a) };
    expect(() => decodeEnvelope(encodeEnvelope(many))).toThrow();
  });
  it('rejects more than 2 previews', () => {
    const p = { url: 'https://example.com', title: 't', description: 'd', image: null };
    const many: Envelope = { ...sample, attachments: [], previews: Array.from({ length: 3 }, () => p) };
    expect(() => decodeEnvelope(encodeEnvelope(many))).toThrow();
  });
  it('rejects a preview image over 16384 bytes', () => {
    const p = { url: 'https://example.com', title: 't', description: 'd', image: new Uint8Array(16385) };
    const withPreview: Envelope = { ...sample, attachments: [], previews: [p] };
    expect(() => decodeEnvelope(encodeEnvelope(withPreview))).toThrow();
  });
  it('rejects a thumb over 8192 bytes', () => {
    const a = { ...sample.attachments[0], thumb: new Uint8Array(8193) };
    const withThumb: Envelope = { ...sample, attachments: [a] };
    expect(() => decodeEnvelope(encodeEnvelope(withThumb))).toThrow();
  });
  it('commitment changes when the body changes and is independent of k_f placement', async () => {
    const c1 = await frankingCommitment(sample);
    const c2 = await frankingCommitment({ ...sample, body: sample.body + '!' });
    expect(c1.length).toBe(32);
    expect(hex(c1)).not.toBe(hex(c2));
    // the commitment is an HMAC under k_f of the envelope with k_f blanked: recomputable by a recipient
    const again = await frankingCommitment(sample);
    expect(hex(again)).toBe(hex(c1));
  });
  it('tag is 32 bytes and binds the sequence number', async () => {
    const key = new Uint8Array(32).fill(9);
    const c = await frankingCommitment(sample);
    const t1 = await frankingTag(key, id(7), 41, 4128, id(8), c, 1758659700);
    const t2 = await frankingTag(key, id(7), 41, 4129, id(8), c, 1758659700);
    expect(t1.length).toBe(32);
    expect(hex(t1)).not.toBe(hex(t2));
  });
  it('refuses a type 1-6 envelope without reply_to or with files (L-CORE-30)', () => {
    const bodies: Record<number, string> = { 1: 'fixed', 2: '', 3: '👍', 4: '👍', 5: '', 6: '' };
    for (const type of [1, 2, 3, 4, 5, 6] as const) {
      const fold: Envelope = { ...sample, type, body: bodies[type] ?? '', attachments: [], previews: [] };
      expect(decodeEnvelope(encodeEnvelope(fold)).type).toBe(type);
      expect(() => decodeEnvelope(encodeEnvelope({ ...fold, replyTo: null }))).toThrowError(/envelope: shape/);
      expect(() => decodeEnvelope(encodeEnvelope({ ...fold, attachments: sample.attachments }))).toThrowError(/envelope: shape/);
      expect(() => decodeEnvelope(encodeEnvelope({ ...fold, previews: [{ url: 'https://x', title: 't', description: 'd', image: null }] }))).toThrowError(/envelope: shape/);
    }
    expect(decodeEnvelope(encodeEnvelope({ ...sample, replyTo: null })).replyTo).toBeNull();
  });
  it('round trips a history envelope (7) and an opt-in (8) and refuses their wrong shapes (Part C wave 4)', () => {
    const part = { blobId: new Uint8Array(32), key: new Uint8Array(32), nonce: new Uint8Array(12), size: 1, mime: HISTORY_MIME, w: null, h: null, thumb: null, name: '' };
    const body = `v1 ${'0a'.repeat(16)} ${'0b'.repeat(16)} ${'0c'.repeat(16)} 2 40 17`;
    const history: Envelope = { ...sample, type: EnvelopeType.History, replyTo: null, body, attachments: [part], previews: [] };
    expect(decodeEnvelope(encodeEnvelope(history))).toEqual(history);
    const ten = { ...history, attachments: Array.from({ length: 10 }, () => part) };
    expect(decodeEnvelope(encodeEnvelope(ten)).attachments.length).toBe(10);
    expect(() => decodeEnvelope(encodeEnvelope({ ...history, attachments: Array.from({ length: 11 }, () => part) }))).toThrowError(/limit exceeded/);
    expect(() => decodeEnvelope(encodeEnvelope({ ...history, replyTo: id(2) }))).toThrowError(/envelope: shape/);
    expect(() => decodeEnvelope(encodeEnvelope({ ...history, threadId: id(2) }))).toThrowError(/envelope: shape/);
    expect(() => decodeEnvelope(encodeEnvelope({ ...history, attachments: [] }))).toThrowError(/envelope: shape/);
    expect(() => decodeEnvelope(encodeEnvelope({ ...history, attachments: [{ ...part, name: 'x' }] }))).toThrowError(/envelope: shape/);
    expect(() => decodeEnvelope(encodeEnvelope({ ...history, attachments: [{ ...part, mime: 'image/png' }] }))).toThrowError(/envelope: shape/);
    for (const bad of ['', body.replace('v1', 'v2'), body.replace(' 17', ' 0'), body.replace(' 2 40', ' 40 2'), body.replace(' 2 40', ' 02 40'), body.toUpperCase(), body + ' 9']) {
      expect(() => decodeEnvelope(encodeEnvelope({ ...history, body: bad }))).toThrowError(/envelope: shape/);
    }
    expect(() => decodeEnvelope(encodeEnvelope({ ...history, body: 'v'.repeat(161) }))).toThrowError(/limit exceeded/);
    for (const on of ['on', 'off']) {
      const optIn: Envelope = { ...sample, type: EnvelopeType.HistoryOptIn, replyTo: null, body: on, attachments: [], previews: [] };
      expect(decodeEnvelope(encodeEnvelope(optIn))).toEqual(optIn);
      expect(() => decodeEnvelope(encodeEnvelope({ ...optIn, replyTo: id(2) }))).toThrowError(/envelope: shape/);
      expect(() => decodeEnvelope(encodeEnvelope({ ...optIn, attachments: [part] }))).toThrowError(/envelope: shape/);
    }
    const optIn: Envelope = { ...sample, type: EnvelopeType.HistoryOptIn, replyTo: null, body: 'yes', attachments: [], previews: [] };
    expect(() => decodeEnvelope(encodeEnvelope(optIn))).toThrowError(/envelope: shape/);
    expect(() => decodeEnvelope(encodeEnvelope({ ...optIn, body: 'true' }))).toThrowError(/limit exceeded/);
  });
  it('round trips an avatar record (9) and refuses its wrong shapes (wire 9)', () => {
    const body = base64url(new Uint8Array([0x83, 0x01, 0x01, 0x83, 0x50, ...new Uint8Array(16).fill(1), 0x02, 0x50, ...new Uint8Array(16).fill(2)]));
    const avatar: Envelope = { ...sample, type: EnvelopeType.AvatarRecord, replyTo: null, body, attachments: [], previews: [] };
    expect(decodeEnvelope(encodeEnvelope(avatar))).toEqual(avatar);
    expect(decodeEnvelope(encodeEnvelope({ ...avatar, body: 'A'.repeat(1024) })).body).toHaveLength(1024);
    expect(() => decodeEnvelope(encodeEnvelope({ ...avatar, body: 'A'.repeat(1025) }))).toThrowError(/limit exceeded/);
    expect(() => decodeEnvelope(encodeEnvelope({ ...avatar, replyTo: id(2) }))).toThrowError(/envelope: shape/);
    expect(() => decodeEnvelope(encodeEnvelope({ ...avatar, threadId: id(2) }))).toThrowError(/envelope: shape/);
    expect(() => decodeEnvelope(encodeEnvelope({ ...avatar, attachments: sample.attachments }))).toThrowError(/envelope: shape/);
    for (const bad of ['', 'Zg==', 'a+b/', 'Zh', 'A', 'Zm9v\nYmFy']) {
      expect(isAvatarBody(bad), bad).toBe(false);
      expect(() => decodeEnvelope(encodeEnvelope({ ...avatar, body: bad }))).toThrowError(/envelope: shape/);
    }
    // base64url is RFC 4648 § 5 without padding.
    expect([base64url(new Uint8Array([0x66])), base64url(new Uint8Array([0x66, 0x6f])), base64url(new Uint8Array([0xfb, 0xff, 0xbf]))]).toEqual(['Zg', 'Zm8', '-_-_']);
    expect(senderAllows(EnvelopeType.AvatarRecord, 1024, 0)).toBe(true);
    expect(senderAllows(EnvelopeType.AvatarRecord, 1025, 1)).toBe(false);
  });
  it('takes a reaction body of one custom token up to 68 bytes, and refuses its wrong forms (wire 10)', () => {
    const hexId = '0123456789abcdef0123456789abcdef';
    const reaction: Envelope = { ...sample, type: EnvelopeType.ReactionAdd, replyTo: id(2), attachments: [], previews: [], body: '\u{1f44d}' };
    const at = (body: string) => decodeEnvelope(encodeEnvelope({ ...reaction, body }));
    const token68 = `<:${'n'.repeat(32)}:${hexId}>`;
    expect(new TextEncoder().encode(token68).length).toBe(MAX_BODY_REACTION_TOKEN);
    expect(at(token68).body).toBe(token68);
    expect(decodeEnvelope(encodeEnvelope({ ...reaction, type: EnvelopeType.ReactionRemove, body: token68 })).body).toBe(token68);
    expect(at('\u{1f44d}'.repeat(8)).body).toHaveLength(16);
    expect(() => at(`<:${'n'.repeat(33)}:${hexId}>`)).toThrowError(/limit exceeded/);
    expect(() => at('a'.repeat(69))).toThrowError(/limit exceeded/);
    expect(() => at('\u{1f44d}'.repeat(8) + 'a')).toThrowError(/limit exceeded/);
    expect(() => at('a'.repeat(40))).toThrowError(/limit exceeded/);
    for (const bad of ['<:x', `<:party:${hexId.toUpperCase()}>`, `<:p:${hexId}>`, `<:p\u00e4rty:${hexId}>`, `<: party:${hexId}>`, '']) {
      expect(() => at(bad), bad).toThrowError(/envelope: shape/);
    }
    expect([isEmojiToken(`<:party_blob:${hexId}>`), isEmojiToken(`<:party_blob:${hexId}> `), isEmojiToken(`<:party:0123>`)]).toEqual([true, false, false]);
    expect([reactionBodyProblem(token68), reactionBodyProblem('<:x'), reactionBodyProblem('a'.repeat(33))]).toEqual([null, 'shape', 'limit']);
    // A message carries a token inside its body freely: the rule is the reaction's.
    expect(decodeEnvelope(encodeEnvelope({ ...sample, body: '<:x' })).body).toBe('<:x');
    expect(senderAllows(EnvelopeType.ReactionAdd, 68, 0)).toBe(true);
    expect(senderAllows(EnvelopeType.ReactionRemove, 69, 1)).toBe(false);
  });
  it('refuses an attachment name over 255 bytes and keeps one at 255', () => {
    const at = (name: string): Envelope => ({ ...sample, attachments: [{ ...sample.attachments[0]!, name }] });
    expect(decodeEnvelope(encodeEnvelope(at('n'.repeat(255)))).attachments[0]?.name).toBe('n'.repeat(255));
    expect(() => decodeEnvelope(encodeEnvelope(at('n'.repeat(256))))).toThrowError(/limit exceeded/);
  });
  it('refuses an attachment of eight elements', () => {
    const raw = [1, id(1), 0, null, null, '', [[new Uint8Array(32), new Uint8Array(32), new Uint8Array(12), 1, 'image/png', null, null, null]], [], new Uint8Array(32)];
    expect(() => decodeEnvelope(encodeRaw(raw))).toThrowError(/envelope: shape/);
  });
});

/**
 * 04-envelope-and-franking.md: `vectors/envelope.json`'s `rejects` array is well-formed
 * deterministic CBOR that a conforming decoder must nevertheless refuse, each entry naming the
 * `error` code (from the "Error codes" list) it must be refused with. `vectors::run_rejects`
 * drives this same array through `Envelope::decode` on the Rust side; this drives it through
 * `decodeEnvelope` so the reference decoder exercises the committed vector too, rather than only
 * the ad hoc case above.
 */
describe('envelope rejects (protocol/vectors/envelope.json)', () => {
  type RejectCase = { name: string; error: string; cbor: string };
  const file = JSON.parse(readFileSync(join(VECTORS_DIR, 'envelope.json'), 'utf8')) as { rejects: RejectCase[] };

  // decodeEnvelope throws a plain `Error` with a human-readable message, not a tagged error code,
  // so this maps each protocol error code a reject vector can carry to a fragment of that
  // message. A case whose `error` is not in this table fails loudly (see below) instead of
  // silently passing on an unchecked `toThrow()`.
  const MESSAGE_FRAGMENT: Record<string, string> = {
    E_ENVELOPE_LIMIT: 'limit exceeded',
    E_ENVELOPE_SHAPE: 'envelope: shape',
  };

  // Thirteen until Part C wave 4 (Task 22) added a history envelope with a reply_to and an opt-in
  // that is neither on nor off; sixteen since Task 12 added a message body one byte over 16000;
  // nineteen since wire 9 added three avatar records (a reply_to, a padded body, 1025 bytes);
  // twenty-three since wire 10 added four reaction bodies (69 bytes, upper-case hex, a one-byte
  // name, empty).
  it('drives the twenty-three reject cases', () => {
    expect(file.rejects).toHaveLength(23);
  });

  for (const c of file.rejects) {
    it(`rejects "${c.name}" with ${c.error}`, () => {
      const fragment = MESSAGE_FRAGMENT[c.error];
      expect(fragment, `no decodeEnvelope message fragment mapped for ${c.error} — add one to MESSAGE_FRAGMENT`).toBeDefined();
      expect(() => decodeEnvelope(fromHex(c.cbor))).toThrowError(new RegExp(fragment));
    });
  }
});

/**
 * 04 § Envelope, the sender rule: `vectors/envelope.json`'s `sender_limits` rows,
 * `[sender_kind, type, body_len, accepted]`, answered by the reference `senderAllows`. The Rust
 * core runs the same rows (`vectors::run_envelope`), and so does the Go server
 * (`TestTheSenderLimitVectorsHold`).
 */
describe('envelope sender limits (protocol/vectors/envelope.json)', () => {
  const file = JSON.parse(readFileSync(join(VECTORS_DIR, 'envelope.json'), 'utf8')) as { sender_limits: [number, number, number, number][] };
  it('carries the five rows', () => {
    expect(file.sender_limits).toHaveLength(5);
  });
  for (const [kind, type, len, accepted] of file.sender_limits) {
    it(`kind ${kind} type ${type} ${len} bytes is ${accepted ? 'accepted' : 'refused'}`, () => {
      expect(senderAllows(type as EnvelopeType, len, kind)).toBe(accepted === 1);
    });
  }
});
