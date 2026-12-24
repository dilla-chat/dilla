//! Task 10's parity, behaviour and keyboard tests for the reactions area (standard procedure S4-S6).
//!
//! - Parity (`parity_reactions_*`): each fixture of `parity/fixtures/reactions/` against the web client's reference, under the
//!   committed tolerance. Linux and macOS (the references are shot on Linux; macOS compares with them under its own tolerance).
//! - Keyboard (`keyboard_reactions_*`): the bar's arrows and Enter, the grid's arrows, Home, End, Enter and Escape, in a real
//!   (test) window; and the composer's emoji button through the automation build.
//! - Behaviour: `react_and_unreact_between_two_devices` and `own_second_device_sees_reaction` run against a real dillad in
//!   `dilla-client/tests/reactions.rs` (the client's commands and the timeline both devices show); the app test here
//!   (`app_chip_click_toggles_the_reaction`) drives the shipping window through a chip click.
//!
//! The Driver and parity tests need the automation build (`cargo build -p dilla-desktop --features automation`, which the
//! Driver runs) and GPUI's headless renderer, which Windows lacks.

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use dilla_desktop::strings::t;
use dilla_desktop_ui::components::reactions::{Chip, ReactionBar};
use dilla_parity::Driver;
use dilla_parity::fixture::Variant;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, TestAppContext, VisualTestContext, Window, div,
};

use support::world;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/reactions")
        .join(format!("{name}.json"))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn parity(name: &str) {
    let report = dilla_parity::screen::assert_screen(&fixture(name))
        .unwrap_or_else(|e| panic!("reactions/{name}: {e}"));
    eprintln!(
        "reactions/{name}: {} text lines, chrome {:.4}%",
        report.text_lines, report.chrome_pct
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn parity_reactions_bar() {
    parity("bar");
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn parity_reactions_bar_b() {
    // A GPUI reference since the open-source pass (Jonas 2026-11-28): `native/reactions-bar-b`.
    let report =
        dilla_parity::screen::assert_native_screen(&fixture("bar-b"), "reactions-bar-b", |_| {})
            .unwrap_or_else(|e| panic!("reactions/bar-b differs from its golden shot: {e}"));
    eprintln!(
        "native/reactions-bar-b: {} text lines, chrome {:.4}%",
        report.text_lines, report.chrome_pct
    );
}

/// A GPUI-only reference (`native/reactions-who-reacted`, who-reacted spec): the keyboard has focused the first chip of
/// Björn's message, which five people reacted to (the viewer among them), and its tooltip names three of them: "You, Sven
/// and 3 others reacted with 👍". The tooltip shows after the real 400 ms show delay, so the frame waits for its sentence.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "no macOS limit measured yet for the emoji screens (Linux: [linux_screens] in tolerance.toml)"
)]
fn parity_reactions_who_reacted() {
    let report = dilla_parity::screen::assert_native_screen_focused(
        &fixture("who-reacted"),
        "reactions-who-reacted",
        |app| {
            app.wait_for("reaction-m1-0", Duration::from_secs(30));
            app.rest();
            let mut tabs = 0;
            while app.focused().as_deref() != Some("reaction-m1-0") {
                assert!(tabs < 80, "Tab never reached the first chip");
                app.press("tab");
                app.wait_idle();
                tabs += 1;
            }
            // The session runs on a fake clock: the tooltip shows once the show delay has passed on it.
            app.advance(400);
            app.wait_idle();
            assert!(
                app.text_lines().iter().any(|l| l.text.contains("others")),
                "the focused chip shows its tooltip"
            );
        },
    )
    .unwrap_or_else(|e| panic!("native/reactions-who-reacted differs from its golden shot: {e}"));
    eprintln!(
        "native/reactions-who-reacted: {} text lines, chrome {:.4}%",
        report.text_lines, report.chrome_pct
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "no macOS limit measured yet for the emoji screens (Linux: [linux_screens] in tolerance.toml)"
)]
fn parity_reactions_many_wrapping() {
    parity("many-wrapping");
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "no macOS limit measured yet for the emoji screens (Linux: [linux_screens] in tolerance.toml)"
)]
fn parity_reactions_many_wrapping_b() {
    parity("many-wrapping-b");
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "no macOS limit measured yet for the emoji screens (Linux: [linux_screens] in tolerance.toml)"
)]
fn parity_reactions_emoji_grid() {
    parity("emoji-grid");
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn parity_reactions_emoji_grid_b() {
    parity("emoji-grid-b");
}

// ---- keyboard: components in a real (test) window ----

fn install(cx: &mut TestAppContext) {
    cx.update(|cx| {
        dilla_desktop::install(cx);
    });
}

/// Presses a key as a keyboard does: down, then up (GPUI turns Enter or Space down-and-up on a focused element into a click).
fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).expect("a key"),
    });
    cx.run_until_parked();
}

/// The focus tooltip the bar's host builds for chip `.0`: a box the test finds by its selector.
struct TestTip(usize);

