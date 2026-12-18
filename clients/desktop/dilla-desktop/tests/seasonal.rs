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
    let ahead = jiff::Zoned::now()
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

/// Off on Christmas Eve lasts through Boxing Day: "Saved", and the hint says when it is on again. On 27 Dec it is on.
#[gpui::test]
fn the_switch_comes_back_on_by_itself(cx: &mut TestAppContext) {
    let dir = root("comes-back");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 12, 24), false)));
    assert!(switch_on(cx, LABEL));
    click_node(cx, "Switch", LABEL);
    assert!(saved_shows(cx), "the row says Saved");
    assert!(!switch_on(cx, LABEL));
    assert!(hint_says(cx, "Off for this holiday. On again from 27 Dec."));
    set_day(cx, date(2027, 12, 27), false);
    assert!(switch_on(cx, LABEL), "on again by itself");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Off on a day with no holiday covers the next one (Lucia, 13 Dec).
#[gpui::test]
fn off_outside_a_holiday_covers_the_next_one(cx: &mut TestAppContext) {
    let dir = root("next");
    let (_host, cx) = open(cx, &dir, Some((date(2027, 11, 10), false)));
    click_node(cx, "Switch", LABEL);
    assert!(!switch_on(cx, LABEL));
    assert!(hint_says(
        cx,
        "Off for the next holiday. On again from 14 Dec."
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
    assert_eq!(cx.update(|_, cx| current_set(cx)), Some(Theme::NewYear));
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
        Some("2027-12-26")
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
