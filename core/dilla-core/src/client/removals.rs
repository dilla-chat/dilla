//! Durable server-authoritative moderation removals.

use super::error::{E_CORE_INPUT, E_CORE_NO_IDENTITY, E_CORE_NOT_FOUND};
use super::fold::{self, FoldScope, FoldTrigger};
use super::unlinked::{self, Wait};
use super::{ClientCore, ClientError};
use crate::bot::{CodecError, RemovalProof};
use crate::envelope::EnvelopeType;
use crate::identity::{CredentialIdentity, DeviceList};
use crate::ids::{DeviceId, UserId};
use crate::mls::StorageError;
use ed25519_dalek::{Signature, VerifyingKey};
use rusqlite::{OptionalExtension, params};

/// The revision of a tombstone that no feed entry made. Nothing reads a tombstone's revision; the column wants one above 0.
pub(super) const NO_REVISION: i64 = i64::MAX;

type CachedActorList = (i64, Vec<u8>, Option<Vec<u8>>);

pub(super) struct TrustedActor {
    pub list: DeviceList,
    pub credential: CredentialIdentity,
}

pub(super) fn group_community(
    core: &ClientCore,
    group_id: &[u8; 16],
) -> Result<[u8; 16], ClientError> {
    let row: Option<(i64, i64, Option<Vec<u8>>, i64)> = core.read(|c| {
        c.query_row(
            "SELECT kind,state,community_id,pending_commit FROM app_groups WHERE group_id=?1",
            [group_id.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(Into::into)
    })?;
    let Some((kind, state, community, pending)) = row else {
        return Err(ClientError::new(E_CORE_NOT_FOUND, ""));
    };
    if kind != 0 {
        return Err(malformed("moderation removals require a text group"));
    }
    if state != 2 || pending != 0 {
        return Err(ClientError::new(
            super::error::E_CORE_STATE,
            "group is not active and settled",
        ));
    }
    community
        .as_deref()
        .and_then(|b| <[u8; 16]>::try_from(b).ok())
        .filter(|v| *v != [0; 16])
        .ok_or_else(|| malformed("group is not bound to a community"))
}

/// The reason of a deleted row whose removal this device could not check.
pub(super) const UNVERIFIED: &str = "E_REMOVAL_UNVERIFIED";
/// The reason of a deleted row that somebody else than its author removed, as this device checked.
pub(super) const BY_MODERATOR: &str = "E_REMOVED_BY_MODERATOR";

/// One signed entry from an authenticated server removal feed, of messages or of files. `accepted_at` is the server's
/// recorded acceptance time; the caller must obtain this entry from the bound server feed.
#[derive(Clone, PartialEq, Eq)]
pub struct RemovalFeedEntry {
    pub revision: u64,
    pub proof: Vec<u8>,
    pub signature: [u8; 64],
    pub accepted_at: u64,
}

/// Hand-written: the proof names people, a message and its files.
impl core::fmt::Debug for RemovalFeedEntry {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RemovalFeedEntry")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

/// What a signed removal says of its place, its signer and its time, whatever it removes.
pub(super) struct Claim {
    pub group: [u8; 16],
    pub community: [u8; 16],
    pub actor_user: UserId,
    pub actor_device: DeviceId,
    pub target_seq: u64,
    pub expires: u64,
}

/// A kind of signed removal, and the feed the instance serves it in: of messages ([`RemovalProof`]) or of files
/// (`crate::bot::FileRemovalProof`). Both feeds have the same faults and the same answers to them (protocol/10); what an
/// entry does is its own.
pub(super) trait FeedProof: Sized {
    /// The table of the last revision read, `(group_id, revision)`.
    const CURSOR: &'static str;
    /// The table of the entries read, with the columns of `app_removal_entries`.
    const ENTRIES: &'static str;
    /// The condition on a row `e` of [`Self::ENTRIES`] whose effect is still that of an entry nobody could check.
    const UNCHECKED: &'static str;

    fn decode(bytes: &[u8]) -> Result<Self, CodecError>;
    fn claim(&self) -> Claim;
    fn preimage(&self) -> Result<Vec<u8>, CodecError>;

    /// What the entry `revision` does when it is read.
    fn apply(
        &self,
        c: &rusqlite::Connection,
        group_id: &[u8; 16],
        revision: i64,
        verified: bool,
        own_user: &[u8; 16],
    ) -> Result<(), StorageError>;

    /// What the stored entry `revision`, which nobody could check, does once the signer's newest list settled it: `valid` it
    /// applies in full, and otherwise it hides nothing any more. An entry that is settled is no longer [`Self::UNCHECKED`].
    fn settle(
        &self,
        c: &rusqlite::Connection,
        group_id: &[u8; 16],
        revision: i64,
        valid: bool,
        own_user: &[u8; 16],
    ) -> Result<(), StorageError>;

    /// What the stored entry `revision` does when it is read again, as it stands there, and this device can check it now.
    fn verified_again(
        &self,
        c: &rusqlite::Connection,
        group_id: &[u8; 16],
        revision: i64,
    ) -> Result<(), StorageError>;
}

impl FeedProof for RemovalProof {
    const CURSOR: &'static str = "app_removal_cursor";
    const ENTRIES: &'static str = "app_removal_entries";
    const UNCHECKED: &'static str = "EXISTS(SELECT 1 FROM app_removal_unverified u WHERE u.group_id=e.group_id AND u.seq=e.seq) \
         AND NOT EXISTS(SELECT 1 FROM app_removal_refused r WHERE r.group_id=e.group_id AND r.revision=e.revision)";

    fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        RemovalProof::decode(bytes)
    }

    fn claim(&self) -> Claim {
        Claim {
            group: *self.group_id.as_bytes(),
            community: *self.community_id.as_bytes(),
            actor_user: self.actor_user,
            actor_device: self.actor_device,
            target_seq: self.target_seq,
            expires: self.expires,
        }
    }

    fn preimage(&self) -> Result<Vec<u8>, CodecError> {
        self.signature_preimage()
    }

    fn apply(
        &self,
        c: &rusqlite::Connection,
        group_id: &[u8; 16],
        revision: i64,
        verified: bool,
        own_user: &[u8; 16],
    ) -> Result<(), StorageError> {
        if verified {
            mark_matching_manual_evidence(c, group_id, self)?;
        }
        let signer = verified.then(|| self.actor_user.as_bytes());
        apply_removal(c, group_id, self.target_seq, revision, signer, own_user)
    }

    fn settle(
        &self,
        c: &rusqlite::Connection,
        group_id: &[u8; 16],
        revision: i64,
        valid: bool,
        own_user: &[u8; 16],
    ) -> Result<(), StorageError> {
        if valid {
            return self.apply(c, group_id, revision, true, own_user);
        }
        c.execute(
            "INSERT OR IGNORE INTO app_removal_refused(group_id,revision) VALUES(?1,?2)",
            params![group_id.as_slice(), revision],
        )?;
        // Another entry that hides the same message goes on hiding it.
        let hidden: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM app_removal_entries e INDEXED BY app_removal_entries_by_target \
             WHERE e.group_id=?1 AND e.seq=?2 \
             AND NOT EXISTS(SELECT 1 FROM app_removal_refused r WHERE r.group_id=e.group_id AND r.revision=e.revision))",
            params![group_id.as_slice(), self.target_seq as i64],
            |r| r.get(0),
        )?;
        if hidden {
            return Ok(());
        }
        come_back(c, group_id, self.target_seq)
    }

    fn verified_again(
        &self,
        c: &rusqlite::Connection,
        group_id: &[u8; 16],
        _revision: i64,
    ) -> Result<(), StorageError> {
        mark_matching_manual_evidence(c, group_id, self)
    }
}

fn malformed(why: &str) -> ClientError {
    ClientError::new(E_CORE_INPUT, why)
}

