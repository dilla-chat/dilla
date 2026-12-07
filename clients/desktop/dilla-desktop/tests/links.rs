//! Live bug T11 (2026-12-04): a link in a message opens in the browser on a click, or from the keyboard (Tab to it, then
//! Enter), and its right-click menu (or the context-menu key) opens or copies it; a code card's Copy copies its code and
//! says "Copied" for a moment. Only an address `markdown::safe_link` accepts again at the click is opened, and it is
//! the address the link shows. The fixture is `parity/fixtures/messages/links.json`: m1 holds a short link, m2 one long
//! enough to wrap, m3 two addresses the spec keeps as text, m4 a code card and m5 a lookalike host.
//!
//! Run with `cargo test -p dilla-desktop --features automation --test links`.

#![cfg(feature = "automation")]

use std::path::{Path, PathBuf};

use gpui::{Bounds, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext};

use dilla_desktop::screens::messages::ui;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures")
        .join(format!("{name}.json"))
}

/// The links fixture's app in a test window.
fn app(cx: &mut TestAppContext) -> &mut VisualTestContext {
    app_of(cx, "messages/links")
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
    vcx
}

fn selector(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// The hit area of fragment `frag` (one per line the link is drawn on) of link `link` in row `row`.
fn link(
    vcx: &mut VisualTestContext,
    row: &str,
    link: usize,
    frag: usize,
) -> Option<Bounds<Pixels>> {
    vcx.debug_bounds(selector(format!("message-link-{row}-{link}-{frag}")))
}

fn opened(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.opened_url()
}

fn clipboard(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()))
}

fn click(vcx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
}

/// The row `key`'s own focus handle holds the focus.
fn row_focused(vcx: &mut VisualTestContext, key: &str) -> bool {
    vcx.update(|window, cx| {
        ui::handle(window, cx).is_some_and(|ui| {
            ui.read(cx)
                .row_focus
                .get(key)
                .is_some_and(|h| h.is_focused(window))
        })
    })
}

/// The link of row `key` that holds the focus.
fn focused_link(vcx: &mut VisualTestContext, key: &str) -> Option<usize> {
    vcx.update(|window, cx| {
        ui::handle(window, cx).and_then(|ui| ui.read(cx).links.focused(key, window))
    })
}

/// A point on m1's plain text "see " left of its link: `columns_left` characters left of the link, a character's
/// advance measured from the link's own box (`https://example.com/a`, 21 characters).
fn row_text(
    vcx: &mut VisualTestContext,
    link_box: Bounds<Pixels>,
    columns_left: f32,
) -> gpui::Point<Pixels> {
    let _ = vcx;
    let advance = f32::from(link_box.size.width) / "https://example.com/a".len() as f32;
    gpui::point(
        link_box.origin.x - gpui::px(columns_left * advance),
        link_box.center().y,
    )
}

#[gpui::test]
fn a_link_click_opens_its_address(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let hit = link(vcx, "m1", 0, 0).expect("the link in m1 has a click area");
    click(vcx, hit.center());
    assert_eq!(opened(vcx).as_deref(), Some("https://example.com/a"));
}

#[gpui::test]
fn plain_text_click_opens_nothing(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let hit = link(vcx, "m1", 0, 0).expect("the link in m1 has a click area");
    // "see " sits left of the link: its middle character.
    let at = row_text(vcx, hit, 2.5);
    click(vcx, at);
    assert_eq!(
        opened(vcx),
        None,
        "a press on the text around a link opens nothing"
    );
}

#[gpui::test]
fn the_second_line_of_a_wrapped_link_opens(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let first = link(vcx, "m2", 0, 0).expect("the long link's first line");
    let second = link(vcx, "m2", 0, 1).expect("the long link wraps onto a second line");
    assert!(second.origin.y > first.origin.y, "one hit area a line");
    click(vcx, second.center());
    let href = opened(vcx).expect("the second line opens the link");
    assert!(
        href.starts_with("https://example.com/raid-notes-for-saturday-night/")
            && href.ends_with("/end"),
        "the whole address, not the line's part: {href}"
    );
}

