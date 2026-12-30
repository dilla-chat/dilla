//! The log's message text selection (plan 2026-12-07). Task 1: a message draws its inset focus ring only while the focus
//! in it arrived by keyboard; a press shows none. The fixture is `parity/fixtures/messages/selection.json`: s1 ada
//! `hello brave new world`, s2 bjorn `second **bold** line`, s3 ada a link, s4 mira a code card, s5 ada an emoji,
//! s6 ada a grouped follow-up of s5 (its body under the hover toolbar).
//!
//! Run with `cargo test -p dilla-desktop --features automation --test selection`.

#![cfg(feature = "automation")]

use std::path::{Path, PathBuf};

use gpui::{
    Bounds, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px,
};

use dilla_desktop::screens::messages::selection::{self, LogSelection, Pane, Unit};
use dilla_desktop::screens::messages::ui;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures")
        .join(format!("{name}.json"))
}

fn app(cx: &mut TestAppContext) -> &mut VisualTestContext {
    app_of(cx, "messages/selection")
}

/// Fixture `name`'s app in a test window.
fn app_of<'a>(cx: &'a mut TestAppContext, name: &str) -> &'a mut VisualTestContext {
    use dilla_desktop::app::{AppView, Launch};
    let loaded =
        dilla_desktop::fixture::Fixture::load(&fixture(name), None).expect("the fixture loads");
    cx.update(dilla_desktop::install);
    let (_app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    // A real window is active: GPUI's focus-in listeners (the ring's latch) fire only for an active window.
    // Paint once more so the probes record this frame.
    vcx.update(|window, _| {
        window.activate_window();
        window.refresh();
    });
    vcx.run_until_parked();
    vcx
}

fn click(vcx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
}

/// The bounds the automation probe `id` recorded at the last paint.
fn probed(vcx: &mut VisualTestContext, id: &str) -> Bounds<Pixels> {
    let window = vcx.update(|window, _| window.window_handle().window_id());
    dilla_desktop::automation::probed(window, id).expect("the probe is drawn")
}

/// The centre of the nth message's row (s1 is 0).
fn row_centre(vcx: &mut VisualTestContext, n: usize) -> gpui::Point<Pixels> {
    probed(vcx, &format!("message-row-{n}")).center()
}

/// One key press, sent as the platform's key-down event: unlike `simulate_keystrokes` (which skips the window's input
/// modality), it makes GPUI see keyboard input, as a real press does.
fn press(vcx: &mut VisualTestContext, keys: &'static str) {
    let keystroke = gpui::Keystroke::parse(keys).expect("a valid key");
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke,
        is_held: false,
        prefer_character_input: false,
    });
    vcx.run_until_parked();
}

/// The key-up that follows `press`.
fn release(vcx: &mut VisualTestContext, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).expect("a valid key");
    vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    vcx.run_until_parked();
}

/// The row whose own focus handle holds the focus.
fn focused_row(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|window, cx| {
        ui::handle(window, cx).and_then(|ui| {
            ui.read(cx)
                .row_focus
                .iter()
                .find(|(_, h)| h.is_focused(window))
                .map(|(k, _)| k.clone())
        })
    })
}

/// The row the last frame drew with the focus ring.
fn ringed(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|window, cx| ui::handle(window, cx).and_then(|ui| ui.read(cx).ringed.clone()))
}

/// Focus the composer, then Shift+Tab until a row holds the focus.
fn tab_onto_a_row(vcx: &mut VisualTestContext) -> String {
    let field = probed(vcx, "composer");
    click(vcx, field.center());
    let mut presses = 0;
    while focused_row(vcx).is_none() && presses < 8 {
        press(vcx, "shift-tab");
        vcx.run_until_parked();
        presses += 1;
    }
    focused_row(vcx).expect("Shift+Tab reached a row")
}

#[gpui::test]
fn a_click_on_a_message_draws_no_ring(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let at = row_centre(vcx, 0);
    click(vcx, at);
    assert_eq!(
        focused_row(vcx).as_deref(),
        Some("s1"),
        "the press took the row"
    );
    assert_eq!(ringed(vcx), None, "a press draws no ring");
}

#[gpui::test]
fn tab_onto_a_message_draws_the_ring_and_a_mouse_move_keeps_it(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let key = tab_onto_a_row(vcx);
    assert_eq!(ringed(vcx), Some(key.clone()), "Tab draws the ring");
    let at = row_centre(vcx, 0);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(ringed(vcx), Some(key), "a mouse move keeps the ring");
}

#[gpui::test]
fn arrowing_onto_a_message_draws_the_ring(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let at = row_centre(vcx, 0);
    click(vcx, at);
    assert_eq!(ringed(vcx), None);
    press(vcx, "down");
    vcx.run_until_parked();
    assert_eq!(focused_row(vcx).as_deref(), Some("s2"));
    assert_eq!(ringed(vcx).as_deref(), Some("s2"));
}

#[gpui::test]
fn a_click_after_keyboard_use_clears_the_ring(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let at = row_centre(vcx, 0);
    click(vcx, at);
    press(vcx, "down");
    vcx.run_until_parked();
    assert_eq!(ringed(vcx).as_deref(), Some("s2"));
    let at = row_centre(vcx, 1);
    click(vcx, at);
    assert_eq!(focused_row(vcx).as_deref(), Some("s2"));
    assert_eq!(ringed(vcx), None, "the press clears the ring");
}

/// Ruling R6: only navigation keys latch the ring on. Ctrl+C after a press leaves it off.
#[gpui::test]
fn a_copy_key_after_a_click_does_not_bring_the_ring_back(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let at = row_centre(vcx, 0);
    click(vcx, at);
    assert_eq!(ringed(vcx), None);
    press(vcx, "ctrl-c");
    vcx.run_until_parked();
    assert_eq!(focused_row(vcx).as_deref(), Some("s1"));
    assert_eq!(ringed(vcx), None, "Ctrl+C is not navigation");
}

// Task 5: pointer selection in the log.

/// The window point of char `offset` of row `key`, from the last frame.
fn at(vcx: &mut VisualTestContext, key: &str, offset: usize) -> gpui::Point<Pixels> {
    vcx.update(|window, cx| selection::window_point_of(window, cx, key, offset))
        .expect("the row is drawn")
}

/// The window's selection.
fn sel(vcx: &mut VisualTestContext) -> Option<LogSelection> {
    vcx.update(|window, cx| ui::handle(window, cx).and_then(|ui| ui.read(cx).selection.clone()))
}

fn keys(order: &[&str]) -> Vec<String> {
    order.iter().map(|k| (*k).to_owned()).collect()
}

/// The selection's endpoints in the order `order`, as (key, offset).
fn ends(vcx: &mut VisualTestContext, order: &[&str]) -> ((String, usize), (String, usize)) {
    let order = keys(order);
    let s = sel(vcx).expect("a selection");
    let (a, b) = s.ordered(&order).expect("both ends in the log");
    ((a.key.clone(), a.offset), (b.key.clone(), b.offset))
}

const ORDER: [&str; 5] = ["s1", "s2", "s3", "s4", "s5"];

fn down(vcx: &mut VisualTestContext, p: Point<Pixels>, modifiers: Modifiers, clicks: usize) {
    vcx.simulate_event(gpui::MouseDownEvent {
        position: p,
        modifiers,
        button: MouseButton::Left,
        click_count: clicks,
        first_mouse: false,
    });
    vcx.run_until_parked();
}

fn up(vcx: &mut VisualTestContext, p: Point<Pixels>, clicks: usize) {
    vcx.simulate_event(gpui::MouseUpEvent {
        position: p,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: clicks,
    });
    vcx.run_until_parked();
}

/// A move with the left button held.
fn drag_move(vcx: &mut VisualTestContext, p: Point<Pixels>) {
    vcx.simulate_mouse_move(p, Some(MouseButton::Left), Modifiers::none());
    vcx.run_until_parked();
}

fn drag(vcx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    down(vcx, from, Modifiers::none(), 1);
    drag_move(vcx, to);
    up(vcx, to, 1);
}

fn clipboard(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()))
}

fn log_bounds(vcx: &mut VisualTestContext) -> Bounds<Pixels> {
    vcx.update(|window, cx| selection::pane_bounds(window, cx, Pane::Log))
        .expect("the log is drawn")
}

#[gpui::test]
fn dragging_selects_within_a_message(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    assert_eq!(
        ends(vcx, &ORDER),
        (("s1".to_owned(), 6), ("s1".to_owned(), 11))
    );
    assert!(!sel(vcx).unwrap().dragging, "the up ends the drag");
}

#[gpui::test]
fn a_drag_across_two_messages_spans_both(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s2", 6));
    drag(vcx, from, to);
    let s = sel(vcx).expect("a selection");
    let order = keys(&ORDER);
    assert_eq!(s.range_in("s1", &order, 21), Some(6..21));
    assert_eq!(s.range_in("s2", &order, 18), Some(0..6));
    assert_eq!(s.range_in("s3", &order, 9), None);
}

#[gpui::test]
fn a_double_click_selects_a_word(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let p = at(vcx, "s1", 8);
    down(vcx, p, Modifiers::none(), 1);
    up(vcx, p, 1);
    down(vcx, p, Modifiers::none(), 2);
    up(vcx, p, 2);
    let s = sel(vcx).expect("a selection");
    assert_eq!(s.range_in("s1", &keys(&ORDER), 21), Some(6..11));
    assert_eq!(s.unit, Unit::Word);
}

#[gpui::test]
fn a_triple_click_selects_the_line(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let p = at(vcx, "s4", 2);
    down(vcx, p, Modifiers::none(), 3);
    up(vcx, p, 3);
    let s = sel(vcx).expect("a selection");
    assert_eq!(s.range_in("s4", &keys(&ORDER), 7), Some(0..7), "echo hi");
    assert_eq!(s.unit, Unit::Line);
}

#[gpui::test]
fn shift_click_extends_the_selection(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (first, then) = (at(vcx, "s1", 0), at(vcx, "s2", 6));
    down(vcx, first, Modifiers::none(), 1);
    up(vcx, first, 1);
    down(vcx, then, Modifiers::shift(), 1);
    up(vcx, then, 1);
    assert_eq!(
        ends(vcx, &ORDER),
        (("s1".to_owned(), 0), ("s2".to_owned(), 6))
    );
}

#[gpui::test]
fn a_link_still_opens_on_a_single_click(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let link = vcx
        .debug_bounds("message-link-s3-0-0")
        .expect("the link is drawn");
    click(vcx, link.center());
    assert_eq!(vcx.opened_url().as_deref(), Some("https://example.com/a"));
    assert!(sel(vcx).is_none(), "a link press starts no selection");
}