pub(super) fn trusted_actor(core: &ClientCore, user: &UserId) -> Result<TrustedActor, ClientError> {
    let candidates: Vec<CachedActorList> = core.read(|c| {
        let mut stmt = c.prepare(
            "SELECT version,list,credential FROM app_device_lists WHERE user_id=?1 \
             UNION ALL SELECT version,list,credential FROM app_removal_actor_lists WHERE user_id=?1",
        )?;
        let rows = stmt.query_map([user.as_bytes().as_slice()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    })?;
    let pin: Option<[u8; 32]> = core.read(|c| {
        c.query_row(
            "SELECT umk_pub FROM app_trust_pins WHERE user_id=?1",
            [user.as_bytes().as_slice()],
            |r| r.get(0),
        )
        .optional()
        .map_err(Into::into)
    })?;
    let pin = pin.ok_or_else(|| malformed("moderator has no pinned user key"))?;
    let mut trusted: Option<TrustedActor> = None;
    for (version, bytes, credential_bytes) in candidates {
        let Some(credential_bytes) = credential_bytes else {
            continue;
        };
        let Ok(list) = DeviceList::decode(&bytes) else {
            continue;
        };
        let Ok(credential) = CredentialIdentity::decode(&credential_bytes) else {
            continue;
        };
        let Ok(version_u64) = u64::try_from(version) else {
            continue;
        };
        let Some(dsk) = list
            .lookup(&credential.device_id)
            .map(|entry| entry.dsk_pub)
        else {
            continue;
        };
        if list.unsigned.user_id != *user
            || list.unsigned.version != version_u64
            || credential.user_id != *user
            || credential.umk_pub != pin
        {
            continue;
        }
        // The device-list signature is checked with the SSK from the UMK-anchored credential.
        if list.verify(&credential.ssk_pub).is_err() || credential.verify_signatures(&dsk).is_err()
        {
            continue;
        }
        if let Some(prior) = trusted.as_ref() {
            if list.unsigned.version == prior.list.unsigned.version
                && list.encode() != prior.list.encode()
            {
                return Err(malformed("conflicting trusted moderator device lists"));
            }
            if list.unsigned.version <= prior.list.unsigned.version {
                continue;
            }
        }
        trusted = Some(TrustedActor { list, credential });
    }
    trusted.ok_or_else(|| malformed("moderator has no UMK-anchored signed device list"))
}

fn decode_proof<P: FeedProof>(entry: &RemovalFeedEntry) -> Result<P, ClientError> {
    P::decode(&entry.proof).map_err(|_| malformed("removal proof is malformed"))
}

/// The claim of `entry`'s proof, when it is for this group and community and was accepted inside its window. Says nothing
/// about the signature.
pub(super) fn claim_here<P: FeedProof>(
    group_id: &[u8; 16],
    community: &[u8; 16],
    entry: &RemovalFeedEntry,
) -> Result<(P, Claim), ClientError> {
    let proof: P = decode_proof(entry)?;
    let claim = proof.claim();
    if claim.group != *group_id
        || claim.community != *community
        || entry.accepted_at == 0
        || entry.accepted_at > i64::MAX as u64
        || entry.accepted_at >= claim.expires
        || claim.expires - entry.accepted_at > super::moderation::REMOVAL_WINDOW_SECS
    {
        return Err(malformed(
            "removal proof context or acceptance time is invalid",
        ));
    }
    Ok((proof, claim))
}

/// Who signed `entry` of `group_id`'s feed, by its own word: whose device list to read before it is judged.
pub(super) fn claimed_actor<P: FeedProof>(
    core: &ClientCore,
    group_id: &[u8; 16],
    entry: &RemovalFeedEntry,
) -> Result<UserId, ClientError> {
    let community = group_community(core, group_id)?;
    Ok(claim_here::<P>(group_id, &community, entry)?.1.actor_user)
}

pub(super) fn verify_entry_with_list<P: FeedProof>(
    group_id: &[u8; 16],
    community: &[u8; 16],
    entry: &RemovalFeedEntry,
    list: &DeviceList,
) -> Result<(), ClientError> {
    let (proof, claim) = claim_here::<P>(group_id, community, entry)?;
    if claim.actor_user != list.unsigned.user_id {
        return Err(malformed("the device list is another user's"));
    }
    let device = list
        .lookup(&claim.actor_device)
        .ok_or_else(|| malformed("moderator device is not listed"))?;
    if device.added_at > entry.accepted_at
        || device.revoked_at.is_some_and(|t| entry.accepted_at >= t)
    {
        return Err(malformed("moderator device was not valid at acceptance"));
    }
    let key = VerifyingKey::from_bytes(&device.dsk_pub)
        .map_err(|_| malformed("moderator signing key is invalid"))?;
    let signature = Signature::from_bytes(&entry.signature);
    key.verify_strict(
        &proof
            .preimage()
            .map_err(|_| malformed("removal proof is invalid"))?,
        &signature,
    )
    .map_err(|_| malformed("removal proof signature is invalid"))
}

/// Whether this device can check who made the removal of `entry`, and it holds. `Ok(false)` is any reason the proof or its
/// signer fails: no trust anchor for the moderator, a device the list does not vouch for at that time, a signature that
/// does not verify, a proof for another place or time. A store that cannot be read is an error, never a verdict.
fn verdict<P: FeedProof>(
    core: &ClientCore,
    group_id: &[u8; 16],
    community: &[u8; 16],
    entry: &RemovalFeedEntry,
    proof: &P,
) -> Result<bool, ClientError> {
    let checked = trusted_actor(core, &proof.claim().actor_user)
        .and_then(|actor| verify_entry_with_list::<P>(group_id, community, entry, &actor.list));
    match checked {
        Ok(()) => Ok(true),
        Err(e) if e.code == E_CORE_INPUT => Ok(false),
        Err(e) => Err(e),
    }
}

/// What the feed itself states about an entry: a proof that decodes, and a positive revision, target and acceptance time
/// that fit the store.
fn shape<P: FeedProof>(entry: &RemovalFeedEntry) -> Result<P, ClientError> {
    let proof: P = decode_proof(entry)?;
    for value in [entry.revision, proof.claim().target_seq, entry.accepted_at] {
        if value == 0 || value > i64::MAX as u64 {
            return Err(malformed(
                "removal revision, target sequence and time must be positive signed integers",
            ));
        }
    }
    Ok(proof)
}

/// [`ClientCore::removal_verifies`] and [`ClientCore::file_removal_verifies`].
pub(super) fn verifies<P: FeedProof>(
    core: &ClientCore,
    group_id: &[u8; 16],
    entry: &RemovalFeedEntry,
) -> Result<bool, ClientError> {
    let community = group_community(core, group_id)?;
    verdict(core, group_id, &community, entry, &shape::<P>(entry)?)
}

/// What the signer's newest list says of a stored entry that could not be checked.
enum Settled {
    /// This device can check it now, and it holds.
    Valid,
    /// The device it names did not sign it.
    Invalid,
    /// The list does not say.
    Open,
}

/// Judges `entry` by `list`, the newest one of the person it names. Only a signature that the listed key did not make refuses
/// it. Nothing else proves that the person did not remove the message, and a rightful removal must not be undone for
/// somebody who was away:
/// - a device revoked by then, or added later: the times in a list are written unchecked;
/// - a device the list does not name: a newer list can drop one instead of revoking it, and older lists are not kept;
/// - a proof for another place or time that the device did sign.
fn settled<P: FeedProof>(
    group_id: &[u8; 16],
    community: &[u8; 16],
    entry: &RemovalFeedEntry,
    list: &DeviceList,
) -> Result<Settled, ClientError> {
    if verify_entry_with_list::<P>(group_id, community, entry, list).is_ok() {
        return Ok(Settled::Valid);
    }
    let proof: P = decode_proof(entry)?;
    let Some(device) = list.lookup(&proof.claim().actor_device) else {
        return Ok(Settled::Open);
    };
    let Ok(key) = VerifyingKey::from_bytes(&device.dsk_pub) else {
        return Ok(Settled::Open);
    };
    let preimage = proof
        .preimage()
        .map_err(|_| malformed("removal proof is invalid"))?;
    let signature = Signature::from_bytes(&entry.signature);
    Ok(match key.verify_strict(&preimage, &signature) {
        Ok(()) => Settled::Open,
        Err(_) => Settled::Invalid,
    })
}

/// The newest list of `user` that this device holds, if it can anchor it. `None` also when it holds a newer one that it
/// cannot, or when another key of theirs waits to be verified: the list of the known one settles nothing then.
fn newest_list(core: &ClientCore, user: &UserId) -> Result<Option<DeviceList>, ClientError> {
    let another_key: bool = core.read(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM app_trust_pins WHERE user_id=?1 AND changed_umk IS NOT NULL)",
            [user.as_bytes().as_slice()],
            |r| r.get(0),
        )?)
    })?;
    if another_key {
        return Ok(None);
    }
    let list = match trusted_actor(core, user) {
        Ok(actor) => actor.list,
        Err(e) if e.code == E_CORE_INPUT => return Ok(None),
        Err(e) => return Err(e),
    };
    let newest: Option<i64> = core.read(|c| {
        Ok(c.query_row(
            "SELECT MAX(version) FROM (SELECT version FROM app_device_lists WHERE user_id=?1 \
             UNION ALL SELECT version FROM app_removal_actor_lists WHERE user_id=?1)",
            [user.as_bytes().as_slice()],
            |r| r.get(0),
        )?)
    })?;
    let newest = newest.and_then(|v| u64::try_from(v).ok());
    Ok(newest
        .is_some_and(|v| list.unsigned.version >= v)
        .then_some(list))
}

/// Entries judged and applied in one call and unit by [`recheck`]: whatever else needs the core waits no longer than that.
const RECHECK_PAGE: u32 = 256;

/// How a second look at one page of a feed ended ([`ClientCore::recheck_removals`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rechecked {
    /// How many entries it settled.
    pub settled: u64,
    /// The revision to go on after; `None` when there are no more.
    pub next: Option<u64>,
}

/// Judges one page of the stored entries of `actor` in one feed that could not be checked
/// ([`ClientCore::recheck_removals`]).
pub(super) fn recheck<P: FeedProof>(
    core: &mut ClientCore,
    group_id: &[u8; 16],
    actor: &[u8; 16],
    after: u64,
    upto: u64,
) -> Result<Rechecked, ClientError> {
    let community = group_community(core, group_id)?;
    let actor = UserId::from_bytes(*actor);
    let own = core.own()?;
    let Some(list) = newest_list(core, &actor)? else {
        return Ok(Rechecked {
            settled: 0,
            next: None,
        });
    };
    let page = unverified::<P>(core, group_id, after, RECHECK_PAGE)?;
    let whole = page.len() == RECHECK_PAGE as usize;
    let last = page.last().map(|e| e.revision);
    let mut judged = Vec::new();
    for entry in page.iter().filter(|e| e.revision <= upto) {
        let proof: P = decode_proof(entry)?;
        if proof.claim().actor_user != actor {
            continue;
        }
        match settled::<P>(group_id, &community, entry, &list)? {
            Settled::Valid => judged.push((entry.revision, proof, true)),
            Settled::Invalid => judged.push((entry.revision, proof, false)),
            Settled::Open => {}
        }
    }
    if !judged.is_empty() {
        core.write(|_, u| {
            Ok(u.with_conn(|c| {
                for (revision, proof, valid) in &judged {
                    proof.settle(c, group_id, *revision as i64, *valid, &own.user_id)?;
                }
                Ok(())
            })?)
        })?;
    }
    Ok(Rechecked {
        settled: judged.len() as u64,
        next: last.filter(|last| whole && *last < upto),
    })
}

impl ClientCore {
    /// Looks again at one page of the stored removals of messages in `group` that `actor` is said to have signed and that
    /// this device could not check: those after revision `after` and up to `upto`, by the newest list of theirs it holds. One
    /// that proves valid becomes an ordinary removal, one that proves invalid stops hiding what it names, and one that still
    /// cannot be checked stays as it is.
    ///
    /// Only after the instance answered a request for `actor`'s newest list that was sent once the entry `upto` was read, and
    /// the list was taken in (`device_list_ingest`, [`Self::refresh_removal_actor_history`]). The core cannot tell that a
    /// newer list was asked for and not answered, and a device revoked as stolen could still remove with the older one.
    pub fn recheck_removals(
        &mut self,
        group: &[u8; 16],
        actor: &[u8; 16],
        after: u64,
        upto: u64,
    ) -> Result<Rechecked, ClientError> {
        recheck::<RemovalProof>(self, group, actor, after, upto)
    }