impl Render for TestTip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let i = self.0;
        div()
            .size_full()
            .debug_selector(move || format!("focus-tip-{i}"))
    }
}

struct BarHost {
    tabbable: bool,
    toggled: Vec<String>,
    added: usize,
    root: gpui::FocusHandle,
}

impl Render for BarHost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (toggle, add) = (cx.entity(), cx.entity());
        let chip = |emoji: &str, count: u32, mine: bool| Chip {
            display: emoji.to_owned().into(),
            count,
            mine,
            name: format!("{emoji}, {count}").into(),
            emoji: emoji.to_owned().into(),
            picture: None,
        };
        div()
            .id("bar-host")
            .track_focus(&self.root)
            .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| window.focus_next(cx))
            .size_full()
            .child(
                ReactionBar::new(
                    "bar",
                    t("shell.message.reactions"),
                    t("shell.message.reactionAdd"),
                    vec![chip("👍", 3, true), chip("🎉", 1, false)],
                )
                .tabbable(self.tabbable)
                .focus_tooltip(std::rc::Rc::new(|i, _, cx| cx.new(|_| TestTip(i)).into()))
                .on_toggle(move |emoji, _, cx| {
                    toggle.update(cx, |h, _| h.toggled.push(emoji.to_owned()));
                })
                .on_add(move |_, cx| add.update(cx, |h, _| h.added += 1)),
            )
    }
}

fn bar_host(cx: &mut TestAppContext, tabbable: bool) -> (Entity<BarHost>, &mut VisualTestContext) {
    install(cx);
    let (host, cx) = cx.add_window_view(|_, cx| BarHost {
        tabbable,
        toggled: Vec::new(),
        added: 0,
        root: cx.focus_handle(),
    });
    let root = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|window, cx| root.focus(window, cx));
    (host, cx)
}

/// ReactionBar.test.tsx "is one roving tab stop across the chips and the add button" and the brief's "on a reaction chip,
/// Enter toggles": Tab reaches the first chip; Enter or Space toggles it; the arrows wrap through the chips and the add
/// button, which opens the grid.
#[gpui::test]
fn keyboard_reactions_chip_enter_toggles_and_arrows_roam(cx: &mut TestAppContext) {
    let (host, cx) = bar_host(cx, true);
    cx.simulate_keystrokes("tab");
    press(cx, "enter");
    assert_eq!(host.read_with(cx, |h, _| h.toggled.clone()), ["👍"]);
    press(cx, "right");
    press(cx, "space");
    assert_eq!(host.read_with(cx, |h, _| h.toggled.clone()), ["👍", "🎉"]);
    press(cx, "right");
    press(cx, "enter");
    assert_eq!(
        host.read_with(cx, |h, _| h.added),
        1,
        "the add button opens the grid"
    );
    press(cx, "right");
    press(cx, "enter");
    assert_eq!(
        host.read_with(cx, |h, _| h.toggled.clone()),
        ["👍", "🎉", "👍"],
        "the arrows wrap from the add button to the first chip"
    );
    press(cx, "left");
    press(cx, "enter");
    assert_eq!(host.read_with(cx, |h, _| h.added), 2, "and back");
    press(cx, "home");
    press(cx, "enter");
    assert_eq!(host.read_with(cx, |h, _| h.toggled.len()), 4, "Home");
}

/// WCAG 1.4.13: a chip the keyboard reaches shows its tooltip once the show delay has passed (the executor's clock, no
/// sleep), the focus moving on hides it, and Escape dismisses it.
#[gpui::test]
fn focusing_a_chip_shows_its_tooltip(cx: &mut TestAppContext) {
    use dilla_desktop_ui::components::tooltip::SHOW_DELAY;
    let (_host, cx) = bar_host(cx, true);
    let draw = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    };
    cx.simulate_keystrokes("tab");
    draw(cx);
    assert!(
        cx.debug_bounds("focus-tip-0").is_none(),
        "not before the show delay"
    );
    cx.executor().advance_clock(SHOW_DELAY);
    draw(cx);
    assert!(
        cx.debug_bounds("focus-tip-0").is_some(),
        "chip 0 shows its tooltip"
    );
    assert!(cx.debug_bounds("focus-tip-1").is_none(), "and only chip 0");
    // Escape dismisses it, and the tooltip stays gone while the focus stays.
    press(cx, "escape");
    draw(cx);
    assert!(cx.debug_bounds("focus-tip-0").is_none(), "Escape dismisses");
    cx.executor().advance_clock(SHOW_DELAY);
    draw(cx);
    assert!(cx.debug_bounds("focus-tip-0").is_none(), "it stays gone");
    // The next chip gets its own.
    press(cx, "right");
    cx.executor().advance_clock(SHOW_DELAY);
    draw(cx);
    assert!(
        cx.debug_bounds("focus-tip-1").is_some(),
        "chip 1 shows its own"
    );
    assert!(
        cx.debug_bounds("focus-tip-0").is_none(),
        "chip 0's is gone with its focus"
    );
}

