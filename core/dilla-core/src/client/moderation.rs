//! Domain-separated moderator proof signing with actor context read from the local identity.

use super::bot_identity;
use super::error::{E_CORE_INPUT, E_CORE_NO_IDENTITY, E_CORE_STATE};
use super::groups::checked;
use super::identity::IdentityRecord;
use super::{ClientCore, ClientError, Own, groups, schema};
use crate::bot::{CodecError, FileRemovalProof, RemovalProof};
use crate::cbor::Encoder;
use crate::identity::DeviceList;
use crate::ids::{CommunityId, DeviceId, MsgId, UserId};
use crate::mls::StorageError;
use openmls_traits::signatures::Signer;
use rusqlite::OptionalExtension;

/// A manual moderation action and its encrypted, crash-safe op61 evidence payload. It holds none of the removed
/// message's words: a version up to desktop alpha.49 kept an excerpt in the row, which nobody reads any more.
/// `state`: 0 signed/not submitted, 1 submitted or outcome unknown, 2 removal accepted,
/// 3 evidence upload accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManualRemovalEvidence {
    pub proof_request_id: [u8; 16],
    pub evidence_request_id: [u8; 16],
    pub actor_user_id: [u8; 16],
    pub actor_device_id: [u8; 16],
    pub community_id: [u8; 16],
    pub group_id: [u8; 16],
    pub channel_id: [u8; 16],
    pub message_id: [u8; 16],
    pub target_sequence: u64,
    /// Whether the person was told that the moderation log keeps the reason. When it does not, `reason` is empty: it is not
    /// stored.
    pub logged: bool,
    pub reason: String,
    pub signed_body: Vec<u8>,
    pub state: u8,
    pub created_at: u64,
    pub expires: u64,
    pub evidence_expires: u64,
}

/// A human warning's reason is durably staged before the HTTP action. The
/// record survives reload until the accepted server receipt has been attached
/// to its encrypted Bot interaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManualWarningEvidence {
    pub request_id: [u8; 16],
    pub evidence_request_id: [u8; 16],
    pub actor_user_id: [u8; 16],
    pub actor_device_id: [u8; 16],
    pub community_id: [u8; 16],
    pub target_user_id: [u8; 16],
    /// As [`ManualRemovalEvidence::logged`].
    pub logged: bool,
    pub reason: String,
    pub state: u8,
    pub created_at: u64,
    pub action_id: [u8; 16],
    pub revision: u64,
    pub accepted_at: u64,
    pub evidence_expires: u64,
}

/// The removal of one file whose answer is not known, or whose reason the moderation log is still owed.
#[derive(Clone, PartialEq, Eq)]
pub struct ManualFileRemoval {
    pub proof_request_id: [u8; 16],
    pub evidence_request_id: [u8; 16],
    pub community_id: [u8; 16],
    pub group_id: [u8; 16],
    pub target_sequence: u64,
    pub blob_id: [u8; 32],
    /// `None` when the person was told that no moderation log keeps it.
    pub reason: Option<String>,
    pub signed_body: Vec<u8>,
    /// Whether the instance has accepted it.
    pub accepted: bool,
    pub created_at: u64,
}

/// What it is and how far it is, nothing of the file, the message or the reason.
impl std::fmt::Debug for ManualFileRemoval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManualFileRemoval")
            .field("logged", &self.reason.is_some())
            .field("accepted", &self.accepted)
            .finish_non_exhaustive()
    }
}

/// The actions of a moderator whose reason goes to the moderation log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualCase {
    Removal,
    File,
    Warning,
}

impl ManualCase {
    fn outbox(self) -> &'static EvidenceOutbox {
        match self {
            Self::Removal => &REMOVALS,
            Self::File => &FILES,
            Self::Warning => &WARNINGS,
        }
    }
}

/// This device's signed list says that it was added after the time of the removal it is asked to sign: its clock ran ahead
/// when it signed in. No member can verify such a removal (`removals::verify_entry_with_list`): it would only hide the
/// message there, and a client older than that rule reads the channel no more. Nothing was signed; it works once the
/// instance's clock is past that time.
pub(crate) const E_REMOVAL_CLOCK: &str = "E_REMOVAL_CLOCK";
/// The instance takes a removal, and members check it, only this long before its proof expires.
pub(super) const REMOVAL_WINDOW_SECS: u64 = 30;
/// How long a client's removal proof lives: the rest of [`REMOVAL_WINDOW_SECS`] is kept for clocks that disagree.
pub const REMOVAL_PROOF_LIFETIME_SECS: u64 = 25;
/// How far the instance may be behind the caller's `now` and still take the proof. Members compare the instance's own time,
/// so a device must have been added at least this long before `now`.
const REMOVAL_CLOCK_MARGIN_SECS: u64 = REMOVAL_WINDOW_SECS - REMOVAL_PROOF_LIFETIME_SECS;

const MANUAL_EVIDENCE_PENDING_MAX: i64 = 32;
/// Settled rows beyond it make room, oldest first ([`EvidenceOutbox::make_room`]).
const MANUAL_EVIDENCE_TOTAL_MAX: i64 = 256;
const MANUAL_EVIDENCE_RETENTION_SECS: u64 = 30 * 24 * 60 * 60;
/// How long after a warning was accepted the Bot takes its case (`protocol/10`, operation 61).
const WARNING_CASE_LIFETIME_SECS: u64 = 90 * 24 * 60 * 60;

/// In the column of a reason that is not kept, which may not be empty.
const NOT_KEPT: &str = "-";

/// An outbox of manual evidence: its table, the column of a row's own request id, and the state of a settled row. In the
/// state before it the instance has accepted the action and only the copy for the moderation log is owed.
struct EvidenceOutbox {
    table: &'static str,
    key: &'static str,
    settled: i64,
    /// Orders accepted rows by when the instance accepted them. A removal's row does not keep that time; the instance takes
    /// a proof only within 30 seconds of `created_at`, so that stands for it.
    accepted_order: &'static str,
    /// The refusal when no unsettled row has the instance's answer. None: such rows give way too, so nothing is refused.
    full: Option<&'static str>,
}

