//! Connection statistics Task 6 (spec `2026-12-18-connection-stats-design.md`, "The bars as a button"): the voice panel's
//! signal bars are their own button (`voice-dock-bars`, "Connection details"), the details tooltip moved onto them with a
//! "Press for more" line, and the status block keeps opening the call.
//!
//! The rig is the soundboard tests': a `TestAppContext` window with the sidebar's column (the voice panel), reduced motion
//! on (the test clock never moves an entrance), the call seeded as the shipping client publishes it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::calls::CallPhase;
use dilla_client::state::soundboard::{Catalog, SoundEntry};
use dilla_client::state::voice::{OwnCall, VoiceParticipant, flags};
use dilla_client::state::{
    AppState, Channel, ChannelGroupState, ChannelId, Community, CommunityId, DeviceId, UserId,
};
use dilla_desktop::router::Route;
use dilla_desktop::screens::soundboard::{self as sb, TestSounds};
use dilla_desktop::screens::voice;
use dilla_desktop::screens::voice::conn::{ConnSnapshot, MicLine, VideoLine};
use dilla_desktop::screens::voice::session::{Command, MediaSession};
use dilla_desktop::screens::voice::stats::model;
use dilla_desktop::strings::{t, tf};
use dilla_desktop_ui::components::tooltip::SHOW_DELAY;
use dilla_desktop_ui::tokens::motion;
use dilla_media::room::{IceCandidateType, LinkPath, LinkProtocol};
use dilla_media::{Limitation, ShareKind};
use gpui::{
    Context, InteractiveElement, IntoElement, KeyDownEvent, Keystroke, Modifiers, ParentElement,
    Render, Styled, TestAppContext, VisualTestContext, Window, WindowId, div,
};
use std::time::Duration;

const VOICE: ChannelId = ChannelId([9; 16]);
const COMMUNITY: CommunityId = CommunityId([1; 16]);
const ME: UserId = UserId([0; 16]);

/// This device in a call in Harbour's Lounge, its link read: 23 ms, no loss, 32 up and 48 down.
fn state() -> AppState {
    let mut s = AppState::default();
    s.account.user_id = Some(ME);
    s.account.device_id = Some(DeviceId([100; 16]));
    s.communities.push(Community {
        id: COMMUNITY,
        name: "Harbour".into(),
        owner: ME,
        policy_version: 0,
    });
    s.channels.push(Channel {
        id: VOICE,
        community_id: COMMUNITY,
        kind: 1,
        mode: 0,
        name: "Lounge".into(),
        topic: String::new(),
        parent_id: None,
        position: 0,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::Unsupported,
        private: false,
    });
    s.voice.place(
        VOICE,
        Some(VOICE.0),
        vec![VoiceParticipant {
            user_id: ME,
            device_id: DeviceId([100; 16]),
            flags: flags::IN_CALL,
            own: true,
        }],
    );
    s.voice.call = OwnCall {
        phase: CallPhase::In,
        channel: Some(VOICE),
        community: Some(COMMUNITY),
        call_id: Some(VOICE.0),
        ping_ms: Some(23),
        loss_pct: Some(0.0),
        rate_kbps: Some((32, 48)),
        ..OwnCall::default()
    };
    s.soundboard.catalogs.insert(
        COMMUNITY,
        Catalog {
            entries: vec![SoundEntry {
                asset: dilla_client::features::soundboard::AssetId([1; 16]),
                name: "airhorn".to_owned(),
                icon: "megaphone".to_owned(),
                duration_ms: 2_000,
                uploader: ME,
                suffix: 0,
                cached: true,
                bad: false,
                favourite: false,
            }],
            complete: true,
            live_refs: 1,
        },
    );
    s
}

/// A calm read: jitter 12 ms, three pings, a direct path, no hint.
fn calm() -> ConnSnapshot {
    ConnSnapshot {
        jitter_ms: Some(12),
        pings: vec![20, 23, 25],
        mic: Some(MicLine {
            mime: "audio/opus".into(),
            clock_hz: 48_000,
            kbps: Some(32),
            packets_sent: 14_210,
            remote_lost: Some(0),
        }),
        receiving_kbps: Some(64),
        people: 2,
        path: Some(LinkPath {
            candidate: IceCandidateType::Host,
            protocol: LinkProtocol::Udp,
            relay: None,
        }),
        ..ConnSnapshot::default()
    }
}

/// An uneven read: jitter 41 ms (the hint says so), three reconnects.
fn uneven() -> ConnSnapshot {
    ConnSnapshot {
        jitter_ms: Some(41),
        pings: vec![44, 120, 248, 302],
        reconnects: 3,
        ..calm()
    }
}

/// The sidebar's column: the voice panel at the sidebar's width, Tab moves the focus.
struct Host(gpui::FocusHandle);

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.0)
            .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &dilla_desktop::screens::FocusPrevious, window, cx| {
                window.focus_prev(cx)
            })
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .child(
                div()
                    .w(gpui::px(244.0))
                    .flex()
                    .flex_col()
                    .children(voice::dock(|_, _, _| None, window, cx)),
            )
    }
}

struct Rig<'a> {
    vcx: &'a mut VisualTestContext,
    w: WindowId,
    opened: Rc<RefCell<Vec<Route>>>,
    session: Rc<MediaSession>,
}

fn rig(cx: &mut TestAppContext, reduced: bool) -> Rig<'_> {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(reduced));
    let (host, vcx) = cx.add_window_view(|_, cx| Host(cx.focus_handle()));
    // The window's own focus is the host's (not a Tab stop), so a key reaches the Tab action as in the shell.
    let handle = host.read_with(vcx, |h, _| h.0.clone());
    vcx.update(|window, cx| handle.focus(window, cx));
    let w = vcx.update(|window, _| voice::wid(window));
    let opened: Rc<RefCell<Vec<Route>>> = Rc::default();
    let record = opened.clone();
    vcx.update(|_, cx| {
        voice::set_open_route(w, Rc::new(move |r, _| record.borrow_mut().push(r)), cx);
    });
    // A recording media session: what the UI asks of its media is seen in `sent()`, and a test sets the 1 s read.
    let session = Rc::new(MediaSession::recording());
    let kept = session.clone();
    vcx.update(|_, cx| {
        voice::set_test_session(w, kept, cx);
        sb::set_test_sounds(w, Rc::new(TestSounds::default()), cx);
    });
    let mut r = Rig {
        vcx,
        w,
        opened,
        session,
    };
    r.put(state());
    r
}

