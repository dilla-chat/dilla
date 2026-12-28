//! The fold of envelope types 1..6 onto their targets (protocol/04 § Semantics; L-CORE-33).
//! Derived rows are recomputed in the caller's storage unit; nothing here refuses.

use super::wire;
use crate::cbor::{CborError, decode_strict};
use crate::envelope::{Envelope, EnvelopeType};
use crate::mls::StorageError;
use rusqlite::{OptionalExtension, params};
use std::sync::LazyLock;

pub(super) struct FoldTrigger {
    pub seq: u64,
    pub ty: u8,
    pub sender_user: [u8; 16],
    pub sender_device: [u8; 16],
}

pub(super) struct Target {
    pub seq: u64,
    pub status: i64,
    pub sender_user: Option<[u8; 16]>,
    pub shown_body: String,
    /// 0 live, 1 restored, 2 shared: a fold row counts only at this rank or a more trusted one
    /// (`provenance <=`, ruling R52), so restored or shared history never changes a more trusted
    /// target.
    pub provenance: i64,
}

/// The target of `msg_id`: the earliest type-0 row with it, shown or deleted, unless a row of
/// lower seq already names it (a fold, or a reply's `reply_to`): that type 0 is a repeat of an
/// original this device does not hold (deleted before it was fetched, undecryptable, or sent
/// before this device joined), and a repeat is never a target (protocol/04 § Semantics, Target).
///
/// Part C wave 4 (T24, the parked T13 M5): the rule is applied by rank. A row is a repeat only
/// of a row at its own rank or a more trusted one (`provenance <=`: live 0, restored 1, shared
/// 2), and the most trusted candidate that is no repeat is the target, the earliest of its rank.
/// Restored or shared history at a lower seq so never makes a live message a repeat nor takes its
/// folds; with one rank only, this is the earliest candidate, as before. A deletion (status 2)
/// keeps its row's rank, so a deleted live row stays the target over any copy.
pub(super) const RESOLVE_SQL: &str = "SELECT m.seq, m.status, m.sender_user, COALESCE(m.edit_body, m.body), m.provenance FROM app_messages AS m INDEXED BY app_messages_by_msg WHERE m.group_id = ?1 AND m.msg_id = ?2 AND m.type = 0 AND m.status IN (0, 2) AND NOT EXISTS (SELECT 1 FROM app_messages AS e INDEXED BY app_messages_by_msg WHERE e.group_id = ?1 AND e.msg_id = ?2 AND e.type = 0 AND e.status IN (0, 2) AND e.seq < m.seq AND e.provenance <= m.provenance) AND NOT EXISTS (SELECT 1 FROM app_messages AS r INDEXED BY app_messages_by_pin WHERE r.group_id = ?1 AND r.reply_to = ?2 AND r.type IN (0, 1, 2, 3, 4, 5, 6) AND r.seq < m.seq AND r.provenance <= m.provenance) ORDER BY m.provenance, m.seq LIMIT 1";

pub(super) fn resolve(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    msg_id: &[u8; 16],
) -> Result<Option<Target>, StorageError> {
    c.prepare_cached(RESOLVE_SQL)?
        .query_row(params![group_id.as_slice(), msg_id.as_slice()], |r| {
            Ok(Target {
                seq: r.get::<_, i64>(0)? as u64,
                status: r.get(1)?,
                sender_user: r.get(2)?,
                shown_body: r.get(3)?,
                provenance: r.get(4)?,
            })
        })
        .optional()
        .map_err(Into::into)
}

/// The blob ids of a stored envelope's attachments, by structural walk (L-CORE-33 step 2,
/// FACTS-SECURITY-06): never `Envelope::decode`, never an error.
fn stored_blob_ids(envelope: &[u8]) -> Vec<[u8; 32]> {
    decode_strict(envelope, |d| {
        d.array(9)?;
        for _ in 0..6 {
            d.skip()?;
        }
        let n = d.array_len()?;
        let mut ids = Vec::new();
        for _ in 0..n {
            let m = d.array_len()?;
            if m == 0 {
                return Err(CborError::WrongArrayLen {
                    expected: 1,
                    actual: 0,
                });
            }
            ids.push(d.bytes_exact::<32>()?);
            for _ in 1..m {
                d.skip()?;
            }
        }
        d.skip()?;
        d.skip()?;
        Ok(ids)
    })
    .unwrap_or_default()
}

/// Records the purge of the message at `seq`: the blob ids come from its stored envelope, so this runs before the
/// envelope is blanked, in the same unit. `keep` are the files it leaves out.
fn record_purge(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    keep: &[[u8; 32]],
) -> Result<(), StorageError> {
    let envelope: Option<Vec<u8>> = c.query_row(
        "SELECT envelope FROM app_messages WHERE group_id = ?1 AND seq = ?2",
        params![group_id.as_slice(), seq as i64],
        |r| r.get(0),
    )?;
    let ids = envelope.as_deref().map(stored_blob_ids).unwrap_or_default();
    queue_purge(c, group_id, seq, ids, keep)
}

