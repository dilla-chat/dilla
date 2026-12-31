//! Prepared sends, delivery confirmation, outbox and timeline reads.

use super::error::{
    E_CORE_INPUT, E_CORE_MLS, E_CORE_NOT_FOUND, E_CORE_PENDING, E_CORE_STATE, E_CORE_STORAGE,
};
use super::fold::{self, FoldTrigger};
use super::groups::{STATE_ACTIVE, STATE_GONE, checked, group_row};
use super::{
    ClientCore, ClientError, EXCERPT_CHARS, Own, account_record, excerpt, final_poll_marker, wire,
};
use crate::cbor::{Encoder, decode_strict};
use crate::envelope::{Envelope, EnvelopeType, sender_allows};
use crate::error::ProtocolError;
use crate::identity::Kind;
use crate::ids::MsgId;
use crate::mls::StorageError;
use openmls_traits::OpenMlsProvider;
use openmls_traits::random::OpenMlsRand;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

pub(crate) const OUTBOX_QUEUED: i64 = 0;
pub(crate) const OUTBOX_IN_FLIGHT: i64 = 1;
pub(crate) const OUTBOX_FAILED: i64 = 2;
/// The most reactor ids one reaction entry of the timeline view carries.
pub(crate) const REACTORS_MAX: usize = 3;
pub(crate) const STATUS_OK: i64 = 0;
pub(crate) const STATUS_CANNOT_DECRYPT: i64 = 1;
pub(crate) const STATUS_DELETED: i64 = 2;
pub(crate) const REASON_PRUNED: &str = "E_PRUNED";
pub(crate) const REASON_OWN_UNKNOWN: &str = "E_OWN_UNKNOWN";
pub(crate) const REASON_SENDER_MISMATCH: &str = "E_SENDER_MISMATCH";
/// web3.7 (R5): the host's upload class disagrees with the decrypted type. The row is stored
/// unreadable with type [`TYPE_CLASS_MISMATCH`], outside every displayable and counted query.
pub(crate) const REASON_CLASS_MISMATCH: &str = "E_CLASS_MISMATCH";
pub(crate) const TYPE_CLASS_MISMATCH: i64 = 255;

const BOT_SEND_PREPARING: u64 = 0;
const BOT_SEND_PENDING: u64 = 1;
const BOT_SEND_ACCEPTED: u64 = 2;
const BOT_SEND_CLOSED: u64 = 3;
const BOT_SEND_UNKNOWN: u64 = 4;
/// Stands where the hash of a request was, once its attempt is settled. The hash compares a retry with what was sealed;
/// it would also let whoever holds the store find a short post by trying texts, so it goes when it is not needed.
const BOT_SEND_NO_HASH: [u8; 32] = [0; 32];

/// Whether a request may be a retry of one kept with this hash. One that is settled is known by its operation alone.
fn bot_send_same_request(kept: &[u8; 32], asked: &[u8; 32]) -> bool {
    *kept == BOT_SEND_NO_HASH || kept == asked
}

#[derive(Clone)]
struct BotSendAttempt {
    predecessor: Option<[u8; 16]>,
    message: [u8; 16],
}

#[derive(Clone)]
struct BotSendEncryptIntent {
    operation: [u8; 16],
    attempt: [u8; 16],
    generation: u64,
    message: [u8; 16],
}

#[derive(Clone, Debug)]
struct BotSendRow {
    state: u64,
    predecessor: Option<[u8; 16]>,
    request_hash: [u8; 32],
    original_now: u64,
    generation: u64,
    message: [u8; 16],
    epoch: Option<u64>,
    class: Option<u64>,
    ciphertext_hash: Option<[u8; 32]>,
    upload: Option<Vec<u8>>,
    receipt: Option<Vec<u8>>,
}

struct BotSendReceipt {
    operation: [u8; 16],
    attempt: [u8; 16],
    predecessor: Option<[u8; 16]>,
    community: [u8; 16],
    group: [u8; 16],
    generation: u64,
    ciphertext_hash: [u8; 32],
    class: u64,
    outcome: u64,
    epoch: u64,
    response: Option<Vec<u8>>,
}

fn decode_bot_send_receipt(bytes: &[u8]) -> Result<BotSendReceipt, ClientError> {
    let receipt = decode_strict(bytes, |d| {
        d.array(12)?;
        if d.uint()? != 1 {
            return Err(crate::cbor::CborError::WrongArrayLen {
                expected: 12,
                actual: 0,
            });
        }
        let r = BotSendReceipt {
            operation: d.bytes_exact()?,
            attempt: d.bytes_exact()?,
            predecessor: d.opt_bytes_exact()?,
            community: d.bytes_exact()?,
            group: d.bytes_exact()?,
            generation: d.uint()?,
            ciphertext_hash: d.bytes_exact()?,
            class: d.uint()?,
            outcome: d.uint()?,
            epoch: d.uint()?,
            response: d.opt_bytes()?.map(ToOwned::to_owned),
        };
        Ok(r)
    })
    .map_err(|_| ClientError::new(E_CORE_INPUT, "bot send receipt is malformed"))?;
    if receipt.operation == [0; 16]
        || receipt.attempt == [0; 16]
        || receipt.predecessor == Some([0; 16])
        || receipt.community == [0; 16]
        || receipt.group == [0; 16]
        || receipt.class > 1
        || receipt.outcome > 2
        || (receipt.outcome == 1) != receipt.response.is_some()
    {
        return Err(ClientError::new(
            E_CORE_INPUT,
            "bot send receipt is malformed",
        ));
    }
    if let Some(response) = receipt.response.as_deref() {
        let decoded = wire::decode_send_response(response)?;
        checked("seq", decoded.seq)?;
        checked("recv_ts", decoded.recv_ts)?;
        if decoded.seq == 0 {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "accepted send receipt sequence must be positive",
            ));
        }
    }
    Ok(receipt)
}

fn encode_bot_send_output(message: &[u8; 16], upload: &[u8]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(2).bytes(message).bytes(upload);
    e.into_vec()
}

/// The select list every timeline read shares, through the `FROM` keyword (one constant; each
/// read appends its own clause at run time): the stored columns, whether the row is a fold target
/// (not a repeat, by rank as `fold::RESOLVE_SQL` judges one), its `thread_id`, and its thread
/// summary. The summary is read on a thread root
/// only (the first type-0 row with its msg id, carrying no `thread_id`): the count and latest
/// `recv_ts` of the shown type-0 replies naming it that come after it, through
/// `app_messages_by_thread`. [`view_of`] adds a deleted row's reason (`removals::who_removed`).
pub(super) const TIMELINE_SELECT: &str = "SELECT m.seq,m.epoch,m.recv_ts,m.status,m.reason,m.sender_user,m.sender_device, \
     m.sender_kind,m.sender_tier,m.msg_id,m.type,m.body,m.edit_body,m.edit_seq,m.reply_to,m.envelope,m.mention, \
     NOT EXISTS (SELECT 1 FROM app_messages e INDEXED BY app_messages_by_msg WHERE e.group_id=m.group_id AND e.msg_id=m.msg_id \
     AND e.type=0 AND e.status IN (0,2) AND e.seq<m.seq AND e.provenance<=m.provenance) \
     AND NOT EXISTS (SELECT 1 FROM app_messages r INDEXED BY app_messages_by_pin WHERE r.group_id=m.group_id \
     AND r.reply_to=m.msg_id AND r.type IN (0,1,2,3,4,5,6) AND r.seq<m.seq AND r.provenance<=m.provenance), \
     m.thread_id, \
     CASE WHEN m.type=0 AND m.thread_id IS NULL AND NOT EXISTS (SELECT 1 FROM app_messages f INDEXED BY app_messages_by_msg \
     WHERE f.group_id=m.group_id AND f.msg_id=m.msg_id AND f.type=0 AND f.seq<m.seq) THEN \
     (SELECT COUNT(*) FROM app_messages s INDEXED BY app_messages_by_thread \
     WHERE s.group_id=m.group_id AND s.thread_id=m.msg_id AND s.type=0 AND s.seq>m.seq AND s.status=0) ELSE 0 END, \
     CASE WHEN m.type=0 AND m.thread_id IS NULL AND NOT EXISTS (SELECT 1 FROM app_messages f INDEXED BY app_messages_by_msg \
     WHERE f.group_id=m.group_id AND f.msg_id=m.msg_id AND f.type=0 AND f.seq<m.seq) THEN (SELECT MAX(s.recv_ts) FROM app_messages s INDEXED BY app_messages_by_thread \
     WHERE s.group_id=m.group_id AND s.thread_id=m.msg_id AND s.type=0 AND s.seq>m.seq AND s.status=0) END, \
     m.provenance,m.shared_by \
     FROM app_messages m ";

/// `m.thread_id` names a held root before `m`: the first type-0 row with that msg id (in the
/// group, by seq) carries no `thread_id` and has a lower seq than `m` (fix round 1, I1). In every
/// text group, DMs included (wave C); a DM row stored before then has a NULL `thread_id` and so
/// stays in the timeline.
pub(super) const HELD_ROOT: &str = "(EXISTS (SELECT 1 FROM app_messages t INDEXED BY app_messages_by_msg \
     WHERE t.group_id=m.group_id AND t.msg_id=m.thread_id AND t.type=0 AND t.thread_id IS NULL AND t.seq<m.seq \
     AND NOT EXISTS (SELECT 1 FROM app_messages f INDEXED BY app_messages_by_msg WHERE f.group_id=t.group_id \
     AND f.msg_id=t.msg_id AND f.type=0 AND f.seq<t.seq)))";

/// The main timeline: displayable rows, except a reply whose root is held before it, which shows
/// in its thread only (protocol/04 § Threads).
pub(super) fn timeline_sql() -> String {
    format!(
        "{TIMELINE_SELECT}WHERE m.group_id=?1 AND (m.type IS NULL OR m.type=0) \
         AND (m.thread_id IS NULL OR NOT {HELD_ROOT}) AND (?2=0 OR m.seq<?2) ORDER BY m.seq DESC LIMIT ?3"
    )
}

/// The message stored at `?2`, wherever it is shown: a thread's reply too, which [`timeline_sql`] leaves out.
fn message_sql() -> String {
    format!("{TIMELINE_SELECT}WHERE m.group_id=?1 AND m.seq=?2 AND m.type=0")
}

/// A thread's replies (web3.7): the type-0 rows naming `?2` after its root's seq `?3` (0 when the
/// root is not held), newest first.
pub(super) fn thread_sql() -> String {
    format!(
        "{TIMELINE_SELECT}INDEXED BY app_messages_by_thread WHERE m.group_id=?1 AND m.thread_id=?2 AND m.type=0 \
         AND m.seq>?3 AND (?4=0 OR m.seq<?4) ORDER BY m.seq DESC LIMIT ?5"
    )
}

/// A thread's held root (web3.7): the first type-0 row with msg id `?2`, when it carries no
/// `thread_id`.
pub(super) fn thread_root_sql() -> String {
    format!(
        "{TIMELINE_SELECT}INDEXED BY app_messages_by_msg WHERE m.group_id=?1 AND m.msg_id=?2 AND m.type=0 \
         AND m.thread_id IS NULL AND NOT EXISTS (SELECT 1 FROM app_messages f INDEXED BY app_messages_by_msg \
         WHERE f.group_id=m.group_id AND f.msg_id=m.msg_id AND f.type=0 AND f.seq<m.seq)"
    )
}

/// The group's threads (web3.7): each held root (the first type-0 row with its msg id, carrying no
/// `thread_id`; a fold that reuses the id changes nothing, fix round 2) with a shown type-0 reply after it: the
/// root's seq, status and shown body, the reply count and the latest reply's `recv_ts`; at most
/// 50, the latest reply first.
pub(super) const THREADS_SQL: &str = "SELECT x.thread_id, t.seq, t.status, COALESCE(t.edit_body, t.body), COUNT(*), MAX(x.recv_ts) \
     FROM app_messages x INDEXED BY app_messages_by_thread \
     JOIN app_messages t INDEXED BY app_messages_by_msg ON t.group_id=x.group_id AND t.msg_id=x.thread_id AND t.type=0 \
     AND t.thread_id IS NULL AND t.seq<x.seq \
     WHERE x.group_id=?1 AND x.thread_id IS NOT NULL AND x.type=0 AND x.status=0 \
     AND NOT EXISTS (SELECT 1 FROM app_messages f INDEXED BY app_messages_by_msg WHERE f.group_id=t.group_id \
     AND f.msg_id=t.msg_id AND f.type=0 AND f.seq<t.seq) \
     GROUP BY x.thread_id ORDER BY MAX(x.recv_ts) DESC, x.thread_id LIMIT 50";

/// The thread root of the type-0 row at `?2` when it shows in a thread (its root held before it),
/// for the search hit, pin and reply views (fix round 1, M3).
pub(super) fn shown_thread_root(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<Option<[u8; 16]>, StorageError> {
    c.query_row(
        &format!(
            "SELECT m.thread_id FROM app_messages m WHERE m.group_id=?1 AND m.seq=?2 AND m.type=0 \
             AND m.thread_id IS NOT NULL AND {HELD_ROOT}"
        ),
        params![group_id.as_slice(), seq as i64],
        |r| r.get(0),
    )
    .optional()
    .map_err(Into::into)
}

pub(super) struct StoredMessage<'a> {
    pub group_id: &'a [u8; 16],
    pub seq: u64,
    pub epoch: u64,
    pub recv_ts: u64,
    pub status: i64,
    pub reason: &'a str,
    pub sender_user: Option<&'a [u8; 16]>,
    pub sender_device: &'a [u8; 16],
    pub sender_leaf: Option<u32>,
    pub sender_sig_key: Option<&'a [u8]>,
    pub sender_kind: Option<u8>,
    pub sender_tier: Option<u8>,
    pub msg_id: Option<&'a [u8; 16]>,
    pub ty: Option<u8>,
    pub reply_to: Option<&'a [u8; 16]>,
    /// The envelope's `thread_id`; `insert_message` stores it for a type-0 row only.
    pub thread_id: Option<&'a [u8; 16]>,
    pub body: &'a str,
    pub envelope: Option<&'a [u8]>,
    pub franking_tag: &'a [u8; 32],
    pub mention: bool,
}
/// The fold shape `(type, msg_id, reply_to)` of a row.
pub(super) type FoldShape = (Option<i64>, Option<[u8; 16]>, Option<[u8; 16]>);