impl Rig<'_> {
    fn put(&mut self, s: AppState) {
        let w = self.w;
        self.vcx.update(|window, cx| {
            voice::sync(w, Arc::new(s), None, cx);
            window.refresh();
        });
        self.vcx.run_until_parked();
    }

    fn redraw(&mut self) {
        self.vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.vcx.run_until_parked();
    }

    fn later(&mut self, by: std::time::Duration) {
        self.vcx.executor().advance_clock(by);
        self.redraw();
    }

    fn has(&mut self, id: &'static str) -> bool {
        self.vcx.debug_bounds(id).is_some()
    }

    fn bounds(&mut self, id: &'static str) -> gpui::Bounds<gpui::Pixels> {
        self.vcx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} is drawn"))
    }

    fn click(&mut self, id: &'static str) {
        let at = self.bounds(id).center();
        self.vcx.simulate_click(at, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn press(&mut self, keys: &str) {
        self.vcx.simulate_keystrokes(keys);
        self.vcx.run_until_parked();
        self.redraw();
    }

    fn hover(&mut self, id: &'static str) {
        let at = self.bounds(id).center();
        self.vcx.simulate_mouse_move(at, None, Modifiers::none());
        self.later(SHOW_DELAY);
    }

    /// The newest 1 s read the popover shows.
    fn snap(&mut self, s: ConnSnapshot) {
        self.session.set_conn_snapshot(Some(s));
        self.redraw();
    }

    /// The `ConnStats` commands the UI sent so far, in order (`true` opens the 1 s read, `false` stops it).
    fn reads(&mut self) -> Vec<bool> {
        self.session
            .sent()
            .into_iter()
            .filter_map(|c| match c {
                Command::ConnStats(on) => Some(on),
                _ => None,
            })
            .collect()
    }

    /// Every command the UI sent so far, as words: the 1 s read on or off, the forget a leave sends, anything else.
    fn raw(&mut self) -> Vec<&'static str> {
        self.session
            .sent()
            .into_iter()
            .map(|c| match c {
                Command::ConnStats(true) => "on",
                Command::ConnStats(false) => "off",
                Command::Forget => "forget",
                _ => "other",
            })
            .collect()
    }

    /// A click on the bars: opens the statistics, and the focus moves into them.
    fn open_stats(&mut self) {
        self.click("voice-dock-bars");
        self.redraw();
        self.redraw();
        assert!(self.open(), "the statistics opened");
        assert!(self.has("voice-stats"), "and are drawn");
    }

    fn focused_name(&mut self) -> Option<String> {
        self.tree()
            .focused()
            .and_then(|n| n.name().map(str::to_owned))
    }

    fn key_down(&mut self, key: &'static str, is_held: bool) {
        self.vcx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held,
            prefer_character_input: false,
        });
        self.vcx.run_until_parked();
        self.redraw();
    }

    fn open(&mut self) -> bool {
        let w = self.w;
        self.vcx.update(|_, cx| voice::stats::is_open(w, cx))
    }

    /// The window's accessibility tree, in-process (bounds in logical px).
    fn tree(&mut self) -> dilla_parity::a11y::Tree {
        use gpui::accesskit::Action;
        self.vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.vcx.run_until_parked();
        self.vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scale = f64::from(window.scale_factor());
            let update = window
                .a11y_tree_update()
                .expect("a frame with accessibility on");
            dilla_parity::a11y::Tree {
                root: update.tree.as_ref().map(|t| t.root.0),
                focus: update.focus.0,
                nodes: update
                    .nodes
                    .iter()
                    .map(|(id, n)| dilla_parity::a11y::Node {
                        id: id.0,
                        role: format!("{:?}", n.role()),
                        label: n.label().map(str::to_owned),
                        value: n.value().map(str::to_owned),
                        description: None,
                        placeholder: None,
                        children: n.children().iter().map(|c| c.0).collect(),
                        bounds: n.bounds().map(|r| {
                            [
                                r.x0 / scale,
                                r.y0 / scale,
                                (r.x1 - r.x0) / scale,
                                (r.y1 - r.y0) / scale,
                            ]
                        }),
                        click: n.supports_action(Action::Click),
                        focus: n.supports_action(Action::Focus),
                        modal: n.is_modal(),
                        live: None,
                        toggled: None,
                        selected: n.is_selected(),
                        expanded: n.is_expanded(),
                        disabled: n.is_disabled(),
                    })
                    .collect(),
            }
        })
    }

    /// The expanded state of the bars button: `None` when it has none or is not there.
    fn expanded(&mut self) -> Option<bool> {
        self.tree()
            .find("Button", t("voice.stats.bars"))
            .and_then(|n| n.expanded)
    }
}

fn open_label() -> String {
    tf("nav.call.open", &[("where", "Lounge")])
}

#[gpui::test]
fn bars_button_is_named_connection_details_and_collapsed(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    assert!(r.has("voice-dock-bars"));
    assert_eq!(t("voice.stats.bars"), "Connection details");
    assert_eq!(r.expanded(), Some(false), "a button, collapsed");
    assert!(!r.open());
}

#[gpui::test]
fn pressing_the_bars_sets_expanded(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.click("voice-dock-bars");
    assert!(r.open());
    assert_eq!(r.expanded(), Some(true), "a click opens");
    // Opening moves the focus into the statistics; Esc closes them and gives it back to the bars, where Enter and Space
    // press it from the keyboard.
    r.press("escape");
    assert_eq!(
        r.tree().focused().and_then(|n| n.name().map(str::to_owned)),
        Some(t("voice.stats.bars").to_owned()),
        "the bars hold the focus"
    );
    assert_eq!(r.expanded(), Some(false), "Esc closes");
    r.press("enter");
    assert_eq!(r.expanded(), Some(true), "Enter opens");
    r.press("escape");
    r.press("space");
    assert_eq!(r.expanded(), Some(true), "Space opens");
    assert!(r.open());
}

#[gpui::test]
fn the_status_block_still_opens_the_stage(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.click("voice-dock-name");
    assert_eq!(r.opened.borrow().len(), 1, "a click opens the call");
    assert_eq!(
        r.tree().focused().and_then(|n| n.name().map(str::to_owned)),
        Some(open_label()),
        "the click left the focus on the status block"
    );
    r.press("enter");
    assert_eq!(r.opened.borrow().len(), 2, "Enter opens the call");
    assert!(!r.open(), "the statistics stay closed");
    assert_eq!(r.expanded(), Some(false));
}

#[gpui::test]
fn the_tooltip_moves_to_the_bars_with_press_for_more(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.hover("voice-dock-name");
    assert!(!r.has("tip-details"), "the status block has no tooltip");
    r.hover("voice-dock-bars");
    assert!(r.has("tip-details"), "the bars have it");
    assert!(r.has("tip-row-label-3"), "four rows");
    assert!(!r.has("tip-row-label-4"));
    assert!(
        r.has("tip-footer-rule") && r.has("tip-footer"),
        "Press for more"
    );
    assert_eq!(t("voice.stats.more"), "Press for more");
}

#[gpui::test]
fn focusing_the_bars_shows_the_tooltip(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.press("tab");
    assert!(!r.has("tip-details"), "not before the delay");
    r.later(SHOW_DELAY);
    assert!(r.has("tip-details"), "the keyboard's focus shows it");
    assert!(r.has("tip-footer"));
}

