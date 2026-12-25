//! Durable server-authoritative moderation removals.

use super::error::{E_CORE_INPUT, E_CORE_NOT_FOUND};
use super::fold::{self, FoldScope};
use super::{ClientCore, ClientError};
use crate::bot::RemovalProof;
use crate::identity::{CredentialIdentity, DeviceList};
use crate::ids::UserId;
use crate::mls::StorageError;
use ed25519_dalek::{Signature, VerifyingKey};
use rusqlite::{OptionalExtension, params};

type StoredTarget = (Option<i64>, Option<Vec<u8>>, Option<Vec<u8>>);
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

/// One signed entry from the authenticated server removal feed. `accepted_at` is the server's
/// recorded acceptance time; the caller must obtain this entry from the bound server feed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalFeedEntry {
    pub revision: u64,
    pub proof: Vec<u8>,
    pub signature: [u8; 64],
    pub accepted_at: u64,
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

pub(super) fn verify_entry_with_list(
    group_id: &[u8; 16],
    community: &[u8; 16],
    entry: &RemovalFeedEntry,
    list: &DeviceList,
) -> Result<RemovalProof, ClientError> {
    let proof =
        RemovalProof::decode(&entry.proof).map_err(|_| malformed("removal proof is malformed"))?;
    if proof.group_id.as_bytes() != group_id
        || proof.community_id.as_bytes() != community
        || proof.actor_user != list.unsigned.user_id
        || entry.accepted_at == 0
        || entry.accepted_at > i64::MAX as u64
        || entry.accepted_at >= proof.expires
        || proof.expires - entry.accepted_at > 30
    {
        return Err(malformed(
            "removal proof context or acceptance time is invalid",
        ));
    }
    let device = list
        .lookup(&proof.actor_device)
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
            .signature_preimage()
            .map_err(|_| malformed("removal proof is invalid"))?,
        &signature,
    )
    .map_err(|_| malformed("removal proof signature is invalid"))?;
    Ok(proof)
}

/// Whether this device can check who made the removal of `entry`, and it holds. `Ok(false)` is any reason the proof or its
/// signer fails: no trust anchor for the moderator, a device the list does not vouch for at that time, a signature that
/// does not verify, a proof for another place or time. A store that cannot be read is an error, never a verdict.
fn verdict(
    core: &ClientCore,
    group_id: &[u8; 16],
    community: &[u8; 16],
    entry: &RemovalFeedEntry,
    proof: &RemovalProof,
) -> Result<bool, ClientError> {
    let checked = trusted_actor(core, &proof.actor_user)
        .and_then(|actor| verify_entry_with_list(group_id, community, entry, &actor.list));
    match checked {
        Ok(_) => Ok(true),
        Err(e) if e.code == E_CORE_INPUT => Ok(false),
        Err(e) => Err(e),
    }
}

/// What the feed itself states about an entry: a proof that decodes, and a positive revision, target and acceptance time
/// that fit the store.
fn shape(entry: &RemovalFeedEntry) -> Result<RemovalProof, ClientError> {
    let proof =
        RemovalProof::decode(&entry.proof).map_err(|_| malformed("removal proof is malformed"))?;
    for value in [entry.revision, proof.target_seq, entry.accepted_at] {
        if value == 0 || value > i64::MAX as u64 {
            return Err(malformed(
                "removal revision, target sequence and time must be positive signed integers",
            ));
        }
    }
    Ok(proof)
}

/// [`ClientCore::removal_verifies`].
pub(super) fn verifies(
    core: &ClientCore,
    group_id: &[u8; 16],
    entry: &RemovalFeedEntry,
) -> Result<bool, ClientError> {
    let community = group_community(core, group_id)?;
    verdict(core, group_id, &community, entry, &shape(entry)?)
}