#[gpui::test]
fn an_unsafe_link_has_no_click_area(cx: &mut TestAppContext) {
    let vcx = app(cx);
    assert!(
        link(vcx, "m3", 0, 0).is_none(),
        "`[x](javascript:…)` and an address with a password stay text"
    );
    // The lookalike host is shown and opened as punycode, never as the Cyrillic letters.
    let hit = link(vcx, "m5", 0, 0).expect("the lookalike is a link");
    click(vcx, hit.center());
    let href = opened(vcx).expect("the lookalike opens");
    assert!(
        href.starts_with("https://xn--") && href.is_ascii(),
        "punycode: {href}"
    );
    // And the click-time check refuses an address that is not exactly what the parser makes.
    vcx.update(|_, cx| {
        use dilla_desktop::screens::messages::links::open;
        assert!(!open("javascript:alert(1)", cx));
        assert!(!open("https://user:pw@example.com/", cx));
        assert!(
            !open("https://example.com", cx),
            "not normalised: not what a link shows"
        );
    });
}

#[gpui::test]
fn copy_link_puts_the_address_on_the_clipboard(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let hit = link(vcx, "m1", 0, 0).expect("the link in m1 has a click area");
    vcx.simulate_mouse_down(hit.center(), MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(hit.center(), MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("menu-item-open").is_some(),
        "the menu offers Open link"
    );
    let copy = vcx
        .debug_bounds("menu-item-copy")
        .expect("the menu offers Copy link");
    click(vcx, copy.center());
    assert_eq!(clipboard(vcx).as_deref(), Some("https://example.com/a"));
    assert_eq!(opened(vcx), None, "copying opens nothing");
    assert!(
        vcx.debug_bounds("menu-item-copy").is_none(),
        "the menu closed"
    );
}

#[gpui::test]
fn the_code_block_copy_button_copies_and_says_copied(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let label = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            ui::handle(window, cx).is_some_and(|ui| ui.read(cx).links.copied("m4", 0))
        })
    };
    assert!(!label(vcx));
    let copy = vcx
        .debug_bounds("code-copy-m4-0")
        .expect("the card's Copy button");
    click(vcx, copy.center());
    assert_eq!(clipboard(vcx).as_deref(), Some("echo hi"));
    assert!(label(vcx), "the button says Copied");
    let said = vcx.update(|window, cx| dilla_desktop_ui::a11y::last_announcement(window, cx));
    assert_eq!(
        said.as_deref(),
        Some("Copied"),
        "and a screen reader hears it"
    );
    vcx.executor().advance_clock(
        dilla_desktop::screens::messages::links::COPIED + std::time::Duration::from_millis(1),
    );
    vcx.run_until_parked();
    assert!(!label(vcx), "and Copy again after a moment");
}

#[gpui::test]
fn a_link_click_does_not_trigger_the_row(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let hit = link(vcx, "m1", 0, 0).expect("the link in m1 has a click area");
    click(vcx, hit.center());
    assert!(!row_focused(vcx, "m1"), "the link's press is not the row's");
    // The control: a press on the row's own text focuses the row.
    let at = row_text(vcx, hit, 2.5);
    click(vcx, at);
    assert!(
        row_focused(vcx, "m1"),
        "a press on the row's text takes the row"
    );
}

#[gpui::test]
fn tab_reaches_a_link_and_enter_opens_it(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let hit = link(vcx, "m1", 0, 0).expect("the link in m1 has a click area");
    let at = row_text(vcx, hit, 2.5);
    click(vcx, at);
    assert!(row_focused(vcx, "m1"));
    // From the row: its toolbar's buttons, then the link.
    let mut presses = 0;
    while focused_link(vcx, "m1").is_none() && presses < 8 {
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
        presses += 1;
    }
    assert_eq!(focused_link(vcx, "m1"), Some(0), "Tab reaches the link");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(opened(vcx).as_deref(), Some("https://example.com/a"));
    // The context-menu key opens its menu, focus on its first item; Escape gives the focus back to the link.
    vcx.simulate_keystrokes("shift-f10");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("menu-item-copy").is_some(),
        "Shift+F10 opens the link's menu"
    );
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("menu-item-copy").is_none());
    assert_eq!(
        focused_link(vcx, "m1"),
        Some(0),
        "the focus is back on the link"
    );
}

/// A GPUI-only reference (`native/messages-link-menu`): the menu of Ada's link in #general, opened from the keyboard
/// (the row, Tab to its link, Shift+F10): Open link and Copy link under the link. The web's link has the browser's menu.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_messages_link_menu() {
    dilla_parity::screen::assert_native_screen(
        &fixture("messages/links"),
        "messages-link-menu",
        |app| {
            app.click("message-row-0");
            app.wait_idle();
            for _ in 0..8 {
                if app.focused().as_deref() == Some("message-link-m1-0-0") {
                    break;
                }
                app.press("tab");
                app.wait_idle();
            }
            assert_eq!(app.focused().as_deref(), Some("message-link-m1-0-0"));
            app.press("shift-f10");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("messages/links differs from its golden shot: {e}"));
}

