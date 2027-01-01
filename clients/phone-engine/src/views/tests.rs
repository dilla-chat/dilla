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
/// Then, in milliseconds.
const NOW_MS: i64 = 1_798_632_000_000;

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
        deleted: Vec::new(),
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
        state: dilla_client::state::messages::Quoted::Shown,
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
    let view = conversation(&s, GENERAL, 0, None).unwrap();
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
    assert_eq!(view.earlier, Earlier::Idle);
}

#[test]
fn a_day_is_the_phones_own() {
    // 23:30 UTC is the next day an hour east of it.
    let s = world(vec![
        item(1, ADA, NOON + 11 * 3600 + 1800, "late"),
        item(2, ADA, NOON + 12 * 3600 + 60, "later"),
    ]);
    let utc = conversation(&s, GENERAL, 0, None).unwrap();
    let east = conversation(&s, GENERAL, 60, None).unwrap();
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
    assert_eq!(
        conversation(&s, GENERAL, 0, None).unwrap().new_from_key,
        None
    );
    s.dividers.insert(
        DividerKey {
            channel: GENERAL,
            thread: None,
        },
        1,
    );
    let view = conversation(&s, GENERAL, 0, None).unwrap();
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
        state: dilla_client::state::messages::FileState::Present,
    }];
    let s = world(vec![failed, gone, picture]);
    let view = conversation(&s, GENERAL, 0, None).unwrap();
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
    assert_eq!(conversation(&world(Vec::new()), DM_ADA, 0, None), None);
}