/// Applies `entries` in feed order (protocol/10). The feed's own shape fails closed: an entry that does not decode, a
/// revision that is not the next one or a value out of range stores nothing of the page. An entry whose signer this
/// device cannot check only hides its target ([`hide`]), and the cursor passes it.
pub(super) fn ingest(
    core: &mut ClientCore,
    group_id: &[u8; 16],
    entries: &[RemovalFeedEntry],
) -> Result<u64, ClientError> {
    let own = core.own()?;
    if group_id == &[0; 16] {
        return Err(malformed("group id must be nonzero"));
    }
    let community = group_community(core, group_id)?;
    // Judge every entry before the transaction mutates the cursor or the tombstones.
    let mut judged = Vec::with_capacity(entries.len());
    for entry in entries {
        let proof = shape(entry)?;
        let verified = verdict(core, group_id, &community, entry, &proof)?;
        judged.push((entry, proof, verified));
    }
    core.write(|_, u| {
        Ok(u.with_conn(|c| {
            let mut cursor = c.query_row(
                "SELECT revision FROM app_removal_cursor WHERE group_id=?1",
                [group_id.as_slice()],
                |r| r.get::<_, i64>(0),
            ).optional()?.unwrap_or(0);
            for (entry, proof, verified) in &judged {
                let rev = entry.revision as i64;
                let target = proof.target_seq as i64;
                if rev <= cursor {
                    let prior: Option<(i64, Vec<u8>, Vec<u8>, i64)> = c.query_row(
                        "SELECT seq,proof,signature,accepted_at FROM app_removal_entries WHERE group_id=?1 AND revision=?2",
                        params![group_id.as_slice(), rev], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    ).optional()?;
                    if prior.as_ref().is_none_or(|(seq, proof, sig, accepted)| {
                        *seq != target || proof.as_slice() != entry.proof || sig.as_slice() != entry.signature || *accepted != entry.accepted_at as i64
                    }) {
                        return Err(StorageError::Codec("removal feed replay does not match stored revision".into()));
                    }
                    if *verified {
                        mark_matching_manual_evidence(c, group_id, proof)?;
                    }
                    continue;
                }
                if rev != cursor + 1 {
                    return Err(StorageError::Codec("removal feed revision gap".into()));
                }
                c.execute("INSERT INTO app_removal_entries(group_id,revision,seq,proof,signature,accepted_at) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![group_id.as_slice(), rev, target, entry.proof, entry.signature.as_slice(), entry.accepted_at as i64])?;
                // A later revision may repeat a target: the first tombstone stays the authoritative one. Only a
                // verified entry for a target hidden without a check still has something to do.
                let first = c.execute(
                    "INSERT OR IGNORE INTO app_removal_tombstones(group_id,seq,revision) VALUES(?1,?2,?3)",
                    params![group_id.as_slice(), target, rev],
                )? > 0;
                if *verified {
                    mark_matching_manual_evidence(c, group_id, proof)?;
                    if first || forget_unverified(c, group_id, proof.target_seq)? {
                        remove(c, group_id, proof.target_seq, &own.user_id)?;
                    }
                } else if first {
                    hide(c, group_id, proof.target_seq, rev)?;
                }
                cursor = rev;
                c.execute("INSERT INTO app_removal_cursor(group_id,revision) VALUES(?1,?2) ON CONFLICT(group_id) DO UPDATE SET revision=excluded.revision",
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

/// A verified removal of the message at `seq`: its text and its edits' are gone from the store, and this device deletes
/// the files of its own message.
fn remove(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    own_user: &[u8; 16],
) -> Result<(), StorageError> {
    let at = params![group_id.as_slice(), seq as i64];
    release_held(c, group_id, seq)?;
    fold::record_own_purge(c, group_id, seq, own_user)?;
    blank(c, group_id, seq, false)?;
    c.execute(
        "DELETE FROM app_pending_history WHERE group_id=?1 AND seq=?2",
        at,
    )?;
    // A copy waiting for its sender's attested kind holds the decrypted entry: it goes too.
    c.execute(
        "DELETE FROM app_awaiting_kind WHERE group_id=?1 AND seq=?2",
        at,
    )?;
    Ok(())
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
    hold(c, group_id, seq)?;
    blank(c, group_id, seq, true)
}

/// Copies what the store holds of the message at `seq` and of its edits to `app_removal_held`.
fn hold(c: &rusqlite::Connection, group_id: &[u8; 16], seq: u64) -> Result<(), StorageError> {
    c.execute(
        "INSERT INTO app_removal_held(group_id,seq,target,status,reason,body,edit_body,edit_seq,envelope,archived,event_body) \
         SELECT m.group_id,m.seq,?2,m.status,m.reason,m.body,m.edit_body,m.edit_seq,m.envelope,m.archived, \
         (SELECT b.original_body FROM app_bot_events b WHERE b.group_id=m.group_id AND b.source_seq=m.seq) \
         FROM app_messages m WHERE m.group_id=?1 AND m.status<>2 AND (m.seq=?2 OR m.type=1 AND m.reply_to= \
         (SELECT t.msg_id FROM app_messages t WHERE t.group_id=?1 AND t.seq=?2 AND t.type=0)) \
         ON CONFLICT(group_id,seq) DO NOTHING",
        params![group_id.as_slice(), seq as i64],
    )?;
    Ok(())
}

/// Shows the message at `seq`, and its edits, as deleted: no text is left in their rows. `unverified` keeps the deletion
/// out of the archive.
fn blank(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    unverified: bool,
) -> Result<(), StorageError> {
    let target = seq as i64;
    let stored: Option<StoredTarget> = c
        .query_row(
            "SELECT type,msg_id,reply_to FROM app_messages WHERE group_id=?1 AND seq=?2",
            params![group_id.as_slice(), target],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((Some(0), Some(msg_id), _)) = stored.as_ref() {
        c.execute("UPDATE app_messages SET body='',envelope=NULL,status=2,reason='',archived=CASE WHEN status=2 THEN archived ELSE ?3 END WHERE group_id=?1 AND reply_to=?2 AND type=1",
            params![group_id.as_slice(), msg_id, unverified])?;
        if !unverified {
            drop_held_edits(c, group_id, msg_id, None, i64::MIN, 0)?;
        }
    }
    c.execute("UPDATE app_messages SET status=2,body='',edit_body=NULL,edit_seq=0,envelope=NULL,reason='',archived=CASE WHEN status=2 THEN archived ELSE ?3 END WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), target, unverified])?;
    super::bot_events::suppress_source(c, group_id, target)?;
    if let Some((ty, msg, reply)) = stored
        && let (Some(target_id), Some(ty)) = (
            msg.as_deref().and_then(|v| <[u8; 16]>::try_from(v).ok()),
            ty,
        )
        && let Some(fold_target) = fold::target_of(
            Some(ty),
            Some(target_id),
            reply.as_deref().and_then(|v| <[u8; 16]>::try_from(v).ok()),
        )
    {
        fold::refold(c, group_id, &fold_target, &FoldScope::Full, None, None)?;
    }
    super::search::index_fold(c, group_id, seq)
}

/// Puts back what [`hide`] moved aside for the row at `seq`, for a deletion that may wipe it: a verified removal, the
/// author's own delete, or the instance's `message.deleted`. The caller blanks the rows in the same unit. What was moved
/// aside elsewhere of its text goes here: a Bot's undelivered copy, an edit's text on the message it edits, and the
/// author's edits that were hidden by themselves.
pub(super) fn release_held(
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
    c.execute(
        "UPDATE app_removal_held SET edit_body=NULL,edit_seq=0 WHERE group_id=?1 AND edit_seq=?2",
        at,
    )?;
    let message: Option<([u8; 16], Option<[u8; 16]>)> = c
        .query_row(
            "SELECT msg_id,sender_user FROM app_messages WHERE group_id=?1 AND seq=?2 AND type=0 AND msg_id IS NOT NULL",
            at,
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((id, Some(author))) = message
        && fold::resolve(c, group_id, &id)?.is_some_and(|t| t.seq == seq)
    {
        drop_held_edits(c, group_id, &id, Some(&author), seq as i64, 0)?;
    }
    Ok(())
}

/// Wipes the text set aside of the edits of `target`: those of `author` (of anyone, without one) after `after` whose
/// provenance is `rank` or a less trusted one. For a deletion of the message that this device can check.
pub(super) fn drop_held_edits(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    target: &[u8],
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
            target,
            author.map(|a| a.as_slice()),
            after,
            rank
        ],
    )?;
    Ok(())
}

/// Whether the removal of `seq` is one this device could not check.
pub(super) fn is_unverified(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM app_removal_unverified WHERE group_id=?1 AND seq=?2)",
        params![group_id.as_slice(), seq as i64],
        |r| r.get(0),
    )?)
}

/// Ends the unverified removal of `seq`, for a deletion this device can check. Answers whether there was one.
pub(super) fn forget_unverified(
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

/// For the deleted marker just stored at `seq`: when its removal is unverified, the edits that came before it are set
/// aside as [`hide`] does, and none of it goes to the archive.
pub(super) fn keep_unverified_local(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<(), StorageError> {
    if !is_unverified(c, group_id, seq)? {
        return Ok(());
    }
    hold(c, group_id, seq)?;
    blank(c, group_id, seq, true)?;
    c.execute(
        "UPDATE app_messages SET archived=1 WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
    )?;
    Ok(())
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
    Ok(())
}

pub(super) fn is_tombstoned(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    Ok(c.query_row(
        "SELECT 1 FROM app_removal_tombstones WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
        |_| Ok(1_i64),
    )
    .optional()?
    .is_some())
}
