//! `timeline:<channel>` (types.ts `TimelineState`, `TimelineItem`), built from the core's stored rows and its outbox
//! as derive.ts `buildTimeline` builds it: one item per displayable stored row (type 0), in the core's order, then one
//! per outbox post the store does not hold yet; an own stored row whose message id is known keeps its outbox key
//! (`o<msg id>`), so a sent message is never shown twice and does not change key when it is confirmed.

use std::collections::{HashMap, HashSet};

use crate::gateway::frames::Value;
use crate::sync::file_removals::FileAccess;
use crate::sync::value::{DecodeError, Rows, arr, bin16, bin32, bytes, opt, text, u53, uint};

use super::{ChannelGroupState, ChannelId, DeviceId, MessageId, Redacted, UserId, hex};
use crate::features::moderation::Evidence;
pub use crate::features::preview::LinkPreview;

/// types.ts `TIMELINE_PAGE`: the rows read for an open timeline.
pub const TIMELINE_PAGE: u32 = 100;

/// `TimelineItemState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineItemState {
    Ok,
    Pending,
    Failed,
    CannotRead,
    Deleted,
}

/// `ReplyRef`, as the core resolved it.
#[derive(Clone, PartialEq, Eq)]
pub struct ReplyRef {
    pub msg_id: MessageId,
    pub state: Quoted,
    pub sender_user: Option<UserId>,
    pub excerpt: String,
    pub seq: Option<u64>,
}

/// What the original of a reply is here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quoted {
    Shown,
    Missing,
    Gone(Gone),
}

/// `ReactionSummary`. Its Debug prints the emoji's length only: a reaction is message content.
#[derive(Clone, PartialEq, Eq)]
pub struct Reaction {
    pub emoji: String,
    pub count: u32,
    pub mine: bool,
    /// Up to three of the people who reacted: you first, then the newest. A person's id is not
    /// message content, but their reaction is; the Debug prints the count only.
    pub reactors: Vec<UserId>,
}

/// Whether a file of a message is there. Only a [`FileState::Present`] one is opened, and any other has no name, size or
/// small picture here (protocol/10 § Removing files of a message).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileState {
    #[default]
    Present,
    /// A moderator removed it.
    Removed,
    /// An entry removes it, and this device could not check who made it.
    RemovalUnchecked,
    /// Withheld until this device read which files were removed: it is loading, and nobody removed it. Its type is
    /// known, so that a picture can wait as one.
    Waiting,
    /// Withheld: this device cannot read which files were removed, so it could not check this one.
    Unchecked,
}

impl FileState {
    /// By the core's number of how a file was removed.
    pub(crate) fn removed(how: u64) -> Option<Self> {
        Some(match how {
            0 => Self::Present,
            1 => Self::Removed,
            2 => Self::RemovalUnchecked,
            _ => return None,
        })
    }

    /// What is said of a file that is there while its removals cannot be known.
    pub(crate) fn withheld(access: FileAccess) -> Option<Self> {
        match access {
            FileAccess::Open | FileAccess::Rereading => None,
            FileAccess::Waiting => Some(Self::Waiting),
            FileAccess::Unchecked => Some(Self::Unchecked),
        }
    }
}

/// What the UI may know of an attachment: never its key, nonce or blob id.
#[derive(Clone, PartialEq, Eq)]
pub struct Attachment {
    pub index: u32,
    pub size: u64,
    pub mime: String,
    pub name: String,
    pub state: FileState,
}

/// Withholds the files of `rows` that no entry removes, as `access` says. An entry that was read keeps its effect.
pub(crate) fn withhold_files(rows: &mut [TimelineRow], access: FileAccess) {
    let Some(state) = FileState::withheld(access) else {
        return;
    };
    for file in rows.iter_mut().flat_map(|r| &mut r.attachments) {
        if file.state == FileState::Present {
            (file.state, file.size) = (state, 0);
            file.name.clear();
            if state == FileState::Unchecked {
                file.mime.clear();
            }
        }
    }
}

/// types.ts `PendingAction`: an edit, delete, reaction or pin still in the outbox, shown on the message it aims at
/// (derive.ts `buildTimeline`'s folds).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAction {
    /// The fold row's own outbox message id: retry and discard take it.
    pub msg_id: MessageId,
    /// 1 edit, 2 delete, 3 react, 4 unreact, 5 pin, 6 unpin.
    pub kind: u8,
    /// Failed (`state 2`), else pending.
    pub failed: bool,
    /// The failure's code; empty while pending.
    pub reason: String,
}

/// Where a stored message came from (ruling R56; protocol/06 § Archive): received live by this device, restored from
/// this account's history archive, or history another member shared. The UI says so; it never changes trust.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Provenance {
    #[default]
    Live,
    /// Restored from this account's archive.
    Archive,
    /// Shared by another member; `by` is the sharer (`None` only when the store recorded none).
    Shared { by: Option<UserId> },
}

/// The reason the core gives a history gap row (protocol/06 § History bundle): fingerprinted rows of the instance that
/// the shared bundle did not carry, shown as one row at the gap's newest seq.
pub const HISTORY_GAP: &str = "E_HISTORY_GAP";
/// The reason of the row that stands for shared messages of a sender whose signed device list this device could not read
/// yet, or whose changed key the person has not confirmed. The list is asked for again; the messages show, or become a gap, once
/// it is there and stands.
pub const HISTORY_UNCHECKED: &str = "E_HISTORY_UNCHECKED";
/// The reason of a deleted row whose removal this device could not check: it is hidden, and nothing of it was wiped.
pub const REMOVAL_UNVERIFIED: &str = "E_REMOVAL_UNVERIFIED";
/// The reason of a deleted row that a moderator removed, as this device checked.
pub const REMOVED_BY_MODERATOR: &str = "E_REMOVED_BY_MODERATOR";

/// Who took a deleted message away, as far as this device knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    /// Its author, or nobody says who: the instance alone calls it deleted.
    ByAuthor,
    /// A moderator, whose signed removal this device checked.
    ByModerator,
    /// Somebody, by a removal this device could not check.
    Unverified,
}

/// Part C wave 4, Task 26: a newcomer's import of the history a member shared with it, per channel
/// ([`crate::features::history::receive`]). Codes and counts only: what the UI renders (Task 29 owns the labels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedImport {
    /// The bundle's parts are downloading: `done` of `total`.
    Importing { done: u32, total: u32 },
    /// Imported: the rows stored and the gaps left in the shared range.
    Done { imported: u64, gaps: u32 },
    /// Stopped, with its outcome code ([`crate::features::history::receive::Outcome::code`]).
    Failed(&'static str),
}