/// Stores a row as delivered live (provenance 0). Live beats archive and shared (protocol/06
/// § Restore), but only a live row that was decrypted and authenticated replaces a restored or
/// shared copy held at the same `(group_id, seq)`: status ok with the kind its MLS credential gave
/// (a member's row, validated against its leaf, or this device's own adopted upload). A marker, a
/// pruned row or a row that failed brings no content to trust and keeps the copy and its
/// provenance (rulings R50, security review #4). A deletion or removal marker (status 2) always
/// wins: it only lowers trust, so it blanks the copy in place (ruling R54) and un-archives it, so the deletion travels in the next chunk (R55). A replaced or blanked
/// copy's fold target is refolded. Answers whether the live row was stored.
///
/// A Bot's store keeps no text of a message: its row has an empty body and no envelope, whoever sent it. The rule is here,
/// where every opened message comes in, so that no caller can forget it.
pub(super) fn insert_message(
    c: &rusqlite::Connection,
    m: &StoredMessage<'_>,
) -> Result<bool, StorageError> {
    let key = params![m.group_id.as_slice(), m.seq as i64];
    let replaced: Option<FoldShape> = c
        .query_row(
            "SELECT type,msg_id,reply_to FROM app_messages WHERE group_id=?1 AND seq=?2 \
             AND provenance<>0",
            key,
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some(shape) = replaced {
        if !(m.status == STATUS_OK && m.sender_kind.is_some()) {
            if m.status == STATUS_DELETED {
                c.execute(
                    "UPDATE app_messages SET status=2,body='',envelope=NULL,reason='', \
                     edit_body=NULL,edit_seq=0, \
                     archived=CASE WHEN status=2 THEN archived ELSE 0 END \
                     WHERE group_id=?1 AND seq=?2",
                    key,
                )?;
                super::search::index_fold(c, m.group_id, m.seq)?;
                refold_shape(c, m.group_id, shape)?;
            }
            return Ok(false);
        }
        c.execute("DELETE FROM app_messages WHERE group_id=?1 AND seq=?2", key)?;
    }
    let (body, envelope, mention) = match (m.body, m.envelope, m.mention) {
        ("", None, false) => ("", None, false),
        _ if super::bot_identity::is_bot_store(c)? => ("", None, false),
        text => text,
    };
    c.execute(
        "INSERT INTO app_messages \
         (group_id,seq,epoch,recv_ts,status,reason,sender_user,sender_device, \
          sender_leaf,sender_sig_key,sender_kind,sender_tier,msg_id,type,body,envelope,franking_tag,mention,reply_to,thread_id) \
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19, \
         ?20)",
        params![
            m.group_id.as_slice(),
            m.seq as i64,
            m.epoch as i64,
            m.recv_ts as i64,
            m.status,
            m.reason,
            m.sender_user.map(|v| v.as_slice()),
            m.sender_device.as_slice(),
            m.sender_leaf,
            m.sender_sig_key,
            m.sender_kind,
            m.sender_tier,
            m.msg_id.map(|v| v.as_slice()),
            m.ty,
            body,
            envelope,
            m.franking_tag.as_slice(),
            i64::from(mention),
            m.reply_to.map(|v| v.as_slice()),
            // web3.7: a thread is a property of a message (type 0); a fold names its target only.
            // Wave C: in every text group, DMs and group DMs included.
            m.thread_id.filter(|_| m.ty == Some(0)).map(|v| v.as_slice()),
        ],
    )?;
    super::search::index_fold(c, m.group_id, m.seq)?;
    if let Some(shape) = replaced {
        refold_shape(c, m.group_id, shape)?;
    }
    Ok(true)
}

/// Refolds the target of a row of this shape in full, and indexes it again.
pub(super) fn refold_shape(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    (ty, msg_id, reply_to): FoldShape,
) -> Result<(), StorageError> {
    if let Some(target) = fold::target_of(ty, msg_id, reply_to) {
        fold::refold(c, group_id, &target, &fold::FoldScope::Full, None, None)?;
        if let Some(row) = fold::resolve(c, group_id, &target)? {
            super::search::index_fold(c, group_id, row.seq)?;
        }
    }
    Ok(())
}

pub(super) fn refold_insert(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    env: &Envelope,
    sender_user: &[u8; 16],
    sender_device: &[u8; 16],
    own: Option<&Own>,
) -> Result<(), StorageError> {
    let ty = env.kind.as_u8();
    let target = fold::target_of(
        Some(i64::from(ty)),
        Some(*env.msg_id.as_bytes()),
        env.reply_to.as_ref().map(|m| *m.as_bytes()),
    );
    if let Some(target) = target {
        fold::refold(
            c,
            group_id,
            &target,
            &fold::scope_of(Some(i64::from(ty)), Some(*sender_user), &env.body),
            Some(&FoldTrigger {
                seq,
                ty,
                sender_user: *sender_user,
                sender_device: *sender_device,
            }),
            own,
        )?;
        if let Some(row) = fold::resolve(c, group_id, &target)? {
            super::search::index_fold(c, group_id, row.seq)?;
        }
    }
    Ok(())
}
#[allow(dead_code)] // The creation time is part of the persisted row for later sync operations.
pub(super) struct OutboxRow {
    pub group_id: [u8; 16],
    pub envelope: Vec<u8>,
    pub created: i64,
    pub state: i64,
    pub epoch: i64,
}
pub(super) fn outbox_row(
    c: &rusqlite::Connection,
    id: &[u8; 16],
) -> Result<Option<OutboxRow>, StorageError> {
    c.query_row(
        "SELECT group_id,envelope,created,state,epoch FROM app_outbox WHERE msg_id=?1",
        [id.as_slice()],
        |r| {
            Ok(OutboxRow {
                group_id: r.get(0)?,
                envelope: r.get(1)?,
                created: r.get(2)?,
                state: r.get(3)?,
                epoch: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}
fn not_found() -> ClientError {
    ClientError::new(E_CORE_NOT_FOUND, "")
}

fn no_attachment() -> ClientError {
    ClientError::new(E_CORE_NOT_FOUND, "no such attachment")
}

fn bot_send_conflict() -> ClientError {
    ClientError::new(
        E_CORE_STATE,
        "bot send attempt conflicts with durable intent",
    )
}

fn id_hex(id: &[u8; 16]) -> String {
    let mut s = String::with_capacity(32);
    for b in id {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn bot_send_op_key(operation: &[u8; 16]) -> String {
    format!("bot_send_op_{}", id_hex(operation))
}

fn bot_send_attempt_key(operation: &[u8; 16], attempt: &[u8; 16]) -> String {
    format!("bot_send_try_{}_{}", id_hex(operation), id_hex(attempt))
}

/// The operation and the attempt that `bot_send_attempt_key` made `key` of.
fn send_attempt_ids(key: &str) -> Option<([u8; 16], [u8; 16])> {
    let (operation, attempt) = key.strip_prefix("bot_send_try_")?.split_once('_')?;
    let id = |hex: &str| -> Option<[u8; 16]> {
        (hex.len() == 32)
            .then(|| u128::from_str_radix(hex, 16).ok())
            .flatten()
            .map(u128::to_be_bytes)
    };
    Some((id(operation)?, id(attempt)?))
}

fn encode_bot_send_row(row: &BotSendRow) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(12)
        .uint(1)
        .uint(row.state)
        .opt_bytes(row.predecessor.as_ref().map(|v| v.as_slice()))
        .bytes(&row.request_hash)
        .uint(row.original_now)
        .uint(row.generation)
        .bytes(&row.message)
        .opt_uint(row.epoch)
        .opt_uint(row.class)
        .opt_bytes(row.ciphertext_hash.as_ref().map(|v| v.as_slice()))
        .opt_bytes(row.upload.as_deref())
        .opt_bytes(row.receipt.as_deref());
    e.into_vec()
}

fn decode_bot_send_row(bytes: &[u8]) -> Result<BotSendRow, ClientError> {
    let row = decode_strict(bytes, |d| {
        d.array(12)?;
        if d.uint()? != 1 {
            return Err(crate::cbor::CborError::WrongArrayLen {
                expected: 12,
                actual: 0,
            });
        }
        let state = d.uint()?;
        if state > BOT_SEND_UNKNOWN {
            return Err(crate::cbor::CborError::WrongArrayLen {
                expected: 12,
                actual: 0,
            });
        }
        Ok(BotSendRow {
            state,
            predecessor: d.opt_bytes_exact::<16>()?,
            request_hash: d.bytes_exact()?,
            original_now: d.uint()?,
            generation: d.uint()?,
            message: d.bytes_exact()?,
            epoch: d.opt_uint()?,
            class: d.opt_uint()?,
            ciphertext_hash: d.opt_bytes_exact::<32>()?,
            upload: d.opt_bytes()?.map(ToOwned::to_owned),
            receipt: d.opt_bytes()?.map(ToOwned::to_owned),
        })
    })
    .map_err(|_| ClientError::new(E_CORE_STORAGE, "bot send journal is malformed"))?;
    let fields_match = match row.state {
        BOT_SEND_PREPARING => {
            row.epoch.is_none()
                && row.class.is_none()
                && row.ciphertext_hash.is_none()
                && row.upload.is_none()
                && row.receipt.is_none()
        }
        BOT_SEND_PENDING => {
            row.epoch.is_some()
                && row.class.is_some()
                && row.ciphertext_hash.is_some()
                && row.upload.is_some()
                && row.receipt.is_none()
        }
        BOT_SEND_ACCEPTED | BOT_SEND_CLOSED | BOT_SEND_UNKNOWN => {
            row.epoch.is_some()
                && row.class.is_some()
                && row.ciphertext_hash.is_some()
                && row.upload.is_some()
                && row.receipt.is_some()
        }
        _ => false,
    };
    if row.message == [0; 16]
        || row.predecessor == Some([0; 16])
        || row.original_now > i64::MAX as u64
        || row.generation > i64::MAX as u64
        || row.epoch.is_some_and(|v| v > i64::MAX as u64)
        || row.class.is_some_and(|v| v > 1)
        || !fields_match
    {
        return Err(ClientError::new(
            E_CORE_STORAGE,
            "bot send journal is malformed",
        ));
    }
    if let Some(upload) = row.upload.as_deref() {
        let (epoch, hash, class) = bot_send_upload_fields(upload)?;
        if row.epoch != Some(epoch) || row.ciphertext_hash != Some(hash) || row.class != Some(class)
        {
            return Err(ClientError::new(
                E_CORE_STORAGE,
                "bot send ciphertext journal is inconsistent",
            ));
        }
    }
    if let Some(receipt) = row.receipt.as_deref() {
        if receipt.len() > 512 {
            return Err(ClientError::new(
                E_CORE_STORAGE,
                "bot send receipt journal is malformed",
            ));
        }
        let decoded = decode_bot_send_receipt(receipt).map_err(|_| {
            ClientError::new(E_CORE_STORAGE, "bot send receipt journal is malformed")
        })?;
        let outcome_matches = matches!(
            (row.state, decoded.outcome),
            (BOT_SEND_ACCEPTED, 1) | (BOT_SEND_CLOSED, 0) | (BOT_SEND_UNKNOWN, 2)
        );
        if !outcome_matches
            || row.predecessor != decoded.predecessor
            || row.generation != decoded.generation
            || row.epoch != Some(decoded.epoch)
            || row.class != Some(decoded.class)
            || row.ciphertext_hash != Some(decoded.ciphertext_hash)
        {
            return Err(ClientError::new(
                E_CORE_STORAGE,
                "bot send receipt journal is inconsistent",
            ));
        }
    }
    Ok(row)
}

/// One row of the mention rescan: seq, sender, body, stored flag, reply target.
type RescanRow = (i64, [u8; 16], String, i64, Option<[u8; 16]>);

type BotSendOperationTuple = (
    [u8; 16],
    [u8; 16],
    [u8; 16],
    [u8; 16],
    [u8; 16],
    [u8; 32],
    [u8; 16],
);

fn decode_bot_send_operation(bytes: &[u8]) -> Result<BotSendOperationTuple, ClientError> {
    decode_strict(bytes, |d| {
        d.array(8)?;
        if d.uint()? != 1 {
            return Err(crate::cbor::CborError::WrongArrayLen {
                expected: 8,
                actual: 0,
            });
        }
        Ok((
            d.bytes_exact()?,
            d.bytes_exact()?,
            d.bytes_exact()?,
            d.bytes_exact()?,
            d.bytes_exact()?,
            d.bytes_exact()?,
            d.bytes_exact()?,
        ))
    })
    .map_err(|_| ClientError::new(E_CORE_STORAGE, "bot send operation journal is malformed"))
}

fn encode_bot_send_operation(
    installation: &[u8; 16],
    user: &[u8; 16],
    device: &[u8; 16],
    community: &[u8; 16],
    group: &[u8; 16],
    request_hash: &[u8; 32],
    current_attempt: &[u8; 16],
) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(8)
        .uint(1)
        .bytes(installation)
        .bytes(user)
        .bytes(device)
        .bytes(community)
        .bytes(group)
        .bytes(request_hash)
        .bytes(current_attempt);
    e.into_vec()
}

fn bot_send_upload_fields(upload: &[u8]) -> Result<(u64, [u8; 32], u64), ClientError> {
    let (epoch, ciphertext, class) = decode_strict(upload, |d| {
        d.array(3)?;
        Ok((d.uint()?, d.bytes()?.to_vec(), d.uint()?))
    })
    .map_err(|_| ClientError::new(E_CORE_STORAGE, "bot send upload is malformed"))?;
    checked("epoch", epoch)?;
    if class > 1 {
        return Err(ClientError::new(
            E_CORE_STORAGE,
            "bot send class is malformed",
        ));
    }
    Ok((epoch, Sha256::digest(&ciphertext).into(), class))
}

/// The start of an attempt in the send journal. A Bot keeps every attempt it made, each with its ciphertext, so a search
/// through them reads no more than this.
struct AttemptHead {
    state: u64,
    request_hash: [u8; 32],
    message: [u8; 16],
}

impl AttemptHead {
    /// Whether the server has answered, or the group's feed has brought the post, which takes it out of the outbox.
    fn is_settled(&self, c: &rusqlite::Connection) -> Result<bool, StorageError> {
        Ok(match self.state {
            BOT_SEND_PREPARING => false,
            BOT_SEND_PENDING => outbox_row(c, &self.message)?.is_none(),
            _ => true,
        })
    }
}

/// The keys of all attempts with enough of each for `attempt_head`.
const SEND_ATTEMPT_HEADS: &str =
    "SELECT k,substr(v,1,96) FROM app_meta WHERE k>='bot_send_try_' AND k<'bot_send_try`'";

fn attempt_head(head: &[u8]) -> Option<AttemptHead> {
    let mut d = crate::cbor::Decoder::new(head);
    d.array(12).ok()?;
    d.uint().ok()?;
    let state = d.uint().ok()?;
    d.opt_bytes_exact::<16>().ok()?;
    let request_hash = d.bytes_exact().ok()?;
    d.uint().ok()?;
    d.uint().ok()?;
    Some(AttemptHead {
        state,
        request_hash,
        message: d.bytes_exact().ok()?,
    })
}

/// Whether an attempt was never sealed; `drop` takes it out of the send journal, and its post out of the outbox. The
/// operation goes back to the attempt before it, which is closed, or goes too. A row that does not decode is left to its
/// reader, which refuses it.
fn forget_unsealed_send(
    c: &rusqlite::Connection,
    op_key: &str,
    attempt_key: &str,
    drop: bool,
) -> Result<bool, StorageError> {
    let attempt = super::schema::meta_get(c, attempt_key)?;
    let operation = super::schema::meta_get(c, op_key)?.map(|raw| decode_bot_send_operation(&raw));
    let (Some(Ok(attempt)), Ok(operation)) = (
        attempt.map(|raw| decode_bot_send_row(&raw)),
        operation.transpose(),
    ) else {
        return Ok(false);
    };
    if attempt.state != BOT_SEND_PREPARING {
        return Ok(false);
    }
    if !drop {
        return Ok(true);
    }
    c.execute(
        "DELETE FROM app_outbox WHERE msg_id=?1 AND state=?2",
        params![attempt.message.as_slice(), OUTBOX_QUEUED],
    )?;
    super::schema::meta_del(c, attempt_key)?;
    match (attempt.predecessor, operation) {
        (Some(before), Some((installation, user, device, community, group, _, _))) => {
            let row = encode_bot_send_operation(
                &installation,
                &user,
                &device,
                &community,
                &group,
                &BOT_SEND_NO_HASH,
                &before,
            );
            super::schema::meta_put(c, op_key, &row)?;
        }
        _ => super::schema::meta_del(c, op_key)?,
    }
    Ok(true)
}

/// How many rows of the send journal hold the hash of a request that is settled, or was never sealed, where Bots before
/// this rule left them; `drop` takes them out. A row that does not decode is left to its reader, which refuses it.
pub(super) fn left_request_hashes(
    c: &rusqlite::Connection,
    drop: bool,
) -> Result<usize, StorageError> {
    let read = |sql: &str| -> Result<Vec<(String, Vec<u8>)>, StorageError> {
        let mut statement = c.prepare(sql)?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    };
    let mut found = 0;
    for (key, head) in read(SEND_ATTEMPT_HEADS)? {
        match attempt_head(&head) {
            Some(AttemptHead {
                state: BOT_SEND_PREPARING,
                ..
            }) => {
                if let Some(operation) = key.get(13..45)
                    && forget_unsealed_send(c, &format!("bot_send_op_{operation}"), &key, drop)?
                {
                    found += 1;
                }
                continue;
            }
            Some(head) if head.request_hash != BOT_SEND_NO_HASH && head.is_settled(c)? => {}
            _ => continue,
        }
        let raw = super::schema::meta_get(c, &key)?.unwrap_or_default();
        if let Ok(mut row) = decode_bot_send_row(&raw) {
            found += 1;
            if drop {
                row.request_hash = BOT_SEND_NO_HASH;
                super::schema::meta_put(c, &key, &encode_bot_send_row(&row))?;
            }
        }
    }
    for (key, raw) in read("SELECT k,v FROM app_meta WHERE k>='bot_send_op_' AND k<'bot_send_op`'")?
    {
        let Ok((installation, user, device, community, group, hash, current)) =
            decode_bot_send_operation(&raw)
        else {
            continue;
        };
        if hash == BOT_SEND_NO_HASH {
            continue;
        }
        let attempt = format!(
            "bot_send_try_{}_{}",
            key.trim_start_matches("bot_send_op_"),
            id_hex(&current)
        );
        let head = super::schema::meta_get(c, &attempt)?.and_then(|raw| attempt_head(&raw));
        if let Some(head) = head
            && head.is_settled(c)?
        {
            found += 1;
            if !drop {
                continue;
            }
            let row = encode_bot_send_operation(
                &installation,
                &user,
                &device,
                &community,
                &group,
                &BOT_SEND_NO_HASH,
                &current,
            );
            super::schema::meta_put(c, &key, &row)?;
        }
    }
    Ok(found)
}

impl ClientCore {
    /// `read` behind one non-generic instance: each reader of web-2b adds its closure body and not
    /// another copy of the storage unit (wasm size, the task 3 budget).
    #[inline(never)]
    fn read_dyn(
        &self,
        f: &mut dyn FnMut(&rusqlite::Connection) -> Result<(), StorageError>,
    ) -> Result<(), ClientError> {
        self.read(f)
    }

    /// `write` for a statement-only unit behind one non-generic instance (wasm size).
    #[inline(never)]
    fn write_dyn(
        &mut self,
        f: &mut dyn FnMut(&rusqlite::Connection) -> Result<(), StorageError>,
    ) -> Result<(), ClientError> {
        self.write(|_, u| u.with_conn(f).map_err(Into::into))
    }

    /// `read_dyn` for a closure that produces a value.
    fn read_one<T>(
        &self,
        f: impl FnOnce(&rusqlite::Connection) -> Result<T, StorageError>,
    ) -> Result<T, ClientError> {
        let mut f = Some(f);
        let mut out = None;
        self.read_dyn(&mut |c| {
            if let Some(f) = f.take() {
                out = Some(f(c)?);
            }
            Ok(())
        })?;
        out.ok_or_else(|| ClientError::new(E_CORE_STORAGE, "the read produced no value"))
    }

    /// The group's head clamp for a marker, after the own-identity and group-state checks.
    fn marker_target(&self, id: &[u8; 16], seq: u64, now: u64) -> Result<(i64, i64), ClientError> {
        self.own()?;
        let now = checked("now", now)?;
        let row = self.read(|c| group_row(c, id))?.ok_or_else(not_found)?;
        if row.state == STATE_GONE {
            return Err(ClientError::new(
                E_CORE_STATE,
                format!("group state {}", row.state),
            ));
        }
        let target = seq.min((row.next_seq - 1) as u64);
        Ok((checked("seq", target)?, now))
    }

    /// Advance this device's read marker, clamped to the group's current head. It covers the
    /// group's top-level rows only; a thread's replies have their own marker
    /// (`mark_thread_read`). Forward only: `set_read_marker` moves it back.
    pub fn mark_read(&mut self, id: &[u8; 16], seq: u64, now: u64) -> Result<(), ClientError> {
        let (target, now) = self.marker_target(id, seq, now)?;
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(
                    "INSERT INTO app_read_state (group_id, last_read_seq, last_read_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT (group_id) DO UPDATE SET last_read_seq = MAX(last_read_seq, excluded.last_read_seq), \
                     last_read_at = excluded.last_read_at",
                    params![id.as_slice(), target, now],
                )?;
                account_record::record_read(c, id, None, target, now)
            })?;
            Ok(())
        })
    }

    /// Sets the group's read marker to `min(seq, head)`, lower or higher ("Mark unread").
    pub fn set_read_marker(
        &mut self,
        id: &[u8; 16],
        seq: u64,
        now: u64,
    ) -> Result<(), ClientError> {
        let (target, now) = self.marker_target(id, seq, now)?;
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(
                    "INSERT INTO app_read_state (group_id, last_read_seq, last_read_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT (group_id) DO UPDATE SET last_read_seq = excluded.last_read_seq, \
                     last_read_at = excluded.last_read_at",
                    params![id.as_slice(), target, now],
                )?;
                // A move back ("Mark unread") stays on this device; a move forward syncs.
                account_record::record_read(c, id, None, target, now)
            })?;
            Ok(())
        })
    }

    /// The group's read marker; 0 when there is none.
    pub fn read_marker(&self, id: &[u8; 16]) -> Result<u64, ClientError> {
        self.own()?;
        self.read_one(|c| {
            Ok(c.query_row(
                "SELECT last_read_seq FROM app_read_state WHERE group_id = ?1",
                [id.as_slice()],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0) as u64)
        })
    }

    fn write_thread_marker(
        &mut self,
        id: &[u8; 16],
        root: &[u8; 16],
        seq: u64,
        now: u64,
        forward_only: bool,
    ) -> Result<(), ClientError> {
        let (target, now) = self.marker_target(id, seq, now)?;
        let sql = if forward_only {
            "INSERT INTO app_thread_read_state (group_id, root, last_read_seq, last_read_at) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (group_id, root) DO UPDATE SET last_read_seq = MAX(last_read_seq, excluded.last_read_seq), \
             last_read_at = excluded.last_read_at"
        } else {
            "INSERT INTO app_thread_read_state (group_id, root, last_read_seq, last_read_at) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (group_id, root) DO UPDATE SET last_read_seq = excluded.last_read_seq, \
             last_read_at = excluded.last_read_at"
        };
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(sql, params![id.as_slice(), root.as_slice(), target, now])?;
                account_record::record_read(c, id, Some(root), target, now)
            })?;
            Ok(())
        })
    }

    /// Advance one thread's read marker, clamped to the group's head; forward only.
    pub fn mark_thread_read(
        &mut self,
        id: &[u8; 16],
        root: &[u8; 16],
        seq: u64,
        now: u64,
    ) -> Result<(), ClientError> {
        self.write_thread_marker(id, root, seq, now, true)
    }

    /// Sets one thread's read marker to `min(seq, head)`, lower or higher.
    pub fn set_thread_read_marker(
        &mut self,
        id: &[u8; 16],
        root: &[u8; 16],
        seq: u64,
        now: u64,
    ) -> Result<(), ClientError> {
        self.write_thread_marker(id, root, seq, now, false)
    }

    /// One thread's read marker; 0 when there is none.
    pub fn thread_read_marker(&self, id: &[u8; 16], root: &[u8; 16]) -> Result<u64, ClientError> {
        self.own()?;
        self.read_one(|c| {
            Ok(c.query_row(
                "SELECT last_read_seq FROM app_thread_read_state WHERE group_id = ?1 AND root = ?2",
                [id.as_slice(), root.as_slice()],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0) as u64)
        })
    }

    /// Per-group unread and mention counts for joined or resyncing groups. `unread` and the
    /// last-row fields count top-level rows against the group marker; `mentions` adds each
    /// thread's unread mentions against that thread's own marker (the channel's mention badge
    /// covers its threads, its unread count does not).
    pub fn activity(&self) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        type ActivityRow = ([u8; 16], i64, i64, i64, i64, i64);
        let rows: Vec<ActivityRow> = self.read(|c| {
            let mut stmt = c.prepare(&activity_sql())?;
            stmt.query_map([own.user_id.as_slice()], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
        })?;
        let mut e = Encoder::new();
        e.array(rows.len());
        for (id, unread, mentions, last_seq, last_ts, last_read_seq) in rows {
            e.array(6)
                .bytes(&id)
                .uint(unread as u64)
                .uint(mentions as u64)
                .uint(last_seq as u64)
                .uint(last_ts as u64)
                .uint(last_read_seq as u64);
        }
        Ok(e.into_vec())
    }

    /// Blocks `user` on this device; a repeat keeps the first `since`. Blocking yourself is
    /// refused.
    pub fn block_user(&mut self, user: &[u8; 16], now: u64) -> Result<(), ClientError> {
        let own = self.own()?;
        if &own.user_id == user {
            return Err(ClientError::new(E_CORE_INPUT, "cannot block yourself"));
        }
        let now = checked("now", now)?;
        self.write(|_, u| {
            u.with_conn(|c| {
                let added = c.execute(
                    "INSERT OR IGNORE INTO app_blocked_users (user_id, since) VALUES (?1, ?2)",
                    params![user.as_slice(), now],
                )?;
                if added == 1 {
                    account_record::record_block(c, user, Some(now as u64), now as u64)?;
                }
                Ok(())
            })?;
            Ok(())
        })
    }

    /// Lifts a block at Unix seconds `now`; unblocking a user who is not blocked is a no-op. A
    /// lifted block is recorded for account sync (protocol/06 § Account record), a synced-only
    /// block (a live synced entry and no local row) included: its tombstone is what lifts it.
    pub fn unblock_user(&mut self, user: &[u8; 16], now: u64) -> Result<(), ClientError> {
        self.own()?;
        let now = checked("now", now)?;
        self.write(|_, u| {
            u.with_conn(|c| {
                let removed = c.execute(
                    "DELETE FROM app_blocked_users WHERE user_id = ?1",
                    [user.as_slice()],
                )?;
                if removed > 0 || account_record::synced_block_live(c, user)? {
                    account_record::record_block(c, user, None, now as u64)?;
                }
                Ok(())
            })?;
            Ok(())
        })
    }

    /// The effective block list: CBOR `[[user_id, since]…]`, ordered by user id. It is this
    /// device's block table together with every live synced block (protocol/06 § Account record,
    /// "Effects wait until the device knows their subject"): a synced block gates at once, pinned
    /// or not, while the local table only grows for pinned users. A user in both keeps the local
    /// `since`.
    pub fn blocked_users(&self) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let rows: std::collections::BTreeMap<[u8; 16], u64> = self.read(|c| {
            let mut rows: std::collections::BTreeMap<[u8; 16], u64> =
                account_record::synced_live_blocks(c)?.into_iter().collect();
            let mut stmt = c.prepare("SELECT user_id, since FROM app_blocked_users")?;
            let local =
                stmt.query_map([], |r| Ok((r.get::<_, [u8; 16]>(0)?, r.get::<_, i64>(1)?)))?;
            for row in local {
                let (user, since) = row?;
                rows.insert(user, since.max(0) as u64);
            }
            Ok(rows)
        })?;
        let mut e = Encoder::new();
        e.array(rows.len());
        for (user, since) in rows {
            e.array(2).bytes(&user).uint(since);
        }
        Ok(e.into_vec())
    }

    /// The mentions inbox: shown type-0 rows flagged as a mention (a token, `@everyone` or a reply
    /// to me) from other, unblocked users in joined or resyncing groups, newest first by
    /// `(recv_ts, group_id, seq)`, strictly below the cursor (`before_ts` 0 starts from the
    /// newest). CBOR `[[group_id, seq, msg_id, thread_root|null, sender_user, recv_ts, unread,
    /// excerpt, why, holds, count]…]`; `unread` is against the row's own marker, its thread's or its
    /// group's. `why`: 0 it names me or a role of mine, 1 it replies to me, 2 it is for
    /// everyone and its sender may write to everyone; the first that is so, a role last. 3 none
    /// of them is so any more (an edit, a role I lost). `holds` names a message that is no text, with an empty
    /// excerpt: 1 `count` pictures, 2 as many GIFs, 3 as many files, 4 a poll of the Bot; 0
    /// otherwise.
    pub fn mentions(
        &self,
        before_ts: u64,
        before_group: &[u8; 16],
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        if !(1..=50).contains(&limit) {
            return Err(ClientError::new(E_CORE_INPUT, "limit out of range"));
        }
        let clamp = |v: u64| v.min(i64::MAX as u64) as i64;
        type MentionRow = (
            [u8; 16],
            i64,
            [u8; 16],
            Option<[u8; 16]>,
            Vec<u8>,
            i64,
            i64,
            String,
            u64,
            (u64, usize),
        );
        let rows: Vec<MentionRow> = self.read(|c| {
            let mut stmt = c.prepare(&mentions_sql())?;
            stmt.query_map(
                params![
                    own.user_id.as_slice(),
                    clamp(before_ts),
                    before_group.as_slice(),
                    clamp(before_seq),
                    limit
                ],
                |r| {
                    let (group, body): ([u8; 16], String) = (r.get(0)?, r.get(7)?);
                    let reply_to: Option<[u8; 16]> = r.get(8)?;
                    let envelope: Option<Vec<u8>> = r.get(9)?;
                    let bot = r.get::<_, Option<u8>>(10)? == Some(Kind::Bot as u8);
                    let holds = if body.trim().is_empty() {
                        files_of(envelope.as_deref())
                    } else if bot && final_poll_marker(&body).is_some() {
                        (4, 1)
                    } else {
                        (0, 0)
                    };
                    let row = (
                        group,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get::<_, Vec<u8>>(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        body,
                    );
                    Ok((row, reply_to, holds))
                },
            )?
            .map(|found| {
                let (row, reply_to, holds) = found?;
                let why =
                    why_mentioned(c, &row.0, &row.4, &row.7, reply_to.as_ref(), &own.user_id)?;
                let (group, seq, msg, root, sender, ts, unread, body) = row;
                Ok((group, seq, msg, root, sender, ts, unread, body, why, holds))
            })
            .collect()
        })?;
        let mut e = Encoder::new();
        e.array(rows.len());
        for (group, seq, msg, root, sender, ts, unread, body, why, (holds, count)) in rows {
            e.array(11).bytes(&group).uint(seq as u64).bytes(&msg);
            match root {
                Some(r) => e.bytes(&r),
                None => e.null(),
            };
            e.bytes(&sender)
                .uint(ts as u64)
                .uint(unread as u64)
                .text(&if holds == 0 {
                    excerpt(&body, EXCERPT_CHARS)
                } else {
                    String::new()
                })
                .uint(why)
                .uint(holds)
                .uint(count as u64);
        }
        Ok(e.into_vec())
    }

    /// The group's threads with an unread reply from another user, each against its own marker:
    /// CBOR `[[root_msg_id, unread, mentions, last_read_seq]…]`, ordered by root.
    pub fn thread_activity(&self, id: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let thread = format!("(m.thread_id IS NOT NULL AND {HELD_ROOT})");
        let rows: Vec<([u8; 16], i64, i64, i64)> = self.read(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT m.thread_id, COUNT(*), COALESCE(SUM(m.mention), 0), \
                 COALESCE((SELECT t.last_read_seq FROM app_thread_read_state t \
                           WHERE t.group_id = m.group_id AND t.root = m.thread_id), 0) AS lr \
                 FROM app_messages m WHERE m.group_id = ?1 AND m.status = 0 AND m.type = 0 AND {thread} \
                 AND m.sender_user <> ?2 AND m.sender_user NOT IN (SELECT user_id FROM app_blocked_effective) AND m.seq > lr AND m.provenance = 0 GROUP BY m.thread_id ORDER BY m.thread_id"
            ))?;
            stmt.query_map(params![id.as_slice(), own.user_id.as_slice()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
        })?;
        let mut e = Encoder::new();
        e.array(rows.len());
        for (root, unread, mentions, last_read_seq) in rows {
            e.array(4)
                .bytes(&root)
                .uint(unread as u64)
                .uint(mentions as u64)
                .uint(last_read_seq as u64);
        }
        Ok(e.into_vec())
    }
}

