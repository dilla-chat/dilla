//! The chat of a call beside its stage (voice room Task 3.4), in the app's window.

use std::time::Duration;

use dilla_client::features::call_chat::{CallLine, ChatRefused, ChatText, LineState};
use gpui::Modifiers;

use super::*;
use crate::screens::voice::chat::{self, Asked};

const FIELD: &str = "Message the call";
const PAUSED: &str = "Paused. Nothing is sent.";
const LONG: &str = "That is too long for the call’s chat.";
const BUSY: &str = "Earlier messages are still being sent. Try again in a moment.";
/// Under a timeout that ends at 60 s of the window's clock.
const OUT: &str = "You cannot post messages in this community until 00:01.";

/// Line `n` by person `user`, a minute after line `n - 1`.
fn line(n: u8, user: u8, text: &str) -> CallLine {
    CallLine {
        id: [n; 16],
        user: UserId([user; 16]),
        device: DeviceId([100 + user; 16]),
        text: ChatText::new(text.to_owned()),
        ts_ms: u64::from(n) * 60_000,
        state: LineState::Sent,
        log_seq: Some(u64::from(n)),
        written: None,
        may_have_gone: false,
    }
}

/// An own line that failed.
fn failed(n: u8, text: &str, may_have_gone: bool) -> CallLine {
    CallLine {
        state: LineState::Failed,
        log_seq: None,
        may_have_gone,
        ..line(n, 0, text)
    }
}

/// The viewer and Bob in Lounge's call, with `lines` in its chat.
fn chatting(lines: Vec<CallLine>) -> AppState {
    let mut s = moderated_call();
    s.voice.chat.lines = lines;
    s
}

/// The Chat button's press, wherever the keyboard is.
fn toggle(shell: &Entity<ShellView>, vcx: &mut VisualTestContext) {
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.toggle_aside(AsideKind::Chat, window, cx));
    });
    redraw(vcx);
}

fn chat_open(vcx: &mut VisualTestContext) -> bool {
    vcx.debug_bounds("call-chat").is_some()
}

/// The stage of `s`, 1240 px wide, with its chat open.
fn with_chat(cx: &mut TestAppContext, s: AppState) -> (Entity<ShellView>, &mut VisualTestContext) {
    let (shell, vcx) = stage_beside(cx);
    become_of(&shell, s, vcx);
    toggle(&shell, vcx);
    assert!(chat_open(vcx));
    (shell, vcx)
}

fn draft(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|window, cx| chat::draft_for_tests(voice::wid(window), cx))
}

fn wait(vcx: &mut VisualTestContext, ms: u64) {
    vcx.executor().advance_clock(Duration::from_millis(ms));
    vcx.run_until_parked();
}

fn press(vcx: &mut VisualTestContext, id: &'static str) {
    let at = vcx.debug_bounds(id).expect(id).center();
    vcx.simulate_click(at, Modifiers::none());
    redraw(vcx);
}

/// Whether any node's name or value holds `text`.
fn heard(vcx: &mut VisualTestContext, text: &str) -> bool {
    tree(vcx).iter().any(|(_, name, _)| name.contains(text))
}

fn named(vcx: &mut VisualTestContext, role: gpui::Role, name: &str) -> bool {
    tree(vcx).iter().any(|(r, n, _)| *r == role && n == name)
}

/// How it is read: the name and the text each keep their own direction.
fn spoken(name: &str, text: &str) -> String {
    format!("\u{2068}{name}\u{2069}: \u{2068}{text}\u{2069}")
}

#[gpui::test]
fn chat_opens_beside_the_stage_with_the_composer_focused(cx: &mut TestAppContext) {
    let (shell, vcx) = stage_beside(cx);
    become_of(&shell, chatting(Vec::new()), vcx);
    assert!(!chat_open(vcx), "closed at first");
    let tile = on_a_tile(vcx);
    toggle(&shell, vcx);
    assert!(chat_open(vcx));
    assert_eq!(on(vcx), FIELD);
    let pane = vcx.debug_bounds("call-chat").expect("the pane");
    assert_eq!(pane.size.width, gpui::Pixels::from(340.0));
    let button = vcx.debug_bounds("header-chat").expect("Chat");
    let beside = vcx.debug_bounds("header-members").expect("Members");
    assert!(button.right() <= beside.left());
    // One pane at a time; the keyboard still goes back to where it was before the first.
    members(&shell, vcx);
    assert!(!chat_open(vcx) && aside_open(vcx));
    toggle(&shell, vcx);
    assert!(chat_open(vcx) && !aside_open(vcx));
    assert_eq!(on(vcx), FIELD);
    toggle(&shell, vcx);
    assert!(!chat_open(vcx));
    assert_eq!(on(vcx), tile);
    // By its button, by the one in its head, and Escape.
    press(vcx, "header-chat");
    assert_eq!(on(vcx), FIELD);
    press(vcx, "call-chat-close");
    assert!(!chat_open(vcx));
    assert_eq!(on(vcx), tile);
    press(vcx, "header-chat");
    key(vcx, "escape");
    assert!(chat_open(vcx), "Escape leaves it open");
    assert_eq!(on(vcx), "Chat");
}

#[gpui::test]
fn under_a_narrow_stage_the_button_is_its_glyph(cx: &mut TestAppContext) {
    let (_shell, vcx) = with_chat(cx, chatting(Vec::new()));
    let width = |vcx: &mut VisualTestContext| {
        f32::from(vcx.debug_bounds("header-chat").expect("Chat").size.width)
    };
    assert!(width(vcx) > 40.0, "{}", width(vcx));
    // 1040 px less the rail, the channel list and the pane: less than 430.
    wide(vcx, 1040.0);
    assert!(chat_open(vcx));
    assert_eq!(width(vcx), 30.0);
    assert!(named(vcx, gpui::Role::Button, "Chat"));
}

