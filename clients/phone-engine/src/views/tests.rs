use std::collections::HashMap;

use dilla_client::state::dms::DmSummary;
use dilla_client::state::messages::{Attachment, ReplyRef};
use dilla_client::state::{
    AccountFailure, AccountPhase, AppState, BadgeState, Channel, ChannelGroupState, ChannelId,
    Community, CommunityId, DividerKey, Member, MessageId, Timeline, TimelineItem,
    TimelineItemState, UserId,
};

use super::*;

const ME: UserId = UserId([1; 16]);
const ADA: UserId = UserId([2; 16]);
const BO: UserId = UserId([3; 16]);
const SERVER: CommunityId = CommunityId([9; 16]);
const GENERAL: ChannelId = ChannelId([10; 16]);
const VOICE: ChannelId = ChannelId([11; 16]);
const DM_ADA: ChannelId = ChannelId([20; 16]);
const DM_BO: ChannelId = ChannelId([21; 16]);
/// 2026-12-30 12:00:00 UTC, in seconds.
const NOON: u64 = 1_798_632_000;

fn member(user: UserId, username: &str, display: &str) -> Member {
    Member {
        user_id: user,
        username: username.into(),
        display: display.into(),
        kind: 0,
        role_ids: Vec::new(),
        status_msg: String::new(),
        bio: String::new(),
    }
}

fn item(seq: u64, from: UserId, ts: u64, body: &str) -> TimelineItem {
    TimelineItem {
        key: format!("m{seq}"),
        state: TimelineItemState::Ok,
        reason: String::new(),
        sender_user: Some(from),
        sender_device: None,
        own: false,
        bot: false,
        ts,
        body: body.into(),
        msg_id: Some(MessageId([u8::try_from(seq).unwrap(); 16])),
        seq: Some(seq),
        edited: false,
        reply: None,
        reactions: Vec::new(),
        pinned: false,
        attachments: Vec::new(),
        mention: false,
        actions: Vec::new(),
        provenance: Default::default(),
        previews: Vec::new(),
    }
}

fn channel(id: ChannelId, kind: u8, name: &str, position: u32) -> Channel {
    Channel {
        id,
        community_id: SERVER,
        kind,
        mode: 0,
        name: name.into(),
        topic: String::new(),
        parent_id: None,
        position,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::Active,
        private: false,
    }
}

fn world(items: Vec<TimelineItem>) -> AppState {
    let mut s = AppState::default();
    s.account.phase = AccountPhase::Ready;
    s.account.user_id = Some(ME);
    s.account.username = "me".into();
    s.communities = vec![Community {
        id: SERVER,
        name: "Rota".into(),
        owner: ADA,
        policy_version: 1,
    }];
    s.communities_loaded = true;
    s.channels = vec![
        channel(GENERAL, 0, "general", 0),
        channel(VOICE, 1, "Lounge", 1),
    ];
    s.members = HashMap::from([(
        SERVER,
        vec![
            member(ME, "me", ""),
            member(ADA, "ada", "Ada"),
            member(BO, "bo", ""),
        ],
    )]);
    s.timelines.insert(
        GENERAL,
        Timeline {
            channel_id: GENERAL,
            group: ChannelGroupState::Active,
            items,
            has_earlier: true,
        },
    );
    s
}

fn messages(view: &ConversationView) -> Vec<&MessageView> {
    view.rows
        .iter()
        .filter_map(|r| match r {
            RowView::Message { message } => Some(message),
            _ => None,
        })
        .collect()
}

#[test]
fn ids_are_hex_both_ways() {
    let id = [0xab; 16];
    assert_eq!(id16(&hex(&id)), Some(id));
    assert_eq!(id16(&hex(&id).to_uppercase()), Some(id));
    assert_eq!(id16("ab"), None);
    assert_eq!(id16(&"zz".repeat(16)), None);
    assert_eq!(id16(&"é".repeat(16)), None);
}

