//! The files of messages that this device removed as a moderator: the instance keeps their bytes until each message's files
//! are removed too (protocol/10 § Removing files of a message), which is asked for after the message is gone.
//!
//! A row for each file is written with the signed removal of the message, while the message still names its files: the instance's
//! `message.deleted` may blank it before the answer to the removal comes. They wait until the removal is accepted
//! (`tries_from` is 0 until then), in the transaction that takes note of that.
//!
//! The instance has one copy of a file for a channel, so another message that shows the file holds it back: one of the same
//! person. A file belongs to the author of the message (the instance takes no other), and no app of ours names somebody
//! else's, so a message of anybody else holds nothing.

use super::file_removals::{Hidden, each_showing};
use super::{ClientCore, ClientError, fold, groups::checked};
use crate::mls::StorageError;
use rusqlite::{OptionalExtension, params};
use std::collections::{BTreeMap, BTreeSet};

/// How long a file of a removed message is asked for, from the removal or from when nothing held the file any more.
const TRIES_SECS: i64 = 7 * 24 * 60 * 60;
/// The `tries_from` of a file that another message holds: its time has not begun.
const HELD: i64 = -1;

/// The files of one removed message that the instance may still have.
#[derive(Clone, PartialEq, Eq)]
pub struct QueuedFiles {
    pub group_id: [u8; 16],
    /// The removed message.
    pub seq: u64,
    pub files: Vec<[u8; 32]>,
}

/// Counts only.
impl core::fmt::Debug for QueuedFiles {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("QueuedFiles")
            .field("files", &self.files.len())
            .finish_non_exhaustive()
    }
}

/// Notes the files of the message at `seq`, whose removal is signed.
pub(super) fn note(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: i64,
) -> Result<(), StorageError> {
    let envelope: Option<Vec<u8>> = c
        .query_row(
            "SELECT envelope FROM app_messages WHERE group_id=?1 AND seq=?2 AND type=0",
            params![group_id.as_slice(), seq],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let files = envelope.as_deref().map(fold::stored_blob_ids);
    let mut add = c.prepare_cached(
        "INSERT OR IGNORE INTO app_file_removal_queue(group_id,seq,blob_id,tries_from) VALUES(?1,?2,?3,0)",
    )?;
    for file in files.unwrap_or_default() {
        add.execute(params![group_id.as_slice(), seq, file.as_slice()])?;
    }
    Ok(())
}

/// The instance accepted the removal of the message with the proof `request_id`, so its files are due.
pub(super) fn accepted(
    c: &rusqlite::Connection,
    request_id: &[u8; 16],
) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_file_removal_queue SET tries_from=e.created_at FROM app_manual_removal_evidence e \
         WHERE e.proof_request_id=?1 AND e.state=2 AND tries_from=0 \
         AND app_file_removal_queue.group_id=e.group_id AND app_file_removal_queue.seq=e.target_sequence",
        [request_id.as_slice()],
    )?;
    Ok(())
}