#[gpui::test]
fn the_tooltip_hides_while_open(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.press("tab");
    r.press("enter");
    assert!(r.open());
    r.later(SHOW_DELAY);
    assert!(!r.has("tip-details"), "no tooltip on the focus while open");
    r.hover("voice-dock-bars");
    assert!(!r.has("tip-details"), "none on the hover while open");
}

#[gpui::test]
fn the_bars_button_is_24_square_and_the_bars_do_not_move(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    let button = r.bounds("voice-dock-bars");
    assert_eq!(
        (f32::from(button.size.width), f32::from(button.size.height)),
        (24.0, 24.0)
    );
    let glyph = r.bounds("voice-dock-bars-glyph");
    assert_eq!(
        (f32::from(glyph.size.width), f32::from(glyph.size.height)),
        (16.0, 14.0),
        "the bars' box"
    );
    let panel = r.bounds("voice-dock-status");
    // The section's 8 side padding and the row's 6 inset, as on main.
    assert_eq!(f32::from(glyph.left() - panel.left()), 8.0 + 6.0);
    let centre = |b: gpui::Bounds<gpui::Pixels>| b.center();
    assert_eq!(centre(button), centre(glyph), "centred");
    // The status block starts 8 after the bars, as on main.
    let name = r.bounds("voice-dock-name");
    assert_eq!(f32::from(name.left() - glyph.right()), 8.0);
}

#[gpui::test]
fn an_inert_panel_has_no_bars_button_and_no_tooltip_line(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    r.later(motion::DOCK);
    assert!(r.has("voice-dock-bars"), "live while the call is in");
    let mut ended = state();
    ended.voice.call = OwnCall::default();
    r.put(ended);
    assert!(r.has("voice-dock"), "the panel is still leaving");
    assert!(
        !r.has("voice-dock-bars"),
        "no bars button on a leaving panel"
    );
    let at = r.bounds("voice-dock-name").center();
    r.vcx.simulate_mouse_move(at, None, Modifiers::none());
    r.later(SHOW_DELAY * 2);
    assert!(!r.has("tip-details"), "no tooltip");
    assert!(r.tree().find("Button", t("voice.stats.bars")).is_none());
}

#[gpui::test]
fn voice_panel_lint_is_clean(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    let tree = r.tree();
    let problems: Vec<String> = tree.lint().iter().map(ToString::to_string).collect();
    assert!(problems.is_empty(), "{problems:?}");
    // Tab reaches the bars before the status block.
    r.press("tab");
    let first = r.tree().focused().and_then(|n| n.name().map(str::to_owned));
    r.press("tab");
    let second = r.tree().focused().and_then(|n| n.name().map(str::to_owned));
    assert_eq!(first.as_deref(), Some(t("voice.stats.bars")));
    assert_eq!(second, Some(open_label()));
}

// ---- Task 6 review items --------------------------------------------------------------------------------------------

#[gpui::test]
fn the_bars_glyph_does_not_move_when_the_statistics_open(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    let closed = r.bounds("voice-dock-bars-glyph");
    r.open_stats();
    let open = r.bounds("voice-dock-bars-glyph");
    assert_eq!(open, closed, "the 1 px border sits inside the 24 px box");
}

#[gpui::test]
fn a_held_enter_on_the_bars_does_not_press_again(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.press("tab");
    assert_eq!(r.focused_name().as_deref(), Some(t("voice.stats.bars")));
    r.key_down("enter", true);
    assert!(!r.open(), "a key repeat is not a press");
    r.key_down("space", true);
    assert!(!r.open(), "nor is a held Space");
    r.key_down("enter", false);
    assert!(r.open(), "the first press is");
}

#[gpui::test]
fn a_held_enter_on_the_status_block_does_not_open_the_call_again(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.press("tab");
    r.press("tab");
    assert_eq!(r.focused_name(), Some(open_label()));
    r.key_down("enter", true);
    r.key_down("space", true);
    assert_eq!(r.opened.borrow().len(), 0, "key repeats are not presses");
    r.key_down("enter", false);
    assert_eq!(r.opened.borrow().len(), 1, "the first press is");
}

// ---- Task 7: the popover --------------------------------------------------------------------------------------------

fn bounds_of(r: &mut Rig<'_>, id: &'static str) -> (f32, f32, f32, f32) {
    let b = r.bounds(id);
    (
        f32::from(b.left()),
        f32::from(b.top()),
        f32::from(b.size.width),
        f32::from(b.size.height),
    )
}

#[gpui::test]
fn popover_is_380_wide_8_in_and_8_above_the_panel(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    let pop = r.bounds("voice-stats");
    let dock = r.bounds("voice-dock");
    assert_eq!(f32::from(pop.size.width), 380.0);
    assert_eq!(f32::from(pop.left() - dock.left()), 8.0);
    assert_eq!(f32::from(dock.top() - pop.bottom()), 8.0);
}

#[gpui::test]
fn popover_parts_are_12_apart_with_10_padding(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    let pop = r.bounds("voice-stats");
    let parts = [
        "voice-stats-header",
        "voice-stats-tiles",
        "voice-stats-graph-part",
        "voice-stats-audio",
        "voice-stats-route",
        "voice-stats-footer",
    ];
    assert!(!r.has("voice-stats-hint"), "a calm read has no hint");
    let first = r.bounds(parts[0]);
    assert_eq!(
        f32::from(first.top() - pop.top()),
        1.0 + 10.0,
        "the border and the padding"
    );
    assert_eq!(f32::from(first.size.height), 28.0, "the header");
    for pair in parts.windows(2) {
        let (above, below) = (r.bounds(pair[0]), r.bounds(pair[1]));
        assert_eq!(
            f32::from(below.top() - above.bottom()),
            12.0,
            "{} to {}",
            pair[0],
            pair[1]
        );
    }
    let last = r.bounds("voice-stats-footer");
    assert_eq!(f32::from(pop.bottom() - last.bottom()), 10.0 + 1.0);
    for part in parts {
        let b = r.bounds(part);
        assert_eq!(f32::from(b.left() - pop.left()), 1.0 + 10.0, "{part}");
        assert_eq!(f32::from(b.size.width), 380.0 - 2.0 - 20.0, "{part}");
    }
}

#[gpui::test]
fn the_three_tiles_are_equal_and_6_apart(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    let tiles = [
        "voice-stats-tile-ping",
        "voice-stats-tile-jitter",
        "voice-stats-tile-loss",
    ];
    let b: Vec<_> = tiles.iter().map(|id| r.bounds(id)).collect();
    // 358 less two gaps is 346: three tiles, laid out on whole pixels, are 115 or 116 wide.
    let wide = |i: usize| f32::from(b[i].size.width);
    assert!((wide(0) - wide(1)).abs() <= 1.0 && (wide(1) - wide(2)).abs() <= 1.0);
    assert_eq!(f32::from(b[1].left() - b[0].right()), 6.0);
    assert_eq!(f32::from(b[2].left() - b[1].right()), 6.0);
    let row = r.bounds("voice-stats-tiles");
    assert_eq!(b[0].left(), row.left());
    assert_eq!(b[2].right(), row.right());
}