#[test]
fn home_lists_each_server_with_its_channels_and_counts() {
    let mut s = world(Vec::new());
    s.unread.insert(
        GENERAL,
        BadgeState {
            unread: 3,
            mentions: 1,
        },
    );
    s.unread.insert(
        DM_ADA,
        BadgeState {
            unread: 2,
            mentions: 0,
        },
    );
    s.dms.list = Some(vec![DmSummary {
        id: DM_ADA,
        kind: 0,
        members: vec![ME, ADA],
        name: "Ada".into(),
        group: ChannelGroupState::Active,
    }]);
    let home = home(&s);
    assert!(home.loaded);
    assert_eq!(home.servers.len(), 1);
    let server = &home.servers[0];
    assert_eq!(
        (server.name.as_str(), server.badge),
        (
            "Rota",
            Badge {
                unread: 3,
                mentions: 1
            }
        )
    );
    let kinds: Vec<_> = server
        .channels
        .iter()
        .map(|c| (c.name.as_str(), c.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("general", ChannelKind::Text),
            ("Lounge", ChannelKind::Voice)
        ]
    );
    assert_eq!(
        home.dm_badge,
        Badge {
            unread: 2,
            mentions: 0
        }
    );
    // Before the list is read, nothing is counted as there.
    assert!(!super::home(&AppState::default()).loaded);
}

#[test]
fn days_lines_and_groups_follow_the_rules() {
    let mut reply = item(5, ADA, NOON + 600, "and you?");
    reply.reply = Some(ReplyRef {
        msg_id: MessageId([4; 16]),
        state: 0,
        sender_user: Some(ME),
        excerpt: "fine".into(),
        seq: Some(4),
    });
    let s = world(vec![
        item(1, ADA, NOON - 86_400, "yesterday"),
        item(2, ADA, NOON, "hello"),
        item(3, ADA, NOON + 60, "still me"),
        item(4, ME, NOON + 120, "fine"),
        reply,
        item(6, ADA, NOON + 600 + 8 * 60, "much later"),
    ]);
    let view = conversation(&s, GENERAL, 0).unwrap();
    let days: Vec<_> = view
        .rows
        .iter()
        .filter(|r| matches!(r, RowView::Day { .. }))
        .collect();
    assert_eq!(days.len(), 2);
    let starts: Vec<_> = messages(&view)
        .iter()
        .map(|m| (m.seq.unwrap(), m.starts_group))
        .collect();
    // A new day, the same author a minute later, another author, an answer, eight minutes later.
    assert_eq!(
        starts,
        [
            (1, true),
            (2, true),
            (3, false),
            (4, true),
            (5, true),
            (6, true)
        ]
    );
    assert!(messages(&view)[3].own);
    assert_eq!(
        messages(&view)[4].reply.as_ref().map(|r| r.state),
        Some(ReplyState::There)
    );
    assert_eq!(view.title, "general");
    assert_eq!(view.server_name.as_deref(), Some("Rota"));
    assert!(view.has_earlier);
}

#[test]
fn a_day_is_the_phones_own() {
    // 23:30 UTC is the next day an hour east of it.
    let s = world(vec![
        item(1, ADA, NOON + 11 * 3600 + 1800, "late"),
        item(2, ADA, NOON + 12 * 3600 + 60, "later"),
    ]);
    let utc = conversation(&s, GENERAL, 0).unwrap();
    let east = conversation(&s, GENERAL, 60).unwrap();
    let days = |v: &ConversationView| {
        v.rows
            .iter()
            .filter(|r| matches!(r, RowView::Day { .. }))
            .count()
    };
    assert_eq!((days(&utc), days(&east)), (2, 1));
    let RowView::Day { day_start_ms, .. } = &east.rows[0] else {
        panic!("a day first")
    };
    assert_eq!((day_start_ms + 3_600_000) % 86_400_000, 0);
}