/// A row that is not the active one has no tab stop: Tab leaves the bar alone.
#[gpui::test]
fn keyboard_reactions_bar_is_no_tab_stop_when_not_tabbable(cx: &mut TestAppContext) {
    let (host, cx) = bar_host(cx, false);
    cx.simulate_keystrokes("tab");
    press(cx, "enter");
    assert!(host.read_with(cx, |h, _| h.toggled.is_empty()));
}

// ---- keyboard: the composer's emoji button, through the automation build ----

/// The composer's emoji button opens the picker with the search field focused, Down enters the grid, Tab walks the zones, and
/// Escape closes the picker and gives the focus back to the button.
#[test]
fn keyboard_reactions_focus_order() {
    let mut app = Driver::launch_fixture(&fixture("emoji-grid"), None, &[]);
    app.wait_for("composer-emoji", Duration::from_secs(30));
    app.click("composer-emoji");
    app.wait_idle();
    app.wait_for("emoji-grid", Duration::from_secs(60));
    app.wait_idle();
    assert_eq!(
        app.focused().as_deref(),
        Some("emoji-grid-search"),
        "the search field has the focus on open"
    );
    app.press("down");
    app.wait_idle();
    assert_eq!(app.focused().as_deref(), Some("emoji-grid-body"));
    app.press("escape");
    app.wait_idle();
    assert!(
        app.element("emoji-grid").is_none(),
        "Escape closes the picker"
    );
    assert_eq!(
        app.focused().as_deref(),
        Some("composer-emoji"),
        "and the focus returns to the opener"
    );
}

/// The picker opens on its recent list and server emoji and picks with the default skin tone (with the medium-light tone
/// a thumbs-up is the toned form), and Enter on a cell picks it into the composer.
#[test]
fn picker_opens_with_recent_and_picks_with_the_tone() {
    let mut app = Driver::launch_fixture(&fixture("picker-tone"), None, &[]);
    app.wait_for("composer-emoji", Duration::from_secs(30));
    // The field has the focus, so the pick is typed into it.
    app.click("composer");
    app.wait_idle();
    app.click("composer-emoji");
    app.wait_idle();
    app.wait_for("emoji-cell-0", Duration::from_secs(60));
    app.wait_idle();
    let tree = app.a11y_tree();
    assert!(
        tree.by_role("Button")
            .any(|n| n.name().is_some_and(|l| l == t("emoji.picker.tone"))
                || n.name()
                    .is_some_and(|l| l.starts_with(t("emoji.tone.none")))),
        "the footer offers the skin tone"
    );
    // Final fixes D16: the recent list is there, first, with the server's emoji after it.
    let sections: Vec<String> = tree
        .by_role("Button")
        .filter_map(|n| n.name().map(str::to_owned))
        .filter(|l| [t("emoji.category.recent"), t("emoji.category.custom")].contains(&l.as_str()))
        .collect();
    assert_eq!(
        sections,
        [t("emoji.category.recent"), t("emoji.category.custom")],
        "the recent list, then the server's emoji"
    );
    app.type_focused("thumbs");
    app.wait_idle();
    app.press("down");
    app.wait_idle();
    app.press("enter");
    app.wait_idle();
    assert!(
        app.element("emoji-grid").is_none(),
        "a pick closes the picker"
    );
    let field = app
        .a11y_tree()
        .find("MultilineTextInput", "message #general")
        .and_then(|n| n.value.clone())
        .unwrap_or_default();
    assert!(
        field.contains("\u{1F44D}\u{1F3FC}"),
        "the composer holds the pick in the medium-light tone: {field:?}"
    );
}

/// The tab order of the area in a message log: each message's bar is one stop (its first chip), after the last chip the
/// arrows wrap to the add button, and Tab moves on to the next message's bar.
#[test]
fn keyboard_reactions_bar_focus_order() {
    let mut app = Driver::launch_fixture(&fixture("bar"), None, &[]);
    app.wait_for("reaction-m2-0", Duration::from_secs(30));
    app.click("reaction-m2-0");
    app.wait_idle();
    assert_eq!(app.focused().as_deref(), Some("reaction-m2-0"));
    for (key, want) in [
        ("right", "reaction-m2-1"),
        ("right", "reaction-m2-add"),
        ("right", "reaction-m2-0"),
        ("left", "reaction-m2-add"),
    ] {
        app.press(key);
        app.wait_idle();
        assert_eq!(app.focused().as_deref(), Some(want), "after {key}");
    }
    // The bar keeps one tab stop, the last one focused: Tab goes on to the next message's bar.
    app.press("tab");
    app.wait_idle();
    assert_eq!(app.focused().as_deref(), Some("reaction-m3-0"));
}

// ---- behaviour: the shipping window against a real dillad ----

