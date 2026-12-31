//! Task 11: Keyboard on the redesign's row family. "Voice keys" holds Mute and Deafen (editable here), Push to talk (read
//! only here: its keycaps, a hint and a "Voice & audio" button that opens that section at its "Push to talk key" row) and
//! "Work in other apps" last. "Fixed shortcuts" lists the shortcuts the app binds itself. A chord that did not save says so
//! in its row (`settings_status`).

use std::rc::Rc;

use dilla_client::prefs::Prefs;
use dilla_desktop::native::global_keys::{self, Registration};
use dilla_desktop::router::UserSection;
use dilla_desktop::screens::settings_reveal;
use dilla_desktop::screens::shell::keys::settings_bindings;
use dilla_desktop::screens::user_settings::keyboard::{self, KeyboardSection};
use dilla_desktop::screens::user_settings::keys::SHORTCUTS;
use dilla_desktop::screens::voice::keys::{self as voice_keys, VoiceAction, VoiceKeys};
use dilla_desktop::screens::voice_settings::section::{PTT_ANCHOR, VoiceSection};
use dilla_desktop::slots::{SectionId, SlotCx};
use dilla_desktop_ui::components::settings::frame::SettingsFrame;
use dilla_desktop_ui::components::settings::row::RowStatus;
use gpui::{
    Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div,
};

use crate::support::{click_node, says, tree_now};

/// The Keyboard section alone in a window with the shared focus keys, holding its entity.
struct Host {
    root: FocusHandle,
    section: Option<Entity<KeyboardSection>>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = keyboard::section_view(&SlotCx::default(), window, cx);
        self.section = Some(view.clone());
        div()
            .id("host")
            .track_focus(&self.root)
            .size_full()
            .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &dilla_desktop::screens::FocusPrevious, window, cx| {
                window.focus_prev(cx)
            })
            .child(view)
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (host, cx) = cx.add_window_view(|_, cx| Host {
        root: cx.focus_handle(),
        section: None,
    });
    cx.simulate_resize(gpui::size(gpui::px(960.0), gpui::px(2400.0)));
    cx.run_until_parked();
    (host, cx)
}

fn section(host: &Entity<Host>, cx: &mut VisualTestContext) -> Entity<KeyboardSection> {
    host.read_with(cx, |h, _| h.section.clone().expect("the section is drawn"))
}

/// Presses a key as a keyboard does: down, then up.
fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).expect("a key"),
    });
    cx.run_until_parked();
}

/// The buttons named `name`.
fn buttons(tree: &dilla_parity::a11y::Tree, name: &str) -> usize {
    tree.nodes
        .iter()
        .filter(|n| n.role == "Button" && n.name() == Some(name))
        .count()
}

/// The top of the first node whose name holds `text`.
fn top_of(tree: &dilla_parity::a11y::Tree, text: &str) -> f64 {
    tree.nodes
        .iter()
        .find(|n| n.label.as_deref().is_some_and(|l| l.contains(text)))
        .and_then(|n| n.bounds)
        .map(|b| b[1])
        .unwrap_or_else(|| panic!("a node that says {text:?}"))
}