/// `TimelineItem`.
#[derive(Clone, PartialEq, Eq)]
pub struct TimelineItem {
    /// `o<msg id hex>` for an outbox row and an own stored row with a known message id; [`stored_key`] otherwise.
    pub key: String,
    pub state: TimelineItemState,
    /// The raw code for `CannotRead` and `Failed`, [`REMOVAL_UNVERIFIED`], [`REMOVED_BY_MODERATOR`] or empty for `Deleted`, else empty.
    pub reason: String,
    pub sender_user: Option<UserId>,
    pub sender_device: Option<DeviceId>,
    /// Sent from this device, so its key is the outbox's. What the author may do goes by [`TimelineItem::mine`].
    pub own: bool,
    /// The sender credential claims a Bot (types.ts `bot`).
    pub bot: bool,
    /// Unix seconds: the stored row's receive time, or the outbox row's creation.
    pub ts: u64,
    /// Empty unless the state is `Ok`, `Pending` or `Failed`.
    pub body: String,
    pub msg_id: Option<MessageId>,
    /// The stored seq; `None` for an outbox item.
    pub seq: Option<u64>,
    pub edited: bool,
    pub reply: Option<ReplyRef>,
    pub reactions: Vec<Reaction>,
    pub pinned: bool,
    pub attachments: Vec<Attachment>,
    pub mention: bool,
    /// The edits, deletes, reactions and pins of this message still in the outbox, in queue order.
    pub actions: Vec<PendingAction>,
    /// Ruling R56: where a stored row came from; `Live` for an outbox item.
    pub provenance: Provenance,
    /// Wire 10: the link previews the sender's app made for a shown post, as they ride in its envelope (at most two);
    /// empty for any other item. A receiver shows a card only while its url is a bare link of the shown body.
    pub previews: Vec<LinkPreview>,
}

impl TimelineItem {
    /// Whether `viewer`, the signed-in user, sent this message, from any of their devices. An author's edit and delete go
    /// by the user (protocol/04 § Semantics); [`TimelineItem::own`] is this device only.
    pub fn mine(&self, viewer: Option<UserId>) -> bool {
        self.own || (self.sender_user.is_some() && self.sender_user == viewer)
    }

    /// A row that stands for earlier messages which do not show, and is nobody's message: the instance fingerprinted them and
    /// the shared bundle did not carry them, or they wait to be checked ([`Self::is_unchecked_history`]).
    pub fn is_history_gap(&self) -> bool {
        self.state == TimelineItemState::CannotRead
            && [HISTORY_GAP, HISTORY_UNCHECKED].contains(&self.reason.as_str())
    }

    /// The [`Self::is_history_gap`] row of messages that wait for their sender's device list.
    pub fn is_unchecked_history(&self) -> bool {
        self.is_history_gap() && self.reason == HISTORY_UNCHECKED
    }

    /// Who removed it; `None` unless it is deleted.
    pub fn gone(&self) -> Option<Gone> {
        (self.state == TimelineItemState::Deleted).then_some(match self.reason.as_str() {
            REMOVED_BY_MODERATOR => Gone::ByModerator,
            REMOVAL_UNVERIFIED => Gone::Unverified,
            _ => Gone::ByAuthor,
        })
    }

    /// A message removed by someone this device could not check.
    pub fn is_unverified_removal(&self) -> bool {
        self.gone() == Some(Gone::Unverified)
    }

    /// The member who shared this row (ruling R79: the type 7's authenticated sender); `None` for any other row.
    pub fn shared_by(&self) -> Option<UserId> {
        match self.provenance {
            Provenance::Shared { by } if !self.is_history_gap() => by,
            _ => None,
        }
    }
}

/// `TimelineState`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timeline {
    pub channel_id: ChannelId,
    pub group: ChannelGroupState,
    pub items: Vec<TimelineItem>,
    pub has_earlier: bool,
}

impl Timeline {
    /// The stored items' bodies, oldest first (for tests and logs).
    pub fn bodies(&self) -> Vec<&str> {
        self.items.iter().map(|i| i.body.as_str()).collect()
    }
}

/// core-port.ts `TimelineRow` (18 elements, 19 since web3.7).
#[derive(Clone)]
pub(crate) struct TimelineRow {
    pub seq: u64,
    pub recv_ts: u64,
    /// 0 readable, 1 cannot be read, 2 deleted.
    pub status: u8,
    pub reason: String,
    pub sender_user: Option<[u8; 16]>,
    pub sender_device: [u8; 16],
    pub sender_kind: Option<u64>,
    pub msg_id: Option<[u8; 16]>,
    pub kind: Option<u64>,
    pub body: String,
    pub edited_seq: u64,
    pub reply: Option<ReplyRef>,
    pub reactions: Vec<Reaction>,
    pub pinned: bool,
    pub attachments: Vec<Attachment>,
    pub mention: bool,
    /// Ruling R56: where the stored row came from (live when the core predates the field).
    pub provenance: Provenance,
    /// Wire 10: the post's link previews (none when the core predates the field).
    pub previews: Vec<LinkPreview>,
}

/// core-port.ts `OutboxRow`: `[msg_id, state, error, created, body, type, reply_to|null, attachments]`.
#[derive(Clone)]
pub(crate) struct OutboxRow {
    pub msg_id: [u8; 16],
    /// 0 queued, 1 in flight, 2 failed.
    pub state: u8,
    pub error: String,
    pub created: u64,
    pub body: String,
    pub kind: u8,
    pub reply_to: Option<[u8; 16]>,
    pub attachments: Vec<Attachment>,
    /// The attachments' blob ids, in the same order: a discarded row's references are deleted (send.ts `discardSend`,
    /// controller.ts `onDiscarded`).
    pub blobs: Vec<[u8; 32]>,
}

// R21: the decrypted texts of a message (its body, a reply's excerpt, an attachment's name) never reach Debug output; it
// shows their lengths, beside the ids and states that are not content.

impl std::fmt::Debug for ReplyRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplyRef")
            .field("msg_id", &self.msg_id)
            .field("state", &self.state)
            .field("sender_user", &self.sender_user)
            .field("excerpt", &Redacted(&self.excerpt))
            .field("seq", &self.seq)
            .finish()
    }
}

impl std::fmt::Debug for Reaction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reaction")
            .field("emoji", &Redacted(&self.emoji))
            .field("count", &self.count)
            .field("mine", &self.mine)
            .field("reactors", &self.reactors.len())
            .finish()
    }
}

impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attachment")
            .field("index", &self.index)
            .field("size", &self.size)
            .field("mime", &self.mime)
            .field("name", &Redacted(&self.name))
            .field("state", &self.state)
            .finish()
    }
}

impl std::fmt::Debug for TimelineItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimelineItem")
            .field("key", &self.key)
            .field("state", &self.state)
            .field("reason", &self.reason)
            .field("sender_user", &self.sender_user)
            .field("sender_device", &self.sender_device)
            .field("own", &self.own)
            .field("bot", &self.bot)
            .field("ts", &self.ts)
            .field("body", &Redacted(&self.body))
            .field("msg_id", &self.msg_id)
            .field("seq", &self.seq)
            .field("edited", &self.edited)
            .field("reply", &self.reply)
            .field("reactions", &self.reactions)
            .field("pinned", &self.pinned)
            .field("attachments", &self.attachments)
            .field("mention", &self.mention)
            .field("actions", &self.actions)
            .field("provenance", &self.provenance)
            .field("previews", &self.previews.len())
            .finish()
    }
}