#[test]
fn dms_are_newest_first_without_blocked_people() {
    let mut s = world(Vec::new());
    s.dms.list = Some(vec![
        DmSummary {
            id: DM_ADA,
            kind: 0,
            members: vec![ME, ADA],
            deleted: Vec::new(),
            group: ChannelGroupState::Active,
        },
        DmSummary {
            id: DM_BO,
            kind: 0,
            members: vec![ME, BO],
            deleted: Vec::new(),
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
    let view = dms(&s, 0, NOW_MS);
    let order: Vec<_> = view.rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(order, ["bo", "Ada"]);
    assert!(view.rows[0].last.as_ref().unwrap().author_is_me);
    assert_eq!(view.rows[1].last.as_ref().unwrap().kind, LineKind::Text);
    s.blocked.insert(BO);
    assert_eq!(
        dms(&s, 0, NOW_MS)
            .rows
            .iter()
            .map(|r| r.title.as_str())
            .collect::<Vec<_>>(),
        ["Ada"]
    );
    assert!(!dms(&AppState::default(), 0, NOW_MS).loaded);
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
        None,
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
    let view = conversation(&s, GENERAL, 0, None).unwrap();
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
        deleted: Vec::new(),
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
    let last = dms(&s, 0, NOW_MS).rows[0].last.clone().unwrap();
    assert_eq!((last.kind, last.text.as_str()), (LineKind::Blocked, ""));
}

#[test]
fn spoilers_are_hidden_where_a_message_is_told_in_short() {
    let mut answer = item(2, ADA, NOON + 1, "see?");
    answer.reply = Some(ReplyRef {
        msg_id: MessageId([1; 16]),
        state: dilla_client::state::messages::Quoted::Shown,
        sender_user: Some(BO),
        excerpt: "the end is ||the butler".into(),
        seq: Some(1),
    });
    let mut s = world(vec![
        item(1, BO, NOON, "the end is ||the butler|| really"),
        answer,
    ]);
    let view = conversation(&s, GENERAL, 0, None).unwrap();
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
        deleted: Vec::new(),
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
        dms(&s, 0, NOW_MS).rows[0].last.as_ref().unwrap().text,
        "it was spoiler all along"
    );
}

#[test]
fn a_quote_of_a_blocked_person_says_only_that() {
    let mut answer = item(2, ADA, NOON + 1, "I agree with bo");
    answer.reply = Some(ReplyRef {
        msg_id: MessageId([1; 16]),
        state: dilla_client::state::messages::Quoted::Shown,
        sender_user: Some(BO),
        excerpt: "loud words".into(),
        seq: Some(1),
    });
    let mut s = world(vec![item(1, BO, NOON, "loud words"), answer]);
    let quote = |s: &AppState| {
        messages(&conversation(s, GENERAL, 0, None).unwrap())[1]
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
    let view = conversation(&s, GENERAL, 0, None).unwrap();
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
        conversation(&s, GENERAL, 0, None).unwrap().state,
        ConversationState::Ready
    );
    s.channels[0].group = ChannelGroupState::NotMember;
    assert_eq!(
        conversation(&s, GENERAL, 0, None).unwrap().state,
        ConversationState::NotAMember { rejoin: false }
    );
    s.dms.list = Some(vec![DmSummary {
        id: DM_BO,
        kind: 0,
        members: vec![ME, BO],
        deleted: Vec::new(),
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
    assert_eq!(
        conversation(&s, DM_BO, 0, None).unwrap().state,
        ConversationState::Ready
    );
}

// ---- Rules from the data, once for both phones (the review's I1 and I3)

/// The spoiler runs of `text`'s body: each spoiler's number and its words.
fn spoilers_of(text: &str) -> Vec<(u32, String)> {
    let s = world(vec![item(1, ADA, NOON, text)]);
    let view = conversation(&s, GENERAL, 0, None).unwrap();
    let mut out: Vec<(u32, String)> = Vec::new();
    for block in &messages(&view)[0].body {
        let BlockView::Text { spans } = block else {
            continue;
        };
        for span in spans {
            if let Some(n) = span.spoiler {
                match out.last_mut() {
                    Some((m, words)) if *m == n => words.push_str(&span.text),
                    _ => out.push((n, span.text.clone())),
                }
            }
        }
    }
    out
}

#[test]
fn a_messages_spoilers_are_cut_by_the_desktops_rule() {
    assert_eq!(
        spoilers_of("the end is ||the butler|| really"),
        [(0, "the butler".to_owned())]
    );
    assert_eq!(spoilers_of("||all||"), [(0, "all".to_owned())]);
    assert_eq!(
        spoilers_of("a ||b|| c ||d||"),
        [(0, "b".to_owned()), (1, "d".to_owned())]
    );
    // Not empty, not across a line, and an escaped pipe is no mark.
    for none in ["||||", "||one\ntwo||", "\\||no|| mark", "an ||open one", ""] {
        assert_eq!(spoilers_of(none), [], "{none:?}");
    }
    // The row keeps its text as written.
    let s = world(vec![item(1, ADA, NOON, "it was ||him||")]);
    let view = conversation(&s, GENERAL, 0, None).unwrap();
    assert_eq!(messages(&view)[0].text, "it was ||him||");
}

#[test]
fn a_page_that_is_not_ready_says_which_way() {
    use dilla_client::state::messages::TimelineUnavailable;
    let mut s = world(vec![item(1, ADA, NOON, "hi")]);
    let state =
        |s: &AppState, page: Option<&Page>| conversation(s, GENERAL, 0, page).unwrap().state;
    assert_eq!(state(&s, None), ConversationState::Ready);
    for (group, want) in [
        (ChannelGroupState::None, ConversationState::Joining),
        (ChannelGroupState::Joining, ConversationState::Joining),
        (ChannelGroupState::Resync, ConversationState::Joining),
        (
            ChannelGroupState::NotMember,
            ConversationState::NotAMember { rejoin: false },
        ),
        (
            ChannelGroupState::Unsupported,
            ConversationState::Unsupported,
        ),
    ] {
        s.channels[0].group = group;
        assert_eq!(state(&s, None), want, "{group:?}");
    }
    s.channels[0].group = ChannelGroupState::Active;
    // Waiting to be let back in: the desktop's own note, and the rows stand.
    s.messages.waiting.insert(GENERAL);
    assert_eq!(
        state(&s, None),
        ConversationState::NotAMember { rejoin: true }
    );
    s.messages.waiting.clear();
    // An open that failed: a failure, with Try again where it may help.
    let failed = |code: &str| Page {
        open_failure: Some(code.into()),
        ..Page::default()
    };
    assert_eq!(
        state(&s, Some(&failed("E_TIMEOUT"))),
        ConversationState::Failed {
            reason: FailReason::Open,
            code: "E_TIMEOUT".into(),
            can_retry: true
        }
    );
    assert_eq!(
        state(&s, Some(&failed("E_UNKNOWN_CHANNEL"))),
        ConversationState::Failed {
            reason: FailReason::Open,
            code: "E_UNKNOWN_CHANNEL".into(),
            can_retry: false
        }
    );
    assert_eq!(
        state(&s, Some(&failed("E_NOT_MEMBER"))),
        ConversationState::NotAMember { rejoin: false }
    );
    // A timeline that cannot be shown: the store's rows are not, as on the desktop, and it is no loading.
    s.messages.unavailable.insert(
        GENERAL,
        TimelineUnavailable::FeedInvalid {
            code: "E_REMOVAL_FEED".into(),
        },
    );
    let view = conversation(&s, GENERAL, 0, None).unwrap();
    assert_eq!(
        view.state,
        ConversationState::Failed {
            reason: FailReason::FeedInvalid,
            code: "E_REMOVAL_FEED".into(),
            can_retry: false
        }
    );
    assert!(view.rows.is_empty());
    s.timelines.remove(&GENERAL);
    s.messages.unavailable.insert(
        GENERAL,
        TimelineUnavailable::FeedRefused {
            status: 403,
            code: "E_FORBIDDEN".into(),
        },
    );
    assert!(matches!(
        conversation(&s, GENERAL, 0, None).map(|v| v.state),
        Some(ConversationState::Failed {
            reason: FailReason::FeedRefused,
            ..
        })
    ));
}

#[test]
fn an_opened_page_without_a_timeline_is_loading_or_failed_never_absent() {
    let mut s = world(Vec::new());
    s.timelines.remove(&GENERAL);
    assert_eq!(conversation(&s, GENERAL, 0, None), None);
    let opening = Page::default();
    let view = conversation(&s, GENERAL, 0, Some(&opening)).unwrap();
    assert_eq!(
        (view.state.clone(), view.rows.len()),
        (ConversationState::Joining, 0)
    );
    assert_eq!(view.title, "general");
    let failed = Page {
        open_failure: Some("E_NETWORK".into()),
        ..Page::default()
    };
    assert!(matches!(
        conversation(&s, GENERAL, 0, Some(&failed)).unwrap().state,
        ConversationState::Failed {
            can_retry: true,
            ..
        }
    ));
}

#[test]
fn older_messages_have_a_state_of_their_own() {
    let mut s = world(vec![item(1, ADA, NOON, "hi")]);
    let earlier =
        |s: &AppState, page: &Page| conversation(s, GENERAL, 0, Some(page)).unwrap().earlier;
    assert_eq!(earlier(&s, &Page::default()), Earlier::Idle);
    let loading = Page {
        loading_earlier: true,
        ..Page::default()
    };
    assert_eq!(earlier(&s, &loading), Earlier::Loading);
    let failed = Page {
        earlier_failed: true,
        ..Page::default()
    };
    assert_eq!(earlier(&s, &failed), Earlier::Failed);
    s.timelines.get_mut(&GENERAL).unwrap().has_earlier = false;
    assert_eq!(earlier(&s, &Page::default()), Earlier::NoMore);
    // A load that runs is said even at the beginning (its answer may still bring more).
    assert_eq!(earlier(&s, &loading), Earlier::Loading);
}

#[test]
fn joined_later_is_the_desktops_empty_note() {
    let mut s = world(Vec::new());
    assert!(conversation(&s, GENERAL, 0, None).unwrap().joined_later);
    // A channel this client made: nothing can have been written before.
    s.made_channels.insert(GENERAL);
    assert!(!conversation(&s, GENERAL, 0, None).unwrap().joined_later);
    // A DM has no such note on the desktop.
    s.dms.list = Some(vec![DmSummary {
        id: DM_BO,
        kind: 0,
        members: vec![ME, BO],
        deleted: Vec::new(),
        group: ChannelGroupState::Active,
    }]);
    s.timelines.insert(
        DM_BO,
        Timeline {
            channel_id: DM_BO,
            group: ChannelGroupState::Active,
            items: Vec::new(),
            has_earlier: false,
        },
    );
    assert!(!conversation(&s, DM_BO, 0, None).unwrap().joined_later);
}

#[test]
fn a_dm_rows_day_is_worked_out_in_the_phones_offset() {
    const H: u64 = 3600;
    let mut s = world(Vec::new());
    s.dms.list = Some(vec![DmSummary {
        id: DM_BO,
        kind: 0,
        members: vec![ME, BO],
        deleted: Vec::new(),
        group: ChannelGroupState::Active,
    }]);
    let day = |s: &mut AppState, ts: u64, offset: i32, now: i64| {
        s.timelines.insert(
            DM_BO,
            Timeline {
                channel_id: DM_BO,
                group: ChannelGroupState::Active,
                items: vec![item(1, BO, ts, "yo")],
                has_earlier: false,
            },
        );
        let last = dms(s, offset, now).rows[0].last.clone().unwrap();
        assert_eq!(last.at_ms, i64::try_from(ts).unwrap() * 1000);
        last.day
    };
    // Now is 12:00 UTC on 30 December 2026.
    assert_eq!(day(&mut s, NOON - H, 0, NOW_MS), DayHint::Today);
    assert_eq!(day(&mut s, NOON - 12 * H, 0, NOW_MS), DayHint::Today);
    assert_eq!(
        day(&mut s, NOON - 12 * H - 1, 0, NOW_MS),
        DayHint::Yesterday
    );
    assert_eq!(day(&mut s, NOON - 2 * 24 * H, 0, NOW_MS), DayHint::ThisWeek);
    assert_eq!(day(&mut s, NOON - 6 * 24 * H, 0, NOW_MS), DayHint::ThisWeek);
    assert_eq!(day(&mut s, NOON - 7 * 24 * H, 0, NOW_MS), DayHint::Older);
    // A clock ahead of the message's is still today.
    assert_eq!(day(&mut s, NOON + H, 0, NOW_MS), DayHint::Today);
    // 23:30 UTC yesterday is today an hour east, and 00:30 UTC today is yesterday an hour west.
    assert_eq!(
        day(&mut s, NOON - 12 * H - 1800, 60, NOW_MS),
        DayHint::Today
    );
    assert_eq!(
        day(&mut s, NOON - 11 * H - 1800, -60, NOW_MS),
        DayHint::Yesterday
    );
}

#[test]
fn the_restore_is_told_in_counts() {
    use dilla_client::state::DeviceId;
    use dilla_client::state::restore::RestoreState;
    let mut s = world(Vec::new());
    assert_eq!(
        status(&s).restore,
        RestoreView {
            phase: RestorePhase::None,
            done: 0,
            total: 0,
            joining: 0,
            gaps: 0
        }
    );
    s.restore = RestoreState::Running { done: 3, total: 9 };
    assert_eq!(
        status(&s).restore,
        RestoreView {
            phase: RestorePhase::Restoring,
            done: 3,
            total: 9,
            joining: 0,
            gaps: 0
        }
    );
    s.restore = RestoreState::Done {
        gaps: vec![(DeviceId([1; 16]), 4), (DeviceId([2; 16]), 1)],
    };
    assert_eq!(
        status(&s).restore,
        RestoreView {
            phase: RestorePhase::Done,
            done: 0,
            total: 0,
            joining: 0,
            gaps: 2
        }
    );
}

#[test]
fn the_join_after_a_restore_is_told_by_its_count() {
    use dilla_client::state::DeviceId;
    use dilla_client::state::restore::RestoreState;
    let mut s = world(Vec::new());
    s.restore_joining = 4;
    // After the chunks are read, and after a restart (the state stays Idle), with the gaps kept.
    for (state, gaps) in [
        (
            RestoreState::Done {
                gaps: vec![(DeviceId([1; 16]), 4)],
            },
            1,
        ),
        (RestoreState::Idle, 0),
    ] {
        s.restore = state;
        assert_eq!(
            status(&s).restore,
            RestoreView {
                phase: RestorePhase::Joining,
                done: 0,
                total: 0,
                joining: 4,
                gaps
            }
        );
    }
    // While chunks are still read, and with no archive, the count is not told.
    for (state, phase) in [
        (
            RestoreState::Running { done: 1, total: 2 },
            RestorePhase::Restoring,
        ),
        (RestoreState::NoArchive, RestorePhase::NoArchive),
    ] {
        s.restore = state;
        let view = status(&s).restore;
        assert_eq!((view.phase, view.joining), (phase, 0));
    }
}

// ---- A message's body by the desktop's markdown

fn run(text: &str) -> SpanView {
    SpanView {
        text: text.into(),
        ..SpanView::default()
    }
}

fn body_of(text: &str) -> Vec<BlockView> {
    let mut s = world(vec![item(1, ADA, NOON, text)]);
    // The server's owner sees every channel: `#general` may be named.
    s.communities[0].owner = ME;
    let view = conversation(&s, GENERAL, 0, None).unwrap();
    messages(&view)[0].body.clone()
}

#[test]
fn a_body_is_the_desktops_markdown() {
    // Emphasis, strike and inline code are styles of a run.
    assert_eq!(
        body_of("a **b** _c_ ~~d~~ `e`"),
        [BlockView::Text {
            spans: vec![
                run("a "),
                SpanView {
                    strong: true,
                    ..run("b")
                },
                run(" "),
                SpanView {
                    em: true,
                    ..run("c")
                },
                run(" "),
                SpanView {
                    strike: true,
                    ..run("d")
                },
                run(" "),
                SpanView {
                    code: true,
                    ..run("e")
                },
            ]
        }]
    );
    // A fenced block keeps its language; text around it is a block of its own.
    assert_eq!(
        body_of("look:\n```rust\nlet a = 1;\n```"),
        [
            BlockView::Text {
                spans: vec![run("look:")]
            },
            BlockView::Code {
                text: "let a = 1;".into(),
                lang: Some("rust".into())
            }
        ]
    );
    // A bare link shows the address it opens, whole; a named one its text, then its host, muted.
    assert_eq!(
        body_of("see https://dilla.example/a/b?c=1"),
        [BlockView::Text {
            spans: vec![
                run("see "),
                SpanView {
                    link: Some("https://dilla.example/a/b?c=1".into()),
                    shown: Some("dilla.example/a/b?c=1".into()),
                    ..run("https://dilla.example/a/b?c=1")
                },
            ]
        }]
    );
    assert_eq!(
        body_of("[the docs](https://dilla.example/docs)"),
        [BlockView::Text {
            spans: vec![
                SpanView {
                    link: Some("https://dilla.example/docs".into()),
                    ..run("the docs")
                },
                SpanView {
                    muted: true,
                    ..run(" (dilla.example)")
                },
            ]
        }]
    );
    // Spoilers are numbered in order; what is inside keeps its style.
    assert_eq!(
        body_of("||one|| and ||**two**||"),
        [BlockView::Text {
            spans: vec![
                SpanView {
                    spoiler: Some(0),
                    ..run("one")
                },
                run(" and "),
                SpanView {
                    spoiler: Some(1),
                    strong: true,
                    ..run("two")
                },
            ]
        }]
    );
}

#[test]
fn mentions_read_as_the_desktop_draws_them() {
    let ada = ADA.hex();
    let me = ME.hex();
    let body = body_of(&format!(
        "<@{ada}> <@{me}> <@everyone> <@{}> <#{}> <#{}>",
        "ab".repeat(16),
        GENERAL.hex(),
        "cd".repeat(16)
    ));
    let BlockView::Text { spans } = &body[0] else {
        panic!("{body:?}")
    };
    let mentions: Vec<_> = spans
        .iter()
        .filter_map(|s| s.mention.clone().map(|m| (s.text.clone(), m)))
        .collect();
    assert_eq!(
        mentions,
        [
            (
                "@Ada".to_owned(),
                MentionView::Person {
                    id: ada.clone(),
                    me: false
                }
            ),
            ("@me".to_owned(), MentionView::Person { id: me, me: true }),
            ("@everyone".to_owned(), MentionView::Everyone { me: false }),
            ("@abababab".to_owned(), MentionView::Unknown),
            (
                "#general".to_owned(),
                MentionView::Channel {
                    id: Some(GENERAL.hex())
                }
            ),
            ("#unknown".to_owned(), MentionView::Channel { id: None }),
        ]
    );
}

#[test]
fn a_bare_link_is_shown_short_by_round_5s_rule() {
    // Short: only "https://" and "www." go.
    assert_eq!(shown_link("https://www.dilla.example/a"), "dilla.example/a");
    assert_eq!(shown_link("http://dilla.example/"), "http://dilla.example/");
    // A long path: its first 39 characters, then "…".
    let long = "https://dilla.example/notes/2026/12/31/the-long-name-of-a-page?x=1";
    let shown = shown_link(long);
    assert_eq!(shown, "dilla.example/notes/2026/12/31/the-long…");
    assert_eq!(shown.chars().count(), 40);
    // Exactly 40 characters stays whole.
    let forty = format!("https://{}.example/", "a".repeat(31));
    assert_eq!(shown_link(&forty).chars().count(), 40);
    assert!(!shown_link(&forty).ends_with('…'));
    // A host longer than 39 is never cut: whole, then "…" for what follows.
    let host = format!("{}.example", "h".repeat(40));
    assert_eq!(
        shown_link(&format!("https://{host}/page")),
        format!("{host}…")
    );
    assert_eq!(shown_link(&format!("https://{host}")), host);
}

#[test]
fn an_account_without_an_archive_is_told_apart() {
    use dilla_client::state::restore::RestoreState;
    let mut s = world(Vec::new());
    s.restore = RestoreState::NoArchive;
    assert_eq!(status(&s).restore.phase, RestorePhase::NoArchive);
    // Nothing to restore yet, or not applicable: None.
    s.restore = RestoreState::Idle;
    assert_eq!(status(&s).restore.phase, RestorePhase::None);
}

#[test]
fn shared_by_stands_under_the_groups_run() {
    use dilla_client::state::Provenance;
    let shared = |seq, from, ts, by| {
        let mut i = item(seq, from, ts, "from before");
        i.provenance = Provenance::Shared { by: Some(by) };
        i
    };
    let s = world(vec![
        shared(1, ADA, NOON, BO),
        shared(2, ADA, NOON + 10, BO),
        shared(3, ADA, NOON + 20, ME),
        item(4, ADA, NOON + 30, "live"),
        shared(5, BO, NOON + 40, ME),
    ]);
    let view = conversation(&s, GENERAL, 0, None).unwrap();
    let below: Vec<_> = messages(&view)
        .iter()
        .map(|m| {
            (
                m.seq.unwrap(),
                m.shared_below.as_ref().map(|p| p.name.clone()),
            )
        })
        .collect();
    // One line under each run of one sharer within a group, never one per message.
    assert_eq!(
        below,
        [
            (1, None),
            (2, Some("bo".to_owned())),
            (3, Some("me".to_owned())),
            (4, None),
            (5, Some("me".to_owned())),
        ]
    );
}

/// Bidi controls ("Trojan source") never reach a phone: not in a code block, its language, inline code or a plain run.
#[test]
fn a_body_carries_no_bidi_controls() {
    let rlo = '\u{202E}';
    let lri = '\u{2066}';
    let body = body_of(&format!(
        "a{rlo}b {lri}c `d{rlo}e`\n```rust\nlet x{rlo} = 1;{lri}\n```"
    ));
    let mut texts = Vec::new();
    for block in &body {
        match block {
            BlockView::Text { spans } => texts.extend(spans.iter().map(|s| s.text.clone())),
            BlockView::Code { text, lang } => {
                texts.push(text.clone());
                texts.extend(lang.clone());
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(
        texts.contains(&"rust".to_owned()),
        "a code block: {texts:?}"
    );
    for t in &texts {
        assert!(!t.contains([rlo, lri]), "{t:?}");
    }
    assert!(texts.contains(&"let x = 1;".to_owned()), "{texts:?}");
}

#[test]
fn a_quote_of_ones_own_message_is_mine() {
    let quote = |from: UserId| {
        let mut answer = item(2, ADA, NOON + 1, "yes");
        answer.reply = Some(ReplyRef {
            msg_id: MessageId([1; 16]),
            state: dilla_client::state::messages::Quoted::Shown,
            sender_user: Some(from),
            excerpt: "a question".into(),
            seq: Some(1),
        });
        let s = world(vec![item(1, from, NOON, "a question"), answer]);
        let view = conversation(&s, GENERAL, 0, None).unwrap();
        messages(&view)[1].reply.clone().unwrap()
    };
    assert!(quote(ME).mine, "this person's own");
    assert!(!quote(BO).mine);
}

/// "Copy text", by the desktop's rule (`copy_text_revealed`, the ruling of 2026-12-17): what is shown, a hidden spoiler as
/// `||spoiler||` and a revealed one with its markers, a mention as its name, no raw token and no bidi control.
#[test]
fn copy_text_is_what_the_desktop_copies() {
    let mut s = world(vec![item(
        1,
        ADA,
        NOON,
        &format!(
            "a ||one|| b ||**two**|| <@{}> in <#{}> `c{}d`\n```rust\nlet x = 1;\n```",
            ADA.hex(),
            GENERAL.hex(),
            '\u{202e}'
        ),
    )]);
    s.communities[0].owner = ME;
    let view = conversation(&s, GENERAL, 0, None).unwrap();
    let body = &messages(&view)[0].body;
    assert_eq!(
        copy_text(body, &[]),
        "a ||spoiler|| b ||spoiler|| @Ada in #general cd\nlet x = 1;"
    );
    assert_eq!(
        copy_text(body, &[1]),
        "a ||spoiler|| b ||two|| @Ada in #general cd\nlet x = 1;"
    );
    assert_eq!(
        copy_text(&body_of("see [docs](https://dilla.example/d)"), &[]),
        "see docs (dilla.example)"
    );
}

/// A record's Debug output carries no decrypted words: a failed test or a panic prints lengths, never the text.
#[test]
fn debug_output_redacts_message_text() {
    let mut s = world(vec![item(
        1,
        ADA,
        NOON,
        "zebra **zebra** `zebra` https://zebra.example/",
    )]);
    s.timelines.get_mut(&GENERAL).unwrap().items[0].reply = Some(ReplyRef {
        msg_id: MessageId([9; 16]),
        state: dilla_client::state::messages::Quoted::Shown,
        sender_user: Some(BO),
        excerpt: "zebra".into(),
        seq: Some(9),
    });
    let view = conversation(&s, GENERAL, 0, None).unwrap();
    let printed = format!("{view:?}");
    assert!(!printed.contains("zebra"), "{printed}");
    s.dms.list = Some(vec![DmSummary {
        id: DM_BO,
        kind: 0,
        members: vec![ME, BO],
        deleted: Vec::new(),
        group: ChannelGroupState::Active,
    }]);
    s.timelines.insert(
        DM_BO,
        Timeline {
            channel_id: DM_BO,
            group: ChannelGroupState::Active,
            items: vec![item(1, BO, NOON, "zebra")],
            has_earlier: false,
        },
    );
    let printed = format!("{:?}", dms(&s, 0, NOW_MS));
    assert!(!printed.contains("zebra"), "{printed}");
}