#[gpui::test]
fn a_narrow_window_closes_the_chat_and_says_so(cx: &mut TestAppContext) {
    let (shell, vcx) = with_chat(cx, chatting(Vec::new()));
    wide(vcx, 1000.0);
    assert!(!chat_open(vcx));
    assert!(says(vcx, "Chat closed"));
    assert_eq!(on(vcx), "Chat");
    toggle(&shell, vcx);
    wide(vcx, 950.0);
    assert!(chat_open(vcx), "opened by hand");
}

const NOTE: &str =
    "Only people in this call, and the Bot, see this. It is gone when the call ends.";

#[gpui::test]
fn the_note_is_always_there(cx: &mut TestAppContext) {
    assert_eq!(t("callChat.note"), NOTE);
    let long = (0..60).map(|n| line(n, 1, "one more")).collect();
    let (shell, vcx) = with_chat(cx, chatting(Vec::new()));
    let at = |vcx: &mut VisualTestContext| vcx.debug_bounds("callChat.note");
    let first = at(vcx).expect("the note");
    become_of(&shell, chatting(long), vcx);
    assert_eq!(at(vcx), Some(first), "it does not scroll with the lines");
}

#[gpui::test]
fn each_state_of_the_pane(cx: &mut TestAppContext) {
    let shows = |vcx: &mut VisualTestContext, key: &'static str| vcx.debug_bounds(key).is_some();
    let (shell, vcx) = with_chat(cx, chatting(Vec::new()));
    assert!(shows(vcx, "callChat.empty"));
    // Joined after others.
    let mut late = chatting(Vec::new());
    late.voice.chat.joined_late = true;
    become_of(&shell, late, vcx);
    assert!(shows(vcx, "callChat.late") && !shows(vcx, "callChat.empty"));
    // Paused: the lines stay, nothing is typed.
    let mut paused = chatting(vec![line(1, 1, "still here")]);
    paused.voice.call.error = Some("E_HELD".into());
    become_of(&shell, paused, vcx);
    assert!(shows(vcx, "Paused. Nothing is sent."));
    assert!(heard(vcx, "still here"));
    vcx.simulate_input("no");
    assert_eq!(draft(vcx).as_deref(), Some(""));
    // Under a timeout, until 00:01 by the window's clock (0).
    let mut out = chatting(vec![line(1, 1, "still here")]);
    let mine = [(ME, 60)].into_iter().collect();
    out.people.timeouts.insert(COMMUNITY, mine);
    become_of(&shell, out, vcx);
    assert!(shows(vcx, OUT), "why, under the field");
    vcx.simulate_input("no");
    assert_eq!(draft(vcx).as_deref(), Some(""));
    // In no call.
    let mut outside = chatting(Vec::new());
    outside.voice.call = OwnCall::default();
    become_of(&shell, outside.clone(), vcx);
    assert!(shows(vcx, "callChat.join") && shows(vcx, "callChat.joinWho"));
    assert!(!shows(vcx, "call-chat-composer") && !shows(vcx, "callChat.note"));
    // Opened there, the keyboard stays on the button.
    toggle(&shell, vcx);
    press(vcx, "header-chat");
    assert!(chat_open(vcx));
    assert_eq!(on(vcx), "Chat");
}

#[gpui::test]
fn another_channel_s_stage_shows_no_line_of_the_call(cx: &mut TestAppContext) {
    let (shell, vcx) = with_chat(cx, chatting(vec![line(1, 1, "said in Lounge")]));
    assert!(heard(vcx, "said in Lounge"));
    shell.update(vcx, |s, cx| s.select(UPSTAIRS, cx));
    redraw(vcx);
    assert!(chat_open(vcx));
    assert!(vcx.debug_bounds("callChat.join").is_some());
    assert!(!heard(vcx, "said in Lounge"));
    assert!(vcx.debug_bounds("call-chat-composer").is_none());
    // What comes meanwhile is new, and no dot stands on this stage's button.
    let more = vec![line(1, 1, "said in Lounge"), line(2, 1, "and more")];
    become_of(&shell, chatting(more), vcx);
    assert!(vcx.debug_bounds("bar-button-dot").is_none());
    wait(vcx, 2_100);
    assert!(!heard(vcx, "new in chat"));
}

#[gpui::test]
fn enter_sends_and_shift_enter_is_a_new_line(cx: &mut TestAppContext) {
    let (shell, vcx) = with_chat(cx, chatting(Vec::new()));
    let asked = vcx.update(|window, cx| chat::ask_for_tests(voice::wid(window), cx));
    vcx.simulate_input("one");
    vcx.simulate_keystrokes("shift-enter");
    vcx.simulate_input("two");
    assert_eq!(draft(vcx).as_deref(), Some("one\ntwo"));
    assert!(asked.borrow().is_empty());
    vcx.simulate_keystrokes("enter");
    redraw(vcx);
    assert_eq!(*asked.borrow(), [Asked::Send("one\ntwo".into())]);
    assert_eq!(draft(vcx).as_deref(), Some(""));
    assert_eq!(on(vcx), FIELD);
    // Nothing that shows is not sent; the button sends too.
    vcx.simulate_keystrokes("enter");
    assert_eq!(asked.borrow().len(), 1);
    vcx.simulate_input("three");
    redraw(vcx);
    press(vcx, "call-chat-send");
    assert_eq!(asked.borrow().last(), Some(&Asked::Send("three".into())));
    // A line stands there while it is on its way.
    let pending = CallLine {
        state: LineState::Pending,
        log_seq: None,
        ..line(1, 0, "on its way")
    };
    become_of(&shell, chatting(vec![pending]), vcx);
    assert!(heard(vcx, "on its way"));
    assert!(vcx.debug_bounds("call-chat-failed").is_none());
}