impl ClientCore {
    /// The files to remove at the instance, of messages whose removal by this device was accepted, the oldest first. Not
    /// those that another message of the same person still shows in the channel: they wait for that one. `now` is the
    /// instance's clock: what was asked for in vain for seven days, while nothing held it, is dropped, and so is what belongs
    /// to a removal that was refused.
    pub fn files_to_remove(&mut self, now: u64) -> Result<Vec<QueuedFiles>, ClientError> {
        self.own()?;
        let now = checked("now", now)?;
        self.write(|_, unit| {
            Ok(unit.with_conn(|c| {
                c.execute(
                    "DELETE FROM app_file_removal_queue WHERE tries_from=0 AND NOT EXISTS( \
                     SELECT 1 FROM app_manual_removal_evidence e WHERE e.group_id=app_file_removal_queue.group_id \
                     AND e.target_sequence=app_file_removal_queue.seq AND e.state<2)",
                    [],
                )?;
                let mut rows = c
                    .prepare(
                        "SELECT q.group_id,q.seq,q.blob_id,q.tries_from,m.sender_user FROM app_file_removal_queue q \
                         LEFT JOIN app_messages m ON m.group_id=q.group_id AND m.seq=q.seq WHERE q.tries_from!=0 \
                         ORDER BY q.tries_from,q.group_id,q.seq,q.blob_id",
                    )?
                    .query_map([], |r| {
                        Ok(Row {
                            group_id: r.get(0)?,
                            seq: r.get(1)?,
                            file: r.get(2)?,
                            tries_from: r.get(3)?,
                            author: r.get(4)?,
                            held: false,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                find_held(c, &mut rows)?;
                c.execute(
                    "DELETE FROM app_file_removal_queue WHERE tries_from!=0",
                    [],
                )?;
                let mut keep = c.prepare(
                    "INSERT INTO app_file_removal_queue(group_id,seq,blob_id,tries_from) VALUES(?1,?2,?3,?4)",
                )?;
                let mut due: Vec<QueuedFiles> = Vec::new();
                for row in rows {
                    let tries_from = match (row.held, row.tries_from) {
                        (true, _) => HELD,
                        (false, HELD) => now,
                        (false, from) => from,
                    };
                    if !row.held && tries_from < now.saturating_sub(TRIES_SECS) {
                        continue;
                    }
                    let (group, file) = (row.group_id.as_slice(), row.file.as_slice());
                    keep.execute(params![group, row.seq, file, tries_from])?;
                    if row.held {
                        continue;
                    }
                    let seq = row.seq as u64;
                    let same = |q: &&mut QueuedFiles| q.group_id == row.group_id && q.seq == seq;
                    match due.iter_mut().find(same) {
                        Some(q) => q.files.push(row.file),
                        None => due.push(QueuedFiles {
                            group_id: row.group_id,
                            seq,
                            files: vec![row.file],
                        }),
                    }
                }
                Ok(due)
            })?)
        })
    }

    /// Whether another message of the person who sent the one at `seq` shows `file` in the channel: the instance has one copy
    /// of it, which goes for both. A repeat of the message does not count, as the removal of a file covers it.
    pub fn file_shown_elsewhere(
        &self,
        group_id: &[u8; 16],
        seq: u64,
        file: &[u8; 32],
    ) -> Result<bool, ClientError> {
        self.own()?;
        self.read(|c| {
            let mut rows = c.prepare_cached(
                "SELECT t.seq FROM app_messages m JOIN app_messages t INDEXED BY app_messages_by_msg \
                 ON t.group_id=m.group_id AND t.msg_id=m.msg_id AND t.type=0 AND t.sender_user=m.sender_user \
                 WHERE m.group_id=?1 AND m.seq=?2 AND m.type=0",
            )?;
            let mut its_own = rows
                .query_map(params![group_id.as_slice(), seq as i64], |r| r.get(0))?
                .collect::<Result<Vec<i64>, _>>()?;
            its_own.push(seq as i64);
            let author: Option<[u8; 16]> = c
                .query_row(
                    "SELECT sender_user FROM app_messages WHERE group_id=?1 AND seq=?2",
                    params![group_id.as_slice(), seq as i64],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            let mut elsewhere = false;
            each_showing(c, group_id, &[*file], Hidden::Counted, |_, by| {
                let own = by.group == *group_id && its_own.contains(&(by.seq as i64));
                elsewhere |= !own && by.sender == author;
                elsewhere
            })?;
            Ok(elsewhere)
        })
    }

    /// Whether another message still holds a file of the one at `seq`, whose removal by this device was accepted: as the last
    /// [`Self::files_to_remove`] found it.
    pub fn files_held(&self, group_id: &[u8; 16], seq: u64) -> Result<bool, ClientError> {
        self.own()?;
        let seq = checked("seq", seq)?;
        self.read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM app_file_removal_queue WHERE group_id=?1 AND seq=?2 AND tries_from=?3)",
                params![group_id.as_slice(), seq, HELD],
                |r| r.get(0),
            )?)
        })
    }

    /// Takes `done` off the files of the message at `seq`: nothing is left to ask for them.
    pub fn files_removed(
        &mut self,
        group_id: &[u8; 16],
        seq: u64,
        done: &[[u8; 32]],
    ) -> Result<(), ClientError> {
        self.own()?;
        let seq = checked("seq", seq)?;
        self.write(|_, unit| {
            Ok(unit.with_conn(|c| {
                let mut gone = c.prepare_cached(
                    "DELETE FROM app_file_removal_queue WHERE group_id=?1 AND seq=?2 AND blob_id=?3",
                )?;
                for file in done {
                    gone.execute(params![group_id.as_slice(), seq, file.as_slice()])?;
                }
                Ok(())
            })?)
        })
    }
}

/// A file of a removed message, once the removal was accepted.
struct Row {
    group_id: [u8; 16],
    /// The removed message.
    seq: i64,
    file: [u8; 32],
    tries_from: i64,
    author: Option<[u8; 16]>,
    /// Another message by the author shows it.
    held: bool,
}

/// Marks the files that another message of the same author shows in the channel.
fn find_held(c: &rusqlite::Connection, rows: &mut [Row]) -> Result<(), StorageError> {
    let mut wanted: BTreeMap<[u8; 16], BTreeSet<[u8; 32]>> = BTreeMap::new();
    for row in rows.iter() {
        wanted.entry(row.group_id).or_default().insert(row.file);
    }
    for (group_id, files) in wanted {
        let files: Vec<_> = files.into_iter().collect();
        each_showing(c, &group_id, &files, Hidden::Counted, |file, by| {
            let mut enough = true;
            let same = rows
                .iter_mut()
                .filter(|r| r.group_id == group_id && r.file == *file);
            for row in same {
                let own = by.group == group_id && by.seq as i64 == row.seq;
                row.held |= !own && by.sender == row.author;
                enough &= row.held;
            }
            enough
        })?;
    }
    Ok(())
}