/// True when `reply_to` names a held message `own` sent (a reply to me counts as a mention); false
/// for an unheld target. Computed at store time, as the token flag is.
pub(super) fn replies_to_me(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    reply_to: Option<&[u8; 16]>,
    own: &[u8; 16],
) -> Result<bool, StorageError> {
    let Some(target) = reply_to else {
        return Ok(false);
    };
    Ok(
        super::fold::resolve(c, group, target)?
            .is_some_and(|t| t.sender_user.as_ref() == Some(own)),
    )
}

/// Why a flagged message from `sender` counts as a mention of `own`, as [`ClientCore::mentions`] says it.
fn why_mentioned(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    sender: &[u8],
    body: &str,
    reply_to: Option<&[u8; 16]>,
    own: &[u8; 16],
) -> Result<u64, StorageError> {
    let has = |n: &[u8]| body.as_bytes().windows(n.len()).any(|w| w == n);
    if has(&mention_needle(own)) {
        return Ok(0);
    }
    if replies_to_me(c, group, reply_to, own)? {
        return Ok(1);
    }
    let broadcast = match sender.try_into() {
        Ok(sender) => broadcast_ok(c, group, sender)?,
        Err(_) => false,
    };
    if broadcast && (has(b"<@everyone>") || has(b"<@here>")) {
        return Ok(2);
    }
    let (roles, mentionable) = (own_roles_of(c, group)?, mentionable_of(c, group)?);
    Ok(
        if mentions_me_gated(body, own, &roles, &mentionable, broadcast) {
            0
        } else {
            3
        },
    )
}

/// The types of a picture the chat draws (the browser client's thumb.ts); any other file is a card there.
pub const RENDERABLE_IMAGE: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/// What the files of a stored envelope are and how many, as [`ClientCore::mentions`] says it. Pictures and other files
/// together are files.
fn files_of(envelope: Option<&[u8]>) -> (u64, usize) {
    let files = envelope
        .and_then(|bytes| Envelope::decode(bytes).ok())
        .map_or_else(Vec::new, |e| e.attachments);
    let all = |mimes: &[&str]| files.iter().all(|f| mimes.contains(&f.mime.as_str()));
    let holds = if files.is_empty() {
        0
    } else if all(&["image/gif"]) {
        2
    } else if all(&RENDERABLE_IMAGE) {
        1
    } else {
        3
    };
    (holds, files.len())
}

/// `before_seq` as SQLite's bound (a value above its signed range is later than every stored
/// sequence, so 0: from the newest), after the page size's range check (1..=200).
fn page_bound(before_seq: u64, limit: u32) -> Result<i64, ClientError> {
    if !(1..=200).contains(&limit) {
        return Err(ClientError::new(E_CORE_INPUT, "limit out of range"));
    }
    Ok(if before_seq > i64::MAX as u64 {
        0
    } else {
        before_seq as i64
    })
}

/// One row of a `timeline_select!` query, before its view is built.
struct RawRow {
    seq: i64,
    epoch: i64,
    recv_ts: i64,
    status: i64,
    reason: String,
    sender_user: Option<Vec<u8>>,
    sender_device: Vec<u8>,
    sender_kind: Option<i64>,
    sender_tier: Option<i64>,
    msg_id: Option<[u8; 16]>,
    ty: Option<i64>,
    body: String,
    edit_body: Option<String>,
    edit_seq: i64,
    reply_to: Option<[u8; 16]>,
    envelope: Option<Vec<u8>>,
    mention: i64,
    is_target: bool,
    thread_id: Option<[u8; 16]>,
    thread_count: i64,
    thread_last: Option<i64>,
    provenance: i64,
    shared_by: Option<[u8; 16]>,
}

/// The views of a `timeline_select!` query's rows, in the query's order: one non-generic
/// instance for every timeline read (wasm size).
#[inline(never)]
fn timeline_views(
    c: &rusqlite::Connection,
    sql: &str,
    args: &[&dyn rusqlite::ToSql],
    id: &[u8; 16],
    own_user: &[u8; 16],
) -> Result<Vec<wire::TimelineView>, StorageError> {
    let mut s = c.prepare(sql)?;
    let it = s.query_map(args, |r| {
        Ok(RawRow {
            seq: r.get(0)?,
            epoch: r.get(1)?,
            recv_ts: r.get(2)?,
            status: r.get(3)?,
            reason: r.get(4)?,
            sender_user: r.get(5)?,
            sender_device: r.get(6)?,
            sender_kind: r.get(7)?,
            sender_tier: r.get(8)?,
            msg_id: r.get(9)?,
            ty: r.get(10)?,
            body: r.get(11)?,
            edit_body: r.get(12)?,
            edit_seq: r.get(13)?,
            reply_to: r.get(14)?,
            envelope: r.get(15)?,
            mention: r.get(16)?,
            is_target: r.get::<_, i64>(17)? != 0,
            thread_id: r.get(18)?,
            thread_count: r.get(19)?,
            thread_last: r.get(20)?,
            provenance: r.get(21)?,
            shared_by: r.get(22)?,
        })
    })?;
    let raw: Vec<RawRow> = it.collect::<Result<_, _>>()?;
    raw.into_iter()
        .map(|r| view_of(c, id, own_user, r))
        .collect()
}

/// The 22-element view of one stored row: the folded body, the reply reference, reactions, the
/// pin flag, attachment summaries and, on a held thread root with a shown reply, its summary.
fn view_of(
    c: &rusqlite::Connection,
    id: &[u8; 16],
    own_user: &[u8; 16],
    r: RawRow,
) -> Result<wire::TimelineView, StorageError> {
    let body = if r.status == STATUS_OK {
        r.edit_body.unwrap_or(r.body)
    } else {
        String::new()
    };
    let reply = if r.status == STATUS_OK {
        r.reply_to
            .map(|reply_to| {
                let target = fold::resolve(c, id, &reply_to)?;
                Ok::<_, StorageError>(wire::ReplyView {
                    reply_to,
                    target_seq: target.as_ref().map(|t| t.seq),
                    target_user: target.as_ref().and_then(|t| t.sender_user),
                    excerpt: target
                        .as_ref()
                        .filter(|t| t.status == STATUS_OK)
                        .map_or_else(String::new, |t| excerpt(&t.shown_body, EXCERPT_CHARS)),
                    state: match &target {
                        None => 1,
                        Some(t) if t.status == STATUS_OK => 0,
                        Some(t) => match super::removals::who_removed(c, id, t.seq)? {
                            super::removals::BY_MODERATOR => 3,
                            super::removals::UNVERIFIED => 4,
                            _ => 2,
                        },
                    },
                    thread_root: match &target {
                        Some(t) => shown_thread_root(c, id, t.seq)?,
                        None => None,
                    },
                })
            })
            .transpose()?
    } else {
        None
    };
    let mut reactions = Vec::new();
    let mut pinned = false;
    if r.status == STATUS_OK
        && r.ty == Some(0)
        && r.is_target
        && let Some(msg) = r.msg_id
    {
        // Wire 10: chips group by the fold key (`reaction_key`), so one custom emoji under two
        // names is one chip; each counts distinct users and shows the group's earliest body, so a
        // removed emoji still has a `:name:` to fall back to (ruling R2, F11).
        let keyed = format!(
            "WITH k AS (SELECT {} AS key, emoji, user_id, seq FROM app_reactions WHERE group_id = ?1 AND target = ?2), \
             top AS (SELECT key, COUNT(DISTINCT user_id) AS n, MAX(user_id = ?3) AS mine, MIN(seq) AS first FROM k GROUP BY key ORDER BY n DESC, first, key LIMIT 20)",
            fold::reaction_key_of("emoji")
        );
        let mut q = c.prepare(&format!(
            "{keyed} SELECT (SELECT e.emoji FROM k AS e WHERE e.key = top.key ORDER BY e.seq, e.emoji LIMIT 1), n, mine, key FROM top ORDER BY first, key"
        ))?;
        let chips: Vec<(String, u64, bool, String)> = q
            .query_map(
                params![id.as_slice(), msg.as_slice(), own_user.as_slice()],
                |x| {
                    Ok((
                        x.get(0)?,
                        x.get::<_, i64>(1)? as u64,
                        x.get::<_, i64>(2)? != 0,
                        x.get(3)?,
                    ))
                },
            )?
            .collect::<Result<_, _>>()?;
        // One windowed query names up to REACTORS_MAX reactors per shown key: the viewer first,
        // then the newest. The shown set is the same top 20 as above.
        let mut who = c.prepare(&format!(
            "{keyed}, u AS (SELECT key, user_id, MAX(seq) AS seq FROM k WHERE key IN (SELECT key FROM top) GROUP BY key, user_id) \
             SELECT key, user_id FROM (SELECT key, user_id, ROW_NUMBER() OVER (PARTITION BY key ORDER BY (user_id = ?3) DESC, seq DESC) AS rn FROM u) WHERE rn <= ?4 ORDER BY key, rn"
        ))?;
        let mut by_key: std::collections::HashMap<String, Vec<[u8; 16]>> =
            std::collections::HashMap::new();
        let mut rows = who.query(params![
            id.as_slice(),
            msg.as_slice(),
            own_user.as_slice(),
            REACTORS_MAX as i64
        ])?;
        while let Some(x) = rows.next()? {
            let user: Vec<u8> = x.get(1)?;
            if let Ok(user) = <[u8; 16]>::try_from(user.as_slice()) {
                by_key.entry(x.get(0)?).or_default().push(user);
            }
        }
        reactions = chips
            .into_iter()
            .map(|(emoji, n, mine, key)| {
                let reactors = by_key.remove(&key).unwrap_or_default();
                (emoji, n, mine, reactors)
            })
            .collect();
        pinned = c
            .query_row(
                "SELECT 1 FROM app_pins WHERE group_id = ?1 AND target = ?2",
                params![id.as_slice(), msg.as_slice()],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
    }
    // A shown post's files and, since wire 10, its link previews, both from its stored envelope.
    let (attachments, previews) = if r.status == STATUS_OK && r.ty == Some(0) {
        let envelope = r
            .envelope
            .as_deref()
            .and_then(|bytes| Envelope::decode(bytes).ok());
        match envelope {
            Some(env) => (
                file_views(c, id, r.seq as u64, env.attachments)?,
                env.previews,
            ),
            None => (Vec::new(), Vec::new()),
        }
    } else {
        (Vec::new(), Vec::new())
    };
    // A root is a type-0 row without a thread id; the summary needs a shown reply.
    let thread =
        (r.ty == Some(0) && r.thread_id.is_none() && r.msg_id.is_some() && r.thread_count > 0)
            .then(|| (r.thread_count as u64, r.thread_last.unwrap_or(0) as u64));
    // A restored or shared row carries no credential: its sender's kind is the instance's
    // attestation of the account when one is held (as for its body limit, protocol/04 § Envelope
    // limits), so the Bot's shared post shows as the Bot's. A live row keeps its credential's kind.
    let sender_kind = match (r.sender_kind, r.sender_user.as_deref()) {
        (Some(kind), _) => Some(kind as u64),
        (None, Some(user)) if r.provenance != 0 && r.status == STATUS_OK => {
            match <[u8; 16]>::try_from(user) {
                Ok(user) => super::account_kind::attested_kind(c, &user)?.map(u64::from),
                Err(_) => None,
            }
        }
        _ => None,
    };
    Ok(wire::TimelineView {
        seq: r.seq as u64,
        epoch: r.epoch as u64,
        recv_ts: r.recv_ts as u64,
        status: r.status as u64,
        reason: if r.status == STATUS_DELETED {
            super::removals::who_removed(c, id, r.seq as u64)?.to_owned()
        } else {
            r.reason
        },
        sender_user: r.sender_user,
        sender_device: r.sender_device,
        sender_kind,
        sender_tier: r.sender_tier.map(|v| v as u64),
        msg_id: r.msg_id.map(|m| m.to_vec()),
        ty: r.ty.map(|v| v as u64),
        body,
        edited_seq: r.edit_seq as u64,
        reply,
        reactions,
        pinned,
        attachments,
        mention: r.mention != 0,
        thread,
        provenance: r.provenance.clamp(0, 2) as u64,
        // Only a shared row names its sharer (ruling R56).
        shared_by: r.shared_by.filter(|_| r.provenance == 2),
        previews,
    })
}

/// The files of the message at `seq`. Of a removed one only that it was removed.
fn file_views(
    c: &rusqlite::Connection,
    id: &[u8; 16],
    seq: u64,
    files: Vec<crate::envelope::Attachment>,
) -> Result<Vec<wire::AttachmentView>, StorageError> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let removed = super::file_removals::removed_files(c, id, seq)?;
    Ok(files
        .into_iter()
        .map(|a| match removed.get(&a.blob_id) {
            Some(how) => wire::AttachmentView {
                size: 0,
                mime: String::new(),
                w: None,
                h: None,
                has_thumb: false,
                name: String::new(),
                removed: *how as u64,
            },
            None => wire::AttachmentView {
                size: a.size,
                mime: a.mime,
                w: a.w,
                h: a.h,
                has_thumb: a.thumb.is_some(),
                name: a.name,
                removed: 0,
            },
        })
        .collect())
}

fn outbox_state(s: i64) -> ClientError {
    ClientError::new(E_CORE_STATE, format!("outbox row in state {s}"))
}
#[allow(clippy::too_many_arguments)] // The persisted row draws fields from all three inputs.
fn own_message<'a>(
    own: &'a Own,
    g: &'a [u8; 16],
    seq: u64,
    epoch: u64,
    recv_ts: u64,
    tag: &'a [u8; 32],
    env: &'a Envelope,
    bytes: &'a [u8],
    leaf: Option<u32>,
) -> StoredMessage<'a> {
    StoredMessage {
        group_id: g,
        seq,
        epoch,
        recv_ts,
        status: STATUS_OK,
        reason: "",
        sender_user: Some(&own.user_id),
        sender_device: &own.device_id,
        sender_leaf: leaf,
        sender_sig_key: None,
        sender_kind: Some(own.kind),
        sender_tier: Some(own.tier),
        msg_id: Some(env.msg_id.as_bytes()),
        ty: Some(env.kind.as_u8()),
        reply_to: env.reply_to.as_ref().map(MsgId::as_bytes),
        thread_id: env.thread_id.as_ref().map(MsgId::as_bytes),
        body: &env.body,
        envelope: Some(bytes),
        franking_tag: tag,
        mention: false,
    }
}

