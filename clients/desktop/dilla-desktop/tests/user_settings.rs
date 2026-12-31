//! Task 16's parity, behaviour and keyboard tests for the user settings area (standard procedure S4-S6).
//!
//! - **Fixtures** (`parity/fixtures/user-settings/*.json`): every one parses, is named by its file, has a `-b` pair and a
//!   desktop window; [`parity_user_settings`] compares each with its web reference.
//! - **Behaviour** that needs no dillad lives with the pure models (`screens/user_settings/{draft,devices,keyboard}.rs`:
//!   `dirty_profile_draft_keep_editing_then_discard`; the table against the keymap is
//!   `keyboard_table_follows_the_registered_bindings` below); the two device flows (`remove_other_device_from_devices`,
//!   `sign_out_and_remove_leaves_account_and_group`) run against a real dillad in
//!   `dilla-client/tests/user_settings.rs`, where the client's calls are made (the app drives the same calls).
//! - **Keyboard**: the Profile form's tab order and the shortcuts table.

use std::path::PathBuf;
use std::time::Duration;

use dilla_client::testing::spec::ScreenFixture;
use dilla_desktop::router::UserSection;
use dilla_desktop::screens::FocusNext;
use dilla_desktop::screens::user_settings::UserSettings;
use dilla_desktop::screens::user_settings::keys::SHORTCUTS;
use dilla_desktop::screens::voice::keys::{self as voice_keys, VoiceKeys};
use dilla_desktop::slots::SlotCx;
use dilla_parity::Driver;
use gpui::{
    AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    TestAppContext, Window, div,
};

mod support;

#[path = "settings_redesign/support.rs"]
mod redesign;

const NAMES: [&str; 12] = [
    "appearance",
    "appearance-b",
    "devices",
    "devices-b",
    "devices-sign-out",
    "devices-sign-out-b",
    "keyboard",
    "keyboard-b",
    "profile",
    "profile-b",
    "profile-short-wide",
    "profile-short-wide-b",
];

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/user-settings")
        .join(format!("{name}.json"))
}

/// S3: each state group has fixture A at 1280x800 and a varied fixture B, both of the plan's desktop sizes (the one short,
/// wide state is 1440x600: the docs' 844x390 phone-landscape shot is out of scope, plan Global Constraints).
#[test]
fn fixtures_are_valid_named_by_their_file_and_paired() {
    for name in NAMES {
        let text =
            std::fs::read_to_string(fixture_path(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let f = ScreenFixture::parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(f.name, format!("user-settings/{name}"));
        assert!(f.route.starts_with("/settings/"), "{name}: {}", f.route);
        assert!(
            f.window.0 >= 1280 && f.window.1 >= 560,
            "{name}: {:?}",
            f.window
        );
        if let Some(a) = name.strip_suffix("-b") {
            assert!(NAMES.contains(&a), "{name} has no A fixture");
        } else {
            assert!(
                NAMES.contains(&format!("{name}-b").as_str()),
                "{name} has no B fixture"
            );
        }
    }
    // Fixture B differs from A in at least 3 ways (window, a second server, long text or a step).
    let a =
        ScreenFixture::parse(&std::fs::read_to_string(fixture_path("profile")).unwrap()).unwrap();
    let b =
        ScreenFixture::parse(&std::fs::read_to_string(fixture_path("profile-b")).unwrap()).unwrap();
    assert_ne!(a.window, b.window);
    assert_eq!(a.world.servers.len() + 1, b.world.servers.len());
    assert_ne!(a.world.people[0].bio, b.world.people[0].bio);
}

/// S4: one parity test per fixture, drawn in the settings host (Task 1b, since integration 3) against its reference, a
/// stored shot of the retired web client. The ones still parked (ruling R22) carry their measured numbers and causes.
macro_rules! parity {
    ($($test:ident => $name:literal $(, $why:literal)?);* $(;)?) => {$(
        #[test]
        // Every fixture of this list: the redesign's frame (plan 2026-12-17 Task 3) moves the shots. (An entry's own
        // `$why` would be a second ignore; Task 22 brings it back with the re-shot.)
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            ignore = "references are Linux and macOS only"
        )]
        fn $test() {
            let report = dilla_parity::screen::assert_screen(&fixture_path($name))
                .unwrap_or_else(|e| panic!("{} differs from its web reference: {e}", $name));
            assert!(report.text_lines > 0);
        }
    )*};
}

parity! {
    parity_user_settings_profile => "profile";
    parity_user_settings_profile_b => "profile-b";
    parity_user_settings_profile_short_wide => "profile-short-wide";
    parity_user_settings_profile_short_wide_b => "profile-short-wide-b";
    parity_user_settings_devices => "devices";
    parity_user_settings_devices_b => "devices-b";
    parity_user_settings_appearance => "appearance";
    parity_user_settings_appearance_b => "appearance-b";
}

/// Task 19b: Appearance at the compact density (`"density": "compact"` on the window, the setting left regular, as the
/// web shooter's `data-density` leaves it). A GPUI reference since desktop polish 1 (Jonas 2026-11-29): the copy pass's
/// "Self-service roles" in the settings list differs from the web frame's "Self-assignable roles".
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_user_settings_appearance_compact() {
    let report = dilla_parity::screen::assert_native_screen(
        &fixture_path("appearance-compact"),
        "user-settings-appearance-compact",
        |app| {
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("appearance-compact differs from its golden shot: {e}"));
    assert!(report.text_lines > 0);
}

/// A fixture of Settings › Profile's picture row, for the wire 9 GPUI-only references `native/user-settings-profile-picture`
/// (the picture set: Change and Remove), `-crop-dialog` (the crop dialog on a first picture: the circle's mask over a generated
/// landscape and the keyboard hint), `-crop-dialog-zoomed` (the same zoomed and panned from the keyboard, the focus ring on
/// the view) and `-profile-picture-error` (a failed save: the picture set, Remove shown, the danger line under the row).
fn picture_fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/user-settings")
        .join(format!("{name}.json"))
}

/// Gives the next Change a generated landscape, presses Change and waits for the dialog.
fn open_crop_dialog(app: &mut Driver) {
    let reply = app.request("picture-sim source");
    assert_eq!(reply, "ok", "picture-sim source: {reply}");
    app.click("profile-picture-change");
    app.wait_for("crop-save", Duration::from_secs(30));
    app.wait_idle();
}

/// The open dialog's chosen square and zoom: `<x> <y> <side> <zoom in tenths>`.
fn crop_now(app: &mut Driver) -> String {
    let reply = app.request("picture-sim crop");
    reply
        .strip_prefix("ok ")
        .unwrap_or_else(|| panic!("picture-sim crop: {reply}"))
        .to_owned()
}

