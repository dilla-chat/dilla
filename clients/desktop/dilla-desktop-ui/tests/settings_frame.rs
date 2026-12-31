//! Task 3 of the settings redesign (METRICS.md "Frame", "Side column", "Header and groups"): the frame's grid and
//! padding, the side column, the grouped nav with its danger item, the "You | {Server}" audience switch, the in-nav
//! search field and its results, the section head and the floating draft bar, measured in a test window.

use std::cell::RefCell;
use std::rc::Rc;

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::settings::footer::{
    DraftBar, DraftLabels, DraftState, draft_border,
};
use dilla_desktop_ui::components::settings::frame::{SettingsFrame, layout, section_head};
use dilla_desktop_ui::components::settings::nav::{
    Audience, AudienceSwitch, IdentityBlock, NavItem, NavResult, NavSearch, SettingsNav,
    label_color,
};
use dilla_desktop_ui::text::line_height;
use dilla_desktop_ui::tokens::{color, text};
use gpui::accesskit::{Live, Node, NodeId, Role};
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement, IntoElement, KeyUpEvent, Keystroke, Modifiers,
    ParentElement, Pixels, Render, ScrollDelta, ScrollEvent, Styled, TestAppContext,
    VisualTestContext, Window, div, point, px, size,
};

struct Host(Rc<dyn Fn() -> AnyElement>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "test-window".to_owned())
            .size_full()
            .child((self.0)())
    }
}

/// A `w` × `h` window drawing `build`, with reduced motion on (no entrance to wait for).
fn open(
    cx: &mut TestAppContext,
    w: f32,
    h: f32,
    build: impl Fn() -> AnyElement + 'static,
) -> &mut VisualTestContext {
    cx.update(|cx| {
        // The search field's editor reads gpui-component's theme.
        gpui_component::init(cx);
        cx.set_reduce_motion(true);
    });
    let build: Rc<dyn Fn() -> AnyElement> = Rc::new(build);
    let (_, vcx) = cx.add_window_view(move |_, _| Host(build.clone()));
    vcx.simulate_resize(size(px(w), px(h)));
    vcx.run_until_parked();
    redraw(vcx);
    vcx
}

fn redraw(vcx: &mut VisualTestContext) {
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn at(vcx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn f(p: Pixels) -> f32 {
    f32::from(p)
}

/// A key pressed and released: a focused element's click fires on the release.
fn press(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_keystrokes(key);
    vcx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("a key"),
    });
    vcx.run_until_parked();
}

/// Scrolls the scroll container under `over` (its visible top part) by `dy` (negative: down the content), then draws.
fn scroll(vcx: &mut VisualTestContext, over: Bounds<Pixels>, dy: f32) {
    let y = (f32::from(over.top()) + 10.0).max(10.0);
    vcx.simulate_event(ScrollEvent {
        position: point(over.center().x, px(y)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(dy))),
        ..Default::default()
    });
    vcx.run_until_parked();
    redraw(vcx);
}

/// The accessibility tree of the window's last frame: its nodes and the focused node.
fn tree(vcx: &mut VisualTestContext) -> (Vec<(NodeId, Node)>, NodeId) {
    vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        let u = window.a11y_tree_update().expect("a tree");
        (u.nodes.clone(), u.focus)
    })
}

fn focused_label(vcx: &mut VisualTestContext) -> Option<String> {
    let (nodes, focus) = tree(vcx);
    nodes
        .iter()
        .find(|(id, _)| *id == focus)
        .and_then(|(_, n)| n.label().map(str::to_owned))
}

fn node<'a>(nodes: &'a [(NodeId, Node)], role: Role, label: &str) -> Option<&'a Node> {
    nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == role && n.label() == Some(label))
}

fn tall(selector: &'static str, h: f32) -> gpui::Div {
    div()
        .debug_selector(move || selector.to_owned())
        .w_full()
        .h(px(h))
}

/// A frame with a 2000px-tall section, so the body scrolls.
fn frame() -> SettingsFrame {
    SettingsFrame::new("frame", "Close settings")
        .title("Voice & audio")
        .open(true)
        .nav(tall("test-nav", 200.0))
        .child(tall("test-content", 2000.0))
}

fn labels() -> DraftLabels {
    DraftLabels {
        unsaved: "Unsaved changes".into(),
        saving: "Saving…".into(),
        saved: "Saved".into(),
        failed: "Changes could not be saved. Try again.".into(),
        reset: "Reset".into(),
        save: "Save".into(),
    }
}

fn draft(state: DraftState) -> DraftBar {
    DraftBar::new("draft").labels(labels()).state(state)
}

// ---------------------------------------------------------------------------------------------------------------- Frame

#[gpui::test]
fn frame_grid_is_240_then_content_max_1280_centred(cx: &mut TestAppContext) {
    let vcx = open(cx, 1600.0, 800.0, || frame().into_any_element());
    let panel = at(vcx, "settings-panel");
    assert_eq!(f(panel.size.width), 1280.0, "at most 1280 wide");
    assert_eq!(f(panel.left()), 160.0, "centred");
    assert_eq!(f(panel.size.height), 800.0, "full height");
    let side = at(vcx, "settings-side");
    assert_eq!(f(side.left()), 160.0);
    assert_eq!(f(side.size.width), 240.0, "the side column is 240");
    let pane = at(vcx, "settings-pane");
    assert_eq!(f(pane.left()), 400.0, "the pane follows the column");
    assert_eq!(f(pane.size.width), 1040.0, "and fills the rest");
}

