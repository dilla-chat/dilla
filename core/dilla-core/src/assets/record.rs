//! The asset envelope and its records (protocol/04 § Asset envelope): the codec, in the decoding
//! order protocol/04 fixes, and the bytes a record's signature covers.

use super::AssetError;
use super::meta::{AssetMeta, RawMeta};
use super::picture::{ASSET_KIND_AVATAR, AssetScope, MAX_RECORDS_REQUEST};
use crate::cbor::{Decoder, Encoder, decode_strict};

/// The asset envelope's `v`.
pub const ENVELOPE_V: u64 = 1;
/// A snapshot part carries at most 48 records.
pub const MAX_RECORDS_PER_PART: usize = 48;
/// A snapshot has at most 64 parts.
pub const MAX_PARTS: u32 = 64;

const OP_ADD: u64 = 0;
const OP_REMOVE: u64 = 1;
const OP_SNAPSHOT: u64 = 2;
const OP_REQUEST: u64 = 3;
const OP_RECORDS_REQUEST: u64 = 4;
const OP_RECORDS: u64 = 5;

/// Whether wire 10 knows asset kind `kind`: 0 sound, 1 server icon, 2 profile picture, 3 custom
/// emoji. Kinds 4 and up are refused (`E_ASSET_KIND`).
fn known_kind(kind: u64) -> bool {
    kind <= u64::from(super::emoji::ASSET_KIND_EMOJI)
}

/// An asset record: `[asset_id, kind, blob_id, key, nonce, size, meta, uploader_device,
/// created_ms, sig]`. `sig` is Ed25519 under the uploader device's DSK over `signing_bytes`.
#[derive(Clone, PartialEq, Eq)]
pub struct AssetRecord {
    pub asset_id: [u8; 16],
    pub kind: u8,
    pub blob_id: [u8; 32],
    pub key: [u8; 32],
    pub nonce: [u8; 12],
    pub size: u64,
    pub meta: AssetMeta,
    pub uploader_device: [u8; 16],
    pub created_ms: u64,
    pub sig: [u8; 64],
}

/// Never prints the key, the nonce or the name: a record is E2EE content.
impl core::fmt::Debug for AssetRecord {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AssetRecord")
            .field("kind", &self.kind)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// The six ops of the asset envelope.
/// `Debug` is written by hand below: it never prints a user id.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // An add carries its whole record; one op is decoded per row.
pub enum AssetOp {
    /// Op 0: one record, sent by its uploader's device.
    Add(AssetRecord),
    /// Op 1: a hint that a reference was deleted. `user` is the owner of a profile picture
    /// (kind 2) and is present exactly then: the body is `[asset_id, 2, user_id]`, and `[asset_id,
    /// kind]` for every other kind.
    Remove {
        asset_id: [u8; 16],
        kind: u8,
        user: Option<[u8; 16]>,
    },
    /// Op 2: one part of a snapshot of the sender's catalog, sent in group epoch `epoch`.
    Snapshot {
        epoch: u64,
        part: u32,
        parts: u32,
        records: Vec<AssetRecord>,
    },
    /// Op 3: a snapshot request from the device `for_device`.
    Request { for_device: [u8; 16] },
    /// Op 4 (wire 9): a request for the profile-picture records of 1 to 48 distinct users;
    /// `kind` is 2.
    RecordsRequest { kind: u8, users: Vec<[u8; 16]> },
    /// Op 5 (wire 9): 1 to 48 profile-picture records, the answer to an op 4.
    Records { records: Vec<AssetRecord> },
}

/// Never prints a user id (a remove's owner, a request's users), a device id or an `asset_id`:
/// only the op, the kind and the counts. A record prints as `AssetRecord`'s redacted `Debug`.
impl core::fmt::Debug for AssetOp {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Add(r) => f.debug_tuple("Add").field(r).finish(),
            Self::Remove { kind, user, .. } => f
                .debug_struct("Remove")
                .field("kind", kind)
                .field("names_owner", &user.is_some())
                .finish_non_exhaustive(),
            Self::Snapshot {
                epoch,
                part,
                parts,
                records,
            } => f
                .debug_struct("Snapshot")
                .field("epoch", epoch)
                .field("part", part)
                .field("parts", parts)
                .field("records", &records.len())
                .finish(),
            Self::Request { .. } => f.debug_struct("Request").finish_non_exhaustive(),
            Self::RecordsRequest { kind, users } => f
                .debug_struct("RecordsRequest")
                .field("kind", kind)
                .field("users", &users.len())
                .finish(),
            Self::Records { records } => f
                .debug_struct("Records")
                .field("records", &records.len())
                .finish(),
        }
    }
}