impl std::fmt::Debug for TimelineRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimelineRow")
            .field("seq", &self.seq)
            .field("status", &self.status)
            .field("msg_id", &self.msg_id)
            .field("kind", &self.kind)
            .field("body", &Redacted(&self.body))
            .field("reply", &self.reply)
            .field("attachments", &self.attachments)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for OutboxRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutboxRow")
            .field("msg_id", &self.msg_id)
            .field("state", &self.state)
            .field("error", &self.error)
            .field("body", &Redacted(&self.body))
            .field("kind", &self.kind)
            .field("attachments", &self.attachments)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for PinnedItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinnedItem")
            .field("msg_id", &self.msg_id)
            .field("seq", &self.seq)
            .field("excerpt", &Redacted(&self.excerpt))
            .field("pinned_seq", &self.pinned_seq)
            .field("thread_root", &self.thread_root)
            .finish_non_exhaustive()
    }
}

fn flag(v: &Value) -> Result<bool, DecodeError> {
    match u53(v)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(DecodeError("a flag is 0 or 1")),
    }
}

fn reply(v: &Value) -> Result<ReplyRef, DecodeError> {
    let a = v.as_array().ok_or(DecodeError("reply"))?;
    if a.len() != 5 && a.len() != 6 {
        return Err(DecodeError("a reply has 5 or 6 elements"));
    }
    let state = match u53(&a[4])? {
        0 => Quoted::Shown,
        1 => Quoted::Missing,
        2 => Quoted::Gone(Gone::ByAuthor),
        3 => Quoted::Gone(Gone::ByModerator),
        4 => Quoted::Gone(Gone::Unverified),
        _ => return Err(DecodeError("reply state")),
    };
    Ok(ReplyRef {
        msg_id: MessageId(bin16(&a[0])?),
        seq: opt(&a[1], uint)?,
        sender_user: opt(&a[2], bin16)?.map(UserId),
        excerpt: text(&a[3])?,
        state,
    })
}

fn reaction(v: &Value) -> Result<Reaction, DecodeError> {
    let a = v.as_array().ok_or(DecodeError("reaction"))?;
    if a.len() != 3 && a.len() != 4 {
        return Err(DecodeError("a reaction has 3 or 4 elements"));
    }
    let reactors = match a.get(3) {
        Some(list) => list
            .as_array()
            .ok_or(DecodeError("reactors"))?
            .iter()
            .map(|u| Ok(UserId(bin16(u)?)))
            .collect::<Result<_, DecodeError>>()?,
        None => Vec::new(),
    };
    Ok(Reaction {
        emoji: text(&a[0])?,
        count: u32::try_from(u53(&a[1])?).unwrap_or(u32::MAX),
        mine: flag(&a[2])?,
        reactors,
    })
}

/// `[index, size, mime, w|null, h|null, has_thumb, name, removed]`, the last 0 for a file that is there, 1 for one a
/// moderator removed and 2 for one whose removal this device could not check.
fn attachment_info(v: &Value) -> Result<Attachment, DecodeError> {
    let a = arr(v, 8)?;
    Ok(Attachment {
        index: u32::try_from(u53(&a[0])?).unwrap_or(u32::MAX),
        size: u53(&a[1])?,
        mime: text(&a[2])?,
        name: text(&a[6])?,
        state: FileState::removed(u53(&a[7])?).ok_or(DecodeError("how a file was removed"))?,
    })
}

/// `[url, title, description, image b|null]`, as the envelope carries it (the core held it to the envelope's limits).
fn link_preview(v: &Value) -> Result<LinkPreview, DecodeError> {
    let a = arr(v, 4)?;
    Ok(LinkPreview {
        url: text(&a[0])?,
        title: text(&a[1])?,
        description: text(&a[2])?,
        image: opt(&a[3], bytes)?,
    })
}

pub(crate) fn decode_timeline(raw: &[u8]) -> Result<Vec<TimelineRow>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = row.as_array().ok_or(DecodeError("timeline row"))?;
            // 19 since web3.7 (thread summary), 21 since ruling R56 (provenance, sharer), 22 since wire 10
            // (previews); 18 before.
            if !matches!(a.len(), 18 | 19 | 21 | 22) {
                return Err(DecodeError("a timeline row has 18, 19, 21 or 22 elements"));
            }
            let provenance = match a.get(19).map(u53).transpose()? {
                None | Some(0) => Provenance::Live,
                Some(1) => Provenance::Archive,
                Some(2) => Provenance::Shared {
                    by: opt(&a[20], bin16)?.map(UserId),
                },
                Some(_) => return Err(DecodeError("timeline provenance")),
            };
            if a.len() >= 21
                && !matches!(provenance, Provenance::Shared { .. })
                && opt(&a[20], bin16)?.is_some()
            {
                return Err(DecodeError("a sharer on a row nobody shared"));
            }
            let status = u53(&a[3])?;
            if status > 2 {
                return Err(DecodeError("timeline status"));
            }
            Ok(TimelineRow {
                seq: uint(&a[0])?,
                recv_ts: uint(&a[2])?,
                status: status as u8,
                reason: text(&a[4])?,
                sender_user: opt(&a[5], bin16)?,
                sender_device: bin16(&a[6])?,
                sender_kind: opt(&a[7], u53)?,
                msg_id: opt(&a[9], bin16)?,
                kind: opt(&a[10], u53)?,
                body: text(&a[11])?,
                edited_seq: uint(&a[12])?,
                reply: opt(&a[13], reply)?,
                reactions: list(&a[14], reaction)?,
                pinned: flag(&a[15])?,
                attachments: list(&a[16], attachment_info)?,
                mention: flag(&a[17])?,
                provenance,
                previews: match a.get(21) {
                    Some(v) => list(v, link_preview)?,
                    None => Vec::new(),
                },
            })
        })
        .collect()
}

pub(crate) fn decode_outbox(raw: &[u8]) -> Result<Vec<OutboxRow>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 8)?;
            let state = u53(&a[1])?;
            let kind = u53(&a[5])?;
            // Types 7 and 8 (a history envelope, a DM's opt-in) and 9 (a DM's own picture record, wire 9) are queued
            // like any other row; `build_timeline` makes a bubble of type 0 only.
            if state > 2 || kind > 9 {
                return Err(DecodeError("outbox state or type"));
            }
            Ok(OutboxRow {
                msg_id: bin16(&a[0])?,
                state: state as u8,
                error: text(&a[2])?,
                created: uint(&a[3])?,
                body: text(&a[4])?,
                kind: kind as u8,
                reply_to: opt(&a[6], bin16)?,
                blobs: list(&a[7], |v| bin32(&arr(v, 4)?[0]))?,
                attachments: list(&a[7], |v| {
                    let b = arr(v, 4)?;
                    Ok(Attachment {
                        index: 0,
                        size: u53(&b[1])?,
                        mime: text(&b[2])?,
                        name: text(&b[3])?,
                        state: FileState::Present,
                    })
                })?
                .into_iter()
                .enumerate()
                .map(|(i, mut a)| {
                    a.index = i as u32;
                    a
                })
                .collect(),
            })
        })
        .collect()
}