#[gpui::test]
fn content_padding_is_36_44_96_110(cx: &mut TestAppContext) {
    // 1000 wide: the column is narrower than 720, so the right padding shows.
    let vcx = open(cx, 1000.0, 800.0, || frame().into_any_element());
    let column = at(vcx, "settings-column");
    assert_eq!(f(column.top()), 36.0, "36 top");
    assert_eq!(f(column.left()), 240.0 + 44.0, "44 left");
    assert_eq!(
        f(column.size.width),
        1000.0 - 240.0 - 44.0 - 96.0,
        "96 right"
    );
    scroll(vcx, column, -10_000.0);
    let content = at(vcx, "test-content");
    assert_eq!(
        f(content.bottom()),
        800.0 - 110.0,
        "110 under the last block"
    );
}

/// The column is at most 720 (wide 920) and never more than the pane leaves it. At the full 1280 the pane leaves
/// 1280 − 240 − 44 − 96 = 900, so a wide section reaches its 920 only with the narrow padding (1280 − 240 − 24 − 64 = 952).
#[gpui::test]
fn column_is_720_and_920_wide_left_aligned(cx: &mut TestAppContext) {
    for (wide, narrow, width, left) in [
        (false, false, 720.0, 160.0 + 240.0 + 44.0),
        (true, false, 900.0, 160.0 + 240.0 + 44.0),
        (false, true, 720.0, 160.0 + 240.0 + 24.0),
        (true, true, 920.0, 160.0 + 240.0 + 24.0),
    ] {
        let vcx = open(cx, 1600.0, 800.0, move || {
            frame().wide(wide).narrow(narrow).into_any_element()
        });
        let column = at(vcx, "settings-column");
        assert_eq!(f(column.size.width), width, "wide {wide}, narrow {narrow}");
        assert_eq!(
            f(column.left()),
            left,
            "left aligned in the pane, never centred (wide {wide})"
        );
    }
}

#[gpui::test]
fn close_button_stays_at_22_16_when_scrolled_and_in_a_call(cx: &mut TestAppContext) {
    let vcx = open(cx, 1280.0, 800.0, || {
        frame().call_bar(tall("test-call", 32.0)).into_any_element()
    });
    assert!(
        vcx.debug_bounds("settings-bar").is_none(),
        "no top bar: the call bar is in the content"
    );
    let close = at(vcx, "settings-close");
    assert_eq!(f(close.top()), 22.0);
    assert_eq!(1280.0 - f(close.right()), 16.0);
    let column = at(vcx, "settings-column");
    scroll(vcx, column, -600.0);
    let close = at(vcx, "settings-close");
    assert_eq!(f(close.top()), 22.0, "it does not scroll");
    assert_eq!(1280.0 - f(close.right()), 16.0);
    // METRICS.md "Close button": a 36 × 36 circle in 1px hairline-2 on bg; "ESC" text-chip 9.5, fg-3, 0.08em. GPUI
    // gives no painted colour back, so the constants the button draws with are checked, and the ring's size measured.
    let ring = at(vcx, "settings-close-ring");
    assert_eq!(f(ring.size.width), 36.0);
    assert_eq!(f(ring.size.height), 36.0);
    assert_eq!(f(ring.top()), 22.0);
    assert_eq!(layout::CLOSE_SIZE, 36.0);
    assert_eq!(layout::CLOSE_EDGE, color::HAIRLINE_2);
    assert_eq!(layout::CLOSE_FILL, color::BG);
    assert_eq!(layout::ESC_COLOR, color::FG_3);
    assert_eq!(layout::ESC_TRACKING, 0.08);
    // The caption sits 4 under the ring.
    assert!(f(close.bottom()) > f(ring.bottom()) + 4.0);
}

#[gpui::test]
fn call_bar_is_first_in_pane_20_above_header_and_scrolls(cx: &mut TestAppContext) {
    let vcx = open(cx, 1280.0, 800.0, || {
        frame().call_bar(tall("test-call", 32.0)).into_any_element()
    });
    let bar = at(vcx, "settings-call-bar");
    assert_eq!(f(bar.top()), 36.0, "the first thing in the pane");
    assert_eq!(f(bar.left()), 284.0);
    assert!(f(bar.size.width) <= 720.0, "at most 720 wide");
    // 8 / 8 / 8 / 12 padding inside its 1 px edge.
    let inner = at(vcx, "test-call");
    assert_eq!(f(inner.top()) - f(bar.top()), 1.0 + 8.0);
    assert_eq!(f(inner.left()) - f(bar.left()), 1.0 + 12.0);
    assert_eq!(f(bar.bottom()) - f(inner.bottom()), 1.0 + 8.0);
    let content = at(vcx, "test-content");
    assert_eq!(
        f(content.top()) - f(bar.bottom()),
        20.0,
        "20 above the header"
    );
    scroll(vcx, bar, -300.0);
    let moved = at(vcx, "settings-call-bar");
    assert_eq!(f(moved.top()), 36.0 - 300.0, "it scrolls with the content");
}