    /// The stored removals of messages after `after`, in feed order and at most `limit`, that this device could not check
    /// and that still hide something: those whose signers' lists [`Self::recheck_removals`] wants.
    pub fn unverified_removals(
        &self,
        group: &[u8; 16],
        after: u64,
        limit: u32,
    ) -> Result<Vec<RemovalFeedEntry>, ClientError> {
        unverified::<RemovalProof>(self, group, after, limit)
    }

    /// Whether the message `msg_id`, which somebody says is at `seq`, was removed, by its author or by a moderator, as far as
    /// this device knows. One that was removed before this device stored it has no row with its id: then a deleted row
    /// without an id at `seq`, or a removal of `seq`, tells. A row that names another message says nothing of this one.
    pub fn was_removed(
        &self,
        group: &[u8; 16],
        seq: u64,
        msg_id: &[u8; 16],
    ) -> Result<bool, ClientError> {
        self.own()?;
        self.read(|c| {
            let row: Option<(Option<[u8; 16]>, i64)> = c
                .query_row(
                    "SELECT msg_id,status FROM app_messages WHERE group_id=?1 AND seq=?2",
                    params![group.as_slice(), seq as i64],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match row {
                Some((Some(here), _)) if here != *msg_id => Ok(false),
                Some((_, 2)) => Ok(true),
                _ => is_tombstoned(c, group, seq),
            }
        })
    }
}

/// The stored entries after `after`, in feed order and at most `limit`, that still have the effect of an entry this device
/// could not check: those to look at again once the signer's newest list was read.
pub(super) fn unverified<P: FeedProof>(
    core: &ClientCore,
    group_id: &[u8; 16],
    after: u64,
    limit: u32,
) -> Result<Vec<RemovalFeedEntry>, ClientError> {
    let after = i64::try_from(after).unwrap_or(i64::MAX);
    core.read(|c| {
        let mut entries = c.prepare(&format!(
            "SELECT e.revision,e.proof,e.signature,e.accepted_at FROM {} e \
             WHERE e.group_id=?1 AND e.revision>?2 AND {} ORDER BY e.revision LIMIT ?3",
            P::ENTRIES,
            P::UNCHECKED
        ))?;
        let rows = entries.query_map(params![group_id.as_slice(), after, limit], |r| {
            Ok(RemovalFeedEntry {
                revision: r.get::<_, i64>(0)? as u64,
                proof: r.get(1)?,
                signature: r.get(2)?,
                accepted_at: r.get::<_, i64>(3)? as u64,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    })
}

/// The last revision of the feed that this device read, 0 before the first.
pub(super) fn cursor<P: FeedProof>(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
) -> Result<i64, StorageError> {
    Ok(c.query_row(
        &format!("SELECT revision FROM {} WHERE group_id=?1", P::CURSOR),
        [group_id.as_slice()],
        |r| r.get(0),
    )
    .optional()?
    .unwrap_or(0))
}

/// Applies `entries` in feed order (protocol/10). The feed's own shape fails closed: an entry that does not decode, a
/// revision that is not the next one or a value out of range stores nothing of the page. An entry whose signer this
/// device cannot check only hides what it names, and the cursor passes it. Without `judge` no signer is checked.
pub(super) fn ingest<P: FeedProof>(
    core: &mut ClientCore,
    group_id: &[u8; 16],
    entries: &[RemovalFeedEntry],
    judge: bool,
) -> Result<u64, ClientError> {
    let own = core.own()?;
    if group_id == &[0; 16] {
        return Err(malformed("group id must be nonzero"));
    }
    let community = group_community(core, group_id)?;
    // Judge every entry before the transaction mutates the cursor or the tombstones.
    let mut judged = Vec::with_capacity(entries.len());
    for entry in entries {
        let proof: P = shape(entry)?;
        let verified = judge && verdict(core, group_id, &community, entry, &proof)?;
        judged.push((entry, proof, verified));
    }
    core.write(|_, u| {
        Ok(u.with_conn(|c| {
            let mut cursor = cursor::<P>(c, group_id)?;
            for (entry, proof, verified) in &judged {
                let rev = entry.revision as i64;
                let target = proof.claim().target_seq as i64;
                if rev <= cursor {
                    let prior: Option<(i64, Vec<u8>, Vec<u8>, i64)> = c.query_row(
                        &format!("SELECT seq,proof,signature,accepted_at FROM {} WHERE group_id=?1 AND revision=?2", P::ENTRIES),
                        params![group_id.as_slice(), rev], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    ).optional()?;
                    if prior.as_ref().is_none_or(|(seq, proof, sig, accepted)| {
                        *seq != target || proof.as_slice() != entry.proof || sig.as_slice() != entry.signature || *accepted != entry.accepted_at as i64
                    }) {
                        return Err(StorageError::Codec("removal feed replay does not match stored revision".into()));
                    }
                    if *verified {
                        proof.verified_again(c, group_id, rev)?;
                    }
                    continue;
                }
                if rev != cursor + 1 {
                    return Err(StorageError::Codec("removal feed revision gap".into()));
                }
                c.execute(&format!("INSERT INTO {}(group_id,revision,seq,proof,signature,accepted_at) VALUES(?1,?2,?3,?4,?5,?6)", P::ENTRIES),
                    params![group_id.as_slice(), rev, target, entry.proof, entry.signature.as_slice(), entry.accepted_at as i64])?;
                proof.apply(c, group_id, rev, *verified, &own.user_id)?;
                cursor = rev;
                c.execute(&format!("INSERT INTO {}(group_id,revision) VALUES(?1,?2) ON CONFLICT(group_id) DO UPDATE SET revision=excluded.revision", P::CURSOR),
                    params![group_id.as_slice(), cursor])?;
            }
            Ok(cursor as u64)
        })?)
    }).map_err(|e| {
        if e.code == super::error::E_CORE_STORAGE {
            let msg = e.detail.as_str();
            if msg.contains("revision gap") || msg.contains("replay") {
                return malformed(msg);
            }
        }
        e
    })
}

/// Applies the feed's entry `revision` for the message at `seq`, with its `signer` when this device checked them. A later
/// revision may repeat a target: the first tombstone stays the authoritative one, and an entry that cannot be checked has
/// nothing to add to it. A verified one always deletes: the message may only be hidden, and the instance's own word on it
/// left other members' edits.
fn apply_removal(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    revision: i64,
    signer: Option<&[u8; 16]>,
    own_user: &[u8; 16],
) -> Result<(), StorageError> {
    let first = c.execute(
        "INSERT OR IGNORE INTO app_removal_tombstones(group_id,seq,revision) VALUES(?1,?2,?3)",
        params![group_id.as_slice(), seq as i64, revision],
    )? > 0;
    let Some(signer) = signer else {
        return if first {
            hide(c, group_id, seq, revision)
        } else {
            Ok(())
        };
    };
    // Of two signers one is not the author, whoever that is.
    c.execute(
        "UPDATE app_removal_tombstones SET verified=1,signer=CASE WHEN verified=0 OR signer=?3 THEN ?3 END \
         WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64, signer.as_slice()],
    )?;
    forget_unverified(c, group_id, seq)?;
    delete_checked(c, group_id, seq, own_user, Edits::Anyones)?;
    Ok(())
}

/// Whose edits of a message a checked deletion of it takes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edits {
    /// Of anyone who sent one: a verified removal.
    Anyones,
    /// Of its author: the instance's own word (`message.deleted`, a deleted row).
    Authors,
}

/// Where a deletion this device can check applies to the row at `seq`: a verified removal, the instance's
/// `message.deleted` or deleted row, or the arrival of a message that was removed before. The author's own delete comes
/// through the fold, and both end in [`wipe`]. No text of the message or of its edits is left, shown or set aside, and
/// this device deletes the files of its own message. Answers whether the row still held anything, `None` without a row.
pub(super) fn delete_checked(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    own_user: &[u8; 16],
    edits: Edits,
) -> Result<Option<bool>, StorageError> {
    let at = params![group_id.as_slice(), seq as i64];
    // Everyone's edits were set aside with a hidden message, so everyone's go with it.
    let edits = if is_only_hidden(c, group_id, seq)? {
        Edits::Anyones
    } else {
        edits
    };
    release_held(c, group_id, seq)?;
    // Before the row is blanked: it names the files.
    fold::record_own_purge(c, group_id, seq, own_user)?;
    drop_waiting(c, group_id, seq)?;
    let Some(before) = stored_target(c, group_id, seq)? else {
        return Ok(None);
    };
    let held = before.status != 2;
    // The deletions travel in the archive (ruling R55): a row that held anything is archived again.
    c.execute(
        "UPDATE app_messages SET archived=0 WHERE group_id=?1 AND seq=?2 AND status<>2",
        at,
    )?;
    wipe(c, group_id, seq)?;
    // Read again: a message that waited for its sender's list has its id only now.
    let row = stored_target(c, group_id, seq)?.unwrap_or(before);
    if let Some(id) = row.message(c, group_id, seq)? {
        let author = (edits == Edits::Authors).then_some(row.sender).flatten();
        c.execute(
            "UPDATE app_messages SET status=2,body='',envelope=NULL,reason='',archived=CASE WHEN status=2 THEN archived ELSE 0 END \
             WHERE group_id=?1 AND reply_to=?2 AND type=1 AND (?3 IS NULL OR sender_user=?3) AND (?4 IS NULL OR seq>?4)",
            params![
                group_id.as_slice(),
                id.as_slice(),
                author.as_ref().map(<[u8; 16]>::as_slice),
                author.map(|_| seq as i64)
            ],
        )?;
        drop_held_edits(c, group_id, &id, author.as_ref(), i64::MIN, 0)?;
    }
    row.refold(c, group_id)?;
    super::search::index_fold(c, group_id, seq)?;
    Ok(Some(held))
}

/// The instance's `message.deleted` for `seq`: [`delete_checked`] of the row. Unless that row is a live one, which nothing
/// replaces, the seq is remembered: neither a copy from the archive or from another member, nor a live row that comes late,
/// brings the message back. Answers whether a row held anything.
///
/// Accepted: an instance that is restored from a backup can use the seq again, and this device then hides that message.
pub(super) fn instance_deleted(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    own_user: &[u8; 16],
) -> Result<bool, StorageError> {
    let held = delete_checked(c, group_id, seq, own_user, Edits::Authors)?;
    let at = params![group_id.as_slice(), seq as i64];
    let live: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM app_messages WHERE group_id=?1 AND seq=?2 AND provenance=0)",
        at,
        |r| r.get(0),
    )?;
    if !live {
        forget_unverified(c, group_id, seq)?;
        // A removal this device checked stays one: who signed it is still known.
        c.execute(
            "INSERT INTO app_removal_tombstones(group_id,seq,revision) VALUES(?1,?2,?3) \
             ON CONFLICT(group_id,seq) DO UPDATE SET revision=excluded.revision",
            params![group_id.as_slice(), seq as i64, NO_REVISION],
        )?;
    }
    Ok(held == Some(true))
}

/// Drops the copy of the deleted message at `seq` that waits for its sender's attested kind: it holds the decrypted
/// entry, and there may be no row at `seq` for [`wipe`] to go by.
pub(super) fn drop_waiting(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<(), StorageError> {
    unlinked::end_wait(c, Wait::Kind, group_id, seq)
}

/// The one place that wipes a deleted message: the row at `seq` becomes a deleted one, and no text of it or of its
/// author's edits of it is left, in the rows, set aside or waiting for the sender's list.
pub(super) fn wipe(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_messages SET status=2,body='',envelope=NULL,reason='',edit_body=NULL,edit_seq=0 WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
    )?;
    unlinked::end_wait(c, Wait::List, group_id, seq)?;
    if let Some(row) = stored_target(c, group_id, seq)?
        && let Some(id) = row.message(c, group_id, seq)?
        && let Some(author) = row.sender
    {
        c.execute(
            fold::BLANK_EDITS,
            params![
                group_id.as_slice(),
                id.as_slice(),
                author.as_slice(),
                seq as i64
            ],
        )?;
    }
    drop_held(c, group_id, seq)
}

/// Drops what is set aside of the row at `seq`: its own text, also where it stands as an edit's text on the message it
/// edits, and its author's edits.
pub(super) fn drop_held(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<(), StorageError> {
    let at = params![group_id.as_slice(), seq as i64];
    if let Some(row) = stored_target(c, group_id, seq)?
        && let Some(id) = row.message(c, group_id, seq)?
        && let Some(author) = row.sender
    {
        drop_held_edits(c, group_id, &id, Some(&author), seq as i64, 0)?;
    }
    c.execute(
        "DELETE FROM app_removal_held WHERE group_id=?1 AND ?2 IN (target,seq)",
        at,
    )?;
    c.execute(
        "UPDATE app_removal_held SET edit_body=NULL,edit_seq=0 WHERE group_id=?1 AND edit_seq=?2",
        at,
    )?;
    Ok(())
}

/// Drops what is set aside of the edits of `target`: those of `author` (of anyone, without one) after `after` whose
/// provenance is `rank` or a less trusted one.
pub(super) fn drop_held_edits(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    target: &[u8; 16],
    author: Option<&[u8; 16]>,
    after: i64,
    rank: i64,
) -> Result<(), StorageError> {
    c.execute(
        "DELETE FROM app_removal_held WHERE group_id=?1 AND seq IN (SELECT e.seq FROM app_messages e \
         INDEXED BY app_messages_by_reply WHERE e.group_id=?1 AND e.reply_to=?2 AND e.type=1 \
         AND (?3 IS NULL OR e.sender_user=?3) AND e.seq>?4 AND e.provenance>=?5)",
        params![
            group_id.as_slice(),
            target.as_slice(),
            author.map(|a| a.as_slice()),
            after,
            rank
        ],
    )?;
    Ok(())
}

/// The row at a seq, as a deletion of it reads it.
struct StoredTarget {
    status: i64,
    kind: Option<i64>,
    id: Option<[u8; 16]>,
    reply_to: Option<[u8; 16]>,
    sender: Option<[u8; 16]>,
}

fn stored_target(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<Option<StoredTarget>, StorageError> {
    Ok(c.query_row(
        "SELECT status,type,msg_id,reply_to,sender_user FROM app_messages WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
        |r| {
            Ok(StoredTarget {
                status: r.get(0)?,
                kind: r.get(1)?,
                id: r.get(2)?,
                reply_to: r.get(3)?,
                sender: r.get(4)?,
            })
        },
    )
    .optional()?)
}

impl StoredTarget {
    /// The id its edits name, when this row at `seq` is the message they edit: a repeat of a message leaves the
    /// original's edits alone.
    fn message(
        &self,
        c: &rusqlite::Connection,
        group_id: &[u8; 16],
        seq: u64,
    ) -> Result<Option<[u8; 16]>, StorageError> {
        let Some(id) = self.id.filter(|_| self.kind == Some(0)) else {
            return Ok(None);
        };
        Ok(fold::resolve(c, group_id, &id)?
            .filter(|t| t.seq == seq)
            .map(|_| id))
    }

    fn refold(&self, c: &rusqlite::Connection, group_id: &[u8; 16]) -> Result<(), StorageError> {
        super::messages::refold_shape(c, group_id, (self.kind, self.id, self.reply_to))
    }
}

/// A removal whose signer this device cannot check: nobody sees or finds the message, and that is all. What the store
/// held of it (the row, its edits, a Bot's undelivered copies) moves aside to `app_removal_held`, so every reader meets a
/// removed message and nothing is wiped; no file is deleted, and the archive hears of no deletion.
fn hide(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    revision: i64,
) -> Result<(), StorageError> {
    c.execute(
        "INSERT INTO app_removal_unverified(group_id,seq,revision) VALUES(?1,?2,?3)",
        params![group_id.as_slice(), seq as i64, revision],
    )?;
    set_aside(c, group_id, seq)
}

/// A row that takes something away or puts something else in its place: an edit, a delete, a taken back reaction, an
/// unpin. Without it the old text, the message, the reaction or the pin would be back, so an unverified removal, which
/// may only hide, leaves such a row and its effect as they are.
fn stays(kind: Option<i64>) -> bool {
    matches!(kind, Some(1 | 2 | 4 | 6))
}

/// Moves what the rows hold of the message at `seq`, and of its edits, to `app_removal_held`. A row that [`stays`] keeps
/// what it holds.
fn set_aside(c: &rusqlite::Connection, group_id: &[u8; 16], seq: u64) -> Result<(), StorageError> {
    let row = stored_target(c, group_id, seq)?;
    if row.as_ref().is_some_and(|row| stays(row.kind)) {
        // It may have been hidden while it waited, before its kind was known.
        c.execute(
            "DELETE FROM app_removal_held WHERE group_id=?1 AND seq=?2 AND target=?2",
            params![group_id.as_slice(), seq as i64],
        )?;
        return Ok(());
    }
    let mut seqs = vec![seq as i64];
    if let Some(row) = row
        && let Some(id) = row.message(c, group_id, seq)?
    {
        let mut edits = c.prepare_cached(
            "SELECT seq FROM app_messages INDEXED BY app_messages_by_reply WHERE group_id=?1 AND reply_to=?2 AND type=1 AND status<>2",
        )?;
        let edits = edits.query_map(params![group_id.as_slice(), id.as_slice()], |r| r.get(0))?;
        seqs.extend(edits.collect::<Result<Vec<i64>, _>>()?);
    }
    for row in seqs {
        set_row_aside(c, group_id, row, seq)?;
    }
    if let Some(row) = stored_target(c, group_id, seq)? {
        row.refold(c, group_id)?;
    }
    super::search::index_fold(c, group_id, seq)
}

/// Moves what the row at `row` holds, the message at `target` or an edit of it, to `app_removal_held`. An edit that
/// comes after its message was hidden is set aside by the fold with this.
pub(super) fn set_row_aside(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    row: i64,
    target: u64,
) -> Result<(), StorageError> {
    // What the row holds now replaces what was set aside of it before: the message, of a row that waited for its list.
    c.execute(
            "INSERT OR REPLACE INTO app_removal_held(group_id,seq,target,status,reason,body,edit_body,edit_seq,envelope,archived) \
             SELECT m.group_id,m.seq,?3,m.status,m.reason,m.body,m.edit_body,m.edit_seq,m.envelope,m.archived \
             FROM app_messages m WHERE m.group_id=?1 AND m.seq=?2 AND m.status<>2",
            params![group_id.as_slice(), row, target as i64],
        )?;
    // Archived, so that the archive hears nothing of it.
    c.execute(
            "UPDATE app_messages SET status=2,body='',edit_body=NULL,edit_seq=0,envelope=NULL,reason='',archived=1 \
             WHERE group_id=?1 AND seq=?2 AND status<>2",
            params![group_id.as_slice(), row],
        )?;
    Ok(())
}

/// For a row that was just stored and folded at `seq`: a removal the feed named before it came applies now.
pub(super) fn arrived(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    own_user: &[u8; 16],
) -> Result<(), StorageError> {
    if is_unverified(c, group_id, seq)? {
        set_aside(c, group_id, seq)?;
    } else if is_tombstoned(c, group_id, seq)? {
        delete_checked(c, group_id, seq, own_user, Edits::Anyones)?;
    }
    Ok(())
}

/// Puts back what [`set_aside`] moved for the message at `seq`: only [`delete_checked`], which wipes it in the same unit,
/// [`forget_unverified`] and [`come_back`] may.
fn release_held(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<(), StorageError> {
    let at = params![group_id.as_slice(), seq as i64];
    c.execute(
        "UPDATE app_messages SET (status,reason,body,edit_body,edit_seq,envelope,archived)= \
         (SELECT h.status,h.reason,h.body,h.edit_body,h.edit_seq,h.envelope,h.archived FROM app_removal_held h \
          WHERE h.group_id=app_messages.group_id AND h.seq=app_messages.seq) \
         WHERE group_id=?1 AND seq IN (SELECT h.seq FROM app_removal_held h WHERE h.group_id=?1 AND ?2 IN (h.target,h.seq))",
        at,
    )?;
    c.execute(
        "DELETE FROM app_removal_held WHERE group_id=?1 AND ?2 IN (target,seq)",
        at,
    )?;
    Ok(())
}

/// The entries that hid the message at `seq` all proved invalid: it is as if there had been none, with the edits that came
/// meanwhile. A message that was deleted for good since stays deleted, and nothing happens where a removal that this
/// device checked stands. What a Bot had not yet delivered of it stays withdrawn.
fn come_back(c: &rusqlite::Connection, group_id: &[u8; 16], seq: u64) -> Result<(), StorageError> {
    if !forget_unverified(c, group_id, seq)? {
        return Ok(());
    }
    c.execute(
        "DELETE FROM app_removal_tombstones WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
    )?;
    if let Some(row) = stored_target(c, group_id, seq)? {
        row.refold(c, group_id)?;
    }
    Ok(())
}

/// Ends the unverified removal of `seq`, for a deletion that counts and wipes the message in the same unit: a verified
/// removal, or the author's own delete ([`authors_delete`]); or for [`come_back`]. Answers whether there was one.
fn forget_unverified(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    release_held(c, group_id, seq)?;
    Ok(c.execute(
        "DELETE FROM app_removal_unverified WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
    )? > 0)
}

/// The author's own delete, which the fold found and which counts, ends the unverified removal of `seq`. Answers whether
/// there was one; the fold then wipes the message.
pub(super) fn authors_delete(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    if !is_unverified(c, group_id, seq)? {
        return Ok(false);
    }
    // The edits go with the message, whoever sent them: another member's would come back into its row, with its text.
    c.execute(
        "DELETE FROM app_removal_held WHERE group_id=?1 AND target=?2 AND seq<>?2",
        params![group_id.as_slice(), seq as i64],
    )?;
    forget_unverified(c, group_id, seq)?;
    // A message whose sender's device was refused is no target of the fold, which would leave it as an unreadable one.
    if stored_target(c, group_id, seq)?.is_some_and(|row| row.status == 1) {
        wipe(c, group_id, seq)?;
    }
    Ok(true)
}

/// At open: a delete that the author sent of a message which an unverified removal hides, and that an older client only
/// stored, is folded again. The fold decides whether it counts, and deletes the message as it does when the delete comes.
/// Nothing else ends an unverified removal here.
pub(super) fn settle_hidden(core: &mut ClientCore) -> Result<(), ClientError> {
    /// The group and the seq of the message, its id, and the delete.
    type Stored = ([u8; 16], i64, [u8; 16], FoldTrigger);
    let deletes: Vec<Stored> = core.read(|c| {
        let mut q = c.prepare(
            "SELECT m.group_id,m.seq,m.msg_id,d.seq,d.sender_user,d.sender_device FROM app_removal_unverified u \
             CROSS JOIN app_messages m ON m.group_id=u.group_id AND m.seq=u.seq AND m.type=0 \
             CROSS JOIN app_messages d INDEXED BY app_messages_by_reply ON d.group_id=m.group_id AND d.reply_to=m.msg_id \
             AND d.type=2 AND d.sender_user=m.sender_user AND d.status=0 ORDER BY m.group_id,m.seq,d.seq",
        )?;
        let rows = q.query_map([], |r| {
            let delete = FoldTrigger {
                seq: r.get::<_, i64>(3)? as u64,
                ty: 2,
                sender_user: r.get(4)?,
                sender_device: r.get(5)?,
            };
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, delete))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    })?;
    if deletes.is_empty() {
        return Ok(());
    }
    let own = match core.own() {
        Err(e) if e.code == E_CORE_NO_IDENTITY => return Ok(()),
        own => own?,
    };
    for of_one in deletes.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        core.write(|_, u| -> Result<(), ClientError> {
            Ok(u.with_conn(|c| {
                for (group, _, id, delete) in of_one {
                    let scope = FoldScope::Delete {
                        user: delete.sender_user,
                    };
                    fold::refold(c, group, id, &scope, Some(delete), Some(&own))?;
                }
                Ok(())
            })?)
        })?;
    }
    Ok(())
}

/// Whether the removal of `seq` is one this device could not check.
pub(super) fn is_unverified(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    exists(c, "app_removal_unverified", group_id, seq)
}

/// Whether the message at `seq` is only hidden: its text is set aside, and no deletion this device can check took it.
pub(super) fn is_only_hidden(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    Ok(is_unverified(c, group_id, seq)? && exists(c, "app_removal_held", group_id, seq)?)
}

/// What a deleted row's reason says of who removed the message: [`UNVERIFIED`], [`BY_MODERATOR`], or nothing.
pub(super) fn who_removed(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<&'static str, StorageError> {
    Ok(if is_unverified(c, group_id, seq)? {
        UNVERIFIED
    } else if is_anothers(c, group_id, seq)? {
        BY_MODERATOR
    } else {
        ""
    })
}

/// Whether this device checked a removal of `seq`, and somebody else signed it than the message's sender. A tombstone alone
/// does not say so: that of an entry it could not check stays once the author's own delete ended the unverified removal.
/// The message may come after its removal, so the two are compared here. Where the instance served only that it is deleted,
/// this device does not know the sender, and the signer counts as another.
fn is_anothers(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    Ok(c.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM app_removal_tombstones t WHERE t.group_id=?1 AND t.seq=?2 AND t.verified=1 \
         AND (t.signer IS NULL OR NOT EXISTS(SELECT 1 FROM app_messages m \
         WHERE m.group_id=t.group_id AND m.seq=t.seq AND m.sender_user=t.signer)))",
    )?
    .query_row(params![group_id.as_slice(), seq as i64], |r| r.get(0))?)
}

/// Whether a removal of `seq` that this device checked came before the message: nothing of it is stored.
pub(super) fn is_removed(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    Ok(is_tombstoned(c, group_id, seq)? && !is_unverified(c, group_id, seq)?)
}

pub(super) fn exists(
    c: &rusqlite::Connection,
    table: &str,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    Ok(c.prepare_cached(&format!(
        "SELECT EXISTS(SELECT 1 FROM {table} WHERE group_id=?1 AND seq=?2)"
    ))?
    .query_row(params![group_id.as_slice(), seq as i64], |r| r.get(0))?)
}

/// Whether a removal of `seq` keeps out a copy of the row, of `kind`, that the archive or another member brings.
pub(super) fn keeps_out(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    kind: EnvelopeType,
) -> Result<bool, StorageError> {
    Ok(is_tombstoned(c, group_id, seq)?
        && !(stays(Some(i64::from(kind.as_u8()))) && is_unverified(c, group_id, seq)?))
}

/// Only a proof that has passed `verify_entry_with_list` above can move the durable outbox to
/// accepted. All local request context is compared so a colliding ID cannot release another
/// action's evidence.
fn mark_matching_manual_evidence(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    proof: &RemovalProof,
) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_manual_removal_evidence SET state=2 WHERE proof_request_id=?1 AND actor_user_id=?2 AND actor_device_id=?3 AND community_id=?4 AND group_id=?5 AND target_sequence=?6 AND state<2",
        params![proof.request_id.as_bytes().as_slice(), proof.actor_user.as_bytes().as_slice(), proof.actor_device.as_bytes().as_slice(), proof.community_id.as_bytes().as_slice(), group_id.as_slice(), proof.target_seq as i64],
    )?;
    super::file_queue::accepted(c, proof.request_id.as_bytes())
}