#[test]
fn the_line_of_new_messages_stands_before_the_first_of_others_after_the_marker() {
    let mut s = world(vec![
        item(1, ADA, NOON, "read"),
        item(2, ME, NOON + 10, "mine"),
        item(3, ADA, NOON + 20, "new"),
    ]);
    assert_eq!(conversation(&s, GENERAL, 0).unwrap().new_from_key, None);
    s.dividers.insert(
        DividerKey {
            channel: GENERAL,
            thread: None,
        },
        1,
    );
    let view = conversation(&s, GENERAL, 0).unwrap();
    assert_eq!(view.new_from_key.as_deref(), Some("m3"));
    // The line begins a group, even after the same author.
    assert!(messages(&view)[2].starts_group);
}

#[test]
fn a_row_says_what_became_of_it() {
    let mut failed = item(1, ME, NOON, "lost");
    failed.state = TimelineItemState::Failed;
    failed.own = true;
    failed.reason = "E_TOO_LONG".into();
    let mut gone = item(2, ADA, NOON + 1, "");
    gone.state = TimelineItemState::Deleted;
    let mut picture = item(3, ADA, NOON + 2, "");
    picture.attachments = vec![Attachment {
        index: 0,
        size: 1,
        mime: "image/png".into(),
        name: "a.png".into(),
    }];
    let s = world(vec![failed, gone, picture]);
    let view = conversation(&s, GENERAL, 0).unwrap();
    let rows = messages(&view);
    assert_eq!(
        (
            rows[0].state,
            rows[0].failure.as_deref(),
            rows[0].from_this_phone
        ),
        (MessageState::Failed, Some("E_TOO_LONG"), true)
    );
    assert_eq!(rows[1].state, MessageState::Deleted);
    assert!(rows[2].has_files);
    assert_eq!(
        rows[2].author.as_ref().map(|a| a.name.as_str()),
        Some("Ada")
    );
}

#[test]
fn no_page_before_the_engine_has_one() {
    assert_eq!(conversation(&world(Vec::new()), DM_ADA, 0), None);
}

#[test]
fn dms_are_newest_first_without_blocked_people() {
    let mut s = world(Vec::new());
    s.dms.list = Some(vec![
        DmSummary {
            id: DM_ADA,
            kind: 0,
            members: vec![ME, ADA],
            name: "Ada".into(),
            group: ChannelGroupState::Active,
        },
        DmSummary {
            id: DM_BO,
            kind: 0,
            members: vec![ME, BO],
            name: "bo".into(),
            group: ChannelGroupState::Active,
        },
    ]);
    s.timelines.insert(
        DM_ADA,
        Timeline {
            channel_id: DM_ADA,
            group: ChannelGroupState::Active,
            items: vec![item(1, ADA, NOON, "hi")],
            has_earlier: false,
        },
    );
    s.timelines.insert(
        DM_BO,
        Timeline {
            channel_id: DM_BO,
            group: ChannelGroupState::Active,
            items: vec![item(1, ME, NOON + 5, "yo")],
            has_earlier: false,
        },
    );
    let view = dms(&s);
    let order: Vec<_> = view.rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(order, ["bo", "Ada"]);
    assert!(view.rows[0].last.as_ref().unwrap().author_is_me);
    assert_eq!(view.rows[1].last.as_ref().unwrap().kind, LineKind::Text);
    s.blocked.insert(BO);
    assert_eq!(
        dms(&s)
            .rows
            .iter()
            .map(|r| r.title.as_str())
            .collect::<Vec<_>>(),
        ["Ada"]
    );
    assert!(!dms(&AppState::default()).loaded);
}

#[test]
fn a_store_without_an_account_is_said_as_such() {
    let mut s = AppState::default();
    s.account.phase = AccountPhase::Failed;
    s.account.failure = Some(AccountFailure::Broken);
    assert_eq!(status(&s).phase, Phase::NoAccount);
    s.account.failure = None;
    s.account.phase = AccountPhase::VersionRefused {
        upgrade: false,
        instance: true,
    };
    assert_eq!(status(&s).phase, Phase::InstanceTooOld);
    assert_eq!(status(&world(Vec::new())).user_id, Some(ME.hex()));
}