/// true when `body` contains "<@" + the 32 lower-case hex characters of `user_id` + ">", or "<@everyone>",
/// or "<@here>" — the readable mention syntax of protocol/09 (`<@(everyone|here|[0-9a-f]{32})>`), matched
/// literally (no regex, no case folding; upper-case hex does not match).
///
/// It refuses nothing: a member who types `<@everyone>` raises a count, which is the readable
/// syntax's meaning (Q09, Q20).
pub fn mentions_me(body: &str, user_id: &[u8; 16]) -> bool {
    // A byte search: every needle is ASCII, so a byte match is a match of the same characters.
    // (`str::contains` would add its two-way searcher to the browser build.)
    let has = |n: &[u8]| body.as_bytes().windows(n.len()).any(|w| w == n);
    has(&mention_needle(user_id)) || has(b"<@everyone>") || has(b"<@here>")
}

/// Matches the own user's and known role mentions using the literal lower-case token syntax.
pub fn mentions_me_with_roles(body: &str, user_id: &[u8; 16], roles: &[[u8; 16]]) -> bool {
    mentions_me(body, user_id)
        || roles.iter().any(|role| {
            let needle = mention_needle(role);
            body.as_bytes().windows(needle.len()).any(|w| w == needle)
        })
}

/// `mentions_me_with_roles` gated by the group's role view (web3.5 R1, protocol/04 § Semantics):
/// `<@everyone>`/`<@here>` count only when `broadcast_ok` (the sender may `mention_everyone` in
/// the group, or the group has no known role view); a token of one of the own `roles` counts only
/// when `broadcast_ok` or the role is in `mentionable` (the view's roles anyone may mention). A
/// direct `<@own>` counts either way; a role not in `roles` never does.
pub fn mentions_me_gated(
    body: &str,
    user_id: &[u8; 16],
    roles: &[[u8; 16]],
    mentionable: &[[u8; 16]],
    broadcast_ok: bool,
) -> bool {
    let has = |n: &[u8]| body.as_bytes().windows(n.len()).any(|w| w == n);
    has(&mention_needle(user_id))
        || broadcast_ok && (has(b"<@everyone>") || has(b"<@here>"))
        || roles
            .iter()
            .any(|role| (broadcast_ok || mentionable.contains(role)) && has(&mention_needle(role)))
}

/// Whether `sender` counts for `<@everyone>`/`<@here>` in `group_id`: the group has no known role
/// view (`app_authority_known`), or the view gives `sender` `mention_everyone` (bit 18).
pub(super) fn broadcast_ok(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    sender: &[u8; 16],
) -> Result<bool, StorageError> {
    c.query_row(
        "SELECT NOT EXISTS (SELECT 1 FROM app_authority_known WHERE group_id = ?1) \
         OR EXISTS (SELECT 1 FROM app_authority WHERE group_id = ?1 AND bit = 18 AND user_id = ?2)",
        params![group_id.as_slice(), sender.as_slice()],
        |r| r.get(0),
    )
    .map_err(Into::into)
}

