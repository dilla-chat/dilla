//! Task 8's parity, behaviour and keyboard tests for the shell area (standard procedure S4-S6).
//!
//! The parity tests compare each shell fixture with the web client's frame of it. The behaviour tests drive the automation
//! build on the same fixtures (a signed-in device's state, no network): the layout, the splitters and the channel list are
//! the app's own and need no server. What needs a client's preferences (the width a splitter keeps across a reload, the
//! folds and mutes) is tested in the shell's own unit tests (`screens/shell.rs`), and the window shapes in
//! `screens/shell/window.rs`. Run with `cargo test -p dilla-desktop --features automation --test shell`.

#![cfg(feature = "automation")]

mod support;

use std::path::{Path, PathBuf};

use support::world;

use dilla_desktop::screens::boot;
use dilla_parity::screen::assert_screen;
use dilla_parity::{Driver, Os};
use gpui::{AppContext as _, TestAppContext, VisualTestContext};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures")
        .join(format!("{name}.json"))
}

fn launch(name: &str) -> Driver {
    let path = fixture(name);
    let loaded = dilla_parity::fixture::load(&path, Os::current()).expect("the fixture loads");
    Driver::launch_fixture(&path, loaded.shot_path.as_deref(), &[])
}

/// One parity test per fixture: `parity_shell_<state>[_b]`.
macro_rules! parity {
    ($($test:ident => $name:literal $(; $why:literal)?),* $(,)?) => {$(
        #[test]
        $(#[ignore = $why])?
        #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = "references are Linux and macOS only")]
        fn $test() {
            assert_screen(&fixture($name))
                .unwrap_or_else(|e| panic!("{} differs from its web reference: {e}", $name));
        }
    )*};
}

parity! {
    parity_shell_conversation => "shell/conversation",
    parity_shell_conversation_b => "shell/conversation-b",
    parity_shell_categories => "shell/categories",
    parity_shell_categories_b => "shell/categories-b",
    parity_shell_panes_resized => "shell/panes-resized",
    parity_shell_panes_resized_b => "shell/panes-resized-b",
    parity_shell_header_tooltip => "shell/header-tooltip",
    parity_shell_header_tooltip_b => "shell/header-tooltip-b",
    // Task 34: the `offline` step: the link banner "Offline. Reconnecting…" over the log.
    parity_shell_reconnecting => "shell/reconnecting",
}

/// A GPUI-only reference (`native/row-menu`): the channel row's menu in three groups (Mark as read and Mute; the four
/// notify modes; Pinned messages, Edit channel for the owner and Copy link). Mark as read and Copy link are the desktop's
/// own (Decision D6, Jonas 2026-11-19), so the web's frame of `shell/row-menu` cannot be its reference.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_shell_row_menu() {
    dilla_parity::screen::assert_native_screen(&fixture("shell/row-menu"), "row-menu", |app| {
        // The row takes the focus, then the keyboard asks for its menu where the pointer is.
        app.click("channel-general");
        app.press("shift-f10");
    })
    .unwrap_or_else(|e| panic!("shell/row-menu differs from its golden shot: {e}"));
}

/// Jonas 2026-12-05: a private channel (`@everyone` denied viewing it) carries a 12px lock after its name in the channel list,
/// named "private" for a screen reader, with no settings opened; a public channel carries none, and the header none. A
/// GPUI-only reference (`native/shell-private-channel`): no web client draws it.
#[test]
fn a_private_channel_carries_a_lock_in_the_list_and_a_public_one_none() {
    let mut app = launch("shell/private-channel");
    app.wait_idle();
    let tree = app.a11y_tree();
    let locks: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| n.role == "Image" && n.label.as_deref() == Some("private"))
        .collect();
    assert_eq!(locks.len(), 1, "one lock, on the one private channel");
    let row = rect(&mut app, "channel-vault");
    let [x, y, w, h] = locks[0].bounds.expect("the lock's bounds");
    assert_eq!((w.round(), h.round()), (12.0, 12.0), "a 12px lock");
    assert!(
        y >= f64::from(row.y) && y + h <= f64::from(row.y + row.height) && x > f64::from(row.x),
        "the lock is inside the private row, after its glyph, and so not on the public row above"
    );
}