fn list<T>(v: &Value, f: impl Fn(&Value) -> Result<T, DecodeError>) -> Result<Vec<T>, DecodeError> {
    v.as_array()
        .ok_or(DecodeError("a list"))?
        .iter()
        .map(f)
        .collect()
}

/// A change still in the outbox, with the message it aims at.
pub(crate) type AimedFold = (MessageId, PendingAction);

/// The edits, deletes, reactions and pins of `outbox`, in queue order.
pub(crate) fn pending_folds(outbox: &[OutboxRow]) -> Vec<AimedFold> {
    let folds = outbox.iter().filter(|r| r.kind != 0);
    folds
        .filter_map(|row| {
            let failed = row.state == 2;
            let action = PendingAction {
                msg_id: MessageId(row.msg_id),
                kind: row.kind,
                failed,
                reason: if failed {
                    row.error.clone()
                } else {
                    String::new()
                },
            };
            Some((MessageId(row.reply_to?), action))
        })
        .collect()
}

/// derive.ts: each fold shows on the item it aims at, in queue order; what an item showed before is dropped.
pub(crate) fn aim_folds(items: &mut [TimelineItem], folds: &[AimedFold]) {
    for item in items.iter_mut() {
        item.actions.clear();
    }
    for (target, action) in folds {
        if let Some(item) = items.iter_mut().find(|i| i.msg_id == Some(*target)) {
            item.actions.push(action.clone());
        }
    }
}

/// derive.ts `buildTimeline`: the channel's log. A pending thread reply is not a row of the channel (controller.ts
/// `threadSends`; Task 11), so it is left out; the thread's pane shows it ([`build_rows`]).
pub(crate) fn build_timeline(
    channel_id: ChannelId,
    group: ChannelGroupState,
    rows: &[TimelineRow],
    outbox: &[OutboxRow],
    own_user: [u8; 16],
    own_device: [u8; 16],
    limit: u32,
) -> Timeline {
    let mut timeline = build_rows(channel_id, group, rows, outbox, own_user, own_device, limit);
    let thread_send = |id: MessageId| crate::features::threads::is_thread_send(&id.0);
    timeline
        .items
        .retain(|i| i.seq.is_some() || !i.msg_id.is_some_and(thread_send));
    timeline
}

/// The key of the stored message `seq` of `channel`: what the app keeps of a message (an open menu or editor, a revealed
/// spoiler) it finds by the key alone, so no two conversations share one.
pub fn stored_key(channel: ChannelId, seq: u64) -> String {
    format!("s{}-{seq}", channel.hex())
}