#[gpui::test]
fn narrow_below_860_pads_28_64_110_24_and_moves_draft_bar_to_264_20(cx: &mut TestAppContext) {
    let vcx = open(cx, 800.0, 700.0, || {
        frame()
            .draft_bar(draft(DraftState::Unsaved { can_save: true }))
            .into_any_element()
    });
    let column = at(vcx, "settings-column");
    assert_eq!(f(column.top()), 28.0, "28 top");
    assert_eq!(f(column.left()), 240.0 + 24.0, "24 left");
    assert_eq!(
        f(column.size.width),
        800.0 - 240.0 - 24.0 - 64.0,
        "64 right"
    );
    let bar = at(vcx, "draft-bar");
    assert_eq!(f(bar.left()), 264.0, "the draft bar's left is 264");
    assert_eq!(800.0 - f(bar.right()), 20.0, "and its right 20");
    assert_eq!(700.0 - f(bar.bottom()), 20.0);
    scroll(vcx, column, -10_000.0);
    assert_eq!(
        f(at(vcx, "test-content").bottom()),
        700.0 - 110.0,
        "110 bottom"
    );

    // The host may decide it: narrow(true) in a wide window, narrow(false) in a narrow one.
    let vcx = open(cx, 1280.0, 800.0, || {
        frame().narrow(true).into_any_element()
    });
    assert_eq!(f(at(vcx, "settings-column").left()), 264.0);
    let vcx = open(cx, 800.0, 700.0, || {
        frame().narrow(false).into_any_element()
    });
    assert_eq!(f(at(vcx, "settings-column").left()), 284.0);
}

// ---------------------------------------------------------------------------------------------------------- Side column

#[gpui::test]
fn side_column_pads_20_12_12_with_12_gaps(cx: &mut TestAppContext) {
    let vcx = open(cx, 1280.0, 800.0, || {
        SettingsFrame::new("frame", "Close settings")
            .title("Profile")
            .identity(tall("test-identity", 36.0))
            .audience(tall("test-audience", 32.0))
            .search(tall("test-search", 32.0))
            .nav(tall("test-nav", 1000.0))
            .version_line("Dilla 0.2.0-alpha.44")
            .child(tall("test-content", 100.0))
            .into_any_element()
    });
    let identity = at(vcx, "test-identity");
    assert_eq!(f(identity.top()), 20.0, "20 top");
    assert_eq!(f(identity.left()), 12.0, "12 left");
    assert_eq!(
        f(identity.size.width),
        240.0 - 1.0 - 24.0,
        "12 right, inside the 1 px edge"
    );
    let (audience, search, nav, version) = (
        at(vcx, "test-audience"),
        at(vcx, "test-search"),
        at(vcx, "test-nav"),
        at(vcx, "settings-version"),
    );
    assert_eq!(f(audience.top()) - f(identity.bottom()), 12.0);
    assert_eq!(f(search.top()) - f(audience.bottom()), 12.0);
    assert_eq!(f(nav.top()) - f(search.bottom()), 12.0);
    assert_eq!(f(version.top()) - f(nav.bottom()), 12.0);
    scroll(vcx, nav, -10_000.0);
    let version = at(vcx, "settings-version");
    assert_eq!(800.0 - f(version.bottom()), 12.0, "12 bottom");
}

/// Jonas, 2026-12-18 (macOS release build): the window's own buttons sit over the side column's top, so a host can
/// ask for room there; the identity block then starts at the inset, not at the 20 of METRICS.md.
#[gpui::test]
fn side_column_top_clears_a_window_button_inset(cx: &mut TestAppContext) {
    let vcx = open(cx, 1280.0, 800.0, || {
        SettingsFrame::new("frame", "Close settings")
            .title("Profile")
            .top_inset(44.0)
            .identity(tall("test-identity", 36.0))
            .nav(tall("test-nav", 200.0))
            .child(tall("test-content", 100.0))
            .into_any_element()
    });
    let identity = at(vcx, "test-identity");
    assert!(
        f(identity.top()) >= 44.0,
        "the header starts below the inset: {}",
        f(identity.top())
    );
    // An inset smaller than the column's own padding changes nothing.
    let vcx = open(cx, 1280.0, 800.0, || {
        SettingsFrame::new("frame", "Close settings")
            .title("Profile")
            .top_inset(8.0)
            .identity(tall("test-identity", 36.0))
            .child(tall("test-content", 100.0))
            .into_any_element()
    });
    assert_eq!(f(at(vcx, "test-identity").top()), 20.0);
}

fn items() -> Vec<NavItem> {
    vec![
        NavItem::new("profile", "Profile")
            .icon(IconName::User)
            .group("Account"),
        NavItem::new("devices", "Devices & sync")
            .icon(IconName::Monitor)
            .group("Account"),
        NavItem::new("voice", "Voice & audio")
            .icon(IconName::Mic)
            .group("App"),
        NavItem::new("about", "About & updates")
            .icon(IconName::Info)
            .group("Support"),
        NavItem::new("leave", "Leave server")
            .icon(IconName::LogOut)
            .group("Support")
            .danger(),
    ]
}

fn nav_in_column(active: &'static str) -> AnyElement {
    div()
        .w(px(216.0))
        .child(SettingsNav::new("nav", items(), active).label("Settings sections"))
        .into_any_element()
}

#[gpui::test]
fn nav_item_is_32_high_padding_10_icon_15_gap_10(cx: &mut TestAppContext) {
    let vcx = open(cx, 800.0, 600.0, || nav_in_column("voice"));
    let item = at(vcx, "nav-item-profile");
    assert_eq!(f(item.size.height), 32.0);
    let icon = at(vcx, "nav-icon-profile");
    assert_eq!(f(icon.left()) - f(item.left()), 10.0, "10 padding");
    assert_eq!(f(icon.size.width), 15.0, "a 15 px icon");
    let label = at(vcx, "nav-label-profile");
    assert_eq!(
        f(label.left()) - f(icon.right()),
        10.0,
        "10 between icon and label"
    );
    let next = at(vcx, "nav-item-devices");
    assert_eq!(f(next.top()) - f(item.bottom()), 2.0, "items 2 apart");
}

