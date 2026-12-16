//! Clickable people (Jonas 2026-12-16, "mentions should be clickable?"): an `@person` pill in a message, a message's author
//! name and avatar, and an `@person` pill in a thread pane open that person's profile card, by the pointer or the keyboard.
//! Escape closes the card and gives the focus back to what opened it. `@everyone`, a role, a person nobody knows and a
//! mention inside a hidden spoiler press nothing.
//!
//! The fixtures are `tests/fixtures/people-press.json` (m1: a link and `@Björn`; m2: `@everyone` and an unknown id; m3: a
//! hidden spoiler holding `@Ada`, then `@Mira`) and `tests/fixtures/people-thread.json` (thread t4 mentions `@Björn`, t3
//! `@everyone`). `@name@` in a fixture is that person's id.
//!
//! Run with `cargo test -p dilla-desktop --features automation --test people`.

#![cfg(feature = "automation")]

use std::path::{Path, PathBuf};

use gpui::{Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext};

use dilla_client::state::UserId;
use dilla_client::testing::spec::derive_id;
use dilla_desktop::app::{AppView, Launch};
use dilla_desktop::screens::members;
use dilla_desktop::screens::messages::ui;

fn person(local: &str) -> UserId {
    UserId(derive_id("person", local))
}

/// Fixture `name`'s app in a test window, its `@person@` tokens written as that person's id.
fn app_of<'a>(cx: &'a mut TestAppContext, name: &str) -> &'a mut VisualTestContext {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{name}.json"));
    let mut text = std::fs::read_to_string(path).expect("the fixture");
    for who in ["ada", "mira", "bjorn"] {
        text = text.replace(&format!("@{who}@"), &person(who).hex());
    }
    let loaded = dilla_desktop::fixture::Fixture::parse(&text, None).expect("it loads");
    cx.update(dilla_desktop::install);
    let (_app, vcx) =
        cx.add_window_view(move |window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    vcx.update(|window, _| {
        window.activate_window();
        window.refresh();
    });
    vcx.run_until_parked();
    vcx
}

fn selector(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn bounds(vcx: &mut VisualTestContext, id: String) -> Option<Bounds<Pixels>> {
    vcx.debug_bounds(selector(id))
}

fn click(vcx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
}

/// Whose card is open from a message, if one is.
fn card_of(vcx: &mut VisualTestContext) -> Option<UserId> {
    vcx.update(|window, cx| members::floating_card_of(window.window_handle().window_id(), cx))
}

fn card_drawn(vcx: &mut VisualTestContext) -> bool {
    vcx.debug_bounds("members-profile-card").is_some()
}

/// The link of row `key` that holds the focus.
fn focused_link(vcx: &mut VisualTestContext, key: &str) -> Option<usize> {
    vcx.update(|window, cx| {
        ui::handle(window, cx).and_then(|ui| ui.read(cx).links.focused(key, window))
    })
}

fn author_focused(vcx: &mut VisualTestContext, key: &str) -> bool {
    vcx.update(|window, cx| {
        ui::handle(window, cx).is_some_and(|ui| ui.read(cx).links.author_focused(key, window))
    })
}

/// A click on m1's plain text left of its link ("see "): the row takes the focus.
fn focus_row_m1(vcx: &mut VisualTestContext) {
    let link = bounds(vcx, "message-link-m1-0-0".into()).expect("m1's link");
    let advance = f32::from(link.size.width) / "https://example.com/a".len() as f32;
    click(
        vcx,
        gpui::point(link.origin.x - gpui::px(2.5 * advance), link.center().y),
    );
}

#[gpui::test]
fn a_clicked_mention_opens_that_persons_card_and_escape_gives_the_focus_back(
    cx: &mut TestAppContext,
) {
    let vcx = app_of(cx, "people-press");
    assert!(!card_drawn(vcx));
    // Link 0 of m1 is the address, link 1 the mention.
    let pill = bounds(vcx, "message-link-m1-1-0".into()).expect("the mention is pressable");
    click(vcx, pill.center());
    assert!(card_drawn(vcx), "the card is drawn");
    assert_eq!(card_of(vcx), Some(person("bjorn")));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!card_drawn(vcx), "Escape closes it");
    assert_eq!(card_of(vcx), None);
    assert_eq!(
        focused_link(vcx, "m1"),
        Some(1),
        "the focus is back on the mention"
    );
}