#[gpui::test]
fn graph_box_is_334_by_40_inside_6_12_padding(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    let (bx, by, _, bh) = bounds_of(&mut r, "voice-stats-graph-box");
    let (gx, gy, gw, gh) = bounds_of(&mut r, "voice-stats-graph");
    assert_eq!((gw, gh), (334.0, 40.0));
    assert_eq!(gx - bx, 1.0 + 12.0, "the border and the side padding");
    assert_eq!(gy - by, 1.0 + 6.0, "the border and the top padding");
    assert_eq!(bh, 1.0 + 6.0 + 40.0 + 6.0 + 1.0);
}

#[gpui::test]
fn popover_top_never_above_8_and_scrolls_when_short(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.vcx
        .simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(400.0)));
    r.snap(uneven());
    r.open_stats();
    r.redraw();
    let pop = r.bounds("voice-stats");
    let dock = r.bounds("voice-dock");
    assert!(f32::from(pop.top()) >= 8.0, "top {:?}", pop.top());
    assert_eq!(f32::from(dock.top() - pop.bottom()), 8.0, "still 8 above");
    let content = r.bounds("voice-stats-content");
    assert!(
        content.size.height > pop.size.height,
        "the content scrolls inside"
    );
}

#[gpui::test]
fn a_tall_window_does_not_scroll(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(uneven());
    r.open_stats();
    let pop = r.bounds("voice-stats");
    let content = r.bounds("voice-stats-content");
    assert_eq!(
        f32::from(content.size.height) + 2.0 + 20.0,
        f32::from(pop.size.height)
    );
}

#[gpui::test]
fn opening_moves_focus_into_the_dialog_and_tab_goes_copy_then_close(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    let tree = r.tree();
    let dialog = tree.find("Dialog", t("voice.stats.title"));
    assert!(dialog.is_some(), "a dialog named Connection");
    assert_eq!(
        r.focused_name().as_deref(),
        Some(t("voice.stats.title")),
        "the focus is in the dialog"
    );
    r.press("tab");
    assert_eq!(r.focused_name().as_deref(), Some(t("voice.stats.copy")));
    r.press("tab");
    assert_eq!(r.focused_name().as_deref(), Some(t("voice.stats.close")));
}

#[gpui::test]
fn esc_closes_and_focus_returns_to_the_bars(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.open_stats();
    r.press("escape");
    assert!(!r.open());
    assert!(!r.has("voice-stats"));
    assert_eq!(r.focused_name().as_deref(), Some(t("voice.stats.bars")));
    assert_eq!(r.expanded(), Some(false));
}

#[gpui::test]
fn close_button_closes_and_focus_returns_to_the_bars(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.open_stats();
    r.click("voice-stats-close");
    r.redraw();
    assert!(!r.open());
    assert_eq!(r.focused_name().as_deref(), Some(t("voice.stats.bars")));
}

#[gpui::test]
fn a_second_press_closes(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.open_stats();
    r.click("voice-dock-bars");
    r.redraw();
    assert!(
        !r.open(),
        "the press on the bars is a toggle, not an outside press"
    );
    assert!(!r.has("voice-stats"));
    assert_eq!(r.reads(), vec![true, false]);
}

#[gpui::test]
fn a_press_outside_closes_without_moving_focus_back(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.open_stats();
    r.vcx.simulate_click(
        gpui::point(gpui::px(700.0), gpui::px(100.0)),
        Modifiers::none(),
    );
    r.vcx.run_until_parked();
    r.redraw();
    assert!(!r.open());
    assert_ne!(
        r.focused_name().as_deref(),
        Some(t("voice.stats.bars")),
        "the press put the focus where it landed"
    );
}

// ---- exclusivity ----------------------------------------------------------------------------------------------------

fn picker_open(r: &mut Rig<'_>) -> bool {
    let w = r.w;
    r.vcx
        .update(|_, cx| sb::ui_of(w, cx).is_some_and(|u| u.open))
}

fn sharing() -> AppState {
    let mut s = state();
    s.voice.share.screen = true;
    s
}

fn focus_is_in(r: &mut Rig<'_>, id: &'static str) -> bool {
    let inside = r.bounds(id);
    let tree = r.tree();
    tree.focused()
        .and_then(|n| n.bounds)
        .is_some_and(|[x, y, w, h]| {
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            inside.contains(&gpui::point(gpui::px(cx as f32), gpui::px(cy as f32)))
        })
}

#[gpui::test]
fn opening_the_stats_closes_the_picker_and_keeps_focus_in_the_stats(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.click("voice-dock-soundboard");
    r.redraw();
    assert!(picker_open(&mut r) && r.has("soundboard-picker"));
    r.click("voice-dock-bars");
    r.redraw();
    r.redraw();
    assert!(r.open(), "the statistics opened");
    assert!(!picker_open(&mut r), "the picker closed");
    assert!(!r.has("soundboard-picker"));
    assert!(
        focus_is_in(&mut r, "voice-stats"),
        "focus is in the statistics, not on the soundboard's button"
    );
}

#[gpui::test]
fn opening_the_picker_closes_the_stats_and_focus_goes_to_the_picker(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    r.click("voice-dock-soundboard");
    r.redraw();
    r.redraw();
    assert!(picker_open(&mut r), "the picker opened");
    assert!(!r.open(), "the statistics closed");
    assert!(!r.has("voice-stats"));
    assert!(
        focus_is_in(&mut r, "soundboard-picker"),
        "focus is in the picker"
    );
    assert_eq!(r.reads(), vec![true, false]);
}

#[gpui::test]
fn opening_the_stats_closes_your_share_and_the_reverse(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.put(sharing());
    // From the panel: its share button opens "Your share" while sharing. It hangs over the status row, so the bars are
    // pressed as the keyboard does (their toggle), not under a pointer.
    let toggle = |r: &mut Rig<'_>| {
        let w = r.w;
        r.vcx
            .update(|window, cx| voice::stats::toggle(w, window, cx));
        r.redraw();
        r.redraw();
    };
    r.click("voice-dock-share");
    r.redraw();
    assert!(r.has("voice-share-menu"), "Your share is open");
    toggle(&mut r);
    assert!(r.open());
    assert!(!r.has("voice-share-menu"), "Your share closed");
    assert!(focus_is_in(&mut r, "voice-stats"));
    r.click("voice-dock-share");
    r.redraw();
    r.redraw();
    assert!(r.has("voice-share-menu"), "Your share opened again");
    assert!(!r.open(), "the statistics closed");
    assert!(focus_is_in(&mut r, "voice-share-menu"));
    // From the stage's bar: the same opening call.
    toggle(&mut r);
    assert!(r.open());
    assert!(!r.has("voice-share-menu"));
    r.vcx.update(|window, cx| {
        voice::open_your_share(voice::YourShareAt::Bar, None, window, cx);
    });
    r.redraw();
    assert!(!r.open(), "Your share at the bar closes the statistics too");
}