/// METRICS.md "Item": hover fills bg-2 and turns the label fg. A painted line keeps its colour, so a non-current item
/// carries an fg copy of its label over the fg-2 one, which the row's group hover shows (opacity 0 → 1, no transition).
/// GPUI gives no painted opacity back to a test, so this checks the layer is there, covers the label exactly, and is
/// absent where hover does not change the label (the current item, a danger item).
#[gpui::test]
fn nav_item_hover_turns_the_label_fg(cx: &mut TestAppContext) {
    let vcx = open(cx, 800.0, 600.0, || nav_in_column("voice"));
    let label = at(vcx, "nav-label-profile");
    let hover = at(vcx, "nav-label-hover-profile");
    assert_eq!(hover, label, "the fg copy lies exactly over the label");
    assert!(
        vcx.debug_bounds("nav-label-hover-voice").is_none(),
        "the current label is fg already"
    );
    assert!(
        vcx.debug_bounds("nav-label-hover-leave").is_none(),
        "a danger label stays danger"
    );
    // Hovering the row keeps the layout as it was (the swap is paint only).
    let item = at(vcx, "nav-item-profile");
    vcx.simulate_mouse_move(item.center(), None, Modifiers::none());
    redraw(vcx);
    assert_eq!(at(vcx, "nav-label-hover-profile"), hover);
}

#[gpui::test]
fn current_item_bar_is_7_from_top_and_bottom(cx: &mut TestAppContext) {
    let vcx = open(cx, 800.0, 600.0, || nav_in_column("voice"));
    let item = at(vcx, "nav-item-voice");
    let bar = at(vcx, "nav-bar-voice");
    assert_eq!(f(bar.top()) - f(item.top()), 7.0);
    assert_eq!(f(item.bottom()) - f(bar.bottom()), 7.0);
    assert_eq!(f(bar.size.width), 2.0);
    assert_eq!(bar.left(), item.left());
    assert!(
        vcx.debug_bounds("nav-bar-profile").is_none(),
        "only the current item"
    );
}

#[gpui::test]
fn group_heading_pads_14_10_6_and_first_is_4(cx: &mut TestAppContext) {
    let vcx = open(cx, 800.0, 600.0, || nav_in_column("voice"));
    let lh = line_height(text::MICRO, 1.5);
    let first = at(vcx, "nav-heading-Account");
    assert_eq!(
        f(first.size.height),
        4.0 + lh + 6.0,
        "the first heading has 4 top"
    );
    let app = at(vcx, "nav-heading-App");
    assert_eq!(f(app.size.height), 14.0 + lh + 6.0, "14 top, 6 bottom");
    let lines = at(vcx, "nav-heading-lines-App");
    assert_eq!(f(lines.left()) - f(app.left()), 10.0, "10 sides");
    assert_eq!(f(app.right()) - f(lines.right()), 10.0);
    let voice = at(vcx, "nav-item-voice");
    assert_eq!(f(voice.top()) - f(app.bottom()), 2.0);
}

#[gpui::test]
fn danger_item_has_rule_10_6_and_danger_label(cx: &mut TestAppContext) {
    let vcx = open(cx, 800.0, 600.0, || nav_in_column("voice"));
    let (list, about, rule, leave) = (
        at(vcx, "settings-nav"),
        at(vcx, "nav-item-about"),
        at(vcx, "nav-rule-leave"),
        at(vcx, "nav-item-leave"),
    );
    assert_eq!(f(rule.size.height), 1.0, "a 1 px rule");
    assert_eq!(
        f(rule.top()) - f(about.bottom()),
        2.0 + 10.0,
        "10 above (and the list's 2)"
    );
    assert_eq!(f(leave.top()) - f(rule.bottom()), 10.0 + 2.0, "10 below");
    assert_eq!(f(rule.left()) - f(list.left()), 6.0, "6 in");
    assert_eq!(f(list.right()) - f(rule.right()), 6.0);
    assert_eq!(label_color(false, true), color::DANGER, "the danger label");
    assert_eq!(label_color(true, true), color::DANGER);
    assert_eq!(label_color(false, false), color::FG_2);
    assert_eq!(label_color(true, false), color::FG);
    // The rule is drawn, not a stop: the tree holds the five links and nothing for the rule.
    let (nodes, _) = tree(vcx);
    let links = nodes.iter().filter(|(_, n)| n.role() == Role::Link).count();
    assert_eq!(links, 5);
    assert!(node(&nodes, Role::Link, "Leave server").is_some());
}

#[gpui::test]
fn version_line_has_border_and_10_above(cx: &mut TestAppContext) {
    let vcx = open(cx, 1280.0, 800.0, || {
        frame()
            .version_line("Dilla 0.2.0-alpha.44")
            .into_any_element()
    });
    let version = at(vcx, "settings-version");
    let text_ = at(vcx, "settings-version-text");
    assert_eq!(
        f(text_.top()) - f(version.top()),
        1.0 + 10.0,
        "1 px border, then 10"
    );
    // text-meta 10.5 at 1.5 (15.75; the line's box is laid out to the whole pixel).
    let lh = line_height(text::META, 1.5);
    assert!(
        (f(text_.size.height) - lh).abs() < 0.5,
        "text-meta 10.5: {text_:?}"
    );
}

