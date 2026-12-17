//! Wire 9: profile pictures (asset kind 2) and the server icon's prepare and read (kind 1) (spec
//! § Records and key delivery, protocol/04 § Which picture counts).
//!
//! A profile picture is user-authored: one signed record serves every community and DM its owner
//! is in, so it never enters a community's catalog (`client::assets`). It arrives three ways:
//! - an op 0 add from the owner's own device, or an op 5 answer relayed by any member, in a
//!   community's assets group;
//! - a type-9 envelope (the op 0 or op 1 in base64url) from the owner's own device in a DM group.
//!
//! A record is kept only while it counts: the owner's reference list (`avatar_refs_ingest`, from
//! `GET /v1/users/{user_id}/avatar`) names its `blob_id` as the current picture, and its uploader
//! device's key was valid at that reference's `created_ts`. A record that needs a list or a
//! device-list history this device does not hold yet is **parked** (at most one per owner and MLS
//! sender, 4 096 in all) and the caller is told to fetch it (`avatar_take_changes`). Everything that
//! fails a rule is dropped and counted in `asset_dropped`; nothing is logged.
//!
//! This device's own picture: `avatar_prepare` seals and signs it into the outbox,
//! `avatar_confirmed` makes it the current own record once the server confirmed its reference, and
//! `avatar_pending_places` and `avatar_delivered` track which communities and DMs have it, so a
//! crashed send is resent. A DM counts as a place only once this account has posted a message in
//! it (Jonas, 2026-12-15): the server admits the picture to a DM member only then.

use super::assets::{
    KeyVerdict, assets_group, attested_bot, count_dropped, current_icon_entry, key_verdict,
};
use super::error::{E_CORE_INPUT, E_CORE_LIMIT, E_CORE_MLS, E_CORE_NOT_FOUND, E_CORE_STORAGE};
use super::groups::checked;
use super::{ClientCore, ClientError, schema};
use crate::assets::{
    AAD_AVATAR, AAD_ICON, ASSET_KIND_AVATAR, ASSET_KIND_ICON, AssetMeta, AssetOp, AssetRecord,
    AssetScope, AvatarMeta, MAX_PICTURE_STORED, MAX_RECORDS_REQUEST, OwnerRef, PictureMeta,
    decode_op, derive_asset_id, derive_asset_id_in, encode_op, record_counts, record_verifies_in,
    seal_picture, signing_bytes_in,
};
use crate::cbor::{Encoder, decode_strict};
use crate::identity::DeviceList;
use crate::ids::DeviceId;
use crate::mls::StorageError;
use rusqlite::{OptionalExtension, params};
use std::collections::{BTreeMap, BTreeSet};

