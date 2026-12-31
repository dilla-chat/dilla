//! Task 11's parity, behaviour and keyboard tests for the threads area (standard procedure S4 to S6).
//!
//! The parity tests compare the app's frame of each fixture with the web client's (`parity/references/linux/threads/`).
//! The behaviour and keyboard tests drive the automation build on those fixtures: a fixture draws the app without a
//! network, so what a click opens (the pane) is the area's own state; the client-level halves of
//! `e2e/web/threads.spec.ts` are in `dilla-client/tests/threads.rs`, against a real dillad.

use std::path::{Path, PathBuf};
use std::time::Duration;

use dilla_desktop::strings::t;
use dilla_parity::Driver;
use dilla_parity::screen::assert_screen;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/threads")
        .join(format!("{name}.json"))
}

fn launch(name: &str) -> Driver {
    let mut driver = Driver::launch_fixture(&fixture(name), None, &[]);
    driver.wait_idle();
    driver
}

macro_rules! parity {
    ($($test:ident => $name:literal $(, $why:literal)?),* $(,)?) => {$(
        #[test]
        #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = "references are Linux and macOS only")]
        $(#[cfg_attr(any(target_os = "linux", target_os = "macos"), ignore = $why)])?  // elsewhere the line above already ignores it
        fn $test() {
            let report = assert_screen(&fixture($name))
                .unwrap_or_else(|e| panic!("threads/{} differs from its web reference: {e}", $name));
            println!("SCREEN threads/{}: {} text lines, chrome {:.4} %", $name, report.text_lines, report.chrome_pct);
        }
    )*};
}

parity! {
    parity_threads_reply_chip => "reply-chip",
    parity_threads_reply_chip_b => "reply-chip-b",
    parity_threads_pane_open => "pane-open",
    parity_threads_count => "count",
    parity_threads_count_b => "count-b",
    // Task 19b: replies in the log and the open thread pane at the compact density (`"density": "compact"`).
    parity_threads_reply_compact => "reply-compact",
    parity_threads_pane_compact => "pane-compact",
    // Task 41: a Bot's poll posted in the thread (`/poll create` from its composer) has its card in the pane.
    parity_threads_poll_card => "poll-card",
}

/// GPUI references since the open-source pass (Jonas 2026-11-28): the `-b` fixtures' text no longer names the maintainer's
/// deployment, so their web frames (tied to the old fixture by digest) are gone and the screen is its own golden
/// (`native/threads-<state>`). `prepare` is the fixture's steps, which a native screen does not replay.
fn native_thread(state: &str, prepare: impl FnOnce(&mut Driver)) {
    let report = dilla_parity::screen::assert_native_screen(
        &fixture(state),
        &format!("threads-{state}"),
        prepare,
    )
    .unwrap_or_else(|e| panic!("threads/{state} differs from its golden shot: {e}"));
    println!(
        "SCREEN native/threads-{state}: {} text lines, chrome {:.4} %",
        report.text_lines, report.chrome_pct
    );
}

/// The root and two replies came back from the history backup: one line over the first that did not.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_threads_restored_pane() {
    native_thread("restored-pane", |app| {
        app.click("thread-chip");
        app.wait_idle();
    });
}

/// Mira shared the root and two replies: one line over them, one where they end, and nothing on the rows.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_threads_shared_pane() {
    native_thread("shared-pane", |app| {
        app.click("thread-chip");
        app.wait_idle();
    });
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_threads_pane_open_b() {
    native_thread("pane-open-b", |app| {
        app.click("thread-chip");
        app.wait_idle();
    });
}

/// A GPUI-only reference (`native/threads-unread-count`): the thread under Mira's message is read up to Ada's own reply, so
/// Bjorn's and Mira's replies are unread: the chip reads "3 replies, 2 new", the open pane header "#general, 2 new", and its accent "NEW
/// MESSAGES" rule sits above his reply.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_threads_unread_count() {
    native_thread("unread-count", |app| {
        app.click("thread-chip");
        app.wait_for("thread-close", SOON);
    });
}

/// A GPUI-only reference (`native/threads-thread-list`): the header's Threads button opens the channel's thread list, latest
/// reply first: Mira's thread with two unread replies (bold, with the dot), Ada's first message, and a thread whose root was
/// deleted. A fourth message has no thread and is not listed.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_threads_thread_list() {
    native_thread("thread-list", |app| {
        app.click("header-threads");
        app.wait_for("thread-list-row-2", SOON);
    });
}

/// The unread count is on the chip before the thread is opened; the pane then has the count in its header and the divider
/// above the first unread reply, and no pill while that reply is in view.
#[test]
fn the_chip_header_and_divider_carry_the_unread_thread() {
    let mut d = launch("unread-count");
    let text =
        |d: &mut Driver| -> Vec<String> { d.text_lines().into_iter().map(|l| l.text).collect() };
    assert!(
        text(&mut d).iter().any(|l| l.contains("2 new")),
        "the chip counts the unread reply: {:?}",
        text(&mut d)
    );
    assert!(d.element("thread-new-divider").is_none(), "no pane yet");
    d.click("thread-chip");
    d.wait_for("thread-close", SOON);
    d.wait_idle();
    assert!(
        d.element("thread-new-divider").is_some(),
        "the pane's divider sits above the unread reply"
    );
    assert!(
        text(&mut d)
            .iter()
            .any(|l| l.contains("#general") && l.contains("2 new")),
        "the header counts it: {:?}",
        text(&mut d)
    );
    assert!(d.element("thread-jump-unread").is_none());
}