#[gpui::test]
fn a_drag_that_ends_on_a_link_opens_nothing(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let from = at(vcx, "s3", 0);
    let link = vcx
        .debug_bounds("message-link-s3-0-0")
        .expect("the link is drawn")
        .center();
    down(vcx, from, Modifiers::none(), 1);
    drag_move(vcx, link);
    up(vcx, link, 1);
    assert_eq!(vcx.opened_url(), None);
    assert!(!sel(vcx).expect("a selection").is_empty());
}

#[gpui::test]
fn the_code_copy_and_the_toolbar_still_act_and_start_no_selection(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let copy = vcx.debug_bounds("code-copy-s4-0").expect("the card's Copy");
    click(vcx, copy.center());
    assert_eq!(clipboard(vcx).as_deref(), Some("echo hi"));
    assert!(sel(vcx).is_none(), "Copy starts no selection");
    // s6 is a grouped follow-up: its body starts 1px under its top, so the hover toolbar (12px above the row's top,
    // about 30px tall) lies over the body's first line.
    let hover = row_centre(vcx, 5);
    vcx.simulate_mouse_move(hover, None, Modifiers::none());
    vcx.run_until_parked();
    let reply = probed(vcx, "message-action-reply-5");
    let body_top = at(vcx, "s6", 0).y;
    assert!(
        reply.bottom() > body_top,
        "the button lies over the follow-up's text"
    );
    // A press with a little jitter while held, then the release on the button.
    let jitter = gpui::point(reply.center().x + px(2.), reply.center().y + px(1.));
    down(vcx, reply.center(), Modifiers::none(), 1);
    drag_move(vcx, jitter);
    up(vcx, jitter, 1);
    assert!(
        vcx.debug_bounds("reply-bar").is_some(),
        "the reply bar opens"
    );
    assert!(sel(vcx).is_none(), "a toolbar press starts no selection");
}

#[gpui::test]
fn a_click_elsewhere_clears_the_selection(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    assert!(sel(vcx).is_some());
    let log = log_bounds(vcx);
    click(vcx, gpui::point(log.center().x, log.top() + px(8.)));
    assert!(sel(vcx).is_none());
}

#[gpui::test]
fn a_channel_switch_clears_the_selection(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    assert!(sel(vcx).is_some());
    vcx.simulate_keystrokes("alt-down");
    vcx.run_until_parked();
    assert!(
        vcx.update(|window, cx| selection::window_point_of(window, cx, "s1", 0))
            .is_none(),
        "on #random"
    );
    // The row that held the focus left with its channel: the composer takes it back for the shell's keys.
    let field = probed(vcx, "composer");
    click(vcx, field.center());
    vcx.simulate_keystrokes("alt-up");
    vcx.run_until_parked();
    assert!(
        vcx.update(|window, cx| selection::window_point_of(window, cx, "s1", 0))
            .is_some(),
        "back on #general"
    );
    assert!(sel(vcx).is_none());
}

#[gpui::test]
fn a_selection_alone_writes_no_clipboard(cx: &mut TestAppContext) {
    let vcx = app(cx);
    assert_eq!(clipboard(vcx), None);
    let (from, to) = (at(vcx, "s1", 0), at(vcx, "s2", 6));
    drag(vcx, from, to);
    assert!(!sel(vcx).unwrap().is_empty());
    assert_eq!(clipboard(vcx), None);
}

#[gpui::test]
fn selecting_keeps_the_rows_accessible_name(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    let names: Vec<String> = vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        window
            .a11y_tree_update()
            .expect("a frame with accessibility on")
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == gpui::accesskit::Role::Article)
            .filter_map(|(_, n)| n.label().map(str::to_owned))
            .collect()
    });
    assert!(
        !sel(vcx).expect("still selected").is_empty(),
        "still selected"
    );
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("Ada, ") && n.ends_with(": hello brave new world")),
        "{} article names",
        names.len()
    );
}

#[gpui::test]
fn a_drag_past_the_bottom_edge_scrolls_and_keeps_earlier_rows_selected(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "messages/selection-long");
    let log = log_bounds(vcx);
    // To the top: the wheel leaves the end.
    vcx.simulate_mouse_move(log.center(), None, Modifiers::none());
    vcx.run_until_parked();
    for _ in 0..20 {
        vcx.simulate_event(gpui::ScrollEvent {
            position: log.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(300.))),
            ..Default::default()
        });
        vcx.run_until_parked();
    }
    let first = at(vcx, "l01", 0);
    down(vcx, first, Modifiers::none(), 1);
    let below = gpui::point(log.center().x, log.bottom() + px(40.));
    drag_move(vcx, below);
    // Ruling R13: frames until the last row is drawn in view, bounded by the log's rows. Each frame scrolls 10px here
    // (40px / 4) and a one-line row is under 80px, so eight frames a row scroll past all of them.
    let rows = 60;
    let mut frames = 0;
    let in_view = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| selection::window_point_of(window, cx, "l60", 0))
            .is_some_and(|p| p.y < log.bottom())
    };
    while !in_view(vcx) {
        assert!(
            frames < rows * 8,
            "the drag scrolled the last row into view"
        );
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        vcx.update(|window, cx| window.simulate_next_frame(cx));
        vcx.run_until_parked();
        frames += 1;
    }
    up(vcx, below, 1);
    let order: Vec<String> = (1..=60).map(|i| format!("l{i:02}")).collect();
    let order: Vec<&str> = order.iter().map(String::as_str).collect();
    assert_eq!(
        ends(vcx, &order),
        (("l01".to_owned(), 0), ("l60".to_owned(), 7))
    );
    // Line 01 took the focus on the press, and the focused (active) row is always drawn; line 02 is the earliest row
    // that left the drawn window, and the selection still covers it whole.
    let drawn = vcx.update(|window, cx| selection::drawn_rows(window, cx));
    assert!(
        !drawn.iter().any(|k| k == "l02"),
        "line 02 scrolled out of the drawn rows"
    );
    let order: Vec<String> = order.iter().map(|k| (*k).to_owned()).collect();
    assert_eq!(
        sel(vcx).expect("a selection").range_in("l02", &order, 7),
        Some(0..7)
    );
}

/// Ruling R12: opening the editor on a row that holds an endpoint clears the selection.
#[gpui::test]
fn an_edit_of_a_selected_row_clears_the_selection(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s4", 0), at(vcx, "s4", 4));
    drag(vcx, from, to);
    assert!(sel(vcx).is_some());
    vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        let ctx = ui.read(cx).ctx.clone().expect("drawn");
        let channel = ctx.channel.expect("a channel");
        let item = ctx.state.timelines[&channel]
            .items
            .iter()
            .find(|i| i.key == "s4")
            .cloned()
            .expect("s4");
        ui.update(cx, |u, cx| u.begin_edit(&ctx, &item, window, cx));
    });
    vcx.run_until_parked();
    assert!(sel(vcx).is_none());
}

/// Ruling R12: asking to delete a row that holds an endpoint clears the selection; another row's delete keeps it.
#[gpui::test]
fn a_delete_of_a_selected_row_clears_the_selection(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 0), at(vcx, "s1", 4));
    drag(vcx, from, to);
    let ask = |vcx: &mut VisualTestContext, key: &str| {
        vcx.update(|window, cx| {
            let ui = ui::handle(window, cx).expect("the log");
            let ctx = ui.read(cx).ctx.clone().expect("drawn");
            let channel = ctx.channel.expect("a channel");
            let msg = ctx.state.timelines[&channel]
                .items
                .iter()
                .find(|i| i.key == key)
                .and_then(|i| i.msg_id)
                .expect("a message");
            ui.update(cx, |u, cx| {
                u.ask_delete(channel, msg, cx);
                u.cancel_delete(cx);
            });
        });
        vcx.run_until_parked();
    };
    ask(vcx, "s2");
    assert!(sel(vcx).is_some(), "another row's delete keeps it");
    ask(vcx, "s1");
    assert!(sel(vcx).is_none());
}

// Task 6: Ctrl/Cmd+C copies, Escape clears, "Copied" is announced.

/// The platform's copy and select-all chords.
const COPY: &str = if cfg!(target_os = "macos") {
    "cmd-c"
} else {
    "ctrl-c"
};
const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "cmd-a"
} else {
    "ctrl-a"
};

fn announced(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|window, cx| {
        dilla_desktop_ui::a11y::last_announcement(window, cx).map(|s| s.to_string())
    })
}

/// The accessible names of the drawn message articles.
fn article_names(vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        window
            .a11y_tree_update()
            .expect("a frame with accessibility on")
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == gpui::accesskit::Role::Article)
            .filter_map(|(_, n)| n.label().map(str::to_owned))
            .collect()
    })
}

/// The time in the name of the row whose name starts with `author`: the text between "{author}, " and ": ".
fn time_of(names: &[String], author: &str) -> String {
    let name = names
        .iter()
        .find(|n| n.starts_with(&format!("{author}, ")))
        .unwrap_or_else(|| panic!("a row by {author}"));
    let rest = &name[author.len() + 2..];
    rest[..rest.find(": ").expect("a time before the body")].to_owned()
}

/// Copies with the platform's chord and lets the app settle.
fn copy(vcx: &mut VisualTestContext) {
    vcx.simulate_keystrokes(COPY);
    vcx.run_until_parked();
}

/// Sets the selection's endpoint offsets, as a drag that landed there would.
fn set_ends(vcx: &mut VisualTestContext, anchor: usize, head: usize) {
    vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        ui.update(cx, |u, _| {
            let s = u.selection.as_mut().expect("selected");
            s.anchor.offset = anchor;
            s.head.offset = head;
        });
    });
}

#[gpui::test]
fn dragging_across_words_and_ctrl_c_copies_them(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 15));
    drag(vcx, from, to);
    assert_eq!(clipboard(vcx), None, "a selection alone copies nothing");
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("brave new"));
    assert_eq!(announced(vcx).as_deref(), Some("Copied"));
}

#[gpui::test]
fn a_selection_across_two_messages_copies_each_with_its_author_and_time(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let names = article_names(vcx);
    let (t1, t2) = (time_of(&names, "Ada"), time_of(&names, "Björn"));
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s2", 6));
    drag(vcx, from, to);
    copy(vcx);
    assert_eq!(
        clipboard(vcx),
        Some(format!("Ada, {t1}\nbrave new world\nBjörn, {t2}\nsecond"))
    );
}

#[gpui::test]
fn a_double_clicked_word_copies(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let p = at(vcx, "s1", 8);
    down(vcx, p, Modifiers::none(), 1);
    up(vcx, p, 1);
    down(vcx, p, Modifiers::none(), 2);
    up(vcx, p, 2);
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("brave"));
}