#[gpui::test]
fn a_failed_line_says_so_and_sends_again(cx: &mut TestAppContext) {
    let (shell, vcx) = with_chat(cx, chatting(Vec::new()));
    let asked = vcx.update(|window, cx| chat::ask_for_tests(voice::wid(window), cx));
    become_of(&shell, chatting(vec![failed(1, "lost", false)]), vcx);
    wait(vcx, 1);
    assert!(says(vcx, "Not sent."), "read out");
    assert!(vcx.debug_bounds("callChat.notSent").is_some());
    let again: &'static str = Box::leak(
        format!("call-chat-again-{}{}", "64".repeat(16), "01".repeat(16)).into_boxed_str(),
    );
    let button = vcx.debug_bounds(again).expect("Send again");
    assert!(button.size.height >= gpui::Pixels::from(24.0));
    press(vcx, again);
    assert_eq!(*asked.borrow(), [Asked::Again([1; 16])]);
    // It may have been taken: other words.
    wait(vcx, 3_000);
    become_of(&shell, chatting(Vec::new()), vcx);
    become_of(&shell, chatting(vec![failed(2, "perhaps", true)]), vcx);
    wait(vcx, 1);
    assert!(says(vcx, "This may not have been sent."));
    assert!(vcx.debug_bounds("callChat.unsure").is_some());
    assert!(vcx.debug_bounds("callChat.notSent").is_none());
    // Once: not at each new state.
    wait(vcx, 3_000);
    become_of(&shell, chatting(vec![failed(2, "perhaps", true)]), vcx);
    wait(vcx, 1);
    assert!(
        !tree(vcx)
            .iter()
            .any(|(r, n, _)| *r != gpui::Role::Label && n == "This may not have been sent.")
    );
}

#[gpui::test]
fn a_long_line_is_not_sent_and_not_cut(cx: &mut TestAppContext) {
    let (_shell, vcx) = with_chat(cx, chatting(Vec::new()));
    let asked = vcx.update(|window, cx| chat::ask_for_tests(voice::wid(window), cx));
    let most = "a".repeat(640);
    vcx.simulate_input(&most);
    redraw(vcx);
    assert!(vcx.debug_bounds(LONG).is_none(), "640 may go");
    vcx.simulate_input("b");
    redraw(vcx);
    assert!(vcx.debug_bounds(LONG).is_some());
    vcx.simulate_keystrokes("enter");
    redraw(vcx);
    press(vcx, "call-chat-send");
    assert!(asked.borrow().is_empty());
    assert_eq!(draft(vcx), Some(format!("{most}b")));
}

/// The draft lives in the call: another channel and back keeps it, the call's end does not. (No code of the pane reaches
/// the preference store: it holds no client's preferences.)
#[gpui::test]
fn the_call_draft_goes_with_the_call(cx: &mut TestAppContext) {
    let (shell, vcx) = with_chat(cx, chatting(Vec::new()));
    vcx.simulate_input("half a thought");
    shell.update(vcx, |s, cx| s.select(ChannelId([2; 16]), cx));
    redraw(vcx);
    shell.update(vcx, |s, cx| s.select(VOICE, cx));
    redraw(vcx);
    assert_eq!(draft(vcx).as_deref(), Some("half a thought"));
    vcx.update(|window, cx| chat::take_focus_for_tests(voice::wid(window), window, cx));
    redraw(vcx);
    assert_eq!(on(vcx), FIELD);
    let mut left = chatting(Vec::new());
    left.voice.call = OwnCall::default();
    become_of(&shell, left, vcx);
    assert_eq!(draft(vcx), None);
    assert_eq!(on(vcx), "Chat", "the keyboard was in the field");
    // The same channel's next call.
    become_of(&shell, chatting(Vec::new()), vcx);
    assert_eq!(draft(vcx).as_deref(), Some(""));
    vcx.simulate_keystrokes("ctrl-z");
    assert_eq!(draft(vcx).as_deref(), Some(""));
}

#[gpui::test]
fn the_dot_is_the_only_unread_mark(cx: &mut TestAppContext) {
    let (shell, vcx) = stage_beside(cx);
    let lines = |n: u8| chatting((1..=n).map(|i| line(i, 1, &format!("line {i}"))).collect());
    become_of(&shell, chatting(Vec::new()), vcx);
    let dot = |vcx: &mut VisualTestContext| vcx.debug_bounds("bar-button-dot").is_some();
    assert!(!dot(vcx));
    become_of(&shell, lines(1), vcx);
    wait(vcx, 1_500);
    become_of(&shell, lines(2), vcx);
    assert!(dot(vcx));
    assert!(named(vcx, gpui::Role::Button, "Chat, 2 new"));
    wait(vcx, 1_500);
    assert!(!says(vcx, "2 new in chat"), "the burst is not over");
    wait(vcx, 600);
    assert!(says(vcx, "2 new in chat"));
    // Once, and not more often than every 10 s.
    wait(vcx, 3_000);
    assert!(!says(vcx, "2 new in chat"));
    become_of(&shell, lines(3), vcx);
    wait(vcx, 3_000);
    assert!(!says(vcx, "3 new in chat"));
    wait(vcx, 4_100);
    assert!(says(vcx, "3 new in chat"));
    // Opened, it is read; closed again, nothing is new.
    wait(vcx, 3_000);
    toggle(&shell, vcx);
    assert!(!dot(vcx));
    toggle(&shell, vcx);
    assert!(!dot(vcx));
    assert!(named(vcx, gpui::Role::Button, "Chat"));
    wait(vcx, 12_000);
    assert!(!heard(vcx, "new in chat"));
}

#[gpui::test]
fn a_blocked_person_s_lines_are_collapsed_and_not_counted(cx: &mut TestAppContext) {
    let (shell, vcx) = stage_beside(cx);
    let blocked = |lines: Vec<CallLine>| {
        let mut s = chatting(lines);
        s.blocked.insert(BOB);
        s
    };
    become_of(&shell, blocked(Vec::new()), vcx);
    let two = || blocked(vec![line(1, 1, "SECRET one"), line(2, 1, "SECRET two")]);
    become_of(&shell, two(), vcx);
    assert!(vcx.debug_bounds("bar-button-dot").is_none());
    wait(vcx, 2_100);
    assert!(!heard(vcx, "new in chat"));
    toggle(&shell, vcx);
    let more = || {
        blocked(vec![
            line(1, 1, "SECRET one"),
            line(2, 1, "SECRET two"),
            line(3, 1, "SECRET three"),
        ])
    };
    become_of(&shell, more(), vcx);
    wait(vcx, 1);
    assert!(!heard(vcx, "SECRET"));
    let collapsed = |vcx: &mut VisualTestContext| {
        let name = t("block.collapsed");
        tree(vcx).iter().filter(|(_, n, _)| n == name).count()
    };
    let rows = |vcx: &mut VisualTestContext| {
        tree(vcx)
            .iter()
            .filter(|(r, n, _)| *r == gpui::Role::Button && n == t("block.collapsed"))
            .count()
    };
    assert_eq!(rows(vcx), 1, "one for the three ({})", collapsed(vcx));
    let id: &'static str = Box::leak(
        format!("call-chat-blocked-{}{}", "65".repeat(16), "01".repeat(16)).into_boxed_str(),
    );
    press(vcx, id);
    assert_eq!(rows(vcx), 0);
    for n in ["one", "two", "three"] {
        assert!(heard(vcx, &format!("SECRET {n}")));
    }
}