/// A channel whose privacy is not known looks neither private nor public, in its row and in the header, and both say so.
#[test]
fn a_channel_of_unknown_privacy_has_no_lock_and_says_so() {
    let mut app = launch("shell/privacy-unknown");
    app.wait_idle();
    let tree = app.a11y_tree();
    let named = |role: &str, label: &str| {
        let all = tree.nodes.iter().filter(|n| n.role == role);
        all.filter(|n| n.label.as_deref() == Some(label)).count()
    };
    assert_eq!(named("Image", "private"), 1, "only #officers has a lock");
    assert_eq!(named("Link", "loot, not confirmed yet whether private"), 1);
    assert_eq!(named("Link", "general"), 1);
    let header = "not confirmed yet whether this channel is private";
    assert_eq!(named("Paragraph", header), 1);
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_shell_not_confirmed() {
    dilla_parity::screen::assert_native_screen(
        &fixture("shell/not-confirmed"),
        "shell-not-confirmed",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("shell/not-confirmed differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_shell_privacy_unknown() {
    dilla_parity::screen::assert_native_screen(
        &fixture("shell/privacy-unknown"),
        "shell-privacy-unknown",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("shell/privacy-unknown differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_shell_changed_sign_in() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/shell/sign-in-changed.json");
    dilla_parity::screen::assert_native_screen(&fixture, "shell-sign-in-changed", |app| {
        app.wait_for("banner-sign-in-change", std::time::Duration::from_secs(60));
    })
    .unwrap_or_else(|e| panic!("shell/sign-in-changed differs from its golden shot: {e}"));
}

/// The banner one of three, the weightiest.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_shell_changed_sign_in_several() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/shell/sign-in-changed-several.json");
    dilla_parity::screen::assert_native_screen(&fixture, "shell-sign-in-changed-several", |app| {
        app.wait_for("banner-sign-in-change", std::time::Duration::from_secs(60));
    })
    .unwrap_or_else(|e| panic!("shell/sign-in-changed-several differs from its golden shot: {e}"));
}

/// The banner for somebody who has two instances.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_shell_changed_sign_in_instance() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/shell/sign-in-changed-instance.json");
    dilla_parity::screen::assert_native_screen(&fixture, "shell-sign-in-changed-instance", |app| {
        app.wait_for("banner-sign-in-change", std::time::Duration::from_secs(60));
    })
    .unwrap_or_else(|e| panic!("shell/sign-in-changed-instance differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_shell_private_channel() {
    dilla_parity::screen::assert_native_screen(
        &fixture("shell/private-channel"),
        "shell-private-channel",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("shell/private-channel differs from its golden shot: {e}"));
}

/// Wire 9, GPUI-only references (`native/shell-rail-icons`, `native/server-header-icon`): the rail with one server's icon
/// picked (Midgard Crew, selected), another's icon not picked (Asgard Guild) and a third with none (Vanaheim, initials); and
/// the server header showing the opened server's icon. The pictures are generated patterns the fixture names.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_shell_rail_icons() {
    dilla_parity::screen::assert_native_screen(
        &fixture("shell/rail-icons"),
        "shell-rail-icons",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("shell/rail-icons differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_header_icon() {
    dilla_parity::screen::assert_native_screen(
        &fixture("shell/header-icon"),
        "server-header-icon",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("shell/header-icon differs from its golden shot: {e}"));
}

/// A GPUI-only reference (`native/shell-removed`, the docs' removal banner): Mira, removed from Midgard Crew, sees "You
/// are no longer in Midgard Crew." with dismiss over her other server, Bridge Watch. The notice is the fixture loader's
/// (`fixture/diagnostics.rs`), since the parity world has no removal to shoot.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_shell_removed() {
    dilla_parity::screen::assert_native_screen(&fixture("shell/removed"), "shell-removed", |_| {})
        .unwrap_or_else(|e| panic!("shell/removed differs from its golden shot: {e}"));
}

/// GPUI-only references (`native/activity-inbox`, `native/activity-empty`): the mentions inbox the rail's `@` tile opens
/// (the web client has no such screen). Ada has three mentions across a server and a DM, two of them unread, so the tile
/// carries a count of two; with none, the inbox says so.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_activity_inbox() {
    dilla_parity::screen::assert_native_screen(
        &fixture("activity/inbox"),
        "activity-inbox",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("activity/inbox differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_activity_empty() {
    dilla_parity::screen::assert_native_screen(
        &fixture("activity/empty"),
        "activity-empty",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("activity/empty differs from its golden shot: {e}"));
}

/// What a row of the inbox says: a reply, a message for everyone, and files with no text beside a name.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_activity_reasons() {
    dilla_parity::screen::assert_native_screen(
        &fixture("activity/reasons"),
        "activity-reasons",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("activity/reasons differs from its golden shot: {e}"));
}

/// A GPUI-only reference (`native/create-rail-menu`, the docs' create step): the rail's dashed + opens the add-a-server
/// dialog over the shell, the rail's create action as the desktop has it.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_create_rail_menu() {
    dilla_parity::screen::assert_native_screen(
        &fixture("shell/create-rail-menu"),
        "create-rail-menu",
        |app| {
            // The + has a focus probe and no bounds probe: Tab reaches the rail (one roving stop), Down walks it to the +,
            // and Enter opens it as a click does.
            for _ in 0..40 {
                if app.focused().is_some_and(|f| f.starts_with("rail-")) {
                    break;
                }
                app.press("tab");
            }
            for _ in 0..5 {
                if app.focused().as_deref() == Some("rail-add") {
                    break;
                }
                app.press("down");
            }
            assert_eq!(
                app.focused().as_deref(),
                Some("rail-add"),
                "Tab reaches the +"
            );
            app.press("enter");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("shell/create-rail-menu differs from its golden shot: {e}"));
}

/// The row menu opened from the keyboard sits under its row, 8px in from the row's left (the web's anchor), wherever the
/// pointer is; a right-click opens it at the pointer. The menu's first item is inset by its 1px edge and 4px padding.
#[gpui::test]
fn a_row_menu_opened_by_the_keyboard_sits_under_its_row(cx: &mut TestAppContext) {
    use dilla_desktop::app::{AppView, Launch};
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture("shell/row-menu"), None)
        .expect("the shell fixture");
    cx.update(dilla_desktop::install);
    let (_app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    let row = vcx.debug_bounds("channel-row-general").expect("the row");
    // The row takes the focus; the pointer then rests far from it.
    vcx.simulate_click(row.center(), gpui::Modifiers::none());
    vcx.simulate_mouse_move(
        gpui::point(gpui::px(900.0), gpui::px(700.0)),
        None,
        gpui::Modifiers::none(),
    );
    vcx.simulate_keystrokes("shift-f10");
    vcx.run_until_parked();
    let item = vcx.debug_bounds("menu-item-read").expect("the open menu");
    let edge = 5.0;
    let (dx, dy) = (
        f32::from(item.origin.x) - (f32::from(row.origin.x) + 8.0 + edge),
        f32::from(item.origin.y) - (f32::from(row.bottom()) + edge),
    );
    assert!(
        dx.abs() <= 1.0 && dy.abs() <= 1.0,
        "the menu sits under the row, 8px in: off by ({dx}, {dy})"
    );
}

fn rect(app: &mut Driver, id: &str) -> dilla_parity::ElementInfo {
    app.element(id)
        .unwrap_or_else(|| panic!("`{id}` is not on screen"))
}

/// The sidebar's width as the splitter's position gives it: the splitter's hit area is centred on the sidebar's edge.
fn sidebar_width(app: &mut Driver) -> f32 {
    let sidebar = rect(app, "shell-sidebar");
    sidebar.width
}

/// e2e/web/panes.spec.ts `the sidebar splitter drags and takes keys, the width survives a reload, and the aside splitter
/// exists only as a column` (the keys: Enter resets to 244, ArrowRight moves one rem, Home goes to the minimum, End to the
/// maximum; the width across a reload is `sidebar_splitter_drags_takes_keys_and_persists` in `screens/shell.rs`).
#[test]
fn sidebar_splitter_drags_takes_keys_and_persists() {
    let mut app = launch("shell/categories");
    app.wait_idle();
    assert_eq!(sidebar_width(&mut app), 244.0, "the default width");
    app.click("splitter-sidebar");
    assert_eq!(app.focused().as_deref(), Some("splitter-sidebar"));
    app.press("right");
    app.press("right");
    app.wait_idle();
    assert_eq!(
        sidebar_width(&mut app),
        276.0,
        "two ArrowRights are two rem"
    );
    app.press("home");
    app.wait_idle();
    assert_eq!(sidebar_width(&mut app), 192.0, "Home: the 12rem minimum");
    app.press("end");
    app.wait_idle();
    assert_eq!(sidebar_width(&mut app), 384.0, "End: the 24rem maximum");
    app.press("enter");
    app.wait_idle();
    assert_eq!(sidebar_width(&mut app), 244.0, "Enter resets");
    app.press("shift-right");
    app.wait_idle();
    assert_eq!(sidebar_width(&mut app), 308.0, "Shift moves four rem");
}

/// e2e/web/panes.spec.ts `aside_splitter_only_with_aside`: with no aside open there is no aside splitter, and the sidebar's
/// is there.
#[test]
fn aside_splitter_only_with_aside() {
    let mut app = launch("shell/categories");
    app.wait_idle();
    // The member list opens by default at this width (Task 14, as the web's): its column has a splitter.
    assert!(
        app.element("splitter-aside").is_some(),
        "the open member list's column has a splitter"
    );
    app.click("header-members");
    app.wait_idle();
    assert!(app.element("splitter-sidebar").is_some());
    assert!(
        app.element("splitter-aside").is_none(),
        "no aside is drawn: no splitter beside it"
    );
}

/// e2e/web/layout.spec.ts, desktop cases `layout_grammar_holds_at_1280_and_1440`: the rail is 56 wide, the sidebar 244, the
/// top bar and the channel header 44 high, the user panel 64, and the main column takes what is left, at both sizes.
#[test]
fn layout_grammar_holds_at_1280_and_1440() {
    for (name, width, height) in [
        ("shell/conversation", 1280.0, 800.0),
        ("shell/conversation-b", 1440.0, 900.0),
    ] {
        let mut app = launch(name);
        app.wait_idle();
        // The member list opens by default (Task 14); the grammar is measured without an aside, as the references are.
        app.click("header-members");
        app.wait_idle();
        let rail = rect(&mut app, "shell-rail");
        let sidebar = rect(&mut app, "shell-sidebar");
        let main = rect(&mut app, "shell-main");
        let header = rect(&mut app, "shell-header");
        let panel = rect(&mut app, "shell-user-panel");
        let bar = rect(&mut app, "shell-topbar");
        // The probes measure inside the 1px hairline under the bar and the header and over the panel.
        assert_eq!(
            (bar.height, header.height, panel.height),
            (43.0, 43.0, 63.0),
            "{name}"
        );
        assert_eq!((rail.width, sidebar.width), (56.0, 244.0), "{name}");
        assert_eq!(
            sidebar.x,
            rail.x + rail.width,
            "{name}: the sidebar follows the rail"
        );
        assert_eq!(
            main.x,
            sidebar.x + sidebar.width,
            "{name}: main follows the sidebar"
        );
        assert_eq!(
            main.x + main.width,
            width,
            "{name}: main reaches the window's edge"
        );
        assert_eq!(
            panel.y + panel.height,
            height,
            "{name}: the panel ends the window"
        );
        assert_eq!(
            rail.y,
            bar.height + 1.0,
            "{name}: the rail starts under the bar and its hairline"
        );
    }
}

/// e2e/web/afk.spec.ts test 1 `afk_channel_listed_last_for_owner_and_member`: the AFK channel is the list's last row for the
/// server's owner (Ada, in the second fixture) and for a member (Mira, in the first).
#[test]
fn afk_channel_listed_last_for_owner_and_member() {
    for name in ["shell/categories", "shell/categories-b"] {
        let mut app = launch(name);
        app.wait_idle();
        let afk = rect(&mut app, "channel-AFK");
        for other in ["channel-general", "channel-loot"] {
            let row = rect(&mut app, other);
            assert!(afk.y > row.y, "{name}: AFK is below {other}");
        }
    }
}

/// Task 28 (Settings -> Keyboard's "jump to present", MessageLog.tsx `present`): a log scrolled away from its newest
/// message shows the "viewing older messages" bar; Ctrl+End (outside a text field) jumps back and the bar goes.
#[test]
fn ctrl_end_jumps_the_log_back_to_the_present() {
    let mut app = launch("shell/conversation");
    app.wait_idle();
    assert!(
        app.element("log-present").is_none(),
        "at the present: no bar"
    );
    app.scroll("shell-main", 2000.0);
    app.wait_idle();
    assert!(
        app.element("log-present").is_some(),
        "away from the present: the bar"
    );
    // Off the composer (a text field keeps the chord): the rail takes the focus.
    app.press("tab");
    app.wait_idle();
    app.press("ctrl-end");
    app.wait_idle();
    assert!(
        app.element("log-present").is_none(),
        "Ctrl+End jumped back to the present"
    );
}

/// e2e/web/keyboard.spec.ts `messaging_flow_on_keyboard_alone_in_fixed_order` (the shell's part): Tab goes rail, then the
/// channel list, one stop each (the rail and the list rove with the arrows), and the list's arrows step its rows.
#[test]
fn keyboard_shell_focus_order() {
    let mut app = launch("shell/categories");
    app.wait_idle();
    let mut seen = Vec::new();
    for _ in 0..32 {
        app.press("tab");
        if let Some(id) = app.focused()
            && seen.last() != Some(&id)
        {
            seen.push(id);
        }
    }
    let at = |id: &str| seen.iter().position(|s| s == id);
    let rail = at("rail-server-Midgard Crew")
        .unwrap_or_else(|| panic!("the rail's stop is the selected server: {seen:?}"));
    let list = at("focus-channel-general")
        .unwrap_or_else(|| panic!("the list's stop is the selected channel: {seen:?}"));
    assert!(rail < list, "the rail comes before the list: {seen:?}");
    // The order goes on past the list through the panel's buttons, the header's and the composer's stops (focus the app
    // does not name with a probe shows as `-`); the sidebar splitter is the last stop of the tree, after the main column.
    assert!(
        seen.len() >= list + 3,
        "the tab order continues after the list: {seen:?}"
    );
    assert!(
        at("splitter-sidebar").is_some_and(|s| s > list),
        "the splitter comes after the list: {seen:?}"
    );
    // The arrows rove inside the list: Down from the stop goes to the next row, Up back.
    while app.focused().as_deref() != Some("focus-channel-general") {
        app.press("tab");
    }
    // The order of equal positions is the server's (by id): the arrows step to a neighbour, Home and End jump.
    app.press("down");
    let next = app.focused().expect("a row holds the focus");
    assert!(
        next.starts_with("focus-") && next != "focus-channel-general",
        "{next}"
    );
    app.press("end");
    assert_eq!(app.focused().as_deref(), Some("focus-channel-AFK"));
    app.press("up");
    assert_ne!(app.focused().as_deref(), Some("focus-channel-AFK"));
    app.press("home");
    let first = app.focused().expect("a row holds the focus");
    assert!(first.starts_with("focus-"), "{first}");
}

/// A category's head folds its channels (the web: `aria-expanded`), and the fold is only a view: the selected channel stays.
#[test]
fn a_category_head_folds_its_channels() {
    let mut app = launch("shell/categories");
    app.wait_idle();
    assert!(app.element("channel-harbour").is_some());
    app.click("category-boats");
    app.wait_idle();
    assert!(
        app.element("channel-harbour").is_none(),
        "folded: harbour is hidden"
    );
    assert!(app.element("channel-general").is_some());
    app.click("category-boats");
    app.wait_idle();
    assert!(app.element("channel-harbour").is_some(), "unfolded again");
}

/// e2e/web/layout.spec.ts desktop `desktop_home_title_is_not_server_name`: the window's title is the product's, whatever
/// server is shown.
#[gpui::test]
fn desktop_home_title_is_not_server_name(cx: &mut TestAppContext) {
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture("shell/categories"), None)
        .expect("the fixture loads");
    let handle = cx
        .update(|cx| {
            dilla_desktop::open_main_window_with(cx, dilla_desktop::Launch::fixture(loaded))
        })
        .expect("the main window opens");
    let mut window_cx = VisualTestContext::from_window(handle.into(), cx);
    assert_eq!(window_cx.window_title().as_deref(), Some("Dilla"));
}

fn bounds(width: f32, height: f32) -> gpui::Bounds<gpui::Pixels> {
    gpui::Bounds::new(
        gpui::point(gpui::px(0.0), gpui::px(0.0)),
        gpui::size(gpui::px(width), gpui::px(height)),
    )
}

/// The former Electron shell (tag desktop-v0.1.0-beta.5, packages/desktop/test/electron/shell.spec.ts) `startup_and_sign_in_compact_window_expands_for_workspace`: the app starts
/// in the 400x280 start window (not resizable), the sign-in takes the compact authentication shape (still 400 wide and
/// fixed), and the workspace is 1240 wide and resizable with a 900x600 minimum.
#[gpui::test]
fn startup_and_sign_in_compact_window_expands_for_workspace(cx: &mut TestAppContext) {
    use dilla_desktop::screens::shell::window::{WindowMode, window_shape};
    let start = window_shape(WindowMode::Starting, None, 1080.0);
    assert_eq!(
        (start.width, start.height, start.resizable),
        (400.0, 280.0, false)
    );
    let auth = window_shape(WindowMode::Authentication, None, 1080.0);
    assert_eq!((auth.width, auth.resizable), (400.0, false));
    assert!(auth.height >= 220.0);
    let work = window_shape(WindowMode::Workspace, None, 1080.0);
    assert_eq!(
        (work.width, work.min_width, work.min_height, work.resizable),
        (1240.0, 900.0, 600.0, true)
    );

    // The options the shipping window opens with, per mode.
    let start_options =
        dilla_desktop::window_options_for(WindowMode::Starting, bounds(400.0, 280.0));
    assert!(!start_options.is_resizable);
    let work_options =
        dilla_desktop::window_options_for(WindowMode::Workspace, bounds(1240.0, 820.0));
    assert!(work_options.is_resizable);

    // A shipping launch with no instance opens at the start size, then fits the sign-in's compact shape: 400 wide, fixed.
    let mut launch = dilla_desktop::Launch::empty();
    launch.shipping = true;
    let handle = cx
        .update(|cx| dilla_desktop::open_main_window_with(cx, launch))
        .expect("the start window opens");
    let (width, resizable) = handle
        .update(cx, |_, window, _| {
            (f32::from(window.bounds().size.width), window.is_resizable())
        })
        .expect("the window is open");
    assert_eq!(width, 400.0);
    assert!(!resizable, "the start and sign-in windows are fixed");

    // The workspace window.
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture("shell/categories"), None).unwrap();
    let handle = cx
        .update(|cx| {
            dilla_desktop::open_window_in(
                cx,
                dilla_desktop::Launch::fixture(loaded),
                WindowMode::Workspace,
            )
        })
        .expect("the workspace window opens");
    let (width, resizable) = handle
        .update(cx, |_, window, _| {
            (f32::from(window.bounds().size.width), window.is_resizable())
        })
        .expect("the window is open");
    assert!(width >= 900.0);
    assert!(resizable);
}

/// A parent that caches its child view, as the app does for the screen: a notify of only the parent redraws the frame
/// from the child's cached paint.
struct CachedHost {
    child: gpui::Entity<dilla_desktop::screens::shell::ShellView>,
}

impl gpui::Render for CachedHost {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::Styled as _;
        self.child
            .clone()
            .cached(gpui::StyleRefinement::default().size_full())
    }
}

/// A window-control area painted inside a cached view (the Windows title bar's drag area) survives a frame that only
/// reuses that view's paint: `reuse_paint` copies the hitboxes, not only the quads and listeners.
#[gpui::test]
fn a_cached_view_keeps_its_window_control_area_when_its_paint_is_reused(cx: &mut TestAppContext) {
    use gpui::{
        Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
        Styled as _, Window, WindowControlArea, div, point, px,
    };
    struct Bar;
    impl Render for Bar {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .window_control_area(WindowControlArea::Drag)
        }
    }
    struct Host {
        bar: Entity<Bar>,
    }
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                self.bar
                    .clone()
                    .cached(gpui::StyleRefinement::default().size(px(100.0))),
            )
        }
    }
    let (host, vcx) = cx.add_window_view(|_, cx| Host {
        bar: cx.new(|_| Bar),
    });
    vcx.run_until_parked();
    let at = point(px(50.0), px(50.0));
    assert_eq!(
        control_area_at(vcx, at),
        Some(WindowControlArea::Drag),
        "the first frame paints it"
    );
    for _ in 0..3 {
        vcx.update(|_, cx| host.update(cx, |_, cx| cx.notify()));
        vcx.run_until_parked();
        assert_eq!(
            control_area_at(vcx, at),
            Some(WindowControlArea::Drag),
            "a frame that reuses the cached view's paint keeps its drag area"
        );
    }
}

