//! Part C wave 3: the device-signed archive chunks and manifest (protocol/06 § Archive).
//!
//! A chunk carries decrypted envelopes of rows this device holds live (provenance 0) or received as
//! shared history (provenance 2), signed by this device's DSK, padded to a bucket and sealed under
//! K_backup. The manifest lists every chunk of the account; it is signed by its writer's DSK and
//! opens only when its writer is listed and unrevoked in the newest own device list this device
//! accepted, and only above the version this device holds (`archive_manifest`, the floor). No MLS
//! state or epoch secret is ever archived. Envelopes, K_backup and the DSK never reach an error, a
//! log or a `Debug` rendering.

use super::account_kind::{AWAITING_RESTORED, StoredBody};
use super::account_record::pad_for;
use super::error::{
    E_CORE_INPUT, E_CORE_LIMIT, E_CORE_MLS, E_CORE_ROLLBACK, E_CORE_STATE, E_CORE_STORAGE,
    E_CORE_WRITER_REVOKED,
};
use super::identity::{
    IdentityRecord, Unsealed, decode_phase, load_phase, malformed, open_sealed, ready, seal,
};
use super::messages::{STATUS_DELETED, STATUS_OK, StoredMessage, insert_message, refold_insert};
use super::unlinked::shown_target;
use super::{ClientCore, ClientError, schema};
use crate::cbor::{CborError, Decoder, Encoder, decode_strict};
use crate::envelope::{Envelope, EnvelopeType};
use crate::identity::{DeviceList, sha256};
use crate::ids::{DeviceId, MsgId};
use crate::mls::{DillaProvider, StorageError, UnitScope};
use ed25519_dalek::{Signature, VerifyingKey};
use openmls_basic_credential::SignatureKeyPair;
use openmls_traits::signatures::Signer;
use zeroize::Zeroizing;

/// The chunk signature's domain and the chunk aad's prefix.
const CHUNK_DOMAIN: &[u8; 16] = b"dilla archive v2";
/// The manifest signature's domain and the manifest's aad.
const MANIFEST_DOMAIN: &[u8; 17] = b"dilla manifest v2";
/// The plaintext sizes a chunk pads to: 64 KiB, 256 KiB, 1 MiB and 4 MiB.
const BUCKETS: [usize; 4] = [64 << 10, 256 << 10, 1 << 20, 4 << 20];
/// The plaintext sizes a sealed chunk pads to (`BUCKETS`), for a client that checks what it uploads.
pub const CHUNK_BUCKETS: &[usize] = &BUCKETS;
/// The largest stored manifest: the kind-3 body cap of `09` § Backups.
const MAX_MANIFEST_STORED: usize = (1 << 20) + 64;
/// The most a chunk plaintext holds besides its entries and its pad's content: the array head, v,
/// the device id, a 9-byte chunk_seq, the entries' and the pad's 5-byte heads, and the signature.
const CHUNK_FRAME: usize = 1 + 1 + 17 + 9 + 5 + 5 + 66;

/// `app_meta`: the manifest this device holds, `[version, chunks]`: the newest one it accepted or
/// whose upload it confirmed. Its version is the manifest floor: one at or below it never opens.
const HELD: &str = "archive_manifest";
/// How far past the held version a restage may write: one rollback episode, as wave 2's bound
/// (ruling R34).
const RESTAGE_EPISODE: u64 = 1024;
/// `app_meta`: the manifest waiting for upload, `[version, stored, chunks]`; a seal, a restage or
/// a revocation wrote it.
const STAGED: &str = "archive_manifest_staged";
/// `app_meta`: the next chunk_seq, a CBOR uint; absent before the first chunk (1).
const NEXT_SEQ: &str = "archive_next_seq";
/// `app_meta`: the last chunk built and not yet confirmed, `[chunk_seq, [[group_id, seq]…]]`.
const PENDING: &str = "archive_pending";
/// The client's restore marker (`archive_restore_marker`).
const RESTORE_MARKER: &str = "archive_restore_marker";
/// The largest restore marker kept (chunk references, 56 bytes each and some framing).
pub const MAX_RESTORE_MARKER: usize = 8 << 20;
/// `app_meta`: present once a restored row was stored, so a list ingest looks for restored rows to
/// retract only in a store that holds some (`trust::retract_refused_restored`).
pub(super) const RESTORED: &str = "archive_restored";
/// The largest stored chunk: the 4 MiB bucket, its GCM tag and the stored object's frame.
const MAX_CHUNK_STORED: usize = BUCKETS[3] + 64;

/// `[device_id, chunk_seq, blob_id]` of a manifest.
type ChunkRef = ([u8; 16], u64, [u8; 32]);
/// A staged manifest: `(version, stored, chunks)`.
type Staged = (u64, Vec<u8>, Vec<ChunkRef>);

fn input(detail: &'static str) -> ClientError {
    ClientError::new(E_CORE_INPUT, detail)
}

/// SQLite stores a signed 64-bit integer: a larger value is refused rather than wrapped.
fn fits(v: u64) -> bool {
    i64::try_from(v).is_ok()
}

fn bad(expected: &'static str) -> CborError {
    CborError::TypeMismatch {
        expected,
        offset: 0,
    }
}

/// A manifest's chunk list: strictly ascending by `(device_id, chunk_seq)`, each `chunk_seq`
/// positive and in range, so two lists compare entry by entry.
fn decode_chunks(d: &mut Decoder<'_>) -> Result<Vec<ChunkRef>, CborError> {
    let n = d.array_len()?;
    let mut out: Vec<ChunkRef> = Vec::with_capacity(n.min(1 << 14));
    for _ in 0..n {
        d.array(3)?;
        let entry: ChunkRef = (d.bytes_exact()?, d.uint()?, d.bytes_exact()?);
        if entry.1 == 0 || !fits(entry.1) {
            return Err(bad("chunk_seq in 1..=i64::MAX"));
        }
        if out.last().is_some_and(|l| (l.0, l.1) >= (entry.0, entry.1)) {
            return Err(bad("chunks in ascending order"));
        }
        out.push(entry);
    }
    Ok(out)
}

fn encode_chunks(e: &mut Encoder, list: &[ChunkRef]) {
    e.array(list.len());
    for (device, seq, blob) in list {
        e.array(3).bytes(device).uint(*seq).bytes(blob);
    }
}

fn chunks_bytes(list: &[ChunkRef]) -> Vec<u8> {
    let mut e = Encoder::new();
    encode_chunks(&mut e, list);
    e.into_vec()
}

/// `"dilla manifest v2" || CBOR([v, user_id, version, chunks, writer_device])`.
fn manifest_signed(user: &[u8; 16], version: u64, list: &[ChunkRef], writer: &[u8; 16]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(5).uint(2).bytes(user).uint(version);
    encode_chunks(&mut e, list);
    e.bytes(writer);
    let mut m = MANIFEST_DOMAIN.to_vec();
    m.extend_from_slice(e.as_slice());
    m
}

fn sign(signer: Option<&SignatureKeyPair>, message: &[u8]) -> Result<Vec<u8>, ClientError> {
    let signer =
        signer.ok_or_else(|| ClientError::new(E_CORE_STATE, "the device key is not loaded"))?;
    let sig = signer
        .sign(message)
        .map_err(|_| ClientError::new(E_CORE_MLS, "sign: failure"))?;
    if sig.len() != 64 {
        return Err(ClientError::new(E_CORE_MLS, "sign: failure"));
    }
    Ok(sig)
}

/// Signs and seals a manifest written by this device.
fn seal_manifest(
    provider: &DillaProvider,
    key: &[u8; 32],
    signer: Option<&SignatureKeyPair>,
    rec: &IdentityRecord,
    version: u64,
    list: &[ChunkRef],
) -> Result<Vec<u8>, ClientError> {
    let sig = sign(
        signer,
        &manifest_signed(&rec.user_id, version, list, &rec.device_id),
    )?;
    let mut e = Encoder::new();
    e.array(6).uint(2).bytes(&rec.user_id).uint(version);
    encode_chunks(&mut e, list);
    e.bytes(&rec.device_id).bytes(&sig);
    let stored = seal(provider, key, MANIFEST_DOMAIN, e.as_slice())?;
    if stored.len() > MAX_MANIFEST_STORED {
        return Err(ClientError::new(
            E_CORE_LIMIT,
            "the manifest does not fit the instance's cap",
        ));
    }
    Ok(stored)
}

/// Seals `list` at `version` as this device's manifest and stages it for upload, replacing any
/// staged copy: `[version, stored, chunks]`. Returns `stored`.
fn stage(
    u: &UnitScope<'_>,
    provider: &DillaProvider,
    signer: Option<&SignatureKeyPair>,
    key: &[u8; 32],
    rec: &IdentityRecord,
    version: u64,
    list: &[ChunkRef],
) -> Result<Vec<u8>, ClientError> {
    let stored = seal_manifest(provider, key, signer, rec, version, list)?;
    let mut e = Encoder::with_capacity(stored.len() * 2 + 32);
    e.array(3).uint(version).bytes(&stored);
    encode_chunks(&mut e, list);
    u.with_conn(|c| schema::meta_put(c, STAGED, e.as_slice()))?;
    Ok(stored)
}

pub(super) fn ready_record(u: &UnitScope<'_>) -> Result<IdentityRecord, ClientError> {
    let (identity, signup, enrol) = u.with_conn(load_phase)?;
    ready(decode_phase(identity, signup, enrol)?)
}

fn meta_uint(c: &rusqlite::Connection, key: &'static str) -> Result<Option<u64>, ClientError> {
    match schema::meta_get(c, key)? {
        None => Ok(None),
        Some(raw) => decode_strict(&raw, |d| d.uint())
            .map(Some)
            .map_err(|_| malformed(key)),
    }
}