#[gpui::test]
fn identity_block_is_36_with_a_32_picture_and_10_gap(cx: &mut TestAppContext) {
    let vcx = open(cx, 800.0, 600.0, || {
        div()
            .w(px(216.0))
            .flex()
            .flex_col()
            .child(IdentityBlock::person(
                tall("test-avatar", 32.0),
                "Sigrid",
                "@sigrid",
            ))
            .child(IdentityBlock::server(
                tall("test-icon", 32.0),
                "Hollow Pines",
                "Server settings · Owner",
            ))
            .into_any_element()
    });
    let block = at(vcx, "settings-identity-person");
    assert!(f(block.size.height) >= 36.0, "min height 36");
    let pic = at(vcx, "settings-identity-picture-person");
    assert_eq!(f(pic.size.width), 32.0);
    assert_eq!(f(pic.left()) - f(block.left()), 6.0, "0 / 6 padding");
    let name = at(vcx, "settings-identity-name-person");
    assert_eq!(f(name.left()) - f(pic.right()), 10.0, "10 gap");
    assert!(vcx.debug_bounds("settings-identity-server").is_some());
}

// ------------------------------------------------------------------------------------------------------ Audience switch

type Picks = Rc<RefCell<Vec<Audience>>>;

fn switch(server: Option<&'static str>, chosen: Audience, picks: Picks) -> AnyElement {
    switch_with(server, None, chosen, picks)
}

fn switch_with(
    server: Option<&'static str>,
    host: Option<&'static str>,
    chosen: Audience,
    picks: Picks,
) -> AnyElement {
    let (server, host) = (server.map(Into::into), host.map(Into::into));
    div()
        .w(px(216.0))
        .child(
            AudienceSwitch::new("audience", "You", server, host, chosen)
                .label("Whose settings")
                .on_change(move |a, _, _| picks.borrow_mut().push(a)),
        )
        .into_any_element()
}

#[gpui::test]
fn audience_switch_is_32_with_two_26_buttons_2_apart(cx: &mut TestAppContext) {
    let picks: Picks = Rc::default();
    let p = picks.clone();
    let vcx = open(cx, 800.0, 600.0, move || {
        switch(Some("Hollow Pines"), Audience::You, p.clone())
    });
    let sw = at(vcx, "audience-switch");
    assert_eq!(f(sw.size.height), 32.0);
    let (you, server) = (at(vcx, "audience-you"), at(vcx, "audience-server"));
    assert_eq!(f(you.size.height), 26.0);
    assert_eq!(f(server.size.height), 26.0);
    assert_eq!(f(server.left()) - f(you.right()), 2.0, "2 apart");
    assert_eq!(you.size.width, server.size.width, "two equal buttons");
    assert_eq!(
        f(you.left()) - f(sw.left()),
        1.0 + 2.0,
        "inside the edge and 2 padding"
    );
    assert_eq!(f(you.top()) - f(sw.top()), 1.0 + 2.0);
}

/// Review focus 5: a tablist named "Whose settings" with a tab per audience, the chosen one selected; Left and Right
/// move between them, Enter and Space choose. With no server (R7) there is one tab.
#[gpui::test]
fn audience_switch_is_a_named_tablist(cx: &mut TestAppContext) {
    let picks: Picks = Rc::default();
    let p = picks.clone();
    let vcx = open(cx, 800.0, 600.0, move || {
        switch(Some("Hollow Pines"), Audience::You, p.clone())
    });
    let (nodes, _) = tree(vcx);
    let list = node(&nodes, Role::TabList, "Whose settings").expect("a named tablist");
    let you = node(&nodes, Role::Tab, "You").expect("the You tab");
    let server = node(&nodes, Role::Tab, "Hollow Pines").expect("the server's tab");
    assert_eq!(you.is_selected(), Some(true), "the chosen one is selected");
    assert_eq!(server.is_selected(), Some(false));
    let tabs: Vec<NodeId> = nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Tab)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(tabs.len(), 2);
    assert_eq!(list.children(), tabs.as_slice(), "the tabs are the list's");

    // One tab stop, on the chosen tab.
    vcx.update(|window, cx| window.focus_next(cx));
    assert_eq!(focused_label(vcx).as_deref(), Some("You"));
    vcx.update(|window, cx| window.focus_next(cx));
    assert_eq!(focused_label(vcx).as_deref(), Some("You"), "one tab stop");
    // Right moves without choosing; Enter chooses.
    vcx.simulate_keystrokes("right");
    assert_eq!(focused_label(vcx).as_deref(), Some("Hollow Pines"));
    assert!(picks.borrow().is_empty(), "moving does not choose");
    press(vcx, "enter");
    assert_eq!(*picks.borrow(), [Audience::Server]);
    // Left moves back; Space chooses.
    vcx.simulate_keystrokes("left");
    assert_eq!(focused_label(vcx).as_deref(), Some("You"));
    press(vcx, "space");
    assert_eq!(*picks.borrow(), [Audience::Server, Audience::You]);

    // R7: no server open, only "You".
    let p = Rc::default();
    let vcx = open(cx, 800.0, 600.0, move || {
        switch(None, Audience::You, Rc::clone(&p))
    });
    let (nodes, _) = tree(vcx);
    assert!(node(&nodes, Role::TabList, "Whose settings").is_some());
    let tabs: Vec<_> = nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Tab)
        .collect();
    assert_eq!(tabs.len(), 1, "one tab");
    assert_eq!(tabs[0].1.label(), Some("You"));
    assert!(
        vcx.debug_bounds("audience-server").is_none(),
        "the server tab is not drawn"
    );
}