/// What the window answers the platform's window-control hit test (Windows' `WM_NCHITTEST`) with, the pointer at `at`.
fn control_area_at(
    vcx: &mut VisualTestContext,
    at: gpui::Point<gpui::Pixels>,
) -> Option<gpui::WindowControlArea> {
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    vcx.hit_test_window_control()
}

/// Jonas 2026-12-10, on Windows: the title bar did not move the window. Windows moves a window by its own hit test
/// (`HTCAPTION`, answered from the drag areas GPUI hit-tests), not by `start_window_move`. The bar's empty stretch is a
/// drag area, and every control on it (the search field, the bell, the settings and window buttons) is not, so a press
/// there stays a click. The compact windows' drag strip likewise, but for its close button.
#[gpui::test]
fn the_titlebar_is_a_drag_area_but_its_controls_are_not(cx: &mut TestAppContext) {
    use dilla_desktop::screens::shell::{Clock, ShellView};
    use gpui::{WindowControlArea, point, px};
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture("shell/categories"), None)
        .expect("the fixture loads");
    cx.update(dilla_desktop::install);
    let state = std::sync::Arc::new(loaded.state);
    // The shell sits in a caching parent, as in the app (`app.rs` caches the screen's view): a frame that notifies only the
    // parent reuses the shell's paint.
    let (host, vcx) = cx.add_window_view(move |window, cx| CachedHost {
        child: cx.new(|cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
            .with_controls(true)
        }),
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let window = vcx.update(|window, _| window.window_handle().window_id());
    let probed = |id| {
        dilla_desktop::automation::probed(window, id).unwrap_or_else(|| panic!("`{id}` is drawn"))
    };
    let (brand, field, bell, end) = (
        probed("topbar-brand-box"),
        probed("topbar-search-field"),
        probed("topbar-bell"),
        probed("topbar-end"),
    );
    let mid = brand.center().y;
    // The brand box's right end: past the name, short of the search.
    let empty = point(brand.right() - px(4.0), mid);
    assert_eq!(
        control_area_at(vcx, empty),
        Some(WindowControlArea::Drag),
        "the bar's empty stretch moves the window"
    );
    let mut controls = vec![("search", field.center()), ("bell", bell.center())];
    if !cfg!(target_os = "macos") {
        // From the right: close, maximise, minimise, settings, each 28 wide and 8 apart.
        let button = |n: f32| point(end.right() - px(14.0 + 36.0 * n), mid);
        controls.push(("maximize", button(1.0)));
        controls.push(("settings", button(3.0)));
    }
    for (name, at) in controls {
        assert_eq!(
            control_area_at(vcx, at),
            None,
            "the {name} control is hit-tested as part of the drag area"
        );
    }

    // The same, every 3 px along the bar. First as the pointer finds it (a hover change redraws the shell fresh), then
    // with only the caching parent notified after every move, so each probe reads a frame that reuses the cached shell's
    // paint (the bar's drag area used to vanish then, and Windows hit-tested the whole bar as client area).
    let width = f32::from(vcx.update(|window, _| window.viewport_size().width));
    let buttons = |n: f32| {
        (
            f32::from(end.right()) - 28.0 - 36.0 * n,
            f32::from(end.right()) - 36.0 * n,
        )
    };
    let settings = if cfg!(target_os = "macos") { 0.0 } else { 3.0 };
    let mut spans = vec![
        (f32::from(field.left()), f32::from(field.right())),
        (f32::from(bell.left()), f32::from(bell.right())),
        buttons(settings),
    ];
    if !cfg!(target_os = "macos") {
        spans.extend([buttons(0.0), buttons(1.0), buttons(2.0)]);
    }
    // The menu button at the bar's left end, where it is drawn (off macOS, and off KDE while the global menu has the
    // window's menu).
    if let Some(menu) = dilla_desktop::automation::probed(window, "window-menu") {
        spans.push((f32::from(menu.left()), f32::from(menu.right())));
    }
    let sweep = |vcx: &mut VisualTestContext, when: &str, reused: bool| {
        let mut x = 1.0;
        while x < width {
            // A point within 1.5 px of a control's edge may round either way (the gaps between buttons are 8 px).
            let near =
                |a: f32, b: f32| (x > a - 1.5 && x < a + 1.5) || (x > b - 1.5 && x < b + 1.5);
            let inside = spans.iter().any(|(a, b)| x >= *a && x <= *b);
            if !spans.iter().any(|(a, b)| near(*a, *b)) {
                let want = if inside {
                    None
                } else {
                    Some(WindowControlArea::Drag)
                };
                vcx.simulate_mouse_move(point(px(x), mid), None, gpui::Modifiers::none());
                if reused {
                    // The move's own hover redraw has already happened; notifying only the parent then draws a frame
                    // that reuses the cached shell, and that frame is the one hit-tested.
                    vcx.update(|_, cx| host.update(cx, |_, cx| cx.notify()));
                    vcx.run_until_parked();
                }
                assert_eq!(vcx.hit_test_window_control(), want, "{when}: at x = {x}");
            }
            x += 3.0;
        }
    };
    sweep(vcx, "after a full frame", false);
    sweep(vcx, "after a frame that reuses the cached shell", true);

    // The seasonal button (in the season, left of the bell) is a control too: no drag area under it.
    vcx.update(|_, cx| {
        dilla_desktop::screens::effects::set_date(Some(jiff::civil::date(2026, 12, 24)), cx)
    });
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let seasonal = probed("topbar-seasonal");
    assert_eq!(
        control_area_at(vcx, seasonal.center()),
        None,
        "the seasonal control is hit-tested as part of the drag area"
    );
    let mut x = f32::from(seasonal.left()) + 1.0;
    while x < f32::from(seasonal.right()) - 1.0 {
        vcx.simulate_mouse_move(point(px(x), mid), None, gpui::Modifiers::none());
        assert_eq!(
            vcx.hit_test_window_control(),
            None,
            "the seasonal control, at x = {x}"
        );
        x += 3.0;
    }
    vcx.update(|_, cx| dilla_desktop::screens::effects::set_date(None, cx));

    // The compact window's drag strip along the top, short of the close button in the corner (22 wide, 6 in).
    let mut launch = dilla_desktop::Launch::empty();
    launch.shipping = true;
    let handle = cx
        .update(|cx| dilla_desktop::open_main_window_with(cx, launch))
        .expect("the start window opens");
    let mut vcx = VisualTestContext::from_window(handle.into(), cx);
    vcx.run_until_parked();
    let width = vcx.update(|window, _| window.viewport_size().width);
    assert_eq!(
        control_area_at(&mut vcx, point(px(100.0), px(13.0))),
        Some(WindowControlArea::Drag),
        "the compact window's strip moves the window"
    );
    assert_eq!(
        control_area_at(&mut vcx, point(width - px(17.0), px(17.0))),
        None,
        "the compact window's close button is hit-tested as part of the drag strip"
    );
}