pub(super) fn is_tombstoned(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    exists(c, "app_removal_tombstones", group_id, seq)
}

#[cfg(test)]
mod tests {
    use super::super::archive::{Entry, content_seqs, restore_entry};
    use super::super::messages::{
        STATUS_CANNOT_DECRYPT, STATUS_DELETED, STATUS_OK, StoredMessage, insert_message,
        refold_insert,
    };

    use super::*;
    use crate::envelope::{Attachment, Envelope};
    use crate::ids::MsgId;
    use std::sync::{Arc, Mutex};

    const G: [u8; 16] = [0x11; 16];
    const CHANNEL: [u8; 16] = [0x22; 16];
    const AUTHOR: [u8; 16] = [0x33; 16];
    const MODERATOR: [u8; 16] = [0x35; 16];
    const DEVICE: [u8; 16] = [0x34; 16];
    const ME: [u8; 16] = [0x44; 16];
    const T: u64 = 10;
    const E: u64 = 11;
    const D: u64 = 12;
    const ID: [u8; 16] = [0x55; 16];
    const TEXT: &str = "zebra crossing";
    const EDITED: &str = "zebra finch";

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Event {
        /// The message, live, or restored from the archive.
        Message,
        /// The author's edit of it.
        Edit,
        /// An entry this device cannot check, for the row at this seq.
        Unverified(u64),
        /// A moderator's, checked.
        Verified,
        /// Checked too, and the message's own author signed it.
        SignedByAuthor,
        AuthorsDelete,
        /// `message.deleted`.
        Frame,
        /// The catch-up's deleted row, which has no content.
        DeletedRow,
    }
    use Event::*;