/// The crop dialog in the running app, from the keyboard alone (review I1 of avatars Task 8): focus starts on the view, `=`
/// zooms and an arrow pans; Tab goes slider, Save, Cancel and wraps to the view; Escape closes. With the focus taken out of
/// the dialog (the pointer at rest, the window's root holding it) Tab comes back into it, the keys work again and Escape
/// still closes it.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "the automation build runs on Linux and macOS"
)]
fn crop_dialog_takes_the_keyboard_in_the_app() {
    let mut app = Driver::launch_fixture(&picture_fixture("crop-dialog"), None, &[]);
    open_crop_dialog(&mut app);
    assert_eq!(
        app.focused().as_deref(),
        Some("crop-view"),
        "focus starts on the view"
    );
    let start = crop_now(&mut app);
    app.press("equals");
    app.wait_idle();
    let zoomed = crop_now(&mut app);
    assert!(
        zoomed.ends_with(" 11"),
        "`=` zooms in a tenth: {start} -> {zoomed}"
    );
    app.press("right");
    app.wait_idle();
    let panned = crop_now(&mut app);
    assert_ne!(panned, zoomed, "an arrow pans");

    for stop in ["crop-zoom", "crop-save", "crop-cancel", "crop-view"] {
        app.press("tab");
        app.wait_idle();
        assert_eq!(app.focused().as_deref(), Some(stop), "Tab order");
    }
    app.press("escape");
    app.wait_idle();
    assert!(
        app.element("crop-save").is_none(),
        "Escape closed the dialog"
    );

    // The focus taken out: the window's root holds it, and Tab comes back to the view.
    open_crop_dialog(&mut app);
    app.rest();
    assert_eq!(app.focused().as_deref(), Some("app-root"));
    app.press("tab");
    app.wait_idle();
    assert_eq!(
        app.focused().as_deref(),
        Some("crop-view"),
        "Tab from the root"
    );
    let before = crop_now(&mut app);
    app.press("equals");
    app.wait_idle();
    assert_ne!(crop_now(&mut app), before, "`=` zooms again");
    app.rest();
    app.press("escape");
    app.wait_idle();
    assert!(
        app.element("crop-save").is_none(),
        "Escape from the root closed the dialog"
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_profile_picture() {
    dilla_parity::screen::assert_native_screen(
        &picture_fixture("profile-picture"),
        "user-settings-profile-picture",
        |app| {
            app.wait_for("profile-picture-remove", Duration::from_secs(60));
        },
    )
    .unwrap_or_else(|e| panic!("user-settings/profile-picture differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_crop_dialog() {
    dilla_parity::screen::assert_native_screen(
        &picture_fixture("crop-dialog"),
        "user-settings-crop-dialog",
        open_crop_dialog,
    )
    .unwrap_or_else(|e| panic!("user-settings/crop-dialog differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_crop_dialog_zoomed() {
    dilla_parity::screen::assert_native_screen_focused(
        &picture_fixture("crop-dialog"),
        "user-settings-crop-dialog-zoomed",
        |app| {
            open_crop_dialog(app);
            // The pointer at rest, then the keyboard alone: Tab to the view, zoom to 1.5 and pan to the sun.
            app.rest();
            app.press("tab");
            for key in ["equals"; 5]
                .into_iter()
                .chain(["right"; 6])
                .chain(["up"; 4])
            {
                app.press(key);
            }
            app.wait_idle();
            assert_eq!(app.focused().as_deref(), Some("crop-view"));
            assert!(crop_now(app).ends_with(" 15"), "zoom 1.5");
        },
    )
    .unwrap_or_else(|e| {
        panic!("user-settings/crop-dialog (zoomed) differs from its golden shot: {e}")
    });
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_profile_picture_error() {
    dilla_parity::screen::assert_native_screen(
        &picture_fixture("profile-picture"),
        "user-settings-profile-picture-error",
        |app| {
            let reply = app.request("picture-sim answer failed");
            assert_eq!(reply, "ok", "picture-sim answer: {reply}");
            open_crop_dialog(app);
            app.click("crop-save");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| {
        panic!("user-settings/profile-picture (error) differs from its golden shot: {e}")
    });
}

/// Settings → Sign-in (a GPUI-only reference, plan "Desktop docs screenshots" Task 2d): the password, the authenticator
/// app, one passkey and eight backup codes left, from the factors slice the fixture fills (`fixture::factors`); the
/// web's world has no reference of it.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_sign_in() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/user-settings/sign-in.json");
    let report = dilla_parity::screen::assert_native_screen(
        &fixture,
        "user-settings-sign-in",
        |app| {
            app.wait_for("signin-codes-make", Duration::from_secs(60));
        },
    )
    .unwrap_or_else(|e| {
        panic!(
            "user-settings/sign-in differs from its golden shot native/user-settings-sign-in: {e}"
        )
    });
    assert!(report.text_lines > 0);
}

/// The same section with "Recent changes".
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_changed_sign_in() {
    dilla_parity::screen::assert_native_screen(
        &fixture_path("sign-in-changes"),
        "user-settings-sign-in-changes",
        |app| {
            app.wait_for("signin-changes-devices", Duration::from_secs(60));
        },
    )
    .unwrap_or_else(|e| panic!("user-settings/sign-in-changes differs from its golden shot: {e}"));
}

/// "Confirm it is you" over it, before a change: on the passkey the account has, and after "Use a code instead".
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_sign_in_confirm() {
    for (golden, code) in [
        ("user-settings-sign-in-confirm", false),
        ("user-settings-sign-in-confirm-code", true),
    ] {
        dilla_parity::screen::assert_native_screen(&fixture_path("sign-in"), golden, |app| {
            app.wait_for("signin-codes-make", Duration::from_secs(60));
            app.click("signin-codes-make");
            app.wait_for("stepup-other-way", Duration::from_secs(10));
            if code {
                app.click("stepup-other-way");
                app.wait_for("stepup-code", Duration::from_secs(10));
            }
        })
        .unwrap_or_else(|e| panic!("{golden} differs from its golden shot: {e}"));
    }
}

/// Settings → Keyboard (`keyboard`, 1280x800, and `keyboard-b`): the shortcuts table with push to talk's row after Deafen
/// and Change on the three voice rows. GPUI references since desktop polish 1 (Jonas 2026-11-29): the web's table has no
/// rebinding.
macro_rules! native_keyboard {
    ($($test:ident => $name:literal);* $(;)?) => {$(
        #[test]
        // Both fixtures: the redesign's frame (plan 2026-12-17 Task 3) moves the shots.
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            ignore = "references are Linux and macOS only"
        )]
        fn $test() {
            let report = dilla_parity::screen::assert_native_screen(
                &fixture_path($name),
                concat!("user-settings-", $name),
                |_| {},
            )
            .unwrap_or_else(|e| {
                panic!(
                    "user-settings/{} differs from its golden shot native/user-settings-{}: {e}",
                    $name, $name
                )
            });
            assert!(report.text_lines > 0);
        }
    )*};
}

native_keyboard! {
    native_user_settings_keyboard => "keyboard";
    native_user_settings_keyboard_b => "keyboard-b";
}

/// Settings -> Privacy with two people blocked (a GPUI-only reference, batch 4): "Blocked people" with its note, and a row
/// each for Lin and Mira with Unblock.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_privacy_blocked() {
    let report = dilla_parity::screen::assert_native_screen(
        &fixture_path("privacy-blocked"),
        "user-settings-privacy-blocked",
        |app| {
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("user-settings/privacy-blocked differs from its golden shot: {e}"));
    assert!(report.text_lines > 0);
}

/// A window with the Profile section in it and Tab bound to the next focus, as the app's root does.
struct Host {
    view: gpui::Entity<UserSettings>,
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("host")
            .size_full()
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .child(self.view.clone())
    }
}

/// S6: Tab goes through the Profile form in its order: display name, status message, bio.
#[gpui::test]
fn keyboard_user_settings_focus_order(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let (host, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| {
            let mut v = UserSettings::new(window, cx);
            v.show(UserSection::Profile, SlotCx::default(), cx);
            v
        });
        Host { view }
    });
    cx.run_until_parked();
    let order = host.read_with(cx, |h, cx| h.view.read(cx).profile_focus_order(cx));
    assert_eq!(order.len(), 3);
    cx.update(|window, cx| order[0].focus(window, cx));
    for (i, want) in order.iter().enumerate().skip(1) {
        cx.simulate_keystrokes("tab");
        assert!(
            cx.update(|window, _| want.is_focused(window)),
            "Tab {i} should land on field {i} of display name, status message, bio"
        );
    }
}

/// S6: every shortcut of the Keyboard section is a distinct keystroke GPUI parses (the section's rows are tested against this
/// list in `keyboard_table_matches_bindings`).
#[test]
fn keyboard_user_settings_every_shortcut_is_a_keystroke() {
    assert_eq!(SHORTCUTS.len(), 12);
    for s in SHORTCUTS {
        let k = gpui::Keystroke::parse(s.keystroke).expect(s.keystroke);
        assert!(!k.key.is_empty(), "{}", s.keystroke);
    }
}

/// Every action Settings -> Keyboard lists has a registered binding (no exception list: Task 28 bound the last two, the
/// jump and the open DM's call, which this test used to allow as "expected missing" and so never caught). Review L m9:
/// each row's chord is bound to the row's own action, not just to some action (a later binding of the chord elsewhere
/// would otherwise satisfy it).
#[gpui::test]
fn keyboard_table_follows_the_registered_bindings(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    // The action each row names, by the row's `strings.rs` key. Escape closes a dialog or the settings frame through
    // their own key listeners, not a binding (`components::dialog`, `settings::frame`; `components.rs`'s
    // `dialog_traps_focus_and_escape_returns_it` holds it), so its row names none.
    let expected = |action: &str| -> Option<&'static str> {
        match action {
            "signalSettings.keyboard.search" | "signalSettings.keyboard.searchSlash" => {
                Some("dilla_search::OpenSearch")
            }
            "keyboard.searchChannelAction" => Some("dilla_search::OpenChannelSearch"),
            "signalSettings.keyboard.mute" => Some("dilla_voice::ToggleMute"),
            "signalSettings.keyboard.deafen" => Some("dilla_voice::ToggleDeafen"),
            "signalSettings.keyboard.close" => None,
            "signalSettings.keyboard.jump" => Some("dilla_shell::JumpToPresent"),
            "keyboard.dmCallAction" => Some("dilla_shell::CallOpenDm"),
            "signalSettings.keyboard.members" => Some("dilla_shell::ToggleMembers"),
            "signalSettings.keyboard.threads" => Some("dilla_shell::ToggleThreads"),
            "keyboard.jumpUnreadAction" => Some("message_log::JumpUnread"),
            "settingsRedesign.keyboard.openSettings" => Some("dilla_shell::OpenSettings"),
            other => panic!("{other}: a Settings -> Keyboard row this test does not know"),
        }
    };
    // Desktop polish 1 (D5): a voice row lists the key bound now. The table holds with the defaults, after mute and
    // deafen are rebound, and after they are reset.
    let rebound = VoiceKeys {
        mute: "ctrl-alt-f9".into(),
        deafen: "shift-f10".into(),
        ptt: None,
    };
    for keys in [VoiceKeys::default(), rebound, VoiceKeys::default()] {
        cx.update(|cx| voice_keys::sync(keys.clone(), cx));
        for s in SHORTCUTS {
            let Some(want) = expected(s.action) else {
                continue;
            };
            let keystroke = match s.voice {
                Some(action) => keys.get(action).unwrap().to_owned(),
                None if s.action == "settingsRedesign.keyboard.openSettings"
                    && cfg!(target_os = "macos") =>
                {
                    "cmd-,".to_owned()
                }
                None if s.action == "keyboard.searchChannelAction" && cfg!(target_os = "macos") => {
                    "cmd-f".to_owned()
                }
                None => s.keystroke.to_owned(),
            };
            let keystroke: &'static str = Box::leak(keystroke.into_boxed_str());
            let input = [gpui::Keystroke::parse(keystroke).unwrap()];
            let names: Vec<String> = cx.update(|cx| {
                cx.all_bindings_for_input(&input)
                    .iter()
                    .map(|b| b.action().name().to_owned())
                    .collect()
            });
            assert!(
                names.iter().any(|n| n == want),
                "{} ({keystroke}) is listed in Settings -> Keyboard but {want} is not bound to it: {names:?}",
                s.action,
            );
        }
    }
    // The rebound mute key was let go with the reset.
    let old = [gpui::Keystroke::parse("ctrl-alt-f9").unwrap()];
    assert!(cx.update(|cx| cx.all_bindings_for_input(&old).is_empty()));
}

/// Final review I3: every chord Settings -> Keyboard prints is bound as printed, on macOS (`⌘` is Cmd, `Ctrl` stays
/// Ctrl) and off it (`⌘` is Ctrl): a Mac user who presses ⌘⇧M as the table says is muted.
#[gpui::test]
fn every_printed_chord_is_bound_on_every_platform(cx: &mut TestAppContext) {
    use dilla_desktop::screens::user_settings::keyboard::platform_keys;
    cx.update(dilla_desktop::install);
    // A printed keycap as a GPUI keystroke part.
    let part = |cap: &str| -> String {
        match cap {
            "⌘" => "cmd".to_owned(),
            "⇧" => "shift".to_owned(),
            "⌥" => "alt".to_owned(),
            "Ctrl" => "ctrl".to_owned(),
            "Alt" => "alt".to_owned(),
            "Esc" => "escape".to_owned(),
            "Page Up" => "pageup".to_owned(),
            other => other.to_ascii_lowercase(),
        }
    };
    fn action_of(keystroke: &str, cx: &mut TestAppContext) -> Vec<String> {
        // `Keystroke::parse` takes a static source (its error keeps it): a test may leak a few short strings.
        let keystroke: &'static str = Box::leak(keystroke.to_owned().into_boxed_str());
        let input = [gpui::Keystroke::parse(keystroke).unwrap()];
        cx.update(|cx| {
            cx.all_bindings_for_input(&input)
                .iter()
                .map(|b| b.action().name().to_owned())
                .collect()
        })
    }
    for s in SHORTCUTS {
        // Open settings and Search this channel are one chord per OS (Cmd on macOS, Ctrl elsewhere): this platform's own.
        let per_os = match s.action {
            "settingsRedesign.keyboard.openSettings" => Some("cmd-,"),
            "keyboard.searchChannelAction" => Some("cmd-f"),
            _ => None,
        };
        let own = per_os
            .filter(|_| cfg!(target_os = "macos"))
            .unwrap_or(s.keystroke);
        let want = action_of(own, cx);
        if want.is_empty() {
            // Escape: the dialogs' own key listeners (see the test above).
            continue;
        }
        let chord = dilla_desktop::strings::t(s.chord);
        for apple in [true, false] {
            // One chord per OS (`shell::keys::settings_bindings`, `search::keys::channel_bindings`): the platform's own
            // printing is the one bound here.
            if per_os.is_some() && apple != cfg!(target_os = "macos") {
                continue;
            }
            let keystroke = platform_keys(chord, apple)
                .iter()
                .map(|c| part(c))
                .collect::<Vec<_>>()
                .join("-");
            let got = action_of(&keystroke, cx);
            assert!(
                want.iter().any(|w| got.contains(w)),
                "{} prints {chord} ({keystroke} {}), which is not bound to {want:?}: {got:?}",
                s.action,
                if apple { "on macOS" } else { "off macOS" },
            );
        }
    }
}

/// V4: the click on an option of either control shows it chosen at once in a window without a client: the density's
/// Compact, and Animations' "Reduce" (the motion pref's `On`; `local_motion`), each letting go of the option it replaces.
#[test]
fn appearance_compact_click_selects_compact() {
    let mut app = Driver::launch_fixture(&fixture_path("appearance-b"), None, &[]);
    app.wait_for("appearance-density-compact", Duration::from_secs(60));
    let chosen = |app: &mut Driver, label: &str| {
        app.a11y_tree()
            .nodes
            .iter()
            .find(|n| n.role == "RadioButton" && n.label.as_deref() == Some(label))
            .unwrap_or_else(|| panic!("no {label} option"))
            .toggled
            .as_deref()
            == Some("True")
    };
    assert!(chosen(&mut app, "Regular"), "Regular is chosen at first");
    app.click("appearance-density-compact");
    app.wait_idle();
    assert!(chosen(&mut app, "Compact"), "the click chose Compact");
    assert!(!chosen(&mut app, "Regular"), "Regular is let go");

    // Settings redesign Task 7: "Reduced motion" is "Animations" (Match system, Reduce, Full) over the same pref.
    let system = dilla_desktop::strings::t("settingsRedesign.appearance.animations.system");
    let on = dilla_desktop::strings::t("settingsRedesign.appearance.animations.reduce");
    assert!(chosen(&mut app, system), "system motion is chosen at first");
    app.click("appearance-motion-on");
    app.wait_idle();
    assert!(chosen(&mut app, on), "the click chose reduced motion");
    assert!(!chosen(&mut app, system), "system motion is let go");
}

/// V4, the live half: against a real dillad, the density a person chooses is written to the store
/// (`Profile::set_density`) and is still chosen after the client restarts and the Appearance section loads it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn appearance_density_saves_on_a_real_instance() {
    use dilla_client::state::profile::DensitySetting;
    use support::world;

    let host = tokio::task::spawn_blocking(|| world::start_host("v4-density", "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let ada = world::sign_up(&host, &invite, "ada", "Ada", "v4-density").await;
    let ada = tokio::task::spawn_blocking(move || {
        world::clear_session(&ada);
        ada
    })
    .await
    .unwrap();
    let within = Duration::from_secs(30);
    let client = world::start(&ada).await;
    client
        .profile()
        .set_density(DensitySetting::Compact)
        .await
        .unwrap()
        .unwrap();
    world::wait_for(&client, within, "Compact in the store", |s| {
        s.profile.density == DensitySetting::Compact
    })
    .await;

    drop(client);
    let client = world::start(&ada).await;
    client.profile().load_appearance().await.unwrap().unwrap();
    world::wait_for(&client, within, "Compact after the restart", |s| {
        s.profile.density == DensitySetting::Compact
    })
    .await;
}

/// GPUI-only references (`native/user-settings-devices-named`, `-sign-out-named`, the docs' Devices): this device names
/// itself as the native app does ("Dilla on <os>") and the sign-up device is "Ada's laptop" (`fixture::devices`); the web
/// references name the shooter's browser.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_devices_named() {
    dilla_parity::screen::assert_native_screen(
        &fixture_path("devices-named"),
        "user-settings-devices-named",
        |app| {
            app.wait_for("device-0-action", Duration::from_secs(60));
        },
    )
    .unwrap_or_else(|e| panic!("user-settings/devices-named differs from its golden shot: {e}"));
}

/// Settings -> Sync (GPUI-only references, Part C wave 2 Task 10): `sync-off` says sync is off on this device and offers
/// Turn on sync; `sync-on` says when it last synced (five minutes before the frozen clock) and offers Sync now. Both name
/// what stays on this device. The fixtures' sync facet (`fixture::sync`) sets the state.
macro_rules! native_sync {
    ($($test:ident => $name:literal);* $(;)?) => {$(
        #[test]
        // Both fixtures: the redesign's frame (plan 2026-12-17 Task 3) moves the shots.
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            ignore = "references are Linux and macOS only"
        )]
        fn $test() {
            let report = dilla_parity::screen::assert_native_screen(
                &fixture_path($name),
                concat!("user-settings-", $name),
                |app| {
                    app.wait_idle();
                },
            )
            .unwrap_or_else(|e| {
                panic!(
                    "user-settings/{} differs from its golden shot native/user-settings-{}: {e}",
                    $name, $name
                )
            });
            assert!(report.text_lines > 0);
        }
    )*};
}