/// Queues the deletion of the files `ids` of the message at `seq`. A row already recorded stays as it is.
fn queue_purge(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    mut ids: Vec<[u8; 32]>,
    keep: &[[u8; 32]],
) -> Result<(), StorageError> {
    let g = group_id.as_slice();
    let channel_id: Vec<u8> = c
        .query_row(
            "SELECT target_id FROM app_groups WHERE group_id = ?1",
            [g],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| StorageError::Sqlite("app_groups row missing".into()))?;
    ids.retain(|id| !keep.contains(id));
    c.execute(
        "INSERT OR IGNORE INTO app_purges (group_id, seq, channel_id, blob_ids) VALUES (?1, ?2, ?3, ?4)",
        params![g, seq as i64, channel_id, wire::encode_blob_ids(&ids)],
    )?;
    Ok(())
}

/// The files that the shown rows of `user` with the message id `msg_id`, but for the one at `seq`, name: one envelope stored
/// twice is shown twice. A row that an unverified removal only hides counts as shown: it deletes no files.
fn files_of_repeats(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    msg_id: &[u8],
    user: &[u8; 16],
) -> Result<Vec<[u8; 32]>, StorageError> {
    let mut others = c.prepare_cached(
        "SELECT COALESCE(o.envelope, h.envelope) FROM app_messages AS o INDEXED BY app_messages_by_msg \
         LEFT JOIN app_removal_held AS h ON h.group_id = o.group_id AND h.seq = o.seq \
         WHERE o.group_id = ?1 AND o.msg_id = ?3 AND o.seq <> ?2 AND o.type = 0 AND o.sender_user = ?4 \
         AND COALESCE(h.status, o.status) = 0 AND COALESCE(o.envelope, h.envelope) IS NOT NULL",
    )?;
    let mut rows = others.query(params![
        group_id.as_slice(),
        seq as i64,
        msg_id,
        user.as_slice()
    ])?;
    let mut files = Vec::new();
    while let Some(row) = rows.next()? {
        files.extend(stored_blob_ids(&row.get::<_, Vec<u8>>(0)?));
    }
    Ok(files)
}