/// The held record as read: absent, decoded, or a definite decode failure. A storage fault reading
/// it is the outer error, never a decode failure.
enum HeldRead {
    Absent,
    Held(u64, Vec<ChunkRef>),
    Malformed,
}

fn read_held(c: &rusqlite::Connection) -> Result<HeldRead, StorageError> {
    let Some(raw) = schema::meta_get(c, HELD)? else {
        return Ok(HeldRead::Absent);
    };
    Ok(decode_strict(&raw, |d| {
        d.array(2)?;
        Ok((d.uint()?, decode_chunks(d)?))
    })
    .map_or(HeldRead::Malformed, |(v, l)| HeldRead::Held(v, l)))
}

/// The held manifest, `(version, chunks)`.
fn held(c: &rusqlite::Connection) -> Result<Option<(u64, Vec<ChunkRef>)>, ClientError> {
    match read_held(c)? {
        HeldRead::Absent => Ok(None),
        HeldRead::Held(v, l) => Ok(Some((v, l))),
        HeldRead::Malformed => Err(malformed(HELD)),
    }
}

fn put_held(c: &rusqlite::Connection, version: u64, list: &[ChunkRef]) -> Result<(), StorageError> {
    let mut e = Encoder::new();
    e.array(2).uint(version);
    encode_chunks(&mut e, list);
    schema::meta_put(c, HELD, e.as_slice())
}

/// The staged manifest, `(version, stored, chunks)`.
fn staged(c: &rusqlite::Connection) -> Result<Option<Staged>, ClientError> {
    let Some(raw) = schema::meta_get(c, STAGED)? else {
        return Ok(None);
    };
    decode_strict(&raw, |d| {
        d.array(3)?;
        Ok((d.uint()?, d.bytes()?.to_vec(), decode_chunks(d)?))
    })
    .map(Some)
    .map_err(|_| malformed(STAGED))
}

/// Whether `sig` over `signed` verifies under the DSK that the newest own device list this device
/// accepted lists for `writer`: `None` when the writer is not listed or the signature does not
/// verify, else whether that entry is revoked. A revocation only sets an entry's `revoked_at`
/// (`device_list_revoke`), so this list keeps the key of every device it ever listed: a chunk a
/// since-revoked device wrote still verifies.
fn signed_by_listed(
    rec: &IdentityRecord,
    writer: &[u8; 16],
    signed: &[u8],
    sig: &[u8; 64],
) -> Result<Option<bool>, ClientError> {
    let accepted = DeviceList::decode(&rec.device_list).map_err(|_| malformed(schema::IDENTITY))?;
    Ok(accepted
        .lookup(&DeviceId::from_bytes(*writer))
        .filter(|entry| {
            VerifyingKey::from_bytes(&entry.dsk_pub)
                .is_ok_and(|k| k.verify_strict(signed, &Signature::from_bytes(sig)).is_ok())
        })
        .map(|entry| entry.revoked_at.is_some()))
}

/// The in-unit writer check of a manifest: its writer is listed in the newest own device list this
/// device accepted and the signature verifies under that entry's DSK (else `E_CORE_INPUT`), and the
/// entry is not revoked (else `E_CORE_WRITER_REVOKED`).
fn check_writer(
    rec: &IdentityRecord,
    writer: &[u8; 16],
    signed: &[u8],
    sig: &[u8; 64],
) -> Result<(), ClientError> {
    let revoked = signed_by_listed(rec, writer, signed, sig)?.ok_or_else(|| {
        input("the manifest writer is not a listed device, or its signature does not verify")
    })?;
    // Only a manifest its revoked writer really signed is told apart.
    if revoked {
        return Err(ClientError::new(
            E_CORE_WRITER_REVOKED,
            "the manifest writer is a revoked device",
        ));
    }
    Ok(())
}

/// A revocation with the recovery key rewrites the held manifest in its own unit (spec decision
/// 10, the vouching rule): the held chunk list, the revoked device's chunks included, resealed at
/// the held version + 1 and signed by this device, staged for upload (`archive_manifest_staged`).
/// With no manifest held, nothing is staged.
///
/// Removing a device never fails because of archive staging (ruling R48), and rollback protection
/// is never lowered by accident: a held record that definitely does not decode is dropped (the
/// next manifest this device opens is held again); a held version with no successor, or a rewrite
/// past the instance's cap (`E_CORE_LIMIT`), keeps the record and stages nothing. A storage fault
/// reading the record fails the revocation and deletes nothing.
pub(super) fn restage_on_revoke(
    u: &UnitScope<'_>,
    provider: &DillaProvider,
    signer: Option<&SignatureKeyPair>,
    key: &[u8; 32],
    rec: &IdentityRecord,
) -> Result<(), ClientError> {
    let (version, list) = match u.with_conn(read_held)? {
        HeldRead::Absent => return Ok(()),
        HeldRead::Malformed => {
            u.with_conn(|c| schema::meta_del(c, HELD))?;
            return Ok(());
        }
        HeldRead::Held(version, list) => (version, list),
    };
    let Some(next) = version.checked_add(1).filter(|v| fits(*v)) else {
        return Ok(());
    };
    match stage(u, provider, signer, key, rec, next, &list) {
        Err(e) if e.code == E_CORE_LIMIT => Ok(()),
        other => other.map(drop),
    }
}

/// One archive entry of a stored row:
/// `[group_id, channel_id, epoch, seq, sender_user, sender_device, recv_ts, envelope, provenance,
/// shared_by]`, with the row's `(group_id, seq)`.
struct Row {
    group_id: [u8; 16],
    seq: u64,
    /// A deletion entry (its envelope null), else content.
    deletion: bool,
    /// The row's stored provenance when it was taken (a restored row's 1 included).
    stored_provenance: u64,
    entry: Zeroizing<Vec<u8>>,
}

/// The fields of one entry of the `protocol/06` § Archive layout, which the history bundle
/// (`history.rs`, protocol/06 § History bundle) carries too.
pub(super) struct EntryFields<'a> {
    pub group_id: &'a [u8; 16],
    pub channel_id: &'a [u8; 16],
    pub epoch: u64,
    pub seq: u64,
    pub sender_user: Option<&'a [u8; 16]>,
    pub sender_device: &'a [u8; 16],
    pub recv_ts: u64,
    /// The envelope, or `None` on a deletion entry (the archive's alone).
    pub envelope: Option<&'a [u8]>,
    pub provenance: u64,
    pub shared_by: Option<&'a [u8; 16]>,
}

/// `[group_id, channel_id, epoch, seq, sender_user, sender_device, recv_ts, envelope, provenance,
/// shared_by]`: the one entry encoder of the archive chunk and the history bundle.
pub(super) fn encode_entry(f: &EntryFields<'_>) -> Zeroizing<Vec<u8>> {
    let mut e = Encoder::with_capacity(f.envelope.map_or(0, <[u8]>::len) + 128);
    e.array(10)
        .bytes(f.group_id)
        .bytes(f.channel_id)
        .uint(f.epoch)
        .uint(f.seq)
        .opt_bytes(f.sender_user.map(<[u8; 16]>::as_slice))
        .bytes(f.sender_device)
        .uint(f.recv_ts)
        .opt_bytes(f.envelope)
        .uint(f.provenance)
        .opt_bytes(f.shared_by.map(<[u8; 16]>::as_slice));
    Zeroizing::new(e.into_vec())
}

pub(super) fn blob16(v: Option<Vec<u8>>) -> Result<Option<[u8; 16]>, ()> {
    v.map(|b| <[u8; 16]>::try_from(b.as_slice()).map_err(|_| ()))
        .transpose()
}

/// Whether a content row waits for its message: an edit (type 1) without `unlinked::shown_target`.
fn waits(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    seq: u64,
    kind: i64,
    sender: &[u8; 16],
    reply_to: Option<&[u8; 16]>,
) -> Result<bool, StorageError> {
    if kind != i64::from(EnvelopeType::Edit.as_u8()) {
        return Ok(false);
    }
    let Some(target) = reply_to else {
        return Ok(true);
    };
    Ok(shown_target(c, group, seq, sender, target)?.is_none())
}