#[gpui::test]
fn markdown_copies_as_shown(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s2", 0), at(vcx, "s2", 10));
    drag(vcx, from, to);
    // The whole row: its end is past the last glyph.
    set_ends(vcx, 0, usize::MAX);
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("second bold line"));
}

#[gpui::test]
fn an_emoji_copies_whole(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s5", 0), at(vcx, "s5", 3));
    drag(vcx, from, to);
    // One char into the emoji's two codepoints: the copy still holds both.
    set_ends(vcx, 0, 1);
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("👍🏽"));
}

#[gpui::test]
fn a_copy_includes_rows_that_are_no_longer_drawn(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "messages/selection-long");
    let log = log_bounds(vcx);
    vcx.simulate_mouse_move(log.center(), None, Modifiers::none());
    vcx.run_until_parked();
    for _ in 0..20 {
        vcx.simulate_event(gpui::ScrollEvent {
            position: log.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(300.))),
            ..Default::default()
        });
        vcx.run_until_parked();
    }
    let first = at(vcx, "l01", 0);
    down(vcx, first, Modifiers::none(), 1);
    let below = gpui::point(log.center().x, log.bottom() + px(40.));
    drag_move(vcx, below);
    let mut frames = 0;
    while !vcx
        .update(|window, cx| selection::window_point_of(window, cx, "l60", 0))
        .is_some_and(|p| p.y < log.bottom())
    {
        assert!(frames < 60 * 8, "the drag scrolled the last row into view");
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        vcx.update(|window, cx| window.simulate_next_frame(cx));
        vcx.run_until_parked();
        frames += 1;
    }
    up(vcx, below, 1);
    let drawn = vcx.update(|window, cx| selection::drawn_rows(window, cx));
    assert!(!drawn.iter().any(|k| k == "l02"), "line 02 is not drawn");
    copy(vcx);
    let copied = clipboard(vcx).expect("a copy");
    assert!(copied.starts_with("Ada, "), "{} chars", copied.len());
    assert!(copied.contains("line 01"));
    assert!(copied.contains("line 02"), "a row that is not drawn");
    assert!(copied.contains("line 60"));
}

#[gpui::test]
fn escape_clears_the_selection_then_goes_to_the_composer(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    assert_eq!(focused_row(vcx).as_deref(), Some("s1"));
    press(vcx, "escape");
    assert!(sel(vcx).is_none(), "Escape clears the selection");
    assert_eq!(
        focused_row(vcx).as_deref(),
        Some("s1"),
        "the row keeps the focus"
    );
    press(vcx, "escape");
    assert_eq!(focused_row(vcx), None, "the second Escape leaves the row");
    // The composer holds the focus: what is typed lands in it.
    vcx.simulate_input("q");
    vcx.simulate_keystrokes(SELECT_ALL);
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("q"));
}

/// R44: Escape dismisses the topmost layer first. The row menu opened over a selection closes on the first Escape and
/// leaves the selection; the second clears it.
#[gpui::test]
fn escape_with_a_selection_closes_the_row_menu_first(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s2", 0), at(vcx, "s2", 6));
    drag(vcx, from, to);
    assert_eq!(focused_row(vcx).as_deref(), Some("s2"));
    press(vcx, "shift-f10");
    assert!(has_item(vcx, "copy-text"), "the menu is open");
    press(vcx, "escape");
    assert!(
        !has_item(vcx, "copy-text"),
        "the first Escape closed the menu"
    );
    assert!(sel(vcx).is_some(), "and kept the selection");
    press(vcx, "escape");
    assert!(sel(vcx).is_none(), "the second Escape clears it");
}

/// Whether the log's inline editor is open.
fn editing(vcx: &mut VisualTestContext) -> bool {
    vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        !ui.read(cx).editing.is_empty()
    })
}

/// R44: the inline editor's Escape cancels the edit even while the log holds a selection.
#[gpui::test]
fn escape_in_the_inline_editor_cancels_the_edit_while_a_log_selection_exists(
    cx: &mut TestAppContext,
) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    assert!(sel(vcx).is_some());
    vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        let ctx = ui.read(cx).ctx.clone().expect("drawn");
        let channel = ctx.channel.expect("a channel");
        let item = ctx.state.timelines[&channel]
            .items
            .iter()
            .find(|i| i.key == "s4")
            .cloned()
            .expect("s4");
        ui.update(cx, |u, cx| u.begin_edit(&ctx, &item, window, cx));
    });
    vcx.run_until_parked();
    assert!(editing(vcx), "the editor is open");
    assert!(sel(vcx).is_some(), "the selection is still held");
    press(vcx, "escape");
    assert!(!editing(vcx), "Escape cancelled the edit");
}

#[gpui::test]
fn ctrl_c_in_the_composer_copies_the_composers_text(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    assert!(sel(vcx).is_some());
    let field = probed(vcx, "composer");
    click(vcx, field.center());
    assert!(sel(vcx).is_none(), "a press in the composer clears it");
    vcx.simulate_input("abc");
    vcx.simulate_keystrokes(SELECT_ALL);
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("abc"));
}

#[gpui::test]
fn a_press_in_the_sidebar_clears_the_selection(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    assert!(sel(vcx).is_some());
    let side = probed(vcx, "shell-sidebar");
    click(vcx, gpui::point(side.center().x, side.bottom() - px(8.)));
    assert!(sel(vcx).is_none(), "a press outside the log clears it");
}

#[gpui::test]
fn ctrl_c_in_the_inline_editor_copies_the_editors_text(cx: &mut TestAppContext) {
    let vcx = app(cx);
    vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        let ctx = ui.read(cx).ctx.clone().expect("drawn");
        let channel = ctx.channel.expect("a channel");
        let item = ctx.state.timelines[&channel]
            .items
            .iter()
            .find(|i| i.key == "s4")
            .cloned()
            .expect("s4");
        ui.update(cx, |u, cx| u.begin_edit(&ctx, &item, window, cx));
    });
    vcx.run_until_parked();
    // Only the viewer's own message (s4, a code card) opens an editor; its field holds the raw markdown.
    let (focused, value) = vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        let e = ui.read(cx);
        let e = e.editing.values().next().expect("the editor is open");
        (
            gpui::Focusable::focus_handle(e.input.read(cx), cx).is_focused(window),
            e.input.read(cx).value().to_string(),
        )
    });
    assert!(focused, "the editor's field holds the focus");
    assert!(!value.is_empty());
    vcx.simulate_keystrokes(SELECT_ALL);
    copy(vcx);
    assert_eq!(clipboard(vcx), Some(value));
}

// Task 7: the row context menu, Shift+F10 and Copy text.

/// A right-click at `p`.
fn right_click(vcx: &mut VisualTestContext, p: Point<Pixels>) {
    vcx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
}

/// Whether the menu entry `id` is drawn.
fn has_item(vcx: &mut VisualTestContext, id: &str) -> bool {
    let id: &'static str = Box::leak(format!("menu-item-{id}").into_boxed_str());
    vcx.debug_bounds(id).is_some()
}

/// Click s1, then Down: s2's row holds the focus.
fn on_s2(vcx: &mut VisualTestContext) {
    let first = row_centre(vcx, 0);
    click(vcx, first);
    press(vcx, "down");
    assert_eq!(focused_row(vcx).as_deref(), Some("s2"));
}

#[gpui::test]
fn copy_text_from_the_message_menu_by_keyboard(cx: &mut TestAppContext) {
    let vcx = app(cx);
    on_s2(vcx);
    press(vcx, "shift-f10");
    assert!(has_item(vcx, "copy-text"), "the menu offers Copy text");
    // Enter activates the focused entry on its key-up: a whole key press.
    press(vcx, "enter");
    release(vcx, "enter");
    assert_eq!(clipboard(vcx).as_deref(), Some("second bold line"));
    assert_eq!(announced(vcx).as_deref(), Some("Copied"));
    assert!(!has_item(vcx, "copy-text"), "the menu closed");
    assert_eq!(
        focused_row(vcx).as_deref(),
        Some("s2"),
        "the row has the focus"
    );
}

#[gpui::test]
fn the_menu_key_opens_it_too(cx: &mut TestAppContext) {
    let vcx = app(cx);
    on_s2(vcx);
    press(vcx, "menu");
    assert!(has_item(vcx, "copy-text"));
    assert!(!has_item(vcx, "copy"), "no selection, no Copy");
}

#[gpui::test]
fn a_right_click_on_a_selection_offers_copy(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    let before = ends(vcx, &ORDER);
    let inside = at(vcx, "s1", 8);
    right_click(vcx, inside);
    assert_eq!(ends(vcx, &ORDER), before, "a right press keeps it");
    assert!(has_item(vcx, "copy"));
    assert!(has_item(vcx, "copy-text"));
    let copy = vcx.debug_bounds("menu-item-copy").expect("Copy is drawn");
    click(vcx, copy.center());
    assert_eq!(clipboard(vcx).as_deref(), Some("brave"));
    assert_eq!(announced(vcx).as_deref(), Some("Copied"));
    assert_eq!(ends(vcx, &ORDER), before, "the selection is kept");
    assert!(!has_item(vcx, "copy"), "the menu closed");
}

#[gpui::test]
fn a_right_click_with_no_selection_offers_no_copy(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let inside = at(vcx, "s1", 8);
    right_click(vcx, inside);
    assert!(!has_item(vcx, "copy"));
    assert!(has_item(vcx, "copy-text"));
    let text = vcx.debug_bounds("menu-item-copy-text").expect("drawn");
    click(vcx, text.center());
    assert_eq!(clipboard(vcx).as_deref(), Some("hello brave new world"));
}

#[gpui::test]
fn a_click_outside_the_menu_closes_it_and_clears_the_selection(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    let inside = at(vcx, "s1", 8);
    right_click(vcx, inside);
    let field = probed(vcx, "composer");
    click(vcx, field.center());
    assert!(!has_item(vcx, "copy-text"), "the press outside closed it");
    assert!(sel(vcx).is_none(), "and cleared the selection");
}

#[gpui::test]
fn the_toolbar_more_menu_has_copy_text(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let second = row_centre(vcx, 1);
    vcx.simulate_mouse_move(second, None, Modifiers::none());
    vcx.run_until_parked();
    let more = probed(vcx, "message-more-1");
    click(vcx, more.center());
    assert!(has_item(vcx, "copy-text"));
}

#[gpui::test]
fn a_right_click_on_a_link_still_opens_the_link_menu(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let link = vcx
        .debug_bounds("message-link-s3-0-0")
        .expect("the link is drawn");
    right_click(vcx, link.center());
    assert!(has_item(vcx, "open"), "the link's own menu");
    assert!(!has_item(vcx, "copy-text"), "not the row's");
}

