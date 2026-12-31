//! Wire 8: the server assets group's catalog (spec § 3, protocol/04 § Asset envelope).
//!
//! The core keeps one catalog per community: the records it accepted, with their keys. A record is
//! accepted only by `accept_record`, which applies every part of receiver rule 2 against two facts
//! the caller supplies, because the core does no I/O:
//! - the community's reference lists (`asset_refs_ingest`, from `GET …/assets?kind=0`, `?kind=1`
//!   and `?kind=3`), the authority on what a sound, the icon or a custom emoji may be;
//! - the uploader's signed device-list history (`asset_history_ingest`), when the cached list does
//!   not settle the add-time key validity.
//!
//! A record that needs a fact the core does not hold yet is **parked**: one whose reference this
//! device has not read (or read before it was confirmed) waits for the next list, and one whose
//! uploader's history is not held waits for it (fail closed: a joiner that cannot get the history
//! keeps it parked). A record that fails a rule is dropped silently; the debug counter
//! `asset_dropped` counts it and nothing is logged with ids.
//!
//! A sound's name and icon can be edited (`edits`): the instance lists the sealed edits, and a taken
//! one is laid over the record where the catalog is read, never written into it.

use super::error::{E_CORE_INPUT, E_CORE_LIMIT, E_CORE_NOT_FOUND, E_CORE_STATE, E_CORE_STORAGE};
use super::groups::{STATE_ACTIVE, checked};
use super::{ClientCore, ClientError, schema, wire};
use crate::assets::{
    AAD_ASSET_MLS, ASSET_KIND_AVATAR, ASSET_KIND_EMOJI, ASSET_KIND_ICON, ASSET_KIND_SOUND,
    AssetEdit, AssetError, AssetMeta, AssetOp, AssetRecord, AssetScope, EditPlace, MAX_DURATION_MS,
    MAX_ICON_BYTES, MAX_SOUND_STORED, SoundMeta, UPLOAD_CLASS_ASSET, check_asset_id, decode_op,
    derive_asset_id, edit_signing_bytes, encode_op, name_key, normalise_name, record_verifies,
    record_verifies_in, seal_edit, seal_sound,
};
use crate::cbor::{Encoder, decode_strict};
use crate::identity::{DeviceList, Kind};
use crate::ids::DeviceId;
use crate::mls::{DillaGroup, DillaProcessed, DillaProvider, StorageError, UnitScope};
use openmls_traits::OpenMlsProvider;
use openmls_traits::random::OpenMlsRand;
use rusqlite::{OptionalExtension, params};
use std::collections::BTreeSet;

pub(super) mod edits;
pub(super) mod snapshot;

/// The client's refusal of a name the catalog already holds (spec § 3 rule 5).
pub(crate) const E_ASSET_NAME_TAKEN: &str = "E_ASSET_NAME_TAKEN";
/// The client's refusal of its own add whose record every receiver would refuse under the strict
/// add-time key rule (`key_verdict`, `added_at <= created_ts`, no skew window): most often this
/// device's clock ran ahead when it enrolled. The add is not sent, or not kept, and the caller
/// deletes the reference (final review I2).
pub(crate) const E_ASSET_CLOCK: &str = "E_ASSET_CLOCK";
/// The `app_meta` key of the dropped-record debug counter (8 bytes, big-endian).
pub(crate) const ASSET_DROPPED: &str = "asset_dropped";
/// At most this many records wait per community; a flood beyond it is dropped.
const MAX_PARKED: i64 = 1024;
/// At most this many records wait per MLS sender device, the device that sent them, of every
/// kind together (a community holds 48 sounds).
const MAX_PARKED_PER_DEVICE: i64 = 64;
/// At most this many records whose signature could not be verified (the uploader device holds no
/// leaf, or its leaf key does not verify) wait for a reference (`WAIT_REFERENCE`) per MLS sender
/// device, always: before the first list read and after every prune too. Every unverified record
/// is at most one per sender and `blob_id`: only a later record from the same sender replaces it.
/// Every cap is keyed on the MLS-authenticated sender, never on the `uploader_device` the record
/// names (review M1, N1, N2).
///
/// Unverified records waiting for a history behind a confirmed reference naming their uploader
/// device (`WAIT_HISTORY`), and a joiner's snapshot records deferred to its first list read
/// (`WAIT_LIST`), count only against `MAX_PARKED_PER_DEVICE`. So a joiner's snapshot of records
/// from departed devices is not cut to 8 per relaying member (Task 2 review m1, Task 3 fix 1).
const MAX_UNVERIFIED_PER_DEVICE: i64 = 8;
/// A reference list longer than this is refused (`E_CORE_LIMIT`); a community holds 48 sounds.
const MAX_REFS: usize = 4096;
/// `app_asset_parked.waiting`: the record waits for a reference list that holds its reference.
const WAIT_REFERENCE: i64 = 0;
/// `app_asset_parked.waiting`: the record waits for its uploader's device-list history.
const WAIT_HISTORY: i64 = 1;
/// `app_asset_parked.waiting`: a snapshot record a joiner read before its first list read; that
/// read settles it, so it is never judged without the list (Task 3 fix round 1).
pub(super) const WAIT_LIST: i64 = 2;