#[gpui::test]
fn a_link_opens_and_breaks_anywhere(cx: &mut TestAppContext) {
    let (shell, vcx) = with_chat(cx, chatting(Vec::new()));
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_aside_width_for_tests(224.0, window, cx));
    });
    let href = format!("https://git.example/{}", "x".repeat(180));
    let text = format!("see {href} and <b>");
    become_of(&shell, chatting(vec![line(1, 1, &text)]), vcx);
    let pane = vcx.debug_bounds("call-chat").expect("the pane");
    assert_eq!(pane.size.width, gpui::Pixels::from(224.0));
    let key = format!("{}{}", "65".repeat(16), "01".repeat(16));
    let mut parts = 0;
    for row in 0..12 {
        let id: &'static str = Box::leak(format!("call-chat-link-{key}-0-{row}").into_boxed_str());
        if let Some(part) = vcx.debug_bounds(id) {
            parts += 1;
            assert!(
                part.right() <= pane.right() - gpui::Pixels::from(12.0),
                "{part:?}"
            );
        }
    }
    assert!(parts > 5, "{parts} rows of it");
    let links = tree(vcx);
    let links = links
        .iter()
        .filter(|(r, n, _)| *r == gpui::Role::Link && n.starts_with("https"));
    assert_eq!(
        links.map(|(_, n, _)| n.clone()).collect::<Vec<_>>(),
        std::slice::from_ref(&href)
    );
    let first: &'static str = Box::leak(format!("call-chat-link-{key}-0-1").into_boxed_str());
    press(vcx, first);
    assert_eq!(vcx.opened_url(), Some(href));
}

#[gpui::test]
fn full_screen_shows_no_dot(cx: &mut TestAppContext) {
    let (shell, vcx) = stage_beside(cx);
    become_of(&shell, chatting(Vec::new()), vcx);
    let tile = voice::TileKey {
        user: BOB,
        device: BOB_DEVICE,
        screen: false,
    };
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tile.clone(), window, cx));
    redraw(vcx);
    become_of(&shell, chatting(vec![line(1, 1, "hidden")]), vcx);
    wait(vcx, 2_100);
    assert!(vcx.debug_bounds("bar-button-dot").is_none());
    assert!(!heard(vcx, "new in chat"));
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tile, window, cx));
    redraw(vcx);
    assert!(vcx.debug_bounds("bar-button-dot").is_some());
}

#[gpui::test]
fn the_chat_s_names(cx: &mut TestAppContext) {
    use gpui::Role;
    let old = line(1, 1, "from before");
    let (shell, vcx) = with_chat(cx, chatting(vec![old.clone()]));
    for (role, name) in [
        (Role::Complementary, "call chat"),
        (Role::Log, "call chat"),
        (Role::Button, "close chat"),
        (Role::Button, "send"),
        (Role::MultilineTextInput, FIELD),
    ] {
        assert!(named(vcx, role, name), "{role:?} {name}: {:?}", tree(vcx));
    }
    let before = "\u{2068}Person 1\u{2069}, 00:01: \u{2068}from before\u{2069}";
    assert!(named(vcx, Role::Article, before), "{:?}", tree(vcx));
    wait(vcx, 2_000);
    let read = spoken("Person 1", "from before");
    assert!(!says(vcx, &read), "an old line is not read out");
    // New ones are, the own one is not.
    let lines = vec![old, line(2, 1, "hello"), line(3, 0, "mine")];
    become_of(&shell, chatting(lines.clone()), vcx);
    wait(vcx, 1);
    let read = spoken("Person 1", "hello");
    assert!(says(vcx, &read), "{:?}", tree(vcx));
    wait(vcx, 1_600);
    assert!(!says(vcx, &read), "nothing of it stays");
    // Too many at once are counted.
    let many = (4..9).map(|n| line(n, 1, "again"));
    become_of(
        &shell,
        chatting(lines.into_iter().chain(many).collect()),
        vcx,
    );
    wait(vcx, 1_000);
    assert!(says(vcx, "5 new in chat"));
    // The log is no Tab stop: from the close button straight to the field.
    let mut stops = Vec::new();
    for _ in 0..3 {
        key(vcx, "shift-tab");
        stops.push(on(vcx));
        if stops.last().is_some_and(|s| s == "close chat") {
            break;
        }
    }
    assert_eq!(stops, ["close chat"]);
}

/// A line of 640 line breaks does not fill the pane; what is left can be seen.
#[gpui::test]
fn a_high_line_is_capped_until_it_is_opened(cx: &mut TestAppContext) {
    let high = "a\n".repeat(300);
    let (_shell, vcx) = with_chat(cx, chatting(vec![line(1, 1, high.trim_end())]));
    let key = format!("{}{}", "65".repeat(16), "01".repeat(16));
    let row: &'static str = Box::leak(format!("call-chat-line-{key}").into_boxed_str());
    let more: &'static str = Box::leak(format!("call-chat-more-{key}").into_boxed_str());
    let height = |vcx: &mut VisualTestContext| {
        f32::from(vcx.debug_bounds(row).expect("the line").size.height)
    };
    let low = height(vcx);
    assert!(low < 300.0, "{low}");
    assert!(named(vcx, gpui::Role::Button, "Show more"));
    press(vcx, more);
    assert!(height(vcx) > 5_000.0);
}