    /// A store with the text group, and what each event does to it, by the functions that sync, the archive and the
    /// frames call.
    struct Store {
        core: ClientCore,
        /// Whether the archive brings the message, and the rows that name it: they come live if not.
        restored: (bool, bool),
        /// Who sends what arrives, and the file it names.
        sender: [u8; 16],
        file: Option<[u8; 32]>,
        revision: i64,
        /// What the archive or another member brings is a shared copy.
        shared: bool,
        /// The instance deleted the message: it serves no content of it from then on.
        deleted: bool,
    }

    impl Store {
        fn new(restored: bool) -> Self {
            Self::from((restored, restored))
        }

        fn from(restored: (bool, bool)) -> Self {
            let conn = rusqlite::Connection::open_in_memory().expect("sqlite");
            let mut core = ClientCore::open(Arc::new(Mutex::new(conn))).expect("core");
            write(&mut core, |c| {
                c.execute(
                    "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(?1,0,?2,2)",
                    params![G.as_slice(), CHANNEL.as_slice()],
                )?;
                Ok(())
            });
            Self {
                core,
                restored,
                sender: AUTHOR,
                file: None,
                revision: 0,
                shared: false,
                deleted: false,
            }
        }

        fn arrive(&mut self, seq: u64, kind: EnvelopeType, body: &str) {
            let of_message = kind != EnvelopeType::Message;
            let env = Envelope {
                msg_id: MsgId::from_bytes(if of_message { [seq as u8; 16] } else { ID }),
                reply_to: of_message.then(|| MsgId::from_bytes(ID)),
                v: 1,
                kind,
                thread_id: None,
                body: body.to_owned(),
                attachments: self.file.map(attachment).into_iter().collect(),
                previews: Vec::new(),
                k_f: [6; 32],
            };
            let bytes = env.encode().expect("envelope");
            let sender = self.sender;
            let restored = if seq == T {
                self.restored.0
            } else {
                self.restored.1
            };
            write(&mut self.core, |c| {
                if restored {
                    let entry = Entry {
                        group_id: G,
                        channel_id: CHANNEL,
                        epoch: 1,
                        seq,
                        sender_user: Some(sender),
                        sender_device: DEVICE,
                        recv_ts: 1,
                        envelope: Some(&bytes),
                        provenance: if self.shared { 2 } else { 0 },
                        shared_by: self.shared.then_some([0x66; 16]),
                    };
                    return restore_entry(c, &entry).map(|_| ());
                }
                let removed = is_removed(c, &G, seq)?;
                insert_message(
                    c,
                    &StoredMessage {
                        group_id: &G,
                        seq,
                        epoch: 1,
                        recv_ts: 1,
                        status: if removed { STATUS_DELETED } else { STATUS_OK },
                        reason: "",
                        sender_user: Some(&sender),
                        sender_device: &DEVICE,
                        sender_leaf: Some(1),
                        sender_sig_key: Some(&[7; 32]),
                        sender_kind: Some(0),
                        sender_tier: Some(1),
                        msg_id: Some(env.msg_id.as_bytes()),
                        ty: Some(env.kind.as_u8()),
                        reply_to: env.reply_to.as_ref().map(MsgId::as_bytes),
                        thread_id: None,
                        body: if removed { "" } else { &env.body },
                        envelope: (!removed).then_some(bytes.as_slice()),
                        franking_tag: &[0; 32],
                        mention: false,
                    },
                )?;
                if !removed {
                    refold_insert(c, &G, seq, &env, &sender, &DEVICE, None)?;
                }
                arrived(c, &G, seq, &ME)
            });
        }