/// The purge record of a deletion that came from the instance (a moderator's removal, or its `message.deleted`): kept
/// when the row at `seq` is `user`'s own shown message, by any of their devices, since only the uploading user may
/// delete the files. Called before the row is blanked; a row already deleted records nothing, so a purge that is done
/// never comes back. A copy another member shared counts like any other: `history_import` stored it only because its
/// commitment, which covers the attachments, and its uploader equal the instance's own record, so a sharer alone
/// chooses neither the author nor the files.
///
/// Such a deletion names one row by its seq, so the files a repeat of the message still shows stay, and go with the last
/// of the rows. The author's own delete (a type 2) names the message id, which is all of them, and takes every file.
pub(super) fn record_own_purge(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    user: &[u8; 16],
) -> Result<(), StorageError> {
    let own: Option<Option<Vec<u8>>> = c
        .query_row(
            "SELECT msg_id FROM app_messages WHERE group_id = ?1 AND seq = ?2 AND type = 0 AND status = 0 \
             AND sender_user = ?3",
            params![group_id.as_slice(), seq as i64, user.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(msg_id) = own {
        let keep = match msg_id {
            Some(msg_id) => files_of_repeats(c, group_id, seq, &msg_id, user)?,
            None => Vec::new(),
        };
        record_purge(c, group_id, seq, &keep)?;
    }
    Ok(())
}

/// The same for a message `env` that `user` sent from this device and that was deleted at `seq` before this device had
/// stored it there: the outbox has the only list of its files.
pub(super) fn record_sent_purge(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    user: &[u8; 16],
    env: &Envelope,
) -> Result<(), StorageError> {
    if env.kind != EnvelopeType::Message {
        return Ok(());
    }
    let keep = files_of_repeats(c, group_id, seq, env.msg_id.as_bytes(), user)?;
    let ids = env.attachments.iter().map(|a| a.blob_id).collect();
    queue_purge(c, group_id, seq, ids, &keep)
}

/// The provenance of the row at `seq` (0 live, 1 restored, 2 shared); 0 when none is held.
fn row_rank(c: &rusqlite::Connection, group_id: &[u8; 16], seq: u64) -> Result<i64, StorageError> {
    Ok(c.query_row(
        "SELECT provenance FROM app_messages WHERE group_id = ?1 AND seq = ?2",
        params![group_id.as_slice(), seq as i64],
        |r| r.get(0),
    )
    .optional()?
    .unwrap_or(0))
}

pub(super) fn target_of(
    ty: Option<i64>,
    msg_id: Option<[u8; 16]>,
    reply_to: Option<[u8; 16]>,
) -> Option<[u8; 16]> {
    match ty {
        Some(0) => msg_id,
        Some(1..=6) => reply_to,
        _ => None,
    }
}

pub(super) fn excerpt(body: &str) -> String {
    body.chars()
        .take(120)
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .collect()
}

pub(super) enum FoldScope {
    Full,
    Edit,
    Delete { user: [u8; 16] },
    Reaction { user: [u8; 16], emoji: String },
    Pin,
}

pub(super) fn scope_of(ty: Option<i64>, sender_user: Option<[u8; 16]>, body: &str) -> FoldScope {
    match (ty, sender_user) {
        (Some(1), _) => FoldScope::Edit,
        (Some(2), Some(user)) => FoldScope::Delete { user },
        (Some(3 | 4), Some(user)) => FoldScope::Reaction {
            user,
            emoji: body.to_owned(),
        },
        (Some(5 | 6), _) => FoldScope::Pin,
        _ => FoldScope::Full,
    }
}

pub(super) const UNHELD_DELETERS: &str = "SELECT sender_user, MIN(provenance) FROM app_messages INDEXED BY app_messages_by_reply WHERE group_id = ?1 AND reply_to = ?2 AND type = 2 AND status = 0 AND sender_user IS NOT NULL GROUP BY sender_user";
pub(super) const BLANK_EDITS_OF: &str = "UPDATE app_messages INDEXED BY app_messages_by_reply SET body = '', envelope = NULL WHERE group_id = ?1 AND reply_to = ?2 AND type = 1 AND status = 0 AND sender_user = ?3 AND provenance >= ?4";
// The statements that read or blank the fold rows of a held target carry its seq as their last
// parameter: a fold counts only when it was sequenced after its target (`seq > target seq`). On a
// target never held (`AUTHOR_DELETED` there) there is no bound (`i64::MIN`).
pub(super) const AUTHOR_DELETED: &str = "SELECT 1 FROM app_messages INDEXED BY app_messages_by_reply WHERE group_id = ?1 AND reply_to = ?2 AND type = 2 AND sender_user = ?3 AND seq > ?4 AND status = 0 AND provenance <= ?5 LIMIT 1";
pub(super) const FIRST_UNHELD_DELETE: &str = "SELECT seq FROM app_messages INDEXED BY app_messages_by_reply WHERE group_id = ?1 AND reply_to = ?2 AND type = 2 AND sender_user = ?3 AND status = 0 AND provenance <= ?4 ORDER BY seq LIMIT 1";
pub(super) const BLANK_EDITS: &str = "UPDATE app_messages INDEXED BY app_messages_by_reply SET body = '', envelope = NULL WHERE group_id = ?1 AND reply_to = ?2 AND type = 1 AND sender_user = ?3 AND seq > ?4";
pub(super) const LATEST_EDIT: &str = "SELECT body, seq FROM app_messages INDEXED BY app_messages_by_reply WHERE group_id = ?1 AND reply_to = ?2 AND type = 1 AND sender_user = ?3 AND seq > ?4 AND status = 0 AND provenance <= ?5 ORDER BY seq DESC LIMIT 1";
/// `REACTION_KEY_SQL` over `column`: a reaction's fold key (wire 10, protocol/04 § Custom emoji).
pub(super) fn reaction_key_of(column: &str) -> String {
    crate::envelope::REACTION_KEY_SQL.replace("%c", column)
}

/// Reactions fold per user and key (`reaction_key`, ruling F11): each user's latest type 3 or 4
/// per key counts, and a type 3 keeps that user's own body.
pub(super) static REACTIONS_FULL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "INSERT INTO app_reactions (group_id, target, user_id, emoji, seq) SELECT ?1, ?2, u, b, s FROM (SELECT sender_user AS u, body AS b, type AS t, MAX(seq) AS s FROM app_messages INDEXED BY app_messages_by_reaction WHERE group_id = ?1 AND reply_to = ?2 AND seq > ?3 AND status = 0 AND provenance <= ?4 AND type IN (3, 4) AND sender_user IS NOT NULL GROUP BY sender_user, {}) WHERE t = 3",
        reaction_key_of("body")
    )
});
/// The user's latest type 3 or 4 of one key (`?4`, a `reaction_key`): its type, seq and body.
pub(super) static REACTION_PAIR: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT type, seq, body FROM app_messages INDEXED BY app_messages_by_reaction WHERE group_id = ?1 AND reply_to = ?2 AND sender_user = ?3 AND {} = ?4 AND seq > ?5 AND status = 0 AND provenance <= ?6 AND type IN (3, 4) ORDER BY seq DESC LIMIT 1",
        reaction_key_of("body")
    )
});
/// Drops the user's held reactions of one key (`?4`), whatever body each was written with.
static REACTION_DROP_KEY: LazyLock<String> = LazyLock::new(|| {
    format!(
        "DELETE FROM app_reactions WHERE group_id = ?1 AND target = ?2 AND user_id = ?3 AND {} = ?4",
        reaction_key_of("emoji")
    )
});
/// The latest pin (type 5) or unpin (6) of a target that counts: from any member while the group
/// has no known role view, else only from a sender the view allows `pin_messages` (bit 3) now.
/// An unauthorized 5 is ignored and an unauthorized 6 cannot unpin (protocol/04 § Semantics).
pub(super) const PIN_LATEST: &str = "SELECT seq, sender_user FROM app_messages INDEXED BY app_messages_by_pin WHERE group_id = ?1 AND reply_to = ?2 AND type = ?3 AND seq > ?4 AND status = 0 AND provenance <= ?5 \
    AND (NOT EXISTS (SELECT 1 FROM app_authority_known k WHERE k.group_id = ?1) \
         OR sender_user IN (SELECT a.user_id FROM app_authority a WHERE a.group_id = ?1 AND a.bit = 3)) \
    ORDER BY seq DESC LIMIT 1";