/// The items of `rows` (the log's, or a thread's) and of the outbox's posts, each with the changes that wait for it.
pub(crate) fn build_rows(
    channel_id: ChannelId,
    group: ChannelGroupState,
    rows: &[TimelineRow],
    outbox: &[OutboxRow],
    own_user: [u8; 16],
    own_device: [u8; 16],
    limit: u32,
) -> Timeline {
    let mut items = Vec::with_capacity(rows.len() + outbox.len());
    let mut stored = HashSet::new();
    for row in rows {
        if let Some(id) = row.msg_id {
            stored.insert(id);
        }
        // The core answers displayable rows only; a stored fold row is still never an item (defensive).
        if row.kind.is_some_and(|k| k != 0) {
            continue;
        }
        let own = row.sender_device == own_device;
        items.push(TimelineItem {
            key: match row.msg_id {
                Some(id) if own => format!("o{}", hex(&id)),
                _ => stored_key(channel_id, row.seq),
            },
            state: match row.status {
                0 => TimelineItemState::Ok,
                1 => TimelineItemState::CannotRead,
                _ => TimelineItemState::Deleted,
            },
            reason: if row.status == 0 {
                String::new()
            } else {
                row.reason.clone()
            },
            sender_user: row.sender_user.map(UserId),
            sender_device: Some(DeviceId(row.sender_device)),
            own,
            bot: row.sender_kind == Some(1),
            ts: row.recv_ts,
            body: if row.status == 0 {
                row.body.clone()
            } else {
                String::new()
            },
            msg_id: row.msg_id.map(MessageId),
            seq: Some(row.seq),
            edited: row.edited_seq > 0,
            reply: row.reply.clone(),
            reactions: row.reactions.clone(),
            pinned: row.pinned,
            attachments: row.attachments.clone(),
            mention: row.mention,
            actions: Vec::new(),
            provenance: row.provenance,
            previews: row.previews.clone(),
        });
    }
    for row in outbox {
        // An edit, delete, reaction or pin is never an item of its own.
        if row.kind != 0 || stored.contains(&row.msg_id) {
            continue;
        }
        let failed = row.state == 2;
        items.push(TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("o{}", hex(&row.msg_id)),
            state: if failed {
                TimelineItemState::Failed
            } else {
                TimelineItemState::Pending
            },
            reason: if failed {
                row.error.clone()
            } else {
                String::new()
            },
            sender_user: Some(UserId(own_user)),
            sender_device: Some(DeviceId(own_device)),
            own: true,
            bot: false,
            ts: row.created,
            body: row.body.clone(),
            msg_id: Some(MessageId(row.msg_id)),
            seq: None,
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: row.attachments.clone(),
            mention: false,
            actions: Vec::new(),
        });
    }
    aim_folds(&mut items, &pending_folds(outbox));
    Timeline {
        channel_id,
        group,
        items,
        has_earlier: rows.len() >= limit as usize,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(seq: u64, device: u8, msg: Option<u8>, body: &str) -> TimelineRow {
        TimelineRow {
            provenance: Default::default(),
            previews: Vec::new(),
            seq,
            recv_ts: 100 + seq,
            status: 0,
            reason: String::new(),
            sender_user: Some([device; 16]),
            sender_device: [device; 16],
            sender_kind: Some(0),
            msg_id: msg.map(|m| [m; 16]),
            kind: Some(0),
            body: body.into(),
            edited_seq: 0,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
        }
    }

    /// A core timeline row (messages.rs `timeline_row`), `tail` appended after the 18 web3.6 elements.
    fn wire_row(seq: u64, tail: Vec<Value>) -> Value {
        let mut a = vec![
            Value::Uint(seq),
            Value::Uint(1),
            Value::Uint(100 + seq),
            Value::Uint(0),
            Value::Text(String::new()),
            Value::Bytes(vec![2; 16]),
            Value::Bytes(vec![2; 16]),
            Value::Uint(0),
            Value::Uint(1),
            Value::Bytes(vec![seq as u8; 16]),
            Value::Uint(0),
            Value::Text("history".into()),
            Value::Uint(0),
            Value::Null,
            Value::Array(Vec::new()),
            Value::Uint(0),
            Value::Array(Vec::new()),
            Value::Uint(0),
        ];
        a.extend(tail);
        Value::Array(a)
    }

    /// A row whose reactions (the 15th element) are `entries`.
    fn row_with_reactions(entries: Vec<Value>) -> Vec<TimelineRow> {
        let Value::Array(mut a) = wire_row(1, Vec::new()) else {
            unreachable!()
        };
        a[14] = Value::Array(entries);
        decode_timeline(&Value::Array(vec![Value::Array(a)]).encode()).expect("decodes")
    }

    fn entry(emoji: &str, count: u64, mine: u64, reactors: Option<Vec<Value>>) -> Value {
        let mut e = vec![
            Value::Text(emoji.into()),
            Value::Uint(count),
            Value::Uint(mine),
        ];
        if let Some(r) = reactors {
            e.push(Value::Array(r));
        }
        Value::Array(e)
    }

    #[test]
    fn a_reaction_decodes_its_reactors() {
        let who = vec![Value::Bytes(vec![7; 16]), Value::Bytes(vec![8; 16])];
        let rows = row_with_reactions(vec![entry("x", 5, 1, Some(who))]);
        let r = &rows[0].reactions[0];
        assert_eq!((r.count, r.mine), (5, true));
        assert_eq!(r.reactors, vec![UserId([7; 16]), UserId([8; 16])]);
    }

    #[test]
    fn a_three_element_reaction_decodes_with_no_reactors() {
        let rows = row_with_reactions(vec![entry("x", 2, 0, None)]);
        assert!(rows[0].reactions[0].reactors.is_empty());
    }

    /// A row whose one file is the first `length` values of a file's element, its last one `removed`.
    fn row_with_file(length: usize, removed: Value) -> Result<Vec<TimelineRow>, DecodeError> {
        let file = [
            Value::Uint(0),
            Value::Uint(5),
            Value::Text("a/b".into()),
            Value::Null,
            Value::Null,
            Value::Uint(0),
            Value::Text("f".into()),
            removed,
            Value::Uint(0),
        ];
        let Value::Array(mut row) = wire_row(1, Vec::new()) else {
            unreachable!()
        };
        row[16] = Value::Array(vec![Value::Array(file[..length].to_vec())]);
        decode_timeline(&Value::Array(vec![Value::Array(row)]).encode())
    }

    /// A file says whether it was removed. One that does not, or in a word this client does not know, is refused: it is
    /// never taken for one that is there.
    #[test]
    fn a_file_decodes_only_with_its_removal() {
        for (removed, state) in [
            (0, FileState::Present),
            (1, FileState::Removed),
            (2, FileState::RemovalUnchecked),
        ] {
            let rows = row_with_file(8, Value::Uint(removed)).unwrap();
            assert_eq!(rows[0].attachments[0].state, state);
        }
        for length in [6, 7, 9] {
            assert!(row_with_file(length, Value::Uint(0)).is_err(), "{length}");
        }
        for odd in [Value::Uint(3), Value::Null, Value::Text("0".into())] {
            assert!(row_with_file(8, odd).is_err());
        }
    }

    #[test]
    fn a_withheld_file_keeps_nothing_of_itself() {
        for (removed, access, state, mime) in [
            (0, FileAccess::Open, FileState::Present, "a/b"),
            (0, FileAccess::Rereading, FileState::Present, "a/b"),
            (0, FileAccess::Waiting, FileState::Waiting, "a/b"),
            (0, FileAccess::Unchecked, FileState::Unchecked, ""),
            (1, FileAccess::Waiting, FileState::Removed, "a/b"),
            (2, FileAccess::Unchecked, FileState::RemovalUnchecked, "a/b"),
        ] {
            let mut rows = row_with_file(8, Value::Uint(removed)).unwrap();
            withhold_files(&mut rows, access);
            let file = &rows[0].attachments[0];
            assert_eq!((file.state, file.mime.as_str()), (state, mime));
            let kept = removed != 0 || !access.withheld();
            assert_eq!(
                (file.size, file.name.is_empty()),
                (5 * u64::from(kept), !kept)
            );
        }
    }

    #[test]
    fn a_malformed_reactor_list_fails_closed() {
        let short = vec![Value::Bytes(vec![7; 15])];
        for bad in [
            entry("x", 1, 0, Some(short)),
            Value::Array(vec![Value::Text("x".into()), Value::Uint(1)]),
        ] {
            let one = Value::Array(vec![{
                let Value::Array(mut a) = wire_row(1, Vec::new()) else {
                    unreachable!()
                };
                a[14] = Value::Array(vec![bad]);
                Value::Array(a)
            }]);
            assert!(decode_timeline(&one.encode()).is_err());
        }
    }

    #[test]
    fn reaction_debug_prints_only_the_reactor_count() {
        let r = Reaction {
            emoji: "x".into(),
            count: 2,
            mine: false,
            reactors: vec![UserId([0xab; 16]), UserId([0xcd; 16])],
        };
        let shown = format!("{r:?}");
        assert!(shown.contains("reactors: 2"), "{shown}");
        assert!(!shown.contains("ab") && !shown.contains("171"), "{shown}");
        assert!(!shown.contains("cd") && !shown.contains("205"), "{shown}");
    }

    /// Ruling R56: a restored row and a shared row keep their provenance from the core's row to the timeline item; a
    /// live row, and a row from a core before the field, are live.
    #[test]
    fn a_restored_row_keeps_its_provenance_to_the_item() {
        let p = |n: u64, by: Value| vec![Value::Null, Value::Uint(n), by];
        let rows = Value::Array(vec![
            wire_row(1, p(0, Value::Null)),
            wire_row(2, p(1, Value::Null)),
            wire_row(3, p(2, Value::Bytes(vec![7; 16]))),
            wire_row(4, vec![Value::Null]),
            wire_row(5, Vec::new()),
        ]);
        let rows = decode_timeline(&rows.encode()).expect("decodes");
        let t = build_timeline(
            ChannelId([9; 16]),
            ChannelGroupState::Active,
            &rows,
            &[],
            [1; 16],
            [1; 16],
            100,
        );
        let got: Vec<Provenance> = t.items.iter().map(|i| i.provenance).collect();
        assert_eq!(
            got,
            vec![
                Provenance::Live,
                Provenance::Archive,
                Provenance::Shared {
                    by: Some(UserId([7; 16]))
                },
                Provenance::Live,
                Provenance::Live,
            ]
        );
        for bad in [
            p(3, Value::Null),
            p(1, Value::Bytes(vec![7; 16])),
            vec![Value::Null, Value::Uint(1)],
        ] {
            let one = Value::Array(vec![wire_row(1, bad)]);
            assert!(decode_timeline(&one.encode()).is_err(), "fails closed");
        }
    }

    /// Task 26: a shared row names its sharer; the core's gap row (status 1, `E_HISTORY_GAP`, no sender, no msg id, no
    /// type, provenance 2 with no sharer) is one unreadable item that says it is a gap and names nobody.
    #[test]
    fn a_gap_row_is_a_gap_and_a_shared_row_names_its_sharer() {
        let shared = wire_row(
            3,
            vec![Value::Null, Value::Uint(2), Value::Bytes(vec![7; 16])],
        );
        let Value::Array(mut gap) = wire_row(5, vec![Value::Null, Value::Uint(2), Value::Null])
        else {
            unreachable!()
        };
        gap[3] = Value::Uint(1);
        gap[4] = Value::Text(HISTORY_GAP.into());
        gap[5] = Value::Null;
        gap[6] = Value::Bytes(vec![0; 16]);
        gap[9] = Value::Null;
        gap[10] = Value::Null;
        gap[11] = Value::Text(String::new());
        let rows = Value::Array(vec![shared, Value::Array(gap)]);
        let rows = decode_timeline(&rows.encode()).expect("decodes");
        let t = build_timeline(
            ChannelId([9; 16]),
            ChannelGroupState::Active,
            &rows,
            &[],
            [1; 16],
            [1; 16],
            100,
        );
        assert_eq!(t.items.len(), 2);
        assert!(!t.items[0].is_history_gap());
        assert_eq!(t.items[0].shared_by(), Some(UserId([7; 16])));
        assert!(t.items[1].is_history_gap());
        assert_eq!(t.items[1].shared_by(), None);
        assert_eq!(t.items[1].key, stored_key(ChannelId([9; 16]), 5));
        assert!(t.items[1].body.is_empty());
    }

    /// A deleted row says so when this device could not check who removed it; its body is empty either way.
    #[test]
    fn a_removal_that_could_not_be_checked_says_so() {
        let deleted = |seq, reason: &str| {
            let Value::Array(mut row) =
                wire_row(seq, vec![Value::Null, Value::Uint(0), Value::Null])
            else {
                unreachable!()
            };
            row[3] = Value::Uint(2);
            row[4] = Value::Text(reason.into());
            row[11] = Value::Text(String::new());
            Value::Array(row)
        };
        let rows = Value::Array(vec![
            deleted(3, ""),
            deleted(5, REMOVAL_UNVERIFIED),
            deleted(7, REMOVED_BY_MODERATOR),
        ]);
        let rows = decode_timeline(&rows.encode()).expect("decodes");
        let (at, group) = (ChannelId([9; 16]), ChannelGroupState::Active);
        let t = build_timeline(at, group, &rows, &[], [1; 16], [1; 16], 100);
        let of = |n: usize| {
            let i: &TimelineItem = &t.items[n];
            (i.gone(), i.is_unverified_removal(), i.body.is_empty())
        };
        assert_eq!(of(0), (Some(Gone::ByAuthor), false, true));
        assert_eq!(of(1), (Some(Gone::Unverified), true, true));
        assert_eq!(of(2), (Some(Gone::ByModerator), false, true));
    }

    fn queued(msg: u8, body: &str) -> OutboxRow {
        OutboxRow {
            msg_id: [msg; 16],
            state: 0,
            error: String::new(),
            created: 50,
            body: body.into(),
            kind: 0,
            reply_to: None,
            attachments: Vec::new(),
            blobs: Vec::new(),
        }
    }

    /// R21: a stored row, an outbox row, the timeline built from them (its items, their reply excerpts, attachment
    /// names and reaction emoji), a pinned item, and the whole `AppState` holding them, a reply target, a search, a tray
    /// file, a poll and a reminder never print a decrypted text in Debug output.
    #[test]
    fn decrypted_texts_stay_out_of_debug() {
        const SECRET: &str = "zebra-body-7";
        let ch = ChannelId([9; 16]);
        let mut row = stored(1, 1, Some(5), &format!("{SECRET} stored"));
        row.reply = Some(ReplyRef {
            msg_id: MessageId([4; 16]),
            state: Quoted::Shown,
            sender_user: None,
            excerpt: format!("{SECRET} excerpt"),
            seq: Some(1),
        });
        row.attachments = vec![Attachment {
            index: 0,
            size: 3,
            mime: "image/png".into(),
            name: format!("{SECRET}.png"),
            state: FileState::Present,
        }];
        let out = queued(7, &format!("{SECRET} outbox"));
        let t = build_timeline(
            ch,
            ChannelGroupState::Active,
            std::slice::from_ref(&row),
            std::slice::from_ref(&out),
            [1; 16],
            [1; 16],
            100,
        );
        assert!(
            t.items.iter().any(|i| i.body.contains(SECRET)),
            "the body is held"
        );
        let mut t = t;
        t.items[0].reactions.push(Reaction {
            emoji: format!("{SECRET}-emoji"),
            count: 1,
            mine: true,
            reactors: Vec::new(),
        });
        let pin = PinnedItem {
            msg_id: MessageId([5; 16]),
            seq: 1,
            sender_user: None,
            excerpt: format!("{SECRET} pinned"),
            pinned_by: UserId([1; 16]),
            pinned_seq: 2,
            ts: 3,
            thread_root: None,
        };
        let mut state = crate::state::AppState::default();
        state.timelines.insert(ch, t.clone());
        state.messages.pins.insert(ch, vec![pin.clone()]);
        state.threads.replying = Some(crate::state::threads::ReplyTarget {
            channel: ch,
            msg_id: MessageId([5; 16]),
            sender: None,
            excerpt: format!("{SECRET} replying"),
        });
        state.search = crate::state::search::SearchState {
            request: 1,
            query: SECRET.into(),
            scope: Some(ch),
            hits: vec![crate::state::search::SearchHit {
                channel: ch,
                community: None,
                seq: 1,
                snippet: format!("{SECRET} snippet"),
                author: None,
                ts: None,
                thread_root: None,
            }],
            loading: false,
            going_on: false,
            failed: false,
        };
        state.attachments.trays.insert(
            ch,
            vec![crate::state::attachments::TrayItem {
                id: "t1".into(),
                name: format!("{SECRET}.txt"),
                size: 1,
                mime: "text/plain".into(),
                image: false,
                phase: crate::state::attachments::TrayPhase::Ready,
                reason: String::new(),
                cleaning: None,
            }],
        );
        state.bot.polls.insert(
            MessageId([5; 16]),
            crate::state::bot::PollView {
                id: [1; 16],
                channel: ch,
                thread: None,
                creator: UserId([1; 16]),
                question: format!("{SECRET} question"),
                answers: vec![format!("{SECRET} answer")],
                multi: false,
                created_at: 0,
                due_at: 0,
                closed: false,
                counts: vec![0],
                my_choices: None,
                revision: 1,
                previews: vec![Vec::new()],
                distinct: 0,
                capped: false,
            },
        );
        state.bot.reminders.insert(
            crate::state::CommunityId([2; 16]),
            vec![crate::state::bot::ReminderView {
                id: [2; 16],
                text: format!("{SECRET} reminder"),
                due: 0,
                timezone: "UTC".into(),
                source_channel: None,
                source_thread: None,
                state: crate::state::bot::ReminderStatus::Scheduled,
                revision: 1,
            }],
        );
        state.bot.private_results.insert(
            crate::state::bot::Conversation {
                channel: ch,
                thread: None,
            },
            vec![crate::state::bot::PrivateResult {
                id: 1,
                at: 0,
                status: crate::state::bot::ResultStatus::Success,
                text: format!("{SECRET} private"),
                provider: crate::state::bot::ResultProvider::Bot,
                hold: false,
                settled_at: None,
            }],
        );
        for shown in [
            format!("{row:?}"),
            format!("{out:?}"),
            format!("{t:#?}"),
            format!("{pin:?}"),
            format!("{state:?}"),
            format!("{state:#?}"),
        ] {
            assert!(
                !shown.contains("zebra"),
                "a decrypted text: {} bytes",
                shown.len()
            );
        }
        // The tests' way to look for a plaintext in the state (`testing::decrypted_texts`) still finds each one.
        let texts = crate::testing::decrypted_texts(&state);
        for kind in [
            "stored", "excerpt", ".png", "outbox", "pinned", "replying", "snippet", ".txt",
            "question", "answer", "reminder", "private",
        ] {
            assert!(
                texts.iter().any(|t| t.contains(SECRET) && t.contains(kind)),
                "{kind} is read"
            );
        }
    }

    /// derive.ts: an edit, delete, reaction or pin in the outbox is no item of its own; it shows on the message it aims
    /// at, pending or failed with its code, in queue order; one aimed at nothing held is dropped.
    #[test]
    fn a_fold_shows_on_its_target() {
        let ch = ChannelId([9; 16]);
        let me = [1; 16];
        let fold = |msg: u8, kind: u8, target: u8, state: u8| OutboxRow {
            kind,
            reply_to: Some([target; 16]),
            state,
            error: if state == 2 {
                "E_FORBIDDEN".into()
            } else {
                String::new()
            },
            ..queued(msg, "")
        };
        let t = build_timeline(
            ch,
            ChannelGroupState::Active,
            &[stored(1, 1, Some(5), "hi")],
            &[fold(7, 1, 5, 0), fold(8, 5, 5, 2), fold(9, 1, 6, 0)],
            me,
            me,
            100,
        );
        assert_eq!(t.bodies(), ["hi"]);
        let actions = &t.items[0].actions;
        assert_eq!(actions.len(), 2);
        assert_eq!(
            (actions[0].msg_id, actions[0].kind, actions[0].failed),
            (MessageId([7; 16]), 1, false)
        );
        assert_eq!(
            (
                actions[1].kind,
                actions[1].failed,
                actions[1].reason.as_str()
            ),
            (5, true, "E_FORBIDDEN")
        );
    }

    /// Part C wave 4: a queued history envelope (type 7) or DM opt-in (type 8), pending or failed, is never a bubble and
    /// never a pending action on a message: the core's `outbox()` still lists it, as the sender drains through it.
    #[test]
    fn a_queued_history_row_is_never_a_bubble() {
        let ch = ChannelId([9; 16]);
        let me = [1; 16];
        let row = |msg: u8, kind: u8, body: &str, state: u8| OutboxRow {
            kind,
            state,
            ..queued(msg, body)
        };
        let t = build_timeline(
            ch,
            ChannelGroupState::Active,
            &[stored(1, 1, Some(5), "hi")],
            &[
                row(7, 7, "v1 history", 0),
                row(8, 8, "on", 0),
                row(9, 8, "off", 2),
                queued(10, "mine"),
            ],
            me,
            me,
            100,
        );
        assert_eq!(t.bodies(), ["hi", "mine"]);
        assert!(t.items.iter().all(|i| i.actions.is_empty()));
    }

    /// Part C wave 4 (Task 28): the core's outbox (`[msg_id, state, error, created, body, type, reply_to, parts]`)
    /// holds a queued type 7 or 8 beside the texts. It still decodes, so the timeline still follows the texts queued
    /// after it, and only the texts become bubbles; a type above 8 is still refused.
    #[test]
    fn an_outbox_holding_history_rows_decodes_and_shows_only_the_texts() {
        let row = |msg: u8, kind: u64, body: &str| {
            Value::Array(vec![
                Value::Bytes(vec![msg; 16]),
                Value::Uint(0),
                Value::Text(String::new()),
                Value::Uint(100),
                Value::Text(body.into()),
                Value::Uint(kind),
                Value::Null,
                Value::Array(Vec::new()),
            ])
        };
        let raw = Value::Array(vec![
            row(7, 7, "v1"),
            row(8, 8, "on"),
            row(5, 9, "record"),
            row(9, 0, "after"),
        ])
        .encode();
        let outbox = decode_outbox(&raw).expect("an outbox with history rows decodes");
        assert_eq!(
            outbox.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [7, 8, 9, 0]
        );
        let me = [1; 16];
        let t = build_timeline(
            ChannelId([9; 16]),
            ChannelGroupState::Active,
            &[],
            &outbox,
            me,
            me,
            100,
        );
        assert_eq!(t.bodies(), ["after"]);
        assert!(decode_outbox(&Value::Array(vec![row(1, 10, "x")]).encode()).is_err());
    }

    /// A message from another of the viewer's devices is theirs, and is not this device's: its key stays the store's.
    #[test]
    fn a_message_from_the_viewers_other_device_is_mine_and_not_own() {
        let (me, phone, desktop) = ([1; 16], [2; 16], [3; 16]);
        let mut from_phone = stored(1, 2, Some(5), "from my phone");
        from_phone.sender_user = Some(me);
        assert_eq!(from_phone.sender_device, phone);
        let mut nobody = stored(3, 5, Some(8), "unknown sender");
        nobody.sender_user = None;
        let t = build_timeline(
            ChannelId([9; 16]),
            ChannelGroupState::Active,
            &[from_phone, stored(2, 4, Some(6), "someone else's"), nobody],
            &[queued(7, "from this device")],
            me,
            desktop,
            100,
        );
        let viewer = Some(UserId(me));
        let facts: Vec<_> = t.items.iter().map(|i| (i.own, i.mine(viewer))).collect();
        assert_eq!(
            facts,
            [(false, true), (false, false), (false, false), (true, true)]
        );
        assert_eq!(t.items[0].key, stored_key(ChannelId([9; 16]), 1));
        // Nobody signed in: an unknown sender is not them.
        assert!(!t.items[2].mine(None));
    }

    #[test]
    fn a_confirmed_send_keeps_its_key_and_is_not_shown_twice() {
        let ch = ChannelId([9; 16]);
        let me = [1; 16];
        let pending = build_timeline(
            ch,
            ChannelGroupState::Active,
            &[stored(1, 2, Some(5), "hi")],
            &[queued(7, "mine")],
            me,
            me,
            100,
        );
        assert_eq!(pending.bodies(), ["hi", "mine"]);
        assert_eq!(pending.items[1].key, format!("o{}", hex(&[7; 16])));
        assert_eq!(pending.items[1].state, TimelineItemState::Pending);
        // Stored now, and the outbox still lists it (the confirm and the read raced): one item, same key.
        let both = build_timeline(
            ch,
            ChannelGroupState::Active,
            &[stored(1, 2, Some(5), "hi"), stored(2, 1, Some(7), "mine")],
            &[queued(7, "mine")],
            me,
            me,
            100,
        );
        assert_eq!(both.bodies(), ["hi", "mine"]);
        assert_eq!(both.items[1].key, pending.items[1].key);
        assert_eq!(both.items[1].seq, Some(2));
        assert_eq!(both.items[0].key, stored_key(ch, 1));
    }
}