/// The own role ids of `group_id`'s community, as the mention flag reads them.
pub(super) fn own_roles_of(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
) -> Result<Vec<[u8; 16]>, StorageError> {
    let mut q = c.prepare("SELECT r.role_id FROM app_roles r JOIN app_groups g ON g.community_id = r.community_id WHERE g.group_id = ?1 ORDER BY r.role_id")?;
    q.query_map([group_id.as_slice()], |row| row.get(0))?
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// The role ids `group_id`'s view marks mentionable (`app_authority_mentionable`), sorted; empty
/// while the view is unknown, when `broadcast_ok` counts every own role anyway.
pub(super) fn mentionable_of(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
) -> Result<Vec<[u8; 16]>, StorageError> {
    let mut q = c.prepare(
        "SELECT role_id FROM app_authority_mentionable WHERE group_id = ?1 ORDER BY role_id",
    )?;
    q.query_map([group_id.as_slice()], |row| row.get(0))?
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// Upper bound on each id list `authority_set` takes.
const AUTHORITY_MAX_IDS: usize = 4096;

/// `ids` sorted and deduplicated: `authority_set`'s id sets, kept as sorted vectors rather than a
/// `BTreeSet` so the wasm build carries no extra B-tree code for them.
fn sorted_ids(mut ids: Vec<[u8; 16]>) -> Vec<[u8; 16]> {
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The ids in exactly one of the sorted sets `a` and `b`, sorted.
fn changed_ids(a: &[[u8; 16]], b: &[[u8; 16]]) -> Vec<[u8; 16]> {
    let only = |x: &[[u8; 16]], y: &[[u8; 16]]| {
        x.iter()
            .filter(|id| y.binary_search(id).is_err())
            .copied()
            .collect::<Vec<_>>()
    };
    let mut out = only(a, b);
    out.extend(only(b, a));
    out.sort_unstable();
    out
}

/// `mentions_me`'s needle for one user: "<@" + the 32 lower-case hex characters + ">".
pub(super) fn mention_needle(user_id: &[u8; 16]) -> [u8; 35] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut needle = *b"<@0123456789abcdef0123456789abcdef>";
    for (i, b) in user_id.iter().enumerate() {
        needle[2 + 2 * i] = HEX[usize::from(b >> 4)];
        needle[3 + 2 * i] = HEX[usize::from(b & 0x0f)];
    }
    needle
}

/// What a send's `thread_id` names in the group (web3.7, protocol/04 § Threads).
enum ThreadRoot {
    /// A held type-0 row without a `thread_id`: a root.
    Root,
    /// Only type-0 rows that carry a `thread_id` themselves: a reply, never a root.
    Reply,
    /// Only rows of another type (a fold).
    NotAPost,
    /// No row with that msg id.
    Unheld,
}

fn thread_root(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    msg_id: &[u8; 16],
) -> Result<ThreadRoot, StorageError> {
    // The first type-0 row with the msg id decides (fix round 1, I1: only it can be the root);
    // without one, any other row makes the id a fold's.
    let best: Option<(Option<i64>, bool)> = c
        .query_row(
            "SELECT type, thread_id IS NULL FROM app_messages INDEXED BY app_messages_by_msg \
             WHERE group_id = ?1 AND msg_id = ?2 \
             ORDER BY type = 0 DESC, seq LIMIT 1",
            params![group_id.as_slice(), msg_id.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match best {
        None => ThreadRoot::Unheld,
        Some((Some(0), true)) => ThreadRoot::Root,
        Some((Some(0), false)) => ThreadRoot::Reply,
        Some(_) => ThreadRoot::NotAPost,
    })
}

impl ClientCore {
    /// Prepare one native Bot send attempt and retain the exact encrypted upload before returning it.
    pub fn bot_send_prepare(
        &mut self,
        operation_id: &[u8; 16],
        attempt_id: &[u8; 16],
        group_id: &[u8; 16],
        request_body: &[u8],
        original_now: u64,
        expected_generation: u64,
    ) -> Result<Vec<u8>, ClientError> {
        self.bot_send_prepare_scoped(
            operation_id,
            attempt_id,
            group_id,
            request_body,
            original_now,
            expected_generation,
        )
    }

    fn bot_send_prepare_scoped(
        &mut self,
        operation_id: &[u8; 16],
        attempt_id: &[u8; 16],
        group_id: &[u8; 16],
        request_body: &[u8],
        original_now: u64,
        expected_generation: u64,
    ) -> Result<Vec<u8>, ClientError> {
        if operation_id == &[0; 16] || attempt_id == &[0; 16] || group_id == &[0; 16] {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "bot send ids must be nonzero",
            ));
        }
        checked("now", original_now)?;
        checked("expected_generation", expected_generation)?;
        let request = wire::decode_send_request(request_body)?;
        // A body over the Bot's limit (`MAX_BODY_BOT`) is refused before the journal is written,
        // so the refusal writes nothing; `send_prepare_with_id` checks the rest of the request.
        if let Ok(ty) = EnvelopeType::from_u64(request.ty)
            && !sender_allows(ty, request.body.len(), Kind::Bot)
        {
            return Err(ProtocolError::EnvelopeLimit.into());
        }
        let binding = super::bot_intents::binding(self)?;
        let own = self.own()?;
        let request_hash: [u8; 32] = Sha256::digest(request_body).into();
        let op_key = bot_send_op_key(operation_id);
        let attempt_key = bot_send_attempt_key(operation_id, attempt_id);
        let existing_op = self.read(|c| super::schema::meta_get(c, &op_key))?;
        let attempt = if let Some(raw) = existing_op {
            let (installation, user, device, community, group, old_request_hash, current) =
                decode_bot_send_operation(&raw)?;
            if installation != binding.installation_id
                || user != own.user_id
                || device != own.device_id
                || community != binding.community_id
                || group != *group_id
                || !bot_send_same_request(&old_request_hash, &request_hash)
            {
                return Err(bot_send_conflict());
            }
            let current_raw = self
                .read(|c| {
                    super::schema::meta_get(c, &bot_send_attempt_key(operation_id, &current))
                })?
                .ok_or_else(|| {
                    ClientError::new(E_CORE_STORAGE, "bot send current attempt is missing")
                })?;
            let current_row = decode_bot_send_row(&current_raw)?;
            if current == *attempt_id {
                if !bot_send_same_request(&current_row.request_hash, &request_hash)
                    || current_row.original_now != original_now
                    || current_row.generation != expected_generation
                {
                    return Err(bot_send_conflict());
                }
                if matches!(current_row.state, BOT_SEND_PENDING | BOT_SEND_ACCEPTED) {
                    return Ok(encode_bot_send_output(
                        &current_row.message,
                        current_row
                            .upload
                            .as_deref()
                            .ok_or_else(bot_send_conflict)?,
                    ));
                }
                if current_row.state != BOT_SEND_PREPARING {
                    return Err(bot_send_conflict());
                }
                BotSendAttempt {
                    predecessor: current_row.predecessor,
                    message: current_row.message,
                }
            } else {
                if current_row.state != BOT_SEND_CLOSED
                    || current_row.receipt.is_none()
                    || self
                        .read(|c| super::schema::meta_get(c, &attempt_key))?
                        .is_some()
                {
                    return Err(bot_send_conflict());
                }
                let message = self
                    .provider
                    .rand()
                    .random_array::<16>()
                    .map_err(|_| ClientError::new(E_CORE_MLS, "random failed"))?;
                BotSendAttempt {
                    predecessor: Some(current),
                    message,
                }
            }
        } else {
            if self
                .read(|c| super::schema::meta_get(c, &attempt_key))?
                .is_some()
            {
                return Err(bot_send_conflict());
            }
            let message = self
                .provider
                .rand()
                .random_array::<16>()
                .map_err(|_| ClientError::new(E_CORE_MLS, "random failed"))?;
            BotSendAttempt {
                predecessor: None,
                message,
            }
        };

        // Exact pending/accepted retries above return already encrypted bytes after
        // checking every durable operation binding. Only work that can prepare or
        // encrypt a new attempt requires current active-group membership.
        let scope = self
            .read(|c| group_row(c, group_id))?
            .ok_or_else(not_found)?;
        if scope.kind != 0
            || scope.state != STATE_ACTIVE
            || scope.community_id.as_deref() != Some(binding.community_id.as_slice())
        {
            return Err(ClientError::new(
                E_CORE_STATE,
                "bot send group is outside its installation scope",
            ));
        }

        let row = BotSendRow {
            state: BOT_SEND_PREPARING,
            predecessor: attempt.predecessor,
            request_hash,
            original_now,
            generation: expected_generation,
            message: attempt.message,
            epoch: None,
            class: None,
            ciphertext_hash: None,
            upload: None,
            receipt: None,
        };
        self.write(|_, u| {
            u.with_conn(|c| {
                if let Some(old) = super::schema::meta_get(c, &attempt_key)? {
                    let old =
                        decode_bot_send_row(&old).map_err(|e| StorageError::Codec(e.detail))?;
                    if old.state == BOT_SEND_PREPARING
                        && old.predecessor == row.predecessor
                        && old.request_hash == row.request_hash
                        && old.original_now == row.original_now
                        && old.generation == row.generation
                        && old.message == row.message
                    {
                        return Ok(());
                    }
                    return Err(StorageError::Codec(
                        "bot send attempt already exists".into(),
                    ));
                }
                let op_raw = super::schema::meta_get(c, &op_key)?;
                if let Some(raw) = op_raw {
                    let (_, _, _, _, _, old_hash, current) = decode_bot_send_operation(&raw)
                        .map_err(|e| StorageError::Codec(e.detail))?;
                    if !bot_send_same_request(&old_hash, &request_hash)
                        || attempt.predecessor != Some(current)
                    {
                        return Err(StorageError::Codec("bot send operation changed".into()));
                    }
                } else if attempt.predecessor.is_some() {
                    return Err(StorageError::Codec(
                        "bot send predecessor is missing".into(),
                    ));
                }
                super::schema::meta_put(
                    c,
                    &op_key,
                    &encode_bot_send_operation(
                        &binding.installation_id,
                        &own.user_id,
                        &own.device_id,
                        &binding.community_id,
                        group_id,
                        &request_hash,
                        attempt_id,
                    ),
                )?;
                super::schema::meta_put(c, &attempt_key, &encode_bot_send_row(&row))?;
                Ok(())
            })?;
            Ok(())
        })?;

        let intent = BotSendEncryptIntent {
            operation: *operation_id,
            attempt: *attempt_id,
            generation: expected_generation,
            message: attempt.message,
        };
        let encrypted = self
            .queue_and_seal(group_id, request_body, original_now, intent)
            .inspect_err(|_| {
                // Refused before it was sealed, so nobody can have it: what the caller asked for goes. The caller asks
                // again with the same ids, or never does. On failure the next open finds it.
                let _ = self.write(|_, u| {
                    Ok(u.with_conn(|c| forget_unsealed_send(c, &op_key, &attempt_key, true))?)
                });
            })?;
        let (encrypted_group, upload) = decode_strict(&encrypted, |d| {
            d.array(2)?;
            Ok((d.bytes_exact::<16>()?, d.bytes()?.to_vec()))
        })
        .map_err(|_| ClientError::new(E_CORE_STORAGE, "native send result is malformed"))?;
        if encrypted_group != *group_id {
            return Err(ClientError::new(
                E_CORE_STORAGE,
                "native send group changed",
            ));
        }
        Ok(encode_bot_send_output(&attempt.message, &upload))
    }

    /// The posts of `group_id`, or of every group, that were sealed and have no answer from the server yet: at most one
    /// of each group, since the next is refused meanwhile. Each as `[group, operation, attempt, predecessor|null,
    /// generation, epoch, class, ciphertext_sha256]`, which is what the server is asked about one with. A row that does
    /// not decode does not hide the others.
    pub fn bot_sends_waiting(&self, group_id: Option<&[u8; 16]>) -> Result<Vec<u8>, ClientError> {
        let mut waiting = Vec::new();
        self.read(|c| {
            let sent: std::collections::BTreeMap<[u8; 16], [u8; 16]> = c
                .prepare(
                    "SELECT msg_id,group_id FROM app_outbox WHERE state=1 AND group_id=COALESCE(?1,group_id)",
                )?
                .query_map([group_id.map(|g| g.as_slice())], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?
                .collect::<Result<_, _>>()?;
            if sent.is_empty() {
                return Ok(());
            }
            let mut heads = c.prepare(SEND_ATTEMPT_HEADS)?;
            let mut heads = heads.query([])?;
            while let Some(row) = heads.next()? {
                let head: Vec<u8> = row.get(1)?;
                let Some(group) = attempt_head(&head)
                    .filter(|h| h.state == BOT_SEND_PENDING)
                    .and_then(|h| sent.get(&h.message))
                else {
                    continue;
                };
                let key: String = row.get(0)?;
                let raw = super::schema::meta_get(c, &key)?.unwrap_or_default();
                let Ok(attempt) = decode_bot_send_row(&raw) else {
                    continue;
                };
                if let (Some(ids), Some(epoch), Some(class), Some(hash)) = (
                    send_attempt_ids(&key),
                    attempt.epoch,
                    attempt.class,
                    attempt.ciphertext_hash,
                ) {
                    waiting.push((
                        *group,
                        ids,
                        attempt.predecessor,
                        attempt.generation,
                        epoch,
                        class,
                        hash,
                    ));
                }
            }
            Ok(())
        })?;
        let mut e = Encoder::new();
        e.array(waiting.len());
        for (group, (operation, attempt), predecessor, generation, epoch, class, hash) in waiting {
            e.array(8)
                .bytes(&group)
                .bytes(&operation)
                .bytes(&attempt)
                .opt_bytes(predecessor.as_ref().map(|v| v.as_slice()))
                .uint(generation)
                .uint(epoch)
                .uint(class)
                .bytes(&hash);
        }
        Ok(e.into_vec())
    }

    fn queue_and_seal(
        &mut self,
        group_id: &[u8; 16],
        request_body: &[u8],
        original_now: u64,
        intent: BotSendEncryptIntent,
    ) -> Result<Vec<u8>, ClientError> {
        let message = intent.message;
        let queued = self.read(|c| outbox_row(c, &message))?;
        if queued.is_none() {
            self.send_prepare_with_id(group_id, request_body, original_now, Some(message))?;
        } else if queued
            .as_ref()
            .is_some_and(|o| o.group_id != *group_id || o.state != OUTBOX_QUEUED)
        {
            return Err(ClientError::new(
                E_CORE_STORAGE,
                "bot send outbox conflicts with its journal",
            ));
        }
        self.send_encrypt_inner(&message, Some(intent))
    }

    /// Resolve a native Bot send attempt with the exact canonical receipt returned by the server.
    pub fn bot_send_receipt(
        &mut self,
        operation_id: &[u8; 16],
        receipt_body: &[u8],
    ) -> Result<(), ClientError> {
        if receipt_body.len() > 512 {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "bot send receipt exceeds 512 bytes",
            ));
        }
        let receipt = decode_bot_send_receipt(receipt_body)?;
        if receipt.operation != *operation_id {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "bot send receipt scope is malformed",
            ));
        }
        checked("generation", receipt.generation)?;
        checked("epoch", receipt.epoch)?;
        let binding = super::bot_intents::binding(self)?;
        let own = self.own()?;
        if receipt.community != binding.community_id {
            return Err(bot_send_conflict());
        }
        let op_key = bot_send_op_key(operation_id);
        let raw_op = self
            .read(|c| super::schema::meta_get(c, &op_key))?
            .ok_or_else(bot_send_conflict)?;
        let (installation, user, device, community, group, _, current) =
            decode_bot_send_operation(&raw_op)?;
        if installation != binding.installation_id
            || user != own.user_id
            || device != own.device_id
            || community != binding.community_id
            || group != receipt.group
        {
            return Err(bot_send_conflict());
        }
        let key = bot_send_attempt_key(operation_id, &receipt.attempt);
        let raw = self
            .read(|c| super::schema::meta_get(c, &key))?
            .ok_or_else(bot_send_conflict)?;
        let mut row = decode_bot_send_row(&raw)?;
        if row.predecessor != receipt.predecessor
            || row.generation != receipt.generation
            || row.epoch != Some(receipt.epoch)
            || row.class != Some(receipt.class)
            || row.ciphertext_hash != Some(receipt.ciphertext_hash)
            || row.upload.is_none()
        {
            return Err(bot_send_conflict());
        }
        if let Some(old) = row.receipt.as_deref() {
            if old == receipt_body {
                return Ok(());
            }
            return Err(bot_send_conflict());
        }
        if row.state != BOT_SEND_PENDING || (receipt.attempt != current && receipt.outcome == 1) {
            return Err(bot_send_conflict());
        }
        let message = row.message;
        if receipt.outcome == 1 {
            let response = receipt.response.as_deref().ok_or_else(bot_send_conflict)?;
            let decoded = wire::decode_send_response(response)?;
            let existing: Option<(Vec<u8>, i64, Vec<u8>, i64)> = self.read(|c| {
                c.query_row(
                    "SELECT group_id,seq,franking_tag,recv_ts FROM app_messages WHERE msg_id=?1 AND sender_device=?2 ORDER BY seq DESC LIMIT 1",
                    params![message.as_slice(), own.device_id.as_slice()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                ).optional().map_err(Into::into)
            })?;
            if let Some((stored_group, seq, tag, recv_ts)) = existing {
                if stored_group.as_slice() != group.as_slice()
                    || seq != decoded.seq as i64
                    || tag.as_slice() != decoded.franking_tag
                    || recv_ts != decoded.recv_ts as i64
                {
                    return Err(bot_send_conflict());
                }
            } else if self.read(|c| outbox_row(c, &message))?.is_some() {
                self.send_confirm(&message, response)?;
            }
            // Else the Bot forgot the group in between, and the post's row with it.
            row.state = BOT_SEND_ACCEPTED;
        } else {
            let exists: bool = self.read(|c| {
                c.query_row(
                "SELECT EXISTS(SELECT 1 FROM app_messages WHERE msg_id=?1 AND sender_device=?2)",
                params![message.as_slice(), own.device_id.as_slice()], |r| r.get(0),
            ).map_err(Into::into)
            })?;
            if exists {
                return Err(bot_send_conflict());
            }
            row.state = if receipt.outcome == 0 {
                BOT_SEND_CLOSED
            } else {
                BOT_SEND_UNKNOWN
            };
        }
        row.receipt = Some(receipt_body.to_vec());
        row.request_hash = BOT_SEND_NO_HASH;
        let settled_op = (receipt.attempt == current).then(|| {
            encode_bot_send_operation(
                &installation,
                &user,
                &device,
                &community,
                &group,
                &BOT_SEND_NO_HASH,
                &current,
            )
        });
        self.write(|_, u| {
            u.with_conn(|c| {
                if receipt.outcome != 1 {
                    c.execute(
                        "DELETE FROM app_outbox WHERE msg_id=?1",
                        [message.as_slice()],
                    )?;
                }
                super::schema::meta_put(c, &key, &encode_bot_send_row(&row))?;
                if let Some(op) = &settled_op {
                    super::schema::meta_put(c, &op_key, op)?;
                }
                Ok(())
            })?;
            Ok(())
        })?;
        Ok(())
    }

    /// `request` = [type uint 0..=6 or 8, reply_to b16|null, body tstr,
    ///              attachments [[blob_id b32, key b32, nonce b12, size uint, mime tstr, w uint|null, h uint|null, thumb bstr|null, name tstr]],
    ///              thread_id b16|null]
    /// (the L-CORE-30 attachment element, in order; `thread_id` since web3.7, and a 4-element request has none).
    /// Returns [msg_id b16] as before. Phase 2; the group must be in state 2.
    /// A `thread_id` is for type 0 only (in any text group, DMs included), and must name a held
    /// type-0 root that has no `thread_id` itself.
    /// Type 8 (Part C wave 4) is this device's DM history opt-in: only in a DM's group (no
    /// community), `reply_to` null, no attachments or thread, the body exactly "on" or "off";
    /// `send_encrypt` uploads it as class 1 and `send_confirm` stores it out of sight. Type 7 is
    /// refused here: only `history_envelope` queues one.
    /// Every refusal writes nothing (L-CORE-36).
    pub fn send_prepare(
        &mut self,
        id: &[u8; 16],
        request: &[u8],
        now: u64,
    ) -> Result<Vec<u8>, ClientError> {
        self.send_prepare_with_id(id, request, now, None)
    }

    fn send_prepare_with_id(
        &mut self,
        id: &[u8; 16],
        request: &[u8],
        now: u64,
        fixed_message_id: Option<[u8; 16]>,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let now = checked("now", now)?;
        let t = wire::decode_send_request(request)?;
        // Type 7 is queued only by `history_envelope`; type 8 is this device's own DM opt-in, and
        // type 9 its own profile-picture record in a DM (wire 9, `avatar_dm_request`).
        if t.ty == 7 || t.ty > 9 {
            return Err(ClientError::new(E_CORE_INPUT, "type is out of range"));
        }
        if t.ty != 0 && !t.attachments.is_empty() {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "only a message carries attachments",
            ));
        }
        if t.ty != 0 && t.thread_id.is_some() {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "only a message starts or joins a thread",
            ));
        }
        // Wire 10 (ruling R10): an edit keeps the original's previews; nothing but a post carries any.
        if t.ty != 0 && !t.previews.is_empty() {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "only a message carries link previews",
            ));
        }
        // Bots and webhooks make no previews (spec § Link previews): only a person's app fetches a link.
        if own.kind == Kind::Bot.as_u8() && !t.previews.is_empty() {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "a Bot carries no link previews",
            ));
        }
        // One read: the group row, then the target (the ledger's resolution, `fold::resolve`)
        // and the thread root.
        let (row, target, root) = self.read_one(|c| {
            let row = group_row(c, id)?;
            let target = match (&row, t.reply_to) {
                (Some(_), Some(reply_to)) => fold::resolve(c, id, &reply_to)?,
                _ => None,
            };
            let root = match (&row, t.thread_id) {
                (Some(_), Some(thread)) => Some(thread_root(c, id, &thread)?),
                _ => None,
            };
            Ok((row, target, root))
        })?;
        let row = row.ok_or_else(not_found)?;
        if row.kind != 0 {
            // L-CORE-52: sending stays text-only; a call group carries no messages, except play
            // payloads (wire 8), sent only by `call_play_send` (classes 3 and 4, the call gate).
            // An assets group (kind 4, wire 8) is sent to only by `asset_send_add` and
            // `asset_send_remove`, which run the same send gate and upload class 5.
            return Err(ClientError::new(E_CORE_INPUT, "not a text group"));
        }
        if row.state != STATE_ACTIVE {
            return Err(ClientError::new(
                E_CORE_STATE,
                format!("group state {}", row.state),
            ));
        }
        self.audit_before_send(id);
        // A changed-key or failed leaf still in the group blocks queuing (and again at encryption).
        if let Some(code) = self.send_block_code(id)? {
            return Err(ClientError::new(code, ""));
        }
        let input = |detail: &'static str| Err(ClientError::new(E_CORE_INPUT, detail));
        let unheld = || ClientError::new(E_CORE_NOT_FOUND, "target is not held");
        if t.ty == 8 {
            // Part C wave 4 (protocol/04 § History envelopes): a DM member's history opt-in names
            // no message and says exactly "on" or "off"; a server channel's sharing is the
            // channel's setting, so only a DM's group (no community) takes one.
            if row.community_id.is_some() {
                return input("an opt-in is for a DM");
            }
            if t.reply_to.is_some() {
                return input("an opt-in names no message");
            }
            if !matches!(t.body.as_str(), "on" | "off") {
                return input("the body is on or off");
            }
        } else if t.ty == 9 {
            // Wire 9 (protocol/04 § History envelopes): a DM member's own profile-picture record,
            // like an opt-in only in a DM's group; receivers refuse it anywhere else. It carries
            // this device's own add or this account's remove, and goes only into a DM where this
            // account has posted a message: the server shows the picture to a DM member only then
            // (Jonas, 2026-12-15). `send_encrypt` uploads it as class 1, never as a post.
            if row.community_id.is_some() {
                return input("an avatar record is for a DM");
            }
            if t.reply_to.is_some() {
                return input("an avatar record names no message");
            }
            if !super::avatars::own_dm_body(&t.body, &own.user_id, &own.device_id) {
                return input("the body is this device's own avatar record");
            }
            if !self.read(|c| super::avatars::posted_in(c, id, &own.user_id))? {
                return Err(ClientError::new(
                    E_CORE_STATE,
                    "no message of this account in the DM yet",
                ));
            }
        } else if t.ty == 0 {
            if t.body.trim().is_empty() && t.attachments.is_empty() {
                return input("body is empty");
            }
            if t.reply_to.is_some() && target.is_none() {
                return Err(unheld());
            }
            match root {
                None | Some(ThreadRoot::Root) => {}
                Some(ThreadRoot::Unheld) => return Err(unheld()),
                Some(ThreadRoot::Reply) => return input("the thread root is a thread reply"),
                Some(ThreadRoot::NotAPost) => return input("the thread root is not a message"),
            }
        } else {
            if t.reply_to.is_none() {
                return input("reply_to is required");
            }
            let target = target.ok_or_else(unheld)?;
            if target.status != STATUS_OK {
                return Err(ClientError::new(E_CORE_STATE, "the target is deleted"));
            }
            if t.ty <= 2 && target.sender_user != Some(own.user_id) {
                return input("only the author may edit or delete");
            }
            match t.ty {
                1 if t.body.trim().is_empty() => return input("body is empty"),
                // Wire 10 (ruling F3): the envelope's reaction rule, a Unicode emoji of 1 to 32
                // bytes or one custom token of at most 68.
                3 | 4 if crate::envelope::reaction_body_ok(&t.body).is_err() => {
                    return input("a reaction is 1..=32 bytes or one custom emoji token");
                }
                2 | 5 | 6 if !t.body.is_empty() => return input("body must be empty"),
                _ => {}
            }
        }
        let msg_id = match fixed_message_id {
            Some(id) => id,
            None => self
                .provider
                .rand()
                .random_array::<16>()
                .map_err(|_| ClientError::new(E_CORE_MLS, "random failed"))?,
        };
        let k_f = self
            .provider
            .rand()
            .random_array::<32>()
            .map_err(|_| ClientError::new(E_CORE_MLS, "random failed"))?;
        let env = Envelope {
            v: 1,
            msg_id: MsgId::from_bytes(msg_id),
            kind: EnvelopeType::from_u64(t.ty)?,
            thread_id: t.thread_id.map(MsgId::from_bytes),
            reply_to: t.reply_to.map(MsgId::from_bytes),
            body: t.body,
            attachments: t.attachments,
            // The sender's own previews, held to the envelope's limits (at most two, each field and the image
            // capped) by `validate` below.
            previews: t.previews,
            k_f,
        };
        env.validate()?;
        // protocol/04 § Envelope limits: a type-0 body over 4 000 bytes is the Bot's alone.
        let kind = if own.kind == Kind::Bot.as_u8() {
            Kind::Bot
        } else {
            Kind::User
        };
        if !sender_allows(env.kind, env.body.len(), kind) {
            return Err(ProtocolError::EnvelopeLimit.into());
        }
        let bytes = env.encode()?;
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(
                    "INSERT INTO app_outbox(msg_id,group_id,envelope,created,state,queue_seq) \
                     VALUES(?1,?2,?3,?4,0,(SELECT COALESCE(MAX(queue_seq),0)+1 FROM app_outbox))",
                    params![msg_id.as_slice(), id.as_slice(), bytes, now],
                )?;
                Ok(())
            })?;
            Ok(())
        })?;
        let mut e = Encoder::new();
        e.array(1).bytes(&msg_id);
        Ok(e.into_vec())
    }

    pub fn send_encrypt(&mut self, msg_id: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        self.send_encrypt_inner(msg_id, None)
    }

    fn send_encrypt_inner(
        &mut self,
        msg_id: &[u8; 16],
        bot_intent: Option<BotSendEncryptIntent>,
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let o = self
            .read(|c| outbox_row(c, msg_id))?
            .ok_or_else(not_found)?;
        if o.state != OUTBOX_QUEUED {
            return Err(outbox_state(o.state));
        }
        let id = o.group_id;
        let r = self.read(|c| group_row(c, &id))?.ok_or_else(not_found)?;
        if r.state != STATE_ACTIVE {
            return Err(ClientError::new(
                E_CORE_STATE,
                format!("group state {}", r.state),
            ));
        }
        let (in_flight, proposals): (i64, i64) = self.read(|c| {
            Ok((
                c.query_row(
                    "SELECT COUNT(*) FROM app_outbox WHERE group_id=?1 AND state=1",
                    [id.as_slice()],
                    |r| r.get(0),
                )?,
                c.query_row(
                    "SELECT COUNT(*) FROM app_proposals WHERE group_id=?1",
                    [id.as_slice()],
                    |r| r.get(0),
                )?,
            ))
        })?;
        // A Bot send sees these three as transient (the group's own feed clears each), so the native helper can tell
        // them from a permanent refusal: `E_CORE_PENDING` maps to helper status 6 (busy), not 4 (conflict). Other
        // callers keep `E_CORE_STATE`, which they match on.
        let pending = if bot_intent.is_some() {
            E_CORE_PENDING
        } else {
            E_CORE_STATE
        };
        if in_flight > 0 {
            return Err(ClientError::new(
                pending,
                "a message of this group is in flight",
            ));
        }
        if proposals > 0 {
            return Err(ClientError::new(pending, "proposals are pending"));
        }
        self.retry_reload(&id, |this| {
            let mut group = this.take_group(&id)?.ok_or_else(not_found)?;
            if group.has_pending_commit() {
                this.keep_group(id, group);
                return Err(ClientError::new(pending, "a commit is pending"));
            }
            // The gate holds where confidentiality is decided: at encryption to the current
            // tree, not only when the row was queued before a key change arrived.
            match this.read(|c| super::trust::send_block(c, &group, &id)) {
                Ok(None) => {}
                Ok(Some(code)) => {
                    this.keep_group(id, group);
                    return Err(ClientError::new(code, ""));
                }
                Err(e) => {
                    this.keep_group(id, group);
                    return Err(e);
                }
            }
            let env = Envelope::decode(&o.envelope)
                .map_err(|_| ClientError::new(E_CORE_STORAGE, "outbox envelope does not decode"))?;
            let result = this.write(|ctx, u| {
                let epoch = group.epoch();
                let message = group.create_message(
                    ctx.provider,
                    ctx.signer
                        .ok_or_else(|| ClientError::new(super::error::E_CORE_NO_IDENTITY, ""))?,
                    &env,
                )?;
                // web3.7: the upload class, 0 for a post, 2 for a history envelope (Part C wave
                // 4) and 1 for every other type; the host enforces send and slow mode on class 0,
                // a live claim on class 2, and relays the class to every reader.
                let class = env.kind.upload_class();
                let mut body = Encoder::new();
                body.array(3)
                    .uint(epoch)
                    .bytes(&wire::tls(&message)?)
                    .uint(class);
                let body = body.into_vec();
                let stored_epoch = checked("epoch", epoch)?;
                if let Some(intent) = bot_intent.as_ref() {
                    if intent.message != *msg_id || intent.generation > i64::MAX as u64 {
                        return Err(bot_send_conflict());
                    }
                    let (journal_epoch, hash, stored_class) = bot_send_upload_fields(&body)?;
                    u.with_conn(|c| {
                        c.execute(
                            "UPDATE app_outbox SET state=1,epoch=?2 WHERE msg_id=?1",
                            params![msg_id.as_slice(), stored_epoch],
                        )?;
                        let key = bot_send_attempt_key(&intent.operation, &intent.attempt);
                        let raw = super::schema::meta_get(c, &key)?.ok_or_else(|| {
                            StorageError::Codec("bot send attempt disappeared".into())
                        })?;
                        let mut row =
                            decode_bot_send_row(&raw).map_err(|e| StorageError::Codec(e.detail))?;
                        if row.state != BOT_SEND_PREPARING
                            || row.message != *msg_id
                            || row.generation != intent.generation
                            || journal_epoch != stored_epoch as u64
                            || stored_class != class
                        {
                            return Err(StorageError::Codec("bot send attempt changed".into()));
                        }
                        row.state = BOT_SEND_PENDING;
                        row.epoch = Some(journal_epoch);
                        row.class = Some(stored_class);
                        row.ciphertext_hash = Some(hash);
                        row.upload = Some(body.clone());
                        super::schema::meta_put(c, &key, &encode_bot_send_row(&row))?;
                        Ok(())
                    })?;
                } else {
                    u.with_conn(|c| {
                        c.execute(
                            "UPDATE app_outbox SET state=1,epoch=?2 WHERE msg_id=?1",
                            params![msg_id.as_slice(), stored_epoch],
                        )?;
                        Ok(())
                    })?;
                }
                Ok(body)
            });
            if result.is_ok() {
                this.keep_group(id, group);
            }
            let body = result?;
            let mut e = Encoder::new();
            e.array(2).bytes(&id).bytes(&body);
            Ok(e.into_vec())
        })
    }

    pub fn send_confirm(
        &mut self,
        msg_id: &[u8; 16],
        response: &[u8],
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let response = wire::decode_send_response(response)?;
        checked("seq", response.seq)?;
        checked("recv_ts", response.recv_ts)?;
        if response.seq == 0 {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "send confirmation sequence must be positive",
            ));
        }
        let o = self.read(|c| outbox_row(c, msg_id))?;
        let (id, seq) = if let Some(o) = o {
            if o.state != OUTBOX_IN_FLIGHT {
                return Err(outbox_state(o.state));
            }
            let id = o.group_id;
            let env = Envelope::decode(&o.envelope)
                .map_err(|_| ClientError::new(E_CORE_STORAGE, "outbox envelope does not decode"))?;
            let occupant: Option<(i64, Vec<u8>, Option<Vec<u8>>)> = self.read(|c| {
                c.query_row(
                    "SELECT status,sender_device,msg_id FROM app_messages \
                     WHERE group_id=?1 AND seq=?2",
                    params![id.as_slice(), response.seq as i64],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(Into::into)
            })?;
            if let Some((status, device, stored_msg)) = occupant {
                // The deleted marker of this device's upload at that seq (the echo of the deletion
                // came first): the server stored the message, so the row is done, never resent.
                let own_deleted = status == STATUS_DELETED
                    && device == own.device_id
                    && stored_msg.as_deref().is_none_or(|m| m == msg_id);
                self.write(|_, u| {
                    u.with_conn(|c| {
                        if own_deleted {
                            c.execute(
                                "UPDATE app_messages SET msg_id=?3 \
                                 WHERE group_id=?1 AND seq=?2 AND msg_id IS NULL",
                                params![id.as_slice(), response.seq as i64, msg_id.as_slice()],
                            )?;
                            c.execute(
                                "DELETE FROM app_outbox WHERE msg_id=?1",
                                [msg_id.as_slice()],
                            )?;
                            fold::record_sent_purge(c, &id, response.seq, &own.user_id, &env)?;
                        } else {
                            // Another row holds the seq the server names for this upload: the
                            // answer contradicts what is stored. The row leaves flight as failed,
                            // so the group sends on and nothing is resent without the person.
                            c.execute(
                                "UPDATE app_outbox SET state=2,error=?2 WHERE msg_id=?1",
                                params![msg_id.as_slice(), E_CORE_STATE],
                            )?;
                        }
                        Ok(())
                    })?;
                    Ok(())
                })?;
                if !own_deleted {
                    return Err(ClientError::new(E_CORE_STATE, "message seq exists"));
                }
                let mut e = Encoder::new();
                e.array(2).bytes(&id).uint(response.seq);
                return Ok(e.into_vec());
            }
            // A stored group that does not match its row has no leaf of this row: NULL, as when
            // no MLS group is stored.
            let mut group = match self.take_group(&id) {
                Err(e) if e.code == E_CORE_STATE => None,
                other => other?,
            };
            let leaf = group.as_ref().map(|g| g.own_leaf_index().u32());
            let result = self.write(|_, u| {
                u.with_conn(|c| {
                    insert_message(
                        c,
                        &own_message(
                            &own,
                            &id,
                            response.seq,
                            o.epoch as u64,
                            response.recv_ts,
                            &response.franking_tag,
                            &env,
                            &o.envelope,
                            leaf,
                        ),
                    )?;
                    refold_insert(
                        c,
                        &id,
                        response.seq,
                        &env,
                        &own.user_id,
                        &own.device_id,
                        Some(&own),
                    )?;
                    super::removals::arrived(c, &id, response.seq, &own.user_id)?;
                    c.execute(
                        "DELETE FROM app_outbox WHERE msg_id=?1",
                        [msg_id.as_slice()],
                    )?;
                    Ok(())
                })?;
                Ok(())
            });
            if result.is_ok()
                && let Some(g) = group.take()
            {
                self.keep_group(id, g);
            }
            result?;
            (id, response.seq)
        } else {
            self.read(|c| {
                c.query_row(
                    "SELECT group_id,seq FROM app_messages \
                     WHERE msg_id=?1 AND sender_device=?2 ORDER BY seq DESC LIMIT 1",
                    params![msg_id.as_slice(), own.device_id.as_slice()],
                    |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
                )
                .optional()
                .map_err(Into::into)
            })?
            .ok_or_else(not_found)?
        };
        let mut e = Encoder::new();
        e.array(2).bytes(&id).uint(seq);
        Ok(e.into_vec())
    }

    fn outbox_transition(
        &mut self,
        id: &[u8; 16],
        from: &[i64],
        to: Option<(i64, &str)>,
    ) -> Result<(), ClientError> {
        self.own()?;
        let row = self.read(|c| outbox_row(c, id))?.ok_or_else(not_found)?;
        if !from.contains(&row.state) {
            return Err(outbox_state(row.state));
        }
        self.write(|_, u| {
            u.with_conn(|c| {
                if let Some((state, error)) = to {
                    c.execute(
                        "UPDATE app_outbox SET state=?2,error=?3 WHERE msg_id=?1",
                        params![id.as_slice(), state, error],
                    )?;
                } else {
                    c.execute("DELETE FROM app_outbox WHERE msg_id=?1", [id.as_slice()])?;
                }
                Ok(())
            })?;
            Ok(())
        })
    }
    pub fn send_requeue(&mut self, id: &[u8; 16]) -> Result<(), ClientError> {
        self.outbox_transition(id, &[OUTBOX_IN_FLIGHT], Some((OUTBOX_QUEUED, "")))
    }
    pub fn send_fail(&mut self, id: &[u8; 16], error: &str) -> Result<(), ClientError> {
        self.own()?;
        if error.len() > 64 {
            return Err(ClientError::new(E_CORE_INPUT, "error exceeds 64 bytes"));
        }
        self.outbox_transition(
            id,
            &[OUTBOX_QUEUED, OUTBOX_IN_FLIGHT],
            Some((OUTBOX_FAILED, error)),
        )
    }
    pub fn send_retry(&mut self, id: &[u8; 16]) -> Result<(), ClientError> {
        self.outbox_transition(id, &[OUTBOX_FAILED], Some((OUTBOX_QUEUED, "")))
    }
    pub fn send_discard(&mut self, id: &[u8; 16]) -> Result<(), ClientError> {
        self.outbox_transition(id, &[OUTBOX_QUEUED, OUTBOX_FAILED], None)
    }

    /// [[msg_id b16, state uint, error tstr, created uint, body tstr, type uint, reply_to b16|null,
    /// attachments [[blob_id b32, size uint, mime tstr, name tstr]]]] (L-CORE-37): no key, nonce or
    /// thumbnail leaves the outbox.
    pub fn outbox(&self, id: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        type ListedOutbox = ([u8; 16], i64, String, i64, Vec<u8>);
        let rows: Vec<ListedOutbox> = self
            .read_one(|c| {
                if group_row(c, id)?.is_none() {
                    return Ok(None);
                }
                let mut s = c.prepare(
                    "SELECT msg_id,state,error,created,envelope FROM app_outbox \
                     WHERE group_id=?1 ORDER BY queue_seq,created,msg_id",
                )?;
                let it = s.query_map([id.as_slice()], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?;
                it.collect::<Result<_, _>>().map(Some).map_err(Into::into)
            })?
            .ok_or_else(not_found)?;
        let mut e = Encoder::new();
        e.array(rows.len());
        for (msg, state, error, created, env) in rows {
            let env = Envelope::decode(&env)
                .map_err(|_| ClientError::new(E_CORE_STORAGE, "outbox envelope does not decode"))?;
            e.array(8)
                .bytes(&msg)
                .uint(state as u64)
                .text(&error)
                .uint(created as u64)
                .text(&env.body)
                .uint(u64::from(env.kind.as_u8()))
                .opt_bytes(env.reply_to.as_ref().map(|m| &m.0[..]))
                .array(env.attachments.len());
            for a in &env.attachments {
                e.array(4)
                    .bytes(&a.blob_id)
                    .uint(a.size)
                    .text(&a.mime)
                    .text(&a.name);
            }
        }
        Ok(e.into_vec())
    }
    /// Phase 2. The attachment element (L-CORE-30, nine elements, key and nonce included) at
    /// `index` of the envelope of the status-0 type-0 row at (group_id, seq). E_CORE_NOT_FOUND
    /// "no such attachment" for any other row or an index past the list (L-CORE-38). `E_FILE_REMOVED` for a file that was
    /// removed from the message (`file_removals`): no key leaves the core, so no copy of it opens either.
    pub fn attachment_get(
        &self,
        group_id: &[u8; 16],
        seq: u64,
        index: u32,
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let seq = checked("seq", seq)?;
        let bytes: Option<Option<Vec<u8>>> = self.read_one(|c| {
            c.query_row(
                "SELECT envelope FROM app_messages \
                 WHERE group_id = ?1 AND seq = ?2 AND status = 0 AND type = 0",
                params![group_id.as_slice(), seq],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
        })?;
        let env = Envelope::decode(&bytes.flatten().ok_or_else(no_attachment)?).map_err(|_| {
            ClientError::new(E_CORE_STORAGE, "app_messages envelope does not decode")
        })?;
        let a = env
            .attachments
            .get(index as usize)
            .ok_or_else(no_attachment)?;
        self.check_file(group_id, seq as u64, &a.blob_id)?;
        Ok(wire::encode_attachment(a))
    }

    /// Phase 2. [[group_id b16, seq uint, channel_id b16, blob_ids [b32]]] ordered by group_id,
    /// seq (L-CORE-38).
    pub fn purges(&self) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        type RawPurge = (Vec<u8>, i64, Vec<u8>, Vec<u8>);
        let rows: Vec<RawPurge> = self.read_one(|c| {
            let mut s = c.prepare(
                "SELECT group_id, seq, channel_id, blob_ids FROM app_purges ORDER BY group_id, seq",
            )?;
            s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<_, _>>()
                .map_err(Into::into)
        })?;
        let mut e = Encoder::new();
        e.array(rows.len());
        for (group_id, seq, channel_id, blob_ids) in rows {
            let ids = wire::decode_blob_ids(&blob_ids)?;
            e.array(4)
                .bytes(&group_id)
                .uint(seq as u64)
                .bytes(&channel_id)
                .array(ids.len());
            for id in ids {
                e.bytes(&id);
            }
        }
        Ok(e.into_vec())
    }

    /// Phase 2. Deletes the app_purges row in one unit; no error when it is absent (L-CORE-38).
    pub fn purge_done(&mut self, group_id: &[u8; 16], seq: u64) -> Result<(), ClientError> {
        self.own()?;
        let seq = checked("seq", seq)?;
        self.write_dyn(&mut |c| {
            c.execute(
                "DELETE FROM app_purges WHERE group_id = ?1 AND seq = ?2",
                params![group_id.as_slice(), seq],
            )?;
            Ok(())
        })
    }

    /// The group's shown rows below `before_seq` (0 = from the newest), at most `limit` (1..=200),
    /// oldest first, each in the 22-element timeline shape. Part C wave 4: each shared-history gap
    /// (`app_history_gaps`) whose `hi` falls inside the page comes as one more row in the same
    /// shape, at `seq = hi`, outside `limit`: status 1, reason `E_HISTORY_GAP`, no sender user, a
    /// zero sender device, no msg id or type, an empty body, provenance 2 and no sharer
    /// (`history::gap_views`). A run of shared rows that wait for their sender's signed list comes the same way, with the
    /// reason `E_HISTORY_UNCHECKED` while that sender has a leaf in an active group, else as a gap. A client that knows
    /// neither shows an unreadable row.
    pub fn timeline(
        &self,
        id: &[u8; 16],
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let before = page_bound(before_seq, limit)?;
        self.read(|c| group_row(c, id))?.ok_or_else(not_found)?;
        let waiting = self.read(|c| super::history::waiting_senders(c, id))?;
        let here = self.with_a_leaf(&waiting)?;
        let rows = self.read_one(|c| {
            let mut views = timeline_views(
                c,
                &timeline_sql(),
                params![id.as_slice(), before, i64::from(limit)],
                id,
                &own.user_id,
            )?;
            // Part C wave 4: the page's history gaps, each one row at its `hi` (`gap_views`).
            // A full page reaches down to its oldest row; a short one to the group's start.
            let floor = if views.len() == limit as usize {
                views.last().map_or(0, |v| v.seq)
            } else {
                0
            };
            let gaps = super::history::gap_views(c, id, floor, before, &here)?;
            if !gaps.is_empty() {
                views.extend(gaps);
                views.sort_by_key(|v| std::cmp::Reverse(v.seq));
            }
            views.reverse();
            Ok(views)
        })?;
        Ok(wire::encode_timeline(&rows))
    }

    /// The message stored at `seq`, in the timeline's shape: one row, or none when no message is there. Unlike
    /// [`Self::timeline`] it finds a reply in a thread.
    pub fn message_at(&self, id: &[u8; 16], seq: u64) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let at = checked("seq", seq)?;
        self.read(|c| group_row(c, id))?.ok_or_else(not_found)?;
        let rows = self.read_one(|c| {
            let at = params![id.as_slice(), at];
            timeline_views(c, &message_sql(), at, id, &own.user_id)
        })?;
        Ok(wire::encode_timeline(&rows))
    }

    /// web3.7 (R25): `[root_row|null, [row…]]`. The root row is the held type-0 root of `root`
    /// (one without a `thread_id`), else null; the rows are the type-0 rows whose `thread_id` is
    /// `root`, newest first, below `before_seq` (0 = from the newest), at most `limit` (1..=200).
    /// Both in the 22-element timeline shape.
    pub fn thread_timeline(
        &self,
        id: &[u8; 16],
        root: &[u8; 16],
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let before = page_bound(before_seq, limit)?;
        self.read(|c| group_row(c, id))?.ok_or_else(not_found)?;
        let (head, rows) = self.read_one(|c| {
            let head = timeline_views(
                c,
                &thread_root_sql(),
                params![id.as_slice(), root.as_slice()],
                id,
                &own.user_id,
            )?
            .pop();
            // Only the replies after the root are in its thread (fix round 1, I1).
            let after = head.as_ref().map_or(0, |h| h.seq as i64);
            let rows = timeline_views(
                c,
                &thread_sql(),
                params![
                    id.as_slice(),
                    root.as_slice(),
                    after,
                    before,
                    i64::from(limit)
                ],
                id,
                &own.user_id,
            )?;
            Ok((head, rows))
        })?;
        Ok(wire::encode_thread_timeline(head.as_ref(), &rows))
    }

    /// web3.7: the group's threads, `[[root_msg_id, root_seq, count, last_ts, excerpt]]`, at most
    /// 50, the latest reply first (`THREADS_SQL`). Fix round 1 (M1): a thread is listed under its
    /// held root only, so `root_seq` is always set; `excerpt` is `excerpt` of the root's shown
    /// body, `''` for a deleted root.
    pub fn threads(&self, id: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        self.read(|c| group_row(c, id))?.ok_or_else(not_found)?;
        let rows = self.read_one(|c| {
            let mut q = c.prepare(THREADS_SQL)?;
            let threads: Vec<([u8; 16], i64, i64, String, i64, i64)> = q
                .query_map([id.as_slice()], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })?
                .collect::<Result<_, _>>()?;
            Ok(threads
                .into_iter()
                .map(
                    |(root, seq, status, body, count, last_ts)| wire::ThreadView {
                        root,
                        root_seq: Some(seq as u64),
                        count: count as u64,
                        last_ts: last_ts as u64,
                        excerpt: if status == STATUS_OK {
                            excerpt(&body, EXCERPT_CHARS)
                        } else {
                            String::new()
                        },
                    },
                )
                .collect::<Vec<_>>())
        })?;
        Ok(wire::encode_threads(&rows))
    }

    pub fn pins(&self, id: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let rows = self
            .read_one(|c| {
                if group_row(c, id)?.is_none() {
                    return Ok(None);
                }
                let mut q = c.prepare(
                "SELECT target, seq, by_user FROM app_pins WHERE group_id = ?1 ORDER BY seq DESC",
            )?;
                let pins: Vec<([u8; 16], i64, [u8; 16])> = q
                    .query_map([id.as_slice()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Result<_, _>>()?;
                let mut views = Vec::new();
                for (msg_id, seq, by_user) in pins {
                    if let Some(t) = fold::resolve(c, id, &msg_id)? {
                        if super::removals::is_tombstoned(c, id, t.seq)? {
                            continue;
                        }
                        let ts: i64 = c.query_row(
                            "SELECT recv_ts FROM app_messages WHERE group_id = ?1 AND seq = ?2",
                            params![id.as_slice(), t.seq as i64],
                            |r| r.get(0),
                        )?;
                        views.push(wire::PinView {
                            target_seq: t.seq,
                            msg_id,
                            pinned_seq: seq as u64,
                            by_user,
                            author: t.sender_user,
                            excerpt: excerpt(&t.shown_body, EXCERPT_CHARS),
                            target_ts: ts as u64,
                            thread_root: shown_thread_root(c, id, t.seq)?,
                        });
                    }
                }
                Ok(Some(views))
            })?
            .ok_or_else(not_found)?;
        Ok(wire::encode_pins(&rows))
    }

    /// Part C wave 4: each member's DM history opt-in, `[[user_id b16, on uint 0|1, seq uint]]` in
    /// user order. It fails closed (R70):
    /// - A member's opt-in is their latest attributable type 8 by `seq`, at any status: accepted,
    ///   deleted, or retracted (each keeps its type and sender), or held for the sender's signed
    ///   list (attributed to the user the held row claims, `app_pending_history.user_id`).
    /// - The member is on only if that row is accepted (status 0) with body "on", and no row of
    ///   unknowable type follows it in the group: a class lie (type 255), an untyped unreadable
    ///   or deleted row (an MLS failure, a sender mismatch, a revoked device, a row deleted before
    ///   this device read it), or a type 8 no user can be named for. Any of these may have been
    ///   the member's withdrawal, so a host can only turn sharing off, never on; a benign one
    ///   turns it off until the member says "on" again.
    /// - A member with no attributable type 8 is absent (read as off).
    ///
    /// Only live rows count (an opt-in is never archived or shared). Phase 2; an unknown group is
    /// `E_CORE_NOT_FOUND`.
    pub fn history_opt_ins(&self, group_id: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let (rows, fence) = self
            .read_one(|c| {
                if group_row(c, group_id)?.is_none() {
                    return Ok(None);
                }
                // The last row whose type, or whose type 8's user, this device cannot know.
                let fence: Option<i64> = c.query_row(
                    "SELECT MAX(m.seq) FROM app_messages m WHERE m.group_id = ?1 AND m.provenance = 0 \
                     AND (m.type = 255 OR (m.type IS NULL AND m.status IN (1, 2)) \
                      OR (m.type = 8 AND m.sender_user IS NULL AND NOT EXISTS ( \
                       SELECT 1 FROM app_pending_history p WHERE p.group_id = m.group_id AND p.seq = m.seq)))",
                    [group_id.as_slice()],
                    |r| r.get(0),
                )?;
                // SQLite takes the bare columns of a MAX() aggregate from the row that holds it.
                let mut q = c.prepare(
                    "SELECT COALESCE(m.sender_user, p.user_id) AS u, MAX(m.seq), \
                     m.status = 0 AND m.body = 'on' FROM app_messages m \
                     LEFT JOIN app_pending_history p ON p.group_id = m.group_id AND p.seq = m.seq \
                     WHERE m.group_id = ?1 AND m.type = 8 AND m.provenance = 0 \
                     AND (m.sender_user IS NOT NULL OR (m.status = 1 AND p.user_id IS NOT NULL)) \
                     GROUP BY u ORDER BY u",
                )?;
                let rows: Vec<([u8; 16], i64, bool)> = q
                    .query_map([group_id.as_slice()], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })?
                    .collect::<Result<_, _>>()?;
                Ok(Some((rows, fence)))
            })?
            .ok_or_else(not_found)?;
        let mut e = Encoder::new();
        e.array(rows.len());
        for (user, seq, on) in rows {
            let on = on && fence.is_none_or(|f| f < seq);
            let seq = u64::try_from(seq)
                .map_err(|_| ClientError::new(E_CORE_STORAGE, "opt-in seq out of range"))?;
            e.array(3).bytes(&user).uint(u64::from(on)).uint(seq);
        }
        Ok(e.into_vec())
    }

    pub fn own_roles_set(
        &mut self,
        community_id: &[u8; 16],
        role_ids: &[u8],
    ) -> Result<(), ClientError> {
        self.own()?;
        if !role_ids.len().is_multiple_of(16) || role_ids.len() > 1024 {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "role_ids must be 0..=64 ids of 16 bytes",
            ));
        }
        self.write_dyn(&mut |c| {
            c.execute(
                "DELETE FROM app_roles WHERE community_id = ?1",
                [community_id.as_slice()],
            )?;
            for id in role_ids.as_chunks::<16>().0 {
                c.execute(
                    "INSERT OR IGNORE INTO app_roles (community_id, role_id) VALUES (?1, ?2)",
                    params![community_id.as_slice(), id],
                )?;
            }
            Ok(())
        })
    }
}