/// The un-archived rows, in `(group_id, seq)` order, as many as fit `limit` bytes of plaintext (at
/// least one, which must fit the largest bucket): the shown live and shared rows as content
/// entries, and the deleted rows (status 2, any provenance) as deletion entries, whose envelope
/// is null (ruling R55). A deletion entry keeps the row's sender fields as stored (its
/// `sender_user` may be null) and its original provenance: a restored row's (1) was live in the
/// archive, so it goes as 0. A history envelope or opt-in (types 7 and 8, Part C wave 4) is never
/// a content entry: the one carries a bundle key for another device that expires in 30 days, the
/// other an opt-in only its live copy may stand for (`history_opt_ins`). An edit whose message is
/// not shown here is passed over and stays un-archived (`waits`): the message may have been
/// removed, or may still come.
fn take_rows(c: &rusqlite::Connection, limit: usize) -> Result<Vec<Row>, ClientError> {
    let mut stmt = c
        .prepare(
            "SELECT m.group_id, g.target_id, m.epoch, m.seq, m.sender_user, m.sender_device, \
             m.recv_ts, m.envelope, m.provenance, m.shared_by, m.provenance, m.type, m.reply_to \
             FROM app_messages m JOIN app_groups g ON g.group_id = m.group_id \
             WHERE m.archived = 0 AND m.status = 0 AND m.envelope IS NOT NULL \
             AND m.provenance IN (0, 2) AND m.sender_user IS NOT NULL AND m.type NOT IN (7, 8) \
             UNION ALL \
             SELECT m.group_id, g.target_id, m.epoch, m.seq, m.sender_user, m.sender_device, \
             m.recv_ts, NULL, CASE m.provenance WHEN 2 THEN 2 ELSE 0 END, \
             CASE m.provenance WHEN 2 THEN m.shared_by END, m.provenance, NULL, NULL \
             FROM app_messages m JOIN app_groups g ON g.group_id = m.group_id \
             WHERE m.archived = 0 AND m.status = 2 \
             ORDER BY 1, 4",
        )
        .map_err(StorageError::from)?;
    let mut rows = stmt.query([]).map_err(StorageError::from)?;
    let mut out = Vec::new();
    let mut used = CHUNK_FRAME;
    let broken = || ClientError::new(E_CORE_STORAGE, "app_messages is malformed");
    while let Some(r) = rows.next().map_err(StorageError::from)? {
        let get = |i: usize| -> Result<Option<Vec<u8>>, ClientError> {
            r.get::<_, Option<Vec<u8>>>(i)
                .map_err(|e| StorageError::from(e).into())
        };
        let int = |i: usize| -> Result<u64, ClientError> {
            let v: i64 = r.get(i).map_err(StorageError::from)?;
            u64::try_from(v).map_err(|_| broken())
        };
        let group_id = blob16(get(0)?).map_err(|_| broken())?.ok_or_else(broken)?;
        let channel_id = blob16(get(1)?).map_err(|_| broken())?.ok_or_else(broken)?;
        let sender_user = blob16(get(4)?).map_err(|_| broken())?;
        let sender_device = blob16(get(5)?).map_err(|_| broken())?.ok_or_else(broken)?;
        // Null only on a deletion entry: the content arm requires both.
        let envelope = get(7)?.map(Zeroizing::new);
        let shared_by = blob16(get(9)?).map_err(|_| broken())?;
        let (epoch, seq, recv_ts, provenance) = (int(2)?, int(3)?, int(6)?, int(8)?);
        if (provenance == 2) != shared_by.is_some() {
            return Err(broken());
        }
        if envelope.is_some() {
            let kind: i64 = r.get(11).map_err(StorageError::from)?;
            let reply_to = blob16(get(12)?).map_err(|_| broken())?;
            let sender = sender_user.as_ref().ok_or_else(broken)?;
            if waits(c, &group_id, seq, kind, sender, reply_to.as_ref())? {
                continue;
            }
        }
        let entry = encode_entry(&EntryFields {
            group_id: &group_id,
            channel_id: &channel_id,
            epoch,
            seq,
            sender_user: sender_user.as_ref(),
            sender_device: &sender_device,
            recv_ts,
            envelope: envelope.as_ref().map(|v| v.as_slice()),
            provenance,
            shared_by: shared_by.as_ref(),
        });
        // A first entry past a small budget still goes, alone.
        if used + entry.len() > limit && !out.is_empty() {
            break;
        }
        if CHUNK_FRAME + entry.len() > BUCKETS[3] {
            return Err(ClientError::new(
                E_CORE_LIMIT,
                "a message does not fit the largest archive chunk",
            ));
        }
        used += entry.len();
        out.push(Row {
            group_id,
            seq,
            deletion: envelope.is_none(),
            stored_provenance: int(10)?,
            entry,
        });
    }
    Ok(out)
}

/// The seqs that `take_rows` takes as content, with no limit.
#[cfg(test)]
pub(super) fn content_seqs(c: &rusqlite::Connection) -> Vec<u64> {
    let rows = take_rows(c, usize::MAX).expect("take_rows");
    rows.iter().filter(|r| !r.deletion).map(|r| r.seq).collect()
}

/// The chunk plaintext `[v = 2, device_id, chunk_seq, entries, pad, sig]`, padded to the smallest
/// bucket it fills exactly, and signed over `"dilla archive v2" || CBOR([v, device_id, chunk_seq,
/// entries, pad])`. `None` when no bucket has an exact pad for these entries.
fn chunk_plaintext(
    signer: Option<&SignatureKeyPair>,
    device: &[u8; 16],
    chunk_seq: u64,
    rows: &[Row],
) -> Result<Option<Zeroizing<Vec<u8>>>, ClientError> {
    let total: usize = rows.iter().map(|r| r.entry.len()).sum();
    let mut entries = Encoder::with_capacity(total + 9);
    entries.array(rows.len());
    for r in rows {
        entries.raw(&r.entry);
    }
    let entries = Zeroizing::new(entries.into_vec());
    let encode = |pad: usize, sig: &[u8]| {
        let mut e = Encoder::with_capacity(entries.len() + pad + 112);
        e.array(6)
            .uint(2)
            .bytes(device)
            .uint(chunk_seq)
            .raw(&entries)
            .bytes(&vec![0; pad])
            .bytes(sig);
        Zeroizing::new(e.into_vec())
    };
    // Everything but the pad element: the plaintext with an empty pad, less its 1-byte head.
    let rest = encode(0, &[0; 64]).len() - 1;
    let Some(pad) = BUCKETS.iter().find_map(|b| pad_for(rest, *b)) else {
        return Ok(None);
    };
    let mut signed = Encoder::with_capacity(entries.len() + pad + 48);
    signed
        .array(5)
        .uint(2)
        .bytes(device)
        .uint(chunk_seq)
        .raw(&entries)
        .bytes(&vec![0; pad]);
    let mut message = Zeroizing::new(Vec::with_capacity(
        CHUNK_DOMAIN.len() + signed.as_slice().len(),
    ));
    message.extend_from_slice(CHUNK_DOMAIN);
    message.extend_from_slice(signed.as_slice());
    drop(signed);
    let sig = sign(signer, &message)?;
    let plaintext = encode(pad, &sig);
    debug_assert!(BUCKETS.contains(&plaintext.len()));
    Ok(Some(plaintext))
}

/// The length of a CBOR head carrying `n` (a uint, or a byte string's length).
fn uint_len(n: u64) -> u64 {
    match n {
        0..=23 => 1,
        24..=0xff => 2,
        0x100..=0xffff => 3,
        0x1_0000..=0xffff_ffff => 5,
        _ => 9,
    }
}

/// `"dilla archive v2" || device_id || chunk_seq (8 bytes, big-endian)`.
fn chunk_aad(device: &[u8; 16], chunk_seq: u64) -> [u8; 40] {
    let mut a = [0u8; 40];
    a[..16].copy_from_slice(CHUNK_DOMAIN);
    a[16..32].copy_from_slice(device);
    a[32..].copy_from_slice(&chunk_seq.to_be_bytes());
    a
}

/// One entry of an opened chunk or history bundle (`history.rs`), its envelope borrowed from the
/// plaintext.
pub(super) struct Entry<'a> {
    pub group_id: [u8; 16],
    pub channel_id: [u8; 16],
    pub epoch: u64,
    pub seq: u64,
    /// Null only on a deletion entry, whose row may never have named its user.
    pub sender_user: Option<[u8; 16]>,
    pub sender_device: [u8; 16],
    pub recv_ts: u64,
    /// The envelope, or `None` on a deletion entry (ruling R55).
    pub envelope: Option<&'a [u8]>,
    /// 0 live or 2 shared, as the writer held it.
    pub provenance: u8,
    pub shared_by: Option<[u8; 16]>,
}

/// The strict inverse of one `take_rows` entry. Provenance and `shared_by` agree: 0 with null, 2
/// with a 16-byte sharer; any other provenance (1 is never archived) is refused. A null envelope
/// is accepted only as a deletion entry, and only a deletion entry may carry a null `sender_user`.
pub(super) fn decode_entry<'a>(d: &mut Decoder<'a>) -> Result<Entry<'a>, CborError> {
    d.array(10)?;
    let (group_id, channel_id) = (d.bytes_exact()?, d.bytes_exact()?);
    let (epoch, seq) = (d.uint()?, d.uint()?);
    let (sender_user, sender_device) = (d.opt_bytes_exact()?, d.bytes_exact()?);
    let recv_ts = d.uint()?;
    let envelope = d.opt_bytes()?;
    let provenance = d.uint()?;
    let shared_by = d.opt_bytes_exact()?;
    if seq == 0 || !fits(seq) || !fits(epoch) || !fits(recv_ts) {
        return Err(bad("seq, epoch and recv_ts in range"));
    }
    if envelope.is_some() && sender_user.is_none() {
        return Err(bad("a content entry names its sender"));
    }
    let provenance = match (provenance, shared_by) {
        (0, None) => 0,
        (2, Some(_)) => 2,
        _ => return Err(bad("provenance 0 with no sharer, or 2 with one")),
    };
    Ok(Entry {
        group_id,
        channel_id,
        epoch,
        seq,
        sender_user,
        sender_device,
        recv_ts,
        envelope,
        provenance,
        shared_by,
    })
}

/// A row held at an entry's `(group_id, seq)`: `(provenance, status, envelope, sender_user,
/// sender_device, epoch)`.
type HeldCopy = (i64, i64, Option<Vec<u8>>, Option<[u8; 16]>, [u8; 16], i64);

/// An opened chunk: its entries, its signature and the message that signature covers.
type Opened<'a> = (Vec<Entry<'a>>, [u8; 64], Zeroizing<Vec<u8>>);