/// The catalog's tables. Additive, with no schema bump: an older client ignores them.
/// - `app_asset_refs`: the community's reference lists as last read (kinds 0, 1 and 3).
/// - `app_asset_catalog`: the accepted records, one per `asset_id` and one per `blob_id` (rule 4).
/// - `app_asset_parked`: records waiting for a reference list or a device-list history.
/// - `app_asset_outbox`: this device's own records, from `asset_prepare_sound` until confirmed.
pub(super) const ASSETS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS app_asset_refs (
  community_id    BLOB    NOT NULL CHECK (length(community_id) = 16),
  blob_id         BLOB    NOT NULL CHECK (length(blob_id) = 32),
  kind            INTEGER NOT NULL CHECK (kind >= 0),
  uploader_user   BLOB    NOT NULL CHECK (length(uploader_user) = 16),
  uploader_device BLOB    NOT NULL CHECK (length(uploader_device) = 16),
  created_ts      INTEGER NOT NULL CHECK (created_ts >= 0),
  size            INTEGER NOT NULL CHECK (size >= 0),
  confirmed       INTEGER NOT NULL CHECK (confirmed >= 0),
  PRIMARY KEY (community_id, blob_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_asset_catalog (
  community_id    BLOB    NOT NULL CHECK (length(community_id) = 16),
  asset_id        BLOB    NOT NULL CHECK (length(asset_id) = 16),
  blob_id         BLOB    NOT NULL CHECK (length(blob_id) = 32),
  kind            INTEGER NOT NULL CHECK (kind >= 0),
  key             BLOB    NOT NULL CHECK (length(key) = 32),
  nonce           BLOB    NOT NULL CHECK (length(nonce) = 12),
  size            INTEGER NOT NULL CHECK (size >= 0),
  meta_cbor       BLOB    NOT NULL,
  uploader_user   BLOB    NOT NULL CHECK (length(uploader_user) = 16),
  uploader_device BLOB    NOT NULL CHECK (length(uploader_device) = 16),
  created_ms      INTEGER NOT NULL CHECK (created_ms >= 0),
  created_ts      INTEGER NOT NULL CHECK (created_ts >= 0),
  sig             BLOB    NOT NULL CHECK (length(sig) = 64),
  accepted_seq    INTEGER NOT NULL,
  PRIMARY KEY (community_id, asset_id),
  UNIQUE (community_id, blob_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_asset_parked (
  community_id    BLOB    NOT NULL CHECK (length(community_id) = 16),
  record_hash     BLOB    NOT NULL CHECK (length(record_hash) = 32),
  record_cbor     BLOB    NOT NULL,
  blob_id         BLOB    NOT NULL CHECK (length(blob_id) = 32),
  uploader_device BLOB    NOT NULL CHECK (length(uploader_device) = 16),
  sender_device   BLOB    NOT NULL CHECK (length(sender_device) = 16),
  verified        INTEGER NOT NULL CHECK (verified IN (0, 1)),
  uploader_user   BLOB    CHECK (uploader_user IS NULL OR length(uploader_user) = 16),
  waiting         INTEGER NOT NULL CHECK (waiting IN (0, 1, 2)),
  received_at     INTEGER NOT NULL CHECK (received_at >= 0),
  PRIMARY KEY (community_id, record_hash)
) WITHOUT ROWID;
CREATE UNIQUE INDEX IF NOT EXISTS app_asset_parked_unverified
  ON app_asset_parked(community_id, blob_id, sender_device) WHERE verified = 0;
CREATE TABLE IF NOT EXISTS app_asset_outbox (
  asset_id     BLOB    PRIMARY KEY CHECK (length(asset_id) = 16),
  community_id BLOB    NOT NULL CHECK (length(community_id) = 16),
  record_cbor  BLOB    NOT NULL,
  created_at   INTEGER NOT NULL CHECK (created_at >= 0),
  sent         INTEGER NOT NULL DEFAULT 0 CHECK (sent IN (0, 1))
) WITHOUT ROWID;
";

/// One reference of the list: `[blob_id, uploader_user, uploader_device, created_ts, size,
/// confirmed]` (protocol/09 § Server assets), and the kind of the list it came in (`?kind=`).
struct Reference {
    blob_id: [u8; 32],
    uploader_user: [u8; 16],
    uploader_device: [u8; 16],
    created_ts: u64,
    size: u64,
    confirmed: u64,
    kind: u8,
}

/// The community-authored kinds a reference list and the catalog hold: sounds, the icon and, from
/// wire 10, custom emoji. Profile pictures (kind 2) are user-authored and never enter them
/// (`client::avatars`).
fn catalog_kind(kind: u8) -> bool {
    kind == ASSET_KIND_SOUND || kind == ASSET_KIND_ICON || kind == ASSET_KIND_EMOJI
}

fn decode_refs(bytes: &[u8], kind: u8) -> Result<Vec<Reference>, ClientError> {
    decode_strict(bytes, |d| {
        let n = d.array_len()?;
        if n > MAX_REFS {
            return Ok(None);
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(6)?;
            out.push(Reference {
                blob_id: d.bytes_exact()?,
                uploader_user: d.bytes_exact()?,
                uploader_device: d.bytes_exact()?,
                created_ts: d.uint()?,
                size: d.uint()?,
                confirmed: d.uint()?,
                kind,
            });
        }
        Ok(Some(out))
    })
    .map_err(|e| ClientError::new(E_CORE_INPUT, format!("refs_body: {e}")))?
    .ok_or_else(|| ClientError::new(E_CORE_LIMIT, "refs_body"))
}

/// What the group_apply result reports for an assets group (its seventh element):
/// `[community_id, added, hint_remove, requests, snapshot_seen_epoch|null, needs_history,
/// removes]`.
#[derive(Default)]
pub(super) struct ApplyAssets {
    pub community: [u8; 16],
    /// The records accepted, in order.
    pub added: Vec<[u8; 16]>,
    /// The caller re-reads the reference list (spec rule 3): a remove arrived, or a record waits
    /// for a reference this device has not read yet.
    pub hint_remove: bool,
    /// The `for_device` of each snapshot request read.
    pub requests: Vec<[u8; 16]>,
    /// The highest `epoch` of a snapshot part read (Task 3 answers by it).
    pub snapshot_seen_epoch: Option<u64>,
    /// The uploaders whose device-list history a record now waits for, and the editors an accepted
    /// record's edit now waits for.
    pub needs_history: BTreeSet<[u8; 16]>,
    /// `(asset_id, sender_user)` of each remove hint of a sound, for the caller to say who removed
    /// it once the list no longer names it. The sender's word: any member can send one.
    pub removes: Vec<([u8; 16], [u8; 16])>,
}

impl ApplyAssets {
    pub(super) fn merge(&mut self, row: ApplyAssets) {
        self.added.extend(row.added);
        self.hint_remove |= row.hint_remove;
        self.requests.extend(row.requests);
        self.snapshot_seen_epoch = self.snapshot_seen_epoch.max(row.snapshot_seen_epoch);
        self.needs_history.extend(row.needs_history);
        self.removes.extend(row.removes);
    }

    pub(super) fn encode_into(&self, e: &mut Encoder) {
        e.array(7).bytes(&self.community).array(self.added.len());
        for a in &self.added {
            e.bytes(a);
        }
        e.uint(u64::from(self.hint_remove))
            .array(self.requests.len());
        for r in &self.requests {
            e.bytes(r);
        }
        e.opt_uint(self.snapshot_seen_epoch)
            .array(self.needs_history.len());
        for u in &self.needs_history {
            e.bytes(u);
        }
        e.array(self.removes.len());
        for (asset_id, sender_user) in &self.removes {
            e.array(2).bytes(asset_id).bytes(sender_user);
        }
    }
}

/// Where a record ends up after `accept_record`.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Accepted,
    /// The very record is already held: kept as it is, not counted as dropped.
    Held,
    Dropped,
    ParkReference,
    ParkHistory([u8; 16]),
}

/// The key-validity verdict of one list, or of a whole history, for a record or an edit (add-time
/// key validity, protocol/03 § Device list: asset records).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum KeyVerdict {
    Valid,
    Invalid,
    /// The list does not name the device: an older version may.
    Unlisted,
}

/// The one rule for whose signature counts, of a record and of an edit: `verifies` holds under the
/// `dsk_pub` some validated version names for `device` with `added_at <= at`, and no version names
/// it revoked at or before `at`, the instance's time of the add or of the edit. Revocation is
/// permanent, so a later version's `revoked_at` decides over an earlier one that had none: the
/// device's state at `at` is what counts.
fn listing_verdict<'a>(
    lists: impl IntoIterator<Item = &'a DeviceList>,
    device: &[u8; 16],
    at: u64,
    verifies: impl Fn(&[u8; 32]) -> bool,
) -> KeyVerdict {
    let device = DeviceId::from_bytes(*device);
    let mut listed = false;
    let mut added_in_time = false;
    for list in lists {
        let Some(entry) = list.lookup(&device) else {
            continue;
        };
        listed = true;
        if !verifies(&entry.dsk_pub) {
            return KeyVerdict::Invalid;
        }
        if entry.revoked_at.is_some_and(|r| r <= at) {
            return KeyVerdict::Invalid;
        }
        if entry.added_at <= at {
            added_in_time = true;
        }
    }
    match (listed, added_in_time) {
        (false, _) => KeyVerdict::Unlisted,
        (true, true) => KeyVerdict::Valid,
        (true, false) => KeyVerdict::Invalid,
    }
}

/// `listing_verdict` for a record: its `uploader_device`, at the reference's `created_ts`. `scope`
/// is the signature's: a community's for kinds 0, 1 and 3, the user scope for a profile picture
/// (kind 2).
pub(super) fn key_verdict<'a>(
    lists: impl IntoIterator<Item = &'a DeviceList>,
    scope: &AssetScope,
    record: &AssetRecord,
    created_ts: u64,
) -> KeyVerdict {
    listing_verdict(lists, &record.uploader_device, created_ts, |dsk_pub| {
        record_verifies_in(scope, record, dsk_pub)
    })
}

/// The verdict by the signer's whole validated `history` when the caller holds it, which settles it:
/// a device no version names is refused. Without it the one list `held` decides, and a device it
/// does not name, or no list at all, is `Unlisted`: the history may still tell.
pub(super) fn judged_key(
    history: Option<&[DeviceList]>,
    held: impl FnOnce() -> Result<Option<DeviceList>, StorageError>,
    verdict: impl Fn(&[DeviceList]) -> KeyVerdict,
) -> Result<KeyVerdict, StorageError> {
    if let Some(lists) = history {
        return Ok(match verdict(lists) {
            KeyVerdict::Unlisted => KeyVerdict::Invalid,
            v => v,
        });
    }
    Ok(match held()? {
        Some(list) => verdict(&[list]),
        None => KeyVerdict::Unlisted,
    })
}

/// Final review I2: the strict key check every receiver runs (`key_verdict`), run by the uploader on
/// its own signed record against its own accepted device list, so a sound can never be visible to its
/// uploader alone. True when receivers would refuse it. A list this device cannot read decides
/// nothing here (false): receivers then judge it as they would any other record.
fn own_record_refused(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    record: &AssetRecord,
    created_ts: u64,
) -> Result<bool, StorageError> {
    let Some(raw) = schema::meta_get(c, schema::IDENTITY)? else {
        return Ok(false);
    };
    let Ok(identity) = super::identity::IdentityRecord::decode(&raw) else {
        return Ok(false);
    };
    let Ok(list) = DeviceList::decode(&identity.device_list) else {
        return Ok(false);
    };
    Ok(key_verdict(
        [&list],
        &AssetScope::Community(*community),
        record,
        created_ts,
    ) == KeyVerdict::Invalid)
}

/// The reference the list holds for `blob_id`, of whichever catalog kind its list was read as.
fn reference(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    blob_id: &[u8; 32],
) -> Result<Option<Reference>, StorageError> {
    let found = c.query_row(
        "SELECT uploader_user,uploader_device,created_ts,size,confirmed,kind FROM app_asset_refs \
         WHERE community_id=?1 AND blob_id=?2",
        params![community.as_slice(), blob_id.as_slice()],
        |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        },
    )
    .optional()?;
    Ok(
        found.and_then(|(user, device, created_ts, size, confirmed, kind)| {
            let kind = u8::try_from(kind).ok().filter(|k| catalog_kind(*k))?;
            Some(Reference {
                blob_id: *blob_id,
                uploader_user: user.try_into().ok()?,
                uploader_device: device.try_into().ok()?,
                created_ts: created_ts as u64,
                size: size as u64,
                confirmed: confirmed as u64,
                kind,
            })
        }),
    )
}

/// Counts one dropped record (or row) in the `asset_dropped` debug counter. Nothing else is
/// written and nothing is logged.
pub(super) fn count_dropped(c: &rusqlite::Connection) -> Result<(), StorageError> {
    let held = schema::meta_get(c, ASSET_DROPPED)?
        .and_then(|v| <[u8; 8]>::try_from(v.as_slice()).ok())
        .map_or(0, u64::from_be_bytes);
    schema::meta_put(c, ASSET_DROPPED, &held.saturating_add(1).to_be_bytes())
}

