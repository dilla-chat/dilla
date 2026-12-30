//! Edits whose message this device does not show: it was removed before this device had it, or never came. Nothing on the
//! device tells the two apart, so the text of such an edit must not reach another device, and a copy of it is not kept.

use super::archive::decode_entry;
use super::fold;
use super::messages::{STATUS_OK, refold_shape};
use super::schema::{meta_get, meta_put};
use super::{ClientCore, ClientError};
use crate::cbor::Decoder;
use crate::envelope::{Envelope, EnvelopeType};
use crate::mls::StorageError;
use rusqlite::{OptionalExtension, params};
use std::collections::BTreeSet;

/// What one step of [`ClientCore::drop_unlinked_step`] found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnlinkedEdits {
    /// Restored and shared edits removed.
    pub dropped: u64,
    /// Live edits that belong to no message shown here: kept, never shared or archived.
    pub kept: u64,
    /// The pass is not over.
    pub more: bool,
}

/// `app_meta`: the pass over the copied edits ([`ClientCore::drop_unlinked_step`]). [`NONE_OWED`], [`OWED`], or the group
/// and seq of the last edit a pass under way looked at. Without the key no pass was done yet.
const PASS: &str = "unlinked_edits";
const NONE_OWED: &[u8] = &[];
/// From the start.
const OWED: &[u8] = &[1];

/// The edits one step looks at: 4 ms of work, and about 30 ms when they all go, in an encrypted store of 100 000 messages.
const STEP_EDITS: usize = 32;

impl ClientCore {
    /// Removes the restored and the shared edits whose message this device does not show and does not wait for, a small
    /// part at a time, so that the store is not held for long. Call it again, with a pause, while it answers `more`; the
    /// next open goes on where the last one stopped.
    ///
    /// `None`: no pass is owed, which is one lookup. One is owed by a store that had none yet, and once a restore stored
    /// an edit or a copied edit lost its message ([`owe`]). An import of shared history removes such edits itself.
    ///
    /// Only when no restore is owed: until then an edit's message may be in a chunk that is still to come. Needs no
    /// identity.
    pub fn drop_unlinked_step(&mut self) -> Result<Option<UnlinkedEdits>, ClientError> {
        if self.read(|c| meta_get(c, PASS))?.as_deref() == Some(NONE_OWED) {
            return Ok(None);
        }
        Ok(Some(self.write(|_, u| Ok(u.with_conn(drop_step)?))?))
    }

    /// Every step that is owed, added up.
    #[cfg(test)]
    pub(super) fn drop_unlinked(&mut self) -> UnlinkedEdits {
        let mut all = UnlinkedEdits::default();
        while let Some(step) = self.drop_unlinked_step().expect("step") {
            all.dropped += step.dropped;
            all.kept += step.kept;
            if !step.more {
                break;
            }
        }
        all
    }
}

/// Notes that a pass is owed, from the start, also when one is under way.
pub(super) fn owe(c: &rusqlite::Connection) -> Result<(), StorageError> {
    if meta_get(c, PASS)?.as_deref() != Some(OWED) {
        meta_put(c, PASS, OWED)?;
    }
    Ok(())
}

/// [`owe`], when a copied edit that names `id` cannot count on `target`, what `id` resolves to now.
pub(super) fn owe_for(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    id: &[u8; 16],
    target: Option<&fold::Target>,
) -> Result<(), StorageError> {
    let shown = target.filter(|t| t.status == STATUS_OK);
    let left = c
        .prepare_cached(
            "SELECT 1 FROM app_messages INDEXED BY app_messages_by_reply WHERE group_id = ?1 AND reply_to = ?2 \
             AND type = 1 AND status = 0 AND provenance IN (1, 2) AND envelope IS NOT NULL \
             AND (?3 IS NULL OR sender_user IS NOT ?3 OR seq <= ?4) LIMIT 1",
        )?
        .query_row(
            params![
                group.as_slice(),
                id.as_slice(),
                shown.and_then(|t| t.sender_user.as_ref()).map(<[u8; 16]>::as_slice),
                shown.map(|t| t.seq as i64)
            ],
            |_| Ok(()),
        )
        .optional()?;
    if left.is_some() {
        owe(c)?;
    }
    Ok(())
}

