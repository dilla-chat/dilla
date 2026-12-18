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
use dilla_client::state::voice::{OwnCall, VoiceParticipant, flags};
use dilla_client::state::{
    AppState, Channel, ChannelGroupState, ChannelId, Community, CommunityId, DeviceId, UserId,
};
use dilla_desktop::router::Route;
use dilla_desktop::screens::voice;
use dilla_desktop::strings::{t, tf};
use dilla_desktop_ui::components::tooltip::SHOW_DELAY;
use dilla_desktop_ui::tokens::motion;
use gpui::{
    Context, InteractiveElement, IntoElement, Modifiers, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, WindowId, div,
};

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
    s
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
    let mut r = Rig { vcx, w, opened };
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
    // Enter and Space press it from the keyboard: the click left the focus on the bars.
    assert_eq!(
        r.tree().focused().and_then(|n| n.name().map(str::to_owned)),
        Some(t("voice.stats.bars").to_owned()),
        "the bars hold the focus"
    );
    r.press("enter");
    assert_eq!(r.expanded(), Some(false), "Enter closes");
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
