//! Durable server-authoritative moderation removals.

use super::error::{E_CORE_INPUT, E_CORE_NOT_FOUND};
use super::fold;
use super::{ClientCore, ClientError};
use crate::bot::RemovalProof;
use crate::envelope::EnvelopeType;
use crate::identity::{CredentialIdentity, DeviceList};
use crate::ids::UserId;
use crate::mls::StorageError;
use ed25519_dalek::{Signature, VerifyingKey};
use rusqlite::{OptionalExtension, params};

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
                if *verified {
                    mark_matching_manual_evidence(c, group_id, proof)?;
                }
                apply_removal(c, group_id, proof.target_seq, rev, *verified, &own.user_id)?;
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

/// Applies the feed's entry `revision` for the message at `seq`. A later revision may repeat a target: the first tombstone
/// stays the authoritative one, and only a verified entry for a target hidden without a check still has something to do.
fn apply_removal(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    revision: i64,
    verified: bool,
    own_user: &[u8; 16],
) -> Result<(), StorageError> {
    let first = c.execute(
        "INSERT OR IGNORE INTO app_removal_tombstones(group_id,seq,revision) VALUES(?1,?2,?3)",
        params![group_id.as_slice(), seq as i64, revision],
    )? > 0;
    if !verified {
        return if first {
            hide(c, group_id, seq, revision)
        } else {
            Ok(())
        };
    }
    if first || forget_unverified(c, group_id, seq)? {
        delete_checked(c, group_id, seq, own_user, Edits::Anyones)?;
    }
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
    // A copy waiting for its sender's attested kind holds the decrypted entry: it goes too.
    c.execute(
        "DELETE FROM app_awaiting_kind WHERE group_id=?1 AND seq=?2",
        at,
    )?;
    let Some(row) = stored_target(c, group_id, seq)? else {
        return Ok(None);
    };
    // The deletions travel in the archive (ruling R55): a row that held anything is archived again.
    c.execute(
        "UPDATE app_messages SET archived=0 WHERE group_id=?1 AND seq=?2 AND status<>2",
        at,
    )?;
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
    wipe(c, group_id, seq)?;
    row.refold(c, group_id)?;
    super::search::index_fold(c, group_id, seq)?;
    Ok(Some(row.status != 2))
}