/// The former Electron shell (tag desktop-v0.1.0-beta.5, packages/desktop/test/electron/shell.spec.ts) `resize_cannot_shrink_below_desktop_minimum`: the workspace window carries
/// a 900x600 minimum (the platform enforces it on every resize), the compact windows are not resizable, and bounds kept
/// under the minimum are restored at it.
#[test]
fn resize_cannot_shrink_below_desktop_minimum() {
    use dilla_desktop::screens::shell::window::{
        SavedBounds, WindowMode, restore_bounds, window_shape,
    };
    let options = dilla_desktop::window_options_for(WindowMode::Workspace, bounds(1240.0, 820.0));
    let min = options
        .window_min_size
        .expect("the workspace has a minimum size");
    assert_eq!(
        (f32::from(min.width), f32::from(min.height)),
        (900.0, 600.0)
    );
    let main = dilla_desktop::main_window_options(bounds(1240.0, 820.0));
    assert_eq!(main.window_min_size, options.window_min_size);
    let compact =
        dilla_desktop::window_options_for(WindowMode::Authentication, bounds(400.0, 620.0));
    assert!(!compact.is_resizable);
    let shape = window_shape(WindowMode::Workspace, None, 1080.0);
    let saved = SavedBounds {
        x: 0.0,
        y: 0.0,
        width: 500.0,
        height: 300.0,
    };
    let (w, h, _) = restore_bounds(Some(saved), shape, &[]);
    assert_eq!((w, h), (900.0, 600.0));
}

// ---- Package 10d: the revoked device's and the lost store's boot ----

/// Runs the window until `done` holds (the client's start runs on its own thread, the wipe in the background).
fn until_screen(
    vcx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done(vcx) {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(20));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    vcx.run_until_parked();
}

/// The window on `root`'s first instance, started as the shipping app starts it (resume), with `kc`.
fn boot_window<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
    kc: std::sync::Arc<dilla_client::keychain::MemoryKeychain>,
) -> (
    gpui::Entity<dilla_desktop::app::AppView>,
    &'a mut VisualTestContext,
) {
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root.to_path_buf()), kc);
    launch.shipping = false;
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    (app, vcx)
}

/// After the confirmed reset: the instance is forgotten here (its list entry, data dir and key gone) and the window
/// is on the sign-in, where it is added again.
fn reset_and_expect_forgotten(
    app: &gpui::Entity<dilla_desktop::app::AppView>,
    vcx: &mut VisualTestContext,
    root: &Path,
    cfg: &dilla_client::seams::InstanceConfig,
) {
    app.update_in(vcx, |a, window, cx| a.confirm_boot_reset(window, cx));
    until_screen(vcx, "the sign-in after the reset", |vcx| {
        app.read_with(vcx, |a, _| a.shows_sign_in())
    });
    let listed = dilla_client::instances::Instances::load(root).unwrap();
    assert!(listed.get(cfg.id).is_none(), "the instance is forgotten");
    assert!(!cfg.data_dir.exists(), "its data is wiped");
}

/// e2e/web/z/reload.spec.ts "a profile whose device key wrapper is gone says so and can start over after a
/// confirmation": the store's key is gone from the keychain (a reset keychain), so the start says the data can no longer
/// be opened (`boot.storeLost.*`) instead of failing, and Reset this browser, after its confirmation, wipes the data the
/// key opened and leaves the window on the sign-in. Nothing is wiped before the confirmation.
#[gpui::test]
fn lost_key_boot_offers_reset(cx: &mut TestAppContext) {
    use dilla_client::seams::Keychain as _;
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("p10d-store-lost-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let cfg = dilla_client::instances::Instances::load(&root)
        .unwrap()
        .add(url::Url::parse("https://chat.example.org").unwrap())
        .unwrap();
    let kc = std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new());
    drop(dilla_client::store::open_store(&cfg, kc.as_ref()).unwrap());
    let account = dilla_client::store::store_keychain_account(&cfg).unwrap();
    kc.delete(&account).unwrap();

    let (app, vcx) = boot_window(cx, &root, kc);
    until_screen(vcx, "the failure splash", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "fatal")
    });
    assert_eq!(
        app.read_with(vcx, |a, _| a.failure_boot()),
        Some(dilla_desktop::screens::boot::Boot::StoreLost)
    );
    assert!(
        cfg.data_dir.exists(),
        "nothing is wiped before the confirmation"
    );
    reset_and_expect_forgotten(&app, vcx, &root, &cfg);
    let _ = std::fs::remove_dir_all(&root);
}

/// The keychain refuses to delete the key at a reset: nothing is wiped, the splash is back and says so, and its button
/// works once the keychain does.
#[gpui::test]
fn a_reset_that_the_keychain_refuses_is_said(cx: &mut TestAppContext) {
    use dilla_client::seams::Keychain as _;
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("a52-reset-refused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let cfg = dilla_client::instances::Instances::load(&root)
        .unwrap()
        .add(url::Url::parse("https://chat.example.org").unwrap())
        .unwrap();
    let kc = std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new());
    drop(dilla_client::store::open_store(&cfg, kc.as_ref()).unwrap());
    let account = dilla_client::store::store_keychain_account(&cfg).unwrap();
    kc.delete(&account).unwrap();
    kc.refuse_deletes(true);

    let (app, vcx) = boot_window(cx, &root, kc.clone());
    until_screen(vcx, "the failure splash", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "fatal")
    });
    assert_eq!(
        app.read_with(vcx, |a, _| a.boot_note().map(str::to_owned)),
        None
    );
    app.update_in(vcx, |a, window, cx| a.confirm_boot_reset(window, cx));
    until_screen(vcx, "the splash again", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "fatal")
    });
    let (boot, note) = app.read_with(vcx, |a, _| {
        (a.failure_boot(), a.boot_note().map(str::to_owned))
    });
    assert_eq!(boot, Some(dilla_desktop::screens::boot::Boot::StoreLost));
    let kept = dilla_desktop::strings::t("boot.error.keychain");
    assert_eq!(note.as_deref(), Some(kept));
    assert!(cfg.data_dir.exists());
    kc.refuse_deletes(false);
    reset_and_expect_forgotten(&app, vcx, &root, &cfg);
    let _ = std::fs::remove_dir_all(&root);
}