native_sync! {
    native_user_settings_sync_off => "sync-off";
    native_user_settings_sync_on => "sync-on";
}

/// The sign-out dialog over the list, at both sizes. A GPUI reference since desktop polish 1 (Jonas 2026-11-29): the dialog
/// sits at 12 % and the recovery-key field has room over its label, which the web's frame does not.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_devices_sign_out() {
    dilla_parity::screen::assert_native_screen(
        &fixture_path("devices-sign-out"),
        "user-settings-devices-sign-out",
        |app| {
            app.wait_for("device-0-action", Duration::from_secs(60));
            app.click("device-0-action");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("user-settings/devices-sign-out differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_devices_sign_out_b() {
    dilla_parity::screen::assert_native_screen(
        &fixture_path("devices-sign-out-b"),
        "user-settings-devices-sign-out-b",
        |app| {
            app.wait_for("device-0-action", Duration::from_secs(60));
            app.click("device-0-action");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| {
        panic!("user-settings/devices-sign-out-b differs from its golden shot: {e}")
    });
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_devices_sign_out_named() {
    dilla_parity::screen::assert_native_screen(
        &fixture_path("devices-sign-out-named"),
        "user-settings-devices-sign-out-named",
        |app| {
            app.wait_for("device-0-action", Duration::from_secs(60));
            app.click("device-0-action");
        },
    )
    .unwrap_or_else(|e| {
        panic!("user-settings/devices-sign-out-named differs from its golden shot: {e}")
    });
}

/// #161 (D3, D7): Settings -> Keyboard's switch "Shortcuts work in other apps" is off by default; in a session without a
/// backend (the tests' headless one) it is disabled with the reason; each voice row says what became of its shortcut.
#[gpui::test]
fn the_system_wide_switch_says_why_and_what(cx: &mut TestAppContext) {
    use dilla_desktop::native::global_keys::{self, Registration, Unsupported};
    use dilla_desktop::screens::user_settings::keyboard::{global_reason, registration_note};
    cx.update(dilla_desktop::install);
    assert!(!cx.update(|cx| global_keys::on(cx)), "off by default");
    assert_eq!(
        cx.update(|cx| global_keys::support(cx)),
        Some(Err(Unsupported::NoBackend))
    );
    cx.update(|cx| global_keys::set_enabled(true, cx));
    assert!(!cx.update(|cx| global_keys::on(cx)), "disabled: stays off");
    assert_eq!(
        global_reason(Unsupported::NoBackend),
        "System-wide shortcuts aren’t available here"
    );
    assert_eq!(
        registration_note(&Registration::Assigned {
            trigger: "Ctrl+Shift+M".into()
        }),
        "In other apps: Ctrl+Shift+M. Change it in your system settings."
    );
    // macOS names where to allow Input Monitoring instead (Task 15 review I4).
    assert_eq!(
        registration_note(&Registration::NeedsPermission),
        if cfg!(target_os = "macos") {
            "Allow Dilla in System Settings → Privacy & Security → Input Monitoring"
        } else {
            "Waiting for your system’s permission"
        }
    );
    assert_eq!(
        registration_note(&Registration::Active),
        "Works in other apps"
    );
}

// ---- the profile picture row (avatars Task 7) ----------------------------------------------------------------------------

mod picture {
    use super::*;
    use dilla_desktop::screens::picture_flow::{self, Op, PictureOwner, TestPictures};
    use dilla_desktop_ui::components::crop_dialog::CropRect;
    use std::rc::Rc;

    /// A 40 x 20 PNG and a text file, in a directory of the test's own.
    pub(super) struct Files {
        pub png: PathBuf,
        pub text: PathBuf,
    }

    pub(super) fn files(tag: &str) -> Files {
        let dir = std::env::temp_dir().join(format!("dilla-picture-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("wide.png");
        image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 60, 90, 255]))
            .save(&png)
            .unwrap();
        let text = dir.join("notes.png.txt");
        std::fs::write(&text, b"this is not a picture").unwrap();
        Files { png, text }
    }

    pub(super) struct Opened {
        pub pictures: Rc<TestPictures>,
        pub wid: gpui::WindowId,
    }

    fn profile(cx: &mut TestAppContext) -> (Opened, &mut gpui::VisualTestContext) {
        profile_with(cx, SlotCx::default())
    }

    fn profile_with(
        cx: &mut TestAppContext,
        ctx: SlotCx,
    ) -> (Opened, &mut gpui::VisualTestContext) {
        cx.update(dilla_desktop::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_host, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                let mut v = UserSettings::new(window, cx);
                v.show(UserSection::Profile, ctx.clone(), cx);
                v
            });
            Host { view }
        });
        cx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
        let wid = cx.update(|window, _| window.window_handle().window_id());
        let pictures = Rc::new(TestPictures::default());
        cx.update(|_, cx| picture_flow::set_test_pictures(wid, pictures.clone(), cx));
        cx.run_until_parked();
        (Opened { pictures, wid }, cx)
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let at = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        cx.simulate_click(at.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    }

    /// Enter on the focused control: the key down, then the key up that activates a button.
    fn activate(cx: &mut gpui::VisualTestContext) {
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn settings_picture_row_change_opens_the_crop_dialog_and_save_calls_set_own(
        cx: &mut TestAppContext,
    ) {
        let files = files("save");
        let (o, cx) = profile(cx);
        assert!(cx.debug_bounds("profile-picture-change").is_some());
        assert!(
            cx.debug_bounds("profile-picture-remove").is_none(),
            "Remove shows only when a picture is set"
        );
        assert!(cx.debug_bounds("crop-save").is_none(), "no dialog yet");
        *o.pictures.picked.borrow_mut() = Some(files.png.clone());
        click(cx, "profile-picture-change");
        assert!(
            cx.debug_bounds("crop-save").is_some(),
            "the crop dialog opened"
        );
        assert!(cx.debug_bounds("crop-zoom").is_some());
        click(cx, "crop-save");
        // The largest centred square of 40 x 20: 20 wide, from x = 10.
        assert_eq!(
            *o.pictures.ops.borrow(),
            vec![Op::SetOwn {
                crop: CropRect {
                    x: 10,
                    y: 0,
                    side: 20
                },
                bytes: std::fs::metadata(&files.png).unwrap().len() as usize,
            }]
        );
        assert!(cx.debug_bounds("crop-save").is_none(), "the dialog closed");
        assert_eq!(
            cx.update(|_, cx| picture_flow::error_of(o.wid, PictureOwner::Me, cx)),
            None
        );
    }

    #[gpui::test]
    fn settings_picture_row_shows_the_refusal_line_for_a_text_file(cx: &mut TestAppContext) {
        let files = files("refuse");
        let (o, cx) = profile(cx);
        *o.pictures.picked.borrow_mut() = Some(files.text.clone());
        click(cx, "profile-picture-change");
        assert!(
            cx.debug_bounds("crop-save").is_none(),
            "no dialog for a text file"
        );
        assert_eq!(
            cx.update(|_, cx| picture_flow::error_of(o.wid, PictureOwner::Me, cx)),
            Some("avatar.error.format")
        );
        assert_eq!(
            dilla_desktop::strings::t("avatar.error.format"),
            "Use a PNG, JPEG, WebP or GIF image."
        );
        assert!(o.pictures.ops.borrow().is_empty());
    }

    #[gpui::test]
    fn a_failed_save_lands_on_the_row_s_line(cx: &mut TestAppContext) {
        let files = files("fail");
        let (o, cx) = profile(cx);
        o.pictures
            .answer
            .set(Err(dilla_client::features::avatars::AvatarError::Limit));
        *o.pictures.picked.borrow_mut() = Some(files.png.clone());
        click(cx, "profile-picture-change");
        click(cx, "crop-save");
        assert_eq!(
            cx.update(|_, cx| picture_flow::error_of(o.wid, PictureOwner::Me, cx)),
            Some("avatar.error.limit")
        );
    }

    /// The crop dialog is keyboard only: focus starts on the view (the zoom key reaches it), Tab goes slider, Save, Cancel,
    /// Enter on Save saves, Escape cancels.
    #[gpui::test]
    fn crop_dialog_is_keyboard_only(cx: &mut TestAppContext) {
        let files = files("keys");
        let (o, cx) = profile(cx);
        let open = |cx: &mut gpui::VisualTestContext| {
            *o.pictures.picked.borrow_mut() = Some(files.png.clone());
            click(cx, "profile-picture-change");
            assert!(cx.debug_bounds("crop-save").is_some(), "the dialog opened");
            cx.run_until_parked();
        };

        // Focus is on the view: two zoom steps; Tab to the slider, Tab to Save; Enter saves.
        open(cx);
        cx.simulate_keystrokes("= =");
        cx.simulate_keystrokes("tab tab");
        activate(cx);
        cx.run_until_parked();
        let ops = o.pictures.ops.borrow().clone();
        let [Op::SetOwn { crop, .. }] = ops.as_slice() else {
            panic!("Enter on Save saved once: {ops:?}");
        };
        assert_eq!(crop.side, 17, "zoom 1.2 of a 20 px square");
        assert!(crop.x + crop.side <= 40);
        assert!(cx.debug_bounds("crop-save").is_none(), "the dialog closed");

        // Three Tabs reach Cancel: Enter closes without saving.
        open(cx);
        cx.simulate_keystrokes("tab tab tab");
        activate(cx);
        cx.run_until_parked();
        assert_eq!(o.pictures.ops.borrow().len(), 1, "Cancel saves nothing");
        assert!(cx.debug_bounds("crop-save").is_none(), "Cancel closed it");

        // Escape cancels.
        open(cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("crop-save").is_none(), "Escape closed it");
        assert_eq!(o.pictures.ops.borrow().len(), 1);
    }

    /// Save closes the dialog at once; while the upload runs the row shows the progress line (and an error lands on the
    /// row's line afterwards).
    #[gpui::test]
    fn a_save_closes_the_dialog_and_the_row_shows_the_progress(cx: &mut TestAppContext) {
        let files = files("progress");
        let (o, cx) = profile(cx);
        o.pictures.hold.set(true);
        *o.pictures.picked.borrow_mut() = Some(files.png.clone());
        click(cx, "profile-picture-change");
        click(cx, "crop-save");
        assert!(
            cx.debug_bounds("crop-save").is_none(),
            "the dialog is closed while it saves"
        );
        assert!(
            cx.debug_bounds("picture-progress").is_some(),
            "the row shows the progress line"
        );
        assert_eq!(o.pictures.ops.borrow().len(), 1);
        o.pictures
            .answer
            .set(Err(dilla_client::features::avatars::AvatarError::Offline));
        cx.update(|_, cx| picture_flow::finish_held(o.wid, PictureOwner::Me, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("picture-progress").is_none());
        assert!(
            cx.debug_bounds("profile-picture-error").is_some(),
            "the failure is on the row's line"
        );
    }

    /// With a picture set Remove shows and calls `remove_own`; the client's save step is the row's progress.
    #[gpui::test]
    fn remove_on_the_profile_row_calls_remove_own(cx: &mut TestAppContext) {
        use dilla_client::state::avatars::{OwnPicture, PictureRef};
        let mut state = dilla_client::state::AppState::default();
        state.avatars.own = OwnPicture::Set(PictureRef {
            blob: [5; 32],
            animated: false,
            ready: false,
        });
        let ctx = SlotCx {
            state: std::sync::Arc::new(state),
            ..SlotCx::default()
        };
        let (o, cx) = profile_with(cx, ctx);
        assert!(cx.debug_bounds("picture-progress").is_none());
        click(cx, "profile-picture-remove");
        assert_eq!(*o.pictures.ops.borrow(), vec![Op::RemoveOwn]);
    }

    /// The client's own save step is the row's progress line.
    #[gpui::test]
    fn the_profile_row_shows_the_client_s_save_step(cx: &mut TestAppContext) {
        use dilla_client::state::avatars::{OwnPicture, SaveStep};
        let mut state = dilla_client::state::AppState::default();
        state.avatars.own = OwnPicture::Saving(SaveStep::Uploading);
        let ctx = SlotCx {
            state: std::sync::Arc::new(state),
            ..SlotCx::default()
        };
        let (_o, cx) = profile_with(cx, ctx);
        assert!(cx.debug_bounds("picture-progress").is_some());
        assert!(
            cx.debug_bounds("profile-picture-change").is_some(),
            "Change stays (disabled) while it saves"
        );
    }
}

// ---- settings redesign Task 22: the sections and states with no golden yet ----
//
// GPUI goldens under `native/`, made on Linux as every native golden is (TOLERANCES.md "macOS"): each stays ignored until
// its golden is blessed there, then its ignore goes.

fn redesign_native(name: &str, golden: &str, prepare: impl FnOnce(&mut Driver)) {
    dilla_parity::screen::assert_native_screen(&fixture_path(name), golden, |app| {
        app.wait_idle();
        prepare(app);
        app.wait_idle();
    })
    .unwrap_or_else(|e| panic!("native/{golden} differs from its golden shot: {e}"));
}

/// Types `query` into Search settings, found by its accessible name, as a person clicks it and types.
fn search_settings(app: &mut Driver, query: &str) {
    let name = dilla_desktop::strings::t("settingsRedesign.search.placeholder");
    let tree = app.a11y_tree();
    let field = tree
        .nodes
        .iter()
        .find(|n| n.name() == Some(name) || n.placeholder.as_deref() == Some(name))
        .and_then(|n| n.bounds)
        .expect("the Search settings field");
    app.click_at(
        (field[0] + field[2] / 2.0) as f32,
        (field[1] + field[3] / 2.0) as f32,
    );
    app.type_text("-", query);
}

/// About & updates (`docs/design/settings-redesign/shots/you-10-about.png`): the version, updates and startup rows.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_about() {
    redesign_native("about", "user-settings-about", |_| {});
}

/// Narrow width (`shots/states.png`, the narrow frame; `shots/you-01-profile.png` for the section): Profile at 800 wide,
/// under the frame's 860 breakpoint, so the narrow padding.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_profile_narrow() {
    redesign_native("profile-narrow", "user-settings-profile-narrow", |_| {});
}

/// Search results (`shots/states.png`, search): "ring" typed into Search settings, the nav listing the results under
/// their count.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_search_results() {
    redesign_native("search-results", "user-settings-search-results", |app| {
        search_settings(app, "ring");
    });
}