/// The tables. Additive, with no schema bump: an older client ignores them.
/// - `app_avatar_refs`: each owner's reference list as last read (`confirmed_ts` 0 while pending,
///   which only the owner's own list shows).
/// - `app_avatar_records`: per owner, the one record that counted when it was judged.
/// - `app_avatar_parked`: records waiting for their owner's list (`waiting` 0) or the uploader's
///   device-list history (`waiting` 1); one per owner and MLS sender.
/// - `app_avatar_outbox`: this device's own records. `confirmed_ts` is NULL while the upload is
///   unconfirmed, the instance's confirm time once this device confirmed it (the current own
///   record, which this device sends), and 0 for a record restored from `avatar.record` (another
///   device's: shown and relayed, never sent as this device's own add).
/// - `app_avatar_delivered`: per place (a community id or a DM group id), the `blob_id` this device
///   last delivered there, or NULL for a delivered remove.
/// - `app_avatar_changes`: what `avatar_take_changes` hands the caller next (`what` is one of the
///   `CHANGED` … `ANSWERED` constants; `community_id` and `seq` are a request's, empty and 0 else).
pub(super) const AVATARS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS app_avatar_refs (
  user_id      BLOB    NOT NULL CHECK (length(user_id) = 16),
  blob_id      BLOB    NOT NULL CHECK (length(blob_id) = 32),
  created_ts   INTEGER NOT NULL CHECK (created_ts >= 0),
  confirmed_ts INTEGER NOT NULL CHECK (confirmed_ts >= 0),
  PRIMARY KEY (user_id, blob_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_avatar_records (
  user_id     BLOB PRIMARY KEY CHECK (length(user_id) = 16),
  record_cbor BLOB NOT NULL,
  blob_id     BLOB NOT NULL CHECK (length(blob_id) = 32)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_avatar_parked (
  user_id       BLOB    NOT NULL CHECK (length(user_id) = 16),
  sender_device BLOB    NOT NULL CHECK (length(sender_device) = 16),
  record_cbor   BLOB    NOT NULL,
  waiting       INTEGER NOT NULL CHECK (waiting IN (0, 1)),
  PRIMARY KEY (user_id, sender_device)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_avatar_outbox (
  blob_id      BLOB    PRIMARY KEY CHECK (length(blob_id) = 32),
  record_cbor  BLOB    NOT NULL,
  confirmed_ts INTEGER CHECK (confirmed_ts IS NULL OR confirmed_ts >= 0)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_avatar_delivered (
  place_id BLOB PRIMARY KEY CHECK (length(place_id) = 16),
  blob_id  BLOB CHECK (blob_id IS NULL OR length(blob_id) = 32)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_avatar_changes (
  what         INTEGER NOT NULL CHECK (what BETWEEN 0 AND 4),
  user_id      BLOB    NOT NULL CHECK (length(user_id) = 16),
  community_id BLOB    NOT NULL,
  seq          INTEGER NOT NULL CHECK (seq >= 0),
  PRIMARY KEY (what, user_id, community_id, seq)
) WITHOUT ROWID;
";

/// At most this many records wait, over every owner and sender.
const MAX_PARKED: i64 = 4096;
/// At most this many changes wait for `avatar_take_changes`; past it a change is not recorded (the
/// caller's own timers re-read what it draws).
const MAX_CHANGES: i64 = 4096;
/// An owner's list holds at most two live references; a longer body is refused (`E_CORE_LIMIT`).
const MAX_OWNER_REFS: usize = 64;
/// `app_avatar_parked.waiting`: the record waits for its owner's reference list.
const WAIT_LIST: i64 = 0;
/// `app_avatar_parked.waiting`: the record waits for its uploader's device-list history.
const WAIT_HISTORY: i64 = 1;
/// `app_avatar_changes.what`.
const CHANGED: i64 = 0;
const NEEDS_LIST: i64 = 1;
const NEEDS_HISTORY: i64 = 2;
const REQUEST: i64 = 3;
const ANSWERED: i64 = 4;
/// The `app_meta` key holding the `asset_id` of the own picture this device cleared, while the
/// remove is still to be delivered (`avatar_cleared`).
const OWN_CLEARED: &str = "avatar_own_cleared";
/// `avatar.record` is at most this many bytes (protocol/06 § Section bodies, a setting's value).
const MAX_EXPORT: usize = 1024;

/// What `avatar_send` puts into a community's assets group.
#[derive(Clone, PartialEq, Eq)]
pub enum AvatarSend {
    /// Op 0: this device's current own record.
    Current,
    /// Op 1: the remove of the own picture this device cleared.
    Remove,
    /// Op 5: the records this device holds of these users (1 to 48), answering an op 4.
    Records(Vec<[u8; 16]>),
    /// Op 4: a request for these users' records (1 to 48, distinct).
    Request(Vec<[u8; 16]>),
}

/// Never prints a user id: only the variant and a count.
impl core::fmt::Debug for AvatarSend {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Current => f.write_str("Current"),
            Self::Remove => f.write_str("Remove"),
            Self::Records(u) => write!(f, "Records({} users)", u.len()),
            Self::Request(u) => write!(f, "Request({} users)", u.len()),
        }
    }
}

/// How a record reached this device: the group it came through and its MLS-authenticated sender.
pub(super) enum Via<'a> {
    /// A community's assets group, whose member leaves name `members`.
    Assets {
        members: &'a BTreeSet<[u8; 16]>,
        sender_user: [u8; 16],
    },
    /// A DM group (no community).
    Dm { sender_user: [u8; 16] },
}

/// Where `judge` leaves a record.
enum Outcome {
    /// It counts and is now the owner's held record.
    Accepted,
    /// The owner's held record is this very record.
    Held,
    Dropped,
    ParkList,
    ParkHistory,
}

fn record_owner(record: &AssetRecord) -> Option<[u8; 16]> {
    match &record.meta {
        AssetMeta::Avatar(m) => Some(m.user_id),
        _ => None,
    }
}

/// This device's identity record, when it has one.
fn own_identity(
    c: &rusqlite::Connection,
) -> Result<Option<super::identity::IdentityRecord>, StorageError> {
    Ok(schema::meta_get(c, schema::IDENTITY)?
        .and_then(|raw| super::identity::IdentityRecord::decode(&raw).ok()))
}

/// The device list `owner`'s records are judged against without a history: this account's own
/// accepted list for its own records, the cached signed list for everyone else's.
fn owner_list(
    c: &rusqlite::Connection,
    owner: &[u8; 16],
) -> Result<Option<DeviceList>, StorageError> {
    if let Some(identity) = own_identity(c)?
        && identity.user_id == *owner
    {
        return Ok(DeviceList::decode(&identity.device_list).ok());
    }
    Ok(super::trust::trusted_list(c, owner)?.ok())
}

/// `owner`'s reference list as last read; empty when none was read (or it was empty, a `404`).
fn owner_refs(c: &rusqlite::Connection, owner: &[u8; 16]) -> Result<Vec<OwnerRef>, StorageError> {
    let mut stmt = c.prepare(
        "SELECT blob_id,created_ts,confirmed_ts FROM app_avatar_refs WHERE user_id=?1 \
         ORDER BY blob_id",
    )?;
    stmt.query_map([owner.as_slice()], |r| {
        Ok(OwnerRef {
            blob_id: r.get(0)?,
            created_ts: r.get::<_, i64>(1)?.max(0) as u64,
            confirmed_ts: r.get::<_, i64>(2)?.max(0) as u64,
        })
    })?
    .collect::<Result<_, _>>()
    .map_err(Into::into)
}

/// The owner's held record, decoded; a row that no longer decodes is deleted.
fn held_record(
    c: &rusqlite::Connection,
    owner: &[u8; 16],
) -> Result<Option<AssetRecord>, StorageError> {
    let bytes: Option<Vec<u8>> = c
        .query_row(
            "SELECT record_cbor FROM app_avatar_records WHERE user_id=?1",
            [owner.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    match AssetRecord::decode(&bytes) {
        Ok(record) => Ok(Some(record)),
        Err(_) => {
            c.execute(
                "DELETE FROM app_avatar_records WHERE user_id=?1",
                [owner.as_slice()],
            )?;
            Ok(None)
        }
    }
}

/// The held record of `owner` while it still counts against the list as last read.
fn counting_record(
    c: &rusqlite::Connection,
    owner: &[u8; 16],
) -> Result<Option<AssetRecord>, StorageError> {
    let Some(record) = held_record(c, owner)? else {
        return Ok(None);
    };
    Ok(record_counts(&record, &owner_refs(c, owner)?).then_some(record))
}

fn store_record(c: &rusqlite::Connection, record: &AssetRecord) -> Result<(), StorageError> {
    let owner = record_owner(record).unwrap_or_default();
    c.execute(
        "INSERT OR REPLACE INTO app_avatar_records(user_id,record_cbor,blob_id) VALUES(?1,?2,?3)",
        params![owner.as_slice(), record.encode(), record.blob_id.as_slice()],
    )?;
    Ok(())
}

/// Records one change for `avatar_take_changes`, unless the queue is full.
fn note(
    c: &rusqlite::Connection,
    what: i64,
    user: &[u8; 16],
    request: Option<(&[u8; 16], u64)>,
) -> Result<(), StorageError> {
    let held: i64 = c.query_row("SELECT COUNT(*) FROM app_avatar_changes", [], |r| r.get(0))?;
    if held >= MAX_CHANGES {
        return Ok(());
    }
    let (community, seq): (&[u8], i64) = match request {
        Some((community, seq)) => (community.as_slice(), i64::try_from(seq).unwrap_or(i64::MAX)),
        None => (&[], 0),
    };
    c.execute(
        "INSERT OR IGNORE INTO app_avatar_changes(what,user_id,community_id,seq) VALUES(?1,?2,?3,?4)",
        params![what, user.as_slice(), community, seq],
    )?;
    Ok(())
}

/// Judges one record against what this device holds. `history` is the uploader's validated
/// device-list history when the caller has just read it. `fresh` says the owner's list was just
/// read, so a record it does not make count is final. `trusted` skips the key check: a record this
/// device made, or restored after checking it (`avatar_own_restore`).
fn judge(
    c: &rusqlite::Connection,
    record: &AssetRecord,
    history: Option<&[DeviceList]>,
    fresh: bool,
    trusted: bool,
) -> Result<Outcome, StorageError> {
    let Some(owner) = record_owner(record) else {
        return Ok(Outcome::Dropped);
    };
    if held_record(c, &owner)?.is_some_and(|held| held.encode() == record.encode()) {
        return Ok(Outcome::Held);
    }
    let refs = owner_refs(c, &owner)?;
    // Only the list decides: a record naming anything but its owner's current reference waits for
    // a fresh read (a newer picture this device has not heard of), and after one it is final.
    if !record_counts(record, &refs) {
        return Ok(if fresh {
            Outcome::Dropped
        } else {
            Outcome::ParkList
        });
    }
    // The Bot never holds a picture (spec § Bots keep their tile).
    if attested_bot(c, &owner)? {
        return Ok(Outcome::Dropped);
    }
    if !trusted {
        let created_ts = refs
            .iter()
            .find(|r| r.blob_id == record.blob_id)
            .map_or(0, |r| r.created_ts);
        let verdict = match history {
            Some(lists) => match key_verdict(lists, &AssetScope::User, record, created_ts) {
                KeyVerdict::Unlisted => KeyVerdict::Invalid,
                v => v,
            },
            None => match owner_list(c, &owner)? {
                Some(list) => key_verdict([&list], &AssetScope::User, record, created_ts),
                None => KeyVerdict::Unlisted,
            },
        };
        match verdict {
            KeyVerdict::Invalid => return Ok(Outcome::Dropped),
            KeyVerdict::Unlisted => return Ok(Outcome::ParkHistory),
            KeyVerdict::Valid => {}
        }
    }
    store_record(c, record)?;
    Ok(Outcome::Accepted)
}

/// Parks `record` as `sender`'s one waiting record of its owner, replacing that sender's earlier
/// one. A full table refuses a new row (fail closed): no row is evicted. Answers whether it waits.
fn park(
    c: &rusqlite::Connection,
    owner: &[u8; 16],
    sender: &[u8; 16],
    record: &AssetRecord,
    waiting: i64,
) -> Result<bool, StorageError> {
    let replaces: bool = c
        .query_row(
            "SELECT 1 FROM app_avatar_parked WHERE user_id=?1 AND sender_device=?2",
            params![owner.as_slice(), sender.as_slice()],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !replaces {
        let held: i64 = c.query_row("SELECT COUNT(*) FROM app_avatar_parked", [], |r| r.get(0))?;
        if held >= MAX_PARKED {
            return Ok(false);
        }
    }
    c.execute(
        "INSERT OR REPLACE INTO app_avatar_parked(user_id,sender_device,record_cbor,waiting) \
         VALUES(?1,?2,?3,?4)",
        params![
            owner.as_slice(),
            sender.as_slice(),
            record.encode(),
            waiting
        ],
    )?;
    Ok(true)
}

fn unpark(
    c: &rusqlite::Connection,
    owner: &[u8; 16],
    sender: &[u8; 16],
) -> Result<(), StorageError> {
    c.execute(
        "DELETE FROM app_avatar_parked WHERE user_id=?1 AND sender_device=?2",
        params![owner.as_slice(), sender.as_slice()],
    )?;
    Ok(())
}

/// What `settle` did with one record: whether the owner's shown picture changed, and whether the
/// record was kept (accepted, held or parked) rather than dropped.
struct Settled {
    changed: bool,
    kept: bool,
}

/// One record through `judge`, with its outcome written.
fn settle(
    c: &rusqlite::Connection,
    record: &AssetRecord,
    sender: &[u8; 16],
    history: Option<&[DeviceList]>,
    fresh: bool,
) -> Result<Settled, StorageError> {
    let dropped = Settled {
        changed: false,
        kept: false,
    };
    let Some(owner) = record_owner(record) else {
        count_dropped(c)?;
        return Ok(dropped);
    };
    let waiting = match judge(c, record, history, fresh, false)? {
        Outcome::Accepted => {
            unpark(c, &owner, sender)?;
            return Ok(Settled {
                changed: true,
                kept: true,
            });
        }
        Outcome::Held => {
            unpark(c, &owner, sender)?;
            return Ok(Settled {
                changed: false,
                kept: true,
            });
        }
        Outcome::Dropped => {
            unpark(c, &owner, sender)?;
            count_dropped(c)?;
            return Ok(dropped);
        }
        Outcome::ParkList => WAIT_LIST,
        Outcome::ParkHistory => WAIT_HISTORY,
    };
    if park(c, &owner, sender, record, waiting)? {
        let what = if waiting == WAIT_LIST {
            NEEDS_LIST
        } else {
            NEEDS_HISTORY
        };
        note(c, what, &owner, None)?;
        Ok(Settled {
            changed: false,
            kept: true,
        })
    } else {
        count_dropped(c)?;
        Ok(dropped)
    }
}

/// Receiver rules 1 to 3 for one profile-picture record, then `settle` (rules 4 to 6). `sender` is
/// the MLS-authenticated device whose message carried it; `relayed` marks an op 5 answer, which
/// any member may send. A record failing a rule is dropped and counted.
pub(super) fn receive(
    c: &rusqlite::Connection,
    record: &AssetRecord,
    via: &Via<'_>,
    sender: [u8; 16],
    relayed: bool,
) -> Result<(), StorageError> {
    // Rule 1: kind 2, and the `asset_id` derived in the user scope from the blob.
    let owner = match record_owner(record) {
        Some(owner)
            if record.kind == ASSET_KIND_AVATAR
                && record.asset_id == derive_asset_id_in(&AssetScope::User, &record.blob_id) =>
        {
            owner
        }
        _ => return count_dropped(c),
    };
    let admitted = match via {
        // Rule 2: the owner holds a leaf in this assets group; an add comes from the owner's own
        // device (the caller checked that the sender device is the uploader), an answer from any
        // member.
        Via::Assets {
            members,
            sender_user,
        } => members.contains(&owner) && (relayed || *sender_user == owner),
        // Rule 3: in a DM, only the owner's uploading device sends its record.
        Via::Dm { sender_user } => *sender_user == owner && sender == record.uploader_device,
    };
    if !admitted {
        return count_dropped(c);
    }
    let settled = settle(c, record, &sender, None, false)?;
    // An answer counts as answered only when its record was kept: a dropped one (a signature that
    // does not verify, say) must not end the caller's wait for a real answer.
    if relayed && settled.kept {
        note(c, ANSWERED, &owner, None)?;
    }
    if settled.changed {
        note(c, CHANGED, &owner, None)?;
    }
    Ok(())
}

/// A profile picture's remove (op 1, or a type 9 carrying one): only a hint, so it only makes the
/// caller re-read `user`'s list (`needs_list_users`). In an assets group `user` must hold a leaf;
/// in a DM only `user`'s own device sends it.
pub(super) fn remove_hint(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    via: &Via<'_>,
) -> Result<(), StorageError> {
    let admitted = match via {
        Via::Assets { members, .. } => members.contains(user),
        Via::Dm { sender_user } => sender_user == user,
    };
    if !admitted {
        return count_dropped(c);
    }
    note(c, NEEDS_LIST, user, None)
}

/// Whether this device holds a record of `user` it may answer an op 4 with: its own current or
/// restored record for its own account, a held record that counts for anyone.
fn answerable(c: &rusqlite::Connection, user: &[u8; 16]) -> Result<bool, StorageError> {
    if counting_record(c, user)?.is_some() {
        return Ok(true);
    }
    let own = own_identity(c)?.is_some_and(|i| i.user_id == *user);
    Ok(own && own_sendable(c)?.is_some() || own && own_restored(c)?.is_some())
}

/// An op 4 read at `seq` in `community`'s assets group: the users this device could answer for
/// wait as one request (`avatar_take_changes`); one naming none of them is not recorded. Only a
/// user holding a leaf in that group (`members`) is ever answered for: a record this device holds
/// from another community or a DM must not carry its owner's picture key to people who share no
/// server and no DM with the owner (security review of Task 3).
pub(super) fn on_request(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    seq: u64,
    users: &[[u8; 16]],
    members: &BTreeSet<[u8; 16]>,
) -> Result<(), StorageError> {
    for user in users.iter().filter(|u| members.contains(*u)) {
        if answerable(c, user)? {
            note(c, REQUEST, user, Some((community, seq)))?;
        }
    }
    Ok(())
}

/// A type-9 envelope accepted in a DM group (no community) from `sender_user`'s `sender_device`:
/// its body is the base64url of an op 0 add or op 1 remove of kind 2. Anything else is dropped and
/// counted. The caller refuses a type 9 in any other group before this.
pub(super) fn receive_dm(
    c: &rusqlite::Connection,
    sender_user: [u8; 16],
    sender_device: [u8; 16],
    body: &str,
) -> Result<(), StorageError> {
    use base64::Engine as _;
    let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body) else {
        return count_dropped(c);
    };
    let via = Via::Dm { sender_user };
    match decode_op(&bytes) {
        Ok(AssetOp::Add(record)) => receive(c, &record, &via, sender_device, false),
        Ok(AssetOp::Remove {
            kind: ASSET_KIND_AVATAR,
            user: Some(user),
            ..
        }) => remove_hint(c, &user, &via),
        _ => count_dropped(c),
    }
}

/// Whether a type-9 body is one this device may send: the base64url of its own add (a kind-2
/// record of `user` uploaded by `device`, as a DM receiver requires of the MLS sender) or of
/// `user`'s remove.
pub(super) fn own_dm_body(body: &str, user: &[u8; 16], device: &[u8; 16]) -> bool {
    use base64::Engine as _;
    let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body) else {
        return false;
    };
    match decode_op(&bytes) {
        Ok(AssetOp::Add(record)) => {
            record.kind == ASSET_KIND_AVATAR
                && record_owner(&record) == Some(*user)
                && record.uploader_device == *device
        }
        Ok(AssetOp::Remove {
            kind: ASSET_KIND_AVATAR,
            user: Some(owner),
            ..
        }) => owner == *user,
        _ => false,
    }
}

/// The own record this device confirmed (`avatar_confirmed`), with its confirm time: the one it
/// sends as its own add or type 9.
fn own_sendable(c: &rusqlite::Connection) -> Result<Option<AssetRecord>, StorageError> {
    own_outbox(c, "confirmed_ts>0")
}

/// The own record restored from `avatar.record` (`avatar_own_restore`): shown and relayed only.
fn own_restored(c: &rusqlite::Connection) -> Result<Option<AssetRecord>, StorageError> {
    own_outbox(c, "confirmed_ts=0")
}

fn own_outbox(c: &rusqlite::Connection, filter: &str) -> Result<Option<AssetRecord>, StorageError> {
    let bytes: Option<Vec<u8>> = c
        .query_row(
            &format!(
                "SELECT record_cbor FROM app_avatar_outbox WHERE {filter} \
                 ORDER BY confirmed_ts DESC, blob_id DESC LIMIT 1"
            ),
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(bytes.and_then(|b| AssetRecord::decode(&b).ok()))
}

/// The own record this device stands behind (its confirmed one, else the restored one).
fn own_current(c: &rusqlite::Connection) -> Result<Option<AssetRecord>, StorageError> {
    Ok(match own_sendable(c)? {
        Some(r) => Some(r),
        None => own_restored(c)?,
    })
}

fn cleared(c: &rusqlite::Connection) -> Result<Option<[u8; 16]>, StorageError> {
    Ok(schema::meta_get(c, OWN_CLEARED)?.and_then(|v| v.try_into().ok()))
}

/// Whether `place` is a DM group (a text group with no community) this device holds.
pub(super) fn is_dm(c: &rusqlite::Connection, place: &[u8; 16]) -> Result<bool, StorageError> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM app_groups WHERE group_id=?1 AND kind=0 \
         AND community_id IS NULL)",
        [place.as_slice()],
        |r| r.get(0),
    )?)
}

/// Whether `user` has posted a message (type 0) in group `group`, as this device holds it. The
/// server admits a DM member to `user`'s picture only then (Jonas, 2026-12-15).
pub(super) fn posted_in(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    user: &[u8; 16],
) -> Result<bool, StorageError> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM app_messages WHERE group_id=?1 AND type=0 \
         AND sender_user=?2)",
        params![group.as_slice(), user.as_slice()],
        |r| r.get(0),
    )?)
}

