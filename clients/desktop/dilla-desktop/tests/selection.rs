//! The log's message text selection (plan 2026-12-07). Task 1: a message draws its inset focus ring only while the focus
//! in it arrived by keyboard; a press shows none. The fixture is `parity/fixtures/messages/selection.json`: s1 ada
//! `hello brave new world`, s2 bjorn `second **bold** line`, s3 ada a link, s4 mira a code card, s5 ada an emoji.
//!
//! Run with `cargo test -p dilla-desktop --features automation --test selection`.

#![cfg(feature = "automation")]

use std::path::{Path, PathBuf};

use gpui::{Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext};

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