/// The record's first nine elements, in place: what the signature covers after its context and
/// community.
pub(super) fn encode_unsigned(r: &AssetRecord, e: &mut Encoder) {
    e.bytes(&r.asset_id)
        .uint(u64::from(r.kind))
        .bytes(&r.blob_id)
        .bytes(&r.key)
        .bytes(&r.nonce)
        .uint(r.size);
    r.meta.encode_into(e);
    e.bytes(&r.uploader_device).uint(r.created_ms);
}

impl AssetRecord {
    pub(super) fn encode_into(&self, e: &mut Encoder) {
        e.array(10);
        encode_unsigned(self, e);
        e.bytes(&self.sig);
    }

    /// The record alone, as it is stored and as a snapshot carries it.
    pub fn encode(&self) -> Vec<u8> {
        let mut e = Encoder::new();
        self.encode_into(&mut e);
        e.into_vec()
    }

    /// A record on its own (a stored one), with every decode rule of an envelope's.
    pub fn decode(bytes: &[u8]) -> Result<Self, AssetError> {
        let raw = decode_strict(bytes, |d| Ok(RawRecord::decode(d)))
            .map_err(|_| AssetError::Structure)??;
        raw.into_checked()
    }
}

/// What `sig` signs: the deterministic CBOR of the eleven-element array `["dilla asset v1",
/// community_id, asset_id, kind, blob_id, key, nonce, size, meta, uploader_device, created_ms]`,
/// the record's first nine elements in place, not nested (protocol/04 § Asset envelope). The
/// community scope of `signing_bytes_in`.
pub fn signing_bytes(community: &[u8; 16], r: &AssetRecord) -> Vec<u8> {
    super::signing_bytes_in(&AssetScope::Community(*community), r)
}

/// The envelope `[v, op, body]` of `op`, unpadded (MLS pads application data).
pub fn encode_op(op: &AssetOp) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(3).uint(ENVELOPE_V);
    match op {
        AssetOp::Add(r) => {
            e.uint(OP_ADD);
            r.encode_into(&mut e);
        }
        AssetOp::Remove {
            asset_id,
            kind,
            user,
        } => {
            // A profile picture's remove names its owner, and no other kind's does: `decode_op`
            // refuses anything else (`E_ASSET_STRUCTURE`), so no caller may build one.
            debug_assert_eq!(
                user.is_some(),
                *kind == ASSET_KIND_AVATAR,
                "a kind-2 remove names its owner, and only a kind-2 remove does"
            );
            e.uint(OP_REMOVE)
                .array(if user.is_some() { 3 } else { 2 })
                .bytes(asset_id)
                .uint(u64::from(*kind));
            if let Some(user) = user {
                e.bytes(user);
            }
        }
        AssetOp::Snapshot {
            epoch,
            part,
            parts,
            records,
        } => {
            e.uint(OP_SNAPSHOT)
                .array(4)
                .uint(*epoch)
                .uint(u64::from(*part))
                .uint(u64::from(*parts))
                .array(records.len());
            for r in records {
                r.encode_into(&mut e);
            }
        }
        AssetOp::Request { for_device } => {
            e.uint(OP_REQUEST).array(1).bytes(for_device);
        }
        AssetOp::RecordsRequest { kind, users } => {
            e.uint(OP_RECORDS_REQUEST)
                .array(2)
                .uint(u64::from(*kind))
                .array(users.len());
            for u in users {
                e.bytes(u);
            }
        }
        AssetOp::Records { records } => {
            e.uint(OP_RECORDS).array(records.len());
            for r in records {
                r.encode_into(&mut e);
            }
        }
    }
    e.into_vec()
}

/// A record as it is decoded, before the snapshot, kind and meta rules run.
struct RawRecord {
    asset_id: [u8; 16],
    kind: u64,
    blob_id: [u8; 32],
    key: [u8; 32],
    nonce: [u8; 12],
    size: u64,
    /// A known kind's meta, whose shape is structure; another kind's meta is skipped, and the
    /// kind is refused after the structure and snapshot checks.
    meta: RawMeta,
    uploader_device: [u8; 16],
    created_ms: u64,
    sig: [u8; 64],
}

