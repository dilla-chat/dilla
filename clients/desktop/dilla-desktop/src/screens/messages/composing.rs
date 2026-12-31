//! The composer's rules, apart from its drawing (packages/web `conversation/ComposerArea.tsx` and packages/ui
//! `Composer`): what a send carries, the `</>` fence, the per-channel draft, who may post where, and slow mode's wait.

use dilla_client::features::roles::{perm, viewer_channel_bits};
use dilla_client::state::{AppState, Channel, ChannelId, TimelineItem, TimelineItemState, UserId};

use super::slow;

/// The composer's budget, in UTF-8 bytes of the text as it is sent.
pub const MAX_LEN: usize = 4000;

/// `maxLength / 10`: the counter shows when this much is left.
pub fn counter_visible(remaining: i64) -> bool {
    remaining <= (MAX_LEN / 10) as i64
}

/// The `</>` button's insert: the draft (ending in one line break) and a yaml fence, the caret (in characters) on the
/// empty line inside (`insertCodeFence`).
pub fn insert_code_fence(draft: &str) -> (String, usize) {
    let fence = "```";
    let mut text = if draft.is_empty() {
        String::new()
    } else {
        let mut d = draft.to_owned();
        if !d.ends_with('\n') {
            d.push('\n');
        }
        d
    };
    text.push_str(fence);
    text.push_str("yaml\n\n");
    text.push_str(fence);
    let caret = text.chars().count() - 4;
    (text, caret)
}

/// What a send posts: `//` at the start posts the rest with one leading slash (the prototype's `send()`:
/// `//shrug` posts `/shrug`).
pub fn outgoing(raw: &str) -> String {
    raw.strip_prefix("//")
        .map_or_else(|| raw.to_owned(), |rest| format!("/{rest}"))
}

/// Why the composer cannot send, if it cannot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// The viewer lacks Send Messages in the channel, or the channel is a releases channel: `chperm.cannotSend`.
    CannotSend,
    /// An announcement channel the viewer may not post in: `announce.readOnly`.
    ReadOnly,
    /// The viewer is timed out in the channel's community until this Unix second: `shell.composer.timedOut`.
    TimedOut(u64),
    /// The core's trust gate holds sends in the conversation (a member whose identity changed, a failed leaf, the own
    /// account's): the `strings.rs` key of the reason, [`crate::screens::dms::conversation::composer_block`]'s.
    Trust(&'static str),
    /// A DM with one other person whose account was deleted: nobody would read it.
    Deleted,
}

/// Shell.tsx `timeoutReason`: in a text channel of a community where the viewer's own timeout (the advisory read of
/// `getMemberTimeout`, kept in `people.timeouts`) has not run out at `now_s`, its expiry. The instance enforces it.
pub fn timed_out(state: &AppState, channel: &Channel, now_s: u64) -> Option<u64> {
    if channel.kind != 0 {
        return None;
    }
    dilla_client::features::members::own_timeout(state, channel.community_id, now_s)
}

/// Why the viewer cannot post in `channel` at `now_s`: a timeout first (Shell.tsx: `timeoutReason ?? blockReason`),
/// then the announcement channel's rule ([`may_send`]), then the trust gate ([`Blocked::Trust`]).
pub fn blocked_at(state: &AppState, channel: &Channel, now_s: u64) -> Option<Blocked> {
    timed_out(state, channel, now_s)
        .map(Blocked::TimedOut)
        .or_else(|| may_send(state, channel).err())
        .or_else(|| trust_block(state, channel.id))
}

/// [`blocked_at`] for any conversation the composer is aimed at: a community channel's rules, else (a DM, which has no
/// timeout or announcement rule) the trust gate alone.
pub fn blocked_in(state: &AppState, channel: ChannelId, now_s: u64) -> Option<Blocked> {
    match state.channel(channel) {
        Some(c) => blocked_at(state, c, now_s),
        None => trust_block(state, channel),
    }
}

/// A DM with nobody left to read it, else the trust gate's pause in `channel` (Shell.tsx `blockReason` of the core's send
/// gate): the part of [`blocked_in`] that every way of sending into the conversation shares (the thread's reply composer,
/// the inline editor's save), since the core refuses each of them on the same gate.
pub fn trust_block(state: &AppState, channel: ChannelId) -> Option<Blocked> {
    if nobody_left(state, channel) {
        return Some(Blocked::Deleted);
    }
    crate::screens::dms::conversation::composer_block(state, channel).map(Blocked::Trust)
}