/// Recompute the portion covered by `scope`; inserted triggers touch bounded rows.
pub(super) fn refold(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    target: &[u8; 16],
    scope: &FoldScope,
    trigger: Option<&FoldTrigger>,
    own: Option<&super::Own>,
) -> Result<(), StorageError> {
    let g = group_id.as_slice();
    let id = target.as_slice();
    let Some(t) = resolve(c, group_id, target)? else {
        match (scope, trigger) {
            // With no target held, a delete blanks only edits at its own rank or a less trusted
            // one (ruling R52): shared history never blanks a restored or live edit.
            (FoldScope::Edit, Some(tr)) => {
                let rank = row_rank(c, group_id, tr.seq)?;
                let deleted = c
                    .query_row(
                        AUTHOR_DELETED,
                        params![g, id, tr.sender_user.as_slice(), i64::MIN, rank],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                if deleted {
                    c.execute("UPDATE app_messages SET body = '', envelope = NULL WHERE group_id = ?1 AND seq = ?2", params![g, tr.seq as i64])?;
                }
            }
            (FoldScope::Delete { user }, Some(tr)) => {
                let rank = row_rank(c, group_id, tr.seq)?;
                let first: Option<i64> = c
                    .query_row(
                        FIRST_UNHELD_DELETE,
                        params![g, id, user.as_slice(), rank],
                        |r| r.get(0),
                    )
                    .optional()?;
                if first == Some(tr.seq as i64) {
                    c.execute(BLANK_EDITS_OF, params![g, id, user.as_slice(), rank])?;
                    super::removals::drop_held_edits(
                        c,
                        group_id,
                        target,
                        Some(user),
                        i64::MIN,
                        rank,
                    )?;
                }
            }
            // A type 0 that is no target (a repeat) leaves every parked row as it is: its insert
            // writes only its own row (S1).
            (FoldScope::Full, None) | (FoldScope::Edit, None) => {
                let users: Vec<([u8; 16], i64)> = {
                    let mut q = c.prepare(UNHELD_DELETERS)?;
                    q.query_map(params![g, id], |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect::<Result<_, _>>()?
                };
                for (user, rank) in users {
                    c.execute(BLANK_EDITS_OF, params![g, id, user.as_slice(), rank])?;
                    super::removals::drop_held_edits(
                        c,
                        group_id,
                        target,
                        Some(&user),
                        i64::MIN,
                        rank,
                    )?;
                }
            }
            _ => {}
        }
        return super::unlinked::owe_for(c, group_id, target, None);
    };
    // A trigger sequenced before the target is no fold of it, and a type 0 other than the target
    // is a repeat: neither changes the target.
    if let Some(tr) = trigger
        && (tr.seq < t.seq || tr.ty == 0 && tr.seq != t.seq)
    {
        return Ok(());
    }
    let bound = t.seq as i64;
    let rank = t.provenance;
    if let FoldScope::Delete { user } = scope
        && t.sender_user != Some(*user)
    {
        return Ok(());
    }
    let author_deleted = if let Some(user) = t.sender_user {
        c.query_row(
            AUTHOR_DELETED,
            params![g, id, user.as_slice(), bound, rank],
            |_| Ok(()),
        )
        .optional()?
        .is_some()
    } else {
        false
    };
    // The author's own delete is one this device can check, so it takes over from an unverified removal. One that does
    // not count (dropped by the instance, or a less trusted copy) releases nothing.
    if t.status == 2
        && author_deleted
        && matches!(scope, FoldScope::Delete { .. } | FoldScope::Full)
        && super::removals::authors_delete(c, group_id, t.seq)?
    {
        return refold(c, group_id, target, scope, trigger, own);
    }
    if t.status == 2 && !matches!(scope, FoldScope::Full) {
        // An edit that comes later, whoever sent it, shares the message's fate. Its own row alone is written: the others
        // were when the message was.
        if let Some(tr) = trigger.filter(|tr| tr.ty == 1) {
            if super::removals::is_only_hidden(c, group_id, t.seq)? {
                super::removals::set_row_aside(c, group_id, tr.seq as i64, t.seq)?;
            } else {
                c.execute("UPDATE app_messages SET body = '', envelope = NULL WHERE group_id = ?1 AND seq = ?2", params![g, tr.seq as i64])?;
            }
        }
        return Ok(());
    }
    if t.status == 2 || author_deleted {
        // The purge record (L-CORE-33 step 2, task 3). Attacker: nothing is refused here. The record
        // is written only for this device's own type-2 envelope of its own user's status-0 message,
        // so no other member, and no other device of the same user, can make an honest device hold
        // a purge it did not send; a forged type 2 from another member stops at the author rule
        // above. The blob ids come from a structural walk that never fails, so a stored envelope
        // this build's decoder refuses can never make the own delete unconfirmable or stall
        // `group_apply` (FACTS-SECURITY-06).
        if let (Some(trigger), Some(own)) = (trigger, own)
            && trigger.ty == 2
            && trigger.sender_device == own.device_id
            && trigger.sender_user == own.user_id
            && t.sender_user == Some(own.user_id)
            && t.status == 0
        {
            record_purge(c, group_id, t.seq, &[])?;
        }
        // The rows of a message that is only hidden were set aside already.
        if !super::removals::is_only_hidden(c, group_id, t.seq)? {
            super::removals::wipe(c, group_id, t.seq)?;
        }
        c.execute(
            "DELETE FROM app_reactions WHERE group_id = ?1 AND target = ?2",
            params![g, id],
        )?;
        c.execute(
            "DELETE FROM app_pins WHERE group_id = ?1 AND target = ?2",
            params![g, id],
        )?;
        return Ok(());
    }
    if matches!(scope, FoldScope::Full | FoldScope::Edit) {
        let latest: Option<(String, i64)> = if let Some(user) = t.sender_user {
            c.query_row(
                LATEST_EDIT,
                params![g, id, user.as_slice(), bound, rank],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
        } else {
            None
        };
        c.execute("UPDATE app_messages SET edit_body = ?3, edit_seq = ?4 WHERE group_id = ?1 AND seq = ?2",
            params![g, t.seq as i64, latest.as_ref().map(|x| x.0.as_str()), latest.as_ref().map_or(0, |x| x.1)])?;
    }
    match scope {
        FoldScope::Full => {
            super::unlinked::owe_for(c, group_id, target, Some(&t))?;
            c.execute(
                "DELETE FROM app_reactions WHERE group_id = ?1 AND target = ?2",
                params![g, id],
            )?;
            c.execute(&REACTIONS_FULL, params![g, id, bound, rank])?;
        }
        FoldScope::Reaction { user, emoji } => {
            // Per user and key: the same id under another name is the same reaction, so the
            // user's held rows of the key go before the latest one is kept (`app_reactions` is
            // unique on the body, which would otherwise keep one row per name).
            let key = crate::envelope::reaction_key(emoji);
            let pair: Option<(i64, i64, String)> = c
                .query_row(
                    &REACTION_PAIR,
                    params![g, id, user.as_slice(), key, bound, rank],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            c.execute(&REACTION_DROP_KEY, params![g, id, user.as_slice(), key])?;
            if let Some((3, seq, body)) = pair {
                c.execute("INSERT INTO app_reactions (group_id, target, user_id, emoji, seq) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (group_id, target, user_id, emoji) DO UPDATE SET seq = excluded.seq", params![g, id, user.as_slice(), body, seq])?;
            }
        }
        _ => {}
    }
    if matches!(scope, FoldScope::Full | FoldScope::Pin) {
        let pin: Option<(i64, Option<[u8; 16]>)> = c
            .query_row(PIN_LATEST, params![g, id, 5, bound, rank], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let unpin: Option<i64> = c
            .query_row(PIN_LATEST, params![g, id, 6, bound, rank], |r| r.get(0))
            .optional()?;
        if let Some((seq, Some(user))) = pin
            && unpin.is_none_or(|s| seq > s)
        {
            c.execute("INSERT INTO app_pins (group_id, target, seq, by_user) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (group_id, target) DO UPDATE SET seq = excluded.seq, by_user = excluded.by_user", params![g, id, seq, user.as_slice()])?;
        } else {
            c.execute(
                "DELETE FROM app_pins WHERE group_id = ?1 AND target = ?2",
                params![g, id],
            )?;
        }
    }
    Ok(())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn plan(c: &rusqlite::Connection, sql: &str) -> String {
        let mut st = c
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .expect("prepare");
        let n = st.parameter_count();
        let nulls = std::iter::repeat_n(rusqlite::types::Null, n);
        let rows = st
            .query_map(rusqlite::params_from_iter(nulls), |r| r.get::<_, String>(3))
            .expect("plan");
        rows.map(|r| r.expect("detail"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The archive's columns (Part C wave 3) and the removal tables, which the fold's rank rule and the timeline read.
    fn provenance(c: &rusqlite::Connection) {
        c.execute_batch(
            "ALTER TABLE app_messages ADD COLUMN provenance INTEGER NOT NULL DEFAULT 0; \
             ALTER TABLE app_messages ADD COLUMN shared_by BLOB; \
             ALTER TABLE app_messages ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;",
        )
        .expect("provenance column");
        // Every open makes these (the fold and the timeline read which removals were not verified).
        c.execute_batch(super::super::schema::REMOVALS_SCHEMA)
            .expect("removals");
    }

    /// A store at app schema 5 (web3.7): the thread column and its index.
    fn v5(c: &rusqlite::Connection) {
        c.execute_batch(super::super::schema::MIGRATE_V4_TO_V5)
            .expect("thread column");
        c.execute_batch(super::super::schema::APP_INDEXES_V5)
            .expect("thread index");
    }

    #[test]
    fn every_fold_statement_is_an_index_search() {
        let c = rusqlite::Connection::open_in_memory().expect("open");
        c.execute_batch(super::super::schema::APP_SCHEMA)
            .expect("schema");
        provenance(&c);
        c.execute_batch(super::super::schema::APP_INDEXES_V3)
            .expect("indexes");
        c.execute_batch(super::super::schema::APP_AUTHORITY)
            .expect("authority");
        v5(&c);
        let cases: [(&str, &str, &str); 9] = [
            (
                "UNHELD_DELETERS",
                UNHELD_DELETERS,
                "(group_id=? AND reply_to=? AND type=?",
            ),
            (
                "BLANK_EDITS_OF",
                BLANK_EDITS_OF,
                "(group_id=? AND reply_to=? AND type=? AND sender_user=?)",
            ),
            (
                "AUTHOR_DELETED",
                AUTHOR_DELETED,
                "(group_id=? AND reply_to=? AND type=? AND sender_user=? AND seq>?)",
            ),
            (
                "FIRST_UNHELD_DELETE",
                FIRST_UNHELD_DELETE,
                "(group_id=? AND reply_to=? AND type=? AND sender_user=?)",
            ),
            (
                "BLANK_EDITS",
                BLANK_EDITS,
                "(group_id=? AND reply_to=? AND type=? AND sender_user=? AND seq>?)",
            ),
            (
                "LATEST_EDIT",
                LATEST_EDIT,
                "(group_id=? AND reply_to=? AND type=? AND sender_user=? AND seq>?)",
            ),
            (
                "REACTIONS_FULL",
                REACTIONS_FULL.as_str(),
                "(group_id=? AND reply_to=?",
            ),
            // Wire 10: a user's reactions of one key are a few rows, found per user (F11).
            (
                "REACTION_PAIR",
                REACTION_PAIR.as_str(),
                "(group_id=? AND reply_to=? AND sender_user=?)",
            ),
            (
                "PIN_LATEST",
                PIN_LATEST,
                "(group_id=? AND reply_to=? AND type=? AND seq>?)",
            ),
        ];
        for (name, sql, want) in cases {
            let p = plan(&c, sql);
            assert!(!p.contains("SCAN app_messages"), "{name} scans: {p}");
            assert!(
                p.contains("INDEX app_messages_by_"),
                "{name} uses no fold index: {p}"
            );
            assert!(p.contains(want), "{name} is not bounded by {want}: {p}");
        }
        let timeline = super::super::messages::timeline_sql();
        for (name, sql, search, forbidden) in [
            (
                "RESOLVE_SQL",
                RESOLVE_SQL,
                "SEARCH m USING INDEX app_messages_by_msg (group_id=? AND msg_id=?",
                "SEARCH m USING PRIMARY KEY (group_id=?)",
            ),
            (
                "TIMELINE_SQL",
                timeline.as_str(),
                "SEARCH e USING INDEX app_messages_by_msg (group_id=? AND msg_id=?",
                "SEARCH e USING PRIMARY KEY (group_id=?)",
            ),
        ] {
            let p = plan(&c, sql);
            assert!(
                p.contains(search),
                "{name} does not search by message id: {p}"
            );
            assert!(
                !p.contains(forbidden),
                "{name} scans the group primary key: {p}"
            );
            // The repeat rule, by rank (T24): one bounded probe per type for a lower-seq row
            // naming the id, and one for a lower-seq type 0 with it; each reads the probed row's
            // provenance, so neither index covers it.
            assert!(
                p.contains(
                    "SEARCH r USING INDEX app_messages_by_pin (group_id=? AND reply_to=? AND type=? AND seq<?)"
                ),
                "{name} does not bound the repeat check by seq: {p}"
            );
            assert!(
                p.contains(
                    "SEARCH e USING INDEX app_messages_by_msg (group_id=? AND msg_id=? AND seq<?)"
                ),
                "{name} does not bound the earlier-copy check by seq: {p}"
            );
            assert!(
                p.lines().all(|l| !l.starts_with("SCAN")),
                "{name} scans: {p}"
            );
        }
    }

    /// A delete that does not count (a shared copy of one, against a live message) releases no unverified removal; the
    /// author's own live delete does.
    #[test]
    fn only_a_delete_that_counts_releases_a_hidden_message() {
        let c = rusqlite::Connection::open_in_memory().expect("open");
        for sql in [
            super::super::schema::APP_SCHEMA,
            super::super::schema::APP_SCHEMA_V4,
            super::super::schema::APP_INDEXES_V3,
            super::super::schema::APP_AUTHORITY,
        ] {
            c.execute_batch(sql).expect("schema");
        }
        provenance(&c);
        v5(&c);
        let (group, author, target) = ([1u8; 16], [2u8; 16], [3u8; 16]);
        c.execute_batch(
            "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,franking_tag) \
             VALUES(x'01010101010101010101010101010101',5,0,0,2,x'02020202020202020202020202020202',zeroblob(16), \
             x'03030303030303030303030303030303',0,zeroblob(32)); \
             INSERT INTO app_removal_unverified VALUES(x'01010101010101010101010101010101',5,1); \
             INSERT INTO app_removal_held VALUES(x'01010101010101010101010101010101',5,5,0,'','kept',NULL,0,NULL,1); \
             INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,franking_tag, \
             reply_to,provenance) VALUES(x'01010101010101010101010101010101',6,0,0,0, \
             x'02020202020202020202020202020202',zeroblob(16),zeroblob(16),2,zeroblob(32), \
             x'03030303030303030303030303030303',2);",
        )
        .expect("rows");
        let state = |c: &rusqlite::Connection| -> (i64, i64, i64) {
            c.query_row(
                "SELECT status,(SELECT COUNT(*) FROM app_removal_unverified),(SELECT COUNT(*) FROM app_removal_held) \
                 FROM app_messages WHERE seq=5",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("the message")
        };
        let trigger = FoldTrigger {
            seq: 6,
            ty: 2,
            sender_user: author,
            sender_device: [0; 16],
        };
        let scope = FoldScope::Delete { user: author };
        for scope in [&scope, &FoldScope::Full] {
            refold(&c, &group, &target, scope, Some(&trigger), None).expect("fold");
            assert_eq!(state(&c), (2, 1, 1), "a shared delete of a live message");
        }
        c.execute("UPDATE app_messages SET provenance=0 WHERE seq=6", [])
            .expect("live");
        refold(&c, &group, &target, &scope, Some(&trigger), None).expect("fold");
        assert_eq!(state(&c), (2, 0, 0), "the author's own");
    }

    /// web3.7 TB1: the thread summary and the held-root exclusion of the main timeline, the thread
    /// reads and `threads` are index searches: the summary probes `app_messages_by_thread` by
    /// (group, thread, type) after the root's seq (fix round 1, I1), the exclusion and the
    /// first-root checks probe `app_messages_by_msg` by (group, msg id).
    #[test]
    fn the_timeline_plan_uses_the_thread_index() {
        let c = rusqlite::Connection::open_in_memory().expect("open");
        c.execute_batch(super::super::schema::APP_SCHEMA)
            .expect("schema");
        provenance(&c);
        c.execute_batch(super::super::schema::APP_INDEXES_V3)
            .expect("indexes");
        v5(&c);
        let summary = "SEARCH s USING INDEX app_messages_by_thread (group_id=? AND thread_id=? AND type=? AND seq>?";
        let (timeline, thread, root) = (
            super::super::messages::timeline_sql(),
            super::super::messages::thread_sql(),
            super::super::messages::thread_root_sql(),
        );
        let p = plan(&c, &timeline);
        assert!(
            p.contains(summary),
            "the summary does not search app_messages_by_thread: {p}"
        );
        assert!(
            p.contains(
                "SEARCH t USING INDEX app_messages_by_msg (group_id=? AND msg_id=? AND seq<?)"
            ),
            "the held-root exclusion does not search by message id: {p}"
        );
        for (name, sql, main) in [
            (
                "THREAD_SQL",
                thread.as_str(),
                "SEARCH m USING INDEX app_messages_by_thread (group_id=? AND thread_id=? AND type=? AND seq>?",
            ),
            (
                "THREAD_ROOT_SQL",
                root.as_str(),
                "SEARCH m USING INDEX app_messages_by_msg (group_id=? AND msg_id=?)",
            ),
            (
                "THREADS_SQL",
                super::super::messages::THREADS_SQL,
                "SEARCH x USING INDEX app_messages_by_thread (group_id=? AND thread_id>?)",
            ),
        ] {
            let p = plan(&c, sql);
            assert!(p.contains(main), "{name} is not bounded by its index: {p}");
            assert!(
                p.lines().all(|l| !l.starts_with("SCAN")
                    || l.starts_with("SCAN m") && name == "THREAD_ROOT_SQL"),
                "{name} scans: {p}"
            );
        }
        assert!(
            plan(&c, &thread).contains(summary),
            "THREAD_SQL's summary does not search app_messages_by_thread"
        );
    }

    /// Part C wave 4 (Task 22): a history envelope (7) or an opt-in (8) has no target and is no
    /// target, whatever its msg id: neither ever folds. Nor does wire 9's avatar record (9).
    #[test]
    fn history_and_opt_in_envelopes_never_fold() {
        use crate::envelope::EnvelopeType::{AvatarRecord, History, HistoryOptIn};
        for ty in [History, HistoryOptIn, AvatarRecord] {
            let ty = Some(i64::from(ty.as_u8()));
            assert_eq!(target_of(ty, Some([0x01; 16]), Some([0x02; 16])), None);
            assert_eq!(target_of(ty, Some([0x01; 16]), None), None);
        }
    }

    #[test]
    fn delete_scope_and_replayed_target_return_without_writing() {
        assert!(
            matches!(scope_of(Some(2), Some([9; 16]), ""), FoldScope::Delete { user } if user == [9; 16])
        );
        let c = rusqlite::Connection::open_in_memory().expect("open");
        c.execute_batch(super::super::schema::APP_SCHEMA)
            .expect("schema");
        provenance(&c);
        c.execute_batch(super::super::schema::APP_INDEXES_V3)
            .expect("indexes");
        c.execute_batch(super::super::schema::APP_AUTHORITY)
            .expect("authority");
        let group = [1u8; 16];
        let target = [2u8; 16];
        let author = [3u8; 16];
        let mallory = [9u8; 16];
        c.execute("INSERT INTO app_messages (group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,franking_tag) VALUES (?1,1,0,0,2,?2,?2,?3,0,?4)",
            params![group.as_slice(), author.as_slice(), target.as_slice(), [0u8; 32].as_slice()]).expect("target");
        let changes = c.total_changes();
        let tr = FoldTrigger {
            seq: 2,
            ty: 2,
            sender_user: mallory,
            sender_device: mallory,
        };
        refold(
            &c,
            &group,
            &target,
            &scope_of(Some(2), Some(mallory), ""),
            Some(&tr),
            None,
        )
        .expect("ignored delete");
        assert_eq!(c.total_changes(), changes);
        let replay = FoldTrigger {
            seq: 3,
            ty: 0,
            sender_user: author,
            sender_device: author,
        };
        refold(&c, &group, &target, &FoldScope::Full, Some(&replay), None).expect("replay");
        assert_eq!(c.total_changes(), changes);
    }

    /// Lead "fold spoofing" (2026-10-07): a member who repeats the msg id of an original this
    /// receiver does not hold (DS-deleted before it was fetched, pruned, or sent before a join)
    /// must not collect the reactions, the pin or the edits other users sent for the original. A
    /// type 0 whose msg id a held row of lower seq already names is a repeat and never a target,
    /// and a fold counts only for a target of lower seq.
    #[test]
    fn a_repeat_of_an_unheld_original_collects_no_earlier_fold() {
        let c = rusqlite::Connection::open_in_memory().expect("open");
        c.execute_batch(super::super::schema::APP_SCHEMA)
            .expect("schema");
        provenance(&c);
        c.execute_batch(super::super::schema::APP_INDEXES_V3)
            .expect("indexes");
        c.execute_batch(super::super::schema::APP_AUTHORITY)
            .expect("authority");
        let g = [1u8; 16];
        let x = [2u8; 16];
        let alice = [3u8; 16];
        let carol = [4u8; 16];
        let mallory = [9u8; 16];
        let tag = [0u8; 32];
        // seq 1: Alice's X, served to this receiver already deleted: no msg id, no sender.
        c.execute("INSERT INTO app_messages (group_id,seq,epoch,recv_ts,status,sender_device,franking_tag) VALUES (?1,1,0,0,2,?2,?3)",
            params![g.as_slice(), alice.as_slice(), tag.as_slice()]).expect("tombstone");
        // seq 2..7: Carol reacts and pins, Alice reacts, Mallory edits, Alice edits and deletes;
        // all name X, all parked.
        for (seq, ty, who, body) in [
            (2i64, 3i64, carol, "x"),
            (3, 5, carol, ""),
            (4, 3, alice, "x"),
            (5, 1, mallory, "edited before"),
            (6, 1, alice, "alice's edit"),
            (7, 2, alice, ""),
        ] {
            c.execute("INSERT INTO app_messages (group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,body,reply_to,franking_tag) VALUES (?1,?2,0,0,0,?3,?3,?4,?5,?6,?7,?8)",
                params![g.as_slice(), seq, who.as_slice(), [seq as u8; 16].as_slice(), ty, body, x.as_slice(), tag.as_slice()]).expect("fold row");
            let tr = FoldTrigger {
                seq: seq as u64,
                ty: ty as u8,
                sender_user: who,
                sender_device: who,
            };
            refold(
                &c,
                &g,
                &x,
                &scope_of(Some(ty), Some(who), body),
                Some(&tr),
                None,
            )
            .expect("parked fold");
        }
        // seq 8: Mallory repeats msg id X as a type 0. Its insert writes no row but its own (S1).
        c.execute("INSERT INTO app_messages (group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,body,franking_tag) VALUES (?1,8,0,0,0,?2,?2,?3,0,'new payment address',?4)",
            params![g.as_slice(), mallory.as_slice(), x.as_slice(), tag.as_slice()]).expect("repeat");
        let tr = FoldTrigger {
            seq: 8,
            ty: 0,
            sender_user: mallory,
            sender_device: mallory,
        };
        let changes = c.total_changes();
        refold(&c, &g, &x, &FoldScope::Full, Some(&tr), None).expect("repeat refold");
        assert_eq!(
            c.total_changes(),
            changes,
            "the repeat's refold writes nothing"
        );
        refold(&c, &g, &x, &FoldScope::Full, None, None).expect("full refold");
        let n = |sql: &str| -> i64 {
            c.query_row(sql, params![g.as_slice(), x.as_slice()], |r| r.get(0))
                .expect("count")
        };
        assert_eq!(
            n("SELECT COUNT(*) FROM app_reactions WHERE group_id = ?1 AND target = ?2"),
            0,
            "the repeat collects no reaction sent before it"
        );
        assert_eq!(
            n("SELECT COUNT(*) FROM app_pins WHERE group_id = ?1 AND target = ?2"),
            0,
            "the repeat collects no pin sent before it"
        );
        assert_eq!(
            n(
                "SELECT COUNT(*) FROM app_messages WHERE group_id = ?1 AND msg_id = ?2 AND edit_body IS NOT NULL"
            ),
            0,
            "the repeat takes no edit sent before it"
        );
        assert!(
            resolve(&c, &g, &x).expect("resolve").is_none(),
            "a type 0 whose msg id a lower-seq row names is never a target"
        );
    }
}
