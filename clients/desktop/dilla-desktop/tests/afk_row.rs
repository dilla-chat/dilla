//! Live bug (Jonas, 2026-12-04: "you're not visible in the AFK channel"): the channel list's AFK row lists who is away.
//! AFK is a status, not a room (web3.11): nobody is ever in the AFK channel's call, so its row reads the community's away
//! roster (`ring.afk[..].away`, op 55 keeps it current), never the voice book. Jonas's decisions: an away person is
//! their avatar and name, dimmed, with the word "away" where a person in a call has the mic and headphone glyphs; the
//! row counts them with a plain number; the sidebar's "N in voice" does not; the viewer is listed too when away.

use std::sync::Arc;

use dilla_client::calls::CallPhase;
use dilla_client::features::ring::AfkBook;
use dilla_client::gateway::frames::AfkAwayFrame;
use dilla_client::state::ring::{AfkSnapshot, Away};
use dilla_client::state::voice::{OwnCall, VoiceParticipant, flags};
use dilla_client::state::{
    AppState, Channel, ChannelGroupState, ChannelId, CommunityId, DeviceId, Member, UserId,
};
use dilla_desktop::screens::channel_list;
use dilla_desktop::screens::voice;
use dilla_desktop_ui::tokens::color;
use gpui::{
    Context, IntoElement, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window,
    div,
};

const COMMUNITY: CommunityId = CommunityId([1; 16]);
const LOUNGE: ChannelId = ChannelId([9; 16]);
const AFK: ChannelId = ChannelId([12; 16]);
const ME: UserId = UserId([0; 16]);
const ADA: UserId = UserId([5; 16]);
const BOB: UserId = UserId([6; 16]);
/// Someone the AFK channel's voice book lists, which never happens on a real instance (R-AW1): the row must not read it.
const STRAY: UserId = UserId([7; 16]);

fn voice_channel(id: ChannelId, name: &str, position: u32) -> Channel {
    Channel {
        id,
        community_id: COMMUNITY,
        kind: 1,
        mode: 0,
        name: name.into(),
        topic: String::new(),
        parent_id: None,
        position,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::Unsupported,
    }
}

fn afk_channel() -> Channel {
    voice_channel(AFK, "AFK", 1 << 30)
}

fn member(user: UserId, display: &str) -> Member {
    Member {
        user_id: user,
        username: display.to_lowercase(),
        display: display.into(),
        kind: 0,
        role_ids: Vec::new(),
        status_msg: String::new(),
        bio: String::new(),
    }
}

fn away(user: UserId, since: u64) -> Away {
    Away { user, since }
}

/// A server with Lounge (a call of the viewer, Ada's friend Cy and Dee) and its AFK channel; `away` is its away roster,
/// `None` when the snapshot is not read.
fn world(away: Option<Vec<Away>>) -> AppState {
    let mut s = AppState::default();
    s.channels.push(voice_channel(LOUNGE, "Lounge", 0));
    s.channels.push(afk_channel());
    s.account.user_id = Some(ME);
    s.account.device_id = Some(DeviceId([100; 16]));
    s.members.insert(
        COMMUNITY,
        vec![
            member(ME, "Me"),
            member(ADA, "Ada"),
            member(BOB, "Bob"),
            member(STRAY, "Stray"),
            member(UserId([20; 16]), "Cy"),
            member(UserId([21; 16]), "Dee"),
        ],
    );
    s.voice.place(
        LOUNGE,
        Some(LOUNGE.0),
        [0u8, 20, 21]
            .iter()
            .map(|i| VoiceParticipant {
                user_id: UserId([*i; 16]),
                device_id: DeviceId([100 + i; 16]),
                flags: flags::IN_CALL,
                own: *i == 0,
            })
            .collect(),
    );
    s.voice.call = OwnCall {
        phase: CallPhase::In,
        channel: Some(LOUNGE),
        community: Some(COMMUNITY),
        call_id: Some(LOUNGE.0),
        ..OwnCall::default()
    };
    s.voice.place(
        AFK,
        None,
        vec![VoiceParticipant {
            user_id: STRAY,
            device_id: DeviceId([7; 16]),
            flags: flags::IN_CALL,
            own: false,
        }],
    );
    if let Some(away) = away {
        s.ring.afk.insert(
            COMMUNITY,
            AfkSnapshot {
                channel: Some(AFK),
                timeout_seconds: 300,
                away,
                ..AfkSnapshot::default()
            },
        );
    }
    s
}