/// `[blob_id, key, nonce, size, meta_cbor]` of a picture record: `meta_cbor` is the six-element
/// picture meta (`PictureMeta::encode`) whatever the kind.
pub(super) fn picture_answer(record: &AssetRecord) -> Option<Vec<u8>> {
    let meta = record.meta.picture()?;
    let mut e = Encoder::new();
    e.array(5)
        .bytes(&record.blob_id)
        .bytes(&record.key)
        .bytes(&record.nonce)
        .uint(record.size)
        .bytes(&meta.encode());
    Some(e.into_vec())
}

/// 1 to 48 distinct users, or `E_CORE_INPUT`.
fn check_users(users: &[[u8; 16]]) -> Result<(), ClientError> {
    let distinct: BTreeSet<&[u8; 16]> = users.iter().collect();
    if users.is_empty() || users.len() > MAX_RECORDS_REQUEST || distinct.len() != users.len() {
        return Err(ClientError::new(E_CORE_INPUT, "1 to 48 distinct users"));
    }
    Ok(())
}

fn bool_pair(a: bool, b: bool) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(2).uint(u64::from(a)).uint(u64::from(b));
    e.into_vec()
}

fn parked_of(
    c: &rusqlite::Connection,
    owner: &[u8; 16],
    waiting: Option<i64>,
) -> Result<Vec<(AssetRecord, [u8; 16])>, StorageError> {
    let rows: Vec<(Vec<u8>, [u8; 16])> = {
        let mut stmt = c.prepare(
            "SELECT record_cbor,sender_device FROM app_avatar_parked WHERE user_id=?1 \
             AND (?2 IS NULL OR waiting=?2) ORDER BY sender_device",
        )?;
        stmt.query_map(params![owner.as_slice(), waiting], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<Result<_, _>>()?
    };
    let mut out = Vec::with_capacity(rows.len());
    for (bytes, sender) in rows {
        match AssetRecord::decode(&bytes) {
            Ok(record) => out.push((record, sender)),
            Err(_) => unpark(c, owner, &sender)?,
        }
    }
    Ok(out)
}

fn waits_for_history(c: &rusqlite::Connection, owner: &[u8; 16]) -> Result<bool, StorageError> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM app_avatar_parked WHERE user_id=?1 AND waiting=?2)",
        params![owner.as_slice(), WAIT_HISTORY],
        |r| r.get(0),
    )?)
}