const REMOVALS: EvidenceOutbox = EvidenceOutbox {
    table: "app_manual_removal_evidence",
    key: "proof_request_id",
    settled: 3,
    accepted_order: "created_at",
    full: Some("manual removal evidence outbox is full"),
};
const WARNINGS: EvidenceOutbox = EvidenceOutbox {
    table: "app_manual_warning_evidence",
    key: "request_id",
    settled: 2,
    accepted_order: "accepted_at",
    full: None,
};

/// A file's row goes when it is settled, so none has the state 2.
const FILES: EvidenceOutbox = EvidenceOutbox {
    table: "app_manual_file_evidence",
    key: "proof_request_id",
    settled: 2,
    accepted_order: "created_at",
    full: None,
};

impl EvidenceOutbox {
    /// What the person was told last of the reason of row `id` holds from here on, whatever was said before. `None`: no log
    /// keeps it, and it leaves this device. Another reason replaces one that was not kept, or that was
    /// never sent; one the log may have stays, as the log takes no other for the same action.
    fn say(
        &self,
        c: &rusqlite::Connection,
        id: &[u8; 16],
        reason: Option<&str>,
    ) -> Result<(), ClientError> {
        let Self {
            table,
            key,
            settled,
            ..
        } = self;
        let excerpt = if self.table == REMOVALS.table {
            ",excerpt=''"
        } else {
            ""
        };
        let sql = match reason {
            None => format!(
                "UPDATE {table} SET logged=0,reason=?2{excerpt} WHERE {key}=?1 AND state<={settled}"
            ),
            Some(_) => format!(
                "UPDATE {table} SET logged=1,reason=?2 WHERE {key}=?1 AND state<{settled} AND (logged=0 OR evidence_expires=0)"
            ),
        };
        c.execute(
            &sql,
            rusqlite::params![id.as_slice(), reason.unwrap_or(NOT_KEPT)],
        )
        .map_err(StorageError::from)?;
        Ok(())
    }

    /// The request id under which the reason of the accepted row `id` is uploaded, and until when: the reserved one while
    /// it is valid, else `candidate`.
    fn reserve(
        &self,
        c: &rusqlite::Connection,
        id: &[u8; 16],
        candidate: &[u8; 16],
        now: u64,
    ) -> Result<([u8; 16], u64), ClientError> {
        let Self {
            table,
            key,
            settled,
            ..
        } = self;
        if *candidate == [0; 16] {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "evidence request id is invalid",
            ));
        }
        let range = || ClientError::new(E_CORE_INPUT, "evidence expiry is out of range");
        let expires = now.checked_add(30).ok_or_else(range)?;
        let expires_sql = i64::try_from(expires).map_err(|_| range())?;
        let row: Option<([u8; 16], i64, i64)> = c
            .query_row(
                &format!(
                    "SELECT evidence_request_id,evidence_expires,state FROM {table} WHERE {key}=?1"
                ),
                [id.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(StorageError::from)?;
        let Some((current, until, state)) = row else {
            return Err(ClientError::new(
                super::error::E_CORE_NOT_FOUND,
                "manual evidence not found",
            ));
        };
        if state != settled - 1 {
            return Err(ClientError::new(
                E_CORE_STATE,
                "acceptance is required before evidence upload",
            ));
        }
        // The column holds nothing below 0.
        let until = u64::try_from(until).unwrap_or_default();
        if until > now {
            return Ok((current, until));
        }
        let request = if until == 0 { &current } else { candidate };
        c.execute(
            &format!(
                "UPDATE {table} SET evidence_request_id=?2,evidence_expires=?3 WHERE {key}=?1"
            ),
            rusqlite::params![id.as_slice(), request.as_slice(), expires_sql],
        )
        .map_err(StorageError::from)?;
        Ok((*request, expires))
    }

    /// Makes room for one more row. At the limit of unsettled rows the one accepted first goes: its action stands, and what
    /// nobody took from it in that time (no Bot, or one that keeps no such log) must not stop the next action. When none
    /// is accepted, a removal is refused, as each row holds the signed proof that settles it, but the oldest warning gives way.
    /// What is lost is at most the sealed reason of a warning sent 32 warnings ago whose answer never came. A settled row is
    /// a local record, read only when its own random request id comes again, so at the total limit the oldest go.
    fn make_room(&self, c: &rusqlite::Connection) -> Result<(), ClientError> {
        let Self {
            table,
            key,
            settled,
            accepted_order,
            full,
        } = self;
        let count = |which: &str| -> Result<i64, ClientError> {
            let sql = format!("SELECT count(*) FROM {table} WHERE {which}");
            Ok(c.query_row(&sql, [], |r| r.get(0))
                .map_err(StorageError::from)?)
        };
        let drop_first = |state: i64, order: &str, over: i64| -> Result<usize, ClientError> {
            let first = format!(
                "SELECT {key} FROM {table} WHERE state={state} ORDER BY {order},{key} LIMIT ?1"
            );
            let sql = format!("DELETE FROM {table} WHERE {key} IN ({first})");
            Ok(c.execute(&sql, [over]).map_err(StorageError::from)?)
        };
        if count(&format!("state<{settled}"))? >= MANUAL_EVIDENCE_PENDING_MAX
            && drop_first(settled - 1, accepted_order, 1)? == 0
        {
            if let Some(full) = full {
                return Err(ClientError::new(super::error::E_CORE_LIMIT, *full));
            }
            drop_first(0, "created_at", 1)?;
        }
        let over = count("1")? + 1 - MANUAL_EVIDENCE_TOTAL_MAX;
        if over > 0 {
            drop_first(*settled, "created_at", over)?;
        }
        Ok(())
    }
}