        fn run(&mut self, event: Event) {
            match event {
                Message if self.deleted && !self.restored.0 => self.run(DeletedRow),
                Message => self.arrive(T, EnvelopeType::Message, TEXT),
                Edit => self.arrive(E, EnvelopeType::Edit, EDITED),
                AuthorsDelete => self.arrive(D, EnvelopeType::Delete, ""),
                Unverified(_) | Verified | SignedByAuthor => {
                    self.revision += 1;
                    let revision = self.revision;
                    let named = if let Unverified(seq) = event { seq } else { T };
                    let signer = match event {
                        Verified => Some(&MODERATOR),
                        SignedByAuthor => Some(&AUTHOR),
                        _ => None,
                    };
                    write(&mut self.core, |c| {
                        apply_removal(c, &G, named, revision, signer, &ME)
                    });
                }
                Frame => {
                    self.deleted = true;
                    write(&mut self.core, |c| {
                        instance_deleted(c, &G, T, &ME).map(|_| ())
                    });
                }
                DeletedRow => {
                    self.deleted = true;
                    write(&mut self.core, |c| {
                        if delete_checked(c, &G, T, &ME, Edits::Authors)?.is_none() {
                            insert_message(c, &nothing_of(T))?;
                        }
                        arrived(c, &G, T, &ME)
                    });
                }
            }
        }

        /// The live message is one whose sender's device list has not come yet.
        fn wait_for_list(&mut self) {
            write(&mut self.core, |c| {
                c.execute(
                    "INSERT INTO app_pending_history(group_id,user_id,device_id,seq,ciphertext,envelope,sender_leaf,sender_credential) \
                     SELECT group_id,sender_user,sender_device,seq,x'00',envelope,1,x'00' FROM app_messages WHERE seq=10",
                    [],
                )?;
                c.execute("DELETE FROM app_messages WHERE seq=10", [])?;
                insert_message(
                    c,
                    &StoredMessage {
                        status: STATUS_CANNOT_DECRYPT,
                        reason: "E_DEVICE_LIST_STALE",
                        ..nothing_of(T)
                    },
                )?;
                Ok(())
            });
        }

        fn count(&self, sql: &str) -> i64 {
            self.core
                .read(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
                .expect(sql)
        }

        /// The places of the store that hold a text of the message or of its edit.
        fn texts(&self, table: &str) -> i64 {
            self.count(&format!(
                "SELECT COUNT(*) FROM {table} WHERE body<>'' OR edit_body<>'' OR length(envelope)>0 AND seq<>{D}"
            ))
        }

        fn message(&self) -> i64 {
            self.count("SELECT COALESCE((SELECT status FROM app_messages WHERE seq=10),-1)")
        }

        fn found(&self) -> i64 {
            self.count("SELECT COUNT(*) FROM app_search_rows")
        }
    }

    fn write(
        core: &mut ClientCore,
        f: impl FnOnce(&rusqlite::Connection) -> Result<(), StorageError>,
    ) {
        core.write(|_, u| Ok(u.with_conn(f)?)).expect("write");
    }

    fn attachment(id: [u8; 32]) -> Attachment {
        Attachment {
            blob_id: id,
            key: [1; 32],
            nonce: [2; 12],
            size: 1,
            mime: "a/b".to_owned(),
            w: None,
            h: None,
            thumb: None,
            name: "f".to_owned(),
        }
    }

    /// The row of a message the instance serves nothing of.
    fn nothing_of(seq: u64) -> StoredMessage<'static> {
        StoredMessage {
            group_id: &G,
            seq,
            epoch: 1,
            recv_ts: 1,
            status: STATUS_DELETED,
            reason: "",
            sender_user: None,
            sender_device: &DEVICE,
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
        }
    }

    /// Whether a bundle or the archive takes the edit: unless the message is shown, neither does.
    fn leaves(store: &Store) -> bool {
        store
            .core
            .read(|c| {
                Ok(super::super::history::bundle_seqs(c, &G).contains(&E)
                    || content_seqs(c).contains(&E))
            })
            .expect("read")
    }

    fn orders(events: &[Event]) -> Vec<Vec<Event>> {
        if events.is_empty() {
            return vec![vec![]];
        }
        (0..events.len())
            .flat_map(|i| {
                let mut rest = events.to_vec();
                let first = rest.remove(i);
                orders(&rest).into_iter().map(move |mut o| {
                    o.insert(0, first);
                    o
                })
            })
            .collect()
    }

    /// Every order of a message, its edit, a deletion of it that this device can check, and an entry it cannot check that
    /// names the message, the edit or the author's delete; by each of the four deletions, and with the message and the
    /// rows that name it live or restored. No text is left, and nothing shows the message again.
    ///
    /// One kind of order is excepted, because the device does not know: in a `nameless` one the message's id is not
    /// stored, so nothing says whose edit the edit is, and the edit's text stays in the store. Nothing shows it. Either
    /// the instance deleted the message before the device had it, and serves no content of a deleted message; or the
    /// message was removed or deleted here before the archive brought its copy, which is then skipped whole. That copy
    /// does have the id, but it may be a repeat of a message that is not restored yet, and to act on its id would take
    /// that message's edits (`an_archive_entry_for_a_deleted_row_changes_no_other_message`).
    #[test]
    fn a_checked_deletion_leaves_no_text_in_any_order() {
        let (mut runs, mut without_id, mut without_id_unmixed) = (0, 0, 0);
        for restored in [(false, false), (true, true), (true, false), (false, true)] {
            for (named, deletion) in [T, E]
                .into_iter()
                .flat_map(|n| [Verified, AuthorsDelete, Frame, DeletedRow].map(|d| (n, d)))
                .chain([(D, AuthorsDelete)])
            {
                // A delete from the archive deletes no message that came live (ruling R52), so it is no deletion here.
                if deletion == AuthorsDelete && restored == (false, true) {
                    continue;
                }
                for order in orders(&[Message, Edit, Unverified(named), deletion]) {
                    let at = |e| order.iter().position(|x| *x == e).unwrap();
                    let deleted_first = at(deletion) < at(Message);
                    let hidden_first = named == T && at(Unverified(T)) < at(Message);
                    let nameless = match deletion {
                        // It names the message by its id itself.
                        AuthorsDelete => false,
                        // Of the message that comes live after a removal, the id is stored.
                        Verified => restored.0 && (deleted_first || hidden_first),
                        _ => deleted_first || restored.0 && hidden_first,
                    };
                    let mut store = Store::from(restored);
                    let mut gone = false;
                    for event in &order {
                        store.run(*event);
                        assert!(
                            store.message() == 0 || !leaves(&store),
                            "{order:?} after {event:?}"
                        );
                        gone |= *event == Unverified(T) || *event == deletion;
                        if gone {
                            assert_ne!(store.message(), 0, "{order:?} after {event:?}");
                            assert_eq!(store.found(), 0, "{order:?} after {event:?}");
                        }
                    }
                    let what = format!("{order:?} restored {restored:?}");
                    let left = store.texts("app_messages");
                    assert_eq!(left, i64::from(nameless), "{what}");
                    assert_eq!(store.texts("app_removal_held"), 0, "{what}");
                    runs += 1;
                    without_id += i64::from(nameless);
                    if named == T && restored.0 == restored.1 {
                        without_id_unmixed += i64::from(nameless);
                    }
                    store.core.drop_unlinked();
                    // Only a live edit whose message's id never came is left.
                    assert_eq!(
                        store.texts("app_messages"),
                        i64::from(nameless && !restored.1),
                        "{what}"
                    );
                }
            }
        }
        assert_eq!((runs, without_id, without_id_unmixed), (792, 264, 72));
    }

    /// The same orders, with the edits that are owed a pass removed after every event: whatever leaves a copied edit without
    /// its message owes the pass that takes it, also when the last pass found nothing.
    #[test]
    fn every_order_that_leaves_a_copied_edit_owes_its_removal() {
        for restored in [(true, true), (true, false), (false, true)] {
            for (named, deletion) in [T, E]
                .into_iter()
                .flat_map(|n| [Verified, AuthorsDelete, Frame, DeletedRow].map(|d| (n, d)))
                .chain([(D, AuthorsDelete)])
            {
                for order in orders(&[Message, Edit, Unverified(named), deletion]) {
                    let mut store = Store::from(restored);
                    for event in &order {
                        store.run(*event);
                        store.core.drop_unlinked();
                        let owed = store.core.drop_unlinked_step().expect("step");
                        assert_eq!(owed, None, "{order:?} after {event:?}");
                        let what = format!("{order:?} restored {restored:?} after {event:?}");
                        assert_eq!(copies_without_message(&store), 0, "{what}");
                    }
                }
            }
        }
    }

