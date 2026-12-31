//! Where a reported message is on this device: whether it is in the conversation, and whether the message still shows
//! there. Everything in a report is the host's words, so what this device has counts as the reported message only when it is the
//! same envelope at the same place (`ClientCore::reported_here`).

use dilla_core::client::{ClientCore, ReportedHere};
use dilla_core::envelope::MAX_ATTACHMENTS;

use super::{Report, Reported};
use crate::client::{Inner, StoredAccess, StoredCheck};
use crate::features::server_admin::AdminError;
use crate::state::messages::FileState;
use crate::state::{ChannelId, MessageId};
use crate::sync::GroupRow;
use crate::sync::api::try_core;
use crate::sync::file_removals::FileGate;

/// The reports of one core call: between two of them the core answers somebody else.
const AT_ONCE: usize = 32;

/// What to look for: the ids a report names and the digest of its message, and no words of it.
#[derive(Clone, Copy)]
pub struct Sought {
    group: [u8; 16],
    seq: u64,
    /// The message itself: of an edit, its original.
    msg: MessageId,
    edit: bool,
    /// Of the envelope that came with the report.
    digest: [u8; 32],
    files: [Option<[u8; 32]>; MAX_ATTACHMENTS],
}

impl Report {
    /// What finds the reported message here; `None` for a report that does not read as a message.
    pub fn sought(&self) -> Option<Sought> {
        let m = self.message.as_ref()?;
        Some(Sought {
            group: self.group.0,
            seq: self.seq,
            msg: m.original(),
            edit: m.edit_of.is_some(),
            digest: m.digest,
            files: std::array::from_fn(|i| m.files.get(i).map(|f| f.file.blob_id)),
        })
    }
}

impl Reported {
    /// The message as its conversation shows it: of an edit, the one it changed.
    pub fn original(&self) -> MessageId {
        self.edit_of.unwrap_or(self.msg)
    }
}

/// How it is with the files of a reported message that shows, by their place in the report. A moderator can remove one of
/// them, and the message stays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldFiles([FileState; MAX_ATTACHMENTS]);

impl HeldFiles {
    pub fn new(states: impl IntoIterator<Item = FileState>) -> Self {
        let mut all = Self::default();
        for (at, state) in all.0.iter_mut().zip(states) {
            *at = state;
        }
        all
    }

    pub fn state(&self, place: usize) -> FileState {
        self.0.get(place).copied().unwrap_or_default()
    }

    /// Whether one of them is removed that was not in `before`.
    pub fn lost_since(&self, before: Self) -> bool {
        let gone = |s| matches!(s, FileState::Removed | FileState::RemovalUnchecked);
        let mut both = self.0.iter().zip(before.0);
        both.any(|(now, then)| gone(*now) && !gone(then))
    }

    fn open(&self) -> bool {
        let open = |s: &FileState| matches!(s, FileState::Waiting | FileState::Unchecked);
        self.0.iter().any(open)
    }
}

/// Where a reported message is on this device, as far as it knows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// This device is not in the conversation, or may not show it.
    NotInConversation,
    Shown {
        channel: ChannelId,
        seq: u64,
        /// The thread it is a reply in.
        thread: Option<MessageId>,
        files: HeldFiles,
    },
    /// It shows there, and reads differently now: its author edited it.
    Edited {
        channel: ChannelId,
        seq: u64,
        thread: Option<MessageId>,
        files: HeldFiles,
    },
    /// What this device has there is not what came with the report.
    Differs { channel: ChannelId },
    /// Its author or a moderator removed it: the words of the row are the same for both.
    Removed { channel: ChannelId },
    /// This device is in the conversation and does not hold the message, and knows of no removal: that says nothing of what
    /// became of it.
    NotHeld { channel: ChannelId },
    /// What was removed there is being read, or this device has yet to join the conversation. Without a channel it is not known
    /// yet whether the account is in it.
    Waiting { channel: Option<ChannelId> },
    /// What was removed there could not be read.
    Unchecked { channel: Option<ChannelId> },
}

impl Held {
    /// The answer to keep when this one follows `before`. A message that was removed stays so until it is seen to show
    /// again: not knowing is no such answer. While the removals are read, an earlier answer stands; but one that waits is in
    /// the conversation, or may be, so "not in it" does not.
    pub fn after(self, before: Option<Self>) -> Self {
        match (before, self) {
            (_, Self::Shown { .. } | Self::Edited { .. }) | (None, _) => self,
            (Some(removed @ Self::Removed { .. }), _) => removed,
            (Some(before), Self::Waiting { .. }) if before != Self::NotInConversation => before,
            _ => self,
        }
    }