fn manual_evidence_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ManualRemovalEvidence> {
    use rusqlite::types::Type;
    let id = |index: usize, name: &'static str| -> rusqlite::Result<[u8; 16]> {
        let bytes: Vec<u8> = row.get(index)?;
        bytes.try_into().map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                Type::Blob,
                Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, name)),
            )
        })
    };
    let uint = |index: usize, name: &'static str| -> rusqlite::Result<u64> {
        let value: i64 = row.get(index)?;
        u64::try_from(value).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                Type::Integer,
                Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, name)),
            )
        })
    };
    let state: i64 = row.get(11)?;
    let logged: bool = row.get(15)?;
    Ok(ManualRemovalEvidence {
        proof_request_id: id(0, "proof request id")?,
        evidence_request_id: id(1, "evidence request id")?,
        actor_user_id: id(2, "actor user id")?,
        actor_device_id: id(3, "actor device id")?,
        community_id: id(4, "community id")?,
        group_id: id(5, "group id")?,
        channel_id: id(6, "channel id")?,
        message_id: id(7, "message id")?,
        target_sequence: uint(8, "target sequence")?,
        logged,
        reason: if logged { row.get(9)? } else { String::new() },
        signed_body: row.get(10)?,
        state: u8::try_from(state).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                11,
                Type::Integer,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "manual evidence state",
                )),
            )
        })?,
        created_at: uint(12, "created_at")?,
        expires: uint(13, "expires")?,
        evidence_expires: uint(14, "evidence_expires")?,
    })
}

fn manual_warning_evidence_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ManualWarningEvidence> {
    use rusqlite::types::Type;
    let id = |index: usize, name: &'static str| -> rusqlite::Result<[u8; 16]> {
        let bytes: Vec<u8> = row.get(index)?;
        bytes.try_into().map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                Type::Blob,
                Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, name)),
            )
        })
    };
    let optional_id = |index: usize| -> rusqlite::Result<[u8; 16]> {
        let bytes: Option<Vec<u8>> = row.get(index)?;
        match bytes {
            Some(bytes) => bytes.try_into().map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    index,
                    Type::Blob,
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "warning action id",
                    )),
                )
            }),
            None => Ok([0; 16]),
        }
    };
    let optional_uint = |index: usize| -> rusqlite::Result<u64> {
        let value: Option<i64> = row.get(index)?;
        value
            .map(|v| {
                u64::try_from(v).map_err(|_| {
                    rusqlite::Error::FromSqlConversionFailure(
                        index,
                        Type::Integer,
                        Box::new(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "warning receipt number",
                        )),
                    )
                })
            })
            .transpose()
            .map(|v| v.unwrap_or(0))
    };
    let uint = |index: usize, name: &'static str| -> rusqlite::Result<u64> {
        let value: i64 = row.get(index)?;
        u64::try_from(value).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                Type::Integer,
                Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, name)),
            )
        })
    };
    let state: i64 = row.get(7)?;
    let logged: bool = row.get(13)?;
    Ok(ManualWarningEvidence {
        request_id: id(0, "warning request id")?,
        evidence_request_id: id(1, "warning evidence request id")?,
        actor_user_id: id(2, "warning actor user id")?,
        actor_device_id: id(3, "warning actor device id")?,
        community_id: id(4, "warning community id")?,
        target_user_id: id(5, "warning target user id")?,
        logged,
        reason: if logged { row.get(6)? } else { String::new() },
        state: u8::try_from(state).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                Type::Integer,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "warning evidence state",
                )),
            )
        })?,
        created_at: uint(8, "warning created_at")?,
        action_id: optional_id(9)?,
        revision: optional_uint(10)?,
        accepted_at: optional_uint(11)?,
        evidence_expires: uint(12, "warning evidence expiry")?,
    })
}