/// The descriptions of the drawn window's accessibility nodes (a row's hint is its text's description).
fn descriptions(cx: &mut VisualTestContext) -> Vec<String> {
    let _ = tree_now(cx);
    cx.update(|window, _| {
        window
            .a11y_tree_update()
            .map(|u| {
                u.nodes
                    .iter()
                    .filter_map(|(_, n)| n.description().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// What `row` says about its last change.
fn status_of(cx: &mut VisualTestContext, row: &'static str) -> RowStatus {
    cx.update(|window, cx| {
        dilla_desktop::screens::settings_status::status(
            window.window_handle().window_id(),
            (SectionId::User(UserSection::Keyboard), row.into()),
            cx,
        )
    })
}

/// Whether `row` says its last change did not save.
fn failed(cx: &mut VisualTestContext, row: &'static str) -> bool {
    matches!(status_of(cx, row), RowStatus::Failed { .. })
}

// ---- Voice keys ----

/// Push to talk has no Change control here: Mute and Deafen have one each, and Push to talk's row has a "Voice & audio"
/// button instead. Enter on it opens that section (through the host's guard) and asks for the "Push to talk key" row.
#[gpui::test]
fn ptt_is_read_only_here_and_button_opens_voice_at_the_row(cx: &mut TestAppContext) {
    let (host, cx, routes) = crate::frame_app::lone_user_host(
        cx,
        UserSection::Keyboard,
        dilla_client::state::AppState::default(),
        None,
    );
    let tree = tree_now(cx);
    assert!(says(&tree, "Push to talk"), "the row");
    assert_eq!(buttons(&tree, "Change"), 2, "Mute's and Deafen's only");
    assert_eq!(buttons(&tree, "Voice & audio"), 1);
    assert!(
        descriptions(cx)
            .iter()
            .any(|d| d == "Set with its release delay in Voice & audio"),
        "the hint"
    );

    // Tab to the button and press Enter on it.
    let root = host.read_with(cx, gpui::Focusable::focus_handle);
    cx.update(|w, cx| root.focus(w, cx));
    let mut found = false;
    for _ in 0..40 {
        press(cx, "tab");
        if tree_now(cx).focused().and_then(|n| n.name()) == Some("Voice & audio") {
            found = true;
            break;
        }
    }
    assert!(found, "Tab reaches the Voice & audio button");
    press(cx, "enter");
    assert_eq!(host.read_with(cx, |h, _| h.section()), UserSection::Voice);
    assert_eq!(
        routes.borrow().last(),
        Some(&dilla_desktop::router::Route::Settings(Some(
            UserSection::Voice
        )))
    );
    let pending =
        cx.update(|window, cx| settings_reveal::pending(window.window_handle().window_id(), cx));
    // Without a client the Voice section is not in push-to-talk mode: its key row is not drawn, so none is asked for.
    assert_eq!(pending, None, "no row is asked for outside push to talk");
}

/// An unsaved draft in the open section holds the button: it asks first, and Keep editing stays.
#[gpui::test]
fn the_voice_button_asks_before_leaving_a_dirty_draft(cx: &mut TestAppContext) {
    let (host, cx, _routes) = crate::frame_app::lone_user_host(
        cx,
        UserSection::Keyboard,
        dilla_client::state::AppState::default(),
        None,
    );
    let ws = host.read_with(cx, |h, _| h.workspace());
    crate::frame_app::attach(&ws, true);
    cx.run_until_parked();
    click_node(cx, "Button", "Voice & audio");
    assert!(ws.borrow().prompt().is_some(), "the button asks first");
    assert_eq!(
        host.read_with(cx, |h, _| h.section()),
        UserSection::Keyboard
    );
    click_node(cx, "Button", "Discard changes");
    assert_eq!(host.read_with(cx, |h, _| h.section()), UserSection::Voice);
}

/// The other end: with push to talk on, asking for the anchor focuses the "Push to talk key" row's button.
#[gpui::test]
fn the_anchor_lands_on_the_push_to_talk_key(cx: &mut TestAppContext) {
    use dilla_client::features::voice_prefs::{InputMode, Setting};
    struct VoiceHost {
        root: FocusHandle,
        voice: Option<Entity<VoiceSection>>,
    }
    impl Render for VoiceHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let view = dilla_desktop::screens::voice_settings::section_view(
                &SlotCx::default(),
                window,
                cx,
            );
            self.voice = Some(view.clone());
            // The frame holds the body the reveal scrolls in.
            let frame = SettingsFrame::new("voice-frame", "Close")
                .open(true)
                .child(view);
            div()
                .id("voice-host")
                .track_focus(&self.root)
                .size_full()
                .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| {
                    window.focus_next(cx)
                })
                .child(frame)
        }
    }
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (host, cx) = cx.add_window_view(|_, cx| VoiceHost {
        root: cx.focus_handle(),
        voice: None,
    });
    cx.simulate_resize(gpui::size(gpui::px(960.0), gpui::px(2400.0)));
    cx.run_until_parked();
    let voice = host.read_with(cx, |h, _| h.voice.clone().expect("drawn"));
    voice.update(cx, |s, cx| s.set(Setting::Mode(InputMode::Ptt), cx));
    cx.run_until_parked();
    cx.update(|window, cx| settings_reveal::request(window.window_handle(), PTT_ANCHOR, cx));
    for _ in 0..8 {
        let _ = tree_now(cx);
    }
    let tree = tree_now(cx);
    let name = tree.focused().and_then(|n| n.name()).unwrap_or("-");
    assert!(
        name.starts_with("Set key") || name.starts_with("Change"),
        "focus is on the Push to talk key button, not {name:?}"
    );
}

/// The Push to talk row shows the keycaps of the stored chord, and "No key set" without one.
#[gpui::test]
fn ptt_row_shows_the_stored_chord(cx: &mut TestAppContext) {
    let (host, cx) = open(cx);
    assert_eq!(
        section(&host, cx).read_with(cx, |s, cx| s.keys(cx).ptt),
        None,
        "no key without a client"
    );
    section(&host, cx).update(cx, |s, cx| s.show_fixture_ptt(Some("ctrl-f14".into()), cx));
    cx.run_until_parked();
    let keys = section(&host, cx).read_with(cx, |s, cx| s.keys(cx));
    assert_eq!(keys.ptt.as_deref(), Some("ctrl-f14"));
    let rows = keyboard::rows(false, &keys);
    let ptt = rows
        .iter()
        .find(|r| r.voice == Some(VoiceAction::PushToTalk))
        .expect("the row");
    assert_eq!(ptt.keys, ["Ctrl", "F14"]);
}

/// "Work in other apps" is the last row of Voice keys, above Fixed shortcuts, and its switch is still named "Shortcuts work
/// in other apps"; the switch round-trips `keys.global`.
#[gpui::test]
fn work_in_other_apps_is_last_and_keeps_its_name(cx: &mut TestAppContext) {
    struct Answers;
    impl global_keys::Backend for Answers {
        fn register(
            &mut self,
            keys: &VoiceKeys,
            _: global_keys::Generation,
        ) -> Vec<(VoiceAction, Registration)> {
            VoiceAction::ALL
                .into_iter()
                .filter(|a| keys.get(*a).is_some())
                .map(|a| (a, Registration::Active))
                .collect()
        }
        fn clear(&mut self) {}
    }
    let (_host, cx) = open(cx);
    cx.update(|_, cx| {
        global_keys::use_backend(Rc::new(|_, _, _| Box::new(Answers)), Ok(()), cx);
    });
    cx.run_until_parked();
    let tree = tree_now(cx);
    let switch = tree
        .find("Switch", "Shortcuts work in other apps")
        .expect("the switch keeps its name");
    let switch_top = switch.bounds.expect("bounds")[1];
    assert!(says(&tree, "Work in other apps"), "the row's label");
    for earlier in ["Mute", "Deafen", "Push to talk"] {
        assert!(
            top_of(&tree, earlier) < switch_top,
            "{earlier} is above the switch"
        );
    }
    assert!(
        switch_top < top_of(&tree, "Open search"),
        "the switch is above Fixed shortcuts"
    );
    assert!(!cx.update(|_, cx| global_keys::on(cx)));
    click_node(cx, "Switch", "Shortcuts work in other apps");
    assert!(cx.update(|_, cx| global_keys::on(cx)), "on");
    click_node(cx, "Switch", "Shortcuts work in other apps");
    assert!(!cx.update(|_, cx| global_keys::on(cx)), "off again");
}

// ---- Fixed shortcuts ----

/// The three rows of R3 by their exact labels and keycaps, and Cmd on a Mac.
#[gpui::test]
fn fixed_shortcut_labels_and_keys(cx: &mut TestAppContext) {
    for (apple, search, alt, settings) in [
        (false, ["Ctrl", "K"], ["Ctrl", "/"], ["Ctrl", ","]),
        (true, ["⌘", "K"], ["Ctrl", "/"], ["⌘", ","]),
    ] {
        let fixed = keyboard::fixed_rows(apple, &VoiceKeys::default());
        let find = |label: &str| {
            fixed
                .iter()
                .find(|r| r.action == label)
                .unwrap_or_else(|| panic!("a fixed row named {label:?}: {fixed:?}"))
                .keys
                .clone()
        };
        assert_eq!(find("Open search"), search, "apple: {apple}");
        assert_eq!(find("Open search (alternate key)"), alt, "apple: {apple}");
        assert_eq!(find("Open settings"), settings, "apple: {apple}");
        assert!(
            fixed.iter().all(|r| r.voice.is_none()),
            "no voice row is fixed"
        );
    }
    let (_host, cx) = open(cx);
    let tree = tree_now(cx);
    for label in [
        "Fixed shortcuts",
        "Open search",
        "Open search (alternate key)",
        "Search this channel",
        "Open settings",
    ] {
        assert!(says(&tree, label), "{label}");
    }
}

/// The "Open settings" row is the chord the shell binds: Ctrl+, off macOS, Cmd+, on it.
#[gpui::test]
fn open_settings_row_matches_the_binding_in_shell_keys(_cx: &mut TestAppContext) {
    let row = SHORTCUTS
        .iter()
        .find(|s| s.action == "settingsRedesign.keyboard.openSettings")
        .expect("the row is in the table");
    let bound = settings_bindings(false)[0].keystrokes()[0].inner().clone();
    assert_eq!(gpui::Keystroke::parse(row.keystroke).unwrap(), bound);
    // On a Mac the keycaps are the shell's Cmd+, as printed.
    let mac = settings_bindings(true)[0].keystrokes()[0].inner().clone();
    assert!(mac.modifiers.platform && mac.key == ",");
    assert_eq!(
        keyboard::fixed_rows(true, &VoiceKeys::default())
            .iter()
            .find(|r| r.action == "Open settings")
            .map(|r| r.keys.clone()),
        Some(vec!["⌘".to_owned(), ",".to_owned()])
    );
    assert_eq!(
        keyboard::fixed_rows(false, &VoiceKeys::default())
            .iter()
            .find(|r| r.action == "Open settings")
            .map(|r| r.keys.clone()),
        Some(vec!["Ctrl".to_owned(), ",".to_owned()])
    );
}

// ---- A failed save ----

/// A key that could not be written says so in its row, with the key it is back to and Try again; Try again writes it.
#[gpui::test]
fn failed_chord_save_shows_in_row(cx: &mut TestAppContext) {
    let (host, cx) = open(cx);
    let root = std::env::temp_dir().join(format!(
        "dilla-keyboard-failed-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    // The place the prefs file would go in is a file: the write fails.
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("blocked"), b"").unwrap();
    let device = Prefs::open(root.join("blocked").join("desktop.json"));
    cx.update(|_, cx| voice_keys::use_device(device, cx));
    assert!(!failed(cx, "keyboard-mute"), "nothing failed yet");
    section(&host, cx).update_in(cx, |s, window, cx| {
        s.toggle_capture(VoiceAction::Mute, window, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-alt-f9");
    cx.run_until_parked();
    let _ = tree_now(cx);
    assert!(failed(cx, "keyboard-mute"), "the row says it did not save");
    match status_of(cx, "keyboard-mute") {
        RowStatus::Failed { message, .. } => assert_eq!(
            message.as_ref(),
            "Couldn’t save that. It is back to Ctrl+⇧+M."
        ),
        _ => panic!("the row says it did not save"),
    }
    assert!(says(&tree_now(cx), "Try again"), "Try again is offered");
    assert_eq!(
        cx.update(|_, cx| voice_keys::bound(cx).mute),
        VoiceKeys::DEFAULT_MUTE,
        "the old key stays bound"
    );
    // Try again, with the place to write now there.
    std::fs::remove_file(root.join("blocked")).unwrap();
    click_node(cx, "Button", "Try again");
    assert_eq!(
        cx.update(|_, cx| voice_keys::bound(cx).mute),
        "ctrl-alt-f9",
        "the retry wrote the key"
    );
    assert!(
        !failed(cx, "keyboard-mute"),
        "the row no longer says it failed"
    );
    cx.update(|_, cx| voice_keys::set_key(VoiceAction::Mute, None, cx))
        .unwrap();
    let _ = std::fs::remove_dir_all(root);
}

// ---- accessibility ----

/// The names and the focus order: the tree lints clean, and Tab visits the controls top to bottom.
#[gpui::test]
fn keyboard_a11y_lint_clean(cx: &mut TestAppContext) {
    let (host, cx) = open(cx);
    let tree = tree_now(cx);
    let lint = tree.lint();
    assert!(
        lint.is_empty(),
        "{:?}",
        lint.iter()
            .map(|v| (v.rule, v.node.clone()))
            .collect::<Vec<_>>()
    );
    let root = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|w, cx| root.focus(w, cx));
    let mut last = (f64::MIN, f64::MIN);
    let mut visited: Vec<String> = Vec::new();
    let mut first_id = None;
    let mut came_round = false;
    for step in 0..60 {
        press(cx, "tab");
        let tree = tree_now(cx);
        let Some(node) = tree.focused() else { break };
        let Some([x, y, _, h]) = node.bounds else {
            continue;
        };
        let centre = (y + h / 2.0, x);
        if first_id == Some(node.id) && step > 0 {
            came_round = true;
            break;
        }
        first_id.get_or_insert(node.id);
        visited.push(node.name().unwrap_or("-").to_owned());
        let same_line = (centre.0 - last.0).abs() <= 2.0;
        assert!(
            centre.0 > last.0 + 2.0 || (same_line && centre.1 > last.1),
            "stop {step} is not after the one before: {visited:?}"
        );
        last = centre;
    }
    assert!(
        came_round,
        "the whole section was walked ({} stops): {visited:?}",
        visited.len()
    );
    assert!(
        visited.iter().any(|n| n == "Voice & audio"),
        "the Voice & audio button is a stop: {visited:?}"
    );
}