    /// It is not known whether the message, or a file of it, was removed; it may be soon.
    pub fn open(self) -> bool {
        match self {
            Self::Waiting { .. } | Self::Unchecked { .. } => true,
            Self::Shown { files, .. } | Self::Edited { files, .. } => files.open(),
            _ => false,
        }
    }

    /// How it is with the files of a message that shows.
    pub fn files(self) -> Option<HeldFiles> {
        match self {
            Self::Shown { files, .. } | Self::Edited { files, .. } => Some(files),
            _ => None,
        }
    }
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotInConversation => "NotInConversation",
            Self::Shown { .. } => "Shown",
            Self::Edited { .. } => "Edited",
            Self::Differs { .. } => "Differs",
            Self::Removed { .. } => "Removed",
            Self::NotHeld { .. } => "NotHeld",
            Self::Waiting { .. } => "Waiting",
            Self::Unchecked { .. } => "Unchecked",
        })
    }
}

/// The files of `s`, which shows at `seq`.
fn files_of(c: &ClientCore, gate: &FileGate, row: &GroupRow, s: &Sought, seq: u64) -> HeldFiles {
    let ids: Vec<_> = s.files.iter().map_while(|f| *f).collect();
    if ids.is_empty() {
        return HeldFiles::default();
    }
    let doubt = FileState::withheld(gate.access(row));
    let marks = c.file_states(&s.group, seq, &ids);
    HeldFiles::new((0..ids.len()).map(|i| {
        let mark = marks.as_ref().ok().and_then(|m| m.get(i));
        match mark.and_then(|how| FileState::removed(u64::from(*how))) {
            Some(FileState::Present) => doubt.unwrap_or_default(),
            Some(removed) => removed,
            None => FileState::Unchecked,
        }
    }))
}

/// The conversation of `s` as this device has it; the outer `None` when that cannot be read.
fn group_of(c: &ClientCore, s: &Sought) -> Option<Option<GroupRow>> {
    GroupRow::decode_one(&c.group_row(&s.group).ok()?).ok()
}

pub(super) fn held(
    c: &ClientCore,
    (check, gate): &(StoredCheck, FileGate),
    row: Option<Option<GroupRow>>,
    s: &Sought,
) -> Held {
    // Not to have joined yet is not to be outside.
    let outside = || match check.may_join(&s.group) {
        Some(channel) => Held::Waiting { channel },
        None => Held::NotInConversation,
    };
    let Some(row) = row else {
        return Held::Unchecked { channel: None };
    };
    let Some(group) = row.filter(|g| g.kind == 0) else {
        return outside();
    };
    let channel = ChannelId(group.target_id);
    match check.access(&group) {
        StoredAccess::Read => {}
        // What was removed while this device was away is not known yet.
        StoredAccess::Wait => {
            return Held::Waiting {
                channel: Some(channel),
            };
        }
        StoredAccess::Held if check.unread(&group) => {
            return Held::Unchecked {
                channel: Some(channel),
            };
        }
        StoredAccess::Held => return outside(),
    }
    match c.reported_here(&s.group, s.seq, &s.msg.0, s.edit, &s.digest) {
        Ok(ReportedHere::Same {
            seq,
            thread,
            edited,
        }) => {
            let (thread, files) = (thread.map(MessageId), files_of(c, gate, &group, s, seq));
            if edited {
                Held::Edited {
                    channel,
                    seq,
                    thread,
                    files,
                }
            } else {
                Held::Shown {
                    channel,
                    seq,
                    thread,
                    files,
                }
            }
        }
        Ok(ReportedHere::Removed) => Held::Removed { channel },
        Ok(ReportedHere::Differs) => Held::Differs { channel },
        Ok(ReportedHere::Absent) => Held::NotHeld { channel },
        Err(_) => Held::Unchecked {
            channel: Some(channel),
        },
    }
}

/// Where each of `sought` is, in the same order.
pub(super) async fn look(inner: &Inner, sought: Vec<Sought>) -> Result<Vec<Held>, AdminError> {
    let mut out = Vec::with_capacity(sought.len());
    for some in sought.chunks(AT_ONCE) {
        let some = some.to_vec();
        let checks = (inner.stored_check(), inner.engine().files().clone());
        out.extend(
            try_core(inner.engine().core(), move |c| {
                some.iter()
                    .map(|s| held(c, &checks, group_of(c, s), s))
                    .collect::<Vec<_>>()
            })
            .await
            .map_err(|_| AdminError::local("E_STOPPED"))?,
        );
    }
    Ok(out)
}