/// The strict inverse of `chunk_plaintext` for the listed chunk `(device, chunk_seq)`: a bucket's
/// length, `v = 2`, the listed device and seq, entries strictly ascending by `(group_id, seq)`, an
/// all-zero pad and a 64-byte signature with nothing after it. The signed message is the
/// plaintext up to the signature under a 5-element head, after the domain.
fn decode_chunk<'a>(
    plain: &'a [u8],
    device: &[u8; 16],
    chunk_seq: u64,
) -> Result<Opened<'a>, CborError> {
    // The writer's 6-element head is one byte; the signed array's is 0x85.
    if !BUCKETS.contains(&plain.len()) || plain.first() != Some(&0x86) {
        return Err(bad("a chunk plaintext"));
    }
    let mut d = Decoder::new(plain);
    d.array(6)?;
    if d.uint()? != 2 {
        return Err(bad("v = 2"));
    }
    if d.bytes_exact::<16>()? != *device || d.uint()? != chunk_seq {
        return Err(bad("the listed device and chunk_seq"));
    }
    let n = d.array_len()?;
    let mut entries: Vec<Entry<'a>> = Vec::with_capacity(n.min(1 << 14));
    for _ in 0..n {
        let entry = decode_entry(&mut d)?;
        if entries
            .last()
            .is_some_and(|l| (l.group_id, l.seq) >= (entry.group_id, entry.seq))
        {
            return Err(bad("entries in ascending order"));
        }
        entries.push(entry);
    }
    if d.bytes()?.iter().any(|b| *b != 0) {
        return Err(bad("a zero pad"));
    }
    let signed_end = d.position();
    let sig = d.bytes_exact::<64>()?;
    d.finish()?;
    let mut message = Zeroizing::new(Vec::with_capacity(CHUNK_DOMAIN.len() + signed_end));
    message.extend_from_slice(CHUNK_DOMAIN);
    message.push(0x85);
    message.extend_from_slice(&plain[1..signed_end]);
    Ok((entries, sig, message))
}

/// The channels of the entries that wait for a group, each with the newest `recv_ts` among them.
type Waiting = std::collections::BTreeMap<[u8; 16], u64>;

/// `[imported, skipped, unheld_group, gap, waiting]`: the gap `[device_id, chunk_seq]`, or null; `waiting`
/// `[[channel_id, newest recv_ts]…]`, one per channel of the entries counted in `unheld_group` (protocol/06 § Restore,
/// "Importing a chunk"; local only, never sent).
fn import_outcome(counts: [u64; 3], gap: Option<(&[u8; 16], u64)>, waiting: &Waiting) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(5).uint(counts[0]).uint(counts[1]).uint(counts[2]);
    match gap {
        Some((device, seq)) => e.array(2).bytes(device).uint(seq),
        None => e.null(),
    };
    e.array(waiting.len());
    for (channel, newest) in waiting {
        e.array(2).bytes(channel).uint(*newest);
    }
    e.into_vec()
}