/// Task 31: `/` typed in the thread's composer opens the command list over it. A GPUI reference since desktop polish 1
/// (Jonas 2026-11-29): the list now starts at the pane's edge and shows whole rows, which the web's frame does not.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_threads_command_list() {
    native_thread("command-list", |app| {
        app.click("thread-chip");
        app.wait_idle();
        app.type_text("thread-composer", "/");
        app.wait_idle();
    });
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_threads_command_list_b() {
    native_thread("command-list-b", |app| {
        app.click("thread-chip");
        app.wait_idle();
        app.type_text("thread-composer", "/");
        app.wait_idle();
    });
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_threads_poll_card_b() {
    native_thread("poll-card-b", |app| {
        app.click("thread-chip");
        app.wait_idle();
    });
}

/// A GPUI-only reference (the web never draws a "load earlier" in a thread): `pane-open`'s world with 201 replies, so the
/// open thread holds its newest 200 and "load earlier" sits over the first of them (Task 17).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_thread_earlier() {
    dilla_parity::screen::assert_native_screen(
        &fixture("thread-earlier"),
        "thread-earlier",
        |app| {
            app.click("thread-chip");
            app.wait_for("thread-close", SOON);
            // The pane's `has_earlier` before the shot: the button is its only trace.
            app.wait_for("thread-earlier", SOON);
        },
    )
    .unwrap_or_else(|e| panic!("threads/thread-earlier differs from its golden shot: {e}"));
}

const SOON: Duration = Duration::from_secs(5);

/// A reply shows its reply line, naming the original (e2e/web/conversation.spec.ts: the reply line is a button).
#[test]
fn a_reply_draws_its_reply_line() {
    let mut app = launch("reply-chip");
    let line = app.wait_for("reply-line", SOON);
    assert!(line.width > 0.0 && line.height > 0.0, "{line:?}");
}

/// A root with replies shows its count under its body, and a message without a thread shows none.
#[test]
fn the_count_chip_is_on_the_root_and_nowhere_else() {
    let mut app = launch("count");
    let chip = app.wait_for("thread-chip", SOON);
    // 24px high (MessageRow.css `.d-message-row__thread`).
    assert_eq!(chip.height, 24.0, "{chip:?}");
    let mut plain = launch("reply-chip");
    assert!(plain.element("thread-chip").is_none(), "no thread, no chip");
}

/// threads.spec.ts test 1: the pane is in the aside, a column beside the channel, and opening leaves its composer unfocused.
#[test]
fn thread_pane_opens_in_the_aside_with_its_composer_unfocused() {
    let mut app = launch("pane-open");
    assert!(app.element("thread-close").is_none(), "closed until opened");
    app.click("thread-chip");
    let close = app.wait_for("thread-close", SOON);
    let composer = app.wait_for("thread-composer", SOON);
    // `--thread-w`: 340px at the window's right edge, over the sidebar-less column.
    assert!(
        close.x + close.width <= 1280.0 && close.x >= 1280.0 - 340.0,
        "{close:?}"
    );
    assert!(composer.y > close.y, "the composer is below the head");
    assert_ne!(
        app.focused().as_deref(),
        Some("thread-composer"),
        "no script focus on open"
    );
}

/// Jonas, 2026-12-12 (screenshots): the pane filled a fixed 340px of an aside column that is 224 to 448px, so a wider column
/// left a gap and a narrower one pushed the pane past the window's edge. It fills its column at both limits, whichever
/// of the thread, the list and the empty list is open.
#[test]
fn the_threads_pane_fills_its_column_at_every_aside_width() {
    // `(fixture, how the pane opens, an element only that view has, its close button)`.
    let views: [(&str, &str, &str, &str); 3] = [
        ("pane-open", "thread-chip", "thread-close", "thread-close"),
        (
            "thread-list",
            "header-threads",
            "thread-list-row-0",
            "thread-list-close",
        ),
        (
            "reply-chip",
            "header-threads",
            "thread-list-empty",
            "thread-list-close",
        ),
    ];
    for (name, open, mark, close_id) in views {
        let mut app = launch(name);
        app.click(open);
        app.wait_for(mark, SOON);
        // The aside splitter's keys: End is the widest column (28rem), Home the narrowest (14rem).
        app.click("splitter-aside");
        for (key, column) in [("end", 448.0_f32), ("home", 224.0)] {
            app.press(key);
            app.wait_idle();
            let close = app.wait_for(close_id, SOON);
            let pane = app.wait_for("thread-pane-box", SOON);
            // The window's right edge less the head's 8px padding at the widest; never past the window at the narrowest.
            assert!(close.x + close.width <= 1280.0, "{name} {key}: {close:?}");
            assert!(
                close.x + close.width >= 1280.0 - 16.0,
                "{name} {key}: a gap to the right of the pane: {close:?}"
            );
            assert!(close.x >= 1280.0 - column, "{name} {key}: {close:?}");
            assert!(
                (pane.x + pane.width - 1280.0).abs() < 1.0 && (pane.width - column).abs() < 1.0,
                "{name} {key}: the pane is its column ({column}): {pane:?}"
            );
        }
    }
}

/// Task 41 (ThreadView.tsx:242-244): a Bot's poll posted in a thread is drawn by the same row as the log's, so its card is in
/// the pane (the aside), not behind the log.
#[test]
fn a_poll_in_a_thread_draws_its_card() {
    let mut app = launch("poll-card");
    assert!(app.element("poll-card").is_none(), "closed until opened");
    app.click("thread-chip");
    let card = app.wait_for("poll-card", SOON);
    let composer = app.wait_for("thread-composer", SOON);
    assert!(card.x >= composer.x, "{card:?} {composer:?}");
}