// ---- lifetime -------------------------------------------------------------------------------------------------------

#[gpui::test]
fn leaving_the_call_closes_it(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.open_stats();
    let mut ended = state();
    ended.voice.call = OwnCall::default();
    r.put(ended);
    assert!(!r.open());
    assert!(!r.has("voice-stats"));
    assert_eq!(r.reads(), vec![true, false]);
}

#[gpui::test]
fn a_same_channel_rejoin_keeps_the_stats_open(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    // The given-up room rejoins: Idle with the next call set, then In again.
    let mut between = state();
    between.voice.call = OwnCall {
        phase: CallPhase::Idle,
        next: Some(VOICE),
        ..OwnCall::default()
    };
    r.put(between);
    assert!(r.open(), "an Idle with a next call is not a leave");
    r.put(state());
    r.redraw();
    assert!(r.open() && r.has("voice-stats"));
    // The leave forgets what the session kept, which also stops its 1 s read: the popover asks for it again.
    assert_eq!(
        r.raw(),
        vec!["on", "forget", "on"],
        "the read is running again after the rejoin"
    );
}

#[gpui::test]
fn a_reconnect_keeps_the_stats_open_and_the_pill_says_connecting(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    assert!(r.tree().has("Label", t("voice.stats.pill.good")));
    r.snap(ConnSnapshot {
        reconnecting: true,
        ..calm()
    });
    assert!(r.open() && r.has("voice-stats"));
    assert!(
        r.tree().has("Label", t("voice.stats.pill.connecting")),
        "Connecting while the media link reconnects"
    );
    assert!(!r.has("voice-stats-hint"), "no hint while connecting");
}

#[gpui::test]
fn closing_sends_conn_stats_off_and_leaving_drops_the_snapshot(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    assert_eq!(r.reads(), Vec::<bool>::new(), "closed: no read asked");
    r.open_stats();
    assert_eq!(r.reads(), vec![true]);
    r.press("escape");
    assert_eq!(r.reads(), vec![false]);
    r.open_stats();
    let mut ended = state();
    ended.voice.call = OwnCall::default();
    r.put(ended);
    assert_eq!(
        r.reads(),
        vec![true, false],
        "leaving stops the read, which drops the snapshot"
    );
}

// ---- content --------------------------------------------------------------------------------------------------------

#[gpui::test]
fn works_in_a_dm_call(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    let dm = ChannelId([7; 16]);
    let mut s = state();
    s.channels.push(Channel {
        id: dm,
        community_id: CommunityId([0; 16]),
        kind: 0,
        mode: 0,
        name: "Bob".into(),
        topic: String::new(),
        parent_id: None,
        position: 0,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::Unsupported,
        private: false,
    });
    s.voice.place(
        dm,
        Some(dm.0),
        vec![VoiceParticipant {
            user_id: ME,
            device_id: DeviceId([100; 16]),
            flags: flags::IN_CALL,
            own: true,
        }],
    );
    s.voice.call.channel = Some(dm);
    s.voice.call.community = None;
    s.voice.call.call_id = Some(dm.0);
    r.put(s);
    assert!(
        !r.has("voice-dock-soundboard"),
        "a DM call has no soundboard"
    );
    r.snap(calm());
    r.open_stats();
    assert!(r.has("voice-stats-route"));
}

#[gpui::test]
fn in_this_call_for_shows_under_reduced_motion(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    // A real leave, then a join: the tracker saw this call connect.
    let mut idle = state();
    idle.voice.call = OwnCall::default();
    r.put(idle);
    let mut joining = state();
    joining.voice.call.phase = CallPhase::Joining;
    r.put(joining);
    r.put(state());
    r.later(Duration::from_secs(41 * 60));
    r.snap(uneven());
    r.open_stats();
    let want = format!(
        "{}, {}",
        t("voice.stats.row.since"),
        tf(
            "voice.stats.since",
            &[("time", "41 min"), ("reconnects", "3 reconnects")]
        )
    );
    assert!(r.tree().has("Group", &want), "{want}");
}

#[gpui::test]
fn rows_are_read_as_label_value(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    let tree = r.tree();
    for want in [
        "Sending, Opus · 48 kHz · 32 kb/s",
        "Receiving, 2 people · 64 kb/s",
        "Path, Direct · UDP",
        "Encryption, End to end",
    ] {
        assert!(tree.has("Group", want), "{want}");
    }
}

#[gpui::test]
fn the_hint_draws_with_its_alert_icon_and_danger_when_bad(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(uneven());
    r.open_stats();
    assert!(r.has("voice-stats-hint"), "jitter 41 ms says why");
    assert!(r.tree().has("Label", t("voice.stats.hint.jitter")));
    let icon = r.bounds("voice-stats-hint-icon");
    assert_eq!(
        (f32::from(icon.size.width), f32::from(icon.size.height)),
        (13.0, 13.0)
    );
    // Bad: ping over 300 ms.
    let mut bad = state();
    bad.voice.call.ping_ms = Some(400);
    r.put(bad);
    r.snap(calm());
    assert!(r.tree().has("Label", t("voice.stats.pill.bad")));
    assert!(r.tree().has("Label", t("voice.stats.hint.ping")));
}

#[gpui::test]
fn an_unread_snapshot_draws_dashes_and_the_graph_is_empty(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.open_stats();
    let tree = r.tree();
    assert!(tree.has("Group", &format!("{}, —", t("voice.stats.row.sending"))));
    assert!(tree.has("Image", t("voice.stats.graph.nameEmpty")));
}

#[gpui::test]
fn a_share_adds_its_section(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(ConnSnapshot {
        videos: vec![VideoLine {
            source: ShareKind::Screen,
            width: 1920,
            height: 1080,
            fps: 30.0,
            limit: Limitation::Bandwidth,
            mime: "video/VP8".into(),
            kbps: Some(2_400),
        }],
        ..calm()
    });
    r.open_stats();
    assert!(r.has("voice-stats-share"));
    let tree = r.tree();
    assert!(tree.has("Group", "Sending, 1920 × 1080 · 30 fps"));
    assert!(tree.has("Group", "Held back by, Your upload speed"));
}