/// No results (`shots/states.png`, search): a query nothing matches, the nav saying so.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_search_empty() {
    redesign_native("search-empty", "user-settings-search-empty", |app| {
        search_settings(app, "zzqx");
    });
}

// ---- settings redesign Task 22b: the states sheet's loading, failed-save and in-call cells ----

/// The three fixtures hold their state: Devices with its list unread (and its read held open by the app), Voice with
/// its writes refused, and Voice with the viewer in a call in Lounge.
#[cfg(feature = "automation")]
#[test]
fn the_state_fixtures_hold_their_states() {
    use dilla_client::testing::spec::SettingsRead;
    use dilla_desktop::fixture::Fixture;
    let load = |name: &str| {
        Fixture::load(&fixture_path(name), None).unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let loading = load("devices-loading");
    assert_eq!(
        loading.spec.settings.as_ref().map(|s| s.loading.clone()),
        Some(vec![SettingsRead::Devices])
    );
    assert!(
        loading.state.profile.devices.is_empty(),
        "the list is unread"
    );
    assert!(!loading.state.profile.devices_loaded);
    // The app always knows its own device, so This device (and its Sign out) is drawn above the loading card.
    assert!(
        loading.state.account.device_id.is_some(),
        "this device is known while the list loads"
    );
    let failed = load("save-failed");
    assert!(
        failed
            .spec
            .settings
            .as_ref()
            .is_some_and(|s| s.refuse_voice_writes)
    );
    assert!(failed.route == dilla_desktop::router::Route::Settings(Some(UserSection::Voice)));
    let call = load("in-call");
    assert_eq!(
        call.spec.settings, None,
        "a call is the world's, not a settings state"
    );
    let lounge = call
        .state
        .voice
        .call
        .channel
        .expect("the viewer is in a call");
    assert_eq!(
        call.state.channel(lounge).map(|c| c.name.as_str()),
        Some("Lounge")
    );
}

/// Loading (`docs/design/settings-redesign/shots/states.png`, the "Loading" cell): You › Devices & sync while the list is
/// still being read: the loading card and its "Loading devices…" line. This device's row stays above it (README §9 in
/// the section: Sign out is always reachable).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_devices_loading() {
    redesign_native("devices-loading", "user-settings-devices-loading", |app| {
        let tree = app.a11y_tree();
        let sign_out = dilla_desktop::strings::t("workspace.signOut");
        assert!(
            tree.nodes
                .iter()
                .any(|n| n.role == "Button" && n.name() == Some(sign_out)),
            "this device's Sign out is drawn above the loading card"
        );
    });
}

