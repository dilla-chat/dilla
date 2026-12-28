//! Seasonal sounds Task 5: the "Seasonal sounds" switch in Voice & audio › Sounds (spec S7, S8, S9). It is on by
//! default; switching it off lasts one holiday (this one, or the next) and it comes back on by itself. The switch is
//! the device's (`desktop.json`), mirrored in the session; the env audition never writes the file. Each test opens the
//! section as `tests/settings_redesign/notify_voice.rs` does, over a temp device root, and pins the date with a
//! `DateOverride`.

#[path = "settings_redesign/support.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dilla_client::prefs::{OverlayPrefs, Prefs, SeasonalPrefs};
use dilla_client::state::AppState;
use dilla_desktop::router::UserSection;
use dilla_desktop::screens::search::settings_index::{Access, search};
use dilla_desktop::screens::settings_host::UserSettingsHost;
use dilla_desktop::screens::voice_settings::seasonal::{current_set, off_through};
use dilla_desktop::screens::voice_settings::section::VoiceSection;
use dilla_desktop::screens::voice_settings::section_view;
use dilla_desktop::seasonal::DateOverride;
use dilla_desktop::seasonal::calendar::Theme;
use dilla_desktop::slots::{SectionId, SlotCx};
use dilla_desktop_ui::components::settings::row::RowStatus;
use gpui::{
    Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div,
};
use jiff::civil::{Date, date};

use support::{click_node, tree_now};

const ROW: &str = "voice-seasonal-sounds";
const LABEL: &str = "Seasonal sounds";

/// The Voice section in a window with the shared focus keys, with no client.
struct Host {
    root: FocusHandle,
    ctx: SlotCx,
    voice: Option<Entity<VoiceSection>>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = section_view(&self.ctx, window, cx);
        self.voice = Some(view.clone());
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

/// A fresh device root for `tag`.
fn root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dilla-seasonal-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp root");
    dir
}

/// The Voice section over the device prefs at `dir`, on `day` (with whether it is the env audition) or with no
/// override.
fn open<'a>(
    cx: &'a mut TestAppContext,
    dir: &Path,
    day: Option<(Date, bool)>,
) -> (Entity<Host>, &'a mut VisualTestContext) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        dilla_desktop::screens::voice::keys::use_device(Prefs::app(dir), cx);
        if let Some((day, from_env)) = day {
            cx.set_global(DateOverride {
                date: Some(day),
                from_env,
            });
        }
    });
    let (host, cx) = cx.add_window_view(|_, cx| Host {
        root: cx.focus_handle(),
        ctx: SlotCx {
            state: Arc::new(AppState::default()),
            ..SlotCx::default()
        },
        voice: None,
    });
    cx.simulate_resize(gpui::size(gpui::px(960.0), gpui::px(3200.0)));
    cx.run_until_parked();
    (host, cx)
}

fn set_day(cx: &mut VisualTestContext, day: Date, from_env: bool) {
    cx.update(|window, cx| {
        cx.set_global(DateOverride {
            date: Some(day),
            from_env,
        });
        window.refresh();
    });
    cx.run_until_parked();
}

/// Whether the switch named `name` is on, as the accessibility tree holds it.
fn switch_on(cx: &mut VisualTestContext, name: &str) -> bool {
    let _ = tree_now(cx);
    cx.update(|window, _| {
        let update = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == gpui::accesskit::Role::Switch && n.label() == Some(name))
            .map(|(_, n)| n.toggled() == Some(gpui::accesskit::Toggled::True))
            .unwrap_or_else(|| panic!("a switch named {name:?}"))
    })
}

fn row_status(cx: &mut VisualTestContext) -> RowStatus {
    cx.update(|window, cx| {
        dilla_desktop::screens::settings_status::status(
            window.window_handle().window_id(),
            (SectionId::User(UserSection::Voice), ROW.into()),
            cx,
        )
    })
}

fn saved_shows(cx: &mut VisualTestContext) -> bool {
    let _ = tree_now(cx);
    cx.debug_bounds("settings-saved-voice-seasonal-sounds-saved")
        .is_some()
}

fn hint_says(cx: &mut VisualTestContext, text: &str) -> bool {
    hint(cx).contains(text)
}

/// The row's hint (or its error): the accessible description of the row's label.
fn hint(cx: &mut VisualTestContext) -> String {
    let _ = tree_now(cx);
    cx.update(|window, _| {
        let update = window.a11y_tree_update().expect("accessibility is on");
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(LABEL) && format!("{:?}", n.role()) == "Label")
            .and_then(|(_, n)| n.description().map(str::to_owned))
            .unwrap_or_default()
    })
}