/// R35: the macOS Edit menu's Copy is `input::Copy`: with a log selection it copies it.
#[gpui::test]
fn the_edit_menus_copy_copies_a_log_selection(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    // The focus goes to a row without a press (a press clears the selection).
    vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        let h = ui
            .read(cx)
            .row_focus
            .get("s1")
            .cloned()
            .expect("s1's handle");
        window.focus(&h, cx);
    });
    vcx.run_until_parked();
    vcx.dispatch_action(gpui_component::input::Copy);
    vcx.run_until_parked();
    assert_eq!(clipboard(vcx).as_deref(), Some("brave"));
}

// Task 7 fix round 1 (R37): the menu's own bounds guard the selection, no stash.

#[gpui::test]
fn the_selection_stays_between_the_press_and_the_click_on_copy(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    let inside = at(vcx, "s1", 8);
    right_click(vcx, inside);
    let copy = vcx.debug_bounds("menu-item-copy").expect("Copy is drawn");
    down(vcx, copy.center(), Modifiers::none(), 1);
    assert!(
        sel(vcx).is_some(),
        "the highlight stays while Copy is pressed"
    );
    assert!(
        has_item(vcx, "copy"),
        "and Copy is still there to release on"
    );
    up(vcx, copy.center(), 1);
    assert_eq!(clipboard(vcx).as_deref(), Some("brave"));
    assert!(sel(vcx).is_some(), "kept after the copy");
}

#[gpui::test]
fn escape_closes_the_row_menu_and_returns_the_focus_to_the_row(cx: &mut TestAppContext) {
    let vcx = app(cx);
    on_s2(vcx);
    press(vcx, "shift-f10");
    assert!(has_item(vcx, "copy-text"));
    press(vcx, "escape");
    assert!(!has_item(vcx, "copy-text"), "Escape closed the menu");
    assert_eq!(
        focused_row(vcx).as_deref(),
        Some("s2"),
        "the row has the focus"
    );
}

#[gpui::test]
fn shift_f10_on_a_row_with_a_selection_offers_copy_and_copies(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s2", 0), at(vcx, "s2", 6));
    drag(vcx, from, to);
    assert_eq!(
        focused_row(vcx).as_deref(),
        Some("s2"),
        "the drag focused the row"
    );
    press(vcx, "shift-f10");
    assert!(has_item(vcx, "copy"), "the keyboard menu offers Copy");
    assert!(has_item(vcx, "copy-text"));
    // Copy is first and holds the focus: Enter activates it on its key-up.
    press(vcx, "enter");
    release(vcx, "enter");
    assert_eq!(clipboard(vcx).as_deref(), Some("second"));
    assert!(sel(vcx).is_some(), "the selection is kept");
    assert!(!has_item(vcx, "copy"), "the menu closed");
}

/// A menu that ends without `row_menu::close` (here: dropped outright) leaves nothing behind for the next one.
#[gpui::test]
fn a_menu_that_ended_leaks_no_copy_into_the_next(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let (from, to) = (at(vcx, "s1", 6), at(vcx, "s1", 11));
    drag(vcx, from, to);
    let inside = at(vcx, "s1", 8);
    right_click(vcx, inside);
    assert!(has_item(vcx, "copy"));
    vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        ui.update(cx, |u, cx| {
            u.row_menu = None;
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(!has_item(vcx, "copy-text"), "the menu is gone");
    let field = probed(vcx, "composer");
    click(vcx, field.center());
    assert!(sel(vcx).is_none());
    let second = at(vcx, "s2", 3);
    right_click(vcx, second);
    assert!(has_item(vcx, "copy-text"));
    assert!(
        !has_item(vcx, "copy"),
        "no selection, no Copy, whatever came before"
    );
}

// Task 8: tables. The fixture `messages/selection-table`: t1 ada a 2x2 table, t2 mira a wide table of a short first
// column (`aaaaaaaa`), a long second (`b` x 108) and a long third, that scrolls sideways.

fn table_app(cx: &mut TestAppContext) -> &mut VisualTestContext {
    app_of(cx, "messages/selection-table")
}

/// How far t2's table is scrolled (0, or negative), in px.
fn t2_offset(vcx: &mut VisualTestContext) -> f32 {
    vcx.update(|window, cx| {
        ui::handle(window, cx).map_or(0.0, |ui| ui.read(cx).links.table_offset("t2", 0))
    })
}

/// Focuses t2's table: a press above it takes the row, then Tab until the table is the stop.
fn focus_t2_table(vcx: &mut VisualTestContext) {
    let table = vcx
        .debug_bounds("message-table-t2-0")
        .expect("the scroll box");
    click(
        vcx,
        point(table.origin.x + px(10.0), table.origin.y - px(12.0)),
    );
    let on_table = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            ui::handle(window, cx)
                .is_some_and(|ui| ui.read(cx).links.table_focused("t2", window) == Some(0))
        })
    };
    let mut presses = 0;
    while !on_table(vcx) && presses < 12 {
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
        presses += 1;
    }
    assert!(on_table(vcx), "Tab reached the table");
}

#[gpui::test]
fn table_cells_copied_with_tabs(cx: &mut TestAppContext) {
    let vcx = table_app(cx);
    let (from, to) = (at(vcx, "t1", 0), at(vcx, "t1", 7));
    drag(vcx, from, to);
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("a\tb\n1\t2"));
}

#[gpui::test]
fn a_double_click_in_a_table_cell_copies_that_cell_alone(cx: &mut TestAppContext) {
    let vcx = table_app(cx);
    // A word stops at the tab: the cell's text, not its neighbours'.
    let p = at(vcx, "t1", 4);
    down(vcx, p, Modifiers::none(), 1);
    up(vcx, p, 1);
    down(vcx, p, Modifiers::none(), 2);
    up(vcx, p, 2);
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("1"));
}

#[gpui::test]
fn a_scrolled_wide_table_hit_tests_its_shifted_cells(cx: &mut TestAppContext) {
    let vcx = table_app(cx);
    focus_t2_table(vcx);
    vcx.simulate_keystrokes("right right right");
    vcx.run_until_parked();
    assert!(t2_offset(vcx) < 0.0, "the table scrolled sideways");
    // The first visible cell of the first data row: past the scroll the short first column is gone.
    let table = vcx
        .debug_bounds("message-table-t2-0")
        .expect("the scroll box");
    let p = point(
        table.origin.x + px(20.0),
        table.origin.y + table.size.height * 0.75,
    );
    down(vcx, p, Modifiers::none(), 1);
    up(vcx, p, 1);
    down(vcx, p, Modifiers::none(), 2);
    up(vcx, p, 2);
    copy(vcx);
    let want = "b".repeat(108);
    assert_eq!(
        clipboard(vcx).as_deref(),
        Some(want.as_str()),
        "the word under the pointer is the shifted cell's, not the `aaaaaaaa` that sat there before the scroll"
    );
}

#[gpui::test]
fn a_press_on_the_table_scrollbar_starts_no_selection(cx: &mut TestAppContext) {
    let vcx = table_app(cx);
    let bar = vcx
        .debug_bounds("message-table-bar-t2-0")
        .expect("the scrollbar");
    // Near the right end, past the thumb (which starts at the left): the press centres the thumb there.
    let p = point(bar.origin.x + bar.size.width * 0.9, bar.center().y);
    down(vcx, p, Modifiers::none(), 1);
    assert!(sel(vcx).is_none(), "a press on the bar selects no text");
    up(vcx, p, 1);
    assert!(sel(vcx).is_none());
    assert!(t2_offset(vcx) < 0.0, "the bar still scrolls the table");
}

// Task 10: the thread pane's rows are one keyboard stop with the keyboard-only ring and a context menu.

const T1: &str = "friday works for me, I will watch the macos run";
const ROOT: &str = "release plan: cut on friday, voice e2e on all three platforms first";

/// The pane's app: fixture `threads/selection-pane` with the pane opened by its chip (m1 ada, t1 bjorn, t2 ada, t3 mira).
fn pane_app(cx: &mut TestAppContext) -> &mut VisualTestContext {
    let vcx = app_of(cx, "threads/selection-pane");
    let chip = probed(vcx, "thread-chip").center();
    click(vcx, chip);
    vcx.run_until_parked();
    vcx
}

/// The centre of pane row `key` (`thread-row-<key>`).
fn pane_row(vcx: &mut VisualTestContext, key: &str) -> Point<Pixels> {
    let id: &'static str = Box::leak(format!("thread-row-{key}").into_boxed_str());
    vcx.debug_bounds(id)
        .unwrap_or_else(|| panic!("pane row {key} is drawn"))
        .center()
}

/// The accessible name of the node that holds the keyboard focus, when it is an article.
fn focused_article(vcx: &mut VisualTestContext) -> Option<String> {
    focused_node(vcx)
        .filter(|(role, _)| *role == gpui::accesskit::Role::Article)
        .and_then(|(_, name)| name)
}

/// Whether the focused article's name has `author` first and `body` last.
fn focused_is(vcx: &mut VisualTestContext, author: &str, body: &str) -> bool {
    focused_article(vcx)
        .is_some_and(|n| n.starts_with(&format!("{author}, ")) && n.ends_with(&format!(": {body}")))
}

fn pane_ringed(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|window, cx| ui::handle(window, cx).and_then(|ui| ui.read(cx).pane_ringed.clone()))
}

#[gpui::test]
fn the_pane_is_one_tab_stop_and_the_arrows_move_between_its_rows(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let field = probed(vcx, "thread-composer");
    click(vcx, field.center());
    press(vcx, "shift-tab");
    // The newest reply (t3, mira) is the stop; the toolbars of the other rows are skipped.
    assert!(
        focused_is(
            vcx,
            "Mira",
            "shipped 👩\u{200d}💻 on time, see you  all there"
        ),
        "Shift+Tab from the composer lands on the newest reply"
    );
    press(vcx, "up");
    assert!(
        focused_article(vcx).is_some_and(|n| n.starts_with("Ada, ") && !n.contains("release plan")),
        "t2"
    );
    press(vcx, "up");
    assert!(focused_is(vcx, "Björn", T1), "t1");
    press(vcx, "up");
    assert!(focused_is(vcx, "Ada", ROOT), "the root");
    press(vcx, "up");
    assert!(focused_is(vcx, "Ada", ROOT), "the arrows stop at the ends");
    press(vcx, "shift-tab");
    let (role, name) = focused_node(vcx).expect("the focus is on a drawn element");
    assert_eq!(
        role,
        gpui::accesskit::Role::Button,
        "one more Shift+Tab leaves the pane's rows for the close button: {name:?}"
    );
    assert!(
        name.as_deref().is_some_and(|n| !n.ends_with(T1)),
        "a named control, not t1: {name:?}"
    );
}