/// The pane's × closes it.
#[test]
fn the_close_button_closes_the_pane() {
    let mut app = launch("pane-open");
    app.click("thread-chip");
    app.wait_for("thread-close", SOON);
    app.click("thread-close");
    app.wait_idle();
    assert!(app.element("thread-close").is_none());
}

/// Keyboard (task 11): Escape inside the pane closes it and nothing more, and focus returns to the thread's chip.
#[test]
fn keyboard_threads_escape_closes_the_pane_and_returns_focus_to_the_chip() {
    let mut app = launch("pane-open");
    app.click("thread-chip");
    app.wait_for("thread-composer", SOON);
    app.click("thread-composer");
    assert_eq!(app.focused().as_deref(), Some("thread-composer"));
    app.press("escape");
    app.wait_idle();
    assert!(
        app.element("thread-close").is_none(),
        "Escape closed the pane"
    );
    assert_eq!(
        app.focused().as_deref(),
        Some("thread-chip"),
        "focus is back on the chip"
    );
}

/// Keyboard: the pane's focus order is the close button, the pane's messages (one tab stop, Task 10), then the composer;
/// Enter on the chip opens the thread.
#[test]
fn keyboard_threads_focus_order() {
    let mut app = launch("pane-open");
    app.click("thread-chip");
    app.wait_for("thread-composer", SOON);
    app.click("thread-composer");
    app.press("shift-tab");
    let row = app.focused();
    assert!(
        row.as_deref()
            .is_some_and(|r| !matches!(r, "thread-close" | "thread-composer")),
        "the pane's messages come between the close button and the composer: {row:?}"
    );
    app.press("shift-tab");
    assert_eq!(
        app.focused().as_deref(),
        Some("thread-close"),
        "the close button precedes the messages"
    );
    app.press("tab");
    assert_eq!(app.focused(), row, "then the one message stop");
    // Tab from the focused message walks its toolbar's buttons (shown while it holds the focus), then the composer.
    let mut presses = 0;
    while app.focused().as_deref() != Some("thread-composer") && presses < 6 {
        app.press("tab");
        presses += 1;
    }
    assert_eq!(app.focused().as_deref(), Some("thread-composer"));
    // Closed from the keyboard, then opened from the keyboard: Enter on the focused chip.
    app.press("escape");
    app.wait_idle();
    assert!(app.element("thread-close").is_none());
    assert_eq!(app.focused().as_deref(), Some("thread-chip"));
    app.press("enter");
    app.wait_for("thread-close", SOON);
    // Closing from the keyboard-opened chip returns focus to the chip.
    app.click("thread-composer");
    app.press("escape");
    app.wait_idle();
    assert_eq!(app.focused().as_deref(), Some("thread-chip"));
}

/// The text the app drew, one line per entry.
fn drawn(app: &mut Driver) -> Vec<String> {
    app.text_lines().into_iter().map(|l| l.text).collect()
}