/// One step of the pass, in the caller's write unit.
///
/// From the last edit of a group to its first: an edit makes only a later message a repeat (`fold::RESOLVE_SQL`), so no
/// edit that is still to be looked at gets a message by one that went before it.
fn drop_step(c: &rusqlite::Connection) -> Result<UnlinkedEdits, StorageError> {
    let mark = meta_get(c, PASS)?.unwrap_or_default();
    let (group, seq) = match mark.split_first_chunk::<16>() {
        Some((group, seq)) => (*group, seq.try_into().map(i64::from_be_bytes)),
        None => ([0xff; 16], Ok(i64::MAX)),
    };
    let seq =
        seq.map_err(|_| StorageError::Codec("app_meta unlinked_edits is malformed".into()))?;
    type Names = (Option<[u8; 16]>, Option<[u8; 16]>);
    let edits: Vec<([u8; 16], i64, i64, Names)> = c
        .prepare_cached(
            "SELECT group_id, seq, provenance, sender_user, reply_to FROM app_messages INDEXED BY app_messages_edits \
             WHERE type = 1 AND status = 0 AND envelope IS NOT NULL AND (group_id, seq) < (?1, ?2) \
             ORDER BY group_id DESC, seq DESC LIMIT ?3",
        )?
        .query_map(params![group.as_slice(), seq, STEP_EDITS as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, (r.get(3)?, r.get(4)?)))
        })?
        .collect::<Result<_, _>>()?;
    let copies: Vec<_> = edits
        .iter()
        .filter(|e| e.2 != 0)
        .map(|e| (e.0, e.1 as u64))
        .collect();
    let dropped = drop_among(c, &copies)?;
    let mut kept = 0;
    // After the copies are gone, since a message can become an edit's target by that.
    for (group, seq, _, names) in edits.iter().filter(|e| e.2 == 0) {
        let shown = match names {
            (Some(sender), Some(target)) => shown_target(c, group, *seq as u64, sender, target)?,
            _ => None,
        };
        kept += u64::from(shown.is_none());
    }
    // Last: what this step removed was judged, and owes nothing.
    let last = edits.last().filter(|_| edits.len() == STEP_EDITS);
    match last {
        Some((group, seq, ..)) => {
            meta_put(c, PASS, &[group.as_slice(), &seq.to_be_bytes()].concat())?;
        }
        None => meta_put(c, PASS, NONE_OWED)?,
    }
    Ok(UnlinkedEdits {
        dropped,
        kept,
        more: last.is_some(),
    })
}

/// The seq of the message that the edit at `seq` by `sender` names, when this device shows it and the edit can count on
/// it: `fold::resolve` answers it with status 0, the same author and a lower seq.
pub(super) fn shown_target(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    seq: u64,
    sender: &[u8; 16],
    target: &[u8; 16],
) -> Result<Option<u64>, StorageError> {
    Ok(fold::resolve(c, group, target)?
        .filter(|t| t.status == STATUS_OK && t.sender_user == Some(*sender) && t.seq < seq)
        .map(|t| t.seq))
}

/// A message by its group, author and id.
type Message = ([u8; 16], [u8; 16], [u8; 16]);

/// The messages that wait in `app_awaiting_kind` or `app_pending_history`, unseen: `(group, author, message id)`.
pub(super) fn waiting(c: &rusqlite::Connection) -> Result<BTreeSet<Message>, StorageError> {
    let mut found = waiting_in(c, Wait::Kind, "", &[])?;
    found.append(&mut waiting_in(c, Wait::List, "", &[])?);
    Ok(found)
}