#[gpui::test]
fn copy_writes_the_text_and_shows_copied_for_2s(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(uneven());
    r.open_stats();
    assert!(r.tree().has("Label", t("voice.stats.footer")));
    r.click("voice-stats-copy");
    r.redraw();
    let seq = r
        .vcx
        .update(|window, cx| dilla_desktop_ui::a11y::announcement_seq(window, cx));
    let said = r
        .vcx
        .update(|window, cx| dilla_desktop_ui::a11y::last_announcement(window, cx));
    assert_eq!(said.as_deref(), Some("Copied."), "announced once");
    let clip = r
        .vcx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|c| c.text())
        .expect("the clipboard holds the text");
    // The same facts `copy_text` prints (the call and the read the rig holds), with the time of the press.
    let call = state().voice.call;
    let view = model::view_of(&model::StatsInput {
        call: &call,
        label: voice::panel::label_of(&call).unwrap(),
        snap: Some(&uneven()),
        host: None,
        noise: state().voice_prefs.values.noise,
        speaking: false,
        since: None,
    });
    let want = model::copy_text(&view, env!("CARGO_PKG_VERSION"), "");
    let (got, want): (Vec<&str>, Vec<&str>) = (clip.lines().collect(), want.lines().collect());
    assert_eq!(got.len(), want.len());
    assert_eq!(got[0], want[0], "the version");
    assert!(got[1].starts_with("Time (UTC): 20"), "{}", got[1]);
    assert_eq!(got[1].len(), "Time (UTC): 2026-12-18 14:03:22".len());
    assert_eq!(&got[2..], &want[2..], "every other line");
    assert!(r.tree().has("Label", t("voice.stats.copied")), "the footer");
    assert!(r.has("voice-stats-copy-done"), "the check");
    r.later(Duration::from_millis(1_900));
    assert!(r.tree().has("Label", t("voice.stats.copied")), "1.9 s");
    r.later(Duration::from_millis(200));
    assert!(!r.tree().has("Label", t("voice.stats.copied")), "2.1 s");
    assert!(r.tree().has("Label", t("voice.stats.footer")));
    assert!(!r.has("voice-stats-copy-done"));
    let after = r
        .vcx
        .update(|window, cx| dilla_desktop_ui::a11y::announcement_seq(window, cx));
    assert_eq!(seq, after, "announced once, not again");
}

fn graph_name(r: &mut Rig<'_>) -> String {
    r.tree()
        .nodes
        .iter()
        .find(|n| n.role == "Image")
        .and_then(|n| n.name().map(str::to_owned))
        .expect("the graph has a name")
}

#[gpui::test]
fn graph_name_updates_at_most_every_10s(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(uneven());
    r.open_stats();
    let (min, avg, max) = model::graph_range(&[44, 120, 248, 302]).unwrap();
    let first = tf(
        "voice.stats.graph.name",
        &[
            ("min", &min.to_string()),
            ("avg", &avg.to_string()),
            ("max", &max.to_string()),
        ],
    );
    assert_eq!(graph_name(&mut r), first);
    r.snap(ConnSnapshot {
        pings: vec![500, 510],
        ..uneven()
    });
    r.later(Duration::from_secs(5));
    assert_eq!(graph_name(&mut r), first, "5 s later: the same");
    r.later(Duration::from_secs(5));
    r.later(Duration::from_millis(500));
    assert_ne!(graph_name(&mut r), first, "10.5 s later: the new one");
}

#[gpui::test]
fn values_are_not_announced_each_second(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    let seq = r
        .vcx
        .update(|window, cx| dilla_desktop_ui::a11y::announcement_seq(window, cx));
    for ms in [30u32, 40, 50, 60, 70] {
        r.snap(ConnSnapshot {
            jitter_ms: Some(ms),
            pings: vec![ms],
            ..calm()
        });
        r.later(Duration::from_secs(1));
    }
    let after = r
        .vcx
        .update(|window, cx| dilla_desktop_ui::a11y::announcement_seq(window, cx));
    assert_eq!(seq, after, "nothing is announced as the values change");
}

#[gpui::test]
fn the_popover_redraws_each_second_while_open_and_not_before(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    let draws = |r: &mut Rig<'_>| {
        let w = r.w;
        r.vcx.update(|_, cx| {
            dilla_desktop::screens::redraws::draws(
                w,
                dilla_desktop::screens::redraws::Panel::VoicePanel,
                cx,
            )
        })
    };
    let closed = draws(&mut r);
    r.vcx.executor().advance_clock(Duration::from_secs(3));
    r.vcx.run_until_parked();
    assert_eq!(draws(&mut r), closed, "closed: nothing ticks");
    r.open_stats();
    let open = draws(&mut r);
    r.vcx.executor().advance_clock(Duration::from_secs(3));
    r.vcx.run_until_parked();
    assert!(draws(&mut r) >= open + 3, "open: a redraw a second");
}

#[gpui::test]
fn stats_lint_is_clean(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(uneven());
    r.open_stats();
    let tree = r.tree();
    let problems: Vec<String> = tree.lint().iter().map(ToString::to_string).collect();
    assert!(problems.is_empty(), "{problems:?}");
    for id in ["voice-stats-copy", "voice-stats-close"] {
        let b = r.bounds(id);
        assert_eq!(f32::from(b.size.width), 26.0, "{id}");
        assert_eq!(f32::from(b.size.height), 26.0, "{id}");
    }
}

#[gpui::test]
fn the_popover_is_clamped_on_its_first_frame(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.vcx
        .simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(400.0)));
    r.snap(uneven());
    r.redraw();
    let w = r.w;
    r.vcx
        .update(|window, cx| voice::stats::toggle(w, window, cx));
    // One draw, no more: the dock's top was recorded while the popover was closed.
    r.vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let pop = r.bounds("voice-stats");
    assert!(f32::from(pop.top()) >= 8.0, "top {:?}", pop.top());
}

#[gpui::test]
fn shift_tab_back_to_the_bars_and_enter_closes(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    for _ in 0..8 {
        if r.focused_name().as_deref() == Some(t("voice.stats.bars")) {
            break;
        }
        r.press("shift-tab");
    }
    assert_eq!(r.focused_name().as_deref(), Some(t("voice.stats.bars")));
    r.press("enter");
    assert!(!r.open(), "Enter on the bars closes");
    assert_eq!(r.reads().last(), Some(&false), "and the read stops");
}

#[gpui::test]
fn enter_on_copy_copies(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    r.press("tab");
    assert_eq!(r.focused_name().as_deref(), Some(t("voice.stats.copy")));
    // A press and release of Enter: GPUI's keyboard activation clicks on the release.
    r.key_down("enter", false);
    r.vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    r.vcx.run_until_parked();
    r.redraw();
    let clip = r.vcx.update(|_, cx| cx.read_from_clipboard());
    assert!(
        clip.and_then(|c| c.text())
            .is_some_and(|t| t.starts_with("Dilla desktop: "))
    );
    assert!(r.has("voice-stats-copy-done"));
}

// ---- smoothing (Jonas: "the connection stat seems laggy"): numbers ease, the graph glides -----------------------------

impl Rig<'_> {
    /// What the popover drew last: its tiles' and rows' shown values, the graph's points, whether it asked for a frame.
    fn probe(&mut self) -> voice::stats::StatsProbe {
        let w = self.w;
        self.vcx
            .update(|_, cx| voice::stats::probe(w, cx))
            .expect("the statistics are open")
    }

    fn ping(&mut self, ms: u32) {
        let mut s = state();
        s.voice.call.ping_ms = Some(ms);
        self.put(s);
        self.redraw();
    }
}