/// The people who run the host have a third side, with or without a server open. Left and Right walk the tabs that are
/// drawn, wrapping at both ends, and choose nothing.
#[gpui::test]
fn arrows_walk_the_tabs_that_are_there(cx: &mut TestAppContext) {
    for (server, host, names) in [
        (Some("Server"), Some("Host"), &["You", "Server", "Host"][..]),
        (None, Some("Host"), &["You", "Host"][..]),
        (Some("Server"), None, &["You", "Server"][..]),
    ] {
        let picks: Picks = Rc::default();
        let p = picks.clone();
        let vcx = open(cx, 800.0, 600.0, move || {
            switch_with(server, host, Audience::You, p.clone())
        });
        vcx.update(|window, cx| window.focus_next(cx));
        for (key, order) in [
            (
                "right",
                names.iter().skip(1).chain([&"You"]).collect::<Vec<_>>(),
            ),
            ("left", names.iter().rev().collect()),
        ] {
            for name in order {
                vcx.simulate_keystrokes(key);
                assert_eq!(
                    focused_label(vcx).as_deref(),
                    Some(*name),
                    "{key} in {names:?}"
                );
            }
        }
        vcx.simulate_keystrokes("end");
        assert_eq!(focused_label(vcx).as_deref(), names.last().copied());
        vcx.simulate_keystrokes("home");
        assert_eq!(focused_label(vcx).as_deref(), Some("You"));
        assert!(picks.borrow().is_empty(), "walking chooses nothing");
        if host.is_some() {
            vcx.simulate_keystrokes("end");
            press(vcx, "enter");
            assert_eq!(*picks.borrow(), [Audience::Host]);
        }
    }
}

/// A side that went (the server was left, the person runs the host no longer) is not the chosen one: "You" is, and the
/// switch keeps its one tab stop.
#[gpui::test]
fn a_chosen_side_that_went_leaves_you_chosen(cx: &mut TestAppContext) {
    for chosen in [Audience::Server, Audience::Host] {
        let vcx = open(cx, 800.0, 600.0, move || {
            switch_with(None, None, chosen, Rc::default())
        });
        let (nodes, _) = tree(vcx);
        let you = node(&nodes, Role::Tab, "You").expect("the You tab");
        assert_eq!(you.is_selected(), Some(true), "{chosen:?}");
        vcx.update(|window, cx| window.focus_next(cx));
        assert_eq!(focused_label(vcx).as_deref(), Some("You"), "{chosen:?}");
    }
}

/// q05: the count stands at the row's end in `--fg-2`, and a reader hears it in words with the label.
#[gpui::test]
fn a_nav_row_with_a_count_says_it_in_words(cx: &mut TestAppContext) {
    let vcx = open(cx, 800.0, 600.0, || {
        let reports = NavItem::new("reports", "Reports").count(9, "Reports, 9 open");
        div()
            .w(px(216.0))
            .child(SettingsNav::new("nav", vec![reports], "reports").label("Settings"))
            .into_any_element()
    });
    let (nodes, _) = tree(vcx);
    assert!(node(&nodes, Role::Link, "Reports, 9 open").is_some());
    assert!(node(&nodes, Role::Link, "Reports").is_none());
    let (row, count) = (at(vcx, "nav-item-reports"), at(vcx, "nav-count-reports"));
    assert_eq!(f(row.right()) - f(count.right()), 10.0, "the row's padding");
}

/// The Host side's identity (q02): the kit's own block, the picture on `--surface-hi` and the name in the text face.
#[gpui::test]
fn the_host_identity_is_36_with_a_32_picture(cx: &mut TestAppContext) {
    let vcx = open(cx, 800.0, 600.0, || {
        div()
            .w(px(216.0))
            .child(IdentityBlock::host(
                "dilla.example",
                "This host · Host admin",
            ))
            .into_any_element()
    });
    assert_eq!(f(at(vcx, "settings-identity-host").size.height), 36.0);
    assert_eq!(
        f(at(vcx, "settings-identity-picture-host").size.width),
        32.0
    );
}

// -------------------------------------------------------------------------------------------------------- Search field