impl RawRecord {
    fn decode(d: &mut Decoder<'_>) -> Result<Self, AssetError> {
        let s = |_| AssetError::Structure;
        d.array(10).map_err(s)?;
        let asset_id = d.bytes_exact::<16>().map_err(s)?;
        let kind = d.uint().map_err(s)?;
        let blob_id = d.bytes_exact::<32>().map_err(s)?;
        let key = d.bytes_exact::<32>().map_err(s)?;
        let nonce = d.bytes_exact::<12>().map_err(s)?;
        let size = d.uint().map_err(s)?;
        let meta = RawMeta::decode(kind, d)?;
        Ok(Self {
            asset_id,
            kind,
            blob_id,
            key,
            nonce,
            size,
            meta,
            uploader_device: d.bytes_exact::<16>().map_err(s)?,
            created_ms: d.uint().map_err(s)?,
            sig: d.bytes_exact::<64>().map_err(s)?,
        })
    }

    fn check_kind(&self) -> Result<(), AssetError> {
        if known_kind(self.kind) && !matches!(self.meta, RawMeta::Other) {
            Ok(())
        } else {
            Err(AssetError::Kind)
        }
    }

    fn into_checked(self) -> Result<AssetRecord, AssetError> {
        self.check_kind()?;
        let meta = self.meta.into_checked(self.size)?;
        Ok(AssetRecord {
            asset_id: self.asset_id,
            // Below 4 after `check_kind`.
            kind: self.kind as u8,
            blob_id: self.blob_id,
            key: self.key,
            nonce: self.nonce,
            size: self.size,
            meta,
            uploader_device: self.uploader_device,
            created_ms: self.created_ms,
            sig: self.sig,
        })
    }
}

#[allow(clippy::large_enum_variant)] // Transient, one per decode.
enum RawOp {
    Add(RawRecord),
    Remove {
        asset_id: [u8; 16],
        kind: u64,
        user: Option<[u8; 16]>,
    },
    Snapshot {
        epoch: u64,
        part: u64,
        parts: u64,
        records: Vec<RawRecord>,
    },
    Request {
        for_device: [u8; 16],
    },
    RecordsRequest {
        kind: u64,
        users: Vec<[u8; 16]>,
    },
    Records(Vec<RawRecord>),
}

/// Decodes an asset envelope, refusing in protocol/04's order: `E_ASSET_STRUCTURE` (not
/// deterministic CBOR, the wrong shape anywhere, every record included; an op 4 or 5 of 0 or over
/// 48 entries, an op 4 naming a user twice; a remove whose `user_id` is not there exactly for kind
/// 2), then `E_ASSET_SNAPSHOT` (over 64 parts, a part not below `parts`, over 48 records), then
/// `E_ASSET_KIND` (a record or a remove of a kind other than 0 to 3, a snapshot record of kind 2,
/// an op 4 or op 5 of a kind other than 2), then `E_ASSET_META` (a meta outside its limits).
/// Signatures and the reference list are receiver rules (`client::assets`), not decode rules.
pub fn decode_op(b: &[u8]) -> Result<AssetOp, AssetError> {
    let raw = decode_strict(b, |d| Ok(decode_raw(d))).map_err(|_| AssetError::Structure)??;
    match raw {
        RawOp::Add(r) => Ok(AssetOp::Add(r.into_checked()?)),
        RawOp::Remove {
            asset_id,
            kind,
            user,
        } => {
            if !known_kind(kind) {
                return Err(AssetError::Kind);
            }
            Ok(AssetOp::Remove {
                asset_id,
                // Below 3 after the check.
                kind: kind as u8,
                user,
            })
        }
        RawOp::Snapshot {
            epoch,
            part,
            parts,
            records,
        } => {
            if parts > u64::from(MAX_PARTS) || part >= parts || records.len() > MAX_RECORDS_PER_PART
            {
                return Err(AssetError::Snapshot);
            }
            for r in &records {
                r.check_kind()?;
                // A snapshot carries sounds and the icon; profile pictures come by op 4 and 5.
                if r.kind == u64::from(ASSET_KIND_AVATAR) {
                    return Err(AssetError::Kind);
                }
            }
            let records = records
                .into_iter()
                .map(RawRecord::into_checked)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(AssetOp::Snapshot {
                epoch,
                // Both below 65 after the check above.
                part: part as u32,
                parts: parts as u32,
                records,
            })
        }
        RawOp::Request { for_device } => Ok(AssetOp::Request { for_device }),
        RawOp::RecordsRequest { kind, users } => {
            if kind != u64::from(ASSET_KIND_AVATAR) {
                return Err(AssetError::Kind);
            }
            Ok(AssetOp::RecordsRequest {
                kind: ASSET_KIND_AVATAR,
                users,
            })
        }
        RawOp::Records(records) => {
            for r in &records {
                r.check_kind()?;
                if r.kind != u64::from(ASSET_KIND_AVATAR) {
                    return Err(AssetError::Kind);
                }
            }
            Ok(AssetOp::Records {
                records: records
                    .into_iter()
                    .map(RawRecord::into_checked)
                    .collect::<Result<_, _>>()?,
            })
        }
    }
}