impl ClientCore {
    /// Sign and persist the complete evidence record before a caller can POST the removal.
    /// Repeating the same proof request is idempotent only when every input matches.
    /// `now` is the instance's clock as the caller knows it: until it is a few seconds past the time this device was
    /// added, nothing is signed or kept (`E_REMOVAL_CLOCK`).
    /// `reason` is `None` when the person was told that no moderation log keeps it: then it is not stored either.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_manual_removal_evidence(
        &mut self,
        proof_request_id: &[u8; 16],
        evidence_request_id: &[u8; 16],
        community_id: &[u8; 16],
        group_id: &[u8; 16],
        channel_id: &[u8; 16],
        message_id: &[u8; 16],
        target_sequence: u64,
        reason: Option<&str>,
        created_at: u64,
        expires: u64,
        now: u64,
    ) -> Result<Vec<u8>, ClientError> {
        if [
            proof_request_id,
            evidence_request_id,
            community_id,
            group_id,
            channel_id,
            message_id,
        ]
        .iter()
        .any(|id| **id == [0; 16])
            || reason.is_some_and(|r| r.trim().is_empty() || r.len() > 1024)
            || target_sequence == 0
        {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "manual removal evidence is outside its bounds",
            ));
        }
        let own = self.own()?;
        if own.kind != 0 {
            return Err(ClientError::new(
                E_CORE_STATE,
                "manual removal evidence requires a human identity",
            ));
        }
        self.check_added_by(now.saturating_sub(REMOVAL_CLOCK_MARGIN_SECS))?;
        let signed_body =
            self.sign_removal(proof_request_id, group_id, target_sequence, expires, now)?;
        let target_sql = i64::try_from(target_sequence)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "target sequence is out of range"))?;
        let created = i64::try_from(created_at)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "created_at is out of range"))?;
        let expires_sql = i64::try_from(expires)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "expires is out of range"))?;
        self.write(|_, unit| {
            unit.with_conn(|c| {
                let result = (|| -> Result<(), ClientError> {
                    c.execute("DELETE FROM app_manual_removal_evidence WHERE state=3 AND created_at<=?1",
                        [created.saturating_sub(MANUAL_EVIDENCE_RETENTION_SECS as i64)]).map_err(StorageError::from)?;
                    let prior: Option<ManualRemovalEvidence> = c.query_row(
                        "SELECT proof_request_id,evidence_request_id,actor_user_id,actor_device_id,community_id,group_id,channel_id,message_id,target_sequence,reason,signed_body,state,created_at,expires,evidence_expires,logged FROM app_manual_removal_evidence WHERE proof_request_id=?1",
                        [proof_request_id.as_slice()], manual_evidence_row,
                    ).optional().map_err(StorageError::from)?;
                    if let Some(prior) = prior {
                        if prior.evidence_request_id == *evidence_request_id && prior.actor_user_id == own.user_id && prior.actor_device_id == own.device_id && prior.community_id == *community_id
                            && prior.group_id == *group_id && prior.channel_id == *channel_id && prior.message_id == *message_id
                            && prior.target_sequence == target_sequence && prior.logged == reason.is_some() && prior.reason == reason.unwrap_or_default()
                            && prior.signed_body == signed_body { return Ok(()); }
                        return Err(ClientError::new(E_CORE_STATE, "proof request id is already bound to other evidence"));
                    }
                    // Safe to drop: what keeps a removed message removed and a feed entry from being taken twice is the
                    // group's own (app_removal_entries, _cursor and _tombstones).
                    REMOVALS.make_room(c)?;
                    c.execute(
                        "INSERT INTO app_manual_removal_evidence(proof_request_id,evidence_request_id,actor_user_id,actor_device_id,community_id,group_id,channel_id,message_id,target_sequence,reason,excerpt,signed_body,state,created_at,expires,evidence_expires,logged) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'',?11,0,?12,?13,0,?14)",
                        rusqlite::params![proof_request_id.as_slice(), evidence_request_id.as_slice(), own.user_id.as_slice(), own.device_id.as_slice(), community_id.as_slice(), group_id.as_slice(), channel_id.as_slice(), message_id.as_slice(), target_sql, reason.unwrap_or(NOT_KEPT), signed_body, created, expires_sql, reason.is_some()],
                    ).map_err(StorageError::from)?;
                    super::file_queue::note(c, group_id, target_sql)?;
                    Ok(())
                })();
                Ok(result)
            })?
        })?;
        Ok(signed_body)
    }

    /// Unresolved records survive reload. Completed records are retained for a bounded period.
    pub fn manual_removal_evidence(&self) -> Result<Vec<ManualRemovalEvidence>, ClientError> {
        self.read(|c| {
            let mut q = c.prepare("SELECT proof_request_id,evidence_request_id,actor_user_id,actor_device_id,community_id,group_id,channel_id,message_id,target_sequence,reason,signed_body,state,created_at,expires,evidence_expires,logged FROM app_manual_removal_evidence WHERE state<3 ORDER BY created_at,proof_request_id")?;
            q.query_map([], manual_evidence_row)?.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// Persist the attempt marker before issuing POST. State 1 is deliberately also the explicit unknown outcome.
    pub fn mark_manual_removal_submitted(
        &mut self,
        request_id: &[u8; 16],
    ) -> Result<(), ClientError> {
        self.update_manual_evidence(
            request_id,
            "UPDATE app_manual_removal_evidence SET state=1 WHERE proof_request_id=?1 AND state=0",
        )
    }

    /// The accepted POST response or a verified feed entry is authoritative for this transition.
    pub fn mark_manual_removal_accepted(
        &mut self,
        request_id: &[u8; 16],
    ) -> Result<(), ClientError> {
        self.update_manual_evidence(
            request_id,
            "UPDATE app_manual_removal_evidence SET state=2 WHERE proof_request_id=?1 AND state<3",
        )
    }

    /// Remove the record from the pending queue only after the op61 send has an accepted receipt.
    #[expect(
        clippy::let_and_return,
        reason = "The transaction wrapper preserves the existing nested error mapping."
    )]
    pub fn complete_manual_removal_evidence(
        &mut self,
        request_id: &[u8; 16],
        now: u64,
    ) -> Result<(), ClientError> {
        let now = i64::try_from(now)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "now is out of range"))?;
        self.write(|_, unit| {
            let result = unit.with_conn(|c| {
                let result = (|| -> Result<(), ClientError> {
                    let changed = c.execute("UPDATE app_manual_removal_evidence SET state=3 WHERE proof_request_id=?1 AND state>=2", [request_id.as_slice()]).map_err(StorageError::from)?;
                    if changed == 0 {
                        let exists: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM app_manual_removal_evidence WHERE proof_request_id=?1)", [request_id.as_slice()], |r| r.get(0)).map_err(StorageError::from)?;
                        if !exists { return Err(ClientError::new(super::error::E_CORE_NOT_FOUND, "manual removal evidence not found")); }
                    }
                    c.execute("DELETE FROM app_manual_removal_evidence WHERE state=3 AND created_at<=?1", [now.saturating_sub(MANUAL_EVIDENCE_RETENTION_SECS as i64)]).map_err(StorageError::from)?;
                    Ok(())
                })();
                Ok(result)
            })?;
            result
        })
    }

    /// What the person was told last of the reason of action `id` holds, whatever was said before: `None` when no moderation
    /// log keeps it, and then it leaves this device. The action itself has nothing to do with it.
    pub fn say_manual_reason(
        &mut self,
        case: ManualCase,
        id: &[u8; 16],
        reason: Option<&str>,
    ) -> Result<(), ClientError> {
        if reason.is_some_and(|r| r.trim().is_empty() || r.len() > 1024) {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "the reason is outside its bounds",
            ));
        }
        self.write(|_, unit| unit.with_conn(|c| Ok(case.outbox().say(c, id, reason)))?)
    }

    /// Atomically reserve a fresh op61 envelope ID and expiry before request-body construction.
    /// Reuses the current reservation while it is valid; rotates it after expiry, keeping the action's ID
    /// and the exact evidence bytes stable across safe server-side duplicates.
    pub fn reserve_manual_evidence(
        &mut self,
        case: ManualCase,
        id: &[u8; 16],
        candidate_request_id: &[u8; 16],
        now: u64,
    ) -> Result<([u8; 16], u64), ClientError> {
        self.write(|_, unit| {
            unit.with_conn(|c| Ok(case.outbox().reserve(c, id, candidate_request_id, now)))?
        })
    }

    /// Keeps the signed removal of one file before it is posted. The oldest gives way at the limit: a removal stands or
    /// falls without its row.
    pub fn keep_file_removal(&mut self, row: &ManualFileRemoval) -> Result<(), ClientError> {
        let reason = row.reason.as_deref();
        if row.target_sequence == 0 || reason.is_some_and(|r| r.trim().is_empty() || r.len() > 1024)
        {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "the file removal is outside its bounds",
            ));
        }
        self.own()?;
        let seq = checked("target sequence", row.target_sequence)?;
        let created = checked("created_at", row.created_at)?;
        self.write(|_, unit| unit.with_conn(|c| Ok((|| {
            FILES.make_room(c)?;
            c.execute(
                "INSERT INTO app_manual_file_evidence(proof_request_id,evidence_request_id,community_id,group_id,target_sequence,blob_id,reason,signed_body,state,created_at,logged) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                rusqlite::params![row.proof_request_id.as_slice(), row.evidence_request_id.as_slice(), row.community_id.as_slice(), row.group_id.as_slice(), seq, row.blob_id.as_slice(), reason.unwrap_or(NOT_KEPT), row.signed_body, row.accepted, created, reason.is_some()],
            ).map_err(StorageError::from)?;
            Ok(())
        })()))?)
    }

    /// The removals of single files that wait for an answer or for the moderation log.
    pub fn file_removals_held(&self) -> Result<Vec<ManualFileRemoval>, ClientError> {
        self.read(|c| {
            let mut q = c.prepare("SELECT proof_request_id,evidence_request_id,community_id,group_id,target_sequence,blob_id,reason,signed_body,state,created_at,logged FROM app_manual_file_evidence ORDER BY created_at,proof_request_id")?;
            // The columns hold nothing below 0.
            let count = |n: i64| u64::try_from(n).unwrap_or_default();
            let row = |r: &rusqlite::Row<'_>| {
                let logged: bool = r.get(10)?;
                Ok(ManualFileRemoval {
                    proof_request_id: r.get(0)?,
                    evidence_request_id: r.get(1)?,
                    community_id: r.get(2)?,
                    group_id: r.get(3)?,
                    target_sequence: count(r.get(4)?),
                    blob_id: r.get(5)?,
                    reason: if logged { Some(r.get(6)?) } else { None },
                    signed_body: r.get(7)?,
                    accepted: r.get(8)?,
                    created_at: count(r.get(9)?),
                })
            };
            q.query_map([], row)?.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// The instance has accepted the removal of the file.
    pub fn mark_file_removal_accepted(
        &mut self,
        proof_request_id: &[u8; 16],
    ) -> Result<(), ClientError> {
        self.change_file_removal(
            proof_request_id,
            "UPDATE app_manual_file_evidence SET state=1 WHERE proof_request_id=?1",
        )
    }

    /// Nothing more comes of it: the instance refused it, or the moderation log has the reason or never gets it.
    pub fn drop_file_removal(&mut self, proof_request_id: &[u8; 16]) -> Result<(), ClientError> {
        self.change_file_removal(
            proof_request_id,
            "DELETE FROM app_manual_file_evidence WHERE proof_request_id=?1",
        )
    }

    fn change_file_removal(&mut self, proof: &[u8; 16], sql: &str) -> Result<(), ClientError> {
        self.write(|_, unit| {
            Ok(unit.with_conn(|c| {
                c.execute(sql, [proof.as_slice()])
                    .map_err(StorageError::from)?;
                Ok(())
            })?)
        })
    }

    /// A signed proof that never crossed the POST boundary and has expired is known not accepted.
    #[expect(
        clippy::let_and_return,
        reason = "The transaction wrapper preserves the existing nested error mapping."
    )]
    pub fn reject_unsubmitted_manual_removal(
        &mut self,
        request_id: &[u8; 16],
        now: u64,
    ) -> Result<(), ClientError> {
        let now = i64::try_from(now)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "now is out of range"))?;
        self.write(|_, unit| {
            let result = unit.with_conn(|c| {
                let result = (|| -> Result<(), ClientError> {
                    let changed = c.execute("UPDATE app_manual_removal_evidence SET state=3 WHERE proof_request_id=?1 AND state=0 AND expires<=?2",
                        rusqlite::params![request_id.as_slice(), now]).map_err(StorageError::from)?;
                    if changed == 0 {
                        let exists: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM app_manual_removal_evidence WHERE proof_request_id=?1)", [request_id.as_slice()], |r| r.get(0)).map_err(StorageError::from)?;
                        if !exists { return Err(ClientError::new(super::error::E_CORE_NOT_FOUND, "manual removal evidence not found")); }
                    }
                    c.execute("DELETE FROM app_manual_removal_evidence WHERE state=3 AND created_at<=?1", [now.saturating_sub(MANUAL_EVIDENCE_RETENTION_SECS as i64)]).map_err(StorageError::from)?;
                    Ok(())
                })();
                Ok(result)
            })?;
            result
        })
    }

    /// Retire a submitted proof only after an authoritative HTTP refusal establishes it was not accepted.
    #[expect(
        clippy::let_and_return,
        reason = "The transaction wrapper preserves the existing nested error mapping."
    )]
    pub fn reject_manual_removal(
        &mut self,
        request_id: &[u8; 16],
        now: u64,
    ) -> Result<(), ClientError> {
        let now = i64::try_from(now)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "now is out of range"))?;
        self.write(|_, unit| {
            let result = unit.with_conn(|c| {
                let result = (|| -> Result<(), ClientError> {
                    let changed = c.execute("UPDATE app_manual_removal_evidence SET state=3 WHERE proof_request_id=?1 AND state<2",
                        [request_id.as_slice()]).map_err(StorageError::from)?;
                    if changed == 0 {
                        let exists: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM app_manual_removal_evidence WHERE proof_request_id=?1)", [request_id.as_slice()], |r| r.get(0)).map_err(StorageError::from)?;
                        if !exists { return Err(ClientError::new(super::error::E_CORE_NOT_FOUND, "manual removal evidence not found")); }
                    }
                    c.execute("DELETE FROM app_manual_removal_evidence WHERE state=3 AND created_at<=?1", [now.saturating_sub(MANUAL_EVIDENCE_RETENTION_SECS as i64)]).map_err(StorageError::from)?;
                    Ok(())
                })();
                Ok(result)
            })?;
            result
        })
    }

    /// Persist a manual warning reason before POST. Reusing a request id is
    /// allowed only for the exact same actor, target, reason and evidence id.
    /// `reason` is `None` when the person was told that no moderation log keeps it: then it is not stored either.
    #[expect(
        clippy::too_many_arguments,
        reason = "The persisted warning evidence binds each field independently."
    )]
    pub fn prepare_manual_warning_evidence(
        &mut self,
        request_id: &[u8; 16],
        evidence_request_id: &[u8; 16],
        community_id: &[u8; 16],
        target_user_id: &[u8; 16],
        reason: Option<&str>,
        created_at: u64,
        now: u64,
    ) -> Result<(), ClientError> {
        if [
            request_id,
            evidence_request_id,
            community_id,
            target_user_id,
        ]
        .iter()
        .any(|v| **v == [0; 16])
            || reason.is_some_and(|r| r.trim().is_empty() || r.len() > 1024)
            || created_at == 0
            || created_at > now.saturating_add(300)
            || now > i64::MAX as u64
        {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "manual warning evidence is outside its bounds",
            ));
        }
        let own = self.own()?;
        if own.kind != 0 {
            return Err(ClientError::new(
                E_CORE_STATE,
                "manual warning evidence requires a human identity",
            ));
        }
        let created = i64::try_from(created_at)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "created_at is out of range"))?;
        self.write(|_, unit| {
            unit.with_conn(|c| {
                let result = (|| -> Result<(), ClientError> {
                    c.execute("DELETE FROM app_manual_warning_evidence WHERE state=2 AND created_at<=?1",
                        [created.saturating_sub(MANUAL_EVIDENCE_RETENTION_SECS as i64)]).map_err(StorageError::from)?;
                    let prior: Option<ManualWarningEvidence> = c.query_row(
                        "SELECT request_id,evidence_request_id,actor_user_id,actor_device_id,community_id,target_user_id,reason,state,created_at,action_id,revision,accepted_at,evidence_expires,logged FROM app_manual_warning_evidence WHERE request_id=?1",
                        [request_id.as_slice()], manual_warning_evidence_row,
                    ).optional().map_err(StorageError::from)?;
                    if let Some(prior) = prior {
                        if prior.evidence_request_id == *evidence_request_id && prior.actor_user_id == own.user_id &&
                            prior.actor_device_id == own.device_id && prior.community_id == *community_id &&
                            prior.target_user_id == *target_user_id && prior.logged == reason.is_some() && prior.reason == reason.unwrap_or_default() {
                            return Ok(());
                        }
                        return Err(ClientError::new(E_CORE_STATE, "warning request id is already bound to other evidence"));
                    }
                    WARNINGS.make_room(c)?;
                    c.execute("INSERT INTO app_manual_warning_evidence(request_id,evidence_request_id,actor_user_id,actor_device_id,community_id,target_user_id,reason,state,created_at,logged) VALUES(?1,?2,?3,?4,?5,?6,?7,0,?8,?9)",
                        rusqlite::params![request_id.as_slice(), evidence_request_id.as_slice(), own.user_id.as_slice(), own.device_id.as_slice(), community_id.as_slice(), target_user_id.as_slice(), reason.unwrap_or(NOT_KEPT), created, reason.is_some()]).map_err(StorageError::from)?;
                    Ok(())
                })();
                Ok(result)
            })?
        })
    }

    pub fn manual_warning_evidence(&self) -> Result<Vec<ManualWarningEvidence>, ClientError> {
        self.read(|c| {
            let mut q = c.prepare("SELECT request_id,evidence_request_id,actor_user_id,actor_device_id,community_id,target_user_id,reason,state,created_at,action_id,revision,accepted_at,evidence_expires,logged FROM app_manual_warning_evidence WHERE state<2 ORDER BY created_at,request_id")?;
            q.query_map([], manual_warning_evidence_row)?.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// Mark the pre-action outbox only with the receipt returned by the instance.
    pub fn mark_manual_warning_accepted(
        &mut self,
        request_id: &[u8; 16],
        action_id: &[u8; 16],
        revision: u64,
        accepted_at: u64,
    ) -> Result<(), ClientError> {
        if *request_id == [0; 16]
            || *action_id == [0; 16]
            || revision == 0
            || accepted_at == 0
            || revision > i64::MAX as u64
            || accepted_at > i64::MAX as u64
        {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "warning receipt is outside its bounds",
            ));
        }
        let revision_sql = revision as i64;
        let accepted_sql = accepted_at as i64;
        self.write(|_, unit| unit.with_conn(|c| {
            let result = (|| -> Result<(), ClientError> {
                let row: Option<ManualWarningEvidence> = c.query_row(
                    "SELECT request_id,evidence_request_id,actor_user_id,actor_device_id,community_id,target_user_id,reason,state,created_at,action_id,revision,accepted_at,evidence_expires,logged FROM app_manual_warning_evidence WHERE request_id=?1",
                    [request_id.as_slice()], manual_warning_evidence_row,
                ).optional().map_err(StorageError::from)?;
                let Some(row) = row else { return Err(ClientError::new(super::error::E_CORE_NOT_FOUND, "manual warning evidence not found")); };
                if row.state >= 1 {
                    if row.action_id == *action_id && row.revision == revision && row.accepted_at == accepted_at { return Ok(()); }
                    return Err(ClientError::new(E_CORE_STATE, "warning request is bound to another accepted action"));
                }
                c.execute("UPDATE app_manual_warning_evidence SET state=1,action_id=?2,revision=?3,accepted_at=?4 WHERE request_id=?1 AND state=0",
                    rusqlite::params![request_id.as_slice(), action_id.as_slice(), revision_sql, accepted_sql]).map_err(StorageError::from)?;
                Ok(())
            })();
            Ok(result)
        })?)
    }

    pub fn complete_manual_warning_evidence(
        &mut self,
        request_id: &[u8; 16],
        now: u64,
    ) -> Result<(), ClientError> {
        let now = i64::try_from(now)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "now is out of range"))?;
        self.write(|_, unit| unit.with_conn(|c| {
            let result = (|| -> Result<(), ClientError> {
                let changed = c.execute("UPDATE app_manual_warning_evidence SET state=2 WHERE request_id=?1 AND state=1", [request_id.as_slice()]).map_err(StorageError::from)?;
                if changed == 0 {
                    let state: Option<i64> = c.query_row("SELECT state FROM app_manual_warning_evidence WHERE request_id=?1", [request_id.as_slice()], |r| r.get(0)).optional().map_err(StorageError::from)?;
                    match state { None => return Err(ClientError::new(super::error::E_CORE_NOT_FOUND, "manual warning evidence not found")), Some(2) => (), _ => return Err(ClientError::new(E_CORE_STATE, "warning acceptance is required before completion")) }
                }
                c.execute("DELETE FROM app_manual_warning_evidence WHERE state=2 AND created_at<=?1", [now.saturating_sub(MANUAL_EVIDENCE_RETENTION_SECS as i64)]).map_err(StorageError::from)?;
                Ok(())
            })();
            Ok(result)
        })?)
    }

    /// The instance refused a warning: drops it, with its reason, and the request id is free again. One already accepted
    /// stays, as an accepted removal does ([`ClientCore::reject_manual_removal`]).
    pub fn reject_manual_warning(&mut self, request_id: &[u8; 16]) -> Result<(), ClientError> {
        self.drop_manual_warning(request_id, 0)
    }

    /// Drops a warning whose case will never be stored: the Bot refused it, or no Bot takes one. The reason leaves this
    /// device with it, and the request id is free again. A stored case's record stays.
    pub fn retire_manual_warning(&mut self, request_id: &[u8; 16]) -> Result<(), ClientError> {
        self.drop_manual_warning(request_id, 1)
    }

    fn drop_manual_warning(
        &mut self,
        request_id: &[u8; 16],
        last_state: i64,
    ) -> Result<(), ClientError> {
        self.write(|_, unit| {
            Ok(unit.with_conn(|c| {
                c.execute(
                    "DELETE FROM app_manual_warning_evidence WHERE request_id=?1 AND state<=?2",
                    rusqlite::params![request_id.as_slice(), last_state],
                )
                .map_err(StorageError::from)?;
                Ok(())
            })?)
        })
    }

    /// Drops the warnings nothing can come of any more, and answers how many: those never accepted, except the ids in
    /// `current` (this session's own; an older one must not be issued late), and those accepted so long ago that the Bot
    /// no longer takes their case.
    pub fn retire_stale_manual_warnings(
        &mut self,
        current: &[[u8; 16]],
        now: u64,
    ) -> Result<usize, ClientError> {
        let oldest = now.saturating_sub(WARNING_CASE_LIFETIME_SECS);
        let stale: Vec<[u8; 16]> = self
            .manual_warning_evidence()?
            .iter()
            .filter(|r| match r.state {
                0 => !current.contains(&r.request_id),
                _ => r.accepted_at <= oldest,
            })
            .map(|r| r.request_id)
            .collect();
        for request_id in &stale {
            self.retire_manual_warning(request_id)?;
        }
        Ok(stale.len())
    }

    #[expect(
        clippy::let_and_return,
        reason = "The transaction wrapper preserves the existing nested error mapping."
    )]
    fn update_manual_evidence(
        &mut self,
        request_id: &[u8; 16],
        sql: &'static str,
    ) -> Result<(), ClientError> {
        self.write(|_, unit| {
            let result = unit.with_conn(|c| {
                let result = (|| -> Result<(), ClientError> {
                    let changed = c.execute(sql, [request_id.as_slice()]).map_err(StorageError::from)?;
                    if changed == 0 {
                        let exists: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM app_manual_removal_evidence WHERE proof_request_id=?1)", [request_id.as_slice()], |r| r.get(0)).map_err(StorageError::from)?;
                        if !exists { return Err(ClientError::new(super::error::E_CORE_NOT_FOUND, "manual removal evidence not found")); }
                    }
                    super::file_queue::accepted(c, request_id)?;
                    Ok(())
                })();
                Ok(result)
            })?;
            result
        })
    }

    /// The members' check of a signer's time (`removals::verify_entry_with_list`), run by the signer on its own list:
    /// `E_REMOVAL_CLOCK` when they would refuse what the instance accepts at `at`. A list that does not name this
    /// device yet decides nothing.
    fn check_added_by(&self, at: u64) -> Result<(), ClientError> {
        let raw = self
            .read(|c| schema::meta_get(c, schema::IDENTITY))?
            .ok_or_else(|| ClientError::new(E_CORE_NO_IDENTITY, ""))?;
        let record = IdentityRecord::decode(&raw)?;
        let list = DeviceList::decode(&record.device_list).map_err(|_| {
            ClientError::new(
                super::error::E_CORE_STORAGE,
                "identity record: device list does not decode",
            )
        })?;
        match list.lookup(&DeviceId::from_bytes(record.device_id)) {
            Some(entry) if entry.added_at > at => Err(ClientError::new(
                E_REMOVAL_CLOCK,
                "members would refuse a removal from before this device was added",
            )),
            _ => Ok(()),
        }
    }

    /// Sign the reviewed moderation-removal preimage for an active community group.
    /// Actor, device and community are taken from the ready identity and stored group binding.
    pub fn sign_removal(
        &mut self,
        request_id: &[u8; 16],
        group_id: &[u8; 16],
        target_sequence: u64,
        expires: u64,
        now: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let (own, community) =
            self.removal_signer(request_id, group_id, target_sequence, expires, now)?;
        let proof = RemovalProof {
            request_id: MsgId::from_bytes(*request_id),
            actor_user: UserId::from_bytes(own.user_id),
            actor_device: DeviceId::from_bytes(own.device_id),
            community_id: CommunityId::from_bytes(community),
            group_id: MsgId::from_bytes(*group_id),
            target_seq: target_sequence,
            expires,
        };
        proof
            .validate_context(
                CommunityId::from_bytes(community),
                MsgId::from_bytes(*group_id),
                UserId::from_bytes(own.user_id),
                DeviceId::from_bytes(own.device_id),
                now,
            )
            .map_err(|_| ClientError::new(E_CORE_INPUT, "removal proof context is invalid"))?;
        self.sign_proof(proof.encode(), proof.signature_preimage())
    }

    /// Signs the removal of `files` (blob ids, in any order) of the message at `target_sequence`, with the checks and the
    /// answer of [`Self::sign_removal`]: `[proof_bstr, signature64]`.
    pub fn sign_file_removal(
        &mut self,
        request_id: &[u8; 16],
        group_id: &[u8; 16],
        target_sequence: u64,
        files: &[[u8; 32]],
        expires: u64,
        now: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let (own, community) =
            self.removal_signer(request_id, group_id, target_sequence, expires, now)?;
        let mut blob_ids = files.to_vec();
        blob_ids.sort_unstable();
        blob_ids.dedup();
        let proof = FileRemovalProof {
            request_id: MsgId::from_bytes(*request_id),
            actor_user: UserId::from_bytes(own.user_id),
            actor_device: DeviceId::from_bytes(own.device_id),
            community_id: CommunityId::from_bytes(community),
            group_id: MsgId::from_bytes(*group_id),
            target_seq: target_sequence,
            blob_ids,
            expires,
        };
        self.sign_proof(proof.encode(), proof.signature_preimage())
    }

    /// `[proof_bstr, signature64]` of a removal's proof and the text its signature is over.
    fn sign_proof(
        &self,
        proof: Result<Vec<u8>, CodecError>,
        preimage: Result<Vec<u8>, CodecError>,
    ) -> Result<Vec<u8>, ClientError> {
        let invalid = |_| ClientError::new(E_CORE_INPUT, "removal proof is invalid");
        let (proof, preimage) = (proof.map_err(invalid)?, preimage.map_err(invalid)?);
        let signature = self
            .signer()?
            .sign(&preimage)
            .map_err(|_| ClientError::new(super::error::E_CORE_MLS, "removal signing failed"))?;
        let signature: [u8; 64] = signature.try_into().map_err(|_| {
            ClientError::new(
                super::error::E_CORE_MLS,
                "removal signature length is invalid",
            )
        })?;
        let mut e = Encoder::new();
        e.array(2).bytes(&proof).bytes(&signature);
        Ok(e.into_vec())
    }

    /// Who signs a removal in `group_id`, and the group's community: this device, a current member of an active community
    /// group that no member would refuse.
    fn removal_signer(
        &mut self,
        request_id: &[u8; 16],
        group_id: &[u8; 16],
        target_sequence: u64,
        expires: u64,
        now: u64,
    ) -> Result<(Own, [u8; 16]), ClientError> {
        if *request_id == [0; 16] || *group_id == [0; 16] {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "request_id and group_id must be nonzero",
            ));
        }
        if target_sequence == 0 {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "target_sequence must be positive",
            ));
        }
        let latest = now
            .checked_add(REMOVAL_WINDOW_SECS)
            .ok_or_else(|| ClientError::new(E_CORE_INPUT, "expiry window overflows"))?;
        if expires <= now || expires > latest {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "expires must be within 30 seconds",
            ));
        }

        let own = self.own()?;
        if own.kind > 1 {
            return Err(ClientError::new(
                E_CORE_NO_IDENTITY,
                "identity kind is unsupported",
            ));
        }
        self.check_added_by(now)?;
        let row = self
            .read(|c| groups::group_row(c, group_id))?
            .ok_or_else(|| ClientError::new(E_CORE_STATE, "group is not locally joined"))?;
        if row.state != groups::STATE_ACTIVE || (row.kind != 0 && row.kind != 1) {
            return Err(ClientError::new(
                E_CORE_STATE,
                "group is not an active community text or call group",
            ));
        }
        let community = row
            .community_id
            .as_deref()
            .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
            .ok_or_else(|| ClientError::new(E_CORE_STATE, "group is not bound to a community"))?;
        if community == [0; 16] {
            return Err(ClientError::new(E_CORE_STATE, "group community is invalid"));
        }
        if own.kind == 1 {
            let binding_raw = self.read(|c| schema::meta_get(c, schema::BOT_BINDING))?;
            let binding = binding_raw
                .as_deref()
                .map(bot_identity::decode_binding)
                .transpose()?
                .ok_or_else(|| {
                    ClientError::new(E_CORE_STATE, "bot installation binding is missing")
                })?;
            if !bot_identity::nonzero_ids(&binding)
                || binding.instance_id != own.instance_id
                || binding.community_id != community
            {
                return Err(ClientError::new(
                    E_CORE_STATE,
                    "group belongs to another bot community",
                ));
            }
        }

        let group = self
            .take_group(group_id)?
            .ok_or_else(|| ClientError::new(E_CORE_STATE, "group is not locally joined"))?;
        let member = group.roster().into_iter().any(|entry| {
            entry.user_id.as_bytes() == &own.user_id && entry.device_id.as_bytes() == &own.device_id
        });
        self.keep_group(*group_id, group);
        if !member {
            return Err(ClientError::new(
                E_CORE_STATE,
                "device is not a current group member",
            ));
        }

        Ok((own, community))
    }
}