#[gpui::test]
fn search_field_is_32_with_icon_10_and_text_32_from_left(cx: &mut TestAppContext) {
    let typed: Rc<RefCell<Vec<String>>> = Rc::default();
    let keys: Rc<RefCell<Vec<String>>> = Rc::default();
    let (t, k) = (typed.clone(), keys.clone());
    let vcx = open(cx, 800.0, 600.0, move || {
        let (t, k) = (t.clone(), k.clone());
        div()
            .w(px(216.0))
            .child(
                NavSearch::new("search", "", "Search settings")
                    .on_input(move |v, _, _| t.borrow_mut().push(v.to_owned()))
                    .on_key(move |key, _, _| {
                        k.borrow_mut().push(key.key.clone());
                        key.key == "escape"
                    }),
            )
            .into_any_element()
    });
    let field = at(vcx, "nav-search");
    assert_eq!(f(field.size.height), 32.0);
    let icon = at(vcx, "nav-search-icon");
    assert_eq!(
        f(icon.left()) - f(field.left()),
        10.0,
        "the icon 10 from the left"
    );
    assert_eq!(f(icon.size.width), 13.0, "a 13 px icon");
    // Centred: (32 − 13) / 2 is 9.5, laid out to the whole pixel.
    assert!(
        (f(icon.center().y) - f(field.center().y)).abs() <= 0.5,
        "centred: {icon:?} in {field:?}"
    );
    let input = at(vcx, "nav-search-input");
    assert_eq!(
        f(input.left()) - f(field.left()),
        32.0,
        "the text 32 from the left"
    );
    assert_eq!(
        f(field.right()) - f(input.right()),
        10.0,
        "10 right padding"
    );
    let (nodes, _) = tree(vcx);
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.role() == Role::TextInput && n.label() == Some("Search settings")),
        "a named text field"
    );
    // Typing reaches the host; Escape is the host's.
    vcx.update(|window, cx| window.focus_next(cx));
    vcx.simulate_input("voi");
    assert_eq!(typed.borrow().last().map(String::as_str), Some("voi"));
    vcx.simulate_keystrokes("escape");
    assert!(keys.borrow().iter().any(|k| k == "escape"));
}

#[gpui::test]
fn results_replace_the_list_with_count_heading_and_two_line_items(cx: &mut TestAppContext) {
    let opened: Rc<RefCell<Vec<String>>> = Rc::default();
    let o = opened.clone();
    let vcx = open(cx, 800.0, 600.0, move || {
        let o = o.clone();
        div()
            .w(px(216.0))
            .child(
                SettingsNav::new("nav", items(), "voice")
                    .label("Settings sections")
                    .results(
                        "2 results",
                        vec![
                            NavResult {
                                id: "voice.ptt".into(),
                                label: "Push to talk".into(),
                                crumb: "You / Voice & audio".into(),
                            },
                            NavResult {
                                id: "roles.list".into(),
                                label: "Roles".into(),
                                crumb: "Hollow Pines / Roles".into(),
                            },
                        ],
                    )
                    .on_result(move |id, _, _| o.borrow_mut().push(id.to_owned())),
            )
            .into_any_element()
    });
    assert!(
        vcx.debug_bounds("nav-item-profile").is_none(),
        "the list is replaced"
    );
    let heading = at(vcx, "nav-results-heading");
    let lh = line_height(text::MICRO, 1.5);
    assert_eq!(
        f(heading.size.height),
        4.0 + lh + 6.0,
        "a (first) group heading"
    );
    let result = at(vcx, "nav-result-voice.ptt");
    let two_lines = line_height(text::SM, 1.35) + line_height(text::META, 1.35);
    // 16.875 + 14.175 at line height 1.35; the boxes are laid out to the whole pixel.
    assert!(
        (f(result.size.height) - (7.0 + two_lines + 7.0)).abs() < 0.5,
        "7 / 10 padding, two lines: {result:?}"
    );
    let label = at(vcx, "nav-result-label-voice.ptt");
    assert_eq!(f(label.left()) - f(result.left()), 10.0);
    assert_eq!(f(label.top()) - f(result.top()), 7.0);
    let crumb = at(vcx, "nav-result-crumb-voice.ptt");
    assert_eq!(
        crumb.top(),
        label.bottom(),
        "the breadcrumb under the label"
    );
    let (nodes, _) = tree(vcx);
    let ptt = node(&nodes, Role::Link, "Push to talk").expect("a result link");
    assert_eq!(ptt.description(), Some("You / Voice & audio"));
    assert!(node(&nodes, Role::Link, "Profile").is_none());
    vcx.simulate_click(result.center(), Modifiers::none());
    assert_eq!(*opened.borrow(), ["voice.ptt"]);
}

// ------------------------------------------------------------------------------------------------------- Section header

fn head_with(intro: &'static str) -> AnyElement {
    div()
        .w(px(900.0))
        .flex()
        .flex_col()
        .child(section_head("You", "Voice & audio", intro))
        .child(tall("test-group", 40.0))
        .into_any_element()
}

#[gpui::test]
fn section_header_crumb_title_intro_spacing_4_4_and_22_to_first_group(cx: &mut TestAppContext) {
    let vcx = open(cx, 1000.0, 600.0, || {
        head_with("Your microphone, speakers and calls.")
    });
    let (crumb, title, intro, group) = (
        at(vcx, "section-crumb"),
        at(vcx, "section-title"),
        at(vcx, "section-intro"),
        at(vcx, "test-group"),
    );
    assert_eq!(f(crumb.size.height), line_height(text::MICRO, 1.5));
    assert_eq!(
        f(title.top()) - f(crumb.bottom()),
        4.0,
        "the title 4 under the crumb"
    );
    assert_eq!(f(title.size.height), 28.0, "line height 28");
    assert_eq!(
        f(intro.top()) - f(title.bottom()),
        4.0,
        "the intro 4 under the title"
    );
    assert_eq!(f(intro.size.height), 18.0, "one 18 line");
    assert_eq!(
        f(group.top()) - f(intro.bottom()),
        22.0,
        "22 to the first group"
    );
    let (nodes, _) = tree(vcx);
    let heading = node(&nodes, Role::Heading, "Voice & audio").expect("the title is a heading");
    assert_eq!(heading.level(), Some(2));
    assert!(
        node(
            &nodes,
            Role::Paragraph,
            "Your microphone, speakers and calls."
        )
        .is_some()
    );
}

