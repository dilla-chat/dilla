//! Part C wave 3: the device-signed archive chunks and manifest (protocol/06 § Archive).
//!
//! A chunk carries decrypted envelopes of rows this device holds live (provenance 0) or received as
//! shared history (provenance 2), signed by this device's DSK, padded to a bucket and sealed under
//! K_backup. The manifest lists every chunk of the account; it is signed by its writer's DSK and
//! opens only when its writer is listed and unrevoked in the newest own device list this device
//! accepted, and only above the version this device holds (`archive_manifest`, the floor). No MLS
//! state or epoch secret is ever archived. Envelopes, K_backup and the DSK never reach an error, a
//! log or a `Debug` rendering.

use super::account_record::pad_for;
use super::error::{
    E_CORE_INPUT, E_CORE_LIMIT, E_CORE_MLS, E_CORE_ROLLBACK, E_CORE_STATE, E_CORE_STORAGE,
    E_CORE_WRITER_REVOKED,
};
use super::identity::{
    IdentityRecord, Unsealed, decode_phase, load_phase, malformed, open_sealed, ready, seal,
};
use super::{ClientCore, ClientError, schema};
use crate::cbor::{CborError, Decoder, Encoder, decode_strict};
use crate::identity::{DeviceList, sha256};
use crate::ids::DeviceId;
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

fn ready_record(u: &UnitScope<'_>) -> Result<IdentityRecord, ClientError> {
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

/// The in-unit writer check of a manifest: its writer is listed in the newest own device list this
/// device accepted and the signature verifies under that entry's DSK (else `E_CORE_INPUT`), and the
/// entry is not revoked (else `E_CORE_WRITER_REVOKED`).
fn check_writer(
    rec: &IdentityRecord,
    writer: &[u8; 16],
    signed: &[u8],
    sig: &[u8; 64],
) -> Result<(), ClientError> {
    let accepted = DeviceList::decode(&rec.device_list).map_err(|_| malformed(schema::IDENTITY))?;
    let entry = accepted
        .lookup(&DeviceId::from_bytes(*writer))
        .ok_or_else(|| input("the manifest writer is not a listed device"))?;
    let verified = VerifyingKey::from_bytes(&entry.dsk_pub)
        .is_ok_and(|k| k.verify_strict(signed, &Signature::from_bytes(sig)).is_ok());
    if !verified {
        return Err(input("the manifest signature does not verify"));
    }
    // Only a manifest its revoked writer really signed is told apart.
    if entry.revoked_at.is_some() {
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
    entry: Zeroizing<Vec<u8>>,
}

fn blob16(v: Option<Vec<u8>>) -> Result<Option<[u8; 16]>, ()> {
    v.map(|b| <[u8; 16]>::try_from(b.as_slice()).map_err(|_| ()))
        .transpose()
}

/// The un-archived live and shared rows, in `(group_id, seq)` order, as many as fit `limit` bytes
/// of plaintext (at least one, which must fit the largest bucket).
fn take_rows(c: &rusqlite::Connection, limit: usize) -> Result<Vec<Row>, ClientError> {
    let mut stmt = c
        .prepare(
            "SELECT m.group_id, g.target_id, m.epoch, m.seq, m.sender_user, m.sender_device, \
             m.recv_ts, m.envelope, m.provenance, m.shared_by FROM app_messages m \
             JOIN app_groups g ON g.group_id = m.group_id \
             WHERE m.archived = 0 AND m.status = 0 AND m.envelope IS NOT NULL \
             AND m.provenance IN (0, 2) AND m.sender_user IS NOT NULL \
             ORDER BY m.group_id, m.seq",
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
        let sender_user = blob16(get(4)?).map_err(|_| broken())?.ok_or_else(broken)?;
        let sender_device = blob16(get(5)?).map_err(|_| broken())?.ok_or_else(broken)?;
        let envelope = Zeroizing::new(get(7)?.ok_or_else(broken)?);
        let shared_by = blob16(get(9)?).map_err(|_| broken())?;
        let (epoch, seq, recv_ts, provenance) = (int(2)?, int(3)?, int(6)?, int(8)?);
        let mut e = Encoder::with_capacity(envelope.len() + 128);
        e.array(10)
            .bytes(&group_id)
            .bytes(&channel_id)
            .uint(epoch)
            .uint(seq)
            .bytes(&sender_user)
            .bytes(&sender_device)
            .uint(recv_ts)
            .bytes(&envelope)
            .uint(provenance)
            .opt_bytes(shared_by.as_ref().map(<[u8; 16]>::as_slice));
        let entry = Zeroizing::new(e.into_vec());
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
            entry,
        });
    }
    Ok(out)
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

/// `"dilla archive v2" || device_id || chunk_seq (8 bytes, big-endian)`.
fn chunk_aad(device: &[u8; 16], chunk_seq: u64) -> [u8; 40] {
    let mut a = [0u8; 40];
    a[..16].copy_from_slice(CHUNK_DOMAIN);
    a[16..32].copy_from_slice(device);
    a[32..].copy_from_slice(&chunk_seq.to_be_bytes());
    a
}

impl ClientCore {
    /// Builds this device's next archive chunk (protocol/06 § Archive) and returns
    /// `[chunk_seq, stored]` for `PUT /v1/backups/2/{chunk_seq}`, or `None` when no row waits.
    ///
    /// It takes the un-archived ok rows with an envelope, live (provenance 0) or shared (2), in
    /// `(group_id, seq)` order, as many as fit `max_plain` bytes of plaintext (at most 4 MiB; a
    /// first row past a smaller budget goes alone). A restored row (provenance 1) is never taken.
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
            for r in &rows {
                pending.array(2).bytes(&r.group_id).uint(r.seq);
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
                    for _ in 0..n {
                        d.array(2)?;
                        let group: [u8; 16] = d.bytes_exact()?;
                        let s = d.uint()?;
                        if !fits(s) {
                            return Err(bad("seq in range"));
                        }
                        rows.push((group, s));
                    }
                    Ok((seq, rows))
                });
                let Ok((seq, rows)) = pending else {
                    return Ok(Err(malformed(PENDING)));
                };
                if seq != chunk_seq {
                    return Ok(Err(input("no chunk was built at this chunk_seq")));
                }
                let mut stmt = c.prepare(
                    "UPDATE app_messages SET archived = 1 WHERE group_id = ?1 AND seq = ?2",
                )?;
                for (group, s) in &rows {
                    stmt.execute(rusqlite::params![group.as_slice(), *s as i64])?;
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