/// Someone else typing in a channel (`TypingState`): the row lives until `expires_at_ms` (unix ms, this machine's clock).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Typer {
    pub user: UserId,
    pub name: String,
    pub expires_at_ms: u64,
}

/// A pinned message (`PinnedItem`): what the pins dialog lists.
#[derive(Clone, PartialEq, Eq)]
pub struct PinnedItem {
    pub msg_id: MessageId,
    pub seq: u64,
    pub sender_user: Option<UserId>,
    pub excerpt: String,
    pub pinned_by: UserId,
    pub pinned_seq: u64,
    pub ts: u64,
    pub thread_root: Option<MessageId>,
}

/// Task 9's slice of [`super::AppState`]: typing (received and sent), the pins lists and the timelines that cannot be
/// shown (Task 2). [`Default`] is the empty slice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessagesState {
    /// `typing:<channel>`: the others typing there now, oldest first.
    pub typing: HashMap<ChannelId, Vec<Typer>>,
    /// `pins:<channel>`: the pinned messages of a channel whose pins were loaded; it keeps its last value when closed.
    pub pins: HashMap<ChannelId, Vec<PinnedItem>>,
    /// The channels this device has signalled typing in, with the time of the last signal (unix ms): the 3 s throttle of
    /// gateway.ts `sendTyping`.
    pub typing_sent: HashMap<ChannelId, u64>,
    /// The channels whose typing rows have a sweep running (one per channel, however many frames arrive).
    pub typing_sweeping: HashSet<ChannelId>,
    /// Task 2 (removal recovery): the channels whose timeline cannot be shown because their removal feed cannot be
    /// read, with why (channel.ts `openChannelFlow` rejects the open with the same error). The timeline itself is
    /// absent: what the store holds is never shown while a removal may be missing from it.
    pub unavailable: HashMap<ChannelId, TimelineUnavailable>,
    /// The conversations this device waits to be let back into: it reads nothing new there and sends nothing until
    /// another member's device has committed.
    pub waiting: HashSet<ChannelId>,
    /// The messages this device sends that no outbox holds yet, in the order they were sent
    /// ([`crate::features::sending`]).
    pub sending: Vec<Sending>,
    /// The messages that this app removed as a moderator and that left a file on the host, until the person was told
    /// ([`crate::features::moderation::Moderation::told_of_files`]).
    pub files_kept: Vec<KeptFiles>,
    /// What became of the reasons of this app's removals, newest last: a removal is answered before its reason is, when the
    /// Bot's catalog is slow. Bounded.
    pub reasons: Vec<ReasonEnd>,
}