impl ClientCore {
    /// Replaces `group_id`'s role view (web3.5 R1): `pinners` and `broadcasters` are 0..=4096
    /// concatenated 16-byte user ids the host-served view allows `pin_messages` (bit 3) and
    /// `mention_everyone` (bit 18) in the group's channel now; `mentionable` is 0..=4096
    /// concatenated 16-byte ids of the server's roles marked "anyone can mention" (W2a review
    /// finding 1). A view equal to the stored one writes nothing. Otherwise, in one unit, it
    /// replaces the rows, marks the view known, refolds the targets with a 5/6 from a user whose
    /// pin bit changed, and recomputes the mention flag of other users' readable messages naming
    /// a `<@…>` token from a sender whose broadcast bit changed (from every sender when the
    /// mentionable set changed); a group's first view refolds and recomputes all of them. A DM
    /// group has no roles: `E_CORE_STATE`, nothing written.
    ///
    /// The view is the host's claim, not something MLS authenticates: it decides only which pins
    /// and broadcast or role mentions this device counts, never which messages it shows.
    pub fn authority_set(
        &mut self,
        group_id: &[u8; 16],
        pinners: &[u8],
        broadcasters: &[u8],
        mentionable: &[u8],
    ) -> Result<(), ClientError> {
        let own = self.own()?;
        let fits = |ids: &[u8]| ids.len().is_multiple_of(16) && ids.len() / 16 <= AUTHORITY_MAX_IDS;
        if !fits(pinners) || !fits(broadcasters) || !fits(mentionable) {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "pinners, broadcasters and mentionable must be 0..=4096 ids of 16 bytes",
            ));
        }
        let g = group_id.as_slice();
        let ids_of = |ids: &[u8]| sorted_ids(ids.as_chunks::<16>().0.to_vec());
        let (new_p, new_b, new_m) = (ids_of(pinners), ids_of(broadcasters), ids_of(mentionable));
        let (dm, known, old_p, old_b, old_m) = self.read_one(|c| {
            let dm: bool = c
                .query_row(
                    "SELECT community_id IS NULL FROM app_groups WHERE group_id = ?1",
                    [g],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(false);
            let known = c
                .query_row(
                    "SELECT 1 FROM app_authority_known WHERE group_id = ?1",
                    [g],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            let (mut p, mut b) = (Vec::new(), Vec::new());
            let mut q = c.prepare("SELECT bit, user_id FROM app_authority WHERE group_id = ?1")?;
            let rows = q.query_map([g], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, [u8; 16]>(1)?)))?;
            for row in rows {
                let (bit, user) = row?;
                if bit == 3 { &mut p } else { &mut b }.push(user);
            }
            Ok((
                dm,
                known,
                sorted_ids(p),
                sorted_ids(b),
                mentionable_of(c, group_id)?,
            ))
        })?;
        if dm {
            return Err(ClientError::new(
                E_CORE_STATE,
                "a DM group has no role view",
            ));
        }
        if known && old_p == new_p && old_b == new_b && old_m == new_m {
            return Ok(());
        }
        // A first view changes what counts for every sender; a later one only for the users whose
        // bit changed, or for every sender when the mentionable roles changed.
        let all = !known;
        let pin_changed = changed_ids(&old_p, &new_p);
        let broadcast_changed = changed_ids(&old_b, &new_b);
        let every_sender = all || old_m != new_m;
        self.write_dyn(&mut |c| {
            c.execute("DELETE FROM app_authority WHERE group_id = ?1", [g])?;
            c.execute(
                "DELETE FROM app_authority_mentionable WHERE group_id = ?1",
                [g],
            )?;
            {
                let mut insert = c.prepare_cached(
                    "INSERT OR IGNORE INTO app_authority (group_id, bit, user_id) VALUES (?1, ?2, ?3)",
                )?;
                for (bit, ids) in [(3i64, &new_p), (18, &new_b)] {
                    for id in ids {
                        insert.execute(params![g, bit, id.as_slice()])?;
                    }
                }
                let mut insert = c.prepare_cached(
                    "INSERT OR IGNORE INTO app_authority_mentionable (group_id, role_id) VALUES (?1, ?2)",
                )?;
                for id in &new_m {
                    insert.execute(params![g, id.as_slice()])?;
                }
            }
            // The core keeps no clock of its own (every call that needs the time is handed it).
            c.execute(
                "INSERT INTO app_authority_known (group_id, set_at) VALUES (?1, 0) \
                 ON CONFLICT (group_id) DO UPDATE SET set_at = excluded.set_at",
                [g],
            )?;
            if all || !pin_changed.is_empty() {
                let folds: Vec<(Vec<u8>, Option<Vec<u8>>)> = {
                    let mut q = c.prepare(
                        "SELECT DISTINCT reply_to, sender_user FROM app_messages WHERE group_id = ?1 AND type IN (5, 6) AND reply_to IS NOT NULL",
                    )?;
                    q.query_map([g], |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect::<Result<_, _>>()?
                };
                let targets = sorted_ids(
                    folds
                        .into_iter()
                        .filter(|(_, sender)| {
                            all || sender
                                .as_deref()
                                .and_then(|s| <[u8; 16]>::try_from(s).ok())
                                .is_some_and(|s| pin_changed.binary_search(&s).is_ok())
                        })
                        .filter_map(|(target, _)| <[u8; 16]>::try_from(target.as_slice()).ok())
                        .collect(),
                );
                for target in targets {
                    fold::refold(c, group_id, &target, &fold::FoldScope::Pin, None, Some(&own))?;
                }
            }
            if !every_sender && broadcast_changed.is_empty() {
                return Ok(());
            }
            let roles = own_roles_of(c, group_id)?;
            // Every gated token (@everyone, @here, a role) starts "<@"; a direct mention of me
            // reads the same under any view, so recomputing it changes nothing.
            let rows: Vec<RescanRow> = {
                let mut q = c.prepare(
                    "SELECT seq, sender_user, body, mention, reply_to FROM app_messages WHERE group_id = ?1 \
                     AND status = 0 AND type = 0 AND sender_user IS NOT NULL AND sender_user <> ?2 \
                     AND instr(body, '<@') > 0",
                )?;
                q.query_map(params![g, own.user_id.as_slice()], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<Result<_, _>>()?
            };
            for (seq, sender, body, was, reply_to) in rows {
                if !every_sender && broadcast_changed.binary_search(&sender).is_err() {
                    continue;
                }
                let ok = broadcast_ok(c, group_id, &sender)?;
                let now = i64::from(
                    mentions_me_gated(&body, &own.user_id, &roles, &new_m, ok)
                        || replies_to_me(c, group_id, reply_to.as_ref(), &own.user_id)?,
                );
                if now != was {
                    c.execute(
                        "UPDATE app_messages SET mention = ?3 WHERE group_id = ?1 AND seq = ?2",
                        params![g, seq, now],
                    )?;
                }
            }
            Ok(())
        })
    }
}