/// The one place that wipes a deleted message: the row at `seq` becomes a deleted one, and no text of it or of its
/// author's edits of it is left, in the rows, in a Bot's queue, set aside or waiting for the sender's list.
pub(super) fn wipe(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_messages SET status=2,body='',envelope=NULL,reason='',edit_body=NULL,edit_seq=0 WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
    )?;
    c.execute(
        "DELETE FROM app_pending_history WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
    )?;
    super::bot_events::suppress_source(c, group_id, seq as i64)?;
    if let Some(row) = stored_target(c, group_id, seq)?
        && let Some(id) = row.message(c, group_id, seq)?
        && let Some(author) = row.sender
    {
        super::bot_events::suppress_edits_of(c, group_id, &id, &author, Some(seq as i64))?;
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
    // What the row holds now replaces what was set aside of it before: a live message, of its archived copy.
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
    super::bot_events::suppress_source(c, group_id, row)?;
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
/// and [`forget_unverified`] may.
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

/// Ends the unverified removal of `seq`, for a deletion that counts and wipes the message in the same unit: a verified
/// removal, or the author's own delete ([`authors_delete`]). Answers whether there was one.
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

/// Whether a removal of `seq` that this device checked came before the message: nothing of it is stored.
pub(super) fn is_removed(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<bool, StorageError> {
    Ok(is_tombstoned(c, group_id, seq)? && !is_unverified(c, group_id, seq)?)
}

fn exists(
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
    Ok(())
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
    use super::super::archive::{Entry, restore_entry};
    use super::super::messages::{
        STATUS_DELETED, STATUS_OK, StoredMessage, insert_message, refold_insert,
    };

    use super::*;
    use crate::envelope::{Attachment, Envelope};
    use crate::ids::MsgId;
    use std::sync::{Arc, Mutex};

    const G: [u8; 16] = [0x11; 16];
    const CHANNEL: [u8; 16] = [0x22; 16];
    const AUTHOR: [u8; 16] = [0x33; 16];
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
        Verified,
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
                        provenance: 0,
                        shared_by: None,
                    };
                    return restore_entry(c, &entry, &own_list()).map(|_| ());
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
                Unverified(_) | Verified => {
                    self.revision += 1;
                    let revision = self.revision;
                    let named = if let Unverified(seq) = event { seq } else { T };
                    write(&mut self.core, |c| {
                        apply_removal(c, &G, named, revision, event == Verified, &ME)
                    });
                }
                Frame => {
                    self.deleted = true;
                    write(&mut self.core, |c| {
                        delete_checked(c, &G, T, &ME, Edits::Authors).map(|_| ())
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

    /// The signed list of the account that restores: it names no device.
    fn own_list() -> DeviceList {
        DeviceList {
            unsigned: crate::identity::DeviceListUnsigned {
                v: 1,
                user_id: UserId::from_bytes(ME),
                version: 1,
                prev_hash: [0; 32],
                entries: Vec::new(),
            },
            sig_ssk: [0; 64],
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
    /// Two kinds of order are excepted, each because the device cannot know:
    /// - `unheard`: `message.deleted` names a message that is not held, which leaves no trace. A copy the archive brings
    ///   later is then a message like any other, until a removal in the feed or the author's own delete names it.
    /// - `nameless`: the instance deleted the message before the device had it, and serves no content of a deleted message.
    ///   Its id never arrives, so nothing says whose edit the edit is: its text stays in the store. Nothing shows it.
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
                    let unheard = restored.0 && deletion == Frame && deleted_first;
                    let nameless =
                        !restored.0 && matches!(deletion, Frame | DeletedRow) && deleted_first;
                    let mut store = Store::from(restored);
                    let mut gone = false;
                    for event in &order {
                        store.run(*event);
                        gone |= *event == Unverified(T) || *event == deletion && !unheard;
                        if gone {
                            assert_ne!(store.message(), 0, "{order:?} after {event:?}");
                            assert_eq!(store.found(), 0, "{order:?} after {event:?}");
                        }
                    }
                    if unheard {
                        continue;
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
                }
            }
        }
        assert_eq!((runs, without_id, without_id_unmixed), (744, 96, 24));
    }

    /// The archive holds an entry for a row that is deleted here and has no id, and the entry gives it the id of another
    /// message, which is live. It may come from another member, who shared it; or name a sender, a device or an epoch that
    /// is not the row's; or be somebody else's message that repeats the id. The live message and its edit stay as they
    /// are in every order, and the deleted row gets no id. (An edit of a message that only such an entry could name
    /// keeps its text in the store, shown nowhere. That is the lesser harm.)
    #[test]
    fn an_archive_entry_with_the_id_of_a_live_message_changes_nothing() {
        const S: u64 = 5;
        const OTHER: [u8; 16] = [0x77; 16];
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Claim {
            Shared,
            Epoch,
            Device,
            KnownSender,
            OwnUnlistedDevice,
            Repeat,
        }
        let env = Envelope {
            msg_id: MsgId::from_bytes(ID),
            reply_to: None,
            v: 1,
            kind: EnvelopeType::Message,
            thread_id: None,
            body: "claimed".to_owned(),
            attachments: Vec::new(),
            previews: Vec::new(),
            k_f: [6; 32],
        };
        let bytes = env.encode().expect("envelope");
        let mut changed = Vec::new();
        for claim in [
            Claim::Shared,
            Claim::Epoch,
            Claim::Device,
            Claim::KnownSender,
            Claim::OwnUnlistedDevice,
            Claim::Repeat,
        ] {
            // The deleted row the instance served, or a removal in the feed of a message this device never held.
            for deletion in [DeletedRow, Verified, Unverified(S)] {
                // Without a row there is no epoch, device or sender to differ from.
                let needs_row = matches!(claim, Claim::Epoch | Claim::Device | Claim::KnownSender);
                if needs_row && deletion != DeletedRow {
                    continue;
                }
                for restored in [false, true] {
                    // `Frame` stands for the claim here.
                    for order in orders(&[Message, Edit, Frame]) {
                        let at = |e| order.iter().position(|x| *x == e).unwrap();
                        // A sender may give a message any id. Whoever used one first has it, so a repeat comes later.
                        if claim == Claim::Repeat && at(Frame) < at(Message) {
                            continue;
                        }
                        let mut store = Store::new(restored);
                        write(&mut store.core, |c| match deletion {
                            DeletedRow => {
                                let known = (claim == Claim::KnownSender).then_some(&OTHER);
                                let row = StoredMessage {
                                    sender_user: known,
                                    ..nothing_of(S)
                                };
                                insert_message(c, &row).map(|_| ())
                            }
                            _ => apply_removal(c, &G, S, 1, deletion == Verified, &ME),
                        });
                        for event in &order {
                            if *event != Frame {
                                store.run(*event);
                                continue;
                            }
                            let entry = Entry {
                                group_id: G,
                                channel_id: CHANNEL,
                                epoch: if claim == Claim::Epoch { 9 } else { 1 },
                                seq: S,
                                sender_user: Some(match claim {
                                    Claim::OwnUnlistedDevice => ME,
                                    Claim::Repeat => OTHER,
                                    _ => AUTHOR,
                                }),
                                sender_device: if claim == Claim::Device {
                                    OTHER
                                } else {
                                    DEVICE
                                },
                                recv_ts: 1,
                                envelope: Some(&bytes),
                                provenance: if claim == Claim::Shared { 2 } else { 0 },
                                shared_by: (claim == Claim::Shared).then_some(OTHER),
                            };
                            write(&mut store.core, |c| {
                                restore_entry(c, &entry, &own_list()).map(|_| ())
                            });
                        }
                        let live = store.count(
                            "SELECT COUNT(*) FROM app_messages WHERE seq=10 AND status=0 AND edit_body='zebra finch'",
                        );
                        let edit = store.count(
                            "SELECT COUNT(*) FROM app_messages WHERE seq=11 AND status=0 AND body='zebra finch'",
                        );
                        let named = store.count(
                            "SELECT COUNT(*) FROM app_messages WHERE seq=5 AND msg_id IS NOT NULL",
                        );
                        if (live, edit, named) != (1, 1, 0) {
                            changed.push(format!(
                                "{claim:?} after {deletion:?}, {order:?} restored {restored}: {:?}",
                                (live, edit, named)
                            ));
                        }
                    }
                }
            }
        }
        assert!(changed.is_empty(), "{changed:#?}");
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
        write(&mut store.core, |c| apply_removal(c, &G, 20, 3, true, &ME));
        assert_eq!(store.count(deleted), 1, "it goes with the last of the rows");
    }

    /// The archive names a hidden message first and the message then comes live: its text is set aside, not lost.
    #[test]
    fn a_hidden_message_that_comes_live_after_the_archives_copy_is_kept() {
        let mut store = Store::new(true);
        store.run(Unverified(T));
        store.run(Message);
        assert_eq!((store.message(), store.texts("app_removal_held")), (2, 0));
        store.restored = (false, false);
        store.run(Message);
        assert_eq!((store.message(), store.texts("app_removal_held")), (2, 1));
        store.run(Verified);
        let left = store.texts("app_messages") + store.texts("app_removal_held");
        assert_eq!((store.message(), left), (2, 0));
    }

    /// A repeat of a message, hidden, leaves the original and its edit as they are.
    #[test]
    fn a_hidden_repeat_leaves_the_originals_edit_alone() {
        let mut store = Store::new(false);
        store.run(Message);
        store.run(Edit);
        store.arrive(20, EnvelopeType::Message, TEXT);
        write(&mut store.core, |c| apply_removal(c, &G, 20, 1, false, &ME));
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
                restore_entry(c, &entry, &own_list()).map(|_| ())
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
                            apply_removal(c, &G, LATE, 1, false, &ME)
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
                    hidden |= *event == Unverified(T);
                    if hidden {
                        assert_ne!(store.message(), 0, "{order:?} after {event:?}");
                        assert_eq!(store.found(), 0, "{order:?} after {event:?}");
                    }
                }
                let what = format!("{order:?} restored {restored}");
                let late = order.iter().position(|e| *e == Message)
                    > order.iter().position(|e| *e == Unverified(T));
                assert_eq!(store.message(), 2, "{what}");
                assert_eq!(store.texts("app_messages"), 0, "{what}");
                // The archive brings back no text of a removed message; the archive still has it.
                let text = if restored && late { "" } else { TEXT };
                for (seq, text) in [(T, text), (E, EDITED)] {
                    let kept = format!(
                        "SELECT COUNT(*) FROM app_removal_held WHERE seq={seq} AND body='{text}'"
                    );
                    assert_eq!(store.count(&kept), 1, "{what}");
                }
            }
        }
    }
}