/// Whether `channel` is a DM in which every other account was deleted. An older instance marks none.
fn nobody_left(state: &AppState, channel: ChannelId) -> bool {
    let Some(dm) = state.dms.get(channel) else {
        return false;
    };
    let own = state.account.user_id;
    let mut others = dm.members.iter().filter(|m| Some(**m) != own).peekable();
    others.peek().is_some() && others.all(|m| dm.deleted.contains(m))
}

/// Whether the viewer may post in `channel`, in this order: a releases channel, or resolved channel bits without Send
/// Messages, is [`Blocked::CannotSend`] (bits not yet known allow). Then the announcement rule: a mode 1 channel takes
/// posts only from the roles the server names, and until the roles slice says which, only the owner posts there; every
/// other viewer gets the read-only line. Every other channel is open.
pub fn may_send(state: &AppState, channel: &Channel) -> Result<(), Blocked> {
    // The thread pane's `can_send` rule: a releases channel is the Bot's alone, and the viewer's resolved bits must hold
    // Send Messages. Unknown bits (the roles slice still loading) allow, as the shell does.
    let denied = state.threads.releases_channels.contains(&channel.id)
        || viewer_channel_bits(state, channel.id)
            .is_some_and(|b| b & dilla_client::state::threads::SEND_MESSAGES == 0);
    if denied {
        return Err(Blocked::CannotSend);
    }
    if channel.mode != 1 {
        return Ok(());
    }
    let owner = state
        .communities
        .iter()
        .find(|c| c.id == channel.community_id)
        .map(|c| c.owner);
    if owner.is_some() && owner == state.account.user_id {
        Ok(())
    } else {
        Err(Blocked::ReadOnly)
    }
}

/// The newest post of `viewer`, from any of their devices, that the instance holds (what Up edits): readable, stored, with
/// its id.
pub fn edit_target(items: &[TimelineItem], viewer: Option<UserId>) -> Option<&TimelineItem> {
    items.iter().rev().find(|i| {
        i.mine(viewer) && i.state == TimelineItemState::Ok && i.msg_id.is_some() && i.seq.is_some()
    })
}

/// Slow mode at `now_ms`: when the next post may go (0: now), and whether a post of this device waits for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Slow {
    pub until_ms: u64,
    pub queued: bool,
    /// The time (unix seconds) of the post that is waited after, when it is later than now: the clocks disagree, or the
    /// instance's is not known yet.
    pub ahead: Option<u64>,
}

impl Slow {
    /// While the post is ahead of the clock, each reckoning gives the whole interval from its own moment, so the wait
    /// would stand still. `held`, the post and the earliest end reckoned for it, keeps that one: it is never later than one
    /// interval from now, also when slow mode was shortened or this device's clock was set back.
    pub fn hold(mut self, held: &mut Option<(u64, u64)>) -> Slow {
        if let Some(post) = self.ahead {
            if let Some((_, until)) = held.filter(|(of, _)| *of == post) {
                self.until_ms = self.until_ms.min(until);
            }
            *held = Some((post, self.until_ms));
        }
        self
    }
}

/// The wait on `channel`, from the timeline: the channel's slow-mode seconds after the newest stored post of `viewer`,
/// whichever of their devices sent it (the server counts per person), from that post's own time. A post of this device still
/// pending in the outbox is the queued one.
pub fn slow_state(
    channel: &Channel,
    items: &[TimelineItem],
    viewer: Option<UserId>,
    bypass: bool,
    now_ms: u64,
) -> Slow {
    slow_state_since(channel, items, viewer, bypass, now_ms, 0)
}

/// [`slow_state`] counting only the viewer's posts made at or after `since_s` (unix seconds): the web starts a channel's
/// wait when a post is confirmed in the running session, so a post from an earlier session starts none.
pub fn slow_state_since(
    channel: &Channel,
    items: &[TimelineItem],
    viewer: Option<UserId>,
    bypass: bool,
    now_ms: u64,
    since_s: u64,
) -> Slow {
    let last = items
        .iter()
        .rev()
        .find(|i| {
            i.mine(viewer) && i.state == TimelineItemState::Ok && i.seq.is_some() && i.ts >= since_s
        })
        .map(|i| i.ts);
    let until_ms = slow::wait_until_ms(channel.slowmode, last, bypass, now_ms);
    Slow {
        until_ms,
        queued: until_ms > now_ms
            && items
                .iter()
                .any(|i| i.own && i.state == TimelineItemState::Pending),
        ahead: last.filter(|last| until_ms > now_ms && last * 1000 > now_ms),
    }
}

