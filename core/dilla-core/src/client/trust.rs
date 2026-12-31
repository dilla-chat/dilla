//! Authenticated leaf trust and device-list history.
//!
//! Each trust table has one writer, so every path reaches the same decision:
//! - `write_pin` alone writes `app_trust_pins`: one row per user with the pinned UMK, whether it
//!   was verified, and at most one pending changed key taken from a validated signed list.
//! - `record_quarantine` alone writes leaf verdicts to `app_quarantine`, keyed by the
//!   authenticated leaf (group, user, device, signature key). A changed-key send block is never
//!   replaced by a later verdict about the same leaf; it ends only when the leaf leaves the group
//!   (a validated Remove) or its exact key is verified.
//! - `leaf_verdict` is the one judgement of a leaf against the pin and the cached signed list, and
//!   `apply_verdict` the one way a verdict reaches storage (quarantine row and retraction).
//! - `send_block` derives the send gate from the live tree: a member leaf with a failed or
//!   changed-key verdict blocks sending to that group until it leaves the group (controller ruling
//!   2, fail closed for confidentiality); a leaf that later validates clears its failed verdict.

use super::error::{
    E_CORE_LIMIT, E_CORE_NOT_FOUND, E_CORE_STORAGE, E_CREDENTIAL, E_DEVICE_LIST_STALE,
    E_DEVICE_REVOKED, E_DEVICE_UNLISTED, E_TIER_MISMATCH, E_UMK_CHANGED,
};
use super::{ClientCore, ClientError, schema, wire};
use crate::bot::device_list_push::DeviceListPush;
use crate::cbor::{Decoder, Encoder};
use crate::identity::{CredentialIdentity, DISPLAY_GROUP, DeviceList, group_digits, safety_number};
use crate::mls::{DillaGroup, StorageError};
use crate::mls::{DillaProcessed, ReceivedApplication};
use openmls::prelude::{BasicCredential, GroupId, KeyPackage, Member};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::ops::ControlFlow;

#[derive(Clone)]
pub(crate) struct LeafEvidence {
    group_id: [u8; 16],
    epoch: u64,
    tree_hash: [u8; 32],
    leaf_index: u32,
    credential: CredentialIdentity,
    dsk_pub: [u8; 32],
}

#[derive(Debug)]
pub(crate) struct ValidatedLeaf {
    user_id: [u8; 16],
    #[allow(dead_code)] // L-CORE-44 shape; ingest judges every current leaf of the user instead.
    device_id: [u8; 16],
    umk_pub: [u8; 32],
    ssk_pub: [u8; 32],
    credential: Vec<u8>,
    version: u64,
}

type CachedList = (i64, Vec<u8>, [u8; 32], [u8; 32]);
type RetractedRow = (i64, Option<[u8; 16]>, Option<[u8; 16]>);

fn failure(code: &'static str) -> ClientError {
    ClientError::new(code, "")
}

const MAX_LIST_BYTES: usize = 1024 * 1024;
const MAX_LIST_ENTRIES: usize = 10_000;

fn bounded_list(bytes: &[u8]) -> Result<DeviceList, ClientError> {
    if bytes.len() > MAX_LIST_BYTES {
        return Err(failure(E_CORE_LIMIT));
    }
    let mut decoder = Decoder::new(bytes);
    decoder.array(6).map_err(|_| failure(E_DEVICE_LIST_STALE))?;
    decoder.uint().map_err(|_| failure(E_DEVICE_LIST_STALE))?;
    decoder
        .bytes_exact::<16>()
        .map_err(|_| failure(E_DEVICE_LIST_STALE))?;
    decoder.uint().map_err(|_| failure(E_DEVICE_LIST_STALE))?;
    decoder
        .bytes_exact::<32>()
        .map_err(|_| failure(E_DEVICE_LIST_STALE))?;
    if decoder
        .array_len()
        .map_err(|_| failure(E_DEVICE_LIST_STALE))?
        > MAX_LIST_ENTRIES
    {
        return Err(failure(E_CORE_LIMIT));
    }
    DeviceList::decode(bytes).map_err(|_| failure(E_DEVICE_LIST_STALE))
}

// The four anchor checks of an ingest against the cached list (`ingest_leaf`). Each one alone
// refuses what it guards, a history whose first row or head is below the cached version, or a
// zeroed cache row (`the_cached_version_check_alone_refuses_a_zero_cache`,
// `the_anchor_version_check_alone_refuses_a_rollback`, `the_anchor_byte_check_alone_refuses_a_rollback`,
// `the_head_check_alone_refuses_a_rollback`); none of them is only a backstop of another.
// Beyond rollback, the version check also refuses a cache row whose version column disagrees with
// its own signed bytes, the byte check a correctly signed fork of the cached version, and the head
// check refuses before any signature is verified (the final head equality of
// `validate_history_from` would refuse a head below the cached version too, later).

/// The cached row's version column is zero or negative: a zeroed or corrupt row anchors nothing.
fn cached_version_invalid(cached_version: i64) -> bool {
    cached_version < 1
}

/// The first served row is not at the cached version.
fn anchor_version_differs(cached_version: i64, first: &DeviceList) -> bool {
    first.unsigned.version != cached_version as u64
}

/// The first served row is not, byte for byte, the cached signed list.
fn anchor_bytes_differ(cached_blob: &[u8], first: &DeviceList) -> bool {
    first.encode() != cached_blob
}

/// The candidate head is older than the cached version.
fn head_below_cached(cached_version: i64, head: &DeviceList) -> bool {
    head.unsigned.version < cached_version as u64
}

/// Served rows `(version, blob, ssk_signature, prev_hash)` as bounded signed lists, each row's
/// version, signature and `prev_hash` equal to its blob's own (a served history and a pushed one
/// alike).
fn lists_from_rows<'a>(
    rows: impl IntoIterator<Item = (u64, &'a [u8], &'a [u8; 64], &'a [u8; 32])>,
) -> Result<Vec<DeviceList>, ClientError> {
    let mut lists = Vec::new();
    for (version, blob, ssk_signature, prev_hash) in rows {
        let list = bounded_list(blob)?;
        if list.unsigned.version != version
            || &list.sig_ssk != ssk_signature
            || &list.unsigned.prev_hash != prev_hash
        {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        lists.push(list);
    }
    Ok(lists)
}

/// The chain check: each list names `requested_user`, is exactly the next version after the one
/// before it (the first after `anchor`, or version 1 with no anchor), links to it by `prev_hash`
/// and is signed by `ssk_pub` (`DeviceList::accept`). Returns the newest list, `anchor` when
/// `lists` is empty. Both the leaf-anchored history ingest and the Bot's pushed-list ingest use it.
fn check_chain<'a>(
    requested_user: &[u8; 16],
    ssk_pub: &[u8; 32],
    lists: impl IntoIterator<Item = &'a DeviceList>,
    anchor: Option<&'a DeviceList>,
) -> Result<Option<&'a DeviceList>, ClientError> {
    let mut previous = anchor;
    for list in lists {
        if list.unsigned.user_id.as_bytes() != requested_user {
            return Err(failure(E_CREDENTIAL));
        }
        let expected = previous.map_or(1, |p| p.unsigned.version + 1);
        if list.unsigned.version != expected {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        list.accept(previous, ssk_pub).map_err(ClientError::from)?;
        previous = Some(list);
    }
    Ok(previous)
}

/// Wire 8 (protocol/03 § Device list, asset records): `user`'s signed device-list history from
/// version 1, validated against the SSK this device already trusts for the user
/// (`trusted_anchor`): every row links to the one before it and is signed under that SSK
/// (`check_chain`), and the cached list appears in it byte for byte, so the history is the one the
/// trusted list belongs to. Lists newer than the cached one are returned too; nothing is cached or
/// pinned here (the trust tables keep one writer). Refused with the anchor's code when the user
/// has no trusted list (`E_DEVICE_LIST_STALE`, `E_UMK_CHANGED`, `E_CREDENTIAL`), and with
/// `E_DEVICE_LIST_STALE` or `E_CREDENTIAL` for a history that does not chain.
pub(super) fn asset_history(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    history_body: &[u8],
) -> Result<Vec<DeviceList>, ClientError> {
    if history_body.len() > 4 * 1024 * 1024 {
        return Err(failure(E_CORE_LIMIT));
    }
    let (cached, ssk) = trusted_anchor(c, user)?.map_err(failure)?;
    let count = Decoder::new(history_body)
        .array_len()
        .map_err(|_| failure(E_DEVICE_LIST_STALE))?;
    if count > 1024 {
        return Err(failure(E_CORE_LIMIT));
    }
    let rows = wire::decode_history_body(history_body).map_err(|_| failure(E_DEVICE_LIST_STALE))?;
    let lists = lists_from_rows(
        rows.iter()
            .map(|r| (r.version, r.blob.as_slice(), &r.ssk_signature, &r.prev_hash)),
    )?;
    check_chain(user, &ssk, lists.iter(), None)?.ok_or_else(|| failure(E_DEVICE_LIST_STALE))?;
    let anchored = cached.encode();
    if !lists.iter().any(|l| l.encode() == anchored) {
        return Err(failure(E_DEVICE_LIST_STALE));
    }
    Ok(lists)
}

/// Verify every signed link against the authenticated leaf and the exact candidate head.
#[allow(dead_code)] // L-CORE-44 direct-verifier test seam.
pub(crate) fn validate_history(
    leaf: &LeafEvidence,
    requested_user: &[u8; 16],
    history: &[DeviceList],
    head: &DeviceList,
) -> Result<ValidatedLeaf, ClientError> {
    validate_history_from(leaf, requested_user, history, head, None)
}

fn validate_history_from(
    leaf: &LeafEvidence,
    requested_user: &[u8; 16],
    history: &[DeviceList],
    head: &DeviceList,
    cached_anchor: Option<&DeviceList>,
) -> Result<ValidatedLeaf, ClientError> {
    let cred = &leaf.credential;
    if cred.user_id.as_bytes() != requested_user {
        return Err(failure(E_CREDENTIAL));
    }
    cred.verify_signatures(&leaf.dsk_pub)
        .map_err(|_| failure(E_CREDENTIAL))?;
    if history.is_empty() {
        return Err(failure(E_DEVICE_LIST_STALE));
    }
    if history.len() > 1024
        || history.iter().map(|l| l.encode().len()).sum::<usize>() > 4 * 1024 * 1024
    {
        return Err(failure(E_CORE_LIMIT));
    }
    let current = check_chain(
        requested_user,
        &cred.ssk_pub,
        history.iter().skip(usize::from(cached_anchor.is_some())),
        cached_anchor,
    )?
    .expect("history is nonempty");
    if current.encode() != head.encode() || current.hash() != head.hash() {
        return Err(failure(E_DEVICE_LIST_STALE));
    }
    // The newest list must be signed under this leaf's SSK also when it is the cached anchor (a
    // history of the unchanged head only), or a leaf under another key would rebind the cached
    // list to a key that never signed it (protocol/03 rule 2).
    current
        .verify(&cred.ssk_pub)
        .map_err(|_| failure(E_CREDENTIAL))?;
    let entry = current
        .lookup(&cred.device_id)
        .ok_or_else(|| failure(E_DEVICE_UNLISTED))?;
    if entry.dsk_pub != leaf.dsk_pub {
        return Err(failure(E_CREDENTIAL));
    }
    if entry.tier != cred.tier {
        return Err(failure(E_TIER_MISMATCH));
    }
    current
        .check_leaf(&cred.device_id, &leaf.dsk_pub, cred.tier)
        .map_err(ClientError::from)?;
    Ok(ValidatedLeaf {
        user_id: *requested_user,
        device_id: *cred.device_id.as_bytes(),
        umk_pub: cred.umk_pub,
        ssk_pub: cred.ssk_pub,
        credential: cred.encode(),
        version: current.unsigned.version,
    })
}

// ---------------------------------------------------------------------------------------------
// The pin: one row per user.

/// A user's pin. `umk` is the key first seen (or last verified); `changed` is a different key a
/// validated signed list later presented, pending exact-key verification.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Pin {
    umk: [u8; 32],
    first_seen: i64,
    verified: bool,
    changed: Option<[u8; 32]>,
}