/// The accessibility node that holds the focus: its role and name.
fn focused_node(vcx: &mut VisualTestContext) -> Option<(gpui::accesskit::Role, Option<String>)> {
    vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        let tree = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        let focus = tree.focus;
        tree.nodes
            .iter()
            .find(|(id, _)| *id == focus)
            .map(|(_, n)| (n.role(), n.label().map(str::to_owned)))
    })
}

#[gpui::test]
fn a_click_on_a_pane_row_draws_no_ring(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let at = pane_row(vcx, "t1");
    click(vcx, at);
    assert!(focused_is(vcx, "Björn", T1), "the press took the row");
    assert_eq!(pane_ringed(vcx), None);
}

#[gpui::test]
fn arrowing_in_the_pane_draws_the_ring(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let at = pane_row(vcx, "t1");
    click(vcx, at);
    press(vcx, "down");
    assert_eq!(pane_ringed(vcx).as_deref(), Some("t2"));
    assert_eq!(ringed(vcx), None, "the log's ring is its own");
}

#[gpui::test]
fn a_click_after_keyboard_use_clears_the_panes_ring(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let at = pane_row(vcx, "t1");
    click(vcx, at);
    press(vcx, "down");
    assert_eq!(pane_ringed(vcx).as_deref(), Some("t2"));
    let at = pane_row(vcx, "t3");
    click(vcx, at);
    assert_eq!(pane_ringed(vcx), None, "the press clears the ring");
}

#[gpui::test]
fn copy_text_from_the_panes_menu_by_keyboard(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let at = pane_row(vcx, "t1");
    click(vcx, at);
    press(vcx, "down");
    press(vcx, "up");
    assert!(focused_is(vcx, "Björn", T1), "t1 by keyboard");
    press(vcx, "shift-f10");
    assert!(has_item(vcx, "copy-text"), "the menu offers Copy text");
    assert!(!has_item(vcx, "copy"), "no selection, no Copy");
    press(vcx, "enter");
    release(vcx, "enter");
    assert_eq!(clipboard(vcx).as_deref(), Some(T1));
    assert_eq!(announced(vcx).as_deref(), Some("Copied"));
    assert!(!has_item(vcx, "copy-text"), "the menu closed");
    assert!(focused_is(vcx, "Björn", T1), "the row has the focus again");
}

#[gpui::test]
fn escape_closes_the_panes_menu_and_not_the_pane(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let at = pane_row(vcx, "t1");
    click(vcx, at);
    press(vcx, "menu");
    assert!(has_item(vcx, "copy-text"));
    press(vcx, "escape");
    assert!(!has_item(vcx, "copy-text"), "Escape closed the menu");
    assert!(
        vcx.debug_bounds("thread-row-t1").is_some(),
        "the pane is still open"
    );
    assert!(focused_is(vcx, "Björn", T1));
}

#[gpui::test]
fn a_right_click_on_a_pane_row_offers_copy_text_and_its_actions(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let at = pane_row(vcx, "t2");
    right_click(vcx, at);
    for id in ["copy-text", "mark-unread", "edit", "delete"] {
        assert!(has_item(vcx, id), "{id}");
    }
    assert!(!has_item(vcx, "copy"), "no selection, no Copy");
    // Choosing Edit opens the inline editor in the pane, as the toolbar's Edit does.
    let edit = vcx
        .debug_bounds("menu-item-edit")
        .expect("Edit is drawn")
        .center();
    click(vcx, edit);
    let editing = vcx.update(|window, cx| {
        ui::handle(window, cx).is_some_and(|ui| !ui.read(cx).editing.is_empty())
    });
    assert!(editing, "the editor opened");
}

#[gpui::test]
fn another_persons_pane_row_offers_copy_text_and_mark_unread_only(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let at = pane_row(vcx, "t1");
    right_click(vcx, at);
    assert!(has_item(vcx, "copy-text"));
    assert!(has_item(vcx, "mark-unread"));
    assert!(!has_item(vcx, "edit") && !has_item(vcx, "delete"));
}

#[gpui::test]
fn the_pane_rows_are_named_articles(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let names = article_names(vcx);
    let time = time_of(&names, "Björn");
    let wanted = format!("Björn, {time}: {T1}");
    // The log shows no thread reply: t1's article is the pane's. The root is in both.
    assert_eq!(
        names.iter().filter(|n| **n == wanted).count(),
        1,
        "{names:?}"
    );
    let root = format!("Ada, {}: {ROOT}", time_of(&names, "Ada"));
    assert_eq!(names.iter().filter(|n| **n == root).count(), 2, "{names:?}");
}

#[gpui::test]
fn tab_from_a_pane_row_reaches_its_toolbar(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let at = pane_row(vcx, "t2");
    click(vcx, at);
    press(vcx, "tab");
    let label = vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        let tree = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        let focus = tree.focus;
        tree.nodes
            .iter()
            .find(|(id, n)| *id == focus && n.role() == gpui::accesskit::Role::Button)
            .and_then(|(_, n)| n.label().map(str::to_owned))
    });
    assert_eq!(
        label.as_deref(),
        Some("mark unread"),
        "Tab from the row reaches the first button of its toolbar"
    );
}

// Task 11: selection in the thread pane, confined to it (Decision D11).

/// t2's body as the pane draws it: plain text, the markdown raw (R38).
const T2: &str = "**bold** start, then a [link](https://example.com/docs) and `inline code` too\nsecond line with more words so it wraps in the pane\n```\nlet x = 1;\n```";
const PANE_ORDER: [&str; 4] = ["m1", "t1", "t2", "t3"];
const LOG_ORDER: [&str; 3] = ["m1", "m2", "m3"];

/// The window point of char `offset` of the thread pane's row `key`.
fn pat(vcx: &mut VisualTestContext, key: &str, offset: usize) -> Point<Pixels> {
    vcx.update(|window, cx| selection::pane_point_of(window, cx, key, offset))
        .unwrap_or_else(|| panic!("pane row {key} is drawn"))
}

fn in_pane(s: &LogSelection) -> bool {
    matches!(s.pane, Pane::Thread(_))
}

/// The time in the name of the article by `author` whose text starts with `body`.
fn time_in(names: &[String], author: &str, body: &str) -> String {
    let name = names
        .iter()
        .find(|n| n.starts_with(&format!("{author}, ")) && n.contains(&format!(": {body}")))
        .unwrap_or_else(|| panic!("a row by {author}"));
    let rest = &name[author.len() + 2..];
    rest[..rest.find(": ").expect("a time before the body")].to_owned()
}

#[gpui::test]
fn dragging_in_the_pane_selects_and_ctrl_c_copies(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    let s = sel(vcx).expect("a selection");
    assert!(in_pane(&s), "the pane's own");
    assert_eq!(
        ends(vcx, &PANE_ORDER),
        (("t1".to_owned(), 0), ("t1".to_owned(), 6))
    );
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("friday"));
    assert_eq!(announced(vcx).as_deref(), Some("Copied"));
}

#[gpui::test]
fn a_pane_selection_across_two_replies_has_author_and_time_heads(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "t1", 7), pat(vcx, "t2", 5));
    drag(vcx, from, to);
    copy(vcx);
    let names = article_names(vcx);
    let (t1, t2) = (
        time_in(&names, "Björn", "friday"),
        time_in(&names, "Ada", "**bold**"),
    );
    assert_eq!(
        clipboard(vcx),
        Some(format!(
            "Björn, {t1}\nworks for me, I will watch the macos run\nAda, {t2}\n**bol"
        ))
    );
}

#[gpui::test]
fn a_drag_from_the_root_into_the_replies_spans_both(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "m1", 14), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    let s = sel(vcx).expect("a selection");
    assert!(in_pane(&s));
    assert_eq!(
        ends(vcx, &PANE_ORDER),
        (("m1".to_owned(), 14), ("t1".to_owned(), 6))
    );
    copy(vcx);
    let copied = clipboard(vcx).expect("copied");
    assert!(copied.starts_with("Ada, "), "{copied}");
    assert!(
        copied.contains("\ncut on friday, voice e2e on all three platforms first\nBjörn, "),
        "{copied}"
    );
    assert!(copied.ends_with("\nfriday"), "{copied}");
}

#[gpui::test]
fn a_double_click_in_the_pane_selects_a_word(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let p = pat(vcx, "t1", 2);
    down(vcx, p, Modifiers::none(), 1);
    up(vcx, p, 1);
    down(vcx, p, Modifiers::none(), 2);
    up(vcx, p, 2);
    let s = sel(vcx).expect("a selection");
    assert!(in_pane(&s));
    assert_eq!(
        s.range_in("t1", &keys(&PANE_ORDER), T1.chars().count()),
        Some(0..6)
    );
    assert_eq!(s.unit, Unit::Word);
}

#[gpui::test]
fn a_triple_click_in_the_pane_selects_the_wrapped_paragraph(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    // Char 40 is on t2's second drawn line: its first paragraph wraps in the pane.
    let (first, p) = (pat(vcx, "t2", 0), pat(vcx, "t2", 40));
    assert!(p.y > first.y, "a wrapped line");
    down(vcx, p, Modifiers::none(), 3);
    up(vcx, p, 3);
    let s = sel(vcx).expect("a selection");
    let paragraph = T2[..T2.find('\n').expect("a hard break")].chars().count();
    assert_eq!(
        s.range_in("t2", &keys(&PANE_ORDER), T2.chars().count()),
        Some(0..paragraph),
        "the whole paragraph, across its wrap, up to the hard break"
    );
    assert_eq!(s.unit, Unit::Line);
}

#[gpui::test]
fn shift_click_extends_in_the_pane(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (first, then) = (pat(vcx, "t1", 0), pat(vcx, "t2", 3));
    down(vcx, first, Modifiers::none(), 1);
    up(vcx, first, 1);
    down(vcx, then, Modifiers::shift(), 1);
    up(vcx, then, 1);
    assert!(in_pane(&sel(vcx).expect("a selection")));
    assert_eq!(
        ends(vcx, &PANE_ORDER),
        (("t1".to_owned(), 0), ("t2".to_owned(), 3))
    );
}

#[gpui::test]
fn escape_clears_the_panes_selection_first(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    assert!(focused_is(vcx, "Björn", T1), "the press took the row");
    press(vcx, "escape");
    assert!(sel(vcx).is_none(), "Escape clears the selection");
    assert!(
        vcx.debug_bounds("thread-row-t1").is_some(),
        "the pane is still open"
    );
    assert!(focused_is(vcx, "Björn", T1), "the row keeps the focus");
    press(vcx, "escape");
    assert!(
        vcx.debug_bounds("thread-row-t1").is_none(),
        "with no selection, Escape closes the thread"
    );
}

