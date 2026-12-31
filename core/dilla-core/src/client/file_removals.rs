//! Files that a moderator removed from a message, which stays (protocol/10 § Removing files of a message).
//!
//! The feed's reader is that of the message feed (`removals`). An entry only leaves marks here, one for each file it names,
//! and nothing of the message changes: its stored envelope keeps its commitment, so the message can still be reported.
//! What a mark covers is worked out when a message is read, from the rows the store holds then. So the entry, the message,
//! its repeats and their copies can come in any order.

use super::error::E_FILE_REMOVED;
use super::fold::stored_blob_ids;
use super::removals::{self, Claim, FeedProof, Rechecked, RemovalFeedEntry};
use super::{ClientCore, ClientError};
use crate::bot::{CodecError, FileRemovalProof};
use crate::mls::StorageError;
use rusqlite::params;
use std::collections::BTreeMap;

impl FeedProof for FileRemovalProof {
    const CURSOR: &'static str = "app_file_removal_cursor";
    const ENTRIES: &'static str = "app_file_removal_entries";
    const UNCHECKED: &'static str = "EXISTS(SELECT 1 FROM app_file_removals f INDEXED BY app_file_removals_by_target \
         WHERE f.group_id=e.group_id AND f.target_seq=e.seq AND f.revision=e.revision AND f.verified=0)";

    fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        FileRemovalProof::decode(bytes)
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
        _own_user: &[u8; 16],
    ) -> Result<(), StorageError> {
        let mut mark = c.prepare_cached(
            "INSERT INTO app_file_removals(group_id,blob_id,target_seq,revision,verified) VALUES(?1,?2,?3,?4,?5)",
        )?;
        for blob in &self.blob_ids {
            mark.execute(params![
                group_id.as_slice(),
                blob.as_slice(),
                self.target_seq as i64,
                revision,
                verified
            ])?;
        }
        Ok(())
    }

    fn settle(
        &self,
        c: &rusqlite::Connection,
        group_id: &[u8; 16],
        revision: i64,
        valid: bool,
        _own_user: &[u8; 16],
    ) -> Result<(), StorageError> {
        if valid {
            return self.verified_again(c, group_id, revision);
        }
        c.execute(
            "DELETE FROM app_file_removals WHERE group_id=?1 AND target_seq=?2 AND revision=?3",
            params![group_id.as_slice(), self.target_seq as i64, revision],
        )?;
        Ok(())
    }

    fn verified_again(
        &self,
        c: &rusqlite::Connection,
        group_id: &[u8; 16],
        revision: i64,
    ) -> Result<(), StorageError> {
        c.execute(
            "UPDATE app_file_removals SET verified=1 WHERE group_id=?1 AND target_seq=?2 AND revision=?3",
            params![group_id.as_slice(), self.target_seq as i64, revision],
        )?;
        Ok(())
    }
}

/// How a file of a message was removed. The numbers are the timeline's (0 is a file that is there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Removed {
    ByModerator = 1,
    /// This device could not check who removed it.
    Unchecked = 2,
}

