//! `badges` (types.ts `BadgeState`, badges.ts `buildBadges`): the core's activity rows (unread and mention counts per
//! group, kept by the core at apply and by `mark_read`) summed per channel.

use std::collections::HashMap;

use crate::sync::value::{DecodeError, Rows, arr, bin16, u53, uint};

use super::{ChannelId, CommunityId, GroupId, MessageId, UserId};

/// `BadgeState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BadgeState {
    pub unread: u32,
    pub mentions: u32,
}

/// Where a "new messages" divider sits: a channel's top level (`thread` `None`) or one of its threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DividerKey {
    pub channel: ChannelId,
    pub thread: Option<MessageId>,
}

/// Why a message is in the inbox.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MentionWhy {
    /// It names this account, or a role it has.
    #[default]
    Named,
    /// It replies to a message of this account.
    Reply,
    /// It is for everyone (`@everyone`, `@here`).
    Everyone,
    /// It did when it came; what made it so is not there any more (an edit, a role).
    Unknown,
}

/// What a message that is no text holds, and how many of it. Pictures and other files together are files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MentionHolds {
    Pictures(u64),
    Gifs(u64),
    Files(u64),
    /// A poll of the Bot.
    Poll,
}

/// One mention of this account in the inbox: its place, who wrote it and a one-line excerpt.
#[derive(Clone, PartialEq, Eq)]
pub struct MentionRow {
    pub channel: ChannelId,
    /// `None` for a DM.
    pub community: Option<CommunityId>,
    pub seq: u64,
    pub msg_id: MessageId,
    /// The root of the thread the mention is in, `None` at the channel's top level.
    pub thread_root: Option<MessageId>,
    pub sender: UserId,
    pub ts: u64,
    /// Unread against the marker of its own thread or channel.
    pub unread: bool,
    pub why: MentionWhy,
    pub excerpt: String,
    /// Only of a message that is no text: `excerpt` is empty then.
    pub holds: Option<MentionHolds>,
}

impl std::fmt::Debug for MentionRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MentionRow")
            .field("channel", &self.channel)
            .field("community", &self.community)
            .field("seq", &self.seq)
            .field("msg_id", &self.msg_id)
            .field("thread_root", &self.thread_root)
            .field("sender", &self.sender)
            .field("ts", &self.ts)
            .field("unread", &self.unread)
            .field("why", &self.why)
            .field("excerpt", &super::Redacted(&self.excerpt))
            .field("holds", &self.holds)
            .finish()
    }
}

/// The mentions inbox ([`crate::features::mentions::Mentions`]): rows newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MentionsInbox {
    pub rows: Vec<MentionRow>,
    /// The core holds older mentions than the last row.
    pub more: bool,
    pub loading: bool,
    pub error: Option<String>,
    /// A read finished and shows what the core held then: the inbox was opened (a block change re-reads only then).
    pub loaded: bool,
    /// The core's list changed (a block) while a read was out: the read that finishes is followed by one more.
    pub(crate) reread: bool,
    /// The core's cursor of the last row read, skipped rows included: `(recv_ts, group, seq)`.
    pub(crate) cursor: Option<(u64, [u8; 16], u64)>,
}

/// Every mention badge of every channel and DM summed. A muted channel's mentions count, as `rail_counts` does.
pub fn mention_total(state: &super::AppState) -> u32 {
    state
        .unread
        .values()
        .fold(0u32, |sum, b| sum.saturating_add(b.mentions))
}

/// core-port.ts `ActivityRow`: `[group_id, unread, mentions, last_seq, last_ts, last_read_seq]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ActivityRow {
    pub group_id: [u8; 16],
    pub unread: u32,
    pub mentions: u32,
    pub last_seq: u64,
}

pub(crate) fn decode_activity(raw: &[u8]) -> Result<Vec<ActivityRow>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 6)?;
            Ok(ActivityRow {
                group_id: bin16(&a[0])?,
                unread: u32::try_from(u53(&a[1])?).unwrap_or(u32::MAX),
                mentions: u32::try_from(u53(&a[2])?).unwrap_or(u32::MAX),
                last_seq: uint(&a[3])?,
            })
        })
        .collect()
}

/// badges.ts `buildBadges`: every group bound to a known channel contributes its counts; a group bound to none adds
/// nothing. A channel whose counts are both zero is left out.
pub(crate) fn build_badges(
    activity: &[ActivityRow],
    channel_of: &HashMap<GroupId, ChannelId>,
) -> HashMap<ChannelId, BadgeState> {
    let mut badges: HashMap<ChannelId, BadgeState> = HashMap::new();
    for row in activity {
        let Some(channel) = channel_of.get(&GroupId(row.group_id)) else {
            continue;
        };
        let held = badges.entry(*channel).or_default();
        held.unread = held.unread.saturating_add(row.unread);
        held.mentions = held.mentions.saturating_add(row.mentions);
    }
    badges.retain(|_, b| b.unread > 0 || b.mentions > 0);
    badges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mention_total_sums_servers_and_dms_and_keeps_muted_mentions() {
        let mut state = super::super::AppState::default();
        let badge = |unread, mentions| BadgeState { unread, mentions };
        state.unread.insert(ChannelId([1; 16]), badge(4, 2));
        state.unread.insert(ChannelId([2; 16]), badge(0, 1));
        state.unread.insert(ChannelId([3; 16]), badge(9, 0));
        // A muted channel hides its count, not its mentions: the sum reads the badges, whatever the mutes are.
        state.notify.revision = 7;
        assert_eq!(mention_total(&state), 3);
        assert_eq!(mention_total(&super::super::AppState::default()), 0);
    }

    #[test]
    fn badges_sum_per_channel_and_skip_unbound_groups() {
        let row = |g: u8, unread, mentions| ActivityRow {
            group_id: [g; 16],
            unread,
            mentions,
            last_seq: 9,
        };
        let channel = ChannelId([7; 16]);
        let map = HashMap::from([(GroupId([1; 16]), channel), (GroupId([2; 16]), channel)]);
        let badges = build_badges(&[row(1, 2, 1), row(2, 1, 0), row(3, 5, 5)], &map);
        assert_eq!(
            badges,
            HashMap::from([(
                channel,
                BadgeState {
                    unread: 3,
                    mentions: 1
                }
            )])
        );
        assert!(build_badges(&[row(1, 0, 0)], &map).is_empty());
    }
}

/// The OS permission to show notifications (`PermissionState`, notify-permission.ts). The native client holds the same
/// four states the browser reports: this plan's in-app notifier is always `Granted`; the OS delivery of the next plan
/// reports the real one (macOS asks, Linux and Windows have no gate).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Permission {
    #[default]
    Granted,
    /// Not asked yet: Settings → Notifications asks from the Desktop notifications switch.
    Default,
    Denied,
    Unsupported,
}

/// Task 22's slice of [`super::AppState`]: the OS permission and a revision that moves whenever a notification setting is
/// written. The settings themselves are the instance's preferences (`notify.*`, `Client::prefs()`), which the screens
/// read on every draw; the counts stay in `AppState::unread`. [`Default`] is the in-app notifier's state: granted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotifyState {
    pub permission: Permission,
    /// Bumped by every write through [`crate::features::notify::Notify`], so a watcher of the state redraws.
    pub revision: u64,
}