/// e2e/web/required-factor.spec.ts "the forced screen's Forget this browser clears this browser and leaves the account's
/// device list" (the boot half, Boot.tsx `revoked`): Ada removes her first device from a second one; the first device's
/// next start is refused, so it explains that the account no longer accepts it (`boot.revoked.*`) instead of failing,
/// and Forget this browser, after its confirmation, wipes it here and leaves the window on the sign-in.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn revoked_device_boot_explains_and_resets(cx: &mut TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let tag = "p10d-revoked";
    let host = world::start_host(tag, "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let mut ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", tag));
    world::community(&host, &ada, "Revoked", &[]);
    world::clear_session(&ada);
    let first = dilla_client::state::DeviceId(ada.device_id);
    let second = rt.block_on(world::second_device(&host, &mut ada, tag));
    rt.block_on(async {
        second
            .devices()
            .revoke(
                first,
                Some(zeroize::Zeroizing::new(ada.recovery_key.clone())),
            )
            .await
            .expect("the client answers")
            .expect("the second device removes the first");
    });
    second.stop();
    let cfg = ada.cfg.clone();
    let root = cfg
        .data_dir
        .parent()
        .and_then(|d| d.parent())
        .unwrap()
        .to_path_buf();

    let (app, vcx) = boot_window(cx, &root, ada.kc.clone());
    until_screen(vcx, "the failure splash", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "fatal")
    });
    assert_eq!(
        app.read_with(vcx, |a, _| a.failure_boot()),
        Some(dilla_desktop::screens::boot::Boot::Revoked)
    );
    reset_and_expect_forgotten(&app, vcx, &root, &cfg);
    drop(rt);
}

/// An account with two devices on a real host: a window runs the first one, the second removes it.
struct TwoDevices {
    rt: tokio::runtime::Runtime,
    host: world::Host,
    ada: world::Person,
    community: [u8; 16],
    /// Until the drop.
    second: Option<dilla_client::Client>,
}

impl TwoDevices {
    fn new(tag: &str) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let host = world::start_host(tag, "127.0.0.1:0", None);
        let invite = host.invites.last().unwrap().clone();
        let mut ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", tag));
        let community = world::community_with(
            &host,
            &ada,
            "Two devices",
            &[],
            &[(0, "later", None), (1, "Lounge", None)],
        );
        world::clear_session(&ada);
        let second = rt.block_on(world::second_device(&host, &mut ada, tag));
        Self {
            rt,
            host,
            ada,
            community,
            second: Some(second),
        }
    }

    fn cfg(&self) -> &dilla_client::seams::InstanceConfig {
        &self.ada.cfg
    }

    /// The data root of the first device.
    fn root(&self) -> PathBuf {
        let mut up = self.cfg().data_dir.ancestors();
        up.nth(2).unwrap().to_path_buf()
    }

    fn remove_first(&self) {
        let first = dilla_client::state::DeviceId(self.ada.device_id);
        let key = zeroize::Zeroizing::new(self.ada.recovery_key.clone());
        let removed = self
            .second
            .as_ref()
            .unwrap()
            .devices()
            .revoke(first, Some(key));
        let removed =
            async { tokio::time::timeout(std::time::Duration::from_secs(60), removed).await };
        self.rt
            .block_on(removed)
            .expect("the removal ends")
            .expect("the client answers")
            .expect("the second device removes the first");
    }
}

impl Drop for TwoDevices {
    fn drop(&mut self) {
        if let Some(second) = self.second.take() {
            second.stop();
        }
    }
}

type App = gpui::Entity<dilla_desktop::app::AppView>;

/// Opens the first text channel with the caret in its composer; answers the shell.
fn write_in_general(
    app: &App,
    vcx: &mut VisualTestContext,
    client: &dilla_client::Client,
    two: &TwoDevices,
) -> gpui::Entity<dilla_desktop::screens::shell::ShellView> {
    // Let go of the state first: drawing reads it, and a second read waits behind a client that wants to write.
    let first = (client.state().borrow().channels.iter())
        .find(|c| c.is_text())
        .map(|c| c.id);
    let general = first.expect("a text channel");
    write_in(app, vcx, general, two)
}

/// The same for `channel`.
fn write_in(
    app: &App,
    vcx: &mut VisualTestContext,
    channel: dilla_client::state::ChannelId,
    two: &TwoDevices,
) -> gpui::Entity<dilla_desktop::screens::shell::ShellView> {
    let shell = app.read_with(vcx, |a, _| a.shell()).unwrap();
    shell.update(vcx, |s, cx| {
        let community = dilla_client::state::CommunityId(two.community);
        let channel = Some(channel);
        s.navigate(
            dilla_desktop::router::Route::Channel { community, channel },
            cx,
        );
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let field = shell.read(cx).composer_focus(cx);
        window.focus(&field, cx);
    });
    vcx.run_until_parked();
    shell
}

/// Waits for the shell and a client that is online; answers the client.
fn online(app: &App, vcx: &mut VisualTestContext) -> std::rc::Rc<dilla_client::Client> {
    let mut found = None;
    until_screen(vcx, "the shell, online", |vcx| {
        let shell = app.read_with(vcx, |a, _| a.shell());
        found = shell.and_then(|s| s.read_with(vcx, |s, _| s.client().cloned()));
        found.as_ref().is_some_and(|c| {
            let states = c.state();
            let s = states.borrow();
            s.connection.status == dilla_client::state::ConnectionStatus::Online
                && !s.channels.is_empty()
        })
    });
    found.unwrap()
}

fn boot_of(app: &App, vcx: &mut VisualTestContext) -> Option<dilla_desktop::screens::boot::Boot> {
    app.read_with(vcx, |a, _| a.failure_boot())
}

fn until_signed_out(app: &App, vcx: &mut VisualTestContext) {
    until_screen(vcx, "the signed-out screen", |vcx| {
        boot_of(app, vcx) == Some(dilla_desktop::screens::boot::Boot::Revoked)
    });
}

/// The person at the first device sees at once that it was removed, without a restart. Nothing is deleted before they
/// confirm it, and then everything is.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_device_removed_while_it_runs_shows_the_signed_out_screen(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-removed");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let probe = online(&app, vcx).store_probe();
    two.remove_first();
    until_signed_out(&app, vcx);
    assert!(app.read_with(vcx, |a, _| a.shell().is_none()));
    until_screen(vcx, "the old client is gone", |_| probe.is_closed());
    assert!(two.cfg().data_dir.exists(), "nothing is deleted yet");
    assert_eq!(
        app.read_with(vcx, |a, _| a.unsent().map(str::to_owned)),
        None
    );
    reset_and_expect_forgotten(&app, vcx, &two.root(), two.cfg());
}

/// The screen of an owed second factor has no other way out than its own Forget: a removal is said there as well.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_device_removed_while_it_owes_a_factor_shows_the_signed_out_screen(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-factor");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let client = online(&app, vcx);
    let probe = client.store_probe();
    client.owe_factor_for_test();
    until_screen(vcx, "the factor screen", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name()) == "factor"
    });
    two.remove_first();
    // Nothing tells a device with no gateway; the next thing that the screen asks does.
    client.factor_completed();
    drop(client);
    until_signed_out(&app, vcx);
    until_screen(vcx, "the old client is gone", |_| probe.is_closed());
    assert!(two.cfg().data_dir.exists(), "nothing is deleted yet");
}

/// A sign-out made here whose answer was lost, and which the host turns out to have taken only later. With nothing unsent
/// the store goes, as the person asked. What they went on writing meanwhile is not deleted without a word.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_sign_out_done_late_keeps_what_was_written_meanwhile(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-late");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let client = online(&app, vcx);
    let probe = client.store_probe();
    client.sign_out_unanswered_for_test();
    let shell = write_in_general(&app, vcx, &client, &two);
    vcx.simulate_input("written meanwhile");
    drop((shell, client));
    two.remove_first();
    until_signed_out(&app, vcx);
    until_screen(vcx, "the old client is gone", |_| probe.is_closed());
    assert!(two.cfg().data_dir.exists(), "nothing is deleted yet");
    assert_eq!(
        app.read_with(vcx, |a, _| a.unsent().map(str::to_owned))
            .as_deref(),
        Some("written meanwhile")
    );
    reset_and_expect_forgotten(&app, vcx, &two.root(), two.cfg());
}

/// Enter empties the field, so until the host has a message it is as unsent as a draft: it keeps the store, and the screen
/// offers it, oldest first and before what is still in the field.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_sign_out_done_late_keeps_a_message_the_host_never_got(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-late-sent");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let client = online(&app, vcx);
    client.sign_out_unanswered_for_test();
    let shell = write_in_general(&app, vcx, &client, &two);
    // Without a connection a send waits for its channel to open, so the outbox does not hold it yet.
    client.disconnect();
    for text in ["sent first", "sent second"] {
        vcx.simulate_input(text);
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert_eq!(shell.read_with(vcx, |s, cx| s.composer_value(cx)), "");
    }
    vcx.simulate_input("still writing");
    two.remove_first();
    client.reconnect();
    drop((shell, client));
    until_signed_out(&app, vcx);
    assert!(two.cfg().data_dir.exists(), "nothing is deleted yet");
    assert_eq!(
        app.read_with(vcx, |a, _| a.unsent().map(str::to_owned))
            .as_deref(),
        Some("sent first\n\nsent second\n\nstill writing")
    );
}

/// The texts that `client`'s log of `channel` shows, with whether each still waits.
fn log_of(
    client: &dilla_client::Client,
    channel: dilla_client::state::ChannelId,
) -> Vec<(String, bool)> {
    let state = client.state().borrow().clone();
    let waits = |i: &dilla_client::state::TimelineItem| {
        i.state == dilla_client::state::TimelineItemState::Pending
    };
    let rows = state.log_items(channel).filter(|i| !i.body.is_empty());
    rows.map(|i| (i.body.clone(), waits(i))).collect()
}