/// The popover open with motion on, its entrance and first reading settled.
fn moving_rig(cx: &mut TestAppContext) -> Rig<'_> {
    let mut r = rig(cx, false);
    // The panel's own entrance first: the bars are a button once it is in.
    r.later(motion::DOCK);
    r.snap(calm());
    r.open_stats();
    r.later(motion::POPOVER);
    r.later(model::GLIDE_RUN);
    r
}

fn ms_of(text: &str) -> f32 {
    text.parse().unwrap_or_else(|_| panic!("a number: {text}"))
}

#[gpui::test]
fn under_reduced_motion_values_update_at_once_and_no_frame_is_asked(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    assert_eq!(r.probe().ping, "23");
    r.ping(300);
    r.snap(uneven());
    let p = r.probe();
    assert_eq!(
        (p.ping.as_str(), p.jitter.as_str()),
        ("300", "41"),
        "at once"
    );
    assert!(!p.asked_frame, "no animation frame under reduced motion");
    assert_eq!(
        p.points,
        model::graph_points(&uneven().pings),
        "today's geometry"
    );
}

#[gpui::test]
fn with_motion_a_tile_eases_to_the_new_reading_then_rests(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    let p = r.probe();
    assert_eq!(p.ping, "23", "the first reading appears at once");
    assert!(!p.asked_frame, "nothing moves: no frame");
    r.ping(300);
    r.later(model::NUMBER_RUN / 5);
    let p = r.probe();
    let mid = ms_of(&p.ping);
    assert!(mid > 23.0 && mid < 300.0, "partway: {}", p.ping);
    assert!(!p.ping.contains('.'), "whole ms, as at rest: {}", p.ping);
    assert!(p.asked_frame, "frames while it moves");
    r.later(model::NUMBER_RUN);
    r.redraw();
    let p = r.probe();
    assert_eq!(p.ping, "300", "settled on the reading");
    assert!(!p.asked_frame, "settled: no more frames");
    r.later(Duration::from_secs(2));
    assert!(!r.probe().asked_frame, "a held read asks for nothing");
}

#[gpui::test]
fn loss_eases_with_one_decimal(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    assert_eq!(r.probe().loss, "0.0");
    let mut s = state();
    s.voice.call.loss_pct = Some(4.0);
    r.put(s);
    r.redraw();
    r.later(model::NUMBER_RUN / 5);
    let loss = r.probe().loss;
    let v = ms_of(&loss);
    assert!(v > 0.0 && v < 4.0, "{loss}");
    assert_eq!(loss.split('.').nth(1).map(str::len), Some(1), "{loss}");
    r.later(model::NUMBER_RUN);
    assert_eq!(r.probe().loss, "4.0");
}

#[gpui::test]
fn the_graph_glides_one_step_between_samples_and_rests(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    assert_eq!(r.probe().points, model::graph_points(&calm().pings));
    let next = ConnSnapshot {
        pings: vec![20, 23, 25, 30],
        ..calm()
    };
    r.snap(next.clone());
    let rest = model::graph_points(&next.pings);
    let n = rest.len();
    let step = model::GRAPH_W / 59.0;
    let start = r.probe().points;
    assert!(
        (start[n - 2].0 - model::GRAPH_W).abs() < 1e-3,
        "the old newest point has not moved yet"
    );
    r.later(model::GLIDE_RUN / 2);
    let half = r.probe().points[n - 2].0;
    assert!(
        (half - (model::GRAPH_W - step / 2.0)).abs() < 1e-2,
        "linear: half a step at half the interval, {half}"
    );
    let mut last = half;
    for _ in 0..3 {
        r.later(model::GLIDE_RUN / 8);
        let p = r.probe();
        let x = p.points[n - 2].0;
        assert!(
            x < last && x > rest[n - 2].0,
            "moving left, continuously: {x}"
        );
        assert!(x < rest[n - 2].0 + step);
        assert!(p.asked_frame);
        last = x;
    }
    r.later(model::GLIDE_RUN);
    r.redraw();
    let p = r.probe();
    assert_eq!(p.points, rest, "at rest: today's geometry");
    assert!(
        !p.asked_frame,
        "a late sample: the glide stops asking for frames"
    );
    let frames = p.frames;
    r.later(Duration::from_secs(1));
    r.later(Duration::from_secs(1));
    assert_eq!(r.probe().frames, frames, "no sample, no frames");
}

#[gpui::test]
fn copy_and_the_rows_names_keep_the_true_values_mid_ease(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    r.ping(300);
    r.snap(ConnSnapshot {
        receiving_kbps: Some(164),
        ..calm()
    });
    r.later(model::NUMBER_RUN / 5);
    let p = r.probe();
    assert_ne!(p.ping, "300", "the tile is on its way");
    let receiving = p
        .rows
        .iter()
        .find(|(label, _)| label == t("voice.stats.row.receiving"))
        .map(|(_, v)| v.clone())
        .unwrap();
    assert_ne!(receiving, "2 people · 164 kb/s", "the row's rate eases too");
    assert!(
        r.tree().has("Group", "Receiving, 2 people · 164 kb/s"),
        "its name is the reading"
    );
    r.click("voice-stats-copy");
    let clip = r
        .vcx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|c| c.text())
        .expect("copied");
    assert!(clip.contains("\nPing: 300 ms\n"), "{clip}");
    assert!(
        clip.contains("\nAudio receiving: 2 people · 164 kb/s\n"),
        "{clip}"
    );
}

// ---- smoothing fix round 1 ----------------------------------------------------------------------------------------

/// The frames the popover actually asked for: they run while a value eases and stop once it settles, and a held read
/// asks for none.
#[gpui::test]
fn frame_requests_stop_once_everything_settles(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    let rested = r.probe().frames;
    r.later(Duration::from_secs(2));
    assert_eq!(r.probe().frames, rested, "at rest: no frame asked");
    r.ping(300);
    r.later(model::NUMBER_RUN / 5);
    let during = r.probe().frames;
    assert!(during > rested, "asked while it moves");
    r.later(model::NUMBER_RUN);
    r.redraw();
    let settled = r.probe().frames;
    r.later(Duration::from_secs(1));
    r.later(Duration::from_secs(1));
    assert_eq!(r.probe().frames, settled, "settled: no more frames");
}

#[gpui::test]
fn frames_are_never_asked_under_reduced_motion(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    r.ping(300);
    r.snap(uneven());
    r.later(model::NUMBER_RUN / 5);
    assert_eq!(r.probe().frames, 0);
}