/// Fix round 1: a scheme written in capitals is still a link; it shows its normalised address and opens exactly that
/// (`messages/links-case`: m1 `HTTPS://EXAMPLE.COM/Up`, m2 `MAILTO:ada@example.com`).
#[gpui::test]
fn capital_schemes_open_as_drawn(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "messages/links-case");
    let https = link(vcx, "m1", 0, 0).expect("HTTPS:// is a link");
    click(vcx, https.center());
    assert_eq!(opened(vcx).as_deref(), Some("https://example.com/Up"));
    let mail = link(vcx, "m2", 0, 0).expect("MAILTO: is a link");
    click(vcx, mail.center());
    assert_eq!(opened(vcx).as_deref(), Some("mailto:ada@example.com"));
}

/// Fix round 1: the code card's Copy is reached by Tab from its row; Enter and Space copy, and "Copied" is read out
/// (the web's status text, WCAG 4.1.3).
#[gpui::test]
fn the_code_block_copy_is_reached_by_tab_and_copies_from_the_keyboard(cx: &mut TestAppContext) {
    let vcx = app(cx);
    let copy = vcx
        .debug_bounds("code-copy-m4-0")
        .expect("the card's Copy button");
    // The row's head ("Ada"), left of the card's Copy: a press there takes the row.
    let card_left = copy.origin.x - gpui::px(400.0);
    click(vcx, gpui::point(card_left, copy.origin.y - gpui::px(30.0)));
    assert!(row_focused(vcx, "m4"), "the press took m4's row");
    let copy_focused = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            ui::handle(window, cx).and_then(|ui| ui.read(cx).links.copy_focused("m4", window))
        })
    };
    let mut presses = 0;
    while copy_focused(vcx).is_none() && presses < 8 {
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
        presses += 1;
    }
    assert_eq!(copy_focused(vcx), Some(0), "Tab reaches Copy");
    for key in ["enter", "space"] {
        vcx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new())));
        vcx.simulate_keystrokes(key);
        vcx.run_until_parked();
        assert_eq!(clipboard(vcx).as_deref(), Some("echo hi"), "{key} copies");
    }
    let said = vcx.update(|window, cx| dilla_desktop_ui::a11y::last_announcement(window, cx));
    assert_eq!(said.as_deref(), Some("Copied"));
}

/// The wide-table fixture's row m1, focused by a press on its text above the table, and Tab until `done`.
fn tab_until(vcx: &mut VisualTestContext, done: impl Fn(&mut VisualTestContext) -> bool) {
    let table = vcx
        .debug_bounds("message-table-m1-0")
        .expect("the wide table has a scroll box");
    click(
        vcx,
        gpui::point(
            table.origin.x + gpui::px(10.0),
            table.origin.y - gpui::px(12.0),
        ),
    );
    assert!(row_focused(vcx, "m1"), "the press took the row");
    let mut presses = 0;
    while !done(vcx) && presses < 12 {
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
        presses += 1;
    }
    assert!(done(vcx), "Tab got there");
}

fn table_focused(vcx: &mut VisualTestContext) -> bool {
    vcx.update(|window, cx| {
        ui::handle(window, cx)
            .is_some_and(|ui| ui.read(cx).links.table_focused("m1", window) == Some(0))
    })
}

fn table_offset(vcx: &mut VisualTestContext) -> f32 {
    vcx.update(|window, cx| {
        ui::handle(window, cx).map_or(0.0, |ui| ui.read(cx).links.table_offset("m1", 0))
    })
}

/// WCAG 2.1.1: a table wider than the message is a tab stop, and Right and Left scroll it.
#[gpui::test]
fn a_wide_table_scrolls_with_the_arrow_keys(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "messages/wide-table");
    let table = vcx.debug_bounds("message-table-m1-0").expect("scroll box");
    tab_until(vcx, table_focused);
    assert_eq!(table_offset(vcx), 0.0);
    vcx.simulate_keystrokes("right right");
    vcx.run_until_parked();
    assert!(table_offset(vcx) < 0.0, "Right scrolls the table sideways");
    let scrolled = table_offset(vcx);
    vcx.simulate_keystrokes("left");
    vcx.run_until_parked();
    assert!(table_offset(vcx) > scrolled, "Left scrolls back");
    // It never leaves the column.
    let after = vcx.debug_bounds("message-table-m1-0").expect("scroll box");
    assert_eq!(after.size.width, table.size.width);
}