fn decode_owner_refs(bytes: &[u8]) -> Result<Vec<OwnerRef>, ClientError> {
    decode_strict(bytes, |d| {
        let n = d.array_len()?;
        if n > MAX_OWNER_REFS {
            return Ok(None);
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(3)?;
            out.push(OwnerRef {
                blob_id: d.bytes_exact()?,
                confirmed_ts: d.uint()?,
                created_ts: d.uint()?,
            });
        }
        Ok(Some(out))
    })
    .map_err(|e| ClientError::new(E_CORE_INPUT, format!("list_body: {e}")))?
    .ok_or_else(|| ClientError::new(E_CORE_LIMIT, "list_body"))
}

fn storage(detail: &'static str) -> ClientError {
    ClientError::new(E_CORE_STORAGE, detail)
}

impl ClientCore {
    /// The users holding a leaf in `community`'s assets group (`E_CORE_NOT_FOUND` without one).
    fn assets_member_users(
        &mut self,
        community: &[u8; 16],
    ) -> Result<BTreeSet<[u8; 16]>, ClientError> {
        let (id, _) = self
            .read(|c| assets_group(c, community))?
            .ok_or_else(|| ClientError::new(E_CORE_NOT_FOUND, "no assets group"))?;
        let group = self
            .take_group(&id)?
            .ok_or_else(|| ClientError::new(E_CORE_NOT_FOUND, "no assets group"))?;
        let members = super::trust::member_devices(&group)
            .into_iter()
            .map(|(user, _, _)| user)
            .collect();
        self.keep_group(id, group);
        Ok(members)
    }