/// What became of the reason of a removal of this app's, by the id of its proof.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReasonEnd {
    pub proof: [u8; 16],
    pub evidence: Evidence,
}

/// The verdict only.
impl std::fmt::Debug for ReasonEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReasonEnd")
            .field("evidence", &self.evidence)
            .finish_non_exhaustive()
    }
}

/// A removed message whose files did not all go, and why.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct KeptFiles {
    pub channel: ChannelId,
    pub seq: u64,
    /// Another message of the same person still shows one. It goes when that message is gone too.
    pub shown_elsewhere: bool,
    /// Somebody else uploaded one. It stays.
    pub anothers: bool,
}

/// The reasons only.
impl std::fmt::Debug for KeptFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeptFiles")
            .field("shown_elsewhere", &self.shown_elsewhere)
            .field("anothers", &self.anothers)
            .finish_non_exhaustive()
    }
}

/// A message on its way to the outbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sending {
    pub(crate) id: u64,
    pub channel: ChannelId,
    /// Its row: pending, and with no message id yet.
    pub item: TimelineItem,
}

/// Why a channel's timeline cannot be shown (Task 2). Never carries message content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimelineUnavailable {
    /// The instance refused the removal feed (its status and code: 403 `E_FORBIDDEN`, 404 `E_NOT_FOUND` after the
    /// resync a lost leaf gets, ...).
    FeedRefused { status: u16, code: String },
    /// The feed does not hold together (`E_REMOVAL_FEED`: a revision gap, a proof that does not decode, a bad page), or
    /// this device could not take it in (the core's code).
    FeedInvalid { code: String },
}