/// The structure pass. A failure is reported as the inner `Err`, so `decode_strict`'s own error
/// (trailing bytes, non-minimal heads) and a shape error are both `E_ASSET_STRUCTURE`.
fn decode_raw(d: &mut Decoder<'_>) -> Result<RawOp, AssetError> {
    let s = |_| AssetError::Structure;
    d.array(3).map_err(s)?;
    if d.uint().map_err(s)? != ENVELOPE_V {
        return Err(AssetError::Structure);
    }
    let op = d.uint().map_err(s)?;
    Ok(match op {
        OP_ADD => RawOp::Add(RawRecord::decode(d)?),
        OP_REMOVE => {
            let n = d.array_len().map_err(s)?;
            if n != 2 && n != 3 {
                return Err(AssetError::Structure);
            }
            let asset_id = d.bytes_exact::<16>().map_err(s)?;
            let kind = d.uint().map_err(s)?;
            // A profile picture's remove names its owner; no other kind's does.
            if (n == 3) != (kind == u64::from(ASSET_KIND_AVATAR)) {
                return Err(AssetError::Structure);
            }
            let user = if n == 3 {
                Some(d.bytes_exact::<16>().map_err(s)?)
            } else {
                None
            };
            RawOp::Remove {
                asset_id,
                kind,
                user,
            }
        }
        OP_SNAPSHOT => {
            d.array(4).map_err(s)?;
            let epoch = d.uint().map_err(s)?;
            let part = d.uint().map_err(s)?;
            let parts = d.uint().map_err(s)?;
            let n = d.array_len().map_err(s)?;
            // Bounded by the input (`array_len`); a part over 48 records is refused after the
            // structure pass, as protocol/04 orders it.
            let mut records = Vec::with_capacity(n.min(MAX_RECORDS_PER_PART + 1));
            for _ in 0..n {
                records.push(RawRecord::decode(d)?);
            }
            RawOp::Snapshot {
                epoch,
                part,
                parts,
                records,
            }
        }
        OP_REQUEST => {
            d.array(1).map_err(s)?;
            RawOp::Request {
                for_device: d.bytes_exact::<16>().map_err(s)?,
            }
        }
        OP_RECORDS_REQUEST => {
            d.array(2).map_err(s)?;
            let kind = d.uint().map_err(s)?;
            let n = d.array_len().map_err(s)?;
            if !(1..=MAX_RECORDS_REQUEST).contains(&n) {
                return Err(AssetError::Structure);
            }
            let mut users: Vec<[u8; 16]> = Vec::with_capacity(n);
            for _ in 0..n {
                let user = d.bytes_exact::<16>().map_err(s)?;
                if users.contains(&user) {
                    return Err(AssetError::Structure);
                }
                users.push(user);
            }
            RawOp::RecordsRequest { kind, users }
        }
        OP_RECORDS => {
            let n = d.array_len().map_err(s)?;
            if !(1..=MAX_RECORDS_REQUEST).contains(&n) {
                return Err(AssetError::Structure);
            }
            let mut records = Vec::with_capacity(n);
            for _ in 0..n {
                records.push(RawRecord::decode(d)?);
            }
            RawOp::Records(records)
        }
        _ => return Err(AssetError::Structure),
    })
}