fn read_pin(c: &rusqlite::Connection, user: &[u8; 16]) -> Result<Option<Pin>, StorageError> {
    c.query_row(
        "SELECT umk_pub,first_seen,verified,changed_umk FROM app_trust_pins WHERE user_id=?1",
        [user.as_slice()],
        |r| {
            Ok(Pin {
                umk: r.get(0)?,
                first_seen: r.get(1)?,
                verified: r.get::<_, i64>(2)? == 1,
                changed: r.get(3)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// A user's cached signed device list, but only while it vouches for the user: the pin exists,
/// no key change is pending, the list is signed under the pinned key's cached SSK and names this
/// user. Otherwise the refusal code (`E_DEVICE_LIST_STALE` when nothing is cached or pinned,
/// `E_UMK_CHANGED` while a change is pending, `E_CREDENTIAL` for a list that does not verify).
/// Sealed Bot commands use it to check the Bot's command-key publication.
pub(super) fn trusted_list(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<Result<DeviceList, &'static str>, StorageError> {
    Ok(trusted_anchor(c, user)?.map(|(list, _)| list))
}

/// `trusted_list` with the cached SSK the list verifies under: the anchor a pushed list must
/// chain from (`ingest_device_list`).
fn trusted_anchor(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<Result<(DeviceList, [u8; 32]), &'static str>, StorageError> {
    let cached: Option<(Vec<u8>, [u8; 32], [u8; 32])> = c
        .query_row(
            "SELECT list,umk_pub,ssk_pub FROM app_device_lists WHERE user_id=?1",
            [user.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((bytes, umk, ssk)) = cached else {
        return Ok(Err(E_DEVICE_LIST_STALE));
    };
    let Some(pin) = read_pin(c, user)? else {
        return Ok(Err(E_DEVICE_LIST_STALE));
    };
    if pin.changed.is_some() {
        return Ok(Err(E_UMK_CHANGED));
    }
    if pin.umk != umk {
        return Ok(Err(E_CREDENTIAL));
    }
    let Ok(list) = DeviceList::decode(&bytes) else {
        return Ok(Err(E_CREDENTIAL));
    };
    if list.unsigned.user_id.as_bytes() != user || list.verify(&ssk).is_err() {
        return Ok(Err(E_CREDENTIAL));
    }
    Ok(Ok((list, ssk)))
}

/// The only writer of `app_trust_pins`.
fn write_pin(c: &rusqlite::Connection, user: &[u8; 16], pin: &Pin) -> Result<(), StorageError> {
    c.execute(
        "INSERT INTO app_trust_pins(user_id,umk_pub,first_seen,verified,changed_umk) VALUES(?1,?2,?3,?4,?5) \
         ON CONFLICT(user_id) DO UPDATE SET umk_pub=excluded.umk_pub,first_seen=excluded.first_seen,\
         verified=excluded.verified,changed_umk=excluded.changed_umk",
        params![
            user.as_slice(),
            pin.umk.as_slice(),
            pin.first_seen,
            i64::from(pin.verified),
            pin.changed.as_ref().map(|k| k.as_slice())
        ],
    )?;
    Ok(())
}

/// A pin as account sync sees it: `(umk, verified, changed)`.
pub(super) type SyncPin = ([u8; 32], bool, Option<[u8; 32]>);
/// A seeded verification: `(user, umk, verified)`.
pub(super) type SyncedPin = ([u8; 16], [u8; 32], bool);

/// Account sync (protocol/06 § Account record): a pin as the verifications section sees it,
/// `(umk, verified, changed)`.
pub(super) fn sync_pin(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<Option<SyncPin>, StorageError> {
    Ok(read_pin(c, user)?.map(|p| (p.umk, p.verified, p.changed)))
}

/// Sets a pin's verified flag from a synced verification (the merge has checked that it is for
/// the pinned key with no change pending) and raises the trust generation when it changed.
pub(super) fn sync_set_verified(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    verified: bool,
) -> Result<(), StorageError> {
    if let Some(pin) = read_pin(c, user)?
        && pin.verified != verified
    {
        write_pin(c, user, &Pin { verified, ..pin })?;
        bump_generation(c)?;
    }
    Ok(())
}

/// The verifications held before account sync, for its one-time seed: each other user's pending
/// key change as unverified, and each verified pin. The own account is never synced.
pub(super) fn synced_pins(c: &rusqlite::Connection) -> Result<Vec<SyncedPin>, StorageError> {
    // A store from before the pins table holds no verifications.
    let pinned: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'app_trust_pins')",
        [],
        |r| r.get(0),
    )?;
    if !pinned {
        return Ok(Vec::new());
    }
    let own = own_user_key(c)?.map(|(user, _)| user);
    let mut stmt = c.prepare("SELECT user_id FROM app_trust_pins ORDER BY user_id")?;
    let users: Vec<[u8; 16]> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for user in users.into_iter().filter(|u| Some(*u) != own) {
        match read_pin(c, &user)? {
            Some(Pin {
                changed: Some(key), ..
            }) => out.push((user, key, false)),
            Some(Pin {
                umk,
                verified: true,
                ..
            }) => out.push((user, umk, true)),
            _ => {}
        }
    }
    Ok(out)
}

/// Records, for account sync, a pin write that started a key change: the new key unverified,
/// stamped at Unix seconds `now`, so the change un-verifies on every device. The own account is
/// never synced. Nothing is recorded when the stored entry already names the new key: the account
/// knows of the change (another device recorded it, or verified that key since), and a later
/// discovery here must not un-verify what was verified.
fn record_key_change(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    prior: Option<Pin>,
    pin: &Pin,
    now: i64,
) -> Result<(), StorageError> {
    if let Some(key) = pin.changed
        && prior.and_then(|p| p.changed) != Some(key)
        && own_user_key(c)?.is_none_or(|(own, _)| own != *user)
        && super::account_record::stored_verification(c, user)?.is_none_or(|(umk, _)| umk != key)
    {
        super::account_record::record_verified(c, user, &key, false, now.max(0) as u64)?;
    }
    Ok(())
}

/// After a pin write (first sight, or a pending change ending), applies a synced verification
/// this device kept before it could: only `verified = 1` for exactly the pinned key with no change
/// pending (the safe direction, as the merge's). Raises the trust generation when it applies.
fn apply_stored_verification(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    pin: &Pin,
) -> Result<(), StorageError> {
    if pin.changed.is_none()
        && !pin.verified
        && let Some((umk, true)) = super::account_record::stored_verification(c, user)?
        && umk == pin.umk
        && own_user_key(c)?.is_none_or(|(own, _)| own != *user)
    {
        write_pin(
            c,
            user,
            &Pin {
                verified: true,
                ..*pin
            },
        )?;
        bump_generation(c)?;
    }
    Ok(())
}

/// The own account's pin: this device's own credential's UMK, verified, with no pending change.
/// The client holds the ground truth for itself, so the own key is never taken on first use
/// from what the instance serves. Written at signup, at enrolment and at every open.
pub(super) fn pin_own(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    umk: &[u8; 32],
    now: i64,
) -> Result<(), StorageError> {
    let prior = read_pin(c, user)?;
    let pin = Pin {
        umk: *umk,
        first_seen: prior
            .filter(|p| p.umk == *umk)
            .map_or(now, |p| p.first_seen),
        verified: true,
        changed: None,
    };
    // R5: an own list cached under another key (an impostor's, cached by a store that pinned it
    // before the own key was pinned from the credential) would fail every real own device and
    // anchor ingest on the impostor's head. It goes; the own list is fetched and validated again.
    let dropped = c.execute(
        "DELETE FROM app_device_lists WHERE user_id=?1 AND umk_pub<>?2",
        params![user.as_slice(), umk.as_slice()],
    )?;
    if prior != Some(pin) {
        write_pin(c, user, &pin)?;
    }
    // The first pin changes nothing displayed; a repaired one does.
    if (prior.is_some() && prior != Some(pin)) || dropped > 0 {
        bump_generation(c)?;
    }
    Ok(())
}

/// `pin_own` from the stored identity record, when there is one (the open-time repair).
pub(super) fn seed_own_pin(c: &rusqlite::Connection) -> Result<(), StorageError> {
    let Some((user, umk)) = own_user_key(c)? else {
        return Ok(());
    };
    pin_own(c, &user, &umk, 0)
}

/// Who accepts a key (`ClientCore::accept_key`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Approval {
    /// The person compared safety numbers here.
    Person,
    /// One of the account's own devices verified the key this device learned (ruling R32).
    Synced,
}

/// The decodable leaves of every active group by place, without their tree hash ([`ClientCore::current_user_leaves`]).
#[derive(Default)]
pub(super) struct Leaves {
    by_place: std::collections::BTreeMap<([u8; 16], u32), LeafEvidence>,
    /// The groups that did not load: who is in them is not known.
    unloadable: Vec<[u8; 16]>,
}

/// By active group: the epoch, and the people with a leaf in it.
pub(super) type People =
    std::collections::BTreeMap<[u8; 16], (i64, std::collections::BTreeSet<[u8; 16]>)>;

/// One leaf of [`ClientCore::pending_leaves`]: group, leaf, user, cached version, reason.
type PendingRow = ([u8; 16], u32, [u8; 16], u64, &'static str);

fn encode_pending(rows: &[PendingRow]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(rows.len());
    for (group, leaf, user, version, reason) in rows {
        e.array(5)
            .bytes(group)
            .uint(u64::from(*leaf))
            .bytes(user)
            .uint(*version)
            .text(reason);
    }
    e.into_vec()
}

/// The most leaves kept between two turns of a trust pass, some megabytes. With more, every person's turn goes through the
/// groups.
const KEPT_LEAVES: usize = 16_384;

/// A group whose MLS state does not load, and why.
type Unloadable = ([u8; 16], &'static str);

/// A page of [`ClientCore::pending_leaves_page`].
pub struct LeavesPage {
    /// The leaves, as [`ClientCore::pending_leaves`] encodes them.
    pub leaves: Vec<u8>,
    /// Why a group on this page's way does not load, if one does not: its leaves are not listed.
    pub skipped: Option<&'static str>,
}

/// One step of [`ClientCore::walk_groups`]: it may end the walk.
type GroupStep<'a> = dyn FnMut(&[u8; 16], &DillaGroup) -> Result<ControlFlow<()>, ClientError> + 'a;

/// A visitor of each active group (one non-generic body for the three walkers: wasm size).
type GroupVisitor<'a> = dyn FnMut(&[u8; 16], &DillaGroup) -> Result<(), ClientError> + 'a;

/// This device's user id and its own credential's UMK.
type OwnUserKey = ([u8; 16], [u8; 32]);

/// This device's user id and own credential UMK, from the stored identity record.
fn own_user_key(c: &rusqlite::Connection) -> Result<Option<OwnUserKey>, StorageError> {
    let Some(bytes) = schema::meta_get(c, schema::IDENTITY)? else {
        return Ok(None);
    };
    Ok(super::identity::IdentityRecord::decode(&bytes)
        .ok()
        .and_then(|record| {
            let credential = CredentialIdentity::decode(&record.credential).ok()?;
            Some((record.user_id, credential.umk_pub))
        }))
}

/// The pin to write after a validated signed list under `key`, or `None` when the list changes
/// nothing. While a change is pending, the cached list itself (`newer_than_cached` false: the
/// anchor check makes a list no newer than the cached one that list, byte for byte) seen again
/// through a leaf of the pinned key (one SSK cross-signed by both keys names both devices) is no
/// later list back under the pinned key: it ends nothing and rebinds no cached key, so the changed
/// key stays pending and verifiable. This is `next_pin`'s precondition, enforced here.
fn pin_after_list(
    prior: Option<Pin>,
    key: &[u8; 32],
    now: i64,
    newer_than_cached: bool,
) -> Option<Pin> {
    if prior.is_some_and(|p| p.changed.is_some() && p.umk == *key) && !newer_than_cached {
        return None;
    }
    Some(next_pin(prior, key, now))
}

/// Writes `next` when it differs from `prior`, and raises the trust generation when an existing
/// pin changes (first sight changes nothing displayed), as `ingest_leaf` does.
fn repin(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    prior: Option<Pin>,
    next: Option<Pin>,
    now: i64,
) -> Result<(), StorageError> {
    if let Some(pin) = next.filter(|p| prior != Some(*p)) {
        write_pin(c, user, &pin)?;
        record_key_change(c, user, prior, &pin, now)?;
        apply_stored_verification(c, user, &pin)?;
        super::account_record::apply_stored_block(c, user)?;
        if prior.is_some() {
            bump_generation(c)?;
        }
    }
    Ok(())
}

/// What a device-list push did (`ClientCore::ingest_device_list`). `version` is the cached
/// list's version afterwards (0 when none is cached).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PushedList {
    /// The cache vouches for the user. `changed` when this push wrote the list or the pin.
    Current { changed: bool, version: u64 },
    /// The user's pin has a key change pending (or the pushed key is not the pinned one): the
    /// change is recorded, and the user's commands are refused until it is verified.
    Held { changed: bool, version: u64 },
    /// A row signed by the user's cached SSK shows `head`, newer than the cache, but the push
    /// does not chain to it. Nothing was written; the user is
    /// behind until a history reaching `head` is ingested. Unsigned claims never yield this.
    Behind { version: u64, head: u64 },
}

/// The pin after a validated signed list under `key`. First sight pins it unverified; the pinned
/// key keeps the pin (and ends a pending change: its newest list is the pinned key's again; only
/// `pin_after_list` calls this, never for the pinned key's view of the list already cached); any
/// other key becomes the one pending change and withdraws an earlier verification.
fn next_pin(prior: Option<Pin>, key: &[u8; 32], now: i64) -> Pin {
    match prior {
        None => Pin {
            umk: *key,
            first_seen: now,
            verified: false,
            changed: None,
        },
        Some(pin) if pin.umk == *key => Pin {
            changed: None,
            ..pin
        },
        Some(pin) => Pin {
            verified: false,
            changed: Some(*key),
            ..pin
        },
    }
}

// ---------------------------------------------------------------------------------------------
// Retraction, bounded by a page.

/// Accepted rows retracted per page, and the number of distinct dependent targets collected
/// before they are refolded. Neither is sized by the history a sender made this device store.
const RETRACT_PAGE: i64 = 256;
const REFOLD_FLUSH: usize = 1024;

/// Neutralize already accepted rows from a quarantined leaf in the caller's write unit.
/// L-CORE-45: the legacy pair form, for rows stored before the authenticated key was kept.
pub(super) fn retract_device(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    user_id: &[u8; 16],
    device_id: &[u8; 16],
    code: &str,
) -> Result<usize, StorageError> {
    retract_matching(c, group_id, RetractBy::LegacyPair(user_id, device_id), code)
}

pub(super) fn retract_signature(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    signature_key: &[u8],
    code: &str,
) -> Result<usize, StorageError> {
    retract_matching(c, group_id, RetractBy::Leaf(signature_key), code)
}

enum RetractBy<'a> {
    /// Rows stored without an authenticated leaf key, by their sender pair.
    LegacyPair(&'a [u8; 16], &'a [u8; 16]),
    /// Rows authenticated by this leaf signature key.
    Leaf(&'a [u8]),
    /// Restored or shared rows (provenance 1 or 2, no leaf key), by their sender pair.
    Restored(&'a [u8; 16], &'a [u8; 16]),
}

// ---------------------------------------------------------------------------------------------
// Restored rows (Part C wave 3, protocol/06 § Restore).

/// What a signed list says of `device`: `E_DEVICE_UNLISTED` when it does not name it,
/// `E_DEVICE_REVOKED` when it revoked it, else nothing.
pub(super) fn list_refusal(list: &DeviceList, device: &[u8; 16]) -> Option<&'static str> {
    match list.lookup(&crate::ids::DeviceId::from_bytes(*device)) {
        None => Some(E_DEVICE_UNLISTED),
        Some(entry) if entry.revoked_at.is_some() => Some(E_DEVICE_REVOKED),
        Some(_) => None,
    }
}

/// The verdict on a restored or shared row's sender, which no MLS leaf authenticated: only the
/// user's own signed word on the device can refuse it, the newest list this device cached under
/// the user's pinned key (`list_refusal`). With no such list (none cached, a key change pending,
/// or a cached list that does not verify) nothing is decided and the row stays.
pub(super) fn restored_sender_verdict(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    device: &[u8; 16],
) -> Result<Option<&'static str>, StorageError> {
    let Some(pin) = read_pin(c, user)? else {
        return Ok(None);
    };
    if pin.changed.is_some() {
        return Ok(None);
    }
    let cached: Option<(Vec<u8>, [u8; 32], [u8; 32])> = c
        .query_row(
            "SELECT list,umk_pub,ssk_pub FROM app_device_lists WHERE user_id=?1",
            [user.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((bytes, umk, ssk)) = cached else {
        return Ok(None);
    };
    let Ok(list) = DeviceList::decode(&bytes) else {
        return Ok(None);
    };
    if umk != pin.umk || list.unsigned.user_id.as_bytes() != user || list.verify(&ssk).is_err() {
        return Ok(None);
    }
    Ok(list_refusal(&list, device))
}

/// What the signed list of a shared entry's sender says of the device it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SharedSender {
    /// The newest list names the device and has not revoked it.
    Listed,
    /// The list does not name the device or revoked it, or the cached list does not verify.
    Refused,
    /// No list vouches for the user yet: none was read, or a key change is not confirmed.
    Unknown,
}

/// Part C wave 4 (protocol/04 § Franking, the joiner's check): whether a shared history entry's
/// sender device is in its user's signed device-list history, the newest list this device cached
/// under the user's pinned key (`trusted_list`), which keeps every device it ever listed. Unlike a
/// restored row (`restored_sender_verdict`), a shared entry fails closed: only `Listed` is shown.
/// `Unknown` is no verdict: the entry waits unseen for the list (`history::release_shared`).
pub(super) fn shared_sender(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    device: &[u8; 16],
) -> Result<SharedSender, StorageError> {
    Ok(match trusted_list(c, user)? {
        Ok(list) if list_refusal(&list, device).is_none() => SharedSender::Listed,
        Err(E_DEVICE_LIST_STALE | E_UMK_CHANGED) => SharedSender::Unknown,
        Ok(_) | Err(_) => SharedSender::Refused,
    })
}

/// Retracts the restored and shared rows of `(user, device)` in `group_id`, as a failed leaf's
/// accepted rows are retracted (`retract_matching`).
pub(super) fn retract_restored(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    user: &[u8; 16],
    device: &[u8; 16],
    code: &str,
) -> Result<usize, StorageError> {
    retract_matching(c, group_id, RetractBy::Restored(user, device), code)
}

/// A list ingest under the user's pinned key retracts, in every group, the restored and shared
/// rows of that user's devices the new list refuses (`list_refusal`). Only a store that holds a
/// restored row is read (`archive::RESTORED`).
pub(super) fn retract_refused_restored(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    list: &DeviceList,
) -> Result<usize, StorageError> {
    if !super::schema::meta_has(c, super::archive::RESTORED)? {
        return Ok(0);
    }
    let pairs: Vec<([u8; 16], [u8; 16])> = {
        let mut stmt = c.prepare(
            "SELECT DISTINCT group_id,sender_device FROM app_messages WHERE sender_user=?1 \
             AND provenance<>0 AND sender_sig_key IS NULL AND status=0",
        )?;
        stmt.query_map([user.as_slice()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    let mut retracted = 0;
    for (group, device) in pairs {
        if let Some(code) = list_refusal(list, &device) {
            retracted += retract_restored(c, &group, user, &device, code)?;
        }
    }
    Ok(retracted)
}

/// Walks the matching accepted rows in pages by seq, inside the caller's write unit: each page is
/// neutralized and unindexed, and the dependent edits, reactions and replies are refolded once per
/// distinct target. Memory is bounded by a page and the refold set, not by the history.
#[inline(never)]
fn retract_matching(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    by: RetractBy<'_>,
    code: &str,
) -> Result<usize, StorageError> {
    let (sql, a, b): (&str, &[u8], &[u8]) = match by {
        RetractBy::LegacyPair(user, device) => (
            "SELECT seq,msg_id,reply_to FROM app_messages WHERE sender_user=?2 AND group_id=?1 \
             AND sender_device=?3 AND sender_sig_key IS NULL AND status=0 AND seq>?4 ORDER BY seq LIMIT ?5",
            user.as_slice(),
            device.as_slice(),
        ),
        RetractBy::Leaf(key) => (
            "SELECT seq,msg_id,reply_to FROM app_messages WHERE group_id=?1 AND sender_sig_key=?2 \
             AND status=0 AND seq>?4 ORDER BY seq LIMIT ?5",
            key,
            &[],
        ),
        RetractBy::Restored(user, device) => (
            "SELECT seq,msg_id,reply_to FROM app_messages WHERE group_id=?1 AND sender_user=?2 \
             AND sender_device=?3 AND provenance<>0 AND sender_sig_key IS NULL AND status=0 \
             AND seq>?4 ORDER BY seq LIMIT ?5",
            user.as_slice(),
            device.as_slice(),
        ),
    };
    // What an unverified removal set aside of the same rows is retained evidence too.
    let hidden: Vec<i64> = {
        let sql = sql.replace("status=0", "status=2").replace(
            "seq>?4",
            "seq>?4 AND seq IN (SELECT h.seq FROM app_removal_held h WHERE h.group_id=?1)",
        );
        let mut stmt = c.prepare_cached(&sql)?;
        stmt.query_map(params![group_id.as_slice(), a, b, i64::MIN, -1], |r| {
            r.get(0)
        })?
        .collect::<Result<_, _>>()?
    };
    for seq in hidden {
        super::removals::drop_held(c, group_id, seq as u64)?;
    }
    let mut retracted = 0usize;
    let mut targets: BTreeSet<[u8; 16]> = BTreeSet::new();
    let mut cursor = i64::MIN;
    loop {
        let rows: Vec<RetractedRow> = {
            let mut stmt = c.prepare_cached(sql)?;
            stmt.query_map(
                params![group_id.as_slice(), a, b, cursor, RETRACT_PAGE],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?
            .collect::<Result<_, _>>()?
        };
        let Some(last) = rows.last() else { break };
        cursor = last.0;
        let full = rows.len() as i64 == RETRACT_PAGE;
        for (seq, own_id, reply_to) in rows {
            c.execute("UPDATE app_messages SET status=1,reason=?3,body='',envelope=NULL,edit_body=NULL,mention=0 WHERE group_id=?1 AND seq=?2", params![group_id.as_slice(),seq,code])?;
            c.execute(
                "DELETE FROM app_search_rows WHERE group_id=?1 AND seq=?2",
                params![group_id.as_slice(), seq],
            )?;
            retracted += 1;
            targets.extend([own_id, reply_to].into_iter().flatten());
        }
        if targets.len() >= REFOLD_FLUSH {
            refold_targets(c, group_id, &mut targets)?;
        }
        if !full {
            break;
        }
    }
    refold_targets(c, group_id, &mut targets)?;
    Ok(retracted)
}

fn refold_targets(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    targets: &mut BTreeSet<[u8; 16]>,
) -> Result<(), StorageError> {
    for target in std::mem::take(targets) {
        super::fold::refold(
            c,
            group_id,
            &target,
            &super::fold::FoldScope::Full,
            None,
            None,
        )?;
        if let Some(row) = super::fold::resolve(c, group_id, &target)? {
            super::search::index_fold(c, group_id, row.seq)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Leaf verdicts and the send gate.

/// Persist a failed authenticated-leaf verdict with its historical retraction.
/// The caller owns the same write unit as the unreadable incoming row.
#[cfg(test)]
pub(super) fn quarantine_device(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    user_id: &[u8; 16],
    device_id: &[u8; 16],
    code: &str,
) -> Result<(), StorageError> {
    record_quarantine(c, group_id, user_id, device_id, &[], code)?;
    retract_device(c, group_id, user_id, device_id, code)?;
    bump_generation(c)
}

/// The only writer of leaf verdicts. A changed-key send block is kept when a later verdict about
/// the same leaf arrives (a revocation must not release it); the answer is whether a row changed.
fn record_quarantine(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    user_id: &[u8; 16],
    device_id: &[u8; 16],
    signature_key: &[u8],
    code: &str,
) -> Result<bool, StorageError> {
    let changed = c.execute(
        "INSERT INTO app_quarantine(group_id,user_id,device_id,signature_key,code) VALUES(?1,?2,?3,?4,?5) \
         ON CONFLICT(group_id,user_id,device_id,signature_key) DO UPDATE SET code=excluded.code \
         WHERE app_quarantine.code<>excluded.code AND app_quarantine.code<>'E_UMK_CHANGED'",
        params![
            group_id.as_slice(),
            user_id.as_slice(),
            device_id.as_slice(),
            signature_key,
            code
        ],
    )?;
    Ok(changed > 0)
}

/// The one way a leaf verdict reaches storage. A pending verdict (`E_DEVICE_LIST_STALE`) writes
/// nothing and retracts nothing. A valid leaf ends its own earlier failed verdict (a device that
/// joined before the list naming it was ingested), never a changed-key block. Any other failure
/// quarantines the leaf by its authenticated key, retracts that key's accepted rows, and gives the
/// rows still held for the list from that leaf (`app_pending_history`, the scope
/// `revalidate_pending` releases) the verdict as their reason: a row held "waiting for the list"
/// whose device the list then refused is no longer waiting, and the two call for opposite actions.
/// The rows stay held, so a later list that validates the leaf still releases them (the reader's
/// worker reads the leaf again at its next ready, an epoch change of the group, a verify of the
/// contact, or a send the verdict refuses). A revoked device (`E_DEVICE_REVOKED`) is final instead:
/// its user removed it, so its held rows, also those held as unlisted before, take that reason
/// and lose their retained evidence, as its accepted rows lose theirs to the retraction, and
/// nothing releases them, not even a later list that names the device unrevoked. Answers whether
/// stored state changed.
fn apply_verdict(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    user: &[u8; 16],
    device: &[u8; 16],
    (leaf_index, signature_key): (u32, &[u8]),
    verdict: Result<(), &str>,
    credential: Option<&CredentialIdentity>,
) -> Result<bool, StorageError> {
    if verdict != Err(E_DEVICE_LIST_STALE) {
        mark_checked(c, group_id, user, leaf_index, signature_key, credential)?;
    }
    let code = match verdict {
        Ok(()) => {
            let cleared = c.execute(
                "DELETE FROM app_quarantine WHERE group_id=?1 AND user_id=?2 AND device_id=?3 \
                 AND signature_key=?4 AND code<>'E_UMK_CHANGED'",
                params![
                    group_id.as_slice(),
                    user.as_slice(),
                    device.as_slice(),
                    signature_key
                ],
            )?;
            return Ok(cleared > 0);
        }
        Err(code) if code == E_DEVICE_LIST_STALE => return Ok(false),
        Err(code) => code,
    };
    let recorded = record_quarantine(c, group_id, user, device, signature_key, code)?;
    let retracted = retract_signature(c, group_id, signature_key, code)?;
    let held = params![
        group_id.as_slice(),
        user.as_slice(),
        device.as_slice(),
        i64::from(leaf_index),
        code
    ];
    // Any other failure re-labels only rows still waiting for the list. A revocation re-labels every
    // row `revalidate_pending` could still release (its reason set), exactly the rows whose
    // evidence the DELETE below drops: no row keeps a releasable reason without its evidence.
    let relabelled = c.execute(
        "UPDATE app_messages SET reason=?5 WHERE group_id=?1 AND status=1 \
         AND (reason='E_DEVICE_LIST_STALE' OR (?5='E_DEVICE_REVOKED' AND reason IN \
         ('E_UMK_CHANGED','E_CREDENTIAL','E_DEVICE_UNLISTED','E_TIER_MISMATCH'))) \
         AND seq IN (SELECT seq FROM app_pending_history \
         WHERE group_id=?1 AND user_id=?2 AND device_id=?3 AND sender_leaf=?4)",
        held,
    )?;
    if code == E_DEVICE_REVOKED {
        let ended = c.execute(
            "DELETE FROM app_pending_history WHERE group_id=?1 AND user_id=?2 AND device_id=?3 \
             AND sender_leaf=?4",
            params![
                group_id.as_slice(),
                user.as_slice(),
                device.as_slice(),
                i64::from(leaf_index)
            ],
        )?;
        if ended > 0 {
            super::unlinked::owe(c)?;
        }
    }
    Ok(recorded || retracted > 0 || relabelled > 0)
}

/// Bot v2 Task 16: the list version and pinned key each current leaf was last judged under
/// (`apply_verdict`, a decided verdict only). `pending_leaves` omits a Bot's leaf whose row still
/// matches its user's cached list and pin, so a pushed list costs that user's leaves only. A row
/// for a leaf index that another leaf took (another signature key), or whose credential changed
/// under the same key (fix round 1, M-4: `credential_hash`), matches nothing.
const LEAF_CHECKED_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS app_leaf_checked (
  group_id BLOB NOT NULL CHECK(length(group_id)=16),
  leaf_index INTEGER NOT NULL,
  signature_key BLOB NOT NULL,
  user_id BLOB NOT NULL CHECK(length(user_id)=16),
  umk_pub BLOB NOT NULL CHECK(length(umk_pub)=32),
  version INTEGER NOT NULL,
  credential_hash BLOB NOT NULL CHECK(length(credential_hash)=32),
  PRIMARY KEY(group_id,leaf_index)
) WITHOUT ROWID;
";

/// The groups where a list, a pin or a key came in that not every leaf was judged by: the group did not load then
/// ([`mark_unjudged`]), or the list was pushed ([`mark_groups_of`]). Some leaf in them may be one that it refuses,
/// and no verdict says so. What could not be read is unknown, never empty: until [`audit_tree`] has gone through the whole tree,
/// the send gate judges its leaves itself ([`member_blocks`]).
const UNJUDGED_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS app_unjudged_groups (
  group_id BLOB PRIMARY KEY CHECK(length(group_id)=16)
) WITHOUT ROWID;
";

pub(super) fn ensure_unjudged(c: &rusqlite::Connection) -> Result<(), StorageError> {
    c.execute_batch(UNJUDGED_SCHEMA).map_err(Into::into)
}

pub(super) fn mark_unjudged(
    c: &rusqlite::Connection,
    groups: &[[u8; 16]],
) -> Result<(), StorageError> {
    let mut mark =
        c.prepare_cached("INSERT OR IGNORE INTO app_unjudged_groups(group_id) VALUES(?1)")?;
    for group in groups {
        mark.execute([group.as_slice()])?;
    }
    Ok(())
}

/// Marks every group that has or may have a leaf of `user` (`groups`, [`ClientCore::groups_with`]) or where one was
/// judged: their list or pin is another one now, and what was judged by the one before stands until somebody judges
/// again. That no verdict is stored says nothing: the leaf may have waited for its first list.
fn mark_groups_of(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    groups: &[[u8; 16]],
) -> Result<(), StorageError> {
    mark_unjudged(c, groups)?;
    c.prepare_cached(
        "INSERT OR IGNORE INTO app_unjudged_groups(group_id) \
         SELECT DISTINCT group_id FROM app_leaf_checked WHERE user_id=?1",
    )?
    .execute([user.as_slice()])?;
    Ok(())
}

fn is_unjudged(c: &rusqlite::Connection, group: &[u8; 16]) -> Result<bool, StorageError> {
    let found = c
        .prepare_cached("SELECT 1 FROM app_unjudged_groups WHERE group_id=?1")?
        .exists([group.as_slice()])?;
    Ok(found)
}

/// Creates `app_leaf_checked`, replacing a table of the first Task 16 shape (no
/// `credential_hash`): its rows are only a cache of judgements, so a dropped row makes its leaf
/// pending again, which is the safe direction.
pub(super) fn ensure_leaf_checked(c: &rusqlite::Connection) -> Result<(), StorageError> {
    let exists: bool = c
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='app_leaf_checked'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if exists {
        let has_hash: bool = c
            .query_row(
                "SELECT 1 FROM pragma_table_info('app_leaf_checked') WHERE name='credential_hash'",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !has_hash {
            c.execute_batch("DROP TABLE app_leaf_checked;")?;
        }
    }
    c.execute_batch(LEAF_CHECKED_SCHEMA)?;
    Ok(())
}

/// The hash of a leaf's credential that `app_leaf_checked` binds its judgement to.
fn credential_hash(credential: &CredentialIdentity) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"dilla leaf checked credential v1");
    hash.update(credential.encode());
    hash.finalize().into()
}

/// Records that the leaf was judged under its user's current cached list and pinned key. With no
/// cached list, or a key change pending, nothing is recorded: the leaf stays pending.
fn mark_checked(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    user: &[u8; 16],
    leaf_index: u32,
    signature_key: &[u8],
    credential: Option<&CredentialIdentity>,
) -> Result<(), StorageError> {
    c.execute(
        "DELETE FROM app_leaf_checked WHERE group_id=?1 AND leaf_index=?2",
        params![group_id.as_slice(), i64::from(leaf_index)],
    )?;
    // A leaf whose credential does not decode has no judgement to bind: it stays pending.
    let Some(credential) = credential else {
        return Ok(());
    };
    c.execute(
        "INSERT INTO app_leaf_checked(group_id,leaf_index,signature_key,user_id,umk_pub,version,credential_hash) \
         SELECT ?1,?2,?3,?4,p.umk_pub,l.version,?5 FROM app_device_lists l \
         JOIN app_trust_pins p ON p.user_id=l.user_id \
         WHERE l.user_id=?4 AND p.changed_umk IS NULL AND p.umk_pub=l.umk_pub",
        params![
            group_id.as_slice(),
            i64::from(leaf_index),
            signature_key,
            user.as_slice(),
            credential_hash(credential).as_slice()
        ],
    )?;
    Ok(())
}

/// Whether the leaf was judged under its user's current cached list and pinned key.
fn leaf_checked_current(
    c: &rusqlite::Connection,
    leaf: &LeafEvidence,
) -> Result<bool, StorageError> {
    let user = leaf.credential.user_id.as_bytes();
    Ok(c.query_row(
        "SELECT 1 FROM app_leaf_checked k \
         JOIN app_device_lists l ON l.user_id=k.user_id AND l.version=k.version \
         JOIN app_trust_pins p ON p.user_id=k.user_id AND p.umk_pub=k.umk_pub AND p.changed_umk IS NULL \
         WHERE k.group_id=?1 AND k.leaf_index=?2 AND k.signature_key=?3 AND k.user_id=?4 \
         AND k.credential_hash=?5",
        params![
            leaf.group_id.as_slice(),
            i64::from(leaf.leaf_index),
            leaf.dsk_pub.as_slice(),
            user.as_slice(),
            credential_hash(&leaf.credential).as_slice()
        ],
        |_| Ok(()),
    )
    .optional()?
    .is_some())
}

pub(super) fn bump_generation(c: &rusqlite::Connection) -> Result<(), StorageError> {
    let generation = schema::meta_get(c, "trust_generation")?
        .and_then(|v| crate::cbor::decode_strict(&v, |d| d.uint()).ok())
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| StorageError::Codec("trust generation overflow".into()))?;
    let mut encoded = Encoder::new();
    encoded.uint(generation);
    schema::meta_put(c, "trust_generation", &encoded.into_vec())
}

/// A verified Remove releases only the affected group's changed-key send block.
pub(super) fn clear_group_block(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    user_id: &[u8; 16],
    device_id: &[u8; 16],
    signature_key: &[u8],
) -> Result<(), StorageError> {
    let changed = c.execute(
        "DELETE FROM app_quarantine WHERE group_id=?1 AND user_id=?2 AND device_id=?3 AND signature_key=?4 AND code='E_UMK_CHANGED'",
        params![group_id.as_slice(), user_id.as_slice(), device_id.as_slice(), signature_key],
    )?;
    if changed > 0 {
        bump_generation(c)?;
    }
    Ok(())
}

/// The verdict that blocks sending to `group`, if any (controller ruling 2: fail closed for
/// confidentiality). Every member leaf is looked up by its authenticated signature key, decodable
/// or not; a changed-key block wins over other failures. A row of a leaf that left the group (any
/// validated Remove, also one this device committed) does not count, so a Remove releases that
/// group only. A legacy row without a leaf key matches its user and device (or, if its owner was
/// ambiguous, its device) so a migrated block is not lost.
pub(super) fn send_block(
    c: &rusqlite::Connection,
    group: &DillaGroup,
    group_id: &[u8; 16],
) -> Result<Option<&'static str>, StorageError> {
    let mut found = None;
    for (_, code) in member_blocks(c, group, group_id)? {
        if code == E_UMK_CHANGED {
            return Ok(Some(code));
        }
        found.get_or_insert(code);
    }
    Ok(found)
}

/// A member leaf's stored verdict, with the leaf's user when its credential decodes.
type MemberBlock = (Option<[u8; 16]>, &'static str);

/// A person in [`ClientCore::trust_state`].
struct TrustRow {
    user: [u8; 16],
    umk: [u8; 32],
    first_seen: i64,
    verified: i64,
    changed: Option<[u8; 32]>,
    /// The code of a leaf of theirs that is refused.
    blocked: Option<&'static str>,
}

fn encode_trust(rows: &[TrustRow]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(rows.len());
    for row in rows {
        e.array(6)
            .bytes(&row.user)
            .bytes(&row.umk)
            .uint(row.first_seen.max(0) as u64)
            .uint(u64::from(row.verified == 1))
            .opt_bytes(row.changed.as_ref().map(|v| v.as_slice()));
        match row.blocked {
            Some(code) => e.text(code),
            None => e.null(),
        };
    }
    e.into_vec()
}

/// The stored verdict of each member leaf of `group` that has one, with the leaf's user when its
/// credential decodes. The one lookup of a live leaf's verdict, for the send gate and trust_state.
/// In a group marked unjudged ([`UNJUDGED_SCHEMA`]) a leaf without one is judged here, as `audit_tree`
/// will: a pending leaf blocks no text, this device's own leaf is not judged.
fn member_blocks(
    c: &rusqlite::Connection,
    group: &DillaGroup,
    group_id: &[u8; 16],
) -> Result<Vec<MemberBlock>, StorageError> {
    let mut stmt = c.prepare_cached(
        "SELECT code FROM app_quarantine WHERE group_id=?1 AND (signature_key=?2 \
         OR (signature_key=x'' AND device_id=?4 AND user_id IN (?3,zeroblob(16)))) \
         ORDER BY code='E_UMK_CHANGED' DESC LIMIT 1",
    )?;
    let mut out = Vec::new();
    let unjudged = is_unjudged(c, group_id)?;
    for member in group.members() {
        let live = if unjudged && member.index != group.own_leaf_index() {
            match extract_leaf(group_id, group, [0; 32], member.clone()) {
                Ok(leaf) => leaf_verdict(c, &leaf)?.err(),
                Err(_) => Some(E_CREDENTIAL),
            }
        } else {
            None
        };
        let pair = BasicCredential::try_from(member.credential)
            .ok()
            .and_then(|basic| CredentialIdentity::decode(basic.identity()).ok())
            .map(|identity| (*identity.user_id.as_bytes(), *identity.device_id.as_bytes()));
        let code: Option<String> = stmt
            .query_row(
                params![
                    group_id.as_slice(),
                    member.signature_key.as_slice(),
                    pair.map(|p| p.0.to_vec()),
                    pair.map(|p| p.1.to_vec())
                ],
                |r| r.get(0),
            )
            .optional()?;
        let live = live.filter(|code| *code != E_DEVICE_LIST_STALE);
        if let Some(code) = code.as_deref().or(live) {
            out.push((pair.map(|p| p.0), block_code(code)));
        }
    }
    Ok(out)
}

/// Step 2 of the call gate (L-CORE-50, ruling RV-1, fail closed): every current leaf of `group`
/// but this device's own is judged by `leaf_verdict` against the cached signed list, so a call
/// refuses a pending leaf (`E_DEVICE_LIST_STALE`), which text sending lets through: audio would
/// reach the pending device. A leaf whose credential does not decode is `E_CREDENTIAL`. A hard
/// verdict is answered before a pending one, so a pending leaf never hides a failed one (the join
/// tolerates the pending answer alone).
pub(super) fn call_leaves_verdict(
    c: &rusqlite::Connection,
    group: &DillaGroup,
    group_id: &[u8; 16],
    own_user: &[u8; 16],
    own_device: &[u8; 16],
) -> Result<Result<(), &'static str>, StorageError> {
    let own_leaf = group.own_leaf_index().u32();
    let mut pending = false;
    for member in group.members() {
        let index = member.index.u32();
        let Ok(leaf) = extract_leaf(group_id, group, [0; 32], member) else {
            return Ok(Err(E_CREDENTIAL));
        };
        if index == own_leaf
            && leaf.credential.user_id.as_bytes() == own_user
            && leaf.credential.device_id.as_bytes() == own_device
        {
            continue;
        }
        match leaf_verdict(c, &leaf)? {
            Ok(()) => {}
            Err(E_DEVICE_LIST_STALE) => pending = true,
            Err(code) => return Ok(Err(code)),
        }
    }
    Ok(if pending {
        Err(E_DEVICE_LIST_STALE)
    } else {
        Ok(())
    })
}

/// The send block of a group whose MLS state does not load: any stored verdict row of it, a
/// changed-key one first (fail closed), as `send_block_code` answers for such a group. Without one, a
/// group marked unjudged ([`UNJUDGED_SCHEMA`]) blocks as one whose lists are not known.
pub(super) fn stored_block(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
) -> Result<Option<&'static str>, StorageError> {
    let code: Option<String> = c
        .query_row(
            "SELECT code FROM app_quarantine WHERE group_id=?1 ORDER BY code='E_UMK_CHANGED' DESC LIMIT 1",
            [group_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match code {
        Some(code) => Some(block_code(&code)),
        None => is_unjudged(c, group_id)?.then_some(E_DEVICE_LIST_STALE),
    })
}

/// The stored verdict as the refusal `send_prepare` and `send_encrypt` answer with.
/// The stored verdict rows of a group whose MLS state cannot be read, each with its user (none
/// for a row stored without one): the fail-closed answer for an unloadable group.
fn stored_blocks(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
) -> Result<Vec<MemberBlock>, StorageError> {
    let mut stmt = c.prepare_cached("SELECT user_id,code FROM app_quarantine WHERE group_id=?1")?;
    let rows = stmt.query_map([group_id.as_slice()], |r| {
        let user: Vec<u8> = r.get(0)?;
        let code: String = r.get(1)?;
        let user = <[u8; 16]>::try_from(user.as_slice()).ok();
        Ok((user.filter(|u| *u != [0; 16]), block_code(&code)))
    })?;
    rows.collect::<Result<_, _>>().map_err(Into::into)
}

fn block_code(code: &str) -> &'static str {
    [
        E_UMK_CHANGED,
        E_DEVICE_UNLISTED,
        E_DEVICE_REVOKED,
        E_TIER_MISMATCH,
    ]
    .into_iter()
    .find(|known| *known == code)
    .unwrap_or(E_CREDENTIAL)
}

pub(super) fn member_devices(group: &DillaGroup) -> Vec<([u8; 16], [u8; 16], [u8; 32])> {
    group
        .members()
        .into_iter()
        .filter_map(|member| {
            let basic = BasicCredential::try_from(member.credential).ok()?;
            let identity = CredentialIdentity::decode(basic.identity()).ok()?;
            let signature_key = member.signature_key.as_slice().try_into().ok()?;
            Some((
                *identity.user_id.as_bytes(),
                *identity.device_id.as_bytes(),
                signature_key,
            ))
        })
        .collect()
}

pub(super) fn clear_removed_blocks(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    before: &[([u8; 16], [u8; 16], [u8; 32])],
    after: &[([u8; 16], [u8; 16], [u8; 32])],
) -> Result<(), StorageError> {
    for (user, device, sig) in before.iter().filter(|leaf| !after.contains(leaf)) {
        clear_group_block(c, group_id, user, device, sig)?;
    }
    Ok(())
}

type LeafFingerprint = (u32, Vec<u8>);

pub(super) fn member_fingerprints(group: &DillaGroup) -> Vec<LeafFingerprint> {
    group
        .members()
        .into_iter()
        .map(|member| (member.index.u32(), member.signature_key.as_slice().to_vec()))
        .collect()
}

#[allow(clippy::too_many_arguments)] // Carries the complete authenticated tree transition into one audit write.
fn audit_failed_leaf(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    epoch: u64,
    fingerprint: &LeafFingerprint,
    user: &[u8; 16],
    device: &[u8; 16],
    code: &str,
    author: Option<(&[u8; 16], &[u8; 16])>,
    previous: Option<&[LeafFingerprint]>,
) -> Result<(), StorageError> {
    // A failed Add is charged to the new leaf alone. Quarantining its committer
    // lets an attacker put a bad leaf in an honest member's commit to block that member.
    let added_by = author.filter(|_| previous.is_some_and(|old| !old.contains(fingerprint)));
    // One row per leaf and verdict: a failed leaf left in the tree does not add a row per epoch.
    c.execute(
        "INSERT INTO app_trust_audit \
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9 WHERE NOT EXISTS(SELECT 1 FROM app_trust_audit \
         WHERE group_id=?1 AND user_id=?2 AND device_id=?3 AND signature_key=?6 AND code=?7) \
         ON CONFLICT DO UPDATE SET code=excluded.code,added_by_user=COALESCE(excluded.added_by_user,app_trust_audit.added_by_user),added_by_device=COALESCE(excluded.added_by_device,app_trust_audit.added_by_device)",
        params![group_id.as_slice(),user.as_slice(),device.as_slice(),epoch as i64,
            fingerprint.0 as i64,&fingerprint.1,code,added_by.map(|a|a.0.as_slice()),added_by.map(|a|a.1.as_slice())],
    )?;
    Ok(())
}

fn extract_leaf(
    group_id: &[u8; 16],
    group: &DillaGroup,
    tree_hash: [u8; 32],
    member: Member,
) -> Result<LeafEvidence, ClientError> {
    let basic = BasicCredential::try_from(member.credential).map_err(|_| failure(E_CREDENTIAL))?;
    let credential =
        CredentialIdentity::decode(basic.identity()).map_err(|_| failure(E_CREDENTIAL))?;
    let dsk_pub: [u8; 32] = member
        .signature_key
        .as_slice()
        .try_into()
        .map_err(|_| failure(E_CREDENTIAL))?;
    Ok(LeafEvidence {
        group_id: *group_id,
        epoch: group.epoch(),
        tree_hash,
        leaf_index: member.index.u32(),
        credential,
        dsk_pub,
    })
}

/// Recheck the authenticated application sender and the current signed-list cache before display.
pub(super) fn validate_cached_sender(
    c: &rusqlite::Connection,
    group: &DillaGroup,
    group_id: &[u8; 16],
    received: &ReceivedApplication,
) -> Result<(), ClientError> {
    validate_cached_leaf_sender(c, group, group_id, received.sender_leaf, &received.sender)
}

/// `validate_cached_sender` for a message read raw (`DillaProcessed::Raw`: a play payload): the
/// sender's leaf `sender_leaf`, carrying `sender`, validates against its cached signed list now.
pub(super) fn validate_cached_leaf_sender(
    c: &rusqlite::Connection,
    group: &DillaGroup,
    group_id: &[u8; 16],
    sender_leaf: u32,
    sender: &CredentialIdentity,
) -> Result<(), ClientError> {
    let member = group
        .member_at(sender_leaf)
        .ok_or_else(|| failure(E_CREDENTIAL))?;
    let leaf = extract_leaf(group_id, group, [0; 32], member)?;
    if leaf.credential != *sender {
        return Err(failure(E_CREDENTIAL));
    }
    validate_cached_leaf(c, &leaf)
}

fn validate_cached_leaf(c: &rusqlite::Connection, leaf: &LeafEvidence) -> Result<(), ClientError> {
    leaf_verdict(c, leaf)
        .map_err(ClientError::from)?
        .map_err(failure)
}

/// The one judgement of an authenticated leaf against its user's pin and cached signed list.
/// The outer error is storage; the inner one the verdict code. Rule 2 (the pinned UMK) is
/// decided before rule 3 (the newest signed list), as `protocol/03-identity.md` orders them:
/// - a leaf of the pending changed key is `E_UMK_CHANGED` (it blocks the groups holding it);
/// - while a change is pending, a leaf of the pinned key is pending (`E_DEVICE_LIST_STALE`): a
///   list signed under an unverified key neither revokes it nor vouches for it;
/// - any other key is `E_CREDENTIAL` (D1-prime: a leaf not backed by its user's verified signed
///   list only ever fails itself);
/// - otherwise the newest signed list decides (`E_DEVICE_UNLISTED`, `E_DEVICE_REVOKED`,
///   `E_TIER_MISMATCH`).
#[inline(never)]
fn leaf_verdict(
    c: &rusqlite::Connection,
    leaf: &LeafEvidence,
) -> Result<Result<(), &'static str>, StorageError> {
    if leaf.credential.verify_signatures(&leaf.dsk_pub).is_err() {
        return Ok(Err(E_CREDENTIAL));
    }
    let user = leaf.credential.user_id.as_bytes();
    // The pin is judged first: the own account's pin exists before any of its lists is cached.
    let pin = read_pin(c, user)?;
    let key = leaf.credential.umk_pub;
    match pin.map(|pin| (pin.umk, pin.changed)) {
        Some((_, Some(pending))) if pending == key => return Ok(Err(E_UMK_CHANGED)),
        Some((pinned, Some(_))) if pinned == key => return Ok(Err(E_DEVICE_LIST_STALE)),
        Some((_, Some(_))) => return Ok(Err(E_CREDENTIAL)),
        // A leaf of the own user under another key than this device's own (F3 ruling).
        Some((pinned, None)) if pinned != key => {
            let own = own_user_key(c)?.is_some_and(|(own, _)| own == *user);
            return Ok(Err(if own { E_UMK_CHANGED } else { E_CREDENTIAL }));
        }
        Some((_, None)) | None => {}
    }
    let cached: Option<(Vec<u8>, [u8; 32], [u8; 32])> = c
        .query_row(
            "SELECT list,umk_pub,ssk_pub FROM app_device_lists WHERE user_id=?1",
            [user.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((bytes, umk, ssk)) = cached else {
        return Ok(Err(E_DEVICE_LIST_STALE));
    };
    if umk != key || ssk != leaf.credential.ssk_pub {
        return Ok(Err(E_CREDENTIAL));
    }
    let Ok(list) = DeviceList::decode(&bytes) else {
        return Ok(Err(E_CREDENTIAL));
    };
    if list.unsigned.user_id != leaf.credential.user_id || list.verify(&ssk).is_err() {
        return Ok(Err(E_CREDENTIAL));
    }
    if let Err(e) = list.check_leaf(
        &leaf.credential.device_id,
        &leaf.dsk_pub,
        leaf.credential.tier,
    ) {
        return Ok(Err(ClientError::from(e).code));
    }
    // Task S1 part 2: the credential's self-signed kind must be the kind the instance attests
    // for the account (account_kind.rs). A wrong kind is E_CREDENTIAL; a missing or unverifiable
    // attestation, once this client has seen one, leaves the leaf pending.
    if let Some(code) = super::account_kind::leaf_kind_verdict(c, &leaf.credential)? {
        return Ok(Err(code));
    }
    // A cached list without its pin (never written apart by ingest) vouches for nobody.
    Ok(if pin.is_some() {
        Ok(())
    } else {
        Err(E_DEVICE_LIST_STALE)
    })
}

/// Rebind locally retained, MLS-authenticated evidence to the current tree before release.
pub(super) fn validate_pending_sender(
    c: &rusqlite::Connection,
    group: &DillaGroup,
    group_id: &[u8; 16],
    sender_leaf: u32,
    sender_credential: &[u8],
) -> Result<(), ClientError> {
    let member = group
        .member_at(sender_leaf)
        .ok_or_else(|| failure(E_CREDENTIAL))?;
    let leaf = extract_leaf(group_id, group, [0; 32], member)?;
    if leaf.credential.encode() != sender_credential {
        return Err(failure(E_CREDENTIAL));
    }
    validate_cached_leaf(c, &leaf)
}

/// Check each current authenticated tree member at an MLS state transition.
/// Missing history remains pending; a failed leaf is neutralized by its own leaf identity.
pub(super) fn audit_tree(
    c: &rusqlite::Connection,
    group: &DillaGroup,
    group_id: &[u8; 16],
    own_user: &[u8; 16],
    own_device: &[u8; 16],
    author: Option<(&[u8; 16], &[u8; 16])>,
    previous: Option<&[LeafFingerprint]>,
) -> Result<(), StorageError> {
    for member in group.members() {
        audit_member(
            c, group, group_id, own_user, own_device, member, author, previous,
        )?;
    }
    c.prepare_cached("DELETE FROM app_unjudged_groups WHERE group_id=?1")?
        .execute([group_id.as_slice()])?;
    Ok(())
}

/// A failed application sender is charged to its own leaf: one verdict, not a re-verification
/// of every member's signed list per refused message.
pub(super) fn audit_sender(
    c: &rusqlite::Connection,
    group: &DillaGroup,
    group_id: &[u8; 16],
    own_user: &[u8; 16],
    own_device: &[u8; 16],
    sender_leaf: u32,
) -> Result<(), StorageError> {
    match group.member_at(sender_leaf) {
        Some(member) => audit_member(c, group, group_id, own_user, own_device, member, None, None),
        None => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)] // The tree transition's evidence, as audit_tree receives it.
fn audit_member(
    c: &rusqlite::Connection,
    group: &DillaGroup,
    group_id: &[u8; 16],
    own_user: &[u8; 16],
    own_device: &[u8; 16],
    member: Member,
    author: Option<(&[u8; 16], &[u8; 16])>,
    previous: Option<&[LeafFingerprint]>,
) -> Result<(), StorageError> {
    let fingerprint = (member.index.u32(), member.signature_key.as_slice().to_vec());
    let (user, device, code, credential) = match extract_leaf(group_id, group, [0; 32], member) {
        Ok(leaf) => {
            let user = *leaf.credential.user_id.as_bytes();
            let device = *leaf.credential.device_id.as_bytes();
            if &user == own_user
                && &device == own_device
                && fingerprint.0 == group.own_leaf_index().u32()
            {
                return Ok(());
            }
            match leaf_verdict(c, &leaf)? {
                Ok(()) => {
                    if apply_verdict(
                        c,
                        group_id,
                        &user,
                        &device,
                        (fingerprint.0, &fingerprint.1),
                        Ok(()),
                        Some(&leaf.credential),
                    )? {
                        bump_generation(c)?;
                    }
                    return Ok(());
                }
                Err(code) => (user, device, code, Some(leaf.credential)),
            }
        }
        Err(_) => {
            // A credential without a decodable identity has no authenticated user/device
            // pair. Reserve the zero user and derive a stable opaque device key from the
            // authenticated tree position and signature key. It is never treated as a
            // verified device-list entry, but its own leaf gets a failed verdict.
            let mut hash = Sha256::new();
            hash.update(b"dilla undecodable leaf v1");
            hash.update(group_id);
            hash.update(fingerprint.0.to_be_bytes());
            hash.update(&fingerprint.1);
            let digest = hash.finalize();
            let mut opaque_device = [0u8; 16];
            opaque_device.copy_from_slice(&digest[..16]);
            ([0; 16], opaque_device, E_CREDENTIAL, None)
        }
    };
    if code == E_DEVICE_LIST_STALE {
        return Ok(());
    }
    if apply_verdict(
        c,
        group_id,
        &user,
        &device,
        (fingerprint.0, &fingerprint.1),
        Err(code),
        credential.as_ref(),
    )? {
        bump_generation(c)?;
    }
    audit_failed_leaf(
        c,
        group_id,
        group.epoch(),
        &fingerprint,
        &user,
        &device,
        code,
        author,
        previous,
    )
}

/// A proposed Add's verdict. A leaf whose signed history was fetched and failed
/// (`device_list_ingest_add` recorded the verdict) answers that failure rather than looking
/// unfetched, so it is left out of the commit instead of refusing every commit (ruling 3).
pub(super) fn validate_proposed_add(
    c: &rusqlite::Connection,
    kp: &KeyPackage,
) -> Result<(), ClientError> {
    let leaf = leaf_from_key_package(kp)?;
    match leaf_verdict(c, &leaf)? {
        Err(E_DEVICE_LIST_STALE) => {
            let failed: Option<String> = c
                .query_row(
                    "SELECT code FROM app_quarantine WHERE user_id=?1 AND device_id=?2 AND signature_key=?3 LIMIT 1",
                    params![
                        leaf.credential.user_id.as_bytes().as_slice(),
                        leaf.credential.device_id.as_bytes().as_slice(),
                        leaf.dsk_pub.as_slice()
                    ],
                    |r| r.get(0),
                )
                .optional()
                .map_err(StorageError::from)?;
            Err(failure(
                failed.map_or(E_DEVICE_LIST_STALE, |code| block_code(&code)),
            ))
        }
        verdict => verdict.map_err(failure),
    }
}

fn leaf_from_key_package(kp: &KeyPackage) -> Result<LeafEvidence, ClientError> {
    let node = kp.leaf_node();
    let basic =
        BasicCredential::try_from(node.credential().clone()).map_err(|_| failure(E_CREDENTIAL))?;
    let credential =
        CredentialIdentity::decode(basic.identity()).map_err(|_| failure(E_CREDENTIAL))?;
    let dsk_pub: [u8; 32] = node
        .signature_key()
        .as_slice()
        .try_into()
        .map_err(|_| failure(E_CREDENTIAL))?;
    let leaf = LeafEvidence {
        group_id: [0; 16],
        epoch: 0,
        tree_hash: [0; 32],
        leaf_index: 0,
        credential,
        dsk_pub,
    };
    Ok(leaf)
}

/// This device's own exact leaf identity, which no trust verdict is applied to.
type OwnLeaf = Option<([u8; 16], [u8; 16], [u8; 32])>;

fn is_own(own: &OwnLeaf, leaf: &LeafEvidence) -> bool {
    own.is_some_and(|(user, device, dsk)| {
        leaf.credential.user_id.as_bytes() == &user
            && leaf.credential.device_id.as_bytes() == &device
            && leaf.dsk_pub == dsk
    })
}

/// What one [`ClientCore::device_list_ingest_places`] judged.
pub struct PlacesJudged {
    /// The answers for the first of the places, at least one of them: the version each is judged under, or why it is refused.
    /// The other places are for the next call.
    pub answers: Vec<Result<u64, ClientError>>,
    /// The signed history to give the next call, which starts where this one's ingests left the cached list.
    pub history: Vec<u8>,
}

/// The ingests one [`ClientCore::device_list_ingest_places`] makes: what a person needs whose list is new, and no more
/// than others can wait for.
const INGESTS_AT_ONCE: usize = 2;

/// The user and self-signing keys under which `head` is ingested and cached, and nothing is left to judge
/// ([`ClientCore::device_list_ingest_places`]).
struct SettledKeys {
    keys: ([u8; 32], [u8; 32]),
    head: DeviceList,
    /// The credential of the leaf checked last since.
    last: Option<Vec<u8>>,
}

impl SettledKeys {
    fn are_of(&self, leaf: &LeafEvidence) -> bool {
        self.keys == (leaf.credential.umk_pub, leaf.credential.ssk_pub)
    }
}

/// What an accepted [`ClientCore::device_list_ingest`] cached: the version its answer names, and the history that starts
/// there, which is the head alone. The next ingest of the same person anchors on it.
fn accepted_head(verdict: &[u8], history_body: &[u8]) -> Result<(u64, Vec<u8>), ClientError> {
    let stale = |_| failure(E_DEVICE_LIST_STALE);
    let version = crate::cbor::decode_strict(verdict, |d| {
        d.array(3)?;
        let version = d.uint()?;
        d.uint()?;
        d.uint()?;
        Ok(version)
    })
    .map_err(stale)?;
    let rows = wire::decode_history_body(history_body).map_err(stale)?;
    let head = rows
        .last()
        .filter(|row| row.version == version)
        .ok_or_else(|| failure(E_DEVICE_LIST_STALE))?;
    let mut e = Encoder::new();
    e.array(1)
        .array(4)
        .uint(head.version)
        .bytes(&head.blob)
        .bytes(&head.ssk_signature)
        .bytes(&head.prev_hash);
    Ok((version, e.into_vec()))
}

impl ClientCore {
    pub fn trust_generation(&self) -> Result<u64, ClientError> {
        self.read(|c| {
            Ok(schema::meta_get(c, "trust_generation")?
                .and_then(|v| crate::cbor::decode_strict(&v, |d| d.uint()).ok())
                .unwrap_or(0))
        })
    }

    fn own_leaf(&self) -> OwnLeaf {
        self.own()
            .ok()
            .map(|own| (own.user_id, own.device_id, own.dsk_pub))
    }

    /// The send gate of `send_prepare`: the live tree when the group can be loaded, otherwise
    /// any verdict row of the group (fail closed). Public so the page can pause its composer on
    /// the same verdict the core refuses a send with.
    pub fn send_block_code(
        &self,
        group_id: &[u8; 16],
    ) -> Result<Option<&'static str>, ClientError> {
        Ok(self.send_gate(group_id)?.map(|(code, _)| code))
    }

    /// Whether the group's send block (the code `send_block_code` answers) is held only by leaves
    /// of the own user: the page then names the own account, not a contact, as the reason. False
    /// when nothing blocks, and for a group whose state does not load (its rows are not judged by
    /// user).
    pub fn send_block_own(&self, group_id: &[u8; 16]) -> Result<bool, ClientError> {
        Ok(self.send_gate(group_id)?.is_some_and(|(_, own)| own))
    }

    fn send_gate(&self, group_id: &[u8; 16]) -> Result<Option<(&'static str, bool)>, ClientError> {
        let cached = self.groups.get(group_id);
        // A group state that does not load answers from the stored rows too (fail closed).
        let loaded = if cached.is_none() {
            DillaGroup::load(&self.provider, &GroupId::from_slice(group_id)).unwrap_or(None)
        } else {
            None
        };
        let own_user = self.own().ok().map(|own| own.user_id);
        match cached.or(loaded.as_ref()) {
            Some(group) => self.read(|c| {
                let blocks = member_blocks(c, group, group_id)?;
                // As send_block: a changed-key block wins, else the first.
                let code = blocks
                    .iter()
                    .map(|(_, k)| *k)
                    .find(|k| *k == E_UMK_CHANGED)
                    .or(blocks.first().map(|(_, k)| *k));
                Ok(code.map(|code| {
                    let mut holders = blocks.iter().filter(|(_, k)| *k == code);
                    (
                        code,
                        own_user.is_some() && holders.all(|(u, _)| *u == own_user),
                    )
                }))
            }),
            None => self.read(|c| Ok(stored_block(c, group_id)?.map(|code| (code, false)))),
        }
    }

    fn candidate_leaves(
        &mut self,
        group_id: &[u8; 16],
        proposals_body: &[u8],
    ) -> Result<Vec<(u64, LeafEvidence)>, ClientError> {
        let proposals = wire::decode_proposals_body(proposals_body)?;
        let mut group = self
            .take_group(group_id)?
            .ok_or_else(|| failure(E_CORE_NOT_FOUND))?;
        let result = (|| {
            let mut out = Vec::new();
            for (index, item) in proposals.iter().enumerate() {
                if item.void {
                    continue;
                }
                let Ok(message) = wire::protocol_message(&item.blob) else {
                    continue;
                };
                if message.epoch().as_u64() != group.epoch() {
                    continue;
                }
                let Ok(DillaProcessed::Proposal(proposal)) =
                    group.process_message(&self.provider, message)
                else {
                    continue;
                };
                if let openmls::prelude::Proposal::Add(add) = proposal.proposal() {
                    let mut leaf = leaf_from_key_package(add.key_package())?;
                    leaf.group_id = *group_id;
                    leaf.epoch = group.epoch();
                    leaf.tree_hash = group.tree_hash(&self.provider, self.signer()?)?;
                    out.push((index as u64, leaf));
                }
            }
            Ok(out)
        })();
        self.keep_group(*group_id, group);
        result
    }

    /// Authenticated Add candidates from the exact proposal body a commit will consume.
    pub fn proposed_adds(
        &mut self,
        group_id: &[u8; 16],
        proposals_body: &[u8],
    ) -> Result<Vec<u8>, ClientError> {
        let leaves = self.candidate_leaves(group_id, proposals_body)?;
        let mut e = Encoder::new();
        e.array(leaves.len());
        for (index, leaf) in leaves {
            let user = leaf.credential.user_id.as_bytes();
            let cached: Option<i64> = self.read(|c| {
                c.query_row(
                    "SELECT version FROM app_device_lists WHERE user_id=?1",
                    [user.as_slice()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(Into::into)
            })?;
            e.array(3)
                .uint(index)
                .bytes(user)
                .uint(cached.unwrap_or(0).max(0) as u64);
        }
        Ok(e.into_vec())
    }

    #[allow(clippy::too_many_arguments)] // Mirrors the bounded signed-history ABI with proposal evidence.
    pub fn device_list_ingest_add(
        &mut self,
        group_id: &[u8; 16],
        proposals_body: &[u8],
        index: u64,
        requested_user: &[u8; 16],
        history_body: &[u8],
        head_list: &[u8],
        now: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let leaf = self
            .candidate_leaves(group_id, proposals_body)?
            .into_iter()
            .find(|(i, _)| *i == index)
            .map(|(_, leaf)| leaf)
            .ok_or_else(|| failure(E_DEVICE_LIST_STALE))?;
        let evidence = leaf.clone();
        let result = self.ingest_leaf(leaf, requested_user, history_body, head_list, now, false);
        if result.is_ok() {
            let _ = self.release_shared_history(requested_user);
        }
        // A fetched history that fails this candidate is its verdict: kept by its leaf identity
        // so the commit leaves the Add out instead of asking for a fetch again (ruling 3). An
        // incomplete or substituted history (`E_DEVICE_LIST_STALE`) stays a refusal to retry.
        if let Err(e) = &result {
            let verdict = [
                E_CREDENTIAL,
                E_DEVICE_UNLISTED,
                E_DEVICE_REVOKED,
                E_TIER_MISMATCH,
                E_UMK_CHANGED,
            ]
            .into_iter()
            .find(|code| *code == e.code);
            if let Some(code) =
                verdict.filter(|_| evidence.credential.user_id.as_bytes() == requested_user)
            {
                self.write(|_, u| {
                    u.with_conn(|c| {
                        record_quarantine(
                            c,
                            &evidence.group_id,
                            requested_user,
                            evidence.credential.device_id.as_bytes(),
                            &evidence.dsk_pub,
                            code,
                        )
                        .map(drop)
                    })
                    .map_err(ClientError::from)
                })?;
            }
        }
        result
    }

    /// Calls `f` with each active group (state 2), from the cache or loaded from the store. A group whose MLS state does
    /// not load is listed in `unloadable`, so that one bad group never stops the others.
    fn each_active_group(
        &self,
        f: &mut GroupVisitor<'_>,
        unloadable: &mut Vec<Unloadable>,
    ) -> Result<(), ClientError> {
        let ids = self.active_groups(false, None)?;
        self.walk_groups(&ids, Some(unloadable), &mut |id, group| {
            f(id, group).map(ControlFlow::Continue)
        })
    }

    /// The ids of the active groups, in order; with `from`, from that one on. However many: an id is 16 bytes, and a
    /// walk has one group in memory at a time.
    ///
    /// With `staged_calls`, a staged call group (state 1, kind 1: joined locally, its external commit not yet posted) is
    /// one of them: `pending_leaves` lists its leaves so the worker can refresh their lists before `call_join_check`
    /// lets it post the commit (ruling RV-1).
    fn active_groups(
        &self,
        staged_calls: bool,
        from: Option<[u8; 16]>,
    ) -> Result<Vec<[u8; 16]>, ClientError> {
        self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT group_id FROM app_groups WHERE (state=2 OR (?1 AND state=1 AND kind=1)) \
                 AND (?2 IS NULL OR group_id>=?2) ORDER BY group_id",
            )?;
            let from = from.as_ref().map(<[u8; 16]>::as_slice);
            stmt.query_map(params![staged_calls, from], |r| r.get(0))?
                .collect::<Result<_, _>>()
                .map_err(Into::into)
        })
    }

    /// `f` with each of these groups until it breaks off, from the cache or loaded from the store. A group that does not
    /// load is listed in `unloadable`; without that it ends the walk.
    fn walk_groups(
        &self,
        ids: &[[u8; 16]],
        mut unloadable: Option<&mut Vec<Unloadable>>,
        f: &mut GroupStep<'_>,
    ) -> Result<(), ClientError> {
        for id in ids {
            let loaded;
            let group = match self.groups.get(id) {
                Some(group) => group,
                None => {
                    let load = DillaGroup::load(&self.provider, &GroupId::from_slice(id))
                        .map_err(ClientError::from)
                        .and_then(|group| group.ok_or_else(|| failure(E_CORE_NOT_FOUND)));
                    match (load, unloadable.as_mut()) {
                        (Ok(group), _) => {
                            loaded = group;
                            &loaded
                        }
                        (Err(e), Some(skipped)) => {
                            skipped.push((*id, e.code));
                            continue;
                        }
                        (Err(e), None) => return Err(e),
                    }
                }
            };
            if f(id, group)?.is_break() {
                break;
            }
        }
        Ok(())
    }

    /// How often this core went through every active group to find a person's leaves: the measure of a trust pass's
    /// cost, for its tests.
    #[doc(hidden)]
    pub fn leaf_walks(&self) -> u64 {
        self.leaf_walks.get()
    }

    /// The user's leaves in every active group: from the leaves kept since the last [`Self::write`], or from the groups,
    /// which are gone through once for everybody then. With the groups that did not load: whoever judges by these leaves
    /// marks them ([`mark_unjudged`]), in the same write.
    fn current_user_leaves(
        &mut self,
        user: &[u8; 16],
    ) -> Result<(Vec<LeafEvidence>, Vec<[u8; 16]>), ClientError> {
        if self.leaves.is_none() {
            // Best effort: a group that is not audited stays marked.
            let _ = self.audit_unjudged();
            self.leaf_walks.set(self.leaf_walks.get() + 1);
            let mut kept = Some(Leaves::default());
            let mut out = Vec::new();
            let visit = &mut |id: &[u8; 16], group: &DillaGroup| {
                for member in group.members() {
                    let Ok(leaf) = extract_leaf(id, group, [0; 32], member) else {
                        continue;
                    };
                    if leaf.credential.user_id.as_bytes() == user {
                        out.push(leaf.clone());
                    }
                    if kept
                        .as_ref()
                        .is_some_and(|k| k.by_place.len() == KEPT_LEAVES)
                    {
                        kept = None;
                    }
                    if let Some(kept) = &mut kept {
                        kept.by_place.insert((*id, leaf.leaf_index), leaf);
                    }
                }
                Ok(())
            };
            let mut skipped = Vec::new();
            self.each_active_group(visit, &mut skipped)?;
            let unloadable: Vec<[u8; 16]> = skipped.into_iter().map(|(id, _)| id).collect();
            if let Some(kept) = &mut kept {
                kept.unloadable.clone_from(&unloadable);
            }
            self.leaves = kept;
            return Ok((out, unloadable));
        }
        let of_user = |leaf: &&LeafEvidence| leaf.credential.user_id.as_bytes() == user;
        let kept = self.leaves.iter().flat_map(|k| k.by_place.values());
        let unloadable = self.leaves.iter().flat_map(|k| &k.unloadable);
        Ok((
            kept.filter(of_user).cloned().collect(),
            unloadable.copied().collect(),
        ))
    }

    /// Judges the marked groups that load again ([`UNJUDGED_SCHEMA`]). One that does not stays marked.
    fn audit_unjudged(&mut self) -> Result<(), ClientError> {
        let marked: Vec<[u8; 16]> = self.read(|c| {
            c.prepare_cached("SELECT group_id FROM app_unjudged_groups")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()
                .map_err(Into::into)
        })?;
        for id in marked {
            self.audit_marked(&id)?;
        }
        Ok(())
    }

    /// Before a send: judges the whole group if it is marked ([`UNJUDGED_SCHEMA`]), so that the mark costs one send and not
    /// every one. If that fails the mark stays, and the send gate judges.
    pub(super) fn audit_before_send(&mut self, id: &[u8; 16]) {
        if self.read(|c| is_unjudged(c, id)).unwrap_or(false) {
            let _ = self.audit_marked(id);
        }
    }

    fn audit_marked(&mut self, id: &[u8; 16]) -> Result<(), ClientError> {
        let own = self.own()?;
        let cached = self.groups.remove(id);
        let was_cached = cached.is_some();
        let group = match cached {
            Some(group) => Some(group),
            None => DillaGroup::load(&self.provider, &GroupId::from_slice(id)).unwrap_or(None),
        };
        let Some(group) = group else {
            return Ok(());
        };
        let audited = self.write_beside_groups(|u| {
            u.with_conn(|c| audit_tree(c, &group, id, &own.user_id, &own.device_id, None, None))
                .map_err(Into::into)
        });
        if was_cached {
            self.keep_group(*id, group);
        }
        audited
    }

    /// Those of `users` with a leaf in an active group, so that a signed list of theirs can be asked for and taken. A group
    /// that does not load may have any of them.
    pub(super) fn with_a_leaf(
        &self,
        users: &BTreeSet<[u8; 16]>,
    ) -> Result<BTreeSet<[u8; 16]>, ClientError> {
        let mut found = BTreeSet::new();
        if users.is_empty() {
            return Ok(found);
        }
        self.each_people(|_, people| {
            match people {
                Some(people) => found.extend(users.intersection(people)),
                None => found.clone_from(users),
            }
            if found.len() == users.len() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })?;
        Ok(found)
    }

    /// The active groups with a leaf of `user`, and those that do not load: they may have one.
    fn groups_with(&self, user: &[u8; 16]) -> Result<Vec<[u8; 16]>, ClientError> {
        let mut out = Vec::new();
        self.each_people(|id, people| {
            if people.is_none_or(|people| people.contains(user)) {
                out.push(*id);
            }
            ControlFlow::Continue(())
        })?;
        Ok(out)
    }

    /// Goes through the people with a leaf in each active group, `None` for a group that does not load, until `f` breaks.
    /// Each group is gone through once for each of its epochs.
    fn each_people(
        &self,
        mut f: impl FnMut(&[u8; 16], Option<&BTreeSet<[u8; 16]>>) -> ControlFlow<()>,
    ) -> Result<(), ClientError> {
        let active: Vec<([u8; 16], i64)> = self.read(|c| {
            let mut q = c.prepare("SELECT group_id,epoch FROM app_groups WHERE state=2")?;
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()
                .map_err(Into::into)
        })?;
        let mut people = self.people.borrow_mut();
        people.retain(|id, (epoch, _)| active.contains(&(*id, *epoch)));
        for (id, epoch) in active {
            let (_, of_group) = match people.entry(id) {
                std::collections::btree_map::Entry::Occupied(known) => known.into_mut(),
                std::collections::btree_map::Entry::Vacant(new) => {
                    let loaded;
                    let group = match self.groups.get(&id) {
                        Some(group) => group,
                        None => {
                            let load = DillaGroup::load(&self.provider, &GroupId::from_slice(&id));
                            let Ok(Some(group)) = load else {
                                if f(&id, None).is_break() {
                                    break;
                                }
                                continue;
                            };
                            loaded = group;
                            &loaded
                        }
                    };
                    let leaves = group.members().into_iter();
                    let of_group = leaves
                        .filter_map(|member| extract_leaf(&id, group, [0; 32], member).ok())
                        .map(|leaf| *leaf.credential.user_id.as_bytes());
                    new.insert((epoch, of_group.collect()))
                }
            };
            if f(&id, Some(of_group)).is_break() {
                break;
            }
        }
        Ok(())
    }

    /// The leaf at this place, if the leaves are kept and it is one of an active group.
    fn kept_leaf(&self, group_id: &[u8; 16], leaf_index: u32) -> Option<&LeafEvidence> {
        let leaves = self.leaves.as_ref()?;
        leaves.by_place.get(&(*group_id, leaf_index))
    }

    pub(super) fn current_leaf(
        &self,
        group_id: &[u8; 16],
        leaf_index: u32,
    ) -> Result<LeafEvidence, ClientError> {
        let group = self.groups.get(group_id);
        let loaded = if group.is_none() {
            DillaGroup::load(&self.provider, &GroupId::from_slice(group_id))?
        } else {
            None
        };
        let group = group
            .or(loaded.as_ref())
            .ok_or_else(|| failure(E_CORE_NOT_FOUND))?;
        let member = group
            .member_at(leaf_index)
            .ok_or_else(|| failure(E_DEVICE_LIST_STALE))?;
        let tree_hash = group.tree_hash(&self.provider, self.signer()?)?;
        extract_leaf(group_id, group, tree_hash, member)
    }

    /// Bot v2 Task 16: a Bot judges one current leaf again against its user's cached list and pin
    /// (the transition audit's verdict, `audit_sender`), recording what it was judged under. A
    /// pushed list (`ingest_device_list`) leaves the judging of already-judged leaves to the
    /// caller; `revalidate_pending` calls this first, so a revoked device's leaf is quarantined
    /// and a newly listed one released before its held rows are released. A person's core
    /// re-judges every leaf of the user in its leaf ingest instead, and calls nothing here.
    pub(super) fn rejudge_pushed_leaf(
        &mut self,
        group_id: &[u8; 16],
        leaf_index: u32,
    ) -> Result<(), ClientError> {
        let own = self.own()?;
        if own.kind != crate::identity::Kind::Bot.as_u8() {
            return Ok(());
        }
        self.retry_reload(group_id, |this| {
            let group = this
                .take_group(group_id)?
                .ok_or_else(|| failure(E_CORE_NOT_FOUND))?;
            let result = this.write(|_, u| {
                u.with_conn(|c| {
                    audit_sender(
                        c,
                        &group,
                        group_id,
                        &own.user_id,
                        &own.device_id,
                        leaf_index,
                    )
                })
                .map_err(ClientError::from)
            });
            this.keep_group(*group_id, group);
            result
        })
    }

    pub(super) fn current_leaf_pair(
        &self,
        group_id: &[u8; 16],
        leaf_index: u32,
    ) -> Result<([u8; 16], [u8; 16]), ClientError> {
        let current;
        let leaf = match self.kept_leaf(group_id, leaf_index) {
            Some(leaf) => leaf,
            None => {
                current = self.current_leaf(group_id, leaf_index)?;
                &current
            }
        };
        Ok((
            *leaf.credential.user_id.as_bytes(),
            *leaf.credential.device_id.as_bytes(),
        ))
    }

    /// Current tree leaves that need a signed-list refresh, without exporting credentials or keys.
    ///
    /// Reasons: `unknown` (the user has no cached list), `changed` (a key change is pending, or,
    /// for a Bot, the user's list or pinned key changed since the leaf was last judged) and, for a
    /// person only, `ready-refresh` (a current leaf). A person's cache changes only when it reads
    /// a list, so it re-reads current leaves on ready. A Bot's cache changes only by a pushed list
    /// (op 24, Bot v2 Task 16): a leaf judged under the user's current list and pin
    /// (`app_leaf_checked`, written by `apply_verdict`) needs nothing and is omitted, and the
    /// Bot's own leaf is never listed. So the Bot's work per push is that user's leaves only.
    ///
    /// This lists all of them, however many: a caller that asks who is in a group must not get a part. So a group that
    /// does not load is an error.
    pub fn pending_leaves(&self) -> Result<Vec<u8>, ClientError> {
        self.pending_rows(None, usize::MAX, None)
            .map(|rows| encode_pending(&rows))
    }

    /// [`Self::pending_leaves`] in pages, so that others get the store in between: at most `limit` leaves after the place
    /// `after` (group and leaf), by group and leaf. A page with fewer is the last one. For a trust pass, so a group that
    /// does not load is passed over ([`LeavesPage::skipped`]): the people in the others are judged without it.
    pub fn pending_leaves_page(
        &self,
        after: Option<([u8; 16], u32)>,
        limit: usize,
    ) -> Result<LeavesPage, ClientError> {
        let mut skipped = Vec::new();
        let rows = self.pending_rows(after, limit, Some(&mut skipped))?;
        Ok(LeavesPage {
            leaves: encode_pending(&rows),
            skipped: skipped.first().map(|(_, code)| *code),
        })
    }

    fn pending_rows(
        &self,
        after: Option<([u8; 16], u32)>,
        limit: usize,
        unloadable: Option<&mut Vec<Unloadable>>,
    ) -> Result<Vec<PendingRow>, ClientError> {
        let own = self.own().ok();
        let pushed = own
            .as_ref()
            .is_some_and(|o| o.kind == crate::identity::Kind::Bot.as_u8());
        let own_leaf = own.map(|o| (o.user_id, o.device_id, o.dsk_pub));
        let mut rows = Vec::new();
        let from = after.map(|(group, _)| group);
        let ids = self.active_groups(true, from)?;
        self.walk_groups(&ids, unloadable, &mut |id, group| {
            if rows.len() == limit {
                return Ok(ControlFlow::Break(()));
            }
            let id = *id;
            let tree_hash = group.tree_hash(&self.provider, self.signer()?)?;
            for member in group.members() {
                if rows.len() == limit {
                    break;
                }
                // The transition audit already marks an undecodable credential failed.
                // It cannot be a pending signed-list candidate, and must not prevent
                // refresh of the other decodable leaves in this group.
                let Ok(leaf) = extract_leaf(&id, group, tree_hash, member) else {
                    continue;
                };
                if after.is_some_and(|after| (id, leaf.leaf_index) <= after)
                    || (pushed && is_own(&own_leaf, &leaf))
                {
                    continue;
                }
                let user: [u8; 16] = *leaf.credential.user_id.as_bytes();
                let (cached, changed, current): (u64, bool, bool) = self.read(|c| {
                    let version: Option<i64> = c
                        .query_row(
                            "SELECT version FROM app_device_lists WHERE user_id=?1",
                            [user.as_slice()],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let changed = read_pin(c, &user)?.is_some_and(|pin| pin.changed.is_some());
                    let current = pushed && !changed && leaf_checked_current(c, &leaf)?;
                    Ok((version.unwrap_or(0).max(0) as u64, changed, current))
                })?;
                let reason = if changed {
                    "changed"
                } else if cached == 0 {
                    "unknown"
                } else if current {
                    continue;
                } else if pushed {
                    "changed"
                } else {
                    "ready-refresh"
                };
                rows.push((id, leaf.leaf_index, user, cached, reason));
            }
            Ok(ControlFlow::Continue(()))
        })?;
        Ok(rows)
    }

    /// Validate a paged signed history against an authenticated current MLS leaf and pin it atomically.
    pub fn device_list_ingest(
        &mut self,
        group_id: &[u8; 16],
        leaf_index: u32,
        requested_user: &[u8; 16],
        history_body: &[u8],
        head_list: &[u8],
        now: u64,
    ) -> Result<Vec<u8>, ClientError> {
        // An unknown group is refused before parsing the untrusted history.
        let first = self.current_leaf(group_id, leaf_index)?;
        let verdict = self.ingest_current(first, requested_user, history_body, head_list, now)?;
        // The list stands either way; what a failed release leaves is owed.
        let _ = self.release_shared_history(requested_user);
        Ok(verdict)
    }

    /// Settles the shared history of `user` that waited for a signed list, if one vouches for them now. After an ingest of
    /// several places ([`Self::device_list_ingest_places`]) it is for the caller, once all of them are judged, as with
    /// [`Self::revalidate_pending`]: a later place may bring the doubt. If it fails, or the app ends first, the release is
    /// owed ([`Self::shared_history_owed`]). Answers whether anything was settled.
    pub fn release_shared_history(&mut self, user: &[u8; 16]) -> Result<bool, ClientError> {
        if !self.read(|c| super::account_kind::shared_waits(c, user))? {
            return Ok(false);
        }
        self.write_beside_groups(|u| super::history::release_listed(u, user))
    }

    /// The people whose shared history still waits though a signed list vouches for them: its release failed, or never came
    /// to its turn. No mark says so but the two facts themselves, so nothing can come between them. Some may wait for their
    /// account kind alone; a release leaves those. A trust pass pays at its end, once none of the person's places is left
    /// to judge, or if they have none any more.
    pub fn shared_history_owed(&self) -> Result<Vec<[u8; 16]>, ClientError> {
        self.read(|c| {
            let waiting: Vec<[u8; 16]> = c
                .prepare_cached("SELECT DISTINCT user_id FROM app_awaiting_kind WHERE origin=?1")?
                .query_map([super::account_kind::AWAITING_SHARED], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let mut owed = Vec::new();
            for user in waiting {
                if trusted_list(c, &user)?.is_ok() {
                    owed.push(user);
                }
            }
            Ok(owed)
        })
    }

    /// [`Self::device_list_ingest`] of the current leaf `first`.
    fn ingest_current(
        &mut self,
        first: LeafEvidence,
        requested_user: &[u8; 16],
        history_body: &[u8],
        head_list: &[u8],
        now: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let verdict =
            self.ingest_leaf(first, requested_user, history_body, head_list, now, true)?;
        // A key change learned here that the account already verified is accepted (ruling R32).
        // Best effort: the ingest stands either way, and a later ingest or merge tries again.
        let _ = self.follow_synced_verification(requested_user, now);
        Ok(verdict)
    }

    /// [`Self::device_list_ingest`] for every one of `places` (group and leaf index), in their order: an answer for each,
    /// the version it is judged under or why it is refused. Where a leaf of `requested_user` is refused, the others are
    /// not.
    ///
    /// One ingest judges every current leaf of the user, so another one of the same list under the same keys finds
    /// everything as it would leave it. Once an accepted ingest has found the list cached already, the places after it under the same keys are therefore only checked themselves ([`validate_history_from`], as
    /// every ingest begins), and nobody is judged again. A leaf under other keys may change the pin, so it gets an ingest
    /// of its own, and so does the first place after it.
    ///
    /// Devices of one person under two keys in turn would so cost an ingest each. One call makes [`INGESTS_AT_ONCE`] and
    /// leaves the rest of the places to the next call, so that others get the store in between.
    pub fn device_list_ingest_places(
        &mut self,
        places: &[([u8; 16], u32)],
        requested_user: &[u8; 16],
        history_body: &[u8],
        head_list: &[u8],
        now: u64,
    ) -> PlacesJudged {
        let mut history = std::borrow::Cow::Borrowed(history_body);
        let mut settled: Option<SettledKeys> = None;
        let mut answers = Vec::with_capacity(places.len());
        let mut ingests = 0;
        for (group_id, leaf_index) in places {
            // A leaf that is only checked may come from those kept; an ingest takes it from its group.
            let kept = self.kept_leaf(group_id, *leaf_index).filter(|leaf| {
                let known = settled.as_ref();
                known.is_some_and(|known| known.are_of(leaf))
            });
            let leaf = match kept {
                Some(leaf) => Ok(leaf.clone()),
                None => self.current_leaf(group_id, *leaf_index),
            };
            if let Ok(leaf) = &leaf
                && !settled.as_ref().is_some_and(|k| k.are_of(leaf))
            {
                if ingests == INGESTS_AT_ONCE {
                    break;
                }
                ingests += 1;
            }
            let answer = leaf.and_then(|leaf| {
                if let Some(known) = settled.as_mut().filter(|k| k.are_of(&leaf)) {
                    let head = std::slice::from_ref(&known.head);
                    let validated = validate_history_from(
                        &leaf,
                        requested_user,
                        head,
                        &head[0],
                        Some(&head[0]),
                    )?;
                    known.last = Some(validated.credential);
                    return Ok(validated.version);
                }
                let keys = (leaf.credential.umk_pub, leaf.credential.ssk_pub);
                // As the ingests that were spared would have left it for this one.
                if let Some(before) = settled.as_mut() {
                    self.keep_last_credential(requested_user, before);
                }
                let was_cached = self.has_cached(requested_user, head_list)?;
                let verdict =
                    self.ingest_current(leaf, requested_user, &history, head_list, now)?;
                let (version, head) = accepted_head(&verdict, &history)?;
                history = std::borrow::Cow::Owned(head);
                // The ingest may have written the pin and the list, so what was settled under other keys is not any more.
                settled = if was_cached {
                    Some(SettledKeys {
                        keys,
                        head: bounded_list(head_list)?,
                        last: None,
                    })
                } else {
                    None
                };
                Ok(version)
            });
            answers.push(answer);
        }
        if let Some(known) = settled.as_mut() {
            self.keep_last_credential(requested_user, known);
        }
        PlacesJudged {
            answers,
            history: history.into_owned(),
        }
    }

    /// Whether `head_list` is the user's cached list.
    fn has_cached(&self, user: &[u8; 16], head_list: &[u8]) -> Result<bool, ClientError> {
        self.read(|c| {
            let query = "SELECT 1 FROM app_device_lists WHERE user_id=?1 AND list=?2";
            let found = c.query_row(query, params![user.as_slice(), head_list], |_| Ok(()));
            Ok(found.optional()?.is_some())
        })
    }

    /// The cached list is kept with the credential of the leaf accepted last, as each ingest does. Best effort: without
    /// it the list has the credential of another accepted leaf under the same keys, which vouches for as much.
    fn keep_last_credential(&mut self, user: &[u8; 16], known: &mut SettledKeys) {
        let Some(credential) = known.last.take() else {
            return;
        };
        let _ = self.write_beside_groups(|u| {
            u.with_conn(|c| {
                c.execute(
                    "UPDATE app_device_lists SET credential=?3 WHERE user_id=?1 AND umk_pub=?2",
                    params![user.as_slice(), known.keys.0.as_slice(), credential],
                )?;
                Ok(())
            })
            .map_err(ClientError::from)
        });
    }

    /// Bot v2 (task 8): ingests a device-list push (`bot::device_list_push::DeviceListPush`) for
    /// `user` at `now`. The push carries the user's UMK, the UMK's certificate over the SSK and
    /// a contiguous history; every list is checked under that SSK by `check_chain`, and the pin
    /// is written by the same `pin_after_list`/`write_pin` the leaf path uses, in the one shared
    /// pin table.
    ///
    /// - **Extend.** The cached list is under the pushed UMK: the SSK must be the cached one, and
    ///   the rows newer than the cache must chain from it. Rows at or below the cached version
    ///   are skipped, and a push whose head is not newer changes nothing. A newer head that does
    ///   not chain from the cache (a gap, or a broken link) leaves the cache as it was and is
    ///   `Behind`: the caller must refuse the user until a history reaching `head` arrives.
    /// - **First push.** No cached list under this UMK: the history must chain from version 1.
    ///   With no pin, or under the pinned UMK, the UMK is pinned (trust on first use, unverified,
    ///   as the app pins on first sight) and the list is cached.
    /// - **Another key.** The history chains from version 1 under a UMK other than the pinned
    ///   one: it becomes the pin's pending change (`changed_umk`), the cached list stays, and the
    ///   user is `Held` until the change is verified.
    ///
    /// The own account's key never changes by a push (`E_UMK_CHANGED`). Leaves already judged
    /// under the previous list are re-judged by the caller; until then the send gate of their
    /// groups judges them itself ([`mark_groups_of`]).
    pub fn ingest_device_list(
        &mut self,
        user: &[u8; 16],
        body: &[u8],
        now: u64,
    ) -> Result<PushedList, ClientError> {
        if user == &[0; 16] {
            return Err(failure(super::error::E_CORE_INPUT));
        }
        let now = i64::try_from(now).map_err(|_| failure(super::error::E_CORE_INPUT))?;
        let push = DeviceListPush::decode(body).map_err(|e| match e {
            crate::bot::CodecError::Limit => failure(E_CORE_LIMIT),
            _ => failure(E_DEVICE_LIST_STALE),
        })?;
        let (umk, ssk) = (push.umk_pub, push.ssk_pub);
        CredentialIdentity::verify_ssk_cert(&umk, &ssk, &push.sig_umk_ssk)
            .map_err(|_| failure(E_CREDENTIAL))?;
        let lists = lists_from_rows(
            push.history
                .iter()
                .map(|r| (r.version, r.blob.as_slice(), &r.ssk_signature, &r.prev_hash)),
        )?;
        // Rows must be in strictly increasing version order; anything else is not a history.
        if lists
            .windows(2)
            .any(|w| w[0].unsigned.version >= w[1].unsigned.version)
        {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        let head_version = lists.last().expect("a push has rows").unsigned.version;
        if self
            .read(own_user_key)?
            .is_some_and(|(own, own_umk)| own == *user && own_umk != umk)
        {
            return Err(failure(E_UMK_CHANGED));
        }
        let (prior, cached): (Option<Pin>, Option<CachedList>) = self.read(|c| {
            let cached = c
                .query_row(
                    "SELECT version,list,umk_pub,ssk_pub FROM app_device_lists WHERE user_id=?1",
                    [user.as_slice()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            Ok((read_pin(c, user)?, cached))
        })?;
        let cached_version = cached
            .as_ref()
            .map_or(0, |(v, ..)| u64::try_from(*v).unwrap_or(0));
        // The pin vouches for the pushed key only when it is that key with no change pending.
        let outcome = |pin: Option<Pin>, changed: bool, version: u64| {
            if pin.is_some_and(|p| p.umk == umk && p.changed.is_none()) {
                PushedList::Current { changed, version }
            } else {
                PushedList::Held { changed, version }
            }
        };

        if let Some((version, blob, _, cached_ssk)) = cached.as_ref().filter(|row| row.2 == umk) {
            if *cached_ssk != ssk {
                return Err(failure(E_CREDENTIAL));
            }
            let anchor = DeviceList::decode(blob)
                .ok()
                .filter(|l| {
                    !cached_version_invalid(*version)
                        && !anchor_version_differs(*version, l)
                        && l.unsigned.user_id.as_bytes() == user
                        && l.verify(&ssk).is_ok()
                })
                .ok_or_else(|| failure(E_CREDENTIAL))?;
            if head_version <= cached_version {
                return Ok(outcome(prior, false, cached_version));
            }
            // Only a row the user's cached SSK signed and naming the user may mark the user
            // behind. A forged or unsigned claim of a newer list is ignored and changes nothing,
            // so it cannot set a mark that no real history could ever reach. A signed head is
            // real however far ahead it sits: the mark holds (fail closed) until consecutive
            // pushes of history reach it.
            let signed_head = lists
                .iter()
                .filter(|l| {
                    l.unsigned.version > cached_version
                        && l.unsigned.user_id.as_bytes() == user
                        && l.verify(&ssk).is_ok()
                })
                .map(|l| l.unsigned.version)
                .max();
            let behind = match signed_head {
                Some(head) => PushedList::Behind {
                    version: cached_version,
                    head,
                },
                None => outcome(prior, false, cached_version),
            };
            let newer: Vec<&DeviceList> = lists
                .iter()
                .filter(|l| l.unsigned.version > cached_version)
                .collect();
            if newer.first().map(|l| l.unsigned.version) != Some(cached_version + 1) {
                return Ok(behind);
            }
            let Ok(Some(head)) = check_chain(user, &ssk, newer, Some(&anchor)) else {
                return Ok(behind);
            };
            let next = pin_after_list(prior, &umk, now, true);
            let groups = self.groups_with(user)?;
            let (version, list, anchor_blob) = (head.unsigned.version, head.encode(), blob);
            let written = self.write(|_, u| {
                u.with_conn(|c| {
                    // Compare-and-set on the anchor that was checked.
                    let n = c.execute(
                        "UPDATE app_device_lists SET version=?1,list=?2 \
                         WHERE user_id=?3 AND version=?4 AND list=?5 AND umk_pub=?6 AND ssk_pub=?7",
                        params![
                            i64::try_from(version).unwrap_or(i64::MAX),
                            list,
                            user.as_slice(),
                            i64::try_from(cached_version).unwrap_or(i64::MAX),
                            anchor_blob,
                            umk.as_slice(),
                            ssk.as_slice()
                        ],
                    )?;
                    if n == 1 {
                        mark_groups_of(c, user, &groups)?;
                        repin(c, user, prior, next, now)?;
                        super::bot_command::clear_reached_behind(c, user)?;
                    }
                    Ok(n == 1)
                })
                .map_err(ClientError::from)
            })?;
            if !written {
                return Err(failure(E_DEVICE_LIST_STALE));
            }
            return Ok(outcome(next.or(prior), true, version));
        }

        // First push, a list re-established under the pinned key, or another key: the whole
        // history from version 1.
        let head = check_chain(user, &ssk, lists.iter(), None)?.expect("a push has rows");
        let newer = cached.is_none() || head.unsigned.version > cached_version;
        let Some(next) = pin_after_list(prior, &umk, now, newer) else {
            return Ok(outcome(prior, false, cached_version));
        };
        // Only the pinned key's own list is cached; another key is a pending change only.
        let cache = next.umk == umk && newer;
        let (version, list) = (head.unsigned.version, head.encode());
        let groups = self.groups_with(user)?;
        self.write(|_, u| {
            u.with_conn(|c| {
                let current: Option<i64> = c
                    .query_row(
                        "SELECT version FROM app_device_lists WHERE user_id=?1",
                        [user.as_slice()],
                        |r| r.get(0),
                    )
                    .optional()?;
                if current.map_or(0, |v| u64::try_from(v).unwrap_or(0)) != cached_version {
                    return Err(StorageError::Codec("device list changed during ingest".into()));
                }
                mark_groups_of(c, user, &groups)?;
                repin(c, user, prior, Some(next), now)?;
                if cache {
                    c.execute(
                        "INSERT INTO app_device_lists(user_id,version,list,umk_pub,ssk_pub,credential) \
                         VALUES(?1,?2,?3,?4,?5,NULL) ON CONFLICT(user_id) DO UPDATE SET \
                         version=excluded.version,list=excluded.list,umk_pub=excluded.umk_pub,\
                         ssk_pub=excluded.ssk_pub,credential=excluded.credential",
                        params![
                            user.as_slice(),
                            i64::try_from(version).unwrap_or(i64::MAX),
                            list,
                            umk.as_slice(),
                            ssk.as_slice()
                        ],
                    )?;
                    super::bot_command::clear_reached_behind(c, user)?;
                }
                Ok(())
            })
            .map_err(ClientError::from)
        })?;
        let changed = cache || prior != Some(next);
        Ok(outcome(
            Some(next),
            changed,
            if cache { version } else { cached_version },
        ))
    }

    /// The cached signed device list of `user` while it vouches for the user (`trusted_list`),
    /// else `None`. Local only: Bot command verification never fetches a list.
    pub fn trusted_device_list(&self, user: &[u8; 16]) -> Result<Option<DeviceList>, ClientError> {
        Ok(self.read(|c| trusted_list(c, user))?.ok())
    }

    /// Return the trusted version from which a caller may fetch actor history. This is only a
    /// bounded fetch hint: the proof signature is verified after the returned history is checked.
    pub fn removal_actor_history_version(
        &self,
        group_id: &[u8; 16],
        entry: &super::removals::RemovalFeedEntry,
    ) -> Result<u64, ClientError> {
        self.actor_history_version::<crate::bot::RemovalProof>(group_id, entry)
    }

    /// [`Self::removal_actor_history_version`] for an entry of the feed of file removals.
    pub fn file_removal_actor_history_version(
        &self,
        group_id: &[u8; 16],
        entry: &super::removals::RemovalFeedEntry,
    ) -> Result<u64, ClientError> {
        self.actor_history_version::<crate::bot::FileRemovalProof>(group_id, entry)
    }

    fn actor_history_version<P: super::removals::FeedProof>(
        &self,
        group_id: &[u8; 16],
        entry: &super::removals::RemovalFeedEntry,
    ) -> Result<u64, ClientError> {
        self.own()?;
        if group_id == &[0; 16] {
            return Err(failure(super::error::E_CORE_INPUT));
        }
        let actor = super::removals::claimed_actor::<P>(self, group_id, entry)?;
        let trusted = super::removals::trusted_actor(self, &actor)?;
        Ok(trusted.list.unsigned.version)
    }

    /// Refresh a previously trusted removal actor's signed list without requiring the actor to
    /// remain in the MLS tree. The history must include the exact cached anchor and every next
    /// list, all signed by the already UMK-anchored SSK. Never-seen actors cannot use this path. The newest list is kept
    /// whatever it says of `entry`: the ingest judges by it, never by an older one that still vouches for the signer.
    pub fn refresh_removal_actor_history(
        &mut self,
        group_id: &[u8; 16],
        entry: &super::removals::RemovalFeedEntry,
        history_body: &[u8],
        head_list: &[u8],
    ) -> Result<u64, ClientError> {
        self.refresh_actor_history::<crate::bot::RemovalProof>(
            group_id,
            entry,
            history_body,
            head_list,
        )
    }

    /// [`Self::refresh_removal_actor_history`] for an entry of the feed of file removals. A signer's list is one for both.
    pub fn refresh_file_removal_actor_history(
        &mut self,
        group_id: &[u8; 16],
        entry: &super::removals::RemovalFeedEntry,
        history_body: &[u8],
        head_list: &[u8],
    ) -> Result<u64, ClientError> {
        self.refresh_actor_history::<crate::bot::FileRemovalProof>(
            group_id,
            entry,
            history_body,
            head_list,
        )
    }

    fn refresh_actor_history<P: super::removals::FeedProof>(
        &mut self,
        group_id: &[u8; 16],
        entry: &super::removals::RemovalFeedEntry,
        history_body: &[u8],
        head_list: &[u8],
    ) -> Result<u64, ClientError> {
        self.own()?;
        if group_id == &[0; 16] || history_body.len() > 4 * 1024 * 1024 {
            return Err(failure(E_CORE_LIMIT));
        }
        let actor = super::removals::claimed_actor::<P>(self, group_id, entry)?;
        let trusted = super::removals::trusted_actor(self, &actor)?;
        let count = Decoder::new(history_body)
            .array_len()
            .map_err(|_| failure(E_DEVICE_LIST_STALE))?;
        if count == 0 {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        if count > 1024 {
            return Err(failure(E_CORE_LIMIT));
        }
        let rows =
            wire::decode_history_body(history_body).map_err(|_| failure(E_DEVICE_LIST_STALE))?;
        let first = rows.first().ok_or_else(|| failure(E_DEVICE_LIST_STALE))?;
        if first.version != trusted.list.unsigned.version
            || first.blob != trusted.list.encode()
            || first.ssk_signature != trusted.list.sig_ssk
            || first.prev_hash != trusted.list.unsigned.prev_hash
        {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        let mut previous = trusted.list.clone();
        for row in rows.iter().skip(1) {
            let list = bounded_list(&row.blob)?;
            if row.version
                != previous
                    .unsigned
                    .version
                    .checked_add(1)
                    .ok_or_else(|| failure(E_DEVICE_LIST_STALE))?
                || list.unsigned.user_id != actor
                || list.unsigned.version != row.version
                || list.sig_ssk != row.ssk_signature
                || list.unsigned.prev_hash != row.prev_hash
            {
                return Err(failure(E_DEVICE_LIST_STALE));
            }
            list.accept(Some(&previous), &trusted.credential.ssk_pub)
                .map_err(ClientError::from)?;
            previous = list.clone();
        }
        let head = bounded_list(head_list)?;
        if head.unsigned.user_id != actor
            || head.encode() != previous.encode()
            || head.verify(&trusted.credential.ssk_pub).is_err()
        {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        let credential = trusted.credential.encode();
        self.write(|_, u| {
            u.with_conn(|c| {
                let prior: Option<(i64, Vec<u8>)> = c
                    .query_row(
                        "SELECT version,list FROM app_removal_actor_lists WHERE user_id=?1",
                        [actor.as_bytes().as_slice()],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((version, list)) = prior
                    && (version > head.unsigned.version as i64
                        || (version == head.unsigned.version as i64 && list != head.encode()))
                {
                    return Err(StorageError::Codec(
                        "removal actor history rollback or conflict".into(),
                    ));
                }
                c.execute(
                    "INSERT INTO app_removal_actor_lists(user_id,version,list,credential) VALUES(?1,?2,?3,?4) \
                     ON CONFLICT(user_id) DO UPDATE SET version=excluded.version,list=excluded.list,credential=excluded.credential \
                     WHERE excluded.version>=app_removal_actor_lists.version",
                    params![actor.as_bytes().as_slice(), head.unsigned.version as i64, head.encode(), credential],
                )?;
                Ok(())
            })
            .map_err(ClientError::from)
        })?;
        Ok(head.unsigned.version)
    }

    fn ingest_leaf(
        &mut self,
        first: LeafEvidence,
        requested_user: &[u8; 16],
        history_body: &[u8],
        head_list: &[u8],
        now: u64,
        current: bool,
    ) -> Result<Vec<u8>, ClientError> {
        if first.credential.user_id.as_bytes() != requested_user {
            return Err(failure(E_CREDENTIAL));
        }
        if history_body.len() > 4 * 1024 * 1024 {
            return Err(failure(E_CORE_LIMIT));
        }
        let count = Decoder::new(history_body)
            .array_len()
            .map_err(|_| failure(E_DEVICE_LIST_STALE))?;
        if count > 1024 {
            return Err(failure(E_CORE_LIMIT));
        }
        let served =
            wire::decode_history_body(history_body).map_err(|_| failure(E_DEVICE_LIST_STALE))?;
        if served.is_empty() {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        let history = lists_from_rows(
            served
                .iter()
                .map(|r| (r.version, r.blob.as_slice(), &r.ssk_signature, &r.prev_hash)),
        )?;
        let head = bounded_list(head_list)?;
        let cached: Option<CachedList> = self.read(|c| {
            c.query_row(
                "SELECT version,list,umk_pub,ssk_pub FROM app_device_lists WHERE user_id=?1",
                [requested_user.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(Into::into)
        })?;
        let mut anchor = None;
        if let Some((version, blob, old_umk, old_ssk)) = &cached {
            let first_list = history
                .first()
                .ok_or_else(|| failure(E_DEVICE_LIST_STALE))?;
            if cached_version_invalid(*version)
                || anchor_version_differs(*version, first_list)
                || anchor_bytes_differ(blob, first_list)
                || head_below_cached(*version, &head)
            {
                return Err(failure(E_DEVICE_LIST_STALE));
            }
            if first_list.unsigned.user_id.as_bytes() != requested_user
                || first_list.verify(old_ssk).is_err()
            {
                return Err(failure(E_CREDENTIAL));
            }
            if *old_umk == first.credential.umk_pub && *old_ssk != first.credential.ssk_pub {
                return Err(failure(E_CREDENTIAL));
            }
            anchor = Some(first_list);
        }
        let validated = validate_history_from(&first, requested_user, &history, &head, anchor)?;
        // The own account's key is this device's own credential's; no served list changes it.
        if self
            .read(own_user_key)?
            .is_some_and(|(user, umk)| user == *requested_user && umk != validated.umk_pub)
        {
            return Err(failure(E_UMK_CHANGED));
        }
        if current {
            let second = self.current_leaf(&first.group_id, first.leaf_index)?;
            if first.group_id != second.group_id
                || first.epoch != second.epoch
                || first.tree_hash != second.tree_hash
                || first.leaf_index != second.leaf_index
                || first.credential != second.credential
                || first.dsk_pub != second.dsk_pub
            {
                return Err(failure(E_DEVICE_LIST_STALE));
            }
        }
        let now = i64::try_from(now).map_err(|_| failure(super::error::E_CORE_INPUT))?;
        // Every current leaf of this user is judged again, in the same unit, by the same verdict
        // the transition audit uses, against the pin and list this ingest writes.
        let (user_leaves, unloadable) = self.current_user_leaves(requested_user)?;
        let own = self.own_leaf();
        // Rows stored before the authenticated leaf key was kept: candidates for retraction when
        // the newest list under the pinned key drops their device.
        let revoked_legacy_devices: Vec<[u8; 16]> = cached
            .as_ref()
            .and_then(|(_, blob, _, _)| DeviceList::decode(blob).ok())
            .map(|previous| {
                previous
                    .unsigned
                    .entries
                    .iter()
                    .filter(|entry| {
                        head.check_leaf(&entry.device_id, &entry.dsk_pub, entry.tier)
                            .is_err()
                    })
                    .map(|entry| *entry.device_id.as_bytes())
                    .collect()
            })
            .unwrap_or_default();
        let legacy_rows: Vec<([u8; 16], [u8; 16])> = if revoked_legacy_devices.is_empty() {
            Vec::new()
        } else {
            self.read(|c| {
            let mut stmt=c.prepare("SELECT DISTINCT group_id,sender_device FROM app_messages WHERE sender_user=?1 AND sender_sig_key IS NULL AND status=0 LIMIT 4097")?;
            stmt.query_map([requested_user.as_slice()],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<Result<_,_>>().map_err(Into::into)
        })?
        };
        if legacy_rows.len() > 4096 {
            return Err(failure(E_CORE_LIMIT));
        }
        let (changed, quarantined) = self.write_beside_groups(|u| {
            let judged = u.with_conn(|c| {
                let prior = read_pin(c, requested_user)?;
                let newer_than_cached = cached
                    .as_ref()
                    .is_none_or(|(version, ..)| validated.version > *version as u64);
                let Some(pin) = pin_after_list(prior, &validated.umk_pub, now, newer_than_cached) else {
                    return Ok((false, 0));
                };
                write_pin(c, requested_user, &pin)?;
                mark_unjudged(c, &unloadable)?;
                record_key_change(c, requested_user, prior, &pin, now)?;
                apply_stored_verification(c, requested_user, &pin)?;
                super::account_record::apply_stored_block(c, requested_user)?;
                c.execute("INSERT INTO app_device_lists(user_id,version,list,umk_pub,ssk_pub,credential) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(user_id) DO UPDATE SET version=excluded.version,list=excluded.list,umk_pub=excluded.umk_pub,ssk_pub=excluded.ssk_pub,credential=excluded.credential",params![validated.user_id.as_slice(),validated.version as i64,head_list,validated.umk_pub.as_slice(),validated.ssk_pub.as_slice(),validated.credential])?;
                // Re-review M-A (task 20b): a leaf ingest that reaches a Bot's marked head clears the mark.
                super::bot_command::clear_reached_behind(c, requested_user)?;
                // First sight pins without changing anything displayed; a key change or its end does.
                let mut touched = prior.is_some() && prior != Some(pin);
                let mut quarantined = 0u64;
                for leaf in user_leaves.iter().filter(|leaf| !is_own(&own, leaf)) {
                    let verdict = leaf_verdict(c, leaf)?;
                    let device = leaf.credential.device_id.as_bytes();
                    touched |= apply_verdict(c, &leaf.group_id, requested_user, device, (leaf.leaf_index, &leaf.dsk_pub), verdict, Some(&leaf.credential))?;
                    quarantined += u64::from(verdict.is_err_and(|code| code != E_DEVICE_LIST_STALE));
                }
                // Only a list under the pinned key is the user's own word on its devices; a list
                // under a pending, unverified key revokes nothing that was accepted before.
                if pin.changed.is_none() && pin.umk == validated.umk_pub {
                    for (group, device) in legacy_rows.iter().filter(|(_, device)| revoked_legacy_devices.contains(device)) {
                        touched |= retract_device(c, group, requested_user, device, E_DEVICE_UNLISTED)? > 0;
                    }
                    // Restored history carries no leaf: the list alone judges its devices, also on
                    // a first ingest and for a device with no current leaf (protocol/06 § Restore).
                    touched |= retract_refused_restored(c, requested_user, &head)? > 0;
                }
                if touched {
                    bump_generation(c)?;
                }
                let newly_changed = pin.changed.is_some() && pin.changed != prior.and_then(|p| p.changed);
                Ok((newly_changed, quarantined))
            })?;
            Ok::<_, ClientError>(judged)
        })?;
        let mut e = Encoder::new();
        e.array(3)
            .uint(validated.version)
            .uint(u64::from(changed))
            .uint(quarantined);
        Ok(e.into_vec())
    }

    /// The local trust state, public keys only: everybody whose key is pinned, by user id, however many.
    pub fn trust_state(&self) -> Result<Vec<u8>, ClientError> {
        let rows = self.trust_rows()?;
        Ok(encode_trust(&rows))
    }

    /// [`Self::trust_state`] in pages of at most `limit` people, at least one page. All are of one reading: whoever is
    /// clean on one page is not blocked by something that came before the next.
    pub fn trust_state_pages(&self, limit: usize) -> Result<Vec<Vec<u8>>, ClientError> {
        let rows = self.trust_rows()?;
        if rows.is_empty() {
            return Ok(vec![encode_trust(&rows)]);
        }
        Ok(rows.chunks(limit.max(1)).map(encode_trust).collect())
    }

    fn trust_rows(&self) -> Result<Vec<TrustRow>, ClientError> {
        let mut rows: Vec<TrustRow> = self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT user_id,umk_pub,first_seen,verified,changed_umk FROM app_trust_pins \
                 ORDER BY user_id",
            )?;
            stmt.query_map([], |r| {
                Ok(TrustRow {
                    user: r.get(0)?,
                    umk: r.get(1)?,
                    first_seen: r.get(2)?,
                    verified: r.get(3)?,
                    changed: r.get(4)?,
                    blocked: None,
                })
            })?
            .collect::<Result<_, _>>()
            .map_err(Into::into)
        })?;
        // The stored verdict of each user's leaves still in an active group; a changed-key block
        // wins. Read from the store, so a reload never shows a blocked contact as clean.
        // A group whose MLS state does not load answers from its stored rows, as send_block_code
        // does (fail closed), so one bad group never fails the whole state.
        let mut blocks: Vec<MemberBlock> = Vec::new();
        let mut unloadable = Vec::new();
        self.each_active_group(
            &mut |id, group| {
                blocks.extend(self.read(|c| member_blocks(c, group, id))?);
                Ok(())
            },
            &mut unloadable,
        )?;
        for (id, _) in &unloadable {
            blocks.extend(self.read(|c| stored_blocks(c, id))?);
        }
        for (owner, code) in blocks {
            let Some(user) = owner else { continue };
            if let Ok(n) = rows.binary_search_by_key(&user, |row| row.user) {
                let blocked = &mut rows[n].blocked;
                if *blocked != Some(E_UMK_CHANGED) {
                    *blocked = Some(code);
                }
            }
        }
        Ok(rows)
    }

    /// Approve only the exact key validated from the cached signed list. The approval is recorded
    /// for account sync, stamped at Unix seconds `now` (protocol/06 § Account record).
    pub fn trust_verify(
        &mut self,
        user_id: &[u8; 16],
        expected_umk: &[u8; 32],
        now: u64,
    ) -> Result<(), ClientError> {
        self.accept_key(user_id, expected_umk, now, Approval::Person)
    }

    /// Jonas, "follow the other device" (ruling R32): a key change of `user` this device learned
    /// itself (its pending key, from the contact's own validated signed list) is accepted as
    /// verified when the synced verifications already hold exactly that key verified, written by
    /// one of the account's own devices. Nothing else is ever accepted: a synced entry naming
    /// another key, or a key this device has not learned, leaves the pin as it is. Answers whether
    /// it accepted; a refusal leaves the change pending, as before.
    pub(super) fn follow_synced_verification(
        &mut self,
        user: &[u8; 16],
        now: u64,
    ) -> Result<bool, ClientError> {
        let due = self.read(|c| {
            let Some(key) = read_pin(c, user)?.and_then(|p| p.changed) else {
                return Ok(None);
            };
            if own_user_key(c)?.is_some_and(|(own, _)| own == *user) {
                return Ok(None);
            }
            Ok(
                (super::account_record::stored_verification(c, user)? == Some((key, true)))
                    .then_some(key),
            )
        })?;
        let Some(key) = due else {
            return Ok(false);
        };
        match self.accept_key(user, &key, now, Approval::Synced) {
            Ok(()) => Ok(true),
            // The cached list no longer names that key: the change stays pending.
            Err(e) if e.code == E_DEVICE_LIST_STALE || e.code == E_CREDENTIAL => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// `follow_synced_verification` for every contact with a key change pending (after a merge of
    /// the synced verifications).
    pub(super) fn follow_synced_verifications(&mut self, now: u64) -> Result<(), ClientError> {
        let users: Vec<[u8; 16]> = self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT user_id FROM app_trust_pins WHERE changed_umk IS NOT NULL ORDER BY user_id",
            )?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()
                .map_err(Into::into)
        })?;
        // One contact's failure does not keep the others from following; the first is answered.
        let mut first = Ok(());
        for user in users {
            if let Err(e) = self.follow_synced_verification(&user, now)
                && first.is_ok()
            {
                first = Err(e);
            }
        }
        first
    }

    /// Accepts `expected_umk` for `user_id` as verified: the pending changed key or the pinned one,
    /// and only while the cached signed list (validated by this device) is under it. A person's
    /// approval also needs a current leaf of that key named by the list, and is recorded for
    /// account sync; a synced one is already in the record.
    fn accept_key(
        &mut self,
        user_id: &[u8; 16],
        expected_umk: &[u8; 32],
        now: u64,
        approval: Approval,
    ) -> Result<(), ClientError> {
        let cached: Option<([u8; 32], [u8; 32], Vec<u8>)> = self.read(|c| {
            c.query_row(
                "SELECT umk_pub,ssk_pub,list FROM app_device_lists WHERE user_id=?1",
                [user_id.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(Into::into)
        })?;
        let (umk, ssk, blob) = cached.ok_or_else(|| failure(E_DEVICE_LIST_STALE))?;
        if umk != *expected_umk {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        let list = DeviceList::decode(&blob).map_err(|_| failure(E_DEVICE_LIST_STALE))?;
        list.verify(&ssk).map_err(|_| failure(E_CREDENTIAL))?;
        if list.unsigned.user_id.as_bytes() != user_id {
            return Err(failure(E_CREDENTIAL));
        }
        let pin = self
            .read(|c| read_pin(c, user_id))?
            .ok_or_else(|| failure(E_DEVICE_LIST_STALE))?;
        // The key shown for comparison: the pending changed key, or the pinned one.
        if pin.changed.unwrap_or(pin.umk) != *expected_umk {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        let (leaves, unloadable) = self.current_user_leaves(user_id)?;
        let endorsed: Vec<&LeafEvidence> = leaves
            .iter()
            .filter(|leaf| {
                leaf.credential.umk_pub == *expected_umk
                    && leaf.credential.verify_signatures(&leaf.dsk_pub).is_ok()
            })
            .collect();
        // The verified key must still hold a current leaf that its signed list names (a person's
        // comparison was of that leaf's key).
        if approval == Approval::Person
            && !endorsed.iter().any(|leaf| {
                leaf.credential.ssk_pub == ssk
                    && list
                        .check_leaf(
                            &leaf.credential.device_id,
                            &leaf.dsk_pub,
                            leaf.credential.tier,
                        )
                        .is_ok()
            })
        {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        // Blocks this verification ends: every leaf of the verified key, current or named by its
        // list. Blocks of any other key stay until their leaf is removed.
        let mut released: BTreeSet<[u8; 32]> = endorsed.iter().map(|leaf| leaf.dsk_pub).collect();
        released.extend(
            list.unsigned
                .entries
                .iter()
                .filter(|entry| entry.revoked_at.is_none())
                .map(|entry| entry.dsk_pub),
        );
        let own = self.own_leaf();
        self.write(|_, u| {
            u.with_conn(|c| {
                write_pin(
                    c,
                    user_id,
                    &Pin {
                        umk: *expected_umk,
                        first_seen: pin.first_seen,
                        verified: true,
                        changed: None,
                    },
                )?;
                mark_unjudged(c, &unloadable)?;
                if approval == Approval::Person
                    && own_user_key(c)?.is_none_or(|(own, _)| own != *user_id)
                {
                    super::account_record::record_verified(c, user_id, expected_umk, true, now)?;
                }
                for key in &released {
                    c.execute("DELETE FROM app_quarantine WHERE user_id=?1 AND signature_key=?2 AND code='E_UMK_CHANGED'",params![user_id.as_slice(),key.as_slice()])?;
                }
                for leaf in leaves.iter().filter(|leaf| !is_own(&own, leaf)) {
                    let verdict = leaf_verdict(c, leaf)?;
                    let device = leaf.credential.device_id.as_bytes();
                    apply_verdict(c, &leaf.group_id, user_id, device, (leaf.leaf_index, &leaf.dsk_pub), verdict, Some(&leaf.credential))?;
                }
                // Under the accepted key the cached list is the user's own word: it judges their restored rows now, and
                // (below) the shared history that waits for a list, not only at the next ingest.
                retract_refused_restored(c, user_id, &list)?;
                bump_generation(c)
            })?;
            super::history::release_listed(u, user_id)
        })?;
        // Messages the user's current leaves sent while unverified waited as retained evidence;
        // each is released only if its exact leaf now validates (revalidate_pending checks it).
        // A core with no identity has received nothing. Each (group, leaf index) is listed once.
        // The approval is saved above, so it is reported as done (R4): a revalidation that fails
        // here releases nothing and keeps its evidence, which a later revalidation of that leaf
        // (the next validated list of it) releases.
        if own.is_some() {
            for leaf in leaves.iter().filter(|leaf| !is_own(&own, leaf)) {
                let _ = self.revalidate_pending(&leaf.group_id, leaf.leaf_index, 256);
            }
        }
        Ok(())
    }

    /// Pairwise comparison digits for a contact in a current shared MLS group, for exactly the key
    /// the caller will approve with `trust_verify`: `expected_umk` must be the comparison key (the
    /// pending changed key, or the pinned one), else `E_DEVICE_LIST_STALE`.
    pub fn safety_number_for(
        &self,
        user_id: &[u8; 16],
        expected_umk: &[u8; 32],
    ) -> Result<String, ClientError> {
        let comparison_key: Option<[u8; 32]> = self.read(|c| {
            c.query_row(
                "SELECT l.umk_pub FROM app_device_lists l JOIN app_trust_pins p ON p.user_id=l.user_id WHERE l.user_id=?1 AND COALESCE(p.changed_umk,p.umk_pub)=l.umk_pub",
                [user_id.as_slice()],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
        })?;
        let comparison_key = comparison_key.ok_or_else(|| failure(E_CORE_NOT_FOUND))?;
        if comparison_key != *expected_umk {
            return Err(failure(E_DEVICE_LIST_STALE));
        }
        let own = self.own()?;
        let own_cred =
            CredentialIdentity::decode(&own.credential).map_err(|_| failure(E_CORE_STORAGE))?;
        let pending = self.pending_leaves()?;
        let shared = crate::cbor::decode_strict(&pending, |d| {
            let n = d.array_len()?;
            let mut found = false;
            for _ in 0..n {
                d.array(5)?;
                d.skip()?;
                d.skip()?;
                if d.bytes_exact::<16>()? == *user_id {
                    found = true;
                }
                d.skip()?;
                d.skip()?;
            }
            Ok(found)
        })
        .unwrap_or(false);
        if !shared {
            return Err(failure(E_CORE_NOT_FOUND));
        }
        Ok(group_digits(
            &safety_number(&own_cred.umk_pub, &comparison_key),
            DISPLAY_GROUP,
        ))
    }
}

#[cfg(test)]
#[allow(clippy::useless_conversion, clippy::cloned_ref_to_slice_refs)]
mod tests {
    use super::*;
    use crate::identity::{
        CredentialIdentity, DeviceEntry, DeviceListUnsigned, Kind, SignerTier, SskSigner, Tier,
        UmkSigner,
    };
    use crate::ids::{DeviceId, UserId};

    fn pinned_trust_db(
        leaf: &LeafEvidence,
        list: &DeviceList,
        with_pin: bool,
    ) -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().expect("db");
        db.execute_batch(
            "CREATE TABLE app_meta(k TEXT PRIMARY KEY,v BLOB);
             CREATE TABLE app_trust_pins(user_id BLOB PRIMARY KEY,umk_pub BLOB,first_seen INTEGER,verified INTEGER,changed_umk BLOB);
             CREATE TABLE app_device_lists(user_id BLOB PRIMARY KEY,version INTEGER,list BLOB,umk_pub BLOB,ssk_pub BLOB,credential BLOB);",
        )
        .expect("trust tables");
        db.execute_batch(super::super::account_kind::ACCOUNT_KINDS_SCHEMA)
            .expect("account-kind table");
        if with_pin {
            write_pin(
                &db,
                leaf.credential.user_id.as_bytes(),
                &Pin {
                    umk: leaf.credential.umk_pub,
                    first_seen: 1,
                    verified: true,
                    changed: None,
                },
            )
            .expect("write pin");
        }
        db.execute(
            "INSERT INTO app_device_lists(user_id,version,list,umk_pub,ssk_pub) VALUES(?1,?2,?3,?4,?5)",
            params![
                leaf.credential.user_id.as_bytes().as_slice(),
                list.unsigned.version as i64,
                list.encode(),
                leaf.credential.umk_pub.as_slice(),
                leaf.credential.ssk_pub.as_slice(),
            ],
        )
        .expect("cache signed list");
        db
    }

    fn substitute_leaf_keys(leaf: &mut LeafEvidence, seed: u8) -> DeviceList {
        let umk = UmkSigner::from_bytes(&[seed; 32]);
        let ssk = SskSigner::from_bytes(&[seed.wrapping_add(1); 32]);
        leaf.credential.umk_pub = umk.public();
        leaf.credential.ssk_pub = ssk.public();
        leaf.credential.sig_umk_ssk = umk.sign_ssk(&ssk.public());
        leaf.credential.sig_ssk_dev = ssk.sign_device(
            &leaf.credential.device_id,
            &leaf.dsk_pub,
            leaf.credential.kind,
            leaf.credential.tier,
            leaf.credential.signer_tier,
        );
        let unsigned = crate::identity::DeviceListUnsigned {
            v: 1,
            user_id: leaf.credential.user_id,
            version: 1,
            prev_hash: [0; 32],
            entries: vec![crate::identity::DeviceEntry {
                device_id: leaf.credential.device_id,
                dsk_pub: leaf.dsk_pub,
                tier: leaf.credential.tier,
                added_at: 1,
                revoked_at: None,
            }],
        };
        DeviceList {
            sig_ssk: ssk.sign_device_list(&unsigned),
            unsigned,
        }
    }

    fn fixture() -> (LeafEvidence, DeviceList) {
        let umk = UmkSigner::from_bytes(&[0x41; 32]);
        let ssk = SskSigner::from_bytes(&[0x42; 32]);
        let user_id = UserId::from_bytes([0x43; 16]);
        let device_id = DeviceId::from_bytes([0x44; 16]);
        let dsk_pub = [0x45; 32];
        let credential = CredentialIdentity {
            v: 1,
            umk_pub: umk.public(),
            user_id,
            device_id,
            kind: Kind::User,
            tier: Tier::Native,
            signer_tier: SignerTier::Native,
            ssk_pub: ssk.public(),
            sig_umk_ssk: umk.sign_ssk(&ssk.public()),
            sig_ssk_dev: ssk.sign_device(
                &device_id,
                &dsk_pub,
                Kind::User,
                Tier::Native,
                SignerTier::Native,
            ),
        };
        let unsigned = DeviceListUnsigned {
            v: 1,
            user_id,
            version: 1,
            prev_hash: [0; 32],
            entries: vec![DeviceEntry {
                device_id,
                dsk_pub,
                tier: Tier::Native,
                added_at: 1,
                revoked_at: None,
            }],
        };
        let list = DeviceList {
            sig_ssk: ssk.sign_device_list(&unsigned),
            unsigned,
        };
        let leaf = LeafEvidence {
            group_id: [0x46; 16],
            epoch: 1,
            tree_hash: [0x47; 32],
            leaf_index: 1,
            credential,
            dsk_pub,
        };
        (leaf, list)
    }

    #[test]
    fn the_pin_after_the_cached_list_seen_again_through_the_pinned_key_is_no_write() {
        let old = [1u8; 32];
        let new = [2u8; 32];
        let pending = Pin {
            umk: old,
            first_seen: 5,
            verified: false,
            changed: Some(new),
        };
        // The cached list itself, through a leaf of the pinned key: nothing ends, nothing is written.
        assert!(pin_after_list(Some(pending), &old, 9, false).is_none());
        // A strictly newer list under the pinned key ends the change.
        let ended = Pin {
            changed: None,
            ..pending
        };
        assert!(pin_after_list(Some(pending), &old, 9, true) == Some(ended));
        // Through the changed key, or with no change pending, the pin follows next_pin.
        assert!(pin_after_list(Some(pending), &new, 9, false) == Some(pending));
        assert!(pin_after_list(Some(ended), &old, 9, false) == Some(ended));
        let first = Pin {
            umk: old,
            first_seen: 9,
            verified: false,
            changed: None,
        };
        assert!(pin_after_list(None, &old, 9, false) == Some(first));
    }

    #[test]
    fn signed_v1_and_exact_head_pass() {
        let (leaf, list) = fixture();
        let out = validate_history(
            &leaf,
            leaf.credential.user_id.as_bytes().try_into().unwrap(),
            &[list.clone()],
            &list,
        )
        .expect("valid");
        assert_eq!(out.version, 1);
        assert_eq!(out.umk_pub, leaf.credential.umk_pub);
    }

    #[test]
    fn gap_rollback_wrong_signer_cross_user_and_substitute_are_refused() {
        let (leaf, first) = fixture();
        let requested: [u8; 16] = *leaf.credential.user_id.as_bytes();
        let ssk = SskSigner::from_bytes(&[0x42; 32]);
        let mut second = first.clone();
        second.unsigned.version = 2;
        second.unsigned.prev_hash = first.hash();
        second.sig_ssk = ssk.sign_device_list(&second.unsigned);
        let mut gap = second.clone();
        gap.unsigned.version = 3;
        gap.sig_ssk = ssk.sign_device_list(&gap.unsigned);
        assert_eq!(
            validate_history(&leaf, &requested, &[first.clone(), gap.clone()], &gap)
                .unwrap_err()
                .code,
            "E_DEVICE_LIST_STALE"
        );
        assert_eq!(
            validate_history(&leaf, &requested, &[first.clone(), first.clone()], &first)
                .unwrap_err()
                .code,
            "E_DEVICE_LIST_STALE"
        );
        let mut wrong_signer = second.clone();
        wrong_signer.sig_ssk = [0; 64];
        assert_eq!(
            validate_history(
                &leaf,
                &requested,
                &[first.clone(), wrong_signer.clone()],
                &wrong_signer
            )
            .unwrap_err()
            .code,
            "E_CREDENTIAL"
        );
        let mut cross_user = second.clone();
        cross_user.unsigned.user_id = UserId::from_bytes([0x99; 16]);
        cross_user.sig_ssk = ssk.sign_device_list(&cross_user.unsigned);
        assert_eq!(
            validate_history(
                &leaf,
                &requested,
                &[first.clone(), cross_user.clone()],
                &cross_user
            )
            .unwrap_err()
            .code,
            "E_CREDENTIAL"
        );
        let mut substitute = leaf.clone();
        substitute.dsk_pub = [0x98; 32];
        assert_eq!(
            validate_history(&substitute, &requested, &[first.clone()], &first)
                .unwrap_err()
                .code,
            "E_CREDENTIAL"
        );
        substitute.credential.sig_ssk_dev = ssk.sign_device(
            &substitute.credential.device_id,
            &substitute.dsk_pub,
            Kind::User,
            Tier::Native,
            SignerTier::Native,
        );
        assert_eq!(
            validate_history(
                &substitute,
                &requested,
                std::slice::from_ref(&first),
                &first
            )
            .unwrap_err()
            .code,
            "E_CREDENTIAL"
        );
        let mut wrong_ssk = leaf.clone();
        wrong_ssk.credential.ssk_pub = [0x97; 32];
        assert_eq!(
            validate_history(&wrong_ssk, &requested, &[first.clone()], &first)
                .unwrap_err()
                .code,
            "E_CREDENTIAL"
        );
        let mut bad_credential = leaf.clone();
        bad_credential.credential.sig_umk_ssk = [0; 64];
        assert_eq!(
            validate_history(
                &bad_credential,
                &requested,
                std::slice::from_ref(&first),
                &first
            )
            .unwrap_err()
            .code,
            "E_CREDENTIAL"
        );
    }

    /// v1 and v2 of the fixture user; v2 is the cached list in the anchor-check tests.
    fn v1_v2() -> (DeviceList, DeviceList) {
        let (_, v1) = fixture();
        let mut v2 = v1.clone();
        v2.unsigned.version = 2;
        v2.unsigned.prev_hash = v1.hash();
        v2.sig_ssk = SskSigner::from_bytes(&[0x42; 32]).sign_device_list(&v2.unsigned);
        (v1, v2)
    }

    // Each anchor check of `ingest_leaf` refuses a rollback below the cached v2 by itself: a test
    // per check, with the other two out of the picture, and the no-op refresh (the cached v2
    // served again) as the control every check must let through.

    #[test]
    fn the_anchor_version_check_alone_refuses_a_rollback() {
        let (v1, v2) = v1_v2();
        assert!(
            anchor_version_differs(2, &v1),
            "first row v1 under a cached v2"
        );
        assert!(!anchor_version_differs(2, &v2));
    }

    #[test]
    fn the_anchor_byte_check_alone_refuses_a_rollback() {
        let (v1, v2) = v1_v2();
        let cached = v2.encode();
        assert!(
            anchor_bytes_differ(&cached, &v1),
            "first row v1 under a cached v2"
        );
        assert!(!anchor_bytes_differ(&cached, &v2));
    }

    #[test]
    fn the_head_check_alone_refuses_a_rollback() {
        let (v1, v2) = v1_v2();
        assert!(head_below_cached(2, &v1), "head v1 under a cached v2");
        assert!(
            !head_below_cached(2, &v2),
            "a head at the cached version is no rollback"
        );
        // The rollback only this check of the three sees: the cached v2 as the first row, head v1.
        assert!(!anchor_version_differs(2, &v2) && !anchor_bytes_differ(&v2.encode(), &v2));
    }

    #[test]
    fn the_cached_version_check_alone_refuses_a_zero_cache() {
        assert!(cached_version_invalid(0) && cached_version_invalid(-1));
        assert!(!cached_version_invalid(1) && !cached_version_invalid(2));
        // A well-formed first row and head at version 0, byte-equal to the cached blob: the other
        // three checks do not see a cached version of 0.
        let (mut v0, _) = v1_v2();
        v0.unsigned.version = 0;
        v0.sig_ssk = SskSigner::from_bytes(&[0x42; 32]).sign_device_list(&v0.unsigned);
        assert!(!anchor_version_differs(0, &v0));
        assert!(!anchor_bytes_differ(&v0.encode(), &v0));
        assert!(!head_below_cached(0, &v0));
    }

    #[test]
    fn history_limit_and_revoked_device_are_refused() {
        let (leaf, first) = fixture();
        let requested: [u8; 16] = *leaf.credential.user_id.as_bytes();
        let too_many = vec![first.clone(); 1025];
        assert_eq!(
            validate_history(&leaf, &requested, &too_many, &first)
                .unwrap_err()
                .code,
            "E_CORE_LIMIT"
        );
        let ssk = SskSigner::from_bytes(&[0x42; 32]);
        let mut revoked = first.clone();
        revoked.unsigned.entries[0].revoked_at = Some(2);
        revoked.sig_ssk = ssk.sign_device_list(&revoked.unsigned);
        assert_eq!(
            validate_history(&leaf, &requested, &[revoked.clone()], &revoked)
                .unwrap_err()
                .code,
            "E_DEVICE_REVOKED"
        );
    }

    #[test]
    fn quarantine_retracts_already_displayed_and_indexed_text() {
        let db = rusqlite::Connection::open_in_memory().expect("db");
        super::super::schema::migrate_conn(&db).expect("v4 schema");
        let group = [0x51; 16];
        let device = [0x52; 16];
        db.execute(
            "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(?1,0,?2,2)",
            rusqlite::params![group.as_slice(), [0x53u8; 16].as_slice()],
        )
        .expect("group");
        db.execute(
            "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,reason,sender_user,sender_device,type,body,envelope,franking_tag,edit_body) \
             VALUES(?1,1,1,1,0,'',?2,?3,0,'naïve lantern',x'80',?4,'edited lantern')",
            rusqlite::params![group.as_slice(), [0x54u8; 16].as_slice(), device.as_slice(), [0x55u8; 32].as_slice()],
        ).expect("accepted message");
        db.execute(
            "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,1,?2,?3,'naïve lantern',' naive lantern')",
            rusqlite::params![group.as_slice(),[0x54u8;16].as_slice(),device.as_slice()],
        ).expect("indexed message");
        retract_device(&db, &group, &[0x54u8; 16], &device, "E_UMK_CHANGED").expect("retract");
        let (status, reason, body, envelope, edit): (i64, String, String, Option<Vec<u8>>, Option<String>) = db.query_row(
            "SELECT status,reason,body,envelope,edit_body FROM app_messages WHERE group_id=?1 AND seq=1",
            [group.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        ).expect("message");
        assert_eq!(
            (status, reason.as_str(), body.as_str()),
            (1, "E_UMK_CHANGED", "")
        );
        assert_eq!(envelope, None);
        assert_eq!(edit, None);
        let count: i64 = db
            .query_row(
                "SELECT count(*) FROM app_search_rows WHERE group_id=?1",
                [group.as_slice()],
                |r| r.get(0),
            )
            .expect("index");
        assert_eq!(count, 0);
    }

    #[test]
    fn retract_device_scopes_a_colliding_id_to_the_authenticated_user() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        super::super::schema::migrate_conn(&db).unwrap();
        let group = [0x91u8; 16];
        let device = [0x92u8; 16];
        let victim = [0x93u8; 16];
        let offender = [0x94u8; 16];
        db.execute(
            "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(?1,0,?2,2)",
            rusqlite::params![group.as_slice(), [0x95u8; 16].as_slice()],
        )
        .unwrap();
        for (seq, user, body) in [(1, victim, "honest comet"), (2, offender, "bad comet")] {
            db.execute("INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,type,body,franking_tag) VALUES(?1,?2,1,1,0,?3,?4,0,?5,?6)",
                rusqlite::params![group.as_slice(), seq, user.as_slice(), device.as_slice(), body, [0x96u8;32].as_slice()]).unwrap();
            db.execute(
                "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,?2,?3,?4,?5,?6)",
                rusqlite::params![group.as_slice(), seq,user.as_slice(),device.as_slice(), body, format!(" {body}")],
            )
            .unwrap();
        }
        retract_device(&db, &group, &offender, &device, "E_CREDENTIAL").unwrap();
        let status: Vec<(i64, String)> = db
            .prepare("SELECT status,body FROM app_messages WHERE group_id=?1 ORDER BY seq")
            .unwrap()
            .query_map([group.as_slice()], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(status, vec![(0, "honest comet".into()), (1, String::new())]);
        let indexed: Vec<i64> = db
            .prepare("SELECT seq FROM app_search_rows WHERE group_id=?1 ORDER BY seq")
            .unwrap()
            .query_map([group.as_slice()], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(indexed, vec![1]);
    }

    #[test]
    fn colliding_device_ids_keep_independent_quarantine_and_remove_blocks() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        super::super::schema::migrate_conn(&db).unwrap();
        let group = [0x81; 16];
        let device = [0x82; 16];
        let honest = [0x83; 16];
        let changed = [0x84; 16];
        for user in [honest, changed] {
            quarantine_device(&db, &group, &user, &device, E_UMK_CHANGED).unwrap();
        }
        let count: i64 = db
            .query_row(
                "SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND device_id=?2",
                params![group.as_slice(), device.as_slice()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 2, "each user's changed-key block has its own row");
        clear_group_block(&db, &group, &changed, &device, &[]).unwrap();
        let remaining: [u8; 16] = db
            .query_row(
                "SELECT user_id FROM app_quarantine WHERE group_id=?1 AND device_id=?2",
                params![group.as_slice(), device.as_slice()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            remaining, honest,
            "removing one leaf must leave the other user's block"
        );
    }

    #[test]
    fn trust_pins_and_visibility_rows_store_the_authenticated_pair() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        super::super::schema::migrate_conn(&db).unwrap();
        let user = [0x31; 16];
        let other_user = [0x32; 16];
        let device = [0x33; 16];
        // The UMK pin belongs to the user (protocol/03 rule 2): two users colliding on a device
        // id keep two independent pins, and one user cannot hold two disagreeing pins.
        for owner in [user, other_user] {
            db.execute(
                "INSERT INTO app_trust_pins(user_id,umk_pub,first_seen,verified) VALUES(?1,?2,1,0)",
                params![owner.as_slice(), [0x34u8; 32].as_slice()],
            )
            .unwrap();
        }
        let pins: i64 = db
            .query_row(
                "SELECT count(*) FROM app_trust_pins WHERE user_id IN (?1,?2)",
                params![user.as_slice(), other_user.as_slice()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pins, 2);
        assert!(
            db.execute(
                "INSERT INTO app_trust_pins(user_id,umk_pub,first_seen,verified) VALUES(?1,?2,1,1)",
                params![user.as_slice(), [0x36u8; 32].as_slice()],
            )
            .is_err(),
            "a second, disagreeing pin for one user is unrepresentable"
        );
        db.execute(
            "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,1,?2,?3,'honest comet',' honest comet')",
            params![[0x35u8;16].as_slice(),user.as_slice(),device.as_slice()],
        ).unwrap();
        let pair: ([u8; 16], [u8; 16]) = db
            .query_row(
                "SELECT user_id,device_id FROM app_search_rows WHERE seq=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(pair, (user, device));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_undecodable_merged_leaf_is_a_failed_leaf() {
        use crate::ids::DeviceId;
        use crate::mls::{CIPHERSUITE, DillaBinding, DillaProvider, GroupKind, build_key_package};
        use openmls::prelude::{BasicCredential, CredentialWithKey, GroupId, MlsGroup};
        use openmls_basic_credential::SignatureKeyPair;
        use std::sync::{Arc, Mutex};

        let db = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let provider = DillaProvider::new(Arc::clone(&db));
        provider.storage().migrate().unwrap();
        let owner_signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).unwrap();
        owner_signer.store(provider.storage()).unwrap();
        let (mut owner, mut owner_list) = fixture();
        let owner_key: [u8; 32] = owner_signer.public().try_into().unwrap();
        owner_list.unsigned.entries[0].dsk_pub = owner_key;
        owner_list.sig_ssk =
            SskSigner::from_bytes(&[0x42; 32]).sign_device_list(&owner_list.unsigned);
        owner.credential.sig_ssk_dev = SskSigner::from_bytes(&[0x42; 32]).sign_device(
            &DeviceId::from_bytes([0x44; 16]),
            &owner_key,
            Kind::User,
            Tier::Native,
            SignerTier::Native,
        );
        let owner_cred = CredentialWithKey {
            credential: BasicCredential::new(owner.credential.encode()).into(),
            signature_key: owner_signer.public().into(),
        };
        let group_id = [0x46; 16];
        let binding = DillaBinding {
            v: 1,
            instance_id: crate::ids::InstanceId::from_bytes([0x11; 16]),
            community_id: None,
            target_id: [0x33; 16],
            kind: GroupKind::Text,
            policy_version: 1,
            e2ee_version: 1,
            media_version: GroupKind::Text.media_version(),
        };
        DillaGroup::create(
            &provider,
            &owner_signer,
            owner_cred,
            GroupId::from_slice(&group_id),
            binding,
            None,
        )
        .unwrap();
        let malformed_signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).unwrap();
        malformed_signer.store(provider.storage()).unwrap();
        let malformed = CredentialWithKey {
            credential: BasicCredential::new(b"not a dilla identity".to_vec()).into(),
            signature_key: malformed_signer.public().into(),
        };
        let kp = build_key_package(&provider, &malformed_signer, malformed, false).unwrap();
        let mut raw = MlsGroup::load(provider.storage(), &GroupId::from_slice(&group_id))
            .unwrap()
            .unwrap();
        raw.add_members(&provider, &owner_signer, &[kp.key_package().clone()])
            .unwrap();
        raw.merge_pending_commit(&provider).unwrap();
        let group = DillaGroup::load(&provider, &GroupId::from_slice(&group_id))
            .unwrap()
            .unwrap();
        let db = db.lock().unwrap();
        super::super::schema::migrate_conn(&db).unwrap();
        db.execute(
            "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(?1,0,?2,2)",
            params![group_id.as_slice(), [0x33u8; 16].as_slice()],
        )
        .unwrap();
        db.execute("INSERT INTO app_device_lists(user_id,version,list,umk_pub,ssk_pub) VALUES(?1,1,?2,?3,?4)",params![owner.credential.user_id.as_bytes(),owner_list.encode(),owner.credential.umk_pub.as_slice(),owner.credential.ssk_pub.as_slice()]).unwrap();
        db.execute(
            "INSERT INTO app_trust_pins(user_id,umk_pub,first_seen,verified) VALUES(?1,?2,1,0)",
            params![
                owner.credential.user_id.as_bytes(),
                owner.credential.umk_pub.as_slice()
            ],
        )
        .unwrap();
        let malformed_key: [u8; 32] = malformed_signer.public().try_into().unwrap();
        db.execute("INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,sender_sig_key,type,body,franking_tag) VALUES(?1,1,0,1,0,?2,?3,?4,0,'malformed historical comet',?5)",params![group_id.as_slice(),[0x66u8;16].as_slice(),[0x67u8;16].as_slice(),malformed_key.as_slice(),[0x68u8;32].as_slice()]).unwrap();
        db.execute("INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,1,?2,?3,'malformed historical comet',' malformed historical comet')",params![group_id.as_slice(),[0x66u8;16].as_slice(),[0x67u8;16].as_slice()]).unwrap();
        audit_tree(
            &db,
            &group,
            &group_id,
            &[0x43; 16],
            &[0x44; 16],
            Some((&[0x43; 16], &[0x44; 16])),
            Some(&[]),
        )
        .unwrap();
        let failed: i64 = db
            .query_row(
                "SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND code='E_CREDENTIAL'",
                [group_id.as_slice()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(failed, 1, "the nameless leaf must be quarantined");
        let old: (i64, String) = db
            .query_row(
                "SELECT status,body FROM app_messages WHERE group_id=?1 AND seq=1",
                [group_id.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            old,
            (1, String::new()),
            "a failed nameless leaf retracts rows bearing its signature key"
        );
        let hits: i64 = db
            .query_row(
                "SELECT count(*) FROM app_search_rows WHERE group_id=?1",
                [group_id.as_slice()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 0);
        let credited: i64 = db.query_row(
            "SELECT count(*) FROM app_trust_audit WHERE group_id=?1 AND added_by_user=?2 AND added_by_device=?3 AND code='E_CREDENTIAL'",
            params![group_id.as_slice(), [0x43u8;16].as_slice(), [0x44u8;16].as_slice()],
            |r| r.get(0),
        ).unwrap_or(0);
        assert_eq!(
            credited, 1,
            "the failed Add must name its authenticated committer"
        );
        let author_blocked: i64 = db.query_row(
            "SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND user_id=?2 AND device_id=?3",
            params![group_id.as_slice(), [0x43u8;16].as_slice(), [0x44u8;16].as_slice()],
            |r| r.get(0),
        ).unwrap();
        assert_eq!(author_blocked, 0, "the committer stays usable");
        drop(db);
        let mut core = ClientCore {
            provider,
            signer: None,
            groups: Default::default(),
            interaction_groups_removed: 0,
            bot_stored_text_kept: false,
            sync_lacked: Default::default(),
            archive_pending: Default::default(),
            leaves: None,
            people: Default::default(),
            leaf_walks: Default::default(),
        };
        core.trust_verify(
            owner.credential.user_id.as_bytes().try_into().unwrap(),
            &owner.credential.umk_pub,
            1,
        )
        .expect("unrelated malformed leaf cannot prevent exact-key verification");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn forged_local_pair_quarantines_only_its_authenticated_leaf() {
        use crate::ids::DeviceId;
        use crate::mls::{CIPHERSUITE, DillaBinding, DillaProvider, GroupKind, build_key_package};
        use openmls::prelude::{BasicCredential, CredentialWithKey, GroupId, MlsGroup};
        use openmls_basic_credential::SignatureKeyPair;
        use std::sync::{Arc, Mutex};

        let db = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let provider = DillaProvider::new(Arc::clone(&db));
        provider.storage().migrate().unwrap();
        let owner_signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).unwrap();
        owner_signer.store(provider.storage()).unwrap();
        let (mut owner, mut list) = fixture();
        let owner_key: [u8; 32] = owner_signer.public().try_into().unwrap();
        let ssk = SskSigner::from_bytes(&[0x42; 32]);
        owner.credential.sig_ssk_dev = ssk.sign_device(
            &DeviceId::from_bytes([0x44; 16]),
            &owner_key,
            Kind::User,
            Tier::Native,
            SignerTier::Native,
        );
        list.unsigned.entries[0].dsk_pub = owner_key;
        list.sig_ssk = ssk.sign_device_list(&list.unsigned);
        let owner_cred = CredentialWithKey {
            credential: BasicCredential::new(owner.credential.encode()).into(),
            signature_key: owner_signer.public().into(),
        };
        let group_id = [0x46; 16];
        let binding = DillaBinding {
            v: 1,
            instance_id: crate::ids::InstanceId::from_bytes([0x11; 16]),
            community_id: None,
            target_id: [0x33; 16],
            kind: GroupKind::Text,
            policy_version: 1,
            e2ee_version: 1,
            media_version: GroupKind::Text.media_version(),
        };
        DillaGroup::create(
            &provider,
            &owner_signer,
            owner_cred,
            GroupId::from_slice(&group_id),
            binding,
            None,
        )
        .unwrap();
        let forged_signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).unwrap();
        forged_signer.store(provider.storage()).unwrap();
        let forged_key: [u8; 32] = forged_signer.public().try_into().unwrap();
        let mut forged = owner.credential.clone();
        forged.sig_ssk_dev = ssk.sign_device(
            &forged.device_id,
            &forged_key,
            Kind::User,
            Tier::Native,
            SignerTier::Native,
        );
        let forged_cred = CredentialWithKey {
            credential: BasicCredential::new(forged.encode()).into(),
            signature_key: forged_signer.public().into(),
        };
        let kp = build_key_package(&provider, &forged_signer, forged_cred, false).unwrap();
        let mut raw = MlsGroup::load(provider.storage(), &GroupId::from_slice(&group_id))
            .unwrap()
            .unwrap();
        raw.add_members(&provider, &owner_signer, &[kp.key_package().clone()])
            .unwrap();
        raw.merge_pending_commit(&provider).unwrap();
        let group = DillaGroup::load(&provider, &GroupId::from_slice(&group_id))
            .unwrap()
            .unwrap();
        let db = db.lock().unwrap();
        super::super::schema::migrate_conn(&db).unwrap();
        db.execute(
            "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(?1,0,?2,2)",
            params![group_id.as_slice(), [0x33u8; 16].as_slice()],
        )
        .unwrap();
        db.execute("INSERT INTO app_device_lists(user_id,version,list,umk_pub,ssk_pub) VALUES(?1,1,?2,?3,?4)",params![owner.credential.user_id.as_bytes(),list.encode(),owner.credential.umk_pub.as_slice(),owner.credential.ssk_pub.as_slice()]).unwrap();
        for (seq, leaf, body, key) in [
            (1, 0, "honest comet", owner_key),
            (2, 1, "forged comet", forged_key),
        ] {
            db.execute("INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,sender_leaf,sender_sig_key,type,body,franking_tag) VALUES(?1,?2,0,1,0,?3,?4,?5,?6,0,?7,?8)",params![group_id.as_slice(),seq,owner.credential.user_id.as_bytes(),owner.credential.device_id.as_bytes(),leaf,key.as_slice(),body,[0x77u8;32].as_slice()]).unwrap();
            db.execute("INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,?2,?3,?4,?5,?6)",params![group_id.as_slice(),seq,owner.credential.user_id.as_bytes(),owner.credential.device_id.as_bytes(),body,format!(" {body}")]).unwrap();
        }
        audit_tree(
            &db,
            &group,
            &group_id,
            owner.credential.user_id.as_bytes().try_into().unwrap(),
            owner.credential.device_id.as_bytes().try_into().unwrap(),
            None,
            Some(&[]),
        )
        .unwrap();
        let rows: Vec<(i64, String)> = db
            .prepare("SELECT status,body FROM app_messages WHERE group_id=?1 ORDER BY seq")
            .unwrap()
            .query_map([group_id.as_slice()], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows, vec![(0, "honest comet".into()), (1, String::new())]);
        let indexed: Vec<i64> = db
            .prepare("SELECT seq FROM app_search_rows WHERE group_id=?1 ORDER BY seq")
            .unwrap()
            .query_map([group_id.as_slice()], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(indexed, vec![1]);
        let bad: i64 = db.query_row("SELECT count(*) FROM app_trust_audit WHERE group_id=?1 AND signature_key=?2 AND code IN ('E_CREDENTIAL','E_DEVICE_UNLISTED')",params![group_id.as_slice(),forged_key.as_slice()],|r|r.get(0)).unwrap();
        assert_eq!(bad, 1);
        let pair_block: i64 = db.query_row("SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND user_id=?2 AND device_id=?3 AND signature_key=?4",params![group_id.as_slice(),owner.credential.user_id.as_bytes(),owner.credential.device_id.as_bytes(),owner_key.as_slice()],|r|r.get(0)).unwrap();
        assert_eq!(
            pair_block, 0,
            "the valid local leaf cannot inherit its forgery's verdict"
        );
        let forged_block: i64 = db.query_row("SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND user_id=?2 AND device_id=?3 AND signature_key=?4",params![group_id.as_slice(),owner.credential.user_id.as_bytes(),owner.credential.device_id.as_bytes(),forged_key.as_slice()],|r|r.get(0)).unwrap();
        assert_eq!(
            forged_block, 1,
            "the forged leaf keeps its own failed verdict"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn real_remove_of_colliding_device_id_releases_only_departed_users_block() {
        use crate::ids::{DeviceId, InstanceId, UserId};
        use crate::mls::{CIPHERSUITE, DillaBinding, DillaProvider, GroupKind, build_key_package};
        use openmls::prelude::{
            BasicCredential, CredentialWithKey, GroupId, LeafNodeIndex, MlsGroup,
        };
        use openmls_basic_credential::SignatureKeyPair;
        use std::sync::{Arc, Mutex};

        let db = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let provider = DillaProvider::new(Arc::clone(&db));
        provider.storage().migrate().unwrap();
        let owner_signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).unwrap();
        owner_signer.store(provider.storage()).unwrap();
        let (mut owner, _) = fixture();
        let owner_key: [u8; 32] = owner_signer.public().try_into().unwrap();
        owner.credential.sig_ssk_dev = SskSigner::from_bytes(&[0x42; 32]).sign_device(
            &DeviceId::from_bytes([0x44; 16]),
            &owner_key,
            Kind::User,
            Tier::Native,
            SignerTier::Native,
        );
        let owner_cred = CredentialWithKey {
            credential: BasicCredential::new(owner.credential.encode()).into(),
            signature_key: owner_signer.public().into(),
        };
        let group_id = [0x46; 16];
        let binding = DillaBinding {
            v: 1,
            instance_id: InstanceId::from_bytes([0x11; 16]),
            community_id: None,
            target_id: [0x33; 16],
            kind: GroupKind::Text,
            policy_version: 1,
            e2ee_version: 1,
            media_version: GroupKind::Text.media_version(),
        };
        DillaGroup::create(
            &provider,
            &owner_signer,
            owner_cred,
            GroupId::from_slice(&group_id),
            binding,
            None,
        )
        .unwrap();

        let departed_signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).unwrap();
        departed_signer.store(provider.storage()).unwrap();
        let departed_umk = UmkSigner::from_bytes(&[0x55; 32]);
        let departed_ssk = SskSigner::from_bytes(&[0x56; 32]);
        let departed_key: [u8; 32] = departed_signer.public().try_into().unwrap();
        let mut identity = owner.credential;
        identity.user_id = UserId::from_bytes([0x55; 16]);
        identity.umk_pub = departed_umk.public();
        identity.ssk_pub = departed_ssk.public();
        identity.sig_umk_ssk = departed_umk.sign_ssk(&identity.ssk_pub);
        identity.sig_ssk_dev = departed_ssk.sign_device(
            &identity.device_id,
            &departed_key,
            Kind::User,
            Tier::Native,
            SignerTier::Native,
        );
        let departed_cred = CredentialWithKey {
            credential: BasicCredential::new(identity.encode()).into(),
            signature_key: departed_signer.public().into(),
        };
        let kp = build_key_package(&provider, &departed_signer, departed_cred, false).unwrap();
        let mut raw = MlsGroup::load(provider.storage(), &GroupId::from_slice(&group_id))
            .unwrap()
            .unwrap();
        raw.add_members(&provider, &owner_signer, &[kp.key_package().clone()])
            .unwrap();
        raw.merge_pending_commit(&provider).unwrap();
        let before_group = DillaGroup::load(&provider, &GroupId::from_slice(&group_id))
            .unwrap()
            .unwrap();
        let before = member_devices(&before_group);
        assert_eq!(
            before.iter().map(|(u, d, _)| (*u, *d)).collect::<Vec<_>>(),
            vec![([0x43; 16], [0x44; 16]), ([0x55; 16], [0x44; 16])]
        );

        raw = MlsGroup::load(provider.storage(), &GroupId::from_slice(&group_id))
            .unwrap()
            .unwrap();
        raw.remove_members(&provider, &owner_signer, &[LeafNodeIndex::new(1)])
            .unwrap();
        raw.merge_pending_commit(&provider).unwrap();
        let after_group = DillaGroup::load(&provider, &GroupId::from_slice(&group_id))
            .unwrap()
            .unwrap();
        let after = member_devices(&after_group);
        assert_eq!(
            after.iter().map(|(u, d, _)| (*u, *d)).collect::<Vec<_>>(),
            vec![([0x43; 16], [0x44; 16])]
        );
        let db = db.lock().unwrap();
        super::super::schema::migrate_conn(&db).unwrap();
        db.execute("INSERT INTO app_quarantine(group_id,user_id,device_id,signature_key,code) VALUES(?1,?2,?3,?4,'E_UMK_CHANGED')",
            params![group_id.as_slice(),[0x55u8;16].as_slice(),[0x44u8;16].as_slice(),before[1].2.as_slice()]).unwrap();
        clear_removed_blocks(&db, &group_id, &before, &after).unwrap();
        let blocked: i64 = db
            .query_row(
                "SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND code='E_UMK_CHANGED'",
                [group_id.as_slice()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            blocked, 0,
            "a validated Remove clears this group's send block"
        );
    }

    #[test]
    fn retracting_a_remote_edit_refolds_its_honest_target() {
        let db = rusqlite::Connection::open_in_memory().expect("db");
        super::super::schema::migrate_conn(&db).expect("v4 schema");
        let group = [0x71u8; 16];
        let author = [0x72u8; 16];
        let honest_device = [0x73u8; 16];
        let bad_device = [0x74u8; 16];
        let target = [0x75u8; 16];
        db.execute(
            "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(?1,0,?2,2)",
            rusqlite::params![group.as_slice(), [0x76u8; 16].as_slice()],
        )
        .expect("group");
        db.execute("INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,body,franking_tag) VALUES(?1,1,1,1,0,?2,?3,?4,0,'original lantern',?5)", rusqlite::params![group.as_slice(),author.as_slice(),honest_device.as_slice(),target.as_slice(),[0x77u8;32].as_slice()]).expect("target");
        db.execute("INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,body,franking_tag,reply_to) VALUES(?1,2,1,2,0,?2,?3,?4,1,'tampered lantern',?5,?6)", rusqlite::params![group.as_slice(),author.as_slice(),bad_device.as_slice(),[0x78u8;16].as_slice(),[0x79u8;32].as_slice(),target.as_slice()]).expect("edit");
        super::super::fold::refold(
            &db,
            &group,
            &target,
            &super::super::fold::FoldScope::Full,
            None,
            None,
        )
        .expect("initial fold");
        let before: Option<String> = db
            .query_row(
                "SELECT edit_body FROM app_messages WHERE group_id=?1 AND seq=1",
                [group.as_slice()],
                |r| r.get(0),
            )
            .expect("edit body");
        assert_eq!(before.as_deref(), Some("tampered lantern"));
        retract_device(&db, &group, &author, &bad_device, "E_CREDENTIAL").expect("retract edit");
        let after: Option<String> = db
            .query_row(
                "SELECT edit_body FROM app_messages WHERE group_id=?1 AND seq=1",
                [group.as_slice()],
                |r| r.get(0),
            )
            .expect("refolded body");
        assert_eq!(after, None);
    }

    #[test]
    fn validated_remove_clears_one_group_block_without_verifying_key() {
        let db = rusqlite::Connection::open_in_memory().expect("db");
        super::super::schema::migrate_conn(&db).expect("v4 schema");
        let first = [0x61; 16];
        let second = [0x62; 16];
        let device = [0x63; 16];
        for group in [first, second] {
            db.execute(
                "INSERT INTO app_quarantine(group_id,user_id,device_id,code) VALUES(?1,?2,?3,'E_UMK_CHANGED')",
                rusqlite::params![group.as_slice(), [0x64u8; 16].as_slice(), device.as_slice()],
            )
            .expect("block");
        }
        db.execute(
            "INSERT INTO app_trust_pins(user_id,umk_pub,first_seen,verified,changed_umk) VALUES(?1,?2,1,0,?3)",
            rusqlite::params![[0x64u8; 16].as_slice(), [0x65u8; 32].as_slice(), [0x66u8; 32].as_slice()],
        ).expect("changed pin");
        clear_group_block(&db, &first, &[0x64u8; 16], &device, &[]).expect("validated remove");
        let count = |group: &[u8; 16]| -> i64 {
            db.query_row(
                "SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND device_id=?2",
                rusqlite::params![group.as_slice(), device.as_slice()],
                |r| r.get(0),
            )
            .expect("block count")
        };
        assert_eq!((count(&first), count(&second)), (0, 1));
        let verified: i64 = db
            .query_row(
                "SELECT verified FROM app_trust_pins WHERE user_id=?1",
                [[0x64u8; 16].as_slice()],
                |r| r.get(0),
            )
            .expect("pin");
        assert_eq!(verified, 0);
    }

    #[test]
    fn failed_same_pair_leaf_cannot_replace_a_changed_key_send_block() {
        for forged_first in [false, true] {
            let db = rusqlite::Connection::open_in_memory().unwrap();
            super::super::schema::migrate_conn(&db).unwrap();
            let group = [0x91; 16];
            let user = [0x92; 16];
            let device = [0x93; 16];
            let changed = || {
                record_quarantine(&db, &group, &user, &device, &[0x94; 32], E_UMK_CHANGED).unwrap()
            };
            let forged = || {
                record_quarantine(&db, &group, &user, &device, &[0x95; 32], E_CREDENTIAL).unwrap()
            };
            if forged_first {
                forged();
                changed();
            } else {
                changed();
                forged();
            }
            let blocked: i64 = db.query_row(
                "SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND code='E_UMK_CHANGED'",
                [group.as_slice()],
                |r| r.get(0),
            ).unwrap();
            assert_eq!(
                blocked, 1,
                "a forged leaf must not clear the changed user's send block"
            );
            clear_group_block(&db, &group, &user, &device, &[0x95; 32]).unwrap();
            let still_blocked: i64 = db.query_row("SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND code='E_UMK_CHANGED'",[group.as_slice()],|r|r.get(0)).unwrap();
            assert_eq!(
                still_blocked, 1,
                "removing the forged leaf cannot release the changed leaf's block"
            );
        }
    }

    // ---- Task S1: the instance-signed account kind (account_kind.rs; Ruling AW: no key) ----

    const INSTANCE: [u8; 16] = [0x51; 16];

    fn instance_key() -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&[0x52; 32])
    }

    /// Store an attestation row as `account_kind_ingest` does: `stored_kind` in the row, the
    /// signature over `signed` = (instance, user, kind) under `key`; the seen flag set.
    fn attest(
        db: &rusqlite::Connection,
        user: &[u8; 16],
        stored_kind: u8,
        signed: (&[u8; 16], &[u8; 16], u8),
        key: &ed25519_dalek::SigningKey,
    ) {
        use ed25519_dalek::Signer;
        let message =
            super::super::account_kind::account_kind_message(signed.0, signed.1, signed.2);
        let sig = key.sign(&message).to_bytes();
        db.execute(
            "INSERT OR REPLACE INTO app_account_kinds(user_id,kind,key_id,signature,instance_key,instance_id) VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                user.as_slice(),
                i64::from(stored_kind),
                [0x53u8; 16].as_slice(),
                sig.as_slice(),
                instance_key().verifying_key().to_bytes().as_slice(),
                INSTANCE.as_slice()
            ],
        )
        .expect("attestation row");
        schema::meta_put(db, super::super::account_kind::ACCOUNT_KIND_SEEN, &[1]).expect("seen");
    }

    fn bot_leaf(leaf: &mut LeafEvidence) {
        let ssk = SskSigner::from_bytes(&[0x42; 32]);
        leaf.credential.kind = Kind::Bot;
        leaf.credential.sig_ssk_dev = ssk.sign_device(
            &leaf.credential.device_id,
            &leaf.dsk_pub,
            Kind::Bot,
            leaf.credential.tier,
            leaf.credential.signer_tier,
        );
    }

    #[test]
    fn account_kind_absent_and_never_seen_keeps_the_earlier_rule() {
        let (leaf, list) = fixture();
        let db = pinned_trust_db(&leaf, &list, true);
        assert_eq!(leaf_verdict(&db, &leaf).expect("verdict"), Ok(()));
    }

    #[test]
    fn a_valid_attestation_of_the_credentials_kind_passes() {
        let (leaf, list) = fixture();
        let db = pinned_trust_db(&leaf, &list, true);
        let user = *leaf.credential.user_id.as_bytes();
        attest(&db, &user, 0, (&INSTANCE, &user, 0), &instance_key());
        assert_eq!(leaf_verdict(&db, &leaf).expect("verdict"), Ok(()));
        // An existing Bot account keeps working: a Bot-kind leaf attested as a Bot passes.
        let (mut bot, bot_list) = fixture();
        bot_leaf(&mut bot);
        let db = pinned_trust_db(&bot, &bot_list, true);
        attest(&db, &user, 1, (&INSTANCE, &user, 1), &instance_key());
        assert_eq!(leaf_verdict(&db, &bot).expect("verdict"), Ok(()));
    }

    #[test]
    fn a_human_whose_credential_claims_bot_kind_is_refused() {
        let (mut leaf, list) = fixture();
        bot_leaf(&mut leaf);
        let db = pinned_trust_db(&leaf, &list, true);
        let user = *leaf.credential.user_id.as_bytes();
        attest(&db, &user, 0, (&INSTANCE, &user, 0), &instance_key());
        assert_eq!(
            leaf_verdict(&db, &leaf).expect("verdict"),
            Err(E_CREDENTIAL)
        );
    }

    #[test]
    fn an_attestation_that_is_not_the_instances_statement_leaves_the_leaf_pending() {
        let (leaf, list) = fixture();
        let user = *leaf.credential.user_id.as_bytes();
        let other_key = ed25519_dalek::SigningKey::from_bytes(&[0x77; 32]);
        type Signed = ([u8; 16], [u8; 16], u8);
        let cases: [(&str, Signed, &ed25519_dalek::SigningKey); 4] = [
            ("another user", (INSTANCE, [0x99; 16], 0), &instance_key()),
            ("another instance", ([0x98; 16], user, 0), &instance_key()),
            (
                "another key (bad signature)",
                (INSTANCE, user, 0),
                &other_key,
            ),
            (
                "a signed kind that is not the stored kind",
                (INSTANCE, user, 1),
                &instance_key(),
            ),
        ];
        for (name, signed, key) in cases {
            let db = pinned_trust_db(&leaf, &list, true);
            attest(&db, &user, 0, (&signed.0, &signed.1, signed.2), key);
            assert_eq!(
                leaf_verdict(&db, &leaf).expect("verdict"),
                Err(E_DEVICE_LIST_STALE),
                "{name}"
            );
        }
    }

    /// Ruling AW: once seen, a user with no verifying attestation stays pending, whether or not
    /// the person verified the key (the round-3 fallback is gone).
    #[test]
    fn once_an_attestation_was_seen_a_missing_one_is_refused_even_under_a_verified_key() {
        let (leaf, list) = fixture();
        let db = pinned_trust_db(&leaf, &list, true); // the fixture's pin is person-verified
        schema::meta_put(&db, super::super::account_kind::ACCOUNT_KIND_SEEN, &[1]).expect("seen");
        assert_eq!(
            leaf_verdict(&db, &leaf).expect("verdict"),
            Err(E_DEVICE_LIST_STALE)
        );
    }

    /// The attestation states the account's kind, not a key's: after the user moves to another UMK,
    /// the same attestation still decides for the new key's leaves.
    #[test]
    fn the_attestation_applies_to_every_key_of_the_user() {
        let (mut leaf, _) = fixture();
        let user = *leaf.credential.user_id.as_bytes();
        let list = substitute_leaf_keys(&mut leaf, 0x91);
        let db = pinned_trust_db(&leaf, &list, true);
        attest(&db, &user, 0, (&INSTANCE, &user, 0), &instance_key());
        assert_eq!(leaf_verdict(&db, &leaf).expect("verdict"), Ok(()));
        leaf.credential.kind = Kind::Bot;
        leaf.credential.sig_ssk_dev = SskSigner::from_bytes(&[0x92; 32]).sign_device(
            &leaf.credential.device_id,
            &leaf.dsk_pub,
            Kind::Bot,
            leaf.credential.tier,
            leaf.credential.signer_tier,
        );
        assert_eq!(
            leaf_verdict(&db, &leaf).expect("verdict"),
            Err(E_CREDENTIAL)
        );
    }

    #[test]
    fn the_attestation_wire_shape_is_strict() {
        use super::super::account_kind::AccountKindAttestation;
        let good = AccountKindAttestation {
            key_id: [1; 16],
            kind: 1,
            signature: [2; 64],
        };
        assert_eq!(
            AccountKindAttestation::decode(&good.encode()).expect("decode"),
            good
        );
        let mut e = crate::cbor::Encoder::new();
        e.array(4).uint(1).bytes(&[1; 16]).uint(2).bytes(&[2; 64]);
        assert!(
            AccountKindAttestation::decode(&e.into_vec()).is_err(),
            "kind 2"
        );
        let mut e = crate::cbor::Encoder::new();
        e.array(4).uint(2).bytes(&[1; 16]).uint(0).bytes(&[2; 64]);
        assert!(
            AccountKindAttestation::decode(&e.into_vec()).is_err(),
            "version 2"
        );
        let mut trailing = good.encode();
        trailing.push(0);
        assert!(
            AccountKindAttestation::decode(&trailing).is_err(),
            "trailing byte"
        );
        assert!(
            AccountKindAttestation::decode(&[0x80]).is_err(),
            "empty array"
        );
    }
}