    /// The copied edits with a text whose message this device does not show.
    fn copies_without_message(store: &Store) -> i64 {
        store
            .core
            .read(|c| {
                let mut q = c.prepare(
                    "SELECT group_id,seq,sender_user,reply_to FROM app_messages \
                     WHERE type=1 AND status=0 AND provenance<>0 AND envelope IS NOT NULL",
                )?;
                let mut rows = q.query([])?;
                let mut found = 0;
                while let Some(r) = rows.next()? {
                    let seq = r.get::<_, i64>(1)? as u64;
                    let target =
                        unlinked::shown_target(c, &r.get(0)?, seq, &r.get(2)?, &r.get(3)?)?;
                    found += i64::from(target.is_none());
                }
                Ok(found)
            })
            .expect("read")
    }

    /// The instance deleted an edit that an entry nobody could check names too, and this device holds neither. An unchecked
    /// entry alone lets a copy of an edit in; the instance's word keeps it out.
    #[test]
    fn the_instances_word_on_an_unheld_row_outranks_an_unchecked_entry() {
        let mut store = Store::new(true);
        store.run(Message);
        store.run(Unverified(E));
        write(&mut store.core, |c| {
            instance_deleted(c, &G, E, &ME).map(|_| ())
        });
        store.run(Edit);
        assert_eq!(store.message(), 0);
        assert_eq!(
            store.count("SELECT status FROM app_messages WHERE seq=11"),
            2,
            "only the deletion, for the archive"
        );
        assert_eq!(
            store.count("SELECT COUNT(*) FROM app_messages WHERE body='zebra finch' OR edit_body='zebra finch'"),
            0
        );
    }

    /// The instance deleted a copy that an entry nobody could check had hidden, and then the live row comes: it is a
    /// deleted message, not one that is only hidden, so its text is not set aside either.
    #[test]
    fn a_live_row_after_the_instances_word_on_a_hidden_copy_leaves_no_text() {
        let mut store = Store::from((true, false));
        for event in [Message, Edit, Unverified(T), Frame] {
            store.run(event);
        }
        store.restored.0 = false;
        store.arrive(T, EnvelopeType::Message, TEXT);
        assert_eq!(store.message(), 2);
        let left = store.texts("app_messages") + store.texts("app_removal_held");
        assert_eq!(left, 0);
    }

    /// The instance's word on a message takes its author's edits. A verified removal that comes after it takes everyone's,
    /// whether the message was live or a copy.
    #[test]
    fn a_verified_removal_after_the_instances_word_takes_everyones_edits() {
        for restored in [false, true] {
            let mut store = Store::new(restored);
            store.run(Message);
            store.sender = ME;
            store.run(Edit);
            store.sender = AUTHOR;
            store.run(Frame);
            store.run(Verified);
            assert_eq!(store.message(), 2);
            assert_eq!(store.texts("app_messages"), 0, "restored {restored}");
        }
    }

    /// A live message that waits for its sender's list is deleted. The edit of it that another member shared has no message
    /// then, and goes too.
    #[test]
    fn a_shared_edit_goes_with_a_message_that_waits_for_its_list() {
        for deletion in [Frame, Verified] {
            let mut store = Store::new(false);
            store.run(Message);
            store.run(Edit);
            write(&mut store.core, |c| {
                c.execute("UPDATE app_messages SET provenance=2,shared_by=x'77777777777777777777777777777777' WHERE seq=11", [])?;
                Ok(())
            });
            store.wait_for_list();
            store.run(deletion);
            assert_eq!(store.message(), 2);
            assert_eq!(store.texts("app_messages"), 0, "{deletion:?}");
            assert_eq!(
                store.count("SELECT COUNT(*) FROM app_messages WHERE seq=11"),
                0,
                "{deletion:?}"
            );
        }
    }

    /// The same with the author's live edit, whether it was there or comes after the deletion: the row is kept, its text is
    /// not.
    #[test]
    fn a_live_edit_loses_its_text_with_a_message_that_waits_for_its_list() {
        for deletion in [Frame, Verified] {
            for late in [false, true] {
                let mut store = Store::new(false);
                store.run(Message);
                if !late {
                    store.run(Edit);
                }
                store.wait_for_list();
                store.run(deletion);
                if late {
                    store.run(Edit);
                }
                assert_eq!(store.message(), 2);
                let text = store.texts("app_messages");
                assert_eq!(text, 0, "{deletion:?}, late {late}");
                assert_eq!(
                    store.count("SELECT COUNT(*) FROM app_messages WHERE seq=11"),
                    1
                );
            }
        }
    }

    /// A verified removal takes everyone's edits, also of a message that waits for its list.
    #[test]
    fn a_verified_removal_takes_another_members_edit_of_a_waiting_message() {
        let mut store = Store::new(false);
        store.run(Message);
        store.sender = ME;
        store.run(Edit);
        store.wait_for_list();
        store.run(Verified);
        assert_eq!(store.message(), 2);
        assert_eq!(store.texts("app_messages"), 0);
    }

    /// Who removed the message, as its row says after every order of the events that remove it: a moderator is named where a
    /// removal by one was checked, and nowhere else. An entry this device cannot check names nobody, also once the author's
    /// own delete took over from it.
    #[test]
    fn only_a_verified_moderator_removal_names_a_moderator() {
        let hidden = Unverified(T);
        // What each set of events ends with, whatever its order; `None` where the order decides between two that name no
        // moderator: the author's delete ends what came before it, and an entry may come after it. The instance's word ends
        // an entry too, when this device holds no live copy of the message then.
        let cases: [(&[Event], Option<&str>); 18] = [
            (&[AuthorsDelete], Some("")),
            (&[Frame], Some("")),
            (&[DeletedRow], Some("")),
            (&[hidden], Some(UNVERIFIED)),
            (&[hidden, Frame], None),
            (&[hidden, DeletedRow], None),
            (&[hidden, AuthorsDelete], None),
            (&[Verified], Some(BY_MODERATOR)),
            (&[Verified, AuthorsDelete], Some(BY_MODERATOR)),
            (&[Verified, Frame], Some(BY_MODERATOR)),
            (&[Verified, DeletedRow], Some(BY_MODERATOR)),
            (&[hidden, Verified], Some(BY_MODERATOR)),
            (&[hidden, Verified, AuthorsDelete], Some(BY_MODERATOR)),
            // No honest instance accepts a removal that the message's own author signed: it reads as deleted by them.
            (&[SignedByAuthor], Some("")),
            (&[SignedByAuthor, AuthorsDelete], Some("")),
            (&[hidden, SignedByAuthor], Some("")),
            (&[SignedByAuthor, Verified], Some(BY_MODERATOR)),
            (
                &[SignedByAuthor, Verified, AuthorsDelete],
                Some(BY_MODERATOR),
            ),
        ];
        let (mut runs, mut kept, mut kept_out, mut after_an_entry) = (0, 0, 0, [0, 0]);
        for (restored, shared) in [
            ((false, false), false),
            ((true, true), false),
            ((true, false), false),
            ((false, true), false),
            ((true, true), true),
            ((true, false), true),
            ((false, true), true),
        ] {
            for (events, who) in cases {
                let all = [&[Message], events].concat();
                for order in orders(&all) {
                    let mut store = Store::from(restored);
                    store.shared = shared;
                    order.iter().for_each(|e| store.run(*e));
                    let what = format!("{order:?} restored {restored:?} shared {shared}");
                    if store.message() == 0 {
                        // A delete that does not count here, or a frame that was not heard.
                        assert!(
                            !events
                                .iter()
                                .any(|e| [Verified, SignedByAuthor, hidden].contains(e)),
                            "{what}"
                        );
                        kept += 1;
                        continue;
                    }
                    if store.message() < 0 && events.contains(&SignedByAuthor) {
                        // The archive's copy of a removed message is kept out: no row says anything of it.
                        kept_out += 1;
                        continue;
                    }
                    let said = store.core.read(|c| who_removed(c, &G, T)).unwrap();
                    match who {
                        Some(who) => assert_eq!(said, who, "{what}"),
                        None => {
                            assert!(["", UNVERIFIED].contains(&said), "{what}: {said}");
                            after_an_entry[usize::from(said.is_empty())] += 1;
                        }
                    }
                    runs += 1;
                }
            }
        }
        assert!(runs > 400 && kept > 0 && kept < 100, "{runs} {kept}");
        assert!(kept_out > 0 && kept_out < 150, "{kept_out}");
        assert!(after_an_entry.iter().all(|n| *n > 0), "{after_an_entry:?}");
    }

