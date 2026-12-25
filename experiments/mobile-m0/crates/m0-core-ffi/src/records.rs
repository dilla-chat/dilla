//! The rows the screens read, decoded from the core's CBOR: one field for each element, in the wire's order.
//!
//! **Never log a record.** Kotlin's `toString()` and Swift's `print` of one show every field, and they hold messages and
//! ids. None derives `Debug`, which stops only Rust. No secret is a field: the session's token is behind an object.

use crate::store::wipe;
use crate::{M0Error, guard};
use dilla_core::cbor::{CborError, Decoder, decode_strict};
use dilla_core::client::{PushedList as CorePushed, RemovalFeedEntry};
use std::sync::Arc;

/// One row of `ClientCore::timeline`. Never log a row: printing it shows the message.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct TimelineRow {
    pub seq: u64,
    pub epoch: u64,
    pub recv_ts: u64,
    pub status: u64,
    pub reason: String,
    pub sender_user: Option<Vec<u8>>,
    pub sender_device: Vec<u8>,
    pub sender_kind: Option<u64>,
    pub sender_tier: Option<u64>,
    pub msg_id: Option<Vec<u8>>,
    pub ty: Option<u64>,
    pub body: String,
    pub edited_seq: u64,
    pub reply: Option<Reply>,
    pub reactions: Vec<Reaction>,
    pub pinned: u64,
    pub attachments: Vec<AttachmentSummary>,
    pub mention: u64,
    pub thread: Option<ThreadSummary>,
    /// 0 live, 1 restored from the archive, 2 shared by another member.
    pub provenance: u64,
    pub shared_by: Option<Vec<u8>>,
    pub previews: Vec<Preview>,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct Reply {
    pub reply_to: Vec<u8>,
    pub target_seq: Option<u64>,
    pub target_user: Option<Vec<u8>>,
    pub excerpt: String,
    pub state: u64,
    pub thread_root: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct Reaction {
    pub emoji: String,
    pub count: u64,
    pub mine: u64,
    /// At most three of the users who reacted.
    pub reactors: Vec<Vec<u8>>,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentSummary {
    pub index: u64,
    pub size: u64,
    pub mime: String,
    pub w: Option<u64>,
    pub h: Option<u64>,
    pub has_thumb: u64,
    pub name: String,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ThreadSummary {
    pub count: u64,
    pub last_ts: u64,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct Preview {
    pub url: String,
    pub title: String,
    pub description: String,
    pub image: Option<Vec<u8>>,
}

/// One row of `ClientCore::groups`.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroupRow {
    pub group_id: Vec<u8>,
    pub kind: u64,
    pub community_id: Option<Vec<u8>>,
    pub target_id: Vec<u8>,
    pub state: u64,
    pub epoch: u64,
    pub next_seq: u64,
    pub proposals_pending: u64,
    pub pending_commit: u64,
}

/// One row of `ClientCore::activity`.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ActivityRow {
    pub group_id: Vec<u8>,
    pub unread: u64,
    pub mentions: u64,
    pub last_seq: u64,
    pub last_ts: u64,
    pub last_read_seq: u64,
}

/// `ClientCore::identity`.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct IdentityState {
    /// 0 none, 1 signing up, 2 ready, 3 enrolling.
    pub phase: u64,
    pub instance_id: Option<Vec<u8>>,
    pub user_id: Option<Vec<u8>>,
    pub device_id: Option<Vec<u8>>,
    pub username: String,
    pub list_published: bool,
}

/// The session's token. Printing the object shows nothing of it; only `reveal` answers it.
#[derive(uniffi::Object)]
pub struct SessionToken(String);

#[uniffi::export]
impl SessionToken {
    pub fn reveal(&self) -> Result<String, M0Error> {
        guard(|| Ok(self.0.clone()))
    }
}

impl Drop for SessionToken {
    fn drop(&mut self) {
        wipe(&mut std::mem::take(&mut self.0).into_bytes());
    }
}

/// `ClientCore::session`.
#[derive(Clone, uniffi::Record)]
pub struct SessionState {
    pub token: Arc<SessionToken>,
    pub expires: u64,
    pub idle_expires: u64,
}

/// One entry of the server's removal feed, for `M0Core::ingest_removals`.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemovalEntry {
    pub revision: u64,
    pub proof: Vec<u8>,
    /// 64 bytes.
    pub signature: Vec<u8>,
    pub accepted_at: u64,
}

/// What `M0Core::ingest_device_list` did: the core's `PushedList`, the one answer that is not CBOR there.
#[derive(Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PushedList {
    Current { changed: bool, version: u64 },
    Held { changed: bool, version: u64 },
    Behind { version: u64, head: u64 },
}

impl From<CorePushed> for PushedList {
    fn from(list: CorePushed) -> Self {
        match list {
            CorePushed::Current { changed, version } => Self::Current { changed, version },
            CorePushed::Held { changed, version } => Self::Held { changed, version },
            CorePushed::Behind { version, head } => Self::Behind { version, head },
        }
    }
}

impl RemovalEntry {
    /// `None` when the signature is not 64 bytes.
    pub(crate) fn into_core(self) -> Option<RemovalFeedEntry> {
        Some(RemovalFeedEntry {
            revision: self.revision,
            proof: self.proof,
            signature: self.signature.try_into().ok()?,
            accepted_at: self.accepted_at,
        })
    }
}