/// A change that did not save (`shots/states.png`, the "A change that did not save" cell). The sheet's row is Link
/// previews, whose pref is local and cannot fail, so the app never draws it failed; Voice & audio's "Set sensitivity
/// automatically", in the first screen, stands in, its write refused by the fixture: the switch snaps back, the hint reads
/// "Couldn't save that. It is back to on." in `--danger`, and Try again sits before the switch.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_save_failed() {
    redesign_native("save-failed", "user-settings-save-failed", |app| {
        app.click("voice-auto-switch");
    });
}

/// In a call (`shots/states.png`, the "In a call" cell; METRICS.md §1 "Return to call bar"): Voice & audio with the
/// viewer in Lounge: the bar above the section title, and the microphone test off with its reason.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_in_call() {
    redesign_native("in-call", "user-settings-in-call", |_| {});
}

/// The three dialogs that take the recovery key, while the recovery data on the instance is not this account's
/// (boards S09 to S12): no field, the reason, and the confirming button unavailable.
mod key_dialogs {
    use std::rc::Rc;
    use std::sync::Arc;

    use dilla_client::state::account::{SyncState, SyncStatus};
    use dilla_client::state::profile::DeviceEntry;
    use dilla_client::state::{AppState, DeviceId, UserId};
    use dilla_desktop::router::UserSection;
    use dilla_desktop::screens::shell::Clock;
    use dilla_desktop::screens::user_settings::UserSettings;
    use dilla_desktop::screens::user_settings::section::{
        ProfileCall, TestProfile, set_test_profile,
    };
    use dilla_desktop::slots::SlotCx;
    use dilla_desktop::strings::{t, tf};
    use dilla_parity::a11y::{Node, Tree};
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use crate::redesign::{centre_of, click_node, tree_now, user_view};

    const NOW: u64 = 1_800_000_000;
    const OWN: DeviceId = DeviceId([0xd3; 16]);
    const LAPTOP: DeviceId = DeviceId([0x8b; 16]);
    const KIOSK: DeviceId = DeviceId([0x5c; 16]);

    fn state(mismatched: bool) -> AppState {
        let mut s = AppState::default();
        s.account.username = "ada".into();
        s.account.user_id = Some(UserId([3; 16]));
        s.account.device_id = Some(OWN);
        s.account.sync = SyncState {
            status: SyncStatus::Off,
            checked: true,
        };
        s.profile.devices = [
            (OWN, "Ulmtop", true, true),
            (LAPTOP, "Laptop", true, false),
            (KIOSK, "Kiosk", false, false),
        ]
        .into_iter()
        .map(|(id, label, listed, own)| DeviceEntry {
            id,
            tier: 1,
            signer_tier: 1,
            last_seen: NOW,
            revoked_at: None,
            label: Some(label.to_owned()),
            listed,
            own,
        })
        .collect();
        s.profile.root_mismatch = mismatched;
        s.diagnostics.instance_name = Some("home".into());
        s
    }

    fn reason() -> String {
        tf("devices.rootMismatch", &[("instance", "home")])
    }

    /// Which of the three dialogs, and how it is opened and named.
    #[derive(Clone, Copy, Debug)]
    enum Which {
        Remove,
        SignOut,
        Sync,
    }

    /// The dialogs that open the recovery root, which the instance may hold another account's of. Turning sync on opens
    /// the state object only.
    const NEED_ROOT: [Which; 2] = [Which::Remove, Which::SignOut];

    impl Which {
        fn title(self) -> &'static str {
            match self {
                Which::Remove => t("devices.revokeTitle"),
                Which::SignOut => t("devices.signOutTitle"),
                Which::Sync => t("sync.turnOn"),
            }
        }