/// The viewer's wait in `channel` at `now_ms`, for a composer opened at `opened_s`: both, and the answer, are by this
/// device's clock, which the instance's is `ahead_s` seconds ahead of. The messages carry the instance's time, so the
/// wait is reckoned by that. Nobody waits whose resolved channel bits hold `bypass_slowmode` (the owner's and an
/// administrator's hold every bit), as the server lets them send (`internal/api/postpolicy.go`); while the bits are not
/// read yet, the wait shows.
pub fn slow_wait(
    state: &AppState,
    channel: &Channel,
    now_ms: u64,
    opened_s: u64,
    ahead_s: i64,
) -> Slow {
    let items = state
        .timelines
        .get(&channel.id)
        .map(|tl| tl.items.as_slice())
        .unwrap_or_default();
    let viewer = state.account.user_id;
    let bypass = viewer_channel_bits(state, channel.id)
        .is_some_and(|b| b & u64::from(perm::BYPASS_SLOWMODE) != 0);
    let now = now_ms.saturating_add_signed(ahead_s.saturating_mul(1000));
    let since = opened_s.saturating_add_signed(ahead_s);
    let slow = slow_state_since(channel, items, viewer, bypass, now, since);
    Slow {
        until_ms: now_ms + slow.until_ms.saturating_sub(now),
        ..slow
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::{
        ChannelGroupState, Community, CommunityId, DeviceId, MessageId, UserId,
    };

    fn channel(mode: u8, slowmode: u32) -> Channel {
        Channel {
            id: ChannelId([1; 16]),
            community_id: CommunityId([2; 16]),
            kind: 0,
            mode,
            name: "news".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        }
    }

    fn item(own: bool, state: TimelineItemState, ts: u64) -> TimelineItem {
        TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("s{ts}"),
            state,
            reason: String::new(),
            sender_user: Some(UserId([9; 16])),
            sender_device: Some(DeviceId([9; 16])),
            own,
            bot: false,
            ts,
            body: "x".into(),
            msg_id: Some(MessageId([ts as u8; 16])),
            seq: (state != TimelineItemState::Pending).then_some(ts),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        }
    }

    #[test]
    fn the_code_button_appends_a_yaml_fence_with_the_caret_inside() {
        let (text, caret) = insert_code_fence("");
        assert_eq!(text, "```yaml\n\n```");
        assert_eq!(caret, 8, "on the empty line");
        let (text, _) = insert_code_fence("look");
        assert_eq!(text, "look\n```yaml\n\n```");
        let (text, _) = insert_code_fence("look\n");
        assert_eq!(text, "look\n```yaml\n\n```");
        let (text, caret) = insert_code_fence("a");
        assert_eq!(text.chars().nth(caret), Some('\n'));
    }

    #[test]
    fn a_double_slash_posts_one() {
        assert_eq!(outgoing("//shrug"), "/shrug");
        assert_eq!(outgoing("/shrug"), "/shrug");
        assert_eq!(outgoing("a//b"), "a//b");
        assert_eq!(outgoing("//"), "/");
    }

    #[test]
    fn only_the_owner_posts_in_an_announcement_channel_for_now() {
        let mut s = AppState::default();
        s.communities.push(Community {
            id: CommunityId([2; 16]),
            name: "S".into(),
            owner: UserId([7; 16]),
            policy_version: 1,
        });
        s.account.user_id = Some(UserId([8; 16]));
        assert_eq!(may_send(&s, &channel(1, 0)), Err(Blocked::ReadOnly));
        assert_eq!(may_send(&s, &channel(0, 0)), Ok(()));
        s.account.user_id = Some(UserId([7; 16]));
        assert_eq!(may_send(&s, &channel(1, 0)), Ok(()));
    }

    #[test]
    fn a_channel_without_send_messages_is_cannot_send() {
        use dilla_client::features::roles::perm;
        use dilla_client::state::members::Member;
        use dilla_client::state::roles::{CommunityAccess, OverwriteSummary, RoleSummary};
        let (community, everyone, me) = (CommunityId([2; 16]), [3; 16], UserId([4; 16]));
        let ch = channel(0, 0);
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        s.communities.push(Community {
            id: community,
            name: "c".into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        });
        s.channels.push(ch.clone());
        s.members.insert(
            community,
            vec![Member {
                user_id: me,
                username: "me".into(),
                display: String::new(),
                kind: 0,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            }],
        );
        s.roles.roles.insert(
            community,
            vec![RoleSummary {
                id: everyone,
                name: "@everyone".into(),
                color: 0,
                position: 0,
                hoist: false,
                mentionable: false,
                allow: perm::VIEW_CHANNEL | perm::SEND_MESSAGES,
                deny: 0,
                members: 1,
            }],
        );
        s.roles.access.insert(
            community,
            CommunityAccess {
                loaded: true,
                everyone_id: Some(everyone),
                ..CommunityAccess::default()
            },
        );
        s.roles.overwrites.entry(community).or_default();
        assert_eq!(may_send(&s, &ch), Ok(()), "the bits allow sending");
        s.roles.overwrites.entry(community).or_default().insert(
            ch.id,
            vec![OverwriteSummary {
                kind: 0,
                target_id: everyone,
                allow: 0,
                deny: perm::SEND_MESSAGES,
            }],
        );
        assert_eq!(may_send(&s, &ch), Err(Blocked::CannotSend));
        assert_eq!(
            blocked_at(&s, &ch, 0),
            Some(Blocked::CannotSend),
            "the composer reads it"
        );
    }

    #[test]
    fn a_releases_channel_is_cannot_send() {
        let mut s = AppState::default();
        s.communities.push(Community {
            id: CommunityId([2; 16]),
            name: "S".into(),
            owner: UserId([7; 16]),
            policy_version: 1,
        });
        s.account.user_id = Some(UserId([7; 16]));
        s.threads.releases_channels.insert(ChannelId([1; 16]));
        assert_eq!(may_send(&s, &channel(0, 0)), Err(Blocked::CannotSend));
    }

    #[test]
    fn unknown_bits_do_not_block() {
        let s = AppState::default();
        assert_eq!(may_send(&s, &channel(0, 0)), Ok(()));
    }

    #[test]
    fn up_edits_the_newest_readable_stored_own_post() {
        let items = [
            item(true, TimelineItemState::Ok, 1),
            item(false, TimelineItemState::Ok, 2),
            item(true, TimelineItemState::Pending, 3),
            item(true, TimelineItemState::Deleted, 4),
        ];
        assert_eq!(edit_target(&items, None).map(|i| i.ts), Some(1));
        assert!(edit_target(&items[1..], None).is_none());
        // The one at 2 was sent from another of the viewer's devices.
        let viewer = Some(UserId([9; 16]));
        assert_eq!(edit_target(&items, viewer).map(|i| i.ts), Some(2));
    }

    #[test]
    fn slow_mode_waits_after_the_own_post_and_queues_a_pending_one() {
        let now = 1_000 * 1000;
        let ch = channel(0, 30);
        let items = [item(true, TimelineItemState::Ok, 990)];
        let s = slow_state(&ch, &items, None, false, now);
        assert_eq!(s.until_ms, 1_020_000);
        assert!(!s.queued);
        let with_pending = [
            items[0].clone(),
            item(true, TimelineItemState::Pending, 995),
        ];
        assert!(slow_state(&ch, &with_pending, None, false, now).queued);
        assert_eq!(slow_state(&ch, &items, None, true, now), Slow::default());
        assert_eq!(
            slow_state(&channel(0, 0), &items, None, false, now),
            Slow::default()
        );
        // Over: no wait, so nothing is queued either.
        assert_eq!(
            slow_state(&ch, &items, None, false, 2_000_000),
            Slow::default()
        );
    }

    /// The server counts the wait per person: a post from another of the viewer's devices starts it here too, from that
    /// post's own time, so what is left is what the server still asks.
    #[test]
    fn a_post_from_the_viewers_other_device_starts_the_wait_from_its_own_time() {
        let now = 1_000 * 1000;
        let ch = channel(0, 10);
        let viewer = Some(UserId([9; 16]));
        let wait = |ts, viewer| {
            let items = [item(false, TimelineItemState::Ok, ts)];
            slow_state(&ch, &items, viewer, false, now)
        };
        assert_eq!(wait(997, viewer).until_ms - now, 7_000);
        assert_eq!(wait(989, viewer), Slow::default(), "older than the period");
        assert_eq!(
            wait(997, Some(UserId([8; 16]))),
            Slow::default(),
            "another person's"
        );
        assert_eq!(wait(997, None), Slow::default());
        // The newest of the person's posts counts, whichever device sent it.
        let both = [
            item(true, TimelineItemState::Ok, 992),
            item(false, TimelineItemState::Ok, 997),
        ];
        assert_eq!(
            slow_state(&ch, &both, viewer, false, now).until_ms - now,
            7_000
        );
        // Only this device's outbox can hold a queued post.
        let theirs = [
            both[1].clone(),
            item(false, TimelineItemState::Pending, 999),
        ];
        assert!(!slow_state(&ch, &theirs, viewer, false, now).queued);
    }

    /// While this device takes a post to be of a later time than now (the instance's clock is not known yet), each
    /// reckoning gives the whole interval again. The wait still runs down once from the first.
    #[test]
    fn a_post_ahead_of_the_clock_waits_one_interval() {
        let ch = channel(0, 30);
        let mut held = None;
        let mut left = |post: u64, now_s: u64| {
            let items = [item(true, TimelineItemState::Ok, post)];
            let now = now_s * 1000;
            let slow = slow_state(&ch, &items, None, false, now).hold(&mut held);
            slow.until_ms.saturating_sub(now) / 1000
        };
        assert_eq!(left(1_060, 1_000), 30);
        assert_eq!(left(1_060, 1_010), 20);
        assert_eq!(left(1_060, 1_030), 0, "over");
        assert_eq!(left(1_060, 1_040), 0, "and it does not start again");
        assert_eq!(left(1_100, 1_040), 30, "the next post");
        // The clock is known now: the post's own time counts.
        assert_eq!(left(1_100, 1_105), 25);
    }

    /// The held end is never later than one interval from now: slow mode was shortened, or this device's clock was set back.
    /// What is left still runs down.
    #[test]
    fn a_held_wait_is_no_longer_than_the_interval() {
        let mut held = None;
        let mut left = |slowmode: u32, now_s: u64| {
            let items = [item(true, TimelineItemState::Ok, 9_000)];
            let now = now_s * 1000;
            let slow = slow_state(&channel(0, slowmode), &items, None, false, now).hold(&mut held);
            slow.until_ms.saturating_sub(now) / 1000
        };
        assert_eq!(left(3_600, 5_000), 3_600);
        assert_eq!(left(5, 5_010), 5, "slow mode is shorter now");
        assert_eq!(left(5, 5_013), 2);
        assert_eq!(left(5, 5_020), 0);
        assert_eq!(left(5, 1_000), 5, "the clock was set back");
        assert_eq!(left(5, 1_004), 1);
    }

    /// An own post from before this session starts no wait (the web's slow slice starts at a post confirmed while it runs).
    #[test]
    fn a_post_from_an_earlier_session_starts_no_wait() {
        let now = 1_000 * 1000;
        let ch = channel(0, 30);
        let items = [item(true, TimelineItemState::Ok, 990)];
        assert_eq!(
            slow_state_since(&ch, &items, None, false, now, 995),
            Slow::default()
        );
        assert_eq!(
            slow_state_since(&ch, &items, None, false, now, 990).until_ms,
            1_020_000
        );
    }

    #[test]
    fn the_counter_shows_within_a_tenth_of_the_budget() {
        assert!(!counter_visible(401));
        assert!(counter_visible(400));
        assert!(counter_visible(-1));
    }

    /// Task 2c: the trust gate pauses the composer after a timeout and the announcement rule (Shell.tsx
    /// `timeoutReason ?? blockReason`), in a community channel and in a DM (which has only the gate).
    #[test]
    fn the_trust_gate_pauses_after_the_timeout_and_the_read_only_rule() {
        use dilla_client::state::dms::{DM_KIND_PAIR, DmSummary};
        use dilla_client::state::trust::{SendBlock, TrustBlock, TrustSummary};
        let (me, mira) = (UserId([8; 16]), UserId([3; 16]));
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        s.communities.push(Community {
            id: CommunityId([2; 16]),
            name: "S".into(),
            owner: UserId([7; 16]),
            policy_version: 1,
        });
        let member = |user_id| dilla_client::state::Member {
            user_id,
            username: "m".into(),
            display: String::new(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        s.members
            .insert(CommunityId([2; 16]), vec![member(me), member(mira)]);
        let dm = ChannelId([5; 16]);
        s.dms.list = Some(vec![DmSummary {
            id: dm,
            kind: DM_KIND_PAIR,
            members: vec![me, mira],
            deleted: Vec::new(),
            group: ChannelGroupState::Active,
        }]);
        let text = channel(0, 0);
        s.channels.push(text.clone());
        assert_eq!(blocked_in(&s, dm, 100), None, "nothing changed: open");
        assert_eq!(blocked_at(&s, &text, 100), None);
        s.trust.loaded = true;
        s.trust.contacts.push(TrustSummary {
            user_id: mira,
            name: "Mira".into(),
            shared: true,
            umk: "aa".repeat(32),
            first_seen: 1,
            verified: false,
            changed_umk: Some("bb".repeat(32)),
            unlisted: false,
            removed_in: Vec::new(),
            blocked: None,
        });
        let block = SendBlock {
            code: TrustBlock::UmkChanged,
            own: false,
        };
        s.trust.send_blocks.insert(dm, block);
        s.trust.send_blocks.insert(text.id, block);
        assert_eq!(
            blocked_in(&s, dm, 100),
            Some(Blocked::Trust("privacy.changed"))
        );
        assert_eq!(
            blocked_at(&s, &text, 100),
            Some(Blocked::Trust("privacy.changed"))
        );
        assert_eq!(blocked_in(&s, text.id, 100), blocked_at(&s, &text, 100));
        assert_eq!(
            blocked_at(&s, &channel(1, 0), 100),
            Some(Blocked::ReadOnly),
            "the read-only line comes first"
        );
        s.people
            .timeouts
            .entry(CommunityId([2; 16]))
            .or_default()
            .insert(me, 500);
        assert_eq!(
            blocked_at(&s, &text, 100),
            Some(Blocked::TimedOut(500)),
            "a timeout comes first"
        );
        assert_eq!(
            blocked_at(&s, &text, 500),
            Some(Blocked::Trust("privacy.changed")),
            "the gate holds after the timeout ran out"
        );
    }

    /// Every way of sending shares the answer: the composer, a thread's reply and the editor's save.
    #[test]
    fn a_dm_with_a_deleted_account_takes_no_message() {
        use dilla_client::state::dms::{DM_KIND_GROUP, DM_KIND_PAIR, DmSummary};
        let id = |n: u8| UserId([n; 16]);
        let dm = |n: u8, kind: u8, members: &[u8], deleted: &[u8]| DmSummary {
            id: ChannelId([n; 16]),
            kind,
            members: members.iter().map(|n| id(*n)).collect(),
            deleted: deleted.iter().map(|n| id(*n)).collect(),
            group: ChannelGroupState::Active,
        };
        let mut s = AppState::default();
        s.account.user_id = Some(id(1));
        s.trust.loaded = true;
        s.dms.list = Some(vec![
            dm(0xa0, DM_KIND_PAIR, &[1, 5], &[5]),
            dm(0xb0, DM_KIND_PAIR, &[1, 3], &[]),
            dm(0xc0, DM_KIND_GROUP, &[1, 3, 5], &[5]),
            dm(0xd0, DM_KIND_GROUP, &[1, 5, 6], &[5, 6]),
        ]);
        for (n, want, what) in [
            (0xa0, Some(Blocked::Deleted), "nobody is left to read it"),
            (0xb0, None, "an older instance marks nobody"),
            (0xc0, None, "Cleo is there"),
            (
                0xd0,
                Some(Blocked::Deleted),
                "a group whose others are all gone",
            ),
        ] {
            let channel = ChannelId([n; 16]);
            assert_eq!(blocked_in(&s, channel, 100), want, "{what}");
            assert_eq!(trust_block(&s, channel), want, "{what}");
        }
    }
}