/// Decodes one answer of the core; a shape this build does not know is `E_SHAPE`.
pub(crate) fn decode<T>(
    bytes: &[u8],
    read: impl FnOnce(&mut Decoder<'_>) -> Result<T, CborError>,
) -> Result<T, M0Error> {
    decode_strict(bytes, read).map_err(|_| M0Error::new("E_SHAPE"))
}

/// An array of `read`'s rows.
pub(crate) fn list<T>(
    d: &mut Decoder<'_>,
    mut read: impl FnMut(&mut Decoder<'_>) -> Result<T, CborError>,
) -> Result<Vec<T>, CborError> {
    let n = d.array_len()?;
    (0..n).map(|_| read(d)).collect()
}

fn optional<T>(
    d: &mut Decoder<'_>,
    read: impl FnOnce(&mut Decoder<'_>) -> Result<T, CborError>,
) -> Result<Option<T>, CborError> {
    if d.try_null()? {
        Ok(None)
    } else {
        read(d).map(Some)
    }
}

fn id(d: &mut Decoder<'_>) -> Result<Vec<u8>, CborError> {
    d.bytes_exact::<16>().map(Vec::from)
}

fn optional_id(d: &mut Decoder<'_>) -> Result<Option<Vec<u8>>, CborError> {
    Ok(d.opt_bytes_exact::<16>()?.map(Vec::from))
}

fn text(d: &mut Decoder<'_>) -> Result<String, CborError> {
    d.text().map(str::to_owned)
}

// Rust evaluates a struct literal's fields in the order they are written, which is the wire's order here.

pub(crate) fn timeline_row(d: &mut Decoder<'_>) -> Result<TimelineRow, CborError> {
    d.array(22)?;
    Ok(TimelineRow {
        seq: d.uint()?,
        epoch: d.uint()?,
        recv_ts: d.uint()?,
        status: d.uint()?,
        reason: text(d)?,
        sender_user: optional_id(d)?,
        sender_device: id(d)?,
        sender_kind: d.opt_uint()?,
        sender_tier: d.opt_uint()?,
        msg_id: optional_id(d)?,
        ty: d.opt_uint()?,
        body: text(d)?,
        edited_seq: d.uint()?,
        reply: optional(d, |d| {
            d.array(6)?;
            Ok(Reply {
                reply_to: id(d)?,
                target_seq: d.opt_uint()?,
                target_user: optional_id(d)?,
                excerpt: text(d)?,
                state: d.uint()?,
                thread_root: optional_id(d)?,
            })
        })?,
        reactions: list(d, |d| {
            d.array(4)?;
            Ok(Reaction {
                emoji: text(d)?,
                count: d.uint()?,
                mine: d.uint()?,
                reactors: list(d, id)?,
            })
        })?,
        pinned: d.uint()?,
        attachments: list(d, |d| {
            d.array(7)?;
            Ok(AttachmentSummary {
                index: d.uint()?,
                size: d.uint()?,
                mime: text(d)?,
                w: d.opt_uint()?,
                h: d.opt_uint()?,
                has_thumb: d.uint()?,
                name: text(d)?,
            })
        })?,
        mention: d.uint()?,
        thread: optional(d, |d| {
            d.array(2)?;
            Ok(ThreadSummary {
                count: d.uint()?,
                last_ts: d.uint()?,
            })
        })?,
        provenance: d.uint()?,
        shared_by: optional_id(d)?,
        previews: list(d, |d| {
            d.array(4)?;
            Ok(Preview {
                url: text(d)?,
                title: text(d)?,
                description: text(d)?,
                image: d.opt_bytes()?.map(<[u8]>::to_vec),
            })
        })?,
    })
}

pub(crate) fn group_row(d: &mut Decoder<'_>) -> Result<GroupRow, CborError> {
    d.array(9)?;
    Ok(GroupRow {
        group_id: id(d)?,
        kind: d.uint()?,
        community_id: optional_id(d)?,
        target_id: id(d)?,
        state: d.uint()?,
        epoch: d.uint()?,
        next_seq: d.uint()?,
        proposals_pending: d.uint()?,
        pending_commit: d.uint()?,
    })
}

pub(crate) fn activity_row(d: &mut Decoder<'_>) -> Result<ActivityRow, CborError> {
    d.array(6)?;
    Ok(ActivityRow {
        group_id: id(d)?,
        unread: d.uint()?,
        mentions: d.uint()?,
        last_seq: d.uint()?,
        last_ts: d.uint()?,
        last_read_seq: d.uint()?,
    })
}

pub(crate) fn identity(d: &mut Decoder<'_>) -> Result<IdentityState, CborError> {
    d.array(6)?;
    Ok(IdentityState {
        phase: d.uint()?,
        instance_id: optional_id(d)?,
        user_id: optional_id(d)?,
        device_id: optional_id(d)?,
        username: text(d)?,
        list_published: d.uint()? != 0,
    })
}

pub(crate) fn session(d: &mut Decoder<'_>) -> Result<Option<SessionState>, CborError> {
    optional(d, |d| {
        d.array(3)?;
        Ok(SessionState {
            token: Arc::new(SessionToken(text(d)?)),
            expires: d.uint()?,
            idle_expires: d.uint()?,
        })
    })
}