/// With no override the switch reads the saved file: on by default, off while a saved switch-off still covers today.
#[gpui::test]
fn the_switch_is_on_by_default_and_reads_saved(cx: &mut TestAppContext) {
    let dir = root("default");
    // A switch-off saved earlier that still covers today (the real date: no override).
    let ahead = jiff::ZonedDateTime::now()
        .date()
        .checked_add(jiff::Span::new().days(30))
        .expect("a date");
    SeasonalPrefs::set_off_through(&Prefs::app(&dir), Some(&ahead.to_string())).unwrap();
    let (_host, cx) = open(cx, &dir, None);
    assert!(!switch_on(cx, LABEL), "the saved switch-off is read");
    // Without it the switch is on, the default.
    cx.update(|window, cx| {
        let device = dilla_desktop::screens::voice::keys::device(cx).expect("the device prefs");
        SeasonalPrefs::set_off_through(&device, None).unwrap();
        window.refresh();
    });
    cx.run_until_parked();
    assert!(switch_on(cx, LABEL), "on by default");
    assert!(hint_says(
        cx,
        "Holiday versions of the call sounds on a few days a year."
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

/// S7: a saved value that cannot be right reads as on, with the default hint: one that is not a date ("soon", 42) and
/// one more than 400 days ahead (a stale audition or a clock change).
#[gpui::test]
fn a_garbled_or_far_saved_value_reads_on(cx: &mut TestAppContext) {
    let dir = root("garbled");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    let seeds: [serde_json::Value; 3] = [
        serde_json::json!("soon"),
        serde_json::json!(42),
        serde_json::json!("2029-01-28"),
    ];
    for seed in seeds {
        cx.update(|window, cx| {
            let device = dilla_desktop::screens::voice::keys::device(cx).expect("the device prefs");
            device.set(SeasonalPrefs::OFF_THROUGH, &seed).unwrap();
            window.refresh();
        });
        cx.run_until_parked();
        assert!(switch_on(cx, LABEL), "{seed} reads on");
        assert!(
            hint_says(
                cx,
                "Holiday versions of the call sounds on a few days a year."
            ),
            "{seed}: the default hint, not {}",
            hint(cx)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Off on Christmas Eve lasts through winter (6 Jan): "Saved", and the hint says when it is on again. On 7 Jan it is on.
#[gpui::test]
fn the_switch_comes_back_on_by_itself(cx: &mut TestAppContext) {
    let dir = root("comes-back");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    assert!(switch_on(cx, LABEL));
    click_node(cx, "Switch", LABEL);
    assert!(saved_shows(cx), "the row says Saved");
    assert!(!switch_on(cx, LABEL));
    assert!(hint_says(cx, "Off for this holiday. On again from 7 Jan."));
    set_day(cx, date(2028, 1, 7), false);
    assert!(switch_on(cx, LABEL), "on again by itself");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Off on a day with no holiday covers the next one (winter, through 6 Jan).
#[gpui::test]
fn off_outside_a_holiday_covers_the_next_one(cx: &mut TestAppContext) {
    let dir = root("next");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 11, 10), false)));
    click_node(cx, "Switch", LABEL);
    assert!(!switch_on(cx, LABEL));
    assert!(hint_says(
        cx,
        "Off for the next holiday. On again from 7 Jan."
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

/// While the switch is off every cue plays the default set.
#[gpui::test]
fn while_off_every_cue_plays_default(cx: &mut TestAppContext) {
    let dir = root("default-set");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    assert_eq!(cx.update(|_, cx| current_set(cx)), Some(Theme::Christmas));
    click_node(cx, "Switch", LABEL);
    set_day(cx, date(2027, 12, 25), false);
    assert_eq!(cx.update(|_, cx| current_set(cx)), None);
    set_day(cx, date(2027, 12, 31), false);
    assert_eq!(cx.update(|_, cx| current_set(cx)), None);
    set_day(cx, date(2028, 1, 7), false);
    assert_eq!(cx.update(|_, cx| current_set(cx)), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// S7: under the env audition the switch lives in the session only: the device file is byte for byte unchanged.
#[gpui::test]
fn the_env_audition_never_writes_the_device_file(cx: &mut TestAppContext) {
    let dir = root("audition");
    OverlayPrefs::set_on(&Prefs::app(&dir), true).unwrap();
    let file = dir.join("desktop.json");
    let before = std::fs::read(&file).expect("the device file");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 12, 24), true)));
    click_node(cx, "Switch", LABEL);
    assert!(saved_shows(cx));
    assert!(!switch_on(cx, LABEL), "off for the session");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    click_node(cx, "Switch", LABEL);
    assert!(switch_on(cx, LABEL));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A test's override is a date seam only: the switch persists to the temp root as usual.
#[gpui::test]
fn a_test_override_persists_normally(cx: &mut TestAppContext) {
    let dir = root("persists");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    click_node(cx, "Switch", LABEL);
    assert_eq!(
        Prefs::app(&dir)
            .get::<String>(SeasonalPrefs::OFF_THROUGH)
            .as_deref(),
        Some("2028-01-06")
    );
    click_node(cx, "Switch", LABEL);
    assert_eq!(SeasonalPrefs::off_through(&Prefs::app(&dir)), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A refused write leaves the switch where it was (in the session too), the row says so with Try again, and Try again
/// saves once the write can be kept.
#[gpui::test]
fn a_failed_write_goes_back_with_try_again(cx: &mut TestAppContext) {
    let dir = root("refused");
    let (host, cx) = open(cx, &dir, None);
    let section = host.read_with(cx, |h, _| h.voice.clone().expect("drawn"));
    section.update(cx, |s, _| s.refuse_writes = true);
    click_node(cx, "Switch", LABEL);
    assert!(switch_on(cx, LABEL), "the switch is drawn as before");
    match row_status(cx) {
        RowStatus::Failed { retry_label, .. } => assert_eq!(retry_label.as_ref(), "Try again"),
        _ => panic!("the row says it failed"),
    }
    assert!(
        hint_says(cx, "Couldn’t save that.") && !hint_says(cx, "Holiday versions"),
        "the error replaces the hint: {}",
        hint(cx)
    );
    assert!(tree_now(cx).has("Button", "Try again"));
    assert_eq!(cx.update(|_, cx| off_through(cx)), None);
    section.update(cx, |s, _| s.refuse_writes = false);
    click_node(cx, "Button", "Try again");
    assert!(saved_shows(cx), "Saved");
    assert!(!switch_on(cx, LABEL));
    assert!(cx.update(|_, cx| off_through(cx)).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// "holiday" finds the row, and opening it rings the row.
#[gpui::test]
fn search_finds_seasonal_sounds(cx: &mut TestAppContext) {
    let found = search(false, "holiday", &Access::default());
    let first = found.first().expect("a result");
    assert_eq!(first.anchor, Some(ROW));
    assert_eq!(first.label, LABEL);

    cx.update(dilla_desktop::install);
    let (_host, vcx) = cx.add_window_view(|_, cx| {
        UserSettingsHost::new(
            Some(UserSection::Voice),
            None,
            SlotCx {
                state: Arc::new(AppState::default()),
                ..SlotCx::default()
            },
            cx,
        )
    });
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    vcx.update(|_, cx| cx.set_reduce_motion(false));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        dilla_desktop::screens::settings_reveal::request(window.window_handle(), ROW, cx)
    });
    for _ in 0..6 {
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    }
    assert!(
        vcx.debug_bounds("settings-row-voice-seasonal-sounds-ring")
            .is_some(),
        "the row rings"
    );
}

/// The switch is named "Seasonal sounds", Tab reaches it right after "Ring for calls", the row has no icon (its text
/// starts where the ring row's does), and the tree lints clean.
#[gpui::test]
fn seasonal_row_has_no_icon_and_is_a11y_clean(cx: &mut TestAppContext) {
    let dir = root("a11y");
    let (host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    let tree = tree_now(cx);
    assert!(tree.has("Switch", LABEL));
    let lint = tree.lint();
    assert!(
        lint.is_empty(),
        "{:?}",
        lint.iter()
            .map(|v| (v.rule, v.node.clone()))
            .collect::<Vec<_>>()
    );
    let text = |cx: &mut VisualTestContext, row: &'static str| {
        cx.debug_bounds(row)
            .unwrap_or_else(|| panic!("{row} is drawn"))
            .left()
    };
    assert_eq!(
        text(cx, "settings-row-voice-seasonal-sounds-text"),
        text(cx, "settings-row-voice-ring-sound-text"),
        "no icon before the text"
    );
    let root_focus = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|w, cx| root_focus.focus(w, cx));
    let mut order: Vec<String> = Vec::new();
    for _ in 0..80 {
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        let tree = tree_now(cx);
        let Some(name) = tree.focused().and_then(|n| n.name()).map(str::to_owned) else {
            continue;
        };
        if order.last().map(String::as_str) == Some("Ring for calls") {
            assert_eq!(name, LABEL, "after Ring for calls: {order:?}");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        order.push(name);
    }
    panic!("Tab never reached Ring for calls: {order:?}");
}

// ---- Seasonal effects' row (flow 22): right after Seasonal sounds, the same grammar ----

const EFFECTS: &str = "Seasonal effects";
const EFFECTS_ROW: &str = "voice-seasonal-effects";

fn effects_saved_shows(cx: &mut VisualTestContext) -> bool {
    let _ = tree_now(cx);
    cx.debug_bounds("settings-saved-voice-seasonal-effects-saved")
        .is_some()
}

fn effects_hint(cx: &mut VisualTestContext) -> String {
    let _ = tree_now(cx);
    cx.update(|window, _| {
        let update = window.a11y_tree_update().expect("accessibility is on");
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(EFFECTS) && format!("{:?}", n.role()) == "Label")
            .and_then(|(_, n)| n.description().map(str::to_owned))
            .unwrap_or_default()
    })
}

/// On by default, with the season as its hint; a click gives "Saved" and it is off.
#[gpui::test]
fn the_effects_switch_is_on_by_default_and_reads_saved(cx: &mut TestAppContext) {
    let dir = root("effects-default");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    assert!(switch_on(cx, EFFECTS), "on by default");
    assert_eq!(effects_hint(cx), "Winter: 1 December \u{2013} 6 January.");
    click_node(cx, "Switch", EFFECTS);
    assert!(effects_saved_shows(cx), "the row says Saved");
    assert!(!switch_on(cx, EFFECTS));
    assert!(switch_on(cx, LABEL), "seasonal sounds are untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn effects_off_on_24_december_says_7_jan(cx: &mut TestAppContext) {
    let dir = root("effects-dec");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    click_node(cx, "Switch", EFFECTS);
    assert!(!switch_on(cx, EFFECTS));
    assert!(effects_hint(cx).contains("Off for this holiday. On again from 7 Jan."));
    set_day(cx, date(2028, 1, 7), false);
    assert!(switch_on(cx, EFFECTS), "on again by itself");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn effects_off_in_november_names_the_next_holiday(cx: &mut TestAppContext) {
    let dir = root("effects-nov");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 11, 10), false)));
    click_node(cx, "Switch", EFFECTS);
    assert!(!switch_on(cx, EFFECTS));
    assert!(effects_hint(cx).contains("Off for the next holiday. On again from 7 Jan."));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_refused_effects_write_says_try_again(cx: &mut TestAppContext) {
    let dir = root("effects-refused");
    let (host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    let section = host.read_with(cx, |h, _| h.voice.clone().expect("drawn"));
    section.update(cx, |s, _| s.refuse_writes = true);
    click_node(cx, "Switch", EFFECTS);
    assert!(switch_on(cx, EFFECTS), "the switch is drawn as before");
    let status = cx.update(|window, cx| {
        dilla_desktop::screens::settings_status::status(
            window.window_handle().window_id(),
            (SectionId::User(UserSection::Voice), EFFECTS_ROW.into()),
            cx,
        )
    });
    match status {
        RowStatus::Failed { retry_label, .. } => assert_eq!(retry_label.as_ref(), "Try again"),
        _ => panic!("the row says it failed"),
    }
    assert!(tree_now(cx).has("Button", "Try again"));
    assert!(switch_on(cx, LABEL), "seasonal sounds are untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

/// "snow" finds the anchor, and opening it rings the row.
#[gpui::test]
fn search_finds_seasonal_effects(cx: &mut TestAppContext) {
    let found = search(false, "snow", &Access::default());
    let first = found.first().expect("a result");
    assert_eq!(first.anchor, Some(EFFECTS_ROW));
    assert_eq!(first.label, EFFECTS);

    cx.update(dilla_desktop::install);
    let (_host, vcx) = cx.add_window_view(|_, cx| {
        UserSettingsHost::new(
            Some(UserSection::Voice),
            None,
            SlotCx {
                state: Arc::new(AppState::default()),
                ..SlotCx::default()
            },
            cx,
        )
    });
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    vcx.update(|_, cx| cx.set_reduce_motion(false));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        dilla_desktop::screens::settings_reveal::request(window.window_handle(), EFFECTS_ROW, cx)
    });
    for _ in 0..6 {
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    }
    assert!(
        vcx.debug_bounds("settings-row-voice-seasonal-effects-ring")
            .is_some(),
        "the row rings"
    );
}

/// The switch is named "Seasonal effects", Tab reaches it right after "Seasonal sounds", the row has no icon, and the
/// tree lints clean.
#[gpui::test]
fn effects_row_follows_sounds_and_is_a11y_clean(cx: &mut TestAppContext) {
    let dir = root("effects-a11y");
    let (host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    let tree = tree_now(cx);
    assert!(tree.has("Switch", EFFECTS));
    let lint = tree.lint();
    assert!(
        lint.is_empty(),
        "{:?}",
        lint.iter()
            .map(|v| (v.rule, v.node.clone()))
            .collect::<Vec<_>>()
    );
    let text = |cx: &mut VisualTestContext, row: &'static str| {
        cx.debug_bounds(row)
            .unwrap_or_else(|| panic!("{row} is drawn"))
            .left()
    };
    assert_eq!(
        text(cx, "settings-row-voice-seasonal-effects-text"),
        text(cx, "settings-row-voice-ring-sound-text"),
        "no icon before the text"
    );
    let root_focus = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|w, cx| root_focus.focus(w, cx));
    let mut order: Vec<String> = Vec::new();
    for _ in 0..80 {
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        let tree = tree_now(cx);
        let Some(name) = tree.focused().and_then(|n| n.name()).map(str::to_owned) else {
            continue;
        };
        if order.last().map(String::as_str) == Some(LABEL) {
            assert_eq!(name, EFFECTS, "after {LABEL}: {order:?}");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        order.push(name);
    }
    panic!("Tab never reached {LABEL}: {order:?}");
}

// ---- Task 7: the toast, once per holiday, only when the person is here (spec S9, S10) ----

use dilla_desktop::app::{AppView, Launch};
use dilla_desktop::screens::voice_settings::seasonal::{
    RefuseWrites, TestInstance, announced, is_on, turn_off,
};
use dilla_desktop_ui::components::toast::{
    ToastKind, action_focus_in, action_in, current_in, kind_in, shown_count,
};
use std::time::Duration;

const CHRISTMAS: &str = "Christmas sounds are on until 26 Dec.";

/// The app's window on `day` (no override: `None`), its instance running with "Call sounds" `call_sounds` (the
/// `TestInstance` stand-in: a client needs a server), over the device prefs at `dir`. The window is not active yet.
fn app<'a>(
    cx: &'a mut TestAppContext,
    dir: &Path,
    day: Option<Date>,
    call_sounds: bool,
    in_call: bool,
) -> (Entity<AppView>, &'a mut VisualTestContext) {
    app_with(cx, dir, day, call_sounds, in_call, Launch::empty())
}

/// [`app`] showing the shell of a fixture (its sign-in card keeps Tab inside it, where the toast is not).
#[cfg(feature = "automation")]
fn shell_app<'a>(
    cx: &'a mut TestAppContext,
    dir: &Path,
    day: Date,
) -> (Entity<AppView>, &'a mut VisualTestContext) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/messages/links.json");
    let loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the fixture loads");
    app_with(cx, dir, Some(day), true, false, Launch::fixture(loaded))
}

fn app_with<'a>(
    cx: &'a mut TestAppContext,
    dir: &Path,
    day: Option<Date>,
    call_sounds: bool,
    in_call: bool,
    launch: Launch,
) -> (Entity<AppView>, &'a mut VisualTestContext) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        dilla_desktop::screens::voice::keys::use_device(Prefs::app(dir), cx);
        if let Some(day) = day {
            cx.set_global(DateOverride {
                date: Some(day),
                from_env: false,
            });
        }
        cx.set_global(TestInstance {
            call_sounds_on: call_sounds,
            in_call,
        });
    });
    let (view, vcx) = cx.add_window_view(move |window, cx| AppView::new(launch, window, cx));
    vcx.run_until_parked();
    (view, vcx)
}

fn wid(vcx: &mut VisualTestContext) -> gpui::WindowId {
    vcx.update(|window, _| window.window_handle().window_id())
}

fn activate(vcx: &mut VisualTestContext) {
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
}

fn toast(vcx: &mut VisualTestContext) -> Option<String> {
    let w = wid(vcx);
    vcx.update(|_, cx| current_in(w, cx).map(|s| s.to_string()))
}

fn shown(vcx: &mut VisualTestContext) -> u64 {
    vcx.update(|_, cx| shown_count(cx))
}

fn session_announced(vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.update(|_, cx| announced(cx))
}

fn file_announced(dir: &Path) -> Vec<String> {
    SeasonalPrefs::announced(&Prefs::app(dir))
}

fn tick(view: &Entity<AppView>, vcx: &mut VisualTestContext, idle: Duration) {
    view.update(vcx, |app, cx| app.presence_tick(Some(idle), cx));
    vcx.run_until_parked();
}

fn mouse_move(vcx: &mut VisualTestContext) {
    vcx.simulate_mouse_move(
        gpui::point(gpui::px(40.0), gpui::px(40.0)),
        None,
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
}

/// Opened on Christmas Eve with the instance running, the window's first activation shows the toast. In these tests
/// it comes through hook 1, the window's activation (no client starts here, so hook 2, the client starting while the
/// window is active, has nothing to fire on); opening a test window does not activate it by itself.
#[gpui::test]
fn the_first_activation_at_launch_is_seen(cx: &mut TestAppContext) {
    let dir = root("first-activation");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    assert_eq!(toast(vcx), None, "not before the window is active");
    activate(vcx);
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    let w = wid(vcx);
    assert_eq!(vcx.update(|_, cx| kind_in(w, cx)), Some(ToastKind::Info));
    assert_eq!(
        vcx.update(|_, cx| action_in(w, cx)).as_deref(),
        Some("Turn off")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The record persists: a second launch on the same root, on the same day, shows nothing.
#[gpui::test]
fn two_launches_toast_once(cx: &mut TestAppContext, cx_b: &mut TestAppContext) {
    let dir = root("two-launches");
    {
        let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
        activate(vcx);
        assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    }
    assert_eq!(
        file_announced(&dir),
        vec!["christmas:2027-12-24".to_owned()]
    );
    let (_view, vcx) = app(cx_b, &dir, Some(date(2027, 12, 24)), true, false);
    activate(vcx);
    mouse_move(vcx);
    assert_eq!(toast(vcx), None);
    assert_eq!(shown(vcx), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Active on the 23rd, idle over midnight: the date changing shows nothing (no timer of its own); the first presence
/// poll that finds the person here shows the toast.
#[gpui::test]
fn idle_over_midnight_toasts_on_return(cx: &mut TestAppContext) {
    let dir = root("idle-midnight");
    let (view, vcx) = app(cx, &dir, Some(date(2027, 12, 23)), true, false);
    activate(vcx);
    assert_eq!(shown(vcx), 0);
    set_day(vcx, date(2027, 12, 24), false);
    vcx.executor().advance_clock(Duration::from_secs(120));
    vcx.run_until_parked();
    assert_eq!(shown(vcx), 0, "nothing until the person is seen");
    tick(&view, vcx, Duration::from_secs(10 * 60));
    assert_eq!(shown(vcx), 0, "away ten minutes: not here");
    tick(&view, vcx, Duration::from_secs(1));
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A call counts as here for presence, not for the toast: idle in a call over midnight shows nothing and records
/// nothing.
#[gpui::test]
fn in_a_call_idle_over_midnight_shows_no_toast(cx: &mut TestAppContext) {
    let dir = root("call-midnight");
    let (view, vcx) = app(cx, &dir, Some(date(2027, 12, 23)), true, true);
    activate(vcx);
    set_day(vcx, date(2027, 12, 24), false);
    tick(&view, vcx, Duration::from_secs(10 * 60));
    assert_eq!(shown(vcx), 0);
    assert!(session_announced(vcx).is_empty());
    assert!(file_announced(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Away for all of Christmas: nothing on the 27th, and New Year's toast on the 31st, never Christmas's.
#[gpui::test]
fn a_missed_window_is_never_toasted(cx: &mut TestAppContext) {
    let dir = root("missed");
    let (view, vcx) = app(cx, &dir, Some(date(2027, 12, 23)), true, false);
    activate(vcx);
    set_day(vcx, date(2027, 12, 27), false);
    tick(&view, vcx, Duration::from_secs(1));
    mouse_move(vcx);
    assert_eq!(shown(vcx), 0);
    set_day(vcx, date(2027, 12, 31), false);
    tick(&view, vcx, Duration::from_secs(1));
    assert_eq!(
        toast(vcx).as_deref(),
        Some("New Year sounds are on until 1 Jan.")
    );
    assert_eq!(shown(vcx), 1);
    assert_eq!(
        session_announced(vcx),
        vec!["new-year:2027-12-31".to_owned()]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// April Fools' Day inside Easter: Easter's toast, April Fools', then Easter resuming is not new.
#[gpui::test]
fn easter_resuming_after_april_fools_does_not_toast(cx: &mut TestAppContext) {
    let dir = root("easter-fools");
    let (view, vcx) = app(cx, &dir, Some(date(2029, 3, 30)), true, false);
    activate(vcx);
    assert_eq!(
        toast(vcx).as_deref(),
        Some("Easter sounds are on until 2 Apr.")
    );
    set_day(vcx, date(2029, 4, 1), false);
    tick(&view, vcx, Duration::from_secs(1));
    assert_eq!(
        toast(vcx).as_deref(),
        Some("April Fools’ sounds are on today.")
    );
    set_day(vcx, date(2029, 4, 2), false);
    tick(&view, vcx, Duration::from_secs(1));
    assert_eq!(shown(vcx), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nobody hears of sounds they never get: switched off, or "Call sounds" off, nothing shows and nothing is recorded.
#[gpui::test]
fn no_toast_while_switched_off_or_call_sounds_off(
    cx: &mut TestAppContext,
    cx_b: &mut TestAppContext,
) {
    let dir = root("off");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    vcx.update(|_, cx| turn_off(cx)).expect("switched off");
    activate(vcx);
    mouse_move(vcx);
    assert_eq!(shown(vcx), 0);
    assert!(session_announced(vcx).is_empty());
    assert!(file_announced(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);

    let dir = root("call-sounds-off");
    let (_view, vcx) = app(cx_b, &dir, Some(date(2027, 12, 24)), false, false);
    activate(vcx);
    mouse_move(vcx);
    assert_eq!(shown(vcx), 0);
    assert!(session_announced(vcx).is_empty());
    assert!(file_announced(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A test build has no date of its own: without an override nothing is due.
#[gpui::test]
fn no_toast_without_an_override_in_a_test_build(cx: &mut TestAppContext) {
    let dir = root("no-override");
    let (view, vcx) = app(cx, &dir, None, true, false);
    activate(vcx);
    mouse_move(vcx);
    tick(&view, vcx, Duration::from_secs(1));
    assert_eq!(shown(vcx), 0);
    assert!(session_announced(vcx).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A device file that refuses writes: the toast shows once, the session keeps the record, so input a moment later
/// shows nothing more; the file holds no record.
#[gpui::test]
fn refused_writes_still_toast_once_per_session(cx: &mut TestAppContext) {
    let dir = root("refused-record");
    let (view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    vcx.update(|_, cx| cx.set_global(RefuseWrites(true)));
    activate(vcx);
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    mouse_move(vcx);
    tick(&view, vcx, Duration::from_secs(1));
    assert_eq!(shown(vcx), 1);
    assert_eq!(
        session_announced(vcx),
        vec!["christmas:2027-12-24".to_owned()]
    );
    assert!(file_announced(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Turn off does what the switch does, and says until when.
#[gpui::test]
fn turn_off_from_the_toast_switches_off_for_the_run(cx: &mut TestAppContext) {
    let dir = root("turn-off");
    let (_view, vcx) = app(cx, &dir, Some(date(2029, 3, 30)), true, false);
    activate(vcx);
    click_node(vcx, "Button", "Turn off");
    assert_eq!(vcx.update(|_, cx| off_through(cx)), Some(date(2029, 4, 2)));
    assert_eq!(
        SeasonalPrefs::off_through(&Prefs::app(&dir)).as_deref(),
        Some("2029-04-02")
    );
    assert_eq!(
        toast(vcx).as_deref(),
        Some("Easter sounds are off until 3 Apr.")
    );
    let w = wid(vcx);
    assert_eq!(vcx.update(|_, cx| kind_in(w, cx)), Some(ToastKind::Success));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A refused switch write: the error toast, the switch still on, and the toast's record kept in the session.
#[gpui::test]
fn turn_off_failure_shows_the_error_toast(cx: &mut TestAppContext) {
    let dir = root("turn-off-fails");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    activate(vcx);
    vcx.update(|_, cx| cx.set_global(RefuseWrites(true)));
    click_node(vcx, "Button", "Turn off");
    assert_eq!(
        toast(vcx).as_deref(),
        Some("Seasonal sounds could not be turned off. Try again in Voice & audio.")
    );
    let w = wid(vcx);
    assert_eq!(vcx.update(|_, cx| kind_in(w, cx)), Some(ToastKind::Error));
    assert!(vcx.update(|_, cx| is_on(cx)), "the switch still reads on");
    assert_eq!(vcx.update(|_, cx| off_through(cx)), None);
    assert_eq!(
        session_announced(vcx),
        vec!["christmas:2027-12-24".to_owned()]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The toast takes no focus; Tab from the window's content (the shell) reaches Turn off.
#[cfg(feature = "automation")]
#[gpui::test]
fn the_turn_off_button_is_reached_by_tab(cx: &mut TestAppContext) {
    let dir = root("tab");
    let (_view, vcx) = shell_app(cx, &dir, date(2027, 12, 24));
    let before = vcx.update(|window, cx| window.focused(cx));
    activate(vcx);
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    assert_eq!(vcx.update(|window, cx| window.focused(cx)), before);
    let w = wid(vcx);
    let button = vcx
        .update(|_, cx| action_focus_in(w, cx))
        .expect("the button's handle");
    for _ in 0..40 {
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
        if vcx.update(|window, _| button.is_focused(window)) {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
    }
    panic!("Tab never reached Turn off");
}

/// The toast adds nothing the lint finds, its button sits inside the status, and its sentence is read once.
#[gpui::test]
fn the_toast_a11y_is_lint_clean(cx: &mut TestAppContext) {
    let dir = root("toast-a11y");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    let lint_of = |vcx: &mut VisualTestContext| -> Vec<String> {
        tree_now(vcx)
            .lint()
            .iter()
            .map(|v| format!("{}: {}", v.rule, v.node))
            .collect()
    };
    let before = lint_of(vcx);
    activate(vcx);
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    let after = lint_of(vcx);
    let new: Vec<_> = after.iter().filter(|v| !before.contains(v)).collect();
    assert!(new.is_empty(), "{new:?}");
    let tree = tree_now(vcx);
    assert!(tree.has("Button", "Turn off"));
    let spoken = tree
        .nodes
        .iter()
        .filter(|n| n.name().is_some_and(|name| name.contains(CHRISTMAS)))
        .count();
    assert_eq!(spoken, 1, "the sentence is read once");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The toast plays nothing (the fake speaker is `--features automation`'s).
#[cfg(feature = "automation")]
#[gpui::test]
fn the_toast_is_silent(cx: &mut TestAppContext) {
    use dilla_desktop::screens::voice_settings::sounds;
    use dilla_desktop::screens::voice_settings::testing::FakeHost;
    let dir = root("silent");
    let host = FakeHost::new();
    sounds::set_host(Arc::new(host.clone()));
    sounds::set_output_device(None);
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    activate(vcx);
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    let mut loud = 0;
    for _ in 0..30 {
        loud += host.pull(480).iter().filter(|s| **s != 0).count();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(loud, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Showing the toast moves no focus, and its button is not focused.
#[gpui::test]
fn the_toast_never_takes_focus(cx: &mut TestAppContext) {
    let dir = root("focus");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 23)), true, false);
    activate(vcx);
    let before = vcx.update(|window, cx| window.focused(cx));
    set_day(vcx, date(2027, 12, 31), false);
    mouse_move(vcx);
    assert_eq!(
        toast(vcx).as_deref(),
        Some("New Year sounds are on until 1 Jan.")
    );
    assert_eq!(vcx.update(|window, cx| window.focused(cx)), before);
    let w = wid(vcx);
    let button = vcx
        .update(|_, cx| action_focus_in(w, cx))
        .expect("a handle");
    assert!(!vcx.update(|window, _| button.is_focused(window)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The toast shows in the window the person is in, not in another window of the app.
#[gpui::test]
fn the_toast_names_its_window(cx: &mut TestAppContext) {
    let dir = root("names-window");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    let other = vcx
        .cx
        .add_window(|window, cx| AppView::new(Launch::empty(), window, cx));
    let other_id = other.window_id();
    vcx.run_until_parked();
    activate(vcx);
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    assert_eq!(vcx.update(|_, cx| current_in(other_id, cx)), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A presence poll in a window that is not the active one does nothing.
#[gpui::test]
fn a_poll_in_an_inactive_window_does_nothing(cx: &mut TestAppContext) {
    let dir = root("inactive-poll");
    let (view, vcx) = app(cx, &dir, Some(date(2027, 12, 23)), true, false);
    activate(vcx);
    vcx.deactivate_window();
    set_day(vcx, date(2027, 12, 24), false);
    tick(&view, vcx, Duration::from_secs(1));
    assert_eq!(shown(vcx), 0);
    assert!(session_announced(vcx).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The env audition (`from_env`) toasts as usual, but its record stays in the session: the device file is untouched.
#[gpui::test]
fn env_audition_toasts_but_writes_no_record(cx: &mut TestAppContext) {
    let dir = root("env-record");
    let (_view, vcx) = app(cx, &dir, None, true, false);
    vcx.update(|_, cx| {
        cx.set_global(DateOverride {
            date: Some(date(2027, 12, 24)),
            from_env: true,
        })
    });
    activate(vcx);
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    assert_eq!(
        session_announced(vcx),
        vec!["christmas:2027-12-24".to_owned()]
    );
    assert!(file_announced(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Phase B Task B4: one toast for sounds and effects, and the winter toast ----

use dilla_desktop::screens::effects::prefs as effects_prefs;

/// The window shows effects (the other tests keep Reduce motion on, so their toasts name sounds only).
fn with_effects(vcx: &mut VisualTestContext) {
    vcx.update(|_, cx| cx.set_reduce_motion(false));
}

fn effects_off_through(vcx: &mut VisualTestContext) -> Option<Date> {
    vcx.update(|_, cx| effects_prefs::off_through(cx))
}

#[gpui::test]
fn the_toast_names_sounds_and_effects(cx: &mut TestAppContext) {
    let dir = root("both");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    with_effects(vcx);
    activate(vcx);
    assert_eq!(
        toast(vcx).as_deref(),
        Some("Christmas sounds and effects are on until 26 Dec.")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn call_sounds_off_names_effects_only(cx: &mut TestAppContext) {
    let dir = root("effects-only");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), false, false);
    with_effects(vcx);
    activate(vcx);
    assert_eq!(
        toast(vcx).as_deref(),
        Some("Christmas effects are on until 26 Dec.")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn the_winter_toast_shows_once_per_winter(cx: &mut TestAppContext) {
    let dir = root("winter-once");
    let (view, vcx) = app(cx, &dir, Some(date(2027, 12, 2)), true, false);
    with_effects(vcx);
    activate(vcx);
    assert_eq!(
        toast(vcx).as_deref(),
        Some("It snows in Dilla until 6 January.")
    );
    assert_eq!(session_announced(vcx), vec!["winter:2027-12-01".to_owned()]);
    assert_eq!(file_announced(&dir), vec!["winter:2027-12-01".to_owned()]);
    set_day(vcx, date(2027, 12, 20), false);
    tick(&view, vcx, Duration::from_secs(1));
    assert_eq!(shown(vcx), 1, "no second winter toast");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn turn_off_both_from_the_toast(cx: &mut TestAppContext) {
    let dir = root("off-both");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    with_effects(vcx);
    activate(vcx);
    click_node(vcx, "Button", "Turn off");
    assert_eq!(vcx.update(|_, cx| off_through(cx)), Some(date(2028, 1, 6)));
    assert_eq!(effects_off_through(vcx), Some(date(2028, 1, 6)));
    assert_eq!(
        toast(vcx).as_deref(),
        Some("Christmas sounds and effects are off until 7 Jan.")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn turn_off_winter_from_the_toast(cx: &mut TestAppContext) {
    let dir = root("off-winter");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 2)), true, false);
    with_effects(vcx);
    activate(vcx);
    click_node(vcx, "Button", "Turn off");
    assert_eq!(toast(vcx).as_deref(), Some("Snow is off until 7 Jan."));
    assert_eq!(effects_off_through(vcx), Some(date(2028, 1, 6)));
    assert_eq!(
        vcx.update(|_, cx| off_through(cx)),
        None,
        "sounds untouched"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn turn_off_both_with_a_refused_effects_write(cx: &mut TestAppContext) {
    let dir = root("off-refused-effects");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    with_effects(vcx);
    activate(vcx);
    vcx.update(|_, cx| cx.set_global(effects_prefs::RefuseWrites(true)));
    click_node(vcx, "Button", "Turn off");
    assert_eq!(vcx.update(|_, cx| off_through(cx)), Some(date(2028, 1, 6)));
    assert_eq!(effects_off_through(vcx), None, "effects still on");
    assert_eq!(
        toast(vcx).as_deref(),
        Some("Seasonal effects could not be changed. Try again in Voice & audio.")
    );
    let w = wid(vcx);
    assert_eq!(vcx.update(|_, cx| kind_in(w, cx)), Some(ToastKind::Error));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn reduce_motion_hides_the_winter_toast_until_it_is_off(cx: &mut TestAppContext) {
    let dir = root("winter-reduce");
    let (view, vcx) = app(cx, &dir, Some(date(2027, 12, 2)), true, false);
    activate(vcx);
    assert_eq!(shown(vcx), 0);
    assert!(session_announced(vcx).is_empty());
    assert!(file_announced(&dir).is_empty());
    with_effects(vcx);
    tick(&view, vcx, Duration::from_secs(1));
    assert_eq!(
        toast(vcx).as_deref(),
        Some("It snows in Dilla until 6 January.")
    );
    assert_eq!(shown(vcx), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn reduce_motion_names_sounds_only(cx: &mut TestAppContext) {
    let dir = root("reduce-sounds");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    activate(vcx);
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Fix round 1: with the effects switch off (and Reduce motion off), Christmas names sounds only, and a pure winter day
/// shows no winter toast and records nothing.
#[gpui::test]
fn effects_off_names_sounds_only_and_hides_the_winter_toast(
    cx: &mut TestAppContext,
    cx_b: &mut TestAppContext,
) {
    let dir = root("effects-switch-off-christmas");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    vcx.update(|_, cx| effects_prefs::turn_off(cx))
        .expect("effects off");
    with_effects(vcx);
    activate(vcx);
    assert_eq!(toast(vcx).as_deref(), Some(CHRISTMAS));
    let _ = std::fs::remove_dir_all(&dir);

    let dir = root("effects-switch-off-winter");
    let (_view, vcx) = app(cx_b, &dir, Some(date(2027, 12, 14)), true, false);
    vcx.update(|_, cx| effects_prefs::turn_off(cx))
        .expect("effects off");
    with_effects(vcx);
    activate(vcx);
    assert_eq!(shown(vcx), 0);
    assert!(session_announced(vcx).is_empty());
    assert!(file_announced(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Both writes refused: one error toast, the sounds one (the sounds half is reported first), and no success text.
#[gpui::test]
fn turn_off_both_with_both_writes_refused(cx: &mut TestAppContext) {
    let dir = root("off-both-refused");
    let (_view, vcx) = app(cx, &dir, Some(date(2027, 12, 24)), true, false);
    with_effects(vcx);
    activate(vcx);
    vcx.update(|_, cx| {
        cx.set_global(RefuseWrites(true));
        cx.set_global(effects_prefs::RefuseWrites(true));
    });
    let before = shown(vcx);
    click_node(vcx, "Button", "Turn off");
    assert_eq!(
        toast(vcx).as_deref(),
        Some("Seasonal sounds could not be turned off. Try again in Voice & audio.")
    );
    let w = wid(vcx);
    assert_eq!(vcx.update(|_, cx| kind_in(w, cx)), Some(ToastKind::Error));
    assert_eq!(shown(vcx), before + 1, "one toast, no success text after");
    assert_eq!(vcx.update(|_, cx| off_through(cx)), None);
    assert_eq!(effects_off_through(vcx), None);
    let _ = std::fs::remove_dir_all(&dir);
}