/// What a message waits for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Wait {
    /// Its sender's attested kind (`app_awaiting_kind`).
    Kind,
    /// Its sender's device list (`app_pending_history`).
    List,
}

fn waiting_in(
    c: &rusqlite::Connection,
    wait: Wait,
    which: &str,
    values: &[&dyn rusqlite::ToSql],
) -> Result<BTreeSet<Message>, StorageError> {
    let from = match wait {
        Wait::Kind => "entry FROM app_awaiting_kind",
        Wait::List => "envelope FROM app_pending_history",
    };
    let mut q = c.prepare_cached(&format!("SELECT group_id, user_id, {from}{which}"))?;
    let mut rows = q.query(values)?;
    let mut found = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let bytes: Vec<u8> = row.get(2)?;
        let id = match wait {
            Wait::List => message_id(&bytes),
            Wait::Kind => {
                let mut d = Decoder::new(&bytes);
                // One the release cannot read is dropped by it, so it does not wait.
                decode_entry(&mut d)
                    .ok()
                    .filter(|_| d.finish().is_ok())
                    .and_then(|entry| entry.envelope.and_then(message_id))
            }
        };
        if let Some(id) = id {
            found.insert((row.get(0)?, row.get(1)?, id));
        }
    }
    Ok(found)
}

/// Ends the wait of the message at `seq`, which is deleted: what waited goes, and with it the shared edits of the message,
/// which no release settles any more.
pub(super) fn end_wait(
    c: &rusqlite::Connection,
    wait: Wait,
    group: &[u8; 16],
    seq: u64,
) -> Result<(), StorageError> {
    let at = params![group.as_slice(), seq as i64];
    let which = " WHERE group_id = ?1 AND seq = ?2";
    let waited = waiting_in(c, wait, which, at)?;
    let table = match wait {
        Wait::Kind => "app_awaiting_kind",
        Wait::List => "app_pending_history",
    };
    if wait == Wait::List {
        // The row of such a message has no id yet. With it, the deletion finds the live edits, those still to come too.
        for (_, author, id) in &waited {
            c.execute(
                "UPDATE app_messages SET msg_id = ?3, type = 0, sender_user = ?4 \
                 WHERE group_id = ?1 AND seq = ?2 AND msg_id IS NULL",
                params![
                    group.as_slice(),
                    seq as i64,
                    id.as_slice(),
                    author.as_slice()
                ],
            )?;
        }
    }
    c.execute(&format!("DELETE FROM {table}{which}"), at)?;
    let named = waited.into_iter().map(|(group, _, id)| (group, id));
    drop_shared_edits(c, &named.collect())
}

/// The id of the message in `envelope`, `None` for any other kind.
fn message_id(envelope: &[u8]) -> Option<[u8; 16]> {
    let env = Envelope::decode(envelope).ok()?;
    (env.kind == EnvelopeType::Message).then(|| *env.msg_id.as_bytes())
}