    /// Seals a picture of `plain` (its parts back to back, as `meta` places them) for a random
    /// `key` and `nonce` under `AAD_ICON`, and keeps its unsigned kind-1 record unsent in the asset
    /// outbox, as `asset_prepare_sound` does a sound's: the caller `PUT`s `stored` under `blob_id`
    /// (`?kind=1`) and confirms it, then sends it with `asset_send_add` and `asset_send_confirm`,
    /// unchanged. `now_ms` is the record's `created_ms` and the outbox's clock (its retry and
    /// give-up timers, `assets_due`). Refuses a meta outside its limits (`E_ASSET_META`) and a
    /// picture whose ciphertext would pass 3 MiB (`E_CORE_LIMIT`). Answers `[asset_id, blob_id,
    /// stored]`.
    pub fn asset_prepare_icon(
        &mut self,
        community: &[u8; 16],
        plain: &[u8],
        meta: &PictureMeta,
        now_ms: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let now = checked("now_ms", now_ms)?;
        meta.check(plain.len() as u64)
            .map_err(|e| ClientError::new(e.code(), ""))?;
        if plain.len().saturating_add(crate::attachment::TAG_LEN) > MAX_PICTURE_STORED {
            return Err(ClientError::new(E_CORE_LIMIT, "the picture is too large"));
        }
        let key = self.random_asset::<32>()?;
        let nonce = self.random_asset::<12>()?;
        let stored = seal_picture(AAD_ICON, &key, &nonce, plain);
        let blob_id = crate::attachment::blob_id(&stored);
        let asset_id = derive_asset_id(community, &blob_id);
        let record = AssetRecord {
            asset_id,
            kind: ASSET_KIND_ICON,
            blob_id,
            key,
            nonce,
            size: plain.len() as u64,
            meta: AssetMeta::Icon(*meta),
            uploader_device: own.device_id,
            created_ms: now_ms,
            // Signed by `asset_send_add`, in the community scope.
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

    /// The community's current server icon: `current_icon` over the kind-1 references as last read
    /// (`asset_refs_ingest(…, 1, …)`), then the catalog's accepted entry for it. Answers
    /// `[blob_id, key, nonce, size, meta_cbor]` (`meta_cbor` the six-element picture meta), or
    /// `None` while there is no icon or its record has not been accepted yet.
    pub fn icon_of(&self, community: &[u8; 16]) -> Result<Option<Vec<u8>>, ClientError> {
        let entry = self.read(|c| current_icon_entry(c, community))?;
        Ok(entry.as_ref().and_then(picture_answer))
    }

    /// Seals this account's profile picture of `plain` (its parts back to back, as `meta` places
    /// them) for a random `key` and `nonce` under `AAD_AVATAR`, signs its kind-2 record in the user
    /// scope with this device's key, and keeps it unsent in `app_avatar_outbox` (replacing an
    /// earlier unconfirmed one). The record's `created_ms` is 0: it orders nothing, and no clock of
    /// this device leaves it. Refuses a meta outside its limits (`E_ASSET_META`) and a picture whose
    /// ciphertext would pass 3 MiB (`E_CORE_LIMIT`). Answers `[asset_id, blob_id, stored]`: the
    /// caller `PUT`s `stored` to `/v1/accounts/me/avatar/{blob_id}`, confirms it, then calls
    /// `avatar_confirmed`.
    pub fn avatar_prepare(
        &mut self,
        plain: &[u8],
        meta: &PictureMeta,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        meta.check(plain.len() as u64)
            .map_err(|e| ClientError::new(e.code(), ""))?;
        if plain.len().saturating_add(crate::attachment::TAG_LEN) > MAX_PICTURE_STORED {
            return Err(ClientError::new(E_CORE_LIMIT, "the picture is too large"));
        }
        let key = self.random_asset::<32>()?;
        let nonce = self.random_asset::<12>()?;
        let stored = seal_picture(AAD_AVATAR, &key, &nonce, plain);
        let blob_id = crate::attachment::blob_id(&stored);
        let asset_id = derive_asset_id_in(&AssetScope::User, &blob_id);
        let mut record = AssetRecord {
            asset_id,
            kind: ASSET_KIND_AVATAR,
            blob_id,
            key,
            nonce,
            size: plain.len() as u64,
            meta: AssetMeta::Avatar(AvatarMeta {
                user_id: own.user_id,
                picture: *meta,
            }),
            uploader_device: own.device_id,
            created_ms: 0,
            sig: [0; 64],
        };
        record.sig = crate::bot::command::sign_ed25519(
            self.signer()?,
            &signing_bytes_in(&AssetScope::User, &record),
        )
        .map_err(|_| ClientError::new(E_CORE_MLS, "signing failed"))?;
        let bytes = record.encode();
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(
                    "DELETE FROM app_avatar_outbox WHERE confirmed_ts IS NULL",
                    [],
                )?;
                c.execute(
                    "INSERT OR REPLACE INTO app_avatar_outbox(blob_id,record_cbor,confirmed_ts) \
                     VALUES(?1,?2,NULL)",
                    params![blob_id.as_slice(), bytes],
                )?;
                Ok(())
            })
            .map_err(Into::into)
        })?;
        let mut e = Encoder::new();
        e.array(3).bytes(&asset_id).bytes(&blob_id).bytes(&stored);
        Ok(e.into_vec())
    }

    /// The server confirmed the reference of the prepared `blob_id` at `confirmed_ts` (the
    /// instance's seconds, above 0): its record becomes this device's current own record, which
    /// `avatar_send(Current)` and `avatar_dm_request` send and `avatar_pending_places` tracks. Every
    /// other own record (an earlier picture, a restored one) and a pending clear are dropped. An
    /// unknown `blob_id` is `E_CORE_NOT_FOUND`, and so is a restored record's (`confirmed_ts` 0):
    /// another device uploaded it, so it never becomes this device's own add.
    pub fn avatar_confirmed(
        &mut self,
        blob_id: &[u8; 32],
        confirmed_ts: u64,
    ) -> Result<(), ClientError> {
        self.own()?;
        let ts = checked("confirmed_ts", confirmed_ts)?;
        if ts == 0 {
            return Err(ClientError::new(E_CORE_INPUT, "confirmed_ts is 0"));
        }
        let id = *blob_id;
        self.write(|_, u| {
            u.with_conn(|c| {
                let held: bool = c.query_row(
                    "SELECT EXISTS (SELECT 1 FROM app_avatar_outbox WHERE blob_id=?1 \
                     AND (confirmed_ts IS NULL OR confirmed_ts>0))",
                    [id.as_slice()],
                    |r| r.get(0),
                )?;
                if !held {
                    return Ok(Err(ClientError::new(E_CORE_NOT_FOUND, "")));
                }
                c.execute(
                    "DELETE FROM app_avatar_outbox WHERE blob_id<>?1",
                    [id.as_slice()],
                )?;
                c.execute(
                    "UPDATE app_avatar_outbox SET confirmed_ts=?2 WHERE blob_id=?1",
                    params![id.as_slice(), ts],
                )?;
                schema::meta_del(c, OWN_CLEARED)?;
                Ok(Ok(()))
            })?
        })
    }

    /// The own picture was cleared (the caller deleted its reference): every own record goes, this
    /// account's held record and reference too, and a remove (op 1, or a type 9 carrying it) is due
    /// in every place (`avatar_pending_places`). `E_CORE_NOT_FOUND` when this device knows no own
    /// picture to name in the remove.
    pub fn avatar_cleared(&mut self) -> Result<(), ClientError> {
        let own = self.own()?;
        self.write(|_, u| {
            u.with_conn(|c| {
                let known = match own_current(c)? {
                    Some(r) => Some(r.blob_id),
                    None => match held_record(c, &own.user_id)? {
                        Some(r) => Some(r.blob_id),
                        None => crate::assets::current_avatar(&owner_refs(c, &own.user_id)?)
                            .map(|r| r.blob_id),
                    },
                };
                let Some(blob_id) = known else {
                    return Ok(Err(ClientError::new(E_CORE_NOT_FOUND, "no own picture")));
                };
                c.execute("DELETE FROM app_avatar_outbox", [])?;
                c.execute(
                    "DELETE FROM app_avatar_records WHERE user_id=?1",
                    [own.user_id.as_slice()],
                )?;
                c.execute(
                    "DELETE FROM app_avatar_refs WHERE user_id=?1 AND blob_id=?2",
                    params![own.user_id.as_slice(), blob_id.as_slice()],
                )?;
                schema::meta_put(
                    c,
                    OWN_CLEARED,
                    &derive_asset_id_in(&AssetScope::User, &blob_id),
                )?;
                note(c, CHANGED, &own.user_id, None)?;
                Ok(Ok(()))
            })?
        })
    }

    /// Encrypts one profile-picture op into `community`'s assets group as class 5: `[group_id,
    /// upload_body]`, or `None` when there is nothing to send. `Current` is the own add (op 0) and
    /// `Remove` the remove after `avatar_cleared` (op 1); `Records` (op 5) carries the records this
    /// device holds of those users (its own included), and `Request` (op 4) asks for them. Both
    /// lists are 1 to 48 distinct users (`E_CORE_INPUT`). The send gate is `asset_send_add`'s.
    pub fn avatar_send(
        &mut self,
        community: &[u8; 16],
        send: AvatarSend,
    ) -> Result<Option<Vec<u8>>, ClientError> {
        let own = self.own()?;
        let op = match &send {
            AvatarSend::Current => self.read(own_sendable)?.map(AssetOp::Add),
            AvatarSend::Remove => self.read(cleared)?.map(|asset_id| AssetOp::Remove {
                asset_id,
                kind: ASSET_KIND_AVATAR,
                user: Some(own.user_id),
            }),
            AvatarSend::Records(users) => {
                check_users(users)?;
                // Only the records of users holding a leaf in this community's assets group: a
                // record held from elsewhere never reaches people who share nothing with its
                // owner (security review of Task 3).
                let members = self.assets_member_users(community)?;
                let records = self.read(|c| {
                    let mut out = Vec::new();
                    for user in users.iter().filter(|u| members.contains(*u)) {
                        let record = match counting_record(c, user)? {
                            Some(r) => Some(r),
                            None if *user == own.user_id => own_current(c)?,
                            None => None,
                        };
                        out.extend(record);
                    }
                    Ok(out)
                })?;
                (!records.is_empty()).then_some(AssetOp::Records { records })
            }
            AvatarSend::Request(users) => {
                check_users(users)?;
                Some(AssetOp::RecordsRequest {
                    kind: ASSET_KIND_AVATAR,
                    users: users.clone(),
                })
            }
        };
        let Some(op) = op else {
            return Ok(None);
        };
        if self.read(|c| assets_group(c, community))?.is_none() {
            return Err(ClientError::new(E_CORE_NOT_FOUND, "no assets group"));
        }
        self.assets_upload(community, &op, |_| Ok(())).map(Some)
    }

    /// The `send_prepare` request (`[9, null, body, [], null]`) of a type 9 for a DM: the own add
    /// (op 0) of the current own record, or after `avatar_cleared` the remove (op 1). `None` when
    /// there is neither. `send_prepare` takes it only in a DM where this account has posted.
    pub fn avatar_dm_request(&self) -> Result<Option<Vec<u8>>, ClientError> {
        let own = self.own()?;
        let op = self.read(|c| {
            Ok(match own_sendable(c)? {
                Some(record) => Some(AssetOp::Add(record)),
                None => cleared(c)?.map(|asset_id| AssetOp::Remove {
                    asset_id,
                    kind: ASSET_KIND_AVATAR,
                    user: Some(own.user_id),
                }),
            })
        })?;
        Ok(op.map(|op| {
            let mut e = Encoder::new();
            e.array(5)
                .uint(u64::from(
                    crate::envelope::EnvelopeType::AvatarRecord.as_u8(),
                ))
                .null()
                .text(&crate::envelope::avatar_body(&encode_op(&op)))
                .array(0)
                .null();
            e.into_vec()
        }))
    }

    /// Of `places` (community ids and DM group ids, in the caller's order), those still owed this
    /// device's current own record (its delivered `blob_id` there is another, or none), or after
    /// `avatar_cleared` those not yet sent the remove. A DM group where this account has never
    /// posted a message is never owed anything (Jonas, 2026-12-15). Empty while this device has no
    /// confirmed own record and cleared nothing (a restored record is the other device's to send).
    pub fn avatar_pending_places(&self, places: &[[u8; 16]]) -> Result<Vec<[u8; 16]>, ClientError> {
        let own = self.own()?;
        self.read(|c| {
            let current = own_sendable(c)?.map(|r| r.blob_id);
            let removing = current.is_none() && cleared(c)?.is_some();
            let mut out: Vec<[u8; 16]> = Vec::new();
            if current.is_none() && !removing {
                return Ok(out);
            }
            for place in places {
                if out.contains(place) {
                    continue;
                }
                if is_dm(c, place)? && !posted_in(c, place, &own.user_id)? {
                    continue;
                }
                let delivered: Option<Option<[u8; 32]>> = c
                    .query_row(
                        "SELECT blob_id FROM app_avatar_delivered WHERE place_id=?1",
                        [place.as_slice()],
                        |r| r.get(0),
                    )
                    .optional()?;
                let owed = match current {
                    Some(blob) => delivered.flatten() != Some(blob),
                    None => !matches!(delivered, Some(None)),
                };
                if owed {
                    out.push(*place);
                }
            }
            Ok(out)
        })
    }

    /// `place` received this device's own record of `blob_id` (its add, its type 9), or with
    /// `None` its remove.
    pub fn avatar_delivered(
        &mut self,
        place: &[u8; 16],
        blob_id: Option<&[u8; 32]>,
    ) -> Result<(), ClientError> {
        self.own()?;
        let (place, blob) = (*place, blob_id.copied());
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(
                    "INSERT OR REPLACE INTO app_avatar_delivered(place_id,blob_id) VALUES(?1,?2)",
                    params![place.as_slice(), blob.as_ref().map(|b| b.as_slice())],
                )?;
                Ok(())
            })
            .map_err(Into::into)
        })
    }

    /// Stores `user`'s reference list (`GET /v1/users/{user_id}/avatar`, `[[blob_id, confirmed_ts,
    /// created_ts]]`; a `404` is the empty list `[]`), then judges against it the held record, the
    /// parked records and, for this account, its own records: whatever does not count now goes.
    /// Answers `[changed, needs_history]` (uint 0 or 1): whether the picture shown for `user`
    /// changed, and whether a record now waits for `user`'s device-list history.
    pub fn avatar_refs_ingest(
        &mut self,
        user: &[u8; 16],
        list_body: &[u8],
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let refs = decode_owner_refs(list_body)?;
        for r in &refs {
            checked("created_ts", r.created_ts)?;
            checked("confirmed_ts", r.confirmed_ts)?;
        }
        let user = *user;
        self.write(|_, u| {
            u.with_conn(|c| {
                let before = counting_record(c, &user)?.map(|r| r.blob_id);
                c.execute(
                    "DELETE FROM app_avatar_refs WHERE user_id=?1",
                    [user.as_slice()],
                )?;
                for r in &refs {
                    c.execute(
                        "INSERT OR REPLACE INTO app_avatar_refs(user_id,blob_id,created_ts,confirmed_ts) \
                         VALUES(?1,?2,?3,?4)",
                        params![
                            user.as_slice(),
                            r.blob_id.as_slice(),
                            r.created_ts as i64,
                            r.confirmed_ts as i64
                        ],
                    )?;
                }
                if let Some(held) = held_record(c, &user)?
                    && !record_counts(&held, &refs)
                {
                    c.execute(
                        "DELETE FROM app_avatar_records WHERE user_id=?1",
                        [user.as_slice()],
                    )?;
                }
                // This account's own records: made or checked by this device, so no key check.
                if user == own.user_id {
                    for record in [own_sendable(c)?, own_restored(c)?].into_iter().flatten() {
                        judge(c, &record, None, true, true)?;
                    }
                }
                for (record, sender) in parked_of(c, &user, None)? {
                    settle(c, &record, &sender, None, true)?;
                }
                let after = counting_record(c, &user)?.map(|r| r.blob_id);
                Ok(bool_pair(before != after, waits_for_history(c, &user)?))
            })
            .map_err(Into::into)
        })
    }

    /// Validates `user`'s signed device-list history (`trust::asset_history`, from version 1) and
    /// judges by it the records parked for it. A history that does not validate changes nothing and
    /// is refused with its code. Answers `[changed, needs_history]` as `avatar_refs_ingest`.
    pub fn avatar_history_ingest(
        &mut self,
        user: &[u8; 16],
        history_body: &[u8],
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let user = *user;
        self.write(|_, u| {
            let lists =
                u.with_conn(|c| Ok(super::trust::asset_history(c, &user, history_body)))??;
            u.with_conn(|c| {
                let before = counting_record(c, &user)?.map(|r| r.blob_id);
                for (record, sender) in parked_of(c, &user, Some(WAIT_HISTORY))? {
                    settle(c, &record, &sender, Some(&lists), false)?;
                }
                let after = counting_record(c, &user)?.map(|r| r.blob_id);
                Ok(bool_pair(before != after, waits_for_history(c, &user)?))
            })
            .map_err(Into::into)
        })
    }

    /// `user`'s current picture: `[blob_id, key, nonce, size, meta_cbor]` (`meta_cbor` the
    /// six-element picture meta) of the held record, only while it counts against the list as last
    /// read (`record_counts`). `None` otherwise: the caller draws initials.
    pub fn avatar_of(&self, user: &[u8; 16]) -> Result<Option<Vec<u8>>, ClientError> {
        let record = self.read(|c| counting_record(c, user))?;
        Ok(record.as_ref().and_then(picture_answer))
    }

    /// What changed since the last call, then forgets it: `[changed_users, needs_list_users,
    /// needs_history_users, [[community_id, seq, [user_id…]]], answered_users]`. A request lists
    /// only the users this device could answer for; the caller answers it with `avatar_send(c,
    /// Records(…))` after `answer_delay`, unless `answered_users` covers it first.
    pub fn avatar_take_changes(&mut self) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        type Row = (i64, [u8; 16], Vec<u8>, i64);
        let rows: Vec<Row> = self.write(|_, u| {
            u.with_conn(|c| {
                let rows: Vec<Row> = {
                    let mut stmt = c.prepare(
                        "SELECT what,user_id,community_id,seq FROM app_avatar_changes \
                         ORDER BY what,community_id,seq,user_id",
                    )?;
                    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                        .collect::<Result<_, _>>()?
                };
                c.execute("DELETE FROM app_avatar_changes", [])?;
                Ok(rows)
            })
            .map_err(Into::into)
        })?;
        let users_of = |what: i64| -> Vec<[u8; 16]> {
            rows.iter()
                .filter(|r| r.0 == what)
                .map(|r| r.1)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        let mut requests: BTreeMap<(Vec<u8>, i64), Vec<[u8; 16]>> = BTreeMap::new();
        for (what, user, community, seq) in &rows {
            if *what == REQUEST {
                requests
                    .entry((community.clone(), *seq))
                    .or_default()
                    .push(*user);
            }
        }
        let mut e = Encoder::new();
        e.array(5);
        for what in [CHANGED, NEEDS_LIST, NEEDS_HISTORY] {
            let users = users_of(what);
            e.array(users.len());
            for u in &users {
                e.bytes(u);
            }
        }
        e.array(requests.len());
        for ((community, seq), users) in &requests {
            e.array(3).bytes(community).uint((*seq).max(0) as u64);
            e.array(users.len());
            for u in users {
                e.bytes(u);
            }
        }
        let answered = users_of(ANSWERED);
        e.array(answered.len());
        for u in &answered {
            e.bytes(u);
        }
        Ok(e.into_vec())
    }

    /// The own record for the synced setting `avatar.record`: the unpadded base64url of its
    /// deterministic CBOR (about 300 bytes, at most 1 024), or `None` without one. The account
    /// record seals it under K_backup (protocol/06), so its key never reaches the server in clear.
    pub fn avatar_own_export(&self) -> Result<Option<String>, ClientError> {
        self.own()?;
        let Some(record) = self.read(own_current)? else {
            return Ok(None);
        };
        let value = crate::envelope::avatar_body(&record.encode());
        if value.len() > MAX_EXPORT {
            return Err(ClientError::new(E_CORE_LIMIT, "avatar.record"));
        }
        Ok(Some(value))
    }

    /// Restores `avatar.record` on this device: the record must be a well-formed kind-2 record of
    /// this account, its `asset_id` derived, signed by one of this account's devices that is not
    /// revoked (`E_CORE_INPUT` otherwise, and nothing changes). It is shown once this account's
    /// list makes it count (`avatar_refs_ingest`) and relayed in answers, never sent as this
    /// device's own add. A record this device confirmed itself is kept as it is.
    pub fn avatar_own_restore(&mut self, value: &str) -> Result<(), ClientError> {
        use base64::Engine as _;
        let own = self.own()?;
        let refused = || ClientError::new(E_CORE_INPUT, "avatar.record");
        if value.len() > MAX_EXPORT {
            return Err(refused());
        }
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(value)
            .map_err(|_| refused())?;
        let record = AssetRecord::decode(&bytes).map_err(|_| refused())?;
        if record.kind != ASSET_KIND_AVATAR
            || record_owner(&record) != Some(own.user_id)
            || record.asset_id != derive_asset_id_in(&AssetScope::User, &record.blob_id)
        {
            return Err(refused());
        }
        let list = self
            .read(|c| Ok(own_identity(c)?.and_then(|i| DeviceList::decode(&i.device_list).ok())))?
            .ok_or_else(|| storage("own device list"))?;
        let signed = list
            .lookup(&DeviceId::from_bytes(record.uploader_device))
            .is_some_and(|entry| {
                entry.revoked_at.is_none()
                    && record_verifies_in(&AssetScope::User, &record, &entry.dsk_pub)
            });
        if !signed {
            return Err(refused());
        }
        let bytes = record.encode();
        let blob = record.blob_id;
        self.write(|_, u| {
            u.with_conn(|c| {
                if own_sendable(c)?.is_some_and(|r| r.blob_id == blob) {
                    return Ok(());
                }
                c.execute(
                    "DELETE FROM app_avatar_outbox WHERE confirmed_ts IS NOT NULL",
                    [],
                )?;
                c.execute(
                    "INSERT OR REPLACE INTO app_avatar_outbox(blob_id,record_cbor,confirmed_ts) \
                     VALUES(?1,?2,0)",
                    params![blob.as_slice(), bytes],
                )?;
                schema::meta_del(c, OWN_CLEARED)?;
                Ok(())
            })
            .map_err(Into::into)
        })
    }
}