        fn confirm(self) -> &'static str {
            match self {
                Which::Remove => t("devices.confirmRevoke"),
                Which::SignOut => t("devices.confirmSignOut"),
                Which::Sync => t("sync.turnOn"),
            }
        }

        fn open(self, vcx: &mut VisualTestContext) {
            match self {
                // The lower "Remove" is the listed laptop's row (the kiosk's id sorts first).
                Which::Remove => click_remove(vcx, true),
                Which::SignOut => click_node(vcx, "Button", t("workspace.signOut")),
                Which::Sync => click_node(vcx, "Button", t("sync.turnOn")),
            }
        }
    }

    /// Clicks the lower or the upper of the two rows' "Remove".
    fn click_remove(vcx: &mut VisualTestContext, lower: bool) {
        let tree = tree_now(vcx);
        let mut rows: Vec<_> = tree
            .nodes
            .iter()
            .filter(|n| n.role == "Button" && n.name() == Some(t("devices.revoke")))
            .collect();
        rows.sort_by(|a, b| {
            a.bounds
                .map(|b| b[1])
                .partial_cmp(&b.bounds.map(|b| b[1]))
                .unwrap()
        });
        let row = if lower { rows.last() } else { rows.first() };
        let (x, y) = centre_of(row.expect("a Remove button"));
        vcx.simulate_click(
            gpui::point(gpui::px(x), gpui::px(y)),
            gpui::Modifiers::none(),
        );
        vcx.run_until_parked();
    }

    fn open(
        cx: &mut TestAppContext,
        mismatched: bool,
    ) -> (
        Entity<UserSettings>,
        &mut VisualTestContext,
        Rc<TestProfile>,
    ) {
        let (view, vcx) = user_view(cx, UserSection::Devices, state(mismatched), NOW);
        let test = Rc::new(TestProfile::default());
        {
            let test = test.clone();
            vcx.update(move |window, cx| {
                set_test_profile(window.window_handle().window_id(), test, cx)
            });
        }
        (view, vcx, test)
    }

    fn show(view: &Entity<UserSettings>, vcx: &mut VisualTestContext, mismatched: bool) {
        view.update(vcx, |v, cx| {
            let ctx = SlotCx {
                state: Arc::new(state(mismatched)),
                clock: Clock::Fixed {
                    now: NOW,
                    utc: true,
                },
                ..SlotCx::default()
            };
            v.show(UserSection::Devices, ctx, cx);
            cx.notify();
        });
        vcx.run_until_parked();
    }

    /// The nodes under the dialog named `title`.
    fn inside<'a>(tree: &'a Tree, title: &str) -> Vec<&'a Node> {
        let dialog = tree
            .find("Dialog", title)
            .unwrap_or_else(|| panic!("a dialog named {title:?}"));
        let mut under = dialog.children.clone();
        let mut found = Vec::new();
        while let Some(id) = under.pop() {
            if let Some(node) = tree.nodes.iter().find(|n| n.id == id) {
                under.extend(node.children.iter().copied());
                found.push(node);
            }
        }
        found
    }

    fn button<'a>(nodes: &[&'a Node], name: &str) -> &'a Node {
        nodes
            .iter()
            .find(|n| n.role == "Button" && n.name() == Some(name))
            .unwrap_or_else(|| panic!("a button named {name:?}"))
    }

    fn has_field(nodes: &[&Node]) -> bool {
        nodes.iter().any(|n| n.role == "TextInput")
    }

    fn says_the_reason(nodes: &[&Node]) -> bool {
        nodes.iter().any(|n| n.name() == Some(reason().as_str()))
    }

    fn press(vcx: &mut VisualTestContext, key: &'static str) {
        vcx.simulate_keystrokes(key);
        vcx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).expect("a key"),
        });
        vcx.run_until_parked();
    }

    /// The dialog that cannot take a key: the reason, no field, Close focused, and a confirming button that is shown
    /// and does nothing.
    fn assert_cannot_work(vcx: &mut VisualTestContext, which: Which) {
        let tree = tree_now(vcx);
        let nodes = inside(&tree, which.title());
        assert!(!has_field(&nodes), "{which:?}: a key field");
        assert!(says_the_reason(&nodes), "{which:?}: the reason");
        // The window's announcer reads it; the box itself is silent.
        assert!(
            !nodes.iter().any(|n| n.role == "Alert"),
            "{which:?}: an alert of its own"
        );
        assert!(button(&nodes, t("dialog.close")).focus, "{which:?}: Close");
        assert!(
            button(&nodes, which.confirm()).disabled,
            "{which:?}: unavailable"
        );
    }

    #[gpui::test]
    fn no_key_field_while_the_recovery_data_is_not_ours(cx: &mut TestAppContext) {
        for which in NEED_ROOT {
            let (view, vcx, test) = open(cx, true);
            which.open(vcx);
            assert_cannot_work(vcx, which);
            // By the keyboard: Enter closes from Close; Tab reaches the button, where Enter and a click send nothing.
            press(vcx, "enter");
            let tree = tree_now(vcx);
            assert!(
                tree.find("Dialog", which.title()).is_none(),
                "{which:?}: Enter on Close closes"
            );
            which.open(vcx);
            vcx.simulate_keystrokes("tab");
            vcx.run_until_parked();
            let tree = tree_now(vcx);
            let nodes = inside(&tree, which.title());
            let confirm = button(&nodes, which.confirm());
            assert!(confirm.focus, "{which:?}: Tab reaches it");
            let (x, y) = centre_of(confirm);
            press(vcx, "enter");
            vcx.simulate_click(
                gpui::point(gpui::px(x), gpui::px(y)),
                gpui::Modifiers::none(),
            );
            vcx.run_until_parked();
            let tree = tree_now(vcx);
            let nodes = inside(&tree, which.title());
            assert!(!has_field(&nodes), "{which:?}: still no field, still open");
            assert!(
                test.calls
                    .borrow()
                    .iter()
                    .all(|c| matches!(c, ProfileCall::RefreshDevices)),
                "{which:?}: nothing was sent"
            );
            // The press reached no send at all: it left no error to show up with the field.
            show(&view, vcx, false);
            let tree = tree_now(vcx);
            let nodes = inside(&tree, which.title());
            assert!(has_field(&nodes), "{which:?}");
            assert!(
                !nodes
                    .iter()
                    .any(|n| n.role == "Alert" || n.name() == Some(t("signin.error.keyLength"))),
                "{which:?}: no error waits"
            );
        }
    }

    #[gpui::test]
    fn the_field_comes_back_when_the_data_is_right_again(cx: &mut TestAppContext) {
        for which in NEED_ROOT {
            let (view, vcx, _test) = open(cx, false);
            which.open(vcx);
            vcx.simulate_input("K7QF");
            vcx.run_until_parked();
            let tree = tree_now(vcx);
            assert!(has_field(&inside(&tree, which.title())), "{which:?}");

            show(&view, vcx, true);
            assert_cannot_work(vcx, which);

            show(&view, vcx, false);
            let tree = tree_now(vcx);
            let nodes = inside(&tree, which.title());
            assert!(!says_the_reason(&nodes), "{which:?}: the reason is gone");
            let field = nodes
                .iter()
                .find(|n| n.role == "TextInput")
                .unwrap_or_else(|| panic!("{which:?}: the field"));
            assert!(field.focus, "{which:?}: with the focus");
            assert!(
                field.value.as_deref().unwrap_or("").is_empty(),
                "{which:?}: what was typed is gone"
            );
        }
    }

    /// The right key turns sync on whatever root the instance holds, so this dialog asks for it, also when the state
    /// turns under it.
    #[gpui::test]
    fn turning_sync_on_asks_for_the_key_whatever_the_stored_root(cx: &mut TestAppContext) {
        for mismatched in [true, false] {
            let (view, vcx, _test) = open(cx, mismatched);
            Which::Sync.open(vcx);
            vcx.simulate_input("K7QF");
            vcx.run_until_parked();
            show(&view, vcx, true);
            let tree = tree_now(vcx);
            let nodes = inside(&tree, Which::Sync.title());
            assert!(!says_the_reason(&nodes), "no reason in the dialog");
            let field = nodes
                .iter()
                .find(|n| n.role == "TextInput")
                .expect("the field");
            assert!(field.focus);
            assert!(
                field
                    .value
                    .as_deref()
                    .is_some_and(|v| v.starts_with("K7QF")),
                "what was typed stays: {:?}",
                field.value
            );
        }
    }

    #[gpui::test]
    fn an_unlisted_device_is_still_removed_without_a_key(cx: &mut TestAppContext) {
        let (_view, vcx, _test) = open(cx, true);
        click_remove(vcx, false);
        let tree = tree_now(vcx);
        let dialog = tree
            .find("AlertDialog", t("devices.removeUnlistedTitle"))
            .expect("the plain removal");
        let mut under = dialog.children.clone();
        let mut confirm = None;
        while let Some(id) = under.pop() {
            if let Some(node) = tree.nodes.iter().find(|n| n.id == id) {
                under.extend(node.children.iter().copied());
                assert_ne!(node.role, "TextInput", "no key is asked for");
                if node.role == "Button" && node.name() == Some(t("devices.confirmRevoke")) {
                    confirm = Some(node);
                }
            }
        }
        let confirm = confirm.expect("its Remove");
        assert!(!confirm.disabled);
        // What it sends without a key is `dilla-client`'s own test against a host.
    }
}

// ---- the Host side (moderation plan Task 1.4) ----

/// The third side of the settings, for the people who run the host. It is on show while the host says so
/// (`AppState::reports.host_admin`) and at no other time.
#[cfg(feature = "automation")]
mod host_side {
    use std::cell::RefCell;
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::Arc;

    use dilla_client::state::AppState;
    use dilla_desktop::app::{AppView, Launch};
    use dilla_desktop::edit_state::{Flags, Section};
    use dilla_desktop::router::{HostSection, Route, UserSection};
    use dilla_desktop::screens::settings_host::{
        self, Dest, SettingsEvent, SettingsWorkspace, UserSettingsHost,
    };
    use dilla_desktop::slots::{SectionId, SlotCx};
    use dilla_desktop::strings::t;
    use dilla_desktop_ui::components::settings::nav::Audience;
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::redesign::{COMMUNITY, centre_of, click_node, managed_state, says, tree_now};

    const REPORTS: SectionId = SectionId::Host(HostSection::Reports);

    /// The owner of Midgard, who runs the host or not.
    fn person(host_admin: bool) -> AppState {
        let mut s = managed_state(COMMUNITY);
        s.account.username = "ada".into();
        s.diagnostics.instance_name = Some("dilla.example".into());
        s.reports.host_admin = host_admin;
        s
    }

    type Routes = Rc<RefCell<Vec<Route>>>;