#[test]
fn a_row_says_where_it_came_from() {
    use dilla_client::state::Provenance;
    use dilla_client::state::messages::{HISTORY_GAP, HISTORY_UNCHECKED, REMOVAL_UNVERIFIED};
    let mut shared = item(1, ADA, NOON, "from before");
    shared.provenance = Provenance::Shared { by: Some(BO) };
    let mut archived = item(2, ADA, NOON + 1, "kept");
    archived.provenance = Provenance::Archive;
    let mut gap = item(3, ADA, NOON + 2, "");
    gap.state = TimelineItemState::CannotRead;
    gap.reason = HISTORY_GAP.into();
    gap.provenance = Provenance::Shared { by: Some(BO) };
    let mut unchecked = item(4, ADA, NOON + 3, "");
    unchecked.state = TimelineItemState::CannotRead;
    unchecked.reason = HISTORY_UNCHECKED.into();
    let mut removed = item(5, ADA, NOON + 4, "");
    removed.state = TimelineItemState::Deleted;
    removed.reason = REMOVAL_UNVERIFIED.into();
    let mut checked = item(6, ADA, NOON + 5, "");
    checked.state = TimelineItemState::Deleted;
    let view = conversation(
        &world(vec![shared, archived, gap, unchecked, removed, checked]),
        GENERAL,
        0,
    )
    .unwrap();
    let rows = messages(&view);
    let bo = rows[0].origin.clone();
    assert!(
        matches!(&bo, Origin::Shared { by: Some(p) } if p.name == "bo"),
        "{bo:?}"
    );
    assert_eq!(rows[1].origin, Origin::Archive);
    // A gap is a line of its own, not a message that cannot be read.
    let gaps: Vec<_> = view
        .rows
        .iter()
        .filter_map(|r| match r {
            RowView::HistoryGap { key, unchecked } => Some((key.as_str(), *unchecked)),
            _ => None,
        })
        .collect();
    assert_eq!(gaps, [("m3", false), ("m4", true)]);
    // One day, one day line: a gap begins no day of its own, but the message after it begins a group.
    assert_eq!(
        view.rows
            .iter()
            .filter(|r| matches!(r, RowView::Day { .. }))
            .count(),
        1
    );
    assert!(rows[2].starts_group);
    let left: Vec<_> = rows
        .iter()
        .map(|m| (m.seq.unwrap(), m.removal_unchecked))
        .collect();
    assert_eq!(left, [(1, false), (2, false), (5, true), (6, false)]);
    assert_eq!(rows[0].origin, rows[0].origin);
    assert_eq!(rows[2].origin, Origin::Live);
}

#[test]
fn a_blocked_persons_words_are_folded_and_out_of_the_list() {
    let mut s = world(vec![
        item(1, BO, NOON, "loud words"),
        item(2, ADA, NOON + 1, "fine"),
    ]);
    let mut gone = item(3, BO, NOON + 2, "");
    gone.state = TimelineItemState::Deleted;
    s.timelines.get_mut(&GENERAL).unwrap().items.push(gone);
    s.blocked.insert(BO);
    let view = conversation(&s, GENERAL, 0).unwrap();
    let folded: Vec<_> = messages(&view)
        .iter()
        .map(|m| (m.seq.unwrap(), m.blocked))
        .collect();
    // Only a stored message of somebody else that can be shown; the text stays for "show".
    assert_eq!(folded, [(1, true), (2, false), (3, false)]);
    // In a group, the newest line of a blocked member says only that.
    s.dms.list = Some(vec![DmSummary {
        id: DM_ADA,
        kind: 1,
        members: vec![ME, ADA, BO],
        name: "Ada, bo".into(),
        group: ChannelGroupState::Active,
    }]);
    s.timelines.insert(
        DM_ADA,
        Timeline {
            channel_id: DM_ADA,
            group: ChannelGroupState::Active,
            items: vec![item(1, BO, NOON, "loud words")],
            has_earlier: false,
        },
    );
    let last = dms(&s).rows[0].last.clone().unwrap();
    assert_eq!((last.kind, last.text.as_str()), (LineKind::Blocked, ""));
}