/// Neither a name nor a line turns the direction of what stands after it.
#[gpui::test]
fn a_line_keeps_its_direction_to_itself(cx: &mut TestAppContext) {
    let mut s = chatting(vec![line(1, 1, "a\u{202E}b\u{2028}c")]);
    let bob = &mut s.members.get_mut(&COMMUNITY).expect("members")[1];
    bob.display = "Bo\u{202E}b".into();
    let (_shell, vcx) = with_chat(cx, s);
    let row = "\u{2068}Bob\u{2069}, 00:01: \u{2068}ab c\u{2069}";
    assert!(named(vcx, gpui::Role::Article, row), "{:?}", tree(vcx));
}

/// What comes while another screen is in the shell's place is new when the shell is back.
#[gpui::test]
fn off_the_shell_a_line_is_not_read(cx: &mut TestAppContext) {
    let (app, shell, vcx) = open_app(cx, chatting(Vec::new()), None);
    vcx.update(|window, _| window.activate_window());
    wide(vcx, 1240.0);
    toggle(&shell, vcx);
    app.update_in(vcx, |a, window, cx| {
        a.open_route(&Route::Settings(None), window, cx)
    });
    redraw(vcx);
    become_of(&shell, chatting(vec![line(1, 1, "while away")]), vcx);
    wait(vcx, 2_100);
    assert!(!heard(vcx, "while away"));
    let unread = vcx.update(|window, cx| chat::news(voice::wid(window), cx).new);
    assert_eq!(unread, 1);
}

/// What a call's chat holds when the call begins is old, also with the pane open.
#[gpui::test]
fn only_lines_that_come_later_are_read(cx: &mut TestAppContext) {
    let mut outside = chatting(Vec::new());
    outside.voice.call = OwnCall::default();
    let (shell, vcx) = with_chat(cx, outside);
    become_of(&shell, chatting(vec![line(1, 1, "old")]), vcx);
    wait(vcx, 1);
    assert!(!says(vcx, &spoken("Person 1", "old")));
    let both = vec![line(1, 1, "old"), line(2, 1, "new")];
    become_of(&shell, chatting(both), vcx);
    wait(vcx, 1);
    assert!(says(vcx, &spoken("Person 1", "new")));
    // Another call takes this one's place, with the pane open.
    wait(vcx, 2_000);
    let mut next = chatting(vec![line(3, 1, "said there")]);
    next.voice.call.call_id = Some([77; 16]);
    become_of(&shell, next, vcx);
    wait(vcx, 1);
    assert!(!heard(vcx, &spoken("Person 1", "said there")));
}

/// New lines leave a reader who scrolled up where they are; at the end the log follows.
#[gpui::test]
fn the_log_stays_at_its_end_unless_it_is_scrolled(cx: &mut TestAppContext) {
    let many = |n: u8| chatting((1..=n).map(|i| line(i, 1, &format!("line {i}"))).collect());
    let (shell, vcx) = with_chat(cx, many(100));
    let shown = |vcx: &mut VisualTestContext, n: u8| {
        tree(vcx).iter().any(|(r, name, _)| {
            *r == gpui::Role::Article && name.contains(&format!("line {n}\u{2069}"))
        })
    };
    assert!(
        shown(vcx, 100) && !shown(vcx, 1),
        "only what is in sight is drawn"
    );
    become_of(&shell, many(101), vcx);
    assert!(shown(vcx, 101));
    for _ in 0..3 {
        vcx.simulate_keystrokes("pageup");
        redraw(vcx);
    }
    assert!(!shown(vcx, 101));
    let seen: Vec<u8> = (1..=101).filter(|n| shown(vcx, *n)).collect();
    become_of(&shell, many(102), vcx);
    let after: Vec<u8> = (1..=102).filter(|n| shown(vcx, *n)).collect();
    assert_eq!(seen, after);
}

/// Ctrl+Shift+T is the left button's: the chat beside a stage, the threads in a text channel. A second press closes and
/// gives the keyboard back.
#[gpui::test]
fn ctrl_shift_t_opens_the_left_button_s_pane(cx: &mut TestAppContext) {
    let press = |vcx: &mut VisualTestContext| key(vcx, "ctrl-shift-t");
    let (shell, vcx) = stage_beside(cx);
    become_of(&shell, chatting(Vec::new()), vcx);
    let tile = on_a_tile(vcx);
    press(vcx);
    assert!(chat_open(vcx));
    assert_eq!(on(vcx), FIELD);
    press(vcx);
    assert!(!chat_open(vcx));
    assert_eq!(on(vcx), tile);
    // Held down it acts once.
    for _ in 0..3 {
        vcx.simulate_keystrokes("ctrl-shift-t");
    }
    press(vcx);
    assert!(chat_open(vcx));
    // From the chat to the members and back, by their keys.
    key(vcx, "ctrl-shift-p");
    assert!(!chat_open(vcx) && aside_open(vcx));
    press(vcx);
    assert!(chat_open(vcx) && !aside_open(vcx));
    press(vcx);
    assert_eq!(on(vcx), tile);
    // A text channel.
    shell.update(vcx, |s, cx| s.select(ChannelId([2; 16]), cx));
    redraw(vcx);
    let composer = vcx.update(|window, cx| {
        let field = shell.read(cx).composer_focus(cx);
        window.focus(&field, cx);
        field
    });
    redraw(vcx);
    let threads = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            let ctx = shell.read(cx).slot_cx();
            crate::screens::threads::is_open(&ctx, voice::wid(window), cx)
        })
    };
    let typing = |vcx: &mut VisualTestContext| vcx.update(|window, _| composer.is_focused(window));
    let inside = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            let focused = window.focused(cx);
            focused.is_some_and(|f| crate::screens::threads::holds(&f, window))
        })
    };
    assert!(typing(vcx) && !inside(vcx));
    press(vcx);
    assert!(threads(vcx));
    assert!(inside(vcx) && !typing(vcx), "the pane has the keyboard");
    // From inside the pane.
    press(vcx);
    assert!(!threads(vcx));
    assert!(typing(vcx), "back in the composer");
    // With the keyboard elsewhere meanwhile.
    press(vcx);
    vcx.update(|window, cx| window.focus(&composer, cx));
    redraw(vcx);
    press(vcx);
    assert!(!threads(vcx) && typing(vcx), "it stays");
    // Outside a server.
    shell.update(vcx, |s, cx| s.navigate(Route::Dms, cx));
    redraw(vcx);
    press(vcx);
    assert!(!threads(vcx) && !chat_open(vcx));
}