    /// The user settings over `state`, opened over Midgard, with the routes they ask for.
    fn settings(
        cx: &mut TestAppContext,
        state: AppState,
    ) -> (Entity<UserSettingsHost>, &mut VisualTestContext, Routes) {
        cx.update(dilla_desktop::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let ctx = SlotCx {
            state: Arc::new(state),
            ..SlotCx::default()
        };
        let (host, vcx) = cx.add_window_view(|_, cx| {
            let mut h = UserSettingsHost::new(Some(UserSection::Appearance), None, ctx, cx);
            h.set_opened_over(Some(COMMUNITY));
            h
        });
        vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
        let routes = Routes::default();
        let log = routes.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&host, move |_, SettingsEvent::Navigate(route), _| {
                log.borrow_mut().push(route.clone());
            })
            .detach();
        });
        vcx.run_until_parked();
        (host, vcx, routes)
    }

    /// The app's shell over a server of the viewer's, who runs the host or not.
    fn app(cx: &mut TestAppContext, host_admin: bool) -> (Entity<AppView>, &mut VisualTestContext) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../parity/fixtures/shell/channel-view.json");
        let mut loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the fixture");
        loaded.state.reports.host_admin = host_admin;
        cx.update(dilla_desktop::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (app, vcx) =
            cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
        vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
        vcx.run_until_parked();
        (app, vcx)
    }

    fn open(app: &Entity<AppView>, vcx: &mut VisualTestContext, route: &Route) {
        app.update_in(vcx, |a, window, cx| a.open_route(route, window, cx));
        vcx.run_until_parked();
    }

    fn user_host(app: &Entity<AppView>, vcx: &mut VisualTestContext) -> Entity<UserSettingsHost> {
        app.read_with(vcx, |a, _| a.settings_host())
            .expect("the user settings show")
            .0
    }

    /// The names of the tabs drawn, the chosen one in brackets.
    fn tabs(vcx: &mut VisualTestContext) -> String {
        let tree = tree_now(vcx);
        tree.nodes
            .iter()
            .filter(|n| n.role == "Tab")
            .map(|n| match (n.name().unwrap_or_default(), n.selected) {
                (name, Some(true)) => format!("[{name}]"),
                (name, _) => name.to_owned(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn links(vcx: &mut VisualTestContext) -> Vec<String> {
        let tree = tree_now(vcx);
        tree.nodes
            .iter()
            .filter(|n| n.role == "Link")
            .filter_map(|n| n.name().map(str::to_owned))
            .collect()
    }

    fn shown(host: &Entity<UserSettingsHost>, vcx: &mut VisualTestContext) -> SectionId {
        host.read_with(vcx, |h, _| h.shown())
    }

    fn set_flag(host: &Entity<UserSettingsHost>, vcx: &mut VisualTestContext, on: bool) {
        host.update(vcx, |h, cx| h.set_state(Arc::new(person(on)), cx));
        vcx.run_until_parked();
    }

    fn press(vcx: &mut VisualTestContext, key: &'static str) {
        vcx.simulate_keystrokes(key);
        vcx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).expect("a key"),
        });
        vcx.run_until_parked();
    }

    fn focused(vcx: &mut VisualTestContext) -> Option<String> {
        tree_now(vcx)
            .focused()
            .and_then(|n| n.name().map(str::to_owned))
    }

    fn announced(vcx: &mut VisualTestContext) -> Option<String> {
        vcx.update(|window, cx| {
            dilla_desktop_ui::a11y::last_announcement(window, cx).map(|s| s.to_string())
        })
    }

    /// The focus is on something that is drawn, or on the settings themselves: Tab goes on from there.
    fn focus_is_in(vcx: &mut VisualTestContext, host: &Entity<UserSettingsHost>) {
        let root = host.read_with(vcx, gpui::Focusable::focus_handle);
        assert!(
            vcx.update(|window, cx| root.contains_focused(window, cx)),
            "the keyboard is still in the settings"
        );
    }

    /// Types in the server's name: an unsaved draft in a server's settings.
    fn type_a_server_name(vcx: &mut VisualTestContext) {
        let tree = tree_now(vcx);
        let name = tree
            .nodes
            .iter()
            .find(|n| n.role == "TextInput" && n.name() == Some(t("admin.overview.name")))
            .expect("the server's name field");
        let (x, y) = centre_of(name);
        vcx.simulate_click(
            gpui::point(gpui::px(x), gpui::px(y)),
            gpui::Modifiers::none(),
        );
        vcx.simulate_input(" draft");
        vcx.run_until_parked();
    }

    struct Draft(Rc<RefCell<usize>>);
    impl Section for Draft {
        fn save(&mut self) -> bool {
            true
        }
        fn reset(&mut self) {
            *self.0.borrow_mut() += 1;
        }
    }

    /// An unsaved draft in the open section; the number counts its resets.
    fn draft(ws: &SettingsWorkspace) -> Rc<RefCell<usize>> {
        let resets = Rc::new(RefCell::new(0));
        ws.borrow_mut().attach(Box::new(Draft(resets.clone())));
        ws.borrow_mut().publish(Flags {
            dirty: true,
            busy: false,
            can_save: true,
        });
        resets
    }

    #[gpui::test]
    fn the_host_tab_is_there_only_for_people_who_run_the_host(cx: &mut TestAppContext) {
        let (host, vcx, _) = settings(cx, person(false));
        assert_eq!(tabs(vcx), "[You] Server");
        // It comes with the flag, and does not move the person.
        set_flag(&host, vcx, true);
        assert_eq!(tabs(vcx), "[You] Server Host");
        assert_eq!(shown(&host, vcx), SectionId::User(UserSection::Appearance));
        set_flag(&host, vcx, false);
        assert_eq!(tabs(vcx), "[You] Server");

        // The server's settings have the same three sides.
        for (admin, want) in [(true, "You [Server] Host"), (false, "You [Server]")] {
            let (app, vcx) = app(cx, admin);
            open(&app, vcx, &Route::Settings(None));
            click_node(vcx, "Tab", "Server");
            assert_eq!(
                app.read_with(vcx, |a, _| a.screen_name()),
                "server-settings"
            );
            assert_eq!(tabs(vcx), want);
        }
    }

    /// The side as the boards draw it (q02): the host's name, one group with one entry, the page's head; no version line.
    #[gpui::test]
    fn the_host_side_shows_the_hosts_own_nav(cx: &mut TestAppContext) {
        let (host, vcx, routes) = settings(cx, person(true));
        click_node(vcx, "Tab", "Host");
        assert_eq!(shown(&host, vcx), REPORTS);
        assert_eq!(
            *routes.borrow(),
            [Route::HostSettings(HostSection::Reports)]
        );
        assert_eq!(tabs(vcx), "You Server [Host]");
        assert_eq!(links(vcx), ["Reports"]);
        assert!(vcx.debug_bounds("settings-identity-host").is_some());
        assert!(vcx.debug_bounds("settings-version").is_none());
        let tree = tree_now(vcx);
        assert!(says(&tree, t("settingsRedesign.host.reports.intro")));
        assert!(tree.find("Heading", "Reports").is_some());

        // Back on You, the section that was open.
        click_node(vcx, "Tab", "You");
        assert_eq!(shown(&host, vcx), SectionId::User(UserSection::Appearance));
        assert!(vcx.debug_bounds("settings-identity-person").is_some());
    }

    /// Between two sides of one view the focus stays on the tab that was pressed.
    #[gpui::test]
    fn the_host_side_opens_with_keys_alone(cx: &mut TestAppContext) {
        let (host, vcx, _) = settings(cx, person(true));
        press(vcx, "tab");
        press(vcx, "left");
        press(vcx, "enter");
        assert_eq!(shown(&host, vcx), REPORTS);
        assert_eq!(focused(vcx).as_deref(), Some("Host"));
        // Then the search and the nav's one entry, and Escape closes.
        press(vcx, "tab");
        press(vcx, "tab");
        assert_eq!(focused(vcx).as_deref(), Some("Reports"));
    }

    #[gpui::test]
    fn the_reports_row_says_how_many_are_open(cx: &mut TestAppContext) {
        let (host, vcx, _) = settings(cx, person(true));
        host.update(vcx, |h, cx| h.request(Dest::Section(REPORTS), cx));
        vcx.run_until_parked();
        let set = |vcx: &mut VisualTestContext, n| {
            vcx.update(|window, cx| settings_host::set_open_reports(n, window, cx));
            vcx.run_until_parked();
        };
        assert_eq!(links(vcx), ["Reports"], "nothing was read yet");
        set(vcx, Some(9));
        assert_eq!(links(vcx), ["Reports, 9 open"]);
        assert!(vcx.debug_bounds("nav-count-host:reports").is_some());
        // None open: no number on the row (q02).
        set(vcx, Some(0));
        assert_eq!(links(vcx), ["Reports"]);
        set(vcx, Some(9));
        // The count goes with the page.
        for away in [Dest::Audience(Audience::You), Dest::Section(REPORTS)] {
            host.update(vcx, |h, cx| h.request(away, cx));
            vcx.run_until_parked();
        }
        assert_eq!(links(vcx), ["Reports"]);
        // A page that answers after the side closed leaves nothing behind.
        host.update(vcx, |h, cx| h.request(Dest::Audience(Audience::You), cx));
        set(vcx, Some(4));
        host.update(vcx, |h, cx| h.request(Dest::Section(REPORTS), cx));
        vcx.run_until_parked();
        assert_eq!(links(vcx), ["Reports"]);
    }

    #[gpui::test]
    fn losing_the_flag_leaves_the_host_side(cx: &mut TestAppContext) {
        let (host, vcx, routes) = settings(cx, person(true));
        click_node(vcx, "Tab", "Host");
        vcx.update(|window, cx| settings_host::set_open_reports(Some(9), window, cx));
        vcx.run_until_parked();
        press(vcx, "tab");
        press(vcx, "tab");
        assert_eq!(focused(vcx).as_deref(), Some("Reports, 9 open"));
        set_flag(&host, vcx, false);
        assert_eq!(shown(&host, vcx), SectionId::User(UserSection::Appearance));
        assert_eq!(
            routes.borrow().last(),
            Some(&Route::Settings(Some(UserSection::Appearance)))
        );
        assert_eq!(tabs(vcx), "[You] Server");
        let tree = tree_now(vcx);
        assert!(
            !tree
                .nodes
                .iter()
                .any(|n| n.name().is_some_and(|l| l.contains("eport"))),
            "no trace of the reports"
        );
        assert!(!tree.nodes.iter().any(|n| n.role == "Alert"), "no error");
        // The settings say what a server's say when the access there changed, and a reader hears it.
        assert_eq!(
            announced(vcx).as_deref(),
            Some(t("settingsRedesign.access.changed"))
        );
        assert!(says(&tree, t("settingsRedesign.access.changed")));
        // The focus was on the row that went.
        focus_is_in(vcx, &host);
        // The next section takes the line away.
        host.update(vcx, |h, cx| {
            h.request(Dest::Section(SectionId::User(UserSection::Keyboard)), cx)
        });
        vcx.run_until_parked();
        assert!(!says(&tree_now(vcx), t("settingsRedesign.access.changed")));
        // The flag that comes back moves nobody, and the count is gone.
        set_flag(&host, vcx, true);
        assert_eq!(shown(&host, vcx), SectionId::User(UserSection::Keyboard));
        click_node(vcx, "Tab", "Host");
        assert_eq!(links(vcx), ["Reports"]);
    }

    /// With the keyboard on the Host tab, not chosen, when it goes: the focus moves to the chosen tab, on both hosts.
    #[gpui::test]
    fn the_focus_of_a_tab_that_goes_moves_to_the_chosen_one(cx: &mut TestAppContext) {
        let (host, vcx, _) = settings(cx, person(true));
        press(vcx, "tab");
        press(vcx, "left");
        assert_eq!(focused(vcx).as_deref(), Some("Host"));
        set_flag(&host, vcx, false);
        assert_eq!(focused(vcx).as_deref(), Some("You"));

        let (app, vcx) = app(cx, true);
        open(&app, vcx, &Route::Settings(None));
        click_node(vcx, "Tab", "Server");
        press(vcx, "right");
        assert_eq!(focused(vcx).as_deref(), Some("Host"));
        let view = app
            .read_with(vcx, |a, _| a.server_settings())
            .expect("the server's settings")
            .0;
        let mut state = app
            .read_with(vcx, |a, _| a.shell())
            .expect("the shell")
            .read_with(vcx, |s, _| (*s.slot_cx().state).clone());
        state.reports.host_admin = false;
        view.update(vcx, |v, cx| v.set_state(Arc::new(state), cx));
        vcx.run_until_parked();
        assert_eq!(tabs(vcx), "You [Server]");
        assert_eq!(focused(vcx).as_deref(), Some("Server"));
    }

    /// With a search typed. (With a note typed: `host_reports`, `losing_the_flag_takes_the_note_and_its_question`.)
    #[gpui::test]
    fn losing_the_flag_takes_the_result_of_a_search(cx: &mut TestAppContext) {
        let (host, vcx, _) = settings(cx, person(true));
        host.update(vcx, |h, cx| h.request(Dest::Section(REPORTS), cx));
        press(vcx, "tab");
        press(vcx, "tab");
        vcx.simulate_input("reports");
        vcx.run_until_parked();
        assert_eq!(links(vcx).len(), 1);
        set_flag(&host, vcx, false);
        assert!(links(vcx).is_empty(), "the result went too");
        assert_eq!(
            host.read_with(vcx, |h, _| h.search_query().to_owned()),
            "reports"
        );
        focus_is_in(vcx, &host);
    }

    /// A way to the Host side that was waiting behind the question when the flag went leads nowhere.
    #[gpui::test]
    fn a_waiting_way_to_the_host_side_goes_with_the_flag(cx: &mut TestAppContext) {
        let (host, vcx, routes) = settings(cx, person(true));
        let ws = host.read_with(vcx, |h, _| h.workspace());
        draft(&ws);
        click_node(vcx, "Tab", "Host");
        assert!(ws.borrow().prompt_open());
        set_flag(&host, vcx, false);
        assert!(
            ws.borrow().prompt_open(),
            "the draft on You is the person's"
        );
        host.update(vcx, |h, cx| h.discard(cx));
        vcx.run_until_parked();
        assert_eq!(shown(&host, vcx), SectionId::User(UserSection::Appearance));
        assert!(routes.borrow().is_empty());
    }

    #[gpui::test]
    fn unsaved_changes_are_asked_about_before_the_host_side_opens(cx: &mut TestAppContext) {
        // From You.
        let (host, vcx, _) = settings(cx, person(true));
        let ws = host.read_with(vcx, |h, _| h.workspace());
        let resets = draft(&ws);
        click_node(vcx, "Tab", "Host");
        assert!(ws.borrow().prompt_open());
        assert_eq!(shown(&host, vcx), SectionId::User(UserSection::Appearance));
        press(vcx, "escape");
        assert!(!ws.borrow().prompt_open());
        assert_eq!(*resets.borrow(), 0, "Keep editing keeps the draft");
        click_node(vcx, "Tab", "Host");
        host.update(vcx, |h, cx| h.discard(cx));
        vcx.run_until_parked();
        assert_eq!(*resets.borrow(), 1);
        assert_eq!(shown(&host, vcx), REPORTS);

        // From a server's settings.
        let (app, vcx) = app(cx, true);
        open(&app, vcx, &Route::Settings(None));
        click_node(vcx, "Tab", "Server");
        let view = app
            .read_with(vcx, |a, _| a.server_settings())
            .expect("the server's settings")
            .0;
        let ws = view.read_with(vcx, |v, _| v.workspace());
        type_a_server_name(vcx);
        click_node(vcx, "Tab", "Host");
        assert!(ws.borrow().prompt_open());
        assert_eq!(
            app.read_with(vcx, |a, _| a.screen_name()),
            "server-settings"
        );
        view.update(vcx, |v, cx| v.discard(cx));
        vcx.run_until_parked();
        assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "settings");
        let host = user_host(&app, vcx);
        assert_eq!(shown(&host, vcx), REPORTS);
        assert_eq!(tabs(vcx), "You Server [Host]");
        // Closing brings the shell back.
        press(vcx, "escape");
        assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "shell");
    }

    #[gpui::test]
    fn settings_search_finds_reports_only_for_admins(cx: &mut TestAppContext) {
        let find = |vcx: &mut VisualTestContext| {
            press(vcx, "tab");
            press(vcx, "tab");
            vcx.simulate_input("reports");
            vcx.run_until_parked();
        };
        let (host, vcx, _) = settings(cx, person(false));
        find(vcx);
        assert!(host.read_with(vcx, |h, _| h.search_results()).is_empty());

        let (host, vcx, _) = settings(cx, person(true));
        find(vcx);
        let found = host.read_with(vcx, |h, _| h.search_results());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "Reports");
        assert_eq!(found[0].breadcrumb, "Host / Reports");
        press(vcx, "enter");
        assert_eq!(shown(&host, vcx), REPORTS);

        // A server's settings, and the search over the shell.
        for admin in [true, false] {
            let (app, vcx) = app(cx, admin);
            let wid = vcx.update(|window, _| window.window_handle().window_id());
            vcx.update(|_, cx| {
                dilla_desktop::screens::search::request_open_with(wid, "reports".into(), cx)
            });
            vcx.run_until_parked();
            let rows = vcx
                .update(|window, cx| dilla_desktop::screens::search::inspect(window, cx))
                .expect("the search is open")
                .rows;
            assert_eq!(
                rows.iter()
                    .any(|(_, sub)| sub.as_deref() == Some("Host / Reports")),
                admin
            );
            if admin {
                press(vcx, "enter");
                let host = user_host(&app, vcx);
                assert_eq!(shown(&host, vcx), REPORTS);
            } else {
                press(vcx, "escape");
                open(&app, vcx, &Route::Settings(None));
            }
            click_node(vcx, "Tab", "Server");
            // The keyboard is on the tab, and the search is next.
            press(vcx, "tab");
            vcx.simulate_input("reports");
            vcx.run_until_parked();
            let view = app
                .read_with(vcx, |a, _| a.server_settings())
                .expect("the server's settings")
                .0;
            let found = view.read_with(vcx, |v, _| v.search_results());
            assert_eq!(found.len(), usize::from(admin));
            if admin {
                press(vcx, "enter");
                let host = user_host(&app, vcx);
                assert_eq!(shown(&host, vcx), REPORTS);
            }
        }
    }

    /// `/settings/host/reports` opens the side for who runs the host, and You for everybody else.
    #[gpui::test]
    fn the_host_route_opens_you_for_everybody_else(cx: &mut TestAppContext) {
        let route = Route::parse("/settings/host/reports");
        for (admin, want) in [
            (true, REPORTS),
            (false, SectionId::User(UserSection::Profile)),
        ] {
            let (app, vcx) = app(cx, admin);
            open(&app, vcx, &route);
            let host = user_host(&app, vcx);
            assert_eq!(shown(&host, vcx), want);
            assert_eq!(
                app.read_with(vcx, |a, cx| a.settings_route(cx)),
                Some(settings_host::route_of(want).expect("a route"))
            );
        }
    }

    /// The chosen side has the keyboard after the switch, whichever view draws it (keyboard board, "Whose settings").
    #[gpui::test]
    fn the_switch_keeps_the_keyboard_between_every_two_sides(cx: &mut TestAppContext) {
        let (app, vcx) = app(cx, true);
        open(&app, vcx, &Route::Settings(None));
        press(vcx, "tab");
        assert_eq!(focused(vcx).as_deref(), Some("You"));
        // Every ordered pair of the three sides, with the arrows alone: the focus never has to be found again.
        for (key, side) in [
            ("right", "Server"),
            ("right", "Host"),
            ("right", "You"),
            ("left", "Host"),
            ("left", "Server"),
            ("left", "You"),
        ] {
            press(vcx, key);
            press(vcx, "enter");
            assert!(tabs(vcx).contains(&format!("[{side}]")), "{side} is open");
            assert_eq!(focused(vcx).as_deref(), Some(side), "after {key}");
        }
    }

    /// A way that was no use of the switch leaves the focus as before, and so does the next opening.
    #[gpui::test]
    fn only_the_switch_moves_the_keyboard_to_a_side(cx: &mut TestAppContext) {
        let (app, vcx) = app(cx, true);
        open(&app, vcx, &Route::Settings(None));
        click_node(vcx, "Tab", "Server");
        press(vcx, "escape");
        open(&app, vcx, &Route::Settings(None));
        assert_ne!(focused(vcx).as_deref(), Some("You"));
    }

    /// The question between: Discard goes through, and the keyboard is on the side that opened.
    #[gpui::test]
    fn discard_on_the_way_to_a_side_ends_on_its_tab(cx: &mut TestAppContext) {
        let (host, vcx, _) = settings(cx, person(true));
        draft(&host.read_with(vcx, |h, _| h.workspace()));
        press(vcx, "tab");
        press(vcx, "left");
        press(vcx, "enter");
        click_node(vcx, "Button", t("settings.editing.discard"));
        assert_eq!(shown(&host, vcx), REPORTS);
        assert_eq!(focused(vcx).as_deref(), Some("Host"));
    }

    /// Discard, when the right went while the question was open: You stays, and it is said why.
    #[gpui::test]
    fn discard_says_where_it_leads_when_the_right_went(cx: &mut TestAppContext) {
        let (host, vcx, _) = settings(cx, person(true));
        draft(&host.read_with(vcx, |h, _| h.workspace()));
        click_node(vcx, "Tab", "Host");
        set_flag(&host, vcx, false);
        assert!(!says(&tree_now(vcx), t("settingsRedesign.access.changed")));
        click_node(vcx, "Button", t("settings.editing.discard"));
        assert_eq!(shown(&host, vcx), SectionId::User(UserSection::Appearance));
        assert!(says(&tree_now(vcx), t("settingsRedesign.access.changed")));
        assert_eq!(
            announced(vcx).as_deref(),
            Some(t("settingsRedesign.access.changed"))
        );
        focus_is_in(vcx, &host);
    }

    /// The same from a server's settings: they stay open, and say it.
    #[gpui::test]
    fn a_waiting_way_out_of_a_servers_settings_goes_with_the_flag(cx: &mut TestAppContext) {
        let (app, vcx) = app(cx, true);
        open(&app, vcx, &Route::Settings(None));
        click_node(vcx, "Tab", "Server");
        let view = app
            .read_with(vcx, |a, _| a.server_settings())
            .expect("the server's settings")
            .0;
        type_a_server_name(vcx);
        click_node(vcx, "Tab", "Host");
        let mut state = app
            .read_with(vcx, |a, _| a.shell())
            .expect("the shell")
            .read_with(vcx, |s, _| (*s.slot_cx().state).clone());
        state.reports.host_admin = false;
        view.update(vcx, |v, cx| v.set_state(Arc::new(state), cx));
        vcx.run_until_parked();
        click_node(vcx, "Button", t("settings.editing.discard"));
        assert_eq!(
            app.read_with(vcx, |a, _| a.screen_name()),
            "server-settings"
        );
        assert_eq!(tabs(vcx), "You [Server]");
        assert!(says(&tree_now(vcx), t("settingsRedesign.access.changed")));
        assert_eq!(
            announced(vcx).as_deref(),
            Some(t("settingsRedesign.access.changed"))
        );
    }

    /// The device was signed out: that is what is said, not that the access changed. An account that stopped says neither.
    #[gpui::test]
    fn a_signed_out_device_leaves_the_host_side_with_its_own_words(cx: &mut TestAppContext) {
        use dilla_client::state::AccountPhase;
        for (phase, words) in [
            (AccountPhase::Revoked, Some(t("boot.revoked.status"))),
            (AccountPhase::Failed, None),
        ] {
            let (host, vcx, _) = settings(cx, person(true));
            click_node(vcx, "Tab", "Host");
            // The Reports page says that it loads.
            let before = announced(vcx);
            let mut state = person(false);
            state.account.phase = phase;
            host.update(vcx, |h, cx| h.set_state(Arc::new(state), cx));
            vcx.run_until_parked();
            assert_eq!(shown(&host, vcx), SectionId::User(UserSection::Appearance));
            let tree = tree_now(vcx);
            assert!(!says(&tree, t("settingsRedesign.access.changed")));
            assert_eq!(announced(vcx).as_deref(), words.or(before.as_deref()));
            if let Some(words) = words {
                assert!(says(&tree, words));
            }
            focus_is_in(vcx, &host);
        }
    }
}
