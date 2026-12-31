//! A report's body (protocol/09 § Reports): one message leaves the core with the key that opens its commitment
//! (protocol/04 § Franking), and nothing else does. And the memory, on this device only, that a report was filed.

use super::error::{E_CORE_NOT_FOUND, E_CORE_STORAGE};
use super::groups::checked;
use super::{ClientCore, ClientError};
use crate::cbor::Encoder;
use crate::envelope::Envelope;
use crate::identity::sha256;
use crate::mls::StorageError;
use rusqlite::{OptionalExtension, params};

/// What a report of one message hands over: one body, or two for an edited message with files or previews, the edit
/// first. Each is the request of `POST /v1/reports`, `[group_id b16, seq uint, envelope bstr, k_f b32]`.
pub struct ReportBodies {
    pub bodies: Vec<Vec<u8>>,
}

/// Hand-written: a body is a message in the clear, with its keys.
impl core::fmt::Debug for ReportBodies {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ReportBodies")
            .field("bodies", &self.bodies.len())
            .finish()
    }
}

/// The message at `?2` as this device shows it: its envelope, and the seq and envelope of the edit whose text it shows.
/// A row that is deleted, hidden or not readable (yet) has another status, and only a message is of type 0. The fold
/// chose `edit_seq` (the author's latest edit that counts), and the join asks again that it is an edit of this message by
/// its author.
const SHOWN: &str = "SELECT m.envelope, e.seq, e.envelope FROM app_messages m LEFT JOIN app_messages e \
     ON e.group_id = m.group_id AND e.seq = m.edit_seq AND e.type = 1 AND e.status = 0 AND e.envelope IS NOT NULL \
     AND e.reply_to = m.msg_id AND e.sender_user = m.sender_user \
     WHERE m.group_id = ?1 AND m.seq = ?2 AND m.type = 0 AND m.status = 0 AND m.envelope IS NOT NULL";

/// What this device has where a report says that a message was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportedHere {
    /// The same envelope, and the message shows at `seq`: of an edit, its original. `edited`: it reads differently now.
    Same {
        seq: u64,
        /// The message its thread began with, when it shows in one: a reply to a message this device does not hold shows in the
        /// conversation itself.
        thread: Option<[u8; 16]>,
        edited: bool,
    },
    /// Its author or a moderator removed it.
    Removed,
    /// Something else is there.
    Differs,
    /// Nothing, or nothing that can be read.
    Absent,
}

/// A row as far as a comparison needs it.
struct Stored {
    kind: Option<i64>,
    status: i64,
    msg_id: Option<[u8; 16]>,
    envelope: Option<Vec<u8>>,
    edits: Option<[u8; 16]>,
    sender: Option<[u8; 16]>,
    edit_seq: i64,
}

/// A message under some id: the ids are their senders' own choice, so there may be more than one.
struct Original {
    seq: i64,
    status: i64,
    sender: Option<[u8; 16]>,
    edit_seq: i64,
}

fn no_message() -> ClientError {
    ClientError::new(E_CORE_NOT_FOUND, "no such message")
}

fn decoded(envelope: &[u8]) -> Result<Envelope, ClientError> {
    Envelope::decode(envelope)
        .map_err(|_| ClientError::new(E_CORE_STORAGE, "app_messages envelope does not decode"))
}

/// The stored bytes go out as they are: the instance recomputes the commitment from them.
fn body(group: &[u8; 16], seq: i64, stored: &[u8], envelope: &Envelope) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(4)
        .bytes(group)
        .uint(seq as u64)
        .bytes(stored)
        .bytes(&envelope.k_f);
    e.into_vec()
}