    /// The archive holds an entry for a row that is deleted here, and the entry has the id of another message: the author's
    /// own repeat of it, another member's, or one that somebody shared. Wherever the repeat lies and whenever it comes,
    /// also before the message itself, the message and its edit stay as they are and the deleted row gets no id.
    #[test]
    fn an_archive_entry_for_a_deleted_row_changes_no_other_message() {
        const LATE_EDIT: u64 = 25;
        const OTHER: [u8; 16] = [0x77; 16];
        let env = Envelope {
            msg_id: MsgId::from_bytes(ID),
            reply_to: None,
            v: 1,
            kind: EnvelopeType::Message,
            thread_id: None,
            body: TEXT.to_owned(),
            attachments: Vec::new(),
            previews: Vec::new(),
            k_f: [6; 32],
        };
        let bytes = env.encode().expect("envelope");
        let mut changed = Vec::new();
        for (seq, user, provenance) in [5, 20]
            .into_iter()
            .flat_map(|s| [(s, AUTHOR, 0), (s, OTHER, 0), (s, AUTHOR, 2), (s, OTHER, 2)])
        {
            // The deleted row the instance served, or a removal in the feed of a message this device never held.
            for deletion in [DeletedRow, Verified, Unverified(seq)] {
                for restored in [false, true] {
                    // `Frame` stands for the archive's entry here.
                    for order in orders(&[Message, Edit, Frame]) {
                        let mut store = Store::new(restored);
                        write(&mut store.core, |c| match deletion {
                            DeletedRow => insert_message(c, &nothing_of(seq)).map(|_| ()),
                            _ => {
                                let signer = (deletion == Verified).then_some(&MODERATOR);
                                apply_removal(c, &G, seq, 1, signer, &ME)
                            }
                        });
                        for event in &order {
                            match event {
                                Message => store.run(Message),
                                Edit => store.arrive(LATE_EDIT, EnvelopeType::Edit, EDITED),
                                _ => {
                                    let entry = Entry {
                                        group_id: G,
                                        channel_id: CHANNEL,
                                        epoch: 1,
                                        seq,
                                        sender_user: Some(user),
                                        sender_device: DEVICE,
                                        recv_ts: 1,
                                        envelope: Some(&bytes),
                                        provenance,
                                        shared_by: (provenance == 2).then_some(OTHER),
                                    };
                                    write(&mut store.core, |c| {
                                        restore_entry(c, &entry).map(|_| ())
                                    });
                                }
                            }
                        }
                        let state = (
                            store.count("SELECT COUNT(*) FROM app_messages WHERE seq=10 AND status=0 AND edit_body='zebra finch'"),
                            store.count("SELECT COUNT(*) FROM app_messages WHERE seq=25 AND status=0 AND body='zebra finch'"),
                            store.count("SELECT COUNT(*) FROM app_messages WHERE seq IN (5,20) AND msg_id IS NOT NULL"),
                        );
                        if state != (1, 1, 0) {
                            let whose = if user == AUTHOR {
                                "the author's"
                            } else {
                                "another's"
                            };
                            changed.push(format!(
                                "{whose} at {seq}, provenance {provenance}, after {deletion:?}, {order:?} restored {restored}: {state:?}"
                            ));
                        }
                    }
                }
            }
        }
        assert!(changed.is_empty(), "{}: {changed:#?}", changed.len());
    }

    /// Another member's edit of a message never counts. Hidden with the message, it does not come back into the rows when
    /// the author deletes the message.
    #[test]
    fn the_authors_delete_leaves_no_text_of_another_members_edit() {
        let mut store = Store::new(false);
        store.run(Message);
        store.sender = ME;
        store.arrive(E, EnvelopeType::Edit, EDITED);
        store.sender = AUTHOR;
        store.run(Unverified(T));
        store.run(AuthorsDelete);
        let left = store.texts("app_messages") + store.texts("app_removal_held");
        assert_eq!((store.message(), left), (2, 0));
    }

    /// A message whose sender's device was refused, then hidden, stays a deleted one when its author deletes it.
    #[test]
    fn the_authors_delete_of_a_hidden_refused_message_leaves_it_deleted() {
        let mut store = Store::new(false);
        store.run(Message);
        write(&mut store.core, |c| {
            super::super::trust::retract_signature(c, &G, &[7; 32], "E_DEVICE_UNLISTED").map(|_| ())
        });
        assert_eq!(store.message(), 1);
        store.run(Unverified(T));
        store.run(AuthorsDelete);
        assert_eq!(store.message(), 2);
        assert_eq!(store.count("SELECT COUNT(*) FROM app_removal_held"), 0);
    }

    /// A repeat of this device's own message is only hidden, so its files are not deleted with the original's.
    #[test]
    fn a_hidden_repeat_keeps_its_files() {
        let mut store = Store::new(false);
        store.sender = ME;
        store.file = Some([9; 32]);
        store.run(Message);
        store.arrive(20, EnvelopeType::Message, TEXT);
        store.run(Unverified(20));
        store.run(Verified);
        let deleted = "SELECT COUNT(*) FROM app_purges WHERE instr(blob_ids,x'0909090909')>0";
        assert_eq!(store.count(deleted), 0, "the hidden repeat still names it");
        store.revision += 1;
        write(&mut store.core, |c| {
            apply_removal(c, &G, 20, 3, Some(&MODERATOR), &ME)
        });
        assert_eq!(store.count(deleted), 1, "it goes with the last of the rows");
    }

    /// A repeat of a message, hidden, leaves the original and its edit as they are.
    #[test]
    fn a_hidden_repeat_leaves_the_originals_edit_alone() {
        let mut store = Store::new(false);
        store.run(Message);
        store.run(Edit);
        store.arrive(20, EnvelopeType::Message, TEXT);
        write(&mut store.core, |c| apply_removal(c, &G, 20, 1, None, &ME));
        let shown = "SELECT COUNT(*) FROM app_messages WHERE seq=10 AND status=0 AND edit_body='zebra finch'";
        assert_eq!(store.count(shown), 1);
        assert_eq!(store.count("SELECT COUNT(*) FROM app_removal_held"), 1);
    }

    /// What is set aside goes with the rows it came from: when the sender's device is refused, and when the archive says
    /// the message was deleted.
    #[test]
    fn a_refused_device_or_the_archives_deletion_takes_what_is_set_aside() {
        for restored in [false, true] {
            let mut store = Store::new(restored);
            for event in [Message, Edit, Unverified(T)] {
                store.run(event);
            }
            assert_eq!(store.texts("app_removal_held"), 2);
            write(&mut store.core, |c| {
                if !restored {
                    let key = [7; 32];
                    return super::super::trust::retract_signature(
                        c,
                        &G,
                        &key,
                        "E_DEVICE_UNLISTED",
                    )
                    .map(|_| ());
                }
                let entry = Entry {
                    group_id: G,
                    channel_id: CHANNEL,
                    epoch: 1,
                    seq: T,
                    sender_user: Some(AUTHOR),
                    sender_device: DEVICE,
                    recv_ts: 1,
                    envelope: None,
                    provenance: 0,
                    shared_by: None,
                };
                restore_entry(c, &entry).map(|_| ())
            });
            assert_eq!(store.count("SELECT COUNT(*) FROM app_removal_held"), 0);
            assert_eq!(store.message(), 2);
        }
    }

    /// An entry this device cannot check names a row that itself takes something away or replaces it: a delete, an edit, an
    /// unpin, a taken back reaction. Its effect stays, whether the row comes before the entry or after it, live or from
    /// the archive, and the entry is still remembered as unverified.
    #[test]
    fn an_unverified_removal_brings_nothing_back() {
        use EnvelopeType::{
            Delete, Edit as Edits, Message as Text, Pin, ReactionAdd, ReactionRemove, Unpin,
        };
        const LATE: u64 = 14;
        // What was there, the row the entry names, and a count that is 1 while its effect holds.
        let cases = [
            (
                vec![],
                (Delete, ""),
                "app_messages WHERE seq=10 AND status=2 AND body=''",
            ),
            (
                vec![(12, Edits, "older")],
                (Edits, EDITED),
                "app_messages WHERE seq=10 AND status=0 AND edit_body='zebra finch'",
            ),
            (
                vec![(12, Pin, "")],
                (Unpin, ""),
                "app_messages WHERE seq=10 AND NOT EXISTS (SELECT 1 FROM app_pins)",
            ),
            (
                vec![(12, ReactionAdd, "x")],
                (ReactionRemove, "x"),
                "app_messages WHERE seq=10 AND NOT EXISTS (SELECT 1 FROM app_reactions)",
            ),
        ];
        let mut undone = Vec::new();
        for (before, (kind, body), holds) in cases {
            for restored in [false, true] {
                // Where the message and the entry come, among the rows in the order the feed serves them.
                for (message_last, entry_first) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    let what = format!(
                        "{kind:?} restored {restored} message last {message_last} entry first {entry_first}"
                    );
                    let mut store = Store::new(restored);
                    if !message_last {
                        store.arrive(T, Text, TEXT);
                    }
                    for (seq, kind, body) in &before {
                        store.arrive(*seq, *kind, body);
                    }
                    let entry = |store: &mut Store| {
                        write(&mut store.core, |c| {
                            apply_removal(c, &G, LATE, 1, None, &ME)
                        });
                    };
                    if entry_first {
                        entry(&mut store);
                    }
                    store.arrive(LATE, kind, body);
                    if !entry_first {
                        entry(&mut store);
                    }
                    if message_last {
                        store.arrive(T, Text, TEXT);
                    }
                    if store.count(&format!("SELECT COUNT(*) FROM {holds}")) != 1 {
                        undone.push(what.clone());
                    }
                    assert_eq!(
                        store.count("SELECT COUNT(*) FROM app_removal_unverified WHERE seq=14"),
                        1,
                        "{what}"
                    );
                }
            }
        }
        assert!(undone.is_empty(), "the entry undid: {undone:#?}");
    }

    /// The same orders without a deletion this device can check: nothing shows or finds the message, and its text and its
    /// edit's are kept.
    #[test]
    fn an_unverified_removal_keeps_the_text_in_any_order() {
        for restored in [false, true] {
            for order in orders(&[Message, Edit, Unverified(T)]) {
                let mut store = Store::new(restored);
                let mut hidden = false;
                for event in &order {
                    store.run(*event);
                    assert!(
                        store.message() == 0 || !leaves(&store),
                        "{order:?} after {event:?}"
                    );
                    hidden |= *event == Unverified(T);
                    if hidden {
                        assert_ne!(store.message(), 0, "{order:?} after {event:?}");
                        assert_eq!(store.found(), 0, "{order:?} after {event:?}");
                    }
                }
                let what = format!("{order:?} restored {restored}");
                let late = order.iter().position(|e| *e == Message)
                    > order.iter().position(|e| *e == Unverified(T));
                if restored && late {
                    // The archive brings back no removed message; it still has the text.
                    assert_eq!(store.message(), -1, "{what}");
                    continue;
                }
                assert_eq!(store.message(), 2, "{what}");
                assert_eq!(store.texts("app_messages"), 0, "{what}");
                for (seq, text) in [(T, TEXT), (E, EDITED)] {
                    let kept = format!(
                        "SELECT COUNT(*) FROM app_removal_held WHERE seq={seq} AND body='{text}'"
                    );
                    assert_eq!(store.count(&kept), 1, "{what}");
                }
            }
        }
    }
}