/// Jonas 2026-12-10, "threads wont open when i press threads": with no thread open the header's Threads button lists the
/// channel's threads (a Discord-like list), latest reply first. The fixture has three threads (one unread, one whose root was
/// deleted) and a fourth message that has none.
#[test]
fn the_threads_button_opens_the_list() {
    let mut app = launch("thread-list");
    assert!(
        app.element("thread-list-row-0").is_none(),
        "closed until pressed"
    );
    app.click("header-threads");
    app.wait_for("thread-list-row-2", SOON);
    let ys: Vec<f32> = (0..3)
        .map(|i| {
            app.element(&format!("thread-list-row-{i}"))
                .expect("a row")
                .y
        })
        .collect();
    assert!(ys[0] < ys[1] && ys[1] < ys[2], "fixture order: {ys:?}");
    assert!(
        app.element("thread-list-row-3").is_none(),
        "the message with no thread is not listed"
    );
    let text = drawn(&mut app);
    assert!(
        text.iter().any(|l| l.contains("I pushed")),
        "the first row shows its root: {text:?}"
    );
    assert!(
        // The note wraps over two lines.
        text.iter()
            .filter(|l| !l.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
            .contains(t("thread.rootMissing")),
        "the deleted root says so: {text:?}"
    );
    // The button is pressed while the list is open, and focus went into the list.
    assert_eq!(app.focused().as_deref(), Some("thread-list-row-0"));
    // Pressing it again closes the list and the focus is on the button.
    app.click("header-threads");
    app.wait_idle();
    assert!(app.element("thread-list-row-0").is_none());
    assert_eq!(app.focused().as_deref(), Some("header-threads"));
}

/// Up and Down move between the rows, Enter opens the thread, and Escape returns to the list with that row focused (Ruling
/// T9-b); Escape again closes the list and the focus is on the Threads button.
#[test]
fn a_row_opens_its_thread_and_escape_returns_to_the_list() {
    let mut app = launch("thread-list");
    app.click("header-threads");
    app.wait_for("thread-list-row-2", SOON);
    assert_eq!(app.focused().as_deref(), Some("thread-list-row-0"));
    app.press("down");
    assert_eq!(app.focused().as_deref(), Some("thread-list-row-1"));
    app.press("enter");
    app.wait_for("thread-close", SOON);
    app.wait_idle();
    assert!(
        app.element("thread-list-row-0").is_none(),
        "the thread replaces the list"
    );
    assert_eq!(
        app.focused().as_deref(),
        Some("thread-close"),
        "focus moved into the thread"
    );
    assert!(
        drawn(&mut app).iter().any(|l| l.contains("did the voice")),
        "row 2 is Ada's first message, whose only reply is Bjorn's"
    );
    app.press("escape");
    app.wait_for("thread-list-row-1", SOON);
    app.wait_idle();
    assert!(app.element("thread-close").is_none());
    assert_eq!(
        app.focused().as_deref(),
        Some("thread-list-row-1"),
        "back on row 2"
    );
    app.press("escape");
    app.wait_idle();
    assert!(
        app.element("thread-list-row-0").is_none(),
        "the list closed"
    );
    assert_eq!(app.focused().as_deref(), Some("header-threads"));
}

/// The Threads button is pressed while the list is open, and again not once it is closed.
#[test]
fn the_threads_button_is_pressed_while_the_list_is_open() {
    let mut app = launch("thread-list");
    let pressed = |app: &mut Driver| {
        app.a11y_tree()
            .nodes
            .iter()
            .find(|n| n.role == "Button" && n.label.as_deref() == Some("Threads"))
            .map(|n| n.toggled.clone())
            .expect("the Threads button")
    };
    let before = pressed(&mut app);
    app.click("header-threads");
    app.wait_for("thread-list-row-0", SOON);
    app.wait_idle();
    let open = pressed(&mut app);
    assert_ne!(
        open, before,
        "pressed while the list is open: {before:?} then {open:?}"
    );
    app.click("header-threads");
    app.wait_idle();
    assert_eq!(pressed(&mut app), before);
}

/// The button with a thread opened from the list closes both, and the focus is on the button.
#[test]
fn the_threads_button_closes_a_list_opened_thread_and_the_list() {
    let mut app = launch("thread-list");
    app.click("header-threads");
    app.wait_for("thread-list-row-0", SOON);
    app.press("enter");
    app.wait_for("thread-close", SOON);
    app.click("header-threads");
    app.wait_idle();
    assert!(app.element("thread-close").is_none(), "the thread closed");
    assert!(
        app.element("thread-list-row-0").is_none(),
        "and no list behind it"
    );
    assert_eq!(app.focused().as_deref(), Some("header-threads"));
}

/// A thread opened from a chip closes as before, back to its chip, with no list behind it.
#[test]
fn a_thread_opened_from_a_chip_closes_to_the_chip_not_the_list() {
    let mut app = launch("thread-list");
    app.click("header-threads");
    app.wait_for("thread-list-row-2", SOON);
    app.click("thread-chip");
    app.wait_for("thread-close", SOON);
    assert!(app.element("thread-list-row-0").is_none());
    app.click("thread-close");
    app.wait_idle();
    assert!(
        app.element("thread-list-row-0").is_none(),
        "no list behind a chip's thread"
    );
}

/// A row's accessible name says its author once, as its lead (`thread.list.item`, Ruling T9-d), then the root's excerpt and
/// the count and time: the visible meta line's author is not read a second time.
#[test]
fn a_rows_name_says_its_author_once() {
    let mut app = launch("thread-list");
    app.click("header-threads");
    app.wait_for("thread-list-row-2", SOON);
    let tree = app.a11y_tree();
    let name = tree
        .by_role("Button")
        .filter_map(|n| n.name())
        .find(|l| l.contains("I pushed"))
        .expect("the row of Mira's root")
        .to_owned();
    assert!(name.starts_with("Mira: I pushed"), "{name}");
    assert_eq!(name.matches("Mira").count(), 1, "{name}");
}

/// A channel with no threads says so.
#[test]
fn the_empty_list_says_so() {
    let mut app = launch("reply-chip");
    app.click("header-threads");
    app.wait_for("thread-list-empty", SOON);
    assert!(drawn(&mut app).iter().any(|l| l == t("thread.list.empty")));
    assert!(app.element("thread-list-row-0").is_none());
}

/// The Members button closes the list and shows the member list in its place.
#[test]
fn members_closes_the_list() {
    let mut app = launch("thread-list");
    app.click("header-threads");
    app.wait_for("thread-list-row-0", SOON);
    app.click("header-members");
    app.wait_for("members-pane", SOON);
    app.wait_idle();
    assert!(app.element("thread-list-row-0").is_none());
}

/// Task 31 (ComposerArea.tsx:292): the thread's composer runs slash commands. `/` in it opens the list over it, not over
/// the channel's composer; a picked command's chips take its field's place, and Escape out of them closes the list.
#[test]
fn a_slash_in_the_thread_composer_opens_the_list_over_it() {
    let mut app = launch("pane-open");
    app.click("thread-chip");
    app.wait_for("thread-composer", SOON);
    app.type_text("thread-composer", "/");
    let list = app.wait_for("command-picker", SOON);
    let composer = app.element("thread-composer").expect("the thread composer");
    assert!(list.y + list.height <= composer.y, "{list:?} {composer:?}");
    let channel = app.element("composer").expect("the channel composer");
    assert!(
        list.x >= channel.x + channel.width,
        "the list is in the pane, beside the channel's composer: {list:?} {channel:?}"
    );
    app.type_focused("shrug");
    app.wait_idle();
    app.press("enter");
    app.wait_for("command-chips", SOON);
    app.press("escape");
    app.wait_idle();
    assert!(app.element("command-picker").is_none(), "no list stays");
}

/// An `@` in the thread's composer opens the channel composer's mention list over it (the same probe), Escape closes it,
/// and Tab chooses a name and closes it; the channel's composer stays without one.
#[test]
fn an_at_in_the_thread_composer_opens_the_mention_list() {
    let mut app = launch("pane-open");
    app.click("thread-chip");
    app.wait_for("thread-composer", SOON);
    assert!(app.element("mention-list").is_none());
    app.type_text("thread-composer", "hej @m");
    let list = app.wait_for("mention-list", SOON);
    let composer = app.element("thread-composer").expect("the thread composer");
    assert!(list.y + list.height <= composer.y, "{list:?} {composer:?}");
    let channel = app.element("composer").expect("the channel composer");
    assert!(
        list.x >= channel.x + channel.width,
        "the list is in the pane, beside the channel's composer: {list:?} {channel:?}"
    );
    assert!(app.element("command-picker").is_none());
    app.press("escape");
    app.wait_idle();
    assert!(app.element("mention-list").is_none(), "Escape closes it");
    assert_eq!(
        app.focused().as_deref(),
        Some("thread-composer"),
        "focus stays in the field"
    );
    app.type_focused(" @m");
    app.wait_for("mention-list", SOON);
    app.press("tab");
    app.wait_idle();
    assert!(
        app.element("mention-list").is_none(),
        "Tab chooses and closes it"
    );
    assert!(
        app.text_lines().iter().any(|l| l.text.contains("@mira ")),
        "the field reads the chosen name"
    );
    assert!(
        app.element("thread-pane-box").is_some(),
        "Escape did not close the pane"
    );
}

/// Desktop polish 1, Task 7: in the thread pane too the list starts at the log's left edge (the pane's), not 16px in.
#[test]
fn the_thread_picker_covers_the_gutter() {
    let mut app = launch("pane-open");
    app.click("thread-chip");
    app.wait_for("thread-composer", SOON);
    app.type_text("thread-composer", "/");
    let list = app.wait_for("command-picker", SOON);
    let pane = app.element("thread-pane-box").expect("the thread pane");
    assert!(list.x <= pane.x, "{list:?} starts inside the pane {pane:?}");
}

mod support;
use support::world;

/// Task 31 (builtin.ts `targetThread`): in the thread's composer `/shrug hi` posts into the thread, and `/pin` of one of
/// its replies refuses, as a private row in the pane.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn a_thread_command_posts_into_the_thread() {
    use dilla_client::state::CommunityId;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t31-thread", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let mut ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", "t31"));
    let bea = rt.block_on(world::sign_up(&host, &invite, "bea", "Bea", "t31"));
    let community = CommunityId(world::community(&host, &ada, "Midgard", &[&bea]));
    world::clear_session(&ada);
    world::clear_session(&bea);
    let member = rt.block_on(world::start(&bea));
    let state = rt.block_on(world::wait_for(
        &member,
        Duration::from_secs(30),
        "bea's channel list",
        |s| s.channel_named(community, "general").is_some(),
    ));
    let general = state.channel_named(community, "general").unwrap().id;
    rt.block_on(member.open_channel(general)).unwrap().unwrap();
    let dir = std::env::temp_dir().join(format!("t31-thread-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = Driver::launch(&dir);
    app.wait_for("onboarding-signin", Duration::from_secs(30));
    app.click("onboarding-signin");
    app.wait_for("signin-server", Duration::from_secs(30));
    app.type_text("signin-server", &host.public);
    app.press("tab");
    app.type_focused(&ada.username);
    app.press("tab");
    app.type_focused(world::PASSWORD);
    app.press("enter");
    app.wait_for("signin-code", Duration::from_secs(30));
    let code = ada.next_code(&host);
    app.type_text("signin-code", &code);
    app.click("signin-verify");
    app.wait_for("signin-key", Duration::from_secs(30));
    app.type_text("signin-key", &ada.recovery_key);
    app.click("signin-add");
    app.wait_for("signin-open", Duration::from_secs(60));
    app.click("signin-open");
    app.wait_for("channel-general", Duration::from_secs(60));
    app.click("channel-general");
    app.wait_for("composer", Duration::from_secs(30));
    // Bea posts once the app's device is in the group: a device reads nothing from before it joined.
    rt.block_on(member.send_text(general, "root".to_owned()))
        .unwrap()
        .unwrap();
    let state = rt.block_on(world::wait_for(
        &member,
        Duration::from_secs(30),
        "the root stored",
        |s| {
            s.timelines
                .get(&general)
                .is_some_and(|t| t.items.iter().any(|i| i.body == "root" && i.seq.is_some()))
        },
    ));
    let root = state.timelines[&general]
        .items
        .iter()
        .find(|i| i.body == "root")
        .and_then(|i| i.msg_id)
        .unwrap();
    let reply = rt
        .block_on(
            member
                .threads()
                .send_in_thread(general, root, "first reply".to_owned()),
        )
        .unwrap()
        .expect("queued");

    app.wait_for("thread-chip", Duration::from_secs(60));
    app.click("thread-chip");
    app.wait_for("thread-composer", SOON);

    // Bea reads the thread, so its replies are in her state.
    drop(member.threads().open(general, root));
    app.type_text("thread-composer", "/shrug hi");
    app.wait_idle();
    app.press("enter");
    rt.block_on(world::wait_for(
        &member,
        Duration::from_secs(60),
        "the shrug in the thread",
        |s| {
            s.threads.threads.get(&root).is_some_and(|d| {
                d.replies
                    .iter()
                    .any(|r| r.body.contains('¯') && r.body.ends_with("hi"))
            })
        },
    ));
    let s = member.state().borrow().clone();
    assert!(
        s.timelines[&general]
            .items
            .iter()
            .all(|i| !i.body.contains('¯')),
        "the channel timeline gains nothing"
    );
    app.type_text("thread-composer", &format!("/pin message:{}", reply.hex()));
    app.wait_idle();
    app.press("enter");
    let row = app.wait_for("bot-result-failed", Duration::from_secs(30));
    // The row is the pane's own, not the channel log's.
    let close = app.element("thread-close").expect("the pane is open");
    let pane = f32::from(dilla_desktop_ui::tokens::layout::THREAD);
    assert!(row.x >= close.x + close.width - pane, "{row:?} {close:?}");
    drop(app);
    member.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Task 8 (Jonas, 2026-12-10: "cant react to replies in a thread"): the thread pane shows a reply's reaction chip, and a
/// click on it reacts, a second click takes the reaction back (the same flow as the log's
/// `app_chip_click_toggles_the_reaction` in `reactions.rs`, on a reply).
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn a_chip_in_the_thread_pane_toggles_the_reaction() {
    use dilla_client::state::CommunityId;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t8-thread-react", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let mut ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", "t8"));
    let bea = rt.block_on(world::sign_up(&host, &invite, "bea", "Bea", "t8"));
    let community = CommunityId(world::community(&host, &ada, "Midgard", &[&bea]));
    world::clear_session(&ada);
    world::clear_session(&bea);
    let member = rt.block_on(world::start(&bea));
    let state = rt.block_on(world::wait_for(
        &member,
        Duration::from_secs(30),
        "bea's channel list",
        |s| s.channel_named(community, "general").is_some(),
    ));
    let general = state.channel_named(community, "general").unwrap().id;
    rt.block_on(member.open_channel(general)).unwrap().unwrap();
    let dir = std::env::temp_dir().join(format!("t8-thread-react-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = Driver::launch(&dir);
    app.wait_for("onboarding-signin", Duration::from_secs(30));
    app.click("onboarding-signin");
    app.wait_for("signin-server", Duration::from_secs(30));
    app.type_text("signin-server", &host.public);
    app.press("tab");
    app.type_focused(&ada.username);
    app.press("tab");
    app.type_focused(world::PASSWORD);
    app.press("enter");
    app.wait_for("signin-code", Duration::from_secs(30));
    let code = ada.next_code(&host);
    app.type_text("signin-code", &code);
    app.click("signin-verify");
    app.wait_for("signin-key", Duration::from_secs(30));
    app.type_text("signin-key", &ada.recovery_key);
    app.click("signin-add");
    app.wait_for("signin-open", Duration::from_secs(60));
    app.click("signin-open");
    app.wait_for("channel-general", Duration::from_secs(60));
    app.click("channel-general");
    app.wait_for("composer", Duration::from_secs(30));
    // Bea posts once the app's device is in the group: a device reads nothing from before it joined.
    rt.block_on(member.send_text(general, "root".to_owned()))
        .unwrap()
        .unwrap();
    let state = rt.block_on(world::wait_for(
        &member,
        Duration::from_secs(30),
        "the root stored",
        |s| {
            s.timelines
                .get(&general)
                .is_some_and(|t| t.items.iter().any(|i| i.body == "root" && i.seq.is_some()))
        },
    ));
    let root = state.timelines[&general]
        .items
        .iter()
        .find(|i| i.body == "root")
        .and_then(|i| i.msg_id)
        .unwrap();
    rt.block_on(
        member
            .threads()
            .send_in_thread(general, root, "first reply".to_owned()),
    )
    .unwrap()
    .expect("queued");
    drop(member.threads().open(general, root));
    let state = rt.block_on(world::wait_for(
        &member,
        Duration::from_secs(60),
        "the reply stored in bea's thread",
        |s| {
            s.threads
                .threads
                .get(&root)
                .is_some_and(|d| d.replies.iter().any(|r| r.seq.is_some()))
        },
    ));
    let reply = state.threads.threads[&root]
        .replies
        .iter()
        .find(|r| r.seq.is_some())
        .unwrap()
        .clone();
    // The app reads the stored reply under its sequence number (Bea's own copy still carries its outbox key).
    let key = dilla_client::state::messages::stored_key(general, reply.seq.unwrap());
    let msg = reply.msg_id;
    // Bea reacts to her own reply; the app's pane shows the chip.
    rt.block_on(member.reactions().react(general, msg.unwrap(), "👍", true))
        .unwrap()
        .expect("queued");
    app.wait_for("thread-chip", Duration::from_secs(60));
    app.click("thread-chip");
    app.wait_for("thread-composer", SOON);
    let chip = format!("thread-reaction-{key}-0");
    app.wait_for(&chip, Duration::from_secs(60));
    let seen = |want: Vec<(String, u32, bool)>| {
        let w = want.clone();
        rt.block_on(world::wait_for(
            &member,
            Duration::from_secs(30),
            &format!("bea to see {want:?}"),
            move |s| {
                s.threads
                    .threads
                    .get(&root)
                    .and_then(|d| d.replies.iter().find(|r| r.msg_id == msg))
                    .is_some_and(|i| {
                        i.reactions
                            .iter()
                            .map(|r| (r.emoji.clone(), r.count, r.mine))
                            .collect::<Vec<_>>()
                            == w
                    })
            },
        ));
    };
    app.click(&chip);
    seen(vec![("👍".to_owned(), 2, true)]);
    // The chip toggles on what the pane knows (`mine`): wait for it to show pressed, never a sleep.
    let started = std::time::Instant::now();
    loop {
        let tree = app.a11y_tree();
        if tree.by_role("Button").any(|n| {
            n.toggled.as_deref() == Some("True") && n.name().is_some_and(|l| l.contains(", 2"))
        }) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the pane never showed the chip pressed"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    app.click(&chip);
    seen(vec![("👍".to_owned(), 1, true)]);
    drop(app);
    member.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// alpha.33 Task 4: a `#channel` in a thread pane's row is a pill that opens its channel, as the log's does. The fixture
/// `threads/channel-pill`: t3 (Björn) names #release-planning-… (long enough to wrap in the pane), t4 (Mira, the newest
/// reply, so the pane's tab stop) names #random.
#[cfg(feature = "automation")]
mod pills {
    use std::sync::Arc;

    use dilla_client::state::{ChannelId, UserId};
    use dilla_client::testing::spec::derive_id;
    use dilla_desktop::app::{AppView, Launch};
    use dilla_desktop::router::Route;
    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

    fn id_of(local: &str) -> ChannelId {
        ChannelId(derive_id("channel", &format!("midgard/{local}")))
    }

    /// The fixture with its channel tokens written, and its app in a test window with the pane open.
    fn pane(
        cx: &mut TestAppContext,
    ) -> (
        Entity<AppView>,
        &mut VisualTestContext,
        dilla_desktop::fixture::Fixture,
    ) {
        let path = super::fixture("channel-pill");
        let text = std::fs::read_to_string(path)
            .expect("the fixture")
            .replace("@random@", &id_of("random").hex())
            .replace("@long@", &id_of("long").hex());
        let loaded = dilla_desktop::fixture::Fixture::parse(&text, None).expect("it loads");
        cx.update(dilla_desktop::install);
        let (app, vcx) = cx.add_window_view({
            let loaded = loaded.clone();
            move |window, cx| AppView::new(Launch::fixture(loaded), window, cx)
        });
        vcx.run_until_parked();
        vcx.update(|window, _| {
            window.activate_window();
            window.refresh();
        });
        vcx.run_until_parked();
        let chip = vcx.debug_bounds("thread-chip").expect("the chip").center();
        vcx.simulate_click(chip, Modifiers::none());
        vcx.run_until_parked();
        (app, vcx, loaded)
    }

    fn showing(app: &Entity<AppView>, vcx: &mut VisualTestContext) -> Option<ChannelId> {
        let shell = app.read_with(vcx, |a, _| a.shell()).expect("the shell");
        shell.read_with(vcx, |s, _| match s.route() {
            Route::Channel { channel, .. } => *channel,
            _ => None,
        })
    }

    fn pill(
        vcx: &mut VisualTestContext,
        row: &str,
        frag: usize,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let id: &'static str = Box::leak(format!("thread-channel-{row}-0-{frag}").into_boxed_str());
        vcx.debug_bounds(id)
    }

    /// The accessibility node that holds the focus: its role and name.
    fn focused_node(
        vcx: &mut VisualTestContext,
    ) -> Option<(gpui::accesskit::Role, Option<String>)> {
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
    fn a_clicked_channel_pill_in_a_thread_opens_the_channel(cx: &mut TestAppContext) {
        let (app, vcx, _) = pane(cx);
        assert_ne!(showing(&app, vcx), Some(id_of("random")));
        let at = pill(vcx, "t4", 0).expect("the pill is drawn").center();
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(showing(&app, vcx), Some(id_of("random")));
    }

    #[gpui::test]
    fn a_thread_channel_pill_is_one_link_stop_and_enter_opens_it(cx: &mut TestAppContext) {
        let (app, vcx, _) = pane(cx);
        let field = vcx
            .debug_bounds("thread-composer")
            .expect("composer")
            .center();
        vcx.simulate_click(field, Modifiers::none());
        vcx.run_until_parked();
        vcx.simulate_keystrokes("shift-tab");
        vcx.run_until_parked();
        let mut presses = 0;
        while !matches!(focused_node(vcx), Some((gpui::accesskit::Role::Link, _))) && presses < 8 {
            vcx.simulate_keystrokes("tab");
            vcx.run_until_parked();
            presses += 1;
        }
        let (role, name) = focused_node(vcx).expect("a focused element");
        assert_eq!(role, gpui::accesskit::Role::Link, "Tab reaches the pill");
        assert_eq!(name.as_deref(), Some("channel random"));
        assert_ne!(showing(&app, vcx), Some(id_of("random")));
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert_eq!(showing(&app, vcx), Some(id_of("random")));
    }

    #[gpui::test]
    fn a_wrapped_thread_channel_pill_is_clickable_on_both_lines(cx: &mut TestAppContext) {
        let (app, vcx, _) = pane(cx);
        assert!(pill(vcx, "t3", 0).is_some(), "the first line");
        let second = pill(vcx, "t3", 1)
            .expect("the name wraps: a second line")
            .center();
        vcx.simulate_click(second, Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(showing(&app, vcx), Some(id_of("long")));
    }

    #[gpui::test]
    fn a_thread_pill_hidden_since_drawn_opens_nothing(cx: &mut TestAppContext) {
        let (app, vcx, loaded) = pane(cx);
        let at = pill(vcx, "t4", 0).expect("the pill is drawn").center();
        // The reader loses the view after the draw (no longer the owner, no access rows: no known bits).
        let mut revoked = loaded.state.clone();
        revoked.communities[0].owner = UserId([0xee; 16]);
        revoked.roles.access.clear();
        let shell = app.read_with(vcx, |a, _| a.shell()).expect("the shell");
        shell.update(vcx, |s, cx| s.set_state(Arc::new(revoked), cx));
        vcx.run_until_parked();
        // The shell may settle on another channel it can show; what matters is that the pill opens nothing more.
        let shown = showing(&app, vcx);
        assert_ne!(shown, Some(id_of("random")));
        // The pill as it was drawn: its callback is the shell's, which checks again.
        let open = vcx.update(|window, cx| {
            dilla_desktop::screens::messages::ui::handle(window, cx)
                .and_then(|ui| ui.read(cx).open_channel.clone())
        });
        vcx.update(|_, cx| (open.expect("the shell's callback"))(id_of("random"), cx));
        vcx.run_until_parked();
        assert_eq!(showing(&app, vcx), shown, "the callback opened nothing");
        // The stale click lands where the pill was drawn, but the redraw left nothing there, so it asserts nothing
        // new: the direct callback call above is this test's guard.
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(showing(&app, vcx), shown, "nothing opened");
    }
}

/// Fix round 1 (I2): a spoiler in a thread reply is the word "spoiler" in a pill until it is clicked (or Enter or Space on
/// its stop); its text is never in what the row draws or speaks while hidden; a copy keeps the `||` markers. The fixture
/// `threads/spoiler`: t1 (Björn) holds `||the secret||`.
#[cfg(feature = "automation")]
mod spoilers {
    use dilla_desktop::app::{AppView, Launch};
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    fn pane(cx: &mut TestAppContext) -> &mut VisualTestContext {
        let loaded = dilla_desktop::fixture::Fixture::load(&super::fixture("spoiler"), None)
            .expect("it loads");
        cx.update(dilla_desktop::install);
        let (_app, vcx) =
            cx.add_window_view(move |window, cx| AppView::new(Launch::fixture(loaded), window, cx));
        vcx.run_until_parked();
        vcx.update(|window, _| {
            window.activate_window();
            window.refresh();
        });
        vcx.run_until_parked();
        let chip = vcx.debug_bounds("thread-chip").expect("the chip").center();
        vcx.simulate_click(chip, Modifiers::none());
        vcx.run_until_parked();
        vcx
    }

    /// Whether any accessibility node's label holds `needle`.
    fn spoken(vcx: &mut VisualTestContext, needle: &str) -> bool {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let tree = window
                .a11y_tree_update()
                .expect("a frame with accessibility on");
            tree.nodes
                .iter()
                .any(|(_, n)| n.label().is_some_and(|l| l.contains(needle)))
        })
    }

    #[gpui::test]
    fn a_thread_replys_spoiler_is_hidden_then_reveals_on_click(cx: &mut TestAppContext) {
        let vcx = pane(cx);
        let pill = vcx
            .debug_bounds("thread-spoiler-t2-0-0")
            .expect("a hidden spoiler is a pill");
        assert!(
            spoken(vcx, "keep spoiler safe"),
            "the row reads the word, not the text"
        );
        assert!(!spoken(vcx, "secret"));
        vcx.simulate_click(pill.center(), Modifiers::none());
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("thread-spoiler-t2-0-0").is_none(),
            "the click revealed it"
        );
        assert!(spoken(vcx, "keep the secret safe"), "without its markers");
    }

    #[gpui::test]
    fn a_thread_spoiler_reveals_from_its_stop_with_enter(cx: &mut TestAppContext) {
        let vcx = pane(cx);
        let field = vcx
            .debug_bounds("thread-composer")
            .expect("composer")
            .center();
        vcx.simulate_click(field, Modifiers::none());
        vcx.run_until_parked();
        vcx.simulate_keystrokes("shift-tab");
        vcx.run_until_parked();
        let mut presses = 0;
        while !spoken_focus(vcx) && presses < 8 {
            vcx.simulate_keystrokes("tab");
            vcx.run_until_parked();
            presses += 1;
        }
        assert!(spoken_focus(vcx), "Tab reaches the spoiler");
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(spoken(vcx, "keep the secret safe"));
    }

    /// The focused accessibility node is the spoiler button.
    fn spoken_focus(vcx: &mut VisualTestContext) -> bool {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let tree = window.a11y_tree_update().expect("a frame");
            let focus = tree.focus;
            tree.nodes.iter().any(|(id, n)| {
                *id == focus
                    && n.label()
                        .is_some_and(|l| l == "spoiler, hidden, press Enter to reveal")
            })
        })
    }

    #[gpui::test]
    fn copying_a_thread_row_keeps_the_markers(cx: &mut TestAppContext) {
        let vcx = pane(cx);
        let at = vcx.debug_bounds("thread-row-t1").expect("t2").center();
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
        for (keys, up) in [
            ("down", false),
            ("shift-f10", false),
            ("enter", false),
            ("enter", true),
        ] {
            let keystroke = gpui::Keystroke::parse(keys).expect("a valid key");
            if up {
                vcx.simulate_event(gpui::KeyUpEvent { keystroke });
            } else {
                vcx.simulate_event(gpui::KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                });
            }
            vcx.run_until_parked();
        }
        let clip = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        // Hidden until revealed (Jonas, 2026-12-17): a spoiler the pane has not revealed copies as the word, in its markers.
        assert_eq!(clip.as_deref(), Some("keep ||spoiler|| safe"));
    }
}