/// Stores the entries of one verified chunk under the rank rule (live 0 beats archive 1, which
/// beats shared 2, for one `(group_id, seq)`; an equal or lower rank never replaces), then retracts
/// the restored rows of senders a signed list refuses. Answers `[imported, skipped, unheld]` and the channels the unheld
/// entries wait in.
fn restore_entries(
    c: &rusqlite::Connection,
    rec: &IdentityRecord,
    own_list: &DeviceList,
    entries: &[Entry<'_>],
) -> Result<([u64; 3], Waiting), StorageError> {
    let (mut imported, mut skipped, mut unheld) = (0u64, 0u64, 0u64);
    let mut waiting = Waiting::new();
    // `(group_id, sender_user, sender_device)` → the list's refusal, retracted once per pair.
    type Sender = ([u8; 16], [u8; 16], [u8; 16]);
    let mut refused: std::collections::BTreeMap<Sender, &'static str> =
        std::collections::BTreeMap::new();
    for entry in entries {
        super::sync::settle_copy(c, &rec.user_id, &rec.device_id, entry)?;
        match restore_entry(c, entry)? {
            Fate::Imported => {}
            Fate::Skipped | Fate::Awaiting => {
                skipped += 1;
                continue;
            }
            Fate::Unheld => {
                unheld += 1;
                let newest = waiting.entry(entry.channel_id).or_insert(entry.recv_ts);
                *newest = (*newest).max(entry.recv_ts);
                continue;
            }
        }
        imported += 1;
        // A deletion entry shows nothing, so there is no sender to judge.
        let (Some(_), Some(user)) = (entry.envelope, entry.sender_user) else {
            continue;
        };
        // The sender is judged by its user's own signed word on the device: no MLS leaf
        // authenticated a restored row (protocol/06 § Restore).
        let verdict = if user == rec.user_id {
            super::trust::list_refusal(own_list, &entry.sender_device)
        } else {
            super::trust::restored_sender_verdict(c, &user, &entry.sender_device)?
        };
        if let Some(code) = verdict {
            refused.insert((entry.group_id, user, entry.sender_device), code);
        }
    }
    if imported > 0 {
        schema::meta_put(c, RESTORED, &[1])?;
    }
    for ((group, user, device), code) in refused {
        super::trust::retract_restored(c, &group, &user, &device, code)?;
    }
    Ok(([imported, skipped, unheld], waiting))
}

/// Restores the archive entries that waited for their sender's kind (`Fate::Awaiting`), in the
/// caller's write unit, now that `account_kind_ingest` stored it: each runs `restore_entry` again,
/// so the rank rule, the removals and the sender's signed list judge it as at the first import.
pub(super) fn release_restored(u: &UnitScope<'_>, stored: &[Vec<u8>]) -> Result<(), ClientError> {
    let rec = ready_record(u)?;
    let own_list = DeviceList::decode(&rec.device_list)
        .map_err(|_| super::identity::malformed(schema::IDENTITY))?;
    let mut entries = Vec::with_capacity(stored.len());
    for bytes in stored {
        let mut d = Decoder::new(bytes);
        if let Ok(entry) = decode_entry(&mut d)
            && d.finish().is_ok()
        {
            entries.push(entry);
        }
    }
    u.with_conn(|c| restore_entries(c, &rec, &own_list, &entries))?;
    Ok(())
}

/// What became of one entry.
pub(super) enum Fate {
    /// Stored: a new row, or a shared row raised to the archive's rank.
    Imported,
    /// Not stored yet: a body over 4 000 bytes from an account this device holds no attestation
    /// for. It waits in `app_awaiting_kind`, unseen, and is counted as skipped.
    Awaiting,
    /// Not stored: its channel is not the group's, a removal took its seq, its envelope does not
    /// decode strictly, its body is over 4 000 bytes from an account attested as not a Bot, a row
    /// of equal or higher rank is held, or the held shared copy is another
    /// sender's or epoch's, or its commitment `C` disagrees with this envelope's.
    Skipped,
    /// Not stored: this device does not hold its group (yet); a later import may take it.
    Unheld,
}

/// One entry under the rank rule (`Fate`).
pub(super) fn restore_entry(
    c: &rusqlite::Connection,
    entry: &Entry<'_>,
) -> Result<Fate, StorageError> {
    use rusqlite::{OptionalExtension, params};
    let target: Option<Vec<u8>> = c
        .query_row(
            "SELECT target_id FROM app_groups WHERE group_id = ?1",
            [entry.group_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(target) = target else {
        return Ok(Fate::Unheld);
    };
    if target != entry.channel_id {
        return Ok(Fate::Skipped);
    }
    let (Some(envelope), Some(sender_user)) = (entry.envelope, entry.sender_user.as_ref()) else {
        // The writer's device saw it deleted. A removal this device checked has nothing left to blank.
        if super::removals::is_removed(c, &entry.group_id, entry.seq)? {
            return Ok(Fate::Skipped);
        }
        return restore_deletion(c, entry);
    };
    let Ok(env) = Envelope::decode(envelope) else {
        return Ok(Fate::Skipped);
    };
    // A removal always wins (ruling R54): a removed message is never restored.
    if super::removals::keeps_out(c, &entry.group_id, entry.seq, env.kind)? {
        // The archive has the message, and maybe no other device knows that it was deleted: the deletion travels.
        if super::removals::is_removed(c, &entry.group_id, entry.seq)?
            && !super::removals::exists(c, "app_messages", &entry.group_id, entry.seq)?
        {
            store_deletion(c, entry, false)?;
        }
        type_marker(c, entry, env.kind)?;
        return Ok(Fate::Skipped);
    }
    // protocol/04 § Envelope limits: an entry carries no credential, so a type-0 body over 4 000
    // bytes needs the instance's attestation that its sender is a Bot. Without one yet, the entry
    // waits unseen for it (`account_kind_ingest` settles it); another kind refuses it for good.
    match super::account_kind::stored_body_verdict(c, env.kind, env.body.len(), sender_user)? {
        StoredBody::Allowed => {}
        StoredBody::Refused => return Ok(Fate::Skipped),
        StoredBody::Unknown => {
            // What waits is the whole entry. A held row would keep it out later too, and a deleted one must not have
            // its text in the store again.
            if super::history::seq_held(c, &entry.group_id, entry.seq, env.kind)? {
                return Ok(Fate::Skipped);
            }
            let encoded = encode_entry(&EntryFields {
                group_id: &entry.group_id,
                channel_id: &entry.channel_id,
                epoch: entry.epoch,
                seq: entry.seq,
                sender_user: Some(sender_user),
                sender_device: &entry.sender_device,
                recv_ts: entry.recv_ts,
                envelope: Some(envelope),
                provenance: u64::from(entry.provenance),
                shared_by: entry.shared_by.as_ref(),
            });
            super::account_kind::await_kind(
                c,
                AWAITING_RESTORED,
                &entry.group_id,
                entry.seq,
                sender_user,
                &encoded,
                None,
                None,
            )?;
            return Ok(Fate::Awaiting);
        }
    }
    let Ok(commitment) = env.commitment() else {
        return Ok(Fate::Skipped);
    };
    // A restored row is "your archive" (1), or stays shared (2): never live.
    let rank: i64 = if entry.provenance == 2 { 2 } else { 1 };
    let key = params![entry.group_id.as_slice(), entry.seq as i64];
    let held: Option<HeldCopy> = c
        .query_row(
            "SELECT provenance, status, envelope, sender_user, sender_device, epoch \
             FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            key,
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?;
    if let Some((provenance, status, envelope, user, device, epoch)) = held {
        // Only a shown shared row is raised, and only to the archive's rank, when both copies
        // carry the same message (the same C) from the same sender at the same epoch as the
        // signed entry (ruling R51): the raise never launders another sender's row.
        if provenance <= rank || status != 0 {
            type_marker(c, entry, env.kind)?;
            return Ok(Fate::Skipped);
        }
        let agrees = envelope
            .as_deref()
            .and_then(|b| Envelope::decode(b).ok())
            .and_then(|h| h.commitment().ok())
            .is_some_and(|held| held == commitment);
        let same_sender = user == Some(*sender_user)
            && device == entry.sender_device
            && u64::try_from(epoch).ok() == Some(entry.epoch);
        if !agrees || !same_sender {
            return Ok(Fate::Skipped);
        }
        c.execute(
            "UPDATE app_messages SET provenance = ?3, shared_by = NULL, archived = 1 \
             WHERE group_id = ?1 AND seq = ?2",
            params![entry.group_id.as_slice(), entry.seq as i64, rank],
        )?;
        // The row's rank changed: its fold counts other rows by it (`fold::refold`), and its own
        // fold onto its target counts by its new rank.
        refold_insert(
            c,
            &entry.group_id,
            entry.seq,
            &env,
            sender_user,
            &entry.sender_device,
            None,
        )?;
        return Ok(Fate::Imported);
    }
    insert_message(
        c,
        &StoredMessage {
            group_id: &entry.group_id,
            seq: entry.seq,
            epoch: entry.epoch,
            recv_ts: entry.recv_ts,
            status: STATUS_OK,
            reason: "",
            sender_user: Some(sender_user),
            sender_device: &entry.sender_device,
            sender_leaf: None,
            sender_sig_key: None,
            sender_kind: None,
            sender_tier: None,
            msg_id: Some(env.msg_id.as_bytes()),
            ty: Some(env.kind.as_u8()),
            reply_to: env.reply_to.as_ref().map(MsgId::as_bytes),
            thread_id: env.thread_id.as_ref().map(MsgId::as_bytes),
            body: &env.body,
            envelope: Some(envelope),
            // The instance's tag T is not archived; a report recomputes it at the instance.
            franking_tag: &[0; 32],
            // History, not news: a restored row never counts as a mention.
            mention: false,
        },
    )?;
    c.execute(
        "UPDATE app_messages SET provenance = ?3, shared_by = ?4, archived = 1 \
         WHERE group_id = ?1 AND seq = ?2",
        params![
            entry.group_id.as_slice(),
            entry.seq as i64,
            rank,
            entry.shared_by.as_ref().map(<[u8; 16]>::as_slice)
        ],
    )?;
    if env.kind == EnvelopeType::Edit {
        super::unlinked::owe(c)?;
    }
    // No `own`: a restored own delete was this account's once already, so it records no purge.
    refold_insert(
        c,
        &entry.group_id,
        entry.seq,
        &env,
        sender_user,
        &entry.sender_device,
        None,
    )?;
    Ok(Fate::Imported)
}

/// Stores a deleted marker as provenance 1 at the seq of `entry`, which no row holds. `archived`: the archive has the
/// deletion, so this device does not write it there again.
fn store_deletion(
    c: &rusqlite::Connection,
    entry: &Entry<'_>,
    archived: bool,
) -> Result<(), StorageError> {
    insert_message(
        c,
        &StoredMessage {
            group_id: &entry.group_id,
            seq: entry.seq,
            epoch: entry.epoch,
            recv_ts: entry.recv_ts,
            status: STATUS_DELETED,
            reason: "",
            sender_user: entry.sender_user.as_ref(),
            sender_device: &entry.sender_device,
            sender_leaf: None,
            sender_sig_key: None,
            sender_kind: None,
            sender_tier: None,
            msg_id: None,
            ty: None,
            reply_to: None,
            thread_id: None,
            body: "",
            envelope: None,
            franking_tag: &[0; 32],
            mention: false,
        },
    )?;
    c.execute(
        "UPDATE app_messages SET provenance = 1, shared_by = NULL, archived = ?3 \
         WHERE group_id = ?1 AND seq = ?2",
        rusqlite::params![entry.group_id.as_slice(), entry.seq as i64, archived],
    )?;
    Ok(())
}

/// A deleted marker without a type shows as a deleted message. The archive's copy of the row, of `kind`, tells when it was
/// something else.
fn type_marker(
    c: &rusqlite::Connection,
    entry: &Entry<'_>,
    kind: EnvelopeType,
) -> Result<(), StorageError> {
    if kind != EnvelopeType::Message {
        c.execute(
            "UPDATE app_messages SET type = ?3 WHERE group_id = ?1 AND seq = ?2 \
             AND status = 2 AND type IS NULL AND provenance <> 0",
            rusqlite::params![entry.group_id.as_slice(), entry.seq as i64, kind.as_u8()],
        )?;
    }
    Ok(())
}

/// A deletion entry (ruling R55): the writer's device saw the row deleted or removed. It blanks a
/// held restored or shared copy and folds again (`Imported`), or stores a deleted marker at an
/// unheld seq as provenance 1, archived, so older content for that seq meets an equal rank and is
/// skipped. A live row (live wins), or a row already deleted, is left as it is (`Skipped`). A copy
/// that waits for its sender's attested kind goes in every case.
fn restore_deletion(c: &rusqlite::Connection, entry: &Entry<'_>) -> Result<Fate, StorageError> {
    use rusqlite::{OptionalExtension, params};
    super::removals::drop_waiting(c, &entry.group_id, entry.seq)?;
    let key = params![entry.group_id.as_slice(), entry.seq as i64];
    let held: Option<(i64, i64, super::messages::FoldShape)> = c
        .query_row(
            "SELECT provenance, status, type, msg_id, reply_to FROM app_messages \
             WHERE group_id = ?1 AND seq = ?2",
            key,
            |r| Ok((r.get(0)?, r.get(1)?, (r.get(2)?, r.get(3)?, r.get(4)?))),
        )
        .optional()?;
    match held {
        Some((provenance, status, shape)) => {
            if provenance == 0 {
                return Ok(Fate::Skipped);
            }
            super::removals::drop_held(c, &entry.group_id, entry.seq)?;
            if status == STATUS_DELETED {
                return Ok(Fate::Skipped);
            }
            c.execute(
                "UPDATE app_messages SET status = 2, body = '', envelope = NULL, reason = '', \
                 edit_body = NULL, edit_seq = 0 WHERE group_id = ?1 AND seq = ?2",
                key,
            )?;
            super::search::index_fold(c, &entry.group_id, entry.seq)?;
            super::messages::refold_shape(c, &entry.group_id, shape)?;
        }
        None => store_deletion(c, entry, true)?,
    }
    Ok(Fate::Imported)
}

impl ClientCore {
    /// Imports one downloaded archive chunk (protocol/06 § Restore) and returns
    /// `[imported, skipped, unheld_group, gap, waiting]`, `waiting` naming the channels of the unheld entries with the
    /// newest `recv_ts` of each (a gap: `[]`).
    ///
    /// `expected_blob_id` names the chunk in the manifest this device holds, which gives its
    /// `device_id` and `chunk_seq`; a blob id it does not list is `E_CORE_INPUT`, and no held
    /// manifest is `E_CORE_STATE`. A chunk that fails a check is a gap, `[0, 0, 0, [device_id,
    /// chunk_seq], []]`, with nothing stored from it, and the restore goes on with the next: its bytes
    /// are past the cap or their SHA-256 is not the blob id, it does not open under K_backup and
    /// its aad, its plaintext is not the strict layout (`decode_chunk`), or its signature does not
    /// verify under the DSK the newest own device list this device accepted lists for its writer
    /// (a revoked entry included). Otherwise the gap is null, and each entry is stored
    /// (`imported`), skipped (`skipped`), or left for later because this device does not hold its
    /// group (`unheld_group`: import the chunk again after joining) under the rank rule and the
    /// removals: a removed seq is never restored. A restored row is provenance 1, or
    /// keeps 2 when it was shared, and is never archived again. Restored rows are folded, never
    /// count as unread or as a mention, and are retracted when their sender's signed list refuses
    /// the device (here, or at a later list ingest). A type-0 body over 4 000 bytes from an account
    /// this device holds no attestation for is counted as skipped but kept, unseen, until
    /// `account_kind_ingest` learns the kind: then it is restored (a Bot) or dropped (protocol/04
    /// § Envelope, the sender rule).
    pub fn archive_import(
        &mut self,
        stored_chunk: &[u8],
        expected_blob_id: &[u8; 32],
    ) -> Result<Vec<u8>, ClientError> {
        let key = self.k_backup()?;
        self.write(|_, u| {
            let rec = ready_record(u)?;
            let Some((_, list)) = u.with_conn(|c| Ok(held(c)))?? else {
                return Err(ClientError::new(E_CORE_STATE, "no manifest is held"));
            };
            let Some(&(device, chunk_seq, _)) = list.iter().find(|c| c.2 == *expected_blob_id)
            else {
                return Err(input("the held manifest does not list this chunk"));
            };
            let gap = import_outcome([0; 3], Some((&device, chunk_seq)), &Waiting::new());
            if stored_chunk.len() > MAX_CHUNK_STORED || sha256(stored_chunk) != *expected_blob_id {
                return Ok(gap);
            }
            let Ok(plain) = open_sealed(&key, &chunk_aad(&device, chunk_seq), stored_chunk) else {
                return Ok(gap);
            };
            let Ok((entries, sig, message)) = decode_chunk(&plain, &device, chunk_seq) else {
                return Ok(gap);
            };
            if signed_by_listed(&rec, &device, &message, &sig)?.is_none() {
                return Ok(gap);
            }
            let own_list =
                DeviceList::decode(&rec.device_list).map_err(|_| malformed(schema::IDENTITY))?;
            let (counts, waiting) =
                u.with_conn(|c| restore_entries(c, &rec, &own_list, &entries))?;
            Ok(import_outcome(counts, None, &waiting))
        })
    }

    /// Builds this device's next archive chunk (protocol/06 § Archive) and returns
    /// `[chunk_seq, stored]` for `PUT /v1/backups/2/{chunk_seq}`, or `None` when no row waits.
    ///
    /// It takes the un-archived ok rows with an envelope, live (provenance 0) or shared (2), in
    /// `(group_id, seq)` order, as many as fit `max_plain` bytes of plaintext (at most 4 MiB; a
    /// first row past a smaller budget goes alone). A restored row (provenance 1) is never taken as
    /// content; a deleted row of any provenance not yet archived goes as a deletion entry (R55). An
    /// edit waits, un-archived, until its message is shown on this device.
    /// The plaintext is padded to the 64 KiB, 256 KiB, 1 MiB or 4 MiB bucket, so it may exceed a
    /// `max_plain` below a bucket. Each build takes a fresh `chunk_seq`, because the instance keeps
    /// the first bytes stored under one; the rows are marked only by `archive_chunk_uploaded` with
    /// the last build's `chunk_seq`. Sync off is `E_CORE_STATE`; a single row too large for the
    /// largest bucket, or alone in a total no bucket pads exactly, is `E_CORE_LIMIT`. The pending
    /// rows are kept in `app_meta`, so the confirmation survives a restart.
    pub fn archive_chunk_build(
        &mut self,
        max_plain: usize,
    ) -> Result<Option<Vec<u8>>, ClientError> {
        let key = self.k_backup()?;
        let limit = max_plain.min(BUCKETS[3]);
        self.write(|ctx, u| {
            let rec = ready_record(u)?;
            let mut rows = u.with_conn(|c| Ok(take_rows(c, limit)))??;
            let chunk_seq = u.with_conn(|c| Ok(meta_uint(c, NEXT_SEQ)))??.unwrap_or(1);
            let next = chunk_seq
                .checked_add(1)
                .filter(|v| fits(*v))
                .ok_or_else(|| ClientError::new(E_CORE_STATE, "the chunk sequence is exhausted"))?;
            // A few totals have no exact pad in any bucket (the pad's own head grows with it):
            // the last row then waits for the next chunk.
            if rows.is_empty() {
                return Ok(None);
            }
            let plaintext = loop {
                if let Some(p) = chunk_plaintext(ctx.signer, &rec.device_id, chunk_seq, &rows)? {
                    break p;
                }
                rows.pop();
                if rows.is_empty() {
                    // A single row whose total has no exact pad in any bucket.
                    return Err(ClientError::new(
                        E_CORE_LIMIT,
                        "a message does not fit an archive chunk bucket exactly",
                    ));
                }
            };
            let stored = seal(
                ctx.provider,
                &key,
                &chunk_aad(&rec.device_id, chunk_seq),
                &plaintext,
            )?;
            drop(plaintext);
            let mut pending = Encoder::with_capacity(rows.len() * 28 + 16);
            pending.array(2).uint(chunk_seq).array(rows.len());
            // `[group_id, seq, kind (0 content, 1 deletion), stored provenance]` per row.
            for r in &rows {
                pending
                    .array(4)
                    .bytes(&r.group_id)
                    .uint(r.seq)
                    .uint(u64::from(r.deletion))
                    .uint(r.stored_provenance);
            }
            let mut seq = Encoder::new();
            seq.uint(next);
            u.with_conn(|c| {
                schema::meta_put(c, NEXT_SEQ, seq.as_slice())?;
                schema::meta_put(c, PENDING, pending.as_slice())
            })?;
            let mut out = Encoder::with_capacity(stored.len() + 16);
            out.array(2).uint(chunk_seq).bytes(&stored);
            Ok(Some(out.into_vec()))
        })
    }

    /// The encoded size, in bytes, of every entry the next chunks would carry (ruling R59: a device
    /// uploads a chunk once 1 MiB of new entries waits, or after 24 hours): the un-archived rows
    /// `archive_chunk_build` takes, content and deletion entries alike, each counted as its entry
    /// encodes, without the list head or the chunk's frame and pad. A row a build took stays counted
    /// until `archive_chunk_uploaded` confirms it. An edit that waits for its message counts nothing:
    /// no build takes it. Of an envelope, only its length is read.
    ///
    /// The client asks at every tick, and members decide how many edits wait, so the rows are only looked at after a
    /// change to the store.
    pub fn archive_pending_bytes(&self) -> Result<u64, ClientError> {
        self.read(|c| {
            let changes = c.total_changes();
            if let Some((at, total)) = self.archive_pending.get()
                && at == changes
            {
                return Ok(total);
            }
            let mut stmt = c.prepare(
                "SELECT m.epoch, m.seq, m.sender_user IS NOT NULL, m.recv_ts, length(m.envelope), \
                 m.shared_by IS NOT NULL, m.group_id, m.type, m.sender_user, m.reply_to \
                 FROM app_messages m JOIN app_groups g ON g.group_id = m.group_id \
                 WHERE m.archived = 0 AND m.status = 0 AND m.envelope IS NOT NULL \
                 AND m.provenance IN (0, 2) AND m.sender_user IS NOT NULL AND m.type NOT IN (7, 8) \
                 UNION ALL \
                 SELECT m.epoch, m.seq, m.sender_user IS NOT NULL, m.recv_ts, NULL, \
                 m.provenance = 2 AND m.shared_by IS NOT NULL, NULL, NULL, NULL, NULL \
                 FROM app_messages m JOIN app_groups g ON g.group_id = m.group_id \
                 WHERE m.archived = 0 AND m.status = 2",
            )?;
            let mut rows = stmt.query([])?;
            let mut total: u64 = 0;
            while let Some(r) = rows.next()? {
                let int = |i: usize| -> Result<u64, StorageError> {
                    Ok(u64::try_from(r.get::<_, i64>(i)?).unwrap_or(0))
                };
                // A content row: a deletion's type is null here.
                if let Some(kind) = r.get::<_, Option<i64>>(7)? {
                    let (group, sender): ([u8; 16], [u8; 16]) = (r.get(6)?, r.get(8)?);
                    let reply_to: Option<[u8; 16]> = r.get(9)?;
                    if waits(c, &group, int(1)?, kind, &sender, reply_to.as_ref())? {
                        continue;
                    }
                }
                let opt16 = |present: bool| if present { 17 } else { 1 };
                let envelope = r.get::<_, Option<i64>>(4)?.map_or(1, |n| {
                    let n = u64::try_from(n).unwrap_or(0);
                    uint_len(n) + n
                });
                // `[group_id, channel_id, epoch, seq, sender_user|null, sender_device, recv_ts,
                // envelope|null, provenance, shared_by|null]` (take_rows).
                let entry = 1
                    + 17
                    + 17
                    + uint_len(int(0)?)
                    + uint_len(int(1)?)
                    + opt16(r.get::<_, bool>(2)?)
                    + 17
                    + uint_len(int(3)?)
                    + envelope
                    + 1
                    + opt16(r.get::<_, bool>(5)?);
                total = total.saturating_add(entry);
            }
            self.archive_pending.set(Some((changes, total)));
            Ok(total)
        })
    }

    /// The restore marker the client keeps (protocol/06 § Restore: what an owed restore still owes, chunk references
    /// only): opaque local bytes in the encrypted store, never sent. `None` when no restore is owed.
    pub fn archive_restore_marker(&self) -> Result<Option<Vec<u8>>, ClientError> {
        self.read(|c| schema::meta_get(c, RESTORE_MARKER))
    }

    /// Keeps `marker` as the restore marker, replacing any. Past [`MAX_RESTORE_MARKER`] bytes is `E_CORE_LIMIT`.
    pub fn archive_restore_marker_put(&mut self, marker: &[u8]) -> Result<(), ClientError> {
        if marker.len() > MAX_RESTORE_MARKER {
            return Err(ClientError::new(
                E_CORE_LIMIT,
                "the restore marker is too large",
            ));
        }
        self.write(|_, u| Ok(u.with_conn(|c| schema::meta_put(c, RESTORE_MARKER, marker))?))
    }

    /// Removes the restore marker: no restore is owed.
    pub fn archive_restore_marker_clear(&mut self) -> Result<(), ClientError> {
        self.write(|_, u| Ok(u.with_conn(|c| schema::meta_del(c, RESTORE_MARKER))?))
    }

    /// The `chunk_seq` of the chunk this device last built and has not confirmed, kept in the store:
    /// after a restart, the client finds it here to confirm it once a manifest listing it is
    /// accepted. `None` when none waits.
    pub fn archive_chunk_pending(&self) -> Result<Option<u64>, ClientError> {
        let Some(raw) = self.read(|c| schema::meta_get(c, PENDING))? else {
            return Ok(None);
        };
        decode_strict(&raw, |d| {
            d.array(2)?;
            let seq = d.uint()?;
            d.skip()?;
            Ok(seq)
        })
        .map(Some)
        .map_err(|_| malformed(PENDING))
    }

    /// The chunk this device last built is safely in the archive: the instance stored it at
    /// `chunk_seq` and a manifest listing it was accepted (ruling R46; the client calls this only
    /// then). Its rows are archived and no later chunk takes them again. `E_CORE_INPUT` when the last
    /// build was not at `chunk_seq` (an older build's rows went into the newer one, or were already
    /// marked).
    pub fn archive_chunk_uploaded(&mut self, chunk_seq: u64) -> Result<(), ClientError> {
        self.write(|_, u| {
            u.with_conn(|c| {
                let Some(raw) = schema::meta_get(c, PENDING)? else {
                    return Ok(Err(input("no chunk was built at this chunk_seq")));
                };
                let pending = decode_strict(&raw, |d| {
                    d.array(2)?;
                    let seq = d.uint()?;
                    let n = d.array_len()?;
                    let mut rows = Vec::with_capacity(n.min(1 << 16));
                    // A record an earlier build wrote has no provenance (any), and its
                    // 2-element rows are content.
                    for _ in 0..n {
                        let len = d.array_len()?;
                        if !(2..=4).contains(&len) {
                            return Err(bad("a pending row"));
                        }
                        let group: [u8; 16] = d.bytes_exact()?;
                        let s = d.uint()?;
                        let deletion = match (len, if len > 2 { Some(d.uint()?) } else { None }) {
                            (2, None) => false,
                            (3, Some(1)) => true,
                            (4, Some(k @ (0 | 1))) => k == 1,
                            _ => return Err(bad("a pending row")),
                        };
                        let provenance = if len == 4 { Some(d.uint()?) } else { None };
                        if !fits(s) || provenance.is_some_and(|p| p > 2) {
                            return Err(bad("a pending row"));
                        }
                        rows.push((group, s, deletion, provenance.map(|p| p as i64)));
                    }
                    Ok((seq, rows))
                });
                let Ok((seq, rows)) = pending else {
                    return Ok(Err(malformed(PENDING)));
                };
                if seq != chunk_seq {
                    return Ok(Err(input("no chunk was built at this chunk_seq")));
                }
                // A row is confirmed only in the state and rank its entry carried: a content
                // entry's row deleted during the upload stays un-archived, so its deletion goes in
                // the next chunk (ruling R55), and so does a live row that replaced a shared copy.
                let mut stmt = c.prepare(
                    "UPDATE app_messages SET archived = 1 WHERE group_id = ?1 AND seq = ?2 \
                     AND status = CASE WHEN ?3 THEN 2 ELSE 0 END \
                     AND (?4 IS NULL OR provenance = ?4)",
                )?;
                for (group, s, deletion, provenance) in &rows {
                    stmt.execute(rusqlite::params![
                        group.as_slice(),
                        *s as i64,
                        *deletion,
                        *provenance
                    ])?;
                }
                schema::meta_del(c, PENDING)?;
                Ok(Ok(()))
            })?
        })
    }

    /// Opens the archive manifest the instance served at `served_version` and returns its chunk
    /// list, `[[device_id, chunk_seq, blob_id]…]`.
    ///
    /// Fail closed, `E_CORE_INPUT` with nothing moved: the object does not open under K_backup; its
    /// plaintext is not a version-2 manifest of this account at `served_version`; its writer is not
    /// listed in the newest own device list this device accepted, or the signature does not verify
    /// under that entry's DSK. A writer that list revoked is `E_CORE_WRITER_REVOKED`. `None` when the
    /// version is the one this device holds; `E_CORE_ROLLBACK` when it is below. Otherwise this
    /// device holds it from now on, in the same unit, and a staged rewrite is dropped.
    pub fn archive_manifest_open(
        &mut self,
        stored: &[u8],
        served_version: u64,
    ) -> Result<Option<Vec<u8>>, ClientError> {
        if stored.len() > MAX_MANIFEST_STORED {
            return Err(input("the manifest is too large"));
        }
        let key = self.k_backup()?;
        let plaintext = open_sealed(&key, MANIFEST_DOMAIN, stored).map_err(|e| match e {
            Unsealed::Malformed => input("the manifest is malformed"),
            Unsealed::Refused => input("the manifest does not open"),
        })?;
        drop(key);
        let opened = decode_strict(&plaintext, |d| {
            d.array(6)?;
            if d.uint()? != 2 {
                return Err(bad("v = 2"));
            }
            let user: [u8; 16] = d.bytes_exact()?;
            let version = d.uint()?;
            let list = decode_chunks(d)?;
            let writer: [u8; 16] = d.bytes_exact()?;
            let sig: [u8; 64] = d.bytes_exact()?;
            Ok((user, version, list, writer, sig))
        });
        drop(plaintext);
        let (user, version, list, writer, sig) =
            opened.map_err(|_| input("the manifest plaintext is malformed"))?;
        if version != served_version || version == 0 || !fits(version) {
            return Err(input("the manifest version disagrees with the served one"));
        }
        self.write(|_, u| {
            let rec = ready_record(u)?;
            if user != rec.user_id {
                return Err(input("the manifest is another account's"));
            }
            check_writer(
                &rec,
                &writer,
                &manifest_signed(&user, version, &list, &writer),
                &sig,
            )?;
            if let Some((floor, _)) = u.with_conn(|c| Ok(held(c)))?? {
                if version == floor {
                    return Ok(None);
                }
                if version < floor {
                    return Err(ClientError::new(
                        E_CORE_ROLLBACK,
                        "the manifest is older than one this device holds",
                    ));
                }
            }
            u.with_conn(|c| {
                put_held(c, version, &list)?;
                schema::meta_del(c, STAGED)
            })?;
            Ok(Some(chunks_bytes(&list)))
        })
    }

    /// Seals the archive manifest `[[device_id, chunk_seq, blob_id]…]` (ascending, no repeats) at
    /// `version`, the version the instance will store it at (`PUT /v1/backups/3/0` with
    /// `If-Match: version - 1`, or `If-None-Match: *` for 1), signed by this device's DSK.
    ///
    /// A writer appends only its own chunks and keeps everyone else's: the entries of other devices
    /// must be exactly those of the manifest this device holds (none when it holds none), else
    /// `E_CORE_INPUT`. Holding none, only version 1 (the first write) is sealed; any other is
    /// `E_CORE_STATE`, because a manifest exists that this device never took. Holding one, any
    /// version is sealed, at or below the held one too (ruling R44): after the
    /// instance rolled the manifest back, the device writes at the served version + 1 until a
    /// write lands above its floor. A manifest past the instance's kind-3 cap is `E_CORE_LIMIT`.
    /// The sealed copy is staged (`archive_manifest_staged`), replacing any staged one; its
    /// confirmation is `archive_manifest_staged_uploaded`.
    pub fn archive_manifest_seal(
        &mut self,
        chunks: &[u8],
        version: u64,
    ) -> Result<Vec<u8>, ClientError> {
        if version == 0 || !fits(version) {
            return Err(input("version is out of range"));
        }
        let list = decode_strict(chunks, decode_chunks)
            .map_err(|_| input("chunks is not an ascending chunk list"))?;
        let key = self.k_backup()?;
        self.write(|ctx, u| {
            let rec = ready_record(u)?;
            let held = u.with_conn(|c| Ok(held(c)))??;
            // Holding nothing, only the first write: a higher version names a manifest this device
            // never took, whose other devices' entries it would drop.
            if held.is_none() && version != 1 {
                return Err(ClientError::new(
                    E_CORE_STATE,
                    "no manifest is held: open the served one first",
                ));
            }
            let others = |l: &[ChunkRef]| -> Vec<ChunkRef> {
                l.iter().filter(|c| c.0 != rec.device_id).copied().collect()
            };
            let kept = held.map(|(_, l)| others(&l)).unwrap_or_default();
            if others(&list) != kept {
                return Err(input(
                    "the chunk list must keep every other device's chunks and add only this device's",
                ));
            }
            stage(u, ctx.provider, ctx.signer, &key, &rec, version, &list)
        })
    }

    /// The manifest this device holds, `[version, [[device_id, chunk_seq, blob_id]…]]`: the newest
    /// it accepted or whose upload it confirmed. Its version is the floor. `None` before any.
    pub fn archive_manifest_held(&self) -> Result<Option<Vec<u8>>, ClientError> {
        let held = self.read(|c| Ok(held(c)))??;
        Ok(held.map(|(version, list)| {
            let mut e = Encoder::new();
            e.array(2).uint(version);
            encode_chunks(&mut e, &list);
            e.into_vec()
        }))
    }

    /// Reseals the held chunk list at `served_version + 1`, signed by this device's DSK, and stages
    /// it (ruling R45); returns `[version, stored]`. For a manifest on the instance that this device
    /// cannot take (its writer was revoked) and for a `409` on a staged upload: the held list keeps
    /// every chunk this device vouches for. No held manifest is `E_CORE_STATE`. A served version
    /// more than one rollback episode (1024 versions) past the held one, or one with no successor,
    /// is `E_CORE_LIMIT`.
    pub fn archive_manifest_restage(
        &mut self,
        served_version: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let too_far = || {
            ClientError::new(
                E_CORE_LIMIT,
                "the served version is past one rollback episode of the held one",
            )
        };
        let version = served_version
            .checked_add(1)
            .filter(|v| fits(*v))
            .ok_or_else(too_far)?;
        let key = self.k_backup()?;
        self.write(|ctx, u| {
            let rec = ready_record(u)?;
            let Some((held_version, list)) = u.with_conn(|c| Ok(held(c)))?? else {
                return Err(ClientError::new(E_CORE_STATE, "no manifest is held"));
            };
            if served_version > held_version.saturating_add(RESTAGE_EPISODE) {
                return Err(too_far());
            }
            let stored = stage(u, ctx.provider, ctx.signer, &key, &rec, version, &list)?;
            let mut out = Encoder::with_capacity(stored.len() + 16);
            out.array(2).uint(version).bytes(&stored);
            Ok(out.into_vec())
        })
    }

    /// The manifest waiting for upload, `[version, stored]`: `PUT /v1/backups/3/0` with
    /// `If-Match: version - 1`. A seal, a restage or a revocation stages it. `None` when none waits
    /// (none was staged, its upload was confirmed, or this device has since accepted a newer
    /// manifest).
    pub fn archive_manifest_staged(&self) -> Result<Option<Vec<u8>>, ClientError> {
        let staged = self.read(|c| Ok(staged(c)))??;
        Ok(staged.map(|(version, stored, _)| {
            let mut e = Encoder::with_capacity(stored.len() + 16);
            e.array(2).uint(version).bytes(&stored);
            e.into_vec()
        }))
    }

    /// The instance stored the staged manifest at `version`: the staged copy goes, and this device
    /// holds it from now on when `version` is above its floor. One at or below the floor (written
    /// after the instance rolled back) moves nothing: devices that took the newer copy refuse it,
    /// so the writer keeps writing at the served version + 1 until a write lands above the floor
    /// (`archive_manifest_held` gives the floor). `stored_sha256` is the SHA-256 of the object the
    /// client PUT: seals, restages and revocations share one staged slot, so only that exact object
    /// is confirmed. Another version or digest is `E_CORE_STATE` and leaves the staged copy in place;
    /// no staged manifest is `E_CORE_INPUT`.
    pub fn archive_manifest_staged_uploaded(
        &mut self,
        version: u64,
        stored_sha256: &[u8; 32],
    ) -> Result<(), ClientError> {
        self.write(|_, u| {
            let Some((staged_version, stored, list)) = u.with_conn(|c| Ok(staged(c)))?? else {
                return Err(input("no manifest is staged"));
            };
            // One slot serves seals, restages and revocations: only the exact object uploaded is
            // confirmed, and another one stays staged.
            if staged_version != version || sha256(&stored) != *stored_sha256 {
                return Err(ClientError::new(
                    E_CORE_STATE,
                    "the uploaded manifest is not the staged one",
                ));
            }
            let floor = u.with_conn(|c| Ok(held(c)))??.map(|(v, _)| v);
            u.with_conn(|c| {
                if floor.is_none_or(|f| version > f) {
                    put_held(c, version, &list)?;
                }
                schema::meta_del(c, STAGED)
            })?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod decode_tests {
    use super::{BUCKETS, decode_chunk, pad_for};
    use crate::cbor::Encoder;

    const DEVICE: [u8; 16] = [0x31; 16];

    /// One entry with this provenance and sharer (`None` encodes null, `Some(n)` a sharer of `n`
    /// bytes).
    fn entry(e: &mut Encoder, seq: u64, provenance: u64, sharer: Option<usize>) {
        e.array(10)
            .bytes(&[1; 16])
            .bytes(&[2; 16])
            .uint(3)
            .uint(seq)
            .bytes(&[4; 16])
            .bytes(&[5; 16])
            .uint(6)
            .bytes(b"envelope")
            .uint(provenance);
        match sharer {
            Some(n) => e.bytes(&vec![9; n]),
            None => e.null(),
        };
    }

    /// A 64 KiB plaintext of chunk `(DEVICE, 1)` holding `entries`, whose pad's last byte is
    /// `pad_last` and which `trailing` bytes follow (the pad shrinks to keep the bucket).
    fn plaintext(
        v: u64,
        entries: &[(u64, u64, Option<usize>)],
        pad_last: u8,
        trailing: usize,
    ) -> Vec<u8> {
        let mut list = Encoder::new();
        list.array(entries.len());
        for (seq, provenance, sharer) in entries {
            entry(&mut list, *seq, *provenance, *sharer);
        }
        framed(v, list.as_slice(), pad_last, trailing)
    }

    /// The chunk plaintext around an encoded entry list.
    fn framed(v: u64, list: &[u8], pad_last: u8, trailing: usize) -> Vec<u8> {
        let encode = |pad: Vec<u8>| {
            let mut e = Encoder::new();
            e.array(6)
                .uint(v)
                .bytes(&DEVICE)
                .uint(1)
                .raw(list)
                .bytes(&pad)
                .bytes(&[0; 64]);
            let mut out = e.into_vec();
            out.extend(std::iter::repeat_n(0xf6, trailing));
            out
        };
        let rest = encode(Vec::new()).len() - 1;
        let n = pad_for(rest, BUCKETS[0]).expect("an exact pad");
        let mut pad = vec![0; n];
        if let Some(last) = pad.last_mut() {
            *last = pad_last;
        }
        let out = encode(pad);
        assert_eq!(out.len(), BUCKETS[0]);
        out
    }

    fn opens(plain: &[u8]) -> bool {
        decode_chunk(plain, &DEVICE, 1).is_ok()
    }

    #[test]
    fn the_strict_layout_opens() {
        let plain = plaintext(2, &[(1, 0, None), (2, 2, Some(16))], 0, 0);
        let (entries, _, message) = decode_chunk(&plain, &DEVICE, 1).expect("opens");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].shared_by, Some([9; 16]));
        assert_eq!(&message[..17], b"dilla archive v2\x85");
    }

    #[test]
    fn a_pad_that_is_not_all_zero_is_refused() {
        assert!(!opens(&plaintext(2, &[(1, 0, None)], 1, 0)));
    }

    #[test]
    fn provenance_and_sharer_must_agree() {
        assert!(
            !opens(&plaintext(2, &[(1, 2, None)], 0, 0)),
            "shared with no sharer"
        );
        assert!(
            !opens(&plaintext(2, &[(1, 0, Some(16))], 0, 0)),
            "live with a sharer"
        );
        assert!(
            !opens(&plaintext(2, &[(1, 1, None)], 0, 0)),
            "a restored row"
        );
        assert!(
            !opens(&plaintext(2, &[(1, 3, None)], 0, 0)),
            "unknown provenance"
        );
        assert!(
            !opens(&plaintext(2, &[(1, 2, Some(15))], 0, 0)),
            "a short sharer"
        );
    }

    #[test]
    fn a_wrong_version_order_listing_or_trailing_bytes_is_refused() {
        assert!(!opens(&plaintext(1, &[(1, 0, None)], 0, 0)), "v = 1");
        assert!(
            !opens(&plaintext(2, &[(2, 0, None), (1, 0, None)], 0, 0)),
            "descending"
        );
        assert!(
            !opens(&plaintext(2, &[(1, 0, None), (1, 0, None)], 0, 0)),
            "a repeat"
        );
        assert!(!opens(&plaintext(2, &[(0, 0, None)], 0, 0)), "seq 0");
        assert!(
            !opens(&plaintext(2, &[(1, 0, None)], 0, 1)),
            "a trailing byte"
        );
        let plain = plaintext(2, &[(1, 0, None)], 0, 0);
        assert!(
            decode_chunk(&plain, &[0x32; 16], 1).is_err(),
            "another device"
        );
        assert!(
            decode_chunk(&plain, &DEVICE, 2).is_err(),
            "another chunk_seq"
        );
        assert!(!opens(&plain[..plain.len() - 1]), "not a bucket's length");
    }

    /// One provenance-0 entry at seq 1 whose sender user and envelope are each present or null.
    fn sparse(user: bool, envelope: bool) -> Vec<u8> {
        let mut list = Encoder::new();
        list.array(1)
            .array(10)
            .bytes(&[1; 16])
            .bytes(&[2; 16])
            .uint(3)
            .uint(1)
            .opt_bytes(user.then_some([4; 16].as_slice()))
            .bytes(&[5; 16])
            .uint(6)
            .opt_bytes(envelope.then_some(b"envelope".as_slice()))
            .uint(0)
            .null();
        framed(2, list.as_slice(), 0, 0)
    }

    /// Ruling R55: a null envelope is accepted only as a deletion entry, which alone may leave its
    /// sender user null.
    #[test]
    fn a_null_envelope_is_only_a_deletion_entry() {
        for user in [true, false] {
            let plain = sparse(user, false);
            let (entries, _, _) = decode_chunk(&plain, &DEVICE, 1).expect("a deletion entry");
            assert_eq!(entries[0].envelope, None);
            assert_eq!(entries[0].sender_user, user.then_some([4; 16]));
        }
        assert!(opens(&sparse(true, true)), "a content entry");
        assert!(
            !opens(&sparse(false, true)),
            "a content entry with no sender user"
        );
    }
}

#[cfg(test)]
mod pending_tests {
    use super::ClientCore;
    use std::sync::{Arc, Mutex};

    /// The rows are read once for each change to the store, however often the client asks.
    #[test]
    fn the_pending_bytes_are_counted_again_only_after_a_change() {
        let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let core = ClientCore::open(conn.clone()).unwrap();
        assert_eq!(core.archive_pending_bytes().unwrap(), 0);
        let (changes, _) = core.archive_pending.get().expect("kept");
        core.archive_pending.set(Some((changes, 7)));
        assert_eq!(core.archive_pending_bytes().unwrap(), 7, "not counted");
        conn.lock()
            .unwrap()
            .execute_batch(
                "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(zeroblob(16),0,zeroblob(16),2);
                 INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_device,franking_tag)
                   VALUES(zeroblob(16),1,1,1,2,zeroblob(16),zeroblob(32));",
            )
            .unwrap();
        // The deletion's entry: a head, two ids, three small numbers, a device and three nulls.
        assert!(core.archive_pending_bytes().unwrap() > 50);
    }
}