/// The channel that nothing has opened, once the client has no connection: a message to it waits for the opening. The
/// window opens the first of the two as it starts, and which one is first is not fixed: that is waited for.
fn unopened(
    client: &dilla_client::Client,
    vcx: &mut VisualTestContext,
) -> dilla_client::state::ChannelId {
    let mut closed = Vec::new();
    until_screen(vcx, "the shown channel is open", |_| {
        let state = client.state().borrow().clone();
        let texts = state.channels.iter().filter(|c| c.is_text());
        let ids = texts.map(|c| c.id);
        closed = ids.filter(|c| !state.timelines.contains_key(c)).collect();
        closed.len() == 1
    });
    client.disconnect();
    closed[0]
}

/// Whether quitting asks first.
fn guard_asks(
    client: &std::rc::Rc<dilla_client::Client>,
    two: &TwoDevices,
    vcx: &mut VisualTestContext,
) -> bool {
    let id = two.cfg().id;
    client.drafts().flush();
    vcx.update(|_, cx| dilla_desktop::native::quit::client_guard(id, client, cx).unsaved_draft)
}

fn press_enter(vcx: &mut VisualTestContext, text: &str) {
    vcx.simulate_input(text);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
}

/// Without a connection a message is in the log at once, as one that waits, and quitting asks first. It goes once when the
/// connection is back, whatever the person did meanwhile.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_message_without_a_connection_waits_in_sight_and_goes_once(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-waits");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let client = online(&app, vcx);
    let later = unopened(&client, vcx);
    let shell = write_in(&app, vcx, later, &two);
    assert!(!guard_asks(&client, &two, vcx), "nothing is unsent yet");
    press_enter(vcx, "only once");
    until_screen(vcx, "the message waits in the log", |_| {
        log_of(&client, later) == [("only once".to_owned(), true)]
    });
    assert!(guard_asks(&client, &two, vcx));
    until_screen(vcx, "the row is drawn", |vcx| {
        vcx.update(|window, _| {
            window.activate_a11y_for_test();
            window.refresh();
        });
        vcx.run_until_parked();
        let tree = vcx.update(|window, _| window.a11y_tree_update());
        let labels = tree.iter().flat_map(|t| &t.nodes);
        let mut labels = labels.filter_map(|(_, n)| n.label());
        labels.any(|l| l.contains("only once"))
    });

    press_enter(vcx, "");
    shell.update(vcx, |s, cx| {
        s.navigate(dilla_desktop::router::Route::Activity, cx)
    });
    vcx.run_until_parked();
    write_in(&app, vcx, later, &two);
    assert_eq!(shell.read_with(vcx, |s, cx| s.composer_value(cx)), "");
    press_enter(vcx, "");

    client.reconnect();
    until_screen(vcx, "the message is stored", |_| {
        log_of(&client, later) == [("only once".to_owned(), false)]
    });
    assert!(client.state().borrow().messages.sending.is_empty());
    assert!(!guard_asks(&client, &two, vcx));
    assert_eq!(boot::unsent_text(client.drafts().all(), &[]), None);
}

/// The app quits while messages wait: the next start has them as the channel's draft, in their order and before what stood in
/// the field, and sends nothing by itself.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_message_that_waits_when_the_app_quits_is_a_draft_again(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-quits");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let client = online(&app, vcx);
    let probe = client.store_probe();
    let later = unopened(&client, vcx);
    let shell = write_in(&app, vcx, later, &two);
    press_enter(vcx, "sent first");
    press_enter(vcx, "sent second");
    vcx.simulate_input("still writing");
    shell.update(vcx, |s, cx| s.flush_draft(cx));
    // The process ends: its windows and its client go, whatever was under way.
    client.halt();
    let id = two.cfg().id;
    vcx.update(|window, cx| {
        dilla_desktop::release::release_client(&client, cx);
        dilla_desktop::windows::drop_client(cx, id);
        window.remove_window();
    });
    drop((shell, client, app));
    until_screen(vcx, "the client is gone", |_| probe.is_closed());

    let (cfg, kc) = (two.cfg().clone(), two.ada.kc.clone());
    let next = std::thread::spawn(move || dilla_client::Client::start(cfg, kc));
    let next = next.join().unwrap().expect("the next start");
    assert_eq!(
        next.drafts().channel(later),
        "sent first\n\nsent second\n\nstill writing"
    );
    let opened = next.open_channel(later);
    let opened = async { tokio::time::timeout(std::time::Duration::from_secs(60), opened).await };
    let opened = two.rt.block_on(opened).expect("in time").unwrap();
    opened.expect("opened");
    assert_eq!(log_of(&next, later), [], "nothing is sent by itself");
    next.stop();
}

/// The files under `dir` that hold `text` as it reads.
fn files_with(dir: &std::path::Path, text: &str) -> Vec<std::path::PathBuf> {
    files_with_by(dir, text, &mut |path| std::fs::read(path)).unwrap()
}

/// [`files_with`], with `read` for the files. The app may take a file away, or give it another name, between the listing
/// and the reading. Such a one is passed over, and all is looked through again until nothing was passed over; what any of
/// the walks found counts.
fn files_with_by(
    dir: &std::path::Path,
    text: &str,
    read: &mut dyn FnMut(&std::path::Path) -> std::io::Result<Vec<u8>>,
) -> std::io::Result<Vec<std::path::PathBuf>> {
    let mut found = std::collections::BTreeSet::new();
    for _ in 0..50 {
        let (mut gone, mut left) = (false, vec![dir.to_owned()]);
        while let Some(path) = left.pop() {
            let looked = if path.is_dir() {
                std::fs::read_dir(&path)
                    .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                    .map(|entries| left.extend(entries.iter().map(|e| e.path())))
            } else {
                read(&path).map(|bytes| {
                    if bytes.windows(text.len()).any(|w| w == text.as_bytes()) {
                        found.insert(path);
                    }
                })
            };
            match looked {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => gone = true,
                looked => looked?,
            }
        }
        if !gone {
            return Ok(found.into_iter().collect());
        }
    }
    Err(std::io::Error::other("files went away during every walk"))
}

/// A file that has another name by the time it is read is found under that one; any error but a file that is gone ends
/// the search.
#[test]
fn a_file_that_goes_during_the_search_hides_nothing() {
    use std::io::ErrorKind;
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("shell-files-with-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let (old, new) = (dir.join("sub/old"), dir.join("new"));
    std::fs::write(&old, "a zebra").unwrap();
    let found = files_with_by(&dir, "zebra", &mut |path| {
        if path == old {
            std::fs::rename(&old, &new)?;
        }
        std::fs::read(path)
    });
    assert_eq!(found.unwrap(), std::slice::from_ref(&new));
    for (kind, says) in [
        (ErrorKind::PermissionDenied, ErrorKind::PermissionDenied),
        (ErrorKind::NotFound, ErrorKind::Other),
    ] {
        let refused = files_with_by(&dir, "zebra", &mut |_| Err(kind.into()));
        assert_eq!(refused.unwrap_err().kind(), says);
    }
    std::fs::remove_file(&new).unwrap();
    std::fs::remove_dir(dir.join("sub")).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

/// What the person writes is in no file of the app that somebody could read: not what an older app left there, not a
/// draft, a reply's draft or a message that waits, not while the app runs and not after it quit.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn nothing_written_is_readable_on_the_disk(cx: &mut TestAppContext) {
    const MARK: &str = "zebra";
    let two = TwoDevices::new("qf-readable");
    let data = two.cfg().data_dir.clone();
    let old = dilla_client::state::ChannelId([0xee; 16]);
    let older_app = format!(r#"{{"drafts.{}": "zebra of an older app"}}"#, old.hex());
    std::fs::write(data.join("prefs.json"), older_app).unwrap();
    assert_eq!(
        files_with(&two.root(), MARK).len(),
        1,
        "the search finds it"
    );

    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let client = online(&app, vcx);
    assert_eq!(client.drafts().channel(old), "zebra of an older app");
    let later = unopened(&client, vcx);
    let shell = write_in(&app, vcx, later, &two);
    press_enter(vcx, "zebra sent");
    vcx.simulate_input("zebra typed");
    shell.update(vcx, |s, cx| s.flush_draft(cx));
    let root = dilla_client::state::MessageId([0xef; 16]);
    client.threads().set_draft(root, "zebra replied");
    assert!(client.drafts().flush());
    assert_eq!(client.drafts().all().len(), 4);
    let nowhere: [std::path::PathBuf; 0] = [];
    assert_eq!(files_with(&two.root(), MARK), nowhere);

    let probe = client.store_probe();
    client.halt();
    let cfg = two.cfg().clone();
    vcx.update(|window, cx| {
        dilla_desktop::release::release_client(&client, cx);
        dilla_desktop::windows::drop_client(cx, cfg.id);
        window.remove_window();
    });
    drop((shell, client, app));
    until_screen(vcx, "the client is gone", |_| probe.is_closed());
    assert_eq!(files_with(&two.root(), MARK), nowhere);
    let kept = dilla_client::features::drafts::Drafts::stored(&cfg, two.ada.kc.as_ref());
    assert_eq!(kept.len(), 4);
}

/// A message to `channel` with the text `typed`, whose send is refused before the outbox has it: it goes to a voice
/// channel, which takes no text.
fn refuse(client: &dilla_client::Client, channel: dilla_client::state::ChannelId, typed: &str) {
    let held = client
        .messages()
        .hold(&dilla_client::features::sending::Post {
            channel,
            typed,
            body: typed,
            files: &[],
            reply: None,
        });
    let state = client.state().borrow().clone();
    let lounge = state.channels.iter().find(|c| !c.is_text()).unwrap().id;
    drop(held.run(|| client.send_text(lounge, typed.to_owned())));
}

/// A message that is refused before the outbox has it is not lost and not sent: its text is in the field again, before what
/// was typed since, and is the channel's draft.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_refused_message_is_the_persons_again(cx: &mut TestAppContext) {
    use dilla_desktop::screens::commands;
    let two = TwoDevices::new("qf-refused");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let client = online(&app, vcx);
    let later = unopened(&client, vcx);
    let shell = write_in(&app, vcx, later, &two);
    let field = |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, cx| s.composer_value(cx));
    let draft = |client: &dilla_client::Client| client.drafts().channel(later);

    vcx.simulate_input("typed since");
    refuse(&client, later, "refused");
    let whole = "refused\n\ntyped since";
    until_screen(vcx, "the text is back", |vcx| field(vcx) == whole);
    assert_eq!(draft(&client), whole);
    assert_eq!(
        boot::unsent_text(client.drafts().all(), &[]).as_deref(),
        Some(whole),
        "once"
    );

    // A command that is being filled in is not run with the text, and not lost.
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.run_until_parked();
    let picked = |vcx: &mut VisualTestContext, chips: Option<commands::chips::Chips>| {
        vcx.update(|window, cx| {
            let state = commands::picker_state_mut(window.window_handle().window_id(), cx);
            match chips {
                Some(chips) => state.chips.insert(chips).command.clone(),
                None => state
                    .chips
                    .as_ref()
                    .map_or_else(String::new, |c| c.command.clone()),
            }
        })
    };
    let mut chips = commands::chips::Chips::new("shrug".into());
    chips.values = vec!["hi".into()];
    assert_eq!(picked(vcx, Some(chips)), "shrug");
    refuse(&client, later, "refused too");
    until_screen(vcx, "the second text is back", |vcx| {
        field(vcx) == "refused too\n\n/shrug text:\"hi\""
    });
    assert_eq!(picked(vcx, None), "");

    // The whole way, and the words. The device does not know yet that the channel is gone.
    let name = client.state().borrow().channel(later).unwrap().name.clone();
    let second = two.second.as_ref().unwrap();
    let gone = second.server_admin().delete_channel(later);
    two.rt.block_on(gone.wait()).expect("deleted");
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.run_until_parked();
    press_enter(vcx, "to a channel that goes");
    client.reconnect();
    let mut said = String::new();
    until_screen(vcx, "the refusal is said", |vcx| {
        let toast = vcx.update(|window, cx| {
            let id = window.window_handle().window_id();
            dilla_desktop_ui::components::toast::current_in(id, cx)
        });
        said = toast.map(|t| t.to_string()).unwrap_or_default();
        !said.is_empty()
    });
    // Whether the device has heard by then that the channel is gone is not fixed.
    let place = format!("#{name}");
    let strings = ["shell.send.textBack", "shell.send.placeGone"];
    let ends = strings.map(|key| dilla_desktop::strings::tf(key, &[("place", &place)]));
    assert!(ends.iter().any(|end| said.ends_with(end)), "{said}");
    let sent = log_of(&client, later).iter().any(|(_, waits)| !waits);
    assert!(!sent);
}