#[gpui::test]
fn a_press_outside_the_card_closes_it(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "people-press");
    let pill = bounds(vcx, "message-link-m1-1-0".into()).expect("the mention");
    click(vcx, pill.center());
    assert!(card_drawn(vcx));
    click(vcx, gpui::point(gpui::px(900.0), gpui::px(700.0)));
    assert!(!card_drawn(vcx));
}

#[gpui::test]
fn the_author_name_and_avatar_open_their_card(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "people-press");
    let name = bounds(vcx, "message-author-name-m1".into()).expect("the name is pressable");
    click(vcx, name.center());
    assert_eq!(card_of(vcx), Some(person("ada")), "the name opens Ada's");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(card_of(vcx), None);
    assert!(
        author_focused(vcx, "m1"),
        "the focus is back on the author name"
    );
    let avatar = bounds(vcx, "message-author-avatar-m1".into()).expect("the avatar is pressable");
    click(vcx, avatar.center());
    assert_eq!(card_of(vcx), Some(person("ada")), "the avatar opens it too");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(
        author_focused(vcx, "m1"),
        "the avatar gives the focus to the one stop, the name"
    );
}

#[gpui::test]
fn tab_reaches_the_author_then_the_mention_after_a_link_and_enter_opens_the_card(
    cx: &mut TestAppContext,
) {
    let vcx = app_of(cx, "people-press");
    focus_row_m1(vcx);
    let step = |vcx: &mut VisualTestContext| {
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
    };
    // From the row: its toolbar's buttons, the author, then the address and the mention in reading order.
    let mut presses = 0;
    while !author_focused(vcx, "m1") && presses < 12 {
        step(vcx);
        presses += 1;
    }
    assert!(author_focused(vcx, "m1"), "Tab reaches the author name");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        card_of(vcx),
        Some(person("ada")),
        "Enter opens the author's card"
    );
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(author_focused(vcx, "m1"));
    step(vcx);
    assert_eq!(focused_link(vcx, "m1"), Some(0), "the address comes first");
    step(vcx);
    assert_eq!(
        focused_link(vcx, "m1"),
        Some(1),
        "the mention is the next stop after the link"
    );
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        card_of(vcx),
        Some(person("bjorn")),
        "Enter opens Björn's card"
    );
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(
        focused_link(vcx, "m1"),
        Some(1),
        "Escape gives the focus back"
    );
    vcx.simulate_keystrokes("space");
    vcx.run_until_parked();
    assert_eq!(card_of(vcx), Some(person("bjorn")), "Space opens it too");
}

/// `@everyone`, a person nobody knows and a mention in a hidden spoiler have no press area; the mention after the
/// spoiler is the row's first link.
#[gpui::test]
fn broadcasts_unknown_people_and_hidden_spoilers_press_nothing(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "people-press");
    assert!(
        bounds(vcx, "message-link-m2-0-0".into()).is_none(),
        "no press area on @everyone or an unknown id"
    );
    let mira = bounds(vcx, "message-link-m3-0-0".into())
        .expect("the mention after the spoiler is the row's first link");
    assert!(
        bounds(vcx, "message-link-m3-1-0".into()).is_none(),
        "the one inside the hidden spoiler is none"
    );
    click(vcx, mira.center());
    assert_eq!(card_of(vcx), Some(person("mira")));
}

/// The thread pane: `@Björn` in a reply opens his card (the members aside is not drawn beside a thread), Escape gives the
/// focus back to the pill; `@everyone` presses nothing.
#[gpui::test]
fn a_thread_mention_opens_the_card_and_escape_gives_the_focus_back(cx: &mut TestAppContext) {
    let vcx = app_of(cx, "people-thread");
    let chip = vcx.debug_bounds("thread-chip").expect("the chip").center();
    click(vcx, chip);
    assert!(
        bounds(vcx, "thread-person-t3-0-0".into()).is_none(),
        "@everyone presses nothing"
    );
    let pill = bounds(vcx, "thread-person-t4-0-0".into()).expect("the mention is pressable");
    click(vcx, pill.center());
    assert!(card_drawn(vcx));
    assert_eq!(card_of(vcx), Some(person("bjorn")));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!card_drawn(vcx));
    let (role, name) = focused_node(vcx).expect("a focused element");
    assert_eq!(role, gpui::accesskit::Role::Button);
    assert_eq!(name.as_deref(), Some("Björn, open profile"));
    // From the keyboard: Enter on the pill's stop opens the card again.
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(card_of(vcx), Some(person("bjorn")));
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