#[gpui::test]
fn a_right_click_on_a_pane_selection_offers_copy(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    let before = ends(vcx, &PANE_ORDER);
    let inside = pat(vcx, "t1", 3);
    right_click(vcx, inside);
    assert!(has_item(vcx, "copy"), "Copy is offered");
    assert!(has_item(vcx, "copy-text"));
    let item = vcx.debug_bounds("menu-item-copy").expect("Copy is drawn");
    click(vcx, item.center());
    assert_eq!(clipboard(vcx).as_deref(), Some("friday"));
    assert_eq!(announced(vcx).as_deref(), Some("Copied"));
    assert_eq!(ends(vcx, &PANE_ORDER), before, "the selection is kept");
    assert!(!has_item(vcx, "copy"), "the menu closed");
}

#[gpui::test]
fn a_drag_from_the_log_into_the_thread_pane_stays_in_the_log(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, over) = (at(vcx, "m2", 0), pat(vcx, "t1", 3));
    down(vcx, from, Modifiers::none(), 1);
    drag_move(vcx, over);
    up(vcx, over, 1);
    let s = sel(vcx).expect("a selection");
    assert_eq!(s.pane, Pane::Log, "the log's own");
    assert!(
        s.ordered(&keys(&LOG_ORDER)).is_some(),
        "both ends are log rows"
    );
    assert!(!s.is_empty(), "the drag selected in the log");
    copy(vcx);
    let copied = clipboard(vcx).expect("copied");
    assert!(!copied.contains("works for me"), "no pane text: {copied}");
}

#[gpui::test]
fn a_drag_from_the_pane_into_the_log_stays_in_the_pane(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, over) = (pat(vcx, "t1", 0), at(vcx, "m3", 3));
    down(vcx, from, Modifiers::none(), 1);
    drag_move(vcx, over);
    up(vcx, over, 1);
    let s = sel(vcx).expect("a selection");
    assert!(in_pane(&s), "the pane's own");
    for end in [&s.anchor, &s.head] {
        assert!(PANE_ORDER.contains(&end.key.as_str()), "a pane row");
    }
    assert!(s.ordered(&keys(&PANE_ORDER)).is_some());
}

#[gpui::test]
fn a_press_in_the_pane_clears_the_logs_selection(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (at(vcx, "m2", 0), at(vcx, "m2", 5));
    drag(vcx, from, to);
    assert_eq!(sel(vcx).expect("a log selection").pane, Pane::Log);
    let p = pat(vcx, "t1", 3);
    click(vcx, p);
    let s = sel(vcx).expect("the press starts one in the pane");
    assert!(in_pane(&s), "one selection a window: the log's is gone");
    assert!(s.is_empty());
    assert_eq!(
        s.range_in("m2", &keys(&LOG_ORDER), 44),
        None,
        "no log row has a range"
    );
}

#[gpui::test]
fn closing_the_thread_clears_its_selection(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    // Closed with no press first (the close action, as a key or a menu runs it).
    vcx.update(dilla_desktop::screens::threads::close_thread);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("thread-row-t1").is_none(), "closed");
    assert!(sel(vcx).is_none(), "the close cleared the selection");
    copy(vcx);
    assert_eq!(clipboard(vcx), None, "Ctrl+C writes nothing");
    // And by its close button.
    let chip = probed(vcx, "thread-chip").center();
    click(vcx, chip);
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    let close = probed(vcx, "thread-close").center();
    click(vcx, close);
    assert!(vcx.debug_bounds("thread-row-t1").is_none(), "closed");
    assert!(sel(vcx).is_none());
    copy(vcx);
    assert_eq!(clipboard(vcx), None);
}

#[gpui::test]
fn ctrl_c_in_the_thread_composer_copies_its_own_text(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    let field = probed(vcx, "thread-composer");
    click(vcx, field.center());
    vcx.simulate_input("xyz");
    vcx.simulate_keystrokes(SELECT_ALL);
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("xyz"));
}

#[gpui::test]
fn the_panes_toolbar_buttons_still_act_and_start_no_selection(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let row = pane_row(vcx, "t2");
    vcx.simulate_mouse_move(row, None, Modifiers::none());
    vcx.run_until_parked();
    // `pat` is half a line down into the first line: the buttons reach into that line's box.
    let body = pat(vcx, "t2", 0);
    for id in ["thread-mark-unread-t2", "thread-edit-t2"] {
        let button = vcx.debug_bounds(id).expect("the toolbar shows on hover");
        assert!(button.bottom() > body.y - px(4.), "over t2's first line");
        // Its lowest point, over the text, moved a little with the button held: no drag selects.
        let p = point(button.center().x, button.bottom() - px(2.));
        down(vcx, p, Modifiers::none(), 1);
        drag_move(vcx, p + point(px(2.), px(1.)));
        assert!(
            sel(vcx).is_none(),
            "a press on a button starts no selection"
        );
        up(vcx, p + point(px(2.), px(1.)), 1);
        assert!(sel(vcx).is_none(), "no selection");
    }
    let editing = vcx.update(|window, cx| {
        ui::handle(window, cx).is_some_and(|ui| !ui.read(cx).editing.is_empty())
    });
    assert!(editing, "Edit still opens the editor");
}

#[gpui::test]
fn a_blocked_replys_line_shows_it_on_a_click_and_selects_nothing(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "threads/selection-pane-blocked");
    let chip = probed(vcx, "thread-chip").center();
    click(vcx, chip);
    assert!(
        vcx.update(|window, cx| selection::pane_point_of(window, cx, "t1", 0))
            .is_none(),
        "the blocked reply is one line, no text"
    );
    let row = pane_row(vcx, "t1");
    click(vcx, row);
    assert!(sel(vcx).is_none(), "a press on the line selects nothing");
    assert!(
        vcx.update(|window, cx| selection::pane_point_of(window, cx, "t1", 0))
            .is_some(),
        "the click showed the reply"
    );
}

#[gpui::test]
fn a_pane_selection_alone_writes_no_clipboard(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    assert!(sel(vcx).is_some_and(|s| !s.is_empty()));
    assert_eq!(clipboard(vcx), None);
}

// Task 11 fix round 1.