/// The window closes and the client runs on. A refusal then reaches the next window that shows the channel.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_message_refused_without_a_window_is_in_the_field_of_the_next(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-no-window");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(two.root()), two.ada.kc.clone());
    launch.shipping = false;
    // As the app opens an instance: its client outlives the window.
    let open = |cx: &mut TestAppContext| {
        let window = cx.update(|cx| {
            dilla_desktop::windows::open_instance(cx, &launch, two.cfg().clone(), None, true)
                .expect("opened");
            let mut windows = cx.windows().into_iter();
            windows.find_map(|w| w.downcast::<dilla_desktop::app::AppView>())
        });
        let window = window.expect("a window of the instance");
        let app = window.root(cx).unwrap();
        (app, VisualTestContext::from_window(window.into(), cx))
    };
    let (app, mut vcx) = open(cx);
    let client = online(&app, &mut vcx);
    let later = unopened(&client, &mut vcx);
    drop(app);
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();
    refuse(&client, later, "refused in the tray");

    let (app, mut vcx) = open(cx);
    let vcx = &mut vcx;
    until_screen(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    // The window goes to a channel of its own choice as it starts, so it is sent there until it stays.
    until_screen(vcx, "the text is in the field", |vcx| {
        let shell = write_in(&app, vcx, later, &two);
        shell.read_with(vcx, |s, cx| s.composer_value(cx)) == "refused in the tray"
    });
    let running = vcx.update(|_, cx| dilla_desktop::windows::running_client(cx, two.cfg().id));
    let same = running.is_some_and(|c| std::rc::Rc::ptr_eq(&c, &client));
    assert!(same, "no restart brought it back");
}

/// With nothing unsent the late end of that sign-out is what the person asked for: the store goes, then the sign-in.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_sign_out_done_late_with_nothing_unsent_wipes(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-late-empty");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    online(&app, vcx).sign_out_unanswered_for_test();
    two.remove_first();
    until_screen(vcx, "the sign-in", |vcx| {
        app.read_with(vcx, |a, _| a.shows_sign_in()) && !two.cfg().data_dir.exists()
    });
}

/// Types into the instance's window, then ends the app by `quit` in the same moment: the store has the text at once, as the
/// process may be gone the next.
fn keeps_what_was_typed(
    cx: &mut TestAppContext,
    tag: &str,
    quit: impl FnOnce(&mut TestAppContext),
) {
    let two = TwoDevices::new(tag);
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(two.root()), two.ada.kc.clone());
    launch.shipping = false;
    let opened = cx.update(|cx| {
        dilla_desktop::windows::open_instance(cx, &launch, two.cfg().clone(), None, true)
    });
    opened.expect("the window opens");
    let window = window_of(cx, two.cfg().id).unwrap();
    let app = window.root(cx).unwrap();
    let vcx = &mut VisualTestContext::from_window(window.into(), cx);
    let client = online(&app, vcx);
    let later = unopened(&client, vcx);
    let shell = write_in(&app, vcx, later, &two);
    vcx.simulate_input("typed at the end");
    let field = shell.read_with(vcx, |s, cx| s.composer_value(cx));
    assert_eq!(field, "typed at the end");
    assert_eq!(client.drafts().channel(later), "", "not a draft yet");
    drop((shell, app));

    quit(cx);
    let kept = dilla_client::features::drafts::Drafts::stored(two.cfg(), two.ada.kc.as_ref());
    let kept: Vec<_> = kept.into_iter().map(|(_, text)| text).collect();
    assert_eq!(kept, ["typed at the end"]);
}

/// Without a tray the last window that closes ends the app, and no question comes before it.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn closing_the_last_window_keeps_what_was_just_typed(cx: &mut TestAppContext) {
    keeps_what_was_typed(cx, "qf-last-window", |cx| {
        // The instance's window, then that of "Your instances", which takes its place.
        for _ in 0..2 {
            let windows = cx.windows();
            assert_eq!(windows.len(), 1);
            let closed = windows[0].update(cx, |_, window, _| window.remove_window());
            closed.unwrap();
        }
        assert!(cx.update(|cx| dilla_desktop::native::NativeShell::is_quitting(cx)));
    });
}

/// The system ends the app (a logout): nobody asks and nothing else runs before it.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_quit_by_the_system_keeps_what_was_just_typed(cx: &mut TestAppContext) {
    keeps_what_was_typed(cx, "qf-system-quit", |cx| {
        cx.update(dilla_desktop::windows::on_quit);
    });
}

/// The app quits without a question, or the person went on typing after it.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_quit_without_a_question_keeps_what_was_just_typed(cx: &mut TestAppContext) {
    keeps_what_was_typed(cx, "qf-quit-now", |cx| {
        cx.update(dilla_desktop::native::NativeShell::quit_now);
    });
}

/// What was typed in the moment before the removal is not lost: the screen copies it, and offers it again after a restart.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_draft_typed_just_before_the_removal_can_be_copied(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-draft");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let client = online(&app, vcx);
    let shell = write_in_general(&app, vcx, &client, &two);
    // The window's clock stands still from the last word to the end, so the composer has not written it yet.
    vcx.simulate_input("not sent yet");
    assert_eq!(
        shell.read_with(vcx, |s, cx| s.composer_value(cx)),
        "not sent yet"
    );
    assert_eq!(client.drafts().all(), []);
    drop(shell);
    two.remove_first();
    let mut states = client.state();
    let refused = async {
        let phase = dilla_client::state::AccountPhase::Revoked;
        states
            .wait_for(|s| s.account.phase == phase)
            .await
            .map(|_| ())
    };
    let refused = async { tokio::time::timeout(std::time::Duration::from_secs(60), refused).await };
    two.rt.block_on(refused).expect("refused").unwrap();
    drop(client);
    until_signed_out(&app, vcx);
    let unsent = |app: &App, vcx: &mut VisualTestContext| {
        app.read_with(vcx, |a, _| a.unsent().map(str::to_owned))
    };
    assert_eq!(unsent(&app, vcx).as_deref(), Some("not sent yet"));
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let button = vcx.debug_bounds("boot-copy").expect("the button is drawn");
    vcx.simulate_click(button.center(), gpui::Modifiers::none());
    let copied = vcx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("not sent yet"));
    // The next start finds the same screen and the same text.
    app.update_in(vcx, |a, window, cx| a.retry_boot(window, cx));
    until_screen(vcx, "the start", |vcx| boot_of(&app, vcx).is_none());
    until_signed_out(&app, vcx);
    assert_eq!(unsent(&app, vcx).as_deref(), Some("not sent yet"));
}