/// The tiles are named with the reading, never an in-between value.
#[gpui::test]
fn the_tiles_are_named_with_the_true_reading_mid_ease(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    r.ping(300);
    r.later(model::NUMBER_RUN / 5);
    assert_ne!(r.probe().ping, "300", "the tile is on its way");
    let tree = r.tree();
    let ms = t("voice.stats.unit.ms");
    let want = format!("{}, 300 {ms}", t("voice.dock.details.ping"));
    assert!(tree.has("Group", &want), "{want}");
    let jitter = format!("{}, 12 {ms}", t("voice.stats.tile.jitter"));
    assert!(tree.has("Group", &jitter), "{jitter}");
}

/// A rejoin (Idle with the next call set) starts the smoothing over: the first reading after it shows at once.
#[gpui::test]
fn a_rejoin_shows_the_next_reading_at_once(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    let mut between = state();
    between.voice.call = OwnCall {
        phase: CallPhase::Idle,
        next: Some(VOICE),
        ..OwnCall::default()
    };
    r.put(between);
    r.redraw();
    assert!(r.open());
    r.ping(300);
    assert_eq!(r.probe().ping, "300", "no ease across the rejoin");
}

/// With samples on time the graph scrolls without a pause, and the snapshot is copied out once per read however many
/// frames are drawn.
#[gpui::test]
fn samples_on_time_scroll_continuously_and_each_is_read_once(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    let mut pings = calm().pings;
    let reads = r.probe().reads;
    let frame = Duration::from_millis(16);
    for k in 1..=3u32 {
        pings.push(20 + k);
        r.snap(ConnSnapshot {
            pings: pings.clone(),
            ..calm()
        });
        let after_read = r.probe().reads;
        assert_eq!(after_read, reads + u64::from(k), "one read for sample {k}");
        let frames = r.probe().frames;
        // Up to the next sample: 60 frames, all asked for, none reading the snapshot again.
        for _ in 0..60 {
            r.later(frame);
            assert!(
                r.probe().asked_frame,
                "still scrolling before the next sample"
            );
        }
        let p = r.probe();
        assert!(p.frames >= frames + 60);
        assert_eq!(p.reads, after_read, "60 frames, one read");
        r.later(Duration::from_millis(1_000) - frame * 60);
    }
}

// ---- smoothing fix round 2 ----------------------------------------------------------------------------------------

/// Text is formatted once a reading: frames that only scroll the graph format nothing, and while one rate eases only its
/// row is formatted, once a frame.
#[gpui::test]
fn frames_format_only_the_easing_rows(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    let frame = Duration::from_millis(16);
    r.snap(ConnSnapshot {
        pings: vec![20, 23, 25, 30],
        ..calm()
    });
    let (formats, draws) = (r.probe().formats, r.probe().draws);
    for _ in 0..20 {
        r.later(frame);
        assert!(r.probe().asked_frame, "the graph scrolls");
    }
    let p = r.probe();
    assert!(p.draws >= draws + 20);
    assert_eq!(
        p.formats, formats,
        "nothing formatted while only the graph moves"
    );
    r.snap(ConnSnapshot {
        pings: vec![20, 23, 25, 30],
        receiving_kbps: Some(164),
        ..calm()
    });
    let (formats, draws) = (r.probe().formats, r.probe().draws);
    for _ in 0..10 {
        r.later(frame);
    }
    let p = r.probe();
    assert!(p.draws >= draws + 10);
    assert_eq!(
        p.formats - formats,
        p.draws - draws,
        "one row formatted a frame: the receiving rate's"
    );
}

/// At rest a frame formats nothing: no tile and no row (rates included) is formatted again until a reading moves it.
#[gpui::test]
fn at_rest_a_frame_formats_nothing(cx: &mut TestAppContext) {
    let mut r = moving_rig(cx);
    r.snap(ConnSnapshot {
        receiving_kbps: Some(164),
        mic: None,
        ..calm()
    });
    r.later(model::NUMBER_RUN);
    r.later(model::NUMBER_RUN);
    let p = r.probe();
    assert_eq!(
        p.rows.iter().filter(|(_, v)| v.contains("164")).count(),
        1,
        "{:?}",
        p.rows
    );
    let formats = p.formats;
    for _ in 0..5 {
        r.redraw();
    }
    let p = r.probe();
    assert_eq!(p.formats, formats, "nothing formatted at rest");
    // A tile easing formats its text each frame, and nothing more.
    let (formats, draws) = (r.probe().formats, r.probe().draws);
    r.ping(300);
    r.later(model::NUMBER_RUN / 5);
    let p = r.probe();
    assert!(p.draws > draws && ms_of(&p.ping) > 23.0, "{}", p.ping);
    assert_eq!(
        p.formats - formats,
        p.draws - draws,
        "the ping tile's text, once a frame"
    );
}

/// Turning reduced motion off with the statistics open shows the readings at once, not "—" until the next second.
#[gpui::test]
fn turning_reduced_motion_off_keeps_the_readings(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    r.redraw();
    assert_eq!(r.probe().ping, "23");
    r.vcx.update(|_, cx| cx.set_reduce_motion(false));
    r.redraw();
    let p = r.probe();
    assert_eq!(
        (p.ping.as_str(), p.jitter.as_str(), p.loss.as_str()),
        ("23", "12", "0.0")
    );
    assert!(
        p.rows
            .iter()
            .any(|(label, v)| label == t("voice.stats.row.receiving") && v == "2 people · 64 kb/s"),
        "{:?}",
        p.rows
    );
}

/// Under reduced motion a draw at rest takes no reading again and formats nothing: only the change of the setting resets.
#[gpui::test]
fn under_reduced_motion_a_draw_at_rest_formats_nothing(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(calm());
    r.open_stats();
    r.redraw();
    let (takes, formats, draws) = (r.probe().takes, r.probe().formats, r.probe().draws);
    for _ in 0..5 {
        r.redraw();
    }
    let p = r.probe();
    assert!(p.draws >= draws + 5);
    assert_eq!(p.takes, takes, "no reading taken again at rest");
    assert_eq!(p.formats, formats, "nothing formatted at rest");
}

// ---- the graph's history -------------------------------------------------------------------------------------------

/// A graph filled from the dock's pings as it opened: 20 and 40 two seconds apart drew 20, 30, 40, then a 1 s read of 50.
/// The line draws every slot; the name, the range and Copy take the real pings only.
#[gpui::test]
fn a_filled_graph_names_and_copies_real_pings_only(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.snap(ConnSnapshot {
        pings: vec![20, 30, 40, 50],
        seeded: 3,
        earlier: vec![20, 40],
        ..calm()
    });
    r.open_stats();
    assert_eq!(r.probe().points, model::graph_points(&[20, 30, 40, 50]));
    let want = tf(
        "voice.stats.graph.name",
        &[("min", "20"), ("avg", "37"), ("max", "50")],
    );
    assert_eq!(graph_name(&mut r), want);
    r.click("voice-stats-copy");
    let clip = r
        .vcx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|c| c.text())
        .expect("copied");
    assert!(
        clip.ends_with("Ping samples (ms, oldest first):\n(earlier: every 2 s) 20 40\n50"),
        "{clip}"
    );
}