/// Removes, of the rows at `rows`, each copied edit (type 1, provenance 1 or 2, status 0, with an envelope) whose message
/// is neither shown here nor waiting. Answers how many. The row goes, so a later copy can come with its message. Every
/// row is judged before the first one goes: an edit can be what makes a later message a repeat (`fold::RESOLVE_SQL`).
pub(super) fn drop_among(
    c: &rusqlite::Connection,
    rows: &[([u8; 16], u64)],
) -> Result<u64, StorageError> {
    type Names = (Option<[u8; 16]>, Option<[u8; 16]>);
    let mut unlinked = Vec::new();
    {
        let mut edit = c.prepare_cached(
            "SELECT sender_user, reply_to FROM app_messages WHERE group_id = ?1 AND seq = ?2 \
             AND type = 1 AND provenance IN (1, 2) AND status = 0 AND envelope IS NOT NULL",
        )?;
        for (group, seq) in rows {
            let names: Option<Names> = edit
                .query_row(params![group.as_slice(), *seq as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            let Some((sender, target)) = names else {
                continue;
            };
            let shown = match (&sender, &target) {
                (Some(sender), Some(target)) => shown_target(c, group, *seq, sender, target)?,
                _ => None,
            };
            if shown.is_none() {
                unlinked.push((*group, *seq, sender, target));
            }
        }
    }
    if unlinked.is_empty() {
        return Ok(0);
    }
    let waiting = waiting(c)?;
    unlinked.retain(|(group, _, sender, target)| {
        !sender
            .zip(*target)
            .is_some_and(|(sender, target)| waiting.contains(&(*group, sender, target)))
    });
    let mut dropped = 0;
    let mut named = BTreeSet::new();
    for (group, seq, _, target) in unlinked {
        dropped += c.execute(
            "DELETE FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            params![group.as_slice(), seq as i64],
        )? as u64;
        named.extend(target.map(|id| (group, id)));
    }
    // Without the edit's row, a later message with that id may be the target now.
    for (group, id) in named {
        refold_shape(c, &group, (Some(1), None, Some(id)))?;
    }
    Ok(dropped)
}

/// [`drop_among`] of the shared edits of `messages`, `(group, message id)`, which waited and wait no longer. A restored
/// edit is left to the pass, since a restore may still bring its message.
pub(super) fn drop_shared_edits(
    c: &rusqlite::Connection,
    messages: &BTreeSet<([u8; 16], [u8; 16])>,
) -> Result<(), StorageError> {
    let mut edits = Vec::new();
    {
        let mut of = c.prepare_cached(
            "SELECT seq FROM app_messages INDEXED BY app_messages_by_reply WHERE group_id = ?1 \
             AND reply_to = ?2 AND type = 1 AND status = 0 AND provenance = 2",
        )?;
        for (group, id) in messages {
            let mut seqs = of.query(params![group.as_slice(), id.as_slice()])?;
            while let Some(row) = seqs.next()? {
                edits.push((*group, row.get::<_, i64>(0)? as u64));
            }
        }
    }
    drop_among(c, &edits)?;
    for (group, id) in messages {
        owe_for(c, group, id, fold::resolve(c, group, id)?.as_ref())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::account_kind::{AWAITING_RESTORED, AWAITING_SHARED, await_kind};
    use super::super::archive::{EntryFields, encode_entry};
    use super::*;
    use crate::ids::MsgId;
    use std::sync::{Arc, Mutex};

    const G: [u8; 16] = [0x11; 16];
    const CHANNEL: [u8; 16] = [0x22; 16];
    const AUTHOR: [u8; 16] = [0x33; 16];
    const OTHER: [u8; 16] = [0x44; 16];
    const ID: [u8; 16] = [0x55; 16];

    fn with<T>(
        core: &mut ClientCore,
        f: impl FnOnce(&rusqlite::Connection) -> Result<T, StorageError>,
    ) -> T {
        core.write(|_, u| -> Result<T, ClientError> { Ok(u.with_conn(f)?) })
            .expect("write")
    }

    fn store() -> ClientCore {
        let conn = rusqlite::Connection::open_in_memory().expect("sqlite");
        ClientCore::open(Arc::new(Mutex::new(conn))).expect("core")
    }

    /// A shared row; a message has the id `ID`, any other row names it.
    fn put(core: &mut ClientCore, seq: u64, kind: EnvelopeType, user: [u8; 16]) {
        let message = kind == EnvelopeType::Message;
        with(core, |c| {
            c.execute(
                "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,body,\
                 envelope,franking_tag,reply_to,provenance,shared_by) VALUES(?1,?2,1,1,0,?3,?3,?4,?5,'text',x'00',x'00',?6,2,?3)",
                params![
                    G.as_slice(),
                    seq as i64,
                    user.as_slice(),
                    if message { ID } else { [seq as u8; 16] }.as_slice(),
                    kind.as_u8(),
                    (!message).then_some(ID.as_slice())
                ],
            )?;
            Ok(())
        });
    }

    fn drop_rows(core: &mut ClientCore, seqs: &[u64]) -> u64 {
        let rows: Vec<_> = seqs.iter().map(|seq| (G, *seq)).collect();
        with(core, |c| drop_among(c, &rows))
    }

    fn seqs(core: &mut ClientCore) -> Vec<i64> {
        with(core, |c| {
            let mut q = c.prepare("SELECT seq FROM app_messages ORDER BY seq")?;
            Ok(q.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
        })
    }

    fn envelope(kind: EnvelopeType, id: [u8; 16]) -> Vec<u8> {
        let env = Envelope {
            msg_id: MsgId::from_bytes(id),
            reply_to: (kind != EnvelopeType::Message).then(|| MsgId::from_bytes([9; 16])),
            v: 1,
            kind,
            thread_id: None,
            body: "text".to_owned(),
            attachments: Vec::new(),
            previews: Vec::new(),
            k_f: [6; 32],
        };
        env.encode().expect("envelope")
    }

    /// A row that waits for its sender's attestation (`origin`), or for their list (`None`).
    fn wait(core: &mut ClientCore, origin: Option<i64>, seq: u64, user: [u8; 16], envelope: &[u8]) {
        with(core, |c| {
            let Some(origin) = origin else {
                c.execute(
                    "INSERT INTO app_pending_history(group_id,user_id,device_id,seq,ciphertext,envelope,sender_leaf,sender_credential) \
                     VALUES(?1,?2,?2,?3,x'00',?4,1,x'00')",
                    params![G.as_slice(), user.as_slice(), seq as i64, envelope],
                )?;
                return Ok(());
            };
            let entry = encode_entry(&EntryFields {
                group_id: &G,
                channel_id: &CHANNEL,
                epoch: 1,
                seq,
                sender_user: Some(&user),
                sender_device: &user,
                recv_ts: 1,
                envelope: Some(envelope),
                provenance: 0,
                shared_by: None,
            });
            await_kind(c, origin, &G, seq, &user, &entry, None, None)
        });
    }

    /// The first edit makes the message a repeat, so neither edit has a shown message. Without the first the message
    /// would be the second's, but both were judged by then. The message then has what else names it.
    #[test]
    fn every_edit_is_judged_before_the_first_goes() {
        for rows in [[5, 12], [12, 5]] {
            let mut core = store();
            put(&mut core, 5, EnvelopeType::Edit, AUTHOR);
            put(&mut core, 10, EnvelopeType::Message, AUTHOR);
            put(&mut core, 12, EnvelopeType::Edit, AUTHOR);
            put(&mut core, 13, EnvelopeType::ReactionAdd, OTHER);
            assert_eq!(drop_rows(&mut core, &rows), 2);
            assert_eq!(seqs(&mut core), [10, 13]);
            let reactions: i64 = with(&mut core, |c| {
                Ok(c.query_row("SELECT COUNT(*) FROM app_reactions", [], |r| r.get(0))?)
            });
            assert_eq!(reactions, 1);
        }
    }

    /// Only a copy of an edit goes: no live one, none that is deleted or holds nothing, and no other row.
    #[test]
    fn only_a_copied_edit_with_its_text_is_dropped() {
        let mut core = store();
        for seq in 1..=5 {
            put(&mut core, seq, EnvelopeType::Edit, AUTHOR);
        }
        put(&mut core, 6, EnvelopeType::ReactionAdd, AUTHOR);
        with(&mut core, |c| {
            c.execute_batch(
                "UPDATE app_messages SET provenance=1 WHERE seq=2; UPDATE app_messages SET provenance=0 WHERE seq=3; \
                 UPDATE app_messages SET status=2 WHERE seq=4; UPDATE app_messages SET envelope=NULL WHERE seq=5;",
            )?;
            Ok(())
        });
        assert_eq!(drop_rows(&mut core, &[1, 2, 3, 4, 5, 6, 7]), 2);
        assert_eq!(seqs(&mut core), [3, 4, 5, 6]);
    }

    /// An edit stays with its own author's message, shown or waiting, and goes with another member's.
    #[test]
    fn an_edit_belongs_to_its_authors_message_alone() {
        for (author, dropped) in [(AUTHOR, 0), (OTHER, 1)] {
            let mut core = store();
            put(&mut core, 1, EnvelopeType::Message, author);
            put(&mut core, 2, EnvelopeType::Edit, AUTHOR);
            assert_eq!(drop_rows(&mut core, &[2]), dropped, "shown");

            for origin in [Some(AWAITING_RESTORED), Some(AWAITING_SHARED), None] {
                let mut core = store();
                put(&mut core, 2, EnvelopeType::Edit, AUTHOR);
                let message = envelope(EnvelopeType::Message, ID);
                wait(&mut core, origin, 1, author, &message);
                assert_eq!(drop_rows(&mut core, &[2]), dropped, "{origin:?}");
            }
        }
    }

    /// What waits is told by the envelope: a row that is no message, or that cannot be read, is none.
    #[test]
    fn only_messages_wait() {
        let mut core = store();
        let message = envelope(EnvelopeType::Message, ID);
        wait(&mut core, Some(AWAITING_SHARED), 1, AUTHOR, &message);
        wait(&mut core, Some(AWAITING_SHARED), 2, AUTHOR, &[0]);
        wait(&mut core, None, 3, OTHER, &message);
        let edit = envelope(EnvelopeType::Edit, [7; 16]);
        wait(&mut core, None, 4, OTHER, &edit);
        wait(&mut core, None, 5, OTHER, &[0]);
        let found = with(&mut core, waiting);
        assert_eq!(found, BTreeSet::from([(G, AUTHOR, ID), (G, OTHER, ID)]));
    }

    /// The steps that are owed until none is, and what they removed.
    fn steps(core: &mut ClientCore) -> (usize, u64) {
        let (mut steps, mut dropped) = (0, 0);
        while let Some(step) = core.drop_unlinked_step().expect("step") {
            steps += 1;
            dropped += step.dropped;
            assert!(steps < 20, "the pass ends");
        }
        (steps, dropped)
    }

    /// A store that no pass has seen, as an older client leaves it, owes one. After it, a start looks at one key.
    #[test]
    fn an_older_store_gets_one_pass_and_the_next_start_none() {
        let conn = Arc::new(Mutex::new(
            rusqlite::Connection::open_in_memory().expect("sqlite"),
        ));
        let mut core = ClientCore::open(conn.clone()).expect("core");
        put(&mut core, 2, EnvelopeType::Edit, AUTHOR);
        assert_eq!(steps(&mut core), (1, 1));
        drop(core);
        let mut core = ClientCore::open(conn).expect("core");
        assert_eq!(steps(&mut core), (0, 0));
    }

    /// The place a pass has come to is kept with what it removed: the next start goes on there.
    #[test]
    fn a_pass_that_is_cut_off_goes_on_at_the_next_start() {
        let conn = Arc::new(Mutex::new(
            rusqlite::Connection::open_in_memory().expect("sqlite"),
        ));
        let mut core = ClientCore::open(conn.clone()).expect("core");
        let last = 3 * STEP_EDITS as u64;
        put(&mut core, 1, EnvelopeType::Message, AUTHOR);
        // The last edit to be looked at is another member's, and the only one without its message.
        put(&mut core, 2, EnvelopeType::Edit, OTHER);
        for seq in 3..=last {
            put(&mut core, seq, EnvelopeType::Edit, AUTHOR);
        }
        let first = core.drop_unlinked_step().expect("step").expect("owed");
        assert_eq!((first.dropped, first.more), (0, true));
        drop(core);
        let mut core = ClientCore::open(conn).expect("core");
        assert_eq!(steps(&mut core), (2, 1));
        assert_eq!(seqs(&mut core).len() as u64, last - 1);
    }

    /// However many edits name one message, and wherever the steps part them, what goes is what one look at all would
    /// take: here the first edit makes the message a repeat, so every edit goes.
    #[test]
    fn the_edits_of_one_message_share_its_fate_across_steps() {
        let mut core = store();
        put(&mut core, 5, EnvelopeType::Edit, AUTHOR);
        put(&mut core, 10, EnvelopeType::Message, AUTHOR);
        for seq in 11..=(10 + 2 * STEP_EDITS as u64) {
            put(&mut core, seq, EnvelopeType::Edit, AUTHOR);
        }
        assert_eq!(steps(&mut core), (3, 2 * STEP_EDITS as u64 + 1));
        assert_eq!(seqs(&mut core), [10]);
    }

    /// A shared message is replaced by the live row of its seq, which is another one: the shared edit has none now, also
    /// when another member's message has the same id.
    #[test]
    fn a_message_that_goes_while_its_edit_stays_owes_a_pass() {
        for repeated in [false, true] {
            message_goes_while_its_edit_stays(repeated);
        }
    }

    fn message_goes_while_its_edit_stays(repeated: bool) {
        let mut core = store();
        if repeated {
            put(&mut core, 2, EnvelopeType::Message, OTHER);
        }
        put(&mut core, 1, EnvelopeType::Message, AUTHOR);
        put(&mut core, 3, EnvelopeType::Edit, AUTHOR);
        assert_eq!(steps(&mut core), (1, 0));
        with(&mut core, |c| {
            super::super::messages::insert_message(
                c,
                &super::super::messages::StoredMessage {
                    group_id: &G,
                    seq: 1,
                    epoch: 1,
                    recv_ts: 1,
                    status: STATUS_OK,
                    reason: "",
                    sender_user: Some(&AUTHOR),
                    sender_device: &AUTHOR,
                    sender_leaf: Some(1),
                    sender_sig_key: None,
                    sender_kind: Some(0),
                    sender_tier: None,
                    msg_id: Some(&[0x66; 16]),
                    ty: Some(0),
                    reply_to: None,
                    thread_id: None,
                    body: "live",
                    envelope: Some(&[0]),
                    franking_tag: &[0; 32],
                    mention: false,
                },
            )
        });
        assert_eq!(steps(&mut core), (1, 1), "repeated: {repeated}");
        assert!(!seqs(&mut core).contains(&3));
    }

    /// An edit stays while its message waits. The end of the wait removes a shared edit itself, and owes a pass for a
    /// restored one, since a restore may still bring the message.
    #[test]
    fn a_wait_that_ends_without_the_message_owes_a_pass() {
        for wait_for in [Some(AWAITING_RESTORED), Some(AWAITING_SHARED), None] {
            let mut core = store();
            put(&mut core, 2, EnvelopeType::Edit, AUTHOR);
            with(&mut core, |c| {
                c.execute("UPDATE app_messages SET provenance=1,shared_by=NULL", [])?;
                Ok(())
            });
            let message = envelope(EnvelopeType::Message, ID);
            wait(&mut core, wait_for, 1, AUTHOR, &message);
            assert_eq!(steps(&mut core), (1, 0), "{wait_for:?}");
            assert_eq!(steps(&mut core), (0, 0), "a wait owes nothing");
            let kind = wait_for.map_or(Wait::List, |_| Wait::Kind);
            with(&mut core, |c| end_wait(c, kind, &G, 1));
            assert_eq!(steps(&mut core), (1, 1), "{wait_for:?}");

            // The same when the kind that the sender's attestation names refuses the message.
            if kind == Wait::Kind {
                put(&mut core, 2, EnvelopeType::Edit, AUTHOR);
                wait(&mut core, wait_for, 1, AUTHOR, &message);
                with(&mut core, |c| {
                    super::super::account_kind::take_awaiting(c, &AUTHOR, 1..=2)
                });
                assert_eq!(steps(&mut core), (1, 1), "{wait_for:?}");
            }
        }
    }
}