impl ClientCore {
    /// What a report of the message at `seq` hands over. An edited message is reported as it reads now, by its edit; an
    /// edit carries no files and no previews, so a message that has some goes too, or an edit could hide a bad file.
    /// `E_CORE_NOT_FOUND` unless this device shows the message: not for one that was removed, that is hidden or that
    /// waits, nor for the seq of anything else.
    pub fn report_bodies(&self, group: &[u8; 16], seq: u64) -> Result<ReportBodies, ClientError> {
        self.own()?;
        let seq = checked("seq", seq)?;
        type Shown = (Vec<u8>, Option<i64>, Option<Vec<u8>>);
        let shown: Option<Shown> = self.read(|c| {
            c.query_row(SHOWN, params![group.as_slice(), seq], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()
            .map_err(StorageError::from)
        })?;
        let (stored, edit_seq, edit) = shown.ok_or_else(no_message)?;
        let original = decoded(&stored)?;
        let mut bodies = Vec::with_capacity(2);
        if let (Some(edit_seq), Some(edit)) = (edit_seq, edit) {
            bodies.push(body(group, edit_seq, &edit, &decoded(&edit)?));
        }
        // Without the edit's row the message itself is all there is to hand over.
        if bodies.is_empty() || !original.attachments.is_empty() || !original.previews.is_empty() {
            bodies.push(body(group, seq, &stored, &original));
        }
        Ok(ReportBodies { bodies })
    }

    /// What this device has of the message that a report says was sent at `seq`, with an envelope whose SHA-256 is `digest`.
    /// `msg_id` is the message as its conversation shows it: of an edit (`edit`), the one it changed. All of them are the
    /// words of whoever answers for the report: only the same envelope at that very place is that message.
    pub fn reported_here(
        &self,
        group: &[u8; 16],
        seq: u64,
        msg_id: &[u8; 16],
        edit: bool,
        digest: &[u8; 32],
    ) -> Result<ReportedHere, ClientError> {
        self.own()?;
        let Ok(at) = i64::try_from(seq) else {
            return Ok(ReportedHere::Absent);
        };
        let row: Option<Stored> = self.read(|c| {
            c.query_row(
                "SELECT type,status,msg_id,envelope,reply_to,sender_user,edit_seq FROM app_messages \
                 WHERE group_id=?1 AND seq=?2",
                params![group.as_slice(), at],
                |r| {
                    Ok(Stored {
                        kind: r.get(0)?,
                        status: r.get(1)?,
                        msg_id: r.get(2)?,
                        envelope: r.get(3)?,
                        edits: r.get(4)?,
                        sender: r.get(5)?,
                        edit_seq: r.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(StorageError::from)
        })?;
        // `None`: the row holds no words any more, or none yet.
        let same = |r: &Stored| {
            let stored = r.envelope.as_deref().filter(|_| r.status == 0)?;
            Some(sha256(stored) == *digest)
        };
        if edit {
            return self.reported_edit(group, at, msg_id, row.map(|r| (same(&r), r)));
        }
        let Some(row) = row else {
            let removed = self.was_removed(group, seq, msg_id)?;
            return Ok(if removed {
                ReportedHere::Removed
            } else {
                ReportedHere::Absent
            });
        };
        if row.msg_id.is_some_and(|here| here != *msg_id) || row.kind.is_some_and(|k| k != 0) {
            return Ok(ReportedHere::Differs);
        }
        Ok(match same(&row) {
            Some(true) => self.reported_row(group, at, row.edit_seq != 0)?,
            Some(false) => ReportedHere::Differs,
            None if self.was_removed(group, seq, msg_id)? => ReportedHere::Removed,
            None => ReportedHere::Absent,
        })
    }

    fn reported_row(
        &self,
        group: &[u8; 16],
        seq: i64,
        edited: bool,
    ) -> Result<ReportedHere, ClientError> {
        let thread = self.read(|c| super::messages::shown_thread_root(c, group, seq as u64))?;
        Ok(ReportedHere::Same {
            seq: seq as u64,
            thread,
            edited,
        })
    }

    /// [`ClientCore::reported_here`] of the edit at `at`, which changed the message `msg_id`. `row` is what is stored there,
    /// and whether its envelope is the reported one.
    fn reported_edit(
        &self,
        group: &[u8; 16],
        at: i64,
        msg_id: &[u8; 16],
        row: Option<(Option<bool>, Stored)>,
    ) -> Result<ReportedHere, ClientError> {
        let originals: Vec<Original> = self.read(|c| {
            c.prepare(
                "SELECT seq,status,sender_user,edit_seq FROM app_messages \
                 WHERE group_id=?1 AND msg_id=?2 AND type=0 ORDER BY seq",
            )?
            .query_map(params![group.as_slice(), msg_id.as_slice()], |r| {
                Ok(Original {
                    seq: r.get(0)?,
                    status: r.get(1)?,
                    sender: r.get(2)?,
                    edit_seq: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()
            .map_err(StorageError::from)
        })?;
        let gone = |by: Option<[u8; 16]>| {
            let theirs = |o: &&Original| by.is_none() || o.sender == by;
            let mut found = originals.iter().filter(theirs);
            found.any(|o| o.status == 2)
        };
        let sender = match row {
            Some((Some(true), r)) if r.kind == Some(1) && r.edits == Some(*msg_id) => r.sender,
            Some((Some(_), _)) => return Ok(ReportedHere::Differs),
            // The edit went with its message, or was never stored.
            _ if gone(None) => return Ok(ReportedHere::Removed),
            _ => return Ok(ReportedHere::Absent),
        };
        // An edit counts for its author's own message only. A later one has taken its place when `edit_seq` is past it.
        let shows = (originals.iter())
            .filter(|o| o.status == 0 && o.sender == sender && o.edit_seq >= at)
            .min_by_key(|o| o.edit_seq);
        Ok(match shows {
            Some(o) => self.reported_row(group, o.seq, o.edit_seq != at)?,
            None if gone(sender) => ReportedHere::Removed,
            None if originals.is_empty() => ReportedHere::Absent,
            None => ReportedHere::Differs,
        })
    }

    /// Remembers that the message at `seq` was reported at `at` (unix seconds); a second report keeps the first time.
    /// The message may have been removed since the report went out. `E_CORE_NOT_FOUND` for a seq that is no message's:
    /// a report of an edited message is remembered by the message.
    pub fn report_filed(&mut self, group: &[u8; 16], seq: u64, at: u64) -> Result<(), ClientError> {
        self.own()?;
        let (seq, at) = (checked("seq", seq)?, checked("at", at)?);
        let known = self.write(|_, u| {
            Ok(u.with_conn(|c| {
                let known: bool = c.query_row(
                    "SELECT EXISTS (SELECT 1 FROM app_messages WHERE group_id = ?1 AND seq = ?2 AND type = 0)",
                    params![group.as_slice(), seq],
                    |r| r.get(0),
                )?;
                if known {
                    c.execute(
                        "INSERT INTO app_reports_filed (group_id, seq, at) VALUES (?1, ?2, ?3) \
                         ON CONFLICT (group_id, seq) DO NOTHING",
                        params![group.as_slice(), seq, at],
                    )?;
                }
                Ok(known)
            })?)
        })?;
        if known { Ok(()) } else { Err(no_message()) }
    }

    /// When this device first reported the message at `seq`, in unix seconds. `None` also for a message another of the
    /// account's devices reported: no other device hears of it.
    pub fn report_filed_at(&self, group: &[u8; 16], seq: u64) -> Result<Option<u64>, ClientError> {
        self.own()?;
        let seq = checked("seq", seq)?;
        let at: Option<i64> = self.read(|c| {
            c.query_row(
                "SELECT at FROM app_reports_filed WHERE group_id = ?1 AND seq = ?2",
                params![group.as_slice(), seq],
                |r| r.get(0),
            )
            .optional()
            .map_err(StorageError::from)
        })?;
        Ok(at.map(|at| at as u64))
    }
}