fn scratch_dir(tag: &str) -> PathBuf {
    let dir = world::repo_root().join(format!("target/{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// e2e/web/conversation.spec.ts, "edit, reply, react, pin and delete between the browser and the peer" (its react part,
/// through the window): the peer reacts, the window's chip appears; a click on it reacts (the peer's chip counts 2), and a
/// second click unreacts (it counts 1 again).
///
/// Needs dillad: `target/dilla-testhost` and the WASI core; `#[ignore]`d like the slice test.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn app_chip_click_toggles_the_reaction() {
    use dilla_client::state::{CommunityId, UserId};
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("reactions", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let (mut alice, bob) = rt.block_on(async {
        let alice = world::sign_up(&host, &invite, "alice", "Alice", "reactions").await;
        let bob = world::sign_up(&host, &invite, "bob", "Bob", "reactions").await;
        (alice, bob)
    });
    let community = world::community(&host, &alice, "Reactions", &[&bob]);
    world::clear_session(&alice);
    world::clear_session(&bob);
    let bob_client = rt.block_on(world::start(&bob));
    let general = rt.block_on(async {
        let s = world::wait_for(
            &bob_client,
            Duration::from_secs(30),
            "the channel list",
            |s| s.channel_named(CommunityId(community), "general").is_some(),
        )
        .await;
        let id = s
            .channel_named(CommunityId(community), "general")
            .unwrap()
            .id;
        bob_client
            .open_channel(id)
            .await
            .unwrap()
            .expect("bob opens #general");
        id
    });

    // The app signs a new device of Alice's in, as the slice test does, and opens #general.
    let root = scratch_dir("reactions-app");
    let mut app = Driver::launch(&root);
    // A device with no account opens on the sign-up (Task 25); its link leads to the sign-in.
    app.wait_for("onboarding-signin", Duration::from_secs(30));
    app.click("onboarding-signin");
    app.wait_for("signin-server", Duration::from_secs(30));
    app.type_text("signin-server", &host.public);
    app.press("tab");
    app.type_focused("alice");
    app.press("tab");
    app.type_focused(world::PASSWORD);
    app.press("enter");
    app.wait_for("signin-code", Duration::from_secs(30));
    let code = alice.next_code(&host);
    app.type_text("signin-code", &code);
    app.click("signin-verify");
    app.wait_for("signin-key", Duration::from_secs(30));
    app.type_text("signin-key", &alice.recovery_key);
    app.click("signin-add");
    app.wait_for("signin-open", Duration::from_secs(60));
    app.click("signin-open");
    app.wait_for("channel-general", Duration::from_secs(60));
    app.click("channel-general");
    app.wait_for("composer", Duration::from_secs(30));
    std::thread::sleep(Duration::from_secs(2));

    // Bob posts and reacts; the window shows the chip under the message.
    rt.block_on(async {
        bob_client
            .send_text(general, "react to me".into())
            .await
            .unwrap()
            .expect("queued");
    });
    let s = rt.block_on(world::wait_for(
        &bob_client,
        Duration::from_secs(30),
        "bob's message to be stored",
        |s| {
            s.timelines.get(&general).is_some_and(|t| {
                t.items
                    .iter()
                    .any(|i| i.body == "react to me" && i.seq.is_some())
            })
        },
    ));
    let item = s.timelines[&general]
        .items
        .iter()
        .find(|i| i.body == "react to me")
        .unwrap()
        .clone();
    let (msg, key) = (item.msg_id.unwrap(), format!("s{}", item.seq.unwrap()));
    let count = |bob: &dilla_client::Client| -> Vec<(String, u32, bool)> {
        bob.state().borrow().timelines[&general]
            .items
            .iter()
            .find(|i| i.body == "react to me")
            .map(|i| {
                i.reactions
                    .iter()
                    .map(|r| (r.emoji.clone(), r.count, r.mine))
                    .collect()
            })
            .unwrap_or_default()
    };
    rt.block_on(async {
        bob_client
            .reactions()
            .react(general, msg, "👍", true)
            .await
            .unwrap()
            .expect("queued");
    });
    // Leak the chip's id the way the screen does: the interface keys elements by `&'static str`.
    let chip = format!("reaction-{key}-0");
    app.wait_for(&chip, Duration::from_secs(30));
    app.click(&chip);
    let expect = |want: Vec<(&str, u32, bool)>| {
        let want: Vec<(String, u32, bool)> = want
            .into_iter()
            .map(|(e, n, m)| (e.to_owned(), n, m))
            .collect();
        let w = want.clone();
        rt.block_on(world::wait_for(
            &bob_client,
            Duration::from_secs(30),
            &format!("bob to see {want:?}"),
            move |s| {
                s.timelines
                    .get(&general)
                    .and_then(|t| t.items.iter().find(|i| i.body == "react to me"))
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
    expect(vec![("👍", 2, true)]);
    // The chip's toggle direction is what Alice's own window knows (`mine`): clicking before it learned the reaction is hers
    // would add again. The pressed state is on the accessibility tree, so wait for it, never a sleep.
    let started = std::time::Instant::now();
    loop {
        let tree = app.a11y_tree();
        if tree.by_role("Button").any(|n| {
            n.toggled.as_deref() == Some("True") && n.name().is_some_and(|l| l.ends_with(", 2"))
        }) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "alice's window never showed the chip pressed"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    app.click(&chip);
    expect(vec![("👍", 1, true)]);
    assert_eq!(count(&bob_client), [("👍".to_owned(), 1, true)]);
    let _ = UserId(alice.user_id);
    drop(app);
    bob_client.stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// R20: GPUI skips a font family whose faces lack 'm' (an editor measures with it), and Noto Color Emoji has none, so a
/// `font_family("Noto Color Emoji")` loaded nothing and the shaper fell back to the monochrome Symbols faces (a flat white
/// heart). The vendored `gpui-pre-wgpu` (core/vendor/README.md) lets the face load: the ❤️ chip of the `bar` fixture shows
/// red pixels. Skipped where the font is not installed.
#[test]
fn noto_color_emoji_family_loads_a_face() {
    let installed = std::process::Command::new("fc-list")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("Noto Color Emoji"));
    if !installed {
        eprintln!("Noto Color Emoji is not installed: skipped");
        return;
    }
    let mut app = Driver::launch_fixture(&fixture("bar"), None, &[]);
    app.wait_for("reaction-m3-0", Duration::from_secs(60));
    app.wait_idle();
    let chip = app.element("reaction-m3-0").expect("the ❤️ chip");
    let shot = app.screenshot();
    // The frame is at scale 2; the chip's left 22 logical px hold the emoji.
    let (x0, y0) = ((chip.x * 2.0) as u32, (chip.y * 2.0) as u32);
    let mut red = 0;
    for y in y0..y0 + (chip.height * 2.0) as u32 {
        for x in x0..x0 + 44 {
            let p = shot.get_pixel(x, y);
            if p[0] > 190 && p[1] < 90 && p[2] < 110 {
                red += 1;
            }
        }
    }
    assert!(red > 20, "the ❤️ is drawn in colour: {red} red pixels");
}

/// The message grid (opened from a bar's add button, Conversation.tsx `closeEmoji(true)`): Escape closes it and the focus
/// returns to the opener.
#[test]
fn keyboard_reactions_message_grid_escape_restores_focus() {
    let mut app = Driver::launch_fixture(&fixture("bar"), None, &[]);
    app.wait_for("reaction-m2-add", Duration::from_secs(60));
    app.click("reaction-m2-add");
    app.wait_idle();
    app.wait_for("emoji-cell-0", Duration::from_secs(60));
    app.wait_idle();
    assert_eq!(app.focused().as_deref(), Some("emoji-grid-search"));
    app.press("escape");
    app.wait_idle();
    assert!(
        app.element("emoji-cell-0").is_none(),
        "Escape closes the grid"
    );
    assert_eq!(
        app.focused().as_deref(),
        Some("reaction-m2-add"),
        "the focus returns to the add button that opened it"
    );
}

// ---- the emoji picker inside the window (Jonas 2026-12-06: "emoji picker isnt fully visible", "every row gets cut") ----

/// The rows of `cell` (logical bounds, frame at scale 2) that hold ink: a pixel well apart from the cell's own background
/// (sampled at its left edge, where no glyph reaches). Answers the ink's top and bottom in device pixels.
fn ink_rows(shot: &image::RgbaImage, cell: &dilla_parity::ElementInfo) -> Option<(u32, u32)> {
    let (x0, y0) = ((cell.x * 2.0) as u32, (cell.y * 2.0) as u32);
    let (w, h) = ((cell.width * 2.0) as u32, (cell.height * 2.0) as u32);
    let bg = *shot.get_pixel(x0 + 3, y0 + h / 2);
    let far = |p: &image::Rgba<u8>| {
        (0..3)
            .map(|c| (i32::from(p[c]) - i32::from(bg[c])).abs())
            .sum::<i32>()
            > 60
    };
    let rows: Vec<u32> = (y0..y0 + h)
        .filter(|&y| (x0 + 6..x0 + w - 6).any(|x| far(shot.get_pixel(x, y))))
        .collect();
    Some((*rows.first()?, *rows.last()?))
}

/// Every cell of the composer's grid draws its emoji whole: Noto Color Emoji's glyphs are 1.17em tall (the 128px rows of
/// its 109ppem strike), more than the `line-height: 1` box the cell sets them in, so a box that clips cut the top and
/// bottom off every row. The cell is at least as tall as its glyph, and the tallest emoji's ink is taller than the 19px
/// line box (a clipped grid never is).
#[test]
fn the_emoji_grid_cells_draw_their_glyphs_whole() {
    let installed = std::process::Command::new("fc-list")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("Noto Color Emoji"));
    if !installed {
        eprintln!("Noto Color Emoji is not installed: skipped");
        return;
    }
    let mut app = Driver::launch_fixture(&fixture("emoji-grid"), None, &[]);
    app.wait_for("composer-emoji", Duration::from_secs(30));
    app.click("composer-emoji");
    app.wait_idle();
    app.wait_for("emoji-cell-8", Duration::from_secs(60));
    app.wait_idle();
    let shot = app.screenshot();
    let glyph = dilla_desktop_ui::components::reactions::emoji_glyph_height(
        dilla_desktop_ui::components::reactions::picker::CELL_FONT,
    );
    let line_box = dilla_desktop_ui::components::reactions::picker::CELL_FONT;
    let mut tallest = 0.0f32;
    for i in 0..9 {
        let cell = app
            .element(&format!("emoji-cell-{i}"))
            .unwrap_or_else(|| panic!("cell {i}"));
        assert!(
            cell.height >= glyph,
            "cell {i} is {} tall, its glyph {glyph}",
            cell.height
        );
        let (top, bottom) = ink_rows(&shot, &cell).unwrap_or_else(|| panic!("cell {i} has ink"));
        let ink = (bottom - top + 1) as f32 / 2.0;
        eprintln!("cell {i}: ink {ink}px");
        tallest = tallest.max(ink);
    }
    assert!(
        tallest > line_box + 1.0,
        "the tallest emoji's ink is {tallest}px: cut to the {line_box}px line box (its glyph is {glyph}px)"
    );
}

/// A copy of the fixture `name` with a window `size` big (the fixtures directory's own files each have a reference), in
/// a directory of its own that goes when the copy is dropped: bind it before the `Driver` that reads it.
///
/// Three tests here resize `emoji-grid` to the smallest window and run at the same time. They shared one directory
/// (`target/emoji-emoji-grid-900x600-<pid>`) that each call cleared first, so one test's app could find its fixture gone
/// (on Windows, 2026-12-24: "The system cannot find the path specified").
fn resized_fixture(name: &str, size: (u32, u32)) -> Variant {
    Variant::of(&fixture(name), |spec| {
        spec["window"] = serde_json::json!([size.0, size.1]);
    })
}

/// The three tests that open `emoji-grid` in the smallest window each get a copy of their own: making and dropping a
/// later copy leaves an earlier one whole.
#[test]
fn each_resized_fixture_has_a_directory_of_its_own() {
    let (w, h) = dilla_desktop::screens::shell::window::WORKSPACE_MIN;
    let size = (w as u32, h as u32);
    let window = |copy: &Variant| {
        dilla_parity::fixture::load_unchecked(copy.path())
            .unwrap_or_else(|e| panic!("the copy the app reads: {e}"))
            .window
    };
    let first = resized_fixture("emoji-grid", size);
    let second = resized_fixture("emoji-grid", size);
    let third = resized_fixture("emoji-grid", size);
    assert_ne!(first.path().parent(), second.path().parent());
    assert_ne!(first.path().parent(), third.path().parent());
    assert_ne!(second.path().parent(), third.path().parent());
    drop(second);
    drop(third);
    assert_eq!(
        window(&first),
        size,
        "the first copy is whole after the others came and went"
    );
}

/// The open grid's cells, and the box they make.
fn grid_box(app: &mut Driver) -> (f32, f32, f32, f32) {
    let cells: Vec<_> = (0..9)
        .map(|i| {
            app.element(&format!("emoji-cell-{i}"))
                .unwrap_or_else(|| panic!("cell {i}"))
        })
        .collect();
    let left = cells.iter().map(|c| c.x).fold(f32::MAX, f32::min);
    let top = cells.iter().map(|c| c.y).fold(f32::MAX, f32::min);
    let right = cells.iter().map(|c| c.x + c.width).fold(0.0, f32::max);
    let bottom = cells.iter().map(|c| c.y + c.height).fold(0.0, f32::max);
    (left, top, right, bottom)
}

/// The open message grid's cells are all inside a window `size` big, and Escape closes it.
fn assert_grid_in_window(app: &mut Driver, size: (u32, u32), opener: &str) {
    app.wait_for("emoji-cell-0", Duration::from_secs(60));
    app.wait_idle();
    let (left, top, right, bottom) = grid_box(app);
    let (w, h) = (size.0 as f32, size.1 as f32);
    assert!(
        left >= 0.0 && top >= 0.0 && right <= w && bottom <= h,
        "the grid opened by {opener}: cells ({left}, {top}) - ({right}, {bottom}) stay in the {w}x{h} window"
    );
    assert_eq!(app.focused().as_deref(), Some("emoji-grid-search"));
    app.press("escape");
    app.wait_idle();
    assert!(app.element("emoji-cell-0").is_none(), "Escape closes it");
}

/// The message grid of the last message, opened from its bar's add button at `size`: all its cells are inside the
/// window, and Escape still gives the focus back.
fn bar_grid_fits(size: (u32, u32)) {
    let resized = resized_fixture("bar", size);
    let mut app = Driver::launch_fixture(resized.path(), None, &[]);
    app.wait_for("reaction-m3-add", Duration::from_secs(60));
    app.wait_idle();
    app.click("reaction-m3-add");
    app.wait_idle();
    assert_grid_in_window(&mut app, size, "the add button");
    assert_eq!(app.focused().as_deref(), Some("reaction-m3-add"));
}

/// The last message (no reactions: the grid hangs under the row, just over the composer), its toolbar's `react` at
/// `size`: the grid has no room under the row, so it opens above it, all of it inside the window.
fn toolbar_grid_fits(size: (u32, u32)) {
    let resized = resized_fixture("emoji-grid", size);
    let mut app = Driver::launch_fixture(resized.path(), None, &[]);
    app.wait_for("composer-emoji", Duration::from_secs(60));
    app.wait_idle();
    let last = app
        .elements()
        .into_iter()
        .filter_map(|e| e.id.strip_prefix("message-row-")?.parse::<usize>().ok())
        .max()
        .expect("a message row");
    app.hover(&format!("message-row-{last}"));
    app.wait_idle();
    let react = format!("message-action-react-{last}");
    app.wait_for(&react, Duration::from_secs(30));
    app.click(&react);
    app.wait_idle();
    assert_grid_in_window(&mut app, size, "the toolbar's react");
}

/// A GPUI golden of the flipped grid (`native/reactions-emoji-grid-flipped`): the last message's `react` from its
/// toolbar, the grid above the row since there is no room under it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "no macOS limit measured yet for the emoji screens (Linux: [linux_screens] in tolerance.toml)"
)]
fn parity_reactions_emoji_grid_flipped() {
    let report = dilla_parity::screen::assert_native_screen(
        &fixture("emoji-grid"),
        "reactions-emoji-grid-flipped",
        |app| {
            app.wait_for("message-row-2", Duration::from_secs(60));
            app.wait_idle();
            app.hover("message-row-2");
            app.wait_idle();
            app.wait_for("message-action-react-2", Duration::from_secs(30));
            app.click("message-action-react-2");
            app.wait_idle();
            app.wait_for("emoji-cell-0", Duration::from_secs(60));
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("reactions/emoji-grid-flipped differs from its golden shot: {e}"));
    eprintln!(
        "native/reactions-emoji-grid-flipped: {} text lines, chrome {:.4}%",
        report.text_lines, report.chrome_pct
    );
}

#[test]
fn the_message_grid_near_the_bottom_stays_in_the_window() {
    bar_grid_fits((1280, 800));
    toolbar_grid_fits((1280, 800));
}

#[test]
fn the_message_grid_stays_in_the_smallest_window() {
    let (w, h) = dilla_desktop::screens::shell::window::WORKSPACE_MIN;
    bar_grid_fits((w as u32, h as u32));
    toolbar_grid_fits((w as u32, h as u32));
}

/// The smallest window with the members pane open (narrower than the 64rem from which the aside counts as a column):
/// the log narrows beside the pane, so its rows wrap inside it and the last row's toolbar sits inside it, where a press
/// reaches it (Jonas 2026-12-06: the text ran under the pane and the toolbar could not be pressed).
#[test]
fn the_log_narrows_beside_the_members_pane_in_the_smallest_window() {
    let (w, h) = dilla_desktop::screens::shell::window::WORKSPACE_MIN;
    let resized = resized_fixture("emoji-grid", (w as u32, h as u32));
    let mut app = Driver::launch_fixture(resized.path(), None, &[]);
    app.wait_for("composer-emoji", Duration::from_secs(60));
    app.wait_idle();
    let main = app.element("shell-main").expect("the main column");
    let edge = main.x + main.width;
    assert!(
        edge < w - 100.0,
        "the members pane is open beside main ({main:?})"
    );
    // The text the window shows is what the clip leaves: a body run under the pane is cut. Each body's end shows.
    let shown: Vec<String> = app.text_lines().into_iter().map(|l| l.text).collect();
    let shown = shown.join("\n");
    for end in ["green again", "three platforms?", "still running"] {
        assert!(
            shown.contains(end),
            "a body ending {end:?} wraps inside the log (edge {edge}); shown:\n{shown}"
        );
    }
    let last = app
        .elements()
        .into_iter()
        .filter_map(|e| e.id.strip_prefix("message-row-")?.parse::<usize>().ok())
        .max()
        .expect("a message row");
    app.hover(&format!("message-row-{last}"));
    app.wait_idle();
    let react = app.wait_for(
        &format!("message-action-react-{last}"),
        Duration::from_secs(30),
    );
    assert!(
        react.x + react.width <= edge,
        "the toolbar's react ({react:?}) is inside the log, whose edge is {edge}"
    );
}

/// The composer's grid in the smallest window: it opens above the composer and stays in the window, its top row too.
#[test]
fn the_composer_grid_stays_in_the_smallest_window() {
    let (w, h) = dilla_desktop::screens::shell::window::WORKSPACE_MIN;
    let resized = resized_fixture("emoji-grid", (w as u32, h as u32));
    let mut app = Driver::launch_fixture(resized.path(), None, &[]);
    app.wait_for("composer-emoji", Duration::from_secs(30));
    app.click("composer-emoji");
    app.wait_idle();
    app.wait_for("emoji-cell-8", Duration::from_secs(60));
    app.wait_idle();
    let grid = app.element("emoji-grid").expect("the grid");
    let (_, top, right, bottom) = grid_box(&mut app);
    assert!(
        grid.y >= 0.0 && top >= grid.y && right <= w && bottom <= h,
        "the composer grid {grid:?} (cells to ({right}, {bottom}), top row at {top}) stays in the {w}x{h} window"
    );
}

/// A chip is the real button while it pops (Task 36c fix round 3): the web's scaled element is the button, so Tab reaches
/// it, Enter and Space toggle it and the arrows roam, with motion on and the pop under way, one tab stop per chip. The
/// hidden full-size copy that holds its place is inert (a hidden element is neither focused nor pressed).
#[gpui::test]
fn a_chip_is_keyboard_and_pointer_live_in_the_middle_of_its_pop(cx: &mut TestAppContext) {
    let (host, cx) = bar_host(cx, true);
    cx.update(|_, cx| assert!(!cx.reduce_motion(), "motion is on: the chips are popping"));
    // Mid-pop: a little of the 300ms has passed.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(60));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.simulate_keystrokes("tab");
    press(cx, "enter");
    assert_eq!(host.read_with(cx, |h, _| h.toggled.clone()), ["👍"]);
    // One tab stop per chip: the next Tab leaves the bar's roving stop, it does not land on a second element of the chip.
    press(cx, "right");
    press(cx, "space");
    assert_eq!(host.read_with(cx, |h, _| h.toggled.clone()), ["👍", "🎉"]);
    // The pointer presses the first chip, at its centre, while it is still scaling.
    cx.simulate_click(
        gpui::point(gpui::px(22.0), gpui::px(15.0)),
        gpui::Modifiers::none(),
    );
    cx.run_until_parked();
    assert_eq!(
        host.read_with(cx, |h, _| h.toggled.clone()),
        ["👍", "🎉", "👍"],
        "a press on a popping chip toggles it"
    );
}

/// Wire 10 (`native/reactions-picker`): the composer's picker opens on the viewer's recent emoji (Midgard's
/// :party: first), then Midgard's three custom emoji, then the Unicode groups.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_reactions_picker() {
    dilla_parity::screen::assert_native_screen(&fixture("picker"), "reactions-picker", |app| {
        app.wait_for("composer-emoji", Duration::from_secs(30));
        app.click("composer");
        app.wait_idle();
        app.click("composer-emoji");
        app.wait_idle();
        app.wait_for("emoji-cell-0", Duration::from_secs(60));
        app.wait_idle();
    })
    .unwrap_or_else(|e| panic!("native/reactions-picker differs from its golden shot: {e}"));
}

/// Wire 10 (`native/reactions-picker-search`): "par" typed in the open picker finds the custom :party: first,
/// then the Unicode emoji whose names match.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_reactions_picker_search() {
    dilla_parity::screen::assert_native_screen(
        &fixture("picker-search"),
        "reactions-picker-search",
        |app| {
            app.wait_for("composer-emoji", Duration::from_secs(30));
            app.click("composer");
            app.wait_idle();
            app.click("composer-emoji");
            app.wait_idle();
            app.wait_for("emoji-cell-0", Duration::from_secs(60));
            app.wait_idle();
            app.type_focused("par");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("native/reactions-picker-search differs from its golden shot: {e}"));
}

/// Wire 10 (`native/reactions-picker-tone`): with a medium-light default skin tone the picker draws the toned
/// people emoji and its tone row marks that tone.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_reactions_picker_tone() {
    dilla_parity::screen::assert_native_screen(
        &fixture("picker-tone"),
        "reactions-picker-tone",
        |app| {
            app.wait_for("composer-emoji", Duration::from_secs(30));
            app.click("composer");
            app.wait_idle();
            app.click("composer-emoji");
            app.wait_idle();
            app.wait_for("emoji-cell-0", Duration::from_secs(60));
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("native/reactions-picker-tone differs from its golden shot: {e}"));
}

/// Wire 10 (`native/reactions-custom-chip`): Björn's message carries two custom reactions (:party: by Ada and
/// Mira, :blob: by Björn) beside a Unicode thumbs-up; a custom chip draws the emoji's picture.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_reactions_custom_chip() {
    dilla_parity::screen::assert_native_screen(
        &fixture("custom-chip"),
        "reactions-custom-chip",
        |app| {
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("native/reactions-custom-chip differs from its golden shot: {e}"));
}