/// [`ClientCore::activity`]'s statement: per joined or resyncing group, the unread top-level rows, the unread mentions
/// (top level against the group marker, plus each thread's against its own marker), and the newest unread row.
/// Only live rows are unread: restored or shared history (provenance 1 or 2) is history, not news, and is never a
/// mention either (it is stored with `mention = 0`).
pub(super) fn activity_sql() -> String {
    let top = format!("(m.thread_id IS NULL OR NOT {HELD_ROOT})");
    let thread = format!("(m.thread_id IS NOT NULL AND {HELD_ROOT})");
    format!(
        "SELECT g.group_id, \
                 (SELECT COUNT(*) FROM app_messages m WHERE m.group_id = g.group_id AND m.status = 0 AND m.type = 0 AND {top} \
                    AND m.sender_user <> ?1 AND m.sender_user NOT IN (SELECT user_id FROM app_blocked_effective) AND m.seq > COALESCE(r.last_read_seq, 0) AND m.provenance = 0), \
                 (SELECT COUNT(*) FROM app_messages m WHERE m.group_id = g.group_id AND m.status = 0 AND m.type = 0 AND {top} \
                    AND m.sender_user <> ?1 AND m.sender_user NOT IN (SELECT user_id FROM app_blocked_effective) AND m.seq > COALESCE(r.last_read_seq, 0) AND m.mention = 1) \
                 + (SELECT COUNT(*) FROM app_messages m WHERE m.group_id = g.group_id AND m.status = 0 AND m.type = 0 AND {thread} \
                    AND m.sender_user <> ?1 AND m.sender_user NOT IN (SELECT user_id FROM app_blocked_effective) AND m.mention = 1 AND m.seq > COALESCE((SELECT t.last_read_seq \
                    FROM app_thread_read_state t WHERE t.group_id = m.group_id AND t.root = m.thread_id), 0)), \
                 COALESCE((SELECT m.seq FROM app_messages m WHERE m.group_id = g.group_id AND m.status = 0 AND m.type = 0 AND {top} \
                    AND m.sender_user <> ?1 AND m.sender_user NOT IN (SELECT user_id FROM app_blocked_effective) AND m.seq > COALESCE(r.last_read_seq, 0) AND m.provenance = 0 ORDER BY m.seq DESC LIMIT 1), 0), \
                 COALESCE((SELECT m.recv_ts FROM app_messages m WHERE m.group_id = g.group_id AND m.status = 0 AND m.type = 0 AND {top} \
                    AND m.sender_user <> ?1 AND m.sender_user NOT IN (SELECT user_id FROM app_blocked_effective) AND m.seq > COALESCE(r.last_read_seq, 0) AND m.provenance = 0 ORDER BY m.seq DESC LIMIT 1), 0), \
                 COALESCE(r.last_read_seq, 0) \
                 FROM app_groups g LEFT JOIN app_read_state r ON r.group_id = g.group_id \
                 WHERE g.state IN (2, 3) ORDER BY g.group_id"
    )
}

/// [`ClientCore::mentions`]'s statement: the mentions inbox page before `(?2, ?3, ?4)`, newest first. It names its index:
/// `app_messages_by_recency` has the same columns over every message, and the planner has no statistics to tell them apart.
pub(super) fn mentions_sql() -> String {
    format!(
        "SELECT x.group_id, x.seq, x.msg_id, x.root, x.sender_user, x.recv_ts, \
                 x.seq > COALESCE(CASE WHEN x.root IS NOT NULL THEN (SELECT t.last_read_seq \
                    FROM app_thread_read_state t WHERE t.group_id = x.group_id AND t.root = x.root) \
                    ELSE (SELECT r.last_read_seq FROM app_read_state r WHERE r.group_id = x.group_id) END, 0), \
                 COALESCE(x.edit_body, x.body), x.reply_to, x.envelope, x.sender_kind \
                 FROM (SELECT m.group_id, m.seq, m.msg_id, m.sender_user, m.recv_ts, m.edit_body, m.body, \
                    m.reply_to, m.envelope, m.sender_kind, \
                    CASE WHEN m.thread_id IS NOT NULL AND {HELD_ROOT} THEN m.thread_id END AS root \
                    FROM app_messages m INDEXED BY app_messages_mentions_by_ts JOIN app_groups g ON g.group_id = m.group_id \
                    WHERE g.state IN (2, 3) AND m.status = 0 AND m.type = 0 AND m.mention = 1 \
                    AND m.sender_user <> ?1 AND m.sender_user NOT IN (SELECT user_id FROM app_blocked_effective) \
                    AND (?2 = 0 OR (m.recv_ts, m.group_id, m.seq) < (?2, ?3, ?4))) x \
                 ORDER BY x.recv_ts DESC, x.group_id DESC, x.seq DESC LIMIT ?5"
    )
}

#[cfg(test)]
mod mention_tests {
    use super::mentions_me;

    const ME: [u8; 16] = [0xa1; 16];

    #[test]
    fn the_readable_mention_syntax_is_matched_literally() {
        let me = "a1".repeat(16);
        for (body, want) in [
            (format!("hi <@{me}>"), true),
            (format!("<@{me}>"), true),
            ("<@everyone> standup".to_owned(), true),
            ("x<@here>y".to_owned(), true),
            (format!("hi <@{}>", "A1".repeat(16)), false),
            (format!("hi <@{}>", "b2".repeat(16)), false),
            (format!("hi <@{me}"), false),
            (format!("hi @{me}"), false),
            ("<@Everyone>".to_owned(), false),
            ("<@everyone >".to_owned(), false),
            (String::new(), false),
        ] {
            assert_eq!(mentions_me(&body, &ME), want, "{body:?}");
        }
    }

    #[test]
    fn a_broadcast_counts_only_when_the_sender_may_send_one() {
        use super::mentions_me_gated;
        let me = "a1".repeat(16);
        let role = [0x3c; 16];
        for (body, ok, want) in [
            ("<@everyone> standup".to_owned(), true, true),
            ("<@everyone> standup".to_owned(), false, false),
            ("x<@here>y".to_owned(), true, true),
            ("x<@here>y".to_owned(), false, false),
            (format!("<@everyone> <@{me}>"), false, true),
            (format!("<@here> <@{}>", "3c".repeat(16)), false, true),
            ("<@Everyone>".to_owned(), true, false),
            (String::new(), true, false),
        ] {
            assert_eq!(
                mentions_me_gated(&body, &ME, &[role], &[role], ok),
                want,
                "{body:?} {ok}"
            );
        }
    }

    #[test]
    fn a_role_token_counts_only_if_mentionable_or_from_a_broadcaster() {
        use super::mentions_me_gated;
        let (held, other, unheld) = ([0x3c; 16], [0x3d; 16], [0x3e; 16]);
        let token = |c: &str| format!("ops <@{}>", c.repeat(16));
        for (body, mentionable, ok, want) in [
            (token("3c"), vec![], false, false),
            (token("3c"), vec![], true, true),
            (token("3c"), vec![held], false, true),
            (token("3d"), vec![held], false, false),
            (token("3d"), vec![held], true, true),
            (token("3e"), vec![unheld], false, false),
            (token("3e"), vec![unheld], true, false),
        ] {
            assert_eq!(
                mentions_me_gated(&body, &ME, &[held, other], &mentionable, ok),
                want,
                "{body:?} {mentionable:?} {ok}"
            );
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod bot_send_intent_tests {
    use super::*;
    use crate::{cbor::Encoder, mls::ConnHandle};
    use std::sync::{Arc, Mutex};

    const INSTANCE: [u8; 16] = [0x11; 16];
    const COMMUNITY: [u8; 16] = [0x22; 16];
    const INSTALLATION: [u8; 16] = [0x33; 16];
    const USER: [u8; 16] = [0x44; 16];
    const GROUP: [u8; 16] = [0x55; 16];
    const CHANNEL: [u8; 16] = [0x66; 16];
    const CREATE_OP: [u8; 16] = [0x77; 16];
    const OPERATION: [u8; 16] = [0x88; 16];
    const ATTEMPT: [u8; 16] = [0x99; 16];

    fn connection() -> ConnHandle {
        Arc::new(Mutex::new(
            rusqlite::Connection::open_in_memory().expect("sqlite"),
        ))
    }

    fn bot(conn: ConnHandle) -> ClientCore {
        let mut core = ClientCore::open(conn).expect("open core");
        core.bot_bootstrap_begin(&INSTANCE, &COMMUNITY, &INSTALLATION, &[0x77; 32])
            .expect("bootstrap");
        core.bot_bootstrap_complete(&USER, "send bot", 1_800_000_000)
            .expect("enroll");
        core.bot_group_create(&CREATE_OP, &GROUP, &CHANNEL, 0, 0, &[0x88; 32])
            .expect("create group");
        core.bot_group_registered(&CREATE_OP, &GROUP, 1)
            .expect("register group");
        core
    }

    fn request() -> Vec<u8> {
        request_of("persist exactly once")
    }

    fn request_of(body: &str) -> Vec<u8> {
        let mut e = Encoder::new();
        e.array(4).uint(0).null().text(body).array(0);
        e.into_vec()
    }

    /// The code in `Your code is NNNNNN` that a hash in the store's own records gives away, by trying codes.
    fn guessed_code(core: &ClientCore) -> Option<u32> {
        let kept = send_metadata(core);
        (483_000..484_000).find(|code| {
            let request = request_of(&format!("Your code is {code}\n[webhook:CI]"));
            let hash: [u8; 32] = Sha256::digest(&request).into();
            kept.iter()
                .any(|(_, value)| value.windows(32).any(|w| w == hash))
        })
    }

    fn response() -> Vec<u8> {
        let mut e = Encoder::new();
        e.array(3).uint(1).bytes(&[0x5a; 32]).uint(1_800_000_003);
        e.into_vec()
    }

    /// The hash of a request is kept while a retry may have to match it, and no longer: a short text can be found from
    /// its hash by trying.
    #[test]
    fn a_settled_post_leaves_no_hash_to_guess_it_by() {
        let request = request_of("Your code is 483920\n[webhook:CI]");
        for outcome in [0, 1, 2] {
            let mut core = bot(connection());
            let first = core
                .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
                .expect("prepare");
            assert_eq!(guessed_code(&core), Some(483_920), "until it is settled");
            let (_, upload) = upload_from_output(&first);
            let answer = response();
            let settled = receipt(ATTEMPT, &upload, outcome, (outcome == 1).then_some(&answer));
            core.bot_send_receipt(&OPERATION, &settled).expect("settle");
            assert_eq!(guessed_code(&core), None, "outcome {outcome}");
            core.bot_send_receipt(&OPERATION, &settled)
                .expect("the same receipt again");

            let retry =
                core.bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7);
            assert_eq!(retry.ok(), (outcome == 1).then_some(first));
            let successor = [0xaa; 16];
            let next =
                core.bot_send_prepare(&OPERATION, &successor, &GROUP, &request, 1_800_000_002, 8);
            assert_eq!(next.is_ok(), outcome == 0, "outcome {outcome}");
            assert_eq!(
                guessed_code(&core),
                (outcome == 0).then_some(483_920),
                "a new attempt keeps it again until it is settled"
            );
        }
    }

    /// An older Bot left the hash of every post it made. The next open takes those of the settled ones, and leaves the
    /// rest of each record, and the record of a post that is still open, as they were.
    #[test]
    fn hashes_an_older_bot_left_are_cleared_at_open() {
        let request = request_of("Your code is 483920\n[webhook:CI]");
        let hash: [u8; 32] = Sha256::digest(&request).into();
        for settled in [false, true] {
            let conn = connection();
            let mut core = bot(conn.clone());
            let first = core
                .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
                .expect("prepare");
            if settled {
                let (_, upload) = upload_from_output(&first);
                core.bot_send_receipt(&OPERATION, &receipt(ATTEMPT, &upload, 1, Some(&response())))
                    .expect("settle");
            }
            let today = send_metadata(&core);
            for (key, value) in &today {
                let older = if key.starts_with("bot_send_try_") {
                    let mut row = decode_bot_send_row(value).expect("attempt");
                    row.request_hash = hash;
                    encode_bot_send_row(&row)
                } else if key.starts_with("bot_send_op_") {
                    let (a, b, c, d, e, _, current) =
                        decode_bot_send_operation(value).expect("operation");
                    encode_bot_send_operation(&a, &b, &c, &d, &e, &hash, &current)
                } else {
                    continue;
                };
                core.write(|_, u| {
                    u.with_conn(|c| super::super::schema::meta_put(c, key, &older))?;
                    Ok(())
                })
                .expect("an older Bot's record");
            }
            assert_eq!(guessed_code(&core), Some(483_920));
            drop(core);
            let mut core = ClientCore::open(conn).expect("open");
            assert_eq!(guessed_code(&core), (!settled).then_some(483_920));
            assert_eq!(send_metadata(&core), today);
            assert_eq!(
                core.bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
                    .expect("a retry"),
                first
            );
        }
    }

    /// The channel's feed may bring the Bot its own post before, or instead of, the server's answer. The post leaves the
    /// outbox then, and its hash goes with the next open.
    #[test]
    fn the_hash_of_a_post_that_the_feed_settled_goes_at_open() {
        let conn = connection();
        let mut core = bot(conn.clone());
        let request = request_of("Your code is 483920\n[webhook:CI]");
        let first = core
            .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect("prepare");
        conn.lock()
            .expect("connection")
            .execute("DELETE FROM app_outbox", [])
            .expect("the feed brought it");
        drop(core);
        let mut core = ClientCore::open(conn).expect("open");
        assert_eq!(guessed_code(&core), None);
        assert_eq!(
            core.bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
                .expect("a retry"),
            first
        );
    }

    #[test]
    fn rows_queued_in_one_second_read_back_in_insertion_order() {
        let mut core = bot(connection());
        let queued: Vec<[u8; 16]> = (0..8)
            .map(|_| {
                let raw = core
                    .send_prepare(&GROUP, &request(), 1_800_000_002)
                    .expect("queued");
                decode_strict(&raw, |d| {
                    d.array(1)?;
                    d.bytes_exact::<16>()
                })
                .expect("msg id")
            })
            .collect();
        let raw = core.outbox(&GROUP).expect("outbox");
        let listed: Vec<[u8; 16]> = decode_strict(&raw, |d| {
            let n = d.array_len()?;
            let mut ids = Vec::new();
            for _ in 0..n {
                d.array(8)?;
                ids.push(d.bytes_exact::<16>()?);
                for _ in 1..8 {
                    d.skip()?;
                }
            }
            Ok(ids)
        })
        .expect("listed");
        assert_eq!(listed, queued, "insertion order");
    }

    fn upload_from_output(output: &[u8]) -> ([u8; 16], Vec<u8>) {
        decode_strict(output, |d| {
            d.array(2)?;
            Ok((d.bytes_exact()?, d.bytes()?.to_vec()))
        })
        .expect("prepare output")
    }

    fn receipt(attempt: [u8; 16], upload: &[u8], outcome: u64, response: Option<&[u8]>) -> Vec<u8> {
        let (epoch, hash, class) = bot_send_upload_fields(upload).expect("upload fields");
        let mut e = Encoder::new();
        e.array(12)
            .uint(1)
            .bytes(&OPERATION)
            .bytes(&attempt)
            .null()
            .bytes(&COMMUNITY)
            .bytes(&GROUP)
            .uint(7)
            .bytes(&hash)
            .uint(class)
            .uint(outcome)
            .uint(epoch)
            .opt_bytes(response);
        e.into_vec()
    }

    #[test]
    fn exact_ciphertext_replays_after_reopen_and_after_local_epoch_snapshot_changes() {
        let conn = connection();
        let mut core = bot(conn.clone());
        let request = request();
        let first = core
            .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect("prepare");
        let (_, upload) = upload_from_output(&first);
        drop(core);

        conn.lock()
            .expect("connection")
            .execute(
                "UPDATE app_groups SET epoch=epoch+1 WHERE group_id=?1",
                [GROUP.as_slice()],
            )
            .expect("simulate newer epoch snapshot");
        let mut restarted = ClientCore::open(conn).expect("reopen core");
        let replay = restarted
            .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect("replay");
        assert_eq!(replay, first);
        assert!(
            restarted
                .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 8)
                .is_err()
        );
        assert!(
            restarted
                .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &[0x80], 1_800_000_001, 7)
                .is_err()
        );
        let (_, replay_upload) = upload_from_output(&replay);
        assert_eq!(replay_upload, upload);
    }

    fn send_metadata(core: &ClientCore) -> Vec<(String, Vec<u8>)> {
        core.read(|c| {
            let mut statement = c.prepare("SELECT k,v FROM app_meta ORDER BY k")?;
            let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
        .expect("send metadata")
    }

    fn remove_send_group(conn: &ConnHandle, deleted: bool) {
        let conn = conn.lock().expect("connection");
        if deleted {
            conn.execute(
                "DELETE FROM app_groups WHERE group_id=?1",
                [GROUP.as_slice()],
            )
            .expect("delete group");
        } else {
            conn.execute(
                "UPDATE app_groups SET state=?1 WHERE group_id=?2",
                params![STATE_GONE, GROUP.as_slice()],
            )
            .expect("leave group");
        }
    }

    #[test]
    fn exact_pending_and_accepted_send_replay_survives_left_or_deleted_group() {
        for deleted in [false, true] {
            for accepted in [false, true] {
                let conn = connection();
                let mut core = bot(conn.clone());
                let request = request();
                let first = core
                    .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
                    .expect("prepare");
                if accepted {
                    let (_, upload) = upload_from_output(&first);
                    let mut response = Encoder::new();
                    response
                        .array(3)
                        .uint(1)
                        .bytes(&[0x5a; 32])
                        .uint(1_800_000_003);
                    let accepted_receipt = receipt(ATTEMPT, &upload, 1, Some(&response.into_vec()));
                    core.bot_send_receipt(&OPERATION, &accepted_receipt)
                        .expect("accept original send");
                } else {
                    // While a post waits in a group the Bot is in, its operation takes no other text.
                    let other = request_of("changed body");
                    core.bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &other, 1_800_000_001, 7)
                        .expect_err("another text");
                }
                drop(core);
                remove_send_group(&conn, deleted);
                let mut core = ClientCore::open(conn).expect("reopen after removal");
                let metadata = send_metadata(&core);
                let replay = core
                    .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
                    .expect("replay original ciphertext after group removal");
                assert_eq!(replay, first, "deleted={deleted}, accepted={accepted}");
                assert_eq!(
                    send_metadata(&core),
                    metadata,
                    "replay rewrote native metadata"
                );

                // A settled send, and one whose group is gone, keep nothing of their request: the operation alone
                // names them.
                let changed = request_of("changed body");
                assert_eq!(
                    core.bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &changed, 1_800_000_001, 7)
                        .ok(),
                    Some(first.clone())
                );
                for (operation, attempt, body, now, generation) in [
                    (OPERATION, ATTEMPT, request.as_slice(), 1_800_000_002, 7),
                    (OPERATION, ATTEMPT, request.as_slice(), 1_800_000_001, 8),
                    ([0xab; 16], ATTEMPT, request.as_slice(), 1_800_000_001, 7),
                    (OPERATION, [0xac; 16], request.as_slice(), 1_800_000_001, 7),
                ] {
                    assert!(
                        core.bot_send_prepare(&operation, &attempt, &GROUP, body, now, generation)
                            .is_err()
                    );
                    assert_eq!(
                        send_metadata(&core),
                        metadata,
                        "refused replay wrote metadata"
                    );
                }
            }
        }
    }