/// WCAG 2.4.7: a link focused in a hidden column scrolls into view.
#[gpui::test]
fn a_focused_link_in_a_hidden_column_scrolls_into_view(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "messages/wide-table");
    let table = vcx.debug_bounds("message-table-m1-0").expect("scroll box");
    let hidden = link(vcx, "m1", 0, 0).expect("the link's area");
    assert!(
        hidden.right() > table.right(),
        "the link starts off-screen to the right: {hidden:?} in {table:?}"
    );
    tab_until(vcx, |vcx| focused_link(vcx, "m1") == Some(0));
    let seen = link(vcx, "m1", 0, 0).expect("the link's area");
    assert!(
        seen.left() >= table.left() && seen.right() <= table.right() + gpui::px(1.0),
        "the focused link is inside the box: {seen:?} in {table:?}"
    );
}

/// A focused link is scrolled to once, when the focus arrives: a pointer scroll afterwards does not snap back.
#[gpui::test]
fn a_pointer_scroll_is_not_undone_while_the_link_keeps_the_focus(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "messages/wide-table");
    tab_until(vcx, |vcx| focused_link(vcx, "m1") == Some(0));
    let revealed = table_offset(vcx);
    assert!(revealed < 0.0, "the link was scrolled to");
    let table = vcx.debug_bounds("message-table-m1-0").expect("scroll box");
    // A pointer scroll back to the start (a positive delta moves the content right).
    vcx.simulate_event(gpui::ScrollEvent {
        position: table.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(100_000.0), gpui::px(0.0))),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert_eq!(focused_link(vcx, "m1"), Some(0), "the link keeps the focus");
    assert_eq!(
        table_offset(vcx),
        0.0,
        "the table stays where the pointer left it"
    );
}

// Jonas 2026-12-07: "tables in markdown becomes strange when using scroll because we scroll in the app and then it
// scrolls in the table, and there's no visual scroll for a table". The fixture `messages/wide-table-log` is a log taller
// than the window: forty short messages, m1 with the wide table, then m2 with a table that fits.

const WIDE: &str = "message-table-m1-0";
const WIDE_BAR: &str = "message-table-bar-m1-0";
const WIDE_THUMB: &str = "message-table-thumb-m1-0";

fn long_log(cx: &mut TestAppContext) -> &mut VisualTestContext {
    app_of(cx, "messages/wide-table-log")
}

fn bounds(vcx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// A wheel or trackpad delta (`dx`, `dy` px) at `at`, with `modifiers`.
fn wheel(
    vcx: &mut VisualTestContext,
    at: gpui::Point<Pixels>,
    dx: f32,
    dy: f32,
    modifiers: Modifiers,
) {
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(dx), gpui::px(dy))),
        modifiers,
        ..Default::default()
    });
    vcx.run_until_parked();
}

/// The log scrolled up a little by a wheel over the messages above the table, so it can move either way.
fn log_off_the_end(vcx: &mut VisualTestContext) {
    let table = bounds(vcx, WIDE);
    wheel(
        vcx,
        gpui::point(table.center().x, table.top() - gpui::px(60.0)),
        0.0,
        120.0,
        Modifiers::none(),
    );
    let moved = bounds(vcx, WIDE);
    assert!(
        moved.top() > table.top(),
        "a wheel over the messages scrolls the log: {table:?} -> {moved:?}"
    );
}

/// A vertical wheel over a table that overflows scrolls the log, never the table.
#[gpui::test]
fn a_vertical_wheel_over_a_wide_table_scrolls_the_log(cx: &mut TestAppContext) {
    let vcx = long_log(cx);
    for dy in [80.0, -50.0] {
        let table = bounds(vcx, WIDE);
        wheel(vcx, table.center(), 0.0, dy, Modifiers::none());
        assert_eq!(
            table_offset(vcx),
            0.0,
            "a {dy}px wheel left the table alone"
        );
        let moved = bounds(vcx, WIDE);
        assert_eq!(
            f32::from(moved.top() - table.top()),
            dy,
            "a {dy}px wheel over the table scrolled the log"
        );
    }
}