fn names(people: &[voice::Person]) -> Vec<&str> {
    people.iter().map(|p| p.name.as_str()).collect()
}

#[test]
fn the_afk_row_lists_the_away_roster_not_the_voice_book() {
    let s = world(Some(vec![away(ADA, 10), away(BOB, 20)]));
    let people = voice::people(&s, &afk_channel());
    assert_eq!(names(&people), ["Ada", "Bob"], "the away roster, not Stray");
    assert!(people.iter().all(|p| p.away), "each is away");
    assert!(
        people
            .iter()
            .all(|p| !p.muted && !p.deafened && !p.speaking && !p.video && !p.screen),
        "an away person has no voice connection, so no voice state"
    );
    assert_eq!(voice::count(&s, AFK), 2);
}

#[test]
fn the_viewer_away_is_listed_under_afk_too() {
    let s = world(Some(vec![away(ME, 5), away(ADA, 10)]));
    let people = voice::people(&s, &afk_channel());
    assert_eq!(names(&people), ["Me", "Ada"]);
    assert_eq!(people[0].user, ME);
    assert!(people[0].away);
}

#[test]
fn a_voice_channel_still_lists_its_call_while_someone_is_away() {
    let s = world(Some(vec![away(ADA, 10)]));
    let lounge = voice_channel(LOUNGE, "Lounge", 0);
    let people = voice::people(&s, &lounge);
    assert_eq!(names(&people), ["Me", "Cy", "Dee"]);
    assert!(people.iter().all(|p| !p.away), "nobody in a call is away");
    assert_eq!(voice::count(&s, LOUNGE), 3);
}

#[test]
fn without_a_snapshot_the_afk_row_is_empty_and_asks_for_one() {
    // Not read yet: the row cannot know which channel is AFK by id, and lists nobody of the (always empty) voice book.
    let mut s = world(None);
    s.voice.place(AFK, None, Vec::new());
    assert!(voice::people(&s, &afk_channel()).is_empty());
    assert_eq!(voice::count(&s, AFK), 0);
    assert_eq!(
        voice::afk_to_read(&s, &afk_channel()),
        Some(COMMUNITY),
        "a voice row of a server whose AFK snapshot is not read asks for it"
    );
    // A text row asks for nothing; once read, nothing more is asked.
    let mut text = afk_channel();
    text.kind = 0;
    assert_eq!(voice::afk_to_read(&s, &text), None);
    let read = world(Some(Vec::new()));
    assert_eq!(voice::afk_to_read(&read, &afk_channel()), None);
    assert_eq!(
        voice::afk_to_read(&read, &voice_channel(LOUNGE, "Lounge", 0)),
        None
    );
}

#[test]
fn the_afk_row_counts_away_people_and_in_voice_does_not() {
    let s = world(Some(vec![away(ADA, 10), away(BOB, 20)]));
    assert_eq!(voice::count(&s, AFK), 2, "the AFK row's plain number");
    assert_eq!(voice::count(&s, LOUNGE), 3);
    assert_eq!(
        voice::in_voice(&s, COMMUNITY),
        3,
        "the sidebar's \"N in voice\" counts Lounge's call, not the away people"
    );
}

#[test]
fn the_afk_channel_is_found_by_id_not_name() {
    // The AFK channel renamed and moved out of the reserved position (voice.md: it can be renamed and moved into a
    // category); a voice channel someone named "AFK" is an ordinary one.
    let mut s = world(Some(vec![away(ADA, 10)]));
    let renamed = voice_channel(AFK, "Sleeping", 3);
    let decoy = voice_channel(ChannelId([13; 16]), "AFK", 4);
    s.channels = vec![
        voice_channel(LOUNGE, "Lounge", 0),
        renamed.clone(),
        decoy.clone(),
    ];
    assert!(channel_list::is_afk(&s, &renamed));
    assert!(!channel_list::is_afk(&s, &decoy));
    assert_eq!(names(&voice::people(&s, &renamed)), ["Ada"]);
    assert!(voice::people(&s, &decoy).is_empty());
    let order: Vec<&str> = channel_list::ordered(&s, COMMUNITY)
        .into_iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(
        order,
        ["Lounge", "AFK", "Sleeping"],
        "the AFK channel is last"
    );
    // Before the snapshot is read, the name (or the reserved position) is all there is.
    s.ring.afk.clear();
    assert!(channel_list::is_afk(&s, &decoy));
    assert!(channel_list::is_afk(&s, &afk_channel()));
}