#[test]
fn spoilers_are_hidden_where_a_message_is_told_in_short() {
    let mut answer = item(2, ADA, NOON + 1, "see?");
    answer.reply = Some(ReplyRef {
        msg_id: MessageId([1; 16]),
        state: 0,
        sender_user: Some(BO),
        excerpt: "the end is ||the butler".into(),
        seq: Some(1),
    });
    let mut s = world(vec![
        item(1, BO, NOON, "the end is ||the butler|| really"),
        answer,
    ]);
    let view = conversation(&s, GENERAL, 0).unwrap();
    let rows = messages(&view);
    // The message itself is as written: the screen draws its spoilers.
    assert_eq!(rows[0].text, "the end is ||the butler|| really");
    assert_eq!(
        rows[1].reply.as_ref().unwrap().excerpt,
        "the end is spoiler"
    );
    s.dms.list = Some(vec![DmSummary {
        id: DM_BO,
        kind: 0,
        members: vec![ME, BO],
        name: "bo".into(),
        group: ChannelGroupState::Active,
    }]);
    s.timelines.insert(
        DM_BO,
        Timeline {
            channel_id: DM_BO,
            group: ChannelGroupState::Active,
            items: vec![item(1, BO, NOON, "it was ||him|| all along")],
            has_earlier: false,
        },
    );
    assert_eq!(
        dms(&s).rows[0].last.as_ref().unwrap().text,
        "it was spoiler all along"
    );
}

#[test]
fn a_quote_of_a_blocked_person_says_only_that() {
    let mut answer = item(2, ADA, NOON + 1, "I agree with bo");
    answer.reply = Some(ReplyRef {
        msg_id: MessageId([1; 16]),
        state: 0,
        sender_user: Some(BO),
        excerpt: "loud words".into(),
        seq: Some(1),
    });
    let mut s = world(vec![item(1, BO, NOON, "loud words"), answer]);
    let quote = |s: &AppState| {
        messages(&conversation(s, GENERAL, 0).unwrap())[1]
            .reply
            .clone()
            .unwrap()
    };
    assert_eq!(
        (quote(&s).excerpt.as_str(), quote(&s).blocked),
        ("loud words", false)
    );
    s.blocked.insert(BO);
    let blocked = quote(&s);
    assert_eq!((blocked.excerpt.as_str(), blocked.blocked), ("", true));
    // Ada's own words stay: only the quote is hidden.
    let view = conversation(&s, GENERAL, 0).unwrap();
    assert_eq!(
        (messages(&view)[1].text.as_str(), messages(&view)[1].blocked),
        ("I agree with bo", false)
    );
}

#[test]
fn a_pages_group_is_the_one_the_desktop_reads() {
    // The page's own copy of the group's state is not kept up: the channel list and the DM list are (refresh_channels,
    // publish_dms). A phone that joined a DM made before it came found it Active there and Joining on the page.
    let mut s = world(vec![item(1, BO, NOON, "hi")]);
    s.timelines.get_mut(&GENERAL).unwrap().group = ChannelGroupState::Joining;
    assert_eq!(
        conversation(&s, GENERAL, 0).unwrap().group,
        GroupState::Ready
    );
    s.channels[0].group = ChannelGroupState::NotMember;
    assert_eq!(
        conversation(&s, GENERAL, 0).unwrap().group,
        GroupState::NotMember
    );
    s.dms.list = Some(vec![DmSummary {
        id: DM_BO,
        kind: 0,
        members: vec![ME, BO],
        name: "bo".into(),
        group: ChannelGroupState::Active,
    }]);
    s.timelines.insert(
        DM_BO,
        Timeline {
            channel_id: DM_BO,
            group: ChannelGroupState::Joining,
            items: vec![item(1, BO, NOON, "yo")],
            has_earlier: false,
        },
    );
    assert_eq!(conversation(&s, DM_BO, 0).unwrap().group, GroupState::Ready);
}