/// The files that entries remove from the message at `seq`: those that name this row, or another type-0 row with its
/// message id and its sender, whatever became of that row. A verified entry outweighs one that could not be checked.
/// Nothing for a row that is no message, and none of the marks whose own row is not held.
pub(super) fn removed_files(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<BTreeMap<[u8; 32], Removed>, StorageError> {
    let mut marks = c.prepare_cached(
        "SELECT f.blob_id,MAX(f.verified) FROM app_file_removals f INDEXED BY app_file_removals_by_target \
         WHERE f.group_id=?1 AND f.target_seq IN ( \
         SELECT m.seq FROM app_messages m WHERE m.group_id=?1 AND m.seq=?2 AND m.type=0 \
         UNION SELECT t.seq FROM app_messages m JOIN app_messages t INDEXED BY app_messages_by_msg \
         ON t.group_id=m.group_id AND t.msg_id=m.msg_id AND t.type=0 AND t.sender_user=m.sender_user \
         WHERE m.group_id=?1 AND m.seq=?2 AND m.type=0) GROUP BY f.blob_id",
    )?;
    let rows = marks.query_map(params![group_id.as_slice(), seq as i64], |r| {
        let how = if r.get(1)? {
            Removed::ByModerator
        } else {
            Removed::Unchecked
        };
        Ok((r.get(0)?, how))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Those of `held` whose fetched copies are to go: a verified entry removes the file from a message this device holds, and
/// no message it shows in the channel still has it. The instance has one copy for a channel, so a client keeps one, too.
/// Whoever sent that message: an entry can name a file that the instance passed over, because somebody else uploaded it, and
/// that person's message goes on showing it.
fn copies_that_go(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    held: &[[u8; 32]],
) -> Result<Vec<[u8; 32]>, StorageError> {
    let mut marked = c.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM app_file_removals f JOIN app_messages m \
         ON m.group_id=f.group_id AND m.seq=f.target_seq AND m.type=0 \
         WHERE f.group_id=?1 AND f.blob_id=?2 AND f.verified=1)",
    )?;
    let mut going = Vec::new();
    for blob in held {
        if marked.query_row(params![group_id.as_slice(), blob.as_slice()], |r| r.get(0))? {
            going.push(*blob);
        }
    }
    let mut left = going.clone();
    each_showing(c, group_id, &going, Hidden::Skipped, |blob, _| {
        left.retain(|b| b != blob);
        true
    })?;
    Ok(left)
}

/// What becomes of the messages that an unverified removal only hides.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hidden {
    Counted,
    Skipped,
}

/// A message that shows a file.
pub(super) struct Showing {
    pub group: [u8; 16],
    pub seq: u64,
    pub sender: Option<[u8; 16]>,
}

/// Tells `found` of each message in the channel of `group_id` that shows one of `files`. A message that lost the file to a verified entry does not show it. In one pass, from the newest message, that
/// ends once `found` has answered for each file that it has enough of it.
pub(super) fn each_showing(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    files: &[[u8; 32]],
    hidden: Hidden,
    mut found: impl FnMut(&[u8; 32], &Showing) -> bool,
) -> Result<(), StorageError> {
    let mut wanted = files.to_vec();
    if wanted.is_empty() {
        return Ok(());
    }
    let mut channel = c.prepare_cached(
        "SELECT g.group_id FROM app_groups own JOIN app_groups g ON g.target_id=own.target_id AND g.kind=0 \
         WHERE own.group_id=?1",
    )?;
    let groups = channel
        .query_map([group_id.as_slice()], |r| r.get(0))?
        .collect::<Result<Vec<[u8; 16]>, _>>()?;
    let mut shown = c.prepare_cached(
        "SELECT m.seq,COALESCE(m.envelope,h.envelope),m.sender_user FROM app_messages m \
         LEFT JOIN app_removal_held h ON h.group_id=m.group_id AND h.seq=m.seq \
         WHERE m.group_id=?1 AND m.type=0 AND COALESCE(h.status,m.status)=0 AND (?2 OR h.seq IS NULL) \
         AND COALESCE(m.envelope,h.envelope) IS NOT NULL ORDER BY m.seq DESC",
    )?;
    for group in groups {
        let mut rows = shown.query(params![group.as_slice(), hidden == Hidden::Counted])?;
        while let Some(row) = rows.next()? {
            let mut ids = stored_blob_ids(row.get_ref(1)?.as_blob().unwrap_or_default());
            ids.retain(|id| wanted.contains(id));
            if ids.is_empty() {
                continue;
            }
            ids.sort_unstable();
            ids.dedup();
            let seq = row.get::<_, i64>(0)? as u64;
            let sender = row.get(2)?;
            let marks = removed_files(c, &group, seq)?;
            let by = Showing { group, seq, sender };
            for id in ids {
                if marks.get(&id) != Some(&Removed::ByModerator) && found(&id, &by) {
                    wanted.retain(|w| *w != id);
                }
            }
            if wanted.is_empty() {
                return Ok(());
            }
        }
    }
    Ok(())
}

impl ClientCore {
    /// The last revision of `group`'s feed of file removals that this device read, 0 before the first.
    pub fn file_removals_cursor(&self, group: &[u8; 16]) -> Result<u64, ClientError> {
        self.own()?;
        self.read(|c| removals::cursor::<FileRemovalProof>(c, group))
            .map(|revision| revision as u64)
    }

    /// Ingests a page of the feed of file removals, as [`Self::ingest_removals`] does one of messages, and answers the
    /// cursor. A stored entry that comes again as it is, and that this device can check now, applies as a verified one.
    /// Only after the signer's newest list was answered; until then use [`Self::ingest_unchecked_file_removal`] for a new
    /// entry and leave a stored one.
    pub fn ingest_file_removals(
        &mut self,
        group: &[u8; 16],
        entries: &[RemovalFeedEntry],
    ) -> Result<u64, ClientError> {
        removals::ingest::<FileRemovalProof>(self, group, entries, true)
    }

    /// Ingests the next entry as one whose signer cannot be checked, as [`Self::ingest_unchecked_removal`].
    pub fn ingest_unchecked_file_removal(
        &mut self,
        group: &[u8; 16],
        entry: &RemovalFeedEntry,
    ) -> Result<u64, ClientError> {
        removals::ingest::<FileRemovalProof>(self, group, std::slice::from_ref(entry), false)
    }

    /// Whether this device can check who made the file removal of `entry`, with what it trusts now.
    pub fn file_removal_verifies(
        &self,
        group: &[u8; 16],
        entry: &RemovalFeedEntry,
    ) -> Result<bool, ClientError> {
        removals::verifies::<FileRemovalProof>(self, group, entry)
    }

    /// The stored file removals after `after`, in feed order and at most `limit`, that this device could not check. For the
    /// second look the caller first reads the signer's newest list and then calls [`Self::recheck_file_removals`]; without an
    /// answer about the list it leaves them, since an older list that vouches settles nothing (protocol/10).
    pub fn unverified_file_removals(
        &self,
        group: &[u8; 16],
        after: u64,
        limit: u32,
    ) -> Result<Vec<RemovalFeedEntry>, ClientError> {
        removals::unverified::<FileRemovalProof>(self, group, after, limit)
    }

    /// [`Self::recheck_removals`] for the removals of files.
    pub fn recheck_file_removals(
        &mut self,
        group: &[u8; 16],
        actor: &[u8; 16],
        after: u64,
        upto: u64,
    ) -> Result<Rechecked, ClientError> {
        removals::recheck::<FileRemovalProof>(self, group, actor, after, upto)
    }

    /// Those of `held`, the files of `group`'s channel the caller has fetched copies of, whose copies it now deletes. To be
    /// asked after each read of the feed and after messages arrive: a mark waits for its message.
    pub fn removed_copies(
        &self,
        group: &[u8; 16],
        held: &[[u8; 32]],
    ) -> Result<Vec<[u8; 32]>, ClientError> {
        self.own()?;
        self.read(|c| copies_that_go(c, group, held))
    }

    /// How each of `files` was removed from the message at `seq`: the timeline's numbers, 0 for one that nothing removes.
    pub fn file_states(
        &self,
        group: &[u8; 16],
        seq: u64,
        files: &[[u8; 32]],
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let marks = self.read(|c| removed_files(c, group, seq))?;
        let number = |file| marks.get(file).map_or(0, |how| *how as u8);
        Ok(files.iter().map(number).collect())
    }

    /// Refuses a file that was removed from the message at `seq`.
    pub(super) fn check_file(
        &self,
        group: &[u8; 16],
        seq: u64,
        blob: &[u8; 32],
    ) -> Result<(), ClientError> {
        match self.read(|c| removed_files(c, group, seq))?.get(blob) {
            None => Ok(()),
            Some(Removed::ByModerator) => Err(ClientError::new(E_FILE_REMOVED, "")),
            Some(Removed::Unchecked) => Err(ClientError::new(E_FILE_REMOVED, "not checked")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::archive::{Entry, restore_entry};
    use super::super::messages::{STATUS_OK, StoredMessage, insert_message, refold_insert};
    use super::super::removals::{claim_here, verify_entry_with_list};
    use super::*;
    use crate::envelope::{Attachment, Envelope, EnvelopeType};
    use crate::identity::{DeviceEntry, DeviceList, DeviceListUnsigned, Tier};
    use crate::ids::{CommunityId, DeviceId, MsgId, UserId};
    use ed25519_dalek::{Signature, VerifyingKey};
    use std::sync::{Arc, Mutex};

    const G: [u8; 16] = [0x11; 16];
    const CHANNEL: [u8; 16] = [0x22; 16];
    const AUTHOR: [u8; 16] = [0x33; 16];
    const DEVICE: [u8; 16] = [0x34; 16];
    const OTHER: [u8; 16] = [0x35; 16];
    const ME: [u8; 16] = [0x44; 16];
    const ID: [u8; 16] = [0x55; 16];
    const GONE: [u8; 32] = [0x61; 32];
    const STAYS: [u8; 32] = [0x62; 32];
    /// The same envelope shared by a member, live, and from the archive.
    const ROWS: [u64; 3] = [9, 10, 11];
    /// Another member's message with the same id and the same file.
    const ANOTHERS: u64 = 12;
    const EDIT: u64 = 13;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Event {
        Row(u64),
        /// The feed's entry, for the row at this seq.
        Feed {
            seq: u64,
            verified: bool,
        },
        /// The second look at that entry, which can check it now.
        Again(u64),
    }
    use Event::*;

    fn proof(seq: u64) -> FileRemovalProof {
        FileRemovalProof {
            request_id: MsgId::from_bytes([1; 16]),
            actor_user: UserId::from_bytes([2; 16]),
            actor_device: DeviceId::from_bytes([3; 16]),
            community_id: CommunityId::from_bytes([4; 16]),
            group_id: MsgId::from_bytes(G),
            target_seq: seq,
            blob_ids: vec![GONE],
            expires: 9,
        }
    }

    fn file(blob_id: [u8; 32]) -> Attachment {
        Attachment {
            blob_id,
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

    /// The row at `seq` arrives as the kind of row it is.
    fn arrive(c: &rusqlite::Connection, seq: u64) -> Result<(), StorageError> {
        let edit = seq == EDIT;
        let env = Envelope {
            v: 1,
            msg_id: MsgId::from_bytes(if edit { [0x56; 16] } else { ID }),
            kind: if edit {
                EnvelopeType::Edit
            } else {
                EnvelopeType::Message
            },
            thread_id: None,
            reply_to: edit.then(|| MsgId::from_bytes(ID)),
            body: "text".to_owned(),
            attachments: if edit {
                Vec::new()
            } else {
                vec![file(GONE), file(STAYS)]
            },
            previews: Vec::new(),
            k_f: [6; 32],
        };
        let bytes = env.encode().expect("envelope");
        let sender = if seq == ANOTHERS { OTHER } else { AUTHOR };
        if seq == ROWS[0] || seq == ROWS[2] {
            let shared = seq == ROWS[0];
            let entry = Entry {
                group_id: G,
                channel_id: CHANNEL,
                epoch: 1,
                seq,
                sender_user: Some(sender),
                sender_device: DEVICE,
                recv_ts: 1,
                envelope: Some(&bytes),
                provenance: if shared { 2 } else { 1 },
                shared_by: shared.then_some(OTHER),
            };
            return restore_entry(c, &entry).map(|_| ());
        }
        insert_message(
            c,
            &StoredMessage {
                group_id: &G,
                seq,
                epoch: 1,
                recv_ts: 1,
                status: STATUS_OK,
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
                body: &env.body,
                envelope: Some(&bytes),
                franking_tag: &[0; 32],
                mention: false,
            },
        )?;
        refold_insert(c, &G, seq, &env, &sender, &DEVICE, None)
    }

    fn open(conn: &Arc<Mutex<rusqlite::Connection>>) -> ClientCore {
        ClientCore::open(conn.clone()).expect("core")
    }

    fn run(core: &mut ClientCore, event: Event) {
        core.write(|_, u| {
            Ok(u.with_conn(|c| match event {
                Row(seq) => arrive(c, seq),
                Feed { seq, verified } => proof(seq).apply(c, &G, 1, verified, &ME),
                Again(seq) => proof(seq).verified_again(c, &G, 1),
            })?)
        })
        .expect("write");
    }

    /// Every row that arrived shows its files as the feed so far leaves them.
    fn check(core: &ClientCore, so_far: &[Event], what: &str) {
        let named = so_far.iter().find_map(|e| match e {
            Feed { seq, verified } => Some((*seq, *verified)),
            _ => None,
        });
        let again = so_far.iter().any(|e| matches!(e, Again(_)));
        // The entry waits for the row it names: until then nothing says which message that is.
        let how = named
            .filter(|(seq, _)| so_far.contains(&Row(*seq)))
            .map(|(_, verified)| {
                if verified || again {
                    Removed::ByModerator
                } else {
                    Removed::Unchecked
                }
            });
        for event in so_far {
            let Row(seq) = event else { continue };
            let marks = core.read(|c| removed_files(c, &G, *seq)).expect("marks");
            let expected = how.filter(|_| ROWS.contains(seq)).map(|how| (GONE, how));
            assert_eq!(marks, expected.into_iter().collect(), "{what}: row {seq}");
        }
    }

    fn orders(events: &[Event]) -> Vec<Vec<Event>> {
        if events.is_empty() {
            return vec![vec![]];
        }
        let mut all = Vec::new();
        for i in 0..events.len() {
            let mut rest = events.to_vec();
            let first = rest.remove(i);
            for mut order in orders(&rest) {
                order.insert(0, first);
                all.push(order);
            }
        }
        all
    }

    /// The message three times, live, restored and shared, its edit, another member's message with its id, and the entry
    /// that names any of the three: in every order, and with the store closed and opened in between.
    #[test]
    fn a_removed_file_stays_removed_in_any_order() {
        let mut runs = 0;
        for named in ROWS {
            let rows = [Row(ROWS[0]), Row(ROWS[1]), Row(ROWS[2])];
            let checked = Feed {
                seq: named,
                verified: true,
            };
            let unchecked = Feed {
                seq: named,
                verified: false,
            };
            let with = |more: &[Event]| [rows.as_slice(), more].concat();
            for order in [
                orders(&with(&[Row(EDIT), checked])),
                orders(&with(&[Row(ANOTHERS), checked])),
                orders(&with(&[unchecked, Again(named)])),
            ]
            .concat()
            {
                let at = |e| order.iter().position(|x| *x == e);
                if at(Again(named)).is_some_and(|again| Some(again) < at(unchecked)) {
                    continue;
                }
                let conn = Arc::new(Mutex::new(
                    rusqlite::Connection::open_in_memory().expect("sqlite"),
                ));
                let mut core = open(&conn);
                core.write(|_, u| {
                    Ok(u.with_conn(|c| {
                        c.execute(
                            "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(?1,0,?2,2)",
                            params![G.as_slice(), CHANNEL.as_slice()],
                        )?;
                        Ok(())
                    })?)
                })
                .expect("group");
                for step in 0..order.len() {
                    run(&mut core, order[step]);
                    check(&core, &order[..=step], &format!("{order:?} step {step}"));
                    // Each order opens the store again after one step, and together they do so after every step.
                    if step == runs % order.len() {
                        drop(core);
                        core = open(&conn);
                        check(
                            &core,
                            &order[..=step],
                            &format!("{order:?} reopened {step}"),
                        );
                    }
                }
                runs += 1;
            }
        }
        assert_eq!(runs, 3 * (120 + 120 + 60));
    }

    /// The second look at the message feed asks for the entries whose tombstone is still an unverified one.
    #[test]
    fn the_message_feed_answers_its_unverified_entries_too() {
        let conn = Arc::new(Mutex::new(
            rusqlite::Connection::open_in_memory().expect("sqlite"),
        ));
        let core = open(&conn);
        for revision in 1..=3 {
            let c = conn.lock().expect("lock");
            c.execute(
                "INSERT INTO app_removal_entries(group_id,revision,seq,proof,signature,accepted_at) \
                 VALUES(?1,?2,?2+10,x'01',zeroblob(64),1)",
                params![G.as_slice(), revision],
            )
            .expect("entry");
            if revision != 2 {
                c.execute(
                    "INSERT INTO app_removal_unverified(group_id,seq,revision) VALUES(?1,?2+10,?2)",
                    params![G.as_slice(), revision],
                )
                .expect("unverified");
            }
        }
        let after = |after| -> Vec<u64> {
            let owed = removals::unverified::<crate::bot::RemovalProof>(&core, &G, after, 9);
            owed.unwrap().iter().map(|e| e.revision).collect()
        };
        assert_eq!(after(0), [1, 3]);
        assert_eq!(after(1), [3]);
    }

    /// Each refused proof of the shared vectors is refused by the check it names, and by no earlier one.
    #[test]
    fn the_vectors_are_refused_for_the_reason_they_name() {
        let corpus: serde_json::Value =
            serde_json::from_str(include_str!("../../../../protocol/vectors/bot.json")).unwrap();
        let v = &corpus["file_removal"];
        let bytes = |x: &serde_json::Value| hex::decode(x.as_str().unwrap()).unwrap();
        let id = |name: &str| -> [u8; 16] { bytes(&v[name]).try_into().unwrap() };
        let number = |x: &serde_json::Value| -> u64 { x.as_str().unwrap().parse().unwrap() };
        let dsk_pub: [u8; 32] = bytes(&v["dsk_pub"]).try_into().unwrap();
        let list = DeviceList {
            unsigned: DeviceListUnsigned {
                v: 1,
                user_id: UserId::from_bytes(id("actor_user")),
                version: 1,
                prev_hash: [0; 32],
                entries: vec![DeviceEntry {
                    device_id: DeviceId::from_bytes(id("actor_device")),
                    dsk_pub,
                    tier: Tier::Native,
                    added_at: 1,
                    revoked_at: None,
                }],
            },
            sig_ssk: [0; 64],
        };
        let (group, community) = (id("group_id"), id("community_id"));
        let entry = |case: &serde_json::Value| RemovalFeedEntry {
            revision: 1,
            proof: bytes(&case["proof_hex"]),
            signature: bytes(&case["signature_hex"]).try_into().unwrap(),
            accepted_at: number(&case["accepted_at"]),
        };
        let accepted = |entry: &RemovalFeedEntry| {
            verify_entry_with_list::<FileRemovalProof>(&group, &community, entry, &list).is_ok()
        };
        for case in v["accepts"].as_array().unwrap() {
            assert!(accepted(&entry(case)), "{}", case["name"]);
        }
        for case in v["rejects"].as_array().unwrap() {
            let entry = entry(case);
            let decoded = FileRemovalProof::decode(&entry.proof);
            let placed = claim_here::<FileRemovalProof>(&group, &community, &entry).is_ok();
            let signed = decoded.as_ref().is_ok_and(|p| {
                VerifyingKey::from_bytes(&dsk_pub)
                    .unwrap()
                    .verify_strict(
                        &p.preimage().unwrap(),
                        &Signature::from_bytes(&entry.signature),
                    )
                    .is_ok()
            });
            let expected = match case["refused_by"].as_str().unwrap() {
                "proof" => (false, false, false),
                "context" => (true, false, true),
                "signature" => (true, true, false),
                other => panic!("a refusal this test does not know: {other}"),
            };
            assert_eq!(
                (decoded.is_ok(), placed, signed),
                expected,
                "{}",
                case["name"]
            );
            assert!(!accepted(&entry), "{}", case["name"]);
        }
    }
}