#[gpui::test]
fn a_persons_own_chord_wins_over_chat(cx: &mut TestAppContext) {
    an_own_chord_wins(["ctrl-shift-t", "cmd-shift-t"], chat_open, cx);
}

/// Mention in the menu of a tile, of a row beside the stage, and of a person in the sidebar while another channel is open:
/// the chat opens with the name at the end of what was typed, and nothing is sent.
#[gpui::test]
fn mention_opens_the_chat_with_the_name_in_it(cx: &mut TestAppContext) {
    let (shell, vcx) = stage_beside(cx);
    become_of(&shell, chatting(Vec::new()), vcx);
    let asked = vcx.update(|window, cx| chat::ask_for_tests(voice::wid(window), cx));
    let tile = bobs_tile(vcx);
    right_click(tile, vcx);
    press_item("menu-item-mention", vcx);
    assert!(chat_open(vcx));
    assert_eq!(on(vcx), FIELD);
    let name = draft(vcx).expect("the field");
    assert!(
        name.starts_with('@') && name.ends_with(' ') && name.len() > 2,
        "{name}"
    );
    // The caret is behind it.
    vcx.simulate_input("look");
    assert_eq!(draft(vcx), Some(format!("{name}look")));
    // Closed, the keyboard is where the menu was opened.
    toggle(&shell, vcx);
    assert_eq!(on(vcx), "Person 1");
    // From a row, whose list the chat replaces.
    members(&shell, vcx);
    menu_of_bobs_row(vcx);
    press_item("menu-item-mention", vcx);
    assert!(chat_open(vcx) && !aside_open(vcx));
    assert_eq!(on(vcx), FIELD);
    assert_eq!(draft(vcx), Some(format!("{name}look {name}")));
    // From the sidebar.
    toggle(&shell, vcx);
    shell.update(vcx, |s, cx| s.select(UPSTAIRS, cx));
    redraw(vcx);
    let row: &'static str = Box::leak(format!("voice-person-row-{}", BOB.hex()).into_boxed_str());
    let row = vcx
        .debug_bounds(row)
        .expect("Bob's row in the sidebar")
        .center();
    right_click(row, vcx);
    press_item("menu-item-mention", vcx);
    assert!(chat_open(vcx));
    assert_eq!(on(vcx), FIELD);
    assert_eq!(draft(vcx), Some(format!("{name}look {name}{name}")));
    assert!(asked.borrow().is_empty(), "nothing is sent");
}

/// From a tile that fills the window: the stage comes back, or its chat would stand unseen.
#[gpui::test]
fn mention_leaves_full_screen(cx: &mut TestAppContext) {
    let (shell, vcx) = stage_beside(cx);
    become_of(&shell, chatting(Vec::new()), vcx);
    let tile = voice::TileKey {
        user: BOB,
        device: BOB_DEVICE,
        screen: false,
    };
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tile, window, cx));
    redraw(vcx);
    vcx.update(|window, cx| chat::mention(voice::wid(window), "bob", window, cx));
    redraw(vcx);
    assert!(vcx.update(|window, cx| voice::fullscreen_tile(voice::wid(window), cx).is_none()));
    assert!(chat_open(vcx));
    assert_eq!(on(vcx), FIELD);
}

/// A long name gives way to its time, and "Send again" stands in the pane, at the narrowest pane too.
#[gpui::test]
fn a_row_keeps_to_the_pane(cx: &mut TestAppContext) {
    let mut s = chatting(vec![line(1, 1, "hi"), failed(2, "not gone", true)]);
    let people = s.members.get_mut(&COMMUNITY).expect("members");
    let bob = people.iter_mut().find(|m| m.user_id == BOB).expect("Bob");
    bob.display = "Maximiliana-Alexandrina von Hohenzollern-Sigmaringen the Elder".into();
    let (shell, vcx) = with_chat(cx, s.clone());
    let again = |vcx: &mut VisualTestContext| {
        let id = hex_of(2, 0);
        let id: &'static str = Box::leak(format!("call-chat-again-{id}").into_boxed_str());
        vcx.debug_bounds(id).expect("Send again")
    };
    for width in [340.0, 224.0] {
        shell.update_in(vcx, |s, window, cx| {
            s.set_aside_width_for_tests(width, window, cx)
        });
        redraw(vcx);
        let pane = vcx.debug_bounds("call-chat").expect("the pane");
        assert_eq!(pane.size.width, gpui::px(width));
        assert!(
            again(vcx).right() <= pane.right(),
            "{width}: {:?}",
            again(vcx)
        );
        become_of(&shell, chatting_as(&s, vec![line(1, 1, "hi")]), vcx);
        let time = vcx.debug_bounds("thread-row-time").expect("the time");
        assert!(
            time.right() <= pane.right(),
            "{width}: {time:?} in {pane:?}"
        );
        become_of(&shell, s.clone(), vcx);
    }
}

/// `s` with other lines in its chat.
fn chatting_as(s: &AppState, lines: Vec<CallLine>) -> AppState {
    let mut s = s.clone();
    s.voice.chat.lines = lines;
    s
}

/// The key of line `n` by person `user` in the ids of what is drawn of it.
fn hex_of(n: u8, user: u8) -> String {
    let id = format!("{n:02x}").repeat(16);
    format!("{}{id}", format!("{:02x}", 100 + user).repeat(16))
}