/// Fixture `threads/selection-pane-long` (m1 with 24 replies) with the pane open and its replies scrolled to the newest.
fn long_pane_at_end(cx: &mut TestAppContext) -> &mut VisualTestContext {
    let vcx = app_of(cx, "threads/selection-pane-long");
    let chip = probed(vcx, "thread-chip").center();
    click(vcx, chip);
    let pane = probed(vcx, "thread-pane-box");
    let field = probed(vcx, "thread-composer");
    // Over the replies, just above the composer: the wheel scrolls them to the end.
    vcx.simulate_event(gpui::ScrollEvent {
        position: point(field.center().x, field.top() - px(40.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-20000.))),
        modifiers: Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let (first, last) = (pat(vcx, "t1", 0), pat(vcx, "r24", 0));
    assert!(last.y < field.top(), "the newest reply is in view");
    assert!(
        first.y < pane.top() + px(200.),
        "the first replies are scrolled out above"
    );
    vcx
}

#[gpui::test]
fn a_press_on_the_root_never_lands_in_a_scrolled_out_reply(cx: &mut TestAppContext) {
    let vcx = long_pane_at_end(cx);
    for offset in [0, 20, 40, 60, ROOT.chars().count() - 1] {
        let p = pat(vcx, "m1", offset);
        click(vcx, p);
        let s = sel(vcx).expect("a press selects");
        assert!(in_pane(&s));
        assert_eq!(s.anchor.key, "m1", "the press on m1@{offset} is m1's");
    }
}

#[gpui::test]
fn a_drag_over_the_rule_picks_no_scrolled_out_reply(cx: &mut TestAppContext) {
    let vcx = long_pane_at_end(cx);
    let from = pat(vcx, "m1", 0);
    // The rule: between the root's box (its clip) and the replies' box.
    let root_clip = boxes(vcx, "m1").1.expect("the root is clipped by its box");
    let replies_clip = boxes(vcx, "r24")
        .1
        .expect("a reply is clipped by the replies' box");
    assert!(
        root_clip.bottom() < replies_clip.top(),
        "the rule lies between"
    );
    let over = point(from.x, (root_clip.bottom() + replies_clip.top()) / 2.);
    assert!(over.y > root_clip.bottom() && over.y < replies_clip.top());
    down(vcx, from, Modifiers::none(), 1);
    drag_move(vcx, over);
    up(vcx, over, 1);
    let head = sel(vcx).expect("a selection").head;
    let shown_below = head.key != "m1"
        && boxes(vcx, &head.key)
            .0
            .is_some_and(|shown| shown.top() > over.y);
    assert!(
        head.key == "m1" || shown_below,
        "the head is the root or a reply shown under the pointer"
    );
}

/// Thread-pane row `key`'s shown box and its clip.
fn boxes(vcx: &mut VisualTestContext, key: &str) -> selection::RowBoxes {
    vcx.update(|window, cx| selection::pane_row_boxes(window, cx, key))
        .unwrap_or_else(|| panic!("pane row {key} is recorded"))
}

#[gpui::test]
fn a_drag_up_from_the_roots_middle_stays_in_the_root(cx: &mut TestAppContext) {
    let vcx = long_pane_at_end(cx);
    let from = pat(vcx, "m1", 30);
    let pane = probed(vcx, "thread-pane-box");
    let start = pat(vcx, "m1", 0);
    // Up over the root's author line, then to the pane's top edge (the head bar: the drag clamps into the area).
    for over in [
        point(start.x, start.y - px(16.)),
        point(start.x, pane.top() + px(4.)),
    ] {
        down(vcx, from, Modifiers::none(), 1);
        drag_move(vcx, over);
        up(vcx, over, 1);
        let s = sel(vcx).expect("a selection");
        assert_eq!(
            (s.anchor.key.as_str(), s.head.key.as_str()),
            ("m1", "m1"),
            "both ends in the root"
        );
        copy(vcx);
        let copied = clipboard(vcx).expect("copied");
        assert!(ROOT.starts_with(&copied), "a prefix of the root: {copied}");
    }
}

#[gpui::test]
fn the_edit_menus_copy_copies_a_pane_selection(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    assert!(focused_is(vcx, "Björn", T1), "the pane row holds the focus");
    vcx.dispatch_action(gpui_component::input::Copy);
    vcx.run_until_parked();
    assert_eq!(clipboard(vcx).as_deref(), Some("friday"));
    assert_eq!(announced(vcx).as_deref(), Some("Copied"));
}

#[gpui::test]
fn escape_in_the_pane_closes_the_menu_then_the_selection_then_the_thread(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    let inside = pat(vcx, "t1", 3);
    right_click(vcx, inside);
    assert!(has_item(vcx, "copy"));
    press(vcx, "escape");
    assert!(
        !has_item(vcx, "copy-text"),
        "the first Escape closes the menu"
    );
    assert!(
        sel(vcx).is_some_and(|s| !s.is_empty()),
        "and keeps the selection"
    );
    press(vcx, "escape");
    assert!(sel(vcx).is_none(), "the second clears the selection");
    assert!(
        vcx.debug_bounds("thread-row-t1").is_some(),
        "the pane is open"
    );
    press(vcx, "escape");
    assert!(
        vcx.debug_bounds("thread-row-t1").is_none(),
        "the third closes the thread"
    );
}

/// Opens the thread rooted at message `key` of fixture `threads/selection-pane-two`'s channel.
fn open_thread_of(vcx: &mut VisualTestContext, key: &str) {
    vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        let ctx = ui.read(cx).ctx.clone().expect("drawn");
        let channel = ctx.channel.expect("a channel");
        let root = ctx.state.timelines[&channel]
            .items
            .iter()
            .find(|i| i.key == key)
            .and_then(|i| i.msg_id)
            .expect("the root's id");
        dilla_desktop::screens::threads::open_thread(channel, root, &ctx, cx);
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn switching_threads_clears_the_panes_selection(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "threads/selection-pane-two");
    open_thread_of(vcx, "m1");
    let (from, to) = (pat(vcx, "t1", 0), pat(vcx, "t1", 6));
    drag(vcx, from, to);
    assert!(sel(vcx).is_some_and(|s| in_pane(&s) && !s.is_empty()));
    open_thread_of(vcx, "m2");
    assert!(
        vcx.update(|window, cx| selection::pane_point_of(window, cx, "u1", 0))
            .is_some(),
        "m2's thread is shown"
    );
    assert!(sel(vcx).is_none(), "the switch cleared the selection");
    copy(vcx);
    assert_eq!(clipboard(vcx), None);
}

// Follow-ups batch 1, Task 3: selection on the glyphs as shaped, and the pane's replies autoscroll up over the root. GPUI's
// test text system draws a char outside the BMP (an emoji, its skin tone) two mono cells wide, so the drift shows without
// a real font. Offsets are chars of the copy text: in `WIDE`, 5 is the space after the emoji's two chars, 11..13 "日本".

const WIDE: &str = "ok 👍🏽 then 日本語 done";

/// The x (from the line's start) of char `offset` of [`WIDE`], shaped with the body's run.
fn shaped_x(vcx: &mut VisualTestContext, offset: usize) -> f32 {
    shaped_x_of(vcx, WIDE, offset)
}

/// The x (from the line's start) of char `offset` of `line`, shaped with the body's run.
fn shaped_x_of(vcx: &mut VisualTestContext, line: &str, offset: usize) -> f32 {
    use dilla_desktop_ui::tokens::{font, text};
    let byte = line
        .char_indices()
        .nth(offset)
        .map_or(line.len(), |(b, _)| b);
    let line = line.to_owned();
    vcx.update(|window, _| {
        let mut f = gpui::font(font::MONO);
        f.weight = font::WEIGHT_BODY;
        let run = gpui::TextRun {
            len: line.len(),
            font: f,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(line.into(), text::INPUT, &[run], None);
        f32::from(shaped.x_for_index(byte))
    })
}

// Follow-ups batch 3, Task 1: a body wraps at the width its glyphs are drawn, so a line of emoji and CJK never draws past
// its column.

/// The column a [`WideColumn`] lays its body out in.
const COLUMN: f32 = 240.0;

/// A body of `text` laid out in a [`COLUMN`]-wide box 20 px in from the window's left, with chars `selected` filled.
struct WideColumn {
    text: String,
    selected: std::ops::Range<usize>,
}

impl gpui::Render for WideColumn {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use dilla_desktop::screens::messages::{body, markdown::Body};
        use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
        let parts = [Body::Text(self.text.clone())];
        let fill = gpui::hsla(0.6, 0.5, 0.5, 0.4);
        let laid = body::with_fill_key("wide", || {
            body::layout_selecting(
                &parts,
                COLUMN,
                gpui::black(),
                0.0,
                None,
                None,
                Some((self.selected.clone(), fill)),
            )
        });
        gpui::div().size_full().pl(px(20.)).child(
            gpui::div()
                .relative()
                .w(px(COLUMN))
                .h(px(laid.height))
                .debug_selector(|| "wide-column".to_owned())
                .children(laid.elements),
        )
    }
}

#[gpui::test]
fn a_wide_line_never_draws_past_the_column(cx: &mut TestAppContext) {
    use dilla_desktop::screens::messages::{body, markdown::Body};
    cx.update(dilla_desktop::install);
    dilla_desktop_ui::text::set_hooks(dilla_desktop_ui::text::Hooks {
        report: Some(dilla_desktop::automation::text_probe),
        ..Default::default()
    });
    // Then a word of five ZWJ families, longer than a line: it breaks inside, between whole families.
    let text = format!("{} {}", [WIDE; 4].join(" "), FAMILY.repeat(5));
    let parts = [Body::Text(text.clone())];
    let map = cx.update(|_| body::layout(&parts, COLUMN, gpui::black()).map);
    let mut tops: Vec<f32> = map
        .runs
        .iter()
        .filter(|r| r.takes_room())
        .map(|r| r.top)
        .collect();
    tops.dedup();
    assert!(tops.len() >= 3, "the text takes 3 lines or more: {tops:?}");
    // The second line's first emoji, and the five chars after it ("ok 👍🏽 then": its space and "then").
    let chars: Vec<char> = text.chars().collect();
    let second = map
        .runs
        .iter()
        .find(|r| r.top == tops[1] && r.takes_room())
        .expect("the second line")
        .clone();
    let shown: String = chars[second.start..second.start + second.len]
        .iter()
        .collect();
    let emoji = shown
        .chars()
        .position(|c| c == '\u{1F44D}')
        .expect("an emoji on the second line");
    let from = second.start + emoji + 2;
    let (_, vcx) = cx.add_window_view(|_, _| WideColumn {
        text: text.clone(),
        selected: from..from + 5,
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let column = vcx
        .debug_bounds("wide-column")
        .expect("the column is drawn");
    let window = vcx.update(|window, _| window.window_handle().window_id());
    let drawn: Vec<_> = dilla_desktop::automation::text_lines(window)
        .into_iter()
        .filter(|l| !l.text.is_empty())
        .collect();
    assert!(drawn.len() >= 3, "{drawn:?}");
    for l in &drawn {
        assert!(
            f32::from(l.bounds.right()) <= f32::from(column.right()) + 0.5,
            "{:?} ends at {:?}, past the column's {:?}",
            l.text,
            l.bounds.right(),
            column.right()
        );
    }
    // The highlight after the second line's emoji starts where its glyph is drawn.
    let fill = vcx
        .debug_bounds("message-fill-wide-0")
        .expect("a selection fill is drawn");
    let want = f32::from(column.left()) + second.x + shaped_x_of(vcx, &shown, emoji + 2);
    assert!(
        (f32::from(fill.left()) - want).abs() < 0.5,
        "the fill starts at {:?}, the glyph at {want}",
        fill.left()
    );
    // The families' word spans lines, and no line starts or ends inside a family (its ZWJ chars take no room).
    let boundaries: Vec<usize> = {
        use unicode_segmentation::UnicodeSegmentation;
        let mut at = 0;
        let mut out = vec![0];
        for g in text.graphemes(true) {
            at += g.chars().count();
            out.push(at);
        }
        out
    };
    let word = chars.len() - FAMILY.chars().count() * 5;
    let family_lines: Vec<_> = map
        .runs
        .iter()
        .filter(|r| r.takes_room() && r.start + r.len > word)
        .cloned()
        .collect();
    assert!(family_lines.len() >= 2, "{family_lines:?}");
    for r in &map.runs {
        assert!(
            boundaries.contains(&r.start) && boundaries.contains(&(r.start + r.len)),
            "a line splits a cluster at {}..{}",
            r.start,
            r.start + r.len
        );
    }
    // A family on the word's second line, selected whole, fills exactly its glyph.
    let r = &family_lines[1];
    let line: String = chars[r.start..r.start + r.len].iter().collect();
    let n = FAMILY.chars().count();
    let (_, vcx) = cx.add_window_view(|_, _| WideColumn {
        text: text.clone(),
        selected: r.start..r.start + n,
    });
    vcx.run_until_parked();
    let column = vcx
        .debug_bounds("wide-column")
        .expect("the column is drawn");
    let fill = vcx
        .debug_bounds("message-fill-wide-0")
        .expect("a selection fill is drawn");
    let left = f32::from(column.left()) + r.x;
    let width = shaped_x_of(vcx, &line, n);
    assert!(width > 0.0);
    assert!(
        (f32::from(fill.left()) - left).abs() < 0.5
            && (f32::from(fill.size.width) - width).abs() < 0.5,
        "the fill {fill:?}, the family at {left} {width} wide"
    );
}

/// A ZWJ family (man, woman, girl): one grapheme cluster of five chars.
const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";

/// Log row `key`'s body box in the last frame.
fn body_of(vcx: &mut VisualTestContext, key: &str) -> Bounds<Pixels> {
    vcx.update(|window, cx| selection::row_body(window, cx, key))
        .expect("the row is drawn")
}

/// The first selection fill drawn in log row `key`'s body.
fn first_fill(vcx: &mut VisualTestContext, key: &str) -> Bounds<Pixels> {
    let id: &'static str = Box::leak(format!("message-fill-{key}-0").into_boxed_str());
    vcx.debug_bounds(id).expect("a selection fill is drawn")
}

#[gpui::test]
fn the_highlight_after_an_emoji_starts_where_its_glyph_is_drawn(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "messages/selection-wide");
    let (from, to) = (at(vcx, "w1", 5), at(vcx, "w1", 10));
    drag(vcx, from, to);
    assert_eq!(
        ends(vcx, &["w1"]),
        (("w1".to_owned(), 5), ("w1".to_owned(), 10))
    );
    let (body, fill) = (body_of(vcx, "w1"), first_fill(vcx, "w1"));
    let want = f32::from(body.left()) + shaped_x(vcx, 5);
    assert!(
        (f32::from(fill.left()) - want).abs() < 0.5,
        "the fill starts at {:?}, the glyph at {want}",
        fill.left()
    );
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some(" then"));
}

#[gpui::test]
fn cjk_selects_whole_glyphs(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "messages/selection-wide");
    let (from, to) = (at(vcx, "w1", 11), at(vcx, "w1", 13));
    drag(vcx, from, to);
    assert_eq!(
        ends(vcx, &["w1"]),
        (("w1".to_owned(), 11), ("w1".to_owned(), 13))
    );
    let (body, fill) = (body_of(vcx, "w1"), first_fill(vcx, "w1"));
    let (a, b) = (shaped_x(vcx, 11), shaped_x(vcx, 13));
    assert!(
        (f32::from(fill.left() - body.left()) - a).abs() < 0.5,
        "{fill:?} from {a}"
    );
    assert!(
        (f32::from(fill.size.width) - (b - a)).abs() < 0.5,
        "{fill:?} {} wide",
        b - a
    );
    copy(vcx);
    assert_eq!(clipboard(vcx).as_deref(), Some("日本"));
}