/// A host that goes away and comes back is no removal: the shell stays all the while, and is online again.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_restarted_host_shows_no_signed_out_screen(cx: &mut TestAppContext) {
    let mut two = TwoDevices::new("qf-restart");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let client = online(&app, vcx);
    let ready = client.state().borrow().connection.readies;
    two.host.kill();
    until_screen(vcx, "the client is offline", |vcx| {
        assert_eq!(boot_of(&app, vcx), None);
        let status = client.state().borrow().connection.status;
        status != dilla_client::state::ConnectionStatus::Online
    });
    two.host.start_again();
    until_screen(vcx, "online again", |vcx| {
        assert_eq!(boot_of(&app, vcx), None);
        assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "shell");
        let states = client.state();
        let s = states.borrow();
        s.connection.readies > ready
            && s.connection.status == dilla_client::state::ConnectionStatus::Online
    });
}

/// The window that shows the instance `id`.
fn window_of(
    cx: &mut TestAppContext,
    id: dilla_client::seams::InstanceId,
) -> Option<gpui::WindowHandle<dilla_desktop::app::AppView>> {
    let windows = cx.windows();
    let mut views = windows.iter().filter_map(|w| w.downcast());
    views.find(|w: &gpui::WindowHandle<dilla_desktop::app::AppView>| {
        w.read_with(cx, |a, _| a.instance() == Some(id))
            .unwrap_or(false)
    })
}

/// [`until_screen`] over every window.
fn until_all(
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done(cx) {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(20));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn shows(cx: &mut TestAppContext, id: dilla_client::seams::InstanceId, screen: &str) -> bool {
    window_of(cx, id).is_some_and(|w| w.read_with(cx, |a, _| a.screen_name()).unwrap() == screen)
}

/// A removal is one account's: the window of another host goes on as it was, on the same client.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn another_hosts_window_stays(cx: &mut TestAppContext) {
    use dilla_desktop::{app::Launch, windows};
    let two = TwoDevices::new("qf-other-a");
    let other = world::start_host("qf-other-b", "127.0.0.1:0", None);
    let invite = other.invites.last().unwrap().clone();
    let root = two.root();
    let bea = two.rt.block_on(world::sign_up_at(
        &other.public,
        &other.control,
        &root,
        &invite,
        "bea",
        "Bea",
    ));
    world::community(&other, &bea, "Elsewhere", &[]);
    world::clear_session(&bea);
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    for person in [&two.ada, &bea] {
        let mut launch = Launch::live(Some(root.clone()), person.kc.clone());
        launch.shipping = false;
        cx.update(|cx| windows::open_instance(cx, &launch, person.cfg.clone(), None, true))
            .expect("the window opens");
    }
    let (ada, bea) = (two.cfg().id, bea.cfg.id);
    assert_ne!(ada, bea);
    until_all(cx, "both shells", |cx| {
        shows(cx, ada, "shell") && shows(cx, bea, "shell")
    });
    let running = |cx: &mut TestAppContext| cx.update(|cx| windows::running_client(cx, bea));
    let before = running(cx).expect("it runs");
    two.remove_first();
    until_all(cx, "the signed-out screen", |cx| shows(cx, ada, "fatal"));
    assert!(shows(cx, bea, "shell"));
    assert!(std::rc::Rc::ptr_eq(&before, &running(cx).unwrap()));
    assert!(cx.update(|cx| windows::running_client(cx, ada)).is_none());
}

/// A client whose window is closed ends as well. The window opened on it next says so, and never shows its shell.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_window_opened_on_an_ended_client_shows_the_screen(cx: &mut TestAppContext) {
    use dilla_desktop::{app::Launch, windows};
    let two = TwoDevices::new("qf-closed");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = Launch::live(Some(two.root()), two.ada.kc.clone());
    launch.shipping = false;
    let id = two.cfg().id;
    let open = |cx: &mut TestAppContext| {
        cx.update(|cx| windows::open_instance(cx, &launch, two.cfg().clone(), None, true))
            .expect("the window opens");
    };
    open(cx);
    until_all(cx, "the shell", |cx| shows(cx, id, "shell"));
    let window = window_of(cx, id).unwrap();
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let client = cx.update(|cx| windows::running_client(cx, id));
    let client = client.expect("it runs on without its window");
    two.remove_first();
    until_all(cx, "the client ends", |_| {
        client.state().borrow().account.phase == dilla_client::state::AccountPhase::Revoked
    });
    drop(client);
    open(cx);
    until_all(cx, "the signed-out screen", |cx| {
        assert!(!shows(cx, id, "shell"), "the shell of an ended client");
        shows(cx, id, "fatal")
    });
}

/// Something still holds the ended client when Forget is pressed: nothing is deleted until its store is closed.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn forget_waits_for_the_old_clients_store(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-forget");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let held = online(&app, vcx);
    two.remove_first();
    until_signed_out(&app, vcx);
    app.update_in(vcx, |a, window, cx| a.confirm_boot_reset(window, cx));
    for _ in 0..50 {
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(20));
        assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "resetting");
        assert!(two.cfg().data_dir.exists(), "the store is open");
    }
    // Longer than it waits: the screen is back, with nothing deleted, and its button works again.
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    until_signed_out(&app, vcx);
    assert!(two.cfg().data_dir.exists());
    drop(held);
    reset_and_expect_forgotten(&app, vcx, &two.root(), two.cfg());
}

/// A client that cannot go on is started again by the button, and only once the old one let go of the store.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn reload_after_a_failure_starts_a_new_client(cx: &mut TestAppContext) {
    let two = TwoDevices::new("qf-reload");
    let (app, vcx) = boot_window(cx, &two.root(), two.ada.kc.clone());
    let held = online(&app, vcx);
    held.fail_for_test();
    until_screen(vcx, "the failure screen", |vcx| {
        matches!(
            boot_of(&app, vcx),
            Some(dilla_desktop::screens::boot::Boot::Fatal { .. })
        )
    });
    app.update_in(vcx, |a, window, cx| a.retry_boot(window, cx));
    // In real time, long enough for a start that does not wait to end, well or not.
    for _ in 0..200 {
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(20));
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "starting");
    }
    let old = std::rc::Rc::downgrade(&held);
    drop(held);
    let new = online(&app, vcx);
    assert!(old.upgrade().is_none(), "one client runs");
    drop(new);
}

/// Package 10d: the revoked device's and the lost store's boot splashes (Boot.tsx), against their GPUI goldens.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_boot_revoked() {
    // A GPUI reference since the open-source pass (Jonas 2026-11-28): `native/boot-revoked`.
    dilla_parity::screen::assert_native_screen(&fixture("boot/revoked"), "boot-revoked", |_| {})
        .unwrap_or_else(|e| panic!("boot/revoked differs from its golden shot: {e}"));
}

/// The splash of a deleted account, and the confirmation of its Forget this device.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_boot_account_deleted() {
    for name in ["account-deleted", "account-deleted-forget"] {
        dilla_parity::screen::assert_native_screen_of_fixture(
            &fixture(&format!("boot/{name}")),
            &format!("boot-{name}"),
        )
        .unwrap_or_else(|e| panic!("boot/{name} differs from its golden shot: {e}"));
    }
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_boot_store_lost() {
    // A GPUI reference since the open-source pass (Jonas 2026-11-28): `native/boot-store-lost`.
    dilla_parity::screen::assert_native_screen(
        &fixture("boot/store-lost"),
        "boot-store-lost",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("boot/store-lost differs from its golden shot: {e}"));
}

/// The header's Members button shows the member list while a thread hides it: the thread closes and the list is drawn (an
/// open thread used to leave the click looking dead).
#[test]
fn members_opens_over_an_open_thread() {
    let mut app = launch("threads/selection-pane");
    app.wait_idle();
    app.click("thread-chip");
    app.wait_idle();
    assert!(
        app.element("thread-pane-box").is_some(),
        "the thread is open"
    );
    assert!(
        app.element("members-pane").is_none(),
        "the thread hides the member list"
    );
    app.click("header-members");
    app.wait_idle();
    assert!(
        app.element("members-pane").is_some(),
        "the member list is drawn"
    );
    assert!(
        app.element("thread-pane-box").is_none(),
        "the thread is closed"
    );
}

/// Jonas 2026-12-17: after a visit to Settings the member list was gone and its button dead (Settings was a shell
/// history entry the app's Close never took off).
#[test]
fn the_member_list_survives_a_visit_to_settings() {
    let mut app = launch("shell/categories");
    app.wait_idle();
    assert!(app.element("members-pane").is_some(), "open by default");
    app.press("secondary-comma");
    app.wait_idle();
    assert!(
        app.element("members-pane").is_none(),
        "settings cover the shell"
    );
    app.press("escape");
    app.wait_idle();
    assert!(
        app.element("members-pane").is_some(),
        "the member list is back with the channel"
    );
    app.click("header-members");
    app.wait_idle();
    assert!(app.element("members-pane").is_none(), "Members closes it");
    app.click("header-members");
    app.wait_idle();
    assert!(app.element("members-pane").is_some(), "and opens it again");
}

/// The member list is open by default: its button closes it, then opens it again.
#[test]
fn members_toggles_closed_and_open() {
    let mut app = launch("shell/categories");
    app.wait_idle();
    assert!(app.element("members-pane").is_some(), "open by default");
    app.click("header-members");
    app.wait_idle();
    assert!(app.element("members-pane").is_none(), "closed");
    app.click("header-members");
    app.wait_idle();
    assert!(app.element("members-pane").is_some(), "open again");
}