pub(super) fn attested_bot(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<bool, StorageError> {
    Ok(super::account_kind::attested_kind(c, user)? == Some(Kind::Bot.as_u8()))
}

/// Receiver rule 2 for one record (spec § 3; rule 1, the MLS sender, and the add's sender binding
/// are the caller's, before this). `history` is the uploader's validated device-list history when
/// the caller holds it; without it the cached signed list decides, and a record whose device that
/// list does not name waits for the history. `fresh` says the reference list was just read, so a
/// missing or unconfirmed reference is final.
fn accept_record(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    record: &AssetRecord,
    history: Option<&[DeviceList]>,
    fresh: bool,
) -> Result<Outcome, StorageError> {
    // `asset_id` is derived from the community and `blob_id`; any other is a malformed record, so
    // no member can claim another member's `asset_id` (protocol/04 § Asset envelope).
    if check_asset_id(community, record).is_err() {
        return Ok(Outcome::Dropped);
    }
    // Rule 4: one entry per `asset_id` and per `blob_id`; the first accepted wins.
    // `Held` means this very record, every field equal (fix round 1, I1): a copy that keeps the
    // genuine `sig` but changes `key`, `meta` or any other field is dropped, so it never counts as
    // snapshot coverage or as carried.
    let held: Option<(AssetRecord, [u8; 16], u64)> = c
        .query_row(
            &format!(
                "SELECT {ENTRY_COLUMNS} FROM app_asset_catalog a \
                 WHERE a.community_id=?1 AND (a.asset_id=?2 OR a.blob_id=?3) LIMIT 1"
            ),
            params![
                community.as_slice(),
                record.asset_id.as_slice(),
                record.blob_id.as_slice()
            ],
            entry_record,
        )
        .optional()?;
    if let Some((stored, _, _)) = held {
        let same = stored.encode() == record.encode();
        return Ok(if same {
            Outcome::Held
        } else {
            Outcome::Dropped
        });
    }
    // The reference list holds `blob_id`, of the same kind, from that device, confirmed.
    let Some(r) = reference(c, community, &record.blob_id)? else {
        return Ok(if fresh {
            Outcome::Dropped
        } else {
            Outcome::ParkReference
        });
    };
    // A sound's reference never carries an icon's record, nor the other way round.
    if r.uploader_device != record.uploader_device || r.kind != record.kind {
        return Ok(Outcome::Dropped);
    }
    if r.confirmed == 0 {
        return Ok(if fresh {
            Outcome::Dropped
        } else {
            Outcome::ParkReference
        });
    }
    // The Bot never holds an asset (spec § Constraints).
    if attested_bot(c, &r.uploader_user)? {
        return Ok(Outcome::Dropped);
    }
    let scope = AssetScope::Community(*community);
    let verdict = judged_key(
        history,
        || Ok(super::trust::trusted_list(c, &r.uploader_user)?.ok()),
        |lists| key_verdict(lists, &scope, record, r.created_ts),
    )?;
    match verdict {
        KeyVerdict::Invalid => Ok(Outcome::Dropped),
        KeyVerdict::Unlisted => Ok(Outcome::ParkHistory(r.uploader_user)),
        KeyVerdict::Valid => {
            insert_entry(c, community, record, &r.uploader_user, r.created_ts)?;
            Ok(Outcome::Accepted)
        }
    }
}

/// The one way into the catalog. An edit of the sound that was listed before its record is judged
/// now (`edits::judge`).
fn insert_entry(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    record: &AssetRecord,
    uploader_user: &[u8; 16],
    created_ts: u64,
) -> Result<(), StorageError> {
    let over = |what: &str| StorageError::Codec(format!("asset record {what} out of range"));
    c.execute(
        "INSERT INTO app_asset_catalog(community_id,asset_id,blob_id,kind,key,nonce,size,meta_cbor,\
         uploader_user,uploader_device,created_ms,created_ts,sig,accepted_seq) \
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,\
         (SELECT COALESCE(MAX(accepted_seq),0)+1 FROM app_asset_catalog))",
        params![
            community.as_slice(),
            record.asset_id.as_slice(),
            record.blob_id.as_slice(),
            i64::from(record.kind),
            record.key.as_slice(),
            record.nonce.as_slice(),
            i64::try_from(record.size).map_err(|_| over("size"))?,
            record.meta.encode(),
            uploader_user.as_slice(),
            record.uploader_device.as_slice(),
            i64::try_from(record.created_ms).map_err(|_| over("created_ms"))?,
            i64::try_from(created_ts).map_err(|_| over("created_ts"))?,
            record.sig.as_slice(),
        ],
    )?;
    edits::judge(c, community, &record.blob_id, None)
}

/// The one way out of the catalog: the entry goes, and the sound's edit with it. `blob_id` finds
/// the edit through the derived `asset_id` of the entry itself.
fn drop_entry(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    asset_id: &[u8; 16],
) -> Result<(), StorageError> {
    let blob_id: Option<[u8; 32]> = c
        .query_row(
            "DELETE FROM app_asset_catalog WHERE community_id=?1 AND asset_id=?2 RETURNING blob_id",
            params![community.as_slice(), asset_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    match blob_id {
        Some(blob_id) => edits::forget(c, community, &blob_id),
        None => Ok(()),
    }
}

/// How a record arrived: the MLS-authenticated device that sent the message carrying it (the
/// uploader for an add, the relaying member for a snapshot), whether its signature verified under
/// the uploader device's member leaf key then, and the row's `recv_ts`. `deferred`: a joiner's
/// snapshot record before its first list read, which waits for that read (`WAIT_LIST`) instead of
/// for a reference or history.
#[derive(Clone, Copy)]
struct Arrival {
    sender: [u8; 16],
    verified: bool,
    received_at: u64,
    deferred: bool,
}

/// Parks `record`. Caps count rows per MLS sender (`arrival.sender`), never per the record's own
/// `uploader_device`. An unverified record is its sender's one unverified row for its `blob_id`,
/// replacing only that sender's earlier one; no sender's row ever displaces another's. Every cap is
/// checked before anything is deleted, and a full community refuses the new row (fail closed): no
/// existing row is evicted. Answers whether it is parked.
fn park(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    record: &AssetRecord,
    arrival: Arrival,
    uploader_user: Option<&[u8; 16]>,
    waiting: i64,
) -> Result<bool, StorageError> {
    let bytes = record.encode();
    let hash = crate::identity::sha256(&bytes);
    let unverified_waiting_reference = |sender: &[u8]| -> Result<i64, StorageError> {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM app_asset_parked WHERE community_id=?1 \
             AND sender_device=?2 AND verified=0 AND waiting=?3",
            params![community.as_slice(), sender, WAIT_REFERENCE],
            |r| r.get(0),
        )?)
    };
    let existing: Option<(i64, i64, Vec<u8>)> = c
        .query_row(
            "SELECT waiting,verified,sender_device FROM app_asset_parked \
             WHERE community_id=?1 AND record_hash=?2",
            params![community.as_slice(), hash.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let exists = existing.is_some();
    // A waiting row that turns into an unverified `WAIT_REFERENCE` row meets that cap too (a
    // deferred snapshot record re-sent before the list read, say); over it, it goes (fail closed).
    if let Some((was, verified, sender)) = existing
        && waiting == WAIT_REFERENCE
        && was != WAIT_REFERENCE
        && verified == 0
        && !arrival.verified
        && unverified_waiting_reference(&sender)? >= MAX_UNVERIFIED_PER_DEVICE
    {
        c.execute(
            "DELETE FROM app_asset_parked WHERE community_id=?1 AND record_hash=?2",
            params![community.as_slice(), hash.as_slice()],
        )?;
        return Ok(false);
    }
    if !exists {
        // The sender's own earlier unverified row for this blob, which this one replaces.
        let replaces: Option<Vec<u8>> = if arrival.verified {
            None
        } else {
            c.query_row(
                "SELECT record_hash FROM app_asset_parked WHERE community_id=?1 AND blob_id=?2 \
                 AND sender_device=?3 AND verified=0",
                params![
                    community.as_slice(),
                    record.blob_id.as_slice(),
                    arrival.sender.as_slice()
                ],
                |r| r.get(0),
            )
            .optional()?
        };
        // Every cap is counted without the row this one replaces, so a replacement cannot move a
        // sender past a cap either (an unverified history row turned into a reference row).
        let other = replaces.as_deref().unwrap_or(&[]);
        let held: i64 = c.query_row(
            "SELECT COUNT(*) FROM app_asset_parked WHERE community_id=?1 AND record_hash<>?2",
            params![community.as_slice(), other],
            |r| r.get(0),
        )?;
        // One cap of 64 over every row of the sender, of every kind together.
        let per_sender: i64 = c.query_row(
            "SELECT COUNT(*) FROM app_asset_parked WHERE community_id=?1 \
             AND sender_device=?2 AND record_hash<>?3",
            params![community.as_slice(), arrival.sender.as_slice(), other],
            |r| r.get(0),
        )?;
        // And of those, at most 8 unverified rows wait for a reference, always.
        let over_reference = !arrival.verified && waiting == WAIT_REFERENCE && {
            let n: i64 = c.query_row(
                "SELECT COUNT(*) FROM app_asset_parked WHERE community_id=?1 \
                 AND sender_device=?2 AND verified=0 AND waiting=?3 AND record_hash<>?4",
                params![
                    community.as_slice(),
                    arrival.sender.as_slice(),
                    WAIT_REFERENCE,
                    other
                ],
                |r| r.get(0),
            )?;
            n >= MAX_UNVERIFIED_PER_DEVICE
        };
        if held >= MAX_PARKED || per_sender >= MAX_PARKED_PER_DEVICE || over_reference {
            return Ok(false);
        }
        if let Some(old) = replaces {
            c.execute(
                "DELETE FROM app_asset_parked WHERE community_id=?1 AND record_hash=?2",
                params![community.as_slice(), old],
            )?;
        }
    }
    c.execute(
        "INSERT INTO app_asset_parked(community_id,record_hash,record_cbor,blob_id,uploader_device,\
         sender_device,verified,uploader_user,waiting,received_at) \
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) \
         ON CONFLICT(community_id,record_hash) DO UPDATE SET \
         uploader_user=excluded.uploader_user,waiting=excluded.waiting,\
         verified=MAX(verified,excluded.verified)",
        params![
            community.as_slice(),
            hash.as_slice(),
            bytes,
            record.blob_id.as_slice(),
            record.uploader_device.as_slice(),
            arrival.sender.as_slice(),
            i64::from(arrival.verified),
            uploader_user.map(|u| u.as_slice()),
            waiting,
            i64::try_from(arrival.received_at).unwrap_or(i64::MAX)
        ],
    )?;
    Ok(true)
}

fn unpark(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    record: &AssetRecord,
) -> Result<(), StorageError> {
    c.execute(
        "DELETE FROM app_asset_parked WHERE community_id=?1 AND record_hash=?2",
        params![
            community.as_slice(),
            crate::identity::sha256(&record.encode()).as_slice()
        ],
    )?;
    Ok(())
}

/// Where `settle` left a record.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Settled {
    /// The catalog holds this very record: accepted now, or already held as it is.
    Holds,
    Parked,
    Dropped,
}

/// One record through `accept_record`, with its outcome written: parked, counted, or reported.
fn settle(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    record: &AssetRecord,
    arrival: Arrival,
    history: Option<&[DeviceList]>,
    fresh: bool,
    out: &mut ApplyAssets,
) -> Result<Settled, StorageError> {
    let parked_or_dropped = |parked: bool| {
        if parked {
            Settled::Parked
        } else {
            Settled::Dropped
        }
    };
    Ok(match accept_record(c, community, record, history, fresh)? {
        Outcome::Accepted => {
            unpark(c, community, record)?;
            out.added.push(record.asset_id);
            // The entry's edit was judged with it, and may wait for its editor's history.
            out.needs_history
                .extend(edits::needs_history(c, community, Some(&record.blob_id))?);
            Settled::Holds
        }
        Outcome::Held => {
            unpark(c, community, record)?;
            Settled::Holds
        }
        Outcome::Dropped => {
            unpark(c, community, record)?;
            count_dropped(c)?;
            Settled::Dropped
        }
        Outcome::ParkReference | Outcome::ParkHistory(_) if arrival.deferred => {
            // The first list read settles it; meanwhile the caller is told to read the list.
            let parked = park(c, community, record, arrival, None, WAIT_LIST)?;
            if parked {
                out.hint_remove = true;
            } else {
                count_dropped(c)?;
            }
            parked_or_dropped(parked)
        }
        Outcome::ParkReference => {
            let parked = park(c, community, record, arrival, None, WAIT_REFERENCE)?;
            if parked {
                out.hint_remove = true;
            } else {
                count_dropped(c)?;
            }
            parked_or_dropped(parked)
        }
        Outcome::ParkHistory(user) => {
            let parked = park(c, community, record, arrival, Some(&user), WAIT_HISTORY)?;
            if parked {
                out.needs_history.insert(user);
            } else {
                count_dropped(c)?;
            }
            parked_or_dropped(parked)
        }
    })
}

/// One kind-4 application row of `group_apply` (protocol/04 receiver rules). Anything that is not
/// a well-formed asset envelope from an authenticated, non-Bot member with the fixed
/// `authenticated_data` and class 5 is dropped whole. Answers what the row contributes to the
/// result, and whether MLS refused it (the group is then reloaded, as for a text row).
pub(super) fn apply_row(
    provider: &DillaProvider,
    u: &UnitScope<'_>,
    group: &mut DillaGroup,
    community: &[u8; 16],
    row: &wire::MessageRow,
) -> Result<(ApplyAssets, bool), ClientError> {
    let mut out = ApplyAssets::default();
    let drop_row = |out: ApplyAssets| -> Result<(ApplyAssets, bool), ClientError> {
        u.with_conn(count_dropped)?;
        Ok((out, false))
    };
    // Every upload into an assets group is class 5 (protocol/02 § Upload class).
    if row.class != Some(UPLOAD_CLASS_ASSET) {
        return drop_row(out);
    }
    let processed = wire::protocol_message(row.blob.as_deref().unwrap_or_default()).and_then(|m| {
        group
            .process_raw_message(provider, m)
            .map_err(ClientError::from)
    });
    let raw = match processed {
        Ok(DillaProcessed::Raw(raw)) => raw,
        Ok(_) => return drop_row(out),
        Err(e) if e.code == E_CORE_STORAGE || e.code == super::error::E_CORE_RELOAD => {
            return Err(e);
        }
        Err(_) => {
            u.with_conn(count_dropped)?;
            return Ok((out, true));
        }
    };
    // Rule 1: the MLS sender is the uploading device, carries the assets group's fixed
    // `authenticated_data`, and is not a Bot (its credential, or the instance's attestation).
    if raw.aad.as_slice() != AAD_ASSET_MLS
        || raw.sender.device_id.as_bytes() != &row.uploader_device
        || raw.sender.kind == Kind::Bot
        || u.with_conn(|c| attested_bot(c, raw.sender.user_id.as_bytes()))?
    {
        return drop_row(out);
    }
    let Ok(op) = decode_op(&raw.plaintext) else {
        return drop_row(out);
    };
    let sender_device = *raw.sender.device_id.as_bytes();
    let received_at = row.recv_ts;
    // Review M1: a record whose signature verifies under its uploader device's member leaf key may
    // wait as one of many; one that cannot be verified here waits only as its sender's one row for
    // its blob (one row per sender per blob).
    let leaf_keys: std::collections::BTreeMap<[u8; 16], [u8; 32]> =
        super::trust::member_devices(group)
            .into_iter()
            .map(|(_, device, dsk)| (device, dsk))
            .collect();
    let verified = |record: &AssetRecord| {
        leaf_keys
            .get(&record.uploader_device)
            .is_some_and(|dsk| record_verifies(community, record, dsk))
    };
    // Wire 9: the users holding a leaf in this group, for the profile-picture rules
    // (`client::avatars`): a record arriving here must name one of them as its owner.
    let member_users: BTreeSet<[u8; 16]> = super::trust::member_devices(group)
        .into_iter()
        .map(|(user, _, _)| user)
        .collect();
    let via = super::avatars::Via::Assets {
        members: &member_users,
        sender_user: *raw.sender.user_id.as_bytes(),
    };
    u.with_conn(|c| {
        match &op {
            // Wire 9: a profile picture never enters the catalog (`client::avatars`). An add comes
            // from its uploader's own device, as every add does.
            AssetOp::Add(record) if record.kind == ASSET_KIND_AVATAR => {
                if record.uploader_device == sender_device {
                    super::avatars::receive(c, record, &via, sender_device, false)?;
                } else {
                    count_dropped(c)?;
                }
            }
            AssetOp::Remove {
                kind: ASSET_KIND_AVATAR,
                user: Some(user),
                ..
            } => super::avatars::remove_hint(c, user, &via)?,
            AssetOp::RecordsRequest { users, .. } => {
                super::avatars::on_request(c, community, row.seq, users, &member_users)?;
            }
            AssetOp::Records { records } => {
                for record in records {
                    super::avatars::receive(c, record, &via, sender_device, true)?;
                }
            }
            AssetOp::Add(record) => {
                // An add comes from its uploader's own device (rule 2).
                if record.uploader_device != sender_device {
                    count_dropped(c)?;
                } else {
                    let arrival = Arrival {
                        sender: sender_device,
                        verified: verified(record),
                        received_at,
                        deferred: false,
                    };
                    let settled = settle(c, community, record, arrival, None, false, &mut out)?;
                    if settled == Settled::Holds {
                        snapshot::on_carried(c, community, &[record.blob_id])?;
                    }
                }
            }
            AssetOp::Snapshot {
                epoch,
                part,
                parts,
                records,
            } => {
                out.snapshot_seen_epoch = Some(*epoch);
                let mut carried = Vec::new();
                // A joiner before its first list read defers what it cannot settle yet; the read
                // judges it against the list (Task 3 fix round 1).
                let deferred = snapshot::defers(c, community)?;
                for record in records {
                    let arrival = Arrival {
                        sender: sender_device,
                        verified: verified(record),
                        received_at,
                        deferred,
                    };
                    if settle(c, community, record, arrival, None, false, &mut out)?
                        == Settled::Holds
                    {
                        carried.push(record.blob_id);
                    }
                }
                snapshot::on_carried(c, community, &carried)?;
                // Spec § 4: a pending answer is cancelled only by a whole snapshot (every part,
                // one sender, one epoch) that covers this device's catalog, and a joiner stops
                // waiting only once its catalog is complete. One hostile member's partial or
                // single-record snapshot silences nobody (security review of Task 3).
                let part = snapshot::Part {
                    sender: sender_device,
                    seq: row.seq,
                    epoch: *epoch,
                    part: *part,
                    parts: *parts,
                };
                snapshot::on_snapshot(c, community, &part, &carried)?;
            }
            // Rule 3: a remove is a hint; the caller re-reads the list.
            AssetOp::Remove { asset_id, kind, .. } => {
                out.hint_remove = true;
                if *kind == ASSET_KIND_SOUND {
                    out.removes
                        .push((*asset_id, *raw.sender.user_id.as_bytes()));
                }
            }
            AssetOp::Request { for_device } => {
                out.requests.push(*for_device);
                snapshot::on_request(c, community, row.seq)?;
            }
        }
        Ok(())
    })?;
    Ok((out, false))
}

/// `[dropped_asset_ids, needs_history_users, complete]` for the community: the uploaders its parked
/// records wait for, and `newly`, whose history something began to wait for in this very call. An
/// edit that waited before is not repeated here: `asset_edits_ingest` reports those.
fn report(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    dropped: &[[u8; 16]],
    newly: BTreeSet<[u8; 16]>,
) -> Result<Vec<u8>, StorageError> {
    let mut users = newly;
    users.extend(awaited_uploaders(c, community)?);
    let complete = snapshot::settle_join(c, community)?;
    let mut e = Encoder::new();
    e.array(3).array(dropped.len());
    for d in dropped {
        e.bytes(d);
    }
    e.array(users.len());
    for u in &users {
        e.bytes(u);
    }
    e.uint(u64::from(complete));
    Ok(e.into_vec())
}

/// The uploaders whose device-list history a parked record of the community waits for.
fn awaited_uploaders(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<BTreeSet<[u8; 16]>, StorageError> {
    let mut stmt = c.prepare(
        "SELECT DISTINCT uploader_user FROM app_asset_parked WHERE community_id=?1 \
         AND waiting=?2 AND uploader_user IS NOT NULL",
    )?;
    stmt.query_map(params![community.as_slice(), WAIT_HISTORY], |r| r.get(0))?
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// Spec § 4: the catalog holds an accepted entry for every live, confirmed reference of the lists
/// as last read, sounds, the icon and the emoji alike (`snapshot::judged_complete` adds that a list
/// read since the join backs it).
pub(super) fn complete(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<bool, StorageError> {
    let missing: i64 = c.query_row(
        "SELECT COUNT(*) FROM app_asset_refs r WHERE r.community_id=?1 AND r.kind IN (?2,?3,?4) \
         AND r.confirmed<>0 AND NOT EXISTS (SELECT 1 FROM app_asset_catalog a \
         WHERE a.community_id=r.community_id AND a.blob_id=r.blob_id)",
        params![
            community.as_slice(),
            i64::from(ASSET_KIND_SOUND),
            i64::from(ASSET_KIND_ICON),
            i64::from(ASSET_KIND_EMOJI)
        ],
        |r| r.get(0),
    )?;
    Ok(missing == 0)
}

/// `record_hash, record_cbor, received_at, verified, sender_device` of one parked row.
type ParkedRow = (Vec<u8>, Vec<u8>, i64, i64, [u8; 16]);

/// The parked records of `community` (all of them, or `user`'s waiting for a history), decoded
/// with how they arrived; a row that no longer decodes is deleted.
fn parked(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    user: Option<&[u8; 16]>,
) -> Result<Vec<(AssetRecord, Arrival)>, StorageError> {
    let rows: Vec<ParkedRow> = {
        let mut stmt = c.prepare(
            "SELECT record_hash,record_cbor,received_at,verified,sender_device FROM app_asset_parked \
             WHERE community_id=?1 \
             AND (?2 IS NULL OR (waiting=?3 AND uploader_user=?2)) ORDER BY received_at,record_hash",
        )?;
        stmt.query_map(
            params![
                community.as_slice(),
                user.map(|u| u.as_slice()),
                WAIT_HISTORY
            ],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?
        .collect::<Result<_, _>>()?
    };
    let mut out = Vec::with_capacity(rows.len());
    for (hash, bytes, at, verified, sender) in rows {
        match AssetRecord::decode(&bytes) {
            Ok(record) => out.push((
                record,
                Arrival {
                    sender,
                    verified: verified != 0,
                    received_at: at as u64,
                    deferred: false,
                },
            )),
            Err(_) => {
                c.execute(
                    "DELETE FROM app_asset_parked WHERE community_id=?1 AND record_hash=?2",
                    params![community.as_slice(), hash],
                )?;
            }
        }
    }
    Ok(out)
}

/// One stored catalog entry, as `AssetRecord` plus what the catalog keeps beside it.
fn entry_record(r: &rusqlite::Row<'_>) -> rusqlite::Result<(AssetRecord, [u8; 16], u64)> {
    let meta: Vec<u8> = r.get(7)?;
    let bad = |i| {
        rusqlite::Error::FromSqlConversionFailure(
            i,
            rusqlite::types::Type::Blob,
            "asset meta".into(),
        )
    };
    let kind = r.get::<_, i64>(1)? as u8;
    let size = r.get::<_, i64>(5)? as u64;
    let meta = decode_meta(kind, size, &meta).ok_or_else(|| bad(7))?;
    Ok((
        AssetRecord {
            asset_id: r.get(0)?,
            kind,
            blob_id: r.get(2)?,
            key: r.get(3)?,
            nonce: r.get(4)?,
            size,
            meta,
            uploader_device: r.get(6)?,
            created_ms: r.get::<_, i64>(8)? as u64,
            sig: r.get(9)?,
        },
        r.get(10)?,
        r.get::<_, i64>(11)? as u64,
    ))
}

/// A stored entry's meta: a sound's as it always was read, a server icon's or a custom emoji's
/// with every rule of the wire (it passed them on the way in). The catalog never holds another
/// kind.
fn decode_meta(kind: u8, size: u64, bytes: &[u8]) -> Option<AssetMeta> {
    if kind == ASSET_KIND_ICON || kind == ASSET_KIND_EMOJI {
        return AssetMeta::decode(kind, size, bytes).ok();
    }
    if kind != ASSET_KIND_SOUND {
        return None;
    }
    decode_strict(bytes, |d| {
        d.array(4)?;
        Ok(SoundMeta {
            name: d.text()?.to_owned(),
            icon: d.text()?.to_owned(),
            duration_ms: u32::try_from(d.uint()?).unwrap_or(u32::MAX),
            format: u8::try_from(d.uint()?).unwrap_or(u8::MAX),
        })
    })
    .ok()
    .map(AssetMeta::Sound)
}

const ENTRY_COLUMNS: &str = "a.asset_id,a.kind,a.blob_id,a.key,a.nonce,a.size,a.uploader_device,\
     a.meta_cbor,a.created_ms,a.sig,a.uploader_user,a.created_ts";

/// The catalog of `community` in reference-list order (`created_ts`, then `blob_id`); an entry
/// whose reference this device has not read yet (its own, just confirmed) comes last.
pub(super) fn catalog_entries(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<Vec<(AssetRecord, [u8; 16], u64)>, StorageError> {
    let mut stmt = c.prepare(&format!(
        "SELECT {ENTRY_COLUMNS} FROM app_asset_catalog a LEFT JOIN app_asset_refs r \
         ON r.community_id=a.community_id AND r.blob_id=a.blob_id WHERE a.community_id=?1 \
         ORDER BY r.created_ts IS NULL, r.created_ts, a.blob_id, a.accepted_seq"
    ))?;
    let rows = stmt.query_map([community.as_slice()], entry_record)?;
    rows.collect::<Result<_, _>>().map_err(Into::into)
}

/// The catalog's entry `asset_id` of `community` when it is of `kind`.
pub(super) fn catalog_entry(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    asset_id: &[u8; 16],
    kind: u8,
) -> Result<Option<AssetRecord>, StorageError> {
    Ok(c.query_row(
        &format!(
            "SELECT {ENTRY_COLUMNS} FROM app_asset_catalog a \
             WHERE a.community_id=?1 AND a.asset_id=?2 AND a.kind=?3"
        ),
        params![community.as_slice(), asset_id.as_slice(), i64::from(kind)],
        entry_record,
    )
    .optional()?
    .map(|(record, _, _)| record))
}

/// The catalog entry of the community's current icon: `current_icon` over the kind-1 references
/// as last read, then the accepted entry naming that blob. `None` while the list names no confirmed
/// icon, or the catalog holds no entry for the one it names.
pub(super) fn current_icon_entry(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<Option<AssetRecord>, StorageError> {
    let refs: Vec<crate::assets::IconRef> = {
        let mut stmt = c.prepare(
            "SELECT blob_id,created_ts,confirmed FROM app_asset_refs WHERE community_id=?1 \
             AND kind=?2",
        )?;
        stmt.query_map(
            params![community.as_slice(), i64::from(ASSET_KIND_ICON)],
            |r| {
                Ok(crate::assets::IconRef {
                    blob_id: r.get(0)?,
                    created_ts: r.get::<_, i64>(1)?.max(0) as u64,
                    confirmed: r.get::<_, i64>(2)? != 0,
                })
            },
        )?
        .collect::<Result<_, _>>()?
    };
    let Some(blob_id) = crate::assets::current_icon(&refs) else {
        return Ok(None);
    };
    Ok(c.query_row(
        &format!(
            "SELECT {ENTRY_COLUMNS} FROM app_asset_catalog a \
             WHERE a.community_id=?1 AND a.blob_id=?2 AND a.kind=?3"
        ),
        params![
            community.as_slice(),
            blob_id.as_slice(),
            i64::from(ASSET_KIND_ICON)
        ],
        entry_record,
    )
    .optional()?
    .map(|(record, _, _)| record))
}

/// `assets_catalog`'s answer.
fn catalog_answer(c: &rusqlite::Connection, community: &[u8; 16]) -> Result<Vec<u8>, StorageError> {
    let sounds = edits::shown_sounds(c, community)?;
    let mut seen: Vec<String> = Vec::with_capacity(sounds.len());
    let mut e = Encoder::new();
    e.array(sounds.len());
    for sound in &sounds {
        let key = name_key(&sound.name);
        let earlier = seen.iter().filter(|k| **k == key).count() as u64;
        seen.push(key);
        e.array(13)
            .bytes(&sound.record.asset_id)
            .bytes(&sound.record.blob_id)
            .bytes(&sound.record.key)
            .bytes(&sound.record.nonce)
            .uint(sound.record.size)
            .text(&sound.name)
            .text(&sound.icon)
            .uint(u64::from(sound.duration_ms))
            .bytes(&sound.uploader_user)
            .uint(sound.created_ts)
            .uint(if earlier == 0 { 0 } else { earlier + 1 })
            .uint(sound.edit_rev)
            .opt_bytes(sound.editor.as_ref().map(<[u8; 16]>::as_slice));
    }
    Ok(e.into_vec())
}

/// Whether a sound other than `except` shows `name` (compared by `name_key`), or an own sound that
/// is prepared and not sent yet bears it.
fn name_taken(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    name: &str,
    except: Option<&[u8; 16]>,
) -> Result<bool, StorageError> {
    let key = name_key(name);
    let shown = edits::shown_sounds(c, community)?;
    let unsent: Vec<Vec<u8>> = {
        let mut stmt =
            c.prepare("SELECT record_cbor FROM app_asset_outbox WHERE community_id=?1 AND sent=0")?;
        stmt.query_map([community.as_slice()], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };
    // One the catalog holds already counts by the name it shows.
    let unsent = unsent
        .iter()
        .filter_map(|b| AssetRecord::decode(b).ok())
        .filter(|r| !shown.iter().any(|s| s.record.asset_id == r.asset_id))
        .filter_map(|r| r.meta.sound().map(|m| name_key(&m.name)));
    Ok(shown
        .iter()
        .filter(|s| Some(&s.record.asset_id) != except)
        .map(|s| name_key(&s.name))
        .chain(unsent)
        .any(|held| held == key))
}

/// The kind-4 group of `community` this device holds, with its state.
pub(super) fn assets_group(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<Option<([u8; 16], i64)>, StorageError> {
    c.query_row(
        "SELECT group_id,state FROM app_groups WHERE kind=4 AND target_id=?1 AND community_id=?1 \
         AND state<>4",
        [community.as_slice()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(Into::into)
}

impl ClientCore {
    pub(super) fn random_asset<const N: usize>(&self) -> Result<[u8; N], ClientError> {
        self.provider
            .rand()
            .random_array::<N>()
            .map_err(|_| ClientError::new(super::error::E_CORE_MLS, "random failed"))
    }

    /// Creates the community's assets group (kind 4, `target_id` the community): the body of
    /// `POST /v1/groups`, as `group_create` answers it. `policy` is the instance's policy version,
    /// recorded in the binding as for every group.
    pub fn group_create_assets(
        &mut self,
        id: &[u8; 16],
        community: &[u8; 16],
        policy: u64,
        external: &[u8; 32],
    ) -> Result<Vec<u8>, ClientError> {
        let body = self.group_create_kind(
            id,
            Some(community),
            community,
            policy,
            external,
            crate::mls::GroupKind::Assets,
        )?;
        self.assets_joined(id, snapshot::Joined::Created)?;
        Ok(body)
    }

    /// Joins the community's assets group by external commit, as `group_join_external` does a
    /// text group's.
    pub fn group_join_assets_external(
        &mut self,
        id: &[u8; 16],
        community: &[u8; 16],
        policy: u64,
        info_body: &[u8],
        tree_body: &[u8],
    ) -> Result<Vec<u8>, ClientError> {
        let body = self.group_join_kind(
            id,
            Some(community),
            community,
            policy,
            info_body,
            tree_body,
            crate::mls::GroupKind::Assets,
        )?;
        self.assets_joined(id, snapshot::Joined::External)?;
        Ok(body)
    }

    /// Stores the community's reference list of `kind` (`GET …/assets?kind=0` for sounds,
    /// `?kind=1` for the server icon, `?kind=3` for custom emoji), drops every catalog entry of that
    /// kind whose `blob_id` has no live, confirmed reference in it (spec rule 3) with the sound's
    /// edit, and re-checks the parked records of that kind against it: one whose reference is still
    /// missing or unconfirmed is dropped now. The other kinds' references, entries and parked records are left as they
    /// are. Answers `[dropped_asset_ids, needs_history_users, complete]`; `complete` needs all three
    /// kinds' lists read since the join, prune or gap. A kind other than 0, 1 or 3 is
    /// `E_ASSET_KIND` (profile pictures have their own list, `avatar_refs_ingest`).
    pub fn asset_refs_ingest(
        &mut self,
        community: &[u8; 16],
        kind: u8,
        refs_body: &[u8],
        now_ms: u64,
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        checked("now_ms", now_ms)?;
        if !catalog_kind(kind) {
            return Err(ClientError::new(AssetError::Kind.code(), ""));
        }
        let refs = decode_refs(refs_body, kind)?;
        for r in &refs {
            checked("created_ts", r.created_ts)?;
            checked("size", r.size)?;
            checked("confirmed", r.confirmed)?;
        }
        self.write(|_, u| {
            u.with_conn(|c| {
                // A reference deleted and made again names the same bytes: it starts without the old
                // one's edit (protocol/04 § Asset edit).
                for r in &refs {
                    let renewed = reference(c, community, &r.blob_id)?.is_some_and(|old| {
                        (old.created_ts, old.uploader_device) != (r.created_ts, r.uploader_device)
                    });
                    if renewed {
                        edits::forget(c, community, &r.blob_id)?;
                    }
                }
                c.execute(
                    "DELETE FROM app_asset_refs WHERE community_id=?1 AND kind=?2",
                    params![community.as_slice(), i64::from(kind)],
                )?;
                snapshot::mark_list_read(c, community, kind)?;
                for r in &refs {
                    c.execute(
                        "INSERT OR REPLACE INTO app_asset_refs(community_id,blob_id,kind,uploader_user,\
                         uploader_device,created_ts,size,confirmed) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                        params![
                            community.as_slice(),
                            r.blob_id.as_slice(),
                            i64::from(r.kind),
                            r.uploader_user.as_slice(),
                            r.uploader_device.as_slice(),
                            r.created_ts as i64,
                            r.size as i64,
                            r.confirmed as i64
                        ],
                    )?;
                }
                let dropped: Vec<[u8; 16]> = {
                    let mut stmt = c.prepare(
                        "SELECT a.asset_id FROM app_asset_catalog a WHERE a.community_id=?1 AND a.kind=?2 \
                         AND NOT EXISTS (SELECT 1 FROM app_asset_refs r WHERE r.community_id=a.community_id \
                         AND r.blob_id=a.blob_id AND r.kind=a.kind AND r.confirmed<>0) ORDER BY a.accepted_seq",
                    )?;
                    stmt.query_map(params![community.as_slice(), i64::from(kind)], |r| r.get(0))?
                        .collect::<Result<_, _>>()?
                };
                for asset in &dropped {
                    drop_entry(c, community, asset)?;
                }
                if kind == ASSET_KIND_SOUND {
                    edits::forget_unreferenced(c, community)?;
                }
                let mut out = ApplyAssets::default();
                for (record, arrival) in parked(c, community, None)? {
                    if record.kind == kind {
                        settle(c, community, &record, arrival, None, true, &mut out)?;
                    }
                }
                report(c, community, &dropped, out.needs_history)
            })
            .map_err(Into::into)
        })
    }

    /// Validates `user`'s signed device-list history (from version 1, `GET
    /// /v1/users/{user_id}/device-list?after=0`) against the SSK this device trusts for the user,
    /// then judges that user's parked records by add-time key validity against it, and the edits that
    /// wait for it. A history that does not validate changes nothing and is refused with its code; the records stay parked
    /// (fail closed). Answers the same report as `asset_refs_ingest`.
    pub fn asset_history_ingest(
        &mut self,
        community: &[u8; 16],
        user: &[u8; 16],
        history_body: &[u8],
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        self.write(|_, u| {
            let lists =
                u.with_conn(|c| Ok(super::trust::asset_history(c, user, history_body)))??;
            u.with_conn(|c| {
                let mut out = ApplyAssets::default();
                for (record, arrival) in parked(c, community, Some(user))? {
                    settle(
                        c,
                        community,
                        &record,
                        arrival,
                        Some(&lists),
                        false,
                        &mut out,
                    )?;
                }
                edits::judge_by_history(c, community, user, &lists)?;
                // Nothing waits for this history any more.
                out.needs_history.remove(user);
                report(c, community, &[], out.needs_history)
            })
            .map_err(Into::into)
        })
    }

    /// Prepares this device's own sound: a random `key` and `nonce`, the clip sealed under them, the
    /// `asset_id` derived from the community and the sealed blob's `blob_id`, and the record kept unsent
    /// in the asset outbox. Refuses a name `normalise_name`
    /// refuses, an icon over 32 bytes or a duration outside 1 to 10 000 ms (`E_ASSET_META`), a clip
    /// whose ciphertext would pass the 2 MiB cap (`E_CORE_LIMIT`), and a name whose `name_key` the
    /// community's catalog already shows (`E_ASSET_NAME_TAKEN`). Answers `[asset_id, blob_id,
    /// stored]`: the caller `PUT`s `stored` under `blob_id` and confirms it, then calls
    /// `asset_send_add`.
    pub fn asset_prepare_sound(
        &mut self,
        community: &[u8; 16],
        clip: &[u8],
        name: &str,
        icon: &str,
        duration_ms: u32,
        now_ms: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let now = checked("now_ms", now_ms)?;
        let meta_error = || ClientError::new(AssetError::Meta.code(), "");
        let name = normalise_name(name).ok_or_else(meta_error)?;
        if icon.len() > MAX_ICON_BYTES || !(1..=MAX_DURATION_MS).contains(&duration_ms) {
            return Err(meta_error());
        }
        if clip.len().saturating_add(crate::attachment::TAG_LEN) > MAX_SOUND_STORED {
            return Err(ClientError::new(E_CORE_LIMIT, "the clip is too large"));
        }
        if self.read(|c| name_taken(c, community, &name, None))? {
            return Err(ClientError::new(E_ASSET_NAME_TAKEN, ""));
        }
        let sound_key = self.random_asset::<32>()?;
        let nonce = self.random_asset::<12>()?;
        let stored = seal_sound(&sound_key, &nonce, clip);
        let blob_id = crate::attachment::blob_id(&stored);
        // Never random: derived from the community and the blob (protocol/04 § Asset envelope).
        let asset_id = derive_asset_id(community, &blob_id);
        let record = AssetRecord {
            asset_id,
            kind: ASSET_KIND_SOUND,
            blob_id,
            key: sound_key,
            nonce,
            size: clip.len() as u64,
            meta: AssetMeta::Sound(SoundMeta {
                name,
                icon: icon.to_owned(),
                duration_ms,
                format: crate::assets::FORMAT_WAV_PCM16_MONO_48K,
            }),
            uploader_device: own.device_id,
            created_ms: now_ms,
            // Signed by `asset_send_add`.
            sig: [0; 64],
        };
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(
                    "INSERT INTO app_asset_outbox(asset_id,community_id,record_cbor,created_at,sent) \
                     VALUES(?1,?2,?3,?4,0)",
                    params![asset_id.as_slice(), community.as_slice(), record.encode(), now],
                )?;
                Ok(())
            })
            .map_err(Into::into)
        })?;
        let mut e = Encoder::new();
        e.array(3).bytes(&asset_id).bytes(&blob_id).bytes(&stored);
        Ok(e.into_vec())
    }

    /// Signs the prepared record and encrypts its add (op 0) into the community's assets group:
    /// `[group_id, upload_body]`, the body `[epoch, private_message, 5]` of `POST …/message`. The
    /// send gate is text groups' (`trust::send_block`, unchanged): a member leaf with a failed or
    /// changed-key verdict refuses with its code; a pending one does not. When the reference list
    /// already holds the reference, the record must pass the receivers' strict key check at its
    /// `created_ts` (`E_ASSET_CLOCK` otherwise, and nothing is sent; the caller deletes the
    /// reference).
    pub fn asset_send_add(&mut self, asset_id: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let (community, bytes, sent): ([u8; 16], Vec<u8>, i64) = self
            .read(|c| {
                c.query_row(
                    "SELECT community_id,record_cbor,sent FROM app_asset_outbox WHERE asset_id=?1",
                    [asset_id.as_slice()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(Into::into)
            })?
            .ok_or_else(|| ClientError::new(E_CORE_NOT_FOUND, ""))?;
        if sent != 0 {
            return Err(ClientError::new(E_CORE_STATE, "the add was sent"));
        }
        let mut record = AssetRecord::decode(&bytes)
            .map_err(|_| ClientError::new(E_CORE_STORAGE, "asset outbox record does not decode"))?;
        if record.uploader_device != own.device_id {
            return Err(ClientError::new(
                E_CORE_STORAGE,
                "asset outbox record is not this device's",
            ));
        }
        record.sig = crate::bot::command::sign_ed25519(
            self.signer()?,
            &crate::assets::signing_bytes(&community, &record),
        )
        .map_err(|_| ClientError::new(super::error::E_CORE_MLS, "signing failed"))?;
        let refused = self.read(|c| {
            Ok(match reference(c, &community, &record.blob_id)? {
                Some(r) => own_record_refused(c, &community, &record, r.created_ts)?,
                None => false,
            })
        })?;
        if refused {
            return Err(ClientError::new(
                E_ASSET_CLOCK,
                "receivers would refuse the record's key at its reference time",
            ));
        }
        let signed = record.encode();
        let id = *asset_id;
        self.assets_upload(&community, &AssetOp::Add(record), move |c| {
            c.execute(
                "UPDATE app_asset_outbox SET record_cbor=?2 WHERE asset_id=?1",
                params![id.as_slice(), signed],
            )?;
            Ok(())
        })
    }

    /// The add's `POST …/message` answered `response` (`[seq, franking_tag, recv_ts]`): the own
    /// record enters the catalog and its outbox entry is marked sent. The record must first pass the
    /// receivers' strict key check at the reference's `created_ts` (at `recv_ts` when the list does
    /// not hold the reference yet): otherwise every other member would refuse it, so it does not
    /// enter the catalog either, its outbox entry stays unsent, and the answer is `E_ASSET_CLOCK`
    /// (final review I2). The caller deletes the reference; failing that, the outbox's next retry
    /// refuses again and asks for the delete (`assets_due` action 4). Answers the editors whose
    /// history an edit of the sound waits for: somebody can edit it before this answer is here.
    pub fn asset_send_confirm(
        &mut self,
        asset_id: &[u8; 16],
        response: &[u8],
    ) -> Result<Vec<[u8; 16]>, ClientError> {
        let own = self.own()?;
        let response = wire::decode_send_response(response)?;
        checked("recv_ts", response.recv_ts)?;
        self.write(|_, u| {
            u.with_conn(|c| {
                let row: Option<([u8; 16], Vec<u8>)> = c
                    .query_row(
                        "SELECT community_id,record_cbor FROM app_asset_outbox WHERE asset_id=?1",
                        [asset_id.as_slice()],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((community, bytes)) = row else {
                    return Ok(Err(ClientError::new(E_CORE_NOT_FOUND, "")));
                };
                let Ok(record) = AssetRecord::decode(&bytes) else {
                    return Ok(Err(ClientError::new(E_CORE_STORAGE, "asset outbox record does not decode")));
                };
                if record.sig == [0; 64] {
                    return Ok(Err(ClientError::new(E_CORE_STATE, "the add was not sent")));
                }
                let held = c
                    .query_row(
                        "SELECT 1 FROM app_asset_catalog WHERE community_id=?1 AND (asset_id=?2 OR blob_id=?3)",
                        params![community.as_slice(), asset_id.as_slice(), record.blob_id.as_slice()],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                    .is_some();
                if !held {
                    let created_ts = reference(c, &community, &record.blob_id)?
                        .map_or(response.recv_ts, |r| r.created_ts);
                    if own_record_refused(c, &community, &record, created_ts)? {
                        return Ok(Err(ClientError::new(
                            E_ASSET_CLOCK,
                            "receivers would refuse the record's key at its reference time",
                        )));
                    }
                    insert_entry(c, &community, &record, &own.user_id, created_ts)?;
                }
                c.execute(
                    "UPDATE app_asset_outbox SET sent=1 WHERE asset_id=?1",
                    [asset_id.as_slice()],
                )?;
                // The entry's edit was judged with it, and may wait for its editor's history.
                let editors = edits::needs_history(c, &community, Some(&record.blob_id))?;
                Ok(Ok(editors.into_iter().collect()))
            })?
        })
    }

    /// Drops this device's catalog entry for `asset_id`, a sound's edit with it, and encrypts the remove hint (op 1) into
    /// the community's assets group: `[group_id, upload_body]`. The caller deletes the reference
    /// first (spec § 3, removing a sound). `kind` is the entry's: 0 for a sound, 1 for the server
    /// icon or 3 for a custom emoji; a profile picture's remove is `avatar_send` (`E_ASSET_KIND`
    /// here).
    pub fn asset_send_remove(
        &mut self,
        community: &[u8; 16],
        asset_id: &[u8; 16],
        kind: u8,
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        if !catalog_kind(kind) {
            return Err(ClientError::new(AssetError::Kind.code(), ""));
        }
        let (community_id, id) = (*community, *asset_id);
        self.assets_upload(
            community,
            &AssetOp::Remove {
                asset_id: *asset_id,
                kind,
                user: None,
            },
            move |c| {
                drop_entry(c, &community_id, &id)?;
                c.execute(
                    "DELETE FROM app_asset_outbox WHERE asset_id=?1",
                    [id.as_slice()],
                )?;
                Ok(())
            },
        )
    }

    /// Drops this device's prepared add of `asset_id` while it is still unsent: the caller's `PUT` or
    /// confirm failed, so there is nothing to retry and the name it held is free again (the asset
    /// outbox's unsent entries count in `asset_prepare_sound`'s name check). A sent add, or none, is
    /// left alone: answers whether an entry was dropped.
    pub fn asset_discard(&mut self, asset_id: &[u8; 16]) -> Result<bool, ClientError> {
        self.own()?;
        let id = *asset_id;
        self.write(|_, u| {
            u.with_conn(|c| {
                Ok(c.execute(
                    "DELETE FROM app_asset_outbox WHERE asset_id=?1 AND sent=0",
                    [id.as_slice()],
                )? > 0)
            })
            .map_err(Into::into)
        })
    }

    /// The community's catalog: `[[asset_id, blob_id, key, nonce, size, name, icon, duration_ms,
    /// uploader_user, created_ts, suffix, edit_rev, editor_user]]` in reference-list order. `name`
    /// and `icon` are the shown ones: the taken edit's, else the record's (protocol/04 § Asset edit).
    /// `suffix` is 0, or for an entry whose shown name's `name_key` an earlier entry already has, its
    /// place among them from 2 (" (2)", spec rule 5). `edit_rev` is the `rev` the edit list names for
    /// the sound, 0 for none, also while that edit is refused or waits: it is the next edit's
    /// `base_rev`. `editor_user` is who made that very edit, and null unless this device took it.
    pub fn assets_catalog(&self, community: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        self.read(|c| catalog_answer(c, community))
    }

    /// Prepares an edit of a sound: `[rev, sealed]` for `rev = base_rev + 1`, signed by this device
    /// and sealed under a key derived from the record's. The caller `PUT`s `[base_rev, sealed]`, then
    /// reads the edit list: nothing is laid over here before `asset_edits_ingest` has judged it, as
    /// any receiver's. `base_rev` is the catalog's `edit_rev`. After a `409` the edit is prepared
    /// again: `rev` is bound into the bytes. Refuses a name `normalise_name` refuses and an icon over
    /// 32 bytes (`E_ASSET_META`), a sound this device holds no record of (`E_CORE_NOT_FOUND`), a
    /// name another sound shows (`E_ASSET_NAME_TAKEN`; its own does not stand in its way), and a
    /// `base_rev` with no `rev` after it (`E_CORE_INPUT`).
    pub fn asset_prepare_edit(
        &mut self,
        community: &[u8; 16],
        asset_id: &[u8; 16],
        base_rev: u64,
        name: &str,
        icon: &str,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let rev = base_rev.saturating_add(1);
        checked("base_rev", rev)?;
        let meta_error = || ClientError::new(AssetError::Meta.code(), "");
        let name = normalise_name(name).ok_or_else(meta_error)?;
        if icon.len() > MAX_ICON_BYTES {
            return Err(meta_error());
        }
        let record = self
            .read(|c| catalog_entry(c, community, asset_id, ASSET_KIND_SOUND))?
            .ok_or_else(|| ClientError::new(E_CORE_NOT_FOUND, ""))?;
        if self.read(|c| name_taken(c, community, &name, Some(asset_id)))? {
            return Err(ClientError::new(E_ASSET_NAME_TAKEN, ""));
        }
        let place = EditPlace {
            community: *community,
            asset_id: *asset_id,
            rev,
        };
        let sig = crate::bot::command::sign_ed25519(
            self.signer()?,
            &edit_signing_bytes(&place, &name, icon, &own.device_id),
        )
        .map_err(|_| ClientError::new(super::error::E_CORE_MLS, "signing failed"))?;
        let edit = AssetEdit {
            name,
            icon: icon.to_owned(),
            sig,
        };
        let sealed = seal_edit(&record.key, &self.random_asset::<12>()?, &place, &edit)
            .map_err(|e| ClientError::new(e.code(), ""))?;
        let mut e = Encoder::new();
        e.array(2).uint(rev).bytes(&sealed);
        Ok(e.into_vec())
    }

    /// Takes the raw answer of `GET …/asset-edits?kind=0`, read after the sounds' reference list, in
    /// the place of the list held before (protocol/04 § Asset edit, "The list is the current
    /// state"). An answer of another shape is refused whole (`E_CORE_INPUT`) and changes nothing; in
    /// any other each row is judged by itself, and one that fails touches its own sound only. Answers
    /// `[changed, needs_history_users]`: 1 when `assets_catalog` answers otherwise than before, and
    /// every editor whose device-list history an edit waits for (`asset_history_ingest`). The caller
    /// never ingests an answer after that of a read it asked for later.
    pub fn asset_edits_ingest(
        &mut self,
        community: &[u8; 16],
        list: &[u8],
        now_ms: u64,
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        checked("now_ms", now_ms)?;
        let rows = edits::decode_list(list)?;
        self.write(|_, u| {
            u.with_conn(|c| {
                let before = catalog_answer(c, community)?;
                edits::replace(c, community, &rows)?;
                let changed = catalog_answer(c, community)? != before;
                let users = edits::needs_history(c, community, None)?;
                let mut e = Encoder::new();
                e.array(2).uint(u64::from(changed)).array(users.len());
                for user in &users {
                    e.bytes(user);
                }
                Ok(e.into_vec())
            })
            .map_err(Into::into)
        })
    }

    /// Whose device-list history the community's records and edits wait for: `[changed, [[user, version|null], ...]]`,
    /// `version` being that of the list this device trusts for the user. First judges again, by that list, the edits it
    /// may settle now: those that wait, and those refused by a history older than it (`edits::judge_again`); `changed`
    /// is 1 when `assets_catalog` answers otherwise than before. A caller that fetched a user's history in vain need not
    /// fetch it again while the version is the same.
    pub fn asset_histories_due(&mut self, community: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        self.write(|_, u| {
            u.with_conn(|c| {
                let before = catalog_answer(c, community)?;
                edits::judge_again(c, community)?;
                let changed = catalog_answer(c, community)? != before;
                let mut users = awaited_uploaders(c, community)?;
                users.extend(edits::needs_history(c, community, None)?);
                let mut e = Encoder::new();
                e.array(2).uint(u64::from(changed)).array(users.len());
                for user in &users {
                    let held = super::avatars::owner_list(c, user)?;
                    e.array(2)
                        .bytes(user)
                        .opt_uint(held.map(|list| list.unsigned.version));
                }
                Ok(e.into_vec())
            })
            .map_err(Into::into)
        })
    }

    /// Encrypts `op` into the community's assets group as class 5, running `in_unit` in the same
    /// unit: `[group_id, upload_body]`. Refused while the group is not active, while a commit or a
    /// proposal is pending (as a text send is), and by the send gate (`trust::send_block`).
    pub(super) fn assets_upload(
        &mut self,
        community: &[u8; 16],
        op: &AssetOp,
        in_unit: impl Fn(&rusqlite::Connection) -> Result<(), StorageError>,
    ) -> Result<Vec<u8>, ClientError> {
        let (id, state) = self
            .read(|c| assets_group(c, community))?
            .ok_or_else(|| ClientError::new(E_CORE_NOT_FOUND, "no assets group"))?;
        if state != STATE_ACTIVE {
            return Err(ClientError::new(
                E_CORE_STATE,
                format!("group state {state}"),
            ));
        }
        let proposals: i64 = self.read(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM app_proposals WHERE group_id=?1",
                [id.as_slice()],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })?;
        if proposals > 0 {
            return Err(ClientError::new(E_CORE_STATE, "proposals are pending"));
        }
        let plaintext = encode_op(op);
        self.audit_before_send(&id);
        self.retry_reload(&id, |this| {
            let mut group = this
                .take_group(&id)?
                .ok_or_else(|| ClientError::new(E_CORE_NOT_FOUND, ""))?;
            if group.has_pending_commit() {
                this.keep_group(id, group);
                return Err(ClientError::new(E_CORE_STATE, "a commit is pending"));
            }
            match this.read(|c| super::trust::send_block(c, &group, &id)) {
                Ok(None) => {}
                Ok(Some(code)) => {
                    this.keep_group(id, group);
                    return Err(ClientError::new(code, ""));
                }
                Err(e) => {
                    this.keep_group(id, group);
                    return Err(e);
                }
            }
            let result = this.write(|ctx, u| {
                let epoch = group.epoch();
                let signer = ctx
                    .signer
                    .ok_or_else(|| ClientError::new(super::error::E_CORE_NO_IDENTITY, ""))?;
                let message =
                    group.create_raw_message(ctx.provider, signer, &plaintext, AAD_ASSET_MLS)?;
                let mut body = Encoder::new();
                body.array(3)
                    .uint(epoch)
                    .bytes(&wire::tls(&message)?)
                    .uint(UPLOAD_CLASS_ASSET);
                u.with_conn(&in_unit)?;
                Ok(body.into_vec())
            });
            if result.is_ok() {
                this.keep_group(id, group);
            }
            let body = result?;
            let mut e = Encoder::new();
            e.array(2).bytes(&id).bytes(&body);
            Ok(e.into_vec())
        })
    }
}

/// Whether a group row's kind is an assets group's (kind 4).
pub(super) fn is_assets_row(kind: i64) -> bool {
    kind == super::groups::row_kind(crate::mls::GroupKind::Assets)
}