impl TimelineUnavailable {
    /// The refusal's code, as an open or a send of the channel answers it.
    pub fn code(&self) -> &str {
        match self {
            Self::FeedRefused { code, .. } | Self::FeedInvalid { code } => code,
        }
    }
}

/// `pins` rows: `[target_seq, msg_id, pinned_seq, by_user, author|null, excerpt, target_ts, thread_root?]`.
pub(crate) fn decode_pins(raw: &[u8]) -> Result<Vec<PinnedItem>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = row.as_array().ok_or(DecodeError("pin row"))?;
            if a.len() != 7 && a.len() != 8 {
                return Err(DecodeError("a pin row has 7 or 8 elements"));
            }
            Ok(PinnedItem {
                seq: uint(&a[0])?,
                msg_id: MessageId(bin16(&a[1])?),
                pinned_seq: uint(&a[2])?,
                pinned_by: UserId(bin16(&a[3])?),
                sender_user: opt(&a[4], bin16)?.map(UserId),
                excerpt: text(&a[5])?,
                ts: uint(&a[6])?,
                thread_root: match a.get(7) {
                    Some(v) => opt(v, bin16)?.map(MessageId),
                    None => None,
                },
            })
        })
        .collect()
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    fn row(len: usize) -> Value {
        let mut a = vec![
            Value::Uint(9),
            Value::Bytes(vec![1; 16]),
            Value::Uint(12),
            Value::Bytes(vec![2; 16]),
            Value::Null,
            Value::Text("the plan".into()),
            Value::Uint(1_700_000_000),
        ];
        if len == 8 {
            a.push(Value::Bytes(vec![3; 16]));
        }
        Value::Array(a)
    }

    #[test]
    fn a_pin_row_has_seven_elements_or_eight_with_a_thread_root() {
        let seven = decode_pins(&Value::Array(vec![row(7)]).encode()).expect("seven");
        assert_eq!(seven[0].seq, 9);
        assert_eq!(seven[0].excerpt, "the plan");
        assert_eq!(seven[0].sender_user, None);
        assert_eq!(seven[0].thread_root, None);
        let eight = decode_pins(&Value::Array(vec![row(8)]).encode()).expect("eight");
        assert_eq!(eight[0].thread_root, Some(MessageId([3; 16])));
        assert_eq!(eight[0].pinned_by, UserId([2; 16]));
        assert!(
            decode_pins(&Value::Array(vec![Value::Array(vec![Value::Uint(1)])]).encode()).is_err()
        );
    }
}