#[gpui::test]
fn intro_max_width_560(cx: &mut TestAppContext) {
    let vcx = open(cx, 1000.0, 600.0, || {
        head_with(
            "Members get the permissions of every role they hold. A higher role outranks the ones below it, and you can \
             change only roles below your own highest role.",
        )
    });
    let intro = at(vcx, "section-intro");
    assert!(f(intro.size.width) <= 560.0, "at most 560: {intro:?}");
    assert!(f(intro.size.height) >= 36.0, "it wraps: {intro:?}");
}

// ----------------------------------------------------------------------------------------------------------- Draft bar

#[gpui::test]
fn draft_bar_is_52_high_bottom_20_left_284_max_720(cx: &mut TestAppContext) {
    for (w, width) in [(1280.0, 720.0), (1000.0, 1000.0 - 284.0 - 40.0)] {
        let vcx = open(cx, w, 800.0, || {
            frame()
                .draft_bar(draft(DraftState::Unsaved { can_save: true }))
                .into_any_element()
        });
        let bar = at(vcx, "draft-bar");
        assert_eq!(f(bar.size.height), 52.0);
        assert_eq!(800.0 - f(bar.bottom()), 20.0, "bottom 20");
        assert_eq!(f(bar.left()), 284.0, "the column's left edge");
        assert_eq!(
            f(bar.size.width),
            width,
            "max 720, right at least 40 (window {w})"
        );
        // Padding 10 / 10 / 10 / 16 inside the 1 px edge.
        let status = at(vcx, "draft-bar-status");
        assert_eq!(f(status.left()) - f(bar.left()), 1.0 + 16.0);
        let save = at(vcx, "draft-bar-save");
        assert_eq!(f(bar.right()) - f(save.right()), 1.0 + 10.0);
        assert_eq!(f(save.size.height), 30.0, "30 px buttons");
        assert_eq!(save.center().y, bar.center().y, "centred in the bar");
    }
    // In a 1600 window the frame is centred: the bar keeps 284 from the frame's left.
    let vcx = open(cx, 1600.0, 800.0, || {
        frame()
            .draft_bar(draft(DraftState::Unsaved { can_save: true }))
            .into_any_element()
    });
    assert_eq!(f(at(vcx, "draft-bar").left()), 160.0 + 284.0);
}

#[gpui::test]
fn draft_bar_saved_state_announces_politely(cx: &mut TestAppContext) {
    let vcx = open(cx, 1280.0, 800.0, || {
        frame()
            .draft_bar(draft(DraftState::Saved))
            .into_any_element()
    });
    let (nodes, _) = tree(vcx);
    let saved = node(&nodes, Role::Status, "Saved").expect("a status named Saved");
    assert_eq!(saved.live(), Some(Live::Polite), "polite");
    assert!(
        node(&nodes, Role::Button, "Save").is_none(),
        "no buttons once saved"
    );
    assert!(node(&nodes, Role::Button, "Reset").is_none());
}

#[gpui::test]
fn draft_bar_failed_state_has_danger_border_and_keeps_buttons(cx: &mut TestAppContext) {
    assert_eq!(draft_border(DraftState::Failed), color::DANGER_BORDER);
    assert_eq!(
        draft_border(DraftState::Unsaved { can_save: true }),
        color::HAIRLINE_2
    );
    assert_eq!(draft_border(DraftState::Saving), color::HAIRLINE_2);
    let saves = Rc::new(std::cell::Cell::new(0));
    let resets = Rc::new(std::cell::Cell::new(0));
    let (s, r) = (saves.clone(), resets.clone());
    let vcx = open(cx, 1280.0, 800.0, move || {
        let (s, r) = (s.clone(), r.clone());
        frame()
            .draft_bar(
                draft(DraftState::Failed)
                    .on_save(move |_, _| s.set(s.get() + 1))
                    .on_reset(move |_, _| r.set(r.get() + 1)),
            )
            .into_any_element()
    });
    let (nodes, _) = tree(vcx);
    assert!(
        node(
            &nodes,
            Role::Status,
            "Changes could not be saved. Try again."
        )
        .is_some()
    );
    let save = node(&nodes, Role::Button, "Save").expect("Save stays");
    assert!(!save.is_disabled());
    assert!(node(&nodes, Role::Button, "Reset").is_some(), "Reset stays");
    let save = at(vcx, "draft-bar-save");
    vcx.simulate_click(save.center(), Modifiers::none());
    assert_eq!(saves.get(), 1, "Save tries again");
    let reset = at(vcx, "draft-bar-reset");
    vcx.simulate_click(reset.center(), Modifiers::none());
    assert_eq!(resets.get(), 1);
}

#[gpui::test]
fn draft_bar_save_is_disabled_when_cannot_save(cx: &mut TestAppContext) {
    let vcx = open(cx, 1280.0, 800.0, || {
        frame()
            .draft_bar(draft(DraftState::Unsaved { can_save: false }))
            .into_any_element()
    });
    let (nodes, _) = tree(vcx);
    assert!(node(&nodes, Role::Status, "Unsaved changes").is_some());
    let save = node(&nodes, Role::Button, "Save").expect("Save is drawn");
    assert!(save.is_disabled(), "Save is disabled");
    let reset = node(&nodes, Role::Button, "Reset").expect("Reset is drawn");
    assert!(!reset.is_disabled(), "Reset still works");
}