/// A horizontal wheel, or Shift with a vertical one, scrolls the table and not the log.
#[gpui::test]
fn a_horizontal_or_shift_wheel_scrolls_only_the_table(cx: &mut TestAppContext) {
    let vcx = long_log(cx);
    log_off_the_end(vcx);
    let table = bounds(vcx, WIDE);
    wheel(vcx, table.center(), -60.0, 0.0, Modifiers::none());
    assert_eq!(
        table_offset(vcx),
        -60.0,
        "a horizontal wheel scrolls the table"
    );
    assert_eq!(bounds(vcx, WIDE).top(), table.top(), "the log stays");
    wheel(vcx, table.center(), 0.0, -40.0, Modifiers::shift());
    assert_eq!(table_offset(vcx), -100.0, "Shift+wheel scrolls the table");
    assert_eq!(bounds(vcx, WIDE).top(), table.top(), "the log stays");
}

/// A diagonal trackpad gesture splits: its x part scrolls the table, its y part the log.
#[gpui::test]
fn a_diagonal_gesture_splits_between_table_and_log(cx: &mut TestAppContext) {
    let vcx = long_log(cx);
    let table = bounds(vcx, WIDE);
    wheel(vcx, table.center(), -30.0, 50.0, Modifiers::none());
    assert_eq!(table_offset(vcx), -30.0, "the x part scrolls the table");
    assert_eq!(
        f32::from(bounds(vcx, WIDE).top() - table.top()),
        50.0,
        "the y part scrolls the log"
    );
}

/// A table that overflows has a horizontal scrollbar under it whose thumb shows the scroll; one that fits has none and
/// takes no wheel.
#[gpui::test]
fn only_an_overflowing_table_has_a_scrollbar(cx: &mut TestAppContext) {
    let vcx = long_log(cx);
    let (table, bar, thumb) = (
        bounds(vcx, WIDE),
        bounds(vcx, WIDE_BAR),
        bounds(vcx, WIDE_THUMB),
    );
    assert!(bar.top() >= table.bottom(), "the bar is under the table");
    assert_eq!(bar.left(), table.left());
    assert_eq!(bar.size.width, table.size.width, "the bar spans the box");
    assert!(
        bar.size.height > gpui::px(0.0) && bar.size.height <= gpui::px(8.0),
        "the bar is thin: {bar:?}"
    );
    assert_eq!(thumb.left(), bar.left(), "the thumb starts at the left");
    assert!(
        thumb.size.width < bar.size.width,
        "the thumb is as much of the bar as the box is of the table"
    );
    assert!(
        vcx.debug_bounds("message-table-bar-m2-0").is_none(),
        "a table that fits has no scrollbar"
    );
    assert!(
        vcx.debug_bounds("message-table-m2-0").is_none(),
        "a table that fits is no scroll box"
    );
    wheel(vcx, table.center(), -10_000.0, 0.0, Modifiers::none());
    let end = bounds(vcx, WIDE_THUMB);
    assert!(
        (f32::from(end.right() - bar.right())).abs() < 0.5,
        "scrolled to the end, the thumb is at the right: {end:?} in {bar:?}"
    );
}

/// Dragging the thumb scrolls the table; the log stays.
#[gpui::test]
fn dragging_the_thumb_scrolls_the_table(cx: &mut TestAppContext) {
    let vcx = long_log(cx);
    let (table, thumb) = (bounds(vcx, WIDE), bounds(vcx, WIDE_THUMB));
    let from = thumb.center();
    let to = gpui::point(from.x + gpui::px(40.0), from.y);
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    let moved = bounds(vcx, WIDE_THUMB);
    assert!(
        (f32::from(moved.left() - thumb.left()) - 40.0).abs() < 0.5,
        "the thumb follows the pointer: {thumb:?} -> {moved:?}"
    );
    assert!(table_offset(vcx) < 0.0, "the drag scrolled the table");
    assert_eq!(bounds(vcx, WIDE).top(), table.top(), "the log stays");
}

/// The arrow keys still scroll the table in the long log, and the thumb follows.
#[gpui::test]
fn the_arrow_keys_still_scroll_a_table_in_a_long_log(cx: &mut TestAppContext) {
    let vcx = long_log(cx);
    let thumb = bounds(vcx, WIDE_THUMB);
    tab_until(vcx, table_focused);
    vcx.simulate_keystrokes("right right");
    vcx.run_until_parked();
    assert!(table_offset(vcx) < 0.0, "Right scrolls the table sideways");
    assert!(
        bounds(vcx, WIDE_THUMB).left() > thumb.left(),
        "the thumb follows the keys"
    );
}