    /// A pending proposal is transient for a Bot send (`E_CORE_PENDING`, helper status 6, retried by the caller)
    /// and keeps `E_CORE_STATE` for every other sender, which matches on that code.
    #[test]
    fn a_pending_proposal_is_pending_for_a_bot_send_and_a_state_refusal_for_others() {
        let conn = connection();
        let mut core = bot(conn.clone());
        let request = request();
        conn.lock()
            .expect("connection")
            .execute(
                "INSERT INTO app_proposals(group_id,ref,epoch) VALUES(?1,?2,0)",
                params![GROUP.as_slice(), [0xee_u8; 32].as_slice()],
            )
            .expect("a proposal is pending");
        let refused = core
            .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect_err("bot send refused");
        assert_eq!(refused.code, E_CORE_PENDING);
        assert_eq!(refused.detail, "proposals are pending");
        let queued = core
            .send_prepare(&GROUP, &request, 1_800_000_002)
            .expect("queue an ordinary message");
        let (message, _) = decode_strict(&queued, |d| {
            d.array(1)?;
            Ok((d.bytes_exact::<16>()?, ()))
        })
        .expect("message id");
        let refused = core.send_encrypt(&message).expect_err("send refused");
        assert_eq!(refused.code, E_CORE_STATE);
        assert_eq!(refused.detail, "proposals are pending");
    }

    /// Nothing was sealed, so nothing can have been sent: the store is as it was, without the text or its hash. The
    /// caller asks again with the same ids, or never does.
    #[test]
    fn a_bot_send_refused_before_it_was_sealed_leaves_nothing_of_itself() {
        let conn = connection();
        let mut core = bot(conn.clone());
        let request = request();
        let sql = |sql: &str| {
            conn.lock()
                .expect("connection")
                .execute_batch(sql)
                .expect("sql");
        };
        let store = |core: &ClientCore| {
            let waiting: i64 = core
                .read(|c| Ok(c.query_row("SELECT count(*) FROM app_outbox", [], |r| r.get(0))?))
                .expect("outbox");
            (send_metadata(core), waiting)
        };
        let block = "INSERT INTO app_proposals(group_id,ref,epoch) SELECT group_id,zeroblob(32),0 FROM app_groups";
        let successor = [0xaa; 16];
        let mut upload = Vec::new();
        for attempt in [ATTEMPT, successor] {
            sql(block);
            let before = store(&core);
            let refused = core
                .bot_send_prepare(&OPERATION, &attempt, &GROUP, &request, 1_800_000_001, 7)
                .expect_err("the group is busy");
            assert_eq!(refused.code, E_CORE_PENDING);
            assert_eq!(store(&core), before);
            sql("DELETE FROM app_proposals");
            let sent = core
                .bot_send_prepare(&OPERATION, &attempt, &GROUP, &request, 1_800_000_001, 7)
                .expect("the same send later");
            // Another one meanwhile is refused too, and touches neither.
            let before = store(&core);
            let refused = core
                .bot_send_prepare(&[0xb1; 16], &ATTEMPT, &GROUP, &request, 1_800_000_002, 7)
                .expect_err("a message is in flight");
            assert_eq!(refused.code, E_CORE_PENDING);
            assert_eq!(store(&core), before);
            upload = upload_from_output(&sent).1;
            if attempt == ATTEMPT {
                core.bot_send_receipt(&OPERATION, &receipt(ATTEMPT, &upload, 0, None))
                    .expect("closed");
            }
        }
        assert!(!upload.is_empty());
    }

    /// What the caller asks the server about a post with that nobody asks about any more.
    #[test]
    fn a_post_without_an_answer_is_listed_until_it_has_one() {
        let mut core = bot(connection());
        let request = request();
        let none = vec![0x80];
        assert_eq!(core.bot_sends_waiting(Some(&GROUP)).expect("list"), none);
        let first = core
            .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect("prepare");
        core.bot_send_receipt(
            &OPERATION,
            &receipt(ATTEMPT, &upload_from_output(&first).1, 0, None),
        )
        .expect("closed");
        assert_eq!(core.bot_sends_waiting(Some(&GROUP)).expect("list"), none);
        let successor = [0xaa; 16];
        let second = core
            .bot_send_prepare(&OPERATION, &successor, &GROUP, &request, 1_800_000_002, 8)
            .expect("successor");
        let upload = upload_from_output(&second).1;
        let (epoch, hash, class) = bot_send_upload_fields(&upload).expect("upload");
        let mut expected = Encoder::new();
        expected
            .array(1)
            .array(8)
            .bytes(&GROUP)
            .bytes(&OPERATION)
            .bytes(&successor)
            .bytes(&ATTEMPT)
            .uint(8)
            .uint(epoch)
            .uint(class)
            .bytes(&hash);
        let expected = expected.into_vec();
        for group in [Some(&GROUP), None] {
            assert_eq!(core.bot_sends_waiting(group).expect("list"), expected);
        }
        assert_eq!(
            core.bot_sends_waiting(Some(&[0xee; 16])).expect("list"),
            none
        );
    }

    /// Bots before this rule left such posts behind, waiting for a call that never came. The open clears them.
    #[test]
    fn a_post_that_an_older_bot_never_sealed_is_cleared_at_open() {
        let conn = connection();
        let mut core = bot(conn.clone());
        let request = request();
        core.bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect("a post that waits for its answer");
        let before = send_metadata(&core);
        let queued = core
            .send_prepare(&GROUP, &request, 1_800_000_002)
            .expect("queued");
        let message = decode_strict(&queued, |d| {
            d.array(1)?;
            d.bytes_exact::<16>()
        })
        .expect("message id");
        let own = core.own().expect("own identity");
        let request_hash: [u8; 32] = Sha256::digest(&request).into();
        let operation = [0xb1; 16];
        let attempt = BotSendRow {
            state: BOT_SEND_PREPARING,
            predecessor: None,
            request_hash,
            original_now: 1_800_000_002,
            generation: 7,
            message,
            epoch: None,
            class: None,
            ciphertext_hash: None,
            upload: None,
            receipt: None,
        };
        for (key, value) in [
            (
                bot_send_op_key(&operation),
                encode_bot_send_operation(
                    &INSTALLATION,
                    &own.user_id,
                    &own.device_id,
                    &COMMUNITY,
                    &GROUP,
                    &request_hash,
                    &ATTEMPT,
                ),
            ),
            (
                bot_send_attempt_key(&operation, &ATTEMPT),
                encode_bot_send_row(&attempt),
            ),
        ] {
            conn.lock()
                .expect("connection")
                .execute(
                    "INSERT INTO app_meta(k,v) VALUES(?1,?2)",
                    params![key, value],
                )
                .expect("the older Bot's journal");
        }
        drop(core);
        let core = ClientCore::open(conn.clone()).expect("open");
        assert!(!core.bot_stored_text_kept());
        assert_eq!(send_metadata(&core), before);
        let states: Vec<i64> = core
            .read(|c| {
                let mut read = c.prepare("SELECT state FROM app_outbox")?;
                let rows = read.query_map([], |r| r.get(0))?;
                rows.collect::<Result<_, _>>().map_err(Into::into)
            })
            .expect("outbox");
        assert_eq!(states, [1], "the one that waits for its answer stays");
    }

    /// The server answers nobody about a group that the Bot was taken out of. So its post waits no more when the Bot
    /// forgets the group, and an open clears those of a group that was forgotten before this rule. Whether the server
    /// has the post stays open: a receipt that comes after all, once the Bot is back, still settles it.
    #[test]
    fn a_post_left_in_a_forgotten_group_waits_no_more_and_its_text_goes() {
        for (gone, forgotten_before) in [(false, false), (true, false), (true, true)] {
            for outcome in [0, 1] {
                let conn = connection();
                let mut core = bot(conn.clone());
                let sent = core
                    .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request(), 1_800_000_001, 7)
                    .expect("prepare");
                let upload = upload_from_output(&sent).1;
                if gone {
                    conn.lock()
                        .expect("connection")
                        .execute("UPDATE app_groups SET state=4", [])
                        .expect("a group an earlier Bot lost");
                }
                if forgotten_before {
                    drop(core);
                    core = ClientCore::open(conn.clone()).expect("open");
                } else {
                    core.bot_group_forget(&GROUP).expect("forget");
                }
                assert_eq!(core.bot_sends_waiting(None).expect("list"), [0x80]);
                let rows: i64 = core
                    .read(|c| Ok(c.query_row("SELECT count(*) FROM app_outbox", [], |r| r.get(0))?))
                    .expect("outbox");
                assert_eq!(rows, 0, "its text is gone");
                let response = response();
                let late = receipt(
                    ATTEMPT,
                    &upload,
                    outcome,
                    (outcome == 1).then_some(response.as_slice()),
                );
                for _ in 0..2 {
                    core.bot_send_receipt(&OPERATION, &late)
                        .expect("a late receipt");
                }
            }
        }
    }

    /// A damaged row stops neither the clearing of the others nor is it something to clear at every open. A post that
    /// failed, which nobody sends again, goes.
    #[test]
    fn a_damaged_attempt_does_not_stop_the_clearing_and_a_failed_post_goes() {
        let conn = connection();
        let core = bot(conn.clone());
        let mut head = Encoder::new();
        head.array(12)
            .uint(1)
            .uint(BOT_SEND_PREPARING)
            .null()
            .bytes(&[0x51; 32])
            .uint(1)
            .uint(7)
            .bytes(&[0x52; 16])
            .text("damaged");
        let put = |key: String, value: Vec<u8>| {
            conn.lock()
                .expect("connection")
                .execute(
                    "INSERT INTO app_meta(k,v) VALUES(?1,?2)",
                    params![key, value],
                )
                .expect("a row");
        };
        // One attempt is damaged, one has lost its operation.
        put(bot_send_op_key(&[0xb1; 16]), vec![0x80]);
        put(bot_send_attempt_key(&[0xb1; 16], &ATTEMPT), head.into_vec());
        let alone = BotSendRow {
            state: BOT_SEND_PREPARING,
            predecessor: None,
            request_hash: [0x53; 32],
            original_now: 1,
            generation: 7,
            message: [0x54; 16],
            epoch: None,
            class: None,
            ciphertext_hash: None,
            upload: None,
            receipt: None,
        };
        put(
            bot_send_attempt_key(&[0xb2; 16], &ATTEMPT),
            encode_bot_send_row(&alone),
        );
        conn.lock()
            .expect("connection")
            .execute_batch(
                "INSERT INTO app_outbox(msg_id,group_id,envelope,created,state)
                   VALUES(x'55555555555555555555555555555555',zeroblob(16),x'01',1,2);",
            )
            .expect("a post that failed");
        let mut journal = send_metadata(&core);
        journal.retain(|(key, _)| *key != bot_send_attempt_key(&[0xb2; 16], &ATTEMPT));
        drop(core);
        let core = ClientCore::open(conn.clone()).expect("open");
        assert!(!core.bot_stored_text_kept());
        let failed: i64 = core
            .read(|c| Ok(c.query_row("SELECT count(*) FROM app_outbox", [], |r| r.get(0))?))
            .expect("outbox");
        assert_eq!(failed, 0);
        // The damaged one is left to its reader, which refuses it.
        assert_eq!(send_metadata(&core), journal);
        drop(core);
        let core = ClientCore::open_with_room(conn, &|| 0, &|_, _| Ok(false)).expect("open");
        assert!(!core.bot_stored_text_kept(), "nothing is left to clear");
    }

    #[test]
    fn inactive_send_group_refuses_preparing_retry_and_closed_successor_without_writes() {
        for deleted in [false, true] {
            for state in [BOT_SEND_PREPARING, BOT_SEND_CLOSED] {
                let conn = connection();
                let mut core = bot(conn.clone());
                let request = request();
                let first = core
                    .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
                    .expect("prepare");
                let attempt = if state == BOT_SEND_CLOSED {
                    let (_, upload) = upload_from_output(&first);
                    core.bot_send_receipt(&OPERATION, &receipt(ATTEMPT, &upload, 0, None))
                        .expect("close original send");
                    [0xad; 16]
                } else {
                    let key = bot_send_attempt_key(&OPERATION, &ATTEMPT);
                    let raw = core
                        .read(|c| super::super::schema::meta_get(c, &key))
                        .expect("attempt")
                        .expect("attempt row");
                    let mut row = decode_bot_send_row(&raw).expect("decode attempt");
                    row.state = BOT_SEND_PREPARING;
                    row.epoch = None;
                    row.class = None;
                    row.ciphertext_hash = None;
                    row.upload = None;
                    row.receipt = None;
                    conn.lock()
                        .expect("connection")
                        .execute(
                            "UPDATE app_meta SET v=?1 WHERE k=?2",
                            params![encode_bot_send_row(&row), key],
                        )
                        .expect("simulate interrupted preparation");
                    ATTEMPT
                };
                drop(core);
                remove_send_group(&conn, deleted);
                let mut core = ClientCore::open(conn).expect("reopen after removal");
                let metadata = send_metadata(&core);
                assert!(
                    core.bot_send_prepare(&OPERATION, &attempt, &GROUP, &request, 1_800_000_001, 7)
                        .is_err()
                );
                assert_eq!(
                    send_metadata(&core),
                    metadata,
                    "inactive retry wrote preparing metadata"
                );
            }
        }
    }

    #[test]
    fn cached_send_replay_still_checks_every_identity_and_scope_binding() {
        let conn = connection();
        let mut core = bot(conn.clone());
        let request = request();
        core.bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect("prepare");
        let own = core.own().expect("own identity");
        remove_send_group(&conn, true);
        let request_hash: [u8; 32] = Sha256::digest(&request).into();
        for field in 0..5 {
            let mut ids = [INSTALLATION, own.user_id, own.device_id, COMMUNITY, GROUP];
            ids[field] = [0xfe; 16];
            let raw = encode_bot_send_operation(
                &ids[0],
                &ids[1],
                &ids[2],
                &ids[3],
                &ids[4],
                &request_hash,
                &ATTEMPT,
            );
            conn.lock()
                .expect("connection")
                .execute(
                    "UPDATE app_meta SET v=?1 WHERE k=?2",
                    params![raw, bot_send_op_key(&OPERATION)],
                )
                .expect("changed binding fixture");
            let metadata = send_metadata(&core);
            assert!(
                core.bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
                    .is_err(),
                "binding field={field}"
            );
            assert_eq!(
                send_metadata(&core),
                metadata,
                "binding refusal wrote metadata"
            );
        }
    }

    #[test]
    fn bot_send_refuses_a_group_outside_its_bound_community() {
        let mut core = bot(connection());
        let foreign = [0xbb; 16];
        let foreign_group = [0xcc; 16];
        core.group_create(&foreign_group, Some(&foreign), &[0xdd; 16], 0, &[0xee; 32])
            .expect("foreign group fixture");
        assert!(
            core.bot_send_prepare(
                &OPERATION,
                &ATTEMPT,
                &foreign_group,
                &request(),
                1_800_000_001,
                7
            )
            .is_err()
        );
        assert!(
            core.read(|c| crate::client::schema::meta_get(c, &bot_send_op_key(&OPERATION)))
                .expect("read operation")
                .is_none()
        );
    }

    #[test]
    fn only_closed_attempt_allows_an_explicit_successor() {
        let mut core = bot(connection());
        let request = request();
        let first = core
            .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect("prepare");
        let (_, upload) = upload_from_output(&first);
        let closed = receipt(ATTEMPT, &upload, 0, None);
        core.bot_send_receipt(&OPERATION, &closed)
            .expect("close not accepted");

        let successor = [0xaa; 16];
        let next = core
            .bot_send_prepare(&OPERATION, &successor, &GROUP, &request, 1_800_000_002, 8)
            .expect("successor");
        assert_ne!(next, first);
        assert_eq!(
            core.bot_send_prepare(&OPERATION, &successor, &GROUP, &request, 1_800_000_002, 8)
                .expect("same successor retry"),
            next
        );
    }

    #[test]
    fn accepted_receipt_confirms_its_original_response_and_unknown_is_terminal() {
        let mut core = bot(connection());
        let request = request();
        let first = core
            .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect("prepare");
        let (_, upload) = upload_from_output(&first);
        let mut response = Encoder::new();
        response
            .array(3)
            .uint(1)
            .bytes(&[0x5a; 32])
            .uint(1_800_000_003);
        let response = response.into_vec();
        let accepted = receipt(ATTEMPT, &upload, 1, Some(&response));
        core.bot_send_receipt(&OPERATION, &accepted)
            .expect("confirm original response");
        let (message, _) = upload_from_output(&first);
        let (seq, tag, recv_ts): (i64, Vec<u8>, i64) = core
            .read(|c| {
                c.query_row(
                    "SELECT seq,franking_tag,recv_ts FROM app_messages WHERE msg_id=?1",
                    [message.as_slice()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(Into::into)
            })
            .expect("confirmed own message");
        assert_eq!(seq, 1);
        assert_eq!(tag, vec![0x5a; 32]);
        assert_eq!(recv_ts, 1_800_000_003);
        core.bot_send_receipt(&OPERATION, &accepted)
            .expect("idempotent accepted receipt");
        let downgraded = receipt(ATTEMPT, &upload, 0, None);
        assert!(core.bot_send_receipt(&OPERATION, &downgraded).is_err());

        let other_conn = connection();
        let mut other = bot(other_conn);
        let unknown_first = other
            .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request, 1_800_000_001, 7)
            .expect("prepare");
        let (_, unknown_upload) = upload_from_output(&unknown_first);
        let unknown = receipt(ATTEMPT, &unknown_upload, 2, None);
        other
            .bot_send_receipt(&OPERATION, &unknown)
            .expect("resolve unknown");
        assert!(
            other
                .bot_send_prepare(&OPERATION, &[0xaa; 16], &GROUP, &request, 1_800_000_002, 8)
                .is_err()
        );
    }

    #[test]
    fn accepted_receipt_and_direct_confirmation_reject_zero_sequence() {
        let mut core = bot(connection());
        let first = core
            .bot_send_prepare(&OPERATION, &ATTEMPT, &GROUP, &request(), 1_800_000_001, 7)
            .expect("prepare");
        let (message, upload) = upload_from_output(&first);
        let mut response = Encoder::new();
        response
            .array(3)
            .uint(0)
            .bytes(&[0x5a; 32])
            .uint(1_800_000_003);
        let response = response.into_vec();

        let accepted = receipt(ATTEMPT, &upload, 1, Some(&response));
        assert!(core.bot_send_receipt(&OPERATION, &accepted).is_err());
        assert!(core.send_confirm(&message, &response).is_err());
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod query_plan_tests {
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

    /// Final wave (I7, T3): the mention badges and the mentions inbox read only the rows that mention this account, by
    /// an index of their own, instead of scanning every message of a group (activity's thread mentions) or of the store
    /// (the inbox page). The indexes are additive: a migrated store has them, and an older client ignores them.
    #[test]
    fn the_mention_reads_use_their_indexes() {
        let c = rusqlite::Connection::open_in_memory().expect("open");
        super::super::schema::migrate_conn(&c).expect("migrate");
        let activity = plan(&c, &activity_sql());
        assert!(
            activity.contains("USING INDEX app_messages_mentions "),
            "activity's mention counts:\n{activity}"
        );
        let inbox = plan(&c, &mentions_sql());
        assert!(
            inbox.contains("USING INDEX app_messages_mentions_by_ts"),
            "the mentions inbox:\n{inbox}"
        );
    }
}