/// The thread pane's replies' scroll offset (0 at their top, negative scrolled down).
fn replies_offset(vcx: &mut VisualTestContext) -> f32 {
    vcx.update(|window, cx| selection::thread_scroll_y(window, cx))
        .expect("the pane is drawn")
}

#[gpui::test]
fn a_drag_up_over_the_root_scrolls_the_replies_up(cx: &mut TestAppContext) {
    let vcx = long_pane_at_end(cx);
    let start = replies_offset(vcx);
    assert!(start < 0.0, "the replies are scrolled down");
    let from = pat(vcx, "r24", 0);
    down(vcx, from, Modifiers::none(), 1);
    let over = pane_row(vcx, "m1");
    drag_move(vcx, over);
    // The pointer holds over the root, above the replies' box: each frame scrolls them up, never down.
    let mut last = replies_offset(vcx);
    for _ in 0..40 {
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        vcx.update(|window, cx| window.simulate_next_frame(cx));
        vcx.run_until_parked();
        let now = replies_offset(vcx);
        assert!(now >= last, "the replies scroll up ({last} to {now})");
        last = now;
        if now == 0.0 {
            break;
        }
    }
    assert!(last > start, "the replies scrolled up ({start} to {last})");
    let s = sel(vcx).expect("a selection");
    assert!(in_pane(&s));
    assert_eq!(
        (s.anchor.key.as_str(), s.head.key.as_str()),
        ("r24", "m1"),
        "the head is at the pointer, the anchor stays"
    );
    up(vcx, over, 1);
    copy(vcx);
    let copied = clipboard(vcx).expect("copied");
    let mut lines = copied.lines();
    assert!(
        lines.next().is_some_and(|l| l.starts_with("Ada, ")),
        "{copied}"
    );
    assert!(
        lines
            .next()
            .is_some_and(|l| !l.is_empty() && ROOT.ends_with(l)),
        "the root's text first: {copied}"
    );
}

/// Runs `n` frames of a held drag, the replies' offset after each.
fn frames(vcx: &mut VisualTestContext, n: usize) -> Vec<f32> {
    (0..n)
        .map(|_| {
            vcx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            vcx.update(|window, cx| window.simulate_next_frame(cx));
            vcx.run_until_parked();
            replies_offset(vcx)
        })
        .collect()
}

/// Fix round 1 ruling: the replies autoscroll up only for a drag anchored in them. A selection wholly in the root never
/// moves them, whether the pointer is over the root or above the pane.
#[gpui::test]
fn a_drag_inside_the_root_never_scrolls_the_replies(cx: &mut TestAppContext) {
    let vcx = long_pane_at_end(cx);
    let start = replies_offset(vcx);
    let pane = probed(vcx, "thread-pane-box");
    let from = pat(vcx, "m1", 30);
    let first = pat(vcx, "m1", 0);
    for over in [first, point(first.x, pane.top() - px(20.))] {
        down(vcx, from, Modifiers::none(), 1);
        drag_move(vcx, over);
        assert!(
            frames(vcx, 10).iter().all(|&y| y == start),
            "the replies stay where they were"
        );
        up(vcx, over, 1);
        let s = sel(vcx).expect("a selection");
        assert_eq!((s.anchor.key.as_str(), s.head.key.as_str()), ("m1", "m1"));
    }
}

/// The release ends the autoscroll: frames after it move nothing.
#[gpui::test]
fn the_panes_autoscroll_stops_on_release(cx: &mut TestAppContext) {
    let vcx = long_pane_at_end(cx);
    let start = replies_offset(vcx);
    let from = pat(vcx, "r24", 0);
    down(vcx, from, Modifiers::none(), 1);
    let over = pane_row(vcx, "m1");
    drag_move(vcx, over);
    let held = frames(vcx, 3);
    assert!(held[2] > start, "the held drag scrolled the replies up");
    up(vcx, over, 1);
    let after = replies_offset(vcx);
    assert!(
        frames(vcx, 10).iter().all(|&y| y == after),
        "nothing moves after the release"
    );
}

/// A drag past the pane's bottom still scrolls the replies down.
#[gpui::test]
fn a_drag_below_the_pane_scrolls_the_replies_down(cx: &mut TestAppContext) {
    let vcx = long_pane_at_end(cx);
    let field = probed(vcx, "thread-composer");
    // Back to the replies' top: the wheel over them.
    vcx.simulate_event(gpui::ScrollEvent {
        position: point(field.center().x, field.top() - px(40.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(20000.))),
        modifiers: Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let start = replies_offset(vcx);
    assert_eq!(start, 0.0, "the replies are at their top");
    let from = pat(vcx, "t1", 0);
    down(vcx, from, Modifiers::none(), 1);
    let s = sel(vcx).expect("a press selects");
    let pane = vcx
        .update(|window, cx| selection::pane_bounds(window, cx, s.pane))
        .expect("the pane is drawn");
    let below = point(from.x, pane.bottom() + px(40.));
    drag_move(vcx, below);
    let seen = frames(vcx, 10);
    let mut last = start;
    for &y in &seen {
        assert!(y <= last, "the replies scroll down ({last} to {y})");
        last = y;
    }
    assert!(
        last < start,
        "the replies scrolled down ({start} to {last})"
    );
    up(vcx, below, 1);
}

// Task 4 (alpha.30): the pane's reply rows with reactions, and its React grid by keyboard.

/// The pane of fixture `name`, opened by its chip.
fn pane_of<'a>(cx: &'a mut TestAppContext, name: &str) -> &'a mut VisualTestContext {
    let vcx = app_of(cx, name);
    let chip = probed(vcx, "thread-chip").center();
    click(vcx, chip);
    vcx.run_until_parked();
    vcx
}

/// Pane row `key`'s bounds.
fn row_bounds(vcx: &mut VisualTestContext, key: &str) -> Bounds<Pixels> {
    let id: &'static str = Box::leak(format!("thread-row-{key}").into_boxed_str());
    vcx.debug_bounds(id)
        .unwrap_or_else(|| panic!("pane row {key} is drawn"))
}

fn thread_grid_open(vcx: &mut VisualTestContext, key: &str) -> bool {
    use dilla_desktop::screens::reactions::picker::{self, Target};
    let target = Target::Thread {
        key: key.to_owned(),
    };
    vcx.update(|window, cx| picker::is_open(&target, window, cx))
}

#[gpui::test]
fn a_reacted_reply_grows_its_row(cx: &mut TestAppContext) {
    let plain = {
        let vcx = pane_of(cx, "threads/selection-pane");
        f32::from(row_bounds(vcx, "t2").size.height)
    };
    let vcx = pane_of(cx, "threads/selection-pane-reactions");
    let t2 = row_bounds(vcx, "t2");
    let t3 = row_bounds(vcx, "t3");
    let bar = dilla_desktop_ui::components::reactions::bar::bar_height(1);
    let grew = f32::from(t2.size.height) - plain;
    assert!(
        (grew - bar).abs() <= 2.0,
        "the reply grew by {grew}px, the bar is {bar}px"
    );
    assert!(
        t3.origin.y >= t2.bottom(),
        "t3 starts below t2 ({} vs {})",
        t3.origin.y,
        t2.bottom()
    );
}

/// Focus t2's row, open its menu with Shift+F10 and choose React with the keys alone (Up wraps to the last entry).
fn react_on_t2_by_keyboard(vcx: &mut VisualTestContext) {
    let at = pane_row(vcx, "t2");
    click(vcx, at);
    press(vcx, "shift-f10");
    assert!(has_item(vcx, "react"), "the menu offers React");
    press(vcx, "up");
    press(vcx, "enter");
    release(vcx, "enter");
    assert!(thread_grid_open(vcx, "t2"), "the grid is open");
}

#[gpui::test]
fn react_in_the_pane_by_keyboard_returns_focus(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    react_on_t2_by_keyboard(vcx);
    press(vcx, "escape");
    assert!(!thread_grid_open(vcx, "t2"), "Escape closed the grid");
    assert!(
        focused_article(vcx).is_some_and(|n| n.starts_with("Ada, ") && !n.contains("release plan")),
        "t2's row has the focus again: {:?}",
        focused_article(vcx)
    );
}

/// The emoji picker of the 2026-12-16 spec keeps the keyboard: Tab walks its four zones (search, categories, grid, tone)
/// and wraps, so it never reaches the pane's header behind it, and the picker stays open. (Before that picker, Tab left
/// the grid for the header's Threads button; the close path that button takes is `closing_the_thread_closes_its_grid`'s.)
#[gpui::test]
fn tab_stays_in_the_open_picker_of_a_pane_row(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    react_on_t2_by_keyboard(vcx);
    let mut search = 0;
    for _ in 0..12 {
        press(vcx, "tab");
        let focused = focused_node(vcx);
        assert!(
            !focused
                .as_ref()
                .is_some_and(|(_, n)| n.as_deref() == Some("Threads")),
            "Tab left the picker for the header"
        );
        if focused.is_some_and(|(_, n)| n.as_deref() == Some("Search emoji")) {
            search += 1;
        }
    }
    assert!(
        search >= 2,
        "Tab wrapped round the picker's zones to its search more than once"
    );
    assert!(thread_grid_open(vcx, "t2"), "the picker is still open");
}

#[gpui::test]
fn closing_the_thread_closes_its_grid(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    react_on_t2_by_keyboard(vcx);
    // Not a press (it would close the grid by itself): the close path the pane's close button and Escape share.
    vcx.update(dilla_desktop::screens::threads::close_thread);
    assert!(
        vcx.debug_bounds("thread-row-t2").is_none(),
        "the pane is closed"
    );
    assert!(!thread_grid_open(vcx, "t2"), "no grid outlives its pane");
}

#[gpui::test]
fn escape_closes_the_grid_first_and_then_the_pane(cx: &mut TestAppContext) {
    let vcx = pane_app(cx);
    react_on_t2_by_keyboard(vcx);
    press(vcx, "escape");
    assert!(
        !thread_grid_open(vcx, "t2"),
        "the first Escape closed the grid"
    );
    assert!(
        vcx.debug_bounds("thread-row-t2").is_some(),
        "the pane is still open"
    );
    press(vcx, "escape");
    assert!(
        vcx.debug_bounds("thread-row-t2").is_none(),
        "the second closed the pane"
    );
}