/// While nothing can be sent, "Send again" is dimmed, a press says why, and the words stand at the field, whatever is typed
/// in it.
#[gpui::test]
fn send_again_never_does_nothing_in_silence(cx: &mut TestAppContext) {
    let (shell, vcx) = with_chat(cx, chatting(vec![failed(1, "not gone", false)]));
    let asked = vcx.update(|window, cx| chat::ask_for_tests(voice::wid(window), cx));
    let id: &'static str = Box::leak(format!("call-chat-again-{}", hex_of(1, 0)).into_boxed_str());
    let there =
        |vcx: &mut VisualTestContext, words: &'static str| vcx.debug_bounds(words).is_some();
    assert!(!dimmed(vcx));
    vcx.simulate_input("a draft");
    let mut paused = chatting(vec![failed(1, "not gone", false)]);
    paused.voice.call.error = Some("E_HELD".into());
    let mut out = chatting(vec![failed(1, "not gone", false)]);
    out.people.timeouts.insert(COMMUNITY, [(ME, 60)].into());
    let waiting = (2..=9).map(|n| CallLine {
        state: LineState::Pending,
        ..failed(n, "on its way", false)
    });
    let lines = std::iter::once(failed(1, "not gone", false)).chain(waiting);
    let busy = chatting(lines.collect());
    for (state, words) in [(paused, PAUSED), (out, OUT), (busy, BUSY)] {
        become_of(&shell, state, vcx);
        assert_eq!(draft(vcx).as_deref(), Some("a draft"));
        assert!(there(vcx, words), "{words}");
        assert!(dimmed(vcx), "{words}");
        press(vcx, id);
        assert!(says(vcx, words), "{words}");
        assert!(asked.borrow().is_empty(), "{words}");
        wait(vcx, 2_000);
    }
    // A draft that is too long hides it no more than another.
    vcx.update(|window, cx| chat::take_focus_for_tests(voice::wid(window), window, cx));
    vcx.simulate_input(&"a".repeat(640));
    redraw(vcx);
    assert_eq!(draft(vcx).map(|d| d.len()), Some(647));
    assert!(there(vcx, BUSY) && !there(vcx, LONG));
    become_of(&shell, chatting(vec![failed(1, "not gone", false)]), vcx);
    assert!(!dimmed(vcx) && !there(vcx, BUSY) && there(vcx, LONG));
    press(vcx, id);
    assert_eq!(*asked.borrow(), [Asked::Again([1; 16])]);
}

/// Whether the field says that a timeout lasts, as last drawn.
fn out(vcx: &mut VisualTestContext) -> bool {
    vcx.update(|window, cx| chat::is_off_for_tests(voice::wid(window), cx))
}

/// Whether "Send again" is there and dimmed.
fn dimmed(vcx: &mut VisualTestContext) -> bool {
    vcx.update(|window, _| window.activate_a11y_for_test());
    redraw(vcx);
    vcx.update(|window, _| {
        let tree = window.a11y_tree_update().expect("a tree");
        let mut nodes = tree.nodes.iter();
        let again = nodes.find(|(_, n)| n.label() == Some("Send again"));
        again.expect("Send again").1.is_disabled()
    })
}

/// The own timeout ends at `ends`, and the instance's clock is `ahead_s` ahead of this computer's, which says `now`. The
/// client answers `answer` to what is sent.
fn timed_out(
    cx: &mut TestAppContext,
    (now, ahead_s, ends): (u64, i64, u64),
    answer: Option<ChatRefused>,
) -> &mut VisualTestContext {
    let mut s = chatting(vec![failed(1, "not gone", false)]);
    s.people.timeouts.insert(COMMUNITY, [(ME, ends)].into());
    let (shell, vcx) = stage_beside(cx);
    vcx.update(|window, cx| {
        let w = voice::wid(window);
        chat::ask_for_tests(w, cx);
        chat::answer_for_tests(w, ahead_s, answer, cx);
    });
    shell.update(vcx, |s, cx| s.set_clock_for_tests(now, cx));
    become_of(&shell, s, vcx);
    toggle(&shell, vcx);
    vcx
}

/// A timeout ends by the instance's clock, whatever this computer's says.
#[gpui::test]
fn a_timeout_ends_by_the_instance_s_clock(cx: &mut TestAppContext) {
    // This computer says 03:00. (How far the instance is ahead of it, when the timeout ends, whether it lasts.)
    for (ahead_s, ends, lasts) in [
        (0, 10_830, true),
        (0, 10_770, false),
        // An hour ahead: the instance says 02:00.
        (-3_600, 7_230, true),
        (-3_600, 7_170, false),
        // An hour behind: it says 04:00.
        (3_600, 14_430, true),
        (3_600, 14_370, false),
    ] {
        let vcx = timed_out(cx, (10_800, ahead_s, ends), None);
        assert_eq!(dimmed(vcx), lasts, "{ahead_s} {ends}");
        assert_eq!(on(vcx) == FIELD, !lasts, "{ahead_s} {ends}");
        vcx.simulate_input("hi");
        let typed = if lasts { "" } else { "hi" };
        assert_eq!(draft(vcx).as_deref(), Some(typed), "{ahead_s} {ends}");
    }
}

/// The client refuses for a timeout or a pause that is over for this window: it is read out, for Send again and for Enter,
/// and does not stay at a field that is open.
#[gpui::test]
fn a_refusal_is_said_and_goes_with_its_cause(cx: &mut TestAppContext) {
    for (why, words) in [(ChatRefused::TimedOut, OUT), (ChatRefused::Paused, PAUSED)] {
        let vcx = timed_out(cx, (61, 0, 60), Some(why));
        assert!(!dimmed(vcx) && vcx.debug_bounds(OUT).is_none());
        let id: &'static str =
            Box::leak(format!("call-chat-again-{}", hex_of(1, 0)).into_boxed_str());
        press(vcx, id);
        assert!(says(vcx, words), "read out");
        assert!(vcx.debug_bounds(words).is_none(), "{words}");
        wait(vcx, 2_000);
        vcx.update(|window, cx| chat::take_focus_for_tests(voice::wid(window), window, cx));
        vcx.simulate_input("supper");
        key(vcx, "enter");
        assert!(
            says(vcx, words) && vcx.debug_bounds(words).is_none(),
            "{words}"
        );
        assert_eq!(draft(vcx).as_deref(), Some("supper"));
    }
}