/// The AFK row's people, as the channel list draws them under the row.
struct AfkPeople;

impl Render for AfkPeople {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(voice::channel_people(&afk_channel(), window, cx))
    }
}

fn draw(cx: &mut TestAppContext, s: AppState) -> &mut VisualTestContext {
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| AfkPeople);
    resync(cx, s);
    cx
}

fn resync(cx: &mut VisualTestContext, s: AppState) {
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), Arc::new(s), None, cx);
        window.refresh();
    });
    cx.run_until_parked();
}

fn away_word(user: UserId) -> &'static str {
    format!("voice-person-away-{}", user.hex()).leak()
}

fn row_of(user: UserId) -> &'static str {
    format!("voice-person-row-{}", user.hex()).leak()
}

#[gpui::test]
fn an_away_row_reads_away_and_is_dimmed(cx: &mut TestAppContext) {
    let s = world(Some(vec![away(ME, 5), away(ADA, 10)]));
    let people = voice::people(&s, &afk_channel());
    for p in &people {
        assert_eq!(
            voice::person_name_colour(p),
            color::FG_2,
            "an away name steps back"
        );
        assert!(
            voice::person_dimmed(p),
            "an away avatar and name are dimmed"
        );
    }
    let lounge = voice::people(&s, &voice_channel(LOUNGE, "Lounge", 0));
    assert_eq!(voice::person_name_colour(&lounge[0]), color::FG_STRONG);
    assert!(!voice::person_dimmed(&lounge[0]));
    let cx = draw(cx, s);
    assert!(
        cx.debug_bounds("voice-people").is_some(),
        "the AFK row lists people"
    );
    for user in [ME, ADA] {
        let row = cx.debug_bounds(row_of(user)).expect("an away person's row");
        let word = cx
            .debug_bounds(away_word(user))
            .expect("the word \"away\" on the row");
        assert!(
            word.right() <= row.right() && word.left() > row.center().x,
            "the word sits at the row's end, where the voice glyphs go"
        );
    }
    assert!(cx.debug_bounds(row_of(STRAY)).is_none());
}

#[gpui::test]
fn op_55_updates_the_afk_row_live(cx: &mut TestAppContext) {
    let s = world(Some(vec![away(ADA, 10)]));
    let cx = draw(cx, s.clone());
    assert!(cx.debug_bounds(row_of(ADA)).is_some());
    assert!(cx.debug_bounds(row_of(BOB)).is_none());
    // Bob goes away: op 55 patches the held snapshot and the shell syncs the new state.
    let mut book = AfkBook::default();
    let frame = |user: UserId, since: u64| AfkAwayFrame {
        community_id: COMMUNITY.0,
        user_id: user.0,
        since,
    };
    let mut next = s;
    let patched = book
        .frame(next.ring.afk.get(&COMMUNITY), &frame(BOB, 30))
        .expect("Bob is now away");
    next.ring.afk.insert(COMMUNITY, patched);
    resync(cx, next.clone());
    assert!(cx.debug_bounds(row_of(ADA)).is_some());
    assert!(
        cx.debug_bounds(row_of(BOB)).is_some(),
        "Bob is listed at once"
    );
    // Ada comes back (since 0): she leaves the row.
    let patched = book
        .frame(next.ring.afk.get(&COMMUNITY), &frame(ADA, 0))
        .expect("Ada is back");
    next.ring.afk.insert(COMMUNITY, patched);
    resync(cx, next);
    assert!(cx.debug_bounds(row_of(ADA)).is_none(), "Ada left the row");
    assert!(cx.debug_bounds(row_of(BOB)).is_some());
}

/// The channel list with two people away, one of them the viewer (Ada): `native/afk-row`, a GPUI-only golden.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn the_afk_row_golden() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/voice/afk-row.json");
    dilla_parity::screen::assert_native_screen(&fixture, "afk-row", |driver| {
        driver.wait_idle();
    })
    .unwrap_or_else(|e| panic!("native/afk-row differs from its golden shot: {e}"));
}