/// The field opens when the timeout is over, also when it was made shorter or the instance's clock was learned meanwhile.
#[gpui::test]
fn the_field_opens_when_the_timeout_is_over(cx: &mut TestAppContext) {
    // (When it ends after all, how far the instance's clock turns out to be ahead.)
    for (ends, ahead_s) in [(700, 0), (160, 0), (700, 540)] {
        let mut s = chatting(vec![]);
        s.people.timeouts.insert(COMMUNITY, [(ME, 700)].into());
        let (shell, vcx) = stage_beside(cx);
        shell.update(vcx, |s, cx| s.set_clock_for_tests(100, cx));
        become_of(&shell, s.clone(), vcx);
        toggle(&shell, vcx);
        assert!(vcx.debug_bounds(FIELD).is_some() && out(vcx));
        s.people.timeouts.insert(COMMUNITY, [(ME, ends)].into());
        let learned = |ahead_s, vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| chat::answer_for_tests(voice::wid(window), ahead_s, None, cx));
        };
        learned(ahead_s, vcx);
        become_of(&shell, s, vcx);
        let left = 600 - (700 - ends) as i64 - ahead_s;
        wait(vcx, (left as u64 - 2) * 1000);
        assert!(out(vcx), "{ends} {ahead_s}");
        // The clocks go on with the time; nothing draws the window but its own timer.
        learned(ahead_s + left, vcx);
        wait(vcx, 4_000);
        assert!(!out(vcx), "{ends} {ahead_s}");
    }
}

/// The words go when the lines have gone.
#[gpui::test]
fn busy_is_said_as_long_as_it_is_true(cx: &mut TestAppContext) {
    let waiting = |n: u8| {
        let lines = (1..=n).map(|n| CallLine {
            state: LineState::Pending,
            ..failed(n, "on its way", false)
        });
        chatting(lines.collect())
    };
    let (shell, vcx) = with_chat(cx, waiting(8));
    vcx.update(|window, cx| {
        let w = voice::wid(window);
        chat::ask_for_tests(w, cx);
        chat::answer_for_tests(w, 0, Some(ChatRefused::Busy), cx);
    });
    vcx.simulate_input("supper");
    key(vcx, "enter");
    assert!(says(vcx, BUSY) && vcx.debug_bounds(BUSY).is_some());
    become_of(&shell, waiting(7), vcx);
    assert!(vcx.debug_bounds(BUSY).is_none());
    assert_eq!(draft(vcx).as_deref(), Some("supper"));
}

/// The button and the row that is opened go: the keyboard is in the field then, not lost.
#[gpui::test]
fn the_keyboard_stays_in_the_pane(cx: &mut TestAppContext) {
    let mut s = chatting(vec![line(1, 1, "SECRET"), failed(2, "not gone", false)]);
    s.blocked.insert(BOB);
    let (_, vcx) = with_chat(cx, s);
    vcx.update(|window, cx| chat::ask_for_tests(voice::wid(window), cx));
    for name in [t("block.collapsed"), "Send again"] {
        for _ in 0..12 {
            if on(vcx) == name {
                break;
            }
            key(vcx, "shift-tab");
        }
        assert_eq!(on(vcx), name);
        key(vcx, "enter");
        assert_eq!(on(vcx), FIELD, "{name}");
    }
}

/// An own line that failed while the pane was closed: a triangle, beside the dot for new lines, and the button's name says
/// it, until the pane is opened.
#[gpui::test]
fn a_line_that_failed_unseen_is_marked(cx: &mut TestAppContext) {
    let (shell, vcx) = stage_beside(cx);
    let pending = CallLine {
        state: LineState::Pending,
        ..failed(2, "supper", false)
    };
    become_of(&shell, chatting(vec![pending]), vcx);
    let marks = |vcx: &mut VisualTestContext| {
        ["bar-button-dot", "bar-button-warning"].map(|m| vcx.debug_bounds(m).is_some())
    };
    assert_eq!(marks(vcx), [false, false]);
    become_of(&shell, chatting(vec![failed(2, "supper", false)]), vcx);
    wait(vcx, 1);
    assert_eq!(marks(vcx), [false, true]);
    let unsent = "Chat, one of your lines may not have been sent";
    assert!(named(vcx, gpui::Role::Button, unsent));
    let read_out = |(r, n, _): &(gpui::Role, String, bool)| *r != gpui::Role::Button && n == unsent;
    assert!(tree(vcx).iter().any(read_out));
    // Beside a new one.
    let both = vec![line(1, 1, "hi"), failed(2, "supper", true)];
    become_of(&shell, chatting(both), vcx);
    assert_eq!(marks(vcx), [true, true]);
    let name = "Chat, 1 new, one of your lines may not have been sent";
    assert!(named(vcx, gpui::Role::Button, name));
    // Sent after all.
    become_of(&shell, chatting(vec![line(2, 0, "supper")]), vcx);
    assert_eq!(marks(vcx), [false, false]);
    become_of(&shell, chatting(vec![failed(3, "supper", false)]), vcx);
    assert_eq!(marks(vcx), [false, true]);
    // Opened, it is seen.
    toggle(&shell, vcx);
    assert_eq!(marks(vcx), [false, false]);
    toggle(&shell, vcx);
    assert_eq!(marks(vcx), [false, false]);
    assert!(named(vcx, gpui::Role::Button, "Chat"));
}

/// Two lines that fail at once, each in its own way: both are said.
#[gpui::test]
fn each_way_to_fail_is_read_out(cx: &mut TestAppContext) {
    let (shell, vcx) = with_chat(cx, chatting(Vec::new()));
    let both = vec![failed(1, "one", false), failed(2, "two", true)];
    become_of(&shell, chatting(both), vcx);
    wait(vcx, 1);
    let alert = |vcx: &mut VisualTestContext, words: &str| {
        tree(vcx).iter().filter(|(_, n, _)| n == words).count() > 0
    };
    let first = alert(vcx, "Not sent.");
    wait(vcx, 1_100);
    assert!(first && alert(vcx, "This may not have been sent."));
}
